//! MMDの形式のIKと付与。ボーンの先端を目標に近付ける回転と、別のボーンから写す変形を、コマごとに計算する。

use std::{collections::HashMap, f64::consts::FRAC_PI_2};

use dxrust_core::math::{Quaternion, QuaternionD, RotationOrder, Vector, VectorD};

use super::{Result, vmd::KeyBudget};
use crate::{ModelError, SourceFrame, animation::quaternion_matrix};

/// 計算の手順の回数の上限。動きのファイルごとに数える。
const MAX_STEP_NUM: u64 = 1 << 26;

/// 1つのフレームの、IKを計算する前の姿勢を求める手間。ボーンを1回回転する手間を1とする。
const POSE_STEP_NUM: u64 = 4;

/// 各軸の角度を制限するボーンを1回回転する手間。三角関数の計算が多い。
const LIMITED_TURN_STEP_NUM: u64 = 4;

/// 1つの付与を計算する手間。
const APPEND_STEP_NUM: u64 = 2;

/// 目標とボーンの先端の向きの差が、これより小さければ回転しない。向きの差の2乗で、原典と同じ値。
const ALIGNED_SQUARE_DISTANCE: f64 = 1e-7;

/// 回転と平行移動だけの変換。平行移動は、回転の後にする。
#[derive(Debug, Clone, Copy)]
pub struct Rigid {
    pub rotation: QuaternionD,
    pub translation: VectorD,
}

impl Rigid {
    const IDENTITY: Self = Self {
        rotation: QuaternionD::IDENTITY,
        translation: VectorD::new(0.0, 0.0, 0.0),
    };

    fn apply(&self, point: VectorD) -> VectorD {
        rotate(self.rotation, point) + self.translation
    }

    fn apply_inverse(&self, point: VectorD) -> VectorD {
        rotate(self.rotation.conjugate(), point - self.translation)
    }

    /// この変換の後に、`next`の変換をする。
    fn then(&self, next: &Self) -> Self {
        Self {
            rotation: next.rotation * self.rotation,
            translation: next.apply(self.translation),
        }
    }
}

fn rotate(rotation: QuaternionD, point: VectorD) -> VectorD {
    let axis = VectorD::new(rotation.x, rotation.y, rotation.z);
    let side = axis.cross(point) * 2.0;
    point + side * rotation.w + axis.cross(side)
}

/// ファイルに記録されたIK。ボーンは、フレームの番号で表す。
#[derive(Debug, Clone)]
pub struct Ik {
    /// 目標の位置を表すボーン。
    pub goal: usize,
    /// 目標に近付けるボーン。
    pub target: usize,
    /// 計算を繰り返す回数。
    pub iterations: u32,
    /// 1回に回転する角度の上限を決める値。先端から数えた番号を掛けた値の4倍が上限になる。
    pub limit_angle: f64,
    /// 回転するボーンと、その制限。先端に近い順に並ぶ。
    pub chain: Vec<(usize, Limit)>,
}

/// IKで回転するボーンの制限。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Limit {
    None,
    /// X軸だけで、一方の向きに曲げる。PMDのひざに使う。
    Knee,
    /// 各軸の角度を、範囲に収める。
    Angles {
        min: [f64; 3],
        max: [f64; 3],
    },
}

/// 別のボーンの、初期状態からの変形に、`ratio`を掛けて加える処理。ボーンは、フレームの番号で表す。
#[derive(Debug, Clone, Copy)]
pub struct Append {
    /// 変形を加えるボーン。
    pub frame: usize,
    /// 変形の元のボーン。
    pub source: usize,
    pub ratio: f64,
    /// 回転を加えるか。
    pub rotates: bool,
    /// 移動を加えるか。
    pub translates: bool,
}

/// 姿勢を決める処理。並んだ順に行い、前の結果を後で使う。
#[derive(Debug, Clone)]
pub enum PoseStep {
    Ik(Ik),
    Append(Append),
}

/// 回転するボーン。
struct Link {
    frame: usize,
    /// 1回に回転する角度の上限の、半分の正弦と余弦。上限が1周の半分以上なら、制限しない。
    max_half_turn: Option<(f64, f64)>,
    limit: Limit,
}

