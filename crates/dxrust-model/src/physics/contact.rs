//! 2つの剛体の接点の検出。

use dxrust_core::math::VectorD;

use super::{math::Basis, shape::Shape};

/// 2つの剛体の間に置く接点の個数の上限。
const MAX_POINT_NUM: usize = 4;

/// 2つの向きが平行とみなす、間の角度の正弦の2乗。約3度。
const PARALLEL_SQUARE_SIN: f64 = 3e-3;

/// 辺どうしの向きを、面の向きより優先する、深さの差の割合。面の接点の方が安定するので、差が小さければ面を使う。
const EDGE_PREFERENCE: f64 = 0.05;

/// 形と姿勢。
#[derive(Debug, Clone, Copy)]
pub struct Collider {
    pub shape: Shape,
    pub position: VectorD,
    pub basis: Basis,
}

/// 接点。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// 2つの表面の中間の位置。
    pub position: VectorD,
    /// 1つ目の剛体から2つ目の剛体への向き。長さは1。
    pub normal: VectorD,
    /// 表面の間の距離。重なっていれば負になる。
    pub distance: f64,
}

/// 接点の並び。
#[derive(Debug, Default)]
pub struct Points {
    pub points: Vec<Point>,
}

impl Points {
    /// `margin`より離れていなければ加える。
    fn push(&mut self, point: Point, margin: f64) {
        if point.distance <= margin {
            self.points.push(point);
        }
    }

    /// 2つ目の剛体から1つ目の剛体への向きに変える。
    fn flip(&mut self) {
        for point in &mut self.points {
            point.normal = -point.normal;
        }
    }
}

/// `a`と`b`の表面が、`margin`より離れていない所の接点を、`points`に入れる。元の内容は消す。
pub fn collide(a: &Collider, b: &Collider, margin: f64, points: &mut Points) {
    points.points.clear();
    match (a.shape, b.shape) {
        (
            Shape::Round {
                radius: radius_a,
                half_height: half_a,
            },
            Shape::Round {
                radius: radius_b,
                half_height: half_b,
            },
        ) => {
            let segment = |collider: &Collider, half: f64| Segment {
                center: collider.position,
                axis: collider.basis.0[1],
                half,
            };
            collide_segments(
                (&segment(a, half_a), radius_a),
                (&segment(b, half_b), radius_b),
                margin,
                points,
            );
        }
        (
            Shape::Box { half },
            Shape::Round {
                radius,
                half_height,
            },
        ) => collide_box_segment((a, half), (b, half_height), radius, margin, points),
        (
            Shape::Round {
                radius,
                half_height,
            },
            Shape::Box { half },
        ) => {
            collide_box_segment((b, half), (a, half_height), radius, margin, points);
            points.flip();
        }
        (Shape::Box { half: half_a }, Shape::Box { half: half_b }) => {
            collide_boxes((a, half_a), (b, half_b), margin, points);
        }
    }
}

struct Segment {
    center: VectorD,
    axis: VectorD,
    half: f64,
}

impl Segment {
    fn at(&self, offset: f64) -> VectorD {
        self.center + self.axis * offset
    }

    /// `point`に最も近い位置の、中心からの長さ。
    fn nearest(&self, point: VectorD) -> f64 {
        ((point - self.center).dot(self.axis)).clamp(-self.half, self.half)
    }
}

/// 2つの線分の最も近い位置の、それぞれの中心からの長さ。平行でないこと。
fn nearest_offsets(a: &Segment, b: &Segment) -> (f64, f64) {
    let between = b.center - a.center;
    let cos = a.axis.dot(b.axis);
    let (on_a, on_b) = (between.dot(a.axis), between.dot(b.axis));
    let offset = ((on_a - on_b * cos) / (1.0 - cos * cos)).clamp(-a.half, a.half);
    let offset_b = b.nearest(a.at(offset));
    // `b`の端で止まったら、その端に近い位置を選び直す。
    (a.nearest(b.at(offset_b)), offset_b)
}

