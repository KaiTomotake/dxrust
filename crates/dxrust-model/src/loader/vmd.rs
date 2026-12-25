//! VMDファイル。MMDのボーン、表情、カメラの動きを記録する。

use std::collections::HashMap;

use dxrust_core::math::{Quaternion, QuaternionD, RotationOrder, Vector, VectorD};

use super::{
    Result,
    mmd::VmdMotion,
    mmd_ik::{IkRig, PoseMotion},
    mmd_physics::MotionPhysics,
    trim_name,
};
use crate::{
    Anim,
    AnimKeySet,
    AnimKeys,
    AnimSet,
    AnimTarget,
    AnimTimes,
    LoadModelOptions,
    ModelData,
    ModelError,
    PmdPmxAnimationFpsMode,
    SourceFrame,
    SourceModel,
    animation::{lerp, slerp},
    mv1::reader::{Cursor, File, to_vector},
    rigid::normalize,
};

pub const MAGIC: &[u8] = b"Vocaloid Motion Data 0002\0";

/// 名前の欄の大きさ。これより長い名前は、途中で切って記録する。
pub const NAME_SIZE: usize = 15;

/// 作るキーの個数の上限。モデル全体で数える。
const MAX_KEY_NUM: u64 = 1 << 24;

/// 作ったキーの個数。
///
/// 記録されたキーの間を細かく分けるので、小さなファイルでも、フレーム番号が大きいと多くのキーを作る。
#[derive(Debug, Default)]
pub struct KeyBudget {
    key_num: u64,
}

impl KeyBudget {
    /// `num`個のキーを上限まで数え、入れる配列を確保する。
    pub fn keys<T>(&mut self, num: u64) -> Result<Vec<T>> {
        self.key_num = self.key_num.saturating_add(num);
        if self.key_num > MAX_KEY_NUM {
            return Err(ModelError::TooLarge {
                reason: "アニメーションのキーの個数",
            });
        }
        let mut keys = Vec::new();
        // 上限以下なので、`usize`に収まる。
        keys.try_reserve_exact(num as usize)
            .map_err(|_| ModelError::OutOfMemory)?;
        Ok(keys)
    }
}

/// 時間の割合から、値の割合を求める曲線。両端が(0, 0)と(1, 1)の、3次のベジェ曲線。
#[derive(Debug, Clone, Copy)]
struct Curve {
    x: [f64; 2],
    y: [f64; 2],
}

impl Curve {
    /// 0から127までで表した、2つの制御点から作る。範囲の外の値は、近い方の端にする。
    fn new([x1, y1, x2, y2]: [u8; 4]) -> Self {
        let ratio = |value: u8| f64::from(value.cast_signed().max(0)) / 127.0;
        Self {
            x: [ratio(x1), ratio(x2)],
            y: [ratio(y1), ratio(y2)],
        }
    }

    fn is_linear(&self) -> bool {
        self.x == self.y
    }

    fn value(&self, rate: f64) -> f64 {
        if self.is_linear() || rate <= 0.0 || rate >= 1.0 {
            return rate;
        }
        let bezier = |[p1, p2]: [f64; 2], t: f64| {
            let s = 1.0 - t;
            3.0 * s * s * t * p1 + 3.0 * s * t * t * p2 + t * t * t
        };
        let [x1, x2] = self.x;
        let slope = |t: f64| {
            let s = 1.0 - t;
            3.0 * (s * s * x1 + 2.0 * s * t * (x2 - x1) + t * t * (1.0 - x2))
        };
        // 横の座標が`rate`になる位置を、ニュートン法で求める。
        // 制御点が0から1までにあるので、横の座標は減らない。答えのある範囲から出るときは、範囲を半分にする。
        let (mut low, mut high) = (0.0, 1.0);
        let mut t = rate;
        for _ in 0..60 {
            let difference = bezier(self.x, t) - rate;
            if difference < 0.0 {
                low = t;
            } else if difference > 0.0 {
                high = t;
            } else {
                break;
            }
            let mut next = t - difference / slope(t);
            // 傾きが0で、`next`が非数のときも含む。
            if !(low..=high).contains(&next) {
                next = (low + high) / 2.0;
            }
            let step = (next - t).abs();
            t = next;
            if step < 1e-12 {
                break;
            }
        }
        bezier(self.y, t)
    }
}

