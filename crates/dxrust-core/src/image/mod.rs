//! 画素をメモリ上に持つ基本イメージです。

mod alpha;
mod blt;
mod draw;
mod error;
mod texture;

pub use alpha::PixelAlpha;
pub use blt::{AlphaSource, ColorMatchBltOptions, ShavedMode};
pub use error::ImageError;
pub use texture::{CompressedFormat, TextureFormat, TextureImage};

use crate::{
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    ColorU8,
    PackedFormat,
    Palette,
    Rect,
    color::{Component, f16_to_f32, f32_to_f16},
};

mod sealed {
    pub trait Sealed {}

    impl Sealed for Vec<u8> {}
    impl Sealed for &[u8] {}
    impl Sealed for &mut [u8] {}
}

/// [`BaseImage`]の画素を置ける場所です。`Vec<u8>`、`&[u8]`、`&mut [u8]`が実装しています。
pub trait ImageData: sealed::Sealed + AsRef<[u8]> {}

/// [`BaseImage`]の画素を置ける場所のうち、書き込めるものです。
pub trait ImageDataMut: ImageData + AsMut<[u8]> {}

impl ImageData for Vec<u8> {}
impl ImageData for &[u8] {}
impl ImageData for &mut [u8] {}
impl ImageDataMut for Vec<u8> {}
impl ImageDataMut for &mut [u8] {}

/// 画素を借用している、読み取り専用の基本イメージです。
pub type BaseImageRef<'a> = BaseImage<&'a [u8]>;

/// 画素を借用している、書き込める基本イメージです。
pub type BaseImageMut<'a> = BaseImage<&'a mut [u8]>;

/// 画素をメモリ上に持つイメージです。DxLibの`BASEIMAGE`に当たります。
///
/// 画面やGPUがなくても使えます。圧縮形式、ミップマップ、キューブマップは[`TextureImage`]が扱います。
///
/// ```
/// use dxrust_core::{BaseImage, ColorData, Rect, get_color};
///
/// # fn main() -> Result<(), dxrust_core::ImageError> {
/// let mut image = BaseImage::new(64, 64, ColorData::ARGB8)?;
/// image.fill(get_color(0, 0, 128));
/// image.draw_circle(32, 32, 16, get_color(255, 255, 0), true);
///
/// let mut half = BaseImage::new(32, 64, ColorData::R5G6B5)?;
/// image.blt_rect(Rect::new(0, 0, 32, 64), &mut half, 0, 0);
/// assert_eq!(half.get_pixel(31, 32)?, get_color(255, 255, 0));
/// # Ok(())
/// # }
/// ```
#[doc(alias = "BASEIMAGE")]
#[doc(alias = "GRAPHIMAGE")]
#[doc(alias = "ReleaseBaseImage")]
#[doc(alias = "ReleaseGraphImage")]
#[derive(Debug, Clone)]
pub struct BaseImage<D = Vec<u8>> {
    format: Format,
    width: u32,
    height: u32,
    pitch: usize,
    /// 長さは`required_len`以上。
    data: D,
}

/// 画素の形式と、その形式だけが持つ値。
#[derive(Debug, Clone)]
enum Format {
    Palette8 { alpha: bool, palette: Box<Palette> },
    Packed(PackedFormat),
    Channels(ChannelFormat),
}

impl Format {
    fn color_data(&self) -> ColorData {
        match *self {
            Self::Palette8 { alpha, .. } => ColorData::Palette8 { alpha },
            Self::Packed(format) => ColorData::Packed(format),
            Self::Channels(format) => ColorData::Channels(format),
        }
    }

