use std::ops::{Add, AddAssign, Mul, MulAssign, Neg, Sub, SubAssign};

use super::{Matrix4, Real};

/// 2要素のベクトルです。主にテクスチャ座標を表します。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[repr(C)]
pub struct Vector2<T> {
    /// 1番目の要素。
    pub u: T,
    /// 2番目の要素。
    pub v: T,
}

/// 3要素のベクトルです。座標や向きを表します。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[repr(C)]
pub struct Vector3<T> {
    /// X成分。
    pub x: T,
    /// Y成分。
    pub y: T,
    /// Z成分。
    pub z: T,
}

/// 4要素のベクトルです。同次座標などを表します。
///
/// 回転を表すクォータニオンには[`Quat`](super::Quat)を使います。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[repr(C)]
pub struct Vector4<T> {
    /// X成分。
    pub x: T,
    /// Y成分。
    pub y: T,
    /// Z成分。
    pub z: T,
    /// W成分。
    pub w: T,
}

/// `f32`の3要素のベクトルです。DxLibの`VECTOR`に当たります。
pub type Vector = Vector3<f32>;
/// `f64`の3要素のベクトルです。DxLibの`VECTOR_D`に当たります。
pub type VectorD = Vector3<f64>;
/// `f32`の2要素のベクトルです。DxLibの`FLOAT2`に当たります。
pub type Float2 = Vector2<f32>;
/// `f32`の4要素のベクトルです。DxLibの`FLOAT4`に当たります。
pub type Float4 = Vector4<f32>;
/// `f64`の4要素のベクトルです。DxLibの`DOUBLE4`に当たります。
pub type Double4 = Vector4<f64>;

macro_rules! impl_vector {
    ($name:ident { $($field:ident),+ }) => {
        impl<T> $name<T> {
            /// 各要素の値からベクトルを作ります。
            pub const fn new($($field: T),+) -> Self {
                Self { $($field),+ }
            }
        }

        impl<T: Real> Add for $name<T> {
            type Output = Self;

            fn add(self, other: Self) -> Self {
                Self { $($field: self.$field + other.$field),+ }
            }
        }

        impl<T: Real> Sub for $name<T> {
            type Output = Self;

            fn sub(self, other: Self) -> Self {
                Self { $($field: self.$field - other.$field),+ }
            }
        }

        /// すべての要素に同じ値を掛けます。
        impl<T: Real> Mul<T> for $name<T> {
            type Output = Self;

            fn mul(self, scale: T) -> Self {
                Self { $($field: self.$field * scale),+ }
            }
        }

        impl<T: Real> Neg for $name<T> {
            type Output = Self;

            fn neg(self) -> Self {
                Self { $($field: -self.$field),+ }
            }
        }

        impl<T: Real> AddAssign for $name<T> {
            fn add_assign(&mut self, other: Self) {
                *self = *self + other;
            }
        }

        impl<T: Real> SubAssign for $name<T> {
            fn sub_assign(&mut self, other: Self) {
                *self = *self - other;
            }
        }

        impl<T: Real> MulAssign<T> for $name<T> {
            fn mul_assign(&mut self, scale: T) {
                *self = *self * scale;
            }
        }

        impl From<$name<f32>> for $name<f64> {
            fn from(value: $name<f32>) -> Self {
                Self { $($field: value.$field.into()),+ }
            }
        }

        impl $name<f64> {
            /// `f32`のベクトルに変換します。
            ///
            /// 各要素を最も近い`f32`に丸めます。`f32`の範囲を超える値は無限大になります。
            pub const fn to_f32(self) -> $name<f32> {
                $name { $($field: self.$field as f32),+ }
            }
        }
    };
}

impl_vector!(Vector2 { u, v });
impl_vector!(Vector3 { x, y, z });
impl_vector!(Vector4 { x, y, z, w });

impl<T: Real> Vector3<T> {
    /// 同じ成分どうしを掛けたベクトルを返します。
    #[doc(alias = "VectorMultiply")]
    pub fn multiply(self, other: Self) -> Self {
        Self::new(self.x * other.x, self.y * other.y, self.z * other.z)
    }

