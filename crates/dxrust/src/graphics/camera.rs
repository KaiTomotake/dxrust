//! カメラの位置、向き、射影と、視界の判定。

use std::f64::consts::{FRAC_PI_2, PI};

use dxrust_core::{
    Error as CoreError,
    math::{MatrixD, Real, Vector3, VectorD},
};

use super::transform::{check_matrix, to_f64};
use crate::{Dx, Error};

/// カメラの視界の、どの面の外側にあるかを表します。[`Dx::check_camera_view_clip_dir`]が返します。
///
/// 左右と上下は、描く範囲([`Dx::draw_area`])に対する位置です。
/// 角の近くや視点の後ろでは、複数が`true`になります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct CameraClip {
    /// 描く範囲の左の外側です。`DX_CAMERACLIP_LEFT`に当たります。
    pub left: bool,
    /// 描く範囲の右の外側です。`DX_CAMERACLIP_RIGHT`に当たります。
    pub right: bool,
    /// 描く範囲の下の外側です。`DX_CAMERACLIP_BOTTOM`に当たります。
    pub bottom: bool,
    /// 描く範囲の上の外側です。`DX_CAMERACLIP_TOP`に当たります。
    pub top: bool,
    /// 手前のクリップ面より手前です。`DX_CAMERACLIP_BACK`に当たります。
    pub back: bool,
    /// 奥のクリップ面より奥です。`DX_CAMERACLIP_FRONT`に当たります。
    pub front: bool,
}

impl CameraClip {
    pub(super) const ALL: Self = Self {
        left: true,
        right: true,
        bottom: true,
        top: true,
        back: true,
        front: true,
    };

    /// 視界の外にあるかを返します。
    pub fn is_clipped(self) -> bool {
        self.left || self.right || self.bottom || self.top || self.back || self.front
    }

    /// 両方が外側にある面だけを残す。
    pub(super) fn intersection(self, other: Self) -> Self {
        Self {
            left: self.left && other.left,
            right: self.right && other.right,
            bottom: self.bottom && other.bottom,
            top: self.top && other.top,
            back: self.back && other.back,
            front: self.front && other.front,
        }
    }
}

/// カメラの位置と向き。原典の`GSYS.Camera`に当たる。
#[derive(Debug, Clone, Copy)]
pub(super) struct Camera {
    position: VectorD,
    target: VectorD,
    /// 画面の右、上、奥を向く、長さ1のベクトル。
    pub(super) right: VectorD,
    up: VectorD,
    front: VectorD,
    angles: Angles,
    pub(super) view: MatrixD,
    pub(super) inverse_view: MatrixD,
}

/// カメラの向きを表す角度。
#[derive(Debug, Clone, Copy)]
struct Angles {
    vertical: f64,
    horizontal: f64,
    twist: f64,
}

/// 正面のXZ成分がこれより小さければ、真上か真下を向いているとみなす。原典と同じ値。
const MIN_HORIZONTAL: f64 = 0.00000001;

/// ビュー行列の4列目を(0, 0, 0, 1)とみなす誤差。`f32`で行列の積や逆行列を求めたときの誤差を許す。
const AFFINE_TOLERANCE: f64 = 0.00001;

const VIEW_NOT_REPRESENTABLE: CoreError = CoreError::NotRepresentable {
    value: "ビュー行列",
};

impl Camera {
    pub(super) fn look_at(
        position: VectorD,
        target: VectorD,
        up: VectorD,
    ) -> Result<Self, CoreError> {
        check_position(position)?;
        let view = MatrixD::look_at(position, target, up)?;
        // 引数は`MatrixD::look_at`が調べている。ここで失敗するのは、値が大きすぎて計算できないときだけ。
        let camera = Self::from_view(view).map_err(|_| VIEW_NOT_REPRESENTABLE)?;
        Ok(Self {
            position,
            target,
            ..camera
        })
    }

    fn from_angles(position: VectorD, angles: Angles) -> Result<Self, CoreError> {
        check_position(position)?;
        for (name, angle) in [
            ("vertical", angles.vertical),
            ("horizontal", angles.horizontal),
            ("twist", angles.twist),
        ] {
            if !angle.is_finite() {
                return Err(CoreError::invalid_argument(name, "有限の値にしてください"));
            }
        }
        let (right, up, front) = angles.axes();
        let view = MatrixD::to_axes(right, up, front, position);
        if check_matrix(&view).is_err() {
            return Err(VIEW_NOT_REPRESENTABLE);
        }
        Ok(Self {
            position,
            target: position + front,
            right,
            up,
            front,
            angles,
            view,
            inverse_view: MatrixD::from_axes(right, up, front, position),
        })
    }