    /// 1画素のバイト列を読む。ない成分は`None`。
    fn read(&self, bytes: &[u8]) -> [Option<Component>; 4] {
        match self {
            Self::Palette8 { alpha, palette } => {
                let mut components = Component::from_color(palette[bytes[0]]).map(Some);
                if !alpha {
                    components[3] = None;
                }
                components
            }
            Self::Packed(format) => {
                let mut code = [0; 4];
                code[..bytes.len()].copy_from_slice(bytes);
                let code = u32::from_le_bytes(code);
                std::array::from_fn(|channel| {
                    let (value, width) = format.split(code, channel)?;
                    Some(Component::Unorm { value, width })
                })
            }
            Self::Channels(format) => {
                let mut channels = bytes.chunks_exact(format.channel_type().byte());
                std::array::from_fn(|_| {
                    let bytes = channels.next()?;
                    Some(match format.channel_type() {
                        ChannelType::U8 => Component::from_u8(bytes[0]),
                        ChannelType::U16 => Component::Unorm {
                            value: u16::from_le_bytes([bytes[0], bytes[1]]).into(),
                            width: 16,
                        },
                        ChannelType::F16 => {
                            Component::Float(f16_to_f32(u16::from_le_bytes([bytes[0], bytes[1]])))
                        }
                        ChannelType::F32 => Component::Float(f32::from_le_bytes([
                            bytes[0], bytes[1], bytes[2], bytes[3],
                        ])),
                    })
                })
            }
        }
    }

    /// 1画素を書く。
    ///
    /// ビット幅を狭める形式では、`shave`に成分の番号、値、書き込む幅を渡して値を求める。
    fn write(
        &self,
        bytes: &mut [u8],
        components: [Component; 4],
        mut shave: impl FnMut(usize, Component, u32) -> u32,
    ) {
        match self {
            Self::Palette8 { palette, .. } => {
                bytes[0] = palette.nearest(ColorU8::from_rgba(components.map(Component::to_u8)));
            }
            Self::Packed(format) => {
                let code = format.join(|channel, width| shave(channel, components[channel], width));
                bytes.copy_from_slice(&code.to_le_bytes()[..bytes.len()]);
            }
            Self::Channels(format) => {
                let channels = bytes.chunks_exact_mut(format.channel_type().byte());
                for (bytes, component) in channels.zip(components) {
                    match format.channel_type() {
                        ChannelType::U8 => bytes[0] = component.to_u8(),
                        ChannelType::U16 => {
                            let value = component.to_unorm(16) as u16;
                            bytes.copy_from_slice(&value.to_le_bytes());
                        }
                        ChannelType::F16 => {
                            let value = f32_to_f16(component.to_f32());
                            bytes.copy_from_slice(&value.to_le_bytes());
                        }
                        ChannelType::F32 => {
                            bytes.copy_from_slice(&component.to_f32().to_le_bytes());
                        }
                    }
                }
            }
        }
    }
}

/// 端数の処理をしない書き込みで、`Format::write`に渡す関数。
fn no_shave(_: usize, component: Component, width: u32) -> u32 {
    component.to_unorm(width)
}

/// 1行を4バイトの倍数にしたときのピッチ。
fn aligned_pitch(width: u32, pixel_byte: usize) -> Option<usize> {
    row_bytes(width, pixel_byte)?.checked_next_multiple_of(4)
}

fn row_bytes(width: u32, pixel_byte: usize) -> Option<usize> {
    usize::try_from(width).ok()?.checked_mul(pixel_byte)
}

/// 最後の行の余白を除いて、画素を置くのに必要なバイト数。
fn required_len(width: u32, height: u32, pitch: usize, pixel_byte: usize) -> Option<usize> {
    let last = usize::try_from(height).ok()?.checked_sub(1)?;
    pitch
        .checked_mul(last)?
        .checked_add(row_bytes(width, pixel_byte)?)
}

/// 座標を`i32`で扱えるように、大きさを制限する。
fn check_size(width: u32, height: u32) -> Result<(), ImageError> {
    let valid = 1..=i32::MAX as u32;
    if valid.contains(&width) && valid.contains(&height) {
        Ok(())
    } else {
        Err(ImageError::InvalidSize { width, height })
    }
}

/// 青、緑、赤、アルファの順に並んだバイト列を、色の列とみなす。4の倍数に満たない末尾は含まない。
fn as_colors(bytes: &[u8]) -> &[ColorU8] {
    let (pixels, _) = bytes.as_chunks::<4>();
    // SAFETY: `ColorU8`は`repr(C)`で、`u8`のフィールドを4つだけ持つ。そのため、大きさと境界は`[u8; 4]`と同じで、
    // どのバイト列も正しい値になる。長さと借用の期間は`pixels`と同じである。
    unsafe { std::slice::from_raw_parts(pixels.as_ptr().cast(), pixels.len()) }
}

