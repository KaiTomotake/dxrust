use std::collections::{HashMap, HashSet};

use dxrust_core::{
    ColorF,
    ColorU8,
    math::{Matrix, Quaternion, RotationOrder, Vector, VectorD},
};

use super::{
    AnimSet,
    BoneWeight,
    Frame,
    Material,
    Mesh,
    MeshCulling,
    MeshFace,
    MeshVertex,
    ModelData,
    ModelLight,
    Normal,
    Physics,
    Position,
    Shape,
    ShapeMesh,
    ShapeVertex,
    SkinBone,
    Texture,
    TriangleList,
    VertexType,
    build_tree,
    make_tangents,
    optimize::{Numbers, float_key, make_list_indices, vector_key, vertex_key},
    smooth_normals,
};
use crate::{
    LoadModelOptions,
    ModelError,
    options::{USE_BONE_MAX_NUM, USE_BONE_MIN_NUM},
};

type Result<T> = std::result::Result<T, ModelError>;

/// 1つのトライアングルリストの、頂点の番号の最大数。
const TRIANGLE_MAX_INDEX: usize = 65500;

/// 1つのモデルの、すべてのシェイプで動かす頂点の個数の上限。
const SHAPE_VERTEX_MAX_NUM: usize = 1 << 23;

/// MV1以外の形式と頂点データから、[`ModelData`]を作るための入力です。DxLibの`MV1_MODEL_R`に当たります。
///
/// 形式ごとの処理でこの構造を組み立て、[`SourceModel::build`]で変換します。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SourceModel {
    /// モデルの名前。
    pub name: String,
    /// 右手座標系のモデルか。`true`なら、面の表裏を入れ替えます。
    pub right_hand: bool,
    /// 材質の番号が小さいメッシュから描くか。
    pub material_number_order_draw: bool,
    /// 裏の面も描く材質の番号。ほかの材質では、[`SourceMesh::back_culling`]に従います。
    pub double_sided_materials: HashSet<usize>,
    /// フレーム。親の直後に子孫が続く順に並べます。
    pub frames: Vec<SourceFrame>,
    /// 材質。
    pub materials: Vec<Material>,
    /// テクスチャ。
    pub textures: Vec<Texture>,
    /// ライト。
    pub lights: Vec<ModelLight>,
    /// アニメーション。
    pub anim_sets: Vec<AnimSet>,
    /// 物理演算の情報。
    pub physics: Option<Physics>,
}

/// [`SourceModel`]のフレームです。
#[derive(Debug, Clone, PartialEq)]
pub struct SourceFrame {
    /// 名前。
    pub name: String,
    /// 親のフレームの番号。
    pub parent: Option<usize>,
    /// 平行移動。
    pub translate: Vector,
    /// 拡大率。
    pub scale: Vector,
    /// 各軸の回転。単位はラジアンです。
    pub rotate: Vector,
    /// 回転する順序。
    pub rotate_order: RotationOrder,
    /// クォータニオンの回転。
    pub quaternion: Quaternion,
    /// 初期状態で表示するか。
    pub visible: bool,
    /// 親の変換を無視するか。
    pub ignore_parent_transform: bool,
    /// [`Self::rotate`]の前の回転。
    pub pre_rotate: Option<Vector>,
    /// [`Self::rotate`]の後の回転。
    pub post_rotate: Option<Vector>,
    /// 法線を自動で作るか。
    pub auto_create_normal: bool,
    /// 法線を自動で作るとき、面の間を滑らかにする角度の上限。
    pub smoothing_angle: f32,
    /// メッシュ。
    pub meshes: Vec<SourceMesh>,
}

impl Default for SourceFrame {
    fn default() -> Self {
        let frame = Frame::default();
        Self {
            name: frame.name,
            parent: frame.parent,
            translate: frame.translate,
            scale: frame.scale,
            rotate: frame.rotate,
            rotate_order: frame.rotate_order,
            quaternion: Quaternion::new(0.0, 0.0, 0.0, 1.0),
            visible: frame.visible,
            ignore_parent_transform: frame.ignore_parent_transform,
            pre_rotate: frame.pre_rotate,
            post_rotate: frame.post_rotate,
            auto_create_normal: frame.auto_create_normal,
            smoothing_angle: frame.smoothing_angle,
            meshes: Vec::new(),
        }
    }
}

/// [`SourceFrame`]のメッシュです。複数の材質の面を含められます。
#[derive(Debug, Clone, PartialEq)]
pub struct SourceMesh {
    /// 頂点の位置。
    pub positions: Vec<SourcePosition>,
    /// 法線。空なら、面の向きから計算します。
    pub normals: Vec<Vector>,
    /// 頂点のディフューズカラー。空なら、材質の色を使います。
    pub vertex_colors: Vec<ColorF>,
    /// テクスチャ座標の組。
    pub uv_sets: Vec<Vec<[f32; 2]>>,
    /// 面。
    pub faces: Vec<SourceFace>,
    /// メッシュを作る順に並べた、材質の番号。面のない材質にも、空のメッシュを作ります。
    ///
    /// ここにない材質の面があれば、その材質が最初に現れた順に、後ろへメッシュを加えます。
    pub materials: Vec<usize>,
    /// スキニングに使うボーン。
    pub bones: Vec<SkinBone>,
    /// シェイプ。
    pub shapes: Vec<SourceShape>,
    /// 裏の面を描かないか。
    pub back_culling: bool,
}

