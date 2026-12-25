use super::{Matrix4, Real, Vector3};
use crate::Error;

/// ビュー行列、射影行列、ビューポート行列の作成です。
impl<T: Real> Matrix4<T> {
    /// 視点、注視点、上方向から、左手座標系のビュー行列を作ります。
    ///
    /// # Errors
    ///
    /// 視点と注視点が同じとき、上方向の長さが0のとき、上方向が視線と平行なとき、
    /// または値が有限でないときに[`Error::InvalidArgument`]を返します。
    /// 行列の要素が表せる範囲を超えるときは[`Error::NotRepresentable`]を返します。
    #[doc(alias = "CreateLookAtMatrix")]
    pub fn look_at(eye: Vector3<T>, target: Vector3<T>, up: Vector3<T>) -> Result<Self, Error> {
        Self::view(eye, target - eye, up)
    }

    /// 視点、注視点、上方向から、右手座標系のビュー行列を作ります。
    ///
    /// # Errors
    ///
    /// [`look_at`](Self::look_at)と同じです。
    #[doc(alias = "CreateLookAtMatrixRH")]
    pub fn look_at_rh(eye: Vector3<T>, target: Vector3<T>, up: Vector3<T>) -> Result<Self, Error> {
        Self::view(eye, eye - target, up)
    }

    /// `z_direction`をZ軸とするビュー行列を作る。
    fn view(eye: Vector3<T>, z_direction: Vector3<T>, up: Vector3<T>) -> Result<Self, Error> {
        if !eye.is_finite() {
            return Err(Error::invalid_argument("eye", "有限の値にしてください"));
        }
        let z_axis = z_direction.normalize().ok_or(Error::invalid_argument(
            "target",
            "視点と異なる有限の位置にしてください",
        ))?;
        let up = up.normalize().ok_or(Error::invalid_argument(
            "up",
            "長さが0でない有限のベクトルにしてください",
        ))?;
        let x_direction = up.cross(z_axis);
        // 正弦が丸め誤差の範囲にあるときは、平行と区別できない。
        if x_direction.size() <= T::EPSILON * T::from_f64(4.0) {
            return Err(Error::invalid_argument(
                "up",
                "視線と平行にしないでください",
            ));
        }
        // 平行に近いと、外積は誤差のためにZ軸と垂直にならない。Z軸との外積を取り直して垂直にする。
        let y_direction = z_axis.cross(x_direction);
        let y_axis = y_direction.divide(y_direction.size());
        let x_axis = y_axis.cross(z_axis);
        Self::to_axes(x_axis, y_axis, z_axis, eye)
            .finite()
            .ok_or(Error::NotRepresentable {
                value: "ビュー行列",
            })
    }

    /// 視点と角度から、左手座標系のビュー行列を作ります。
    ///
    /// 視線は、角度が両方0のときX軸の正の向きです。`horizontal`が正ならZ軸の正の側へ、
    /// `vertical`が正ならY軸の正の側へ向きます。
    #[doc(alias = "CreateLookAtMatrix2")]
    pub fn look_at_angles(eye: Vector3<T>, horizontal: T, vertical: T) -> Self {
        let (sin_h, cos_h) = horizontal.sin_cos();
        let (sin_v, cos_v) = vertical.sin_cos();
        let z_axis = Vector3::new(cos_v * cos_h, sin_v, cos_v * sin_h);
        let y_axis = Vector3::new(-sin_v * cos_h, cos_v, -sin_v * sin_h);
        let x_axis = Vector3::new(sin_h, T::ZERO, -cos_h);
        Self::to_axes(x_axis, y_axis, z_axis, eye)
    }

