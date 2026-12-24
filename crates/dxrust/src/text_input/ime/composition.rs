//! IMEから得た値の変換。OSの関数は呼ばない。
//!
//! IMEは、位置をUTF-16の単位で表す。ここで、UTF-8の文字列とそのバイト位置に変える。

use std::ops::Range;

use windows::Win32::UI::Input::Ime::{
    ATTR_INPUT,
    ATTR_TARGET_CONVERTED,
    ATTR_TARGET_NOTCONVERTED,
    IME_CMODE_FULLSHAPE,
    IME_CMODE_KATAKANA,
    IME_CMODE_NATIVE,
    IME_CONVERSION_MODE,
};

/// IMEの入力モードです。[`Dx::ime_input_mode_str`](crate::Dx::ime_input_mode_str)が返します。
///
/// 日本語のIMEのモードを表します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImeInputMode {
    /// 全角ひらがな。
    Hiragana,
    /// 全角カタカナ。
    FullKatakana,
    /// 半角カタカナ。
    HalfKatakana,
    /// 全角英数。
    FullAlphanumeric,
    /// 半角英数。
    HalfAlphanumeric,
}

impl ImeInputMode {
    pub(super) fn new(mode: IME_CONVERSION_MODE) -> Self {
        let is_native = mode.contains(IME_CMODE_NATIVE);
        let is_full = mode.contains(IME_CMODE_FULLSHAPE);
        // `IME_CMODE_KATAKANA`は`IME_CMODE_NATIVE`を含まない。
        let is_katakana = mode.contains(IME_CMODE_KATAKANA);
        match (is_native, is_full, is_katakana) {
            (true, true, true) => Self::FullKatakana,
            (true, false, true) => Self::HalfKatakana,
            (true, true, false) => Self::Hiragana,
            (false, true, _) => Self::FullAlphanumeric,
            _ => Self::HalfAlphanumeric,
        }
    }

    /// 「全角ひらがな」などの、表示に使う名前を返します。
    pub const fn name(self) -> &'static str {
        match self {
            Self::Hiragana => "全角ひらがな",
            Self::FullKatakana => "全角カタカナ",
            Self::HalfKatakana => "半角カタカナ",
            Self::FullAlphanumeric => "全角英数",
            Self::HalfAlphanumeric => "半角英数",
        }
    }
}

/// IMEで入力中の情報です。[`Dx::ime_input_data`](crate::Dx::ime_input_data)が返します。
#[derive(Debug, Clone, PartialEq, Eq)]
#[doc(alias = "IMEINPUTDATA")]
pub struct ImeInputData {
    /// 入力中の文字列。
    pub input_string: String,
    /// カーソルの位置。`input_string`の中のバイト位置です。
    pub cursor_position: usize,
    /// 文節ごとの、`input_string`の中の範囲(バイト位置)。文節がなければ空です。
    #[doc(alias = "IMEINPUTCLAUSEDATA")]
    pub clauses: Vec<Range<usize>>,
    /// カーソルの位置から始まる文節の、`clauses`の中の番号。なければ`None`です。
    pub select_clause: Option<usize>,
    /// 変換候補。候補を表示していないときは空です。
    pub candidates: Vec<String>,
    /// 選んでいる候補の、`candidates`の中の番号。候補がなければ`None`です。
    pub select_candidate: Option<usize>,
    /// すべての文字を変換しているか。
    pub convert: bool,
}

/// IMMから得た、入力中の文字列の情報。
#[derive(Debug, Clone, Default)]
pub(crate) struct RawComposition {
    pub(crate) text: Vec<u16>,
    /// カーソルの位置。
    pub(crate) cursor: usize,
    /// 文節の境目。先頭の0と、末尾の`text`の長さを含む。
    pub(crate) clauses: Vec<u32>,
    /// `text`の1単位ごとの属性(`ATTR_…`)。
    pub(crate) attributes: Vec<u8>,
}

/// 入力中の文字列。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Composition {
    pub(crate) text: String,
    /// カーソルのバイト位置。
    pub(crate) cursor: usize,
    /// 文節ごとの範囲。
    pub(crate) clauses: Vec<Range<usize>>,
    /// 変換の対象の範囲。
    pub(crate) targets: Vec<Range<usize>>,
    /// すべての文字を変換しているか。
    pub(crate) converted: bool,
}

