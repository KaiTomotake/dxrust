//! 文字列の中の座標から、描画先の座標への変換。
//!
//! 「行の座標」は、横書きの`FontResource::layout`が渡す座標で、文字の並ぶ向きがX、行の並ぶ向きがYになる。
//! 縦書きでは、これを時計回りに90度回し、右上を原点に近付けたものが「文字列の座標」になる。横書きでは同じである。

/// 座標。XとYの順。
pub(super) type Point = [f64; 2];

/// 左、上、右、下の順に並べた矩形。
pub(super) type Bounds = [f64; 4];

/// 自由変形で、縦と横を分ける数。原典の`Graphics_D3D11_DrawModiTex`が、縦横に8個ずつ並べる頂点に当たる。
const DIVISION_NUM: usize = 7;

/// 文字列の置き方。
#[derive(Debug, Clone)]
pub(super) struct Placement {
    /// 縦書きなら、最初の行の右端のX座標。横書きなら`None`。
    line_right: Option<f64>,
    shape: Shape,
}

#[derive(Debug, Clone)]
enum Shape {
    /// X座標とY座標を求める係数。文字列の座標のX、Y、1を順に掛けて足す。
    Affine([[f64; 3]; 2]),
    /// 文字列の座標の`area`を、四角形に合わせる。
    Quad {
        /// 左上、右上、右下、左下の順。
        points: [Point; 4],
        area: Bounds,
        /// 縦と横を分ける数。
        division_num: usize,
    },
}

/// 四角形の角。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PlacedCorner {
    /// 行の座標。
    pub(super) local: Point,
    /// 描画先の座標。
    pub(super) screen: Point,
}

impl Placement {
    /// 左上を`origin`にし、`ex_rate`倍に拡大する。
    pub(super) fn extend(line_right: Option<f64>, origin: Point, ex_rate: Point) -> Self {
        Self {
            line_right,
            shape: Shape::Affine([[ex_rate[0], 0.0, origin[0]], [0.0, ex_rate[1], origin[1]]]),
        }
    }

    /// 行の座標の`center`を`origin`に置き、そこを中心に、`ex_rate`倍に拡大してから、`angle`だけ時計回りに回す。
    pub(super) fn rotate(
        line_right: Option<f64>,
        origin: Point,
        ex_rate: Point,
        center: Point,
        angle: f64,
    ) -> Self {
        let mut placement = Self::extend(line_right, [0.0; 2], ex_rate);
        let [x, y] = placement.to_block(center);
        let (sin, cos) = angle.sin_cos();
        let [rate_x, rate_y] = ex_rate;
        let row = |a: f64, b: f64, origin: f64| {
            let (a, b) = (a * rate_x, b * rate_y);
            [a, b, origin - a * x - b * y]
        };
        placement.shape = Shape::Affine([row(cos, -sin, origin[0]), row(sin, cos, origin[1])]);
        placement
    }

    /// 文字列の座標の`area`を、左上、右上、右下、左下の順に並べた`points`の四角形に合わせる。はみ出す部分は描かない。
    pub(super) fn quad(line_right: Option<f64>, points: [Point; 4], area: Bounds) -> Self {
        let [a, b, c, d] = points;
        let is_parallelogram = (0..2).all(|axis| b[axis] - a[axis] == c[axis] - d[axis]);
        Self {
            line_right,
            shape: Shape::Quad {
                points,
                area,
                // 平行四辺形では、2つの三角形で正しく描ける。
                division_num: if is_parallelogram { 1 } else { DIVISION_NUM },
            },
        }
    }

    /// 行の座標を、文字列の座標にする。
    pub(super) fn to_block(&self, [x, y]: Point) -> Point {
        match self.line_right {
            Some(right) => [right - y, x],
            None => [x, y],
        }
    }

    fn to_local(&self, [x, y]: Point) -> Point {
        match self.line_right {
            Some(right) => [y, right - x],
            None => [x, y],
        }
    }

