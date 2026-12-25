//! モデルの参照用メッシュ。

use std::{
    collections::HashMap,
    rc::{Rc, Weak},
};

use dxrust_core::{
    Error as CoreError,
    math::{MatrixD, VectorD},
};
use dxrust_model::{Collision, ModelData, ModelPart, ReferenceMesh, ReferencePose};

use super::{Model, ModelResource, draw::check_index, shape::DeformedMeshes};
use crate::{Dx, Error};

/// 参照用メッシュに入れる値の設定です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModelReferenceMeshOptions {
    /// 頂点を、モデルの位置、フレーム、アニメーション、シェイプに従って、ワールド座標に動かすか。
    ///
    /// `false`なら、動かす前の、頂点が属するフレームの座標のままにします。
    pub transform: bool,
    /// 座標のほかの値を省くか。
    ///
    /// `true`なら、同じフレームの同じ位置の頂点を、三角形の間で共有します。シェイプで変形するメッシュの頂点と、ボーンでの動かし方が
    /// 違う三角形のリストの間では、共有しません。
    pub position_only: bool,
}

impl Default for ModelReferenceMeshOptions {
    /// ワールド座標に動かし、すべての値を入れます。
    fn default() -> Self {
        Self {
            transform: true,
            position_only: false,
        }
    }
}

/// モデルごとの、作った参照用メッシュと、当たり判定の情報。
#[derive(Default)]
pub(super) struct ModelReferences {
    meshes: HashMap<(ModelPart, ModelReferenceMeshOptions), (MeshSource, Rc<ReferenceMesh>)>,
    pub(super) collisions: HashMap<ModelPart, (MeshSource, Collision)>,
}

impl ModelReferences {
    /// 当たり判定の、三角形をまとめた直方体の辺の、両端の座標を順に返す。
    pub(super) fn collision_box_lines(&self) -> impl Iterator<Item = VectorD> {
        (self.collisions.values())
            .flat_map(|(_, collision)| collision.boxes())
            .flat_map(|[min, max]| {
                // 番号のビット0、1、2が、X、Y、Z座標を最大値にするかを表す。
                let corner = move |index: usize| {
                    let pick = |bit: usize, min, max| if index & bit == 0 { min } else { max };
                    VectorD::new(
                        pick(1, min.x, max.x),
                        pick(2, min.y, max.y),
                        pick(4, min.z, max.z),
                    )
                };
                (0..8).flat_map(move |index| {
                    ([1, 2, 4].into_iter())
                        .filter(move |bit| index & bit == 0)
                        .flat_map(move |bit| [corner(index), corner(index | bit)])
                })
            })
    }
}

/// 参照用メッシュを作るのに使ったもの。同じなら、作り直さなくてよい。
pub(super) struct MeshSource {
    /// 元の頂点の、`ModelBuffers::generation`の値。
    generation: u64,
    /// 動かしたときの、すべてのフレームの行列と、シェイプで変形した頂点。動かさないときは`None`。
    ///
    /// 変形した頂点はGPUのバッファも持つので、描かなくなった後まで残さないように、弱い参照にする。
    pose: Option<(Vec<MatrixD>, Weak<DeformedMeshes>)>,
}

/// 行列の成分のビット。
fn bits(frames: &[MatrixD]) -> impl Iterator<Item = u64> {
    let values = frames.iter().flat_map(|frame| frame.m.as_flattened());
    values.map(|value| value.to_bits())
}

impl MeshSource {
    fn is_same(&self, other: &Self) -> bool {
        self.generation == other.generation
            && match (&self.pose, &other.pose) {
                (Some((frames, shapes)), Some((other_frames, other_shapes))) => {
                    // 非数でも、毎回作り直さないように、ビットで比べる。
                    bits(frames).eq(bits(other_frames)) && shapes.ptr_eq(other_shapes)
                }
                (None, None) => true,
                _ => false,
            }
    }
}

impl ModelResource {
    /// 現在の状態から参照用メッシュを作る。`last`を作ったときから何も変わっていなければ`None`を返す。
    pub(super) fn make_reference_mesh(
        &self,
        part: ModelPart,
        options: ModelReferenceMeshOptions,
        last: Option<&MeshSource>,
    ) -> Result<Option<(MeshSource, ReferenceMesh)>, Error> {
        let data = &*self.base.data.borrow();
        let pose =
            (options.transform).then(|| (self.frame_matrices(data), self.deformed_meshes(data)));
        let source = MeshSource {
            generation: self.base.buffers.generation(),
            pose: (pose.as_ref()).map(|(frames, shapes)| (frames.clone(), Rc::downgrade(shapes))),
        };
        if last.is_some_and(|last| last.is_same(&source)) {
            return Ok(None);
        }
        let pose = pose.as_ref().map(|(frames, shapes)| ReferencePose {
            frames,
            shape_offsets: &shapes.offsets,
        });
        let mesh = data.reference_mesh(part, options.position_only, pose)?;
        Ok(Some((source, mesh)))
    }
}

