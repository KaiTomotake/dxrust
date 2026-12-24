//! モデルの描画の試験のうち、色、ライト、影、輪郭線、画像、ブレンド、Zバッファに関するもの。
//!
//! 期待値は、手で計算するか、同じ位置と色の図形を`draw_primitive_3d`で描いた画面にする。`draw_primitive_3d`の結果は、
//! `light.rs`、`shadow_map.rs`、`blend.rs`、`depth_fog.rs`などの試験で、仕様から求めた値と比べている。

#![cfg(windows)]

mod common;

use std::f64::consts::PI;

use common::{
    assert_pixels,
    graph::{Rgba, alpha_graph, clear, color, opaque_graph, screen},
    model::{
        bone,
        f,
        layer,
        load,
        load_with_images,
        polygon,
        set_weights,
        source,
        texture,
        textured_polygon,
    },
    scene::{
        FACING,
        HEIGHT,
        WIDTH,
        builder,
        in_polygon,
        ortho,
        painted_bounds,
        set_ortho_camera,
        set_perspective_camera,
        v,
    },
};
use dxrust::{
    BlendMode,
    ChannelFormat,
    ChannelType,
    CmpType,
    ColorData,
    ColorF,
    Culling,
    DrawMode,
    DrawScreen,
    Dx,
    Error,
    FogMode,
    Graph,
    GraphOptions,
    GraphicsError,
    LightRangeAtten,
    LoadModelOptions,
    MaterialParam,
    Matrix,
    MatrixD,
    MeshCategory,
    Model,
    ModelDrawMode,
    ModelVertex,
    PrimitiveType,
    Rect,
    ScreenOptions,
    TextureAddressMode,
    Vector,
    VectorD,
    Vertex3d,
    testing::{
        Image,
        bound_sampler,
        read_back_graph,
        read_back_graph_surface,
        read_back_shadow_map,
        read_back_z_buffer,
    },
};
use dxrust_model::{
    AddressMode,
    AlphaTest,
    CompareFunction,
    DrawBlendMode,
    FilterMode,
    Material,
    MaterialToon,
    MaterialType,
    SourceFace,
    SourceFrame,
    SourceMesh,
};

const BACK: Rgba = [90, 80, 70, 255];
const WHITE: Rgba = [255; 4];

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx.set_use_z_buffer_3d(true);
    dx.set_write_z_buffer_3d(true);
    dx
}

/// 画面を塗り、Zバッファを初めの値に戻してから描いた画面を返す。
#[track_caller]
fn render(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

/// 2つの画面が、丸めの誤差の1を除いて等しく、何かを描いていることを確かめる。
///
/// モデルの座標はGPUの`f32`で、図形の座標はCPUの`f64`で変換するため、色が完全には一致しない。
#[track_caller]
fn assert_same(actual: &Image, expected: &Image, label: &str) {
    assert!(
        painted_bounds(expected, BACK).is_some(),
        "{label}: 描いていない"
    );
    assert_near(actual, expected, label);
}

#[track_caller]
fn assert_near(actual: &Image, expected: &Image, label: &str) {
    for y in 0..expected.height {
        for x in 0..expected.width {
            let (a, b) = (actual.pixel(x, y), expected.pixel(x, y));
            let near = a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1);
            assert!(near, "{label}: 画素({x}, {y}) {a:?} {b:?}");
        }
    }
}

fn color_f([r, g, b, a]: Rgba) -> ColorF {
    let [r, g, b, a] = [r, g, b, a].map(|value| f32::from(value) / 255.0);
    ColorF::new(r, g, b, a)
}

fn material(diffuse: Rgba) -> Material {
    Material {
        diffuse: color_f(diffuse),
        ..Default::default()
    }
}

/// 正面から見て、左上、右上、右下、左下の順に並ぶ、左上が`(left, top)`、右下が`(right, bottom)`の長方形。
fn rect(left: f64, top: f64, right: f64, bottom: f64, z: f64) -> [VectorD; 4] {
    [
        ortho(left, top, z),
        ortho(right, top, z),
        ortho(right, bottom, z),
        ortho(left, bottom, z),
    ]
}

/// 画面の全体を覆う長方形。
fn whole(z: f64) -> [VectorD; 4] {
    rect(0.0, 0.0, f64::from(WIDTH), f64::from(HEIGHT), z)
}

const UVS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

fn textured(material: usize, points: [VectorD; 4], uvs: [[f32; 2]; 4]) -> SourceMesh {
    let points: Vec<_> = points.into_iter().zip(uvs).collect();
    textured_polygon(material, &points)
}

/// 図形として描く多角形。
#[derive(Clone)]
struct Polygon {
    points: Vec<VectorD>,
    normal: VectorD,
    uvs: Vec<[f32; 2]>,
    diffuse: Rgba,
    specular: Rgba,
}

impl Polygon {
    fn new(points: &[VectorD], diffuse: Rgba) -> Self {
        Self {
            points: points.to_vec(),
            normal: FACING,
            uvs: UVS.to_vec(),
            diffuse,
            specular: [0; 4],
        }
    }

    /// アルファを使う方法で描く。
    fn draw(&self, dx: &Dx, graph: Option<&Graph>) -> Result<(), Error> {
        self.draw_with_trans(dx, graph, true)
    }

    fn draw_with_trans(&self, dx: &Dx, graph: Option<&Graph>, trans: bool) -> Result<(), Error> {
        let vertices: Vec<_> = self
            .points
            .iter()
            .zip(&self.uvs)
            .map(|(&position, &[u, v])| Vertex3d {
                position,
                normal: self.normal,
                uv: (u, v),
                diffuse: color(self.diffuse),
                specular: color(self.specular),
            })
            .collect();
        dx.draw_primitive_3d(&vertices, PrimitiveType::TriangleFan, graph, trans)
    }
}

/// 回転、軸ごとに違う拡大、平行移動を含む行列。`set_tilted_camera`の画面の中央を通る。
fn placement() -> MatrixD {
    MatrixD::scaling(v(1.5, 0.8, 2.0))
        * MatrixD::rotation_x(0.4)
        * MatrixD::rotation_y(-0.5)
        * MatrixD::translation(v(21.0, 9.0, 60.0))
}

/// 位置も向きもワールド座標の軸に沿わない、透視投影のカメラ。
fn set_tilted_camera(dx: &Dx) {
    set_perspective_camera(dx, 5.0, 300.0);
    dx.set_camera_position_and_angle(v(5.0, 12.0, -8.0), 0.1, 0.2, 0.3)
        .unwrap();
}

/// `material`の材質を、すべての色に`scale`を掛けて使う、図形の設定をする。
fn set_material(dx: &Dx, material: &Material, scales: [ColorF; 4]) {
    let multiply = |a: ColorF, b: ColorF| ColorF::new(a.r * b.r, a.g * b.g, a.b * b.b, a.a * b.a);
    let [diffuse, ambient, specular, emissive] = scales;
    dx.set_material_param(MaterialParam {
        diffuse: multiply(material.diffuse, diffuse),
        ambient: multiply(material.ambient, ambient),
        specular: multiply(material.specular, specular),
        emissive: multiply(material.emissive, emissive),
        power: material.power,
    })
    .unwrap();
}

/// 頂点の数を変えずに、影響するボーンの数だけが違うメッシュ。どのボーンの行列も、フレームの行列と同じになる。
fn with_bones(mut mesh: SourceMesh, num: usize) -> SourceMesh {
    mesh.bones = vec![bone(0, Matrix::IDENTITY); num];
    let weights: Vec<_> = (0..num).map(|bone| (bone, 0.5)).collect();
    let vertices = vec![&weights[..]; mesh.positions.len()];
    set_weights(&mut mesh, &vertices);
    mesh
}

