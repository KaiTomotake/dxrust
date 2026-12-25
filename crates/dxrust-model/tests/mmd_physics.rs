//! PMDとPMXの剛体とジョイントの読み込みと、VMDの動きに物理演算の結果を加える処理の試験です。
//!
//! 入力は、仕様から`common`の道具で組み立てます。物理演算の期待値は、自由落下と、釣り合いの位置から決めます。
//! 自由落下の位置の許容範囲は、`tests/physics.rs`と同じ`重力 * 時間 * 時間の刻み`です。

#[path = "common/mmd.rs"]
mod mmd;
#[path = "common/pmx.rs"]
mod pmx;

use dxrust_core::math::{MatrixD, Vector, VectorD};
use dxrust_model::*;
use mmd::{NO_PARENT, Pmd, PmdBody, PmdBone, PmdEnd, PmdIk, PmdJoint, Vmd, VmdBone};
use pmx::{Pmx, PmxAppend, PmxBody, PmxBone, PmxDisplay, PmxJoint, Sizes};

const TRUNCATED: ModelError = ModelError::Corrupted {
    reason: "データの途中で終わっています",
};
/// 既定の重力の大きさ。
const GRAVITY: f64 = 122.5;
/// 動きの始めの姿勢で、剛体が落ち着くまで待つ時間。
const SETTLING: f64 = 3.0;

/// エラーの理由と、エラーになるように変える関数。
type Case<T> = (&'static str, &'static dyn Fn(&mut T));

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn d(x: f64, y: f64, z: f64) -> VectorD {
    VectorD::new(x, y, z)
}

fn corrupted(reason: &'static str) -> ModelError {
    ModelError::Corrupted { reason }
}

fn real_time() -> LoadModelOptions {
    LoadModelOptions {
        use_physics_mode: UsePhysicsMode::RealTime,
        ..Default::default()
    }
}

fn pmd_bone(name: &'static str, parent: u16, position: Vector) -> PmdBone {
    PmdBone {
        name,
        parent,
        position,
    }
}

fn load_physics(pmd: &Pmd) -> Physics {
    let model = load_pmd(&pmd.bytes(), "", &[], &real_time()).unwrap();
    model.physics().cloned().unwrap()
}

/// 剛体とジョイントのあるPMD。値は、どれも違うものにする。
fn full_pmd() -> Pmd {
    Pmd {
        bones: vec![
            pmd_bone("頭", NO_PARENT, f(1.0, 2.0, 3.0)),
            pmd_bone("センター", NO_PARENT, f(0.5, 0.25, 0.125)),
        ],
        end: PmdEnd::Physics,
        bodies: vec![
            PmdBody {
                name: "髪",
                bone: 0,
                group_index: 3,
                group_target: 0xfff7,
                shape: 2,
                size: f(0.1, 0.2, 0.3),
                position: f(4.0, 5.0, 6.0),
                rotation: f(0.7, 0.8, 0.9),
                weight: 1.5,
                rates: [0.11, 0.12, 0.13, 0.14],
                body_type: 2,
            },
            PmdBody {
                name: "箱",
                bone: NO_PARENT,
                shape: 1,
                body_type: 0,
                ..Default::default()
            },
            PmdBody {
                name: "中心",
                bone: 1,
                ..Default::default()
            },
        ],
        joints: vec![PmdJoint {
            name: "つなぎ",
            bodies: [2, 0],
            position: f(1.0, 2.0, 3.0),
            rotation: f(0.1, 0.2, 0.3),
            limits: [
                f(-1.0, -2.0, -3.0),
                f(4.0, 5.0, 6.0),
                f(-0.1, -0.2, -0.3),
                f(0.4, 0.5, 0.6),
            ],
            springs: [f(7.0, 8.0, 9.0), f(180.0, 360.0, 90.0)],
        }],
        ..Default::default()
    }
}

#[track_caller]
fn assert_near(actual: VectorD, expected: VectorD, tolerance: f64) {
    let difference = (actual - expected).size();
    assert!(
        difference <= tolerance,
        "{actual:?}は{expected:?}から{difference}離れていて、{tolerance}を超えます"
    );
}

#[test]
fn pmdの剛体とジョイントを読む() {
    let physics = load_physics(&full_pmd());
    assert_eq!(physics.world_gravity, -122.5);
    // フレームは、「Mesh」の後にボーンの順に並ぶ。
    let [hair, cube, center] = &physics.rigid_bodies[..] else {
        panic!("{physics:?}");
    };
    assert_eq!(
        *hair,
        RigidBody {
            name: "髪".into(),
            target_frame: Some(1),
            group_index: 3,
            group_target: 0xfff7,
            shape: RigidBodyShape::Capsule,
            size: f(0.1, 0.2, 0.3),
            // PMDの位置は、ボーンからのもの。
            position: f(4.0, 5.0, 6.0),
            rotation: f(0.7, 0.8, 0.9),
            weight: 1.5,
            position_damping: 0.11,
            rotation_damping: 0.12,
            recoil: 0.13,
            friction: 0.14,
            body_type: RigidBodyType::PhysicsBone,
            no_copy_to_bone: false,
        }
    );
    // 番号のない剛体は、センターに付く。センターは、剛体で動かさない。
    assert_eq!(cube.target_frame, Some(2));
    assert_eq!(cube.shape, RigidBodyShape::Box);
    assert_eq!(cube.body_type, RigidBodyType::Bone);
    assert!(cube.no_copy_to_bone);
    assert_eq!(center.target_frame, Some(2));
    assert_eq!(center.shape, RigidBodyShape::Sphere);
    assert_eq!(center.body_type, RigidBodyType::Physics);
    assert!(center.no_copy_to_bone);

    let [joint] = &physics.joints[..] else {
        panic!("{physics:?}");
    };
    let spring = joint.spring_rotation;
    let expected = Joint {
        name: "つなぎ".into(),
        rigid_body_a: Some(2),
        rigid_body_b: Some(0),
        position: f(1.0, 2.0, 3.0),
        rotation: f(0.1, 0.2, 0.3),
        constrain_position: [f(-1.0, -2.0, -3.0), f(4.0, 5.0, 6.0)],
        constrain_rotation: [f(-0.1, -0.2, -0.3), f(0.4, 0.5, 0.6)],
        spring_position: f(7.0, 8.0, 9.0),
        spring_rotation: spring,
    };
    assert_eq!(*joint, expected);
    // 回転のばねの値は、度をラジアンに変えるときと同じ倍率を掛ける。
    use std::f64::consts::PI;
    assert_near(spring.into(), d(PI, 2.0 * PI, PI / 2.0), 1e-5);
}

