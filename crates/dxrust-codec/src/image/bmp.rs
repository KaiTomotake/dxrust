//! BMP形式です。

use dxrust_core::{BaseImage, ColorData, ColorU8, ImageData, PackedFormat, Palette};

use super::{GraphImage, ImageFileError, Reader, check_size, pixel_data, reserve};

const FORMAT: &str = "BMP";
/// `BITMAPFILEHEADER`の大きさ。
const FILE_HEADER_SIZE: usize = 14;
/// `BITMAPCOREHEADER`の大きさ。
const CORE_HEADER_SIZE: u32 = 12;
/// `BITMAPINFOHEADER`の大きさ。
const INFO_HEADER_SIZE: u32 = 40;

const BI_RGB: u32 = 0;
const BI_RLE8: u32 = 1;
const BI_RLE4: u32 = 2;
const BI_BITFIELDS: u32 = 3;

const fn invalid(reason: &'static str) -> ImageFileError {
    ImageFileError::InvalidData {
        format: FORMAT,
        reason,
    }
}

const fn unsupported(reason: &'static str) -> ImageFileError {
    ImageFileError::Unsupported {
        format: FORMAT,
        reason,
    }
}

/// 画素のデータの形式と、大きさです。`BITMAPINFO`から[`BmpHeader::new`]で作ります。
#[derive(Debug, Clone)]
pub struct BmpHeader {
    width: u32,
    height: u32,
    /// 上の行から順に並んでいるか。
    top_down: bool,
    pixels: Pixels,
}

#[derive(Debug, Clone)]
enum Pixels {
    /// 1画素が1、4、8ビットのパレット番号。
    Palette {
        bits: u32,
        rle: bool,
        palette: Box<Palette>,
    },
    Packed(PackedFormat),
}

/// [`BmpHeader::new`]に渡す、`BITMAPINFO`の内容です。
#[derive(Debug, Clone, Copy)]
pub struct BitmapInfo<'a> {
    /// `biWidth`。
    pub width: i32,
    /// `biHeight`。正なら下の行から、負なら上の行から順に並びます。
    pub height: i32,
    /// `biBitCount`。
    pub bit_count: u16,
    /// `biCompression`。
    pub compression: u32,
    /// `BI_BITFIELDS`のときの、赤、緑、青、アルファのマスク。
    pub masks: [u32; 4],
    /// パレットの色。足りない番号の色は黒にします。
    pub colors: &'a [ColorU8],
    /// `BI_RGB`の32ビットの形式。上位の8ビットをアルファとみなすかを決めます。
    pub rgb32: PackedFormat,
}

impl BmpHeader {
    /// `BITMAPINFO`の内容を確かめて作ります。
    ///
    /// # Errors
    ///
    /// - 大きさが0以下か、大きすぎるとき: [`ImageFileError::Image`]か[`ImageFileError::InvalidData`]
    /// - マスクが不正なとき: [`ImageFileError::InvalidData`]
    /// - ビット数と圧縮方法の組み合わせに対応していないとき: [`ImageFileError::Unsupported`]
    pub fn new(info: &BitmapInfo<'_>) -> Result<Self, ImageFileError> {
        let width = u32::try_from(info.width).map_err(|_| invalid("幅が負です"))?;
        let height = info.height.unsigned_abs();
        check_size(width, height)?;
        let palette = |bits: u32, rle| {
            let mut palette = Palette::new([ColorU8::new(0, 0, 0, 255); 256]);
            for (index, color) in (0..1_usize << bits).zip(info.colors) {
                palette[index as u8] = ColorU8 { a: 255, ..*color };
            }
            Pixels::Palette {
                bits,
                rle,
                palette: Box::new(palette),
            }
        };
        let pixels = match (info.compression, info.bit_count) {
            (BI_RGB, bits @ (1 | 4 | 8)) => palette(bits.into(), false),
            (BI_RLE8, 8) => palette(8, true),
            (BI_RLE4, 4) => palette(4, true),
            (BI_RGB, 16) => Pixels::Packed(PackedFormat::X1R5G5B5),
            (BI_RGB, 24) => Pixels::Packed(PackedFormat::RGB8),
            (BI_RGB, 32) => Pixels::Packed(info.rgb32),
            (BI_BITFIELDS, bits @ (16 | 32)) => {
                let [r, g, b, a] = info.masks;
                let format = PackedFormat::new(bits as u8, r, g, b, a);
                Pixels::Packed(format.map_err(|_| invalid("色のマスクが不正です"))?)
            }
            _ => return Err(unsupported("ビット数と圧縮方法の組み合わせ")),
        };
        Ok(Self {
            width,
            height,
            top_down: info.height < 0,
            pixels,
        })
    }

