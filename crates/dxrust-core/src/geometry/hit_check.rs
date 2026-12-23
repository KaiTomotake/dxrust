use super::{
    analyse::largest_component,
    closest::{self, Surface, tolerance},
    shape::{Capsule, Cone, Cube, Segment, Sphere, Triangle, Widen, narrow},
};
use crate::math::{Real, Vector3, VectorD};

/// 判定に使う許容誤差。座標と半径がすべて有限で、半径が0以上のときだけ作れる。
struct Tolerance {
    /// 接触とみなす距離。
    contact: f64,
    /// 計算の誤差で区別できない距離の差。
    tie: f64,
}

impl Tolerance {
    fn new<T: Real>(positions: &[VectorD], radii: &[f64]) -> Option<Self> {
        let mut largest = largest_component(positions)?;
        for &radius in radii {
            if !(radius.is_finite() && radius >= 0.0) {
                return None;
            }
            largest = largest.max(radius);
        }
        Some(Self {
            contact: tolerance::<T>(largest),
            tie: tolerance::<f64>(largest),
        })
    }

    fn is_hit(&self, distance_square: f64, radius: f64) -> bool {
        distance_square.sqrt() <= radius + self.contact
    }

    /// 2つの図形の範囲を軸ごとに比べ、明らかに離れているかを返す。`radius`は半径の和。
    ///
    /// 離れた組を、三角形との距離を計算する前に除く。三角形のない組み合わせは、距離の計算が軽いので使わない。
    fn is_apart(&self, a: &[VectorD], b: &[VectorD], radius: f64) -> bool {
        let (a_min, a_max) = bounds(a);
        let (b_min, b_max) = bounds(b);
        let margin = radius + self.contact;
        (0..3).any(|i| a_min[i] - b_max[i] > margin || b_min[i] - a_max[i] > margin)
    }
}

/// 成分ごとの最小値と最大値。
fn bounds(positions: &[VectorD]) -> ([f64; 3], [f64; 3]) {
    positions.iter().copied().map(components).fold(
        ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]),
        |(minimum, maximum), position| {
            (
                std::array::from_fn(|i| minimum[i].min(position[i])),
                std::array::from_fn(|i| maximum[i].max(position[i])),
            )
        },
    )
}

/// 線分と三角形の当たり判定です。当たっていれば、線分の始点から見て最初に当たる座標を返します。
///
/// 線分が三角形と同じ平面にあるときも判定します。始点が三角形の上にあれば、始点を返します。
pub fn hit_check_line_triangle<T: Real>(
    line: Segment<T>,
    triangle: Triangle<T>,
) -> Option<Vector3<T>> {
    let (line, triangle) = (line.widen(), triangle.widen());
    let [a, b, c] = triangle.positions;
    let tolerance = Tolerance::new::<T>(&[line.start, line.end, a, b, c], &[])?;
    if tolerance.is_apart(&[line.start, line.end], &triangle.positions, 0.0) {
        return None;
    }
    let surface = Surface::new(triangle, tolerance.tie);
    let pair = closest::segment_triangle(line, &surface, tolerance.tie, tolerance.contact);
    tolerance
        .is_hit(pair.distance_square, 0.0)
        .then(|| narrow(pair.segment.position))
}

/// 2つの三角形の当たり判定です。
///
/// 辺や頂点だけが接しているときと、同じ平面で重なっているときも`true`です。
pub fn hit_check_triangle_triangle<T: Real>(
    triangle1: Triangle<T>,
    triangle2: Triangle<T>,
) -> bool {
    let (triangle1, triangle2) = (triangle1.widen(), triangle2.widen());
    let ([a1, a2, a3], [b1, b2, b3]) = (triangle1.positions, triangle2.positions);
    let Some(tolerance) = Tolerance::new::<T>(&[a1, a2, a3, b1, b2, b3], &[]) else {
        return false;
    };
    if tolerance.is_apart(&triangle1.positions, &triangle2.positions, 0.0) {
        return false;
    }
    let distance_square = closest::triangle_triangle(
        &Surface::new(triangle1, tolerance.tie),
        &Surface::new(triangle2, tolerance.tie),
        tolerance.tie,
    );
    tolerance.is_hit(distance_square, 0.0)
}