impl Composition {
    /// `raw`を変換する。範囲を超える位置は末尾とみなし、対になっていないサロゲートはU+FFFDにする。
    pub(crate) fn new(raw: &RawComposition) -> Self {
        let mut text = String::new();
        // `text`の1単位ごとの、文字の始まりのバイト位置。最後に、全体の長さを加える。
        let mut bytes = Vec::with_capacity(raw.text.len() + 1);
        for ch in char::decode_utf16(raw.text.iter().copied()) {
            let ch = ch.unwrap_or(char::REPLACEMENT_CHARACTER);
            bytes.extend(std::iter::repeat_n(text.len(), ch.len_utf16()));
            text.push(ch);
        }
        bytes.push(text.len());
        let byte = |unit: usize| bytes[unit.min(raw.text.len())];

        let clauses = raw
            .clauses
            .windows(2)
            .map(|pair| byte(pair[0] as usize)..byte(pair[1] as usize))
            .filter(|range| !range.is_empty())
            .collect();
        let mut targets: Vec<Range<usize>> = Vec::new();
        for (index, attribute) in raw.attributes.iter().enumerate().take(raw.text.len()) {
            if !matches!(
                u32::from(*attribute),
                ATTR_TARGET_CONVERTED | ATTR_TARGET_NOTCONVERTED
            ) {
                continue;
            }
            let range = byte(index)..byte(index + 1);
            match targets.last_mut() {
                Some(last) if last.end == range.start => last.end = range.end,
                _ if range.is_empty() => {}
                _ => targets.push(range),
            }
        }
        Self {
            cursor: byte(raw.cursor),
            clauses,
            targets,
            converted: !raw.attributes.is_empty()
                && raw
                    .attributes
                    .iter()
                    .all(|attribute| u32::from(*attribute) != ATTR_INPUT),
            text,
        }
    }

    /// `index`から始まる文字が、変換の対象か。
    pub(crate) fn is_target(&self, index: usize) -> bool {
        self.targets.iter().any(|range| range.contains(&index))
    }
}

/// 変換候補の一覧。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Candidates {
    pub(crate) list: Vec<String>,
    /// 選んでいる候補の番号。`list`が空でなければ、その範囲にある。
    pub(crate) selected: usize,
}

impl Candidates {
    /// `selected`が`list`の範囲になければ、選んでいないとみなし、0にする。
    pub(crate) fn new(list: Vec<String>, selected: usize) -> Self {
        let selected = if selected < list.len() { selected } else { 0 };
        Self { list, selected }
    }

    /// `CANDIDATELIST`を読む。範囲の外を指す候補は、空の文字列とみなす。
    pub(super) fn parse(data: &[u8]) -> Self {
        // `CANDIDATELIST`の、`dwCount`、`dwSelection`、`dwOffset`の位置。
        const COUNT: usize = 8;
        const SELECTION: usize = 12;
        const OFFSETS: usize = 24;

        let read = |offset: usize| {
            let bytes = data.get(offset..)?.first_chunk()?;
            Some(u32::from_le_bytes(*bytes) as usize)
        };
        let (Some(count), Some(selected)) = (read(COUNT), read(SELECTION)) else {
            return Self::default();
        };
        let list = (0..count)
            .map_while(|index| read(OFFSETS + index * 4))
            .map(|offset| {
                let units = data.get(offset..).unwrap_or_default().as_chunks().0;
                let units: Vec<u16> = units
                    .iter()
                    .map(|unit| u16::from_le_bytes(*unit))
                    .take_while(|unit| *unit != 0)
                    .collect();
                String::from_utf16_lossy(&units)
            })
            .collect();
        Self::new(list, selected)
    }

    /// `page_size`個ずつに分けたときの、選んでいる候補を含む部分の先頭の番号。
    pub(crate) fn page_start(&self, page_size: usize) -> usize {
        self.selected - self.selected % page_size.max(1)
    }
}

/// 再変換する範囲。UTF-16の単位で表す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Reconversion {
    /// IMEに渡す文字列。
    pub(super) text: Vec<u16>,
    /// `text`の中の、変換の対象にしたい範囲。
    pub(super) target: Range<usize>,
}

impl Reconversion {
    /// `select`があれば、その部分だけを渡す。なければ全体を渡し、カーソルより後を対象とする。カーソルが末尾にあれば、
    /// 全体を対象とする。IMEは、変換できる範囲に合わせて、対象を狭める。
    pub(super) fn new(text: &str, select: Option<Range<usize>>, cursor: usize) -> Self {
        match select {
            Some(range) => {
                let text: Vec<_> = text[range].encode_utf16().collect();
                let target = 0..text.len();
                Self { text, target }
            }
            None => {
                let start = text[..cursor].encode_utf16().count();
                let text: Vec<_> = text.encode_utf16().collect();
                let start = if start < text.len() { start } else { 0 };
                let target = start..text.len();
                Self { text, target }
            }
        }
    }
}