trait Key {
    fn frame(&self) -> u32;
}

/// 時刻の順に並べる。同じ時刻のキーは、ファイルで最後のものだけを残す。
fn sort_keys<K: Key>(keys: &mut Vec<K>) {
    keys.sort_by_key(Key::frame);
    keys.dedup_by(|next, previous| {
        let is_same = next.frame() == previous.frame();
        if is_same {
            std::mem::swap(next, previous);
        }
        is_same
    });
}

fn last_frame<K: Key>(keys: &[K]) -> u32 {
    keys.last().map_or(0, Key::frame)
}

#[derive(Debug)]
struct BoneKey {
    frame: u32,
    /// 初期状態の位置からの移動。
    offset: Vector,
    rotation: Quaternion,
    offset_curves: [Curve; 3],
    rotation_curve: Curve,
    /// 物理演算を使わないか。
    disable_physics: bool,
}

#[derive(Debug)]
struct ShapeKey {
    frame: u32,
    rate: f32,
}

#[derive(Debug)]
struct CameraKey {
    frame: u32,
    length: f32,
    location: Vector,
    rotate: Vector,
    location_curves: [Curve; 3],
    rotate_curve: Curve,
    length_curve: Curve,
    view_angle_curve: Curve,
    view_angle: u32,
    perspective: u8,
}

macro_rules! impl_key {
    ($($type:ty),*) => {$(
        impl Key for $type {
            fn frame(&self) -> u32 {
                self.frame
            }
        }
    )*};
}
impl_key!(BoneKey, ShapeKey, CameraKey);

fn to_array(Vector { x, y, z }: Vector) -> [f32; 3] {
    [x, y, z]
}

/// 2つの値の間の、軸ごとに違う曲線で決まる値。
fn blend(now: Vector, next: Vector, curves: &[Curve; 3], rate: f64) -> VectorD {
    let (now, next) = (to_array(now), to_array(next));
    let [x, y, z] = std::array::from_fn(|axis| {
        let (now, next) = (now[axis], next[axis]);
        if now == next {
            // 曲線を計算しなくても、値が決まる。
            now.into()
        } else {
            lerp(now.into(), next.into(), curves[axis].value(rate))
        }
    });
    VectorD::new(x, y, z)
}

/// 2つの値の間を、軸のどれかが曲線で変わるか。
fn is_curved(now: Vector, next: Vector, curves: &[Curve; 3]) -> bool {
    let (now, next) = (to_array(now), to_array(next));
    (0..3).any(|axis| now[axis] != next[axis] && !curves[axis].is_linear())
}

/// 1つのボーンのキー。時刻の順に並ぶ。
#[derive(Debug)]
struct BoneTrack {
    keys: Vec<BoneKey>,
}

impl BoneTrack {
    /// `time`の前後のキーと、その間の時間の割合。
    fn keys_at(&self, time: f64) -> (&BoneKey, &BoneKey, f64) {
        let next = (self.keys).partition_point(|key| f64::from(key.frame) <= time);
        // 最初のキーより前では、`now`も`next`も最初のキーになる。
        let now = &self.keys[next.saturating_sub(1)];
        let next = self.keys.get(next).unwrap_or(now);
        let length = f64::from(next.frame) - f64::from(now.frame);
        let rate = if length > 0.0 {
            (time - f64::from(now.frame)) / length
        } else {
            0.0
        };
        (now, next, rate)
    }

    /// `time`の、初期状態からの移動と回転。
    fn motion(&self, time: f64) -> (VectorD, QuaternionD) {
        let (now, next, rate) = self.keys_at(time);
        (now.offset_to(next, rate), now.rotation_to(next, rate))
    }

    /// `time`に、物理演算を使わない割合。
    fn disable_physics_rate(&self, time: f64) -> f64 {
        let (now, next, rate) = self.keys_at(time);
        let [now, next] = [now, next].map(|key| f64::from(u8::from(key.disable_physics)));
        lerp(now, next, rate)
    }

