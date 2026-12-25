//! 頂点を渡して利用者のシェーダーで描くときに、シェーダーが読むライブラリの定数と画像の試験。
//!
//! 定数の並びは、原典の`DxShader_Common_D3D11.h`、`DxShader_VS_D3D11.h`、`DxShader_PS_D3D11.h`から決めた。
//! 値は、設定した値から手で求めた。

#![cfg(windows)]

mod common;

use std::f64::consts::{E, PI};

use common::{
    assert_pixels,
    constants::{
        assert_rows,
        columns,
        float_target,
        int,
        pixel_constants,
        read_rows,
        vertex_constants,
    },
    graph::{Rgba, clear, color, opaque_graph, screen},
    scene::{HEIGHT, WIDTH, builder, in_polygon, ortho, set_ortho_camera, v},
    shader::{pixel_shader, set_constant},
};
use dxrust::{
    BillboardStyle,
    BlendMode,
    CmpType,
    ColorF,
    ColorU8,
    DrawScreen,
    Dx,
    FogMode,
    Graph,
    MaterialParam,
    MatrixD,
    ShaderType,
    ShaderVertex3d,
    Vector,
    Vertex2d,
    Vertex2dShader,
    Vertex3d,
    Vertex3dShader,
    VertexBuffer,
    math::Float2,
};

const BACK: Rgba = [9, 8, 7, 255];
const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];

type Row = [f64; 4];

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx
}

/// `VS_RAW`で、画面の全体を覆う三角形。
fn raw_vertices() -> [Vertex3dShader; 3] {
    [(-1.0, 1.0), (3.0, 1.0), (-1.0, -3.0)].map(|(x, y)| Vertex3dShader {
        position: Vector::new(x, y, 0.0),
        ..Default::default()
    })
}

/// 1つの描き方で描く関数。
type Draw<'a> = Box<dyn Fn() + 'a>;

/// 利用者の頂点シェーダーを使う、描き方のすべて。どれも、`VS_RAW`で画面の全体を覆う。
struct Draws {
    vertices: [Vertex3dShader; 3],
    small: [Vertex3d; 3],
    buffer: VertexBuffer<Vertex3dShader>,
    graph: Graph,
}

impl Draws {
    fn new(dx: &Dx) -> Self {
        let vertices = raw_vertices();
        let buffer = dx.create_vertex_buffer(3).unwrap();
        dx.set_vertex_buffer_data(0, &vertices, &buffer).unwrap();
        Self {
            vertices,
            small: vertices.map(|vertex| Vertex3d {
                position: vertex.position,
                normal: vertex.normal,
                uv: vertex.uv,
                diffuse: vertex.diffuse,
                specular: vertex.specular,
            }),
            buffer,
            graph: opaque_graph(dx, 1, &[RED]),
        }
    }

    fn all<'a>(&'a self, dx: &'a Dx) -> [(&'static str, Draw<'a>); 4] {
        let style = BillboardStyle {
            size: 100.0,
            ..Default::default()
        };
        [
            (
                "Vertex3dShader",
                Box::new(|| dx.draw_polygon_3d_to_shader(&self.vertices).unwrap()),
            ),
            (
                "Vertex3d",
                Box::new(|| {
                    dx.draw_polygon_indexed_3d_to_shader(&self.small, &[0_u16, 1, 2])
                        .unwrap();
                }),
            ),
            (
                "頂点バッファ",
                Box::new(|| {
                    dx.draw_polygon_3d_to_shader_use_vertex_buffer(&self.buffer)
                        .unwrap();
                }),
            ),
            (
                "ビルボード",
                Box::new(move || {
                    dx.draw_billboard_3d_to_shader(Vector::default(), &style, &self.graph)
                        .unwrap();
                }),
            ),
        ]
    }
}

/// 2Dの頂点で、画面の全体を覆う三角形を描く。
fn draw_2d(dx: &Dx) {
    let vertices = [(-1.0, -1.0), (200.0, -1.0), (-1.0, 200.0)].map(|(x, y)| Vertex2dShader {
        position: Vector::new(x, y, 0.5),
        rhw: 1.0,
        uv: (0.0, 0.0),
        sub_uv: (0.0, 0.0),
        diffuse: color(RED),
        specular: color(RED),
    });
    dx.draw_polygon_2d_to_shader(&vertices).unwrap();
}

