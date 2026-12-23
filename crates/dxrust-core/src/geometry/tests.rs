//! 期待値は、手計算、DxLibの`f64`版の関数を単体でコンパイルして得た値、
//! 整数で厳密に判定した結果のいずれかである。最も近い点は、凸図形の最適性の条件でも確かめる。

use super::*;
use crate::math::{
    Real,
    Vector3,
    VectorD,
    test_util::{assert_near, assert_vector, real, test_both, vector},
};

type Point = [f64; 3];

fn point<T: Real>(p: Point) -> Vector3<T> {
    vector(p[0], p[1], p[2])
}

fn segment<T: Real>(p: [Point; 2]) -> Segment<T> {
    Segment::new(point(p[0]), point(p[1]))
}

fn triangle<T: Real>(p: [Point; 3]) -> Triangle<T> {
    Triangle::new(point(p[0]), point(p[1]), point(p[2]))
}

fn sphere<T: Real>(center: Point, radius: f64) -> Sphere<T> {
    Sphere::new(point(center), real(radius))
}

fn capsule<T: Real>(p: [Point; 2], radius: f64) -> Capsule<T> {
    Capsule::new(point(p[0]), point(p[1]), real(radius))
}

fn cube<T: Real>(p: [Point; 2]) -> Cube<T> {
    Cube::new(point(p[0]), point(p[1]))
}

fn cone<T: Real>(top: Point, bottom: Point, radius: f64) -> Cone<T> {
    Cone::new(point(top), point(bottom), real(radius))
}

/// 成分を`shift`だけずらし、座標軸を入れ替える。
fn turn(p: Point, shift: usize) -> Point {
    std::array::from_fn(|i| p[(i + shift) % 3])
}

fn to_f64<T: Real>(v: Vector3<T>) -> VectorD {
    VectorD::new(v.x.to_f64(), v.y.to_f64(), v.z.to_f64())
}

/// -3から3の整数の座標を作る擬似乱数。退化した形、平行、接触が頻繁に現れる。
struct Grid(u64);

impl Grid {
    fn next(&mut self, count: u64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 32) % count) as f64
    }

    fn points<const N: usize>(&mut self) -> [Point; N] {
        std::array::from_fn(|_| std::array::from_fn(|_| self.next(7) - 3.0))
    }
}

const SEED: u64 = 88_172_645_463_325_252;

// 図形の上で最も近い点の検査

fn assert_on_segment<T: Real>(on: SegmentPosition<T>, vertices: [Point; 2]) {
    let t = on.t.to_f64();
    assert!((0.0..=1.0).contains(&t), "{on:?}");
    let expected = std::array::from_fn(|i| vertices[0][i] * (1.0 - t) + vertices[1][i] * t);
    assert_vector(on.position, expected);
}

fn assert_on_triangle<T: Real>(on: TrianglePosition<T>, vertices: [Point; 3]) {
    let weights = on.weights.map(T::to_f64);
    assert!(weights.iter().all(|w| (0.0..=1.0).contains(w)), "{on:?}");
    assert_near(real::<T>(weights.iter().sum()), 1.0);
    let expected = std::array::from_fn(|i| (0..3).map(|k| vertices[k][i] * weights[k]).sum());
    // 細長い三角形では、重みの誤差が座標に表れる。
    let difference = (to_f64(on.position) - point(expected)).size();
    assert!(
        difference <= 64.0 * T::EPSILON.to_f64(),
        "{on:?} {expected:?}"
    );
}

/// 2つの凸図形の点`a`と`b`が、最も近い組であることを確かめる。
///
/// `a`を通り`a`から`b`の向きに垂直な平面より`b`の側に、`a`の図形の頂点がなく、逆も同様なら、最短である。
#[track_caller]
fn assert_closest<T: Real>(
    distance_square: T,
    (a, a_vertices): (Vector3<T>, &[Point]),
    (b, b_vertices): (Vector3<T>, &[Point]),
) {
    // 座標は3以下なので、内積の大きさは100程度になる。
    let slack = 100.0 * T::EPSILON.to_f64();
    let (a, b) = (to_f64(a), to_f64(b));
    let direction = b - a;
    let square = distance_square.to_f64();
    assert!(
        (direction.square_size() - square).abs() <= slack,
        "{a:?} {b:?} {square}"
    );
    for &vertex in a_vertices {
        let beyond = (point(vertex) - a).dot(direction);
        assert!(beyond <= slack, "{vertex:?} {a:?} {b:?} {beyond}");
    }
    for &vertex in b_vertices {
        let beyond = (point(vertex) - b).dot(-direction);
        assert!(beyond <= slack, "{vertex:?} {a:?} {b:?} {beyond}");
    }
}

test_both! {
    fn 線分と点の最も近い点は最適<T>() {
        let mut grid = Grid(SEED);
        for _ in 0..3000 {
            let [a, b, p] = grid.points();
            let result = segment_point_analyse::<T>(segment([a, b]), point(p));
            assert_on_segment(result.segment, [a, b]);
            assert_closest(
                result.distance_square,
                (result.segment.position, &[a, b]),
                (point(p), &[p]),
            );
        }
    }

    fn 線分と線分の最も近い点は最適<T>() {
        let mut grid = Grid(SEED);
        for _ in 0..3000 {
            let [a, b, c, d] = grid.points();
            let result = segment_segment_analyse::<T>(segment([a, b]), segment([c, d]));
            assert_on_segment(result.segment_a, [a, b]);
            assert_on_segment(result.segment_b, [c, d]);
            assert_closest(
                result.distance_square,
                (result.segment_a.position, &[a, b]),
                (result.segment_b.position, &[c, d]),
            );
        }
    }

    fn 三角形と点の最も近い点は最適<T>() {
        let mut grid = Grid(SEED);
        for _ in 0..3000 {
            let [a, b, c, p] = grid.points();
            let result = triangle_point_analyse::<T>(triangle([a, b, c]), point(p));
            assert_on_triangle(result.triangle, [a, b, c]);
            assert_closest(
                result.distance_square,
                (result.triangle.position, &[a, b, c]),
                (point(p), &[p]),
            );
        }
    }

    fn 線分と三角形の最も近い点は最適<T>() {
        let mut grid = Grid(SEED);
        for _ in 0..3000 {
            let [a, b, c, d, e] = grid.points();
            let result = segment_triangle_analyse::<T>(segment([a, b]), triangle([c, d, e]));
            assert_on_segment(result.segment, [a, b]);
            assert_on_triangle(result.triangle, [c, d, e]);
            assert_closest(
                result.distance_square,
                (result.segment.position, &[a, b]),
                (result.triangle.position, &[c, d, e]),
            );
        }
    }
}

// 解析の関数の値

