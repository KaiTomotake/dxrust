//! モデルの描画の試験のうち、描く場所、描くもの、描く順序に関するもの。
//!
//! 期待値は、頂点と行列から手で計算した画面の座標と、原典の`DxModel.cpp`の処理から決めた。
//! `scene::set_ortho_camera`では、ワールド座標の1が1画素になる。

#![cfg(windows)]

mod common;

use std::{
    cell::Cell,
    f32::consts::{FRAC_PI_2, PI},
};

use common::{
    assert_pixels,
    graph::{Rgba, clear, screen},
    model::{bone, f, load, polygon, set_weights, source},
    scene::{FACING, HEIGHT, WIDTH, builder, in_polygon, set_ortho_camera, v},
};
use dxrust::{
    ColorF,
    CoreError,
    Dx,
    Error,
    Matrix,
    MatrixD,
    MeshCategory,
    Model,
    PrimitiveType,
    SemiTransDrawMode,
    Vector,
    VectorD,
    Vertex3d,
    get_color,
    testing::Image,
};
use dxrust_model::{DrawBlendMode, Material, MaterialType, SourceFrame, SourceModel};

const BACK: Rgba = [9, 8, 7, 255];
const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx
}

fn material([r, g, b, a]: Rgba) -> Material {
    let [r, g, b, a] = [r, g, b, a].map(|value| f32::from(value) / 255.0);
    Material {
        diffuse: ColorF::new(r, g, b, a),
        ..Default::default()
    }
}

/// モデルの座標で、X軸の正の向きに長く、Y軸の正の側だけにある三角形。画素の中心を通らない。
const SHAPE: [VectorD; 3] = [
    VectorD::new(1.2, 2.3, 0.0),
    VectorD::new(12.1, 2.3, 0.0),
    VectorD::new(1.2, -3.6, 0.0),
];

/// 赤い`SHAPE`を、裏からも見えるようにしたモデル。
fn shape_source() -> SourceModel {
    let mut mesh = polygon(0, &SHAPE);
    mesh.back_culling = false;
    source(vec![mesh], vec![material(RED)])
}

#[track_caller]
fn assert_same(actual: &Image, expected: &Image) {
    assert_pixels(actual, |x, y| expected.pixel(x, y));
}

#[track_caller]
fn render(dx: &Dx, model: &Model) -> Image {
    render_with(dx, || dx.draw_model(model))
}

