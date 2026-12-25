//! モデルのシェイプ(頂点の変形)の情報、設定、描画の試験。
//!
//! 変形した形は、原典の`MV1SetupShapeVertex`と同じ式で動かした頂点を、初めから持つモデルの画面と比べる。

#![cfg(windows)]

mod common;

use common::{
    assert_pixels,
    device::references_after_recovery,
    graph::{Rgba, clear, color, screen},
    model::{
        anim_set,
        bone,
        f,
        key_set,
        layer,
        load,
        load_with_images,
        polygon,
        set_weights,
        source,
        texture,
        textured_polygon,
    },
    scene::{HEIGHT, WIDTH, builder, in_polygon, set_ortho_camera, v},
    shader::{pixel_shader, vertex_shader},
};
use dxrust::{
    AnimTarget,
    ColorData,
    ColorF,
    CoreError,
    Dx,
    Error,
    Matrix,
    Model,
    ShapeRateType,
    Vector,
    VectorD,
    testing::Image,
};
use dxrust_model::{
    AnimKeys,
    AnimSet,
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
const RED: Rgba = [255, 0, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];

/// 画素の中心を通らない三角形。
const POINTS: [VectorD; 3] = [
    VectorD::new(-3.125, 4.25, 50.0),
    VectorD::new(9.25, 4.25, 50.0),
    VectorD::new(-3.125, -7.375, 50.0),
];
const NORMALS: [VectorD; 3] = [
    VectorD::new(0.0, 0.0, -1.0),
    VectorD::new(0.6, 0.0, -0.8),
    VectorD::new(0.0, 0.8, -0.6),
];
/// 2つのシェイプの、頂点ごとの位置と法線の変化。
const DELTAS: [[(VectorD, VectorD); 2]; 2] = [
    [
        (VectorD::new(-8.0, 2.0, 4.0), VectorD::new(1.0, 0.5, 0.25)),
        (VectorD::new(6.0, 3.0, 0.0), VectorD::new(-0.5, 0.75, 0.0)),
    ],
    [
        (VectorD::new(1.0, -4.0, 2.0), VectorD::new(0.0, -1.0, 0.5)),
        (VectorD::new(-2.0, -6.0, 8.0), VectorD::new(-1.0, 0.0, 0.0)),
    ],
];
/// 2つのシェイプが動かす、頂点の番号。2番の頂点は、両方が動かす。
const MOVED: [[usize; 2]; 2] = [[0, 2], [1, 2]];

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx
}

fn red() -> Material {
    Material {
        diffuse: ColorF::new(1.0, 0.0, 0.0, 1.0),
        ..Default::default()
    }
}

/// `POINTS`の三角形。頂点ごとに法線を持つ。
fn triangle(points: [VectorD; 3], normals: [VectorD; 3]) -> SourceMesh {
    let mut mesh = polygon(0, &points);
    mesh.normals = normals.map(f).to_vec();
    for (index, corner) in mesh.faces[0].corners.iter_mut().enumerate() {
        corner.normal = index;
    }
    mesh.back_culling = false;
    mesh
}

fn shapes() -> Vec<SourceShape> {
    ["smile", "blink"]
        .into_iter()
        .zip(MOVED.iter().zip(&DELTAS))
        .map(|(name, (indices, deltas))| SourceShape {
            name: name.to_owned(),
            vertices: (indices.iter().zip(deltas))
                .map(|(&position_index, &(position, normal))| SourceShapeVertex {
                    position_index,
                    position: f(position),
                    normal: f(normal),
                })
                .collect(),
        })
        .collect()
}

/// シェイプを持つ三角形。
fn shaped() -> SourceMesh {
    SourceMesh {
        shapes: shapes(),
        ..triangle(POINTS, NORMALS)
    }
}