/// UTF-16の単位で表した範囲を、`text`のバイト位置にする。文字の途中なら、その文字の始まりにする。
pub(super) fn utf16_range(text: &str, range: Range<usize>) -> Range<usize> {
    let byte = |unit: usize| {
        let mut units = 0;
        text.char_indices()
            .find(|(_, ch)| {
                units += ch.len_utf16();
                units > unit
            })
            .map_or(text.len(), |(index, _)| index)
    };
    let start = byte(range.start);
    start..byte(range.end).max(start)
}

#[cfg(test)]
#[expect(
    clippy::single_range_in_vec_init,
    reason = "範囲を1つだけ持つ列を使うため"
)]
mod tests {
    use windows::Win32::UI::Input::Ime::{
        ATTR_CONVERTED,
        ATTR_FIXEDCONVERTED,
        ATTR_INPUT_ERROR,
        IME_CMODE_ALPHANUMERIC,
        IME_CMODE_ROMAN,
    };

    use super::*;

    fn raw(text: &str, cursor: usize, clauses: &[u32], attributes: &[u32]) -> RawComposition {
        RawComposition {
            text: text.encode_utf16().collect(),
            cursor,
            clauses: clauses.to_vec(),
            attributes: attributes.iter().map(|value| *value as u8).collect(),
        }
    }

    #[test]
    fn 位置をバイト位置に変える() {
        let (converted, target) = (ATTR_CONVERTED, ATTR_TARGET_CONVERTED);
        // 「今日」「は😀」「a」の3文節で、2つ目が変換の対象。
        let raw = raw(
            "今日は😀a",
            2,
            &[0, 2, 5, 6],
            &[converted, converted, target, target, target, converted],
        );
        let composition = Composition::new(&raw);
        assert_eq!(composition.text, "今日は😀a");
        assert_eq!(composition.cursor, 6);
        assert_eq!(composition.clauses, [0..6, 6..13, 13..14]);
        assert_eq!(composition.targets, [6..13]);
        assert!(composition.converted);
        assert!(!composition.is_target(3));
        assert!(composition.is_target(6));
        assert!(composition.is_target(9));
        assert!(!composition.is_target(13));
    }

    #[test]
    fn 変換しているかを調べる() {
        let converted =
            |attributes: &[u32]| Composition::new(&raw("あい", 0, &[], attributes)).converted;
        assert!(!converted(&[]));
        assert!(!converted(&[ATTR_INPUT, ATTR_INPUT]));
        assert!(!converted(&[ATTR_CONVERTED, ATTR_INPUT]));
        assert!(converted(&[ATTR_TARGET_NOTCONVERTED, ATTR_FIXEDCONVERTED]));
        assert!(converted(&[ATTR_INPUT_ERROR]));
    }

    #[test]
    fn 離れた変換の対象を分ける() {
        let targets =
            |attributes: &[u32]| Composition::new(&raw("abcd", 0, &[], attributes)).targets;
        let (input, target) = (ATTR_INPUT, ATTR_TARGET_CONVERTED);
        assert_eq!(targets(&[target, input, input, target]), [0..1, 3..4]);
        assert_eq!(targets(&[input, target, ATTR_TARGET_NOTCONVERTED]), [1..3]);
        assert_eq!(targets(&[target; 9]), [0..4]);
        assert_eq!(targets(&[input; 4]), []);
    }

    #[test]
    fn 不正な位置を範囲に収める() {
        let composition = Composition::new(&raw("あ", 9, &[0, 1, 1, 7, 3], &[]));
        assert_eq!(composition.cursor, 3);
        assert_eq!(composition.clauses, [0..3]);
        assert_eq!(
            Composition::new(&RawComposition::default()),
            Composition::default()
        );
        // サロゲートペアの途中は、その文字の始まりとみなす。
        let composition = Composition::new(&raw("a😀", 2, &[0, 2, 3], &[]));
        assert_eq!(composition.cursor, 1);
        assert_eq!(composition.clauses, [0..1, 1..5]);
        // 対になっていないサロゲート。
        let lone = RawComposition {
            text: vec![0xD83D, 0x61],
            cursor: 1,
            ..Default::default()
        };
        let composition = Composition::new(&lone);
        assert_eq!(composition.text, "\u{FFFD}a");
        assert_eq!(composition.cursor, 3);
    }

