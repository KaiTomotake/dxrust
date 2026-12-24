//! 入力された文字を、取り出されるまで保管するバッファと、メッセージから文字への変換。

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY,
    VK_DELETE,
    VK_DOWN,
    VK_END,
    VK_HOME,
    VK_LEFT,
    VK_NEXT,
    VK_PRIOR,
    VK_RIGHT,
    VK_UP,
};

/// 保管する文字の数の上限。原典の`CHARBUFFER_SIZE`。
const CAPACITY: usize = 1024;

/// 文字の入力のうち、編集などの操作を表すものです。`CTRL_CODE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CtrlCode {
    /// BackSpaceキー。
    #[doc(alias = "CTRL_CODE_BS")]
    Backspace,
    /// Tabキー。
    #[doc(alias = "CTRL_CODE_TAB")]
    Tab,
    /// Enterキー。
    #[doc(alias = "CTRL_CODE_CR")]
    Enter,
    /// Escキー。
    #[doc(alias = "CTRL_CODE_ESC")]
    Esc,
    /// Deleteキー。
    #[doc(alias = "CTRL_CODE_DEL")]
    Delete,
    /// Ctrl+C。
    #[doc(alias = "CTRL_CODE_COPY")]
    Copy,
    /// Ctrl+X。
    #[doc(alias = "CTRL_CODE_CUT")]
    Cut,
    /// Ctrl+V。
    #[doc(alias = "CTRL_CODE_PASTE")]
    Paste,
    /// Ctrl+A。
    #[doc(alias = "CTRL_CODE_ALL")]
    SelectAll,
    /// ←キー。
    #[doc(alias = "CTRL_CODE_LEFT")]
    Left,
    /// →キー。
    #[doc(alias = "CTRL_CODE_RIGHT")]
    Right,
    /// ↑キー。
    #[doc(alias = "CTRL_CODE_UP")]
    Up,
    /// ↓キー。
    #[doc(alias = "CTRL_CODE_DOWN")]
    Down,
    /// Homeキー。
    #[doc(alias = "CTRL_CODE_HOME")]
    Home,
    /// Endキー。
    #[doc(alias = "CTRL_CODE_END")]
    End,
    /// PageUpキー。
    #[doc(alias = "CTRL_CODE_PAGE_UP")]
    PageUp,
    /// PageDownキー。
    #[doc(alias = "CTRL_CODE_PAGE_DOWN")]
    PageDown,
}

/// 入力された1文字です。[`Dx::input_char`](crate::Dx::input_char)などが返します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputChar {
    /// 文字。
    Char(char),
    /// 編集などの操作。`GetCtrlCodeCmp`で調べることに当たります。
    #[doc(alias = "GetCtrlCodeCmp")]
    Ctrl(CtrlCode),
}

impl From<CtrlCode> for InputChar {
    fn from(code: CtrlCode) -> Self {
        Self::Ctrl(code)
    }
}

impl From<char> for InputChar {
    /// BackSpace(U+0008)、タブ、改行(`\n`と`\r`)、Esc(U+001B)は[`InputChar::Ctrl`]に、ほかは[`InputChar::Char`]にします。
    fn from(ch: char) -> Self {
        match ch {
            '\u{8}' => Self::Ctrl(CtrlCode::Backspace),
            '\t' => Self::Ctrl(CtrlCode::Tab),
            '\n' | '\r' => Self::Ctrl(CtrlCode::Enter),
            '\u{1B}' => Self::Ctrl(CtrlCode::Esc),
            _ => Self::Char(ch),
        }
    }
}

/// `WM_CHAR`の文字コードを変換する。使わない制御文字なら`None`。
///
/// Ctrlキーと文字キーを同時に押すと、対応する制御文字が届く。
pub(super) fn from_wm_char(ch: char) -> Option<InputChar> {
    match ch {
        '\u{1}' => Some(CtrlCode::SelectAll.into()),
        '\u{3}' => Some(CtrlCode::Copy.into()),
        '\u{16}' => Some(CtrlCode::Paste.into()),
        '\u{18}' => Some(CtrlCode::Cut.into()),
        _ => match InputChar::from(ch) {
            InputChar::Char(ch) if ch.is_control() => None,
            input => Some(input),
        },
    }
}

