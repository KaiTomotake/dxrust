//! DDS形式です。

use dxrust_core::{
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorU8,
    CompressedFormat,
    ImageData,
    ImageError,
    PackedFormat,
    Palette,
    TextureFormat,
    TextureImage,
};

use super::{GraphImage, ImageFileError, Reader, Surfaces, check_size, reserve};

const FORMAT: &str = "DDS";
/// 識別用の文字列を除く、ヘッダーの大きさ。
const HEADER_SIZE: u32 = 124;
const PIXEL_FORMAT_SIZE: u32 = 32;

const DDSD_CAPS: u32 = 0x1;
const DDSD_HEIGHT: u32 = 0x2;
const DDSD_WIDTH: u32 = 0x4;
const DDSD_PITCH: u32 = 0x8;
const DDSD_PIXELFORMAT: u32 = 0x1000;
const DDSD_MIPMAPCOUNT: u32 = 0x2_0000;
const DDSD_LINEARSIZE: u32 = 0x8_0000;

const DDPF_ALPHAPIXELS: u32 = 0x1;
const DDPF_FOURCC: u32 = 0x4;
const DDPF_RGB: u32 = 0x40;

const DDSCAPS_ALPHA: u32 = 0x2;
const DDSCAPS_COMPLEX: u32 = 0x8;
const DDSCAPS_TEXTURE: u32 = 0x1000;
const DDSCAPS_MIPMAP: u32 = 0x40_0000;

const DDSCAPS2_CUBEMAP: u32 = 0x200;
const DDSCAPS2_CUBEMAP_ALLFACES: u32 = 0xfc00;
const DDSCAPS2_VOLUME: u32 = 0x20_0000;

const DXGI_FORMAT_BC7_UNORM: u32 = 98;
const DXGI_FORMAT_BC7_UNORM_SRGB: u32 = 99;
const D3D11_RESOURCE_DIMENSION_TEXTURE2D: u32 = 3;
const D3D11_RESOURCE_MISC_TEXTURECUBE: u32 = 0x4;

const DX10: u32 = u32::from_le_bytes(*b"DX10");

const fn unsupported(reason: &'static str) -> ImageFileError {
    ImageFileError::Unsupported {
        format: FORMAT,
        reason,
    }
}

/// `FourCC`と圧縮形式の対応。
const COMPRESSED_FORMATS: [(&[u8; 4], CompressedFormat); 5] = [
    (b"DXT1", CompressedFormat::Dxt1),
    (b"DXT2", CompressedFormat::Dxt2),
    (b"DXT3", CompressedFormat::Dxt3),
    (b"DXT4", CompressedFormat::Dxt4),
    (b"DXT5", CompressedFormat::Dxt5),
];

/// `FourCC`に入る`D3DFMT`の値と、同じ型の成分を並べた形式の対応。
const CHANNEL_FORMATS: [(u32, u8, ChannelType); 9] = [
    // D3DFMT_G16R16、D3DFMT_A16B16G16R16、D3DFMT_L16
    (34, 2, ChannelType::U16),
    (36, 4, ChannelType::U16),
    (81, 1, ChannelType::U16),
    // D3DFMT_R16F、D3DFMT_G16R16F、D3DFMT_A16B16G16R16F
    (111, 1, ChannelType::F16),
    (112, 2, ChannelType::F16),
    (113, 4, ChannelType::F16),
    // D3DFMT_R32F、D3DFMT_G32R32F、D3DFMT_A32B32G32R32F
    (114, 1, ChannelType::F32),
    (115, 2, ChannelType::F32),
    (116, 4, ChannelType::F32),
];

/// 画素のビット数と、赤、緑、青、アルファのマスク。
type Masks = (u32, [u32; 4]);

/// 赤3ビット、緑3ビット、青2ビットを1バイトに詰めた形式。
const R3G3B2: Masks = (8, [0xe0, 0x1c, 0x03, 0]);

