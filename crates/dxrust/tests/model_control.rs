//! モデルの位置、向き、大きさ、色、描き方の設定を読み書きする試験。
//!
//! 期待値は、設定した値と、原典の`DxModel.cpp`の既定値と計算の順序から決めた。描いた結果は`model_draw.rs`などで確かめる。

#![cfg(windows)]

mod common;

use std::f64::consts::{FRAC_PI_2, PI};

use common::{
    assert_pixels,
    graph::{clear, screen},
    model::{load, polygon, source},
    scene::{builder, set_ortho_camera, v},
};
use dxrust::{
    CmpType,
    ColorF,
    CoreError,
    DrawMode,
    Dx,
    Error,
    Matrix,
    MatrixD,
    MeshCategory,
    Model,
    ModelDrawMode,
    SemiTransDrawMode,
    Vector,
    VectorD,
};
use dxrust_model::Material;

const CATEGORIES: [MeshCategory; 3] = [
    MeshCategory::Normal,
    MeshCategory::Outline,
    MeshCategory::OutlineOrigShader,
];
const ONE: ColorF = ColorF::new(1.0, 1.0, 1.0, 1.0);
/// 色の成分の絶対値の上限。
const COLOR_LIMIT: f32 = 1_000_000.0;

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx
}

/// 画面の中央の、白い正方形のモデル。
fn square(dx: &Dx) -> Model {
    let points = [
        v(-5.0, 5.0, 50.0),
        v(5.0, 5.0, 50.0),
        v(5.0, -5.0, 50.0),
        v(-5.0, -5.0, 50.0),
    ];
    let white = Material {
        diffuse: ONE,
        ..Default::default()
    };
    load(dx, source(vec![polygon(0, &points)], vec![white]))
}

#[track_caller]
fn assert_near(actual: VectorD, expected: VectorD) {
    let difference = actual - expected;
    assert!(
        difference.dot(difference) < 1e-12,
        "{actual:?} {expected:?}"
    );
}

#[track_caller]
fn assert_matrix(actual: MatrixD, expected: MatrixD) {
    for (a, e) in actual
        .m
        .as_flattened()
        .iter()
        .zip(expected.m.as_flattened())
    {
        assert!((a - e).abs() < 1e-6, "{actual:?} {expected:?}");
    }
}

#[track_caller]
fn assert_invalid(result: Result<(), Error>, name: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) => {
            assert_eq!(actual, name);
        }
        result => panic!("{name} {result:?}"),
    }
}

type SetColor = fn(&Dx, &Model, ColorF) -> Result<(), Error>;
type GetColor = fn(&Dx, &Model) -> Result<ColorF, Error>;

/// 色の倍率の関数。
const COLOR_SCALES: [(SetColor, GetColor); 4] = [
    (
        Dx::set_model_diffuse_color_scale,
        Dx::model_diffuse_color_scale,
    ),
    (
        Dx::set_model_specular_color_scale,
        Dx::model_specular_color_scale,
    ),
    (
        Dx::set_model_emissive_color_scale,
        Dx::model_emissive_color_scale,
    ),
    (
        Dx::set_model_ambient_color_scale,
        Dx::model_ambient_color_scale,
    ),
];

#[track_caller]
fn assert_default(dx: &Dx, model: &Model) {
    let zero = v(0.0, 0.0, 0.0);
    assert_eq!(dx.model_position(model), Ok(zero));
    assert_eq!(dx.model_scale(model), Ok(Vector::new(1.0, 1.0, 1.0)));
    assert_eq!(dx.model_rotation_xyz(model), Ok(Vector::new(0.0, 0.0, 0.0)));
    assert_eq!(dx.model_rotation_matrix(model), Ok(MatrixD::IDENTITY));
    assert_eq!(dx.model_matrix(model), Ok(None));
    assert_eq!(dx.model_local_world_matrix(model), Ok(MatrixD::IDENTITY));
    assert_eq!(dx.model_visible(model), Ok(true));
    let visible = CATEGORIES.map(|category| dx.model_mesh_category_visible(model, category));
    assert_eq!(visible, [Ok(true), Ok(true), Ok(false)]);
    for (_, get) in COLOR_SCALES {
        assert_eq!(get(dx, model), Ok(ONE));
    }
    assert_eq!(dx.model_opacity_rate(model), Ok(1.0));
    assert_eq!(dx.model_use_draw_mul_alpha_color(model), Ok(false));
    assert_eq!(dx.model_semi_trans_state(model), Ok(false));
    assert_eq!(dx.model_material_number_order_flag(model), Ok(false));
}

