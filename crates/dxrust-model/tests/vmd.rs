//! VMDの読み込みと、VMDでPMDのモデルを動かす処理の試験です。
//!
//! 入力は、形式の仕様から`common/mmd.rs`で組み立てます。期待値は、仕様と、手で計算できる曲線と姿勢から決めます。

#[path = "common/mmd.rs"]
mod mmd;

use std::f64::consts::{FRAC_PI_2, PI};

use dxrust_core::math::{MatrixD, Quaternion, RotationOrder, Vector, VectorD};
use dxrust_model::*;
use mmd::{
    Curve,
    LINEAR,
    NO_PARENT,
    Pmd,
    PmdBone,
    PmdIk,
    PmdMaterial,
    PmdSkin,
    PmdVertex,
    Vmd,
    VmdBone,
    VmdCamera,
};

const TRUNCATED: ModelError = ModelError::Corrupted {
    reason: "データの途中で終わっています",
};

/// IKの計算を終えたときの、先端と目標の距離の上限。
///
/// 原典は、向きの差の2乗が1e-7(角度で約3.2e-4)より小さいボーンを回さない。根元と関節から先端までの長さは5と2なので、
/// 先端は、それぞれの向きに垂直な方向に、1.6e-3と0.7e-3まで離れて止まりうる。試験の姿勢では、2つの向きの成す角の正弦が
/// 0.46より大きいので、距離は、和をこの値で割った5e-3より小さい。
const REACH: f64 = 5e-3;

/// 横が`3t²-2t³`、縦が`3t-6t²+4t³`の曲線。tが1/4、1/2、3/4のとき、(5/32, 7/16)、(1/2, 1/2)、(27/32, 9/16)を通る。
const CURVE_A: Curve = [0, 127, 127, 0];
/// `CURVE_A`の縦と横を入れ替えた曲線。(7/16, 5/32)、(1/2, 1/2)、(9/16, 27/32)を通る。
const CURVE_B: Curve = [127, 0, 0, 127];
/// 横が`t³`、縦が`1-(1-t)³`の曲線。tが1/2のとき、(1/8, 7/8)を通る。
const CURVE_C: Curve = [0, 127, 0, 127];
/// `CURVE_C`の縦と横を入れ替えた曲線。(7/8, 1/8)を通る。
const CURVE_D: Curve = [127, 0, 127, 0];

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// 単位ベクトルの`axis`を中心に`angle`だけ回すクォータニオン。
fn turn(axis: [f64; 3], angle: f64) -> [f32; 4] {
    let (sin, cos) = (angle / 2.0).sin_cos();
    let [x, y, z] = axis.map(|axis| (axis * sin) as f32);
    [x, y, z, cos as f32]
}

fn bone(name: &'static str, parent: u16, position: Vector) -> PmdBone {
    PmdBone {
        name,
        parent,
        position,
    }
}

fn key(name: &'static str, frame: u32) -> VmdBone {
    VmdBone {
        name,
        frame,
        ..Default::default()
    }
}

fn try_load(
    pmd: &Pmd,
    motions: &[(&Vmd, bool)],
    options: &LoadModelOptions,
) -> Result<ModelData, ModelError> {
    let motions: Vec<_> = (motions.iter())
        .map(|&(vmd, is_loop)| VmdMotion {
            file_image: vmd.bytes(),
            is_loop,
            ..Default::default()
        })
        .collect();
    load_pmd(&pmd.bytes(), "", &motions, options)
}

fn load(pmd: &Pmd, vmd: &Vmd) -> ModelData {
    try_load(pmd, &[(vmd, false)], &LoadModelOptions::default()).unwrap()
}

fn fps60() -> LoadModelOptions {
    LoadModelOptions {
        pmd_pmx_animation_fps_mode: PmdPmxAnimationFpsMode::Fps60,
        ..Default::default()
    }
}

/// `target`のキーの、時刻と値。
fn key_set(anim: &Anim, target: AnimTarget) -> &AnimKeySet {
    (anim.key_sets.iter())
        .find(|set| set.target == target)
        .unwrap()
}

fn times(set: &AnimKeySet) -> Vec<f32> {
    match &set.times {
        AnimTimes::Keys(times) => times.clone(),
        &AnimTimes::Unit { start, unit } => (0..set.keys.len())
            .map(|index| start + unit * index as f32)
            .collect(),
    }
}

fn vectors(set: &AnimKeySet) -> &[Vector] {
    match &set.keys {
        AnimKeys::Vector(keys) => keys,
        keys => panic!("{keys:?}"),
    }
}

fn quaternions(set: &AnimKeySet) -> &[Quaternion] {
    match &set.keys {
        AnimKeys::QuaternionVmd(keys) => keys,
        keys => panic!("{keys:?}"),
    }
}

#[track_caller]
fn assert_near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-5, "{actual} {expected}");
}

#[track_caller]
fn assert_vector(actual: impl Into<VectorD>, expected: impl Into<VectorD>) {
    let (actual, expected) = (actual.into(), expected.into());
    let size = (actual - expected).size();
    assert!(size < 1e-5, "{actual:?} {expected:?}");
}

/// 同じ回転を表すか。
#[track_caller]
fn assert_rotation(actual: Quaternion, [x, y, z, w]: [f32; 4]) {
    let dot = actual.x * x + actual.y * y + actual.z * z + actual.w * w;
    assert!((dot.abs() - 1.0).abs() < 1e-6, "{actual:?} {x} {y} {z} {w}");
    // 長さも1である。
    let Quaternion { x, y, z, w } = actual;
    assert!((x * x + y * y + z * z + w * w - 1.0).abs() < 1e-6);
}

/// 0番のアニメーションの`time`での、フレームのワールド座標の行列。
fn matrices(model: &ModelData, time: f32) -> Vec<MatrixD> {
    let mut playback = AnimPlayback::new(model, model, 0, false);
    playback.set_time(time);
    let locals = model.anim_local_matrices(&[(&playback, model)]);
    model.frame_matrices(
        |frame| FrameMatrix::Local(locals[frame]),
        &MatrixD::IDENTITY,
    )
}

/// `name`のフレームの、`time`での位置。
fn position(model: &ModelData, name: &str, time: f32) -> VectorD {
    let frame = (model.frames().iter())
        .position(|frame| frame.name == name)
        .unwrap();
    let [x, y, z, _] = matrices(model, time)[frame].m[3];
    VectorD::new(x, y, z)
}

fn one_bone() -> Pmd {
    Pmd {
        bones: vec![bone("腕", NO_PARENT, f(1.0, 2.0, 3.0))],
        ..Default::default()
    }
}

#[test]
fn 直線の動きはキーだけを記録する() {
    let vmd = Vmd {
        bones: vec![
            // 時刻の順に並んでいなくてもよい。
            VmdBone {
                position: f(0.5, 0.0, -1.0),
                rotation: turn([0.0, 0.0, 1.0], 1.0),
                ..key("腕", 30)
            },
            VmdBone {
                position: f(10.0, 20.0, 30.0),
                ..key("腕", 5)
            },
            VmdBone {
                // 長さが1でないクォータニオン。
                rotation: [0.0, 3.0, 0.0, 3.0],
                ..key("腕", 90)
            },
        ],
        ..Default::default()
    };
    for options in [LoadModelOptions::default(), fps60()] {
        let model = try_load(&one_bone(), &[(&vmd, false)], &options).unwrap();
        let [set] = model.anim_sets() else {
            panic!();
        };
        assert_eq!(set.name, "Anim000");
        assert_eq!(set.max_time, 90.0);
        assert!(!set.is_loop && !set.is_add);
        let [anim] = &set.anims[..] else { panic!() };
        assert_eq!((anim.frame, anim.max_time), (1, 90.0));
        let translate = key_set(anim, AnimTarget::Translate);
        assert_eq!(times(translate), [5.0, 30.0, 90.0]);
        assert_eq!(
            vectors(translate),
            [f(11.0, 22.0, 33.0), f(1.5, 2.0, 2.0), f(1.0, 2.0, 3.0)]
        );
        let rotate = key_set(anim, AnimTarget::Rotate);
        assert_eq!(times(rotate), [5.0, 30.0, 90.0]);
        let keys = quaternions(rotate);
        assert_rotation(keys[0], [0.0, 0.0, 0.0, 1.0]);
        assert_rotation(keys[1], turn([0.0, 0.0, 1.0], 1.0));
        assert_rotation(keys[2], turn([0.0, 1.0, 0.0], FRAC_PI_2));
    }
}

