//! モデルのアニメーションの取り付けと再生、キーの情報の試験。
//!
//! キーの補間と合成の式は、`dxrust-model`の`tests/animation.rs`で確かめる。

#![cfg(windows)]

mod common;

use std::f64::consts::FRAC_PI_4;

use common::{
    assert_pixels,
    graph::{Rgba, clear, screen},
    model::{anim_set, bone, f, key_set, load, polygon, set_weights},
    scene::{HEIGHT, WIDTH, builder, in_polygon, set_ortho_camera, v},
};
use dxrust::{
    AnimKey,
    AnimKeyTimeType,
    AnimKeyType,
    AnimTarget,
    AttachedAnim,
    ColorF,
    CoreError,
    Dx,
    Error,
    Matrix,
    MatrixD,
    Model,
    Quaternion,
    Vector,
    VectorD,
};
use dxrust_model::{
    AnimKeySet,
    AnimKeys,
    AnimSet,
    AnimTimes,
    Material,
    SourceFrame,
    SourceMesh,
    SourceModel,
};

const BACK: Rgba = [90, 80, 70, 255];
const RED: Rgba = [255, 0, 0, 255];

/// 画素の中心を通らない、左右も上下も対称でない三角形。
const SHAPE: [VectorD; 3] = [
    VectorD::new(1.2, 2.3, 50.0),
    VectorD::new(7.1, 2.3, 50.0),
    VectorD::new(1.2, -3.6, 50.0),
];

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx
}

fn frame(name: &str, parent: Option<usize>) -> SourceFrame {
    SourceFrame {
        name: name.to_owned(),
        parent,
        ..Default::default()
    }
}

fn load_model(dx: &Dx, frames: Vec<SourceFrame>, anim_sets: Vec<AnimSet>) -> Model {
    load(
        dx,
        SourceModel {
            frames,
            materials: vec![Material {
                diffuse: ColorF::new(1.0, 0.0, 0.0, 1.0),
                ..Default::default()
            }],
            anim_sets,
            ..Default::default()
        },
    )
}

/// 時刻0から1ごとに、X座標が`values`になるキー。
fn move_x(values: &[f32]) -> Vec<AnimKeySet> {
    let keys = AnimKeys::Linear(values.to_vec());
    vec![key_set(AnimTarget::TranslateX, keys)]
}

/// 親子2つずつのフレームを持ち、0番と1番のフレームに三角形があるモデル。
///
/// 0番の動き`walk`では、時刻0から2までに、0番のフレームが0から8、1番が10から0へ動く。
/// 1番の動き`run`では、時刻0から4までに、0番だけが0から-16へ動く。
fn walker(dx: &Dx) -> Model {
    let mut frames = vec![
        frame("body", None),
        frame("arm", Some(0)),
        frame("hand", Some(1)),
        frame("other", None),
    ];
    for frame in &mut frames[..2] {
        frame.meshes = vec![polygon(0, &SHAPE)];
    }
    frames[1].translate = Vector::new(10.0, 0.0, 0.0);
    let anims = vec![
        anim_set(
            "walk",
            2.0,
            vec![
                (0, move_x(&[0.0, 4.0, 8.0])),
                (1, move_x(&[10.0, 5.0, 0.0])),
            ],
        ),
        anim_set(
            "run",
            4.0,
            vec![(0, move_x(&[0.0, -4.0, -8.0, -12.0, -16.0]))],
        ),
    ];
    load_model(dx, frames, anims)
}

/// `SHAPE`を`offsets`だけ動かした三角形が描かれることを確かめる。
#[track_caller]
fn assert_drawn(dx: &Dx, model: &Model, offsets: &[VectorD]) {
    clear(dx, BACK);
    dx.draw_model(model).unwrap();
    let (x0, y0) = (f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0);
    let polygons: Vec<_> = (offsets.iter())
        .map(|&offset| SHAPE.map(|point| (x0 + point.x + offset.x, y0 - point.y - offset.y)))
        .collect();
    let is_red = |x, y| polygons.iter().any(|points| in_polygon(points, x, y));
    assert_pixels(&screen(dx), |x, y| if is_red(x, y) { RED } else { BACK });
}

/// フレームごとの、親の座標でのX座標。
fn local_xs(dx: &Dx, model: &Model) -> Vec<f64> {
    (0..dx.model_frame_num(model).unwrap())
        .map(|frame| dx.model_frame_local_matrix(model, frame).unwrap().m[3][0])
        .collect()
}

#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, name: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) => {
            assert_eq!(actual, name);
        }
        result => panic!("{name} {result:?}"),
    }
}