fn collide_segments(
    (a, radius_a): (&Segment, f64),
    (b, radius_b): (&Segment, f64),
    margin: f64,
    points: &mut Points,
) {
    let mut push = |offset_a: f64, offset_b: f64| {
        let (from, to) = (a.at(offset_a), b.at(offset_b));
        let between = to - from;
        let distance = between.size();
        // 中心が重なっていれば、線分に垂直な向きに押し出す。
        let normal = if distance > 1e-9 {
            between * (1.0 / distance)
        } else {
            let normal = a.axis.cross(b.axis);
            (normal.normalize()).unwrap_or_else(|| super::math::tangents(a.axis)[0])
        };
        let position = (from + normal * radius_a + to - normal * radius_b) * 0.5;
        points.push(
            Point {
                position,
                normal,
                distance: distance - radius_a - radius_b,
            },
            margin,
        );
    };
    let is_parallel =
        a.half > 0.0 && b.half > 0.0 && a.axis.cross(b.axis).square_size() < PARALLEL_SQUARE_SIN;
    if is_parallel {
        // 横に並ぶ範囲の両端に置く。
        let center = (b.center - a.center).dot(a.axis);
        let half = b.half * a.axis.dot(b.axis).abs();
        let start = (center - half).max(-a.half);
        let end = (center + half).min(a.half);
        if start < end {
            for offset in [start, end] {
                push(offset, b.nearest(a.at(offset)));
            }
            return;
        }
        // 範囲が重ならなければ、向かい合う端が最も近い。
        let offset_a = if center > 0.0 { a.half } else { -a.half };
        let offset_b = b.nearest(a.at(offset_a));
        push(a.nearest(b.at(offset_b)), offset_b);
        return;
    }
    let (offset_a, offset_b) = if a.half == 0.0 {
        (0.0, b.nearest(a.center))
    } else if b.half == 0.0 {
        (a.nearest(b.center), 0.0)
    } else {
        nearest_offsets(a, b)
    };
    push(offset_a, offset_b);
}

/// 箱の座標での、線分の始点と、終点までの差。
struct LocalSegment {
    start: [f64; 3],
    delta: [f64; 3],
}

impl LocalSegment {
    fn at(&self, rate: f64) -> [f64; 3] {
        std::array::from_fn(|axis| self.start[axis] + self.delta[axis] * rate)
    }

