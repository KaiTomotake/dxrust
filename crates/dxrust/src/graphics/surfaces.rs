//! 画像を、作成の設定に従って、テクスチャに送る画素に変換する。

use dxrust_core::{
    AlphaSource,
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorMatchBltOptions,
    ColorU8,
    CompressedFormat,
    ImageError,
    TextureFormat,
    TextureImage,
};

use super::{
    graph_options::{GraphColorBitDepth, GraphOptions, TransColor},
    state::Transparency,
};
use crate::GraphImage;

/// キューブマップの面の数。
pub(super) const CUBE_MAP_SURFACE_NUM: u32 = 6;

/// テクスチャに送る画素。
pub(super) struct Surfaces {
    pub(super) format: TextureFormat,
    /// アルファを使わない画像では`None`。
    pub(super) transparency: Option<Transparency>,
    pub(super) width: u32,
    pub(super) height: u32,
    /// 描画先にできる画像では、`levels`にある数より多いことがある。
    pub(super) mip_map_count: u32,
    pub(super) cube_map: bool,
    /// 画素のデータと、1行(圧縮形式ではブロックの1行)のバイト数。
    /// 面ごとに、大きいミップマップから順に並ぶ。
    pub(super) levels: Vec<(Vec<u8>, usize)>,
}

impl Surfaces {
    /// 画素を、設定から決まるテクスチャの形式に変換する。`supports`は、その形式のテクスチャを作れるかを返す。
    /// 2つ目の引数は、ミップマップを持つか。
    pub(super) fn new(
        image: GraphImage,
        alpha_mask: Option<BaseImage>,
        options: &GraphOptions,
        supports: impl Fn(ColorData, bool) -> bool,
    ) -> Result<Self, ImageError> {
        Self::convert(
            image,
            alpha_mask,
            options,
            |_| true,
            |source, transparency, mip_map| {
                texture_color_data(source, transparency, options, |color_data| {
                    supports(color_data, mip_map)
                })
            },
        )
    }

    /// 画素を、すでにある`format`のテクスチャに合わせて変換する。
    ///
    /// 圧縮形式のテクスチャには、同じ形式の画像を変えずに使える場合だけ対応する。
    /// `options`の`cube_map`はテクスチャに合わせ、`draw_valid`は`None`にする。
    pub(super) fn for_texture(
        image: GraphImage,
        alpha_mask: Option<BaseImage>,
        options: &GraphOptions,
        format: TextureFormat,
    ) -> Result<Self, ImageError> {
        Self::convert(
            image,
            alpha_mask,
            options,
            |compressed| format == TextureFormat::Compressed(compressed),
            |_, _, _| match format {
                TextureFormat::Normal(color_data) => Ok(color_data),
                TextureFormat::Compressed(_) => Err(ImageError::UnsupportedFormat),
            },
        )
    }

