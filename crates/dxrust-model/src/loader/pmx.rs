//! PMXファイル。PMDを拡張した形式。

use dxrust_core::{CharCodeFormat, ColorF, math::Vector};

use super::{
    Result,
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
    mmd_ik::{Append, Ik, Limit, PoseStep, PoseSteps},
    mmd_physics::{BodyRecord, physics, read_joint},
    textures::Textures,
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
    mv1::reader::{Cursor, File, to_usize},
};

pub const MAGIC: &[u8] = b"PMX ";

/// 番号を記録する大きさ。
#[derive(Debug, Clone, Copy)]
enum IndexSize {
    One,
    Two,
    Four,
}

impl IndexSize {
    fn new(size: u8) -> Result<Self> {
        match size {
            1 => Ok(Self::One),
            2 => Ok(Self::Two),
            4 => Ok(Self::Four),
            _ => Err(ModelError::corrupted("番号の大きさが正しくありません")),
        }
    }

    fn bytes(self) -> usize {
        match self {
            Self::One => 1,
            Self::Two => 2,
            Self::Four => 4,
        }
    }

    /// 頂点の番号を読む。2バイト以下でも、負の値はない。
    fn read_vertex(self, cursor: &mut Cursor<'_, '_>) -> Result<usize> {
        Ok(match self {
            Self::One => cursor.u8()?.into(),
            Self::Two => cursor.u16()?.into(),
            Self::Four => to_usize(cursor.u32()?),
        })
    }

    /// 頂点のほかの番号を読む。負の値は、対象がないことを表す。
    fn read(self, cursor: &mut Cursor<'_, '_>) -> Result<Option<usize>> {
        let index = match self {
            Self::One => cursor.u8()?.cast_signed().into(),
            Self::Two => cursor.u16()?.cast_signed().into(),
            Self::Four => cursor.u32()?.cast_signed(),
        };
        Ok(usize::try_from(index).ok())
    }

    /// `num`個までの要素の番号を読む。
    fn read_checked(
        self,
        cursor: &mut Cursor<'_, '_>,
        num: usize,
        reason: &'static str,
    ) -> Result<Option<usize>> {
        let index = self.read(cursor)?;
        index
            .map(|index| check_index(index, num, reason))
            .transpose()
    }
}

/// ファイルの内容の記録の仕方。
struct Header {
    is_utf8: bool,
    /// 頂点に追加されたテクスチャ座標の組の数。
    extra_uv_num: usize,
    vertex_index: IndexSize,
    texture_index: IndexSize,
    material_index: IndexSize,
    bone_index: IndexSize,
    morph_index: IndexSize,
    body_index: IndexSize,
}

struct MaterialRecord {
    material: Material,
    is_double_sided: bool,
    face_num: usize,
    texture: Option<usize>,
    sphere: Option<usize>,
    sphere_blend_type: MaterialBlendType,
    toon: Toon,
}

enum Toon {
    /// ファイルに記録された画像の番号。
    Texture(Option<usize>),
    /// どのモデルでも共通の画像の番号。
    Shared(u8),
}

/// ボーンの姿勢の決め方。番号は、ボーンの番号。
struct BoneRule {
    /// 物理演算の後で計算するか。
    after_physics: bool,
    /// 変形階層。小さいものから計算する。
    layer: i32,
    append: Option<Append>,
    ik: Option<Ik>,
}

struct VertexMorph {
    name: String,
    offsets: Vec<(usize, Vector)>,
}

/// PMXファイルの内容。
struct Pmx {
    vertices: Vec<Vertex>,
    faces: Vec<[usize; 3]>,
    textures: Vec<String>,
    materials: Vec<MaterialRecord>,
    bones: Vec<Bone>,
    /// `bones`と同じ順に並ぶ。
    rules: Vec<BoneRule>,
    morphs: Vec<VertexMorph>,
    bodies: Vec<BodyRecord>,
    joints: Vec<Joint>,
}

