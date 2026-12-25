//! 実時間の物理演算(`ModelPhysics`)の試験です。
//!
//! 期待値は、運動方程式の解と、剛体の寸法から決めます。
//!
//! 許容範囲は、時間の刻み`H`(60分の1秒)から、実装の前に決めました。加速度`a`で動く物は、1回の計算の始めと終わりの
//! どちらの速度で動かすかによって、`t`秒後の位置が`a * t * H`まで変わります。
//!
//! - 落下と滑り: 位置の差は`a * t * H`以下
//! - 静止: 重なりは`g * H * H`以下。1回の計算で、重力で動く長さです
//! - 関節の範囲: はみ出しは、2倍の`g / 腕の長さ * H * H`以下
//! - 振動: 位置の差は、1回の計算で動く長さ`振幅 * ω * H`と、刻みによる周期のずれ`振幅 * ωt * (ωH)² / 24`の和以下
//! - 跳ね返り: 高さの差は、ぶつかる速さで1回の計算の間に動く長さ以下

use std::f64::consts::{FRAC_PI_2, TAU};

use dxrust_core::math::{MatrixD, Vector, VectorD};
use dxrust_model::*;

const H: f64 = 1.0 / 60.0;
const G: f64 = 10.0;
/// すべてのグループ。
const ALL: u32 = 0xffff;

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn d(x: f64, y: f64, z: f64) -> VectorD {
    VectorD::new(x, y, z)
}

fn axis(index: usize) -> VectorD {
    let [x, y, z] = [0, 1, 2].map(|other| if other == index { 1.0 } else { 0.0 });
    d(x, y, z)
}

fn single(vector: VectorD) -> Vector {
    f(vector.x as f32, vector.y as f32, vector.z as f32)
}

fn at(x: f64, y: f64, z: f64) -> MatrixD {
    MatrixD::translation(d(x, y, z))
}

/// 軸の周りの回転。
fn turn(index: usize, angle: f64) -> MatrixD {
    let (sin, cos) = angle.sin_cos();
    let mut matrix = MatrixD::IDENTITY;
    let (first, second) = ((index + 1) % 3, (index + 2) % 3);
    matrix.m[first][first] = cos;
    matrix.m[first][second] = sin;
    matrix.m[second][first] = -sin;
    matrix.m[second][second] = cos;
    matrix
}

fn position(matrix: &MatrixD) -> VectorD {
    matrix.translation_element()
}

fn row(matrix: &MatrixD, index: usize) -> VectorD {
    let [x, y, z, _] = matrix.m[index];
    d(x, y, z)
}

fn is_finite(matrix: &MatrixD) -> bool {
    matrix.m.iter().flatten().all(|value| value.is_finite())
}

#[track_caller]
fn assert_near(actual: VectorD, expected: VectorD, tolerance: f64) {
    let difference = (actual - expected).size();
    assert!(
        difference <= tolerance,
        "{actual:?}は{expected:?}から{difference}離れていて、{tolerance}を超えます"
    );
}

fn body(shape: RigidBodyShape, size: Vector, body_type: RigidBodyType) -> RigidBody {
    RigidBody {
        name: String::new(),
        target_frame: None,
        group_index: 0,
        group_target: 0,
        shape,
        size,
        position: Vector::default(),
        rotation: Vector::default(),
        weight: 1.0,
        position_damping: 0.0,
        rotation_damping: 0.0,
        recoil: 0.0,
        friction: 0.0,
        body_type,
        no_copy_to_bone: false,
    }
}

fn ball(radius: f32) -> RigidBody {
    body(
        RigidBodyShape::Sphere,
        f(radius, 0.0, 0.0),
        RigidBodyType::Physics,
    )
}

fn fixed_ball() -> RigidBody {
    RigidBody {
        body_type: RigidBodyType::Bone,
        ..ball(0.1)
    }
}

/// 上の面が`y = 0`にある床。
fn floor() -> (RigidBody, MatrixD) {
    let floor = body(RigidBodyShape::Box, f(20.0, 1.0, 20.0), RigidBodyType::Bone);
    let floor = RigidBody {
        group_target: ALL,
        friction: 1.0,
        recoil: 1.0,
        ..floor
    };
    (floor, at(0.0, -1.0, 0.0))
}

fn joint(a: usize, b: usize, position: Vector) -> Joint {
    Joint {
        name: String::new(),
        rigid_body_a: Some(a),
        rigid_body_b: Some(b),
        position,
        rotation: Vector::default(),
        constrain_position: [Vector::default(); 2],
        constrain_rotation: [Vector::default(); 2],
        spring_position: Vector::default(),
        spring_rotation: Vector::default(),
    }
}

/// 剛体ごとに、同じ姿勢のフレームが1つあるモデル。
struct Scene {
    physics: ModelPhysics,
    frames: Vec<MatrixD>,
    poses: Vec<MatrixD>,
}

impl Scene {
    fn new(bodies: Vec<(RigidBody, MatrixD)>, joints: Vec<Joint>, gravity: Vector) -> Self {
        let (mut rigid_bodies, frames): (Vec<_>, Vec<_>) = bodies.into_iter().unzip();
        for (index, body) in rigid_bodies.iter_mut().enumerate() {
            body.target_frame = Some(index);
        }
        let physics = Physics {
            world_gravity: 0.0,
            rigid_bodies,
            joints,
        };
        let mut physics = ModelPhysics::new(&physics, &frames).unwrap();
        physics.set_world_gravity(gravity);
        Self {
            physics,
            poses: frames.clone(),
            frames,
        }
    }

    /// 1回進めて、すべてのフレームの姿勢を更新する。
    fn advance(&mut self, time: f64) {
        let results = self
            .physics
            .calculate(&self.frames, &MatrixD::IDENTITY, time);
        self.poses = self.frames.clone();
        for (frame, matrix) in results {
            self.poses[frame] = matrix;
        }
    }

    fn run(&mut self, step_num: usize) {
        for _ in 0..step_num {
            self.advance(H);
        }
    }

    fn position(&self, index: usize) -> VectorD {
        position(&self.poses[index])
    }
}

#[test]
fn 重力の向きに等加速度で落ちる() {
    for gravity in [d(0.0, -G, 0.0), d(3.0, -4.0, 12.0)] {
        let start = d(1.0, 2.0, 3.0);
        let mut scene = Scene::new(
            vec![(ball(0.5), at(1.0, 2.0, 3.0))],
            vec![],
            single(gravity),
        );
        for step in 1..=120 {
            scene.advance(H);
            let time = f64::from(step) * H;
            let expected = start + gravity * (time * time / 2.0);
            assert_near(scene.position(0), expected, gravity.size() * time * H);
        }
    }
}

#[test]
fn 最初の重力はモデルに記録された値の下向きになる() {
    let physics = Physics {
        world_gravity: -G as f32,
        rigid_bodies: vec![RigidBody {
            target_frame: Some(1),
            ..ball(0.5)
        }],
        joints: vec![],
    };
    let frames = [MatrixD::IDENTITY; 2];
    let mut physics = ModelPhysics::new(&physics, &frames).unwrap();
    let result = physics.calculate(&frames, &MatrixD::IDENTITY, 1.0);
    let [(1, matrix)] = result[..] else {
        panic!("{result:?}");
    };
    assert_near(position(&matrix), d(0.0, -G / 2.0, 0.0), G * H);
}

#[test]
fn 移動の減衰は1秒当たりに失う速さの割合になる() {
    for damping in [0.5_f32, 0.9, 1.0] {
        let falling = RigidBody {
            position_damping: damping,
            ..ball(0.5)
        };
        let mut scene = Scene::new(
            vec![(falling, at(0.0, 0.0, 0.0))],
            vec![],
            f(0.0, 0.0, 10.0),
        );
        for step in 1..=120 {
            scene.advance(H);
            let time = f64::from(step) * H;
            // 速度vの変化は、g - c * v。減衰が1なら、動かない。
            let c = -(1.0 - f64::from(damping)).ln();
            let expected = if c.is_finite() {
                G / c * (time - (1.0 - (-c * time).exp()) / c)
            } else {
                0.0
            };
            assert_near(scene.position(0), d(0.0, 0.0, expected), G * time * H);
        }
    }
}

/// 質量が1で、`shape`の形の、各軸の慣性モーメント。
fn inertia(shape: RigidBodyShape, size: Vector) -> [f64; 3] {
    let [x, y, z] = [size.x, size.y, size.z].map(f64::from);
    match shape {
        RigidBodyShape::Sphere => [0.4 * x * x; 3],
        RigidBodyShape::Box => [
            (y * y + z * z) / 3.0,
            (z * z + x * x) / 3.0,
            (x * x + y * y) / 3.0,
        ],
        RigidBodyShape::Capsule => {
            // 円柱と、2つの半球の和。
            let (cylinder, sphere) = (x * x * y, 4.0 / 3.0 * x * x * x);
            let (cylinder, sphere) = (cylinder / (cylinder + sphere), sphere / (cylinder + sphere));
            let along = cylinder * x * x / 2.0 + sphere * 0.4 * x * x;
            // 半球の重心は、平らな面から半径の8分の3の所にある。
            let center = y / 2.0 + 3.0 / 8.0 * x;
            let across = cylinder * (x * x / 4.0 + y * y / 12.0)
                + sphere * ((0.4 - 9.0 / 64.0) * x * x + center * center);
            [across, along, across]
        }
    }
}

/// `amplitude`から放した、角振動数`omega`の振動と比べるときの許容範囲。
fn vibration_tolerance(amplitude: f64, omega: f64, time: f64) -> f64 {
    let step = omega * H;
    amplitude * (step + omega * time * step * step / 24.0)
}

#[test]
fn 回転のばねは慣性モーメントで決まる周期で揺れる() {
    let shapes = [
        (RigidBodyShape::Sphere, f(0.5, 0.0, 0.0)),
        (RigidBodyShape::Box, f(0.3, 0.6, 1.1)),
        (RigidBodyShape::Capsule, f(0.4, 1.7, 0.0)),
        // 髪のように細い形。
        (RigidBodyShape::Capsule, f(0.05, 2.0, 0.0)),
    ];
    let omega = TAU;
    let amplitude = 0.3;
    for (shape, size) in shapes {
        for index in 0..3 {
            for weight in [1.0_f32, 2.5] {
                let swinging = RigidBody {
                    weight,
                    ..body(shape, size, RigidBodyType::Physics)
                };
                let stiffness = inertia(shape, size)[index] * f64::from(weight) * omega * omega;
                let spring = Joint {
                    spring_rotation: single(axis(index) * stiffness),
                    constrain_rotation: [f(-1.0, -1.0, -1.0), f(1.0, 1.0, 1.0)],
                    ..joint(0, 1, Vector::default())
                };
                let bodies = vec![
                    (fixed_ball(), MatrixD::IDENTITY),
                    (swinging, MatrixD::IDENTITY),
                ];
                let mut scene = Scene::new(bodies, vec![spring], Vector::default());
                // ジョイントの基準の姿勢から回して放す。
                scene.frames[1] = turn(index, amplitude);
                let first = (index + 1) % 3;
                let second = (index + 2) % 3;
                for step in 1..=120 {
                    scene.advance(H);
                    let time = f64::from(step) * H;
                    let axis = row(&scene.poses[1], first);
                    let values = [axis.x, axis.y, axis.z];
                    let angle = values[second].atan2(values[first]);
                    let expected = amplitude * (omega * time).cos();
                    assert!(
                        (angle - expected).abs() <= vibration_tolerance(amplitude, omega, time),
                        "{shape:?} 軸{index} {step}回 {angle} {expected}"
                    );
                }
            }
        }
    }
}