    /// `keeps_compressed`は、圧縮形式を展開せずに使うか。`color_data`は、変換する前の形式、透過の種類、
    /// ミップマップを持つかから、テクスチャの形式を決める。
    fn convert(
        image: GraphImage,
        mut alpha_mask: Option<BaseImage>,
        options: &GraphOptions,
        keeps_compressed: impl Fn(CompressedFormat) -> bool,
        color_data: impl FnOnce(ColorData, Option<Transparency>, bool) -> Result<ColorData, ImageError>,
    ) -> Result<Self, ImageError> {
        // ブレンド画像では、マスクより赤の成分を優先する。
        alpha_mask = alpha_mask.filter(|_| !options.blend_graph);
        let spread = options.spreads_trans_color();
        let (width, height) = (image.width(), image.height());

        let surface_num = options.surface_num();
        let mut images = match image {
            GraphImage::BaseImage(_) if options.cube_map => {
                return Err(ImageError::SurfaceNotFound {
                    surface: 1,
                    mip_map: 0,
                });
            }
            GraphImage::BaseImage(image) => vec![image],
            GraphImage::TextureImage(image) => {
                if let TextureFormat::Compressed(format) = image.format()
                    && keeps_compressed(format)
                    && can_use_compressed(format, width, height)
                    && !(options.reverse
                        || alpha_mask.is_some()
                        || spread
                        || options.blend_graph
                        || options.premul_alpha
                        || options.draw_valid.is_some())
                {
                    return Self::from_compressed(&image, format, surface_num);
                }
                let mip_map_count =
                    if alpha_mask.is_some() || spread || options.draw_valid.is_some() {
                        1
                    } else {
                        image.mip_map_count()
                    };
                surfaces(surface_num, mip_map_count)
                    .map(|(surface, mip_map)| image.convert_normal_format(surface, mip_map))
                    .collect::<Result<_, _>>()?
            }
        };

        if options.reverse {
            for image in images.iter_mut().chain(&mut alpha_mask) {
                image.reverse_h();
            }
        }
        if spread {
            for image in &mut images {
                if matches!(image.color_data(), ColorData::Channels(_)) {
                    *image = convert(image, ColorData::ARGB8, AlphaSource::Source)?;
                }
            }
        }
        let trans_color = match options.trans_color {
            TransColor::None => None,
            TransColor::Color(color) => Some(color),
            TransColor::LeftUp => Some(images[0].get_pixel(0, 0)?),
        };
        if let Some(trans_color) = trans_color
            && spread
        {
            for image in &mut images {
                *image = spread_colors(image, trans_color)?;
            }
        }

        let source = images[0].color_data();
        let mask = alpha_mask.as_ref().map(BaseImage::as_image_ref);
        let transparency = transparency(source, mask.is_some(), options);
        let alpha = match (&mask, trans_color) {
            _ if options.blend_graph => AlphaSource::Red,
            (Some(mask), _) => AlphaSource::Mask(mask),
            (None, Some(color)) if uses_trans_color(source) => AlphaSource::TransColor(color),
            (None, _) => AlphaSource::Source,
        };
        let (source, alpha, transparency) = if is_premul(source, mask.is_some(), options) {
            for image in &mut images {
                *image = convert(image, ColorData::ARGB8, alpha)?;
                image.convert_premul_alpha()?;
            }
            (
                ColorData::ARGB8,
                AlphaSource::Source,
                self::transparency(ColorData::ARGB8, false, options),
            )
        } else {
            (source, alpha, transparency)
        };

        let mip_map_count = match &options.draw_valid {
            Some(screen) => screen.mip_levels,
            None => images.len() as u32 / surface_num,
        };
        let color_data = color_data(source, transparency, mip_map_count > 1)?;
        let levels = images
            .into_iter()
            .map(|image| {
                // 行の間に余白がある画像は、最後の行の余白がないことがあるため、複製する。
                let packed = image.data().len() == image.height() as usize * row_bytes(&image);
                let image =
                    if packed && color_data == source && matches!(alpha, AlphaSource::Source) {
                        image
                    } else {
                        convert_to_texture(&image, color_data, alpha)?
                    };
                let pitch = image.pitch();
                Ok((image.into_data(), pitch))
            })
            .collect::<Result<_, ImageError>>()?;
        Ok(Self {
            format: color_data.into(),
            transparency,
            width,
            height,
            mip_map_count,
            cube_map: options.cube_map,
            levels,
        })
    }

    fn from_compressed(
        image: &TextureImage,
        format: CompressedFormat,
        surface_num: u32,
    ) -> Result<Self, ImageError> {
        let levels = surfaces(surface_num, image.mip_map_count())
            .map(|(surface, mip_map)| {
                let data = image.surface_data(surface, mip_map)?.to_vec();
                let width = (image.width() >> mip_map).max(1);
                Ok((data, width.div_ceil(4) as usize * format.block_byte()))
            })
            .collect::<Result<_, ImageError>>()?;
        Ok(Self {
            format: format.into(),
            transparency: Some(Transparency::AlphaChannel),
            width: image.width(),
            height: image.height(),
            mip_map_count: image.mip_map_count(),
            cube_map: surface_num == CUBE_MAP_SURFACE_NUM,
            levels,
        })
    }

