//! 圧縮しない独自の形式です。「BGRA」で始まるARGB画像と、「DBIM」で始まる基本イメージを読みます。

use dxrust_core::{
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorU8,
    CompressedFormat,
    PackedFormat,
    Palette,
    TextureFormat,
};

use super::{GraphImage, ImageFileError, Reader, Surfaces, check_size};

const ARGB: &str = "ARGB画像";
const BASE_IMAGE: &str = "基本イメージ";

struct ArgbHeader<'a> {
    width: u32,
    height: u32,
    /// 1成分が16ビットか。
    wide: bool,
    rest: Reader<'a>,
}

fn read_argb_header(data: &[u8]) -> Result<ArgbHeader<'_>, ImageFileError> {
    let mut reader = Reader::at(ARGB, data, 4_usize)?;
    let wide = match reader.u32()? {
        0x0808_0808 => false,
        0x1010_1010 => true,
        _ => {
            return Err(ImageFileError::Unsupported {
                format: ARGB,
                reason: "画素の形式",
            });
        }
    };
    let (width, height) = (reader.u32()?, reader.u32()?);
    check_size(width, height)?;
    Ok(ArgbHeader {
        width,
        height,
        wide,
        rest: reader,
    })
}

pub(super) fn argb_size(data: &[u8]) -> Result<(u32, u32), ImageFileError> {
    let header = read_argb_header(data)?;
    Ok((header.width, header.height))
}

/// 1成分が16ビットの画素は、上位の8ビットだけを使う。
pub(super) fn load_argb(data: &[u8]) -> Result<GraphImage, ImageFileError> {
    let mut header = read_argb_header(data)?;
    let channel_byte = if header.wide { 2 } else { 1 };
    // `check_size`により、桁はあふれない。
    let len = u64::from(header.width) * u64::from(header.height) * 4 * channel_byte;
    let len = usize::try_from(len).map_err(|_| header.rest.truncated())?;
    let pixels = header.rest.take(len)?;
    let mut image = BaseImage::new(header.width, header.height, ColorData::ARGB8)?;
    // 1画素が4バイトなので、行の間に余白はない。
    if header.wide {
        for (dest, src) in image.data_mut().iter_mut().zip(pixels.as_chunks().0) {
            let [_, high] = *src;
            *dest = high;
        }
    } else {
        image.data_mut().copy_from_slice(pixels);
    }
    Ok(image.into())
}

const fn invalid(reason: &'static str) -> ImageFileError {
    ImageFileError::InvalidData {
        format: BASE_IMAGE,
        reason,
    }
}

/// 画素のデータの形式と、データの位置、バイト数。
fn read_base_image_header(data: &[u8]) -> Result<(Surfaces, u32, u64), ImageFileError> {
    let mut reader = Reader::at(BASE_IMAGE, data, 4_usize)?;
    let (width, height, pitch) = (reader.u32()?, reader.u32()?, reader.u32()?);
    check_size(width, height)?;
    // ミップマップとキューブマップを使わなければ、どちらも0か1になる。
    let mip_map_count = reader.u32()?.max(1);
    let cube_map = match reader.u32()? {
        0 | 1 => false,
        6 => true,
        _ => return Err(invalid("画像の数が1でも6でもありません")),
    };
    let (image_addr, image_bytes) = (reader.u32()?, reader.u64()?);

    let format = reader.u8()?;
    let (channel_num, channel_bit_depth) = (reader.u8()?, reader.u8()?);
    let float_type = reader.u8()? != 0;
    let pixel_byte = reader.u8()?;
    let mut palette = None;
    let format = match format {
        0 if channel_num != 0 && channel_bit_depth != 0 => {
            let channel_type = match (channel_bit_depth, float_type) {
                (8, false) => ChannelType::U8,
                (16, false) => ChannelType::U16,
                (16, true) => ChannelType::F16,
                (32, true) => ChannelType::F32,
                _ => return Err(invalid("成分の形式が不正です")),
            };
            let format = ChannelFormat::new(channel_num, channel_type);
            ColorData::from(format.map_err(|_| invalid("成分の数が不正です"))?).into()
        }
        0 => {
            let color_bit_depth = reader.u8()?;
            // 各成分の位置と幅。マスクから求められるので使わない。
            reader.take(5)?;
            let alpha_width = reader.u8()?;
            reader.take(4)?;
            let [r, g, b, a] = [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?];
            let _none_mask = reader.u32()?;
            if color_bit_depth <= 8 {
                let _max_palette_no = reader.u32()?;
                let mut colors = [ColorU8::new(0, 0, 0, 255); 256];
                let alpha = alpha_width != 0;
                for color in &mut colors[..1 << color_bit_depth] {
                    *color = ColorU8::from_argb(reader.u32()?);
                    if !alpha {
                        color.a = 255;
                    }
                }
                palette = Some(Palette::new(colors));
                ColorData::Palette8 { alpha }.into()
            } else {
                let format = PackedFormat::new(color_bit_depth, r, g, b, a);
                ColorData::from(format.map_err(|_| invalid("色のマスクが不正です"))?).into()
            }
        }
        1 => CompressedFormat::Dxt1.into(),
        2 => CompressedFormat::Dxt2.into(),
        3 => CompressedFormat::Dxt3.into(),
        4 => CompressedFormat::Dxt4.into(),
        5 => CompressedFormat::Dxt5.into(),
        6 => CompressedFormat::Bc7Unorm.into(),
        7 => CompressedFormat::Bc7UnormSrgb.into(),
        _ => {
            return Err(ImageFileError::Unsupported {
                format: BASE_IMAGE,
                reason: "画素の形式",
            });
        }
    };
    let pitch = match format {
        TextureFormat::Normal(color_data) => {
            if color_data.pixel_byte() != pixel_byte.into() {
                return Err(invalid("1画素のバイト数が形式に合いません"));
            }
            let row = u64::from(width) * color_data.pixel_byte() as u64;
            let wide_pitch = u64::from(pitch);
            if wide_pitch < row || (mip_map_count > 1 && wide_pitch != row) {
                return Err(invalid("1行のバイト数が幅に合いません"));
            }
            (wide_pitch != row).then_some(pitch as usize)
        }
        TextureFormat::Compressed(_) => None,
    };
    let surfaces = Surfaces {
        width,
        height,
        format,
        palette,
        pitch,
        mip_map_count,
        cube_map,
    };
    Ok((surfaces, image_addr, image_bytes))
}

pub(super) fn base_image_size(data: &[u8]) -> Result<(u32, u32), ImageFileError> {
    let (surfaces, ..) = read_base_image_header(data)?;
    Ok((surfaces.width, surfaces.height))
}

pub(super) fn load_base_image(data: &[u8]) -> Result<GraphImage, ImageFileError> {
    let (surfaces, image_addr, image_bytes) = read_base_image_header(data)?;
    let mut reader = Reader::at(BASE_IMAGE, data, image_addr)?;
    let bytes = usize::try_from(image_bytes).map_err(|_| reader.truncated())?;
    surfaces.read(Reader::new(BASE_IMAGE, reader.take(bytes)?))
}
