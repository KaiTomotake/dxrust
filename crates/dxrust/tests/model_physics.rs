//! モデルの物理演算の関数の試験。
//!
//! 剛体の運動の計算と、読み込むときの計算の試験は、`dxrust-model`にある。ここでは、結果がフレームの行列と描画に
//! 反映されることと、VMDファイルの名前の指定を確かめる。期待値は、自由落下の式から決める。許容範囲は、
//! 時間の刻み`H`から決めた`重力 * 時間 * H`で、`dxrust-model`の試験と同じ。

#![cfg(windows)]

mod common;
#[path = "../../dxrust-model/tests/common/mmd.rs"]
mod mmd;

use common::{
    TempDir,
    graph::{Rgba, clear, screen},
    model::{anim_set, key_set, load, polygon},
    scene::{builder, set_ortho_camera, v},
};
use dxrust::{
    AnimTarget,
    ColorF,
    CoreError,
    Dx,
    Error,
    LoadModelOptions,
    MatrixD,
    Model,
    ModelError,
    ModelPart,
    PhysicsCalcPrecision,
    UsePhysicsMode,
    Vector,
    VectorD,
    geometry::Sphere,
};
use dxrust_model::{
    AnimKeys,
    Joint,
    Material,
    Physics,
    RigidBody,
    RigidBodyShape,
    RigidBodyType,
    SourceFrame,
    SourceModel,
};
use mmd::{NO_PARENT, Pmd, PmdBody, PmdBone, PmdEnd, Vmd, VmdBone};

const H: f64 = 1.0 / 60.0;
/// モデルに記録する重力の大きさ。
const GRAVITY: f64 = 12.0;
const BACK: Rgba = [90, 80, 70, 255];

/// 剛体の付くフレームの、初めの位置。
const START: VectorD = VectorD::new(3.0, 5.0, 40.0);
const FALLING: usize = 1;
const CHILD: usize = 2;

