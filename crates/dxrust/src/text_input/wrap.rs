//! 描く範囲の右端で折り返す文字列と矩形の、位置の計算。OSに依存しない。

use dxrust_core::Rect;

use super::letter::letter_indices;

/// 描く範囲の右端で、文字列を折り返す方法です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ObtainsStringClip {
    /// 右端をはみ出す文字の残りを、次の行の左端に描きます。`DrawObtainsString`に当たります。
    #[default]
    None,
    /// 右端をはみ出す文字を、次の行の、描き始めたX座標に描きます。`DrawObtainsString_CharClip`に当たります。
    Char,
    /// 右端をはみ出す単語を、次の行の、描き始めたX座標に描きます。`DrawObtainsString_WordClip`に当たります。
    ///
    /// 空白、タブ、改行と、U+1000より後の文字(かなや漢字など)の前後で、単語を区切ります。
    /// 右端をはみ出す空白とタブは描きません。1行に収まらない単語は、右端をはみ出します。
    Word,
}

/// 折り返しの設定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Wrap {
    /// 描き始める位置。
    x: i64,
    y: i64,
    line_count: usize,
    /// 行の間隔。
    add_y: i64,
    left: i64,
    right: i64,
    clip: ObtainsStringClip,
}

/// 置かれた1文字。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Placed<'a> {
    /// 文字列の中での、始まりのバイト位置。
    pub(super) index: usize,
    pub(super) letter: &'a str,
    pub(super) x: i64,
    pub(super) y: i64,
    pub(super) width: i64,
}

/// 文字列の終わりの位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct WrapEnd {
    pub(super) x: i64,
    pub(super) y: i64,
    pub(super) line_count: usize,
}

impl Wrap {
    /// `area`の中に、`(x, y)`から描く。`area`の左や上なら範囲の端から、右なら次の行から始める。
    ///
    /// `area`の幅か高さが0以下なら`None`。`add_y`は1以上でなければならない。
    pub(super) fn new(
        (x, y): (i32, i32),
        add_y: i64,
        area: Rect,
        clip: ObtainsStringClip,
    ) -> Option<Self> {
        if area.is_empty() {
            return None;
        }
        let [left, top, right] = [area.left, area.top, area.right].map(i64::from);
        let x = i64::from(x).max(left);
        // 右端は、描く範囲とみなす。
        let width = right - left;
        let lines = div_ceil((x - right).max(0), width);
        Some(Self {
            x: x - lines * width,
            y: i64::from(y).max(top) + lines * add_y,
            line_count: usize::try_from(lines + 1).unwrap_or(usize::MAX),
            add_y,
            left,
            right,
            clip,
        })
    }

    pub(super) fn x(&self) -> i64 {
        self.x
    }

    pub(super) fn y(&self) -> i64 {
        self.y
    }