    /// 左手座標系の透視投影の行列を作ります。
    ///
    /// `fov`は縦方向の視野角、`near`と`far`は手前と奥のクリップ面までの距離です。
    /// `aspect`は画面の`高さ / 幅`です。奥行きは、`near`が0、`far`が1になります。
    ///
    /// DxLibと同じく、負の`fov`、0以下の`near`、`near`より小さい`far`も受け付けます。
    /// `near`が0の行列は、逆行列を持ちません。
    ///
    /// # Errors
    ///
    /// 次のどれかのときに[`Error::InvalidArgument`]を返します。
    ///
    /// - 値が有限でない
    /// - `fov`の半分の正弦の絶対値が0.0001より小さい
    /// - `near`と`far`の差が0.0001より小さい
    /// - `aspect`が0以下
    ///
    /// 行列の要素が表せる範囲を超えるときは[`Error::NotRepresentable`]を返します。
    #[doc(alias = "CreatePerspectiveFovMatrix")]
    pub fn perspective_fov(fov: T, near: T, far: T, aspect: T) -> Result<Self, Error> {
        Self::perspective(fov, near, far, aspect, T::ONE)
    }

    /// 右手座標系の透視投影の行列を作ります。
    ///
    /// 引数の意味は[`perspective_fov`](Self::perspective_fov)と同じです。視線はZ軸の負の向きです。
    ///
    /// # Errors
    ///
    /// [`perspective_fov`](Self::perspective_fov)と同じです。
    #[doc(alias = "CreatePerspectiveFovMatrixRH")]
    pub fn perspective_fov_rh(fov: T, near: T, far: T, aspect: T) -> Result<Self, Error> {
        Self::perspective(fov, near, far, aspect, -T::ONE)
    }

    /// 視線の向きがZ軸の`z_sign`の側にある透視投影の行列を作る。
    fn perspective(fov: T, near: T, far: T, aspect: T, z_sign: T) -> Result<Self, Error> {
        check_depth_range(near, far)?;
        check_aspect(aspect)?;
        let (sin, cos) = (fov / T::from_f64(2.0)).sin_cos();
        if !fov.is_finite() || sin.abs() < T::from_f64(MIN_DIFFERENCE) {
            return Err(Error::invalid_argument(
                "fov",
                "0や2πの倍数から離れた有限の角度にしてください",
            ));
        }
        let o = T::ZERO;
        let height = cos / sin;
        let depth = far / (far - near);
        Self::new([
            [aspect * height, o, o, o],
            [o, height, o, o],
            [o, o, depth * z_sign, z_sign],
            [o, o, -depth * near, o],
        ])
        .finite()
        .ok_or(PROJECTION_NOT_REPRESENTABLE)
    }

    /// 左手座標系の正射影の行列を作ります。
    ///
    /// `size`は映す範囲の高さです。幅は`size / aspect`になります。
    /// ほかの引数の意味は[`perspective_fov`](Self::perspective_fov)と同じです。
    ///
    /// # Errors
    ///
    /// 次のどれかのときに[`Error::InvalidArgument`]を返します。
    ///
    /// - 値が有限でない
    /// - `size`が0
    /// - `near`と`far`の差が0.0001より小さい
    /// - `aspect`が0以下
    ///
    /// 行列の要素が表せる範囲を超えるときは[`Error::NotRepresentable`]を返します。
    #[doc(alias = "CreateOrthoMatrix")]
    pub fn ortho(size: T, near: T, far: T, aspect: T) -> Result<Self, Error> {
        Self::orthographic(size, near, far, aspect, T::ONE)
    }

    /// 右手座標系の正射影の行列を作ります。
    ///
    /// 引数の意味は[`ortho`](Self::ortho)と同じです。視線はZ軸の負の向きです。
    ///
    /// # Errors
    ///
    /// [`ortho`](Self::ortho)と同じです。
    #[doc(alias = "CreateOrthoMatrixRH")]
    pub fn ortho_rh(size: T, near: T, far: T, aspect: T) -> Result<Self, Error> {
        Self::orthographic(size, near, far, aspect, -T::ONE)
    }