impl Default for SourceMesh {
    fn default() -> Self {
        Self {
            positions: Vec::new(),
            normals: Vec::new(),
            vertex_colors: Vec::new(),
            uv_sets: Vec::new(),
            faces: Vec::new(),
            materials: Vec::new(),
            bones: Vec::new(),
            shapes: Vec::new(),
            back_culling: true,
        }
    }
}

/// [`SourceMesh`]の頂点の位置です。
#[derive(Debug, Clone, PartialEq)]
pub struct SourcePosition {
    /// 位置。
    pub position: Vector,
    /// 輪郭線の太さの倍率。
    pub toon_outline_scale: f32,
    /// ボーンの重み。[`BoneWeight::bone`]は、[`SourceMesh::bones`]の番号です。
    pub weights: Vec<BoneWeight>,
}

impl From<Vector> for SourcePosition {
    /// ボーンを使わない頂点にします。
    fn from(position: Vector) -> Self {
        Self {
            position,
            toon_outline_scale: 1.0,
            weights: Vec::new(),
        }
    }
}

/// [`SourceMesh`]の面です。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFace {
    /// 材質の番号。
    pub material: usize,
    /// 面の角。4つ以上なら、1つの角を共有する三角形に分けます。
    ///
    /// 共有するのは最初の角です。へこんだ四角形では、面の外にはみ出さないように、必要なら2番目の角を選びます。
    pub corners: Vec<SourceCorner>,
}

/// [`SourceFace`]の角です。値は、[`SourceMesh`]の各配列の番号です。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourceCorner {
    /// 位置の番号。
    pub position: usize,
    /// 法線の番号。法線がないときは使いません。
    pub normal: usize,
    /// 頂点カラーの番号。頂点カラーがないときは使いません。
    pub vertex_color: usize,
    /// テクスチャ座標の組ごとの番号。
    pub uvs: Vec<usize>,
}

/// [`SourceMesh`]のシェイプです。
#[derive(Debug, Clone, PartialEq)]
pub struct SourceShape {
    /// 名前。
    pub name: String,
    /// 動かす頂点。
    pub vertices: Vec<SourceShapeVertex>,
}

/// [`SourceShape`]で動く頂点です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceShapeVertex {
    /// [`SourceMesh::positions`]の番号。
    pub position_index: usize,
    /// 位置に足す値。
    pub position: Vector,
    /// 法線に足す値。
    pub normal: Vector,
}

const fn invalid(reason: &'static str) -> ModelError {
    ModelError::InvalidSource { reason }
}

const fn too_large(reason: &'static str) -> ModelError {
    ModelError::TooLarge { reason }
}

impl SourceModel {
    /// 描画に使う構造に変換します。
    ///
    /// 面を三角形に分け、必要なら法線と接線を計算し、材質とボーンの数で分けたトライアングルリストを作ります。
    ///
    /// # Errors
    ///
    /// - 番号の表す要素がないときや、フレームの順序が違うとき: [`ModelError::InvalidSource`]
    /// - 頂点か面か、シェイプで動かす頂点が多すぎるとき: [`ModelError::TooLarge`]
    pub fn build(self, options: &LoadModelOptions) -> Result<ModelData> {
        let material_num = self.materials.len();
        if (self.double_sided_materials.iter()).any(|&material| material >= material_num) {
            return Err(invalid("裏の面も描く材質がありません"));
        }
        let mut model = ModelData {
            name: self.name,
            right_hand: self.right_hand,
            material_number_order_draw: self.material_number_order_draw,
            materials: self.materials,
            textures: self.textures,
            lights: self.lights,
            anim_sets: self.anim_sets,
            physics: self.physics,
            ..Default::default()
        };
        let mut bone_numbers = Numbers::new();
        let mut shape_vertex_num = 0;
        for (index, source) in self.frames.into_iter().enumerate() {
            let mut builder = FrameBuilder {
                index,
                frame: Frame {
                    name: source.name,
                    parent: source.parent,
                    translate: source.translate,
                    scale: if options.ignore_scaling {
                        Vector::new(1.0, 1.0, 1.0)
                    } else {
                        source.scale
                    },
                    rotate: source.rotate,
                    rotate_order: source.rotate_order,
                    quaternion: source.quaternion,
                    visible: source.visible,
                    ignore_parent_transform: source.ignore_parent_transform,
                    pre_rotate: source.pre_rotate,
                    post_rotate: source.post_rotate,
                    smoothing_angle: source.smoothing_angle,
                    auto_create_normal: source.auto_create_normal,
                    meshes: model.meshes.len()..model.meshes.len(),
                    shapes: model.shapes.len()..model.shapes.len(),
                    ..Default::default()
                },
                has_uvs: source.meshes.iter().any(|mesh| !mesh.uv_sets.is_empty()),
                model: &mut model,
                bone_numbers: &mut bone_numbers,
                used_bone_numbers: Numbers::new(),
                options,
                right_hand: self.right_hand,
                double_sided_materials: &self.double_sided_materials,
                shape_vertex_num: &mut shape_vertex_num,
            };
            for mesh in source.meshes {
                builder.add_mesh(mesh)?;
            }
            let frame = builder.finish();
            model.frames.push(frame);
        }
        build_tree(&mut model.frames).ok_or(invalid(
            "フレームを、親の直後に子孫が続く順に並べてください",
        ))?;
        for (index, light) in model.lights.iter().enumerate() {
            model
                .frames
                .get_mut(light.frame)
                .ok_or(invalid("ライトのフレームがありません"))?
                .light = Some(index);
        }
        if options.ignore_scaling {
            model.clear_scale_keys();
        }
        check_references(&model)?;
        Ok(model)
    }
}