    pub(super) fn from_view(view: MatrixD) -> Result<Self, CoreError> {
        check_matrix(&view)?;
        const REASON: &str = "カメラの位置と向きが決まる行列にしてください";
        let error = CoreError::invalid_argument("matrix", REASON);
        if (view.m.iter().zip([0.0, 0.0, 0.0, 1.0]))
            .any(|(row, expected)| (row[3] - expected).abs() > AFFINE_TOLERANCE)
        {
            return Err(CoreError::invalid_argument(
                "matrix",
                "4列目を(0, 0, 0, 1)にしてください",
            ));
        }
        let inverse_view = view.inverse().ok_or(error.clone())?;
        let axis = |row: usize| {
            let [x, y, z, _] = inverse_view.m[row];
            VectorD::new(x, y, z).normalize().ok_or(error.clone())
        };
        let (right, up, front) = (axis(0)?, axis(1)?, axis(2)?);
        let [x, y, z, w] = inverse_view.m[3];
        let position = VectorD::new(x / w, y / w, z / w);
        check_position(position).map_err(|_| error)?;
        Ok(Self {
            position,
            target: position + front,
            right,
            up,
            front,
            angles: Angles::from_axes(right, up, front),
            view,
            inverse_view,
        })
    }

    /// ビュー座標の向きを、ワールド座標の向きに変換する行列。
    pub(super) fn billboard_matrix(&self) -> MatrixD {
        self.view.rotation_element().transpose()
    }
}

fn check_position(position: VectorD) -> Result<(), CoreError> {
    if [position.x, position.y, position.z]
        .iter()
        .all(|value| value.is_finite())
    {
        Ok(())
    } else {
        Err(CoreError::invalid_argument(
            "position",
            "有限の値にしてください",
        ))
    }
}

impl Angles {
    /// 画面の右、上、奥を向くベクトルを返す。
    fn axes(self) -> (VectorD, VectorD, VectorD) {
        let (right, up, front) = Self::untwisted_axes(self.vertical, self.horizontal);
        let (sin, cos) = self.twist.sin_cos();
        (right * cos + up * sin, up * cos - right * sin, front)
    }

    fn untwisted_axes(vertical: f64, horizontal: f64) -> (VectorD, VectorD, VectorD) {
        let (sin_v, cos_v) = vertical.sin_cos();
        let (sin_h, cos_h) = horizontal.sin_cos();
        (
            VectorD::new(cos_h, 0.0, -sin_h),
            VectorD::new(sin_v * sin_h, cos_v, sin_v * cos_h),
            VectorD::new(cos_v * sin_h, -sin_v, cos_v * cos_h),
        )
    }

    /// 画面の右、上、奥を向くベクトルから、角度を求める。原典の`Graphics_Camera_CalcCameraRollViewMatrix`に当たる。
    fn from_axes(right: VectorD, up: VectorD, front: VectorD) -> Self {
        let (vertical, horizontal) =
            if front.x.abs() < MIN_HORIZONTAL && front.z.abs() < MIN_HORIZONTAL {
                (if front.y < 0.0 { FRAC_PI_2 } else { -FRAC_PI_2 }, 0.0)
            } else {
                let depth = front.x.hypot(front.z);
                // 上下が逆なら、水平に反対を向いてから、縦に直角より大きく回ったとみなす。
                if up.y < 0.0 {
                    let vertical = if front.y == 0.0 {
                        PI
                    } else {
                        (-front.y).atan2(-depth)
                    };
                    (vertical, (-front.x).atan2(-front.z))
                } else {
                    ((-front.y).atan2(depth), front.x.atan2(front.z))
                }
            };
        let (untwisted_right, untwisted_up, _) = Self::untwisted_axes(vertical, horizontal);
        Self {
            vertical,
            horizontal,
            twist: right.dot(untwisted_up).atan2(right.dot(untwisted_right)),
        }
    }
}

/// 既定の視野角。
pub(super) const DEFAULT_FOV: f64 = PI / 3.0;

/// 射影の方法。
#[derive(Debug, Clone, Copy)]
enum ProjectionMode {
    Perspective,
    Ortho,
    Matrix(MatrixD),
}