#[test]
fn 取り付けたアニメーションの姿勢で描く() {
    let _lock = common::lock();
    let dx = init();
    let model = walker(&dx);
    let x = |x: f64| v(x, 0.0, 0.0);
    assert_drawn(&dx, &model, &[x(0.0), x(10.0)]);
    let walk = dx.attach_model_anim(&model, 0, None, false).unwrap();
    assert_eq!(dx.model_attached_anim_index(&model, walk), Ok(0));
    assert_eq!(dx.model_attached_anim_time(&model, walk), Ok(0.0));
    assert_eq!(dx.model_attached_anim_total_time(&model, walk), Ok(2.0));
    assert_eq!(dx.model_attached_anim_blend_rate(&model, walk), Ok(1.0));
    assert_drawn(&dx, &model, &[x(0.0), x(10.0)]);

    // 子は、親と一緒に動く。
    dx.set_model_attached_anim_time(&model, walk, 1.5).unwrap();
    assert_drawn(&dx, &model, &[x(6.0), x(6.0 + 2.5)]);
    assert_eq!(local_xs(&dx, &model), [6.0, 2.5, 0.0, 0.0]);
    assert_eq!(dx.model_frame_position(&model, 1), Ok(x(8.5)));
    // 初期状態は変わらない。
    let base = dx.model_frame_base_local_matrix(&model, 1).unwrap();
    assert_eq!(base, MatrixD::translation(x(10.0)));

    // 範囲の外の時間は、端の時間になる。
    for (time, actual) in [(5.0, 2.0), (-1.0, 0.0)] {
        dx.set_model_attached_anim_time(&model, walk, time).unwrap();
        assert_eq!(dx.model_attached_anim_time(&model, walk), Ok(actual));
    }

    // 利用者の行列は、アニメーションより優先する。モデルの位置は、その後に掛ける。
    dx.set_model_attached_anim_time(&model, walk, 1.5).unwrap();
    let user = MatrixD::translation(v(0.0, 10.0, 0.0));
    dx.set_model_frame_user_local_matrix(&model, 1, user)
        .unwrap();
    dx.set_model_position(&model, x(-20.0)).unwrap();
    assert_drawn(&dx, &model, &[x(-14.0), v(-14.0, 10.0, 0.0)]);
    dx.reset_model_frame_user_local_matrix(&model, 1).unwrap();
    assert_drawn(&dx, &model, &[x(-14.0), x(-11.5)]);
    dx.set_model_position(&model, x(0.0)).unwrap();

    dx.detach_model_anim(&model, walk).unwrap();
    assert_drawn(&dx, &model, &[x(0.0), x(10.0)]);
    dx.end().unwrap();
}

#[test]
fn 複数のアニメーションを混ぜる() {
    let _lock = common::lock();
    let dx = init();
    let model = walker(&dx);
    let walk = dx.attach_model_anim(&model, 0, None, false).unwrap();
    let run = dx.attach_model_anim(&model, 1, None, false).unwrap();
    assert_ne!(walk, run);
    assert_eq!(dx.model_attached_anim_index(&model, run), Ok(1));
    dx.set_model_attached_anim_time(&model, walk, 2.0).unwrap();
    dx.set_model_attached_anim_time(&model, run, 3.0).unwrap();
    assert_eq!(dx.model_attached_anim_time(&model, walk), Ok(2.0));
    assert_eq!(dx.model_attached_anim_time(&model, run), Ok(3.0));
    for (anim, rate) in [(walk, 0.75), (run, 0.25)] {
        dx.set_model_attached_anim_blend_rate(&model, anim, rate)
            .unwrap();
        assert_eq!(dx.model_attached_anim_blend_rate(&model, anim), Ok(rate));
    }
    // 0番は、8の3/4と-12の1/4。1番を動かすのは`walk`だけなので、初期状態の10の1/4が残る。
    assert_eq!(local_xs(&dx, &model), [3.0, 2.5, 0.0, 0.0]);
    assert_drawn(&dx, &model, &[v(3.0, 0.0, 0.0), v(5.5, 0.0, 0.0)]);

    // 1つだけの姿勢は、ほかのアニメーションと合成率の影響を受けない。
    let position = |anim, frame| {
        let matrix = dx
            .model_attached_anim_frame_local_matrix(&model, anim, frame)
            .unwrap();
        let position = dx
            .model_attached_anim_frame_local_position(&model, anim, frame)
            .unwrap();
        assert_eq!(matrix.map(|matrix| matrix.translation_element()), position);
        position.map(|position| position.x)
    };
    assert_eq!(
        [0, 1, 2].map(|frame| position(walk, frame)),
        [Some(8.0), Some(0.0), None]
    );
    assert_eq!(
        [0, 1].map(|frame| position(run, frame)),
        [Some(-12.0), None]
    );

    // 片方を外しても、もう片方の設定は変わらない。
    dx.detach_model_anim(&model, walk).unwrap();
    assert_eq!(local_xs(&dx, &model), [-3.0, 10.0, 0.0, 0.0]);
    // 新しく取り付けたものを、外したもので操作できない。
    let again = dx.attach_model_anim(&model, 0, None, false).unwrap();
    assert_ne!(walk, again);
    assert_invalid(dx.model_attached_anim_time(&model, walk), "anim");
    assert_eq!(dx.model_attached_anim_time(&model, again), Ok(0.0));
    dx.end().unwrap();
}

