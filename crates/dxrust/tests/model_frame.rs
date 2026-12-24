//! モデルのフレームの検索、行列、表示、色、画像の座標の変換の試験。
//!
//! 期待値は、原典の`DxModel.cpp`と`DxModelD3D11.cpp`の処理の順序に従って、手で計算した。色の倍率は、
//! `model_shading.rs`で確かめている、モデル全体の倍率で描いた画面と比べる。

#![cfg(windows)]

mod common;

use std::f64::consts::{FRAC_PI_2, PI};

use common::{
    TempDir,
    assert_pixels,
    graph::{Rgba, clear, screen},
    model::{
        bone,
        f,
        layer,
        load,
        load_with_images,
        polygon,
        set_weights,
        texture,
        textured_polygon,
    },
    scene::{HEIGHT, WIDTH, builder, in_polygon, ortho, painted_bounds, set_ortho_camera, v},
};
use dxrust::{
    ColorData,
    ColorF,
    CoreError,
    Dx,
    Error,
    Float2,
    LightType,
    LoadModelOptions,
    Matrix,
    MatrixD,
    Model,
    SaveMv1Options,
    Vector,
    VectorD,
    testing::Image,
};
use dxrust_model::{AddressMode, Material, SourceFrame, SourceMesh, SourceModel};

const BACK: Rgba = [90, 80, 70, 255];
const RED: Rgba = [255, 0, 0, 255];
const ONE: ColorF = ColorF::new(1.0, 1.0, 1.0, 1.0);
/// 色の成分の絶対値の上限。
const COLOR_LIMIT: f32 = 1_000_000.0;

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx
}

fn material(r: f32, g: f32, b: f32) -> Material {
    Material {
        diffuse: ColorF::new(r, g, b, 1.0),
        ..Default::default()
    }
}

fn frame(name: &str, parent: Option<usize>, translate: Vector) -> SourceFrame {
    SourceFrame {
        name: name.to_owned(),
        parent,
        translate,
        ..Default::default()
    }
}

fn load_frames(dx: &Dx, frames: Vec<SourceFrame>) -> Model {
    load(
        dx,
        SourceModel {
            frames,
            materials: vec![material(1.0, 0.0, 0.0), material(0.0, 1.0, 0.0)],
            ..Default::default()
        },
    )
}

/// 画素の中心を通らない、左右も上下も対称でない三角形。
const SHAPE: [VectorD; 3] = [
    VectorD::new(1.2, 2.3, 0.0),
    VectorD::new(12.1, 2.3, 0.0),
    VectorD::new(1.2, -3.6, 0.0),
];

/// 裏からも見える`SHAPE`。
fn shape() -> SourceMesh {
    let mut mesh = polygon(0, &SHAPE);
    mesh.back_culling = false;
    mesh
}

/// 名前と親子だけのフレーム。
///
/// ```text
/// 0 root ─ 1 arm ─ 2 hand
///        └ 3 leg
/// 4 hand ─ 5 arm
/// 6 root
/// ```
fn tree() -> Vec<SourceFrame> {
    let zero = Vector::new(0.0, 0.0, 0.0);
    [
        ("root", None),
        ("arm", Some(0)),
        ("hand", Some(1)),
        ("leg", Some(0)),
        ("hand", None),
        ("arm", Some(4)),
        ("root", None),
    ]
    .map(|(name, parent)| frame(name, parent, zero))
    .to_vec()
}

#[track_caller]
fn render(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

/// ワールド座標の`polygons`が赤く描かれた画面になることを確かめる。
#[track_caller]
fn assert_polygons(image: &Image, polygons: &[[VectorD; 3]]) {
    let (x0, y0) = (f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0);
    let polygons: Vec<_> = polygons
        .iter()
        .map(|points| points.map(|point| (x0 + point.x, y0 - point.y)))
        .collect();
    let mut painted = vec![0; polygons.len()];
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let mut expected = BACK;
            for (points, painted) in polygons.iter().zip(&mut painted) {
                if in_polygon(points, x, y) {
                    expected = RED;
                    *painted += 1;
                }
            }
            assert_eq!(image.pixel(x, y), expected, "({x}, {y})");
        }
    }
    assert!(painted.iter().all(|&num| num > 4), "画面に映っていない");
}

