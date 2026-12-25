//! モデルの位置、向き、大きさ、色と、描き方の設定。

use dxrust_core::{
    ColorF,
    Error as CoreError,
    math::{MatrixD, Real, RotationOrder, Vector, Vector3, VectorD},
};
use dxrust_model::{DrawMaterial, ModelRotation, ModelTransform, SemiTransDrawMode};

use super::Model;
use crate::{
    CmpType,
    DrawMode,
    Dx,
    Error,
    ModelDrawMode,
    graphics::{ModelDrawSetting, check_color, check_finite, check_matrix, check_position},
};

/// モデルのメッシュの種類です。DxLibの`DX_MV1_MESHCATEGORY_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MeshCategory {
    /// 普通のメッシュ。
    #[doc(alias = "DX_MV1_MESHCATEGORY_NORMAL")]
    Normal,
    /// 輪郭線。
    #[doc(alias = "DX_MV1_MESHCATEGORY_OUTLINE")]
    Outline,
    /// 利用者のシェーダーで描くときの輪郭線。
    #[doc(alias = "DX_MV1_MESHCATEGORY_OUTLINE_ORIG_SHADER")]
    OutlineOrigShader,
}

/// モデルごとに変わる状態。
#[derive(Debug, Clone, Copy)]
pub(super) struct ModelState {
    pub(super) transform: ModelTransform,
    pub(super) material: DrawMaterial,
    pub(super) draw: ModelDrawSetting,
}

impl Default for ModelState {
    fn default() -> Self {
        Self {
            transform: ModelTransform::default(),
            material: DrawMaterial::default(),
            draw: ModelDrawSetting {
                use_z_buffer: true,
                write_z_buffer: true,
                z_cmp_type: CmpType::LessEqual,
                z_bias: 0,
                filter_mode: None,
                max_anisotropy: 16,
                wire_frame: false,
                use_mul_alpha: false,
                show_normal: true,
                show_outline: true,
                show_outline_orig_shader: false,
            },
        }
    }
}

impl ModelDrawSetting {
    fn category_mut(&mut self, category: MeshCategory) -> &mut bool {
        match category {
            MeshCategory::Normal => &mut self.show_normal,
            MeshCategory::Outline => &mut self.show_outline,
            MeshCategory::OutlineOrigShader => &mut self.show_outline_orig_shader,
        }
    }
}

fn to_f32(VectorD { x, y, z }: VectorD) -> Vector {
    Vector::new(x as f32, y as f32, z as f32)
}

/// 3Dモデルの位置、向き、大きさの関数です。
///
/// モデルの座標は、拡大、回転、平行移動の順に変換して、ワールド座標にします。
/// [`Dx::set_model_matrix`]で行列を設定すると、ほかの値の代わりに、その行列だけを使います。
/// [`Dx::set_transform_to_world`]の行列は使いません。
///
/// 行列は`f64`で計算します。原点から遠い位置でも、カメラの近くにあるモデルはずれません。
///
/// 回転の角度の単位はラジアンです。[`Dx::duplicate_model`]で作ったモデルでも、これらの値は別々です。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::Vector;
///
/// let player = dx.load_model("player.mv1")?;
/// dx.set_model_position(&player, Vector::new(320.0, 0.0, 300.0))?;
/// dx.set_model_scale(&player, Vector::new(2.0, 2.0, 2.0))?;
/// dx.set_model_rotation_xyz(&player, Vector::new(0.0, std::f32::consts::PI, 0.0))?;
/// dx.draw_model(&player)?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - 座標、拡大率、角度、行列の要素が、無限大か非数のとき: [`CoreError::InvalidArgument`]。設定は変わりません。
impl Dx {
    fn model_state(&self, model: &Model) -> Result<ModelState, Error> {
        Ok(model.0.get(self.enter())?.state.get())
    }

    fn update_model(
        &self,
        model: &Model,
        update: impl FnOnce(&mut ModelState) -> Result<(), CoreError>,
    ) -> Result<(), Error> {
        let resource = model.0.get(self.enter())?;
        let mut state = resource.state.get();
        update(&mut state)?;
        resource.state.set(state);
        Ok(())
    }

