//! 基本イメージへの文字列の転送。

use dxrust_core::{
    BaseImage,
    ChannelType,
    ColorData,
    ColorF,
    ColorMatchBltOptions,
    ColorU8,
    ImageDataMut,
    Rect,
};

use super::{ArrangeOptions, CharShape, Font, StringColor, clamp, draw::to_text};
use crate::{CoreError, Dx, Error, app::Inner};

/// 基本イメージに描く関数での並べ方。画像は、基本イメージに描けない。
fn arrange_options(inner: &Inner) -> ArrangeOptions {
    ArrangeOptions {
        ignore_lf: inner.font.ignore_lf(),
        uses_images: false,
    }
}

/// `glyph`のアルファを濃さとして、`color`を`dest`に混ぜる。`(x, y)`は`glyph`の左上の位置。
///
/// `clip`は、`dest`の内側になければならない。
fn blend_glyph<D: ImageDataMut>(
    glyph: &BaseImage,
    dest: &mut BaseImage<D>,
    (x, y): (i64, i64),
    clip: Rect,
    color: ColorU8,
) -> Result<(), CoreError> {
    let range = |start: i64, size: u32, clip_start: i32, clip_end: i32| {
        start.max(clip_start.into())..(start + i64::from(size)).min(clip_end.into())
    };
    let [red, green, blue, opacity] =
        [color.r, color.g, color.b, color.a].map(|value| f32::from(value) / 255.0);
    // `set_pixel_f`は端数を切り捨てるので、1段階の半分を足して、最も近い値にする。
    let half = match dest.color_data() {
        ColorData::Channels(format) => match format.channel_type() {
            ChannelType::U8 => 0.5 / 255.0,
            ChannelType::U16 => 0.5 / 65535.0,
            ChannelType::F16 | ChannelType::F32 => 0.0,
        },
        _ => 0.5 / 255.0,
    };
    for dest_y in range(y, glyph.height(), clip.top, clip.bottom) {
        for dest_x in range(x, glyph.width(), clip.left, clip.right) {
            // どの差も、イメージの大きさに収まる。
            let coverage = glyph.get_pixel((dest_x - x) as i32, (dest_y - y) as i32)?.a;
            let alpha = f32::from(coverage) / 255.0 * opacity;
            if alpha <= 0.0 {
                continue;
            }
            let (dest_x, dest_y) = (dest_x as i32, dest_y as i32);
            let old = dest.get_pixel_f(dest_x, dest_y)?;
            // 描画先のアルファが小さいほど、元の色の影響を小さくする。
            let rest = old.a * (1.0 - alpha);
            let new_alpha = alpha + rest;
            let mix = |new: f32, old: f32| (new * alpha + old * rest) / new_alpha + half;
            dest.set_pixel_f(
                dest_x,
                dest_y,
                ColorF {
                    r: mix(red, old.r),
                    g: mix(green, old.g),
                    b: mix(blue, old.b),
                    a: new_alpha + half,
                },
            )?;
        }
    }
    Ok(())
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
    #[doc(alias = "BltStringSoftImage")]
    #[doc(alias = "BltStringSoftImageWithStrLen")]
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
    /// - 字形を得られないとき: [`FontError::Glyph`](crate::FontError::Glyph)。フォントデータファイルに字形がないときは[`FontError::GlyphNotFound`](crate::FontError::GlyphNotFound)
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったフォントのとき: [`Error::HandleOwnerMismatch`]
    #[doc(alias = "FontBaseImageBltToHandleWithStrLen")]
    #[doc(alias = "BltStringSoftImageToHandle")]
    #[doc(alias = "BltStringSoftImageToHandleWithStrLen")]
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
        resource.layout(text, vertical, arrange_options(inner), |placed| {
            let CharShape::Glyph(glyph) = placed.shape else {
                return Ok(());
            };
            // イメージの大きさは`i32`に収まるため、端に寄せても、はみ出すことは変わらない。
            let x = clamp(i64::from(x) + placed.x);
            let y = clamp(i64::from(y) + placed.y);
            if let Some(body) = &glyph.body {
                body.color_match_blt(body.rect(), dest, x, y, &options)?;
            }
            if let (Some(edge), Some(dest)) = (&glyph.edge, &mut dest_edge) {
                edge.color_match_blt(edge.rect(), dest, x, y, &options)?;
            }
            Ok(())
        })?;
        Ok(())
    }

    /// 基本イメージに、色を付けた文字列を混ぜて描きます。`FontCacheStringDrawToHandle`に当たります。
    ///
    /// 位置と並べ方は、[`Dx::font_base_image_blt_to_handle`]と同じです。`text`には、`format_args!`の値も渡せます。
    ///
    /// 字形の濃さと`color`のアルファを不透明度として、描画先の色と混ぜます。描画先にアルファがあれば、
    /// 描いた部分が不透明に近付きます。縁のあるフォントでは、文字ごとに、縁、本体の順に描きます。
    /// どちらを描くかは、[`Dx::set_font_only_draw_type`]によらず、いつも両方です。パレットを持つ形式では、最も近い色の番号を書きます。
    ///
    /// `clip`があれば、その内側だけに描きます。
    ///
    /// 描いた文字列の幅と高さを返します。文字の並ぶ向きは、[`Dx::draw_string_width_to_handle`]と同じ長さです(上限は`u32`の最大値)。行の並ぶ向きは、
    /// 横書きでは`y`から最も下の画素まで、縦書きでは最後の行の左端から最も右の画素までの長さです。
    /// `clip`とイメージの大きさは、この値に影響しません。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{BaseImage, ColorData, get_color};
    ///
    /// let font = dx.default_font_handle()?;
    /// let mut image = BaseImage::new(200, 32, ColorData::ARGB8)?;
    /// let white = get_color(255, 255, 255);
    /// dx.font_cache_string_draw_to_handle(0, 0, "こんにちは", white, &mut image, None, &font, false)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 字形とメモリのエラーでは、それより前の文字は描画済みです。
    ///
    /// - `text`の[`Display`](std::fmt::Display)が失敗を返したとき: [`CoreError::InvalidArgument`]
    /// - 字形を得られないとき: [`FontError::Glyph`](crate::FontError::Glyph)。フォントデータファイルに字形がないときは[`FontError::GlyphNotFound`](crate::FontError::GlyphNotFound)
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったフォントのとき: [`Error::HandleOwnerMismatch`]
    #[doc(alias = "FontCacheStringDrawToHandleWithStrLen")]
    #[expect(clippy::too_many_arguments, reason = "DxLibの引数の並びに合わせるため")]
    pub fn font_cache_string_draw_to_handle<D: ImageDataMut>(
        &self,
        x: i32,
        y: i32,
        text: impl std::fmt::Display,
        color: impl Into<StringColor>,
        dest: &mut BaseImage<D>,
        clip: Option<Rect>,
        font: &Font,
        vertical: bool,
    ) -> Result<(u32, u32), Error> {
        self.enter();
        let text = to_text(text)?;
        let color = color.into();
        let inner = self.enter();
        let resource = font.get(inner)?;
        let whole = dest.rect();
        let clip = clip.map_or(whole, |clip| Rect {
            left: clip.left.max(whole.left),
            top: clip.top.max(whole.top),
            right: clip.right.min(whole.right),
            bottom: clip.bottom.min(whole.bottom),
        });
        // 行の並ぶ向きの、画像の端。横書きでは下端、縦書きでは右端になる。
        let mut edge_position = 0;
        let end = resource.layout(&text, vertical, arrange_options(inner), |placed| {
            let CharShape::Glyph(glyph) = placed.shape else {
                return Ok(());
            };
            let (width, height) = glyph.size();
            edge_position = edge_position.max(if vertical {
                placed.x + i64::from(width)
            } else {
                placed.y + i64::from(height)
            });
            let position = (i64::from(x) + placed.x, i64::from(y) + placed.y);
            if let Some(edge) = &glyph.edge {
                blend_glyph(edge, dest, position, clip, color.edge)?;
            }
            if let Some(body) = &glyph.body {
                blend_glyph(body, dest, position, clip, color.body)?;
            }
            Ok(())
        })?;
        // `u32`に収まらない大きさは、上限にする。
        let size = |value: i64| value.clamp(0, u32::MAX.into()) as u32;
        Ok(if vertical {
            (size(end.line.max(0) + edge_position), size(end.length))
        } else {
            (size(end.length), size(end.line.max(edge_position)))
        })
    }
}
