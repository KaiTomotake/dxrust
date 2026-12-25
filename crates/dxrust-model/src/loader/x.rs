//! Xファイル。Direct3Dの、以前のモデルの形式。

mod object;
mod token;

use std::collections::{HashMap, hash_map::Entry};

use dxrust_core::{
    ColorF,
    math::{Matrix, MatrixD, RotationOrder, Vector, VectorD},
};

use self::{
    object::{AnimationKey, Data, Document, Mesh, ROOT, Template},
    token::{Binary, Text},
};
use super::{Result, decode_name, mmd::Textures};
use crate::{
    Anim,
    AnimKeySet,
    AnimSet,
    AnimTimes,
    BoneWeight,
    LayerBlendType,
    LoadModelOptions,
    Material,
    MaterialLayer,
    ModelData,
    ModelError,
    SkinBone,
    SourceCorner,
    SourceFace,
    SourceFrame,
    SourceMesh,
    SourceModel,
};

pub const MAGIC: &[u8] = b"xof ";

/// 頂点やキーなどの個数の合計の、ファイルの大きさを超えてよい分。
///
/// 同じものを名前で何度も参照しなければ、合計は、ファイルの大きさをほとんど超えない。
const COPY_MAX_NUM: usize = 1 << 22;

/// メッシュ1つを、頂点などの何個分と数えるか。
///
/// 内容が空でも、メッシュごとに材質などのメモリを使う。三角形が1つだけのメッシュも、ファイルでは100バイト程度になる。
const MESH_COST: usize = 100;

/// 頂点カラーの成分を、0から255までの値とみなす境目。
const BYTE_COLOR_MIN: f32 = 2.0;

/// Xファイルの内容を読み込みます。`name`はモデルの名前です。
///
/// テキスト形式とバイナリ形式に対応します。圧縮した形式には対応しません。
///
/// ```
/// use dxrust_model::{LoadModelOptions, load_x};
///
/// let file = b"xof 0303txt 0032
/// Frame Body {
///   Mesh {
///     3; 0;0;0;, 0;1;0;, 1;0;0;;
///     1; 3;0,1,2;;
///   }
/// }";
/// let model = load_x(file, "triangle", &LoadModelOptions::default())?;
/// assert_eq!(model.frames()[0].name, "Body");
/// assert_eq!(model.mesh_triangle_num(0), 1);
/// # Ok::<_, dxrust_model::ModelError>(())
/// ```
///
/// # Errors
///
/// - Xファイルでないとき: [`ModelError::UnknownFormat`]
/// - テキスト形式でもバイナリ形式でもないとき: [`ModelError::Unsupported`]
/// - データが壊れているとき: [`ModelError::Corrupted`]
/// - 同じメッシュやアニメーションを多くの所から参照して、個数が多くなりすぎるとき: [`ModelError::TooLarge`]
pub fn load_x(file_image: &[u8], name: &str, options: &LoadModelOptions) -> Result<ModelData> {
    let header = file_image
        .strip_prefix(MAGIC)
        .ok_or(ModelError::UnknownFormat)?;
    // バージョン、形式、小数のビット数が、4文字ずつ続く。
    let (header, body) = header
        .split_first_chunk::<12>()
        .ok_or(ModelError::corrupted("データの途中で終わっています"))?;
    let document = match &header[4..8] {
        b"txt " => Document::parse(&mut Text::new(body)),
        b"bin " => Document::parse(&mut Binary::new(body, &header[8..] == b"0064")),
        _ => Err(ModelError::Unsupported {
            reason: "テキスト形式とバイナリ形式のどちらでもないXファイル",
        }),
    }?;
    let copy_limit = file_image.len().saturating_add(COPY_MAX_NUM);
    let mut builder = Builder::new(&document, copy_limit)?;
    builder.add_frames()?;
    builder.add_anim_sets()?;
    SourceModel {
        name: name.to_owned(),
        ..builder.model
    }
    .build(options)
}

/// オブジェクトから、モデルを組み立てる。
struct Builder<'a> {
    document: &'a Document<'a>,
    model: SourceModel,
    /// オブジェクトの番号から引く、材質かフレームの番号。
    numbers: Vec<usize>,
    /// これから加えられる、頂点やキーなどの個数。
    remaining: usize,
}

