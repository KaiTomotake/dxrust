use std::collections::HashMap;

use super::{Result, SaveMv1Options};
use crate::{AnimSet, AnimTarget, Frame, ModelData, ModelError, Shape};

/// 保存の設定に従い、保存する内容だけのモデルを作る。
pub fn prepare(
    model: &ModelData,
    anim_model: Option<&ModelData>,
    options: &SaveMv1Options,
) -> Result<ModelData> {
    let anim_sets = if !options.save_type.has_anim() {
        Vec::new()
    } else if let Some(anim_model) = anim_model {
        retarget(model, anim_model, options.anim_name_check)?
    } else {
        model.anim_sets.clone()
    };
    let has_mesh = options.save_type.has_mesh();
    let mut prepared = if has_mesh {
        ModelData {
            anim_sets,
            ..without_anims(model)
        }
    } else {
        ModelData {
            anim_sets,
            ..structure(model)
        }
    };
    sort_skin_bones(&mut prepared);
    if let Some(name) = &options.not_save_top_frame_name
        && can_remove_top_frame(model, name)
    {
        remove_top_frame(&mut prepared);
    }
    Ok(prepared)
}

fn without_anims(model: &ModelData) -> ModelData {
    // アニメーションは別に用意するので、複製しない。
    ModelData {
        name: String::new(),
        right_hand: model.right_hand,
        material_number_order_draw: model.material_number_order_draw,
        frames: model.frames.clone(),
        meshes: model.meshes.clone(),
        triangle_lists: model.triangle_lists.clone(),
        materials: model.materials.clone(),
        textures: model.textures.clone(),
        lights: model.lights.clone(),
        skin_bones: model.skin_bones.clone(),
        shapes: model.shapes.clone(),
        anim_sets: Vec::new(),
        physics: model.physics.clone(),
    }
}

/// フレームの構造と、アニメーションが対象にするシェイプの名前だけを残す。
fn structure(model: &ModelData) -> ModelData {
    ModelData {
        right_hand: model.right_hand,
        material_number_order_draw: model.material_number_order_draw,
        frames: model
            .frames
            .iter()
            .map(|frame| Frame {
                name: frame.name.clone(),
                parent: frame.parent,
                total_child_num: frame.total_child_num,
                translate: frame.translate,
                scale: frame.scale,
                rotate: frame.rotate,
                rotate_order: frame.rotate_order,
                quaternion: frame.quaternion,
                visible: frame.visible,
                ignore_parent_transform: frame.ignore_parent_transform,
                pre_rotate: frame.pre_rotate,
                post_rotate: frame.post_rotate,
                smoothing_angle: frame.smoothing_angle,
                auto_create_normal: frame.auto_create_normal,
                shapes: frame.shapes.clone(),
                ..Default::default()
            })
            .collect(),
        shapes: model
            .shapes
            .iter()
            .map(|shape| Shape {
                name: shape.name.clone(),
                frame: shape.frame,
                meshes: Vec::new(),
            })
            .collect(),
        ..Default::default()
    }
}

/// ボーンを、フレームの順に並べ替える。MV1は、フレームごとのボーンを最初の位置と個数で表す。
fn sort_skin_bones(model: &mut ModelData) {
    let mut order: Vec<_> = (0..model.skin_bones.len()).collect();
    order.sort_by_key(|&index| model.skin_bones[index].frame);
    let mut new_indices = vec![0; order.len()];
    for (new, &old) in order.iter().enumerate() {
        new_indices[old] = new;
    }
    model.skin_bones = order.iter().map(|&old| model.skin_bones[old]).collect();
    for bone in model
        .frames
        .iter_mut()
        .flat_map(|frame| &mut frame.use_skin_bones)
    {
        *bone = new_indices[*bone];
    }
}

/// 最上位のフレームを除いても、アニメーション以外の内容が変わらないかを調べる。
fn can_remove_top_frame(model: &ModelData, name: &str) -> bool {
    let Some(top) = model.frames.first() else {
        return false;
    };
    top.name == name
        && model.top_frames().count() == 1
        && model.children(0).count() == 1
        && top.meshes.is_empty()
        && top.shapes.is_empty()
        && top.use_skin_bones.is_empty()
        && top.positions.is_empty()
        && top.normals.is_empty()
        && top.light.is_none()
        && model.lights.iter().all(|light| light.frame != 0)
        && model.skin_bones.iter().all(|bone| bone.frame != 0)
        && model.physics.iter().all(|physics| {
            physics
                .rigid_bodies
                .iter()
                .all(|body| body.target_frame != Some(0))
        })
}