#[test]
fn 図形と同じようにライトを当てる() {
    let _lock = common::lock();
    let dx = init();
    set_tilted_camera(&dx);
    let quad = [
        v(-30.0, 40.0, 0.0),
        v(30.0, 40.0, 0.0),
        v(30.0, -40.0, 0.0),
        v(-30.0, -40.0, 0.0),
    ];
    // 面に対して傾いた法線。
    let normal = v(0.36, 0.48, -0.8);
    let shiny = Material {
        diffuse: color_f([200, 120, 80, 255]),
        ambient: color_f([60, 40, 90, 0]),
        specular: color_f([90, 180, 130, 0]),
        emissive: color_f([20, 30, 5, 0]),
        power: 7.0,
        ..Default::default()
    };
    let mut mesh = polygon(0, &quad);
    mesh.normals = vec![f(normal)];
    let vertex_diffuse = [70, 210, 160, 255];
    let vertex_specular = [90, 180, 130, 0];
    let mut colored = mesh.clone();
    colored.vertex_colors = vec![color_f(vertex_diffuse)];
    let models = [0, 2, 6, 9].map(|num| {
        let meshes = [&mesh, &colored].map(|mesh| with_bones(mesh.clone(), num));
        meshes.map(|mesh| {
            let model = load(&dx, source(vec![mesh], vec![shiny.clone()]));
            dx.set_model_matrix(&model, Some(placement())).unwrap();
            (num, model)
        })
    });
    let scales = [
        ColorF::new(0.9, 0.5, 1.5, 1.0),
        ColorF::new(2.0, 0.5, 1.0, 1.0),
        ColorF::new(0.5, 1.2, 0.8, 1.0),
        ColorF::new(3.0, 1.0, 2.0, 1.0),
    ];
    let polygon = Polygon {
        normal,
        specular: vertex_specular,
        ..Polygon::new(&quad, vertex_diffuse)
    };
    dx.set_use_lighting(true);
    dx.set_light_amb_color(ColorF::new(0.3, 0.5, 0.2, 1.0))
        .unwrap();
    dx.set_light_spc_color(ColorF::new(1.0, 0.8, 0.9, 1.0))
        .unwrap();
    dx.set_global_ambient_light(ColorF::new(0.2, 0.1, 0.3, 1.0))
        .unwrap();
    let atten = LightRangeAtten {
        range: 200.0,
        atten0: 0.2,
        atten1: 0.01,
        atten2: 0.0,
    };
    let lights: [(&str, &dyn Fn()); 3] = [
        ("平行", &|| {
            dx.change_light_type_dir(v(0.2, -0.3, 1.0)).unwrap()
        }),
        ("点", &|| {
            dx.change_light_type_point(v(10.0, 20.0, 20.0), atten)
                .unwrap()
        }),
        ("スポット", &|| {
            let (position, direction) = (v(15.0, 5.0, 0.0), v(0.1, 0.0, 1.0));
            dx.change_light_type_spot(position, direction, 1.2, 0.3, atten)
                .unwrap();
        }),
    ];
    let options: [(&str, &dyn Fn(bool)); 5] = [
        ("既定", &|_| ()),
        ("頂点ごと", &|on| dx.set_use_pixel_lighting(!on)),
        ("ハーフランバート", &|on| {
            dx.set_use_half_lambert_lighting(on)
        }),
        ("角度によらない", &|on| {
            dx.set_use_light_angle_attenuation(!on)
        }),
        ("ライトなし", &|on| dx.set_use_lighting(!on)),
    ];
    let mut images = Vec::new();
    for (light, set_light) in lights {
        set_light();
        for (option, set_option) in options {
            set_option(true);
            for (index, use_vertex_color) in [(0, false), (1, true)] {
                let mut actual = Vec::new();
                for (num, model) in models.iter().map(|models| &models[index]) {
                    dx.set_model_use_vertex_diffuse_color(model, use_vertex_color)
                        .unwrap();
                    let [diffuse, ambient, specular, emissive] = scales;
                    dx.set_model_diffuse_color_scale(model, diffuse).unwrap();
                    dx.set_model_ambient_color_scale(model, ambient).unwrap();
                    dx.set_model_specular_color_scale(model, specular).unwrap();
                    dx.set_model_emissive_color_scale(model, emissive).unwrap();
                    actual.push((num, render(&dx, || dx.draw_model(model))));
                }
                set_material(&dx, &shiny, scales);
                dx.set_material_use_vert_dif_color(use_vertex_color);
                dx.set_material_use_vert_spc_color(false);
                dx.set_transform_to_world(placement()).unwrap();
                let expected = render(&dx, || {
                    // ライトを使わない図形は、いつも頂点の色を使う。
                    let mut polygon = polygon.clone();
                    if option == "ライトなし" && !use_vertex_color {
                        polygon.diffuse = [180, 60, 120, 255];
                    }
                    polygon.draw(&dx, None)
                });
                dx.set_transform_to_world(MatrixD::IDENTITY).unwrap();
                for (num, actual) in actual {
                    let label = format!("{light} {option} {use_vertex_color} {num}");
                    assert_same(&actual, &expected, &label);
                }
                images.push(expected.pixels);
            }
            set_option(false);
        }
    }
    // 設定ごとに、結果が違う。ライトなしの結果は、ライトの種類によらない。
    images.sort();
    images.dedup();
    assert_eq!(images.len(), 3 * 4 * 2 + 2);

    // 頂点のスペキュラカラーは、材質の色から作られる。倍率は掛からない。
    lights[1].1();
    for models in &models {
        let (num, model) = &models[0];
        dx.set_transform_to_world(MatrixD::IDENTITY).unwrap();
        let [plain, actual] = [false, true].map(|use_vertex_color| {
            dx.set_model_use_vertex_specular_color(model, use_vertex_color)
                .unwrap();
            render(&dx, || dx.draw_model(model))
        });
        let largest = (plain.pixels.iter().flatten())
            .zip(actual.pixels.iter().flatten())
            .map(|(a, b)| a.abs_diff(*b))
            .max();
        assert!(largest >= Some(10), "{num} {largest:?}");
        set_material(&dx, &shiny, scales);
        dx.set_material_use_vert_dif_color(false);
        dx.set_material_use_vert_spc_color(true);
        dx.set_transform_to_world(placement()).unwrap();
        let expected = render(&dx, || polygon.draw(&dx, None));
        assert_same(&actual, &expected, &format!("頂点のスペキュラカラー {num}"));
    }
    dx.end().unwrap();
}

#[test]
fn 鏡像にしても法線の向きが正しい() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(true);
    dx.set_light_direction(v(0.6, 0.0, 0.8)).unwrap();
    for num in [0, 2, 6, 9] {
        let mut mesh = with_bones(polygon(0, &whole(50.0)), num);
        mesh.back_culling = false;
        mesh.normals = vec![f(v(-0.6, 0.0, -0.8))];
        let model = load(
            &dx,
            source(vec![mesh], vec![material([250, 200, 100, 255])]),
        );
        // 法線は(0.6, 0, -0.8)になり、光の逆の向き(-0.6, 0, -0.8)との内積は0.28。
        for (scale, rate) in [(1.0, 1.0), (-1.0, 0.28)] {
            dx.set_model_scale(&model, Vector::new(scale, 1.0, 1.0))
                .unwrap();
            let image = render(&dx, || dx.draw_model(&model));
            let pixel = image.pixel(WIDTH / 2, HEIGHT / 2);
            for (actual, color) in pixel.into_iter().zip([250.0, 200.0, 100.0]) {
                let error = f64::from(actual) - color * rate;
                assert!(error.abs() <= 1.0, "{num} {scale} {pixel:?}");
            }
        }
    }
    dx.end().unwrap();
}