    /// 位置を設定します。`MV1SetPosition`と`MV1SetPositionD`に当たります。既定値は原点です。
    #[doc(alias = "MV1SetPosition")]
    #[doc(alias = "MV1SetPositionD")]
    pub fn set_model_position<T: Real>(
        &self,
        model: &Model,
        position: Vector3<T>,
    ) -> Result<(), Error> {
        self.update_model(model, |state| {
            state.transform.position = check_position("position", position)?;
            Ok(())
        })
    }

    /// [`Dx::set_model_position`]で設定した位置を返します。`MV1GetPosition`と`MV1GetPositionD`に当たります。
    ///
    /// [`Dx::set_model_matrix`]の行列の平行移動は含みません。
    #[doc(alias = "MV1GetPosition")]
    #[doc(alias = "MV1GetPositionD")]
    pub fn model_position(&self, model: &Model) -> Result<VectorD, Error> {
        Ok(self.model_state(model)?.transform.position)
    }

    /// X軸、Y軸、Z軸の向きの拡大率を設定します。`MV1SetScale`に当たります。既定値は、すべて1.0です。
    #[doc(alias = "MV1SetScale")]
    pub fn set_model_scale(&self, model: &Model, scale: Vector) -> Result<(), Error> {
        self.update_model(model, |state| {
            state.transform.scale = check_position("scale", scale)?;
            Ok(())
        })
    }

    /// 拡大率を返します。`MV1GetScale`に当たります。
    #[doc(alias = "MV1GetScale")]
    pub fn model_scale(&self, model: &Model) -> Result<Vector, Error> {
        Ok(to_f32(self.model_state(model)?.transform.scale))
    }

    /// X軸、Y軸、Z軸の順に回転する角度を設定します。`MV1SetRotationXYZ`に当たります。既定値は、すべて0.0です。
    ///
    /// 前に設定した向きは、どの関数で設定したものでも、置き換えます。
    #[doc(alias = "MV1SetRotationXYZ")]
    pub fn set_model_rotation_xyz(&self, model: &Model, rotate: Vector) -> Result<(), Error> {
        self.update_model(model, |state| {
            state.transform.rotation = ModelRotation::Xyz(check_position("rotate", rotate)?);
            Ok(())
        })
    }

    /// X軸、Y軸、Z軸の順に回転する角度を返します。`MV1GetRotationXYZ`に当たります。
    ///
    /// ほかの関数で向きを設定したときは、同じ向きになる角度を求めて返します。
    #[doc(alias = "MV1GetRotationXYZ")]
    pub fn model_rotation_xyz(&self, model: &Model) -> Result<Vector, Error> {
        Ok(to_f32(match self.model_state(model)?.transform.rotation {
            ModelRotation::Xyz(rotate) => rotate,
            ModelRotation::Matrix(matrix) => {
                let angles = matrix.euler_angles(RotationOrder::Xyz);
                VectorD::new(angles.x, angles.y, angles.z)
            }
        }))
    }

    /// モデルのZ軸とY軸の正の向きを設定します。`MV1SetRotationZYAxis`に当たります。
    ///
    /// Z軸は`z_axis_direction`に向けます。Y軸は、Z軸に垂直な向きのうち、`y_axis_direction`に最も近い向きになります。
    /// `z_axis_twist_rotate`は、先にZ軸を中心にひねる角度です。向きの長さは結果に影響しません。
    ///
    /// # Errors
    ///
    /// 2つの向きのどちらかの長さが0か、2つが平行で、向きが決まらないときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetRotationZYAxis")]
    pub fn set_model_rotation_zy_axis(
        &self,
        model: &Model,
        z_axis_direction: Vector,
        y_axis_direction: Vector,
        z_axis_twist_rotate: f32,
    ) -> Result<(), Error> {
        self.update_model(model, |state| {
            let z_axis = check_position("z_axis_direction", z_axis_direction)?;
            let y_axis = check_position("y_axis_direction", y_axis_direction)?;
            check_finite("z_axis_twist_rotate", [z_axis_twist_rotate])?;
            state.transform.rotation =
                ModelRotation::from_zy_axis(z_axis, y_axis, z_axis_twist_rotate.into()).ok_or(
                    CoreError::invalid_argument(
                        "y_axis_direction",
                        "2つの向きは、長さが0でなく、平行でないものにしてください",
                    ),
                )?;
            Ok(())
        })
    }

