//! PMDとPMXの剛体とジョイントと、読み込むときの物理演算。

use std::collections::HashMap;

use dxrust_core::math::Vector;

use super::{
    Result,
    mmd::Skeleton,
    mmd_ik::{BakedPose, IkRig, PoseMotion},
    vmd::KeyBudget,
};
use crate::{
    DisablePhysicsNameWordMode,
    Joint,
    LoadModelOptions,
    ModelError,
    Physics,
    RigidBody,
    RigidBodyShape,
    RigidBodyType,
    UsePhysicsMode,
    mv1::reader::Cursor,
    physics::{PhysicsRig, STEPS_PER_SECOND},
    rigid::Rigid,
};

/// ボーンの番号がない剛体が付くボーンと、剛体の動きを反映しないボーンの名前。
const CENTER_BONE: &str = "センター";

/// 計算の量の上限。最も時間のかかる内容で、6分から8分に当たる。動きのファイルごとに数える。
///
/// 剛体が300個、輪のあるスカートのようにジョイントが600個のモデルの、5分の動きの約2倍に当たる。
/// [`PhysicsCalcPrecision`](crate::PhysicsCalcPrecision)で計算を細かくすれば、剛体の計算の上限は、その分だけ増やす。
/// 繰り返す動きは[`LOOP_NUM`]回計算するので、その分だけ短い動きまでになる。
const MAX_WORK: u64 = 1 << 35;

/// 1つの動きの、計算の量の検査。
struct WorkLimit {
    max: u64,
    /// ボーンの姿勢の計算の量。
    pose_work: u64,
    /// 剛体の計算を細かくする倍率。
    division: u64,
    /// 剛体の計算を進める回数。細かくする前の、60分の1秒ごとの回数。
    step_num: u64,
}

impl WorkLimit {
    /// `work`は、`division`倍に細かくした剛体の計算の量。
    fn check(&self, work: u64) -> Result<()> {
        if self.pose_work.saturating_add(work / self.division) > self.max {
            return Err(ModelError::TooLarge {
                reason: "物理演算の計算の量",
            });
        }
        Ok(())
    }

    /// `done`回進めるまでの計算の量`work`から、上限を超えるかを調べる。
    ///
    /// 上限の16分の1を使った後は、それまでの平均のまま進むと上限の2倍を超えるときも、待たせずにエラーにする。
    fn check_progress(&self, work: u64, done: u64) -> Result<()> {
        self.check(work)?;
        if work / self.division < self.max / 16 {
            return Ok(());
        }
        let expected = u128::from(work) * u128::from(self.step_num) / u128::from(done.max(1));
        self.check(u64::try_from(expected / 2).unwrap_or(u64::MAX))
    }
}

/// 動きの始めの姿勢で、剛体が落ち着くまで待つ時間。単位は秒。
const SETTLING_TIME: u32 = 3;

/// 繰り返す動きを、続けて計算する回数。最後の回の結果を使う。
const LOOP_NUM: u32 = 3;

/// 繰り返す動きの終わりを、始めの姿勢に近付けるコマ数。1秒60コマで数える。
const LOOP_BLEND_NUM: u64 = 6;

/// VMDの1コマを、物理演算のコマに分ける数。
const FRAMES_PER_VMD_FRAME: u32 = 2;

/// ファイルに記録された剛体。
pub struct BodyRecord {
    name: String,
    bone: Option<usize>,
    group_index: u8,
    group_target: u16,
    shape: u8,
    /// 大きさ、位置、回転、質量、移動の減衰、回転の減衰、反発力、摩擦力。
    values: [f32; 14],
    body_type: u8,
}

impl BodyRecord {
    /// ボーンの番号より後を読む。
    pub fn read(cursor: &mut Cursor<'_, '_>, name: String, bone: Option<usize>) -> Result<Self> {
        Ok(Self {
            name,
            bone,
            group_index: cursor.u8()?,
            group_target: cursor.u16()?,
            shape: cursor.u8()?,
            values: cursor.floats()?,
            body_type: cursor.u8()?,
        })
    }

