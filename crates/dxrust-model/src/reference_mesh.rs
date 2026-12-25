//! 参照用メッシュ(動かした後の頂点と三角形)。

use std::{collections::HashMap, ops::Range};

use dxrust_core::{
    ColorU8,
    math::{MatrixD, Vector, VectorD},
};

use crate::{Frame, ModelData, ModelError, NormalTransform, ShapeOffset, TriangleList, VertexType};

/// モデルの中で、処理の対象にする範囲です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ModelPart {
    /// モデルの全体。
    #[default]
    All,
    /// この番号のフレームが持つメッシュ。子のフレームのメッシュは含みません。
    Frame(usize),
    /// この番号のメッシュ。モデル全体での番号です。
    Mesh(usize),
}

/// 参照用メッシュの三角形です。DxLibの`MV1_REF_POLYGON`に当たります。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "MV1_REF_POLYGON")]
pub struct RefPolygon {
    /// 三角形が属するフレームの番号。
    pub frame: usize,
    /// 三角形が属するメッシュの、モデル全体での番号。
    pub mesh: usize,
    /// 三角形の材質の番号。
    pub material: usize,
    /// 3つの頂点の、[`ReferenceMesh::vertices`]の番号。
    pub vertices: [usize; 3],
    /// 頂点の、X、Y、Z座標それぞれの最小値。
    pub min_position: Vector,
    /// 頂点の、X、Y、Z座標それぞれの最大値。
    pub max_position: Vector,
}

/// 参照用メッシュの頂点です。DxLibの`MV1_REF_VERTEX`に当たります。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "MV1_REF_VERTEX")]
pub struct RefVertex {
    /// 座標。
    pub position: Vector,
    /// 最も強く影響するフレームの番号。同じ強さのものが複数あれば、最初のものです。
    ///
    /// ボーンの影響を受けない頂点では、頂点が属するフレームです。
    pub max_weight_frame: usize,
    /// 座標のほかの値。座標だけの参照用メッシュでは`None`です。
    pub attribute: Option<RefVertexAttribute>,
}

/// 参照用メッシュの頂点の、座標のほかの値です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RefVertexAttribute {
    /// 法線。長さは1です。向きが決まらなければ0です。
    pub normal: Vector,
    /// 2組のテクスチャの座標。モデルにない組は、0にします。
    pub uvs: [[f32; 2]; 2],
    /// ディフューズカラー。
    pub diffuse: ColorU8,
    /// スペキュラカラー。
    pub specular: ColorU8,
}

/// 頂点を動かすのに使うものです。
#[derive(Debug, Clone, Copy)]
pub struct ReferencePose<'a> {
    /// [`ModelData::frame_matrices`]の結果。
    pub frames: &'a [MatrixD],
    /// [`ModelData::shape_offsets`]の結果。
    pub shape_offsets: &'a HashMap<usize, Vec<ShapeOffset>>,
}

/// モデルの三角形と頂点を取り出したものです。DxLibの`MV1_REF_POLYGONLIST`に当たります。
#[derive(Debug, Clone, PartialEq)]
#[doc(alias = "MV1_REF_POLYGONLIST")]
pub struct ReferenceMesh {
    polygons: Vec<RefPolygon>,
    vertices: Vec<RefVertex>,
    bounds: Option<(Vector, Vector)>,
}

impl ReferenceMesh {
    /// 三角形を返します。三角形のリスト([`ModelData::triangle_lists`])の順に並びます。
    pub fn polygons(&self) -> &[RefPolygon] {
        &self.polygons
    }

    /// 頂点を返します。
    pub fn vertices(&self) -> &[RefVertex] {
        &self.vertices
    }

    /// すべての三角形の頂点の、X、Y、Z座標それぞれの最小値を返します。三角形がなければ`None`です。
    pub fn min_position(&self) -> Option<Vector> {
        self.bounds.map(|(min, _)| min)
    }

    /// すべての三角形の頂点の、X、Y、Z座標それぞれの最大値を返します。三角形がなければ`None`です。
    pub fn max_position(&self) -> Option<Vector> {
        self.bounds.map(|(_, max)| max)
    }

    /// `polygon`の3つの頂点の座標を返します。
    ///
    /// # Panics
    ///
    /// `polygon`が、別の参照用メッシュのものなどで、番号の表す頂点がないとき。
    pub fn polygon_positions(&self, polygon: &RefPolygon) -> [Vector; 3] {
        polygon.vertices.map(|index| self.vertices[index].position)
    }
}

impl TriangleList {
    /// 1つの頂点に影響するボーンの最大数と、影響の記録がない頂点を動かすボーンの、[`Frame::use_skin_bones`]での番号を返します。
    ///
    /// [`Frame::blend_weights`]に渡します。`frame`は、このリストが属するフレームです。
    /// スキニングをせず、フレームの行列で動かすリストでは`None`を返します。
    pub fn skinning(&self, frame: &Frame) -> Option<(usize, usize)> {
        if frame.use_skin_bones.is_empty() {
            return None;
        }
        match &self.vertex_type {
            VertexType::Normal => None,
            VertexType::Skin4Bone { bones } => Some((4, *bones.first()?)),
            VertexType::Skin8Bone { bones } => Some((8, *bones.first()?)),
            VertexType::SkinFreeBone { .. } => Some((usize::MAX, 0)),
        }
    }
}

