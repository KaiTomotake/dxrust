//! シャドウマップの作成と設定、シャドウマップへの描画。

use std::{
    cell::{Cell, RefCell},
    fmt,
    rc::Rc,
};

use dxrust_core::{
    ChannelFormat,
    ChannelType,
    ColorU8,
    Error as CoreError,
    ImageError,
    Rect,
    math::{MatrixD, Real, Vector3, VectorD},
};
#[cfg(feature = "testing")]
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

use super::{
    Graphics,
    GraphicsState,
    batch::rectangle,
    device::FeatureLevel,
    graph::{GraphTexture, image_error},
    graph_options::GraphOptions,
    light::Light,
    lighting::Shadow,
    polygon::check_position,
    render_target::{ScreenOptions, Target, ZBufferBitDepth},
    transform::Transform,
};
use crate::{
    AsyncLoad,
    AsyncLoadTask,
    Dx,
    Error,
    GraphicsError,
    app::Inner,
    handle::{Handle, HandleType, Resource},
};

/// 同時に使うシャドウマップの数。`shadow.hlsl`の`SHADOW_MAP_NUM`と同じ。
pub(super) const SLOT_NUM: usize = 3;

/// `shadow.hlsl`の`Shadow`と同じ並びの値。
pub(super) type ShadowConstants = [[[f32; 4]; 4]; SLOT_NUM];

/// 影の濃さが変わる深度の幅の下限。0で割らないようにする。
const MIN_GRADATION: f32 = 1e-6;

/// 設定できる範囲の、それぞれの軸の長さの下限。原典と同じ値。
const MIN_AREA_SIZE: f64 = 0.00000001;

/// 影を付けるために、光源から見た深度を記録するものです。DxLibのシャドウマップハンドルに当たります。
///
/// [`Dx::make_shadow_map`]で作ります。複製すると、同じシャドウマップを共有します。`==`は、同じシャドウマップかを比べます。
///
/// すべての複製を破棄すると解放します。`DeleteShadowMap`に当たる関数はありません。
/// [`Dx::set_use_shadow_map`]で設定したシャドウマップは、設定を変えるまで残ります。
#[derive(Clone)]
#[doc(alias = "DeleteShadowMap")]
pub struct ShadowMap(Handle<ShadowMapResource>);

impl fmt::Debug for ShadowMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let texture = &self.0.resource().texture;
        f.debug_struct("ShadowMap")
            .field("width", &texture.width)
            .field("height", &texture.height)
            .finish_non_exhaustive()
    }
}

impl PartialEq for ShadowMap {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_resource(&other.0)
    }
}

impl Eq for ShadowMap {}

/// シャドウマップの資源。原典の`SHADOWMAPDATA`に当たる。
struct ShadowMapResource {
    /// 赤の成分に、手前を0、奥を1とする深度を記録する。
    texture: Rc<GraphTexture>,
    setting: Cell<ShadowMapSetting>,
}

impl Resource for ShadowMapResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::ShadowMap);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "大きさ {}x{}", self.texture.width, self.texture.height)
    }

    fn release_device(&self) {
        self.texture.release_device();
        // 内容がなくなるため、次に描くまで影を付けない。
        self.update(|setting| setting.view_projection = None);
    }

    fn restore_device(&self, graphics: &Graphics) -> Result<(), Error> {
        self.texture.restore_device(graphics)
    }
}

#[cfg(feature = "testing")]
impl ShadowMap {
    pub(crate) fn texture(&self, inner: &Inner) -> Result<ID3D11Texture2D, Error> {
        Ok(self.0.get(inner)?.texture.gpu()?.texture.clone())
    }
}

impl ShadowMapResource {
    fn update(&self, update: impl FnOnce(&mut ShadowMapSetting)) {
        let mut setting = self.setting.get();
        update(&mut setting);
        self.setting.set(setting);
    }
}

#[derive(Debug, Clone, Copy)]
struct ShadowMapSetting {
    /// 光の進む向き。長さは1。
    light_direction: VectorD,
    /// 記録する範囲の、座標が最小の角と最大の角。`None`なら、カメラに映る範囲から決める。
    draw_area: Option<(VectorD, VectorD)>,
    adjust_depth: f32,
    gradation: f32,
    blur: u32,
    /// 最後に描いたときの、ワールド座標を射影後の座標に変換する行列。描いていなければ`None`。
    view_projection: Option<MatrixD>,
}

impl Default for ShadowMapSetting {
    fn default() -> Self {
        Self {
            light_direction: VectorD::new(0.0, -1.0, 0.0),
            draw_area: None,
            adjust_depth: 0.002,
            gradation: 0.0007,
            blur: 0,
            view_projection: None,
        }
    }
}