/// 射影行列を決める設定。使っていない方法の設定も残す。
#[derive(Debug, Clone, Copy)]
pub(super) struct Projection {
    mode: ProjectionMode,
    near: f64,
    far: f64,
    fov: f64,
    size: f64,
    dot_aspect: f64,
    /// 画面の`高さ / 幅`。
    screen_aspect: f64,
}

impl Projection {
    pub(super) fn new(screen_aspect: f64, near: f64, far: f64) -> Self {
        Self {
            mode: ProjectionMode::Perspective,
            near,
            far,
            fov: DEFAULT_FOV,
            size: 1.0,
            dot_aspect: 1.0,
            screen_aspect,
        }
    }

    pub(super) fn set_screen_aspect(&mut self, screen_aspect: f64) {
        self.screen_aspect = screen_aspect;
    }

    pub(super) fn matrix(&self) -> Result<MatrixD, CoreError> {
        let Self {
            near,
            far,
            fov,
            size,
            ..
        } = *self;
        let aspect = self.screen_aspect * self.dot_aspect;
        match self.mode {
            ProjectionMode::Perspective => MatrixD::perspective_fov(fov, near, far, aspect),
            ProjectionMode::Ortho => MatrixD::ortho(size, near, far, aspect),
            ProjectionMode::Matrix(matrix) => {
                check_matrix(&matrix)?;
                // 後で正射影に切り替えられない設定を残さないように、使わない設定も調べる。
                // 切り替えるときに大きさや距離を変えると、その値しだいで失敗することがある。
                MatrixD::ortho(size, near, far, aspect)?;
                Ok(matrix)
            }
        }
    }

    pub(super) fn set_matrix(&mut self, matrix: MatrixD) {
        self.mode = ProjectionMode::Matrix(matrix);
    }
}

/// カメラです。
///
/// ワールド座標は、X軸が右、Y軸が上、Z軸が奥を向く左手座標系です。角度の単位はラジアンです。
///
/// 数値は`f32`と`f64`、ベクトルは[`Vector`](crate::Vector)と[`VectorD`]のどちらも渡せます。
/// 取得する関数は`f64`で返します。`f32`のベクトルが必要なら、[`to_f32`](VectorD::to_f32)で変換します。
///
/// 描画先([`Dx::set_draw_screen`])を替えたときと、画面に描いている間に画面の大きさを変えたときは、カメラは
/// 既定の状態に戻ります。描画先を替えても戻さないようにするには、
/// [`Dx::set_use_set_draw_screen_setting_reset`]を使います。既定の状態は
/// [`Dx::set_def_transform_matrix`]を参照してください。設定に失敗した関数は、何も変えません。
///
/// シャドウマップに描いている間([`Dx::shadow_map_draw`])は、設定する関数が
/// [`GraphicsError::ShadowMapDrawing`](crate::GraphicsError::ShadowMapDrawing)を返します。
///
/// 向きと角度、ビルボード行列を取得する関数の説明は、カメラの関数で設定した場合のものです。
/// [`Dx::set_transform_to_view`]で、回転と平行移動だけではない行列を設定した場合は、当てはまらないことがあります。
impl Dx {
    fn set_camera(&self, camera: Camera) -> Result<(), Error> {
        self.enter().graphics.update_transform(|transform| {
            transform.camera = camera;
            Ok(())
        })
    }

    fn camera<R>(&self, read: impl FnOnce(&Camera) -> R) -> R {
        self.enter()
            .graphics
            .transform(|transform| read(&transform.camera))
    }

    pub(super) fn update_projection(
        &self,
        update: impl FnOnce(&mut Projection),
    ) -> Result<(), Error> {
        self.enter().graphics.update_transform(|transform| {
            let mut projection = transform.projection;
            update(&mut projection);
            transform.set_projection(projection)
        })
    }

    fn projection<R>(&self, read: impl FnOnce(&Projection) -> R) -> R {
        self.enter()
            .graphics
            .transform(|transform| read(&transform.projection))
    }

    /// 手前と奥のクリップ面までの、視点からの距離を設定します。`SetCameraNearFar`に当たります。
    ///
    /// この間にあるものだけが映ります。
    ///
    /// # Errors
    ///
    /// 値が有限でないときと、差が0.0001より小さいときは、[`CoreError::InvalidArgument`]を返します。
    /// 射影行列の要素が表せる範囲を超えるときは、[`CoreError::NotRepresentable`]を返します。
    pub fn set_camera_near_far(
        &self,
        near: impl Into<f64>,
        far: impl Into<f64>,
    ) -> Result<(), Error> {
        let (near, far) = (near.into(), far.into());
        self.update_projection(|projection| {
            projection.near = near;
            projection.far = far;
        })
    }

