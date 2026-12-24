//! ライトの作成と設定。

use std::{
    cell::{Cell, OnceCell, RefCell},
    f32::consts::TAU,
    fmt,
};

use dxrust_core::{
    ColorF,
    Error as CoreError,
    math::{Real, Vector3, VectorD},
};

use super::{
    material::{MaterialSetting, check_color},
    polygon::check_position,
    shadow_map,
};
use crate::{
    Dx,
    Error,
    app::Inner,
    handle::{Handle, HandleType, Resource, WeakHandle},
};

/// ライトの種類です。DxLibの`DX_LIGHTTYPE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[doc(alias = "DX_LIGHTTYPE")]
pub enum LightType {
    /// 太陽のように、どこでも同じ向きと強さで照らす光(平行光源、ディレクショナルライト)。
    #[doc(alias = "DX_LIGHTTYPE_DIRECTIONAL")]
    Directional,
    /// 1点から、向きと角度で決まる円錐の内側だけを照らす光(スポットライト)。
    #[doc(alias = "DX_LIGHTTYPE_SPOT")]
    Spot,
    /// 1点から、すべての向きを照らす光(点光源、ポイントライト)。
    #[doc(alias = "DX_LIGHTTYPE_POINT")]
    Point,
}

/// 光が届く距離と、距離による弱まり方です。
///
/// 光の強さは、距離を`d`とすると、`1 / (atten0 + atten1 * d + atten2 * d * d)`倍になります。
/// 弱まらないようにするには、`atten0`を1.0、`atten1`と`atten2`を0.0にします。
///
/// 点光源とスポットライトで使います。既定値は、DxLibと同じ、`range`が2000.0、`atten0`が0.1、ほかが0.0です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightRangeAtten {
    /// 光が届く距離。これより遠くには届きません。
    pub range: f32,
    /// 距離によらない係数。
    pub atten0: f32,
    /// 距離に比例する係数。
    pub atten1: f32,
    /// 距離の2乗に比例する係数。
    pub atten2: f32,
}

impl Default for LightRangeAtten {
    fn default() -> Self {
        Self {
            range: 2000.0,
            atten0: 0.1,
            atten1: 0.0,
            atten2: 0.0,
        }
    }
}

impl LightRangeAtten {
    fn check(self) -> Result<Self, CoreError> {
        let attens = [self.atten0, self.atten1, self.atten2];
        let is_valid = |value: f32| value.is_finite() && value >= 0.0;
        if !is_valid(self.range) || !attens.into_iter().all(is_valid) {
            let reason = "距離と係数は、0以上の有限の値にしてください";
            return Err(CoreError::invalid_argument("range_atten", reason));
        }
        // 非正規化数は、GPUでは0になる。
        if !attens.into_iter().any(f32::is_normal) {
            let reason = "係数のどれかを、0より大きく、極端に小さくない値にしてください";
            return Err(CoreError::invalid_argument("range_atten", reason));
        }
        Ok(self)
    }
}

/// ライトの設定。原典の`LIGHTPARAM`に当たる。
#[derive(Debug, Clone, Copy)]
pub(super) struct LightParam {
    enable: bool,
    pub(super) light_type: LightType,
    pub(super) diffuse: ColorF,
    pub(super) specular: ColorF,
    pub(super) ambient: ColorF,
    /// 長さは1。
    pub(super) direction: VectorD,
    pub(super) position: VectorD,
    pub(super) range_atten: LightRangeAtten,
    /// スポットライトの、光が届く範囲と、弱まらない範囲の角度。
    pub(super) angles: (f32, f32),
    /// スロットごとの、シャドウマップの影を付けるか。
    pub(super) use_shadow_maps: [bool; shadow_map::SLOT_NUM],
}