    /// 行の座標の`rect`を描く四角形を返す。四角形の角は、左上、右上、左下、右下の順。
    pub(super) fn quads(&self, rect: Bounds) -> Vec<[PlacedCorner; 4]> {
        let [left, top, right, bottom] = rect;
        match &self.shape {
            Shape::Affine(rows) => {
                let corners = [[left, top], [right, top], [left, bottom], [right, bottom]];
                vec![corners.map(|local| {
                    let [x, y] = self.to_block(local);
                    let screen = rows.map(|[a, b, origin]| a * x + b * y + origin);
                    PlacedCorner { local, screen }
                })]
            }
            Shape::Quad {
                points,
                area,
                division_num,
            } => {
                let (start, end) = (self.to_block([left, top]), self.to_block([right, bottom]));
                let [columns, rows] = [0, 1].map(|axis| {
                    let range = (
                        start[axis].min(end[axis]).max(area[axis]),
                        start[axis].max(end[axis]).min(area[axis + 2]),
                    );
                    cuts(range, (area[axis], area[axis + 2]), *division_num)
                });
                let corner = |x: f64, y: f64| {
                    let u = (x - area[0]) / (area[2] - area[0]);
                    let v = (y - area[1]) / (area[3] - area[1]);
                    PlacedCorner {
                        local: self.to_local([x, y]),
                        screen: interpolate(points, u, v),
                    }
                };
                rows.windows(2)
                    .flat_map(|row| columns.windows(2).map(move |column| (row, column)))
                    .map(|(row, column)| {
                        [
                            corner(column[0], row[0]),
                            corner(column[1], row[0]),
                            corner(column[0], row[1]),
                            corner(column[1], row[1]),
                        ]
                    })
                    .collect()
            }
        }
    }
}

/// `range`を、`area`を`division_num`個に等分する位置で分ける。両端を含む。空の範囲なら、何も返さない。
fn cuts(
    (start, end): (f64, f64),
    (area_start, area_end): (f64, f64),
    division_num: usize,
) -> Vec<f64> {
    if start >= end {
        return Vec::new();
    }
    let lines = (1..division_num)
        .map(|i| area_start + (area_end - area_start) * i as f64 / division_num as f64)
        .filter(|line| start < *line && *line < end);
    std::iter::once(start)
        .chain(lines)
        .chain(std::iter::once(end))
        .collect()
}