impl Header {
    /// 先頭から、頂点の前までを読む。
    fn read(cursor: &mut Cursor<'_, '_>) -> Result<Self> {
        cursor.take(MAGIC.len())?;
        if cursor.f32()? != 2.0 {
            return Err(ModelError::Unsupported {
                reason: "バージョンが2.0でないPMXファイル",
            });
        }
        let size = usize::from(cursor.u8()?);
        // 後ろに加わった項目は使わない。
        let Some(
            &[
                encoding,
                extra_uv_num,
                vertex,
                texture,
                material,
                bone,
                morph,
                rigid_body,
            ],
        ) = cursor.take(size)?.first_chunk()
        else {
            return Err(ModelError::corrupted("PMXのヘッダーが小さすぎます"));
        };
        let is_utf8 = match encoding {
            0 => false,
            1 => true,
            _ => return Err(ModelError::corrupted("文字コードの指定が正しくありません")),
        };
        if extra_uv_num > 4 {
            return Err(ModelError::corrupted(
                "追加のテクスチャ座標の数が正しくありません",
            ));
        }
        let header = Self {
            is_utf8,
            extra_uv_num: extra_uv_num.into(),
            vertex_index: IndexSize::new(vertex)?,
            texture_index: IndexSize::new(texture)?,
            material_index: IndexSize::new(material)?,
            bone_index: IndexSize::new(bone)?,
            morph_index: IndexSize::new(morph)?,
            body_index: IndexSize::new(rigid_body)?,
        };
        // モデルの名前とコメントの、日本語と英語。
        for _ in 0..4 {
            skip_text(cursor)?;
        }
        Ok(header)
    }