impl Default for LightParam {
    fn default() -> Self {
        let one = ColorF::new(1.0, 1.0, 1.0, 1.0);
        // 原典の既定のライトの向き。(1, -1, 1)と同じ向きになる。
        let component = 3.0_f64.sqrt().recip();
        Self {
            enable: true,
            light_type: LightType::Directional,
            diffuse: one,
            specular: one,
            ambient: ColorF::new(0.33, 0.33, 0.33, 0.33),
            direction: VectorD::new(component, -component, component),
            position: VectorD::new(0.0, 0.0, 0.0),
            range_atten: LightRangeAtten::default(),
            angles: (2.0, 2.0),
            use_shadow_maps: [true; shadow_map::SLOT_NUM],
        }
    }
}

impl LightParam {
    fn set_direction<T: Real>(&mut self, direction: Vector3<T>) -> Result<(), CoreError> {
        let direction = check_position("direction", direction)?;
        self.direction = direction.normalize().ok_or(CoreError::invalid_argument(
            "direction",
            "長さが0でない向きにしてください",
        ))?;
        Ok(())
    }

    fn set_position<T: Real>(&mut self, position: Vector3<T>) -> Result<(), CoreError> {
        self.position = check_position("position", position)?;
        Ok(())
    }

    fn set_range_atten(&mut self, range_atten: LightRangeAtten) -> Result<(), CoreError> {
        self.range_atten = range_atten.check()?;
        Ok(())
    }

    fn set_angles(&mut self, out_angle: f32, in_angle: f32) -> Result<(), CoreError> {
        if !(0.0..=TAU).contains(&out_angle) {
            let reason = "0から2πまでの値にしてください";
            return Err(CoreError::invalid_argument("out_angle", reason));
        }
        if !(0.0..=out_angle).contains(&in_angle) {
            let reason = "0から`out_angle`までの値にしてください";
            return Err(CoreError::invalid_argument("in_angle", reason));
        }
        self.angles = (out_angle, in_angle);
        Ok(())
    }

    fn set_dir<T: Real>(&mut self, direction: Vector3<T>) -> Result<(), CoreError> {
        self.light_type = LightType::Directional;
        self.set_direction(direction)
    }

    fn set_spot<T: Real>(
        &mut self,
        position: Vector3<T>,
        direction: Vector3<T>,
        out_angle: f32,
        in_angle: f32,
        range_atten: LightRangeAtten,
    ) -> Result<(), CoreError> {
        self.light_type = LightType::Spot;
        self.set_position(position)?;
        self.set_direction(direction)?;
        self.set_angles(out_angle, in_angle)?;
        self.set_range_atten(range_atten)
    }

    fn set_point<T: Real>(
        &mut self,
        position: Vector3<T>,
        range_atten: LightRangeAtten,
    ) -> Result<(), CoreError> {
        self.light_type = LightType::Point;
        self.set_position(position)?;
        self.set_range_atten(range_atten)
    }
}

/// 3D描画で使うライトです。DxLibのライトハンドルに当たります。
///
/// [`Dx::create_dir_light_handle`]、[`Dx::create_spot_light_handle`]、[`Dx::create_point_light_handle`]で作ります。
/// 複製すると、同じライトを共有します。`==`は、同じライトかを比べます。
///
/// 値を持っている間だけ照らします。すべての複製を破棄すると、ライトは消えます。
/// `DeleteLightHandle`と`DeleteLightHandleAll`に当たる関数はありません。
#[derive(Clone)]
#[must_use = "破棄すると、ライトが消えます"]
#[doc(alias = "DeleteLightHandle")]
#[doc(alias = "DeleteLightHandleAll")]
pub struct Light(Handle<LightResource>);

impl fmt::Debug for Light {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Light").finish_non_exhaustive()
    }
}

impl PartialEq for Light {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_resource(&other.0)
    }
}

impl Eq for Light {}

/// ライトの資源。
#[derive(Default)]
struct LightResource {
    param: Cell<LightParam>,
}

impl Resource for LightResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Light);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let param = self.param.get();
        let enable = if param.enable { "有効" } else { "無効" };
        write!(f, "種類 {:?}、{enable}", param.light_type)
    }
}

