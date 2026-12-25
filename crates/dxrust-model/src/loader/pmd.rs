//! PMDファイル。MMDの最初のモデルの形式。

use std::collections::HashMap;

use dxrust_core::{
    ColorF,
    math::{Matrix, Vector},
};

use super::{
    Result,
    decode_name,
    mmd_ik::{Ik, IkRig},
    trim_name,
    vmd::{KeyBudget, Motion, MotionTarget, NameTable, steps_of},
};
use crate::{
    AddressMode,
    BoneWeight,
    FilterMode,
    GradTexture,
    LayerBlendType,
    LoadModelOptions,
    Material,
    MaterialBlendType,
    MaterialLayer,
    MaterialToon,
    MaterialType,
    ModelData,
    ModelError,
    SkinBone,
    SourceCorner,
    SourceFace,
    SourceFrame,
    SourceMesh,
    SourceModel,
    SourcePosition,
    SourceShape,
    SourceShapeVertex,
    Texture,
    mv1::reader::{Cursor, File, to_floats, to_u16s, to_usize, to_vector},
};

pub const MAGIC: &[u8] = b"Pmd";

/// 番号の欄で、対象がないことを表す値。
const NO_INDEX: u16 = 0xffff;
/// 材質の欄で、トゥーンの画像を選んでいないことを表す値。
const NO_TOON: u8 = 0xff;
const TOON_NUM: usize = 10;
/// トゥーンの画像が決まらない材質で使う画像。
const DEFAULT_TOON: &[u8] = b"toon0.bmp";

/// PMDのモデルと一緒に読み込む、VMDファイルの内容です。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmdMotion {
    /// ファイルの内容。
    pub file_image: Vec<u8>,
    /// 繰り返すアニメーションか。
    pub is_loop: bool,
}

struct Vertex {
    position: Vector,
    normal: Vector,
    uv: [f32; 2],
    bones: [u16; 2],
    /// 1つ目のボーンの強さ。0から100まで。
    weight: u8,
    is_edge_hidden: bool,
}

struct MaterialRecord<'a> {
    material: Material,
    toon: u8,
    face_num: usize,
    /// ディフューズマップとスフィアマップのファイルの名前。
    texture: &'a [u8],
}

struct Bone<'a> {
    name: &'a [u8],
    parent: Option<usize>,
    position: Vector,
}

/// ファイルに記録されたIK。番号は、ボーンの番号。
struct IkRecord {
    goal: usize,
    target: usize,
    iterations: u16,
    limit_angle: f32,
    chain: Vec<usize>,
}

struct Skin<'a> {
    name: &'a [u8],
    /// 頂点の番号と位置。最初の表情ではモデルの頂点の番号、ほかでは最初の表情の中での番号。
    vertices: Vec<(usize, Vector)>,
}

/// PMDファイルの内容。
struct Pmd<'a> {
    vertices: Vec<Vertex>,
    faces: Vec<[usize; 3]>,
    materials: Vec<MaterialRecord<'a>>,
    bones: Vec<Bone<'a>>,
    iks: Vec<IkRecord>,
    skins: Vec<Skin<'a>>,
    /// トゥーンの画像のファイルの名前。古いファイルにはない。
    toons: Vec<&'a [u8]>,
}

fn check_index(index: usize, num: usize, reason: &'static str) -> Result<usize> {
    if index < num {
        Ok(index)
    } else {
        Err(ModelError::Corrupted { reason })
    }
}