#[track_caller]
fn render_with(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

/// ワールド座標の凸多角形を、画面の座標にする。
fn on_screen(points: &[VectorD]) -> Vec<(f64, f64)> {
    let (x, y) = (f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0);
    points
        .iter()
        .map(|point| (x + point.x, y - point.y))
        .collect()
}

/// ワールド座標の`polygons`を、順に塗った画面になることを確かめる。
#[track_caller]
fn assert_polygons(image: &Image, polygons: &[(&[VectorD], Rgba)]) {
    let polygons: Vec<_> = polygons
        .iter()
        .map(|&(points, color)| (on_screen(points), color))
        .collect();
    let painted: Vec<_> = polygons.iter().map(|_| Cell::new(0)).collect();
    assert_pixels(image, |x, y| {
        let mut pixel = BACK;
        for ((points, color), painted) in polygons.iter().zip(&painted) {
            if in_polygon(points, x, y) {
                pixel = *color;
                painted.set(painted.get() + 1);
            }
        }
        pixel
    });
    assert!(
        painted.iter().all(|num| num.get() > 4),
        "画面に映っていない"
    );
}

#[test]
fn 位置と回転と拡大率で描く場所が決まる() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, shape_source());
    let check = |expected: fn(VectorD) -> VectorD| {
        let points = SHAPE.map(expected);
        assert_polygons(&render(&dx, &model), &[(&points, RED)]);
    };
    let zero = Vector::new(0.0, 0.0, 0.0);
    dx.set_model_position(&model, v(0.0, 0.0, 50.0)).unwrap();
    check(|p| p);
    dx.set_model_position(&model, v(-20.0, 11.0, 50.0)).unwrap();
    check(|p| v(p.x - 20.0, p.y + 11.0, 0.0));
    dx.set_model_scale(&model, Vector::new(2.0, 3.0, 5.0))
        .unwrap();
    check(|p| v(p.x * 2.0 - 20.0, p.y * 3.0 + 11.0, 0.0));
    // 図形の描画に使う行列は、影響しない。
    dx.set_transform_to_world(MatrixD::translation(v(3.0, 4.0, 5.0)))
        .unwrap();
    check(|p| v(p.x * 2.0 - 20.0, p.y * 3.0 + 11.0, 0.0));

    // 拡大の後に、Z軸を中心に90度回すと、XがYに、Yが-Xに移る。
    dx.set_model_rotation_xyz(&model, Vector::new(0.0, 0.0, FRAC_PI_2))
        .unwrap();
    check(|p| v(p.y * -3.0 - 20.0, p.x * 2.0 + 11.0, 0.0));
    // Z軸の回転は、X軸やY軸の回転で裏返した後になる。逆の順なら、どちらも原点を中心に180度回った場所になる。
    dx.set_model_rotation_xyz(&model, Vector::new(PI, 0.0, FRAC_PI_2))
        .unwrap();
    check(|p| v(p.y * 3.0 - 20.0, p.x * 2.0 + 11.0, 0.0));
    dx.set_model_rotation_xyz(&model, Vector::new(0.0, PI, FRAC_PI_2))
        .unwrap();
    check(|p| v(p.y * -3.0 - 20.0, p.x * -2.0 + 11.0, 0.0));
    dx.set_model_rotation_xyz(&model, Vector::new(0.0, PI, 0.0))
        .unwrap();
    check(|p| v(p.x * -2.0 - 20.0, p.y * 3.0 + 11.0, 0.0));

    // 回転の行列。平行移動は使わない。
    let rotation = MatrixD::rotation_z(-std::f64::consts::FRAC_PI_2);
    let moved = rotation * MatrixD::translation(v(100.0, 200.0, 300.0));
    dx.set_model_rotation_matrix(&model, moved).unwrap();
    check(|p| v(p.y * 3.0 - 20.0, p.x * -2.0 + 11.0, 0.0));
    // Z軸を手前に、Y軸を左に向けると、X軸は、左手座標系なので、下に向く。
    let left = Vector::new(-1.0, 0.0, 0.0);
    dx.set_model_rotation_zy_axis(&model, f(FACING), left, 0.0)
        .unwrap();
    check(|p| v(p.y * -3.0 - 20.0, p.x * -2.0 + 11.0, 0.0));
    // 正面(Zの負の向き)を奥に向けると、裏返しになる。
    dx.set_model_rotation_y_use_dir(&model, Vector::new(0.0, 9.0, 2.0), 0.0)
        .unwrap();
    check(|p| v(p.x * -2.0 - 20.0, p.y * 3.0 + 11.0, 0.0));
    dx.set_model_rotation_y_use_dir(&model, Vector::new(0.0, 9.0, 2.0), PI)
        .unwrap();
    check(|p| v(p.x * 2.0 - 20.0, p.y * 3.0 + 11.0, 0.0));

    // 行列を設定すると、ほかの値を使わない。
    let matrix = MatrixD::scaling(v(-1.0, 2.0, 1.0)) * MatrixD::translation(v(4.0, 5.0, 50.0));
    dx.set_model_matrix(&model, Some(matrix)).unwrap();
    check(|p| v(4.0 - p.x, p.y * 2.0 + 5.0, 0.0));
    let single = Matrix::translation(Vector::new(1.0, -2.0, 50.0));
    dx.set_model_matrix(&model, Some(single.into())).unwrap();
    check(|p| v(p.x + 1.0, p.y - 2.0, 0.0));
    dx.set_model_matrix(&model, None).unwrap();
    dx.set_model_rotation_xyz(&model, zero).unwrap();
    check(|p| v(p.x * 2.0 - 20.0, p.y * 3.0 + 11.0, 0.0));
    dx.end().unwrap();
}