#[test]
fn 図形と同じように影を落として影を受ける() {
    let _lock = common::lock();
    let dx = init();
    // 手前の小さい面が、奥の大きい面に影を落とす。
    let (near, far) = (rect(20.0, 15.0, 41.0, 30.0, 30.0), whole(60.0));
    let mut back = near;
    back.reverse();
    // 影を落とす面は、裏返しでもよい。
    let meshes = |num| {
        [polygon(0, &back), polygon(0, &near), polygon(1, &far)]
            .map(|mesh| with_bones(mesh, num))
            .to_vec()
    };
    let materials = [[200, 100, 50, 255], [50, 150, 250, 255]];
    let polygons = [
        Polygon::new(&near, materials[0]),
        Polygon::new(&far, materials[1]),
    ];
    dx.set_use_lighting(true);
    let direction = v(0.2, -0.1, 1.0);
    dx.set_light_direction(direction).unwrap();
    let map = |draw: &dyn Fn() -> Result<(), Error>| {
        let map = dx.make_shadow_map(128, 128).unwrap();
        dx.set_shadow_map_light_direction(&map, direction).unwrap();
        dx.set_shadow_map_draw_area(&map, v(-60.0, -50.0, 0.0), v(60.0, 50.0, 100.0))
            .unwrap();
        dx.shadow_map_draw(&map, draw).unwrap();
        map
    };
    let expected_map = map(&|| {
        polygons
            .iter()
            .try_for_each(|polygon| polygon.draw(&dx, None))
    });
    let expected_depths = read_back_shadow_map(&dx, &expected_map).unwrap();
    assert!(
        expected_depths
            .iter()
            .any(|&depth| depth != expected_depths[0])
    );
    dx.set_material_use_vert_spc_color(true);
    dx.set_use_shadow_map(1, Some(&expected_map)).unwrap();
    let expected = render(&dx, || {
        polygons
            .iter()
            .try_for_each(|polygon| polygon.draw(&dx, None))
    });
    dx.set_use_shadow_map(1, None).unwrap();
    let lit = render(&dx, || {
        polygons
            .iter()
            .try_for_each(|polygon| polygon.draw(&dx, None))
    });
    assert!(expected.pixels != lit.pixels, "影がない");
    for num in [0, 2, 9] {
        let model = load(&dx, source(meshes(num), materials.map(material).to_vec()));
        let map = map(&|| dx.draw_model(&model));
        let depths = read_back_shadow_map(&dx, &map).unwrap();
        for (index, (actual, expected)) in depths.iter().zip(&expected_depths).enumerate() {
            // 16ビットの小数の間隔。
            assert!(
                (actual - expected).abs() <= 1.0 / 2048.0,
                "{index} {actual} {expected}"
            );
        }
        dx.set_use_shadow_map(1, Some(&map)).unwrap();
        for pixel_lighting in [false, true] {
            dx.set_use_pixel_lighting(pixel_lighting);
            let actual = render(&dx, || dx.draw_model(&model));
            assert_same(&actual, &expected, &format!("{num} {pixel_lighting}"));
        }
        dx.set_use_shadow_map(1, None).unwrap();
        let actual = render(&dx, || dx.draw_model(&model));
        assert_same(&actual, &lit, "影なし");
    }

    // 表示しないメッシュと、半分より透明なメッシュは、影を落とさない。輪郭線も、影を落とさない。
    let cleared = map(&|| Ok(()));
    let cleared = read_back_shadow_map(&dx, &cleared).unwrap();
    let mut toon = material(WHITE);
    toon.toon = MaterialToon {
        material_type: MaterialType::Toon,
        outline_width: 5.0,
        ..Default::default()
    };
    let model = load(&dx, source(vec![polygon(0, &near)], vec![toon]));
    let depths = || {
        let map = map(&|| dx.draw_model(&model));
        read_back_shadow_map(&dx, &map).unwrap()
    };
    let plain = load(&dx, source(vec![polygon(0, &near)], vec![material(WHITE)]));
    let plain = read_back_shadow_map(&dx, &map(&|| dx.draw_model(&plain))).unwrap();
    assert!(depths() == plain && plain != cleared);
    // 法線と位置を出力する設定は使わない。
    dx.set_model_draw_mode(ModelDrawMode::NormalDepth);
    assert!(depths() == plain);
    dx.set_model_draw_mode(ModelDrawMode::Normal);
    // 裏返しの面だけでも、同じ影を落とす。
    for num in [0, 2, 9] {
        let mesh = with_bones(polygon(0, &back), num);
        let model = load(&dx, source(vec![mesh], vec![material(WHITE)]));
        let depths = read_back_shadow_map(&dx, &map(&|| dx.draw_model(&model))).unwrap();
        // 頂点の順序が違うと、深度の補間の丸めが変わる。上と同じように、16ビットの小数の間隔だけを許す。
        let is_same = |(a, b): (&f32, &f32)| (a - b).abs() <= 1.0 / 2048.0;
        assert!(depths.iter().zip(&plain).all(is_same), "{num}");
    }
    for (rate, is_drawn) in [(0.49, false), (0.51, true)] {
        dx.set_model_opacity_rate(&model, rate).unwrap();
        assert!(
            depths()
                == if is_drawn {
                    plain.clone()
                } else {
                    cleared.clone()
                }
        );
    }
    dx.set_model_visible(&model, false).unwrap();
    assert!(depths() == cleared);
    dx.end().unwrap();
}

/// 材質の合成の方法と、同じ計算になる描画の方法。
const BLEND_MODES: [(DrawBlendMode, BlendMode); 31] = [
    (DrawBlendMode::NoBlend, BlendMode::NoBlend),
    (DrawBlendMode::Alpha, BlendMode::Alpha),
    (DrawBlendMode::Xor, BlendMode::Alpha),
    (DrawBlendMode::Custom, BlendMode::Alpha),
    (DrawBlendMode::Add, BlendMode::Add),
    (DrawBlendMode::Sub, BlendMode::Sub),
    (DrawBlendMode::Sub1, BlendMode::Sub),
    (DrawBlendMode::Sub2, BlendMode::Sub),
    (DrawBlendMode::Mul, BlendMode::Mul),
    (DrawBlendMode::DestColor, BlendMode::DestColor),
    (DrawBlendMode::InvDestColor, BlendMode::InvDestColor),
    (DrawBlendMode::InvSrc, BlendMode::InvSrc),
    (DrawBlendMode::MulAlpha, BlendMode::MulAlpha),
    (DrawBlendMode::AlphaX4, BlendMode::AlphaX4),
    (DrawBlendMode::AddX4, BlendMode::AddX4),
    (DrawBlendMode::SrcColor, BlendMode::SrcColor),
    (DrawBlendMode::HalfAdd, BlendMode::HalfAdd),
    (DrawBlendMode::PmaAlpha, BlendMode::PmaAlpha),
    (DrawBlendMode::PmaAdd, BlendMode::PmaAdd),
    (DrawBlendMode::PmaSub, BlendMode::PmaSub),
    (DrawBlendMode::PmaInvSrc, BlendMode::PmaInvSrc),
    (DrawBlendMode::PmaAlphaX4, BlendMode::PmaAlphaX4),
    (DrawBlendMode::PmaAddX4, BlendMode::PmaAddX4),
    (DrawBlendMode::SpineNormal, BlendMode::SpineNormal),
    (DrawBlendMode::SpineAdditive, BlendMode::SpineAdditive),
    (DrawBlendMode::SpineMultiply, BlendMode::SpineMultiply),
    (DrawBlendMode::SpineScreen, BlendMode::SpineScreen),
    (DrawBlendMode::DstRgbSrcA, BlendMode::DstRgbSrcA),
    (DrawBlendMode::InvDestColorA, BlendMode::InvDestColorA),
    (DrawBlendMode::MulA, BlendMode::MulA),
    (DrawBlendMode::PmaInvDestColorA, BlendMode::PmaInvDestColorA),
];

/// 不透明、半透明、透明な画素を持つ画像。
///
/// 図形は、アルファが0の画素を描かないので、透明な画素は、試験の中で、描いても色が変わらない色にする。
const PATTERN: [Rgba; 8] = [
    [250, 20, 90, 255],
    [30, 200, 60, 128],
    [40, 70, 220, 200],
    [0, 0, 0, 0],
    [255, 255, 255, 60],
    [0, 0, 0, 180],
    [90, 160, 240, 255],
    [180, 100, 50, 10],
];

#[test]
fn 材質の合成の方法と不透明度で描く() {
    let _lock = common::lock();
    let dx = init();
    let area = rect(8.0, 8.0, 56.0, 40.0, 50.0);
    let diffuse = [200, 240, 160, 230];
    let polygon = Polygon::new(&area, diffuse);
    let mut modes = BLEND_MODES.to_vec();
    modes.push((DrawBlendMode::PmaMulA, BlendMode::PmaMulA));
    let mut images = Vec::new();
    for (mode, blend_mode) in modes {
        let mut pattern = PATTERN;
        if blend_mode == BlendMode::PmaInvSrc {
            // 反転すると黒になる。
            pattern[3] = [255, 255, 255, 0];
        }
        let graph = alpha_graph(&dx, 4, &pattern);
        for has_texture in [false, true] {
            let mut material = material(diffuse);
            material.draw_blend_mode = mode;
            material.draw_blend_param = 200;
            if has_texture {
                material.diffuse_layers = vec![layer(0)];
            }
            let mut source = source(vec![textured(0, area, UVS)], vec![material]);
            source.textures = vec![texture("a")];
            let model = load_with_images(&dx, source, &[("a", ColorData::ARGB8, 4, &pattern)]);
            dx.set_model_opacity_rate(&model, 0.6).unwrap();
            let mut actual = render(&dx, || dx.draw_model(&model));
            let blend_mode = match blend_mode {
                // 画像がなければ、反転するものがない。
                BlendMode::InvSrc if !has_texture => BlendMode::Alpha,
                BlendMode::PmaInvSrc if !has_texture => BlendMode::PmaAlpha,
                mode => mode,
            };
            // 0.6と200/255の積。
            dx.set_draw_blend_mode(blend_mode, 120);
            let trans = blend_mode != BlendMode::NoBlend;
            let graph = has_texture.then_some(&graph);
            let mut expected = render(&dx, || polygon.draw_with_trans(&dx, graph, trans));
            if !trans {
                // 描画先と混ぜない方法では、図形と違い、画像のアルファも書き込む。アルファは、アルファテストの試験で確かめる。
                for pixel in actual.pixels.iter_mut().chain(&mut expected.pixels) {
                    pixel[3] = 255;
                }
            }
            dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
            // 色が描画先と等しいままになる方法もある。
            assert_near(&actual, &expected, &format!("{mode:?} {has_texture}"));
            images.push(expected.pixels);
        }
    }
    images.sort();
    images.dedup();
    assert!(images.len() > 40, "設定による違いがない");

    // アルファが0の画素も描く。
    let mut shine = material(WHITE);
    shine.draw_blend_mode = DrawBlendMode::PmaAdd;
    shine.diffuse_layers = vec![layer(0)];
    let mut source = source(vec![textured(0, whole(50.0), UVS)], vec![shine]);
    source.textures = vec![texture("a")];
    let model = load_with_images(
        &dx,
        source,
        &[("a", ColorData::ARGB8, 1, &[[100, 50, 20, 0]])],
    );
    assert_pixels(&render(&dx, || dx.draw_model(&model)), |_, _| {
        [BACK[0] + 100, BACK[1] + 50, BACK[2] + 20, BACK[3]]
    });
    dx.end().unwrap();
}