#[test]
fn 設定した値をモデルごとに返す() {
    let _lock = common::lock();
    let dx = init();
    let other = square(&dx);
    let model = dx.duplicate_model(&other).unwrap();
    assert_default(&dx, &model);

    let position = v(1.0 + f64::EPSILON, -2.0, 1e12);
    dx.set_model_position(&model, position).unwrap();
    assert_eq!(dx.model_position(&model), Ok(position));
    dx.set_model_position(&model, Vector::new(1.5, 2.5, 3.5))
        .unwrap();
    assert_eq!(dx.model_position(&model), Ok(v(1.5, 2.5, 3.5)));
    let scale = Vector::new(0.1, -2.0, 0.0);
    dx.set_model_scale(&model, scale).unwrap();
    assert_eq!(dx.model_scale(&model), Ok(scale));
    let rotation = Vector::new(0.1, 7.0, -0.3);
    dx.set_model_rotation_xyz(&model, rotation).unwrap();
    assert_eq!(dx.model_rotation_xyz(&model), Ok(rotation));
    dx.set_model_visible(&model, false).unwrap();
    assert_eq!(dx.model_visible(&model), Ok(false));
    for (index, category) in CATEGORIES.into_iter().enumerate() {
        let before =
            CATEGORIES.map(|category| dx.model_mesh_category_visible(&model, category).unwrap());
        dx.set_model_mesh_category_visible(&model, category, !before[index])
            .unwrap();
        let mut expected = before;
        expected[index] = !before[index];
        let after =
            CATEGORIES.map(|category| dx.model_mesh_category_visible(&model, category).unwrap());
        assert_eq!(after, expected);
    }
    for (index, (set, _)) in COLOR_SCALES.into_iter().enumerate() {
        set(
            &dx,
            &model,
            ColorF::new(index as f32, -1.0, COLOR_LIMIT, 0.5),
        )
        .unwrap();
    }
    for (index, (_, get)) in COLOR_SCALES.into_iter().enumerate() {
        assert_eq!(
            get(&dx, &model),
            Ok(ColorF::new(index as f32, -1.0, COLOR_LIMIT, 0.5))
        );
    }
    for (rate, expected) in [
        (0.25, 0.25),
        (0.0, 0.0),
        (-0.5, 0.0),
        (1.5, 1.0),
        (f32::INFINITY, 1.0),
        (f32::NEG_INFINITY, 0.0),
    ] {
        dx.set_model_opacity_rate(&model, rate).unwrap();
        assert_eq!(dx.model_opacity_rate(&model), Ok(expected), "{rate}");
    }
    dx.set_model_use_draw_mul_alpha_color(&model, true).unwrap();
    assert_eq!(dx.model_use_draw_mul_alpha_color(&model), Ok(true));
    // 複製したモデルも、これから複製するモデルも、初めの値を使う。
    assert_default(&dx, &other);
    assert_default(&dx, &dx.duplicate_model(&model).unwrap());
    assert_default(&dx, &dx.create_clone_model(&model).unwrap());
    dx.end().unwrap();
}

