use std::{collections::HashMap, hash::Hash};

use dxrust_core::math::Vector;

use super::{Mesh, MeshVertex, ModelData, make_tangents, smooth_normals};
use crate::Frame;

/// 等しい値に同じ番号を付ける。番号は、最初に現れた順。
pub(super) struct Numbers<K> {
    numbers: HashMap<K, u32>,
}

impl<K: Hash + Eq> Numbers<K> {
    pub fn new() -> Self {
        Self {
            numbers: HashMap::new(),
        }
    }

    /// `key`の番号と、初めて現れたかを返す。
    pub fn number(&mut self, key: K) -> (u32, bool) {
        let next = self.numbers.len() as u32;
        let number = *self.numbers.entry(key).or_insert(next);
        (number, number == next)
    }
}

/// 同じ値かどうかを比べるための整数にする。0と-0は同じとみなす。
pub(super) fn float_key(value: f32) -> u32 {
    (value + 0.0).to_bits()
}

pub(super) fn vector_key(vector: Vector) -> [u32; 3] {
    [vector.x, vector.y, vector.z].map(float_key)
}

/// 位置とボーンの重みが同じものを1つにまとめ、続いて同じ頂点もまとめる。
pub(crate) fn position_optimize(model: &mut ModelData) {
    for index in 0..model.frames.len() {
        let frame = &mut model.frames[index];
        let positions = merge_positions(frame);
        for mesh in frame.meshes.clone() {
            let vertices = &model.meshes[mesh].vertices;
            let corners = model.meshes[mesh]
                .faces
                .iter()
                .map(|face| {
                    face.vertices.map(|vertex| {
                        let source = vertices[vertex as usize];
                        Corner {
                            source: vertex,
                            vertex: MeshVertex {
                                position: positions[source.position as usize],
                                ..source
                            },
                        }
                    })
                })
                .collect();
            rebuild_mesh(model, mesh, corners);
        }
    }
}

/// 位置をまとめ、元の番号から新しい番号への表を返す。
fn merge_positions(frame: &mut Frame) -> Vec<u32> {
    let mut numbers = Numbers::new();
    let mut positions = Vec::new();
    let table = frame
        .positions
        .iter()
        .map(|position| {
            let mut key = vector_key(position.position).to_vec();
            for weight in frame.weights(position) {
                key.extend([weight.bone as u32, float_key(weight.weight)]);
            }
            let (number, is_new) = numbers.number(key);
            if is_new {
                positions.push(position.clone());
            }
            number
        })
        .collect();
    // 重みは、残った位置のものだけを詰め直す。
    let mut bone_weights = Vec::new();
    for position in &mut positions {
        let start = bone_weights.len();
        bone_weights.extend_from_slice(frame.weights(position));
        position.weights = start..bone_weights.len();
    }
    frame.positions = positions;
    frame.bone_weights = bone_weights;
    table
}

/// 全てのフレームの法線と接線を計算し直す。
pub(crate) fn re_make_normals(model: &mut ModelData, smoothing_angle: f32) {
    for index in 0..model.frames.len() {
        re_make_frame_normals(model, index, smoothing_angle);
    }
}

fn re_make_frame_normals(model: &mut ModelData, index: usize, smoothing_angle: f32) {
    let frame = &mut model.frames[index];
    if frame.meshes.is_empty() {
        return;
    }
    frame.smoothing_angle = smoothing_angle;
    frame.auto_create_normal = true;
    if frame.positions.is_empty() {
        return;
    }
    let mesh_range = frame.meshes.clone();
    let faces: Vec<[u32; 3]> = model.meshes[mesh_range.clone()]
        .iter()
        .flat_map(|mesh| {
            mesh.faces.iter().map(|face| {
                face.vertices
                    .map(|vertex| mesh.vertices[vertex as usize].position)
            })
        })
        .collect();
    let positions: Vec<_> = frame
        .positions
        .iter()
        .map(|position| position.position)
        .collect();
    let (normals, normal_indices) = smooth_normals(&positions, &faces, smoothing_angle);
    frame.normals = normals
        .into_iter()
        .map(|normal| super::Normal {
            normal,
            ..Default::default()
        })
        .collect();

    // 法線が変わるので、シェイプが持つ法線の変化は使えない。
    for shape_mesh in model.shapes[frame.shapes.clone()]
        .iter_mut()
        .flat_map(|shape| &mut shape.meshes)
    {
        for vertex in &mut shape_mesh.vertices {
            vertex.normal = Vector::default();
        }
    }

    let mut normal_indices = normal_indices.into_iter();
    for mesh in mesh_range.clone() {
        let Mesh {
            vertices, faces, ..
        } = &model.meshes[mesh];
        let corners = faces
            .iter()
            .zip(&mut normal_indices)
            .map(|(face, normals)| {
                std::array::from_fn(|corner| {
                    let source = face.vertices[corner];
                    Corner {
                        source,
                        vertex: MeshVertex {
                            normal: normals[corner],
                            ..vertices[source as usize]
                        },
                    }
                })
            })
            .collect();
        rebuild_mesh(model, mesh, corners);
    }
    make_tangents(&mut model.frames[index], &model.meshes[mesh_range]);
}