    /// `center`は、番号のない剛体が付くボーン。
    fn rigid_body(
        self,
        skeleton: &Skeleton,
        center: Option<usize>,
        is_absolute: bool,
    ) -> Result<RigidBody> {
        let bones = &skeleton.bones;
        let bone = self.bone.or(center);
        let [
            width,
            height,
            depth,
            x,
            y,
            z,
            rotate_x,
            rotate_y,
            rotate_z,
            weight,
            position_damping,
            rotation_damping,
            recoil,
            friction,
        ] = self.values;
        let mut position = Vector::new(x, y, z);
        if is_absolute && let Some(bone) = bone {
            position -= bones[bone].position;
        }
        // 表せない角度は、原典と同じく0とみなす。
        let [x, y, z] =
            [rotate_x, rotate_y, rotate_z].map(|angle| if angle.is_finite() { angle } else { 0.0 });
        Ok(RigidBody {
            name: self.name,
            target_frame: bone.map(|bone| skeleton.frames[bone]),
            group_index: self.group_index.into(),
            group_target: self.group_target.into(),
            shape: RigidBodyShape::from_code(self.shape.into())
                .ok_or(ModelError::corrupted("剛体の形の番号が不正です"))?,
            size: Vector::new(width, height, depth),
            position,
            rotation: Vector::new(x, y, z),
            weight,
            position_damping,
            rotation_damping,
            recoil,
            friction,
            body_type: RigidBodyType::from_code(self.body_type.into())
                .ok_or(ModelError::corrupted("剛体の動かし方の番号が不正です"))?,
            no_copy_to_bone: bone.is_some_and(|bone| bones[bone].name == CENTER_BONE),
        })
    }
}

/// ジョイントの、剛体の番号より後を読む。
pub fn read_joint(
    cursor: &mut Cursor<'_, '_>,
    name: String,
    [rigid_body_a, rigid_body_b]: [Option<usize>; 2],
) -> Result<Joint> {
    Ok(Joint {
        name,
        rigid_body_a,
        rigid_body_b,
        position: cursor.vector()?,
        rotation: cursor.vector()?,
        constrain_position: [cursor.vector()?, cursor.vector()?],
        constrain_rotation: [cursor.vector()?, cursor.vector()?],
        spring_position: cursor.vector()?,
        // 原典は、回転のばねの値を、角度の単位と同じように変換してから使う。
        spring_rotation: cursor.vector()? * std::f32::consts::PI * (1.0 / 180.0),
    })
}

/// ファイルの剛体とジョイントを、フレームの番号で表す。剛体がなければ`None`を返す。
///
/// `is_absolute`は、剛体の位置が、ボーンからではなくモデルの原点からのものか。
pub fn physics(
    bodies: Vec<BodyRecord>,
    joints: Vec<Joint>,
    is_absolute: bool,
    skeleton: &Skeleton,
    options: &LoadModelOptions,
) -> Result<Option<Physics>> {
    if bodies.is_empty() {
        return Ok(None);
    }
    let center = (skeleton.bones.iter()).position(|bone| bone.name == CENTER_BONE);
    let rigid_bodies = (bodies.into_iter())
        .map(|body| body.rigid_body(skeleton, center, is_absolute))
        .collect::<Result<_>>()?;
    Ok(Some(Physics {
        world_gravity: options.physics_world_gravity,
        rigid_bodies,
        joints,
    }))
}

/// VMDファイルの名前で指定する重力です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VmdGravity {
    /// [`LoadModelOptions::load_calc_physics_world_gravity`]での番号。
    Number(usize),
    /// 重力の向き。[`LoadModelOptions::physics_world_gravity`]の絶対値を掛けます。
    Direction(Vector),
}

/// 読み込むときの物理演算の設定。
pub struct MotionPhysics<'a> {
    pub physics: &'a Physics,
    pub options: &'a LoadModelOptions,
}

/// 1つの動きの物理演算。
pub struct Simulation {
    rig: PhysicsRig,
    /// 物理演算で動くフレーム。
    driven: Vec<usize>,
    /// 60分の1秒を分ける回数。
    division: u32,
    is_loop: bool,
    max_work: u64,
}