#[track_caller]
fn assert_matrix(actual: MatrixD, expected: MatrixD) {
    let pairs = (actual.m.as_flattened().iter()).zip(expected.m.as_flattened());
    for (a, e) in pairs {
        assert!((a - e).abs() < 1e-6, "{actual:?} {expected:?}");
    }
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

#[track_caller]
fn assert_not_representable<T: std::fmt::Debug>(result: Result<T, Error>) {
    assert!(
        matches!(result, Err(Error::Core(CoreError::NotRepresentable { .. }))),
        "{result:?}"
    );
}

#[test]
fn フレームの名前と親子を調べる() {
    let _lock = common::lock();
    let dx = init();
    let model = load_frames(&dx, tree());
    assert_eq!(dx.model_frame_num(&model), Ok(7));
    let names = ["root", "arm", "hand", "leg", "hand", "arm", "root"];
    let parents = [None, Some(0), Some(1), Some(0), None, Some(4), None];
    let children: [&[usize]; 7] = [&[1, 3], &[2], &[], &[], &[5], &[], &[]];
    for index in 0..7 {
        assert_eq!(
            dx.model_frame_name(&model, index).as_deref(),
            Ok(names[index])
        );
        assert_eq!(dx.model_frame_parent(&model, index), Ok(parents[index]));
    }
    let all = (children.iter().enumerate())
        .map(|(index, &children)| (Some(index), children))
        .chain([(None, &[0, 4, 6][..])]);
    for (parent, expected) in all {
        assert_eq!(dx.model_frame_child_num(&model, parent), Ok(expected.len()));
        for (child, &expected) in expected.iter().enumerate() {
            assert_eq!(dx.model_frame_child(&model, parent, child), Ok(expected));
        }
        for bad in [expected.len(), usize::MAX] {
            assert_invalid(dx.model_frame_child(&model, parent, bad), "child_index");
        }
    }

    assert_eq!(dx.search_model_frame(&model, "hand"), Ok(Some(2)));
    assert_eq!(dx.search_model_frame(&model, "root"), Ok(Some(0)));
    assert_eq!(dx.search_model_frame(&model, "Hand"), Ok(None));
    let search = |parent, name| dx.search_model_frame_child(&model, parent, name);
    // 子の子も探す。
    assert_eq!(search(Some(0), "hand"), Ok(Some(2)));
    assert_eq!(search(Some(4), "arm"), Ok(Some(5)));
    assert_eq!(search(Some(4), "hand"), Ok(None));
    // 親のないフレームだけを探す。
    assert_eq!(search(None, "hand"), Ok(Some(4)));
    assert_eq!(search(None, "arm"), Ok(None));
    dx.end().unwrap();
}

#[test]
fn フレームのメッシュを調べる() {
    let _lock = common::lock();
    let dx = init();
    let zero = Vector::new(0.0, 0.0, 0.0);
    let mut root = frame("root", None, zero);
    root.meshes = vec![shape()];
    let mut child = frame("child", Some(0), Vector::new(100.0, 0.0, 0.0));
    // 4つの角の面は、2つの三角形になる。
    child.meshes = vec![
        polygon(
            1,
            &[
                v(-1.0, 7.0, 2.0),
                v(3.0, 7.0, 2.0),
                v(3.0, 4.0, 2.0),
                v(-1.0, 4.0, 2.0),
            ],
        ),
        polygon(0, &[v(0.0, 5.0, -8.0), v(1.0, 5.0, 4.0), v(1.0, 4.5, 4.0)]),
    ];
    let model = load_frames(&dx, vec![root, child, frame("empty", None, zero)]);
    let counts = |frame| {
        (
            dx.model_frame_mesh_num(&model, frame).unwrap(),
            dx.model_frame_vertex_num(&model, frame).unwrap(),
            dx.model_frame_triangle_num(&model, frame).unwrap(),
        )
    };
    // 子のフレームのメッシュは含まない。
    assert_eq!(counts(0), (1, 3, 1));
    assert_eq!(counts(1), (2, 7, 3));
    assert_eq!(counts(2), (0, 0, 0));
    assert_eq!(dx.model_frame_mesh(&model, 0, 0), Ok(0));
    assert_eq!(dx.model_frame_mesh(&model, 1, 0), Ok(1));
    assert_eq!(dx.model_frame_mesh(&model, 1, 1), Ok(2));
    for (frame, index) in [(0, 1), (1, 2), (2, 0), (1, usize::MAX)] {
        assert_invalid(dx.model_frame_mesh(&model, frame, index), "index");
    }

    // フレームの座標なので、モデルやフレームの位置は影響しない。
    dx.set_model_position(&model, v(5.0, 6.0, 7.0)).unwrap();
    let max = |frame| dx.model_frame_max_vertex_local_position(&model, frame);
    let min = |frame| dx.model_frame_min_vertex_local_position(&model, frame);
    let avg = |frame| dx.model_frame_avg_vertex_local_position(&model, frame);
    assert_eq!(max(0), Ok(Some(Vector::new(12.1, 2.3, 0.0))));
    assert_eq!(min(0), Ok(Some(Vector::new(1.2, -3.6, 0.0))));
    assert_eq!(max(1), Ok(Some(Vector::new(3.0, 7.0, 4.0))));
    assert_eq!(min(1), Ok(Some(Vector::new(-1.0, 4.0, -8.0))));
    // すべての頂点の平均ではなく、最大値と最小値の中間。
    assert_eq!(avg(1), Ok(Some(Vector::new(1.0, 5.5, -2.0))));
    for position in [max(2), min(2), avg(2)] {
        assert_eq!(position, Ok(None));
    }

    // 和が`f32`の範囲を超える座標の中間。
    let mut far = frame("far", None, zero);
    let (a, b) = (2.0_f32.powi(127), 1.5 * 2.0_f32.powi(127));
    let points = [
        Vector::new(a, -a, a),
        Vector::new(b, -a, b),
        Vector::new(a, -b, b),
    ];
    far.meshes = vec![polygon(0, &points.map(VectorD::from))];
    let model = load_frames(&dx, vec![far]);
    let middle = 1.25 * 2.0_f32.powi(127);
    assert_eq!(
        dx.model_frame_avg_vertex_local_position(&model, 0),
        Ok(Some(Vector::new(middle, -middle, middle)))
    );
    dx.end().unwrap();
}

/// 親子のフレームのモデル。子の拡大率はXだけが2で、位置は親から(4, 5, 6)。
fn chain(dx: &Dx) -> Model {
    let mut root = frame("root", None, Vector::new(1.0, 2.0, 3.0));
    let mut child = frame("child", Some(0), Vector::new(4.0, 5.0, 6.0));
    child.scale = Vector::new(2.0, 1.0, 1.0);
    let mut grandchild = frame("grandchild", Some(1), Vector::new(10.0, 0.0, 0.0));
    let mut free = frame("free", Some(1), Vector::new(20.0, 0.0, 0.0));
    free.ignore_parent_transform = true;
    for frame in [&mut root, &mut child, &mut grandchild, &mut free] {
        frame.meshes = vec![shape()];
    }
    load_frames(dx, vec![root, child, grandchild, free])
}

#[test]
fn フレームの行列を返す() {
    let _lock = common::lock();
    let dx = init();
    let model = chain(&dx);
    let translate = |x, y, z| MatrixD::translation(v(x, y, z));
    let locals = [
        translate(1.0, 2.0, 3.0),
        MatrixD::scaling(v(2.0, 1.0, 1.0)) * translate(4.0, 5.0, 6.0),
        translate(10.0, 0.0, 0.0),
        translate(20.0, 0.0, 0.0),
    ];
    let position = |frame| dx.model_frame_position(&model, frame).unwrap();
    assert_eq!(position(0), v(1.0, 2.0, 3.0));
    assert_eq!(position(1), v(5.0, 7.0, 9.0));
    // 子のXは、親の拡大率が掛かる。
    assert_eq!(position(2), v(25.0, 7.0, 9.0));
    // 親を使わないフレーム。
    assert_eq!(position(3), v(20.0, 0.0, 0.0));
    for (frame, &local) in locals.iter().enumerate() {
        assert_eq!(dx.model_frame_base_local_matrix(&model, frame), Ok(local));
        assert_eq!(dx.model_frame_local_matrix(&model, frame), Ok(local));
    }
    // 位置は`f64`で返す。
    dx.set_model_position(&model, v(1e12, 0.25, 0.0)).unwrap();
    dx.set_model_scale(&model, Vector::new(1.0, 3.0, 1.0))
        .unwrap();
    assert_eq!(position(2), v(1e12 + 25.0, 21.25, 9.0));
    assert_eq!(position(3), v(1e12 + 20.0, 0.25, 0.0));
    let expected = MatrixD::scaling(v(2.0, 3.0, 1.0)) * translate(1e12 + 5.0, 21.25, 9.0);
    assert_eq!(dx.model_frame_local_world_matrix(&model, 1), Ok(expected));
    dx.end().unwrap();
}

#[test]
fn 利用者の行列でフレームを動かす() {
    let _lock = common::lock();
    let dx = init();
    let model = chain(&dx);
    let other = dx.duplicate_model(&model).unwrap();
    // 影響を見やすいように、モデルを動かす。
    dx.set_model_position(&model, v(-20.0, 1.0, 40.0)).unwrap();
    let place = |sx: f64, x: f64, y: f64| SHAPE.map(|p| v(p.x * sx + x, p.y + y, 0.0));
    let check = |expected: [[VectorD; 3]; 4]| {
        for (index, expected) in expected.into_iter().enumerate() {
            let image = render(&dx, || dx.draw_model_frame(&model, index));
            assert_polygons(&image, &[expected]);
        }
    };
    let base = [
        place(1.0, -19.0, 3.0),
        place(2.0, -15.0, 8.0),
        place(2.0, 5.0, 8.0),
        place(1.0, 0.0, 1.0),
    ];
    check(base);

    let base_local = dx.model_frame_base_local_matrix(&model, 1).unwrap();
    // 親の座標への行列。4列目は使わない。
    let mut local = MatrixD::translation(v(3.0, -9.0, 0.0));
    let affine = local;
    for (row, value) in local.m.iter_mut().zip([5.0, 6.0, 7.0, 8.0]) {
        row[3] = value;
    }
    dx.set_model_frame_user_local_matrix(&model, 1, local)
        .unwrap();
    assert_eq!(dx.model_frame_local_matrix(&model, 1), Ok(affine));
    assert_eq!(dx.model_frame_base_local_matrix(&model, 1), Ok(base_local));
    assert_eq!(dx.model_frame_position(&model, 1), Ok(v(-16.0, -6.0, 43.0)));
    let by_local = [
        base[0],
        place(1.0, -16.0, -6.0),
        place(1.0, -6.0, -6.0),
        base[3],
    ];
    check(by_local);

    // ワールド座標への行列は、親の座標への行列がないときに使う。
    let mut world = MatrixD::scaling(v(-1.0, 1.0, 1.0)) * MatrixD::translation(v(18.0, 14.0, 40.0));
    let affine = world;
    world.m[2][3] = 9.0;
    dx.set_model_frame_user_local_world_matrix(&model, 1, world)
        .unwrap();
    check(by_local);
    dx.reset_model_frame_user_local_matrix(&model, 1).unwrap();
    assert_eq!(dx.model_frame_local_matrix(&model, 1), Ok(base_local));
    assert_eq!(dx.model_frame_local_world_matrix(&model, 1), Ok(affine));
    let by_world = [
        base[0],
        place(-1.0, 18.0, 14.0),
        place(-1.0, 8.0, 14.0),
        base[3],
    ];
    check(by_world);
    // モデルを動かしても、行列を設定したフレームと、その子は動かない。
    dx.set_model_position(&model, v(-21.0, 0.0, 40.0)).unwrap();
    check([
        place(1.0, -20.0, 2.0),
        by_world[1],
        by_world[2],
        place(1.0, -1.0, 0.0),
    ]);
    dx.set_model_position(&model, v(-20.0, 1.0, 40.0)).unwrap();
    dx.reset_model_frame_user_local_world_matrix(&model, 1)
        .unwrap();
    check(base);
    // 逆の順で設定しても、親の座標への行列を使う。もう一方を取り消しても残る。
    let world_matrix = affine;
    let set_world = || dx.set_model_frame_user_local_world_matrix(&model, 1, world_matrix);
    set_world().unwrap();
    dx.set_model_frame_user_local_matrix(&model, 1, local)
        .unwrap();
    check(by_local);
    dx.reset_model_frame_user_local_matrix(&model, 1).unwrap();
    check(by_world);
    dx.set_model_frame_user_local_matrix(&model, 1, local)
        .unwrap();
    dx.reset_model_frame_user_local_world_matrix(&model, 1)
        .unwrap();
    check(by_local);
    dx.reset_model_frame_user_local_matrix(&model, 1).unwrap();
    check(base);
    // 設定していなくても、取り消せる。
    dx.reset_model_frame_user_local_matrix(&model, 1).unwrap();
    dx.reset_model_frame_user_local_world_matrix(&model, 1)
        .unwrap();
    check(base);

    // `f32`の行列も渡せる。親を使わないフレームでは、モデルの行列だけを掛ける。
    let matrix = Matrix::translation(Vector::new(6.0, 7.0, 0.0));
    dx.set_model_frame_user_local_matrix(&model, 3, matrix)
        .unwrap();
    check([base[0], base[1], base[2], place(1.0, -14.0, 8.0)]);
    dx.reset_model_frame_user_local_matrix(&model, 3).unwrap();
    dx.set_model_frame_user_local_world_matrix(&model, 0, matrix)
        .unwrap();
    assert_eq!(dx.model_frame_position(&model, 1), Ok(v(10.0, 12.0, 6.0)));

    // 共有するモデルにも、これから複製するモデルにも影響しない。
    for model in [&other, &dx.duplicate_model(&model).unwrap()] {
        assert_eq!(dx.model_frame_position(model, 0), Ok(v(1.0, 2.0, 3.0)));
        assert_eq!(dx.model_frame_position(model, 3), Ok(v(20.0, 0.0, 0.0)));
    }
    dx.end().unwrap();
}

#[test]
fn ボーンのフレームを動かすと頂点が動く() {
    let _lock = common::lock();
    let dx = init();
    let zero = Vector::new(0.0, 0.0, 50.0);
    let mut root = frame("root", None, zero);
    let mut mesh = shape();
    mesh.bones = vec![bone(1, Matrix::IDENTITY), bone(2, Matrix::IDENTITY)];
    set_weights(
        &mut mesh,
        &[&[(0, 1.0)], &[(1, 1.0)], &[(0, 0.5), (1, 0.5)]],
    );
    root.meshes = vec![mesh];
    let origin = Vector::new(0.0, 0.0, 0.0);
    let model = load_frames(
        &dx,
        vec![
            root,
            frame("a", Some(0), origin),
            frame("b", Some(0), origin),
        ],
    );
    assert_polygons(&render(&dx, || dx.draw_model(&model)), &[SHAPE]);
    let b = MatrixD::translation(v(4.0, 8.0, 0.0));
    dx.set_model_frame_user_local_matrix(&model, 2, b).unwrap();
    let moved = [
        SHAPE[0],
        SHAPE[1] + v(4.0, 8.0, 0.0),
        SHAPE[2] + v(2.0, 4.0, 0.0),
    ];
    assert_polygons(&render(&dx, || dx.draw_model(&model)), &[moved]);
    dx.end().unwrap();
}

#[test]
fn 表示しないフレームとその子孫を描かない() {
    let _lock = common::lock();
    let dx = init();
    // 0の子が1、1の子が2。3は別の最上位のフレーム。
    let model = {
        let y = [15.0, -5.0, -5.0, -15.0];
        let parents = [None, Some(0), Some(1), None];
        let frames = (0..4)
            .map(|index| {
                let mut frame = frame("", parents[index], Vector::new(0.0, y[index], 0.0));
                if index == 0 {
                    frame.translate.z = 50.0;
                } else if index == 3 {
                    frame.translate.z = 40.0;
                    frame.visible = false;
                }
                frame.meshes = vec![shape()];
                frame
            })
            .collect();
        load_frames(&dx, frames)
    };
    let place = |y: f64| SHAPE.map(|p| v(p.x, p.y + y, 0.0));
    let places = [place(15.0), place(10.0), place(5.0), place(-15.0)];
    let check = |model: &Model, expected: &[usize]| {
        let shown: Vec<_> = expected.iter().map(|&index| places[index]).collect();
        assert_polygons(&render(&dx, || dx.draw_model(model)), &shown);
        for (index, &place) in places.iter().enumerate() {
            let shown = if expected.contains(&index) {
                vec![place]
            } else {
                Vec::new()
            };
            assert_polygons(&render(&dx, || dx.draw_model_frame(model, index)), &shown);
            assert_polygons(&render(&dx, || dx.draw_model_mesh(model, index)), &shown);
        }
    };
    let visible = |model: &Model| [0, 1, 2, 3].map(|i| dx.model_frame_visible(model, i).unwrap());
    // ファイルに記録された、表示しない設定から始まる。
    assert_eq!(visible(&model), [true, true, true, false]);
    check(&model, &[0, 1, 2]);
    dx.set_model_frame_visible(&model, 3, true).unwrap();
    dx.set_model_frame_visible(&model, 1, false).unwrap();
    // 子の設定は変わらないが、描かない。
    assert_eq!(visible(&model), [true, false, true, true]);
    check(&model, &[0, 3]);
    dx.set_model_frame_visible(&model, 1, true).unwrap();
    dx.set_model_frame_visible(&model, 0, false).unwrap();
    check(&model, &[3]);
    dx.set_model_visible(&model, false).unwrap();
    assert_eq!(visible(&model), [false, true, true, true]);
    check(&model, &[]);
    dx.set_model_visible(&model, true).unwrap();
    dx.set_model_frame_visible(&model, 0, true).unwrap();
    check(&model, &[0, 1, 2, 3]);

    // 初めに表示するかの設定は、共有するモデルで変わるが、もうあるモデルの表示は変わらない。
    let shared = dx.duplicate_model(&model).unwrap();
    let base = |model: &Model| {
        [0, 1, 2, 3].map(|index| dx.model_frame_base_visible(model, index).unwrap())
    };
    let clone = dx.create_clone_model(&model).unwrap();
    assert_eq!(base(&shared), [true, true, true, false]);
    assert_eq!(visible(&shared), [true, true, true, false]);
    dx.set_model_frame_base_visible(&shared, 3, true).unwrap();
    dx.set_model_frame_base_visible(&shared, 2, false).unwrap();
    for model in [&shared, &model] {
        assert_eq!(base(model), [true, true, false, true]);
    }
    assert_eq!(base(&clone), [true, true, true, false]);
    assert_eq!(visible(&model), [true; 4]);
    assert_eq!(visible(&shared), [true, true, true, false]);
    check(&model, &[0, 1, 2, 3]);
    for new in [
        dx.duplicate_model(&model).unwrap(),
        dx.create_clone_model(&model).unwrap(),
    ] {
        assert_eq!(visible(&new), [true, true, false, true]);
        assert_eq!(base(&new), [true, true, false, true]);
        check(&new, &[0, 1, 3]);
    }
    // ファイルにも保存する。モデルごとの表示の設定は保存しない。
    let dir = TempDir::new();
    let path = dir.0.join("model.mv1");
    dx.set_model_frame_visible(&model, 0, false).unwrap();
    dx.save_model_to_mv1_file(&model, &path, None, &SaveMv1Options::default())
        .unwrap();
    let saved = dx
        .load_model_with_options(&path, &LoadModelOptions::default())
        .unwrap();
    assert_eq!(visible(&saved), [true, true, false, true]);
    dx.end().unwrap();
}

type SetColor = fn(&Dx, &Model, usize, ColorF) -> Result<(), Error>;
type GetColor = fn(&Dx, &Model, usize) -> Result<ColorF, Error>;
type SetModelColor = fn(&Dx, &Model, ColorF) -> Result<(), Error>;

/// 色の倍率の関数と、同じ色のモデル全体の倍率の関数。
const COLOR_SCALES: [(SetColor, GetColor, SetModelColor); 4] = [
    (
        Dx::set_model_frame_diffuse_color_scale,
        Dx::model_frame_diffuse_color_scale,
        Dx::set_model_diffuse_color_scale,
    ),
    (
        Dx::set_model_frame_specular_color_scale,
        Dx::model_frame_specular_color_scale,
        Dx::set_model_specular_color_scale,
    ),
    (
        Dx::set_model_frame_emissive_color_scale,
        Dx::model_frame_emissive_color_scale,
        Dx::set_model_emissive_color_scale,
    ),
    (
        Dx::set_model_frame_ambient_color_scale,
        Dx::model_frame_ambient_color_scale,
        Dx::set_model_ambient_color_scale,
    ),
];

/// `(left, top)`から`(right, bottom)`までの長方形。
fn rect(left: f64, top: f64, right: f64, bottom: f64) -> [VectorD; 4] {
    [
        ortho(left, top, 0.0),
        ortho(right, top, 0.0),
        ortho(right, bottom, 0.0),
        ortho(left, bottom, 0.0),
    ]
}

/// 0番のフレームの子が1番、その子が2番で、画面を縦に3つに分けて描くモデル。
fn stripes(dx: &Dx) -> Model {
    let frames = (0..3_usize)
        .map(|index| {
            let z = if index == 0 { 50.0 } else { 0.0 };
            let parent = index.checked_sub(1);
            let mut frame = frame("", parent, Vector::new(0.0, 0.0, z));
            let left = index as f64 * 20.0;
            frame.meshes = vec![polygon(0, &rect(left, 0.0, left + 20.0, 48.0))];
            frame
        })
        .collect();
    load(
        dx,
        SourceModel {
            frames,
            materials: vec![Material {
                diffuse: ColorF::new(0.8, 0.6, 0.4, 1.0),
                ambient: ColorF::new(0.3, 0.5, 0.7, 1.0),
                specular: ColorF::new(0.2, 0.3, 0.4, 1.0),
                emissive: ColorF::new(0.2, 0.1, 0.3, 1.0),
                power: 1.0,
                ..Default::default()
            }],
            ..Default::default()
        },
    )
}

/// `index`番目の縞の中の画素。
fn stripe_pixel(image: &Image, index: u32) -> Rgba {
    image.pixel(index * 20 + 10, 20)
}

#[test]
fn 色の倍率と不透明度を祖先のフレームとモデルに掛ける() {
    let _lock = common::lock();
    let dx = init();
    let model = stripes(&dx);
    let reference = dx.duplicate_model(&model).unwrap();
    dx.set_use_lighting(true);
    // すべての色が結果に表れる明るさにする。
    dx.change_light_type_dir(Vector::new(0.0, 0.0, 1.0))
        .unwrap();
    assert_eq!(dx.light_type(), LightType::Directional);
    dx.set_light_dif_color(ColorF::new(0.5, 0.5, 0.5, 0.0))
        .unwrap();
    dx.set_light_spc_color(ColorF::new(0.5, 0.5, 0.5, 0.0))
        .unwrap();
    dx.set_light_amb_color(ColorF::new(0.5, 0.5, 0.5, 0.0))
        .unwrap();
    let draw = |model: &Model| render(&dx, || dx.draw_model(model));
    let plain = draw(&model);
    // 掛けた値に丸めの誤差がないように、2のべき乗を使う。
    let scale = |r, g, b| ColorF::new(r, g, b, 1.0);
    let products = [
        scale(0.5, 1.0, 1.0),
        scale(0.5, 0.25, 1.0),
        scale(0.5, 0.25, 0.5),
    ];
    for (kind, (set, _, set_model)) in COLOR_SCALES.into_iter().enumerate() {
        set_model(&dx, &model, scale(0.5, 1.0, 1.0)).unwrap();
        set(&dx, &model, 1, scale(1.0, 0.25, 1.0)).unwrap();
        set(&dx, &model, 2, scale(1.0, 1.0, 0.5)).unwrap();
        let actual = draw(&model);
        for (index, product) in products.into_iter().enumerate() {
            set_model(&dx, &reference, product).unwrap();
            let expected = stripe_pixel(&draw(&reference), index as u32);
            assert_eq!(
                stripe_pixel(&actual, index as u32),
                expected,
                "{kind} {index}"
            );
            // 掛けた成分だけが暗くなる。
            let before = stripe_pixel(&plain, index as u32);
            let darker = [0, 1, 2].map(|i| expected[i] < before[i]);
            assert_eq!(darker, [true, index >= 1, index >= 2], "{kind} {index}");
        }
        set_model(&dx, &model, ONE).unwrap();
        set_model(&dx, &reference, ONE).unwrap();
        for index in 1..3 {
            set(&dx, &model, index, ONE).unwrap();
        }
        assert_pixels(&draw(&model), |x, y| plain.pixel(x, y));
    }

    dx.set_model_opacity_rate(&model, 0.5).unwrap();
    dx.set_model_frame_opacity_rate(&model, 1, 0.5).unwrap();
    dx.set_model_frame_opacity_rate(&model, 2, 0.25).unwrap();
    let actual = draw(&model);
    for (index, rate) in [0.5, 0.25, 0.0625].into_iter().enumerate() {
        dx.set_model_opacity_rate(&reference, rate).unwrap();
        let expected = stripe_pixel(&draw(&reference), index as u32);
        assert_eq!(stripe_pixel(&actual, index as u32), expected, "{index}");
        assert_ne!(expected, stripe_pixel(&plain, index as u32));
        assert_ne!(expected, BACK);
    }
    dx.end().unwrap();
}

#[test]
fn 設定した値をモデルとフレームごとに返す() {
    let _lock = common::lock();
    let dx = init();
    let other = stripes(&dx);
    let model = dx.duplicate_model(&other).unwrap();
    let assert_default = |model: &Model, frame| {
        for (_, get, _) in COLOR_SCALES {
            assert_eq!(get(&dx, model, frame), Ok(ONE));
        }
        assert_eq!(dx.model_frame_opacity_rate(model, frame), Ok(1.0));
        assert_eq!(dx.model_frame_visible(model, frame), Ok(true));
    };
    let color = |kind: usize| ColorF::new(kind as f32, -1.0, COLOR_LIMIT, 0.5);
    for (kind, (set, ..)) in COLOR_SCALES.into_iter().enumerate() {
        set(&dx, &model, 1, color(kind)).unwrap();
    }
    for (kind, (_, get, _)) in COLOR_SCALES.into_iter().enumerate() {
        assert_eq!(get(&dx, &model, 1), Ok(color(kind)));
    }
    for (rate, expected) in [
        (0.25, 0.25),
        (0.0, 0.0),
        (-0.5, 0.0),
        (1.5, 1.0),
        (f32::INFINITY, 1.0),
        (f32::NEG_INFINITY, 0.0),
        (0.75, 0.75),
    ] {
        dx.set_model_frame_opacity_rate(&model, 1, rate).unwrap();
        assert_eq!(
            dx.model_frame_opacity_rate(&model, 1),
            Ok(expected),
            "{rate}"
        );
    }
    // モデル全体、ほかのフレーム、ほかのモデルには影響しない。
    assert_eq!(dx.model_opacity_rate(&model), Ok(1.0));
    assert_eq!(dx.model_diffuse_color_scale(&model), Ok(ONE));
    assert_default(&model, 0);
    assert_default(&model, 2);
    for model in [
        &other,
        &dx.duplicate_model(&model).unwrap(),
        &dx.create_clone_model(&model).unwrap(),
    ] {
        assert_default(model, 1);
    }
    dx.end().unwrap();
}

#[test]
fn 半透明の部分があるかをフレームごとに返す() {
    let _lock = common::lock();
    let dx = init();
    // 0の子が1と3、1の子が2。メッシュは、2と3と4だけにある。
    let parents = [None, Some(0), Some(1), Some(0), None];
    let frames = |has_glass: bool| {
        (0..5)
            .map(|index| {
                let mut frame = frame("", parents[index], Vector::new(0.0, 0.0, 0.0));
                if index >= 2 {
                    let material = usize::from(has_glass && index == 2);
                    frame.meshes = vec![polygon(material, &SHAPE)];
                }
                frame
            })
            .collect::<Vec<_>>()
    };
    let load = |has_glass| {
        let mut glass = material(0.0, 0.0, 1.0);
        glass.diffuse.a = 0.5;
        load(
            &dx,
            SourceModel {
                frames: frames(has_glass),
                materials: vec![material(1.0, 0.0, 0.0), glass],
                ..Default::default()
            },
        )
    };
    let states = |model: &Model| {
        [0, 1, 2, 3, 4].map(|frame| dx.model_frame_semi_trans_state(model, frame).unwrap())
    };
    // 子孫のメッシュを調べる。
    assert_eq!(states(&load(true)), [true, true, true, false, false]);
    let model = load(false);
    assert_eq!(states(&model), [false; 5]);
    assert_eq!(dx.model_semi_trans_state(&model), Ok(false));
    // 祖先に設定した値も、メッシュに影響する。
    dx.set_model_frame_opacity_rate(&model, 1, 0.5).unwrap();
    assert_eq!(states(&model), [true, true, true, false, false]);
    assert_eq!(dx.model_semi_trans_state(&model), Ok(true));
    dx.set_model_frame_opacity_rate(&model, 1, 1.0).unwrap();
    let half = ColorF::new(1.0, 1.0, 1.0, 0.5);
    dx.set_model_frame_diffuse_color_scale(&model, 0, half)
        .unwrap();
    assert_eq!(states(&model), [true, true, true, true, false]);
    // 表示しなくても変わらない。
    dx.set_model_frame_visible(&model, 0, false).unwrap();
    assert_eq!(states(&model), [true, true, true, true, false]);
    dx.set_model_frame_diffuse_color_scale(&model, 0, ONE)
        .unwrap();
    assert_eq!(states(&model), [false; 5]);
    dx.set_model_opacity_rate(&model, 0.5).unwrap();
    assert_eq!(states(&model), [true; 5]);
    dx.end().unwrap();
}

/// 4×2画素の、すべて違う色。
const PATTERN: [Rgba; 8] = [
    [10, 20, 30, 255],
    [60, 20, 200, 255],
    [110, 220, 40, 255],
    [160, 90, 10, 255],
    [210, 40, 90, 255],
    [30, 130, 170, 255],
    [80, 250, 250, 255],
    [250, 180, 120, 255],
];

/// 画面の左半分を0番、右半分をその子の1番のフレームで、同じ画像を1枚ずつ貼るモデル。画像は繰り返す。
fn textured(dx: &Dx, scale: [f32; 2]) -> Model {
    let half = |parent, left: f64| {
        let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let points: Vec<_> = (rect(left, 0.0, left + 32.0, 48.0).into_iter())
            .zip(uvs)
            .collect();
        let mut frame = frame("", parent, Vector::new(0.0, 0.0, 0.0));
        frame.meshes = vec![textured_polygon(0, &points)];
        frame
    };
    let mut mapped = material(1.0, 1.0, 1.0);
    mapped.diffuse_layers = vec![layer(0)];
    let source = SourceModel {
        frames: vec![half(None, 0.0), half(Some(0), 32.0)],
        materials: vec![mapped],
        textures: vec![dxrust_model::Texture {
            address_mode_u: AddressMode::Wrap,
            address_mode_v: AddressMode::Wrap,
            scale,
            ..texture("a")
        }],
        ..Default::default()
    };
    load_with_images(dx, source, &[("a", ColorData::XRGB8, 4, &PATTERN)])
}

/// 左半分と右半分の画像の座標が、それぞれ`left`と`right`で変換されていることを確かめる。
#[track_caller]
fn assert_mapped(
    image: &Image,
    left: impl Fn(f64, f64) -> (f64, f64),
    right: impl Fn(f64, f64) -> (f64, f64),
) {
    let mut skipped = 0;
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let u = (f64::from(x % 32) + 0.5) / 32.0;
            let v = (f64::from(y) + 0.5) / 48.0;
            let (u, v) = if x < 32 { left(u, v) } else { right(u, v) };
            let (tx, ty) = (u * 4.0, v * 2.0);
            // 画像の画素の境目では、丸めの誤差で、どちらの色にもなりうる。
            if (tx - tx.round()).abs() < 1e-3 || (ty - ty.round()).abs() < 1e-3 {
                skipped += 1;
                continue;
            }
            let (tx, ty) = (tx.floor().rem_euclid(4.0), ty.floor().rem_euclid(2.0));
            let expected = PATTERN[ty as usize * 4 + tx as usize];
            assert_eq!(image.pixel(x, y), expected, "({x}, {y})");
        }
    }
    assert!(skipped < WIDTH * HEIGHT / 50, "{skipped}");
}