    /// 視点と注視点を設定します。画面の上は、できるだけY軸の正の向きにします。
    /// `SetCameraPositionAndTarget_UpVecY`に当たります。
    ///
    /// # Errors
    ///
    /// 次のどれかのときに[`CoreError::InvalidArgument`]を返します。真上や真下を向くには、
    /// [`Dx::set_camera_position_and_target_and_up_vec`]を使います。
    ///
    /// - 値が有限でない
    /// - 視点と注視点が同じ
    /// - 注視点が視点の真上か真下にある
    ///
    /// ビュー行列の要素が表せる範囲を超えるときは、[`CoreError::NotRepresentable`]を返します。
    pub fn set_camera_position_and_target_up_vec_y(
        &self,
        position: impl Into<VectorD>,
        target: impl Into<VectorD>,
    ) -> Result<(), Error> {
        self.enter();
        let up = VectorD::new(0.0, 1.0, 0.0);
        let camera =
            Camera::look_at(position.into(), target.into(), up).map_err(|error| match error {
                CoreError::InvalidArgument { name: "up", .. } => CoreError::invalid_argument(
                    "target",
                    "視点の真上や真下でない位置にしてください",
                ),
                error => error,
            })?;
        self.set_camera(camera)
    }

    /// 視点、注視点、画面の上の向きを設定します。`SetCameraPositionAndTargetAndUpVec`に当たります。
    ///
    /// `up`は、正面と垂直でなくてもかまいません。垂直な成分だけを使います。
    ///
    /// # Errors
    ///
    /// 次のどれかのときに[`CoreError::InvalidArgument`]を返します。
    ///
    /// - 値が有限でない
    /// - 視点と注視点が同じ
    /// - `up`の長さが0か、`up`が正面と平行
    ///
    /// ビュー行列の要素が表せる範囲を超えるときは、[`CoreError::NotRepresentable`]を返します。
    pub fn set_camera_position_and_target_and_up_vec(
        &self,
        position: impl Into<VectorD>,
        target: impl Into<VectorD>,
        up: impl Into<VectorD>,
    ) -> Result<(), Error> {
        self.enter();
        self.set_camera(Camera::look_at(position.into(), target.into(), up.into())?)
    }

    /// 視点と、向きの角度を設定します。`SetCameraPositionAndAngle`に当たります。
    ///
    /// 角度がすべて0なら、Z軸の正の向きを向き、画面の上はY軸の正の向きです。
    ///
    /// - `vertical`: 縦の角度。正なら下を向きます。
    /// - `horizontal`: 横の角度。正なら右を向きます。
    /// - `twist`: 正面を軸にひねる角度。正ならカメラが左に傾き、映るものは時計回りに回ります。
    ///
    /// 注視点は、視点から正面に1だけ離れた位置になります。
    ///
    /// # Errors
    ///
    /// 値が有限でなければ[`CoreError::InvalidArgument`]、ビュー行列の要素が表せる範囲を超えるときは
    /// [`CoreError::NotRepresentable`]を返します。
    pub fn set_camera_position_and_angle(
        &self,
        position: impl Into<VectorD>,
        vertical: impl Into<f64>,
        horizontal: impl Into<f64>,
        twist: impl Into<f64>,
    ) -> Result<(), Error> {
        self.enter();
        let angles = Angles {
            vertical: vertical.into(),
            horizontal: horizontal.into(),
            twist: twist.into(),
        };
        self.set_camera(Camera::from_angles(position.into(), angles)?)
    }

    /// カメラの正面にあるものが映る、画面の位置を設定します。`SetCameraScreenCenter`に当たります。
    ///
    /// 既定値は画面の中央です。
    ///
    /// # Errors
    ///
    /// 座標が無限大か非数のときは[`CoreError::InvalidArgument`]を返します。
    pub fn set_camera_screen_center(
        &self,
        x: impl Into<f64>,
        y: impl Into<f64>,
    ) -> Result<(), Error> {
        let graphics = &self.enter().graphics;
        let (x, y) = (x.into(), y.into());
        graphics.update_transform(|transform| transform.set_screen_center(x, y))
    }

