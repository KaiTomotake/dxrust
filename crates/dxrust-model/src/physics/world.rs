//! 剛体の運動の計算。
//!
//! 1回の計算は、次の順に進む。
//!
//! 1. 重力と減衰で速度を変え、その速度で触れ得る接点を探す。
//! 2. ジョイントと接点の条件を満たす速度を、力積を順に加えて繰り返し求める。範囲の外に出た分を戻す速度も加える。
//!    木の形につながるジョイントの条件は、すべて同時に解く([`Forest`])。輪を作るジョイントは、1つずつ、6つの軸の条件を
//!    同時に解く([`JointRows`])。
//! 3. 剛体を動かす。
//! 4. 範囲の外に出た分を戻すために加えた速度を、力積を順に加えて取り除く。
//! 5. ぶつかった剛体を跳ね返らせる。
//!
//! ばねは、固いばねでも発散しないように、固さと時間の刻みに応じて、動いた後の位置で力を決める割合を増やす。

use std::f64::consts::{PI, TAU};

use dxrust_core::math::{QuaternionD, VectorD};

use super::{
    contact::{Collider, Point, Points, collide},
    forest::{Forest, ForestSolver},
    joint::{JointRows, Limit, Spring, State},
    math::{Basis, Symmetric, tangents},
    shape::Shape,
};
use crate::rigid::{Rigid, normalize, rotate, rotation_vector};

const ZERO: VectorD = VectorD::new(0.0, 0.0, 0.0);

/// 1回の計算を、さらに分ける回数。
///
/// 重い鎖のように、強く引かれるジョイントが並ぶと、短い周期の揺れが起きる。60分の1秒の刻みでは、この揺れが
/// 収まらずに大きくなる。同じ計算の量なら、繰り返しの回数より、分ける回数を増やす方がずれが小さい。
///
/// 小さな剛体が重い剛体を長い腕で支える鎖では、この回数でも、揺れが収まらずに残ることがある。隣り合う剛体の質量が
/// 100倍より大きく違う鎖では、つなぎ目が離れたり、飛び散ったりすることもある。
const SUBSTEP_NUM: u32 = 4;

/// 動かす前に、力積を加える繰り返しの回数。
const ITERATION_NUM: usize = 2;

/// 動かした後に、力積を加える繰り返しの回数。少ないと、重なりを戻すために加えた速度が残る。
const RELAX_ITERATION_NUM: usize = 2;

/// 範囲の外に出た長さや角度のうち、1回の計算で戻す割合。
const CORRECTION_RATE: f64 = 0.2;

/// 重なりを戻す速さの上限。1秒に、剛体の厚みの何倍動くか。深く重なった剛体が飛び出すのを防ぐ。
const MAX_SEPARATION_RATE: f64 = 1.0;

/// 戻さない重なり。剛体の厚みに対する割合。触れたり離れたりを繰り返して、積んだ剛体が少しずつずれるのを抑える。
const CONTACT_SLOP: f64 = 0.002;

/// ばねの、角振動数と時間の刻みの積の2乗がこの値を超えると、動いた後の位置で力を決める割合を増やす。
const STIFF_SPRING: f64 = 0.5;

/// 1回の計算で調べる、触れ得る剛体の組の個数の上限。
const MAX_PAIR_NUM: usize = 1 << 15;

// 計算の量。数え方は[`World::work`]を参照。

/// 1回の計算での、剛体ごとの量。
const BODY_WORK: u64 = 20;
/// 1回の計算での、ジョイントごとの量。力積を加える計算は除く。
const JOINT_WORK: u64 = 100;
/// 木の剛体を1回解く量。
const NODE_WORK: u64 = 60;
/// 輪を作るジョイントを1回解く量。
const LOOP_WORK: u64 = 40;
/// 触れ得る剛体の組ごとの量。
const PAIR_WORK: u64 = 100;
/// 接点の準備の量と、接点を1回解く量。
const CONTACT_WORK: [u64; 2] = [40, 5];

/// 位置と速度の大きさの上限。これを超えるのは、値が壊れたモデルだけである。
const MAX_VALUE: f64 = 1e15;

/// 剛体の性質。
#[derive(Debug, Clone, Copy)]
pub struct BodySetting {
    pub shape: Shape,
    /// 質量。0なら、力で動かず、[`World::advance`]に渡す姿勢に従う。
    pub mass: f64,
    pub linear_damping: f64,
    pub angular_damping: f64,
    pub restitution: f64,
    pub friction: f64,
    /// 属するグループのビット。
    pub group: u32,
    /// 衝突するグループのビット。
    pub mask: u32,
}

/// 剛体の中心と、軸の向き。
#[derive(Debug, Clone, Copy)]
pub struct Body {
    setting: BodySetting,
    pose: Rigid,
    linear: VectorD,
    angular: VectorD,
    inverse_mass: f64,
    /// 剛体の軸ごとの、慣性モーメントの逆数。
    inverse_inertia: [f64; 3],
    basis: Basis,
    /// 質量と、軸ごとの慣性モーメントの、逆数の平方根。
    scale: (f64, [f64; 3]),
    /// ワールド座標での、慣性モーメントの逆行列。
    world_inverse_inertia: Symmetric,
}

impl Body {
    fn is_dynamic(&self) -> bool {
        self.inverse_mass > 0.0
    }

    /// 位置と速度を、計算に使えるか。
    fn is_usable(&self) -> bool {
        let is_small = |vector: VectorD| vector.size() <= MAX_VALUE;
        is_small(self.pose.translation)
            && is_small(self.linear)
            && is_small(self.angular)
            && normalize(self.pose.rotation).is_some()
    }

    fn stop(&mut self) {
        self.linear = ZERO;
        self.angular = ZERO;
    }

    fn update_basis(&mut self) {
        self.basis = Basis::new(self.pose.rotation);
        self.world_inverse_inertia = if self.is_dynamic() {
            self.basis.scaled(self.inverse_inertia)
        } else {
            Symmetric::ZERO
        };
    }

    fn collider(&self) -> Collider {
        Collider {
            shape: self.setting.shape,
            position: self.pose.translation,
            basis: self.basis,
        }
    }

    /// 速度に掛けるベクトルを、質量と慣性モーメントが1になるように変えた速度に掛けるものに変える。
    ///
    /// 変えた速度の成分は、移動のX、Y、Zと、剛体の軸の周りの回転のX、Y、Zの順に並ぶ。
    pub fn scale_row(&self, linear: VectorD, angular: VectorD) -> [f64; 6] {
        let (mass, inertia) = self.scale;
        let VectorD { x, y, z } = linear * mass;
        let [turn_x, turn_y, turn_z] = self.basis.apply_inverse(angular);
        let [scale_x, scale_y, scale_z] = inertia;
        [
            x,
            y,
            z,
            turn_x * scale_x,
            turn_y * scale_y,
            turn_z * scale_z,
        ]
    }