struct Solver {
    goal: usize,
    target: usize,
    iterations: u32,
    /// `target`の祖先を、先端に近い順に並べたもの。
    links: Vec<Link>,
}

enum Operation {
    Solve(Solver),
    Append(Append),
}

/// 1つのフレームの、コマごとの姿勢。計算で変わらない部分は`None`になる。
#[derive(Debug, Default)]
pub struct BakedPose {
    /// 親の座標での位置。
    pub translates: Option<Vec<Vector>>,
    pub rotates: Option<Vec<Quaternion>>,
}

/// モデルのIKと付与の処理と、計算に要るフレームの情報。
pub struct IkRig {
    parents: Vec<Option<usize>>,
    /// 親の座標での、動かす前の位置。
    translates: Vec<VectorD>,
    operations: Vec<Operation>,
    /// 計算に位置か回転が要るフレーム。
    used: Vec<usize>,
    /// 計算で回転が変わるフレーム。
    rotated: Vec<usize>,
    /// 計算で位置が変わるフレーム。
    translated: Vec<usize>,
    /// 1コマの計算の手順の回数。
    step_num: u64,
}

impl IkRig {
    /// `frames`は、親の直後に子孫が続く順に並ぶこと。`steps`は、計算する順に並べる。
    pub fn new(frames: &[SourceFrame], steps: Vec<PoseStep>) -> Self {
        let parents: Vec<_> = frames.iter().map(|frame| frame.parent).collect();
        // 子孫の範囲の終わり。子孫は親より後ろに続く。
        let mut ends: Vec<_> = (1..=frames.len()).collect();
        let mut depths = vec![1_u64; frames.len()];
        for frame in (0..frames.len()).rev() {
            if let Some(parent) = parents[frame] {
                ends[parent] = ends[parent].max(ends[frame]);
            }
        }
        for frame in 0..frames.len() {
            if let Some(parent) = parents[frame] {
                depths[frame] = depths[parent] + 1;
            }
        }
        let mut step_num = 0_u64;
        let mut is_used = vec![false; frames.len()];
        // 付与に要るフレーム。IKで祖先をたどる処理は`is_used`が真の所で止まるので、祖先が要らないこれらは、最後に加える。
        let mut appended = Vec::new();
        let mut is_rotated = vec![false; frames.len()];
        let mut is_translated = vec![false; frames.len()];
        let mut operations = Vec::new();
        for step in steps {
            let ik = match step {
                PoseStep::Ik(ik) => ik,
                PoseStep::Append(append) => {
                    // 自身から写す指定は、原典の回転の付与と同じく使わない。
                    if append.source != append.frame && append.ratio.is_finite() {
                        step_num = step_num.saturating_add(APPEND_STEP_NUM);
                        appended.extend([append.frame, append.source]);
                        is_rotated[append.frame] |= append.rotates;
                        is_translated[append.frame] |= append.translates;
                        operations.push(Operation::Append(append));
                    }
                    continue;
                }
            };
            // 非数も0にする。
            let limit_angle = ik.limit_angle.max(0.0);
            let mut links: Vec<_> = (1_u32..)
                .zip(&ik.chain)
                // ターゲットを動かさないボーンは、回転しても意味がない。
                .filter(|&(_, &(frame, _))| frame < ik.target && ik.target < ends[frame])
                .map(|(number, &(frame, limit))| {
                    // 角度の半分の上限。
                    let max_half_angle = limit_angle * f64::from(number) * 2.0;
                    Link {
                        frame,
                        max_half_turn: (max_half_angle < FRAC_PI_2)
                            .then(|| max_half_angle.sin_cos()),
                        limit,
                    }
                })
                .collect();
            // 祖先どうしでは、先端に近いほど番号が大きい。
            links.sort_by_key(|link| std::cmp::Reverse(link.frame));
            links.dedup_by_key(|link| link.frame);
            if links.is_empty() || limit_angle == 0.0 {
                continue;
            }
            let turn_step_num: u64 = (links.iter())
                .map(|link| match link.limit {
                    Limit::None | Limit::Knee => 1,
                    Limit::Angles { .. } => LIMITED_TURN_STEP_NUM,
                })
                .sum();
            step_num = step_num
                .saturating_add(depths[ik.goal] + depths[ik.target])
                .saturating_add(u64::from(ik.iterations).saturating_mul(turn_step_num));
            for end in [ik.goal, ik.target] {
                let mut current = Some(end);
                while let Some(frame) = current.filter(|&frame| !is_used[frame]) {
                    is_used[frame] = true;
                    current = parents[frame];
                }
            }
            for link in &links {
                is_rotated[link.frame] = true;
            }
            operations.push(Operation::Solve(Solver {
                goal: ik.goal,
                target: ik.target,
                iterations: ik.iterations,
                links,
            }));
        }
        for frame in appended {
            is_used[frame] = true;
        }
        let numbers = |flags: Vec<bool>| -> Vec<_> {
            (0..flags.len()).filter(|&frame| flags[frame]).collect()
        };
        let used = numbers(is_used);
        Self {
            parents,
            translates: frames.iter().map(|frame| frame.translate.into()).collect(),
            operations,
            step_num: step_num.saturating_add(used.len() as u64 * POSE_STEP_NUM),
            used,
            rotated: numbers(is_rotated),
            translated: numbers(is_translated),
        }
    }

