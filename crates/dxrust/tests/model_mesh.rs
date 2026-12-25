//! モデルのメッシュの情報、表示、色、合成の方法、カリング、頂点の色の試験。
//!
//! 期待値は、原典の`DxModel.cpp`と`DxModelD3D11.cpp`の処理に従って、手で計算した。色の倍率は、
//! `model_shading.rs`で確かめている、モデル全体の倍率で描いた画面と比べる。

#![cfg(windows)]

mod common;

use common::{
    TempDir,
    assert_pixels,
    graph::{Rgba, clear, screen},
    model::{bone, layer, load, load_with_images, polygon, set_weights, source, texture},
    scene::{HEIGHT, WIDTH, builder, ortho, set_ortho_camera, v},
};
use dxrust::{
    Blend,
    BlendDesc,
    BlendMode,
    BlendOp,
    ColorData,
    ColorF,
    CoreError,
    Culling,
    CustomBlend,
    DrawScreen,
    Dx,
    Error,
    Matrix,
    Model,
    ModelDrawMode,
    SaveMv1Options,
    Vector,
    VectorD,
    testing::{Image, read_back_graph, read_back_shadow_map},
};
use dxrust_model::{
    Material,
    MaterialToon,
    MaterialType,
    SourceFrame,
    SourceMesh,
    SourceModel,
    SourceShape,
    SourceShapeVertex,
};

const BACK: Rgba = [90, 80, 70, 255];
const ONE: ColorF = ColorF::new(1.0, 1.0, 1.0, 1.0);
/// 色の成分の絶対値の上限。
const COLOR_LIMIT: f32 = 1_000_000.0;

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx
}

fn color_f(color: Rgba) -> ColorF {
    let [r, g, b, a] = color.map(|value| f32::from(value) / 255.0);
    ColorF::new(r, g, b, a)
}

fn material(diffuse: Rgba) -> Material {
    Material {
        diffuse: color_f(diffuse),
        ..Default::default()
    }
}

/// 画面の座標の`(left, top)`から`(right, bottom)`までの、表を向いた長方形。
fn rect(left: f64, top: f64, right: f64, bottom: f64, z: f64) -> [VectorD; 4] {
    [
        ortho(left, top, z),
        ortho(right, top, z),
        ortho(right, bottom, z),
        ortho(left, bottom, z),
    ]
}

/// 画面を縦に3つに分けた、`index`番目の長方形。
fn stripe(index: usize) -> [VectorD; 4] {
    let left = index as f64 * 20.0;
    rect(left, 0.0, left + 20.0, 48.0, 50.0)
}

/// `index`番目の縞の中の画素。
fn stripe_pixel(image: &Image, index: usize) -> Rgba {
    image.pixel(index as u32 * 20 + 10, 20)
}

fn stripe_pixels(image: &Image) -> [Rgba; 3] {
    [0, 1, 2].map(|index| stripe_pixel(image, index))
}

/// 縞のメッシュ`meshes`を、メッシュのない0番のフレームの子の1番と、その子の2番に、2つと1つに分けて持つモデル。
///
/// メッシュの番号が、フレームと材質のどちらの番号とも違うようにする。
fn stripes_source(materials: [Material; 3]) -> SourceModel {
    let frame = |parent, meshes| SourceFrame {
        parent,
        meshes,
        ..Default::default()
    };
    let [a, b, c] =
        [(0, 2), (1, 0), (2, 1)].map(|(index, material)| polygon(material, &stripe(index)));
    SourceModel {
        frames: vec![
            frame(None, Vec::new()),
            frame(Some(0), vec![a, b]),
            frame(Some(1), vec![c]),
        ],
        materials: materials.to_vec(),
        ..Default::default()
    }
}

const STRIPE: Rgba = [200, 100, 40, 255];

/// `STRIPE`の色の縞のモデル。
fn stripes(dx: &Dx) -> Model {
    load(dx, stripes_source([(); 3].map(|()| material(STRIPE))))
}

