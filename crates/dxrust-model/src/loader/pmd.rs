//! PMDファイル。MMDの最初のモデルの形式。

use dxrust_core::{ColorF, math::Vector};

use super::{
    Result,
    decode_name,
    mmd::{
        Bone,
        Geometry,
        Skeleton,
        Vertex,
        VmdMotion,
        add_missing_material,
        add_motions,
        check_index,
        face_materials,
        read_array,
    },
    mmd_ik::{Ik, Limit, PoseStep, PoseSteps},
    mmd_physics::{BodyRecord, physics, read_joint},
    textures::Textures,
    trim_name,
    vmd::NameTable,
};
use crate::{
    GradTexture,
    Joint,
    LayerBlendType,
    LoadModelOptions,
    Material,
    MaterialBlendType,
    MaterialLayer,
    MaterialToon,
    MaterialType,
    ModelData,
    ModelError,
    SourceModel,
    SourceShape,
    SourceShapeVertex,
    UsePhysicsMode,
    mv1::reader::{Cursor, File, to_floats, to_u16s, to_usize, to_vector},
};

pub const MAGIC: &[u8] = b"Pmd";

/// 番号の欄で、対象がないことを表す値。
const NO_INDEX: u16 = 0xffff;
const TOON_NUM: usize = 10;
/// トゥーンの画像が決まらない材質で使う画像。
const DEFAULT_TOON: &[u8] = b"toon0.bmp";

struct MaterialRecord<'a> {
    material: Material,
    toon: u8,
    face_num: usize,
    /// ディフューズマップとスフィアマップのファイルの名前。
    texture: &'a [u8],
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
    bones: Vec<Bone>,
    /// `bones`の、Shift_JISの名前。
    bone_names: Vec<&'a [u8]>,
    iks: Vec<IkRecord>,
    skins: Vec<Skin<'a>>,
    /// トゥーンの画像のファイルの名前。古いファイルにはない。
    toons: Vec<&'a [u8]>,
    bodies: Vec<BodyRecord>,
    joints: Vec<Joint>,
}

