//! 画像を貼る四角形と多角形の計算。OSの機能は使わない。

use std::ops::Range;

/// 画面の座標と、画像の座標(左上が(0, 0)、単位は画素)の組。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Point {
    pub(super) position: [f64; 2],
    pub(super) image: [f64; 2],
}

/// 左、上、右、下の座標。
pub(super) type Bounds = [f64; 4];

/// 2D描画の変換行列。`[x, y, 1]`の行ベクトルに右から掛ける。
pub(super) type Matrix = [[f64; 3]; 3];

/// `matrix`で変換した、同次座標。
fn transform(matrix: &Matrix, [x, y]: [f64; 2]) -> [f64; 3] {
    let [row_x, row_y, origin] = matrix;
    [0, 1, 2].map(|i| x * row_x[i] + y * row_y[i] + origin[i])
}

/// 画像の`image`の範囲を貼る四角形。
///
/// 中の点は、向かい合う辺の同じ割合の点を結んで決める。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Quad {
    /// 画像の左上、右上、右下、左下を置く、画面の座標。
    pub(super) corners: [[f64; 2]; 4],
    pub(super) image: Bounds,
}

/// 縦か横の辺とみなす傾きと、画素の中心とみなす距離。GPUが頂点を丸める間隔(1/256画素)より小さくする。
const EPSILON: f64 = 0.001;

/// 1辺を分ける数の上限。
const MAX_DIVISIONS: usize = 64;

/// 1回に描くタイルの数の上限。3840×2160の画面を、1画素のタイルで埋められる数にする。
const MAX_TILE_NUM: f64 = (1 << 23) as f64;

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    // `t`が0と1のときに、`a`と`b`に正確に一致する式にする。
    a * (1.0 - t) + b * t
}

fn lerp2(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t)]
}

impl Quad {
    /// 画像の左上を`left_top`に、右下を`right_bottom`に置く、傾かない四角形。
    pub(super) fn upright(
        [left, top]: [f64; 2],
        [right, bottom]: [f64; 2],
        (width, height): (f64, f64),
    ) -> Self {
        Self {
            corners: [[left, top], [right, top], [right, bottom], [left, bottom]],
            image: [0.0, 0.0, width, height],
        }
    }

    /// 画像の範囲の4つの角の位置から作る。角は、画像の座標が縦横にそろっていれば、どの順でもよい。
    pub(super) fn from_points(points: &[Point; 4]) -> Self {
        let bound = |axis: usize, pick: fn(f64, f64) -> f64| {
            let values = points.map(|point| point.image[axis]);
            values.into_iter().reduce(pick).unwrap_or_default()
        };
        let [left, top] = [0, 1].map(|axis| bound(axis, f64::min));
        let [right, bottom] = [0, 1].map(|axis| bound(axis, f64::max));
        let at = |image: [f64; 2]| {
            let distance = |point: &Point| {
                (point.image[0] - image[0]).abs() + (point.image[1] - image[1]).abs()
            };
            let mut nearest = points[0];
            for point in points {
                if distance(point) < distance(&nearest) {
                    nearest = *point;
                }
            }
            nearest.position
        };
        Self {
            corners: [[left, top], [right, top], [right, bottom], [left, bottom]].map(at),
            image: [left, top, right, bottom],
        }
    }

    /// 画像の`center`を`position`に置き、そこを中心に拡大してから、右回りに`angle`だけ回転した四角形。
    pub(super) fn rotated(
        [x, y]: [f64; 2],
        (width, height): (f64, f64),
        center: (f64, f64),
        rate: (f64, f64),
        angle: f64,
    ) -> Self {
        let (sin, cos) = angle.sin_cos();
        let left = -center.0 * rate.0;
        let top = -center.1 * rate.1;
        let right = (width - center.0) * rate.0;
        let bottom = (height - center.1) * rate.1;
        Self {
            corners: [[left, top], [right, top], [right, bottom], [left, bottom]]
                .map(|[dx, dy]| [x + dx * cos - dy * sin, y + dx * sin + dy * cos]),
            image: [0.0, 0.0, width, height],
        }
    }

    /// 四角形の形を変えずに、画像の左右と上下を反転する。
    pub(super) fn reversed(mut self, (reverse_x, reverse_y): (bool, bool)) -> Self {
        let [left_top, right_top, right_bottom, left_bottom] = self.corners;
        if reverse_x {
            self.corners = [right_top, left_top, left_bottom, right_bottom];
        }
        if reverse_y {
            let [left_top, right_top, right_bottom, left_bottom] = self.corners;
            self.corners = [left_bottom, right_bottom, right_top, left_top];
        }
        self
    }

    /// 画像の範囲の中の位置を、画面の座標にする。`s`と`t`は、左上が0、右下が1の割合。
    fn position(&self, s: f64, t: f64) -> [f64; 2] {
        let [left_top, right_top, right_bottom, left_bottom] = self.corners;
        lerp2(
            lerp2(left_top, right_top, s),
            lerp2(left_bottom, right_bottom, s),
            t,
        )
    }

    /// `Quad::position`の位置の点。
    fn point(&self, s: f64, t: f64) -> Point {
        let [left, top, right, bottom] = self.image;
        Point {
            position: self.position(s, t),
            image: [lerp(left, right, s), lerp(top, bottom, t)],
        }
    }