    /// 面が1つでミップマップのない、`color_data`の形式の画像に、すべての成分が0のミップマップを、最も小さいものまで加える。
    pub(super) fn add_empty_mip_maps(&mut self, color_data: ColorData) -> Result<(), ImageError> {
        self.mip_map_count = self.width.max(self.height).ilog2() + 1;
        for mip_map in 1..self.mip_map_count {
            let width = (self.width >> mip_map).max(1);
            let height = (self.height >> mip_map).max(1);
            let image = BaseImage::new(width, height, color_data)?;
            let pitch = image.pitch();
            self.levels.push((image.into_data(), pitch));
        }
        Ok(())
    }

    /// すべてのバイトが0の、`format`の画像。
    pub(super) fn zero(
        format: TextureFormat,
        (width, height): (u32, u32),
        mip_map_count: u32,
        cube_map: bool,
    ) -> Result<Self, ImageError> {
        let surface_num = if cube_map { CUBE_MAP_SURFACE_NUM } else { 1 };
        let levels = surfaces(surface_num, mip_map_count)
            .map(|(_, mip_map)| {
                let (width, height) = ((width >> mip_map).max(1), (height >> mip_map).max(1));
                let (pitch, row_num) = match format {
                    TextureFormat::Normal(color_data) => {
                        (width as usize * color_data.pixel_byte(), height)
                    }
                    TextureFormat::Compressed(format) => (
                        width.div_ceil(4) as usize * format.block_byte(),
                        height.div_ceil(4),
                    ),
                };
                Ok((zeros(pitch * row_num as usize)?, pitch))
            })
            .collect::<Result<_, ImageError>>()?;
        Ok(Self {
            format,
            transparency: None,
            width,
            height,
            mip_map_count,
            cube_map,
            levels,
        })
    }

    /// すべての画素が0の画像。
    pub(super) fn empty(
        width: u32,
        height: u32,
        options: &GraphOptions,
        supports: impl Fn(ColorData, bool) -> bool,
    ) -> Result<Self, ImageError> {
        let source = if options.alpha_channel {
            ColorData::ARGB8
        } else {
            ColorData::XRGB8
        };
        let transparency = transparency(source, false, options);
        let mip_map_count = (options.draw_valid.as_ref()).map_or(1, |screen| screen.mip_levels);
        let color_data = texture_color_data(source, transparency, options, |color_data| {
            supports(color_data, mip_map_count > 1)
        })?;
        let surface_num = options.surface_num();
        let levels = (0..surface_num)
            .map(|_| {
                let image = BaseImage::new(width, height, color_data)?;
                let pitch = image.pitch();
                Ok((image.into_data(), pitch))
            })
            .collect::<Result<_, ImageError>>()?;
        Ok(Self {
            format: color_data.into(),
            transparency,
            width,
            height,
            mip_map_count,
            cube_map: options.cube_map,
            levels,
        })
    }
}

/// `bytes`個の0を並べる。
pub(super) fn zeros(bytes: usize) -> Result<Vec<u8>, ImageError> {
    let mut data = Vec::new();
    data.try_reserve_exact(bytes)
        .map_err(|_| ImageError::OutOfMemory { bytes })?;
    data.resize(bytes, 0);
    Ok(data)
}

/// 面とミップマップの番号の組を、Direct3D 11のサブリソースの順に返す。
fn surfaces(surface_num: u32, mip_map_count: u32) -> impl Iterator<Item = (u32, u32)> {
    (0..surface_num).flat_map(move |surface| (0..mip_map_count).map(move |mip| (surface, mip)))
}

