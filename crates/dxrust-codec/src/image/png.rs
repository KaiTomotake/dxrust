//! PNG形式です。

use std::io::{Cursor, ErrorKind};

use dxrust_core::{BaseImage, ColorData, ColorU8, ImageData, ImageError, Palette};
use png::{
    ColorType,
    DecodeOptions,
    Decoder,
    DecodingError,
    DeflateCompression,
    Encoder,
    EncodingError,
    Filter,
    Limits,
};

use super::{
    GraphImage,
    ImageFileError,
    ImageSize,
    check_size,
    convert_tight,
    reserve,
    sample,
    sample_to_u8,
};

const FORMAT: &str = "PNG";
pub(super) const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

const fn invalid(reason: &'static str) -> ImageFileError {
    ImageFileError::InvalidData {
        format: FORMAT,
        reason,
    }
}

fn decode_error(error: DecodingError) -> ImageFileError {
    match error {
        DecodingError::IoError(error) if error.kind() == ErrorKind::UnexpectedEof => {
            ImageFileError::Truncated { format: FORMAT }
        }
        _ => invalid("チャンクか圧縮したデータが壊れています"),
    }
}

fn decoder(data: &[u8]) -> Decoder<Cursor<&[u8]>> {
    let mut options = DecodeOptions::default();
    // 既定値では、画素のデータと、透明にする色などの補助的なチャンクの誤りを見逃す。
    options.set_ignore_adler32(false);
    options.set_skip_ancillary_crc_failures(false);
    // 使わないチャンクは展開しない。小さなデータから大量のメモリを使うのを防ぐ。
    options.set_ignore_text_chunk(true);
    options.set_ignore_iccp_chunk(true);
    let mut decoder = Decoder::new_with_options(Cursor::new(data), options);
    // 画像の大きさは`check_size`で制限する。
    decoder.set_limits(Limits { bytes: usize::MAX });
    decoder
}

fn header_size(decoder: &mut Decoder<Cursor<&[u8]>>) -> Result<ImageSize, ImageFileError> {
    let info = decoder.read_header_info().map_err(decode_error)?;
    check_size(info.width, info.height)?;
    Ok((info.width, info.height))
}

pub(super) fn size(data: &[u8]) -> Result<ImageSize, ImageFileError> {
    header_size(&mut decoder(data))
}

pub(super) fn load(data: &[u8]) -> Result<GraphImage, ImageFileError> {
    let mut decoder = decoder(data);
    let (width, height) = header_size(&mut decoder)?;
    let mut reader = decoder.read_info().map_err(decode_error)?;
    let too_large = ImageError::InvalidSize { width, height };
    let len = reader.output_buffer_size().ok_or(too_large.clone())?;
    let mut data = Vec::new();
    reserve(&mut data, len)?;
    data.resize(len, 0);
    let output = reader.next_frame(&mut data).map_err(decode_error)?;
    // 最後のチャンクまで確かめ、途中で終わるファイルを`Error`にする。
    reader.finish().map_err(decode_error)?;
    if (output.width, output.height) != (width, height) {
        return Err(invalid("最初のフレームの大きさが画像と異なります"));
    }

    let info = reader.info();
    let trans = info.trns.as_deref();
    let (color_type, depth) = (info.color_type, info.bit_depth as u8);
    let (color_data, palette) = match (color_type, trans) {
        (ColorType::Indexed, _) => {
            let colors = info.palette.as_deref().ok_or(invalid("PLTEがありません"))?;
            let palette = read_palette(colors, trans.unwrap_or_default());
            let alpha = trans.is_some();
            (ColorData::Palette8 { alpha }, Some(palette))
        }
        (ColorType::Grayscale, None) => (ColorData::PAL8, Some(Palette::gray())),
        (ColorType::Rgb, None) => (ColorData::RGB8, None),
        _ => (ColorData::ARGB8, None),
    };
    let trans_color = trans.map(|trans| read_trans_color(trans, depth));

    let channels = color_type.samples();
    let pitch = width as usize * color_data.pixel_byte();
    let mut pixels = Vec::new();
    reserve(
        &mut pixels,
        pitch.checked_mul(height as usize).ok_or(too_large)?,
    )?;
    for row in data.chunks(output.line_size) {
        for x in 0..width as usize {
            let raw = |channel| sample(row, depth, x * channels + channel, u16::from_be_bytes);
            let value = |channel| sample_to_u8(raw(channel), depth);
            let alpha = |trans: [u16; 3], raw: [u16; 3]| if raw == trans { 0 } else { 255 };
            match (color_type, trans_color) {
                (ColorType::Indexed, _) => pixels.push(raw(0) as u8),
                (ColorType::Grayscale, None) => pixels.push(value(0)),
                (ColorType::Grayscale, Some(trans)) => {
                    let gray = value(0);
                    pixels.extend([gray, gray, gray, alpha(trans, [raw(0); 3])]);
                }
                (ColorType::GrayscaleAlpha, _) => {
                    let gray = value(0);
                    pixels.extend([gray, gray, gray, value(1)]);
                }
                (ColorType::Rgb, None) => pixels.extend([value(2), value(1), value(0)]),
                (ColorType::Rgb, Some(trans)) => {
                    let alpha = alpha(trans, [raw(0), raw(1), raw(2)]);
                    pixels.extend([value(2), value(1), value(0), alpha]);
                }
                (ColorType::Rgba, _) => {
                    pixels.extend([value(2), value(1), value(0), value(3)]);
                }
            }
        }
    }
    let mut image = BaseImage::from_raw(width, height, color_data, pitch, pixels)?;
    if let (Some(dest), Some(palette)) = (image.palette_mut(), palette) {
        *dest = palette;
    }
    Ok(image.into())
}