#[test]
fn 描画の設定は使わない() {
    let _lock = common::lock();
    let dx = init();
    let area = rect(8.0, 8.0, 56.0, 40.0, 50.0);
    let mut glass = material([200, 240, 160, 230]);
    glass.diffuse_layers = vec![layer(0)];
    let mut source = source(vec![textured(0, area, UVS)], vec![glass]);
    source.textures = vec![texture("a")];
    let model = load_with_images(&dx, source, &[("a", ColorData::ARGB8, 4, &PATTERN)]);
    let expected = render(&dx, || dx.draw_model(&model));
    dx.set_draw_bright(10, 20, 30);
    dx.set_draw_blend_mode(BlendMode::Add, 100);
    dx.set_draw_add_color(100, 100, 100);
    dx.set_draw_mode(DrawMode::Bilinear);
    dx.set_draw_alpha_test(Some((CmpType::Less, 10)));
    dx.set_use_back_culling(Culling::Left);
    dx.set_use_z_buffer_3d(false);
    dx.set_z_buffer_cmp_type_3d(CmpType::Never);
    dx.set_texture_address_mode(TextureAddressMode::Wrap, None)
        .unwrap();
    dx.set_texture_address_transform_matrix(MatrixD::scaling(v(2.0, 3.0, 1.0)))
        .unwrap();
    dx.set_transform_to_world(MatrixD::translation(v(3.0, 4.0, 5.0)))
        .unwrap();
    dx.set_material_param(MaterialParam {
        diffuse: ColorF::new(0.1, 0.1, 0.1, 1.0),
        ..Default::default()
    })
    .unwrap();
    let actual = render(&dx, || dx.draw_model(&model));
    assert_pixels(&actual, |x, y| expected.pixel(x, y));

    // 描く範囲は使う。
    clear(&dx, BACK);
    dx.set_draw_area(Rect::new(20, 10, 40, 33));
    dx.draw_model(&model).unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        if (20..40).contains(&x) && (10..33).contains(&y) {
            expected.pixel(x, y)
        } else {
            BACK
        }
    });
    // アルファを書き込むかの設定も使う。
    dx.set_draw_area(Rect::new(0, 0, WIDTH as i32, HEIGHT as i32));
    let [red, green, blue, _] = BACK;
    clear(&dx, [red, green, blue, 7]);
    dx.set_write_alpha_channel_flag(false);
    dx.draw_model(&model).unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        let [red, green, blue, _] = expected.pixel(x, y);
        [red, green, blue, 7]
    });
    dx.end().unwrap();
}

#[test]
fn フォグを掛ける() {
    let _lock = common::lock();
    let dx = init();
    set_tilted_camera(&dx);
    let quad = [
        v(-30.0, 40.0, 0.0),
        v(30.0, 40.0, 0.0),
        v(30.0, -40.0, 0.0),
        v(-30.0, -40.0, 0.0),
    ];
    let polygon = Polygon::new(&quad, [200, 120, 80, 200]);
    dx.set_fog_enable(true);
    dx.set_fog_color(10, 250, 30);
    dx.set_fog_mode(FogMode::Exp2);
    dx.set_fog_density(0.012).unwrap();
    dx.set_draw_blend_mode(BlendMode::Alpha, 255);
    for vertical in [false, true] {
        dx.set_vertical_fog_enable(vertical);
        dx.set_vertical_fog_color(240, 10, 200);
        dx.set_vertical_fog_start_end(40.0, -20.0).unwrap();
        for num in [0, 2, 9] {
            let mesh = with_bones(self::polygon(0, &quad), num);
            let model = load(&dx, source(vec![mesh], vec![material([200, 120, 80, 200])]));
            dx.set_model_matrix(&model, Some(placement())).unwrap();
            let actual = render(&dx, || dx.draw_model(&model));
            dx.set_transform_to_world(placement()).unwrap();
            let expected = render(&dx, || polygon.draw(&dx, None));
            dx.set_transform_to_world(MatrixD::IDENTITY).unwrap();
            assert_same(&actual, &expected, &format!("{vertical} {num}"));
        }
    }

    // アルファを掛けて描いても、フォグを掛けた色は変わらない。描画先のアルファは、計算の方法が違うので比べない。
    dx.set_vertical_fog_enable(false);
    let mesh = self::polygon(0, &quad);
    let model = load(&dx, source(vec![mesh], vec![material([200, 120, 80, 100])]));
    dx.set_model_matrix(&model, Some(placement())).unwrap();
    let [plain, multiplied] = [false, true].map(|use_mul_alpha| {
        dx.set_model_use_draw_mul_alpha_color(&model, use_mul_alpha)
            .unwrap();
        let mut image = render(&dx, || dx.draw_model(&model));
        for pixel in &mut image.pixels {
            pixel[3] = 255;
        }
        image
    });
    assert_near(&multiplied, &plain, "アルファを掛ける");
    dx.end().unwrap();
}

#[test]
fn 画像を材質の設定に従って貼る() {
    let _lock = common::lock();
    let dx = init();
    let graph = alpha_graph(&dx, 4, &PATTERN);
    let opaque = opaque_graph(&dx, 4, &PATTERN);
    let area = rect(4.0, 4.0, 60.0, 44.0, 50.0);
    let uvs = [[-0.7, -0.4], [1.8, -0.4], [1.8, 1.6], [-0.7, 1.6]];
    let mut polygon = Polygon::new(&area, WHITE);
    dx.set_draw_blend_mode(BlendMode::Alpha, 255);
    let address_modes = [
        (AddressMode::Wrap, TextureAddressMode::Wrap),
        (AddressMode::Mirror, TextureAddressMode::Mirror),
        (AddressMode::Clamp, TextureAddressMode::Clamp),
        (AddressMode::Border, TextureAddressMode::Border),
    ];
    let filters = [
        (FilterMode::Nearest, DrawMode::Nearest),
        (FilterMode::Bilinear, DrawMode::Bilinear),
        (FilterMode::Other, DrawMode::Bilinear),
        (FilterMode::Anisotropic, DrawMode::Anisotropic),
    ];
    let mut images = Vec::new();
    for (index, (address_mode_u, u)) in address_modes.into_iter().enumerate() {
        let (address_mode_v, v) = address_modes[(index + 1) % 4];
        for (filter_mode, draw_mode) in filters {
            for (scale, format) in [
                ([1.0, 1.0], ColorData::ARGB8),
                ([1.5, 0.5], ColorData::XRGB8),
            ] {
                let mut mapped = material(WHITE);
                mapped.diffuse_layers = vec![layer(1)];
                let mut source = source(vec![textured(0, area, uvs)], vec![mapped]);
                let setting = dxrust_model::Texture {
                    address_mode_u,
                    address_mode_v,
                    filter_mode,
                    scale,
                    ..texture("a")
                };
                source.textures = vec![texture("b"), setting];
                let images_b = [
                    ("a", format, 4, &PATTERN[..]),
                    ("b", format, 1, &PATTERN[..1]),
                ];
                let model = load_with_images(&dx, source, &images_b);
                let actual = render(&dx, || dx.draw_model(&model));
                dx.set_texture_address_mode_uv(u, v, None).unwrap();
                dx.set_draw_mode(draw_mode);
                dx.set_max_anisotropy(16);
                polygon.uvs = uvs.map(|[u, v]| [u * scale[0], v * scale[1]]).to_vec();
                // アルファを持たない画像を、透過色のある画像として扱わない。
                let trans = format == ColorData::ARGB8;
                let graph = Some(if trans { &graph } else { &opaque });
                let expected = render(&dx, || polygon.draw_with_trans(&dx, graph, trans));
                let label = format!("{address_mode_u:?} {filter_mode:?} {scale:?}");
                assert_same(&actual, &expected, &label);
                images.push(expected.pixels);
            }
        }
    }
    images.sort();
    images.dedup();
    assert!(images.len() >= 4 * 2 * 2, "設定による違いがない");
    dx.end().unwrap();
}

