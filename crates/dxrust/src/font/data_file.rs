//! DxLibのフォントデータファイルの読み書き。OSの機能は使わない。
//!
//! ファイルは、圧縮しないヘッダー、LZ圧縮した表(フォントの情報、文字の情報、間隔の調整)、字形の画像の順に並ぶ。
//! 数値はすべてリトルエンディアン。

use std::{
    collections::{HashMap, HashSet, hash_map::DefaultHasher},
    hash::{Hash as _, Hasher as _},
    io,
    ops::Range,
};

use dxrust_core::{BaseImage, ImageError, dxa_decode, dxa_encode};

use super::{
    CharSet,
    FontImageBitDepth,
    FontType,
    cache::Glyph,
    raster::{Bitmap, Coverage},
    source::{FontMetrics, GlyphShape},
};
use crate::{Error, FontError};

const MAGIC: [u8; 4] = *b"FNTF";
/// 書き出すファイルの版。0は、文字の組ごとの間隔の調整を持たない。
const VERSION: u16 = 1;
/// 圧縮しないヘッダーの長さ。
const HEADER_SIZE: usize = 24;
/// フォントの名前の、UTF-16での長さの上限。終わりのヌル文字も含む。
const NAME_LEN: usize = 128;
/// 文字コードの形式を指定しないことを表す値。
const NO_CHAR_CODE_FORMAT: u16 = 0xffff;

const fn invalid(reason: &'static str) -> FontError {
    FontError::InvalidDataFile { reason }
}

const TRUNCATED: FontError = invalid("データが途中で終わっています");

/// 先頭の`N`バイトを取り出し、`rest`を残りにする。
fn take<const N: usize>(rest: &mut &[u8]) -> Result<[u8; N], FontError> {
    let (bytes, next) = rest.split_first_chunk().ok_or(TRUNCATED)?;
    *rest = next;
    Ok(*bytes)
}

fn take_u16(rest: &mut &[u8]) -> Result<u16, FontError> {
    take(rest).map(u16::from_le_bytes)
}

fn take_i16(rest: &mut &[u8]) -> Result<i16, FontError> {
    take(rest).map(i16::from_le_bytes)
}

fn take_u32(rest: &mut &[u8]) -> Result<u32, FontError> {
    take(rest).map(u32::from_le_bytes)
}

fn decode(data: &[u8]) -> Result<Vec<u8>, Error> {
    dxa_decode(data).map_err(|error| match error.kind() {
        io::ErrorKind::OutOfMemory => ImageError::OutOfMemory {
            // 展開後の大きさは、先頭の4バイトにある。
            bytes: take_u32(&mut &*data).map_or(0, |size| size as usize),
        }
        .into(),
        _ => invalid("圧縮されたデータが壊れています").into(),
    })
}

impl FontImageBitDepth {
    fn from_file(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Bit1),
            1 => Some(Self::Bit4),
            2 => Some(Self::Bit8),
            _ => None,
        }
    }

    fn to_file(self) -> u8 {
        match self {
            Self::Bit1 => 0,
            Self::Bit4 => 1,
            Self::Bit8 => 2,
        }
    }

    /// `width`画素の行に必要なバイト数。
    fn row_bytes(self, width: usize) -> usize {
        match self {
            Self::Bit1 => width.div_ceil(8),
            Self::Bit4 => width.div_ceil(2),
            Self::Bit8 => width,
        }
    }
}

/// `DX_CHARSET_…`の値を文字セットにする。知らない値は、区別しないものとみなす。
fn char_set_from_file(value: u16) -> CharSet {
    match value {
        1 => CharSet::ShiftJis,
        2 => CharSet::Hangeul,
        3 => CharSet::Big5,
        4 => CharSet::Gb2312,
        5 | 6 => CharSet::WesternEuropean,
        _ => CharSet::Default,
    }
}

/// 文字セットに当たる、`DX_CHARSET_…`と`DX_CHARCODEFORMAT_…`の値。
fn char_set_to_file(char_set: CharSet) -> (u16, u16) {
    match char_set {
        CharSet::Default => (0, NO_CHAR_CODE_FORMAT),
        CharSet::ShiftJis => (1, 932),
        CharSet::Hangeul => (2, 949),
        CharSet::Big5 => (3, 950),
        CharSet::Gb2312 => (4, 936),
        CharSet::WesternEuropean => (5, 1252),
    }
}