impl<'a> Builder<'a> {
    /// 全ての材質を持つモデルを作る。`copy_limit`は、加える頂点やキーなどの個数の合計の上限。
    fn new(document: &'a Document<'a>, copy_limit: usize) -> Result<Self> {
        let mut numbers = vec![0; document.objects.len()];
        let mut materials = Vec::new();
        let mut textures = Textures::default();
        // `TextureFilename`のオブジェクトの番号から引く、テクスチャの番号。長いパスを何度も変換しないために使う。
        let mut texture_numbers = HashMap::new();
        for (index, object) in document.objects.iter().enumerate() {
            let Data::Material(source) = &object.data else {
                continue;
            };
            let mut material = to_material(source);
            material.name = decode_name(object.name)?;
            let texture = document
                .linked(index, Template::TextureFilename)
                .find_map(|texture| match document.objects[texture].data {
                    Data::TextureFilename(path) => Some((texture, path)),
                    _ => None,
                });
            if let Some((texture, path)) = texture.filter(|(_, path)| !path.is_empty()) {
                let number = match texture_numbers.entry(texture) {
                    Entry::Occupied(entry) => *entry.get(),
                    Entry::Vacant(entry) => *entry.insert(textures.add(decode_name(path)?, false)),
                };
                material.diffuse_layers.push(MaterialLayer {
                    texture: Some(number),
                    blend_type: LayerBlendType::Translucent,
                });
            }
            numbers[index] = materials.len();
            materials.push(material);
        }
        Ok(Self {
            document,
            model: SourceModel {
                materials,
                textures: textures.textures,
                ..Default::default()
            },
            numbers,
            remaining: copy_limit,
        })
    }

