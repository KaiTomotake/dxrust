//! 縁を滑らかにする図形を、三角形に分ける計算。
//!
//! 図形は、塗りつぶしたときの縁の線で表す。縁から外側への距離を「ずれ」と呼び、内側では負になる。
//! 縁の不透明度は、ずれが0.5の線で0、-0.5の線で1とし、その間を線形に変える。
//! 画素の中心での値が、画素のうち図形に入る割合に近くなる。

use std::f64::consts::TAU;

type Point = [f64; 2];

/// 三角形の頂点。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MeshVertex {
    pub(super) position: Point,
    /// 2つの値の積が不透明度になる。どちらも0から1の範囲である。
    pub(super) coverage: Point,
    /// 1から積を引いた値を、不透明度にするか。
    pub(super) inverse: bool,
}

/// 三角形ごとに3つずつ並ぶ頂点。三角形どうしは重ならない。
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Mesh(pub(super) Vec<MeshVertex>);

/// 縁を滑らかにする幅の半分。
const EDGE: f64 = 0.5;

/// 枠の線の中心のずれ。太さが1の線が、図形の内側にちょうど接する。
const LINE_CENTER: f64 = -0.5;

/// 縁を動かして辺の長さがちょうど0になるときに、計算の誤差で負になってもよい長さ。
/// 太さが1の線の、両端の辺がこれに当たる。
const TOLERANCE: f64 = 1e-6;

/// 塗りつぶすか、枠を描くか。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Style {
    Fill,
    /// 枠の線の太さの半分。0.5以上。
    Line(f64),
}

impl Style {
    /// 太さが1より小さい線は、1として扱う。
    ///
    /// 1よりわずかに太い線も同じにする。頂点の座標の丸めより細い帯ができて、画素が重なるのを防ぐ。
    pub(super) fn line(thickness: f32) -> Self {
        let thickness = f64::from(thickness);
        Self::Line(if thickness < 1.01 {
            0.5
        } else {
            thickness / 2.0
        })
    }
}

/// 角の位置と、ずれに応じて動く向き。
#[derive(Debug, Clone, Copy)]
struct Corner {
    point: Point,
    /// ずれが1増えるごとの移動量。前後の辺から等しい距離を保つ。
    miter: Point,
    /// 直角にとがった角なら、前と後の辺の、外側への向き。
    right_angle: Option<(Point, Point)>,
}

/// 円弧の上の点。
#[derive(Debug, Clone, Copy)]
struct ArcPoint {
    center: Point,
    radius: Point,
    /// 円弧の中心から見た向き。
    direction: Point,
    /// 円弧がなくなるほど内側での、角の向き。
    quadrant: Point,
}

/// 多角形の辺を延ばした直線。
#[derive(Debug, Clone, Copy)]
struct Edge {
    point: Point,
    /// 外側への向き。
    normal: Point,
}

impl Edge {
    /// `start`から`end`への辺。2つの点が同じであってはならない。
    fn new(start: Point, end: Point) -> Self {
        let [x, y] = sub(end, start);
        let length = x.hypot(y);
        Self {
            point: start,
            normal: [y / length, -x / length],
        }
    }

    /// 直線から外側への距離。
    fn distance(&self, point: Point) -> f64 {
        dot(sub(point, self.point), self.normal)
    }

    /// 直線からの距離が`to`から`from`までで、長さの半分が`length`の帯。
    fn strip(&self, from: f64, to: f64, length: f64) -> Vec<Point> {
        let [x, y] = self.normal;
        let along = scale([-y, x], length);
        let at = |distance| add(self.point, scale(self.normal, distance));
        vec![
            add(at(from), along),
            sub(at(from), along),
            sub(at(to), along),
            add(at(to), along),
        ]
    }
}

/// へこみのない多角形のうち、`value`が0以上の部分。`value`は座標の1次式でなければならない。
fn clip(polygon: &[Point], value: impl Fn(Point) -> f64) -> Vec<Point> {
    let mut result = Vec::with_capacity(polygon.len() + 1);
    for (i, &point) in polygon.iter().enumerate() {
        let next = polygon[(i + 1) % polygon.len()];
        let (a, b) = (value(point), value(next));
        if a >= 0.0 {
            result.push(point);
        }
        if (a > 0.0 && b < 0.0) || (a < 0.0 && b > 0.0) {
            result.push(add(point, scale(sub(next, point), a / (a - b))));
        }
    }
    result
}

/// 閉じた縁の線。画面の上で時計回りに並ぶ。
enum Outline {
    Polygon(Vec<Corner>),
    /// へこみのない曲線。`half_size`は、囲む矩形の幅と高さの半分。
    Curve {
        points: Vec<ArcPoint>,
        half_size: Point,
    },
}

