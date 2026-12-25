//! PMDとPMXに共通する処理。

use std::collections::{HashMap, hash_map::Entry};

use dxrust_core::math::{Matrix, Vector};

use super::{
    Result,
    mmd_ik::{IkRig, PoseSteps},
    mmd_physics::{MotionPhysics, VmdGravity},
    vmd::{KeyBudget, Motion, MotionTarget, NameTable, steps_of},
};
use crate::{
    AddressMode,
    BoneWeight,
    FilterMode,
    LoadModelOptions,
    Material,
    ModelError,
    Physics,
    SkinBone,
    SourceCorner,
    SourceFace,
    SourceFrame,
    SourceMesh,
    SourceModel,
    SourcePosition,
    SourceShape,
    Texture,
    mv1::reader::Cursor,
};

/// PMDかPMXのモデルと一緒に読み込む、VMDファイルの内容です。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VmdMotion {
    /// ファイルの内容。
    pub file_image: Vec<u8>,
    /// 繰り返すアニメーションか。
    pub is_loop: bool,
    /// 物理演算を使わない指定があるか。[`LoadModelOptions::disable_physics_name_word_mode`]で扱いを決めます。
    pub disable_physics: bool,
    /// 物理演算の重力。`None`なら、下向きに[`LoadModelOptions::physics_world_gravity`]です。
    pub gravity: Option<VmdGravity>,
}

/// モデルの頂点。
pub struct Vertex {
    pub position: Vector,
    pub normal: Vector,
    pub uv: [f32; 2],
    /// ボーンの番号と重み。ないボーンの番号と、0以下の重みは使わない。
    pub weights: [(usize, f32); 4],
    pub toon_outline_scale: f32,
}

pub struct Bone {
    pub name: String,
    pub parent: Option<usize>,
    /// モデルの座標での位置。
    pub position: Vector,
}

pub fn check_index(index: usize, num: usize, reason: &'static str) -> Result<usize> {
    if index < num {
        Ok(index)
    } else {
        Err(ModelError::Corrupted { reason })
    }
}

/// `num`個の要素を、`read`で順に読む。
pub fn read_array<'a, 'f, T>(
    cursor: &mut Cursor<'a, 'f>,
    num: usize,
    mut read: impl FnMut(&mut Cursor<'a, 'f>) -> Result<T>,
) -> Result<Vec<T>> {
    // 個数が誤っていれば、メモリを使い切る前に、データの終わりで失敗する。
    let mut values = Vec::new();
    for _ in 0..num {
        values.push(read(cursor)?);
    }
    Ok(values)
}

/// ボーンを、親の直後に子孫が続く順に並べた、ボーンの番号を返す。
///
/// 兄弟は、親より番号が大きいもの、小さいものの順で、それぞれ番号の順に並べる。
fn sort_bones(bones: &[Bone]) -> Result<Vec<usize>> {
    let mut children = vec![Vec::new(); bones.len()];
    let mut roots = Vec::new();
    for (index, bone) in bones.iter().enumerate() {
        match bone.parent {
            Some(parent) => children[parent].push(index),
            None => roots.push(index),
        }
    }
    let mut order = Vec::with_capacity(bones.len());
    // 後ろから取り出すので、逆の順に積む。
    let mut stack: Vec<_> = roots.into_iter().rev().collect();
    while let Some(index) = stack.pop() {
        order.push(index);
        let children = &children[index];
        let first_after = children.partition_point(|&child| child < index);
        let (before, after) = children.split_at(first_after);
        stack.extend(before.iter().rev());
        stack.extend(after.iter().rev());
    }
    // 最上位からたどれないボーンは、親が循環している。
    if order.len() < bones.len() {
        return Err(ModelError::corrupted("ボーンの親が循環しています"));
    }
    Ok(order)
}

/// ボーンとフレームの対応。
pub struct Skeleton {
    pub bones: Vec<Bone>,
    /// フレームの順に並べた、ボーンの番号。
    order: Vec<usize>,
    /// ボーンの番号から引く、フレームの番号。0番は、メッシュのフレーム。
    pub frames: Vec<usize>,
}

impl Skeleton {
    /// # Errors
    ///
    /// ボーンの親が循環しているときは[`ModelError::Corrupted`]。
    pub fn new(bones: Vec<Bone>) -> Result<Self> {
        let order = sort_bones(&bones)?;
        let mut frames = vec![0; order.len()];
        for (frame, &bone) in (1..).zip(&order) {
            frames[bone] = frame;
        }
        Ok(Self {
            bones,
            order,
            frames,
        })
    }