    /// 頂点やキーなどを`num`個加えることを数える。
    fn charge(&mut self, num: usize) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(num)
            .ok_or(ModelError::TooLarge {
                reason: "メッシュの頂点や、アニメーションのキーなどの個数",
            })?;
        Ok(())
    }

    /// 全てのフレームと、そのメッシュを加える。
    fn add_frames(&mut self) -> Result<()> {
        let document = self.document;
        let objects = &document.objects;
        let parent_of = |index: usize| {
            let parent = objects[index].parent;
            (parent != ROOT && objects[parent].template == Template::Frame).then_some(parent)
        };
        // 子を、後ろから順に並べる。
        let mut children = vec![Vec::new(); objects.len()];
        let mut stack = Vec::new();
        for (index, object) in objects.iter().enumerate().skip(1).rev() {
            if object.template == Template::Frame {
                match parent_of(index) {
                    Some(parent) => children[parent].push(index),
                    None => stack.push(index),
                }
            }
        }

        // メッシュを加えるフレームと、メッシュ。
        let mut meshes = Vec::new();
        let mut is_used = vec![false; objects.len()];
        while let Some(index) = stack.pop() {
            let number = self.model.frames.len();
            self.numbers[index] = number;
            let matrix = document
                .linked(index, Template::FrameTransformMatrix)
                .find_map(|matrix| match &objects[matrix].data {
                    Data::Transform(matrix) => Some(*matrix),
                    _ => None,
                });
            self.model.frames.push(SourceFrame {
                name: decode_name(objects[index].name)?,
                parent: parent_of(index).map(|parent| self.numbers[parent]),
                ..to_frame(&matrix.unwrap_or(Matrix::IDENTITY))
            });
            for mesh in document.linked(index, Template::Mesh) {
                is_used[mesh] = true;
                let mut frame = number;
                // 名前のあるメッシュは、その名前のフレームに付ける。
                if !objects[mesh].name.is_empty() {
                    self.charge(1 + objects[mesh].name.len())?;
                    frame = self.model.frames.len();
                    self.model.frames.push(SourceFrame {
                        name: decode_name(objects[mesh].name)?,
                        parent: Some(number),
                        ..Default::default()
                    });
                }
                meshes.push((frame, mesh));
            }
            stack.append(&mut children[index]);
        }
        // フレームが参照するメッシュは、フレームの外にあっても、そのフレームだけに付ける。
        let mut top_meshes = Vec::new();
        for mesh in document.linked(ROOT, Template::Mesh) {
            if !is_used[mesh] {
                let name = objects[mesh].name;
                let name = if name.is_empty() { b"Mesh" } else { name };
                top_meshes.push((self.model.frames.len(), mesh));
                self.model.frames.push(SourceFrame {
                    name: decode_name(name)?,
                    ..Default::default()
                });
            }
        }
        for (frame, mesh) in top_meshes.into_iter().chain(meshes) {
            if let Data::Mesh(source) = &objects[mesh].data {
                let mesh = self.mesh(mesh, source)?;
                self.model.frames[frame].meshes.push(mesh);
            }
        }
        Ok(())
    }

    /// `object`番目のオブジェクトのメッシュを作る。フレームの番号は、全て決まっていること。
    fn mesh(&mut self, object: usize, source: &Mesh) -> Result<SourceMesh> {
        self.charge(MESH_COST + self.document.link_num(object))?;
        self.charge(source.positions.len() + source.faces.corner_num() + source.faces.len())?;
        let mut mesh = SourceMesh {
            positions: source.positions.iter().map(|&p| p.into()).collect(),
            ..Default::default()
        };
        let materials = self.set_materials(&mut mesh, object, source.faces.len())?;
        self.set_vertex_values(&mut mesh, object)?;
        self.set_bones(&mut mesh, object)?;

        let document = self.document;
        let normals = document
            .linked(object, Template::MeshNormals)
            .find_map(|normals| match &document.objects[normals].data {
                Data::Normals(normals) => Some(normals),
                _ => None,
            });
        if let Some(normals) = normals {
            if normals.faces.len() != source.faces.len() {
                return Err(ModelError::corrupted("面と、面の法線の個数が違います"));
            }
            self.charge(normals.normals.len() + normals.faces.corner_num())?;
            mesh.normals.clone_from(&normals.normals);
        }
        let mut face_normals = normals.map(|normals| normals.faces.iter());
        for (corners, material) in source.faces.iter().zip(materials) {
            let normals = face_normals
                .as_mut()
                .and_then(Iterator::next)
                .unwrap_or(corners);
            if normals.len() != corners.len() {
                return Err(ModelError::corrupted("面の頂点と法線の個数が違います"));
            }
            for &corner in corners {
                check_vertex(corner, &mesh)?;
            }
            // 点と線は描かない。
            if corners.len() < 3 {
                continue;
            }
            mesh.faces.push(SourceFace {
                material,
                corners: (corners.iter().zip(normals))
                    .map(|(&vertex, &normal)| {
                        let vertex = vertex as usize;
                        SourceCorner {
                            position: vertex,
                            normal: normal as usize,
                            vertex_color: vertex,
                            uvs: vec![vertex; mesh.uv_sets.len()],
                        }
                    })
                    .collect(),
            });
        }
        if !mesh.normals.is_empty()
            && (mesh.faces.iter().flat_map(|face| &face.corners))
                .any(|corner| corner.normal >= mesh.normals.len())
        {
            return Err(ModelError::corrupted("面の法線がありません"));
        }
        Ok(mesh)
    }

    /// メッシュが使う材質を決め、面ごとの材質の番号を返す。
    fn set_materials(
        &mut self,
        mesh: &mut SourceMesh,
        object: usize,
        face_num: usize,
    ) -> Result<Vec<usize>> {
        let document = self.document;
        let list = document
            .linked(object, Template::MeshMaterialList)
            .find_map(|list| match &document.objects[list].data {
                Data::MaterialList(data) => Some((list, data)),
                _ => None,
            });
        let Some((list, data)) = list else {
            let material = self.model.materials.len();
            self.model.materials.push(Material {
                name: "Normal".to_owned(),
                ..Default::default()
            });
            mesh.materials.push(material);
            return Ok(vec![material; face_num]);
        };
        self.charge(document.link_num(list))?;
        let materials: Vec<_> = document
            .linked(list, Template::Material)
            .map(|material| self.numbers[material])
            .collect();
        if materials.len() != data.material_num {
            return Err(ModelError::corrupted(
                "メッシュの材質の個数が、記録された個数と違います",
            ));
        }
        // 材質ごとにメッシュを作るので、頂点より多くのメモリを使う。
        self.charge(materials.len().saturating_mul(16))?;
        let to_number = |&index: &u32| {
            (materials.get(index as usize).copied())
                .ok_or(ModelError::corrupted("面の材質がありません"))
        };
        let numbers = if data.indices.len() == face_num {
            data.indices.iter().map(to_number).collect()
        } else {
            // 全ての面が同じ材質なら、番号を1つだけ記録するファイルがある。
            let first = if face_num > 0 { to_number(&0)? } else { 0 };
            Ok(vec![first; face_num])
        };
        mesh.materials = materials;
        numbers
    }

    /// テクスチャ座標と頂点カラーを加える。
    fn set_vertex_values(&mut self, mesh: &mut SourceMesh, object: usize) -> Result<()> {
        let document = self.document;
        let vertex_num = mesh.positions.len();
        let uvs = document
            .linked(object, Template::MeshTextureCoords)
            .find_map(|uvs| match &document.objects[uvs].data {
                Data::TextureCoords(uvs) => Some(uvs),
                _ => None,
            });
        if let Some(uvs) = uvs {
            if uvs.len() != vertex_num {
                return Err(ModelError::corrupted(
                    "頂点とテクスチャ座標の個数が違います",
                ));
            }
            mesh.uv_sets.push(uvs.clone());
        }
        let colors = document
            .linked(object, Template::MeshVertexColors)
            .find_map(|colors| match &document.objects[colors].data {
                Data::VertexColors(colors) => Some(colors),
                _ => None,
            });
        if let Some(colors) = colors {
            self.charge(colors.len())?;
            // 仕様では0から1までの値だが、0から255までの値を書くソフトもある。
            let is_byte = colors
                .iter()
                .flat_map(|(_, color)| [color.r, color.g, color.b, color.a])
                .any(|component| component >= BYTE_COLOR_MIN);
            let scale = if is_byte { 1.0 / 255.0 } else { 1.0 };
            mesh.vertex_colors = vec![ColorF::new(1.0, 1.0, 1.0, 1.0); vertex_num];
            for &(vertex, color) in colors {
                let vertex = check_vertex(vertex, mesh)?;
                let [r, g, b, a] = [color.r, color.g, color.b, color.a].map(|value| value * scale);
                mesh.vertex_colors[vertex] = ColorF::new(r, g, b, a);
            }
        }
        Ok(())
    }

    /// スキニングのボーンと、頂点ごとの重みを加える。
    fn set_bones(&mut self, mesh: &mut SourceMesh, object: usize) -> Result<()> {
        let document = self.document;
        for weights in document.linked(object, Template::SkinWeights) {
            let Data::SkinWeights(source) = &document.objects[weights].data else {
                continue;
            };
            self.charge(source.weights.len())?;
            let bone = mesh.bones.len();
            for &(vertex, weight) in &source.weights {
                let vertex = check_vertex(vertex, mesh)?;
                let weights = &mut mesh.positions[vertex].weights;
                match weights.last_mut() {
                    // 同じ頂点が2回あれば、後の重みを使う。
                    Some(last) if last.bone == bone => last.weight = weight,
                    _ => weights.push(BoneWeight { bone, weight }),
                }
            }
            let frame = document
                .find(Template::Frame, source.bone_name)
                .ok_or(ModelError::corrupted("ボーンのフレームがありません"))?;
            mesh.bones.push(SkinBone {
                frame: self.numbers[frame],
                model_local_matrix: source.offset,
            });
        }
        Ok(())
    }

    /// 全てのアニメーションを加える。フレームの番号は、全て決まっていること。
    fn add_anim_sets(&mut self) -> Result<()> {
        let document = self.document;
        for (index, object) in document.objects.iter().enumerate() {
            if object.template != Template::AnimationSet {
                continue;
            }
            let mut set = AnimSet {
                name: decode_name(object.name)?,
                ..Default::default()
            };
            for animation in document.linked(index, Template::Animation) {
                self.charge(document.link_num(animation))?;
                // 動かすフレームが見つからないものは、使わない。
                let Some(frame) = document.linked(animation, Template::Frame).next() else {
                    continue;
                };
                let anim = self.anim(animation, self.numbers[frame])?;
                set.max_time = set.max_time.max(anim.max_time);
                set.anims.push(anim);
            }
            self.model.anim_sets.push(set);
        }
        Ok(())
    }

    /// `animation`番目のオブジェクトから、`frame`番目のフレームの動きを作る。
    fn anim(&mut self, animation: usize, frame: usize) -> Result<Anim> {
        let document = self.document;
        let mut anim = Anim {
            frame,
            max_time: 0.0,
            rotate_order: RotationOrder::Xyz,
            key_sets: Vec::new(),
        };
        for key in document.linked(animation, Template::AnimationKey) {
            let Data::AnimationKey(AnimationKey {
                target,
                times,
                keys,
            }) = &document.objects[key].data
            else {
                continue;
            };
            self.charge(keys.len())?;
            let Some(&last_time) = times.last() else {
                continue;
            };
            anim.max_time = anim.max_time.max(last_time);
            anim.key_sets.push(AnimKeySet {
                target: *target,
                times: AnimTimes::Keys(times.clone()),
                keys: keys.clone(),
            });
        }
        Ok(anim)
    }
}