impl Outline {
    /// 角を順に結んだ多角形。面積がほとんどないときと、辺が交差するときは`None`。
    fn polygon(points: &[Point]) -> Option<Self> {
        let count = points.len();
        let next = |i: usize| (i + 1) % count;
        let area: f64 = (0..count)
            .map(|i| cross(points[i], points[next(i)]))
            .sum::<f64>();
        let mut points = points.to_vec();
        if area < 0.0 {
            points.reverse();
        }
        let normals = (0..count)
            .map(|i| {
                let [x, y] = sub(points[next(i)], points[i]);
                let length = x.hypot(y);
                (length > 0.0).then(|| [y / length, -x / length])
            })
            .collect::<Option<Vec<_>>>()?;
        let mut reflex_num = 0;
        let corners = (0..count)
            .map(|i| {
                let (previous, next) = (normals[(i + count - 1) % count], normals[i]);
                let (cosine, sine) = (dot(previous, next), cross(previous, next));
                reflex_num += u32::from(sine < 0.0);
                // 折り返す角では、`miter`が決まらない。
                (cosine > -1.0 + 1e-9).then(|| Corner {
                    point: points[i],
                    miter: scale(add(previous, next), 1.0 / (1.0 + cosine)),
                    right_angle: (cosine.abs() < 1e-3 && sine > 0.0).then_some((previous, next)),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        // 四角形までなら、へこんだ角が2つ以上あるのは、辺が交差するときである。
        (reflex_num <= 1).then_some(Self::Polygon(corners))
    }

    /// `(x1, y1)`と`(x2, y2)`を対角とする矩形。`x1 < x2`、`y1 < y2`でなければならない。
    fn rect([x1, y1]: Point, [x2, y2]: Point) -> Option<Self> {
        Self::polygon(&[[x1, y1], [x2, y1], [x2, y2], [x1, y2]])
    }

    fn len(&self) -> usize {
        match self {
            Self::Polygon(corners) => corners.len(),
            Self::Curve { points, .. } => points.len(),
        }
    }

    /// `index`番目の角を、ずれが`offset`になるように動かした点。
    fn at(&self, index: usize, offset: f64) -> Point {
        match self {
            Self::Polygon(corners) => {
                let Corner { point, miter, .. } = corners[index];
                add(point, scale(miter, offset))
            }
            Self::Curve { points, .. } => {
                let point = points[index];
                std::array::from_fn(|axis| {
                    let radius = point.radius[axis] + offset;
                    // 円弧の半径より内側にずらすと、とがった角になる。
                    let direction = if radius >= 0.0 {
                        point.direction[axis]
                    } else {
                        point.quadrant[axis]
                    };
                    point.center[axis] + radius * direction
                })
            }
        }
    }

    /// 直角の角をずれ`inside`まで動かした点から、`normal`の向きにずれ`value`まで進んだ点。
    fn beside_corner(&self, index: usize, inside: f64, value: f64, normal: Point) -> Point {
        add(self.at(index, inside), scale(normal, value - inside))
    }

    /// 縁を`offset`だけ動かしても、辺の向きが変わらないか。
    fn is_valid(&self, offset: f64) -> bool {
        match self {
            Self::Polygon(corners) => (0..corners.len()).all(|i| {
                let next = (i + 1) % corners.len();
                let edge = sub(corners[next].point, corners[i].point);
                let moved = sub(self.at(next, offset), self.at(i, offset));
                // 座標が大きければ、それに比例した誤差も認める。
                let [x, y] = corners[i].point;
                let tolerance = TOLERANCE.max((x.abs() + y.abs()) * 1e-14);
                dot(moved, edge) >= -tolerance * edge[0].hypot(edge[1])
            }),
            Self::Curve { half_size, .. } => {
                half_size.iter().all(|size| size + offset >= -TOLERANCE)
            }
        }
    }

    /// 長方形とみなせるか。直角と、向かい合う辺の長さからの差は、単精度の座標の丸めと、画素に影響しない分だけを
    /// 認める。
    fn is_rect(&self) -> bool {
        self.rect_size().is_some()
    }

    /// 長方形とみなせれば、最初の辺と次の辺の長さ。向かい合う辺のうち、短い方で測る。
    fn rect_size(&self) -> Option<[f64; 2]> {
        let Self::Polygon(corners) = self else {
            return None;
        };
        let &[a, b, c, d] = corners.as_slice() else {
            return None;
        };
        let sides = [(a, b), (b, c), (c, d), (d, a)].map(|(from, to)| sub(to.point, from.point));
        let [ab, bc, cd, da] = sides.map(|[x, y]| x.hypot(y));
        // 1つの辺を隣の辺に垂直な直線へ写したときの、ずれの長さ。短い辺では、丸めによる傾きが大きくなる。
        let right_angled = (0..4).all(|i| {
            let (side, next) = (sides[i], sides[(i + 1) % 4]);
            let (length, next_length) = (side[0].hypot(side[1]), next[0].hypot(next[1]));
            dot(side, next).abs()
                < 1e-3 * length.max(next_length) * length.min(next_length).max(1.0)
        });
        (right_angled && (ab - cd).abs() < 0.01 && (bc - da).abs() < 0.01)
            .then_some([ab.min(cd), bc.min(da)])
    }

    /// 長方形の、1画素より短い辺を1画素に広げる。不透明度に掛ける値も返す。
    ///
    /// 丸めの誤差で結果が変わらないように、わずかに長い辺も、正確に1画素にする。
    fn widen(self, style: Style) -> Option<(Self, f64)> {
        const LIMIT: f64 = 1.001;
        let Some(size) = self.rect_size().filter(|size| size[0].min(size[1]) < LIMIT) else {
            return Some((self, 1.0));
        };
        let Self::Polygon(corners) = &self else {
            return Some((self, 1.0));
        };
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| corners[i].point);
        let center = scale(add(add(a, c), add(b, d)), 0.25);
        // 長い方の辺の向きに合わせる。
        let unit = |vector: Point| scale(vector, 1.0 / vector[0].hypot(vector[1]));
        let along = if size[0] > size[1] {
            unit(sub(b, a))
        } else {
            let [x, y] = unit(sub(c, b));
            [y, -x]
        };
        let across = [-along[1], along[0]];
        let [width, height] = size.map(|size| if size < LIMIT { 0.5 } else { size / 2.0 });
        let corner = |x: f64, y: f64| {
            add(
                center,
                add(scale(along, x * width), scale(across, y * height)),
            )
        };
        let points = [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ];
        let opacity = size.iter().map(|&size| thin_opacity(size, style)).product();
        Some((Self::polygon(&points)?, opacity))
    }

    fn right_angle(&self, index: usize) -> Option<(Point, Point)> {
        match self {
            Self::Polygon(corners) => corners[index].right_angle,
            Self::Curve { .. } => None,
        }
    }

    /// 内側を三角形に分けるときに、すべての三角形が共有する角。へこんだ角があれば、その角にする。
    fn fan_center(&self) -> usize {
        let Self::Polygon(corners) = self else {
            return 0;
        };
        let count = corners.len();
        (0..count)
            .find(|&i| {
                let [previous, point, next] =
                    [(i + count - 1) % count, i, (i + 1) % count].map(|i| corners[i].point);
                cross(sub(point, previous), sub(next, point)) < 0.0
            })
            .unwrap_or(0)
    }
}

impl Mesh {
    fn quad(&mut self, [a, b, c, d]: [MeshVertex; 4]) {
        self.0.extend([a, b, c, c, b, d]);
    }

    /// 4つの頂点の帯を加える。`c`と`d`の間の辺には、`joints`の頂点(2つまで)を順に置く。
    ///
    /// 隣の帯と辺の途中の頂点を共有しないと、頂点の座標の丸めで、描かれない画素や重なる画素ができる。
    /// 長い帯の全体を、短い辺を持つ三角形で覆うと、丸めで裏返ることがあるので、両端だけを別の三角形にする。
    fn push_strip(&mut self, [a, b, c, d]: [MeshVertex; 4], joints: &[Point]) {
        let (Some(&first), Some(&last)) = (joints.first(), joints.last()) else {
            return self.quad([a, b, c, d]);
        };
        let [first, last] = [first, last].map(|position| MeshVertex { position, ..c });
        self.0.extend([a, first, c, a, b, first]);
        self.0.extend([first, b, last, last, b, d]);
    }

    /// 枠の穴の縁の帯が、ずれが`inner + EDGE`の線の上に持つ頂点。`index`番目の角から次の角までの順に並べる。
    ///
    /// 直角の角では、帯を角の手前までにするため、辺の途中に頂点ができる。
    fn joints(outline: &Outline, index: usize, inner: Option<f64>) -> Vec<Point> {
        let Some(inner) = inner else {
            return Vec::new();
        };
        let next = (index + 1) % outline.len();
        [
            (index, outline.right_angle(index).map(|(_, normal)| normal)),
            (next, outline.right_angle(next).map(|(normal, _)| normal)),
        ]
        .into_iter()
        .filter_map(|(index, normal)| {
            Some(outline.beside_corner(index, inner - EDGE, inner + EDGE, normal?))
        })
        .collect()
    }

    /// ずれが`offset`の縁を、滑らかに描く部分を加える。
    ///
    /// `inverse`なら、縁の外側を不透明に、内側を透明にする。`hole`は、内側の辺で接する、枠の穴の縁のずれ。
    fn push_edge(&mut self, outline: &Outline, offset: f64, inverse: bool, hole: Option<f64>) {
        let (inside, outside) = (offset - EDGE, offset + EDGE);
        let coverage = |value| if value == inside { 1.0 } else { 0.0 };
        let vertex = |position, coverage| MeshVertex {
            position,
            coverage,
            inverse,
        };
        // 直角の角では、2つの辺の割合の積にするため、辺の帯を角の手前までにする。
        let end = |index: usize, value: f64, pick: fn((Point, Point)) -> Point| {
            let position = match outline.right_angle(index) {
                Some(normals) => outline.beside_corner(index, inside, value, pick(normals)),
                None => outline.at(index, value),
            };
            vertex(position, [1.0, coverage(value)])
        };
        for i in 0..outline.len() {
            let next = (i + 1) % outline.len();
            let band = [
                end(i, outside, |(_, normal)| normal),
                end(next, outside, |(normal, _)| normal),
                end(i, inside, |(_, normal)| normal),
                end(next, inside, |(normal, _)| normal),
            ];
            self.push_strip(band, &Self::joints(outline, i, hole));
            if let Some((previous_normal, next_normal)) = outline.right_angle(i) {
                let base = outline.at(i, inside);
                self.quad(
                    [
                        (outside, outside),
                        (inside, outside),
                        (outside, inside),
                        (inside, inside),
                    ]
                    .map(|(previous, next)| {
                        let position = add(
                            base,
                            add(
                                scale(previous_normal, previous - inside),
                                scale(next_normal, next - inside),
                            ),
                        );
                        vertex(position, [coverage(previous), coverage(next)])
                    }),
                );
            }
        }
    }

    /// ずれが`offset`の縁の内側を塗る。`hole`は、枠の穴としての割合。
    fn push_inside(&mut self, outline: &Outline, offset: f64, hole: f64) {
        let count = outline.len();
        let center = outline.fan_center();
        let vertex = |i: usize| pierced(outline.at((center + i) % count, offset), hole);
        for i in 1..count - 1 {
            self.0.extend([vertex(0), vertex(i), vertex(i + 1)]);
        }
    }

    /// 縁を滑らかにして、塗りつぶすか、枠を描く。小さすぎて縁を滑らかにできなければ`None`。
    fn new(outline: &Outline, style: Style) -> Option<Self> {
        // `inner`は、枠の内側の縁のずれ。
        let (outer, inner) = match style {
            Style::Fill => (0.0, None),
            Style::Line(half) => (LINE_CENTER + half, Some(LINE_CENTER - half)),
        };
        if outline.is_valid(inner.unwrap_or(outer) - EDGE) && outline.is_valid(outer + EDGE) {
            let mut mesh = Self::default();
            // 太さが1なら、外側の縁と内側の縁が接する。
            let touching = inner.filter(|inner| outer - EDGE <= inner + EDGE);
            mesh.push_edge(outline, outer, false, touching);
            match inner {
                Some(inner) => {
                    mesh.push_edge(outline, inner, true, None);
                    let (from, to) = ((outer - EDGE, 0.0), (inner + EDGE, 0.0));
                    mesh.push_ring(outline, from, to, Some(inner));
                }
                None => mesh.push_inside(outline, outer - EDGE, 0.0),
            }
            return Some(mesh);
        }
        match outline {
            Outline::Polygon(corners) if outline.is_rect() => outline
                .is_valid(-EDGE)
                .then(|| Self::rect_frame(corners, outer, inner))?,
            Outline::Polygon(corners) => Self::polygon_faces(corners, outer, inner),
            Outline::Curve { half_size, .. } => {
                Self::curve_frame(outline, half_size[0].min(half_size[1]), outer, inner?)
            }
        }
    }

    /// ずれが`from`から`to`までの帯を塗る。ずれと組にするのは、枠の穴としての割合。`hole`は、`to`の側で
    /// 接する、枠の穴の縁のずれ。
    fn push_ring(
        &mut self,
        outline: &Outline,
        from: (f64, f64),
        to: (f64, f64),
        hole: Option<f64>,
    ) {
        if from.0 <= to.0 {
            return;
        }
        for i in 0..outline.len() {
            let next = (i + 1) % outline.len();
            let band = [(i, from), (next, from), (i, to), (next, to)]
                .map(|(index, (offset, hole))| pierced(outline.at(index, offset), hole));
            self.push_strip(band, &Self::joints(outline, i, hole));
        }
    }

    /// 穴の幅が1画素より小さい、曲線の枠。`size`は、曲線を囲む矩形の、短い方の幅の半分。
    fn curve_frame(outline: &Outline, size: f64, outer: f64, inner: f64) -> Option<Self> {
        if !outline.is_valid(outer - EDGE) {
            return None;
        }
        let hole = hole_opacity(2.0 * (size + inner));
        let mut mesh = Self::default();
        mesh.push_edge(outline, outer, false, None);
        if hole == 0.0 {
            mesh.push_inside(outline, outer - EDGE, 0.0);
        } else {
            let (edge, bottom) = (inner + EDGE, inner + EDGE - hole);
            mesh.push_ring(outline, (outer - EDGE, 0.0), (edge, 0.0), None);
            mesh.push_ring(outline, (edge, 0.0), (bottom, hole), None);
            mesh.push_inside(outline, bottom, hole);
        }
        Some(mesh)
    }

    /// 穴の幅か高さが1画素より小さい、長方形の枠。`inner`がなければ`None`。
    fn rect_frame(corners: &[Corner], outer: f64, inner: Option<f64>) -> Option<Self> {
        let inner = inner?;
        let start = corners[0].point;
        let axes = [corners[1].point, corners[3].point].map(|end| {
            let vector = sub(end, start);
            let length = vector[0].hypot(vector[1]);
            (scale(vector, 1.0 / length), length)
        });
        let holes = axes.map(|(_, length)| hole_opacity(length + 2.0 * inner));
        let has_hole = holes.iter().all(|&hole| hole > 0.0);
        // 角からの距離と、外側の縁の割合と、穴としての割合。
        let stops: [Vec<[f64; 3]>; 2] = std::array::from_fn(|axis| {
            let mut stops = vec![[-outer - EDGE, 0.0, 0.0], [-outer + EDGE, 1.0, 0.0]];
            if has_hole {
                let edge = -inner - EDGE;
                stops.extend([[edge, 1.0, 0.0], [edge + holes[axis], 1.0, holes[axis]]]);
            }
            let length = axes[axis].1;
            let rest: Vec<_> = stops
                .iter()
                .rev()
                .map(|&[position, outer, hole]| [length - position, outer, hole])
                .collect();
            [stops, rest].concat()
        });
        let mut mesh = Self::default();
        for x in stops[0].windows(2) {
            for y in stops[1].windows(2) {
                if x[0][0] >= x[1][0] || y[0][0] >= y[1][0] {
                    continue;
                }
                let inverse = [x, y]
                    .iter()
                    .all(|stops| stops.iter().all(|stop| stop[1] == 1.0));
                let index = if inverse { 2 } else { 1 };
                mesh.quad([(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| MeshVertex {
                    position: add(
                        start,
                        add(scale(axes[0].0, x[i][0]), scale(axes[1].0, y[j][0])),
                    ),
                    coverage: [x[i][index], y[j][index]],
                    inverse,
                }));
            }
        }
        Some(mesh)
    }

    /// 三角形と四角形のうち、縁を動かすと辺が消えるもの。`inner`があれば、枠を描く。
    ///
    /// 角ごとではなく、最も近い辺ごとに分ける。内側に収まる円の半径が[`EDGE`]より小さければ`None`。
    fn polygon_faces(corners: &[Corner], outer: f64, inner: Option<f64>) -> Option<Self> {
        let edges = |points: &[Point]| -> Vec<_> {
            (0..points.len())
                .map(|i| Edge::new(points[i], points[(i + 1) % points.len()]))
                .collect()
        };
        let mut points: Vec<_> = corners.iter().map(|corner| corner.point).collect();
        // ほぼ同じ直線の上にある2つの辺は、境目が正確に決まらないので、1つにまとめる。
        while let Some(index) = (0..points.len()).find(|&i| {
            let previous = points[(i + points.len() - 1) % points.len()];
            let next = points[(i + 1) % points.len()];
            let line = sub(next, previous);
            cross(line, sub(points[i], previous)).abs() <= 1e-3 * line[0].hypot(line[1])
        }) {
            points.remove(index);
            if points.len() < 3 {
                return None;
            }
        }
        let edges = edges(&points);
        let count = edges.len();
        // へこんだ角をはさむ2つの辺。ずれの小さい方が、図形の縁になる。
        let reflex = (0..count)
            .map(|i| ((i + count - 1) % count, i))
            .find(|&(a, b)| cross(edges[a].normal, edges[b].normal) < 0.0);
        // 辺が縁になる範囲。`(a, b)`は、辺aのずれが辺bのずれ以上であることを表す。
        let mut faces = Vec::new();
        for i in 0..count {
            let base: Vec<_> = (0..count)
                .filter(|&j| j != i && reflex.is_none_or(|(a, b)| j != a && j != b))
                .map(|j| (i, j))
                .collect();
            match reflex {
                Some((a, b)) if i == a || i == b => {
                    faces.push((i, [base, vec![(a + b - i, i)]].concat()));
                }
                Some((a, b)) => {
                    faces.push((i, [base.clone(), vec![(b, a), (i, a)]].concat()));
                    faces.push((i, [base, vec![(a, b), (i, b)]].concat()));
                }
                None => faces.push((i, base)),
            }
        }
        // 図形を囲む大きさ。どの辺も、範囲の全体を覆う長さに延ばしておく。
        let size = points
            .iter()
            .flat_map(|&point| sub(point, points[0]))
            .fold(1.0, |max: f64, value| max.max(value.abs()));
        let length = (size + outer - inner.unwrap_or(0.0)) * 1e4;
        let face = |(i, conditions): &(usize, Vec<(usize, usize)>), from: f64, to: f64| {
            let strip = edges[*i].strip(from, to, length);
            conditions.iter().fold(strip, |face, &(a, b)| {
                clip(&face, |point| {
                    edges[a].distance(point) - edges[b].distance(point)
                })
            })
        };
        // 縁から最も遠い内側の点までの距離。内側に収まる円の半径に当たる。
        let depth = faces
            .iter()
            .flat_map(|conditions| {
                face(conditions, 0.0, -2.0 * size)
                    .into_iter()
                    .map(|point| -edges[conditions.0].distance(point))
            })
            .fold(0.0, f64::max);
        if depth < EDGE - TOLERANCE {
            return None;
        }
        // ずれと、不透明度の組。
        let deepest = -depth - 1.0;
        let mut stops = vec![(outer + EDGE, 0.0), (outer - EDGE, 1.0)];
        if let Some(inner) = inner {
            let hole = hole_opacity(2.0 * (depth + inner));
            if hole > 0.0 {
                stops.extend([(inner + EDGE, 1.0), (inner + EDGE - hole, 1.0 - hole)]);
            }
        }
        let last = stops[stops.len() - 1].1;
        stops.push((deepest, last));
        let mut mesh = Self::default();
        for conditions in &faces {
            for band in stops.windows(2) {
                let [(from, from_opacity), (to, to_opacity)] = [band[0], band[1]];
                if from <= to || (from_opacity, to_opacity) == (0.0, 0.0) {
                    continue;
                }
                let vertex = |point: Point| {
                    let distance = edges[conditions.0].distance(point);
                    let ratio = ((distance - to) / (from - to)).clamp(0.0, 1.0);
                    MeshVertex {
                        position: point,
                        coverage: [1.0, to_opacity + (from_opacity - to_opacity) * ratio],
                        inverse: false,
                    }
                };
                let face = face(conditions, from, to);
                for k in 2..face.len() {
                    mesh.0.extend([face[0], face[k - 1], face[k]].map(vertex));
                }
            }
        }
        Some(mesh)
    }

    /// 角を順に結んだ多角形と、不透明度に掛ける値。小さすぎるときと、辺が交差するときは`None`。
    pub(super) fn polygon(points: &[Point], style: Style) -> Option<(Self, f64)> {
        let (outline, opacity) = Outline::polygon(points)?.widen(style)?;
        Some((Self::new(&outline, style)?, opacity))
    }

    /// 太さが`2 * half`の線分。長さが1より小さければ`None`。
    ///
    /// 画素の中心を結ぶ線にし、両端を向きの逆に半画素ずらす。縦と横の線では、終点の画素を含まない。
    pub(super) fn line(start: Point, end: Point, half: f64) -> Option<Self> {
        let [x, y] = sub(end, start);
        let length = x.hypot(y);
        if length < 1.0 {
            return None;
        }
        let direction = [x / length, y / length];
        let side = [direction[1] * half, -direction[0] * half];
        let shift = sub([0.5; 2], scale(direction, 0.5));
        let (start, end) = (add(start, shift), add(end, shift));
        let points = [
            add(start, side),
            add(end, side),
            sub(end, side),
            sub(start, side),
        ];
        Self::new(&Outline::polygon(&points)?, Style::Fill)
    }

    /// 矩形と、不透明度に掛ける値。幅か高さが0なら`None`。
    pub(super) fn rect(corner1: Point, corner2: Point, style: Style) -> Option<(Self, f64)> {
        let (min, max, opacity) = widened_rect(corner1, corner2, style)?;
        Some((Self::new(&Outline::rect(min, max)?, style)?, opacity))
    }

    /// 中心が`center`の円か楕円。`posnum`個の点を結ぶ。`angle`は、最初の点の角度。
    pub(super) fn ellipse(
        center: Point,
        radius: Point,
        posnum: usize,
        angle: f64,
        style: Style,
    ) -> Option<Self> {
        let radius = radius.map(|radius| radius + EDGE);
        let points = (0..posnum)
            .map(|i| {
                let (sin, cos) = (TAU * i as f64 / posnum as f64 + angle).sin_cos();
                ArcPoint {
                    center,
                    radius,
                    direction: [cos, sin],
                    quadrant: [cos, sin],
                }
            })
            .collect();
        let outline = Outline::Curve {
            points,
            half_size: radius,
        };
        Self::new(&outline, style)
    }

    /// 角の丸い矩形と、不透明度に掛ける値。角ごとに`posnum`個の点を結ぶ。幅か高さが0なら`None`。
    pub(super) fn round_rect(
        corner1: Point,
        corner2: Point,
        radius: Point,
        posnum: usize,
        style: Style,
    ) -> Option<(Self, f64)> {
        let (min, max, opacity) = widened_rect(corner1, corner2, style)?;
        let half_size = scale(sub(max, min), 0.5);
        let radius: Point = std::array::from_fn(|axis| (radius[axis] + EDGE).min(half_size[axis]));
        let (near, far) = (add(min, radius), sub(max, radius));
        let points = [
            ([far[0], far[1]], [1.0, 1.0]),
            ([near[0], far[1]], [-1.0, 1.0]),
            ([near[0], near[1]], [-1.0, -1.0]),
            ([far[0], near[1]], [1.0, -1.0]),
        ]
        .into_iter()
        .enumerate()
        .flat_map(|(corner, (center, quadrant))| {
            (0..posnum).map(move |i| {
                let turn = i as f64 / (posnum - 1) as f64;
                let (sin, cos) = (TAU / 4.0 * turn).sin_cos();
                let direction = match corner {
                    0 => [cos, sin],
                    1 => [-sin, cos],
                    2 => [-cos, -sin],
                    _ => [sin, -cos],
                };
                ArcPoint {
                    center,
                    radius,
                    direction,
                    quadrant,
                }
            })
        })
        .collect();
        let mesh = Self::new(&Outline::Curve { points, half_size }, style)?;
        Some((mesh, opacity))
    }
}

/// 枠の穴としての割合が`hole`の頂点。割合が0なら不透明になる。
fn pierced(position: Point, hole: f64) -> MeshVertex {
    MeshVertex {
        position,
        coverage: [1.0, hole],
        inverse: true,
    }
}

/// 枠の穴の幅が`size`のときの、穴の中央の割合。
///
/// 1画素より小さい穴は、その幅の分だけ、線を薄くする。
fn hole_opacity(size: f64) -> f64 {
    size.clamp(0.0, 1.0)
}

/// 左上と右下の角と、不透明度に掛ける値を返す。幅か高さが0なら`None`。
///
/// 幅か高さが1画素より小さければ1画素に広げ、その分だけ薄くする。
fn widened_rect(corner1: Point, corner2: Point, style: Style) -> Option<(Point, Point, f64)> {
    let mut min: Point = std::array::from_fn(|axis| corner1[axis].min(corner2[axis]));
    let mut max: Point = std::array::from_fn(|axis| corner1[axis].max(corner2[axis]));
    let mut opacity = 1.0;
    for axis in 0..2 {
        let size = max[axis] - min[axis];
        if size == 0.0 {
            return None;
        }
        if size < 1.0 {
            let center = min[axis] + size / 2.0;
            (min[axis], max[axis]) = (center - 0.5, center + 0.5);
            opacity *= thin_opacity(size, style);
        }
    }
    Some((min, max, opacity))
}

/// 長さが`size`の辺を1画素以上に広げるときに、不透明度に掛ける値。
fn thin_opacity(size: f64, style: Style) -> f64 {
    // 枠では、線の太さから1を引いた分だけ、図形より大きい範囲に描く。
    let margin = match style {
        Style::Fill => 0.0,
        Style::Line(half) => 2.0 * half - 1.0,
    };
    (size.min(1.0) + margin) / (1.0 + margin)
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn scale(a: Point, factor: f64) -> Point {
    a.map(|value| value * factor)
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `point`での不透明度。三角形が重なっていれば失敗する。`point`は、辺の上を避けて選ぶ。
    fn opacity(mesh: &Mesh, point: Point) -> f64 {
        let mut found = None;
        for triangle in mesh.0.chunks(3) {
            let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
            let area = cross(sub(b.position, a.position), sub(c.position, a.position));
            if area == 0.0 {
                continue;
            }
            let weight = |from: MeshVertex, to: MeshVertex| {
                cross(sub(to.position, from.position), sub(point, from.position)) / area
            };
            let weights = [weight(b, c), weight(c, a), weight(a, b)];
            if weights.iter().any(|&weight| weight < 0.0) {
                continue;
            }
            assert!(found.is_none(), "{point:?}で三角形が重なっている");
            let coverage = |axis: usize| -> f64 {
                [a, b, c]
                    .iter()
                    .zip(weights)
                    .map(|(vertex, weight)| vertex.coverage[axis] * weight)
                    .sum()
            };
            let product = coverage(0) * coverage(1);
            found = Some(if a.inverse { 1.0 - product } else { product });
        }
        found.unwrap_or(0.0)
    }

    /// `[left, top, right, bottom]`の範囲の、辺に重ならない点で、不透明度を比べる。
    #[track_caller]
    fn assert_opacity(
        mesh: &Mesh,
        [left, top, right, bottom]: [f64; 4],
        expected: impl Fn(Point) -> f64,
    ) {
        let count = 53;
        for i in 0..count * count {
            let ratio = |i: usize| (i as f64 + 0.123_456) / count as f64;
            let point = [
                left + (right - left) * ratio(i % count),
                top + (bottom - top) * ratio(i / count),
            ];
            let (actual, expected) = (opacity(mesh, point), expected(point));
            assert!(
                (actual - expected).abs() < 1e-9,
                "{point:?}: {actual} != {expected}"
            );
        }
    }

    /// 縁からの距離に対する、縁を`offset`だけずらした図形の不透明度。
    fn ramp(distance: f64, offset: f64) -> f64 {
        (offset - distance + 0.5).clamp(0.0, 1.0)
    }

    /// 辺から外側への距離。角は、画面の上で時計回りに並べる。
    fn distances<const N: usize>(points: [Point; N], point: Point) -> [f64; N] {
        std::array::from_fn(|i| {
            let edge = sub(points[(i + 1) % N], points[i]);
            cross(sub(point, points[i]), edge) / edge[0].hypot(edge[1])
        })
    }

    /// 塗りつぶした図形の不透明度`fill(offset)`から、枠の不透明度を求める。
    fn frame(half: f64, fill: impl Fn(f64) -> f64) -> f64 {
        fill(half - 0.5) * (1.0 - fill(-half - 0.5))
    }

    #[test]
    fn 矩形の縁は2つの方向の割合の積になる() {
        let (min, max) = ([2.25, 3.5], [12.75, 9.0]);
        let axis = |value: f64, min: f64, max: f64, offset| {
            ramp(min - value, offset) * ramp(value - max, offset)
        };
        let fill = |[x, y]: Point, offset| {
            axis(x, min[0], max[0], offset) * axis(y, min[1], max[1], offset)
        };
        let area = [-3.0, -2.0, 18.0, 15.0];
        // 角の順序によらない。
        for (a, b) in [(min, max), (max, min), ([2.25, 9.0], [12.75, 3.5])] {
            let (mesh, opacity) = Mesh::rect(a, b, Style::Fill).unwrap();
            assert_eq!(opacity, 1.0);
            assert_opacity(&mesh, area, |p| fill(p, 0.0));
            for half in [0.5, 0.75, 1.5] {
                let (mesh, opacity) = Mesh::rect(a, b, Style::Line(half)).unwrap();
                assert_eq!(opacity, 1.0);
                assert_opacity(&mesh, area, |p| frame(half, |offset| fill(p, offset)));
            }
            // 穴の幅が1画素より小さければ、穴は、画素が重なる長さの分だけ線を薄くする。
            for half in [1.875, 2.0, 2.25] {
                let (mesh, _) = Mesh::rect(a, b, Style::Line(half)).unwrap();
                let overlap = |value: f64, axis: usize| {
                    let (from, to) = (min[axis] + half + 0.5, max[axis] - half - 0.5);
                    (to.min(value + 0.5) - from.max(value - 0.5)).max(0.0)
                };
                assert_opacity(&mesh, area, |p| {
                    fill(p, half - 0.5) * (1.0 - overlap(p[0], 0) * overlap(p[1], 1))
                });
            }
            // 穴がなくなるほど太い線では、外側の縁の内側を塗りつぶす。
            for half in [2.375, 9.0] {
                let (mesh, _) = Mesh::rect(a, b, Style::Line(half)).unwrap();
                assert_opacity(&mesh, [-15.0, -15.0, 30.0, 28.0], |p| fill(p, half - 0.5));
            }
        }
        // 一方の向きにだけ、穴の幅が残る長さがあっても、もう一方になければ塗りつぶす。
        let (mesh, _) = Mesh::rect([0.0, 0.0], [20.0, 5.0], Style::Line(3.5)).unwrap();
        assert_opacity(&mesh, [-4.0, -4.0, 24.0, 9.0], |[x, y]| {
            axis(x, 0.0, 20.0, 3.0) * axis(y, 0.0, 5.0, 3.0)
        });
        assert_eq!(Mesh::rect([1.0, 1.0], [1.0, 5.0], Style::Fill), None);
        assert_eq!(Mesh::rect([1.0, 1.0], [5.0, 1.0], Style::Line(0.5)), None);
    }

    #[test]
    fn 幅が1画素より小さい矩形は広げて薄くする() {
        let (mesh, opacity) = Mesh::rect([2.0, 1.0], [2.25, 5.0], Style::Fill).unwrap();
        assert_eq!(opacity, 0.25);
        assert_eq!(
            Mesh::rect([1.625, 1.0], [2.625, 5.0], Style::Fill),
            Some((mesh, 1.0))
        );
        let (_, opacity) = Mesh::rect([2.0, 1.0], [2.875, 5.0], Style::Fill).unwrap();
        assert_eq!(opacity, 0.875);
        let (_, opacity) = Mesh::rect([2.0, 1.0], [2.5, 1.5], Style::Fill).unwrap();
        assert_eq!(opacity, 0.25);
        // 太さ1の枠は塗りつぶしと同じ幅、太さ4の枠は、それより3画素広い幅になる。
        let (_, opacity) = Mesh::rect([2.0, 1.0], [2.5, 5.0], Style::Line(0.5)).unwrap();
        assert_eq!(opacity, 0.5);
        let (_, opacity) = Mesh::rect([2.0, 1.0], [2.5, 5.0], Style::Line(2.0)).unwrap();
        assert_eq!(opacity, 3.5 / 4.0);
        let (_, opacity) =
            Mesh::round_rect([2.0, 1.0], [2.5, 5.0], [1.0; 2], 4, Style::Fill).unwrap();
        assert_eq!(opacity, 0.5);
    }

    #[test]
    fn 三角形の縁は辺からの距離で決まる() {
        let points = [[10.0, 1.0], [23.0, 17.0], [2.0, 13.0]];
        let fill = |p, offset| {
            distances(points, p)
                .map(|distance| ramp(distance, offset))
                .into_iter()
                .fold(1.0, f64::min)
        };
        let area = [-6.0, -6.0, 30.0, 26.0];
        let [a, b, c] = points;
        for points in [[a, b, c], [b, a, c], [c, b, a]] {
            let mesh = Mesh::polygon(&points, Style::Fill).unwrap().0;
            assert_opacity(&mesh, area, |p| fill(p, 0.0));
            for half in [0.5, 1.25] {
                let mesh = Mesh::polygon(&points, Style::Line(half)).unwrap().0;
                assert_opacity(&mesh, area, |p| frame(half, |offset| fill(p, offset)));
            }
            let mesh = Mesh::polygon(&points, Style::Line(10.0)).unwrap().0;
            assert_opacity(&mesh, [-60.0, -60.0, 80.0, 70.0], |p| fill(p, 9.5));
        }
    }

    #[test]
    fn へこんだ四角形の縁も辺からの距離で決まる() {
        // 2番目の角がへこんでいる。
        let points = [[1.0, 1.0], [12.0, 8.0], [25.0, 2.0], [13.0, 20.0]];
        let fill = |p, offset| {
            let [a, b, c, d] = distances(points, p).map(|distance| ramp(distance, offset));
            a.max(b).min(c).min(d)
        };
        for shift in 0..4 {
            let points: [Point; 4] = std::array::from_fn(|i| points[(i + shift) % 4]);
            let mesh = Mesh::polygon(&points, Style::Fill).unwrap().0;
            assert_opacity(&mesh, [-3.0, -3.0, 29.0, 24.0], |p| fill(p, 0.0));
            let mesh = Mesh::polygon(&points, Style::Line(0.5)).unwrap().0;
            assert_opacity(&mesh, [-3.0, -3.0, 29.0, 24.0], |p| {
                frame(0.5, |offset| fill(p, offset))
            });
        }
    }

    #[test]
    fn 短い辺が消えても枠の穴は残る() {
        // 縁の線は、へこんだ角をはさむ2つの辺では近い方、ほかの辺とは遠い方で決まる。
        let convex: [Point; 4] = [[14.0, 1.0], [15.5, 1.5], [27.0, 20.0], [3.0, 18.0]];
        let concave: [Point; 4] = [[1.0, 1.0], [27.0, 4.0], [30.0, 1.0], [25.0, 28.0]];
        // へこんだ角をはさむ辺が短い。
        let notch: [Point; 4] = [[1.0, 1.0], [23.0, 23.0], [26.0, 23.0], [4.0, 34.0]];
        let triangle: [Point; 3] = [[2.0, 2.0], [28.0, 3.0], [5.0, 25.0]];
        let distance = |points: [Point; 4], reflex: Option<usize>, p| {
            let distances = distances(points, p);
            match reflex {
                Some(i) => {
                    let (a, b) = ((i + 3) % 4, i);
                    let near = distances[a].min(distances[b]);
                    near.max(distances[(i + 1) % 4]).max(distances[(i + 2) % 4])
                }
                None => distances.into_iter().fold(f64::NEG_INFINITY, f64::max),
            }
        };
        for (points, reflex) in [(convex, None), (concave, Some(1)), (notch, Some(1))] {
            // 内側に収まる円の半径。範囲を狭めながら、縁から最も遠い点を探す。
            let mut best = ([16.0, 16.0], f64::NEG_INFINITY);
            for zoom in 0..30 {
                let center = best.0;
                let step = 0.5_f64.powi(zoom);
                for i in 0..61 * 61 {
                    let shift = [i % 61, i / 61].map(|i| f64::from(i - 30) * step);
                    let point = add(center, shift);
                    let depth = -distance(points, reflex, point);
                    if depth > best.1 {
                        best = (point, depth);
                    }
                }
            }
            for shift in 0..4 {
                let rotated: [Point; 4] = std::array::from_fn(|i| points[(i + shift) % 4]);
                let mut reversed = rotated;
                reversed.reverse();
                for half in [0.5, 1.0, 1.75, 3.0, 6.0, 20.0] {
                    for corners in [rotated, reversed] {
                        let mesh = Mesh::polygon(&corners, Style::Line(half)).unwrap().0;
                        assert_opacity(&mesh, [-9.0, -9.0, 39.0, 37.0], |p| {
                            let distance = distance(points, reflex, p);
                            // 穴の幅が1画素より小さければ、その幅の分だけ薄くなる。
                            let hole = (2.0 * (best.1 - half - 0.5)).clamp(0.0, 1.0);
                            ramp(distance, half - 0.5)
                                * (1.0 - ramp(distance, -half - 0.5).min(hole))
                        });
                    }
                }
            }
        }
        // 小さい三角形の枠も、同じように決まる。
        let small = triangle.map(|point| scale(point, 0.1));
        let mesh = Mesh::polygon(&small, Style::Line(0.75)).unwrap().0;
        assert_opacity(&mesh, [-3.0, -3.0, 6.0, 6.0], |p| {
            let distance = distances(small, p)
                .into_iter()
                .fold(f64::NEG_INFINITY, f64::max);
            frame(0.75, |offset| ramp(distance, offset))
        });
    }

    #[test]
    fn 直角にへこんだ角の縁も辺からの距離で決まる() {
        let points = [[10.0, 10.0], [30.0, 30.0], [50.0, 10.0], [30.0, 70.0]];
        let mesh = Mesh::polygon(&points, Style::Fill).unwrap().0;
        // 全体と、へこんだ角のまわり。
        for area in [[0.0, 0.0, 60.0, 80.0], [27.0, 27.0, 33.0, 33.0]] {
            assert_opacity(&mesh, area, |p| {
                let [a, b, c, d] = distances(points, p).map(|distance| ramp(distance, 0.0));
                a.max(b).min(c).min(d)
            });
        }
    }

    /// へこみのない図形の、辺からの距離で決まる不透明度。`radius`は、内側に収まる円の半径。
    fn convex_opacity<const N: usize>(
        points: [Point; N],
        radius: f64,
        style: Style,
        point: Point,
    ) -> f64 {
        let distance = distances(points, point)
            .into_iter()
            .fold(f64::NEG_INFINITY, f64::max);
        match style {
            Style::Fill => ramp(distance, 0.0),
            // 穴の幅が1画素より小さければ、その幅の分だけ薄くなる。
            Style::Line(half) => {
                let hole = (2.0 * (radius - half - 0.5)).clamp(0.0, 1.0);
                ramp(distance, half - 0.5) * (1.0 - ramp(distance, -half - 0.5).min(hole))
            }
        }
    }

    #[test]
    fn 小さい三角形の枠の穴は幅の分だけ薄くなる() {
        // 辺の長さが13、14、15なので、内側に収まる円の半径は4になる。
        let points = [[1.0, 1.0], [15.0, 1.0], [6.0, 13.0]];
        let radius = 4.0;
        for half in [3.0, 3.125, 3.375, 3.5, 5.0] {
            let style = Style::Line(half);
            let mesh = Mesh::polygon(&points, style).unwrap().0;
            assert_opacity(&mesh, [-6.0, -6.0, 24.0, 20.0], |p| {
                convex_opacity(points, radius, style, p)
            });
        }
    }

    #[test]
    fn 長方形に近い四角形の枠の穴も残る() {
        // 高さが10から11.8まで変わる。太さ9の線の内側には、右の端の近くにだけ、最大で約1.8画素の穴がある。
        let points = [
            [-1270.0, 50.0],
            [640.0, 50.0],
            [640.0, 61.8],
            [-1270.0, 60.0],
        ];
        for shift in 0..4 {
            let rotated: [Point; 4] = std::array::from_fn(|i| points[(i + shift) % 4]);
            let (mesh, _) = Mesh::polygon(&rotated, Style::Line(4.5)).unwrap();
            assert_opacity(&mesh, [500.0, 40.0, 600.0, 72.0], |p| {
                convex_opacity(points, 6.0, Style::Line(4.5), p)
            });
            assert!(opacity(&mesh, [600.0, 55.9]) < 0.2);
        }
    }

    #[test]
    fn 回した長方形は単精度の座標でも矩形と同じになる() {
        let center = [320.0, 240.0];
        for (width, height) in [
            (120.0, 1.0),
            (120.0, 0.6),
            (120.0, 1.02),
            (120.0, 0.05),
            (120.0, 0.01),
            (0.05, 120.0),
            (0.3, 0.6),
            (0.9, 40.0),
            (30.0, 9.0),
        ] {
            for style in [Style::Fill, Style::Line(0.5), Style::Line(1.75)] {
                let min = [-width / 2.0, -height / 2.0];
                let (straight, expected_opacity) =
                    Mesh::rect(min, scale(min, -1.0), style).unwrap();
                for i in 0..100 {
                    let (sin, cos) = (f64::from(i) * TAU / 100.0).sin_cos();
                    let rotate =
                        |[x, y]: Point| add(center, [x * cos - y * sin, x * sin + y * cos]);
                    let corners = [min, [-min[0], min[1]], scale(min, -1.0), [min[0], -min[1]]]
                        .map(|corner| rotate(corner).map(|value| f64::from(value as f32)));
                    let (mesh, actual_opacity) = Mesh::polygon(&corners, style).unwrap();
                    // 単精度の座標の誤差は、320の近くで約3e-5まで。
                    let error = 1e-3;
                    assert!((actual_opacity - expected_opacity).abs() < error);
                    for i in 0..60 {
                        let point = [
                            (f64::from(i % 12) / 11.0 - 0.5) * (width + 3.0) + 0.01,
                            (f64::from(i / 12) / 4.0 - 0.5) * (height + 3.0) + 0.02,
                        ];
                        let actual = opacity(&mesh, rotate(point));
                        let expected = opacity(&straight, point);
                        assert!(
                            (actual - expected).abs() < error,
                            "{width}x{height}、{i}、{point:?}: {actual} != {expected}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn 長方形に近い平行四辺形と台形は辺からの距離で決まる() {
        let lean = |angle: f64| {
            let (x, y) = (10.0 * angle.sin(), 10.0 * angle.cos());
            let points = [
                [10.0, 10.0],
                [210.0, 10.0],
                [210.0 + x, 10.0 + y],
                [10.0 + x, 10.0 + y],
            ];
            (
                points,
                y / 2.0,
                vec![[0.0, 0.0, 30.0, 30.0], [190.0, 0.0, 220.0, 30.0]],
            )
        };
        let trapezoid = [[10.0, 10.0], [1010.0, 10.0], [1010.0, 20.4], [10.0, 20.0]];
        // 右、上、下の3つの辺に接する円。下の辺は、0.4 / 1000だけ傾いている。
        let cosine = 1000.0 / 1000.0_f64.hypot(0.4);
        let radius = 10.4 * cosine / (1.0 + cosine * (1.0 + 0.0004));
        for (points, radius, areas) in [
            lean(0.08),
            lean(0.005),
            // 下の辺が、0.05 / 200だけ傾いている。
            {
                let points = [[10.0, 10.0], [210.0, 10.0], [210.0, 20.05], [10.0, 20.0]];
                let cosine = 200.0 / 200.0_f64.hypot(0.05);
                let radius = 10.05 * cosine / (1.0 + cosine * (1.0 + 0.000_25));
                (points, radius, vec![[190.0, 5.0, 205.0, 26.0]])
            },
            (trapezoid, radius, vec![[400.0, 5.0, 600.0, 26.0]]),
        ] {
            let style = Style::Line(4.4);
            for shift in 0..4 {
                let rotated: [Point; 4] = std::array::from_fn(|i| points[(i + shift) % 4]);
                let (mesh, _) = Mesh::polygon(&rotated, style).unwrap();
                for &area in &areas {
                    assert_opacity(&mesh, area, |p| convex_opacity(points, radius, style, p));
                }
            }
        }
    }

    #[test]
    fn 一直線に近くても画素に影響する角は残す() {
        // 2番目の角は、直線から0.05画素だけ外側にある。
        let points = [[1.0, 1.0], [6.0, 0.95], [21.0, 1.0], [6.0, 17.0]];
        let style = Style::Line(9.0);
        for shift in 0..4 {
            let rotated: [Point; 4] = std::array::from_fn(|i| points[(i + shift) % 4]);
            let (mesh, _) = Mesh::polygon(&rotated, style).unwrap();
            // 線が太いので、穴はない。
            assert_opacity(&mesh, [-12.0, -12.0, 34.4, 30.0], |p| {
                convex_opacity(points, 0.0, style, p)
            });
        }
    }

    #[test]
    fn 極小の四角形は線の太さより大きくならない() {
        // 向かい合う辺の長さの比が大きい。
        let tiny = [
            [0.0, 0.0],
            [0.001, 0.0],
            [0.000_002, 0.000_001],
            [0.0, 0.000_001],
        ];
        for shift in 0..4 {
            let points: [Point; 4] = std::array::from_fn(|i| tiny[(i + shift) % 4]);
            for style in [Style::Fill, Style::Line(0.5), Style::Line(2.0)] {
                let half = match style {
                    Style::Fill => 0.0,
                    Style::Line(half) => half,
                };
                let Some((mesh, _)) = Mesh::polygon(&points, style) else {
                    continue;
                };
                for vertex in mesh.0 {
                    let [x, y] = vertex.position;
                    assert!(
                        x.hypot(y) < (half + 1.0) * 2.0_f64.sqrt() + 0.01,
                        "{vertex:?}"
                    );
                }
            }
        }
    }

    /// Direct3Dの規則で、画素ごとに、中心を覆う三角形を数える。
    ///
    /// 頂点を1/256画素に丸め、辺の上の画素は、左か上の辺だけに含める。
    fn cover_nums(mesh: &Mesh, [width, height]: [usize; 2]) -> Vec<u8> {
        let mut nums = vec![0; width * height];
        for triangle in mesh.0.chunks(3) {
            let mut points = [0, 1, 2].map(|i: usize| {
                let snap = |value: f64| (f64::from(value as f32) * 256.0).round_ties_even() as i64;
                triangle[i].position.map(snap)
            });
            let area = |[a, b, c]: [[i64; 2]; 3]| {
                (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
            };
            if area(points) == 0 {
                continue;
            }
            if area(points) < 0 {
                points.swap(1, 2);
            }
            let range = |axis: usize, end: usize| {
                let values = points.map(|point| point[axis]);
                let limit = |value: i64| (value / 256).clamp(0, end as i64) as usize;
                let (min, max) = (values.into_iter().min(), values.into_iter().max());
                limit(min.unwrap() - 256)..limit(max.unwrap() + 256)
            };
            for y in range(1, height) {
                for x in range(0, width) {
                    let center = [x, y].map(|value| value as i64 * 256 + 128);
                    let covered = (0..3).all(|i| {
                        let (from, to) = (points[i], points[(i + 1) % 3]);
                        let is_top_left = to[1] < from[1] || (to[1] == from[1] && to[0] > from[0]);
                        let side = area([from, to, center]);
                        side > 0 || (side == 0 && is_top_left)
                    });
                    nums[y * width + x] += u8::from(covered);
                }
            }
        }
        nums
    }

    #[test]
    fn 回した図形の枠の画素を1回ずつ描く() {
        let size = [100, 100];
        let rect = [[-35.0, -15.0], [35.0, -15.0], [35.0, 15.0], [-35.0, 15.0]];
        let triangle = [[-30.0, -20.0], [30.0, -20.0], [-30.0, 20.0]];
        // 直角の角が2つある四角形。
        let trapezoid = [[-30.0, -20.0], [30.0, -20.0], [12.0, 20.0], [-30.0, 20.0]];
        for points in [&rect[..], &triangle, &trapezoid] {
            for degree in 0..90 {
                let (sin, cos) = f64::from(degree).to_radians().sin_cos();
                let points: Vec<_> = points
                    .iter()
                    .map(|&[x, y]| {
                        [50.3 + x * cos - y * sin, 49.6 + x * sin + y * cos]
                            .map(|value| f64::from(value as f32))
                    })
                    .collect();
                for half in [0.5, 0.75, 1.5, 2.5] {
                    let (mesh, _) = Mesh::polygon(&points, Style::Line(half)).unwrap();
                    let nums = cover_nums(&mesh, size);
                    for (i, &num) in nums.iter().enumerate() {
                        let point = [i % size[0], i / size[0]].map(|value| value as f64 + 0.5);
                        // へこみがないので、最も遠い辺からの距離で決まる。
                        let distance = (0..points.len())
                            .map(|i| {
                                Edge::new(points[i], points[(i + 1) % points.len()]).distance(point)
                            })
                            .fold(f64::NEG_INFINITY, f64::max);
                        let context = || format!("{points:?}, {half}, {point:?}");
                        assert!(num <= 1, "重なる: {}", context());
                        assert!(
                            num == 1 || (distance + 0.5).abs() > half,
                            "抜ける: {}",
                            context()
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn 長い枠の画素も重ねて描かない() {
        let shapes: [([Point; 4], f64); 4] = [
            (
                [[135.0, 33.0], [562.0, 376.0], [505.0, 447.0], [78.0, 104.0]],
                0.5,
            ),
            (
                [[72.0, 100.0], [581.0, 354.0], [568.0, 380.0], [59.0, 126.0]],
                1.0,
            ),
            (
                [[78.0, 142.0], [581.0, 249.0], [562.0, 338.0], [59.0, 231.0]],
                0.5,
            ),
            (
                [[78.0, 142.0], [581.0, 249.0], [562.0, 338.0], [59.0, 231.0]],
                0.75,
            ),
        ];
        for (points, half) in shapes {
            // 3つの角だけの直角三角形も調べる。
            for points in [&points[..], &points[..3]] {
                let (mesh, _) = Mesh::polygon(points, Style::Line(half)).unwrap();
                let nums = cover_nums(&mesh, [640, 480]);
                assert!(nums.iter().all(|&num| num <= 1), "{points:?}, {half}");
            }
        }
    }

    #[test]
    fn 大きい座標の細い長方形も長方形とみなす() {
        // 座標が4000の近くでは、単精度の丸めの誤差が約2e-4になる。
        for i in 0..100 {
            let (sin, cos) = (f64::from(i) * TAU / 100.0).sin_cos();
            let points = [
                [-60.0, -0.025],
                [60.0, -0.025],
                [60.0, 0.025],
                [-60.0, 0.025],
            ]
            .map(|[x, y]: Point| {
                [4000.0 + x * cos - y * sin, 4000.0 + x * sin + y * cos]
                    .map(|value| f64::from(value as f32))
            });
            assert!(Mesh::polygon(&points, Style::Fill).is_some(), "{i}");
        }
    }

    #[test]
    fn 一直線に並ぶ角があっても重ねて描かない() {
        // 2番目の角は、辺の途中にある。
        let points = [[1.0, 1.0], [6.0, 1.0], [21.0, 1.0], [6.0, 17.0]];
        for half in [1.0, 4.0, 5.0, 9.0] {
            let mesh = Mesh::polygon(&points, Style::Line(half)).unwrap().0;
            let triangle = [points[0], points[2], points[3]];
            let same = Mesh::polygon(&triangle, Style::Line(half)).unwrap().0;
            assert_opacity(&mesh, [-12.0, -12.0, 34.0, 30.0], |p| opacity(&same, p));
        }
    }

    #[test]
    fn 短い辺が消える四角形も塗りつぶせる() {
        // 0.5画素だけ縮めると、上の辺が消えて、三角形になる。
        let points = [[14.9, 1.0], [15.1, 1.0], [27.0, 20.0], [3.0, 20.0]];
        let mesh = Mesh::polygon(&points, Style::Fill).unwrap().0;
        assert_opacity(&mesh, [-3.0, -3.0, 33.0, 24.0], |p| {
            convex_opacity(points, 6.0, Style::Fill, p)
        });
    }

    #[test]
    fn 細い三角形は枠も作らない() {
        // 角の外側に、線が長く伸びるのを防ぐ。
        for height in [1e-3, 0.1, 0.9] {
            let points = [[130.0, 20.5], [190.0, 20.5], [160.0, 20.5 + height]];
            // 長方形でない四角形も同じ。
            let quadrangle = [
                points[0],
                points[1],
                points[2],
                [140.0, 20.5 + height / 2.0],
            ];
            for style in [Style::Fill, Style::Line(0.5), Style::Line(2.0)] {
                assert_eq!(Mesh::polygon(&points, style), None, "{height}, {style:?}");
                assert_eq!(
                    Mesh::polygon(&quadrangle, style),
                    None,
                    "{height}, {style:?}"
                );
            }
        }
    }

    #[test]
    fn 半径が線の太さに近い円の穴は幅の分だけ薄くなる() {
        let center = [10.0, 12.0];
        // 太さ2の線。半径から1を引いた長さが、穴の半径になる。
        for (radius, hole) in [(0.75, 0.0), (1.0, 0.0), (1.2, 0.4), (1.45, 0.9), (1.5, 1.0)] {
            let mesh = Mesh::ellipse(center, [radius; 2], 64, 0.0, Style::Line(1.0)).unwrap();
            for step in 0..60 {
                let from_center = f64::from(step) * 0.05 + 0.001;
                let distance = from_center - radius;
                // 点の間の直線と円との差は、0.002画素より小さい。
                let expected = ramp(distance, 1.0) * (1.0 - ramp(distance, -1.0).min(hole));
                let actual = opacity(&mesh, add(center, [from_center, 1e-9]));
                assert!(
                    (actual - expected).abs() < 1e-6,
                    "{radius}, {from_center}: {actual} != {expected}"
                );
            }
        }
        // 角の丸い矩形の、短い方の幅の途中でも同じ。高さは4.75。太さ3の線では穴の幅が0.75、太さ4の線では穴がない。
        // 線の中心は、縁から半画素内側にある。
        for (half, from, to) in [(1.5, 5.0, 5.75), (2.0, 5.5, 5.25)] {
            let style = Style::Line(half);
            let (mesh, _) = Mesh::round_rect([2.0, 3.0], [22.0, 7.75], [1.0; 2], 5, style).unwrap();
            for step in 0..40 {
                let y = 4.0 + f64::from(step) * 0.07;
                let hole = (f64::min(to, y + 0.5) - f64::max(from, y - 0.5)).max(0.0);
                let actual = opacity(&mesh, [12.1, y]);
                assert!(
                    (actual - (1.0 - hole)).abs() < 1e-9,
                    "{half}, {y}: {actual}"
                );
            }
        }
    }

    #[test]
    fn 半平面で切り取る() {
        let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        assert_eq!(clip(&square, |_| 1.0), square);
        assert!(clip(&square, |_| -1.0).is_empty());
        assert_eq!(clip(&square, |[x, _]| x), square);
        assert_eq!(
            clip(&square, |[x, _]| x - 1.0),
            [[1.0, 0.0], [4.0, 0.0], [4.0, 4.0], [1.0, 4.0]]
        );
        // 角をちょうど通る直線では、角を2回数えない。
        assert_eq!(
            clip(&square, |[x, y]| x - y),
            [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0]]
        );
    }

    #[test]
    fn 縁を滑らかにできない多角形は作らない() {
        let fill = |points: &[Point]| Mesh::polygon(points, Style::Fill);
        // 点が重なる、一直線に並ぶ、内側に収まる円の半径が0.5より小さい、辺が交差する。
        assert_eq!(fill(&[[1.0, 1.0], [1.0, 1.0], [9.0, 5.0]]), None);
        assert_eq!(fill(&[[1.0, 1.0], [5.0, 5.0], [9.0, 9.0]]), None);
        assert_eq!(fill(&[[0.0, 0.0], [1.6, 0.0], [0.0, 1.6]]), None);
        assert!(fill(&[[0.0, 0.0], [1.8, 0.0], [0.0, 1.8]]).is_some());
        assert_eq!(
            fill(&[[0.0, 0.0], [9.0, 9.0], [9.0, 0.0], [0.0, 8.0]]),
            None
        );
    }

    #[test]
    fn 線は両端を半画素ずらす() {
        for (start, end, half) in [
            ([2.0, 3.0], [9.0, 3.0], 0.5),
            ([9.0, 3.0], [2.0, 3.0], 1.0),
            ([4.0, 9.5], [4.0, 1.25], 1.75),
            ([2.0, 3.0], [14.0, 8.0], 2.5),
            ([4.0, 5.0], [14.0, 9.0], 0.5),
        ] {
            let mesh = Mesh::line(start, end, half).unwrap();
            let [x, y] = sub(end, start);
            let length = x.hypot(y);
            let direction = [x / length, y / length];
            assert_opacity(&mesh, [-3.0, -3.0, 20.0, 15.0], |point| {
                let from_start = sub(point, add(start, [0.5; 2]));
                let along = dot(from_start, direction);
                let across = cross(from_start, direction).abs();
                ramp(across, half) * ramp(-0.5 - along, 0.0) * ramp(along - (length - 0.5), 0.0)
            });
        }
        // どの向きでも、太さが1の線を描ける。
        for i in 0..1000 {
            let (sin, cos) = (f64::from(i) * TAU / 1000.0).sin_cos();
            let start = [300.1, -70.3];
            for length in [1.001, 33.3] {
                let end = add(start, [length * cos, length * sin]);
                assert!(Mesh::line(start, end, 0.5).is_some(), "{i}, {length}");
            }
        }
        assert_eq!(Mesh::line([1.0, 1.0], [1.9, 1.0], 3.0), None);
        assert!(Mesh::line([1.0, 1.0], [2.0, 1.0], 3.0).is_some());
    }

    #[test]
    fn 円の縁は中心からの距離で決まる() {
        let center = [10.0, 12.0];
        let radius = [7.0, 4.0];
        for (posnum, angle) in [(3, 0.0), (5, 0.7), (64, 0.0)] {
            for style in [
                Style::Fill,
                Style::Line(0.5),
                Style::Line(1.25),
                Style::Line(6.0),
            ] {
                let mesh = Mesh::ellipse(center, radius, posnum, angle, style).unwrap();
                // 円の上の点を通る半直線の上では、横と縦の半径に加えた長さが、縁からの距離になる。
                for i in 0..posnum {
                    // 辺の上を避けて、わずかにずらす。
                    let turn = TAU * i as f64 / posnum as f64 + angle + 1e-9;
                    for step in -80..=160 {
                        let distance = f64::from(step) * 0.05 + 0.001;
                        let size = radius.map(|radius| radius + distance);
                        if size[0] < 0.0 || size[1] < 0.0 {
                            continue;
                        }
                        let point = add(center, [size[0] * turn.cos(), size[1] * turn.sin()]);
                        let expected = match style {
                            Style::Fill => ramp(distance, 0.5),
                            // 穴がない。
                            Style::Line(6.0) => ramp(distance, 6.0),
                            Style::Line(half) => ramp(distance.abs(), half),
                        };
                        let actual = opacity(&mesh, point);
                        assert!(
                            (actual - expected).abs() < 1e-6,
                            "{posnum}, {style:?}, {i}, {distance}: {actual} != {expected}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn 角の丸い矩形の縁() {
        let (min, max) = ([2.0, 3.0], [22.0, 17.0]);
        let radius = [5.0, 3.0];
        let mesh = |style| Mesh::round_rect(max, min, radius, 9, style).unwrap().0;
        // 辺の直線の部分では、辺からの距離で決まる。
        let sides = [
            ([12.0, min[1]], [0.0, -1.0]),
            ([12.0, max[1]], [0.0, 1.0]),
            ([min[0], 10.0], [-1.0, 0.0]),
            ([max[0], 10.0], [1.0, 0.0]),
        ];
        // 円弧の途中では、円弧の中心からの距離で決まる。円弧の半径は、`radius`より0.5大きい。
        let diagonal = 0.5_f64.sqrt();
        let corners = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)].map(|(x, y)| {
            let direction = [x * diagonal, y * diagonal];
            let side = |sign: f64, min, max, radius| {
                if sign > 0.0 {
                    max - radius
                } else {
                    min + radius
                }
            };
            let radius = radius.map(|radius| radius + 0.5);
            let center = [
                side(x, min[0], max[0], radius[0]),
                side(y, min[1], max[1], radius[1]),
            ];
            let on_edge = [radius[0] * direction[0], radius[1] * direction[1]];
            (add(center, on_edge), direction)
        });
        for style in [Style::Fill, Style::Line(0.5), Style::Line(2.0)] {
            let mesh = mesh(style);
            for (point, direction) in sides.into_iter().chain(corners) {
                for step in -60..60 {
                    let distance = f64::from(step) * 0.05 + 0.001;
                    let point = add(point, scale(direction, distance));
                    let expected = match style {
                        Style::Fill => ramp(distance, 0.0),
                        Style::Line(half) => ramp((distance + 0.5).abs(), half),
                    };
                    let actual = opacity(&mesh, add(point, [1e-9, 2e-9]));
                    assert!(
                        (actual - expected).abs() < 1e-6,
                        "{style:?}, {point:?}: {actual} != {expected}"
                    );
                }
            }
        }
        // 半径は矩形に収まるように小さくする。このときは楕円と同じ形になる。
        let ellipse = Mesh::ellipse([12.0, 10.0], [9.5, 6.5], 32, 0.0, Style::Fill).unwrap();
        let (round, _) = Mesh::round_rect(min, max, [99.0, 99.0], 9, Style::Fill).unwrap();
        for i in 0..400 {
            let point = [f64::from(i % 20) + 2.13, f64::from(i / 20) * 0.7 + 3.17];
            assert!((opacity(&round, point) - opacity(&ellipse, point)).abs() < 1e-9);
        }
    }

    #[test]
    fn 線が角の半径より太ければ内側の角はとがる() {
        // 太さ6の線の内側の縁は、矩形より3.5だけ内側になる。角の半径は1.5なので、円弧は残らない。
        let (mesh, _) =
            Mesh::round_rect([0.0, 0.0], [20.0, 20.0], [1.0; 2], 5, Style::Line(3.0)).unwrap();
        for (point, expected) in [
            ([3.3, 3.4], 0.7),
            ([4.2, 4.2], 0.0),
            ([3.3, 10.3], 0.7),
            ([2.9, 2.8], 1.0),
            ([16.7, 4.5], 0.7),
        ] {
            assert!(
                (opacity(&mesh, point) - expected).abs() < 1e-9,
                "{point:?}: {}",
                opacity(&mesh, point)
            );
        }
    }

    #[test]
    fn 細い線は太さ1として扱う() {
        assert_eq!(Style::line(0.0), Style::Line(0.5));
        assert_eq!(Style::line(-3.0), Style::Line(0.5));
        assert_eq!(Style::line(1.0), Style::Line(0.5));
        assert_eq!(Style::line(1.005), Style::Line(0.5));
        assert_eq!(Style::line(1.015_625), Style::Line(0.507_812_5));
        assert_eq!(Style::line(1.25), Style::Line(0.625));
        assert_eq!(Style::line(2.5), Style::Line(1.25));
    }
}