/// 文字コードのないキーを、操作に変換する。
pub(super) fn from_virtual_key(key: VIRTUAL_KEY) -> Option<CtrlCode> {
    Some(match key {
        VK_DELETE => CtrlCode::Delete,
        VK_LEFT => CtrlCode::Left,
        VK_RIGHT => CtrlCode::Right,
        VK_UP => CtrlCode::Up,
        VK_DOWN => CtrlCode::Down,
        VK_HOME => CtrlCode::Home,
        VK_END => CtrlCode::End,
        VK_PRIOR => CtrlCode::PageUp,
        VK_NEXT => CtrlCode::PageDown,
        _ => return None,
    })
}

/// 入力したときに押されていた修飾キー。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Modifiers {
    pub(super) shift: bool,
    pub(super) ctrl: bool,
}

/// 保管している1文字。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stocked {
    pub(super) input: InputChar,
    pub(super) modifiers: Modifiers,
}

/// 古い順に並べた、入力された文字。
#[derive(Debug, Default)]
pub(super) struct CharBuffer(VecDeque<Stocked>);

impl CharBuffer {
    /// 文字を加える。いっぱいなら、加えずに`false`を返す。
    pub(super) fn push(&mut self, stocked: Stocked) -> bool {
        let has_space = self.0.len() < CAPACITY;
        if has_space {
            self.0.push_back(stocked);
        }
        has_space
    }

    pub(super) fn first(&self) -> Option<Stocked> {
        self.0.front().copied()
    }

    pub(super) fn pop(&mut self) -> Option<Stocked> {
        self.0.pop_front()
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}

/// 短い間隔で続けて届いた、同じ入力を取り除く。`T`は、入力を区別する値。
#[derive(Debug)]
pub(super) struct RepeatFilter<T>(Option<(T, Instant)>);

impl<T> Default for RepeatFilter<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: PartialEq> RepeatFilter<T> {
    /// `now`に届いた`value`を受け取るか。直前に受け取った値と同じで、間隔が`cancel_time`より短ければ受け取らない。
    pub(super) fn accepts(
        &mut self,
        value: T,
        now: Instant,
        cancel_time: Option<Duration>,
    ) -> bool {
        if let (Some((last, time)), Some(cancel_time)) = (&self.0, cancel_time)
            && *last == value
            && now.saturating_duration_since(*time) < cancel_time
        {
            return false;
        }
        self.0 = Some((value, now));
        true
    }
}

/// 1単位ずつ届くUTF-16を、文字にする。
#[derive(Debug, Default)]
pub(super) struct SurrogateDecoder(Option<u16>);

impl SurrogateDecoder {
    /// 次の1単位を渡し、文字ができれば返す。対になっていないサロゲートは捨てる。
    pub(super) fn push(&mut self, unit: u16) -> Option<char> {
        let high = self.0.take();
        if (0xD800..0xDC00).contains(&unit) {
            self.0 = Some(unit);
            return None;
        }
        let units = [high.unwrap_or_default(), unit];
        let start = usize::from(!(high.is_some() && (0xDC00..0xE000).contains(&unit)));
        char::decode_utf16(units[start..].iter().copied())
            .next()?
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_BACK, VK_RETURN};

    use super::*;

    fn stocked(input: impl Into<InputChar>) -> Stocked {
        Stocked {
            input: input.into(),
            modifiers: Modifiers::default(),
        }
    }

    #[test]
    fn 文字メッセージの制御文字を操作に変換する() {
        // CTRL_CODE_…の値。改行(10)は、CTRL_CODE_CRとみなす。
        for (code, expected) in [
            (0x08, CtrlCode::Backspace),
            (0x09, CtrlCode::Tab),
            (0x0A, CtrlCode::Enter),
            (0x0D, CtrlCode::Enter),
            (0x03, CtrlCode::Copy),
            (0x16, CtrlCode::Paste),
            (0x18, CtrlCode::Cut),
            (0x01, CtrlCode::SelectAll),
            (0x1B, CtrlCode::Esc),
        ] {
            let ch = char::from(code);
            assert_eq!(from_wm_char(ch), Some(expected.into()), "{code:#x}");
        }
        let ignored = (0x00..0x20).filter(|code| from_wm_char(char::from(*code)).is_none());
        assert_eq!(ignored.count(), 0x20 - 9);
        // Ctrl+BackSpaceと、U+0080からU+009Fの制御文字。
        assert_eq!(from_wm_char('\u{7F}'), None);
        assert_eq!(from_wm_char('\u{85}'), None);
        for ch in [' ', '~', '\u{A0}', 'あ', '😀'] {
            assert_eq!(from_wm_char(ch), Some(InputChar::Char(ch)));
        }
    }