impl MotionPhysics<'_> {
    /// 動きのファイルの指定に合わせて、物理演算を準備する。動くフレームがなければ`None`を返す。
    pub fn simulation(
        &self,
        ik: &IkRig,
        is_disabled: bool,
        gravity: Option<VmdGravity>,
        is_loop: bool,
    ) -> Result<Option<Simulation>> {
        let options = self.options;
        let uses_words = match options.disable_physics_name_word_mode {
            DisablePhysicsNameWordMode::Always if is_disabled => return Ok(None),
            DisablePhysicsNameWordMode::Always => true,
            DisablePhysicsNameWordMode::DisablePhysicsFileOnly => is_disabled,
        };
        if options.use_physics_mode != UsePhysicsMode::LoadCalc {
            return Ok(None);
        }
        let is_enabled = |body: &RigidBody| {
            let mut words = options.disable_physics_name_words.iter();
            !(uses_words && words.any(|word| body.name.contains(word)))
        };
        let initial = ik.world_poses(&ik.initial_pose());
        let mut rig = PhysicsRig::new(
            self.physics,
            |frame| frame.map_or(Rigid::IDENTITY, |frame| initial[frame]),
            is_enabled,
        )?;
        let base = options.physics_world_gravity;
        rig.world.gravity = match gravity {
            None => Vector::new(0.0, base, 0.0),
            Some(VmdGravity::Number(number)) => (options.load_calc_physics_world_gravity)
                .get(number)
                .copied()
                .unwrap_or_default(),
            Some(VmdGravity::Direction(direction)) => direction * base.abs(),
        }
        .into();
        let mut driven: Vec<_> = rig.driven().map(|(frame, _)| frame).collect();
        driven.sort_unstable();
        driven.dedup();
        Ok((!driven.is_empty()).then(|| Simulation {
            rig,
            driven,
            division: options.physics_calc_precision.division(),
            is_loop,
            max_work: MAX_WORK,
        }))
    }
}

impl Simulation {
    /// 物理演算の結果を加えた、フレームごとの、コマごとの姿勢を計算する。IKと付与も計算する。
    ///
    /// 引数は[`IkRig::bake`]と同じ。`disable_rate`は、フレームの番号と時刻から、物理演算を使わない割合を返す関数。
    pub fn bake(
        mut self,
        ik: &IkRig,
        end_frame: u32,
        steps: u32,
        motion: &PoseMotion<'_>,
        disable_rate: &dyn Fn(usize, f64) -> f64,
        budget: &mut KeyBudget,
    ) -> Result<HashMap<usize, BakedPose>> {
        let frame_num = u64::from(end_frame) * u64::from(FRAMES_PER_VMD_FRAME) + 1;
        // 計算に姿勢が要るフレーム。
        let used = ik.with_ancestors((self.rig.frames()).chain(ik.used_frames().iter().copied()));
        let loop_num = if self.is_loop { LOOP_NUM } else { 1 };
        let calc_num = frame_num * u64::from(loop_num);
        let pose_work = calc_num.saturating_mul(ik.step_num() * 8 + used.len() as u64 * 20);
        let limit = WorkLimit {
            max: self.max_work,
            pose_work,
            division: self.division.into(),
            step_num: u64::from(SETTLING_TIME * STEPS_PER_SECOND) + calc_num - 1,
        };
        // 途中で上限を超えることが分かっていれば、始めない。
        let step_num = limit.step_num.saturating_mul(limit.division);
        limit.check(self.rig.world.min_work(step_num))?;
        let mut done = 0;
        let mut keys = ik.keys(
            &self.driven,
            u64::from(end_frame) * u64::from(steps) + 1,
            budget,
        )?;
        let mut pose = ik.initial_pose();
        let mut world = pose.clone();
        let mut is_driven = vec![false; pose.len()];
        for &frame in &self.driven {
            is_driven[frame] = true;
        }
        let mut first = Vec::new();
        for loop_number in 0..loop_num {
            for number in 0..frame_num {
                let time = number as f64 / f64::from(FRAMES_PER_VMD_FRAME);
                ik.set_motion(&used, time, motion, &mut pose);
                ik.apply_before_physics(&mut pose);
                ik.update_world(&used, &pose, &mut world);
                let base =
                    |frame: Option<usize>| frame.map_or(Rigid::IDENTITY, |frame| world[frame]);
                let step_num = if loop_number == 0 && number == 0 {
                    // 剛体をフレームの姿勢に合わせてから、落ち着くまで進める。
                    self.rig.reset(base);
                    SETTLING_TIME * STEPS_PER_SECOND
                } else {
                    1
                };
                for _ in 0..step_num {
                    let time = 1.0 / f64::from(STEPS_PER_SECOND);
                    self.rig.advance(base, time, self.division);
                    done += 1;
                    limit.check_progress(self.rig.world.work(), done)?;
                }

                for (frame, result) in self.rig.driven() {
                    world[frame] = result;
                }
                // 物理演算で動いた親に合わせて、ほかのフレームを動かし、結果を親の座標に変える。
                for &frame in &used {
                    let parent = ik.parent(frame).map(|parent| world[parent]);
                    let parent = parent.unwrap_or(Rigid::IDENTITY);
                    if is_driven[frame] {
                        let animated = pose[frame];
                        let local = world[frame].relative_to(&parent);
                        let rate = disable_rate(frame, time);
                        pose[frame] = if rate > 0.0 {
                            local.lerp(&animated, rate)
                        } else {
                            local
                        };
                    }
                    world[frame] = pose[frame].then(&parent);
                }

                if loop_number + 1 < loop_num || number * u64::from(steps) % 2 != 0 {
                    continue;
                }
                if self.is_loop {
                    if number == 0 {
                        first = self.driven.iter().map(|&frame| pose[frame]).collect();
                    }
                    // 終わりから始めに戻るときに、姿勢が跳ばないようにする。
                    let last = frame_num - 1;
                    if last >= LOOP_BLEND_NUM && number + LOOP_BLEND_NUM > last {
                        let rate = 1.0 - (last - number) as f64 / LOOP_BLEND_NUM as f64;
                        for (&frame, first) in self.driven.iter().zip(&first) {
                            pose[frame] = pose[frame].lerp(first, rate);
                        }
                    }
                }
                ik.apply_after_physics(&mut pose);
                keys.push(&pose);
            }
        }
        Ok(keys.finish())
    }
}