#[test]
fn 回転しながら混ぜる() {
    let _lock = common::lock();
    let dx = init();
    let turn = |angle: f32| {
        let keys = AnimKeys::Vector(vec![Vector::new(0.0, 0.0, angle)]);
        vec![(0, vec![key_set(AnimTarget::Rotate, keys)])]
    };
    let sets = vec![
        anim_set("a", 1.0, turn(0.0)),
        anim_set("b", 1.0, turn(std::f32::consts::FRAC_PI_2)),
    ];
    let model = load_model(&dx, vec![frame("", None)], sets);
    for index in 0..2 {
        let anim = dx.attach_model_anim(&model, index, None, false).unwrap();
        dx.set_model_attached_anim_blend_rate(&model, anim, 0.5)
            .unwrap();
    }
    let actual = dx.model_frame_local_matrix(&model, 0).unwrap();
    let expected = MatrixD::rotation_z(FRAC_PI_4);
    for (a, e) in (actual.m.as_flattened().iter()).zip(expected.m.as_flattened()) {
        assert!((a - e).abs() < 1e-6, "{actual:?}");
    }
    dx.end().unwrap();
}

#[test]
fn 別のモデルのアニメーションを使う() {
    let _lock = common::lock();
    let dx = init();
    let model = walker(&dx);
    // 名前の順序が違うモデル。
    let motion = |dx: &Dx| {
        load_model(
            dx,
            vec![
                frame("other", None),
                frame("body", None),
                frame("arm", Some(1)),
            ],
            vec![anim_set(
                "motion",
                1.0,
                vec![
                    (0, move_x(&[1.0])),
                    (1, move_x(&[2.0])),
                    (2, move_x(&[3.0])),
                ],
            )],
        )
    };
    let source = motion(&dx);
    let named = dx
        .attach_model_anim(&model, 0, Some(&source), true)
        .unwrap();
    assert_eq!(local_xs(&dx, &model), [2.0, 3.0, 0.0, 1.0]);
    assert_eq!(dx.model_attached_anim_total_time(&model, named), Ok(1.0));
    // 元のモデルを解放しても使える。
    drop(source);
    assert_eq!(local_xs(&dx, &model), [2.0, 3.0, 0.0, 1.0]);
    let position = dx.model_attached_anim_frame_local_position(&model, named, 1);
    assert_eq!(position, Ok(Some(v(3.0, 0.0, 0.0))));
    dx.detach_model_anim(&model, named).unwrap();

    // 名前を確かめなければ、順番で対応させる。元のモデルの番号を調べる。
    let source = motion(&dx);
    dx.attach_model_anim(&model, 0, Some(&source), false)
        .unwrap();
    assert_eq!(local_xs(&dx, &model), [1.0, 10.0, 0.0, 2.0]);
    assert_invalid(
        dx.attach_model_anim(&model, 1, Some(&source), false),
        "anim_index",
    );
    dx.attach_model_anim(&model, 1, None, false).unwrap();
    assert_invalid(dx.attach_model_anim(&model, 2, None, false), "anim_index");
    // 自分のモデルのアニメーションなら、名前を確かめない。
    let same = load_model(
        &dx,
        vec![frame("a", None), frame("a", None)],
        vec![anim_set(
            "",
            1.0,
            vec![(0, move_x(&[1.0])), (1, move_x(&[2.0]))],
        )],
    );
    let anim = dx.attach_model_anim(&same, 0, None, true).unwrap();
    assert_eq!(local_xs(&dx, &same), [1.0, 2.0]);
    dx.detach_model_anim(&same, anim).unwrap();
    // 自分を指定すれば、名前を確かめる。
    let anim = dx.attach_model_anim(&same, 0, Some(&same), true).unwrap();
    assert_eq!(local_xs(&dx, &same), [1.0, 1.0]);
    // 名前を変えても、取り付けたものは変わらない。
    dx.set_model_anim_name(&same, 0, "new").unwrap();
    assert_eq!(dx.model_attached_anim_index(&same, anim), Ok(0));
    assert_eq!(local_xs(&dx, &same), [1.0, 1.0]);
    dx.end().unwrap();
}