    /// 遠くのものほど小さく映すカメラにします。`SetupCamera_Perspective`に当たります。
    ///
    /// `fov`は縦方向の視野角です。既定値はπ/3(60度)です。
    ///
    /// # Errors
    ///
    /// 有限でないときと、0や2πの倍数に近いときは、[`CoreError::InvalidArgument`]を返します。
    /// 射影行列の要素が表せる範囲を超えるときは、[`CoreError::NotRepresentable`]を返します。
    pub fn setup_camera_perspective(&self, fov: impl Into<f64>) -> Result<(), Error> {
        let fov = fov.into();
        self.update_projection(|projection| {
            projection.mode = ProjectionMode::Perspective;
            projection.fov = fov;
        })
    }

    /// 遠くのものも同じ大きさで映すカメラにします。`SetupCamera_Ortho`に当たります。
    ///
    /// `size`は、画面の上端から下端までに映る範囲の、ワールド座標での高さです。
    ///
    /// # Errors
    ///
    /// 0か、有限でないときは、[`CoreError::InvalidArgument`]を返します。
    /// 射影行列の要素が表せる範囲を超えるときは、[`CoreError::NotRepresentable`]を返します。
    pub fn setup_camera_ortho(&self, size: impl Into<f64>) -> Result<(), Error> {
        let size = size.into();
        self.update_projection(|projection| {
            projection.mode = ProjectionMode::Ortho;
            projection.size = size;
        })
    }

    /// 画素の`高さ / 幅`に当たる比を設定します。`SetCameraDotAspect`に当たります。
    ///
    /// 大きいほど、映るものが横に広がります。既定値は1です。
    ///
    /// # Errors
    ///
    /// 0以下か、有限でないときと、画面の縦横比との積が0か無限大になるときは、[`CoreError::InvalidArgument`]を
    /// 返します。
    /// 射影行列の要素が表せる範囲を超えるときは、[`CoreError::NotRepresentable`]を返します。
    pub fn set_camera_dot_aspect(&self, dot_aspect: impl Into<f64>) -> Result<(), Error> {
        let dot_aspect = dot_aspect.into();
        let error = CoreError::invalid_argument(
            "dot_aspect",
            "画面の縦横比との積が、正の有限の値になるようにしてください",
        );
        self.update_projection(|projection| projection.dot_aspect = dot_aspect)
            .map_err(|source| match source {
                Error::Core(CoreError::InvalidArgument { name: "aspect", .. }) => error.into(),
                source => source,
            })
    }

    /// ワールド座標が、カメラの視界の外にあるかを返します。`CheckCameraViewClip`に当たります。
    ///
    /// **視界の外なら`true`**、映るなら`false`です。視界は、手前と奥のクリップ面の間で、描く範囲
    /// ([`Dx::draw_area`])に映る部分です。境界の上は視界に含みますが、計算の誤差で外とみなすことがあります。
    /// 有限でない座標は、視界の外とみなします。
    pub fn check_camera_view_clip<T: Real>(&self, check_pos: Vector3<T>) -> bool {
        self.check_camera_view_clip_dir(check_pos).is_clipped()
    }

    /// ワールド座標が、カメラの視界のどの面の外側にあるかを返します。`CheckCameraViewClip_Dir`に当たります。
    ///
    /// 視界の範囲は、[`Dx::check_camera_view_clip`]と同じです。
    pub fn check_camera_view_clip_dir<T: Real>(&self, check_pos: Vector3<T>) -> CameraClip {
        let area = self.draw_area();
        self.enter()
            .graphics
            .transform(|transform| transform.clip(to_f64(check_pos), area))
    }

    /// 2つの座標を頂点とする、軸に平行な箱の全体が、カメラの視界の外にあるかを返します。
    /// `CheckCameraViewClip_Box`に当たります。
    ///
    /// **視界の外なら`true`**、一部でも映るなら`false`です。視界の1つの面で箱の全体を除けるかを調べるため、
    /// 視界の角の近くでは、映らない箱でも`false`になることがあります。
    /// 無限大などで計算できない箱も、映る可能性があるので`false`になります。
    pub fn check_camera_view_clip_box<T: Real>(
        &self,
        box_pos1: Vector3<T>,
        box_pos2: Vector3<T>,
    ) -> bool {
        let area = self.draw_area();
        self.enter()
            .graphics
            .transform(|transform| transform.clips_box(to_f64(box_pos1), to_f64(box_pos2), area))
    }

    /// 手前のクリップ面までの距離を返します。`GetCameraNear`に当たります。
    pub fn camera_near(&self) -> f64 {
        self.projection(|projection| projection.near)
    }

    /// 奥のクリップ面までの距離を返します。`GetCameraFar`に当たります。
    pub fn camera_far(&self) -> f64 {
        self.projection(|projection| projection.far)
    }