impl ModelData {
    /// `part`のメッシュの番号を、順に返します。フレームの順に並びます。
    ///
    /// # Panics
    ///
    /// `part`の番号の表すものがないとき。
    pub fn part_meshes(&self, part: ModelPart) -> Range<usize> {
        match part {
            ModelPart::All => 0..self.meshes().len(),
            ModelPart::Frame(frame) => self.frames()[frame].meshes.clone(),
            ModelPart::Mesh(mesh) => mesh..mesh + 1,
        }
    }

    /// `part`の三角形と頂点を取り出します。
    ///
    /// `pose`を渡すと、頂点をワールド座標に動かします。`None`なら、動かす前の、フレームの座標のままにします。
    ///
    /// `position_only`なら、座標のほかの値を省き、同じフレームの三角形で、同じ位置の頂点を共有します。ただし、同じ位置でも
    /// 動き方が違うことがある、シェイプで変形するメッシュの頂点と、[`TriangleList::skinning`]の結果が違うリストの間では共有しません。
    ///
    /// # Errors
    ///
    /// メモリが足りないとき: [`ModelError::OutOfMemory`]
    ///
    /// # Panics
    ///
    /// `part`の番号の表すものがないとき。`pose`が、このモデルから計算したものでなく、番号の表すものがないとき。
    pub fn reference_mesh(
        &self,
        part: ModelPart,
        position_only: bool,
        pose: Option<ReferencePose<'_>>,
    ) -> Result<ReferenceMesh, ModelError> {
        let meshes = self.part_meshes(part);
        let lists = (self.meshes()[meshes.clone()].iter())
            .flat_map(|mesh| &self.triangle_lists()[mesh.triangle_lists.clone()]);
        let polygon_num = lists.clone().map(|list| list.indices.len() / 3).sum();
        let vertex_num = lists.map(|list| list.mesh_vertices.len()).sum();
        let mut builder = Builder {
            data: self,
            position_only,
            pose,
            polygons: reserve(polygon_num)?,
            vertices: Vec::new(),
        };
        if !position_only {
            builder.vertices = reserve(vertex_num)?;
        }
        let mut frame: Option<FrameWork> = None;
        for mesh in meshes {
            let index = self.meshes()[mesh].frame;
            let work = match &mut frame {
                Some(work) if work.index == index => work,
                _ => frame.insert(builder.frame_work(index)?),
            };
            builder.add_mesh(mesh, work)?;
        }
        Ok(builder.finish())
    }
}

fn reserve<T>(num: usize) -> Result<Vec<T>, ModelError> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(num)
        .map_err(|_| ModelError::OutOfMemory)?;
    Ok(values)
}

/// 位置から加えた頂点の番号と、そのときの`TriangleList::skinning`の結果。
type SharedVertex = (usize, Option<(usize, usize)>);

/// 1つのフレームのメッシュを加える間、使い回すもの。
struct FrameWork {
    /// フレームの番号。
    index: usize,
    /// 頂点を動かすときの、`Frame::use_skin_bones`の順に並ぶボーンの行列。
    bones: Option<Vec<MatrixD>>,
    /// 座標だけの参照用メッシュでの、フレームの位置ごとの、共有できる頂点。
    shared: Vec<Option<SharedVertex>>,
}

/// 参照用メッシュを、メッシュごとに加えて作る。
struct Builder<'a> {
    data: &'a ModelData,
    position_only: bool,
    pose: Option<ReferencePose<'a>>,
    polygons: Vec<RefPolygon>,
    vertices: Vec<RefVertex>,
}