#[test]
fn 移動のばねは質量で決まる周期で揺れて減衰する() {
    let omega = TAU;
    let amplitude = 2.0;
    for index in 0..3 {
        for damping in [0.0_f32, 0.6] {
            let swinging = RigidBody {
                weight: 2.5,
                position_damping: damping,
                ..ball(0.5)
            };
            let spring = Joint {
                spring_position: single(axis(index) * (2.5 * omega * omega)),
                constrain_position: [f(-9.0, -9.0, -9.0), f(9.0, 9.0, 9.0)],
                ..joint(0, 1, Vector::default())
            };
            let bodies = vec![
                (fixed_ball(), MatrixD::IDENTITY),
                (swinging, MatrixD::IDENTITY),
            ];
            let mut scene = Scene::new(bodies, vec![spring], Vector::default());
            scene.frames[1] = MatrixD::translation(axis(index) * amplitude);
            // x'' = -c x' - ω² x の解。
            let half = -(1.0 - f64::from(damping)).ln() / 2.0;
            let damped = (omega * omega - half * half).sqrt();
            for step in 1..=120 {
                scene.advance(H);
                let time = f64::from(step) * H;
                let (sin, cos) = (damped * time).sin_cos();
                let expected = amplitude * (-half * time).exp() * (cos + half / damped * sin);
                assert_near(
                    scene.position(1),
                    axis(index) * expected,
                    vibration_tolerance(amplitude, omega, time),
                );
            }
        }
    }
}

#[test]
fn 回転の減衰は1秒当たりに失う角速度の割合になる() {
    let omega = TAU;
    let swinging = RigidBody {
        rotation_damping: 0.6,
        ..ball(0.5)
    };
    let spring = Joint {
        spring_rotation: f((0.4 * 0.25 * omega * omega) as f32, 0.0, 0.0),
        constrain_rotation: [f(-1.0, 0.0, 0.0), f(1.0, 0.0, 0.0)],
        ..joint(0, 1, Vector::default())
    };
    let bodies = vec![
        (fixed_ball(), MatrixD::IDENTITY),
        (swinging, MatrixD::IDENTITY),
    ];
    let mut scene = Scene::new(bodies, vec![spring], Vector::default());
    scene.frames[1] = turn(0, 0.5);
    let half = -(1.0 - 0.6_f64).ln() / 2.0;
    let damped = (omega * omega - half * half).sqrt();
    for step in 1..=120 {
        scene.advance(H);
        let time = f64::from(step) * H;
        let (sin, cos) = (damped * time).sin_cos();
        let expected = 0.5 * (-half * time).exp() * (cos + half / damped * sin);
        let axis = row(&scene.poses[1], 1);
        let angle = axis.z.atan2(axis.y);
        assert!((angle - expected).abs() <= vibration_tolerance(0.5, omega, time));
    }
}

#[test]
fn 固いばねでも振幅が増えない() {
    // 時間の刻みに対して固すぎるばね。安定しない計算では、すぐに発散する。始めの速度で動かす割合が最も大きい
    // `(ωH)² = 0.5`のとき、振幅は、運動方程式の解の`1 / √(1 - 0.5 / 4)`倍になる。
    let limit = 1.0 / (1.0_f64 - 0.5 / 4.0).sqrt() + 1e-6;
    for stiffness in [1e3_f32, 1e5, 1e9] {
        let spring = Joint {
            spring_position: f(stiffness, stiffness, stiffness),
            spring_rotation: f(stiffness, stiffness, stiffness),
            constrain_position: [f(-9.0, -9.0, -9.0), f(9.0, 9.0, 9.0)],
            constrain_rotation: [f(-1.0, -1.0, -1.0), f(1.0, 1.0, 1.0)],
            ..joint(0, 1, Vector::default())
        };
        let bodies = vec![
            (fixed_ball(), MatrixD::IDENTITY),
            (ball(0.5), MatrixD::IDENTITY),
        ];
        let mut scene = Scene::new(bodies, vec![spring.clone()], Vector::default());
        scene.frames[1] = turn(2, 0.5) * at(1.0, 0.0, 0.0);
        for _ in 0..600 {
            scene.advance(H);
            assert!(scene.position(1).size() <= limit, "{stiffness}");
            assert!(row(&scene.poses[1], 0).x >= (0.5 * limit).cos());
        }
        // 重さの分だけ伸びた所で釣り合う。
        let mut scene = Scene::new(
            vec![
                (fixed_ball(), MatrixD::IDENTITY),
                (
                    RigidBody {
                        position_damping: 0.99,
                        ..ball(0.5)
                    },
                    MatrixD::IDENTITY,
                ),
            ],
            vec![spring],
            f(0.0, -G as f32, 0.0),
        );
        scene.run(600);
        assert_near(
            scene.position(1),
            d(0.0, -G / f64::from(stiffness), 0.0),
            G * H * H,
        );
    }
}

/// `upper`を`lower`の上に落として、止まったときの高さを返す。
fn settle(lower: (RigidBody, MatrixD), upper: RigidBody, pose: MatrixD) -> VectorD {
    let upper = RigidBody {
        group_target: ALL,
        friction: 1.0,
        position_damping: 0.1,
        rotation_damping: 0.1,
        ..upper
    };
    let start = pose.m[3][1];
    let mut scene = Scene::new(vec![lower, (upper, pose)], vec![], f(0.0, -G as f32, 0.0));
    scene.run(180);
    let before = scene.position(1);
    assert!(before.y < start, "落ちていません");
    scene.run(1);
    // 止まった速さは、重力で1回に増える速さより遅い。
    assert!((scene.position(1) - before).size() <= G * H * H);
    scene.position(1)
}

#[test]
fn 形ごとの寸法の高さで止まる() {
    let lying = turn(0, FRAC_PI_2);
    let shape = |shape, size| body(shape, size, RigidBodyType::Physics);
    let capsule = shape(RigidBodyShape::Capsule, f(0.3, 1.2, 0.0));
    let cases = [
        ("球", ball(0.7), MatrixD::IDENTITY, 0.7),
        (
            "箱のX",
            shape(RigidBodyShape::Box, f(0.4, 0.8, 0.6)),
            turn(2, FRAC_PI_2),
            0.4,
        ),
        (
            "箱のY",
            shape(RigidBodyShape::Box, f(0.4, 0.8, 0.6)),
            MatrixD::IDENTITY,
            0.8,
        ),
        (
            "箱のZ",
            shape(RigidBodyShape::Box, f(0.4, 0.8, 0.6)),
            turn(0, FRAC_PI_2),
            0.6,
        ),
        ("立てたカプセル", capsule.clone(), MatrixD::IDENTITY, 0.9),
        ("寝かせたカプセル", capsule, lying, 0.3),
    ];
    for (name, body, rotation, height) in cases {
        let end = settle(floor(), body, rotation * at(1.0, height + 0.3, 2.0));
        println!("{name}: {end:?}");
        assert_near(end, d(1.0, height, 2.0), G * H * H);
    }
}

#[test]
fn 箱でない剛体の上でも止まる() {
    let fixed = |shape, size| RigidBody {
        friction: 1.0,
        group_target: ALL,
        ..body(shape, size, RigidBodyType::Bone)
    };
    let round = fixed(RigidBodyShape::Sphere, f(1.0, 0.0, 0.0));
    let capsule = fixed(RigidBodyShape::Capsule, f(0.5, 2.0, 0.0));
    let slab = body(
        RigidBodyShape::Box,
        f(1.0, 0.25, 1.0),
        RigidBodyType::Physics,
    );
    let small = body(
        RigidBodyShape::Capsule,
        f(0.3, 1.0, 0.0),
        RigidBodyType::Physics,
    );
    // 真上に置くと、傾かずに止まる。
    let end = settle(
        (round.clone(), at(0.0, 0.0, 0.0)),
        ball(0.5),
        at(0.0, 1.7, 0.0),
    );
    assert_near(end, d(0.0, 1.5, 0.0), G * H * H);
    let end = settle(
        (round.clone(), at(0.0, 0.0, 0.0)),
        slab.clone(),
        at(0.0, 1.5, 0.0),
    );
    assert_near(end, d(0.0, 1.25, 0.0), G * H * H);
    let lying_x = turn(2, FRAC_PI_2);
    let lying_z = turn(0, FRAC_PI_2);
    let end = settle((capsule.clone(), lying_x), slab, at(0.0, 1.0, 0.0));
    assert_near(end, d(0.0, 0.75, 0.0), G * H * H);
    // 十字に重ねたカプセル。
    let end = settle((capsule, lying_x), small, lying_z * at(0.0, 1.0, 0.0));
    assert_near(end, d(0.0, 0.8, 0.0), G * H * H);
}

#[test]
fn 摩擦の係数の積で滑るか止まるかが決まる() {
    let angle = 0.3_f64;
    let (sin, cos) = angle.sin_cos();
    let slope = turn(2, angle);
    // 斜面に沿って下る向き。
    let down = d(-cos, -sin, 0.0);
    for (friction, other) in [(0.0_f32, 1.0_f32), (0.4, 0.5), (0.5, 1.0), (1.0, 0.25)] {
        let (floor, _) = floor();
        let floor = RigidBody {
            friction: other,
            ..floor
        };
        let sliding = RigidBody {
            friction,
            group_target: ALL,
            ..body(
                RigidBodyShape::Box,
                f(0.5, 0.25, 0.5),
                RigidBodyType::Physics,
            )
        };
        let start = at(0.0, 0.25, 0.0) * slope;
        let bodies = vec![(floor, at(0.0, -1.0, 0.0) * slope), (sliding, start)];
        let mut scene = Scene::new(bodies, vec![], f(0.0, -G as f32, 0.0));
        let friction = f64::from(friction) * f64::from(other);
        let acceleration = (G * (sin - friction * cos)).max(0.0);
        for step in 1..=60 {
            scene.advance(H);
            let time = f64::from(step) * H;
            assert_near(
                scene.position(1),
                position(&start) + down * (acceleration * time * time / 2.0),
                G * time * H,
            );
        }
        if acceleration == 0.0 {
            assert_near(scene.position(1), position(&start), G * H * H);
        }
    }
}

#[test]
fn 摩擦が斜面の傾きにわずかに足りなければ滑る() {
    let angle = 0.3_f64;
    let slope = turn(2, angle);
    // 傾きの正接が、滑り始める係数になる。その5%下と5%上。
    for (rate, slides) in [(0.95, true), (1.05, false)] {
        let sliding = RigidBody {
            friction: (angle.tan() * rate) as f32,
            group_target: ALL,
            ..body(
                RigidBodyShape::Box,
                f(0.5, 0.25, 0.5),
                RigidBodyType::Physics,
            )
        };
        let start = at(0.0, 0.25, 0.0) * slope;
        let bodies = vec![(floor().0, at(0.0, -1.0, 0.0) * slope), (sliding, start)];
        let mut scene = Scene::new(bodies, vec![], f(0.0, -G as f32, 0.0));
        scene.run(180);
        let moved = (scene.position(1) - position(&start)).size();
        if slides {
            let expected = G * angle.sin() * (1.0 - rate) * 3.0 * 3.0 / 2.0;
            assert!((moved - expected).abs() <= G * angle.sin() * (1.0 - rate) * 3.0 * H * 2.0);
        } else {
            assert!(moved <= G * H * H, "{moved}");
        }
    }
}