#[test]
fn 向きを決める方法ごとの行列を返す() {
    let _lock = common::lock();
    let dx = init();
    let model = square(&dx);
    let axes = || {
        let matrix = dx.model_rotation_matrix(&model).unwrap();
        [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)].map(|axis| axis.transform(&matrix))
    };
    // X軸、Y軸、Z軸の順に回転する。
    dx.set_model_rotation_xyz(&model, Vector::new(0.1, 0.2, 0.3))
        .unwrap();
    let expected = MatrixD::rotation_x(f64::from(0.1_f32))
        * MatrixD::rotation_y(f64::from(0.2_f32))
        * MatrixD::rotation_z(f64::from(0.3_f32));
    assert_matrix(dx.model_rotation_matrix(&model).unwrap(), expected);

    // 行列で設定した向きから、角度を求める。平行移動の成分は使わない。
    dx.set_model_rotation_xyz(&model, Vector::new(0.0, 0.0, 0.0))
        .unwrap();
    dx.set_model_rotation_matrix(&model, expected * MatrixD::translation(v(7.0, 8.0, 9.0)))
        .unwrap();
    assert_matrix(dx.model_rotation_matrix(&model).unwrap(), expected);
    let Vector { x, y, z } = dx.model_rotation_xyz(&model).unwrap();
    for (actual, expected) in [(x, 0.1), (y, 0.2), (z, 0.3)] {
        assert!((actual - expected).abs() < 1e-6, "{actual} {expected}");
    }
    let mut quarter = Matrix::IDENTITY;
    // X軸をY軸に、Y軸をX軸の負の向きに回す。
    quarter.m[0] = [0.0, 1.0, 0.0, 0.0];
    quarter.m[1] = [-1.0, 0.0, 0.0, 0.0];
    dx.set_model_rotation_matrix(&model, quarter).unwrap();
    assert_eq!(dx.model_rotation_matrix(&model), Ok(quarter.into()));

    // Z軸とY軸の向き。Y軸の向きのうち、Z軸に平行な成分は使わない。
    let (z_axis, y_axis) = (Vector::new(3.0, 0.0, 4.0), Vector::new(6.0, 5.0, 8.0));
    dx.set_model_rotation_zy_axis(&model, z_axis, y_axis, 0.0)
        .unwrap();
    let expected = [v(0.8, 0.0, -0.6), v(0.0, 1.0, 0.0), v(0.6, 0.0, 0.8)];
    for (actual, expected) in axes().into_iter().zip(expected) {
        assert_near(actual, expected);
    }
    // 先にZ軸を中心に90度ひねると、X軸が前のY軸に、Y軸が前のX軸の負の向きになる。
    let twist = FRAC_PI_2 as f32;
    dx.set_model_rotation_zy_axis(&model, z_axis, y_axis, twist)
        .unwrap();
    let twisted = [v(0.0, 1.0, 0.0), v(-0.8, 0.0, 0.6), v(0.6, 0.0, 0.8)];
    for (actual, expected) in axes().into_iter().zip(twisted) {
        assert!(
            (actual - expected).dot(actual - expected) < 1e-12,
            "{actual:?} {expected:?}"
        );
    }

    // Z軸の負の向きを、`direction`のXとZの向きに向ける。
    for (direction, front) in [
        (Vector::new(0.0, 0.0, -1.0), v(0.0, 0.0, -1.0)),
        (Vector::new(0.0, 9.0, 2.0), v(0.0, 0.0, 1.0)),
        (Vector::new(5.0, 0.0, 0.0), v(1.0, 0.0, 0.0)),
        (Vector::new(-3.0, -7.0, 4.0), v(-0.6, 0.0, 0.8)),
    ] {
        dx.set_model_rotation_y_use_dir(&model, direction, 0.0)
            .unwrap();
        let [_, y, z] = axes();
        assert_near(z, -front);
        assert_near(y, v(0.0, 1.0, 0.0));
        let Vector { x, z, .. } = dx.model_rotation_xyz(&model).unwrap();
        assert_eq!((x, z), (0.0, 0.0));
    }
    // 90度を加えると、Z軸の負の向きが、X軸の負の向きに回る。
    dx.set_model_rotation_y_use_dir(&model, Vector::new(0.0, 0.0, -1.0), twist)
        .unwrap();
    let [.., z] = axes();
    assert_near(z, v(1.0, 0.0, 0.0));
    dx.end().unwrap();
}