/// [`as_colors`]の、書き換えられるもの。
fn as_colors_mut(bytes: &mut [u8]) -> &mut [ColorU8] {
    let (pixels, _) = bytes.as_chunks_mut::<4>();
    // SAFETY: `as_colors`と同じ理由で、`[u8; 4]`と`ColorU8`は互いに読み替えられる。
    // `pixels`の排他的な借用を引き継ぐので、ほかの参照と重ならない。
    unsafe { std::slice::from_raw_parts_mut(pixels.as_mut_ptr().cast(), pixels.len()) }
}

fn zeroed(bytes: usize) -> Result<Vec<u8>, ImageError> {
    let mut data = Vec::new();
    data.try_reserve_exact(bytes)
        .map_err(|_| ImageError::OutOfMemory { bytes })?;
    data.resize(bytes, 0);
    Ok(data)
}

impl BaseImage {
    /// 指定した大きさと形式のイメージを作ります。
    ///
    /// 画素は全て0です。1行のバイト数は4の倍数になります。
    /// パレットを持つ形式では、[`Palette::default`]のパレットを使います。
    ///
    /// # Errors
    ///
    /// - 幅か高さが0か、大きすぎるとき: [`ImageError::InvalidSize`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    #[doc(alias = "CreateColorDataBaseImage")]
    #[doc(alias = "MakeSoftImage")]
    #[doc(alias = "MakeColorDataSoftImage")]
    #[doc(alias = "CreateARGBF32ColorBaseImage")]
    #[doc(alias = "MakeARGBF32ColorSoftImage")]
    #[doc(alias = "CreateARGBF16ColorBaseImage")]
    #[doc(alias = "MakeARGBF16ColorSoftImage")]
    #[doc(alias = "CreateXRGB8ColorBaseImage")]
    #[doc(alias = "MakeXRGB8ColorSoftImage")]
    #[doc(alias = "CreateARGB8ColorBaseImage")]
    #[doc(alias = "MakeARGB8ColorSoftImage")]
    #[doc(alias = "CreateRGBA8ColorBaseImage")]
    #[doc(alias = "MakeRGBA8ColorSoftImage")]
    #[doc(alias = "CreateABGR8ColorBaseImage")]
    #[doc(alias = "MakeABGR8ColorSoftImage")]
    #[doc(alias = "CreateBGRA8ColorBaseImage")]
    #[doc(alias = "MakeBGRA8ColorSoftImage")]
    #[doc(alias = "CreateARGB4ColorBaseImage")]
    #[doc(alias = "MakeARGB4ColorSoftImage")]
    #[doc(alias = "CreateA1R5G5B5ColorBaseImage")]
    #[doc(alias = "MakeA1R5G5B5ColorSoftImage")]
    #[doc(alias = "CreateX1R5G5B5ColorBaseImage")]
    #[doc(alias = "MakeX1R5G5B5ColorSoftImage")]
    #[doc(alias = "CreateR5G5B5A1ColorBaseImage")]
    #[doc(alias = "MakeR5G5B5A1ColorSoftImage")]
    #[doc(alias = "CreateR5G6B5ColorBaseImage")]
    #[doc(alias = "MakeR5G6B5ColorSoftImage")]
    #[doc(alias = "CreateRGB8ColorBaseImage")]
    #[doc(alias = "MakeRGB8ColorSoftImage")]
    #[doc(alias = "CreatePAL8ColorBaseImage")]
    #[doc(alias = "MakePAL8ColorSoftImage")]
    pub fn new(width: u32, height: u32, color_data: ColorData) -> Result<Self, ImageError> {
        check_size(width, height)?;
        let (pitch, len) = aligned_pitch(width, color_data.pixel_byte())
            .and_then(|pitch| Some((pitch, pitch.checked_mul(usize::try_from(height).ok()?)?)))
            .ok_or(ImageError::InvalidSize { width, height })?;
        Self::from_raw(width, height, color_data, pitch, zeroed(len)?)
    }

