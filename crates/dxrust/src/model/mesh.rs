//! モデルのメッシュの情報と、メッシュごとの表示、色、描き方の設定。

use std::cell::{Ref, RefMut};

use dxrust_core::{ColorF, Error as CoreError, math::Vector};
use dxrust_model::{MeshDrawMaterial, ModelData};

use super::{Model, ModelResource, control::check_opacity_rate, draw::check_index};
use crate::{
    BlendMode,
    Culling,
    Dx,
    Error,
    graphics::{blend_mode, check_color, culling, to_draw_blend_mode, to_mesh_culling},
};

const MESH_INDEX: &str = "mesh_index";

impl Dx {
    /// `mesh_index`番目のメッシュがあることを確かめて、モデルの資源とデータを返す。
    fn model_mesh<'a>(
        &'a self,
        model: &'a Model,
        mesh_index: usize,
    ) -> Result<(&'a ModelResource, Ref<'a, ModelData>), Error> {
        let resource = model.0.get(self.enter())?;
        let data = resource.base.data.borrow();
        check_index(MESH_INDEX, mesh_index, data.meshes().len())?;
        Ok((resource, data))
    }

    fn model_mesh_state(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<MeshDrawMaterial, Error> {
        let (resource, _) = self.model_mesh(model, mesh_index)?;
        let meshes = resource.meshes.borrow();
        Ok(meshes[mesh_index])
    }

    /// `mesh_index`番目のメッシュに設定した値を、書き換えられるようにして返す。
    fn model_mesh_state_mut<'a>(
        &'a self,
        model: &'a Model,
        mesh_index: usize,
    ) -> Result<RefMut<'a, MeshDrawMaterial>, Error> {
        let (resource, _) = self.model_mesh(model, mesh_index)?;
        let meshes = resource.meshes.borrow_mut();
        Ok(RefMut::map(meshes, |meshes| &mut meshes[mesh_index]))
    }

    /// `mesh_index`番目のメッシュがあることを確かめて、モデルが共有するデータを`update`で変える。
    fn update_model_base_mesh(
        &self,
        model: &Model,
        mesh_index: usize,
        update: impl FnOnce(&mut ModelData),
    ) -> Result<(), Error> {
        let (resource, data) = self.model_mesh(model, mesh_index)?;
        drop(data);
        update(&mut resource.base.data.borrow_mut());
        Ok(())
    }
}

/// 3Dモデルのメッシュを調べる関数です。
///
/// メッシュは、同じ材質の三角形の集まりです。どのメッシュも、1つのフレームに属します。番号は、モデル全体で0から始まります。
/// フレームのメッシュの番号は、[`Dx::model_frame_mesh`]で調べられます。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// let player = dx.load_model("player.mv1")?;
/// // 「Sword」の材質を使うメッシュを隠す。
/// for mesh in 0..dx.model_mesh_num(&player)? {
///     let material = dx.model_mesh_material(&player, mesh)?;
///     if dx.model_material_name(&player, material)? == "Sword" {
///         dx.set_model_mesh_visible(&player, mesh, false)?;
///     }
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `mesh_index`番目のメッシュがないとき: [`CoreError::InvalidArgument`]
impl Dx {
    /// メッシュの数を返します。`MV1GetMeshNum`に当たります。
    #[doc(alias = "MV1GetMeshNum")]
    pub fn model_mesh_num(&self, model: &Model) -> Result<usize, Error> {
        Ok(model.0.get(self.enter())?.base.data.borrow().meshes().len())
    }