    /// ヌル文字の前までの文字列を読む。
    fn read_text(&self, cursor: &mut Cursor<'_, '_>) -> Result<String> {
        let size = to_usize(cursor.u32()?);
        let bytes = cursor.take(size)?;
        let mut text = if self.is_utf8 {
            String::from_utf8_lossy(bytes).into_owned()
        } else {
            let units = bytes.as_chunks().0.iter().copied().map(u16::from_le_bytes);
            char::decode_utf16(units)
                .map(|character| character.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect()
        };
        if let Some(end) = text.find('\0') {
            text.truncate(end);
        }
        Ok(text)
    }

    /// 日本語の名前を読む。空なら、英語の名前を返す。
    fn read_name(&self, cursor: &mut Cursor<'_, '_>) -> Result<String> {
        let name = self.read_text(cursor)?;
        if name.is_empty() {
            self.read_text(cursor)
        } else {
            skip_text(cursor)?;
            Ok(name)
        }
    }

    fn read_vertex(&self, cursor: &mut Cursor<'_, '_>) -> Result<Vertex> {
        let position = cursor.vector()?;
        let normal = cursor.vector()?;
        let uv = cursor.floats()?;
        cursor.take(self.extra_uv_num * 16)?;
        let weight_type = cursor.u8()?;
        let bone_num = match weight_type {
            0 => 1,
            1 | 3 => 2,
            2 => 4,
            _ => {
                return Err(ModelError::corrupted("頂点の変形方式が正しくありません"));
            }
        };
        let mut weights = [(0, 0.0); 4];
        for (bone, _) in &mut weights[..bone_num] {
            // ないボーンの番号は、メッシュを作るときに除く。
            *bone = self.bone_index.read(cursor)?.unwrap_or(usize::MAX);
        }
        match bone_num {
            1 => weights[0].1 = 1.0,
            2 => {
                let weight = cursor.f32()?;
                weights[0].1 = weight;
                weights[1].1 = 1.0 - weight;
            }
            _ => {
                for ((_, weight), value) in weights.iter_mut().zip(cursor.floats::<4>()?) {
                    *weight = value;
                }
            }
        }
        if weight_type == 3 {
            // SDEFの、回転の中心を補正する3つの位置。BDEF2として扱う。
            cursor.take(36)?;
        }
        Ok(Vertex {
            position,
            normal,
            uv,
            weights,
            toon_outline_scale: cursor.f32()?,
        })
    }

    fn read_material(
        &self,
        cursor: &mut Cursor<'_, '_>,
        texture_num: usize,
    ) -> Result<MaterialRecord> {
        let texture = |cursor: &mut Cursor<'_, '_>| {
            self.texture_index
                .read_checked(cursor, texture_num, "材質のテクスチャがありません")
        };
        let name = self.read_name(cursor)?;
        let [r, g, b, a] = cursor.floats()?;
        let diffuse = ColorF::new(r, g, b, a);
        let [r, g, b, power] = cursor.floats()?;
        let specular = ColorF::new(r, g, b, 0.0);
        let [r, g, b] = cursor.floats()?;
        let ambient = ColorF::new(r, g, b, 0.0);
        let flags = cursor.u8()?;
        let [r, g, b, a, edge_size] = cursor.floats()?;
        let outline_color = ColorF::new(r, g, b, a);
        let outline_dot_width = if flags & 0x10 != 0 { edge_size } else { 0.0 };
        let diffuse_texture = texture(cursor)?;
        let sphere = texture(cursor)?;
        let sphere_blend_type = match cursor.u8()? {
            1 => MaterialBlendType::Modulate,
            2 => MaterialBlendType::Additive,
            // 使わない指定と、追加のテクスチャ座標で重ねる指定。
            _ => MaterialBlendType::None,
        };
        let toon = if cursor.u8()? == 0 {
            Toon::Texture(texture(cursor)?)
        } else {
            Toon::Shared(cursor.u8()?)
        };
        // メモ。
        skip_text(cursor)?;
        Ok(MaterialRecord {
            material: Material {
                name,
                diffuse,
                ambient,
                specular,
                power,
                toon: MaterialToon {
                    material_type: MaterialType::Toon2,
                    outline_width: outline_dot_width / 100.0,
                    outline_dot_width,
                    outline_color,
                    ..Default::default()
                },
                ..Default::default()
            },
            is_double_sided: flags & 0x01 != 0,
            texture: diffuse_texture,
            sphere,
            sphere_blend_type,
            toon,
            face_num: to_usize(cursor.u32()?).div_ceil(3),
        })
    }

    /// `index`番のボーンを読む。
    fn read_bone(
        &self,
        cursor: &mut Cursor<'_, '_>,
        index: usize,
        bone_num: usize,
    ) -> Result<(Bone, BoneRule)> {
        let name = self.read_name(cursor)?;
        let position = cursor.vector()?;
        let bone_index = |cursor: &mut Cursor<'_, '_>, reason| {
            self.bone_index.read_checked(cursor, bone_num, reason)
        };
        let parent = bone_index(cursor, "親のボーンがありません")?;
        let layer = cursor.u32()?.cast_signed();
        let flags = cursor.u16()?;
        let has = |flag: u16| flags & flag != 0;
        // 先端の位置。
        if has(0x0001) {
            cursor.take(self.bone_index.bytes())?;
        } else {
            cursor.take(12)?;
        }
        let (rotates, translates) = (has(0x0100), has(0x0200));
        let append = if rotates || translates {
            let source = bone_index(cursor, "付与の元のボーンがありません")?;
            let ratio = cursor.f32()?.into();
            source.map(|source| Append {
                frame: index,
                source,
                ratio,
                rotates,
                translates,
            })
        } else {
            None
        };
        // 編集するときにだけ使う、固定する軸とローカル軸。
        if has(0x0400) {
            cursor.take(12)?;
        }
        if has(0x0800) {
            cursor.take(24)?;
        }
        // 別のモデルのボーンに付ける指定。
        if has(0x2000) {
            cursor.take(4)?;
        }
        let ik = if has(0x0020) {
            self.read_ik(cursor, index, bone_num)?
        } else {
            None
        };
        Ok((
            Bone {
                name,
                parent,
                position,
            },
            BoneRule {
                after_physics: has(0x1000),
                layer,
                append,
                ik,
            },
        ))
    }

    /// `goal`番のボーンを目標とするIKを読む。先端のボーンがなければ`None`を返す。
    fn read_ik(
        &self,
        cursor: &mut Cursor<'_, '_>,
        goal: usize,
        bone_num: usize,
    ) -> Result<Option<Ik>> {
        const REASON: &str = "IKのボーンがありません";
        let target = self.bone_index.read_checked(cursor, bone_num, REASON)?;
        // 負の回数では、繰り返さない。
        let iterations = cursor.u32()?.cast_signed().max(0).cast_unsigned();
        let limit_angle: f64 = cursor.f32()?.into();
        let link_num = to_usize(cursor.u32()?);
        let chain = read_array(cursor, link_num, |cursor| {
            let bone = self.bone_index.read_checked(cursor, bone_num, REASON)?;
            let limit = if cursor.u8()? == 1 {
                let mut angles = || Ok(cursor.floats()?.map(f64::from));
                Limit::Angles {
                    min: angles()?,
                    max: angles()?,
                }
            } else {
                Limit::None
            };
            Ok((bone.ok_or(ModelError::corrupted(REASON))?, limit))
        })?;
        Ok(target.map(|target| Ik {
            goal,
            target,
            iterations,
            // PMXの角度は、PMDの値の4倍で、1回に回転する角度そのもの。
            limit_angle: limit_angle / 4.0,
            chain,
        }))
    }

    /// モーフを読む。頂点を動かすモーフでなければ、読み飛ばして`None`を返す。
    fn read_morph(
        &self,
        cursor: &mut Cursor<'_, '_>,
        vertex_num: usize,
    ) -> Result<Option<VertexMorph>> {
        let name = self.read_name(cursor)?;
        // 操作パネルでの分類。
        cursor.take(1)?;
        let morph_type = cursor.u8()?;
        let num = to_usize(cursor.u32()?);
        // 1つの要素の大きさ。
        let size = match morph_type {
            1 => {
                let offsets = read_array(cursor, num, |cursor| {
                    let vertex = self.vertex_index.read_vertex(cursor)?;
                    let vertex = check_index(vertex, vertex_num, "モーフの頂点がありません")?;
                    Ok((vertex, cursor.vector()?))
                })?;
                return Ok(Some(VertexMorph { name, offsets }));
            }
            // 複数のモーフをまとめるもの。番号と強さ。
            0 => self.morph_index.bytes() + 4,
            // ボーン。番号、移動、回転。
            2 => self.bone_index.bytes() + 28,
            // テクスチャ座標と、追加のテクスチャ座標。
            3..=7 => self.vertex_index.bytes() + 16,
            // 材質。番号、計算の方法、28個の値。
            8 => self.material_index.bytes() + 1 + 28 * 4,
            _ => return Err(ModelError::corrupted("モーフの種類が正しくありません")),
        };
        // 掛け算があふれる個数なら、データの終わりを超える。
        cursor.take(num.saturating_mul(size))?;
        Ok(None)
    }
}

impl Header {
    /// 画面に並べるボーンとモーフの枠を読み飛ばす。
    fn skip_display_frame(&self, cursor: &mut Cursor<'_, '_>) -> Result<()> {
        // 日本語と英語の名前と、特別な枠かの印。
        skip_text(cursor)?;
        skip_text(cursor)?;
        cursor.take(1)?;
        let num = to_usize(cursor.u32()?);
        for _ in 0..num {
            let size = match cursor.u8()? {
                0 => self.bone_index,
                1 => self.morph_index,
                _ => {
                    return Err(ModelError::corrupted(
                        "表示枠の要素の種類が正しくありません",
                    ));
                }
            };
            cursor.take(size.bytes())?;
        }
        Ok(())
    }

