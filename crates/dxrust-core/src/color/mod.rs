//! 色の値と、画素の形式です。

mod component;
mod format;
mod palette;

pub(crate) use component::{Component, f16_to_f32, f32_to_f16, max_of, rescale};
pub use format::{ChannelFormat, ChannelType, ColorData, PackedFormat};
pub use palette::Palette;

/// 各成分が8ビットの色です。DxLibの`COLOR_U8`に当たります。
///
/// メモリ上の並びは`COLOR_U8`と同じ青、緑、赤、アルファです。
#[doc(alias = "COLOR_U8")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(C)]
pub struct ColorU8 {
    /// 青。
    pub b: u8,
    /// 緑。
    pub g: u8,
    /// 赤。
    pub r: u8,
    /// アルファ。0が透明、255が不透明です。
    pub a: u8,
}

impl ColorU8 {
    /// 赤、緑、青、アルファの順に指定して作ります。
    #[doc(alias = "GetColorU8")]
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { b, g, r, a }
    }

    /// `0xAARRGGBB`の形の値から作ります。
    pub const fn from_argb(argb: u32) -> Self {
        let [b, g, r, a] = argb.to_le_bytes();
        Self { b, g, r, a }
    }

    /// `0xAARRGGBB`の形の値にします。
    pub const fn to_argb(self) -> u32 {
        u32::from_le_bytes([self.b, self.g, self.r, self.a])
    }

    pub(crate) const fn to_rgba(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }

    pub(crate) const fn from_rgba([r, g, b, a]: [u8; 4]) -> Self {
        Self { b, g, r, a }
    }
}

/// 各成分が浮動小数点数の色です。DxLibの`COLOR_F`に当たります。
///
/// 0.0が最小、1.0が最大の明るさです。範囲外の値も持てます。
#[doc(alias = "COLOR_F")]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[repr(C)]
pub struct ColorF {
    /// 赤。
    pub r: f32,
    /// 緑。
    pub g: f32,
    /// 青。
    pub b: f32,
    /// アルファ。0.0が透明、1.0が不透明です。
    pub a: f32,
}

impl ColorF {
    /// 赤、緑、青、アルファの順に指定して作ります。
    #[doc(alias = "GetColorF")]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
}

/// 不透明な色を作ります。
///
/// DxLibの`GetColor`に当たります。`GetColor2`で得ていた成分は、[`ColorU8`]のフィールドから読めます。
#[doc(alias = "GetColor")]
#[doc(alias = "GetColor2")]
pub const fn get_color(red: u8, green: u8, blue: u8) -> ColorU8 {
    ColorU8::new(red, green, blue, 255)
}
