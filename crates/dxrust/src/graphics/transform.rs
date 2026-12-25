//! 3D描画の座標変換と、2D描画に使う変換行列。
//!
//! 行列はすべて`f64`で持ち、点の変換も`f64`で行う。

use dxrust_core::{
    Error as CoreError,
    math::{MatrixD, Real, Vector2, Vector3, Vector4, VectorD},
};

use super::{
    GraphicsState,
    camera::{Camera, CameraClip, DEFAULT_FOV, Projection},
};
use crate::{Dx, Error, Rect};

/// 2D描画に使う変換行列から、Z座標に関わる行と列を除いたもの。`(x, y, 1)`を左から掛ける。
pub(super) type Matrix2d = [[f32; 3]; 3];

/// 何も変えない`Matrix2d`。
pub(super) const IDENTITY_2D: Matrix2d = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// `matrix`を、4行4列の行列にする。変換した結果のZ座標は、いつも0になる。
pub(super) fn from_matrix_2d(matrix: &Matrix2d) -> MatrixD {
    let [x, y, origin] = matrix
        .map(|row| row.map(f64::from))
        .map(|[x, y, w]| [x, y, 0.0, w]);
    MatrixD {
        m: [x, y, [0.0; 4], origin],
    }
}

/// 視点からz = 0の面までの距離に足す、既定の奥のクリップ面までの距離。原典の`DEFAULT_FAR`に当たる。
const DEFAULT_FAR: f64 = 20000.0;

/// 3D描画の座標変換の設定。原典の`GSYS.DrawSetting`の行列と、`GSYS.Camera`に当たる。
///
/// 設定を変える関数は、失敗すると何も変えない。
#[derive(Debug, Clone)]
pub(super) struct Transform {
    screen_size: (f64, f64),
    draw_3d_scale: f64,
    pub(super) world: MatrixD,
    pub(super) camera: Camera,
    pub(super) projection: Projection,
    projection_matrix: MatrixD,
    /// 画面上で、射影後の原点が移る位置。
    pub(super) screen_center: (f64, f64),
    viewport: MatrixD,
    /// `viewport`を設定したときの`screen_size`。
    viewport_screen_size: (f64, f64),
    pub(super) projection_viewport: MatrixD,
    /// `projection_viewport`の逆行列。求められなければ`None`。
    inverse_projection_viewport: Option<MatrixD>,
}

/// ビュー座標と、画素の座標とZバッファの値の変換。
pub(super) struct ViewToPixel {
    pub(super) matrix: MatrixD,
    pub(super) inverse: MatrixD,
    /// 手前のクリップ面から奥のクリップ面までの、ビュー座標のZ座標の差。右手座標系では負になる。
    pub(super) depth_range: f64,
}

impl Transform {
    /// 画面の大きさに合わせた、既定の設定を作る。
    ///
    /// 視点は、z = 0の面のうち(0, 0)から画面の大きさまでが、ちょうど画面の全体に映る位置に置く。
    pub(super) fn new((width, height): (u32, u32)) -> Result<Self, CoreError> {
        let (width, height) = (f64::from(width), f64::from(height));
        let distance = height / 2.0 / (DEFAULT_FOV / 2.0).tan();
        let projection = Projection::new(height / width, distance * 0.1, distance + DEFAULT_FAR);
        let position = VectorD::new(width / 2.0, height / 2.0, -distance);
        let target = position + VectorD::new(0.0, 0.0, 1.0);
        let mut transform = Self {
            screen_size: (width, height),
            draw_3d_scale: 1.0,
            world: MatrixD::IDENTITY,
            camera: Camera::look_at(position, target, VectorD::new(0.0, 1.0, 0.0))?,
            projection_matrix: projection.matrix()?,
            projection,
            screen_center: (width / 2.0, height / 2.0),
            viewport: MatrixD::IDENTITY,
            viewport_screen_size: (width, height),
            projection_viewport: MatrixD::IDENTITY,
            inverse_projection_viewport: None,
        };
        transform.refresh_viewport();
        Ok(transform)
    }