/// `FourCC`に入る`D3DFMT`の値と、成分を整数に詰めた形式の対応。
const PACKED_FORMATS: [(u32, Masks); 14] = [
    // D3DFMT_R8G8B8
    (20, (24, [0xff_0000, 0xff00, 0xff, 0])),
    // D3DFMT_A8R8G8B8、D3DFMT_X8R8G8B8
    (21, (32, [0xff_0000, 0xff00, 0xff, 0xff00_0000])),
    (22, (32, [0xff_0000, 0xff00, 0xff, 0])),
    // D3DFMT_R5G6B5
    (23, (16, [0xf800, 0x07e0, 0x001f, 0])),
    // D3DFMT_X1R5G5B5、D3DFMT_A1R5G5B5
    (24, (16, [0x7c00, 0x03e0, 0x001f, 0])),
    (25, (16, [0x7c00, 0x03e0, 0x001f, 0x8000])),
    // D3DFMT_A4R4G4B4
    (26, (16, [0x0f00, 0x00f0, 0x000f, 0xf000])),
    // D3DFMT_R3G3B2
    (27, R3G3B2),
    // D3DFMT_A8R3G3B2
    (29, (16, [0x00e0, 0x001c, 0x0003, 0xff00])),
    // D3DFMT_X4R4G4B4
    (30, (16, [0x0f00, 0x00f0, 0x000f, 0])),
    // D3DFMT_A2B10G10R10
    (31, (32, [0x3ff, 0xf_fc00, 0x3ff0_0000, 0xc000_0000])),
    // D3DFMT_A8B8G8R8、D3DFMT_X8B8G8R8
    (32, (32, [0xff, 0xff00, 0xff_0000, 0xff00_0000])),
    (33, (32, [0xff, 0xff00, 0xff_0000, 0])),
    // D3DFMT_A2R10G10B10
    (35, (32, [0x3ff0_0000, 0xf_fc00, 0x3ff, 0xc000_0000])),
];

/// 画素のデータの形式と、データの始まり。
fn read_header(data: &[u8]) -> Result<(Surfaces, Reader<'_>), ImageFileError> {
    let mut reader = Reader::at(FORMAT, data, 4_usize)?;
    if reader.u32()? != HEADER_SIZE {
        return Err(unsupported("ヘッダーの大きさ"));
    }
    let flags = reader.u32()?;
    let (height, width, pitch) = (reader.u32()?, reader.u32()?, reader.u32()?);
    let _depth = reader.u32()?;
    let mip_map_count = reader.u32()?;
    // dwReserved1とdwPfSize
    reader.take(11 * 4 + 4)?;
    let pixel_flags = reader.u32()?;
    let four_cc = reader.u32()?;
    let bit_count = reader.u32()?;
    let masks = [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?];
    let (caps, caps2) = (reader.u32()?, reader.u32()?);
    // dwReservedCapsとdwReserved2
    reader.take(3 * 4)?;

    check_size(width, height)?;
    let mut cube_map = caps2 & DDSCAPS2_CUBEMAP != 0;
    if cube_map && caps2 & DDSCAPS2_CUBEMAP_ALLFACES != DDSCAPS2_CUBEMAP_ALLFACES {
        return Err(unsupported("一部の面だけのキューブマップ"));
    }
    if caps2 & DDSCAPS2_VOLUME != 0 {
        return Err(unsupported("奥行きのあるテクスチャ"));
    }
    let (format, palette) = if pixel_flags & DDPF_FOURCC == 0 {
        if pixel_flags & DDPF_RGB == 0 {
            return Err(unsupported("画素の形式"));
        }
        mask_format((bit_count, masks))?
    } else if four_cc == DX10 {
        let (format, dimension) = (reader.u32()?, reader.u32()?);
        let (misc_flag, array_size) = (reader.u32()?, reader.u32()?);
        let _misc_flags2 = reader.u32()?;
        if dimension != D3D11_RESOURCE_DIMENSION_TEXTURE2D {
            return Err(unsupported("2次元でないテクスチャ"));
        }
        if array_size > 1 {
            return Err(unsupported("テクスチャの配列"));
        }
        cube_map |= misc_flag & D3D11_RESOURCE_MISC_TEXTURECUBE != 0;
        let format = match format {
            DXGI_FORMAT_BC7_UNORM => CompressedFormat::Bc7Unorm,
            DXGI_FORMAT_BC7_UNORM_SRGB => CompressedFormat::Bc7UnormSrgb,
            _ => return Err(unsupported("画素の形式")),
        };
        (format.into(), None)
    } else {
        four_cc_format(four_cc)?
    };
    let has_mip_map = flags & DDSD_MIPMAPCOUNT != 0
        && caps & (DDSCAPS_MIPMAP | DDSCAPS_COMPLEX) == DDSCAPS_MIPMAP | DDSCAPS_COMPLEX;
    let mip_map_count = if has_mip_map { mip_map_count.max(1) } else { 1 };
    let pitch = match format {
        TextureFormat::Normal(color_data) if flags & DDSD_PITCH != 0 && mip_map_count == 1 => {
            // 指定が小さすぎれば、余白がないものとして読む。
            let row = u64::from(width) * color_data.pixel_byte() as u64;
            usize::try_from(pitch)
                .ok()
                .filter(|_| u64::from(pitch) > row)
        }
        _ => None,
    };
    // パレットを使うイメージはミップマップを持てないため、最も大きい画像だけを読む。
    let mip_map_count = if palette.is_some() { 1 } else { mip_map_count };
    let surfaces = Surfaces {
        width,
        height,
        format,
        palette,
        pitch,
        mip_map_count,
        cube_map,
    };
    Ok((surfaces, reader))
}