#[cfg(test)]
mod tests {
    use dxrust_core::math::{QuaternionD, VectorD};

    use super::*;
    use crate::{SourceFrame, loader::mmd_ik::PoseSteps};

    #[test]
    fn 細かく計算するときは剛体の計算の量の上限だけが増える() {
        for division in [1, 32] {
            let limit = |pose_work| WorkLimit {
                max: 10_000,
                pose_work,
                division,
                step_num: 1,
            };
            let work = 9_900 * division;
            assert!(limit(100).check(work).is_ok());
            assert!(limit(101).check(work).is_err());
            assert!(limit(100).check(work + division).is_err());
            assert!(limit(u64::MAX).check(work).is_err());
        }
    }

    #[test]
    fn 平均のまま進むと上限の2倍を超えるときは早くエラーにする() {
        for division in [1, 32] {
            let limit = WorkLimit {
                max: 16_000,
                pose_work: 1_000,
                division,
                step_num: 300,
            };
            // 残りも同じ量なら、剛体の計算は、`1000 * 300 / done`になる。
            let work = 1_000 * division;
            assert!(limit.check_progress(work, 10).is_ok());
            assert!(limit.check_progress(work, 9).is_err());
            // 上限の16分の1までは、始めだけ多いかもしれないので待つ。
            assert!(limit.check_progress(work - 1, 1).is_ok());
            // 終わりまで進んだときの上限は、`max`のまま。
            assert!(limit.check_progress(15_000 * division, 300).is_ok());
            assert!(limit.check_progress(15_001 * division, 300).is_err());
        }
    }

