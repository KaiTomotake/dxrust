//! 三角形のリストの頂点。

use std::collections::HashMap;

use dxrust_core::math::{MatrixD, VectorD};
use dxrust_model::{
    BoneWeight,
    Frame,
    Mesh,
    MeshVertex,
    ModelData,
    ShapeOffset,
    TriangleList,
    VertexType,
};

use super::{
    super::{
        batch::{BONE_NUM, MapVertex, SkinVertex, Vertex},
        transform::to_f64,
    },
    layout::{ModelShaderVertex, SkinInput},
};

/// 輪郭線を描かない頂点の、太さの倍率の上限。原典と同じ値。
const MIN_OUTLINE_SCALE: f32 = 0.0001;

/// 頂点を動かす方法。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Movement<'a> {
    /// フレームの行列で、全体を動かす。
    Rigid,
    /// ボーンの行列を混ぜる。`bones`は、GPUに渡すボーンの、`Frame::use_skin_bones`での番号。
    /// 頂点ごとに、最初の`max_num`個の影響を使う。
    Skin { bones: &'a [usize], max_num: usize },
    /// ボーンの行列を混ぜる。ボーンが多く、GPUには渡せない。
    FreeSkin,
}

/// 三角形のリストと、頂点の値を求めるのに使うもの。
#[derive(Clone, Copy)]
pub(super) struct ListData<'a> {
    pub(super) triangles: &'a TriangleList,
    pub(super) mesh: &'a Mesh,
    pub(super) frame: &'a Frame,
    /// シェイプによる、メッシュの頂点ごとの変化。変形しなければ`None`。
    offsets: Option<&'a [ShapeOffset]>,
}

impl<'a> ListData<'a> {
    /// `offsets`は、メッシュの番号ごとの、シェイプによる頂点の変化。
    pub(super) fn new(
        data: &'a ModelData,
        list: usize,
        offsets: &'a HashMap<usize, Vec<ShapeOffset>>,
    ) -> Self {
        let triangles = &data.triangle_lists()[list];
        let mesh = &data.meshes()[triangles.mesh];
        Self {
            triangles,
            mesh,
            frame: &data.frames()[mesh.frame],
            offsets: offsets.get(&triangles.mesh).map(Vec::as_slice),
        }
    }

    /// シェイプで変形しているか。
    pub(super) const fn is_deformed(&self) -> bool {
        self.offsets.is_some()
    }

    pub(super) fn movement(&self) -> Movement<'a> {
        if self.frame.use_skin_bones.is_empty() {
            return Movement::Rigid;
        }
        let skin = |bones: &'a [usize], max_num| match bones.len() {
            0 => Movement::Rigid,
            1..=BONE_NUM => Movement::Skin { bones, max_num },
            _ => Movement::FreeSkin,
        };
        match &self.triangles.vertex_type {
            VertexType::Normal => Movement::Rigid,
            VertexType::Skin4Bone { bones } => skin(bones, 4),
            VertexType::Skin8Bone { bones } => skin(bones, 8),
            VertexType::SkinFreeBone { .. } => Movement::FreeSkin,
        }
    }

    /// 利用者の頂点シェーダーに渡す、ボーンの影響の数。
    pub(super) fn skin_input(&self) -> SkinInput {
        match self.movement() {
            Movement::Skin { max_num: 4, .. } => SkinInput::Bones4,
            Movement::Skin { .. } => SkinInput::Bones8,
            Movement::Rigid | Movement::FreeSkin => SkinInput::None,
        }
    }

    pub(super) fn vertices(self) -> impl Iterator<Item = ListVertex<'a>> {
        (self.triangles.mesh_vertices.iter()).map(move |&index| {
            let index = index as usize;
            ListVertex {
                list: self,
                vertex: &self.mesh.vertices[index],
                uvs: self.mesh.vertex_uvs(index),
                offset: self.offsets.map(|offsets| offsets[index]),
            }
        })
    }

    pub(super) fn indices(&self) -> impl Iterator<Item = u32> {
        self.triangles.indices.iter().map(|&index| index.into())
    }

    /// 輪郭線を描く三角形だけの、頂点の番号。
    pub(super) fn outline_indices(&self) -> Vec<u32> {
        let is_drawn = |&index: &u16| {
            let vertex = self.triangles.mesh_vertices[usize::from(index)];
            self.mesh.vertices[vertex as usize].toon_outline_scale >= MIN_OUTLINE_SCALE
        };
        let (triangles, _) = self.triangles.indices.as_chunks::<3>();
        triangles
            .iter()
            .filter(|triangle| triangle.iter().all(is_drawn))
            .flatten()
            .map(|&index| index.into())
            .collect()
    }
}

/// 頂点の、座標と向き。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Point {
    pub(super) position: [f32; 3],
    /// 動かす前は1。動かした後は、ワールド座標のY座標。
    pub(super) height: f32,
    /// 長さは1か0。
    pub(super) normal: [f32; 3],
    pub(super) tangent: [f32; 3],
    pub(super) binormal: [f32; 3],
}

/// 三角形のリストの、1つの頂点。
pub(super) struct ListVertex<'a> {
    list: ListData<'a>,
    vertex: &'a MeshVertex,
    uvs: &'a [[f32; 2]],
    /// シェイプによる変化。
    offset: Option<ShapeOffset>,
}

