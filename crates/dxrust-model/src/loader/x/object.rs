//! Xファイルに並ぶオブジェクト。

use std::collections::HashMap;

use dxrust_core::{
    ColorF,
    math::{Matrix, Quaternion, Vector},
};

use super::{
    Result,
    token::{Item, Tokens},
};
use crate::{AnimKeys, AnimTarget, ModelError};

/// 使うテンプレートの種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Template {
    Frame,
    FrameTransformMatrix,
    Mesh,
    MeshNormals,
    MeshTextureCoords,
    MeshVertexColors,
    MeshMaterialList,
    Material,
    TextureFilename,
    SkinWeights,
    AnimationSet,
    Animation,
    AnimationKey,
}

impl Template {
    /// 名前から種類を得る。使わないテンプレートなら`None`を返す。大文字と小文字は区別しない。
    fn new(name: &[u8]) -> Option<Self> {
        let templates: [(&str, Self); 13] = [
            ("Frame", Self::Frame),
            ("FrameTransformMatrix", Self::FrameTransformMatrix),
            ("Mesh", Self::Mesh),
            ("MeshNormals", Self::MeshNormals),
            ("MeshTextureCoords", Self::MeshTextureCoords),
            ("MeshVertexColors", Self::MeshVertexColors),
            ("MeshMaterialList", Self::MeshMaterialList),
            ("Material", Self::Material),
            ("TextureFilename", Self::TextureFilename),
            ("SkinWeights", Self::SkinWeights),
            ("AnimationSet", Self::AnimationSet),
            ("Animation", Self::Animation),
            ("AnimationKey", Self::AnimationKey),
        ];
        templates
            .into_iter()
            .find(|(template, _)| name.eq_ignore_ascii_case(template.as_bytes()))
            .map(|(_, template)| template)
    }
}

/// 頂点の番号などで表した面。
#[derive(Default)]
pub struct Faces {
    indices: Vec<u32>,
    /// 面ごとの、`indices`での終わりの位置。
    ends: Vec<usize>,
}

impl Faces {
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn corner_num(&self) -> usize {
        self.indices.len()
    }

    /// 面ごとの、角の番号。
    pub fn iter(&self) -> impl Iterator<Item = &[u32]> {
        let starts = std::iter::once(0).chain(self.ends.iter().copied());
        starts
            .zip(&self.ends)
            .map(|(start, &end)| &self.indices[start..end])
    }
}

pub struct Mesh {
    pub positions: Vec<Vector>,
    pub faces: Faces,
}

pub struct Normals {
    pub normals: Vec<Vector>,
    pub faces: Faces,
}

pub struct MaterialList {
    pub material_num: usize,
    /// 面ごとの、このリストでの材質の番号。
    pub indices: Vec<u32>,
}

pub struct Material {
    pub face_color: ColorF,
    pub power: f32,
    pub specular: [f32; 3],
    pub emissive: [f32; 3],
}

pub struct SkinWeights {
    pub bone_name: NameId,
    /// 頂点の番号と重み。
    pub weights: Vec<(u32, f32)>,
    pub offset: Matrix,
}

pub struct AnimationKey {
    pub target: AnimTarget,
    pub times: Vec<f32>,
    pub keys: AnimKeys,
}

/// オブジェクトの値。
pub enum Data<'a> {
    /// 値はなく、子だけがあるもの。
    None,
    Transform(Matrix),
    Mesh(Mesh),
    Normals(Normals),
    TextureCoords(Vec<[f32; 2]>),
    /// 頂点の番号と色。
    VertexColors(Vec<(u32, ColorF)>),
    MaterialList(MaterialList),
    Material(Material),
    TextureFilename(&'a [u8]),
    SkinWeights(SkinWeights),
    AnimationKey(AnimationKey),
}

/// 名前の番号。同じ名前なら、同じ番号になる。
///
/// 長い名前を何度も参照しても、名前の全体を比べるのは、ファイルに現れた回数だけにする。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct NameId(usize);

/// 名前から番号を引く表。
#[derive(Default)]
struct Names<'a>(HashMap<&'a [u8], NameId>);

impl<'a> Names<'a> {
    fn id(&mut self, name: &'a [u8]) -> NameId {
        let next = NameId(self.0.len());
        *self.0.entry(name).or_insert(next)
    }
}

/// オブジェクトの中にある、別のオブジェクト。
enum Link {
    Child(usize),
    Reference(NameId),
}

