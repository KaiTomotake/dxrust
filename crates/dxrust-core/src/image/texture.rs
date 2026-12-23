use super::{BaseImage, ImageError, alpha::unpremultiply, check_size, row_bytes};
use crate::{
    ColorData,
    ColorU8,
    color::{Component, rescale},
};

/// 4×4画素のブロックごとに圧縮した形式です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompressedFormat {
    /// DXT1(BC1)。アルファは、透明か不透明のどちらかです。
    #[doc(alias = "DX_BASEIMAGE_FORMAT_DXT1")]
    Dxt1,
    /// DXT2(BC2)。アルファは4ビットで、色にはアルファが掛かっています。
    #[doc(alias = "DX_BASEIMAGE_FORMAT_DXT2")]
    Dxt2,
    /// DXT3(BC2)。アルファは4ビットです。
    #[doc(alias = "DX_BASEIMAGE_FORMAT_DXT3")]
    Dxt3,
    /// DXT4(BC3)。アルファは補間した8ビットで、色にはアルファが掛かっています。
    #[doc(alias = "DX_BASEIMAGE_FORMAT_DXT4")]
    Dxt4,
    /// DXT5(BC3)。アルファは補間した8ビットです。
    #[doc(alias = "DX_BASEIMAGE_FORMAT_DXT5")]
    Dxt5,
    /// BC7。
    #[doc(alias = "DX_BASEIMAGE_FORMAT_BC7_UNORM")]
    Bc7Unorm,
    /// sRGBのBC7。
    #[doc(alias = "DX_BASEIMAGE_FORMAT_BC7_UNORM_SRGB")]
    Bc7UnormSrgb,
}

impl CompressedFormat {
    /// 1つのブロックのバイト数を返します。
    pub const fn block_byte(self) -> usize {
        match self {
            Self::Dxt1 => 8,
            _ => 16,
        }
    }
}

/// [`TextureImage`]の画素の形式です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureFormat {
    /// 圧縮していない形式。
    #[doc(alias = "DX_BASEIMAGE_FORMAT_NORMAL")]
    Normal(ColorData),
    /// 圧縮した形式。
    Compressed(CompressedFormat),
}

impl From<ColorData> for TextureFormat {
    fn from(format: ColorData) -> Self {
        Self::Normal(format)
    }
}

impl From<CompressedFormat> for TextureFormat {
    fn from(format: CompressedFormat) -> Self {
        Self::Compressed(format)
    }
}

impl TextureFormat {
    /// 指定した大きさの画像のバイト数。行の間に余白は入れない。
    fn image_bytes(self, width: u32, height: u32) -> Option<usize> {
        let (columns, rows, bytes) = match self {
            Self::Normal(format) => (width, height, format.pixel_byte()),
            Self::Compressed(format) => {
                (width.div_ceil(4), height.div_ceil(4), format.block_byte())
            }
        };
        row_bytes(columns, bytes)?.checked_mul(usize::try_from(rows).ok()?)
    }
}

/// 圧縮形式、ミップマップ、キューブマップを扱うイメージです。
///
/// 画素を読み書きするには、[`convert_normal_format`](Self::convert_normal_format)で[`BaseImage`]に変換します。
///
/// データの並びは、DDSファイルやDirect3D 11と同じです。面ごとに、大きいミップマップから順に並べます。
/// 幅と高さは、ミップマップごとに半分にして端数を切り捨て、1より小さくはしません。行の間に余白はありません。
#[derive(Debug, Clone)]
pub struct TextureImage {
    format: TextureFormat,
    width: u32,
    height: u32,
    mip_map_count: u32,
    cube_map: bool,
    data: Vec<u8>,
}

impl TextureImage {
    /// 画素のデータから作ります。
    ///
    /// `mip_map_count`は、元の大きさの画像を含むミップマップの数です。使わなければ1にします。
    /// `cube_map`が`true`なら6面、`false`なら1面のデータを渡します。
    ///
    /// # Errors
    ///
    /// - パレットを持つ形式を指定したとき: [`ImageError::UnsupportedFormat`]
    /// - 幅か高さが0か、大きすぎるとき: [`ImageError::InvalidSize`]
    /// - `mip_map_count`が0か、1×1より小さい画像が必要になるとき: [`ImageError::InvalidMipMapCount`]
    /// - `data`の長さが、必要な長さと違うとき: [`ImageError::InvalidDataSize`]
    pub fn new(
        format: TextureFormat,
        width: u32,
        height: u32,
        mip_map_count: u32,
        cube_map: bool,
        data: Vec<u8>,
    ) -> Result<Self, ImageError> {
        let required = Self::data_size(format, width, height, mip_map_count, cube_map)?;
        let actual = data.len();
        if actual != required {
            return Err(ImageError::InvalidDataSize { required, actual });
        }
        Ok(Self {
            format,
            width,
            height,
            mip_map_count,
            cube_map,
            data,
        })
    }