/// `image`を、`color_data`の形式に変換した画像を作る。1成分か2成分の画像では、
/// `color_data`は、同じ形式か、4成分の形式か、`ARGB8`でなければならない。
///
/// 1成分か2成分の画像にない色の成分は、0にする。`color_match_blt`では最大値になるが、
/// 1成分か2成分のテクスチャでは0になるため、それに合わせる。
pub(super) fn convert(
    image: &BaseImage,
    color_data: ColorData,
    alpha: AlphaSource<'_>,
) -> Result<BaseImage, ImageError> {
    let options = ColorMatchBltOptions {
        alpha,
        ..Default::default()
    };
    let mut converted = BaseImage::new(image.width(), image.height(), color_data)?;
    image.color_match_blt(image.rect(), &mut converted, 0, 0, &options)?;
    if color_data != image.color_data() {
        clear_missing_colors(&mut converted, image.color_data());
    }
    Ok(converted)
}

/// `convert`と同じ。ただし、`color_data`は、1成分か2成分の画像より広い形式でなくてもよい。
fn convert_to_texture(
    image: &BaseImage,
    color_data: ColorData,
    alpha: AlphaSource<'_>,
) -> Result<BaseImage, ImageError> {
    if let ColorData::Channels(format) = image.color_data()
        && format.channel_num() < 3
        && color_data != image.color_data()
    {
        // `convert`は、足りない成分を0にした4成分の画像を作れる。
        let four_channels = ChannelFormat::new(4, format.channel_type())?.into();
        let image = convert(image, four_channels, alpha)?;
        return if color_data == four_channels {
            Ok(image)
        } else {
            convert(&image, color_data, AlphaSource::Source)
        };
    }
    convert(image, color_data, alpha)
}

fn clear_missing_colors(image: &mut BaseImage, source: ColorData) {
    let ColorData::Channels(format) = source else {
        return;
    };
    let channel_num = usize::from(format.channel_num());
    if channel_num >= 3 {
        return;
    }
    if image.color_data() == ColorData::ARGB8 {
        // 青、緑、赤、アルファの順に並ぶ。
        for pixel in image.data_mut().as_chunks_mut::<4>().0 {
            pixel[..3 - channel_num].fill(0);
        }
        return;
    }
    let component_byte = image.color_data().pixel_byte() / 4;
    // 4成分の画素は4バイトの倍数なので、`BaseImage::new`で作った画像には行の余白がない。
    for pixel in image.data_mut().chunks_exact_mut(component_byte * 4) {
        pixel[channel_num * component_byte..3 * component_byte].fill(0);
    }
}

/// 透過色の画素を透明にし、隣の画素の色に置き換えた、`ARGB8`の画像を作る。
///
/// 原典は、透過色でない画素を左上から順に調べ、その色を隣の透過色の画素に書き込む。
/// 後から書いた色が残るため、下、右、左、上の順に優先する。
fn spread_colors(image: &BaseImage, trans_color: ColorU8) -> Result<BaseImage, ImageError> {
    // `marks`は、色が同じで、アルファが透過色の画素だけ0になる。
    let marks = convert(
        image,
        ColorData::ARGB8,
        AlphaSource::TransColor(trans_color),
    )?;
    let marks: Vec<_> = marks.color_rows()?.collect();
    let color = |x: Option<usize>, y: Option<usize>| {
        let color = marks.get(y?)?.get(x?)?;
        (color.a != 0).then_some(*color)
    };
    let mut result = convert(image, ColorData::ARGB8, AlphaSource::Source)?;
    for (y, row) in result.color_rows_mut()?.enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            if marks[y][x].a != 0 {
                continue;
            }
            let near = color(Some(x), Some(y + 1))
                .or_else(|| color(Some(x + 1), Some(y)))
                .or_else(|| color(x.checked_sub(1), Some(y)))
                .or_else(|| color(Some(x), y.checked_sub(1)));
            *pixel = ColorU8 {
                a: 0,
                ..near.unwrap_or(*pixel)
            };
        }
    }
    Ok(result)
}

/// 余白を除いた、1行のバイト数。
fn row_bytes(image: &BaseImage) -> usize {
    image.width() as usize * image.color_data().pixel_byte()
}

