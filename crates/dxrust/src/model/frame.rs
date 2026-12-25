//! モデルのフレームの情報と、フレームごとの行列、色、画像の座標の設定。

use std::cell::{Ref, RefMut};

use dxrust_core::{
    ColorF,
    Error as CoreError,
    math::{Float2, MatrixD, Vector, VectorD},
};
use dxrust_model::{DrawMaterial, Frame, ModelData};

use super::{
    Model,
    ModelResource,
    control::{check_opacity_rate, to_affine},
    draw::check_index,
};
use crate::{
    Dx,
    Error,
    graphics::{
        IDENTITY_TEXTURE_TRANSFORM,
        TextureTransform,
        check_color,
        matrix_texture_transform,
        texture_transform,
    },
};

/// フレームごとに設定した値。原典の`MV1_FRAME`に当たる。
#[derive(Debug, Clone, Copy)]
pub(super) struct FrameState {
    /// フレームの座標を、親の座標に変える行列。
    pub(super) user_local_matrix: Option<MatrixD>,
    /// フレームの座標を、ワールド座標に変える行列。`user_local_matrix`があれば使わない。
    pub(super) user_local_world_matrix: Option<MatrixD>,
    pub(super) material: DrawMaterial,
    pub(super) texture_transform: TextureTransform,
}

impl FrameState {
    pub(super) fn new(frame: &Frame) -> Self {
        Self {
            user_local_matrix: None,
            user_local_world_matrix: None,
            material: DrawMaterial::with_visible(frame.visible),
            texture_transform: IDENTITY_TEXTURE_TRANSFORM,
        }
    }
}

const FRAME_INDEX: &str = "frame_index";

impl Dx {
    /// `frame_index`番目のフレームがあることを確かめて、モデルの資源とデータを返す。
    fn model_frame<'a>(
        &'a self,
        model: &'a Model,
        frame_index: usize,
    ) -> Result<(&'a ModelResource, Ref<'a, ModelData>), Error> {
        let resource = model.0.get(self.enter())?;
        let data = resource.base.data.borrow();
        check_index(FRAME_INDEX, frame_index, data.frames().len())?;
        Ok((resource, data))
    }

    /// `parent`が`Some`なら、その番号のフレームがあることを確かめて、モデルのデータを返す。
    fn model_parent_frame<'a>(
        &'a self,
        model: &'a Model,
        parent: Option<usize>,
    ) -> Result<Ref<'a, ModelData>, Error> {
        let data = model.0.get(self.enter())?.base.data.borrow();
        if let Some(parent) = parent {
            check_index("parent", parent, data.frames().len())?;
        }
        Ok(data)
    }

    fn model_frame_state(&self, model: &Model, frame_index: usize) -> Result<FrameState, Error> {
        let (resource, _) = self.model_frame(model, frame_index)?;
        let frames = resource.frames.borrow();
        Ok(frames[frame_index])
    }

    /// `frame_index`番目のフレームに設定した値を、書き換えられるようにして返す。
    fn model_frame_state_mut<'a>(
        &'a self,
        model: &'a Model,
        frame_index: usize,
    ) -> Result<RefMut<'a, FrameState>, Error> {
        let (resource, _) = self.model_frame(model, frame_index)?;
        let frames = resource.frames.borrow_mut();
        Ok(RefMut::map(frames, |frames| &mut frames[frame_index]))
    }
}

/// 3Dモデルのフレームを調べる関数です。
///
/// フレームは、モデルの階層を作る節です。メッシュを持つものと、頂点を動かすボーンになるものがあります。
/// 番号は0から始まり、親のフレームの後に、そのすべての子孫が続きます。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// let player = dx.load_model("player.mv1")?;
/// let sword = dx.load_model("sword.mv1")?;
/// // 手のフレームに、剣を持たせる。
/// if let Some(hand) = dx.search_model_frame(&player, "RightHand")? {
///     let matrix = dx.model_frame_local_world_matrix(&player, hand)?;
///     dx.set_model_matrix(&sword, Some(matrix))?;
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `frame_index`か`parent`の番号のフレームがないとき: [`CoreError::InvalidArgument`]
impl Dx {
    /// フレームの数を返します。`MV1GetFrameNum`に当たります。
    #[doc(alias = "MV1GetFrameNum")]
    pub fn model_frame_num(&self, model: &Model) -> Result<usize, Error> {
        Ok(model.0.get(self.enter())?.base.data.borrow().frames().len())
    }