    /// `meshes`を持つフレーム「Mesh」と、ボーンのフレームを、番号の順に返す。
    pub fn source_frames(&self, meshes: Vec<SourceMesh>) -> Vec<SourceFrame> {
        let mut frames = vec![SourceFrame {
            name: "Mesh".to_owned(),
            meshes,
            ..Default::default()
        }];
        frames.extend(self.order.iter().map(|&index| {
            let bone = &self.bones[index];
            let origin = bone.parent.map(|parent| self.bones[parent].position);
            SourceFrame {
                name: bone.name.clone(),
                parent: bone.parent.map(|parent| self.frames[parent]),
                translate: bone.position - origin.unwrap_or_default(),
                ..Default::default()
            }
        }));
        frames
    }

    /// ボーンの順に並ぶ、VMDでの名前から、フレームの番号を引く表を作る。VMDで表せない名前は`None`にする。
    pub fn name_table<'a>(&self, bone_names: &[Option<&'a [u8]>]) -> NameTable<'a> {
        let names =
            (self.order.iter()).filter_map(|&bone| Some((bone_names[bone]?, self.frames[bone])));
        NameTable::new(names)
    }
}

/// モデルのテクスチャ。同じ画像は1つにまとめる。
#[derive(Default)]
pub struct Textures {
    pub textures: Vec<Texture>,
    numbers: HashMap<(String, bool), usize>,
}

impl Textures {
    /// `name`の画像のテクスチャの番号を返す。`is_toon`は、トゥーンのグラデーションに使うか。
    pub fn add(&mut self, name: String, is_toon: bool) -> usize {
        let vacant = match self.numbers.entry((name, is_toon)) {
            Entry::Occupied(entry) => return *entry.get(),
            Entry::Vacant(entry) => entry,
        };
        let (name, _) = vacant.key().clone();
        let address_mode = if is_toon {
            AddressMode::Clamp
        } else {
            AddressMode::Wrap
        };
        let number = self.textures.len();
        self.textures.push(Texture {
            name: name.clone(),
            color_file_path: Some(name),
            alpha_file_path: None,
            bump_image_next_pixel_length: None,
            address_mode_u: address_mode,
            address_mode_v: address_mode,
            filter_mode: FilterMode::Anisotropic,
            // トゥーンの描画は、180度回転した画像を使う。
            reverse: is_toon,
            bmp32_all_zero_alpha_to_xrgb8: true,
            scale: [1.0, 1.0],
        });
        *vacant.insert(number)
    }
}

/// 面ごとの材質の番号。
///
/// 材質は、面の並びの先頭から順に、`material_face_nums`にある個数ずつ使う。
pub fn face_materials(
    material_face_nums: impl Iterator<Item = usize>,
    face_num: usize,
) -> Result<Vec<usize>> {
    let mut numbers = Vec::with_capacity(face_num);
    for (number, num) in material_face_nums.enumerate() {
        if num > face_num - numbers.len() {
            return Err(ModelError::corrupted("材質が使う面がありません"));
        }
        numbers.resize(numbers.len() + num, number);
    }
    // どの材質にも割り当てられていない面は、最初に使う材質にする。
    let first = numbers.first().copied().unwrap_or(0);
    numbers.resize(face_num, first);
    Ok(numbers)
}

/// 材質が1つもないのに面があれば、面に使う材質を加える。
pub fn add_missing_material(materials: &mut Vec<Material>, face_num: usize) {
    if materials.is_empty() && face_num > 0 {
        materials.push(Material {
            name: "NoMaterial".to_owned(),
            ..Default::default()
        });
    }
}

/// モデルの形。
pub struct Geometry<'a> {
    pub vertices: &'a [Vertex],
    /// 面の3つの頂点の番号。
    pub faces: &'a [[usize; 3]],
    /// 面ごとの材質の番号。
    pub materials: &'a [usize],
    pub skeleton: &'a Skeleton,
}

