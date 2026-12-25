//! VMDでPMXのモデルを動かす処理の試験です。付与と、IKの角度の制限を計算します。
//!
//! 入力は、PMXとVMDの仕様から`common`の道具で組み立てます。期待値は、仕様と、手で計算できる姿勢から決めます。

#[path = "common/mmd.rs"]
mod mmd;
#[path = "common/pmx.rs"]
mod pmx;

use std::f64::consts::{FRAC_PI_2, PI};

use dxrust_core::math::{MatrixD, Quaternion, QuaternionD, Vector, VectorD};
use dxrust_model::*;
use mmd::{Vmd, VmdBone};
use pmx::{MorphData, Pmx, PmxAppend, PmxBone, PmxIk, PmxLink, PmxMaterial, PmxMorph, PmxVertex};

const X: usize = 0;
const Y: usize = 1;
const Z: usize = 2;

const UNLIMITED: f32 = 100.0;

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn unit(axis: usize) -> VectorD {
    let [x, y, z] = [X, Y, Z].map(|other| if other == axis { 1.0 } else { 0.0 });
    VectorD::new(x, y, z)
}

/// 軸の番号と角度の回転を、順に行うクォータニオン。
fn turns(parts: &[(usize, f64)]) -> QuaternionD {
    (parts.iter()).fold(QuaternionD::IDENTITY, |rotation, &(axis, angle)| {
        let (sin, cos) = (angle / 2.0).sin_cos();
        let VectorD { x, y, z } = unit(axis) * sin;
        QuaternionD::new(x, y, z, cos) * rotation
    })
}

fn apply(rotation: QuaternionD, point: VectorD) -> VectorD {
    let point = QuaternionD::new(point.x, point.y, point.z, 0.0);
    let QuaternionD { x, y, z, .. } = rotation * point * rotation.conjugate();
    VectorD::new(x, y, z)
}

fn bone(name: &'static str, parent: i32, position: Vector) -> PmxBone {
    PmxBone {
        names: [name, ""],
        parent,
        position,
        ..Default::default()
    }
}

/// 0コマ目のキーで、`name`のボーンを動かして回す。
fn key(name: &'static str, position: Vector, parts: &[(usize, f64)]) -> VmdBone {
    let QuaternionD { x, y, z, w } = turns(parts);
    VmdBone {
        name,
        position,
        rotation: [x, y, z, w].map(|value| value as f32),
        ..Default::default()
    }
}

fn rotated(name: &'static str, axis: usize, angle: f64) -> VmdBone {
    key(name, Vector::default(), &[(axis, angle)])
}

fn moved(name: &'static str, position: Vector) -> VmdBone {
    key(name, position, &[])
}

fn try_load(
    pmx: &Pmx,
    bones: Vec<VmdBone>,
    options: &LoadModelOptions,
) -> Result<ModelData, ModelError> {
    let vmd = Vmd {
        bones,
        ..Default::default()
    };
    let motion = VmdMotion {
        file_image: vmd.bytes(),
        is_loop: false,
        ..Default::default()
    };
    load_pmx(&pmx.bytes(), "", &[motion], options)
}

#[track_caller]
fn load(pmx: &Pmx, bones: Vec<VmdBone>) -> ModelData {
    try_load(pmx, bones, &LoadModelOptions::default()).unwrap()
}

fn frame(model: &ModelData, name: &str) -> usize {
    (model.frames().iter())
        .position(|frame| frame.name == name)
        .unwrap()
}

/// `name`のフレームの、`target`のキー。
fn keys<'a>(model: &'a ModelData, name: &str, target: AnimTarget) -> Option<&'a AnimKeys> {
    let frame = frame(model, name);
    (model.anim_sets()[0].anims.iter())
        .filter(|anim| anim.frame == frame)
        .flat_map(|anim| &anim.key_sets)
        .find(|set| set.target == target)
        .map(|set| &set.keys)
}

/// `name`のフレームの、最初の回転のキー。
fn rotation(model: &ModelData, name: &str) -> Quaternion {
    match keys(model, name, AnimTarget::Rotate) {
        Some(AnimKeys::QuaternionVmd(keys)) => keys[0],
        keys => panic!("{name} {keys:?}"),
    }
}

/// 0コマ目での、`name`のフレームの位置。
fn position(model: &ModelData, name: &str) -> VectorD {
    let playback = AnimPlayback::new(model, model, 0, false);
    let locals = model.anim_local_matrices(&[(&playback, model)]);
    let matrices = model.frame_matrices(
        |frame| FrameMatrix::Local(locals[frame]),
        &MatrixD::IDENTITY,
    );
    let [x, y, z, _] = matrices[frame(model, name)].m[3];
    VectorD::new(x, y, z)
}