    /// `text`の文字を順に並べ、`place`に渡す。`measure`は、1文字の幅を返す。改行は`place`に渡さない。
    ///
    /// [`ObtainsStringClip::None`]では、行をまたぐ文字を、行ごとに渡す。
    pub(super) fn arrange<'a, E>(
        &self,
        text: &'a str,
        mut measure: impl FnMut(&str) -> Result<i64, E>,
        mut place: impl FnMut(Placed<'a>) -> Result<(), E>,
    ) -> Result<WrapEnd, E> {
        let mut end = WrapEnd {
            x: self.x,
            y: self.y,
            line_count: self.line_count,
        };
        let new_line = |end: &mut WrapEnd, x| {
            end.x = x;
            end.y += self.add_y;
            end.line_count = end.line_count.saturating_add(1);
        };
        // 折り返すかを確かめた単語の、終わりの位置。
        let mut checked = 0;
        for (index, letter) in letter_indices(text) {
            if letter == "\n" {
                new_line(&mut end, self.x);
                continue;
            }
            let width = measure(letter)?;
            let placed = |end: &WrapEnd| Placed {
                index,
                letter,
                x: end.x,
                y: end.y,
                width,
            };
            match self.clip {
                ObtainsStringClip::None => {
                    place(placed(&end))?;
                    while end.x + width > self.right {
                        // はみ出した分だけ左から始めると、残りの部分が左端に来る。
                        let x = self.left - (self.right - end.x);
                        new_line(&mut end, x);
                        place(placed(&end))?;
                    }
                }
                ObtainsStringClip::Char => {
                    if end.x + width > self.right && end.x > self.x {
                        new_line(&mut end, self.x);
                    }
                    place(placed(&end))?;
                }
                ObtainsStringClip::Word => {
                    if index >= checked {
                        let mut word_width = width;
                        let start = index + letter.len();
                        checked = start;
                        if joins_word(letter) {
                            for (offset, letter) in letter_indices(&text[start..])
                                .take_while(|(_, letter)| joins_word(letter))
                            {
                                word_width += measure(letter)?;
                                checked = start + offset + letter.len();
                            }
                        }
                        if end.x + word_width > self.right && end.x > self.x {
                            new_line(&mut end, self.x);
                            if matches!(letter, " " | "\t") {
                                continue;
                            }
                        }
                    }
                    place(placed(&end))?;
                }
            }
            end.x += width;
        }
        Ok(end)
    }

    /// `(x, y)`から描く幅`width`の矩形を、描く範囲の右端で折り返す。各行に描く矩形の左上の位置を返す。
    ///
    /// どの行でも、同じ大きさの矩形を描けばよい。
    pub(super) fn arrange_box(&self, width: i64) -> impl Iterator<Item = (i64, i64)> {
        let area_width = self.right - self.left;
        let overflow = (self.x + width - self.right).max(0);
        let lines = div_ceil(overflow, area_width);
        let (x, y, add_y) = (self.x, self.y, self.add_y);
        (0..=lines).map(move |line| (x - line * area_width, y + line * add_y))
    }
}

/// 次の文字と合わせて、1つの単語になる文字か。
fn joins_word(letter: &str) -> bool {
    letter
        .chars()
        .next()
        .is_some_and(|ch| !matches!(ch, ' ' | '\t' | '\r' | '\n') && ch <= '\u{1000}')
}