    /// `body_num`個の重なった箱が押し合う、始めからは分からない計算の量を持つ、1秒の動き。
    ///
    /// 接触がないときの、剛体の計算の量も返す。
    fn crowd(
        body_num: usize,
        division: u32,
        is_loop: bool,
        max_work: u64,
    ) -> (Result<HashMap<usize, BakedPose>>, u64) {
        let frames = vec![SourceFrame::default(); body_num];
        let ik = IkRig::new(&frames, PoseSteps::default());
        let boxed = |frame| RigidBody {
            name: String::new(),
            target_frame: Some(frame),
            group_index: 0,
            group_target: 1,
            shape: RigidBodyShape::Box,
            size: Vector::new(1.0, 1.0, 1.0),
            position: Vector::new(0.1 * frame as f32, 0.0, 0.0),
            rotation: Vector::default(),
            weight: 1.0,
            position_damping: 1.0,
            rotation_damping: 1.0,
            recoil: 0.0,
            friction: 0.0,
            body_type: RigidBodyType::Physics,
            no_copy_to_bone: false,
        };
        let physics = Physics {
            world_gravity: 0.0,
            rigid_bodies: (0..body_num).map(boxed).collect(),
            joints: Vec::new(),
        };
        let rig = PhysicsRig::new(&physics, |_| Rigid::IDENTITY, |_| true).expect("作れること");
        // 落ち着くまでの180回と、始めの次のコマからの60回。繰り返す動きは、61コマを3回計算する。
        let min_work = rig
            .world
            .min_work(if is_loop { 180 + 61 * 3 - 1 } else { 240 });
        let simulation = Simulation {
            rig,
            driven: (0..body_num).collect(),
            division,
            is_loop,
            max_work,
        };
        let motion = |_, _| (VectorD::new(0.0, 0.0, 0.0), QuaternionD::IDENTITY);
        let mut budget = KeyBudget::default();
        let result = simulation.bake(&ik, 30, 1, &motion, &|_, _| 0.0, &mut budget);
        (result, min_work)
    }

    #[test]
    fn 始めてから増えた計算の量も調べる() {
        let (result, min_work) = crowd(10, 1, false, u64::MAX);
        assert_eq!(result.expect("上限がなければ計算できること").len(), 10);
        // 接触のない場合の量は、上限の半分より少ない。
        let max_work = min_work * 2;
        assert!(matches!(
            crowd(10, 1, false, max_work).0,
            Err(ModelError::TooLarge {
                reason: "物理演算の計算の量"
            })
        ));
    }

    #[test]
    fn 上限ちょうどの計算の量なら終わりまで計算する() {
        for (division, is_loop, calc_num) in [(1, false, 61), (32, false, 61), (1, true, 61 * 3)] {
            // 1個だけなら接触しないので、始めに分かる量だけになる。姿勢の計算は、
            // 1回が61コマで、1コマに1つのフレーム。
            let (result, min_work) = crowd(1, division, is_loop, u64::MAX);
            assert!(result.is_ok());
            let work = min_work + calc_num * 20;
            assert!(crowd(1, division, is_loop, work).0.is_ok());
            assert!(crowd(1, division, is_loop, work - 1).0.is_err());
        }
    }

    #[test]
    fn 剛体300個とジョイント600個の5分の動きは余裕を持って計算できる() {
        let body = RigidBody {
            name: String::new(),
            target_frame: None,
            group_index: 0,
            group_target: 0,
            shape: RigidBodyShape::Sphere,
            size: Vector::new(1.0, 0.0, 0.0),
            position: Vector::default(),
            rotation: Vector::default(),
            weight: 1.0,
            position_damping: 0.0,
            rotation_damping: 0.0,
            recoil: 0.0,
            friction: 0.0,
            body_type: RigidBodyType::Physics,
            no_copy_to_bone: false,
        };
        // 縦に10個、横に30個の輪になるスカート。
        let vertical = (0..270).map(|index| [index, index + 30]);
        let around = (0..300).map(|index| [index, index / 30 * 30 + (index + 1) % 30]);
        let joints = vertical.chain(around).map(|[a, b]| Joint {
            name: String::new(),
            rigid_body_a: Some(a),
            rigid_body_b: Some(b),
            position: Vector::default(),
            rotation: Vector::default(),
            constrain_position: [Vector::default(); 2],
            constrain_rotation: [Vector::default(); 2],
            spring_position: Vector::default(),
            spring_rotation: Vector::default(),
        });
        let physics = Physics {
            world_gravity: 0.0,
            rigid_bodies: vec![body; 300],
            joints: joints.collect(),
        };
        let rig = PhysicsRig::new(&physics, |_| Rigid::IDENTITY, |_| true).expect("作れること");
        // 接触や、範囲の端に触れた関節で増える分と、姿勢の計算の分を残す。
        assert!(rig.world.min_work(5 * 60 * 60) * 2 <= MAX_WORK);
    }
}