/// 圧縮したまま使えるか。DXT2とDXT4は、色に掛かったアルファを戻すために展開する。
///
/// Direct3D 11は、圧縮形式のテクスチャの幅と高さが4の倍数であることを求める。
fn can_use_compressed(format: CompressedFormat, width: u32, height: u32) -> bool {
    !matches!(format, CompressedFormat::Dxt2 | CompressedFormat::Dxt4)
        && width.is_multiple_of(4)
        && height.is_multiple_of(4)
}

/// 透過色で、アルファの値を決めるか。
fn uses_trans_color(source: ColorData) -> bool {
    !source.has_alpha() && !matches!(source, ColorData::Channels(_))
}

/// `source`の画像から作る画像の、透過の種類。
fn transparency(
    source: ColorData,
    alpha_mask: bool,
    options: &GraphOptions,
) -> Option<Transparency> {
    if let Some(screen) = &options.draw_valid {
        // 描画先にできる画像では、透過色だけの透過を使わない。
        screen.alpha_channel.then_some(Transparency::AlphaChannel)
    } else {
        source_transparency(source, alpha_mask, options)
    }
}

/// `source`の画素が持つ、透過の種類。描画先にできる画像の設定には影響されない。
fn source_transparency(
    source: ColorData,
    alpha_mask: bool,
    options: &GraphOptions,
) -> Option<Transparency> {
    if source.has_alpha() || alpha_mask || options.blend_graph {
        Some(Transparency::AlphaChannel)
    } else if options.trans_color == TransColor::None {
        None
    } else {
        Some(Transparency::AlphaTest)
    }
}

/// アルファを掛けた画像に変換するか。送り先がアルファを持つかには影響されない。
fn is_premul(source: ColorData, alpha_mask: bool, options: &GraphOptions) -> bool {
    options.premul_alpha
        && match source_transparency(source, alpha_mask, options) {
            Some(Transparency::AlphaChannel) => true,
            Some(Transparency::AlphaTest) => uses_trans_color(source),
            None => false,
        }
}

/// `source`の画像を送るテクスチャの形式。アルファマスクとミップマップは、ないものとする。
pub(super) fn tex_color_data(
    mut source: ColorData,
    options: &GraphOptions,
    supports: impl Fn(ColorData, bool) -> bool,
) -> Result<ColorData, ImageError> {
    if options.spreads_trans_color() || is_premul(source, false, options) {
        source = ColorData::ARGB8;
    }
    let transparency = transparency(source, false, options);
    let mip_map = (options.draw_valid.as_ref()).is_some_and(|screen| screen.mip_levels > 1);
    texture_color_data(source, transparency, options, |color_data| {
        supports(color_data, mip_map)
    })
}