fn four_cc_format(four_cc: u32) -> Result<(TextureFormat, Option<Palette>), ImageFileError> {
    let bytes = four_cc.to_le_bytes();
    if let Some((_, format)) = COMPRESSED_FORMATS.iter().find(|(name, _)| **name == bytes) {
        return Ok(((*format).into(), None));
    }
    if let Some(&(_, channel_num, channel_type)) =
        CHANNEL_FORMATS.iter().find(|(value, ..)| *value == four_cc)
    {
        let format = ChannelFormat::new(channel_num, channel_type)?;
        return Ok((ColorData::from(format).into(), None));
    }
    match PACKED_FORMATS.iter().find(|(value, _)| *value == four_cc) {
        Some((_, masks)) => mask_format(*masks),
        None => Err(unsupported("画素の形式")),
    }
}

fn mask_format(masks: Masks) -> Result<(TextureFormat, Option<Palette>), ImageFileError> {
    let channels = |channel_num| {
        let format = ChannelFormat::new(channel_num, ChannelType::U8)?;
        Ok((ColorData::from(format).into(), None))
    };
    match masks {
        // 緑と青にも同じマスクを書く、グレースケールのファイルがある。
        (8, [0xff, 0, 0, 0] | [0xff, 0xff, 0xff, 0]) => channels(1),
        (16, [0xff, 0xff00, 0, 0]) => channels(2),
        R3G3B2 => {
            // 全ての値の色をパレットにすると、色を変えずに読める。
            let palette = Palette::new(std::array::from_fn(|index| {
                let level = |shift: u32, max: usize| (((index >> shift) & max) * 255 / max) as u8;
                ColorU8::new(level(5, 7), level(2, 7), level(0, 3), 255)
            }));
            Ok((ColorData::PAL8.into(), Some(palette)))
        }
        (bit_count, [r, g, b, a]) => {
            let bit_count = u8::try_from(bit_count).unwrap_or(0);
            let format = PackedFormat::new(bit_count, r, g, b, a)
                .map_err(|_| unsupported("画素のビット数かマスク"))?;
            Ok((ColorData::from(format).into(), None))
        }
    }
}