impl ModelData {
    /// 拡大率のアニメーションのキーを取り除く。
    pub(crate) fn clear_scale_keys(&mut self) {
        for key_set in self
            .anim_sets
            .iter_mut()
            .flat_map(|set| &mut set.anims)
            .flat_map(|anim| &mut anim.key_sets)
            .filter(|key_set| key_set.target.is_scale())
        {
            key_set.keys.clear();
            if let super::AnimTimes::Keys(times) = &mut key_set.times {
                times.clear();
            }
        }
    }
}

/// 材質が、多すぎない層を持ち、存在するテクスチャだけを使うかを確かめる。
pub(super) fn check_material(material: &Material, texture_num: usize) -> Result<()> {
    let layers = [
        &material.diffuse_layers,
        &material.specular_layers,
        &material.normal_layers,
        &material.emissive_layers,
        &material.shininess_layers,
        &material.reflection_factor_layers,
    ];
    if layers
        .iter()
        .any(|layers| layers.len() > super::MATERIAL_LAYER_MAX_NUM)
    {
        return Err(invalid("材質の層が多すぎます"));
    }
    let grad_texture = |texture| match texture {
        super::GradTexture::Texture(index) => Some(index),
        _ => None,
    };
    let toon = &material.toon;
    if layers
        .into_iter()
        .flatten()
        .filter_map(|layer| layer.texture)
        .chain(grad_texture(toon.diffuse_grad_texture))
        .chain(grad_texture(toon.specular_grad_texture))
        .chain(toon.sphere_map_texture)
        .any(|texture| texture >= texture_num)
    {
        return Err(invalid("材質のテクスチャがありません"));
    }
    Ok(())
}

/// メッシュ以外の要素が、存在する要素だけを参照しているかを確かめる。
fn check_references(model: &ModelData) -> Result<()> {
    for material in &model.materials {
        check_material(material, model.textures.len())?;
    }
    let frame_num = model.frames.len();
    if model.skin_bones.iter().any(|bone| bone.frame >= frame_num) {
        return Err(invalid("ボーンのフレームがありません"));
    }
    for anim in model.anim_sets.iter().flat_map(|set| &set.anims) {
        let frame = model
            .frames
            .get(anim.frame)
            .ok_or(invalid("アニメーションのフレームがありません"))?;
        for key_set in &anim.key_sets {
            if let super::AnimTarget::Shape(shape) = key_set.target
                && shape >= frame.shapes.len()
            {
                return Err(invalid("アニメーションのシェイプがありません"));
            }
            if let super::AnimTimes::Keys(times) = &key_set.times
                && times.len() != key_set.keys.len()
            {
                return Err(invalid("キーの時刻と値の個数が違います"));
            }
        }
    }
    if let Some(physics) = &model.physics {
        if physics
            .rigid_bodies
            .iter()
            .filter_map(|body| body.target_frame)
            .any(|frame| frame >= frame_num)
        {
            return Err(invalid("剛体のフレームがありません"));
        }
        if physics
            .joints
            .iter()
            .flat_map(|joint| [joint.rigid_body_a, joint.rigid_body_b])
            .flatten()
            .any(|body| body >= physics.rigid_bodies.len())
        {
            return Err(invalid("ジョイントの剛体がありません"));
        }
    }
    Ok(())
}

/// 三角形の角。番号は、[`SourceMesh`]の配列のもの。
#[derive(Clone)]
struct TriangleCorner {
    position: u32,
    normal: u32,
    vertex_color: usize,
    uvs: Vec<usize>,
}

struct Triangle {
    material: usize,
    corners: [TriangleCorner; 3],
}

impl Triangle {
    fn positions(&self) -> [u32; 3] {
        self.corners.each_ref().map(|corner| corner.position)
    }
}

/// トライアングルリストを選ぶための、面の種類。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum FaceType {
    Normal,
    Skin4Bone,
    Skin8Bone,
    SkinFreeBone,
}

/// 同じボーンかどうかを比べるための、フレームの番号と行列。
type BoneKey = (usize, [[u32; 4]; 4]);