    /// 箱に最も近い位置の割合。
    ///
    /// 距離の2乗は下に凸で、各軸で面を横切る所の間では2次関数になる。
    fn nearest_to_box(&self, half: [f64; 3]) -> f64 {
        let slope = |rate: f64| -> f64 {
            let position = self.at(rate);
            (0..3)
                .map(|axis| {
                    let limit = half[axis];
                    (position[axis] - position[axis].clamp(-limit, limit)) * self.delta[axis]
                })
                .sum()
        };
        let mut rates = [0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        for axis in 0..3 {
            for (side, limit) in [half[axis], -half[axis]].into_iter().enumerate() {
                let rate = (limit - self.start[axis]) / self.delta[axis];
                if rate > 0.0 && rate < 1.0 {
                    rates[1 + axis * 2 + side] = rate;
                }
            }
        }
        rates.sort_unstable_by(f64::total_cmp);
        let mut previous = (0.0, slope(0.0));
        if previous.1 >= 0.0 {
            return 0.0;
        }
        for rate in rates {
            let next = (rate, slope(rate));
            if next.1 >= 0.0 {
                let width = next.1 - previous.1;
                return if width > 0.0 {
                    previous.0 - previous.1 * (next.0 - previous.0) / width
                } else {
                    next.0
                };
            }
            previous = next;
        }
        1.0
    }

    /// `face`に垂直な軸のほかの座標が、面の中にある範囲。
    fn clip_to_face(&self, half: [f64; 3], face: usize) -> Option<(f64, f64)> {
        let (mut start, mut end) = (0.0_f64, 1.0_f64);
        for axis in (0..3).filter(|&axis| axis != face) {
            let (position, delta) = (self.start[axis], self.delta[axis]);
            if delta == 0.0 {
                if position.abs() > half[axis] {
                    return None;
                }
                continue;
            }
            let (first, second) = (
                (-half[axis] - position) / delta,
                (half[axis] - position) / delta,
            );
            start = start.max(first.min(second));
            end = end.min(first.max(second));
        }
        (start <= end).then_some((start, end))
    }
}

fn collide_box_segment(
    (collider, half): (&Collider, [f64; 3]),
    (segment, half_height): (&Collider, f64),
    radius: f64,
    margin: f64,
    points: &mut Points,
) {
    let center = collider
        .basis
        .apply_inverse(segment.position - collider.position);
    let axis = collider
        .basis
        .apply_inverse(segment.basis.0[1] * half_height);
    let local = LocalSegment {
        start: std::array::from_fn(|index| center[index] - axis[index]),
        delta: axis.map(|value| value * 2.0),
    };
    let mut push = |on_segment: [f64; 3], normal: [f64; 3], distance: f64| {
        let normal = collider.basis.apply(normal);
        let position = collider.position + collider.basis.apply(on_segment)
            // 線分の側の表面から、間の距離の半分だけ戻る。
            - normal * (radius + distance / 2.0);
        points.push(
            Point {
                position,
                normal,
                distance,
            },
            margin,
        );
    };

    let rate = local.nearest_to_box(half);
    let nearest = local.at(rate);
    let gap: [f64; 3] =
        std::array::from_fn(|axis| nearest[axis] - nearest[axis].clamp(-half[axis], half[axis]));
    let distance = gap.iter().map(|value| value * value).sum::<f64>().sqrt();
    // 触れる面の番号と向き。
    let (face, sign) = if distance > 0.0 {
        // 面の端で最も近いときは、誤差でわずかに外側にあっても、面で支える。
        let is_face = |axis: &usize| gap[*axis].abs() > distance * (1.0 - 1e-8);
        let Some(axis) = (0..3).find(is_face) else {
            // 辺か頂点が最も近い。
            push(
                nearest,
                gap.map(|value| value / distance),
                distance - radius,
            );
            return;
        };
        (axis, gap[axis].signum())
    } else {
        // 線分が箱に入っていれば、最も短い距離で押し出せる面を選ぶ。
        let end = local.at(1.0);
        let depth =
            |axis: usize, sign: f64| half[axis] - (local.start[axis] * sign).min(end[axis] * sign);
        (0..3)
            .flat_map(|axis| [(axis, 1.0), (axis, -1.0)])
            .min_by(|a, b| depth(a.0, a.1).total_cmp(&depth(b.0, b.1)))
            .unwrap_or((0, 1.0))
    };
    let mut normal = [0.0; 3];
    normal[face] = sign;
    let (start, end) = local.clip_to_face(half, face).unwrap_or((rate, rate));
    let mut push_at = |rate: f64| {
        let position = local.at(rate);
        push(
            position,
            normal,
            position[face] * sign - half[face] - radius,
        );
    };
    push_at(start);
    if end - start > 1e-6 && half_height > 0.0 {
        push_at(end);
    }
}

/// 箱どうしの接点。
///
/// 面と辺の15の向きのうち、重なりが最も浅いものに沿って押し出す。
fn collide_boxes(
    (a, half_a): (&Collider, [f64; 3]),
    (b, half_b): (&Collider, [f64; 3]),
    margin: f64,
    points: &mut Points,
) {
    let between = b.position - a.position;
    // `axis`に沿う、表面の間の距離。
    let gap = |axis: VectorD| {
        let reach = |collider: &Collider, half: [f64; 3]| -> f64 {
            (0..3)
                .map(|index| collider.basis.0[index].dot(axis).abs() * half[index])
                .sum()
        };
        between.dot(axis).abs() - reach(a, half_a) - reach(b, half_b)
    };
    // 面の持ち主が`a`かと、面に垂直な軸の番号。
    let mut best_face = (f64::NEG_INFINITY, true, 0);
    for (collider, is_a) in [(a, true), (b, false)] {
        for (index, &axis) in collider.basis.0.iter().enumerate() {
            let gap = gap(axis);
            if gap > margin {
                return;
            }
            // `b`の面は、はっきり浅いときだけ使い、似た深さの面の間で行き来しないようにする。
            if gap > best_face.0 + if is_a { 0.0 } else { 1e-6 } {
                best_face = (gap, is_a, index);
            }
        }
    }
    let mut best_edge = None;
    let mut edge_gap = f64::NEG_INFINITY;
    for (index_a, &axis_a) in a.basis.0.iter().enumerate() {
        for (index_b, &axis_b) in b.basis.0.iter().enumerate() {
            let cross = axis_a.cross(axis_b);
            if cross.square_size() < PARALLEL_SQUARE_SIN {
                continue;
            }
            let axis = cross * (1.0 / cross.size());
            let gap = gap(axis);
            if gap > margin {
                return;
            }
            if gap > edge_gap {
                edge_gap = gap;
                best_edge = Some((axis, index_a, index_b));
            }
        }
    }
    let size = half_a.into_iter().chain(half_b).fold(0.0, f64::max);
    if let Some((axis, index_a, index_b)) = best_edge
        && edge_gap > best_face.0 + size * EDGE_PREFERENCE
    {
        let normal = if between.dot(axis) < 0.0 { -axis } else { axis };
        // 相手の側で、向きに沿って最も遠い辺。
        let edge = |collider: &Collider, half: [f64; 3], index: usize, normal: VectorD| {
            let corner = std::array::from_fn(|axis| {
                if axis == index {
                    0.0
                } else {
                    half[axis] * collider.basis.0[axis].dot(normal).signum()
                }
            });
            Segment {
                center: collider.position + collider.basis.apply(corner),
                axis: collider.basis.0[index],
                half: half[index],
            }
        };
        let edge_a = edge(a, half_a, index_a, normal);
        let edge_b = edge(b, half_b, index_b, -normal);
        let (offset_a, offset_b) = nearest_offsets(&edge_a, &edge_b);
        points.push(
            Point {
                position: (edge_a.at(offset_a) + edge_b.at(offset_b)) * 0.5,
                normal,
                distance: edge_gap,
            },
            margin,
        );
        return;
    }
    let (_, is_a, face) = best_face;
    if is_a {
        collide_face((a, half_a), (b, half_b), face, margin, points);
    } else {
        collide_face((b, half_b), (a, half_a), face, margin, points);
        points.flip();
    }
}

/// `a`の`face`番の軸に垂直な面と、`b`の向かい合う面との接点。
fn collide_face(
    (a, half_a): (&Collider, [f64; 3]),
    (b, half_b): (&Collider, [f64; 3]),
    face: usize,
    margin: f64,
    points: &mut Points,
) {
    let sign = (b.position - a.position).dot(a.basis.0[face]).signum();
    let normal = a.basis.0[face] * sign;
    // `b`の面のうち、最も向かい合うもの。
    let facing = b.basis.apply_inverse(normal);
    let other = (0..3)
        .max_by(|&i, &j| facing[i].abs().total_cmp(&facing[j].abs()))
        .unwrap_or(0);
    let (side1, side2) = ((other + 1) % 3, (other + 2) % 3);
    let mut polygon: Vec<[f64; 3]> = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
        .map(|(sign1, sign2)| {
            let mut corner = [0.0; 3];
            corner[other] = -half_b[other] * facing[other].signum();
            corner[side1] = half_b[side1] * sign1;
            corner[side2] = half_b[side2] * sign2;
            let corner = b.position + b.basis.apply(corner);
            a.basis.apply_inverse(corner - a.position)
        })
        .to_vec();
    // `a`の面の4つの辺で切り取る。
    for axis in (0..3).filter(|&axis| axis != face) {
        for side in [1.0, -1.0] {
            let height = |point: &[f64; 3]| point[axis] * side - half_a[axis];
            let mut clipped = Vec::with_capacity(polygon.len() + 1);
            for (index, point) in polygon.iter().enumerate() {
                let next = &polygon[(index + 1) % polygon.len()];
                let (now_height, next_height) = (height(point), height(next));
                if now_height <= 0.0 {
                    clipped.push(*point);
                }
                if (now_height < 0.0 && next_height > 0.0)
                    || (now_height > 0.0 && next_height < 0.0)
                {
                    let rate = now_height / (now_height - next_height);
                    clipped.push(std::array::from_fn(|axis| {
                        point[axis] + (next[axis] - point[axis]) * rate
                    }));
                }
            }
            polygon = clipped;
        }
    }
    let mut found: Vec<([f64; 3], f64)> = (polygon.into_iter())
        .map(|point| (point, point[face] * sign - half_a[face]))
        .filter(|&(_, distance)| distance <= margin)
        .collect();
    reduce(&mut found);
    for (point, distance) in found {
        let position = a.position + a.basis.apply(point) - normal * (distance / 2.0);
        points.push(
            Point {
                position,
                normal,
                distance,
            },
            margin,
        );
    }
}

/// 接点を、広がりを保って[`MAX_POINT_NUM`]個までに減らす。
fn reduce(points: &mut Vec<([f64; 3], f64)>) {
    if points.len() <= MAX_POINT_NUM {
        return;
    }
    let square_distance = |a: &[f64; 3], b: &[f64; 3]| -> f64 {
        (0..3).map(|axis| (a[axis] - b[axis]).powi(2)).sum()
    };
    let deepest = (points.iter().enumerate())
        .min_by(|a, b| a.1.1.total_cmp(&b.1.1))
        .map_or(0, |(index, _)| index);
    points.swap(0, deepest);
    // 選んだものから最も遠いものを、順に選ぶ。
    for num in 1..MAX_POINT_NUM {
        let (selected, rest) = points.split_at(num);
        let distance = |point: &[f64; 3]| {
            (selected.iter())
                .map(|(selected, _)| square_distance(selected, point))
                .fold(f64::INFINITY, f64::min)
        };
        let farthest = (rest.iter().enumerate())
            .max_by(|a, b| distance(&a.1.0).total_cmp(&distance(&b.1.0)))
            .map_or(0, |(index, _)| index);
        points.swap(num, num + farthest);
    }
    points.truncate(MAX_POINT_NUM);
}

#[cfg(test)]
mod tests {
    use dxrust_core::math::Vector;