    /// 内積を返します。
    #[doc(alias = "VectorInnerProduct")]
    #[doc(alias = "VDot")]
    pub fn dot(self, other: Self) -> T {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    /// 外積`self × other`を返します。
    #[doc(alias = "VectorOuterProduct")]
    #[doc(alias = "VCross")]
    pub fn cross(self, other: Self) -> Self {
        Self::new(
            self.y * other.z - self.z * other.y,
            self.z * other.x - self.x * other.z,
            self.x * other.y - self.y * other.x,
        )
    }

    /// 長さの2乗を返します。
    #[doc(alias = "VSquareSize")]
    pub fn square_size(self) -> T {
        self.dot(self)
    }

    /// 長さを返します。
    ///
    /// 2乗すると表せる範囲を外れる成分があっても、正しい長さを返します。
    #[doc(alias = "VSize")]
    pub fn size(self) -> T {
        let square = self.square_size();
        if is_accurate_square(square) || !self.is_finite() {
            return square.sqrt();
        }
        let largest = self.largest_component();
        if largest == T::ZERO {
            return T::ZERO;
        }
        self.divide(largest).square_size().sqrt() * largest
    }

    /// 向きが同じで、長さが1のベクトルを返します。
    ///
    /// 長さが0のときと、無限大かNaNの成分があるときは`None`です。
    ///
    /// ```
    /// use dxrust_core::math::Vector;
    ///
    /// let direction = Vector::new(0.0, 3.0, 4.0).normalize();
    /// assert_eq!(direction, Some(Vector::new(0.0, 0.6, 0.8)));
    /// assert_eq!(Vector::new(0.0, 0.0, 0.0).normalize(), None);
    /// ```
    #[doc(alias = "VectorNormalize")]
    #[doc(alias = "VNorm")]
    pub fn normalize(self) -> Option<Self> {
        let square = self.square_size();
        if is_accurate_square(square) {
            return Some(self.divide(square.sqrt()));
        }
        let largest = self.largest_component();
        if !self.is_finite() || largest == T::ZERO {
            return None;
        }
        // 最大の成分を1にすると、2乗の和は1から3の間に収まる。
        let scaled = self.divide(largest);
        Some(scaled.divide(scaled.size()))
    }

    /// 2つのベクトルが成す角の余弦を、-1から1の範囲で返します。
    ///
    /// どちらかを正規化できないときは`None`です。
    #[doc(alias = "VCos")]
    pub fn angle_cos(self, other: Self) -> Option<T> {
        let cos = self.normalize()?.dot(other.normalize()?);
        Some(cos.clamp(-T::ONE, T::ONE))
    }

    /// 2つのベクトルが成す角を、0からπの範囲で返します。
    ///
    /// どちらかを正規化できないときは`None`です。
    #[doc(alias = "VRad")]
    pub fn angle(self, other: Self) -> Option<T> {
        let a = self.normalize()?;
        let b = other.normalize()?;
        // 余弦の逆関数は0とπの近くで誤差が大きいため、正弦と余弦の両方を使う。
        Some(a.cross(b).size().atan2(a.dot(b)))
    }

    /// X軸を中心に回転します。正の角度は、Z軸からY軸への向きです。
    ///
    /// DxLibの`VectorRotationX`と同じく、[`Matrix4::rotation_x`]とは回転の向きが逆です。
    #[doc(alias = "VectorRotationX")]
    pub fn rotate_x(self, angle: T) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self::new(
            self.x,
            self.z * sin + self.y * cos,
            self.z * cos - self.y * sin,
        )
    }