    /// 時刻と、`translate`からの位置のキー。
    fn translate_keys(
        &self,
        translate: Vector,
        steps: u32,
        budget: &mut KeyBudget,
    ) -> Result<AnimKeySet> {
        let translate = VectorD::from(translate);
        let (times, keys) = sample_keys(
            &self.keys,
            steps,
            |now, next| is_curved(now.offset, next.offset, &next.offset_curves),
            |now, next, rate| (translate + now.offset_to(next, rate)).to_f32(),
            budget,
        )?;
        Ok(AnimKeySet {
            target: AnimTarget::Translate,
            times,
            keys: AnimKeys::Vector(keys),
        })
    }

    fn rotate_keys(&self, steps: u32, budget: &mut KeyBudget) -> Result<AnimKeySet> {
        let (times, keys) = sample_keys(
            &self.keys,
            steps,
            |now, next| now.rotation != next.rotation && !next.rotation_curve.is_linear(),
            |now, next, rate| now.rotation_to(next, rate).to_f32(),
            budget,
        )?;
        Ok(rotate_key_set(times, keys))
    }
}

impl BoneKey {
    /// 次のキー`next`までの間の移動。曲線は、後ろのキーに記録されている。
    fn offset_to(&self, next: &Self, rate: f64) -> VectorD {
        blend(self.offset, next.offset, &next.offset_curves, rate)
    }

    fn rotation_to(&self, next: &Self, rate: f64) -> QuaternionD {
        if self.rotation == next.rotation {
            return self.rotation.into();
        }
        slerp(
            self.rotation,
            next.rotation,
            next.rotation_curve.value(rate),
        )
    }
}

fn rotate_key_set(times: AnimTimes, keys: Vec<Quaternion>) -> AnimKeySet {
    AnimKeySet {
        target: AnimTarget::Rotate,
        times,
        keys: AnimKeys::QuaternionVmd(keys),
    }
}

/// `keys`から、アニメーションのキーの時刻と値を作る。
///
/// 直線で変わる区間は、両端のキーの補間で同じ値になるので、分けない。`is_curved`が真を返す区間だけを、
/// 1コマを`steps`個に分けて、`value`で計算する。`value`には、区間の両端と、時間の割合を渡す。
fn sample_keys<K: Key, V>(
    keys: &[K],
    steps: u32,
    is_curved: impl Fn(&K, &K) -> bool,
    value: impl Fn(&K, &K, f64) -> V,
    budget: &mut KeyBudget,
) -> Result<(AnimTimes, Vec<V>)> {
    // 最後のキーは、自身を次のキーとする。
    let segments = || {
        let nexts = keys.iter().skip(1).chain(keys.last());
        keys.iter().zip(nexts).map(|(now, next)| {
            let num = if is_curved(now, next) {
                u64::from(next.frame() - now.frame()) * u64::from(steps)
            } else {
                1
            };
            (now, next, num.max(1))
        })
    };
    let num = segments().fold(0_u64, |sum, (_, _, num)| sum.saturating_add(num));
    let mut values = budget.keys(num)?;
    let mut times = Vec::new();
    times
        .try_reserve_exact(values.capacity())
        .map_err(|_| ModelError::OutOfMemory)?;
    for (now, next, num) in segments() {
        for index in 0..num {
            let time = f64::from(now.frame()) + index as f64 / f64::from(steps);
            times.push(time as f32);
            values.push(value(now, next, index as f64 / num as f64));
        }
    }
    Ok((AnimTimes::Keys(times), values))
}

/// VMDファイルの内容。
#[derive(Debug)]
pub struct Motion {
    /// ボーンの名前と動き。名前が最初に現れた順に並ぶ。
    bones: Vec<(Vec<u8>, BoneTrack)>,
    /// 表情の名前と、強さの変化。名前が最初に現れた順に並ぶ。
    shapes: Vec<(Vec<u8>, Vec<ShapeKey>)>,
    camera: Vec<CameraKey>,
    /// 最後のキーのフレーム番号。
    end_frame: u32,
}