pub(super) fn size(data: &[u8]) -> Result<(u32, u32), ImageFileError> {
    let (surfaces, _) = read_header(data)?;
    Ok((surfaces.width, surfaces.height))
}

pub(super) fn load(data: &[u8]) -> Result<GraphImage, ImageFileError> {
    let (surfaces, reader) = read_header(data)?;
    surfaces.read(reader)
}

/// ヘッダーに書く、画素の形式の情報。
#[derive(Default)]
struct PixelInfo {
    flags: u32,
    four_cc: u32,
    masks: Masks,
    /// `DX10`の拡張ヘッダーに書く形式。
    dxgi_format: Option<u32>,
}

impl PixelInfo {
    fn new(format: TextureFormat) -> Result<Self, ImageFileError> {
        let four_cc = |four_cc| Self {
            flags: DDPF_FOURCC,
            four_cc,
            ..Default::default()
        };
        let masks = |masks: Masks| Self {
            flags: DDPF_RGB | if masks.1[3] == 0 { 0 } else { DDPF_ALPHAPIXELS },
            masks,
            ..Default::default()
        };
        let dx10 = |format| Self {
            dxgi_format: Some(format),
            ..four_cc(DX10)
        };
        Ok(match format {
            TextureFormat::Compressed(CompressedFormat::Bc7Unorm) => dx10(DXGI_FORMAT_BC7_UNORM),
            TextureFormat::Compressed(CompressedFormat::Bc7UnormSrgb) => {
                dx10(DXGI_FORMAT_BC7_UNORM_SRGB)
            }
            TextureFormat::Compressed(format) => {
                let found = COMPRESSED_FORMATS.iter().find(|entry| entry.1 == format);
                let (name, _) = found.ok_or(ImageError::UnsupportedFormat)?;
                four_cc(u32::from_le_bytes(**name))
            }
            TextureFormat::Normal(ColorData::Packed(format)) => masks((
                format.color_bit_depth().into(),
                [
                    format.red_mask(),
                    format.green_mask(),
                    format.blue_mask(),
                    format.alpha_mask(),
                ],
            )),
            TextureFormat::Normal(ColorData::Channels(format))
                if format.channel_type() == ChannelType::U8 =>
            {
                let mut channel_masks = [0; 4];
                let channel_num = format.channel_num();
                for (channel, mask) in (0..channel_num).zip(&mut channel_masks) {
                    *mask = 0xff << (channel * 8);
                }
                masks((u32::from(channel_num) * 8, channel_masks))
            }
            TextureFormat::Normal(ColorData::Channels(format)) => {
                let key = (format.channel_num(), format.channel_type());
                let found = CHANNEL_FORMATS
                    .iter()
                    .find(|entry| (entry.1, entry.2) == key);
                let (value, ..) = found.ok_or(unsupported("3成分の、8ビットでない形式"))?;
                four_cc(*value)
            }
            TextureFormat::Normal(ColorData::Palette8 { .. }) => {
                return Err(ImageError::UnsupportedFormat.into());
            }
        })
    }
}