fn uv(u: f32, v: f32) -> Float2 {
    Float2 { u, v }
}

#[test]
fn 画像の座標をフレームごとに変換する() {
    let _lock = common::lock();
    let dx = init();
    dx.set_camera_near_far(-1.0, 100.0).unwrap();
    let model = textured(&dx, [1.0, 1.0]);
    let other = dx.duplicate_model(&model).unwrap();
    let draw = |model: &Model| render(&dx, || dx.draw_model(model));
    let same = |u: f64, v: f64| (u, v);
    assert_mapped(&draw(&model), same, same);
    // 3D描画の設定は使わない。
    dx.set_texture_address_transform_matrix(MatrixD::scaling(v(3.0, 3.0, 1.0)))
        .unwrap();
    assert_mapped(&draw(&model), same, same);

    // 中心の周りに回し、平行移動してから、拡大する。
    let rotation = 0.3_f64;
    let transform = |u: f64, v: f64| {
        let (sin, cos) = f64::from(rotation as f32).sin_cos();
        let (u, v) = (u - 0.25, v - 0.75);
        let (u, v) = (u * cos - v * sin, u * sin + v * cos);
        ((u + 0.25 + 0.125) * 1.5, (v + 0.75 - 0.375) * 2.5)
    };
    dx.set_model_frame_texture_address_transform(
        &model,
        0,
        uv(0.125, -0.375),
        uv(1.5, 2.5),
        uv(0.25, 0.75),
        rotation as f32,
    )
    .unwrap();
    // 子のフレームと、ほかのモデルには影響しない。
    assert_mapped(&draw(&model), transform, same);
    assert_mapped(&draw(&other), same, same);
    assert_mapped(&draw(&dx.duplicate_model(&model).unwrap()), same, same);
    assert_mapped(
        &render(&dx, || {
            dx.draw_model_frame(&model, 0)?;
            dx.draw_model_frame(&other, 1)
        }),
        transform,
        same,
    );

    // 行列では、3行目と4行目の両方を、平行移動に使う。
    let mut matrix = MatrixD::IDENTITY;
    matrix.m[0] = [1.25, 0.5, 9.0, 9.0];
    matrix.m[1] = [-0.75, 2.0, 9.0, 9.0];
    matrix.m[2] = [0.125, 0.25, 9.0, 9.0];
    matrix.m[3] = [0.0625, 0.375, 9.0, 9.0];
    dx.set_model_frame_texture_address_transform_matrix(&model, 1, matrix)
        .unwrap();
    let by_matrix = |u: f64, v: f64| (u * 1.25 - v * 0.75 + 0.1875, u * 0.5 + v * 2.0 + 0.625);
    assert_mapped(&draw(&model), transform, by_matrix);
    dx.reset_model_frame_texture_address_transform(&model, 0)
        .unwrap();
    assert_mapped(&draw(&model), same, by_matrix);
    // 何も変えない値を設定すると、前の設定を取り消す。
    dx.set_model_frame_texture_address_transform(
        &model,
        1,
        uv(0.0, 0.0),
        uv(1.0, 1.0),
        uv(0.5, 0.5),
        0.0,
    )
    .unwrap();
    assert_mapped(&draw(&model), same, same);

    // テクスチャの倍率を掛けてから、変換する。
    let model = textured(&dx, [2.0, 0.5]);
    dx.set_model_frame_texture_address_transform_matrix(&model, 1, matrix)
        .unwrap();
    let scaled = |u: f64, v: f64| (u * 2.0, v * 0.5);
    assert_mapped(&draw(&model), scaled, |u, v| by_matrix(u * 2.0, v * 0.5));
    dx.end().unwrap();
}