pub struct Object<'a> {
    pub template: Template,
    pub name: &'a [u8],
    pub data: Data<'a>,
    /// 親の番号。
    pub parent: usize,
    links: Vec<Link>,
}

/// ファイルの全てのオブジェクト。
pub struct Document<'a> {
    /// ファイルに現れる順に並ぶ。0番は、最上位のオブジェクトを子に持つ、ファイルにないフレーム。
    pub objects: Vec<Object<'a>>,
    /// 種類と名前から、最初のオブジェクトの番号を引く表。名前のないものは含まない。
    named: HashMap<(Template, NameId), usize>,
}

/// 最上位のオブジェクトを子に持つ、ファイルにないフレームの番号。
pub const ROOT: usize = 0;

impl<'a> Document<'a> {
    pub fn parse(tokens: &mut impl Tokens<'a>) -> Result<Self> {
        let mut objects = vec![Object {
            template: Template::Frame,
            name: &[],
            data: Data::None,
            parent: ROOT,
            links: Vec::new(),
        }];
        let mut names = Names::default();
        let mut named = HashMap::new();
        let mut current = ROOT;
        loop {
            match tokens.item()? {
                Item::Object { template, name } => {
                    let Some(template) = Template::new(template) else {
                        tokens.skip_object()?;
                        continue;
                    };
                    let index = objects.len();
                    objects[current].links.push(Link::Child(index));
                    objects.push(Object {
                        template,
                        name,
                        data: read_data(template, tokens, &mut names)?,
                        parent: current,
                        links: Vec::new(),
                    });
                    if !name.is_empty() {
                        named.entry((template, names.id(name))).or_insert(index);
                    }
                    current = index;
                }
                Item::Reference(name) => {
                    objects[current].links.push(Link::Reference(names.id(name)));
                }
                Item::Close if current == ROOT => {
                    return Err(ModelError::corrupted("括弧の対応が正しくありません"));
                }
                Item::Close => current = objects[current].parent,
                Item::End if current == ROOT => return Ok(Self { objects, named }),
                Item::End => {
                    return Err(ModelError::corrupted("オブジェクトの途中で終わっています"));
                }
            }
        }
    }

    /// 名前が`name`の、最初のオブジェクトの番号を返す。
    pub fn find(&self, template: Template, name: NameId) -> Option<usize> {
        self.named.get(&(template, name)).copied()
    }

    /// `object`番目のオブジェクトの子と、名前で参照するもののうち、種類が`template`のものの番号を、順に返す。
    pub fn linked(&self, object: usize, template: Template) -> impl Iterator<Item = usize> {
        self.objects[object]
            .links
            .iter()
            .filter_map(move |link| match *link {
                Link::Child(index) => (self.objects[index].template == template).then_some(index),
                Link::Reference(name) => self.find(template, name),
            })
    }

    /// `object`番目のオブジェクトの子と、名前で参照するものの個数。
    pub fn link_num(&self, object: usize) -> usize {
        self.objects[object].links.len()
    }
}

/// `num`個の値を読む。
fn read_array<T>(num: u32, mut read: impl FnMut() -> Result<T>) -> Result<Vec<T>> {
    // 個数が誤っていれば、メモリを使い切る前に、データの終わりで失敗する。
    let mut values = Vec::new();
    for _ in 0..num {
        values.push(read()?);
    }
    Ok(values)
}

fn floats<'a, const N: usize>(tokens: &mut impl Tokens<'a>) -> Result<[f32; N]> {
    let mut values = [0.0; N];
    for value in &mut values {
        *value = tokens.float()?;
    }
    Ok(values)
}

fn vectors<'a>(tokens: &mut impl Tokens<'a>) -> Result<Vec<Vector>> {
    let num = tokens.integer()?;
    read_array(num, || {
        let [x, y, z] = floats(tokens)?;
        Ok(Vector::new(x, y, z))
    })
}

fn faces<'a>(tokens: &mut impl Tokens<'a>) -> Result<Faces> {
    let mut faces = Faces::default();
    for _ in 0..tokens.integer()? {
        for _ in 0..tokens.integer()? {
            faces.indices.push(tokens.integer()?);
        }
        faces.ends.push(faces.indices.len());
    }
    Ok(faces)
}

fn color<'a>(tokens: &mut impl Tokens<'a>) -> Result<ColorF> {
    let [r, g, b, a] = floats(tokens)?;
    Ok(ColorF::new(r, g, b, a))
}