    /// `CANDIDATELIST`を組み立てる。
    fn candidate_list(count: u32, selection: u32, offsets: &[u32], texts: &str) -> Vec<u8> {
        let mut data = Vec::new();
        // dwSize、dwStyle、dwCount、dwSelection、dwPageStart、dwPageSize
        for value in [0, 1, count, selection, 0, 9].iter().chain(offsets) {
            data.extend(u32::to_le_bytes(*value));
        }
        data.extend(texts.encode_utf16().flat_map(u16::to_le_bytes));
        data
    }

    #[test]
    fn 候補の一覧を読む() {
        // 文字列は、24バイトのヘッダーと、4バイトの位置が3つの後から始まる。
        let data = candidate_list(3, 1, &[36, 42, 44], "漢字\0\0感じ\0");
        let candidates = Candidates::parse(&data);
        assert_eq!(candidates.list, ["漢字", "", "感じ"]);
        assert_eq!(candidates.selected, 1);
        assert_eq!(
            size_of::<windows::Win32::UI::Input::Ime::CANDIDATELIST>(),
            28
        );
    }

    #[test]
    fn 壊れた候補の一覧を読んでも範囲を超えない() {
        assert_eq!(Candidates::parse(&[]), Candidates::default());
        assert_eq!(Candidates::parse(&[0xFF; 15]), Candidates::default());
        assert_eq!(
            Candidates::parse(&candidate_list(0, 5, &[], "")),
            Candidates::default()
        );
        // 数と選択が範囲を超え、1つ目の位置はデータの外、2つ目は終端がない。
        let data = candidate_list(u32::MAX, u32::MAX, &[1000, 32], "あ");
        let candidates = Candidates::parse(&data);
        assert_eq!(candidates.list, ["", "あ"]);
        assert_eq!(candidates.selected, 0);
    }

    #[test]
    fn 選んでいる候補を含むページを求める() {
        let list = vec![String::new(); 12];
        for (selected, page_size, expected) in [
            (0, 5, 0),
            (4, 5, 0),
            (5, 5, 5),
            (11, 5, 10),
            (11, 1, 11),
            (3, 0, 3),
            // 範囲の外は、選んでいないとみなす。
            (12, 5, 0),
        ] {
            let candidates = Candidates::new(list.clone(), selected);
            assert_eq!(candidates.page_start(page_size), expected);
        }
    }

    #[test]
    fn 入力モードを調べる() {
        let (native, full, kana) = (IME_CMODE_NATIVE, IME_CMODE_FULLSHAPE, IME_CMODE_KATAKANA);
        for (mode, expected, name) in [
            (native | full, ImeInputMode::Hiragana, "全角ひらがな"),
            (
                native | full | kana,
                ImeInputMode::FullKatakana,
                "全角カタカナ",
            ),
            (native | kana, ImeInputMode::HalfKatakana, "半角カタカナ"),
            (full, ImeInputMode::FullAlphanumeric, "全角英数"),
            (full | kana, ImeInputMode::FullAlphanumeric, "全角英数"),
            (
                IME_CMODE_ALPHANUMERIC,
                ImeInputMode::HalfAlphanumeric,
                "半角英数",
            ),
            (native, ImeInputMode::HalfAlphanumeric, "半角英数"),
        ] {
            // ローマ字入力かどうかは関係しない。
            for mode in [mode, mode | IME_CMODE_ROMAN] {
                assert_eq!(ImeInputMode::new(mode), expected);
            }
            assert_eq!(expected.name(), name);
        }
    }

    #[test]
    fn 再変換する範囲を求める() {
        let text = "a😀漢字";
        assert_eq!(
            Reconversion::new(text, Some(5..8), 0),
            Reconversion {
                text: vec![0x6F22],
                target: 0..1,
            }
        );
        let whole = Reconversion::new(text, None, 8);
        assert_eq!(whole.text, text.encode_utf16().collect::<Vec<_>>());
        assert_eq!(whole.target, 4..5);
        assert_eq!(Reconversion::new(text, None, 11).target, 0..5);
        assert_eq!(Reconversion::new("", None, 0).target, 0..0);

        assert_eq!(utf16_range(text, 3..5), 5..11);
        assert_eq!(utf16_range(text, 0..1), 0..1);
        // 範囲の外と、サロゲートペアの途中と、逆の範囲。
        assert_eq!(utf16_range(text, 4..99), 8..11);
        assert_eq!(utf16_range(text, 2..3), 1..5);
        #[expect(clippy::reversed_empty_ranges, reason = "逆の範囲を渡すため")]
        let reversed = 3..1;
        assert_eq!(utf16_range(text, reversed), 5..5);
    }
}