#[test]
fn モデルごとに拡大縮小の方法を変える() {
    let _lock = common::lock();
    let dx = init();
    let mut mapped = material(WHITE);
    mapped.diffuse_layers = vec![layer(0)];
    let mut source = source(vec![textured(0, whole(50.0), UVS)], vec![mapped]);
    source.textures = vec![dxrust_model::Texture {
        filter_mode: FilterMode::Anisotropic,
        ..texture("a")
    }];
    let model = load_with_images(&dx, source, &[("a", ColorData::XRGB8, 4, &PATTERN)]);
    let other = dx.duplicate_model(&model).unwrap();
    let sampler = |model: &Model| {
        render(&dx, || dx.draw_model(model));
        bound_sampler(&dx).unwrap()
    };
    // `D3D11_FILTER`の値。
    const POINT: i32 = 0;
    const LINEAR: i32 = 0x15;
    const ANISOTROPIC: i32 = 0x55;
    assert_eq!(sampler(&model), (ANISOTROPIC, 16));
    for (value, expected) in [(0, 1), (1, 1), (5, 5), (16, 16), (17, 16), (255, 16)] {
        dx.set_model_max_anisotropy(&model, value).unwrap();
        assert_eq!(sampler(&model), (ANISOTROPIC, expected));
    }
    dx.set_model_max_anisotropy(&model, 7).unwrap();
    for (mode, expected) in [
        (DrawMode::Nearest, POINT),
        (DrawMode::Bilinear, LINEAR),
        (DrawMode::Anisotropic, ANISOTROPIC),
    ] {
        dx.set_model_sample_filter_mode(&model, mode).unwrap();
        let (filter, max_anisotropy) = sampler(&model);
        assert_eq!(filter, expected);
        assert_eq!(max_anisotropy == 7, mode == DrawMode::Anisotropic);
        assert_eq!(sampler(&other), (ANISOTROPIC, 16));
    }
    dx.end().unwrap();
}

#[test]
fn アルファテストで描く画素を選ぶ() {
    let _lock = common::lock();
    let dx = init();
    // 8画素ずつの縦の帯。
    let alphas = [0, 1, 99, 100, 101, 200, 254, 255];
    let pixels = alphas.map(|alpha| [255, 255, 255, alpha]);
    let check = |function, reference: i32, passes: &dyn Fn(i32) -> bool| {
        let mut material = material(WHITE);
        material.diffuse_layers = vec![layer(0)];
        // 描画先と混ぜない方法では、描いたアルファが、そのまま残る。
        material.draw_blend_mode = DrawBlendMode::NoBlend;
        material.alpha_test = Some(AlphaTest {
            function,
            reference,
        });
        let mut source = source(vec![textured(0, whole(50.0), UVS)], vec![material]);
        source.textures = vec![texture("a")];
        let model = load_with_images(&dx, source, &[("a", ColorData::ARGB8, 8, &pixels)]);
        let image = render(&dx, || dx.draw_model(&model));
        assert_pixels(&image, |x, _| {
            let alpha = alphas[x as usize / 8];
            if passes(i32::from(alpha)) {
                [255, 255, 255, alpha]
            } else {
                BACK
            }
        });
    };
    for reference in [100, 0, 255, -1, 256] {
        check(CompareFunction::Never, reference, &|_| false);
        check(CompareFunction::Less, reference, &|a| a < reference);
        check(CompareFunction::Equal, reference, &|a| a == reference);
        check(CompareFunction::LessEqual, reference, &|a| a <= reference);
        check(CompareFunction::Greater, reference, &|a| a > reference);
        check(CompareFunction::NotEqual, reference, &|a| a != reference);
        check(CompareFunction::GreaterEqual, reference, &|a| {
            a >= reference
        });
        check(CompareFunction::Always, reference, &|_| true);
    }
    dx.end().unwrap();
}

