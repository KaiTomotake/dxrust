//! 入力欄の文字列の編集。OSに依存しない。
//!
//! 位置は、文字列の中のバイト位置で表す。カーソルと選択範囲は、常に文字の境目(`letter`)に置く。

use std::ops::Range;

use dxrust_core::CharCodeFormat;

use super::{
    char_buffer::{CtrlCode, InputChar, Modifiers},
    letter::{floor, letters, next, previous, take},
};
use crate::font::is_variation;

/// 入力欄に入力できる文字の種類です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyInputCharType {
    /// すべての文字。
    #[default]
    All,
    /// Shift_JISで1バイトになる文字(半角の英数字、記号、カタカナ)だけ。IMEは使いません。
    /// `SingleCharOnlyFlag`に当たります。
    SingleByte,
    /// Shift_JISで1バイトになる文字を除く、すべての文字。`DoubleCharOnlyFlag`に当たります。
    DoubleByte,
    /// 数値。半角の数字と、先頭の`-`、1つの`.`だけを入力できます。IMEは使いません。
    /// `NumCharOnlyFlag`に当たります。
    Number,
}

/// 文字数が上限のときに、カーソルが末尾にある入力欄へ文字を入力したときの動作です。
///
/// カーソルが途中にあるときは、どちらの設定でも、末尾の文字を消して挿入します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyInputEndCharaMode {
    /// 末尾の文字を、入力した文字に置き換えます。
    #[default]
    #[doc(alias = "DX_KEYINPSTR_ENDCHARAMODE_OVERWRITE")]
    Overwrite,
    /// 入力を無視します。
    #[doc(alias = "DX_KEYINPSTR_ENDCHARAMODE_NOTCHANGE")]
    NotChange,
}

/// 入力欄の設定です。[`Dx::make_key_input`](crate::Dx::make_key_input)などに渡します。
///
/// ```
/// use dxrust::{KeyInputCharType, KeyInputOptions};
///
/// // 10文字までの半角の文字列。Escキーで取り消せる。
/// let options = KeyInputOptions {
///     cancel_valid: true,
///     char_type: KeyInputCharType::SingleByte,
///     ..KeyInputOptions::new(10)
/// };
/// # assert_eq!(options.max_length, 10);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyInputOptions {
    /// 入力できる文字の数。1以上にしてください。
    ///
    /// 全角と半角は区別しません。異体字の番号を表す文字は、前の文字と合わせて1文字と数えます。
    ///
    /// 貼り付けにかかる時間は、文字数の2乗に比例します。数万文字以上にすると、長い文字列の貼り付けで処理が止まることがあります。
    pub max_length: usize,
    /// Escキーで、入力を取り消せるか。
    pub cancel_valid: bool,
    /// 入力できる文字の種類。
    pub char_type: KeyInputCharType,
    /// Enterキーで改行を入力するか。`false`なら、Enterキーで入力を終えます。
    pub enable_new_line: bool,
}

impl KeyInputOptions {
    /// すべての文字を`max_length`文字まで入力でき、取り消しと改行はできない設定を作ります。
    pub const fn new(max_length: usize) -> Self {
        Self {
            max_length,
            cancel_valid: false,
            char_type: KeyInputCharType::All,
            enable_new_line: false,
        }
    }

    /// 入力欄がアクティブな間に、IMEを使うか。
    pub(super) fn uses_ime(&self) -> bool {
        matches!(
            self.char_type,
            KeyInputCharType::All | KeyInputCharType::DoubleByte
        )
    }
}

/// 入力の結果、編集のほかに必要な処理。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Action {
    /// 何もしない。
    None,
    /// 入力を終える。
    End,
    /// 入力を取り消して終える。
    Cancel,
    /// 文字列をクリップボードに格納する。
    Copy(String),
    /// 文字列をクリップボードに格納し、成功したら選択範囲を消す。
    Cut(String),
    /// クリップボードの文字列を挿入する。
    Paste,
}

/// 編集中の文字列。
#[derive(Debug)]
pub(super) struct Editor {
    options: KeyInputOptions,
    text: String,
    cursor: usize,
    /// 選択範囲の、始めた位置と、カーソル側の位置。2つは異なる。
    select: Option<(usize, usize)>,
    /// 描き始める位置。
    draw_start: usize,
    /// 直前の文字を捨てたか。続く異体字の番号も捨てる。
    dropped: bool,
}

impl Editor {
    pub(super) fn new(options: KeyInputOptions) -> Self {
        Self {
            options,
            text: String::new(),
            cursor: 0,
            select: None,
            draw_start: 0,
            dropped: false,
        }
    }