/// 0以上の`value`を正の`divisor`で割り、切り上げる。
fn div_ceil(value: i64, divisor: i64) -> i64 {
    (value + divisor - 1) / divisor
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use super::*;

    /// 英字は10、ほかは20の幅とする。
    fn width(letter: &str) -> Result<i64, Infallible> {
        Ok(if letter.is_ascii() { 10 } else { 20 })
    }

    fn wrap(position: (i32, i32), area: Rect, clip: ObtainsStringClip) -> Wrap {
        Wrap::new(position, 12, area, clip).unwrap()
    }

    /// 文字と、そのX座標とY座標。
    type Placed = (String, i64, i64);

    /// 並べた文字を、位置とともに返す。
    fn arrange(wrap: &Wrap, text: &str) -> (Vec<Placed>, (i64, i64, usize)) {
        let mut placed = Vec::new();
        let Ok(end) = wrap.arrange(text, width, |letter| {
            assert!(text[letter.index..].starts_with(letter.letter));
            assert_eq!(Ok(letter.width), width(letter.letter));
            placed.push((letter.letter.to_owned(), letter.x, letter.y));
            Ok(())
        });
        (placed, (end.x, end.y, end.line_count))
    }

    /// 行ごとに、最初の文字の位置と、文字列を返す。
    fn lines(wrap: &Wrap, text: &str) -> Vec<(i64, i64, String)> {
        let mut lines: Vec<(i64, i64, String)> = Vec::new();
        for (letter, x, y) in arrange(wrap, text).0 {
            match lines.last_mut() {
                Some(line) if line.1 == y => line.2.push_str(&letter),
                _ => lines.push((x, y, letter)),
            }
        }
        lines
    }

    const AREA: Rect = Rect::new(100, 50, 150, 200);

    #[test]
    fn 範囲に収まる文字列は1行に並べる() {
        for clip in [
            ObtainsStringClip::None,
            ObtainsStringClip::Char,
            ObtainsStringClip::Word,
        ] {
            let wrap = wrap((110, 60), AREA, clip);
            // 右端にちょうど接する文字は、折り返さない。
            let (placed, end) = arrange(&wrap, "abあ");
            assert_eq!(
                placed,
                [
                    ("a".to_owned(), 110, 60),
                    ("b".to_owned(), 120, 60),
                    ("あ".to_owned(), 130, 60),
                ]
            );
            assert_eq!(end, (150, 60, 1), "{clip:?}");
            assert_eq!(arrange(&wrap, ""), (vec![], (110, 60, 1)));
        }
    }

    #[test]
    fn 範囲の外から始めない() {
        let clip = ObtainsStringClip::Char;
        let end = |x, y| arrange(&wrap((x, y), AREA, clip), "").1;
        assert_eq!(end(90, 40), (100, 50, 1));
        assert_eq!(end(100, 210), (100, 210, 1));
        // 右端からは始め、それを超えたら次の行に進む。
        assert_eq!(end(150, 50), (150, 50, 1));
        assert_eq!(end(151, 50), (101, 62, 2));
        assert_eq!(end(200, 50), (150, 62, 2));
        assert_eq!(end(201, 50), (101, 74, 3));
        assert_eq!(Wrap::new((0, 0), 12, Rect::new(0, 0, 0, 10), clip), None);
        assert_eq!(Wrap::new((0, 0), 12, Rect::new(0, 0, 10, 0), clip), None);
        // 最も離れた座標でも、計算があふれない。
        let area = Rect::new(0, 0, 1, 1);
        let wrap = Wrap::new((i32::MAX, i32::MAX), i64::from(i32::MAX), area, clip).unwrap();
        assert_eq!(wrap.x, 1);
    }

    #[test]
    fn 改行で最初のx座標に戻る() {
        for clip in [
            ObtainsStringClip::None,
            ObtainsStringClip::Char,
            ObtainsStringClip::Word,
        ] {
            let wrap = wrap((120, 60), AREA, clip);
            let expected = [(120, 60, "a".to_owned()), (120, 84, "bc".to_owned())];
            assert_eq!(lines(&wrap, "a\n\nbc"), expected);
            assert_eq!(arrange(&wrap, "a\n\nbc").1, (140, 84, 3));
            assert_eq!(arrange(&wrap, "a\n").1, (120, 72, 2));
        }
    }

    #[test]
    fn はみ出す文字の残りを次の行の左端に置く() {
        let wrap = wrap((125, 50), AREA, ObtainsStringClip::None);
        // 「あ」は145から165までで、次の行では、はみ出した15が左端に来る。
        assert_eq!(
            arrange(&wrap, "abあc").0,
            [
                ("a".to_owned(), 125, 50),
                ("b".to_owned(), 135, 50),
                ("あ".to_owned(), 145, 50),
                ("あ".to_owned(), 95, 62),
                ("c".to_owned(), 115, 62),
            ]
        );
        assert_eq!(arrange(&wrap, "abあc").1, (125, 62, 2));
        // 範囲より広い文字は、3行以上にまたがる。
        let narrow = self::wrap(
            (103, 50),
            Rect::new(100, 50, 108, 90),
            ObtainsStringClip::None,
        );
        assert_eq!(
            arrange(&narrow, "あ").0,
            [
                ("あ".to_owned(), 103, 50),
                ("あ".to_owned(), 95, 62),
                ("あ".to_owned(), 87, 74),
            ]
        );
        assert_eq!(arrange(&narrow, "あ").1, (107, 74, 3));
    }

    #[test]
    fn はみ出す文字を次の行に置く() {
        let wrap = wrap((110, 50), AREA, ObtainsStringClip::Char);
        assert_eq!(
            lines(&wrap, "abcあdef"),
            [
                (110, 50, "abc".to_owned()),
                (110, 62, "あde".to_owned()),
                (110, 74, "f".to_owned()),
            ]
        );
        // 1行に入らない文字も、1行に1文字ずつ置く。
        let narrow = self::wrap(
            (105, 50),
            Rect::new(100, 50, 110, 90),
            ObtainsStringClip::Char,
        );
        assert_eq!(
            lines(&narrow, "あい"),
            [(105, 50, "あ".to_owned()), (105, 62, "い".to_owned())]
        );
    }

    #[test]
    fn はみ出す単語を次の行に置く() {
        let wrap = wrap((100, 50), AREA, ObtainsStringClip::Word);
        assert_eq!(
            lines(&wrap, "ab cde fg"),
            [
                (100, 50, "ab ".to_owned()),
                (100, 62, "cde ".to_owned()),
                (100, 74, "fg".to_owned()),
            ]
        );
        // はみ出す空白は、次の行に残さない。
        assert_eq!(
            lines(&wrap, "abcde fg"),
            [(100, 50, "abcde".to_owned()), (100, 62, "fg".to_owned())]
        );
        // タブも、空白と同じ。
        assert_eq!(
            lines(&wrap, "abcde\tfg"),
            [(100, 50, "abcde".to_owned()), (100, 62, "fg".to_owned())]
        );
        assert_eq!(
            lines(&wrap, "ab\tcde"),
            [(100, 50, "ab\t".to_owned()), (100, 62, "cde".to_owned())]
        );
        // かなと漢字は、1文字ずつ折り返す。
        assert_eq!(
            lines(&wrap, "あabcい漢"),
            [(100, 50, "あabc".to_owned()), (100, 62, "い漢".to_owned()),]
        );
        // U+1000までは、単語の一部とみなす。
        assert_eq!(
            lines(&wrap, "ab\u{1000}\u{1000}"),
            [(100, 50, "ab\u{1000}\u{1000}".to_owned())]
        );
        assert_eq!(
            lines(&wrap, "ab\u{1001}\u{1001}"),
            [
                (100, 50, "ab\u{1001}".to_owned()),
                (100, 62, "\u{1001}".to_owned()),
            ]
        );
    }

    #[test]
    fn 一行に入らない単語は右端をはみ出す() {
        let wrap = wrap((100, 50), AREA, ObtainsStringClip::Word);
        assert_eq!(
            lines(&wrap, "a bcdefgh i"),
            [
                (100, 50, "a ".to_owned()),
                (100, 62, "bcdefgh".to_owned()),
                (100, 74, "i".to_owned()),
            ]
        );
        // 改行の直後の単語も、分けない。
        assert_eq!(
            lines(&wrap, "a\nbcdefgh"),
            [(100, 50, "a".to_owned()), (100, 62, "bcdefgh".to_owned())]
        );
        // はみ出した行の改行は、1回だけ進む。
        assert_eq!(arrange(&wrap, "abcdef\n").1, (100, 62, 2));
    }

    #[test]
    fn エラーを返す() {
        let wrap = wrap((100, 50), AREA, ObtainsStringClip::Word);
        assert_eq!(wrap.arrange("ab", |_| Err(1), |_| Ok(())), Err(1));
        assert_eq!(wrap.arrange("ab", |_| Ok(1), |_| Err(2)), Err(2));
    }

    #[test]
    fn 矩形を折り返す() {
        let boxes = |x, width| -> Vec<_> {
            wrap((x, 60), AREA, ObtainsStringClip::None)
                .arrange_box(width)
                .collect()
        };
        assert_eq!(boxes(110, 40), [(110, 60)]);
        assert_eq!(boxes(110, 41), [(110, 60), (60, 72)]);
        assert_eq!(boxes(110, 90), [(110, 60), (60, 72)]);
        assert_eq!(boxes(110, 91), [(110, 60), (60, 72), (10, 84)]);
        assert_eq!(boxes(160, 10), [(110, 72)]);
        assert_eq!(boxes(110, 0), [(110, 60)]);
    }
}