    /// Y軸を中心に回転して、モデルの正面を`direction`に向けます。`MV1SetRotationYUseDir`に当たります。
    ///
    /// Z軸の負の向きを、モデルの正面とみなします。違うときは、`offset_y_angle`の角度を加えて直します。
    /// `direction`のY座標は使いません。X軸とZ軸を中心とする回転は0になります。
    ///
    /// # Errors
    ///
    /// `direction`のX座標とZ座標がどちらも0で、向きが決まらないときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetRotationYUseDir")]
    pub fn set_model_rotation_y_use_dir(
        &self,
        model: &Model,
        direction: Vector,
        offset_y_angle: f32,
    ) -> Result<(), Error> {
        self.update_model(model, |state| {
            let VectorD { x, z, .. } = check_position("direction", direction)?;
            check_finite("offset_y_angle", [offset_y_angle])?;
            if x == 0.0 && z == 0.0 {
                return Err(CoreError::invalid_argument(
                    "direction",
                    "X座標とZ座標の少なくとも一方を、0でない値にしてください",
                ));
            }
            let angle = -z.atan2(x) + f64::from(offset_y_angle) - std::f64::consts::FRAC_PI_2;
            state.transform.rotation = ModelRotation::Xyz(VectorD::new(0.0, angle, 0.0));
            Ok(())
        })
    }

    /// 回転の行列を設定します。`MV1SetRotationMatrix`に当たります。平行移動の成分は使いません。
    #[doc(alias = "MV1SetRotationMatrix")]
    pub fn set_model_rotation_matrix(
        &self,
        model: &Model,
        matrix: impl Into<MatrixD>,
    ) -> Result<(), Error> {
        let matrix = matrix.into();
        self.update_model(model, |state| {
            check_matrix(&matrix)?;
            state.transform.rotation = ModelRotation::Matrix(matrix.rotation_element());
            Ok(())
        })
    }

    /// 回転の行列を返します。`MV1GetRotationMatrix`に当たります。
    ///
    /// ほかの関数で向きを設定したときは、同じ向きになる行列を返します。
    #[doc(alias = "MV1GetRotationMatrix")]
    pub fn model_rotation_matrix(&self, model: &Model) -> Result<MatrixD, Error> {
        Ok(self.model_state(model)?.transform.rotation.matrix())
    }

    /// 位置、向き、拡大率の代わりに使う行列を設定します。`MV1SetMatrix`と`MV1SetMatrixD`に当たります。
    ///
    /// `None`(既定値)にすると、位置、向き、拡大率の設定に戻します。行列の4列目は使いません。
    #[doc(alias = "MV1SetMatrix")]
    #[doc(alias = "MV1SetMatrixD")]
    pub fn set_model_matrix(&self, model: &Model, matrix: Option<MatrixD>) -> Result<(), Error> {
        self.update_model(model, |state| {
            state.transform.matrix = matrix.map(to_affine).transpose()?;
            Ok(())
        })
    }

    /// [`Dx::set_model_matrix`]で設定した行列を返します。`MV1GetMatrix`と`MV1GetMatrixD`に当たります。
    #[doc(alias = "MV1GetMatrix")]
    #[doc(alias = "MV1GetMatrixD")]
    pub fn model_matrix(&self, model: &Model) -> Result<Option<MatrixD>, Error> {
        Ok(self.model_state(model)?.transform.matrix)
    }

    /// モデルの座標をワールド座標に変える行列を返します。`MV1GetLocalWorldMatrix`と`MV1GetLocalWorldMatrixD`に当たります。
    #[doc(alias = "MV1GetLocalWorldMatrix")]
    #[doc(alias = "MV1GetLocalWorldMatrixD")]
    pub fn model_local_world_matrix(&self, model: &Model) -> Result<MatrixD, Error> {
        Ok(self.model_state(model)?.transform.local_world_matrix())
    }
}

/// 不透明度に掛ける値を、0から1の範囲に収める。
pub(super) fn check_opacity_rate(rate: f32) -> Result<f32, CoreError> {
    if rate.is_nan() {
        let reason = "非数でない値にしてください";
        return Err(CoreError::invalid_argument("rate", reason));
    }
    Ok(rate.clamp(0.0, 1.0))
}

