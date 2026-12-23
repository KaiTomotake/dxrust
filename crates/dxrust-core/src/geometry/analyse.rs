use super::{
    closest::{self, OnSegment, OnTriangle, Surface},
    shape::{Plane, Segment, Triangle, Widen, narrow},
};
use crate::math::{Real, Vector3, VectorD};

/// 線分の上の点です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentPosition<T = f32> {
    /// 線分の上の位置。始点が0、終点が1です。
    pub t: T,
    /// 座標。
    pub position: Vector3<T>,
}

/// 三角形の上の点です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrianglePosition<T = f32> {
    /// 各頂点の重み。0から1の値で、合計は1です。
    ///
    /// 頂点の座標に重みを掛けて足すと、[`position`](Self::position)になります。
    pub weights: [T; 3],
    /// 座標。
    pub position: Vector3<T>,
}

/// [`segment_segment_analyse`]の結果です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentSegmentResult<T = f32> {
    /// 最短距離の2乗。
    pub distance_square: T,
    /// 線分Aの上の、線分Bに最も近い点。
    pub segment_a: SegmentPosition<T>,
    /// 線分Bの上の、線分Aに最も近い点。
    pub segment_b: SegmentPosition<T>,
}

/// [`segment_point_analyse`]の結果です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentPointResult<T = f32> {
    /// 最短距離の2乗。
    pub distance_square: T,
    /// 線分の上の、点に最も近い点。
    pub segment: SegmentPosition<T>,
}

/// [`segment_triangle_analyse`]の結果です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentTriangleResult<T = f32> {
    /// 最短距離の2乗。線分が三角形を貫いているときは0です。
    pub distance_square: T,
    /// 線分の上の、三角形に最も近い点。
    pub segment: SegmentPosition<T>,
    /// 三角形の上の、線分に最も近い点。
    pub triangle: TrianglePosition<T>,
}

/// [`triangle_point_analyse`]の結果です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrianglePointResult<T = f32> {
    /// 最短距離の2乗。
    pub distance_square: T,
    /// 三角形の上の、点に最も近い点。
    pub triangle: TrianglePosition<T>,
}

/// [`plane_point_analyse`]の結果です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanePointResult<T = f32> {
    /// 最短距離の2乗。
    pub distance_square: T,
    /// 点が、平面の法線が向く側にあるか。平面の上にあるときも`true`です。
    pub is_normal_side: bool,
    /// 平面の上の、点に最も近い点。
    pub position: Vector3<T>,
}

impl<T: Real> SegmentPosition<T> {
    fn from_f64(on: OnSegment) -> Self {
        Self {
            t: T::from_f64(on.t),
            position: narrow(on.position),
        }
    }
}

impl<T: Real> TrianglePosition<T> {
    fn from_f64(on: OnTriangle) -> Self {
        Self {
            weights: on.weights.map(T::from_f64),
            position: narrow(on.position),
        }
    }
}

const NAN_VECTOR: VectorD = VectorD::new(f64::NAN, f64::NAN, f64::NAN);
const NAN_ON_SEGMENT: OnSegment = OnSegment {
    t: f64::NAN,
    position: NAN_VECTOR,
};
const NAN_ON_TRIANGLE: OnTriangle = OnTriangle {
    weights: [f64::NAN; 3],
    position: NAN_VECTOR,
};

/// 座標の絶対値の最大値。有限でない座標があれば`None`を返す。
pub(super) fn largest_component(positions: &[VectorD]) -> Option<f64> {
    positions
        .iter()
        .flat_map(|v| [v.x, v.y, v.z])
        .try_fold(0.0, |largest: f64, value| {
            value.is_finite().then(|| largest.max(value.abs()))
        })
}

/// 計算の誤差で区別できない距離の差。有限でない座標があれば`None`を返す。
fn tie(positions: &[VectorD]) -> Option<f64> {
    largest_component(positions).map(closest::tolerance::<f64>)
}

fn segment_segment(a: Segment<f64>, b: Segment<f64>) -> closest::Pair<OnSegment> {
    match tie(&[a.start, a.end, b.start, b.end]) {
        Some(tie) => closest::segment_segment(a, b, tie, 0.0),
        None => closest::Pair {
            distance_square: f64::NAN,
            segment: NAN_ON_SEGMENT,
            other: NAN_ON_SEGMENT,
        },
    }
}

fn segment_point(segment: Segment<f64>, point: VectorD) -> closest::Nearest<OnSegment> {
    if tie(&[segment.start, segment.end, point]).is_none() {
        return closest::Nearest {
            distance_square: f64::NAN,
            on: NAN_ON_SEGMENT,
        };
    }
    closest::segment_point(segment, point)
}

fn segment_triangle(segment: Segment<f64>, triangle: Triangle<f64>) -> closest::Pair<OnTriangle> {
    let [a, b, c] = triangle.positions;
    match tie(&[segment.start, segment.end, a, b, c]) {
        Some(tie) => closest::segment_triangle(segment, &Surface::new(triangle, tie), tie, 0.0),
        None => closest::Pair {
            distance_square: f64::NAN,
            segment: NAN_ON_SEGMENT,
            other: NAN_ON_TRIANGLE,
        },
    }
}