impl Motion {
    /// # Errors
    ///
    /// VMDファイルでないときは[`ModelError::UnknownFormat`]、途中で終わるときは[`ModelError::Corrupted`]。
    pub fn parse(file_image: &[u8]) -> Result<Self> {
        if !file_image.starts_with(MAGIC) {
            return Err(ModelError::UnknownFormat);
        }
        let file = File::new(file_image);
        let mut cursor = file.cursor(0)?;
        // 識別子とモデルの名前。
        cursor.take(30 + 20)?;
        let bones = read_tracks(&mut cursor, read_bone_key)?
            .into_iter()
            .map(|(name, keys)| (name, BoneTrack { keys }))
            .collect::<Vec<_>>();
        let shapes = read_tracks(&mut cursor, |record: [u8; 23]| {
            (
                name_of(&record),
                ShapeKey {
                    frame: u32_at(&record, 15),
                    rate: f32_at(&record, 19),
                },
            )
        })?;
        let mut camera: Vec<_> = records(&mut cursor)?.map(read_camera_key).collect();
        sort_keys(&mut camera);
        let ends = (bones.iter().map(|(_, track)| last_frame(&track.keys)))
            .chain(shapes.iter().map(|(_, keys)| last_frame(keys)))
            .chain([last_frame(&camera)]);
        Ok(Self {
            end_frame: ends.max().unwrap_or_default(),
            bones,
            shapes,
            camera,
        })
    }

    /// カメラを表すフレームと、その動きを、`model`と`set`に加える。
    ///
    /// フレームは最上位の最後に加え、`index`番の名前を付ける。
    fn add_camera(
        &self,
        model: &mut SourceModel,
        set: &mut AnimSet,
        index: usize,
        budget: &mut KeyBudget,
    ) -> Result<()> {
        if self.camera.is_empty() {
            return Ok(());
        }
        let same = |curve: Curve| [curve; 3];
        let mut key_sets = Vec::with_capacity(5);
        let mut push = |target, (times, keys)| {
            key_sets.push(AnimKeySet {
                target,
                times,
                keys,
            });
        };
        let (times, keys) = sample_keys(
            &self.camera,
            1,
            |now, next| is_curved(now.location, next.location, &next.location_curves),
            |now, next, rate| {
                blend(now.location, next.location, &next.location_curves, rate).to_f32()
            },
            budget,
        )?;
        push(AnimTarget::Translate, (times, AnimKeys::Vector(keys)));
        let (times, keys) = sample_keys(
            &self.camera,
            1,
            |now, next| is_curved(now.rotate, next.rotate, &same(next.rotate_curve)),
            |now, next, rate| {
                blend(now.rotate, next.rotate, &same(next.rotate_curve), rate).to_f32()
            },
            budget,
        )?;
        push(AnimTarget::Rotate, (times, AnimKeys::Vector(keys)));
        let (times, keys) = sample_keys(
            &self.camera,
            1,
            |now, next| now.length != next.length && !next.length_curve.is_linear(),
            |now, next, rate| {
                let rate = next.length_curve.value(rate);
                lerp(now.length.into(), next.length.into(), rate) as f32
            },
            budget,
        )?;
        push(AnimTarget::Other, (times, AnimKeys::Linear(keys)));
        let (times, keys) = sample_keys(
            &self.camera,
            1,
            |now, next| now.view_angle != next.view_angle && !next.view_angle_curve.is_linear(),
            |now, next, rate| {
                let rate = next.view_angle_curve.value(rate);
                lerp(now.view_angle.into(), next.view_angle.into(), rate) as f32
            },
            budget,
        )?;
        push(AnimTarget::Other, (times, AnimKeys::Linear(keys)));
        let (times, keys) = sample_keys(
            &self.camera,
            1,
            |_, _| false,
            |now, _, _| f32::from(now.perspective),
            budget,
        )?;
        push(AnimTarget::Other, (times, AnimKeys::Flat(keys)));

        set.anims.push(Anim {
            frame: model.frames.len(),
            max_time: last_frame(&self.camera) as f32,
            rotate_order: RotationOrder::Xyz,
            key_sets,
        });
        model.frames.push(SourceFrame {
            name: format!("Camera{index:03}"),
            ..Default::default()
        });
        Ok(())
    }

    /// `index`番の名前を付けたアニメーションを、動きを加えずに作る。
    fn anim_set(&self, index: usize, is_loop: bool) -> AnimSet {
        AnimSet {
            name: format!("Anim{index:03}"),
            max_time: self.end_frame as f32,
            is_loop,
            ..Default::default()
        }
    }
}

/// 個数と、同じ大きさの記録の並びを読む。個数の前でファイルが終わっていれば、0個とみなす。
fn records<'a, const N: usize>(
    cursor: &mut Cursor<'a, '_>,
) -> Result<impl ExactSizeIterator<Item = [u8; N]> + use<'a, N>> {
    let count = if cursor.is_empty() { 0 } else { cursor.u32()? };
    cursor.array(crate::mv1::reader::to_usize(count))
}

