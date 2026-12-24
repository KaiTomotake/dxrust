//! 3D描画の、マテリアルとライトの使い方の設定。

use dxrust_core::{ColorF, Error as CoreError};

use crate::{Dx, Error};

/// 光を受ける面の性質です。DxLibの`MATERIALPARAM`に当たります。
///
/// 3D図形とポリゴンでは[`Dx::set_material_param`]で設定し、モデルでは[`Dx::create_simple_model`]に渡します。
/// 色の成分は、1.0で元の明るさになります。
///
/// 3D図形とポリゴンでは、`diffuse`のほかのアルファを使いません。`diffuse`と`specular`は、
/// [`Dx::set_material_use_vert_dif_color`]と[`Dx::set_material_use_vert_spc_color`]が`false`のときに使います。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "MATERIALPARAM")]
pub struct MaterialParam {
    /// 面の色と不透明度。既定値は(0.8, 0.8, 0.8, 1.0)です。
    pub diffuse: ColorF,
    /// 環境光に掛ける色。既定値は0.0なので、環境光は見えません。
    pub ambient: ColorF,
    /// 光沢の色。既定値は(0.8, 0.8, 0.8, 0.0)です。
    pub specular: ColorF,
    /// 光が当たらなくても見える色。既定値は0.0です。
    pub emissive: ColorF,
    /// 光沢の鋭さ。大きいほど、光沢が小さくなります。既定値は20.0です。
    pub power: f32,
}

impl Default for MaterialParam {
    fn default() -> Self {
        let black = ColorF::new(0.0, 0.0, 0.0, 0.0);
        Self {
            diffuse: ColorF::new(0.8, 0.8, 0.8, 1.0),
            ambient: black,
            specular: ColorF::new(0.8, 0.8, 0.8, 0.0),
            emissive: black,
            power: 20.0,
        }
    }
}

/// 色の成分の絶対値の上限。ライトの計算の途中で、`f32`の範囲を超えないように決めた。
const COLOR_LIMIT: f32 = 1e6;

/// 色の成分が、計算に使える範囲にあるかを確かめる。
pub(super) fn check_color(name: &'static str, color: ColorF) -> Result<ColorF, CoreError> {
    let ColorF { r, g, b, a } = color;
    let is_valid = |value: f32| value.abs() <= COLOR_LIMIT;
    if [r, g, b, a].into_iter().all(is_valid) {
        Ok(color)
    } else {
        Err(CoreError::invalid_argument(
            name,
            "色の成分は、-1000000から1000000までの値にしてください",
        ))
    }
}

/// マテリアルと、ライトの使い方の設定。
#[derive(Debug, Clone, Copy)]
pub(super) struct MaterialSetting {
    pub(super) use_lighting: bool,
    pub(super) use_pixel_lighting: bool,
    pub(super) use_vertex_diffuse: bool,
    pub(super) use_vertex_specular: bool,
    pub(super) use_specular: bool,
    pub(super) use_angle_attenuation: bool,
    pub(super) use_half_lambert: bool,
    pub(super) global_ambient: ColorF,
    pub(super) param: MaterialParam,
}

impl Default for MaterialSetting {
    fn default() -> Self {
        Self {
            use_lighting: true,
            use_pixel_lighting: true,
            use_vertex_diffuse: true,
            use_vertex_specular: true,
            use_specular: true,
            use_angle_attenuation: true,
            use_half_lambert: false,
            global_ambient: ColorF::new(0.0, 0.0, 0.0, 0.0),
            param: MaterialParam::default(),
        }
    }
}

impl Dx {
    fn material_setting(&self) -> MaterialSetting {
        self.enter().graphics.lights.material.get()
    }

    fn update_material_setting(&self, update: impl FnOnce(&mut MaterialSetting)) {
        let material = &self.enter().graphics.lights.material;
        let mut setting = material.get();
        update(&mut setting);
        material.set(setting);
    }
}