/// 座標の変換に使わない、4列目の値を取り除く。
pub(super) fn to_affine(mut matrix: MatrixD) -> Result<MatrixD, CoreError> {
    check_matrix(&matrix)?;
    for (row, last) in matrix.m.iter_mut().zip([0.0, 0.0, 0.0, 1.0]) {
        row[3] = last;
    }
    Ok(matrix)
}

/// 3Dモデルの表示と色の関数です。
///
/// 色の倍率は、材質の色に掛けます。成分は0から1の範囲を超えてもかまいません。
///
/// [`Dx::duplicate_model`]で作ったモデルでも、これらの値は別々です。
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - 色の成分が非数か、絶対値が1,000,000を超えるとき: [`CoreError::InvalidArgument`]。設定は変わりません。
impl Dx {
    /// モデルを表示するかを設定します。`MV1SetVisible`に当たります。既定値は`true`です。
    #[doc(alias = "MV1SetVisible")]
    pub fn set_model_visible(&self, model: &Model, visible: bool) -> Result<(), Error> {
        self.update_model(model, |state| {
            state.material.visible = visible;
            Ok(())
        })
    }

    /// モデルを表示するかを返します。`MV1GetVisible`に当たります。
    #[doc(alias = "MV1GetVisible")]
    pub fn model_visible(&self, model: &Model) -> Result<bool, Error> {
        Ok(self.model_state(model)?.material.visible)
    }

    /// メッシュの種類ごとに、表示するかを設定します。`MV1SetMeshCategoryVisible`に当たります。
    ///
    /// 既定値は、[`MeshCategory::OutlineOrigShader`]だけが`false`で、ほかは`true`です。
    #[doc(alias = "MV1SetMeshCategoryVisible")]
    pub fn set_model_mesh_category_visible(
        &self,
        model: &Model,
        category: MeshCategory,
        visible: bool,
    ) -> Result<(), Error> {
        self.update_model(model, |state| {
            *state.draw.category_mut(category) = visible;
            Ok(())
        })
    }

    /// `category`のメッシュを表示するかを返します。`MV1GetMeshCategoryVisible`に当たります。
    #[doc(alias = "MV1GetMeshCategoryVisible")]
    pub fn model_mesh_category_visible(
        &self,
        model: &Model,
        category: MeshCategory,
    ) -> Result<bool, Error> {
        Ok(*self.model_state(model)?.draw.category_mut(category))
    }

    /// ディフューズカラーに掛ける倍率を設定します。`MV1SetDifColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// 頂点のディフューズカラーを使うメッシュの色には影響しません。
    /// 材質のアルファに倍率のアルファを掛けた値が0のメッシュは、頂点の色を使っていても描きません。
    #[doc(alias = "MV1SetDifColorScale")]
    pub fn set_model_diffuse_color_scale(&self, model: &Model, scale: ColorF) -> Result<(), Error> {
        self.update_model(model, |state| {
            state.material.diffuse_scale = check_color("scale", scale)?;
            Ok(())
        })
    }

    /// ディフューズカラーに掛ける倍率を返します。`MV1GetDifColorScale`に当たります。
    #[doc(alias = "MV1GetDifColorScale")]
    pub fn model_diffuse_color_scale(&self, model: &Model) -> Result<ColorF, Error> {
        Ok(self.model_state(model)?.material.diffuse_scale)
    }

    /// スペキュラカラーに掛ける倍率を設定します。`MV1SetSpcColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// 頂点のスペキュラカラーを使うメッシュには影響しません。アルファは使いません。
    #[doc(alias = "MV1SetSpcColorScale")]
    pub fn set_model_specular_color_scale(
        &self,
        model: &Model,
        scale: ColorF,
    ) -> Result<(), Error> {
        self.update_model(model, |state| {
            state.material.specular_scale = check_color("scale", scale)?;
            Ok(())
        })
    }

    /// スペキュラカラーに掛ける倍率を返します。`MV1GetSpcColorScale`に当たります。
    #[doc(alias = "MV1GetSpcColorScale")]
    pub fn model_specular_color_scale(&self, model: &Model) -> Result<ColorF, Error> {
        Ok(self.model_state(model)?.material.specular_scale)
    }

    /// エミッシブカラーに掛ける倍率を設定します。`MV1SetEmiColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// アルファは使いません。
    #[doc(alias = "MV1SetEmiColorScale")]
    pub fn set_model_emissive_color_scale(
        &self,
        model: &Model,
        scale: ColorF,
    ) -> Result<(), Error> {
        self.update_model(model, |state| {
            state.material.emissive_scale = check_color("scale", scale)?;
            Ok(())
        })
    }