test_both! {
    fn 線分と線分の解析<T>() {
        let a = [[1.0, 2.0, -3.0], [4.0, -1.0, 2.0]];
        for (b, expected) in [
            // 途中どうしが最も近い。
            (
                [[0.0, 3.0, 5.0], [6.0, 2.0, -4.0]],
                [4.674299688750555, 0.470431302801245, 0.5738105824811027],
            ),
            // 端どうしが最も近い。
            ([[7.0, 0.0, 5.0], [9.0, 6.0, 1.0]], [19.0, 1.0, 0.0]),
        ] {
            let result = segment_segment_analyse::<T>(segment(a), segment(b));
            assert_near(result.distance_square, expected[0]);
            assert_near(result.segment_a.t, expected[1]);
            assert_near(result.segment_b.t, expected[2]);
            assert_near(
                segment_segment_min_length::<T>(segment(a), segment(b)),
                expected[0].sqrt(),
            );
            assert_eq!(
                segment_segment_min_length_square::<T>(segment(a), segment(b)),
                result.distance_square
            );
        }
    }

    fn 線分と点の解析<T>() {
        let line = segment::<T>([[1.0, 2.0, -3.0], [4.0, -1.0, 2.0]]);
        let p = point([3.0, 5.0, 1.0]);
        let result = segment_point_analyse(line, p);
        assert_near(result.distance_square, 22.279069767441865);
        assert_near(result.segment.t, 0.3953488372093023);
        assert_near(segment_point_min_length(line, p), 4.720070949407632);
        assert_eq!(segment_point_min_length_square(line, p), result.distance_square);

        // 両端の外側では、端の座標をそのまま返す。
        let start = segment_point_analyse(line, point([0.0, 3.0, -5.0]));
        assert_eq!((start.segment.t, start.segment.position), (real(0.0), line.start));
        let end = segment_point_analyse(line, point([5.0, -2.0, 4.0]));
        assert_eq!((end.segment.t, end.segment.position), (real(1.0), line.end));
    }

    fn 線分と三角形の解析<T>() {
        let tri = triangle::<T>([[1.0, 2.0, -3.0], [4.0, -1.0, 2.0], [0.0, 3.0, 5.0]]);
        for (line, square, t, weights) in [
            // 線分の途中と辺が最も近い。
            (
                [[5.0, 4.0, 3.0], [7.0, 1.0, -2.0]],
                15.061277705345502,
                0.5501955671447197,
                [0.29074315514993476, 0.7092568448500652, 0.0],
            ),
            // 貫いている。
            (
                [[5.0, 4.0, 3.0], [-7.0, -3.0, 1.0]],
                0.0,
                0.31578947368421056,
                [0.23774954627949185, 0.2431941923774954, 0.519056261343013],
            ),
            // 終点と辺が最も近い。
            (
                [[3.0, 4.0, 3.0], [3.0, 1.0, 4.0]],
                1.0975609756097553,
                1.0,
                [0.0, 0.5609756097560976, 0.43902439024390244],
            ),
        ] {
            let line = segment::<T>(line);
            let result = segment_triangle_analyse(line, tri);
            assert_near(result.distance_square, square);
            assert_near(result.segment.t, t);
            for (actual, expected) in result.triangle.weights.into_iter().zip(weights) {
                assert_near(actual, expected);
            }
            assert_near(segment_triangle_min_length(line, tri), square.sqrt());
            assert_eq!(segment_triangle_min_length_square(line, tri), result.distance_square);
        }
    }

    fn 貫いている線分との距離は厳密に0<T>() {
        let tri = triangle::<T>([[1.0, 2.0, -3.0], [4.0, -1.0, 2.0], [0.0, 3.0, 5.0]]);
        let line = segment([[5.0, 4.0, 3.0], [-7.0, -3.0, 1.0]]);
        let result = segment_triangle_analyse(line, tri);
        assert_eq!(result.distance_square, real(0.0));
        assert_eq!(result.segment.position, result.triangle.position);
        assert_eq!(segment_triangle_min_length(line, tri), real(0.0));
    }

    fn 三角形と点の解析<T>() {
        let tri = triangle::<T>([[1.0, 2.0, -3.0], [4.0, -1.0, 2.0], [0.0, 3.0, 5.0]]);
        let above = point([2.0, 2.0, 1.0]);
        let result = triangle_point_analyse(tri, above);
        assert_near(result.distance_square, 0.5);
        let weights = [0.39655172413793105, 0.27586206896551724, 0.3275862068965517];
        for (actual, expected) in result.triangle.weights.into_iter().zip(weights) {
            assert_near(actual, expected);
        }
        assert_near(triangle_point_min_length(tri, above), 0.5_f64.sqrt());
        assert_eq!(triangle_point_min_length_square(tri, above), result.distance_square);

        // 頂点の外側では、頂点の座標をそのまま返す。
        let vertex = triangle_point_analyse(tri, point([6.0, -3.0, 7.0]));
        assert_eq!(vertex.distance_square, real(33.0));
        assert_eq!(vertex.triangle.weights, [0.0, 1.0, 0.0].map(real));
        assert_eq!(vertex.triangle.position, tri.positions[1]);
    }

    fn 平面と点の解析<T>() {
        let plane = Plane::<T>::new(point([1.0, 2.0, -3.0]), point([4.0, -1.0, 2.0])).unwrap();
        for (p, square, side, position) in [
            (
                [0.0, 3.0, 5.0],
                5.761904761904762,
                true,
                [-2.0952380952380953, 3.5238095238095237, 3.9523809523809526],
            ),
            (
                [-6.0, 3.0, -5.0],
                51.857142857142854,
                false,
                [0.2857142857142856, 1.4285714285714286, -1.8571428571428572],
            ),
        ] {
            let result = plane_point_analyse(plane, point(p));
            assert_near(result.distance_square, square);
            assert_eq!(result.is_normal_side, side);
            assert_vector(result.position, position);
            assert_near(plane_point_min_length(plane, point(p)), square.sqrt());
            assert_eq!(plane_point_min_length_position(plane, point(p)), result.position);
        }
    }

    fn 平面の上の点は法線の側とする<T>() {
        // 正規化した法線では、内積が0にならない組み合わせ。
        for (position, normal, p) in [
            ([0.0, -1.0, 0.0], [2.0, -2.0, -2.0], [2.0, 2.0, -1.0]),
            ([-3.0, -3.0, 1.0], [2.0, -1.0, -3.0], [2.0, 1.0, 3.0]),
        ] {
            let plane = Plane::<T>::new(point(position), point(normal)).unwrap();
            let result = plane_point_analyse(plane, point(p));
            assert!(result.is_normal_side);
            assert_eq!(result.distance_square, real(0.0));
            assert_eq!(result.position, point(p));
        }
    }

    fn 三角形の重み<T>() {
        let tri = triangle::<T>([[1.0, 2.0, -3.0], [4.0, -1.0, 2.0], [0.0, 3.0, 5.0]]);
        for (p, expected) in [
            ([2.0, 2.0, 1.0], [0.39655172413793105, 0.27586206896551724, 0.3275862068965517]),
            ([6.0, -3.0, 7.0], [-0.896551724137931, 1.7241379310344827, 0.1724137931034483]),
            ([1.0, 2.0, -3.0], [1.0, 0.0, 0.0]),
        ] {
            let weights = triangle_barycenter(tri, point(p)).unwrap();
            for (actual, expected) in weights.into_iter().zip(expected) {
                assert_near(actual, expected);
            }
        }
    }

    fn つぶれた三角形の重みはnone<T>() {
        let a = [0.1, 0.2, 0.3];
        for tri in [
            [a, a, a],
            [a, a, [1.0, 2.0, 5.0]],
            [a, [1.0, 2.0, 5.0], a],
            [[1.0, 2.0, 5.0], a, a],
            // 丸めた座標では、一直線から少しずれる。
            [a, [0.3, 0.6, 0.9], [0.7, 1.4, 2.1]],
        ] {
            assert_eq!(triangle_barycenter::<T>(triangle(tri), point(a)), None, "{tri:?}");
        }
        // 細くても、丸め誤差より十分に高さがあれば求まる。
        let thin = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 16.0 * T::EPSILON.to_f64(), 0.0]];
        let weights = triangle_barycenter::<T>(triangle(thin), point([0.25, 0.0, 0.0]));
        assert_eq!(weights, Some([0.75, 0.25, 0.0].map(real)));
    }

    fn つぶれているかは最も長い辺からの高さで決まる<T>() {
        // 座標の最大値が1なので、高さがEPSILONの4倍以下なら、つぶれているとみなす。
        let weights = |height: f64| {
            let thin = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, height * T::EPSILON.to_f64(), 0.0]];
            triangle_barycenter::<T>(triangle(thin), point([0.25, 0.0, 0.0]))
        };
        for height in [0.5, 2.0, 3.5] {
            assert_eq!(weights(height), None, "{height}");
        }
        assert_eq!(weights(5.0), Some([0.75, 0.25, 0.0].map(real)));
        // 点が遠くても、三角形はつぶれているとみなさない。
        let tri = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let far = triangle_barycenter::<T>(triangle(tri), point([0.25, 0.25, 1e8]));
        assert_eq!(far, Some([0.5, 0.25, 0.25].map(real)));
    }

    fn 原点から離れた小さな三角形の重み<T>() {
        // つぶれているかどうかは、原点からの距離ではなく、三角形の辺の長さと高さで決まる。
        let height = 8192.0 * T::EPSILON.to_f64();
        let corners = [
            [1024.0, 1024.0, 1024.0],
            [1025.0, 1024.0, 1024.0],
            [1024.0, 1024.0 + height, 1024.0],
        ];
        for order in [[0, 1, 2], [1, 2, 0], [2, 0, 1]] {
            let weights = triangle_barycenter::<T>(
                triangle(order.map(|i| corners[i])),
                point([1024.25, 1024.0, 1024.0]),
            );
            let expected = order.map(|i| real([0.75, 0.25, 0.0][i]));
            assert_eq!(weights, Some(expected), "{order:?}");
        }
    }

    fn 三角形と三角形の最短距離<T>() {
        let tri = triangle::<T>([[1.0, 2.0, -3.0], [4.0, -1.0, 2.0], [0.0, 3.0, 5.0]]);
        let apart = triangle([[7.0, 1.0, -2.0], [5.0, 5.0, 3.0], [8.0, -2.0, 1.0]]);
        assert_near(triangle_triangle_min_length(tri, apart), 3.2995600879804496);
        assert_near(triangle_triangle_min_length_square(tri, apart), 10.887096774193548);
        assert_eq!(
            triangle_triangle_min_length(tri, apart),
            triangle_triangle_min_length(apart, tri)
        );
        let crossing = triangle([[3.0, 4.0, -2.0], [2.0, -5.0, 3.0], [8.0, -2.0, 1.0]]);
        assert_eq!(triangle_triangle_min_length(tri, crossing), real(0.0));
        assert_eq!(triangle_triangle_min_length_square(tri, crossing), real(0.0));
    }

    fn 辺の近くを貫く線分でも距離は厳密に0<T>() {
        // 有理数で計算すると、辺からの重みが約1.3e-17の位置を貫いている。
        let line = segment::<f64>([[-1.1, 1.6, -2.8], [1.3, -2.4, 2.0]]);
        let tri = triangle([[-1.4, -3.0, 1.7], [0.5, 3.0, -0.1], [1.3, -1.7, 1.3]]);
        assert_eq!(segment_triangle_min_length(line, tri), 0.0);
        // 辺の上を通る線分。
        let floor = triangle::<T>(FLOOR);
        let across = segment([[1.0, -1.0, -2.0], [1.0, 1.0, -2.0]]);
        assert_eq!(segment_triangle_min_length(across, floor), real(0.0));
    }

    fn 三角形の最短距離は面と頂点の間でも求まる<T>() {
        let floor = triangle::<T>([[-9.0, 0.0, -9.0], [9.0, 0.0, -9.0], [0.0, 0.0, 9.0]]);
        let above = triangle([[0.0, 2.0, 0.0], [1.0, 5.0, 0.0], [0.0, 5.0, 1.0]]);
        assert_eq!(triangle_triangle_min_length(floor, above), real(2.0));
        assert_eq!(triangle_triangle_min_length(above, floor), real(2.0));
        assert_eq!(triangle_triangle_min_length_square(above, floor), real(4.0));
    }

    fn 同じ距離なら始点に近い組を選ぶ<T>() {
        // 平行な線分。重なる範囲の、始点に近い端を選ぶ。
        let a = segment::<T>([[0.0, 0.0, 0.0], [4.0, 0.0, 0.0]]);
        for (b, t_a, t_b) in [
            ([[1.0, 2.0, 0.0], [6.0, 2.0, 0.0]], 0.25, 0.0),
            ([[6.0, 2.0, 0.0], [1.0, 2.0, 0.0]], 0.25, 1.0),
            ([[-2.0, 2.0, 0.0], [2.0, 2.0, 0.0]], 0.0, 0.5),
        ] {
            let result = segment_segment_analyse(a, segment(b));
            assert_eq!(result.distance_square, real(4.0));
            assert_eq!((result.segment_a.t, result.segment_b.t), (real(t_a), real(t_b)));
        }
        // 傾いた平行な線分では、候補の距離が丸め誤差だけ異なる。
        let direction = [0.3, 0.7, -1.1];
        let along = |from: Point, t: f64| std::array::from_fn(|i| from[i] + direction[i] * t);
        let offset = [0.7, -0.3, 0.0];
        for k in 1..50 {
            let a = [[0.0; 3], along([0.0; 3], f64::from(k))];
            let b = [along(offset, -1.0), along(offset, f64::from(k) + 1.0)];
            let result = segment_segment_analyse::<f64>(segment(a), segment(b));
            assert_eq!(result.segment_a.t, 0.0, "{k}");
        }
        // 三角形の面に平行な線分。
        let tri = triangle::<T>([[0.0, 0.0, 0.0], [8.0, 0.0, 0.0], [0.0, 8.0, 0.0]]);
        for (line, t) in [
            ([[1.0, 1.0, 3.0], [2.0, 2.0, 3.0]], 0.0),
            ([[-2.0, 1.0, 3.0], [2.0, 1.0, 3.0]], 0.5),
            ([[-2.0, 1.0, 0.0], [2.0, 1.0, 0.0]], 0.5),
        ] {
            assert_eq!(segment_triangle_analyse(segment(line), tri).segment.t, real(t));
        }
    }

    fn 同じ平面の線分では始点を選ぶ<T>() {
        // すべての点がz = x + yの平面にある。高さの丸め誤差で、線分が面を横切るように見える。
        let line = segment::<T>([[-136623.0, 244039.0, 107416.0], [-39008.0, 628493.0, 589485.0]]);
        let tri = triangle([
            [64909.0, 973752.0, 1038661.0],
            [-439914.0, -557101.0, -997015.0],
            [70872.0, -786821.0, -715949.0],
        ]);
        let result = segment_triangle_analyse(line, tri);
        assert_eq!((result.segment.t, result.segment.position), (real(0.0), line.start));
    }

    fn わずかに遠い始点は選ばない<T>() {
        let slope = 64.0 * T::EPSILON.to_f64();
        let line = segment::<T>([[0.0, 1.0 + slope, 0.0], [1.0, 1.0, 0.0]]);
        let result = segment_triangle_analyse(line, triangle(FLOOR));
        assert_eq!((result.segment.t, result.distance_square), (real(1.0), real(1.0)));
        let below = segment([[-1.0, 0.0, 0.0], [2.0, 0.0, 0.0]]);
        let result = segment_segment_analyse(line, below);
        assert_eq!((result.segment_a.t, result.distance_square), (real(1.0), real(1.0)));
    }

    fn つぶれた図形の距離<T>() {
        let p = [1.0, 2.0, 3.0];
        let dot = segment::<T>([p, p]);
        let result = segment_segment_analyse(dot, segment([[1.0, 2.0, 5.0]; 2]));
        assert_eq!(result.distance_square, real(4.0));
        assert_eq!((result.segment_a.t, result.segment_b.t), (real(0.0), real(0.0)));
        assert_eq!(segment_point_min_length(dot, point([1.0, 6.0, 0.0])), real(5.0));

        // 線分につぶれた三角形。頂点の順序によらない。
        let line = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [8.0, 0.0, 0.0]];
        for order in [[0, 1, 2], [1, 2, 0], [2, 0, 1], [0, 2, 1]] {
            let flat = triangle::<T>(order.map(|i| line[i]));
            assert_eq!(triangle_point_min_length(flat, point([5.0, 3.0, 4.0])), real(5.0));
            let across = segment([[5.0, 3.0, -1.0], [5.0, 3.0, 1.0]]);
            assert_eq!(segment_triangle_min_length(across, flat), real(3.0));
            assert_eq!(
                triangle_triangle_min_length(flat, triangle([[9.0, 0.0, 0.0]; 3])),
                real(1.0)
            );
        }
    }
}