    /// Y軸を中心に回転します。正の角度は、X軸からZ軸への向きです。
    ///
    /// DxLibの`VectorRotationY`と同じく、[`Matrix4::rotation_y`]とは回転の向きが逆です。
    #[doc(alias = "VectorRotationY")]
    pub fn rotate_y(self, angle: T) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self::new(
            self.x * cos - self.z * sin,
            self.y,
            self.x * sin + self.z * cos,
        )
    }

    /// Z軸を中心に回転します。正の角度は、X軸からY軸への向きです。
    ///
    /// [`Matrix4::rotation_z`]と同じ向きです。
    #[doc(alias = "VectorRotationZ")]
    pub fn rotate_z(self, angle: T) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self::new(
            self.x * cos - self.y * sin,
            self.x * sin + self.y * cos,
            self.z,
        )
    }

    /// 原点を通る軸を中心に回転します。向きは[`Matrix4::rotation_axis`]と同じです。
    ///
    /// 軸の長さは結果に影響しません。軸を正規化できないときは`None`です。
    #[doc(alias = "VRotQ")]
    pub fn rotate_axis(self, axis: Self, angle: T) -> Option<Self> {
        Some(self.transform_sr(&Matrix4::rotation_axis(axis, angle)?))
    }

    /// 行列で座標変換します。平行移動を含み、変換後のW成分は無視します。
    ///
    /// 射影行列のようにW成分が1にならない変換には、[`Vector4::transform`]を使います。
    #[doc(alias = "VectorTransform")]
    #[doc(alias = "VTransform")]
    pub fn transform(self, matrix: &Matrix4<T>) -> Self {
        let m = &matrix.m;
        self.transform_sr(matrix) + Self::new(m[3][0], m[3][1], m[3][2])
    }

    /// 行列の拡大と回転の成分だけで変換します。平行移動は含みません。
    #[doc(alias = "VectorTransformSR")]
    #[doc(alias = "VTransformSR")]
    pub fn transform_sr(self, matrix: &Matrix4<T>) -> Self {
        let m = &matrix.m;
        let column = |i: usize| self.x * m[0][i] + self.y * m[1][i] + self.z * m[2][i];
        Self::new(column(0), column(1), column(2))
    }

    /// W成分を加えて、4要素のベクトルにします。
    pub const fn with_w(self, w: T) -> Vector4<T> {
        Vector4::new(self.x, self.y, self.z, w)
    }

    pub(crate) fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    pub(crate) fn divide(self, divisor: T) -> Self {
        Self::new(self.x / divisor, self.y / divisor, self.z / divisor)
    }

    fn largest_component(self) -> T {
        self.x.abs().max(self.y.abs()).max(self.z.abs())
    }
}

impl<T: Real> Vector4<T> {
    /// 行列で座標変換します。W成分も計算します。
    #[doc(alias = "VectorTransform4")]
    pub fn transform(self, matrix: &Matrix4<T>) -> Self {
        let m = &matrix.m;
        let column =
            |i: usize| self.x * m[0][i] + self.y * m[1][i] + self.z * m[2][i] + self.w * m[3][i];
        Self::new(column(0), column(1), column(2), column(3))
    }
}

/// 2乗の和が、あふれず、桁落ちするほど小さくもないかを返す。
fn is_accurate_square<T: Real>(square: T) -> bool {
    square.is_finite() && square >= T::MIN_POSITIVE / T::EPSILON
}

#[cfg(test)]
mod tests {
    use std::{
        f64::consts::{FRAC_PI_2, PI},
        mem::offset_of,
    };

    use super::*;
    use crate::math::test_util::{
        assert_near,
        assert_vector,
        matrix,
        real,
        test_both,
        vector,
        vector2,
        vector4,
    };

    /// 手計算しやすい、どの行と列も異なる行列。
    const MATRIX: [[f64; 4]; 4] = [
        [2.0, 1.0, 0.0, 3.0],
        [-1.0, 4.0, 2.0, 0.0],
        [0.0, 5.0, 1.0, -2.0],
        [3.0, 0.0, -1.0, 1.0],
    ];