    /// [`Body::scale_row`]で変えた座標での、速度の変化を加える。
    pub fn add_scaled(&mut self, &[x, y, z, turn_x, turn_y, turn_z]: &[f64; 6]) {
        let (mass, [scale_x, scale_y, scale_z]) = self.scale;
        self.linear += VectorD::new(x, y, z) * mass;
        self.angular += (self.basis).apply([turn_x * scale_x, turn_y * scale_y, turn_z * scale_z]);
    }

    /// 1秒動く間に、形のどこかが動く長さの上限。
    fn reach(&self, extent: VectorD) -> f64 {
        self.linear.size() + self.angular.size() * extent.size()
    }
}

/// ジョイントの性質。各軸の値は、移動のX、Y、Z、回転のX、Y、Zの順に並ぶ。
#[derive(Debug, Clone, Copy)]
pub struct JointSetting {
    pub bodies: [usize; 2],
    /// 1つ目と2つ目の剛体の座標での、ジョイントの位置と向き。
    pub frames: [Rigid; 2],
    /// 動ける範囲。`None`なら制限しない。
    pub limits: [Option<(f64, f64)>; 6],
    /// ばねの固さ。0なら、ばねはない。
    pub springs: [f64; 6],
}

struct Joint {
    setting: JointSetting,
    /// 前の計算で、制限に触れた軸。
    states: [State; 6],
}

/// 2つの剛体の速度の1つの成分と、それを変える力積。
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub bodies: [usize; 2],
    /// 2つ目の剛体に加える力積の向き。1つ目の剛体には逆に加える。
    pub linear: VectorD,
    /// 剛体ごとの、力積による回転の軸。
    pub angular: [VectorD; 2],
    /// `angular`に、慣性モーメントの逆行列を掛けたもの。
    pub turned: [VectorD; 2],
    pub inverse_masses: [f64; 2],
    /// 力積が1のときの速度の変化。
    pub response: f64,
    impulse: f64,
}

impl Row {
    fn new(bodies: &[Body], pair: [usize; 2], linear: VectorD, angular: [VectorD; 2]) -> Self {
        let [a, b] = pair.map(|index| &bodies[index]);
        let turned = [
            a.world_inverse_inertia.apply(angular[0]),
            b.world_inverse_inertia.apply(angular[1]),
        ];
        let inverse_masses = [a.inverse_mass, b.inverse_mass];
        Self {
            bodies: pair,
            linear,
            angular,
            turned,
            inverse_masses,
            response: linear.square_size() * (a.inverse_mass + b.inverse_mass)
                + angular[0].dot(turned[0])
                + angular[1].dot(turned[1]),
            impulse: 0.0,
        }
    }

    pub fn velocity(&self, bodies: &[Body]) -> f64 {
        let [a, b] = self.bodies.map(|index| &bodies[index]);
        self.linear.dot(b.linear - a.linear) + self.angular[1].dot(b.angular)
            - self.angular[0].dot(a.angular)
    }

    /// `impulse`だけ力積を加える。`self.impulse`は変えない。
    pub fn push(&self, bodies: &mut [Body], impulse: f64) {
        let [a, b] = self.bodies;
        let [mass_a, mass_b] = self.inverse_masses;
        let first = &mut bodies[a];
        first.linear -= self.linear * (impulse * mass_a);
        first.angular -= self.turned[0] * impulse;
        let second = &mut bodies[b];
        second.linear += self.linear * (impulse * mass_b);
        second.angular += self.turned[1] * impulse;
    }

    /// 加えた力積の合計を`impulse`にする。
    fn set_impulse(&mut self, bodies: &mut [Body], impulse: f64) {
        let difference = impulse - self.impulse;
        if difference != 0.0 && difference.is_finite() {
            self.impulse = impulse;
            self.push(bodies, difference);
        }
    }
}

struct ContactRow {
    normal: Row,
    tangents: [Row; 2],
    distance: f64,
    friction: f64,
    restitution: f64,
    /// 2つの剛体の薄い方の、中心から表面までの長さ。
    thickness: f64,
    /// 力積を加える前の、近付く速さ。
    approach: f64,
    /// 次の計算で同じ接点を見付けるための、1つ目の剛体の座標での位置。
    anchor: [f64; 3],
}

impl ContactRow {
    fn solve(&mut self, bodies: &mut [Body], inverse_step: f64, correction: f64) {
        let max = self.normal.impulse * self.friction;
        let mut impulses = [0.0; 2];
        for (impulse, row) in impulses.iter_mut().zip(&self.tangents) {
            *impulse = row.impulse - row.velocity(bodies) / row.response;
        }
        let size = impulses[0].hypot(impulses[1]);
        let scale = if size > max { max / size } else { 1.0 };
        for (row, impulse) in self.tangents.iter_mut().zip(impulses) {
            row.set_impulse(bodies, impulse * scale);
        }

        let target = if self.distance >= 0.0 {
            -self.distance * inverse_step
        } else {
            let depth = (-self.distance - self.thickness * CONTACT_SLOP).max(0.0);
            (depth * correction * inverse_step).min(self.thickness * MAX_SEPARATION_RATE)
        };
        self.push_apart(bodies, target);
    }

    /// 離れる速さが`target`以上になるように、押す向きだけに力積を加える。
    fn push_apart(&mut self, bodies: &mut [Body], target: f64) {
        let row = &mut self.normal;
        let impulse = row.impulse + (target - row.velocity(bodies)) / row.response;
        row.set_impulse(bodies, impulse.max(0.0));
    }
}

/// 前の計算の接点。
struct ContactMemory {
    bodies: [usize; 2],
    anchor: [f64; 3],
    normal: f64,
    /// 摩擦の力積。
    tangent: VectorD,
}

/// 剛体とジョイントの集まり。
pub struct World {
    bodies: Vec<Body>,
    joints: Vec<Joint>,
    forest: Forest,
    pub gravity: VectorD,
    /// 剛体の番号の順に並ぶ。
    contacts: Vec<ContactMemory>,
    /// 計算の量。[`World::work`]を参照。
    work: u64,
}

