use std::ops::Mul;

use super::{Real, Vector3};

/// 回転を表すクォータニオン`w + xi + yj + zk`です。
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct Quat<T> {
    /// `i`の係数。
    pub x: T,
    /// `j`の係数。
    pub y: T,
    /// `k`の係数。
    pub z: T,
    /// 実部。
    pub w: T,
}

/// `f32`のクォータニオンです。
pub type Quaternion = Quat<f32>;
/// `f64`のクォータニオンです。
pub type QuaternionD = Quat<f64>;

impl<T> Quat<T> {
    /// 各要素の値からクォータニオンを作ります。実部`w`は最後です。
    pub const fn new(x: T, y: T, z: T, w: T) -> Self {
        Self { x, y, z, w }
    }
}

impl<T: Real> Quat<T> {
    /// 回転しないことを表すクォータニオンです。
    pub const IDENTITY: Self = Self::new(T::ZERO, T::ZERO, T::ZERO, T::ONE);

    /// 原点を通る軸を中心とする回転を表すクォータニオンを作ります。
    ///
    /// 軸の長さは結果に影響しません。軸を正規化できないときは`None`です。
    #[doc(alias = "QTRot")]
    pub fn rotation(axis: Vector3<T>, angle: T) -> Option<Self> {
        let (sin, cos) = (angle / T::from_f64(2.0)).sin_cos();
        let axis = axis.normalize()? * sin;
        Some(Self::new(axis.x, axis.y, axis.z, cos))
    }

    /// 共役クォータニオンを返します。
    ///
    /// 長さが1なら、逆の回転を表します。
    #[doc(alias = "QTConj")]
    pub fn conjugate(self) -> Self {
        Self::new(-self.x, -self.y, -self.z, self.w)
    }
}

/// 回転しないことを表すクォータニオンです。
impl<T: Real> Default for Quat<T> {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// クォータニオンの積です。
///
/// `a * b`は、ハミルトン積`ab`です。回転としては、`b`、`a`の順に適用します。
impl<T: Real> Mul for Quat<T> {
    type Output = Self;

    fn mul(self, other: Self) -> Self {
        let (a, b) = (self, other);
        Self::new(
            a.w * b.x + a.x * b.w + (a.y * b.z - a.z * b.y),
            a.w * b.y + a.y * b.w + (a.z * b.x - a.x * b.z),
            a.w * b.z + a.z * b.w + (a.x * b.y - a.y * b.x),
            a.w * b.w - (a.x * b.x + a.y * b.y + a.z * b.z),
        )
    }
}

impl From<Quat<f32>> for Quat<f64> {
    fn from(value: Quat<f32>) -> Self {
        Self::new(
            value.x.into(),
            value.y.into(),
            value.z.into(),
            value.w.into(),
        )
    }
}

impl Quat<f64> {
    /// `f32`のクォータニオンに変換します。
    ///
    /// 各要素を最も近い`f32`に丸めます。`f32`の範囲を超える値は無限大になります。
    pub const fn to_f32(self) -> Quat<f32> {
        Quat::new(self.x as f32, self.y as f32, self.z as f32, self.w as f32)
    }
}

#[cfg(test)]
mod tests {
    use std::mem::offset_of;

    use super::*;
    use crate::math::test_util::{assert_quat, assert_vector, quat, real, test_both, vector};

    test_both! {
        fn 軸と角度から作る<T>() {
            // 原典のQTRotDの結果。
            let rotation = Quat::<T>::rotation(vector(-2.0, 0.5, 4.0), real(0.8)).unwrap();
            assert_quat(
                rotation,
                [
                    -0.17307481880384468,
                    0.04326870470096117,
                    0.34614963760768935,
                    0.9210609940028851,
                ],
            );
        }

        fn 軸を正規化できなければnone<T>() {
            assert_eq!(Quat::<T>::rotation(vector(0.0, 0.0, 0.0), real(1.0)), None);
            assert_eq!(Quat::<T>::rotation(vector(f64::NAN, 0.0, 1.0), real(1.0)), None);
        }

        fn 単位元を掛けても変わらない<T>() {
            let q = quat::<T>(1.0, 2.0, 3.0, 4.0);
            assert_eq!(Quat::<T>::default(), quat(0.0, 0.0, 0.0, 1.0));
            assert_eq!(q * Quat::IDENTITY, q);
            assert_eq!(Quat::IDENTITY * q, q);
        }

        fn 積は虚数単位の規則に従う<T>() {
            let i = quat::<T>(1.0, 0.0, 0.0, 0.0);
            let j = quat::<T>(0.0, 1.0, 0.0, 0.0);
            let k = quat::<T>(0.0, 0.0, 1.0, 0.0);
            assert_eq!(i * j, k);
            assert_eq!(j * k, i);
            assert_eq!(k * i, j);
            assert_eq!(j * i, quat(0.0, 0.0, -1.0, 0.0));
            assert_eq!(i * i, quat(0.0, 0.0, 0.0, -1.0));
            // 手計算の値。原典のQTCrossDの結果とも一致する。
            assert_eq!(
                quat::<T>(1.0, 2.0, 3.0, 4.0) * quat(-2.0, 0.5, 5.0, -1.0),
                quat(-0.5, -11.0, 21.5, -18.0)
            );
        }

        fn 共役は虚部の符号だけを変える<T>() {
            assert_eq!(
                quat::<T>(1.0, -2.0, 3.0, 4.0).conjugate(),
                quat(-1.0, 2.0, -3.0, 4.0)
            );
        }

        fn 共役で挟むと軸の回転と一致する<T>() {
            let axis = vector::<T>(-2.0, 0.5, 4.0);
            let q = Quat::rotation(axis, real(0.8)).unwrap();
            let rotated = q * quat(1.0, 2.0, 3.0, 0.0) * q.conjugate();
            // 原典のVRotQDの結果。
            assert_vector(
                Vector3::new(rotated.x, rotated.y, rotated.z),
                [-0.6689781327848547, 3.06991402062367, 2.0317716810296145],
            );
        }
    }

    #[test]
    fn メモリ上の配置は原典の構造体と同じ() {
        assert_eq!(size_of::<Quaternion>(), 16);
        assert_eq!(size_of::<QuaternionD>(), 32);
        assert_eq!(
            [
                offset_of!(Quaternion, x),
                offset_of!(Quaternion, y),
                offset_of!(Quaternion, z),
                offset_of!(Quaternion, w),
            ],
            [0, 4, 8, 12]
        );
    }

    #[test]
    fn 精度を変換する() {
        let single = Quaternion::new(0.1, -2.0, 3.0, 4.0);
        let double = QuaternionD::from(single);
        assert_eq!(double, QuaternionD::new(f64::from(0.1_f32), -2.0, 3.0, 4.0));
        assert_eq!(QuaternionD::new(0.1, -2.0, 3.0, 4.0).to_f32(), single);
    }
}