    /// 計算に位置か回転が要るフレーム。
    pub fn used_frames(&self) -> &[usize] {
        &self.used
    }

    /// 0コマ目から`end_frame`コマ目までを、1コマを`steps`個に分けて計算し、変わる部分をフレームごとに返す。
    ///
    /// `motion`は、フレームの番号と時刻から、計算する前の、位置の変化と回転を返す関数。
    pub fn bake(
        &self,
        end_frame: u32,
        steps: u32,
        motion: impl Fn(usize, f64) -> (VectorD, QuaternionD),
        budget: &mut KeyBudget,
    ) -> Result<HashMap<usize, BakedPose>> {
        if self.operations.is_empty() {
            return Ok(HashMap::new());
        }
        let num = u64::from(end_frame) * u64::from(steps) + 1;
        if num.saturating_mul(self.step_num) > MAX_STEP_NUM {
            return Err(ModelError::TooLarge {
                reason: "IKと付与の計算の量",
            });
        }
        let mut rotates = Vec::with_capacity(self.rotated.len());
        for &frame in &self.rotated {
            rotates.push((frame, budget.keys(num)?));
        }
        let mut translates = Vec::with_capacity(self.translated.len());
        for &frame in &self.translated {
            translates.push((frame, budget.keys(num)?));
        }
        let mut pose: Vec<_> = (self.translates.iter())
            .map(|&translation| Rigid {
                translation,
                ..Rigid::IDENTITY
            })
            .collect();
        for index in 0..num {
            let time = index as f64 / f64::from(steps);
            for &frame in &self.used {
                let (offset, rotation) = motion(frame, time);
                pose[frame] = Rigid {
                    rotation,
                    translation: self.translates[frame] + offset,
                };
            }
            for operation in &self.operations {
                match operation {
                    Operation::Solve(solver) => self.solve(solver, &mut pose),
                    Operation::Append(append) => self.append(append, &mut pose),
                }
            }
            for (frame, keys) in &mut rotates {
                keys.push(pose[*frame].rotation.to_f32());
            }
            for (frame, keys) in &mut translates {
                keys.push(pose[*frame].translation.to_f32());
            }
        }
        let mut results: HashMap<_, BakedPose> = HashMap::new();
        for (frame, keys) in rotates {
            results.entry(frame).or_default().rotates = Some(keys);
        }
        for (frame, keys) in translates {
            results.entry(frame).or_default().translates = Some(keys);
        }
        Ok(results)
    }

    /// `append`の変形を、`pose`に加える。
    fn append(&self, append: &Append, pose: &mut [Rigid]) {
        let source = pose[append.source];
        let target = &mut pose[append.frame];
        if append.rotates
            && let Some(rotation) = scale_rotation(source.rotation, append.ratio)
                .and_then(|rotation| normalize(target.rotation * rotation))
        {
            target.rotation = rotation;
        }
        if append.translates {
            let offset = source.translation - self.translates[append.source];
            target.translation += offset * append.ratio;
        }
    }

