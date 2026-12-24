//! IMEで入力中の文字列と、変換候補の一覧の、位置の計算。OSに依存しない。

use dxrust_core::Rect;

use super::{
    ime::{Candidates, Composition},
    letter::letter_indices,
};

/// 左、上、右、下の順に並べた矩形。
pub(super) type Area = [i64; 4];

/// 入力中の1文字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ImeLetter<'a> {
    pub(super) index: usize,
    pub(super) letter: &'a str,
    pub(super) x: i64,
    pub(super) y: i64,
    pub(super) width: i64,
    /// 変換の対象か。
    pub(super) target: bool,
}

/// 入力中の文字列の配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ImeLayout<'a> {
    pub(super) letters: Vec<ImeLetter<'a>>,
    /// カーソルの左上の位置。
    pub(super) cursor: (i64, i64),
    /// 文節ごとの下線。
    pub(super) lines: Vec<Area>,
}

impl<'a> ImeLayout<'a> {
    /// `start`から並べる。右端をはみ出す文字は、次の行の、描く範囲の左端に置く。
    ///
    /// `size`は文字の幅と高さ、`line_height`は行の間隔。`measure`は、1文字の幅を返す。
    pub(super) fn new<E>(
        composition: &'a Composition,
        start: (i64, i64),
        area: Rect,
        size: (i64, i64),
        line_height: i64,
        mut measure: impl FnMut(&str) -> Result<i64, E>,
    ) -> Result<Self, E> {
        let (left, right) = (i64::from(area.left), i64::from(area.right));
        let (mut x, mut y) = start;
        let mut cursor = None;
        let mut letters = Vec::new();
        for (index, letter) in letter_indices(&composition.text) {
            let is_new_line = letter == "\n";
            let width = if is_new_line { 0 } else { measure(letter)? };
            if x + width > right && x > left {
                (x, y) = (left, y + line_height);
            }
            // 文字の途中の位置は、その文字の左とみなす。
            if (index..index + letter.len()).contains(&composition.cursor) {
                cursor = Some((x, y));
            }
            if is_new_line {
                (x, y) = (left, y + line_height);
                continue;
            }
            letters.push(ImeLetter {
                index,
                letter,
                x,
                y,
                width,
                target: composition.is_target(index),
            });
            x += width;
        }
        let lines = clause_lines(composition, &letters, size);
        Ok(Self {
            letters,
            cursor: cursor.unwrap_or((x, y)),
            lines,
        })
    }
}

/// 文節ごとに、行ごとの下線の矩形を求める。変換の対象の文節は、太くする。
fn clause_lines(
    composition: &Composition,
    letters: &[ImeLetter<'_>],
    (size_x, size_y): (i64, i64),
) -> Vec<Area> {
    let min_width = (size_x / 20).max(1) * 4;
    let thickness = (size_y / 10).max(1);
    let mut lines: Vec<Area> = Vec::new();
    for clause in &composition.clauses {
        let letters = letters
            .iter()
            .filter(|letter| clause.contains(&letter.index));
        if letters.clone().map(|letter| letter.width).sum::<i64>() <= min_width {
            continue;
        }
        let thick = if composition.is_target(clause.start) {
            thickness * 2
        } else {
            thickness
        };
        let first = lines.len();
        for letter in letters {
            let top = letter.y + size_y + thickness;
            let right = letter.x + letter.width;
            match lines[first..].last_mut() {
                Some([_, line_top, line_right, _]) if *line_top == top => *line_right = right,
                _ => lines.push([letter.x, top, right, top + thick]),
            }
        }
    }
    lines
}

/// 変換候補の一覧の配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CandidateWindow {
    pub(super) rect: Area,
    /// 1ページの候補の数。
    pub(super) page_size: usize,
    /// 表示する最初の候補の番号。
    pub(super) page_start: usize,
    /// 表示する候補の文字列。
    pub(super) rows: Vec<String>,
    /// `rows`の中の、選んでいる候補の番号。
    pub(super) selected: usize,
    /// 最初の候補の左上の位置。
    pub(super) origin: (i64, i64),
    /// 選んでいる候補の番号と全体の数の、文字列と左上の位置。
    pub(super) number: (String, (i64, i64)),
}