/// シェイプの強さが`rates`のときの形を、初めから持つ三角形。
fn deformed(rates: [f64; 2]) -> SourceMesh {
    let (mut points, mut normals) = (POINTS, NORMALS);
    for ((indices, deltas), rate) in MOVED.iter().zip(&DELTAS).zip(rates) {
        for (&index, &(position, normal)) in indices.iter().zip(deltas) {
            points[index] += position * rate;
            normals[index] += normal * rate;
        }
    }
    triangle(points, normals.map(|normal| normal.normalize().unwrap()))
}

/// 頂点を、`num`個のボーンで、同じ割合で動かす。0番だけが、ずれた位置にある。
fn with_bones(mut mesh: SourceMesh, num: usize) -> SourceMesh {
    mesh.bones = (0..num)
        .map(|index| {
            let x = if index == 0 { num as f32 * 2.0 } else { 0.0 };
            let y = index as f32 * 0.25;
            bone(0, Matrix::translation(Vector::new(x, y, 0.0)))
        })
        .collect();
    let weights: Vec<_> = (0..num).map(|bone| (bone, 1.0 / num as f32)).collect();
    set_weights(&mut mesh, &[&weights[..]; 3]);
    mesh
}

/// 1つのメッシュのモデル。軸ごとに違う大きさに拡大する。
fn load_mesh(dx: &Dx, mesh: SourceMesh, material: Material) -> Model {
    let frame = SourceFrame {
        scale: Vector::new(1.5, 1.25, 0.75),
        rotate: Vector::new(0.0, 0.25, 0.125),
        meshes: vec![mesh],
        ..Default::default()
    };
    load(
        dx,
        SourceModel {
            frames: vec![frame],
            materials: vec![material],
            ..Default::default()
        },
    )
}

#[track_caller]
fn render(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

/// 法線の丸めによる、色の1段階の違いは許す。
#[track_caller]
fn assert_same(actual: &Image, expected: &Image, label: &str) {
    let mut painted = 0;
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let (a, e) = (actual.pixel(x, y), expected.pixel(x, y));
            let is_near = a.iter().zip(e).all(|(&a, e)| a.abs_diff(e) <= 1);
            assert!(is_near, "{label} ({x}, {y}): {a:?} {e:?}");
            painted += u32::from(e != BACK);
        }
    }
    assert!(painted > 20, "{label}: 画面に映っていない");
}

#[track_caller]
fn assert_differs(actual: &Image, other: &Image, label: &str) {
    let num = (actual.pixels.iter().zip(&other.pixels))
        .filter(|(a, b)| a.iter().zip(*b).any(|(a, &b)| a.abs_diff(b) > 8))
        .count();
    assert!(num > 10, "{label}: {num}");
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

fn set_rate(dx: &Dx, model: &Model, shape: usize, rate: f32) {
    dx.set_model_shape_rate(model, shape, rate, ShapeRateType::Add)
        .unwrap();
}

#[test]
fn 変形した頂点を描く() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(true);
    let toon = || Material {
        toon: MaterialToon {
            material_type: MaterialType::Toon,
            outline_width: 2.0,
            outline_dot_width: 0.0,
            outline_color: ColorF::new(0.0, 0.0, 1.0, 1.0),
            ..Default::default()
        },
        ..red()
    };
    // GPUで動かす0、4、8個までのボーンと、CPUで動かす9個のボーン。
    for num in [0, 4, 8, 9] {
        let bones = |mesh| {
            if num == 0 {
                mesh
            } else {
                with_bones(mesh, num)
            }
        };
        for (name, material) in [("普通", red()), ("輪郭線", toon())] {
            let label = |state: &str| format!("{num}個 {name} {state}");
            let model = load_mesh(&dx, bones(shaped()), material.clone());
            let draw = |model: &Model| render(&dx, || dx.draw_model(model));
            let initial = draw(&model);
            // 1つだけの変形、2つの合成、強さの変更、元に戻すの順。
            for rates in [[0.5, 0.0], [0.5, 0.25], [1.0, 0.75], [0.0, 1.0]] {
                for (shape, rate) in rates.into_iter().enumerate() {
                    set_rate(&dx, &model, shape, rate as f32);
                }
                let expected = load_mesh(&dx, bones(deformed(rates)), material.clone());
                let actual = draw(&model);
                assert_same(&actual, &draw(&expected), &label(&format!("{rates:?}")));
                assert_differs(&actual, &initial, &label(&format!("{rates:?}")));
            }
            set_rate(&dx, &model, 1, 0.0);
            assert_same(&draw(&model), &initial, &label("元の形"));
        }
    }
    dx.end().unwrap();
}