#[test]
fn 反発力の積の割合の速さで跳ね返る() {
    for (recoil, other) in [(0.5_f32, 1.0_f32), (1.0, 0.8), (0.0, 1.0)] {
        let (floor, floor_pose) = floor();
        let floor = RigidBody {
            recoil: other,
            ..floor
        };
        let falling = RigidBody {
            recoil,
            group_target: ALL,
            ..ball(0.5)
        };
        let height = 3.0;
        let bodies = vec![(floor, floor_pose), (falling, at(0.0, 0.5 + height, 0.0))];
        let mut scene = Scene::new(bodies, vec![], f(0.0, -G as f32, 0.0));
        let speed = (2.0 * G * height).sqrt();
        let fall = speed / G;
        let rate = f64::from(recoil) * f64::from(other);
        // 落ちた後、次に落ちるまでの間の最も高い位置。
        scene.run(((fall + 0.05) / H) as usize);
        let mut highest = 0.0_f64;
        for _ in 0..((2.0 * fall * rate) / H) as usize {
            scene.advance(H);
            highest = highest.max(scene.position(1).y - 0.5);
        }
        assert!(
            (highest - rate * rate * height).abs() <= speed * H,
            "{recoil} {other} {highest}"
        );
    }
}

#[test]
fn 両方が相手のグループを指定したときだけ衝突する() {
    // 上のグループ、上の相手、下のグループ、下の相手、衝突するか。
    let cases = [
        (0, 1 << 0, 0, 1 << 0, true),
        (3, 1 << 15, 15, 1 << 3, true),
        (3, 1 << 15, 15, 1 << 2, false),
        (3, 1 << 14, 15, 1 << 3, false),
        (3, 0, 15, ALL, false),
        (31, 1 << 1, 1, 1 << 31, true),
        // 表せない番号は、どれとも衝突しない。
        (32, u32::MAX, 0, u32::MAX, false),
        (-1, u32::MAX, 0, u32::MAX, false),
    ];
    for (group_index, group_target, floor_index, floor_target, collides) in cases {
        let (floor, floor_pose) = floor();
        let floor = RigidBody {
            group_index: floor_index,
            group_target: floor_target,
            ..floor
        };
        let falling = RigidBody {
            group_index,
            group_target,
            ..ball(0.5)
        };
        let bodies = vec![(floor, floor_pose), (falling, at(0.0, 0.6, 0.0))];
        let mut scene = Scene::new(bodies, vec![], f(0.0, -G as f32, 0.0));
        scene.run(60);
        let height = scene.position(1).y;
        if collides {
            assert!((height - 0.5).abs() <= G * H * H, "{group_index} {height}");
        } else {
            assert!(height < -4.0, "{group_index} {height}");
        }
    }
}

#[test]
fn 回転は指定した範囲の両端で止まる() {
    let arm = 2.0;
    let (min, max) = (-0.7_f32, 0.4_f32);
    for index in 0..3 {
        // 腕の先に重りを付け、回転の軸と腕に垂直な向きに引く。
        let along = axis((index + 1) % 3);
        let across = axis((index + 2) % 3);
        for pull in [1.0, -1.0] {
            let limits = |value: f32| single(axis(index) * f64::from(value));
            let hinge = Joint {
                constrain_rotation: [limits(min), limits(max)],
                ..joint(0, 1, Vector::default())
            };
            let weight = RigidBody {
                position_damping: 0.5,
                rotation_damping: 0.5,
                ..ball(0.1)
            };
            let bodies = vec![
                (fixed_ball(), MatrixD::IDENTITY),
                (weight, MatrixD::translation(along * arm)),
            ];
            let gravity = single(across * (pull * G));
            let mut scene = Scene::new(bodies, vec![hinge], gravity);
            // 角度は、2つ目の剛体から見た1つ目の剛体の向きなので、2つ目の剛体は逆に回る。原典が使うBulletの
            // 6軸のジョイントの決め方で、Bullet 3.24でも同じ端で止まる。
            let end = f64::from(if pull > 0.0 { -min } else { -max });
            let tolerance = 2.0 * G / arm * H * H;
            for step in 0..300 {
                scene.advance(H);
                let position = scene.position(1);
                let angle = position.dot(across).atan2(position.dot(along));
                assert!(angle * pull <= end * pull + tolerance, "{angle} {end}");
                assert!((position.size() - arm).abs() <= G * H * H * 4.0);
                if step == 299 {
                    assert!((angle - end).abs() <= tolerance, "軸{index} {angle} {end}");
                }
            }
        }
    }
}

#[test]
fn 移動はジョイントの向きの範囲の両端で止まる() {
    // X、Y、Zの順に回した後の軸。
    let rotation = [0.4_f64, -0.6, 0.9];
    let matrix = turn(0, rotation[0]) * turn(1, rotation[1]) * turn(2, rotation[2]);
    for index in 0..3 {
        let direction = row(&matrix, index);
        for (pull, end) in [(1.0, 0.75), (-1.0, -1.5)] {
            let slide = Joint {
                rotation: f(rotation[0] as f32, rotation[1] as f32, rotation[2] as f32),
                constrain_position: [single(axis(index) * -1.5), single(axis(index) * 0.75)],
                ..joint(0, 1, f(1.0, 1.0, 1.0))
            };
            let bodies = vec![
                (fixed_ball(), MatrixD::IDENTITY),
                (ball(0.5), at(3.0, 0.0, 0.0)),
            ];
            // 軸から外れた向きの力は、範囲が0の軸が支える。
            let gravity = d(1.0, 2.0, 3.0) * (pull * G * direction.dot(d(1.0, 2.0, 3.0)).signum());
            let mut scene = Scene::new(bodies, vec![slide], single(gravity));
            scene.run(180);
            assert_near(
                scene.position(1),
                d(3.0, 0.0, 0.0) + direction * end,
                2.0 * gravity.size() * H * H,
            );
            assert_near(row(&scene.poses[1], 0), axis(0), 1e-2);
        }
    }
}

#[test]
fn 下限が上限より大きい軸は制限しない() {
    let free = Joint {
        constrain_position: [f(0.0, 1.0, 0.0), f(0.0, -1.0, 0.0)],
        ..joint(0, 1, Vector::default())
    };
    let bodies = vec![
        (fixed_ball(), MatrixD::IDENTITY),
        (ball(0.5), MatrixD::IDENTITY),
    ];
    let mut scene = Scene::new(bodies, vec![free], f(5.0, -G as f32, 5.0));
    scene.run(60);
    assert_near(scene.position(1), d(0.0, -G / 2.0, 0.0), G * H);
}

#[test]
fn つないだ剛体は離れずにぶら下がる() {
    let count = 10;
    let mut bodies = vec![(fixed_ball(), MatrixD::IDENTITY)];
    let mut joints = Vec::new();
    for index in 0..count {
        let link = RigidBody {
            position_damping: 0.5,
            rotation_damping: 0.5,
            ..body(
                RigidBodyShape::Capsule,
                f(0.1, 0.8, 0.0),
                RigidBodyType::PhysicsBone,
            )
        };
        let pose = turn(2, FRAC_PI_2) * at(index as f64 + 0.5, 0.0, 0.0);
        bodies.push((link, pose));
        joints.push(Joint {
            constrain_rotation: [f(-3.0, -1.5, -3.0), f(3.0, 1.5, 3.0)],
            ..joint(index, index + 1, f(index as f32, 0.0, 0.0))
        });
    }
    let gravity = 122.5;
    let mut scene = Scene::new(bodies, joints, f(0.0, -gravity as f32, 0.0));
    let ends = |pose: &MatrixD| [0.5, -0.5].map(|end| position(pose) + row(pose, 1) * end);
    for step in 0..900 {
        scene.advance(H);
        let mut previous = VectorD::default();
        for (index, pose) in scene.poses.iter().enumerate().skip(1) {
            let [top, bottom] = ends(pose);
            let gap = (top - previous).size();
            // 振れている間は、鎖の先が1回の計算で動く長さまで、つなぎ目が開くことを許す。鎖を真下に落としたときの
            // 速さから求める。
            let tolerance = if step < 600 {
                (2.0 * gravity * count as f64).sqrt() * H
            } else {
                gravity * H * H
            };
            assert!(gap <= tolerance, "{step}回 {index}番 {gap}");
            previous = bottom;
        }
    }
    let end = ends(&scene.poses[count])[1];
    assert_near(end, d(0.0, -(count as f64), 0.0), 0.5);
}

#[test]
fn ボーンに付いた剛体は動く剛体を押す() {
    let pusher = RigidBody {
        group_target: ALL,
        ..body(RigidBodyShape::Box, f(0.5, 0.5, 0.5), RigidBodyType::Bone)
    };
    let pushed = RigidBody {
        group_target: ALL,
        position_damping: 0.99,
        ..ball(0.5)
    };
    let bodies = vec![(pusher, at(0.0, 0.0, 0.0)), (pushed, at(0.0, 0.0, 1.5))];
    let mut scene = Scene::new(bodies, vec![], Vector::default());
    scene.run(10);
    assert_near(scene.position(1), d(0.0, 0.0, 1.5), 1e-9);
    // 1秒に2だけ進む。
    let speed = 2.0;
    for step in 1..=60 {
        scene.frames[0] = at(0.0, 0.0, speed * f64::from(step) * H);
        scene.advance(H);
        assert!(scene.position(1).z - scene.position(0).z >= 1.0 - G * H * H);
    }
    assert!(scene.position(1).z >= 3.0 - 1e-2);
}

#[test]
fn フレームを動かす剛体の結果だけを返す() {
    let falling = |target_frame| RigidBody {
        target_frame,
        ..ball(0.5)
    };
    let physics = Physics {
        world_gravity: -G as f32,
        rigid_bodies: vec![
            falling(None),
            falling(Some(3)),
            RigidBody {
                no_copy_to_bone: true,
                ..falling(Some(2))
            },
            RigidBody {
                body_type: RigidBodyType::Bone,
                ..falling(Some(1))
            },
            RigidBody {
                weight: 0.0,
                ..falling(Some(0))
            },
            RigidBody {
                body_type: RigidBodyType::PhysicsBone,
                ..falling(Some(4))
            },
        ],
        joints: vec![],
    };
    let frames = [MatrixD::IDENTITY; 5];
    let mut physics = ModelPhysics::new(&physics, &frames).unwrap();
    let numbers: Vec<_> = physics
        .calculate(&frames, &MatrixD::IDENTITY, H)
        .into_iter()
        .map(|(frame, _)| frame)
        .collect();
    assert_eq!(numbers, [3, 4]);
}

#[test]
fn 剛体がなければ何も返さない() {
    let physics = Physics {
        world_gravity: 0.0,
        rigid_bodies: vec![],
        joints: vec![joint(0, 1, Vector::default())],
    };
    // 剛体のないジョイントは、番号が正しくないので使わない。
    let physics = Physics {
        joints: physics
            .joints
            .into_iter()
            .map(|joint| Joint {
                rigid_body_a: None,
                rigid_body_b: None,
                ..joint
            })
            .collect(),
        ..physics
    };
    let mut physics = ModelPhysics::new(&physics, &[]).unwrap();
    assert_eq!(physics.calculate(&[], &MatrixD::IDENTITY, H), []);
}