/// 2つの三角形の、XY平面での当たり判定です。Z成分は無視します。
///
/// 辺や頂点だけが接しているときも`true`です。
pub fn hit_check_triangle_triangle_2d<T: Real>(
    triangle1: Triangle<T>,
    triangle2: Triangle<T>,
) -> bool {
    let flatten = |triangle: Triangle<T>| Triangle {
        positions: triangle
            .positions
            .map(|position| Vector3::new(position.x, position.y, T::ZERO)),
    };
    hit_check_triangle_triangle(flatten(triangle1), flatten(triangle2))
}

/// 線分と直方体の当たり判定です。当たっていれば、線分の始点から見て最初に当たる座標を返します。
///
/// 直方体は内側も含みます。始点が内側にあれば、始点を返します。
///
/// ```
/// use dxrust_core::{
///     geometry::{Cube, Segment, hit_check_line_cube},
///     math::Vector,
/// };
///
/// let cube = Cube::new(Vector::new(0.0, 0.0, 0.0), Vector::new(2.0, 2.0, 2.0));
/// let line = Segment::new(Vector::new(-3.0, 1.0, 1.0), Vector::new(5.0, 1.0, 1.0));
/// assert_eq!(hit_check_line_cube(line, cube), Some(Vector::new(0.0, 1.0, 1.0)));
/// ```
pub fn hit_check_line_cube<T: Real>(line: Segment<T>, cube: Cube<T>) -> Option<Vector3<T>> {
    let line = line.widen();
    let (position1, position2) = (cube.position1.widen(), cube.position2.widen());
    let positions = [line.start, line.end, position1, position2];
    let tolerance = Tolerance::new::<T>(&positions, &[])?;

    let start = components(line.start);
    let direction = components(line.end - line.start);
    let (position1, position2) = (components(position1), components(position2));
    let minimum: [f64; 3] = std::array::from_fn(|i| position1[i].min(position2[i]));
    let maximum: [f64; 3] = std::array::from_fn(|i| position1[i].max(position2[i]));

    // 接しているかどうかだけを、許容誤差の分だけ広げた直方体で判定する。
    let t = enter_cube(start, direction, minimum, maximum, 0.0)
        .or_else(|| enter_cube(start, direction, minimum, maximum, tolerance.contact))?;
    if t == 0.0 {
        return Some(narrow(line.start));
    }
    let hit: [f64; 3] =
        std::array::from_fn(|i| (start[i] + direction[i] * t).clamp(minimum[i], maximum[i]));
    Some(narrow(VectorD::new(hit[0], hit[1], hit[2])))
}

fn components(vector: VectorD) -> [f64; 3] {
    [vector.x, vector.y, vector.z]
}

/// `margin`だけ広げた直方体に、線分が最初に入る位置を0から1の値で返す。
fn enter_cube(
    start: [f64; 3],
    direction: [f64; 3],
    minimum: [f64; 3],
    maximum: [f64; 3],
    margin: f64,
) -> Option<f64> {
    let (mut enter, mut exit) = (0.0_f64, 1.0_f64);
    for i in 0..3 {
        let to_minimum = minimum[i] - margin - start[i];
        let to_maximum = maximum[i] + margin - start[i];
        if direction[i] == 0.0 {
            if to_minimum > 0.0 || to_maximum < 0.0 {
                return None;
            }
            continue;
        }
        let (a, b) = (to_minimum / direction[i], to_maximum / direction[i]);
        enter = enter.max(a.min(b));
        exit = exit.min(a.max(b));
    }
    (enter <= exit).then_some(enter)
}

/// 点と円錐の当たり判定です。
pub fn hit_check_point_cone<T: Real>(point: Vector3<T>, cone: Cone<T>) -> bool {
    let (point, top, bottom) = (point.widen(), cone.top.widen(), cone.bottom.widen());
    let radius = cone.radius.to_f64();
    let Some(tolerance) = Tolerance::new::<T>(&[point, top, bottom], &[radius]) else {
        return false;
    };
    let height = (top - bottom).size();
    let Some(axis) = (top - bottom).normalize() else {
        return false;
    };
    // 中心軸を通る断面で考える。断面の半分は、軸上の2点と底面の縁を結ぶ直角三角形になる。
    let from_bottom = point - bottom;
    let point = VectorD::new(from_bottom.dot(axis), from_bottom.cross(axis).size(), 0.0);
    let section = Triangle::new(
        VectorD::new(0.0, 0.0, 0.0),
        VectorD::new(0.0, radius, 0.0),
        VectorD::new(height, 0.0, 0.0),
    );
    let nearest = closest::triangle_point(&Surface::new(section, tolerance.tie), point);
    tolerance.is_hit(nearest.distance_square, 0.0)
}

