//! 基本イメージへの文字列の転送。

use dxrust_core::{BaseImage, ColorMatchBltOptions, ImageDataMut};

use super::Font;
use crate::{CoreError, Dx, Error};

fn clamp(value: i64) -> i32 {
    // イメージの大きさは`i32`に収まるため、端に寄せても、はみ出すことは変わらない。
    value.clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

/// 基本イメージに文字列を転送する関数です。
impl Dx {
    /// 既定のフォントを使って、基本イメージに文字列を転送します。`FontBaseImageBlt`に当たります。
    ///
    /// [`Dx::font_base_image_blt_to_handle`]に、[`Dx::default_font_handle`]を渡した場合と同じです。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::font_base_image_blt_to_handle`]と同じです。
    #[doc(alias = "FontBaseImageBltWithStrLen")]
    pub fn font_base_image_blt<D: ImageDataMut>(
        &self,
        x: i32,
        y: i32,
        text: &str,
        dest: &mut BaseImage<D>,
        dest_edge: Option<&mut BaseImage<D>>,
        vertical: bool,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.font_base_image_blt_to_handle(x, y, text, dest, dest_edge, &font, vertical)
    }

    /// 基本イメージに文字列を転送します。`FontBaseImageBltToHandle`に当たります。
    ///
    /// 文字列の左上が、`(x, y)`になります。`vertical`が`true`なら、文字を上から下へ、行を右から左へ並べます。
    /// 文字の向きは変わりません。縦書きの字形にするには、名前が`@`で始まるフォントを使います。
    ///
    /// 混ぜずに、字形の画像で上書きします。字形は白で、文字の濃さはアルファで表します。
    /// 縁のあるフォントでは、`dest`に本体を、`dest_edge`に縁を転送します。縁のないフォントでは、`dest_edge`は変わりません。
    /// イメージからはみ出す部分は無視します。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{BaseImage, ColorData, FontOptions};
    ///
    /// let font = dx.create_font_to_handle(&FontOptions::default())?;
    /// let mut image = BaseImage::new(200, 32, ColorData::ARGB8)?;
    /// dx.font_base_image_blt_to_handle(0, 0, "こんにちは", &mut image, None, &font, false)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 字形とメモリのエラーでは、それより前の文字は転送済みです。
    ///
    /// - `dest_edge`の大きさが、`dest`と違うとき: [`CoreError::InvalidArgument`]
    /// - 字形を得られないとき: [`FontError::Glyph`](crate::FontError::Glyph)
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったフォントのとき: [`Error::HandleOwnerMismatch`]
    #[doc(alias = "FontBaseImageBltToHandleWithStrLen")]
    #[expect(clippy::too_many_arguments, reason = "DxLibの引数の並びに合わせるため")]
    pub fn font_base_image_blt_to_handle<D: ImageDataMut>(
        &self,
        x: i32,
        y: i32,
        text: &str,
        dest: &mut BaseImage<D>,
        mut dest_edge: Option<&mut BaseImage<D>>,
        font: &Font,
        vertical: bool,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resource = font.get(inner)?;
        if let Some(edge) = &dest_edge
            && edge.rect() != dest.rect()
        {
            return Err(CoreError::invalid_argument(
                "dest_edge",
                "縁のイメージは、本体のイメージと同じ大きさにしてください",
            )
            .into());
        }
        let options = ColorMatchBltOptions::default();
        resource.layout(
            text,
            vertical,
            inner.font.ignore_lf(),
            |glyph_x, glyph_y, glyph| {
                let x = clamp(i64::from(x) + glyph_x);
                let y = clamp(i64::from(y) + glyph_y);
                if let Some(body) = &glyph.body {
                    body.color_match_blt(body.rect(), dest, x, y, &options)?;
                }
                if let (Some(edge), Some(dest)) = (&glyph.edge, &mut dest_edge) {
                    edge.color_match_blt(edge.rect(), dest, x, y, &options)?;
                }
                Ok(())
            },
        )
    }
}
