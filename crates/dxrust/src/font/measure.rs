//! 文字列の計測。描く関数と同じ`FontResource::arrange`で、文字を並べる。

use std::fmt;

use super::{ArrangeOptions, Font, draw::to_text};
use crate::{CoreError, Dx, Error, app::Inner};

/// 文字列を描いたときの大きさです。[`Dx::draw_string_size`]などが返します。
///
/// `i32`に収まらない大きさは、`i32`の最大値にします。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct DrawStringSize {
    /// 幅。
    pub size_x: i32,
    /// 高さ。
    pub size_y: i32,
    /// 行の数。空の文字列では0です。
    pub line_count: usize,
}

/// 文字列の中の1文字の、位置と大きさです。[`Dx::draw_string_char_info`]などが返します。
///
/// 位置は、文字列を描く座標からの距離です。等倍か拡大の、文字列を描くのと同じ種類の関数で、その位置に`ch`(と`variation`)だけを描くと、
/// 文字列の中と同じ場所になります。大きさは、字形の画像ではなく、次の文字と次の行までの間隔です。
/// 倍率が極端に大きく、`f32`に収まらない値は、無限大になります。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "DRAWCHARINFO")]
pub struct DrawCharInfo {
    /// 文字。改行(`\n`)も含みます。
    pub ch: char,
    /// 異体字の番号を表す文字(U+E0100からU+E01EF)。`ch`の次になければ`None`です。
    pub variation: Option<char>,
    /// 文字列の中での、`ch`の始まりのバイト位置。
    pub byte_index: usize,
    /// X座標。縦書きの2行目からは、行間と倍率が正なら、行が左に進むので、負の値になります。
    pub draw_x: f32,
    /// Y座標。
    pub draw_y: f32,
    /// 幅。横書きでは、字間を含み、文字の組ごとの調整を含まない、次の文字までの間隔です。改行では0です。縦書きでは、行の間隔です。
    pub size_x: f32,
    /// 高さ。横書きでは、行の間隔です。縦書きでは、横書きの`size_x`と同じ値です。
    pub size_y: f32,
}

/// 大きさは、倍率を掛けてから、小数部を切り捨てる。`i32`に収まらなければ、上限にする。
fn scaled(length: i64, ex_rate: f64) -> i32 {
    (length as f64 * ex_rate.abs()) as i32
}

fn check_ex_rate(ex_rate: &[f64]) -> Result<(), CoreError> {
    if ex_rate.iter().all(|rate| rate.is_finite()) {
        Ok(())
    } else {
        Err(CoreError::invalid_argument(
            "ex_rate",
            "有限の値にしてください",
        ))
    }
}

/// 描く関数と同じ並べ方。
fn arrange_options(inner: &Inner) -> ArrangeOptions {
    ArrangeOptions {
        ignore_lf: inner.font.ignore_lf(),
        uses_images: true,
    }
}

impl Dx {
    fn measure_width(
        &self,
        ex_rate: f64,
        text: impl fmt::Display,
        font: &Font,
    ) -> Result<i32, Error> {
        self.enter();
        // 文字列への変換は、利用者の処理を呼ぶ。その中で変えた設定も、計測に使う。
        let text = to_text(text)?;
        check_ex_rate(&[ex_rate])?;
        let inner = self.enter();
        let end = font
            .get(inner)?
            .arrange(&text, arrange_options(inner), |_| Ok(()))?;
        Ok(scaled(end.length, ex_rate))
    }

    fn measure_size(
        &self,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        font: &Font,
        vertical: bool,
    ) -> Result<DrawStringSize, Error> {
        self.enter();
        let text = to_text(text)?;
        check_ex_rate(&<[f64; 2]>::from(ex_rate))?;
        let inner = self.enter();
        let resource = font.get(inner)?;
        if text.is_empty() {
            return Ok(DrawStringSize::default());
        }
        let mut line_count = 1;
        let end = resource.arrange(&text, arrange_options(inner), |arranged| {
            line_count += usize::from(arranged.found.is_none());
            Ok(())
        })?;
        // 最後の行には、行間によらず、1行分の高さがある。行間が負なら、行は逆の向きに進む。
        let lines = end.line.abs() + end.line_height;
        let (x, y) = if vertical {
            (lines, end.length)
        } else {
            (end.length, lines)
        };
        Ok(DrawStringSize {
            size_x: scaled(x, ex_rate.0),
            size_y: scaled(y, ex_rate.1),
            line_count,
        })
    }

