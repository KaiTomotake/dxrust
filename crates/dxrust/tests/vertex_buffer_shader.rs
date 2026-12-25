//! 頂点バッファと索引バッファを、利用者のシェーダーで描く関数の試験。
//!
//! 期待値は、頂点の値と、Direct3D 11の図形の作り方から決めた。

#![cfg(windows)]

mod common;

use common::{
    assert_pixels,
    graph::{Rgba, clear, color, screen},
    scene::{HEIGHT, WIDTH, builder, in_polygon, ortho, painted_bounds, set_ortho_camera, v},
    shader::{compile, pixel_shader, vertex_shader},
};
use dxrust::{
    BlendMode,
    CmpType,
    ColorU8,
    CoreError,
    Culling,
    DrawScreen,
    Dx,
    Error,
    Float4,
    GraphicsError,
    MatrixD,
    PrimitiveType,
    Rect,
    ShapeStyle,
    Vector,
    Vertex3d,
    Vertex3dShader,
    VertexBuffer,
    testing::{Image, fill_z_buffer},
};

const BACK: Rgba = [9, 8, 7, 255];
const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];

const ALL_TYPES: [PrimitiveType; 6] = [
    PrimitiveType::PointList,
    PrimitiveType::LineList,
    PrimitiveType::LineStrip,
    PrimitiveType::TriangleList,
    PrimitiveType::TriangleStrip,
    PrimitiveType::TriangleFan,
];

/// 画面の座標にした`position`に、`diffuse`の色で描く頂点シェーダー。Z値は、`position`のZ座標になる。
const COLORED: &str = "
struct Output { float4 pos : SV_Position; float4 color : COLOR0; };
Output main(float3 position : POSITION, float4 diffuse : COLOR0)
{
    Output output;
    output.pos = float4(position.x / 32.0 - 1.0, 1.0 - position.y / 24.0, position.z, 1.0);
    output.color = diffuse;
    return output;
}";

const PASS: &str = "
float4 main(float4 pos : SV_Position, float4 color : COLOR0) : SV_Target { return color; }";

/// 画面の全体を覆う三角形。
const FULL: [(f32, f32); 3] = [(-1.0, -1.0), (200.0, -1.0), (-1.0, 200.0)];

fn vertex((x, y): (f32, f32), diffuse: Rgba) -> Vertex3dShader {
    Vertex3dShader {
        position: Vector::new(x, y, 0.5),
        diffuse: color(diffuse),
        ..Default::default()
    }
}

fn vertex_buffer(dx: &Dx, vertices: &[Vertex3dShader]) -> VertexBuffer<Vertex3dShader> {
    let buffer = dx.create_vertex_buffer(vertices.len()).unwrap();
    dx.set_vertex_buffer_data(0, vertices, &buffer).unwrap();
    buffer
}

fn use_shaders(dx: &Dx, vertex: &str, pixel: &str) {
    dx.set_use_vertex_shader(Some(&vertex_shader(dx, vertex)))
        .unwrap();
    dx.set_use_pixel_shader(Some(&pixel_shader(dx, pixel)))
        .unwrap();
}

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    use_shaders(&dx, COLORED, PASS);
    dx
}

#[track_caller]
fn render(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

#[track_caller]
fn assert_invalid(result: Result<(), Error>, name: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) => {
            assert_eq!(actual, name);
        }
        result => panic!("{result:?}"),
    }
}