impl<'a> Pmd<'a> {
    fn parse(file_image: &'a [u8]) -> Result<Self> {
        if !file_image.starts_with(MAGIC) {
            return Err(ModelError::UnknownFormat);
        }
        let file = File::new(file_image);
        let mut cursor = file.cursor(0)?;
        cursor.take(MAGIC.len())?;
        if cursor.f32()? != 1.0 {
            return Err(ModelError::Unsupported {
                reason: "バージョンが1.0でないPMDファイル",
            });
        }
        // モデルの名前とコメント。
        cursor.take(20 + 256)?;

        let vertex_num = to_usize(cursor.u32()?);
        let vertices: Vec<_> = cursor.array(vertex_num)?.map(read_vertex).collect();
        let index_num = to_usize(cursor.u32()?);
        let indices = cursor.array(index_num)?.map(u16::from_le_bytes);
        let indices = indices
            .map(|index| check_index(index.into(), vertex_num, "面の頂点がありません"))
            .collect::<Result<Vec<_>>>()?;
        let faces = indices.as_chunks().0.to_vec();
        let material_num = to_usize(cursor.u32()?);
        let materials = read_array(&mut cursor, material_num, |cursor| read_material(cursor))?;

        let bone_num = usize::from(cursor.u16()?);
        let bones = read_array(&mut cursor, bone_num, |cursor| {
            let name = trim_name(cursor.take(20)?);
            let parent = match cursor.u16()? {
                NO_INDEX => None,
                parent => Some(check_index(
                    parent.into(),
                    bone_num,
                    "親のボーンがありません",
                )?),
            };
            // 先端のボーン、種類、IKのボーン。
            cursor.take(5)?;
            Ok(Bone {
                name,
                parent,
                position: cursor.vector()?,
            })
        })?;
        let ik_num = usize::from(cursor.u16()?);
        let iks = read_array(&mut cursor, ik_num, |cursor| {
            let bone = |index: u16| check_index(index.into(), bone_num, "IKのボーンがありません");
            let goal = bone(cursor.u16()?)?;
            let target = bone(cursor.u16()?)?;
            let chain_num = cursor.u8()?;
            Ok(IkRecord {
                goal,
                target,
                iterations: cursor.u16()?,
                limit_angle: cursor.f32()?,
                chain: (cursor.array(chain_num.into())?)
                    .map(|index| bone(u16::from_le_bytes(index)))
                    .collect::<Result<_>>()?,
            })
        })?;
        let mut base_num = None;
        let skin_num = usize::from(cursor.u16()?);
        let skins = read_array(&mut cursor, skin_num, |cursor| {
            let name = trim_name(cursor.take(20)?);
            let num = to_usize(cursor.u32()?);
            // 種類。
            cursor.take(1)?;
            let target_num = base_num.unwrap_or(vertex_num);
            base_num.get_or_insert(num);
            let vertices = (cursor.array(num)?)
                .map(|[a, b, c, d, position @ ..]: [u8; 16]| {
                    let index = to_usize(u32::from_le_bytes([a, b, c, d]));
                    let index = check_index(index, target_num, "表情の頂点がありません")?;
                    Ok((index, to_vector(to_floats(&position))))
                })
                .collect::<Result<_>>()?;
            Ok(Skin { name, vertices })
        })?;
        Ok(Self {
            vertices,
            faces,
            materials,
            toons: read_toons(&mut cursor, bone_num, skin_num)?,
            bones,
            iks,
            skins,
        })
    }
}