#[test]
fn フレームの親子の行列を順に掛ける() {
    let _lock = common::lock();
    let dx = init();
    let frame = |parent, x, ignore_parent_transform| SourceFrame {
        parent,
        translate: Vector::new(x, 1.0, 0.0),
        scale: Vector::new(2.0, 1.0, 1.0),
        ignore_parent_transform,
        meshes: vec![polygon(0, &SHAPE)],
        ..Default::default()
    };
    let model = load(
        &dx,
        SourceModel {
            frames: vec![
                frame(None, -14.0, false),
                frame(Some(0), 5.0, false),
                frame(Some(1), 7.0, true),
            ],
            materials: vec![material(RED)],
            ..Default::default()
        },
    );
    dx.set_model_position(&model, v(-2.0, -5.0, 50.0)).unwrap();
    let place = |scale: f64, x: f64, y: f64| SHAPE.map(|p| v(p.x * scale + x, p.y + y, 0.0));
    let check = |draw: &dyn Fn() -> Result<(), Error>, expected: &[[VectorD; 3]]| {
        let expected: Vec<_> = expected.iter().map(|points| (&points[..], RED)).collect();
        assert_polygons(&render_with(&dx, draw), &expected);
    };
    // 親は、x * 2 - 14 - 2。子は、(x * 2 + 5) * 2 - 14 - 2。親を使わないフレームは、x * 2 + 7 - 2。
    let frames = [
        place(2.0, -16.0, -4.0),
        place(4.0, -6.0, -3.0),
        place(2.0, 5.0, -4.0),
    ];
    check(&|| dx.draw_model(&model), &frames);
    // 1つのフレームだけを描く。子のフレームは描かない。
    for (index, expected) in frames.iter().enumerate() {
        check(&|| dx.draw_model_frame(&model, index), &[*expected]);
        check(&|| dx.draw_model_mesh(&model, index), &[*expected]);
        check(&|| dx.draw_model_triangle_list(&model, index), &[*expected]);
    }
    dx.end().unwrap();
}

/// 中心が原点の、1辺が`size`の正方形。
fn square(size: f64, z: f64) -> [VectorD; 4] {
    let half = size / 2.0;
    [
        v(-half, half, z),
        v(half, half, z),
        v(half, -half, z),
        v(-half, -half, z),
    ]
}

#[test]
fn ボーンの行列を影響の強さで混ぜる() {
    let _lock = common::lock();
    let dx = init();
    // 1個から4個、5個から8個、9個以上のボーンが影響する頂点は、別の方法で描く。
    for bone_num in [1, 2, 4, 5, 8, 9, 60] {
        // ボーン`i`は、フレームの初期状態との差で、(step * i, i, 0)だけ動く。
        let step = 0.5;
        let mut frames = vec![SourceFrame::default()];
        frames.extend((0..bone_num).map(|i| SourceFrame {
            parent: Some(0),
            translate: Vector::new(100.0 + step * i as f32, 0.0, i as f32),
            ..Default::default()
        }));
        let mut mesh = polygon(0, &SHAPE);
        // 使う順序と番号が違うように、ボーンの順を逆にする。
        mesh.bones = (0..bone_num)
            .rev()
            .map(|i| {
                bone(
                    i + 1,
                    Matrix::translation(Vector::new(-100.0, i as f32 * 0.25, 0.0)),
                )
            })
            .collect();
        // 強さの合計は1にならない。
        let even: Vec<_> = (0..bone_num).map(|bone| (bone, 0.5)).collect();
        let last = [(bone_num - 1, 0.3), (0, 0.6)];
        set_weights(&mut mesh, &[&even, &[(0, 1.0)], &last]);
        frames[0].meshes = vec![mesh];
        let model = load(
            &dx,
            SourceModel {
                frames,
                materials: vec![material(RED)],
                ..Default::default()
            },
        );
        dx.set_model_position(&model, v(-15.0, -5.0, 1.0)).unwrap();
        let highest = (bone_num - 1) as f64;
        let mean = |points: [f64; 3]| points.map(|i| v(f64::from(step) * i, i * 0.25, 0.0));
        let last = if bone_num == 1 {
            0.0
        } else {
            highest * 2.0 / 3.0
        };
        let moves = mean([highest / 2.0, highest, last]);
        let points = [0, 1, 2].map(|i| SHAPE[i] + moves[i] + v(-15.0, -5.0, 0.0));
        assert_polygons(&render(&dx, &model), &[(&points, RED)]);
    }
    dx.end().unwrap();
}