/// 頂点のすべての値が、対応する入力に、決まった成分の順で届くことを確かめる。
#[test]
fn すべての値を頂点シェーダーに渡す() {
    let _lock = common::lock();
    let dx = init();
    // 255で割ると、色の値になる。
    let vertices = FULL.map(|(x, y)| Vertex3dShader {
        position: Vector::new(x, y, 0.5),
        sub_position: Float4::new(1.0, 2.0, 3.0, 4.0),
        normal: Vector::new(5.0, 6.0, 7.0),
        tangent: Vector::new(8.0, 9.0, 10.0),
        binormal: Vector::new(11.0, 12.0, 13.0),
        uv: (14.0, 15.0),
        sub_uv: (16.0, 17.0),
        diffuse: ColorU8::new(18, 19, 20, 21),
        specular: ColorU8::new(22, 23, 24, 25),
    });
    let buffer = vertex_buffer(&dx, &vertices);
    for (input, value, expected) in [
        ("float4 v : POSITION1", "v / 255.0", [1, 2, 3, 4]),
        ("float3 v : NORMAL", "float4(v / 255.0, 0.0)", [5, 6, 7, 0]),
        (
            "float3 v : TANGENT",
            "float4(v / 255.0, 0.0)",
            [8, 9, 10, 0],
        ),
        (
            "float3 v : BINORMAL",
            "float4(v / 255.0, 0.0)",
            [11, 12, 13, 0],
        ),
        (
            "float2 v : TEXCOORD0",
            "float4(v / 255.0, 0.0, 0.0)",
            [14, 15, 0, 0],
        ),
        (
            "float2 v : TEXCOORD1",
            "float4(v / 255.0, 0.0, 0.0)",
            [16, 17, 0, 0],
        ),
        ("float4 v : COLOR0", "v", [18, 19, 20, 21]),
        ("float4 v : COLOR1", "v", [22, 23, 24, 25]),
    ] {
        let source = format!(
            "struct Output {{ float4 pos : SV_Position; float4 color : COLOR0; }};
            Output main({input}, float3 position : POSITION0)
            {{
                Output output;
                output.pos = float4(position.x / 32.0 - 1.0, 1.0 - position.y / 24.0, position.z, 1.0);
                output.color = {value};
                return output;
            }}"
        );
        use_shaders(&dx, &source, PASS);
        let image = render(&dx, || {
            dx.draw_polygon_3d_to_shader_use_vertex_buffer(&buffer)
        });
        assert!(
            image.pixels.iter().all(|&pixel| pixel == expected),
            "{input} {:?}",
            image.pixel(0, 0)
        );
    }
}

fn varied_vertices() -> Vec<Vertex3dShader> {
    let points = [
        (4.3, 4.2),
        (21.2, 2.4),
        (12.6, 24.3),
        (35.4, 17.8),
        (25.3, 44.6),
        (48.7, 29.4),
        (43.6, 6.7),
        (61.3, 14.2),
        (58.2, 43.4),
    ];
    let vertex = |(i, &point)| {
        let step = i as u8 * 20;
        vertex(point, [255 - step, 60 + step, step, 255])
    };
    points.iter().enumerate().map(vertex).collect()
}

/// ライブラリの3D描画で同じ図形を描いた画面と比べる。
#[test]
fn すべての種類の図形を範囲と番号で描く() {
    let _lock = common::lock();
    let dx = init();
    let vertices = varied_vertices();
    let buffer = vertex_buffer(&dx, &vertices);
    let library: Vec<_> = vertices
        .iter()
        .map(|vertex| {
            let Vector { x, y, .. } = vertex.position;
            let position = ortho(f64::from(x), f64::from(y), 50.0);
            Vertex3d {
                position: Vector::new(position.x as f32, position.y as f32, position.z as f32),
                normal: Vector::new(0.0, 0.0, -1.0),
                uv: (0.0, 0.0),
                diffuse: vertex.diffuse,
                specular: vertex.specular,
            }
        })
        .collect();
    let numbers = [99_u16, 0, 3, 1, 6, 5, 2, 99];
    let small = dx.create_index_buffer(8).unwrap();
    dx.set_index_buffer_data(0, &numbers, &small).unwrap();
    let large = dx.create_index_buffer(8).unwrap();
    dx.set_index_buffer_data(0, &numbers.map(u32::from), &large)
        .unwrap();
    let same = |actual: Image, expected: &Image, label: String| {
        assert!(painted_bounds(expected, BACK).is_some(), "{label}");
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let (a, b) = (actual.pixel(x, y), expected.pixel(x, y));
                let near = a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1);
                assert!(near, "{label} 画素({x}, {y}) {a:?} {b:?}");
            }
        }
    };
    for primitive_type in ALL_TYPES {
        for range in [0..6, 3..9, 1..7] {
            let expected = render(&dx, || {
                dx.draw_primitive_3d(&library[range.clone()], primitive_type, None, false)
            });
            let label = format!("{primitive_type:?} {range:?}");
            let actual = render(&dx, || {
                dx.draw_primitive_3d_to_shader_use_vertex_buffer(&buffer, primitive_type, range)
            });
            same(actual, &expected, label);
        }
        for base in [0, 2] {
            let expected = render(&dx, || {
                let (vertices, numbers) = (&library[base..], &numbers[1..7]);
                dx.draw_primitive_indexed_3d(vertices, numbers, primitive_type, None, false)
            });
            let label = format!("{primitive_type:?} {base}");
            let base = base as i32;
            let actual = render(&dx, || {
                dx.draw_primitive_indexed_3d_to_shader_use_vertex_buffer(
                    &buffer,
                    &small,
                    primitive_type,
                    base,
                    1..7,
                )
            });
            same(actual, &expected, format!("{label} u16"));
            let actual = render(&dx, || {
                dx.draw_primitive_indexed_3d_to_shader_use_vertex_buffer(
                    &buffer,
                    &large,
                    primitive_type,
                    base,
                    1..7,
                )
            });
            same(actual, &expected, format!("{label} u32"));
        }
    }
}

