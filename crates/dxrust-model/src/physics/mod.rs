//! モデルの物理演算。
//!
//! 剛体の運動の計算は[`world`]にあり、ここでは、モデルの剛体とフレームを対応させる。

mod contact;
mod forest;
mod joint;
mod math;
mod shape;
mod world;

use std::f64::consts::TAU;

use dxrust_core::math::{MatrixD, QuaternionD, Vector, VectorD};

use self::{
    math::Basis,
    shape::Shape,
    world::{BodySetting, JointSetting, World},
};
use crate::{
    ModelError,
    Physics,
    RigidBody,
    RigidBodyType,
    rigid::{Rigid, normalize, rotation_vector},
};

/// 1つのモデルで計算できる剛体の個数の上限。原典が使うBulletの設定と同じ。
pub const MAX_BODY_NUM: usize = 2048;

/// 1つのモデルで計算できるジョイントの個数の上限。
pub const MAX_JOINT_NUM: usize = 8192;

/// 1秒を分ける回数。
pub const STEPS_PER_SECOND: u32 = 60;

/// 剛体とフレームの対応。
struct Link {
    /// 付いて動くフレーム。`None`なら、モデルの原点に付く。
    frame: Option<usize>,
    /// フレームの座標での、剛体の姿勢。
    offset: Rigid,
    /// 計算の結果でフレームを動かすか。
    drives: bool,
}

/// モデルの剛体の、運動の計算。フレームの姿勢は、回転と平行移動だけで表す。
pub struct PhysicsRig {
    pub world: World,
    links: Vec<Link>,
}

fn finite_or_zero(value: f32) -> f64 {
    if value.is_finite() { value.into() } else { 0.0 }
}

fn to_array(Vector { x, y, z }: Vector) -> [f64; 3] {
    [x, y, z].map(finite_or_zero)
}

/// X軸、Y軸、Z軸の順に回転してから移動する変換。有限でない値は0とみなす。
fn rigid(position: Vector, rotation: Vector) -> Rigid {
    let vector = |[x, y, z]: [f64; 3]| VectorD::new(x, y, z);
    let mut angles = [[0.0; 3]; 3];
    for (axis, angle) in to_array(rotation).into_iter().enumerate() {
        angles[axis][axis] = angle;
    }
    let [x, y, z] = angles.map(|angle| rotation_vector(vector(angle)));
    let rotation = z * y * x;
    Rigid {
        rotation: normalize(rotation).unwrap_or(QuaternionD::IDENTITY),
        translation: vector(to_array(position)),
    }
}