#[test]
fn 番号のないジョイントと同じ剛体をつなぐジョイントは使わない() {
    let falling = || {
        vec![
            (fixed_ball(), MatrixD::IDENTITY),
            (ball(0.5), at(1.0, 0.0, 0.0)),
        ]
    };
    let gravity = f(0.0, -G as f32, 0.0);
    let ignored = vec![
        Joint {
            rigid_body_a: None,
            ..joint(0, 1, Vector::default())
        },
        Joint {
            rigid_body_b: None,
            ..joint(0, 1, Vector::default())
        },
        joint(1, 1, Vector::default()),
    ];
    let mut scene = Scene::new(falling(), ignored, gravity);
    scene.run(60);
    assert_near(scene.position(1), d(1.0, -G / 2.0, 0.0), G * H);
    let mut scene = Scene::new(falling(), vec![joint(0, 1, Vector::default())], gravity);
    scene.run(60);
    assert_near(scene.position(1), d(1.0, 0.0, 0.0), 2.0 * G * H * H);
}

#[test]
fn 剛体の位置と回転はフレームからのずれになる() {
    // フレームは(1, 2, 3)にあり、Z軸の周りに90度回っている。剛体は、フレームのX軸の方向に2離れている。
    let frame = turn(2, FRAC_PI_2) * at(1.0, 2.0, 3.0);
    let offset = RigidBody {
        target_frame: Some(0),
        position: f(2.0, 0.0, 0.0),
        rotation: f(0.3, -0.4, 0.5),
        position_damping: 0.8,
        ..ball(0.5)
    };
    let physics = Physics {
        world_gravity: 0.0,
        rigid_bodies: vec![fixed_ball(), offset],
        joints: vec![Joint {
            constrain_rotation: [f(0.0, 0.0, -3.0), f(0.0, 0.0, 3.0)],
            ..joint(0, 1, f(1.0, 0.0, 3.0))
        }],
    };
    let mut physics = ModelPhysics::new(&physics, &[frame]).unwrap();
    // 動かす力がなければ、フレームも動かない。
    let result = physics.calculate(&[frame], &MatrixD::IDENTITY, 0.5);
    for index in 0..4 {
        for column in 0..4 {
            let (actual, expected) = (result[0].1.m[index][column], frame.m[index][column]);
            assert!((actual - expected).abs() < 1e-6, "{result:?}");
        }
    }
    // 剛体は(1, 4, 3)にあり、(1, 0, 3)の周りを回る。横に引くと、X軸の正の向きに90度倒れて釣り合う。
    // フレームは、剛体から見た位置を保って、(3, 0, 3)に動く。
    physics.set_world_gravity(f(G as f32, 0.0, 0.0));
    let mut matrix = frame;
    for _ in 0..1200 {
        matrix = physics.calculate(&[frame], &MatrixD::IDENTITY, H)[0].1;
        let body = position(&matrix) + row(&matrix, 0) * 2.0 - d(1.0, 0.0, 3.0);
        assert!((body.size() - 4.0).abs() <= 4.0 * G * H * H, "{body:?}");
    }
    assert_near(position(&matrix), d(3.0, 0.0, 3.0), G * H * H);
    assert_near(row(&matrix, 0), axis(0), 1e-2);
    assert_near(row(&matrix, 1), axis(1), 1e-2);
}

#[test]
fn 時間を進めなければ動かない() {
    let mut scene = Scene::new(
        vec![(ball(0.5), at(1.0, 2.0, 3.0))],
        vec![],
        f(0.0, -G as f32, 0.0),
    );
    for time in [0.0, -1.0, f64::NAN, f64::NEG_INFINITY] {
        scene.advance(time);
        assert_near(scene.position(0), d(1.0, 2.0, 3.0), 1e-12);
    }
    scene.run(30);
    let before = scene.position(0);
    assert!(before.y < 1.0);
    scene.advance(0.0);
    assert_near(scene.position(0), before, 1e-12);
}

#[test]
fn 長い時間は60分の1秒ずつに分ける() {
    let scene = || {
        Scene::new(
            vec![
                (floor().0, floor().1),
                (
                    RigidBody {
                        group_target: ALL,
                        recoil: 0.7,
                        ..ball(0.5)
                    },
                    at(0.0, 1.5, 0.0),
                ),
            ],
            vec![],
            f(0.0, -G as f32, 0.0),
        )
    };
    let (mut split, mut whole) = (scene(), scene());
    split.run(60);
    whole.advance(1.0);
    assert_near(whole.position(1), split.position(1), 1e-9);
    // 丸めた時間を、余計に分けない。
    let mut rounded = scene();
    for _ in 0..60 {
        rounded.advance(0.0167);
    }
    let mut exact = scene();
    exact.run(60);
    assert_near(rounded.position(1), exact.position(1), 0.05);
    // 上限は1秒。
    assert_eq!(ModelPhysics::MAX_TIME, 1.0);
    for time in [1.5, 1e300, f64::INFINITY] {
        let mut long = scene();
        long.advance(time);
        assert_near(long.position(1), whole.position(1), 1e-9);
    }
}

#[test]
fn 分けた時間の間のボーンの動きは直線になる() {
    // 1秒の間に押す剛体が進むとき、間の位置でも押す。
    let scene = || {
        let pusher = RigidBody {
            group_target: ALL,
            ..body(RigidBodyShape::Box, f(0.5, 0.5, 0.5), RigidBodyType::Bone)
        };
        let pushed = RigidBody {
            group_target: ALL,
            position_damping: 0.99,
            ..ball(0.5)
        };
        let bodies = vec![(pusher, at(0.0, 0.0, 0.0)), (pushed, at(1.5, 0.0, 0.0))];
        Scene::new(bodies, vec![], Vector::default())
    };
    let (mut split, mut whole) = (scene(), scene());
    split.advance(0.0);
    whole.advance(0.0);
    for step in 1..=60 {
        split.frames[0] = at(3.0 * f64::from(step) * H, 0.0, 0.0);
        split.advance(H);
    }
    whole.frames[0] = at(3.0, 0.0, 0.0);
    whole.advance(1.0);
    assert!(whole.position(1).x >= 4.0 - 1e-2);
    assert_near(whole.position(1), split.position(1), 1e-6);
}

#[test]
fn 初期化すると次の計算で姿勢に合わせて止まる() {
    let mut scene = Scene::new(
        vec![(ball(0.5), at(0.0, 5.0, 0.0))],
        vec![],
        f(0.0, -G as f32, 0.0),
    );
    scene.run(60);
    assert!(scene.position(0).y < 1.0);
    scene.frames[0] = at(7.0, 5.0, 0.0);
    // 初期化しなければ、フレームの位置は関係ない。
    scene.advance(0.0);
    assert!(scene.position(0).x.abs() < 1e-9);
    scene.physics.reset_state();
    scene.advance(0.0);
    assert_near(scene.position(0), d(7.0, 5.0, 0.0), 1e-12);
    scene.advance(H);
    // 速度も残らない。1回の計算で、止まった状態から動く長さになる。
    assert_near(scene.position(0), d(7.0, 5.0, 0.0), G * H * H + 1e-9);
}

/// モデルを`model`で動かしたときの、1つの剛体の、`step_num`回の後のフレームの行列。
fn swing(model: &dyn Fn(u32) -> MatrixD, step_num: u32) -> MatrixD {
    let locals = [at(0.0, 1.0, 0.0), at(2.0, 1.0, 0.0)];
    let hanging = RigidBody {
        target_frame: Some(1),
        ..ball(0.5)
    };
    let holder = RigidBody {
        target_frame: Some(0),
        ..fixed_ball()
    };
    let physics = Physics {
        world_gravity: -G as f32,
        rigid_bodies: vec![holder, hanging],
        joints: vec![Joint {
            constrain_rotation: [f(0.0, 0.0, -3.0), f(0.0, 0.0, 3.0)],
            ..joint(0, 1, f(0.0, 1.0, 0.0))
        }],
    };
    let mut physics = ModelPhysics::new(&physics, &locals).unwrap();
    let mut result = MatrixD::IDENTITY;
    for step in 0..step_num {
        let model = model(step);
        let frames = locals.map(|local| local * model);
        result = physics.calculate(&frames, &model, H)[0].1;
    }
    result
}

#[test]
fn 大きさの違うモデルも同じように動く() {
    let expected = swing(&|_| MatrixD::IDENTITY, 50);
    assert!(position(&expected).y < 0.0);
    for scale in [0.05, 20.0] {
        let model = MatrixD::scaling(d(scale, scale, scale)) * at(3.0, 4.0, 5.0);
        let actual = swing(&|_| model, 50);
        let expected = expected * model;
        for index in 0..4 {
            assert_near(row(&actual, index), row(&expected, index), scale * 1e-6);
        }
        // 途中で大きさを変えても、モデルに対する位置と速さを保つ。
        let original = at(3.0, 4.0, 5.0);
        let actual = swing(&|step| if step < 20 { original } else { model }, 50);
        assert_near(position(&actual), position(&expected), scale * 1e-6);
    }
}

#[test]
fn 軸ごとの拡大はフレームの形に残る() {
    let model = MatrixD::scaling(d(1.0, 2.0, 4.0));
    let falling = RigidBody {
        target_frame: Some(0),
        ..ball(0.5)
    };
    let physics = Physics {
        world_gravity: -G as f32,
        rigid_bodies: vec![falling],
        joints: vec![],
    };
    let mut physics = ModelPhysics::new(&physics, &[MatrixD::IDENTITY]).unwrap();
    let matrix = physics.calculate(&[model], &model, 1.0)[0].1;
    for (index, size) in [(0, 1.0), (1, 2.0), (2, 4.0)] {
        assert_near(row(&matrix, index), axis(index) * size, 1e-9);
    }
    // 重力は、倍率の平均の2倍になる。
    assert_near(position(&matrix), d(0.0, -G, 0.0), 2.0 * G * H);
}

#[test]
fn 反転したモデルは反転した形のまま同じように動く() {
    let expected = swing(&|_| MatrixD::IDENTITY, 50);
    for scale in [d(-1.0, 1.0, 1.0), d(1.0, 1.0, -1.0), d(-3.0, 3.0, 3.0)] {
        // Y軸の周りに回しても、重力の向きは変わらない。
        let original = turn(1, 0.7) * at(1.0, 2.0, 3.0);
        let model = MatrixD::scaling(scale) * original;
        let actual = swing(&|_| model, 50);
        let expected = expected * model;
        for index in 0..4 {
            assert_near(row(&actual, index), row(&expected, index), 1e-6);
        }
        // 途中で反転しても、モデルに対する位置と速さを保つ。
        let actual = swing(&|step| if step < 20 { original } else { model }, 50);
        assert_near(position(&actual), position(&expected), 1e-6);
    }
}

#[test]
fn 反転や軸ごとの拡大をしても重力の向きは変わらない() {
    let falling = Physics {
        world_gravity: 0.0,
        rigid_bodies: vec![RigidBody {
            target_frame: Some(0),
            ..ball(0.5)
        }],
        joints: vec![],
    };
    let gravity = d(2.0, -3.0, 6.0);
    for (scale, keeps_size) in [
        (d(1.0, 1.0, -1.0), true),
        (d(-1.0, 1.0, 1.0), true),
        (d(-1.0, 2.0, 4.0), false),
        (d(1.0, 2.0, 4.0), false),
    ] {
        let model = MatrixD::scaling(scale) * turn(0, 0.8) * turn(1, 0.3) * at(1.0, 2.0, 3.0);
        let mut physics = ModelPhysics::new(&falling, &[MatrixD::IDENTITY]).unwrap();
        physics.set_world_gravity(single(gravity));
        let matrix = physics.calculate(&[model], &model, 1.0)[0].1;
        let moved = position(&matrix) - position(&model);
        let size = moved.dot(gravity) / gravity.square_size();
        assert_near(moved, gravity * size, 1e-6);
        if keeps_size {
            assert!((size - 0.5).abs() <= H, "{size}");
        } else {
            // 軸ごとの倍率の、最も小さい値と最も大きい値の間。
            assert!(size > 0.5 && size < 2.0, "{size}");
        }
    }
}