    /// ビュー行列と射影行列を指定した、ほかは既定の設定を作る。画面の全体が、射影後の座標の範囲の全体になる。
    pub(super) fn with_matrices(
        screen_size: (u32, u32),
        view: MatrixD,
        projection: MatrixD,
    ) -> Result<Self, CoreError> {
        let mut transform = Self::new(screen_size)?;
        transform.camera = Camera::from_view(view)?;
        let mut setting = transform.projection;
        setting.set_matrix(projection);
        transform.set_projection(setting)?;
        Ok(transform)
    }

    /// 遠くのものも同じ大きさで映る射影か。
    pub(super) fn is_parallel_projection(&self) -> bool {
        let m = &self.projection_matrix.m;
        [m[0][3], m[1][3], m[2][3]] == [0.0; 3]
    }

    /// 3D描画の拡大率を残して、既定の設定に戻す。
    pub(super) fn reset(&mut self, screen_size: (u32, u32)) -> Result<(), CoreError> {
        let mut transform = Self::new(screen_size)?;
        transform.draw_3d_scale = self.draw_3d_scale;
        transform.refresh_viewport();
        *self = transform;
        Ok(())
    }

    /// 行列を変えずに、画面の大きさだけを変える。次に射影や画面の中心などを設定したときに、行列に反映する。
    pub(super) fn set_screen_size(&mut self, (width, height): (u32, u32)) {
        let (width, height) = (f64::from(width), f64::from(height));
        self.screen_size = (width, height);
        self.projection.set_screen_aspect(height / width);
    }

    pub(super) fn set_projection(&mut self, projection: Projection) -> Result<(), CoreError> {
        self.projection_matrix = projection.matrix()?;
        self.projection = projection;
        self.refresh_projection_viewport();
        Ok(())
    }

    pub(super) fn set_screen_center(&mut self, x: f64, y: f64) -> Result<(), CoreError> {
        if !(x.is_finite() && y.is_finite()) {
            return Err(CoreError::invalid_argument(
                "x, y",
                "座標は有限の値にしてください",
            ));
        }
        self.screen_center = (x, y);
        self.refresh_viewport();
        Ok(())
    }

    fn set_draw_3d_scale(&mut self, scale: f32) -> Result<(), CoreError> {
        if !scale.is_finite() || scale == 0.0 {
            return Err(CoreError::invalid_argument(
                "scale",
                "0でない有限の値にしてください",
            ));
        }
        self.draw_3d_scale = f64::from(scale);
        self.refresh_viewport();
        Ok(())
    }

    fn set_viewport(&mut self, matrix: MatrixD) -> Result<(), CoreError> {
        check_matrix(&matrix)?;
        let [x, y, _, w] = matrix.m[3];
        let center = (x / w, y / w);
        if !(center.0.is_finite() && center.1.is_finite()) {
            return Err(CoreError::invalid_argument(
                "matrix",
                "射影後の原点が、画面の有限の位置に移る行列にしてください",
            ));
        }
        self.screen_center = center;
        self.viewport = matrix;
        self.viewport_screen_size = self.screen_size;
        self.refresh_projection_viewport();
        Ok(())
    }

    /// 画面の中心と拡大率から、ビューポート行列を作り直す。
    fn refresh_viewport(&mut self) {
        let (x, y) = self.screen_center;
        let (width, height) = self.screen_size;
        let scale = self.draw_3d_scale;
        self.viewport = MatrixD::viewport(x, y, width * scale, height * scale);
        self.viewport_screen_size = self.screen_size;
        self.refresh_projection_viewport();
    }

    fn refresh_projection_viewport(&mut self) {
        self.projection_viewport = self.projection_matrix * self.viewport;
        self.inverse_projection_viewport = self.projection_viewport.inverse();
    }