// 当たり判定

/// `hit`に隙間を渡し、接触までは当たり、離れると外れることを確かめる。負の隙間は重なりを表す。
///
/// `largest`は、座標と半径の絶対値の最大値。隙間の上限は、`mod.rs`に書いた`4 * EPSILON * largest`。
#[track_caller]
fn assert_boundary<T: Real>(largest: f64, hit: impl Fn(f64, usize) -> bool) {
    let unit = T::EPSILON.to_f64() * largest;
    for shift in 0..3 {
        for (gap, expected) in [
            (-0.5, true),
            (0.0, true),
            (2.0 * unit, true),
            (7.0 * unit, false),
            (0.001, false),
            (0.5, false),
        ] {
            assert_eq!(hit(gap, shift), expected, "隙間{gap}、軸{shift}");
        }
    }
}

test_both! {
    fn 球と球<T>() {
        assert_boundary::<T>(5.0, |gap, s| {
            let a = sphere::<T>([0.0; 3], 2.0);
            let b = sphere(turn([5.0 + gap, 0.0, 0.0], s), 3.0);
            hit_check_sphere_sphere(a, b) && hit_check_sphere_sphere(b, a)
        });
        // 内側にある球、点になった球。
        assert!(hit_check_sphere_sphere::<T>(sphere([0.0; 3], 9.0), sphere([1.0; 3], 1.0)));
        assert!(hit_check_sphere_sphere::<T>(sphere([1.0; 3], 0.0), sphere([1.0; 3], 0.0)));
        assert!(!hit_check_sphere_sphere::<T>(
            sphere([1.0; 3], 0.0),
            sphere([1.0, 1.0, 1.5], 0.0)
        ));
    }

    fn 線分と球<T>() {
        // 線分の途中が最も近い。
        assert_boundary::<T>(6.0, |gap, s| {
            let line = segment([[-6.0, 2.0 + gap, 0.0], [5.0, 2.0 + gap, 0.0]].map(|p| turn(p, s)));
            hit_check_line_sphere::<T>(line, sphere([0.0; 3], 2.0))
        });
        // 始点の側と終点の側。
        assert_boundary::<T>(6.0, |gap, s| {
            let (near, far) = (turn([2.0 + gap, 0.0, 0.0], s), turn([6.0, 0.0, 0.0], s));
            let ball = sphere([0.0; 3], 2.0);
            let from_near = hit_check_line_sphere::<T>(segment([near, far]), ball);
            assert_eq!(from_near, hit_check_line_sphere(segment([far, near]), ball));
            from_near
        });
        // 内側に収まる線分、点になった線分と球。
        let inner = [[0.5, 0.0, 0.0], [-0.5, 0.0, 0.0]];
        assert!(hit_check_line_sphere::<T>(segment(inner), sphere([0.0; 3], 2.0)));
        assert!(hit_check_line_sphere::<T>(segment([[2.0, 0.0, 0.0]; 2]), sphere([0.0; 3], 2.0)));
        assert!(hit_check_line_sphere::<T>(segment(inner), sphere([0.0; 3], 0.0)));
        assert!(!hit_check_line_sphere::<T>(segment(inner), sphere([0.0, 0.5, 0.0], 0.0)));
    }

    fn 球とカプセル<T>() {
        // 円柱の部分と、両端の半球。
        assert_boundary::<T>(6.0, |gap, s| {
            let tube = capsule::<T>([[-6.0, 0.0, 0.0], [5.0, 0.0, 0.0]].map(|p| turn(p, s)), 1.0);
            hit_check_sphere_capsule(sphere(turn([1.0, 3.0 + gap, 0.0], s), 2.0), tube)
        });
        assert_boundary::<T>(6.0, |gap, s| {
            let ends = [[0.0; 3], turn([3.0, 0.0, 0.0], s)];
            let at_end = sphere::<T>(turn([6.0 + gap, 0.0, 0.0], s), 2.0);
            let at_start = sphere::<T>(turn([-3.0 - gap, 0.0, 0.0], s), 2.0);
            let hit = hit_check_sphere_capsule(at_end, capsule(ends, 1.0));
            assert_eq!(hit, hit_check_sphere_capsule(at_start, capsule(ends, 1.0)));
            hit
        });
        // 長さが0のカプセルは球、半径も0なら点になる。
        let ball = capsule::<T>([[0.0; 3]; 2], 1.0);
        assert!(hit_check_sphere_capsule(sphere([0.0, 3.0, 0.0], 2.0), ball));
        assert!(!hit_check_sphere_capsule(sphere([0.0, 3.5, 0.0], 2.0), ball));
        let dot = capsule::<T>([[0.0; 3]; 2], 0.0);
        assert!(hit_check_sphere_capsule(sphere([0.0; 3], 0.0), dot));
    }

    fn カプセルとカプセル<T>() {
        // ねじれの位置、平行、一直線。
        for (a, b) in [
            ([[-6.0, 0.0, 0.0], [5.0, 0.0, 0.0]], [[1.0, 3.0, -4.0], [1.0, 3.0, 4.0]]),
            ([[-6.0, 0.0, 0.0], [5.0, 0.0, 0.0]], [[-2.0, 3.0, 0.0], [6.0, 3.0, 0.0]]),
            ([[0.0, -5.0, 0.0], [0.0, 0.0, 0.0]], [[0.0, 6.0, 0.0], [0.0, 3.0, 0.0]]),
        ] {
            assert_boundary::<T>(6.0, |gap, s| {
                let b = b.map(|p| turn([p[0], p[1] + gap, p[2]], s));
                let (a, b) = (capsule::<T>(a.map(|p| turn(p, s)), 1.0), capsule(b, 2.0));
                let hit = hit_check_capsule_capsule(a, b);
                assert_eq!(hit, hit_check_capsule_capsule(b, a));
                hit
            });
        }
        // 長さが0のカプセルどうしと、内側にあるカプセル。
        let ball = |x: f64, r: f64| capsule::<T>([[x, 0.0, 0.0]; 2], r);
        assert!(hit_check_capsule_capsule(ball(0.0, 1.0), ball(3.0, 2.0)));
        assert!(!hit_check_capsule_capsule(ball(0.0, 1.0), ball(3.5, 2.0)));
        assert!(hit_check_capsule_capsule(ball(0.0, 5.0), ball(1.0, 0.5)));
        // 半径が0どうしなら、線分の交差になる。
        let x = capsule::<T>([[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]], 0.0);
        assert!(hit_check_capsule_capsule(x, capsule([[0.5, -1.0, 0.0], [0.5, 1.0, 0.0]], 0.0)));
        assert!(!hit_check_capsule_capsule(x, capsule([[0.5, -1.0, 0.5], [0.5, 1.0, 0.5]], 0.0)));
    }
}