    use super::*;
    use crate::{RigidBodyShape, rigid::rotation_vector};

    const FAR: f64 = 1e9;

    /// 試験に使う、決まった順の数。
    struct Numbers(u64);

    impl Numbers {
        /// `-1.0`から`1.0`まで。
        fn next(&mut self) -> f64 {
            self.0 = (self.0.wrapping_mul(6_364_136_223_846_793_005)).wrapping_add(1_442_695_041);
            (self.0 >> 40) as f64 / f64::from(1 << 23) - 1.0
        }

        fn vector(&mut self) -> VectorD {
            VectorD::new(self.next(), self.next(), self.next())
        }

        fn collider(&mut self, shape: RigidBodyShape, position: VectorD) -> Collider {
            let size = [(); 3].map(|()| (0.7 + 0.5 * self.next()) as f32);
            let size = Vector::new(size[0], size[1], size[2]);
            Collider {
                shape: Shape::new(shape, size),
                position,
                basis: Basis::new(rotation_vector(self.vector() * 3.0)),
            }
        }
    }

    /// 形から半径を除いた、線分か箱の中で、`point`に最も近い位置と、除いた半径。
    fn core_nearest(collider: &Collider, point: VectorD) -> (VectorD, f64) {
        let local = collider.basis.apply_inverse(point - collider.position);
        let (half, radius) = match collider.shape {
            Shape::Round {
                radius,
                half_height,
            } => ([0.0, half_height, 0.0], radius),
            Shape::Box { half } => (half, 0.0),
        };
        let nearest = std::array::from_fn(|axis| local[axis].clamp(-half[axis], half[axis]));
        (collider.position + collider.basis.apply(nearest), radius)
    }