    /// 描画先の大きさが`size`のときの、ビュー座標と画素の座標の変換を返す。
    ///
    /// カメラを設定したときの描画先と大きさが違えば、同じものが映るように拡大か縮小をする。
    /// `reversed_z`は、Z値が、手前で1、奥で0になるか。逆の変換ができなければ`None`を返す。
    pub(super) fn view_to_pixel(
        &self,
        (width, height): (u32, u32),
        reversed_z: bool,
    ) -> Option<ViewToPixel> {
        let (screen_width, screen_height) = self.viewport_screen_size;
        let scale = [
            f64::from(width) / screen_width,
            f64::from(height) / screen_height,
        ];
        let mut matrix = self.projection_viewport;
        for [x, y, z, w] in &mut matrix.m {
            *x *= scale[0];
            *y *= scale[1];
            if reversed_z {
                *z = *w - *z;
            }
        }
        let inverse = matrix.inverse()?;
        let view_z = |depth| {
            let center = VectorD::new(f64::from(width) / 2.0, f64::from(height) / 2.0, depth);
            Some(divide_by_w(center.with_w(1.0).transform(&inverse))?.z)
        };
        let (near, far) = if reversed_z { (1.0, 0.0) } else { (0.0, 1.0) };
        Some(ViewToPixel {
            depth_range: view_z(far)? - view_z(near)?,
            matrix,
            inverse,
        })
    }

    /// ワールド座標を、Wで割る前の画面座標に変換する。
    ///
    /// 視点から遠い座標を扱うときの桁落ちを抑えるため、行列を1つにまとめず、先にビュー座標を求める。
    fn world_to_screen(&self, world_pos: Vector4<f64>) -> Vector4<f64> {
        world_pos
            .transform(&self.camera.view)
            .transform(&self.projection_viewport)
    }

    /// 画面座標をワールド座標に変換する。対応する位置がなければ`None`を返す。
    pub(super) fn screen_to_world(&self, screen_pos: VectorD) -> Option<VectorD> {
        let view_pos = screen_pos
            .with_w(1.0)
            .transform(self.inverse_projection_viewport.as_ref()?);
        divide_by_w(view_pos.transform(&self.camera.inverse_view))
    }

    /// 奥行きがビュー座標のZ座標に比例する画面座標を、ワールド座標に変換する。
    fn screen_to_world_z_linear(&self, screen_pos: VectorD) -> Option<VectorD> {
        // 画面の同じ位置に映る点は直線に並ぶので、クリップ面の上の2点の間を比で分ける。
        let VectorD { x, y, z } = screen_pos;
        let near = self.screen_to_world(VectorD::new(x, y, 0.0))?;
        let far = self.screen_to_world(VectorD::new(x, y, 1.0))?;
        Some(near * (1.0 - z) + far * z)
    }

    /// ローカル座標を画面座標に変換する。手前のクリップ面より手前にあれば`None`を返す。
    fn local_to_screen(&self, local_pos: VectorD) -> Option<VectorD> {
        let screen_pos = self.world_to_screen(local_pos.with_w(1.0).transform(&self.world));
        if screen_pos.z < 0.0 || screen_pos.w <= 0.0 {
            return None;
        }
        divide_by_w(screen_pos)
    }

    fn billboard_pixel_size(&self, world_pos: VectorD, world_size: f64) -> Option<f64> {
        let left = world_pos - self.camera.right * (world_size / 2.0);
        let center_x = divide_by_w(self.world_to_screen(world_pos.with_w(1.0)))?.x;
        let left_x = divide_by_w(self.world_to_screen(left.with_w(1.0)))?.x;
        Some((center_x - left_x) * 2.0)
    }

    /// 描く範囲が`area`のとき、`world_pos`が視界のどの面の外側にあるかを調べる。
    ///
    /// Wで割る前の座標で比べるため、GPUが描く範囲と一致し、左手座標系と右手座標系を区別しなくてよい。
    pub(super) fn clip(&self, world_pos: VectorD, area: Rect) -> CameraClip {
        // 非数は、どの面でも外側とみなす。
        self.clip_with(
            world_pos,
            area,
            |distance| !matches!(distance.partial_cmp(&0.0), Some(order) if order.is_ge()),
        )
    }

    /// 視界の各面について、内側を正とする距離に比例する値を求め、外側にあるかを`outside`で決める。
    fn clip_with(
        &self,
        world_pos: VectorD,
        area: Rect,
        outside: impl Fn(f64) -> bool,
    ) -> CameraClip {
        let Vector4 { x, y, z, w } = self.world_to_screen(world_pos.with_w(1.0));
        CameraClip {
            left: outside(x - f64::from(area.left) * w),
            right: outside(f64::from(area.right) * w - x),
            bottom: outside(f64::from(area.bottom) * w - y),
            top: outside(y - f64::from(area.top) * w),
            back: outside(z),
            front: outside(w - z),
        }
    }