#[test]
fn フレームごとに別のボーンで動かす() {
    let _lock = common::lock();
    let dx = init();
    // GPUで動かす頂点と、CPUで動かす頂点。
    for bone_num in [2, 9] {
        let frame = |x: f32| {
            let mut mesh = polygon(0, &square(6.0, 50.0));
            // 同じボーンは1つにまとまるので、行列を少し変える。
            mesh.bones = (0..bone_num)
                .map(|i| {
                    let translation = Vector::new(x, i as f32 / 1024.0, 0.0);
                    bone(0, Matrix::translation(translation))
                })
                .collect();
            let weights: Vec<_> = (0..bone_num).map(|bone| (bone, 1.0)).collect();
            set_weights(&mut mesh, &[&weights[..]; 4]);
            SourceFrame {
                meshes: vec![mesh],
                ..Default::default()
            }
        };
        let model = load(
            &dx,
            SourceModel {
                frames: vec![frame(-12.0), frame(15.0)],
                materials: vec![material(RED)],
                ..Default::default()
            },
        );
        let [left, right] =
            [-12.0, 15.0].map(|x| square(6.0, 50.0).map(|point| point + v(x, 0.0, 0.0)));
        assert_polygons(&render(&dx, &model), &[(&left, RED), (&right, RED)]);
    }
    dx.end().unwrap();
}

#[test]
fn 多くのボーンを使うメッシュを分けて描く() {
    let _lock = common::lock();
    let dx = init();
    // 1つの三角形のリストで使えるボーンは54個まで。
    for num in [20_usize, 54, 55, 60, 120] {
        let place = |i: usize| {
            v(
                (i % 12) as f64 * 5.0 - 28.0,
                (i / 12) as f64 * 4.0 - 20.0,
                0.0,
            )
        };
        let shape = square(3.8, 50.0);
        let mut mesh = polygon(0, &shape);
        mesh.positions = Vec::new();
        mesh.faces = Vec::new();
        // それぞれのボーンが、同じ場所にある四角形を、別の場所に動かす。
        for i in 0..num {
            let mut part = polygon(0, &shape);
            set_weights(&mut part, &[&[(i, 1.0)][..]; 4]);
            for corner in &mut part.faces[0].corners {
                corner.position += i * 4;
            }
            mesh.positions.append(&mut part.positions);
            mesh.faces.append(&mut part.faces);
            mesh.bones.push(bone(0, Matrix::translation(f(place(i)))));
        }
        let model = load(&dx, source(vec![mesh], vec![material(RED)]));
        let squares: Vec<_> = (0..num)
            .map(|i| shape.map(|point| point + place(i)))
            .collect();
        let expected: Vec<_> = squares.iter().map(|square| (&square[..], RED)).collect();
        assert_polygons(&render(&dx, &model), &expected);
    }
    dx.end().unwrap();
}

#[test]
fn 材質のアルファがほとんど0なら描かない() {
    let _lock = common::lock();
    let dx = init();
    for (alpha, is_drawn) in [(1e-7, false), (2e-7, true)] {
        let mut clear = material(RED);
        clear.diffuse.a = alpha;
        clear.draw_blend_mode = DrawBlendMode::NoBlend;
        let model = load(&dx, source(vec![polygon(0, &SHAPE)], vec![clear]));
        let image = render(&dx, &model);
        let is_same = image.pixels.iter().all(|&pixel| pixel == BACK);
        assert_eq!(!is_same, is_drawn, "{alpha}");
    }
    dx.end().unwrap();
}

#[test]
fn 原点から遠くてもカメラの近くのモデルはずれない() {
    let _lock = common::lock();
    let dx = init();
    let mut skinned = polygon(0, &SHAPE);
    skinned.bones = (0..9).map(|_| bone(0, Matrix::IDENTITY)).collect();
    let few: &[(usize, f32)] = &[(0, 0.5), (1, 0.5)];
    let many: Vec<_> = (0..9).map(|bone| (bone, 1.0)).collect();
    let mut free = skinned.clone();
    set_weights(&mut skinned, &[few; 3]);
    set_weights(&mut free, &[&many[..]; 3]);
    for mesh in [polygon(0, &SHAPE), skinned, free] {
        let model = load(&dx, source(vec![mesh], vec![material(RED)]));
        // `f32`では、最も細かくても64ずつの値になる。
        let far = v(1e9 + 0.25, -2e9 - 0.5, 3e9);
        for origin in [v(0.0, 0.0, 0.0), far] {
            let front = origin + v(0.0, 0.0, 1.0);
            dx.set_camera_position_and_target_up_vec_y(origin, front)
                .unwrap();
            let position = origin + v(-5.0, 3.0, 50.0);
            dx.set_model_matrix(&model, None).unwrap();
            dx.set_model_position(&model, position).unwrap();
            let points = SHAPE.map(|p| p + v(-5.0, 3.0, 0.0));
            assert_polygons(&render(&dx, &model), &[(&points, RED)]);
            assert_eq!(dx.model_position(&model).unwrap(), position);
            let matrix = MatrixD::translation(position + v(1.0, 0.0, 0.0));
            dx.set_model_matrix(&model, Some(matrix)).unwrap();
            let points = SHAPE.map(|p| p + v(-4.0, 3.0, 0.0));
            assert_polygons(&render(&dx, &model), &[(&points, RED)]);
        }
    }
    dx.end().unwrap();
}