#[test]
fn 初めの行列は回転も含む() {
    let _lock = common::lock();
    let dx = init();
    let mut root = frame("root", None, Vector::new(3.0, 0.0, 50.0));
    root.rotate = f(v(0.0, 0.0, FRAC_PI_2));
    let mut child = frame("child", Some(0), Vector::new(5.0, 0.0, 0.0));
    child.rotate = f(v(0.0, 0.0, PI));
    child.meshes = vec![shape()];
    let model = load_frames(&dx, vec![root, child]);
    let base = dx.model_frame_base_local_matrix(&model, 1).unwrap();
    assert_matrix(
        base,
        MatrixD::rotation_z(PI) * MatrixD::translation(v(5.0, 0.0, 0.0)),
    );
    // 親の回転で、子のXがYに移る。
    let world = dx.model_frame_local_world_matrix(&model, 1).unwrap();
    assert_matrix(
        world,
        MatrixD::rotation_z(-FRAC_PI_2) * MatrixD::translation(v(3.0, 5.0, 50.0)),
    );
    let points = SHAPE.map(|p| v(p.y + 3.0, -p.x + 5.0, 0.0));
    assert_polygons(&render(&dx, || dx.draw_model(&model)), &[points]);
    // 取得した行列を掛け直すと、同じ場所になる。
    dx.set_model_frame_user_local_matrix(&model, 1, base)
        .unwrap();
    assert_polygons(&render(&dx, || dx.draw_model(&model)), &[points]);
    dx.end().unwrap();
}