impl Geometry<'_> {
    /// `vertices`番の頂点と、その並びでの番号で表した面から、メッシュを作る。
    fn mesh(&self, vertices: &[usize], faces: Vec<SourceFace>) -> SourceMesh {
        let all_bones = &self.skeleton.bones;
        let mut is_used = vec![false; all_bones.len()];
        let weights = |vertex: &Vertex| {
            (vertex.weights.into_iter())
                .filter(|&(bone, weight)| bone < all_bones.len() && weight > 0.0)
        };
        for &vertex in vertices {
            for (bone, _) in weights(&self.vertices[vertex]) {
                is_used[bone] = true;
            }
        }
        // このメッシュが使うボーンだけを、番号の順に並べる。
        let mut numbers = vec![0; all_bones.len()];
        let mut bones = Vec::new();
        for (index, bone) in all_bones.iter().enumerate() {
            if is_used[index] {
                numbers[index] = bones.len();
                let Vector { x, y, z } = bone.position;
                bones.push(SkinBone {
                    frame: self.skeleton.frames[index],
                    model_local_matrix: Matrix::translation(Vector::new(-x, -y, -z)),
                });
            }
        }
        let vertices = || vertices.iter().map(|&vertex| &self.vertices[vertex]);
        SourceMesh {
            positions: vertices()
                .map(|vertex| SourcePosition {
                    position: vertex.position,
                    toon_outline_scale: vertex.toon_outline_scale,
                    weights: weights(vertex)
                        .map(|(bone, weight)| BoneWeight {
                            bone: numbers[bone],
                            weight,
                        })
                        .collect(),
                })
                .collect(),
            normals: vertices().map(|vertex| vertex.normal).collect(),
            uv_sets: vec![vertices().map(|vertex| vertex.uv).collect()],
            faces,
            bones,
            ..Default::default()
        }
    }

    /// モデルの形を表すメッシュを作る。`shapes`があれば、シェイプで動く面を、2つ目のメッシュに分ける。
    ///
    /// `moved_vertices`は、シェイプで動く頂点の番号。`shapes`の頂点は、`moved_vertices`での番号で表す。
    pub fn meshes(&self, moved_vertices: Vec<usize>, shapes: Vec<SourceShape>) -> Vec<SourceMesh> {
        let face = |vertices: [usize; 3], material| SourceFace {
            material,
            corners: (vertices.into_iter())
                .map(|vertex| SourceCorner {
                    position: vertex,
                    normal: vertex,
                    vertex_color: 0,
                    uvs: vec![vertex],
                })
                .collect(),
        };
        let faces = || {
            self.faces
                .iter()
                .copied()
                .zip(self.materials.iter().copied())
        };
        // 面が使わない材質を除き、材質の順にする。
        let mut used_materials = self.materials.to_vec();
        used_materials.sort_unstable();
        used_materials.dedup();
        let all: Vec<_> = (0..self.vertices.len()).collect();
        if shapes.is_empty() {
            let faces = faces().map(|(vertices, material)| face(vertices, material));
            let mut mesh = self.mesh(&all, faces.collect());
            mesh.materials = used_materials;
            return vec![mesh];
        }

        // シェイプで動く頂点を先頭に、同じ面のほかの頂点を後ろに並べる。
        let mut vertices = moved_vertices;
        let mut numbers = vec![None; self.vertices.len()];
        for (number, &vertex) in vertices.iter().enumerate() {
            numbers[vertex] = Some(number);
        }
        let is_moved = |vertex: usize| numbers[vertex].is_some();
        let (moved, fixed): (Vec<_>, Vec<_>) =
            faces().partition(|(vertices, _)| vertices.iter().any(|&vertex| is_moved(vertex)));
        let moved = moved
            .into_iter()
            .map(|(corners, material)| {
                let corners = corners.map(|vertex| {
                    *numbers[vertex].get_or_insert_with(|| {
                        vertices.push(vertex);
                        vertices.len() - 1
                    })
                });
                face(corners, material)
            })
            .collect();
        let mut moved_mesh = self.mesh(&vertices, moved);
        moved_mesh.shapes = shapes;
        let fixed = fixed
            .into_iter()
            .map(|(vertices, material)| face(vertices, material));
        let mut mesh = self.mesh(&all, fixed.collect());
        mesh.materials = used_materials;
        vec![mesh, moved_mesh]
    }
}

/// `motions`を、順にアニメーションとして`model`に加える。`physics`は、モデルの剛体とジョイント。
///
/// # Errors
///
/// - VMDファイルでないときと、途中で終わるとき: [`ModelError::Corrupted`]
/// - キー、剛体、IKと付与の計算、物理演算の計算のどれかが多すぎるとき: [`ModelError::TooLarge`]
pub fn add_motions(
    model: &mut SourceModel,
    motions: &[VmdMotion],
    bones: NameTable<'_>,
    shapes: NameTable<'_>,
    steps: PoseSteps,
    physics: Option<&Physics>,
    options: &LoadModelOptions,
) -> Result<()> {
    let target = MotionTarget {
        bones,
        shapes,
        ik: IkRig::new(&model.frames, steps),
        physics: physics.map(|physics| MotionPhysics { physics, options }),
        steps: steps_of(options.pmd_pmx_animation_fps_mode),
    };
    let mut budget = KeyBudget::default();
    for file in motions {
        let motion = Motion::parse(&file.file_image).map_err(|error| match error {
            ModelError::UnknownFormat => {
                ModelError::corrupted("アニメーションのファイルが、VMDの形式ではありません")
            }
            error => error,
        })?;
        target.add_motion(model, &motion, file, &mut budget)?;
    }
    Ok(())
}