/// モデルと同じ設定で、ワールド座標の多角形を、図形として描く。
fn draw_polygon(dx: &Dx, points: &[VectorD], color: Rgba) -> Result<(), Error> {
    let vertices: Vec<_> = points
        .iter()
        .map(|&position| Vertex3d {
            position,
            normal: FACING,
            uv: (0.0, 0.0),
            diffuse: common::graph::color(color),
            specular: get_color(0, 0, 0),
        })
        .collect();
    dx.set_use_z_buffer_3d(true);
    dx.set_write_z_buffer_3d(true);
    dx.draw_primitive_3d(&vertices, PrimitiveType::TriangleFan, None, true)
}

/// `polygons`を順に描いた画面。
#[track_caller]
fn render_polygons(dx: &Dx, polygons: &[([VectorD; 4], Rgba)]) -> Image {
    render_with(dx, || {
        polygons
            .iter()
            .try_for_each(|(points, color)| draw_polygon(dx, points, *color))
    })
}

const GLASS_GREEN: Rgba = [0, 255, 0, 128];
const GLASS_BLUE: Rgba = [0, 0, 255, 100];

/// 手前から、半透明の青、半透明の緑、不透明な赤の順に重なるモデル。緑、赤、青の順に並び、
/// 材質の番号は、赤、青、緑の順。
fn layered_source() -> SourceModel {
    let meshes = vec![
        polygon(2, &square(20.0, 40.0)),
        polygon(0, &square(30.0, 50.0)),
        polygon(1, &square(10.0, 30.0)),
    ];
    source(
        meshes,
        [RED, GLASS_BLUE, GLASS_GREEN].map(material).to_vec(),
    )
}

#[test]
fn 半透明のメッシュを不透明なメッシュの後に描く() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, layered_source());
    let red = (square(30.0, 50.0), RED);
    let green = (square(20.0, 40.0), GLASS_GREEN);
    let blue = (square(10.0, 30.0), GLASS_BLUE);
    let [ordered, by_material, solid, glass] = [
        &[red, green, blue][..],
        &[red, blue, green],
        &[red],
        &[green, blue],
    ]
    .map(|polygons| render_polygons(&dx, polygons));
    // 描く順序で、手前の青に隠れる緑が変わる。
    assert!(ordered.pixels != by_material.pixels);
    assert!(ordered.pixels != render_polygons(&dx, &[green, red, blue]).pixels);

    let mut numbered = layered_source();
    numbered.material_number_order_draw = true;
    let numbered = load(&dx, numbered);
    assert!(!dx.model_material_number_order_flag(&model).unwrap());
    assert!(dx.model_material_number_order_flag(&numbered).unwrap());
    let nothing = render_polygons(&dx, &[]);
    let all = render_polygons(&dx, &[green]);
    for (mode, by_order, by_number) in [
        (SemiTransDrawMode::Always, &ordered, &by_material),
        // 材質の番号の順に描くモデルは、すべてを不透明とみなす。
        (SemiTransDrawMode::NotSemiTransOnly, &solid, &by_material),
        (SemiTransDrawMode::SemiTransOnly, &glass, &nothing),
    ] {
        dx.set_model_semi_trans_draw_mode(mode);
        for (model, whole) in [(&model, by_order), (&numbered, by_number)] {
            assert_same(&render(&dx, model), whole);
            let frame = render_with(&dx, || dx.draw_model_frame(model, 0));
            assert_same(&frame, by_order);
            // 1つのメッシュと三角形のリストは、いつも描く。
            for draw in [Dx::draw_model_mesh, Dx::draw_model_triangle_list] {
                let image = render_with(&dx, || draw(&dx, model, 0));
                assert_same(&image, &all);
            }
        }
    }
    dx.end().unwrap();
}