    /// 画素の形式を変えます。
    ///
    /// 色の変換の規則は、[`blt_rect`](Self::blt_rect)と同じです。すでにその形式なら、何もしません。
    /// パレットを持つ形式どうしでは、パレットを変えずに、アルファを使うかだけを変えます。
    /// 使っていなかったアルファを使うようにするときは、全ての色を不透明にします。
    /// ほかの形式からパレットを持つ形式への変換では、[`Palette::default`]のパレットを使います。
    ///
    /// ```
    /// use dxrust_core::{BaseImage, ColorData, get_color};
    ///
    /// # fn main() -> Result<(), dxrust_core::ImageError> {
    /// let mut image = BaseImage::new(8, 8, ColorData::R5G6B5)?;
    /// image.fill(get_color(255, 0, 0));
    /// image.convert_color_data(ColorData::ARGB8)?;
    /// assert_eq!(image.color_data(), ColorData::ARGB8);
    /// assert_eq!(image.get_pixel(0, 0)?, get_color(255, 0, 0));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// どちらの場合も、イメージは変わりません。
    ///
    /// - 変換した画素を置くメモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 変換した画素のバイト数が`usize`を超えるとき: [`ImageError::InvalidSize`]。32ビットの環境だけで起きます。
    pub fn convert_color_data(&mut self, color_data: ColorData) -> Result<(), ImageError> {
        if self.color_data() == color_data {
            return Ok(());
        }
        if let (Format::Palette8 { alpha, palette }, ColorData::Palette8 { alpha: use_alpha }) =
            (&mut self.format, color_data)
        {
            *alpha = use_alpha;
            if use_alpha {
                **palette = Palette::new(palette.colors().map(|color| ColorU8 { a: 255, ..color }));
            }
            return Ok(());
        }
        let mut converted = Self::new(self.width, self.height, color_data)?;
        self.blt(&mut converted, 0, 0);
        *self = converted;
        Ok(())
    }
}

impl<D: ImageData> BaseImage<D> {
    /// すでにある画素のデータから作ります。
    ///
    /// `pitch`は、ある行の先頭から次の行の先頭までのバイト数です。最後の行の後ろの余白は、なくてもかまいません。
    /// パレットを持つ形式では、[`Palette::default`]のパレットを使います。
    /// 別のパレットにするには、[`palette_mut`](Self::palette_mut)で書き換えます。
    ///
    /// # Errors
    ///
    /// - 幅か高さが0か、大きすぎるとき: [`ImageError::InvalidSize`]
    /// - `pitch`が1行の画素より小さいとき: [`ImageError::InvalidPitch`]
    /// - `data`が短いとき: [`ImageError::InvalidDataSize`]
    pub fn from_raw(
        width: u32,
        height: u32,
        color_data: ColorData,
        pitch: usize,
        data: D,
    ) -> Result<Self, ImageError> {
        check_size(width, height)?;
        let pixel_byte = color_data.pixel_byte();
        let invalid_size = ImageError::InvalidSize { width, height };
        let row = row_bytes(width, pixel_byte).ok_or(invalid_size.clone())?;
        if pitch < row {
            return Err(ImageError::InvalidPitch {
                pitch,
                required: row,
            });
        }
        let required = required_len(width, height, pitch, pixel_byte).ok_or(invalid_size)?;
        let actual = data.as_ref().len();
        if actual < required {
            return Err(ImageError::InvalidDataSize { required, actual });
        }
        let format = match color_data {
            ColorData::Palette8 { alpha } => Format::Palette8 {
                alpha,
                palette: Box::default(),
            },
            ColorData::Packed(format) => Format::Packed(format),
            ColorData::Channels(format) => Format::Channels(format),
        };
        Ok(Self {
            format,
            width,
            height,
            pitch,
            data,
        })
    }

    /// 画素の形式を返します。
    pub fn color_data(&self) -> ColorData {
        self.format.color_data()
    }

    /// 幅を返します。
    #[doc(alias = "GetSoftImageSize")]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// 高さを返します。
    #[doc(alias = "GetSoftImageSize")]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// イメージ全体の矩形を返します。
    pub fn rect(&self) -> Rect {
        // `check_size`により、`i32`に収まる。
        Rect::new(0, 0, self.width as i32, self.height as i32)
    }

    /// ある行の先頭から次の行の先頭までのバイト数を返します。
    #[doc(alias = "GetPitchSoftImage")]
    pub fn pitch(&self) -> usize {
        self.pitch
    }

    /// 画素のデータを返します。
    #[doc(alias = "GetImageAddressSoftImage")]
    pub fn data(&self) -> &[u8] {
        self.data.as_ref()
    }

    /// 画素のデータを取り出します。
    pub fn into_data(self) -> D {
        self.data
    }