    /// 画像の座標が`image`の点。
    pub(super) fn point_at(&self, image: [f64; 2]) -> Point {
        let [left, top, right, bottom] = self.image;
        let position = self.position(
            (image[0] - left) / (right - left),
            (image[1] - top) / (bottom - top),
        );
        Point { position, image }
    }

    /// 画像の範囲を、`bounds`の内側だけにする。残る部分の位置は変えない。残らなければ`None`。
    pub(super) fn clip_image(&self, bounds: Bounds) -> Option<Self> {
        let [left, top, right, bottom] = self.image;
        let image = [
            left.max(bounds[0]),
            top.max(bounds[1]),
            right.min(bounds[2]),
            bottom.min(bounds[3]),
        ];
        let [new_left, new_top, new_right, new_bottom] = image;
        if !(new_left < new_right && new_top < new_bottom) {
            return None;
        }
        Some(Self {
            corners: [
                [new_left, new_top],
                [new_right, new_top],
                [new_right, new_bottom],
                [new_left, new_bottom],
            ]
            .map(|image| self.point_at(image).position),
            image,
        })
    }

    /// 4辺がどれも縦か横か。
    pub(super) fn is_upright(&self) -> bool {
        let near = |a: usize, b: usize, axis: usize| {
            (self.corners[a][axis] - self.corners[b][axis]).abs() < EPSILON
        };
        // 0から1、2から3の辺が横で、1から2、3から0の辺が縦になるか、その逆。
        near(0, 1, 1) && near(2, 3, 1) && near(1, 2, 0) && near(3, 0, 0)
            || near(0, 1, 0) && near(2, 3, 0) && near(1, 2, 1) && near(3, 0, 1)
    }

    /// 左右か上下の辺が両方とも画素の中心を通るとき、画素の境に合うように、右と下に半画素ずらす。
    ///
    /// 画像の画素の境を画面の画素の中心に置くと、どちら側の画素になるかがはっきりしない。
    pub(super) fn aligned(mut self) -> Self {
        if self.is_upright() {
            for axis in 0..2 {
                let values = self.corners.map(|corner| corner[axis]);
                let is_center = |value: f64| (value - value.floor() - 0.5).abs() < EPSILON;
                if values.into_iter().all(is_center) {
                    for corner in &mut self.corners {
                        corner[axis] += 0.5;
                    }
                }
            }
        }
        self
    }

    /// 角を`matrix`で変換した四角形。遠近が付く行列では、角が無限大や非数になることがある。
    pub(super) fn transformed(&self, matrix: &Matrix) -> Self {
        let corners = self.corners.map(|corner| {
            let [x, y, w] = transform(matrix, corner);
            [x / w, y / w]
        });
        Self { corners, ..*self }
    }

    /// 平行四辺形からのずれ。平行四辺形なら0になる。
    fn twist(&self) -> [f64; 2] {
        let [a, b, c, d] = self.corners;
        [0, 1].map(|axis| a[axis] - b[axis] + c[axis] - d[axis])
    }

    /// 平行四辺形か。`f32`の座標の丸めの誤差は無視する。
    fn is_parallelogram(&self) -> bool {
        let values = self.corners.as_flattened().iter();
        let largest = values.fold(0.0, |max: f64, value| max.max(value.abs()));
        let [x, y] = self.twist();
        x.hypot(y) <= largest * f64::from(f32::EPSILON) * 4.0
    }

    /// 三角形の中では画像を一次式で貼るため、平行四辺形でない四角形では1辺を分ける数。
    ///
    /// 1辺を`n`個に分けると、`matrix`で変換する前の本来の位置とのずれは、最大で`twist / (4 * n^2)`になる。
    /// これを、変換した後の画面で0.25画素以下にする。遠近が極端に強いと、少し超えることがある。
    pub(super) fn divisions(&self, matrix: &Matrix) -> usize {
        // 遠近の付く行列でも、変換する前が平行四辺形なら正しく貼れる。逆に、変換した後だけが平行四辺形なら貼れない。
        if self.is_parallelogram() {
            return 1;
        }
        let twist = self.twist();
        let [a, b, c, d] = self.corners;
        let center = [0, 1].map(|axis| (a[axis] + b[axis] + c[axis] + d[axis]) / 4.0);
        // 点の位置が`twist`だけ動いたときに、画面で動く長さ。場所によって変わるので、角と中心のうち最も長いものを使う。
        let lengths = [a, b, c, d, center].map(|point| {
            let [x, y, w] = transform(matrix, point);
            if w <= 0.0 {
                return f64::INFINITY;
            }
            let [dx, dy, dw] = [0, 1, 2].map(|i| twist[0] * matrix[0][i] + twist[1] * matrix[1][i]);
            ((dx - x / w * dw) / w).hypot((dy - y / w * dw) / w)
        });
        // 計算できない値は、上限にする。
        let length = lengths.into_iter().fold(0.0, |max: f64, length| {
            if length.is_nan() {
                f64::INFINITY
            } else {
                max.max(length)
            }
        });
        (length.sqrt().ceil() as usize).clamp(1, MAX_DIVISIONS)
    }

    /// 1辺を`divisions`個に分けた、左から`x`番目、上から`y`番目の部分。
    pub(super) fn cell(&self, x: usize, y: usize, divisions: usize) -> Self {
        let at = |x: usize, y: usize| {
            let rate = |i: usize| i as f64 / divisions as f64;
            self.point(rate(x), rate(y))
        };
        let (left_top, right_bottom) = (at(x, y), at(x + 1, y + 1));
        Self {
            corners: [
                left_top.position,
                at(x + 1, y).position,
                right_bottom.position,
                at(x, y + 1).position,
            ],
            image: [
                left_top.image[0],
                left_top.image[1],
                right_bottom.image[0],
                right_bottom.image[1],
            ],
        }
    }