#[test]
fn 曲線の動きを1コマごとに記録する() {
    let vmd = Vmd {
        bones: vec![
            VmdBone {
                position: f(0.0, 10.0, 100.0),
                // 前のキーの曲線は使わない。
                curves: [CURVE_B, CURVE_A, CURVE_D, CURVE_C],
                ..key("腕", 8)
            },
            VmdBone {
                position: f(1.0, 11.0, 102.0),
                rotation: turn([0.0, 1.0, 0.0], 1.6),
                curves: [CURVE_A, CURVE_B, CURVE_C, CURVE_D],
                ..key("腕", 40)
            },
        ],
        ..Default::default()
    };
    for (options, steps) in [(LoadModelOptions::default(), 1), (fps60(), 2)] {
        let model = try_load(&one_bone(), &[(&vmd, false)], &options).unwrap();
        let anim = &model.anim_sets()[0].anims[0];
        let translate = key_set(anim, AnimTarget::Translate);
        let rotate = key_set(anim, AnimTarget::Rotate);
        let expected: Vec<_> = (0..=32 * steps)
            .map(|index| 8.0 + index as f32 / steps as f32)
            .collect();
        assert_eq!(times(translate), expected);
        assert_eq!(times(rotate), expected);
        let offset = |frame: usize| {
            VectorD::from(vectors(translate)[frame * steps]) - VectorD::new(1.0, 12.0, 103.0)
        };
        for (frame, x) in [(0, 0.0), (5, 7.0 / 16.0), (16, 0.5), (27, 9.0 / 16.0)] {
            assert_near(offset(frame).x, x);
        }
        for (frame, y) in [(14, 5.0 / 32.0), (16, 0.5), (18, 27.0 / 32.0), (32, 1.0)] {
            assert_near(offset(frame).y, y);
        }
        for (frame, z) in [(0, 0.0), (4, 7.0 / 8.0 * 2.0), (32, 2.0)] {
            assert_near(offset(frame).z, z);
        }
        for (frame, rate) in [(0, 0.0), (28, 1.0 / 8.0), (32, 1.0)] {
            assert_rotation(
                quaternions(rotate)[frame * steps],
                turn([0.0, 1.0, 0.0], 1.6 * rate),
            );
        }
    }
}

#[test]
fn 値が変わらない区間と直線の区間は分けない() {
    let curves = [CURVE_A; 4];
    let vmd = Vmd {
        bones: vec![
            key("腕", 0),
            VmdBone {
                position: f(1.0, 0.0, 0.0),
                curves,
                ..key("腕", 4)
            },
            // 位置だけが同じ。
            VmdBone {
                position: f(1.0, 0.0, 0.0),
                rotation: turn([1.0, 0.0, 0.0], 1.0),
                curves,
                ..key("腕", 7)
            },
            // 変わる軸だけが直線。
            VmdBone {
                position: f(1.0, 5.0, 0.0),
                rotation: turn([1.0, 0.0, 0.0], 2.0),
                curves: [CURVE_A, LINEAR, CURVE_A, LINEAR],
                ..key("腕", 100)
            },
        ],
        ..Default::default()
    };
    let model = load(&one_bone(), &vmd);
    let anim = &model.anim_sets()[0].anims[0];
    let translate = key_set(anim, AnimTarget::Translate);
    assert_eq!(times(translate), [0.0, 1.0, 2.0, 3.0, 4.0, 7.0, 100.0]);
    let rotate = key_set(anim, AnimTarget::Rotate);
    assert_eq!(times(rotate), [0.0, 4.0, 5.0, 6.0, 7.0, 100.0]);
}

#[test]
fn 曲線の制御点を範囲に収める() {
    // 128以上は負の数で、0とみなす。
    let model = |curve| {
        let vmd = Vmd {
            bones: vec![
                key("腕", 0),
                VmdBone {
                    position: f(1.0, 0.0, 0.0),
                    curves: [curve; 4],
                    ..key("腕", 32)
                },
            ],
            ..Default::default()
        };
        load(&one_bone(), &vmd)
    };
    let keys = |model: &ModelData| {
        let anim = &model.anim_sets()[0].anims[0];
        vectors(key_set(anim, AnimTarget::Translate)).to_vec()
    };
    let a = model(CURVE_A);
    assert_eq!(keys(&a).len(), 33);
    assert_eq!(keys(&model([128, 127, 127, 200])), keys(&a));
}

#[test]
fn 同じ時刻のキーは最後のものを使う() {
    let at = |frame, x| VmdBone {
        position: f(x, 0.0, 0.0),
        ..key("腕", frame)
    };
    let vmd = Vmd {
        bones: vec![at(5, 1.0), at(0, 2.0), at(5, 3.0), at(0, 4.0), at(5, 5.0)],
        ..Default::default()
    };
    let model = load(&one_bone(), &vmd);
    let translate = key_set(&model.anim_sets()[0].anims[0], AnimTarget::Translate);
    assert_eq!(times(translate), [0.0, 5.0]);
    assert_eq!(vectors(translate), [f(5.0, 2.0, 3.0), f(6.0, 2.0, 3.0)]);
}

#[test]
fn 名前でボーンを対応付ける() {
    let pmd = Pmd {
        bones: vec![
            bone("腕", NO_PARENT, Vector::default()),
            // 15バイトと、16バイト。
            bone("ABCDEFGHIJKLMNO", NO_PARENT, Vector::default()),
            bone("abcdefghijklmnop", NO_PARENT, Vector::default()),
            bone("abcdefghijklmnoq", NO_PARENT, Vector::default()),
            // 15バイトまでが、次のボーンの名前と同じ。
            bone("0123456789abcde_", NO_PARENT, Vector::default()),
            bone("0123456789abcde", NO_PARENT, Vector::default()),
            bone("腕", NO_PARENT, Vector::default()),
        ],
        ..Default::default()
    };
    let vmd = Vmd {
        bones: vec![
            key("0123456789abcde", 0),
            key("ない", 9),
            key("abcdefghijklmno", 0),
            key("腕", 3),
            key("ABCDEFGHIJKLMNO", 0),
            // 一部だけが同じ名前。
            key("腕先", 0),
            key("abcdefghijklmn", 0),
        ],
        ..Default::default()
    };
    let model = load(&pmd, &vmd);
    let set = &model.anim_sets()[0];
    let frames: Vec<_> = set.anims.iter().map(|anim| anim.frame).collect();
    // VMDに現れた順。
    assert_eq!(frames, [6, 3, 1, 2]);
    // 使わない動きも、全体の長さには含める。
    assert_eq!(set.max_time, 9.0);
}