/// `mesh`の頂点の番号かを確かめる。
fn check_vertex(vertex: u32, mesh: &SourceMesh) -> Result<usize> {
    let vertex = vertex as usize;
    if vertex < mesh.positions.len() {
        Ok(vertex)
    } else {
        Err(ModelError::corrupted("メッシュの頂点がありません"))
    }
}

fn to_material(source: &object::Material) -> Material {
    let ColorF { r, g, b, a: alpha } = source.face_color;
    let color = |[r, g, b]: [f32; 3]| ColorF::new(r, g, b, 0.0);
    Material {
        diffuse: ColorF::new(r, g, b, 1.0),
        specular: color(source.specular),
        emissive: color(source.emissive),
        power: source.power,
        // 不透明度は、合成の強さで表す。非数なら不透明にする。
        draw_blend_param: if alpha < 1.0 {
            ((alpha * 255.0) as i32).max(0)
        } else {
            255
        },
        ..Default::default()
    }
}

/// 行列を、平行移動、拡大率、回転に分けて、フレームを作る。
///
/// 軸が垂直でない行列は、この3つで表せない。1つ目の軸の向きと、2つ目の軸との間の面を保ち、近い変形にする。
fn to_frame(matrix: &Matrix) -> SourceFrame {
    let [rows @ .., translate] = matrix.m.map(|[x, y, z, _]| Vector::new(x, y, z));
    let rows = rows.map(VectorD::from);
    let axes = orthonormal_axes(rows);
    // 鏡に映した向きの行列では、Z軸の拡大率が負になる。
    let [x, y, z] = [0, 1, 2].map(|axis| rows[axis].dot(axes[axis]));
    let mut rotation = MatrixD::IDENTITY;
    for (row, axis) in rotation.m.iter_mut().zip(axes) {
        row[..3].copy_from_slice(&[axis.x, axis.y, axis.z]);
    }
    let angles = rotation.euler_angles(RotationOrder::Xyz);
    SourceFrame {
        translate,
        scale: VectorD::new(x, y, z).to_f32(),
        rotate: VectorD::new(angles.x, angles.y, angles.z).to_f32(),
        ..Default::default()
    }
}