#[test]
fn センターのないpmdでは番号のない剛体はフレームに付かない() {
    let mut pmd = full_pmd();
    pmd.bones[1].name = "腰";
    let physics = load_physics(&pmd);
    assert_eq!(physics.rigid_bodies[1].target_frame, None);
    assert!(!physics.rigid_bodies[1].no_copy_to_bone);
    assert!(!physics.rigid_bodies[2].no_copy_to_bone);
}

#[test]
fn 表せない角度は0とみなす() {
    let mut pmd = full_pmd();
    pmd.bodies[0].rotation = f(f32::NAN, 0.5, f32::INFINITY);
    let physics = load_physics(&pmd);
    assert_eq!(physics.rigid_bodies[0].rotation, f(0.0, 0.5, 0.0));
}

#[test]
fn 物理演算の設定で情報を残すかが決まる() {
    let bytes = full_pmd().bytes();
    let pmx = full_pmx(Sizes::all(1)).bytes();
    for (use_physics_mode, remains) in [
        (UsePhysicsMode::RealTime, true),
        (UsePhysicsMode::LoadCalc, false),
        (UsePhysicsMode::Disable, false),
    ] {
        let options = LoadModelOptions {
            use_physics_mode,
            physics_world_gravity: -5.0,
            ..Default::default()
        };
        for model in [
            load_pmd(&bytes, "", &[], &options).unwrap(),
            load_pmx(&pmx, "", &[], &options).unwrap(),
        ] {
            assert_eq!(model.physics().is_some(), remains);
            if let Some(physics) = model.physics() {
                assert_eq!(physics.world_gravity, -5.0);
            }
        }
    }
    assert_eq!(
        LoadModelOptions::default().use_physics_mode,
        UsePhysicsMode::LoadCalc
    );
}

#[test]
fn 剛体のないモデルには物理演算の情報がない() {
    let pmd = Pmd {
        bodies: Vec::new(),
        joints: Vec::new(),
        ..full_pmd()
    };
    let model = load_pmd(&pmd.bytes(), "", &[], &real_time()).unwrap();
    assert_eq!(model.physics(), None);
    let model = load_pmx(&Pmx::default().bytes(), "", &[], &real_time()).unwrap();
    assert_eq!(model.physics(), None);
}

/// ジョイントの個数の位置。
fn joint_count_offset(bytes: &[u8]) -> usize {
    bytes.len() - 124 - 4
}

#[test]
fn 物理演算の情報が途中までのpmdを読む() {
    let bytes = full_pmd().bytes();
    let joints = joint_count_offset(&bytes);
    let bodies = joints - 83 * 3 - 4;
    let load = |bytes: &[u8]| load_pmd(bytes, "", &[], &real_time());
    for length in bodies..bytes.len() {
        let result = load(&bytes[..length]);
        if length == bodies {
            assert_eq!(result.unwrap().physics(), None);
        } else if length == joints {
            let model = result.unwrap();
            let physics = model.physics().unwrap();
            assert_eq!((physics.rigid_bodies.len(), physics.joints.len()), (3, 0));
        } else {
            assert_eq!(result, Err(TRUNCATED), "{length}");
        }
    }
    // MMDが、使わない部分を埋める値。個数とみなさない。
    let mut filled = bytes[..bodies].to_vec();
    filled.extend([0xfd; 4]);
    assert_eq!(load(&filled).unwrap().physics(), None);
    let mut filled = bytes[..joints].to_vec();
    filled.extend([0xfd; 4]);
    let model = load(&filled).unwrap();
    assert_eq!(model.physics().unwrap().joints, []);
}

#[test]
fn 物理演算を使わなければ正しくない情報があっても読める() {
    let mut pmd = full_pmd();
    pmd.bodies[0].shape = 3;
    let mut pmx = full_pmx(Sizes::all(1));
    pmx.bodies[0].shape = 3;
    for (use_physics_mode, is_ok) in [
        (UsePhysicsMode::LoadCalc, false),
        (UsePhysicsMode::RealTime, false),
        (UsePhysicsMode::Disable, true),
    ] {
        let options = LoadModelOptions {
            use_physics_mode,
            ..Default::default()
        };
        let results = [
            load_pmd(&pmd.bytes(), "", &[], &options),
            load_pmx(&pmx.bytes(), "", &[], &options),
        ];
        for result in results {
            assert_eq!(result.is_ok(), is_ok);
        }
    }
}

#[test]
fn pmdの正しくない番号をエラーにする() {
    let cases: [Case<Pmd>; 5] = [
        ("剛体のボーンがありません", &|pmd| {
            pmd.bodies[0].bone = 2
        }),
        ("剛体の形の番号が不正です", &|pmd| {
            pmd.bodies[0].shape = 3
        }),
        ("剛体の動かし方の番号が不正です", &|pmd| {
            pmd.bodies[0].body_type = 3;
        }),
        ("ジョイントの剛体がありません", &|pmd| {
            pmd.joints[0].bodies[0] = 3;
        }),
        ("ジョイントの剛体がありません", &|pmd| {
            pmd.joints[0].bodies[1] = 3;
        }),
    ];
    for (reason, change) in cases {
        let mut pmd = full_pmd();
        change(&mut pmd);
        let result = load_pmd(&pmd.bytes(), "", &[], &real_time());
        assert_eq!(result, Err(corrupted(reason)));
    }
}

fn pmx_bone(name: &'static str, parent: i32, position: Vector) -> PmxBone {
    PmxBone {
        names: [name, ""],
        parent,
        position,
        ..Default::default()
    }
}