    /// 全ての行の、余白を含むバイト数を返します。
    ///
    /// ほかのイメージの一部を借用しているときは、[`data`](Self::data)の長さと異なることがあります。
    #[doc(alias = "GetBaseImageGraphDataSize")]
    pub fn graph_data_size(&self) -> usize {
        self.pitch * self.height as usize
    }

    /// 全体を借用している、読み取り専用のイメージを返します。
    ///
    /// 画素は複製しません。パレットは複製します。
    pub fn as_image_ref(&self) -> BaseImageRef<'_> {
        BaseImage {
            format: self.format.clone(),
            width: self.width,
            height: self.height,
            pitch: self.pitch,
            data: self.data.as_ref(),
        }
    }

    /// `rect`の部分だけを使う、読み取り専用のイメージを返します。
    ///
    /// 画素は複製しません。パレットは複製します。
    ///
    /// # Errors
    ///
    /// `rect`が空か、イメージからはみ出しているときは、[`ImageError::InvalidRect`]を返します。
    #[doc(alias = "DerivationBaseImage")]
    pub fn derivation(&self, rect: Rect) -> Result<BaseImageRef<'_>, ImageError> {
        let range = self.derivation_range(rect)?;
        Ok(BaseImage {
            format: self.format.clone(),
            width: rect.width(),
            height: rect.height(),
            pitch: self.pitch,
            data: &self.data.as_ref()[range],
        })
    }

    fn derivation_range(&self, rect: Rect) -> Result<std::ops::Range<usize>, ImageError> {
        if !self.rect().contains_rect(rect) {
            return Err(ImageError::InvalidRect(rect));
        }
        let pixel_byte = self.pixel_byte();
        // 矩形がイメージに含まれるので、座標は0以上で、終わりはデータの長さを超えない。
        let start = self.offset(rect.left as usize, rect.top as usize);
        let end = self.offset(rect.right as usize - 1, rect.bottom as usize - 1) + pixel_byte;
        Ok(start..end)
    }

    /// パレットを返します。パレットを持つ形式でなければ`None`です。
    #[doc(alias = "CheckPaletteSoftImage")]
    pub fn palette(&self) -> Option<&Palette> {
        match &self.format {
            Format::Palette8 { palette, .. } => Some(palette),
            _ => None,
        }
    }

    /// パレットを、書き換えられる参照で返します。パレットを持つ形式でなければ`None`です。
    pub fn palette_mut(&mut self) -> Option<&mut Palette> {
        match &mut self.format {
            Format::Palette8 { palette, .. } => Some(palette),
            _ => None,
        }
    }

    /// パレットの色を返します。
    ///
    /// アルファを使わない形式でも、パレットに設定したアルファをそのまま返します。
    ///
    /// # Errors
    ///
    /// パレットを持つ形式でなければ、[`ImageError::NotPalette`]を返します。
    #[doc(alias = "GetPaletteBaseImage")]
    #[doc(alias = "GetPaletteSoftImage")]
    pub fn get_palette(&self, palette_no: u8) -> Result<ColorU8, ImageError> {
        let palette = self.palette().ok_or(ImageError::NotPalette)?;
        Ok(palette[palette_no])
    }

    /// パレットの色を変えます。
    ///
    /// # Errors
    ///
    /// パレットを持つ形式でなければ、[`ImageError::NotPalette`]を返します。
    #[doc(alias = "SetPaletteBaseImage")]
    #[doc(alias = "SetPaletteSoftImage")]
    pub fn set_palette(&mut self, palette_no: u8, color: ColorU8) -> Result<(), ImageError> {
        let palette = self.palette_mut().ok_or(ImageError::NotPalette)?;
        palette[palette_no] = color;
        Ok(())
    }

    /// 使っているパレット番号の最大値を返します。
    ///
    /// # Errors
    ///
    /// パレットを持つ形式でなければ、[`ImageError::NotPalette`]を返します。
    #[doc(alias = "GetBaseImageUseMaxPaletteNo")]
    pub fn use_max_palette_no(&self) -> Result<u8, ImageError> {
        self.palette().ok_or(ImageError::NotPalette)?;
        let max = self.rows().flatten().copied().max();
        Ok(max.unwrap_or(0))
    }

    /// 画素のパレット番号を返します。
    ///
    /// # Errors
    ///
    /// - パレットを持つ形式でないとき: [`ImageError::NotPalette`]
    /// - 座標がイメージの外にあるとき: [`ImageError::OutOfRange`]
    #[doc(alias = "GetPixelPalCodeBaseImage")]
    #[doc(alias = "GetPixelPalCodeSoftImage")]
    pub fn get_pixel_pal_code(&self, x: i32, y: i32) -> Result<u8, ImageError> {
        self.palette().ok_or(ImageError::NotPalette)?;
        let (x, y) = self.check_position(x, y)?;
        Ok(self.pixel(x, y)[0])
    }

    /// 画素の色を、各成分が0から255の値で返します。
    ///
    /// ない成分は255にします。1.0を超える小数は255に、負の小数は0にします。
    ///
    /// # Errors
    ///
    /// 座標がイメージの外にあれば、[`ImageError::OutOfRange`]を返します。
    #[doc(alias = "GetPixelBaseImage")]
    #[doc(alias = "GetPixelSoftImage")]
    #[doc(alias = "GetGraphImageFullColorCode")]
    pub fn get_pixel(&self, x: i32, y: i32) -> Result<ColorU8, ImageError> {
        let (x, y) = self.check_position(x, y)?;
        Ok(self.color(x, y))
    }

    /// 画素の色を、小数で返します。整数の形式では、各成分の最大値が1.0になります。
    ///
    /// ない成分は1.0にします。小数の形式の値は、範囲外の値もそのまま返します。
    ///
    /// # Errors
    ///
    /// 座標がイメージの外にあれば、[`ImageError::OutOfRange`]を返します。
    #[doc(alias = "GetPixelBaseImageF")]
    #[doc(alias = "GetPixelSoftImageF")]
    pub fn get_pixel_f(&self, x: i32, y: i32) -> Result<ColorF, ImageError> {
        let (x, y) = self.check_position(x, y)?;
        let [r, g, b, a] = self
            .components(x, y)
            .map(|component| component.unwrap_or(Component::MAX).to_f32());
        Ok(ColorF::new(r, g, b, a))
    }

    fn pixel_byte(&self) -> usize {
        self.color_data().pixel_byte()
    }

    fn offset(&self, x: usize, y: usize) -> usize {
        y * self.pitch + x * self.pixel_byte()
    }

    fn check_position(&self, x: i32, y: i32) -> Result<(usize, usize), ImageError> {
        match (u32::try_from(x), u32::try_from(y)) {
            (Ok(px), Ok(py)) if px < self.width && py < self.height => {
                Ok((px as usize, py as usize))
            }
            _ => Err(ImageError::OutOfRange { x, y }),
        }
    }

    /// 1画素のバイト列。座標はイメージの中になければならない。
    fn pixel(&self, x: usize, y: usize) -> &[u8] {
        let offset = self.offset(x, y);
        &self.data.as_ref()[offset..offset + self.pixel_byte()]
    }

    fn components(&self, x: usize, y: usize) -> [Option<Component>; 4] {
        self.format.read(self.pixel(x, y))
    }

    fn color(&self, x: usize, y: usize) -> ColorU8 {
        ColorU8::from_rgba(
            self.components(x, y)
                .map(|component| component.unwrap_or(Component::MAX).to_u8()),
        )
    }

    /// 余白を除いた各行のバイト列を、上から順に返します。
    ///
    /// どの形式でも使えます。1画素のバイト数は[`ColorData::pixel_byte`]で得られます。
    pub fn rows(&self) -> impl DoubleEndedIterator<Item = &[u8]> + ExactSizeIterator {
        let row = self.width as usize * self.pixel_byte();
        self.data
            .as_ref()
            .chunks(self.pitch)
            .take(self.height as usize)
            .map(move |line| &line[..row])
    }

    /// 各行の画素を、色のスライスで上から順に返します。
    ///
    /// 画素ごとの変換と座標の確認をせず、直接読むので、多くの画素を調べるときは
    /// [`get_pixel`](Self::get_pixel)より高速です。
    /// [`ColorData::XRGB8`]の`a`は、使わないビットの値です。意味はありません。
    ///
    /// ```
    /// use dxrust_core::{BaseImage, ColorData, get_color};
    ///
    /// # fn main() -> Result<(), dxrust_core::ImageError> {
    /// let mut image = BaseImage::new(4, 3, ColorData::ARGB8)?;
    /// image.set_pixel(2, 1, get_color(255, 0, 0))?;
    ///
    /// // 座標で読むときは、先に行を集めておく。
    /// let rows: Vec<_> = image.color_rows()?.collect();
    /// assert_eq!(rows[1][2], get_color(255, 0, 0));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 形式が[`ColorData::ARGB8`]でも[`ColorData::XRGB8`]でもなければ、[`ImageError::UnsupportedFormat`]を返します。
    #[doc(alias = "GetPixelSoftImage_Unsafe_ARGB8")]
    #[doc(alias = "GetPixelSoftImage_Unsafe_XRGB8")]
    pub fn color_rows(
        &self,
    ) -> Result<impl DoubleEndedIterator<Item = &[ColorU8]> + ExactSizeIterator, ImageError> {
        self.check_color_rows()?;
        Ok(self.rows().map(as_colors))
    }

    /// 画素の並びが[`ColorU8`]と同じ形式か。
    fn check_color_rows(&self) -> Result<(), ImageError> {
        match self.color_data() {
            ColorData::ARGB8 | ColorData::XRGB8 => Ok(()),
            _ => Err(ImageError::UnsupportedFormat),
        }
    }
}