impl CandidateWindow {
    /// `cursor`の下に置く。描く範囲をはみ出すなら、入力中の文字列の1行目(`base_y`)の上に置く。
    ///
    /// `page_size`は、一度に表示する候補の数。描く範囲に収まらなければ減らす。空の候補だけなら`None`を返す。
    pub(super) fn new<E>(
        candidates: &Candidates,
        page_size: usize,
        area: Rect,
        base_y: i64,
        cursor: (i64, i64),
        size_y: i64,
        mut measure: impl FnMut(&str) -> Result<i64, E>,
    ) -> Result<Option<Self>, E> {
        let padding = size_y / 3;
        let area = [area.left, area.top, area.right, area.bottom].map(i64::from);
        // 候補のほかに、番号の行がある。
        let max_size = (area[3] - area[1] - padding * 2) / size_y - 1;
        let page_size = page_size.min(usize::try_from(max_size).unwrap_or(0)).max(1);
        let page_start = candidates.page_start(page_size);
        let page = candidates.list.iter().skip(page_start).take(page_size);
        if page.clone().all(String::is_empty) {
            return Ok(None);
        }

        let rows: Vec<_> = page
            .enumerate()
            .map(|(index, candidate)| format!("{}:{candidate}", index + 1))
            .collect();
        let number = format!("{}/{}", candidates.selected + 1, candidates.list.len());
        let number_width = measure(&number)?;
        let mut width = number_width;
        for row in &rows {
            width = width.max(measure(row)?);
        }

        let row_num = rows.len() as i64;
        let height = size_y * (row_num + 1) + padding * 2;
        let mut top = cursor.1 + size_y + size_y / 2;
        if top + height > area[3] {
            let above = base_y - size_y / 2 - height;
            top = if above < area[1] {
                // 上にも入らなければ、下端に寄せる。
                (area[3] - height).max(area[1])
            } else {
                above
            };
        }
        let total_width = width + padding * 2;
        let left = cursor.0.min(area[2] - total_width).max(area[0]);
        let origin = (left + padding, top + padding);
        Ok(Some(Self {
            rect: [left, top, left + total_width, top + height],
            page_size,
            page_start,
            rows,
            selected: candidates.selected - page_start,
            origin,
            number: (
                number,
                (origin.0 + width - number_width, origin.1 + size_y * row_num),
            ),
        }))
    }
}

#[cfg(test)]
#[expect(
    clippy::single_range_in_vec_init,
    reason = "範囲を1つだけ持つ列を使うため"
)]
mod tests {
    use std::convert::Infallible;

    use super::*;

    /// 英数字と記号は10、異体字の番号は0、ほかは20の幅とする。
    fn width(text: &str) -> Result<i64, Infallible> {
        Ok(text
            .chars()
            .map(|ch| match ch {
                '\u{E0100}' => 0,
                _ if ch.is_ascii() => 10,
                _ => 20,
            })
            .sum())
    }

    const AREA: Rect = Rect::new(100, 50, 200, 250);