#[test]
fn 動きのファイルごとにアニメーションを作る() {
    let motion = |frame| Vmd {
        bones: vec![key("腕", frame)],
        cameras: vec![VmdCamera::default()],
        ..Default::default()
    };
    let (first, second, third) = (motion(1), motion(2), motion(3));
    let model = try_load(
        &one_bone(),
        &[(&first, false), (&second, true), (&third, false)],
        &LoadModelOptions::default(),
    )
    .unwrap();
    let sets: Vec<_> = (model.anim_sets().iter())
        .map(|set| {
            let frames: Vec<_> = (set.anims.iter())
                .map(|anim| model.frames()[anim.frame].name.as_str())
                .collect();
            (set.name.as_str(), set.max_time, set.is_loop, frames)
        })
        .collect();
    assert_eq!(
        sets,
        [
            ("Anim000", 1.0, false, vec!["腕", "Camera000"]),
            ("Anim001", 2.0, true, vec!["腕", "Camera001"]),
            ("Anim002", 3.0, false, vec!["腕", "Camera002"]),
        ]
    );
}

#[test]
fn 表情をシェイプのアニメーションにする() {
    let skin = |name, vertex| PmdSkin {
        name,
        vertices: vec![(vertex, f(0.0, 1.0, 0.0))],
    };
    let pmd = Pmd {
        vertices: vec![PmdVertex::default(); 3],
        indices: vec![0, 1, 2],
        materials: vec![PmdMaterial::default()],
        skins: vec![skin("base", 1), skin("笑い", 0), skin("怒り", 0)],
        ..one_bone()
    };
    let vmd = Vmd {
        bones: vec![key("腕", 1)],
        shapes: vec![
            ("怒り", 10, 0.75),
            ("ない", 50, 1.0),
            ("笑い", 20, 0.5),
            ("怒り", 0, 0.25),
            ("base", 60, 1.0),
        ],
        ..Default::default()
    };
    let model = load(&pmd, &vmd);
    let set = &model.anim_sets()[0];
    assert_eq!(set.max_time, 60.0);
    let [_, anim] = &set.anims[..] else {
        panic!("{:?}", set.anims);
    };
    assert_eq!((anim.frame, anim.max_time), (0, 20.0));
    let sets: Vec<_> = (anim.key_sets.iter())
        .map(|set| {
            let AnimKeys::Linear(keys) = &set.keys else {
                panic!();
            };
            (set.target, times(set), keys.clone())
        })
        .collect();
    assert_eq!(
        sets,
        [
            (AnimTarget::Shape(1), vec![0.0, 10.0], vec![0.25, 0.75]),
            (AnimTarget::Shape(0), vec![20.0], vec![0.5]),
        ]
    );
    // 表情のないモデル。
    assert_eq!(load(&one_bone(), &vmd).anim_sets()[0].anims.len(), 1);
}