/// 名前の付いたキーを読み、名前ごとに分けて、時刻の順に並べる。
fn read_tracks<const N: usize, K: Key>(
    cursor: &mut Cursor<'_, '_>,
    read: impl Fn([u8; N]) -> (Vec<u8>, K),
) -> Result<Vec<(Vec<u8>, Vec<K>)>> {
    let mut numbers = HashMap::new();
    let mut tracks: Vec<(Vec<u8>, Vec<K>)> = Vec::new();
    for record in records(cursor)? {
        let (name, key) = read(record);
        let number = *numbers.entry(name).or_insert_with_key(|name| {
            tracks.push((name.clone(), Vec::new()));
            tracks.len() - 1
        });
        tracks[number].1.push(key);
    }
    for (_, keys) in &mut tracks {
        sort_keys(keys);
    }
    Ok(tracks)
}

fn name_of(record: &[u8]) -> Vec<u8> {
    trim_name(&record[..NAME_SIZE]).to_vec()
}

fn bytes_at<const N: usize>(record: &[u8], offset: usize) -> [u8; N] {
    std::array::from_fn(|index| record[offset + index])
}

fn u32_at(record: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes_at(record, offset))
}

fn f32_at(record: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(bytes_at(record, offset))
}

fn vector_at(record: &[u8], offset: usize) -> Vector {
    to_vector(std::array::from_fn(|axis| {
        f32_at(record, offset + axis * 4)
    }))
}

fn read_bone_key(record: [u8; 111]) -> (Vec<u8>, BoneKey) {
    let [x, y, z, w] = std::array::from_fn(|index| f64::from(f32_at(&record, 31 + index * 4)));
    // 4バイトごとの先頭に、曲線の値がある。ほかの値は、その写しか、別の用途に使う値。
    let curve = |offset: usize| Curve::new([0, 4, 8, 12].map(|index| record[offset + index]));
    let key = BoneKey {
        frame: u32_at(&record, 15),
        offset: vector_at(&record, 19),
        rotation: normalize(QuaternionD::new(x, y, z, w))
            .unwrap_or_default()
            .to_f32(),
        offset_curves: [curve(47), curve(63), curve(79)],
        rotation_curve: curve(95),
        disable_physics: record[49..51] == [0x63, 0x0f],
    };
    (name_of(&record), key)
}

fn read_camera_key(record: [u8; 61]) -> CameraKey {
    // ボーンのキーとは、値の並びが違う。
    let curve = |number: usize| {
        let [x1, x2, y1, y2] = bytes_at(&record, 32 + number * 4);
        Curve::new([x1, y1, x2, y2])
    };
    CameraKey {
        frame: u32_at(&record, 0),
        length: f32_at(&record, 4),
        location: vector_at(&record, 8),
        rotate: vector_at(&record, 20),
        location_curves: [curve(0), curve(1), curve(2)],
        rotate_curve: curve(3),
        length_curve: curve(4),
        view_angle_curve: curve(5),
        view_angle: u32_at(&record, 56),
        perspective: record[60],
    }
}

/// 名前から番号を引く表。
///
/// VMDの名前は[`NAME_SIZE`]バイトで切れているので、モデルの名前も同じ長さに切って比べる。
pub struct NameTable<'a>(HashMap<&'a [u8], usize>);