impl LightResource {
    /// 失敗したときは、設定を変えない。
    fn update(
        &self,
        update: impl FnOnce(&mut LightParam) -> Result<(), CoreError>,
    ) -> Result<(), CoreError> {
        let mut param = self.param.get();
        update(&mut param)?;
        self.param.set(param);
        Ok(())
    }
}

/// すべてのライトと、マテリアルの設定。
#[derive(Default)]
pub(super) struct LightState {
    pub(super) material: Cell<MaterialSetting>,
    /// 初期化のときに作る、既定のライト。
    default_light: OnceCell<Light>,
    /// 既定のライトを含む、作った順のライト。解放されたものも残っていることがある。
    lights: RefCell<Vec<WeakHandle<LightResource>>>,
}

impl LightState {
    /// 新しいライトを、一覧の最後に加える。
    fn add(&self, handle: Handle<LightResource>) -> Light {
        let mut lights = self.lights.borrow_mut();
        lights.retain(|light| light.upgrade().is_some());
        lights.push(handle.downgrade());
        Light(handle)
    }

    pub(super) fn default_light(&self, inner: &Inner) -> &Light {
        self.default_light
            .get_or_init(|| self.add(Handle::new_builtin(inner, LightResource::default())))
    }

    /// 有効なライトを、使う順に返す。
    ///
    /// 原典の`Graphics_Light_RefreshState`と同じように、平行光源、スポットライト、点光源の順にし、
    /// 同じ種類では作った順にする。
    fn enabled(&self) -> Vec<(Light, LightParam)> {
        let mut lights: Vec<_> = self
            .lights
            .borrow()
            .iter()
            .filter_map(WeakHandle::upgrade)
            .map(|handle| {
                let param = handle.resource().param.get();
                (Light(handle), param)
            })
            .filter(|(_, param)| param.enable)
            .collect();
        lights.sort_by_key(|(_, param)| match param.light_type {
            LightType::Directional => 0,
            LightType::Spot => 1,
            LightType::Point => 2,
        });
        lights
    }

    /// 有効なライトの設定を、使う順に返す。
    pub(super) fn enabled_params(&self) -> impl Iterator<Item = LightParam> {
        self.enabled().into_iter().map(|(_, param)| param)
    }
}

impl Dx {
    fn create_light(
        &self,
        set: impl FnOnce(&mut LightParam) -> Result<(), CoreError>,
    ) -> Result<Light, Error> {
        let inner = self.enter();
        let mut param = LightParam::default();
        set(&mut param)?;
        let resource = LightResource {
            param: Cell::new(param),
        };
        Ok(inner.graphics.lights.add(Handle::new(inner, resource)))
    }

    fn default_light_param(&self) -> LightParam {
        let inner = self.enter();
        let light = inner.graphics.lights.default_light(inner);
        light.0.resource().param.get()
    }

    pub(super) fn update_default_light(
        &self,
        update: impl FnOnce(&mut LightParam) -> Result<(), CoreError>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let light = inner.graphics.lights.default_light(inner);
        Ok(light.0.resource().update(update)?)
    }

    fn light_param(&self, light: &Light) -> Result<LightParam, Error> {
        Ok(light.0.get(self.enter())?.param.get())
    }

    pub(super) fn update_light(
        &self,
        light: &Light,
        update: impl FnOnce(&mut LightParam) -> Result<(), CoreError>,
    ) -> Result<(), Error> {
        Ok(light.0.get(self.enter())?.update(update)?)
    }
}