impl<'a> ListVertex<'a> {
    /// シェイプで変形した位置。
    pub(super) fn position(&self) -> VectorD {
        let position = &self.list.frame.positions[self.vertex.position as usize];
        let position = to_f64(position.position);
        self.offset
            .map_or(position, |offset| position + offset.position)
    }

    /// シェイプで変形して、長さを1にした、法線、接線、従法線。長さが0なら、0のままにする。
    ///
    /// シェイプは、接線と従法線の変化を持たない。
    pub(super) fn directions(&self) -> [VectorD; 3] {
        let source = &self.list.frame.normals[self.vertex.normal as usize];
        // 長さによる誤差が出ないように、`f64`で計算する。
        let [mut normal, tangent, binormal] =
            [source.normal, source.tangent, source.binormal].map(to_f64);
        if let Some(offset) = self.offset {
            normal += offset.normal;
        }
        [normal, tangent, binormal]
            .map(|vector| vector.normalize().unwrap_or(VectorD::new(0.0, 0.0, 0.0)))
    }

    /// 動かす前の値。
    pub(super) fn point(&self) -> Point {
        let [normal, tangent, binormal] = self.directions().map(to_floats);
        Point {
            position: to_floats(self.position()),
            height: 1.0,
            normal,
            tangent,
            binormal,
        }
    }

    /// 影響するボーンの、`Frame::use_skin_bones`での番号と、合計が1になる影響の強さ。
    pub(super) fn weights(&self) -> Vec<(usize, f64)> {
        let frame = self.list.frame;
        let position = &frame.positions[self.vertex.position as usize];
        let (max_num, default) = match self.list.movement() {
            Movement::Skin { bones, max_num } => (max_num, bones[0]),
            Movement::Rigid | Movement::FreeSkin => (usize::MAX, 0),
        };
        let weights: Vec<_> = frame
            .weights(position)
            .iter()
            .take(max_num)
            .filter(|weight| weight.weight.is_finite() && weight.weight > 0.0)
            .map(|&BoneWeight { bone, weight }| (bone, f64::from(weight)))
            .collect();
        let total: f64 = weights.iter().map(|(_, weight)| weight).sum();
        if weights.is_empty() {
            return vec![(default, 1.0)];
        }
        (weights.into_iter())
            .map(|(bone, weight)| (bone, weight / total))
            .collect()
    }

    /// 影響するボーンの行列を混ぜる。`bones`は、`Frame::use_skin_bones`と同じ順に並ぶ。
    pub(super) fn blend_bones(&self, bones: &[MatrixD]) -> MatrixD {
        let mut matrix = MatrixD::new([[0.0; 4]; 4]);
        for (bone, weight) in self.weights() {
            let rows = matrix.m.iter_mut().zip(&bones[bone].m);
            for (value, bone) in rows.flat_map(|(row, bone)| row.iter_mut().zip(bone)) {
                *value += bone * weight;
            }
        }
        matrix
    }

    /// GPUで混ぜるときの、`Movement::Skin`の`bones`での番号と、影響の強さ。
    pub(super) fn skin(&self) -> Option<SkinVertex> {
        let Movement::Skin { bones, .. } = self.list.movement() else {
            return None;
        };
        let mut skin = SkinVertex::default();
        let slots = skin.bones.iter_mut().zip(&mut skin.weights);
        for ((bone, weight), (used, value)) in slots.zip(self.weights()) {
            // ボーンは`BONE_NUM`個以下で、読み込むときに、すべての影響のボーンが含まれることを確かめてある。
            *bone = bones
                .iter()
                .position(|&other| other == used)
                .unwrap_or_default() as u8;
            *weight = value as f32;
        }
        Some(skin)
    }

    /// ライブラリのシェーダーに渡す値を、`bytes`の後に加える。
    pub(super) fn append_library(&self, point: &Point, bytes: &mut Vec<u8>) {
        let [x, y, z] = point.position;
        Vertex::append_to(
            [x, y, z, point.height],
            point.normal,
            self.uv(0),
            self.vertex.diffuse,
            self.vertex.specular,
            bytes,
        );
    }

    /// 利用者のシェーダーに渡す値。
    pub(super) fn shader_vertex(&self, point: &Point) -> ModelShaderVertex {
        ModelShaderVertex {
            position: point.position,
            normal: point.normal,
            diffuse: self.vertex.diffuse,
            specular: self.vertex.specular,
            uvs: [self.uv(0), self.sub_uv()],
            tangent: point.tangent,
            binormal: point.binormal,
        }
    }

    /// 材質の2枚目以降の画像を使うときに、ライブラリのシェーダーに渡す値。
    pub(super) fn map_vertex(&self, point: &Point) -> MapVertex {
        MapVertex {
            sub_uv: self.sub_uv(),
            tangent: point.tangent,
            binormal: point.binormal,
        }
    }

    /// 2組目の座標。なければ、1組目の座標にする。
    fn sub_uv(&self) -> [f32; 2] {
        self.uv(self.uvs.len().saturating_sub(1).min(1))
    }

    fn uv(&self, set: usize) -> [f32; 2] {
        self.uvs.get(set).copied().unwrap_or_default()
    }
}

pub(super) fn to_floats(VectorD { x, y, z }: VectorD) -> [f32; 3] {
    [x, y, z].map(|value| value as f32)
}