    /// 2つの三角形。
    pub(super) fn triangles(&self) -> [Point; 6] {
        let [left_top, right_top, right_bottom, left_bottom] =
            [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(s, t)| self.point(s, t));
        [
            left_top,
            right_top,
            left_bottom,
            right_bottom,
            left_bottom,
            right_top,
        ]
    }

    /// 画像の左右と上下の縁から、離して読む距離。`corners`は、行列で変換した後の画面の座標にする。
    ///
    /// GPUは頂点を1/256画素の単位に丸めるので、縁の画素で、画像の範囲の少し外を読むことがある。
    /// 画素の中心が縁から十分に離れていれば、画像を少しもずらさないように、0を返す。
    /// `repeated`は、四角形を繰り返し並べるか。並べると、縁と画素の中心の距離が、置く場所ごとに変わる。
    pub(super) fn margin(&self, repeated: bool) -> [f64; 2] {
        /// 縁がずれる距離の上限。画面の画素を1とする。
        const SHIFT: f64 = 1.0 / 256.0;
        /// テクスチャの座標の、計算の誤差。画像の画素を1とする。
        const MIN: f64 = 1.0 / 256.0;

        let [a, b, c, d] = self.corners;
        let length = |a: [f64; 2], b: [f64; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
        let area = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.0
        };
        let area = area(a, b, d) + area(c, d, b);
        let [left, top, right, bottom] = self.image;
        // 縁に垂直に1画素進むと、画像の座標は`大きさ * 縁の長さ / 面積`だけ変わる。
        let rates = [
            (right - left) * length(a, d).max(length(b, c)) / area,
            (bottom - top) * length(a, b).max(length(d, c)) / area,
        ];
        // 画像の横の向きと縦の向きに当たる、画面の軸。
        let is_quarter_turned = (b[0] - a[0]).abs() < (b[1] - a[1]).abs();
        let axes = if is_quarter_turned { [1, 0] } else { [0, 1] };
        [0, 1].map(|i| {
            let margin = rates[i] * SHIFT;
            let margin = if margin.is_finite() {
                margin.max(MIN)
            } else {
                MIN
            };
            let is_clear = self.is_upright() && {
                let values = self.corners.map(|corner| corner[axes[i]]);
                let near_integer = |value: f64| (value - value.round()).abs() < EPSILON;
                // 縁から最も近い画素の中心までの距離。縁がずれても、`margin`より内側を読むならよい。
                let far_from_center = |value: f64| {
                    let distance = (value - value.floor() - 0.5).abs();
                    (distance - SHIFT) * rates[i] >= margin
                };
                values.into_iter().all(near_integer)
                    || !repeated && values.into_iter().all(far_from_center)
            };
            if is_clear { 0.0 } else { margin }
        })
    }
}

/// `bounds`の縁を、`margin`だけ内側に動かす。中央は越えない。
pub(super) fn inset([left, top, right, bottom]: Bounds, [x, y]: [f64; 2]) -> Bounds {
    let (x, y) = (x.min((right - left) / 2.0), y.min((bottom - top) / 2.0));
    [left + x, top + y, right - x, bottom - y]
}

/// 平行四辺形のタイルを並べる格子。隣り合うタイルの角が、正確に同じ座標になる。
pub(super) struct Lattice {
    origin: [f64; 2],
    /// 右と下の隣のタイルまでの差。
    right: [f64; 2],
    down: [f64; 2],
}

impl Lattice {
    pub(super) fn new(quad: &Quad) -> Self {
        let [origin, right_top, _, left_bottom] = quad.corners;
        Self {
            origin,
            right: [right_top[0] - origin[0], right_top[1] - origin[1]],
            down: [left_bottom[0] - origin[0], left_bottom[1] - origin[1]],
        }
    }

    fn position(&self, column: f64, row: f64) -> [f64; 2] {
        [0, 1].map(|axis| self.origin[axis] + self.right[axis] * column + self.down[axis] * row)
    }

    /// `(column, row)`のタイルの、左上、右上、右下、左下の点。
    pub(super) fn corners(
        &self,
        column: f64,
        row: f64,
        [left, top, right, bottom]: Bounds,
    ) -> Vec<Point> {
        let at = |x: f64, y: f64, image| Point {
            position: self.position(column + x, row + y),
            image,
        };
        vec![
            at(0.0, 0.0, [left, top]),
            at(1.0, 0.0, [right, top]),
            at(1.0, 1.0, [right, bottom]),
            at(0.0, 1.0, [left, bottom]),
        ]
    }