    /// 画素のデータから、イメージを作ります。
    ///
    /// 行は上から順に並べ直します。パレットを使う形式は、[`ColorData::PAL8`]になります。
    /// 圧縮したデータのうち、画像からはみ出す画素は捨てます。
    ///
    /// # Errors
    ///
    /// - データが足りないとき: [`ImageFileError::Truncated`]
    /// - メモリが足りないとき: [`ImageFileError::Image`]
    pub fn decode(&self, data: &[u8]) -> Result<BaseImage, ImageFileError> {
        let mut image = match &self.pixels {
            Pixels::Palette { bits, rle, palette } => {
                let mut image = if *rle {
                    self.decode_rle(data, *bits)?
                } else {
                    self.decode_rows(data, *bits, ColorData::PAL8)?
                };
                if let Some(dest) = image.palette_mut() {
                    dest.clone_from(palette);
                }
                image
            }
            Pixels::Packed(format) => {
                self.decode_rows(data, format.color_bit_depth().into(), (*format).into())?
            }
        };
        if !self.top_down {
            image.reverse_v();
        }
        Ok(image)
    }

    /// 圧縮していないデータを、格納されている順に並べる。
    fn decode_rows(
        &self,
        data: &[u8],
        bits: u32,
        color_data: ColorData,
    ) -> Result<BaseImage, ImageFileError> {
        let row_bits = u64::from(self.width) * u64::from(bits);
        let row = row_bits.div_ceil(8) as usize;
        let pitch = row_bits.div_ceil(32) as usize * 4;
        let data = pixel_data(&Reader::new(FORMAT, data), self.height, pitch, row)?;
        let mut image = BaseImage::new(self.width, self.height, color_data)?;
        let dest_pitch = image.pitch();
        let rows = image.data_mut().chunks_exact_mut(dest_pitch);
        for (dest, src) in rows.zip(data.chunks(pitch)) {
            if bits >= 8 {
                dest[..row].copy_from_slice(&src[..row]);
                continue;
            }
            let count = (8 / bits) as usize;
            for (x, dest) in dest.iter_mut().take(self.width as usize).enumerate() {
                // 上位のビットが左の画素になる。
                let shift = 8 - bits * (x % count + 1) as u32;
                *dest = (src[x / count] >> shift) & ((1 << bits) - 1);
            }
        }
        Ok(image)
    }

    /// 連長圧縮したデータを、格納されている順に並べる。書かれなかった画素は0になる。
    fn decode_rle(&self, data: &[u8], bits: u32) -> Result<BaseImage, ImageFileError> {
        let mut reader = Reader::new(FORMAT, data);
        let mut image = BaseImage::new(self.width, self.height, ColorData::PAL8)?;
        let (pitch, width) = (image.pitch(), self.width as usize);
        let pixels = image.data_mut();
        // 4ビットでは、1バイトの上位が左の画素になる。
        let pixel = |bytes: &[u8], index: usize| match bits {
            4 => (bytes[index / 2] >> (4 - index % 2 * 4)) & 0xf,
            _ => bytes[index],
        };
        let (mut x, mut y) = (0_usize, 0_usize);
        // 最後の行が終われば、終端の符号がなくてもよい。
        while y < self.height as usize {
            let (count, value) = (reader.u8()?, reader.u8()?);
            let (len, bytes, repeat) = match (count, value) {
                (0, 0) => {
                    (x, y) = (0, y + 1);
                    continue;
                }
                (0, 1) => break,
                (0, 2) => {
                    x = x.saturating_add(reader.u8()?.into());
                    y = y.saturating_add(reader.u8()?.into());
                    continue;
                }
                (0, len) => {
                    let len = usize::from(len);
                    let bytes = (len * bits as usize).div_ceil(8);
                    // 2バイトの倍数になるように、余白がある。
                    let bytes = &reader.take(bytes.next_multiple_of(2))?[..bytes];
                    (len, bytes, false)
                }
                (len, _) => (usize::from(len), &[value][..], true),
            };
            // 行を4の倍数の幅に広げて圧縮したファイルがあるため、右端からはみ出す画素は捨てる。
            let end = x.saturating_add(len);
            let row = &mut pixels[y * pitch..][..width];
            for (index, dest) in row[x.min(width)..end.min(width)].iter_mut().enumerate() {
                *dest = match (repeat, bits) {
                    (true, 4) => pixel(bytes, index % 2),
                    (true, _) => value,
                    (false, _) => pixel(bytes, index),
                };
            }
            x = end;
        }
        Ok(image)
    }
}