/// 1文字の情報。
#[derive(Debug, Clone, Copy)]
struct Entry {
    x: i16,
    y: i16,
    advance: i16,
    width: usize,
    height: usize,
    /// 画像の、ファイルの中での始まり。
    image: usize,
    pitch: usize,
    is_compressed: bool,
}

impl Entry {
    fn image_size(&self) -> Option<usize> {
        self.pitch.checked_mul(self.height)
    }
}

/// 読み込んだフォントデータファイル。
#[derive(Debug)]
pub(super) struct DataFile {
    pub(super) metrics: FontMetrics,
    /// 作るときに指定した、文字の大きさ。
    pub(super) size: u32,
    pub(super) thickness: u32,
    pub(super) italic: bool,
    bit_depth: FontImageBitDepth,
    /// ファイルの内容。
    data: Vec<u8>,
    entries: HashMap<char, Entry>,
}

impl DataFile {
    pub(super) fn parse(data: Vec<u8>) -> Result<Self, Error> {
        let mut header = data.as_slice();
        if take(&mut header)? != MAGIC {
            return Err(invalid("フォントデータファイルではありません").into());
        }
        let version = take_u16(&mut header)?;
        if version > VERSION {
            return Err(invalid("対応していない版です").into());
        }
        let _padding = take_u16(&mut header)?;
        let image_start = take_u32(&mut header)? as usize;
        // 画像の大きさの最大値。画像ごとに調べるので使わない。
        let _max_image_bytes = take_u32(&mut header)?;
        let char_num = take_u32(&mut header)?;
        let _char_ex_num = take_u32(&mut header)?;

        let table = decode(header)?;
        let mut rest = table.as_slice();
        let mut name = Vec::with_capacity(NAME_LEN);
        for _ in 0..NAME_LEN {
            name.push(take_u16(&mut rest)?);
        }
        let name_len = name.iter().position(|unit| *unit == 0);
        let name = String::from_utf16_lossy(&name[..name_len.unwrap_or(NAME_LEN)]);

        let thickness = take_u16(&mut rest)?.into();
        let size = take_u16(&mut rest)?.into();
        let height = take_u16(&mut rest)?.into();
        let add_height = take_u16(&mut rest)?.into();
        let [italic, _padding] = take(&mut rest)?;
        let max_width = take_u16(&mut rest)?.into();
        let char_set = char_set_from_file(take_u16(&mut rest)?);
        let _char_code_format = take_u16(&mut rest)?;
        let ascent = take_u16(&mut rest)?.into();
        let _padding = take_u16(&mut rest)?;
        let kerning_num = if version == 0 {
            0
        } else {
            let num = take_u32(&mut rest)?;
            take::<40>(&mut rest)?;
            num
        };
        let [bit_depth, ..] = take::<4>(&mut rest)?;
        take::<64>(&mut rest)?;
        let bit_depth = FontImageBitDepth::from_file(bit_depth)
            .ok_or(invalid("字形の画像のビット数が正しくありません"))?;
        if size == 0 || height == 0 {
            return Err(invalid("文字の大きさか高さが0です").into());
        }
        // 大きさの補正は、高さの一部である。
        if add_height >= height {
            return Err(invalid("大きさの補正が、文字の高さ以上です").into());
        }

        let mut entries = HashMap::new();
        for _ in 0..char_num {
            let code = take_u32(&mut rest)?;
            let [compressed, _padding] = take(&mut rest)?;
            let (x, y) = (take_i16(&mut rest)?, take_i16(&mut rest)?);
            let advance = take_i16(&mut rest)?;
            let (width, height) = (take_u16(&mut rest)?, take_u16(&mut rest)?);
            let address = take_u32(&mut rest)? as usize;
            let pitch = take_u32(&mut rest)? as usize;
            take::<8>(&mut rest)?;
            // DxLibは、サロゲートの範囲の番号も書き出す。文字列には現れないので、読み飛ばす。
            let Some(ch) = char::from_u32(code) else {
                continue;
            };
            let entry = Entry {
                x,
                y,
                advance,
                width: width.into(),
                height: height.into(),
                image: image_start.checked_add(address).ok_or(TRUNCATED)?,
                pitch,
                is_compressed: compressed != 0,
            };
            if entry.width > 0 && entry.height > 0 {
                if entry.pitch < bit_depth.row_bytes(entry.width) {
                    return Err(invalid("字形の画像の行が、字形の幅より短いです").into());
                }
                let image = data.get(entry.image..).ok_or(TRUNCATED)?;
                if !entry.is_compressed && entry.image_size().is_none_or(|size| size > image.len())
                {
                    return Err(TRUNCATED.into());
                }
            }
            // 同じ文字が2つ以上あれば、後のものを使う。原典も、U+FFFFまでの文字ではそうする。
            entries.insert(ch, entry);
        }

        let mut kerning = HashMap::new();
        for _ in 0..kerning_num {
            let (first, second) = (take_u32(&mut rest)?, take_u32(&mut rest)?);
            let amount = take(&mut rest).map(i32::from_le_bytes)?;
            let _padding = take_u32(&mut rest)?;
            if let (Some(first), Some(second)) = (char::from_u32(first), char::from_u32(second)) {
                // 同じ組が2つ以上あれば、原典と同じく、先のものを使う。
                kerning.entry((first, second)).or_insert(amount);
            }
        }
        Ok(Self {
            metrics: FontMetrics {
                char_set,
                name,
                font_type: match bit_depth {
                    FontImageBitDepth::Bit1 => FontType::Normal,
                    FontImageBitDepth::Bit4 => FontType::AntiAliasing4x4,
                    FontImageBitDepth::Bit8 => FontType::AntiAliasing8x8,
                },
                add_height,
                max_width,
                height,
                ascent,
                kerning,
            },
            size,
            thickness,
            italic: italic != 0,
            bit_depth,
            data,
            entries,
        })
    }