fn vector(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn frame(parent: Option<usize>, translate: Vector) -> SourceFrame {
    SourceFrame {
        name: "frame".to_owned(),
        parent,
        translate,
        ..Default::default()
    }
}

fn falling_body(target_frame: usize) -> RigidBody {
    RigidBody {
        name: "body".to_owned(),
        target_frame: Some(target_frame),
        group_index: 0,
        group_target: 0,
        shape: RigidBodyShape::Sphere,
        size: vector(0.5, 0.0, 0.0),
        position: Vector::default(),
        rotation: Vector::default(),
        weight: 1.0,
        position_damping: 0.0,
        rotation_damping: 0.0,
        recoil: 0.0,
        friction: 0.0,
        body_type: RigidBodyType::Physics,
        no_copy_to_bone: false,
    }
}

/// `FALLING`のフレームが、何にもつながれずに落ちるモデル。
fn source(has_physics: bool) -> SourceModel {
    let mesh = |x: f64| {
        let points = [(0.0, 0.0), (6.0, 0.0), (0.0, -4.0)];
        let mut mesh = polygon(0, &points.map(|(px, py)| v(x + px, py, 0.0)));
        mesh.back_culling = false;
        mesh
    };
    let mut falling = frame(Some(0), vector(3.0, 5.0, 0.0));
    falling.meshes = vec![mesh(0.0)];
    let mut child = frame(Some(FALLING), vector(0.0, 2.0, 0.0));
    child.meshes = vec![mesh(-8.0)];
    let translate = |x| vector(x, 5.0, 0.0);
    SourceModel {
        frames: vec![frame(None, vector(0.0, 0.0, 40.0)), falling, child],
        materials: vec![Material {
            diffuse: ColorF::new(1.0, 0.0, 0.0, 1.0),
            ..Default::default()
        }],
        anim_sets: vec![anim_set(
            "anim",
            2.0,
            vec![(
                FALLING,
                vec![key_set(
                    AnimTarget::Translate,
                    AnimKeys::Vector(vec![translate(3.0), translate(4.0), translate(9.0)]),
                )],
            )],
        )],
        physics: has_physics.then(|| Physics {
            world_gravity: -GRAVITY as f32,
            rigid_bodies: vec![falling_body(FALLING)],
            joints: Vec::new(),
        }),
        ..Default::default()
    }
}

fn init() -> (Dx, Model) {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let model = load(&dx, source(true));
    (dx, model)
}

fn position(dx: &Dx, model: &Model) -> VectorD {
    dx.model_frame_position(model, FALLING).unwrap()
}

#[track_caller]
fn assert_near(actual: VectorD, expected: VectorD, tolerance: f64) {
    let distance = (actual - expected).size();
    assert!(
        distance <= tolerance,
        "{actual:?}は{expected:?}から{distance}離れていて、{tolerance}を超えます"
    );
}

/// `seconds`秒で、`gravity`の向きに落ちた位置か。
#[track_caller]
fn assert_fallen(actual: VectorD, start: VectorD, gravity: VectorD, seconds: f64) {
    let expected = start + gravity * (seconds * seconds / 2.0);
    assert_near(actual, expected, gravity.size() * seconds * H + 1e-9);
}

const DOWN: VectorD = VectorD::new(0.0, -GRAVITY, 0.0);

#[test]
fn 時間を進めた結果がフレームに反映される() {
    let _lock = common::lock();
    let (dx, model) = init();
    assert_near(position(&dx, &model), START, 1e-6);
    dx.model_physics_calculation(&model, 500.0).unwrap();
    assert_fallen(position(&dx, &model), START, DOWN, 0.5);
    // 続きから進める。単位はミリ秒。
    for _ in 0..30 {
        dx.model_physics_calculation(&model, 1000.0 / 60.0).unwrap();
    }
    let fallen = position(&dx, &model);
    assert_fallen(fallen, START, DOWN, 1.0);
    // 子のフレームも動く。親と、親の座標への行列は変わらない。
    let child = dx.model_frame_position(&model, CHILD).unwrap();
    assert_near(child, fallen + v(0.0, 2.0, 0.0), 1e-6);
    let root = dx.model_frame_position(&model, 0).unwrap();
    assert_near(root, v(0.0, 0.0, 40.0), 1e-6);
    let local = dx.model_frame_local_matrix(&model, FALLING).unwrap();
    assert_near(local.translation_element(), v(3.0, 5.0, 0.0), 1e-6);
    // 0では進まない。
    dx.model_physics_calculation(&model, 0.0).unwrap();
    assert_near(position(&dx, &model), fallen, 1e-9);

    let other = dx.duplicate_model(&model).unwrap();
    assert_near(position(&dx, &other), START, 1e-6);
    dx.model_physics_calculation(&other, 500.0).unwrap();
    assert_fallen(position(&dx, &other), START, DOWN, 0.5);
    assert_near(position(&dx, &model), fallen, 1e-9);
    dx.end().unwrap();
}

#[test]
fn 正しくない時間では何も変わらない() {
    let _lock = common::lock();
    let (dx, model) = init();
    dx.model_physics_calculation(&model, 500.0).unwrap();
    let before = position(&dx, &model);
    for milliseconds in [-0.001, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let result = dx.model_physics_calculation(&model, milliseconds);
        assert!(
            matches!(
                result,
                Err(Error::Core(CoreError::InvalidArgument {
                    name: "milliseconds",
                    ..
                }))
            ),
            "{milliseconds} {result:?}"
        );
        assert_eq!(position(&dx, &model), before);
    }
    // 1秒より長い時間は、1秒とみなす。
    let long = dx.duplicate_model(&model).unwrap();
    dx.model_physics_calculation(&long, f32::MAX).unwrap();
    assert_fallen(position(&dx, &long), START, DOWN, 1.0);
    dx.end().unwrap();
}

#[test]
fn 重力を変える() {
    let _lock = common::lock();
    let (dx, model) = init();
    let gravity = v(4.0, 8.0, -1.0);
    let single = vector(4.0, 8.0, -1.0);
    dx.set_model_physics_world_gravity(&model, single).unwrap();
    for value in [f32::NAN, f32::INFINITY] {
        for bad in [
            vector(value, 0.0, 0.0),
            vector(0.0, value, 0.0),
            vector(0.0, 0.0, value),
        ] {
            let result = dx.set_model_physics_world_gravity(&model, bad);
            assert!(matches!(
                result,
                Err(Error::Core(CoreError::InvalidArgument {
                    name: "gravity",
                    ..
                }))
            ));
        }
    }
    dx.model_physics_calculation(&model, 1000.0).unwrap();
    assert_fallen(position(&dx, &model), START, gravity, 1.0);
    // 計算を始めた後でも変えられる。速度は残る。
    let start = position(&dx, &model);
    let zero = Vector::default();
    dx.set_model_physics_world_gravity(&model, zero).unwrap();
    dx.model_physics_calculation(&model, 1000.0).unwrap();
    let expected = start + gravity;
    assert_near(position(&dx, &model), expected, gravity.size() * 2.0 * H);
    // 複製したモデルには影響しない。
    let other = dx.duplicate_model(&model).unwrap();
    dx.model_physics_calculation(&other, 1000.0).unwrap();
    assert_fallen(position(&dx, &other), START, DOWN, 1.0);
    dx.end().unwrap();
}

/// 変えるものの名前、変える関数、変えた後の位置。
type Change<'a> = (&'static str, Box<dyn Fn() + 'a>, VectorD);

#[test]
fn 計算の後で動かすと次に計算するまで動かした姿勢になる() {
    let _lock = common::lock();
    let (dx, model) = init();
    let anim = dx.attach_model_anim(&model, 0, None, false).unwrap();
    let calculate = || {
        dx.model_physics_calculation(&model, 100.0).unwrap();
        position(&dx, &model)
    };
    let local = |x| MatrixD::translation(v(x, 5.0, 0.0));
    let mut seconds = 0.0;
    let mut changes: Vec<Change<'_>> = Vec::new();
    changes.push((
        "モデルの位置",
        Box::new(|| dx.set_model_position(&model, v(100.0, 0.0, 0.0)).unwrap()),
        START + v(100.0, 0.0, 0.0),
    ));
    changes.push((
        "アニメーション",
        Box::new(|| dx.set_model_attached_anim_time(&model, anim, 1.0).unwrap()),
        v(104.0, 5.0, 40.0),
    ));
    changes.push((
        "親の座標への行列",
        Box::new(|| {
            dx.set_model_frame_user_local_matrix(&model, FALLING, local(20.0))
                .unwrap();
        }),
        v(120.0, 5.0, 40.0),
    ));
    changes.push((
        "行列の取り消し",
        Box::new(|| {
            dx.reset_model_frame_user_local_matrix(&model, FALLING)
                .unwrap();
        }),
        v(104.0, 5.0, 40.0),
    ));
    changes.push((
        "親のフレーム",
        Box::new(|| {
            dx.set_model_frame_user_local_world_matrix(&model, 0, local(50.0))
                .unwrap();
        }),
        v(54.0, 10.0, 0.0),
    ));
    calculate();
    for (name, change, expected) in &changes {
        seconds += 0.1;
        // 剛体は、つながれていないので、どこへ動かしても落ち続ける。
        assert_fallen(position(&dx, &model), START, DOWN, seconds);
        change();
        let actual = position(&dx, &model);
        assert!((actual - *expected).size() < 1e-5, "{name} {actual:?}");
        let child = dx.model_frame_position(&model, CHILD).unwrap();
        assert_near(child, actual + v(0.0, 2.0, 0.0), 1e-5);
        assert_fallen(calculate(), START, DOWN, seconds + 0.1);
    }
    // 姿勢が変わらない設定では、結果を使い続ける。
    let before = position(&dx, &model);
    dx.set_model_position(&model, v(100.0, 0.0, 0.0)).unwrap();
    dx.set_model_attached_anim_time(&model, anim, 1.0).unwrap();
    dx.set_model_opacity_rate(&model, 0.5).unwrap();
    assert_eq!(position(&dx, &model), before);
    drop(changes);
    dx.end().unwrap();
}

#[test]
fn 物理演算を優先すると動かしても結果を保つ() {
    let _lock = common::lock();
    let (dx, model) = init();
    let prioritize = |flag| {
        dx.set_model_prioritize_physics_over_anim_flag(&model, flag)
            .unwrap()
    };
    prioritize(true);
    // 計算するまでは、結果がない。
    dx.set_model_position(&model, v(1.0, 0.0, 0.0)).unwrap();
    let start = START + v(1.0, 0.0, 0.0);
    assert_near(position(&dx, &model), start, 1e-6);
    dx.model_physics_calculation(&model, 500.0).unwrap();
    let fallen = position(&dx, &model);
    assert_fallen(fallen, start, DOWN, 0.5);
    dx.set_model_position(&model, v(100.0, 0.0, 0.0)).unwrap();
    assert_eq!(position(&dx, &model), fallen);
    // 剛体のないフレームは動く。
    let root = dx.model_frame_position(&model, 0).unwrap();
    assert_near(root, v(100.0, 0.0, 40.0), 1e-6);
    // 複製したモデルの設定は、既定値に戻る。
    let other = dx.duplicate_model(&model).unwrap();
    dx.model_physics_calculation(&other, 500.0).unwrap();
    dx.set_model_position(&other, v(7.0, 0.0, 0.0)).unwrap();
    assert_near(position(&dx, &other), START + v(7.0, 0.0, 0.0), 1e-6);

    prioritize(false);
    assert_near(position(&dx, &model), START + v(100.0, 0.0, 0.0), 1e-5);
    prioritize(true);
    assert_eq!(position(&dx, &model), fallen);
    dx.model_physics_reset_state(&model).unwrap();
    assert_near(position(&dx, &model), START + v(100.0, 0.0, 0.0), 1e-5);
    dx.end().unwrap();
}

#[test]
fn 初期化すると今の姿勢から計算し直す() {
    let _lock = common::lock();
    let (dx, model) = init();
    // 計算する前でも呼べる。
    dx.model_physics_reset_state(&model).unwrap();
    dx.model_physics_calculation(&model, 1000.0).unwrap();
    assert_fallen(position(&dx, &model), START, DOWN, 1.0);
    dx.model_physics_reset_state(&model).unwrap();
    assert_near(position(&dx, &model), START, 1e-6);
    // 初期化した後に動かした位置から始める。速度は残らない。
    dx.set_model_position(&model, v(50.0, 0.0, 0.0)).unwrap();
    dx.model_physics_calculation(&model, 500.0).unwrap();
    assert_fallen(position(&dx, &model), START + v(50.0, 0.0, 0.0), DOWN, 0.5);
    dx.end().unwrap();
}

#[test]
fn 動いた位置に描く() {
    let _lock = common::lock();
    let (dx, model) = init();
    let gravity = vector(8.0, -4.0, 0.0);
    dx.set_model_physics_world_gravity(&model, gravity).unwrap();
    let draw = |model: &Model| {
        clear(&dx, BACK);
        dx.draw_model(model).unwrap();
        screen(&dx)
    };
    // 剛体の付くフレームを、計算の結果と同じ行列で動かしたモデル。
    let expected = load(&dx, source(false));
    let before = draw(&model);
    assert_eq!(before, draw(&expected));
    dx.model_physics_calculation(&model, 1000.0).unwrap();
    let matrix = dx.model_frame_local_world_matrix(&model, FALLING).unwrap();
    dx.set_model_frame_user_local_world_matrix(&expected, FALLING, matrix)
        .unwrap();
    let after = draw(&model);
    assert_ne!(before, after);
    assert_eq!(after, draw(&expected));
    dx.end().unwrap();
}

#[test]
fn 当たり判定の情報を更新すると動いた位置で判定する() {
    let _lock = common::lock();
    let (dx, model) = init();
    let part = ModelPart::Frame(FALLING);
    // メッシュの最初の頂点は、フレームの位置にある。
    let hit_corner = |position: VectorD| {
        let center = common::model::f(position);
        let hits = dx
            .coll_check_model_sphere(&model, part, Sphere::new(center, 0.01))
            .unwrap();
        hits.first().map(|hit| hit.poly.positions[0])
    };
    let start = position(&dx, &model);
    assert_eq!(hit_corner(start), Some(common::model::f(start)));
    dx.model_physics_calculation(&model, 1000.0).unwrap();
    let moved = position(&dx, &model);
    assert_ne!(moved, start);
    assert!(hit_corner(start).is_some());
    dx.refresh_model_coll_info(&model, part).unwrap();
    assert_eq!(hit_corner(moved), Some(common::model::f(moved)));
    assert_eq!(hit_corner(start), None);
    dx.end().unwrap();
}

#[test]
fn 物理演算の情報がないモデルでは何もしない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let model = load(&dx, source(false));
    dx.set_model_physics_world_gravity(&model, vector(1.0, 2.0, 3.0))
        .unwrap();
    dx.set_model_prioritize_physics_over_anim_flag(&model, true)
        .unwrap();
    dx.model_physics_calculation(&model, 500.0).unwrap();
    dx.model_physics_reset_state(&model).unwrap();
    assert_near(position(&dx, &model), START, 1e-6);
    dx.set_model_position(&model, v(1.0, 0.0, 0.0)).unwrap();
    assert_near(position(&dx, &model), START + v(1.0, 0.0, 0.0), 1e-6);
    // 値の誤りは、情報がなくてもエラーにする。
    assert!(dx.model_physics_calculation(&model, -1.0).is_err());
    let nan = vector(f32::NAN, 0.0, 0.0);
    assert!(dx.set_model_physics_world_gravity(&model, nan).is_err());
    dx.end().unwrap();
}

