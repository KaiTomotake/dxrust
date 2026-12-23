//! TIFF形式。
//!
//! 既存の`tiff`クレートはパレットに対応せず、分割の方法と圧縮の方法の組み合わせによって正しく読めないため、
//! ファイルの構造と色の変換はここで処理し、圧縮の展開だけに既存のクレートを使う。

use std::{borrow::Cow, convert::Infallible, io::Read};

use dxrust_core::{BaseImage, ColorData, ImageError};
use fax::{
    BitReader,
    ByteReader,
    maps::{EOL, Mode, black, mode, white},
};
use weezl::{BitOrder, LzwStatus};

use super::{
    GraphImage,
    ImageFileError,
    ImageSize,
    MAX_PIXELS,
    check_size,
    jpeg,
    reserve,
    sample,
    sample_to_u8,
};

const FORMAT: &str = "TIFF";
/// 1画素の成分の数の上限。
const MAX_SAMPLES: usize = 8;

/// 使うタグの番号。
mod tag {
    pub const IMAGE_WIDTH: u16 = 256;
    pub const IMAGE_LENGTH: u16 = 257;
    pub const BITS_PER_SAMPLE: u16 = 258;
    pub const COMPRESSION: u16 = 259;
    pub const PHOTOMETRIC_INTERPRETATION: u16 = 262;
    pub const FILL_ORDER: u16 = 266;
    pub const STRIP_OFFSETS: u16 = 273;
    pub const ORIENTATION: u16 = 274;
    pub const SAMPLES_PER_PIXEL: u16 = 277;
    pub const ROWS_PER_STRIP: u16 = 278;
    pub const STRIP_BYTE_COUNTS: u16 = 279;
    pub const PLANAR_CONFIGURATION: u16 = 284;
    pub const T4_OPTIONS: u16 = 292;
    pub const PREDICTOR: u16 = 317;
    pub const COLOR_MAP: u16 = 320;
    pub const TILE_WIDTH: u16 = 322;
    pub const TILE_LENGTH: u16 = 323;
    pub const TILE_OFFSETS: u16 = 324;
    pub const TILE_BYTE_COUNTS: u16 = 325;
    pub const INK_SET: u16 = 332;
    pub const EXTRA_SAMPLES: u16 = 338;
    pub const SAMPLE_FORMAT: u16 = 339;
    pub const JPEG_TABLES: u16 = 347;
    pub const YCBCR_COEFFICIENTS: u16 = 529;
    pub const YCBCR_SUB_SAMPLING: u16 = 530;
    pub const REFERENCE_BLACK_WHITE: u16 = 532;
}

const TRUNCATED: ImageFileError = ImageFileError::Truncated { format: FORMAT };

const fn unsupported(reason: &'static str) -> ImageFileError {
    ImageFileError::Unsupported {
        format: FORMAT,
        reason,
    }
}

const fn invalid(reason: &'static str) -> ImageFileError {
    ImageFileError::InvalidData {
        format: FORMAT,
        reason,
    }
}

pub(super) fn matches(data: &[u8]) -> bool {
    // 42は通常のTIFF、43はBigTIFF。
    [b"II\x2a\0", b"MM\0\x2a", b"II\x2b\0", b"MM\0\x2b"]
        .iter()
        .any(|signature| data.starts_with(*signature))
}

/// 最初の画像のタグの一覧。
struct Directory<'a> {
    data: &'a [u8],
    little: bool,
    /// BigTIFFか。個数と位置を、4バイトではなく8バイトで表す。
    big: bool,
    /// タグを並べた部分。
    entries: &'a [u8],
}

impl<'a> Directory<'a> {
    fn open(data: &'a [u8]) -> Result<Self, ImageFileError> {
        let mut directory = Self {
            data,
            little: data.starts_with(b"II"),
            big: false,
            entries: &[],
        };
        directory.big = directory.uint(slice(data, 2, 2)?) == 43;
        let (offset, count_len) = if directory.big {
            if directory.uint(slice(data, 4, 4)?)
                != directory.uint(if directory.little {
                    &[8, 0, 0, 0]
                } else {
                    &[0, 8, 0, 0]
                })
            {
                return Err(invalid("BigTIFFのヘッダーの値が不正です"));
            }
            (directory.uint(slice(data, 8, 8)?), 8)
        } else {
            (directory.uint(slice(data, 4, 4)?), 2)
        };
        let count = directory.uint(slice(data, offset, count_len)?);
        let entries = count
            .checked_mul(directory.entry_len() as u64)
            .zip(offset.checked_add(count_len));
        let (len, start) = entries.ok_or(TRUNCATED)?;
        directory.entries = slice(data, start, len)?;
        Ok(directory)
    }

    fn entry_len(&self) -> usize {
        if self.big { 20 } else { 12 }
    }