    test_both! {
        fn 要素ごとの演算<T>() {
            let (a, b) = (vector2::<T>(1.0, 2.0), vector2(5.0, -7.0));
            assert_eq!(a + b, vector2(6.0, -5.0));
            assert_eq!(a - b, vector2(-4.0, 9.0));
            assert_eq!(a * real(3.0), vector2(3.0, 6.0));
            assert_eq!(-a, vector2(-1.0, -2.0));

            let (a, b) = (vector::<T>(1.0, 2.0, 3.0), vector(5.0, -7.0, 11.0));
            assert_eq!(a + b, vector(6.0, -5.0, 14.0));
            assert_eq!(a - b, vector(-4.0, 9.0, -8.0));
            assert_eq!(a * real(3.0), vector(3.0, 6.0, 9.0));
            assert_eq!(-a, vector(-1.0, -2.0, -3.0));
            assert_eq!(a.multiply(b), vector(5.0, -14.0, 33.0));

            let (a, b) = (vector4::<T>(1.0, 2.0, 3.0, 4.0), vector4(5.0, -7.0, 11.0, 0.5));
            assert_eq!(a + b, vector4(6.0, -5.0, 14.0, 4.5));
            assert_eq!(a - b, vector4(-4.0, 9.0, -8.0, 3.5));
            assert_eq!(a * real(3.0), vector4(3.0, 6.0, 9.0, 12.0));
            assert_eq!(-a, vector4(-1.0, -2.0, -3.0, -4.0));
        }

        fn 代入を伴う演算<T>() {
            let mut a = vector::<T>(1.0, 2.0, 3.0);
            a += vector(5.0, -7.0, 11.0);
            assert_eq!(a, vector(6.0, -5.0, 14.0));
            a -= vector(1.0, 2.0, 3.0);
            assert_eq!(a, vector(5.0, -7.0, 11.0));
            a *= real(2.0);
            assert_eq!(a, vector(10.0, -14.0, 22.0));
        }

        fn 内積と外積<T>() {
            let (a, b) = (vector::<T>(1.0, 2.0, 3.0), vector(5.0, -7.0, 11.0));
            assert_eq!(a.dot(b), real(24.0));
            assert_eq!(a.cross(b), vector(43.0, 4.0, -17.0));
            assert_eq!(b.cross(a), vector(-43.0, -4.0, 17.0));
            assert_eq!(a.cross(a), vector(0.0, 0.0, 0.0));
        }

        fn 長さ<T>() {
            let v = vector::<T>(2.0, -3.0, 6.0);
            assert_eq!(v.square_size(), real(49.0));
            assert_eq!(v.size(), real(7.0));
            assert_eq!(vector::<T>(0.0, 0.0, 0.0).size(), real(0.0));
            assert_eq!(vector::<T>(f64::NEG_INFINITY, 1.0, 0.0).size(), real(f64::INFINITY));
            assert!(vector::<T>(f64::NAN, 1.0, 0.0).size().to_f64().is_nan());
        }

        fn 正規化<T>() {
            assert_vector(
                vector::<T>(2.0, -3.0, 6.0).normalize().unwrap(),
                [2.0 / 7.0, -3.0 / 7.0, 6.0 / 7.0],
            );
        }

        fn 正規化できないベクトルはnone<T>() {
            for v in [
                vector::<T>(0.0, 0.0, 0.0),
                vector(-0.0, 0.0, -0.0),
                vector(f64::INFINITY, 0.0, 0.0),
                vector(0.0, f64::NEG_INFINITY, 1.0),
                vector(1.0, 1.0, f64::NAN),
                vector(f64::NAN, 0.0, 0.0),
            ] {
                assert_eq!(v.normalize(), None, "{v:?}");
            }
        }

        fn 角の余弦と角度<T>() {
            let x = vector::<T>(2.0, 0.0, 0.0);
            assert_near(x.angle_cos(vector(1.0, 1.0, 0.0)).unwrap(), 0.5_f64.sqrt());
            assert_near(x.angle(vector(1.0, 1.0, 0.0)).unwrap(), PI / 4.0);
            assert_near(x.angle(vector(0.0, 0.0, -3.0)).unwrap(), FRAC_PI_2);
            assert_near(x.angle(vector(-0.1, 0.0, 0.0)).unwrap(), PI);
            assert_eq!(x.angle(x), Some(real(0.0)));

            // 原典のVCosDとVRadDの結果。
            let (a, b) = (vector::<T>(1.0, 2.0, 3.0), vector(-2.0, 0.5, 4.0));
            assert_near(a.angle_cos(b).unwrap(), 0.6533052580081485);
            assert_near(a.angle(b).unwrap(), 0.8588543554571453);
        }

        fn 鈍角の余弦は負になる<T>() {
            let x = vector::<T>(1.0, 0.0, 0.0);
            assert_near(x.angle_cos(vector(-1.0, 1.0, 0.0)).unwrap(), -0.5_f64.sqrt());
            assert_eq!(x.angle_cos(-x), Some(real(-1.0)));
        }

        fn 角の余弦は範囲を外れない<T>() {
            for i in 1..200 {
                let v = vector::<T>(f64::from(i), 0.1 * f64::from(i * i), 1.7);
                let same = v.angle_cos(v).unwrap();
                let opposite = v.angle_cos(-v).unwrap();
                assert!(same <= real(1.0) && opposite >= real(-1.0), "{v:?}");
            }
        }

        fn 角度は0の近くでも正確<T>() {
            // 余弦では1に丸まる角度。1e-6の正接の逆関数は、f64の精度では1e-6 - 1e-18 / 3。
            let angle = vector::<T>(1.0, 0.0, 0.0)
                .angle(vector(1.0, 1e-6, 0.0))
                .unwrap()
                .to_f64();
            assert!((angle - 1e-6).abs() <= 1e-6 * 4.0 * T::EPSILON.to_f64() + 1e-18, "{angle}");
        }

        fn 角を求められなければnone<T>() {
            let (zero, x) = (vector::<T>(0.0, 0.0, 0.0), vector(1.0, 0.0, 0.0));
            assert_eq!(zero.angle_cos(x), None);
            assert_eq!(x.angle_cos(zero), None);
            assert_eq!(zero.angle(x), None);
            assert_eq!(x.angle(zero), None);
        }

        fn 座標軸を中心に回転する<T>() {
            // 原典のVectorRotationXD、VectorRotationYD、VectorRotationZDの結果。
            let (v, angle) = (vector::<T>(1.0, 2.0, 3.0), real(0.3));
            assert_vector(v.rotate_x(angle), [1.0, 2.7972335982352305, 2.274969054054139]);
            assert_vector(v.rotate_y(angle), [0.0687758691415874, 2.0, 3.1615296740381575]);
            assert_vector(v.rotate_z(angle), [0.3642960758029269, 2.2061931849125513, 3.0]);
        }

        fn 任意の軸を中心に回転する<T>() {
            let v = vector::<T>(1.0, 2.0, 3.0);
            // 原典のVRotQDの結果。
            let expected = [-0.6689781327848547, 3.06991402062367, 2.0317716810296145];
            assert_vector(v.rotate_axis(vector(-2.0, 0.5, 4.0), real(0.8)).unwrap(), expected);
            // 軸の長さは影響しない。
            assert_vector(v.rotate_axis(vector(-0.02, 0.005, 0.04), real(0.8)).unwrap(), expected);
            assert_eq!(v.rotate_axis(vector(0.0, 0.0, 0.0), real(0.8)), None);
        }

        fn 行列で変換する<T>() {
            let (v, m) = (vector::<T>(1.0, 2.0, 3.0), matrix(MATRIX));
            assert_eq!(v.transform(&m), vector(3.0, 24.0, 6.0));
            assert_eq!(v.transform_sr(&m), vector(0.0, 24.0, 7.0));
            assert_eq!(v.with_w(real(2.0)), vector4(1.0, 2.0, 3.0, 2.0));
            assert_eq!(v.with_w(real(2.0)).transform(&m), vector4(6.0, 24.0, 5.0, -1.0));
        }
    }