impl PhysicsRig {
    /// `initial`は、フレームの初期状態の姿勢を返す関数。ジョイントの位置は、この姿勢の座標で記録されている。
    /// `is_enabled`が`false`を返す剛体と、それをつなぐジョイントは使わない。
    pub fn new(
        physics: &Physics,
        initial: impl Fn(Option<usize>) -> Rigid,
        is_enabled: impl Fn(&RigidBody) -> bool,
    ) -> Result<Self, ModelError> {
        let mut numbers = Vec::with_capacity(physics.rigid_bodies.len());
        let mut links = Vec::new();
        let mut bodies = Vec::new();
        for body in &physics.rigid_bodies {
            if !is_enabled(body) {
                numbers.push(None);
                continue;
            }
            numbers.push(Some(bodies.len()));
            let mass = if body.body_type == RigidBodyType::Bone {
                0.0
            } else {
                finite_or_zero(body.weight).max(0.0)
            };
            let offset = rigid(body.position, body.rotation);
            let rate = |value: f32| finite_or_zero(value).clamp(0.0, 1.0);
            let setting = BodySetting {
                shape: Shape::new(body.shape, body.size),
                mass,
                linear_damping: rate(body.position_damping),
                angular_damping: rate(body.rotation_damping),
                restitution: rate(body.recoil),
                friction: finite_or_zero(body.friction).max(0.0),
                // ない番号のグループは、どれとも衝突しない。
                group: (u32::try_from(body.group_index).ok())
                    .and_then(|index| 1_u32.checked_shl(index))
                    .unwrap_or(0),
                mask: body.group_target,
            };
            bodies.push((setting, offset.then(&initial(body.target_frame))));
            links.push(Link {
                frame: body.target_frame,
                offset,
                drives: mass > 0.0 && body.target_frame.is_some() && !body.no_copy_to_bone,
            });
        }
        if bodies.len() > MAX_BODY_NUM {
            return Err(ModelError::TooLarge {
                reason: "物理演算の剛体の個数",
            });
        }
        let joints = physics.joints.iter().filter_map(|joint| {
            let first = numbers[joint.rigid_body_a?]?;
            let second = numbers[joint.rigid_body_b?]?;
            if first == second {
                return None;
            }
            let pair = [first, second];
            let frame = rigid(joint.position, joint.rotation);
            let [[min, max], [min_angle, max_angle]] =
                [joint.constrain_position, joint.constrain_rotation]
                    .map(|limits| limits.map(|Vector { x, y, z }| [x, y, z]));
            let limits = std::array::from_fn(|axis| {
                let (min, max) = if axis < 3 {
                    (min[axis], max[axis])
                } else {
                    (min_angle[axis - 3], max_angle[axis - 3])
                };
                let is_limited = min.is_finite() && max.is_finite() && min <= max;
                let (min, max) = (f64::from(min), f64::from(max));
                // 1周より広い範囲は、制限にならない。
                (is_limited && (axis < 3 || max - min < TAU)).then_some((min, max))
            });
            let mut springs = [0.0; 6];
            let stiffness = to_array(joint.spring_position)
                .into_iter()
                .chain(to_array(joint.spring_rotation));
            for (spring, stiffness) in springs.iter_mut().zip(stiffness) {
                *spring = stiffness.max(0.0);
            }
            Some(JointSetting {
                bodies: pair,
                frames: pair.map(|body| frame.relative_to(&bodies[body].1)),
                limits,
                springs,
            })
        });
        let joints: Vec<_> = joints.collect();
        if joints.len() > MAX_JOINT_NUM {
            return Err(ModelError::TooLarge {
                reason: "物理演算のジョイントの個数",
            });
        }
        Ok(Self {
            world: World::new(bodies, joints),
            links,
        })
    }

    fn poses(&self, pose: impl Fn(Option<usize>) -> Rigid) -> Vec<Rigid> {
        (self.links.iter())
            .map(|link| link.offset.then(&pose(link.frame)))
            .collect()
    }

    /// 剛体を、フレームの姿勢に合わせて止める。
    pub fn reset(&mut self, pose: impl Fn(Option<usize>) -> Rigid) {
        self.world.reset(&self.poses(pose));
    }

    /// `time`秒を、`step_num`回に分けて進める。`pose`は、進めた後のフレームの姿勢を返す関数。
    pub fn advance(&mut self, pose: impl Fn(Option<usize>) -> Rigid, time: f64, step_num: u32) {
        self.world.advance(&self.poses(pose), time, step_num);
    }

    /// 剛体が付くフレームの番号。
    pub fn frames(&self) -> impl Iterator<Item = usize> {
        self.links.iter().filter_map(|link| link.frame)
    }

    /// 物理演算で動くフレームの番号と、その姿勢。同じ番号があれば、後のものを使う。
    pub fn driven(&self) -> impl Iterator<Item = (usize, Rigid)> {
        (self.links.iter().enumerate())
            .filter(|(_, link)| link.drives)
            .filter_map(|(body, link)| {
                let inverse = Rigid::IDENTITY.relative_to(&link.offset);
                Some((link.frame?, inverse.then(self.world.pose(body))))
            })
    }
}

/// 拡大や傾きを含む行列を、回転と、その前にする変換に分けたもの。
struct Decomposed {
    rotation: QuaternionD,
    /// 回転の前にする、拡大や傾き。平行移動は含まない。
    stretch: MatrixD,
}