impl<'a> NameTable<'a> {
    /// `names`は、優先する順に並べた、名前と番号。
    pub fn new(names: impl Iterator<Item = (&'a [u8], usize)> + Clone) -> Self {
        let mut table = HashMap::new();
        // 切らなくても一致する名前を優先する。
        for is_long in [false, true] {
            for (name, number) in names.clone() {
                if (name.len() > NAME_SIZE) == is_long {
                    let name = &name[..name.len().min(NAME_SIZE)];
                    table.entry(name).or_insert(number);
                }
            }
        }
        Self(table)
    }

    fn get(&self, name: &[u8]) -> Option<usize> {
        self.0.get(name).copied()
    }
}

/// VMDの1コマ、30分の1秒を、`fps_mode`のコマに分ける数。
pub fn steps_of(fps_mode: PmdPmxAnimationFpsMode) -> u32 {
    match fps_mode {
        PmdPmxAnimationFpsMode::Fps30 => 1,
        PmdPmxAnimationFpsMode::Fps60 => 2,
    }
}

/// IK、付与、物理演算で動くフレームのキー。変わらない部分は`None`になる。
#[derive(Default)]
struct BakedKeySets {
    translate: Option<AnimKeySet>,
    rotate: Option<AnimKeySet>,
}

impl BakedKeySets {
    fn is_empty(&self) -> bool {
        self.translate.is_none() && self.rotate.is_none()
    }
}

/// 動きを付けるモデルの情報。
pub struct MotionTarget<'a> {
    /// ボーンの名前とフレームの番号。
    pub bones: NameTable<'a>,
    /// 表情の名前と、0番のフレームでのシェイプの番号。
    pub shapes: NameTable<'a>,
    pub ik: IkRig,
    /// 物理演算を使わなければ`None`。
    pub physics: Option<MotionPhysics<'a>>,
    /// 1コマを分ける数。[`steps_of`]の値。
    pub steps: u32,
}

impl MotionTarget<'_> {
    /// `file`の内容の`motion`を、新しいアニメーションとして`model`に加える。
    pub fn add_motion(
        &self,
        model: &mut SourceModel,
        motion: &Motion,
        file: &VmdMotion,
        budget: &mut KeyBudget,
    ) -> Result<()> {
        let index = model.anim_sets.len();
        let mut set = motion.anim_set(index, file.is_loop);
        let tracks: Vec<_> = (motion.bones.iter())
            .filter_map(|(name, track)| Some((self.bones.get(name)?, track)))
            .collect();
        let mut baked = self.bake_poses(motion, file, &tracks, budget)?;
        for &(frame, track) in &tracks {
            let baked = baked.remove(&frame).unwrap_or_default();
            let max_time = if baked.is_empty() {
                last_frame(&track.keys) as f32
            } else {
                set.max_time
            };
            let translate = match baked.translate {
                Some(translate) => translate,
                None => track.translate_keys(model.frames[frame].translate, self.steps, budget)?,
            };
            let rotate = match baked.rotate {
                Some(rotate) => rotate,
                None => track.rotate_keys(self.steps, budget)?,
            };
            set.anims.push(Anim {
                frame,
                max_time,
                rotate_order: RotationOrder::Xyz,
                key_sets: vec![translate, rotate],
            });
        }
        motion.add_camera(model, &mut set, index, budget)?;
        // ファイルに動きのないボーンも、IK、付与、物理演算で動く。
        let mut baked: Vec<_> = baked.into_iter().collect();
        baked.sort_unstable_by_key(|&(frame, _)| frame);
        for (frame, baked) in baked {
            set.anims.push(Anim {
                frame,
                max_time: set.max_time,
                rotate_order: RotationOrder::Xyz,
                key_sets: baked.translate.into_iter().chain(baked.rotate).collect(),
            });
        }
        let shapes: Vec<_> = (motion.shapes.iter())
            .filter_map(|(name, keys)| Some((self.shapes.get(name)?, keys)))
            .collect();
        if !shapes.is_empty() {
            set.anims.push(Anim {
                frame: 0,
                max_time: (shapes.iter())
                    .map(|(_, keys)| last_frame(keys))
                    .max()
                    .unwrap_or_default() as f32,
                rotate_order: RotationOrder::Xyz,
                key_sets: (shapes.iter())
                    .map(|&(shape, keys)| AnimKeySet {
                        target: AnimTarget::Shape(shape),
                        times: AnimTimes::Keys(keys.iter().map(|key| key.frame as f32).collect()),
                        keys: AnimKeys::Linear(keys.iter().map(|key| key.rate).collect()),
                    })
                    .collect(),
            });
        }
        model.anim_sets.push(set);
        Ok(())
    }

    /// IK、付与、物理演算で動くフレームのキーを計算する。
    fn bake_poses(
        &self,
        motion: &Motion,
        file: &VmdMotion,
        tracks: &[(usize, &BoneTrack)],
        budget: &mut KeyBudget,
    ) -> Result<HashMap<usize, BakedKeySets>> {
        let tracks: HashMap<_, _> = tracks.iter().copied().collect();
        let simulation = match &self.physics {
            Some(physics) => {
                physics.simulation(&self.ik, file.disable_physics, file.gravity, file.is_loop)?
            }
            None => None,
        };
        // 最後のキーの後は、IKと付与で決まる姿勢が変わらない。
        let end_frame = (self.ik.used_frames().iter())
            .filter_map(|frame| tracks.get(frame))
            .map(|track| last_frame(&track.keys))
            .max()
            .unwrap_or_default();
        let pose_motion: &PoseMotion<'_> = &|frame, time| {
            tracks.get(&frame).map_or(
                (VectorD::new(0.0, 0.0, 0.0), QuaternionD::IDENTITY),
                |track| track.motion(time),
            )
        };
        let poses = match simulation {
            Some(simulation) => {
                let disable_rate = |frame: usize, time: f64| {
                    (tracks.get(&frame)).map_or(0.0, |track| track.disable_physics_rate(time))
                };
                simulation.bake(
                    &self.ik,
                    motion.end_frame,
                    self.steps,
                    pose_motion,
                    &disable_rate,
                    budget,
                )?
            }
            None => (self.ik).bake(end_frame, self.steps, pose_motion, budget)?,
        };
        let times = AnimTimes::Unit {
            start: 0.0,
            unit: 1.0 / self.steps as f32,
        };
        Ok((poses.into_iter())
            .map(|(frame, pose)| {
                let key_sets = BakedKeySets {
                    translate: (pose.translates).map(|keys| AnimKeySet {
                        target: AnimTarget::Translate,
                        times: times.clone(),
                        keys: AnimKeys::Vector(keys),
                    }),
                    rotate: (pose.rotates).map(|keys| rotate_key_set(times.clone(), keys)),
                };
                (frame, key_sets)
            })
            .collect())
    }
}