    /// メッシュが使う材質の番号を返します。`MV1GetMeshMaterial`に当たります。
    #[doc(alias = "MV1GetMeshMaterial")]
    pub fn model_mesh_material(&self, model: &Model, mesh_index: usize) -> Result<usize, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        Ok(data.meshes()[mesh_index].material)
    }

    /// メッシュを描くときの、頂点の数を返します。`MV1GetMeshVertexNum`に当たります。
    ///
    /// メッシュを一度に描ける大きさに分けた、三角形のリストごとに数えます。複数のリストが使う頂点は、それぞれで数えます。
    #[doc(alias = "MV1GetMeshVertexNum")]
    pub fn model_mesh_vertex_num(&self, model: &Model, mesh_index: usize) -> Result<usize, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        Ok(data.mesh_vertex_num(mesh_index))
    }

    /// メッシュの三角形の数を返します。`MV1GetMeshTriangleNum`に当たります。
    #[doc(alias = "MV1GetMeshTriangleNum")]
    pub fn model_mesh_triangle_num(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<usize, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        Ok(data.mesh_triangle_num(mesh_index))
    }

    /// メッシュの頂点の、X、Y、Z座標それぞれの最大値を返します。`MV1GetMeshMaxPosition`に当たります。
    ///
    /// メッシュが属するフレームの座標での値です。ボーンやシェイプで動く前の頂点を使います。頂点がなければ`None`を返します。
    ///
    /// すべての頂点を調べるため、何度も使う値は、変数に入れておいてください。
    #[doc(alias = "MV1GetMeshMaxPosition")]
    pub fn model_mesh_max_position(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<Option<Vector>, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        Ok(data.mesh_bounds(mesh_index).map(|(_, max)| max))
    }

    /// メッシュの頂点の、X、Y、Z座標それぞれの最小値を返します。`MV1GetMeshMinPosition`に当たります。
    ///
    /// 使う頂点は、[`Dx::model_mesh_max_position`]と同じです。
    #[doc(alias = "MV1GetMeshMinPosition")]
    pub fn model_mesh_min_position(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<Option<Vector>, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        Ok(data.mesh_bounds(mesh_index).map(|(min, _)| min))
    }

    /// メッシュを一度に描ける大きさに分けた、三角形のリストの数を返します。`MV1GetMeshTListNum`に当たります。
    #[doc(alias = "MV1GetMeshTListNum")]
    pub fn model_mesh_triangle_list_num(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<usize, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        Ok(data.meshes()[mesh_index].triangle_lists.len())
    }

    /// メッシュの`index`番目の三角形のリストの、モデルでの番号を返します。`MV1GetMeshTList`に当たります。
    ///
    /// 番号は、[`Dx::draw_model_triangle_list`]に渡せます。
    ///
    /// # Errors
    ///
    /// `index`が、[`Dx::model_mesh_triangle_list_num`]の値以上のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1GetMeshTList")]
    pub fn model_mesh_triangle_list(
        &self,
        model: &Model,
        mesh_index: usize,
        index: usize,
    ) -> Result<usize, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        let list = data.meshes()[mesh_index].triangle_lists.clone().nth(index);
        let reason = "メッシュの三角形のリストの数より小さくしてください";
        Ok(list.ok_or(CoreError::invalid_argument("index", reason))?)
    }

    /// シェイプで変形するメッシュかを返します。`MV1GetMeshShapeFlag`に当たります。
    #[doc(alias = "MV1GetMeshShapeFlag")]
    pub fn model_mesh_shape_flag(&self, model: &Model, mesh_index: usize) -> Result<bool, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        Ok(data.meshes()[mesh_index].shape)
    }

    /// メッシュに半透明の部分があるかを返します。`MV1GetMeshSemiTransState`に当たります。
    ///
    /// 調べる内容は、[`Dx::model_semi_trans_state`]と同じです。モデルとフレームの色の倍率なども反映します。
    #[doc(alias = "MV1GetMeshSemiTransState")]
    pub fn model_mesh_semi_trans_state(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<bool, Error> {
        let (resource, data) = self.model_mesh(model, mesh_index)?;
        Ok(resource.has_semi_trans(&data, [mesh_index]))
    }
}

/// 3Dモデルのメッシュごとの、表示、色、合成の方法の関数です。
///
/// 色の倍率と不透明度は、モデル、フレーム、メッシュの値をすべて掛けます。色の倍率は、掛けるたびに、-1,000,000から1,000,000の
/// 範囲に収めます。モデル、フレーム、メッシュのどれかを表示しない設定にすると、描きません。
///
/// 設定は、[`Dx::duplicate_model`]で作ったモデルでも別々です。輪郭線にも、表示、不透明度、合成の方法の設定を使います。
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `mesh_index`番目のメッシュがないときと、色の成分が非数か、絶対値が1,000,000を超えるとき:
///   [`CoreError::InvalidArgument`]。設定は変わりません。
impl Dx {
    /// メッシュを表示するかを設定します。`MV1SetMeshVisible`に当たります。
    ///
    /// 既定値は、モデルを作ったときの[`Dx::model_mesh_base_visible`]の値です。
    #[doc(alias = "MV1SetMeshVisible")]
    pub fn set_model_mesh_visible(
        &self,
        model: &Model,
        mesh_index: usize,
        visible: bool,
    ) -> Result<(), Error> {
        self.model_mesh_state_mut(model, mesh_index)?.scale.visible = visible;
        Ok(())
    }

