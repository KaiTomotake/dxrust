//! TGA形式です。

use std::borrow::Cow;

use dxrust_core::{BaseImage, PackedFormat};

use super::{GraphImage, ImageFileError, Reader, check_size, reserve};

const FORMAT: &str = "TGA";
const HEADER_SIZE: usize = 18;

struct Header<'a> {
    width: u32,
    height: u32,
    format: PackedFormat,
    indexed: bool,
    rle: bool,
    /// 画素が右から左に並んでいるか。
    right_to_left: bool,
    /// 行が下から上に並んでいるか。
    bottom_up: bool,
    palette_origin: usize,
    palette_bytes: usize,
    /// ヘッダーの後のデータ。
    rest: Reader<'a>,
}

/// TGAとして読めるヘッダーなら`Some`を返す。
fn read_header(data: &[u8]) -> Option<Header<'_>> {
    let (header, rest) = data.split_first_chunk::<HEADER_SIZE>()?;
    let word = |index| u16::from_le_bytes([header[index], header[index + 1]]);
    let [id_length, use_color_map, image_type, ..] = *header;
    let (indexed, rle) = match image_type {
        1 => (true, false),
        2 => (false, false),
        9 => (true, true),
        10 => (false, true),
        _ => return None,
    };
    let (palette_bit_depth, bit_depth, descriptor) = (header[7], header[16], header[17]);
    let format = match if indexed {
        palette_bit_depth
    } else {
        bit_depth
    } {
        16 => PackedFormat::X1R5G5B5,
        24 => PackedFormat::RGB8,
        32 => PackedFormat::ARGB8,
        _ => return None,
    };
    let (x_origin, y_origin, width, height) = (word(8), word(10), word(12), word(14));
    let valid = use_color_map <= 1
        && (!indexed || bit_depth == 8)
        && (x_origin, y_origin) == (0, 0)
        && width != 0
        && height != 0;
    // パレットを使わない画像にもパレットを付けられる。
    let palette_bytes = if indexed || use_color_map == 1 {
        usize::from(word(5)) * usize::from(palette_bit_depth).div_ceil(8)
    } else {
        0
    };
    valid.then(|| Header {
        width: width.into(),
        height: height.into(),
        format,
        indexed,
        rle,
        right_to_left: descriptor & 0x10 != 0,
        bottom_up: descriptor & 0x20 == 0,
        palette_origin: word(3).into(),
        palette_bytes,
        // 画像の説明を読み飛ばす。足りなければ、続きを読むときに`Truncated`になる。
        rest: Reader::new(FORMAT, rest.get(id_length.into()..).unwrap_or_default()),
    })
}

pub(super) fn matches(data: &[u8]) -> bool {
    read_header(data).is_some()
}

pub(super) fn size(data: &[u8]) -> Result<(u32, u32), ImageFileError> {
    let header = read_header(data).ok_or(ImageFileError::UnknownFormat)?;
    check_size(header.width, header.height)?;
    Ok((header.width, header.height))
}

pub(super) fn load(data: &[u8]) -> Result<GraphImage, ImageFileError> {
    let mut header = read_header(data).ok_or(ImageFileError::UnknownFormat)?;
    let (width, height) = (header.width, header.height);
    check_size(width, height)?;
    let pixel_byte = header.format.pixel_byte();
    let palette = header.rest.take(header.palette_bytes)?;
    let count = width as usize * height as usize;
    let unit = if header.indexed { 1 } else { pixel_byte };
    let pixels = if header.rle {
        expand(header.rest, count, unit)?.into()
    } else {
        Cow::Borrowed(header.rest.take(count * unit)?)
    };

    let mut image = BaseImage::new(width, height, header.format.into())?;
    let pitch = image.pitch();
    let rows = image.data_mut().chunks_exact_mut(pitch);
    for (dest, src) in rows.zip(pixels.chunks_exact(width as usize * unit)) {
        if !header.indexed {
            dest[..src.len()].copy_from_slice(src);
            continue;
        }
        for (dest, &index) in dest.chunks_exact_mut(pixel_byte).zip(src) {
            // パレットにない番号の画素は0にする。
            let color = usize::from(index)
                .checked_sub(header.palette_origin)
                .and_then(|index| palette.chunks_exact(pixel_byte).nth(index));
            if let Some(color) = color {
                dest.copy_from_slice(color);
            }
        }
    }
    if header.right_to_left {
        image.reverse_h();
    }
    if header.bottom_up {
        image.reverse_v();
    }
    Ok(image.into())
}

/// 連長圧縮した、1画素が`unit`バイトの`count`個の画素を展開する。
fn expand(mut reader: Reader<'_>, count: usize, unit: usize) -> Result<Vec<u8>, ImageFileError> {
    // 1つの符号で表せるのは128画素まで。明らかに足りなければ、メモリを確保する前に失敗させる。
    if count.div_ceil(128) * (1 + unit) > reader.rest().len() {
        return Err(reader.truncated());
    }
    let bytes = count * unit;
    let mut pixels = Vec::new();
    reserve(&mut pixels, bytes)?;
    while pixels.len() < bytes {
        let code = reader.u8()?;
        let len = usize::from(code & 0x7f) + 1;
        if pixels.len() + len * unit > bytes {
            return Err(ImageFileError::InvalidData {
                format: FORMAT,
                reason: "圧縮した画素の数が画像の大きさを超えています",
            });
        }
        if code & 0x80 == 0 {
            pixels.extend(reader.take(len * unit)?);
        } else {
            pixels.extend(reader.take(unit)?.repeat(len));
        }
    }
    Ok(pixels)
}