fn triangle_point(triangle: Triangle<f64>, point: VectorD) -> closest::Nearest<OnTriangle> {
    let [a, b, c] = triangle.positions;
    match tie(&[a, b, c, point]) {
        Some(tie) => closest::triangle_point(&Surface::new(triangle, tie), point),
        None => closest::Nearest {
            distance_square: f64::NAN,
            on: NAN_ON_TRIANGLE,
        },
    }
}

fn triangle_triangle(a: Triangle<f64>, b: Triangle<f64>) -> f64 {
    let ([a1, a2, a3], [b1, b2, b3]) = (a.positions, b.positions);
    match tie(&[a1, a2, a3, b1, b2, b3]) {
        Some(tie) => closest::triangle_triangle(&Surface::new(a, tie), &Surface::new(b, tie), tie),
        None => f64::NAN,
    }
}

/// 平面から点までの、法線に沿った符号付きの距離と、その向きのベクトル。
fn plane_offset<T: Real>(plane: Plane<T>, point: Vector3<T>) -> (f64, VectorD) {
    let position = plane.position().widen();
    let point = point.widen();
    if tie(&[position, point]).is_none() {
        return (f64::NAN, NAN_VECTOR);
    }
    let mut normal = plane.normal().widen();
    // 正規化の丸め誤差で平面の上の点がずれないように、2乗を計算できる長さなら、そのまま使う。
    if !(1e-120..=1e120).contains(&normal.square_size()) {
        // `Plane::new`が、正規化できることを確かめている。
        normal = normal.normalize().unwrap_or(NAN_VECTOR);
    }
    let square = normal.square_size();
    let along = normal.dot(point - position);
    (along / square.sqrt(), normal * (along / square))
}

/// 2つの線分の、最も近い点を求めます。
///
/// 最も近い点の組が複数あるときは、線分Aの始点に近いものを返します。
///
/// ```
/// use dxrust_core::{
///     geometry::{Segment, segment_segment_analyse},
///     math::Vector,
/// };
///
/// let a = Segment::new(Vector::new(0.0, 0.0, 0.0), Vector::new(4.0, 0.0, 0.0));
/// let b = Segment::new(Vector::new(1.0, 2.0, -1.0), Vector::new(1.0, 2.0, 1.0));
/// let result = segment_segment_analyse(a, b);
/// assert_eq!(result.distance_square, 4.0);
/// assert_eq!(result.segment_a.t, 0.25);
/// assert_eq!(result.segment_b.position, Vector::new(1.0, 2.0, 0.0));
/// ```
pub fn segment_segment_analyse<T: Real>(
    segment_a: Segment<T>,
    segment_b: Segment<T>,
) -> SegmentSegmentResult<T> {
    let pair = segment_segment(segment_a.widen(), segment_b.widen());
    SegmentSegmentResult {
        distance_square: T::from_f64(pair.distance_square),
        segment_a: SegmentPosition::from_f64(pair.segment),
        segment_b: SegmentPosition::from_f64(pair.other),
    }
}

/// 線分の上の、点に最も近い点を求めます。
pub fn segment_point_analyse<T: Real>(
    segment: Segment<T>,
    point: Vector3<T>,
) -> SegmentPointResult<T> {
    let nearest = segment_point(segment.widen(), point.widen());
    SegmentPointResult {
        distance_square: T::from_f64(nearest.distance_square),
        segment: SegmentPosition::from_f64(nearest.on),
    }
}

/// 線分と三角形の、最も近い点を求めます。
///
/// 最も近い点の組が複数あるときは、線分の始点に近いものを返します。
pub fn segment_triangle_analyse<T: Real>(
    segment: Segment<T>,
    triangle: Triangle<T>,
) -> SegmentTriangleResult<T> {
    let pair = segment_triangle(segment.widen(), triangle.widen());
    SegmentTriangleResult {
        distance_square: T::from_f64(pair.distance_square),
        segment: SegmentPosition::from_f64(pair.segment),
        triangle: TrianglePosition::from_f64(pair.other),
    }
}

/// 三角形の上の、点に最も近い点を求めます。
pub fn triangle_point_analyse<T: Real>(
    triangle: Triangle<T>,
    point: Vector3<T>,
) -> TrianglePointResult<T> {
    let nearest = triangle_point(triangle.widen(), point.widen());
    TrianglePointResult {
        distance_square: T::from_f64(nearest.distance_square),
        triangle: TrianglePosition::from_f64(nearest.on),
    }
}

/// 平面の上の、点に最も近い点を求めます。
pub fn plane_point_analyse<T: Real>(plane: Plane<T>, point: Vector3<T>) -> PlanePointResult<T> {
    let (height, offset) = plane_offset(plane, point);
    PlanePointResult {
        distance_square: T::from_f64(offset.square_size()),
        is_normal_side: height >= 0.0,
        position: narrow(point.widen() - offset),
    }
}