    fn layout<'a>(composition: &'a Composition, start: (i64, i64)) -> ImeLayout<'a> {
        let Ok(layout) = ImeLayout::new(composition, start, AREA, (20, 20), 26, width);
        layout
    }

    fn composition(text: &str, cursor: usize) -> Composition {
        Composition {
            text: text.to_owned(),
            cursor,
            ..Default::default()
        }
    }

    #[test]
    fn 入力中の文字を折り返す() {
        let composition = Composition {
            targets: vec![3..9],
            ..composition("あい漢a\nb", 9)
        };
        let layout = layout(&composition, (150, 60));
        let letters: Vec<_> = layout
            .letters
            .iter()
            .map(|letter| {
                assert_eq!(Ok(letter.width), width(letter.letter));
                assert!(composition.text[letter.index..].starts_with(letter.letter));
                (letter.letter, letter.x, letter.y, letter.target)
            })
            .collect();
        // 2行目からは、描く範囲の左端から並べる。
        assert_eq!(
            letters,
            [
                ("あ", 150, 60, false),
                ("い", 170, 60, true),
                ("漢", 100, 86, true),
                ("a", 120, 86, false),
                ("b", 100, 112, false),
            ]
        );
        assert_eq!(layout.cursor, (120, 86));
        assert_eq!(layout.lines, Vec::<Area>::new());
    }

    #[test]
    fn 入力中のカーソルの位置を求める() {
        let cursor = |text, cursor| layout(&composition(text, cursor), (170, 60)).cursor;
        assert_eq!(cursor("あい", 0), (170, 60));
        // 折り返す文字の左は、次の行にある。
        assert_eq!(cursor("あい", 3), (100, 86));
        assert_eq!(cursor("あい", 6), (120, 86));
        assert_eq!(cursor("a\nb", 1), (180, 60));
        assert_eq!(cursor("a\n", 2), (100, 86));
        assert_eq!(cursor("", 0), (170, 60));
        assert_eq!(cursor("葛\u{E0100}", 3), (170, 60));
    }

    #[test]
    fn 範囲より広い文字も並べる() {
        let composition = composition("あい", 0);
        let area = Rect::new(100, 50, 110, 100);
        let Ok(layout) = ImeLayout::new(&composition, (105, 50), area, (20, 20), 26, width);
        let positions: Vec<_> = layout.letters.iter().map(|ch| (ch.x, ch.y)).collect();
        // 左端の文字は、はみ出しても折り返さない。
        assert_eq!(positions, [(100, 76), (100, 102)]);
        let Ok(layout) = ImeLayout::new(&composition, (100, 50), area, (20, 20), 26, width);
        let positions: Vec<_> = layout.letters.iter().map(|ch| (ch.x, ch.y)).collect();
        assert_eq!(positions, [(100, 50), (100, 76)]);
    }

    #[test]
    fn 文節ごとに下線を引く() {
        let text = "漢字かな交じり";
        let composition = Composition {
            text: text.to_owned(),
            clauses: vec![0..6, 6..15, 15..21],
            targets: vec![6..15],
            ..Default::default()
        };
        let layout = layout(&composition, (120, 60));
        // 高さ20の文字の下に2画素を空ける。対象の文節は、太さが2倍になる。
        assert_eq!(
            layout.lines,
            [
                [120, 82, 160, 84],
                [160, 82, 200, 86],
                [100, 108, 120, 112],
                [120, 108, 160, 110],
            ]
        );
    }

    #[test]
    fn 狭い文節には下線を引かない() {
        let lines = |size: (i64, i64), letter_width: i64| {
            let composition = Composition {
                clauses: vec![0..1],
                ..composition("a", 0)
            };
            let Ok(layout) = ImeLayout::new(&composition, (100, 50), AREA, size, 26, |_| {
                Ok::<_, Infallible>(letter_width)
            });
            layout.lines
        };
        // 文字の幅の1/20の4倍以下なら引かない。
        assert_eq!(lines((40, 40), 8), Vec::<Area>::new());
        assert_eq!(lines((40, 40), 9), [[100, 94, 109, 98]]);
        assert_eq!(lines((9, 9), 4), Vec::<Area>::new());
        // 小さい文字でも、太さは1画素以上にする。
        assert_eq!(lines((9, 9), 5), [[100, 60, 105, 61]]);
    }

    fn window(
        candidates: &Candidates,
        page_size: usize,
        base_y: i64,
        cursor: (i64, i64),
    ) -> Option<CandidateWindow> {
        let Ok(window) =
            CandidateWindow::new(candidates, page_size, AREA, base_y, cursor, 20, width);
        window
    }

    fn numbered(num: usize, selected: usize) -> Candidates {
        Candidates::new(
            (0..num).map(|index| format!("あ{index}")).collect(),
            selected,
        )
    }

    #[test]
    fn カーソルの下に候補を並べる() {
        let window = window(&numbered(7, 4), 3, 60, (110, 60)).unwrap();
        assert_eq!(
            window,
            CandidateWindow {
                // 上は60+20+10、幅は「1:あ3」の50と余白6が2つ、高さは4行と余白。
                rect: [110, 90, 172, 182],
                page_size: 3,
                page_start: 3,
                rows: ["1:あ3", "2:あ4", "3:あ5"].map(str::to_owned).into(),
                selected: 1,
                origin: (116, 96),
                // 「5/7」の幅は30で、右に寄せる。
                number: ("5/7".to_owned(), (136, 156)),
            }
        );
        // 最後のページは、残りの候補だけになる。
        let window = self::window(&numbered(7, 6), 3, 60, (110, 60)).unwrap();
        assert_eq!(window.rows, ["1:あ6"]);
        assert_eq!((window.page_start, window.selected), (6, 0));
        assert_eq!(window.rect, [110, 90, 172, 142]);
    }

    #[test]
    fn 番号の方が長ければその幅にする() {
        let window = window(&numbered(100, 99), 1, 60, (100, 60)).unwrap();
        // 「100/100」の幅は70。「1:あ99」は60。
        assert_eq!(window.rect[2] - window.rect[0], 82);
        assert_eq!(window.number, ("100/100".to_owned(), (106, 116)));
    }

    #[test]
    fn 描く範囲に収まるように置く() {
        // 右端を越えるときは、左に寄せる。
        let candidates = numbered(3, 0);
        let rect = |base_y, cursor| window(&candidates, 3, base_y, cursor).unwrap().rect;
        assert_eq!(rect(60, (180, 60)), [138, 90, 200, 182]);
        // 文字列が2行以上なら、カーソルのある行の下に置く。
        assert_eq!(rect(60, (100, 86)), [100, 116, 162, 208]);
        // 下端にちょうど接する位置までは、下に置く。
        let one = numbered(1, 0);
        let one = |y| window(&one, 3, y, (100, y)).unwrap().rect;
        assert_eq!(one(168), [100, 198, 162, 250]);
        assert_eq!(one(169), [100, 107, 162, 159]);
        // 高さは92で、文字列の1行目の上に、文字の半分の隙間を空ける。
        assert_eq!(rect(160, (100, 186)), [100, 58, 162, 150]);
        assert_eq!(rect(152, (100, 178)), [100, 50, 162, 142]);
        // 上にも入らなければ、下端に寄せる。
        assert_eq!(rect(151, (100, 177)), [100, 158, 162, 250]);
    }

    #[test]
    fn 入らない候補の数を減らす() {
        // 高さ200に入るのは、余白12と番号の行を除いて8行。
        let candidates = numbered(20, 10);
        let window = self::window(&candidates, 20, 60, (100, 60)).unwrap();
        assert_eq!((window.page_size, window.page_start), (8, 8));
        assert_eq!(window.rows.len(), 8);
        // 1行も入らなくても、1つは表示する。
        let area = Rect::new(0, 0, 10, 10);
        let Ok(window) = CandidateWindow::new(&candidates, 5, area, 0, (0, 0), 20, width);
        let window = window.unwrap();
        assert_eq!((window.page_size, window.page_start), (1, 10));
        assert_eq!((window.rect[0], window.rect[1]), (0, 0));
        assert_eq!(
            self::window(&candidates, 0, 60, (100, 60))
                .unwrap()
                .page_size,
            1
        );
    }

    #[test]
    fn 空の候補だけなら表示しない() {
        let empty = Candidates::new(vec![String::new(); 2], 0);
        assert_eq!(window(&empty, 5, 60, (100, 60)), None);
        let partly = Candidates::new(vec![String::new(), "あ".to_owned()], 0);
        assert_eq!(
            window(&partly, 5, 60, (100, 60)).unwrap().rows,
            ["1:", "2:あ"]
        );
    }
}