#[test]
fn 全体を三角形として描く() {
    let _lock = common::lock();
    let dx = init();
    let (first, second) = (
        [(3.2, 3.3), (30.4, 3.3), (3.2, 40.7)],
        [(60.6, 3.3), (60.6, 40.7), (33.2, 40.7)],
    );
    let vertices: Vec<_> = [(first, RED), (second, GREEN)]
        .into_iter()
        .flat_map(|(points, color)| points.map(|point| vertex(point, color)))
        .collect();
    let buffer = vertex_buffer(&dx, &vertices);
    let inside = |points: [(f32, f32); 3], x, y| {
        in_polygon(&points.map(|(x, y)| (f64::from(x), f64::from(y))), x, y)
    };
    let image = render(&dx, || {
        dx.draw_polygon_3d_to_shader_use_vertex_buffer(&buffer)
    });
    assert_pixels(&image, |x, y| {
        if inside(first, x, y) {
            RED
        } else if inside(second, x, y) {
            GREEN
        } else {
            BACK
        }
    });
    let indices = dx.create_index_buffer(3).unwrap();
    dx.set_index_buffer_data(0, &[4_u16, 5, 3], &indices)
        .unwrap();
    let image = render(&dx, || {
        dx.draw_polygon_indexed_3d_to_shader_use_vertex_buffer(&buffer, &indices)
    });
    assert_pixels(
        &image,
        |x, y| {
            if inside(second, x, y) { GREEN } else { BACK }
        },
    );
}

#[test]
fn 最大の番号で続けて描く図形を切る() {
    let _lock = common::lock();
    let dx = init();
    let corners = |left, right| [(left, 5.3), (left, 40.6), (right, 5.3), (right, 40.6)];
    let vertices: Vec<_> = [corners(3.2, 25.4), corners(35.2, 60.4)]
        .concat()
        .into_iter()
        .map(|point| vertex(point, RED))
        .collect();
    let buffer = vertex_buffer(&dx, &vertices);
    let indices = dx.create_index_buffer(9).unwrap();
    dx.set_index_buffer_data(0, &[0, 1, 2, 3, u16::MAX, 4, 5, 6, 7], &indices)
        .unwrap();
    let image = render(&dx, || {
        dx.draw_primitive_indexed_3d_to_shader_use_vertex_buffer(
            &buffer,
            &indices,
            PrimitiveType::TriangleStrip,
            0,
            ..,
        )
    });
    assert_pixels(&image, |x, y| {
        let is_in = (3..25).contains(&x) || (35..60).contains(&x);
        if is_in && (5..41).contains(&y) {
            RED
        } else {
            BACK
        }
    });
}

