//! 最も近い点の計算。すべて`f64`で行う。
//!
//! 図形の間で最も近い点は、内部どうし、または一方の端や辺の上にある。それぞれの候補を求め、距離を比べて選ぶ。
//! 候補はどれも実際に図形の上にある点なので、平行に近い線分やつぶれた三角形でも、誤った距離にならない。

use super::shape::{Segment, Triangle};
use crate::math::{Real, VectorD};

/// 座標の丸めで生じうる、図形の間の距離の誤差。`largest`は、座標と半径の絶対値の最大値。
///
/// 値を1つ丸めると、最大で`EPSILON / 2 * largest`ずれる。3成分がずれた点は√3倍動く。
/// 2つの図形の点と2つの半径が同時にずれると、合計は`(√3 + 1) * EPSILON * largest`になる。
/// 途中の計算の誤差を見込み、切りのよい4倍とする。
pub fn tolerance<T: Real>(largest: f64) -> f64 {
    4.0 * T::EPSILON.to_f64() * largest
}

/// 線分の上の点。
#[derive(Debug, Clone, Copy)]
pub struct OnSegment {
    pub t: f64,
    pub position: VectorD,
}

/// 三角形の上の点。
#[derive(Debug, Clone, Copy)]
pub struct OnTriangle {
    pub weights: [f64; 3],
    pub position: VectorD,
}

/// 点に最も近い、図形の上の点。
#[derive(Debug, Clone, Copy)]
pub struct Nearest<P> {
    pub distance_square: f64,
    pub on: P,
}

/// 線分と別の図形の、最も近い点の組。
#[derive(Debug, Clone, Copy)]
pub struct Pair<P> {
    pub distance_square: f64,
    pub segment: OnSegment,
    pub other: P,
}

/// 線分の`t`の位置にある点。両端では、丸め誤差なしに端の座標を返す。
fn at(segment: Segment<f64>, t: f64) -> OnSegment {
    let position = if t <= 0.0 {
        segment.start
    } else if t >= 1.0 {
        segment.end
    } else {
        segment.start + (segment.end - segment.start) * t
    };
    OnSegment {
        t: t.clamp(0.0, 1.0),
        position,
    }
}

pub fn segment_point(segment: Segment<f64>, point: VectorD) -> Nearest<OnSegment> {
    let direction = segment.end - segment.start;
    let along = direction.dot(point - segment.start);
    let square = direction.square_size();
    // 長さが0の線分では`along`も0になり、始点を選ぶ。
    let t = if along <= 0.0 {
        0.0
    } else if along >= square {
        1.0
    } else {
        along / square
    };
    let on = at(segment, t);
    Nearest {
        distance_square: (point - on.position).square_size(),
        on,
    }
}

/// 候補から最も近い組を選ぶ。距離が同じ候補が複数あれば、線分の始点に最も近いものを選ぶ。
///
/// 最短との差が`tie`以下の候補は、同じ距離とみなす。距離が`contact`以下の候補は、どれも接触とみなす。
fn select<P: Copy, const N: usize>(candidates: [Pair<P>; N], tie: f64, contact: f64) -> Pair<P> {
    let distances = candidates.map(|pair| pair.distance_square.sqrt());
    let minimum = distances.into_iter().fold(f64::INFINITY, f64::min);
    let limit = contact.max(minimum + tie);
    let mut selected: Option<Pair<P>> = None;
    for (candidate, distance) in candidates.into_iter().zip(distances) {
        let is_earlier = selected.is_none_or(|pair| candidate.segment.t < pair.segment.t);
        if distance <= limit && is_earlier {
            selected = Some(candidate);
        }
    }
    selected.unwrap_or(candidates[0])
}

/// `a`の`t`の位置にある点と、それに最も近い`b`の上の点の組。
fn pair_from_a(a: Segment<f64>, b: Segment<f64>, t: f64) -> Pair<OnSegment> {
    let segment = at(a, t);
    let nearest = segment_point(b, segment.position);
    Pair {
        distance_square: nearest.distance_square,
        segment,
        other: nearest.on,
    }
}

/// `b`の`t`の位置にある点と、それに最も近い`a`の上の点の組。
fn pair_from_b(a: Segment<f64>, b: Segment<f64>, t: f64) -> Pair<OnSegment> {
    let Pair {
        distance_square,
        segment,
        other,
    } = pair_from_a(b, a, t);
    Pair {
        distance_square,
        segment: other,
        other: segment,
    }
}

/// `segment`が`a`、`other`が`b`の上の点になる。
pub fn segment_segment(
    a: Segment<f64>,
    b: Segment<f64>,
    tie: f64,
    contact: f64,
) -> Pair<OnSegment> {
    let (direction_a, direction_b) = (a.end - a.start, b.end - b.start);
    // 両方に垂直な向き。平行に近いときも、内積だけの式より誤差が小さい。
    let normal = direction_a.cross(direction_b);
    let square = normal.square_size();
    let crossing = if square > 0.0 {
        (b.start - a.start).cross(direction_b).dot(normal) / square
    } else {
        0.0
    };
    select(
        [
            pair_from_a(a, b, 0.0),
            pair_from_a(a, b, 1.0),
            pair_from_b(a, b, 0.0),
            pair_from_b(a, b, 1.0),
            pair_from_a(a, b, crossing),
        ],
        tie,
        contact,
    )
}

