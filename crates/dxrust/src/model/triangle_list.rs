//! モデルの三角形のリストの情報。

use std::cell::Ref;

use dxrust_core::{
    Error as CoreError,
    math::{MatrixD, Vector},
};
use dxrust_model::{Frame, Mesh, ModelData, TriangleList, VertexType};

use super::{Model, ModelResource, draw::check_index};
use crate::{Dx, Error};

/// 三角形のリストの頂点を動かす方法です。DxLibの`DX_MV1_VERTEX_TYPE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelVertexType {
    /// フレームの行列で、全体を動かす。
    #[doc(alias = "DX_MV1_VERTEX_TYPE_1FRAME")]
    #[doc(alias = "DX_MV1_VERTEX_TYPE_NMAP_1FRAME")]
    OneFrame,
    /// 頂点ごとに、4つまでの行列を混ぜて動かす。
    #[doc(alias = "DX_MV1_VERTEX_TYPE_4FRAME")]
    #[doc(alias = "DX_MV1_VERTEX_TYPE_NMAP_4FRAME")]
    FourFrame,
    /// 頂点ごとに、8つまでの行列を混ぜて動かす。
    #[doc(alias = "DX_MV1_VERTEX_TYPE_8FRAME")]
    #[doc(alias = "DX_MV1_VERTEX_TYPE_NMAP_8FRAME")]
    EightFrame,
    /// 頂点ごとに、上限のない数の行列を混ぜて動かす。
    #[doc(alias = "DX_MV1_VERTEX_TYPE_FREE_FRAME")]
    #[doc(alias = "DX_MV1_VERTEX_TYPE_NMAP_FREE_FRAME")]
    FreeFrame,
}

/// 三角形のリストの頂点の、動かす前の座標と、行列の重みです。
#[derive(Debug, Clone, PartialEq)]
pub struct ModelTriangleListVertex {
    /// 動かす前の座標。シェイプの変形も含みません。
    pub position: Vector,
    /// 動かすのに使う行列の、[`Dx::model_triangle_list_local_world_matrix`]に渡す番号と、重み。
    ///
    /// 重みは正の値で、合計は1です。行列に重みを掛けて足したもので座標を変換すると、ワールド座標になります。
    pub matrix_weights: Vec<(usize, f64)>,
}

/// 三角形のリストと、それが属するもの。
struct ListInfo<'a> {
    list: &'a TriangleList,
    mesh: &'a Mesh,
    frame: &'a Frame,
}

impl<'a> ListInfo<'a> {
    fn new(data: &'a ModelData, index: usize) -> Self {
        let list = &data.triangle_lists()[index];
        let mesh = &data.meshes()[list.mesh];
        let frame = &data.frames()[mesh.frame];
        Self { list, mesh, frame }
    }

    fn vertex_type(&self) -> ModelVertexType {
        if self.list.skinning(self.frame).is_none() {
            return ModelVertexType::OneFrame;
        }
        match &self.list.vertex_type {
            VertexType::Normal => ModelVertexType::OneFrame,
            VertexType::Skin4Bone { .. } => ModelVertexType::FourFrame,
            VertexType::Skin8Bone { .. } => ModelVertexType::EightFrame,
            VertexType::SkinFreeBone { .. } => ModelVertexType::FreeFrame,
        }
    }