#[test]
fn 描画の設定に従う() {
    let _lock = common::lock();
    let dx = init();
    let buffer = vertex_buffer(&dx, &FULL.map(|point| vertex(point, [200, 100, 50, 51])));
    let draw = || dx.draw_polygon_3d_to_shader_use_vertex_buffer(&buffer);
    let solid = [200, 100, 50, 51];

    dx.set_draw_area(Rect::new(10, 20, 30, 40));
    assert_pixels(&render(&dx, draw), |x, y| {
        if (10..30).contains(&x) && (20..40).contains(&y) {
            solid
        } else {
            BACK
        }
    });
    dx.set_draw_area_full();
    // 頂点は、時計回りに並ぶ。
    dx.set_use_back_culling(Culling::Right);
    assert_pixels(&render(&dx, draw), |_, _| BACK);
    dx.set_use_back_culling(Culling::Left);
    assert_pixels(&render(&dx, draw), |_, _| solid);
    dx.set_use_back_culling(Culling::None);

    dx.set_draw_blend_mode(BlendMode::Add, 255);
    let image = render(&dx, draw);
    // アルファの51は、0.2倍に当たる。
    let expected = [9 + 40, 8 + 20, 7 + 10];
    let pixel = image.pixel(30, 20);
    let near = pixel.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1);
    assert!(near, "{pixel:?}");
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);

    // 3D描画用のZバッファの設定を使う。頂点のZ値は0.5で、左半分にはそれより手前の値がある。
    let draw = || {
        fill_z_buffer(&dx, Rect::new(0, 0, 32, HEIGHT as i32), 0.25)?;
        dx.draw_polygon_3d_to_shader_use_vertex_buffer(&buffer)
    };
    assert_pixels(&render(&dx, draw), |_, _| solid);
    dx.set_use_z_buffer_3d(true);
    assert_pixels(&render(&dx, draw), |x, _| if x < 32 { BACK } else { solid });
    dx.set_z_buffer_cmp_type_3d(CmpType::Greater);
    assert_pixels(&render(&dx, draw), |x, _| if x < 32 { solid } else { BACK });
}

#[test]
fn ライブラリの描画と順に重ねる() {
    let _lock = common::lock();
    let dx = init();
    let red = vertex_buffer(&dx, &FULL.map(|point| vertex(point, RED)));
    let library = dx.create_vertex_buffer(3).unwrap();
    let full = FULL.map(|(x, y)| Vertex3d {
        position: Vector::new(x - 32.0, 24.0 - y, 10.0),
        normal: Vector::new(0.0, 0.0, -1.0),
        uv: (0.0, 0.0),
        diffuse: color(BLUE),
        specular: color(BLUE),
    });
    dx.set_vertex_buffer_data(0, &full, &library).unwrap();
    let area = |left, right| dx.set_draw_area(Rect::new(left, 0, right, HEIGHT as i32));
    let draw_box = || {
        let rect = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
        dx.draw_box(rect, color(GREEN), ShapeStyle::Fill).unwrap();
    };
    dx.screen_flip().unwrap();
    clear(&dx, BACK);
    draw_box();
    area(0, 40);
    dx.draw_polygon_3d_to_shader_use_vertex_buffer(&red)
        .unwrap();
    area(0, 30);
    dx.draw_polygon_3d_use_vertex_buffer(&library, None, false)
        .unwrap();
    area(0, 20);
    dx.draw_polygon_3d_to_shader_use_vertex_buffer(&red)
        .unwrap();
    area(0, 10);
    draw_box();
    assert_pixels(&screen(&dx), |x, _| match x {
        0..10 => GREEN,
        10..20 => RED,
        20..30 => BLUE,
        30..40 => RED,
        _ => GREEN,
    });
    dx.screen_flip().unwrap();
    assert_eq!(dx.draw_call_count(), 5);
}

#[test]
fn 頂点にない値を読むシェーダーを拒む() {
    let _lock = common::lock();
    let dx = init();
    let buffer = vertex_buffer(&dx, &FULL.map(|point| vertex(point, RED)));
    let indices = dx.create_index_buffer::<u16>(3).unwrap();
    dx.set_index_buffer_data(0, &[0, 1, 2], &indices).unwrap();
    let mismatch = Err(Error::Graphics(GraphicsError::VertexLayoutMismatch));
    for input in [
        "float2 v : TEXCOORD2",
        "float v : BLENDWEIGHT",
        "float3 v : NORMAL1",
    ] {
        let source = format!(
            "float4 main(float3 position : POSITION, {input}) : SV_Position
            {{ return float4(position, v.x); }}"
        );
        dx.set_use_vertex_shader(Some(&vertex_shader(&dx, &source)))
            .unwrap();
        // 失敗した結果を残さず、何度でも同じエラーになる。
        for _ in 0..2 {
            let result = dx.draw_polygon_3d_to_shader_use_vertex_buffer(&buffer);
            assert_eq!(result, mismatch, "{input}");
        }
        let result = dx.draw_polygon_indexed_3d_to_shader_use_vertex_buffer(&buffer, &indices);
        assert_eq!(result, mismatch, "{input}");
    }
    // 頂点の値を使わず、頂点の番号だけを使うシェーダーは、動く。
    let source = "
    struct Output { float4 pos : SV_Position; float4 color : COLOR0; };
    Output main(uint id : SV_VertexID)
    {
        Output output;
        output.pos = float4(id == 1 ? 3.0 : -1.0, id == 2 ? -3.0 : 1.0, 0.5, 1.0);
        output.color = float4(0.0, 1.0, 0.0, 1.0);
        return output;
    }";
    use_shaders(&dx, source, PASS);
    let image = render(&dx, || {
        dx.draw_polygon_3d_to_shader_use_vertex_buffer(&buffer)
    });
    assert_pixels(&image, |_, _| GREEN);
}