    /// 画面の空でない`area`を覆うタイルの、列と行の範囲。数が`MAX_TILE_NUM`を超えるか、求められなければ`None`。
    pub(super) fn covering(
        &self,
        [left, top, right, bottom]: Bounds,
    ) -> Option<(Range<i64>, Range<i64>)> {
        let ([a, c], [b, d]) = (self.right, self.down);
        let determinant = a * d - b * c;
        let corners = [[left, top], [right, top], [left, bottom], [right, bottom]].map(|[x, y]| {
            let (x, y) = (x - self.origin[0], y - self.origin[1]);
            [(d * x - b * y) / determinant, (a * y - c * x) / determinant]
        });
        // 縮めた幅か高さが丸められて0になると、無限大か非数になる。
        if !corners.as_flattened().iter().all(|value| value.is_finite()) {
            return None;
        }
        let range = |axis: usize| {
            let values = corners.map(|corner| corner[axis]);
            (
                values.into_iter().fold(f64::INFINITY, f64::min).floor(),
                values.into_iter().fold(f64::NEG_INFINITY, f64::max).ceil(),
            )
        };
        let (columns, rows) = (range(0), range(1));
        // 拡大率が大きすぎると、桁落ちで空になることがある。
        if columns.0 >= columns.1 || rows.0 >= rows.1 {
            return None;
        }
        let num = (columns.1 - columns.0) * (rows.1 - rows.0);
        let to_i64 = |(start, end): (f64, f64)| start as i64..end as i64;
        (num <= MAX_TILE_NUM).then(|| (to_i64(columns), to_i64(rows)))
    }
}

/// 凸多角形の頂点を、三角形ごとに並べ直す。
pub(super) fn fan(points: &[Point]) -> impl Iterator<Item = Point> + '_ {
    points
        .windows(2)
        .skip(1)
        .flat_map(|pair| [points[0], pair[0], pair[1]])
}

/// 凸多角形のうち、画面の座標が`bounds`の内側にある部分。
pub(super) fn clip(mut points: Vec<Point>, [left, top, right, bottom]: Bounds) -> Vec<Point> {
    for (axis, limit, sign) in [
        (0, left, 1.0),
        (0, right, -1.0),
        (1, top, 1.0),
        (1, bottom, -1.0),
    ] {
        let inside = |point: &Point| (point.position[axis] - limit) * sign >= 0.0;
        if points.iter().all(inside) {
            continue;
        }
        let mut clipped = Vec::with_capacity(points.len() + 1);
        for (i, point) in points.iter().enumerate() {
            let next = &points[(i + 1) % points.len()];
            if inside(point) {
                clipped.push(*point);
            }
            if inside(point) != inside(next) {
                clipped.push(cross(point, next, axis, limit));
            }
        }
        points = clipped;
    }
    points
}

/// 線分`a`、`b`の上の、`axis`の座標が`limit`の点。
///
/// 隣り合う多角形が共有する辺で、向きが逆でも同じ結果になるように、端の順序をそろえる。
fn cross(a: &Point, b: &Point, axis: usize, limit: f64) -> Point {
    let (a, b) = if a.position[axis] <= b.position[axis] {
        (a, b)
    } else {
        (b, a)
    };
    let rate = (limit - a.position[axis]) / (b.position[axis] - a.position[axis]);
    let mut position = lerp2(a.position, b.position, rate);
    position[axis] = limit;
    Point {
        position,
        image: lerp2(a.image, b.image, rate),
    }
}