#[test]
fn 取り付けた直後の姿勢は動かさない値を初期状態にする() {
    let _lock = common::lock();
    let dx = init();
    let moved = SourceFrame {
        translate: Vector::new(1.0, 2.0, 3.0),
        rotate: Vector::new(0.0, 0.0, 0.5),
        scale: Vector::new(2.0, 3.0, 4.0),
        ..frame("b", Some(0))
    };
    let model = load_model(&dx, vec![frame("a", None), moved], Vec::new());
    let source = load_model(
        &dx,
        vec![frame("a", None), frame("b", Some(0))],
        vec![anim_set("", 1.0, vec![(1, move_x(&[5.0]))])],
    );
    let expected = |x: f64| {
        MatrixD::scaling(v(2.0, 3.0, 4.0))
            * MatrixD::rotation_z(0.5)
            * MatrixD::translation(v(x, 2.0, 3.0))
    };
    let assert_near = |actual: MatrixD, expected: MatrixD| {
        for (a, e) in (actual.m.as_flattened().iter()).zip(expected.m.as_flattened()) {
            assert!((a - e).abs() < 1e-6, "{actual:?}");
        }
    };
    // 一度求めた行列を、取り付けたときに作り直す。
    let local = || dx.model_frame_local_matrix(&model, 1).unwrap();
    assert_near(local(), expected(1.0));
    let anim = dx
        .attach_model_anim(&model, 0, Some(&source), true)
        .unwrap();
    assert_near(local(), expected(5.0));
    let matrix = dx.model_attached_anim_frame_local_matrix(&model, anim, 1);
    assert_near(matrix.unwrap().unwrap(), expected(5.0));
    let position = dx.model_attached_anim_frame_local_position(&model, anim, 1);
    assert_eq!(position, Ok(Some(v(5.0, 2.0, 3.0))));
    dx.end().unwrap();
}

#[test]
fn 複製したモデルには取り付けない() {
    let _lock = common::lock();
    let dx = init();
    let model = walker(&dx);
    let walk = dx.attach_model_anim(&model, 0, None, false).unwrap();
    dx.set_model_attached_anim_time(&model, walk, 2.0).unwrap();
    let copy = dx.duplicate_model(&model).unwrap();
    assert_eq!(local_xs(&dx, &copy), [0.0, 10.0, 0.0, 0.0]);
    let run = dx.attach_model_anim(&copy, 1, None, false).unwrap();
    dx.set_model_attached_anim_time(&copy, run, 1.0).unwrap();
    assert_eq!(local_xs(&dx, &copy), [-4.0, 10.0, 0.0, 0.0]);
    assert_eq!(local_xs(&dx, &model), [8.0, 0.0, 0.0, 0.0]);
    // 別のモデルに取り付けたものは使えない。
    assert_invalid(dx.detach_model_anim(&model, run), "anim");
    assert_invalid(dx.set_model_attached_anim_time(&copy, walk, 1.0), "anim");
    assert_eq!(local_xs(&dx, &model), [8.0, 0.0, 0.0, 0.0]);
    dx.end().unwrap();
}

