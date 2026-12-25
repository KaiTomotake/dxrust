//! アニメーションの取り付け、キーの補間、合成と、シェイプの試験です。
//!
//! 期待値は、原典の`DxModel.cpp`の式(`MV1AnimSetSetupParam`、`MV1SetupTransformMatrix`、`MV1SetupMatrix`)から求めます。

use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, FRAC_PI_6, PI};

use dxrust_core::math::{Matrix, MatrixD, Quaternion, RotationOrder, Vector, VectorD};
use dxrust_model::*;

fn v(x: f64, y: f64, z: f64) -> VectorD {
    VectorD::new(x, y, z)
}

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// Z軸を中心に`angle`だけ回すクォータニオン。
fn turn_z(angle: f64) -> Quaternion {
    Quaternion::new(
        0.0,
        0.0,
        (angle / 2.0).sin() as f32,
        (angle / 2.0).cos() as f32,
    )
}

#[track_caller]
fn assert_near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-6, "{actual} {expected}");
}

#[track_caller]
fn assert_matrix(actual: &MatrixD, expected: &MatrixD) {
    for (a, e) in actual
        .m
        .as_flattened()
        .iter()
        .zip(expected.m.as_flattened())
    {
        assert!((a - e).abs() < 1e-6, "{actual:?}\n{expected:?}");
    }
}

fn frame(name: &str, parent: Option<usize>) -> SourceFrame {
    SourceFrame {
        name: name.to_owned(),
        parent,
        ..Default::default()
    }
}

/// `names`のシェイプを持つ三角形のメッシュを加える。シェイプは、順に別の頂点を動かす。
fn with_shapes(frame: SourceFrame, names: &[&str]) -> SourceFrame {
    let positions = [f(0.0, 0.0, 0.0), f(0.0, 1.0, 0.0), f(1.0, 0.0, 0.0)];
    let corners = (0..3).map(|position| SourceCorner {
        position,
        ..Default::default()
    });
    let shapes = names.iter().enumerate().map(|(index, name)| SourceShape {
        name: (*name).to_owned(),
        vertices: vec![SourceShapeVertex {
            position_index: index % 3,
            position: f(1.0, 2.0, 4.0),
            normal: f(0.5, 0.25, 0.125),
        }],
    });
    SourceFrame {
        meshes: vec![SourceMesh {
            positions: positions.map(Into::into).to_vec(),
            normals: vec![f(0.0, 0.0, -1.0)],
            faces: vec![SourceFace {
                material: 0,
                corners: corners.collect(),
            }],
            shapes: shapes.collect(),
            ..Default::default()
        }],
        ..frame
    }
}

fn build(frames: Vec<SourceFrame>, anim_sets: Vec<AnimSet>) -> ModelData {
    let source = SourceModel {
        frames,
        materials: vec![Material::default()],
        anim_sets,
        ..Default::default()
    };
    source.build(&LoadModelOptions::default()).unwrap()
}

/// 時刻が0から1ずつ増えるキー。
fn key_set(target: AnimTarget, keys: AnimKeys) -> AnimKeySet {
    AnimKeySet {
        target,
        times: AnimTimes::Unit {
            start: 0.0,
            unit: 1.0,
        },
        keys,
    }
}

fn anim(frame: usize, key_sets: Vec<AnimKeySet>) -> Anim {
    Anim {
        frame,
        max_time: 10.0,
        rotate_order: RotationOrder::Xyz,
        key_sets,
    }
}

fn anim_set(anims: Vec<Anim>) -> AnimSet {
    AnimSet {
        name: String::new(),
        max_time: 10.0,
        is_add: false,
        is_matrix_linear_blend: false,
        is_loop: false,
        anims,
    }
}

/// 位置を`position`にし続けるアニメーション。
fn hold(frame: usize, position: Vector) -> Anim {
    let keys = AnimKeys::Vector(vec![position]);
    anim(frame, vec![key_set(AnimTarget::Translate, keys)])
}

/// `model`の`anim_index`番目のアニメーションを取り付けて、時間を`time`にする。
fn play(model: &ModelData, anim_index: usize, time: f32) -> AnimPlayback {
    let mut playback = AnimPlayback::new(model, model, anim_index, false);
    playback.set_time(time);
    playback
}

/// `playback`だけによる、`index`番目のフレームの姿勢。
fn pose(model: &ModelData, playback: &AnimPlayback, index: usize) -> Option<FramePose> {
    let frame = &model.frames()[index];
    playback.pose(model, index, frame, &mut AnimPoseCache::default())
}

/// すべてのシェイプの、設定とアニメーションを合わせた強さ。
fn shape_apply_rates(
    model: &ModelData,
    settings: &[ShapeRate],
    anims: &[(&AnimPlayback, &ModelData)],
) -> Vec<f64> {
    assert_eq!(settings.len(), model.shapes().len());
    (settings.iter().enumerate())
        .map(|(shape, &setting)| model.shape_apply_rate(shape, setting, anims))
        .collect()
}

/// 1つのフレーム`target`を、`set`で動かした、`time`のときの行列。
fn local_matrix(target: SourceFrame, set: AnimSet, time: f32) -> MatrixD {
    let model = build(vec![target], vec![set]);
    let playback = play(&model, 0, time);
    let pose = pose(&model, &playback, 0).unwrap();
    let matrix = pose.local_matrix();
    // 1つだけを合成率1で再生するときの行列と同じ。
    assert_matrix(
        &model.anim_local_matrices(&[(&playback, &model)])[0],
        &matrix,
    );
    matrix
}