#[test]
fn 位置を変えずに法線だけを変形する() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(true);
    let mut mesh = shaped();
    for vertex in mesh.shapes.iter_mut().flat_map(|shape| &mut shape.vertices) {
        vertex.position = Vector::new(0.0, 0.0, 0.0);
    }
    let model = load_mesh(&dx, mesh, red());
    let initial = render(&dx, || dx.draw_model(&model));
    set_rate(&dx, &model, 0, 1.0);
    let actual = render(&dx, || dx.draw_model(&model));
    let mut expected = deformed([1.0, 0.0]);
    for (position, point) in expected.positions.iter_mut().zip(POINTS) {
        position.position = f(point);
    }
    let expected = load_mesh(&dx, expected, red());
    assert_same(&actual, &render(&dx, || dx.draw_model(&expected)), "法線");
    assert_differs(&actual, &initial, "法線");
    dx.end().unwrap();
}

/// 法線マップの頂点は、ほかの値と別のバッファに持つ。
#[test]
fn 変形した頂点を法線マップで描く() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(true);
    // 左半分と右半分で、面の向きを逆に傾ける。
    let pixels = [[230, 128, 200, 255], [26, 128, 200, 255]];
    dx.set_light_direction(v(0.6, 0.0, 0.8)).unwrap();
    // 接線の向きが変わらないように、全体を1.5倍にしてずらす。
    let points = [(-8.0, 6.0), (4.0, 6.0), (-8.0, -6.0)].map(|(x, y)| v(x, y, 50.0));
    let delta = |point: VectorD| v(point.x * 0.5 + 4.0, point.y * 0.5 - 2.0, 0.0);
    let mesh = |points: [VectorD; 3], num: usize| {
        let uvs = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
        let points: Vec<_> = points.into_iter().zip(uvs).collect();
        let mut mesh = textured_polygon(0, &points);
        mesh.bones = vec![bone(0, Matrix::IDENTITY); num];
        for (index, bone) in mesh.bones.iter_mut().enumerate() {
            let y = (index as f32 - (num / 2) as f32) * 0.5;
            bone.model_local_matrix = Matrix::translation(Vector::new(0.0, y, 0.0));
        }
        if num > 0 {
            let weights: Vec<_> = (0..num).map(|bone| (bone, 1.0 / num as f32)).collect();
            set_weights(&mut mesh, &[&weights[..]; 3]);
        }
        mesh
    };
    let material = Material {
        normal_layers: vec![layer(0)],
        ..red()
    };
    let load = |mesh: SourceMesh| {
        let source = SourceModel {
            textures: vec![texture("a")],
            ..source(vec![mesh], vec![material.clone()])
        };
        load_with_images(&dx, source, &[("a", ColorData::XRGB8, 2, &pixels)])
    };
    // ボーンなしと、GPUで動かすボーンと、CPUで動かすボーン。
    for num in [0, 3, 9] {
        let shape = SourceShape {
            name: "a".to_owned(),
            vertices: (points.iter().enumerate())
                .map(|(position_index, &point)| SourceShapeVertex {
                    position_index,
                    position: f(delta(point)),
                    normal: f(v(0.0, 0.0, 0.0)),
                })
                .collect(),
        };
        let model = load(SourceMesh {
            shapes: vec![shape],
            ..mesh(points, num)
        });
        let initial = render(&dx, || dx.draw_model(&model));
        for rate in [1.0, 0.5] {
            set_rate(&dx, &model, 0, rate as f32);
            let expected = load(mesh(points.map(|point| point + delta(point) * rate), num));
            let expected = render(&dx, || dx.draw_model(&expected));
            let actual = render(&dx, || dx.draw_model(&model));
            assert_same(&actual, &expected, &format!("{num} {rate}"));
            assert_differs(&actual, &initial, &format!("{num} {rate}"));
        }
        // 法線マップを使わない画面とは違う。
        dx.set_model_material_normal_map_texture(&model, 0, None)
            .unwrap();
        let flat = render(&dx, || dx.draw_model(&model));
        dx.set_model_material_normal_map_texture(&model, 0, Some(0))
            .unwrap();
        assert_differs(&render(&dx, || dx.draw_model(&model)), &flat, "法線マップ");
    }
    dx.end().unwrap();
}