    fn measure_chars(
        &self,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        font: &Font,
        vertical: bool,
    ) -> Result<Vec<DrawCharInfo>, Error> {
        self.enter();
        let text = to_text(text)?;
        check_ex_rate(&<[f64; 2]>::from(ex_rate))?;
        let inner = self.enter();
        let resource = font.get(inner)?;
        let line_space = i64::from(resource.line_space());
        let mut infos = Vec::new();
        resource.arrange(&text, arrange_options(inner), |arranged| {
            let width = arranged.found.map_or(0, |found| found.width(resource));
            let (position, size) = if vertical {
                ((-arranged.line, arranged.position), (line_space, width))
            } else {
                ((arranged.position, arranged.line), (width, line_space))
            };
            let x = |value: i64| (value as f64 * ex_rate.0) as f32;
            let y = |value: i64| (value as f64 * ex_rate.1) as f32;
            infos.push(DrawCharInfo {
                ch: arranged.ch,
                variation: arranged.variation,
                byte_index: arranged.index,
                draw_x: x(position.0),
                draw_y: y(position.1),
                size_x: x(size.0),
                size_y: y(size.1),
            });
            Ok(())
        })?;
        Ok(infos)
    }
}

/// 文字列を描かずに、大きさや位置を調べる関数です。
///
/// 名前に`to_handle`の付かない関数は、既定のフォント([`Dx::default_font_handle`])を使います。
///
/// `text`には、[`Dx::draw_string`]と同じく、`&str`のほかに、`format_args!`の値など、[`Display`](fmt::Display)を実装した値を渡せます。
/// 改行の扱いは、[`Dx::set_font_ignore_lf_flag`]の設定に従います。
///
/// 大きさは、文字の並ぶ間隔から求めます。字形が、その範囲からはみ出すフォントもあります。
impl Dx {
    /// 文字列を描いたときの、文字の並ぶ向きの長さを返します。`GetDrawStringWidth`に当たります。
    ///
    /// 最も長い行の長さです。最後の文字の後の字間も含みます。負の字間で位置が戻るときは、最も進んだ位置までの長さです。
    /// 縦書きでは高さになり、値は同じです。`i32`に収まらなければ、`i32`の最大値を返します。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::get_color;
    ///
    /// // 幅640の画面の中央に描く。
    /// let text = "こんにちは";
    /// let x = (640 - dx.draw_string_width(text)?) / 2;
    /// dx.draw_string(x, 100, text, get_color(255, 255, 255))?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_width_to_handle`]と同じです。
    #[doc(alias = "GetDrawStringWidth")]
    #[doc(alias = "GetDrawNStringWidth")]
    #[doc(alias = "GetDrawFormatStringWidth")]
    pub fn draw_string_width(&self, text: impl fmt::Display) -> Result<i32, Error> {
        let font = self.default_font_handle()?;
        self.draw_string_width_to_handle(text, &font)
    }

    /// `font`を使って、[`Dx::draw_string_width`]と同じことをします。`GetDrawStringWidthToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// - `text`の[`Display`](fmt::Display)が失敗を返したとき: [`CoreError::InvalidArgument`]
    /// - 字形を得られないとき: [`FontError::Glyph`](crate::FontError::Glyph)。フォントデータファイルに字形がないときは[`FontError::GlyphNotFound`](crate::FontError::GlyphNotFound)
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったフォントのとき: [`Error::HandleOwnerMismatch`]
    #[doc(alias = "GetDrawStringWidthToHandle")]
    #[doc(alias = "GetDrawNStringWidthToHandle")]
    #[doc(alias = "GetDrawFormatStringWidthToHandle")]
    pub fn draw_string_width_to_handle(
        &self,
        text: impl fmt::Display,
        font: &Font,
    ) -> Result<i32, Error> {
        self.measure_width(1.0, text, font)
    }

    /// 拡大した文字列を描いたときの、文字の並ぶ向きの長さを返します。`GetDrawExtendStringWidth`に当たります。
    ///
    /// `ex_rate`は、文字の並ぶ向きの倍率です。横書きでは横、縦書きでは縦の倍率を渡します。
    /// 結果の小数部は切り捨てます。負の倍率では、同じ大きさの正の倍率と同じ値を返します。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_extend_string_width_to_handle`]と同じです。
    #[doc(alias = "GetDrawExtendStringWidth")]
    #[doc(alias = "GetDrawExtendNStringWidth")]
    #[doc(alias = "GetDrawExtendFormatStringWidth")]
    pub fn draw_extend_string_width(
        &self,
        ex_rate: f64,
        text: impl fmt::Display,
    ) -> Result<i32, Error> {
        let font = self.default_font_handle()?;
        self.draw_extend_string_width_to_handle(ex_rate, text, &font)
    }