    fn uint(&self, bytes: &[u8]) -> u64 {
        read_uint(bytes, self.little)
    }

    /// タグの値の型と、値を並べたデータ。
    fn find(&self, tag: u16) -> Result<Option<(u64, &'a [u8])>, ImageFileError> {
        let mut entries = self.entries.chunks_exact(self.entry_len());
        let Some(entry) = entries.find(|entry| self.uint(&entry[..2]) == u64::from(tag)) else {
            return Ok(None);
        };
        let kind = self.uint(&entry[2..4]);
        let (count, value) = entry[4..].split_at(if self.big { 8 } else { 4 });
        let size = match kind {
            // BYTE、ASCII、UNDEFINED
            1 | 2 | 7 => 1,
            // SHORT
            3 => 2,
            // LONG
            4 => 4,
            // RATIONALとLONG8
            5 | 16 => 8,
            _ => return Err(invalid("タグの型が不正です")),
        };
        let len = self.uint(count).checked_mul(size).ok_or(TRUNCATED)?;
        // 値がタグの中に収まらなければ、タグは値の位置を表す。
        let values = if len <= value.len() as u64 {
            slice(value, 0, len)?
        } else {
            slice(self.data, self.uint(value), len)?
        };
        Ok(Some((kind, values)))
    }

    /// 整数の値の並び。タグがなければ空にする。
    fn uints(&self, tag: u16) -> Result<Uints<'a>, ImageFileError> {
        let (kind, bytes) = self.find(tag)?.unwrap_or((1, &[]));
        let size = match kind {
            1 => 1,
            3 => 2,
            4 => 4,
            16 => 8,
            _ => return Err(invalid("タグの型が不正です")),
        };
        Ok(Uints {
            bytes,
            size,
            little: self.little,
        })
    }

    /// 最初の整数の値。タグがなければ`default`にする。
    fn first(&self, tag: u16, default: u32) -> Result<u32, ImageFileError> {
        let value = self.uints(tag)?.get(0);
        let value = value.unwrap_or(default.into()).try_into();
        value.map_err(|_| invalid("タグの値が大きすぎます"))
    }

    /// `RATIONAL`の値が`expected`と等しいか。タグがなければ`true`を返す。
    fn rationals_are(&self, tag: u16, expected: &[f64]) -> Result<bool, ImageFileError> {
        let Some((kind, values)) = self.find(tag)? else {
            return Ok(true);
        };
        let close = |(value, expected): (&[u8; 8], &f64)| {
            let (numerator, denominator) = value.split_at(4);
            let value = self.uint(numerator) as f64 / self.uint(denominator) as f64;
            (value - expected).abs() < 0.001
        };
        Ok(kind == 5
            && values.len() == expected.len() * 8
            && values.as_chunks().0.iter().zip(expected).all(close))
    }
}

/// 8バイト以下の整数。
fn read_uint(bytes: &[u8], little: bool) -> u64 {
    let push = |value: u64, byte: &u8| value << 8 | u64::from(*byte);
    if little {
        bytes.iter().rev().fold(0, push)
    } else {
        bytes.iter().fold(0, push)
    }
}

/// ファイルの中に並ぶ整数。壊れた個数で大量のメモリを使わないように、複製せずに参照する。
struct Uints<'a> {
    bytes: &'a [u8],
    /// 1つの値のバイト数。
    size: usize,
    little: bool,
}

impl Uints<'_> {
    fn len(&self) -> usize {
        self.bytes.len() / self.size
    }

    fn get(&self, index: usize) -> Option<u64> {
        let bytes = self.bytes.chunks_exact(self.size).nth(index)?;
        Some(read_uint(bytes, self.little))
    }

    fn iter(&self) -> impl Iterator<Item = u64> {
        let values = self.bytes.chunks_exact(self.size);
        values.map(|value| read_uint(value, self.little))
    }
}

/// `offset`バイト目からの`len`バイト。
fn slice(data: &[u8], offset: u64, len: u64) -> Result<&[u8], ImageFileError> {
    let start = usize::try_from(offset).ok();
    let end = offset
        .checked_add(len)
        .and_then(|end| usize::try_from(end).ok());
    start
        .zip(end)
        .and_then(|(start, end)| data.get(start..end))
        .ok_or(TRUNCATED)
}

/// 画像の大きさと、表示する向き。
#[derive(Clone, Copy)]
struct Placement {
    width: u32,
    height: u32,
    /// データの行を、表示する列にするか。
    transposed: bool,
    /// データの先頭の画素を、右側に表示するか。
    right: bool,
    /// データの先頭の画素を、下側に表示するか。
    bottom: bool,
}