/// 行列への変換の中で、利用者の型がモデルを使う。
struct UsesModel<'a>(&'a Dx, &'a Model, MatrixD);

impl From<UsesModel<'_>> for MatrixD {
    fn from(UsesModel(dx, model, matrix): UsesModel<'_>) -> Self {
        dx.set_model_frame_visible(model, 0, true).unwrap();
        dx.model_frame_base_local_matrix(model, 0).unwrap() * matrix
    }
}

#[test]
fn 行列への変換の中でモデルを使える() {
    let _lock = common::lock();
    let dx = init();
    let model = load_frames(&dx, vec![frame("", None, Vector::new(0.0, 0.0, 0.0))]);
    let local = MatrixD::translation(v(1.0, 2.0, 3.0));
    let world = MatrixD::translation(v(4.0, 5.0, 6.0));
    let uses_model = |matrix| UsesModel(&dx, &model, matrix);
    dx.set_model_frame_user_local_world_matrix(&model, 0, uses_model(world))
        .unwrap();
    assert_eq!(dx.model_frame_local_world_matrix(&model, 0), Ok(world));
    dx.set_model_frame_user_local_matrix(&model, 0, uses_model(local))
        .unwrap();
    assert_eq!(dx.model_frame_local_matrix(&model, 0), Ok(local));
    dx.set_model_frame_texture_address_transform_matrix(&model, 0, uses_model(local))
        .unwrap();
    dx.end().unwrap();
}

