//! 描く範囲の右端で折り返す、文字列と矩形の描画。

use std::ops::Range;

use dxrust_core::{ColorU8, Rect};

use super::{
    letter::is_boundary,
    wrap::{ObtainsStringClip, Placed, Wrap, WrapEnd},
};
use crate::{CoreError, Dx, Error, Font, ShapeStyle, StringColor};

/// 文字列の中の、強調して描く範囲です。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringSelect {
    /// 範囲。文字列の中のバイト位置です。
    pub range: Range<usize>,
    /// 文字の色。
    pub color: StringColor,
    /// 背景の色。
    pub back_color: ColorU8,
}

/// [`Dx::draw_obtains_string`]などの設定です。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObtainsStringOptions {
    /// 行の間隔。1以上にしてください。
    pub add_y: i32,
    /// 右端で折り返す方法。
    pub clip: ObtainsStringClip,
    /// 強調して描く範囲。
    pub select: Option<StringSelect>,
}

impl ObtainsStringOptions {
    /// 行の間隔が`add_y`で、[`ObtainsStringClip::None`]で折り返し、強調する範囲のない設定を作ります。
    pub const fn new(add_y: i32) -> Self {
        Self {
            add_y,
            clip: ObtainsStringClip::None,
            select: None,
        }
    }
}

/// 折り返した文字列の、終わりの位置です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObtainsStringPosition {
    /// 最後の文字の次の文字を描くX座標。
    pub x: i32,
    /// 最後の行のY座標。
    pub y: i32,
    /// 行の数。右端より右から描き始めたときは、飛ばした行も数えます。
    pub line_count: usize,
}

impl From<WrapEnd> for ObtainsStringPosition {
    fn from(end: WrapEnd) -> Self {
        Self {
            x: saturate(end.x),
            y: saturate(end.y),
            line_count: end.line_count,
        }
    }
}

/// `i32`に収まらない値は、上限か下限にする。
pub(super) fn saturate(value: i64) -> i32 {
    value.clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

/// 文字の大きさと、1文字ずつ描く方法。
pub(super) struct Letters<'a> {
    dx: &'a Dx,
    font: Font,
    /// `None`なら、等倍で描く。
    ex_rate: Option<(f64, f64)>,
    /// 倍率を掛けた、文字の大きさ。
    pub(super) size_x: i64,
    pub(super) size_y: i64,
}

impl<'a> Letters<'a> {
    pub(super) fn new(dx: &'a Dx, font: Font, ex_rate: Option<(f64, f64)>) -> Result<Self, Error> {
        let size = f64::from(font.size(dx.enter())?);
        let (x, y) = ex_rate.unwrap_or((1.0, 1.0));
        // 原典と同じく、小数部を切り捨てる。
        let (size_x, size_y) = ((size * x) as i64, (size * y) as i64);
        // 上限は、位置の計算であふれないようにするため。
        let sizes = 1..=i64::from(i32::MAX);
        if !(x.is_finite() && y.is_finite() && sizes.contains(&size_x) && sizes.contains(&size_y)) {
            let reason = "文字の幅と高さが、1以上でi32に収まる、有限の値にしてください";
            return Err(CoreError::invalid_argument("ex_rate", reason).into());
        }
        Ok(Self {
            dx,
            font,
            ex_rate,
            size_x,
            size_y,
        })
    }

    /// 行の間隔。
    pub(super) fn line_height(&self) -> i64 {
        line_height(self.size_y)
    }

    /// 改行のない`text`の幅。
    pub(super) fn width(&self, text: &str) -> Result<i64, Error> {
        let width = self.font.line_width(self.dx.enter(), text)?;
        Ok(match self.ex_rate {
            // 長い文字列でも、位置の計算であふれないようにする。
            Some((x, _)) => saturate((width as f64 * x) as i64).into(),
            None => width,
        })
    }

    pub(super) fn draw(
        &self,
        (x, y): (i64, i64),
        text: &str,
        color: StringColor,
    ) -> Result<(), Error> {
        // `i32`で表せない位置は、画面の外にある。
        let (Ok(x), Ok(y)) = (x.try_into(), y.try_into()) else {
            return Ok(());
        };
        match self.ex_rate {
            Some(ex_rate) => self
                .dx
                .draw_extend_string_to_handle(x, y, ex_rate, text, color, &self.font),
            None => self.dx.draw_string_to_handle(x, y, text, color, &self.font),
        }
    }