#[test]
fn 動いた後のモデルでは何にも付かない剛体はその場に残る() {
    let free = Physics {
        world_gravity: 0.0,
        rigid_bodies: vec![RigidBody {
            target_frame: Some(0),
            position: f(0.0, 0.5, 0.0),
            rotation: f(0.3, 0.2, 0.1),
            ..ball(0.5)
        }],
        joints: vec![],
    };
    let local = at(2.0, 1.0, 0.5);
    for scale in [
        d(1.0, 1.0, 1.0),
        d(3.0, 3.0, 3.0),
        d(1.0, 1.0, -1.0),
        d(-2.0, 2.0, 2.0),
        d(-0.5, -0.5, -0.5),
    ] {
        let mut physics = ModelPhysics::new(&free, &[local]).unwrap();
        let first = MatrixD::scaling(scale) * turn(0, 0.4) * at(100.0, 0.0, 7.0);
        let start = physics.calculate(&[local * first], &first, 0.0)[0].1;
        for step in 1..=20 {
            let time = f64::from(step) * H;
            let motion = turn(1, 3.0 * time) * turn(2, 2.0 * time) * at(5.0 * time, 0.0, time);
            let model = MatrixD::scaling(scale) * turn(0, 0.4) * motion * at(100.0, 0.0, 7.0);
            let actual = physics.calculate(&[local * model], &model, H)[0].1;
            for index in 0..4 {
                assert_near(row(&actual, index), row(&start, index), 1e-9);
            }
        }
    }
}

#[test]
fn 軸ごとに拡大したモデルでもつながった剛体は初めの形を保つ() {
    let count = 5;
    let locals: Vec<_> = (0..=count)
        .map(|index| turn(2, 0.4) * at(0.0, -f64::from(index), 0.3))
        .collect();
    let bodies = (0..=count).map(|index| RigidBody {
        target_frame: Some(index as usize),
        ..if index == 0 { fixed_ball() } else { ball(0.3) }
    });
    let joints = (0..count as usize).map(|index| Joint {
        rotation: f(0.2, 0.5, 0.3),
        ..joint(index, index + 1, f(0.1, -(index as f32) - 0.5, 0.2))
    });
    let physics = Physics {
        world_gravity: 0.0,
        rigid_bodies: bodies.collect(),
        joints: joints.collect(),
    };
    for scale in [d(1.0, 2.0, 4.0), d(-0.5, 1.0, 3.0)] {
        let model = MatrixD::scaling(scale) * turn(0, 0.8) * turn(1, 0.3) * at(1.0, 2.0, 3.0);
        let frames: Vec<_> = locals.iter().map(|&local| local * model).collect();
        let mut physics = ModelPhysics::new(&physics, &locals).unwrap();
        for _ in 0..60 {
            for (frame, matrix) in physics.calculate(&frames, &model, H) {
                for index in 0..4 {
                    assert_near(row(&matrix, index), row(&frames[frame], index), 1e-6);
                }
            }
        }
    }
}

#[test]
fn つぶれたモデルでは計算しない() {
    let physics = Physics {
        world_gravity: -G as f32,
        rigid_bodies: vec![RigidBody {
            target_frame: Some(0),
            ..ball(0.5)
        }],
        joints: vec![],
    };
    let mut physics = ModelPhysics::new(&physics, &[MatrixD::IDENTITY]).unwrap();
    let nan = MatrixD::scaling(d(f64::NAN, 1.0, 1.0));
    for model in [
        MatrixD::scaling(d(0.0, 0.0, 0.0)),
        MatrixD::scaling(d(1.0, 0.0, 1.0)),
        // 見えないほど小さいか、大きすぎる。
        MatrixD::scaling(d(1e-7, 1e-7, 1e-7)),
        MatrixD::scaling(d(1e7, 1e7, 1e7)),
        nan,
    ] {
        assert_eq!(physics.calculate(&[model], &model, H), []);
    }
    // 元の大きさに戻すと、フレームの姿勢から始める。
    let model = at(1.0, 2.0, 3.0);
    let matrix = physics.calculate(&[model], &model, H)[0].1;
    assert_near(position(&matrix), d(1.0, 2.0, 3.0), G * H * H);
}

#[test]
fn 剛体は2048個まで計算する() {
    let physics = |count| Physics {
        world_gravity: 0.0,
        rigid_bodies: vec![fixed_ball(); count],
        joints: vec![],
    };
    assert!(ModelPhysics::new(&physics(2048), &[]).is_ok());
    assert_eq!(
        ModelPhysics::new(&physics(2049), &[]).unwrap_err(),
        ModelError::TooLarge {
            reason: "物理演算の剛体の個数"
        }
    );
}

#[test]
fn ジョイントは8192個まで計算する() {
    let physics = |count| Physics {
        world_gravity: 0.0,
        rigid_bodies: vec![ball(0.5); 2],
        joints: vec![joint(0, 1, Vector::default()); count],
    };
    assert!(ModelPhysics::new(&physics(8192), &[]).is_ok());
    assert_eq!(
        ModelPhysics::new(&physics(8193), &[]).unwrap_err(),
        ModelError::TooLarge {
            reason: "物理演算のジョイントの個数"
        }
    );
}

#[test]
fn 極端な値でも有限の姿勢を返す() {
    let values = [
        0.0,
        -1.0,
        1e-30,
        1e30,
        f32::MAX,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ];
    for (number, &value) in values.iter().enumerate() {
        let other = values[(number + 3) % values.len()];
        for shape in [
            RigidBodyShape::Sphere,
            RigidBodyShape::Box,
            RigidBodyShape::Capsule,
        ] {
            for changed in 0..6 {
                let normal = RigidBody {
                    group_target: ALL,
                    recoil: 0.5,
                    friction: 0.5,
                    ..body(shape, f(0.5, 0.5, 0.5), RigidBodyType::Physics)
                };
                let vector = f(value, other, value);
                let odd = match changed {
                    0 => RigidBody {
                        size: vector,
                        ..normal.clone()
                    },
                    1 => RigidBody {
                        position: vector,
                        rotation: vector,
                        ..normal.clone()
                    },
                    2 => RigidBody {
                        weight: value,
                        ..normal.clone()
                    },
                    3 => RigidBody {
                        position_damping: value,
                        rotation_damping: other,
                        ..normal.clone()
                    },
                    4 => RigidBody {
                        recoil: value,
                        friction: other,
                        ..normal.clone()
                    },
                    _ => normal.clone(),
                };
                let odd_joint = Joint {
                    position: vector,
                    rotation: vector,
                    constrain_position: [vector, f(other, value, other)],
                    constrain_rotation: [f(other, value, other), vector],
                    spring_position: vector,
                    spring_rotation: vector,
                    ..joint(0, 2, Vector::default())
                };
                let bodies = vec![
                    (normal.clone(), MatrixD::IDENTITY),
                    (odd.clone(), at(0.1, 0.4, 0.0)),
                    (odd, at(0.1, 1.2, 0.0)),
                ];
                let joints = vec![odd_joint, joint(1, 2, Vector::default())];
                let joints = if changed == 5 { joints } else { vec![] };
                let mut scene = Scene::new(bodies, joints, f(0.0, -G as f32, value));
                for time in [H, 1.0, 1e-300, H] {
                    scene.advance(time);
                    let is_finite = scene.poses.iter().all(is_finite);
                    assert!(is_finite, "{value} {shape:?} {changed}");
                }
            }
        }
    }
}

#[test]
fn 重なって始まった剛体は飛び散らずに離れる() {
    let bodies = (0..6)
        .map(|index| {
            let overlapped = RigidBody {
                group_target: ALL,
                position_damping: 0.5,
                ..ball(0.5)
            };
            (overlapped, at(f64::from(index) * 0.1, 0.0, 0.0))
        })
        .collect();
    let mut scene = Scene::new(bodies, vec![], Vector::default());
    scene.run(300);
    let mut positions: Vec<_> = (0..6).map(|index| scene.position(index).x).collect();
    positions.sort_by(f64::total_cmp);
    for pair in positions.windows(2) {
        assert!(pair[1] - pair[0] >= 1.0 - 0.01, "{positions:?}");
    }
    // 重なりを戻すために加えた速さは残らない。
    let width = positions[5] - positions[0];
    assert!(width < 5.0 * 1.2, "{width}");
}

#[test]
fn 同じ入力からは同じ結果になる() {
    let run = || {
        let mut bodies = vec![floor()];
        for index in 0..8 {
            let falling = RigidBody {
                group_target: ALL,
                friction: 0.5,
                ..body(
                    RigidBodyShape::Box,
                    f(0.5, 0.5, 0.5),
                    RigidBodyType::Physics,
                )
            };
            let offset = f64::from(index) * 0.07;
            bodies.push((falling, at(offset, 0.6 + f64::from(index) * 1.1, offset)));
        }
        let mut scene = Scene::new(bodies, vec![], f(0.0, -G as f32, 0.0));
        scene.run(120);
        scene.poses
    };
    assert_eq!(run(), run());
}

#[test]
fn 積んだ箱はずれずに止まる() {
    let count = 5;
    let mut bodies = vec![floor()];
    for index in 0..count {
        let cube = RigidBody {
            group_target: ALL,
            friction: 1.0,
            // 止まっている剛体は、反発力があっても跳ねない。
            recoil: 1.0,
            ..body(
                RigidBodyShape::Box,
                f(0.5, 0.5, 0.5),
                RigidBodyType::Physics,
            )
        };
        // 互い違いに、少しずらして積む。
        let offset = if index % 2 == 0 { 0.05 } else { -0.05 };
        bodies.push((cube, at(offset, 0.5 + f64::from(index), -offset)));
    }
    let mut scene = Scene::new(bodies, vec![], f(0.0, -G as f32, 0.0));
    scene.run(120);
    let before = scene.poses.clone();
    scene.run(1200);
    for index in 1..=count as usize {
        assert_near(scene.position(index), position(&scene.frames[index]), 0.01);
        // 20秒待っても、1回の計算で重力で動く長さより動かない。
        assert_near(scene.position(index), position(&before[index]), G * H * H);
    }
}

#[test]
fn 止まった剛体は反発力があっても跳ねない() {
    let resting = |shape| RigidBody {
        group_target: ALL,
        recoil: 1.0,
        ..body(shape, f(0.5, 0.5, 0.5), RigidBodyType::Physics)
    };
    for shape in [RigidBodyShape::Sphere, RigidBodyShape::Box] {
        let bodies = vec![floor(), (resting(shape), at(0.0, 0.5, 0.0))];
        let mut scene = Scene::new(bodies, vec![], f(0.0, -G as f32, 0.0));
        for _ in 0..240 {
            let before = scene.position(1);
            scene.run(1);
            assert_near(scene.position(1), before, 1e-4);
        }
    }
}