/// 光源から見たときの、ビュー行列と射影行列。
#[derive(Debug, PartialEq)]
struct LightMatrices {
    view: MatrixD,
    projection: MatrixD,
}

impl LightMatrices {
    /// `direction`(長さは1)に進む平行光から見て、`corners`がすべて入る、最も小さい範囲を映す行列。
    ///
    /// 範囲に大きさがないときと、大きすぎて表せないときは`None`を返す。
    /// 原典の`NS_SetShadowMapLightDirection`と`Graphics_ShadowMap_RefreshMatrix`に当たる。
    fn new(direction: VectorD, corners: &[VectorD; 8]) -> Option<Self> {
        let front = direction;
        let mut right = VectorD::new(0.0, 1.0, 0.0).cross(front);
        if right.square_size() <= 0.0000001 {
            // 真上か真下を向いている。
            right = VectorD::new(1.0, 0.0, 0.0).cross(front);
        }
        let up = front.cross(right).normalize()?;
        let right = right.normalize()?;

        let range = |axis: VectorD| {
            let distances = corners.map(|corner| corner.dot(axis));
            let min = distances.into_iter().fold(f64::INFINITY, f64::min);
            let max = distances.into_iter().fold(f64::NEG_INFINITY, f64::max);
            (min, max - min)
        };
        let ((left, width), (bottom, height), (near, depth)) =
            (range(right), range(up), range(front));
        let scale = VectorD::new(2.0 / width, 2.0 / height, 1.0 / depth);
        let is_valid = |value: f64| value.is_finite() && value > 0.0;
        if ![width, height, depth, scale.x, scale.y, scale.z]
            .into_iter()
            .all(is_valid)
        {
            return None;
        }
        let position = right * (left + width / 2.0) + up * (bottom + height / 2.0) + front * near;
        Some(Self {
            view: MatrixD::to_axes(right, up, front, position),
            projection: MatrixD::scaling(scale),
        })
    }

    fn view_projection(&self) -> MatrixD {
        self.view * self.projection
    }
}

/// `min`と`max`を角とする、軸に平行な箱の8つの角。
fn box_corners((min, max): (VectorD, VectorD)) -> [VectorD; 8] {
    std::array::from_fn(|index| {
        let select = |bit: usize, min, max| if index & bit == 0 { min } else { max };
        VectorD::new(
            select(1, min.x, max.x),
            select(2, min.y, max.y),
            select(4, min.z, max.z),
        )
    })
}

/// カメラに`area`の範囲が映るときに記録する範囲の、8つの角。位置が決まらなければ`None`を返す。
///
/// 画面に映らないものも影を落とせるように、映る範囲を、左右と上下に、奥のクリップ面での幅と高さの半分ずつ、
/// 手前に、クリップ面の間の距離だけ広げる。原典の`NS_ShadowMap_DrawSetup`と同じ。
fn camera_corners(transform: &Transform, area: Rect) -> Option<[VectorD; 8]> {
    let [left, top, right, bottom] = [area.left, area.top, area.right, area.bottom].map(f64::from);
    let point = |x, y, z| transform.screen_to_world(VectorD::new(x, y, z));
    let right_half = (point(right, 0.0, 1.0)? - point(left, 0.0, 1.0)?) * 0.5;
    let up_half = (point(0.0, top, 1.0)? - point(0.0, bottom, 1.0)?) * 0.5;
    let depth = point(0.0, 0.0, 1.0)? - point(0.0, 0.0, 0.0)?;

    let mut corners = [VectorD::new(0.0, 0.0, 0.0); 8];
    for (index, corner) in corners.iter_mut().enumerate() {
        let (x, to_side) = if index & 1 == 0 {
            (left, right_half * -1.0)
        } else {
            (right, right_half)
        };
        let (y, to_edge) = if index & 2 == 0 {
            (top, up_half)
        } else {
            (bottom, up_half * -1.0)
        };
        let is_far = index & 4 != 0;
        *corner = point(x, y, f64::from(u8::from(is_far)))? + to_side + to_edge;
        if !is_far {
            *corner -= depth;
        }
    }
    Some(corners)
}

/// 描くときに使うシャドウマップ。
pub(super) type Slots = RefCell<[Option<ShadowMap>; SLOT_NUM]>;

/// スロットの番号を確かめる。
fn check_slot(slot: usize) -> Result<usize, CoreError> {
    if slot < SLOT_NUM {
        Ok(slot)
    } else {
        Err(CoreError::invalid_argument(
            "slot",
            "0から2までの番号にしてください",
        ))
    }
}