/// 点の位置を、三角形の3つの頂点の重みで表します。
///
/// 三角形の平面の外にある点は、平面に投影した位置の重みになります。投影した位置が三角形の外側にあるときは、
/// 負の重みを含みます。合計は、丸め誤差を除いて1です。
///
/// 三角形がつぶれていて、丸め誤差で線分や点と区別できないときと、
/// 座標に無限大かNaNがあるときは`None`です。
///
/// ```
/// use dxrust_core::{
///     geometry::{Triangle, triangle_barycenter},
///     math::Vector,
/// };
///
/// let triangle = Triangle::new(
///     Vector::new(0.0, 0.0, 0.0),
///     Vector::new(4.0, 0.0, 0.0),
///     Vector::new(0.0, 4.0, 0.0),
/// );
/// let weights = triangle_barycenter(triangle, Vector::new(1.0, 2.0, 0.0));
/// assert_eq!(weights, Some([0.25, 0.25, 0.5]));
/// ```
pub fn triangle_barycenter<T: Real>(triangle: Triangle<T>, position: Vector3<T>) -> Option<[T; 3]> {
    let (triangle, position) = (triangle.widen(), position.widen());
    let flat = closest::tolerance::<T>(largest_component(&triangle.positions)?);
    if !position.is_finite() {
        return None;
    }
    let weights = Surface::new(triangle, flat).barycenter(position)?;
    Some(weights.map(T::from_f64))
}

/// 2つの線分の最短距離を返します。
pub fn segment_segment_min_length<T: Real>(segment_a: Segment<T>, segment_b: Segment<T>) -> T {
    let pair = segment_segment(segment_a.widen(), segment_b.widen());
    T::from_f64(pair.distance_square.sqrt())
}

/// 2つの線分の最短距離の2乗を返します。
pub fn segment_segment_min_length_square<T: Real>(
    segment_a: Segment<T>,
    segment_b: Segment<T>,
) -> T {
    segment_segment_analyse(segment_a, segment_b).distance_square
}

/// 線分と三角形の最短距離を返します。線分が三角形を貫いているときは0です。
pub fn segment_triangle_min_length<T: Real>(segment: Segment<T>, triangle: Triangle<T>) -> T {
    let pair = segment_triangle(segment.widen(), triangle.widen());
    T::from_f64(pair.distance_square.sqrt())
}

/// 線分と三角形の最短距離の2乗を返します。線分が三角形を貫いているときは0です。
pub fn segment_triangle_min_length_square<T: Real>(
    segment: Segment<T>,
    triangle: Triangle<T>,
) -> T {
    segment_triangle_analyse(segment, triangle).distance_square
}

/// 線分と点の最短距離を返します。
pub fn segment_point_min_length<T: Real>(segment: Segment<T>, point: Vector3<T>) -> T {
    let nearest = segment_point(segment.widen(), point.widen());
    T::from_f64(nearest.distance_square.sqrt())
}

/// 線分と点の最短距離の2乗を返します。
pub fn segment_point_min_length_square<T: Real>(segment: Segment<T>, point: Vector3<T>) -> T {
    segment_point_analyse(segment, point).distance_square
}

/// 三角形と点の最短距離を返します。
pub fn triangle_point_min_length<T: Real>(triangle: Triangle<T>, point: Vector3<T>) -> T {
    let nearest = triangle_point(triangle.widen(), point.widen());
    T::from_f64(nearest.distance_square.sqrt())
}

/// 三角形と点の最短距離の2乗を返します。
pub fn triangle_point_min_length_square<T: Real>(triangle: Triangle<T>, point: Vector3<T>) -> T {
    triangle_point_analyse(triangle, point).distance_square
}

/// 2つの三角形の最短距離を返します。交わっているときは0です。
pub fn triangle_triangle_min_length<T: Real>(triangle1: Triangle<T>, triangle2: Triangle<T>) -> T {
    T::from_f64(triangle_triangle(triangle1.widen(), triangle2.widen()).sqrt())
}

/// 2つの三角形の最短距離の2乗を返します。交わっているときは0です。
pub fn triangle_triangle_min_length_square<T: Real>(
    triangle1: Triangle<T>,
    triangle2: Triangle<T>,
) -> T {
    T::from_f64(triangle_triangle(triangle1.widen(), triangle2.widen()))
}

/// 平面の上の、点に最も近い座標を返します。
pub fn plane_point_min_length_position<T: Real>(plane: Plane<T>, point: Vector3<T>) -> Vector3<T> {
    plane_point_analyse(plane, point).position
}

/// 平面と点の最短距離を返します。
pub fn plane_point_min_length<T: Real>(plane: Plane<T>, point: Vector3<T>) -> T {
    T::from_f64(plane_offset(plane, point).0.abs())
}