    /// 視線の向きがZ軸の`z_sign`の側にある正射影の行列を作る。
    fn orthographic(size: T, near: T, far: T, aspect: T, z_sign: T) -> Result<Self, Error> {
        check_depth_range(near, far)?;
        check_aspect(aspect)?;
        if !size.is_finite() || size == T::ZERO {
            return Err(Error::invalid_argument(
                "size",
                "0でない有限の値にしてください",
            ));
        }
        let o = T::ZERO;
        let height = T::from_f64(2.0) / size;
        let depth = far - near;
        Self::new([
            [height * aspect, o, o, o],
            [o, height, o, o],
            [o, o, z_sign / depth, o],
            [o, o, -near / depth, T::ONE],
        ])
        .finite()
        .ok_or(PROJECTION_NOT_REPRESENTABLE)
    }

    /// 射影後の座標を画面の座標に変換する、ビューポート行列を作ります。
    ///
    /// 射影後の原点が画面の`(center_x, center_y)`に移ります。画面のY座標は下向きです。
    #[doc(alias = "CreateViewportMatrix")]
    pub fn viewport(center_x: T, center_y: T, width: T, height: T) -> Self {
        let two = T::from_f64(2.0);
        let mut result = Self::scaling(Vector3::new(width / two, -height / two, T::ONE));
        result.m[3] = [center_x, center_y, T::ZERO, T::ONE];
        result
    }
}

/// クリップ面の距離の差と、視野角の半分の正弦に求める最小の大きさ。原典と同じ値。
const MIN_DIFFERENCE: f64 = 0.0001;

const PROJECTION_NOT_REPRESENTABLE: Error = Error::NotRepresentable {
    value: "射影行列"
};

fn check_depth_range<T: Real>(near: T, far: T) -> Result<(), Error> {
    if !near.is_finite() {
        return Err(Error::invalid_argument("near", "有限の値にしてください"));
    }
    if !(far - near).is_finite() || (far - near).abs() < T::from_f64(MIN_DIFFERENCE) {
        return Err(Error::invalid_argument(
            "far",
            "`near`との差が0.0001以上の有限の値にしてください",
        ));
    }
    Ok(())
}