#[test]
fn 行列を設定するとほかの値の代わりに使う() {
    let _lock = common::lock();
    let dx = init();
    let model = square(&dx);
    dx.set_model_scale(&model, Vector::new(2.0, 3.0, 4.0))
        .unwrap();
    dx.set_model_rotation_xyz(&model, Vector::new(0.0, 0.0, PI as f32 / 2.0))
        .unwrap();
    dx.set_model_position(&model, v(10.0, 20.0, 1e10)).unwrap();
    // 拡大、回転、平行移動の順。
    let transform = || v(1.0, 1.0, 1.0).transform(&dx.model_local_world_matrix(&model).unwrap());
    let is_near = |expected: VectorD| {
        let difference = transform() - expected;
        assert!(difference.dot(difference) < 1e-10, "{difference:?}");
    };
    let combined = v(10.0 - 3.0, 20.0 + 2.0, 1e10 + 4.0);
    is_near(combined);
    let mut matrix = MatrixD::translation(v(-1.0, -2.0, -3.0));
    let affine = matrix;
    // 4列目は使わない。
    for (row, value) in matrix.m.iter_mut().zip([5.0, 6.0, 7.0, 8.0]) {
        row[3] = value;
    }
    dx.set_model_matrix(&model, Some(matrix)).unwrap();
    assert_eq!(dx.model_matrix(&model), Ok(Some(affine)));
    assert_eq!(dx.model_local_world_matrix(&model), Ok(affine));
    assert_eq!(dx.model_position(&model), Ok(v(10.0, 20.0, 1e10)));
    // 単位行列も、ほかの値の代わりに使う。
    dx.set_model_matrix(&model, Some(MatrixD::IDENTITY))
        .unwrap();
    is_near(v(1.0, 1.0, 1.0));
    dx.set_model_matrix(&model, None).unwrap();
    assert_eq!(dx.model_matrix(&model), Ok(None));
    is_near(combined);
    dx.end().unwrap();
}

#[test]
fn 正しくない値を拒んで設定を変えない() {
    let _lock = common::lock();
    let dx = init();
    let model = square(&dx);
    let zero = Vector::new(0.0, 0.0, 0.0);
    let (x, z) = (Vector::new(1.0, 0.0, 0.0), Vector::new(0.0, 0.0, 1.0));
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for vector in [
            Vector::new(bad, 0.0, 1.0),
            Vector::new(1.0, bad, 0.0),
            Vector::new(1.0, 0.0, bad),
        ] {
            assert_invalid(dx.set_model_position(&model, vector), "position");
            assert_invalid(
                dx.set_model_position(&model, VectorD::from(vector)),
                "position",
            );
            assert_invalid(dx.set_model_scale(&model, vector), "scale");
            assert_invalid(dx.set_model_rotation_xyz(&model, vector), "rotate");
            let result = dx.set_model_rotation_zy_axis(&model, vector, x, 0.0);
            assert_invalid(result, "z_axis_direction");
            let result = dx.set_model_rotation_zy_axis(&model, x, vector, 0.0);
            assert_invalid(result, "y_axis_direction");
            assert_invalid(
                dx.set_model_rotation_y_use_dir(&model, vector, 0.0),
                "direction",
            );
        }
        let result = dx.set_model_rotation_zy_axis(&model, x, z, bad);
        assert_invalid(result, "z_axis_twist_rotate");
        assert_invalid(
            dx.set_model_rotation_y_use_dir(&model, x, bad),
            "offset_y_angle",
        );
        for index in 0..16 {
            let mut matrix = MatrixD::IDENTITY;
            matrix.m[index / 4][index % 4] = bad.into();
            assert_invalid(dx.set_model_matrix(&model, Some(matrix)), "matrix");
            assert_invalid(dx.set_model_rotation_matrix(&model, matrix), "matrix");
        }
    }
    // 向きが決まらない。
    for (z_axis, y_axis) in [
        (zero, x),
        (x, zero),
        (x, x),
        (x, Vector::new(-2.0, 0.0, 0.0)),
    ] {
        let result = dx.set_model_rotation_zy_axis(&model, z_axis, y_axis, 0.0);
        assert_invalid(result, "y_axis_direction");
    }
    for direction in [zero, Vector::new(0.0, 1.0, 0.0)] {
        assert_invalid(
            dx.set_model_rotation_y_use_dir(&model, direction, 0.0),
            "direction",
        );
    }
    for bad in [
        f32::NAN,
        f32::INFINITY,
        COLOR_LIMIT.next_up(),
        -COLOR_LIMIT.next_up(),
    ] {
        for (set, _) in COLOR_SCALES {
            for index in 0..4 {
                let mut color = [1.0; 4];
                color[index] = bad;
                let [r, g, b, a] = color;
                assert_invalid(set(&dx, &model, ColorF::new(r, g, b, a)), "scale");
            }
        }
    }
    assert_invalid(dx.set_model_opacity_rate(&model, f32::NAN), "rate");
    assert_default(&dx, &model);
    dx.end().unwrap();
}

