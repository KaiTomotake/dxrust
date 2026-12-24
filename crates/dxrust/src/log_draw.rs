//! 画面へのログ出力。原典の`printfDx`に当たる。
//!
//! 文字列は行ごとに覚えておき、`Dx::screen_flip`が、表示する直前に裏画面に描く。

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fmt,
};

use dxrust_core::{ColorU8, Rect};

use crate::{
    CoreError,
    Dx,
    Error,
    Font,
    FontOptions,
    StringColor,
    app::Inner,
    font::{is_variation, to_text},
    graphics::Graphics,
};

/// 文字の大きさの既定値。原典の`LOG_FONTSIZE`。
const FONT_SIZE: u32 = 16;

/// 文字の太さ。原典の`LOG_FONTTICK`。
const FONT_THICKNESS: u32 = 4;

/// 覚えておく行の数の上限。原典の`LOG_MAXHEIGHT`。
const MAX_LINE_NUM: usize = 80;

/// 1行の文字の数の上限。原典の`LOG_MAXLENGTH`から、終わりを表す文字を除いた数。
const MAX_CHAR_NUM: usize = 255;

/// タブの代わりに並べる空白の数。原典の`LOG_TABWIDTH`。
const TAB_WIDTH: usize = 4;

/// 行の中の、同じ色の部分。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    color: StringColor,
    text: String,
}

/// 1行の文字列。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Line {
    runs: Vec<Run>,
    char_num: usize,
    width: i64,
}

impl Line {
    /// 幅が`width`の`text`を加える。
    fn push(&mut self, text: &str, width: i64, color: StringColor) {
        match self.runs.last_mut() {
            Some(run) if run.color == color => run.text.push_str(text),
            _ => self.runs.push(Run {
                color,
                text: text.into(),
            }),
        }
        self.char_num += 1;
        self.width += width;
    }
}

/// 書かれた文字列。最後の要素が、次に書く行になる。空なら、まだ何も書かれていない。
#[derive(Debug, Default)]
struct Lines(VecDeque<Line>);

impl Lines {
    /// 次の行に進む。`max_line_num`行を超えたら、古い行から消す。
    fn new_line(&mut self, max_line_num: usize) {
        if self.0.is_empty() {
            self.0.push_back(Line::default());
        }
        self.0.push_back(Line::default());
        let extra = self.0.len().saturating_sub(max_line_num);
        self.0.drain(..extra);
    }

    /// `text`を加える。`max_width`に収まらなければ折り返す。`measure`は、1文字の幅を返す。
    fn add(
        &mut self,
        text: &str,
        color: StringColor,
        max_width: i64,
        max_line_num: usize,
        measure: impl Fn(&str) -> Result<i64, Error>,
    ) -> Result<(), Error> {
        for ch in chars(text) {
            match ch {
                "\n" => self.new_line(max_line_num),
                "\u{7}" | "\u{8}" | "\u{b}" | "\u{c}" | "\r" => {}
                "\t" => {
                    let width = measure(" ")?;
                    for _ in 0..TAB_WIDTH {
                        self.add_char(" ", width, color, max_width, max_line_num);
                    }
                }
                _ => self.add_char(ch, measure(ch)?, color, max_width, max_line_num),
            }
        }
        Ok(())
    }

    fn add_char(
        &mut self,
        ch: &str,
        width: i64,
        color: StringColor,
        max_width: i64,
        max_line_num: usize,
    ) {
        // 1文字も入らない幅でも、1行に1文字は並べる。
        if self.0.back().is_some_and(|line| {
            line.char_num > 0 && (line.char_num >= MAX_CHAR_NUM || line.width + width >= max_width)
        }) {
            self.new_line(max_line_num);
        }
        if self.0.is_empty() {
            self.0.push_back(Line::default());
        }
        if let Some(line) = self.0.back_mut() {
            line.push(ch, width, color);
        }
    }