#[test]
fn 滑り出す直前の斜面でも止まる() {
    // 2つの箱を積み、斜面の傾きをわずかに上回る摩擦で支える。
    let angle = 0.3_f64;
    let slope = turn(2, angle);
    let friction = (angle.tan() * 1.02) as f32;
    let (floor, _) = floor();
    let cube = |friction| RigidBody {
        friction,
        group_target: ALL,
        ..body(
            RigidBodyShape::Box,
            f(0.5, 0.25, 0.5),
            RigidBodyType::Physics,
        )
    };
    let bodies = vec![
        (floor, at(0.0, -1.0, 0.0) * slope),
        (cube(friction), at(0.0, 0.25, 0.0) * slope),
        (cube(1.0), at(0.0, 0.75, 0.0) * slope),
    ];
    let mut scene = Scene::new(bodies, vec![], f(0.0, -G as f32, 0.0));
    scene.run(300);
    for index in 1..3 {
        assert_near(
            scene.position(index),
            position(&scene.frames[index]),
            2.0 * G * H * H,
        );
    }
}

#[test]
fn 半周を超える範囲の中で止まる() {
    // 200度から220度まで。初めの角度の0度から遠い範囲へ動く。
    let [min, max] = [200.0_f32, 220.0].map(f32::to_radians);
    for index in [0, 2] {
        let limits = |value: f32| single(axis(index) * f64::from(value));
        let hinge = Joint {
            constrain_rotation: [limits(min), limits(max)],
            ..joint(0, 1, Vector::default())
        };
        let turned = RigidBody {
            rotation_damping: 0.9,
            ..ball(0.5)
        };
        let bodies = vec![
            (fixed_ball(), MatrixD::IDENTITY),
            (turned, MatrixD::IDENTITY),
        ];
        let mut scene = Scene::new(bodies, vec![hinge], Vector::default());
        scene.run(600);
        let axis = row(&scene.poses[1], (index + 1) % 3);
        let values = [axis.x, axis.y, axis.z];
        let angle = -(values[(index + 2) % 3].atan2(values[(index + 1) % 3]));
        let angle = angle.rem_euclid(TAU);
        assert!(
            angle > f64::from(min) - 1e-3 && angle < f64::from(max) + 1e-3,
            "軸{index} {angle}"
        );
        let before = scene.poses[1];
        scene.run(1);
        assert_near(row(&scene.poses[1], 0), row(&before, 0), 1e-3);
    }
}

#[test]
fn ほかの軸が傾いていても範囲の端で止まる() {
    let arm = 2.0;
    let (min, max) = (-0.7_f32, 0.4_f32);
    for tilt in [1.0_f32, -1.0, 1.3] {
        for pull in [1.0, -1.0] {
            let hinge = Joint {
                constrain_rotation: [f(min, tilt, 0.0), f(max, tilt, 0.0)],
                ..joint(0, 1, Vector::default())
            };
            let bodies = vec![
                (fixed_ball(), MatrixD::IDENTITY),
                (ball(0.1), at(0.0, arm, 0.0)),
            ];
            let gravity = f(0.0, 0.0, (pull * G) as f32);
            let mut scene = Scene::new(bodies, vec![hinge], gravity);
            scene.frames[0] = turn(1, tilt.into());
            // 2つ目の剛体は、自分のX軸の周りに、範囲のとおりに回る。
            let end = f64::from(if pull > 0.0 { -min } else { -max });
            let tolerance = 2.0 * G / arm * H * H;
            for step in 0..300 {
                scene.advance(H);
                let position = scene.position(1);
                let angle = position.z.atan2(position.y);
                assert!(
                    angle * pull <= end * pull + tolerance,
                    "{tilt} {step} {angle} {end}"
                );
                if step == 299 {
                    assert!((angle - end).abs() <= tolerance, "{tilt} {angle} {end}");
                }
            }
        }
    }
}

#[test]
fn 一周の範囲は制限にならない() {
    use std::f32::consts::PI;
    let hinge = Joint {
        constrain_rotation: [f(-PI, 0.0, 0.0), f(PI, 0.0, 0.0)],
        ..joint(0, 1, Vector::default())
    };
    let bodies = vec![
        (fixed_ball(), MatrixD::IDENTITY),
        (ball(0.5), MatrixD::IDENTITY),
    ];
    let mut scene = Scene::new(bodies, vec![hinge], Vector::default());
    for step in 0..180 {
        // 1秒に1回転する。
        scene.frames[0] = turn(0, TAU * f64::from(step) * H);
        scene.advance(H);
        assert_near(row(&scene.poses[1], 1), axis(1), 1e-6);
    }
}

#[test]
fn フレームのない剛体はモデルに付いて動く() {
    let pusher = RigidBody {
        group_target: ALL,
        ..body(RigidBodyShape::Box, f(0.5, 0.5, 0.5), RigidBodyType::Bone)
    };
    let pushed = RigidBody {
        group_target: ALL,
        target_frame: Some(0),
        position_damping: 0.99,
        ..ball(0.5)
    };
    let physics = Physics {
        world_gravity: 0.0,
        rigid_bodies: vec![pusher, pushed],
        joints: vec![],
    };
    let mut physics = ModelPhysics::new(&physics, &[at(1.5, 0.0, 0.0)]).unwrap();
    let mut x = 0.0;
    for step in 0..=60 {
        let model = at(3.0 * f64::from(step) * H, 0.0, 0.0);
        let results = physics.calculate(&[at(1.5, 0.0, 0.0) * model], &model, H);
        x = position(&results[0].1).x;
    }
    // 押す剛体の面は、3 + 0.5まで進む。
    assert!((x - 4.0).abs() < 3.0 * H, "{x}");
}

#[test]
fn 初期化した後は初めて計算するときと同じ結果になる() {
    let scene = || {
        let held = RigidBody {
            group_target: ALL,
            friction: 0.5,
            ..ball(0.5)
        };
        let spring = Joint {
            constrain_rotation: [f(-1.0, 0.0, -1.0), f(1.0, 0.0, 1.0)],
            spring_rotation: f(1e4, 0.0, 50.0),
            ..joint(1, 2, f(0.0, 3.0, 0.0))
        };
        let bodies = vec![
            floor(),
            (fixed_ball(), at(0.0, 3.0, 0.0)),
            (held, at(2.0, 1.5, 0.5)),
        ];
        Scene::new(bodies, vec![spring], f(3.0, -G as f32, 1.0))
    };
    let mut used = scene();
    used.run(100);
    used.physics.reset_state();
    let mut fresh = scene();
    for _ in 0..30 {
        used.run(1);
        fresh.run(1);
        assert_eq!(used.poses, fresh.poses);
    }
}

/// ほかの剛体と摩擦のある箱。
fn cube(size: Vector) -> RigidBody {
    RigidBody {
        group_target: ALL,
        friction: 1.0,
        ..body(RigidBodyShape::Box, size, RigidBodyType::Physics)
    }
}

#[test]
fn 傾けて落とした箱は低い姿勢に倒れる() {
    let tall = RigidBody {
        rotation_damping: 0.5,
        position_damping: 0.5,
        ..cube(f(0.2, 1.0, 0.6))
    };
    let bodies = vec![floor(), (tall, turn(2, 0.5) * at(0.0, 1.2, 0.0))];
    let mut scene = Scene::new(bodies, vec![], f(0.0, -G as f32, 0.0));
    scene.run(600);
    assert!((scene.position(1).y - 0.2).abs() <= G * H * H);
}

#[test]
fn 回るボーンの剛体は回った後の面で押す() {
    let plate = RigidBody {
        body_type: RigidBodyType::Bone,
        ..cube(f(2.0, 0.1, 2.0))
    };
    let pushed = RigidBody {
        group_target: ALL,
        position_damping: 0.99,
        ..ball(0.25)
    };
    let bodies = vec![(plate, MatrixD::IDENTITY), (pushed, at(1.5, 1.0, 0.0))];
    let mut scene = Scene::new(bodies, vec![], Vector::default());
    for step in 0..=60 {
        scene.frames[0] = turn(2, 0.6 * f64::from(step) * H);
        scene.advance(H);
    }
    // 回さなければ、板の面から0.65離れている。球は、面の上まで押し上げられる。
    let normal = row(&scene.poses[0], 1);
    let height = normal.dot(scene.position(1));
    assert!((height - 0.35).abs() <= 0.01, "{height}");
}

#[test]
fn 慣性モーメントは剛体の向きに付いて回る() {
    // Z軸の周りに90度回した箱を、ワールド座標のX軸の周りに揺らす。箱のY軸の慣性モーメントが効く。
    let size = f(0.3, 0.6, 1.1);
    let (omega, amplitude) = (TAU, 0.3);
    let stiffness = inertia(RigidBodyShape::Box, size)[1] * omega * omega;
    let turned = RigidBody {
        rotation: f(0.0, 0.0, FRAC_PI_2 as f32),
        ..body(RigidBodyShape::Box, size, RigidBodyType::Physics)
    };
    let spring = Joint {
        spring_rotation: f(stiffness as f32, 0.0, 0.0),
        constrain_rotation: [f(-1.0, -1.0, -1.0), f(1.0, 1.0, 1.0)],
        ..joint(0, 1, Vector::default())
    };
    let bodies = vec![
        (fixed_ball(), MatrixD::IDENTITY),
        (turned, MatrixD::IDENTITY),
    ];
    let mut scene = Scene::new(bodies, vec![spring], Vector::default());
    scene.frames[1] = turn(0, amplitude);
    for step in 1..=120 {
        scene.advance(H);
        let time = f64::from(step) * H;
        let axis = row(&scene.poses[1], 1);
        let difference = axis.z.atan2(axis.y) - amplitude * (omega * time).cos();
        assert!(difference.abs() <= vibration_tolerance(amplitude, omega, time));
    }
}

#[test]
fn 二つの軸で続けて回るボーンに付いて動く() {
    let bodies = vec![
        (fixed_ball(), MatrixD::IDENTITY),
        (ball(0.1), at(1.0, 0.0, 0.0)),
    ];
    let hinge = joint(0, 1, Vector::default());
    let mut scene = Scene::new(bodies, vec![hinge], Vector::default());
    for step in 0..=60 {
        let holder = turn(2, 1.5) * turn(0, 2.0 * f64::from(step) * H);
        scene.frames[0] = holder;
        scene.frames[1] = at(1.0, 0.0, 0.0) * holder;
        scene.advance(H);
        // 1回の計算の間の、円の弧と弦の差に、向きを変える力が遅れる分を加えた長さ。
        let tolerance = 4.0 * H * H;
        assert_near(scene.position(1), position(&scene.frames[1]), tolerance);
    }
}

#[test]
fn 固いばねは重さと釣り合う長さだけ伸びる() {
    for stiffness in [5e4_f64, 1e5, 1e6] {
        let stretch = 0.02;
        let value = stiffness as f32;
        let spring = Joint {
            spring_position: f(value, value, value),
            constrain_position: [f(-9.0, -9.0, -9.0), f(9.0, 9.0, 9.0)],
            ..joint(0, 1, Vector::default())
        };
        let hanging = RigidBody {
            position_damping: 0.5,
            ..ball(0.5)
        };
        let bodies = vec![
            (fixed_ball(), MatrixD::IDENTITY),
            (hanging, MatrixD::IDENTITY),
        ];
        let gravity = f(0.0, -(stiffness * stretch) as f32, 0.0);
        let mut scene = Scene::new(bodies, vec![spring], gravity);
        scene.run(1200);
        assert_near(scene.position(1), d(0.0, -stretch, 0.0), stretch * 0.005);
    }
}