/// 行列で変換した後の、X軸、Y軸、Z軸。
fn axes_of(matrix: &MatrixD) -> [VectorD; 3] {
    let [x, y, z, _] = matrix.m;
    [x, y, z].map(|[x, y, z, _]| VectorD::new(x, y, z))
}

/// 平行移動を除いた部分を分ける。
fn decompose(matrix: &MatrixD) -> Decomposed {
    let [x_axis, y_axis, z_axis] = axes_of(matrix);
    let first = x_axis.normalize();
    let axes = first.and_then(|x| {
        let z = x.cross(y_axis).normalize()?;
        Some([x, z.cross(x), z])
    });
    let axes = axes.or_else(|| {
        // X軸の方向につぶれていれば、残りの2つの軸から決める。
        let y = y_axis.normalize()?;
        let x = y.cross(z_axis).normalize()?;
        Some([x, y, x.cross(y)])
    });
    let zero = VectorD::new(0.0, 0.0, 0.0);
    let rotation = axes.map_or(MatrixD::IDENTITY, |[x, y, z]| {
        MatrixD::from_axes(x, y, z, zero)
    });
    let linear = MatrixD::from_axes(x_axis, y_axis, z_axis, zero);
    Decomposed {
        rotation: to_quaternion(&rotation),
        stretch: linear * rotation.transpose(),
    }
}

/// 回転だけの行列を、四元数にする。
fn to_quaternion(matrix: &MatrixD) -> QuaternionD {
    let [[xx, xy, xz, _], [yx, yy, yz, _], [zx, zy, zz, _], _] = matrix.m;
    // 桁落ちしないように、最も大きい成分を先に求める。
    let candidates = [
        [xx - yy - zz, xy + yx, zx + xz, yz - zy],
        [xy + yx, yy - zz - xx, yz + zy, zx - xz],
        [zx + xz, yz + zy, zz - xx - yy, xy - yx],
        [yz - zy, zx - xz, xy - yx, xx + yy + zz],
    ];
    let largest = (0..4)
        .max_by(|&a, &b| candidates[a][a].total_cmp(&candidates[b][b]))
        .unwrap_or(3);
    let mut values = candidates[largest];
    values[largest] += 1.0;
    let [x, y, z, w] = values;
    normalize(QuaternionD::new(x, y, z, w)).unwrap_or(QuaternionD::IDENTITY)
}

fn rotation_matrix(rotation: QuaternionD) -> MatrixD {
    let [x, y, z] = Basis::new(rotation).0;
    MatrixD::from_axes(x, y, z, VectorD::new(0.0, 0.0, 0.0))
}

/// 物理演算を計算する空間でのモデルの姿勢と、その空間とワールド座標の関係。
///
/// 物理演算は、モデルを拡大や反転する前の大きさと形で計算する。剛体の形は、拡大や反転で変えられないためである。
#[derive(Debug, Clone, Copy)]
struct Space {
    pose: Rigid,
    /// モデルの原点の、ワールド座標での位置。
    origin: VectorD,
    /// モデルが反転しているか。反転していれば、ワールド座標のZ軸を反転した空間で計算する。反転したまま計算すると、
    /// モデルを動かしたときに、剛体が遅れる向きが逆になる。
    is_mirrored: bool,
}

impl Space {
    /// `model`の平行移動は使わない。`pose`の位置は0にする。
    ///
    /// ワールド座標での移動や重力を、この空間での値に変える行列も返す。モデルをほとんど見えない大きさか、つぶれた形に
    /// するときは、`None`を返す。
    fn new(model: &MatrixD) -> Option<(Self, MatrixD)> {
        let [x, y, z] = axes_of(model);
        let determinant = x.cross(y).dot(z);
        let scale = determinant.abs().cbrt();
        if !(scale > 1e-6 && scale < 1e6) {
            return None;
        }
        let is_mirrored = determinant < 0.0;
        let zero = VectorD::new(0.0, 0.0, 0.0);
        let side = if is_mirrored { -1.0 } else { 1.0 };
        let mirror = MatrixD::scaling(VectorD::new(1.0, 1.0, side));
        let linear = MatrixD::from_axes(x, y, z, zero) * mirror;
        let rotation = decompose(&linear).rotation;
        let from_world = mirror * linear.inverse()? * rotation_matrix(rotation);
        let space = Self {
            pose: Rigid {
                rotation,
                translation: zero,
            },
            origin: model.translation_element(),
            is_mirrored,
        };
        Some((space, from_world))
    }
}