    /// [`new`](Self::new)に渡すデータの、必要なバイト数を返します。
    ///
    /// # Errors
    ///
    /// 引数が不正なときに、[`new`](Self::new)と同じエラーを返します。
    pub fn data_size(
        format: TextureFormat,
        width: u32,
        height: u32,
        mip_map_count: u32,
        cube_map: bool,
    ) -> Result<usize, ImageError> {
        if matches!(format, TextureFormat::Normal(ColorData::Palette8 { .. })) {
            return Err(ImageError::UnsupportedFormat);
        }
        check_size(width, height)?;
        // 1×1になるまでに半分にできる回数に、元の画像の1を足した数。
        if !(1..=width.max(height).ilog2() + 1).contains(&mip_map_count) {
            return Err(ImageError::InvalidMipMapCount(mip_map_count));
        }
        surface_bytes(format, (width, height), mip_map_count)
            .and_then(|bytes| bytes.checked_mul(if cube_map { 6 } else { 1 }))
            .ok_or(ImageError::InvalidSize { width, height })
    }

    /// 画素の形式を返します。
    pub fn format(&self) -> TextureFormat {
        self.format
    }

    /// 最も大きいミップマップの幅を返します。
    pub fn width(&self) -> u32 {
        self.width
    }

    /// 最も大きいミップマップの高さを返します。
    pub fn height(&self) -> u32 {
        self.height
    }

    /// 元の大きさの画像を含む、ミップマップの数を返します。
    pub fn mip_map_count(&self) -> u32 {
        self.mip_map_count
    }

    /// 面の数を返します。キューブマップなら6、そうでなければ1です。
    pub fn graph_data_count(&self) -> u32 {
        if self.cube_map { 6 } else { 1 }
    }

    /// 全ての面とミップマップのデータを返します。長さが、イメージ全体のバイト数です。
    #[doc(alias = "GetBaseImageGraphDataSize")]
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// 全ての面とミップマップのデータを取り出します。
    pub fn into_data(self) -> Vec<u8> {
        self.data
    }

    /// `mip_map`番目のミップマップの幅と高さを返します。
    ///
    /// ミップマップがなければ`None`です。
    pub fn mip_map_size(&self, mip_map: u32) -> Option<(u32, u32)> {
        (mip_map < self.mip_map_count).then(|| self.level_size(mip_map))
    }

    /// `surface`番目の面の、`mip_map`番目のミップマップのデータを返します。
    ///
    /// # Errors
    ///
    /// 面かミップマップがなければ、[`ImageError::SurfaceNotFound`]を返します。
    pub fn surface_data(&self, surface: u32, mip_map: u32) -> Result<&[u8], ImageError> {
        let range = || {
            let (width, height) = self.mip_map_size(mip_map)?;
            let size = (self.width, self.height);
            let start = surface_bytes(self.format, size, self.mip_map_count)? * surface as usize
                + surface_bytes(self.format, size, mip_map)?;
            let len = self.format.image_bytes(width, height)?;
            self.data.get(start..start + len)
        };
        if surface < self.graph_data_count() {
            range()
        } else {
            None
        }
        .ok_or(ImageError::SurfaceNotFound { surface, mip_map })
    }

    /// `surface`番目の面の、`mip_map`番目のミップマップを、[`BaseImage`]に変換します。
    ///
    /// 圧縮した形式は[`ColorData::ARGB8`]になります。DXT2とDXT4は、アルファを掛ける前の色に戻します。
    /// 圧縮していない形式は、そのままの形式で複製します。
    ///
    /// # Errors
    ///
    /// - 面かミップマップがないとき: [`ImageError::SurfaceNotFound`]
    /// - BC7のとき: [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    #[doc(alias = "ConvertNormalFormatBaseImage")]
    pub fn convert_normal_format(
        &self,
        surface: u32,
        mip_map: u32,
    ) -> Result<BaseImage, ImageError> {
        let data = self.surface_data(surface, mip_map)?;
        let (width, height) = self.level_size(mip_map);
        let format = match self.format {
            TextureFormat::Normal(color_data) => {
                let pitch = width as usize * color_data.pixel_byte();
                let src = BaseImage::from_raw(width, height, color_data, pitch, data)?;
                let mut image = BaseImage::new(width, height, color_data)?;
                src.blt(&mut image, 0, 0);
                return Ok(image);
            }
            TextureFormat::Compressed(
                CompressedFormat::Bc7Unorm | CompressedFormat::Bc7UnormSrgb,
            ) => return Err(ImageError::UnsupportedFormat),
            TextureFormat::Compressed(format) => format,
        };
        let mut image = BaseImage::new(width, height, ColorData::ARGB8)?;
        let columns = width.div_ceil(4) as usize;
        for (index, block) in data.chunks_exact(format.block_byte()).enumerate() {
            let (left, top) = (index % columns * 4, index / columns * 4);
            for (pixel, color) in decode_block(format, block).into_iter().enumerate() {
                let (x, y) = (left + pixel % 4, top + pixel / 4);
                // 端のブロックには、イメージの外の画素が含まれる。
                if x < width as usize && y < height as usize {
                    image.set_components(x, y, Component::from_color(color));
                }
            }
        }
        Ok(image)
    }