/// すべての関数を呼び、名前と結果を返す。値の引数は正しい。
fn call_all(dx: &Dx, model: &Model, frame: usize) -> Vec<(&'static str, Result<(), Error>)> {
    let identity = MatrixD::IDENTITY;
    let (zero, one) = (uv(0.0, 0.0), uv(1.0, 1.0));
    let mut results = vec![
        (
            "parent",
            dx.search_model_frame_child(model, Some(frame), "")
                .map(drop),
        ),
        (
            "parent",
            dx.model_frame_child_num(model, Some(frame)).map(drop),
        ),
        (
            "parent",
            dx.model_frame_child(model, Some(frame), 0).map(drop),
        ),
    ];
    let with_index = [
        dx.model_frame_name(model, frame).map(drop),
        dx.model_frame_parent(model, frame).map(drop),
        dx.model_frame_mesh_num(model, frame).map(drop),
        dx.model_frame_mesh(model, frame, 0).map(drop),
        dx.model_frame_vertex_num(model, frame).map(drop),
        dx.model_frame_triangle_num(model, frame).map(drop),
        dx.model_frame_max_vertex_local_position(model, frame)
            .map(drop),
        dx.model_frame_min_vertex_local_position(model, frame)
            .map(drop),
        dx.model_frame_avg_vertex_local_position(model, frame)
            .map(drop),
        dx.model_frame_position(model, frame).map(drop),
        dx.model_frame_base_local_matrix(model, frame).map(drop),
        dx.model_frame_local_matrix(model, frame).map(drop),
        dx.model_frame_local_world_matrix(model, frame).map(drop),
        dx.set_model_frame_user_local_matrix(model, frame, identity),
        dx.reset_model_frame_user_local_matrix(model, frame),
        dx.set_model_frame_user_local_world_matrix(model, frame, identity),
        dx.reset_model_frame_user_local_world_matrix(model, frame),
        dx.set_model_frame_visible(model, frame, true),
        dx.model_frame_visible(model, frame).map(drop),
        dx.set_model_frame_base_visible(model, frame, true),
        dx.model_frame_base_visible(model, frame).map(drop),
        dx.set_model_frame_opacity_rate(model, frame, 1.0),
        dx.model_frame_opacity_rate(model, frame).map(drop),
        dx.model_frame_semi_trans_state(model, frame).map(drop),
        dx.set_model_frame_texture_address_transform(model, frame, zero, one, zero, 0.0),
        dx.set_model_frame_texture_address_transform_matrix(model, frame, identity),
        dx.reset_model_frame_texture_address_transform(model, frame),
    ];
    results.extend(with_index.map(|result| ("frame_index", result)));
    for (set, get, _) in COLOR_SCALES {
        results.push(("frame_index", set(dx, model, frame, ONE)));
        results.push(("frame_index", get(dx, model, frame).map(drop)));
    }
    results
}