    /// `font`を使って、[`Dx::draw_extend_string_width`]と同じことをします。`GetDrawExtendStringWidthToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// - `ex_rate`が有限でないとき: [`CoreError::InvalidArgument`]
    /// - ほかは、[`Dx::draw_string_width_to_handle`]と同じです。
    #[doc(alias = "GetDrawExtendStringWidthToHandle")]
    #[doc(alias = "GetDrawExtendNStringWidthToHandle")]
    #[doc(alias = "GetDrawExtendFormatStringWidthToHandle")]
    pub fn draw_extend_string_width_to_handle(
        &self,
        ex_rate: f64,
        text: impl fmt::Display,
        font: &Font,
    ) -> Result<i32, Error> {
        self.measure_width(ex_rate, text, font)
    }

    /// 文字列を描いたときの、幅、高さ、行の数を返します。`GetDrawStringSize`に当たります。
    ///
    /// 文字の並ぶ向きの大きさは、[`Dx::draw_string_width`]の値です。行の並ぶ向きの大きさは、最初の行から最後の行までの間隔に、
    /// 1行分の高さを加えた値です。1行分の高さは、行間を設定していないときの行間と同じで、行間の設定では変わりません。
    /// 負の行間では、2行目からは逆の向きに進むので、その間隔の絶対値を使います。
    /// 末尾の改行の後も、1行と数えます。
    ///
    /// `vertical`が`true`なら、縦書き([`Dx::draw_v_string`])の大きさを返します。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_width`]と同じです。
    #[doc(alias = "GetDrawStringSize")]
    #[doc(alias = "GetDrawNStringSize")]
    #[doc(alias = "GetDrawFormatStringSize")]
    pub fn draw_string_size(
        &self,
        text: impl fmt::Display,
        vertical: bool,
    ) -> Result<DrawStringSize, Error> {
        let font = self.default_font_handle()?;
        self.draw_string_size_to_handle(text, &font, vertical)
    }

    /// `font`を使って、[`Dx::draw_string_size`]と同じことをします。`GetDrawStringSizeToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_width_to_handle`]と同じです。
    #[doc(alias = "GetDrawStringSizeToHandle")]
    #[doc(alias = "GetDrawNStringSizeToHandle")]
    #[doc(alias = "GetDrawFormatStringSizeToHandle")]
    pub fn draw_string_size_to_handle(
        &self,
        text: impl fmt::Display,
        font: &Font,
        vertical: bool,
    ) -> Result<DrawStringSize, Error> {
        self.measure_size((1.0, 1.0), text, font, vertical)
    }

    /// 横と縦に`ex_rate`倍に拡大した文字列を描いたときの、幅、高さ、行の数を返します。`GetDrawExtendStringSize`に当たります。
    ///
    /// 倍率を掛けた後の幅と高さの、小数部は切り捨てます。負の倍率では、同じ大きさの正の倍率と同じ値を返します。
    /// ほかは、[`Dx::draw_string_size`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_extend_string_width`]と同じです。
    #[doc(alias = "GetDrawExtendStringSize")]
    #[doc(alias = "GetDrawExtendNStringSize")]
    #[doc(alias = "GetDrawExtendFormatStringSize")]
    pub fn draw_extend_string_size(
        &self,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        vertical: bool,
    ) -> Result<DrawStringSize, Error> {
        let font = self.default_font_handle()?;
        self.draw_extend_string_size_to_handle(ex_rate, text, &font, vertical)
    }

    /// `font`を使って、[`Dx::draw_extend_string_size`]と同じことをします。`GetDrawExtendStringSizeToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_extend_string_width_to_handle`]と同じです。
    #[doc(alias = "GetDrawExtendStringSizeToHandle")]
    #[doc(alias = "GetDrawExtendNStringSizeToHandle")]
    #[doc(alias = "GetDrawExtendFormatStringSizeToHandle")]
    pub fn draw_extend_string_size_to_handle(
        &self,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        font: &Font,
        vertical: bool,
    ) -> Result<DrawStringSize, Error> {
        self.measure_size(ex_rate, text, font, vertical)
    }