#[test]
fn 剛体が多すぎるモデルはエラーになる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let mut source = source(true);
    let physics = source.physics.as_mut().unwrap();
    physics.rigid_bodies = vec![falling_body(FALLING); 2049];
    let model = load(&dx, source);
    let result = dx.model_physics_calculation(&model, 500.0);
    let expected = ModelError::TooLarge {
        reason: "物理演算の剛体の個数",
    };
    assert_eq!(result, Err(Error::Model(expected)));
    assert_near(position(&dx, &model), START, 1e-6);
    dx.end().unwrap();
}

#[test]
fn 別のライブラリのモデルはエラーになる() {
    let _lock = common::lock();
    let (dx, model) = init();
    dx.end().unwrap();
    let dx = builder().init().unwrap();
    let results = [
        dx.set_model_physics_world_gravity(&model, Vector::default()),
        dx.model_physics_calculation(&model, 1.0),
        dx.model_physics_reset_state(&model),
        dx.set_model_prioritize_physics_over_anim_flag(&model, true),
    ];
    for result in results {
        assert_eq!(result, Err(Error::HandleOwnerMismatch));
    }
    dx.end().unwrap();
}

#[test]
fn 一つのフレームに付く剛体のうち最後の結果を使う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    for order in [[0, 1], [1, 0]] {
        let mut source = source(true);
        let damped = |rate: usize| RigidBody {
            position_damping: rate as f32,
            ..falling_body(FALLING)
        };
        let physics = source.physics.as_mut().unwrap();
        physics.rigid_bodies = order.map(damped).to_vec();
        let model = load(&dx, source);
        dx.model_physics_calculation(&model, 1000.0).unwrap();
        // 減衰が1の剛体は動かない。
        let gravity = if order[1] == 0 {
            DOWN
        } else {
            v(0.0, 0.0, 0.0)
        };
        assert_fallen(position(&dx, &model), START, gravity, 1.0);
    }
    dx.end().unwrap();
}