#[test]
fn 同じシェーダーで何度も描きシェーダーを替えても描ける() {
    let _lock = common::lock();
    let dx = init();
    let buffer = vertex_buffer(&dx, &FULL.map(|point| vertex(point, RED)));
    let first = vertex_shader(&dx, COLORED);
    // 入力の並びが違うシェーダー。
    let second = vertex_shader(
        &dx,
        "
    struct Output { float4 pos : SV_Position; float4 color : COLOR0; };
    Output main(float4 diffuse : COLOR0, float3 position : POSITION)
    {
        Output output;
        output.pos = float4(position.x / 32.0 - 1.0, 1.0 - position.y / 24.0, 0.5, 1.0);
        output.color = diffuse.gbra;
        return output;
    }",
    );
    for _ in 0..2 {
        for (shader, color) in [(&first, RED), (&second, BLUE)] {
            dx.set_use_vertex_shader(Some(shader)).unwrap();
            for _ in 0..2 {
                let image = render(&dx, || {
                    dx.draw_polygon_3d_to_shader_use_vertex_buffer(&buffer)
                });
                assert_pixels(&image, |_, _| color);
            }
        }
    }
}

/// 機能レベル9向けのシェーダーにも、頂点の値が届く。
#[test]
fn 機能レベル9向けのシェーダーで描く() {
    let _lock = common::lock();
    let dx = init();
    // ピクセルシェーダーは位置を読めないので、色を先に出力して、2つのシェーダーの並びを合わせる。
    let source = COLORED.replace(
        "{ float4 pos : SV_Position; float4 color : COLOR0; }",
        "{ float4 color : COLOR0; float4 pos : SV_Position; }",
    );
    assert_ne!(source, COLORED);
    let code = compile(&source, "vs_4_0_level_9_1");
    let shader = dx.load_vertex_shader_from_mem(&code).unwrap();
    dx.set_use_vertex_shader(Some(&shader)).unwrap();
    let pixel = "float4 main(float4 color : COLOR0) : SV_Target { return color; }";
    let pixel = dx
        .load_pixel_shader_from_mem(&compile(pixel, "ps_4_0_level_9_1"))
        .unwrap();
    dx.set_use_pixel_shader(Some(&pixel)).unwrap();
    let buffer = vertex_buffer(&dx, &FULL.map(|point| vertex(point, RED)));
    let image = render(&dx, || {
        dx.draw_polygon_3d_to_shader_use_vertex_buffer(&buffer)
    });
    assert_pixels(&image, |_, _| RED);
}