/// 三角形の法線。長さは、面積の2倍になる。
///
/// 最も長い辺から見た高さが`flat`以下なら、向きが定まらないため`None`を返す。
fn triangle_normal(triangle: Triangle<f64>, flat: f64) -> Option<VectorD> {
    let [a, b, c] = triangle.positions;
    let normal = (b - a).cross(c - a);
    let longest = [b - a, c - b, a - c]
        .into_iter()
        .map(VectorD::square_size)
        .fold(0.0, f64::max)
        .sqrt();
    (normal.size() > flat * longest).then_some(normal)
}

/// 点を三角形の平面に投影した位置の重み。三角形の外側では、負の値を含む。
pub fn barycenter(triangle: Triangle<f64>, point: VectorD, flat: f64) -> Option<[f64; 3]> {
    let normal = triangle_normal(triangle, flat)?;
    let square = normal.square_size();
    let [a, b, c] = triangle.positions;
    let weight = |from: VectorD, to: VectorD| {
        // 向かいの辺と点が作る三角形の、符号付きの面積の比。
        (to - from).cross(point - from).dot(normal) / square
    };
    Some([weight(b, c), weight(c, a), weight(a, b)])
}

/// `index`番目の頂点から次の頂点までの辺。
fn edge(triangle: Triangle<f64>, index: usize) -> Segment<f64> {
    let positions = triangle.positions;
    Segment::new(positions[index], positions[(index + 1) % 3])
}

/// `index`番目の辺の上の点を、三角形の上の点として表す。
fn on_edge(index: usize, on: OnSegment) -> OnTriangle {
    let mut weights = [0.0; 3];
    weights[index] = 1.0 - on.t;
    weights[(index + 1) % 3] = on.t;
    OnTriangle {
        weights,
        position: on.position,
    }
}

pub fn triangle_point(triangle: Triangle<f64>, point: VectorD, flat: f64) -> Nearest<OnTriangle> {
    let on_edges = [0, 1, 2].map(|index| {
        let nearest = segment_point(edge(triangle, index), point);
        Nearest {
            distance_square: nearest.distance_square,
            on: on_edge(index, nearest.on),
        }
    });
    let mut selected = on_edges[0];
    for candidate in on_edges
        .into_iter()
        .skip(1)
        .chain(inside(triangle, point, flat))
    {
        if candidate.distance_square < selected.distance_square {
            selected = candidate;
        }
    }
    selected
}

/// 点を投影した位置が三角形の内側にあれば、その位置を返す。
fn inside(triangle: Triangle<f64>, point: VectorD, flat: f64) -> Option<Nearest<OnTriangle>> {
    let weights = barycenter(triangle, point, flat)?;
    if weights.into_iter().any(|weight| weight < 0.0) {
        return None;
    }
    let normal = triangle_normal(triangle, flat)?.normalize()?;
    let offset = normal * normal.dot(point - triangle.positions[0]);
    Some(Nearest {
        distance_square: offset.square_size(),
        on: OnTriangle {
            weights,
            position: point - offset,
        },
    })
}

/// 線分が三角形の平面を横切るときの、横切る点と、それに最も近い三角形の上の点の組。
fn crossing(segment: Segment<f64>, triangle: Triangle<f64>, tie: f64) -> Option<Pair<OnTriangle>> {
    let normal = triangle_normal(triangle, tie)?.normalize()?;
    let height = |point: VectorD| normal.dot(point - triangle.positions[0]);
    let (start, end) = (height(segment.start), height(segment.end));
    if (start <= 0.0) == (end <= 0.0) {
        return None;
    }
    let on = at(segment, start / (start - end));
    let mut pair = pair_from_segment(on, triangle, tie);
    if pair.distance_square.sqrt() <= tie {
        // 貫いている。横切る点の丸め誤差を、距離に含めない。
        pair.distance_square = 0.0;
        pair.other.position = on.position;
    }
    Some(pair)
}

fn pair_from_segment(on: OnSegment, triangle: Triangle<f64>, flat: f64) -> Pair<OnTriangle> {
    let nearest = triangle_point(triangle, on.position, flat);
    Pair {
        distance_square: nearest.distance_square,
        segment: on,
        other: nearest.on,
    }
}

pub fn segment_triangle(
    segment: Segment<f64>,
    triangle: Triangle<f64>,
    tie: f64,
    contact: f64,
) -> Pair<OnTriangle> {
    let start = pair_from_segment(at(segment, 0.0), triangle, tie);
    let end = pair_from_segment(at(segment, 1.0), triangle, tie);
    let [edge0, edge1, edge2] = [0, 1, 2].map(|index| {
        let pair = segment_segment(segment, edge(triangle, index), tie, contact);
        Pair {
            distance_square: pair.distance_square,
            segment: pair.segment,
            other: on_edge(index, pair.other),
        }
    });
    let crossing = crossing(segment, triangle, tie).unwrap_or(start);
    select([crossing, start, end, edge0, edge1, edge2], tie, contact)
}

/// 2つの三角形の間の距離の2乗。
///
/// 最も近い点の少なくとも一方は、辺の上にある。
pub fn triangle_triangle(a: Triangle<f64>, b: Triangle<f64>, tie: f64) -> f64 {
    let from_edges = |from: Triangle<f64>, to: Triangle<f64>| {
        [0, 1, 2].map(|index| segment_triangle(edge(from, index), to, tie, 0.0).distance_square)
    };
    from_edges(a, b)
        .into_iter()
        .chain(from_edges(b, a))
        .fold(f64::INFINITY, f64::min)
}