#[track_caller]
fn assert_rotation(actual: Quaternion, parts: &[(usize, f64)]) {
    let expected = turns(parts);
    let Quaternion { x, y, z, w } = actual;
    let actual = [x, y, z, w].map(f64::from);
    let expected = [expected.x, expected.y, expected.z, expected.w];
    let distance = |sign: f64| {
        (actual.iter().zip(expected))
            .map(|(actual, expected)| (actual * sign - expected).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    // 符号が逆のクォータニオンは、同じ回転を表す。
    let distance = distance(1.0).min(distance(-1.0));
    assert!(distance < 1e-6, "{actual:?} {expected:?}");
}

#[track_caller]
fn assert_position(actual: VectorD, expected: Vector, tolerance: f64) {
    let distance = (actual - VectorD::from(expected)).size();
    assert!(distance < tolerance, "{actual:?} {expected:?}");
}

fn append(source: i32, ratio: f32) -> PmxAppend {
    PmxAppend {
        source,
        ratio,
        rotates: true,
        translates: false,
    }
}

/// 「元」と、変形を加える「先」と、「先」の子の「子」。
fn append_model(append: PmxAppend) -> Pmx {
    Pmx {
        bones: vec![
            bone("元", -1, f(5.0, 6.0, 7.0)),
            PmxBone {
                append: Some(append),
                ..bone("先", -1, f(1.0, 2.0, 3.0))
            },
            bone("子", 1, f(2.0, 2.0, 3.0)),
        ],
        ..Default::default()
    }
}

#[test]
fn 元のボーンの回転を率の分だけ加える() {
    for axis in [X, Y, Z] {
        // 負の率では、逆に回す。1を超える率では、大きく回す。
        for (ratio, expected) in [
            (0.25, 0.3),
            (0.5, 0.6),
            (1.0, 1.2),
            (2.0, 2.4),
            (-0.5, -0.6),
            (-2.0, -2.4),
            (2.5, 3.0),
            (0.0, 0.0),
        ] {
            let pmx = append_model(append(0, ratio));
            let model = load(&pmx, vec![rotated("元", axis, 1.2)]);
            assert_rotation(rotation(&model, "先"), &[(axis, expected)]);
            assert_rotation(rotation(&model, "元"), &[(axis, 1.2)]);
            assert_eq!(keys(&model, "先", AnimTarget::Translate), None);
        }
    }
    let model = load(
        &append_model(append(0, 0.5)),
        vec![rotated("元", Z, FRAC_PI_2 * 2.0 / 3.0 * 2.0)],
    );
    // 子の位置は、先から(1, 0, 0)を60度回した所。
    let (sin, cos) = (PI / 3.0).sin_cos();
    assert_position(
        position(&model, "子"),
        f(1.0 + cos as f32, 2.0 + sin as f32, 3.0),
        1e-5,
    );
}

#[test]
fn 付与した回転の後に自身の回転をする() {
    let model = load(
        &append_model(append(0, 0.5)),
        vec![rotated("元", Z, 1.0), rotated("先", X, 0.75)],
    );
    assert_rotation(rotation(&model, "先"), &[(Z, 0.5), (X, 0.75)]);
}

#[test]
fn 半周以下の向きで回転の率を掛ける() {
    // 270度は、逆向きの90度と同じ。符号が逆のクォータニオンでも、結果は同じ。
    for angle in [PI * 1.5, -FRAC_PI_2, PI * 3.5] {
        let model = load(&append_model(append(0, 0.5)), vec![rotated("元", Y, angle)]);
        assert_rotation(rotation(&model, "先"), &[(Y, -PI / 4.0)]);
    }
}

#[test]
fn 元のボーンの移動を率の分だけ加える() {
    let pmx = append_model(PmxAppend {
        source: 0,
        ratio: 0.5,
        rotates: false,
        translates: true,
    });
    let bones = vec![
        key("元", f(1.0, -2.0, 4.0), &[(Z, 1.0)]),
        moved("先", f(10.0, 20.0, 30.0)),
    ];
    let model = load(&pmx, bones);
    // 元のボーンの初期位置は、加えない。
    assert_position(position(&model, "先"), f(11.5, 21.0, 35.0), 1e-5);
    // 回転は加えない。
    assert_eq!(
        keys(&model, "先", AnimTarget::Rotate).map(AnimKeys::len),
        Some(1)
    );
    assert_position(position(&model, "子"), f(12.5, 21.0, 35.0), 1e-5);
    assert_position(position(&model, "元"), f(6.0, 4.0, 11.0), 1e-5);

    // 回転だけの付与は、移動を加えない。
    let bones = || vec![key("元", f(1.0, -2.0, 4.0), &[(Z, FRAC_PI_2)])];
    let model = load(&append_model(append(0, 1.0)), bones());
    assert_position(position(&model, "先"), f(1.0, 2.0, 3.0), 1e-5);
    assert_position(position(&model, "子"), f(1.0, 3.0, 3.0), 1e-5);
    // 両方を加える。
    let model = load(
        &append_model(PmxAppend {
            translates: true,
            ..append(0, 1.0)
        }),
        bones(),
    );
    assert_position(position(&model, "先"), f(2.0, 0.0, 7.0), 1e-5);
    assert_position(position(&model, "子"), f(2.0, 1.0, 7.0), 1e-5);
}

#[test]
fn 付与の移動は親の座標で加える() {
    let mut pmx = append_model(PmxAppend {
        source: 0,
        ratio: 1.0,
        rotates: false,
        translates: true,
    });
    pmx.bones[1].parent = 3;
    pmx.bones.push(bone("親", -1, f(1.0, 0.0, 0.0)));
    let bones = vec![moved("元", f(1.0, 0.0, 0.0)), rotated("親", Z, FRAC_PI_2)];
    let model = load(&pmx, bones);
    // 親の座標で(0, 2, 3)から(1, 2, 3)に動き、90度回って(-2, 1, 3)になる。
    assert_position(position(&model, "先"), f(-1.0, 1.0, 3.0), 1e-5);
    // 変わらない回転は記録しない。
    assert_eq!(keys(&model, "先", AnimTarget::Rotate), None);
}

#[test]
fn コマごとの元の変形を加える() {
    let pmx = append_model(append(0, 0.5));
    let bones = vec![
        rotated("元", X, 0.0),
        VmdBone {
            frame: 10,
            ..rotated("元", X, 1.0)
        },
    ];
    let model = load(&pmx, bones);
    let Some(AnimKeys::QuaternionVmd(keys)) = keys(&model, "先", AnimTarget::Rotate) else {
        panic!();
    };
    assert_eq!(keys.len(), 11);
    for (index, &key) in keys.iter().enumerate() {
        assert_rotation(key, &[(X, index as f64 * 0.05)]);
    }
}

/// 鎖のようにつながる付与。「甲」の回転を「乙」に、「乙」を「丙」に、「丙」を「丁」に加える。
/// ボーンは、`order`の順に、`layers`の階層で並べる。
fn append_chain(order: [&'static str; 4], layers: [i32; 4], after_physics: [bool; 4]) -> Pmx {
    let names = ["甲", "乙", "丙", "丁"];
    let number = |name| order.iter().position(|&other| other == name).unwrap() as i32;
    let bones = order.map(|name| {
        let index = names.iter().position(|&other| other == name).unwrap();
        PmxBone {
            layer: layers[index],
            flags: 0x001e | u16::from(after_physics[index]) << 12,
            append: (index > 0).then(|| append(number(names[index - 1]), 0.5)),
            ..bone(name, -1, Vector::default())
        }
    });
    Pmx {
        bones: bones.to_vec(),
        ..Default::default()
    }
}

#[test]
fn 付与を階層とボーンの番号の順に計算する() {
    let forward = ["甲", "乙", "丙", "丁"];
    let backward = ["丁", "丙", "乙", "甲"];
    let none = [false; 4];
    for (order, layers, after_physics, expected) in [
        (forward, [0; 4], none, [0.8, 0.4, 0.2]),
        // 先に計算するボーンには、元のボーンに加わる前の回転を加える。
        (backward, [0; 4], none, [0.8, 0.0, 0.0]),
        (backward, [0, 1, 2, 3], none, [0.8, 0.4, 0.2]),
        (backward, [0, -3, -2, 7], none, [0.8, 0.4, 0.2]),
        (forward, [0, 2, 1, 0], none, [0.8, 0.0, 0.0]),
        // 物理演算の後のボーンは、階層によらず後になる。
        (forward, [0, 0, 0, -5], none, [0.8, 0.4, 0.0]),
        (
            forward,
            [0, 0, 0, -5],
            [false, false, false, true],
            [0.8, 0.4, 0.2],
        ),
        (
            forward,
            [0; 4],
            [false, true, false, false],
            [0.8, 0.0, 0.0],
        ),
    ] {
        let pmx = append_chain(order, layers, after_physics);
        let model = load(&pmx, vec![rotated("甲", Y, 1.6)]);
        for (name, expected) in ["乙", "丙", "丁"].into_iter().zip(expected) {
            assert_rotation(rotation(&model, name), &[(Y, expected)]);
        }
    }
}

#[test]
fn 途中のボーン自身の回転も次の付与に加える() {
    let pmx = append_chain(["甲", "乙", "丙", "丁"], [0; 4], [false; 4]);
    let model = load(&pmx, vec![rotated("甲", Y, 0.8), rotated("乙", Y, 0.2)]);
    assert_rotation(rotation(&model, "乙"), &[(Y, 0.6)]);
    assert_rotation(rotation(&model, "丙"), &[(Y, 0.3)]);
}

#[test]
fn 使えない付与を省く() {
    let both = |source, ratio| PmxAppend {
        translates: true,
        ..append(source, ratio)
    };
    for append in [
        // 元がないもの、元が自身のもの。
        both(-1, 1.0),
        both(1, 1.0),
        both(0, f32::NAN),
        both(0, f32::INFINITY),
        both(0, f32::NEG_INFINITY),
    ] {
        let model = load(&append_model(append), vec![rotated("元", X, 1.0)]);
        assert_eq!(keys(&model, "先", AnimTarget::Rotate), None, "{append:?}");
        assert_eq!(keys(&model, "先", AnimTarget::Translate), None);
        assert_rotation(rotation(&model, "元"), &[(X, 1.0)]);
    }
}

#[test]
fn ikを省く設定では付与も省く() {
    let options = LoadModelOptions {
        ignore_ik: true,
        ..Default::default()
    };
    let bones = vec![rotated("元", X, 1.0), rotated("先", X, 0.5)];
    let model = try_load(&append_model(append(0, 1.0)), bones, &options).unwrap();
    assert_rotation(rotation(&model, "先"), &[(X, 0.5)]);
}

fn link(bone: i32) -> PmxLink {
    PmxLink { bone, limit: None }
}

fn limited(bone: i32, min: [f64; 3], max: [f64; 3]) -> PmxLink {
    PmxLink {
        bone,
        limit: Some([min, max].map(|[x, y, z]| VectorD::new(x, y, z).to_f32())),
    }
}

/// 原点の「関節」と、`tip`にある「先端」と、`goal`にある「目標」。
fn joint(tip: VectorD, goal: VectorD, iterations: i32, limit_angle: f32, link: PmxLink) -> Pmx {
    Pmx {
        bones: vec![
            bone("関節", -1, Vector::default()),
            bone("先端", 0, tip.to_f32()),
            PmxBone {
                ik: Some(PmxIk {
                    target: 1,
                    iterations,
                    limit_angle,
                    links: vec![link],
                }),
                ..bone("目標", -1, goal.to_f32())
            },
        ],
        ..Default::default()
    }
}

fn moving() -> Vec<VmdBone> {
    vec![moved("目標", Vector::default())]
}

/// `axis`に垂直な軸。
fn side(axis: usize) -> VectorD {
    unit((axis + 1) % 3)
}

#[test]
fn 一回に回す角度を鎖の順番と上限の積にする() {
    for (number, expected) in [(1, 0.2), (2, 0.4), (3, 0.6)] {
        let mut pmx = joint(side(Z), side(Z) * -1.0, 1, 0.2, link(0));
        // 使わない鎖で、番号をずらす。
        let ik = pmx.bones[2].ik.as_mut().unwrap();
        ik.links.splice(0..0, vec![link(2); number - 1]);
        // 目標への回転の向きを決める。
        pmx.bones[2].position = apply(turns(&[(Z, 2.0)]), side(Z)).to_f32();
        let model = load(&pmx, moving());
        assert_rotation(rotation(&model, "関節"), &[(Z, expected)]);
    }
}

/// `axis`だけを`min`から`max`まで回せる制限で、`angle`の方向の目標に向けた後の角度を確かめる。
#[track_caller]
fn check_single_axis(
    axis: usize,
    [min, max]: [f64; 2],
    angle: f64,
    iterations: i32,
    limit_angle: f32,
    expected: f64,
) {
    let mut limits = [[0.0; 3]; 2];
    limits[0][axis] = min;
    limits[1][axis] = max;
    let goal = apply(turns(&[(axis, angle)]), side(axis));
    let pmx = joint(
        side(axis),
        goal,
        iterations,
        limit_angle,
        limited(0, limits[0], limits[1]),
    );
    let model = load(&pmx, moving());
    assert_rotation(rotation(&model, "関節"), &[(axis, expected)]);
}

#[test]
fn 一つの軸だけを回す制限の範囲に収める() {
    for axis in [X, Y, Z] {
        // 1回だけなら、後半なので、範囲の端で止まる。
        for (range, angle, expected) in [
            ([-0.5, 1.0], 0.75, 0.75),
            ([-0.5, 1.0], -0.25, -0.25),
            ([-0.5, 1.0], 1.25, 1.0),
            ([-0.5, 1.0], -0.75, -0.5),
            ([0.5, 1.0], 0.25, 0.5),
            ([-1.0, -0.5], -0.25, -0.5),
            // 90度を超える範囲。
            ([-2.5, 2.0], 1.75, 1.75),
            ([-2.5, 2.0], 2.25, 2.0),
            ([-2.5, 2.0], -2.25, -2.25),
            ([-2.5, 2.0], -2.75, -2.5),
        ] {
            check_single_axis(axis, range, angle, 1, UNLIMITED, expected);
        }
    }
}

#[test]
fn 繰り返しの前半では範囲の外に出た角度を折り返す() {
    for axis in [X, Y, Z] {
        // 1回目は-0.2を0.8に折り返し、2回目はそこから0.2戻る。
        check_single_axis(axis, [0.3, 1.5], -1.0, 2, 0.2, 0.6);
        check_single_axis(axis, [-1.5, -0.3], 1.0, 2, 0.2, -0.6);
        // 後半の1回では、折り返さずに端の値にする。
        check_single_axis(axis, [0.3, 1.5], -1.0, 1, 0.2, 0.3);
        // 折り返した0.5が範囲を超えるので、端の0.3にして、2回目に0.1回す。
        check_single_axis(axis, [0.3, 0.45], 1.0, 2, 0.1, 0.4);
        check_single_axis(axis, [-0.45, -0.3], -1.0, 2, 0.1, -0.4);
        // 前半は2回まで。0.8から0.6、0.4、0.3になる。
        check_single_axis(axis, [0.3, 1.5], -1.0, 4, 0.2, 0.3);
        // 前半は3回のうち1回。0.8から0.6、0.4になる。
        check_single_axis(axis, [0.3, 1.5], -1.0, 3, 0.2, 0.4);
    }
}

#[test]
fn 前半は回せる軸だけで大きく曲げる() {
    // 目標が軸に垂直な平面から外れていても、前半は、目標までの角度をその軸だけで回す。
    for axis in [X, Y, Z] {
        let goal = apply(turns(&[(axis, 0.5), ((axis + 2) % 3, 0.5)]), side(axis));
        let mut max = [0.0; 3];
        max[axis] = 1.0;
        let limit = limited(0, max.map(|max| -max), max);
        let load = |iterations, recorded| {
            let pmx = joint(side(axis), goal, iterations, 0.125, limit.clone());
            let bones = vec![
                rotated("関節", axis, recorded),
                moved("目標", Vector::default()),
            ];
            let Quaternion { x, y, z, w } = rotation(&load(&pmx, bones), "関節");
            let mut parts = [x, y, z];
            let sin = std::mem::take(&mut parts[axis]);
            assert_eq!(parts, [0.0; 3]);
            2.0 * f64::from(sin).atan2(w.into())
        };
        // 後半は、目標までの最も短い回転をしてから、範囲に収めるので、上限まで曲がらない。
        assert!((0.05..0.12).contains(&load(1, 0.0)));
        // 2回のうち、前半の1回で上限まで曲げた後の結果は、そこから後半の1回だけをした結果と同じ。
        let expected = load(1, 0.125);
        assert!((load(2, 0.0) - expected).abs() < 1e-6);
    }
}

#[test]
fn 二つの軸を回せる制限では前半も最も短い回転をする() {
    for axis in [X, Y, Z] {
        for [min, max] in [[0.0, 0.5], [-0.5, 0.0]] {
            let other = (axis + 1) % 3;
            let mut limits = [[0.0; 3]; 2];
            limits[0][axis] = -1.0;
            limits[1][axis] = 1.0;
            limits[0][other] = min;
            limits[1][other] = max;
            let angle = (min + max) * 0.75;
            let goal = apply(turns(&[(other, angle)]), side(other));
            let limit = limited(0, limits[0], limits[1]);
            let model = load(&joint(side(other), goal, 2, UNLIMITED, limit), moving());
            assert_rotation(rotation(&model, "関節"), &[(other, angle)]);
        }
    }
}

#[test]
fn 三つの軸の角度をそれぞれの範囲に収める() {
    let wide = 2.0;
    // 90度より狭い軸を2番目にする。最初に当てはまるものを使う。
    for (order, limits) in [
        ([Z, X, Y], [0.5, 0.5, 0.5]),
        ([Z, X, Y], [0.5, wide, wide]),
        ([X, Y, Z], [wide, 0.5, 0.5]),
        ([X, Y, Z], [wide, 0.5, wide]),
        ([Y, Z, X], [wide, wide, 0.5]),
        ([Y, Z, X], [wide, wide, wide]),
    ] {
        for angles in [
            [0.7, 0.2, 0.9],
            [0.2, 0.9, 0.3],
            [-0.7, -0.9, -0.2],
            [0.3, -0.4, 0.4],
        ] {
            // 最初の2つの回転をしておき、残りの回転を、その軸に垂直な目標への回転で加える。
            let parts = [0, 1, 2].map(|index| (order[index], angles[index]));
            let recorded = turns(&parts[..2]);
            let direction = side(order[2]);
            let tip = apply(recorded.conjugate(), direction);
            let goal = apply(turns(&parts[2..]), direction);
            let limit = limited(0, limits.map(|limit: f64| -limit), limits);
            let pmx = joint(tip, goal, 1, UNLIMITED, limit);
            let bones = vec![
                key("関節", Vector::default(), &parts[..2]),
                moved("目標", Vector::default()),
            ];
            let model = load(&pmx, bones);
            let expected =
                parts.map(|(axis, angle)| (axis, angle.clamp(-limits[axis], limits[axis])));
            assert_rotation(rotation(&model, "関節"), &expected);
        }
    }
}

#[test]
fn 軸ごとに違う範囲と零を含まない範囲に収める() {
    let limit = limited(0, [0.1, -0.3, 0.2], [0.4, -0.2, 0.6]);
    let tip = side(Y);
    let goal = apply(turns(&[(Y, 0.5)]), tip);
    let model = load(&joint(tip, goal, 1, UNLIMITED, limit), moving());
    assert_rotation(rotation(&model, "関節"), &[(Z, 0.2), (X, 0.1), (Y, -0.2)]);
}

#[test]
fn 逆の範囲や非数の制限でも止まらない() {
    let tip = side(X);
    let goal = apply(turns(&[(X, 0.5)]), tip);
    for (min, max) in [
        ([1.0; 3], [-1.0; 3]),
        ([f64::NAN; 3], [f64::NAN; 3]),
        ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]),
        ([f64::NEG_INFINITY; 3], [f64::INFINITY; 3]),
    ] {
        for iterations in [1, 2, 10] {
            let pmx = joint(tip, goal, iterations, UNLIMITED, limited(0, min, max));
            let Quaternion { x, y, z, w } = rotation(&load(&pmx, moving()), "関節");
            let size = x * x + y * y + z * z + w * w;
            assert!((size - 1.0).abs() < 1e-5, "{min:?} {max:?}");
        }
    }
}

#[test]
fn ひざの制限がある脚で目標に届く() {
    // 仕様の例と同じ、ひざのX軸だけを後ろに曲げる制限。ひざは、名前では決まらない。
    let pmx = |axis: usize, sign: f64| {
        let at = |along: f64, front: f64| {
            let across = unit((axis + 2) % 3);
            (side(axis) * -along + across * front).to_f32()
        };
        let mut min = [0.0; 3];
        let mut max = [0.0; 3];
        min[axis] = if sign < 0.0 { -PI } else { 0.008 };
        max[axis] = if sign < 0.0 { -0.008 } else { PI };
        Pmx {
            bones: vec![
                bone("脚", -1, at(0.0, 0.0)),
                bone("継ぎ目", 0, at(5.0, 0.0)),
                bone("先端", 1, at(9.0, 0.0)),
                PmxBone {
                    ik: Some(PmxIk {
                        target: 2,
                        iterations: 40,
                        limit_angle: 2.0,
                        links: vec![limited(1, min, max), link(0)],
                    }),
                    ..bone("目標", -1, at(6.0, 2.0))
                },
            ],
            ..Default::default()
        }
    };
    for axis in [X, Y, Z] {
        for sign in [-1.0, 1.0] {
            let pmx = pmx(axis, sign);
            let model = load(&pmx, moving());
            assert_position(position(&model, "先端"), pmx.bones[3].position, 0.02);
            let Quaternion { x, y, z, w } = rotation(&model, "継ぎ目");
            let mut parts = [x, y, z];
            let bend = std::mem::take(&mut parts[axis]);
            assert!(parts.into_iter().all(|part| part.abs() < 1e-6), "{parts:?}");
            // 長さが5と4の2辺の間の距離が、40の平方根になる角度。
            let expected = PI - ((25.0 + 16.0 - 40.0) / 40.0_f64).acos();
            let angle = 2.0 * f64::from(bend * w.signum()).atan2(w.abs().into());
            assert!((angle - expected * sign).abs() < 0.01, "{angle}");
        }
    }
}

#[test]
fn 名前がひざでもpmxでは制限しない() {
    let tip = side(X);
    let goal = apply(turns(&[(Z, 0.5)]), tip);
    let mut pmx = joint(tip, goal, 1, UNLIMITED, link(0));
    pmx.bones[0].names[0] = "左ひざ";
    let model = load(&pmx, moving());
    assert_rotation(rotation(&model, "左ひざ"), &[(Z, 0.5)]);
}

#[test]
fn ikと付与を階層の順に計算する() {
    // IKで回る「関節」の回転を「写し」に加え、「写し」で回る「先端2」を次のIKの目標にする。
    let pmx = |copy_layer| {
        let mut pmx = joint(
            side(Z),
            apply(turns(&[(Z, 0.8)]), side(Z)),
            1,
            UNLIMITED,
            link(0),
        );
        pmx.bones[2].layer = 1;
        pmx.bones.extend([
            PmxBone {
                layer: copy_layer,
                append: Some(append(0, 0.5)),
                ..bone("写し", -1, Vector::default())
            },
            bone("関節2", -1, Vector::default()),
            bone("先端2", 4, side(Z).to_f32()),
            PmxBone {
                layer: 3,
                ik: Some(PmxIk {
                    target: 5,
                    iterations: 1,
                    limit_angle: UNLIMITED,
                    links: vec![link(4)],
                }),
                ..bone("目標2", 3, side(Z).to_f32())
            },
        ]);
        pmx
    };
    for (copy_layer, copied, last) in [(2, 0.4, 0.4), (0, 0.0, 0.0), (4, 0.4, 0.0)] {
        let model = load(&pmx(copy_layer), moving());
        assert_rotation(rotation(&model, "関節"), &[(Z, 0.8)]);
        assert_rotation(rotation(&model, "写し"), &[(Z, copied)]);
        assert_rotation(rotation(&model, "関節2"), &[(Z, last)]);
    }
}

#[test]
fn 同じボーンでは付与をikより先に計算する() {
    // 目標のボーンが、付与の移動で、(1, 0, 0)から(0, 1, 0)に動く。
    let mut pmx = joint(side(Z), side(Z), 1, UNLIMITED, link(0));
    pmx.bones[2].append = Some(PmxAppend {
        source: 3,
        ratio: 1.0,
        rotates: false,
        translates: true,
    });
    pmx.bones.push(bone("元", -1, Vector::default()));
    let offset = apply(turns(&[(Z, FRAC_PI_2)]), side(Z)) - side(Z);
    let model = load(&pmx, vec![moved("元", offset.to_f32())]);
    assert_rotation(rotation(&model, "関節"), &[(Z, FRAC_PI_2)]);
}

#[test]
fn 先端のないikと回数のないikを省く() {
    let base = joint(side(X), side(Y), 1, UNLIMITED, link(0));
    let mut no_target = base.clone();
    no_target.bones[2].ik.as_mut().unwrap().target = -1;
    let model = load(&no_target, moving());
    assert_eq!(keys(&model, "関節", AnimTarget::Rotate), None);
    for iterations in [0, -1, i32::MIN] {
        let mut pmx = base.clone();
        pmx.bones[2].ik.as_mut().unwrap().iterations = iterations;
        let model = load(&pmx, moving());
        assert_rotation(rotation(&model, "関節"), &[]);
    }
}

#[test]
fn vmdの名前を日本語の名前の十五バイトまでと比べる() {
    // 「とても長い名前の」の8文字目は、15バイト目で切れる。
    let mut pmx = append_model(append(-1, 0.0));
    pmx.bones[0].names = ["とても長い名前のボーン", ""];
    pmx.bones[1].names = ["", "center"];
    // Shift_JISで表せない名前。
    pmx.bones[2].names = ["\u{1f600}", "smile"];
    let bones = vec![
        rotated("とても長い名前のボーン", X, 0.5),
        rotated("center", Y, 0.5),
        rotated("smile", Z, 0.5),
    ];
    let model = load(&pmx, bones);
    assert_rotation(rotation(&model, "とても長い名前のボーン"), &[(X, 0.5)]);
    assert_rotation(rotation(&model, "center"), &[(Y, 0.5)]);
    assert_eq!(keys(&model, "\u{1f600}", AnimTarget::Rotate), None);
}

#[test]
fn 頂点のモーフだけを表情の動きに対応付ける() {
    let vertices = |x: f32| MorphData::Vertex(vec![(0, f(x, 0.0, 0.0))]);
    let morph = |name, data| PmxMorph {
        names: [name, ""],
        data,
    };
    let pmx = Pmx {
        vertices: vec![PmxVertex::default(); 3],
        indices: vec![0, 1, 2],
        materials: vec![PmxMaterial::default()],
        morphs: vec![
            morph("ボーン", MorphData::Bone(vec![0])),
            morph("あ", vertices(1.0)),
            morph("まとめ", MorphData::Group(vec![(1, 1.0)])),
            morph("い", vertices(2.0)),
        ],
        bones: vec![bone("センター", -1, Vector::default())],
        ..Default::default()
    };
    let vmd = Vmd {
        shapes: vec![("ボーン", 0, 1.0), ("まとめ", 0, 1.0), ("い", 0, 0.5)],
        ..Default::default()
    };
    let motion = VmdMotion {
        file_image: vmd.bytes(),
        is_loop: false,
        ..Default::default()
    };
    let model = load_pmx(&pmx.bytes(), "", &[motion], &LoadModelOptions::default()).unwrap();
    let sets: Vec<_> = (model.anim_sets()[0].anims.iter())
        .flat_map(|anim| &anim.key_sets)
        .collect();
    let [set] = &sets[..] else {
        panic!("{sets:?}");
    };
    assert_eq!(model.shapes()[1].name, "い");
    let AnimTarget::Shape(shape) = set.target else {
        panic!("{set:?}");
    };
    assert_eq!(shape, 1);
}

#[test]
fn 付与と角度の制限を計算の量に数える() {
    let error = ModelError::TooLarge {
        reason: "IKと付与の計算の量",
    };
    // 1コマ当たりの手順は、角度を制限したボーンの計算が4回分ずつ1015回と、位置か回転を求める7個のボーンが4回ずつと、
    // 最上位から先端までの2個と、目標までの2個と、2つの付与が2回ずつの、4096回。
    // 上限は2の26乗回なので、ちょうど16384個のコマが収まる。
    let pmx = |iterations| {
        let limit = limited(0, [-1.0; 3], [1.0; 3]);
        let mut pmx = joint(side(X), side(X), iterations, UNLIMITED, limit);
        pmx.bones[2].parent = 3;
        let copy = PmxBone {
            append: Some(append(4, 0.5)),
            ..bone("写し", -1, Vector::default())
        };
        pmx.bones.extend([
            bone("目標の親", -1, Vector::default()),
            bone("元", -1, Vector::default()),
            copy.clone(),
            copy,
        ]);
        pmx
    };
    let load = |iterations, frame| {
        let bones = vec![VmdBone {
            frame,
            ..moved("目標", Vector::default())
        }];
        try_load(&pmx(iterations), bones, &LoadModelOptions::default())
    };
    let model = load(1015, 16383).unwrap();
    assert_eq!(model.anim_sets()[0].max_time, 16383.0);
    assert_eq!(load(1015, 16384).unwrap_err(), error);
    assert_eq!(load(1016, 16383).unwrap_err(), error);
}

/// 移動を加える付与。
fn append_translate(source: i32, ratio: f32) -> PmxAppend {
    PmxAppend {
        source,
        ratio,
        rotates: false,
        translates: true,
    }
}

#[test]
fn 移動の付与を六十コマのキーにする() {
    let options = LoadModelOptions {
        pmd_pmx_animation_fps_mode: PmdPmxAnimationFpsMode::Fps60,
        ..Default::default()
    };
    let bones = vec![
        moved("元", Vector::default()),
        VmdBone {
            frame: 4,
            ..moved("元", f(4.0, 0.0, 8.0))
        },
        moved("先", Vector::default()),
    ];
    let model = try_load(&append_model(append_translate(0, -2.0)), bones, &options).unwrap();
    let target = frame(&model, "先");
    let anim = (model.anim_sets()[0].anims.iter())
        .find(|anim| anim.frame == target)
        .unwrap();
    // 自身の記録の長さではなく、計算したコマの長さになる。
    assert_eq!(anim.max_time, 4.0);
    let set = (anim.key_sets.iter())
        .find(|set| set.target == AnimTarget::Translate)
        .unwrap();
    let unit = AnimTimes::Unit {
        start: 0.0,
        unit: 0.5,
    };
    assert_eq!(set.times, unit);
    let AnimKeys::Vector(keys) = &set.keys else {
        panic!("{set:?}");
    };
    assert_eq!(keys.len(), 9);
    for (index, &key) in keys.iter().enumerate() {
        let time = index as f32 / 2.0;
        let expected = f(1.0 - 2.0 * time, 2.0, 3.0 - 4.0 * time);
        assert_position(key.into(), expected, 1e-5);
    }
}

#[test]
fn 元のボーンの親の動きは加えない() {
    let mut pmx = append_model(PmxAppend {
        translates: true,
        ..append(0, 1.0)
    });
    pmx.bones[0].parent = 3;
    pmx.bones.extend([
        bone("親", -1, Vector::default()),
        // 親も、計算に使われる。
        PmxBone {
            append: Some(append(3, 1.0)),
            ..bone("他", -1, Vector::default())
        },
    ]);
    let bones = vec![
        key("親", f(0.0, 5.0, 0.0), &[(Z, 0.7)]),
        key("元", f(1.0, 0.0, 0.0), &[(X, 0.4)]),
    ];
    let model = load(&pmx, bones);
    assert_rotation(rotation(&model, "先"), &[(X, 0.4)]);
    assert_position(position(&model, "先"), f(2.0, 2.0, 3.0), 1e-5);
    assert_rotation(rotation(&model, "他"), &[(Z, 0.7)]);
}

#[test]
fn ikで回るボーンに移動を加えても回転を残す() {
    let goal = apply(turns(&[(Z, 0.8)]), side(Z));
    let mut pmx = joint(side(Z), goal, 1, UNLIMITED, link(0));
    pmx.bones[0].layer = 1;
    pmx.bones[0].append = Some(append_translate(3, 1.0));
    pmx.bones.push(bone("元", -1, Vector::default()));
    let model = load(&pmx, vec![moved("元", f(0.0, 0.0, 2.0))]);
    assert_rotation(rotation(&model, "関節"), &[(Z, 0.8)]);
    assert_position(position(&model, "関節"), f(0.0, 0.0, 2.0), 1e-5);
}

#[test]
fn 付与を受ける目標の親の動きをikに使う() {
    let mut pmx = joint(side(Z), side(Z), 1, UNLIMITED, link(0));
    pmx.bones[2].parent = 4;
    pmx.bones[2].append = Some(append(3, 1.0));
    pmx.bones.extend([
        bone("元", -1, Vector::default()),
        bone("目標の親", -1, Vector::default()),
    ]);
    let model = load(&pmx, vec![rotated("目標の親", Z, 0.5)]);
    assert_rotation(rotation(&model, "関節"), &[(Z, 0.5)]);
}

#[test]
fn 付与の元でもある目標の親の祖先の動きをikに使う() {
    let mut pmx = joint(side(Z), side(Z), 1, UNLIMITED, link(0));
    pmx.bones[2].parent = 3;
    pmx.bones[2].layer = 1;
    pmx.bones.extend([
        bone("元", 4, Vector::default()),
        bone("元の親", -1, Vector::default()),
        PmxBone {
            append: Some(append(3, 1.0)),
            ..bone("他", -1, Vector::default())
        },
    ]);
    let model = load(&pmx, vec![rotated("元の親", Z, 0.5)]);
    assert_rotation(rotation(&model, "関節"), &[(Z, 0.5)]);
}

#[test]
fn 二つの軸を回せる制限でも前半は折り返す() {
    // 1回目は-0.2を0.8に折り返し、2回目はそこから0.2戻る。
    for axis in [X, Y, Z] {
        let mut limits = [[0.0; 3]; 2];
        limits[0][axis] = 0.3;
        limits[1][axis] = 1.5;
        limits[1][(axis + 1) % 3] = 1.0;
        let goal = apply(turns(&[(axis, -1.0)]), side(axis));
        let limit = limited(0, limits[0], limits[1]);
        let model = load(&joint(side(axis), goal, 2, 0.2, limit), moving());
        assert_rotation(rotation(&model, "関節"), &[(axis, 0.6)]);
    }
}

#[test]
fn 零でない角度に固定した軸があれば前半も最も短い回転をする() {
    let goal = apply(turns(&[(X, 0.5), (Z, 0.5)]), side(X));
    let limit = limited(0, [-1.0, 0.0, 0.2], [1.0, 0.0, 0.2]);
    let load = |iterations, recorded: Quaternion| {
        let pmx = joint(side(X), goal, iterations, 0.125, limit.clone());
        let Quaternion { x, y, z, w } = recorded;
        let joint = VmdBone {
            rotation: [x, y, z, w],
            ..moved("関節", Vector::default())
        };
        let bones = vec![joint, moved("目標", Vector::default())];
        rotation(&load(&pmx, bones), "関節")
    };
    // 折り返しの起こらない姿勢なので、前半と後半の2回は、後半だけの1回を2度行うのと同じ。
    let once = load(1, Quaternion::IDENTITY);
    let [twice, expected] = [load(2, Quaternion::IDENTITY), load(1, once)];
    assert!((twice.x - expected.x).abs() < 1e-6);
    assert!((twice.w - expected.w).abs() < 1e-6);
}

#[test]
fn 九十度より少し狭い軸を二番目に回す() {
    for (order, limits) in [
        ([Z, X, Y], [1.5, 0.5, 0.5]),
        // 90度を超えれば、次の軸を使う。
        ([X, Y, Z], [1.6, 1.5, 0.5]),
        ([Y, Z, X], [1.6, 1.6, 0.5]),
    ] {
        let parts = [(order[0], 0.7), (order[1], 1.2), (order[2], 0.9)];
        let direction = side(order[2]);
        let tip = apply(turns(&parts[..2]).conjugate(), direction);
        let goal = apply(turns(&parts[2..]), direction);
        let limit = limited(0, limits.map(|limit: f64| -limit), limits);
        let bones = vec![
            key("関節", Vector::default(), &parts[..2]),
            moved("目標", Vector::default()),
        ];
        let model = load(&joint(tip, goal, 1, UNLIMITED, limit), bones);
        let expected = parts.map(|(axis, angle): (usize, f64)| (axis, angle.min(limits[axis])));
        assert_rotation(rotation(&model, "関節"), &expected);
    }
}

#[test]
fn 多くの付与も同じ階層では番号の順に計算する() {
    let mut bones: Vec<_> = (0..40)
        .map(|index| PmxBone {
            append: (index > 0).then(|| append(index - 1, 1.0)),
            ..bone("途中", -1, Vector::default())
        })
        .collect();
    bones[0].names[0] = "元";
    bones[39].names[0] = "終わり";
    // 順に並んでいないボーンも加える。
    bones.push(PmxBone {
        layer: -1,
        ..bone("前", -1, Vector::default())
    });
    let pmx = Pmx {
        bones,
        ..Default::default()
    };
    let model = load(&pmx, vec![rotated("元", X, 1.0)]);
    assert_rotation(rotation(&model, "終わり"), &[(X, 1.0)]);
}

#[test]
fn ローカル付与の指定を区別しない() {
    let mut pmx = append_model(append(0, 0.5));
    pmx.bones[1].flags |= 0x0080;
    let model = load(&pmx, vec![rotated("元", X, 1.0)]);
    assert_rotation(rotation(&model, "先"), &[(X, 0.5)]);
}

#[test]
fn 付与の移動と回転のキーを個数の上限に数える() {
    let pmx = Pmx {
        bones: (0..=128)
            .map(|index| PmxBone {
                append: (index > 0).then(|| PmxAppend {
                    translates: true,
                    ..append(0, 0.5)
                }),
                ..bone(if index == 0 { "元" } else { "先" }, -1, Vector::default())
            })
            .collect(),
        ..Default::default()
    };
    let load = |frame| {
        let bones = vec![VmdBone {
            frame,
            ..moved("元", Vector::default())
        }];
        try_load(&pmx, bones, &LoadModelOptions::default())
    };
    // 1コマ当たり256個なので、65536コマで上限の2の24乗個になる。「元」のキーは別に数える。
    assert!(load(60000).is_ok());
    let error = ModelError::TooLarge {
        reason: "アニメーションのキーの個数",
    };
    assert_eq!(load(65536).unwrap_err(), error);
}