    #[test]
    fn 二乗が表せない長さでも計算できる() {
        for scale in [1e-44_f32, 1e-30, 1e-20, 1e-4, 1e20, 1e37] {
            let v = Vector::new(2.0, -3.0, 6.0) * scale;
            // 非正規化数の成分は丸められているため、期待値は実際の成分から求める。
            let exact = VectorD::from(v);
            let size = exact.square_size().sqrt();
            assert!(
                (f64::from(v.size()) - size).abs() <= size * 4e-7 + 1.5e-45,
                "{scale}"
            );
            let unit = v.normalize().unwrap();
            assert_vector(unit, [exact.x / size, exact.y / size, exact.z / size]);
        }
        for scale in [1e-300_f64, 1e-160, 1e160, 1e307] {
            let v = VectorD::new(2.0, -3.0, 6.0) * scale;
            assert!((v.size() / scale - 7.0).abs() < 1e-14, "{scale}");
            assert_vector(v.normalize().unwrap(), [2.0 / 7.0, -3.0 / 7.0, 6.0 / 7.0]);
        }
        // 長さがf32の範囲を超えるときは無限大になるが、向きは求まる。
        let v = Vector::new(f32::MAX, f32::MAX, 0.0);
        assert_eq!(v.size(), f32::INFINITY);
        let half = 0.5_f64.sqrt();
        assert_vector(v.normalize().unwrap(), [half, half, 0.0]);
        assert_eq!(
            Vector::new(0.0, f32::from_bits(1), 0.0).normalize(),
            Some(Vector::new(0.0, 1.0, 0.0))
        );
    }