    /// `solver`のボーンの回転を、`pose`に書く。
    fn solve(&self, solver: &Solver, pose: &mut [Rigid]) {
        // `transform`の後に、`frame`から最上位か`end`の前までの変換をする。
        let to_ancestor =
            |pose: &[Rigid], mut transform: Rigid, mut frame: Option<usize>, end: Option<usize>| {
                while frame != end
                    && let Some(index) = frame
                {
                    transform = transform.then(&pose[index]);
                    frame = self.parents[index];
                }
                transform
            };
        let goal = to_ancestor(pose, Rigid::IDENTITY, Some(solver.goal), None).translation;
        // 1つ前のボーンの親の座標から、ボーンの座標への変換。最初のものは、ターゲットの座標からの変換。
        let mut lowers = Vec::with_capacity(solver.links.len());
        let mut current = Some(solver.target);
        for link in &solver.links {
            lowers.push(to_ancestor(
                pose,
                Rigid::IDENTITY,
                current,
                Some(link.frame),
            ));
            current = self.parents[link.frame];
        }
        let goal = to_ancestor(pose, Rigid::IDENTITY, current, None).apply_inverse(goal);

        // ボーンの親の座標での、目標の位置。
        let mut goals = vec![goal; solver.links.len()];
        for iteration in 0..solver.iterations {
            let is_first_half = iteration < solver.iterations / 2;
            for index in (1..solver.links.len()).rev() {
                let local = pose[solver.links[index].frame].apply_inverse(goals[index]);
                goals[index - 1] = lowers[index].apply_inverse(local);
            }
            let mut is_rotated = false;
            // ボーンの座標での、ターゲットの位置。先端から順に、親の座標に変える。
            let mut target = VectorD::new(0.0, 0.0, 0.0);
            for ((link, lower), &goal) in solver.links.iter().zip(&lowers).zip(&goals) {
                target = lower.apply(target);
                let local = &mut pose[link.frame];
                let from = rotate(local.rotation, target);
                let to = goal - local.translation;
                if let Some(rotation) = turn(local.rotation, from, to, link, is_first_half) {
                    local.rotation = rotation;
                    is_rotated = true;
                }
                target = local.apply(target);
            }
            if !is_rotated {
                break;
            }
        }
    }
}

/// `from`を`to`に向ける回転を、`rotation`に加える。向きがそろっているか、決まらなければ`None`を返す。
///
/// 角度を制限するボーンでは、繰り返しの前半(`is_first_half`)で、制限の範囲の中で大きく動かす。
fn turn(
    rotation: QuaternionD,
    from: VectorD,
    to: VectorD,
    link: &Link,
    is_first_half: bool,
) -> Option<QuaternionD> {
    let from = from.normalize()?;
    let to = to.normalize()?;
    let square_distance = (from - to).square_size();
    if square_distance < ALIGNED_SQUARE_DISTANCE {
        return None;
    }
    // 長さが1の2つのベクトルの差と和の長さは、成す角の半分の正弦と余弦の2倍。
    let half_turn = (square_distance.sqrt() / 2.0, (from + to).size() / 2.0);
    let (sin, cos) = match link.max_half_turn {
        Some(max) if max.0 < half_turn.0 => max,
        _ => half_turn,
    };
    let cross = from.cross(to);
    let single_axis = match link.limit {
        Limit::None => None,
        Limit::Knee => Some(0),
        Limit::Angles { min, max } => {
            let is_fixed = |axis: usize| min[axis] == 0.0 && max[axis] == 0.0;
            // 3つの軸のうち2つを回さないなら、残りの軸だけで回す。
            [(0, 1, 2), (1, 0, 2), (2, 0, 1)]
                .into_iter()
                .find(|&(_, first, second)| is_fixed(first) && is_fixed(second))
                .map(|(axis, ..)| axis)
                .filter(|_| is_first_half)
        }
    };
    let axis = if let Some(axis) = single_axis {
        let sign = |index, value: f64| match (index == axis, value >= 0.0) {
            (false, _) => 0.0,
            (true, true) => 1.0,
            (true, false) => -1.0,
        };
        VectorD::new(sign(0, cross.x), sign(1, cross.y), sign(2, cross.z))
    } else if cross.square_size() > 0.0 {
        cross
    } else {
        // 反対向きなら、垂直な軸のどれで回転してもよい。
        let base = if from.x.abs() < 0.5 {
            VectorD::new(1.0, 0.0, 0.0)
        } else {
            VectorD::new(0.0, 1.0, 0.0)
        };
        from.cross(base)
    };
    let axis = axis.normalize()? * sin;
    let rotation = QuaternionD::new(axis.x, axis.y, axis.z, cos) * rotation;
    // 掛け算を繰り返しても、長さを1に保つ。
    let mut rotation = normalize(rotation)?;
    match link.limit {
        Limit::None => Some(rotation),
        Limit::Knee => {
            let QuaternionD { x, y, z, w } = rotation;
            // ひざは、逆に曲げない。
            if y * z - x * w < 0.0 {
                rotation.x = -x;
            }
            Some(rotation)
        }
        Limit::Angles { min, max } => normalize(limit_angles(rotation, min, max, is_first_half)),
    }
}

