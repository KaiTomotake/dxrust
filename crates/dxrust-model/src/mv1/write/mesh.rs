use dxrust_core::math::Vector;

use super::{SaveMv1Options, buffer::Writer};
use crate::{Frame, Mesh, Normal, TriangleList, VertexType, mv1::layout::*};

/// 位置を16ビットの整数で記録するときの、刻みの数。
const POSITION_STEP_NUM: f32 = 60000.0;

/// フレームの位置、ボーンの重み、法線を書き、フラグと位置を返す。
pub fn write_frame_vertices(
    w: &mut Writer,
    frame: &Frame,
    options: &SaveMv1Options,
) -> (u16, usize) {
    let offset = w.len();
    if frame.positions.is_empty() {
        return (0, offset);
    }
    let mut flag = write_positions(w, frame, options.position_16bit);
    if frame.use_skin_bones.is_empty() {
        flag |= frame_vertex_flag::WEIGHT_NONE;
    } else {
        flag |= write_bone_weights(w, frame, options.weight_8bit);
    }
    if frame.has_tangent_binormal {
        flag |= frame_vertex_flag::TANGENT_BINORMAL;
    }
    flag |= if options.normal_8bit {
        frame_vertex_flag::NORMAL_TYPE_S8
    } else {
        frame_vertex_flag::NORMAL_TYPE_S16
    };
    for &Normal {
        normal,
        tangent,
        binormal,
    } in &frame.normals
    {
        let vectors = [normal, tangent, binormal];
        let num = if frame.has_tangent_binormal { 3 } else { 1 };
        for value in vectors[..num].iter().flat_map(|v| [v.x, v.y, v.z]) {
            // 範囲外の値は、端の値にする。
            let value = value.clamp(-1.0, 1.0);
            if options.normal_8bit {
                w.bytes(&((value * 127.0).round() as i8).to_le_bytes());
            } else {
                w.bytes(&((value * 32767.0).round() as i16).to_le_bytes());
            }
        }
    }
    w.align(4);
    (flag, offset)
}

/// 位置を書き、フラグを返す。
fn write_positions(w: &mut Writer, frame: &Frame, is_16bit: bool) -> u16 {
    let positions = || {
        frame
            .positions
            .iter()
            .map(|position| to_array(position.position))
    };
    let bounds: [_; 3] = std::array::from_fn(|axis| {
        let min = positions().map(|p| p[axis]).fold(f32::INFINITY, f32::min);
        let max = positions()
            .map(|p| p[axis])
            .fold(f32::NEG_INFINITY, f32::max);
        (min, max - min)
    });
    // 有限でない値があるか、幅があふれると、16ビットの整数では表せない。
    let is_finite = positions().flatten().all(f32::is_finite)
        && bounds.iter().all(|(_, width)| width.is_finite());
    if !is_16bit || !is_finite {
        positions().for_each(|position| w.f32s(&position));
        return 0;
    }
    for (min, width) in bounds {
        w.f32s(&[min, width]);
    }
    for position in positions() {
        for (value, (min, width)) in position.into_iter().zip(bounds) {
            // 全ての値が同じ軸は、幅が0になる。
            let ratio = if width > 0.0 {
                (value - min) / width
            } else {
                0.0
            };
            w.u16((ratio * POSITION_STEP_NUM).round() as u16);
        }
    }
    frame_vertex_flag::POSITION_B16
}

fn to_array(vector: Vector) -> [f32; 3] {
    [vector.x, vector.y, vector.z]
}

/// `MaxBoneBlendNum`に記録する値。
///
/// DxLibは、重みの数が`MaxBoneBlendNum`と同じ位置では重みの終わりを見つけられず、
/// 次の位置のデータを重みとして使うことがある。必ず終わりが見つかるように、
/// 終わりの印の分を加える。
pub fn recorded_bone_blend_num(frame: &Frame) -> usize {
    match frame.max_bone_blend_num() {
        0 => 0,
        num => num + 1,
    }
}

/// ボーンの番号と重みを書き、フラグを返す。
fn write_bone_weights(w: &mut Writer, frame: &Frame, is_8bit: bool) -> u16 {
    let is_wide_index = frame.use_skin_bones.len() > usize::from(u8::MAX);
    let has_weights = frame.max_bone_blend_num() > 0;
    for position in &frame.positions {
        let weights = frame.weights(position);
        for weight in weights {
            if is_wide_index {
                w.bone_index(weight.bone);
            } else {
                w.byte(weight.bone);
            }
            if is_8bit {
                w.u8(quantize_weight(weight.weight, u8::MAX.into()) as u8);
            } else {
                w.u16(quantize_weight(weight.weight, u16::MAX));
            }
        }
        // 番号の最大値で、重みの終わりを表す。
        if has_weights {
            if is_wide_index {
                w.u16(u16::MAX);
            } else {
                w.u8(u8::MAX);
            }
        }
    }
    let index = if is_wide_index {
        frame_vertex_flag::BONE_INDEX_U16
    } else {
        0
    };
    let weight = if is_8bit {
        0
    } else {
        frame_vertex_flag::WEIGHT_U16
    };
    index | weight
}