impl World {
    /// `bodies`は、剛体の性質と、最初の姿勢。`joints`の剛体の番号は、異なる2つの剛体を表すこと。
    pub fn new(bodies: Vec<(BodySetting, Rigid)>, joints: Vec<JointSetting>) -> Self {
        let inverse = |value: f64| {
            let inverse = 1.0 / value;
            if value > 0.0 && inverse.is_finite() {
                inverse
            } else {
                0.0
            }
        };
        let bodies: Vec<_> = (bodies.into_iter())
            .map(|(setting, pose)| {
                let inverse_mass = inverse(setting.mass);
                let inverse_inertia =
                    (setting.shape.inertia()).map(|inertia| inverse(inertia * setting.mass));
                let mut body = Body {
                    setting,
                    pose,
                    linear: ZERO,
                    angular: ZERO,
                    inverse_mass,
                    inverse_inertia,
                    scale: (inverse_mass.sqrt(), inverse_inertia.map(f64::sqrt)),
                    basis: Basis::new(pose.rotation),
                    world_inverse_inertia: Symmetric::ZERO,
                };
                body.update_basis();
                body
            })
            .collect();
        let joints: Vec<_> = (joints.into_iter())
            // 力で動く剛体がなければ、つなぐ意味がない。
            .filter(|joint| joint.bodies.iter().any(|&body| bodies[body].is_dynamic()))
            .map(|setting| Joint {
                setting,
                states: [State::Free; 6],
            })
            .collect();
        let is_dynamic: Vec<_> = bodies.iter().map(Body::is_dynamic).collect();
        let links: Vec<_> = (joints.iter())
            .map(|joint| {
                let is_fixed =
                    |limit: &&Option<(f64, f64)>| limit.is_some_and(|(min, max)| min == max);
                let fixed_num = joint.setting.limits.iter().filter(is_fixed).count();
                (joint.setting.bodies, fixed_num)
            })
            .collect();
        let forest = Forest::new(&is_dynamic, &links);
        Self {
            bodies,
            joints,
            forest,
            gravity: ZERO,
            contacts: Vec::new(),
            work: 0,
        }
    }

    pub fn pose(&self, body: usize) -> &Rigid {
        &self.bodies[body].pose
    }

    /// これまでの計算の量。かかる時間にほぼ比例し、1は約10ナノ秒に当たる。
    pub fn work(&self) -> u64 {
        self.work
    }

    /// [`World::advance`]で`step_num`回進めるときに、少なくともかかる計算の量。
    pub fn min_work(&self, step_num: u64) -> u64 {
        let solve_num = if self.forest.loops().is_empty() {
            2
        } else {
            ITERATION_NUM + RELAX_ITERATION_NUM
        };
        let work = self.step_work(solve_num) + (solve_num * self.forest.len()) as u64 * NODE_WORK;
        (work * u64::from(SUBSTEP_NUM)).saturating_mul(step_num)
    }

    /// 接点と木の計算を除く、1回の計算の量。`solve_num`は、力積を加える繰り返しの回数。
    fn step_work(&self, solve_num: usize) -> u64 {
        self.bodies.len() as u64 * BODY_WORK
            + self.joints.len() as u64 * JOINT_WORK
            + (solve_num * self.forest.loops().len()) as u64 * LOOP_WORK
    }

    /// 剛体を`poses`の姿勢にして、止める。
    pub fn reset(&mut self, poses: &[Rigid]) {
        for (body, pose) in self.bodies.iter_mut().zip(poses) {
            body.pose = *pose;
            body.stop();
            body.update_basis();
        }
        self.contacts.clear();
        for joint in &mut self.joints {
            joint.states = [State::Free; 6];
        }
    }

    /// `from`にある座標軸が`to`に動くのに付けて、すべての剛体を動かす。速度も一緒に回す。
    pub fn move_with(&mut self, from: &Rigid, to: &Rigid) {
        let rotation = to.rotation * from.rotation.conjugate();
        for body in &mut self.bodies {
            body.pose = body.pose.relative_to(from).then(to);
            body.linear = rotate(rotation, body.linear);
            body.angular = rotate(rotation, body.angular);
            body.update_basis();
        }
        self.contacts.clear();
    }

    /// `time`秒を`step_num`回の計算に分けて進める。1回の計算は、さらに[`SUBSTEP_NUM`]回に分ける。
    ///
    /// 力で動かない剛体は、`poses`の姿勢まで動かす。
    ///
    /// 位置や速度が[`MAX_VALUE`]を超えた剛体は、`poses`の姿勢に戻す。
    pub fn advance(&mut self, poses: &[Rigid], time: f64, step_num: u32) {
        let step_num = step_num.saturating_mul(SUBSTEP_NUM);
        let step = time / f64::from(step_num);
        if !(step > 0.0 && (1.0 / step).is_finite()) {
            return;
        }
        let starts: Vec<_> = self.bodies.iter().map(|body| body.pose).collect();
        for number in 1..=step_num {
            let rate = f64::from(number) / f64::from(step_num);
            let target = |index: usize| {
                if number == step_num {
                    poses[index]
                } else {
                    starts[index].lerp(&poses[index], rate)
                }
            };
            self.step(target, step);
            for (body, pose) in self.bodies.iter_mut().zip(poses) {
                if !body.is_usable() {
                    body.pose = *pose;
                    body.stop();
                }
                body.update_basis();
            }
        }
    }