    pub(super) fn options(&self) -> &KeyInputOptions {
        &self.options
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn cursor(&self) -> usize {
        self.cursor
    }

    pub(super) fn select(&self) -> Option<(usize, usize)> {
        self.select
    }

    pub(super) fn draw_start(&self) -> usize {
        self.draw_start
    }

    /// 文字列を替え、カーソルを末尾に置く。最大の文字数を超える部分は捨てる。
    pub(super) fn set_text(&mut self, text: &str) {
        self.text = take(text, self.options.max_length).to_owned();
        self.cursor = self.text.len();
        self.select = None;
        self.draw_start = floor(&self.text, self.draw_start);
    }

    /// `index`は、文字の境目でなければならない。
    pub(super) fn set_cursor(&mut self, index: usize) {
        self.cursor = index;
    }

    /// どちらの位置も、文字の境目でなければならない。
    pub(super) fn set_select(&mut self, select: Option<(usize, usize)>) {
        self.select = select.filter(|(start, end)| start != end);
    }

    /// `index`は、文字の境目でなければならない。
    pub(super) fn set_draw_start(&mut self, index: usize) {
        self.draw_start = index;
    }

    /// 選択範囲を、小さい位置から順に返す。
    pub(super) fn select_range(&self) -> Option<Range<usize>> {
        self.select
            .map(|(start, end)| start.min(end)..start.max(end))
    }

    /// 選択範囲を文字に置き換えるとして、あと何文字入力できるか。
    pub(super) fn remaining(&self) -> usize {
        let selected = self.select_range().map_or("", |range| &self.text[range]);
        let num = letters(&self.text).count() - letters(selected).count();
        self.options.max_length.saturating_sub(num)
    }

    /// 1つの入力を処理する。
    pub(super) fn input(
        &mut self,
        input: InputChar,
        modifiers: Modifiers,
        mode: KeyInputEndCharaMode,
    ) -> Action {
        let code = match input {
            InputChar::Char(ch) => {
                self.insert_char(ch, mode);
                return Action::None;
            }
            InputChar::Ctrl(code) => code,
        };
        self.dropped = false;
        let Modifiers { shift, ctrl } = modifiers;
        match code {
            CtrlCode::Enter if self.options.enable_new_line => {
                self.insert('\n', mode);
            }
            CtrlCode::Enter => return Action::End,
            CtrlCode::Esc if self.options.cancel_valid => return Action::Cancel,
            CtrlCode::Copy => {
                if let Some(range) = self.select_range() {
                    return Action::Copy(self.text[range].to_owned());
                }
            }
            CtrlCode::Cut => return self.cut(),
            CtrlCode::Paste => return Action::Paste,
            CtrlCode::Delete if shift && self.select.is_some() => return self.cut(),
            CtrlCode::Delete => {
                if !self.delete_selection() {
                    let end = next(&self.text, self.cursor);
                    self.remove(self.cursor..end);
                }
            }
            CtrlCode::Backspace => {
                if !self.delete_selection() {
                    let start = previous(&self.text, self.cursor);
                    let is_new_line = &self.text[start..self.cursor] == "\n";
                    self.remove(start..self.cursor);
                    if is_new_line {
                        self.show_line_start();
                    }
                }
            }
            CtrlCode::SelectAll => {
                self.cursor = self.text.len();
                self.set_select(Some((0, self.cursor)));
            }
            CtrlCode::Left => {
                let index = previous(&self.text, self.cursor);
                let is_new_line = self.text[index..].starts_with('\n') && index < self.cursor;
                self.move_cursor(index, shift);
                if is_new_line {
                    self.show_line_start();
                }
            }
            CtrlCode::Right => self.move_cursor(next(&self.text, self.cursor), shift),
            CtrlCode::Up => {
                let index = self.above().unwrap_or(self.cursor);
                self.move_cursor(index, shift);
                self.show_line_start();
            }
            CtrlCode::Down => {
                let index = self.below().unwrap_or(self.cursor);
                self.move_cursor(index, shift);
            }
            CtrlCode::Home if ctrl => self.move_cursor(0, shift),
            CtrlCode::Home => self.move_cursor(self.line_start(self.cursor), shift),
            CtrlCode::End if ctrl => self.move_cursor(self.text.len(), shift),
            CtrlCode::End => self.move_cursor(self.line_end(self.cursor), shift),
            CtrlCode::Tab | CtrlCode::Esc | CtrlCode::PageUp | CtrlCode::PageDown => {}
        }
        Action::None
    }

    /// 文字列を1文字ずつ挿入する。改行は、`\n`、`\r`、`\r\n`のどれも1つの改行とみなし、使えない入力欄では無視する。
    /// ほかの制御文字も無視する。
    pub(super) fn paste(&mut self, text: &str, mode: KeyInputEndCharaMode) {
        self.dropped = false;
        let mut previous = None;
        for ch in text.chars() {
            let is_new_line = ch == '\r' || (ch == '\n' && previous != Some('\r'));
            if is_new_line && self.options.enable_new_line {
                self.insert('\n', mode);
            } else {
                self.insert_char(ch, mode);
            }
            previous = Some(ch);
        }
        self.dropped = false;
    }

    /// 届いた文字を挿入する。制御文字は捨てる。
    fn insert_char(&mut self, ch: char, mode: KeyInputEndCharaMode) {
        // 捨てた文字に続く番号を、その前の文字に加えない。
        let follows_dropped = self.dropped && is_variation(ch);
        self.dropped = follows_dropped || ch.is_control() || !self.insert(ch, mode);
    }

    /// 選択範囲を消す。なければ`false`を返す。
    pub(super) fn delete_selection(&mut self) -> bool {
        match self.select_range() {
            Some(range) => {
                self.remove(range);
                true
            }
            None => false,
        }
    }

    fn cut(&self) -> Action {
        self.select_range().map_or(Action::None, |range| {
            Action::Cut(self.text[range].to_owned())
        })
    }

    /// `range`を消し、そこにカーソルを置く。
    fn remove(&mut self, range: Range<usize>) {
        self.cursor = range.start;
        self.select = None;
        self.text.replace_range(range, "");
        self.keep_boundaries();
    }

    /// 前後の文字がつながって1文字になっても、位置が文字の境目にあるようにする。
    fn keep_boundaries(&mut self) {
        self.cursor = floor(&self.text, self.cursor);
        self.draw_start = floor(&self.text, self.draw_start);
    }

    /// カーソルを動かす。`selects`なら、元の位置から選択範囲を伸ばす。
    fn move_cursor(&mut self, index: usize, selects: bool) {
        let anchor = self.select.map_or(self.cursor, |(start, _)| start);
        self.set_select(selects.then_some((anchor, index)));
        self.cursor = index;
    }

    /// 描き始める位置がカーソルのある行の先頭より後なら、先頭に戻す。
    fn show_line_start(&mut self) {
        self.draw_start = self.draw_start.min(self.line_start(self.cursor));
    }

    fn line_start(&self, index: usize) -> usize {
        self.text[..index].rfind('\n').map_or(0, |index| index + 1)
    }

    fn line_end(&self, index: usize) -> usize {
        self.text[index..]
            .find('\n')
            .map_or(self.text.len(), |offset| index + offset)
    }

    /// `start`から始まる行の、`column`文字目の位置。行が短ければ、行の終わり。
    fn in_line(&self, start: usize, column: usize) -> usize {
        let line = &self.text[start..self.line_end(start)];
        start + take(line, column).len()
    }

    /// カーソルの行の中で、カーソルより前にある文字の数。
    fn column(&self) -> usize {
        letters(&self.text[self.line_start(self.cursor)..self.cursor]).count()
    }

    /// 1つ上の行の、同じ文字数の位置。最初の行なら`None`。
    fn above(&self) -> Option<usize> {
        let end = self.line_start(self.cursor).checked_sub(1)?;
        Some(self.in_line(self.line_start(end), self.column()))
    }

    /// 1つ下の行の、同じ文字数の位置。最後の行なら`None`。
    fn below(&self) -> Option<usize> {
        let end = self.line_end(self.cursor);
        (end < self.text.len()).then(|| self.in_line(end + 1, self.column()))
    }

    /// カーソルの位置に1文字を挿入する。選択範囲があれば置き換える。
    ///
    /// 入力できない文字なら、何もせずに`false`を返す。
    fn insert(&mut self, ch: char, mode: KeyInputEndCharaMode) -> bool {
        let range = self.select_range().unwrap_or(self.cursor..self.cursor);
        if !self.accepts(ch, &range) {
            return false;
        }
        let before = &self.text[..range.start];
        // 異体字の番号は、前の文字に加える。加えられなければ、意味がないので捨てる。
        if is_variation(ch) {
            let joins = before
                .chars()
                .next_back()
                .is_some_and(|last| last != '\n' && !is_variation(last));
            if joins {
                self.replace(range, ch);
            }
            return joins;
        }

        let max = self.options.max_length;
        let after = &self.text[range.end..];
        let mut num = letters(before).count() + letters(after).count();
        if num >= max && after.is_empty() && mode == KeyInputEndCharaMode::NotChange {
            return false;
        }
        self.remove(range);
        while num > 0 && num >= max {
            let end = previous(&self.text, self.text.len());
            self.text.truncate(end);
            num -= 1;
        }
        self.keep_boundaries();
        self.replace(self.cursor..self.cursor, ch);
        true
    }

    /// `range`を`ch`に置き換え、その後にカーソルを置く。
    fn replace(&mut self, range: Range<usize>, ch: char) {
        let start = range.start;
        self.text.replace_range(range, ch.encode_utf8(&mut [0; 4]));
        self.cursor = start + ch.len_utf8();
        self.select = None;
        self.keep_boundaries();
    }

    /// `range`を`ch`に置き換えられるか。
    fn accepts(&self, ch: char, range: &Range<usize>) -> bool {
        let (before, after) = (&self.text[..range.start], &self.text[range.end..]);
        let is_single = || {
            CharCodeFormat::ShiftJis
                .encode(ch.encode_utf8(&mut [0; 4]))
                .is_ok_and(|bytes| bytes.len() == 1)
        };
        match self.options.char_type {
            // Enterキーで入力した改行は、文字の種類によらない。
            _ if ch == '\n' => true,
            KeyInputCharType::All => true,
            KeyInputCharType::SingleByte => is_single(),
            KeyInputCharType::DoubleByte => !is_single(),
            // `-`の前には、何も入力できない。
            KeyInputCharType::Number if after.contains('-') => false,
            KeyInputCharType::Number => match ch {
                '0'..='9' => true,
                '-' => before.is_empty(),
                '.' => !before.contains('.') && !after.contains('.'),
                _ => false,
            },
        }
    }
}

/// 入力欄の文字列を数値にする。`%d`や`%f`の形の文字列だけを受け取る。
pub(super) fn parse_number(text: &str) -> Option<f64> {
    let is_number = text
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'-' | b'.'));
    if is_number { text.parse().ok() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VS: char = '\u{E0100}';
    const NONE: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
    };
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ctrl: false,
    };
    const CTRL: Modifiers = Modifiers {
        shift: false,
        ctrl: true,
    };
    const CTRL_SHIFT: Modifiers = Modifiers {
        shift: true,
        ctrl: true,
    };

    /// `text`の`|`をカーソルとする入力欄を作る。
    fn editor(options: KeyInputOptions, text: &str) -> Editor {
        let cursor = text.find('|').unwrap();
        let mut editor = Editor::new(options);
        editor.set_text(&text.replace('|', ""));
        editor.set_cursor(cursor);
        editor
    }

    fn multi_line(text: &str) -> Editor {
        let options = KeyInputOptions {
            enable_new_line: true,
            ..KeyInputOptions::new(100)
        };
        editor(options, text)
    }

    fn press(editor: &mut Editor, code: CtrlCode, modifiers: Modifiers) -> Action {
        editor.input(code.into(), modifiers, KeyInputEndCharaMode::Overwrite)
    }

    fn type_text(editor: &mut Editor, text: &str, mode: KeyInputEndCharaMode) {
        for ch in text.chars() {
            assert_eq!(
                editor.input(InputChar::Char(ch), NONE, mode),
                Action::None,
                "{ch:?}"
            );
        }
    }

    /// カーソルの位置に`|`を入れた文字列。
    #[track_caller]
    fn assert_text(editor: &Editor, expected: &str) {
        let mut text = editor.text().to_owned();
        text.insert(editor.cursor(), '|');
        assert_eq!(text, expected);
    }

    #[test]
    fn カーソルの位置に文字を挿入する() {
        let mut editor = editor(KeyInputOptions::new(10), "あ|c");
        type_text(&mut editor, "b😀", KeyInputEndCharaMode::Overwrite);
        assert_text(&editor, "あb😀|c");
        // 制御文字は入力できない。
        type_text(
            &mut editor,
            "\n\t\u{1}\u{17}",
            KeyInputEndCharaMode::Overwrite,
        );
        assert_text(&editor, "あb😀|c");
        assert_eq!(editor.remaining(), 6);
    }

    #[test]
    fn 捨てた文字に続く異体字の番号も捨てる() {
        let mode = KeyInputEndCharaMode::NotChange;
        let variant = format!("辻{VS}");
        let double = KeyInputOptions {
            char_type: KeyInputCharType::DoubleByte,
            ..KeyInputOptions::new(5)
        };
        for (options, input) in [
            (KeyInputOptions::new(2), variant.clone()),
            (double, format!("a{VS}")),
            (KeyInputOptions::new(5), format!("\n{VS}")),
        ] {
            let mut typed = editor(options, "a葛|");
            type_text(&mut typed, &input, mode);
            assert_text(&typed, "a葛|");
            let mut pasted = editor(options, "a葛|");
            pasted.paste(&input, mode);
            assert_text(&pasted, "a葛|");
        }

        // ほかの入力があれば、前の文字に加える。
        let mut editor = editor(KeyInputOptions::new(2), "a葛|");
        type_text(&mut editor, "辻", mode);
        press(&mut editor, CtrlCode::End, NONE);
        type_text(&mut editor, &VS.to_string(), mode);
        assert_eq!(editor.text(), format!("a葛{VS}"));
        type_text(&mut editor, "辻", mode);
        editor.set_text("葛");
        editor.paste(&VS.to_string(), mode);
        assert_eq!(editor.text(), format!("葛{VS}"));
        // 貼り付けの終わりで捨てた文字は、次の入力に影響しない。
        editor.set_text("葛");
        editor.paste("\t", mode);
        type_text(&mut editor, &VS.to_string(), mode);
        assert_eq!(editor.text(), format!("葛{VS}"));
    }

    #[test]
    fn 上限を超えると末尾の文字を消して挿入する() {
        for mode in [
            KeyInputEndCharaMode::Overwrite,
            KeyInputEndCharaMode::NotChange,
        ] {
            let mut editor = editor(KeyInputOptions::new(3), "a|bあ");
            type_text(&mut editor, "x", mode);
            assert_text(&editor, "ax|b");
            type_text(&mut editor, "y", mode);
            assert_text(&editor, "axy|");
        }
    }

    #[test]
    fn 上限の文字数で末尾に入力する() {
        let mut overwrite = editor(KeyInputOptions::new(2), "aあ|");
        type_text(&mut overwrite, "xy", KeyInputEndCharaMode::Overwrite);
        assert_text(&overwrite, "ay|");

        let mut not_change = editor(KeyInputOptions::new(2), "a|");
        type_text(&mut not_change, "xy", KeyInputEndCharaMode::NotChange);
        assert_text(&not_change, "ax|");

        let mut single = editor(KeyInputOptions::new(1), "|");
        type_text(&mut single, "ab", KeyInputEndCharaMode::Overwrite);
        assert_text(&single, "b|");
        assert_eq!(single.remaining(), 0);
    }

    #[test]
    fn 選択範囲を入力した文字に置き換える() {
        for mode in [
            KeyInputEndCharaMode::Overwrite,
            KeyInputEndCharaMode::NotChange,
        ] {
            for select in [(1, 3), (3, 1)] {
                let mut editor = editor(KeyInputOptions::new(4), "abcd|");
                editor.set_select(Some(select));
                assert_eq!(editor.remaining(), 2);
                type_text(&mut editor, "x", mode);
                assert_text(&editor, "ax|d");
                assert_eq!(editor.select(), None);
            }
            // 上限まで入力していても、末尾までの選択範囲は置き換える。
            let mut editor = editor(KeyInputOptions::new(4), "abcd|");
            editor.set_select(Some((2, 4)));
            type_text(&mut editor, "xyz", mode);
            let expected = match mode {
                KeyInputEndCharaMode::Overwrite => "abxz|",
                KeyInputEndCharaMode::NotChange => "abxy|",
            };
            assert_text(&editor, expected);
        }
    }

    #[test]
    fn 種類の異なる文字は入力できない() {
        let typed = |char_type, text: &str| {
            let options = KeyInputOptions {
                char_type,
                ..KeyInputOptions::new(100)
            };
            let mut editor = Editor::new(options);
            type_text(&mut editor, text, KeyInputEndCharaMode::Overwrite);
            editor.text().to_owned()
        };
        // U+00E9は、Shift_JISにない。
        let text = "aア~あAｱ、😀\u{E9} ";
        assert_eq!(typed(KeyInputCharType::All, text), text);
        assert_eq!(typed(KeyInputCharType::SingleByte, text), "a~Aｱ ");
        assert_eq!(typed(KeyInputCharType::DoubleByte, text), "アあ、😀\u{E9}");
        assert_eq!(typed(KeyInputCharType::Number, "+-1a2-.３3.4e"), "-12.34");
        assert_eq!(typed(KeyInputCharType::Number, ".5-"), ".5");
        for (text, ch) in [("|1.5", '.'), ("|-1", '2'), ("|-1", '-'), ("1|", '-')] {
            let mut editor = editor(
                KeyInputOptions {
                    char_type: KeyInputCharType::Number,
                    ..KeyInputOptions::new(10)
                },
                text,
            );
            type_text(
                &mut editor,
                &ch.to_string(),
                KeyInputEndCharaMode::Overwrite,
            );
            assert_text(&editor, text);
        }
    }

    #[test]
    fn 入力できない文字では選択範囲を消さない() {
        let options = KeyInputOptions {
            char_type: KeyInputCharType::Number,
            ..KeyInputOptions::new(10)
        };
        let mut editor = editor(options, "|-1.5");
        // `-`の前には入力できない。
        type_text(&mut editor, "3-.", KeyInputEndCharaMode::Overwrite);
        assert_text(&editor, "|-1.5");
        editor.set_select(Some((0, 4)));
        type_text(&mut editor, "a", KeyInputEndCharaMode::Overwrite);
        assert_eq!(editor.select(), Some((0, 4)));
        // 置き換えると残らない`-`と`.`は、もう一度入力できる。
        type_text(&mut editor, "-.7", KeyInputEndCharaMode::Overwrite);
        assert_text(&editor, "-.7|");
    }

    #[test]
    fn 文字の種類によらず改行できる() {
        for char_type in [
            KeyInputCharType::All,
            KeyInputCharType::SingleByte,
            KeyInputCharType::DoubleByte,
        ] {
            let options = KeyInputOptions {
                char_type,
                enable_new_line: true,
                ..KeyInputOptions::new(2)
            };
            let mut editor = Editor::new(options);
            assert_eq!(press(&mut editor, CtrlCode::Enter, NONE), Action::None);
            assert_text(&editor, "\n|");
        }
    }

    #[test]
    fn 異体字の番号は前の文字と合わせて1文字とみなす() {
        let mut editor = editor(KeyInputOptions::new(2), "a葛|");
        let text = format!("{VS}");
        for mode in [
            KeyInputEndCharaMode::NotChange,
            KeyInputEndCharaMode::Overwrite,
        ] {
            // 2つ目の番号は捨てる。
            type_text(&mut editor, &text, mode);
            assert_text(&editor, &format!("a葛{VS}|"));
        }
        press(&mut editor, CtrlCode::Left, NONE);
        assert_text(&editor, &format!("a|葛{VS}"));
        press(&mut editor, CtrlCode::Right, NONE);
        press(&mut editor, CtrlCode::Backspace, NONE);
        assert_text(&editor, "a|");
        press(&mut editor, CtrlCode::Left, NONE);
        type_text(&mut editor, &text, KeyInputEndCharaMode::Overwrite);
        assert_text(&editor, "|a");
    }

    #[test]
    fn 消した後に前後の文字がつながっても位置は文字の境目にある() {
        // 先頭の番号だけの文字が、「b」を消すと「葛」とつながる。
        let mut editor = editor(KeyInputOptions::new(10), "葛b|");
        editor.set_text(&format!("葛b{VS}{VS}"));
        // 「葛」、「b」と番号、番号の3文字。
        editor.set_cursor(3);
        editor.set_draw_start(3);
        press(&mut editor, CtrlCode::Delete, NONE);
        assert_eq!(editor.text(), format!("葛{VS}"));
        assert_eq!((editor.cursor(), editor.draw_start()), (0, 0));
    }

    #[test]
    fn 前後の文字を消す() {
        let mut editor = editor(KeyInputOptions::new(10), "aあ|😀b");
        press(&mut editor, CtrlCode::Delete, NONE);
        assert_text(&editor, "aあ|b");
        press(&mut editor, CtrlCode::Backspace, NONE);
        assert_text(&editor, "a|b");
        press(&mut editor, CtrlCode::Delete, NONE);
        press(&mut editor, CtrlCode::Delete, NONE);
        assert_text(&editor, "a|");
        press(&mut editor, CtrlCode::Backspace, NONE);
        press(&mut editor, CtrlCode::Backspace, NONE);
        assert_text(&editor, "|");
    }

    #[test]
    fn 選択範囲を消す() {
        for code in [CtrlCode::Delete, CtrlCode::Backspace] {
            let mut editor = editor(KeyInputOptions::new(10), "abcd|");
            editor.set_select(Some((3, 1)));
            press(&mut editor, code, NONE);
            assert_text(&editor, "a|d");
            assert_eq!(editor.select(), None);
        }
    }

    #[test]
    fn 左右に動く() {
        let mut editor = editor(KeyInputOptions::new(10), "a😀|");
        press(&mut editor, CtrlCode::Right, NONE);
        assert_text(&editor, "a😀|");
        press(&mut editor, CtrlCode::Left, NONE);
        assert_text(&editor, "a|😀");
        press(&mut editor, CtrlCode::Left, NONE);
        press(&mut editor, CtrlCode::Left, NONE);
        assert_text(&editor, "|a😀");
        press(&mut editor, CtrlCode::Right, NONE);
        assert_text(&editor, "a|😀");
    }

    #[test]
    fn shiftキーを押しながら動くと選択する() {
        let mut editor = editor(KeyInputOptions::new(10), "ab|cd");
        press(&mut editor, CtrlCode::Left, SHIFT);
        assert_eq!(editor.select(), Some((2, 1)));
        press(&mut editor, CtrlCode::Left, SHIFT);
        assert_eq!(editor.select(), Some((2, 0)));
        // 始めた位置に戻ると、選択範囲がなくなる。
        press(&mut editor, CtrlCode::Right, SHIFT);
        press(&mut editor, CtrlCode::Right, SHIFT);
        assert_eq!(editor.select(), None);
        press(&mut editor, CtrlCode::Right, SHIFT);
        assert_eq!(editor.select(), Some((2, 3)));
        assert_text(&editor, "abc|d");
        press(&mut editor, CtrlCode::End, SHIFT);
        assert_eq!(editor.select(), Some((2, 4)));
        press(&mut editor, CtrlCode::Home, SHIFT);
        assert_eq!(editor.select(), Some((2, 0)));
        // 動けないときも、Shiftキーを押していなければ選択をやめる。
        press(&mut editor, CtrlCode::Left, NONE);
        assert_eq!(editor.select(), None);
        assert_text(&editor, "|abcd");
    }

    #[test]
    fn 行の両端へ動く() {
        let mut editor = multi_line("ab\ncd|e\nf");
        press(&mut editor, CtrlCode::Home, NONE);
        assert_text(&editor, "ab\n|cde\nf");
        press(&mut editor, CtrlCode::Home, NONE);
        assert_text(&editor, "ab\n|cde\nf");
        press(&mut editor, CtrlCode::End, NONE);
        assert_text(&editor, "ab\ncde|\nf");
        press(&mut editor, CtrlCode::End, NONE);
        assert_text(&editor, "ab\ncde|\nf");
        press(&mut editor, CtrlCode::Home, CTRL);
        assert_text(&editor, "|ab\ncde\nf");
        assert_eq!(editor.select(), None);
        press(&mut editor, CtrlCode::End, CTRL_SHIFT);
        assert_text(&editor, "ab\ncde\nf|");
        assert_eq!(editor.select(), Some((0, 8)));
        press(&mut editor, CtrlCode::Home, CTRL_SHIFT);
        assert_eq!(editor.select(), None);
        press(&mut editor, CtrlCode::End, CTRL);
        assert_text(&editor, "ab\ncde\nf|");
    }

    #[test]
    fn 上下の行の同じ文字数の位置へ動く() {
        let mut editor = multi_line("あ😀c\nd\n\nef|g");
        for expected in [
            "あ😀c\nd\n|\nefg",
            "あ😀c\n|d\n\nefg",
            "|あ😀c\nd\n\nefg",
            "|あ😀c\nd\n\nefg",
        ] {
            press(&mut editor, CtrlCode::Up, NONE);
            assert_text(&editor, expected);
        }
        editor.set_cursor(7);
        for expected in [
            "あ😀c\nd|\n\nefg",
            "あ😀c\nd\n|\nefg",
            "あ😀c\nd\n\n|efg",
            "あ😀c\nd\n\n|efg",
        ] {
            press(&mut editor, CtrlCode::Down, NONE);
            assert_text(&editor, expected);
        }

        let mut editor = multi_line("あ😀c\nde|");
        press(&mut editor, CtrlCode::Up, SHIFT);
        assert_text(&editor, "あ😀|c\nde");
        assert_eq!(editor.select(), Some((11, 7)));
        press(&mut editor, CtrlCode::Down, SHIFT);
        assert_text(&editor, "あ😀c\nde|");
        assert_eq!(editor.select(), None);
        // バイト数やUTF-16の単位の数ではなく、文字数で数える。
        for (text, code, expected) in [
            ("あい|\nabcd", CtrlCode::Down, "あい\nab|cd"),
            ("abcd\n😀い|", CtrlCode::Up, "ab|cd\n😀い"),
        ] {
            let mut editor = multi_line(text);
            press(&mut editor, code, NONE);
            assert_text(&editor, expected);
        }
        let mut editor = multi_line("あ😀c\nde|");
        // 最後の行では動かず、選択範囲も変わらない。
        editor.set_select(Some((9, 11)));
        press(&mut editor, CtrlCode::Down, SHIFT);
        assert_eq!(editor.select(), Some((9, 11)));
        press(&mut editor, CtrlCode::Down, NONE);
        assert_eq!(editor.select(), None);
    }

    #[test]
    fn 行を戻ると描き始める位置を行の先頭にする() {
        let text = "abc\ndef|";
        for code in [CtrlCode::Up, CtrlCode::Left, CtrlCode::Backspace] {
            let mut editor = multi_line(text);
            editor.set_draw_start(6);
            if code != CtrlCode::Up {
                editor.set_cursor(4);
            }
            press(&mut editor, code, NONE);
            assert_eq!(editor.draw_start(), 0, "{code:?}");
        }
        // 描き始める位置が行の先頭より前なら、進めない。
        let mut editor = multi_line("a\nb\nc|");
        editor.set_draw_start(1);
        press(&mut editor, CtrlCode::Up, NONE);
        assert_text(&editor, "a\nb|\nc");
        assert_eq!(editor.draw_start(), 1);
        // 同じ行の中で動くときは変えない。
        let mut editor = multi_line(text);
        editor.set_draw_start(6);
        press(&mut editor, CtrlCode::Left, NONE);
        assert_eq!(editor.draw_start(), 6);
        press(&mut editor, CtrlCode::Backspace, NONE);
        assert_text(&editor, "abc\nd|f");
        assert_eq!(editor.draw_start(), 6);
    }

    #[test]
    fn 全体を選択する() {
        let mut editor = editor(KeyInputOptions::new(10), "a|bc");
        press(&mut editor, CtrlCode::SelectAll, CTRL);
        assert_text(&editor, "abc|");
        assert_eq!(editor.select(), Some((0, 3)));
        editor.set_text("");
        press(&mut editor, CtrlCode::SelectAll, CTRL);
        assert_eq!(editor.select(), None);
    }

    #[test]
    fn 選択範囲をクリップボードへ渡す() {
        let mut editor = editor(KeyInputOptions::new(10), "abあd|");
        for code in [CtrlCode::Copy, CtrlCode::Cut] {
            assert_eq!(press(&mut editor, code, CTRL), Action::None);
        }
        editor.set_select(Some((5, 1)));
        let text = "bあ".to_owned();
        assert_eq!(
            press(&mut editor, CtrlCode::Copy, CTRL),
            Action::Copy(text.clone())
        );
        for (code, modifiers) in [(CtrlCode::Cut, CTRL), (CtrlCode::Delete, SHIFT)] {
            assert_eq!(
                press(&mut editor, code, modifiers),
                Action::Cut(text.clone())
            );
        }
        // 消すのは、クリップボードに格納できた後。
        assert_text(&editor, "abあd|");
        assert!(editor.delete_selection());
        assert_text(&editor, "a|d");
        assert!(!editor.delete_selection());
        assert_eq!(press(&mut editor, CtrlCode::Paste, CTRL), Action::Paste);
        // 選択範囲がなければ、Shiftキーを押していてもカーソルの後の文字を消す。
        assert_eq!(press(&mut editor, CtrlCode::Delete, SHIFT), Action::None);
        assert_text(&editor, "a|");
    }

    #[test]
    fn 文字列を貼り付ける() {
        let mode = KeyInputEndCharaMode::Overwrite;
        let mut editor = multi_line("x|y");
        editor.paste("a\r\nb\nc\rd\t\u{0}\n\n", mode);
        assert_text(&editor, "xa\nb\nc\nd\n\n|y");

        let mut editor = self::editor(KeyInputOptions::new(4), "xyz|");
        editor.set_select(Some((1, 2)));
        editor.paste("a\r\nb😀\n", mode);
        assert_text(&editor, "xab😀|");
        editor.paste("cd", KeyInputEndCharaMode::NotChange);
        assert_text(&editor, "xab😀|");
        editor.paste("", mode);
        assert_text(&editor, "xab😀|");
    }

    #[test]
    fn 入力を終えるキーを知らせる() {
        let mut editor = editor(KeyInputOptions::new(4), "a|");
        assert_eq!(press(&mut editor, CtrlCode::Enter, NONE), Action::End);
        assert_eq!(press(&mut editor, CtrlCode::Esc, NONE), Action::None);
        let options = KeyInputOptions {
            cancel_valid: true,
            ..KeyInputOptions::new(4)
        };
        let mut editor = Editor::new(options);
        assert_eq!(press(&mut editor, CtrlCode::Esc, NONE), Action::Cancel);
    }

    #[test]
    fn 使わないキーは無視する() {
        let mut editor = editor(KeyInputOptions::new(10), "ab|c");
        editor.set_select(Some((0, 2)));
        for code in [CtrlCode::Tab, CtrlCode::PageUp, CtrlCode::PageDown] {
            assert_eq!(press(&mut editor, code, NONE), Action::None);
            assert_text(&editor, "ab|c");
            assert_eq!(editor.select(), Some((0, 2)));
        }
    }

    #[test]
    fn 文字列を設定する() {
        let mut editor = editor(KeyInputOptions::new(3), "abc|");
        editor.set_select(Some((0, 1)));
        editor.set_draw_start(3);
        editor.set_text("あ😀");
        assert_text(&editor, "あ😀|");
        assert_eq!(editor.select(), None);
        assert_eq!(editor.draw_start(), 3);
        editor.set_text("xy");
        assert_eq!(editor.draw_start(), 2);
        editor.set_text(&format!("葛{VS}い\nう"));
        assert_text(&editor, &format!("葛{VS}い\n|"));
    }

    #[test]
    fn 文字列を数値にする() {
        for (text, expected) in [
            ("12", 12.0),
            ("-3", -3.0),
            ("1.25", 1.25),
            ("-.5", -0.5),
            ("7.", 7.0),
        ] {
            assert_eq!(parse_number(text), Some(expected), "{text}");
        }
        for text in [
            "", "-", ".", "-.", "1a", "1e5", "inf", "nan", "+1", " 1", "1-2",
        ] {
            assert_eq!(parse_number(text), None, "{text}");
        }
    }
}
