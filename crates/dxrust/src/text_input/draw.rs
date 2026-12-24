//! 入力欄と、IMEで入力中の文字列の描画。

use dxrust_core::{ColorU8, Rect};

#[cfg(feature = "testing")]
use super::ImeInputMode;
use super::{
    KeyInputHandle,
    ime_layout::{CandidateWindow, ImeLayout},
    letter::letter_indices,
    obtains::{Letters, StringSelect, saturate},
    wrap::{ObtainsStringClip, Wrap},
};
use crate::{Dx, Error, Font, ShapeStyle, StringColor};

/// カーソルの幅。
const CURSOR_WIDTH: i64 = 2;

/// 入力欄の下に表示する、変換候補の数。
const CANDIDATE_NUM: u32 = 5;

/// 文字列のうち、`cursor`が描く範囲に入るように、描き始める位置を決める。`start`は、前に描き始めた位置。
///
/// `end_y`は、文字列の一部を描いたときの、終わりのY座標を返す。
fn scroll<E>(
    text: &str,
    cursor: usize,
    start: usize,
    max_y: i64,
    mut end_y: impl FnMut(&str) -> Result<i64, E>,
) -> Result<usize, E> {
    if end_y(text)? <= max_y {
        return Ok(0);
    }
    if start >= cursor {
        return Ok(cursor);
    }
    // 後から描き始めるほど、カーソルは上がる。入る位置のうち、最も前のものを二分探索で求める。
    let starts = letter_indices(&text[start..cursor])
        .map(|(index, _)| start + index)
        .collect::<Vec<_>>();
    let mut starts = starts.as_slice();
    let mut found = cursor;
    while let Some(middle) = starts.len().checked_sub(1).map(|last| last / 2) {
        let index = starts[middle];
        if end_y(&text[index..cursor])? <= max_y {
            found = index;
            starts = &starts[..middle];
        } else {
            starts = &starts[middle + 1..];
        }
    }
    Ok(found)
}

/// カーソルを描く位置。右端をはみ出すなら次の行の左端に置き、次の行が入らなければ、右端に寄せる。
fn cursor_position((x, y): (i64, i64), size_y: i64, line_height: i64, area: Rect) -> (i64, i64) {
    let [left, right, bottom] = [area.left, area.right, area.bottom].map(i64::from);
    if x + CURSOR_WIDTH <= right {
        (x, y)
    } else if y + line_height + size_y <= bottom {
        (left, y + line_height)
    } else {
        ((right - CURSOR_WIDTH).max(left), y)
    }
}

/// 入力欄とIMEを描く関数です。
///
/// [`Dx::set_key_input_string_font`]のフォントと、[`Dx::set_key_input_string_color`]の色を使います。
impl Dx {
    /// 入力欄などを描くフォント。
    fn key_input_font(&self) -> Result<Font, Error> {
        let font = self.enter().text_input.font.borrow().clone();
        font.map_or_else(|| self.default_font_handle(), Ok)
    }