#[test]
fn アルファを掛けた色を描く() {
    let _lock = common::lock();
    let dx = init();
    let target = dx.make_screen(WIDTH, HEIGHT, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    let render = |model: &Model| {
        clear(&dx, [0; 4]);
        dx.draw_model(model).unwrap();
        read_back_graph(&dx, &target, 0).unwrap()
    };
    let pixel = |mode, use_mul_alpha| {
        let mut glass = material([200, 100, 50, 255]);
        glass.draw_blend_mode = mode;
        glass.diffuse_layers = vec![layer(0)];
        let mut source = source(vec![textured(0, whole(50.0), UVS)], vec![glass]);
        source.textures = vec![texture("a")];
        let image = [[255, 255, 255, 102]];
        let model = load_with_images(&dx, source, &[("a", ColorData::ARGB8, 1, &image)]);
        assert!(!dx.model_use_draw_mul_alpha_color(&model).unwrap());
        dx.set_model_use_draw_mul_alpha_color(&model, use_mul_alpha)
            .unwrap();
        assert_eq!(
            dx.model_use_draw_mul_alpha_color(&model).unwrap(),
            use_mul_alpha
        );
        let image = render(&model);
        let first = image.pixel(0, 0);
        assert!(image.pixels.iter().all(|&pixel| pixel == first));
        first
    };
    // 102 / 255は0.4。色にアルファを掛け、アルファはそのまま書き込む。
    assert_eq!(pixel(DrawBlendMode::Alpha, true), [80, 40, 20, 102]);
    let [r, g, b, _] = pixel(DrawBlendMode::Add, true);
    assert_eq!([r, g, b], [80, 40, 20]);
    // 掛けなければ、透明な画像と混ぜたアルファは、2乗になる。
    let [r, g, b, a] = pixel(DrawBlendMode::Alpha, false);
    assert_eq!([r, g, b], [80, 40, 20]);
    assert_ne!(a, 102);
    // ほかの方法には影響しない。
    for mode in [
        DrawBlendMode::Sub,
        DrawBlendMode::PmaAlpha,
        DrawBlendMode::NoBlend,
    ] {
        assert_eq!(pixel(mode, true), pixel(mode, false), "{mode:?}");
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.end().unwrap();
}

#[test]
fn モデルごとにzバッファの使い方を変える() {
    let _lock = common::lock();
    let dx = init();
    // 左は手前から奥へ、右は奥から手前へ傾く面。画面の中央で、基準の面と同じ深さになる。
    let (base, near) = (whole(50.0), 20.0);
    let mut tilted = rect(4.3, 4.3, 60.3, 44.3, near);
    for corner in [1, 2] {
        tilted[corner].z = 80.0;
    }
    let polygon = Polygon::new(&tilted, [255, 0, 0, 255]);
    let ground = Polygon::new(&base, [0, 0, 255, 255]);
    let model = load(
        &dx,
        source(
            vec![self::polygon(0, &tilted)],
            vec![material([255, 0, 0, 255])],
        ),
    );
    let other = dx.duplicate_model(&model).unwrap();
    let render = |draw: &dyn Fn() -> Result<(), Error>| {
        let image = render(&dx, || {
            dx.set_use_z_buffer_3d(true);
            dx.set_write_z_buffer_3d(true);
            dx.set_z_buffer_cmp_type_3d(CmpType::LessEqual);
            dx.set_z_bias_3d(0);
            ground.draw(&dx, None)?;
            draw()
        });
        (image, read_back_z_buffer(&dx).unwrap().unwrap())
    };
    let mut images = Vec::new();
    let mut check = |use_z: bool, write: bool, cmp_type: CmpType, bias: i32| {
        dx.set_model_use_z_buffer(&model, use_z).unwrap();
        dx.set_model_write_z_buffer(&model, write).unwrap();
        dx.set_model_z_buffer_cmp_type(&model, cmp_type).unwrap();
        dx.set_model_z_bias(&model, bias).unwrap();
        let (actual, actual_depths) = render(&|| dx.draw_model(&model));
        let (expected, expected_depths) = render(&|| {
            dx.set_use_z_buffer_3d(use_z);
            dx.set_write_z_buffer_3d(write);
            dx.set_z_buffer_cmp_type_3d(cmp_type);
            dx.set_z_bias_3d(bias);
            polygon.draw(&dx, None)
        });
        let label = format!("{use_z} {write} {cmp_type:?} {bias}");
        assert_same(&actual, &expected, &label);
        for (actual, expected) in actual_depths.iter().zip(&expected_depths) {
            assert!(
                actual.abs_diff(*expected) <= 1,
                "{label} {actual} {expected}"
            );
        }
        images.push((expected.pixels, expected_depths));
    };
    check(true, true, CmpType::LessEqual, 0);
    check(true, false, CmpType::LessEqual, 0);
    check(false, true, CmpType::LessEqual, 0);
    check(true, true, CmpType::LessEqual, 30);
    check(true, true, CmpType::LessEqual, -30);
    // Zバッファを使わないときは、深度の補正も影響しない。
    check(false, true, CmpType::Never, 30);
    for cmp_type in [
        CmpType::Never,
        CmpType::Less,
        CmpType::Equal,
        CmpType::Greater,
        CmpType::NotEqual,
        CmpType::GreaterEqual,
        CmpType::Always,
    ] {
        check(true, true, cmp_type, 0);
    }
    assert_ne!(images[0], images[1]);
    assert_ne!(images[0], images[2]);
    assert_ne!(images[0], images[3]);
    assert_ne!(images[3], images[4]);
    // 複製したモデルの設定は変わらない。
    let (image, depths) = render(&|| dx.draw_model(&other));
    assert_eq!((image.pixels, depths), images[0]);
    dx.end().unwrap();
}

#[test]
fn 三角形の辺だけを描く() {
    let _lock = common::lock();
    let dx = init();
    let points = [
        ortho(5.2, 4.3, 50.0),
        ortho(58.7, 12.4, 50.0),
        ortho(20.6, 43.8, 50.0),
    ];
    let model = load(
        &dx,
        source(vec![polygon(0, &points)], vec![material(WHITE)]),
    );
    let corners = [(5.2, 4.3), (58.7, 12.4), (20.6, 43.8)];
    let filled = render(&dx, || dx.draw_model(&model));
    dx.set_model_wire_frame_draw_flag(&model, true).unwrap();
    let lines = render(&dx, || dx.draw_model(&model));
    dx.set_model_wire_frame_draw_flag(&model, false).unwrap();
    let filled_again = render(&dx, || dx.draw_model(&model));
    let distance = |x: u32, y: u32| {
        let (x, y) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
        [(0, 1), (1, 2), (2, 0)]
            .map(|(start, end)| {
                let (a, b): ((f64, f64), (f64, f64)) = (corners[start], corners[end]);
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let rate = ((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy);
                let rate = rate.clamp(0.0, 1.0);
                (a.0 + dx * rate - x).hypot(a.1 + dy * rate - y)
            })
            .into_iter()
            .fold(f64::INFINITY, f64::min)
    };
    let mut line_pixels = 0;
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let inside = if in_polygon(&corners, x, y) {
                WHITE
            } else {
                BACK
            };
            assert_eq!(filled.pixel(x, y), inside);
            assert_eq!(filled_again.pixel(x, y), inside);
            match lines.pixel(x, y) {
                WHITE => {
                    assert!(distance(x, y) < 1.0, "({x}, {y})");
                    line_pixels += 1;
                }
                pixel => {
                    assert_eq!(pixel, BACK);
                    // 辺の近くの画素を通らない線はない。
                    assert!(distance(x, y) > 0.05, "({x}, {y})");
                }
            }
        }
    }
    // 辺ごとに、縦か横の長い方の画素の数だけ描く。
    // 角の画素は、2つの辺が共有することがある。
    assert!(
        (53 + 39 + 38 - 3..150).contains(&line_pixels),
        "{line_pixels}"
    );
    dx.end().unwrap();
}

/// 中心が原点の、1辺が`size`の立方体。法線は、中心から頂点への向き。
fn cube(material: usize, size: f64) -> SourceMesh {
    let half = size / 2.0;
    let corners: Vec<_> = (0..8)
        .map(|i| [1, 2, 4].map(|bit| if i & bit == 0 { -half } else { half }))
        .map(|[x, y, z]| v(x, y, z))
        .collect();
    // それぞれの面を、外から見て時計回りに並べる。
    let faces = [
        [0, 2, 3, 1],
        [5, 7, 6, 4],
        [4, 6, 2, 0],
        [1, 3, 7, 5],
        [2, 6, 7, 3],
        [4, 0, 1, 5],
    ];
    let mut mesh = polygon(material, &corners);
    mesh.normals = corners
        .iter()
        .map(|&corner| f(corner.normalize().unwrap()))
        .collect();
    mesh.faces = faces
        .map(|face| SourceFace {
            material,
            corners: face
                .map(|index| dxrust_model::SourceCorner {
                    position: index,
                    normal: index,
                    ..Default::default()
                })
                .to_vec(),
        })
        .to_vec();
    mesh
}

const LINE: Rgba = [40, 200, 120, 255];
const FACE: Rgba = [200, 100, 50, 255];

fn toon(width: f32, dot_width: f32) -> Material {
    Material {
        toon: MaterialToon {
            material_type: MaterialType::Toon,
            outline_width: width,
            outline_dot_width: dot_width,
            // アルファは使わない。
            outline_color: ColorF {
                a: 0.1,
                ..color_f(LINE)
            },
            ..Default::default()
        },
        ..material(FACE)
    }
}

/// 画面の中央に、1辺が`inner`の`face`の正方形と、その周りの、1辺が`outer`までの`LINE`の枠だけがあることを確かめる。
#[track_caller]
fn assert_frame(image: &Image, inner: f64, outer: f64, face: Rgba) {
    assert_rect_frame(image, [inner; 2], [outer; 2], face);
}

/// `assert_frame`を、横と縦の長さが違う長方形で確かめる。
#[track_caller]
fn assert_rect_frame(image: &Image, inner: [f64; 2], outer: [f64; 2], face: Rgba) {
    let rect = |[width, height]: [f64; 2]| {
        let (x, y) = (f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0);
        let (w, h) = (width / 2.0, height / 2.0);
        [
            (x - w, y - h),
            (x + w, y - h),
            (x + w, y + h),
            (x - w, y + h),
        ]
    };
    assert_pixels(image, |x, y| {
        if in_polygon(&rect(inner), x, y) {
            face
        } else if in_polygon(&rect(outer), x, y) {
            LINE
        } else {
            BACK
        }
    });
}

#[test]
fn 輪郭線を材質の太さで描く() {
    let _lock = common::lock();
    let dx = init();
    // 法線の、X軸とY軸の成分の大きさ。
    let slope = 1.0 / 3.0_f64.sqrt();
    let position = v(0.0, 0.0, 50.0);
    for num in [0, 2, 6, 9] {
        let make = |width, dot_width| {
            let mesh = with_bones(cube(0, 12.6), num);
            let model = load(&dx, source(vec![mesh], vec![toon(width, dot_width)]));
            dx.set_model_position(&model, position).unwrap();
            model
        };
        let check = |model: &Model, scale: f64, width: f64| {
            let image = render(&dx, || dx.draw_model(model));
            let inner = 12.6 * scale;
            assert_frame(&image, inner, inner + width * slope * 2.0, FACE);
        };
        // 1が1画素になる。
        let model = make(5.0, 0.0);
        check(&model, 1.0, 5.0);
        // モデルの拡大率に比例する。
        dx.set_model_scale(&model, Vector::new(1.5, 1.5, 1.5))
            .unwrap();
        check(&model, 1.5, 7.5);
        // 画面での太さの下限。
        let model = make(1.0, 6.0);
        check(&model, 1.0, 6.0);
        dx.set_model_scale(&model, Vector::new(1.5, 1.5, 1.5))
            .unwrap();
        check(&model, 1.5, 6.0);
        check(&make(0.0, 6.0), 1.0, 6.0);
        check(&make(7.0, 6.0), 1.0, 7.0);
        // 軸ごとに拡大率が違うと、法線(s, s, s)は(2s, s, s)に伸び、長さは√2倍になる。
        let scale = Vector::new(2.0, 1.0, 1.0);
        for (width, dot_width, offset) in [
            (5.0, 0.0, 5.0 * slope),
            (1.0, 7.0, 7.0 * slope / 2.0_f64.sqrt()),
        ] {
            let model = make(width, dot_width);
            dx.set_model_scale(&model, scale).unwrap();
            let image = render(&dx, || dx.draw_model(&model));
            let outer = [25.2 + offset * 4.0, 12.6 + offset * 2.0];
            assert_rect_frame(&image, [25.2, 12.6], outer, FACE);
        }
        // フレームの拡大率でも同じ。
        let mut scaled = source(vec![with_bones(cube(0, 6.3), num)], vec![toon(1.0, 6.0)]);
        scaled.frames[0].scale = Vector::new(2.0, 2.0, 2.0);
        for bone in &mut scaled.frames[0].meshes[0].bones {
            bone.model_local_matrix = Matrix::IDENTITY;
        }
        let model = load(&dx, scaled);
        dx.set_model_position(&model, position).unwrap();
        check(&model, 1.0, 6.0);
    }

    let mesh = || vec![cube(0, 12.6)];
    let model = load(&dx, source(mesh(), vec![toon(5.0, 0.0)]));
    dx.set_model_position(&model, position).unwrap();
    let outer = 12.6 + 10.0 * slope;
    // 不透明度は、輪郭線にも掛かる。色の倍率は掛からない。
    dx.set_model_diffuse_color_scale(&model, ColorF::new(0.0, 0.0, 0.0, 1.0))
        .unwrap();
    assert_frame(
        &render(&dx, || dx.draw_model(&model)),
        12.6,
        outer,
        [0, 0, 0, 255],
    );
    dx.set_model_opacity_rate(&model, 0.5).unwrap();
    let image = render(&dx, || dx.draw_model(&model));
    let corner = image.pixel((f64::from(WIDTH) / 2.0 + 7.5) as u32, HEIGHT / 2);
    for (actual, (line, back)) in corner.into_iter().zip(LINE.into_iter().zip(BACK)).take(3) {
        assert!(
            (f64::from(actual) - f64::from(u16::from(line) + u16::from(back)) / 2.0).abs() <= 1.0
        );
    }
    dx.set_model_opacity_rate(&model, 1.0).unwrap();
    dx.set_model_diffuse_color_scale(&model, color_f(WHITE))
        .unwrap();

    // 表示の設定。面を消すと、裏側だけの輪郭線が残る。
    let category = |category, visible| {
        dx.set_model_mesh_category_visible(&model, category, visible)
            .unwrap();
    };
    category(MeshCategory::Outline, false);
    assert_frame(&render(&dx, || dx.draw_model(&model)), 12.6, 12.6, FACE);
    category(MeshCategory::Outline, true);
    category(MeshCategory::Normal, false);
    assert_frame(&render(&dx, || dx.draw_model(&model)), 12.6, outer, LINE);
    category(MeshCategory::Outline, false);
    category(MeshCategory::OutlineOrigShader, true);
    assert_pixels(&render(&dx, || dx.draw_model(&model)), |_, _| BACK);

    // 輪郭線を描かない材質。
    let mut normal = toon(5.0, 0.0);
    normal.toon.material_type = MaterialType::Normal;
    for material in [normal, toon(0.0, 0.0), toon(1e-6, 0.0), toon(1e-6, 1e-6)] {
        let model = load(&dx, source(mesh(), vec![material]));
        dx.set_model_position(&model, position).unwrap();
        assert_frame(&render(&dx, || dx.draw_model(&model)), 12.6, 12.6, FACE);
    }
    // 色を反転する合成でも、輪郭線の色は変わらない。
    let mut inverted = toon(5.0, 0.0);
    inverted.draw_blend_mode = DrawBlendMode::InvSrc;
    let model = load(&dx, source(mesh(), vec![inverted]));
    dx.set_model_position(&model, position).unwrap();
    dx.set_model_mesh_category_visible(&model, MeshCategory::Normal, false)
        .unwrap();
    assert_frame(&render(&dx, || dx.draw_model(&model)), 12.6, outer, LINE);
    // もう1つの種類と、画面での太さがない、ごく細い線。線の太さは1.125画素になる。
    let mut toon2 = toon(5.0, 0.0);
    toon2.toon.material_type = MaterialType::Toon2;
    for (material, width) in [(toon2, 5.0), (toon(2e-6, 0.0), 1.125)] {
        let model = load(&dx, source(mesh(), vec![material]));
        dx.set_model_position(&model, position).unwrap();
        let image = render(&dx, || dx.draw_model(&model));
        assert_frame(&image, 12.6, 12.6 + width * slope * 2.0, FACE);
    }
    // 太さの倍率が0の頂点を使う三角形の、輪郭線は描かない。左下の頂点を0にすると、右上の半分だけが残る。
    let square = |half: f64| {
        [(-half, -half), (half, -half), (half, half), (-half, half)].map(|(x, y)| {
            (
                f64::from(WIDTH) / 2.0 + 0.25 + x,
                f64::from(HEIGHT) / 2.0 + y,
            )
        })
    };
    for num in [0, 2, 9] {
        let mut mesh = with_bones(cube(0, 12.6), num);
        mesh.positions[4].toon_outline_scale = 0.0;
        let model = load(&dx, source(vec![mesh], vec![toon(5.0, 0.0)]));
        // 対角線が画素の中心を通らないようにずらす。
        dx.set_model_position(&model, position + v(0.25, 0.0, 0.0))
            .unwrap();
        assert_pixels(&render(&dx, || dx.draw_model(&model)), |x, y| {
            if in_polygon(&square(6.3), x, y) {
                FACE
            } else if in_polygon(&square(outer / 2.0)[..3], x, y) {
                LINE
            } else {
                BACK
            }
        });
    }
    dx.end().unwrap();
}

#[test]
fn 輪郭線の高さのフォグは広げた後の高さで決まる() {
    let _lock = common::lock();
    let dx = init();
    dx.set_vertical_fog_enable(true);
    dx.set_vertical_fog_mode(FogMode::Linear);
    dx.set_vertical_fog_color(240, 10, 200);
    // 高さ20では元の色、高さ-20ではフォグの色になる。
    dx.set_vertical_fog_start_end(20.0, -20.0).unwrap();
    // 裏の面を、上に10だけ動かす。
    let mut points = rect(20.0, 16.0, 44.0, 32.0, 50.0);
    points.reverse();
    for num in [0, 2, 9] {
        let mut mesh = with_bones(polygon(0, &points), num);
        mesh.normals = vec![f(v(0.0, 1.0, 0.0))];
        let model = load(&dx, source(vec![mesh], vec![toon(10.0, 0.0)]));
        let image = render(&dx, || dx.draw_model(&model));
        for y in 0..HEIGHT {
            let height = f64::from(HEIGHT) / 2.0 - f64::from(y) - 0.5;
            let rate = (height + 20.0) / 40.0;
            let is_inside = 2.0 < height && height < 18.0;
            let actual = image.pixel(WIDTH / 2, y);
            for ((actual, back), (line, fog)) in
                (actual.into_iter().zip(BACK)).zip(LINE.into_iter().zip([240, 10, 200]))
            {
                let expected = if is_inside {
                    f64::from(line) * rate + f64::from(fog) * (1.0 - rate)
                } else {
                    f64::from(back)
                };
                let error = f64::from(actual) - expected;
                assert!(error.abs() <= 1.0, "{num} {y} {actual} {expected}");
            }
        }
    }
    dx.end().unwrap();
}

#[test]
fn 遠くの輪郭線は画面での太さを保つ() {
    let _lock = common::lock();
    let dx = init();
    set_perspective_camera(&dx, 1.0, 2000.0);
    let slope = 1.0 / 3.0_f64.sqrt();
    // 立方体は2つ目のフレームにあり、モデルの原点より500だけ奥にある。
    let mut source = source(vec![cube(0, 0.5)], vec![toon(0.001, 5.0)]);
    let frame = SourceFrame {
        translate: Vector::new(0.0, 0.0, 1.0),
        ..source.frames.remove(0)
    };
    source.frames = vec![SourceFrame::default(), frame];
    let model = load(&dx, source);
    dx.set_model_scale(&model, Vector::new(500.0, 500.0, 500.0))
        .unwrap();
    // 縦の視野角が90度なので、奥行き600では、1が24/600画素になる。立方体の1辺は250。
    dx.set_model_position(&model, v(0.0, 0.0, 100.0)).unwrap();
    let image = render(&dx, || dx.draw_model(&model));
    let front = 250.0 * 24.0 / (600.0 - 125.0);
    // 太さは、フレームの原点の奥行きで決まる。最も広がって見えるのは、手前に動いた裏の面の縁ではなく、側面の手前の角。
    let width = 5.0 * 600.0 / 24.0 * slope;
    let outer = (250.0 + width * 2.0) * 24.0 / (600.0 - 125.0 - width);
    assert_frame(&image, front, outer, FACE);
    dx.end().unwrap();
}

#[test]
fn 法線と位置を出力する() {
    let _lock = common::lock();
    let dx = init();
    let make = |alpha| {
        let options = GraphOptions {
            draw_valid: Some(ScreenOptions {
                alpha_channel: alpha,
                channel_format: ChannelFormat::new(4, ChannelType::F32).unwrap(),
                ..Default::default()
            }),
            ..Default::default()
        };
        dx.make_graph_with_options(WIDTH, HEIGHT, &options).unwrap()
    };
    let (normals, positions) = (make(true), make(true));
    dx.set_draw_screen(&normals).unwrap();
    set_ortho_camera(&dx);
    // Y軸を中心に30度回ったカメラ。
    dx.set_camera_position_and_angle(v(3.0, 0.0, 0.0), 0.0, PI / 6.0, 0.0)
        .unwrap();
    let view = dx.transform_to_view_matrix();
    let quad = [
        v(-9.7, 8.3, 0.0),
        v(9.7, 8.3, 0.0),
        v(9.7, -8.3, 0.0),
        v(-9.7, -8.3, 0.0),
    ];
    let normal = v(0.6, 0.0, -0.8);
    let world = MatrixD::translation(v(23.0, 0.0, 40.0));
    dx.set_model_draw_mode(ModelDrawMode::NormalDepth);
    // 画面のアルファを変えない設定でも、アルファを書き込む。
    dx.set_write_alpha_channel_flag(false);
    for num in [0, 2, 9] {
        // 半透明でも、合成しない。輪郭線も描かない。
        let mut glass = toon(5.0, 0.0);
        glass.diffuse.a = 0.5;
        let mut mesh = with_bones(polygon(0, &quad), num);
        mesh.normals = vec![f(normal)];
        let model = load(&dx, source(vec![mesh], vec![glass]));
        dx.set_model_matrix(&model, Some(world)).unwrap();
        for second in [true, false] {
            dx.set_render_target_to_shader(0, Some((&normals).into()))
                .unwrap();
            for target in [&positions, &normals] {
                dx.set_draw_screen(target).unwrap();
                clear(&dx, [0; 4]);
            }
            set_ortho_camera(&dx);
            dx.set_camera_position_and_angle(v(3.0, 0.0, 0.0), 0.0, PI / 6.0, 0.0)
                .unwrap();
            let target = second.then(|| (&positions).into());
            dx.set_render_target_to_shader(1, target).unwrap();
            dx.draw_model(&model).unwrap();
            let read = |graph| read_back_graph_surface(&dx, graph, 0, 0).unwrap();
            let (normal_image, position_image) = (read(&normals), read(&positions));
            let expected = normal.transform_sr(&view);
            let expected = [expected.x, expected.y, expected.z].map(|v| v * 0.5 + 0.5);
            let corners = quad.map(|corner| corner.transform(&world).transform(&view));
            let on_screen = corners.map(|p| (32.0 + p.x, 24.0 - p.y));
            let mut painted = 0;
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    let is_inside = in_polygon(&on_screen, x, y);
                    let check = |image: &dxrust::BaseImage, expected: [f64; 4]| {
                        let pixel = image.get_pixel_f(x as i32, y as i32).unwrap();
                        let actual = [pixel.r, pixel.g, pixel.b, pixel.a];
                        for (actual, expected) in actual.into_iter().zip(expected) {
                            // 頂点の位置の丸め(1/512画素)に、面の傾きを掛けた値と、`f32`の計算の誤差。
                            let error = (f64::from(actual) - expected).abs();
                            assert!(error < 0.005, "({x}, {y}) {actual} {expected}");
                        }
                    };
                    let [r, g, b] = expected;
                    check(
                        &normal_image,
                        if is_inside { [r, g, b, 1.0] } else { [0.0; 4] },
                    );
                    // 面の上の、画素の中心に映る位置。
                    let (px, py) = (f64::from(x) + 0.5 - 32.0, 24.0 - f64::from(y) - 0.5);
                    let rate = (px - corners[0].x) / (corners[1].x - corners[0].x);
                    let pz = corners[0].z + (corners[1].z - corners[0].z) * rate;
                    let is_written = is_inside && second;
                    let position = if is_written {
                        [px, py, pz, 1.0]
                    } else {
                        [0.0; 4]
                    };
                    check(&position_image, position);
                    painted += u32::from(is_inside);
                }
            }
            assert!(painted > 100);
        }
        dx.set_render_target_to_shader(1, None).unwrap();
    }
    dx.set_model_draw_mode(ModelDrawMode::Normal);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.end().unwrap();
}