    pub(super) fn has_glyph(&self, ch: char) -> bool {
        self.entries.contains_key(&ch)
    }

    /// 文字の字形を得る。`bit16`は、16ビットの形式にするか。
    pub(super) fn glyph(&self, ch: char, bit16: bool) -> Result<GlyphShape, Error> {
        let entry = self
            .entries
            .get(&ch)
            .ok_or(FontError::GlyphNotFound { ch })?;
        let mut shape = GlyphShape {
            x: entry.x.into(),
            y: entry.y.into(),
            advance: entry.advance.into(),
            coverage: None,
        };
        if entry.width == 0 || entry.height == 0 || matches!(ch, ' ' | '\u{3000}') {
            return Ok(shape);
        }
        // 読み込んだときに調べたので、範囲の外にはならない。
        let image = self.data.get(entry.image..).ok_or(TRUNCATED)?;
        let size = entry.image_size().ok_or(TRUNCATED)?;
        let decoded;
        let image = if entry.is_compressed {
            // 展開する前に大きさを調べ、使わないデータのためにメモリを使わないようにする。
            if take_u32(&mut &*image)? as usize != size {
                return Err(invalid("字形の画像の大きさが正しくありません").into());
            }
            decoded = decode(image)?;
            decoded.as_slice()
        } else {
            image
        };
        let bitmap = Bitmap {
            width: entry.width,
            pitch: entry.pitch,
            data: image.get(..size).ok_or(TRUNCATED)?,
        };
        shape.coverage = Some(Coverage::from_file(&bitmap, self.bit_depth, bit16)?);
        Ok(shape)
    }
}

/// 書き出すフォントの情報。
pub(super) struct FontInfo<'a> {
    pub(super) metrics: &'a FontMetrics,
    pub(super) size: u32,
    pub(super) thickness: u32,
    pub(super) italic: bool,
    /// 8の倍数に切り上げるなどした、1文字の幅の上限。
    pub(super) max_width: i32,
    /// 偶数に切り上げた、文字の高さ。
    pub(super) height: i32,
}

/// 書き込んだ画像。
struct StoredImage {
    range: Range<usize>,
    is_compressed: bool,
}

/// 書き出すフォントデータファイルを組み立てる処理。
pub(super) struct DataFileBuilder {
    bit_depth: FontImageBitDepth,
    chars: HashSet<char>,
    char_ex_num: u32,
    /// 文字の情報の表。
    entries: Vec<u8>,
    images: Vec<u8>,
    /// 同じ画像を1つにまとめるための、内容のハッシュ値ごとの画像。
    stored: HashMap<u64, Vec<StoredImage>>,
    max_image_bytes: u32,
}

