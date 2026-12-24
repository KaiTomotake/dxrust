use std::f32::consts::{PI, TAU};

use super::{Allocator, Section, buffer::Writer, name, rotate_order_code};
use crate::{
    Anim,
    AnimKeySet,
    AnimKeys,
    AnimSet,
    AnimTarget,
    AnimTimes,
    mv1::{key16::KeyRange, layout::*},
};

/// アニメーションの構造体の位置。
pub struct AnimOffsets {
    pub key_sets: Section,
    pub anims: Section,
    pub sets: Section,
    /// 全てのキーを32ビットの値に戻したときの大きさ。DxLibが、読むときに確保する大きさに使う。
    pub expanded_key_size: usize,
}

fn anims(sets: &[AnimSet]) -> impl Iterator<Item = &Anim> {
    sets.iter().flat_map(|set| &set.anims)
}

fn key_sets(sets: &[AnimSet]) -> impl Iterator<Item = &AnimKeySet> {
    anims(sets).flat_map(|anim| &anim.key_sets)
}

impl AnimOffsets {
    pub fn new(allocator: &mut Allocator, sets: &[AnimSet]) -> Self {
        Self {
            key_sets: allocator.section(key_sets(sets).count(), ANIM_KEY_SET_SIZE),
            anims: allocator.section(anims(sets).count(), ANIM_SIZE),
            sets: allocator.section(sets.len(), ANIM_SET_SIZE),
            expanded_key_size: key_sets(sets)
                .map(|key_set| {
                    let time_size = match key_set.times {
                        AnimTimes::Unit { .. } => 0,
                        AnimTimes::Keys(_) => 4,
                    };
                    let key_size = match key_set.keys {
                        AnimKeys::Linear(_) | AnimKeys::Flat(_) => 4,
                        AnimKeys::Vector(_) => 12,
                        AnimKeys::QuaternionX(_) | AnimKeys::QuaternionVmd(_) => 16,
                        AnimKeys::Matrix4x4(_) => 48,
                    };
                    (time_size + key_size) * key_set.keys.len()
                })
                .sum(),
        }
    }
}

/// 全てのキーを書き、フラグと位置を順に返す。
pub fn write_key_sets(w: &mut Writer, sets: &[AnimSet], is_16bit: bool) -> Vec<(u16, usize)> {
    key_sets(sets)
        .map(|key_set| {
            let offset = w.len();
            let flag = write_key_set(w, key_set, is_16bit);
            w.align(4);
            (flag, offset)
        })
        .collect()
}

fn write_key_set(w: &mut Writer, key_set: &AnimKeySet, is_16bit: bool) -> u16 {
    if let AnimTarget::Shape(shape) = key_set.target {
        w.short(shape);
    }
    let num = key_set.keys.len();
    let mut flag = 0;
    // 時刻が0の1つだけのキーは、個数と時刻を省く。
    if num == 1 && key_set.time(0) == Some(0.0) {
        flag |= key_set_flag::KEY_ONE;
    } else {
        flag |= write_key_num(w, num);
        flag |= write_times(w, &key_set.times, is_16bit);
    }
    flag | write_keys(w, key_set, is_16bit)
}

fn write_key_num(w: &mut Writer, num: usize) -> u16 {
    if let Ok(num) = u8::try_from(num) {
        w.u8(num);
        key_set_flag::KEY_NUM_U8
    } else if let Ok(num) = u16::try_from(num) {
        w.u16(num);
        key_set_flag::KEY_NUM_U16
    } else {
        w.size(num);
        0
    }
}

fn write_times(w: &mut Writer, times: &AnimTimes, is_16bit: bool) -> u16 {
    match times {
        &AnimTimes::Unit { start, unit } => {
            // `u16`に戻しても変わらない値だけを、整数で記録する。
            let as_integer =
                |value: f32| Some(value as u16).filter(|&integer| f32::from(integer) == value);
            let mut flag = key_set_flag::TIME_UNIT;
            match as_integer(start) {
                Some(0) => flag |= key_set_flag::TIME_START_ZERO,
                Some(start) => {
                    flag |= key_set_flag::TIME_START_U16;
                    w.u16(start);
                }
                None => w.f32(start),
            }
            match as_integer(unit) {
                Some(unit) => {
                    flag |= key_set_flag::TIME_UNIT_U16;
                    w.u16(unit);
                }
                None => w.f32(unit),
            }
            flag
        }
        AnimTimes::Keys(times) => {
            if is_16bit && write_16bit(w, times) {
                key_set_flag::TIME_BIT16
            } else {
                w.f32s(times);
                0
            }
        }
    }
}

/// 最小値と刻みの幅を決めて16ビットの整数で書く。表せなければ何も書かず、`false`を返す。
fn write_16bit(w: &mut Writer, values: &[f32]) -> bool {
    let Some(range) = KeyRange::new(values) else {
        return false;
    };
    w.u8(range.min_byte);
    w.u8(range.unit_byte);
    for &value in values {
        w.u16(range.encode(value));
    }
    true
}