impl<D: ImageDataMut> BaseImage<D> {
    /// 画素のデータを、書き換えられる参照で返します。
    #[doc(alias = "GetImageAddressSoftImage")]
    pub fn data_mut(&mut self) -> &mut [u8] {
        self.data.as_mut()
    }

    /// `rect`の部分だけを使う、書き込めるイメージを返します。
    ///
    /// 画素は複製しないので、書き込みは元のイメージに反映されます。パレットは複製します。
    ///
    /// # Errors
    ///
    /// `rect`が空か、イメージからはみ出しているときは、[`ImageError::InvalidRect`]を返します。
    #[doc(alias = "DerivationBaseImage")]
    pub fn derivation_mut(&mut self, rect: Rect) -> Result<BaseImageMut<'_>, ImageError> {
        let range = self.derivation_range(rect)?;
        Ok(BaseImage {
            format: self.format.clone(),
            width: rect.width(),
            height: rect.height(),
            pitch: self.pitch,
            data: &mut self.data.as_mut()[range],
        })
    }

    /// 画素のパレット番号を変えます。
    ///
    /// # Errors
    ///
    /// - パレットを持つ形式でないとき: [`ImageError::NotPalette`]
    /// - 座標がイメージの外にあるとき: [`ImageError::OutOfRange`]
    #[doc(alias = "SetPixelPalCodeBaseImage")]
    #[doc(alias = "DrawPixelPalCodeSoftImage")]
    pub fn set_pixel_pal_code(&mut self, x: i32, y: i32, palette_no: u8) -> Result<(), ImageError> {
        self.palette().ok_or(ImageError::NotPalette)?;
        let (x, y) = self.check_position(x, y)?;
        self.pixel_mut(x, y)[0] = palette_no;
        Ok(())
    }

    /// 画素の色を変えます。
    ///
    /// 形式にない成分は無視します。パレットを持つ形式では、最も近い色の番号を書きます。
    ///
    /// # Errors
    ///
    /// 座標がイメージの外にあれば、[`ImageError::OutOfRange`]を返します。
    #[doc(alias = "SetPixelBaseImage")]
    #[doc(alias = "DrawPixelSoftImage")]
    pub fn set_pixel(&mut self, x: i32, y: i32, color: ColorU8) -> Result<(), ImageError> {
        let (x, y) = self.check_position(x, y)?;
        self.set_components(x, y, Component::from_color(color));
        Ok(())
    }

    /// 画素の色を、小数で指定して変えます。
    ///
    /// 整数の形式では、1.0を超える値は最大値に、負の値と非数は0にします。
    ///
    /// # Errors
    ///
    /// 座標がイメージの外にあれば、[`ImageError::OutOfRange`]を返します。
    #[doc(alias = "SetPixelBaseImageF")]
    #[doc(alias = "DrawPixelSoftImageF")]
    pub fn set_pixel_f(&mut self, x: i32, y: i32, color: ColorF) -> Result<(), ImageError> {
        let (x, y) = self.check_position(x, y)?;
        let ColorF { r, g, b, a } = color;
        self.set_components(x, y, [r, g, b, a].map(Component::Float));
        Ok(())
    }

    /// 左右を反転します。
    #[doc(alias = "ReverseBaseImageH")]
    #[doc(alias = "ReverseSoftImageH")]
    #[doc(alias = "ReverseGraphImage")]
    pub fn reverse_h(&mut self) {
        let pixel_byte = self.pixel_byte();
        for row in self.rows_mut() {
            // 全体をバイト単位で逆順にしてから、画素の中の並びを元に戻す。
            row.reverse();
            row.chunks_exact_mut(pixel_byte).for_each(<[u8]>::reverse);
        }
    }

    /// 上下を反転します。
    #[doc(alias = "ReverseBaseImageV")]
    #[doc(alias = "ReverseSoftImageV")]
    pub fn reverse_v(&mut self) {
        let mut rows = self.rows_mut();
        while let (Some(top), Some(bottom)) = (rows.next(), rows.next_back()) {
            top.swap_with_slice(bottom);
        }
    }

    /// 上下と左右を反転します。180度の回転と同じです。
    #[doc(alias = "ReverseBaseImage")]
    #[doc(alias = "ReverseSoftImage")]
    pub fn reverse(&mut self) {
        self.reverse_h();
        self.reverse_v();
    }

    fn pixel_mut(&mut self, x: usize, y: usize) -> &mut [u8] {
        let offset = self.offset(x, y);
        let pixel_byte = self.pixel_byte();
        &mut self.data.as_mut()[offset..offset + pixel_byte]
    }

    fn set_components(&mut self, x: usize, y: usize, components: [Component; 4]) {
        self.set_components_shaved(x, y, components, no_shave);
    }

    fn set_components_shaved(
        &mut self,
        x: usize,
        y: usize,
        components: [Component; 4],
        shave: impl FnMut(usize, Component, u32) -> u32,
    ) {
        let offset = self.offset(x, y);
        let pixel_byte = self.pixel_byte();
        let bytes = &mut self.data.as_mut()[offset..offset + pixel_byte];
        self.format.write(bytes, components, shave);
    }

    /// 余白を除いた各行のバイト列を、書き換えられるスライスで上から順に返します。
    ///
    /// どの形式でも使えます。1画素のバイト数は[`ColorData::pixel_byte`]で得られます。
    pub fn rows_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut [u8]> + ExactSizeIterator {
        let row = self.width as usize * self.pixel_byte();
        let end = self.pitch * (self.height as usize - 1) + row;
        self.data.as_mut()[..end]
            .chunks_mut(self.pitch)
            .map(move |line| &mut line[..row])
    }

    /// 各行の画素を、書き換えられる色のスライスで上から順に返します。
    ///
    /// 画素ごとの変換と座標の確認をせず、直接書くので、多くの画素を変えるときは
    /// [`set_pixel`](Self::set_pixel)より高速です。
    /// [`ColorData::XRGB8`]の`a`は、使わないビットの値です。どの値を書いても、不透明として扱います。
    ///
    /// ```
    /// use dxrust_core::{BaseImage, ColorData, get_color};
    ///
    /// # fn main() -> Result<(), dxrust_core::ImageError> {
    /// let mut image = BaseImage::new(256, 64, ColorData::ARGB8)?;
    /// for row in image.color_rows_mut()? {
    ///     for (x, pixel) in row.iter_mut().enumerate() {
    ///         *pixel = get_color(x as u8, 0, 0);
    ///     }
    /// }
    /// assert_eq!(image.get_pixel(200, 10)?, get_color(200, 0, 0));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 形式が[`ColorData::ARGB8`]でも[`ColorData::XRGB8`]でもなければ、[`ImageError::UnsupportedFormat`]を返します。
    #[doc(alias = "DrawPixelSoftImage_Unsafe_ARGB8")]
    #[doc(alias = "DrawPixelSoftImage_Unsafe_XRGB8")]
    pub fn color_rows_mut(
        &mut self,
    ) -> Result<impl DoubleEndedIterator<Item = &mut [ColorU8]> + ExactSizeIterator, ImageError>
    {
        self.check_color_rows()?;
        Ok(self.rows_mut().map(as_colors_mut))
    }
}