    fn step(&mut self, target: impl Fn(usize) -> Rigid, step: f64) {
        let inverse_step = 1.0 / step;
        for (index, body) in self.bodies.iter_mut().enumerate() {
            if body.is_dynamic() {
                body.linear += self.gravity * step;
                body.linear *= (1.0 - body.setting.linear_damping).powf(step);
                body.angular *= (1.0 - body.setting.angular_damping).powf(step);
            } else {
                let target = target(index);
                let turn = target.rotation * body.pose.rotation.conjugate();
                body.linear = (target.translation - body.pose.translation) * inverse_step;
                body.angular = angle_vector(turn) * inverse_step;
            }
        }

        let mut contacts = self.contact_rows(step);
        let mut joints = self.joint_rows(step);

        let bodies = &mut self.bodies;
        for contact in &contacts {
            for row in contact.tangents.iter().chain([&contact.normal]) {
                row.push(bodies, row.impulse);
            }
        }
        let mut forest = self.forest.solver(bodies, &joints);
        // 木だけなら、1回で条件を満たす。
        let is_exact = contacts.is_empty() && self.forest.loops().is_empty();
        let repeat = |num: usize| if is_exact { 1 } else { num };
        let mut node_num = 0;
        for _ in 0..repeat(ITERATION_NUM) {
            node_num += solve(
                bodies,
                &mut forest,
                self.forest.loops(),
                &mut joints,
                &mut contacts,
                inverse_step,
                CORRECTION_RATE,
            );
        }

        // 動いた後の、制限までの長さと接点の距離。
        for joint in &mut joints {
            joint.update_positions(bodies, step);
        }
        for contact in &mut contacts {
            contact.distance += contact.normal.velocity(bodies) * step;
        }
        for (index, body) in bodies.iter_mut().enumerate() {
            if !body.is_dynamic() {
                body.pose = target(index);
                continue;
            }
            body.pose.translation += body.linear * step;
            let rotation = rotation_vector(body.angular * step) * body.pose.rotation;
            // 長さを1に保つ。表せない値は、呼び出し元が調べる。
            body.pose.rotation = normalize(rotation).unwrap_or(rotation);
        }

        for _ in 0..repeat(RELAX_ITERATION_NUM) {
            node_num += solve(
                bodies,
                &mut forest,
                self.forest.loops(),
                &mut joints,
                &mut contacts,
                inverse_step,
                0.0,
            );
        }
        // 重力で1回に増える速さより遅くぶつかった剛体は、止まっているとみなす。
        let threshold = 2.0 * self.gravity.size() * step;
        for contact in &mut contacts {
            if contact.restitution > 0.0
                && contact.approach > threshold
                && contact.normal.impulse > 0.0
            {
                contact.push_apart(bodies, contact.approach * contact.restitution);
            }
        }

        let solve_num = repeat(ITERATION_NUM) + repeat(RELAX_ITERATION_NUM);
        self.work += self.step_work(solve_num)
            + node_num as u64 * NODE_WORK
            + (solve_num * contacts.len()) as u64 * CONTACT_WORK[1];
        for joint in &joints {
            self.joints[joint.number].states = joint.states;
        }
        self.contacts.clear();
        self.contacts.extend(contacts.iter().map(|contact| {
            let [first, second] = &contact.tangents;
            ContactMemory {
                bodies: contact.normal.bodies,
                anchor: contact.anchor,
                normal: contact.normal.impulse,
                tangent: first.linear * first.impulse + second.linear * second.impulse,
            }
        }));
    }

    /// 衝突するグループに属し、この計算の間に触れ得る剛体の組と、触れ得る距離を返す。
    fn pairs(&mut self, step: f64) -> Vec<([usize; 2], f64)> {
        struct Range {
            index: usize,
            min: VectorD,
            max: VectorD,
            reach: f64,
        }
        let mut ranges: Vec<_> = (self.bodies.iter().enumerate())
            .map(|(index, body)| {
                let extent = body.setting.shape.extent(&body.basis);
                let reach = body.reach(extent) * step;
                let extent = extent + VectorD::new(reach, reach, reach);
                Range {
                    index,
                    min: body.pose.translation - extent,
                    max: body.pose.translation + extent,
                    reach,
                }
            })
            .collect();
        ranges.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
        let mut pairs = Vec::new();
        'search: for (number, first) in ranges.iter().enumerate() {
            let body = &self.bodies[first.index];
            for second in &ranges[number + 1..] {
                if second.min.x > first.max.x {
                    break;
                }
                self.work += 1;
                let other = &self.bodies[second.index];
                let (setting, other_setting) = (&body.setting, &other.setting);
                let is_apart = first.min.y > second.max.y
                    || second.min.y > first.max.y
                    || first.min.z > second.max.z
                    || second.min.z > first.max.z;
                if is_apart
                    || !(body.is_dynamic() || other.is_dynamic())
                    || setting.group & other_setting.mask == 0
                    || other_setting.group & setting.mask == 0
                {
                    continue;
                }
                // 形の厚みより遠い接点は、すれ違うだけの剛体も止めるので使わない。
                let thickness = (setting.shape.thickness()).min(other_setting.shape.thickness());
                let margin = (first.reach + second.reach).min(thickness);
                let pair = [first.index.min(second.index), first.index.max(second.index)];
                if pairs.len() == MAX_PAIR_NUM {
                    break 'search;
                }
                pairs.push((pair, margin));
            }
        }
        // 計算の順が、剛体の位置で変わらないようにする。前の接点も、この順に並んでいるものとして探す。
        pairs.sort_unstable_by_key(|&(pair, _)| pair);
        pairs
    }

    fn contact_rows(&mut self, step: f64) -> Vec<ContactRow> {
        let mut rows = Vec::new();
        let mut found = Points::default();
        for (pair, margin) in self.pairs(step) {
            let [a, b] = pair.map(|index| &self.bodies[index]);
            collide(&a.collider(), &b.collider(), margin, &mut found);
            let start = (self.contacts).partition_point(|memory| memory.bodies < pair);
            let memories = &self.contacts[start..];
            let num = memories.partition_point(|memory| memory.bodies == pair);
            let memories = &memories[..num];
            let [setting_a, setting_b] = [a.setting, b.setting];
            let thickness = (setting_a.shape.thickness()).min(setting_b.shape.thickness());
            for point in &found.points {
                let &Point {
                    position,
                    normal,
                    distance,
                } = point;
                let row = |direction: VectorD| {
                    let arm = |body: &Body| (position - body.pose.translation).cross(direction);
                    Row::new(&self.bodies, pair, direction, [arm(a), arm(b)])
                };
                let [first, second] = tangents(normal);
                let mut contact = ContactRow {
                    normal: row(normal),
                    tangents: [row(first), row(second)],
                    distance,
                    friction: setting_a.friction * setting_b.friction,
                    restitution: setting_a.restitution * setting_b.restitution,
                    thickness,
                    approach: 0.0,
                    anchor: a.basis.apply_inverse(position - a.pose.translation),
                };
                contact.approach = -contact.normal.velocity(&self.bodies);
                // 前の計算の近い接点の力積から始めて、少ない繰り返しで済ませる。
                let square_distance = |memory: &ContactMemory| -> f64 {
                    (memory.anchor.iter().zip(contact.anchor))
                        .map(|(a, b)| (a - b).powi(2))
                        .sum()
                };
                let nearest = (memories.iter())
                    .map(|memory| (memory, square_distance(memory)))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .filter(|&(_, square)| square <= thickness * thickness);
                if let Some((memory, _)) = nearest {
                    contact.normal.impulse = memory.normal;
                    for row in &mut contact.tangents {
                        row.impulse = row.linear.dot(memory.tangent);
                    }
                }
                rows.push(contact);
            }
            self.work += PAIR_WORK + found.points.len() as u64 * CONTACT_WORK[0];
        }
        rows
    }

    /// ジョイントの計算の準備をする。固くないばねの力積は、剛体に加える。
    fn joint_rows(&mut self, step: f64) -> Vec<JointRows> {
        let mut joints = Vec::with_capacity(self.joints.len());
        let mut pushes = Vec::new();
        for (number, joint) in self.joints.iter().enumerate() {
            let setting = &joint.setting;
            let axes = joint_axes(&self.bodies, setting);
            let rows = std::array::from_fn(|index| {
                let JointAxis {
                    linear, angular, ..
                } = axes[index];
                Row::new(&self.bodies, setting.bodies, linear, angular)
            });
            let mut limits = [None; 6];
            let mut springs = [None; 6];
            for (index, axis) in axes.iter().enumerate() {
                let row: &Row = &rows[index];
                if !(row.response > 0.0 && row.response.is_finite()) {
                    continue;
                }
                let stiffness = setting.springs[index];
                if stiffness > 0.0 {
                    // 角振動数と時間の刻みの積の2乗。
                    let square = stiffness * row.response * step * step;
                    let implicit = (1.0 - STIFF_SPRING / square).max(0.0);
                    if implicit > 0.0 {
                        springs[index] = Some(Spring {
                            softness: 1.0 / (implicit * step * step * stiffness),
                            bias: axis.position / (implicit * step),
                        });
                    } else {
                        pushes.push((*row, -axis.position * stiffness * step));
                    }
                }
                limits[index] = setting.limits[index].map(|(min, max)| {
                    let position = if index < 3 {
                        axis.position
                    } else {
                        // 範囲の中央に近い方の向きに回った角度とみなす。
                        let center = (min + max) / 2.0;
                        center + wrap_angle(axis.position - center)
                    };
                    Limit {
                        room: [position - min, max - position],
                        rate: axis.rate,
                        is_fixed: min == max,
                    }
                });
            }
            joints.push(JointRows::new(number, rows, limits, springs, joint.states));
        }
        for (row, impulse) in pushes {
            row.push(&mut self.bodies, impulse);
        }
        joints
    }
}