/// 既定のライトの設定です。
///
/// 初めから、`(1, -1, 1)`の向きの平行光源が1つあります。ほかのライトは[`Light`]で追加します。
/// 影響を受ける描画と、ライトを使うかの設定は、[`Dx::set_use_lighting`]を参照してください。
///
/// 位置と向きは、[`Dx::set_transform_to_world`]の行列では変わらない、ワールド座標で指定します。
/// 距離と角度は、ビュー座標で測ります。[`Dx::set_transform_to_view`]で拡大を含む行列を使うと、拡大した大きさになります。
/// 設定は、後から描くものに適用されます。失敗した関数は、何も変えません。描画を使わない設定でも、値を変えて取得できます。
///
/// # Errors
///
/// - 向きか位置に無限大か非数があるとき、向きの長さが0のとき: [`CoreError::InvalidArgument`]
/// - 角度が範囲の外のとき: [`CoreError::InvalidArgument`]。`out_angle`は0から2πまで、`in_angle`は0から`out_angle`までです。
/// - [`LightRangeAtten`]の値が、負か無限大か非数のとき、係数がすべて0か、0と区別できないほど小さいとき:
///   [`CoreError::InvalidArgument`]
/// - 色の成分が、-1000000から1000000までの範囲にないとき: [`CoreError::InvalidArgument`]
impl Dx {
    /// 既定のライトを、平行光源にします。`ChangeLightTypeDir`に当たります。
    ///
    /// `direction`は、光の進む向きです。長さは結果に影響しません。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::Vector;
    ///
    /// // 真上から照らす。
    /// dx.change_light_type_dir(Vector::new(0.0, -1.0, 0.0))?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn change_light_type_dir<T: Real>(&self, direction: Vector3<T>) -> Result<(), Error> {
        self.update_default_light(|param| param.set_dir(direction))
    }

    /// 既定のライトを、スポットライトにします。`ChangeLightTypeSpot`に当たります。
    ///
    /// `direction`は、光の中心の進む向きです。長さは結果に影響しません。
    /// `out_angle`と`in_angle`は、光が届く円錐と、その中の光が弱まらない円錐の、頂点の角度(ラジアン)です。
    /// 2つの間では、外側に向かって、だんだん弱まります。`out_angle`が0.01より小さいと、中心でも弱まることがあります。
    pub fn change_light_type_spot<T: Real>(
        &self,
        position: Vector3<T>,
        direction: Vector3<T>,
        out_angle: f32,
        in_angle: f32,
        range_atten: LightRangeAtten,
    ) -> Result<(), Error> {
        self.update_default_light(|param| {
            param.set_spot(position, direction, out_angle, in_angle, range_atten)
        })
    }

    /// 既定のライトを、点光源にします。`ChangeLightTypePoint`に当たります。
    pub fn change_light_type_point<T: Real>(
        &self,
        position: Vector3<T>,
        range_atten: LightRangeAtten,
    ) -> Result<(), Error> {
        self.update_default_light(|param| param.set_point(position, range_atten))
    }

    /// 既定のライトの種類を返します。`GetLightType`に当たります。既定値は[`LightType::Directional`]です。
    pub fn light_type(&self) -> LightType {
        self.default_light_param().light_type
    }

    /// 既定のライトを使うかを設定します。`SetLightEnable`に当たります。既定値は`true`です。
    pub fn set_light_enable(&self, enable: bool) {
        // 検査がないため、失敗しない。
        let _ = self.update_default_light(|param| {
            param.enable = enable;
            Ok(())
        });
    }

    /// 既定のライトを使うかを返します。`GetLightEnable`に当たります。
    pub fn light_enable(&self) -> bool {
        self.default_light_param().enable
    }

    /// 既定のライトの、拡散反射光の色を設定します。`SetLightDifColor`に当たります。
    ///
    /// 面の色に掛ける、光の主な色です。1.0で元の明るさになります。アルファは使いません。既定値はすべて1.0です。
    pub fn set_light_dif_color(&self, color: ColorF) -> Result<(), Error> {
        self.update_default_light(|param| {
            param.diffuse = check_color("color", color)?;
            Ok(())
        })
    }

    /// 既定のライトの、拡散反射光の色を返します。`GetLightDifColor`に当たります。
    pub fn light_dif_color(&self) -> ColorF {
        self.default_light_param().diffuse
    }

    /// 既定のライトの、鏡面反射光の色を設定します。`SetLightSpcColor`に当たります。
    ///
    /// 光沢の部分の色です。図形や頂点の鏡面反射光の色に掛けます。アルファは使いません。既定値はすべて1.0です。
    pub fn set_light_spc_color(&self, color: ColorF) -> Result<(), Error> {
        self.update_default_light(|param| {
            param.specular = check_color("color", color)?;
            Ok(())
        })
    }

    /// 既定のライトの、鏡面反射光の色を返します。`GetLightSpcColor`に当たります。
    pub fn light_spc_color(&self) -> ColorF {
        self.default_light_param().specular
    }

    /// 既定のライトの、環境光の色を設定します。`SetLightAmbColor`に当たります。
    ///
    /// 面の向きによらず照らす光の色です。[`MaterialParam::ambient`](crate::MaterialParam::ambient)に掛けます。
    /// この値の既定値は0.0なので、[`Dx::set_material_param`]で設定するまで、環境光は見えません。
    /// アルファは使いません。既定値はすべて0.33です。
    pub fn set_light_amb_color(&self, color: ColorF) -> Result<(), Error> {
        self.update_default_light(|param| {
            param.ambient = check_color("color", color)?;
            Ok(())
        })
    }

    /// 既定のライトの、環境光の色を返します。`GetLightAmbColor`に当たります。
    pub fn light_amb_color(&self) -> ColorF {
        self.default_light_param().ambient
    }

    /// 既定のライトの、光の進む向きを設定します。`SetLightDirection`に当たります。
    ///
    /// 平行光源とスポットライトで使います。長さは結果に影響しません。
    pub fn set_light_direction<T: Real>(&self, direction: Vector3<T>) -> Result<(), Error> {
        self.update_default_light(|param| param.set_direction(direction))
    }

    /// 既定のライトの、光の進む向きを返します。`GetLightDirection`に当たります。長さは1です。
    pub fn light_direction(&self) -> VectorD {
        self.default_light_param().direction
    }

    /// 既定のライトの位置を設定します。`SetLightPosition`に当たります。
    ///
    /// 点光源とスポットライトで使います。
    pub fn set_light_position<T: Real>(&self, position: Vector3<T>) -> Result<(), Error> {
        self.update_default_light(|param| param.set_position(position))
    }

    /// 既定のライトの位置を返します。`GetLightPosition`に当たります。
    pub fn light_position(&self) -> VectorD {
        self.default_light_param().position
    }

    /// 既定のライトの、光が届く距離と弱まり方を設定します。`SetLightRangeAtten`に当たります。
    ///
    /// 点光源とスポットライトで使います。
    pub fn set_light_range_atten(&self, range_atten: LightRangeAtten) -> Result<(), Error> {
        self.update_default_light(|param| param.set_range_atten(range_atten))
    }

    /// 既定のライトの、光が届く距離と弱まり方を返します。`GetLightRangeAtten`に当たります。
    pub fn light_range_atten(&self) -> LightRangeAtten {
        self.default_light_param().range_atten
    }

    /// 既定のライトの、光が届く角度と、弱まらない角度を設定します。`SetLightAngle`に当たります。
    ///
    /// スポットライトで使います。意味は[`Dx::change_light_type_spot`]と同じです。既定値は、どちらも2.0です。
    pub fn set_light_angle(&self, out_angle: f32, in_angle: f32) -> Result<(), Error> {
        self.update_default_light(|param| param.set_angles(out_angle, in_angle))
    }

    /// 既定のライトの、光が届く角度と、弱まらない角度を返します。`GetLightAngle`に当たります。
    pub fn light_angle(&self) -> (f32, f32) {
        self.default_light_param().angles
    }
}