fn full_pmx(sizes: Sizes) -> Pmx {
    Pmx {
        sizes,
        bones: vec![
            pmx_bone("頭", -1, f(1.0, 2.0, 3.0)),
            pmx_bone("センター", -1, f(0.5, 0.25, 0.125)),
        ],
        displays: vec![
            PmxDisplay::Bone(1),
            PmxDisplay::Morph(0),
            PmxDisplay::Bone(0),
        ],
        bodies: vec![
            PmxBody {
                names: ["髪", "hair"],
                bone: 0,
                group_index: 3,
                group_target: 0xfff7,
                shape: 2,
                size: f(0.1, 0.2, 0.3),
                position: f(5.0, 7.0, 9.0),
                rotation: f(0.7, 0.8, 0.9),
                weight: 1.5,
                rates: [0.11, 0.12, 0.13, 0.14],
                body_type: 2,
            },
            PmxBody {
                names: ["", "box"],
                bone: -1,
                shape: 1,
                position: f(1.0, 1.0, 1.0),
                body_type: 0,
                ..Default::default()
            },
        ],
        joints: vec![PmxJoint {
            names: ["つなぎ", "joint"],
            joint_type: 0,
            bodies: [1, 0],
            position: f(1.0, 2.0, 3.0),
            rotation: f(0.1, 0.2, 0.3),
            limits: [
                f(-1.0, -2.0, -3.0),
                f(4.0, 5.0, 6.0),
                f(-0.1, -0.2, -0.3),
                f(0.4, 0.5, 0.6),
            ],
            springs: [f(7.0, 8.0, 9.0), f(180.0, 360.0, 90.0)],
        }],
        ..Default::default()
    }
}

#[test]
fn pmxの剛体とジョイントを読む() {
    // 番号の大きさは、種類ごとに違ってもよい。
    let mixed = Sizes {
        bone: 2,
        morph: 4,
        rigid_body: 1,
        ..Sizes::all(1)
    };
    for sizes in [Sizes::all(1), Sizes::all(2), Sizes::all(4), mixed] {
        for is_utf8 in [false, true] {
            let pmx = Pmx {
                is_utf8,
                ..full_pmx(sizes)
            };
            let model = load_pmx(&pmx.bytes(), "", &[], &real_time()).unwrap();
            let physics = model.physics().unwrap();
            let pmd = load_physics(&full_pmd());
            assert_eq!(physics.world_gravity, -122.5);
            assert_eq!(physics.rigid_bodies.len(), 2);
            // PMXの位置は、モデルの原点からのもの。ボーンからの位置に直すと、PMDと同じになる。
            assert_eq!(physics.rigid_bodies[0], pmd.rigid_bodies[0]);
            // 番号のない剛体は、センターに付く。日本語の名前が空なら、英語の名前を使う。
            assert_eq!(physics.rigid_bodies[1].name, "box");
            assert_eq!(physics.rigid_bodies[1].target_frame, Some(2));
            assert_eq!(physics.rigid_bodies[1].position, f(0.5, 0.75, 0.875));
            let expected = Joint {
                rigid_body_a: Some(1),
                rigid_body_b: Some(0),
                ..pmd.joints[0].clone()
            };
            assert_eq!(physics.joints, [expected]);
        }
    }
}

#[test]
fn 番号が256以上の剛体とボーンを読む() {
    let bones = 300;
    let pmx = Pmx {
        sizes: Sizes::all(2),
        bones: (0..bones)
            .map(|index| pmx_bone("ボーン", -1, f(index as f32, 0.0, 0.0)))
            .collect(),
        bodies: (0..bones)
            .map(|index| PmxBody {
                bone: bones - 1 - index,
                ..Default::default()
            })
            .collect(),
        joints: vec![PmxJoint {
            bodies: [299, 258],
            ..Default::default()
        }],
        ..Default::default()
    };
    let model = load_pmx(&pmx.bytes(), "", &[], &real_time()).unwrap();
    let physics = model.physics().unwrap();
    assert_eq!(physics.rigid_bodies[0].target_frame, Some(300));
    assert_eq!(physics.rigid_bodies[0].position, f(-299.0, 0.0, 0.0));
    assert_eq!(physics.rigid_bodies[299].target_frame, Some(1));
    let joint = &physics.joints[0];
    assert_eq!(
        (joint.rigid_body_a, joint.rigid_body_b),
        (Some(299), Some(258))
    );
}

#[test]
fn 番号のないジョイントを読む() {
    let mut pmx = full_pmx(Sizes::all(1));
    pmx.joints[0].bodies = [-1, 0];
    let model = load_pmx(&pmx.bytes(), "", &[], &real_time()).unwrap();
    let joint = &model.physics().unwrap().joints[0];
    assert_eq!((joint.rigid_body_a, joint.rigid_body_b), (None, Some(0)));
}

#[test]
fn pmxの正しくない番号をエラーにする() {
    let cases: [Case<Pmx>; 7] = [
        ("剛体のボーンがありません", &|pmx| {
            pmx.bodies[0].bone = 2
        }),
        ("剛体の形の番号が不正です", &|pmx| {
            pmx.bodies[0].shape = 3
        }),
        ("剛体の動かし方の番号が不正です", &|pmx| {
            pmx.bodies[0].body_type = 3;
        }),
        ("ジョイントの剛体がありません", &|pmx| {
            pmx.joints[0].bodies[0] = 2;
        }),
        ("ジョイントの剛体がありません", &|pmx| {
            pmx.joints[0].bodies[1] = 2;
        }),
        (
            "ジョイントの種類が正しくありません",
            &|pmx| {
                pmx.joints[0].joint_type = 1;
            },
        ),
        (
            "表示枠の要素の種類が正しくありません",
            &|pmx| {
                pmx.displays[1] = PmxDisplay::Other(2);
            },
        ),
    ];
    for (reason, change) in cases {
        let mut pmx = full_pmx(Sizes::all(1));
        change(&mut pmx);
        let result = load_pmx(&pmx.bytes(), "", &[], &real_time());
        assert_eq!(result, Err(corrupted(reason)));
    }
}

#[test]
fn モーフより後が途中で終わるpmxをエラーにする() {
    let pmx = full_pmx(Sizes::all(1));
    let bytes = pmx.bytes();
    let start = pmx.bytes_without_tail().len();
    for length in start..bytes.len() {
        let result = load_pmx(&bytes[..length], "", &[], &real_time());
        if length == start {
            assert_eq!(result.unwrap().physics(), None);
        } else {
            assert_eq!(result, Err(TRUNCATED), "{length}");
        }
    }
    // 大きすぎる個数でも、メモリを確保せずにエラーにする。
    let mut frames = pmx.bytes_without_tail();
    frames.extend(u32::MAX.to_le_bytes());
    let mut bodies = pmx.bytes_without_tail();
    bodies.extend([0; 4]);
    bodies.extend(u32::MAX.to_le_bytes());
    for bytes in [frames, bodies] {
        let result = load_pmx(&bytes, "", &[], &real_time());
        assert_eq!(result, Err(TRUNCATED));
    }
}