    #[test]
    fn 文字から入力を作る() {
        for (ch, code) in [
            ('\u{8}', CtrlCode::Backspace),
            ('\t', CtrlCode::Tab),
            ('\n', CtrlCode::Enter),
            ('\r', CtrlCode::Enter),
            ('\u{1B}', CtrlCode::Esc),
        ] {
            assert_eq!(InputChar::from(ch), InputChar::Ctrl(code));
        }
        for ch in ['\u{1}', '\u{3}', 'a', '漢'] {
            assert_eq!(InputChar::from(ch), InputChar::Char(ch));
        }
    }

    #[test]
    fn 文字コードのないキーを操作に変換する() {
        for (key, code) in [
            (VK_DELETE, CtrlCode::Delete),
            (VK_LEFT, CtrlCode::Left),
            (VK_RIGHT, CtrlCode::Right),
            (VK_UP, CtrlCode::Up),
            (VK_DOWN, CtrlCode::Down),
            (VK_HOME, CtrlCode::Home),
            (VK_END, CtrlCode::End),
            (VK_PRIOR, CtrlCode::PageUp),
            (VK_NEXT, CtrlCode::PageDown),
        ] {
            assert_eq!(from_virtual_key(key), Some(code));
        }
        // 文字コードのあるキーは、`WM_CHAR`で受け取る。
        for key in [VK_A, VK_BACK, VK_RETURN] {
            assert_eq!(from_virtual_key(key), None);
        }
    }

    #[test]
    fn 古い順に取り出す() {
        let mut buffer = CharBuffer::default();
        assert_eq!(buffer.pop(), None);
        assert!(buffer.push(stocked('a')));
        assert!(buffer.push(stocked(CtrlCode::Left)));
        assert_eq!(buffer.first(), Some(stocked('a')));
        assert_eq!(buffer.pop(), Some(stocked('a')));
        assert_eq!(buffer.pop(), Some(stocked(CtrlCode::Left)));
        assert_eq!(buffer.first(), None);
    }

    #[test]
    fn 上限を超えた文字は加えない() {
        let mut buffer = CharBuffer::default();
        for _ in 0..1024 {
            assert!(buffer.push(stocked('a')));
        }
        assert!(!buffer.push(stocked('b')));
        assert_eq!(buffer.pop(), Some(stocked('a')));
        assert!(buffer.push(stocked('c')));
        assert!(!buffer.push(stocked('d')));
        assert_eq!(buffer.0.back(), Some(&stocked('c')));
        buffer.clear();
        assert_eq!(buffer.first(), None);
    }

    #[test]
    fn 短い間隔の同じ入力を取り除く() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let limit = Some(Duration::from_millis(40));
        let mut filter = RepeatFilter::default();
        assert!(filter.accepts('a', at(0), limit));
        assert!(!filter.accepts('a', at(39), limit));
        // 取り除いた入力からは数えない。
        assert!(filter.accepts('a', at(40), limit));
        assert!(!filter.accepts('a', at(79), limit));
        assert!(filter.accepts('b', at(79), limit));
        assert!(filter.accepts('a', at(79), limit));
        assert!(filter.accepts('a', at(79), Some(Duration::ZERO)));
        assert!(filter.accepts('a', at(79), None));
        // 取り除かない設定の間も、最後の入力として覚える。
        assert!(!filter.accepts('a', at(80), limit));
    }

    #[test]
    fn サロゲートペアを1文字にする() {
        let mut decoder = SurrogateDecoder::default();
        assert_eq!(decoder.push(0x61), Some('a'));
        assert_eq!(decoder.push(0xD83D), None);
        assert_eq!(decoder.push(0xDE00), Some('😀'));
        assert_eq!(decoder.push(0x3042), Some('あ'));
        // 範囲の両端。
        for (units, expected) in [
            ([0xD800, 0xDC00], '\u{10000}'),
            ([0xDBFF, 0xDFFF], '\u{10FFFF}'),
        ] {
            assert_eq!(units.map(|unit| decoder.push(unit)), [None, Some(expected)]);
        }
    }

    #[test]
    fn 対になっていないサロゲートを捨てる() {
        let mut decoder = SurrogateDecoder::default();
        assert_eq!(decoder.push(0xDE00), None);
        assert_eq!(decoder.push(0xD83D), None);
        assert_eq!(decoder.push(0x61), Some('a'));
        assert_eq!(decoder.push(0xD83D), None);
        assert_eq!(decoder.push(0xD83D), None);
        assert_eq!(decoder.push(0xDE00), Some('😀'));
        assert_eq!(decoder.push(0xDE00), None);
    }
}