/// 実時間で計算する、モデルの物理演算の状態です。
///
/// モデルごとに1つ作ります。[`ModelPhysics::calculate`]に、アニメーションで決まるフレームの姿勢を渡して時間を進めると、
/// 剛体で動くフレームの姿勢を返します。
///
/// 拡大や反転したモデルでは、拡大や反転する前の形で計算し、結果を拡大や反転します。大きさによらず、同じように動きます。
///
/// ジョイントでつないだ剛体の質量が100倍より大きく違うと、つなぎ目が離れたり、飛び散ったりすることがあります。
pub struct ModelPhysics {
    rig: PhysicsRig,
    /// ワールド座標での重力。
    gravity: VectorD,
    /// 前に計算したときの値。`None`なら、次の計算で、剛体をフレームの姿勢に合わせる。
    space: Option<Space>,
}

impl std::fmt::Debug for ModelPhysics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelPhysics").finish_non_exhaustive()
    }
}

impl ModelPhysics {
    /// 1回の[`ModelPhysics::calculate`]で進める時間の上限。単位は秒です。
    pub const MAX_TIME: f64 = 1.0;

    /// `initial`は、モデルを動かさないときの、すべてのフレームの初期状態の行列です。
    ///
    /// 重力は、下向きに[`Physics::world_gravity`]です。
    ///
    /// # Errors
    ///
    /// - 剛体が2048個か、ジョイントが8192個を超えるとき: [`ModelError::TooLarge`]
    /// - 剛体のフレームが`initial`にないときと、ジョイントの剛体が`physics`にないとき: [`ModelError::Corrupted`]
    pub fn new(physics: &Physics, initial: &[MatrixD]) -> Result<Self, ModelError> {
        let mut frames = physics.rigid_bodies.iter().map(|body| body.target_frame);
        if frames.any(|frame| frame.is_some_and(|frame| frame >= initial.len())) {
            return Err(ModelError::corrupted("剛体のフレームが不正です"));
        }
        let mut bodies = (physics.joints.iter())
            .flat_map(|joint| [joint.rigid_body_a, joint.rigid_body_b])
            .flatten();
        if bodies.any(|body| body >= physics.rigid_bodies.len()) {
            return Err(ModelError::corrupted("ジョイントの剛体が不正です"));
        }
        let initial = |frame: Option<usize>| {
            frame.map_or(Rigid::IDENTITY, |frame| Rigid {
                rotation: decompose(&initial[frame]).rotation,
                translation: initial[frame].translation_element(),
            })
        };
        Ok(Self {
            rig: PhysicsRig::new(physics, initial, |_| true)?,
            gravity: VectorD::new(0.0, finite_or_zero(physics.world_gravity), 0.0),
            space: None,
        })
    }

    /// 重力を設定します。
    pub fn set_world_gravity(&mut self, gravity: Vector) {
        let [x, y, z] = to_array(gravity);
        self.gravity = VectorD::new(x, y, z);
    }

    /// 次に計算するときに、剛体をフレームの姿勢に合わせて、止まった状態から始めます。
    pub fn reset_state(&mut self) {
        self.space = None;
    }