    #[test]
    fn 二乗が表せない成分が1つだけでも計算できる() {
        for value in [1e-30_f32, -1e-30, 1e30, -1e30] {
            let sign = value.signum();
            for (v, unit) in [
                (Vector::new(value, 0.0, 0.0), Vector::new(sign, 0.0, 0.0)),
                (Vector::new(0.0, value, 0.0), Vector::new(0.0, sign, 0.0)),
                (Vector::new(0.0, 0.0, value), Vector::new(0.0, 0.0, sign)),
            ] {
                assert_eq!(v.size(), value.abs());
                assert_eq!(v.normalize(), Some(unit));
            }
        }
    }

    #[test]
    fn 精度を変換する() {
        let tenth = f64::from(0.1_f32);
        assert_ne!(tenth, 0.1);
        assert_eq!(
            VectorD::from(Vector::new(0.1, 2.0, 3.0)),
            VectorD::new(tenth, 2.0, 3.0)
        );
        assert_eq!(
            VectorD::new(0.1, 2.0, 3.0).to_f32(),
            Vector::new(0.1, 2.0, 3.0)
        );
        assert_eq!(
            VectorD::new(1e39, -1e39, 1e-50).to_f32(),
            Vector::new(f32::INFINITY, f32::NEG_INFINITY, 0.0)
        );
        assert_eq!(
            Double4::from(Float4::new(0.1, 2.0, 3.0, 4.0)),
            Double4::new(tenth, 2.0, 3.0, 4.0)
        );
        assert_eq!(
            Double4::new(0.1, 2.0, 3.0, 4.0).to_f32(),
            Float4::new(0.1, 2.0, 3.0, 4.0)
        );
        assert_eq!(
            Vector2::<f64>::from(Float2::new(0.1, 2.0)),
            Vector2::new(tenth, 2.0)
        );
        assert_eq!(
            Vector2::<f64>::new(0.1, 2.0).to_f32(),
            Float2::new(0.1, 2.0)
        );
    }

    #[test]
    fn 既定値は0() {
        assert_eq!(Vector::default(), Vector::new(0.0, 0.0, 0.0));
    }

    #[test]
    fn メモリ上の配置は原典の構造体と同じ() {
        assert_eq!([offset_of!(Float2, u), offset_of!(Float2, v)], [0, 4]);
        assert_eq!(
            [
                offset_of!(Vector, x),
                offset_of!(Vector, y),
                offset_of!(Vector, z)
            ],
            [0, 4, 8]
        );
        assert_eq!(
            [
                offset_of!(Float4, x),
                offset_of!(Float4, y),
                offset_of!(Float4, z),
                offset_of!(Float4, w),
            ],
            [0, 4, 8, 12]
        );
        assert_eq!(size_of::<Float2>(), 8);
        assert_eq!(size_of::<Vector>(), 12);
        assert_eq!(size_of::<VectorD>(), 24);
        assert_eq!(size_of::<Float4>(), 16);
        assert_eq!(size_of::<Double4>(), 32);
    }
}