#[test]
fn フレームごとに時間と合成率を設定する() {
    let _lock = common::lock();
    let dx = init();
    let anims = (0..4).map(|frame| (frame, move_x(&[0.0, 10.0, 20.0])));
    let model = load_model(
        &dx,
        [None, Some(0), Some(1), None]
            .map(|parent| frame("", parent))
            .to_vec(),
        vec![anim_set("", 2.0, anims.collect())],
    );
    let anim = dx.attach_model_anim(&model, 0, None, false).unwrap();
    let times = || {
        [0, 1, 2, 3].map(|frame| {
            dx.model_attached_anim_time_to_frame(&model, anim, frame)
                .unwrap()
        })
    };
    let rates = || {
        [0, 1, 2, 3].map(|frame| {
            dx.model_attached_anim_blend_rate_to_frame(&model, anim, frame)
                .unwrap()
        })
    };
    let set_time = |frame, time, set_child| {
        dx.set_model_attached_anim_time_to_frame(&model, anim, frame, time, set_child)
            .unwrap();
    };
    let set_rate = |frame, rate, set_child| {
        dx.set_model_attached_anim_blend_rate_to_frame(&model, anim, frame, rate, set_child)
            .unwrap();
    };
    dx.set_model_attached_anim_time(&model, anim, 1.0).unwrap();
    assert_eq!(times(), [1.0; 4]);
    assert_eq!(rates(), [1.0; 4]);

    set_time(1, Some(2.0), false);
    assert_eq!(times(), [1.0, 2.0, 1.0, 1.0]);
    assert_eq!(local_xs(&dx, &model), [10.0, 20.0, 10.0, 10.0]);
    set_time(0, Some(0.5), true);
    assert_eq!(times(), [0.5, 0.5, 0.5, 1.0]);
    set_time(1, None, true);
    assert_eq!(times(), [0.5, 1.0, 1.0, 1.0]);
    assert_eq!(local_xs(&dx, &model), [5.0, 10.0, 10.0, 10.0]);
    assert_eq!(dx.model_attached_anim_time(&model, anim), Ok(1.0));

    set_rate(1, 0.5, true);
    assert_eq!(rates(), [1.0, 0.5, 0.5, 1.0]);
    set_rate(1, 0.25, false);
    assert_eq!(rates(), [1.0, 0.25, 0.5, 1.0]);
    assert_eq!(local_xs(&dx, &model), [5.0, 2.5, 5.0, 10.0]);
    assert_eq!(dx.model_attached_anim_blend_rate(&model, anim), Ok(1.0));

    // 使えない値では、設定は変わらない。
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_invalid(dx.set_model_attached_anim_time(&model, anim, bad), "time");
        assert_invalid(
            dx.set_model_attached_anim_blend_rate(&model, anim, bad),
            "rate",
        );
        assert_invalid(
            dx.set_model_attached_anim_time_to_frame(&model, anim, 0, Some(bad), true),
            "time",
        );
        assert_invalid(
            dx.set_model_attached_anim_blend_rate_to_frame(&model, anim, 0, bad, true),
            "rate",
        );
    }
    assert_eq!(times(), [0.5, 1.0, 1.0, 1.0]);
    assert_eq!(rates(), [1.0, 0.25, 0.5, 1.0]);
    for frame in [4, usize::MAX] {
        assert_invalid(
            dx.set_model_attached_anim_time_to_frame(&model, anim, frame, Some(1.0), true),
            "frame_index",
        );
        assert_invalid(
            dx.model_attached_anim_time_to_frame(&model, anim, frame),
            "frame_index",
        );
        assert_invalid(
            dx.set_model_attached_anim_blend_rate_to_frame(&model, anim, frame, 1.0, true),
            "frame_index",
        );
        assert_invalid(
            dx.model_attached_anim_blend_rate_to_frame(&model, anim, frame),
            "frame_index",
        );
        assert_invalid(
            dx.model_attached_anim_frame_local_matrix(&model, anim, frame),
            "frame_index",
        );
        assert_invalid(
            dx.model_attached_anim_frame_local_position(&model, anim, frame),
            "frame_index",
        );
    }
    dx.end().unwrap();
}

#[test]
fn アニメーションで動かしたボーンが頂点を動かす() {
    let _lock = common::lock();
    let dx = init();
    // GPUで動かす2個と、CPUで動かす9個。
    for num in [2_usize, 9] {
        let mut mesh = polygon(0, &SHAPE);
        // 半分はメッシュのフレーム、半分は動くフレームのボーン。
        mesh.bones = (0..num)
            .map(|index| bone(usize::from(index == 0), Matrix::IDENTITY))
            .collect();
        let rest = 0.5 / (num - 1) as f32;
        let weights: Vec<_> = (0..num)
            .map(|index| (index, if index == 0 { 0.5 } else { rest }))
            .collect();
        set_weights(&mut mesh, &[&weights[..]; 3]);
        let mut mesh_frame = frame("mesh", None);
        mesh_frame.meshes = vec![mesh];
        let model = load_model(
            &dx,
            vec![mesh_frame, frame("bone", None)],
            vec![anim_set("", 1.0, vec![(1, move_x(&[0.0, -20.0]))])],
        );
        let anim = dx.attach_model_anim(&model, 0, None, false).unwrap();
        for (time, x) in [(0.0, 0.0), (0.5, -5.0), (1.0, -10.0)] {
            dx.set_model_attached_anim_time(&model, anim, time).unwrap();
            assert_drawn(&dx, &model, &[v(x, 0.0, 0.0)]);
        }
    }
    dx.end().unwrap();
}