/// 線分と球の当たり判定です。線分が球の内側に収まるときも`true`です。
pub fn hit_check_line_sphere<T: Real>(line: Segment<T>, sphere: Sphere<T>) -> bool {
    let (line, center) = (line.widen(), sphere.center.widen());
    let radius = sphere.radius.to_f64();
    let Some(tolerance) = Tolerance::new::<T>(&[line.start, line.end, center], &[radius]) else {
        return false;
    };
    let nearest = closest::segment_point(line, center);
    tolerance.is_hit(nearest.distance_square, radius)
}

/// 2つの球の当たり判定です。一方が他方の内側にあるときも`true`です。
pub fn hit_check_sphere_sphere<T: Real>(sphere1: Sphere<T>, sphere2: Sphere<T>) -> bool {
    let (center1, center2) = (sphere1.center.widen(), sphere2.center.widen());
    let (radius1, radius2) = (sphere1.radius.to_f64(), sphere2.radius.to_f64());
    let Some(tolerance) = Tolerance::new::<T>(&[center1, center2], &[radius1, radius2]) else {
        return false;
    };
    tolerance.is_hit((center1 - center2).square_size(), radius1 + radius2)
}

/// 球とカプセルの当たり判定です。一方が他方の内側にあるときも`true`です。
pub fn hit_check_sphere_capsule<T: Real>(sphere: Sphere<T>, capsule: Capsule<T>) -> bool {
    let (center, segment) = (sphere.center.widen(), capsule.segment.widen());
    let (radius1, radius2) = (sphere.radius.to_f64(), capsule.radius.to_f64());
    let positions = [center, segment.start, segment.end];
    let Some(tolerance) = Tolerance::new::<T>(&positions, &[radius1, radius2]) else {
        return false;
    };
    let nearest = closest::segment_point(segment, center);
    tolerance.is_hit(nearest.distance_square, radius1 + radius2)
}

/// 球と三角形の当たり判定です。
pub fn hit_check_sphere_triangle<T: Real>(sphere: Sphere<T>, triangle: Triangle<T>) -> bool {
    let (center, triangle) = (sphere.center.widen(), triangle.widen());
    let radius = sphere.radius.to_f64();
    let [a, b, c] = triangle.positions;
    let Some(tolerance) = Tolerance::new::<T>(&[center, a, b, c], &[radius]) else {
        return false;
    };
    if tolerance.is_apart(&[center], &triangle.positions, radius) {
        return false;
    }
    let nearest = closest::triangle_point(&Surface::new(triangle, tolerance.tie), center);
    tolerance.is_hit(nearest.distance_square, radius)
}

/// 2つのカプセルの当たり判定です。一方が他方の内側にあるときも`true`です。
pub fn hit_check_capsule_capsule<T: Real>(capsule1: Capsule<T>, capsule2: Capsule<T>) -> bool {
    let (a, b) = (capsule1.segment.widen(), capsule2.segment.widen());
    let (radius1, radius2) = (capsule1.radius.to_f64(), capsule2.radius.to_f64());
    let positions = [a.start, a.end, b.start, b.end];
    let Some(tolerance) = Tolerance::new::<T>(&positions, &[radius1, radius2]) else {
        return false;
    };
    let pair = closest::segment_segment(a, b, tolerance.tie, 0.0);
    tolerance.is_hit(pair.distance_square, radius1 + radius2)
}

/// カプセルと三角形の当たり判定です。
pub fn hit_check_capsule_triangle<T: Real>(capsule: Capsule<T>, triangle: Triangle<T>) -> bool {
    let (segment, triangle) = (capsule.segment.widen(), triangle.widen());
    let radius = capsule.radius.to_f64();
    let [a, b, c] = triangle.positions;
    let positions = [segment.start, segment.end, a, b, c];
    let Some(tolerance) = Tolerance::new::<T>(&positions, &[radius]) else {
        return false;
    };
    if tolerance.is_apart(&[segment.start, segment.end], &triangle.positions, radius) {
        return false;
    }
    let surface = Surface::new(triangle, tolerance.tie);
    let pair = closest::segment_triangle(segment, &surface, tolerance.tie, 0.0);
    tolerance.is_hit(pair.distance_square, radius)
}
