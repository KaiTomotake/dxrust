//! 塗りつぶす範囲の計算。OSの機能を使わない。

use dxrust_core::ImageError;

/// 横1列の範囲。`left`を含み、`right`を含まない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) y: usize,
    pub(super) left: usize,
    pub(super) right: usize,
}

/// `start`から上下左右につながる、塗れる画素を求める。同じ画素は1度だけ返す。
///
/// `open`は、幅が`width`の画像の画素を塗れるかを、左上から順に並べたもの。`start`は画像の内側でなければならない。
pub(super) fn connected_spans(
    mut open: Vec<bool>,
    width: usize,
    start: (usize, usize),
) -> Result<Vec<Span>, ImageError> {
    let height = open.len() / width;
    let mut spans = Vec::new();
    let mut points = Vec::new();
    push(&mut points, start)?;
    while let Some((x, y)) = points.pop() {
        let row = &mut open[y * width..(y + 1) * width];
        if !row[x] {
            continue;
        }
        let left = row[..x].iter().rposition(|open| !open).map_or(0, |x| x + 1);
        let right = (row[x..].iter().position(|open| !open)).map_or(width, |len| x + len);
        row[left..right].fill(false);
        push(&mut spans, Span { y, left, right })?;
        let above = y.checked_sub(1);
        let below = Some(y + 1).filter(|&y| y < height);
        for y in [above, below].into_iter().flatten() {
            let row = &open[y * width..(y + 1) * width];
            // つながった画素のうち、左端だけを残す。
            for x in left..right {
                if row[x] && (x == left || !row[x - 1]) {
                    push(&mut points, (x, y))?;
                }
            }
        }
    }
    Ok(spans)
}

fn push<T>(values: &mut Vec<T>, value: T) -> Result<(), ImageError> {
    if values.len() == values.capacity() {
        values.try_reserve(1).map_err(|_| ImageError::OutOfMemory {
            bytes: (values.len() + 1).saturating_mul(size_of::<T>()),
        })?;
    }
    values.push(value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `rows`の`.`を塗れる画素とし、`start`から塗った画素を`o`にする。
    fn paint(rows: &[&str], start: (usize, usize)) -> Vec<String> {
        let width = rows[0].len();
        let open = rows
            .iter()
            .flat_map(|row| row.bytes())
            .map(|byte| byte == b'.')
            .collect();
        let mut rows: Vec<_> = rows.iter().map(|row| row.as_bytes().to_vec()).collect();
        for Span { y, left, right } in connected_spans(open, width, start).unwrap() {
            assert!(left < right);
            for byte in &mut rows[y][left..right] {
                assert_eq!(*byte, b'.', "塗れない画素か、同じ画素を2度塗った");
                *byte = b'o';
            }
        }
        (rows.into_iter())
            .map(|row| String::from_utf8(row).unwrap())
            .collect()
    }

    #[test]
    fn 囲まれた範囲だけを塗る() {
        let rows = [
            "..........",
            ".#######..",
            ".#.....#..",
            ".#.###.#..",
            ".#.#...##.",
            ".#.#.#..#.",
            ".#...#.#..",
            ".######...",
        ];
        let expected = [
            "..........",
            ".#######..",
            ".#ooooo#..",
            ".#o###o#..",
            ".#o#ooo##.",
            ".#o#o#oo#.",
            ".#ooo#o#..",
            ".######...",
        ];
        for start in [(2, 2), (6, 4), (7, 5), (3, 6)] {
            assert_eq!(paint(&rows, start), expected, "{start:?}");
        }
        assert_eq!(paint(&rows, (1, 1)), rows, "塗れない画素から始めた");
    }

    #[test]
    fn 斜めにはつながらない() {
        assert_eq!(paint(&["..#", "##.", "..#"], (0, 0)), ["oo#", "##.", "..#"]);
    }

    #[test]
    fn 幅か高さが1でも塗る() {
        assert_eq!(paint(&["..#."], (1, 0)), ["oo#."]);
        assert_eq!(paint(&[".", ".", "#", "."], (0, 1)), ["o", "o", "#", "."]);
        assert_eq!(paint(&["."], (0, 0)), ["o"]);
    }

    /// 塗れる画素が増えなくなるまで、全画素を調べ直す方法と比べる。
    #[test]
    fn 乱雑な形でも1画素ずつ調べた結果と一致する() {
        let mut seed = 1_u32;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for i in 0..300 {
            let (width, height) = (random() as usize % 24 + 1, random() as usize % 24 + 1);
            let open: Vec<_> = (0..width * height)
                .map(|_| random() % 100 < 45 + i % 50)
                .collect();
            let start = (random() as usize % width, random() as usize % height);
            let mut expected = vec![false; open.len()];
            expected[start.1 * width + start.0] = open[start.1 * width + start.0];
            loop {
                let before = expected.clone();
                for index in 0..open.len() {
                    let (x, y) = (index % width, index / width);
                    let near = x > 0 && before[index - 1]
                        || x + 1 < width && before[index + 1]
                        || y > 0 && before[index - width]
                        || y + 1 < height && before[index + width];
                    expected[index] |= open[index] && near;
                }
                if expected == before {
                    break;
                }
            }
            let mut actual = vec![false; open.len()];
            for Span { y, left, right } in connected_spans(open, width, start).unwrap() {
                for pixel in &mut actual[y * width + left..y * width + right] {
                    assert!(!std::mem::replace(pixel, true), "同じ画素を2度塗った");
                }
            }
            assert_eq!(actual, expected, "{i}回目、{width}×{height}、{start:?}");
        }
    }
}