    /// 2つの座標を頂点とする、軸に平行な箱の全体が、視界の1つの面の外側にあるかを調べる。
    pub(super) fn clips_box(&self, box_pos1: VectorD, box_pos2: VectorD, area: Rect) -> bool {
        // 有限でない値からは位置が分からない。映る箱を除かないように、外側とはみなさない。
        let outside = |distance: f64| distance.is_finite() && distance < 0.0;
        let mut common = CameraClip::ALL;
        for x in [box_pos1.x, box_pos2.x] {
            for y in [box_pos1.y, box_pos2.y] {
                for z in [box_pos1.z, box_pos2.z] {
                    common =
                        common.intersection(self.clip_with(VectorD::new(x, y, z), area, outside));
                }
            }
        }
        common.is_clipped()
    }
}

/// `Dx::draw_area`の全体を、Direct3Dのビューポートとしたときの行列。
fn api_viewport_matrix(area: Rect) -> MatrixD {
    let [left, top, right, bottom] = [area.left, area.top, area.right, area.bottom].map(f64::from);
    MatrixD::viewport(
        (left + right) / 2.0,
        (top + bottom) / 2.0,
        right - left,
        bottom - top,
    )
}

pub(crate) fn check_matrix(matrix: &MatrixD) -> Result<(), CoreError> {
    if matrix
        .m
        .as_flattened()
        .iter()
        .all(|value| value.is_finite())
    {
        Ok(())
    } else {
        Err(CoreError::invalid_argument(
            "matrix",
            "要素は有限の値にしてください",
        ))
    }
}

/// XYZ成分をWで割る。結果が有限でなければ`None`を返す。
fn divide_by_w(position: Vector4<f64>) -> Option<VectorD> {
    let Vector4 { x, y, z, w } = position;
    finite(VectorD::new(x / w, y / w, z / w))
}

fn finite<T: Real>(vector: Vector3<T>) -> Option<Vector3<T>> {
    let Vector3 { x, y, z } = vector;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some(vector)
}

/// 頂点の座標のX、Y、Z、1に順に掛けて足すと、ビュー座標と、ワールド座標のY座標になる行。
///
/// 原点から遠くてもずれないように、`world`と`view`は`f64`で掛ける。`use_height`が`false`なら、Y座標は0にする。
pub(super) fn view_rows(world: &MatrixD, view: &MatrixD, use_height: bool) -> [[f64; 4]; 4] {
    let row = |[x, y, z, _]: [f64; 4], is_position: bool| {
        // 4列目は使わず、平行移動を含む行列とみなす。
        let vector = VectorD::new(x, y, z);
        let moved = if is_position {
            vector.transform(view)
        } else {
            vector.transform_sr(view)
        };
        [moved.x, moved.y, moved.z, if use_height { y } else { 0.0 }]
    };
    let [x, y, z, origin] = world.m;
    [
        row(x, false),
        row(y, false),
        row(z, false),
        row(origin, true),
    ]
}

/// 座標の絶対値が`extent`以下の頂点を`view_rows`の行で変換した結果が、必ず`f32`で表せるかを返す。
pub(super) fn rows_fit(rows: &[[f64; 4]; 4], extent: f32) -> bool {
    (0..4).all(|column| {
        let axes: f64 = rows[..3].iter().map(|row| row[column].abs()).sum();
        ((axes * f64::from(extent).max(1.0) + rows[3][column].abs()) as f32).is_finite()
    })
}

pub(super) fn to_f64<T: Real>(vector: Vector3<T>) -> VectorD {
    let Vector3 { x, y, z } = vector;
    VectorD::new(x.to_f64(), y.to_f64(), z.to_f64())
}

fn from_f64<T: Real>(vector: VectorD) -> Vector3<T> {
    let VectorD { x, y, z } = vector;
    Vector3::new(T::from_f64(x), T::from_f64(y), T::from_f64(z))
}

/// 2D描画に使う行と列を取り出す。
fn to_matrix_2d(matrix: &MatrixD) -> Result<Matrix2d, CoreError> {
    check_matrix(matrix)?;
    let result = [0, 1, 3].map(|row| [0, 1, 3].map(|column| matrix.m[row][column] as f32));
    if result.as_flattened().iter().all(|value| value.is_finite()) {
        Ok(result)
    } else {
        Err(CoreError::NotRepresentable {
            value: "2D描画の変換行列",
        })
    }
}