#[test]
fn 半透明の部分があるかを返す() {
    let _lock = common::lock();
    let dx = init();
    let opaque = [[1, 2, 3, 255], [4, 5, 6, 0]];
    let glass = [[1, 2, 3, 255], [4, 5, 6, 254]];
    let check = |name: &str, model: &Model, expected| {
        assert_eq!(
            dx.model_semi_trans_state(model).unwrap(),
            expected,
            "{name}"
        );
    };
    let with_texture = |setting, images: &[(&str, ColorData, u32, &[Rgba])]| {
        let mut mapped = material(WHITE);
        mapped.diffuse_layers = vec![layer(0)];
        let mut source = source(
            vec![textured(0, whole(50.0), UVS)],
            vec![material(WHITE), mapped],
        );
        source.textures = vec![setting];
        source.frames[0].meshes.push(textured(1, whole(50.0), UVS));
        load_with_images(&dx, source, images)
    };
    let plain = |format, pixels| with_texture(texture("a"), &[("a", format, 2, pixels)]);
    // アルファが0の画素だけなら、半透明とみなさない。
    check("抜き色", &plain(ColorData::ARGB8, &opaque), false);
    check("半透明", &plain(ColorData::ARGB8, &glass), true);
    check("アルファなし", &plain(ColorData::XRGB8, &glass), false);
    let masked = dxrust_model::Texture {
        alpha_file_path: Some("b".to_owned()),
        ..texture("a")
    };
    let images: [(&str, ColorData, u32, &[Rgba]); 2] = [
        ("a", ColorData::XRGB8, 2, &opaque),
        ("b", ColorData::XRGB8, 2, &[WHITE, WHITE]),
    ];
    let model = with_texture(masked, &images);
    check("アルファの画像", &model, true);
    check("複製", &dx.create_clone_model(&model).unwrap(), true);

    let model = load(
        &dx,
        source(vec![polygon(0, &whole(50.0))], vec![material(WHITE)]),
    );
    check("不透明", &model, false);
    dx.set_model_opacity_rate(&model, 0.99).unwrap();
    check("不透明度", &model, true);
    dx.set_model_opacity_rate(&model, 1.0).unwrap();
    dx.set_model_diffuse_color_scale(&model, ColorF::new(0.1, 0.1, 0.1, 1.0))
        .unwrap();
    check("色の倍率", &model, false);
    dx.set_model_diffuse_color_scale(&model, ColorF::new(1.0, 1.0, 1.0, 0.99))
        .unwrap();
    check("アルファの倍率", &model, true);
    // 表示しなくても変わらない。
    dx.set_model_visible(&model, false).unwrap();
    check("非表示", &model, true);

    // 利用者が渡した画像は、アルファチャンネルを持つかで決まる。
    let vertex = |position, uv| ModelVertex {
        position: f(position),
        normal: f(FACING),
        diffuse: color(WHITE),
        uv,
    };
    let vertices = [
        vertex(ortho(0.0, 0.0, 50.0), (0.0, 0.0)),
        vertex(ortho(64.0, 0.0, 50.0), (1.0, 0.0)),
        vertex(ortho(0.0, 48.0, 50.0), (0.0, 1.0)),
    ];
    let param = MaterialParam {
        diffuse: color_f(WHITE),
        ..Default::default()
    };
    for (graph, expected) in [
        (Some(alpha_graph(&dx, 2, &glass)), true),
        (Some(opaque_graph(&dx, 2, &glass)), false),
        (None, false),
    ] {
        let options = LoadModelOptions::default();
        let model = dx
            .create_simple_model(&vertices, &[0, 1, 2], &param, graph.as_ref(), &options)
            .unwrap();
        check("利用者の画像", &model, expected);
    }
    dx.end().unwrap();
}

