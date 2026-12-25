use super::{Matrix4, Real, Vector3};

/// 3つの座標軸を中心に回転する順序です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RotationOrder {
    /// X軸、Y軸、Z軸の順。
    Xyz,
    /// X軸、Z軸、Y軸の順。
    Xzy,
    /// Y軸、X軸、Z軸の順。
    Yxz,
    /// Y軸、Z軸、X軸の順。
    Yzx,
    /// Z軸、X軸、Y軸の順。
    Zxy,
    /// Z軸、Y軸、X軸の順。
    Zyx,
}

impl RotationOrder {
    /// 回転する軸の番号を、順に返します。X軸が0、Y軸が1、Z軸が2です。
    pub const fn axes(self) -> [usize; 3] {
        match self {
            Self::Xyz => [0, 1, 2],
            Self::Xzy => [0, 2, 1],
            Self::Yxz => [1, 0, 2],
            Self::Yzx => [1, 2, 0],
            Self::Zxy => [2, 0, 1],
            Self::Zyx => [2, 1, 0],
        }
    }

    /// X、Y、Zを巡回した順序かを返す。
    const fn is_cyclic(self) -> bool {
        matches!(self, Self::Xyz | Self::Yzx | Self::Zxy)
    }
}

/// 行列から取り出した、各軸の回転の角度です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EulerAngles<T> {
    /// X軸の回転の角度。
    pub x: T,
    /// Y軸の回転の角度。
    pub y: T,
    /// Z軸の回転の角度。
    pub z: T,
    /// ジンバルロックが起きているか。
    ///
    /// `true`のときは、最初と最後の軸の角度を1つに決められません。
    /// 最初の軸の角度を0とし、残りの2つで行列の回転を表します。
    pub gimbal_lock: bool,
}

impl<T: Real> Matrix4<T> {
    /// 各軸の回転を、指定した順に合成した行列を作ります。
    ///
    /// ```
    /// use dxrust_core::math::{MatrixD, RotationOrder};
    ///
    /// let matrix = MatrixD::rotation_euler(RotationOrder::Zxy, 0.1, 0.2, 0.3);
    /// let angles = matrix.euler_angles(RotationOrder::Zxy);
    /// assert!(!angles.gimbal_lock);
    /// assert!((angles.y - 0.2).abs() < 1e-15);
    /// ```
    #[doc(alias = "CreateRotationXYZMatrix")]
    #[doc(alias = "CreateRotationXZYMatrix")]
    #[doc(alias = "CreateRotationYXZMatrix")]
    #[doc(alias = "CreateRotationYZXMatrix")]
    #[doc(alias = "CreateRotationZXYMatrix")]
    #[doc(alias = "CreateRotationZYXMatrix")]
    pub fn rotation_euler(order: RotationOrder, x: T, y: T, z: T) -> Self {
        let rotations = [
            Self::rotation_x(x),
            Self::rotation_y(y),
            Self::rotation_z(z),
        ];
        let [first, second, third] = order.axes();
        rotations[first] * rotations[second] * rotations[third]
    }