/// ライトを追加する関数と、[`Light`]の設定です。
///
/// 追加したライトは、既定のライトと同時に照らします。追加したものだけを使うには、[`Dx::set_light_enable`]で
/// 既定のライトを止めます。設定の意味と既定値は、名前から`_handle`を除いた関数と同じです。
///
/// 数の制限はありませんが、同時に照らすのは、[`Dx::enabled_light_handles`]の順で先にある6つまでです。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{ColorF, LightRangeAtten, Vector};
///
/// // たき火の光。`fire`を持っている間だけ照らす。
/// let fire = dx.create_point_light_handle(
///     Vector::new(100.0, 20.0, 0.0),
///     LightRangeAtten {
///         range: 500.0,
///         atten0: 1.0,
///         atten1: 0.01,
///         atten2: 0.0,
///     },
/// )?;
/// dx.set_light_dif_color_handle(&fire, ColorF::new(1.0, 0.6, 0.2, 1.0))?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作った[`Light`]のとき: [`Error::HandleOwnerMismatch`]
/// - 設定する値が正しくないとき: 名前から`_handle`を除いた関数と同じです。
impl Dx {
    /// 平行光源を追加します。`CreateDirLightHandle`に当たります。
    ///
    /// 引数の意味は[`Dx::change_light_type_dir`]と同じです。
    pub fn create_dir_light_handle<T: Real>(&self, direction: Vector3<T>) -> Result<Light, Error> {
        self.create_light(|param| param.set_dir(direction))
    }