/// 重みを整数にする。
///
/// 読むときに、合計が1になるよう最後の重みに不足を足すので、合計が1を超えないよう切り捨てる。
/// 整数から作った値は、浮動小数点数の誤差があっても、元の整数に戻す。
fn quantize_weight(weight: f32, max: u16) -> u16 {
    (f64::from(weight) * f64::from(max) + 0.01)
        .floor()
        .min(max.into()) as u16
}

impl Writer {
    /// ボーンの番号を、2バイトで書く。最大値は重みの終わりを表すので、使えない。
    fn bone_index(&mut self, index: usize) {
        self.short(if index == usize::from(u16::MAX) {
            usize::MAX
        } else {
            index
        });
    }
}

/// 頂点の番号を表せる、最小の大きさ。
fn index_type(count: usize) -> u32 {
    match count {
        0..0x100 => mesh_vertex_flag::INDEX_U8,
        0x100..0x1_0000 => mesh_vertex_flag::INDEX_U16,
        _ => mesh_vertex_flag::INDEX_U32,
    }
}

fn write_indices(w: &mut Writer, index_type: u32, indices: impl Iterator<Item = u32>) {
    // 大きさは番号の最大値から決めるので、切り捨ては起きない。
    for index in indices {
        match index_type {
            mesh_vertex_flag::INDEX_U8 => w.u8(index as u8),
            mesh_vertex_flag::INDEX_U16 => w.u16(index as u16),
            _ => w.u32(index),
        }
    }
}

/// メッシュの頂点を書き、フラグと位置を返す。
pub fn write_mesh_vertices(w: &mut Writer, mesh: &Mesh) -> (u32, usize) {
    let offset = w.len();
    let vertices = &mesh.vertices;
    let max_index = |index: fn(&crate::MeshVertex) -> u32| {
        vertices.iter().map(index).max().unwrap_or_default() as usize
    };
    let position_type = index_type(max_index(|vertex| vertex.position));
    let normal_type = index_type(max_index(|vertex| vertex.normal));
    let mut flag = position_type
        | normal_type << mesh_vertex_flag::NORMAL_INDEX_SHIFT
        | mesh_vertex_flag::NON_TOON_OUTLINE;

    // DxLibは、共通の色の印があれば、頂点がなくても色を読む。
    let is_common_color = !vertices.is_empty()
        && vertices
            .windows(2)
            .all(|pair| (pair[0].diffuse, pair[0].specular) == (pair[1].diffuse, pair[1].specular));
    let write_colors = |w: &mut Writer, vertices: &[crate::MeshVertex]| {
        for vertex in vertices {
            w.color_u8(vertex.diffuse);
            w.color_u8(vertex.specular);
        }
    };
    if is_common_color {
        flag |= mesh_vertex_flag::COMMON_COLOR;
        write_colors(w, &vertices[..1]);
    }
    write_indices(w, position_type, vertices.iter().map(|v| v.position));
    write_indices(w, normal_type, vertices.iter().map(|v| v.normal));
    if !is_common_color {
        write_colors(w, vertices);
    }

    let uvs = || mesh.uvs.iter().flatten().copied();
    if uvs().all(|value| (0.0..=1.0).contains(&value)) {
        flag |= mesh_vertex_flag::UV_U16;
        uvs().for_each(|value| w.u16((value * 65535.0).round() as u16));
    } else {
        uvs().for_each(|value| w.f32(value));
    }
    // 輪郭線を描かない頂点のビットを立てる。
    for vertices in vertices.chunks(8) {
        w.u8(vertices.iter().enumerate().fold(0, |bits, (bit, vertex)| {
            bits | u8::from(vertex.toon_outline_scale <= 0.0) << bit
        }));
    }
    w.align(4);
    (flag, offset)
}

/// トライアングルリストのボーンと頂点の番号を書き、フラグと位置を返す。
pub fn write_triangle_list_data(w: &mut Writer, list: &TriangleList) -> (u16, usize) {
    let offset = w.len();
    match &list.vertex_type {
        VertexType::Normal => {}
        VertexType::Skin4Bone { bones } | VertexType::Skin8Bone { bones } => {
            w.short(bones.len());
            bones.iter().for_each(|&bone| w.short(bone));
        }
        VertexType::SkinFreeBone { max_bone_num } => w.short(*max_bone_num),
    }
    let vertices = &list.mesh_vertices;
    let vertex_type = index_type(vertices.iter().max().map_or(0, |&max| max as usize));
    write_indices(w, vertex_type, vertices.iter().copied());
    let index_type = index_type(list.indices.iter().max().map_or(0, |&max| max.into()));
    write_indices(
        w,
        index_type,
        list.indices.iter().map(|&index| index.into()),
    );
    w.align(4);
    // トライアングルリストのフラグは、メッシュの頂点のフラグと違い、0から始まる。
    let list_type = |index_type| match index_type {
        mesh_vertex_flag::INDEX_U8 => triangle_list_flag::INDEX_U8,
        mesh_vertex_flag::INDEX_U16 => triangle_list_flag::INDEX_U16,
        _ => triangle_list_flag::INDEX_U32,
    };
    let flag =
        list_type(vertex_type) | list_type(index_type) << triangle_list_flag::VERTEX_INDEX_SHIFT;
    (flag, offset)
}