#[track_caller]
fn render(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

fn draw(dx: &Dx, model: &Model) -> Image {
    render(dx, || dx.draw_model(model))
}

/// `color`を、`alpha`の割合で`back`に重ねた色。
fn mix(back: Rgba, color: Rgba, alpha: f64) -> Rgba {
    let mut mixed = back;
    for i in 0..3 {
        let (back, color) = (f64::from(back[i]), f64::from(color[i]));
        mixed[i] = (back + (color - back) * alpha).round() as u8;
    }
    mixed
}

/// `color`に`alpha`を掛けて、`BACK`に足した色。
fn add(color: Rgba, alpha: f64) -> Rgba {
    let mut sum = BACK;
    for i in 0..3 {
        let value = f64::from(BACK[i]) + f64::from(color[i]) * alpha;
        sum[i] = value.round().min(255.0) as u8;
    }
    sum
}

/// 赤、緑、青が、丸めの誤差の1を除いて等しいことを確かめる。
///
/// 画面のアルファは、アルファにも同じ式を使う合成で変わるので、比べない。
#[track_caller]
fn assert_color(actual: Rgba, expected: Rgba, label: &str) {
    for i in 0..3 {
        assert!(
            actual[i].abs_diff(expected[i]) <= 1,
            "{label}: {actual:?} {expected:?}"
        );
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

/// `num`個のボーンが、1つずつ四角形を動かすメッシュ。
fn boned(material: usize, num: usize) -> SourceMesh {
    let mut mesh = SourceMesh::default();
    for i in 0..num {
        let left = i as f64;
        let points = rect(left, 1.0, left + 0.5, 2.0, 7.0);
        let mut part = polygon(material, &points);
        set_weights(&mut part, &[&[(i, 1.0)][..]; 4]);
        for corner in &mut part.faces[0].corners {
            corner.position += i * 4;
        }
        mesh.normals = part.normals;
        mesh.positions.append(&mut part.positions);
        mesh.faces.append(&mut part.faces);
        let matrix = Matrix::translation(Vector::new(i as f32, 0.0, 0.0));
        mesh.bones.push(bone(0, matrix));
    }
    mesh
}

#[test]
fn メッシュの情報を調べる() {
    let _lock = common::lock();
    let dx = init();
    let mut shaped = polygon(
        0,
        &[v(-9.0, 0.0, 1.0), v(-9.0, 1.0, 2.0), v(-8.0, 0.0, -3.0)],
    );
    shaped.shapes = vec![SourceShape {
        name: "smile".to_owned(),
        vertices: vec![SourceShapeVertex {
            position_index: 0,
            position: Vector::new(-100.0, -100.0, -100.0),
            normal: Vector::new(0.0, 0.0, 0.0),
        }],
    }];
    let empty = SourceMesh {
        materials: vec![1],
        ..Default::default()
    };
    let model = load(
        &dx,
        SourceModel {
            frames: vec![
                SourceFrame {
                    // 範囲は、フレームの座標で返す。
                    translate: Vector::new(1000.0, 1000.0, 1000.0),
                    meshes: vec![polygon(1, &stripe(1)), boned(2, 60)],
                    ..Default::default()
                },
                SourceFrame {
                    parent: Some(0),
                    meshes: vec![shaped, empty],
                    ..Default::default()
                },
            ],
            materials: vec![Material::default(); 3],
            ..Default::default()
        },
    );
    assert_eq!(dx.model_mesh_num(&model), Ok(4));
    let all = [0, 1, 2, 3];
    assert_eq!(
        all.map(|mesh| dx.model_mesh_material(&model, mesh).unwrap()),
        [1, 2, 0, 1]
    );
    assert_eq!(
        all.map(|mesh| dx.model_mesh_vertex_num(&model, mesh).unwrap()),
        [4, 240, 3, 0]
    );
    assert_eq!(
        all.map(|mesh| dx.model_mesh_triangle_num(&model, mesh).unwrap()),
        [2, 120, 1, 0]
    );
    assert_eq!(
        all.map(|mesh| dx.model_mesh_shape_flag(&model, mesh).unwrap()),
        [false, false, true, false]
    );
    // 1つの三角形のリストで使えるボーンは54個まで。
    for (mesh, expected) in [(0, &[0][..]), (1, &[1, 2]), (2, &[3]), (3, &[])] {
        assert_eq!(
            dx.model_mesh_triangle_list_num(&model, mesh),
            Ok(expected.len())
        );
        for (index, &list) in expected.iter().enumerate() {
            assert_eq!(dx.model_mesh_triangle_list(&model, mesh, index), Ok(list));
        }
        for bad in [expected.len(), usize::MAX] {
            assert_invalid(dx.model_mesh_triangle_list(&model, mesh, bad), "index");
        }
    }

    // `ortho`は、画面の中心の(32, 24)を原点にする。
    let vector = |x, y, z| Some(Vector::new(x, y, z));
    let bounds = |model: &Model| {
        all.map(|mesh| {
            (
                dx.model_mesh_min_position(model, mesh).unwrap(),
                dx.model_mesh_max_position(model, mesh).unwrap(),
            )
        })
    };
    let expected = [
        (vector(-12.0, -24.0, 50.0), vector(8.0, 24.0, 50.0)),
        // ボーンで動く前の座標。
        (vector(-32.0, 22.0, 7.0), vector(27.5, 23.0, 7.0)),
        (vector(-9.0, 0.0, -3.0), vector(-8.0, 1.0, 2.0)),
        (None, None),
    ];
    assert_eq!(bounds(&model), expected);
    // モデルとシェイプの設定は、範囲に影響しない。
    dx.set_model_scale(&model, Vector::new(2.0, 2.0, 2.0))
        .unwrap();
    dx.set_model_shape_rate(&model, 0, 1.0, dxrust::ShapeRateType::Add)
        .unwrap();
    assert_eq!(bounds(&model), expected);
    dx.end().unwrap();
}

#[test]
fn 表示しないメッシュだけを描かない() {
    let _lock = common::lock();
    let dx = init();
    let model = stripes(&dx);
    let other = dx.duplicate_model(&model).unwrap();
    let shown = |image: &Image| stripe_pixels(image).map(|pixel| pixel == STRIPE);
    let settings = |model: &Model| [0, 1, 2].map(|mesh| dx.model_mesh_visible(model, mesh));
    assert_eq!(shown(&draw(&dx, &model)), [true; 3]);
    dx.set_model_mesh_visible(&model, 1, false).unwrap();
    let image = draw(&dx, &model);
    assert_eq!(stripe_pixels(&image), [STRIPE, BACK, STRIPE]);
    assert_eq!(settings(&model), [Ok(true), Ok(false), Ok(true)]);
    // 1つだけを描くときも描かない。
    let list = dx.model_mesh_triangle_list(&model, 1, 0).unwrap();
    for image in [
        render(&dx, || dx.draw_model_mesh(&model, 1)),
        render(&dx, || dx.draw_model_triangle_list(&model, list)),
    ] {
        assert_pixels(&image, |_, _| BACK);
    }
    // フレームとモデルの設定は、メッシュの設定に影響しない。
    dx.set_model_frame_visible(&model, 1, false).unwrap();
    assert_eq!(shown(&draw(&dx, &model)), [false; 3]);
    assert_eq!(settings(&model), [Ok(true), Ok(false), Ok(true)]);
    dx.set_model_frame_visible(&model, 1, true).unwrap();
    dx.set_model_mesh_visible(&model, 1, true).unwrap();
    assert_eq!(shown(&draw(&dx, &model)), [true; 3]);
    // ほかのモデルとは別に設定する。
    dx.set_model_mesh_visible(&model, 2, false).unwrap();
    assert_eq!(shown(&draw(&dx, &model)), [true, true, false]);
    assert_eq!(shown(&draw(&dx, &other)), [true; 3]);
    dx.end().unwrap();
}

#[test]
fn 初めに表示するかは後から作るモデルに働く() {
    let _lock = common::lock();
    let dx = init();
    let model = stripes(&dx);
    let base = |model: &Model| [0, 1, 2].map(|i| dx.model_mesh_base_visible(model, i).unwrap());
    let visible = |model: &Model| [0, 1, 2].map(|i| dx.model_mesh_visible(model, i).unwrap());
    dx.set_model_mesh_base_visible(&model, 1, false).unwrap();
    assert_eq!(base(&model), [true, false, true]);
    // もうあるモデルは変わらない。
    assert_eq!(visible(&model), [true; 3]);
    let image = draw(&dx, &model);
    assert_eq!(stripe_pixels(&image), [STRIPE; 3]);
    for new in [
        dx.duplicate_model(&model).unwrap(),
        dx.create_clone_model(&model).unwrap(),
    ] {
        assert_eq!(base(&new), [true, false, true]);
        assert_eq!(visible(&new), [true, false, true]);
        assert_eq!(stripe_pixels(&draw(&dx, &new)), [STRIPE, BACK, STRIPE]);
        dx.set_model_mesh_visible(&new, 1, true).unwrap();
        assert_eq!(stripe_pixels(&draw(&dx, &new)), [STRIPE; 3]);
        assert_eq!(base(&new), [true, false, true]);
    }
    dx.set_model_mesh_base_visible(&model, 1, true).unwrap();
    assert_eq!(base(&model), [true; 3]);
    let new = dx.duplicate_model(&model).unwrap();
    assert_eq!(visible(&new), [true; 3]);
    dx.end().unwrap();
}

type SetColor = fn(&Dx, &Model, usize, ColorF) -> Result<(), Error>;
type GetColor = fn(&Dx, &Model, usize) -> Result<ColorF, Error>;
type SetModelColor = fn(&Dx, &Model, ColorF) -> Result<(), Error>;

/// 色の倍率の関数と、同じ色の、フレームとモデル全体の倍率の関数。
const COLOR_SCALES: [(SetColor, GetColor, SetColor, SetModelColor); 4] = [
    (
        Dx::set_model_mesh_diffuse_color_scale,
        Dx::model_mesh_diffuse_color_scale,
        Dx::set_model_frame_diffuse_color_scale,
        Dx::set_model_diffuse_color_scale,
    ),
    (
        Dx::set_model_mesh_specular_color_scale,
        Dx::model_mesh_specular_color_scale,
        Dx::set_model_frame_specular_color_scale,
        Dx::set_model_specular_color_scale,
    ),
    (
        Dx::set_model_mesh_emissive_color_scale,
        Dx::model_mesh_emissive_color_scale,
        Dx::set_model_frame_emissive_color_scale,
        Dx::set_model_emissive_color_scale,
    ),
    (
        Dx::set_model_mesh_ambient_color_scale,
        Dx::model_mesh_ambient_color_scale,
        Dx::set_model_frame_ambient_color_scale,
        Dx::set_model_ambient_color_scale,
    ),
];

/// すべての色が結果に表れる明るさの、正面からのライトを使う。
fn use_light(dx: &Dx) {
    dx.set_use_lighting(true);
    dx.change_light_type_dir(Vector::new(0.0, 0.0, 1.0))
        .unwrap();
    let half = ColorF::new(0.5, 0.5, 0.5, 0.0);
    dx.set_light_dif_color(half).unwrap();
    dx.set_light_spc_color(half).unwrap();
    dx.set_light_amb_color(half).unwrap();
}

/// すべての種類の色を持つ材質。
fn colorful() -> Material {
    Material {
        diffuse: ColorF::new(0.8, 0.6, 0.4, 1.0),
        ambient: ColorF::new(0.3, 0.5, 0.7, 1.0),
        specular: ColorF::new(0.2, 0.3, 0.4, 1.0),
        emissive: ColorF::new(0.2, 0.1, 0.3, 1.0),
        power: 1.0,
        ..Default::default()
    }
}

#[test]
fn 色の倍率と不透明度をフレームとモデルの値に掛ける() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, stripes_source([(); 3].map(|()| colorful())));
    let reference = dx.duplicate_model(&model).unwrap();
    use_light(&dx);
    let plain = draw(&dx, &model);
    // 掛けた値に丸めの誤差がないように、2のべき乗を使う。
    let scale = |r, g, b| ColorF::new(r, g, b, 1.0);
    let products = [
        scale(0.5, 0.25, 1.0),
        scale(0.5, 0.25, 0.5),
        scale(0.5, 0.25, 1.0),
    ];
    for (kind, (set, _, set_frame, set_model)) in COLOR_SCALES.into_iter().enumerate() {
        set_model(&dx, &model, scale(0.5, 1.0, 1.0)).unwrap();
        set_frame(&dx, &model, 1, scale(1.0, 0.25, 1.0)).unwrap();
        set(&dx, &model, 1, scale(1.0, 1.0, 0.5)).unwrap();
        let actual = stripe_pixels(&draw(&dx, &model));
        for (index, product) in products.into_iter().enumerate() {
            set_model(&dx, &reference, product).unwrap();
            let expected = stripe_pixel(&draw(&dx, &reference), index);
            assert_eq!(actual[index], expected, "{kind} {index}");
            let before = stripe_pixel(&plain, index);
            let darker = [0, 1, 2].map(|i| expected[i] < before[i]);
            assert_eq!(darker, [true, true, index == 1], "{kind} {index}");
        }
        set_model(&dx, &model, ONE).unwrap();
        set_model(&dx, &reference, ONE).unwrap();
        set_frame(&dx, &model, 1, ONE).unwrap();
        set(&dx, &model, 1, ONE).unwrap();
        assert_pixels(&draw(&dx, &model), |x, y| plain.pixel(x, y));
    }

    dx.set_model_opacity_rate(&model, 0.5).unwrap();
    dx.set_model_frame_opacity_rate(&model, 2, 0.5).unwrap();
    dx.set_model_mesh_opacity_rate(&model, 0, 0.5).unwrap();
    dx.set_model_mesh_opacity_rate(&model, 2, 0.25).unwrap();
    let actual = stripe_pixels(&draw(&dx, &model));
    for (index, rate) in [0.25, 0.5, 0.0625].into_iter().enumerate() {
        dx.set_model_opacity_rate(&reference, rate).unwrap();
        let expected = stripe_pixel(&draw(&dx, &reference), index);
        assert_eq!(actual[index], expected, "{index}");
        assert_ne!(expected, stripe_pixel(&plain, index));
        assert_ne!(expected, BACK);
    }
    dx.end().unwrap();
}

#[test]
fn 設定した値をモデルとメッシュごとに返す() {
    let _lock = common::lock();
    let dx = init();
    let other = stripes(&dx);
    let model = dx.duplicate_model(&other).unwrap();
    let assert_default = |model: &Model, mesh| {
        for (_, get, ..) in COLOR_SCALES {
            assert_eq!(get(&dx, model, mesh), Ok(ONE));
        }
        assert_eq!(dx.model_mesh_opacity_rate(model, mesh), Ok(1.0));
        assert_eq!(dx.model_mesh_visible(model, mesh), Ok(true));
        assert_eq!(dx.model_mesh_draw_blend_mode(model, mesh), Ok(None));
        assert_eq!(dx.model_mesh_draw_blend_param(model, mesh), Ok(None));
    };
    for mesh in 0..3 {
        assert_default(&model, mesh);
    }
    let color = |kind: usize| ColorF::new(kind as f32, -COLOR_LIMIT, COLOR_LIMIT, 0.5);
    for (kind, (set, ..)) in COLOR_SCALES.into_iter().enumerate() {
        set(&dx, &model, 1, color(kind)).unwrap();
    }
    for (kind, (_, get, ..)) in COLOR_SCALES.into_iter().enumerate() {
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
        dx.set_model_mesh_opacity_rate(&model, 1, rate).unwrap();
        assert_eq!(
            dx.model_mesh_opacity_rate(&model, 1),
            Ok(expected),
            "{rate}"
        );
    }
    let blend = || {
        (
            dx.model_mesh_draw_blend_mode(&model, 1).unwrap(),
            dx.model_mesh_draw_blend_param(&model, 1).unwrap(),
        )
    };
    dx.set_model_mesh_draw_blend_mode(&model, 1, Some(BlendMode::MulAlpha))
        .unwrap();
    assert_eq!(blend(), (Some(BlendMode::MulAlpha), None));
    for param in [0, 255, 77] {
        dx.set_model_mesh_draw_blend_param(&model, 1, Some(param))
            .unwrap();
        assert_eq!(blend(), (Some(BlendMode::MulAlpha), Some(param)));
    }
    use BlendMode::*;
    for mode in [
        NoBlend,
        Alpha,
        Add,
        Sub,
        Mul,
        DestColor,
        InvDestColor,
        InvSrc,
        MulAlpha,
        AlphaX4,
        AddX4,
        SrcColor,
        HalfAdd,
        PmaAlpha,
        PmaAdd,
        PmaSub,
        PmaInvSrc,
        PmaAlphaX4,
        PmaAddX4,
        SpineNormal,
        SpineAdditive,
        SpineMultiply,
        SpineScreen,
        DstRgbSrcA,
        InvDestColorA,
        MulA,
        PmaInvDestColorA,
        PmaMulA,
    ] {
        dx.set_model_mesh_draw_blend_mode(&model, 1, Some(mode))
            .unwrap();
        assert_eq!(blend(), (Some(mode), Some(77)));
    }
    // 片方を取り消しても、もう片方は残る。
    dx.set_model_mesh_draw_blend_mode(&model, 1, None).unwrap();
    assert_eq!(blend(), (None, Some(77)));
    dx.set_model_mesh_draw_blend_mode(&model, 1, Some(BlendMode::Add))
        .unwrap();
    dx.set_model_mesh_draw_blend_param(&model, 1, None).unwrap();
    assert_eq!(blend(), (Some(BlendMode::Add), None));
    // モデル、フレーム、材質と、ほかのメッシュと、ほかのモデルには影響しない。
    assert_eq!(dx.model_opacity_rate(&model), Ok(1.0));
    assert_eq!(dx.model_frame_opacity_rate(&model, 1), Ok(1.0));
    for material in 0..3 {
        assert_eq!(
            dx.model_material_draw_blend_mode(&model, material),
            Ok((BlendMode::Alpha, 255))
        );
    }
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
fn メッシュの合成の設定を材質の設定の代わりに使う() {
    let _lock = common::lock();
    let dx = init();
    let model = stripes(&dx);
    let check = |expected: [Rgba; 3], label: &str| {
        let actual = stripe_pixels(&draw(&dx, &model));
        for (actual, expected) in actual.into_iter().zip(expected) {
            assert_color(actual, expected, label);
        }
    };
    let mode = |mesh, mode| {
        dx.set_model_mesh_draw_blend_mode(&model, mesh, mode)
            .unwrap()
    };
    let param = |mesh, param| {
        dx.set_model_mesh_draw_blend_param(&model, mesh, param)
            .unwrap();
    };
    let half = 128.0 / 255.0;
    check([STRIPE; 3], "初期状態");
    mode(0, Some(BlendMode::Add));
    param(2, Some(128));
    check(
        [add(STRIPE, 1.0), STRIPE, mix(BACK, STRIPE, half)],
        "片方だけの設定",
    );
    param(0, Some(128));
    param(2, Some(0));
    check([add(STRIPE, half), STRIPE, BACK], "両方の設定");

    // 1番のメッシュは0番の材質、0番のメッシュは2番の材質を使う。
    for material in 0..3 {
        dx.set_model_material_draw_blend_mode(&model, material, BlendMode::Add, 200)
            .unwrap();
    }
    let rate = 200.0 / 255.0;
    mode(0, Some(BlendMode::Alpha));
    param(0, None);
    param(2, Some(255));
    check(
        [mix(BACK, STRIPE, rate), add(STRIPE, rate), add(STRIPE, 1.0)],
        "設定しない方は材質に従う",
    );
    mode(0, None);
    param(2, None);
    check([add(STRIPE, rate); 3], "取り消し");
    // 不透明度に掛ける値も掛ける。
    param(1, Some(128));
    dx.set_model_mesh_opacity_rate(&model, 1, 0.5).unwrap();
    check(
        [
            add(STRIPE, rate),
            add(STRIPE, half * 0.5),
            add(STRIPE, rate),
        ],
        "不透明度",
    );
    dx.end().unwrap();
}

const LINE: Rgba = [40, 160, 120, 255];

/// `LINE`の色で、太さが6の輪郭線を描く材質。
fn toon() -> Material {
    Material {
        toon: MaterialToon {
            material_type: MaterialType::Toon,
            outline_width: 6.0,
            outline_color: color_f(LINE),
            ..Default::default()
        },
        ..material(STRIPE)
    }
}

/// 画面のX座標が8から24までの長方形。法線が画面の右を向くので、輪郭線は14から30までになる。
fn outlined(material: usize, is_front: bool) -> SourceMesh {
    let mut points = rect(8.0, 8.0, 24.0, 40.0, 50.0);
    if !is_front {
        points.reverse();
    }
    let mut mesh = polygon(material, &points);
    mesh.normals = vec![Vector::new(1.0, 0.0, 0.0)];
    mesh
}

#[test]
fn 輪郭線にもメッシュの設定を使う() {
    let _lock = common::lock();
    let dx = init();
    // 裏を向いた面は、面としては描かず、輪郭線だけを描く。
    let mesh = outlined(1, false);
    let model = load(
        &dx,
        source(
            vec![polygon(0, &stripe(2)), mesh],
            vec![material(STRIPE), toon()],
        ),
    );
    // 右に6だけ動いた位置に見える。
    let line = || {
        let image = draw(&dx, &model);
        assert_eq!(stripe_pixel(&image, 2), STRIPE);
        assert_eq!(image.pixel(10, 20), BACK);
        assert_eq!(image.pixel(31, 20), BACK);
        assert_eq!(image.pixel(28, 20), image.pixel(16, 20));
        image.pixel(28, 20)
    };
    assert_eq!(line(), LINE);
    // 色の倍率は使わない。
    let half = ColorF::new(0.5, 0.5, 0.5, 0.5);
    dx.set_model_mesh_diffuse_color_scale(&model, 1, half)
        .unwrap();
    assert_eq!(line(), LINE);
    dx.set_model_mesh_draw_blend_mode(&model, 1, Some(BlendMode::Add))
        .unwrap();
    assert_color(line(), add(LINE, 1.0), "合成の方法");
    dx.set_model_mesh_draw_blend_param(&model, 1, Some(100))
        .unwrap();
    assert_color(line(), add(LINE, 100.0 / 255.0), "不透明度の倍率");
    dx.set_model_mesh_draw_blend_mode(&model, 1, None).unwrap();
    dx.set_model_mesh_opacity_rate(&model, 1, 0.5).unwrap();
    let alpha = 50.0 / 255.0;
    assert_color(line(), mix(BACK, LINE, alpha), "不透明度");
    dx.set_model_mesh_visible(&model, 1, false).unwrap();
    assert_eq!(line(), BACK);
    dx.end().unwrap();
}

#[test]
fn 輪郭線には裏を向いた面だけを使う() {
    let _lock = common::lock();
    let dx = init();
    for is_front in [true, false] {
        let model = load(&dx, source(vec![outlined(0, is_front)], vec![toon()]));
        for culling in [Culling::None, Culling::Left, Culling::Right] {
            dx.set_model_mesh_back_culling(&model, 0, culling).unwrap();
            let expected = if is_front { BACK } else { LINE };
            let actual = draw(&dx, &model).pixel(28, 20);
            assert_eq!(actual, expected, "{is_front} {culling:?}");
        }
    }
    dx.end().unwrap();
}

#[test]
fn メッシュか三角形のリストだけを描くときも設定を使う() {
    let _lock = common::lock();
    let dx = init();
    let model = stripes(&dx);
    let list = dx.model_mesh_triangle_list(&model, 1, 0).unwrap();
    let check = |expected: Rgba, label: &str| {
        for image in [
            render(&dx, || dx.draw_model_mesh(&model, 1)),
            render(&dx, || dx.draw_model_triangle_list(&model, list)),
        ] {
            let actual = stripe_pixels(&image);
            assert_eq!([actual[0], actual[2]], [BACK; 2], "{label}");
            assert_color(actual[1], expected, label);
        }
    };
    let half = 128.0 / 255.0;
    check(STRIPE, "初期状態");
    dx.set_model_mesh_draw_blend_mode(&model, 1, Some(BlendMode::Add))
        .unwrap();
    check(add(STRIPE, 1.0), "合成の方法");
    dx.set_model_mesh_draw_blend_param(&model, 1, Some(128))
        .unwrap();
    check(add(STRIPE, half), "不透明度の倍率");
    dx.set_model_mesh_opacity_rate(&model, 1, 0.5).unwrap();
    check(add(STRIPE, half * 0.5), "不透明度");
    let scale = ColorF::new(0.5, 1.0, 0.0, 1.0);
    dx.set_model_mesh_diffuse_color_scale(&model, 1, scale)
        .unwrap();
    let scaled = [STRIPE[0] / 2, STRIPE[1], 0, 255];
    check(add(scaled, half * 0.5), "色の倍率");
    dx.end().unwrap();
}

#[test]
fn 法線と深度を出力するときは合成の方法を使わない() {
    let _lock = common::lock();
    let dx = init();
    let model = stripes(&dx);
    dx.set_model_draw_mode(ModelDrawMode::NormalDepth);
    let expected = draw(&dx, &model);
    assert_ne!(stripe_pixel(&expected, 1), BACK);
    dx.set_model_mesh_draw_blend_mode(&model, 1, Some(BlendMode::Add))
        .unwrap();
    assert_pixels(&draw(&dx, &model), |x, y| expected.pixel(x, y));
    dx.end().unwrap();
}

#[test]
fn アルファを掛けた色を描く設定をメッシュの合成の方法にも使う() {
    let _lock = common::lock();
    let dx = init();
    let target = dx.make_screen(WIDTH, HEIGHT, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    let model = stripes(&dx);
    // 材質の方法は、どちらの設定でも同じ計算になるものにする。
    for material in 0..3 {
        dx.set_model_material_draw_blend_mode(&model, material, BlendMode::NoBlend, 255)
            .unwrap();
    }
    dx.set_model_use_draw_mul_alpha_color(&model, true).unwrap();
    dx.set_model_mesh_draw_blend_param(&model, 1, Some(128))
        .unwrap();
    // 透明な画面に重ねると、どちらの方法でも、画面のアルファは描く色のアルファになる。
    let expected = [100, 50, 20, 128];
    for mode in [BlendMode::Alpha, BlendMode::Add] {
        dx.set_model_mesh_draw_blend_mode(&model, 1, Some(mode))
            .unwrap();
        clear(&dx, [0; 4]);
        dx.draw_model(&model).unwrap();
        let actual = stripe_pixel(&read_back_graph(&dx, &target, 0).unwrap(), 1);
        assert_color(actual, expected, &format!("{mode:?}"));
        assert!(
            actual[3].abs_diff(expected[3]) <= 1,
            "{mode:?} {actual:?} {expected:?}"
        );
    }
    // 不透明な画面では、背景を残す割合が違う。
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    set_ortho_camera(&dx);
    let half = 128.0 / 255.0;
    for (mode, expected) in [
        (BlendMode::Alpha, mix(BACK, STRIPE, half)),
        (BlendMode::Add, add(STRIPE, half)),
    ] {
        dx.set_model_mesh_draw_blend_mode(&model, 1, Some(mode))
            .unwrap();
        let actual = stripe_pixel(&draw(&dx, &model), 1);
        assert_color(actual, expected, &format!("{mode:?}"));
    }
    dx.end().unwrap();
}

#[test]
fn 半透明にしたメッシュを不透明なメッシュの後に描く() {
    let _lock = common::lock();
    let dx = init();
    const NEAR: Rgba = [220, 30, 60, 255];
    const FAR: Rgba = [20, 180, 240, 255];
    let area = |z| rect(0.0, 0.0, 64.0, 48.0, z);
    // 手前の面が先に並ぶ。
    let model = load(
        &dx,
        source(
            vec![polygon(0, &area(30.0)), polygon(1, &area(50.0))],
            vec![material(NEAR), material(FAR)],
        ),
    );
    let pixel = |image: Image| image.pixel(20, 20);
    let half = 128.0 / 255.0;
    assert_eq!(pixel(draw(&dx, &model)), NEAR);
    // 奥の面が後なら、Zバッファに隠れて、背景と混ざる。
    dx.set_model_mesh_draw_blend_param(&model, 0, Some(128))
        .unwrap();
    let expected = mix(FAR, NEAR, half);
    assert_color(pixel(draw(&dx, &model)), expected, "モデル");
    let image = render(&dx, || dx.draw_model_frame(&model, 0));
    assert_color(pixel(image), expected, "フレーム");
    // 材質で半透明にしていても、メッシュの設定で不透明にすれば、並ぶ順に描く。
    dx.set_model_mesh_draw_blend_param(&model, 0, Some(255))
        .unwrap();
    dx.set_model_material_draw_blend_mode(&model, 0, BlendMode::Alpha, 128)
        .unwrap();
    assert_eq!(dx.model_mesh_semi_trans_state(&model, 0), Ok(false));
    assert_eq!(pixel(draw(&dx, &model)), NEAR);
    dx.end().unwrap();
}

#[test]
fn 描かない面の向きをメッシュごとに変える() {
    let _lock = common::lock();
    let dx = init();
    let front = stripe(1);
    let mut back = front;
    back.reverse();
    for (points, is_front) in [(front, true), (back, false)] {
        let mut both_sides = polygon(0, &stripe(0));
        both_sides.back_culling = false;
        let model = load(
            &dx,
            source(
                vec![both_sides, polygon(0, &points), polygon(0, &stripe(2))],
                vec![material(STRIPE)],
            ),
        );
        let shared = dx.duplicate_model(&model).unwrap();
        let clone = dx.create_clone_model(&model).unwrap();
        let culling =
            |model: &Model| [0, 1, 2].map(|mesh| dx.model_mesh_back_culling(model, mesh).unwrap());
        assert_eq!(
            culling(&model),
            [Culling::None, Culling::Left, Culling::Left]
        );
        let check = |model: &Model, is_drawn| {
            let expected = [STRIPE, if is_drawn { STRIPE } else { BACK }, STRIPE];
            assert_eq!(stripe_pixels(&draw(&dx, model)), expected);
        };
        check(&model, is_front);
        for (value, is_drawn) in [
            (Culling::Right, !is_front),
            (Culling::None, true),
            (Culling::Left, is_front),
            (Culling::Right, !is_front),
        ] {
            dx.set_model_mesh_back_culling(&model, 1, value).unwrap();
            // 同じデータを共有するモデルも変わる。
            for model in [&model, &shared] {
                assert_eq!(culling(model), [Culling::None, value, Culling::Left]);
                check(model, is_drawn);
            }
            assert_eq!(culling(&clone)[1], Culling::Left);
            check(&clone, is_front);
        }
    }
    dx.end().unwrap();
}

#[test]
fn 描かない面も影を落とし半透明の面は落とさない() {
    let _lock = common::lock();
    let dx = init();
    let area = rect(20.0, 10.0, 44.0, 38.0, 50.0);
    let model = load(&dx, source(vec![polygon(0, &area)], vec![material(STRIPE)]));
    let depths = || {
        let map = dx.make_shadow_map(32, 32).unwrap();
        dx.set_shadow_map_light_direction(&map, v(0.0, 0.0, 1.0))
            .unwrap();
        dx.set_shadow_map_draw_area(&map, v(-32.0, -24.0, 0.0), v(32.0, 24.0, 100.0))
            .unwrap();
        dx.shadow_map_draw(&map, || dx.draw_model(&model)).unwrap();
        read_back_shadow_map(&dx, &map).unwrap()
    };
    let expected = depths();
    assert_ne!(expected[0], expected[16 * 32 + 16], "影が落ちていない");
    for culling in [Culling::Right, Culling::None, Culling::Left] {
        dx.set_model_mesh_back_culling(&model, 0, culling).unwrap();
        assert!(depths() == expected, "{culling:?}");
    }
    // アルファが0.5以上の所だけ影を落とす。
    for (param, is_drawn) in [(100, false), (127, false), (128, true)] {
        dx.set_model_mesh_draw_blend_param(&model, 0, Some(param))
            .unwrap();
        let depths = depths();
        assert_eq!(depths[0] != depths[16 * 32 + 16], is_drawn, "{param}");
    }
    dx.end().unwrap();
}

#[test]
fn 頂点の色を使うかをメッシュごとに変える() {
    let _lock = common::lock();
    let dx = init();
    let materials = [(); 3].map(|()| material(STRIPE));
    let mut colored = stripes_source(materials);
    const VERTEX: Rgba = [10, 220, 130, 128];
    for frame in &mut colored.frames {
        for mesh in &mut frame.meshes {
            mesh.vertex_colors = vec![color_f(VERTEX)];
        }
    }
    let model = load(&dx, colored);
    let shared = dx.duplicate_model(&model).unwrap();
    let clone = dx.create_clone_model(&model).unwrap();
    let flags = |model: &Model| {
        [0, 1, 2].map(|mesh| {
            (
                dx.model_mesh_use_vertex_diffuse_color(model, mesh).unwrap(),
                dx.model_mesh_use_vertex_specular_color(model, mesh)
                    .unwrap(),
            )
        })
    };
    let semi_trans =
        |model: &Model| [0, 1, 2].map(|i| dx.model_mesh_semi_trans_state(model, i).unwrap());
    let no = (false, false);
    assert_eq!(flags(&model), [no; 3]);
    assert_eq!(semi_trans(&model), [false; 3]);
    dx.set_model_mesh_use_vertex_diffuse_color(&shared, 1, true)
        .unwrap();
    let blended = mix(BACK, VERTEX, 128.0 / 255.0);
    for model in [&model, &shared] {
        assert_eq!(flags(model), [no, (true, false), no]);
        assert_eq!(semi_trans(model), [false, true, false]);
        let pixels = stripe_pixels(&draw(&dx, model));
        assert_eq!([pixels[0], pixels[2]], [STRIPE; 2]);
        assert_color(pixels[1], blended, "頂点の色");
    }
    assert_eq!(flags(&clone), [no; 3]);
    assert_eq!(stripe_pixels(&draw(&dx, &clone)), [STRIPE; 3]);
    dx.set_model_mesh_use_vertex_diffuse_color(&model, 1, false)
        .unwrap();
    assert_eq!(flags(&shared), [no; 3]);
    assert_eq!(stripe_pixels(&draw(&dx, &shared)), [STRIPE; 3]);
    // すべてのメッシュの設定から、1つだけを変える。
    dx.set_model_use_vertex_diffuse_color(&model, true).unwrap();
    dx.set_model_mesh_use_vertex_diffuse_color(&model, 0, false)
        .unwrap();
    let yes = (true, false);
    assert_eq!(flags(&model), [no, yes, yes]);

    // 頂点の鏡面反射光の色を材質の色にしてから、材質の色を変える。
    let model = load(&dx, stripes_source([(); 3].map(|()| colorful())));
    use_light(&dx);
    let old = stripe_pixels(&draw(&dx, &model));
    dx.refresh_model_vertex_color_from_material(&model).unwrap();
    for material in 0..3 {
        dx.set_model_material_specular_color(&model, material, ColorF::new(0.0, 0.0, 0.0, 1.0))
            .unwrap();
    }
    let new = stripe_pixels(&draw(&dx, &model));
    assert!((0..3).all(|i| new[1][i] + 10 < old[1][i]));
    dx.set_model_mesh_use_vertex_specular_color(&model, 1, true)
        .unwrap();
    assert_eq!(flags(&model), [no, (false, true), no]);
    let actual = stripe_pixels(&draw(&dx, &model));
    assert_eq!([actual[0], actual[2]], [new[0], new[2]]);
    assert_color(actual[1], old[1], "頂点の鏡面反射光");
    dx.set_model_mesh_use_vertex_specular_color(&model, 1, false)
        .unwrap();
    assert_eq!(flags(&model), [no; 3]);
    assert_eq!(stripe_pixels(&draw(&dx, &model)), new);
    dx.end().unwrap();
}

#[test]
fn 半透明の部分があるかをメッシュごとに返す() {
    let _lock = common::lock();
    let dx = init();
    let mut mapped = material(STRIPE);
    mapped.diffuse_layers = vec![layer(0)];
    let mut glass = material(STRIPE);
    glass.diffuse.a = 0.5;
    let states =
        |model: &Model| [0, 1, 2].map(|mesh| dx.model_mesh_semi_trans_state(model, mesh).unwrap());
    let mut textured = stripes_source([mapped, glass, material(STRIPE)]);
    textured.textures = vec![texture("a")];
    let images: &[(&str, ColorData, u32, &[Rgba])] =
        &[("a", ColorData::ARGB8, 1, &[[255, 255, 255, 128]])];
    // 1番のメッシュが画像を、2番のメッシュが半透明の材質を使う。
    let model = load_with_images(&dx, textured, images);
    assert_eq!(states(&model), [false, true, true]);

    let model = stripes(&dx);
    assert_eq!(states(&model), [false; 3]);
    let only = [false, true, false];
    dx.set_model_mesh_opacity_rate(&model, 1, 0.5).unwrap();
    assert_eq!(states(&model), only);
    // メッシュの設定は、それを含むフレームとモデルにも反映する。
    let frames = [0, 1, 2].map(|i| dx.model_frame_semi_trans_state(&model, i).unwrap());
    assert_eq!(frames, [true, true, false]);
    assert_eq!(dx.model_semi_trans_state(&model), Ok(true));
    // 表示しなくても変わらない。
    dx.set_model_mesh_visible(&model, 1, false).unwrap();
    assert_eq!(states(&model), only);
    dx.set_model_mesh_opacity_rate(&model, 1, 1.0).unwrap();
    assert_eq!(states(&model), [false; 3]);
    assert_eq!(dx.model_semi_trans_state(&model), Ok(false));
    let half = ColorF::new(1.0, 1.0, 1.0, 0.5);
    dx.set_model_mesh_diffuse_color_scale(&model, 1, half)
        .unwrap();
    assert_eq!(states(&model), only);
    dx.set_model_mesh_diffuse_color_scale(&model, 1, ONE)
        .unwrap();
    dx.set_model_mesh_draw_blend_mode(&model, 1, Some(BlendMode::NoBlend))
        .unwrap();
    assert_eq!(states(&model), only);
    dx.set_model_mesh_draw_blend_mode(&model, 1, Some(BlendMode::Alpha))
        .unwrap();
    assert_eq!(states(&model), [false; 3]);
    dx.set_model_mesh_draw_blend_param(&model, 1, Some(254))
        .unwrap();
    assert_eq!(states(&model), only);
    dx.set_model_mesh_draw_blend_param(&model, 1, None).unwrap();
    // フレームの設定は、子孫のメッシュに影響する。
    dx.set_model_frame_opacity_rate(&model, 2, 0.5).unwrap();
    assert_eq!(states(&model), [false, false, true]);
    dx.set_model_opacity_rate(&model, 0.5).unwrap();
    assert_eq!(states(&model), [true; 3]);
    // 材質の現在の設定も調べる。1番のメッシュだけが0番の材質を使う。
    let model = stripes(&dx);
    dx.set_model_material_draw_blend_mode(&model, 0, BlendMode::Add, 255)
        .unwrap();
    assert_eq!(states(&model), only);
    let model = stripes(&dx);
    dx.set_model_material_diffuse_color(&model, 0, half)
        .unwrap();
    assert_eq!(states(&model), only);
    dx.end().unwrap();
}

#[test]
fn 共有するデータの設定だけを保存する() {
    let _lock = common::lock();
    let dx = init();
    let model = stripes(&dx);
    dx.set_model_mesh_base_visible(&model, 1, false).unwrap();
    dx.set_model_mesh_back_culling(&model, 0, Culling::Right)
        .unwrap();
    dx.set_model_mesh_back_culling(&model, 2, Culling::None)
        .unwrap();
    dx.set_model_mesh_use_vertex_diffuse_color(&model, 2, true)
        .unwrap();
    dx.set_model_mesh_use_vertex_specular_color(&model, 1, true)
        .unwrap();
    // モデルごとの設定は保存しない。
    dx.set_model_mesh_visible(&model, 0, false).unwrap();
    dx.set_model_mesh_opacity_rate(&model, 0, 0.5).unwrap();
    dx.set_model_mesh_draw_blend_mode(&model, 0, Some(BlendMode::Add))
        .unwrap();
    dx.set_model_mesh_draw_blend_param(&model, 0, Some(9))
        .unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("a.mv1");
    dx.save_model_to_mv1_file(&model, &path, None, &SaveMv1Options::default())
        .unwrap();
    let saved = dx.load_model(&path).unwrap();
    let values = [0, 1, 2].map(|mesh| {
        (
            dx.model_mesh_base_visible(&saved, mesh).unwrap(),
            dx.model_mesh_visible(&saved, mesh).unwrap(),
            dx.model_mesh_back_culling(&saved, mesh).unwrap(),
            dx.model_mesh_use_vertex_diffuse_color(&saved, mesh)
                .unwrap(),
            dx.model_mesh_use_vertex_specular_color(&saved, mesh)
                .unwrap(),
        )
    });
    assert_eq!(
        values,
        [
            (true, true, Culling::Right, false, false),
            (false, false, Culling::Left, false, true),
            (true, true, Culling::None, true, false),
        ]
    );
    assert_eq!(dx.model_mesh_opacity_rate(&saved, 0), Ok(1.0));
    assert_eq!(dx.model_mesh_draw_blend_mode(&saved, 0), Ok(None));
    assert_eq!(dx.model_mesh_draw_blend_param(&saved, 0), Ok(None));
    assert_eq!(
        dx.model_material_draw_blend_mode(&saved, 2),
        Ok((BlendMode::Alpha, 255))
    );
    dx.end().unwrap();
}

/// メッシュの番号を受け取るすべての関数を呼ぶ。値の引数は正しい。
fn call_all(dx: &Dx, model: &Model, mesh: usize) -> Vec<Result<(), Error>> {
    let mut results = vec![
        dx.model_mesh_material(model, mesh).map(drop),
        dx.model_mesh_vertex_num(model, mesh).map(drop),
        dx.model_mesh_triangle_num(model, mesh).map(drop),
        dx.model_mesh_max_position(model, mesh).map(drop),
        dx.model_mesh_min_position(model, mesh).map(drop),
        dx.model_mesh_triangle_list_num(model, mesh).map(drop),
        dx.model_mesh_triangle_list(model, mesh, 0).map(drop),
        dx.model_mesh_shape_flag(model, mesh).map(drop),
        dx.model_mesh_semi_trans_state(model, mesh).map(drop),
        dx.set_model_mesh_visible(model, mesh, true),
        dx.model_mesh_visible(model, mesh).map(drop),
        dx.set_model_mesh_opacity_rate(model, mesh, 1.0),
        dx.model_mesh_opacity_rate(model, mesh).map(drop),
        dx.set_model_mesh_draw_blend_mode(model, mesh, Some(BlendMode::Add)),
        dx.set_model_mesh_draw_blend_mode(model, mesh, None),
        dx.model_mesh_draw_blend_mode(model, mesh).map(drop),
        dx.set_model_mesh_draw_blend_param(model, mesh, None),
        dx.model_mesh_draw_blend_param(model, mesh).map(drop),
        dx.set_model_mesh_base_visible(model, mesh, true),
        dx.model_mesh_base_visible(model, mesh).map(drop),
        dx.set_model_mesh_back_culling(model, mesh, Culling::Left),
        dx.model_mesh_back_culling(model, mesh).map(drop),
        dx.set_model_mesh_use_vertex_diffuse_color(model, mesh, false),
        dx.model_mesh_use_vertex_diffuse_color(model, mesh)
            .map(drop),
        dx.set_model_mesh_use_vertex_specular_color(model, mesh, false),
        dx.model_mesh_use_vertex_specular_color(model, mesh)
            .map(drop),
    ];
    for (set, get, ..) in COLOR_SCALES {
        results.push(set(dx, model, mesh, ONE));
        results.push(get(dx, model, mesh).map(drop));
    }
    results
}

#[test]
fn ない番号のメッシュと別のdxのモデルを拒む() {
    let _lock = common::lock();
    let old = init();
    let old_model = stripes(&old);
    old.end().unwrap();
    let dx = init();
    let model = stripes(&dx);
    for mesh in [3, usize::MAX] {
        for result in call_all(&dx, &model, mesh) {
            assert_invalid(result, "mesh_index");
        }
    }
    for (index, result) in call_all(&dx, &old_model, 0).into_iter().enumerate() {
        assert_eq!(result, Err(Error::HandleOwnerMismatch), "{index}");
    }
    assert_eq!(
        dx.model_mesh_num(&old_model),
        Err(Error::HandleOwnerMismatch)
    );
    // 最後の番号は使える。
    for (index, result) in call_all(&dx, &model, 2).into_iter().enumerate() {
        assert_eq!(result, Ok(()), "{index}");
    }
    // メッシュのないモデル。
    let empty = load(&dx, source(Vec::new(), Vec::new()));
    assert_eq!(dx.model_mesh_num(&empty), Ok(0));
    assert_invalid(dx.model_mesh_material(&empty, 0), "mesh_index");
    dx.end().unwrap();
}

#[test]
fn 正しくない値を拒んで設定を変えない() {
    let _lock = common::lock();
    let dx = init();
    let model = stripes(&dx);
    // 失敗したときに、既定値に戻る誤りも見つけられるように、初めに別の値にする。
    let half = ColorF::new(0.5, 0.75, 0.25, 0.5);
    for (set, ..) in COLOR_SCALES {
        set(&dx, &model, 1, half).unwrap();
    }
    dx.set_model_mesh_opacity_rate(&model, 1, 0.5).unwrap();
    dx.set_model_mesh_draw_blend_mode(&model, 1, Some(BlendMode::Add))
        .unwrap();
    let before = draw(&dx, &model);
    for bad in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        COLOR_LIMIT.next_up(),
        -COLOR_LIMIT.next_up(),
    ] {
        for (set, ..) in COLOR_SCALES {
            for index in 0..4 {
                let mut color = [1.0; 4];
                color[index] = bad;
                let [r, g, b, a] = color;
                assert_invalid(set(&dx, &model, 1, ColorF::new(r, g, b, a)), "scale");
            }
        }
    }
    assert_invalid(dx.set_model_mesh_opacity_rate(&model, 1, f32::NAN), "rate");
    let copy = BlendDesc {
        src: Blend::One,
        dest: Blend::Zero,
        op: BlendOp::Add,
    };
    let custom = BlendMode::Custom(CustomBlend {
        rgb: copy,
        alpha: copy,
    });
    let result = dx.set_model_mesh_draw_blend_mode(&model, 1, Some(custom));
    assert_invalid(result, "blend_mode");
    for (_, get, ..) in COLOR_SCALES {
        assert_eq!(get(&dx, &model, 1), Ok(half));
    }
    assert_eq!(dx.model_mesh_opacity_rate(&model, 1), Ok(0.5));
    assert_eq!(
        dx.model_mesh_draw_blend_mode(&model, 1),
        Ok(Some(BlendMode::Add))
    );
    let after = draw(&dx, &model);
    assert_ne!(stripe_pixel(&after, 1), BACK);
    assert_pixels(&after, |x, y| before.pixel(x, y));
    assert_eq!((after.width, after.height), (WIDTH, HEIGHT));
    dx.end().unwrap();
}