    /// 使うボーンの、`Frame::use_skin_bones`での番号の一覧。フレームのすべてのボーンを、同じ番号で使うなら`None`。
    fn bones(&self) -> Option<&'a [usize]> {
        match &self.list.vertex_type {
            VertexType::Skin4Bone { bones } | VertexType::Skin8Bone { bones } => Some(bones),
            VertexType::Normal | VertexType::SkinFreeBone { .. } => None,
        }
    }

    fn matrix_num(&self) -> usize {
        match (self.vertex_type(), self.bones()) {
            (ModelVertexType::OneFrame, _) => 1,
            (_, Some(bones)) => bones.len(),
            (_, None) => self.frame.use_skin_bones.len(),
        }
    }

    /// 三角形の`index`番目の頂点の、座標と重み。
    fn vertex(&self, index: u16) -> ModelTriangleListVertex {
        let vertex = self.list.mesh_vertices[usize::from(index)] as usize;
        let position = &self.frame.positions[self.mesh.vertices[vertex].position as usize];
        let matrix_weights = match self.list.skinning(self.frame) {
            None => vec![(0, 1.0)],
            Some((max_num, default)) => (self.frame.blend_weights(position, max_num, default))
                .map(|(bone, weight)| {
                    let index = match self.bones() {
                        // 読み込むときに、すべての影響のボーンが含まれることを確かめてある。
                        Some(bones) => bones.iter().position(|&other| other == bone),
                        None => Some(bone),
                    };
                    (index.unwrap_or_default(), weight)
                })
                .collect(),
        };
        ModelTriangleListVertex {
            position: position.position,
            matrix_weights,
        }
    }
}

const LIST_INDEX: &str = "triangle_list_index";

impl Dx {
    /// `triangle_list_index`番目の三角形のリストがあることを確かめて、モデルの資源とデータを返す。
    fn model_triangle_list<'a>(
        &'a self,
        model: &'a Model,
        triangle_list_index: usize,
    ) -> Result<(&'a ModelResource, Ref<'a, ModelData>), Error> {
        let resource = model.0.get(self.enter())?;
        let data = resource.base.data.borrow();
        check_index(LIST_INDEX, triangle_list_index, data.triangle_lists().len())?;
        Ok((resource, data))
    }
}

/// 3Dモデルの三角形のリストの関数です。
///
/// 三角形のリストは、メッシュを、一度に描ける大きさに分けたものです。[`Dx::draw_model_triangle_list`]で描けます。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// let player = dx.load_model("player.mv1")?;
/// for list in 0..dx.model_triangle_list_num(&player)? {
///     let polygon_num = dx.model_triangle_list_polygon_num(&player, list)?;
///     let material = dx.model_triangle_list_use_material(&player, list)?;
///     println!("{list}: 三角形 {polygon_num}、材質 {material}");
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - 番号の表すものがないとき: [`CoreError::InvalidArgument`]
impl Dx {
    /// 三角形のリストの数を返します。`MV1GetTriangleListNum`に当たります。
    #[doc(alias = "MV1GetTriangleListNum")]
    pub fn model_triangle_list_num(&self, model: &Model) -> Result<usize, Error> {
        let base = &model.0.get(self.enter())?.base;
        Ok(base.data.borrow().triangle_lists().len())
    }

    /// 頂点を動かす方法を返します。`MV1GetTriangleListVertexType`に当たります。
    ///
    /// 法線マップを使うかは、[`Dx::model_triangle_list_use_material`]の材質の、
    /// [`Dx::model_material_normal_map_texture`]で分かります。
    #[doc(alias = "MV1GetTriangleListVertexType")]
    pub fn model_triangle_list_vertex_type(
        &self,
        model: &Model,
        triangle_list_index: usize,
    ) -> Result<ModelVertexType, Error> {
        let (_, data) = self.model_triangle_list(model, triangle_list_index)?;
        Ok(ListInfo::new(&data, triangle_list_index).vertex_type())
    }

    /// 三角形の数を返します。`MV1GetTriangleListPolygonNum`に当たります。
    #[doc(alias = "MV1GetTriangleListPolygonNum")]
    pub fn model_triangle_list_polygon_num(
        &self,
        model: &Model,
        triangle_list_index: usize,
    ) -> Result<usize, Error> {
        let (_, data) = self.model_triangle_list(model, triangle_list_index)?;
        Ok(data.triangle_lists()[triangle_list_index].indices.len() / 3)
    }

