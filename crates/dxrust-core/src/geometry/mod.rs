//! 図形の最も近い点の解析と、当たり判定です。
//!
//! 図形を表す型を作り、関数に渡します。関数の名前は、DxLibの関数を小文字にしたものです。
//! [`f32`]と[`f64`]のどちらでも使えます。
//!
//! ```
//! use dxrust_core::{
//!     geometry::{Capsule, Segment, Triangle, hit_check_capsule_triangle, hit_check_line_triangle},
//!     math::Vector,
//! };
//!
//! let floor = Triangle::new(
//!     Vector::new(-10.0, 0.0, -10.0),
//!     Vector::new(0.0, 0.0, 20.0),
//!     Vector::new(10.0, 0.0, -10.0),
//! );
//!
//! // 線分が床に当たる位置を求めます。
//! let line = Segment::new(Vector::new(1.0, 5.0, 0.0), Vector::new(1.0, -5.0, 0.0));
//! let hit = hit_check_line_triangle(line, floor);
//! assert_eq!(hit, Some(Vector::new(1.0, 0.0, 0.0)));
//!
//! // カプセルが床に触れているかを調べます。
//! let character = Capsule::new(Vector::new(0.0, 1.5, 0.0), Vector::new(0.0, 3.0, 0.0), 1.0);
//! assert!(!hit_check_capsule_triangle(character, floor));
//! ```
//!
//! # 接触の扱い
//!
//! 当たり判定では、境界が接している場合も「当たっている」とします。
//! 座標の丸め誤差で区別できない隙間も、接しているとみなします。
//! 許す隙間は、座標と半径の絶対値の最大値に、型の`EPSILON`の4倍を掛けた値です。
//! 座標が100程度の[`f32`]では、約0.00005になります。
//! [`f64`]では、三角形の高さが辺の100分の1程度より小さいと、面に接していても、計算の誤差のために
//! 当たらないことが珍しくありません。高さが辺の100万分の1以上なら、面で終わる線分の代わりに、
//! 面を少し突き抜ける線分を使うと確実です。
//!
//! 最短距離を求める関数は、この補正をしません。接しているだけの図形では、0ではなく、丸め誤差の大きさの値に
//! なることがあります。接触を調べるには、当たり判定の関数を使います。
//!
//! # つぶれた図形
//!
//! 長さが0の線分は点、つぶれた三角形は線分か点、長さが0のカプセルは球として扱います。
//! 半径が0の球は点、半径が0のカプセルは線分です。
//! 半径が負の図形は、どの図形にも当たりません。
//!
//! # 計算できる範囲
//!
//! 計算は[`f64`]で行います。[`f32`]の有限の座標は、すべて扱えます。
//! [`f64`]では、図形の大きさと図形どうしの距離が、10の-60乗から60乗の範囲にあるときに計算できます。
//! 点が三角形の大きさの1億倍以上離れていると、距離は正しくても、最も近い点の座標と重みの精度が落ちます。
//!
//! 座標か半径に無限大かNaNがあると、当たり判定は「当たっていない」とし、
//! 最も近い点と最短距離はNaNになります。

mod analyse;
mod closest;
mod hit_check;
mod shape;
#[cfg(test)]
mod tests;

pub use analyse::{
    PlanePointResult,
    SegmentPointResult,
    SegmentPosition,
    SegmentSegmentResult,
    SegmentTriangleResult,
    TrianglePointResult,
    TrianglePosition,
    plane_point_analyse,
    plane_point_min_length,
    plane_point_min_length_position,
    segment_point_analyse,
    segment_point_min_length,
    segment_point_min_length_square,
    segment_segment_analyse,
    segment_segment_min_length,
    segment_segment_min_length_square,
    segment_triangle_analyse,
    segment_triangle_min_length,
    segment_triangle_min_length_square,
    triangle_barycenter,
    triangle_point_analyse,
    triangle_point_min_length,
    triangle_point_min_length_square,
    triangle_triangle_min_length,
    triangle_triangle_min_length_square,
};
pub use hit_check::{
    hit_check_capsule_capsule,
    hit_check_capsule_triangle,
    hit_check_line_cube,
    hit_check_line_sphere,
    hit_check_line_triangle,
    hit_check_point_cone,
    hit_check_sphere_capsule,
    hit_check_sphere_sphere,
    hit_check_sphere_triangle,
    hit_check_triangle_triangle,
    hit_check_triangle_triangle_2d,
};
pub use shape::{Capsule, Cone, Cube, Plane, Segment, Sphere, Triangle};
