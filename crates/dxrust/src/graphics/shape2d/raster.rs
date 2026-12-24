//! 縁を滑らかにしない円、楕円、角の丸い矩形、枠を、画素の並びに分ける計算。

use std::ops::Range;

/// 画素の矩形。右と下の辺を含まない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PixelBox {
    pub(super) left: i64,
    pub(super) top: i64,
    pub(super) right: i64,
    pub(super) bottom: i64,
}

/// 1つの図形を分ける行の数の上限。これより行が多ければ、何行かをまとめて1つの矩形にする。
///
/// 画面に映る行だけを数えるので、超えるのは、変換行列で大きく縮小するか、遠近のある変換をする図形だけである。
const MAX_ROW_NUM: i64 = 16384;

/// 4つの角を楕円で丸めた図形。円と楕円も、角の間隔がない場合として表す。
#[derive(Debug, Clone, Copy)]
pub(super) struct Rounded {
    /// 左の角の中心のX座標。
    pub(super) left: i64,
    /// 右の角の中心のX座標。幅が偶数の円では、`left`より1小さい。
    pub(super) right: i64,
    /// 上の角の中心のY座標。
    pub(super) top: i64,
    /// 下の角の中心のY座標。高さが偶数の円では、`top`より1小さい。
    pub(super) bottom: i64,
    /// 外側の縁の、横と縦の半径。0以上で、2^32より小さい。
    pub(super) outer: (i64, i64),
    /// 枠だけを描くなら、内側の縁の半径。塗りつぶすなら`None`。
    pub(super) inner: Option<(i64, i64)>,
}

impl Rounded {
    /// 中心が`(x, y)`の円か楕円。`thickness`は、枠だけを描くときの線の太さ。
    pub(super) fn ellipse(
        (x, y): (i32, i32),
        (radius_x, radius_y): (i64, i64),
        thickness: Option<u32>,
    ) -> Self {
        let (x, y) = (x.into(), y.into());
        // 線の中心を半径に合わせる。太さが偶数なら、外側を1画素太くする。
        let half = i64::from(thickness.unwrap_or(0) / 2);
        let inner = thickness.map(|thickness| {
            let half = i64::from(thickness.max(1).div_ceil(2)) - 1;
            (radius_x - half, radius_y - half)
        });
        Self {
            left: x,
            right: x,
            top: y,
            bottom: y,
            outer: (radius_x + half, radius_y + half),
            inner,
        }
    }

    /// `rect`に収まり、角の半径が`radius`の図形。半径は、`rect`に収まるように小さくする。
    /// `rect`は空であってはならない。
    pub(super) fn in_box(rect: PixelBox, radius: (i64, i64), fill: bool) -> Self {
        let radius_x = radius.0.min((rect.right - rect.left) / 2);
        let radius_y = radius.1.min((rect.bottom - rect.top) / 2);
        Self {
            left: rect.left + radius_x,
            right: rect.right - radius_x - 1,
            top: rect.top + radius_y,
            bottom: rect.bottom - radius_y - 1,
            outer: (radius_x, radius_y),
            inner: (!fill).then_some((radius_x, radius_y)),
        }
    }

    /// 図形を、`rows`の行にある矩形に分ける。矩形どうしは重ならない。
    pub(super) fn boxes(&self, rows: Range<i64>) -> Vec<PixelBox> {
        let start = rows.start.max(self.top - self.outer.1);
        let end = rows.end.min(self.bottom + self.outer.1 + 1);
        let step = ((end - start + MAX_ROW_NUM - 1) / MAX_ROW_NUM).max(1);
        let mut boxes = Boxes::default();
        let mut row = start;
        while row < end {
            let next = (row + step).min(end);
            boxes.push(row..next, self.spans(row + (next - row) / 2));
            row = next;
        }
        boxes.finish()
    }

    /// `row`の行で描く範囲を返す。
    fn spans(&self, row: i64) -> Spans {
        let distance = (self.top - row).max(row - self.bottom).max(0);
        // 上下の角の中心が入れ替わるほど近ければ、最も中央に近い行を、最も広い行にする。
        // 左右の角の中心が入れ替わるほど近いときも、中央に隙間を作らない。
        let outer = if distance <= self.top - self.bottom {
            self.outer.0
        } else {
            half_width(self.outer, distance).max(self.left - self.right)
        };
        let whole = self.left - outer..self.right + outer + 1;
        let Some(inner) = self.inner.filter(|inner| inner.0 > 0 && distance < inner.1) else {
            return (whole, None);
        };
        // 内側の縁の線のうち、最も中心に近い画素。上下の行の線とつながるところまで含める。
        let hole = if self.top < row && row < self.bottom {
            inner.0
        } else {
            half_width(inner, distance).min(half_width(inner, distance + 1) + 1)
        };
        let left = whole.start..self.left - hole + 1;
        let right = self.right + hole..whole.end;
        if left.end >= right.start {
            (whole, None)
        } else {
            (left, Some(right))
        }
    }
}

