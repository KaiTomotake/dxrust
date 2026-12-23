//! 数学の試験の共通処理。
//!
//! 期待値は`f64`で書く。原典の関数から求めた値は、原典の`f64`版を単体でコンパイルして得た。

use super::{Matrix4, Quat, Real, Vector2, Vector3, Vector4};

/// 期待値との差の上限。
///
/// 1つの要素は十数回以下の演算で求まり、1回の丸めの誤差は`EPSILON / 2`以下である。
/// 期待値の大きさが1より小さい要素も、途中の値は1程度になるため、1を下限とする。
fn tolerance<T: Real>(expected: f64) -> f64 {
    16.0 * T::EPSILON.to_f64() * expected.abs().max(1.0)
}

#[track_caller]
pub fn assert_near<T: Real>(actual: T, expected: f64) {
    let difference = (actual.to_f64() - expected).abs();
    assert!(
        difference <= tolerance::<T>(expected),
        "{actual:?}と{expected}の差が{difference}"
    );
}

#[track_caller]
pub fn assert_vector<T: Real>(actual: Vector3<T>, expected: [f64; 3]) {
    for (actual, expected) in [actual.x, actual.y, actual.z].into_iter().zip(expected) {
        assert_near(actual, expected);
    }
}

#[track_caller]
pub fn assert_quat<T: Real>(actual: Quat<T>, expected: [f64; 4]) {
    let actual = [actual.x, actual.y, actual.z, actual.w];
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert_near(actual, expected);
    }
}

#[track_caller]
pub fn assert_matrix<T: Real>(actual: Matrix4<T>, expected: [[f64; 4]; 4]) {
    for (row, (actual_row, expected_row)) in actual.m.iter().zip(expected).enumerate() {
        for (column, (actual, expected)) in actual_row.iter().zip(expected_row).enumerate() {
            let difference = (actual.to_f64() - expected).abs();
            assert!(
                difference <= tolerance::<T>(expected),
                "m[{row}][{column}]の{actual:?}と{expected}の差が{difference}"
            );
        }
    }
}

pub fn real<T: Real>(value: f64) -> T {
    T::from_f64(value)
}

pub fn vector2<T: Real>(u: f64, v: f64) -> Vector2<T> {
    Vector2::new(real(u), real(v))
}

pub fn vector<T: Real>(x: f64, y: f64, z: f64) -> Vector3<T> {
    Vector3::new(real(x), real(y), real(z))
}

pub fn vector4<T: Real>(x: f64, y: f64, z: f64, w: f64) -> Vector4<T> {
    Vector4::new(real(x), real(y), real(z), real(w))
}

pub fn quat<T: Real>(x: f64, y: f64, z: f64, w: f64) -> Quat<T> {
    Quat::new(real(x), real(y), real(z), real(w))
}

pub fn matrix<T: Real>(m: [[f64; 4]; 4]) -> Matrix4<T> {
    Matrix4::new(m.map(|row| row.map(real)))
}

/// 同じ試験を`f32`と`f64`で行う。
macro_rules! test_both {
    ($($(#[$attribute:meta])* fn $name:ident<$real:ident>() $body:block)+) => {
        $(
            $(#[$attribute])*
            #[test]
            fn $name() {
                fn check<$real: $crate::math::Real>() $body
                check::<f32>();
                check::<f64>();
            }
        )+
    };
}
pub(super) use test_both;