/// `source`の画像を送るテクスチャの形式。原典の`GetTexFormatIndex`に当たる。
fn texture_color_data(
    source: ColorData,
    transparency: Option<Transparency>,
    options: &GraphOptions,
    supports: impl Fn(ColorData) -> bool,
) -> Result<ColorData, ImageError> {
    if let Some(screen) = &options.draw_valid {
        return screen.color_data(options.color_bit_depth, supports);
    }
    let alpha = transparency == Some(Transparency::AlphaChannel);
    let bit_depth = if options.blend_graph {
        GraphColorBitDepth::Bit32
    } else {
        options.color_bit_depth
    };
    if let ColorData::Channels(format) = source {
        let four_channels = alpha || format.channel_num() >= 3;
        let packed = format.channel_num() >= 3
            && format.channel_type() == ChannelType::U8
            && bit_depth == GraphColorBitDepth::Bit16;
        if !packed {
            return Ok(if four_channels {
                ChannelFormat::new(4, format.channel_type())?.into()
            } else {
                source
            });
        }
    }
    let color_data = match (bit_depth, transparency) {
        (GraphColorBitDepth::Bit16, Some(Transparency::AlphaChannel)) => ColorData::ARGB4,
        (GraphColorBitDepth::Bit16, Some(Transparency::AlphaTest)) => ColorData::A1R5G5B5,
        (GraphColorBitDepth::Bit16, None) => ColorData::R5G6B5,
        (GraphColorBitDepth::Bit32, Some(_)) => ColorData::ARGB8,
        (GraphColorBitDepth::Bit32, None) => ColorData::XRGB8,
    };
    Ok(if supports(color_data) {
        color_data
    } else {
        ColorData::ARGB8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 最後の行の余白がない画像は詰め直す() {
        // 2×2画素。1行は8バイトの画素と4バイトの余白で、最後の行には余白がない。
        let data = (0..20).collect();
        let image = BaseImage::from_raw(2, 2, ColorData::ARGB8, 12, data).unwrap();
        let surfaces =
            Surfaces::new(image.into(), None, &GraphOptions::default(), |_, _| true).unwrap();
        let expected = (0..8).chain(12..20).collect();
        assert_eq!(surfaces.levels, [(expected, 8)]);
    }

    #[test]
    fn 行に余白があっても画素は変わらない() {
        for channel_type in [
            ChannelType::U8,
            ChannelType::U16,
            ChannelType::F16,
            ChannelType::F32,
        ] {
            for channel_num in 1..=4 {
                let format = ChannelFormat::new(channel_num, channel_type).unwrap();
                let byte = ColorData::from(format).pixel_byte();
                // 1×2画素。画素の後に、同じ大きさの余白がある。F16とF32で非数にならない値を使う。
                let data = (0..byte as u8 * 4).map(|value| value + 1).collect();
                let image = BaseImage::from_raw(1, 2, format.into(), byte * 2, data).unwrap();
                let surfaces =
                    Surfaces::new(image.into(), None, &GraphOptions::default(), |_, _| true)
                        .unwrap();
                let [(data, pitch)] = &surfaces.levels[..] else {
                    panic!("段の数が違う");
                };
                if channel_num == 3 {
                    // 4成分に変換するため、描画の試験で確かめる。
                    continue;
                }
                let row = |y: usize| {
                    let start = y * byte * 2;
                    (start..start + byte).map(|value| value as u8 + 1)
                };
                assert!(data[..byte].iter().copied().eq(row(0)));
                assert!(data[*pitch..][..byte].iter().copied().eq(row(1)));
            }
        }
    }

    /// ミップマップを1×1まで持つ、2×2の画像。
    fn mip_mapped() -> TextureImage {
        let format = TextureFormat::Normal(ColorData::ARGB8);
        TextureImage::new(format, 2, 2, 2, false, vec![255; 20]).unwrap()
    }

    #[test]
    fn 扱えない形式は32ビットにする() {
        let bit16 = GraphOptions {
            color_bit_depth: GraphColorBitDepth::Bit16,
            ..Default::default()
        };
        // 16ビットのミップマップだけを扱えないデバイス。
        let no_mip_map =
            |color_data: ColorData, mip_map: bool| color_data.pixel_byte() == 4 || !mip_map;
        let single = BaseImage::new(2, 2, ColorData::ARGB8).unwrap();
        let surfaces = Surfaces::new(single.into(), None, &bit16, no_mip_map).unwrap();
        assert_eq!(surfaces.format, ColorData::ARGB4.into());
        let surfaces = Surfaces::new(mip_mapped().into(), None, &bit16, no_mip_map).unwrap();
        assert_eq!(surfaces.format, ColorData::ARGB8.into());
        assert_eq!(surfaces.levels, [(vec![255; 16], 8), (vec![255; 4], 4)]);

        for trans_color in [TransColor::None, TransColor::default()] {
            for color_bit_depth in [GraphColorBitDepth::Bit16, GraphColorBitDepth::Bit32] {
                let options = GraphOptions {
                    trans_color,
                    color_bit_depth,
                    ..Default::default()
                };
                let format = tex_color_data(ColorData::XRGB8, &options, |_, _| false);
                assert_eq!(format, Ok(ColorData::ARGB8));
                let surfaces = Surfaces::empty(1, 1, &options, |_, _| false).unwrap();
                assert_eq!(surfaces.format, ColorData::ARGB8.into());
            }
        }
    }
}