#[test]
fn 二つの剛体の間の力は運動量と角運動量を変えない() {
    let spring = Joint {
        spring_position: f(30.0, 20.0, 10.0),
        constrain_position: [f(-9.0, -9.0, -9.0), f(9.0, 9.0, 9.0)],
        constrain_rotation: [f(1.0, 1.0, 1.0), f(-1.0, -1.0, -1.0)],
        ..joint(0, 1, f(1.0, 0.0, 0.0))
    };
    let heavy = RigidBody {
        weight: 2.0,
        ..ball(0.5)
    };
    let bodies = vec![(heavy, MatrixD::IDENTITY), (ball(0.5), at(2.0, 0.0, 0.0))];
    let mut scene = Scene::new(bodies, vec![spring], Vector::default());
    scene.frames[1] = at(2.5, 1.0, 0.0);
    scene.advance(0.0);
    let masses = [2.0, 1.0];
    let center = |scene: &Scene| (scene.position(0) * 2.0 + scene.position(1)) * (1.0 / 3.0);
    let start = center(&scene);
    let mut moved = 0.0_f64;
    for _ in 0..60 {
        let before = scene.poses.clone();
        scene.advance(H);
        assert_near(center(&scene), start, 1e-9);
        // Z軸の周りの角運動量。
        let mut momentum = 0.0;
        for (index, mass) in masses.into_iter().enumerate() {
            let [from, to] = [&before[index], &scene.poses[index]];
            let velocity = (position(to) - position(from)) * (1.0 / H);
            let middle = (position(to) + position(from)) * 0.5;
            let spin = row(from, 0).cross(row(to, 0)).z.asin() / H;
            momentum += middle.cross(velocity).z * mass + 0.4 * 0.25 * mass * spin;
            moved = moved.max(velocity.size());
        }
        // 力は2つの剛体の間だけに働くので、始めの0のまま変わらない。前後の姿勢の差から求める値の誤差は、
        // それぞれの剛体の角運動量に、1回に回る角度の2乗を掛けた程度。
        assert!(momentum.abs() <= 0.02, "{momentum}");
    }
    assert!(moved > 1.0);
}

#[test]
fn 移動の範囲の軸は1つ目の剛体に付く() {
    let slide = Joint {
        constrain_position: [f(-1.0, 0.0, 0.0), f(1.0, 0.0, 0.0)],
        constrain_rotation: [f(0.0, 0.0, -3.0), f(0.0, 0.0, 3.0)],
        ..joint(0, 1, Vector::default())
    };
    let bodies = vec![
        (fixed_ball(), MatrixD::IDENTITY),
        (ball(0.5), MatrixD::IDENTITY),
    ];
    let mut scene = Scene::new(bodies, vec![slide], f(1.0, 0.0, 0.0));
    // 2つ目の剛体が傾いていても、1つ目の剛体のX軸に沿って動く。
    scene.frames[1] = turn(2, 0.6);
    scene.run(60);
    assert_near(scene.position(1), d(0.5, 0.0, 0.0), H);
}

#[test]
fn 斜めに滑る剛体の摩擦は向きによらず同じ強さになる() {
    let (floor, floor_pose) = floor();
    let sliding = RigidBody {
        friction: 0.3,
        ..cube(f(0.5, 0.25, 0.5))
    };
    for (x, z) in [(4.0, 4.0), (4.0, -4.0), (32_f64.sqrt(), 0.0)] {
        let bodies = vec![
            (floor.clone(), floor_pose),
            (sliding.clone(), at(0.0, 0.25, 0.0)),
        ];
        let mut scene = Scene::new(bodies, vec![], single(d(x, -G, z)));
        scene.run(60);
        let expected = (32_f64.sqrt() - 0.3 * G) / 2.0;
        let direction = d(x, 0.0, z) * (1.0 / 32_f64.sqrt());
        assert_near(
            scene.position(1),
            d(0.0, 0.25, 0.0) + direction * expected,
            G * H,
        );
    }
}

#[test]
fn 摩擦の係数が1を超えれば急な斜面でも止まる() {
    // 斜面の傾きの正接は1.26。
    let slope = turn(2, 0.9);
    let (floor, floor_pose) = floor();
    let start = at(0.0, 0.1, 0.0) * slope;
    let steady = RigidBody {
        friction: 2.0,
        ..cube(f(0.5, 0.1, 0.5))
    };
    let bodies = vec![(floor, floor_pose * slope), (steady, start)];
    let mut scene = Scene::new(bodies, vec![], f(0.0, -G as f32, 0.0));
    scene.run(120);
    assert_near(scene.position(1), position(&start), 2.0 * G * H * H);
}

#[test]
fn 球は斜面を転がる() {
    // 動く剛体が、床より前でも後でも、同じように転がる。
    let angle = 0.3_f64;
    let slope = turn(2, angle);
    let (floor, floor_pose) = floor();
    let start = at(0.0, 0.5, 0.0) * slope;
    let rolling = RigidBody {
        group_target: ALL,
        friction: 1.0,
        ..ball(0.5)
    };
    for number in [0, 1] {
        let mut bodies = vec![(rolling.clone(), start)];
        bodies.insert(1 - number, (floor.clone(), floor_pose * slope));
        let mut scene = Scene::new(bodies, vec![], f(0.0, -G as f32, 0.0));
        scene.run(60);
        let moved = (scene.position(number) - position(&start)).size();
        // 滑らずに転がる球の加速度は、滑るときの7分の5。
        let expected = 5.0 / 7.0 * G * angle.sin() / 2.0;
        assert!((moved - expected).abs() <= G * H, "{number} {moved}");
    }
}

#[test]
fn 広い範囲の移動と回転も端で止まる() {
    let bodies = |x: f64| {
        let weight = RigidBody {
            position_damping: 0.5,
            rotation_damping: 0.5,
            ..ball(0.1)
        };
        vec![(fixed_ball(), MatrixD::IDENTITY), (weight, at(x, 0.0, 0.0))]
    };
    let slide = Joint {
        constrain_position: [f(0.0, -4.0, 0.0), f(0.0, 4.0, 0.0)],
        ..joint(0, 1, Vector::default())
    };
    let mut scene = Scene::new(bodies(0.0), vec![slide], f(0.0, -G as f32, 0.0));
    scene.run(300);
    assert_near(scene.position(1), d(0.0, -4.0, 0.0), 2.0 * G * H * H);

    let hinge = Joint {
        constrain_rotation: [f(0.0, 0.0, -2.0), f(0.0, 0.0, 2.0)],
        ..joint(0, 1, Vector::default())
    };
    for side in [1.0, -1.0] {
        let mut scene = Scene::new(bodies(1.0), vec![hinge.clone()], Vector::default());
        for _ in 0..300 {
            // 腕に垂直な向きに引き続ける。
            let VectorD { x, y, .. } = scene.position(1);
            let gravity = single(d(-y, x, 0.0) * (G * side));
            scene.physics.set_world_gravity(gravity);
            scene.advance(H);
        }
        let VectorD { x, y, .. } = scene.position(1);
        let angle = y.atan2(x) * side;
        assert!((angle - 2.0).abs() <= 2.0 * G * H * H, "{angle}");
    }
}

#[test]
fn 半回転に近い姿勢と回転した拡大を正しく分ける() {
    let mut cases = Vec::new();
    for index in 0..3 {
        for angle in [3.0, TAU / 2.0] {
            cases.push(turn((index + 1) % 3, 0.2) * turn(index, angle) * at(3.0, 4.0, 5.0));
        }
    }
    let stretch = MatrixD::scaling(d(1.0, 2.0, 4.0));
    cases.push(stretch * turn(2, 0.7) * turn(0, 0.4) * at(1.0, 2.0, 3.0));
    for frame in cases {
        let bodies = vec![(ball(0.5), MatrixD::IDENTITY)];
        let mut scene = Scene::new(bodies, vec![], Vector::default());
        scene.frames[0] = frame;
        scene.advance(H);
        for index in 0..4 {
            assert_near(row(&scene.poses[0], index), row(&frame, index), 1e-9);
        }
    }
}

#[test]
fn つぶれた後は速さも残らない() {
    let physics = Physics {
        world_gravity: -G as f32,
        rigid_bodies: vec![RigidBody {
            target_frame: Some(0),
            ..ball(0.5)
        }],
        joints: vec![],
    };
    let same = MatrixD::IDENTITY;
    let mut physics = ModelPhysics::new(&physics, &[same]).unwrap();
    physics.calculate(&[same], &same, 1.0);
    let flat = MatrixD::scaling(d(0.0, 0.0, 0.0));
    assert_eq!(physics.calculate(&[flat], &flat, H), []);
    let model = at(1.0, 2.0, 3.0);
    let matrix = physics.calculate(&[model], &model, H)[0].1;
    assert_near(position(&matrix), d(1.0, 2.0, 3.0), G * H * H);
}

/// 根から`link_num`個の剛体を、下へつないだ鎖。`tip`は先の剛体の質量。
fn chain(link_num: usize, limit: f32, tip: f32) -> (Vec<(RigidBody, MatrixD)>, Vec<Joint>) {
    let mut bodies = vec![(fixed_ball(), MatrixD::IDENTITY)];
    let mut joints = Vec::new();
    for index in 0..link_num {
        let link = RigidBody {
            weight: if index + 1 == link_num { tip } else { 1.0 },
            position_damping: 0.5,
            rotation_damping: 0.5,
            ..body(
                RigidBodyShape::Capsule,
                f(0.2, 0.5, 0.0),
                RigidBodyType::Physics,
            )
        };
        bodies.push((link, at(0.0, -(index as f64) - 0.5, 0.0)));
        joints.push(Joint {
            constrain_rotation: [f(-limit, -limit, -limit), f(limit, limit, limit)],
            ..joint(index, index + 1, f(0.0, -(index as f32), 0.0))
        });
    }
    (bodies, joints)
}

/// 既定の重力。
const STRONG: f64 = 122.5;

#[test]
fn 長い鎖や先の重い鎖は揺らしても元の姿勢に戻る() {
    for link_num in [3, 8, 15] {
        for limit in [0.0, 0.3] {
            for tip in [1.0, 10.0] {
                let (bodies, joints) = chain(link_num, limit, tip);
                let mut scene = Scene::new(bodies, joints, f(0.0, -STRONG as f32, 0.0));
                // 半秒の間、根を横に揺らしてから止める。
                for step in 0..=30 {
                    let x = 0.3 * (f64::from(step) / 30.0 * TAU).sin();
                    scene.frames[0] = at(x, 0.0, 0.0);
                    scene.advance(H);
                }
                scene.run(570);
                for index in 1..=link_num {
                    // 振り子の揺れは、減衰で、10秒の間に1000分の1になる。
                    let expected = position(&scene.frames[index]);
                    let tolerance = 0.3 * 0.001 * link_num as f64 + STRONG * H * H;
                    assert_near(scene.position(index), expected, tolerance);
                }
            }
        }
    }
}

/// 偏りのない、毎回同じ乱数。
struct Numbers(u64);

impl Numbers {
    fn next(&mut self, min: f64, max: f64) -> f64 {
        // xorshift64。
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        min + (max - min) * (self.0 % 10_000) as f64 / 10_000.0
    }

    fn vector(&mut self, min: f64, max: f64) -> VectorD {
        let [x, y, z] = [(); 3].map(|()| self.next(min, max));
        d(x, y, z)
    }

    fn choose<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.next(0.0, values.len() as f64) as usize]
    }
}