#[test]
fn 描けない範囲と設定を拒む() {
    let _lock = common::lock();
    let dx = init();
    let buffer = vertex_buffer(&dx, &varied_vertices());
    let indices = dx.create_index_buffer::<u16>(9).unwrap();
    let list = PrimitiveType::TriangleList;
    let draw = |range: std::ops::Range<usize>| {
        [
            dx.draw_primitive_3d_to_shader_use_vertex_buffer(&buffer, list, range.clone()),
            dx.draw_primitive_indexed_3d_to_shader_use_vertex_buffer(
                &buffer, &indices, list, 0, range,
            ),
        ]
    };
    clear(&dx, BACK);
    for range in [0..12, 9..12, 0..4, 10..10] {
        for result in draw(range) {
            assert_invalid(result, "range");
        }
    }
    for base_vertex in [-1, 9] {
        let result = dx.draw_primitive_indexed_3d_to_shader_use_vertex_buffer(
            &buffer,
            &indices,
            list,
            base_vertex,
            ..,
        );
        assert_invalid(result, "base_vertex");
    }
    let target = dx.make_screen(8, 8, false).unwrap();
    dx.set_use_texture_to_shader(0, Some(&target)).unwrap();
    dx.set_draw_screen(&target).unwrap();
    for result in draw(0..3) {
        assert_eq!(result, Err(GraphicsError::DrawScreenInUse.into()));
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.set_render_target_to_shader(1, Some((&target).into()))
        .unwrap();
    dx.set_use_texture_to_shader(0, None).unwrap();
    for result in draw(0..3) {
        assert_eq!(result, Err(GraphicsError::RenderTargetMismatch.into()));
    }
    dx.set_render_target_to_shader(1, None).unwrap();
    let map = dx.make_shadow_map(8, 8).unwrap();
    dx.shadow_map_draw(&map, || {
        for result in draw(0..3) {
            assert_eq!(result, Err(GraphicsError::ShadowMapDrawing.into()));
        }
        Ok(())
    })
    .unwrap();

    dx.set_use_pixel_shader(None).unwrap();
    for result in draw(0..3) {
        assert_invalid(result, "shader");
    }
    // 描くものがなければ、シェーダーがなくても成功する。
    assert_eq!(draw(3..3), [Ok(()), Ok(())]);
    assert_pixels(&screen(&dx), |_, _| BACK);
}

/// 頂点シェーダーを設定しなければ、ライブラリの3D描画と同じ位置に描く。
#[test]
fn 頂点シェーダーがなければライブラリのものを使う() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_vertex_shader(None).unwrap();
    let world = MatrixD::rotation_y(0.2) * MatrixD::translation(v(2.0, 1.0, 3.0));
    dx.set_transform_to_world(world).unwrap();
    dx.set_camera_position_and_angle(v(3.0, -2.0, 1.0), 0.05, 0.1, 0.2)
        .unwrap();
    let points = [(4.3, 4.2), (50.6, 9.4), (21.2, 40.3)];
    let library = points.map(|(x, y)| Vertex3d {
        position: ortho(x, y, 50.0).to_f32(),
        normal: Vector::new(0.0, 0.0, -1.0),
        uv: (0.0, 0.0),
        diffuse: color(RED),
        specular: color(BLUE),
    });
    let vertices = library.map(|vertex| Vertex3dShader {
        position: vertex.position,
        diffuse: vertex.diffuse,
        ..Default::default()
    });
    let buffer = vertex_buffer(&dx, &vertices);
    let indices = dx.create_index_buffer::<u16>(3).unwrap();
    dx.set_index_buffer_data(0, &[0, 1, 2], &indices).unwrap();
    let draw = || {
        [
            dx.draw_polygon_3d_to_shader_use_vertex_buffer(&buffer),
            dx.draw_polygon_indexed_3d_to_shader_use_vertex_buffer(&buffer, &indices),
        ]
    };
    clear(&dx, BACK);
    assert_eq!(draw(), [Ok(()), Ok(())]);
    let actual = screen(&dx);
    let expected = render(&dx, || dx.draw_polygon_3d(&library, None, false));
    assert!(painted_bounds(&expected, BACK).is_some());
    assert_eq!(actual.pixels, expected.pixels);

    // カメラから見た位置を`f32`で表せないことがあれば、断る。使わない頂点の位置も含む。
    let mut far = vertices.to_vec();
    far.push(Vertex3dShader {
        position: Vector::new(3e38, 0.0, 0.0),
        ..Default::default()
    });
    let far = vertex_buffer(&dx, &far);
    let list = PrimitiveType::TriangleList;
    dx.set_transform_to_world(MatrixD::scaling(v(10.0, 1.0, 1.0)))
        .unwrap();
    let draw = || {
        [
            dx.draw_primitive_3d_to_shader_use_vertex_buffer(&far, list, 0..3),
            dx.draw_primitive_indexed_3d_to_shader_use_vertex_buffer(&far, &indices, list, 0, ..),
        ]
    };
    for result in draw() {
        assert_invalid(result, "vertex_buffer");
    }
    // 利用者の頂点シェーダーでは、調べない。
    use_shaders(&dx, COLORED, PASS);
    assert_eq!(draw(), [Ok(()), Ok(())]);
}