    fn read_body(&self, cursor: &mut Cursor<'_, '_>, bone_num: usize) -> Result<BodyRecord> {
        let name = self.read_name(cursor)?;
        let bone = (self.bone_index).read_checked(cursor, bone_num, "剛体のボーンがありません")?;
        BodyRecord::read(cursor, name, bone)
    }

    fn read_joint(&self, cursor: &mut Cursor<'_, '_>, body_num: usize) -> Result<Joint> {
        let name = self.read_name(cursor)?;
        // 種類。バージョン2.0では、ばね付きの6自由度だけ。
        if cursor.u8()? != 0 {
            return Err(ModelError::corrupted("ジョイントの種類が正しくありません"));
        }
        let mut body =
            || (self.body_index).read_checked(cursor, body_num, "ジョイントの剛体がありません");
        let bodies = [body()?, body()?];
        read_joint(cursor, name, bodies)
    }
}

fn skip_text(cursor: &mut Cursor<'_, '_>) -> Result<()> {
    let size = to_usize(cursor.u32()?);
    cursor.take(size)?;
    Ok(())
}

impl Pmx {
    /// `has_physics`が`false`なら、剛体とジョイントを読まない。
    fn parse(file_image: &[u8], has_physics: bool) -> Result<Self> {
        if !file_image.starts_with(MAGIC) {
            return Err(ModelError::UnknownFormat);
        }
        let file = File::new(file_image);
        let mut cursor = file.cursor(0)?;
        let cursor = &mut cursor;
        let header = Header::read(cursor)?;

        let vertex_num = to_usize(cursor.u32()?);
        let vertices = read_array(cursor, vertex_num, |cursor| header.read_vertex(cursor))?;
        let corner_num = to_usize(cursor.u32()?);
        let faces = read_array(cursor, corner_num / 3, |cursor| {
            let mut face = [0; 3];
            for vertex in &mut face {
                let index = header.vertex_index.read_vertex(cursor)?;
                *vertex = check_index(index, vertex_num, "面の頂点がありません")?;
            }
            Ok(face)
        })?;
        // 三角形にならない端数。
        cursor.take(corner_num % 3 * header.vertex_index.bytes())?;
        let texture_num = to_usize(cursor.u32()?);
        let textures = read_array(cursor, texture_num, |cursor| header.read_text(cursor))?;
        let material_num = to_usize(cursor.u32()?);
        let materials = read_array(cursor, material_num, |cursor| {
            header.read_material(cursor, texture_num)
        })?;
        let bone_num = to_usize(cursor.u32()?);
        let mut index = 0;
        let bones = read_array(cursor, bone_num, |cursor| {
            index += 1;
            header.read_bone(cursor, index - 1, bone_num)
        })?;
        let (bones, rules) = bones.into_iter().unzip();
        let morph_num = to_usize(cursor.u32()?);
        let mut morphs = Vec::new();
        for _ in 0..morph_num {
            morphs.extend(header.read_morph(cursor, vertex_num)?);
        }
        let (mut bodies, mut joints) = (Vec::new(), Vec::new());
        // 残りの部分がないファイルでは、物理演算をしない。
        if has_physics && !cursor.is_empty() {
            for _ in 0..cursor.u32()? {
                header.skip_display_frame(cursor)?;
            }
            let body_num = to_usize(cursor.u32()?);
            bodies = read_array(cursor, body_num, |cursor| {
                header.read_body(cursor, bone_num)
            })?;
            let joint_num = to_usize(cursor.u32()?);
            joints = read_array(cursor, joint_num, |cursor| {
                header.read_joint(cursor, body_num)
            })?;
        }
        Ok(Self {
            vertices,
            faces,
            textures,
            materials,
            bones,
            rules,
            morphs,
            bodies,
            joints,
        })
    }