    /// エミッシブカラーに掛ける倍率を返します。`MV1GetEmiColorScale`に当たります。
    #[doc(alias = "MV1GetEmiColorScale")]
    pub fn model_emissive_color_scale(&self, model: &Model) -> Result<ColorF, Error> {
        Ok(self.model_state(model)?.material.emissive_scale)
    }

    /// アンビエントカラーに掛ける倍率を設定します。`MV1SetAmbColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// アルファは使いません。
    #[doc(alias = "MV1SetAmbColorScale")]
    pub fn set_model_ambient_color_scale(&self, model: &Model, scale: ColorF) -> Result<(), Error> {
        self.update_model(model, |state| {
            state.material.ambient_scale = check_color("scale", scale)?;
            Ok(())
        })
    }

    /// アンビエントカラーに掛ける倍率を返します。`MV1GetAmbColorScale`に当たります。
    #[doc(alias = "MV1GetAmbColorScale")]
    pub fn model_ambient_color_scale(&self, model: &Model) -> Result<ColorF, Error> {
        Ok(self.model_state(model)?.material.ambient_scale)
    }

    /// 不透明度に掛ける値を設定します。`MV1SetOpacityRate`に当たります。既定値は1.0です。
    ///
    /// 0.0(透明)から1.0の範囲の外の値は、範囲に収めます。
    ///
    /// # Errors
    ///
    /// `rate`が非数のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetOpacityRate")]
    pub fn set_model_opacity_rate(&self, model: &Model, rate: f32) -> Result<(), Error> {
        self.update_model(model, |state| {
            state.material.opacity_rate = check_opacity_rate(rate)?;
            Ok(())
        })
    }

    /// 不透明度に掛ける値を返します。`MV1GetOpacityRate`に当たります。
    #[doc(alias = "MV1GetOpacityRate")]
    pub fn model_opacity_rate(&self, model: &Model) -> Result<f32, Error> {
        Ok(self.model_state(model)?.material.opacity_rate)
    }

    /// モデルに半透明の部分があるかを返します。`MV1GetSemiTransState`に当たります。
    ///
    /// 次のどれかに当てはまるメッシュがあれば、`true`です。表示しないメッシュも調べます。
    ///
    /// - 合成の方法(メッシュに設定したもの、なければ材質のもの)が、不透明なアルファブレンドでない
    /// - 材質のディフューズカラーのアルファか、その倍率のアルファが1.0でない。頂点の色を使うメッシュでは、代わりに、頂点の色のアルファが1.0でない
    /// - 不透明度に掛ける値が1.0でない
    /// - ディフューズマップの画像に、半透明の画素がある
    ///
    /// 倍率と不透明度には、フレームとメッシュに設定した値も掛けます。
    #[doc(alias = "MV1GetSemiTransState")]
    pub fn model_semi_trans_state(&self, model: &Model) -> Result<bool, Error> {
        let resource = model.0.get(self.enter())?;
        let data = resource.base.data.borrow();
        Ok(resource.has_semi_trans(&data, 0..data.meshes().len()))
    }

    /// 材質の番号の順に描くモデルかを返します。`MV1GetMaterialNumberOrderFlag`に当たります。
    ///
    /// 通常は、不透明なメッシュを先に、半透明のメッシュを後に描きます。PMDとPMXのファイルから作ったモデルでは、材質の番号の順に描きます。
    #[doc(alias = "MV1GetMaterialNumberOrderFlag")]
    pub fn model_material_number_order_flag(&self, model: &Model) -> Result<bool, Error> {
        let resource = model.0.get(self.enter())?;
        Ok(resource.base.data.borrow().material_number_order_draw())
    }
}