impl Placement {
    fn read(directory: &Directory<'_>) -> Result<Self, ImageFileError> {
        let width = directory.first(tag::IMAGE_WIDTH, 0)?;
        let height = directory.first(tag::IMAGE_LENGTH, 0)?;
        check_size(width, height)?;
        // 範囲外の値は、向きの指定がないものとみなす。
        let (transposed, right, bottom) = match directory.first(tag::ORIENTATION, 1)? {
            2 => (false, true, false),
            3 => (false, true, true),
            4 => (false, false, true),
            5 => (true, false, false),
            6 => (true, true, false),
            7 => (true, true, true),
            8 => (true, false, true),
            _ => (false, false, false),
        };
        Ok(Self {
            width,
            height,
            transposed,
            right,
            bottom,
        })
    }

    /// 表示する大きさ。
    fn size(self) -> ImageSize {
        if self.transposed {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    /// データの`column`列目、`row`行目の画素を表示する位置。
    fn position(self, column: usize, row: usize) -> (usize, usize) {
        let (width, height) = self.size();
        let (x, y) = if self.transposed {
            (row, column)
        } else {
            (column, row)
        };
        (
            if self.right {
                width as usize - 1 - x
            } else {
                x
            },
            if self.bottom {
                height as usize - 1 - y
            } else {
                y
            },
        )
    }
}

pub(super) fn size(data: &[u8]) -> Result<ImageSize, ImageFileError> {
    let directory = Directory::open(data)?;
    let placement = Placement::read(&directory)?;
    // 対応していない機能を使う画像を、`load`と同じ方法で扱わせる。
    read_encoding(&directory)?;
    Ok(placement.size())
}

#[derive(Clone, Copy, PartialEq)]
enum Photometric {
    WhiteIsZero,
    BlackIsZero,
    Rgb,
    Palette,
    Cmyk,
    YCbCr,
}

/// アルファの扱い。
#[derive(Clone, Copy, PartialEq)]
enum Alpha {
    None,
    /// 色にアルファを掛けていない。
    Straight,
    /// 色にアルファを掛けてある。
    Premultiplied,
}

/// 1画素の成分から色を求める方法。
struct Colors {
    photometric: Photometric,
    /// 1成分のビット数。1、2、4、8、16のどれか。
    depth: u8,
    /// 1画素の成分の数。
    samples: usize,
    alpha: Alpha,
    /// 赤、緑、青の順に、全ての色を並べたもの。パレットを使う形式以外では空にする。
    color_map: Vec<u8>,
}

impl Colors {
    fn read(directory: &Directory<'_>) -> Result<Self, ImageFileError> {
        use Photometric::*;

        // 1は符号なし整数、4は未定義。
        let formats = directory.uints(tag::SAMPLE_FORMAT)?;
        if formats.iter().any(|format| ![1, 4].contains(&format)) {
            return Err(unsupported("成分の型"));
        }
        let photometric = match directory.first(tag::PHOTOMETRIC_INTERPRETATION, u32::MAX)? {
            0 => WhiteIsZero,
            1 => BlackIsZero,
            2 => Rgb,
            3 => Palette,
            5 => Cmyk,
            6 => YCbCr,
            _ => return Err(unsupported("色の表し方")),
        };
        if photometric == Cmyk && directory.first(tag::INK_SET, 1)? != 1 {
            return Err(unsupported("CMYK以外のインク"));
        }

        let depths = directory.uints(tag::BITS_PER_SAMPLE)?;
        let depth = depths.get(0).unwrap_or(1);
        let (color_samples, supported): (_, &[u64]) = match photometric {
            WhiteIsZero | BlackIsZero => (1, &[1, 2, 4, 8, 16]),
            Palette => (1, &[1, 2, 4, 8]),
            Rgb => (3, &[1, 2, 4, 8, 16]),
            Cmyk => (4, &[8, 16]),
            YCbCr => (3, &[8]),
        };
        if !supported.contains(&depth) || depths.iter().any(|other| other != depth) {
            return Err(unsupported("成分のビット数"));
        }
        let samples = directory.first(tag::SAMPLES_PER_PIXEL, 1)? as usize;
        if !(color_samples..=MAX_SAMPLES).contains(&samples) {
            return Err(unsupported("成分の数"));
        }

        let extra = directory.uints(tag::EXTRA_SAMPLES)?.get(0);
        let alpha = match (photometric, extra) {
            _ if samples == color_samples => Alpha::None,
            (Palette | Cmyk | YCbCr, _) => Alpha::None,
            (_, Some(1)) => Alpha::Premultiplied,
            (_, Some(2)) => Alpha::Straight,
            // 4つ目の成分の意味を書かないソフトウェアがあるため、アルファとみなす。
            (Rgb, None | Some(0)) => Alpha::Straight,
            _ => Alpha::None,
        };

        let color_map = if photometric == Palette {
            let map = directory.uints(tag::COLOR_MAP)?;
            let len = 3 << depth;
            if map.len() < len {
                return Err(invalid("ColorMapの長さがビット数に対して足りません"));
            }
            // 仕様に反して、8ビットの値を書くソフトウェアがある。
            let shift = if map.iter().take(len).all(|value| value < 256) {
                0
            } else {
                8
            };
            map.iter()
                .take(len)
                .map(|value| (value >> shift) as u8)
                .collect()
        } else {
            Vec::new()
        };
        if photometric == YCbCr {
            let coefficients = [0.299, 0.587, 0.114];
            let range = [0.0, 255.0, 128.0, 255.0, 128.0, 255.0];
            if !directory.rationals_are(tag::YCBCR_COEFFICIENTS, &coefficients)?
                || !directory.rationals_are(tag::REFERENCE_BLACK_WHITE, &range)?
            {
                return Err(unsupported("YCbCrの係数か範囲"));
            }
        }
        Ok(Self {
            photometric,
            depth: depth as u8,
            samples,
            alpha,
            color_map,
        })
    }

    /// メモリ上の`ARGB8`と同じ、青、緑、赤、アルファの順に返す。
    fn bgra(&self, raw: impl Fn(usize) -> u16) -> [u8; 4] {
        let value = |index| sample_to_u8(raw(index), self.depth);
        let alpha = |index| match self.alpha {
            Alpha::None => 255,
            _ => value(index),
        };
        match self.photometric {
            Photometric::WhiteIsZero => {
                let gray = 255 - value(0);
                [gray, gray, gray, alpha(1)]
            }
            Photometric::BlackIsZero => {
                let gray = value(0);
                [gray, gray, gray, alpha(1)]
            }
            Photometric::Rgb => [value(2), value(1), value(0), alpha(3)],
            Photometric::Palette => {
                let count = self.color_map.len() / 3;
                let color = |channel| self.color_map[channel * count + usize::from(raw(0))];
                [color(2), color(1), color(0), 255]
            }
            Photometric::Cmyk => {
                let black = 255 - u32::from(value(3));
                let ink = |index| ((255 - u32::from(value(index))) * black / 255) as u8;
                [ink(2), ink(1), ink(0), 255]
            }
            Photometric::YCbCr => {
                let [r, g, b] = ycbcr_to_rgb([value(0), value(1), value(2)]);
                [b, g, r, 255]
            }
        }
    }
}

/// JPEGと同じ変換。
fn ycbcr_to_rgb([y, cb, cr]: [u8; 3]) -> [u8; 3] {
    let y = f32::from(y);
    let (cb, cr) = (f32::from(cb) - 128.0, f32::from(cr) - 128.0);
    [
        y + 1.402 * cr,
        y - 0.344_136 * cb - 0.714_136 * cr,
        y + 1.772 * cb,
    ]
    // `as`は、0から255の範囲に収める。
    .map(|value| value.round() as u8)
}

#[derive(Clone, Copy, PartialEq)]
enum Compression {
    None,
    Fax3,
    Fax4,
    Lzw,
    Jpeg,
    Deflate,
    PackBits,
}

/// 圧縮したデータの展開方法。
struct Decompressor<'a> {
    compression: Compression,
    /// 1バイトの中のビットが、下位から順に並んでいるか。
    reversed_bits: bool,
    /// 左の画素との差分にしてあるか。
    predicted: bool,
    little: bool,
    /// JPEGの全ての区画に共通する表。
    jpeg_tables: Option<&'a [u8]>,
}

/// ストリップかタイルのデータの大きさ。
struct Chunk {
    width: usize,
    rows: usize,
    /// JPEGの高さの上限。最後のストリップでは、書かれた高さがはみ出す部分を含むことがある。
    max_rows: usize,
    /// 1画素の成分の数。面ごとに分けた形式では1になる。
    samples: usize,
    depth: u8,
    /// 1行のバイト数。
    row: usize,
}

impl<'a> Decompressor<'a> {
    fn read(directory: &Directory<'a>, colors: &Colors) -> Result<Self, ImageFileError> {
        let compression = match directory.first(tag::COMPRESSION, 1)? {
            1 => Compression::None,
            // 1次元の符号だけに対応する。
            3 if directory.first(tag::T4_OPTIONS, 0)? & 1 == 0 => Compression::Fax3,
            4 => Compression::Fax4,
            5 => Compression::Lzw,
            7 => Compression::Jpeg,
            8 | 32946 => Compression::Deflate,
            32773 => Compression::PackBits,
            _ => return Err(unsupported("圧縮の方法")),
        };
        let depth = colors.depth;
        match compression {
            Compression::Fax3 | Compression::Fax4 if (depth, colors.samples) != (1, 1) => {
                return Err(invalid("ファクスの圧縮は、白黒の画像にしか使えません"));
            }
            Compression::Jpeg if depth != 8 => return Err(unsupported("8ビットでないJPEG")),
            _ => {}
        }
        // ほかの圧縮の方法では、差分のタグを使わない。
        let predicted = matches!(compression, Compression::Lzw | Compression::Deflate)
            && match directory.first(tag::PREDICTOR, 1)? {
                1 => false,
                2 if depth >= 8 => true,
                _ => return Err(unsupported("差分の方法")),
            };
        Ok(Self {
            compression,
            reversed_bits: directory.first(tag::FILL_ORDER, 1)? == 2,
            predicted,
            little: directory.little,
            jpeg_tables: directory.find(tag::JPEG_TABLES)?.map(|(_, tables)| tables),
        })
    }