    /// 材質と、材質が使うテクスチャを作る。
    fn materials(&self) -> (Vec<Material>, Textures) {
        let mut textures = Textures::default();
        // 画像の番号と用途から引く、テクスチャの番号。長い名前を材質ごとに調べ直さない。
        let mut numbers = vec![[None; 2]; self.textures.len()];
        let mut add = |textures: &mut Textures, index: Option<usize>, is_toon: bool| {
            let index = index.filter(|&index| !self.textures[index].is_empty())?;
            let number = &mut numbers[index][usize::from(is_toon)];
            Some(*number.get_or_insert_with(|| textures.add(self.textures[index].clone(), is_toon)))
        };
        let materials = (self.materials.iter().enumerate())
            .map(|(index, record)| {
                let mut material = record.material.clone();
                if material.name.is_empty() {
                    material.name = format!("Mat_{index}");
                }
                let toon = match record.toon {
                    Toon::Texture(texture) => add(&mut textures, texture, true),
                    Toon::Shared(number) => {
                        Some(textures.add(format!("toon{:02}.bmp", u32::from(number) + 1), true))
                    }
                };
                if let Some(toon) = toon {
                    material.toon.diffuse_grad_texture = GradTexture::Texture(toon);
                }
                let texture = add(&mut textures, record.texture, false);
                if texture.is_some() {
                    material.diffuse_layers.push(MaterialLayer {
                        texture,
                        blend_type: LayerBlendType::Translucent,
                    });
                }
                let sphere = add(&mut textures, record.sphere, false);
                if sphere.is_some() {
                    material.toon.sphere_map_texture = sphere;
                    material.toon.sphere_map_blend_type = record.sphere_blend_type;
                }
                material
            })
            .collect();
        (materials, textures)
    }