/// すべての条件を1回ずつ解く。木の剛体を解いた回数を返す。
fn solve(
    bodies: &mut [Body],
    forest: &mut ForestSolver<'_>,
    loops: &[usize],
    joints: &mut [JointRows],
    contacts: &mut [ContactRow],
    inverse_step: f64,
    correction: f64,
) -> usize {
    for contact in contacts {
        contact.solve(bodies, inverse_step, correction);
    }
    for &index in loops {
        joints[index].solve(bodies, inverse_step, correction);
    }
    // つなぎ目のずれが最も目立つので、最後に解く。
    forest.solve(bodies, joints, inverse_step, correction)
}

/// ジョイントの1つの軸。
struct JointAxis {
    /// 初期状態からの、移動の長さか回転の角度。
    position: f64,
    linear: VectorD,
    angular: [VectorD; 2],
    /// `position`の変わる速さに対する、[`Row::velocity`]の割合。
    rate: f64,
}

/// ジョイントの、移動と回転の3つずつの軸。
///
/// 移動の軸は、1つ目の剛体に付いて動く。回転は、2つ目の剛体から見た1つ目の剛体の向きを、X軸、Y軸、Z軸の順に回す
/// 角度で表す。原典が使うBulletと同じ決め方で、ファイルの制限もこれに合わせて作られている。
fn joint_axes(bodies: &[Body], setting: &JointSetting) -> [JointAxis; 6] {
    let [a, b] = setting.bodies.map(|index| &bodies[index].pose);
    let [frame_a, frame_b] = [setting.frames[0].then(a), setting.frames[1].then(b)];
    let [basis_a, basis_b] = [frame_a, frame_b].map(|frame| Basis::new(frame.rotation).0);
    let offset = frame_b.translation - frame_a.translation;
    let arms = [a, b].map(|body| frame_b.translation - body.translation);

    let element = |row: usize, column: usize| basis_b[row].dot(basis_a[column]);
    let sin = element(0, 2).clamp(-1.0, 1.0);
    let cos = (1.0 - sin * sin).sqrt();
    let angles = [
        (-element(1, 2)).atan2(element(2, 2)),
        sin.asin(),
        (-element(0, 1)).atan2(element(0, 0)),
    ];
    // 2番目に回す軸。最初と最後の軸がそろうと決まらないので、垂直な軸のどれかを使う。
    let middle = (basis_a[2].cross(basis_b[0]))
        .normalize()
        .unwrap_or(basis_a[1]);
    let axes = [middle.cross(basis_a[2]), middle, basis_b[0].cross(middle)];
    let rates = [cos, 1.0, cos].map(|rate: f64| rate.max(1e-3));

    std::array::from_fn(|index| {
        if index < 3 {
            let axis = basis_a[index];
            JointAxis {
                position: offset.dot(axis),
                linear: axis,
                angular: arms.map(|arm| arm.cross(axis)),
                rate: 1.0,
            }
        } else {
            JointAxis {
                position: angles[index - 3],
                linear: ZERO,
                angular: [-axes[index - 3]; 2],
                rate: rates[index - 3],
            }
        }
    })
}

/// 角度を、-πからπまでにする。
fn wrap_angle(angle: f64) -> f64 {
    if angle.abs() <= PI {
        angle
    } else {
        angle - (angle / TAU).round() * TAU
    }
}

/// 回転の軸の向きと、角度の大きさを持つベクトル。
fn angle_vector(rotation: QuaternionD) -> VectorD {
    let sign = if rotation.w < 0.0 { -1.0 } else { 1.0 };
    let axis = VectorD::new(rotation.x, rotation.y, rotation.z) * sign;
    let sin = axis.size();
    if sin == 0.0 {
        return ZERO;
    }
    axis * (2.0 * sin.atan2(rotation.w * sign) / sin)
}

#[cfg(test)]
mod tests {
    use dxrust_core::math::Vector;

    use super::*;
    use crate::RigidBodyShape;

    const STEP: f64 = 1.0 / 240.0;
    const INVERSE_STEP: f64 = 240.0;

    /// 試験に使う、決まった順の数。`-1.0`から`1.0`まで。
    struct Numbers(u64);

    impl Numbers {
        fn next(&mut self) -> f64 {
            self.0 = (self.0.wrapping_mul(6_364_136_223_846_793_005)).wrapping_add(1_442_695_041);
            (self.0 >> 40) as f64 / f64::from(1 << 23) - 1.0
        }

        fn vector(&mut self) -> VectorD {
            VectorD::new(self.next(), self.next(), self.next())
        }
    }

    fn setting(shape: RigidBodyShape, size: [f32; 3]) -> BodySetting {
        BodySetting {
            shape: Shape::new(shape, Vector::new(size[0], size[1], size[2])),
            mass: 1.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            restitution: 0.0,
            friction: 0.0,
            group: 1,
            mask: 1,
        }
    }