    /// 視点を返します。`GetCameraPosition`に当たります。
    pub fn camera_position(&self) -> VectorD {
        self.camera(|camera| camera.position)
    }

    /// 注視点を返します。`GetCameraTarget`に当たります。
    pub fn camera_target(&self) -> VectorD {
        self.camera(|camera| camera.target)
    }

    /// 正面に垂直な、画面の上の向きを、長さ1で返します。`GetCameraUpVector`に当たります。
    pub fn camera_up_vector(&self) -> VectorD {
        self.camera(|camera| camera.up)
    }

    /// 正面に垂直な、画面の下の向きを、長さ1で返します。`GetCameraDownVector`に当たります。
    pub fn camera_down_vector(&self) -> VectorD {
        -self.camera_up_vector()
    }

    /// 正面に垂直な、画面の右の向きを、長さ1で返します。`GetCameraRightVector`に当たります。
    pub fn camera_right_vector(&self) -> VectorD {
        self.camera(|camera| camera.right)
    }

    /// 正面に垂直な、画面の左の向きを、長さ1で返します。`GetCameraLeftVector`に当たります。
    pub fn camera_left_vector(&self) -> VectorD {
        -self.camera_right_vector()
    }

    /// 正面の向きを、長さ1で返します。`GetCameraFrontVector`に当たります。
    pub fn camera_front_vector(&self) -> VectorD {
        self.camera(|camera| camera.front)
    }

    /// 正面と反対の向きを、長さ1で返します。`GetCameraBackVector`に当たります。
    pub fn camera_back_vector(&self) -> VectorD {
        -self.camera_front_vector()
    }

    /// 横の角度を返します。`GetCameraAngleHRotate`に当たります。
    ///
    /// 角度の意味は[`Dx::set_camera_position_and_angle`]と同じで、この関数で設定したときは、設定した値を
    /// 返します。ほかの関数で設定したときは、向きから求めた-πからπまでの値です。真上か真下を向いていれば0です。
    pub fn camera_angle_h_rotate(&self) -> f64 {
        self.camera(|camera| camera.angles.horizontal)
    }

    /// 縦の角度を返します。`GetCameraAngleVRotate`に当たります。
    ///
    /// [`Dx::set_camera_position_and_angle`]で設定したときは、設定した値を返します。ほかの関数で設定したときは、
    /// 向きから求めた値です。画面の上がY軸の負の側を向いていなければ-π/2からπ/2まで、向いていれば
    /// その範囲の外になります。
    pub fn camera_angle_v_rotate(&self) -> f64 {
        self.camera(|camera| camera.angles.vertical)
    }

    /// ひねる角度を返します。`GetCameraAngleTRotate`に当たります。
    ///
    /// [`Dx::set_camera_position_and_angle`]で設定したときは、設定した値を返します。ほかの関数で設定したときは、
    /// 向きから求めた値です。真上か真下を向いていれば-πからπまで、ほかは-π/2からπ/2までになります。
    pub fn camera_angle_t_rotate(&self) -> f64 {
        self.camera(|camera| camera.angles.twist)
    }

    /// 物体をカメラの方に向ける行列を返します。`GetCameraBillboardMatrix`に当たります。
    ///
    /// XY平面に置いた板を、画面と平行になるように回転します。平行移動は含みません。
    pub fn camera_billboard_matrix(&self) -> MatrixD {
        self.camera(Camera::billboard_matrix)
    }

    /// カメラの正面にあるものが映る、画面の位置を返します。`GetCameraScreenCenter`に当たります。
    pub fn camera_screen_center(&self) -> (f64, f64) {
        self.enter()
            .graphics
            .transform(|transform| transform.screen_center)
    }

    /// 透視投影の視野角を返します。`GetCameraFov`に当たります。
    ///
    /// ほかの方法で射影しているときも、最後に設定した値か既定値を返します。
    pub fn camera_fov(&self) -> f64 {
        self.projection(|projection| projection.fov)
    }

    /// 正射影で映る範囲の高さを返します。`GetCameraSize`に当たります。
    ///
    /// ほかの方法で射影しているときも、最後に設定した値か既定値(1)を返します。
    pub fn camera_size(&self) -> f64 {
        self.projection(|projection| projection.size)
    }

    /// ドットアスペクト比を返します。`GetCameraDotAspect`に当たります。
    pub fn camera_dot_aspect(&self) -> f64 {
        self.projection(|projection| projection.dot_aspect)
    }
}