    /// 指定した順に合成した回転とみなして、各軸の角度を取り出します。
    ///
    /// 2番目の軸の角度は-π/2からπ/2まで、ほかの角度は-πからπまでの範囲です。
    /// 平行移動の成分は無視します。全体を同じ正の倍率で拡大した行列でも、角度は変わりません。
    #[doc(alias = "GetMatrixXYZRotation")]
    #[doc(alias = "GetMatrixXZYRotation")]
    #[doc(alias = "GetMatrixYXZRotation")]
    #[doc(alias = "GetMatrixYZXRotation")]
    #[doc(alias = "GetMatrixZXYRotation")]
    #[doc(alias = "GetMatrixZYXRotation")]
    pub fn euler_angles(&self, order: RotationOrder) -> EulerAngles<T> {
        let m = &self.m;
        let [i, j, k] = order.axes();
        let sign = if order.is_cyclic() { T::ONE } else { -T::ONE };

        let sin_second = -sign * m[i][k];
        let cos_second = Vector3::new(m[i][i], m[i][j], T::ZERO).size();
        // 余弦が小さいほど、最初と最後の角度の誤差は大きくなる。
        // この境界で、角度の誤差と、0とみなした余弦の大きさが釣り合う。
        let gimbal_lock = cos_second <= T::EPSILON.sqrt() * sin_second.abs();

        let mut angles = [T::ZERO; 3];
        angles[j] = sin_second.atan2(cos_second);
        if gimbal_lock {
            angles[k] = (-sign * m[j][i]).atan2(m[j][j]);
        } else {
            angles[i] = (sign * m[j][k]).atan2(m[k][k]);
            angles[k] = (sign * m[i][j]).atan2(m[i][i]);
        }
        let [x, y, z] = angles;
        EulerAngles {
            x,
            y,
            z,
            gimbal_lock,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use super::*;
    use crate::math::{
        MatrixD,
        test_util::{assert_matrix, assert_near, real, test_both, vector},
    };

    /// X軸に0.3、Y軸に-0.5、Z軸に0.7回転する、原典の`CreateRotation…MatrixD`の結果。
    const ROTATIONS: [(RotationOrder, [[f64; 3]; 3]); 6] = [
        (
            RotationOrder::Xyz,
            [
                [0.6712121661589577, 0.5653542083811438, 0.479425538604203],
                [-0.7238074543621006, 0.6394089303668974, 0.2593433800522308],
                [
                    -0.15992809950116813,
                    -0.5210862105571308,
                    0.8383866435942036,
                ],
            ],
        ),
        (
            RotationOrder::Xzy,
            [
                [0.6712121661589577, 0.644217687237691, 0.3666848775860826],
                [
                    -0.6817834387942662,
                    0.7306816499355124,
                    -0.035716509255276974,
                ],
                [
                    -0.2909391183496383,
                    -0.22602632124962302,
                    0.9296593631628186,
                ],
            ],
        ),
        (
            RotationOrder::Yxz,
            [
                [0.7624848857275728, 0.45699141757731665, 0.45801271084729195],
                [-0.6154446635582734, 0.7306816499355124, 0.29552020666133955],
                [
                    -0.19961128508842893,
                    -0.5072111697391846,
                    0.8383866435942036,
                ],
            ],
        ),
        (
            RotationOrder::Yzx,
            [
                [0.6712121661589577, 0.39842357030019016, 0.6250863033449456],
                [-0.644217687237691, 0.7306816499355124, 0.22602632124962302],
                [-0.3666848775860826, -0.5544032693597385, 0.7471139240255885],
            ],
        ),
        (
            RotationOrder::Zxy,
            [
                [0.5799394465903427, 0.6154446635582734, 0.5337584700837362],
                [-0.673716999184971, 0.7306816499355124, -0.11049765362538344],
                [
                    -0.45801271084729195,
                    -0.29552020666133955,
                    0.8383866435942036,
                ],
            ],
        ),
        (
            RotationOrder::Zyx,
            [
                [0.6712121661589577, 0.5070818727544463, 0.5406867876359134],
                [
                    -0.5653542083811438,
                    0.8219543695041275,
                    -0.06903356805788474,
                ],
                [-0.479425538604203, -0.2593433800522308, 0.8383866435942036],
            ],
        ),
    ];

    /// 順序、回転の角度、ジンバルロックのときに原典の`GetMatrix…RotationD`が返す角度。
    const GIMBAL_LOCKS: [(RotationOrder, [f64; 3], [f64; 3]); 12] = [
        (
            RotationOrder::Xyz,
            [0.3, FRAC_PI_2, 0.7],
            [0.0, FRAC_PI_2, 0.4],
        ),
        (
            RotationOrder::Xyz,
            [0.3, -FRAC_PI_2, 0.7],
            [0.0, -FRAC_PI_2, 1.0],
        ),
        (
            RotationOrder::Xzy,
            [0.3, 0.7, FRAC_PI_2],
            [0.0, 1.0, FRAC_PI_2],
        ),
        (
            RotationOrder::Xzy,
            [0.3, 0.7, -FRAC_PI_2],
            [0.0, 0.4, -FRAC_PI_2],
        ),
        (
            RotationOrder::Yxz,
            [FRAC_PI_2, 0.3, 0.7],
            [FRAC_PI_2, 0.0, 1.0],
        ),
        (
            RotationOrder::Yxz,
            [-FRAC_PI_2, 0.3, 0.7],
            [-FRAC_PI_2, 0.0, 0.4],
        ),
        (
            RotationOrder::Yzx,
            [0.3, 0.7, FRAC_PI_2],
            [-0.4, 0.0, FRAC_PI_2],
        ),
        (
            RotationOrder::Yzx,
            [0.3, 0.7, -FRAC_PI_2],
            [1.0, 0.0, -FRAC_PI_2],
        ),
        (
            RotationOrder::Zxy,
            [FRAC_PI_2, 0.3, 0.7],
            [FRAC_PI_2, -0.4, 0.0],
        ),
        (
            RotationOrder::Zxy,
            [-FRAC_PI_2, 0.3, 0.7],
            [-FRAC_PI_2, 1.0, 0.0],
        ),
        (
            RotationOrder::Zyx,
            [0.3, FRAC_PI_2, 0.7],
            [1.0, FRAC_PI_2, 0.0],
        ),
        (
            RotationOrder::Zyx,
            [0.3, -FRAC_PI_2, 0.7],
            [-0.4, -FRAC_PI_2, 0.0],
        ),
    ];

    fn compose<T: Real>(order: RotationOrder, [x, y, z]: [f64; 3]) -> Matrix4<T> {
        Matrix4::rotation_euler(order, real(x), real(y), real(z))
    }

    fn rows(m: &[[f64; 3]; 3]) -> [[f64; 4]; 4] {
        let [a, b, c] = *m;
        [
            [a[0], a[1], a[2], 0.0],
            [b[0], b[1], b[2], 0.0],
            [c[0], c[1], c[2], 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
    }

    test_both! {
        fn 順序ごとに合成する<T>() {
            for (order, expected) in &ROTATIONS {
                assert_matrix(compose::<T>(*order, [0.3, -0.5, 0.7]), rows(expected));
            }
        }

        fn 角度を取り出す<T>() {
            for (order, elements) in &ROTATIONS {
                let source = Matrix4::<T>::new(rows(elements).map(|row| row.map(real)));
                // 平行移動と全体の拡大は、結果に影響しない。
                let moved = source
                    * Matrix4::scaling(vector(2.5, 2.5, 2.5))
                    * Matrix4::translation(vector(5.0, 6.0, 7.0));
                for m in [source, moved] {
                    let angles = m.euler_angles(*order);
                    assert!(!angles.gimbal_lock, "{order:?}");
                    assert_near(angles.x, 0.3);
                    assert_near(angles.y, -0.5);
                    assert_near(angles.z, 0.7);
                }
            }
        }

        fn 拡大の倍率によらず角度を取り出す<T>() {
            // f32では、要素の2乗が表せない倍率を含む。
            for scale in [1e-30, 1e-22, 1e-6, 1e6, 1e20, 1e30] {
                let scaling = Matrix4::scaling(vector::<T>(scale, scale, scale));
                for (order, _) in &ROTATIONS {
                    let m = compose::<T>(*order, [0.3, -0.5, 0.7]) * scaling;
                    let angles = m.euler_angles(*order);
                    assert!(!angles.gimbal_lock, "{order:?} {scale}");
                    assert_near(angles.x, 0.3);
                    assert_near(angles.y, -0.5);
                    assert_near(angles.z, 0.7);
                }
                for (order, source, expected) in GIMBAL_LOCKS {
                    let angles = (compose::<T>(order, source) * scaling).euler_angles(order);
                    assert!(angles.gimbal_lock, "{order:?} {scale}");
                    assert_near(angles.x, expected[0]);
                    assert_near(angles.y, expected[1]);
                    assert_near(angles.z, expected[2]);
                }
            }
        }

        fn 直角を超える角度を取り出す<T>() {
            // 最初と最後の角度は、-πからπまでのすべての象限から正しく選ぶ。
            for (order, _) in &ROTATIONS {
                let [first, second, third] = order.axes();
                for (a, c) in [(2.5, -2.0), (-2.5, 2.0), (-1.0, -3.0), (1.0, 3.0)] {
                    let mut expected = [0.0; 3];
                    expected[first] = a;
                    expected[second] = 0.4;
                    expected[third] = c;
                    let angles = compose::<T>(*order, expected).euler_angles(*order);
                    assert!(!angles.gimbal_lock);
                    assert_near(angles.x, expected[0]);
                    assert_near(angles.y, expected[1]);
                    assert_near(angles.z, expected[2]);
                }
            }
        }

        fn 最後の角度が直角でも取り出せる<T>() {
            // 原典は、このとき別の式を使う。
            for (order, _) in &ROTATIONS {
                let [first, second, third] = order.axes();
                let mut expected = [0.0; 3];
                expected[first] = FRAC_PI_2;
                expected[second] = -0.4;
                expected[third] = -FRAC_PI_2;
                let angles = compose::<T>(*order, expected).euler_angles(*order);
                assert!(!angles.gimbal_lock);
                assert_near(angles.x, expected[0]);
                assert_near(angles.y, expected[1]);
                assert_near(angles.z, expected[2]);
            }
        }

        fn ジンバルロックを検出する<T>() {
            for (order, source, expected) in GIMBAL_LOCKS {
                let angles = compose::<T>(order, source).euler_angles(order);
                assert!(angles.gimbal_lock, "{order:?} {source:?}");
                assert_near(angles.x, expected[0]);
                assert_near(angles.y, expected[1]);
                assert_near(angles.z, expected[2]);
            }
        }

        fn ジンバルロックの近くでも回転を復元できる<T>() {
            // 角度の誤差と、余弦を0とみなす誤差の上限は、どちらもEPSILONの平方根の程度。
            let limit = 4.0 * T::EPSILON.sqrt().to_f64();
            for (order, _) in &ROTATIONS {
                for offset in [1e-9, 1e-7, 1e-5, 1e-4, 3e-4, 4e-4, 1e-3, 1e-2] {
                    let mut angles = [0.3; 3];
                    angles[order.axes()[1]] = FRAC_PI_2 - offset;
                    let source = compose::<T>(*order, angles);
                    let result = source.euler_angles(*order);
                    let restored = Matrix4::rotation_euler(*order, result.x, result.y, result.z);
                    for (a, b) in source.m.iter().flatten().zip(restored.m.iter().flatten()) {
                        assert!((*a - *b).abs().to_f64() <= limit, "{order:?} {offset}");
                    }
                }
            }
        }
    }

    #[test]
    fn ジンバルロックの境界は精度で決まる() {
        // f64のEPSILONの平方根は約1.5e-8。
        let near = compose::<f64>(RotationOrder::Xyz, [0.3, FRAC_PI_2 - 1e-7, 0.7]);
        assert!(!near.euler_angles(RotationOrder::Xyz).gimbal_lock);
        for scale in [1e-6, 1e6, 1e-200, 1e200] {
            let scaled = near * Matrix4::scaling(vector(scale, scale, scale));
            assert!(
                !scaled.euler_angles(RotationOrder::Xyz).gimbal_lock,
                "{scale}"
            );
        }
        let locked = compose::<f64>(RotationOrder::Xyz, [0.3, FRAC_PI_2 - 1e-9, 0.7]);
        assert!(locked.euler_angles(RotationOrder::Xyz).gimbal_lock);
        assert!(
            !MatrixD::IDENTITY
                .euler_angles(RotationOrder::Xyz)
                .gimbal_lock
        );
    }
}