#[test]
fn 別のdxのモデルを拒む() {
    let _lock = common::lock();
    let old = init();
    let model = square(&old);
    old.end().unwrap();
    let dx = init();
    let one = Vector::new(1.0, 1.0, 1.0);
    let x = Vector::new(1.0, 0.0, 0.0);
    let results = [
        dx.set_model_position(&model, one),
        dx.model_position(&model).map(drop),
        dx.set_model_scale(&model, one),
        dx.model_scale(&model).map(drop),
        dx.set_model_rotation_xyz(&model, one),
        dx.model_rotation_xyz(&model).map(drop),
        dx.set_model_rotation_zy_axis(&model, one, x, 0.0),
        dx.set_model_rotation_y_use_dir(&model, one, 0.0),
        dx.set_model_rotation_matrix(&model, MatrixD::IDENTITY),
        dx.model_rotation_matrix(&model).map(drop),
        dx.set_model_matrix(&model, None),
        dx.model_matrix(&model).map(drop),
        dx.model_local_world_matrix(&model).map(drop),
        dx.set_model_visible(&model, true),
        dx.model_visible(&model).map(drop),
        dx.set_model_mesh_category_visible(&model, MeshCategory::Normal, true),
        dx.model_mesh_category_visible(&model, MeshCategory::Normal)
            .map(drop),
        dx.set_model_opacity_rate(&model, 1.0),
        dx.model_opacity_rate(&model).map(drop),
        dx.model_semi_trans_state(&model).map(drop),
        dx.model_material_number_order_flag(&model).map(drop),
        dx.set_model_use_z_buffer(&model, true),
        dx.set_model_write_z_buffer(&model, true),
        dx.set_model_z_buffer_cmp_type(&model, CmpType::Less),
        dx.set_model_z_bias(&model, 0),
        dx.set_model_sample_filter_mode(&model, DrawMode::Nearest),
        dx.set_model_max_anisotropy(&model, 1),
        dx.set_model_wire_frame_draw_flag(&model, true),
        dx.set_model_use_draw_mul_alpha_color(&model, true),
        dx.model_use_draw_mul_alpha_color(&model).map(drop),
        dx.set_model_use_vertex_diffuse_color(&model, true),
        dx.set_model_use_vertex_specular_color(&model, true),
        dx.refresh_model_vertex_color_from_material(&model),
    ];
    for (index, result) in results.into_iter().enumerate() {
        assert_eq!(result, Err(Error::HandleOwnerMismatch), "{index}");
    }
    for (set, get) in COLOR_SCALES {
        assert_eq!(set(&dx, &model, ONE), Err(Error::HandleOwnerMismatch));
        assert_eq!(get(&dx, &model), Err(Error::HandleOwnerMismatch));
    }
    dx.end().unwrap();
}

#[test]
fn モデル全体の設定は初期化で戻る() {
    let _lock = common::lock();
    let back = [90, 80, 70, 255];
    let inside = |x: u32, y: u32| (27..37).contains(&x) && (19..29).contains(&y);
    let draw = |dx: &Dx, expected: [u8; 4]| {
        let model = square(dx);
        clear(dx, back);
        dx.draw_model(&model).unwrap();
        assert_pixels(
            &screen(dx),
            |x, y| if inside(x, y) { expected } else { back },
        );
    };
    let dx = init();
    draw(&dx, [255; 4]);
    dx.set_model_semi_trans_draw_mode(SemiTransDrawMode::SemiTransOnly);
    draw(&dx, back);
    dx.end().unwrap();
    let dx = init();
    draw(&dx, [255; 4]);
    // 法線(0, 0, -1)を、0から1にしたもの。
    dx.set_model_draw_mode(ModelDrawMode::NormalDepth);
    let model = square(&dx);
    clear(&dx, back);
    dx.draw_model(&model).unwrap();
    let [r, g, b, _] = screen(&dx).pixel(32, 24);
    assert!((127..=128).contains(&r) && (127..=128).contains(&g) && b == 0);
    dx.end().unwrap();
    let dx = init();
    draw(&dx, [255; 4]);
    dx.set_use_model_orig_shader(true);
    assert!(dx.draw_model(&square(&dx)).is_err());
    dx.end().unwrap();
    let dx = init();
    draw(&dx, [255; 4]);
    dx.end().unwrap();
}