/// 原典と同じ、Z、X、Yの順に列の軸を直す計算。
fn orthonormalize(m: MatrixD) -> MatrixD {
    let column = |index: usize| v(m.m[0][index], m.m[1][index], m.m[2][index]);
    let unit = |a: VectorD| a * (1.0 / a.size());
    let z = unit(column(2));
    let x = unit(column(1).cross(z));
    let y = z.cross(x);
    MatrixD::new([
        [x.x, y.x, z.x, 0.0],
        [x.y, y.y, z.y, 0.0],
        [x.z, y.z, z.z, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// `now`と`next`の成分を、`rate`で直線的に補間する。
fn mix(now: MatrixD, next: MatrixD, rate: f64) -> MatrixD {
    now * (1.0 - rate) + next * rate
}

#[test]
fn キーの前後の値を補間する() {
    let linear = |times| AnimKeySet {
        target: AnimTarget::Other,
        times,
        keys: AnimKeys::Linear(vec![10.0, 30.0, -10.0]),
    };
    let keys = linear(AnimTimes::Keys(vec![1.0, 2.0, 6.0]));
    let unit = linear(AnimTimes::Unit {
        start: 1.0,
        unit: 2.0,
    });
    assert_eq!(keys.times.time_type(), AnimKeyTimeType::Keys);
    assert_eq!(unit.times.time_type(), AnimKeyTimeType::Unit);
    // 時刻、個別の時刻での番号と値、一定の間隔での番号と値。
    for (time, key_index, key_value, unit_index, unit_value) in [
        (-1.0, 0, 10.0, 0, 10.0),
        (0.5, 0, 10.0, 0, 10.0),
        (1.0, 0, 10.0, 0, 10.0),
        (1.25, 0, 15.0, 0, 12.5),
        (2.0, 1, 30.0, 0, 20.0),
        (3.0, 1, 20.0, 1, 30.0),
        (4.0, 1, 10.0, 1, 10.0),
        (5.0, 1, 0.0, 2, -10.0),
        (6.0, 2, -10.0, 2, -10.0),
        (100.0, 2, -10.0, 2, -10.0),
    ] {
        assert_eq!(keys.key_index(time), Some(key_index), "{time}");
        assert_eq!(keys.key_from_time(time), Some(AnimKey::Linear(key_value)));
        assert_eq!(unit.key_index(time), Some(unit_index), "{time}");
        assert_eq!(unit.key_from_time(time), Some(AnimKey::Linear(unit_value)));
    }
    assert_eq!(keys.key(2), Some(AnimKey::Linear(-10.0)));
    assert_eq!(keys.key(3), None);
}

#[test]
fn キーの種類ごとに補間する() {
    let at = |keys, time| key_set(AnimTarget::Other, keys).key_from_time(time);
    let vectors = AnimKeys::Vector(vec![f(1.0, 2.0, 3.0), f(5.0, -2.0, 11.0)]);
    assert_eq!(vectors.key_type(), AnimKeyType::Vector);
    assert_eq!(at(vectors, 0.25), Some(AnimKey::Vector(f(2.0, 1.0, 5.0))));

    let mut next = Matrix::IDENTITY;
    next.m[3] = [4.0, 8.0, -4.0, 1.0];
    next.m[0][1] = 2.0;
    let matrices = AnimKeys::Matrix4x4(vec![Matrix::IDENTITY, next]);
    assert_eq!(matrices.key_type(), AnimKeyType::Matrix4x4);
    let mut expected = Matrix::IDENTITY;
    expected.m[3] = [1.0, 2.0, -1.0, 1.0];
    expected.m[0][1] = 0.5;
    assert_eq!(at(matrices, 0.25), Some(AnimKey::Matrix(expected)));

    // 球面線形補間なので、角度が時間に比例する。成分の線形補間では、約15.4度になる。
    let half_turn = turn_z(2.0 * FRAC_PI_3);
    let flipped = Quaternion::new(0.0, 0.0, -half_turn.z, -half_turn.w);
    for keys in [
        AnimKeys::QuaternionX(vec![turn_z(0.0), half_turn]),
        AnimKeys::QuaternionVmd(vec![turn_z(0.0), half_turn]),
        // 符号を変えたクォータニオンは同じ回転なので、近い側を回る。
        AnimKeys::QuaternionVmd(vec![turn_z(0.0), flipped]),
    ] {
        let Some(AnimKey::Quaternion(value)) = at(keys, 0.25) else {
            panic!("種類が違う");
        };
        let expected = turn_z(FRAC_PI_6);
        assert_eq!([value.x, value.y], [0.0, 0.0]);
        assert_near(value.z.into(), expected.z.into());
        assert_near(value.w.into(), expected.w.into());
    }
    // 同じ向きと、ちょうどのキーの時刻では、割り算をしない。
    let same = vec![turn_z(1.0), turn_z(1.0), half_turn];
    for (time, expected) in [(0.5, same[0]), (1.0, same[1]), (2.0, half_turn)] {
        assert_eq!(
            at(AnimKeys::QuaternionX(same.clone()), time),
            Some(AnimKey::Quaternion(expected))
        );
    }
    assert_eq!(
        AnimKeys::QuaternionX(Vec::new()).key_type(),
        AnimKeyType::QuaternionX
    );
    assert_eq!(
        AnimKeys::QuaternionVmd(Vec::new()).key_type(),
        AnimKeyType::QuaternionVmd
    );
    assert_eq!(AnimKeys::Linear(Vec::new()).key_type(), AnimKeyType::Linear);
}

#[test]
fn 特殊なキーでも値は有限になる() {
    let set = |times, keys| AnimKeySet {
        target: AnimTarget::Other,
        times,
        keys: AnimKeys::Linear(keys),
    };
    let unit = |unit| AnimTimes::Unit { start: 0.0, unit };
    let empty = set(unit(1.0), Vec::new());
    assert_eq!(empty.key_index(0.0), None);
    assert_eq!(empty.key_from_time(0.0), None);
    assert_eq!(empty.key(0), None);
    for time in [-1.0, 0.0, 5.0] {
        let one = set(AnimTimes::Keys(vec![1.0]), vec![3.0]);
        assert_eq!(one.key_from_time(time), Some(AnimKey::Linear(3.0)));
    }
    // 間隔が0.0000001より小さければ、最初のキーだけを使う。
    for (interval, index) in [
        (0.0, 0),
        (0.000_000_09, 0),
        (-1.0, 0),
        (f32::NAN, 0),
        (0.000_000_11, 2),
    ] {
        let keys = set(unit(interval), vec![1.0, 2.0, 3.0]);
        assert_eq!(keys.key_index(5.0), Some(index), "{interval}");
        assert_eq!(keys.key_from_time(5.0), keys.key(index), "{interval}");
    }
    // 同じ時刻のキーが続くときは、最後のもの。
    let same = set(
        AnimTimes::Keys(vec![0.0, 1.0, 1.0, 2.0]),
        vec![0.0, 4.0, 8.0, 0.0],
    );
    assert_eq!(same.key_from_time(0.5), Some(AnimKey::Linear(2.0)));
    assert_eq!(same.key_from_time(1.0), Some(AnimKey::Linear(8.0)));

    // キーの時刻を渡すと、丸めの誤差があっても、そのキーになる。
    for interval in [0.1, 0.3, 0.7, 1.0 / 30.0, 1.0 / 3.0] {
        let keys = AnimKeySet {
            target: AnimTarget::Other,
            times: AnimTimes::Unit {
                start: 0.5,
                unit: interval,
            },
            keys: AnimKeys::Linear(vec![0.0; 1000]),
        };
        for index in 0..1000 {
            let time = keys.time(index).unwrap();
            assert_eq!(keys.key_index(time), Some(index), "{interval}");
            if index > 0 {
                assert_eq!(keys.key_index(time.next_down()), Some(index - 1));
            }
        }
    }
}

#[test]
fn キーセットにモデル全体での番号を付ける() {
    let keys = |value: f32| key_set(AnimTarget::TranslateX, AnimKeys::Linear(vec![value]));
    let mut model = build(
        vec![frame("a", None), frame("b", None)],
        vec![
            anim_set(vec![
                anim(0, vec![keys(0.0), keys(1.0)]),
                anim(1, Vec::new()),
                anim(1, vec![keys(2.0)]),
                anim(0, Vec::new()),
            ]),
            anim_set(Vec::new()),
            anim_set(vec![anim(1, vec![keys(3.0), keys(4.0)])]),
        ],
    );
    let table = AnimKeySetTable::new(&model);
    assert_eq!(table.key_set_num(), 5);
    for index in 0..5 {
        let key_set = table.key_set(&model, index).unwrap();
        assert_eq!(key_set.key(0), Some(AnimKey::Linear(index as f32)));
    }
    for index in [5, usize::MAX] {
        assert!(table.key_set(&model, index).is_none());
    }
    for ((anim_index, target), first) in [
        ((0, 0), 0),
        ((0, 1), 2),
        ((0, 2), 2),
        ((0, 3), 3),
        ((2, 0), 3),
    ] {
        assert_eq!(table.first_key_set(anim_index, target), first);
    }
    let empty = AnimKeySetTable::new(&build(vec![frame("", None)], Vec::new()));
    assert_eq!(empty.key_set_num(), 0);
    assert!(empty.key_set(&model, 0).is_none());
    model.set_anim_name(2, "走る".to_owned());
    let names: Vec<_> = model.anim_sets().iter().map(|set| &set.name).collect();
    assert_eq!(names, ["", "", "走る"]);
}

/// 全ての値が初期値と違うフレーム。
fn posed() -> SourceFrame {
    SourceFrame {
        translate: f(1.0, 2.0, 3.0),
        rotate: f(0.3, 0.5, 0.7),
        scale: f(2.0, 3.0, 4.0),
        ..Default::default()
    }
}

/// 拡大、X、Y、Zの順の回転、平行移動をする行列。
fn transform(scale: VectorD, [x, y, z]: [f64; 3], translate: VectorD) -> MatrixD {
    let rotation = MatrixD::rotation_x(x) * MatrixD::rotation_y(y) * MatrixD::rotation_z(z);
    MatrixD::scaling(scale) * rotation * MatrixD::translation(translate)
}

#[test]
fn 動かさない値は初期状態のままにする() {
    let base_angles = [0.3_f32, 0.5, 0.7].map(f64::from);
    let base = |axis: usize, value: f64, mut values: [f64; 3]| {
        values[axis] = value;
        values
    };
    let to_v = |[x, y, z]: [f64; 3]| v(x, y, z);
    let one = |target| {
        // 1.25秒では、11。
        let keys = AnimKeys::Linear(vec![8.0, 10.0, 14.0]);
        local_matrix(
            posed(),
            anim_set(vec![anim(0, vec![key_set(target, keys)])]),
            1.25,
        )
    };
    let (scale, translate) = ([2.0, 3.0, 4.0], [1.0, 2.0, 3.0]);
    for (axis, target) in [
        AnimTarget::TranslateX,
        AnimTarget::TranslateY,
        AnimTarget::TranslateZ,
    ]
    .into_iter()
    .enumerate()
    {
        let expected = transform(to_v(scale), base_angles, to_v(base(axis, 11.0, translate)));
        assert_matrix(&one(target), &expected);
    }
    for (axis, target) in [AnimTarget::ScaleX, AnimTarget::ScaleY, AnimTarget::ScaleZ]
        .into_iter()
        .enumerate()
    {
        let expected = transform(to_v(base(axis, 11.0, scale)), base_angles, to_v(translate));
        assert_matrix(&one(target), &expected);
    }
    for (axis, target) in [
        AnimTarget::RotateX,
        AnimTarget::RotateY,
        AnimTarget::RotateZ,
    ]
    .into_iter()
    .enumerate()
    {
        let keys = AnimKeys::Linear(vec![0.0, 1.0, 1.4]);
        let set = anim_set(vec![anim(0, vec![key_set(target, keys)])]);
        let expected = transform(to_v(scale), base(axis, 1.1, base_angles), to_v(translate));
        assert_matrix(&local_matrix(posed(), set, 1.25), &expected);
    }
    // キーがないものと、値の種類と形式が合わないものは使わない。
    let initial = transform(to_v(scale), base_angles, to_v(translate));
    for (target, keys) in [
        (AnimTarget::Translate, AnimKeys::Vector(Vec::new())),
        (AnimTarget::Matrix, AnimKeys::Matrix4x4(Vec::new())),
        (AnimTarget::Rotate, AnimKeys::QuaternionX(Vec::new())),
        (AnimTarget::Translate, AnimKeys::Linear(vec![9.0])),
        (
            AnimTarget::TranslateX,
            AnimKeys::Vector(vec![f(9.0, 9.0, 9.0)]),
        ),
        (AnimTarget::Other, AnimKeys::Linear(vec![9.0])),
    ] {
        let set = anim_set(vec![anim(0, vec![key_set(target, keys)])]);
        assert_matrix(&local_matrix(posed(), set, 0.0), &initial);
    }
}

#[test]
fn 初期状態に足すアニメーションを再生する() {
    let vectors = |[x, y, z]: [f32; 3]| {
        // 0.5秒では、(x, y, z)。
        AnimKeys::Vector(vec![f(0.0, 0.0, 0.0), f(2.0 * x, 2.0 * y, 2.0 * z)])
    };
    let key_sets = vec![
        key_set(AnimTarget::Translate, vectors([10.0, 20.0, 30.0])),
        key_set(AnimTarget::Rotate, vectors([0.1, 0.2, 0.4])),
        key_set(AnimTarget::Scale, vectors([1.0, 2.0, 3.0])),
        // 同じ値を動かすキーが続けば、さらに足す。
        key_set(AnimTarget::TranslateY, AnimKeys::Linear(vec![100.0])),
        key_set(AnimTarget::RotateX, AnimKeys::Linear(vec![0.2])),
    ];
    let mut set = anim_set(vec![anim(0, key_sets)]);
    assert_matrix(
        &local_matrix(posed(), set.clone(), 0.5),
        &transform(v(1.0, 2.0, 3.0), [0.2, 0.2, 0.4], v(10.0, 100.0, 30.0)),
    );
    set.is_add = true;
    assert_matrix(
        &local_matrix(posed(), set, 0.5),
        &transform(v(3.0, 5.0, 7.0), [0.6, 0.7, 1.1], v(11.0, 122.0, 33.0)),
    );
}

const ORDERS: [(RotationOrder, [usize; 3]); 6] = [
    (RotationOrder::Xyz, [0, 1, 2]),
    (RotationOrder::Xzy, [0, 2, 1]),
    (RotationOrder::Yxz, [1, 0, 2]),
    (RotationOrder::Yzx, [1, 2, 0]),
    (RotationOrder::Zxy, [2, 0, 1]),
    (RotationOrder::Zyx, [2, 1, 0]),
];

/// `order`の番号の軸の順に、`angles`だけ回す。
fn rotate(order: [usize; 3], angles: [f64; 3]) -> MatrixD {
    let axis = |axis: usize| {
        [
            MatrixD::rotation_x,
            MatrixD::rotation_y,
            MatrixD::rotation_z,
        ][axis](angles[axis])
    };
    axis(order[0]) * axis(order[1]) * axis(order[2])
}

#[test]
fn 記録した順序で固定の回転と一緒に回す() {
    let rotate_keys = AnimKeys::Vector(vec![f(0.4, 0.9, 1.3)]);
    let steep_keys = AnimKeys::Vector(vec![f(0.4, 0.9, 1.3), f(0.4, 0.9, 1.3 + 2.0)]);
    let angles = [0.4_f32, 0.9, 1.3].map(f64::from);
    let steep_angles = [0.4_f32, 0.9, 3.3].map(f64::from);
    for (rotate_order, order) in ORDERS {
        let turned = |keys, pre_rotate, post_rotate| {
            let target = SourceFrame {
                pre_rotate,
                post_rotate,
                // フレームの順序ではなく、アニメーションの順序を使う。
                rotate_order: RotationOrder::Xyz,
                ..Default::default()
            };
            let anim = Anim {
                rotate_order,
                ..anim(0, vec![key_set(AnimTarget::Rotate, keys)])
            };
            local_matrix(target, anim_set(vec![anim]), 0.25)
        };
        let rotation = rotate(order, angles);
        assert_matrix(&turned(rotate_keys.clone(), None, None), &rotation);
        let pre = rotate(order, [0.2, 0.6, 1.0].map(|a: f32| f64::from(a)));
        let post = rotate(order, [1.1, 0.3, 0.8].map(|a: f32| f64::from(a)));
        let (pre_angle, post_angle) = (Some(f(0.2, 0.6, 1.0)), Some(f(1.1, 0.3, 0.8)));
        assert_matrix(
            &turned(rotate_keys.clone(), pre_angle, None),
            &(rotation * pre),
        );
        assert_matrix(
            &turned(rotate_keys.clone(), None, post_angle),
            &(post.transpose() * rotation),
        );
        assert_matrix(
            &turned(rotate_keys.clone(), pre_angle, post_angle),
            &(post.transpose() * rotation * pre),
        );
        // 行列を補間するときは、固定の回転を掛けた後で、軸を直す。
        let steep = mix(rotation, rotate(order, steep_angles), 0.25);
        assert_matrix(
            &turned(steep_keys.clone(), pre_angle, post_angle),
            &orthonormalize(post.transpose() * steep * pre),
        );
    }
}

#[test]
fn クォータニオンは種類によって逆の向きに回す() {
    // 斜めの軸を中心に60度回すクォータニオン。長さは1でない。
    let axis = v(1.0, 2.0, 3.0).normalize().unwrap();
    let (sin, cos) = FRAC_PI_6.sin_cos();
    let quaternion = Quaternion::new(
        (2.0 * axis.x * sin) as f32,
        (2.0 * axis.y * sin) as f32,
        (2.0 * axis.z * sin) as f32,
        (2.0 * cos) as f32,
    );
    // ロドリゲスの回転公式。
    let turned = |point: VectorD, angle: f64| {
        point * angle.cos()
            + axis.cross(point) * angle.sin()
            + axis * (axis.dot(point) * (1.0 - angle.cos()))
    };
    let point = v(0.3, -0.8, 0.5);
    let matrix = |keys| {
        let target = SourceFrame {
            // クォータニオンのキーがあれば、各軸の回転は使わない。
            rotate: f(1.0, 1.0, 1.0),
            pre_rotate: Some(f(1.0, 0.0, 0.0)),
            post_rotate: Some(f(0.0, 1.0, 0.0)),
            ..Default::default()
        };
        let key_sets = vec![
            key_set(AnimTarget::Rotate, keys),
            key_set(AnimTarget::RotateX, AnimKeys::Linear(vec![1.5])),
        ];
        local_matrix(target, anim_set(vec![anim(0, key_sets)]), 0.0)
    };
    for (keys, angle) in [
        (AnimKeys::QuaternionVmd(vec![quaternion]), FRAC_PI_3),
        (AnimKeys::QuaternionX(vec![quaternion]), -FRAC_PI_3),
    ] {
        let actual = point.transform(&matrix(keys));
        assert!((actual - turned(point, angle)).size() < 1e-6);
    }
    let zero = Quaternion::new(0.0, 0.0, 0.0, 0.0);
    for keys in [
        AnimKeys::QuaternionVmd(vec![zero]),
        AnimKeys::QuaternionX(vec![zero]),
        AnimKeys::QuaternionVmd(vec![Quaternion::new(0.0, 0.0, 0.0, 1.0)]),
    ] {
        assert_matrix(&matrix(keys), &MatrixD::IDENTITY);
    }
}

#[test]
fn 大きく変わる角度は行列で補間する() {
    let at = |target, keys, is_matrix_linear_blend, rotate_order| {
        let set = AnimSet {
            is_matrix_linear_blend,
            ..anim_set(vec![Anim {
                rotate_order,
                ..anim(0, vec![key_set(target, keys)])
            }])
        };
        local_matrix(posed_rotation(), set, 0.25)
    };
    fn posed_rotation() -> SourceFrame {
        SourceFrame {
            rotate: f(0.3, 0.5, 0.0),
            ..Default::default()
        }
    }
    let quarter = std::f32::consts::FRAC_PI_2;
    let xyz = RotationOrder::Xyz;
    for sign in [1.0_f32, -1.0] {
        // 90度までは角度を補間する。
        let within = quarter * sign;
        let keys = AnimKeys::Linear(vec![0.0, within]);
        let expected = rotate([0, 1, 2], [0.3_f32.into(), 0.5, f64::from(within) / 4.0]);
        assert_matrix(
            &at(AnimTarget::RotateZ, keys.clone(), false, xyz),
            &expected,
        );
        // 指定すれば、いつでも行列を補間する。
        let axis = |angle| MatrixD::rotation_z(angle);
        let fixed = rotate([0, 1, 2], [0.3_f32.into(), 0.5, 0.0]);
        let blended = |next: f32| orthonormalize(fixed * mix(axis(0.0), axis(next.into()), 0.25));
        assert_matrix(&at(AnimTarget::RotateZ, keys, true, xyz), &blended(within));
        let over = (quarter + 0.001) * sign;
        let keys = AnimKeys::Linear(vec![0.0, over]);
        assert_matrix(&at(AnimTarget::RotateZ, keys, false, xyz), &blended(over));
    }

    // 軸ごとのキーは、軸ごとに補間してから、記録した順に掛ける。まとめたキーは、掛けた後で補間する。
    let (now, next) = ([0.2, 0.4, 0.1], [2.2, 0.9, -1.9]);
    let angles = |[x, y, z]: [f64; 3]| f(x as f32, y as f32, z as f32);
    for (rotate_order, order) in ORDERS {
        let vector = AnimKeys::Vector(vec![angles(now), angles(next)]);
        assert_matrix(
            &at(AnimTarget::Rotate, vector, false, rotate_order),
            &orthonormalize(mix(rotate(order, now), rotate(order, next), 0.25)),
        );
        let key_sets = [
            AnimTarget::RotateX,
            AnimTarget::RotateY,
            AnimTarget::RotateZ,
        ]
        .into_iter()
        .enumerate()
        .map(|(axis, target)| {
            let keys = vec![now[axis] as f32, next[axis] as f32];
            key_set(target, AnimKeys::Linear(keys))
        });
        let anim = Anim {
            rotate_order,
            ..anim(0, key_sets.collect())
        };
        let axes = [0, 1, 2].map(|axis| {
            let only = |angles: [f64; 3]| {
                let mut one = [0.0; 3];
                one[axis] = angles[axis];
                rotate([0, 1, 2], one)
            };
            mix(only(now), only(next), 0.25)
        });
        assert_matrix(
            &local_matrix(posed_rotation(), anim_set(vec![anim]), 0.25),
            &orthonormalize(axes[order[0]] * axes[order[1]] * axes[order[2]]),
        );
    }
}

#[test]
fn 行列の補間を指定するとクォータニオンも行列で補間する() {
    let at = |keys, is_matrix_linear_blend| {
        let set = AnimSet {
            is_matrix_linear_blend,
            ..anim_set(vec![anim(0, vec![key_set(AnimTarget::Rotate, keys)])])
        };
        local_matrix(frame("", None), set, 0.25)
    };
    let keys = vec![turn_z(0.0), turn_z(2.0 * FRAC_PI_3)];
    let spherical = MatrixD::rotation_z(FRAC_PI_6);
    let blended = |angle| mix(MatrixD::IDENTITY, MatrixD::rotation_z(angle), 0.25);
    assert_matrix(
        &at(AnimKeys::QuaternionVmd(keys.clone()), false),
        &spherical,
    );
    // 原典は、VMDファイルの向きなら、指定しても球面線形補間をする。
    assert_matrix(&at(AnimKeys::QuaternionVmd(keys.clone()), true), &spherical);
    assert_matrix(
        &at(AnimKeys::QuaternionX(keys.clone()), false),
        &spherical.transpose(),
    );
    assert_matrix(
        &at(AnimKeys::QuaternionX(keys), true),
        &orthonormalize(blended(-2.0 * FRAC_PI_3)),
    );
    // 半回転のちょうど中間では軸が消えるので、近い方のキーにする。
    let half = vec![turn_z(0.0), Quaternion::new(1.0, 0.0, 0.0, 0.0)];
    let set = AnimSet {
        is_matrix_linear_blend: true,
        ..anim_set(vec![anim(
            0,
            vec![key_set(AnimTarget::Rotate, AnimKeys::QuaternionX(half))],
        )])
    };
    for (time, angle) in [(0.25, 0.0), (0.5, PI), (0.75, PI)] {
        let actual = local_matrix(frame("", None), set.clone(), time);
        assert_matrix(&actual, &MatrixD::rotation_x(angle));
    }
}

#[test]
fn 行列のキーをそのまま使う() {
    let skewed = |x: f32| {
        Matrix::new([
            [2.0, 1.0, 0.0, 0.0],
            [0.0, 3.0, 0.5, 0.0],
            [0.0, 0.0, 4.0, 0.0],
            [x, 6.0, 7.0, 1.0],
        ])
    };
    for is_matrix_linear_blend in [false, true] {
        let keys = AnimKeys::Matrix4x4(vec![skewed(0.0), skewed(8.0)]);
        // 行列のキーがあれば、ほかの値は使わない。
        let key_sets = vec![
            key_set(AnimTarget::Matrix, keys),
            key_set(AnimTarget::TranslateX, AnimKeys::Linear(vec![100.0])),
        ];
        let set = AnimSet {
            is_matrix_linear_blend,
            ..anim_set(vec![anim(0, key_sets)])
        };
        assert_matrix(&local_matrix(posed(), set, 0.25), &skewed(2.0).into());
    }
}

/// 時刻によらない値を持つアニメーション1つずつを、`rates`の合成率で合成した行列。
fn blend(target: SourceFrame, sets: &[(f32, Vec<(AnimTarget, AnimKeys)>)]) -> MatrixD {
    let anim_sets = sets
        .iter()
        .map(|(_, keys)| {
            let key_sets = keys.iter().cloned();
            anim_set(vec![anim(
                0,
                key_sets
                    .map(|(target, keys)| key_set(target, keys))
                    .collect(),
            )])
        })
        .collect();
    let model = build(vec![target], anim_sets);
    let playbacks: Vec<_> = (sets.iter().enumerate())
        .map(|(index, &(rate, _))| {
            let mut playback = play(&model, index, 0.0);
            playback.set_blend_rate(rate);
            playback
        })
        .collect();
    let anims: Vec<_> = playbacks
        .iter()
        .map(|playback| (playback, &model))
        .collect();
    model.anim_local_matrices(&anims)[0]
}

#[test]
fn 合成率に応じて姿勢を混ぜる() {
    let keys = |translate: Vector, scale: Vector, angle: f64| {
        vec![
            (AnimTarget::Translate, AnimKeys::Vector(vec![translate])),
            (AnimTarget::Scale, AnimKeys::Vector(vec![scale])),
            (
                AnimTarget::Rotate,
                AnimKeys::Vector(vec![f(0.0, 0.0, angle as f32)]),
            ),
        ]
    };
    let a = keys(f(10.0, 0.0, 4.0), f(2.0, 1.0, 5.0), 0.0);
    let b = keys(f(0.0, 20.0, 8.0), f(4.0, 3.0, 9.0), FRAC_PI_2);
    let target = SourceFrame {
        translate: f(100.0, 200.0, 300.0),
        scale: f(10.0, 11.0, 12.0),
        ..Default::default()
    };
    let turned = |angle, scale, translate| transform(scale, [0.0, 0.0, angle], translate);

    // 合計が1なら、加重平均になる。
    assert_matrix(
        &blend(target.clone(), &[(0.5, a.clone()), (0.5, b.clone())]),
        &turned(FRAC_PI_4, v(3.0, 2.0, 7.0), v(5.0, 10.0, 6.0)),
    );
    // cos = 0.75、sin = 0.25の向き。
    assert_matrix(
        &blend(target.clone(), &[(0.75, a.clone()), (0.25, b.clone())]),
        &turned(0.25_f64.atan2(0.75), v(2.5, 1.5, 6.0), v(7.5, 5.0, 5.0)),
    );
    // 足りない分は、初期状態になる。
    assert_matrix(
        &blend(target.clone(), &[(0.25, b.clone())]),
        &turned(
            0.25_f64.atan2(0.75),
            v(8.5, 9.0, 11.25),
            v(75.0, 155.0, 227.0),
        ),
    );
    // 1を超えると、初期状態との差をすべて足す。
    assert_matrix(
        &blend(target.clone(), &[(1.0, a.clone()), (1.0, b.clone())]),
        &turned(FRAC_PI_2, v(-4.0, -7.0, 2.0), v(-90.0, -180.0, -288.0)),
    );
    // 合成率が0のものは使わない。
    assert_matrix(
        &blend(target.clone(), &[(0.0, a.clone()), (1.0, b.clone())]),
        &turned(FRAC_PI_2, v(4.0, 3.0, 9.0), v(0.0, 20.0, 8.0)),
    );
    let initial = turned(0.0, v(10.0, 11.0, 12.0), v(100.0, 200.0, 300.0));
    assert_matrix(&blend(target.clone(), &[(0.0, a)]), &initial);
    assert_matrix(&blend(target, &[]), &initial);
}

#[test]
fn 斜めの回転を混ぜて軸を直す() {
    let (a, b) = ([0.4, -0.7, 0.2], [-0.3, 0.5, 1.2]);
    let angles = |[x, y, z]: [f64; 3]| {
        let keys = AnimKeys::Vector(vec![f(x as f32, y as f32, z as f32)]);
        vec![(AnimTarget::Rotate, keys)]
    };
    let target = SourceFrame {
        rotate: f(0.1, 0.2, 0.3),
        ..Default::default()
    };
    let order = [0, 1, 2];
    let sum =
        rotate(order, [0.1, 0.2, 0.3]) * 0.25 + rotate(order, a) * 0.25 + rotate(order, b) * 0.5;
    assert_matrix(
        &blend(target, &[(0.25, angles(a)), (0.5, angles(b))]),
        &orthonormalize(sum),
    );
}

#[test]
fn 打ち消し合う回転は最も強いものにする() {
    let [none, half] = [(0.0, 1.0), (1.0, 0.0)].map(|(x, w)| {
        let keys = AnimKeys::QuaternionVmd(vec![Quaternion::new(x, 0.0, 0.0, w)]);
        vec![(AnimTarget::Rotate, keys)]
    });
    // X軸の半回転を半分ずつ混ぜると、Y軸とZ軸の向きが消える。強さは0.25、0.5、0.25。
    let rates = [(0.25, none.clone()), (0.5, half), (0.25, none)];
    for sets in [[0, 1, 2], [0, 2, 1], [1, 0, 2]] {
        let sets = sets.map(|index| rates[index].clone());
        assert_matrix(&blend(frame("", None), &sets), &MatrixD::rotation_x(PI));
    }
    // 残りの0.5は、初期状態の強さになる。
    let quarter = (0.25, rates[1].1.clone());
    assert_matrix(
        &blend(frame("", None), &[quarter.clone(), quarter]),
        &MatrixD::IDENTITY,
    );
}

#[test]
fn 行列のキーも回転と拡大に分けて混ぜる() {
    // Z軸を中心に90度回し、軸ごとに違う大きさにする。
    let matrix = MatrixD::scaling(v(3.0, 5.0, 7.0))
        * MatrixD::rotation_z(FRAC_PI_2)
        * MatrixD::translation(v(8.0, 0.0, 0.0));
    let blended = |matrix: MatrixD| {
        let keys = AnimKeys::Matrix4x4(vec![matrix.to_f32()]);
        blend(frame("", None), &[(0.5, vec![(AnimTarget::Matrix, keys)])])
    };
    assert_matrix(
        &blended(matrix),
        &transform(v(2.0, 3.0, 4.0), [0.0, 0.0, FRAC_PI_4], v(4.0, 0.0, 0.0)),
    );
    // 裏返す行列は、X軸を負の拡大率にする。
    assert_matrix(
        &blended(MatrixD::scaling(v(-3.0, 1.0, 1.0))),
        &MatrixD::scaling(v(-1.0, 1.0, 1.0)),
    );
    // つぶれて向きが分からなければ、初期状態の向きにする。
    assert_matrix(
        &blended(MatrixD::scaling(v(3.0, 0.0, 1.0))),
        &MatrixD::scaling(v(2.0, 0.5, 1.0)),
    );
}

/// フレームごとに、対応するアニメーションが動かすX座標を返す。動かさなければ`None`。
fn matched(target: &ModelData, source: &ModelData, name_check: bool) -> Vec<Option<f64>> {
    let playback = AnimPlayback::new(target, source, 0, name_check);
    let mut cache = AnimPoseCache::default();
    (target.frames().iter().enumerate())
        .map(|(index, frame)| {
            let pose = playback.pose(source, index, frame, &mut cache)?;
            Some(pose.local_matrix().m[3][0])
        })
        .collect()
}

/// `frames`の、`skipped`以外の各フレームのX座標を、番号に100を足した値にするアニメーションを持つモデル。
fn numbered(frames: Vec<SourceFrame>, skipped: &[usize]) -> ModelData {
    let anims = (0..frames.len())
        .filter(|index| !skipped.contains(index))
        .map(|index| hold(index, f(100.0 + index as f32, 0.0, 0.0)))
        .collect();
    build(frames, vec![anim_set(anims)])
}

#[test]
fn 別のモデルのフレームと対応させる() {
    let target = build(
        vec![
            frame("root", None),
            frame("arm", Some(0)),
            frame("hand", Some(1)),
            frame("leg", Some(0)),
            frame("leg", Some(0)),
            frame("ROOT", None),
            frame("arm", Some(5)),
        ],
        Vec::new(),
    );
    let source = numbered(
        vec![
            frame("root", None),
            frame("leg", Some(0)),
            frame("foot", Some(1)),
            frame("arm", Some(0)),
            frame("hand", Some(3)),
            frame("arm", Some(0)),
        ],
        &[],
    );
    // 同じ名前のものが複数あれば最初のもの。親が対応しなければ、子も対応しない。
    assert_eq!(
        matched(&target, &source, true),
        [
            Some(100.0),
            Some(103.0),
            Some(104.0),
            Some(101.0),
            Some(101.0),
            None,
            None
        ]
    );
    // 名前を確かめないなら、同じ親の中での順番で対応する。
    assert_eq!(
        matched(&target, &source, false),
        [
            Some(100.0),
            Some(101.0),
            Some(102.0),
            Some(103.0),
            Some(105.0),
            None,
            None
        ]
    );
    // アニメーションが動かさないフレームの子も動く。
    let source = numbered(vec![frame("root", None), frame("arm", Some(0))], &[0]);
    let mut expected = vec![None; 7];
    expected[1] = Some(101.0);
    assert_eq!(matched(&target, &source, true), expected);

    // 同じフレームを動かすものが複数あれば、最後のもの。
    let anims = vec![hold(0, f(1.0, 0.0, 0.0)), hold(0, f(2.0, 0.0, 0.0))];
    let model = build(vec![frame("a", None)], vec![anim_set(anims)]);
    assert_eq!(matched(&model, &model, false), [Some(2.0)]);
}

#[test]
fn 深い階層のモデルにも取り付ける() {
    let num = 20_000;
    let frames: Vec<_> = (0..num)
        .map(|index: usize| frame("a", index.checked_sub(1)))
        .collect();
    let model = build(
        frames,
        vec![anim_set(vec![hold(num - 1, f(3.0, 0.0, 0.0))])],
    );
    for name_check in [false, true] {
        assert_eq!(matched(&model, &model, name_check)[num - 1], Some(3.0));
    }
}

/// 0番の子が1番と3番、1番の子が2番のモデル。X座標が時間の10倍になる。
fn moving() -> ModelData {
    let frames = [None, Some(0), Some(1), Some(0)].map(|parent| frame("", parent));
    let anims = (0..4).map(|index| {
        let keys = AnimKeys::Linear(vec![0.0, 100.0]);
        let times = AnimTimes::Keys(vec![0.0, 10.0]);
        let mut key_set = key_set(AnimTarget::TranslateX, keys);
        key_set.times = times;
        anim(index, vec![key_set])
    });
    build(frames.to_vec(), vec![anim_set(anims.collect())])
}

/// 合成した行列の、フレームごとのX座標。
fn xs(model: &ModelData, playback: &AnimPlayback) -> Vec<f64> {
    (model.anim_local_matrices(&[(playback, model)]).iter())
        .map(|matrix| matrix.m[3][0])
        .collect()
}

#[test]
fn 時間を全体とフレームに設定する() {
    let model = moving();
    let mut playback = AnimPlayback::new(&model, &model, 0, false);
    assert_eq!(playback.anim_index(), 0);
    assert_eq!(playback.max_time(), 10.0);
    assert_eq!(playback.time(), 0.0);
    assert_eq!(playback.blend_rate(), 1.0);
    assert!(playback.use_shape);
    for (time, expected) in [(2.5, 2.5), (-1.0, 0.0), (10.5, 10.0), (10.0, 10.0)] {
        playback.set_time(time);
        assert_eq!(playback.time(), expected);
        assert_eq!(xs(&model, &playback), [10.0 * f64::from(expected); 4]);
    }
    playback.set_time(4.0);
    playback.set_frame_time(&model, 1, Some(2.0), false);
    assert_eq!(xs(&model, &playback), [40.0, 20.0, 40.0, 40.0]);
    playback.set_frame_time(&model, 1, Some(3.0), true);
    assert_eq!(xs(&model, &playback), [40.0, 30.0, 30.0, 40.0]);
    // 1つだけの姿勢も、フレームの時間を使う。
    for (index, x) in [(0, 40.0), (1, 30.0), (2, 30.0)] {
        let pose = pose(&model, &playback, index).unwrap();
        assert_eq!(pose.local_matrix().m[3][0], x);
    }
    // 全体の時間を変えても、フレームの時間は変わらない。
    playback.set_time(5.0);
    assert_eq!(xs(&model, &playback), [50.0, 30.0, 30.0, 50.0]);
    let times: Vec<_> = (0..4).map(|frame| playback.frame_time(frame)).collect();
    assert_eq!(times, [5.0, 3.0, 3.0, 5.0]);
    playback.set_frame_time(&model, 1, None, false);
    assert_eq!(xs(&model, &playback), [50.0, 50.0, 30.0, 50.0]);
    for (time, expected) in [(-1.0, 0.0), (11.0, 10.0)] {
        playback.set_frame_time(&model, 3, Some(time), true);
        assert_eq!(playback.frame_time(3), expected);
    }
}

#[test]
fn 合成率を全体とフレームに設定する() {
    let model = moving();
    let mut playback = play(&model, 0, 10.0);
    playback.set_blend_rate(0.5);
    assert_eq!(xs(&model, &playback), [50.0; 4]);
    playback.set_frame_blend_rate(&model, 1, 0.25, false);
    assert_eq!(xs(&model, &playback), [50.0, 25.0, 50.0, 50.0]);
    // 自分の値が変わらなくても、子孫に設定する。
    playback.set_frame_blend_rate(&model, 1, 0.25, true);
    assert_eq!(xs(&model, &playback), [50.0, 25.0, 25.0, 50.0]);
    let rates: Vec<_> = (0..4)
        .map(|frame| playback.frame_blend_rate(frame))
        .collect();
    assert_eq!(rates, [0.5, 0.25, 0.25, 0.5]);
    assert_eq!(playback.blend_rate(), 0.5);
    playback.set_blend_rate(0.75);
    assert_eq!(xs(&model, &playback), [75.0; 4]);
}

/// シェイプの強さを、時刻0で0、時刻1で`rates`にするアニメーション。
fn shape_anim(frame: usize, rates: &[(usize, f32)]) -> Anim {
    let keys = rates
        .iter()
        .map(|&(shape, rate)| key_set(AnimTarget::Shape(shape), AnimKeys::Linear(vec![0.0, rate])));
    anim(frame, keys.collect())
}

fn setting(rate: f32, rate_type: ShapeRateType) -> ShapeRate {
    ShapeRate { rate, rate_type }
}

#[test]
fn シェイプの強さを合わせる() {
    let target = build(
        vec![
            with_shapes(frame("face", None), &["a", "b", "c"]),
            with_shapes(frame("hand", Some(0)), &["b", "x"]),
        ],
        Vec::new(),
    );
    let source = build(
        vec![
            with_shapes(frame("face", None), &["b", "z", "a"]),
            with_shapes(frame("hand", Some(0)), &["x", "b", "c"]),
        ],
        vec![anim_set(vec![
            shape_anim(0, &[(0, 1.0), (1, 2.0), (2, 4.0)]),
            shape_anim(1, &[(0, 8.0), (1, 16.0), (2, 32.0)]),
        ])],
    );
    let none = [ShapeRate::default(); 5];
    let mut named = AnimPlayback::new(&target, &source, 0, true);
    named.set_time(0.5);
    let mut ordered = AnimPlayback::new(&target, &source, 0, false);
    ordered.set_time(0.5);
    let rates = |settings: &[ShapeRate], playbacks: &[&AnimPlayback]| {
        let anims: Vec<_> = playbacks
            .iter()
            .map(|&playback| (playback, &source))
            .collect();
        shape_apply_rates(&target, settings, &anims)
    };
    assert_eq!(rates(&none, &[]), [0.0; 5]);
    // 名前は、対応するフレームの中で探す。
    assert_eq!(rates(&none, &[&named]), [2.0, 0.5, 0.0, 8.0, 4.0]);
    // 順番で対応させるとき、数を超えたものは使わない。
    assert_eq!(rates(&none, &[&ordered]), [0.5, 1.0, 2.0, 4.0, 8.0]);

    let settings = [
        setting(0.25, ShapeRateType::Add),
        setting(0.25, ShapeRateType::Overwrite),
        setting(-3.0, ShapeRateType::Add),
        setting(0.0, ShapeRateType::Overwrite),
        setting(0.0, ShapeRateType::Add),
    ];
    assert_eq!(rates(&settings, &[&named]), [2.25, 0.25, -3.0, 0.0, 4.0]);
    named.set_blend_rate(0.5);
    ordered.set_frame_blend_rate(&target, 1, 0.0, false);
    assert_eq!(
        rates(&none, &[&named, &ordered]),
        [1.5, 1.25, 2.0, 4.0, 2.0]
    );
    named.use_shape = false;
    assert_eq!(rates(&none, &[&named, &ordered]), [0.5, 1.0, 2.0, 0.0, 0.0]);
    ordered.set_frame_time(&target, 0, Some(1.0), false);
    assert_eq!(rates(&none, &[&ordered]), [1.0, 2.0, 4.0, 0.0, 0.0]);
}

#[test]
fn 同じシェイプを動かすキーは最後のものを使う() {
    let model = build(
        vec![with_shapes(frame("", None), &["a", "b"])],
        vec![anim_set(vec![shape_anim(
            0,
            &[(0, 1.0), (1, 5.0), (0, 3.0)],
        )])],
    );
    let playback = play(&model, 0, 1.0);
    let rates = shape_apply_rates(&model, &[ShapeRate::default(); 2], &[(&playback, &model)]);
    assert_eq!(rates, [3.0, 5.0]);
}

#[test]
fn 強さに応じて頂点を動かす() {
    let model = build(
        vec![
            with_shapes(frame("", None), &["a", "b"]),
            with_shapes(frame("", None), &["c"]),
        ],
        Vec::new(),
    );
    assert!(model.shape_offsets(&[]).is_empty());
    assert!(model.shape_offsets(&[0.0, -1.0, f64::NAN]).is_empty());
    // 強さが0.0000001より小さければ使わない。
    assert!(model.shape_offsets(&[0.000_000_09, 0.0, 0.0]).is_empty());
    assert_eq!(model.shape_offsets(&[0.000_000_11, 0.0, 0.0]).len(), 1);

    let offsets = model.shape_offsets(&[0.5, 2.0, 0.0]);
    assert_eq!(offsets.keys().collect::<Vec<_>>(), [&0]);
    // シェイプのない頂点は動かない。頂点の順は、位置で確かめる。
    for (vertex, offset) in model.meshes()[0].vertices.iter().zip(&offsets[&0]) {
        let position = model.frames()[0].positions[vertex.position as usize].position;
        let rate = match [position.x, position.y] {
            [0.0, 0.0] => 0.5,
            [0.0, 1.0] => 2.0,
            _ => 0.0,
        };
        assert_eq!(offset.position, v(1.0, 2.0, 4.0) * rate);
        assert_eq!(offset.normal, v(0.5, 0.25, 0.125) * rate);
    }

    // 同じ頂点を動かすシェイプの変化は、足す。
    let mut source = with_shapes(frame("", None), &["a", "b"]);
    source.meshes[0].shapes[1].vertices[0].position_index = 0;
    let model = build(vec![source], Vec::new());
    let offsets = model.shape_offsets(&[0.5, 0.25]);
    let sum = offsets[&0].iter().map(|offset| offset.position.x);
    assert_near(sum.sum(), 0.75);
}

#[test]
fn 値の変わらないキーは次のキーまで同じ値を使う() {
    let flat = || AnimKeys::Flat(vec![2.0, 5.0, 9.0]);
    assert_eq!(flat().key_type(), AnimKeyType::Flat);
    let keys = AnimKeySet {
        target: AnimTarget::TranslateX,
        times: AnimTimes::Keys(vec![0.0, 1.0, 3.0]),
        keys: flat(),
    };
    let key = |value| Some(AnimKey::Flat(value));
    assert_eq!([keys.key(1), keys.key(3)], [key(5.0), None]);
    for (time, index, value) in [
        (-1.0, 0, 2.0),
        (0.0, 0, 2.0),
        (0.9, 0, 2.0),
        (1.0, 1, 5.0),
        (2.9, 1, 5.0),
        (3.0, 2, 9.0),
        (9.0, 2, 9.0),
    ] {
        assert_eq!(keys.key_index(time), Some(index), "{time}");
        assert_eq!(keys.key_from_time(time), key(value), "{time}");
    }
    // 再生でも、同じ値を使う。
    let set = anim_set(vec![anim(
        0,
        vec![keys, key_set(AnimTarget::Shape(0), flat())],
    )]);
    let model = build(vec![with_shapes(frame("", None), &["a"])], vec![set]);
    let playback = play(&model, 0, 1.5);
    let anims = [(&playback, &model)];
    assert_eq!(model.anim_local_matrices(&anims)[0].m[3][0], 5.0);
    let rates = shape_apply_rates(&model, &[ShapeRate::default()], &anims);
    assert_eq!(rates, [5.0]);
}

#[test]
fn 壊れた時刻でも値はキーの範囲に収まる() {
    let nan = f32::NAN;
    for times in [
        [0.0, 2.0, -1.0, 5.0],
        [0.0, nan, 1.0, 2.0],
        [nan; 4],
        [f32::NEG_INFINITY, 0.0, 1.0, f32::INFINITY],
        [3.0, 2.0, 1.0, 0.0],
        [0.0, f32::MAX, f32::INFINITY, nan],
    ] {
        let keys = AnimKeySet {
            target: AnimTarget::Other,
            times: AnimTimes::Keys(times.to_vec()),
            keys: AnimKeys::Linear(vec![1.0, 4.0, 2.0, 3.0]),
        };
        for time in [f32::MIN, -1.0, 0.0, 0.5, 1.5, 3.0, 9.0, f32::MAX] {
            let Some(AnimKey::Linear(value)) = keys.key_from_time(time) else {
                panic!("種類が違う");
            };
            assert!((1.0..=4.0).contains(&value), "{times:?} {time} {value}");
        }
    }
}

#[test]
fn どの軸のクォータニオンも一定の速さで補間する() {
    let turn = |axis: usize, angle: f64| {
        let mut values = [0.0; 4];
        values[axis] = (angle / 2.0).sin() as f32;
        values[3] = (angle / 2.0).cos() as f32;
        let [x, y, z, w] = values;
        Quaternion::new(x, y, z, w)
    };
    let at = |now, next, time| {
        let keys = key_set(AnimTarget::Rotate, AnimKeys::QuaternionVmd(vec![now, next]));
        let Some(AnimKey::Quaternion(value)) = keys.key_from_time(time) else {
            panic!("種類が違う");
        };
        [value.x, value.y, value.z, value.w].map(f64::from)
    };
    let assert_same = |actual: [f64; 4], expected: Quaternion| {
        let expected = [expected.x, expected.y, expected.z, expected.w];
        for (actual, expected) in actual.into_iter().zip(expected) {
            assert_near(actual, expected.into());
        }
    };
    for axis in 0..3 {
        assert_same(at(turn(axis, 0.3), turn(axis, 1.5), 0.25), turn(axis, 0.6));
    }
    // 向きがちょうど同じときと、長さが1をわずかに超えるときは、割り算ができない。
    let same = Quaternion::new(0.0, 0.0, 0.0, 1.0);
    assert_same(at(same, same, 0.5), same);
    let long = Quaternion::new(0.6001, 0.0, 0.0, 0.8001);
    assert_same(at(long, long, 0.5), long);
}

#[test]
fn フレームごとの初期状態と回転の設定を使う() {
    // 0番は大きく変わる回転、1番は小さく変わる回転を、違う順序で記録する。
    let first = Anim {
        rotate_order: RotationOrder::Zyx,
        ..anim(
            0,
            vec![key_set(
                AnimTarget::Rotate,
                AnimKeys::Vector(vec![f(0.0, 0.0, 0.0), f(3.0, 0.5, 0.0)]),
            )],
        )
    };
    let angle = std::f32::consts::FRAC_PI_4;
    let second = anim(
        1,
        vec![key_set(
            AnimTarget::Rotate,
            AnimKeys::Vector(vec![f(0.0, 0.0, 0.0), f(angle, angle, 0.0)]),
        )],
    );
    let moved = SourceFrame {
        translate: f(1.0, 2.0, 3.0),
        scale: f(2.0, 3.0, 4.0),
        pre_rotate: Some(f(0.2, 0.6, 1.0)),
        ..frame("b", Some(0))
    };
    let model = build(
        vec![frame("a", None), moved],
        vec![anim_set(vec![first, second])],
    );
    let playback = play(&model, 0, 0.5);
    let matrices = model.anim_local_matrices(&[(&playback, &model)]);
    let zyx = [2, 1, 0];
    assert_matrix(
        &matrices[0],
        &orthonormalize(mix(MatrixD::IDENTITY, rotate(zyx, [3.0, 0.5, 0.0]), 0.5)),
    );
    let xyz = [0, 1, 2];
    let half = f64::from(angle) / 2.0;
    let pre = rotate(xyz, [0.2, 0.6, 1.0].map(|a: f32| f64::from(a)));
    assert_matrix(
        &matrices[1],
        &(MatrixD::scaling(v(2.0, 3.0, 4.0))
            * rotate(xyz, [half, half, 0.0])
            * pre
            * MatrixD::translation(v(1.0, 2.0, 3.0))),
    );
}

#[test]
fn 反対の向きを同じ割合で混ぜたら片方の向きにする() {
    let half = std::f32::consts::PI;
    let quarter = std::f32::consts::FRAC_PI_2;
    let vector = |axis: usize, angle: f32| {
        let mut angles = [0.0; 3];
        angles[axis] = angle;
        let [x, y, z] = angles;
        f(x, y, z)
    };
    let targets = [
        AnimTarget::RotateX,
        AnimTarget::RotateY,
        AnimTarget::RotateZ,
    ];
    let at = |target, sets, time| local_matrix(target, anim_set(vec![anim(0, sets)]), time);
    // 軸によって、消える列が違う。
    for (axis, target) in targets.into_iter().enumerate() {
        let turned = |angle: f32| {
            let mut angles = [0.0; 3];
            angles[axis] = angle.into();
            rotate([0, 1, 2], angles)
        };
        for (now, next) in [(-quarter, quarter), (0.0, half), (half, 0.0)] {
            // キーの間では、時刻が近い方のキー。ちょうど中間では、次のキー。
            let keys = key_set(target, AnimKeys::Linear(vec![now, next]));
            let vectors = AnimKeys::Vector(vec![vector(axis, now), vector(axis, next)]);
            for keys in [keys, key_set(AnimTarget::Rotate, vectors)] {
                let actual = at(frame("", None), vec![keys.clone()], 0.5);
                assert_matrix(&actual, &turned(next));
                // 固定の回転は、選んだキーの回転に掛ける。
                let fixed = SourceFrame {
                    pre_rotate: Some(f(0.2, 0.6, 1.0)),
                    ..Default::default()
                };
                let pre = rotate([0, 1, 2], [0.2, 0.6, 1.0].map(|a: f32| f64::from(a)));
                assert_matrix(&at(fixed, vec![keys], 0.5), &(turned(next) * pre));
            }

            // 合成では、最も強いもの。強さが同じなら、どちらか。
            let sets = [now, next].map(|angle| {
                let keys = AnimKeys::Linear(vec![angle]);
                (0.5, vec![(target, keys)])
            });
            let actual = blend(frame("", None), &sets);
            let near = |angle: f32| {
                let expected = turned(angle);
                let mut pairs = (actual.m.as_flattened().iter()).zip(expected.m.as_flattened());
                pairs.all(|(a, e)| (a - e).abs() < 1e-6)
            };
            assert!(near(now) || near(next), "{now} {next} {actual:?}");
        }
        // ちょうど反対でなければ、中間の向きが決まる。
        let almost = half - 0.001;
        let keys = key_set(target, AnimKeys::Linear(vec![0.0, almost]));
        assert_matrix(&at(frame("", None), vec![keys], 0.5), &turned(almost / 2.0));
    }
}

#[test]
fn 裏返す行列とつぶれた行列でも向きを保って混ぜる() {
    let rotation = MatrixD::rotation_y(0.5_f32.into()) * MatrixD::rotation_z(1.0_f32.into());
    let blended = |scale| {
        let target = SourceFrame {
            rotate: f(0.0, 0.5, 1.0),
            ..Default::default()
        };
        let matrix = MatrixD::scaling(scale) * rotation;
        let keys = AnimKeys::Matrix4x4(vec![matrix.to_f32()]);
        blend(target, &[(0.5, vec![(AnimTarget::Matrix, keys)])])
    };
    assert_matrix(
        &blended(v(-3.0, 1.0, 1.0)),
        &(MatrixD::scaling(v(-1.0, 1.0, 1.0)) * rotation),
    );
    assert_matrix(
        &blended(v(3.0, 0.0, 1.0)),
        &(MatrixD::scaling(v(2.0, 0.5, 1.0)) * rotation),
    );
}

#[test]
fn 同じ名前のものが多くても対応を調べられる() {
    // 名前が同じフレームは、どれも最初のものに対応する。対応したフレームごとに子を写すと、数GBになる。
    const NUM: usize = 20_000;
    let children = (0..NUM).map(|_| frame("a", Some(0)));
    let tops = (0..NUM).map(|_| frame("a", None));
    let frames: Vec<_> = [frame("a", None)]
        .into_iter()
        .chain(children)
        .chain(tops)
        .collect();
    let model = build(
        frames,
        vec![anim_set(vec![
            hold(0, f(1.0, 0.0, 0.0)),
            hold(1, f(2.0, 0.0, 0.0)),
            hold(2, f(3.0, 0.0, 0.0)),
            hold(NUM + 1, f(4.0, 0.0, 0.0)),
        ])],
    );
    let named = matched(&model, &model, true);
    assert_eq!(named[0], Some(1.0));
    assert!(named[1..=NUM].iter().all(|&x| x == Some(2.0)));
    assert!(named[NUM + 1..].iter().all(|&x| x == Some(1.0)));
    let ordered = matched(&model, &model, false);
    assert_eq!(ordered[..4], [Some(1.0), Some(2.0), Some(3.0), None]);
    assert_eq!(ordered[NUM..NUM + 3], [None, Some(4.0), None]);
}

#[test]
fn 同じシェイプを動かすキーが多くても取り付けられる() {
    // フレームとキーの組み合わせごとに番号を持つと、数GBになる。
    const FRAMES: usize = 1_000;
    const KEYS: usize = 100_000;
    let frames = (0..FRAMES).map(|_| with_shapes(frame("", None), &["a", "a"]));
    let rates: Vec<_> = (0..KEYS).map(|index| (0, index as f32)).collect();
    let mut set = shape_anim(0, &rates);
    // 値のないキーと、強さに使えない形式のキーは、最後にあっても使わない。
    set.key_sets.extend([
        key_set(AnimTarget::Shape(0), AnimKeys::Linear(Vec::new())),
        key_set(
            AnimTarget::Shape(0),
            AnimKeys::Vector(vec![f(1.0, 1.0, 1.0)]),
        ),
    ]);
    let model = build(frames.collect(), vec![anim_set(vec![set])]);
    let mut playback = AnimPlayback::new(&model, &model, 0, true);
    playback.set_time(1.0);
    let settings = vec![ShapeRate::default(); FRAMES * 2];
    let rates = shape_apply_rates(&model, &settings, &[(&playback, &model)]);
    // 名前が同じシェイプは、最初のものだけを動かす。
    let last = (KEYS - 1) as f64;
    assert!(rates.chunks(2).all(|pair| pair == [last, 0.0]));
}

#[test]
fn 複数のキーが1つのフレームを動かす() {
    let linear = |target, value| key_set(target, AnimKeys::Linear(vec![value]));
    let moved = |sets: Vec<AnimKeySet>| {
        let set = anim_set(vec![anim(0, sets)]);
        local_matrix(frame("", None), set, 0.0)
    };
    // 使えないキーがあっても、後のキーを使う。
    let actual = moved(vec![
        key_set(AnimTarget::TranslateX, AnimKeys::Linear(Vec::new())),
        linear(AnimTarget::Other, 9.0),
        linear(AnimTarget::TranslateY, 2.0),
    ]);
    assert_matrix(&actual, &MatrixD::translation(v(0.0, 2.0, 0.0)));

    // 行列のキーは、ほかのキーより優先する。クォータニオンのキーは、角度のキーより優先する。
    let quaternion = || {
        key_set(
            AnimTarget::Rotate,
            AnimKeys::QuaternionVmd(vec![turn_z(1.0)]),
        )
    };
    let matrix = MatrixD::translation(v(7.0, 8.0, 9.0));
    let matrix_keys = key_set(
        AnimTarget::Matrix,
        AnimKeys::Matrix4x4(vec![matrix.to_f32()]),
    );
    let angle = linear(AnimTarget::RotateX, 0.5);
    for reversed in [false, true] {
        let mut sets = vec![quaternion(), angle.clone()];
        let mut with_matrix = vec![matrix_keys.clone(), quaternion()];
        if reversed {
            sets.reverse();
            with_matrix.reverse();
        }
        assert_matrix(&moved(sets), &MatrixD::rotation_z(1.0));
        assert_matrix(&moved(with_matrix), &matrix);
    }

    // 同じ値を動かすキーが複数あれば、最後のもの。
    let vector = key_set(
        AnimTarget::Rotate,
        AnimKeys::Vector(vec![f(0.25, 0.5, 0.0)]),
    );
    assert_matrix(
        &moved(vec![angle.clone(), vector.clone()]),
        &rotate([0, 1, 2], [0.25, 0.5, 0.0]),
    );
    assert_matrix(
        &moved(vec![vector, angle]),
        &rotate([0, 1, 2], [0.5, 0.5, 0.0]),
    );
}

#[test]
fn 一つだけの姿勢も合成率に応じて混ぜる() {
    let target = SourceFrame {
        translate: f(10.0, 0.0, 0.0),
        ..Default::default()
    };
    // 初期状態の10に、差の-6を掛けて足す。
    for (rate, x) in [(2.0, -2.0), (0.5, 7.0), (-1.0, 16.0)] {
        let keys = AnimKeys::Linear(vec![4.0]);
        let actual = blend(
            target.clone(),
            &[(rate, vec![(AnimTarget::TranslateX, keys)])],
        );
        assert_matrix(&actual, &MatrixD::translation(v(x, 0.0, 0.0)));
    }
}

#[test]
fn 時間の範囲はアニメーション全体の時間で決まる() {
    let mut set = anim_set(vec![hold(0, f(1.0, 0.0, 0.0))]);
    set.max_time = 3.0;
    let model = build(vec![frame("", None)], vec![set]);
    let playback = play(&model, 0, 5.0);
    assert_eq!([playback.max_time(), playback.time()], [3.0, 3.0]);
}

#[test]
fn 負の時刻から始まるキーの番号を求める() {
    for interval in [0.1, 0.3, 0.7, 1.0 / 3.0] {
        let keys = AnimKeySet {
            target: AnimTarget::Other,
            times: AnimTimes::Unit {
                start: -100.0,
                unit: interval,
            },
            keys: AnimKeys::Linear(vec![0.0; 1000]),
        };
        for index in 1..1000 {
            let time = keys.time(index).unwrap();
            assert_eq!(keys.key_index(time), Some(index), "{interval}");
            assert_eq!(keys.key_index(time.next_down()), Some(index - 1));
        }
        assert_eq!(keys.key_index(f32::MAX), Some(999));
        assert_eq!(keys.key_index(f32::MIN), Some(0));
    }
}

#[test]
fn 同じ動きに多くのフレームが対応しても姿勢を計算できる() {
    // フレームごとにすべてのキーを調べると、フレームとキーの数を掛けた時間がかかる。
    const FRAMES: usize = 10_000;
    const KEYS: usize = 200_000;
    let frames = (0..FRAMES).map(|index| SourceFrame {
        translate: f(index as f32, 0.0, 0.0),
        ..frame("a", None)
    });
    let sets = (0..KEYS).map(|_| {
        let keys = AnimKeys::Linear(vec![0.0, 0.5]);
        key_set(AnimTarget::TranslateX, keys)
    });
    let set = AnimSet {
        is_add: true,
        ..anim_set(vec![anim(0, sets.collect())])
    };
    let model = build(frames.collect(), vec![set]);
    let mut playback = AnimPlayback::new(&model, &model, 0, true);
    playback.set_time(1.0);
    // 初期状態、時間、合成率は、フレームごとに違う。
    playback.set_frame_time(&model, 1, Some(0.5), false);
    playback.set_frame_blend_rate(&model, 2, 0.5, false);
    playback.set_frame_time(&model, 3, Some(0.25), false);
    let locals = model.anim_local_matrices(&[(&playback, &model)]);
    let sum = KEYS as f64 / 2.0;
    let added = |index| match index {
        1 | 2 => sum / 2.0,
        3 => sum / 4.0,
        _ => sum,
    };
    for (index, local) in locals.iter().enumerate() {
        assert_near(local.m[3][0], index as f64 + added(index));
    }
}

#[test]
fn まとめたキーが軸ごとのキーに代わる() {
    let (now, next) = ([0.0, 0.5, 0.0], [2.0, 1.0, 0.0]);
    let to_key = |[x, y, z]: [f64; 3]| f(x as f32, y as f32, z as f32);
    let sets = vec![
        key_set(AnimTarget::RotateX, AnimKeys::Linear(vec![9.0])),
        key_set(
            AnimTarget::Rotate,
            AnimKeys::Vector(vec![to_key(now), to_key(next)]),
        ),
    ];
    let actual = local_matrix(frame("", None), anim_set(vec![anim(0, sets)]), 0.25);
    // 軸ごとではなく、掛けた後の行列を補間する。
    let order = [0, 1, 2];
    let expected = orthonormalize(mix(rotate(order, now), rotate(order, next), 0.25));
    assert_matrix(&actual, &expected);
}

#[test]
fn 回転の補間の方法はほかの値のキーで変わらない() {
    let order = [0, 1, 2];
    let (now, next) = ([0.0, 0.5, 0.0], [2.0, 1.0, 0.0]);
    let move_x = key_set(AnimTarget::TranslateX, AnimKeys::Linear(vec![3.0]));
    let moved = key_set(
        AnimTarget::Translate,
        AnimKeys::Vector(vec![f(3.0, 0.0, 0.0)]),
    );
    let vector = AnimKeys::Vector(vec![f(0.0, 0.5, 0.0), f(2.0, 1.0, 0.0)]);
    let at = |sets| local_matrix(frame("", None), anim_set(vec![anim(0, sets)]), 0.25);
    let translation = MatrixD::translation(v(3.0, 0.0, 0.0));
    let blended = orthonormalize(mix(rotate(order, now), rotate(order, next), 0.25));
    assert_matrix(
        &at(vec![key_set(AnimTarget::Rotate, vector), move_x]),
        &(blended * translation),
    );
    let axis = |index: usize| {
        let only = |angles: [f64; 3]| {
            let mut one = [0.0; 3];
            one[index] = angles[index];
            rotate(order, one)
        };
        mix(only(now), only(next), 0.25)
    };
    assert_matrix(
        &at(vec![
            key_set(AnimTarget::RotateX, AnimKeys::Linear(vec![0.0, 2.0])),
            key_set(AnimTarget::RotateY, AnimKeys::Linear(vec![0.5, 1.0])),
            moved,
        ]),
        &(orthonormalize(axis(0) * axis(1)) * translation),
    );
}

#[test]
fn 足す角度があってもちょうど90度までは角度を補間する() {
    let first = [0.21, 0.21 + 1.235];
    let quarter = std::f32::consts::FRAC_PI_2;
    let sets = [first, [0.0, quarter]].map(|keys| {
        let keys = AnimKeys::Linear(keys.to_vec());
        key_set(AnimTarget::RotateX, keys)
    });
    let set = AnimSet {
        is_add: true,
        ..anim_set(vec![anim(0, sets.to_vec())])
    };
    let [now, next] = first.map(f64::from);
    for time in [0.1_f32, 0.2, 0.3, 0.4, 0.7] {
        let rate = f64::from(time);
        let angle = now + (next - now) * rate + f64::from(quarter) * rate;
        assert_matrix(
            &local_matrix(frame("", None), set.clone(), time),
            &MatrixD::rotation_x(angle),
        );
    }
}

#[test]
fn 合成率が0のものは行列のゆがみも変えない() {
    let mut matrix = Matrix::IDENTITY;
    matrix.m[1] = [0.5, 1.0, 0.0, 0.0];
    let actual = blend(
        frame("", None),
        &[
            (
                1.0,
                vec![(AnimTarget::Matrix, AnimKeys::Matrix4x4(vec![matrix]))],
            ),
            (
                0.0,
                vec![(AnimTarget::TranslateX, AnimKeys::Linear(vec![9.0]))],
            ),
        ],
    );
    assert_matrix(&actual, &matrix.into());
}

#[test]
fn 長い名前のシェイプを多くのキーが動かしても取り付けられる() {
    // キーごとに名前を調べると、キーの数と名前の長さを掛けた時間がかかる。
    const KEYS: usize = 100_000;
    let name = "a".repeat(5_000_000);
    let names = [&*name; 2];
    let frames = vec![with_shapes(frame("", None), &names)];
    let rates: Vec<_> = (0..KEYS).map(|index| (index % 2, index as f32)).collect();
    let model = build(frames, vec![anim_set(vec![shape_anim(0, &rates)])]);
    let mut playback = AnimPlayback::new(&model, &model, 0, true);
    playback.set_time(1.0);
    let rates = shape_apply_rates(&model, &[ShapeRate::default(); 2], &[(&playback, &model)]);
    assert_eq!(rates, [(KEYS - 1) as f64, 0.0]);
}

#[test]
fn 同じ名前のシェイプを動かすキーは最後のものを使う() {
    const NUM: usize = 20;
    for last in 0..NUM {
        // `last`番目のシェイプを動かすキーを、最後に置く。
        let rates: Vec<_> = (1..=NUM)
            .map(|index| ((last + index) % NUM, index as f32))
            .collect();
        let frames = vec![frame("", None), with_shapes(frame("b", None), &["a"; NUM])];
        let model = build(frames, vec![anim_set(vec![shape_anim(1, &rates)])]);
        let mut playback = AnimPlayback::new(&model, &model, 0, true);
        playback.set_time(1.0);
        let settings = [ShapeRate::default(); NUM];
        let rates = shape_apply_rates(&model, &settings, &[(&playback, &model)]);
        let mut expected = [0.0; NUM];
        expected[0] = NUM as f64;
        assert_eq!(rates, expected);
    }
}

#[test]
fn 足すアニメーションの大きく変わる角度を行列で補間する() {
    let at = |rotate: Vector, key_set: AnimKeySet, time| {
        let target = SourceFrame {
            rotate,
            ..Default::default()
        };
        let set = AnimSet {
            is_add: true,
            ..anim_set(vec![anim(0, vec![key_set])])
        };
        local_matrix(target, set, time)
    };
    let order = [0, 1, 2];
    let [x, y, z] = [0.3_f32, 0.4, 0.5].map(f64::from);
    let initial = f(0.3, 0.4, 0.5);
    // 初期状態の角度を足した2つの回転を、補間する。
    let vectors = AnimKeys::Vector(vec![f(0.0, 0.0, 0.0), f(2.0, 0.0, 0.0)]);
    let expected = mix(
        rotate(order, [x, y, z]),
        rotate(order, [x + 2.0, y, z]),
        0.25,
    );
    assert_matrix(
        &at(initial, key_set(AnimTarget::Rotate, vectors), 0.25),
        &orthonormalize(expected),
    );
    let linear = |angle| key_set(AnimTarget::RotateX, AnimKeys::Linear(vec![0.0, angle]));
    let turned = MatrixD::rotation_x;
    let expected =
        mix(turned(x), turned(x + 2.0), 0.25) * MatrixD::rotation_y(y) * MatrixD::rotation_z(z);
    assert_matrix(&at(initial, linear(2.0), 0.25), &orthonormalize(expected));
    // 反対の向きになるときに選ぶキーにも、初期状態の角度を足す。
    let actual = at(f(0.7, 0.0, 0.0), linear(std::f32::consts::PI), 0.5);
    assert_matrix(&actual, &turned(f64::from(0.7_f32) + PI));
}

#[test]
fn 反対の向きでは軸ごとに時刻が近い方のキーを選ぶ() {
    // X軸は半回転の中間、Y軸は4分の1の時刻。
    let half = std::f32::consts::PI;
    let slow = AnimKeySet {
        target: AnimTarget::RotateY,
        times: AnimTimes::Unit {
            start: 0.0,
            unit: 2.0,
        },
        keys: AnimKeys::Linear(vec![0.5, 1.0]),
    };
    let sets = vec![
        key_set(AnimTarget::RotateX, AnimKeys::Linear(vec![0.0, half])),
        slow,
    ];
    let set = anim_set(vec![anim(0, sets)]);
    let actual = local_matrix(frame("", None), set.clone(), 0.5);
    assert_matrix(&actual, &rotate([0, 1, 2], [PI, 0.5, 0.0]));
    // 足すアニメーションでは、選んだキーに初期状態の角度を足す。
    let target = SourceFrame {
        rotate: f(0.0, 0.25, 0.0),
        ..Default::default()
    };
    let set = AnimSet {
        is_add: true,
        ..set
    };
    let actual = local_matrix(target, set, 0.5);
    assert_matrix(&actual, &rotate([0, 1, 2], [PI, 0.75, 0.0]));
}

#[test]
fn 大きなモデルでも番号を1つずつ調べられる() {
    // 1つ調べるたびに全体を計算すると、数の2乗の時間がかかる。
    const NUM: usize = 50_000;
    let frames = (0..NUM)
        .map(|index| match index {
            0 => with_shapes(frame("", None), &[""; NUM]),
            _ => frame("", None),
        })
        .collect();
    let moves = (0..NUM).map(|index| {
        let keys = AnimKeys::Linear(vec![index as f32]);
        anim(index, vec![key_set(AnimTarget::TranslateX, keys)])
    });
    // 1番のアニメーションは、0番のフレームだけを、多くのキーで動かす。
    let shapes = (0..NUM).map(|shape| {
        let keys = AnimKeys::Linear(vec![shape as f32]);
        key_set(AnimTarget::Shape(shape), keys)
    });
    let sets = vec![
        anim_set(moves.collect()),
        anim_set(vec![anim(0, shapes.collect())]),
    ];
    let model = build(frames, sets);

    let table = AnimKeySetTable::new(&model);
    for index in 0..NUM {
        assert_eq!(table.first_key_set(0, index), index);
        let key_set = table.key_set(&model, index).unwrap();
        assert_eq!(key_set.key(0), Some(AnimKey::Linear(index as f32)));
    }

    // 名前で対応させると、どのフレームも0番の動きに対応する。
    let named = AnimPlayback::new(&model, &model, 1, true);
    let mut cache = AnimPoseCache::default();
    for (index, frame) in model.frames().iter().enumerate() {
        assert!(named.pose(&model, index, frame, &mut cache).is_some());
    }
    let ordered = AnimPlayback::new(&model, &model, 1, false);
    for shape in 0..NUM {
        let rate = model.shape_apply_rate(shape, ShapeRate::default(), &[(&ordered, &model)]);
        assert_eq!(rate, shape as f64);
    }
}

#[test]
fn 次のキーの不正な値と行列の最後の列を使わない() {
    let infinity = f32::INFINITY;
    let sets = vec![key_set(
        AnimTarget::TranslateX,
        AnimKeys::Linear(vec![2.0, infinity]),
    )];
    let actual = local_matrix(frame("", None), anim_set(vec![anim(0, sets)]), 0.0);
    assert_matrix(&actual, &MatrixD::translation(v(2.0, 0.0, 0.0)));

    let mut matrix = Matrix::IDENTITY;
    matrix.m[3] = [3.0, 4.0, 5.0, 0.5];
    matrix.m[0][3] = 7.0;
    let next = Matrix {
        m: [[infinity; 4]; 4],
    };
    let sets = vec![key_set(
        AnimTarget::Matrix,
        AnimKeys::Matrix4x4(vec![matrix, next]),
    )];
    let actual = local_matrix(frame("", None), anim_set(vec![anim(0, sets)]), 0.0);
    assert_matrix(&actual, &MatrixD::translation(v(3.0, 4.0, 5.0)));
}