    /// 2つの表面の間の距離。凸の形の間で、最も近い位置を交互に選び続けて求める。`collide`とは別の計算方法。
    /// 線分と箱が重なっていれば、半径の分だけ重なった値になる。
    fn separation(a: &Collider, b: &Collider) -> f64 {
        let mut point = a.position;
        let mut distance = 0.0;
        for _ in 0..20_000 {
            let (on_b, radius_b) = core_nearest(b, point);
            let (on_a, radius_a) = core_nearest(a, on_b);
            distance = (on_b - on_a).size() - radius_a - radius_b;
            if (on_a - point).square_size() < 1e-22 {
                break;
            }
            point = on_a;
        }
        distance
    }

    fn deepest(points: &Points) -> Point {
        *(points.points.iter())
            .min_by(|a, b| a.distance.total_cmp(&b.distance))
            .expect("接点があること")
    }

    const SHAPES: [RigidBodyShape; 3] = [
        RigidBodyShape::Sphere,
        RigidBodyShape::Box,
        RigidBodyShape::Capsule,
    ];

    /// 形の組ごとに、いろいろな姿勢で`check`を呼ぶ。
    fn for_poses(distance: f64, check: impl Fn([RigidBodyShape; 2], &Collider, &Collider)) {
        let mut numbers = Numbers(1);
        for shape_a in SHAPES {
            for shape_b in SHAPES {
                for _ in 0..60 {
                    let position = numbers.vector() * 5.0;
                    let a = numbers.collider(shape_a, position);
                    let offset = numbers.vector() * distance;
                    let b = numbers.collider(shape_b, position + offset);
                    check([shape_a, shape_b], &a, &b);
                }
            }
        }
    }