    /// 文字列の1文字ごとの、位置と大きさを返します。`GetDrawStringCharInfo`に当たります。
    ///
    /// 異体字の番号を表す文字は、前の文字と合わせて1文字にします。改行も1文字にしますが、改行を無視する設定では含みません。
    ///
    /// `vertical`が`true`なら、縦書き([`Dx::draw_v_string`])の位置と大きさを返します。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::get_color;
    ///
    /// // 1文字ずつ、色を変えて描く。
    /// let (white, red) = (get_color(255, 255, 255), get_color(255, 0, 0));
    /// for (i, info) in dx.draw_string_char_info("こんにちは", false)?.iter().enumerate() {
    ///     let color = if i % 2 == 0 { white } else { red };
    ///     dx.draw_string_f(100.0 + info.draw_x, 50.0 + info.draw_y, info.ch, color)?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_width`]と同じです。
    #[doc(alias = "GetDrawStringCharInfo")]
    #[doc(alias = "GetDrawNStringCharInfo")]
    #[doc(alias = "GetDrawFormatStringCharInfo")]
    pub fn draw_string_char_info(
        &self,
        text: impl fmt::Display,
        vertical: bool,
    ) -> Result<Vec<DrawCharInfo>, Error> {
        let font = self.default_font_handle()?;
        self.draw_string_char_info_to_handle(text, &font, vertical)
    }

    /// `font`を使って、[`Dx::draw_string_char_info`]と同じことをします。`GetDrawStringCharInfoToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_width_to_handle`]と同じです。
    #[doc(alias = "GetDrawStringCharInfoToHandle")]
    #[doc(alias = "GetDrawNStringCharInfoToHandle")]
    #[doc(alias = "GetDrawFormatStringCharInfoToHandle")]
    pub fn draw_string_char_info_to_handle(
        &self,
        text: impl fmt::Display,
        font: &Font,
        vertical: bool,
    ) -> Result<Vec<DrawCharInfo>, Error> {
        self.measure_chars((1.0, 1.0), text, font, vertical)
    }

    /// 横と縦に`ex_rate`倍に拡大した文字列の、1文字ごとの位置と大きさを返します。`GetDrawExtendStringCharInfo`に当たります。
    ///
    /// 負の倍率では、位置と大きさの符号が反対になります。ほかは、[`Dx::draw_string_char_info`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_extend_string_width`]と同じです。
    #[doc(alias = "GetDrawExtendStringCharInfo")]
    #[doc(alias = "GetDrawExtendNStringCharInfo")]
    #[doc(alias = "GetDrawExtendFormatStringCharInfo")]
    pub fn draw_extend_string_char_info(
        &self,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        vertical: bool,
    ) -> Result<Vec<DrawCharInfo>, Error> {
        let font = self.default_font_handle()?;
        self.draw_extend_string_char_info_to_handle(ex_rate, text, &font, vertical)
    }

    /// `font`を使って、[`Dx::draw_extend_string_char_info`]と同じことをします。`GetDrawExtendStringCharInfoToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_extend_string_width_to_handle`]と同じです。
    #[doc(alias = "GetDrawExtendStringCharInfoToHandle")]
    #[doc(alias = "GetDrawExtendNStringCharInfoToHandle")]
    #[doc(alias = "GetDrawExtendFormatStringCharInfoToHandle")]
    pub fn draw_extend_string_char_info_to_handle(
        &self,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        font: &Font,
        vertical: bool,
    ) -> Result<Vec<DrawCharInfo>, Error> {
        self.measure_chars(ex_rate, text, font, vertical)
    }

    /// `first`の次に`second`を並べるときの、間隔の調整(カーニング)を返します。`GetDrawStringKerningPairInfo`に当たります。
    ///
    /// 負の値なら、間隔を狭めます。調整がなければ0です。拡大していないときの値です。
    ///
    /// # Errors
    ///
    /// 既定のフォントを作れないとき、[`Dx::create_font_to_handle`]と同じエラーを返します。
    #[doc(alias = "GetDrawStringKerningPairInfo")]
    #[doc(alias = "GetDrawStringKerningPairInfoWithStrLen")]
    pub fn draw_string_kerning_pair_info(&self, first: char, second: char) -> Result<i32, Error> {
        let font = self.default_font_handle()?;
        self.draw_string_kerning_pair_info_to_handle(first, second, &font)
    }

    /// `font`を使って、[`Dx::draw_string_kerning_pair_info`]と同じことをします。`GetDrawStringKerningPairInfoToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// - フォントデータファイルと代替フォントに、`first`の字形がないとき: [`FontError::GlyphNotFound`](crate::FontError::GlyphNotFound)
    /// - 字形の有無を調べられないとき: [`FontError::Os`](crate::FontError::Os)
    /// - ほかは、[`Dx::font_state_to_handle`]と同じです。
    #[doc(alias = "GetDrawStringKerningPairInfoToHandle")]
    #[doc(alias = "GetDrawStringKerningPairInfoToHandleWithStrLen")]
    pub fn draw_string_kerning_pair_info_to_handle(
        &self,
        first: char,
        second: char,
        font: &Font,
    ) -> Result<i32, Error> {
        let resource = font.get(self.enter())?;
        let found = resource.find(first, None, true)?;
        Ok(found.kerning(resource, first, second))
    }
}