/// `num`個の要素を、`read`で順に読む。
fn read_array<'a, 'f, T>(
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

fn read_vertex(record: [u8; 38]) -> Vertex {
    let [x, y, z, normal_x, normal_y, normal_z, u, v] = to_floats(&record);
    Vertex {
        position: Vector::new(x, y, z),
        normal: Vector::new(normal_x, normal_y, normal_z),
        uv: [u, v],
        bones: to_u16s(&record[32..]),
        weight: record[36].min(100),
        is_edge_hidden: record[37] != 0,
    }
}

fn read_material<'a>(cursor: &mut Cursor<'a, '_>) -> Result<MaterialRecord<'a>> {
    let [r, g, b, a, power] = cursor.floats()?;
    let diffuse = ColorF::new(r, g, b, a);
    let mut color = || -> Result<_> {
        let [r, g, b] = cursor.floats()?;
        Ok(ColorF::new(r, g, b, 0.0))
    };
    let (specular, ambient) = (color()?, color()?);
    let toon = cursor.u8()?;
    let has_edge = cursor.u8()? != 0;
    // 原典が、PMDの材質に決めた太さ。
    let (outline_width, outline_dot_width) = if has_edge { (0.01, 1.1) } else { (0.0, 0.0) };
    Ok(MaterialRecord {
        material: Material {
            diffuse,
            ambient,
            specular,
            power,
            toon: MaterialToon {
                material_type: MaterialType::Toon2,
                outline_width,
                outline_dot_width,
                ..Default::default()
            },
            ..Default::default()
        },
        toon,
        face_num: to_usize(cursor.u32()?).div_ceil(3),
        texture: trim_name(cursor.take(20)?),
    })
}

/// 表情より後の部分から、トゥーンの画像の名前を読む。
///
/// 後から加わった部分なので、区切りのよい所で終わっているファイルもある。その後の物理演算の情報は読まない。
fn read_toons<'a>(
    cursor: &mut Cursor<'a, '_>,
    bone_num: usize,
    skin_num: usize,
) -> Result<Vec<&'a [u8]>> {
    if cursor.is_empty() {
        return Ok(Vec::new());
    }
    // 画面に並べる表情の番号。
    let num = usize::from(cursor.u8()?);
    cursor.take(num * 2)?;
    if cursor.is_empty() {
        return Ok(Vec::new());
    }
    // 画面に並べるボーンの、枠の名前と、枠ごとの番号。
    let group_num = usize::from(cursor.u8()?);
    cursor.take(group_num * 50)?;
    if cursor.is_empty() {
        return Ok(Vec::new());
    }
    let num = to_usize(cursor.u32()?);
    let _ = cursor.array::<3>(num)?;
    if cursor.is_empty() {
        return Ok(Vec::new());
    }
    let has_english = cursor.u8()? != 0;
    if has_english {
        // モデルの名前とコメント、ボーン、最初のものを除く表情、枠の名前。
        let skin_name_num = skin_num.saturating_sub(1);
        cursor.take(20 + 256 + (bone_num + skin_name_num) * 20 + group_num * 50)?;
    }
    if cursor.is_empty() {
        return Ok(Vec::new());
    }
    read_array(cursor, TOON_NUM, |cursor| Ok(trim_name(cursor.take(100)?)))
}