/// ヘッダーと、`pixels`の各部分をつないだファイルの内容を作る。
fn encode_parts<'a>(
    format: TextureFormat,
    (width, height): (u32, u32),
    mip_map_count: u32,
    cube_map: bool,
    pixels: impl Iterator<Item = &'a [u8]>,
) -> Result<Vec<u8>, ImageFileError> {
    let info = PixelInfo::new(format)?;
    let bytes = TextureImage::data_size(format, width, height, mip_map_count, cube_map)?;
    let mut flags = DDSD_CAPS | DDSD_HEIGHT | DDSD_WIDTH | DDSD_PIXELFORMAT;
    let mut caps = DDSCAPS_TEXTURE;
    let pitch_or_linear_size = match format {
        TextureFormat::Normal(color_data) => {
            flags |= DDSD_PITCH;
            width as usize * color_data.pixel_byte()
        }
        TextureFormat::Compressed(_) => {
            flags |= DDSD_LINEARSIZE;
            TextureImage::data_size(format, width, height, 1, false)?
        }
    };
    let pitch_or_linear_size = u32::try_from(pitch_or_linear_size)
        .map_err(|_| ImageError::InvalidSize { width, height })?;
    if info.flags & DDPF_ALPHAPIXELS != 0 {
        caps |= DDSCAPS_ALPHA;
    }
    if mip_map_count > 1 {
        flags |= DDSD_MIPMAPCOUNT;
        caps |= DDSCAPS_MIPMAP | DDSCAPS_COMPLEX;
    }
    let mut caps2 = 0;
    if cube_map {
        caps |= DDSCAPS_COMPLEX;
        caps2 = DDSCAPS2_CUBEMAP | DDSCAPS2_CUBEMAP_ALLFACES;
    }

    let mut header = vec![HEADER_SIZE, flags, height, width, pitch_or_linear_size, 0];
    header.push(if mip_map_count > 1 { mip_map_count } else { 0 });
    // dwReserved1
    header.extend([0; 11]);
    let (bit_count, masks) = info.masks;
    header.extend([PIXEL_FORMAT_SIZE, info.flags, info.four_cc, bit_count]);
    header.extend(masks);
    // 最後の3つは、dwReservedCapsとdwReserved2。
    header.extend([caps, caps2, 0, 0, 0]);
    if let Some(dxgi_format) = info.dxgi_format {
        let misc_flag = if cube_map {
            D3D11_RESOURCE_MISC_TEXTURECUBE
        } else {
            0
        };
        // 最後の2つは、配列の長さと、アルファの扱い(不明)。
        header.extend([
            dxgi_format,
            D3D11_RESOURCE_DIMENSION_TEXTURE2D,
            misc_flag,
            1,
            0,
        ]);
    }

    let mut file = Vec::new();
    reserve(&mut file, 4 + header.len() * 4 + bytes)?;
    file.extend(b"DDS ");
    for value in header {
        file.extend(value.to_le_bytes());
    }
    for part in pixels {
        file.extend(part);
    }
    Ok(file)
}

/// イメージを、DDSファイルの内容に変換します。
///
/// 画素の形式は変えません。ただし、パレットを持つ形式は、アルファを使うなら[`ColorData::ARGB8`]、
/// 使わなければ[`ColorData::XRGB8`]に変換します。
///
/// # Errors
///
/// - 成分が3つで、1成分が8ビットでない[`ColorData::Channels`]のとき: [`ImageFileError::Unsupported`]
/// - メモリが足りないとき: [`ImageFileError::Image`]
pub fn encode<D: ImageData>(image: &BaseImage<D>) -> Result<Vec<u8>, ImageFileError> {
    let (width, height) = (image.width(), image.height());
    if let ColorData::Palette8 { alpha } = image.color_data() {
        let color_data = if alpha {
            ColorData::ARGB8
        } else {
            ColorData::XRGB8
        };
        let mut converted = BaseImage::new(width, height, color_data)?;
        image.blt(&mut converted, 0, 0);
        return encode(&converted);
    }
    let format = image.color_data();
    let row = width as usize * format.pixel_byte();
    let rows = image
        .data()
        .chunks(image.pitch())
        .take(height as usize)
        .map(|line| &line[..row]);
    encode_parts(format.into(), (width, height), 1, false, rows)
}

/// 圧縮形式、ミップマップ、キューブマップを含むイメージを、DDSファイルの内容に変換します。
///
/// # Errors
///
/// [`encode`]と同じです。
pub fn encode_texture(image: &TextureImage) -> Result<Vec<u8>, ImageFileError> {
    encode_parts(
        image.format(),
        (image.width(), image.height()),
        image.mip_map_count(),
        image.graph_data_count() == 6,
        std::iter::once(image.data()),
    )
}