    /// 折り返しながら`text`を描く。
    pub(super) fn draw_wrapped(
        &self,
        wrap: &Wrap,
        text: &str,
        color: StringColor,
        select: Option<&StringSelect>,
    ) -> Result<WrapEnd, Error> {
        wrap.arrange(
            text,
            |letter| self.width(letter),
            |Placed {
                 index,
                 letter,
                 x,
                 y,
                 width,
             }| {
                let select = select.filter(|select| select.range.contains(&index));
                if let Some(select) = select {
                    let rect = [x, y, x + width, y + self.size_y];
                    self.dx.fill_box(rect, select.back_color)?;
                }
                self.draw((x, y), letter, select.map_or(color, |select| select.color))
            },
        )
    }

    pub(super) fn measure_wrapped(&self, wrap: &Wrap, text: &str) -> Result<WrapEnd, Error> {
        wrap.arrange(text, |letter| self.width(letter), |_| Ok(()))
    }
}

/// 高さ`size_y`の文字の、行の間隔。
fn line_height(size_y: i64) -> i64 {
    size_y + size_y / 10 * 3
}

fn check_add_y(add_y: i32) -> Result<i64, CoreError> {
    if add_y < 1 {
        return Err(CoreError::invalid_argument("add_y", "1以上にしてください"));
    }
    Ok(add_y.into())
}