/// いろいろな種類のキーを持つモデル。
fn varied(dx: &Dx) -> Model {
    let mut matrix = Matrix::IDENTITY;
    matrix.m[0] = [1.0, 2.0, 3.0, 0.0];
    matrix.m[3] = [4.0, 5.0, 6.0, 1.0];
    let unit = |target, keys| AnimKeySet {
        target,
        times: AnimTimes::Unit {
            start: 1.0,
            unit: 2.0,
        },
        keys,
    };
    let mut moved = frame("b", Some(0));
    moved.meshes = vec![SourceMesh {
        shapes: vec![dxrust_model::SourceShape {
            name: "smile".to_owned(),
            vertices: Vec::new(),
        }],
        ..polygon(0, &SHAPE)
    }];
    load_model(
        dx,
        vec![frame("a", None), moved],
        vec![
            anim_set("first", 3.0, Vec::new()),
            anim_set(
                "second",
                5.0,
                vec![
                    (
                        1,
                        vec![
                            unit(AnimTarget::RotateY, AnimKeys::Linear(vec![1.0, 2.0, 6.0])),
                            AnimKeySet {
                                target: AnimTarget::Scale,
                                times: AnimTimes::Keys(vec![0.5, 1.5]),
                                keys: AnimKeys::Vector(vec![
                                    f(v(1.0, 2.0, 3.0)),
                                    f(v(3.0, 6.0, 9.0)),
                                ]),
                            },
                            unit(AnimTarget::Shape(0), AnimKeys::Linear(vec![0.5, 0.75])),
                        ],
                    ),
                    (
                        0,
                        vec![
                            unit(
                                AnimTarget::Rotate,
                                AnimKeys::QuaternionVmd(vec![
                                    Quaternion::new(0.0, 0.6, 0.0, 0.8);
                                    2
                                ]),
                            ),
                            unit(
                                AnimTarget::Rotate,
                                AnimKeys::QuaternionX(vec![Quaternion::new(1.0, 0.0, 0.0, 0.0); 2]),
                            ),
                        ],
                    ),
                ],
            ),
            anim_set(
                "first",
                7.0,
                vec![(
                    0,
                    vec![unit(
                        AnimTarget::Matrix,
                        AnimKeys::Matrix4x4(vec![matrix; 2]),
                    )],
                )],
            ),
        ],
    )
}

#[test]
fn アニメーションの情報を調べる() {
    let _lock = common::lock();
    let dx = init();
    let model = varied(&dx);
    assert_eq!(dx.model_anim_num(&model), Ok(3));
    let names = || {
        let name = |index| dx.model_anim_name(&model, index).unwrap();
        [name(0), name(1), name(2)]
    };
    assert_eq!(names(), ["first", "second", "first"]);
    let times = [0, 1, 2].map(|index| dx.model_anim_total_time(&model, index).unwrap());
    assert_eq!(times, [3.0, 5.0, 7.0]);
    assert_eq!(dx.search_model_anim(&model, "second"), Ok(Some(1)));
    assert_eq!(dx.search_model_anim(&model, "first"), Ok(Some(0)));
    assert_eq!(dx.search_model_anim(&model, "First"), Ok(None));
    dx.set_model_anim_name(&model, 0, "最初").unwrap();
    assert_eq!(names(), ["最初", "second", "first"]);
    assert_eq!(dx.search_model_anim(&model, "first"), Ok(Some(2)));

    let targets = [0, 1, 2].map(|anim| {
        (0..dx.model_anim_target_frame_num(&model, anim).unwrap())
            .map(|target| {
                (
                    dx.model_anim_target_frame(&model, anim, target).unwrap(),
                    dx.model_anim_target_frame_name(&model, anim, target)
                        .unwrap(),
                    dx.model_anim_target_frame_key_set_num(&model, anim, target)
                        .unwrap(),
                )
            })
            .collect::<Vec<_>>()
    });
    let expected = |list: &[(usize, &str, usize)]| {
        list.iter()
            .map(|&(frame, name, num)| (frame, name.to_owned(), num))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        targets,
        [
            expected(&[]),
            expected(&[(1, "b", 3), (0, "a", 2)]),
            expected(&[(0, "a", 1)])
        ]
    );
    let key_set =
        |anim, target, index| dx.model_anim_target_frame_key_set(&model, anim, target, index);
    assert_eq!(key_set(1, 0, 2), Ok(2));
    assert_eq!(key_set(1, 1, 0), Ok(3));
    assert_eq!(key_set(2, 0, 0), Ok(5));

    for bad in [3, usize::MAX] {
        assert_invalid(dx.model_anim_name(&model, bad), "anim_index");
        assert_invalid(dx.set_model_anim_name(&model, bad, ""), "anim_index");
        assert_invalid(dx.model_anim_total_time(&model, bad), "anim_index");
        assert_invalid(dx.model_anim_target_frame_num(&model, bad), "anim_index");
        assert_invalid(dx.model_anim_target_frame(&model, bad, 0), "anim_index");
        assert_invalid(
            dx.model_anim_target_frame_name(&model, bad, 0),
            "anim_index",
        );
        assert_invalid(
            dx.model_anim_target_frame_key_set_num(&model, bad, 0),
            "anim_index",
        );
        assert_invalid(key_set(bad, 0, 0), "anim_index");
        assert_invalid(key_set(1, 0, bad), "index");
    }
    for bad in [2, usize::MAX] {
        assert_invalid(dx.model_anim_target_frame(&model, 1, bad), "target_index");
        assert_invalid(
            dx.model_anim_target_frame_name(&model, 1, bad),
            "target_index",
        );
        assert_invalid(
            dx.model_anim_target_frame_key_set_num(&model, 1, bad),
            "target_index",
        );
        assert_invalid(key_set(1, bad, 0), "target_index");
    }
    dx.end().unwrap();
}