#[test]
fn 網の形につないだ剛体は揺らしても飛び散らない() {
    let mut numbers = Numbers(12345);
    for case in 0..30 {
        let [width, height] = [(); 2].map(|()| numbers.next(1.0, 5.0) as usize);
        let limit = numbers.choose(&[0.0, 0.1, 0.5, 4.0]);
        let slide = numbers.choose(&[0.0, 0.0, 0.05]);
        let stiffness = numbers.choose(&[0.0, 50.0, 5000.0]);
        let group_target = numbers.choose(&[0, ALL]);
        let mut bodies = vec![(fixed_ball(), MatrixD::IDENTITY)];
        let mut joints = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let shape = numbers.choose(&[
                    RigidBodyShape::Sphere,
                    RigidBodyShape::Box,
                    RigidBodyShape::Capsule,
                ]);
                let size = numbers.vector(0.05, 0.5);
                let part = RigidBody {
                    group_target,
                    weight: 10_f64.powf(numbers.next(-1.0, 1.0)) as f32,
                    position_damping: numbers.next(0.0, 0.9) as f32,
                    rotation_damping: numbers.next(0.0, 0.9) as f32,
                    ..body(shape, single(size), RigidBodyType::Physics)
                };
                let offset = numbers.vector(-0.2, 0.2);
                let place = d(x as f64, -(y as f64), 0.0) + offset;
                let index = bodies.len();
                bodies.push((part, MatrixD::translation(place)));
                // 上と、左の剛体につなぐ。
                let above = if y == 0 { 0 } else { index - width };
                let left = (x > 0).then_some(index - 1);
                for other in [Some(above), left].into_iter().flatten() {
                    let middle = (position(&bodies[other].1) + place) * 0.5;
                    joints.push(Joint {
                        constrain_position: [f(-slide, -slide, -slide), f(slide, slide, slide)],
                        constrain_rotation: [f(-limit, -limit, -limit), f(limit, limit, limit)],
                        spring_position: f(stiffness, stiffness, stiffness),
                        spring_rotation: f(stiffness, stiffness, stiffness),
                        ..joint(other, index, single(middle))
                    });
                }
            }
        }
        let count = bodies.len();
        let mut scene = Scene::new(bodies, joints, f(0.0, -STRONG as f32, 0.0));
        for step in 0..120 {
            let time = f64::from(step) * H;
            scene.frames[0] =
                turn(2, (3.0 * time).sin() * 0.5) * at(2.0 * (5.0 * time).sin(), 0.0, 0.0);
            scene.run(1);
            for index in 1..count {
                // すべてのつなぎ目をまっすぐに伸ばした長さに、つなぎ目が開く分の余裕を加えた長さ。
                let reach = (width + height) as f64 * 1.5 + 2.0;
                let distance = (scene.position(index) - scene.position(0)).size();
                assert!(
                    distance <= reach,
                    "{case} {step} {index} {distance} {reach}"
                );
            }
        }
    }
}

#[test]
fn 輪の形につないだ剛体はどのつなぎ目も離れない() {
    // 正三角形の頂点に置く。1つの頂点を止め、残りの2つを、止めた頂点と、互いにつないで、振り子のように揺らす。
    let height = 0.75_f64.sqrt();
    let points = [d(0.0, 0.0, 0.0), d(1.0, 0.0, 0.0), d(0.5, height, 0.0)];
    let bodies = points.map(|point| {
        let is_fixed = point == VectorD::default();
        let body = if is_fixed { fixed_ball() } else { ball(0.3) };
        (body, MatrixD::translation(point))
    });
    let free = [f(1.0, 1.0, 1.0), f(-1.0, -1.0, -1.0)];
    let links = [
        ([0, 1], points[0]),
        ([1, 2], points[2]),
        ([2, 0], points[0]),
    ];
    let joints = links.map(|([a, b], anchor)| Joint {
        constrain_rotation: free,
        ..joint(a, b, single(anchor))
    });
    let mut scene = Scene::new(bodies.into(), joints.into(), f(0.0, -G as f32, 0.0));
    let mut lowest = 0.0_f64;
    for _ in 0..300 {
        scene.advance(H);
        for ([a, b], anchor) in links {
            let anchor = |index: usize| {
                let pose = &scene.poses[index];
                (anchor - points[index]).transform(pose)
            };
            // 1回の計算の間に、重力の2倍までの力で動く長さ。
            assert_near(anchor(a), anchor(b), 2.0 * G * H * H);
        }
        lowest = lowest.min(scene.position(1).y);
    }
    assert!(lowest < -0.5, "{lowest}");
}

#[test]
fn 固いばねで網の形につないだ剛体は揺れが収まる() {
    let mut numbers = Numbers(1);
    for _ in 0..5 {
        let size = 4;
        let mut bodies = vec![(fixed_ball(), MatrixD::IDENTITY)];
        let mut joints = Vec::new();
        for y in 0..size {
            for x in 0..size {
                let part = RigidBody {
                    weight: numbers.choose(&[0.1, 1.0, 10.0]),
                    position_damping: 0.8,
                    rotation_damping: 0.8,
                    ..body(
                        RigidBodyShape::Box,
                        single(numbers.vector(0.05, 0.5)),
                        RigidBodyType::Physics,
                    )
                };
                let place = d(x as f64, -(y as f64), 0.0) + numbers.vector(-0.2, 0.2);
                let index = bodies.len();
                bodies.push((part, MatrixD::translation(place)));
                let above = if y == 0 { 0 } else { index - size };
                let left = (x > 0).then_some(index - 1);
                for other in [Some(above), left].into_iter().flatten() {
                    let middle = (position(&bodies[other].1) + place) * 0.5;
                    joints.push(Joint {
                        constrain_rotation: [f(-4.0, -4.0, -4.0), f(4.0, 4.0, 4.0)],
                        spring_rotation: f(5000.0, 5000.0, 5000.0),
                        ..joint(other, index, single(middle))
                    });
                }
            }
        }
        let mut scene = Scene::new(bodies, joints, f(0.0, -STRONG as f32, 0.0));
        scene.run(300);
        for _ in 0..10 {
            let before = scene.poses.clone();
            scene.run(1);
            for (index, before) in before.iter().enumerate() {
                // 止まっていれば、1回の計算で、重力で動く長さより動かない。
                let tolerance = STRONG * H * H;
                assert_near(scene.position(index), position(before), tolerance);
            }
        }
    }
}

/// 棒のように、1つの軸の周りの慣性がないか、とても小さい形。
#[test]
fn 太さのない剛体をつないだ鎖も離れない() {
    let shapes = [
        (RigidBodyShape::Capsule, f(0.0, 1.0, 0.0)),
        (RigidBodyShape::Capsule, f(1e-6, 1.0, 0.0)),
        (RigidBodyShape::Capsule, f(-1.0, 1.0, 0.0)),
        (RigidBodyShape::Box, f(0.5, 0.0, 0.0)),
        (RigidBodyShape::Box, f(0.0, 0.5, 0.0)),
        (RigidBodyShape::Box, f(0.0, 0.0, 0.5)),
        (RigidBodyShape::Box, f(0.0, 0.0, 0.0)),
        (RigidBodyShape::Sphere, f(0.0, 0.0, 0.0)),
    ];
    for (shape, size) in shapes {
        for range in [0.0_f32, 0.3, 0.5, 1.0] {
            let part = body(shape, size, RigidBodyType::Physics);
            let mut bodies = vec![(fixed_ball(), MatrixD::IDENTITY)];
            bodies.extend((1..4).map(|index| (part.clone(), at(0.0, -f64::from(index), 0.0))));
            let joints = (1..4)
                .map(|index| Joint {
                    constrain_rotation: [f(-range, -range, -range), f(range, range, range)],
                    ..joint(index - 1, index, f(0.0, 0.5 - index as f32, 0.0))
                })
                .collect();
            let mut scene = Scene::new(bodies, joints, f(0.0, -G as f32, 0.0));
            for step in 0..600_u32 {
                let phase = f64::from(step) * 0.05;
                scene.frames[0] =
                    turn(1, phase.cos()) * turn(2, phase.sin()) * at(phase.sin() * 3.0, 0.0, 0.0);
                scene.advance(H);
                for index in 1..4 {
                    let distance = (scene.position(index) - scene.position(0)).size();
                    // つなぎ目が開かなければ、根から剛体の中心までの長さは、初めの姿勢の長さを超えない。
                    // 根の速さ9で、1回の計算の間に動く長さだけ、開いてもよい。
                    assert!(
                        distance <= index as f64 + 9.0 * H,
                        "{shape:?} {size:?} {range} {step}回 {index} {distance}"
                    );
                }
            }
        }
    }
}

#[test]
fn 接触したまま初期化しても前の力を残さない() {
    let scene = || {
        let held = RigidBody {
            group_target: ALL,
            friction: 0.5,
            ..body(
                RigidBodyShape::Box,
                f(0.5, 0.5, 0.5),
                RigidBodyType::Physics,
            )
        };
        Scene::new(
            vec![floor(), (held, at(0.0, 0.5, 0.0))],
            vec![],
            f(3.0, -G as f32, 1.0),
        )
    };
    let mut used = scene();
    // 床に強く押し付ける。
    used.physics.set_world_gravity(f(300.0, -5000.0, 0.0));
    used.run(2);
    used.physics.set_world_gravity(f(3.0, -G as f32, 1.0));
    used.physics.reset_state();
    let mut fresh = scene();
    for _ in 0..30 {
        used.run(1);
        fresh.run(1);
        assert_eq!(used.poses, fresh.poses);
    }
}

#[test]
fn 減衰は0から1までに収める() {
    for (damping, limited) in [(-0.5_f32, 0.0_f32), (1.5, 1.0)] {
        let scene = |damping| {
            let part = RigidBody {
                position_damping: damping,
                rotation_damping: damping,
                ..ball(0.5)
            };
            let spring = Joint {
                constrain_position: [f(-9.0, -9.0, -9.0), f(9.0, 9.0, 9.0)],
                constrain_rotation: [f(-1.0, 0.0, 0.0), f(1.0, 0.0, 0.0)],
                spring_position: f(5.0, 0.0, 0.0),
                spring_rotation: f(1.0, 0.0, 0.0),
                ..joint(0, 1, Vector::default())
            };
            let bodies = vec![(fixed_ball(), MatrixD::IDENTITY), (part, MatrixD::IDENTITY)];
            let mut scene = Scene::new(bodies, vec![spring], f(0.0, -G as f32, 0.0));
            scene.frames[1] = turn(0, 0.5) * at(1.0, 0.0, 0.0);
            scene.run(30);
            scene.poses
        };
        assert_eq!(scene(damping), scene(limited));
    }
}

#[test]
fn ないフレームや剛体の番号はエラーになる() {
    let physics = |frame, pair: [Option<usize>; 2]| Physics {
        world_gravity: 0.0,
        rigid_bodies: vec![
            RigidBody {
                target_frame: frame,
                ..ball(0.5)
            };
            2
        ],
        joints: vec![Joint {
            rigid_body_a: pair[0],
            rigid_body_b: pair[1],
            ..joint(0, 1, Vector::default())
        }],
    };
    let frames = [MatrixD::IDENTITY; 3];
    let create = |frame, pair| ModelPhysics::new(&physics(frame, pair), &frames);
    for pair in [[Some(0), Some(1)], [None, Some(1)], [Some(1), None]] {
        assert!(create(Some(2), pair).is_ok());
        assert!(create(None, pair).is_ok());
    }
    let reason = |frame, pair| match create(frame, pair) {
        Err(ModelError::Corrupted { reason }) => reason,
        result => panic!("{result:?}"),
    };
    let pair = [Some(0), Some(1)];
    assert_eq!(reason(Some(3), pair), "剛体のフレームが不正です");
    for pair in [[Some(2), Some(1)], [Some(0), Some(2)], [None, Some(2)]] {
        assert_eq!(reason(Some(2), pair), "ジョイントの剛体が不正です");
    }
}