/// 描く範囲で右端を折り返す描画の関数です。
///
/// 描く範囲([`Dx::set_draw_area`])の右端に届くと、次の行に進みます。描く座標が、描く範囲の左か上にあれば、範囲の端から描きます。
/// 右にあれば、次の行の、はみ出した分だけ左端から離れた位置から描きます。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{ObtainsStringClip, ObtainsStringOptions, Rect, get_color};
///
/// // 幅200画素の範囲に、単語ごとに折り返して描く。
/// dx.set_draw_area(Rect::new(20, 20, 220, 400));
/// let options = ObtainsStringOptions {
///     clip: ObtainsStringClip::Word,
///     ..ObtainsStringOptions::new(24)
/// };
/// let text = "The quick brown fox jumps over the lazy dog.";
/// let end = dx.draw_obtains_string(20, 20, text, get_color(255, 255, 255), None, &options)?;
/// println!("{}行", end.line_count);
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// 矩形を塗りつぶす。`i32`に収まらない部分は、画面の外なので描かない。
    pub(super) fn fill_box(&self, rect: [i64; 4], color: ColorU8) -> Result<(), Error> {
        let [left, top, right, bottom] = rect.map(saturate);
        self.draw_box(Rect::new(left, top, right, bottom), color, ShapeStyle::Fill)
    }

    fn wrap_letters(
        &self,
        x: i32,
        y: i32,
        text: &str,
        font: Option<&Font>,
        options: &ObtainsStringOptions,
    ) -> Result<(Letters<'_>, Option<Wrap>), Error> {
        self.enter();
        let add_y = check_add_y(options.add_y)?;
        if let Some(StringSelect { range, .. }) = &options.select
            && !(range.start <= range.end
                && is_boundary(text, range.start)
                && is_boundary(text, range.end))
        {
            let reason = "範囲の両端を、文字の境目にしてください";
            return Err(CoreError::invalid_argument("select", reason).into());
        }
        let font = match font {
            Some(font) => font.clone(),
            None => self.default_font_handle()?,
        };
        let letters = Letters::new(self, font, None)?;
        let wrap = Wrap::new((x, y), add_y, self.draw_area(), options.clip);
        Ok((letters, wrap))
    }

    /// 描く範囲の右端で折り返しながら、文字列を描きます。`DrawObtainsString`、`DrawObtainsString_CharClip`、
    /// `DrawObtainsString_WordClip`に当たります。文字列の終わりの位置を返します。
    ///
    /// `font`が`None`なら、既定のフォントで描きます。改行(`\n`)で、描き始めたX座標の次の行に進みます。
    /// 文字の組ごとの間隔の調整はしません。
    ///
    /// 描く範囲が空なら、何も描かず、渡した座標と1行を返します。
    ///
    /// # Errors
    ///
    /// - [`ObtainsStringOptions::add_y`]が1未満のとき: [`CoreError::InvalidArgument`]
    /// - 強調する範囲の両端が、`text`の文字の境目にないとき: [`CoreError::InvalidArgument`]
    /// - 描けないとき: [`Dx::draw_string_to_handle`]と[`Dx::draw_box`]と同じエラー。それより前の文字は描いてあります。
    #[doc(alias = "DrawObtainsString")]
    #[doc(alias = "DrawObtainsNString")]
    #[doc(alias = "DrawObtainsString_CharClip")]
    #[doc(alias = "DrawObtainsNString_CharClip")]
    #[doc(alias = "DrawObtainsString_WordClip")]
    #[doc(alias = "DrawObtainsNString_WordClip")]
    pub fn draw_obtains_string(
        &self,
        x: i32,
        y: i32,
        text: &str,
        color: impl Into<StringColor>,
        font: Option<&Font>,
        options: &ObtainsStringOptions,
    ) -> Result<ObtainsStringPosition, Error> {
        let color = color.into();
        let (letters, wrap) = self.wrap_letters(x, y, text, font, options)?;
        let Some(wrap) = wrap else {
            return Ok(ObtainsStringPosition {
                x,
                y,
                line_count: 1,
            });
        };
        let end = letters.draw_wrapped(&wrap, text, color, options.select.as_ref())?;
        Ok(end.into())
    }

    /// [`Dx::draw_obtains_string`]で描いたときの、文字列の終わりの位置を返します。`GetObtainsStringCharPosition`、
    /// `GetObtainsStringCharPosition_CharClip`、`GetObtainsStringCharPosition_WordClip`に当たります。
    ///
    /// 文字列の途中の位置は、そこまでの文字列を渡すと得られます。ただし、[`ObtainsStringClip::Word`]で単語の途中までを渡すと、
    /// 単語が短くなるので、折り返す位置が変わることがあります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_obtains_string`]と同じです。
    #[doc(alias = "GetObtainsStringCharPosition")]
    #[doc(alias = "GetObtainsStringCharPosition_CharClip")]
    #[doc(alias = "GetObtainsStringCharPosition_WordClip")]
    pub fn obtains_string_char_position(
        &self,
        x: i32,
        y: i32,
        text: &str,
        font: Option<&Font>,
        options: &ObtainsStringOptions,
    ) -> Result<ObtainsStringPosition, Error> {
        let (letters, wrap) = self.wrap_letters(x, y, text, font, options)?;
        let Some(wrap) = wrap else {
            return Ok(ObtainsStringPosition {
                x,
                y,
                line_count: 1,
            });
        };
        Ok(letters.measure_wrapped(&wrap, text)?.into())
    }

    /// 描く範囲の右端で折り返しながら、矩形を描きます。`DrawObtainsBox`に当たります。
    ///
    /// 右端からはみ出した部分を、`add_y`だけ下の、範囲の左端に描きます。`fill`が`false`なら、行ごとに、
    /// 描く範囲からはみ出す部分も含めた矩形の枠を描きます。
    ///
    /// # Errors
    ///
    /// - `add_y`が1未満のとき: [`CoreError::InvalidArgument`]
    /// - 描けないとき: [`Dx::draw_box`]と同じエラー
    pub fn draw_obtains_box(
        &self,
        rect: Rect,
        add_y: i32,
        color: ColorU8,
        fill: bool,
    ) -> Result<(), Error> {
        self.enter();
        let add_y = check_add_y(add_y)?;
        let rect = rect.adjust();
        let area = self.draw_area();
        let Some(wrap) = Wrap::new((rect.left, rect.top), add_y, area, ObtainsStringClip::None)
        else {
            return Ok(());
        };
        let style = if fill {
            ShapeStyle::Fill
        } else {
            ShapeStyle::Line(1)
        };
        let (width, height) = (i64::from(rect.width()), i64::from(rect.height()));
        for (x, y) in wrap.arrange_box(width) {
            // これより下の行は、描く範囲の外にある。
            if y >= area.bottom.into() {
                break;
            }
            let [left, top, right, bottom] = [x, y, x + width, y + height].map(saturate);
            self.draw_box(Rect::new(left, top, right, bottom), color, style)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 表せない位置を範囲に収める() {
        assert_eq!(saturate(-3), -3);
        assert_eq!(saturate(i64::MAX), i32::MAX);
        assert_eq!(saturate(i64::MIN), i32::MIN);
    }

    #[test]
    fn 行の間隔を確かめる() {
        assert_eq!(check_add_y(1), Ok(1));
        assert!(check_add_y(0).is_err());
        assert!(check_add_y(-5).is_err());
        for (size, expected) in [(9, 9), (16, 19), (20, 26), (24, 30), (30, 39)] {
            assert_eq!(line_height(size), expected);
        }
    }
}