#[test]
fn キーの情報を調べる() {
    let _lock = common::lock();
    let dx = init();
    let model = varied(&dx);
    assert_eq!(dx.model_anim_key_set_num(&model), Ok(6));
    let all = [0, 1, 2, 3, 4, 5];
    assert_eq!(
        all.map(|index| dx.model_anim_key_set_type(&model, index).unwrap()),
        [
            AnimKeyType::Linear,
            AnimKeyType::Vector,
            AnimKeyType::Linear,
            AnimKeyType::QuaternionVmd,
            AnimKeyType::QuaternionX,
            AnimKeyType::Matrix4x4,
        ]
    );
    assert_eq!(
        all.map(|index| dx.model_anim_key_set_data_type(&model, index).unwrap()),
        [
            AnimTarget::RotateY,
            AnimTarget::Scale,
            AnimTarget::Shape(0),
            AnimTarget::Rotate,
            AnimTarget::Rotate,
            AnimTarget::Matrix,
        ]
    );
    let time_types = all.map(|index| dx.model_anim_key_set_time_type(&model, index).unwrap());
    let unit = AnimKeyTimeType::Unit;
    assert_eq!(
        time_types,
        [unit, AnimKeyTimeType::Keys, unit, unit, unit, unit]
    );
    let nums = all.map(|index| dx.model_anim_key_set_data_num(&model, index).unwrap());
    assert_eq!(nums, [3, 2, 2, 2, 2, 2]);

    let time = |set, key| dx.model_anim_key_data_time(&model, set, key);
    assert_eq!([time(0, 0), time(0, 2)], [Ok(1.0), Ok(5.0)]);
    assert_eq!([time(1, 0), time(1, 1)], [Ok(0.5), Ok(1.5)]);
    let index = |set, time| dx.model_anim_key_data_index_from_time(&model, set, time);
    assert_eq!(
        [index(0, 0.0), index(0, 3.5), index(0, 9.0)],
        [Ok(Some(0)), Ok(Some(1)), Ok(Some(2))]
    );
    let data = |set, key| dx.model_anim_key_data(&model, set, key).unwrap();
    assert_eq!(data(0, 2), AnimKey::Linear(6.0));
    assert_eq!(data(1, 1), AnimKey::Vector(f(v(3.0, 6.0, 9.0))));
    assert_eq!(
        data(3, 0),
        AnimKey::Quaternion(Quaternion::new(0.0, 0.6, 0.0, 0.8))
    );
    let mut matrix = Matrix::IDENTITY;
    matrix.m[0] = [1.0, 2.0, 3.0, 0.0];
    matrix.m[3] = [4.0, 5.0, 6.0, 1.0];
    assert_eq!(data(5, 1), AnimKey::Matrix(matrix));
    let from_time = |set, time| {
        dx.model_anim_key_data_from_time(&model, set, time)
            .unwrap()
            .unwrap()
    };
    assert_eq!(from_time(0, 4.0), AnimKey::Linear(4.0));
    assert_eq!(from_time(1, 0.75), AnimKey::Vector(f(v(1.5, 3.0, 4.5))));
    assert_eq!(from_time(1, 0.0), AnimKey::Vector(f(v(1.0, 2.0, 3.0))));

    for bad in [6, usize::MAX] {
        assert_invalid(dx.model_anim_key_set_type(&model, bad), "key_set_index");
        assert_invalid(
            dx.model_anim_key_set_data_type(&model, bad),
            "key_set_index",
        );
        assert_invalid(
            dx.model_anim_key_set_time_type(&model, bad),
            "key_set_index",
        );
        assert_invalid(dx.model_anim_key_set_data_num(&model, bad), "key_set_index");
        assert_invalid(time(bad, 0), "key_set_index");
        assert_invalid(index(bad, 0.0), "key_set_index");
        assert_invalid(dx.model_anim_key_data(&model, bad, 0), "key_set_index");
        assert_invalid(
            dx.model_anim_key_data_from_time(&model, bad, 0.0),
            "key_set_index",
        );
    }
    for bad in [2, usize::MAX] {
        assert_invalid(time(1, bad), "key_index");
        assert_invalid(dx.model_anim_key_data(&model, 1, bad), "key_index");
    }
    for bad in [f32::NAN, f32::INFINITY] {
        assert_invalid(index(0, bad), "time");
        assert_invalid(dx.model_anim_key_data_from_time(&model, 0, bad), "time");
    }
    dx.end().unwrap();
}