fn write_keys(w: &mut Writer, key_set: &AnimKeySet, is_16bit: bool) -> u16 {
    let quaternions = |keys: &[dxrust_core::math::Quaternion]| {
        keys.iter().flat_map(|q| [q.x, q.y, q.z, q.w]).collect()
    };
    let (is_angle, values): (_, Vec<f32>) = match &key_set.keys {
        AnimKeys::Linear(keys) | AnimKeys::Flat(keys) => (true, keys.clone()),
        AnimKeys::Vector(keys) => (true, keys.iter().flat_map(|v| [v.x, v.y, v.z]).collect()),
        AnimKeys::QuaternionX(keys) | AnimKeys::QuaternionVmd(keys) => (false, quaternions(keys)),
        AnimKeys::Matrix4x4(keys) => {
            keys.iter().for_each(|matrix| w.key_matrix(matrix));
            return 0;
        }
    };
    if !is_16bit {
        w.f32s(&values);
        return 0;
    }
    if is_angle && key_set.target.is_rotate() && !values.is_empty() {
        // 範囲が決まっている角度は、最小値と刻みの幅を省ける。
        let ranges = [
            (0.0, key_set_flag::KEY_ZERO_TO_TWO_PI),
            (-PI, key_set_flag::KEY_MINUS_PI_TO_PI),
        ];
        for (min, flag) in ranges {
            if values.iter().all(|value| (min..=min + TAU).contains(value)) {
                for value in values {
                    w.u16(((value - min) * 65535.0 / TAU).round() as u16);
                }
                return key_set_flag::KEY_BIT16 | flag;
            }
        }
    }
    // 1つだけのキーは、最小値と刻みの幅を記録すると小さくならないので、精度を落とさない。
    if key_set.keys.len() > 1 && write_16bit(w, &values) {
        key_set_flag::KEY_BIT16
    } else {
        w.f32s(&values);
        0
    }
}

const fn key_type_code(keys: &AnimKeys) -> u8 {
    match keys {
        // DxLibは、値の変わらないキーの値を、保存も読み込みもしない。
        AnimKeys::Linear(_) | AnimKeys::Flat(_) => key_type::LINEAR,
        AnimKeys::Vector(_) => key_type::VECTOR,
        AnimKeys::QuaternionX(_) => key_type::QUATERNION_X,
        AnimKeys::QuaternionVmd(_) => key_type::QUATERNION_VMD,
        AnimKeys::Matrix4x4(_) => key_type::MATRIX4X4C,
    }
}

const fn target_code(target: AnimTarget) -> u8 {
    match target {
        AnimTarget::Rotate => 0,
        AnimTarget::RotateX => 1,
        AnimTarget::RotateY => 2,
        AnimTarget::RotateZ => 3,
        AnimTarget::Scale => 5,
        AnimTarget::ScaleX => 6,
        AnimTarget::ScaleY => 7,
        AnimTarget::ScaleZ => 8,
        AnimTarget::Translate => 10,
        AnimTarget::TranslateX => 11,
        AnimTarget::TranslateY => 12,
        AnimTarget::TranslateZ => 13,
        AnimTarget::Matrix => 15,
        AnimTarget::Shape(_) => 18,
        AnimTarget::Other => 20,
    }
}

pub fn write_anims(
    w: &mut Writer,
    sets: &[AnimSet],
    offsets: &AnimOffsets,
    keys: &[(u16, usize)],
    key_data: usize,
    names: &mut impl Iterator<Item = usize>,
) {
    for (key_set, &(flag, offset)) in key_sets(sets).zip(keys) {
        w.u8(key_type_code(&key_set.keys));
        w.u8(target_code(key_set.target));
        w.u16(flag);
        w.size(key_data + offset);
        w.zeros(12);
    }
    let mut anim_index = 0;
    let mut key_set_num = 0;
    for (set_index, set) in sets.iter().enumerate() {
        for anim in &set.anims {
            w.size(anim_index);
            w.size(offsets.sets.first + set_index * ANIM_SET_SIZE);
            w.size(anim.frame);
            w.f32(anim.max_time);
            w.u32(rotate_order_code(anim.rotate_order));
            let end = key_set_num + anim.key_sets.len();
            w.pointed_range(
                &(key_set_num..end),
                offsets.key_sets.first,
                ANIM_KEY_SET_SIZE,
            );
            key_set_num = end;
            w.zeros(16);
            anim_index += 1;
        }
    }
    let mut start = 0;
    for (index, set) in sets.iter().enumerate() {
        w.links(offsets.sets.first, index, sets.len(), ANIM_SET_SIZE);
        w.size(name(names));
        w.size(index);
        w.f32(set.max_time);
        let end = start + set.anims.len();
        w.pointed_range(&(start..end), offsets.anims.first, ANIM_SIZE);
        start = end;
        w.zeros(16);
        let mut flag = 0;
        if set.is_add {
            flag |= anim_set_flag::ADD;
        }
        if set.is_matrix_linear_blend {
            flag |= anim_set_flag::MATRIX_LINEAR_BLEND;
        }
        if set.is_loop {
            flag |= anim_set_flag::LOOP;
        }
        w.u32(flag);
        w.zeros(12);
    }
}