    /// 最後から`max_line_num`行。
    fn visible(&self, max_line_num: usize) -> impl Iterator<Item = &Line> {
        self.0
            .iter()
            .skip(self.0.len().saturating_sub(max_line_num))
    }
}

/// `text`を1文字ずつに分ける。異体字の番号を表す文字は、前の文字と一緒にする。
fn chars(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let mut indices = rest.char_indices();
        let (_, first) = indices.next()?;
        let end = match indices.next() {
            None => rest.len(),
            Some((_, second)) if is_variation(second) && first != '\n' => {
                indices.next().map_or(rest.len(), |(index, _)| index)
            }
            Some((index, _)) => index,
        };
        let (ch, next) = rest.split_at(end);
        rest = next;
        Some(ch)
    })
}

/// 画面へのログ出力の状態。
pub(crate) struct LogDrawState {
    /// 画面に描くか。
    out_flag: Cell<bool>,
    color: Cell<StringColor>,
    font_size: Cell<u32>,
    /// `font_size`で作ったフォント。最初に使うときに作る。
    font: RefCell<Option<Font>>,
    /// 利用者が設定したフォント。
    user_font: RefCell<Option<Font>>,
    /// `None`なら、画面の全体に描く。
    area: Cell<Option<Rect>>,
    lines: RefCell<Lines>,
}

impl LogDrawState {
    pub(crate) fn new() -> Self {
        Self {
            out_flag: Cell::new(false),
            color: Cell::new(ColorU8::new(255, 255, 255, 255).into()),
            font_size: Cell::new(FONT_SIZE),
            font: RefCell::default(),
            user_font: RefCell::default(),
            area: Cell::new(None),
            lines: RefCell::default(),
        }
    }

    /// 持っているフォントを手放す。
    pub(crate) fn release(&self) {
        self.font.take();
        self.user_font.take();
    }
}

fn font_options(size: u32) -> FontOptions {
    FontOptions {
        size,
        thickness: FONT_THICKNESS,
        edge_size: 1,
        ..Default::default()
    }
}

/// 文字列を並べる方法。
struct LogLayout {
    font: Font,
    /// 行の間隔。
    line_height: u32,
    area: Rect,
    max_line_num: usize,
}

impl Inner {
    fn log_layout(&self) -> Result<LogLayout, Error> {
        let font = self.log_font()?;
        let line_height = font.size(self)?;
        let (width, height) = self.window.screen_size();
        let whole = Rect::new(0, 0, width as i32, height as i32);
        let area = self.log_draw.area.get().unwrap_or(whole);
        Ok(LogLayout {
            font,
            line_height,
            area,
            max_line_num: ((area.height() / line_height) as usize).clamp(1, MAX_LINE_NUM),
        })
    }

    fn log_font(&self) -> Result<Font, Error> {
        let state = &self.log_draw;
        if let Some(font) = &*state.user_font.borrow() {
            return Ok(font.clone());
        }
        if let Some(font) = &*state.font.borrow() {
            return Ok(font.clone());
        }
        let font = Font::new(self, &font_options(state.font_size.get()))?;
        state.font.replace(Some(font.clone()));
        Ok(font)
    }

    fn add_log_draw(&self, text: &str) -> Result<(), Error> {
        let state = &self.log_draw;
        state.out_flag.set(true);
        let layout = self.log_layout()?;
        // 幅を測る間は、借用を残さない。
        let mut lines = state.lines.take();
        let result = lines.add(
            text,
            state.color.get(),
            layout.area.width().into(),
            layout.max_line_num,
            |ch| layout.font.line_width(self, ch),
        );
        state.lines.replace(lines);
        result
    }