#[test]
fn ない番号のフレームと別のdxのモデルを拒む() {
    let _lock = common::lock();
    let old = init();
    let old_model = stripes(&old);
    old.end().unwrap();
    let dx = init();
    let model = stripes(&dx);
    for frame in [3, usize::MAX] {
        for (index, (name, result)) in call_all(&dx, &model, frame).into_iter().enumerate() {
            match result {
                Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) => {
                    assert_eq!(actual, name, "{index}");
                }
                result => panic!("{index} {result:?}"),
            }
        }
    }
    for (index, (_, result)) in call_all(&dx, &old_model, 0).into_iter().enumerate() {
        assert_eq!(result, Err(Error::HandleOwnerMismatch), "{index}");
    }
    for result in [
        dx.model_frame_num(&old_model).map(drop),
        dx.search_model_frame(&old_model, "").map(drop),
        dx.search_model_frame_child(&old_model, None, "").map(drop),
        dx.model_frame_child_num(&old_model, None).map(drop),
        dx.model_frame_child(&old_model, None, 0).map(drop),
    ] {
        assert_eq!(result, Err(Error::HandleOwnerMismatch));
    }
    // 最後の番号は使える。
    for (index, (_, result)) in call_all(&dx, &model, 1).into_iter().enumerate() {
        assert_eq!(result, Ok(()), "{index}");
    }
    assert_eq!(dx.model_frame_parent(&model, 2), Ok(Some(1)));
    dx.end().unwrap();
}