impl GraphicsState {
    pub(super) fn transform<R>(&self, read: impl FnOnce(&Transform) -> R) -> R {
        read(&self.transform.borrow())
    }

    /// カメラに当たる設定を変える。シャドウマップに描いている間は、何もせずに`Error`を返す。
    pub(super) fn update_transform(
        &self,
        update: impl FnOnce(&mut Transform) -> Result<(), CoreError>,
    ) -> Result<(), Error> {
        if let Ok(graphics) = self.get() {
            graphics.check_not_shadow_map()?;
        }
        Ok(update(&mut self.transform.borrow_mut())?)
    }
}

/// 座標変換です。
///
/// 3Dの座標は、ワールド行列、ビュー行列、射影行列、ビューポート行列の順に掛けて、画面の座標に変換します。
/// カメラの関数は、ビュー行列、射影行列、ビューポート行列を設定します。
///
/// 画面座標は、左上を(0, 0)とする画素の座標です。Z座標は、手前のクリップ面が0、奥のクリップ面が1です。
///
/// 内部の計算はすべて`f64`で行います。座標を受け取る関数は、[`Vector`](crate::Vector)と
/// [`VectorD`]のどちらも受け取り、同じ型で返します。行列は[`MatrixD`]で返すので、`f32`が必要なら
/// [`to_f32`](MatrixD::to_f32)で変換します。
///
/// シャドウマップに描いている間([`Dx::shadow_map_draw`])に設定できるのは、ワールド行列と、2D描画の変換行列だけです。
/// ほかを設定すると、[`GraphicsError::ShadowMapDrawing`](crate::GraphicsError::ShadowMapDrawing)を返します。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::Vector;
///
/// dx.set_camera_near_far(10.0, 1000.0)?;
/// dx.set_camera_position_and_target_up_vec_y(
///     Vector::new(0.0, 100.0, -300.0),
///     Vector::new(0.0, 0.0, 0.0),
/// )?;
///
/// // 敵の頭上に名前を表示する位置を求めます。
/// let head = Vector::new(20.0, 50.0, 0.0);
/// if !dx.check_camera_view_clip(head) {
///     if let Some(position) = dx.conv_world_pos_to_screen_pos(head) {
///         println!("({}, {})", position.x, position.y);
///     }
/// }
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// 2D描画の座標に掛ける行列を設定します。`SetTransformTo2D`に当たります。
    ///
    /// 描く範囲は変換しません。4列目の成分で割るため、遠近のある変形もできます。
    /// Z座標は常に0として扱い、3行目と3列目は使いません。[`Dx::set_draw_z`]のZ値も変わりません。
    /// 画面の大きさや描画先を変えても残ります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, graph: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::{Matrix, Vector};
    ///
    /// // 画面の左上を中心に、2倍に拡大して描きます。
    /// dx.set_transform_to_2d(Matrix::scaling(Vector::new(2.0, 2.0, 1.0)))?;
    /// dx.draw_graph(10, 10, graph, true)?;
    /// dx.reset_transform_to_2d();
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 要素に無限大や非数があれば[`CoreError::InvalidArgument`]、`f32`で表せない要素があれば
    /// [`CoreError::NotRepresentable`]を返します。
    pub fn set_transform_to_2d(&self, matrix: impl Into<MatrixD>) -> Result<(), Error> {
        self.enter();
        let matrix = to_matrix_2d(&matrix.into())?;
        self.update_draw_setting(|setting| setting.transform_2d = matrix);
        Ok(())
    }

    /// 2D描画の座標をそのまま使うように戻します。`ResetTransformTo2D`に当たります。
    pub fn reset_transform_to_2d(&self) {
        self.update_draw_setting(|setting| setting.transform_2d = IDENTITY_2D);
    }

    /// ローカル座標をワールド座標に変換する行列を設定します。`SetTransformToWorld`に当たります。
    ///
    /// 既定値は単位行列です。
    ///
    /// # Errors
    ///
    /// 要素に無限大や非数があれば[`CoreError::InvalidArgument`]を返します。
    pub fn set_transform_to_world(&self, matrix: impl Into<MatrixD>) -> Result<(), Error> {
        let graphics = &self.enter().graphics;
        let matrix = matrix.into();
        check_matrix(&matrix)?;
        graphics.transform.borrow_mut().world = matrix;
        Ok(())
    }

    /// ローカル座標をワールド座標に変換する行列を返します。`GetTransformToWorldMatrix`に当たります。
    pub fn transform_to_world_matrix(&self) -> MatrixD {
        self.enter().graphics.transform(|transform| transform.world)
    }

    /// ワールド座標をビュー座標に変換する行列を設定します。
    /// `SetTransformToView`と`SetCameraViewMatrix`に当たります。
    ///
    /// ビュー座標は、視点を原点とし、X軸が画面の右、Y軸が画面の上、Z軸が画面の奥を向く座標です。
    /// カメラの位置や向きも、この行列から求めた値に変わります。注視点は、視点から正面に1だけ離れた位置に
    /// なります。右手座標系の行列も設定できますが、正面の向きは、常にビュー座標のZ軸の正の向きです。
    ///
    /// 拡大、鏡映、せん断を含む行列も設定できます。ただし、カメラの向きと角度、ビルボード行列を取得する関数の
    /// 説明は、回転と平行移動だけの行列を前提にしています。たとえば、せん断を含む行列では、右、上、正面の
    /// 向きが互いに垂直になりません。
    ///
    /// # Errors
    ///
    /// 次のどれかのときに[`CoreError::InvalidArgument`]を返します。
    ///
    /// - 要素に無限大や非数がある
    /// - 4列目が、丸め誤差の範囲で(0, 0, 0, 1)と一致しない
    /// - 逆行列がないなどの理由で、カメラの位置や向きが決まらない
    pub fn set_transform_to_view(&self, matrix: impl Into<MatrixD>) -> Result<(), Error> {
        let graphics = &self.enter().graphics;
        let camera = Camera::from_view(matrix.into())?;
        graphics.update_transform(|transform| {
            transform.camera = camera;
            Ok(())
        })
    }

    /// ワールド座標をビュー座標に変換する行列を返します。
    /// `GetTransformToViewMatrix`と`GetCameraViewMatrix`に当たります。
    pub fn transform_to_view_matrix(&self) -> MatrixD {
        self.enter()
            .graphics
            .transform(|transform| transform.camera.view)
    }

    /// ビュー座標を射影後の座標に変換する行列を設定します。
    /// `SetTransformToProjection`と`SetupCamera_ProjectionMatrix`に当たります。
    ///
    /// 射影後の座標は、Wで割ると、画面の左端が-1、右端が1、下端が-1、上端が1、手前が0、奥が1になる座標です。
    /// [`Dx::setup_camera_perspective`]か[`Dx::setup_camera_ortho`]を呼ぶまで、この行列を使います。
    /// その間は、クリップ面の距離とドットアスペクト比を設定しても、射影は変わりません。
    ///
    /// # Errors
    ///
    /// 要素に無限大や非数があれば[`CoreError::InvalidArgument`]を返します。
    /// 設定済みの正射影の大きさとドットアスペクト比が極端な値で、
    /// [`Dx::setup_camera_ortho`]の射影行列の要素が表せる範囲を超えるときは、
    /// [`CoreError::NotRepresentable`]を返します。
    pub fn set_transform_to_projection(&self, matrix: impl Into<MatrixD>) -> Result<(), Error> {
        self.enter();
        // 利用者の変換が`Dx`を使えるように、状態を借りる前に変換する。
        let matrix = matrix.into();
        self.update_projection(|projection| projection.set_matrix(matrix))
    }

    /// ビュー座標を射影後の座標に変換する行列を返します。
    /// `GetTransformToProjectionMatrix`と`GetCameraProjectionMatrix`に当たります。
    pub fn transform_to_projection_matrix(&self) -> MatrixD {
        self.enter()
            .graphics
            .transform(|transform| transform.projection_matrix)
    }

    /// 射影後の座標を画面座標に変換する行列を設定します。`SetTransformToViewport`に当たります。
    ///
    /// [`Dx::camera_screen_center`]は、射影後の原点が移る位置に変わります。
    /// [`Dx::set_camera_screen_center`]か[`Dx::set_draw_3d_scale`]を呼ぶと、行列を作り直します。
    ///
    /// # Errors
    ///
    /// 要素に無限大や非数があるときと、射影後の原点が画面の有限の位置に移らないときは、
    /// [`CoreError::InvalidArgument`]を返します。
    pub fn set_transform_to_viewport(&self, matrix: impl Into<MatrixD>) -> Result<(), Error> {
        let graphics = &self.enter().graphics;
        let matrix = matrix.into();
        graphics.update_transform(|transform| transform.set_viewport(matrix))
    }

    /// 射影後の座標を画面座標に変換する行列を返します。
    /// `GetTransformToViewportMatrix`と`GetCameraViewportMatrix`に当たります。
    pub fn transform_to_viewport_matrix(&self) -> MatrixD {
        self.enter()
            .graphics
            .transform(|transform| transform.viewport)
    }

    /// 描く範囲の全体をDirect3Dのビューポートとしたときの、射影後の座標を画面座標に変換する行列を返します。
    /// `GetTransformToAPIViewportMatrix`と`GetCameraAPIViewportMatrix`に当たります。
    ///
    /// 描く範囲は[`Dx::set_draw_area`]で変わります。
    pub fn transform_to_api_viewport_matrix(&self) -> MatrixD {
        api_viewport_matrix(self.draw_area())
    }

    /// 3D描画の座標変換とカメラを、初期化した直後の状態に戻します。`SetDefTransformMatrix`に当たります。
    ///
    /// 2D描画に使う行列と、[`Dx::set_draw_3d_scale`]の拡大率は変えません。
    ///
    /// 既定のカメラは、z = 0の面の(0, 0)から(描画先の幅, 描画先の高さ)までが、ちょうど描画先の全体に映る位置にあり、
    /// Z軸の正の向きを向きます。Y座標は、描画先の下端が0です。視野角は60度です。
    ///
    /// # Errors
    ///
    /// 通常は失敗しません。行列を作れないときに[`Error::Core`]を返します。
    pub fn set_def_transform_matrix(&self) -> Result<(), Error> {
        let screen_size = self.draw_screen_size();
        self.enter()
            .graphics
            .update_transform(|transform| transform.reset(screen_size))
    }

    /// 3D描画の拡大率を設定します。`SetDraw3DScale`に当たります。
    ///
    /// [`Dx::camera_screen_center`]を中心に拡大します。既定値は1です。画面の大きさや描画先を変えても残ります。
    ///
    /// # Errors
    ///
    /// 0、無限大、非数のときは[`CoreError::InvalidArgument`]を返します。
    pub fn set_draw_3d_scale(&self, scale: f32) -> Result<(), Error> {
        self.enter()
            .graphics
            .update_transform(|transform| transform.set_draw_3d_scale(scale))
    }

    /// ローカル座標を、画面の座標に変換します。`GetTransformPosition`に当たります。
    ///
    /// ワールド行列も掛けます。手前のクリップ面より手前にある座標は画面に映らないため、`None`を返します。
    pub fn transform_position<T: Real>(&self, local_pos: Vector3<T>) -> Option<Vector2<T>> {
        let position = self
            .enter()
            .graphics
            .transform(|transform| transform.local_to_screen(to_f64(local_pos)))?;
        let position = finite(from_f64(position))?;
        Some(Vector2::new(position.x, position.y))
    }

    /// カメラの方を向く、幅が`world_size`の板の、画面での幅を画素の単位で返します。
    /// `GetBillboardPixelSize`に当たります。
    ///
    /// `world_pos`は、板の中心のワールド座標です。視点の後ろにあれば負になります。
    /// 視点と同じ奥行きにあるなどの理由で、大きさが決まらなければ`None`を返します。
    pub fn billboard_pixel_size<T: Real>(&self, world_pos: Vector3<T>, world_size: T) -> Option<T> {
        let size = self.enter().graphics.transform(|transform| {
            transform.billboard_pixel_size(to_f64(world_pos), world_size.to_f64())
        })?;
        Some(T::from_f64(size)).filter(|size| size.is_finite())
    }

    /// ワールド座標をビュー座標に変換します。`ConvWorldPosToViewPos`に当たります。
    ///
    /// 座標が有限でないときと、結果が型の範囲を超えるときは、有限でない成分を含む座標を返します。
    pub fn conv_world_pos_to_view_pos<T: Real>(&self, world_pos: Vector3<T>) -> Vector3<T> {
        self.enter()
            .graphics
            .transform(|transform| from_f64(to_f64(world_pos).transform(&transform.camera.view)))
    }

    /// ワールド座標を画面座標に変換します。`ConvWorldPosToScreenPos`に当たります。
    ///
    /// Z座標が0以上1以下でなければ、クリップ面の外側にあり、画面に映りません。手前のクリップ面までの距離が
    /// 正で、奥のクリップ面がそれより遠い透視投影では、視点の後ろにある座標のZ座標は1より大きくなり、X座標と
    /// Y座標には意味がありません。
    ///
    /// 視点と同じ奥行きにあるなどの理由で、対応する位置がなければ`None`を返します。
    pub fn conv_world_pos_to_screen_pos<T: Real>(
        &self,
        world_pos: Vector3<T>,
    ) -> Option<Vector3<T>> {
        let position = self.enter().graphics.transform(|transform| {
            divide_by_w(transform.world_to_screen(to_f64(world_pos).with_w(1.0)))
        })?;
        finite(from_f64(position))
    }

    /// ワールド座標を、XYZ成分をWで割る前の画面座標に変換します。`ConvWorldPosToScreenPosPlusW`に当たります。
    ///
    /// 座標が有限でないときと、結果が型の範囲を超えるときは、有限でない成分を含む座標を返します。
    pub fn conv_world_pos_to_screen_pos_plus_w<T: Real>(
        &self,
        world_pos: Vector3<T>,
    ) -> Vector4<T> {
        let Vector4 { x, y, z, w } = self
            .enter()
            .graphics
            .transform(|transform| transform.world_to_screen(to_f64(world_pos).with_w(1.0)));
        Vector4::new(
            T::from_f64(x),
            T::from_f64(y),
            T::from_f64(z),
            T::from_f64(w),
        )
    }

    /// 画面座標をワールド座標に変換します。`ConvScreenPosToWorldPos`に当たります。
    ///
    /// Z座標が0なら手前のクリップ面、1なら奥のクリップ面の上の座標になります。透視投影では、その間の
    /// 奥行きはZ座標に比例しません。比例させるには[`Dx::conv_screen_pos_to_world_pos_z_linear`]を使います。
    ///
    /// 行列に逆行列がないなどの理由で、対応する位置がなければ`None`を返します。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) {
    /// use dxrust::Vector;
    ///
    /// // 画面の(320, 240)に映る点は、すべて`near`と`far`を結ぶ線の上にあります。
    /// let near = dx.conv_screen_pos_to_world_pos(Vector::new(320.0, 240.0, 0.0));
    /// let far = dx.conv_screen_pos_to_world_pos(Vector::new(320.0, 240.0, 1.0));
    /// # }
    /// ```
    pub fn conv_screen_pos_to_world_pos<T: Real>(
        &self,
        screen_pos: Vector3<T>,
    ) -> Option<Vector3<T>> {
        let position = self
            .enter()
            .graphics
            .transform(|transform| transform.screen_to_world(to_f64(screen_pos)))?;
        finite(from_f64(position))
    }

    /// 画面座標をワールド座標に変換します。`ConvScreenPosToWorldPos_ZLinear`に当たります。
    ///
    /// [`Dx::conv_screen_pos_to_world_pos`]と違い、視点からの奥行きがZ座標に比例します。たとえば0.5なら、
    /// 手前と奥のクリップ面の中央になります。0から1の範囲の外では、クリップ面の外側の座標になります。
    ///
    /// 行列に逆行列がないなどの理由で、対応する位置がなければ`None`を返します。
    pub fn conv_screen_pos_to_world_pos_z_linear<T: Real>(
        &self,
        screen_pos: Vector3<T>,
    ) -> Option<Vector3<T>> {
        let position = self
            .enter()
            .graphics
            .transform(|transform| transform.screen_to_world_z_linear(to_f64(screen_pos)))?;
        finite(from_f64(position))
    }
}