    /// `time`秒だけ進めて、物理演算で動くフレームの番号と、フレームの座標をワールド座標に変える行列を返します。
    ///
    /// 60分の1秒ごとに分けて計算します。0以下の時間では進めません。[`ModelPhysics::MAX_TIME`]より長い時間は、
    /// [`ModelPhysics::MAX_TIME`]とみなします。
    ///
    /// `frames`は、剛体がないとしたときの、すべてのフレームの行列、`model`は、モデルの座標をワールド座標に変える
    /// 行列です。`model`が、モデルをほとんど見えない大きさか、つぶれた形にするときは、計算せずに空の並びを返します。
    ///
    /// # Panics
    ///
    /// 剛体のフレームが`frames`にないとき。
    pub fn calculate(
        &mut self,
        frames: &[MatrixD],
        model: &MatrixD,
        time: f64,
    ) -> Vec<(usize, MatrixD)> {
        let previous = self.space.take();
        // 透視投影のような成分は使わない。
        let [x, y, z] = axes_of(model);
        let model = MatrixD::from_axes(x, y, z, model.translation_element());
        let (Some((mut space, from_world)), Some(to_model)) = (Space::new(&model), model.inverse())
        else {
            return Vec::new();
        };
        let world = &mut self.rig.world;
        if let Some(previous) = previous {
            // 動いた分だけを加えると、途中で大きさを変えても、剛体が振り回されない。
            let motion = (space.origin - previous.origin).transform_sr(&from_world);
            space.pose.translation = previous.pose.translation;
            if space.is_mirrored != previous.is_mirrored {
                world.move_with(&previous.pose, &space.pose);
            }
            space.pose.translation += motion;
        }
        // 倍率が軸ごとに違っても、重力の強さは変えない。
        world.gravity = (self.gravity.transform_sr(&from_world).normalize())
            .map_or(self.gravity, |direction| direction * self.gravity.size());

        // モデルの座標での、フレームの姿勢。
        let matrices: Vec<_> = (self.rig.links.iter())
            .map(|link| {
                link.frame
                    .map_or(MatrixD::IDENTITY, |frame| frames[frame] * to_model)
            })
            .collect();
        let bodies: Vec<_> = (self.rig.links.iter().zip(&matrices))
            .map(|(link, matrix)| {
                let pose = Rigid {
                    rotation: decompose(matrix).rotation * link.offset.rotation,
                    translation: link.offset.translation.transform(matrix),
                };
                pose.then(&space.pose)
            })
            .collect();
        if previous.is_none() {
            world.reset(&bodies);
        }
        self.space = Some(space);
        if time > 0.0 {
            let time = time.min(Self::MAX_TIME);
            // 16.67ミリ秒のように、丸めた時間を2回に分けない。
            let step_num = (time * f64::from(STEPS_PER_SECOND) - 0.01).ceil().max(1.0);
            world.advance(&bodies, time, step_num as u32);
        }

        (self.rig.links.iter().zip(&matrices).enumerate())
            .filter(|(_, (link, _))| link.drives)
            .filter_map(|(body, (link, matrix))| {
                let frame = link.frame?;
                let pose = self.rig.world.pose(body).relative_to(&space.pose);
                let rotation = pose.rotation * link.offset.rotation.conjugate();
                let matrix = decompose(matrix).stretch * rotation_matrix(rotation);
                let origin = link.offset.translation.transform_sr(&matrix);
                let position = pose.translation - origin;
                Some((frame, matrix * MatrixD::translation(position) * model))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RigidBodyShape;

    #[test]
    fn 時間を60分の1秒ずつの回数に分ける() {
        let physics = Physics {
            world_gravity: 0.0,
            rigid_bodies: vec![RigidBody {
                name: String::new(),
                target_frame: Some(0),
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
            }],
            joints: Vec::new(),
        };
        let frames = [MatrixD::IDENTITY];
        let work = |time: f64| {
            let mut physics = ModelPhysics::new(&physics, &frames).expect("作れること");
            physics.calculate(&frames, &MatrixD::IDENTITY, time);
            physics.rig.world.work()
        };
        let once = work(1.0 / 60.0);
        for (time, num) in [
            (0.0, 0),
            (1e-6, 1),
            // ミリ秒を小数点以下2桁に丸めた時間は、余計に分けない。
            (0.01667, 1),
            (0.0168, 1),
            (0.017, 2),
            (0.1, 6),
            (1.0, 60),
            (2.0, 60),
        ] {
            assert_eq!(work(time), once * num, "{time}");
        }
    }
}