/// 1つの行で描く範囲。左右に分かれるときは2つになる。
type Spans = (Range<i64>, Option<Range<i64>>);

/// 同じ範囲が続く行を1つにまとめながら、矩形を集める。
#[derive(Default)]
struct Boxes {
    boxes: Vec<PixelBox>,
    pending: Option<(Range<i64>, Spans)>,
}

impl Boxes {
    fn push(&mut self, rows: Range<i64>, spans: Spans) {
        if let Some((last_rows, last_spans)) = &mut self.pending
            && *last_spans == spans
        {
            last_rows.end = rows.end;
            return;
        }
        self.flush();
        self.pending = Some((rows, spans));
    }

    fn flush(&mut self) {
        let Some((rows, (left, right))) = self.pending.take() else {
            return;
        };
        self.boxes.extend(
            [Some(left), right]
                .into_iter()
                .flatten()
                .map(|columns| PixelBox {
                    left: columns.start,
                    top: rows.start,
                    right: columns.end,
                    bottom: rows.end,
                }),
        );
    }

    fn finish(mut self) -> Vec<PixelBox> {
        self.flush();
        self.boxes
    }
}

/// 中心から`distance`行だけ離れた行で、楕円に入る画素のうち、中心から最も遠いものまでの距離を返す。
///
/// 画素の中心から、横か縦に半画素だけ楕円の中心に近い点が、楕円の内側にあれば、その画素を楕円に含める。
/// 円では、原典の計算(ブレゼンハムのアルゴリズム)と同じ結果になる。
/// `distance`は、0以上で、縦の半径以下でなければならない。
fn half_width((radius_x, radius_y): (i64, i64), distance: i64) -> i64 {
    if radius_x == 0 || radius_y == 0 {
        return radius_x;
    }
    if distance > radius_y {
        return -1;
    }
    let [a, b, y] = [radius_x, radius_y, distance].map(|value| value as u128);
    let square = |value: u128| value * value;
    let (a2, b2) = (square(a), square(b));
    // 横に半画素近い点では(x - 1/2)、縦に半画素近い点では(y - 1/2)を2乗する。どちらも、両辺から1/4の項を除く。
    // 半径は2^32より小さく、xは`a + 1`以下なので、どの積も128ビットに収まる。
    let side_limit = a2 * (b2 - square(y));
    let vertical_limit = a2 * (b2 - (square(y) - y));
    let contains = |x: i64| {
        let x = x as u128;
        b2 * (square(x) - x) < side_limit || b2 * square(x) < vertical_limit
    };
    // 実数で求めた値から始めて、正確な値にする。
    let width = |limit: u128| (limit as f64).sqrt() / radius_y as f64;
    let mut x = ((width(side_limit) + 0.5).max(width(vertical_limit)) as i64).min(radius_x);
    while x < radius_x && contains(x + 1) {
        x += 1;
    }
    while x > 0 && !contains(x) {
        x -= 1;
    }
    x
}