    /// モーフで動く頂点の番号と、モーフのシェイプを返す。
    fn shapes(&self) -> (Vec<usize>, Vec<SourceShape>) {
        let mut moved = Vec::new();
        let mut numbers = vec![None; self.vertices.len()];
        let shapes = self.morphs.iter().map(|morph| {
            let vertices = morph.offsets.iter().map(|&(vertex, position)| {
                let position_index = *numbers[vertex].get_or_insert_with(|| {
                    moved.push(vertex);
                    moved.len() - 1
                });
                SourceShapeVertex {
                    position_index,
                    position,
                    normal: Vector::default(),
                }
            });
            SourceShape {
                name: morph.name.clone(),
                vertices: vertices.collect(),
            }
        });
        let shapes = shapes.collect();
        (moved, shapes)
    }

    /// IKと付与を、計算する順に並べる。
    ///
    /// 物理演算より前か、変形階層、ボーンの番号の順で、1つのボーンでは付与が先になる。
    fn pose_steps(self, frames: &[usize]) -> PoseSteps {
        let mut rules = self.rules;
        // 同じ階層のものは、ボーンの番号の順のままになる。
        rules.sort_by_key(|rule| (rule.after_physics, rule.layer));
        let mut all = PoseSteps::default();
        for rule in rules {
            let steps = if rule.after_physics {
                &mut all.after_physics
            } else {
                &mut all.before_physics
            };
            steps.extend(rule.append.map(|append| {
                PoseStep::Append(Append {
                    frame: frames[append.frame],
                    source: frames[append.source],
                    ..append
                })
            }));
            steps.extend(rule.ik.map(|ik| {
                PoseStep::Ik(Ik {
                    goal: frames[ik.goal],
                    target: frames[ik.target],
                    chain: (ik.chain.into_iter())
                        .map(|(bone, limit)| (frames[bone], limit))
                        .collect(),
                    ..ik
                })
            }));
        }
        all
    }
}

/// VMDに記録されるときの名前。VMDで表せない文字があれば`None`を返す。
fn vmd_name(name: &str) -> Option<Vec<u8>> {
    CharCodeFormat::ShiftJis.encode(name).ok()
}

/// PMXファイルの内容から、モデルを作ります。`name`はモデルの名前です。
///
/// 読めるのは、バージョン2.0のファイルです。
///
/// フレームは、メッシュを持つ「Mesh」の後に、ボーンが続きます。頂点を動かすモーフは、「Mesh」のシェイプになります。
/// ボーン、モーフ、材質の名前は、日本語の名前です。日本語の名前が空なら、英語の名前を使います。
///
/// 次の内容は使いません。
///
/// - 頂点を動かすもの以外のモーフ
/// - 追加のテクスチャ座標と、それを使うスフィアマップ
/// - SDEFの補正の値。SDEFの頂点は、2つのボーンの重みだけで動かします
///
/// `motions`と物理演算の情報の扱いは、[`load_pmd`](super::load_pmd)と同じです。IKのほかに、別のボーンの回転や移動を加える「付与」も計算して、
/// アニメーションに記録します。[`LoadModelOptions::ignore_ik`]で、IKと付与を省けます。物理演算の後に計算する指定の
/// ボーンのIKと付与には、物理演算の結果が反映されます。
///
/// # Errors
///
/// - PMXファイルでないとき: [`ModelError::UnknownFormat`]
/// - 途中で終わっているときや、番号の表す要素がないときや、`motions`がVMDファイルでないとき: [`ModelError::Corrupted`]
/// - バージョンが2.0でないとき: [`ModelError::Unsupported`]
/// - 頂点、アニメーションのキー、剛体、IKと付与の計算、物理演算の計算のどれかが多すぎるとき: [`ModelError::TooLarge`]
/// - メモリが足りないとき: [`ModelError::OutOfMemory`]
pub fn load_pmx(
    file_image: &[u8],
    name: &str,
    motions: &[VmdMotion],
    options: &LoadModelOptions,
) -> Result<ModelData> {
    let mut pmx = Pmx::parse(
        file_image,
        options.use_physics_mode != UsePhysicsMode::Disable,
    )?;
    let (mut materials, textures) = pmx.materials();
    add_missing_material(&mut materials, pmx.faces.len());
    let face_nums = pmx.materials.iter().map(|record| record.face_num);
    let face_materials = face_materials(face_nums, pmx.faces.len())?;
    let skeleton = Skeleton::new(std::mem::take(&mut pmx.bones))?;
    let geometry = Geometry {
        vertices: &pmx.vertices,
        faces: &pmx.faces,
        materials: &face_materials,
        skeleton: &skeleton,
    };
    let (moved_vertices, shapes) = pmx.shapes();
    let mut model = SourceModel {
        name: name.to_owned(),
        material_number_order_draw: true,
        double_sided_materials: (pmx.materials.iter().enumerate())
            .filter(|(_, record)| record.is_double_sided)
            .map(|(index, _)| index)
            .collect(),
        frames: skeleton.source_frames(geometry.meshes(moved_vertices, shapes)),
        materials,
        textures: textures.textures,
        ..Default::default()
    };

    let physics = physics(
        std::mem::take(&mut pmx.bodies),
        std::mem::take(&mut pmx.joints),
        true,
        &skeleton,
        options,
    )?;
    if !motions.is_empty() {
        let bone_names: Vec<_> = (skeleton.bones.iter())
            .map(|bone| vmd_name(&bone.name))
            .collect();
        let bone_names: Vec<_> = bone_names.iter().map(Option::as_deref).collect();
        let shape_names: Vec<_> = (pmx.morphs.iter())
            .map(|morph| vmd_name(&morph.name))
            .collect();
        let shape_names = (shape_names.iter().enumerate())
            .filter_map(|(shape, name)| Some((name.as_deref()?, shape)));
        let steps = if options.ignore_ik {
            PoseSteps::default()
        } else {
            pmx.pose_steps(&skeleton.frames)
        };
        add_motions(
            &mut model,
            motions,
            skeleton.name_table(&bone_names),
            NameTable::new(shape_names),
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