#[test]
fn カメラの動きを読む() {
    let vmd = Vmd {
        // カメラだけを使う。
        bones: vec![key("腕", 100)],
        cameras: vec![
            VmdCamera {
                frame: 34,
                length: -10.0,
                location: f(1.0, 11.0, 102.0),
                rotate: f(8.0, 0.0, 16.0),
                curves: [CURVE_A, CURVE_B, CURVE_C, CURVE_D, CURVE_A, CURVE_B],
                view_angle: 62,
                perspective: 1,
            },
            VmdCamera {
                frame: 2,
                length: -26.0,
                location: f(0.0, 10.0, 100.0),
                view_angle: 30,
                ..Default::default()
            },
            // 直線の区間。
            VmdCamera {
                frame: 40,
                length: 5.0,
                view_angle: 1,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let model = load_vmd(&vmd.bytes(), "動き", &LoadModelOptions::default()).unwrap();
    assert_eq!(model.name(), "動き");
    let [frame] = model.frames() else { panic!() };
    assert_eq!((frame.name.as_str(), frame.parent), ("Camera000", None));
    let [set] = model.anim_sets() else { panic!() };
    assert_eq!(
        (set.name.as_str(), set.max_time, set.is_loop),
        ("Anim000", 100.0, false)
    );
    let [anim] = &set.anims[..] else { panic!() };
    assert_eq!((anim.frame, anim.max_time), (0, 40.0));
    let [location, rotate, length, view_angle, perspective] = &anim.key_sets[..] else {
        panic!("{}", anim.key_sets.len());
    };
    let curved: Vec<_> = (2..=34).chain([40]).map(|time| time as f32).collect();
    for set in [location, rotate, length, view_angle] {
        assert_eq!(times(set), curved);
    }
    assert_eq!(location.target, AnimTarget::Translate);
    let keys = vectors(location);
    assert_near(keys[5].x.into(), 7.0 / 16.0);
    assert_near(keys[14].y.into(), 10.0 + 5.0 / 32.0);
    assert_near(keys[4].z.into(), 100.0 + 7.0 / 4.0);
    assert_eq!(
        (keys[32], keys[33]),
        (f(1.0, 11.0, 102.0), f(0.0, 0.0, 0.0))
    );
    assert_eq!(rotate.target, AnimTarget::Rotate);
    assert_vector(vectors(rotate)[28], f(1.0, 0.0, 2.0));
    let linear = |set: &AnimKeySet| {
        assert_eq!(set.target, AnimTarget::Other);
        match &set.keys {
            AnimKeys::Linear(keys) => keys.clone(),
            keys => panic!("{keys:?}"),
        }
    };
    let keys = linear(length);
    assert_near(keys[5].into(), -26.0 + 16.0 * 7.0 / 16.0);
    assert_eq!((keys[0], keys[32], keys[33]), (-26.0, -10.0, 5.0));
    let keys = linear(view_angle);
    assert_near(keys[14].into(), 30.0 + 32.0 * 5.0 / 32.0);
    assert_eq!((keys[0], keys[32], keys[33]), (30.0, 62.0, 1.0));
    assert_eq!(perspective.target, AnimTarget::Other);
    assert_eq!(times(perspective), [2.0, 34.0, 40.0]);
    assert!(matches!(&perspective.keys, AnimKeys::Flat(keys) if *keys == [0.0, 1.0, 0.0]));
}

#[test]
fn カメラの動きがなければ空のモデルにする() {
    let vmd = Vmd {
        bones: vec![key("腕", 7)],
        ..Default::default()
    };
    let bytes = [
        vmd.bytes(),
        vmd.bytes_without_cameras(),
        vmd.bytes_without_shapes(),
    ];
    for bytes in bytes {
        let model = load_vmd(&bytes, "", &LoadModelOptions::default()).unwrap();
        assert_eq!(model.frames().len(), 0);
        assert_eq!(model.anim_sets()[0].anims.len(), 0);
        assert_eq!(model.anim_sets()[0].max_time, 7.0);
    }
}

#[test]
fn 壊れた動きのファイルはエラーにする() {
    let vmd = Vmd {
        bones: vec![key("腕", 7)],
        shapes: vec![("笑い", 0, 1.0)],
        cameras: vec![VmdCamera::default()],
    };
    let load = |bytes: &[u8]| load_vmd(bytes, "", &LoadModelOptions::default());
    let bytes = vmd.bytes();
    let ends = [
        // モデルの名前まで。
        50,
        vmd.bytes_without_shapes().len(),
        vmd.bytes_without_cameras().len(),
    ];
    // 使わない12バイトを除いた、カメラのキーの終わり。
    let end = bytes.len() - 12;
    for length in 0..=bytes.len() {
        let result = load(&bytes[..length]);
        if length < 26 {
            assert_eq!(result.unwrap_err(), ModelError::UnknownFormat, "{length}");
        } else if length >= end || ends.contains(&length) {
            assert!(result.is_ok(), "{length}");
        } else {
            assert_eq!(result.unwrap_err(), TRUNCATED, "{length}");
        }
    }
    let mut bytes = bytes;
    bytes[50..54].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(load(&bytes).unwrap_err(), TRUNCATED);
}

#[test]
fn 長さのない回転は回転しない() {
    for rotation in [
        [0.0; 4],
        [f32::NAN, 0.0, 0.0, 1.0],
        [f32::INFINITY, 0.0, 0.0, 1.0],
    ] {
        let vmd = Vmd {
            bones: vec![VmdBone {
                rotation,
                ..key("腕", 0)
            }],
            ..Default::default()
        };
        let model = load(&one_bone(), &vmd);
        let rotate = key_set(&model.anim_sets()[0].anims[0], AnimTarget::Rotate);
        assert_eq!(quaternions(rotate), [Quaternion::IDENTITY]);
    }
}

#[test]
fn キーが多すぎる動きはエラーにする() {
    let vmd = |frame| Vmd {
        bones: vec![
            key("腕", 0),
            VmdBone {
                position: f(1.0, 0.0, 0.0),
                curves: [CURVE_A; 4],
                ..key("腕", frame)
            },
        ],
        cameras: vec![
            VmdCamera::default(),
            VmdCamera {
                frame,
                length: 1.0,
                curves: [CURVE_A; 6],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let error = ModelError::TooLarge {
        reason: "アニメーションのキーの個数",
    };
    for frame in [1 << 24, u32::MAX] {
        let vmd = vmd(frame);
        let options = LoadModelOptions::default();
        let result = try_load(&one_bone(), &[(&vmd, false)], &options);
        assert_eq!(result.unwrap_err(), error);
        assert_eq!(load_vmd(&vmd.bytes(), "", &options).unwrap_err(), error);
    }
    // 曲線の区間がなければ、フレーム番号が大きくても読める。
    let far = Vmd {
        bones: vec![key("腕", 0), key("腕", u32::MAX)],
        ..Default::default()
    };
    assert_eq!(
        load(&one_bone(), &far).anim_sets()[0].max_time,
        u32::MAX as f32
    );
}

/// 根元から、長さ3と2の2本のボーンが、Y軸の負の向きに伸びる鎖。`joint`は、2本目のボーンの名前。
fn chain(joint: &'static str, limit_angle: f32, iterations: u16) -> Pmd {
    Pmd {
        bones: vec![
            bone("根元", NO_PARENT, f(0.0, 5.0, 0.0)),
            bone(joint, 0, f(0.0, 2.0, 0.0)),
            bone("先端", 1, f(0.0, 0.0, 0.0)),
            bone("目標", NO_PARENT, f(0.0, 0.0, 0.0)),
            bone("指", 2, f(0.0, 0.0, 1.0)),
        ],
        iks: vec![PmdIk {
            goal: 3,
            target: 2,
            iterations,
            limit_angle,
            chain: vec![1, 0],
        }],
        ..Default::default()
    }
}

/// 目標を`position`だけ動かし続ける動き。
fn goal(position: Vector) -> Vmd {
    Vmd {
        bones: vec![VmdBone {
            position,
            ..key("目標", 0)
        }],
        ..Default::default()
    }
}

#[test]
fn ikで先端を目標に近付ける() {
    for offset in [f(2.0, 2.0, 1.0), f(-1.0, 3.0, 2.0), f(0.0, 1.5, -2.0)] {
        let model = load(&chain("関節", 1.0, 200), &goal(offset));
        let distance = (position(&model, "先端", 0.0) - VectorD::from(offset)).size();
        assert!(distance < REACH, "{offset:?} {distance}");
        // ボーンの長さは変わらない。
        let joint = position(&model, "関節", 0.0);
        assert_near((joint - VectorD::new(0.0, 5.0, 0.0)).size(), 3.0);
        assert_near((position(&model, "先端", 0.0) - joint).size(), 2.0);
        // ターゲットの子は、ターゲットと一緒に動く。
        assert_near(
            (position(&model, "指", 0.0) - position(&model, "先端", 0.0)).size(),
            1.0,
        );
    }
}

#[test]
fn 届かない目標には鎖を伸ばす() {
    let model = load(&chain("関節", 1.0, 200), &goal(f(20.0, 5.0, 0.0)));
    let tip = position(&model, "先端", 0.0);
    // 根元から目標の向きに、長さ5。
    assert!((tip - VectorD::new(5.0, 5.0, 0.0)).size() < 1e-2, "{tip:?}");
}

#[test]
fn 回転の角度を鎖の中の順番に応じて制限する() {
    // 目標は、根元からも関節からもX軸の正の方向に大きく離れていて、Z軸を中心に回る。
    let vmd = goal(f(1000.0, 0.0, 0.0));
    let limit = 0.05;
    let model = load(&chain("関節", limit, 1), &vmd);
    // 1番目は上限の4倍、2番目は8倍まで回る。
    let (first, second) = (f64::from(limit) * 4.0, f64::from(limit) * 8.0);
    let joint = VectorD::new(3.0 * second.sin(), 5.0 - 3.0 * second.cos(), 0.0);
    assert_vector(position(&model, "関節", 0.0), joint);
    let angle = first + second;
    let tip = joint + VectorD::new(2.0 * angle.sin(), -2.0 * angle.cos(), 0.0);
    assert_vector(position(&model, "先端", 0.0), tip);

    // 2回計算すると、2倍回る。
    let model = load(&chain("関節", limit, 2), &vmd);
    let angle = second * 2.0;
    let joint = VectorD::new(3.0 * angle.sin(), 5.0 - 3.0 * angle.cos(), 0.0);
    assert_vector(position(&model, "関節", 0.0), joint);
}

#[test]
fn 角度を制限しない値では回転しない() {
    for limit in [0.0, -1.0, f32::NAN] {
        let model = load(&chain("関節", limit, 10), &goal(f(1.0, 1.0, 1.0)));
        assert_vector(position(&model, "先端", 0.0), f(0.0, 0.0, 0.0));
        // 回転のキーも作らない。
        assert_eq!(model.anim_sets()[0].anims.len(), 1);
    }
}

#[test]
fn ひざはx軸だけで一方に曲げる() {
    let rotation = |joint, offset| {
        let model = load(&chain(joint, 1.0, 60), &goal(offset));
        let anim = (model.anim_sets()[0].anims.iter())
            .find(|anim| anim.frame == 2)
            .unwrap();
        let distance = (position(&model, "先端", 0.0) - VectorD::from(offset)).size();
        (quaternions(key_set(anim, AnimTarget::Rotate))[0], distance)
    };
    for offset in [f(0.5, 2.0, 1.0), f(-0.5, 2.0, -1.0), f(1.0, 1.0, 0.1)] {
        let (knee, distance) = rotation("左ひざ", offset);
        assert_eq!((knee.y, knee.z), (0.0, 0.0), "{offset:?}");
        // 前はZ軸の負の向きなので、すねが後ろに曲がる。
        assert!(knee.x * knee.w < 0.0, "{offset:?} {knee:?}");
        assert!(distance < REACH, "{offset:?} {distance}");
        // ほかのボーンは、どの軸でも回る。
        let (other, _) = rotation("左ヒザ", offset);
        assert!(other.y != 0.0 || other.z != 0.0, "{offset:?} {other:?}");
    }
}

#[test]
fn 反対向きの目標に向ける() {
    let pmd = |tip: Vector| Pmd {
        bones: vec![
            bone("根元", NO_PARENT, f(1.0, 1.0, 1.0)),
            bone("先端", 0, f(1.0 + tip.x, 1.0 + tip.y, 1.0 + tip.z)),
            bone("目標", NO_PARENT, f(1.0 - tip.x, 1.0 - tip.y, 1.0 - tip.z)),
        ],
        iks: vec![PmdIk {
            goal: 2,
            target: 1,
            iterations: 1,
            limit_angle: 1.0,
            chain: vec![0],
        }],
        ..Default::default()
    };
    for tip in [f(2.0, 0.0, 0.0), f(0.0, 2.0, 0.0), f(0.0, 0.0, 2.0)] {
        let model = load(&pmd(tip), &goal(Vector::default()));
        let expected = f(1.0 - tip.x, 1.0 - tip.y, 1.0 - tip.z);
        assert_vector(position(&model, "先端", 0.0), expected);
    }
    // 目標が根元にあれば、向きが決まらないので動かさない。
    let model = load(&pmd(f(2.0, 0.0, 0.0)), &goal(f(2.0, 0.0, 0.0)));
    assert_vector(position(&model, "先端", 0.0), f(3.0, 1.0, 1.0));
}

#[test]
fn 間のボーンと親の動きを含めてikを計算する() {
    // 根元と先端の間に、鎖に含まれない、動きのあるボーンがある。
    let pmd = Pmd {
        bones: vec![
            bone("全体", NO_PARENT, f(1.0, 0.0, 0.0)),
            bone("根元", 0, f(1.0, 5.0, 0.0)),
            bone("間", 1, f(1.0, 3.0, 0.0)),
            bone("関節", 2, f(1.0, 2.0, 0.0)),
            bone("先端", 3, f(1.0, 0.0, 0.0)),
            bone("目標", NO_PARENT, f(0.0, 0.0, 0.0)),
        ],
        iks: vec![PmdIk {
            goal: 5,
            target: 4,
            iterations: 100,
            limit_angle: 1.0,
            chain: vec![3, 1],
        }],
        ..Default::default()
    };
    let expected = f(3.0, 4.0, 1.0);
    let vmd = Vmd {
        bones: vec![
            VmdBone {
                position: f(0.5, 0.5, 0.0),
                rotation: turn([0.0, 0.6, 0.8], 0.7),
                ..key("全体", 0)
            },
            VmdBone {
                position: f(0.0, 0.25, 0.0),
                rotation: turn([1.0, 0.0, 0.0], 0.5),
                ..key("間", 0)
            },
            VmdBone {
                position: expected,
                ..key("目標", 0)
            },
        ],
        ..Default::default()
    };
    let model = load(&pmd, &vmd);
    let distance = (position(&model, "先端", 0.0) - VectorD::from(expected)).size();
    assert!(distance < REACH, "{distance}");
}

#[test]
fn ikの結果を次のikに使う() {
    // 1番目のIKが足首を動かした後で、2番目のIKが、足首からつま先を向ける。
    let mut pmd = chain("関節", 1.0, 200);
    pmd.bones
        .push(bone("指の目標", NO_PARENT, f(0.0, 0.0, 1.0)));
    pmd.iks.push(PmdIk {
        goal: 5,
        target: 4,
        iterations: 1,
        limit_angle: 1.0,
        chain: vec![2],
    });
    let offset = f(2.0, 2.0, 1.0);
    let vmd = Vmd {
        bones: vec![
            VmdBone {
                position: offset,
                ..key("目標", 0)
            },
            VmdBone {
                position: offset,
                ..key("指の目標", 0)
            },
        ],
        ..Default::default()
    };
    // 計算する順は、鎖の先端のボーンの番号で決まり、ファイルの順には依らない。
    for _ in 0..2 {
        let model = load(&pmd, &vmd);
        let distance = (position(&model, "指", 0.0) - VectorD::new(2.0, 2.0, 2.0)).size();
        assert!(distance < REACH, "{distance}");
        pmd.iks.reverse();
    }
}

#[test]
fn 鎖の先端が同じikはファイルで前のものを後に計算する() {
    // 後に計算したIKが、同じボーンを別の目標に向け直す。
    let mut pmd = chain("関節", 1.0, 200);
    pmd.bones.push(bone("目標2", NO_PARENT, f(0.0, 0.0, 0.0)));
    pmd.iks.push(PmdIk {
        goal: 5,
        ..pmd.iks[0].clone()
    });
    let at = |name, position| VmdBone {
        position,
        ..key(name, 0)
    };
    let (first, second) = (f(2.0, 2.0, 1.0), f(-1.0, 3.0, 2.0));
    let vmd = Vmd {
        bones: vec![at("目標", first), at("目標2", second)],
        ..Default::default()
    };
    for expected in [first, second] {
        let model = load(&pmd, &vmd);
        let distance = (position(&model, "先端", 0.0) - VectorD::from(expected)).size();
        assert!(distance < REACH, "{distance}");
        pmd.iks.reverse();
    }
}

#[test]
fn 最初のキーより前では最初のキーの姿勢でikを計算する() {
    let at = |frame, position| VmdBone {
        position,
        ..key("目標", frame)
    };
    let start = f(2.0, 2.0, 1.0);
    let vmd = Vmd {
        bones: vec![at(4, start), at(8, f(-1.0, 3.0, 2.0))],
        ..Default::default()
    };
    let model = load(&chain("関節", 1.0, 200), &vmd);
    for time in [0.0, 3.0, 4.0] {
        let distance = (position(&model, "先端", time) - VectorD::from(start)).size();
        assert!(distance < REACH, "{time} {distance}");
    }
}

#[test]
fn ikで動くボーンの回転をコマごとに記録する() {
    let key = |name, frame, x| VmdBone {
        position: f(x, if name == "関節" { -0.5 } else { 1.0 }, 0.5),
        ..key(name, frame)
    };
    let vmd = Vmd {
        bones: vec![
            key("関節", 3, 0.0),
            key("目標", 0, 1.0),
            key("目標", 6, 3.0),
            // IKに関係しないボーン。
            key("指", 50, 0.0),
        ],
        ..Default::default()
    };
    let pmd = chain("関節", 1.0, 100);
    for (options, num, unit) in [(LoadModelOptions::default(), 7, 1.0), (fps60(), 13, 0.5)] {
        let model = try_load(&pmd, &[(&vmd, false)], &options).unwrap();
        let set = &model.anim_sets()[0];
        assert_eq!(set.max_time, 50.0);
        let anims: Vec<_> = (set.anims.iter())
            .map(|anim| {
                let targets: Vec<_> = anim.key_sets.iter().map(|set| set.target).collect();
                let lengths: Vec<_> = anim.key_sets.iter().map(|set| set.keys.len()).collect();
                (
                    model.frames()[anim.frame].name.as_str(),
                    anim.max_time,
                    targets,
                    lengths,
                )
            })
            .collect();
        let both = vec![AnimTarget::Translate, AnimTarget::Rotate];
        assert_eq!(
            anims,
            [
                ("関節", 50.0, both.clone(), vec![1, num]),
                ("目標", 6.0, both.clone(), vec![2, 2]),
                ("指", 50.0, both, vec![1, 1]),
                // 動きが記録されていないボーン。
                ("根元", 50.0, vec![AnimTarget::Rotate], vec![num]),
            ]
        );
        let rotate = key_set(&set.anims[0], AnimTarget::Rotate);
        let expected: Vec<_> = (0..num).map(|index| index as f32 * unit).collect();
        assert_eq!(times(rotate), expected);
        // 途中のコマでも、目標の補間した位置に届く。
        for time in expected {
            let goal = VectorD::new(1.0 + f64::from(time) / 3.0, 1.0, 0.5);
            assert_vector(position(&model, "目標", time), goal);
            let distance = (position(&model, "先端", time) - goal).size();
            assert!(distance < REACH, "{time} {distance}");
        }
        // 最後のキーの後も、姿勢を保つ。
        assert_vector(
            position(&model, "先端", 50.0),
            position(&model, "先端", 6.0),
        );
    }
}

#[test]
fn ikを省く設定では記録した動きだけを使う() {
    let options = LoadModelOptions {
        ignore_ik: true,
        ..Default::default()
    };
    let vmd = goal(f(2.0, 2.0, 1.0));
    let model = try_load(&chain("関節", 1.0, 100), &[(&vmd, false)], &options).unwrap();
    assert_eq!(model.anim_sets()[0].anims.len(), 1);
    assert_vector(position(&model, "先端", 0.0), f(0.0, 0.0, 0.0));
}

#[test]
fn ターゲットを動かさない鎖は使わない() {
    // ターゲット自身、ターゲットの子、関係のないボーン、同じボーンの繰り返しを含む。
    let mut pmd = chain("関節", 1.0, 100);
    pmd.iks[0].chain = vec![2, 4, 3, 0, 1, 0];
    let offset = f(2.0, 2.0, 1.0);
    let model = load(&pmd, &goal(offset));
    let distance = (position(&model, "先端", 0.0) - VectorD::from(offset)).size();
    assert!(distance < REACH, "{distance}");
    let frames: Vec<_> = (model.anim_sets()[0].anims.iter())
        .map(|anim| anim.frame)
        .collect();
    // 目標の位置のほかは、根元と関節だけ。
    assert_eq!(frames, [5, 1, 2]);

    pmd.iks[0].chain = vec![2, 4, 3];
    assert_eq!(load(&pmd, &goal(offset)).anim_sets()[0].anims.len(), 1);
    pmd.iks[0].chain = Vec::new();
    assert_eq!(load(&pmd, &goal(offset)).anim_sets()[0].anims.len(), 1);
}

#[test]
fn ikの計算が多すぎる動きはエラーにする() {
    let vmd = |frame| Vmd {
        bones: vec![key("目標", frame)],
        ..Default::default()
    };
    let load = |frame, num| {
        let vmd = vmd(frame);
        try_load(
            &chain("関節", 1.0, 2038),
            &vec![(&vmd, false); num],
            &LoadModelOptions::default(),
        )
    };
    let error = ModelError::TooLarge {
        reason: "IKと付与の計算の量",
    };
    // 1コマ当たりの手順は、鎖の2つのボーンの計算が2038回ずつと、位置を求める4個のボーンが4回ずつと、
    // 最上位からターゲットまでの3個と、目標までの1個の、4096回。上限は2の26乗回なので、ちょうど16384個のコマが収まる。
    // 手順が1回違えば、収まる個数が変わる。
    assert_eq!(load(16383, 1).unwrap().anim_sets()[0].max_time, 16383.0);
    assert_eq!(load(16384, 1).unwrap_err(), error);
    assert_eq!(load(u32::MAX, 1).unwrap_err(), error);
    // 上限は、動きのファイルごとに決まる。
    assert_eq!(load(16383, 2).unwrap().anim_sets().len(), 2);
}

#[test]
fn 符号が逆の回転も近い向きに補間する() {
    // 符号が逆のクォータニオンは同じ回転なので、近い向きに補間する。
    let [x, y, z, w] = turn([0.0, 0.0, 1.0], PI / 3.0);
    let vmd = Vmd {
        bones: vec![
            key("腕", 0),
            VmdBone {
                rotation: [-x, -y, -z, -w],
                curves: [CURVE_A; 4],
                ..key("腕", 32)
            },
        ],
        ..Default::default()
    };
    let model = load(&one_bone(), &vmd);
    let rotate = key_set(&model.anim_sets()[0].anims[0], AnimTarget::Rotate);
    assert_rotation(quaternions(rotate)[16], turn([0.0, 0.0, 1.0], PI / 6.0));
}

/// `frame`番のフレームの、回転のキー。
fn rotations(model: &ModelData, frame: usize) -> &[Quaternion] {
    let anim = (model.anim_sets()[0].anims.iter())
        .find(|anim| anim.frame == frame)
        .unwrap();
    quaternions(key_set(anim, AnimTarget::Rotate))
}

/// 0コマ目のキーで、`name`のボーンを`angle`だけ回す。
fn rotated(name: &'static str, axis: [f64; 3], angle: f64) -> VmdBone {
    VmdBone {
        rotation: turn(axis, angle),
        ..key(name, 0)
    }
}

/// 0コマ目のキーで、`name`のボーンを`position`だけ動かす。
fn moved(name: &'static str, position: Vector) -> VmdBone {
    VmdBone {
        position,
        ..key(name, 0)
    }
}

fn motion(bones: Vec<VmdBone>) -> Vmd {
    Vmd {
        bones,
        ..Default::default()
    }
}

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

/// 根元を除き、関節だけを回す鎖。
fn joint_only(joint: &'static str, limit_angle: f32) -> Pmd {
    let mut pmd = chain(joint, limit_angle, 1);
    pmd.iks[0].chain = vec![1];
    pmd
}

#[test]
fn ikの回転を記録された回転の後に加える() {
    // 先端は、記録された回転で(0, 2, -2)にある。目標は(9, 2, 0)なので、Y軸で-90度回す。
    let vmd = motion(vec![
        rotated("関節", X, FRAC_PI_2),
        moved("目標", f(9.0, 2.0, 0.0)),
    ]);
    let model = load(&joint_only("関節", 1.0), &vmd);
    // Y軸の-90度の回転とX軸の90度の回転の積。
    assert_rotation(rotations(&model, 2)[0], [0.5, -0.5, 0.5, 0.5]);
}

#[test]
fn 前のコマの結果をikに使わない() {
    let position = f(1000.0, 0.0, 0.0);
    let vmd = motion(vec![
        moved("目標", position),
        VmdBone {
            position,
            ..key("目標", 3)
        },
    ]);
    let model = load(&chain("関節", 0.05, 1), &vmd);
    let rotations = rotations(&model, 1);
    assert_eq!(rotations.len(), 4);
    // どのコマでも、記録された姿勢から、2番目のボーンの上限の0.05 * 2 * 4だけ回す。
    for &rotation in rotations {
        assert_rotation(rotation, turn(Z, 0.4));
    }
}

#[test]
fn 間に2つのボーンがある鎖で目標に近付ける() {
    let pmd = Pmd {
        bones: vec![
            bone("全体", NO_PARENT, f(1.0, 0.0, 0.0)),
            bone("根元", 0, f(1.0, 5.0, 0.0)),
            bone("間1", 1, f(1.0, 4.0, 0.0)),
            bone("間2", 2, f(1.0, 3.0, 0.0)),
            bone("関節", 3, f(1.0, 2.0, 0.0)),
            bone("先端", 4, f(1.0, 0.0, 0.0)),
            bone("目標", NO_PARENT, f(0.0, 0.0, 0.0)),
        ],
        iks: vec![PmdIk {
            goal: 6,
            target: 5,
            iterations: 100,
            limit_angle: 1.0,
            chain: vec![4, 1],
        }],
        ..Default::default()
    };
    let offset = f(0.5, 2.5, 1.5);
    let vmd = motion(vec![
        key("全体", 0),
        VmdBone {
            rotation: turn([0.0, 0.6, 0.8], 1.0),
            ..key("全体", 2)
        },
        rotated("間1", X, 0.5),
        rotated("間2", Z, 0.7),
        moved("目標", offset),
    ]);
    let model = load(&pmd, &vmd);
    for time in [0.0, 1.0, 2.0] {
        let distance = (position(&model, "先端", time) - VectorD::from(offset)).size();
        assert!(distance < REACH, "{time} {distance}");
    }
}

#[test]
fn ひざは左右のどちらでも逆に曲げない() {
    for name in ["左ひざ", "右ひざ", "右ひざD"] {
        // 記録された-1の角度から、目標のある真下に向けて、上限の0.1 * 4だけ戻す。
        let vmd = motion(vec![
            rotated(name, X, -1.0),
            moved("目標", f(0.0, -7.0, 0.0)),
        ]);
        let model = load(&joint_only(name, 0.1), &vmd);
        assert_rotation(rotations(&model, 2)[0], turn(X, -0.6));
        // 横にある目標でも、向きの成す角だけ、X軸で回す。関節から目標は(2, -2, 1)、先端は(0, -2, 0)。
        let model = load(&joint_only(name, 1.0), &goal(f(2.0, 0.0, 1.0)));
        assert_rotation(rotations(&model, 2)[0], turn(X, -(2.0_f64 / 3.0).acos()));
    }
}

#[test]
fn 向きがそろったボーンがあっても残りのボーンを回す() {
    // 先端は(2, 2, 0)、目標は(4, 2, 0)なので、関節からの向きはそろっている。根元は、高さ3だけ上にある。
    let vmd = motion(vec![
        rotated("関節", Z, FRAC_PI_2),
        moved("目標", f(4.0, 2.0, 0.0)),
    ]);
    let model = load(&chain("関節", 1.0, 1), &vmd);
    let angle = 4_f64.atan2(3.0) - 2_f64.atan2(3.0);
    assert_rotation(rotations(&model, 1)[0], turn(Z, angle));
}

#[test]
fn ターゲットより前にある無関係なボーンを鎖から除く() {
    let mut pmd = chain("関節", 1.0, 1);
    pmd.bones.insert(0, bone("横", NO_PARENT, f(5.0, 5.0, 5.0)));
    for bone in &mut pmd.bones[1..] {
        if bone.parent != NO_PARENT {
            bone.parent += 1;
        }
    }
    pmd.iks[0] = PmdIk {
        goal: 4,
        target: 3,
        chain: vec![2, 0, 1],
        ..pmd.iks[0].clone()
    };
    let model = load(&pmd, &goal(f(2.0, 2.0, 1.0)));
    let frames: Vec<_> = (model.anim_sets()[0].anims.iter())
        .map(|anim| anim.frame)
        .collect();
    // 目標、根元、関節。
    assert_eq!(frames, [6, 2, 3]);
}

#[test]
fn ターゲットより前に別の子があるボーンも回す() {
    let pmd = Pmd {
        bones: vec![
            bone("根元", NO_PARENT, f(0.0, 5.0, 0.0)),
            bone("飾り", 0, f(1.0, 5.0, 0.0)),
            bone("先端", 0, f(0.0, 0.0, 0.0)),
            bone("目標", NO_PARENT, f(0.0, 0.0, 0.0)),
        ],
        iks: vec![PmdIk {
            goal: 3,
            target: 2,
            iterations: 1,
            limit_angle: 1.0,
            chain: vec![0],
        }],
        ..Default::default()
    };
    let model = load(&pmd, &goal(f(5.0, 5.0, 0.0)));
    assert_rotation(rotations(&model, 1)[0], turn(Z, FRAC_PI_2));
}

#[test]
fn 除いたボーンも角度の上限の番号に数える() {
    let mut pmd = chain("関節", 0.05, 1);
    // 1番目の目標のボーンは、先端の祖先でない。
    pmd.iks[0].chain = vec![3, 1];
    let model = load(&pmd, &goal(f(1000.0, 0.0, 0.0)));
    assert_rotation(rotations(&model, 2)[0], turn(Z, 0.4));
}

#[test]
fn 角度の上限が半周以上なら目標まで回す() {
    // 反対向きの目標までの半周を、1回で回す。上限は、0.79 * 4 = 3.16と、1 * 4と、1.5 * 4。
    for limit_angle in [0.79, 1.0, 1.5] {
        let model = load(&joint_only("関節", limit_angle), &goal(f(0.0, 9.0, 0.0)));
        assert_vector(position(&model, "先端", 0.0), f(0.0, 4.0, 0.0));
    }
    // 半周より少し小さい上限。0.7 * 4だけ回す。
    let model = load(&joint_only("関節", 0.7), &goal(f(0.0, 9.0, 0.0)));
    let y = position(&model, "先端", 0.0).y;
    assert_near(y, 2.0 - 2.0 * 2.8_f64.cos());
}

#[test]
fn 曲線の両端に近い値も正しく計算する() {
    let moving = |curve, frame| {
        let vmd = motion(vec![
            key("腕", 0),
            VmdBone {
                position: f(1.0, 0.0, 0.0),
                curves: [curve; 4],
                ..key("腕", frame)
            },
        ]);
        let model = load(&one_bone(), &vmd);
        let set = key_set(&model.anim_sets()[0].anims[0], AnimTarget::Translate);
        vectors(set)
            .iter()
            .map(|key| f64::from(key.x) - 1.0)
            .collect::<Vec<_>>()
    };
    // tが1/3のとき(1/27, 19/27)、2/3のとき(8/27, 26/27)を通る。
    let values = moving(CURVE_C, 27);
    assert!((values[1] - 19.0 / 27.0).abs() < 1e-6, "{}", values[1]);
    assert!((values[8] - 26.0 / 27.0).abs() < 1e-6, "{}", values[8]);
    // 中央で横に進む速さが0になる曲線。tが1/4、1/2、3/4のとき、横は7/16、1/2、9/16。
    let values = moving(CURVE_B, 16);
    for (index, expected) in [(7, 5.0 / 32.0), (8, 0.5), (9, 27.0 / 32.0)] {
        assert!((values[index] - expected).abs() < 1e-6, "{values:?}");
    }
    // 片方の制御点だけが直線の上にあっても、曲線として扱う。
    assert_eq!(moving([20, 20, 0, 127], 27).len(), 28);
}

#[test]
fn カメラの最後のキーもアニメーションの長さに含める() {
    let vmd = Vmd {
        bones: vec![key("腕", 3)],
        cameras: vec![VmdCamera {
            frame: 40,
            ..Default::default()
        }],
        ..Default::default()
    };
    let model = load_vmd(&vmd.bytes(), "", &LoadModelOptions::default()).unwrap();
    let set = &model.anim_sets()[0];
    assert_eq!(set.max_time, 40.0);
    assert_eq!(set.anims[0].rotate_order, RotationOrder::Xyz);
}

#[test]
fn 同じ名前のボーンはフレームの順で最初のものを動かす() {
    let pmd = Pmd {
        bones: vec![
            bone("腕", 1, f(0.0, 0.0, 0.0)),
            bone("親", NO_PARENT, f(0.0, 0.0, 0.0)),
            bone("腕", 1, f(0.0, 0.0, 0.0)),
        ],
        ..Default::default()
    };
    let model = load(&pmd, &motion(vec![key("腕", 0)]));
    let frames: Vec<_> = (model.anim_sets()[0].anims.iter())
        .map(|anim| anim.frame)
        .collect();
    assert_eq!(frames, [2]);
}

#[test]
fn 鎖の先端のボーンの番号が小さいikから計算する() {
    // 番号の順と、親子の順が違うボーン。
    let pmd = Pmd {
        bones: vec![
            bone("関節", 3, f(0.0, 2.0, 0.0)),
            bone("先端", 0, f(0.0, 0.0, 0.0)),
            bone("目標", NO_PARENT, f(0.0, 0.0, 0.0)),
            bone("根元", NO_PARENT, f(0.0, 5.0, 0.0)),
            bone("目標2", NO_PARENT, f(0.0, 0.0, 0.0)),
        ],
        iks: [(2, vec![0, 3]), (4, vec![3])]
            .into_iter()
            .map(|(goal, chain)| PmdIk {
                goal,
                target: 1,
                iterations: 200,
                limit_angle: 1.0,
                chain,
            })
            .collect(),
        ..Default::default()
    };
    let vmd = motion(vec![
        moved("目標", f(2.0, 2.0, 1.0)),
        moved("目標2", f(9.0, 5.0, 0.0)),
    ]);
    let mut reversed = pmd.clone();
    reversed.iks.reverse();
    for pmd in [pmd, reversed] {
        // 後に計算する、根元だけを回すIKで、先端は、根元から目標2へのX軸に平行な線の上に来る。
        // 向きの差が1e-7の平方根より小さければ回さないので、距離5までの誤差は2e-3より小さい。
        let tip = position(&load(&pmd, &vmd), "先端", 0.0);
        let distance = VectorD::new(0.0, tip.y - 5.0, tip.z).size();
        assert!(tip.x > 0.0 && distance < 2e-3, "{tip:?}");
    }
}

#[test]
fn 頂点のない表情の動きは使わない() {
    let skin = |name| PmdSkin {
        name,
        vertices: Vec::new(),
    };
    let pmd = Pmd {
        skins: vec![skin("base"), skin("笑い")],
        ..one_bone()
    };
    let vmd = Vmd {
        shapes: vec![("笑い", 0, 1.0)],
        ..Default::default()
    };
    assert_eq!(load(&pmd, &vmd).anim_sets()[0].anims.len(), 0);
}

#[test]
fn 途中の値の制御点の曲線も正しく計算する() {
    let curves: [Curve; 6] = [
        [0, 90, 22, 127],
        [25, 0, 127, 10],
        [17, 127, 33, 90],
        [9, 127, 16, 127],
        [36, 5, 1, 0],
        [127, 0, 0, 127],
    ];
    // 形式の定める曲線の上の点を、二分法で求める。
    for curve in curves {
        let vmd = motion(vec![
            key("腕", 0),
            VmdBone {
                position: f(1.0, 0.0, 0.0),
                curves: [curve; 4],
                ..key("腕", 300)
            },
        ]);
        let model = load(&one_bone(), &vmd);
        let keys = vectors(key_set(
            &model.anim_sets()[0].anims[0],
            AnimTarget::Translate,
        ));
        assert_eq!(keys.len(), 301);
        let [x1, y1, x2, y2] = curve.map(|value| f64::from(value) / 127.0);
        let bezier = |p1: f64, p2: f64, t: f64| {
            let s = 1.0 - t;
            3.0 * s * s * t * p1 + 3.0 * s * t * t * p2 + t * t * t
        };
        for (frame, key) in keys.iter().enumerate() {
            let rate = frame as f64 / 300.0;
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..50 {
                let middle = (low + high) / 2.0;
                if bezier(x1, x2, middle) < rate {
                    low = middle
                } else {
                    high = middle
                }
            }
            assert_near(f64::from(key.x) - 1.0, bezier(y1, y2, low));
        }
    }
}

#[test]
fn z軸だけが曲線で動く区間も分ける() {
    let vmd = motion(vec![
        key("腕", 0),
        VmdBone {
            position: f(0.0, 0.0, 1.0),
            curves: [LINEAR, LINEAR, CURVE_A, LINEAR],
            ..key("腕", 4)
        },
    ]);
    let model = load(&one_bone(), &vmd);
    assert_eq!(
        times(key_set(
            &model.anim_sets()[0].anims[0],
            AnimTarget::Translate
        ))
        .len(),
        5
    );
}

#[test]
fn 上限より小さい角度なら目標で止まる() {
    // 上限は0.2*4=0.8。関節から目標への向きは、真下から0.5。
    let (sin, cos) = 0.5_f64.sin_cos();
    let offset = f(2.0 * sin as f32, 2.0 - 2.0 * cos as f32, 0.0);
    let model = load(&joint_only("関節", 0.2), &goal(offset));
    assert_rotation(rotations(&model, 2)[0], turn(Z, 0.5));
}

#[test]
fn すべてのikとコマの分割を計算の量に数える() {
    let error = ModelError::TooLarge {
        reason: "IKと付与の計算の量",
    };
    // 「ikの計算が多すぎる動きはエラーにする」の、ちょうど上限の動き。
    let vmd = motion(vec![key("目標", 16383)]);
    let mut pmd = chain("関節", 1.0, 2038);
    assert_eq!(
        try_load(&pmd, &[(&vmd, false)], &fps60()).unwrap_err(),
        error
    );
    pmd.iks.push(pmd.iks[0].clone());
    assert_eq!(
        try_load(&pmd, &[(&vmd, false)], &LoadModelOptions::default()).unwrap_err(),
        error
    );

    // 鎖のボーンが3個。1コマ当たりの手順は、3 * 1357と、位置を求める5個のボーンが4回ずつと、
    // 最上位からターゲットまでの4個と、目標までの1個の、4096回。
    let mut pmd = chain("関節", 1.0, 1357);
    pmd.iks[0].target = 4;
    pmd.iks[0].chain = vec![2, 1, 0];
    let load = |frame| {
        let vmd = motion(vec![
            VmdBone {
                position: f(0.0, 0.0, 1.0),
                ..key("目標", 0)
            },
            VmdBone {
                position: f(0.0, 0.0, 1.0),
                ..key("目標", frame)
            },
        ]);
        try_load(&pmd, &[(&vmd, false)], &LoadModelOptions::default())
    };
    assert_eq!(load(16383).unwrap().anim_sets()[0].max_time, 16383.0);
    assert_eq!(load(16384).unwrap_err(), error);
}

#[test]
fn 鎖の3つのボーンをすべて回す() {
    let mut pmd = joint_only("関節", 0.05);
    pmd.bones[4] = bone("指", 2, f(0.0, -1.0, 0.0));
    pmd.iks[0] = PmdIk {
        target: 4,
        chain: vec![2, 1, 0],
        ..pmd.iks[0].clone()
    };
    // 上限は、先端に近い順に、0.05 * 4の1倍、2倍、3倍。
    let model = load(&pmd, &goal(f(1000.0, 0.0, 0.0)));
    for (frame, angle) in [(3, 0.2), (2, 0.4), (1, 0.6)] {
        assert_rotation(rotations(&model, frame)[0], turn(Z, angle));
    }
    pmd.iks[0].limit_angle = 1.0;
    pmd.iks[0].iterations = 200;
    let offset = f(2.0, 2.0, 1.0);
    let model = load(&pmd, &goal(offset));
    // 根元と関節から先端の「指」までの長さは3.75と1.7より小さく、2つの向きの成す角の正弦は0.78より大きい。
    // 距離は、`REACH`と同じ計算で、2.3e-3より小さい。
    let distance = (position(&model, "指", 0.0) - VectorD::from(offset)).size();
    assert!(distance < REACH, "{distance}");
}

#[test]
fn 向きの決まらない目標とターゲットでは回さない() {
    // 目標が関節にある。
    let model = load(&joint_only("関節", 1.0), &goal(f(0.0, 2.0, 0.0)));
    assert_rotation(rotations(&model, 2)[0], [0.0, 0.0, 0.0, 1.0]);
    // 先端が関節にある。
    let mut pmd = joint_only("関節", 1.0);
    pmd.bones[2].position = f(0.0, 2.0, 0.0);
    let model = load(&pmd, &goal(f(3.0, 0.0, 0.0)));
    assert_rotation(rotations(&model, 2)[0], [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn 符号が逆の回転で記録されたひざも同じように曲げる() {
    let [x, y, z, w] = turn(X, -1.0);
    let vmd = motion(vec![
        VmdBone {
            rotation: [-x, -y, -z, -w],
            ..key("左ひざ", 0)
        },
        moved("目標", f(0.0, -7.0, 0.0)),
    ]);
    let model = load(&joint_only("左ひざ", 0.1), &vmd);
    assert_rotation(rotations(&model, 2)[0], turn(X, -0.6));
}

#[test]
fn すべての区間のキーの個数を合計する() {
    let at = |x, frame| VmdBone {
        position: f(x, 0.0, 0.0),
        curves: [CURVE_A; 4],
        ..key("腕", frame)
    };
    let vmd = motion(vec![at(0.0, 0), at(1.0, 1 << 23), at(0.0, 1 << 24)]);
    // 1つの区間では上限の2の24乗個を超えない。合計は、最後のキーを加えて、1個だけ超える。
    assert_eq!(
        try_load(&one_bone(), &[(&vmd, false)], &LoadModelOptions::default()).unwrap_err(),
        ModelError::TooLarge {
            reason: "アニメーションのキーの個数"
        }
    );
}