    /// 頂点の数を返します。`MV1GetTriangleListVertexNum`に当たります。
    #[doc(alias = "MV1GetTriangleListVertexNum")]
    pub fn model_triangle_list_vertex_num(
        &self,
        model: &Model,
        triangle_list_index: usize,
    ) -> Result<usize, Error> {
        let (_, data) = self.model_triangle_list(model, triangle_list_index)?;
        Ok(data.triangle_lists()[triangle_list_index]
            .mesh_vertices
            .len())
    }

    /// 頂点を動かすのに使う行列の数を返します。`MV1GetTriangleListLocalWorldMatrixNum`に当たります。
    ///
    /// フレームの行列だけで動かすリストでは1です。
    #[doc(alias = "MV1GetTriangleListLocalWorldMatrixNum")]
    pub fn model_triangle_list_local_world_matrix_num(
        &self,
        model: &Model,
        triangle_list_index: usize,
    ) -> Result<usize, Error> {
        let (_, data) = self.model_triangle_list(model, triangle_list_index)?;
        Ok(ListInfo::new(&data, triangle_list_index).matrix_num())
    }

    /// 頂点を動かすのに使う行列のうち、`matrix_index`番目のものを返します。
    /// `MV1GetTriangleListLocalWorldMatrix`に当たります。
    ///
    /// 動かす前の頂点の座標を、ワールド座標に変える行列です。モデルとフレームの、現在の状態に従います。
    ///
    /// # Errors
    ///
    /// 大きすぎる行列を掛け合わせて、結果が`f64`で表せないときは、[`CoreError::NotRepresentable`]を返します。
    #[doc(alias = "MV1GetTriangleListLocalWorldMatrix")]
    pub fn model_triangle_list_local_world_matrix(
        &self,
        model: &Model,
        triangle_list_index: usize,
        matrix_index: usize,
    ) -> Result<MatrixD, Error> {
        let (resource, data) = self.model_triangle_list(model, triangle_list_index)?;
        let info = ListInfo::new(&data, triangle_list_index);
        check_index("matrix_index", matrix_index, info.matrix_num())?;
        let frames = resource.frame_matrices(&data);
        let matrix = if info.vertex_type() == ModelVertexType::OneFrame {
            frames[info.mesh.frame]
        } else {
            let bone = info
                .bones()
                .map_or(matrix_index, |bones| bones[matrix_index]);
            data.skin_bones()[info.frame.use_skin_bones[bone]].matrix(&frames)
        };
        if !matrix
            .m
            .as_flattened()
            .iter()
            .all(|value| value.is_finite())
        {
            let value = "三角形のリストの行列";
            return Err(CoreError::NotRepresentable { value }.into());
        }
        Ok(matrix)
    }

    /// `polygon_index`番目の三角形の、3つの頂点の座標と、行列の重みを返します。
    /// `MV1GetTriangleListPolygonVertexPosition`に当たります。
    #[doc(alias = "MV1GetTriangleListPolygonVertexPosition")]
    pub fn model_triangle_list_polygon_vertex_position(
        &self,
        model: &Model,
        triangle_list_index: usize,
        polygon_index: usize,
    ) -> Result<[ModelTriangleListVertex; 3], Error> {
        let (_, data) = self.model_triangle_list(model, triangle_list_index)?;
        let info = ListInfo::new(&data, triangle_list_index);
        let polygons = info.list.indices.as_chunks::<3>().0;
        check_index("polygon_index", polygon_index, polygons.len())?;
        Ok(polygons[polygon_index].map(|index| info.vertex(index)))
    }

    /// 材質の番号を返します。`MV1GetTriangleListUseMaterial`に当たります。
    #[doc(alias = "MV1GetTriangleListUseMaterial")]
    pub fn model_triangle_list_use_material(
        &self,
        model: &Model,
        triangle_list_index: usize,
    ) -> Result<usize, Error> {
        let (_, data) = self.model_triangle_list(model, triangle_list_index)?;
        Ok(ListInfo::new(&data, triangle_list_index).mesh.material)
    }
}