/// 番号が0のフレームを除き、ほかのフレームの番号を1つずつ減らす。
fn remove_top_frame(model: &mut ModelData) {
    model.frames.remove(0);
    for frame in &mut model.frames {
        frame.parent = frame.parent.and_then(|parent| parent.checked_sub(1));
    }
    for set in &mut model.anim_sets {
        set.anims.retain(|anim| anim.frame != 0);
    }
    let anims = model.anim_sets.iter_mut().flat_map(|set| &mut set.anims);
    let bodies = model
        .physics
        .iter_mut()
        .flat_map(|physics| &mut physics.rigid_bodies);
    model
        .meshes
        .iter_mut()
        .map(|mesh| &mut mesh.frame)
        .chain(model.lights.iter_mut().map(|light| &mut light.frame))
        .chain(model.skin_bones.iter_mut().map(|bone| &mut bone.frame))
        .chain(model.shapes.iter_mut().map(|shape| &mut shape.frame))
        .chain(anims.map(|anim| &mut anim.frame))
        .chain(bodies.filter_map(|body| body.target_frame.as_mut()))
        .for_each(|frame| *frame -= 1);
}

/// `anim_model`のアニメーションを、対象を`model`のものに置き換えて複製する。
fn retarget(model: &ModelData, anim_model: &ModelData, name_check: bool) -> Result<Vec<AnimSet>> {
    let frames = match_frames(model, anim_model, name_check);
    let mut sets = anim_model.anim_sets.clone();
    for anim in sets.iter_mut().flat_map(|set| &mut set.anims) {
        let source = &anim_model.frames[anim.frame];
        let target = frames[anim.frame].ok_or_else(|| ModelError::AnimTargetNotFound {
            name: source.name.clone(),
        })?;
        anim.frame = target;
        let shapes = &model.shapes[model.frames[target].shapes.clone()];
        for key_set in &mut anim.key_sets {
            let AnimTarget::Shape(index) = &mut key_set.target else {
                continue;
            };
            let source = &anim_model.shapes[source.shapes.clone()][*index];
            *index = if name_check {
                shapes.iter().position(|shape| shape.name == source.name)
            } else {
                Some(*index).filter(|&index| index < shapes.len())
            }
            .ok_or_else(|| ModelError::AnimTargetNotFound {
                name: source.name.clone(),
            })?;
        }
    }
    Ok(sets)
}

/// `anim_model`の各フレームに対応する、`model`のフレームを探す。DxLibの`MV1AttachAnim`に当たる。
///
/// 対応した親の子の中から、名前が同じ最初のフレームか、同じ順番のフレームを選ぶ。
fn match_frames(model: &ModelData, anim_model: &ModelData, name_check: bool) -> Vec<Option<usize>> {
    let mut matches = vec![None; anim_model.frames.len()];
    match_siblings(
        &mut matches,
        [model, anim_model],
        anim_model.top_frames().collect(),
        model.top_frames().collect(),
        name_check,
    );
    // 親は子より前にあるので、子を調べる時点で、親の対応は決まっている。
    for source in 0..anim_model.frames.len() {
        if let Some(target) = matches[source] {
            match_siblings(
                &mut matches,
                [model, anim_model],
                anim_model.children(source).collect(),
                model.children(target).collect(),
                name_check,
            );
        }
    }
    matches
}

/// 同じ親を持つフレームどうしを対応させる。
fn match_siblings(
    matches: &mut [Option<usize>],
    [model, anim_model]: [&ModelData; 2],
    sources: Vec<usize>,
    targets: Vec<usize>,
    name_check: bool,
) {
    if !name_check {
        for (source, target) in sources.into_iter().zip(targets) {
            matches[source] = Some(target);
        }
        return;
    }
    let mut names = HashMap::new();
    for target in targets {
        names
            .entry(model.frames[target].name.as_str())
            .or_insert(target);
    }
    for source in sources {
        // 取り除くので、同じ名前のフレームが複数あれば、最初の1つだけが対応する。
        matches[source] = names.remove(anim_model.frames[source].name.as_str());
    }
}