    #[test]
    fn 離れた形の距離は最も近い表面の間の距離になる() {
        let mut points = Points::default();
        let count = std::cell::Cell::new(0);
        for_poses(4.0, |shapes, a, b| {
            let expected = separation(a, b);
            if expected < 0.01 {
                return;
            }
            count.set(count.get() + 1);
            let mut points = Points::default();
            collide(a, b, FAR, &mut points);
            if shapes == [RigidBodyShape::Box; 2] && points.points.is_empty() {
                return;
            }
            let distance = deepest(&points).distance;
            if shapes == [RigidBodyShape::Box; 2] {
                // 面と辺の向きだけを調べるので、頂点が最も近いときの距離は正確ではない。それでも、触れていない
                // 箱を、重なっているとはみなさない。
                assert!(distance > 0.0, "{distance} {expected}");
            } else {
                assert!(
                    (distance - expected).abs() < 1e-5,
                    "{shapes:?} {distance} {expected}"
                );
            }
            // 触れない距離なら、接点はない。
            collide(a, b, distance - 1e-6, &mut points);
            assert_eq!(points.points, []);
        });
        assert!(count.get() > 300, "{}", count.get());
        collide(
            &Numbers(1).collider(RigidBodyShape::Sphere, VectorD::default()),
            &Numbers(1).collider(RigidBodyShape::Sphere, VectorD::new(9.0, 0.0, 0.0)),
            1.0,
            &mut points,
        );
        assert_eq!(points.points, []);
    }

    #[test]
    fn 重なった形は接点の向きと深さだけ動かすとちょうど離れる() {
        let count = std::cell::Cell::new(0);
        for_poses(0.8, |shapes, a, b| {
            let mut points = Points::default();
            collide(a, b, 0.0, &mut points);
            if points.points.is_empty() {
                assert!(separation(a, b) > -1e-6, "{shapes:?}");
                return;
            }
            count.set(count.get() + 1);
            assert!(points.points.len() <= MAX_POINT_NUM);
            let Point {
                normal, distance, ..
            } = deepest(&points);
            assert!((normal.size() - 1.0).abs() < 1e-9);
            let moved = |rate: f64| Collider {
                position: b.position - normal * (distance * rate),
                ..*b
            };
            let radius = core_nearest(a, a.position).1 + core_nearest(b, b.position).1;
            if shapes.contains(&RigidBodyShape::Box) && -distance > radius {
                // カプセルの中心の線分が箱に入るほど深いと、面の外にはみ出した部分が、箱の辺に残ることがある。
                // 残りは、次の計算から数回で戻す。
                let mut moved = moved(1.0);
                for _ in 0..5 {
                    collide(a, &moved, 0.0, &mut points);
                    if points.points.is_empty() {
                        break;
                    }
                    let Point {
                        normal, distance, ..
                    } = deepest(&points);
                    moved.position -= normal * (distance - 1e-9);
                }
                let after = separation(a, &moved);
                assert!(after > -1e-6, "{shapes:?} {after} {distance}");
                return;
            }
            let after = separation(a, &moved(1.0));
            assert!(after > -1e-6, "{shapes:?} {after} {distance}");
            // 向きが正しくても、深さが足りないと、まだ重なっている。
            let before = separation(a, &moved(0.9));
            assert!(before < 1e-6, "{shapes:?} {before} {distance}");
            let far = separation(a, &moved(1.5));
            assert!(far > 0.0, "{shapes:?} {far}");
        });
        assert!(count.get() > 300, "{}", count.get());
    }