#[test]
fn ボーンの数で分かれたメッシュをすべて変形する() {
    let _lock = common::lock();
    let dx = init();
    // 1つのメッシュに、1個のボーンで動く面と、`num`個のボーンで動く面を作る。5個ならGPU、9個ならCPUで動かす。
    for num in [5, 9] {
        let left = SMALL.map(|point| point + v(-20.0, 0.0, 0.0));
        let mut mesh = polygon(0, &left);
        let right = polygon(0, &SMALL);
        mesh.positions.extend(right.positions);
        mesh.normals.extend(right.normals);
        let (position_num, normal_num) = (3, mesh.normals.len() / 2);
        mesh.faces.extend(right.faces.into_iter().map(|mut face| {
            for corner in &mut face.corners {
                corner.position += position_num;
                corner.normal += normal_num;
            }
            face
        }));
        mesh.bones = vec![bone(0, Matrix::IDENTITY); num];
        for (index, bone) in mesh.bones.iter_mut().enumerate() {
            // 同じ内容のボーンはまとめられるので、打ち消し合うずれを付ける。
            let y = (index as f32 - (num / 2) as f32) * 0.5;
            bone.model_local_matrix = Matrix::translation(Vector::new(0.0, y, 0.0));
        }
        let many: Vec<_> = (0..num).map(|bone| (bone, 1.0 / num as f32)).collect();
        let one = [(num / 2, 1.0)];
        set_weights(&mut mesh, &[&one[..], &one, &one, &many, &many, &many]);
        let shape = |name: &str, positions: std::ops::Range<usize>, delta| SourceShape {
            name: name.to_owned(),
            vertices: positions
                .map(|position_index| SourceShapeVertex {
                    position_index,
                    position: f(delta),
                    normal: f(v(0.0, 0.0, 0.0)),
                })
                .collect(),
        };
        mesh.shapes = vec![shape("", 0..6, v(8.0, 12.0, 0.0))];
        let frame = SourceFrame {
            meshes: vec![mesh],
            ..Default::default()
        };
        let source = SourceModel {
            frames: vec![frame],
            materials: vec![red()],
            ..Default::default()
        };
        let model = load(&dx, source);
        assert_eq!(dx.model_shape_target_mesh_num(&model, 0), Ok(1));
        for rate in [0.0, 1.0, 0.5] {
            set_rate(&dx, &model, 0, rate as f32);
            let polygons = [-20.0, 0.0].map(|x| {
                SMALL.map(|point| {
                    (
                        f64::from(WIDTH) / 2.0 + point.x + x + 8.0 * rate,
                        f64::from(HEIGHT) / 2.0 - point.y - 12.0 * rate,
                    )
                })
            });
            let is_red = |x, y| polygons.iter().any(|points| in_polygon(points, x, y));
            assert_pixels(&render(&dx, || dx.draw_model(&model)), |x, y| {
                if is_red(x, y) { RED } else { BACK }
            });
        }
    }
    dx.end().unwrap();
}