/// ファイルのヘッダーと、画素のデータを読む位置。
fn read_header(data: &[u8]) -> Result<(BmpHeader, Reader<'_>), ImageFileError> {
    let offset = Reader::at(FORMAT, data, 10_usize)?.u32()?;
    let reader = Reader::at(FORMAT, data, FILE_HEADER_SIZE)?;
    // `BITMAPFILEHEADER`からの位置を、その直後からの位置に直す。
    let offset = u64::from(offset).saturating_sub(FILE_HEADER_SIZE as u64);
    read_info(reader.rest(), Some(offset), PackedFormat::ARGB8)
}

/// `BITMAPINFO`と、画素のデータを読む位置。`offset`は`data`の先頭から画素のデータまでのバイト数で、
/// `None`なら、画素のデータはパレットの直後にある。
fn read_info(
    data: &[u8],
    offset: Option<u64>,
    rgb32: PackedFormat,
) -> Result<(BmpHeader, Reader<'_>), ImageFileError> {
    let mut reader = Reader::new(FORMAT, data);
    let header_size = reader.u32()?;
    let core = header_size == CORE_HEADER_SIZE;
    let (width, height) = if core {
        (reader.u16()?.into(), reader.u16()?.into())
    } else if header_size >= INFO_HEADER_SIZE {
        (reader.u32()? as i32, reader.u32()? as i32)
    } else {
        return Err(unsupported("ヘッダーの種類"));
    };
    let _planes = reader.u16()?;
    let bit_count = reader.u16()?;
    let (mut compression, mut color_count) = (BI_RGB, 0);
    if !core {
        compression = reader.u32()?;
        // biSizeImage、biXPelsPerMeter、biYPelsPerMeter
        reader.take(12)?;
        color_count = reader.u32()?;
        // biClrImportant
        reader.take(4)?;
    }
    let mut masks = [0; 4];
    let mut mask_byte = 0;
    if compression == BI_BITFIELDS {
        // アルファのマスクは、`BITMAPV3INFOHEADER`以降だけにある。
        let count = if header_size >= 56 { 4 } else { 3 };
        for mask in &mut masks[..count] {
            *mask = reader.u32()?;
        }
        // `BITMAPINFOHEADER`では、マスクがヘッダーの後に続く。
        if header_size == INFO_HEADER_SIZE {
            mask_byte = 12;
        }
    }
    let start = u64::from(header_size);
    let color_size = if core { 3 } else { 4 };
    let color_count = match (bit_count, color_count) {
        (0..=8, 0) => 1_u64 << bit_count,
        (0..=8, count) => (1_u64 << bit_count).min(count.into()),
        // パレットを使わない形式でも、表示用の色が並んでいることがある。
        (_, count) => count.into(),
    };
    let offset = offset.unwrap_or(start + mask_byte + color_count * color_size);
    let colors = if bit_count <= 8 {
        // 画素のデータと重なる部分は、パレットではない。
        let count = color_count.min(offset.saturating_sub(start) / color_size);
        let mut colors = Reader::at(FORMAT, data, start)?;
        colors
            .take((count * color_size) as usize)?
            .chunks_exact(color_size as usize)
            .map(|color| ColorU8::new(color[2], color[1], color[0], 255))
            .collect()
    } else {
        vec![]
    };
    let header = BmpHeader::new(&BitmapInfo {
        width,
        height,
        bit_count,
        compression,
        masks,
        colors: &colors,
        rgb32,
    })?;
    if offset < start {
        return Err(invalid("画素のデータの位置がヘッダーと重なっています"));
    }
    Ok((header, Reader::at(FORMAT, data, offset)?))
}