/// 回転を3つの軸の角度に分け、それぞれを`min`から`max`までに収める。
///
/// `reflects`が真なら、範囲の外に出た角度を、端で折り返す。折り返しても範囲に入らなければ、端の値にする。
fn limit_angles(
    rotation: QuaternionD,
    min: [f64; 3],
    max: [f64; 3],
    reflects: bool,
) -> QuaternionD {
    let limit = |axis: usize, mut angle: f64| {
        let (min, max) = (min[axis], max[axis]);
        if angle < min {
            let reflected = 2.0 * min - angle;
            angle = if reflects && reflected <= max {
                reflected
            } else {
                min
            };
        }
        if angle > max {
            let reflected = 2.0 * max - angle;
            angle = if reflects && reflected >= min {
                reflected
            } else {
                max
            };
        }
        angle
    };
    // 2番目に回す軸の角度は、90度までしか表せないので、制限が90度より小さい軸を選ぶ。
    let is_second = |axis: usize| min[axis] > -FRAC_PI_2 && max[axis] < FRAC_PI_2;
    let order = if is_second(0) {
        RotationOrder::Zxy
    } else if is_second(1) {
        RotationOrder::Xyz
    } else {
        RotationOrder::Yzx
    };
    let angles = quaternion_matrix(rotation).euler_angles(order);
    let half_turns =
        [(0, angles.x), (1, angles.y), (2, angles.z)].map(|(axis, angle)| limit(axis, angle) / 2.0);
    order
        .axes()
        .into_iter()
        .fold(QuaternionD::IDENTITY, |rotation, axis| {
            let (sin, cos) = half_turns[axis].sin_cos();
            let mut part = [0.0; 3];
            part[axis] = sin;
            let [x, y, z] = part;
            QuaternionD::new(x, y, z, cos) * rotation
        })
}

/// 回転の角度を`ratio`倍にする。180度以下で回る向きを使う。
fn scale_rotation(QuaternionD { x, y, z, w }: QuaternionD, ratio: f64) -> Option<QuaternionD> {
    let sin = (x * x + y * y + z * z).sqrt();
    let half_angle = sin.atan2(w.abs());
    let (scaled_sin, cos) = (half_angle * ratio).sin_cos();
    let sign = if w < 0.0 { -1.0 } else { 1.0 };
    let scale = if sin > 0.0 {
        sign * scaled_sin / sin
    } else {
        0.0
    };
    normalize(QuaternionD::new(x * scale, y * scale, z * scale, cos))
}

/// 長さを1にする。長さが0か、有限でなければ`None`を返す。
pub fn normalize(QuaternionD { x, y, z, w }: QuaternionD) -> Option<QuaternionD> {
    let size = (x * x + y * y + z * z + w * w).sqrt();
    size.is_normal()
        .then(|| QuaternionD::new(x / size, y / size, z / size, w / size))
}