/// 行ごとに並ぶ16個の値を、行列にする。4列目は使わない。
fn to_matrix(values: [f32; 16]) -> Matrix {
    let mut matrix = Matrix::IDENTITY;
    for (row, values) in matrix.m.iter_mut().zip(values.as_chunks::<4>().0) {
        row[..3].copy_from_slice(&values[..3]);
    }
    matrix
}

/// `{`の次から、テンプレートの値を読む。
fn read_data<'a>(
    template: Template,
    tokens: &mut impl Tokens<'a>,
    names: &mut Names<'a>,
) -> Result<Data<'a>> {
    Ok(match template {
        Template::Frame | Template::AnimationSet | Template::Animation => Data::None,
        Template::FrameTransformMatrix => Data::Transform(to_matrix(floats(tokens)?)),
        Template::Mesh => Data::Mesh(Mesh {
            positions: vectors(tokens)?,
            faces: faces(tokens)?,
        }),
        Template::MeshNormals => Data::Normals(Normals {
            normals: vectors(tokens)?,
            faces: faces(tokens)?,
        }),
        Template::MeshTextureCoords => {
            let num = tokens.integer()?;
            Data::TextureCoords(read_array(num, || floats(tokens))?)
        }
        Template::MeshVertexColors => {
            let num = tokens.integer()?;
            Data::VertexColors(read_array(num, || Ok((tokens.integer()?, color(tokens)?)))?)
        }
        Template::MeshMaterialList => {
            let material_num = tokens.integer()? as usize;
            let num = tokens.integer()?;
            Data::MaterialList(MaterialList {
                material_num,
                indices: read_array(num, || tokens.integer())?,
            })
        }
        Template::Material => Data::Material(Material {
            face_color: color(tokens)?,
            power: tokens.float()?,
            specular: floats(tokens)?,
            emissive: floats(tokens)?,
        }),
        Template::TextureFilename => Data::TextureFilename(tokens.string()?),
        Template::SkinWeights => {
            let bone_name = names.id(tokens.string()?);
            let num = tokens.integer()?;
            let vertices = read_array(num, || tokens.integer())?;
            let weights = read_array(num, || tokens.float())?;
            Data::SkinWeights(SkinWeights {
                bone_name,
                weights: vertices.into_iter().zip(weights).collect(),
                offset: to_matrix(floats(tokens)?),
            })
        }
        Template::AnimationKey => Data::AnimationKey(animation_key(tokens)?),
    })
}

fn animation_key<'a>(tokens: &mut impl Tokens<'a>) -> Result<AnimationKey> {
    let key_type = tokens.integer()?;
    let num = tokens.integer()?;
    let mut times = Vec::new();
    let (target, keys) = match key_type {
        0 => {
            let keys = keys(tokens, num, &mut times, |[w, x, y, z]| {
                Quaternion::new(x, y, z, w)
            })?;
            (AnimTarget::Rotate, AnimKeys::QuaternionX(keys))
        }
        1 | 2 => {
            let keys = keys(tokens, num, &mut times, |[x, y, z]| Vector::new(x, y, z))?;
            let target = if key_type == 1 {
                AnimTarget::Scale
            } else {
                AnimTarget::Translate
            };
            (target, AnimKeys::Vector(keys))
        }
        3 | 4 => {
            let keys = keys(tokens, num, &mut times, to_matrix)?;
            (AnimTarget::Matrix, AnimKeys::Matrix4x4(keys))
        }
        _ => {
            return Err(ModelError::corrupted(
                "知らない種類のアニメーションのキーがあります",
            ));
        }
    };
    Ok(AnimationKey {
        target,
        times,
        keys,
    })
}

/// `num`個のキーの、時刻と値を読む。
fn keys<'a, T, const N: usize>(
    tokens: &mut impl Tokens<'a>,
    num: u32,
    times: &mut Vec<f32>,
    convert: impl Fn([f32; N]) -> T,
) -> Result<Vec<T>> {
    read_array(num, || {
        // DxLibで保存したファイルには、負の時刻のキーがある。
        times.push(tokens.signed()? as f32);
        let value_num = tokens.integer()? as usize;
        let rest = value_num.checked_sub(N).ok_or(ModelError::corrupted(
            "アニメーションのキーの値が足りません",
        ))?;
        let values = floats(tokens)?;
        for _ in 0..rest {
            tokens.float()?;
        }
        Ok(convert(values))
    })
}