/// 四角形の中の、横に`u`、縦に`v`の割合の位置。
fn interpolate([a, b, c, d]: &[Point; 4], u: f64, v: f64) -> Point {
    let mix = |start: f64, end: f64, rate: f64| start * (1.0 - rate) + end * rate;
    [0, 1].map(|axis| mix(mix(a[axis], b[axis], u), mix(d[axis], c[axis], u), v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screens(placement: &Placement, rect: Bounds) -> [Point; 4] {
        let quads = placement.quads(rect);
        assert_eq!(quads.len(), 1);
        let [left, top, right, bottom] = rect;
        let locals = quads[0].map(|corner| corner.local);
        assert_eq!(
            locals,
            [[left, top], [right, top], [left, bottom], [right, bottom]]
        );
        quads[0].map(|corner| corner.screen)
    }

    #[track_caller]
    fn assert_near(actual: [Point; 4], expected: [Point; 4]) {
        for (actual, expected) in actual.iter().zip(expected) {
            for (actual, expected) in actual.iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-9, "{actual}と{expected}");
            }
        }
    }

    #[test]
    fn 横書きを拡大する() {
        let placement = Placement::extend(None, [100.0, 50.0], [2.0, 3.0]);
        assert_eq!(
            screens(&placement, [1.0, 2.0, 4.0, 6.0]),
            [[102.0, 56.0], [108.0, 56.0], [102.0, 68.0], [108.0, 68.0]]
        );
    }

    #[test]
    fn 縦書きは時計回りに90度回して拡大する() {
        // 行の座標の(1, 2)は、右端が10なら、文字列の座標の(8, 1)になる。
        let placement = Placement::extend(Some(10.0), [100.0, 50.0], [2.0, 3.0]);
        assert_eq!(
            screens(&placement, [1.0, 2.0, 4.0, 6.0]),
            [[116.0, 53.0], [116.0, 62.0], [108.0, 53.0], [108.0, 62.0]]
        );
    }

    #[test]
    fn 横書きを中心で回す() {
        let angle = std::f64::consts::FRAC_PI_2;
        let placement = Placement::rotate(None, [100.0, 50.0], [2.0, 3.0], [1.0, 2.0], angle);
        // 中心からの差は(0, 0)から(3, 4)。拡大すると(6, 12)、時計回りに90度回すと(-12, 6)になる。
        assert_near(
            screens(&placement, [1.0, 2.0, 4.0, 6.0]),
            [[100.0, 50.0], [100.0, 56.0], [88.0, 50.0], [88.0, 56.0]],
        );
    }

    #[test]
    fn 縦書きを中心で回す() {
        // 回さなければ、中心からの差(3, 4)は、縦書きで(-4, 3)になり、拡大すると(-8, 9)になる。
        let placement = Placement::rotate(Some(10.0), [100.0, 50.0], [2.0, 3.0], [1.0, 2.0], 0.0);
        assert_near(
            screens(&placement, [1.0, 2.0, 4.0, 6.0]),
            [[100.0, 50.0], [100.0, 59.0], [92.0, 50.0], [92.0, 59.0]],
        );
        // さらに90度回すと、(-9, -8)になる。
        let angle = std::f64::consts::FRAC_PI_2;
        let placement = Placement::rotate(Some(10.0), [100.0, 50.0], [2.0, 3.0], [1.0, 2.0], angle);
        assert_near(
            screens(&placement, [1.0, 2.0, 4.0, 6.0]),
            [[100.0, 50.0], [91.0, 50.0], [100.0, 42.0], [91.0, 42.0]],
        );
    }

    #[test]
    fn 平行四辺形は分けずに合わせる() {
        let points = [[0.0, 0.0], [20.0, 10.0], [30.0, 40.0], [10.0, 30.0]];
        let placement = Placement::quad(None, points, [0.0, 0.0, 10.0, 10.0]);
        assert_near(
            screens(&placement, [0.0, 5.0, 10.0, 10.0]),
            [[5.0, 15.0], [25.0, 25.0], [10.0, 30.0], [30.0, 40.0]],
        );
    }

    #[test]
    fn 四角形からはみ出す部分を切り取る() {
        let points = [[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]];
        let placement = Placement::quad(None, points, [0.0, 0.0, 10.0, 10.0]);
        let quads = placement.quads([-1.0, -2.0, 11.0, 12.0]);
        assert_eq!(quads.len(), 1);
        assert_eq!(quads[0][0].local, [0.0, 0.0]);
        assert_eq!(quads[0][3].local, [10.0, 10.0]);
        assert_eq!(quads[0][3].screen, [10.0, 20.0]);
        assert!(placement.quads([10.0, 0.0, 12.0, 5.0]).is_empty());
        assert!(placement.quads([0.0, -3.0, 5.0, 0.0]).is_empty());
    }

    #[test]
    fn 台形は格子の線で分ける() {
        let points = [[10.0, 0.0], [20.0, 0.0], [30.0, 28.0], [0.0, 28.0]];
        let placement = Placement::quad(None, points, [0.0, 0.0, 14.0, 7.0]);
        // 横は2ごと、縦は1ごとに線がある。横は4と6、縦は2の線で分かれる。
        let quads = placement.quads([3.0, 1.0, 7.0, 3.0]);
        let locals: Vec<_> = quads.iter().map(|q| (q[0].local, q[3].local)).collect();
        assert_eq!(
            locals,
            [
                ([3.0, 1.0], [4.0, 2.0]),
                ([4.0, 1.0], [6.0, 2.0]),
                ([6.0, 1.0], [7.0, 2.0]),
                ([3.0, 2.0], [4.0, 3.0]),
                ([4.0, 2.0], [6.0, 3.0]),
                ([6.0, 2.0], [7.0, 3.0]),
            ]
        );
        // 縦の位置が2/7の線は、左端が10 - 20/7、右端が20 + 20/7。その4/14の位置になる。
        let (left, right) = (10.0 - 20.0 / 7.0, 20.0 + 20.0 / 7.0);
        let [x, y] = quads[0][3].screen;
        assert!((x - (left + (right - left) * 4.0 / 14.0)).abs() < 1e-9);
        assert!((y - 8.0).abs() < 1e-9);
    }

    #[test]
    fn 縦書きを四角形に合わせる() {
        // 文字列の座標は、横が-10から10、縦が0から40。
        let points = [[0.0, 0.0], [20.0, 0.0], [20.0, 40.0], [0.0, 40.0]];
        let placement = Placement::quad(Some(10.0), points, [-10.0, 0.0, 10.0, 40.0]);
        let quads = placement.quads([5.0, 2.0, 9.0, 6.0]);
        assert_eq!(quads.len(), 1);
        // 行の座標の(5, 6)が左上、(9, 2)が右下になる。
        assert_eq!(quads[0][0].local, [5.0, 6.0]);
        assert_eq!(quads[0][0].screen, [14.0, 5.0]);
        assert_eq!(quads[0][3].local, [9.0, 2.0]);
        assert_eq!(quads[0][3].screen, [18.0, 9.0]);
    }
}