/// ファイルに書ける型の値にする。
fn fit<T, U: TryFrom<T>>(value: T) -> Result<U, FontError> {
    U::try_from(value).map_err(|_| FontError::DataFileTooLarge)
}

fn append(buffer: &mut Vec<u8>, data: &[u8]) -> Result<(), ImageError> {
    buffer
        .try_reserve(data.len())
        .map_err(|_| ImageError::OutOfMemory { bytes: data.len() })?;
    buffer.extend_from_slice(data);
    Ok(())
}

impl DataFileBuilder {
    pub(super) fn new(bit_depth: FontImageBitDepth) -> Self {
        Self {
            bit_depth,
            chars: HashSet::new(),
            char_ex_num: 0,
            entries: Vec::new(),
            images: Vec::new(),
            stored: HashMap::new(),
            max_image_bytes: 0,
        }
    }

    /// 縁のない字形を加える。すでに加えた文字なら、何もしない。
    pub(super) fn push(&mut self, ch: char, glyph: &Glyph) -> Result<(), Error> {
        if self.chars.contains(&ch) {
            return Ok(());
        }
        let (width, height) = glyph.size();
        let pitch = self.bit_depth.row_bytes(width as usize);
        let image = match &glyph.body {
            Some(body) => pack(body, self.bit_depth, pitch)?,
            None => Vec::new(),
        };
        let stored = self.store(&image)?;
        let mut entry = Vec::with_capacity(32);
        entry.extend(u32::from(ch).to_le_bytes());
        entry.extend([u8::from(stored.is_compressed), 0]);
        for value in [glyph.x, glyph.y, glyph.advance] {
            entry.extend(fit::<_, i16>(value)?.to_le_bytes());
        }
        for value in [width, height] {
            entry.extend(fit::<_, u16>(value)?.to_le_bytes());
        }
        entry.extend(fit::<_, u32>(stored.range.start)?.to_le_bytes());
        entry.extend(fit::<_, u32>(pitch)?.to_le_bytes());
        entry.extend([0; 8]);
        append(&mut self.entries, &entry)?;
        self.chars.insert(ch);
        self.char_ex_num += u32::from(u32::from(ch) > 0xffff);
        self.max_image_bytes = self.max_image_bytes.max(fit(image.len())?);
        Ok(())
    }

    /// 画像を、小さくなるなら圧縮して書き込む。同じ画像があれば、それを使う。
    fn store(&mut self, image: &[u8]) -> Result<StoredImage, Error> {
        let encoded = dxa_encode(image).map_err(|_| FontError::DataFileTooLarge)?;
        let is_compressed = encoded.len() < image.len();
        let data = if is_compressed { &encoded } else { image };
        let mut hasher = DefaultHasher::new();
        (is_compressed, data).hash(&mut hasher);
        let same_hash = self.stored.entry(hasher.finish()).or_default();
        let same = same_hash.iter().find(|stored| {
            stored.is_compressed == is_compressed && self.images[stored.range.clone()] == *data
        });
        let range = if let Some(stored) = same {
            stored.range.clone()
        } else {
            let start = self.images.len();
            append(&mut self.images, data)?;
            let range = start..self.images.len();
            same_hash.push(StoredImage {
                range: range.clone(),
                is_compressed,
            });
            range
        };
        Ok(StoredImage {
            range,
            is_compressed,
        })
    }

