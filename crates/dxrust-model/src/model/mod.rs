mod codes;
mod data;
mod frame;
mod normal;
mod normal_transform;
mod optimize;
mod pose;
mod source;

pub use codes::*;
pub use data::*;
pub use normal::{face_tangents, orthonormal_tangents};
pub(crate) use normal::{make_simple_normals, make_tangents, smooth_normals};
pub use normal_transform::NormalTransform;
pub(crate) use optimize::{position_optimize, re_make_normals};
pub use pose::*;
pub use source::*;

/// フレームが、親の直後に子孫が続く順に並ぶかを確かめ、子孫の数を求める。
pub(crate) fn build_tree(frames: &mut [Frame]) -> Option<()> {
    // 直前のフレームから最上位までの経路。
    let mut path: Vec<usize> = Vec::new();
    for (index, frame) in frames.iter().enumerate() {
        while path.last().copied() != frame.parent {
            // 経路にない親は、子孫が途切れた後に子が続いている。
            path.pop()?;
        }
        path.push(index);
    }
    // 子孫は親より後ろにあるので、後ろから加える。
    for index in (0..frames.len()).rev() {
        let total = frames[index].total_child_num;
        if let Some(parent) = frames[index].parent {
            frames[parent].total_child_num += 1 + total;
        }
    }
    Some(())
}