    #[test]
    fn 接点は2つの表面の中間にある() {
        for_poses(1.5, |shapes, a, b| {
            let mut points = Points::default();
            collide(a, b, 0.3, &mut points);
            for point in &points.points {
                for (collider, sign) in [(a, 1.0), (b, -1.0)] {
                    // 表面までの、向きに沿った長さは、どちらの形からも距離の半分になる。
                    let surface = point.position - point.normal * (point.distance / 2.0 * sign);
                    let (nearest, radius) = core_nearest(collider, surface);
                    let outside = (surface - nearest).size() - radius;
                    assert!(outside < 1e-2, "{shapes:?} {outside}");
                }
            }
        });
    }

    #[test]
    fn 順を入れ替えると接点の向きが逆になる() {
        for_poses(1.0, |shapes, a, b| {
            let [mut points, mut flipped] = [Points::default(), Points::default()];
            collide(a, b, 0.1, &mut points);
            collide(b, a, 0.1, &mut flipped);
            assert_eq!(points.points.is_empty(), flipped.points.is_empty());
            if !points.points.is_empty() {
                let (first, second) = (deepest(&points), deepest(&flipped));
                assert!(
                    (first.distance - second.distance).abs() < 0.06,
                    "{shapes:?}"
                );
                assert!(first.normal.dot(b.position - a.position) >= -0.7);
            }
        });
    }

    #[test]
    fn 平らに触れる形は離れた接点で支える() {
        let collider = |shape, size: [f32; 3], position: [f64; 3], turn: VectorD| Collider {
            shape: Shape::new(shape, Vector::new(size[0], size[1], size[2])),
            position: VectorD::new(position[0], position[1], position[2]),
            basis: Basis::new(rotation_vector(turn)),
        };
        let none = VectorD::default();
        let floor = collider(RigidBodyShape::Box, [9.0, 1.0, 9.0], [0.0; 3], none);
        let mut points = Points::default();
        let sorted = |points: &Points| {
            let mut positions: Vec<_> = (points.points.iter())
                .map(|point| {
                    assert!((point.normal - VectorD::new(0.0, 1.0, 0.0)).size() < 1e-9);
                    assert!((point.distance + 0.1).abs() < 1e-9);
                    assert!((point.position.y - 0.95).abs() < 1e-9);
                    [point.position.x, point.position.z].map(|value| (value * 1e6).round() / 1e6)
                })
                .collect();
            positions.sort_by(|a, b| a.partial_cmp(b).expect("比べられること"));
            positions
        };

        let on_floor = collider(RigidBodyShape::Box, [2.0, 0.5, 1.0], [3.0, 1.4, 1.0], none);
        collide(&floor, &on_floor, 0.0, &mut points);
        assert_eq!(
            sorted(&points),
            [[1.0, 0.0], [1.0, 2.0], [5.0, 0.0], [5.0, 2.0]]
        );
        // 床の外にはみ出した分は、床の端で切る。
        let over = collider(RigidBodyShape::Box, [2.0, 0.5, 1.0], [8.0, 1.4, 1.0], none);
        collide(&floor, &over, 0.0, &mut points);
        assert_eq!(
            sorted(&points),
            [[6.0, 0.0], [6.0, 2.0], [9.0, 0.0], [9.0, 2.0]]
        );
        // Z軸に沿って寝かせたカプセル。
        let turn = VectorD::new(std::f64::consts::FRAC_PI_2, 0.0, 0.0);
        let lying = collider(
            RigidBodyShape::Capsule,
            [0.5, 3.0, 0.0],
            [3.0, 1.4, 1.0],
            turn,
        );
        collide(&floor, &lying, 0.0, &mut points);
        assert_eq!(sorted(&points), [[3.0, -0.5], [3.0, 2.5]]);
        // 平行に重ねたカプセルは、並ぶ範囲の両端で支える。
        let below = collider(
            RigidBodyShape::Capsule,
            [0.5, 3.0, 0.0],
            [3.0, 0.5, 2.0],
            turn,
        );
        collide(&below, &lying, 0.0, &mut points);
        assert_eq!(sorted(&points), [[3.0, 0.5], [3.0, 2.5]]);
    }