    /// 名前が`name`のフレームの番号を返します。`MV1SearchFrame`に当たります。
    ///
    /// 同じ名前のフレームが複数あれば、最も小さい番号を返します。なければ`None`を返します。
    #[doc(alias = "MV1SearchFrame")]
    #[doc(alias = "MV1SearchFrameWithStrLen")]
    pub fn search_model_frame(&self, model: &Model, name: &str) -> Result<Option<usize>, Error> {
        let data = self.model_parent_frame(model, None)?;
        Ok(data.search_frame(name))
    }

    /// `parent`番目のフレームの子孫から、名前が`name`のフレームを探します。`MV1SearchFrameChild`に当たります。
    ///
    /// 直接の子だけでなく、子の子なども探します。`parent`が`None`なら、親のないフレームだけから探します。
    /// 同じ名前のフレームが複数あれば、最も小さい番号を返します。なければ`None`を返します。
    #[doc(alias = "MV1SearchFrameChild")]
    #[doc(alias = "MV1SearchFrameChildWithStrLen")]
    pub fn search_model_frame_child(
        &self,
        model: &Model,
        parent: Option<usize>,
        name: &str,
    ) -> Result<Option<usize>, Error> {
        let data = self.model_parent_frame(model, parent)?;
        Ok(data.search_frame_child(parent, name))
    }

    /// フレームの名前を返します。`MV1GetFrameName`と`MV1GetFrameName2`に当たります。
    #[doc(alias = "MV1GetFrameName")]
    #[doc(alias = "MV1GetFrameName2")]
    pub fn model_frame_name(&self, model: &Model, frame_index: usize) -> Result<String, Error> {
        let (_, data) = self.model_frame(model, frame_index)?;
        Ok(data.frames()[frame_index].name.clone())
    }