/// メッシュを作り直すときの、面の角。
struct Corner {
    /// テクスチャ座標とシェイプの変化を写す、元の頂点の番号。
    source: u32,
    vertex: MeshVertex,
}

/// 面の角の内容から、重複のない頂点と、トライアングルリストを作り直す。
///
/// `corners`は、メッシュの面と同じ順に並べる。どの面も使わない頂点は取り除く。
fn rebuild_mesh(model: &mut ModelData, index: usize, corners: Vec<[Corner; 3]>) {
    let mesh = &mut model.meshes[index];
    // 位置と法線が同じでも、シェイプでの動きが違う頂点はまとめない。
    let mut shape_keys: HashMap<u32, Vec<u32>> = HashMap::new();
    let frame = &model.frames[mesh.frame];
    let shape_range = frame.shapes.clone();
    for (number, shape) in model.shapes[shape_range.clone()].iter().enumerate() {
        for vertex in shape
            .meshes
            .iter()
            .filter(|shape_mesh| shape_mesh.mesh == index)
            .flat_map(|shape_mesh| &shape_mesh.vertices)
        {
            let key = shape_keys.entry(vertex.vertex).or_default();
            key.push(number as u32);
            key.extend(vector_key(vertex.position));
            key.extend(vector_key(vertex.normal));
        }
    }

    let mut numbers = Numbers::new();
    let mut vertices = Vec::new();
    let mut uvs = Vec::new();
    // 新しい頂点ごとの、元の頂点の番号。
    let mut sources = Vec::new();
    for (face, corners) in mesh.faces.iter_mut().zip(corners) {
        face.vertices = corners.map(|corner| {
            let vertex_uvs =
                &mesh.uvs[corner.source as usize * mesh.uv_set_num..][..mesh.uv_set_num];
            let mut key = vertex_key(&corner.vertex, vertex_uvs);
            if let Some(shape_key) = shape_keys.get(&corner.source) {
                key.extend(shape_key);
            }
            let (number, is_new) = numbers.number(key);
            if is_new {
                vertices.push(corner.vertex);
                uvs.extend_from_slice(vertex_uvs);
                sources.push(corner.source);
            }
            number
        });
    }
    mesh.vertices = vertices;
    mesh.uvs = uvs;

    for shape_mesh in model.shapes[shape_range]
        .iter_mut()
        .flat_map(|shape| &mut shape.meshes)
        .filter(|shape_mesh| shape_mesh.mesh == index)
    {
        let old: HashMap<_, _> = shape_mesh
            .vertices
            .iter()
            .map(|vertex| (vertex.vertex, *vertex))
            .collect();
        shape_mesh.vertices = (0_u32..)
            .zip(&sources)
            .filter_map(|(number, source)| {
                let vertex = old.get(source)?;
                Some(super::ShapeVertex {
                    vertex: number,
                    ..*vertex
                })
            })
            .collect();
    }

    let lists = &mut model.triangle_lists[mesh.triangle_lists.clone()];
    // 頂点の番号が変わるので、面のないリストにも、前の番号を残さない。
    for list in &mut *lists {
        list.mesh_vertices.clear();
        list.indices.clear();
    }
    // 面は、トライアングルリストの順に並んでいる。
    for faces in mesh
        .faces
        .chunk_by(|left, right| left.triangle_list == right.triangle_list)
    {
        let list = &mut lists[faces[0].triangle_list];
        (list.mesh_vertices, list.indices) =
            make_list_indices(faces.iter().map(|face| face.vertices));
    }
}

/// 頂点の内容を比べるための値にする。
pub(super) fn vertex_key(vertex: &MeshVertex, uvs: &[[f32; 2]]) -> Vec<u32> {
    let mut key = vec![
        vertex.position,
        vertex.normal,
        vertex.diffuse.to_argb(),
        vertex.specular.to_argb(),
        float_key(vertex.toon_outline_scale),
    ];
    key.extend(uvs.iter().flatten().copied().map(float_key));
    key
}

/// 面の頂点の番号から、重複のない頂点の一覧と、その中での番号を作る。
///
/// 1つのトライアングルリストの面は`u16`の個数に収まるので、番号も`u16`に収まる。
pub(super) fn make_list_indices(faces: impl Iterator<Item = [u32; 3]>) -> (Vec<u32>, Vec<u16>) {
    let mut numbers = Numbers::new();
    let mut vertices = Vec::new();
    let indices = faces
        .flatten()
        .map(|vertex| {
            let (number, is_new) = numbers.number(vertex);
            if is_new {
                vertices.push(vertex);
            }
            number as u16
        })
        .collect();
    (vertices, indices)
}