#[test]
fn 不透明度を下げても元から不透明なメッシュを先に描く() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, layered_source());
    dx.set_model_opacity_rate(&model, 0.5).unwrap();
    let image = render(&dx, &model);
    // すべて半透明になる。赤が先でなければ、緑と青の奥に赤が残らない。
    let expected = |[r, g, b, a]: Rgba, back: [f64; 3]| {
        let alpha = f64::from(a) / 255.0 * 0.5;
        let color = [r, g, b].map(f64::from);
        [0, 1, 2].map(|i| back[i] + (color[i] - back[i]) * alpha)
    };
    let red = expected(RED, [9.0, 8.0, 7.0]);
    let green = expected(GLASS_GREEN, red);
    let blue = expected(GLASS_BLUE, green);
    let center = |offset| image.pixel(WIDTH / 2 + offset, HEIGHT / 2);
    for (offset, expected) in [(12, red), (7, green), (2, blue)] {
        let actual = center(offset);
        for i in 0..3 {
            // 3回までの、8ビットへの丸めの誤差。
            assert!(
                (f64::from(actual[i]) - expected[i]).abs() <= 2.0,
                "{actual:?} {expected:?}"
            );
        }
    }
    dx.set_model_semi_trans_draw_mode(SemiTransDrawMode::NotSemiTransOnly);
    assert_pixels(&render(&dx, &model), |_, _| BACK);
    dx.end().unwrap();
}

#[test]
fn 表示しないメッシュは描かない() {
    let _lock = common::lock();
    let dx = init();
    let mut hidden = SourceFrame {
        visible: false,
        parent: Some(0),
        meshes: vec![polygon(1, &square(6.0, 30.0))],
        ..Default::default()
    };
    let mut model = source(
        vec![polygon(0, &square(10.0, 50.0))],
        vec![material(RED), material(GREEN)],
    );
    model.frames.push(hidden.clone());
    // 隠したフレームの子も隠れる。
    (hidden.visible, hidden.parent) = (true, Some(1));
    model.frames.push(hidden);
    let model = load(&dx, model);
    let red = square(10.0, 50.0);
    let shown = |dx: &Dx| assert_polygons(&render(dx, &model), &[(&red, RED)]);
    let nothing = |image: Image| assert_pixels(&image, |_, _| BACK);
    shown(&dx);
    for frame in [1, 2] {
        nothing(render_with(&dx, || dx.draw_model_frame(&model, frame)));
        nothing(render_with(&dx, || dx.draw_model_mesh(&model, frame)));
        nothing(render_with(&dx, || {
            dx.draw_model_triangle_list(&model, frame)
        }));
    }

    dx.set_model_visible(&model, false).unwrap();
    nothing(render(&dx, &model));
    nothing(render_with(&dx, || dx.draw_model_mesh(&model, 0)));
    dx.set_model_visible(&model, true).unwrap();
    shown(&dx);
    dx.set_model_mesh_category_visible(&model, MeshCategory::Normal, false)
        .unwrap();
    nothing(render(&dx, &model));
    nothing(render_with(&dx, || dx.draw_model_triangle_list(&model, 0)));
    dx.set_model_mesh_category_visible(&model, MeshCategory::Normal, true)
        .unwrap();
    shown(&dx);

    // 材質と倍率のアルファの積が1e-7以下なら、合成しない方法でも、頂点の色を使っても描かない。
    let mut faint = material(RED);
    faint.draw_blend_mode = DrawBlendMode::NoBlend;
    let mut mesh = polygon(0, &square(10.0, 50.0));
    mesh.vertex_colors = vec![ColorF::new(1.0, 0.0, 0.0, 1.0)];
    let faint = load(&dx, source(vec![mesh], vec![faint]));
    let scale = |alpha| ColorF::new(1.0, 1.0, 1.0, alpha);
    for use_vertex_color in [false, true] {
        dx.set_model_use_vertex_diffuse_color(&faint, use_vertex_color)
            .unwrap();
        for (alpha, is_drawn) in [(2e-7, true), (1e-7, false), (0.0, false), (-1.0, false)] {
            dx.set_model_diffuse_color_scale(&faint, scale(alpha))
                .unwrap();
            let image = render(&dx, &faint);
            let center = image.pixel(WIDTH / 2, HEIGHT / 2);
            assert_eq!(center != BACK, is_drawn, "{alpha} {use_vertex_color}");
        }
    }
    dx.end().unwrap();
}