/// 深度を記録する画像を作る設定。
fn shadow_map_options() -> Result<GraphOptions, Error> {
    Ok(GraphOptions {
        draw_valid: Some(ScreenOptions {
            alpha_channel: false,
            channel_format: ChannelFormat::new(1, ChannelType::F16).map_err(image_error)?,
            z_buffer: Some(ZBufferBitDepth::Bit16),
            ..Default::default()
        }),
        ..Default::default()
    })
}

impl ShadowMap {
    /// `texture`は、`shadow_map_options`で作ったもの。
    fn new(inner: &Inner, texture: GraphTexture) -> Self {
        let resource = ShadowMapResource {
            texture: Rc::new(texture),
            setting: Cell::default(),
        };
        Self(Handle::new(inner, resource))
    }
}

impl AsyncLoad<'_> {
    /// [`Dx::make_shadow_map`]の、別のスレッドで行う版です。
    pub fn make_shadow_map(&self, width: u32, height: u32) -> AsyncLoadTask<ShadowMap> {
        let prepare = || {
            let level = self.dx.enter().graphics.get()?.device.feature_level;
            check_feature_level(level)?;
            Ok((self.dx.graph_support()?, shadow_map_options()?))
        };
        self.start(
            prepare(),
            move |_, (support, options)| {
                let surfaces = support.empty_surfaces(width, height, &options)?;
                Ok((surfaces, options))
            },
            |dx, (surfaces, options)| {
                let inner = dx.enter();
                let texture = GraphTexture::new(&*inner.graphics.get()?, &surfaces, &options)?;
                Ok(ShadowMap::new(inner, texture))
            },
        )
    }
}

/// シャドウマップを使えるデバイスかを確かめる。影の計算が、機能レベル9のシェーダーの命令数の上限に収まらない。
fn check_feature_level(level: FeatureLevel) -> Result<(), GraphicsError> {
    let required = FeatureLevel::Level10_0;
    if level < required {
        return Err(GraphicsError::UnsupportedFeatureLevel { required });
    }
    Ok(())
}

/// 影の濃さが変わる深度の幅の逆数。0でも有限の値にする。
fn sharpness(gradation: f32) -> f32 {
    gradation.max(MIN_GRADATION).recip()
}

fn check_not_negative(name: &'static str, value: f32) -> Result<f32, CoreError> {
    if value.is_finite() && value >= 0.0 {
        Ok(value)
    } else {
        Err(CoreError::invalid_argument(
            name,
            "0以上の有限の値にしてください",
        ))
    }
}

impl Graphics {
    #[cfg(feature = "testing")]
    pub(crate) fn holds_shadow_map(&self) -> bool {
        self.batch.holds_shadow_map()
    }

    /// 影を付けるシャドウマップがあるか。まだ描いていないシャドウマップは、設定しても影を付けない。
    pub(super) fn uses_shadow_map(&self) -> bool {
        self.shadow_maps.borrow().iter().flatten().any(|map| {
            let setting = map.0.resource().setting.get();
            setting.view_projection.is_some()
        })
    }

    /// 影の計算に使う値。影を付けないなら`None`。`inverse_view`は、ビュー座標をワールド座標に変換する行列。
    pub(super) fn shadow(&self, inverse_view: &MatrixD) -> Option<Shadow> {
        if !self.uses_shadow_map() {
            return None;
        }
        let mut shadow = Shadow {
            constants: ShadowConstants::default(),
            maps: Default::default(),
        };
        let slots = self.shadow_maps.borrow();
        for ((map, constants), texture) in slots
            .iter()
            .zip(&mut shadow.constants)
            .zip(&mut shadow.maps)
        {
            let Some(map) = map else { continue };
            let resource = map.0.resource();
            let setting = resource.setting.get();
            let Some(view_projection) = setting.view_projection else {
                continue;
            };
            let Ok(gpu) = resource.texture.gpu() else {
                continue;
            };
            // 原点から遠くてもずれないように、行列を`f64`で1つにまとめる。
            let columns = (*inverse_view * view_projection).transpose().m;
            let columns = columns.map(|column| column.map(|value| value as f32));
            if !columns.iter().flatten().all(|value| value.is_finite()) {
                // 記録した範囲は、カメラから、`f32`で表せないほど遠い。
                continue;
            }
            let [x, y, z, _] = columns;
            let sharpness = sharpness(setting.gradation);
            *constants = [x, y, z, [setting.adjust_depth, sharpness, 1.0, 0.0]];
            *texture = Some(gpu.view.clone());
        }
        Some(shadow)
    }
}