/// `PLTE`と`tRNS`の内容からパレットを作る。足りない色は不透明な黒にする。
fn read_palette(colors: &[u8], alphas: &[u8]) -> Palette {
    let mut palette = Palette::new([ColorU8::new(0, 0, 0, 255); 256]);
    for (index, [r, g, b]) in (0..=255).zip(colors.as_chunks().0) {
        let alpha = alphas.get(usize::from(index)).copied().unwrap_or(255);
        palette[index] = ColorU8::new(*r, *g, *b, alpha);
    }
    palette
}

/// 透明にする色。`png`は、16ビットの形式では2バイト、ほかの形式では1バイトの成分を並べて返す。
fn read_trans_color(trans: &[u8], depth: u8) -> [u16; 3] {
    let count = trans.len() * 8 / usize::from(depth.max(8));
    std::array::from_fn(|channel| {
        // グレースケールの成分は1つだけなので、3つに複製する。
        let index = if count < 3 { 0 } else { channel };
        if count == 0 {
            0
        } else {
            sample(trans, depth.max(8), index, u16::from_be_bytes)
        }
    })
}

/// イメージをPNGファイルの内容に変換します。
///
/// アルファを持つ形式は32ビット、ほかの形式は24ビットで保存します。パレットは使いません。
/// `compression_level`は圧縮率で、0なら圧縮せず、9で最も小さくします。9より大きい値は9とみなします。
///
/// # Errors
///
/// - メモリが足りないとき: [`ImageError::OutOfMemory`]
/// - 大きすぎるとき: [`ImageError::InvalidSize`]
pub fn encode<D: ImageData>(
    image: &BaseImage<D>,
    compression_level: u8,
) -> Result<Vec<u8>, ImageFileError> {
    let (width, height) = (image.width(), image.height());
    // メモリ上で、赤、緑、青、アルファの順に並ぶ形式。
    let (color_type, color_data) = if image.color_data().has_alpha() {
        (ColorType::Rgba, ColorData::ABGR8)
    } else {
        (ColorType::Rgb, ColorData::BGR8)
    };
    let pixels = convert_tight(image, color_data)?;
    let mut file = Vec::new();
    let mut encoder = Encoder::new(&mut file, width, height);
    encoder.set_color(color_type);
    encoder.set_deflate_compression(match compression_level {
        0 => DeflateCompression::NoCompression,
        level => DeflateCompression::Level(level.min(9)),
    });
    encoder.set_filter(Filter::Adaptive);
    let write = || -> Result<(), EncodingError> {
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&pixels)?;
        writer.finish()
    };
    // メモリへの書き込みは失敗しない。
    write().map_err(|_| ImageError::InvalidSize { width, height })?;
    Ok(file)
}