#[test]
fn 剛体の並ぶ順によらず複数のフレームが動く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    // 子の剛体は動かない。どちらが先に並んでいても、親だけが落ちる。
    let bodies = [
        falling_body(FALLING),
        RigidBody {
            position_damping: 1.0,
            ..falling_body(CHILD)
        },
    ];
    for order in [[0, 1], [1, 0]] {
        let mut source = source(true);
        let physics = source.physics.as_mut().unwrap();
        physics.rigid_bodies = order.map(|index: usize| bodies[index].clone()).to_vec();
        let model = load(&dx, source);
        let child = dx.model_frame_position(&model, CHILD).unwrap();
        dx.model_physics_calculation(&model, 1000.0).unwrap();
        assert_fallen(position(&dx, &model), START, DOWN, 1.0);
        let moved = dx.model_frame_position(&model, CHILD).unwrap();
        assert!((moved - child).size() < 1e-3, "{moved:?}");
    }
    dx.end().unwrap();
}

#[test]
fn ジョイントは初期状態の姿勢でつなぐ() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let mut source = source(true);
    let physics = source.physics.as_mut().unwrap();
    physics.rigid_bodies.push(RigidBody {
        body_type: RigidBodyType::Bone,
        ..falling_body(0)
    });
    // どの向きにも動けないジョイント。
    physics.joints = vec![Joint {
        name: "joint".to_owned(),
        rigid_body_a: Some(1),
        rigid_body_b: Some(0),
        position: vector(3.0, 5.0, 40.0),
        rotation: Vector::default(),
        constrain_position: [Vector::default(); 2],
        constrain_rotation: [Vector::default(); 2],
        spring_position: Vector::default(),
        spring_rotation: Vector::default(),
    }];
    let model = load(&dx, source.clone());
    // 最初の計算の前に動かしても、初期状態のとおりにつながる。
    let offset = v(100.0, 20.0, 0.0);
    dx.set_model_position(&model, offset).unwrap();
    dx.model_physics_calculation(&model, 1000.0).unwrap();
    assert_near(position(&dx, &model), START + offset, GRAVITY * H * H);

    // 最初の計算の前に、つながれたフレームだけを動かしても、つなぐ位置は変わらない。
    let model = load(&dx, source);
    let shifted = MatrixD::translation(v(4.0, 5.0, 0.0));
    dx.set_model_frame_user_local_matrix(&model, FALLING, shifted)
        .unwrap();
    assert_near(position(&dx, &model), START + v(1.0, 0.0, 0.0), 1e-6);
    dx.model_physics_calculation(&model, 1000.0).unwrap();
    assert_near(position(&dx, &model), START, GRAVITY * H * H);
    dx.end().unwrap();
}