    /// スポットライトを追加します。`CreateSpotLightHandle`に当たります。
    ///
    /// 引数の意味は[`Dx::change_light_type_spot`]と同じです。
    pub fn create_spot_light_handle<T: Real>(
        &self,
        position: Vector3<T>,
        direction: Vector3<T>,
        out_angle: f32,
        in_angle: f32,
        range_atten: LightRangeAtten,
    ) -> Result<Light, Error> {
        self.create_light(|param| {
            param.set_spot(position, direction, out_angle, in_angle, range_atten)
        })
    }

    /// 点光源を追加します。`CreatePointLightHandle`に当たります。
    ///
    /// 引数の意味は[`Dx::change_light_type_point`]と同じです。
    pub fn create_point_light_handle<T: Real>(
        &self,
        position: Vector3<T>,
        range_atten: LightRangeAtten,
    ) -> Result<Light, Error> {
        self.create_light(|param| param.set_point(position, range_atten))
    }

    /// 有効なライトを、使う順に返します。`GetEnableLightHandleNum`と`GetEnableLightHandle`に当たります。
    ///
    /// 既定のライトも含みます。平行光源、スポットライト、点光源の順で、同じ種類では作った順です。
    #[doc(alias = "GetEnableLightHandleNum")]
    #[doc(alias = "GetEnableLightHandle")]
    pub fn enabled_light_handles(&self) -> Vec<Light> {
        let lights = self.enter().graphics.lights.enabled();
        lights.into_iter().map(|(light, _)| light).collect()
    }

    /// ライトの種類を変えます。`SetLightTypeHandle`に当たります。ほかの設定は変わりません。
    pub fn set_light_type_handle(&self, light: &Light, light_type: LightType) -> Result<(), Error> {
        self.update_light(light, |param| {
            param.light_type = light_type;
            Ok(())
        })
    }

    /// ライトの種類を返します。`GetLightTypeHandle`に当たります。
    pub fn light_type_handle(&self, light: &Light) -> Result<LightType, Error> {
        Ok(self.light_param(light)?.light_type)
    }

    /// ライトを使うかを設定します。`SetLightEnableHandle`に当たります。
    pub fn set_light_enable_handle(&self, light: &Light, enable: bool) -> Result<(), Error> {
        self.update_light(light, |param| {
            param.enable = enable;
            Ok(())
        })
    }

    /// ライトを使うかを返します。`GetLightEnableHandle`に当たります。
    pub fn light_enable_handle(&self, light: &Light) -> Result<bool, Error> {
        Ok(self.light_param(light)?.enable)
    }

