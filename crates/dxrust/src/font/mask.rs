//! マスク画面への文字列の描画。

use super::{ArrangeOptions, CharShape, Font, draw::to_text};
use crate::{Dx, Error, graphics::mask_value};

/// 描くとみなす、字形の濃さの下限。255の半分以上。
const MIN_COVERAGE: u32 = 128;

/// 縁の上に本体を重ねたときの濃さ。
fn coverage(body: u8, edge: u8) -> u32 {
    let rest = |coverage: u8| 255 - u32::from(coverage);
    255 - rest(body) * rest(edge) / 255
}

/// マスク画面に文字列を描く関数です。
impl Dx {
    /// 既定のフォントを使って、マスク画面に文字列を描きます。`DrawStringMask`に当たります。
    ///
    /// [`Dx::draw_string_mask_to_handle`]に、[`Dx::default_font_handle`]を渡した場合と同じです。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_mask_to_handle`]と同じです。
    #[doc(alias = "DrawNStringMask")]
    #[doc(alias = "DrawFormatStringMask")]
    pub fn draw_string_mask(
        &self,
        x: i32,
        y: i32,
        flag: bool,
        text: impl std::fmt::Display,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_string_mask_to_handle(x, y, flag, text, &font)
    }

    /// マスク画面に文字列を描きます。`DrawStringMaskToHandle`に当たります。
    ///
    /// 文字列の左上を`(x, y)`に合わせて横書きにし、字形の部分の値を、`flag`が`true`なら255に、`false`なら0にします。
    /// 字形の濃さが半分以上の画素を、字形の部分とします。縁のあるフォントでは、縁も含みます。
    /// 描く範囲([`Dx::set_draw_area`])の外は変わりません。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, font: &dxrust::Font, graph: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// // 文字の形に画像を切り抜いて描く。
    /// dx.create_mask_screen()?;
    /// dx.fill_mask_screen(true)?;
    /// dx.draw_string_mask_to_handle(10, 10, false, "切り抜き", font)?;
    /// dx.draw_graph(0, 0, graph, false)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 字形とメモリのエラーでは、それより前の文字は描画済みです。
    ///
    /// - マスク画面がないとき: [`GraphicsError::MaskScreenNotCreated`](crate::GraphicsError::MaskScreenNotCreated)
    /// - `text`の[`Display`](std::fmt::Display)が失敗を返したとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
    /// - 字形を得られないとき: [`FontError::Glyph`](crate::FontError::Glyph)。フォントデータファイルに字形がないときは[`FontError::GlyphNotFound`](crate::FontError::GlyphNotFound)
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったフォントのとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のとき、[`Dx::shadow_map_draw`]でシャドウマップに描いているとき、
    ///   先に呼んだ描画に失敗したとき: [`Error::Graphics`]
    #[doc(alias = "DrawNStringMaskToHandle")]
    #[doc(alias = "DrawFormatStringMaskToHandle")]
    pub fn draw_string_mask_to_handle(
        &self,
        x: i32,
        y: i32,
        flag: bool,
        text: impl std::fmt::Display,
        font: &Font,
    ) -> Result<(), Error> {
        self.enter();
        let text = to_text(text)?;
        let inner = self.enter();
        let resource = font.get(inner)?;
        self.write_mask_screen(|screen, area| {
            let options = ArrangeOptions {
                ignore_lf: inner.font.ignore_lf(),
                uses_images: false,
            };
            resource.layout(&text, false, options, |placed| {
                let CharShape::Glyph(glyph) = placed.shape else {
                    return Ok(());
                };
                // 描画先の大きさは`i32`に収まるため、`i32`で表せない位置の字形は、必ずはみ出す。
                let position = (
                    i32::try_from(i64::from(x) + placed.x),
                    i32::try_from(i64::from(y) + placed.y),
                );
                let (Ok(x), Ok(y)) = position else {
                    return Ok(());
                };
                let alpha = |image: &Option<_>, x, y| {
                    let image: Option<&dxrust_core::BaseImage> = image.as_ref();
                    // 本体と縁の画像は、同じ大きさである。
                    image
                        .and_then(|image| image.get_pixel(x, y).ok())
                        .map_or(0, |color| color.a)
                };
                screen.draw_shape(area, (x, y), glyph.size(), mask_value(flag), |x, y| {
                    coverage(alpha(&glyph.body, x, y), alpha(&glyph.edge, x, y)) >= MIN_COVERAGE
                });
                Ok(())
            })?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 本体と縁の濃さを重ねる() {
        for (body, edge, expected) in [
            (0, 0, 0),
            (255, 0, 255),
            (0, 255, 255),
            (127, 0, 127),
            (0, 128, 128),
            // 1 - 0.6 × 0.6 = 0.64
            (102, 102, 164),
            // 1 - 0.8 × 0.6 = 0.52
            (51, 102, 133),
        ] {
            assert_eq!(coverage(body, edge), expected, "{body} {edge}");
        }
    }
}