/// 使わないシャドウマップの行列。
const OUTSIDE: [Row; 4] = [
    [0.0, 0.0, 0.0, 2.0],
    [0.0, 0.0, 0.0, 2.0],
    [0.0, 0.0, 0.0, 2.0],
    [0.0, 0.0, 0.0, 1.0],
];
/// 使わないシャドウマップの、ピクセルシェーダーの値。
const UNUSED: [Row; 2] = [[1.0, 0.0, 1.0, 1.0], [1.0, 0.0, 0.0, 0.0]];
const ZERO: Row = [0.0; 4];

#[test]
fn ライブラリの設定を定数で渡す() {
    let _lock = common::lock();
    let dx = init();
    let draws = Draws::new(&dx);
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    let (w, h) = (f64::from(WIDTH), f64::from(HEIGHT));

    // 何も設定しないとき。
    let mut base = vec![
        // 描画先の画素の座標を、クリップ座標にする行列。
        [2.0 / w, 0.0, 0.0, -1.0],
        [0.0, -2.0 / h, 0.0, 1.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
        // 縦が48、奥行きが0から100の平行投影。
        [2.0 / w, 0.0, 0.0, 0.0],
        [0.0, 2.0 / h, 0.0, 0.0],
        [0.0, 0.0, 0.01, 0.0],
        [0.0, 0.0, 0.0, 1.0],
        // `LocalWorldMatrix`で、ビュー座標にする。
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        // 輪郭線の太さと、色の選び方。
        ZERO,
        ZERO,
    ];
    let mut other = OUTSIDE.repeat(3);
    let (u, v2) = ([1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]);
    other.extend([u, v2, u, v2, u, v2]);
    // 比べる方法は、`DX_CMP_GREATER`(5)。基準は-1なので、必ず描く。
    let mut pixel = vec![
        [1.0; 4],
        [0.0, -1.0 / 255.0, 0.0, 0.0],
        [int(5), 0.0, 0.0, 0.0],
        ZERO,
        ZERO,
    ];
    let vertex_slots = |label: &str, draw: &dyn Fn(), base: &[Row], other: &[Row]| {
        let read = |slot, num| vertex_constants(&dx, &target, slot, num, draw);
        // 頂点の色を使うかは、別に確かめる。
        assert_rows(&read(1, 16)[..15], &base[..15], label);
        assert_rows(&read(2, 18), other, label);
        assert_rows(&read(3, 162), &[ZERO; 162], label);
    };
    let pixel_slots = |label: &str, draw: &dyn Fn(), pixel: &[Row]| {
        let read = |slot, num| pixel_constants(&dx, &target, slot, num, draw);
        assert_rows(&read(1, 5), pixel, label);
        assert_rows(&read(2, 6), &UNUSED.repeat(3), label);
    };
    let all = draws.all(&dx);
    vertex_slots(all[0].0, &all[0].1, &base, &other);
    pixel_slots(all[0].0, &all[0].1, &pixel);
    pixel_slots("2D", &|| draw_2d(&dx), &pixel);

    // すべてを既定値から変える。
    let world = MatrixD::rotation_y(0.3) * MatrixD::translation(v(1.0, 2.0, 3.0));
    dx.set_transform_to_world(world).unwrap();
    dx.set_camera_position_and_angle(v(3.0, -2.0, 1.0), 0.1, PI / 6.0, 0.2)
        .unwrap();
    let view = dx.transform_to_view_matrix();
    base.splice(11..14, columns(&(world * view)));
    dx.set_texture_address_transform(
        Float2::new(0.5, 0.25),
        Float2::new(2.0, 3.0),
        Float2::new(0.0, 0.0),
        0.0,
    )
    .unwrap();
    // 平行移動してから、拡大する。
    other[12] = [2.0, 0.0, 1.0, 0.0];
    other[13] = [0.0, 3.0, 0.75, 0.0];
    dx.set_draw_alpha_test(Some((CmpType::LessEqual, 102)));
    dx.set_draw_add_color(51, -255, 1020);
    dx.set_use_light_angle_attenuation(false);
    dx.set_use_half_lambert_lighting(true);
    pixel[1] = [0.0, 0.4, 0.0, 0.0];
    pixel[2] = [int(4), int(1), int(1), 0.0];
    pixel[4] = [0.2, -1.0, 4.0, 0.0];

    dx.set_material_param(MaterialParam {
        diffuse: ColorF::new(0.2, 0.4, 0.6, 0.8),
        specular: ColorF::new(0.1, 0.2, 0.3, 0.4),
        ambient: ColorF::new(0.5, 0.6, 0.7, 0.8),
        emissive: ColorF::new(0.01, 0.02, 0.03, 0.04),
        power: 7.0,
    })
    .unwrap();
    dx.set_global_ambient_light(ColorF::new(0.2, 0.4, 0.6, 0.8))
        .unwrap();
    dx.set_use_lighting(true);
    dx.set_light_enable(true);
    dx.set_light_direction(v(3.0, 0.0, 4.0)).unwrap();
    dx.set_light_dif_color(ColorF::new(0.11, 0.12, 0.13, 1.0))
        .unwrap();
    dx.set_light_spc_color(ColorF::new(0.21, 0.22, 0.23, 1.0))
        .unwrap();
    dx.set_light_amb_color(ColorF::new(0.31, 0.32, 0.33, 0.5))
        .unwrap();
    dx.set_fog_enable(true);
    dx.set_fog_mode(FogMode::Linear);
    dx.set_fog_start_end(10.0, 30.0).unwrap();
    dx.set_fog_color(51, 102, 153);
    dx.set_vertical_fog_enable(true);
    dx.set_vertical_fog_mode(FogMode::Exp2);
    dx.set_vertical_fog_density(3.0, 0.125).unwrap();
    let sun = v(0.6, 0.0, 0.8).transform_sr(&view);
    let check_common = |mut rows: Vec<[f32; 4]>, label: &str| {
        // 平行光は、どこまでも届く。
        assert!(rows[1][3] >= 1e30, "{label}");
        rows[1][3] = 0.0;
        // 種類は、平行光が3。
        let mut expected = vec![
            [int(3), 0.0, 0.0, 0.0],
            ZERO,
            [sun.x, sun.y, sun.z, 1.0],
            [0.11, 0.12, 0.13, 0.0],
            [0.21, 0.22, 0.23, 0.0],
            [0.31 * 0.5, 0.32 * 0.6, 0.33 * 0.7, 0.5 * 0.8],
            [1.0, 0.0, 0.0, 0.0],
        ];
        expected.resize(42, ZERO);
        expected.extend([
            [0.2, 0.4, 0.6, 0.8],
            [0.1, 0.2, 0.3, 0.4],
            [
                0.2 * 0.5 + 0.01,
                0.4 * 0.6 + 0.02,
                0.6 * 0.7 + 0.03,
                0.8 * 0.8 + 0.04,
            ],
            [7.0, 0.0, 0.0, 0.0],
            [int(3), 0.0, 0.0, 0.0],
            [1.5, -0.05, 1.0, 0.0],
            [E, 0.0, 0.0, 0.0],
            [0.2, 0.4, 0.6, 1.0],
            [int(2), 0.0, 0.0, 0.0],
            [1.0, -1.0, 0.125, 3.0],
            [E, 0.0, 0.0, 0.0],
            [1.0; 4],
        ]);
        assert_rows(&rows, &expected, label);
    };
    for (label, draw) in &all {
        vertex_slots(label, draw, &base, &other);
        pixel_slots(label, draw, &pixel);
        check_common(vertex_constants(&dx, &target, 0, 54, draw), label);
        check_common(pixel_constants(&dx, &target, 0, 54, draw), label);
    }
    pixel_slots("2D", &|| draw_2d(&dx), &pixel);
    check_common(pixel_constants(&dx, &target, 0, 54, &|| draw_2d(&dx)), "2D");
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

/// 頂点の色を使うかと、鏡面反射光を計算するかを渡す。
#[test]
fn 頂点の色の選び方を渡す() {
    let _lock = common::lock();
    let dx = init();
    let draws = Draws::new(&dx);
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    let all = draws.all(&dx);
    for flags in [
        [true, false, false],
        [false, true, false],
        [false, false, true],
    ] {
        let [diffuse, specular, use_specular] = flags;
        dx.set_material_use_vert_dif_color(diffuse);
        dx.set_material_use_vert_spc_color(specular);
        dx.set_use_specular(use_specular);
        let rows = vertex_constants(&dx, &target, 1, 16, &all[0].1);
        let [a, b, c] = flags.map(|flag| f64::from(u8::from(flag)));
        assert_rows(&rows[15..], &[[a, b, c, 0.0]], &format!("{flags:?}"));
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

/// ブレンドの割合と輝度は、`FactorColor`に入れない。頂点の色にだけ使う。
#[test]
fn 色に掛ける値はブレンドの設定で変わらない() {
    let _lock = common::lock();
    let dx = init();
    let draws = Draws::new(&dx);
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    dx.set_draw_bright(51, 102, 153);
    dx.set_draw_blend_mode(BlendMode::Alpha, 51);
    let two_d = || draw_2d(&dx);
    let all = draws.all(&dx);
    let calls = all.iter().map(|(label, draw)| (*label, &**draw));
    for (label, draw) in calls.chain([("2D", &two_d as &dyn Fn())]) {
        // 合成で値が変わらないように、不透明な色として、アルファと色を別に書く。
        for value in ["FactorColor.rgb", "FactorColor.aaa"] {
            let pixel = format!(
                "cbuffer Base : register(b1) {{ float4 FactorColor; }}
                float4 main() : SV_Target {{ return float4({value}, 1.0); }}"
            );
            common::constants::use_shaders(&dx, common::constants::VS_RAW, &pixel);
            dx.clear_draw_screen().unwrap();
            draw();
            assert_rows(&read_rows(&dx, &target, 1), &[[1.0; 4]], label);
        }
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

/// 利用者が設定した番号だけが、利用者の定数バッファになる。
#[test]
fn 利用者の定数バッファを優先する() {
    let _lock = common::lock();
    let dx = init();
    let draws = Draws::new(&dx);
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    let all = draws.all(&dx);
    let own = [5.0, 6.0, 7.0, 8.0];
    let first = |shader_type, slot| {
        let read = match shader_type {
            ShaderType::Vertex => vertex_constants(&dx, &target, slot, 1, &all[0].1),
            _ => pixel_constants(&dx, &target, slot, 1, &all[0].1),
        };
        read[0]
    };
    for (shader_type, slots) in [(ShaderType::Vertex, 4), (ShaderType::Pixel, 3)] {
        let library: Vec<_> = (0..slots).map(|slot| first(shader_type, slot)).collect();
        for set in 0..slots {
            set_constant(&dx, shader_type, set as usize, own);
            for slot in 0..slots {
                let expected = if slot == set {
                    own
                } else {
                    library[slot as usize]
                };
                assert_eq!(first(shader_type, slot), expected, "{shader_type:?} {slot}");
            }
            dx.set_shader_constant_buffer(None, shader_type, set as usize)
                .unwrap();
            assert_eq!(first(shader_type, set), library[set as usize]);
        }
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

const PASS: &str = "
float4 main(float4 pos : SV_Position, float4 color : COLOR0) : SV_Target { return color; }";

/// ライブラリの頂点シェーダーは、利用者が頂点シェーダーのために設定した定数を読まない。
#[test]
fn ライブラリの頂点シェーダーは利用者の定数を使わない() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_pixel_shader(Some(&pixel_shader(&dx, PASS)))
        .unwrap();
    let buffer = dx.create_shader_constant_buffer(1024).unwrap();
    for slot in 0..4 {
        dx.set_shader_constant_buffer(Some(&buffer), ShaderType::Vertex, slot)
            .unwrap();
    }
    let points = [(3.2, 3.3), (50.4, 6.3), (3.2, 40.7)];
    let vertices_3d = points.map(|(x, y)| Vertex3dShader {
        position: ortho(x, y, 50.0).to_f32(),
        diffuse: color(RED),
        ..Default::default()
    });
    let vertices_2d = points.map(|(x, y)| Vertex2d {
        position: Vector::new(x as f32, y as f32, 0.0),
        rhw: 1.0,
        uv: (0.0, 0.0),
        diffuse: color(RED),
    });
    for three_d in [false, true] {
        clear(&dx, BACK);
        if three_d {
            dx.draw_polygon_3d_to_shader(&vertices_3d).unwrap();
        } else {
            dx.draw_polygon_2d_to_shader(&vertices_2d).unwrap();
        }
        assert_pixels(&screen(&dx), |x, y| {
            if in_polygon(&points, x, y) { RED } else { BACK }
        });
    }
}

/// ライブラリの頂点シェーダーは、2組の画像の座標を、どちらも`set_texture_address_transform`の設定で変換する。
#[test]
fn 画像の座標を変換する() {
    let _lock = common::lock();
    let dx = init();
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    let pixel = "
    struct Input {
        float4 pos : SV_Position; float4 diffuse : COLOR0;
        float2 uv : TEXCOORD0; float2 sub_uv : TEXCOORD1;
    };
    float4 main(Input input) : SV_Target { return float4(input.uv, input.sub_uv); }";
    dx.set_use_pixel_shader(Some(&pixel_shader(&dx, pixel)))
        .unwrap();
    // UとVが混ざる変換。
    let mut matrix = MatrixD::IDENTITY;
    matrix.m[0][..2].copy_from_slice(&[2.0, 3.0]);
    matrix.m[1][..2].copy_from_slice(&[5.0, 7.0]);
    matrix.m[3][..2].copy_from_slice(&[0.5, 0.25]);
    dx.set_texture_address_transform_matrix(matrix).unwrap();
    let transform = |u: f64, v: f64| (2.0 * u + 5.0 * v + 0.5, 3.0 * u + 7.0 * v + 0.25);
    fn draw<V: ShaderVertex3d>(dx: &Dx, vertices: [V; 3]) {
        dx.draw_polygon_3d_to_shader(&vertices).unwrap();
    }
    let points = [(-1.0, -1.0), (200.0, -1.0), (-1.0, 200.0)];
    let position = |(x, y)| ortho(x, y, 50.0).to_f32();
    let (a, b) = (transform(0.25, 0.5), transform(3.0, 4.0));
    draw(
        &dx,
        points.map(|point| Vertex3dShader {
            position: position(point),
            uv: (0.25, 0.5),
            sub_uv: (3.0, 4.0),
            ..Default::default()
        }),
    );
    let actual = read_rows(&dx, &target, 1);
    assert_rows(&actual, &[[a.0, a.1, b.0, b.1]], "Vertex3dShader");
    draw(
        &dx,
        points.map(|point| Vertex3d {
            position: position(point),
            normal: Vector::default(),
            uv: (0.25, 0.5),
            diffuse: ColorU8::default(),
            specular: ColorU8::default(),
        }),
    );
    // 補助の座標は、変換する前が0になる。
    let zero = transform(0.0, 0.0);
    let actual = read_rows(&dx, &target, 1);
    assert_rows(&actual, &[[a.0, a.1, zero.0, zero.1]], "Vertex3d");
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

/// 使うシャドウマップを、定数と、8番から10番の画像として渡す。
#[test]
fn シャドウマップを渡す() {
    let _lock = common::lock();
    let dx = init();
    let draws = Draws::new(&dx);
    // 深度が、番号ごとに違うシャドウマップ。
    let depths = [0.25, 0.5, 0.75];
    let maps = depths.map(|depth| {
        let map = dx.make_shadow_map(16, 16).unwrap();
        dx.set_shadow_map_light_direction(&map, v(0.0, 0.0, 1.0))
            .unwrap();
        dx.set_shadow_map_draw_area(&map, v(-32.0, -32.0, 0.0), v(32.0, 32.0, 100.0))
            .unwrap();
        dx.set_shadow_map_adjust_depth(&map, 0.0625).unwrap();
        dx.set_shadow_map_gradation_param(&map, 0.25).unwrap();
        let vertices = [(-99.0, 99.0), (299.0, 99.0), (-99.0, -299.0)].map(|(x, y)| Vertex3d {
            position: Vector::new(x, y, depth * 100.0),
            normal: Vector::new(0.0, 0.0, -1.0),
            uv: (0.0, 0.0),
            diffuse: color(RED),
            specular: color(RED),
        });
        dx.shadow_map_draw(&map, || dx.draw_polygon_3d(&vertices, None, false))
            .unwrap();
        map
    });
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    dx.set_camera_position_and_angle(v(3.0, -2.0, 1.0), 0.1, PI / 6.0, 0.2)
        .unwrap();
    let view = dx.transform_to_view_matrix();
    let read_map = |slot: usize, draw: &dyn Fn()| {
        let pixel = format!(
            "Texture2D Map : register(t{slot}); SamplerState Sampler : register(s{slot});
            float4 main() : SV_Target {{ return Map.SampleLevel(Sampler, float2(0.5, 0.5), 0); }}"
        );
        dx.set_use_pixel_shader(Some(&pixel_shader(&dx, &pixel)))
            .unwrap();
        dx.clear_draw_screen().unwrap();
        draw();
        read_rows(&dx, &target, 1)[0][0]
    };
    dx.set_use_vertex_shader(Some(&common::shader::vertex_shader(
        &dx,
        common::constants::VS_RAW,
    )))
    .unwrap();
    let all = draws.all(&dx);
    let two_d = || draw_2d(&dx);
    // 1番だけを使わない。
    dx.set_use_shadow_map(0, Some(&maps[0])).unwrap();
    dx.set_use_shadow_map(2, Some(&maps[2])).unwrap();
    let draws = all.iter().map(|(label, draw)| (*label, &**draw));
    for (label, draw) in draws.chain([("2D", &two_d as &dyn Fn())]) {
        for (index, expected) in [(0, 0.25), (1, 0.0), (2, 0.75)] {
            let actual = read_map(8 + index, draw);
            assert!((actual - expected).abs() < 1e-3, "{label} {index} {actual}");
        }
    }
    // 利用者が設定した画像を優先する。
    let white = opaque_graph(&dx, 1, &[[255; 4]]);
    dx.set_use_texture_to_shader(10, Some(&white)).unwrap();
    assert_eq!(read_map(10, &all[0].1), 1.0);
    dx.set_use_texture_to_shader(10, None).unwrap();

    // 影を受けるライトは0、受けないライトと、ないライトは1。
    dx.set_light_use_shadow_map(2, false).unwrap();
    for (label, draw) in [("3D", &*all[0].1), ("2D", &two_d as &dyn Fn())] {
        let rows = pixel_constants(&dx, &target, 2, 6, draw);
        let expected = [
            [0.0625, 0.25, 0.0, 1.0],
            [1.0, 0.0, 0.0, 0.0],
            UNUSED[0],
            UNUSED[1],
            [0.0625, 0.25, 1.0, 1.0],
            [1.0, 0.0, 0.0, 0.0],
        ];
        assert_rows(&rows, &expected, label);
    }
    // 影の行列は、ビュー座標から求める。`view`を掛けると、ワールド座標からの行列に戻る。
    let other = vertex_constants(&dx, &target, 2, 18, &all[0].1);
    assert_rows(&other[4..8], &OUTSIDE, "1番");
    for index in [0, 2] {
        let to_map = dx
            .shadow_map_view_projection_matrix(&maps[index])
            .unwrap()
            .unwrap();
        for (row, expected) in other[index * 4..].iter().zip(columns(&to_map)) {
            let row = row.map(f64::from);
            for (view_row, expected) in view.m.iter().zip(expected) {
                let actual: f64 = view_row.iter().zip(row).map(|(a, b)| a * b).sum();
                assert!(
                    (actual - expected).abs() < 1e-5,
                    "{index} {actual} {expected}"
                );
            }
        }
    }
    dx.set_use_shadow_map(0, None).unwrap();
    dx.set_use_shadow_map(2, None).unwrap();
    dx.set_use_vertex_shader(None).unwrap();
    assert_eq!(read_map(8, &two_d), 0.0);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    // 影を使わない描画に戻っても、描ける。
    dx.set_use_pixel_shader(Some(&pixel_shader(
        &dx,
        "float4 main() : SV_Target { return float4(0, 1, 0, 1); }",
    )))
    .unwrap();
    draw_2d(&dx);
    assert_pixels(&screen(&dx), |_, _| GREEN);
}