    fn at(x: f64, y: f64, z: f64) -> Rigid {
        Rigid {
            translation: VectorD::new(x, y, z),
            ..Rigid::IDENTITY
        }
    }

    #[test]
    fn 角度と回転の軸は四元数の符号によらない() {
        let vector = VectorD::new(0.3, -0.5, 0.7);
        let QuaternionD { x, y, z, w } = rotation_vector(vector);
        for rotation in [
            QuaternionD::new(x, y, z, w),
            QuaternionD::new(-x, -y, -z, -w),
        ] {
            assert!((angle_vector(rotation) - vector).size() < 1e-12);
        }
        assert_eq!(angle_vector(QuaternionD::IDENTITY), ZERO);
    }

    /// 姿勢と速度のばらばらな2つの剛体と、6つの向き。
    fn random_rows(numbers: &mut Numbers) -> (Vec<Body>, [Row; 6]) {
        let bodies = [(); 2].map(|()| {
            let size = [(); 3].map(|()| (1.0 + 0.5 * numbers.next()) as f32);
            let mut setting = setting(RigidBodyShape::Box, size);
            setting.mass = 2.0 + numbers.next();
            let pose = Rigid {
                rotation: rotation_vector(numbers.vector()),
                translation: numbers.vector(),
            };
            (setting, pose)
        });
        let mut bodies = World::new(bodies.to_vec(), Vec::new()).bodies;
        for body in &mut bodies {
            body.linear = numbers.vector() * 5.0;
            body.angular = numbers.vector() * 5.0;
        }
        let rows = std::array::from_fn(|_| {
            let (linear, arms) = (numbers.vector(), [numbers.vector(), numbers.vector()]);
            Row::new(&bodies, [0, 1], linear, arms)
        });
        (bodies, rows)
    }

    /// ばらばらな値の制限とばね。
    fn random_limits(numbers: &mut Numbers) -> ([Option<Limit>; 6], [Option<Spring>; 6]) {
        let limits = std::array::from_fn(|axis| {
            (axis != 5).then(|| {
                let [min, max] = [0.0, 1.0].map(|start| 0.01 * (start + numbers.next()));
                Limit {
                    // 下限が上限より大きくならないようにする。
                    room: [min, max.max(0.001 - min)],
                    rate: 1.0 + 0.5 * numbers.next(),
                    is_fixed: false,
                }
            })
        });
        let springs = std::array::from_fn(|axis| {
            (axis % 2 == 1).then(|| Spring {
                softness: 1.0 + 0.9 * numbers.next(),
                bias: 5.0 * numbers.next(),
            })
        });
        (limits, springs)
    }

    /// 解いた結果が、制限とばねの条件をすべて満たすかを調べる。下限、上限、制限のない所にある軸の個数を数える。
    fn check_joint(
        joint: &JointRows,
        rows: &[Row; 6],
        (limits, springs): &([Option<Limit>; 6], [Option<Spring>; 6]),
        bodies: &[Body],
        correction: f64,
        counts: &mut [i32; 3],
    ) {
        for axis in 0..6 {
            let velocity = rows[axis].velocity(bodies);
            let spring =
                springs[axis].map_or(0.0, |spring| -(velocity + spring.bias) / spring.softness);
            // 制限が加えた力積。
            let push = joint.impulses[axis] - spring;
            let Some(limit) = limits[axis] else {
                assert!(push.abs() < 1e-6, "{push}");
                counts[2] += 1;
                continue;
            };
            let speed = |room: f64| {
                let rate = if room < 0.0 { correction } else { 1.0 };
                room * rate * INVERSE_STEP * limit.rate
            };
            let [min, max] = [-speed(limit.room[0]), speed(limit.room[1])];
            assert!(velocity > min - 1e-6, "{velocity} {min}");
            assert!(velocity < max + 1e-6, "{velocity} {max}");
            if push > 1e-6 {
                assert!((velocity - min).abs() < 1e-6, "{velocity} {min} {push}");
                counts[0] += 1;
            } else if push < -1e-6 {
                assert!((velocity - max).abs() < 1e-6, "{velocity} {max} {push}");
                counts[1] += 1;
            } else {
                counts[2] += 1;
            }
        }
    }

    #[test]
    fn ジョイントの力積は制限とばねの条件を同時に満たす() {
        let mut numbers = Numbers(1);
        let mut counts = [0; 3];
        for _ in 0..300 {
            let (mut bodies, rows) = random_rows(&mut numbers);
            let settings = random_limits(&mut numbers);
            let start = std::array::from_fn(|_| numbers.next());
            let mut joint = JointRows::new(0, rows, settings.0, settings.1, [State::Free; 6]);
            joint.impulses = start;
            joint.push(&mut bodies, start);
            for correction in [0.2, 0.0] {
                joint.solve(&mut bodies, INVERSE_STEP, correction);
                check_joint(&joint, &rows, &settings, &bodies, correction, &mut counts);
            }
        }
        assert!(counts.iter().all(|&count| count > 100), "{counts:?}");
    }

    #[test]
    fn 木の形につながるすべてのジョイントの条件を同時に満たす() {
        // 0番と1番は力で動かない。5番から先は、動かない剛体につながらない。枝分かれと、逆の向きのジョイントを含む。
        let links = [[0, 2], [3, 2], [2, 4], [1, 9], [5, 6], [7, 6], [6, 8]];
        let mut numbers = Numbers(1);
        let mut counts = [0; 3];
        for _ in 0..60 {
            let settings: Vec<_> = (0..10)
                .map(|index| {
                    let size = [(); 3].map(|()| (1.0 + 0.5 * numbers.next()) as f32);
                    let mut setting = setting(RigidBodyShape::Box, size);
                    setting.mass = if index < 2 { 0.0 } else { 2.0 + numbers.next() };
                    let rotation = rotation_vector(numbers.vector());
                    let translation = numbers.vector();
                    (
                        setting,
                        Rigid {
                            rotation,
                            translation,
                        },
                    )
                })
                .collect();
            let mut bodies = World::new(settings, Vec::new()).bodies;
            for body in &mut bodies {
                body.linear = numbers.vector() * 5.0;
                body.angular = numbers.vector() * 5.0;
            }
            let rows = links.map(|link| {
                std::array::from_fn(|_| {
                    let arms = [numbers.vector(), numbers.vector()];
                    Row::new(&bodies, link, numbers.vector(), arms)
                })
            });
            let settings = links.map(|_| random_limits(&mut numbers));
            let mut joints: Vec<_> = (rows.iter().zip(&settings).enumerate())
                .map(|(number, (rows, (limits, springs)))| {
                    JointRows::new(number, *rows, *limits, *springs, [State::Free; 6])
                })
                .collect();
            let is_dynamic: Vec<_> = bodies.iter().map(Body::is_dynamic).collect();
            let forest = Forest::new(&is_dynamic, &links.map(|link| (link, 0)));
            assert_eq!((forest.len(), forest.loops()), (8, &[][..]));

            let start = bodies.clone();
            let mut solver = forest.solver(&bodies, &joints);
            for correction in [0.2, 0.0] {
                solver.solve(&mut bodies, &mut joints, INVERSE_STEP, correction);
                for ((joint, rows), settings) in joints.iter().zip(&rows).zip(&settings) {
                    check_joint(joint, rows, settings, &bodies, correction, &mut counts);
                }
                // 速度は、力積の合計を1つずつ加えたときと同じになる。
                let mut expected = start.clone();
                for joint in &joints {
                    joint.push(&mut expected, joint.impulses);
                }
                for (body, expected) in bodies.iter().zip(&expected) {
                    assert!((body.linear - expected.linear).size() < 1e-6);
                    assert!((body.angular - expected.angular).size() < 1e-6);
                }
            }
        }
        assert!(counts.iter().all(|&count| count > 100), "{counts:?}");
    }