pub(super) fn size(data: &[u8]) -> Result<(u32, u32), ImageFileError> {
    let (header, _) = read_header(data)?;
    Ok((header.width, header.height))
}

pub(super) fn load(data: &[u8]) -> Result<GraphImage, ImageFileError> {
    let (header, reader) = read_header(data)?;
    Ok(header.decode(reader.rest())?.into())
}

/// `BITMAPINFO`の直後に画素のデータが続くデータから、イメージを作ります。
///
/// ビットマップ(`RT_BITMAP`)のリソースと、クリップボードの`CF_DIB`の形式です。
/// BMPファイルから、先頭の`BITMAPFILEHEADER`を除いたものに当たります。
/// `BI_RGB`の32ビットの形式は、[`ColorData::XRGB8`]になります。
///
/// # Errors
///
/// - ヘッダーか画素のデータが不正なとき: [`BmpHeader::new`]と同じエラー
/// - データが足りないとき: [`ImageFileError::Truncated`]
/// - メモリが足りないとき: [`ImageFileError::Image`]
pub fn load_dib(data: &[u8]) -> Result<BaseImage, ImageFileError> {
    let (header, reader) = read_info(data, None, PackedFormat::XRGB8)?;
    header.decode(reader.rest())
}

/// イメージを、BMPファイルの内容に変換します。
///
/// パレットを持つ形式は8ビット、ほかの形式は24ビットで保存します。アルファは保存しません。
///
/// # Errors
///
/// - ファイルの大きさが4GiB以上になるとき: [`ImageFileError::Unsupported`]
/// - 変換するためのメモリが足りないとき: [`ImageFileError::Image`]
pub fn encode<D: ImageData>(image: &BaseImage<D>) -> Result<Vec<u8>, ImageFileError> {
    let (width, height) = (image.width(), image.height());
    let row = u64::from(width) * if image.palette().is_some() { 1 } else { 3 };
    let pitch = row.next_multiple_of(4);
    let colors: &[ColorU8] = image.palette().map_or(&[], |palette| palette.colors());
    let offset = FILE_HEADER_SIZE as u32 + INFO_HEADER_SIZE + colors.len() as u32 * 4;
    let file_size = file_size(pitch, height, offset).ok_or(unsupported("4GiB以上のファイル"))?;

    let converted;
    let (src, src_pitch) = if colors.is_empty() {
        let mut full_color = BaseImage::new(width, height, ColorData::RGB8)?;
        image.blt(&mut full_color, 0, 0);
        converted = full_color;
        (converted.data(), converted.pitch())
    } else {
        (image.data(), image.pitch())
    };

    let mut file = Vec::new();
    reserve(&mut file, file_size as usize)?;
    file.extend(b"BM");
    for value in [file_size, 0, offset, INFO_HEADER_SIZE, width, height] {
        file.extend(value.to_le_bytes());
    }
    file.extend(1_u16.to_le_bytes());
    file.extend(if colors.is_empty() { 24_u16 } else { 8 }.to_le_bytes());
    // biCompressionからbiClrImportantまで。
    file.extend([0; 24]);
    for color in colors {
        file.extend([color.b, color.g, color.r, 0]);
    }
    // 下の行から順に並べる。
    for line in src.chunks(src_pitch).take(height as usize).rev() {
        file.extend(&line[..row as usize]);
        file.resize(file.len() + (pitch - row) as usize, 0);
    }
    Ok(file)
}

/// ファイル全体のバイト数。32ビットに収まらなければ`None`を返す。
fn file_size(pitch: u64, height: u32, offset: u32) -> Option<u32> {
    let bytes = pitch.checked_mul(height.into())?;
    u32::try_from(bytes.checked_add(offset.into())?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 保存するファイルの大きさの上限() {
        assert_eq!(file_size(12, 2, 54), Some(78));
        let max = u32::MAX - 54;
        assert_eq!(file_size(1, max, 54), Some(u32::MAX));
        assert_eq!(file_size(1, max + 1, 54), None);
        assert_eq!(file_size(u64::MAX, 2, 54), None);
    }
}