    fn decompress(&self, input: &'a [u8], chunk: &Chunk) -> Result<Cow<'a, [u8]>, ImageFileError> {
        let corrupt = invalid("圧縮したデータが壊れています");
        let len = chunk
            .row
            .checked_mul(chunk.rows)
            .ok_or(invalid("区画が大きすぎます"))?;
        let mut data = Cow::Borrowed(input);
        match self.compression {
            Compression::None => {
                let short = invalid("区画のデータが大きさに対して足りません");
                data = Cow::Borrowed(input.get(..len).ok_or(short)?);
            }
            // どの方法でも、1バイトから展開できる長さは4096バイトに届かない。
            Compression::Lzw | Compression::Deflate | Compression::PackBits
                if len / 4096 > data.len() =>
            {
                return Err(invalid("圧縮したデータが区画の大きさに対して短すぎます"));
            }
            _ => {}
        }
        // JPEGのデータは、ビットの順序のタグに従わない。
        if self.reversed_bits && self.compression != Compression::Jpeg {
            let mut reversed = Vec::new();
            reserve(&mut reversed, data.len())?;
            reversed.extend(data.iter().map(|byte| byte.reverse_bits()));
            data = Cow::Owned(reversed);
        }
        if self.compression == Compression::None {
            return Ok(data);
        }

        let mut buffer = Vec::new();
        reserve(&mut buffer, len)?;
        let done = match self.compression {
            Compression::Fax3 | Compression::Fax4 => {
                self.decompress_fax(&data, chunk, &mut buffer);
                true
            }
            Compression::Jpeg => self.decompress_jpeg(&data, chunk, &mut buffer)?,
            Compression::PackBits => unpack_bits(&data, len, &mut buffer),
            Compression::Lzw => {
                if data.starts_with(&[0]) {
                    // 1987年までの仕様では、符号を下位のビットから詰める。
                    return Err(unsupported("古い形式のLZW圧縮"));
                }
                buffer.resize(len, 0);
                unpack_lzw(&data, &mut buffer)
            }
            Compression::Deflate | Compression::None => {
                buffer.resize(len, 0);
                let mut decoder = flate2::read::ZlibDecoder::new(&data[..]);
                decoder.read_exact(&mut buffer).is_ok()
            }
        };
        if !done || buffer.len() != len {
            return Err(corrupt);
        }
        if self.predicted {
            for row in buffer.chunks_exact_mut(chunk.row) {
                self.restore_row(row, chunk);
            }
        }
        Ok(buffer.into())
    }

    /// 展開に使うデータのうち、展開後の大きさを超えるバイト数。
    fn excess_input(&self, input: &[u8], chunk: &Chunk) -> u64 {
        if self.compression == Compression::None {
            // 展開後の大きさの分だけを使う。
            return 0;
        }
        let tables = self.jpeg_tables.map_or(0, <[u8]>::len);
        let used = input.len() as u64 + tables as u64;
        used.saturating_sub(chunk.row as u64 * chunk.rows as u64)
    }

    /// 左の画素との差分を、元の値に戻す。
    fn restore_row(&self, row: &mut [u8], chunk: &Chunk) {
        if chunk.depth == 8 {
            for index in chunk.samples..row.len() {
                row[index] = row[index].wrapping_add(row[index - chunk.samples]);
            }
            return;
        }
        let values = row.as_chunks_mut().0;
        for index in chunk.samples..values.len() {
            let (left, value) = (values[index - chunk.samples], values[index]);
            values[index] = if self.little {
                let left = u16::from_le_bytes(left);
                u16::from_le_bytes(value).wrapping_add(left).to_le_bytes()
            } else {
                let left = u16::from_be_bytes(left);
                u16::from_be_bytes(value).wrapping_add(left).to_be_bytes()
            };
        }
    }

    /// 展開した行を`buffer`に追加する。
    fn decompress_fax(&self, data: &[u8], chunk: &Chunk, buffer: &mut Vec<u8>) {
        // 区画の大きさは`Chunks::read`で確かめてあり、`u32`に収まる。
        let (width, rows) = (chunk.width as u32, chunk.rows as u32);
        let mut lines = 0;
        // 余分な行は捨てる。
        let mut push_line = |transitions: &[u32]| {
            if lines == rows {
                return;
            }
            lines += 1;
            let start = buffer.len();
            buffer.resize(start + chunk.row, 0);
            for (x, color) in fax::decoder::pels(transitions, width).enumerate() {
                if color == fax::Color::Black {
                    buffer[start + x / 8] |= 0x80 >> (x % 8);
                }
            }
        };
        let input = data.iter().copied();
        // 必要な行がそろえば、その後のデータの誤りは問題にしない。行が足りなければ、`buffer`が短くなる。
        let _ = if self.compression == Compression::Fax4 {
            decode_g4(input, width, rows, push_line)
        } else {
            // TIFFでは最後の行の後の終端を省けるが、`decode_g3`は必要とする。
            let end = [0x00, 0x10, 0x01].repeat(3);
            fax::decoder::decode_g3(input.chain(end), &mut push_line)
        };
    }

    fn decompress_jpeg(
        &self,
        data: &[u8],
        chunk: &Chunk,
        buffer: &mut Vec<u8>,
    ) -> Result<bool, ImageFileError> {
        // 表は、`SOI`と`EOI`で囲んだJPEGの形をしている。
        let joined = match self.jpeg_tables {
            Some([tables @ .., 0xff, 0xd9]) => {
                let rest = data.strip_prefix(jpeg::SIGNATURE).unwrap_or(data);
                let mut joined = Vec::new();
                reserve(&mut joined, tables.len() + rest.len())?;
                joined.extend(tables);
                joined.extend(rest);
                Cow::Owned(joined)
            }
            Some(_) => return Err(invalid("JPEGTablesの終わりがありません")),
            None => Cow::Borrowed(data),
        };
        let decoded = jpeg::decode_raw(&joined, |(width, height), samples| {
            (width as usize, samples) == (chunk.width, chunk.samples)
                && (chunk.rows..=chunk.max_rows).contains(&(height as usize))
        });
        let pixels = decoded.map_err(|error| match error {
            ImageFileError::Unsupported { reason, .. } => unsupported(reason),
            ImageFileError::Image(_) => error,
            _ => invalid("JPEGで圧縮したデータが壊れているか、大きさがタグの値と異なります"),
        })?;
        buffer.extend(&pixels[..chunk.row * chunk.rows]);
        Ok(true)
    }
}

/// 同じ色が続く長さを読む。64以上の長さは、複数の符号の合計で表す。
fn fax_run(reader: &mut impl BitReader, color: fax::Color) -> Option<u32> {
    let mut sum = 0_u32;
    loop {
        let run = match color {
            fax::Color::Black => black::decode(reader),
            fax::Color::White => white::decode(reader),
        }?;
        sum = sum.saturating_add(run.into());
        if run < 64 {
            return Some(sum);
        }
    }
}

/// ファクスのG4(ITU-T T.6)で圧縮したデータを展開する。1行ごとに、色が変わる位置を白から順に`push_line`に渡す。
///
/// `fax`の`decode_g4`は、位置が後ろに戻る不正な符号を受け付け、時間がデータの長さの2乗に比例することがある。
/// ここでは戻る符号を不正とし、位置を常に増やすため、時間はデータの長さと行の長さの合計に比例する。
fn decode_g4(
    input: impl Iterator<Item = u8>,
    width: u32,
    rows: u32,
    mut push_line: impl FnMut(&[u32]),
) -> Option<()> {
    // 符号表は、最後の符号の後にもビットがあることを前提にしている。
    let input = input.chain([0; 2]).map(Ok::<_, Infallible>);
    let mut reader = ByteReader::new(input).ok()?;
    let (mut reference, mut current) = (Vec::new(), Vec::new());
    for row in 0..rows {
        // 次の色の始まり。行の最初の画素の前では`None`。
        let mut position = None;
        let mut color = fax::Color::White;
        // `reference`のうち、`position`より後の最初の位置。
        let mut next = 0;
        while position.is_none_or(|position| position < width) {
            while let (Some(changed), Some(position)) = (reference.get(next), position)
                && *changed <= position
            {
                next += 1;
            }
            // 上の行で、今と逆の色に変わる位置(b1)。偶数番目は黒、奇数番目は白に変わる。
            let index = next + usize::from((next % 2 == 0) != (color == fax::Color::White));
            let changing = |index| reference.get(index).copied().unwrap_or(width);
            let start = position.unwrap_or(0);
            // 長さが0の色は、前後の同じ色をつなげて取り除く。
            let mut change = |position: u32| {
                if current.last() == Some(&position) {
                    current.pop();
                } else if position < width {
                    current.push(position);
                }
            };
            // 符号表は、続く5ビットを確かめずに`EOF`とみなす。
            let is_end = reader.peek(12) == Some(EOL.data);
            match mode::decode(&mut reader)? {
                Mode::Pass => position = Some(changing(index + 1)),
                Mode::Vertical(delta) => {
                    let end = changing(index).checked_add_signed(delta.into())?;
                    if end < start {
                        return None;
                    }
                    change(end);
                    color = !color;
                    position = Some(end);
                }
                Mode::Horizontal => {
                    let middle = start.saturating_add(fax_run(&mut reader, color)?);
                    let end = middle.saturating_add(fax_run(&mut reader, !color)?);
                    change(middle);
                    change(end);
                    position = Some(end);
                }
                // 終わりの符号より後は読まない。省かれた行は、すべて白とみなす。
                Mode::EOF if is_end && position.is_none() => {
                    (row..rows).for_each(|_| push_line(&[]));
                    return Some(());
                }
                Mode::EOF | Mode::Extension => return None,
            }
        }
        std::mem::swap(&mut reference, &mut current);
        current.clear();
        push_line(&reference);
    }
    Some(())
}

/// `PackBits`で圧縮したデータを、`len`バイトになるまで展開する。足りなければ`false`を返す。
fn unpack_bits(mut data: &[u8], len: usize, buffer: &mut Vec<u8>) -> bool {
    while buffer.len() < len {
        let Some((control, rest)) = data.split_first() else {
            return false;
        };
        let remaining = len - buffer.len();
        data = match *control {
            count @ 0..=127 => {
                let count = usize::from(count) + 1;
                let Some((literal, rest)) = rest.split_at_checked(count) else {
                    return false;
                };
                buffer.extend(&literal[..count.min(remaining)]);
                rest
            }
            128 => rest,
            count => {
                let Some((value, rest)) = rest.split_first() else {
                    return false;
                };
                let count = (257 - usize::from(count)).min(remaining);
                buffer.resize(buffer.len() + count, *value);
                rest
            }
        };
    }
    true
}

/// LZWで圧縮したデータを、`buffer`が埋まるまで展開する。足りなければ`false`を返す。
fn unpack_lzw(mut data: &[u8], mut buffer: &mut [u8]) -> bool {
    let mut decoder = weezl::decode::Configuration::with_tiff_size_switch(BitOrder::Msb, 8)
        .with_yield_on_full_buffer(true)
        .build();
    while !buffer.is_empty() {
        let result = decoder.decode_bytes(data, buffer);
        data = &data[result.consumed_in..];
        buffer = &mut buffer[result.consumed_out..];
        let progressed = result.consumed_in > 0 || result.consumed_out > 0;
        if !matches!(result.status, Ok(LzwStatus::Ok)) || !progressed {
            break;
        }
    }
    buffer.is_empty()
}

/// 画像を分割した区画の並び方。ストリップは、画像と同じ幅のタイルとみなす。
struct Chunks<'a> {
    width: u32,
    height: u32,
    /// タグに書かれた高さ。ストリップでは、画像より高いことがある。
    full_height: u32,
    tiled: bool,
    /// 横に並ぶ数。
    across: usize,
    /// 縦に並ぶ数。
    down: usize,
    offsets: Uints<'a>,
    byte_counts: Uints<'a>,
}

impl<'a> Chunks<'a> {
    fn read(directory: &Directory<'a>, placement: Placement) -> Result<Self, ImageFileError> {
        let tile_offsets = directory.uints(tag::TILE_OFFSETS)?;
        let tiled = tile_offsets.len() > 0;
        let (width, full_height, offsets, byte_counts) = if tiled {
            (
                directory.first(tag::TILE_WIDTH, 0)?,
                directory.first(tag::TILE_LENGTH, 0)?,
                tile_offsets,
                directory.uints(tag::TILE_BYTE_COUNTS)?,
            )
        } else {
            (
                placement.width,
                directory.first(tag::ROWS_PER_STRIP, u32::MAX)?,
                directory.uints(tag::STRIP_OFFSETS)?,
                directory.uints(tag::STRIP_BYTE_COUNTS)?,
            )
        };
        let height = if tiled {
            full_height
        } else {
            full_height.min(placement.height)
        };
        if width == 0 || height == 0 {
            return Err(invalid("区画の幅か高さが0です"));
        }
        let across = placement.width.div_ceil(width);
        let down = placement.height.div_ceil(height);
        // 画像からはみ出す部分も展開するため、はみ出す量を制限する。
        let padded = |count: u32, size: u32| u64::from(count) * u64::from(size);
        let pixels = padded(across, width).checked_mul(padded(down, height));
        if pixels.is_none_or(|pixels| pixels > MAX_PIXELS * 2) {
            return Err(invalid("区画が画像に対して大きすぎます"));
        }
        Ok(Self {
            width,
            height,
            full_height,
            tiled,
            across: across as usize,
            down: down as usize,
            offsets,
            byte_counts,
        })
    }