/// 取り付けたものを受け取るすべての関数の結果。
fn call_attached(dx: &Dx, model: &Model, anim: AttachedAnim) -> Vec<Result<(), Error>> {
    vec![
        dx.set_model_attached_anim_time(model, anim, 1.0),
        dx.model_attached_anim_time(model, anim).map(drop),
        dx.model_attached_anim_total_time(model, anim).map(drop),
        dx.set_model_attached_anim_blend_rate(model, anim, 1.0),
        dx.model_attached_anim_blend_rate(model, anim).map(drop),
        dx.set_model_attached_anim_blend_rate_to_frame(model, anim, 0, 1.0, false),
        dx.model_attached_anim_blend_rate_to_frame(model, anim, 0)
            .map(drop),
        dx.set_model_attached_anim_time_to_frame(model, anim, 0, None, false),
        dx.model_attached_anim_time_to_frame(model, anim, 0)
            .map(drop),
        dx.model_attached_anim_index(model, anim).map(drop),
        dx.set_model_attached_anim_use_shape_flag(model, anim, true),
        dx.model_attached_anim_use_shape_flag(model, anim).map(drop),
        dx.model_attached_anim_frame_local_position(model, anim, 0)
            .map(drop),
        dx.model_attached_anim_frame_local_matrix(model, anim, 0)
            .map(drop),
        dx.detach_model_anim(model, anim),
    ]
}

/// アニメーションの情報を調べるすべての関数の結果。
fn call_info(dx: &Dx, model: &Model) -> Vec<Result<(), Error>> {
    vec![
        dx.model_anim_num(model).map(drop),
        dx.model_anim_name(model, 1).map(drop),
        dx.set_model_anim_name(model, 1, "b"),
        dx.search_model_anim(model, "b").map(drop),
        dx.model_anim_total_time(model, 1).map(drop),
        dx.model_anim_target_frame_num(model, 1).map(drop),
        dx.model_anim_target_frame_name(model, 1, 0).map(drop),
        dx.model_anim_target_frame(model, 1, 0).map(drop),
        dx.model_anim_target_frame_key_set_num(model, 1, 0)
            .map(drop),
        dx.model_anim_target_frame_key_set(model, 1, 0, 0).map(drop),
        dx.model_anim_key_set_num(model).map(drop),
        dx.model_anim_key_set_type(model, 0).map(drop),
        dx.model_anim_key_set_data_type(model, 0).map(drop),
        dx.model_anim_key_set_time_type(model, 0).map(drop),
        dx.model_anim_key_set_data_num(model, 0).map(drop),
        dx.model_anim_key_data_time(model, 0, 0).map(drop),
        dx.model_anim_key_data_index_from_time(model, 0, 0.0)
            .map(drop),
        dx.model_anim_key_data(model, 0, 0).map(drop),
        dx.model_anim_key_data_from_time(model, 0, 0.0).map(drop),
    ]
}

#[test]
fn 外したものと別のdxのモデルを拒む() {
    let _lock = common::lock();
    let old = init();
    let old_model = varied(&old);
    let old_anim = old.attach_model_anim(&old_model, 1, None, false).unwrap();
    old.end().unwrap();
    let dx = init();
    let model = varied(&dx);
    let mismatch = Err(Error::HandleOwnerMismatch);
    let results = call_attached(&dx, &old_model, old_anim).into_iter();
    for (index, result) in results.chain(call_info(&dx, &old_model)).enumerate() {
        assert_eq!(result, mismatch, "{index}");
    }
    for (target, source) in [(&old_model, None), (&model, Some(&old_model))] {
        let result = dx.attach_model_anim(target, 1, source, false).map(drop);
        assert_eq!(result, mismatch);
    }

    let anim = dx.attach_model_anim(&model, 1, None, false).unwrap();
    let results = call_attached(&dx, &model, anim).into_iter();
    for (index, result) in results.chain(call_info(&dx, &model)).enumerate() {
        assert_eq!(result, Ok(()), "{index}");
    }
    // 最後に外したので、もう使えない。
    for result in call_attached(&dx, &model, anim) {
        assert_invalid(result, "anim");
    }
    dx.end().unwrap();
}