/// 大きさが`(width, height)`の画像のうち、中心から上を0として、右回りに`start`から`end`までの扇形の部分の頂点。
///
/// 単位は1周を1とする。最初の頂点は中心で、続く頂点は画像の縁を右回りに並ぶ。
/// `end - start`は、0より大きく1より小さくなければならない。
pub(super) fn sector((width, height): (f64, f64), start: f64, end: f64) -> Vec<[f64; 2]> {
    use std::f64::consts::TAU;

    let (half_width, half_height) = (width / 2.0, height / 2.0);
    let edge = |turn: f64| {
        let (sin, cos) = (turn * TAU).sin_cos();
        // 中心から、縁の縦と横の辺までの距離のうち、近い方。
        let distance = (half_width / sin.abs()).min(half_height / cos.abs());
        [
            (half_width + sin * distance).clamp(0.0, width),
            (half_height - cos * distance).clamp(0.0, height),
        ]
    };
    let corner = half_width.atan2(half_height) / TAU;
    let corners = [
        (corner, [width, 0.0]),
        (0.5 - corner, [width, height]),
        (0.5 + corner, [0.0, height]),
        (1.0 - corner, [0.0, 0.0]),
    ];
    let first = start.rem_euclid(1.0);
    let last = first + (end - start);
    let mut points = vec![[half_width, half_height], edge(first)];
    for turn in [0.0, 1.0] {
        points.extend(corners.iter().filter_map(|&(corner, point)| {
            let corner = corner + turn;
            (first < corner && corner < last).then_some(point)
        }));
    }
    points.push(edge(last));
    points
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    const SIZE: (f64, f64) = (20.0, 10.0);
    const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    #[track_caller]
    fn assert_near(actual: impl IntoIterator<Item = f64>, expected: impl IntoIterator<Item = f64>) {
        let actual: Vec<_> = actual.into_iter().collect();
        let expected: Vec<_> = expected.into_iter().collect();
        assert_eq!(actual.len(), expected.len());
        let near = |(a, b): (&f64, &f64)| (a - b).abs() < 1e-9;
        assert!(
            actual.iter().zip(&expected).all(near),
            "{actual:?}, {expected:?}"
        );
    }

    fn corners(quad: &Quad) -> Vec<f64> {
        quad.corners.concat()
    }

    fn area_of(points: &[[f64; 2]]) -> f64 {
        let next = points.iter().cycle().skip(1);
        let cross = points
            .iter()
            .zip(next)
            .map(|(a, b)| a[0] * b[1] - a[1] * b[0]);
        cross.sum::<f64>() / 2.0
    }

    #[test]
    fn 回転の向きと中心() {
        // 右回りに90度回すと、右向きが下向きになる。
        let quad = Quad::rotated([100.0, 50.0], SIZE, (5.0, 2.0), (2.0, 3.0), PI / 2.0);
        let expected = [106.0, 40.0, 106.0, 80.0, 76.0, 80.0, 76.0, 40.0];
        assert_near(corners(&quad), expected);
        assert_near(quad.point_at([5.0, 2.0]).position, [100.0, 50.0]);
    }

    #[test]
    fn 反転しても形は変わらない() {
        let quad = Quad::upright([1.0, 2.0], [21.0, 12.0], SIZE);
        for reverse in [(true, false), (false, true), (true, true)] {
            let reversed = quad.reversed(reverse);
            let x = if reverse.0 { 20.0 - 3.0 } else { 3.0 };
            let y = if reverse.1 { 10.0 - 4.0 } else { 4.0 };
            let expected = quad.point_at([x, y]).position;
            assert_near(reversed.point_at([3.0, 4.0]).position, expected);
            assert_eq!(reversed.reversed(reverse), quad);
        }
    }

    #[test]
    fn 画像の外を切っても残りの位置は変わらない() {
        let quad = Quad {
            corners: [[0.0, 0.0], [40.0, 5.0], [35.0, 30.0], [-3.0, 22.0]],
            image: [-4.0, 2.0, 16.0, 14.0],
        };
        let clipped = quad.clip_image([0.0, 0.0, 12.0, 10.0]).unwrap();
        assert_eq!(clipped.image, [0.0, 2.0, 12.0, 10.0]);
        for image in [[0.0, 2.0], [12.0, 10.0], [3.0, 9.0], [7.5, 5.5]] {
            let expected = quad.point_at(image).position;
            assert_near(clipped.point_at(image).position, expected);
        }
        // 切るものがなければ、まったく変わらない。
        assert_eq!(quad.clip_image([-4.0, 2.0, 16.0, 14.0]), Some(quad));
        for bounds in [
            [16.0, 0.0, 30.0, 30.0],
            [-10.0, 0.0, -4.0, 30.0],
            [0.0, 14.0, 9.0, 20.0],
            [0.0, -5.0, 9.0, 2.0],
        ] {
            assert_eq!(quad.clip_image(bounds), None);
        }
    }

    #[test]
    fn 辺が画素の中心を通るときだけ半画素ずらす() {
        let upright = |left: f64, top: f64, right: f64, bottom: f64| {
            Quad::upright([left, top], [right, bottom], SIZE)
        };
        for (quad, expected) in [
            // 軸ごとに決める。
            (upright(0.5, 1.0, 5.5, 4.0), upright(1.0, 1.0, 6.0, 4.0)),
            (upright(0.0, -1.5, 5.0, 4.5), upright(0.0, -1.0, 5.0, 5.0)),
            (upright(0.0, 1.0, 5.0, 4.0), upright(0.0, 1.0, 5.0, 4.0)),
            (upright(0.25, 1.0, 5.25, 4.0), upright(0.25, 1.0, 5.25, 4.0)),
            // 片方の辺だけなら、ずらしても合わない。
            (upright(0.5, 1.0, 5.0, 4.0), upright(0.5, 1.0, 5.0, 4.0)),
        ] {
            assert_eq!(quad.aligned(), expected);
        }
        // 直角に回しても同じ。計算の誤差は無視する。
        for quarter in 0..4 {
            let angle = f64::from(quarter) * PI / 2.0;
            let quad = Quad::rotated([9.0, 9.0], (5.0, 3.0), (2.5, 1.5), (1.0, 1.0), angle);
            for value in corners(&quad.aligned()) {
                assert_near([value], [value.round()]);
            }
        }
        let tilted = Quad::rotated([9.0, 9.0], (5.0, 3.0), (2.5, 1.5), (1.0, 1.0), 0.01);
        assert_eq!(tilted.aligned(), tilted);
    }

    #[test]
    fn 分けた三角形の中の位置のずれは四分の一画素以下になる() {
        let parallelogram = Quad::rotated([3.0, 4.0], SIZE, (1.0, 2.0), (30.0, 40.0), 0.7);
        assert_eq!(parallelogram.divisions(&IDENTITY), 1);
        assert!(parallelogram.is_parallelogram());
        // 変換する行列で拡大することがあるので、小さい四角形のずれも見分ける。
        let mut tiny = Quad::upright([500.0, 0.0], [500.5, 0.5], SIZE);
        assert!(tiny.is_parallelogram());
        tiny.corners[2][0] += 0.01;
        assert!(!tiny.is_parallelogram());
        assert_eq!(tiny.divisions(&IDENTITY), 1);
        for corners in [
            [[10.0, 0.0], [20.0, 0.0], [30.0, 40.0], [0.0, 40.0]],
            [[300.0, 0.0], [310.0, 5.0], [700.0, 600.0], [0.0, 500.0]],
            [[0.0, 0.0], [100.0, 0.0], [0.0, 100.0], [100.0, 100.0]],
        ] {
            let quad = Quad {
                corners,
                image: [0.0, 0.0, SIZE.0, SIZE.1],
            };
            let divisions = quad.divisions(&IDENTITY);
            assert!((2..=MAX_DIVISIONS).contains(&divisions));
            for (x, y) in (0..divisions).flat_map(|x| (0..divisions).map(move |y| (x, y))) {
                for triangle in quad.cell(x, y, divisions).triangles().as_chunks::<3>().0 {
                    // 三角形の辺の中点と重心。
                    for weights in [
                        [0.5, 0.5, 0.0],
                        [0.0, 0.5, 0.5],
                        [0.5, 0.0, 0.5],
                        [1.0 / 3.0; 3],
                    ] {
                        let mean = |value: fn(&Point) -> [f64; 2]| {
                            [0, 1].map(|axis| {
                                let values = triangle.iter().map(|point| value(point)[axis]);
                                values.zip(weights).map(|(a, b)| a * b).sum::<f64>()
                            })
                        };
                        let position = mean(|point| point.position);
                        let expected = quad.point_at(mean(|point| point.image)).position;
                        let error = (position[0] - expected[0]).hypot(position[1] - expected[1]);
                        assert!(error <= 0.25 + 1e-9, "{error}");
                    }
                }
            }
        }
        // 遠近の付く行列でも、画面でのずれは変わらない。`k`が0.005で幅が200なら、画面では正方形になる。
        for k in [0.0, 0.001, 0.005, -0.002] {
            for half_width in [50.0, 110.0, 120.0, 150.0, 200.0] {
                let quad = Quad {
                    corners: [
                        [-100.0, 0.0],
                        [100.0, 0.0],
                        [half_width, 200.0],
                        [-half_width, 200.0],
                    ],
                    image: [0.0, 0.0, SIZE.0, SIZE.1],
                };
                // 台形がずれる向き(横)に垂直な遠近と、平行な遠近。
                let kx = k * 0.6;
                let vertical = [
                    [1.0, 0.0, 0.0],
                    [150.0 * k, 1.0 + 10.0 * k, k],
                    [150.0, 10.0, 1.0],
                ];
                let horizontal = [
                    [1.0 + 150.0 * kx, 10.0 * kx, kx],
                    [0.0, 1.0, 0.0],
                    [150.0, 10.0, 1.0],
                ];
                for matrix in [vertical, horizontal] {
                    let divisions = quad.divisions(&matrix);
                    assert!((2..MAX_DIVISIONS).contains(&divisions), "{divisions}");
                    let screen = |position: [f64; 2]| {
                        let [x, y, w] = transform(&matrix, position);
                        [x / w, y / w]
                    };
                    for (x, y) in (0..divisions).flat_map(|x| (0..divisions).map(move |y| (x, y))) {
                        // 2つの三角形が共有する辺の中点で、ずれが最も大きくなる。
                        let [_, b, c, ..] = quad.cell(x, y, divisions).triangles();
                        let middle = |a: [f64; 2], b: [f64; 2]| lerp2(a, b, 0.5);
                        let actual = screen(middle(b.position, c.position));
                        let expected = screen(quad.point_at(middle(b.image, c.image)).position);
                        let error = (actual[0] - expected[0]).hypot(actual[1] - expected[1]);
                        assert!(error <= 0.25 + 1e-9, "{k}, {half_width}: {error}");
                    }
                }
            }
        }
        // 分ける数の期待値。`twist`は横に100で、画面で動く長さは、遠近がなければ100、
        // `w = 1 + x / 1000`なら、左上の角(`w = 0.9`)での100 / 0.9^2 = 123.5が最も長い。
        let quad = Quad {
            corners: [[-100.0, 0.0], [100.0, 0.0], [50.0, 200.0], [-50.0, 200.0]],
            image: [0.0, 0.0, SIZE.0, SIZE.1],
        };
        assert_eq!(quad.divisions(&IDENTITY), 10);
        let matrix = [[1.0, 0.0, 0.001], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        assert_eq!(quad.divisions(&matrix), 12);
        // 縦と横を入れ替えて、縦にずれる四角形にしたもの。
        let swap = |[x, y]: [f64; 2]| [y, x];
        let quad = Quad {
            corners: quad.corners.map(swap),
            image: quad.image,
        };
        assert_eq!(quad.divisions(&IDENTITY), 10);
        let matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.001], [0.0, 0.0, 1.0]];
        assert_eq!(quad.divisions(&matrix), 12);
        // 視点の後ろに回る行列と、計算できない行列では、上限にする。
        let trapezoid = Quad {
            corners: [[10.0, 0.0], [20.0, 0.0], [30.0, 40.0], [0.0, 40.0]],
            image: [0.0, 0.0, SIZE.0, SIZE.1],
        };
        for matrix in [
            [[1.0, 0.0, 0.0], [0.0, 1.0, -0.03], [0.0, 0.0, 1.0]],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]],
            [[f64::MAX, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        ] {
            assert_eq!(trapezoid.divisions(&matrix), MAX_DIVISIONS);
        }
        // 極端な形でも、数を抑える。
        let huge = Quad {
            corners: [[0.0, 0.0], [1e30, 0.0], [0.0, 1e30], [1e30, 1e30]],
            image: [0.0, 0.0, 1.0, 1.0],
        };
        assert_eq!(huge.divisions(&IDENTITY), MAX_DIVISIONS);
    }

    #[test]
    fn 画素の中心が縁に近いときだけ縁から離す() {
        const MIN: f64 = 1.0 / 256.0;
        let upright = |left_top, right_bottom| Quad::upright(left_top, right_bottom, SIZE);
        // 縁が画素の境に合えば、拡大率によらず、並べても離さない。
        for end in [[41.0, 7.0], [40001.0, 40002.0]] {
            let quad = upright([1.0, 2.0], end);
            assert_eq!(quad.margin(false), [0.0; 2]);
            assert_eq!(quad.margin(true), [0.0; 2]);
        }
        // 縁が画素の中心から離れていれば、離さない。並べると、離れない場所もある。
        // 拡大すると、離す距離は、計算の誤差の分だけになる。
        let quad = upright([1.25, 2.25], [41.25, 32.25]);
        assert_eq!(quad.margin(false), [0.0; 2]);
        assert_eq!(quad.margin(true), [MIN; 2]);
        // 横を1/4、縦を1/2に縮めると、画面の1/256画素の分は、画像の4/256と2/256画素になる。
        let quad = upright([1.25, 2.25], [6.25, 7.25]);
        assert_eq!(quad.margin(false), [0.0; 2]);
        assert_near(quad.margin(true), [4.0 * MIN, 2.0 * MIN]);
        // 4辺のどれか1つでも、画素の中心までが2/256画素より近ければ、その向きだけ離す。
        for (near, far) in [(0.5, 0.51), (0.507, 0.508), (0.493, 0.492)] {
            for (quad, expected) in [
                (
                    upright([1.0 + near, 2.25], [6.0 + far, 7.25]),
                    [true, false],
                ),
                (
                    upright([1.0 + far, 2.25], [6.0 + near, 7.25]),
                    [true, false],
                ),
                (
                    upright([1.25, 2.0 + near], [6.25, 7.0 + far]),
                    [false, true],
                ),
                (
                    upright([1.25, 2.0 + far], [6.25, 7.0 + near]),
                    [false, true],
                ),
                (
                    upright([1.0 + far, 2.0 + far], [6.0 + far, 7.0 + far]),
                    [false; 2],
                ),
            ] {
                assert_eq!(quad.margin(false).map(|margin| margin > 0.0), expected);
                // 画像を1/4回転しても、画像の縦と横の向きで決まる。
                let turned = Quad {
                    corners: quad.corners.map(|[x, y]| [-y, x]),
                    ..quad
                };
                assert_eq!(turned.margin(false).map(|margin| margin > 0.0), expected);
            }
        }
        // 反転しても同じ。
        for reverse in [(true, false), (false, true), (true, true)] {
            let quad = upright([1.5, 2.25], [6.5, 7.25]).reversed(reverse);
            assert_near(quad.margin(false), [4.0 * MIN, 0.0]);
            let turned = Quad {
                corners: quad.corners.map(|[x, y]| [-y, x]),
                ..quad
            };
            assert_near(turned.margin(false), [4.0 * MIN, 0.0]);
        }
        // 縁の片方だけが画素の境に合っても、もう片方が画素の中心に近ければ離す。並べても、向きごとに決める。
        for (left_top, right_bottom) in [([1.0, 2.0], [6.5, 7.0]), ([1.5, 2.0], [6.0, 7.0])] {
            for repeated in [false, true] {
                let [x, y] = upright(left_top, right_bottom).margin(repeated);
                assert!(x > 0.0);
                assert_eq!(y, 0.0);
            }
        }
        // 並べるときは、画素の境から少しずれただけでも離す。
        let margin = upright([1.0, 2.0], [6.05, 7.05]).margin(true);
        assert!(margin.iter().all(|value| *value > 0.0));
        // 大きく拡大すると、画素の中心が離れていても、画像の座標では縁に近い。
        let quad = upright([1.25, 2.25], [2001.25, 1002.25]);
        assert_eq!(quad.margin(false), [MIN; 2]);
        // 傾いていれば、必ず離す。
        let quad = Quad::rotated([1.0, 2.0], SIZE, (0.0, 0.0), (0.25, 0.5), 0.6);
        assert_near(quad.margin(false), [4.0 * MIN, 2.0 * MIN]);
        // 面積がなくても、無限大や非数にならない。
        for end in [[1.25, 9.0], [1.25, 2.0]] {
            assert_eq!(upright([1.25, 2.0], end).margin(true)[0], MIN);
            assert!(
                upright([1.5, 2.0], end)
                    .margin(false)
                    .iter()
                    .all(|value| value.is_finite())
            );
        }
        assert_eq!(
            inset([0.0, 0.0, 8.0, 2.0], [1.0, 5.0]),
            [1.0, 1.0, 7.0, 1.0]
        );
    }

    #[test]
    fn 範囲を覆うタイルを数える() {
        let lattice = |size: (f64, f64), rate: f64, angle: f64| {
            let quad = Quad::rotated([30.0, 20.0], size, (0.0, 0.0), (rate, rate), angle);
            Lattice::new(&quad)
        };
        let covering = lattice((10.0, 5.0), 1.0, 0.0).covering([25.0, 20.0, 61.0, 40.0]);
        assert_eq!(covering, Some((-1..4, 0..4)));
        // 範囲の角のどれも、覆うタイルの中にある。
        let tilted = lattice((10.0, 5.0), 0.7, 0.4);
        let area = [-13.0, 7.0, 90.0, 60.0];
        let (columns, rows) = tilted.covering(area).unwrap();
        let mut points = Vec::new();
        for row in rows {
            for column in columns.clone() {
                let corners = tilted.corners(column as f64, row as f64, [0.0; 4]);
                points.extend(fan(&clip(corners, area)).map(|point| point.position));
            }
        }
        let sum: f64 = points
            .as_chunks::<3>()
            .0
            .iter()
            .map(|triangle| area_of(triangle))
            .sum();
        assert!((sum - 103.0 * 53.0).abs() < 1e-6, "{sum}");
        // 数の上限。
        let pixel = lattice((1.0, 1.0), 1.0, 0.0);
        let limit = pixel.covering([0.0, 0.0, 4096.0, 2048.0]);
        assert_eq!(limit, Some((-30..4066, -20..2028)));
        assert_eq!(pixel.covering([0.0, 0.0, 4096.0, 2049.0]), None);
        // 片方か両方の辺の長さが0になる。
        for size in [(200.0, 1.0), (1.0, 200.0), (1.0, 1.0)] {
            for angle in [0.0, 0.3] {
                assert_eq!(lattice(size, 1e-15, angle).covering(area), None);
            }
        }
        // 桁落ちで、範囲の両端が同じになる。
        let huge = Quad::rotated([8.0, 8.0], (2.0, 2.0), (2.0, 2.0), (1e18, 1e18), 0.0);
        let covering = Lattice::new(&huge).covering([0.0, 0.0, 16.0, 16.0]);
        assert_eq!(covering, None);
        for rate in [(1e18, 1.0), (1.0, 1e18)] {
            let huge = Quad::rotated([8.0, 8.0], (2.0, 2.0), (2.0, 2.0), rate, 0.0);
            let covering = Lattice::new(&huge).covering([0.0, 0.0, 16.0, 16.0]);
            assert_eq!(covering, None);
        }
    }

    #[test]
    fn 多角形を矩形で切る() {
        let quad = Quad::rotated([0.0, 0.0], SIZE, (10.0, 5.0), (1.0, 1.0), 0.6);
        let points = |quad: &Quad| -> Vec<Point> {
            let [left, top, right, bottom] = quad.image;
            [[left, top], [right, top], [right, bottom], [left, bottom]]
                .map(|image| quad.point_at(image))
                .to_vec()
        };
        // 完全に内側と、完全に外側。
        let all = [-50.0, -50.0, 50.0, 50.0];
        assert_eq!(clip(points(&quad), all), points(&quad));
        assert!(clip(points(&quad), [20.0, -50.0, 50.0, 50.0]).is_empty());
        // 4つに分けて切った部分の、面積の合計は変わらない。
        let bounds = [
            [-50.0, -50.0, 1.0, 2.0],
            [1.0, -50.0, 50.0, 2.0],
            [-50.0, 2.0, 1.0, 50.0],
            [1.0, 2.0, 50.0, 50.0],
        ];
        let mut sum = 0.0;
        for bounds in bounds {
            let clipped = clip(points(&quad), bounds);
            for point in &clipped {
                let [x, y] = point.position;
                assert!(
                    (bounds[0]..=bounds[2]).contains(&x) && (bounds[1]..=bounds[3]).contains(&y)
                );
                assert_near(quad.point_at(point.image).position, point.position);
            }
            let triangles: Vec<_> = fan(&clipped).map(|point| point.position).collect();
            sum += triangles
                .as_chunks::<3>()
                .0
                .iter()
                .map(|triangle| area_of(triangle))
                .sum::<f64>();
        }
        assert_near([sum], [200.0]);
        assert_eq!(fan(&[]).count(), 0);
    }

    #[test]
    fn 隣り合う多角形の切った点は正確に一致する() {
        let point = |x: f64, y: f64| Point {
            position: [x, y],
            image: [0.0; 2],
        };
        let (a, b) = (point(0.1, 0.7), point(9.3, 5.9));
        for limit in [0.3, 1.7, 9.2] {
            assert_eq!(cross(&a, &b, 0, limit), cross(&b, &a, 0, limit));
            assert_eq!(cross(&a, &b, 0, limit).position[0], limit);
        }
    }

    #[test]
    fn 扇形の頂点() {
        // 45度は、横長の画像の上の辺に当たる。
        let points = sector(SIZE, 0.0, 0.125);
        assert_near(points.concat(), [10.0, 5.0, 10.0, 0.0, 15.0, 0.0]);
        // 真右から真下まで。右下の角を通る。
        let points = sector(SIZE, 0.25, 0.5);
        let expected = [10.0, 5.0, 20.0, 5.0, 20.0, 10.0, 10.0, 10.0];
        assert_near(points.concat(), expected);
        // 真上をまたぐ。左上と右上の角を通る。1周ずらしても同じ。
        for turn in [-3.0, -1.0, 0.0, 5.0] {
            let points = sector(SIZE, 0.75 + turn, 1.25 + turn);
            let expected = [10.0, 5.0, 0.0, 5.0, 0.0, 0.0, 20.0, 0.0, 20.0, 5.0];
            assert_near(points.concat(), expected);
        }
        // 2つに分けた面積の合計は、画像の面積になる。
        for start in [0.0, 0.1, 0.3, 0.62, 0.97] {
            for size in [0.01, 0.2, 0.5, 0.77, 0.99] {
                let end = start + size;
                let sum =
                    area_of(&sector(SIZE, start, end)) + area_of(&sector(SIZE, end, start + 1.0));
                assert_near([sum], [200.0]);
            }
        }
    }
}