/// マテリアルと、ライトの使い方の設定です。
///
/// 次の描画に適用します。点、線、三角形、ビルボードと、[`Dx::draw_graph_3d`]などの3D空間の画像には影響しません。
///
/// - [`Dx::draw_cube_3d`]、[`Dx::draw_cube_set_3d`]、[`Dx::draw_sphere_3d`]、[`Dx::draw_capsule_3d`]、
///   [`Dx::draw_cylinder_3d`]、[`Dx::draw_tube_3d`]、[`Dx::draw_cone_3d`]
/// - [`Vertex3d`](crate::Vertex3d)を使う、[`Dx::draw_polygon_3d`]や[`Dx::draw_primitive_indexed_3d`]などの描画
///
/// 面の色は、次の2つの和です。
///
/// - 画像の色 × (面の色 × 拡散反射光 + 環境光 × [`MaterialParam::ambient`] + [`MaterialParam::emissive`])
/// - 鏡面反射光の色 × 光沢の強さ
///
/// 面の色、鏡面反射光の色、[`MaterialParam::ambient`]、[`MaterialParam::emissive`]には、[`Dx::set_draw_bright`]の
/// 輝度も掛けます。
///
/// 設定は、後から描くものに適用されます。描画を使わない設定でも、値を変えて取得できます。描画先を替えても残ります。
impl Dx {
    /// 3D描画で、ライトの計算をするかを設定します。`SetUseLighting`に当たります。
    ///
    /// `false`にすると、面の色を、向きによらずそのまま描きます。既定値は`true`です。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{ColorU8, SurfaceColor, Vector};
    ///
    /// dx.change_light_type_dir(Vector::new(1.0, -1.0, 1.0))?;
    /// // 白い光沢のある、赤い球。
    /// let color = SurfaceColor {
    ///     diffuse: ColorU8::new(255, 0, 0, 255),
    ///     specular: ColorU8::new(255, 255, 255, 255),
    /// };
    /// dx.draw_sphere_3d(Vector::new(320.0, 240.0, 0.0), 80.0, 32, color, true)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn set_use_lighting(&self, use_lighting: bool) {
        self.update_material_setting(|setting| setting.use_lighting = use_lighting);
    }

    /// 3D描画で、ライトの計算をするかを返します。
    pub fn use_lighting(&self) -> bool {
        self.material_setting().use_lighting
    }

    /// ライトの計算を、画素ごとにするかを設定します。`SetUsePixelLighting`に当たります。
    ///
    /// `false`にすると、頂点ごとに計算し、間の画素では結果を補間します。計算は速くなりますが、大きなポリゴンでは、
    /// 光沢やスポットライトの形が崩れます。既定値は`true`です。
    ///
    /// [`Dx::direct3d11_feature_level`]が10.0未満のデバイスでは、この設定によらず、頂点ごとに計算します。
    pub fn set_use_pixel_lighting(&self, use_pixel_lighting: bool) {
        self.update_material_setting(|setting| setting.use_pixel_lighting = use_pixel_lighting);
    }

    /// ライトの計算を、画素ごとにするかの設定を返します。
    pub fn use_pixel_lighting(&self) -> bool {
        self.material_setting().use_pixel_lighting
    }

    /// 面の色に、頂点や図形の色を使うかを設定します。`SetMaterialUseVertDifColor`に当たります。
    ///
    /// `false`にすると、[`MaterialParam::diffuse`]を使います。ライトの計算をしないときも同じです。
    /// どちらの色にも、[`Dx::set_draw_bright`]の輝度と、[`Dx::set_draw_blend_mode`]の`param`を掛けます。
    /// 既定値は`true`です。
    pub fn set_material_use_vert_dif_color(&self, use_vertex_color: bool) {
        self.update_material_setting(|setting| setting.use_vertex_diffuse = use_vertex_color);
    }

    /// 面の色に、頂点や図形の色を使うかを返します。
    pub fn material_use_vert_dif_color(&self) -> bool {
        self.material_setting().use_vertex_diffuse
    }

    /// 光沢の色に、頂点や図形の鏡面反射光の色を使うかを設定します。`SetMaterialUseVertSpcColor`に当たります。
    ///
    /// `false`にすると、[`MaterialParam::specular`]を使います。どちらの色にも、[`Dx::set_draw_bright`]の輝度を
    /// 掛けます。既定値は`true`です。
    pub fn set_material_use_vert_spc_color(&self, use_vertex_color: bool) {
        self.update_material_setting(|setting| setting.use_vertex_specular = use_vertex_color);
    }

    /// 光沢の色に、頂点や図形の鏡面反射光の色を使うかを返します。
    pub fn material_use_vert_spc_color(&self) -> bool {
        self.material_setting().use_vertex_specular
    }

    /// 面の性質を設定します。`SetMaterialParam`に当たります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{ColorF, MaterialParam};
    ///
    /// // 環境光で、光が当たらない面も少し明るくする。
    /// dx.set_material_param(MaterialParam {
    ///     ambient: ColorF::new(0.5, 0.5, 0.5, 0.0),
    ///     ..Default::default()
    /// })?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 色の成分が-1000000から1000000までの範囲にないとき、`power`が負か無限大か非数のとき、
    /// [`CoreError::InvalidArgument`]を返し、何も変えません。
    pub fn set_material_param(&self, param: MaterialParam) -> Result<(), Error> {
        self.enter();
        for color in [param.diffuse, param.ambient, param.specular, param.emissive] {
            check_color("param", color)?;
        }
        if !(param.power.is_finite() && param.power >= 0.0) {
            let reason = "`power`は0以上の有限の値にしてください";
            return Err(CoreError::invalid_argument("param", reason).into());
        }
        self.update_material_setting(|setting| setting.param = param);
        Ok(())
    }

    /// 面の性質を返します。
    pub fn material_param(&self) -> MaterialParam {
        self.material_setting().param
    }

    /// 光沢を付けるかを設定します。`SetUseSpecular`に当たります。既定値は`true`です。
    pub fn set_use_specular(&self, use_specular: bool) {
        self.update_material_setting(|setting| setting.use_specular = use_specular);
    }

    /// 光沢を付けるかを返します。
    pub fn use_specular(&self) -> bool {
        self.material_setting().use_specular
    }

    /// どのライトにもよらない環境光の色を設定します。`SetGlobalAmbientLight`に当たります。
    ///
    /// [`MaterialParam::ambient`]に掛けます。この値の既定値は0.0なので、[`Dx::set_material_param`]で設定するまで、
    /// 環境光は見えません。アルファは使いません。既定値はすべて0.0です。
    ///
    /// # Errors
    ///
    /// 色の成分が-1000000から1000000までの範囲にないとき、[`CoreError::InvalidArgument`]を返します。
    pub fn set_global_ambient_light(&self, color: ColorF) -> Result<(), Error> {
        self.enter();
        let color = check_color("color", color)?;
        self.update_material_setting(|setting| setting.global_ambient = color);
        Ok(())
    }

    /// どのライトにもよらない環境光の色を返します。
    pub fn global_ambient_light(&self) -> ColorF {
        self.material_setting().global_ambient
    }

    /// 光の当たる角度によって、拡散反射光を弱めるかを設定します。`SetUseLightAngleAttenuation`に当たります。
    ///
    /// `false`にすると、面の向きによらず同じ強さで照らします。既定値は`true`です。
    pub fn set_use_light_angle_attenuation(&self, use_attenuation: bool) {
        self.update_material_setting(|setting| setting.use_angle_attenuation = use_attenuation);
    }

    /// 光の当たる角度によって、拡散反射光を弱めるかを返します。
    pub fn use_light_angle_attenuation(&self) -> bool {
        self.material_setting().use_angle_attenuation
    }

    /// 拡散反射光に、ハーフランバートの式を使うかを設定します。`SetUseHalfLambertLighting`に当たります。
    ///
    /// 面の向きと光の来る向きの角度の余弦を`c`として、`c`の代わりに`(c * 0.5 + 0.5)`の2乗を掛けます。
    /// 光が斜めに当たる面が明るくなり、陰が柔らかく見えます。[`Dx::set_use_light_angle_attenuation`]が`false`なら
    /// 影響しません。既定値は`false`です。
    pub fn set_use_half_lambert_lighting(&self, use_half_lambert: bool) {
        self.update_material_setting(|setting| setting.use_half_lambert = use_half_lambert);
    }

    /// 拡散反射光に、ハーフランバートの式を使うかを返します。
    pub fn use_half_lambert_lighting(&self) -> bool {
        self.material_setting().use_half_lambert
    }
}