    /// 拡散反射光の色を設定します。`SetLightDifColorHandle`に当たります。
    pub fn set_light_dif_color_handle(&self, light: &Light, color: ColorF) -> Result<(), Error> {
        self.update_light(light, |param| {
            param.diffuse = check_color("color", color)?;
            Ok(())
        })
    }

    /// 拡散反射光の色を返します。`GetLightDifColorHandle`に当たります。
    pub fn light_dif_color_handle(&self, light: &Light) -> Result<ColorF, Error> {
        Ok(self.light_param(light)?.diffuse)
    }

    /// 鏡面反射光の色を設定します。`SetLightSpcColorHandle`に当たります。
    pub fn set_light_spc_color_handle(&self, light: &Light, color: ColorF) -> Result<(), Error> {
        self.update_light(light, |param| {
            param.specular = check_color("color", color)?;
            Ok(())
        })
    }

    /// 鏡面反射光の色を返します。`GetLightSpcColorHandle`に当たります。
    pub fn light_spc_color_handle(&self, light: &Light) -> Result<ColorF, Error> {
        Ok(self.light_param(light)?.specular)
    }

    /// 環境光の色を設定します。`SetLightAmbColorHandle`に当たります。
    pub fn set_light_amb_color_handle(&self, light: &Light, color: ColorF) -> Result<(), Error> {
        self.update_light(light, |param| {
            param.ambient = check_color("color", color)?;
            Ok(())
        })
    }

    /// 環境光の色を返します。`GetLightAmbColorHandle`に当たります。
    pub fn light_amb_color_handle(&self, light: &Light) -> Result<ColorF, Error> {
        Ok(self.light_param(light)?.ambient)
    }

    /// 光の進む向きを設定します。`SetLightDirectionHandle`に当たります。
    pub fn set_light_direction_handle<T: Real>(
        &self,
        light: &Light,
        direction: Vector3<T>,
    ) -> Result<(), Error> {
        self.update_light(light, |param| param.set_direction(direction))
    }

    /// 光の進む向きを返します。`GetLightDirectionHandle`に当たります。長さは1です。
    pub fn light_direction_handle(&self, light: &Light) -> Result<VectorD, Error> {
        Ok(self.light_param(light)?.direction)
    }

    /// 位置を設定します。`SetLightPositionHandle`に当たります。
    pub fn set_light_position_handle<T: Real>(
        &self,
        light: &Light,
        position: Vector3<T>,
    ) -> Result<(), Error> {
        self.update_light(light, |param| param.set_position(position))
    }

    /// 位置を返します。`GetLightPositionHandle`に当たります。
    pub fn light_position_handle(&self, light: &Light) -> Result<VectorD, Error> {
        Ok(self.light_param(light)?.position)
    }

    /// 光が届く距離と弱まり方を設定します。`SetLightRangeAttenHandle`に当たります。
    pub fn set_light_range_atten_handle(
        &self,
        light: &Light,
        range_atten: LightRangeAtten,
    ) -> Result<(), Error> {
        self.update_light(light, |param| param.set_range_atten(range_atten))
    }

    /// 光が届く距離と弱まり方を返します。`GetLightRangeAttenHandle`に当たります。
    pub fn light_range_atten_handle(&self, light: &Light) -> Result<LightRangeAtten, Error> {
        Ok(self.light_param(light)?.range_atten)
    }

    /// 光が届く角度と、弱まらない角度を設定します。`SetLightAngleHandle`に当たります。
    pub fn set_light_angle_handle(
        &self,
        light: &Light,
        out_angle: f32,
        in_angle: f32,
    ) -> Result<(), Error> {
        self.update_light(light, |param| param.set_angles(out_angle, in_angle))
    }

    /// 光が届く角度と、弱まらない角度を返します。`GetLightAngleHandle`に当たります。
    pub fn light_angle_handle(&self, light: &Light) -> Result<(f32, f32), Error> {
        Ok(self.light_param(light)?.angles)
    }
}
