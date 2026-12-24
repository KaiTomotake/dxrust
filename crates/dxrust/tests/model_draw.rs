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
    model::{bone, f, layer, load, polygon, set_weights, source},
    scene::{FACING, HEIGHT, WIDTH, builder, in_polygon, ortho, set_ortho_camera, v},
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
    SemiTransDrawMode,
    Vector,
    VectorD,
    testing::Image,
};
use dxrust_model::{Material, SourceFrame, SourceMesh, SourceModel};

const BACK: Rgba = [9, 8, 7, 255];
const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];
const YELLOW: Rgba = [255, 255, 0, 255];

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