    /// 親のフレームの番号を返します。`MV1GetFrameParent`に当たります。親がなければ`None`を返します。
    #[doc(alias = "MV1GetFrameParent")]
    pub fn model_frame_parent(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<Option<usize>, Error> {
        let (_, data) = self.model_frame(model, frame_index)?;
        Ok(data.frames()[frame_index].parent)
    }

    /// `parent`番目のフレームの、直接の子の数を返します。`MV1GetFrameChildNum`に当たります。
    ///
    /// `parent`が`None`なら、親のないフレームの数を返します。
    #[doc(alias = "MV1GetFrameChildNum")]
    pub fn model_frame_child_num(
        &self,
        model: &Model,
        parent: Option<usize>,
    ) -> Result<usize, Error> {
        let data = self.model_parent_frame(model, parent)?;
        Ok(match parent {
            Some(parent) => data.children(parent).count(),
            None => data.top_frames().count(),
        })
    }

    /// `parent`番目のフレームの、`child_index`番目の直接の子の番号を返します。`MV1GetFrameChild`に当たります。
    ///
    /// `parent`が`None`なら、親のないフレームのうち、`child_index`番目のものの番号を返します。
    ///
    /// # Errors
    ///
    /// `child_index`が、[`Dx::model_frame_child_num`]の値以上のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1GetFrameChild")]
    pub fn model_frame_child(
        &self,
        model: &Model,
        parent: Option<usize>,
        child_index: usize,
    ) -> Result<usize, Error> {
        let data = self.model_parent_frame(model, parent)?;
        let child = match parent {
            Some(parent) => data.children(parent).nth(child_index),
            None => data.top_frames().nth(child_index),
        };
        let reason = "子のフレームの数より小さくしてください";
        Ok(child.ok_or(CoreError::invalid_argument("child_index", reason))?)
    }

    /// フレームが持つメッシュの数を返します。`MV1GetFrameMeshNum`に当たります。子のフレームのメッシュは含みません。
    #[doc(alias = "MV1GetFrameMeshNum")]
    pub fn model_frame_mesh_num(&self, model: &Model, frame_index: usize) -> Result<usize, Error> {
        let (_, data) = self.model_frame(model, frame_index)?;
        Ok(data.frames()[frame_index].meshes.len())
    }

    /// フレームが持つ`index`番目のメッシュの、モデルでの番号を返します。`MV1GetFrameMesh`に当たります。
    ///
    /// # Errors
    ///
    /// `index`が、[`Dx::model_frame_mesh_num`]の値以上のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1GetFrameMesh")]
    pub fn model_frame_mesh(
        &self,
        model: &Model,
        frame_index: usize,
        index: usize,
    ) -> Result<usize, Error> {
        let (_, data) = self.model_frame(model, frame_index)?;
        let mesh = data.frames()[frame_index].meshes.clone().nth(index);
        let reason = "フレームが持つメッシュの数より小さくしてください";
        Ok(mesh.ok_or(CoreError::invalid_argument("index", reason))?)
    }

    /// フレームのメッシュを描くときの、頂点の数を返します。`MV1GetFrameVertexNum`に当たります。
    ///
    /// メッシュを一度に描ける大きさに分けた、三角形のリストごとに数えます。複数のリストが使う頂点は、それぞれで数えます。
    /// 子のフレームは含みません。
    #[doc(alias = "MV1GetFrameVertexNum")]
    pub fn model_frame_vertex_num(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<usize, Error> {
        let (_, data) = self.model_frame(model, frame_index)?;
        Ok(data.frame_vertex_num(frame_index))
    }

    /// フレームのメッシュの、三角形の数を返します。`MV1GetFrameTriangleNum`に当たります。子のフレームは含みません。
    #[doc(alias = "MV1GetFrameTriangleNum")]
    pub fn model_frame_triangle_num(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<usize, Error> {
        let (_, data) = self.model_frame(model, frame_index)?;
        Ok(data.frame_triangle_num(frame_index))
    }

    /// フレームのメッシュの頂点の、X、Y、Z座標それぞれの最大値を返します。
    /// `MV1GetFrameMaxVertexLocalPosition`と`MV1GetFrameMaxVertexLocalPositionD`に当たります。
    ///
    /// フレームの座標での値です。ボーンやシェイプで動く前の頂点を使い、子のフレームは含みません。頂点がなければ`None`を返します。
    ///
    /// すべての頂点を調べるため、何度も使う値は、変数に入れておいてください。
    #[doc(alias = "MV1GetFrameMaxVertexLocalPosition")]
    #[doc(alias = "MV1GetFrameMaxVertexLocalPositionD")]
    pub fn model_frame_max_vertex_local_position(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<Option<Vector>, Error> {
        let (_, data) = self.model_frame(model, frame_index)?;
        Ok(data.frame_bounds(frame_index).map(|(_, max)| max))
    }

    /// フレームのメッシュの頂点の、X、Y、Z座標それぞれの最小値を返します。
    /// `MV1GetFrameMinVertexLocalPosition`と`MV1GetFrameMinVertexLocalPositionD`に当たります。
    ///
    /// 使う頂点は、[`Dx::model_frame_max_vertex_local_position`]と同じです。
    #[doc(alias = "MV1GetFrameMinVertexLocalPosition")]
    #[doc(alias = "MV1GetFrameMinVertexLocalPositionD")]
    pub fn model_frame_min_vertex_local_position(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<Option<Vector>, Error> {
        let (_, data) = self.model_frame(model, frame_index)?;
        Ok(data.frame_bounds(frame_index).map(|(min, _)| min))
    }

    /// フレームのメッシュの頂点の、最大値と最小値の中間の座標を返します。
    /// `MV1GetFrameAvgVertexLocalPosition`と`MV1GetFrameAvgVertexLocalPositionD`に当たります。
    ///
    /// すべての頂点の平均ではありません。使う頂点は、[`Dx::model_frame_max_vertex_local_position`]と同じです。
    #[doc(alias = "MV1GetFrameAvgVertexLocalPosition")]
    #[doc(alias = "MV1GetFrameAvgVertexLocalPositionD")]
    pub fn model_frame_avg_vertex_local_position(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<Option<Vector>, Error> {
        let (_, data) = self.model_frame(model, frame_index)?;
        let bounds = data.frame_bounds(frame_index);
        Ok(bounds.map(|(min, max)| {
            Vector::new(
                min.x.midpoint(max.x),
                min.y.midpoint(max.y),
                min.z.midpoint(max.z),
            )
        }))
    }
}

/// 3Dモデルのフレームの行列の関数です。
///
/// 頂点は、フレームの行列、親のフレームの行列、モデルの行列の順に変換して、ワールド座標にします。
/// 親の変換を無視する設定のフレームでは、親のフレームの行列を使いません。
///
/// 自分で計算した行列で、フレームを動かせます。ボーンのフレームを動かすと、影響を受ける頂点も動きます。
/// 行列は`f64`で計算します。[`Dx::duplicate_model`]で作ったモデルでも、設定は別々です。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx, angle: f64) -> Result<(), dxrust::Error> {
/// use dxrust::MatrixD;
///
/// let player = dx.load_model("player.mv1")?;
/// if let Some(head) = dx.search_model_frame(&player, "Head")? {
///     // 初めの向きから、頭だけを回す。
///     let base = dx.model_frame_base_local_matrix(&player, head)?;
///     dx.set_model_frame_user_local_matrix(&player, head, MatrixD::rotation_y(angle) * base)?;
/// }
/// dx.draw_model(&player)?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `frame_index`番目のフレームがないときと、設定する行列の要素が、無限大か非数のとき: [`CoreError::InvalidArgument`]。
///   設定は変わりません。
impl Dx {
    /// フレームの原点の、ワールド座標での位置を返します。`MV1GetFramePosition`と`MV1GetFramePositionD`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::model_frame_local_world_matrix`]と同じです。
    #[doc(alias = "MV1GetFramePosition")]
    #[doc(alias = "MV1GetFramePositionD")]
    pub fn model_frame_position(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<VectorD, Error> {
        let [.., [x, y, z, _]] = self.model_frame_local_world_matrix(model, frame_index)?.m;
        Ok(VectorD::new(x, y, z))
    }

    /// 初期状態の、フレームの座標を親の座標に変える行列を返します。
    /// `MV1GetFrameBaseLocalMatrix`と`MV1GetFrameBaseLocalMatrixD`に当たります。
    #[doc(alias = "MV1GetFrameBaseLocalMatrix")]
    #[doc(alias = "MV1GetFrameBaseLocalMatrixD")]
    pub fn model_frame_base_local_matrix(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<MatrixD, Error> {
        let (_, data) = self.model_frame(model, frame_index)?;
        Ok(data.frames()[frame_index].local_matrix())
    }

    /// 現在の、フレームの座標を親の座標に変える行列を返します。
    /// `MV1GetFrameLocalMatrix`と`MV1GetFrameLocalMatrixD`に当たります。
    ///
    /// [`Dx::set_model_frame_user_local_matrix`]で設定した行列があれば、それを返します。なければ、
    /// [`Dx::attach_model_anim`]で取り付けたアニメーションの行列か、初期状態の行列を返します。
    /// [`Dx::set_model_frame_user_local_world_matrix`]の行列は反映しません。
    #[doc(alias = "MV1GetFrameLocalMatrix")]
    #[doc(alias = "MV1GetFrameLocalMatrixD")]
    pub fn model_frame_local_matrix(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<MatrixD, Error> {
        let (resource, data) = self.model_frame(model, frame_index)?;
        let user = resource.frames.borrow()[frame_index].user_local_matrix;
        Ok(user.unwrap_or_else(|| resource.locals(&data)[frame_index]))
    }

    /// フレームの座標をワールド座標に変える行列を返します。
    /// `MV1GetFrameLocalWorldMatrix`と`MV1GetFrameLocalWorldMatrixD`に当たります。
    ///
    /// 親のフレームとモデルの行列を含む、描画に使う行列です。
    ///
    /// # Errors
    ///
    /// 大きすぎる行列を掛け合わせて、結果が`f64`で表せないときは、[`CoreError::NotRepresentable`]を返します。
    #[doc(alias = "MV1GetFrameLocalWorldMatrix")]
    #[doc(alias = "MV1GetFrameLocalWorldMatrixD")]
    pub fn model_frame_local_world_matrix(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<MatrixD, Error> {
        let (resource, data) = self.model_frame(model, frame_index)?;
        let frames = &*resource.frames.borrow();
        let locals = &*resource.locals(&data);
        let matrix = data.frame_local_world_matrix(
            frame_index,
            |index| ModelResource::frame_matrix(frames, locals, index),
            &resource.state.get().transform.local_world_matrix(),
        );
        if matrix
            .m
            .as_flattened()
            .iter()
            .all(|value| value.is_finite())
        {
            Ok(matrix)
        } else {
            let value = "フレームの行列";
            Err(CoreError::NotRepresentable { value }.into())
        }
    }

    /// 初期状態やアニメーションの代わりに使う、フレームの座標を親の座標に変える行列を設定します。
    /// `MV1SetFrameUserLocalMatrix`と`MV1SetFrameUserLocalMatrixD`に当たります。
    ///
    /// [`Dx::set_model_frame_user_local_world_matrix`]も設定しているときは、こちらを使います。行列の4列目は使いません。
    #[doc(alias = "MV1SetFrameUserLocalMatrix")]
    #[doc(alias = "MV1SetFrameUserLocalMatrixD")]
    pub fn set_model_frame_user_local_matrix(
        &self,
        model: &Model,
        frame_index: usize,
        matrix: impl Into<MatrixD>,
    ) -> Result<(), Error> {
        // 利用者の型の変換が、このモデルを使ってもよいように、借りる前に変換する。
        let matrix = matrix.into();
        let mut state = self.model_frame_state_mut(model, frame_index)?;
        state.user_local_matrix = Some(to_affine(matrix)?);
        Ok(())
    }

    /// [`Dx::set_model_frame_user_local_matrix`]の設定を取り消します。`MV1ResetFrameUserLocalMatrix`に当たります。
    #[doc(alias = "MV1ResetFrameUserLocalMatrix")]
    pub fn reset_model_frame_user_local_matrix(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<(), Error> {
        self.model_frame_state_mut(model, frame_index)?
            .user_local_matrix = None;
        Ok(())
    }

    /// フレームの座標をワールド座標に変える行列を設定します。
    /// `MV1SetFrameUserLocalWorldMatrix`と`MV1SetFrameUserLocalWorldMatrixD`に当たります。
    ///
    /// 親のフレームとモデルの行列は掛けません。モデルを動かしても、このフレームは動きません。子のフレームは、
    /// 親の変換を無視する設定のものを除いて、このフレームと一緒に動きます。
    /// [`Dx::set_model_frame_user_local_matrix`]も設定しているときは、そちらを使います。行列の4列目は使いません。
    #[doc(alias = "MV1SetFrameUserLocalWorldMatrix")]
    #[doc(alias = "MV1SetFrameUserLocalWorldMatrixD")]
    pub fn set_model_frame_user_local_world_matrix(
        &self,
        model: &Model,
        frame_index: usize,
        matrix: impl Into<MatrixD>,
    ) -> Result<(), Error> {
        // 利用者の型の変換が、このモデルを使ってもよいように、借りる前に変換する。
        let matrix = matrix.into();
        let mut state = self.model_frame_state_mut(model, frame_index)?;
        state.user_local_world_matrix = Some(to_affine(matrix)?);
        Ok(())
    }

    /// [`Dx::set_model_frame_user_local_world_matrix`]の設定を取り消します。
    /// `MV1ResetFrameUserLocalWorldMatrix`に当たります。
    #[doc(alias = "MV1ResetFrameUserLocalWorldMatrix")]
    pub fn reset_model_frame_user_local_world_matrix(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<(), Error> {
        self.model_frame_state_mut(model, frame_index)?
            .user_local_world_matrix = None;
        Ok(())
    }
}

/// 3Dモデルのフレームごとの、表示と色の関数です。
///
/// 設定は、フレームのメッシュと、子孫のフレームのメッシュに影響します。色の倍率と不透明度は、モデル、親のフレーム、
/// 子のフレーム、メッシュの値をすべて掛けます。色の倍率は、掛けるたびに、-1,000,000から1,000,000の範囲に収めます。
/// モデルか、親や、その親などのフレームか、メッシュのどれかを表示しない設定にすると、描きません。
///
/// [`Dx::set_model_frame_base_visible`]のほかの設定は、[`Dx::duplicate_model`]で作ったモデルでも別々です。
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `frame_index`番目のフレームがないときと、色の成分が非数か、絶対値が1,000,000を超えるとき:
///   [`CoreError::InvalidArgument`]。設定は変わりません。
impl Dx {
    /// フレームを表示するかを設定します。`MV1SetFrameVisible`に当たります。
    ///
    /// 既定値は、モデルを作ったときの[`Dx::model_frame_base_visible`]の値です。
    #[doc(alias = "MV1SetFrameVisible")]
    pub fn set_model_frame_visible(
        &self,
        model: &Model,
        frame_index: usize,
        visible: bool,
    ) -> Result<(), Error> {
        self.model_frame_state_mut(model, frame_index)?
            .material
            .visible = visible;
        Ok(())
    }

    /// [`Dx::set_model_frame_visible`]の設定を返します。`MV1GetFrameVisible`に当たります。
    ///
    /// モデルや親のフレームの設定は反映しません。
    #[doc(alias = "MV1GetFrameVisible")]
    pub fn model_frame_visible(&self, model: &Model, frame_index: usize) -> Result<bool, Error> {
        Ok(self.model_frame_state(model, frame_index)?.material.visible)
    }

    /// これから作るモデルで、フレームを初めに表示するかを設定します。`MV1SetFrameBaseVisible`に当たります。
    ///
    /// データを共有するすべてのモデルの設定が変わり、その後に[`Dx::duplicate_model`]と[`Dx::create_clone_model`]で作ったモデルの、
    /// [`Dx::model_frame_visible`]の初めの値になります。[`Dx::save_model_to_mv1_file`]でも保存します。
    /// もうあるモデルの表示は変わりません。
    #[doc(alias = "MV1SetFrameBaseVisible")]
    pub fn set_model_frame_base_visible(
        &self,
        model: &Model,
        frame_index: usize,
        visible: bool,
    ) -> Result<(), Error> {
        let (resource, _) = self.model_frame(model, frame_index)?;
        let mut data = resource.base.data.borrow_mut();
        data.set_frame_visible(frame_index, visible);
        Ok(())
    }

    /// これから作るモデルで、フレームを初めに表示するかを返します。`MV1GetFrameBaseVisible`に当たります。
    #[doc(alias = "MV1GetFrameBaseVisible")]
    pub fn model_frame_base_visible(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<bool, Error> {
        let (_, data) = self.model_frame(model, frame_index)?;
        Ok(data.frames()[frame_index].visible)
    }

    /// ディフューズカラーに掛ける倍率を設定します。`MV1SetFrameDifColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// 倍率の使い方は、[`Dx::set_model_diffuse_color_scale`]と同じです。
    #[doc(alias = "MV1SetFrameDifColorScale")]
    pub fn set_model_frame_diffuse_color_scale(
        &self,
        model: &Model,
        frame_index: usize,
        scale: ColorF,
    ) -> Result<(), Error> {
        let mut state = self.model_frame_state_mut(model, frame_index)?;
        state.material.diffuse_scale = check_color("scale", scale)?;
        Ok(())
    }

    /// ディフューズカラーに掛ける倍率を返します。`MV1GetFrameDifColorScale`に当たります。
    #[doc(alias = "MV1GetFrameDifColorScale")]
    pub fn model_frame_diffuse_color_scale(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<ColorF, Error> {
        let state = self.model_frame_state(model, frame_index)?;
        Ok(state.material.diffuse_scale)
    }

    /// スペキュラカラーに掛ける倍率を設定します。`MV1SetFrameSpcColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// 倍率の使い方は、[`Dx::set_model_specular_color_scale`]と同じです。
    #[doc(alias = "MV1SetFrameSpcColorScale")]
    pub fn set_model_frame_specular_color_scale(
        &self,
        model: &Model,
        frame_index: usize,
        scale: ColorF,
    ) -> Result<(), Error> {
        let mut state = self.model_frame_state_mut(model, frame_index)?;
        state.material.specular_scale = check_color("scale", scale)?;
        Ok(())
    }

    /// スペキュラカラーに掛ける倍率を返します。`MV1GetFrameSpcColorScale`に当たります。
    #[doc(alias = "MV1GetFrameSpcColorScale")]
    pub fn model_frame_specular_color_scale(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<ColorF, Error> {
        let state = self.model_frame_state(model, frame_index)?;
        Ok(state.material.specular_scale)
    }

    /// エミッシブカラーに掛ける倍率を設定します。`MV1SetFrameEmiColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// 倍率の使い方は、[`Dx::set_model_emissive_color_scale`]と同じです。
    #[doc(alias = "MV1SetFrameEmiColorScale")]
    pub fn set_model_frame_emissive_color_scale(
        &self,
        model: &Model,
        frame_index: usize,
        scale: ColorF,
    ) -> Result<(), Error> {
        let mut state = self.model_frame_state_mut(model, frame_index)?;
        state.material.emissive_scale = check_color("scale", scale)?;
        Ok(())
    }

    /// エミッシブカラーに掛ける倍率を返します。`MV1GetFrameEmiColorScale`に当たります。
    #[doc(alias = "MV1GetFrameEmiColorScale")]
    pub fn model_frame_emissive_color_scale(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<ColorF, Error> {
        let state = self.model_frame_state(model, frame_index)?;
        Ok(state.material.emissive_scale)
    }

    /// アンビエントカラーに掛ける倍率を設定します。`MV1SetFrameAmbColorScale`に当たります。既定値は、すべて1.0です。
    ///
    /// 倍率の使い方は、[`Dx::set_model_ambient_color_scale`]と同じです。
    #[doc(alias = "MV1SetFrameAmbColorScale")]
    pub fn set_model_frame_ambient_color_scale(
        &self,
        model: &Model,
        frame_index: usize,
        scale: ColorF,
    ) -> Result<(), Error> {
        let mut state = self.model_frame_state_mut(model, frame_index)?;
        state.material.ambient_scale = check_color("scale", scale)?;
        Ok(())
    }

    /// アンビエントカラーに掛ける倍率を返します。`MV1GetFrameAmbColorScale`に当たります。
    #[doc(alias = "MV1GetFrameAmbColorScale")]
    pub fn model_frame_ambient_color_scale(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<ColorF, Error> {
        let state = self.model_frame_state(model, frame_index)?;
        Ok(state.material.ambient_scale)
    }

    /// 不透明度に掛ける値を設定します。`MV1SetFrameOpacityRate`に当たります。既定値は1.0です。
    ///
    /// 0.0(透明)から1.0の範囲の外の値は、範囲に収めます。
    ///
    /// # Errors
    ///
    /// `rate`が非数のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetFrameOpacityRate")]
    pub fn set_model_frame_opacity_rate(
        &self,
        model: &Model,
        frame_index: usize,
        rate: f32,
    ) -> Result<(), Error> {
        let mut state = self.model_frame_state_mut(model, frame_index)?;
        state.material.opacity_rate = check_opacity_rate(rate)?;
        Ok(())
    }

    /// 不透明度に掛ける値を返します。`MV1GetFrameOpacityRate`に当たります。
    #[doc(alias = "MV1GetFrameOpacityRate")]
    pub fn model_frame_opacity_rate(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<f32, Error> {
        let state = self.model_frame_state(model, frame_index)?;
        Ok(state.material.opacity_rate)
    }

    /// フレームか、その子孫のフレームに、半透明の部分があるかを返します。`MV1GetFrameSemiTransState`に当たります。
    ///
    /// 調べる内容は、[`Dx::model_semi_trans_state`]と同じです。モデル、親のフレーム、メッシュの色の倍率なども反映します。
    #[doc(alias = "MV1GetFrameSemiTransState")]
    pub fn model_frame_semi_trans_state(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<bool, Error> {
        let (resource, data) = self.model_frame(model, frame_index)?;
        let end = frame_index + 1 + data.frames()[frame_index].total_child_num;
        let frames = &data.frames()[frame_index..end];
        let meshes = frames.iter().flat_map(|frame| frame.meshes.clone());
        Ok(resource.has_semi_trans(&data, meshes))
    }
}

/// 3Dモデルのフレームごとの、画像の座標を変換する関数です。
///
/// フレームのメッシュに貼る画像を、動かしたり、回したりできます。子のフレームには影響しません。
/// 画像ごとに決まっている倍率を掛けた後の座標を変換します。[`Dx::set_texture_address_transform`]の設定は使いません。
///
/// [`Dx::duplicate_model`]で作ったモデルでも、設定は別々です。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::Float2;
///
/// let river = dx.load_model("river.mv1")?;
/// let (zero, one) = (Float2 { u: 0.0, v: 0.0 }, Float2 { u: 1.0, v: 1.0 });
/// let mut offset = 0.0;
/// while dx.process_message()? {
///     // 川の画像を流す。
///     offset = (offset + 0.01) % 1.0;
///     let translation = Float2 { u: 0.0, v: offset };
///     dx.set_model_frame_texture_address_transform(&river, 0, translation, one, zero, 0.0)?;
///     dx.clear_draw_screen()?;
///     dx.draw_model(&river)?;
///     dx.screen_flip()?;
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `frame_index`番目のフレームがないときと、有限でない値があるとき: [`CoreError::InvalidArgument`]。設定は変わりません。
/// - 変換の係数が`f32`で表せないとき: [`CoreError::NotRepresentable`]。設定は変わりません。
impl Dx {
    /// 画像の座標を変換する方法を設定します。`MV1SetFrameTextureAddressTransform`に当たります。
    ///
    /// `rotation_center`を中心に`rotation`ラジアン回転し、`translation`を足してから、`scale`を掛けます。
    /// 引数の意味は、[`Dx::set_texture_address_transform`]と同じです。
    #[doc(alias = "MV1SetFrameTextureAddressTransform")]
    pub fn set_model_frame_texture_address_transform(
        &self,
        model: &Model,
        frame_index: usize,
        translation: Float2,
        scale: Float2,
        rotation_center: Float2,
        rotation: f32,
    ) -> Result<(), Error> {
        let mut state = self.model_frame_state_mut(model, frame_index)?;
        state.texture_transform = texture_transform(translation, scale, rotation_center, rotation)?;
        Ok(())
    }

    /// 画像の座標に掛ける行列を設定します。`MV1SetFrameTextureAddressTransformMatrix`に当たります。
    ///
    /// 行列の使い方は、[`Dx::set_texture_address_transform_matrix`]と同じです。
    #[doc(alias = "MV1SetFrameTextureAddressTransformMatrix")]
    pub fn set_model_frame_texture_address_transform_matrix(
        &self,
        model: &Model,
        frame_index: usize,
        matrix: impl Into<MatrixD>,
    ) -> Result<(), Error> {
        // 利用者の型の変換が、このモデルを使ってもよいように、借りる前に変換する。
        let matrix = matrix.into();
        let mut state = self.model_frame_state_mut(model, frame_index)?;
        state.texture_transform = matrix_texture_transform(&matrix)?;
        Ok(())
    }

    /// 画像の座標を変換しない設定に戻します。`MV1ResetFrameTextureAddressTransform`に当たります。
    #[doc(alias = "MV1ResetFrameTextureAddressTransform")]
    pub fn reset_model_frame_texture_address_transform(
        &self,
        model: &Model,
        frame_index: usize,
    ) -> Result<(), Error> {
        self.model_frame_state_mut(model, frame_index)?
            .texture_transform = IDENTITY_TEXTURE_TRANSFORM;
        Ok(())
    }
}