    /// [`Dx::set_model_mesh_visible`]の設定を返します。`MV1GetMeshVisible`に当たります。
    ///
    /// モデルとフレームの設定は反映しません。
    #[doc(alias = "MV1GetMeshVisible")]
    pub fn model_mesh_visible(&self, model: &Model, mesh_index: usize) -> Result<bool, Error> {
        Ok(self.model_mesh_state(model, mesh_index)?.scale.visible)
    }

    /// ディフューズカラーに掛ける倍率を設定します。`MV1SetMeshDifColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// 倍率の使い方と、アルファが0のときに描かないことは、[`Dx::set_model_diffuse_color_scale`]と同じです。
    #[doc(alias = "MV1SetMeshDifColorScale")]
    pub fn set_model_mesh_diffuse_color_scale(
        &self,
        model: &Model,
        mesh_index: usize,
        scale: ColorF,
    ) -> Result<(), Error> {
        let mut state = self.model_mesh_state_mut(model, mesh_index)?;
        state.scale.diffuse_scale = check_color("scale", scale)?;
        Ok(())
    }

    /// ディフューズカラーに掛ける倍率を返します。`MV1GetMeshDifColorScale`に当たります。
    #[doc(alias = "MV1GetMeshDifColorScale")]
    pub fn model_mesh_diffuse_color_scale(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<ColorF, Error> {
        let state = self.model_mesh_state(model, mesh_index)?;
        Ok(state.scale.diffuse_scale)
    }

    /// スペキュラカラーに掛ける倍率を設定します。`MV1SetMeshSpcColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// 倍率の使い方は、[`Dx::set_model_specular_color_scale`]と同じです。
    #[doc(alias = "MV1SetMeshSpcColorScale")]
    pub fn set_model_mesh_specular_color_scale(
        &self,
        model: &Model,
        mesh_index: usize,
        scale: ColorF,
    ) -> Result<(), Error> {
        let mut state = self.model_mesh_state_mut(model, mesh_index)?;
        state.scale.specular_scale = check_color("scale", scale)?;
        Ok(())
    }

    /// スペキュラカラーに掛ける倍率を返します。`MV1GetMeshSpcColorScale`に当たります。
    #[doc(alias = "MV1GetMeshSpcColorScale")]
    pub fn model_mesh_specular_color_scale(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<ColorF, Error> {
        let state = self.model_mesh_state(model, mesh_index)?;
        Ok(state.scale.specular_scale)
    }

    /// エミッシブカラーに掛ける倍率を設定します。`MV1SetMeshEmiColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// 倍率の使い方は、[`Dx::set_model_emissive_color_scale`]と同じです。
    #[doc(alias = "MV1SetMeshEmiColorScale")]
    pub fn set_model_mesh_emissive_color_scale(
        &self,
        model: &Model,
        mesh_index: usize,
        scale: ColorF,
    ) -> Result<(), Error> {
        let mut state = self.model_mesh_state_mut(model, mesh_index)?;
        state.scale.emissive_scale = check_color("scale", scale)?;
        Ok(())
    }

    /// エミッシブカラーに掛ける倍率を返します。`MV1GetMeshEmiColorScale`に当たります。
    #[doc(alias = "MV1GetMeshEmiColorScale")]
    pub fn model_mesh_emissive_color_scale(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<ColorF, Error> {
        let state = self.model_mesh_state(model, mesh_index)?;
        Ok(state.scale.emissive_scale)
    }

    /// アンビエントカラーに掛ける倍率を設定します。`MV1SetMeshAmbColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// 倍率の使い方は、[`Dx::set_model_ambient_color_scale`]と同じです。
    #[doc(alias = "MV1SetMeshAmbColorScale")]
    pub fn set_model_mesh_ambient_color_scale(
        &self,
        model: &Model,
        mesh_index: usize,
        scale: ColorF,
    ) -> Result<(), Error> {
        let mut state = self.model_mesh_state_mut(model, mesh_index)?;
        state.scale.ambient_scale = check_color("scale", scale)?;
        Ok(())
    }

    /// アンビエントカラーに掛ける倍率を返します。`MV1GetMeshAmbColorScale`に当たります。
    #[doc(alias = "MV1GetMeshAmbColorScale")]
    pub fn model_mesh_ambient_color_scale(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<ColorF, Error> {
        let state = self.model_mesh_state(model, mesh_index)?;
        Ok(state.scale.ambient_scale)
    }

    /// 不透明度に掛ける値を設定します。`MV1SetMeshOpacityRate`に当たります。既定値は1.0です。
    ///
    /// 0.0(透明)から1.0の範囲の外の値は、範囲に収めます。
    ///
    /// # Errors
    ///
    /// `rate`が非数のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMeshOpacityRate")]
    pub fn set_model_mesh_opacity_rate(
        &self,
        model: &Model,
        mesh_index: usize,
        rate: f32,
    ) -> Result<(), Error> {
        let mut state = self.model_mesh_state_mut(model, mesh_index)?;
        state.scale.opacity_rate = check_opacity_rate(rate)?;
        Ok(())
    }

    /// 不透明度に掛ける値を返します。`MV1GetMeshOpacityRate`に当たります。
    #[doc(alias = "MV1GetMeshOpacityRate")]
    pub fn model_mesh_opacity_rate(&self, model: &Model, mesh_index: usize) -> Result<f32, Error> {
        Ok(self.model_mesh_state(model, mesh_index)?.scale.opacity_rate)
    }

    /// 描画する色と描画先の色を混ぜる方法を設定します。`MV1SetMeshDrawBlendMode`に当たります。
    ///
    /// `None`(既定値)なら、材質の方法([`Dx::set_model_material_draw_blend_mode`])を使います。不透明度の倍率は変わりません。
    ///
    /// # Errors
    ///
    /// `blend_mode`が[`BlendMode::Custom`]のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMeshDrawBlendMode")]
    pub fn set_model_mesh_draw_blend_mode(
        &self,
        model: &Model,
        mesh_index: usize,
        blend_mode: Option<BlendMode>,
    ) -> Result<(), Error> {
        let mut state = self.model_mesh_state_mut(model, mesh_index)?;
        state.draw_blend_mode = match blend_mode {
            Some(mode) => {
                let reason = "`BlendMode::Custom`は、モデルには使えません";
                let error = CoreError::invalid_argument("blend_mode", reason);
                Some(to_draw_blend_mode(mode).ok_or(error)?)
            }
            None => None,
        };
        Ok(())
    }

    /// [`Dx::set_model_mesh_draw_blend_mode`]の設定を返します。`MV1GetMeshDrawBlendMode`に当たります。
    #[doc(alias = "MV1GetMeshDrawBlendMode")]
    pub fn model_mesh_draw_blend_mode(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<Option<BlendMode>, Error> {
        let state = self.model_mesh_state(model, mesh_index)?;
        Ok(state.draw_blend_mode.map(blend_mode))
    }

    /// 合成の方法と一緒に使う、不透明度の倍率を設定します。`MV1SetMeshDrawBlendParam`に当たります。
    ///
    /// 255で元のまま、0で透明になります。`None`(既定値)なら、材質の倍率([`Dx::set_model_material_draw_blend_mode`]の`param`)を
    /// 使います。[`Dx::set_model_mesh_opacity_rate`]の値も掛けます。
    #[doc(alias = "MV1SetMeshDrawBlendParam")]
    pub fn set_model_mesh_draw_blend_param(
        &self,
        model: &Model,
        mesh_index: usize,
        param: Option<u8>,
    ) -> Result<(), Error> {
        self.model_mesh_state_mut(model, mesh_index)?
            .draw_blend_param = param;
        Ok(())
    }

    /// [`Dx::set_model_mesh_draw_blend_param`]の設定を返します。`MV1GetMeshDrawBlendParam`に当たります。
    #[doc(alias = "MV1GetMeshDrawBlendParam")]
    pub fn model_mesh_draw_blend_param(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<Option<u8>, Error> {
        Ok(self.model_mesh_state(model, mesh_index)?.draw_blend_param)
    }
}

/// 3Dモデルのメッシュごとの、共有するデータの設定の関数です。
///
/// [`Dx::duplicate_model`]で作ったモデルと共有するデータを変えるため、共有するすべてのモデルに影響します。
/// 1つだけを変えるには、[`Dx::create_clone_model`]で作ったモデルを使ってください。
/// [`Dx::save_model_to_mv1_file`]でも保存します。
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `mesh_index`番目のメッシュがないとき: [`CoreError::InvalidArgument`]
impl Dx {
    /// これから作るモデルで、メッシュを初めに表示するかを設定します。`MV1SetMeshBaseVisible`に当たります。
    ///
    /// この後に[`Dx::duplicate_model`]と[`Dx::create_clone_model`]で作ったモデルの、[`Dx::model_mesh_visible`]の初めの値になります。
    /// もうあるモデルの表示は変わりません。
    #[doc(alias = "MV1SetMeshBaseVisible")]
    pub fn set_model_mesh_base_visible(
        &self,
        model: &Model,
        mesh_index: usize,
        visible: bool,
    ) -> Result<(), Error> {
        self.update_model_base_mesh(model, mesh_index, |data| {
            data.set_mesh_visible(mesh_index, visible);
        })
    }

    /// これから作るモデルで、メッシュを初めに表示するかを返します。`MV1GetMeshBaseVisible`に当たります。
    #[doc(alias = "MV1GetMeshBaseVisible")]
    pub fn model_mesh_base_visible(&self, model: &Model, mesh_index: usize) -> Result<bool, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        Ok(data.meshes()[mesh_index].visible)
    }

    /// 描かない面の向きを設定します。`MV1SetMeshBackCulling`に当たります。
    ///
    /// 普通のモデルでは、[`Culling::None`]なら両面を、[`Culling::Left`]なら表だけを、[`Culling::Right`]なら裏だけを描きます。
    /// 向きは画面で決まるので、鏡のように反転する行列を設定したモデルでは、表と裏が逆になります。
    /// 影を描くときと、輪郭線には使いません。
    #[doc(alias = "MV1SetMeshBackCulling")]
    pub fn set_model_mesh_back_culling(
        &self,
        model: &Model,
        mesh_index: usize,
        culling: Culling,
    ) -> Result<(), Error> {
        self.update_model_base_mesh(model, mesh_index, |data| {
            data.set_mesh_back_culling(mesh_index, to_mesh_culling(culling));
        })
    }

    /// 描かない面の向きを返します。`MV1GetMeshBackCulling`に当たります。
    #[doc(alias = "MV1GetMeshBackCulling")]
    pub fn model_mesh_back_culling(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<Culling, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        Ok(culling(data.meshes()[mesh_index].back_culling))
    }

    /// 材質の代わりに、頂点のディフューズカラーを使うかを設定します。`MV1SetMeshUseVertDifColor`に当たります。
    ///
    /// すべてのメッシュを一度に設定するには、[`Dx::set_model_use_vertex_diffuse_color`]を使います。
    #[doc(alias = "MV1SetMeshUseVertDifColor")]
    pub fn set_model_mesh_use_vertex_diffuse_color(
        &self,
        model: &Model,
        mesh_index: usize,
        use_vertex_color: bool,
    ) -> Result<(), Error> {
        self.update_model_base_mesh(model, mesh_index, |data| {
            data.set_mesh_use_vertex_diffuse_color(mesh_index, use_vertex_color);
        })
    }

    /// 材質の代わりに、頂点のディフューズカラーを使うかを返します。`MV1GetMeshUseVertDifColor`に当たります。
    #[doc(alias = "MV1GetMeshUseVertDifColor")]
    pub fn model_mesh_use_vertex_diffuse_color(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<bool, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        Ok(data.meshes()[mesh_index].use_vertex_diffuse_color)
    }

    /// 材質の代わりに、頂点のスペキュラカラーを使うかを設定します。`MV1SetMeshUseVertSpcColor`に当たります。
    ///
    /// すべてのメッシュを一度に設定するには、[`Dx::set_model_use_vertex_specular_color`]を使います。
    #[doc(alias = "MV1SetMeshUseVertSpcColor")]
    pub fn set_model_mesh_use_vertex_specular_color(
        &self,
        model: &Model,
        mesh_index: usize,
        use_vertex_color: bool,
    ) -> Result<(), Error> {
        self.update_model_base_mesh(model, mesh_index, |data| {
            data.set_mesh_use_vertex_specular_color(mesh_index, use_vertex_color);
        })
    }

    /// 材質の代わりに、頂点のスペキュラカラーを使うかを返します。`MV1GetMeshUseVertSpcColor`に当たります。
    #[doc(alias = "MV1GetMeshUseVertSpcColor")]
    pub fn model_mesh_use_vertex_specular_color(
        &self,
        model: &Model,
        mesh_index: usize,
    ) -> Result<bool, Error> {
        let (_, data) = self.model_mesh(model, mesh_index)?;
        Ok(data.meshes()[mesh_index].use_vertex_specular_color)
    }
}