    /// 書かれた文字列を、裏画面に描く。
    pub(crate) fn draw_log(&self, graphics: &Graphics) -> Result<(), Error> {
        let state = &self.log_draw;
        if !state.out_flag.get() || state.lines.borrow().0.is_empty() {
            return Ok(());
        }
        let layout = self.log_layout()?;
        let lines: Vec<_> = state
            .lines
            .borrow()
            .visible(layout.max_line_num)
            .cloned()
            .collect();
        graphics.draw_on_main(|| {
            let mut y = i64::from(layout.area.top);
            for line in &lines {
                let mut x = i64::from(layout.area.left);
                for Run { color, text } in &line.runs {
                    self.draw_plain_string((x, y), text, *color, &layout.font)?;
                    x += layout.font.line_width(self, text)?;
                }
                y += i64::from(layout.line_height);
            }
            Ok(())
        })
    }
}

/// 画面に文字列を簡単に表示する関数です。動作を確かめるときなどに使います。
///
/// 書いた文字列は、消すまで残り、[`Dx::screen_flip`]を呼ぶたびに、裏画面の左上から描きます。
/// [`Dx::set_draw_blend_mode`]などの描画の設定は、結果に影響しません。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// let (x, y) = (3, 5);
/// dx.printf_dx(format_args!("x = {x}, "))?;
/// dx.puts_dx(format_args!("y = {y}"))?;
/// dx.screen_flip()?;
/// dx.cls_dx();
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// 画面に表示する文字列を、これまでの続きに書きます。`printfDx`に当たります。
    ///
    /// `text`には、`&str`か、`format_args!`の値などを渡します。文字列を描く設定([`Dx::set_log_draw_out_flag`])を
    /// `true`にします。
    ///
    /// 改行(`\n`)で次の行に進みます。描く範囲の右端に届くか、1行が255文字になったときも、次の行に進みます。
    /// 範囲に収まる行の数か、80行を超えると、古い行から消えます。タブは空白4つにし、ほかの制御文字(`\r`など)は無視します。
    ///
    /// 描く範囲とフォントは、呼び出したときの設定を使って、次の行に進むかを決めます。
    ///
    /// # Errors
    ///
    /// 字形のエラーでは、それより前の文字は書いてあります。
    ///
    /// - `text`の[`Display`](fmt::Display)が失敗を返したとき: [`CoreError::InvalidArgument`]
    /// - フォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - 字形を得られないとき: [`FontError::Glyph`](crate::FontError::Glyph)
    #[doc(alias = "printfDx")]
    pub fn printf_dx(&self, text: impl fmt::Display) -> Result<(), Error> {
        self.enter();
        let text = to_text(text)?;
        self.enter().add_log_draw(&text)
    }

    /// 文字列を[`Dx::printf_dx`]と同じように書き、次の行に進みます。`putsDx`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::printf_dx`]と同じです。
    #[doc(alias = "putsDx")]
    #[doc(alias = "putsDxWithStrLen")]
    pub fn puts_dx(&self, text: impl fmt::Display) -> Result<(), Error> {
        self.printf_dx(format_args!("{text}\n"))
    }

    /// 書いた文字列をすべて消し、[`Dx::set_log_draw_out_flag`]を`false`にします。`clsDx`に当たります。
    #[doc(alias = "clsDx")]
    pub fn cls_dx(&self) {
        let state = &self.enter().log_draw;
        state.lines.take();
        state.out_flag.set(false);
    }

    /// 後から書く文字列の色を設定します。`setPrintColorDx`に当たります。
    ///
    /// 既定値は、本体が白、縁が黒です。
    #[doc(alias = "setPrintColorDx")]
    pub fn set_print_color_dx(&self, color: impl Into<StringColor>) {
        self.enter().log_draw.color.set(color.into());
    }

    /// 書いた文字列を画面に描くかを設定します。`SetLogDrawOutFlag`に当たります。
    ///
    /// 既定値は`false`で、[`Dx::printf_dx`]と[`Dx::puts_dx`]が`true`にします。`false`にしても、文字列は残ります。
    pub fn set_log_draw_out_flag(&self, draw: bool) {
        self.enter().log_draw.out_flag.set(draw);
    }

    /// 書いた文字列を画面に描くかを返します。`GetLogDrawFlag`に当たります。
    pub fn log_draw_flag(&self) -> bool {
        self.enter().log_draw.out_flag.get()
    }

    /// 文字の大きさを設定します。`SetLogFontSize`に当たります。既定値は16です。行の間隔も、この大きさになります。
    ///
    /// すでに書いた文字列も、この大きさで描きます。折り返す位置は変わりません。
    /// [`Dx::set_log_font_handle`]でフォントを設定している間は、効果がありません。
    ///
    /// # Errors
    ///
    /// `size`が、[`FontOptions::size`]の説明にある範囲にないとき、[`CoreError::InvalidArgument`]を返します。設定は変わりません。
    pub fn set_log_font_size(&self, size: u32) -> Result<(), Error> {
        let state = &self.enter().log_draw;
        font_options(size).validate()?;
        if state.font_size.replace(size) != size {
            state.font.take();
        }
        Ok(())
    }

    /// 文字列を描くフォントを設定します。`SetLogFontHandle`に当たります。`None`(既定値)なら、専用のフォントを使います。
    ///
    /// 行の間隔は、[`Dx::font_size_to_handle`]の値になります。
    /// 常に既定のブレンドモードで描くので、[`FontOptions::premul_alpha`]のフォントでは、文字の縁が暗くなります。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で作ったフォントのとき、[`Error::HandleOwnerMismatch`]を返します。設定は変わりません。
    pub fn set_log_font_handle(&self, font: Option<&Font>) -> Result<(), Error> {
        let inner = self.enter();
        if let Some(font) = font {
            font.size(inner)?;
        }
        inner.log_draw.user_font.replace(font.cloned());
        Ok(())
    }

    /// 文字列を描く範囲を設定します。`SetLogDrawArea`に当たります。`None`(既定値)なら、画面の全体です。
    ///
    /// 範囲は、描き始める位置と、折り返す幅と、行の数を決めます。範囲からはみ出した部分も描きます。
    ///
    /// # Errors
    ///
    /// 幅か高さが0以下のとき、[`CoreError::InvalidArgument`]を返します。設定は変わりません。
    pub fn set_log_draw_area(&self, area: Option<Rect>) -> Result<(), Error> {
        let state = &self.enter().log_draw;
        if area.is_some_and(|area| area.is_empty()) {
            return Err(
                CoreError::invalid_argument("area", "幅と高さを1以上にしてください").into(),
            );
        }
        state.area.set(area);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: StringColor = StringColor {
        body: ColorU8::new(255, 0, 0, 255),
        edge: ColorU8::new(0, 0, 0, 255),
    };
    const BLUE: StringColor = StringColor {
        body: ColorU8::new(0, 0, 255, 255),
        edge: ColorU8::new(0, 0, 0, 255),
    };

    /// 半角の文字の幅を10、ほかの文字の幅を20とする。
    fn measure(ch: &str) -> Result<i64, Error> {
        Ok(if ch.is_ascii() { 10 } else { 20 })
    }

    fn add(lines: &mut Lines, text: &str, max_width: i64, max_line_num: usize) {
        lines
            .add(text, RED, max_width, max_line_num, measure)
            .unwrap();
    }

    fn texts<'a>(lines: impl IntoIterator<Item = &'a Line>) -> Vec<String> {
        lines
            .into_iter()
            .map(|line| line.runs.iter().map(|run| run.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn 改行と折り返しで次の行に進む() {
        for (text, max_width, expected) in [
            ("", 100, vec![]),
            ("ab", 100, vec!["ab"]),
            ("ab\n", 100, vec!["ab", ""]),
            ("\n\na", 100, vec!["", "", "a"]),
            // 原典と同じく、幅がちょうど範囲と等しくなるときも折り返す。
            ("abcdef", 40, vec!["abc", "def"]),
            ("abcdef", 41, vec!["abcd", "ef"]),
            ("あbあc", 41, vec!["あb", "あc"]),
            // 1文字も入らないときは、空の行を作らず、1文字ずつ並べる。
            ("abc", 5, vec!["a", "b", "c"]),
            ("\ta", 100, vec!["    a"]),
            ("\ta", 41, vec!["    ", "a"]),
            ("\ta", 30, vec!["  ", "  ", "a"]),
            ("a\u{7}\u{8}\u{b}\u{c}\rb", 100, vec!["ab"]),
            // 異体字の番号を表す文字は、前の文字と一緒に数える。
            ("葛\u{e0100}a", 31, vec!["葛\u{e0100}a"]),
            ("a葛\u{e0100}", 30, vec!["a", "葛\u{e0100}"]),
        ] {
            let mut lines = Lines::default();
            add(&mut lines, text, max_width, 80);
            assert_eq!(texts(&lines.0), expected, "{text:?} {max_width}");

            // 1文字ずつ書いても、結果は同じになる。
            let mut lines = Lines::default();
            for ch in chars(text) {
                add(&mut lines, ch, max_width, 80);
            }
            assert_eq!(texts(&lines.0), expected, "{text:?} {max_width}");
        }
    }

    #[test]
    fn 一行の文字の数には上限がある() {
        let mut lines = Lines::default();
        add(&mut lines, &"a".repeat(255), i64::MAX, 80);
        assert_eq!(lines.0.len(), 1);
        add(&mut lines, "bc", i64::MAX, 80);
        assert_eq!(texts(&lines.0), ["a".repeat(255), "bc".into()]);
    }

    #[test]
    fn 古い行から消える() {
        let mut lines = Lines::default();
        add(&mut lines, "1\n2\n3", 100, 3);
        assert_eq!(texts(&lines.0), ["1", "2", "3"]);
        add(&mut lines, "\n4", 100, 3);
        assert_eq!(texts(&lines.0), ["2", "3", "4"]);
        // 折り返しでも消える。
        add(&mut lines, "5", 20, 3);
        assert_eq!(texts(&lines.0), ["3", "4", "5"]);
        // 表示する行だけを減らしても、残りは覚えている。
        assert_eq!(texts(lines.visible(2)), ["4", "5"]);
        assert_eq!(texts(lines.visible(9)), ["3", "4", "5"]);
        // 上限が小さくなれば、次に進むときに、まとめて消える。
        add(&mut lines, "\n6", 100, 1);
        assert_eq!(texts(&lines.0), ["6"]);
    }

    #[test]
    fn 色ごとに分ける() {
        let mut lines = Lines::default();
        for (text, color) in [("ab", RED), ("c", RED), ("d\n", BLUE), ("e", BLUE)] {
            lines.add(text, color, 100, 80, measure).unwrap();
        }
        let run = |color, text: &str| Run {
            color,
            text: text.into(),
        };
        assert_eq!(lines.0[0].runs, [run(RED, "abc"), run(BLUE, "d")]);
        assert_eq!(lines.0[1].runs, [run(BLUE, "e")]);
    }

    #[test]
    fn 幅を測れない文字の前までは書く() {
        let mut lines = Lines::default();
        let error = Error::HandleOwnerMismatch;
        let result = lines.add("ab?c", RED, 100, 80, |ch| match ch {
            "?" => Err(Error::HandleOwnerMismatch),
            ch => measure(ch),
        });
        assert_eq!(result, Err(error));
        assert_eq!(texts(&lines.0), ["ab"]);
    }

    #[test]
    fn 異体字の番号を前の文字と一緒にする() {
        let split = |text| chars(text).collect::<Vec<_>>();
        assert_eq!(split(""), [""; 0]);
        assert_eq!(split("aあ𠮷"), ["a", "あ", "𠮷"]);
        assert_eq!(split("葛\u{e0100}b"), ["葛\u{e0100}", "b"]);
        assert_eq!(split("葛\u{e01ef}"), ["葛\u{e01ef}"]);
        // 改行と、2つ目の番号には付けない。
        assert_eq!(split("\n\u{e0100}"), ["\n", "\u{e0100}"]);
        assert_eq!(split("葛\u{e0100}\u{e0101}"), ["葛\u{e0100}", "\u{e0101}"]);
    }
}