#[test]
fn 変形した頂点を線と利用者のシェーダーで描く() {
    let _lock = common::lock();
    let dx = init();
    let rates = [0.75, 0.5];
    // 頂点の法線を、色にする。
    let vertex = vertex_shader(
        &dx,
        "cbuffer Base : register(b1) {
            float4 AntiViewportMatrix[4]; float4 ProjectionMatrix[4]; float4 ViewMatrix[3];
            float4 LocalWorldMatrix[3];
        }
        struct Output { float4 pos : SV_Position; float3 normal : TEXCOORD0; };
        Output main(float3 position : POSITION, float3 normal : NORMAL)
        {
            Output output;
            float4 p = float4(position, 1.0);
            output.pos = float4(dot(p, LocalWorldMatrix[0]) / 32.0, dot(p, LocalWorldMatrix[1]) / 24.0, 0.5, 1.0);
            output.normal = normal * 0.5 + 0.5;
            return output;
        }",
    );
    let pixel = pixel_shader(
        &dx,
        "float4 main(float4 pos : SV_Position, float3 normal : TEXCOORD0) : SV_Target { return float4(normal, 1.0); }",
    );
    dx.set_use_vertex_shader(Some(&vertex)).unwrap();
    dx.set_use_pixel_shader(Some(&pixel)).unwrap();
    for num in [0, 9] {
        let bones = |mesh| {
            if num == 0 {
                mesh
            } else {
                with_bones(mesh, num)
            }
        };
        let model = load_mesh(&dx, bones(shaped()), red());
        let expected = load_mesh(&dx, bones(deformed(rates)), red());
        let lines = |model: &Model| {
            render(&dx, || {
                dx.draw_model_debug(model, color(BLUE), Some(6.0), true, false)
            })
        };
        let shaders = |model: &Model| {
            dx.set_use_model_orig_shader(true);
            let image = render(&dx, || dx.draw_model(model));
            dx.set_use_model_orig_shader(false);
            image
        };
        let initial = [lines(&model), shaders(&model)];
        for (shape, rate) in rates.into_iter().enumerate() {
            set_rate(&dx, &model, shape, rate as f32);
        }
        for (index, actual) in [lines(&model), shaders(&model)].iter().enumerate() {
            let label = format!("{num}個 {index}");
            let expected = [lines(&expected), shaders(&expected)];
            assert_same(actual, &expected[index], &label);
            assert_differs(actual, &initial[index], &label);
        }
    }
    dx.end().unwrap();
}

/// 名前が同じシェイプを持つ2つのフレームと、シェイプのないフレームのモデル。シェイプごとに、三角形を右と上に動かす。
fn faces(dx: &Dx, anim_sets: Vec<AnimSet>) -> Model {
    let face = |parent, names: &[(&str, VectorD)], x: f64| {
        let points = SMALL.map(|point| point + v(x, 0.0, 0.0));
        let mut mesh = polygon(0, &points);
        mesh.shapes = names
            .iter()
            .map(|&(name, delta)| SourceShape {
                name: name.to_owned(),
                vertices: (0..3)
                    .map(|position_index| SourceShapeVertex {
                        position_index,
                        position: f(delta),
                        normal: f(v(0.0, 0.0, 0.0)),
                    })
                    .collect(),
            })
            .collect();
        SourceFrame {
            parent,
            meshes: vec![mesh],
            ..Default::default()
        }
    };
    let (right, up) = (v(8.0, 0.0, 0.0), v(0.0, 16.0, 0.0));
    load(
        dx,
        SourceModel {
            frames: vec![
                face(None, &[], -30.0),
                face(Some(0), &[("a", right), ("b", up)], -20.0),
                face(None, &[("b", up)], 10.0),
            ],
            materials: vec![red()],
            anim_sets,
            ..Default::default()
        },
    )
}

const SMALL: [VectorD; 3] = [
    VectorD::new(0.2, 4.3, 50.0),
    VectorD::new(6.1, 4.3, 50.0),
    VectorD::new(0.2, -3.6, 50.0),
];