#[test]
fn 面の表だけを描く() {
    let _lock = common::lock();
    let dx = init();
    let front = square(10.0, 50.0);
    let mut back = front;
    back.reverse();
    for (points, back_culling, is_drawn) in [
        (front, true, true),
        (back, true, false),
        (front, false, true),
        (back, false, true),
    ] {
        let mut mesh = polygon(0, &points);
        mesh.back_culling = back_culling;
        let model = load(&dx, source(vec![mesh], vec![material(RED)]));
        let image = render(&dx, &model);
        if is_drawn {
            assert_polygons(&image, &[(&front, RED)]);
        } else {
            assert_pixels(&image, |_, _| BACK);
        }
        // 裏返す拡大率では、表も裏返る。
        if back_culling {
            dx.set_model_scale(&model, Vector::new(-1.0, 1.0, 1.0))
                .unwrap();
            let image = render(&dx, &model);
            assert_eq!(image.pixel(WIDTH / 2, HEIGHT / 2) == BACK, is_drawn);
        }
    }
    dx.end().unwrap();
}

#[test]
fn 法線と三角形の辺を線で描く() {
    let _lock = common::lock();
    let dx = init();
    // 法線は、左上を向く。MV1には、長さを1にした値を記録する。
    let slope = v(-0.6, 0.8, 0.0);
    let mut rigid = polygon(0, &SHAPE);
    rigid.normals = vec![f(slope)];
    let mut skinned = rigid.clone();
    skinned.bones = (0..2)
        .map(|i| {
            bone(
                0,
                Matrix::translation(Vector::new(i as f32 * 4.0, 0.0, 0.0)),
            )
        })
        .collect();
    set_weights(&mut skinned, &[&[(0, 0.5), (1, 0.5)][..]; 3]);
    let mut source = source(vec![rigid, skinned], vec![material(RED)]);
    // 表示しないフレームも描く。
    source.frames[0].visible = false;
    let model = load(&dx, source);
    dx.set_model_position(&model, v(-3.07, -6.03, 50.0))
        .unwrap();
    dx.set_model_scale(&model, Vector::new(1.0, 2.0, 1.0))
        .unwrap();
    let place = |p: VectorD, x: f64| v(p.x - 3.07 + x, p.y * 2.0 - 6.03, 50.0);
    // 面に垂直な向きは、拡大率の逆数で伸び縮みする。長さは1にする。
    let normal = v(-3.0, 2.0, 0.0).normalize().unwrap();
    let triangles = [0.0, 2.0].map(|x| SHAPE.map(|point| place(point, x)));
    let color = common::graph::color(BLUE);
    let draw_normals = |length: f64| {
        for start in triangles.as_flattened() {
            dx.draw_line_3d(*start, *start + normal * length, color)
                .unwrap();
        }
    };
    let draw_sides = || {
        for [a, b, c] in triangles {
            for (start, end) in [(a, b), (b, c), (c, a)] {
                dx.draw_line_3d(start, end, color).unwrap();
            }
        }
    };
    let world = MatrixD::translation(v(9.0, 0.0, 0.0));
    let mut images = Vec::new();
    for (normal_length, sides) in [
        (None, false),
        (Some(7.5), false),
        (Some(-5.0), true),
        (None, true),
    ] {
        let expected = render_with(&dx, || {
            normal_length.map(draw_normals);
            sides.then(draw_sides);
            Ok(())
        });
        // 図形の描画に使う行列は影響せず、変わらない。色のアルファも影響しない。
        dx.set_transform_to_world(world).unwrap();
        let faint = common::graph::color([0, 0, 255, 0]);
        let length = normal_length.map(|length| length as f32);
        let actual = render_with(&dx, || {
            dx.draw_model_debug(&model, faint, length, sides, false)
        });
        assert_eq!(dx.transform_to_world_matrix(), world);
        dx.set_transform_to_world(MatrixD::IDENTITY).unwrap();
        assert_same(&actual, &expected);
        images.push(actual.pixels);
    }
    assert!(images[0].iter().all(|&pixel| pixel == BACK));
    images.sort();
    images.dedup();
    assert_eq!(images.len(), 4);
    for length in [f32::NAN, f32::INFINITY] {
        assert!(matches!(
            dx.draw_model_debug(&model, color, Some(length), true, false),
            Err(Error::Core(CoreError::InvalidArgument { .. }))
        ));
    }
    dx.end().unwrap();
}