struct FrameBuilder<'a> {
    index: usize,
    frame: Frame,
    has_uvs: bool,
    model: &'a mut ModelData,
    /// モデルのボーンの番号。
    bone_numbers: &'a mut Numbers<BoneKey>,
    /// モデルのボーンの番号から得る、このフレームが使うボーンの番号。
    used_bone_numbers: Numbers<u32>,
    options: &'a LoadModelOptions,
    right_hand: bool,
    double_sided_materials: &'a HashSet<usize>,
    /// モデルのすべてのシェイプの、頂点の個数の合計。
    shape_vertex_num: &'a mut usize,
}

impl FrameBuilder<'_> {
    fn finish(mut self) -> Frame {
        let meshes = self.frame.meshes.clone();
        self.frame.meshes = meshes.start..self.model.meshes.len();
        self.frame.shapes.end = self.model.shapes.len();
        if self.has_uvs {
            let meshes = &self.model.meshes[self.frame.meshes.clone()];
            make_tangents(&mut self.frame, meshes);
        }
        self.frame
    }

    fn add_mesh(&mut self, mut source: SourceMesh) -> Result<()> {
        let mut triangles = self.triangulate(&source)?;
        if source
            .shapes
            .iter()
            .flat_map(|shape| &shape.vertices)
            .any(|vertex| vertex.position_index >= source.positions.len())
        {
            return Err(invalid("シェイプで動かす頂点の位置がありません"));
        }
        if self.options.position_optimize {
            merge_positions(&mut source, &mut triangles);
        }
        self.prepare_normals(&mut source, &mut triangles);
        if self.options.not_eq_normal_side_add_zero_area_polygon {
            add_zero_area_polygons(&source.normals, &mut triangles);
        }
        self.prepare_weights(&mut source, &triangles)?;

        let position_start =
            u32::try_from(self.frame.positions.len()).map_err(|_| too_large("頂点の位置の個数"))?;
        let normal_start = self.frame.normals.len() as u32;
        let has_room = |start: u32, len: usize| {
            u32::try_from(len)
                .ok()
                .and_then(|len| start.checked_add(len))
                .is_some()
        };
        if !has_room(position_start, source.positions.len())
            || !has_room(normal_start, source.normals.len())
        {
            return Err(too_large("頂点の位置か法線の個数"));
        }
        let weight_nums = self.push_vertices(&source);

        let mut materials = Vec::new();
        let mut groups: HashMap<usize, Vec<Triangle>> = HashMap::new();
        for &material in &source.materials {
            if material >= self.model.materials.len() {
                return Err(invalid("メッシュの材質がありません"));
            }
            groups.entry(material).or_insert_with(|| {
                materials.push(material);
                Vec::new()
            });
        }
        for triangle in triangles {
            groups
                .entry(triangle.material)
                .or_insert_with(|| {
                    materials.push(triangle.material);
                    Vec::new()
                })
                .push(triangle);
        }
        let mesh_start = self.model.meshes.len();
        for material in materials {
            let triangles = groups.remove(&material).unwrap_or_default();
            self.push_mesh(
                &source,
                material,
                triangles,
                [position_start, normal_start],
                &weight_nums,
            )?;
        }
        if !source.shapes.is_empty() {
            self.push_shapes(source.shapes, mesh_start, position_start)?;
        }
        Ok(())
    }

    /// 番号を確かめながら、面を三角形に分ける。
    fn triangulate(&self, source: &SourceMesh) -> Result<Vec<Triangle>> {
        let mut triangles = Vec::new();
        for face in &source.faces {
            if face.material >= self.model.materials.len() {
                return Err(invalid("面の材質がありません"));
            }
            if face.corners.len() < 3 {
                return Err(invalid("面の角を3つ以上にしてください"));
            }
            let mut corners = face
                .corners
                .iter()
                .map(|corner| {
                    let position = u32::try_from(corner.position)
                        .ok()
                        .filter(|_| corner.position < source.positions.len())
                        .ok_or(invalid("面の頂点の位置がありません"))?;
                    let normal = match source.normals.len() {
                        0 => 0,
                        num => u32::try_from(corner.normal)
                            .ok()
                            .filter(|_| corner.normal < num)
                            .ok_or(invalid("面の頂点の法線がありません"))?,
                    };
                    if !source.vertex_colors.is_empty()
                        && corner.vertex_color >= source.vertex_colors.len()
                    {
                        return Err(invalid("面の頂点カラーがありません"));
                    }
                    if corner.uvs.len() != source.uv_sets.len()
                        || corner
                            .uvs
                            .iter()
                            .zip(&source.uv_sets)
                            .any(|(&uv, set)| uv >= set.len())
                    {
                        return Err(invalid("面のテクスチャ座標がありません"));
                    }
                    Ok(TriangleCorner {
                        position,
                        normal,
                        vertex_color: corner.vertex_color,
                        uvs: corner.uvs.clone(),
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            if is_split_from_second_corner(&source.positions, &corners) {
                corners.rotate_left(1);
            }
            for pair in corners[1..].windows(2) {
                let [mut second, mut third] = [pair[0].clone(), pair[1].clone()];
                if self.right_hand {
                    std::mem::swap(&mut second, &mut third);
                }
                triangles.push(Triangle {
                    material: face.material,
                    corners: [corners[0].clone(), second, third],
                });
            }
        }
        Ok(triangles)
    }

    /// 法線がないか、計算し直す設定なら、面の向きから作る。
    fn prepare_normals(&mut self, source: &mut SourceMesh, triangles: &mut [Triangle]) {
        let is_auto = self.frame.auto_create_normal;
        if !source.normals.is_empty() && !is_auto && !self.options.re_make_normal {
            return;
        }
        // 計算し直す設定があれば、自動生成のフレームでも、設定の角度を優先する。
        if !is_auto || self.options.re_make_normal {
            self.frame.smoothing_angle = self.options.re_make_normal_smoothing_angle;
        }
        self.frame.auto_create_normal |= self.options.re_make_normal;
        let positions: Vec<_> = source
            .positions
            .iter()
            .map(|position| position.position)
            .collect();
        let faces: Vec<_> = triangles.iter().map(Triangle::positions).collect();
        let (normals, indices) = smooth_normals(&positions, &faces, self.frame.smoothing_angle);
        source.normals = normals;
        for (triangle, normals) in triangles.iter_mut().zip(indices) {
            for (corner, normal) in triangle.corners.iter_mut().zip(normals) {
                corner.normal = normal;
            }
        }
        for vertex in source
            .shapes
            .iter_mut()
            .flat_map(|shape| &mut shape.vertices)
        {
            vertex.normal = Vector::default();
        }
    }

    /// ボーンの重みの合計を1にし、ボーンの番号を、このフレームが使うボーンの番号に変える。
    fn prepare_weights(&mut self, source: &mut SourceMesh, triangles: &[Triangle]) -> Result<()> {
        let mut slots = vec![None; source.bones.len()];
        for position in &mut source.positions {
            if position
                .weights
                .iter()
                .any(|weight| weight.bone >= source.bones.len())
            {
                return Err(invalid("頂点が使うボーンがありません"));
            }
            normalize_weights(&mut position.weights, &mut slots);
        }
        // ボーンを使う頂点と使わない頂点が混ざる面では、使わない頂点を、このフレーム自身に付ける。
        let mut self_bone = None;
        for triangle in triangles {
            let positions = triangle.positions().map(|position| position as usize);
            if positions
                .iter()
                .all(|&position| source.positions[position].weights.is_empty())
            {
                continue;
            }
            for position in positions {
                let weights = &mut source.positions[position].weights;
                if weights.is_empty() {
                    let bone = *self_bone.get_or_insert_with(|| {
                        source.bones.push(SkinBone {
                            frame: self.index,
                            model_local_matrix: Matrix::IDENTITY,
                        });
                        source.bones.len() - 1
                    });
                    weights.push(BoneWeight { bone, weight: 1.0 });
                }
            }
        }

        let mut table = vec![None; source.bones.len()];
        for weight in source
            .positions
            .iter_mut()
            .flat_map(|position| &mut position.weights)
        {
            weight.bone = *table[weight.bone]
                .get_or_insert_with(|| self.use_skin_bone(source.bones[weight.bone]));
        }
        Ok(())
    }

    /// このフレームが使うボーンの番号を得る。同じボーンは1つにまとめる。
    fn use_skin_bone(&mut self, bone: SkinBone) -> usize {
        let matrix = bone.model_local_matrix.m.map(|row| row.map(float_key));
        let (global, is_new) = self.bone_numbers.number((bone.frame, matrix));
        if is_new {
            self.model.skin_bones.push(bone);
        }
        let (used, is_new) = self.used_bone_numbers.number(global);
        if is_new {
            self.frame.use_skin_bones.push(global as usize);
        }
        used as usize
    }

    /// 位置と法線をフレームに加え、位置ごとのボーンの数を返す。
    fn push_vertices(&mut self, source: &SourceMesh) -> Vec<usize> {
        self.frame
            .normals
            .extend(source.normals.iter().map(|&normal| Normal {
                normal,
                ..Default::default()
            }));
        source
            .positions
            .iter()
            .map(|position| {
                let start = self.frame.bone_weights.len();
                self.frame.bone_weights.extend_from_slice(&position.weights);
                self.frame.positions.push(Position {
                    position: position.position,
                    weights: start..self.frame.bone_weights.len(),
                });
                position.weights.len()
            })
            .collect()
    }

    /// 1つの材質の面から、メッシュを作る。
    fn push_mesh(
        &mut self,
        source: &SourceMesh,
        material_index: usize,
        mut triangles: Vec<Triangle>,
        [position_start, normal_start]: [u32; 2],
        weight_nums: &[usize],
    ) -> Result<()> {
        // 頂点は面の角より多くならないので、ここで確かめれば、頂点の番号はあふれない。
        if u32::try_from(triangles.len().saturating_mul(3)).is_err() {
            return Err(too_large("面の個数"));
        }
        let max_bone_num = self
            .options
            .triangle_list_use_max_bone_num
            .clamp(USE_BONE_MIN_NUM, USE_BONE_MAX_NUM);
        let face_type = |triangle: &Triangle| {
            let num = triangle
                .positions()
                .map(|position| weight_nums[position as usize])
                .into_iter()
                .max()
                .unwrap_or_default();
            match num {
                0 => FaceType::Normal,
                9.. => FaceType::SkinFreeBone,
                _ if face_bones(source, triangle).len() > max_bone_num => FaceType::SkinFreeBone,
                5.. => FaceType::Skin8Bone,
                _ => FaceType::Skin4Bone,
            }
        };
        // 種類ごとに並べる。同じ種類の中では、元の順を保つ。
        triangles.sort_by_cached_key(face_type);

        let mut lists = ListPlans::new(max_bone_num);
        let list_numbers: Vec<_> = triangles
            .iter()
            .map(|triangle| {
                let face_type = face_type(triangle);
                let bones = match face_type {
                    FaceType::Skin4Bone | FaceType::Skin8Bone => face_bones(source, triangle),
                    FaceType::Normal | FaceType::SkinFreeBone => Vec::new(),
                };
                lists.choose(face_type, &bones)
            })
            .collect();

        let material = &self.model.materials[material_index];
        let uv_set_num = material.diffuse_layers.len().max(1);
        let double_sided = self.double_sided_materials.contains(&material_index);
        let material_diffuse = to_color_u8(material.diffuse);
        let specular = to_color_u8(material.specular);
        let mut numbers = Numbers::new();
        let mut vertices = Vec::new();
        let mut uvs = Vec::new();
        let mut faces: Vec<_> = triangles
            .iter()
            .zip(list_numbers)
            .map(|(triangle, triangle_list)| MeshFace {
                triangle_list,
                vertices: triangle.corners.each_ref().map(|corner| {
                    let vertex = MeshVertex {
                        position: position_start + corner.position,
                        normal: normal_start + corner.normal,
                        diffuse: source
                            .vertex_colors
                            .get(corner.vertex_color)
                            .map_or(material_diffuse, |&color| to_color_u8(color)),
                        specular,
                        toon_outline_scale: source.positions[corner.position as usize]
                            .toon_outline_scale,
                    };
                    let vertex_uvs: Vec<_> = (0..uv_set_num)
                        .map(|set| match source.uv_sets.get(set) {
                            Some(uvs) => uvs[corner.uvs[set]],
                            None => [0.0; 2],
                        })
                        .collect();
                    let (number, is_new) = numbers.number(vertex_key(&vertex, &vertex_uvs));
                    if is_new {
                        vertices.push(vertex);
                        uvs.extend(vertex_uvs);
                    }
                    number
                }),
            })
            .collect();
        faces.sort_by_key(|face| face.triangle_list);

        let mesh_index = self.model.meshes.len();
        let list_start = self.model.triangle_lists.len();
        let faces_of_lists =
            faces.chunk_by(|left, right| left.triangle_list == right.triangle_list);
        for (plan, faces) in lists.plans.into_iter().zip(faces_of_lists) {
            let (mesh_vertices, indices) =
                make_list_indices(faces.iter().map(|face| face.vertices));
            self.model.triangle_lists.push(TriangleList {
                mesh: mesh_index,
                vertex_type: match plan.face_type {
                    FaceType::Normal => VertexType::Normal,
                    FaceType::Skin4Bone => VertexType::Skin4Bone { bones: plan.bones },
                    FaceType::Skin8Bone => VertexType::Skin8Bone { bones: plan.bones },
                    FaceType::SkinFreeBone => VertexType::SkinFreeBone {
                        max_bone_num: mesh_vertices
                            .iter()
                            .map(|&vertex| {
                                let position = vertices[vertex as usize].position;
                                self.frame.positions[position as usize].weights.len()
                            })
                            .max()
                            .unwrap_or_default(),
                    },
                },
                mesh_vertices,
                indices,
            });
        }
        self.model.meshes.push(Mesh {
            frame: self.index,
            material: material_index,
            visible: true,
            back_culling: if source.back_culling && !double_sided {
                MeshCulling::Left
            } else {
                MeshCulling::None
            },
            use_vertex_diffuse_color: false,
            use_vertex_specular_color: false,
            not_one_diffuse_alpha: vertices
                .iter()
                .any(|vertex: &MeshVertex| vertex.diffuse.a != u8::MAX),
            shape: false,
            uv_set_num,
            vertices,
            uvs,
            triangle_lists: list_start..self.model.triangle_lists.len(),
            faces,
        });
        Ok(())
    }

    /// `mesh_start`から後のメッシュを動かすシェイプを加える。
    fn push_shapes(
        &mut self,
        sources: Vec<SourceShape>,
        mesh_start: usize,
        position_start: u32,
    ) -> Result<()> {
        // 位置の番号から、その位置を使う、メッシュと頂点の番号を引く表。
        let mut table: HashMap<usize, Vec<(usize, u32)>> = HashMap::new();
        for (index, mesh) in self.model.meshes.iter().enumerate().skip(mesh_start) {
            for (number, vertex) in (0_u32..).zip(&mesh.vertices) {
                let position = (vertex.position - position_start) as usize;
                table.entry(position).or_default().push((index, number));
            }
        }
        for source in sources {
            // 同じ頂点が複数あれば、最後のものを使う。
            let positions: HashMap<_, _> = source
                .vertices
                .iter()
                .map(|vertex| (vertex.position_index, vertex))
                .collect();
            let targets = |position| table.get(position).map_or(&[][..], Vec::as_slice);
            let num: usize = positions
                .keys()
                .map(|position| targets(position).len())
                .sum();
            // 1つの位置を多くの材質で使うと、頂点は、材質とシェイプの個数の積まで増える。
            *self.shape_vertex_num += num;
            if *self.shape_vertex_num > SHAPE_VERTEX_MAX_NUM {
                return Err(too_large("シェイプで動かす頂点の個数"));
            }
            let mut vertices: Vec<_> = positions
                .iter()
                .flat_map(|(position, &source)| {
                    targets(position)
                        .iter()
                        .map(move |&target| (target, source))
                })
                .collect();
            vertices.sort_unstable_by_key(|&(target, _)| target);
            let meshes = vertices
                .chunk_by(|((left, _), _), ((right, _), _)| left == right)
                .map(|vertices| {
                    let ((mesh, _), _) = vertices[0];
                    self.model.meshes[mesh].shape = true;
                    ShapeMesh {
                        mesh,
                        vertices: vertices
                            .iter()
                            .map(|&((_, vertex), source)| ShapeVertex {
                                vertex,
                                position: source.position,
                                normal: source.normal,
                            })
                            .collect(),
                    }
                })
                .collect();
            self.model.shapes.push(Shape {
                name: source.name,
                frame: self.index,
                meshes,
            });
        }
        Ok(())
    }
}

/// 四角形を、最初の角ではなく2番目の角から分けるか。
///
/// 2番目か4番目の角がへこんでいると、最初の角から分けた三角形が、面の外にはみ出す。
fn is_split_from_second_corner(positions: &[SourcePosition], corners: &[TriangleCorner]) -> bool {
    let [a, b, c, d] = corners else {
        return false;
    };
    let [a, b, c, d] =
        [a, b, c, d].map(|corner| VectorD::from(positions[corner.position as usize].position));
    // `point`が三角形の内側にあれば、3つの辺から見た向きがそろう。
    let is_inside = |[a, b, c]: [VectorD; 3], point: VectorD| {
        let [first, second, third] =
            [[a, b], [b, c], [c, a]].map(|[start, end]| (start - end).cross(end - point));
        first.dot(second) > 0.0 && first.dot(third) > 0.0
    };
    is_inside([a, c, d], b) || is_inside([a, b, c], d)
}

/// 面が使う全てのボーンを、重複なく返す。
fn face_bones(source: &SourceMesh, triangle: &Triangle) -> Vec<usize> {
    let mut bones: Vec<_> = triangle
        .positions()
        .iter()
        .flat_map(|&position| &source.positions[position as usize].weights)
        .map(|weight| weight.bone)
        .collect();
    bones.sort_unstable();
    bones.dedup();
    bones
}

/// これから作るトライアングルリスト。
struct ListPlan {
    face_type: FaceType,
    bones: Vec<usize>,
    index_num: usize,
}

/// 1つのメッシュから、これから作るトライアングルリスト。
struct ListPlans {
    plans: Vec<ListPlan>,
    max_bone_num: usize,
    /// ボーンごとの、そのボーンを使うリストの番号。
    lists_of_bone: HashMap<usize, Vec<usize>>,
    /// リストごとの、加える面と共通するボーンの数。[`Self::choose`]の間だけ使い、戻るときには全て0にする。
    shared_nums: Vec<usize>,
}

impl ListPlans {
    fn new(max_bone_num: usize) -> Self {
        Self {
            plans: Vec::new(),
            max_bone_num,
            lists_of_bone: HashMap::new(),
            shared_nums: Vec::new(),
        }
    }

    /// 面を加えるトライアングルリストを選び、その番号を返す。`bones`には、重複がない。
    ///
    /// 必要なボーンが全てあるもの、ボーンを加えられるもの、新しいものの順に選ぶ。
    fn choose(&mut self, face_type: FaceType, bones: &[usize]) -> usize {
        let sharing: Vec<usize> = bones
            .iter()
            .filter_map(|bone| self.lists_of_bone.get(bone))
            .flatten()
            .copied()
            .collect();
        for &list in &sharing {
            self.shared_nums[list] += 1;
        }
        let find = |has_bones: &dyn Fn(&ListPlan, usize) -> bool| {
            self.plans
                .iter()
                .zip(&self.shared_nums)
                .position(|(plan, &shared_num)| {
                    plan.face_type == face_type
                        && plan.index_num + 3 <= TRIANGLE_MAX_INDEX
                        && has_bones(plan, shared_num)
                })
        };
        let index = find(&|_, shared_num| shared_num == bones.len()).or_else(|| {
            find(&|plan, shared_num| {
                plan.bones.len() + bones.len() - shared_num <= self.max_bone_num
            })
        });
        for list in sharing {
            self.shared_nums[list] = 0;
        }
        let index = index.unwrap_or_else(|| {
            self.plans.push(ListPlan {
                face_type,
                bones: Vec::new(),
                index_num: 0,
            });
            self.shared_nums.push(0);
            self.plans.len() - 1
        });
        let plan = &mut self.plans[index];
        plan.index_num += 3;
        for bone in bones {
            if !plan.bones.contains(bone) {
                plan.bones.push(*bone);
                self.lists_of_bone.entry(*bone).or_default().push(index);
            }
        }
        index
    }
}

/// 0以下の重みを除き、同じボーンの重みをまとめ、合計を1にする。
///
/// `slots`は、ボーンの番号から、まとめた後の位置を引くための作業用の表。全て`None`で渡し、`None`に戻して返す。
fn normalize_weights(weights: &mut Vec<BoneWeight>, slots: &mut [Option<usize>]) {
    let mut merged: Vec<BoneWeight> = Vec::with_capacity(weights.len());
    for weight in weights.iter().filter(|weight| weight.weight > 0.0) {
        match slots[weight.bone] {
            Some(slot) => merged[slot].weight += weight.weight,
            None => {
                slots[weight.bone] = Some(merged.len());
                merged.push(*weight);
            }
        }
    }
    let total: f32 = merged.iter().map(|weight| weight.weight).sum();
    for weight in &mut merged {
        slots[weight.bone] = None;
        weight.weight /= total;
    }
    *weights = merged;
}

/// 0.0から1.0の範囲を、0から255にする。範囲外の値は端にそろえる。
pub(super) fn to_color_u8(color: ColorF) -> ColorU8 {
    let [r, g, b, a] = [color.r, color.g, color.b, color.a].map(|value| (value * 255.0) as u8);
    ColorU8::new(r, g, b, a)
}

/// 位置、輪郭線の倍率、ボーンの重み、シェイプでの動きが同じ頂点を、1つにまとめる。
fn merge_positions(source: &mut SourceMesh, triangles: &mut [Triangle]) {
    let mut keys: Vec<_> = source
        .positions
        .iter()
        .map(|position| {
            let mut key = vector_key(position.position).to_vec();
            key.push(float_key(position.toon_outline_scale));
            key.push(position.weights.len() as u32);
            for weight in &position.weights {
                key.extend([weight.bone as u32, float_key(weight.weight)]);
            }
            key
        })
        .collect();
    for (number, shape) in source.shapes.iter().enumerate() {
        for vertex in &shape.vertices {
            let key = &mut keys[vertex.position_index];
            key.push(number as u32);
            key.extend(vector_key(vertex.position));
            key.extend(vector_key(vertex.normal));
        }
    }
    let mut numbers = Numbers::new();
    let mut positions = Vec::new();
    let table: Vec<_> = keys
        .into_iter()
        .zip(&source.positions)
        .map(|(key, position)| {
            let (number, is_new) = numbers.number(key);
            if is_new {
                positions.push(position.clone());
            }
            number
        })
        .collect();
    source.positions = positions;
    for corner in triangles
        .iter_mut()
        .flat_map(|triangle| &mut triangle.corners)
    {
        corner.position = table[corner.position as usize];
    }
    for vertex in source
        .shapes
        .iter_mut()
        .flat_map(|shape| &mut shape.vertices)
    {
        vertex.position_index = table[vertex.position_index] as usize;
    }
}

/// 隣り合う面が共有する辺で法線が違うとき、間を面積0の面で埋める。
fn add_zero_area_polygons(normals: &[Vector], triangles: &mut Vec<Triangle>) {
    // 辺の両端の位置から、その辺を持つ面と、面の中での角の番号を得る。
    let mut edges: HashMap<[u32; 2], Vec<(usize, [usize; 2])>> = HashMap::new();
    let mut additions = Vec::new();
    for (index, triangle) in triangles.iter().enumerate() {
        let positions = triangle.positions();
        for start in 0..3 {
            let end = (start + 1) % 3;
            let (key, corners) = if positions[start] <= positions[end] {
                ([positions[start], positions[end]], [start, end])
            } else {
                ([positions[end], positions[start]], [end, start])
            };
            if key[0] == key[1] {
                continue;
            }
            let sharing = edges.entry(key).or_default();
            // 3つ以上の面が共有する辺では、最後に現れた面との間を埋める。
            if let Some((other, other_corners)) = sharing.last() {
                let first = &triangles[*other];
                let [first_low, first_high] = other_corners.map(|corner| &first.corners[corner]);
                let [second_low, second_high] = corners.map(|corner| &triangle.corners[corner]);
                let differs = |left: &TriangleCorner, right: &TriangleCorner| {
                    normals[left.normal as usize] != normals[right.normal as usize]
                };
                if differs(first_low, second_low) || differs(first_high, second_high) {
                    for corners in [
                        [first_low, second_low, first_high],
                        [first_high, second_low, second_high],
                    ] {
                        additions.push(Triangle {
                            material: first.material,
                            corners: corners.map(TriangleCorner::clone),
                        });
                    }
                }
            }
            sharing.push((index, corners));
        }
    }
    triangles.extend(additions);
}