fn check_aspect<T: Real>(aspect: T) -> Result<(), Error> {
    if aspect.is_finite() && aspect > T::ZERO {
        Ok(())
    } else {
        Err(Error::invalid_argument(
            "aspect",
            "正の有限の値にしてください",
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;
    use crate::math::test_util::{assert_matrix, matrix, real, test_both, vector, vector4};

    /// `InvalidArgument`の引数の名前を返す。
    fn invalid_name<T: Real>(result: Result<Matrix4<T>, Error>) -> &'static str {
        match result {
            Err(Error::InvalidArgument { name, .. }) => name,
            other => panic!("InvalidArgumentにならない: {other:?}"),
        }
    }

    test_both! {
        fn ビュー行列<T>() {
            let (eye, target, up) = (
                vector::<T>(4.0, 5.0, -6.0),
                vector(1.0, 2.0, 3.0),
                vector(0.1, 1.0, 0.2),
            );
            // 原典のCreateLookAtMatrixDの結果。
            let left = [
                [0.9519425876939672, 0.05381652929558319, -0.30151134457776363, 0.0],
                [-0.1487410293271824, 0.9417892626727061, -0.30151134457776363, 0.0],
                [0.2677338527889283, 0.3318685973227631, 0.9045340337332909, 0.0],
                [-1.457662087406387, -2.933000846609285, 8.140806303599618, 1.0],
            ];
            assert_matrix(Matrix4::look_at(eye, target, up).unwrap(), left);
            // 原典のCreateLookAtMatrixRHDの結果。
            let right = [
                [-0.9519425876939672, 0.05381652929558319, 0.30151134457776363, 0.0],
                [0.1487410293271824, 0.9417892626727061, 0.30151134457776363, 0.0],
                [-0.2677338527889283, 0.3318685973227631, -0.9045340337332909, 0.0],
                [1.457662087406387, -2.933000846609285, -8.140806303599618, 1.0],
            ];
            assert_matrix(Matrix4::look_at_rh(eye, target, up).unwrap(), right);
        }

        fn ビュー行列は大きさに影響されない<T>() {
            // 原典では、外積の2乗が桁あふれか桁落ちする大きさ。
            let origin = vector::<T>(0.0, 0.0, 0.0);
            for scale in [1e-30, 1e-6, 1e30] {
                let view = Matrix4::look_at(origin, vector(0.0, 0.0, scale), vector(0.0, scale, 0.0));
                assert_eq!(view, Ok(Matrix4::IDENTITY), "{scale}");
            }
        }

        fn ビュー行列を作れない引数<T>() {
            let (eye, up) = (vector::<T>(1.0, 2.0, 3.0), vector(0.0, 1.0, 0.0));
            let target = vector(4.0, 2.0, 3.0);
            for look_at in [Matrix4::look_at, Matrix4::look_at_rh] {
                assert!(look_at(eye, target, up).is_ok());
                assert_eq!(invalid_name(look_at(eye, eye, up)), "target");
                assert_eq!(invalid_name(look_at(eye, vector(f64::INFINITY, 0.0, 0.0), up)), "target");
                assert_eq!(invalid_name(look_at(vector(f64::NAN, 0.0, 0.0), target, up)), "eye");
                assert_eq!(invalid_name(look_at(eye, target, vector(0.0, 0.0, 0.0))), "up");
                assert_eq!(invalid_name(look_at(eye, target, vector(0.0, f64::NAN, 0.0))), "up");
                assert_eq!(invalid_name(look_at(eye, target, vector(5.0, 0.0, 0.0))), "up");
                assert_eq!(invalid_name(look_at(eye, target, vector(-5.0, 0.0, 0.0))), "up");
            }
        }

        fn 丸めで平行からずれた上方向も拒む<T>() {
            let eye = vector::<T>(0.0, 0.0, 0.0);
            for i in 1..100 {
                let i = f64::from(i);
                let target = vector(0.1 * i, 0.7, 0.3 / i);
                let up = target * real(1.0 / 3.0);
                assert_eq!(invalid_name(Matrix4::look_at(eye, target, up)), "up");
            }
        }

        fn わずかに傾いた上方向は受け付ける<T>() {
            let eye = vector::<T>(0.0, 0.0, 0.0);
            let view = Matrix4::look_at(eye, vector(0.0, 0.0, 1.0), vector(0.0, 1e-5, 1.0));
            assert_matrix(view.unwrap(), Matrix4::<f64>::IDENTITY.m);
        }

        fn 平行に近い上方向でも軸が垂直になる<T>() {
            let eye = vector::<T>(0.0, 0.0, 0.0);
            for i in 1..200 {
                let i = f64::from(i);
                let target = vector(0.1 * i, 0.7, 0.3 / i);
                // 上方向と視線のずれは、EPSILONの1000倍程度。
                let offset = vector(0.0, 0.0, 1000.0 * T::EPSILON.to_f64() * (1.0 + 0.1 * i));
                let view = Matrix4::look_at(eye, target, target + offset).unwrap();
                assert_matrix(view * view.transpose(), Matrix4::<f64>::IDENTITY.m);
            }
        }

        fn 角度で指定するビュー行列<T>() {
            // 原典のCreateLookAtMatrix2Dの結果。m[1][0]は、式の上では0になる。
            let expected = [
                [0.6442176872376911, -0.22602632124962294, 0.7306816499355123, 0.0],
                [0.0, 0.9553364891256061, 0.29552020666133944, 0.0],
                [-0.7648421872844884, -0.19037934406737259, 0.6154446635582734, 0.0],
                [-7.165923872657696, -5.014853225033774, -0.7076596516991058, 1.0],
            ];
            let eye = vector::<T>(4.0, 5.0, -6.0);
            assert_matrix(Matrix4::look_at_angles(eye, real(0.7), real(0.3)), expected);
        }

        fn 真上を向くビュー行列も作れる<T>() {
            let view = Matrix4::<T>::look_at_angles(vector(0.0, 0.0, 0.0), real(0.0), real(PI / 2.0));
            // 視線はY軸の正の向き、画面の上はX軸の負の向き、画面の右はZ軸の負の向き。
            let expected = [
                [0.0, -1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [-1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            assert_matrix(view, expected);
        }

        fn 透視投影<T>() {
            let (fov, near, far, aspect) = (real::<T>(1.0), real(0.5), real(100.0), real(0.75));
            // 原典のCreatePerspectiveFovMatrixDとCreatePerspectiveFovMatrixRHDの結果。
            let left = [
                [1.372865791284339, 0.0, 0.0, 0.0],
                [0.0, 1.830487721712452, 0.0, 0.0],
                [0.0, 0.0, 1.0050251256281406, 1.0],
                [0.0, 0.0, -0.5025125628140703, 0.0],
            ];
            assert_matrix(Matrix4::perspective_fov(fov, near, far, aspect).unwrap(), left);
            let right = [
                [1.372865791284339, 0.0, 0.0, 0.0],
                [0.0, 1.830487721712452, 0.0, 0.0],
                [0.0, 0.0, -1.0050251256281406, -1.0],
                [0.0, 0.0, -0.5025125628140703, 0.0],
            ];
            assert_matrix(Matrix4::perspective_fov_rh(fov, near, far, aspect).unwrap(), right);
        }

        fn 正射影<T>() {
            let (size, near, far, aspect) = (real::<T>(8.0), real(0.5), real(100.5), real(0.5));
            // 高さ8、幅16の範囲を映す。原典のCreateOrthoMatrixDなどの結果とも一致する。
            let left = [
                [0.125, 0.0, 0.0, 0.0],
                [0.0, 0.25, 0.0, 0.0],
                [0.0, 0.0, 0.01, 0.0],
                [0.0, 0.0, -0.005, 1.0],
            ];
            assert_matrix(Matrix4::ortho(size, near, far, aspect).unwrap(), left);
            let mut right = left;
            right[2][2] = -0.01;
            assert_matrix(Matrix4::ortho_rh(size, near, far, aspect).unwrap(), right);
        }

        fn 負の値と逆順のクリップ面を受け付ける<T>() {
            // 原典と同じ式で計算する。視野角が負なら、縦と横が反転する。
            let height = -(0.5_f64.cos() / 0.5_f64.sin());
            let m = Matrix4::<T>::perspective_fov(real(-1.0), real(10.0), real(1.0), real(0.5)).unwrap();
            assert_matrix(
                m,
                [
                    [0.5 * height, 0.0, 0.0, 0.0],
                    [0.0, height, 0.0, 0.0],
                    [0.0, 0.0, -1.0 / 9.0, 1.0],
                    [0.0, 0.0, 10.0 / 9.0, 0.0],
                ],
            );
            let m = Matrix4::<T>::ortho(real(-8.0), real(10.0), real(1.0), real(0.5)).unwrap();
            assert_matrix(
                m,
                [
                    [-0.125, 0.0, 0.0, 0.0],
                    [0.0, -0.25, 0.0, 0.0],
                    [0.0, 0.0, -1.0 / 9.0, 0.0],
                    [0.0, 0.0, 10.0 / 9.0, 1.0],
                ],
            );
            // 差がちょうど境界の値なら受け付ける。
            assert!(Matrix4::<T>::ortho(real(1.0), real(0.0), real(0.0001), real(1.0)).is_ok());
        }

        fn 射影行列を作れない引数<T>() {
            let nan = real::<T>(f64::NAN);
            let infinity = real(f64::INFINITY);
            let r = real::<T>;
            for perspective in [Matrix4::perspective_fov, Matrix4::perspective_fov_rh] {
                let name = |fov, near, far, aspect| invalid_name(perspective(fov, near, far, aspect));
                for fov in [r(0.0), r(0.00019), r(2.0 * PI), nan, infinity] {
                    assert_eq!(name(fov, r(1.0), r(10.0), r(1.0)), "fov");
                }
                for near in [nan, infinity] {
                    assert_eq!(name(r(1.0), near, r(10.0), r(1.0)), "near");
                }
                for far in [r(1.0), r(1.00009), r(0.99991), nan, infinity] {
                    assert_eq!(name(r(1.0), r(1.0), far, r(1.0)), "far");
                }
                for aspect in [r(0.0), r(-1.0), nan, infinity] {
                    assert_eq!(name(r(1.0), r(1.0), r(10.0), aspect), "aspect");
                }
                assert!(perspective(r(0.00021), r(1.0), r(1.00011), r(1.0)).is_ok());
            }
            for ortho in [Matrix4::ortho, Matrix4::ortho_rh] {
                let name = |size, near, far, aspect| invalid_name(ortho(size, near, far, aspect));
                for size in [r(0.0), nan, infinity] {
                    assert_eq!(name(size, r(1.0), r(10.0), r(1.0)), "size");
                }
                assert_eq!(name(r(1.0), nan, r(10.0), r(1.0)), "near");
                for far in [r(1.0), r(1.00009), r(0.99991), nan, infinity] {
                    assert_eq!(name(r(1.0), r(1.0), far, r(1.0)), "far");
                }
                for aspect in [r(0.0), r(-1.0), nan] {
                    assert_eq!(name(r(1.0), r(1.0), r(10.0), aspect), "aspect");
                }
                assert!(ortho(r(1.0), r(1.0), r(1.00011), r(1.0)).is_ok());
            }
        }

        fn ビューポート行列<T>() {
            let m = Matrix4::<T>::viewport(real(320.0), real(240.0), real(640.0), real(480.0));
            assert_eq!(
                m,
                matrix([
                    [320.0, 0.0, 0.0, 0.0],
                    [0.0, -240.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [320.0, 240.0, 0.0, 1.0],
                ])
            );
            // 射影後の左上は、画面の原点に移る。
            assert_eq!(vector::<T>(-1.0, 1.0, 0.5).transform(&m), vector(0.0, 0.0, 0.5));
        }

        fn クリップ面の奥行きは0と1になる<T>() {
            let projection = |rh: bool| {
                let make = if rh { Matrix4::<T>::perspective_fov_rh } else { Matrix4::perspective_fov };
                make(real(1.0), real(2.0), real(4.0), real(1.0)).unwrap()
            };
            // 奥行きは2 * z - 4、W成分はzになる。値は2の累乗の和なので丸めがない。
            for (rh, sign) in [(false, 1.0), (true, -1.0)] {
                let m = projection(rh);
                let near = vector4::<T>(0.0, 0.0, 2.0 * sign, 1.0).transform(&m);
                assert_eq!((near.z, near.w), (real(0.0), real(2.0)));
                let far = vector4::<T>(0.0, 0.0, 4.0 * sign, 1.0).transform(&m);
                assert_eq!((far.z, far.w), (real(4.0), real(4.0)));
            }
        }
    }

    #[test]
    fn 要素が表せない行列はエラー() {
        let projection = Err(Error::NotRepresentable {
            value: "射影行列"
        });
        assert_eq!(Matrix4::ortho(1e-39_f32, 0.0, 1.0, 1.0), projection);
        assert_eq!(
            Matrix4::perspective_fov(0.01_f32, 0.1, 1.0, 3e38),
            projection
        );
        let view = Matrix4::look_at(
            Vector3::new(3e38_f32, 3e38, 0.0),
            Vector3::new(2e38, 2e38, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        );
        assert_eq!(
            view,
            Err(Error::NotRepresentable {
                value: "ビュー行列"
            })
        );
    }

    #[test]
    fn 差があふれるクリップ面はエラー() {
        let (near, far) = (-f32::MAX, f32::MAX);
        assert_eq!(
            invalid_name(Matrix4::perspective_fov(1.0, near, far, 1.0)),
            "far"
        );
        assert_eq!(invalid_name(Matrix4::ortho(1.0, near, far, 1.0)), "far");
    }
}