/// 3つの三角形が、元の位置から`offsets`だけ動いて描かれることを確かめる。
#[track_caller]
fn assert_faces(dx: &Dx, model: &Model, offsets: [(f64, f64); 2]) {
    let starts = [
        (-30.0, 0.0),
        (-20.0 + offsets[0].0, offsets[0].1),
        (10.0 + offsets[1].0, offsets[1].1),
    ];
    let polygons = starts.map(|(x, y)| {
        SMALL.map(|point| {
            (
                f64::from(WIDTH) / 2.0 + point.x + x,
                f64::from(HEIGHT) / 2.0 - point.y - y,
            )
        })
    });
    let is_red = |x, y| polygons.iter().any(|points| in_polygon(points, x, y));
    assert_pixels(&render(dx, || dx.draw_model(model)), |x, y| {
        if is_red(x, y) { RED } else { BACK }
    });
}

#[test]
fn シェイプの情報を調べる() {
    let _lock = common::lock();
    let dx = init();
    let model = faces(&dx, Vec::new());
    assert_eq!(dx.model_shape_num(&model), Ok(3));
    let names = [0, 1, 2].map(|shape| dx.model_shape_name(&model, shape).unwrap());
    assert_eq!(names, ["a", "b", "b"]);
    assert_eq!(dx.search_model_shape(&model, "b"), Ok(Some(1)));
    assert_eq!(dx.search_model_shape(&model, "B"), Ok(None));
    let meshes = [0, 1, 2].map(|shape| {
        assert_eq!(dx.model_shape_target_mesh_num(&model, shape), Ok(1));
        dx.model_shape_target_mesh(&model, shape, 0).unwrap()
    });
    assert_eq!(meshes, [1, 1, 2]);
    for bad in [1, usize::MAX] {
        assert_invalid(dx.model_shape_target_mesh(&model, 0, bad), "index");
    }
    for bad in [3, usize::MAX] {
        for result in call_all(&dx, &model, bad) {
            assert_invalid(result, "shape_index");
        }
    }

    // 材質の違う面は、別のメッシュになる。
    let mut mesh = shaped();
    let mut face = mesh.faces[0].clone();
    face.material = 1;
    mesh.faces.push(face);
    let frame = SourceFrame {
        meshes: vec![mesh],
        ..Default::default()
    };
    let source = SourceModel {
        frames: vec![frame],
        materials: vec![red(); 2],
        ..Default::default()
    };
    let model = load(&dx, source);
    assert_eq!(dx.model_shape_target_mesh_num(&model, 1), Ok(2));
    let meshes = [0, 1].map(|index| dx.model_shape_target_mesh(&model, 1, index));
    assert_eq!(meshes, [Ok(0), Ok(1)]);
    dx.end().unwrap();
}