/// 3Dモデルの描き方を設定する関数です。
///
/// モデルの描画は、[`Dx::set_use_z_buffer_3d`]や[`Dx::set_draw_mode`]などの設定の代わりに、これらの設定に従います。
///
/// # Errors
///
/// 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき、[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    fn update_model_draw(
        &self,
        model: &Model,
        update: impl FnOnce(&mut ModelDrawSetting),
    ) -> Result<(), Error> {
        self.update_model(model, |state| {
            update(&mut state.draw);
            Ok(())
        })
    }

    /// Zバッファを使うかを設定します。`MV1SetUseZBuffer`に当たります。既定値は`true`です。
    #[doc(alias = "MV1SetUseZBuffer")]
    pub fn set_model_use_z_buffer(&self, model: &Model, use_z_buffer: bool) -> Result<(), Error> {
        self.update_model_draw(model, |setting| setting.use_z_buffer = use_z_buffer)
    }

    /// Zバッファに書き込むかを設定します。`MV1SetWriteZBuffer`に当たります。既定値は`true`です。
    #[doc(alias = "MV1SetWriteZBuffer")]
    pub fn set_model_write_z_buffer(&self, model: &Model, write: bool) -> Result<(), Error> {
        self.update_model_draw(model, |setting| setting.write_z_buffer = write)
    }

    /// Z値を比べる方法を設定します。`MV1SetZBufferCmpType`に当たります。既定値は[`CmpType::LessEqual`]です。
    #[doc(alias = "MV1SetZBufferCmpType")]
    pub fn set_model_z_buffer_cmp_type(
        &self,
        model: &Model,
        cmp_type: CmpType,
    ) -> Result<(), Error> {
        self.update_model_draw(model, |setting| setting.z_cmp_type = cmp_type)
    }

    /// Z値に足す補正の値を設定します。`MV1SetZBias`に当たります。既定値は0です。
    ///
    /// 値の意味は、[`Dx::set_z_bias_3d`]と同じです。
    #[doc(alias = "MV1SetZBias")]
    pub fn set_model_z_bias(&self, model: &Model, bias: i32) -> Result<(), Error> {
        self.update_model_draw(model, |setting| setting.z_bias = bias)
    }

    /// すべてのテクスチャの、拡大縮小の方法を設定します。`MV1SetSampleFilterMode`に当たります。
    ///
    /// 設定しなければ、ファイルに記録された、テクスチャごとの方法を使います。
    #[doc(alias = "MV1SetSampleFilterMode")]
    pub fn set_model_sample_filter_mode(
        &self,
        model: &Model,
        filter_mode: DrawMode,
    ) -> Result<(), Error> {
        self.update_model_draw(model, |setting| setting.filter_mode = Some(filter_mode))
    }

    /// [`DrawMode::Anisotropic`]で使う画素の数の上限を設定します。`MV1SetMaxAnisotropy`に当たります。既定値は16です。
    ///
    /// 1から16の範囲の外の値は、範囲に収めます。
    #[doc(alias = "MV1SetMaxAnisotropy")]
    pub fn set_model_max_anisotropy(&self, model: &Model, max_anisotropy: u8) -> Result<(), Error> {
        self.update_model_draw(model, |setting| {
            setting.max_anisotropy = max_anisotropy.clamp(1, 16);
        })
    }

    /// 三角形の辺だけを描くかを設定します。`MV1SetWireFrameDrawFlag`に当たります。既定値は`false`です。
    #[doc(alias = "MV1SetWireFrameDrawFlag")]
    pub fn set_model_wire_frame_draw_flag(
        &self,
        model: &Model,
        wire_frame: bool,
    ) -> Result<(), Error> {
        self.update_model_draw(model, |setting| setting.wire_frame = wire_frame)
    }

    /// アルファを掛けた色を描くかを設定します。`MV1SetUseDrawMulAlphaColor`に当たります。既定値は`false`です。
    ///
    /// `true`にすると、描画先のアルファも、アルファが掛かった色の画像として正しい値になります。
    /// 透明な画像を描画先にして、後で[`BlendMode::PmaAlpha`](crate::BlendMode::PmaAlpha)で描くときに使います。
    /// 合成の方法(メッシュに設定したもの、なければ材質のもの)が、アルファブレンドと加算のときだけに影響します。
    #[doc(alias = "MV1SetUseDrawMulAlphaColor")]
    pub fn set_model_use_draw_mul_alpha_color(
        &self,
        model: &Model,
        use_mul_alpha: bool,
    ) -> Result<(), Error> {
        self.update_model_draw(model, |setting| setting.use_mul_alpha = use_mul_alpha)
    }

    /// アルファを掛けた色を描くかを返します。`MV1GetUseDrawMulAlphaColor`に当たります。
    #[doc(alias = "MV1GetUseDrawMulAlphaColor")]
    pub fn model_use_draw_mul_alpha_color(&self, model: &Model) -> Result<bool, Error> {
        Ok(self.model_state(model)?.draw.use_mul_alpha)
    }
}