    fn key_input_letters(&self, ex_rate: Option<(f64, f64)>) -> Result<Letters<'_>, Error> {
        Letters::new(self, self.key_input_font()?, ex_rate)
    }

    fn draw_key_input(
        &self,
        x: i32,
        y: i32,
        ex_rate: Option<(f64, f64)>,
        input: &KeyInputHandle,
        draw_candidate_list: bool,
    ) -> Result<(), Error> {
        let area = input.get(self.enter())?.draw_area.get();
        let letters = self.key_input_letters(ex_rate)?;
        let cursor = match area {
            Some(area) => {
                self.with_draw_area(area, || self.draw_key_input_text(x, y, &letters, input))?
            }
            None => self.draw_key_input_text(x, y, &letters, input)?,
        };
        // 入力中の文字列と変換候補は、入力欄の範囲に制限しない。
        if let Some((x, y)) = cursor {
            self.draw_ime_string(x, y, &letters, CANDIDATE_NUM, draw_candidate_list)?;
        }
        Ok(())
    }

    /// 描く範囲を一時的に`area`にして、`draw`を呼ぶ。
    fn with_draw_area<R>(
        &self,
        area: Rect,
        draw: impl FnOnce() -> Result<R, Error>,
    ) -> Result<R, Error> {
        let graphics = &self.enter().graphics;
        let setting = graphics.draw_setting();
        self.set_draw_area(area);
        let result = draw();
        graphics.set_draw_setting(setting);
        result
    }

    /// 入力欄の文字列とカーソルを描き、アクティブなら、カーソルの位置を返す。
    fn draw_key_input_text(
        &self,
        x: i32,
        y: i32,
        letters: &Letters<'_>,
        input: &KeyInputHandle,
    ) -> Result<Option<(i32, i32)>, Error> {
        let inner = self.enter();
        let resource = input.get(inner)?;
        let area = self.draw_area();
        let line_height = letters.line_height();
        let clip = ObtainsStringClip::Char;
        let Some(wrap) = Wrap::new((x, y), line_height, area, clip) else {
            return Ok(None);
        };
        // 描く間は、借用を残さない。
        let (text, index, start, select) = {
            let editor = resource.editor.borrow();
            let (text, index) = (editor.text().to_owned(), editor.cursor());
            (text, index, editor.draw_start(), editor.select_range())
        };

        // 2行以上入らなければ、1行だけの入力欄とみなす。
        let bottom = i64::from(area.bottom);
        let max_y = wrap.y().max(bottom - line_height);
        let start = scroll(&text, index, start, max_y, |text| {
            Ok::<_, Error>(letters.measure_wrapped(&wrap, text)?.y)
        })?;
        resource.editor.borrow_mut().set_draw_start(start);

        let color = inner.text_input.color.get();
        let is_active = inner
            .active_key_input()
            .is_some_and(|active| active.same_resource(input.handle()));
        let cursor = letters.measure_wrapped(&wrap, &text[start..index])?;
        if is_active && inner.text_input.shows_cursor() {
            self.draw_cursor((cursor.x, cursor.y), letters, color.normal_cursor)?;
        }
        let select = select.map(|range| StringSelect {
            range: range.start.saturating_sub(start)..range.end.saturating_sub(start),
            color: color.select_str,
            back_color: color.select_str_back,
        });
        letters.draw_wrapped(&wrap, &text[start..], color.normal_str, select.as_ref())?;
        Ok(is_active.then(|| (saturate(cursor.x), saturate(cursor.y))))
    }

    fn draw_cursor(
        &self,
        position: (i64, i64),
        letters: &Letters<'_>,
        color: ColorU8,
    ) -> Result<(), Error> {
        let (x, y) = cursor_position(
            position,
            letters.size_y,
            letters.line_height(),
            self.draw_area(),
        );
        self.fill_box([x, y, x + CURSOR_WIDTH, y + letters.size_y], color)
    }

    /// IMEで入力中の文字列、カーソル、下線、変換候補を描く。
    fn draw_ime_string(
        &self,
        x: i32,
        y: i32,
        letters: &Letters<'_>,
        select_string_num: u32,
        draw_candidate_list: bool,
    ) -> Result<(), Error> {
        let state = &self.enter().text_input;
        let Some(composition) = state.ime.composition() else {
            return Ok(());
        };
        let (area, line_height) = (self.draw_area(), letters.line_height());
        let clip = ObtainsStringClip::Char;
        let Some(wrap) = Wrap::new((x, y), line_height, area, clip) else {
            return Ok(());
        };
        let layout = ImeLayout::new(
            &composition,
            (wrap.x(), wrap.y()),
            area,
            (letters.size_x, letters.size_y),
            line_height,
            |letter| letters.width(letter),
        )?;

        let color = state.color.get();
        for letter in &layout.letters {
            let back = if letter.target {
                color.ime_select_str_back
            } else {
                color.ime_str_back
            };
            let (x, y) = (letter.x, letter.y);
            self.fill_box([x, y, x + letter.width, y + letters.size_y], back)?;
        }
        for letter in &layout.letters {
            let (body, edge, back) = if letter.target {
                (
                    color.ime_select_str,
                    color.ime_select_str_edge,
                    color.ime_select_str_back,
                )
            } else {
                (color.ime_str, color.ime_str_edge, color.ime_str_back)
            };
            let color = StringColor::from((body, edge.unwrap_or(back)));
            letters.draw((letter.x, letter.y), letter.letter, color)?;
        }
        if state.shows_cursor() {
            self.draw_cursor(layout.cursor, letters, color.ime_cursor)?;
        }
        for line in layout.lines {
            self.fill_box(line, color.ime_line)?;
        }

        let candidates = state.ime.candidates().filter(|_| draw_candidate_list);
        let Some(candidates) = candidates else {
            return Ok(());
        };
        let window = CandidateWindow::new(
            &candidates,
            select_string_num as usize,
            area,
            wrap.y(),
            layout.cursor,
            letters.size_y,
            |text| letters.width(text),
        )?;
        if let Some(window) = window {
            self.draw_candidate_window(letters, &window)?;
            self.enter()
                .set_ime_candidate_page(window.page_size, window.page_start);
            self.enter();
        }
        Ok(())
    }

    fn draw_candidate_window(
        &self,
        letters: &Letters<'_>,
        window: &CandidateWindow,
    ) -> Result<(), Error> {
        let color = self.enter().text_input.color.get();
        self.fill_box(window.rect, color.ime_conv_win_back)?;
        let [left, top, right, bottom] = window.rect.map(saturate);
        let rect = Rect::new(left, top, right, bottom);
        self.draw_box(rect, color.ime_conv_win_edge, ShapeStyle::Line(1))?;

        let (x, mut y) = window.origin;
        for (index, row) in window.rows.iter().enumerate() {
            let is_selected = index == window.selected;
            if let Some(back) = color.ime_conv_win_select_str_back.filter(|_| is_selected) {
                let [left, _, right, _] = window.rect;
                self.fill_box([left + 1, y, right - 1, y + letters.size_y], back)?;
            }
            let color = if is_selected {
                color.ime_conv_win_select_str
            } else {
                color.ime_conv_win_str
            };
            letters.draw((x, y), row, color)?;
            y += letters.size_y;
        }
        let (number, position) = &window.number;
        letters.draw(*position, number, color.ime_conv_win_str)
    }

    /// 入力欄の文字列とカーソルを描きます。`DrawKeyInputString`に当たります。
    ///
    /// 描く範囲([`Dx::set_key_input_draw_area`]か[`Dx::set_draw_area`])の右端に届くと、次の行に進みます。
    /// カーソルが範囲の下に出ないように、文字列の途中から描くことがあります。範囲に2行以上が入らなければ、
    /// カーソルのある1行目が見えるように描きます。
    ///
    /// アクティブな入力欄([`Dx::set_active_key_input`])では、カーソルと、IMEで入力中の文字列も描きます。
    /// `draw_candidate_list`が`true`なら、変換候補の一覧も描きます。一覧は、現在の描く範囲に収まる位置に置きます。
    ///
    /// # Errors
    ///
    /// - 終了した[`Dx`]か別の[`Dx`]で作った入力欄のとき: [`Error::HandleOwnerMismatch`]
    /// - 描けないとき: [`Dx::draw_string`]と[`Dx::draw_box`]と同じエラー
    pub fn draw_key_input_string(
        &self,
        x: i32,
        y: i32,
        input: &KeyInputHandle,
        draw_candidate_list: bool,
    ) -> Result<(), Error> {
        self.draw_key_input(x, y, None, input, draw_candidate_list)
    }

    /// 文字を拡大して、[`Dx::draw_key_input_string`]と同じことをします。`DrawKeyInputExtendString`に当たります。
    ///
    /// `ex_rate`は、横と縦の倍率です。
    ///
    /// # Errors
    ///
    /// - 倍率を掛けた文字の幅か高さが、1未満か`i32`の上限を超えるときと、倍率が有限でないとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
    /// - ほかは、[`Dx::draw_key_input_string`]と同じです。
    pub fn draw_key_input_extend_string(
        &self,
        x: i32,
        y: i32,
        ex_rate: (f64, f64),
        input: &KeyInputHandle,
        draw_candidate_list: bool,
    ) -> Result<(), Error> {
        self.draw_key_input(x, y, Some(ex_rate), input, draw_candidate_list)
    }

    /// IMEで入力中の文字列を描きます。`DrawIMEInputString`に当たります。
    ///
    /// 入力欄を使わずに、[`Dx::set_use_ime_flag`]でIMEを使うときに呼びます。[`Dx::draw_key_input_string`]は、この描画も行います。
    /// 入力中の文字列がなければ、何も描きません。
    ///
    /// `draw_candidate_list`が`true`なら、変換候補を`select_string_num`個ずつ描きます。描く範囲に収まらなければ、数を減らします。
    ///
    /// # Errors
    ///
    /// 描けないとき、[`Dx::draw_string`]と[`Dx::draw_box`]と同じエラーを返します。
    #[doc(alias = "DrawIMEInputString")]
    pub fn draw_ime_input_string(
        &self,
        x: i32,
        y: i32,
        select_string_num: u32,
        draw_candidate_list: bool,
    ) -> Result<(), Error> {
        let letters = self.key_input_letters(None)?;
        self.draw_ime_string(x, y, &letters, select_string_num, draw_candidate_list)
    }

    /// 文字を拡大して、[`Dx::draw_ime_input_string`]と同じことをします。`DrawIMEInputExtendString`に当たります。
    ///
    /// `ex_rate`は、横と縦の倍率です。
    ///
    /// # Errors
    ///
    /// - 倍率を掛けた文字の幅か高さが、1未満か`i32`の上限を超えるときと、倍率が有限でないとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
    /// - ほかは、[`Dx::draw_ime_input_string`]と同じです。
    #[doc(alias = "DrawIMEInputExtendString")]
    pub fn draw_ime_input_extend_string(
        &self,
        x: i32,
        y: i32,
        ex_rate: (f64, f64),
        select_string_num: u32,
        draw_candidate_list: bool,
    ) -> Result<(), Error> {
        let letters = self.key_input_letters(Some(ex_rate))?;
        self.draw_ime_string(x, y, &letters, select_string_num, draw_candidate_list)
    }

    /// IMEの入力モードの名前を描きます。`DrawKeyInputModeString`に当たります。
    ///
    /// 描く範囲([`Dx::set_draw_area`])の右か下にはみ出すなら、範囲の端に寄せます。[`Dx::ime_input_mode_str`]が`None`なら、
    /// 何も描きません。
    ///
    /// # Errors
    ///
    /// 描けないとき、[`Dx::draw_string`]と同じエラーを返します。
    pub fn draw_key_input_mode_string(&self, x: i32, y: i32) -> Result<(), Error> {
        match self.ime_input_mode_str() {
            Some(mode) => self.draw_mode_name(x, y, mode.name()),
            None => Ok(()),
        }
    }

    #[cfg(feature = "testing")]
    pub(crate) fn draw_input_mode(&self, x: i32, y: i32, mode: ImeInputMode) -> Result<(), Error> {
        self.draw_mode_name(x, y, mode.name())
    }

    fn draw_mode_name(&self, x: i32, y: i32, name: &str) -> Result<(), Error> {
        let letters = self.key_input_letters(None)?;
        let position = mode_position(
            (x, y),
            (letters.width(name)?, letters.size_y),
            self.draw_area(),
        );
        let color = self.enter().text_input.color.get().ime_mode_str;
        letters.draw(position, name, color)
    }
}