    /// ファイルの、画像より前の部分と、画像を返す。
    pub(super) fn finish(self, info: &FontInfo<'_>) -> Result<(Vec<u8>, Vec<u8>), Error> {
        let metrics = info.metrics;
        let mut kerning: Vec<_> = metrics
            .kerning
            .iter()
            .filter(|((first, second), _)| {
                self.chars.contains(first) && self.chars.contains(second)
            })
            .map(|(pair, amount)| (*pair, *amount))
            .collect();
        // DxLibは、1つ目の文字が同じ組が続いているものとして探す。
        kerning.sort_unstable();

        let mut table = Vec::new();
        let name: Vec<u16> = metrics.name.encode_utf16().collect();
        if name.len() >= NAME_LEN {
            return Err(FontError::DataFileTooLarge.into());
        }
        for i in 0..NAME_LEN {
            table.extend(name.get(i).copied().unwrap_or(0).to_le_bytes());
        }
        let mut put = |value: u16| table.extend(value.to_le_bytes());
        let (char_set, char_code_format) = char_set_to_file(metrics.char_set);
        put(fit(info.thickness)?);
        put(fit(info.size)?);
        put(fit(info.height)?);
        put(fit(metrics.add_height)?);
        put(info.italic.into());
        put(fit(info.max_width)?);
        put(char_set);
        put(char_code_format);
        put(fit(metrics.ascent)?);
        put(0);
        table.extend(fit::<_, u32>(kerning.len())?.to_le_bytes());
        table.extend([0; 40]);
        table.extend([self.bit_depth.to_file(), 0, 0, 0]);
        table.extend([0; 64]);
        append(&mut table, &self.entries)?;
        for ((first, second), amount) in kerning {
            table.extend(u32::from(first).to_le_bytes());
            table.extend(u32::from(second).to_le_bytes());
            table.extend(amount.to_le_bytes());
            table.extend([0; 4]);
        }
        let table = dxa_encode(&table).map_err(|_| FontError::DataFileTooLarge)?;

        let mut file = Vec::with_capacity(HEADER_SIZE + table.len());
        file.extend(MAGIC);
        file.extend(VERSION.to_le_bytes());
        file.extend([0; 2]);
        for value in [
            fit(HEADER_SIZE + table.len())?,
            self.max_image_bytes,
            fit(self.chars.len())?,
            self.char_ex_num,
        ] {
            file.extend(value.to_le_bytes());
        }
        debug_assert_eq!(file.len(), HEADER_SIZE);
        file.extend(table);
        // 画像の始まりは、ファイルの始まりからの位置も、32ビットで表せなければならない。
        fit::<_, u32>(file.len() + self.images.len())?;
        Ok((file, self.images))
    }
}

/// 画像のアルファを、行が`pitch`バイトの画像に詰める。
fn pack(
    image: &BaseImage,
    bit_depth: FontImageBitDepth,
    pitch: usize,
) -> Result<Vec<u8>, ImageError> {
    let mut data = super::raster::zeroed(pitch * image.height() as usize)?;
    for (y, row) in data.chunks_exact_mut(pitch.max(1)).enumerate() {
        for x in 0..image.width() as usize {
            let alpha = image.get_pixel(x as i32, y as i32)?.a;
            match bit_depth {
                FontImageBitDepth::Bit1 => {
                    if alpha != 0 {
                        row[x / 8] |= 0x80 >> (x % 8);
                    }
                }
                // 左の画素が、上位の4ビットになる。
                FontImageBitDepth::Bit4 => row[x / 2] |= (alpha >> 4) << (4 - x % 2 * 4),
                FontImageBitDepth::Bit8 => row[x] = alpha,
            }
        }
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::{BaseImage, ColorData};

    fn glyph(x: i32, y: i32, advance: i32, size: Option<(u32, u32)>) -> Glyph {
        Glyph {
            x,
            y,
            advance,
            body: size
                .map(|(width, height)| BaseImage::new(width, height, ColorData::ARGB8).unwrap()),
            edge: None,
            slot: Cell::new(None),
        }
    }

    /// 位置と幅は符号付き、大きさは符号なしの16ビットで書く。
    #[test]
    fn 書けない値を拒む() {
        let push = |glyph: &Glyph| DataFileBuilder::new(FontImageBitDepth::Bit1).push('a', glyph);
        let too_large = Err(Error::Font(FontError::DataFileTooLarge));
        for (value, is_valid) in [
            (32767, true),
            (32768, false),
            (-32768, true),
            (-32769, false),
        ] {
            for glyph in [
                glyph(value, 0, 0, None),
                glyph(0, value, 0, None),
                glyph(0, 0, value, None),
            ] {
                let expected = if is_valid { Ok(()) } else { too_large.clone() };
                assert_eq!(push(&glyph), expected, "{value}");
            }
        }
        for (size, is_valid) in [
            ((65535, 1), true),
            ((65536, 1), false),
            ((1, 65535), true),
            ((1, 65536), false),
        ] {
            let expected = if is_valid { Ok(()) } else { too_large.clone() };
            assert_eq!(push(&glyph(0, 0, 0, Some(size))), expected, "{size:?}");
        }
    }
}