/// 3Dモデルの頂点の色の関数です。
///
/// 頂点のデータは、[`Dx::duplicate_model`]で作ったモデルと共有しているため、共有するすべてのモデルが変わります。
/// 1つだけを変えるには、[`Dx::create_clone_model`]で作ったモデルを使ってください。
///
/// # Errors
///
/// 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき、[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// すべてのメッシュで、材質の代わりに、頂点のディフューズカラーを使うかを設定します。
    /// `MV1SetUseVertDifColor`に当たります。
    #[doc(alias = "MV1SetUseVertDifColor")]
    pub fn set_model_use_vertex_diffuse_color(
        &self,
        model: &Model,
        use_vertex_color: bool,
    ) -> Result<(), Error> {
        let mut data = model.0.get(self.enter())?.base.data.borrow_mut();
        data.set_use_vertex_diffuse_color(use_vertex_color);
        Ok(())
    }

    /// すべてのメッシュで、材質の代わりに、頂点のスペキュラカラーを使うかを設定します。
    /// `MV1SetUseVertSpcColor`に当たります。
    #[doc(alias = "MV1SetUseVertSpcColor")]
    pub fn set_model_use_vertex_specular_color(
        &self,
        model: &Model,
        use_vertex_color: bool,
    ) -> Result<(), Error> {
        let mut data = model.0.get(self.enter())?.base.data.borrow_mut();
        data.set_use_vertex_specular_color(use_vertex_color);
        Ok(())
    }

    /// すべての頂点の色を、`model`の材質の色に書き換えます。`MV1RefreshVertColorFromMaterial`に当たります。
    ///
    /// ディフューズカラーとスペキュラカラーを書き換えます。[`Dx::set_model_diffuse_color_scale`]などの倍率は使いません。
    #[doc(alias = "MV1RefreshVertColorFromMaterial")]
    pub fn refresh_model_vertex_color_from_material(&self, model: &Model) -> Result<(), Error> {
        let resource = model.0.get(self.enter())?;
        let base = &resource.base;
        let materials = resource.materials.borrow();
        (base.data.borrow_mut()).refresh_vertex_colors_from_material(&materials.materials);
        base.buffers.clear();
        Ok(())
    }
}

/// すべての3Dモデルの描画に共通の設定の関数です。
impl Dx {
    /// 半透明のメッシュを描くかを設定します。`MV1SetSemiTransDrawMode`に当たります。
    ///
    /// 既定値は[`SemiTransDrawMode::Always`]です。半透明のメッシュを、ほかのものより後に描くときに使います。
    /// [`Dx::draw_model`]と[`Dx::draw_model_frame`]だけに影響します。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, models: &[dxrust::Model]) -> Result<(), dxrust::Error> {
    /// use dxrust::SemiTransDrawMode;
    ///
    /// for mode in [SemiTransDrawMode::NotSemiTransOnly, SemiTransDrawMode::SemiTransOnly] {
    ///     dx.set_model_semi_trans_draw_mode(mode);
    ///     for model in models {
    ///         dx.draw_model(model)?;
    ///     }
    /// }
    /// dx.set_model_semi_trans_draw_mode(SemiTransDrawMode::Always);
    /// # Ok(())
    /// # }
    /// ```
    #[doc(alias = "MV1SetSemiTransDrawMode")]
    pub fn set_model_semi_trans_draw_mode(&self, mode: SemiTransDrawMode) {
        self.enter()
            .graphics
            .update_model_setting(|setting| setting.semi_trans_draw_mode = mode);
    }

    /// モデルの描画で出力する値を設定します。`MV1SetDrawMode`に当たります。既定値は[`ModelDrawMode::Normal`]です。
    ///
    /// シャドウマップに描くときと、利用者のシェーダーで描くとき([`Dx::set_use_model_orig_shader`])には使いません。
    #[doc(alias = "MV1SetDrawMode")]
    pub fn set_model_draw_mode(&self, mode: ModelDrawMode) {
        self.enter()
            .graphics
            .update_model_setting(|setting| setting.draw_mode = mode);
    }