/// XZ平面にある三角形。原点は内側にあり、X軸に平行な辺はZ = -2にある。
const FLOOR: [Point; 3] = [[-4.0, 0.0, -2.0], [4.0, 0.0, -2.0], [0.0, 0.0, 6.0]];
/// 一直線につぶれた三角形。
const LINE_SHAPED: [Point; 3] = [[-4.0, 0.0, 0.0], [1.0, 0.0, 0.0], [4.0, 0.0, 0.0]];

test_both! {
    fn 球と三角形<T>() {
        // 面の表と裏、辺、頂点。
        for (base, away) in [
            ([0.0, 2.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, -2.0, 0.0], [0.0, -1.0, 0.0]),
            ([1.0, 0.0, -4.0], [0.0, 0.0, -1.0]),
            ([0.0, 0.0, 8.0], [0.0, 0.0, 1.0]),
        ] {
            assert_boundary::<T>(8.0, |gap, s| {
                let center = std::array::from_fn(|i| base[i] + away[i] * gap);
                let floor = triangle::<T>(FLOOR.map(|p| turn(p, s)));
                hit_check_sphere_triangle(sphere(turn(center, s), 2.0), floor)
            });
        }
        let flat = triangle::<T>(LINE_SHAPED);
        assert!(hit_check_sphere_triangle(sphere([2.0, 2.0, 0.0], 2.0), flat));
        assert!(!hit_check_sphere_triangle(sphere([2.0, 2.5, 0.0], 2.0), flat));
        assert!(hit_check_sphere_triangle(sphere([1.0, 0.0, 1.0], 0.0), triangle::<T>(FLOOR)));
        assert!(!hit_check_sphere_triangle(sphere([1.0, 0.5, 1.0], 0.0), triangle::<T>(FLOOR)));
        // 1点につぶれた三角形。
        let dot = triangle::<T>([[1.0; 3]; 3]);
        assert!(hit_check_sphere_triangle(sphere([1.0, 3.0, 1.0], 2.0), dot));
        assert!(!hit_check_sphere_triangle(sphere([1.0, 3.5, 1.0], 2.0), dot));
    }

    fn カプセルと三角形<T>() {
        // 面に平行、面に垂直、辺の外側、辺とねじれの位置。
        for (base, away) in [
            ([[0.0, 1.0, 0.0], [0.0, 1.0, 1.0]], [0.0, 1.0, 0.0]),
            ([[0.0, -6.0, 0.0], [0.0, -1.0, 0.0]], [0.0, -1.0, 0.0]),
            ([[1.0, 0.0, -5.0], [1.0, 0.0, -3.0]], [0.0, 0.0, -1.0]),
            ([[1.0, -5.0, -3.0], [1.0, 5.0, -3.0]], [0.0, 0.0, -1.0]),
        ] {
            assert_boundary::<T>(6.0, |gap, s| {
                let ends = base.map(|p| turn(std::array::from_fn(|i| p[i] + away[i] * gap), s));
                let floor = triangle::<T>(FLOOR.map(|p| turn(p, s)));
                hit_check_capsule_triangle(capsule(ends, 1.0), floor)
            });
        }
        let floor = triangle::<T>(FLOOR);
        // 貫くカプセルは、半径が0でも当たる。
        let through = [[0.0, -1.0, 0.0], [0.5, 1.0, 0.5]];
        assert!(hit_check_capsule_triangle(capsule(through, 0.0), floor));
        assert!(!hit_check_capsule_triangle(capsule([[0.0, 0.5, 0.0], [0.5, 1.0, 0.5]], 0.0), floor));
        // 長さが0のカプセルと、つぶれた三角形。
        assert!(hit_check_capsule_triangle(capsule([[0.0, 1.0, 0.0]; 2], 1.0), floor));
        assert!(!hit_check_capsule_triangle(capsule([[0.0, 1.5, 0.0]; 2], 1.0), floor));
        let flat = triangle::<T>(LINE_SHAPED);
        let beside = |y: f64| capsule([[2.0, y, -1.0], [2.0, y, 1.0]], 1.0);
        assert!(hit_check_capsule_triangle(beside(1.0), flat));
        assert!(!hit_check_capsule_triangle(beside(1.5), flat));
    }

    fn 線分と三角形<T>() {
        // 始点の側と終点の側で面に近付く線分、辺の外側を通る線分。
        for (base, away) in [
            ([[1.0, 0.0, 1.0], [1.0, 5.0, 1.0]], [0.0, 1.0, 0.0]),
            ([[1.0, -5.0, 1.0], [1.0, 0.0, 1.0]], [0.0, -1.0, 0.0]),
            ([[1.0, -5.0, -2.0], [1.0, 5.0, -2.0]], [0.0, 0.0, -1.0]),
            ([[0.0, -5.0, 6.0], [0.0, 5.0, 6.0]], [0.0, 0.0, 1.0]),
        ] {
            assert_boundary::<T>(6.0, |gap, s| {
                let ends = base.map(|p| turn(std::array::from_fn(|i| p[i] + away[i] * gap), s));
                let floor = triangle::<T>(FLOOR.map(|p| turn(p, s)));
                hit_check_line_triangle(segment(ends), floor).is_some()
            });
        }
    }

    fn 線分が三角形に最初に当たる座標<T>() {
        let floor = triangle::<T>(FLOOR);
        let hit = |ends: [Point; 2]| hit_check_line_triangle::<T>(segment(ends), floor);
        // 表と裏から貫く。
        assert_eq!(hit([[1.0, 3.0, 0.0], [1.0, -1.0, 4.0]]), Some(point([1.0, 0.0, 3.0])));
        assert_eq!(hit([[1.0, -1.0, 4.0], [1.0, 3.0, 0.0]]), Some(point([1.0, 0.0, 3.0])));
        assert_eq!(hit([[9.0, 3.0, 0.0], [9.0, -1.0, 4.0]]), None);
        // 同じ平面。始点が内側、始点が外側で終点が内側、横切る、外れる。
        assert_eq!(hit([[1.0, 0.0, 0.0], [9.0, 0.0, 0.0]]), Some(point([1.0, 0.0, 0.0])));
        assert_eq!(hit([[1.0, 0.0, -8.0], [1.0, 0.0, 0.0]]), Some(point([1.0, 0.0, -2.0])));
        assert_eq!(hit([[1.0, 0.0, -8.0], [1.0, 0.0, 8.0]]), Some(point([1.0, 0.0, -2.0])));
        assert_eq!(hit([[1.0, 0.0, 8.0], [1.0, 0.0, -8.0]]), Some(point([1.0, 0.0, 4.0])));
        assert_eq!(hit([[9.0, 0.0, -8.0], [9.0, 0.0, 8.0]]), None);
        // 線分とその延長は区別する。
        assert_eq!(hit([[1.0, 3.0, 0.0], [1.0, 1.0, 0.0]]), None);
        assert_eq!(hit([[1.0, -3.0, 0.0], [1.0, -1.0, 0.0]]), None);
        // 点になった線分と、つぶれた三角形。
        assert_eq!(hit([[1.0, 0.0, 0.0]; 2]), Some(point([1.0, 0.0, 0.0])));
        assert_eq!(hit([[1.0, 1.0, 0.0]; 2]), None);
        let flat = triangle::<T>(LINE_SHAPED);
        let across = |x: f64| segment([[x, 1.0, 0.0], [x, -1.0, 0.0]]);
        assert_eq!(hit_check_line_triangle(across(2.0), flat), Some(point([2.0, 0.0, 0.0])));
        assert_eq!(hit_check_line_triangle(across(5.0), flat), None);
    }

    fn 座標の範囲が重なる位置での三角形との隙間<T>() {
        // 斜辺に沿って離すと、軸ごとの範囲は重なったままになる。斜辺までの距離は、隙間の√2倍になる。
        let corner = [[0.0; 3], [4.0, 0.0, 0.0], [0.0, 0.0, 4.0]];
        let unit = 5.0 * T::EPSILON.to_f64();
        for shift in 0..3 {
            let tri = triangle::<T>(corner.map(|p| turn(p, shift)));
            for (gap, expected) in [
                (0.0, true),
                (2.0 * unit, true),
                (7.0 * unit, false),
                (0.001, false),
                (0.1, false),
            ] {
                let q = 2.0 + gap;
                let ends = [[q, -5.0, q], [q, 5.0, q]].map(|p| turn(p, shift));
                let other = [[q, -5.0, q], [q, 5.0, q], [q + 1.0, 0.0, q + 1.0]];
                let other = triangle(other.map(|p| turn(p, shift)));
                let hits = [
                    hit_check_line_triangle(segment(ends), tri).is_some(),
                    hit_check_capsule_triangle(capsule(ends, 0.0), tri),
                    hit_check_sphere_triangle(sphere(turn([q, 0.0, q], shift), 0.0), tri),
                    hit_check_triangle_triangle(tri, other),
                    hit_check_triangle_triangle(other, tri),
                ];
                assert_eq!(hits, [expected; 5], "隙間{gap}、軸{shift}");
                let distance = 2.0_f64.sqrt() * gap;
                assert_near(segment_triangle_min_length(segment(ends), tri), distance);
                assert_near(triangle_triangle_min_length(tri, other), distance);
            }
        }
        let flat = triangle::<T>([[0.0; 3], [4.0, 0.0, 0.0], [0.0, 4.0, 0.0]]);
        for (gap, expected) in [(0.0, true), (2.0 * unit, true), (7.0 * unit, false), (0.001, false)] {
            let q = 2.0 + gap;
            let other = triangle([[q, q, 0.0], [5.0, 1.0 + q, 0.0], [1.0 + q, 5.0, 0.0]]);
            assert_eq!(hit_check_triangle_triangle_2d(flat, other), expected, "{gap}");
            assert_eq!(hit_check_triangle_triangle_2d(other, flat), expected, "{gap}");
        }
    }

    fn 接しているとみなす始点を返す<T>() {
        // 始点は面から許容誤差の範囲で浮き、終点は面の上にある。
        let gap = 2.0 * 6.0 * T::EPSILON.to_f64();
        let start = point([0.0, gap, 0.0]);
        let line = Segment::new(start, point([2.0, 0.0, 0.0]));
        assert_eq!(hit_check_line_triangle(line, triangle::<T>(FLOOR)), Some(start));
        // 許容誤差のすぐ内側の始点は返し、外側の始点から貫くときは面の上の位置を返す。
        let from = |units: f64| {
            let start = point::<T>([1.0, units * 6.0 * T::EPSILON.to_f64(), 1.0]);
            let line = Segment::new(start, point([1.0, -6.0, 1.0]));
            (start, hit_check_line_triangle(line, triangle(FLOOR)))
        };
        let (start, hit) = from(3.5);
        assert_eq!(hit, Some(start));
        for units in [5.0, 50.0] {
            assert_vector(from(units).1.unwrap(), [1.0, 0.0, 1.0]);
        }
        // 外側から入る線分では、辺に触れる位置を返す。
        let entering = segment::<T>([[1.0, gap, -8.0], [1.0, 0.0, 0.0]]);
        let hit = hit_check_line_triangle(entering, triangle(FLOOR)).unwrap();
        assert_vector(hit, [1.0, gap / 4.0, -2.0]);
        // 一直線につぶれた三角形に沿って近付く線分では、手前の頂点に触れる位置を返す。
        let along = segment::<T>([[-8.0, gap, 0.0], [4.0, 0.0, 0.0]]);
        let hit = hit_check_line_triangle(along, triangle(LINE_SHAPED)).unwrap();
        assert_vector(hit, [-4.0, gap * 2.0 / 3.0, 0.0]);

        // 傾いた面の上の点を結ぶ線分。点は、丸めによって面から少しずれる。
        let corners = [[1000.3, 20.7, -300.1], [1007.9, 25.3, -311.7], [995.1, 31.9, -307.3]];
        let tri = triangle::<T>(corners);
        let [a, b, c] = tri.positions;
        let on = |u: f64, v: f64| a + (b - a) * real(u) + (c - a) * real(v);
        for i in 1..10 {
            for j in 1..10 - i {
                let start = on(f64::from(i) / 10.0, f64::from(j) / 10.0);
                for end in [on(0.1, 0.1), on(0.8, 0.1), on(0.1, 0.8), on(1.5, 0.3)] {
                    let hit = hit_check_line_triangle(Segment::new(start, end), tri);
                    assert_eq!(hit, Some(start), "{start:?} {end:?}");
                }
            }
        }
    }

    fn 座標がすべて負でも同じ許容誤差になる<T>() {
        let unit = 6.0 * T::EPSILON.to_f64();
        for (gap, expected) in [(0.0, true), (2.0 * unit, true), (7.0 * unit, false)] {
            let near = sphere::<T>([-6.0; 3], 0.5);
            let far = sphere([-5.0 + gap, -6.0, -6.0], 0.5);
            assert_eq!(hit_check_sphere_sphere(near, far), expected, "{gap}");
            let floor = triangle::<T>([[-6.0, -6.0, -6.0], [-2.0, -6.0, -6.0], [-4.0, -6.0, -1.0]]);
            let above = segment([[-4.0, -6.0 + gap, -4.0], [-4.0, -1.0, -4.0]]);
            assert_eq!(hit_check_line_triangle(above, floor).is_some(), expected, "{gap}");
        }
    }

    fn 辺のすぐ内側の点は面に投影する<T>() {
        let big = triangle::<T>([[0.0; 3], [1024.0, 0.0, 0.0], [0.0, 1024.0, 0.0]]);
        let near_edge = triangle_point_analyse(big, point([256.0, 0.25, 3.0]));
        assert_eq!(near_edge.triangle.position, point([256.0, 0.25, 0.0]));
        assert!(hit_check_sphere_triangle(sphere([256.0, 0.25, 0.0], 0.0), big));
    }

    fn 三角形と三角形<T>() {
        // 頂点と面、辺と辺、同じ平面の辺と頂点。どちらの面の側からでも同じ結果になる。
        for (base, away) in [
            ([[0.0, 0.0, 0.0], [1.0, 3.0, 0.0], [0.0, 3.0, 1.0]], [0.0, 1.0, 0.0]),
            ([[0.0, 0.0, 0.0], [1.0, -3.0, 0.0], [0.0, -3.0, 1.0]], [0.0, -1.0, 0.0]),
            ([[1.0, -5.0, -2.0], [1.0, 5.0, -2.0], [1.0, 0.0, -6.0]], [0.0, 0.0, -1.0]),
            ([[1.0, 0.0, -2.0], [2.0, 0.0, -5.0], [0.0, 0.0, -5.0]], [0.0, 0.0, -1.0]),
            ([[0.0, 0.0, 6.0], [1.0, 0.0, 6.5], [-1.0, 0.0, 6.5]], [0.0, 0.0, 1.0]),
        ] {
            assert_boundary::<T>(6.0, |gap, s| {
                let moved = base.map(|p| turn(std::array::from_fn(|i| p[i] + away[i] * gap), s));
                let (a, b) = (triangle::<T>(FLOOR.map(|p| turn(p, s))), triangle(moved));
                let hit = hit_check_triangle_triangle(a, b);
                assert_eq!(hit, hit_check_triangle_triangle(b, a));
                hit
            });
        }
        let floor = triangle::<T>(FLOOR);
        // 同じ平面で、一方が他方の内側にある。
        let inner = triangle([[-0.5, 0.0, 0.0], [0.5, 0.0, 0.0], [0.0, 0.0, 1.0]]);
        assert!(hit_check_triangle_triangle(floor, inner));
        assert!(hit_check_triangle_triangle(inner, floor));
        assert!(hit_check_triangle_triangle(floor, floor));
        // つぶれた三角形。
        let stick = |x: f64| triangle([[x, -1.0, 0.0], [x, 1.0, 0.0], [x, 0.5, 0.0]]);
        assert!(hit_check_triangle_triangle(floor, stick(1.0)));
        assert!(!hit_check_triangle_triangle(floor, stick(5.0)));
        assert!(hit_check_triangle_triangle(triangle::<T>([[1.0; 3]; 3]), triangle([[1.0; 3]; 3])));
        assert!(!hit_check_triangle_triangle(triangle::<T>([[1.0; 3]; 3]), triangle([[2.0; 3]; 3])));
    }

    fn 平面での三角形と三角形<T>() {
        let base = [[-4.0, -2.0, 0.0], [4.0, -2.0, 1.0], [0.0, 6.0, -3.0]];
        // Z成分は、離れていても、有限でなくても無視する。
        for z in [0.0, 100.0, f64::NAN, f64::INFINITY] {
            for gap in [-0.5, 0.0, 2.0 * 6.0 * T::EPSILON.to_f64()] {
                let below = [[1.0, -2.0 - gap, z], [2.0, -5.0, 0.0], [0.0, -5.0, 0.0]];
                assert!(hit_check_triangle_triangle_2d::<T>(triangle(base), triangle(below)));
                assert!(hit_check_triangle_triangle_2d::<T>(triangle(below), triangle(base)));
            }
            for gap in [7.0 * 6.0 * T::EPSILON.to_f64(), 0.5] {
                let below = [[1.0, -2.0 - gap, z], [2.0, -5.0, 0.0], [0.0, -5.0, 0.0]];
                assert!(!hit_check_triangle_triangle_2d::<T>(triangle(base), triangle(below)));
                assert!(!hit_check_triangle_triangle_2d::<T>(triangle(below), triangle(base)));
            }
        }
        let inner = [[-0.5, 0.0, 9.0], [0.5, 0.0, 9.0], [0.0, 1.0, 9.0]];
        assert!(hit_check_triangle_triangle_2d::<T>(triangle(base), triangle(inner)));
        let dot = |y: f64| triangle::<T>([[0.0, y, 5.0]; 3]);
        assert!(hit_check_triangle_triangle_2d(triangle(base), dot(6.0)));
        assert!(!hit_check_triangle_triangle_2d(triangle(base), dot(6.5)));
    }

    fn 線分と直方体<T>() {
        let corners = [[-1.0, -2.0, -3.0], [1.0, 2.0, 3.0]];
        // 面、辺、頂点。軸に平行な線分と斜めの線分。
        for (base, away) in [
            ([[1.0, -5.0, 0.0], [1.0, 5.0, 0.0]], [1.0, 0.0, 0.0]),
            ([[-1.0, 5.0, 0.0], [-1.0, -5.0, 0.0]], [-1.0, 0.0, 0.0]),
            ([[1.0, 0.0, 0.0], [5.0, 1.0, 1.0]], [1.0, 0.0, 0.0]),
            ([[-5.0, 1.0, 1.0], [-1.0, 0.0, 0.0]], [-1.0, 0.0, 0.0]),
        ] {
            assert_boundary::<T>(5.0, |gap, s| {
                let ends = base.map(|p| turn(std::array::from_fn(|i| p[i] + away[i] * gap), s));
                hit_check_line_cube::<T>(segment(ends), cube(corners.map(|p| turn(p, s)))).is_some()
            });
        }
        let hit = |ends: [Point; 2]| hit_check_line_cube::<T>(segment(ends), cube(corners));
        // それぞれの面から入る。
        assert_eq!(hit([[-3.0, 1.0, 0.0], [1.0, 1.0, 0.0]]), Some(point([-1.0, 1.0, 0.0])));
        assert_eq!(hit([[3.0, 1.0, 0.0], [-3.0, 1.0, 0.0]]), Some(point([1.0, 1.0, 0.0])));
        assert_eq!(hit([[0.0, -4.0, 2.0], [0.0, 4.0, -2.0]]), Some(point([0.0, -2.0, 1.0])));
        assert_eq!(hit([[0.0, 4.0, 2.0], [0.0, -4.0, -2.0]]), Some(point([0.0, 2.0, 1.0])));
        assert_eq!(hit([[0.0, 0.0, -6.0], [0.0, 0.0, 6.0]]), Some(point([0.0, 0.0, -3.0])));
        assert_eq!(hit([[0.0, 0.0, 6.0], [0.0, 0.0, -6.0]]), Some(point([0.0, 0.0, 3.0])));
        // 始点が内側にある線分と、全体が内側にある線分。
        assert_eq!(hit([[0.0, 1.0, 0.0], [9.0, 1.0, 0.0]]), Some(point([0.0, 1.0, 0.0])));
        assert_eq!(hit([[0.0, 1.0, 0.0], [0.5, 1.5, 0.0]]), Some(point([0.0, 1.0, 0.0])));
        // 届かない線分と、角の外側を通る線分。
        assert_eq!(hit([[-3.0, 1.0, 0.0], [-2.0, 1.0, 0.0]]), None);
        assert_eq!(hit([[3.0, 1.0, 0.0], [2.0, 1.0, 0.0]]), None);
        assert_eq!(hit([[-2.0, 0.0, 0.0], [0.0, 4.0, 0.0]]), Some(point([-1.0, 2.0, 0.0])));
        assert_eq!(hit([[-2.5, 0.0, 0.0], [0.0, 5.0, 0.0]]), None);
        // 頂点の順序は問わない。
        let line = segment::<T>([[-3.0, 1.0, 0.0], [1.0, 1.0, 0.0]]);
        let swapped = cube([[1.0, -2.0, 3.0], [-1.0, 2.0, -3.0]]);
        assert_eq!(hit_check_line_cube(line, swapped), Some(point([-1.0, 1.0, 0.0])));
        // 点になった線分と、厚さのない直方体。
        assert_eq!(hit([[1.0, 2.0, 3.0]; 2]), Some(point([1.0, 2.0, 3.0])));
        assert_eq!(hit([[1.0, 2.0, 3.5]; 2]), None);
        let sheet = cube::<T>([[0.0, -2.0, -3.0], [0.0, 2.0, 3.0]]);
        assert_eq!(hit_check_line_cube(line, sheet), Some(point([0.0, 1.0, 0.0])));
    }

    fn 直方体に当たる座標は面からはみ出さない<T>() {
        let shape = cube::<T>([[0.1; 3], [0.7; 3]]);
        let (minimum, maximum) = (shape.position1.x, shape.position2.x);
        for i in 0..200 {
            let y = 0.1 + 0.6 * f64::from(i) / 200.0;
            for (start, face) in [(-1.3 - y, minimum), (1.9 + y, maximum)] {
                let line = segment([[start, y - 0.05, 0.3], [0.4, y, 0.45]]);
                let hit = hit_check_line_cube(line, shape).unwrap();
                assert!((minimum..=maximum).contains(&hit.x) && (minimum..=maximum).contains(&hit.y));
                // 入った面の座標との差は、始点に足す1回の積と和の丸めに収まる。
                let near = |a: T, b: T| (a - b).to_f64().abs() <= 4.0 * T::EPSILON.to_f64();
                assert!(near(hit.x, face) || near(hit.y, minimum), "{hit:?}");
            }
        }
        // 接しているとみなす始点は、そのまま返す。
        let start = point::<T>([1.0 + 2.0 * T::EPSILON.to_f64(), 0.5, 0.5]);
        let line = Segment::new(start, point([1.0 + 2.0 * T::EPSILON.to_f64(), 0.5, 0.75]));
        assert_eq!(hit_check_line_cube(line, cube([[0.0; 3], [1.0; 3]])), Some(start));
    }

    fn 点と円錐<T>() {
        let (top, bottom) = ([0.0, 4.0, 0.0], [0.0; 3]);
        // 底面、側面、頂点、底面の縁。側面の法線は(4, 3, 0) / 5。
        for (base, away) in [
            ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
            ([1.5, 2.0, 0.0], [0.8, 0.6, 0.0]),
            ([-1.5, 2.0, 0.0], [-0.8, 0.6, 0.0]),
            ([0.0, 4.0, 0.0], [0.0, 1.0, 0.0]),
            ([3.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ] {
            assert_boundary::<T>(4.0, |gap, s| {
                let p: Point = std::array::from_fn(|i| base[i] + away[i] * gap);
                let shape = cone::<T>(turn(top, s), turn(bottom, s), 3.0);
                hit_check_point_cone(point(turn(p, s)), shape)
            });
        }
        let shape = cone::<T>(top, bottom, 3.0);
        assert!(hit_check_point_cone(point([0.0, 1.0, 1.0]), shape));
        // 頂点に近いほど細い。
        assert!(hit_check_point_cone(point([0.0, 1.0, 2.0]), shape));
        assert!(!hit_check_point_cone(point([0.0, 3.0, 2.0]), shape));
        // 半径が0なら線分、頂点と底面の中心が同じなら、どこにも当たらない。
        assert!(hit_check_point_cone(point([0.0, 1.0, 0.0]), cone::<T>(top, bottom, 0.0)));
        assert!(!hit_check_point_cone(point([0.5, 1.0, 0.0]), cone::<T>(top, bottom, 0.0)));
        assert!(!hit_check_point_cone(point([1.0; 3]), cone::<T>([1.0; 3], [1.0; 3], 3.0)));
    }

    fn 丸めた接点も当たる<T>() {
        // 面の上の点を求めて丸めると、面から少しずれる。
        let corners = [[1000.3, 20.7, -300.1], [1007.9, 25.3, -311.7], [995.1, 31.9, -307.3]];
        let tri = triangle::<T>(corners);
        let [a, b, c] = tri.positions;
        let far = point([1010.0, 90.0, -250.0]);
        for i in 0..20 {
            for j in 0..=20 - i {
                let (u, v) = (f64::from(i) / 20.0, f64::from(j) / 20.0);
                let on = a + (b - a) * real(u) + (c - a) * real(v);
                assert!(hit_check_line_triangle(Segment::new(far, on), tri).is_some(), "{u} {v}");
                assert!(hit_check_sphere_triangle(Sphere::new(on, real(0.0)), tri), "{u} {v}");
            }
        }
    }
}

// 厳密な判定との照合

type Integers = [i64; 3];

fn difference(a: Integers, b: Integers) -> Integers {
    std::array::from_fn(|i| a[i] - b[i])
}

fn cross(a: Integers, b: Integers) -> Integers {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn edges(vertices: &[Integers]) -> Vec<Integers> {
    (0..vertices.len())
        .map(|i| difference(vertices[(i + 1) % vertices.len()], vertices[i]))
        .collect()
}

/// 分離軸の候補を整数で調べ、2つの凸図形が離れているかを返す。接触は離れていないとする。
fn is_separated(a: &[Integers], b: &[Integers], axes: &[Integers]) -> bool {
    axes.iter().any(|axis| {
        let range = |vertices: &[Integers]| {
            let dots = vertices
                .iter()
                .map(|v| (0..3).map(|i| v[i] * axis[i]).sum::<i64>());
            (dots.clone().min().unwrap(), dots.max().unwrap())
        };
        let ((a_min, a_max), (b_min, b_max)) = (range(a), range(b));
        a_max < b_min || b_max < a_min
    })
}

fn integers(points: &[Point]) -> Vec<Integers> {
    points.iter().map(|p| p.map(|x| x as i64)).collect()
}

/// 多角形(線分か三角形)の組の、分離軸の候補。どちらもつぶれていないことを前提とする。
fn polygon_axes(a: &[Integers], b: &[Integers]) -> Vec<Integers> {
    let (a_edges, b_edges) = (edges(a), edges(b));
    let mut axes = Vec::new();
    let mut normals = Vec::new();
    for own in [&a_edges, &b_edges] {
        if own.len() == 3 {
            normals.push(cross(own[0], own[1]));
        }
    }
    for &normal in &normals {
        axes.push(normal);
        axes.extend(
            a_edges
                .iter()
                .chain(&b_edges)
                .map(|&edge| cross(normal, edge)),
        );
    }
    for &edge in &a_edges {
        axes.extend(b_edges.iter().map(|&other| cross(edge, other)));
    }
    axes
}

fn is_flat(vertices: &[Integers]) -> bool {
    let edges = edges(vertices);
    if edges.len() == 2 {
        edges[0] == [0; 3]
    } else {
        cross(edges[0], edges[1]) == [0; 3]
    }
}

test_both! {
    fn 三角形どうしの判定は厳密な結果と一致<T>() {
        let mut grid = Grid(SEED);
        let mut counts = [0; 2];
        for _ in 0..6000 {
            let (a, b) = (grid.points::<3>(), grid.points::<3>());
            let (x, y) = (integers(&a), integers(&b));
            if is_flat(&x) || is_flat(&y) {
                continue;
            }
            let expected = !is_separated(&x, &y, &polygon_axes(&x, &y));
            let actual = hit_check_triangle_triangle::<T>(triangle(a), triangle(b));
            assert_eq!(actual, expected, "{a:?} {b:?}");
            counts[usize::from(expected)] += 1;
        }
        assert!(counts.iter().all(|&count| count > 1000), "{counts:?}");
    }

    fn 平面での三角形どうしの判定は厳密な結果と一致<T>() {
        let mut grid = Grid(SEED);
        let mut counts = [0; 2];
        for _ in 0..6000 {
            let (a, b) = (grid.points::<3>(), grid.points::<3>());
            let flatten = |p: [Point; 3]| integers(&p.map(|p| [p[0], p[1], 0.0]));
            let (x, y) = (flatten(a), flatten(b));
            if is_flat(&x) || is_flat(&y) {
                continue;
            }
            let expected = !is_separated(&x, &y, &polygon_axes(&x, &y));
            let actual = hit_check_triangle_triangle_2d::<T>(triangle(a), triangle(b));
            assert_eq!(actual, expected, "{a:?} {b:?}");
            counts[usize::from(expected)] += 1;
        }
        assert!(counts.iter().all(|&count| count > 1000), "{counts:?}");
    }

    fn 線分と三角形の判定は厳密な結果と一致<T>() {
        let mut grid = Grid(SEED);
        let mut counts = [0; 2];
        for _ in 0..6000 {
            let (a, b) = (grid.points::<2>(), grid.points::<3>());
            let (x, y) = (integers(&a), integers(&b));
            if is_flat(&x) || is_flat(&y) {
                continue;
            }
            let expected = !is_separated(&x, &y, &polygon_axes(&x, &y));
            let (line, tri) = (segment::<T>(a), triangle(b));
            let hit = hit_check_line_triangle(line, tri);
            assert_eq!(hit.is_some(), expected, "{a:?} {b:?}");
            counts[usize::from(expected)] += 1;

            // 当たった座標は両方の図形の上にあり、その少し手前では当たらない。
            let Some(hit) = hit else { continue };
            let unit = T::EPSILON.to_f64();
            assert!(segment_point_min_length(line, hit).to_f64() <= 32.0 * unit);
            assert!(triangle_point_min_length(tri, hit).to_f64() <= 32.0 * unit);
            let before = to_f64(hit - line.start).size() / to_f64(line.end - line.start).size() - 0.01;
            if before > 0.0 {
                let end = line.start + (line.end - line.start) * real(before);
                assert_eq!(hit_check_line_triangle(Segment::new(line.start, end), tri), None);
            }
        }
        assert!(counts.iter().all(|&count| count > 500), "{counts:?}");
    }

    fn 線分と直方体の判定は厳密な結果と一致<T>() {
        let mut grid = Grid(SEED);
        let mut counts = [0; 2];
        for _ in 0..6000 {
            let ([a, b], corners) = (grid.points::<2>(), grid.points::<2>());
            let x = integers(&[a, b]);
            let vertices: Vec<Point> = (0..8)
                .map(|k| std::array::from_fn(|i| corners[(k >> i) & 1][i]))
                .collect();
            let y = integers(&vertices);
            let direction = difference(x[1], x[0]);
            let units = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
            let axes: Vec<_> = units
                .into_iter()
                .chain(units.map(|unit| cross(direction, unit)))
                .collect();
            let expected = !is_separated(&x, &y, &axes);
            let line = segment::<T>([a, b]);
            let hit = hit_check_line_cube(line, cube(corners));
            assert_eq!(hit.is_some(), expected, "{a:?} {b:?} {corners:?}");
            counts[usize::from(expected)] += 1;

            let Some(hit) = hit else { continue };
            assert!(segment_point_min_length(line, hit).to_f64() <= 32.0 * T::EPSILON.to_f64());
            for (i, value) in [hit.x, hit.y, hit.z].into_iter().enumerate() {
                let (p, q) = (corners[0][i], corners[1][i]);
                assert!((p.min(q)..=p.max(q)).contains(&value.to_f64()), "{hit:?} {corners:?}");
            }
            if hit != line.start {
                let before = to_f64(hit - line.start).size() / to_f64(line.end - line.start).size();
                let end = line.start + (line.end - line.start) * real((before - 0.01).max(0.0));
                assert_eq!(hit_check_line_cube(Segment::new(line.start, end), cube(corners)), None);
            }
        }
        assert!(counts.iter().all(|&count| count > 500), "{counts:?}");
    }

    fn 三角形どうしの最短距離は最適<T>() {
        // 交互に投影すると、2つの凸図形の最も近い点に収束する。
        let mut grid = Grid(SEED);
        let mut count = 0;
        for _ in 0..1000 {
            let (a, b) = (grid.points::<3>(), grid.points::<3>());
            let distance = triangle_triangle_min_length::<T>(triangle(a), triangle(b)).to_f64();
            let mut p = point::<f64>(a[0]);
            let mut q = p;
            for _ in 0..300 {
                q = triangle_point_analyse(triangle(b), p).triangle.position;
                p = triangle_point_analyse(triangle(a), q).triangle.position;
            }
            let upper = (p - q).size();
            assert!(distance <= upper + 32.0 * T::EPSILON.to_f64(), "{a:?} {b:?} {distance} {upper}");
            // 投影の途中の向きで分離した幅は、最短距離の下限になる。
            let Some(direction) = (q - p).normalize() else { continue };
            let end = a.map(|v| direction.dot(point(v))).into_iter().fold(f64::MIN, f64::max);
            let start = b.map(|v| direction.dot(point(v))).into_iter().fold(f64::MAX, f64::min);
            assert!(distance >= start - end - 32.0 * T::EPSILON.to_f64(), "{a:?} {b:?}");
            if upper - (start - end) < 1e-3 {
                count += 1;
            }
        }
        // 上限と下限が一致し、値を確かめられた組が十分にある。
        assert!(count > 400, "{count}");
    }

    fn 丸い図形の判定は最短距離と一致<T>() {
        let mut grid = Grid(SEED);
        for _ in 0..3000 {
            let [a, b, c, d, e] = grid.points();
            let (r1, r2) = (grid.next(4), grid.next(3));
            // 最短距離の関数は、最適性の条件で別に確かめている。
            let within = |distance: f64, radius: f64| distance <= radius + 1e-9;
            let (line, tri) = (segment::<f64>([a, b]), triangle::<f64>([c, d, e]));
            for (actual, expected) in [
                (
                    hit_check_line_sphere::<T>(segment([a, b]), sphere(c, r1)),
                    within(segment_point_min_length(line, point(c)), r1),
                ),
                (
                    hit_check_sphere_capsule::<T>(sphere(c, r1), capsule([a, b], r2)),
                    within(segment_point_min_length(line, point(c)), r1 + r2),
                ),
                (
                    hit_check_sphere_triangle::<T>(sphere(a, r1), triangle([c, d, e])),
                    within(triangle_point_min_length(tri, point(a)), r1),
                ),
                (
                    hit_check_capsule_capsule::<T>(capsule([a, b], r1), capsule([c, d], r2)),
                    within(segment_segment_min_length(line, segment([c, d])), r1 + r2),
                ),
                (
                    hit_check_capsule_triangle::<T>(capsule([a, b], r1), triangle([c, d, e])),
                    within(segment_triangle_min_length(line, tri), r1),
                ),
            ] {
                assert_eq!(actual, expected, "{a:?} {b:?} {c:?} {d:?} {e:?} {r1} {r2}");
            }
        }
    }

    fn 点と円錐の判定は式と一致<T>() {
        let mut grid = Grid(SEED);
        for _ in 0..6000 {
            let [p, top, bottom] = grid.points();
            let radius = grid.next(4);
            let (axis, from_bottom) = (
                point::<f64>(top) - point(bottom),
                point::<f64>(p) - point(bottom),
            );
            // 高さの比をhとすると、軸からの距離が`radius * (1 - h)`以下の点が内側にある。両辺に高さの2乗を掛けて比べる。
            let square = axis.square_size();
            let along = axis.dot(from_bottom);
            let inside = square > 0.0
                && (0.0..=square).contains(&along)
                && from_bottom.square_size() * square * square - along * along * square
                    <= radius * radius * (square - along) * (square - along);
            let actual = hit_check_point_cone::<T>(point(p), cone(top, bottom, radius));
            assert_eq!(actual, inside, "{p:?} {top:?} {bottom:?} {radius}");
        }
    }
}

// 受け付けない値と極端な値

test_both! {
    fn 半径が負の図形には当たらない<T>() {
        let (origin, line) = ([0.0; 3], [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
        let (big, negative) = (9.0, -0.5);
        let floor = triangle::<T>(FLOOR);
        assert!(!hit_check_line_sphere::<T>(segment(line), sphere(origin, negative)));
        assert!(!hit_check_sphere_sphere::<T>(sphere(origin, negative), sphere(origin, big)));
        assert!(!hit_check_sphere_sphere::<T>(sphere(origin, big), sphere(origin, negative)));
        assert!(!hit_check_sphere_capsule::<T>(sphere(origin, negative), capsule(line, big)));
        assert!(!hit_check_sphere_capsule::<T>(sphere(origin, big), capsule(line, negative)));
        assert!(!hit_check_sphere_triangle(sphere(origin, negative), floor));
        assert!(!hit_check_capsule_capsule::<T>(capsule(line, negative), capsule(line, big)));
        assert!(!hit_check_capsule_capsule::<T>(capsule(line, big), capsule(line, negative)));
        assert!(!hit_check_capsule_triangle(capsule(line, negative), floor));
        assert!(!hit_check_point_cone::<T>(point(origin), cone([0.0, 1.0, 0.0], origin, negative)));
        // 0の符号は区別しない。
        assert!(hit_check_sphere_sphere::<T>(sphere(origin, -0.0), sphere(origin, big)));
    }

    fn 有限でない座標には当たらない<T>() {
        let line = [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let p = [0.0, bad, 0.0];
            let (o, broken) = ([0.0; 3], [[0.0; 3], p]);
            let (floor, broken_floor) = (triangle::<T>(FLOOR), triangle([FLOOR[0], FLOOR[1], p]));
            let checks = [
                hit_check_line_triangle(segment(broken), floor).is_some(),
                hit_check_line_triangle(segment(line), broken_floor).is_some(),
                hit_check_triangle_triangle(floor, broken_floor),
                hit_check_triangle_triangle(broken_floor, floor),
                hit_check_triangle_triangle_2d(triangle(FLOOR), broken_floor),
                hit_check_line_cube::<T>(segment(broken), cube([o, [1.0; 3]])).is_some(),
                hit_check_line_cube::<T>(segment(line), cube([o, p])).is_some(),
                hit_check_point_cone::<T>(point(p), cone([0.0, 1.0, 0.0], o, 1.0)),
                hit_check_point_cone::<T>(point(o), cone(p, o, 1.0)),
                hit_check_point_cone::<T>(point(o), cone([0.0, 1.0, 0.0], o, bad)),
                hit_check_line_sphere::<T>(segment(broken), sphere(o, 1.0)),
                hit_check_line_sphere::<T>(segment(line), sphere(p, 1.0)),
                hit_check_line_sphere::<T>(segment(line), sphere(o, bad)),
                hit_check_sphere_sphere::<T>(sphere(o, 1.0), sphere(p, 1.0)),
                hit_check_sphere_sphere::<T>(sphere(o, 1.0), sphere(o, bad)),
                hit_check_sphere_capsule::<T>(sphere(p, 1.0), capsule(line, 1.0)),
                hit_check_sphere_capsule::<T>(sphere(o, 1.0), capsule(broken, 1.0)),
                hit_check_sphere_capsule::<T>(sphere([0.0, -1.0, 0.0], 1.0), capsule(broken, 1.0)),
                hit_check_sphere_capsule::<T>(sphere(o, 1.0), capsule([p, o], 1.0)),
                hit_check_sphere_capsule::<T>(sphere(o, 1.0), capsule(line, bad)),
                hit_check_sphere_triangle(sphere(p, 1.0), floor),
                hit_check_sphere_triangle(sphere(FLOOR[0], 1.0), broken_floor),
                hit_check_sphere_triangle(sphere(o, bad), floor),
                hit_check_capsule_capsule::<T>(capsule(broken, 1.0), capsule(line, 1.0)),
                hit_check_capsule_capsule::<T>(capsule(line, 1.0), capsule(broken, 1.0)),
                hit_check_capsule_capsule::<T>(capsule(line, bad), capsule(line, 1.0)),
                hit_check_capsule_triangle(capsule(broken, 1.0), floor),
                hit_check_capsule_triangle(capsule([FLOOR[0]; 2], 1.0), broken_floor),
                hit_check_capsule_triangle(capsule(line, bad), floor),
            ];
            assert_eq!(checks, [false; 29], "{bad}");
        }
    }

    fn 有限でない座標の解析結果はnan<T>() {
        for bad in [f64::NAN, f64::INFINITY] {
            let p = [0.0, 0.0, bad];
            let (line, broken) = (segment::<T>([FLOOR[0], FLOOR[1]]), segment([FLOOR[0], p]));
            let (floor, broken_floor) = (triangle::<T>(FLOOR), triangle([FLOOR[0], FLOOR[1], p]));
            let plane = Plane::<T>::new(point([0.0; 3]), point([0.0, 0.0, 1.0])).unwrap();
            let broken_plane = Plane::<T>::new(point(p), point([0.0, 0.0, 1.0])).unwrap();
            for value in [
                segment_segment_min_length(line, broken),
                segment_segment_analyse(broken, line).segment_a.t,
                segment_segment_analyse(broken, line).segment_b.position.x,
                segment_point_min_length(line, point(p)),
                segment_point_analyse(broken, point([0.0; 3])).segment.t,
                segment_triangle_min_length(line, broken_floor),
                segment_triangle_analyse(broken, floor).segment.t,
                segment_triangle_analyse(broken, floor).triangle.weights[0],
                triangle_point_min_length(floor, point(p)),
                triangle_point_analyse(broken_floor, point(FLOOR[0])).triangle.position.x,
                triangle_triangle_min_length(floor, broken_floor),
                triangle_triangle_min_length(broken_floor, floor),
                plane_point_min_length(plane, point(p)),
                plane_point_analyse(broken_plane, point([0.0; 3])).position.x,
            ] {
                assert!(value.to_f64().is_nan(), "{value:?}");
            }
            assert!(!plane_point_analyse(plane, point(p)).is_normal_side);
            assert_eq!(triangle_barycenter(broken_floor, point([0.0; 3])), None);
            assert_eq!(triangle_barycenter(floor, point(p)), None);
        }
    }
}

/// 2の累乗を掛けて全体を拡大しても、重みと位置は変わらず、距離は同じ倍率になる。
fn check_scale<T: Real>(exponent: i32) {
    let scale = 2.0_f64.powi(exponent);
    let scaled = |p: Point| p.map(|x| x * scale);
    let tri = FLOOR.map(scaled);
    let line = [[1.0, 3.0, 0.0], [1.0, -1.0, 4.0]].map(scaled);
    let hit = hit_check_line_triangle::<T>(segment(line), triangle(tri));
    assert_eq!(hit, Some(point(scaled([1.0, 0.0, 3.0]))), "{exponent}");

    let apart = [[-1.0, 3.0, -1.0], [2.0, 3.0, 2.0]].map(scaled);
    let distance = segment_triangle_min_length::<T>(segment(apart), triangle(tri));
    assert_eq!(distance, real(3.0 * scale), "{exponent}");
    let across = [[0.0, 0.0, -5.0], [0.0, 0.0, 5.0]].map(scaled);
    let other = [[-5.0, 4.0, 1.0], [5.0, 4.0, 1.0]].map(scaled);
    let result = segment_segment_analyse::<T>(segment(across), segment(other));
    assert_eq!(
        result.segment_a.position,
        point(scaled([0.0, 0.0, 1.0])),
        "{exponent}"
    );
    let distance = segment_segment_min_length::<T>(segment(across), segment(other));
    assert_eq!(distance, real(4.0 * scale), "{exponent}");
    assert_eq!(
        triangle_barycenter::<T>(triangle(tri), point(scaled([0.0, 5.0, 2.0]))),
        Some([0.25, 0.25, 0.5].map(real)),
        "{exponent}"
    );
    let ball = |y: f64| sphere::<T>(scaled([0.0, y, 0.0]), 2.0 * scale);
    assert!(
        hit_check_sphere_triangle(ball(2.0), triangle(tri)),
        "{exponent}"
    );
    assert!(
        !hit_check_sphere_triangle(ball(2.5), triangle(tri)),
        "{exponent}"
    );
    let plane = Plane::<T>::new(point(tri[0]), point(scaled([0.0, 2.0, 0.0]))).unwrap();
    let above = point(scaled([1.0, 3.0, 1.0]));
    assert_eq!(
        plane_point_min_length(plane, above),
        real(3.0 * scale),
        "{exponent}"
    );
}

#[test]
fn 極端な倍率でも正しい() {
    for exponent in [-140, -100, 0, 100, 124] {
        check_scale::<f32>(exponent);
    }
    for exponent in [-195, 0, 195] {
        check_scale::<f64>(exponent);
    }
}

#[test]
fn 極端な長さの法線でも平面を使える() {
    for length in [1e-300, 1e-70, 1e70, 1e300] {
        let plane = Plane::new(point([0.0, 1.0, 0.0]), point([0.0, length, 0.0])).unwrap();
        let result = plane_point_analyse::<f64>(plane, point([3.0, 5.0, 2.0]));
        assert_eq!(result.position, point([3.0, 1.0, 2.0]));
        assert!(result.is_normal_side);
        assert_eq!(plane_point_min_length(plane, point([3.0, -3.0, 2.0])), 4.0);
    }
}

#[test]
fn 平行に近い線分でも最短距離を求める() {
    // 角度が1e-7の線分が、始点から半分の位置で交差する。
    let a = segment::<f64>([[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
    let b = segment([[-1.0, -1e-7, 0.0], [1.0, 1e-7, 0.0]]);
    let result = segment_segment_analyse(a, b);
    assert!(result.distance_square.sqrt() < 1e-15, "{result:?}");
    assert!((result.segment_a.t - 0.5).abs() < 1e-8, "{result:?}");
    assert!(hit_check_capsule_capsule(
        Capsule {
            segment: a,
            radius: 0.0
        },
        Capsule {
            segment: b,
            radius: 0.0
        }
    ));
}

#[test]
fn 図形の型の既定は単精度() {
    let shape: Segment = Segment::new(point([0.0; 3]), point([1.0; 3]));
    let length: f32 = segment_point_min_length(shape, point([0.0, 0.0, 0.0]));
    assert_eq!(length, 0.0);
}