#[test]
fn 強さを設定する() {
    let _lock = common::lock();
    let dx = init();
    let model = faces(&dx, Vec::new());
    let rates = |model| [0, 1, 2].map(|shape| dx.model_shape_rate(model, shape).unwrap());
    let applied = |model| [0, 1, 2].map(|shape| dx.model_shape_apply_rate(model, shape).unwrap());
    assert_eq!(rates(&model), [0.0; 3]);
    assert_faces(&dx, &model, [(0.0, 0.0), (0.0, 0.0)]);
    set_rate(&dx, &model, 0, 0.5);
    set_rate(&dx, &model, 1, 0.25);
    assert_eq!(rates(&model), [0.5, 0.25, 0.0]);
    assert_eq!(applied(&model), [0.5, 0.25, 0.0]);
    assert_faces(&dx, &model, [(4.0, 4.0), (0.0, 0.0)]);
    // 1を超える値も使える。0より小さい値は使わないが、値は残る。
    set_rate(&dx, &model, 0, 1.5);
    set_rate(&dx, &model, 1, -1.0);
    assert_eq!(rates(&model), [1.5, -1.0, 0.0]);
    assert_eq!(applied(&model), [1.5, -1.0, 0.0]);
    assert_faces(&dx, &model, [(12.0, 0.0), (0.0, 0.0)]);

    // 設定は、モデルごとに別になる。複製したモデルは、既定値から始まる。
    let copy = dx.duplicate_model(&model).unwrap();
    assert_eq!(rates(&copy), [0.0; 3]);
    set_rate(&dx, &copy, 2, 1.0);
    assert_faces(&dx, &copy, [(0.0, 0.0), (0.0, 16.0)]);
    assert_faces(&dx, &model, [(12.0, 0.0), (0.0, 0.0)]);
    assert_faces(&dx, &copy, [(0.0, 0.0), (0.0, 16.0)]);

    // シェイプを使わない間も、強さは残る。
    dx.set_model_use_shape_flag(&model, false).unwrap();
    assert_faces(&dx, &model, [(0.0, 0.0), (0.0, 0.0)]);
    assert_faces(&dx, &copy, [(0.0, 0.0), (0.0, 16.0)]);
    assert_eq!(applied(&model), [1.5, -1.0, 0.0]);
    set_rate(&dx, &model, 1, 1.0);
    dx.set_model_use_shape_flag(&model, true).unwrap();
    assert_faces(&dx, &model, [(12.0, 16.0), (0.0, 0.0)]);

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for rate_type in [ShapeRateType::Add, ShapeRateType::Overwrite] {
            assert_invalid(dx.set_model_shape_rate(&model, 1, bad, rate_type), "rate");
        }
    }
    assert_eq!(rates(&model), [1.5, 1.0, 0.0]);
    dx.end().unwrap();
}

#[test]
fn アニメーションで変形する() {
    let _lock = common::lock();
    let dx = init();
    // 時刻1で、`(フレームの番号, シェイプの番号, 強さ)`になる。
    let set = |name, rates: &[(usize, usize, f32)]| {
        let anims = rates.iter().map(|&(frame, shape, rate)| {
            let keys = AnimKeys::Linear(vec![0.0, rate]);
            (frame, vec![key_set(AnimTarget::Shape(shape), keys)])
        });
        anim_set(name, 1.0, anims.collect())
    };
    let model = faces(
        &dx,
        vec![
            set("a", &[(1, 0, 1.0), (2, 0, 0.5)]),
            set("b", &[(1, 0, 2.0)]),
        ],
    );
    let a = dx.attach_model_anim(&model, 0, None, false).unwrap();
    assert_faces(&dx, &model, [(0.0, 0.0), (0.0, 0.0)]);
    dx.set_model_attached_anim_time(&model, a, 0.5).unwrap();
    assert_faces(&dx, &model, [(4.0, 0.0), (0.0, 4.0)]);
    dx.set_model_attached_anim_time(&model, a, 1.0).unwrap();
    assert_faces(&dx, &model, [(8.0, 0.0), (0.0, 8.0)]);
    dx.set_model_attached_anim_blend_rate(&model, a, 0.5)
        .unwrap();
    assert_faces(&dx, &model, [(4.0, 0.0), (0.0, 4.0)]);
    let b = dx.attach_model_anim(&model, 1, None, false).unwrap();
    dx.set_model_attached_anim_time(&model, b, 0.25).unwrap();
    let rate = |shape| dx.model_shape_apply_rate(&model, shape);
    assert_eq!([rate(0), rate(1), rate(2)], [Ok(1.0), Ok(0.0), Ok(0.25)]);
    assert_faces(&dx, &model, [(8.0, 0.0), (0.0, 4.0)]);

    // 設定した強さは、アニメーションに足すか、代わりに使う。
    set_rate(&dx, &model, 0, 0.25);
    assert_eq!(rate(0), Ok(1.25));
    assert_eq!(dx.model_shape_rate(&model, 0), Ok(0.25));
    assert_faces(&dx, &model, [(10.0, 0.0), (0.0, 4.0)]);
    dx.set_model_shape_rate(&model, 0, 0.5, ShapeRateType::Overwrite)
        .unwrap();
    assert_eq!(rate(0), Ok(0.5));
    assert_faces(&dx, &model, [(4.0, 0.0), (0.0, 4.0)]);
    set_rate(&dx, &model, 0, 0.0);

    // シェイプを動かすかは、アニメーションごとに設定する。
    assert_eq!(dx.model_attached_anim_use_shape_flag(&model, a), Ok(true));
    dx.set_model_attached_anim_use_shape_flag(&model, a, false)
        .unwrap();
    assert_eq!(dx.model_attached_anim_use_shape_flag(&model, a), Ok(false));
    assert_eq!(dx.model_attached_anim_use_shape_flag(&model, b), Ok(true));
    assert_faces(&dx, &model, [(4.0, 0.0), (0.0, 0.0)]);
    dx.set_model_attached_anim_use_shape_flag(&model, a, true)
        .unwrap();
    dx.detach_model_anim(&model, b).unwrap();
    assert_faces(&dx, &model, [(4.0, 0.0), (0.0, 4.0)]);
    dx.end().unwrap();
}