    /// モデルを、利用者のシェーダーで描くかを設定します。`MV1SetUseOrigShader`に当たります。既定値は`false`です。
    ///
    /// [`Dx::set_use_vertex_shader`]と[`Dx::set_use_pixel_shader`]で設定したシェーダーで描きます。両方とも必要です。
    ///
    /// 頂点シェーダーには、次の頂点を渡します。使わない値は、宣言しなくてもかまいません。
    ///
    /// ```hlsl
    /// struct Input
    /// {
    ///     float3 Position     : POSITION0;     // 座標
    ///     float3 Normal       : NORMAL0;       // 法線
    ///     float4 Diffuse      : COLOR0;        // ディフューズカラー(赤、緑、青、アルファの順。0.0から1.0)
    ///     float4 Specular     : COLOR1;        // スペキュラカラー(同じ)
    ///     float4 TexCoords0   : TEXCOORD0;     // テクスチャの座標。3つ目と4つ目は1.0
    ///     float4 TexCoords1   : TEXCOORD1;     // 2組目の座標。なければ1組目と同じ
    ///     // 法線マップを持つ材質だけ
    ///     float3 Tangent      : TANGENT0;      // 接線
    ///     float3 Binormal     : BINORMAL0;     // 従法線
    ///     // ボーンで動く頂点だけ
    ///     int4   BlendIndices0 : BLENDINDICES0; // ボーンの行列の最初の行(ボーンの番号の3倍)
    ///     float4 BlendWeight0  : BLENDWEIGHT0;  // ボーンの影響の強さ
    ///     // 5個以上のボーンで動く頂点があるときだけ
    ///     int4   BlendIndices1 : BLENDINDICES1;
    ///     float4 BlendWeight1  : BLENDWEIGHT1;
    /// };
    /// ```
    ///
    /// 9個以上のボーンで動く頂点は、ボーンで動かした後の座標などを、ボーンで動かない頂点として渡します。
    /// 頂点に、シェーダーが読む値がなければ、[`GraphicsError::VertexLayoutMismatch`](crate::GraphicsError::VertexLayoutMismatch)に
    /// なります。
    ///
    /// 定数バッファには、DxLibの`DxShader_Common_D3D11.h`などと同じ並びで、行列、ライト、材質、フォグなどの値を渡します。
    /// 頂点シェーダーではb0からb3、ピクセルシェーダーではb0からb2を使います。
    /// [`Dx::set_shader_constant_buffer`]で同じ番号を設定すると、設定した方を渡します。
    ///
    /// 原点から遠くてもずれないように、`LocalWorldMatrix`は、座標をワールド座標ではなくビュー座標(カメラから見た座標)に
    /// 変換する行列にし、`ViewMatrix`は何も変えない行列にします。ライトの位置と向き、影の計算に使う行列も、ビュー座標が基準です。
    /// ワールド座標が必要なら、利用者の定数バッファで渡してください。
    ///
    /// 画像の番号には、次のものを渡します。
    ///
    /// | 番号 | 画像 |
    /// |---|---|
    /// | 0 | ディフューズマップ。なければ、白い画像 |
    /// | 1 | 法線マップ。なければ、渡さない |
    /// | 2 | スペキュラマップ。なければ、白い画像 |
    /// | 3 | トゥーンレンダリングの材質だけ: 拡散光のグラデーション |
    /// | 4 | トゥーンレンダリングの材質だけ: 鏡面反射光のグラデーション |
    /// | 5 | トゥーンレンダリングの材質だけ: スフィアマップ。なければ、渡さない |
    /// | 6 | トゥーンレンダリングの材質だけ: 赤、緑、青を座標にして読むと、その色の、最も明るい色になる3次元の画像 |
    /// | 7 | 2枚目のディフューズマップ。なければ、渡さない |
    /// | 8から10 | シャドウマップ |
    ///
    /// [`Dx::set_use_texture_to_shader`]で同じ番号を設定すると、設定した方を渡します。
    ///
    /// 合成の方法、カリング、Zバッファは、ライブラリのシェーダーで描くときと同じ設定になります。
    #[doc(alias = "MV1SetUseOrigShader")]
    pub fn set_use_model_orig_shader(&self, use_orig_shader: bool) {
        self.enter()
            .graphics
            .update_model_setting(|setting| setting.use_orig_shader = use_orig_shader);
    }
}