/// `part`の番号の表すものがあるかを確かめる。
fn check_part(data: &ModelData, part: ModelPart) -> Result<(), CoreError> {
    match part {
        ModelPart::All => Ok(()),
        ModelPart::Frame(frame) => check_index("part", frame, data.frames().len()),
        ModelPart::Mesh(mesh) => check_index("part", mesh, data.meshes().len()),
    }
}

impl Dx {
    /// `part`があることを確かめて、モデルの資源を返す。
    pub(super) fn model_part<'a>(
        &'a self,
        model: &'a Model,
        part: ModelPart,
    ) -> Result<&'a ModelResource, Error> {
        let resource = model.0.get(self.enter())?;
        check_part(&resource.base.data.borrow(), part)?;
        Ok(resource)
    }
}

/// 3Dモデルの参照用メッシュの関数です。
///
/// 参照用メッシュは、モデルの三角形と頂点を、CPUで読めるようにしたものです。頂点を実際に描く位置へ動かした後の値も得られます。
///
/// 参照用メッシュは、モデルの範囲と設定の組み合わせごとに1つ作り、モデルが持ちます。モデルを動かしても、
/// [`Dx::refresh_model_reference_mesh`]を呼ぶまで変わりません。表示しない設定のメッシュも含みます。
/// [`Dx::duplicate_model`]で複製したモデルには、引き継ぎません。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{ModelPart, ModelReferenceMeshOptions};
///
/// let player = dx.load_model("player.mv1")?;
/// let options = ModelReferenceMeshOptions::default();
/// let mesh = dx.model_reference_mesh(&player, ModelPart::All, options)?;
/// for polygon in mesh.polygons() {
///     let [a, b, c] = mesh.polygon_positions(polygon);
///     println!("材質 {}: {a:?} {b:?} {c:?}", polygon.material);
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `part`の番号の表すものがないとき: [`CoreError::InvalidArgument`]
/// - メモリが足りないとき: [`ModelError::OutOfMemory`](crate::ModelError::OutOfMemory)
impl Dx {
    /// 参照用メッシュを、モデルの現在の状態に合わせます。`MV1SetupReferenceMesh`と`MV1RefreshReferenceMesh`に当たります。
    ///
    /// まだなければ作ります。前に作ったときからモデルが変わっていなければ、何もしません。
    #[doc(alias = "MV1SetupReferenceMesh")]
    #[doc(alias = "MV1RefreshReferenceMesh")]
    pub fn refresh_model_reference_mesh(
        &self,
        model: &Model,
        part: ModelPart,
        options: ModelReferenceMeshOptions,
    ) -> Result<(), Error> {
        let resource = self.model_part(model, part)?;
        let meshes = &mut resource.references.borrow_mut().meshes;
        let last = meshes.get(&(part, options)).map(|(source, _)| source);
        if let Some((source, mesh)) = resource.make_reference_mesh(part, options, last)? {
            meshes.insert((part, options), (source, Rc::new(mesh)));
        }
        Ok(())
    }

    /// 参照用メッシュを破棄します。`MV1TerminateReferenceMesh`に当たります。
    ///
    /// なければ何もしません。モデルを破棄するときも破棄するので、メモリを早く空けたいときだけ使います。
    #[doc(alias = "MV1TerminateReferenceMesh")]
    pub fn terminate_model_reference_mesh(
        &self,
        model: &Model,
        part: ModelPart,
        options: ModelReferenceMeshOptions,
    ) -> Result<(), Error> {
        let resource = self.model_part(model, part)?;
        (resource.references.borrow_mut().meshes).remove(&(part, options));
        Ok(())
    }

    /// 参照用メッシュを返します。`MV1GetReferenceMesh`に当たります。
    ///
    /// まだなければ、モデルの現在の状態で作ります。あれば、モデルが変わっていても、前に作ったものを返します。
    ///
    /// 返した値は、後でモデルや参照用メッシュを変えても、破棄しても、変わりません。
    #[doc(alias = "MV1GetReferenceMesh")]
    pub fn model_reference_mesh(
        &self,
        model: &Model,
        part: ModelPart,
        options: ModelReferenceMeshOptions,
    ) -> Result<Rc<ReferenceMesh>, Error> {
        let resource = self.model_part(model, part)?;
        let references = resource.references.borrow();
        if let Some((_, mesh)) = references.meshes.get(&(part, options)) {
            return Ok(Rc::clone(mesh));
        }
        drop(references);
        self.refresh_model_reference_mesh(model, part, options)?;
        self.model_reference_mesh(model, part, options)
    }
}