#[test]
fn 正しくない値を拒んで設定を変えない() {
    let _lock = common::lock();
    let dx = init();
    let model = textured(&dx, [1.0, 1.0]);
    dx.set_camera_near_far(-1.0, 100.0).unwrap();
    // 失敗したときに、既定値に戻る誤りも見つけられるように、初めに別の値にする。
    let local = MatrixD::translation(v(1.0, 2.0, 3.0));
    let world = MatrixD::translation(v(4.0, -5.0, 6.0));
    let half = ColorF::new(0.5, 0.75, 0.25, 0.5);
    dx.set_model_frame_user_local_matrix(&model, 0, local)
        .unwrap();
    dx.set_model_frame_user_local_world_matrix(&model, 1, world)
        .unwrap();
    let uv_matrix = MatrixD::scaling(v(2.0, 3.0, 1.0));
    dx.set_model_frame_texture_address_transform_matrix(&model, 0, uv_matrix)
        .unwrap();
    for (set, ..) in COLOR_SCALES {
        set(&dx, &model, 0, half).unwrap();
    }
    dx.set_model_frame_opacity_rate(&model, 0, 0.5).unwrap();
    let before = render(&dx, || dx.draw_model(&model));
    let (zero, one) = (uv(0.0, 0.0), uv(1.0, 1.0));
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for index in 0..16 {
            let mut matrix = MatrixD::IDENTITY;
            matrix.m[index / 4][index % 4] = bad.into();
            for result in [
                dx.set_model_frame_user_local_matrix(&model, 0, matrix),
                dx.set_model_frame_user_local_world_matrix(&model, 1, matrix),
                dx.set_model_frame_texture_address_transform_matrix(&model, 0, matrix),
            ] {
                assert_invalid(result, "matrix");
            }
        }
        let set = |translation, scale, center, rotation| {
            dx.set_model_frame_texture_address_transform(
                &model,
                0,
                translation,
                scale,
                center,
                rotation,
            )
        };
        for value in [uv(bad, 0.0), uv(0.0, bad)] {
            assert_invalid(set(value, one, zero, 0.0), "translation");
            assert_invalid(set(zero, value, zero, 0.0), "scale");
            assert_invalid(set(zero, one, value, 0.0), "rotation_center");
        }
        assert_invalid(set(zero, one, zero, bad), "rotation");
    }
    for bad in [
        f32::NAN,
        f32::INFINITY,
        COLOR_LIMIT.next_up(),
        -COLOR_LIMIT.next_up(),
    ] {
        for (set, ..) in COLOR_SCALES {
            for index in 0..4 {
                let mut color = [1.0; 4];
                color[index] = bad;
                let [r, g, b, a] = color;
                assert_invalid(set(&dx, &model, 0, ColorF::new(r, g, b, a)), "scale");
            }
        }
    }
    assert_invalid(dx.set_model_frame_opacity_rate(&model, 0, f32::NAN), "rate");
    // `f32`で表せない係数。
    let huge = uv(f32::MAX, f32::MAX);
    let result = dx.set_model_frame_texture_address_transform(&model, 0, huge, huge, zero, 0.0);
    assert_not_representable(result);
    let scaling = MatrixD::scaling(v(1e39, 1.0, 1.0));
    assert_not_representable(
        dx.set_model_frame_texture_address_transform_matrix(&model, 0, scaling),
    );
    for (_, get, _) in COLOR_SCALES {
        assert_eq!(get(&dx, &model, 0), Ok(half));
    }
    assert_eq!(dx.model_frame_opacity_rate(&model, 0), Ok(0.5));
    assert_eq!(dx.model_frame_local_matrix(&model, 0), Ok(local));
    assert_eq!(dx.model_frame_local_world_matrix(&model, 1), Ok(world));
    let after = render(&dx, || dx.draw_model(&model));
    assert!(painted_bounds(&after, BACK).is_some());
    assert_pixels(&after, |x, y| before.pixel(x, y));

    // 掛け合わせた結果が`f64`で表せない行列。描くこともできない。
    dx.reset_model_frame_user_local_world_matrix(&model, 1)
        .unwrap();
    let scaling = MatrixD::scaling(v(1e200, 1.0, 1.0));
    dx.set_model_frame_user_local_matrix(&model, 0, scaling)
        .unwrap();
    dx.set_model_frame_user_local_matrix(&model, 1, scaling)
        .unwrap();
    assert_eq!(dx.model_frame_local_world_matrix(&model, 0), Ok(scaling));
    assert_not_representable(dx.model_frame_local_world_matrix(&model, 1));
    assert_not_representable(dx.model_frame_position(&model, 1));
    assert_invalid(dx.draw_model(&model), "model");
    // 平行移動だけが表せない。
    let far = MatrixD::translation(v(1e200, 0.0, 0.0));
    dx.set_model_frame_user_local_matrix(&model, 1, far)
        .unwrap();
    assert_not_representable(dx.model_frame_local_world_matrix(&model, 1));
    assert_not_representable(dx.model_frame_position(&model, 1));
    dx.end().unwrap();
}