    #[test]
    fn 輪を作るジョイントのうち固定した軸の少ないものを木から外す() {
        let is_dynamic = [false, true, true, true, false];
        // 0番と4番は、どちらも力で動かないので、1番から3番までと合わせて輪になる。
        let joints = [([0, 1], 3), ([1, 2], 2), ([3, 2], 6), ([3, 4], 3)];
        let forest = Forest::new(&is_dynamic, &joints);
        assert_eq!((forest.len(), forest.loops()), (3, &[1][..]));
        // 同じ剛体をつなぐ2つ目のジョイント。個数が同じなら、後のものを外す。
        let forest = Forest::new(&is_dynamic, &[([1, 2], 3), ([2, 1], 3), ([2, 3], 3)]);
        assert_eq!((forest.len(), forest.loops()), (3, &[1][..]));

        // 動ける範囲のある軸は、固定した軸に数えない。
        let ball = setting(RigidBodyShape::Sphere, [1.0, 0.0, 0.0]);
        let joints = [0.1, 0.0].map(|max| JointSetting {
            bodies: [0, 1],
            frames: [Rigid::IDENTITY; 2],
            limits: [Some((0.0, max)); 6],
            springs: [0.0; 6],
        });
        let world = World::new(vec![(ball, Rigid::IDENTITY); 2], joints.into());
        assert_eq!(world.forest.loops(), [0]);
    }

    #[test]
    fn 向きのそろった軸があっても力積が大きくならない() {
        let mut numbers = Numbers(1);
        for _ in 0..50 {
            let (mut bodies, mut rows) = random_rows(&mut numbers);
            // 2つの軸の間の向き。
            let mix = |a: VectorD, b: VectorD| a * 0.7 + b * 0.3;
            let [one, two] = [rows[1], rows[2]];
            rows[3] = Row {
                linear: mix(one.linear, two.linear),
                angular: std::array::from_fn(|side| mix(one.angular[side], two.angular[side])),
                turned: std::array::from_fn(|side| mix(one.turned[side], two.turned[side])),
                ..one
            };
            // 同時には満たせない条件。
            let limits = std::array::from_fn(|axis| {
                Some(Limit {
                    room: [axis as f64 * -0.001, axis as f64 * 0.001],
                    rate: 1.0,
                    is_fixed: true,
                })
            });
            let mut joint = JointRows::new(0, rows, limits, [None; 6], [State::Free; 6]);
            joint.solve(&mut bodies, INVERSE_STEP, 0.2);
            assert!(joint.impulses.iter().all(|impulse| impulse.abs() < 1e4));
        }
    }

    #[test]
    fn 固定した軸は両側から同じように戻す() {
        let mut numbers = Numbers(1);
        let (bodies, rows) = random_rows(&mut numbers);
        for error in [0.01, -0.01] {
            let mut limits = [None; 6];
            limits[2] = Some(Limit {
                room: [error, -error],
                rate: 1.0,
                is_fixed: true,
            });
            let mut bodies = bodies.clone();
            let mut joint = JointRows::new(0, rows, limits, [None; 6], [State::Free; 6]);
            for (correction, expected) in [(0.2, -0.2 * error * INVERSE_STEP), (0.0, 0.0)] {
                joint.solve(&mut bodies, INVERSE_STEP, correction);
                let velocity = rows[2].velocity(&bodies);
                assert!((velocity - expected).abs() < 1e-9, "{velocity} {expected}");
            }
        }
    }

