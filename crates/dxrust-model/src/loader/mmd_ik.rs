//! MMDの形式のIK。ボーンの先端を目標に近付ける回転を、コマごとに計算する。

use std::f64::consts::FRAC_PI_2;

use dxrust_core::math::{Quaternion, QuaternionD, VectorD};

use super::{Result, vmd::KeyBudget};
use crate::{ModelError, SourceFrame};

/// 計算の手順の回数の上限。動きのファイルごとに数える。
const MAX_STEP_NUM: u64 = 1 << 26;

/// 1つのフレームの、IKを計算する前の姿勢を求める手間。ボーンを1回回転する手間を1とする。
const POSE_STEP_NUM: u64 = 4;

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
    pub iterations: u16,
    /// 1回に回転する角度の上限を決める値。
    pub limit_angle: f32,
    /// 回転するボーン。先端に近い順に並ぶ。
    pub chain: Vec<usize>,
}

/// 回転するボーン。
struct Link {
    frame: usize,
    /// 1回に回転する角度の上限の、半分の正弦と余弦。上限が1周の半分以上なら、制限しない。
    max_half_turn: Option<(f64, f64)>,
}

struct Solver {
    goal: usize,
    target: usize,
    iterations: u16,
    /// `target`の祖先を、先端に近い順に並べたもの。
    links: Vec<Link>,
}

/// モデルのIKと、計算に要るフレームの情報。
pub struct IkRig {
    parents: Vec<Option<usize>>,
    /// 親の座標での、動かす前の位置。
    translates: Vec<VectorD>,
    /// X軸だけで、一方の向きに曲げるフレーム。
    is_knee: Vec<bool>,
    solvers: Vec<Solver>,
    /// 計算に位置が要るフレーム。
    used: Vec<usize>,
    /// IKで回転するフレーム。
    moved: Vec<usize>,
    /// 1コマの計算の手順の回数。
    step_num: u64,
}

impl IkRig {
    /// `frames`は、親の直後に子孫が続く順に並ぶこと。`iks`は、計算する順に並べる。
    pub fn new(frames: &[SourceFrame], iks: Vec<Ik>) -> Self {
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
        let mut step_num = 0;
        let mut is_used = vec![false; frames.len()];
        let mut is_moved = vec![false; frames.len()];
        let mut solvers = Vec::new();
        for ik in iks {
            // 非数も0にする。
            let limit_angle = f64::from(ik.limit_angle).max(0.0);
            let mut links: Vec<_> = (1_u16..)
                .zip(&ik.chain)
                // ターゲットを動かさないボーンは、回転しても意味がない。
                .filter(|&(_, &frame)| frame < ik.target && ik.target < ends[frame])
                .map(|(number, &frame)| {
                    // 角度の半分の上限。
                    let max_half_angle = limit_angle * f64::from(number) * 2.0;
                    Link {
                        frame,
                        max_half_turn: (max_half_angle < FRAC_PI_2)
                            .then(|| max_half_angle.sin_cos()),
                    }
                })
                .collect();
            // 祖先どうしでは、先端に近いほど番号が大きい。
            links.sort_by_key(|link| std::cmp::Reverse(link.frame));
            links.dedup_by_key(|link| link.frame);
            if links.is_empty() || limit_angle == 0.0 {
                continue;
            }
            step_num +=
                depths[ik.goal] + depths[ik.target] + u64::from(ik.iterations) * links.len() as u64;
            for end in [ik.goal, ik.target] {
                let mut current = Some(end);
                while let Some(frame) = current.filter(|&frame| !is_used[frame]) {
                    is_used[frame] = true;
                    current = parents[frame];
                }
            }
            for link in &links {
                is_moved[link.frame] = true;
            }
            solvers.push(Solver {
                goal: ik.goal,
                target: ik.target,
                iterations: ik.iterations,
                links,
            });
        }
        let numbers = |flags: Vec<bool>| -> Vec<_> {
            (0..flags.len()).filter(|&frame| flags[frame]).collect()
        };
        let used = numbers(is_used);
        Self {
            parents,
            translates: frames.iter().map(|frame| frame.translate.into()).collect(),
            is_knee: (frames.iter())
                .map(|frame| frame.name.contains("ひざ"))
                .collect(),
            solvers,
            step_num: step_num + used.len() as u64 * POSE_STEP_NUM,
            used,
            moved: numbers(is_moved),
        }
    }

    /// 計算に位置が要るフレーム。
    pub fn used_frames(&self) -> &[usize] {
        &self.used
    }

    /// 0コマ目から`end_frame`コマ目までを、1コマを`steps`個に分けて計算し、フレームごとの回転を返す。
    ///
    /// `motion`は、フレームの番号と時刻から、IKを計算する前の、位置の変化と回転を返す関数。
    pub fn bake(
        &self,
        end_frame: u32,
        steps: u32,
        motion: impl Fn(usize, f64) -> (VectorD, QuaternionD),
        budget: &mut KeyBudget,
    ) -> Result<Vec<(usize, Vec<Quaternion>)>> {
        if self.moved.is_empty() {
            return Ok(Vec::new());
        }
        let num = u64::from(end_frame) * u64::from(steps) + 1;
        if num.saturating_mul(self.step_num) > MAX_STEP_NUM {
            return Err(ModelError::TooLarge {
                reason: "IKの計算の量",
            });
        }
        let mut results = Vec::with_capacity(self.moved.len());
        for &frame in &self.moved {
            results.push((frame, budget.keys(num)?));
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
            for solver in &self.solvers {
                self.solve(solver, &mut pose);
            }
            for (frame, rotations) in &mut results {
                rotations.push(pose[*frame].rotation.to_f32());
            }
        }
        Ok(results)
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
        for _ in 0..solver.iterations {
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
                if let Some(rotation) =
                    turn(local.rotation, from, to, link, self.is_knee[link.frame])
                {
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
fn turn(
    rotation: QuaternionD,
    from: VectorD,
    to: VectorD,
    link: &Link,
    is_knee: bool,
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
    let axis = if is_knee {
        VectorD::new(if cross.x >= 0.0 { 1.0 } else { -1.0 }, 0.0, 0.0)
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
    let QuaternionD { mut x, y, z, w } = QuaternionD::new(axis.x, axis.y, axis.z, cos) * rotation;
    // ひざは、逆に曲げない。
    if is_knee && y * z - x * w < 0.0 {
        x = -x;
    }
    // 掛け算を繰り返しても、長さを1に保つ。
    normalize(QuaternionD::new(x, y, z, w))
}

/// 長さを1にする。長さが0か、有限でなければ`None`を返す。
pub fn normalize(QuaternionD { x, y, z, w }: QuaternionD) -> Option<QuaternionD> {
    let size = (x * x + y * y + z * z + w * w).sqrt();
    size.is_normal()
        .then(|| QuaternionD::new(x / size, y / size, z / size, w / size))
}