#[test]
fn 頂点の色は共有するモデルで変わる() {
    let _lock = common::lock();
    let dx = init();
    let mut mesh = polygon(0, &whole(50.0));
    mesh.vertex_colors = vec![color_f([10, 200, 30, 255])];
    let model = load(&dx, source(vec![mesh], vec![material([200, 100, 50, 255])]));
    let shared = dx.duplicate_model(&model).unwrap();
    let clone = dx.create_clone_model(&model).unwrap();
    let color_of = |model: &Model| render(&dx, || dx.draw_model(model)).pixel(5, 5);
    let (by_material, by_vertex) = ([200, 100, 50, 255], [10, 200, 30, 255]);
    for model in [&model, &shared, &clone] {
        assert_eq!(color_of(model), by_material);
    }
    dx.set_model_use_vertex_diffuse_color(&shared, true)
        .unwrap();
    // 材質の色の倍率は、頂点の色に掛からない。
    dx.set_model_diffuse_color_scale(&model, ColorF::new(0.5, 0.5, 0.5, 1.0))
        .unwrap();
    assert_eq!(color_of(&model), by_vertex);
    assert_eq!(color_of(&shared), by_vertex);
    assert_eq!(color_of(&clone), by_material);
    // 1度描いた後でも、書き換えた色で描く。
    dx.refresh_model_vertex_color_from_material(&model).unwrap();
    assert_eq!(color_of(&model), by_material);
    assert_eq!(color_of(&shared), by_material);
    dx.set_model_use_vertex_diffuse_color(&clone, true).unwrap();
    assert_eq!(color_of(&clone), by_vertex);
    dx.set_model_use_vertex_diffuse_color(&model, false)
        .unwrap();
    assert_eq!(color_of(&model), [100, 50, 25, 255]);
    dx.end().unwrap();
}

#[test]
fn 描画先と同じ画像のモデルは描けない() {
    let _lock = common::lock();
    let dx = init();
    let target = dx.make_screen(16, 16, false).unwrap();
    let vertex = |x, y| ModelVertex {
        position: Vector::new(x, y, 50.0),
        normal: f(FACING),
        diffuse: color(WHITE),
        uv: (0.0, 0.0),
    };
    let vertices = [vertex(-5.0, 5.0), vertex(5.0, 5.0), vertex(-5.0, -5.0)];
    let param = MaterialParam::default();
    let options = LoadModelOptions::default();
    let model = dx
        .create_simple_model(&vertices, &[0, 1, 2], &param, Some(&target), &options)
        .unwrap();
    dx.draw_model(&model).unwrap();
    dx.set_draw_screen(&target).unwrap();
    assert_eq!(
        dx.draw_model(&model),
        Err(Error::Graphics(GraphicsError::DrawScreenInUse))
    );
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.draw_model(&model).unwrap();
    dx.end().unwrap();
}