impl Builder<'_> {
    fn frame_work(&self, index: usize) -> Result<FrameWork, ModelError> {
        let frame = &self.data.frames()[index];
        let mut bones = None;
        if let Some(pose) = self.pose {
            let bones = bones.insert(reserve(frame.use_skin_bones.len())?);
            let skin_bones = self.data.skin_bones();
            let used = frame.use_skin_bones.iter();
            bones.extend(used.map(|&bone| skin_bones[bone].matrix(pose.frames)));
        }
        let mut shared = Vec::new();
        if self.position_only {
            shared = reserve(frame.positions.len())?;
            shared.resize(frame.positions.len(), None);
        }
        Ok(FrameWork {
            index,
            bones,
            shared,
        })
    }

    /// `mesh`番目のメッシュを加える。`work`は、メッシュが属するフレームのもの。
    fn add_mesh(&mut self, mesh: usize, work: &mut FrameWork) -> Result<(), ModelError> {
        let data = self.data;
        let source = &data.meshes()[mesh];
        let frame = &data.frames()[source.frame];
        let is_shared = self.position_only && !source.shape;
        // リストの頂点の、加えた番号。
        let mut indices = Vec::new();
        for list in &data.triangle_lists()[source.triangle_lists.clone()] {
            // 同じ位置でも、動かす方法が違うリストとは、頂点を共有しない。
            let skinning = list.skinning(frame);
            indices.clear();
            for &vertex in &list.mesh_vertices {
                let vertex = vertex as usize;
                let position = source.vertices[vertex].position as usize;
                if is_shared
                    && let Some((index, _)) =
                        work.shared[position].filter(|&(_, other)| other == skinning)
                {
                    indices.push(index);
                    continue;
                }
                let index = self.vertices.len();
                (self.vertices.try_reserve(1)).map_err(|_| ModelError::OutOfMemory)?;
                let vertex = self.vertex(mesh, list, vertex, work.bones.as_deref());
                self.vertices.push(vertex);
                indices.push(index);
                if is_shared {
                    work.shared[position] = Some((index, skinning));
                }
            }
            for triangle in list.indices.as_chunks::<3>().0 {
                let vertices = triangle.map(|index| indices[usize::from(index)]);
                let [a, b, c] = vertices.map(|index| self.vertices[index].position);
                self.polygons.push(RefPolygon {
                    frame: source.frame,
                    mesh,
                    material: source.material,
                    vertices,
                    min_position: min(min(a, b), c),
                    max_position: max(max(a, b), c),
                });
            }
        }
        Ok(())
    }

    /// `mesh`番目のメッシュの、`list`にある`index`番目の頂点の値。`bones`は、動かすときの、フレームのボーンの行列。
    fn vertex(
        &self,
        mesh: usize,
        list: &TriangleList,
        index: usize,
        bones: Option<&[MatrixD]>,
    ) -> RefVertex {
        let source = &self.data.meshes()[mesh];
        let frame = &self.data.frames()[source.frame];
        let vertex = &source.vertices[index];
        let position = &frame.positions[vertex.position as usize];
        let skinning = list.skinning(frame);
        let weights = skinning
            .into_iter()
            .flat_map(|(max_num, default)| frame.blend_weights(position, max_num, default));

        let strongest = weights.clone().reduce(|a, b| if b.1 > a.1 { b } else { a });
        let max_weight_frame = strongest.map_or(source.frame, |(bone, _)| {
            self.data.skin_bones()[frame.use_skin_bones[bone]].frame
        });
        // 動かすときだけ、行列とシェイプの変化を使う。
        let movement = self.pose.zip(bones).map(|(pose, bones)| {
            let matrix = if skinning.is_some() {
                blend_bones(weights, bones)
            } else {
                pose.frames[source.frame]
            };
            (
                matrix,
                pose.shape_offsets.get(&mesh).map(|mesh| mesh[index]),
            )
        });
        let offset = movement.and_then(|(_, offset)| offset);

        let mut moved = VectorD::from(position.position);
        if let Some(offset) = offset {
            moved += offset.position;
        }
        if let Some((matrix, _)) = &movement {
            moved = moved.transform(matrix);
        }
        let attribute = (!self.position_only).then(|| {
            let mut normal = VectorD::from(frame.normals[vertex.normal as usize].normal);
            if let Some(offset) = offset {
                normal += offset.normal;
            }
            let matrix = movement.map_or(MatrixD::IDENTITY, |(matrix, _)| matrix);
            let normal = NormalTransform::new(&matrix, &MatrixD::IDENTITY).apply(normal);
            let uvs = source.vertex_uvs(index);
            RefVertexAttribute {
                normal: to_f32(normal),
                uvs: [0, 1].map(|set| uvs.get(set).copied().unwrap_or_default()),
                diffuse: vertex.diffuse,
                specular: vertex.specular,
            }
        });
        RefVertex {
            position: to_f32(moved),
            max_weight_frame,
            attribute,
        }
    }

    fn finish(self) -> ReferenceMesh {
        let bounds = (self.polygons.iter())
            .map(|polygon| (polygon.min_position, polygon.max_position))
            .reduce(|a, b| (min(a.0, b.0), max(a.1, b.1)));
        ReferenceMesh {
            polygons: self.polygons,
            vertices: self.vertices,
            bounds,
        }
    }
}

/// ボーンの行列`bones`を、`weights`の番号と強さで混ぜます。`weights`は、[`Frame::blend_weights`]の結果です。
///
/// # Panics
///
/// `weights`の番号の表すボーンが、`bones`にないとき。
pub fn blend_bones(weights: impl Iterator<Item = (usize, f64)>, bones: &[MatrixD]) -> MatrixD {
    let mut matrix = MatrixD::new([[0.0; 4]; 4]);
    for (bone, weight) in weights {
        let values = matrix.m.as_flattened_mut().iter_mut();
        for (value, bone) in values.zip(bones[bone].m.as_flattened()) {
            *value += bone * weight;
        }
    }
    matrix
}

fn to_f32(VectorD { x, y, z }: VectorD) -> Vector {
    Vector::new(x as f32, y as f32, z as f32)
}

fn min(a: Vector, b: Vector) -> Vector {
    Vector::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z))
}

fn max(a: Vector, b: Vector) -> Vector {
    Vector::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z))
}