#[test]
fn 描けないときは何も描かずにエラーを返す() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, layered_source());
    type Draw<'a> = &'a dyn Fn(&Model) -> Result<(), Error>;
    let draws: [(&str, Draw<'_>); 5] = [
        ("draw_model", &|model| dx.draw_model(model)),
        ("draw_model_frame", &|model| dx.draw_model_frame(model, 0)),
        ("draw_model_mesh", &|model| dx.draw_model_mesh(model, 0)),
        ("list", &|model| dx.draw_model_triangle_list(model, 0)),
        ("debug", &|model| {
            dx.draw_model_debug(model, get_color(1, 2, 3), Some(1.0), true, false)
        }),
    ];
    let is_invalid = |result: Result<(), Error>| {
        matches!(result, Err(Error::Core(CoreError::InvalidArgument { .. })))
    };
    // ない番号と、最後の番号。
    for index in [1, 3, usize::MAX] {
        assert!(is_invalid(dx.draw_model_frame(&model, index)));
    }
    for index in [3, 4, usize::MAX] {
        assert!(is_invalid(dx.draw_model_mesh(&model, index)));
        assert!(is_invalid(dx.draw_model_triangle_list(&model, index)));
    }
    dx.draw_model_mesh(&model, 2).unwrap();
    dx.draw_model_triangle_list(&model, 2).unwrap();

    // 2つ目のメッシュだけが、遠すぎて描けない。
    let mut frames = layered_source();
    frames.frames.push(SourceFrame {
        translate: Vector::new(f32::MAX, 0.0, 0.0),
        scale: Vector::new(2.0, 2.0, 2.0),
        meshes: vec![polygon(0, &[v(f64::from(f32::MAX), 0.0, 0.0); 3])],
        ..Default::default()
    });
    let far = load(&dx, frames);
    let image = render_with(&dx, || {
        assert!(is_invalid(dx.draw_model(&far)));
        assert!(is_invalid(dx.draw_model_frame(&far, 1)));
        Ok(())
    });
    assert_pixels(&image, |_, _| BACK);
    dx.draw_model_frame(&far, 0).unwrap();
    // 負の側と、輪郭線の分だけが超える場合。
    let one = |translate: f32, x: f64, outline_width: f32| {
        let mut toon = material(RED);
        toon.toon.material_type = MaterialType::Toon;
        toon.toon.outline_width = outline_width;
        let mut source = source(vec![polygon(0, &[v(x, 0.0, 0.0); 3])], vec![toon]);
        source.frames[0].translate = Vector::new(translate, 0.0, 0.0);
        source.frames[0].scale = Vector::new(2.0, 2.0, 2.0);
        load(&dx, source)
    };
    assert!(is_invalid(dx.draw_model(&one(
        -f32::MAX,
        -f64::from(f32::MAX),
        0.0
    ))));
    dx.draw_model(&one(0.0, 1.0, 1.0)).unwrap();
    assert!(is_invalid(dx.draw_model(&one(0.0, 1.0, f32::MAX))));
    // `f64`の範囲も超える。
    dx.set_model_matrix(&model, Some(MatrixD::scaling(v(1e308, 1e308, 1e308))))
        .unwrap();
    for (name, draw) in &draws {
        assert!(is_invalid(draw(&model)), "{name}");
    }
    dx.set_model_matrix(&model, None).unwrap();

    dx.end().unwrap();
    let dx = init();
    for draw in [
        dx.draw_model(&model),
        dx.draw_model_frame(&model, 0),
        dx.draw_model_mesh(&model, 0),
        dx.draw_model_triangle_list(&model, 0),
        dx.draw_model_debug(&model, get_color(1, 2, 3), None, true, false),
    ] {
        assert_eq!(draw, Err(Error::HandleOwnerMismatch));
    }
    dx.end().unwrap();
}