impl<'a> Pmd<'a> {
    /// `has_physics`が`false`なら、剛体とジョイントを読まない。
    fn parse(file_image: &'a [u8], has_physics: bool) -> Result<Self> {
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
        let mut bone_names = Vec::new();
        let bones = read_array(&mut cursor, bone_num, |cursor| {
            let name = trim_name(cursor.take(20)?);
            bone_names.push(name);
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
                name: decode_name(name)?,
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
        let toons = read_toons(&mut cursor, bone_num, skin_num)?;
        let (mut bodies, mut joints) = (Vec::new(), Vec::new());
        if has_physics {
            bodies = read_bodies(&mut cursor, bone_num)?;
            joints = read_joints(&mut cursor, bodies.len())?;
        }
        Ok(Self {
            vertices,
            faces,
            materials,
            toons,
            bodies,
            joints,
            bones,
            bone_names,
            iks,
            skins,
        })
    }
}

fn read_vertex(record: [u8; 38]) -> Vertex {
    let [x, y, z, normal_x, normal_y, normal_z, u, v] = to_floats(&record);
    let [first, second] = to_u16s(&record[32..]).map(usize::from);
    let weight = f32::from(record[36]) / 100.0;
    let weights = if first == second {
        [(first, 1.0), (second, 0.0)]
    } else {
        // 強さが100を超えると、2つ目は負になり、使われない。
        [(first, weight), (second, 1.0 - weight)]
    };
    let [first, second] = weights;
    let is_edge_hidden = record[37] != 0;
    Vertex {
        position: Vector::new(x, y, z),
        normal: Vector::new(normal_x, normal_y, normal_z),
        uv: [u, v],
        weights: [first, second, (0, 0.0), (0, 0.0)],
        toon_outline_scale: if is_edge_hidden { 0.0 } else { 1.0 },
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
/// 後から加わった部分なので、区切りのよい所で終わっているファイルもある。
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

/// 物理演算の情報の個数を読む。ファイルが終わっているときと、情報がない印のときは、0を返す。
fn read_physics_count(cursor: &mut Cursor<'_, '_>) -> Result<usize> {
    if cursor.is_empty() {
        return Ok(0);
    }
    Ok(match cursor.u32()? {
        0xfdfd_fdfd => 0,
        count => to_usize(count),
    })
}

/// トゥーンの画像の名前より後から、剛体を読む。
fn read_bodies(cursor: &mut Cursor<'_, '_>, bone_num: usize) -> Result<Vec<BodyRecord>> {
    let body_num = read_physics_count(cursor)?;
    read_array(cursor, body_num, |cursor| {
        let name = decode_name(trim_name(cursor.take(20)?))?;
        let bone = match cursor.u16()? {
            NO_INDEX => None,
            bone => Some(check_index(
                bone.into(),
                bone_num,
                "剛体のボーンがありません",
            )?),
        };
        BodyRecord::read(cursor, name, bone)
    })
}

/// 剛体より後から、ジョイントを読む。
fn read_joints(cursor: &mut Cursor<'_, '_>, body_num: usize) -> Result<Vec<Joint>> {
    let joint_num = read_physics_count(cursor)?;
    read_array(cursor, joint_num, |cursor| {
        let name = decode_name(trim_name(cursor.take(20)?))?;
        let mut body = || {
            let index = to_usize(cursor.u32()?);
            check_index(index, body_num, "ジョイントの剛体がありません").map(Some)
        };
        let bodies = [body()?, body()?];
        read_joint(cursor, name, bodies)
    })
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
fn set_textures(
    record: &mut MaterialRecord<'_>,
    toons: &[&[u8]],
    textures: &mut Textures,
) -> Result<()> {
    // 画像を選んでいない材質の番号は255なので、一覧にない。
    let toon = (toons.get(usize::from(record.toon)))
        .map(|name| split_star(name).0)
        .filter(|name| !name.is_empty())
        .unwrap_or(DEFAULT_TOON);
    let material = &mut record.material;
    material.toon.diffuse_grad_texture =
        GradTexture::Texture(textures.add(decode_name(toon)?, true));
    let (diffuse, sphere) = split_texture_name(record.texture);
    if !diffuse.is_empty() {
        material.diffuse_layers.push(MaterialLayer {
            texture: Some(textures.add(decode_name(diffuse)?, false)),
            blend_type: LayerBlendType::Translucent,
        });
    }
    if !sphere.is_empty() {
        material.toon.sphere_map_texture = Some(textures.add(decode_name(sphere)?, false));
        // 名前が`spa`で終わるものは加算、`sph`で終わるものは乗算。
        if sphere.ends_with(b"a") || sphere.ends_with(b"A") {
            material.toon.sphere_map_blend_type = MaterialBlendType::Additive;
        }
    }
    Ok(())
}

impl Pmd<'_> {
    /// 表情で動く頂点の番号と、表情のシェイプを返す。
    fn shapes(&self) -> Result<(Vec<usize>, Vec<SourceShape>)> {
        let (base, skins) = match &self.skins[..] {
            [base, skins @ ..] if !base.vertices.is_empty() => (base, skins),
            _ => return Ok(Default::default()),
        };
        let shapes = skins.iter().map(|skin| {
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
        });
        Ok((
            base.vertices.iter().map(|&(vertex, _)| vertex).collect(),
            shapes.collect::<Result<_>>()?,
        ))
    }

    /// IKを、計算する順に並べる。
    ///
    /// 先端のボーンの番号の順で、同じ番号なら、ファイルで後のものが先になる。
    fn pose_steps(&self, skeleton: &Skeleton) -> PoseSteps {
        let frames = &skeleton.frames;
        let mut iks: Vec<_> = self.iks.iter().rev().collect();
        iks.sort_by_key(|ik| ik.chain.first().copied());
        let steps = (iks.into_iter())
            .map(|ik| {
                let links = ik.chain.iter().map(|&bone| {
                    let is_knee = skeleton.bones[bone].name.contains("ひざ");
                    let limit = if is_knee { Limit::Knee } else { Limit::None };
                    (frames[bone], limit)
                });
                PoseStep::Ik(Ik {
                    goal: frames[ik.goal],
                    target: frames[ik.target],
                    iterations: ik.iterations.into(),
                    limit_angle: ik.limit_angle.into(),
                    chain: links.collect(),
                })
            })
            .collect();
        PoseSteps {
            before_physics: steps,
            after_physics: Vec::new(),
        }
    }
}

/// PMDファイルの内容から、モデルを作ります。`name`はモデルの名前です。
///
/// フレームは、メッシュを持つ「Mesh」の後に、ボーンが続きます。表情は、「Mesh」のシェイプになります。
/// 物理演算の情報は、[`LoadModelOptions::use_physics_mode`]の設定に従って使います。
///
/// `motions`の内容を、順に「Anim000」、「Anim001」という名前のアニメーションにします。ボーンと表情は、名前で対応を決めます。
/// モデルにないボーンと表情の動きは使いません。カメラの動きは、[`load_vmd`](super::load_vmd)と同じ形で、
/// アニメーションと同じ番号のフレーム「Camera000」に付けます。
///
/// モデルにIKがあれば、`motions`のどの内容でも、IKで動くボーンの回転を計算して、アニメーションに記録します。
/// [`LoadModelOptions::ignore_ik`]で省けます。モデルに物理演算の情報があれば、剛体で動くボーンの位置と回転も
/// 計算して記録します。[`LoadModelOptions::use_physics_mode`]で省けます。
///
/// # Errors
///
/// - PMDファイルでないとき: [`ModelError::UnknownFormat`]
/// - 途中で終わっているときや、番号の表す要素がないときや、`motions`がVMDファイルでないとき: [`ModelError::Corrupted`]
/// - バージョンが1.0でないとき: [`ModelError::Unsupported`]
/// - 頂点、アニメーションのキー、剛体、IKの計算、物理演算の計算のどれかが多すぎるとき: [`ModelError::TooLarge`]
/// - メモリが足りないとき: [`ModelError::OutOfMemory`]
pub fn load_pmd(
    file_image: &[u8],
    name: &str,
    motions: &[VmdMotion],
    options: &LoadModelOptions,
) -> Result<ModelData> {
    let mut pmd = Pmd::parse(
        file_image,
        options.use_physics_mode != UsePhysicsMode::Disable,
    )?;
    let mut textures = Textures::default();
    for record in &mut pmd.materials {
        set_textures(record, &pmd.toons, &mut textures)?;
    }
    let mut materials: Vec<_> = (pmd.materials.iter().enumerate())
        .map(|(index, record)| Material {
            name: format!("Mat_{index}"),
            ..record.material.clone()
        })
        .collect();
    add_missing_material(&mut materials, pmd.faces.len());
    let face_nums = pmd.materials.iter().map(|record| record.face_num);
    let face_materials = face_materials(face_nums, pmd.faces.len())?;
    let skeleton = Skeleton::new(std::mem::take(&mut pmd.bones))?;
    let geometry = Geometry {
        vertices: &pmd.vertices,
        faces: &pmd.faces,
        materials: &face_materials,
        skeleton: &skeleton,
    };
    let (moved_vertices, shapes) = pmd.shapes()?;
    let shape_num = shapes.len();
    let mut model = SourceModel {
        name: name.to_owned(),
        material_number_order_draw: true,
        double_sided_materials: (materials.iter().enumerate())
            .filter(|(_, material)| material.diffuse.a < 1.0)
            .map(|(index, _)| index)
            .collect(),
        frames: skeleton.source_frames(geometry.meshes(moved_vertices, shapes)),
        materials,
        textures: textures.textures,
        ..Default::default()
    };

    let physics = physics(
        std::mem::take(&mut pmd.bodies),
        std::mem::take(&mut pmd.joints),
        false,
        &skeleton,
        options,
    )?;
    if !motions.is_empty() {
        let bone_names: Vec<_> = pmd.bone_names.iter().copied().map(Some).collect();
        let shape_names = pmd.skins.iter().skip(1).map(|skin| skin.name);
        let steps = if options.ignore_ik {
            PoseSteps::default()
        } else {
            pmd.pose_steps(&skeleton)
        };
        add_motions(
            &mut model,
            motions,
            skeleton.name_table(&bone_names),
            NameTable::new(shape_names.zip(0..shape_num)),
            steps,
            physics.as_ref(),
            options,
        )?;
    }
    if options.use_physics_mode == UsePhysicsMode::RealTime {
        model.physics = physics;
    }
    model.build(options)
}