/// `outer`から`inner`を除いた枠を、重ならない矩形に分ける。`inner`が空なら、`outer`の全体になる。
///
/// `inner`は、`outer`の内側になければならない。
pub(super) fn frame(outer: PixelBox, inner: PixelBox) -> Vec<PixelBox> {
    if inner.left >= inner.right || inner.top >= inner.bottom {
        return vec![outer];
    }
    vec![
        PixelBox {
            bottom: inner.top,
            ..outer
        },
        PixelBox {
            top: inner.top,
            bottom: inner.bottom,
            right: inner.left,
            ..outer
        },
        PixelBox {
            top: inner.top,
            bottom: inner.bottom,
            left: inner.right,
            ..outer
        },
        PixelBox {
            top: inner.bottom,
            ..outer
        },
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;

    type Pixels = BTreeSet<(i64, i64)>;

    const ALL: Range<i64> = i64::MIN / 4..i64::MAX / 4;

    /// 矩形が覆う画素。重なっていれば失敗する。
    fn pixels(boxes: &[PixelBox]) -> Pixels {
        let mut pixels = Pixels::new();
        for rect in boxes {
            for y in rect.top..rect.bottom {
                for x in rect.left..rect.right {
                    assert!(pixels.insert((x, y)), "({x}, {y})が重なっている");
                }
            }
        }
        pixels
    }

    /// 原典の`Graphics_D3D11_DrawCircle`の計算で、中心が(0, 0)の円の線の画素を返す。
    fn original_circle(r: i64) -> Pixels {
        let mut pixels = Pixels::new();
        let (mut dx, mut dy, mut f) = (r, 0, -2 * r + 3);
        while dy == 0 || dx >= dy {
            for (x, y) in [(dx, dy), (dy, dx)] {
                pixels.extend([(x, y), (-x, y), (x, -y), (-x, -y)]);
            }
            if f >= 0 {
                dx -= 1;
                f -= 4 * dx;
            }
            dy += 1;
            f += 4 * dy + 2;
        }
        pixels
    }

    /// 行ごとの、左端と右端の画素の間を塗る。原典の塗りつぶしと同じになる。
    fn filled(line: &Pixels) -> Pixels {
        let mut rows = BTreeMap::new();
        for &(x, y) in line {
            let (min, max) = rows.entry(y).or_insert((x, x));
            *min = x.min(*min);
            *max = x.max(*max);
        }
        rows.into_iter()
            .flat_map(|(y, (min, max))| (min..=max).map(move |x| (x, y)))
            .collect()
    }

    fn circle(r: i64, thickness: Option<u32>) -> Pixels {
        pixels(&Rounded::ellipse((0, 0), (r, r), thickness).boxes(ALL))
    }

    #[test]
    fn 円の画素は原典の計算と一致する() {
        for r in (0..=60).chain([99, 100, 257]) {
            let line = original_circle(r);
            assert_eq!(circle(r, Some(1)), line, "半径{r}の線");
            assert_eq!(circle(r, None), filled(&line), "半径{r}の塗りつぶし");
        }
    }

    #[test]
    fn 太さのある円は内側と外側の円の間になる() {
        // 原典の`Graphics_Draw_GetCircle_ThicknessDrawPosition`と同じく、行ごとに、外側の円の線の両端から、
        // 内側の円の線のうち中心に最も近い画素までを描く。
        for r in [3, 4, 5, 6, 11, 18_i64] {
            for thickness in 2..=2 * r {
                let outer = r + thickness / 2;
                let inner = r - thickness / 2 + i64::from(thickness % 2 == 0);
                let hole = original_circle(inner);
                let mut expected = filled(&original_circle(outer));
                expected.retain(|&(x, y)| {
                    let near = hole
                        .iter()
                        .filter(|&&(_, row)| row == y)
                        .map(|(x, _)| x.abs())
                        .min();
                    near.is_none_or(|near| x.abs() >= near)
                });
                assert_eq!(
                    circle(r, Some(thickness as u32)),
                    expected,
                    "半径{r}、太さ{thickness}"
                );
            }
        }
    }

    #[test]
    fn 内側の円がなければ全体を塗る() {
        for (r, thickness) in [(0, 1), (0, 2), (0, 5), (3, 7), (3, 8), (3, 100)] {
            let outer = r + i64::from(thickness / 2);
            assert_eq!(circle(r, Some(thickness)), circle(outer, None));
        }
        assert_eq!(circle(0, None), Pixels::from([(0, 0)]));
    }

    /// 楕円の定義から、画素が入るかを調べる。
    fn in_ellipse(x: i64, y: i64, a: i64, b: i64) -> bool {
        let inside = |x: f64, y: f64| {
            let (a, b) = (a as f64, b as f64);
            (x / a).powi(2) + (y / b).powi(2)
        };
        let (x, y) = (x.abs() as f64, y.abs() as f64);
        // 原典の円と同じく、半径の2乗に1/4を加えた境目の画素も含める。
        let side = 1.0 + 0.25 / (a * a) as f64;
        let vertical = 1.0 + 0.25 / (b * b) as f64;
        inside(x - 0.5, y) < side - 1e-12 || inside(x, y - 0.5) < vertical - 1e-12
    }

    #[test]
    fn 楕円は半画素の余裕で楕円に入る画素を塗る() {
        for (a, b) in [
            (1, 1),
            (1, 9),
            (9, 1),
            (20, 8),
            (8, 20),
            (100, 30),
            (31, 99),
        ] {
            let actual = pixels(&Rounded::ellipse((0, 0), (a, b), None).boxes(ALL));
            let expected: Pixels = (-b - 2..=b + 2)
                .flat_map(|y| (-a - 2..=a + 2).map(move |x| (x, y)))
                .filter(|&(x, y)| in_ellipse(x, y, a, b))
                .collect();
            assert_eq!(actual, expected, "半径({a}, {b})");
            // 上下左右の端は、ちょうど半径の位置にある。
            for (x, y) in [(a, 0), (-a, 0), (0, b), (0, -b)] {
                assert!(actual.contains(&(x, y)));
            }
        }
    }

    #[test]
    fn 楕円の線は塗りつぶしの縁になる() {
        for (a, b) in [(1, 1), (2, 9), (9, 2), (20, 8), (8, 20), (100, 30)] {
            let line = pixels(&Rounded::ellipse((0, 0), (a, b), Some(1)).boxes(ALL));
            let fill = pixels(&Rounded::ellipse((0, 0), (a, b), None).boxes(ALL));
            assert_eq!(filled(&line), fill);
            // 線の画素は、上下左右のどれかが図形の外側にあり、図形の内側の画素は線に含まれない。
            for &(x, y) in &fill {
                let edge = [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]
                    .iter()
                    .any(|neighbor| !fill.contains(neighbor));
                assert_eq!(line.contains(&(x, y)), edge, "({a}, {b})の({x}, {y})");
            }
        }
    }

    #[test]
    fn 角の丸い矩形は矩形に収まる() {
        for (width, height) in [
            (1, 1),
            (1, 6),
            (2, 2),
            (2, 7),
            (7, 2),
            (40, 4),
            (10, 10),
            (11, 24),
        ] {
            for radius in [(1, 1), (3, 2), (100, 100)] {
                let rect = PixelBox {
                    left: 5,
                    top: -3,
                    right: 5 + width,
                    bottom: -3 + height,
                };
                let boxes = |fill| pixels(&Rounded::in_box(rect, radius, fill).boxes(ALL));
                let (fill, line) = (boxes(true), boxes(false));
                let context = format!("{width}x{height}、半径{radius:?}");
                for range in [
                    fill.iter().map(|p| p.0).min() == Some(rect.left),
                    fill.iter().map(|p| p.0).max() == Some(rect.right - 1),
                    fill.iter().map(|p| p.1).min() == Some(rect.top),
                    fill.iter().map(|p| p.1).max() == Some(rect.bottom - 1),
                ] {
                    assert!(range, "{context}: {fill:?}");
                }
                assert_eq!(filled(&line), fill, "{context}");
                // 上下と左右が対称になる。
                let mirror = |&(x, y): &(i64, i64)| (rect.left + rect.right - 1 - x, y);
                assert_eq!(fill, fill.iter().map(mirror).collect(), "{context}");
                let flip = |&(x, y): &(i64, i64)| (x, rect.top + rect.bottom - 1 - y);
                assert_eq!(line, line.iter().map(flip).collect(), "{context}");
            }
        }
    }

    #[test]
    fn 指定した行だけを計算する() {
        let shape = Rounded::ellipse((3, 4), (30, 20), Some(5));
        let mut all = pixels(&shape.boxes(ALL));
        all.retain(|&(_, y)| (-7..11).contains(&y));
        assert_eq!(pixels(&shape.boxes(-7..11)), all);
        assert!(shape.boxes(100..200).is_empty());
        assert!(shape.boxes(-200..-100).is_empty());
    }

    #[test]
    fn 最大の大きさでも計算できる() {
        let r = i64::from(i32::MAX);
        let shape = Rounded::ellipse((i32::MAX, 0), (r, r), Some(u32::MAX));
        assert_eq!(shape.outer.0, r + i64::from(u32::MAX / 2));
        let rows = shape.boxes(-1..2);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].left, rows[0].right),
            (-(1 << 31) + 1, 6 * (1 << 30) - 2)
        );
        // 円の左端は、画面の左端に接する。
        let line = Rounded::ellipse((i32::MAX, 0), (r, r), Some(1)).boxes(-1..2);
        assert_eq!(line.iter().map(|rect| rect.left).min(), Some(0));
        // すべての行を求めても、矩形の数は上限で抑えられる。
        let count = Rounded::ellipse((0, 0), (r, 1), None).boxes(ALL).len()
            + Rounded::ellipse((0, 0), (r, r), None).boxes(ALL).len();
        assert!(count <= MAX_ROW_NUM as usize + 3, "{count}");
    }

    #[test]
    fn 枠を矩形に分ける() {
        let outer = PixelBox {
            left: 0,
            top: 0,
            right: 9,
            bottom: 7,
        };
        let inner = PixelBox {
            left: 2,
            top: 1,
            right: 6,
            bottom: 4,
        };
        let expected: Pixels = (0..7)
            .flat_map(|y| (0..9).map(move |x| (x, y)))
            .filter(|(x, y)| !((2..6).contains(x) && (1..4).contains(y)))
            .collect();
        assert_eq!(pixels(&frame(outer, inner)), expected);
        for empty in [
            PixelBox { right: 2, ..inner },
            PixelBox { bottom: 1, ..inner },
        ] {
            assert_eq!(frame(outer, empty), [outer]);
        }
    }
}