/// シャドウマップに描いている間の状態。破棄すると、描く前の状態に戻す。
struct Drawing<'a> {
    state: &'a GraphicsState,
    graphics: &'a Graphics,
    /// 描く前の、描画先、カメラと行列、描く範囲。戻した後は`None`。
    saved: Option<(Target, Transform, Option<Rect>)>,
}

impl<'a> Drawing<'a> {
    /// 描画先を`target`に、カメラと行列を`transform`にする。先に`Graphics::resolve_target`を呼ぶ。
    fn begin(
        state: &'a GraphicsState,
        graphics: &'a Graphics,
        target: Target,
        transform: Transform,
    ) -> Self {
        let mut setting = state.draw_setting.get();
        let area = setting.area.take();
        state.draw_setting.set(setting);
        let saved = (
            graphics.target.replace(target),
            state.transform.replace(transform),
            area,
        );
        Self {
            state,
            graphics,
            saved: Some(saved),
        }
    }
}

impl Drop for Drawing<'_> {
    fn drop(&mut self) {
        // 描くのに失敗して残っているものを、元の描画先に描かない。
        self.graphics.batch.discard();
        if let Some((target, transform, area)) = self.saved.take() {
            self.graphics.target.replace(target);
            self.state.transform.replace(transform);
            let mut setting = self.state.draw_setting.get();
            setting.area = area;
            self.state.draw_setting.set(setting);
        }
    }
}