/// ボーンを、親の直後に子孫が続く順に並べた、ボーンの番号を返す。
///
/// 兄弟は、親より番号が大きいもの、小さいものの順で、それぞれ番号の順に並べる。
fn sort_bones(bones: &[Bone<'_>]) -> Result<Vec<usize>> {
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

/// モデルのテクスチャ。同じ画像は1つにまとめる。
#[derive(Default)]
struct Textures<'a> {
    textures: Vec<Texture>,
    numbers: HashMap<(&'a [u8], bool), usize>,
}

impl<'a> Textures<'a> {
    /// `file`の画像のテクスチャの番号を返す。`is_toon`は、トゥーンのグラデーションに使うか。
    fn add(&mut self, file: &'a [u8], is_toon: bool) -> Result<usize> {
        if let Some(&number) = self.numbers.get(&(file, is_toon)) {
            return Ok(number);
        }
        let name = decode_name(file)?;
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
        self.numbers.insert((file, is_toon), number);
        Ok(number)
    }
}

/// `*`で区切った2つの名前に分ける。
fn split_star(name: &[u8]) -> (&[u8], &[u8]) {
    // Shift_JISの2バイト文字の2バイト目は、`*`にならない。
    match name.iter().position(|&byte| byte == b'*') {
        Some(position) => (&name[..position], &name[position + 1..]),
        None => (name, &[]),
    }
}

/// ディフューズマップと、スフィアマップの名前に分ける。なければ空にする。
///
/// 名前は、`模様.bmp`、`映り込み.sph`、`模様.bmp*映り込み.sph`のどれかの形をしている。
fn split_texture_name(name: &[u8]) -> (&[u8], &[u8]) {
    let (first, second) = split_star(name);
    let extension = first.rsplit(|&byte| byte == b'.').next();
    let is_sphere = first.contains(&b'.')
        && extension.is_some_and(|extension| {
            extension.eq_ignore_ascii_case(b"sph") || extension.eq_ignore_ascii_case(b"spa")
        });
    if is_sphere {
        (&[], first)
    } else {
        (first, second)
    }
}

/// 材質に、画像を加える。
fn set_textures<'a>(
    record: &mut MaterialRecord<'a>,
    toons: &[&'a [u8]],
    textures: &mut Textures<'a>,
) -> Result<()> {
    let toon = (toons.get(usize::from(record.toon)))
        .filter(|_| record.toon != NO_TOON)
        .map(|name| split_star(name).0)
        .filter(|name| !name.is_empty())
        .unwrap_or(DEFAULT_TOON);
    let material = &mut record.material;
    material.toon.diffuse_grad_texture = GradTexture::Texture(textures.add(toon, true)?);
    let (diffuse, sphere) = split_texture_name(record.texture);
    if !diffuse.is_empty() {
        material.diffuse_layers.push(MaterialLayer {
            texture: Some(textures.add(diffuse, false)?),
            blend_type: LayerBlendType::Translucent,
        });
    }
    if !sphere.is_empty() {
        material.toon.sphere_map_texture = Some(textures.add(sphere, false)?);
        // 名前が`spa`で終わるものは加算、`sph`で終わるものは乗算。
        if sphere.ends_with(b"a") || sphere.ends_with(b"A") {
            material.toon.sphere_map_blend_type = MaterialBlendType::Additive;
        }
    }
    Ok(())
}

/// 面ごとの材質の番号。材質は、面の並びの先頭から順に、`face_num`個ずつ使う。
fn face_materials(materials: &[MaterialRecord<'_>], face_num: usize) -> Result<Vec<usize>> {
    let mut numbers = Vec::with_capacity(face_num);
    for (number, record) in materials.iter().enumerate() {
        if record.face_num > face_num - numbers.len() {
            return Err(ModelError::corrupted("材質が使う面がありません"));
        }
        numbers.resize(numbers.len() + record.face_num, number);
    }
    // どの材質にも割り当てられていない面は、最初に使う材質にする。
    let first = numbers.first().copied().unwrap_or(0);
    numbers.resize(face_num, first);
    Ok(numbers)
}

impl Pmd<'_> {
    /// `vertices`番の頂点と、その並びでの番号で表した面から、メッシュを作る。
    ///
    /// `frames`は、ボーンのフレームの番号。
    fn mesh(&self, vertices: &[usize], faces: Vec<SourceFace>, frames: &[usize]) -> SourceMesh {
        let mut is_used = vec![false; self.bones.len()];
        let weights = |vertex: &Vertex| {
            let [first, second] = vertex.bones.map(usize::from);
            let weight = f32::from(vertex.weight) / 100.0;
            let weights = if first == second {
                [(first, 1.0), (second, 0.0)]
            } else {
                [(first, weight), (second, 1.0 - weight)]
            };
            weights
                .into_iter()
                .filter(|&(bone, weight)| bone < self.bones.len() && weight > 0.0)
        };
        for &vertex in vertices {
            for (bone, _) in weights(&self.vertices[vertex]) {
                is_used[bone] = true;
            }
        }
        // このメッシュが使うボーンだけを、番号の順に並べる。
        let mut numbers = vec![0; self.bones.len()];
        let mut bones = Vec::new();
        for (index, bone) in self.bones.iter().enumerate() {
            if is_used[index] {
                numbers[index] = bones.len();
                let Vector { x, y, z } = bone.position;
                bones.push(SkinBone {
                    frame: frames[index],
                    model_local_matrix: Matrix::translation(Vector::new(-x, -y, -z)),
                });
            }
        }
        let vertices = || vertices.iter().map(|&vertex| &self.vertices[vertex]);
        SourceMesh {
            positions: vertices()
                .map(|vertex| SourcePosition {
                    position: vertex.position,
                    toon_outline_scale: if vertex.is_edge_hidden { 0.0 } else { 1.0 },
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

    /// モデルの形を表すメッシュを作る。表情があれば、表情で動く面を、2つ目のメッシュに分ける。
    fn meshes(&self, materials: &[usize], frames: &[usize]) -> Result<Vec<SourceMesh>> {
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
        let faces = || self.faces.iter().copied().zip(materials.iter().copied());
        // 面が使わない材質を除き、材質の順にする。
        let mut used_materials = materials.to_vec();
        used_materials.sort_unstable();
        used_materials.dedup();
        let all: Vec<_> = (0..self.vertices.len()).collect();
        let (base, skins) = match &self.skins[..] {
            [base, skins @ ..] if !base.vertices.is_empty() && !skins.is_empty() => (base, skins),
            _ => {
                let faces = faces().map(|(vertices, material)| face(vertices, material));
                let mut mesh = self.mesh(&all, faces.collect(), frames);
                mesh.materials = used_materials;
                return Ok(vec![mesh]);
            }
        };

        // 表情で動く頂点を先頭に、同じ面のほかの頂点を後ろに並べる。
        let mut vertices: Vec<_> = base.vertices.iter().map(|&(vertex, _)| vertex).collect();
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
        let mut skin_mesh = self.mesh(&vertices, moved, frames);
        skin_mesh.shapes = skins
            .iter()
            .map(|skin| {
                let vertices = skin.vertices.iter().map(|&(index, offset)| {
                    // 最初の表情の位置が、モデルの頂点と違えば、その差も加える。
                    let (vertex, base_position) = base.vertices[index];
                    SourceShapeVertex {
                        position_index: index,
                        position: base_position - self.vertices[vertex].position + offset,
                        normal: Vector::default(),
                    }
                });
                Ok(SourceShape {
                    name: decode_name(skin.name)?,
                    vertices: vertices.collect(),
                })
            })
            .collect::<Result<_>>()?;
        let fixed = fixed
            .into_iter()
            .map(|(vertices, material)| face(vertices, material));
        let mut mesh = self.mesh(&all, fixed.collect(), frames);
        mesh.materials = used_materials;
        Ok(vec![mesh, skin_mesh])
    }

    /// IKを、計算する順に並べる。
    ///
    /// 先端のボーンの番号の順で、同じ番号なら、ファイルで後のものが先になる。
    fn iks(&self, frames: &[usize]) -> Vec<Ik> {
        let mut iks: Vec<_> = self.iks.iter().rev().collect();
        iks.sort_by_key(|ik| ik.chain.first().copied());
        iks.into_iter()
            .map(|ik| Ik {
                goal: frames[ik.goal],
                target: frames[ik.target],
                iterations: ik.iterations,
                limit_angle: ik.limit_angle,
                chain: ik.chain.iter().map(|&bone| frames[bone]).collect(),
            })
            .collect()
    }
}

/// PMDファイルの内容から、モデルを作ります。`name`はモデルの名前です。
///
/// フレームは、メッシュを持つ「Mesh」の後に、ボーンが続きます。表情は、「Mesh」のシェイプになります。
/// ファイルに記録された、物理演算の情報は読みません。
///
/// `motions`の内容を、順に「Anim000」、「Anim001」という名前のアニメーションにします。ボーンと表情は、名前で対応を決めます。
/// モデルにないボーンと表情の動きは使いません。カメラの動きは、[`load_vmd`](super::load_vmd)と同じ形で、
/// アニメーションと同じ番号のフレーム「Camera000」に付けます。
///
/// `motions`にIKの目標の動きがあれば、IKで動くボーンの回転を計算して、アニメーションに記録します。
/// [`LoadModelOptions::ignore_ik`]で省けます。
///
/// # Errors
///
/// - PMDファイルでないとき: [`ModelError::UnknownFormat`]
/// - 途中で終わっているときや、番号の表す要素がないときや、`motions`がVMDファイルでないとき: [`ModelError::Corrupted`]
/// - バージョンが1.0でないとき: [`ModelError::Unsupported`]
/// - 頂点、アニメーションのキー、IKの計算が多すぎるとき: [`ModelError::TooLarge`]
/// - メモリが足りないとき: [`ModelError::OutOfMemory`]
pub fn load_pmd(
    file_image: &[u8],
    name: &str,
    motions: &[VmdMotion],
    options: &LoadModelOptions,
) -> Result<ModelData> {
    let mut pmd = Pmd::parse(file_image)?;
    let mut textures = Textures::default();
    for record in &mut pmd.materials {
        set_textures(record, &pmd.toons, &mut textures)?;
    }
    let order = sort_bones(&pmd.bones)?;
    // ボーンの番号から引く、フレームの番号。0番は、メッシュのフレーム。
    let mut frames = vec![0; order.len()];
    for (frame, &bone) in (1..).zip(&order) {
        frames[bone] = frame;
    }

    let mut materials: Vec<_> = (pmd.materials.iter().enumerate())
        .map(|(index, record)| Material {
            name: format!("Mat_{index}"),
            ..record.material.clone()
        })
        .collect();
    if materials.is_empty() && !pmd.faces.is_empty() {
        materials.push(Material {
            name: "NoMaterial".to_owned(),
            ..Default::default()
        });
    }
    let face_materials = face_materials(&pmd.materials, pmd.faces.len())?;
    let mut model = SourceModel {
        name: name.to_owned(),
        material_number_order_draw: true,
        double_sided_translucent: true,
        frames: vec![SourceFrame {
            name: "Mesh".to_owned(),
            meshes: pmd.meshes(&face_materials, &frames)?,
            ..Default::default()
        }],
        materials,
        textures: textures.textures,
        ..Default::default()
    };
    for &index in &order {
        let bone = &pmd.bones[index];
        let origin = bone.parent.map(|parent| pmd.bones[parent].position);
        model.frames.push(SourceFrame {
            name: decode_name(bone.name)?,
            parent: bone.parent.map(|parent| frames[parent]),
            translate: bone.position - origin.unwrap_or_default(),
            ..Default::default()
        });
    }

    if !motions.is_empty() {
        let iks = if options.ignore_ik {
            Vec::new()
        } else {
            pmd.iks(&frames)
        };
        let bones = order
            .iter()
            .map(|&bone| (pmd.bones[bone].name, frames[bone]));
        let shapes = pmd.skins.iter().skip(1).map(|skin| skin.name);
        let shape_num = model.frames[0]
            .meshes
            .last()
            .map_or(0, |mesh| mesh.shapes.len());
        let target = MotionTarget {
            bones: NameTable::new(bones),
            shapes: NameTable::new(shapes.zip(0..shape_num)),
            ik: IkRig::new(&model.frames, iks),
            steps: steps_of(options.pmd_pmx_animation_fps_mode),
        };
        let mut budget = KeyBudget::default();
        for motion in motions {
            let is_loop = motion.is_loop;
            let motion = Motion::parse(&motion.file_image).map_err(|error| match error {
                ModelError::UnknownFormat => {
                    ModelError::corrupted("アニメーションのファイルが、VMDの形式ではありません")
                }
                error => error,
            })?;
            target.add_motion(&mut model, &motion, is_loop, &mut budget)?;
        }
    }
    model.build(options)
}