    /// `index`番目の区画のデータ。
    fn data(&self, file: &'a [u8], index: usize) -> Result<&'a [u8], ImageFileError> {
        let missing = invalid("区画の数が画像の大きさに対して足りません");
        match (self.offsets.get(index), self.byte_counts.get(index)) {
            (Some(offset), Some(len)) => slice(file, offset, len),
            // 区画が1つだけなら、長さを省くソフトウェアがある。
            (Some(offset), None) if self.offsets.len() == 1 && self.byte_counts.len() == 0 => {
                slice(file, offset, (file.len() as u64).saturating_sub(offset))
            }
            _ => Err(missing),
        }
    }
}

/// 色と圧縮の方法と、成分ごとに面を分けるかを調べる。
fn read_encoding<'a>(
    directory: &Directory<'a>,
) -> Result<(Colors, Decompressor<'a>, bool), ImageFileError> {
    let colors = Colors::read(directory)?;
    let decompressor = Decompressor::read(directory, &colors)?;
    // 1なら1画素の成分を続けて並べ、2なら成分ごとに面を分ける。
    let planar = match directory.first(tag::PLANAR_CONFIGURATION, 1)? {
        _ if colors.samples == 1 => false,
        1 => false,
        2 => true,
        _ => return Err(invalid("成分の並べ方が不正です")),
    };
    // 面を分けないJPEGでは、間引いた色差をJPEGの展開が補間する。
    if colors.photometric == Photometric::YCbCr
        && (planar || decompressor.compression != Compression::Jpeg)
        && !directory.uints(tag::YCBCR_SUB_SAMPLING)?.iter().eq([1, 1])
    {
        return Err(unsupported("色差を間引いたYCbCr"));
    }
    Ok((colors, decompressor, planar))
}

pub(super) fn load(data: &[u8]) -> Result<GraphImage, ImageFileError> {
    let directory = Directory::open(data)?;
    let placement = Placement::read(&directory)?;
    let (colors, decompressor, planar) = read_encoding(&directory)?;
    let chunks = Chunks::read(&directory, placement)?;

    let (width, height) = placement.size();
    let pitch = width as usize * 4;
    let too_large = ImageError::InvalidSize { width, height };
    let len = pitch.checked_mul(height as usize).ok_or(too_large)?;
    let mut pixels = Vec::new();
    reserve(&mut pixels, len)?;
    pixels.resize(len, 0);

    let planes = if planar { colors.samples } else { 1 };
    let samples = colors.samples / planes;
    let row_bits = u64::from(chunks.width) * samples as u64 * u64::from(colors.depth);
    let row = usize::try_from(row_bits.div_ceil(8)).map_err(|_| invalid("区画が大きすぎます"))?;
    let (across, down) = (chunks.across, chunks.down);
    let mut excess = 0;
    let from_bytes = if directory.little {
        u16::from_le_bytes
    } else {
        u16::from_be_bytes
    };
    for index in 0..across * down {
        let left = index % across * chunks.width as usize;
        let top = index / across * chunks.height as usize;
        let visible_rows = (placement.height as usize - top).min(chunks.height as usize);
        let visible_columns = (placement.width as usize - left).min(chunks.width as usize);
        let chunk = Chunk {
            width: chunks.width as usize,
            // 最後のストリップは短くなる。タイルは、画像からはみ出す部分も含む。
            rows: if chunks.tiled {
                chunks.height as usize
            } else {
                visible_rows
            },
            max_rows: if chunks.tiled || index / across + 1 < down {
                chunks.height as usize
            } else {
                (chunks.full_height as usize).max((chunks.height as usize).next_multiple_of(16))
            },
            samples,
            depth: colors.depth,
            row,
        };
        let surfaces = (0..planes)
            .map(|plane| {
                let input = chunks.data(data, plane * across * down + index)?;
                // 多くの区画が同じ大きなデータを指すファイルで、処理が終わらなくなるのを防ぐ。
                // 展開後の大きさまでの分は、画像の大きさで制限されている。
                excess += decompressor.excess_input(input, &chunk);
                if excess > data.len() as u64 * 64 {
                    return Err(invalid("区画のデータが重なりすぎています"));
                }
                decompressor.decompress(input, &chunk)
            })
            .collect::<Result<Vec<_>, _>>()?;
        for y in 0..visible_rows {
            for x in 0..visible_columns {
                let color = colors.bgra(|channel| {
                    let (plane, index) = if planar {
                        (channel, x)
                    } else {
                        (0, x * samples + channel)
                    };
                    let line = &surfaces[plane][y * row..][..row];
                    sample(line, colors.depth, index, from_bytes)
                });
                let (x, y) = placement.position(left + x, top + y);
                pixels[y * pitch + x * 4..][..4].copy_from_slice(&color);
            }
        }
    }

    let mut image = BaseImage::from_raw(width, height, ColorData::ARGB8, pitch, pixels)?;
    if colors.alpha == Alpha::Premultiplied {
        image.convert_interp_alpha()?;
    }
    Ok(image.into())
}