#[test]
fn 拡大や反転したモデルは元の形と同じ速さで落ちる() {
    let _lock = common::lock();
    let (dx, model) = init();
    for scale in [v(2.0, 2.0, 2.0), v(-1.0, 1.0, 1.0)] {
        dx.set_model_scale(&model, scale.to_f32()).unwrap();
        dx.model_physics_reset_state(&model).unwrap();
        dx.model_physics_calculation(&model, 1000.0).unwrap();
        let start = v(START.x * scale.x, START.y * scale.y, START.z * scale.z);
        let actual = position(&dx, &model);
        assert_fallen(actual, start, DOWN * scale.y, 1.0);
        // すべてのフレームの行列を使う描画の結果と、1つのフレームの行列は、同じ姿勢を表す。
        let child = dx.model_frame_position(&model, CHILD).unwrap();
        assert_near(child, actual + v(0.0, 2.0 * scale.y, 0.0), 1e-5);
    }
    dx.end().unwrap();
}

/// 「髪」のボーンが落ちるPMD。
fn pmd() -> Vec<u8> {
    Pmd {
        bones: vec![PmdBone {
            name: "髪",
            parent: NO_PARENT,
            position: vector(3.0, 5.0, 40.0),
        }],
        end: PmdEnd::Physics,
        bodies: vec![PmdBody {
            name: "髪の束",
            ..Default::default()
        }],
        ..Default::default()
    }
    .bytes()
}