    #[test]
    fn 交わる辺どうしは一つの接点で支える() {
        use std::f64::consts::{FRAC_PI_4, SQRT_2};
        let turned = |y: f64, turn: VectorD| Collider {
            shape: Shape::new(RigidBodyShape::Box, Vector::new(1.0, 1.0, 1.0)),
            position: VectorD::new(3.0, y, 5.0),
            basis: Basis::new(rotation_vector(turn)),
        };
        // 下の箱はZ軸に沿う辺、上の箱はX軸に沿う辺が、向かい合う。
        let lower = turned(0.0, VectorD::new(0.0, 0.0, FRAC_PI_4));
        let upper = turned(2.0 * SQRT_2 - 0.1, VectorD::new(FRAC_PI_4, 0.0, 0.0));
        let mut points = Points::default();
        collide(&lower, &upper, 0.0, &mut points);
        let [point] = points.points[..] else {
            panic!("{points:?}");
        };
        assert!((point.normal - VectorD::new(0.0, 1.0, 0.0)).size() < 1e-9);
        assert!((point.distance + 0.1).abs() < 1e-9);
        assert!((point.position - VectorD::new(3.0, SQRT_2 - 0.05, 5.0)).size() < 1e-9);
    }

    #[test]
    fn 減らした後の接点もすべての向きを支える() {
        let boxed = |height: f64, turn: f64| Collider {
            shape: Shape::new(RigidBodyShape::Box, Vector::new(1.0, 1.0, 1.0)),
            position: VectorD::new(0.0, height, 0.0),
            basis: Basis::new(rotation_vector(VectorD::new(0.0, turn, 0.0))),
        };
        let mut points = Points::default();
        // 重なる面は正八角形で、頂点が8個ある。
        let upper = boxed(1.99, std::f64::consts::FRAC_PI_4);
        collide(&boxed(0.0, 0.0), &upper, 0.0, &mut points);
        assert_eq!(points.points.len(), MAX_POINT_NUM);
        for step in 0..16 {
            let (sin, cos) = (f64::from(step) * std::f64::consts::FRAC_PI_8).sin_cos();
            let reach = (points.points.iter())
                .map(|point| point.position.x * cos + point.position.z * sin)
                .fold(f64::NEG_INFINITY, f64::max);
            // 4個を90度ごとに選べば、どの向きにも、中心から頂点までの長さの`cos(45度)`倍まで届く。
            let corner = (4.0 - 2.0 * 2.0_f64.sqrt()).sqrt() * 2.0_f64.sqrt() / 2.0;
            assert!(corner > 0.76);
            assert!(reach >= corner - 1e-6, "{step} {reach}");
        }
    }

    #[test]
    fn 接点を減らしても最も深いものを残す() {
        // 1つだけ深い接点を、外側の点に囲まれた、最も選ばれにくい位置に置く。
        for deepest in 0..9 {
            let mut points: Vec<_> = (0..8)
                .map(|index| {
                    let (sin, cos) = (f64::from(index) * std::f64::consts::FRAC_PI_4).sin_cos();
                    ([cos, 0.0, sin], -0.1)
                })
                .collect();
            points.insert(deepest, ([0.0; 3], -0.2));
            reduce(&mut points);
            assert_eq!(points.len(), MAX_POINT_NUM);
            assert!(points.contains(&([0.0; 3], -0.2)));
        }
    }
}
