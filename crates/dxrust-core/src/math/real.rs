use std::{
    fmt::Debug,
    ops::{Add, Div, Mul, Neg, Sub},
};

/// 計算に使える浮動小数点数です。[`f32`]と[`f64`]だけが実装しています。
///
/// ほかの型には実装できません。演算は内部用で、互換性を保証しません。
pub trait Real: RealOps {}

impl Real for f32 {}
impl Real for f64 {}

/// [`Real`]に必要な演算。クレートの外からは名前を参照できない。
pub trait RealOps:
    Copy
    + Debug
    + PartialOrd
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    const ZERO: Self;
    const ONE: Self;
    const EPSILON: Self;
    const MIN_POSITIVE: Self;

    fn from_f64(value: f64) -> Self;
    fn to_f64(self) -> f64;
    fn abs(self) -> Self;
    fn is_finite(self) -> bool;
    fn sqrt(self) -> Self;
    fn sin_cos(self) -> (Self, Self);
    fn atan2(self, x: Self) -> Self;
    fn max(self, other: Self) -> Self;
    fn clamp(self, min: Self, max: Self) -> Self;
}

macro_rules! impl_real_ops {
    ($type:ident) => {
        impl RealOps for $type {
            const ZERO: Self = 0.0;
            const ONE: Self = 1.0;
            const EPSILON: Self = $type::EPSILON;
            const MIN_POSITIVE: Self = $type::MIN_POSITIVE;

            fn from_f64(value: f64) -> Self {
                value as Self
            }

            fn to_f64(self) -> f64 {
                f64::from(self)
            }

            fn abs(self) -> Self {
                $type::abs(self)
            }

            fn is_finite(self) -> bool {
                $type::is_finite(self)
            }

            fn sqrt(self) -> Self {
                $type::sqrt(self)
            }

            fn sin_cos(self) -> (Self, Self) {
                $type::sin_cos(self)
            }

            fn atan2(self, x: Self) -> Self {
                $type::atan2(self, x)
            }

            fn max(self, other: Self) -> Self {
                $type::max(self, other)
            }

            fn clamp(self, min: Self, max: Self) -> Self {
                $type::clamp(self, min, max)
            }
        }
    };
}

impl_real_ops!(f32);
impl_real_ops!(f64);