/// VMDファイルの内容から、カメラの動きだけを持つモデルを作ります。`name`はモデルの名前です。
///
/// カメラの動きがあれば、フレーム「Camera000」と、それを動かすアニメーション「Anim000」を作ります。
/// アニメーションには、キーが次の順に5組あります。
///
/// 1. 注視点の位置([`AnimTarget::Translate`])
/// 2. 各軸の回転([`AnimTarget::Rotate`])
/// 3. 注視点からの距離([`AnimTarget::Other`])。カメラが注視点の手前にあれば負です
/// 4. 視野角([`AnimTarget::Other`])。単位は度です
/// 5. 遠近法を使わないか([`AnimTarget::Other`])。使わなければ1です
///
/// ボーンと表情の動きは、[`load_pmd`](super::load_pmd)か[`load_pmx`](super::load_pmx)で、動かすモデルと一緒に読みます。
///
/// # Errors
///
/// - VMDファイルでないとき: [`ModelError::UnknownFormat`]
/// - 途中で終わっているとき: [`ModelError::Corrupted`]
/// - キーの個数が多すぎるとき: [`ModelError::TooLarge`]
/// - メモリが足りないとき: [`ModelError::OutOfMemory`]
pub fn load_vmd(file_image: &[u8], name: &str, options: &LoadModelOptions) -> Result<ModelData> {
    let motion = Motion::parse(file_image)?;
    let mut model = SourceModel {
        name: name.to_owned(),
        ..Default::default()
    };
    let mut set = motion.anim_set(0, false);
    motion.add_camera(&mut model, &mut set, 0, &mut KeyBudget::default())?;
    model.anim_sets.push(set);
    model.build(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn キーの個数の合計を上限まで数える() {
        let error = ModelError::TooLarge {
            reason: "アニメーションのキーの個数",
        };
        let mut budget = KeyBudget::default();
        assert_eq!(budget.keys::<u8>((1 << 24) - 1), Ok(Vec::new()));
        assert_eq!(budget.keys::<u8>(1), Ok(Vec::new()));
        assert_eq!(budget.keys::<u8>(1), Err(error.clone()));
        let mut budget = KeyBudget::default();
        assert_eq!(budget.keys::<u8>(1 << 24), Ok(Vec::new()));
        let mut budget = KeyBudget::default();
        assert_eq!(budget.keys::<u8>((1 << 24) + 1), Err(error.clone()));
        assert_eq!(budget.keys::<u8>(u64::MAX), Err(error));
    }
}