    fn level_size(&self, mip_map: u32) -> (u32, u32) {
        level_size((self.width, self.height), mip_map)
    }
}

fn level_size((width, height): (u32, u32), mip_map: u32) -> (u32, u32) {
    ((width >> mip_map).max(1), (height >> mip_map).max(1))
}

/// 1つの面の、先頭から`count`個のミップマップのバイト数。
fn surface_bytes(format: TextureFormat, size: (u32, u32), count: u32) -> Option<usize> {
    (0..count).try_fold(0_usize, |total, mip_map| {
        let (width, height) = level_size(size, mip_map);
        total.checked_add(format.image_bytes(width, height)?)
    })
}

/// 1つのブロックを、左上から右下への16画素にする。
fn decode_block(format: CompressedFormat, block: &[u8]) -> [ColorU8; 16] {
    let (alpha, color) = block.split_at(block.len() - 8);
    let colors = decode_colors(color, format == CompressedFormat::Dxt1);
    let alphas = match format {
        CompressedFormat::Dxt2 | CompressedFormat::Dxt3 => decode_explicit_alpha(alpha),
        CompressedFormat::Dxt4 | CompressedFormat::Dxt5 => decode_interpolated_alpha(alpha),
        _ => return colors,
    };
    let premultiplied = matches!(format, CompressedFormat::Dxt2 | CompressedFormat::Dxt4);
    std::array::from_fn(|index| {
        let color = ColorU8 {
            a: alphas[index],
            ..colors[index]
        };
        if premultiplied {
            color.map_rgb(unpremultiply)
        } else {
            color
        }
    })
}

/// `bytes`を下位から`width`ビットずつ区切ったときの、`index`番目の値。
fn bits(bytes: &[u8], width: usize, index: usize) -> usize {
    let value = bytes
        .iter()
        .rev()
        .fold(0_u64, |value, &byte| (value << 8) | u64::from(byte));
    (value >> (width * index)) as usize & ((1 << width) - 1)
}

/// `transparent`なら、2色の大小によって、透明を使うかを切り替える。
fn decode_colors(block: &[u8], transparent: bool) -> [ColorU8; 16] {
    let code = |index| bits(&block[..4], 16, index) as u32;
    let color = |code: u32| {
        let level = |shift: u32, width: u32| {
            let value = (code >> shift) & ((1 << width) - 1);
            rescale(value, width, 8) as u8
        };
        ColorU8::new(level(11, 5), level(5, 6), level(0, 5), 255)
    };
    let (first, second) = (color(code(0)), color(code(1)));
    let mix = |rate1: u32, rate2: u32, a: u8| {
        let level = |first: u8, second: u8| {
            ((u32::from(first) * rate1 + u32::from(second) * rate2) / (rate1 + rate2)) as u8
        };
        ColorU8::new(
            level(first.r, second.r),
            level(first.g, second.g),
            level(first.b, second.b),
            a,
        )
    };
    let table = if transparent && code(0) <= code(1) {
        [first, second, mix(1, 1, 255), mix(1, 1, 0)]
    } else {
        [first, second, mix(2, 1, 255), mix(1, 2, 255)]
    };
    std::array::from_fn(|index| table[bits(&block[4..], 2, index)])
}

fn decode_explicit_alpha(block: &[u8]) -> [u8; 16] {
    std::array::from_fn(|index| (bits(block, 4, index) * 255 / 15) as u8)
}

fn decode_interpolated_alpha(block: &[u8]) -> [u8; 16] {
    let (first, second) = (usize::from(block[0]), usize::from(block[1]));
    let mix = |step: usize, steps: usize| ((first * (steps - step) + second * step) / steps) as u8;
    let table: [u8; 8] = std::array::from_fn(|index| match index {
        0 => block[0],
        1 => block[1],
        _ if first > second => mix(index - 1, 7),
        6 => 0,
        7 => 255,
        _ => mix(index - 1, 5),
    });
    std::array::from_fn(|index| table[bits(&block[2..], 3, index)])
}