/// シャドウマップの関数です。
///
/// 影は、次の手順で付けます。
///
/// 1. [`Dx::make_shadow_map`]で、シャドウマップを作ります。
/// 2. [`Dx::set_shadow_map_light_direction`]で、光の向きを設定します。[`Dx::set_light_direction`]などで設定する、ライトの
///    向きと同じにしてください。
/// 3. [`Dx::shadow_map_draw`]に渡した関数の中で、影を落とすものを描きます。
/// 4. [`Dx::set_use_shadow_map`]で、シャドウマップを使う設定にして、影を受けるものを描きます。
///
/// 影が付くのは、ライトの計算をする3D描画([`Dx::set_use_lighting`])だけです。影の中では、ライトの拡散反射光と
/// 鏡面反射光がなくなり、環境光は残ります。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{ColorU8, Vector};
///
/// let direction = Vector::new(0.5, -1.0, 0.5);
/// let shadow_map = dx.make_shadow_map(1024, 1024)?;
/// dx.set_light_direction(direction)?;
/// dx.set_shadow_map_light_direction(&shadow_map, direction)?;
/// dx.set_shadow_map_draw_area(
///     &shadow_map,
///     Vector::new(-1000.0, -1.0, -1000.0),
///     Vector::new(1000.0, 1000.0, 1000.0),
/// )?;
///
/// let draw_scene = || {
///     let color = ColorU8::new(255, 255, 255, 255);
///     dx.draw_sphere_3d(Vector::new(0.0, 200.0, 0.0), 80.0, 32, color, true)?;
///     dx.draw_cube_3d(Vector::new(-900.0, -1.0, -900.0), Vector::new(900.0, 0.0, 900.0), color, true)
/// };
/// dx.shadow_map_draw(&shadow_map, draw_scene)?;
/// dx.set_use_shadow_map(0, Some(&shadow_map))?;
/// draw_scene()?;
/// dx.set_use_shadow_map(0, None)?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// ほかに説明がなければ、終了した[`Dx`]か別の[`Dx`]で作ったシャドウマップのとき、[`Error::HandleOwnerMismatch`]を返します。
/// 失敗した関数は、設定を変えません。
impl Dx {
    /// シャドウマップを作ります。`MakeShadowMap`に当たります。
    ///
    /// `width`と`height`は、深度を記録する画素の数です。大きいほど、影の輪郭が細かくなります。
    ///
    /// # Errors
    ///
    /// - 大きさが0か、扱える上限([`Dx::make_graph`]と同じ)を超えるとき: [`ImageError::InvalidSize`](crate::ImageError::InvalidSize)
    /// - 機能レベル10.0未満のとき: [`GraphicsError::UnsupportedFeatureLevel`]
    /// - 描画を使わない設定のときと、作れないとき: [`Error::Graphics`]
    pub fn make_shadow_map(&self, width: u32, height: u32) -> Result<ShadowMap, Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        check_feature_level(graphics.device.feature_level)?;
        let options = shadow_map_options()?;
        let texture = GraphTexture::empty(&graphics, width, height, &options)?;
        Ok(ShadowMap::new(inner, texture))
    }

    /// 影を作る光の進む向きを設定します。`SetShadowMapLightDirection`に当たります。
    ///
    /// 長さは結果に影響しません。既定値は、真下に向かう`(0, -1, 0)`です。次に[`Dx::shadow_map_draw`]で描くときから
    /// 使います。
    ///
    /// ライトの設定とは別です。影を作れるのは、この向きに進む平行光だけです。
    ///
    /// # Errors
    ///
    /// 無限大か非数があるときと、長さが0のときは、[`CoreError::InvalidArgument`]を返します。
    pub fn set_shadow_map_light_direction<T: Real>(
        &self,
        shadow_map: &ShadowMap,
        direction: Vector3<T>,
    ) -> Result<(), Error> {
        let resource = shadow_map.0.get(self.enter())?;
        let direction = check_position("direction", direction)?;
        let direction = direction.normalize().ok_or(CoreError::invalid_argument(
            "direction",
            "長さが0でない向きにしてください",
        ))?;
        resource.update(|setting| setting.light_direction = direction);
        Ok(())
    }

    /// シャドウマップに記録する範囲を、ワールド座標の軸に平行な箱で設定します。`SetShadowMapDrawArea`に当たります。
    ///
    /// 影を落とすものと影を受けるものが入る、なるべく小さい範囲にしてください。小さいほど、影の輪郭が細かくなり、
    /// 位置も正確になります。範囲の外には、影が付きません。次に[`Dx::shadow_map_draw`]で描くときから使います。
    ///
    /// `min`と`max`の成分の大小が逆なら、入れ替えます。
    ///
    /// 設定しなければ、[`Dx::shadow_map_draw`]を呼んだときにカメラに映る範囲を、手前と上下左右に広げた範囲を使います。
    ///
    /// # Errors
    ///
    /// 無限大か非数があるときと、どれかの軸の長さが0.00000001より小さいときは、[`CoreError::InvalidArgument`]を返します。
    pub fn set_shadow_map_draw_area<T: Real>(
        &self,
        shadow_map: &ShadowMap,
        min: Vector3<T>,
        max: Vector3<T>,
    ) -> Result<(), Error> {
        let resource = shadow_map.0.get(self.enter())?;
        let (a, b) = (check_position("min", min)?, check_position("max", max)?);
        let min = VectorD::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z));
        let max = VectorD::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z));
        let size = max - min;
        if [size.x, size.y, size.z]
            .into_iter()
            .any(|size| size < MIN_AREA_SIZE)
        {
            let reason = "すべての軸で、0.00000001以上離してください";
            return Err(CoreError::invalid_argument("min, max", reason).into());
        }
        resource.update(|setting| setting.draw_area = Some((min, max)));
        Ok(())
    }

    /// [`Dx::set_shadow_map_draw_area`]の設定を取り消します。`ResetShadowMapDrawArea`に当たります。
    pub fn reset_shadow_map_draw_area(&self, shadow_map: &ShadowMap) -> Result<(), Error> {
        let resource = shadow_map.0.get(self.enter())?;
        resource.update(|setting| setting.draw_area = None);
        Ok(())
    }

    /// 影になるかを調べるときに、シャドウマップの深度に足す値を設定します。`SetShadowMapAdjustDepth`に当たります。
    ///
    /// 深度は、記録する範囲の手前が0、奥が1です。既定値は0.002です。小さすぎると、光の当たる面に縞模様の影が付きます。
    /// 大きすぎると、影が、影を落とすものから離れます。
    ///
    /// 後から描くものに適用されます。シャドウマップを描き直す必要はありません。
    ///
    /// # Errors
    ///
    /// 無限大か非数のとき、[`CoreError::InvalidArgument`]を返します。
    pub fn set_shadow_map_adjust_depth(
        &self,
        shadow_map: &ShadowMap,
        depth: f32,
    ) -> Result<(), Error> {
        let resource = shadow_map.0.get(self.enter())?;
        if !depth.is_finite() {
            return Err(CoreError::invalid_argument("depth", "有限の値にしてください").into());
        }
        resource.update(|setting| setting.adjust_depth = depth);
        Ok(())
    }

    /// 影の縁で、明るさがだんだん変わる深度の幅を設定します。DxLibの内部にある`SetShadowMapGradationParam`に当たります。
    ///
    /// 面の深度が、[`Dx::set_shadow_map_adjust_depth`]の値を足したシャドウマップの深度より`depth`以上奥なら影になり、
    /// 手前なら影になりません。その間は滑らかに変わります。
    /// 0にすると、境目がはっきりします。既定値は0.0007です。
    ///
    /// 後から描くものに適用されます。シャドウマップを描き直す必要はありません。
    ///
    /// # Errors
    ///
    /// 負の値か、無限大か、非数のとき、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "SetShadowMapGradationParam")]
    pub fn set_shadow_map_gradation_param(
        &self,
        shadow_map: &ShadowMap,
        depth: f32,
    ) -> Result<(), Error> {
        let resource = shadow_map.0.get(self.enter())?;
        let depth = check_not_negative("depth", depth)?;
        resource.update(|setting| setting.gradation = depth);
        Ok(())
    }

    /// 描き終えたシャドウマップをぼかす強さを設定します。DxLibの内部にある`SetShadowMapBlurParam`に当たります。
    ///
    /// 0(既定値)なら、ぼかしません。`param`は、[`GraphFilter::Gauss`](crate::GraphFilter::Gauss)の`param`と同じです。
    /// 幅は[`GaussPixelWidth::Pixel8`](crate::GaussPixelWidth::Pixel8)になります。次に[`Dx::shadow_map_draw`]で描くときから使います。
    ///
    /// ぼかすのは深度なので、影の輪郭がぼけるのは、[`Dx::set_shadow_map_gradation_param`]で、明るさが変わる幅を、
    /// 影を落とすものと受けるものの深度の差と同じくらいまで広げたときです。
    #[doc(alias = "SetShadowMapBlurParam")]
    pub fn set_shadow_map_blur_param(
        &self,
        shadow_map: &ShadowMap,
        param: u32,
    ) -> Result<(), Error> {
        let resource = shadow_map.0.get(self.enter())?;
        resource.update(|setting| setting.blur = param);
        Ok(())
    }

    /// シャドウマップに、影を落とすものを描きます。`ShadowMap_DrawSetup`と`ShadowMap_DrawEnd`に当たります。
    ///
    /// シャドウマップを消してから、`draw`を呼びます。`draw`の中で3D描画の関数を呼ぶと、描いたものの深度を、
    /// [`Dx::set_shadow_map_light_direction`]の向きから見て記録します。`draw`から戻ると、`Error`を返したときも、必ず
    /// 描画を終え、描画先、描く範囲、カメラ、ワールド行列などを、呼び出す前の状態に戻します。
    ///
    /// 記録されるのは、光源に最も近い面です。次の設定で変わります。
    ///
    /// - カリング([`Dx::set_use_back_culling`])と、アルファテスト([`Dx::set_draw_alpha_test`])
    /// - 透過して描くか、ブレンドモードを設定していれば、不透明度が半分より小さい画素は、影を落としません。
    ///   不透明度は、画像、頂点の色、ブレンドモードの値から求めます。ほかの点は、ブレンドモードによりません。
    ///   [`BlendMode::DestColor`](crate::BlendMode::DestColor)で、不透明度を255にして描くと、
    ///   画面には見えないものの影だけを落とせます。
    ///
    /// Zバッファ、色、ライト、フォグの設定は、結果に影響しません。
    ///
    /// `draw`の中では、次の点に注意してください。
    ///
    /// - ワールド行列は、単位行列から始まります。
    /// - 2D描画の関数、利用者のシェーダーで描く関数、描画先を替えるか塗りつぶす関数、Zバッファを消す関数、
    ///   カメラを設定する関数、[`Dx::screen_flip`]、画面の大きさを変える関数、この関数は、
    ///   [`GraphicsError::ShadowMapDrawing`]を返します。
    /// - [`Dx::set_render_target_to_shader`]の番号の1以降の描画先は設定できます。記録には影響せず、描き終えても残ります。
    /// - このシャドウマップの設定を変えると、次に描くときから使います。
    ///
    /// # Errors
    ///
    /// - `draw`が`Error`を返したときは、そのエラー。シャドウマップには、それまでに描いたものが、ぼかさずに残ります。
    ///   次に描くまで、その内容で影が付きます。
    /// - シャドウマップに描いている間に呼んだとき: [`GraphicsError::ShadowMapDrawing`]
    /// - 記録する範囲に大きさがないときと、大きすぎて表せないとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったシャドウマップのとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のときと、描くのに失敗したとき: [`Error::Graphics`]
    #[doc(alias = "ShadowMap_DrawSetup")]
    #[doc(alias = "ShadowMap_DrawEnd")]
    pub fn shadow_map_draw(
        &self,
        shadow_map: &ShadowMap,
        draw: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resource = shadow_map.0.get(inner)?;
        let graphics = inner.graphics.get()?;
        graphics.check_not_shadow_map()?;
        let state = &inner.graphics;
        let screen =
            (resource.texture.screen()?).ok_or(image_error(ImageError::UnsupportedFormat))?;

        let setting = resource.setting.get();
        let corners = match setting.draw_area {
            Some(area) => Some(box_corners(area)),
            None => {
                let size = graphics.target.borrow().screen.size();
                let area = state.draw_setting.get().area_in(size);
                state.transform(|transform| camera_corners(transform, area))
            }
        };
        let matrices = corners
            .and_then(|corners| LightMatrices::new(setting.light_direction, &corners))
            .ok_or(CoreError::invalid_argument(
                "shadow_map",
                "記録する範囲が決まりません。`set_shadow_map_draw_area`で範囲を設定してください",
            ))?;
        let transform =
            Transform::with_matrices(screen.size(), matrices.view, matrices.projection)?;
        // 影を付ける図形が残っていれば、シャドウマップを変える前に描く。
        graphics.resolve_target()?;

        let target = Target::shadow_map(graphics.draw_screen(), &screen);
        let drawing = Drawing::begin(state, &graphics, target, transform);
        if let Some(z_buffer) = screen.z_buffer() {
            z_buffer.clear(&graphics.device);
        }
        // SAFETY: ビューは、このコンテキストと同じデバイスで作った。
        unsafe {
            graphics
                .context()
                .ClearRenderTargetView(&screen.target_view, &[1.0; 4]);
        }
        resource.update(|setting| setting.view_projection = Some(matrices.view_projection()));
        let result = draw();
        // `draw`が失敗しても、それまでに描いたものを記録する。
        let rendered = graphics.render_vertex();
        drop(drawing);
        result?;
        rendered?;
        if setting.blur > 0 {
            graphics.blur(&resource.texture, setting.blur)?;
        }
        Ok(())
    }

    /// 影を付けるために使うシャドウマップを設定します。`SetUseShadowMap`に当たります。
    ///
    /// `slot`は0から2までの番号です。3つまでを同時に使えます。`None`(既定値)なら、その番号のシャドウマップを使いません。
    /// 複数を使うと、どれか1つでも影になる位置が影になります。近くと遠くで記録する範囲を分けるときなどに使います。
    ///
    /// 後から描くものに適用されます。まだ[`Dx::shadow_map_draw`]で描いていないシャドウマップは、影を付けません。
    /// 使う設定のまま[`Dx::shadow_map_draw`]で描き直してもかまいません。
    ///
    /// 影を付けるときは、[`Dx::set_use_pixel_lighting`]が`false`でも、ライトを画素ごとに計算します。
    ///
    /// # Errors
    ///
    /// - `slot`が3以上のとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったシャドウマップのとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のとき: [`GraphicsError::Disabled`]
    /// - 先に呼んだ描画に失敗したとき: [`Error::Graphics`]
    pub fn set_use_shadow_map(
        &self,
        slot: usize,
        shadow_map: Option<&ShadowMap>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let slot = check_slot(slot)?;
        if let Some(shadow_map) = shadow_map {
            shadow_map.0.get(inner)?;
        }
        let graphics = inner.graphics.get()?;
        if graphics.shadow_maps.borrow()[slot].as_ref() == shadow_map {
            return Ok(());
        }
        // 前のシャドウマップを使って描くものを先に描き、`Batch`に残さない。
        graphics.render_vertex()?;
        graphics.batch.clear_lighting();
        let old = std::mem::replace(
            &mut graphics.shadow_maps.borrow_mut()[slot],
            shadow_map.cloned(),
        );
        // 解放の処理を、借用が終わってからする。
        drop(old);
        Ok(())
    }

    /// 最後に[`Dx::shadow_map_draw`]で描いたときの、ワールド座標を射影後の座標に変換する行列を返します。
    /// `GetShadowMapViewProjectionMatrix`に当たります。
    ///
    /// 射影後の座標は、シャドウマップの左端が-1、右端が1、下端が-1、上端が1、手前が0、奥が1です。まだ描いていなければ
    /// `None`を返します。
    pub fn shadow_map_view_projection_matrix(
        &self,
        shadow_map: &ShadowMap,
    ) -> Result<Option<MatrixD>, Error> {
        let resource = shadow_map.0.get(self.enter())?;
        Ok(resource.setting.get().view_projection)
    }

    /// シャドウマップの内容を、画面の座標の`(x1, y1)`から`(x2, y2)`までの大きさで描きます。
    /// `TestDrawShadowMap`に当たります。
    ///
    /// 記録した内容を目で確かめるための関数です。深度は、赤の明るさになります。手前ほど暗く、何も描いていない所は最も明るくなります。
    ///
    /// 2D描画のブレンドモードなどの設定を使います。輝度([`Dx::set_draw_bright`])と、ブレンドモードに付ける不透明度は使いません。
    ///
    /// # Errors
    ///
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったシャドウマップのとき: [`Error::HandleOwnerMismatch`]
    /// - シャドウマップに描いている間に呼んだとき: [`GraphicsError::ShadowMapDrawing`]
    /// - 描画を使わない設定のときと、描くのに失敗したとき: [`Error::Graphics`]
    pub fn test_draw_shadow_map(
        &self,
        shadow_map: &ShadowMap,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resource = shadow_map.0.get(inner)?;
        let graphics = inner.graphics.get()?;
        let state = inner.graphics.draw_setting.get().graph_state(None, true);
        let vertices = rectangle(
            [x1, y1, x2, y2].map(|value| value as f32),
            [0.0, 0.0, 1.0, 1.0],
            ColorU8::new(255, 255, 255, 255),
        );
        Ok(graphics.draw_vertices(&state, &resource.texture.gpu()?.view, &vertices)?)
    }

    /// 既定のライトに、`slot`のシャドウマップで影を付けるかを設定します。`SetLightUseShadowMap`に当たります。
    ///
    /// `slot`は、[`Dx::set_use_shadow_map`]の番号です。既定値は、すべての番号で`true`です。
    /// ライトごとに違うシャドウマップを使うときに、ほかのライトのシャドウマップの番号を`false`にします。
    ///
    /// # Errors
    ///
    /// `slot`が3以上のとき、[`CoreError::InvalidArgument`]を返します。
    pub fn set_light_use_shadow_map(&self, slot: usize, use_shadow_map: bool) -> Result<(), Error> {
        self.update_default_light(|param| {
            param.use_shadow_maps[check_slot(slot)?] = use_shadow_map;
            Ok(())
        })
    }

    /// ライトに、`slot`のシャドウマップで影を付けるかを設定します。`SetLightUseShadowMapHandle`に当たります。
    ///
    /// ほかの動作とエラーは、[`Dx::set_light_use_shadow_map`]と同じです。終了した[`Dx`]か別の[`Dx`]で作ったライトのときは、
    /// [`Error::HandleOwnerMismatch`]を返します。
    pub fn set_light_use_shadow_map_handle(
        &self,
        light: &Light,
        slot: usize,
        use_shadow_map: bool,
    ) -> Result<(), Error> {
        self.update_light(light, |param| {
            param.use_shadow_maps[check_slot(slot)?] = use_shadow_map;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 機能レベル10_0以上で使える() {
        use FeatureLevel::*;
        let required = Level10_0;
        for level in [Level9_1, Level9_2, Level9_3] {
            assert_eq!(
                check_feature_level(level),
                Err(GraphicsError::UnsupportedFeatureLevel { required })
            );
        }
        for level in [Level10_0, Level10_1, Level11_0, Level11_1] {
            assert_eq!(check_feature_level(level), Ok(()));
        }
    }

    #[test]
    fn 影の濃さが変わる幅が0でも計算できる() {
        assert_eq!(sharpness(0.25), 4.0);
        assert_eq!(sharpness(0.0007), 1.0 / 0.0007);
        for gradation in [0.0, f32::MIN_POSITIVE, 1e-40] {
            let sharpness = sharpness(gradation);
            // 深度の差がなければ影にならず、16ビットの小数の深度の、0.5から1の間の最小の差(2^-11)があれば影になる。
            assert_eq!(0.0 * sharpness + 1.0, 1.0);
            assert!(-(2.0_f32.powi(-11)) * sharpness + 1.0 <= 0.0);
        }
    }

    #[test]
    fn 範囲に大きさがないか大きすぎれば行列を求めない() {
        let direction = VectorD::new(0.0, -1.0, 0.0);
        let point = VectorD::new(1.0, 2.0, 3.0);
        let new = |max| LightMatrices::new(direction, &box_corners((point, max)));
        assert!(new(VectorD::new(2.0, 3.0, 4.0)).is_some());
        for max in [
            point,
            VectorD::new(1.0, 3.0, 4.0),
            VectorD::new(2.0, 2.0, 4.0),
            VectorD::new(2.0, 3.0, 3.0),
            VectorD::new(f64::INFINITY, 3.0, 4.0),
            VectorD::new(f64::NAN, 3.0, 4.0),
        ] {
            assert_eq!(new(max), None, "{max:?}");
        }
    }
}