/// 入力モードの名前を描く位置を、`area`の中に収める。
fn mode_position((x, y): (i32, i32), (width, height): (i64, i64), area: Rect) -> (i64, i64) {
    let (mut x, mut y) = (i64::from(x), i64::from(y));
    let (right, bottom) = (i64::from(area.right), i64::from(area.bottom));
    if x + width > right {
        x = right - width;
    }
    if y + height > bottom {
        // 下端から2画素を空ける。
        y = bottom - height - 2;
    }
    (x.max(area.left.into()), y.max(area.top.into()))
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use super::*;

    /// 4文字ごとに折り返すとして、2行目までを描く範囲とする。1行の高さは10。
    fn scroll_lines(text: &str, cursor: usize, start: usize) -> usize {
        let end_y = |text: &str| Ok::<_, Infallible>(text.chars().count() as i64 / 4 * 10);
        let Ok(start) = scroll(text, cursor, start, 10, end_y);
        start
    }

    #[test]
    fn カーソルが見える位置から描き始める() {
        // すべて入るなら、先頭から描く。
        assert_eq!(scroll_lines("abcdefg", 7, 3), 0);
        assert_eq!(scroll_lines("", 0, 0), 0);
        // カーソルまでが2行に入る、最も前の位置まで進める。
        let text = "abcdefghijkl";
        assert_eq!(scroll_lines(text, 7, 0), 0);
        assert_eq!(scroll_lines(text, 8, 0), 1);
        assert_eq!(scroll_lines(text, 12, 0), 5);
        // 見えていれば、描き始める位置を変えない。
        assert_eq!(scroll_lines(text, 12, 7), 7);
        assert_eq!(scroll_lines(text, 9, 7), 7);
        // カーソルの方が前にあれば、そこまで戻す。
        assert_eq!(scroll_lines(text, 3, 7), 3);
        assert_eq!(scroll_lines("あいうえおかきくけ", 27, 0), 6);
    }

    #[test]
    fn 一行も入らなければカーソルから描き始める() {
        let Ok(start) = scroll("abc", 2, 0, 0, |_| Ok::<_, Infallible>(1));
        assert_eq!(start, 2);
    }

    #[test]
    fn カーソルを範囲に収める() {
        let position = |position, area| cursor_position(position, 20, 26, area);
        let area = Rect::new(10, 20, 110, 66);
        assert_eq!(position((108, 20), area), (108, 20));
        assert_eq!(position((109, 20), area), (10, 46));
        // 次の行が入らなければ、右端に寄せる。
        assert_eq!(position((110, 46), area), (108, 46));
        assert_eq!(position((110, 20), Rect::new(10, 20, 110, 65)), (108, 20));
        assert_eq!(position((11, 0), Rect::new(10, 0, 11, 20)), (10, 0));
    }

    #[test]
    fn 入力モードの名前を範囲に収める() {
        let area = Rect::new(10, 20, 110, 120);
        for (position, size, expected) in [
            ((30, 40), (80, 80), (30, 40)),
            ((31, 40), (80, 16), (30, 40)),
            ((30, 104), (80, 16), (30, 104)),
            ((30, 105), (80, 16), (30, 102)),
            ((0, 0), (80, 16), (10, 20)),
            ((200, 200), (200, 200), (10, 20)),
        ] {
            assert_eq!(mode_position(position, size, area), expected);
        }
    }
}