/// 長さが1で、互いに垂直な、回転で作れる向きの3つの軸を、`rows`の向きに合わせて選ぶ。
fn orthonormal_axes([x, y, z]: [VectorD; 3]) -> [VectorD; 3] {
    // 長さが0の軸は、ほかの軸から決める。
    let first = (x.normalize())
        .or_else(|| y.cross(z).normalize())
        .unwrap_or_else(|| perpendicular(y.normalize().or(z.normalize()).unwrap_or_default()));
    let without_first = |axis: VectorD| {
        let rest = axis - first * axis.dot(first);
        // `first`と平行な軸からは、丸め誤差だけが残る。
        (rest.size() > axis.size() * 1e-10)
            .then(|| rest.normalize())
            .flatten()
    };
    let second = (without_first(y))
        .or_else(|| Some(without_first(z)?.cross(first)))
        .unwrap_or_else(|| perpendicular(first));
    [first, second, first.cross(second)]
}

/// `axis`に垂直で、長さが1の向きを1つ選ぶ。
fn perpendicular(axis: VectorD) -> VectorD {
    let other = if axis.x.abs() < 0.9 {
        VectorD::new(1.0, 0.0, 0.0)
    } else {
        VectorD::new(0.0, 1.0, 0.0)
    };
    (other - axis * axis.dot(other))
        .normalize()
        .unwrap_or_default()
}