#[test]
fn 頂点の色を変えると変形したメッシュの色も変わる() {
    let _lock = common::lock();
    let dx = init();
    let mut mesh = shaped();
    mesh.vertex_colors = vec![ColorF::new(0.0, 0.0, 1.0, 1.0)];
    let model = load_mesh(&dx, mesh, red());
    dx.set_model_use_vertex_diffuse_color(&model, true).unwrap();
    set_rate(&dx, &model, 0, 0.5);
    let expected = |color: Rgba| {
        let expected = load_mesh(&dx, deformed([0.5, 0.0]), red());
        let image = render(&dx, || dx.draw_model(&expected));
        move |x, y| {
            if image.pixel(x, y) == BACK {
                BACK
            } else {
                color
            }
        }
    };
    assert_pixels(&render(&dx, || dx.draw_model(&model)), expected(BLUE));
    // 頂点の色を、材質の色にする。
    dx.refresh_model_vertex_color_from_material(&model).unwrap();
    assert_pixels(&render(&dx, || dx.draw_model(&model)), expected(RED));
    dx.end().unwrap();
}

/// 番号を受け取るすべての関数の結果。
fn call_all(dx: &Dx, model: &Model, shape: usize) -> Vec<Result<(), Error>> {
    vec![
        dx.model_shape_name(model, shape).map(drop),
        dx.model_shape_target_mesh_num(model, shape).map(drop),
        dx.model_shape_target_mesh(model, shape, 0).map(drop),
        dx.set_model_shape_rate(model, shape, 1.0, ShapeRateType::Add),
        dx.model_shape_rate(model, shape).map(drop),
        dx.model_shape_apply_rate(model, shape).map(drop),
    ]
}

#[test]
fn 別のdxのモデルを拒む() {
    let _lock = common::lock();
    let old = init();
    let old_model = faces(&old, Vec::new());
    old.end().unwrap();
    let dx = init();
    let mut results = call_all(&dx, &old_model, 0);
    results.push(dx.set_model_use_shape_flag(&old_model, true));
    results.push(dx.model_shape_num(&old_model).map(drop));
    results.push(dx.search_model_shape(&old_model, "a").map(drop));
    for (index, result) in results.into_iter().enumerate() {
        assert_eq!(result, Err(Error::HandleOwnerMismatch), "{index}");
    }
    dx.end().unwrap();
}

#[test]
fn デバイスを作り直すと変形した頂点のバッファを手放す() {
    let _lock = common::lock();
    let dx = init();
    let model = load_mesh(&dx, shaped(), red());
    set_rate(&dx, &model, 0, 0.5);
    let references = references_after_recovery(&dx);
    let draw = || {
        clear(&dx, BACK);
        dx.draw_model(&model).unwrap();
        screen(&dx)
    };
    let expected = draw();
    assert_eq!(references_after_recovery(&dx), references);
    assert_eq!(draw(), expected);
}