/// 「揺れ」が何にもつながれずに落ちるモデル。「支え」は、VMDで動く。
fn falling() -> Pmd {
    Pmd {
        bones: vec![
            pmd_bone("支え", NO_PARENT, f(1.0, 2.0, 3.0)),
            pmd_bone("揺れ", 0, f(1.0, 7.0, 3.0)),
            pmd_bone("先", 1, f(2.0, 7.0, 3.0)),
        ],
        end: PmdEnd::Physics,
        bodies: vec![PmdBody {
            name: "髪の束",
            bone: 1,
            position: f(0.5, 0.0, 0.0),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn vmd_key(name: &'static str, frame: u32, position: Vector) -> VmdBone {
    VmdBone {
        name,
        frame,
        position,
        ..Default::default()
    }
}

/// 「支え」を動かさない、`end`コマまでの動き。
fn still(end: u32) -> VmdMotion {
    motion(vec![
        vmd_key("支え", 0, Vector::default()),
        vmd_key("支え", end, Vector::default()),
    ])
}

fn motion(bones: Vec<VmdBone>) -> VmdMotion {
    let vmd = Vmd {
        bones,
        ..Default::default()
    };
    VmdMotion {
        file_image: vmd.bytes(),
        ..Default::default()
    }
}

fn bake(pmd: &Pmd, motion: VmdMotion, options: &LoadModelOptions) -> ModelData {
    load_pmd(&pmd.bytes(), "", &[motion], options).unwrap()
}

fn frame(model: &ModelData, name: &str) -> usize {
    (model.frames().iter())
        .position(|frame| frame.name == name)
        .unwrap()
}

/// `time`コマ目での、フレームの行列。
fn matrix(model: &ModelData, name: &str, time: f32) -> MatrixD {
    let mut playback = AnimPlayback::new(model, model, 0, false);
    playback.set_time(time);
    let locals = model.anim_local_matrices(&[(&playback, model)]);
    let matrices = model.frame_matrices(
        |frame| FrameMatrix::Local(locals[frame]),
        &MatrixD::IDENTITY,
    );
    matrices[frame(model, name)]
}

fn position(model: &ModelData, name: &str, time: f32) -> VectorD {
    matrix(model, name, time).translation_element()
}

/// `time`コマ目に、「揺れ」が初めの位置から動いた分。
fn fall(model: &ModelData, time: f32) -> VectorD {
    position(model, "揺れ", time) - d(1.0, 7.0, 3.0)
}

/// 等加速度で落ちる長さと、許容範囲。
fn fallen(gravity: VectorD, seconds: f64, division: f64) -> (VectorD, f64) {
    (
        gravity * (seconds * seconds / 2.0),
        gravity.size() * seconds / 60.0 / division,
    )
}

#[test]
fn 読み込むときの物理演算の結果がアニメーションになる() {
    let model = bake(&falling(), still(30), &LoadModelOptions::default());
    for frame in [0.0_f32, 1.0, 15.0, 30.0] {
        // 始めの姿勢で、3秒待ってから動き始める。
        let seconds = SETTLING + f64::from(frame) / 30.0;
        let (expected, tolerance) = fallen(d(0.0, -GRAVITY, 0.0), seconds, 1.0);
        assert_near(fall(&model, frame), expected, tolerance);
        // 子のボーンは、付いて動く。
        let child = position(&model, "先", frame) - position(&model, "揺れ", frame);
        assert_near(child, d(1.0, 0.0, 0.0), 1e-3);
        assert_near(position(&model, "支え", frame), d(1.0, 2.0, 3.0), 1e-6);
    }
    assert_eq!(model.physics(), None);
    assert_eq!(model.anim_sets()[0].max_time, 30.0);
}

#[test]
fn 物理演算を読み込むときに使わなければ動きは変わらない() {
    for use_physics_mode in [UsePhysicsMode::RealTime, UsePhysicsMode::Disable] {
        let options = LoadModelOptions {
            use_physics_mode,
            ..Default::default()
        };
        let model = bake(&falling(), still(30), &options);
        assert_near(fall(&model, 30.0), VectorD::default(), 1e-6);
    }
    // IKを省く設定は、物理演算に影響しない。
    let options = LoadModelOptions {
        ignore_ik: true,
        ..Default::default()
    };
    let model = bake(&falling(), still(30), &options);
    assert!(fall(&model, 0.0).y < -500.0);
}

#[test]
fn 細かさの設定でコマごとの計算の回数が変わる() {
    let mut previous = f64::INFINITY;
    for (index, physics_calc_precision) in [
        PhysicsCalcPrecision::Fps60,
        PhysicsCalcPrecision::Fps120,
        PhysicsCalcPrecision::Fps240,
        PhysicsCalcPrecision::Fps480,
        PhysicsCalcPrecision::Fps960,
        PhysicsCalcPrecision::Fps1920,
    ]
    .into_iter()
    .enumerate()
    {
        let options = LoadModelOptions {
            physics_calc_precision,
            ..Default::default()
        };
        let model = bake(&falling(), still(3), &options);
        let division = f64::from(1_u32 << index);
        let (expected, tolerance) = fallen(d(0.0, -GRAVITY, 0.0), SETTLING + 0.1, division);
        let actual = fall(&model, 3.0);
        assert_near(actual, expected, tolerance);
        // 自由落下のずれは、時間の刻みに比例する。
        let error = (actual - expected).size();
        assert!(
            (error / previous - 0.5).abs() < 0.1 || index == 0,
            "{index} {error}"
        );
        previous = error;
    }
}

#[test]
fn 一秒六十コマの設定でも同じ動きになる() {
    let options = LoadModelOptions {
        pmd_pmx_animation_fps_mode: PmdPmxAnimationFpsMode::Fps60,
        ..Default::default()
    };
    let model = bake(&falling(), still(10), &options);
    for half_frame in 0..=20_u8 {
        let frame = f32::from(half_frame) / 2.0;
        let seconds = SETTLING + f64::from(frame) / 30.0;
        let (expected, tolerance) = fallen(d(0.0, -GRAVITY, 0.0), seconds, 1.0);
        assert_near(fall(&model, frame), expected, tolerance);
    }
}

#[test]
fn 重力を設定とファイルの指定で選ぶ() {
    let options = LoadModelOptions {
        physics_world_gravity: -20.0,
        load_calc_physics_world_gravity: vec![f(1.0, 2.0, 3.0), f(-30.0, 0.0, 40.0)],
        ..Default::default()
    };
    let upward = LoadModelOptions {
        physics_world_gravity: 20.0,
        ..options.clone()
    };
    let cases = [
        (&options, None, d(0.0, -20.0, 0.0)),
        (&upward, None, d(0.0, 20.0, 0.0)),
        (&options, Some(VmdGravity::Number(0)), d(1.0, 2.0, 3.0)),
        (&options, Some(VmdGravity::Number(1)), d(-30.0, 0.0, 40.0)),
        // 設定していない番号では、重力がなくなる。
        (&options, Some(VmdGravity::Number(2)), d(0.0, 0.0, 0.0)),
        (
            &options,
            Some(VmdGravity::Direction(f(1.0, 0.0, -2.0))),
            d(20.0, 0.0, -40.0),
        ),
        // 向きを指定したときは、設定の符号を使わない。
        (
            &upward,
            Some(VmdGravity::Direction(f(0.0, -1.0, 0.0))),
            d(0.0, -20.0, 0.0),
        ),
    ];
    for (options, gravity, expected) in cases {
        let motion = VmdMotion {
            gravity,
            ..still(3)
        };
        let model = bake(&falling(), motion, options);
        let (expected, tolerance) = fallen(expected, SETTLING + 0.1, 1.0);
        assert_near(fall(&model, 3.0), expected, tolerance + 1e-6);
    }
}

#[test]
fn 名前の言葉とファイルの指定で計算する剛体を選ぶ() {
    let mut pmd = falling();
    pmd.bones.push(pmd_bone("裾", 0, f(1.0, 7.0, 3.0)));
    pmd.bodies.push(PmdBody {
        name: "スカート",
        bone: 3,
        ..Default::default()
    });
    use DisablePhysicsNameWordMode::{Always, DisablePhysicsFileOnly};
    // モード、使わない指定、言葉、髪が動くか、スカートが動くか。
    let cases: [(_, _, &[&str], _, _); 10] = [
        (Always, false, &[], true, true),
        (Always, false, &["髪"], false, true),
        (Always, false, &["ない", "カー"], true, false),
        (Always, false, &["髪", "スカート"], false, false),
        (Always, false, &[""], false, false),
        (Always, true, &["髪"], false, false),
        (DisablePhysicsFileOnly, false, &["髪"], true, true),
        (DisablePhysicsFileOnly, true, &["髪"], false, true),
        (DisablePhysicsFileOnly, true, &[], true, true),
        (Always, true, &[], false, false),
    ];
    assert_eq!(
        LoadModelOptions::default().disable_physics_name_word_mode,
        Always
    );
    for (mode, disable_physics, words, hair, skirt) in cases {
        let options = LoadModelOptions {
            disable_physics_name_words: words.iter().map(|&word| word.into()).collect(),
            disable_physics_name_word_mode: mode,
            ..Default::default()
        };
        let motion = VmdMotion {
            disable_physics,
            ..still(3)
        };
        let model = bake(&pmd, motion, &options);
        for (name, moves) in [("揺れ", hair), ("裾", skirt)] {
            let fall = position(&model, name, 3.0).y - 7.0;
            if moves {
                assert!(fall < -500.0, "{mode:?} {disable_physics} {words:?} {name}");
            } else {
                assert!(
                    fall.abs() < 1e-6,
                    "{mode:?} {disable_physics} {words:?} {name}"
                );
            }
        }
    }
}

/// 「支え」に、範囲のない関節で「揺れ」を固定したモデル。
fn fixed() -> Pmd {
    let mut pmd = falling();
    pmd.bodies = vec![
        PmdBody {
            name: "支え",
            bone: 0,
            body_type: 0,
            ..Default::default()
        },
        PmdBody {
            bone: 1,
            ..pmd.bodies[0].clone()
        },
    ];
    pmd.joints = vec![PmdJoint {
        bodies: [0, 1],
        position: f(1.0, 2.0, 3.0),
        ..Default::default()
    }];
    pmd
}

#[test]
fn 親のボーンの動きに付いて動く() {
    // 1秒で、10動きながら、Z軸の周りに90度回る。
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let keys = vec![
        vmd_key("支え", 0, Vector::default()),
        VmdBone {
            rotation: [0.0, 0.0, half, half],
            ..vmd_key("支え", 30, f(10.0, 0.0, 0.0))
        },
        VmdBone {
            rotation: [0.0, 0.0, half, half],
            ..vmd_key("支え", 60, f(10.0, 0.0, 0.0))
        },
    ];
    let model = bake(&fixed(), motion(keys), &LoadModelOptions::default());
    // 1回の計算の間に、重力と遠心力で動く長さ。
    let speed = std::f64::consts::FRAC_PI_2;
    let tolerance = (GRAVITY + 5.0 * speed * speed) / 3600.0;
    assert_near(fall(&model, 0.0), VectorD::default(), tolerance);
    for (time, angle) in [(15.0_f32, 45.0_f64), (30.0, 90.0), (60.0, 90.0)] {
        let (sin, cos) = angle.to_radians().sin_cos();
        let expected = position(&model, "支え", time) + d(-5.0 * sin, 5.0 * cos, 0.0);
        assert_near(position(&model, "揺れ", time), expected, tolerance * 2.0);
    }
    assert_near(position(&model, "支え", 30.0), d(11.0, 2.0, 3.0), 1e-5);
}

#[test]
fn 物理演算を使わない印のキーでは元の動きに戻る() {
    let moved = f(0.0, 0.0, 4.0);
    let keys = vec![
        vmd_key("揺れ", 0, moved),
        VmdBone {
            disables_physics: true,
            ..vmd_key("揺れ", 10, moved)
        },
        vmd_key("揺れ", 20, moved),
    ];
    let options = LoadModelOptions {
        physics_world_gravity: -1.0,
        ..Default::default()
    };
    let model = bake(&falling(), motion(keys), &options);
    let animated = d(0.0, 0.0, 4.0);
    assert_near(fall(&model, 10.0), animated, 1e-5);
    // 印のあるキーに近付くほど、元の動きに近い。剛体は落ち続けている。
    for (time, rate) in [
        (0.0_f32, 1.0),
        (5.0, 0.5),
        (8.0, 0.2),
        (15.0, 0.5),
        (20.0, 1.0),
    ] {
        let seconds = SETTLING + f64::from(time) / 30.0;
        let (fallen, tolerance) = fallen(d(0.0, -1.0, 0.0), seconds, 1.0);
        assert_near(
            fall(&model, time),
            animated + fallen * rate,
            tolerance + 1e-5,
        );
    }
}

#[test]
fn 繰り返す動きは3回目の結果を使って始めの姿勢で終わる() {
    let motion = VmdMotion {
        is_loop: true,
        ..still(10)
    };
    let model = bake(&falling(), motion, &LoadModelOptions::default());
    // 1回は、1秒60コマで21コマになる。
    let seconds = |time: f64| SETTLING + (2.0 * 21.0) / 60.0 + time / 30.0;
    for time in [0.0_f32, 3.0, 7.0] {
        let (expected, tolerance) = fallen(d(0.0, -GRAVITY, 0.0), seconds(time.into()), 1.0);
        assert_near(fall(&model, time), expected, tolerance);
    }
    let start = fall(&model, 0.0);
    assert_near(fall(&model, 10.0), start, 1e-3);
    // 終わりの6コマ(1秒60コマ)で、少しずつ始めの姿勢に近付ける。
    for (time, rate) in [(8.0_f32, 4.0 / 6.0), (9.0, 2.0 / 6.0)] {
        let (fallen, tolerance) = fallen(d(0.0, -GRAVITY, 0.0), seconds(time.into()), 1.0);
        let expected = start + (fallen - start) * rate;
        assert_near(fall(&model, time), expected, tolerance * 2.0);
    }

    // 短すぎる動きでは、近付けない。
    let motion = VmdMotion {
        is_loop: true,
        ..still(2)
    };
    let model = bake(&falling(), motion, &LoadModelOptions::default());
    let seconds = SETTLING + (2.0 * 5.0) / 60.0 + 2.0 / 30.0;
    let (expected, tolerance) = fallen(d(0.0, -GRAVITY, 0.0), seconds, 1.0);
    assert_near(fall(&model, 2.0), expected, tolerance);
    assert!((fall(&model, 2.0) - fall(&model, 0.0)).size() > 10.0);
}

#[test]
fn 物理演算の後の付与には結果が反映される() {
    const AFTER_PHYSICS: u16 = 0x1000;
    for (flags, ratio) in [(0, 0.0), (AFTER_PHYSICS, 0.5)] {
        let copy = PmxBone {
            append: Some(PmxAppend {
                source: 0,
                ratio: 0.5,
                rotates: false,
                translates: true,
            }),
            flags: 0x001e | flags,
            ..pmx_bone("写し", -1, f(3.0, 0.0, 0.0))
        };
        let pmx = Pmx {
            bones: vec![pmx_bone("揺れ", -1, f(1.0, 7.0, 3.0)), copy],
            bodies: vec![PmxBody {
                position: f(1.0, 7.0, 3.0),
                ..Default::default()
            }],
            ..Default::default()
        };
        let motion = motion(vec![
            vmd_key("揺れ", 0, Vector::default()),
            vmd_key("揺れ", 3, Vector::default()),
        ]);
        let options = LoadModelOptions::default();
        let model = load_pmx(&pmx.bytes(), "", &[motion], &options).unwrap();
        let (fallen, tolerance) = fallen(d(0.0, -GRAVITY, 0.0), SETTLING + 0.1, 1.0);
        assert_near(fall(&model, 3.0), fallen, tolerance);
        let copy = position(&model, "写し", 3.0) - d(3.0, 0.0, 0.0);
        assert_near(copy, fall(&model, 3.0) * ratio, 1e-3);
    }
}

#[test]
fn 動きのないファイルでも始めの姿勢を計算する() {
    let model = bake(&falling(), motion(vec![]), &LoadModelOptions::default());
    let (expected, tolerance) = fallen(d(0.0, -GRAVITY, 0.0), SETTLING, 1.0);
    assert_near(fall(&model, 0.0), expected, tolerance);
}

#[test]
fn ファイルごとに始めから計算する() {
    let options = LoadModelOptions::default();
    let motions = [still(3), still(6)];
    let model = load_pmd(&falling().bytes(), "", &motions, &options).unwrap();
    let single = bake(&falling(), still(6), &options);
    let sets = model.anim_sets();
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[1].anims, single.anim_sets()[0].anims);
}

#[test]
fn 多すぎる計算は始める前にエラーにする() {
    let too_large = |reason| Err(ModelError::TooLarge { reason });
    let options = LoadModelOptions::default();
    let mut pmd = falling();
    pmd.bodies = vec![pmd.bodies[0].clone(); 2049];
    let result = load_pmd(&pmd.bytes(), "", &[still(1)], &options);
    assert_eq!(result, too_large("物理演算の剛体の個数"));

    // 小さなファイルでも、コマの番号が大きければ、計算の量が多い。
    let mut pmd = fixed();
    pmd.bodies = vec![pmd.bodies[1].clone(); 2048];
    pmd.joints = (1..2048)
        .map(|index| PmdJoint {
            bodies: [index - 1, index],
            ..pmd.joints[0].clone()
        })
        .collect();
    let started = std::time::Instant::now();
    let result = load_pmd(&pmd.bytes(), "", &[still(100_000)], &options);
    assert_eq!(result, too_large("物理演算の計算の量"));
    assert!(started.elapsed().as_secs() < 10);
}

#[test]
fn 設定の値の範囲を調べる() {
    let reason = |options: LoadModelOptions| match options.check() {
        Ok(()) => None,
        Err(dxrust_core::Error::InvalidArgument { name, .. }) => Some(name),
        Err(error) => panic!("{error}"),
    };
    assert_eq!(reason(LoadModelOptions::default()), None);
    let defaults = LoadModelOptions::default();
    assert_eq!(defaults.physics_world_gravity, -122.5);
    assert_eq!(defaults.load_calc_physics_world_gravity, []);
    assert_eq!(defaults.physics_calc_precision, PhysicsCalcPrecision::Fps60);
    assert!(defaults.disable_physics_name_words.is_empty());
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(
            reason(LoadModelOptions {
                physics_world_gravity: value,
                ..Default::default()
            }),
            Some("physics_world_gravity")
        );
        for gravity in [f(value, 0.0, 0.0), f(0.0, value, 0.0), f(0.0, 0.0, value)] {
            assert_eq!(
                reason(LoadModelOptions {
                    load_calc_physics_world_gravity: vec![Vector::default(), gravity],
                    ..Default::default()
                }),
                Some("load_calc_physics_world_gravity")
            );
        }
    }
    for value in [0.0, f32::MAX, f32::MIN] {
        let options = LoadModelOptions {
            physics_world_gravity: value,
            load_calc_physics_world_gravity: vec![f(value, value, value)],
            ..Default::default()
        };
        assert_eq!(reason(options), None);
    }
}

#[test]
fn 剛体のないボーンを挟んでも剛体の位置になる() {
    let mut pmd = falling();
    pmd.bones.push(pmd_bone("端", 2, f(3.0, 7.0, 3.0)));
    pmd.bodies.push(PmdBody {
        bone: 3,
        // 減衰が1の剛体は、落ちない。
        rates: [1.0, 0.0, 0.0, 0.0],
        ..Default::default()
    });
    let model = bake(&pmd, still(10), &LoadModelOptions::default());
    for time in [0.0, 5.0, 10.0] {
        assert!(fall(&model, time).y < -500.0);
        // `f32`のキーで、落ちた長さを打ち消す誤差。
        assert_near(position(&model, "端", time), d(3.0, 7.0, 3.0), 1e-2);
    }
}

#[test]
fn 物理演算の前の付与に剛体が付いて動く() {
    let copy = PmxBone {
        append: Some(PmxAppend {
            source: 0,
            ratio: 1.0,
            rotates: false,
            translates: true,
        }),
        flags: 0x001e,
        ..pmx_bone("写し", -1, f(3.0, 0.0, 0.0))
    };
    let pmx = Pmx {
        bones: vec![
            pmx_bone("元", -1, Vector::default()),
            copy,
            pmx_bone("揺れ", -1, f(1.0, 7.0, 3.0)),
        ],
        bodies: vec![
            PmxBody {
                bone: 1,
                body_type: 0,
                position: f(3.0, 0.0, 0.0),
                ..Default::default()
            },
            PmxBody {
                bone: 2,
                position: f(1.0, 7.0, 3.0),
                ..Default::default()
            },
        ],
        joints: vec![PmxJoint {
            bodies: [0, 1],
            position: f(3.0, 0.0, 0.0),
            ..Default::default()
        }],
        ..Default::default()
    };
    let moved = f(5.0, 0.0, 0.0);
    let motion = motion(vec![vmd_key("元", 0, moved), vmd_key("元", 3, moved)]);
    let options = LoadModelOptions::default();
    let model = load_pmx(&pmx.bytes(), "", &[motion], &options).unwrap();
    let tolerance = GRAVITY / 3600.0;
    assert_near(fall(&model, 3.0), moved.into(), tolerance);
}

/// 90度の半分の正弦と余弦。
const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;

fn row(matrix: &MatrixD, index: usize) -> VectorD {
    let [x, y, z, _] = matrix.m[index];
    d(x, y, z)
}

#[test]
fn 回して付けた剛体でもボーンの向きは変わらない() {
    let mut pmd = fixed();
    pmd.bodies[0].rotation = f(0.2, 0.0, 0.0);
    pmd.bodies[1].rotation = f(0.4, -0.7, 1.1);
    let model = bake(&pmd, still(3), &LoadModelOptions::default());
    let matrix = matrix(&model, "揺れ", 3.0);
    let tolerance = GRAVITY / 3600.0;
    assert_near(row(&matrix, 0), d(1.0, 0.0, 0.0), 1e-3);
    assert_near(row(&matrix, 1), d(0.0, 1.0, 0.0), 1e-3);
    assert_near(fall(&model, 3.0), VectorD::default(), tolerance);
}

#[test]
fn 使わない剛体の後ろにある剛体のジョイントも使う() {
    let mut pmd = fixed();
    let unused = PmdBody {
        name: "除く",
        bone: 2,
        ..Default::default()
    };
    pmd.bodies.insert(0, unused.clone());
    pmd.joints[0].bodies = [1, 2];
    // 使わない剛体をつなぐジョイントは、使わない。
    pmd.joints.push(PmdJoint {
        bodies: [0, 1],
        ..pmd.joints[0].clone()
    });
    let options = LoadModelOptions {
        disable_physics_name_words: vec!["除く".into()],
        ..Default::default()
    };
    let model = bake(&pmd, still(3), &options);
    assert_near(fall(&model, 3.0), VectorD::default(), GRAVITY / 3600.0);

    // 剛体の個数の上限は、使う剛体だけで数える。
    let mut pmd = falling();
    pmd.bodies.splice(0..0, vec![unused; 2048]);
    let model = bake(&pmd, still(1), &options);
    assert!(fall(&model, 1.0).y < -500.0);
}

#[test]
fn 物理演算を使わない印のキーでは回転も元の動きに戻る() {
    // 剛体は、減衰が1なので、始めの姿勢から動かない。
    let mut pmd = falling();
    pmd.bodies[0].rates = [1.0, 1.0, 0.0, 0.0];
    let key = |frame, rotation, disables_physics| VmdBone {
        rotation,
        disables_physics,
        ..vmd_key("揺れ", frame, Vector::default())
    };
    let keys = vec![
        key(0, [0.0, 0.0, 0.0, 1.0], false),
        key(6, [HALF, 0.0, 0.0, HALF], true),
    ];
    let model = bake(&pmd, motion(keys), &LoadModelOptions::default());
    // ボーンの動きの角度と、それを使う割合の積。
    for (time, angle) in [(0.0_f32, 0.0_f64), (3.0, 45.0 * 0.5), (6.0, 90.0)] {
        let (sin, cos) = angle.to_radians().sin_cos();
        let axis = row(&matrix(&model, "揺れ", time), 1);
        assert_near(axis, d(0.0, cos, sin), 1e-5);
    }
}

#[test]
fn 親だけが元の動きに戻っても子は自分の剛体の位置にある() {
    let mut pmd = falling();
    pmd.bodies.push(PmdBody {
        bone: 2,
        ..Default::default()
    });
    let keys = [0, 3].map(|frame| VmdBone {
        disables_physics: true,
        ..vmd_key("揺れ", frame, Vector::default())
    });
    let model = bake(&pmd, motion(keys.into()), &LoadModelOptions::default());
    assert_near(fall(&model, 3.0), VectorD::default(), 1e-5);
    let (expected, tolerance) = fallen(d(0.0, -GRAVITY, 0.0), SETTLING + 0.1, 1.0);
    let child = position(&model, "先", 3.0) - d(2.0, 7.0, 3.0);
    assert_near(child, expected, tolerance);
}

#[test]
fn 繰り返す動きは回転も始めの姿勢で終わる() {
    let mut pmd = fixed();
    pmd.bones[1].parent = NO_PARENT;
    let turned = VmdBone {
        rotation: [0.0, 0.0, HALF, HALF],
        ..vmd_key("支え", 10, Vector::default())
    };
    let motion = VmdMotion {
        is_loop: true,
        ..motion(vec![vmd_key("支え", 0, Vector::default()), turned])
    };
    let model = bake(&pmd, motion, &LoadModelOptions::default());
    let [start, end] = [0.0, 10.0].map(|time| matrix(&model, "揺れ", time));
    for index in [0, 1, 3] {
        assert_near(row(&end, index), row(&start, index), 1e-4);
    }
    // 終わりの近くまでは、支えに付いて回る。7コマ目では63度。
    assert!(row(&matrix(&model, "揺れ", 7.0), 0).y > 0.7);
}

#[test]
fn 終わりを始めに近付けるのは6コマ以上の動きだけ() {
    for (end, is_near) in [(2_u8, false), (3, true)] {
        let motion = VmdMotion {
            is_loop: true,
            ..still(end.into())
        };
        let model = bake(&falling(), motion, &LoadModelOptions::default());
        let gap = (fall(&model, end.into()) - fall(&model, 0.0)).size();
        assert_eq!(gap < 1e-3, is_near, "{end} {gap}");
    }
}

#[test]
fn 物理演算を使わない印は2バイトとも合うときだけ使う() {
    let keys = [0, 3].map(|frame| vmd_key("揺れ", frame, Vector::default()));
    for (mark, is_disabled) in [
        ([0x63, 0x0f], true),
        ([0x63, 0x10], false),
        ([0x62, 0x0f], false),
    ] {
        let mut motion = motion(keys.clone().into());
        // ヘッダーと個数の後に、111バイトの記録が並ぶ。印は、曲線の3バイト目から。
        for index in 0..2 {
            motion.file_image[54 + 111 * index + 49..][..2].copy_from_slice(&mark);
        }
        let model = bake(&falling(), motion, &LoadModelOptions::default());
        assert_eq!(fall(&model, 3.0).size() < 1e-3, is_disabled, "{mark:?}");
    }
}

#[test]
fn ボーンに複数の剛体が付いていれば最後の剛体で動く() {
    let falls = falling().bodies[0].clone();
    let stays = PmdBody {
        rates: [1.0, 1.0, 0.0, 0.0],
        ..falls.clone()
    };
    for (bodies, is_falling) in [
        (vec![falls.clone(), stays.clone()], false),
        (vec![stays, falls], true),
    ] {
        let pmd = Pmd {
            bodies,
            ..falling()
        };
        let model = bake(&pmd, still(3), &LoadModelOptions::default());
        assert_eq!(fall(&model, 3.0).y < -500.0, is_falling);
    }
}

#[test]
fn ikで動いたボーンに剛体が付いて動く() {
    // 「腕」の先が目標に向くように、Z軸の周りに90度回る。
    let pmd = Pmd {
        bones: vec![
            pmd_bone("腕", NO_PARENT, Vector::default()),
            pmd_bone("腕の先", 0, f(3.0, 0.0, 0.0)),
            pmd_bone("目標", NO_PARENT, f(3.0, 0.0, 0.0)),
            pmd_bone("揺れ", NO_PARENT, f(1.0, 7.0, 3.0)),
        ],
        iks: vec![PmdIk {
            goal: 2,
            target: 1,
            iterations: 40,
            limit_angle: 1.0,
            chain: vec![0],
        }],
        bodies: vec![
            PmdBody {
                bone: 0,
                body_type: 0,
                ..Default::default()
            },
            PmdBody {
                bone: 3,
                ..Default::default()
            },
        ],
        joints: vec![PmdJoint {
            bodies: [0, 1],
            ..Default::default()
        }],
        end: PmdEnd::Physics,
        ..Default::default()
    };
    let keys = [0, 3].map(|frame| vmd_key("目標", frame, f(-3.0, 3.0, 0.0)));
    let tolerance = GRAVITY / 3600.0;
    for (ignore_ik, expected) in [(false, d(-7.0, 1.0, 3.0)), (true, d(1.0, 7.0, 3.0))] {
        let options = LoadModelOptions {
            ignore_ik,
            ..Default::default()
        };
        let model = bake(&pmd, motion(keys.clone().into()), &options);
        assert_near(position(&model, "揺れ", 3.0), expected, tolerance);
    }
}

#[test]
fn 極端な値でも有限のキーになる() {
    let is_finite = |model: &ModelData| {
        (model.anim_sets().iter())
            .flat_map(|set| &set.anims)
            .flat_map(|anim| &anim.key_sets)
            .all(|key_set| match &key_set.keys {
                AnimKeys::Vector(keys) => (keys.iter())
                    .all(|key| [key.x, key.y, key.z].iter().all(|value| value.is_finite())),
                AnimKeys::QuaternionVmd(keys) => (keys.iter()).all(|key| {
                    [key.x, key.y, key.z, key.w]
                        .iter()
                        .all(|value| value.is_finite())
                }),
                _ => true,
            })
    };
    let options = LoadModelOptions {
        physics_world_gravity: f32::MIN,
        ..Default::default()
    };
    for pmd in [falling(), fixed()] {
        assert!(is_finite(&bake(&pmd, still(3), &options)));
    }
    // 物理演算で動くボーンのキーは、親のボーンの値が正しくなくても有限になる。
    let mut pmd = fixed();
    pmd.bones[1].parent = NO_PARENT;
    // 物理演算で動くボーンの初めの位置とキーの和も、表せる範囲を超える。
    pmd.bones[1].position.y = f32::MAX;
    for value in [f32::NAN, f32::INFINITY, f32::MAX] {
        let keys = vec![
            vmd_key("支え", 0, f(value, 0.0, 0.0)),
            vmd_key("揺れ", 0, f(0.0, value, 0.0)),
        ];
        let model = bake(&pmd, motion(keys), &LoadModelOptions::default());
        let driven = frame(&model, "揺れ");
        let mut anims = model.anim_sets()[0].anims.iter();
        assert!(anims.any(|anim| anim.frame == driven));
        let matrix = matrix(&model, "揺れ", 0.0);
        assert!(
            matrix
                .m
                .as_flattened()
                .iter()
                .all(|value| value.is_finite())
        );
    }
}