fn vmd() -> Vec<u8> {
    let key = |frame| VmdBone {
        name: "髪",
        frame,
        ..Default::default()
    };
    Vmd {
        bones: vec![key(0), key(30)],
        ..Default::default()
    }
    .bytes()
}

/// アニメーションの30コマ目での位置。
fn animated_position(dx: &Dx, model: &Model) -> VectorD {
    let anim = dx.attach_model_anim(model, 0, None, false).unwrap();
    dx.set_model_attached_anim_time(model, anim, 30.0).unwrap();
    position(dx, model)
}

#[test]
fn vmdファイルの名前の指定を物理演算に使う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let options = LoadModelOptions {
        physics_world_gravity: -2.0,
        load_calc_physics_world_gravity: vec![
            Vector::default(),
            vector(1.0, 0.0, 0.0),
            vector(0.0, 0.0, 3.0),
        ],
        ..Default::default()
    };
    for (flags, gravity) in [
        ("", v(0.0, -2.0, 0.0)),
        ("NP", v(0.0, 0.0, 0.0)),
        ("G1", v(1.0, 0.0, 0.0)),
        ("G2", v(0.0, 0.0, 3.0)),
        ("G", v(0.0, 0.0, 0.0)),
        ("GXPYM", v(2.0, -2.0, 0.0)),
        ("GZM", v(0.0, 0.0, -2.0)),
        // 256番からは、指定がないのと同じ。
        ("G256", v(0.0, -2.0, 0.0)),
    ] {
        let dir = TempDir::new();
        let path = dir.write("a.pmd", pmd());
        dir.write(&format!("a000{flags}.vmd"), vmd());
        let model = dx.load_model_with_options(&path, &options).unwrap();
        // 3秒待ってから始まる、1秒の動き。
        assert_fallen(animated_position(&dx, &model), START, gravity, 4.0);

        // 別に指定したファイルの名前でも使う。
        let other = TempDir::new();
        let path = other.write("b.pmd", pmd());
        let options = LoadModelOptions {
            anim_file_path: Some(dir.0.join("a.vmd")),
            ..options.clone()
        };
        let model = dx.load_model_with_options(&path, &options).unwrap();
        assert_fallen(animated_position(&dx, &model), START, gravity, 4.0);
    }
    // 番号のないファイルの名前は、指定とみなさない。
    let dir = TempDir::new();
    let path = dir.write("a.pmd", pmd());
    let options = LoadModelOptions {
        anim_file_path: Some(dir.write("dNP.vmd", vmd())),
        physics_calc_precision: PhysicsCalcPrecision::Fps120,
        ..options
    };
    let model = dx.load_model_with_options(&path, &options).unwrap();
    assert_fallen(
        animated_position(&dx, &model),
        START,
        v(0.0, -2.0, 0.0),
        4.0,
    );
    dx.end().unwrap();
}

#[test]
fn 読み込みの設定で実行中に計算するかを選ぶ() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let mv1 = {
        let model = source(true).build(&LoadModelOptions::default()).unwrap();
        dxrust_model::save_mv1(&model, None, &Default::default()).unwrap()
    };
    for (use_physics_mode, pmd_falls, mv1_falls) in [
        (UsePhysicsMode::RealTime, true, true),
        // MV1には、読み込むときの計算がない。
        (UsePhysicsMode::LoadCalc, false, true),
        (UsePhysicsMode::Disable, false, false),
    ] {
        let options = LoadModelOptions {
            use_physics_mode,
            physics_world_gravity: -GRAVITY as f32,
            ..Default::default()
        };
        for (file_image, falls) in [(&pmd(), pmd_falls), (&mv1, mv1_falls)] {
            let model = dx
                .load_model_from_mem(file_image, |_| None, &options)
                .unwrap();
            dx.model_physics_calculation(&model, 500.0).unwrap();
            let gravity = if falls { DOWN } else { v(0.0, 0.0, 0.0) };
            assert_fallen(position(&dx, &model), START, gravity, 0.5);
        }
    }
    dx.end().unwrap();
}