    #[test]
    fn 動いた長さの分だけ制限までの長さが変わる() {
        let mut numbers = Numbers(1);
        let (bodies, rows) = random_rows(&mut numbers);
        let limit = Limit {
            room: [1.0, 2.0],
            rate: 0.5,
            is_fixed: false,
        };
        let limits = [Some(limit); 6];
        let mut joint = JointRows::new(0, rows, limits, [None; 6], [State::Free; 6]);
        joint.update_positions(&bodies, STEP);
        // 動いた後は、下限と上限の位置で止まる速さが、残りの長さから決まる。
        for (axis, row) in rows.iter().enumerate() {
            let motion = row.velocity(&bodies) * STEP / 0.5;
            let expected = [1.0 + motion, 2.0 - motion];
            let actual = joint.room(axis);
            for (actual, expected) in actual.into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-12);
            }
        }
    }

    fn world(bodies: Vec<(BodySetting, Rigid)>, gravity: VectorD) -> World {
        let mut world = World::new(bodies, Vec::new());
        world.gravity = gravity;
        world
    }

    #[test]
    fn 調べる剛体の組の個数には上限がある() {
        let ball = setting(RigidBodyShape::Sphere, [1.0, 0.0, 0.0]);
        // 組の個数は、n * (n - 1) / 2。
        for (num, expected) in [(100, 4950), (257, MAX_PAIR_NUM)] {
            // 位置の順は、番号の順と逆にする。
            let bodies = (0..num).map(|index| (ball, at(index as f64 * -1e-3, 0.0, 0.0)));
            let bodies = bodies.collect();
            let pairs = world(bodies, ZERO).pairs(STEP);
            assert_eq!(pairs.len(), expected);
            assert!(pairs.is_sorted_by_key(|&(pair, _)| pair));
        }
    }

    #[test]
    fn 計算の量は剛体とジョイントと接点の個数で増える() {
        let ball = setting(RigidBodyShape::Sphere, [1.0, 0.0, 0.0]);
        let work = |distance: f64, joints: Vec<JointSetting>| {
            let bodies = vec![(ball, Rigid::IDENTITY), (ball, at(distance, 0.0, 0.0))];
            let mut world = World::new(bodies, joints);
            let min_work = world.min_work(10);
            world.advance(&[Rigid::IDENTITY; 2], 10.0 / 60.0, 10);
            (min_work, world.work())
        };
        let joint = JointSetting {
            bodies: [0, 1],
            frames: [Rigid::IDENTITY; 2],
            limits: [None; 6],
            springs: [0.0; 6],
        };
        // 40回の計算で、2つの剛体を動かす。
        let bodies = 2 * BODY_WORK;
        assert_eq!(work(9.0, vec![]), (40 * bodies, 40 * bodies));
        // 木の2つの剛体を、動かす前と後の2回解く。
        let expected = 40 * (bodies + JOINT_WORK + 2 * 2 * NODE_WORK);
        assert_eq!(work(9.0, vec![joint]), (expected, expected));
        // 輪があれば、2回ずつ繰り返す。
        let expected = 40 * (bodies + 2 * JOINT_WORK + 4 * (LOOP_WORK + 2 * NODE_WORK));
        assert_eq!(work(9.0, vec![joint; 2]), (expected, expected));
        // 組を探すのに1、接点を探すのに`PAIR_WORK`かかる。
        let contact = CONTACT_WORK[0] + 4 * CONTACT_WORK[1];
        let expected = 40 * (bodies + 1 + PAIR_WORK + contact);
        assert_eq!(work(2.0, vec![]), (40 * bodies, expected));
    }

    #[test]
    fn 表せない姿勢になったら渡した姿勢に戻す() {
        let ball = setting(RigidBodyShape::Sphere, [1.0, 0.0, 0.0]);
        for (linear, angular) in [
            (VectorD::new(f64::MAX, 0.0, 0.0), ZERO),
            (VectorD::new(1e13, 0.0, 0.0), ZERO),
            (ZERO, VectorD::new(0.0, 1e16, 0.0)),
            (ZERO, VectorD::new(0.0, f64::NAN, 0.0)),
        ] {
            let mut world = world(vec![(ball, Rigid::IDENTITY)], ZERO);
            world.bodies[0].linear = linear * 1e3;
            world.bodies[0].angular = angular;
            let pose = at(1.0, 2.0, 3.0);
            world.advance(&[pose], 1.0 / 60.0, 1);
            assert_eq!(*world.pose(0), pose);
        }
        let mut world = world(vec![(ball, at(1e16, 0.0, 0.0))], ZERO);
        world.advance(&[Rigid::IDENTITY], 1.0 / 60.0, 1);
        assert_eq!(*world.pose(0), Rigid::IDENTITY);
    }

    /// 1回の計算で相手を越えて進む速い剛体が、触れずに横を通る。
    #[test]
    fn 触れずに通り過ぎる速い剛体は止めない() {
        let ball = setting(RigidBodyShape::Sphere, [0.5, 0.0, 0.0]);
        let bodies = vec![(ball, Rigid::IDENTITY), (ball, at(5.0, 1.2, 0.0))];
        let mut world = world(bodies, ZERO);
        let speed = 10.0 * INVERSE_STEP;
        world.bodies[0].linear = VectorD::new(speed, 0.0, 0.0);
        world.advance(&[Rigid::IDENTITY; 2], 1.0 / 60.0, 1);
        let position = world.pose(0).translation;
        assert!((position - VectorD::new(40.0, 0.0, 0.0)).size() < 1e-9);
        assert_eq!(world.pose(1).translation, VectorD::new(5.0, 1.2, 0.0));
    }

    #[test]
    fn 回転の軸がそろう姿勢でも軸が決まる() {
        let ball = setting(RigidBodyShape::Sphere, [1.0, 0.0, 0.0]);
        // X軸を、-Z軸に回す。誤差のない値にして、軸を正確にそろえる。
        let quarter = Rigid {
            rotation: QuaternionD::new(0.5, 0.5, -0.5, 0.5),
            ..Rigid::IDENTITY
        };
        let world = World::new(vec![(ball, Rigid::IDENTITY), (ball, quarter)], Vec::new());
        let setting = JointSetting {
            bodies: [0, 1],
            frames: [Rigid::IDENTITY; 2],
            limits: [None; 6],
            springs: [0.0; 6],
        };
        for axis in &joint_axes(&world.bodies, &setting)[3..] {
            assert!(axis.position.is_finite());
            assert!((axis.angular[0].size() - 1.0).abs() < 1e-9);
            assert!(axis.rate > 0.0);
        }
    }

    /// ジョイントの各軸の`position`が変わる速さを、剛体をわずかに動かした差から求めて比べる。
    #[test]
    fn ジョイントの軸は位置と角度が変わる速さと合う() {
        const DIFFERENCE: f64 = 1e-6;
        let mut numbers = Numbers(7);
        for _ in 0..300 {
            let mut bodies = random_rows(&mut numbers).0;
            let mut frame = || Rigid {
                rotation: rotation_vector(numbers.vector() * 0.3),
                translation: numbers.vector(),
            };
            let setting = JointSetting {
                bodies: [0, 1],
                frames: [frame(), frame()],
                limits: [None; 6],
                springs: [0.0; 6],
            };
            for body in &mut bodies {
                // 2番目に回す角度が直角に近付くと、ほかの角度が決まらない。
                body.pose.rotation = rotation_vector(numbers.vector() * 0.5);
                body.update_basis();
            }
            let positions = |time: f64| {
                let mut bodies = bodies.clone();
                for body in &mut bodies {
                    body.pose.translation += body.linear * time;
                    body.pose.rotation = rotation_vector(body.angular * time) * body.pose.rotation;
                }
                joint_axes(&bodies, &setting).map(|axis| axis.position)
            };
            let (before, after) = (positions(-DIFFERENCE), positions(DIFFERENCE));
            for (index, axis) in joint_axes(&bodies, &setting).iter().enumerate() {
                let expected = (after[index] - before[index]) / (DIFFERENCE * 2.0);
                let row = Row::new(&bodies, [0, 1], axis.linear, axis.angular);
                let speed = row.velocity(&bodies) / axis.rate;
                // 差から求める速さの誤差は、差の2乗と、丸め誤差を差で割った値の、合計の程度。
                assert!(
                    (speed - expected).abs() < 1e-6,
                    "軸{index} {speed} {expected}"
                );
            }
        }
    }
}
