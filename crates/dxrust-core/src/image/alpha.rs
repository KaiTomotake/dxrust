use super::{BaseImage, ImageData, ImageError};
use crate::{ColorData, ColorU8, color::Component};

/// [`BaseImage::check_pixel_alpha`]が返す、アルファの使われ方です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelAlpha {
    /// アルファを持たない形式です。
    None,
    /// 全ての画素が不透明です。
    Opaque,
    /// 透明な画素があり、ほかは不透明です。全ての画素が透明な場合も含みます。
    Binary,
    /// 半透明の画素があります。
    Translucent,
}

/// 通常の色の成分を、アルファを掛けた値にする。
pub(super) fn premultiply(value: u8, alpha: u8) -> u8 {
    // 積は255 * 255以下なので、商は255以下になる。
    (u32::from(value) * u32::from(alpha) / 255) as u8
}

/// アルファを掛けた成分を、通常の値に戻す。
pub(super) fn unpremultiply(value: u8, alpha: u8) -> u8 {
    (u32::from(value) * 255)
        .checked_div(alpha.into())
        .map_or(0, |value| value.min(255) as u8)
}

impl ColorU8 {
    pub(super) fn map_rgb(self, map: impl Fn(u8, u8) -> u8) -> Self {
        let Self { b, g, r, a } = self;
        Self::new(map(r, a), map(g, a), map(b, a), a)
    }
}

impl<D: ImageData> BaseImage<D> {
    /// アルファがどのように使われているかを調べます。
    #[doc(alias = "CheckPixelAlphaBaseImage")]
    pub fn check_pixel_alpha(&self) -> PixelAlpha {
        if !self.color_data().has_alpha() {
            return PixelAlpha::None;
        }
        let mut result = PixelAlpha::Opaque;
        for y in 0..self.height as usize {
            for x in 0..self.width as usize {
                let alpha = self.components(x, y)[3].unwrap_or(Component::MAX).to_f32();
                if alpha >= 1.0 {
                    continue;
                }
                if alpha > 0.0 {
                    return PixelAlpha::Translucent;
                }
                // 負の値と非数は、整数にすると0になる。
                result = PixelAlpha::Binary;
            }
        }
        result
    }
}

impl BaseImage {
    /// 通常のアルファ付きイメージを、アルファを掛けたイメージに変換します。
    ///
    /// 形式は[`ColorData::ARGB8`]になります。アルファを持たない形式では、何もしません。
    ///
    /// # Errors
    ///
    /// 形式を変えるためのメモリが足りなければ、[`ImageError::OutOfMemory`]を返します。
    #[doc(alias = "ConvertPremulAlphaBaseImage")]
    pub fn convert_premul_alpha(&mut self) -> Result<(), ImageError> {
        self.convert_alpha(premultiply)
    }

    /// アルファを掛けたイメージを、通常のアルファ付きイメージに変換します。
    ///
    /// アルファが0の画素は、赤、緑、青も0になります。
    /// 形式は[`ColorData::ARGB8`]になります。アルファを持たない形式では、何もしません。
    ///
    /// # Errors
    ///
    /// 形式を変えるためのメモリが足りなければ、[`ImageError::OutOfMemory`]を返します。
    #[doc(alias = "ConvertInterpAlphaBaseImage")]
    pub fn convert_interp_alpha(&mut self) -> Result<(), ImageError> {
        self.convert_alpha(unpremultiply)
    }

    fn convert_alpha(&mut self, map: impl Fn(u8, u8) -> u8) -> Result<(), ImageError> {
        if !self.color_data().has_alpha() {
            return Ok(());
        }
        if self.color_data() != ColorData::ARGB8 {
            let mut converted = Self::new(self.width, self.height, ColorData::ARGB8)?;
            self.blt(&mut converted, 0, 0);
            *self = converted;
        }
        for y in 0..self.height as usize {
            for x in 0..self.width as usize {
                let color = self.color(x, y).map_rgb(&map);
                self.set_components(x, y, Component::from_color(color));
            }
        }
        Ok(())
    }
}
