//! 渡した頂点を、利用者のシェーダーで描く関数の試験。
//!
//! 期待値は、頂点の値、原典の頂点の並び(`DxGraphicsD3D11.cpp`)、Direct3D 11の図形の作り方から決めた。

#![cfg(windows)]

mod common;

use common::{
    assert_pixels,
    constants::float_target,
    graph::{Rgba, alpha_graph, clear, color, opaque_graph, screen},
    scene::{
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
    shader::{compile, pixel_shader, vertex_shader},
};
use dxrust::{
    BillboardStyle,
    BlendMode,
    CmpType,
    ColorU8,
    CoreError,
    Culling,
    DrawScreen,
    Dx,
    Error,
    Float4,
    Graph,
    GraphicsError,
    Mask,
    MaskTransMode,
    MatrixD,
    PrimitiveType,
    Rect,
    Vector,
    VectorD,
    Vertex2d,
    Vertex2dShader,
    Vertex3d,
    Vertex3dShader,
    ZBufferBitDepth,
    testing::{Image, fill_z_buffer, read_back_graph, read_back_graph_surface, read_back_z_buffer},
};

const BACK: Rgba = [9, 8, 7, 255];
const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];
const WHITE: Rgba = [255; 4];

const ALL_TYPES: [PrimitiveType; 6] = [
    PrimitiveType::PointList,
    PrimitiveType::LineList,
    PrimitiveType::LineStrip,
    PrimitiveType::TriangleList,
    PrimitiveType::TriangleStrip,
    PrimitiveType::TriangleFan,
];
const LIST: PrimitiveType = PrimitiveType::TriangleList;
const STRIP: PrimitiveType = PrimitiveType::TriangleStrip;

/// `Vertex2dShader`の頂点を受け取る入力。
const INPUT_2D_SHADER: &str = "
struct Input {
    float4 pos : SV_Position; float4 diffuse : COLOR0; float4 specular : COLOR1;
    float2 uv : TEXCOORD0; float2 sub_uv : TEXCOORD1;
};";
/// `Vertex2d`の頂点と、ライブラリの頂点シェーダーで描く3Dの頂点を受け取る入力。
const INPUT: &str = "
struct Input {
    float4 pos : SV_Position; float4 diffuse : COLOR0; float2 uv : TEXCOORD0; float2 sub_uv : TEXCOORD1;
};";

/// 頂点の色で塗る。後ろの値を省いた入力なので、どの頂点でも使える。
const PASS: &str = "
float4 main(float4 pos : SV_Position, float4 color : COLOR0) : SV_Target { return color; }";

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

type Point = (f32, f32);

/// 1つの描き方で描く関数。
type Draw<'a> = &'a dyn Fn() -> Result<(), Error>;

/// 画面の全体を覆う三角形。
const FULL: [Point; 3] = [(-1.0, -1.0), (200.0, -1.0), (-1.0, 200.0)];

fn vertex_2d((x, y): Point, diffuse: Rgba) -> Vertex2d {
    Vertex2d {
        position: Vector::new(x, y, 0.5),
        rhw: 1.0,
        uv: (0.0, 0.0),
        diffuse: color(diffuse),
    }
}

/// `diffuse`以外にも値を入れて、値の取り違えが分かるようにする。
fn vertex_2d_shader(point: Point, diffuse: Rgba) -> Vertex2dShader {
    let Vertex2d {
        position, diffuse, ..
    } = vertex_2d(point, diffuse);
    Vertex2dShader {
        position,
        rhw: 1.0,
        uv: (0.25, 0.75),
        sub_uv: (0.375, 0.625),
        diffuse,
        specular: ColorU8::new(1, 2, 3, 4),
    }
}

/// `set_ortho_camera`のときに画面の`point`に映る頂点。Z値は0.5になる。
fn vertex_3d((x, y): Point, diffuse: Rgba) -> Vertex3d {
    Vertex3d {
        position: ortho(x.into(), y.into(), 50.0).to_f32(),
        normal: Vector::new(0.0, 0.0, -1.0),
        uv: (0.0, 0.0),
        diffuse: color(diffuse),
        specular: ColorU8::new(1, 2, 3, 4),
    }
}

fn to_shader_vertex(vertex: Vertex3d) -> Vertex3dShader {
    Vertex3dShader {
        position: vertex.position,
        normal: vertex.normal,
        uv: vertex.uv,
        diffuse: vertex.diffuse,
        specular: vertex.specular,
        ..Default::default()
    }
}

fn vertex_3d_shader(point: Point, diffuse: Rgba) -> Vertex3dShader {
    to_shader_vertex(vertex_3d(point, diffuse))
}

/// `COLORED`で、画面の`point`に描く頂点。
fn raw((x, y): Point, diffuse: Rgba) -> Vertex3dShader {
    Vertex3dShader {
        position: Vector::new(x, y, 0.5),
        ..vertex_3d_shader((x, y), diffuse)
    }
}

fn use_pixel(dx: &Dx, source: &str) {
    dx.set_use_pixel_shader(Some(&pixel_shader(dx, source)))
        .unwrap();
}

fn use_vertex(dx: &Dx, source: &str) {
    dx.set_use_vertex_shader(Some(&vertex_shader(dx, source)))
        .unwrap();
}

/// 頂点の色で塗るピクセルシェーダーだけを設定する。
fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    use_pixel(&dx, PASS);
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

/// どの画素も、成分ごとの差が1以下であることを確かめる。
#[track_caller]
fn assert_same(actual: &Image, expected: &Image, label: &str) {
    assert!(painted_bounds(expected, BACK).is_some(), "{label}");
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let (a, b) = (actual.pixel(x, y), expected.pixel(x, y));
            let near = a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1);
            assert!(near, "{label} 画素({x}, {y}) {a:?} {b:?}");
        }
    }
}

/// `points`の多角形の内側だけが`inside`の色になっていることを確かめる。
#[track_caller]
fn assert_polygon(image: &Image, points: &[Point], inside: Rgba) {
    let points: Vec<_> = (points.iter())
        .map(|&(x, y)| (f64::from(x), f64::from(y)))
        .collect();
    assert_pixels(image, |x, y| {
        if in_polygon(&points, x, y) {
            inside
        } else {
            BACK
        }
    });
}

fn read_float(dx: &Dx, target: &Graph, x: i32, y: i32) -> [f32; 4] {
    let image = read_back_graph_surface(dx, target, 0, 0).unwrap();
    let pixel = image.get_pixel_f(x, y).unwrap();
    [pixel.r, pixel.g, pixel.b, pixel.a]
}

#[track_caller]
fn assert_near(actual: [f32; 4], expected: [f64; 4], label: &str) {
    for (a, e) in actual.iter().zip(expected) {
        let error = (f64::from(*a) - e).abs();
        assert!(
            error <= 1e-5 * e.abs().max(1.0),
            "{label} {actual:?} {expected:?}"
        );
    }
}

fn bytes(values: [f64; 4]) -> [f64; 4] {
    values.map(|value| value / 255.0)
}

const SEQUENCE: [u16; 3] = [0, 1, 2];

/// 2Dの頂点のすべての値が、決まった入力でピクセルシェーダーに届くことを確かめる。
#[test]
fn 二次元の頂点のすべての値を渡す() {
    let _lock = common::lock();
    let dx = init();
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    // 2Dの頂点では使わない。使うと、頂点の値を読めず`Error`になる。
    use_vertex(
        &dx,
        "float4 main(float3 p : POSITION, float3 t : TANGENT) : SV_Position { return float4(p + t, 1.0); }",
    );
    let full = FULL.map(|(x, y)| Vertex2dShader {
        position: Vector::new(x, y, 0.25),
        rhw: 0.5,
        uv: (1.5, 2.5),
        sub_uv: (-3.5, 4.5),
        diffuse: ColorU8::new(18, 19, 20, 21),
        specular: ColorU8::new(22, 23, 24, 25),
    });
    let small = full.map(|vertex| Vertex2d {
        position: vertex.position,
        rhw: vertex.rhw,
        uv: vertex.uv,
        diffuse: vertex.diffuse,
    });
    let check = |input: &str, value: &str, expected: [f64; 4], draw: [&dyn Fn(); 2]| {
        use_pixel(
            &dx,
            &format!("{input} float4 main(Input input) : SV_Target {{ return {value}; }}"),
        );
        for (index, draw) in draw.into_iter().enumerate() {
            dx.clear_draw_screen().unwrap();
            draw();
            let actual = read_float(&dx, &target, 10, 20);
            assert_near(actual, expected, &format!("{value} {index}"));
        }
    };
    let position = ("float4(input.pos.xyz, 0)", [10.5, 20.5, 0.25, 0.0]);
    let diffuse = ("input.diffuse", bytes([18.0, 19.0, 20.0, 21.0]));
    let uv = ("float4(input.uv, 0, 0)", [1.5, 2.5, 0.0, 0.0]);
    let specular = ("input.specular", bytes([22.0, 23.0, 24.0, 25.0]));
    let sub_uv = "float4(input.sub_uv, 0, 0)";
    for (value, expected) in [
        position,
        diffuse,
        specular,
        uv,
        (sub_uv, [-3.5, 4.5, 0.0, 0.0]),
    ] {
        check(
            INPUT_2D_SHADER,
            value,
            expected,
            [&|| dx.draw_polygon_2d_to_shader(&full).unwrap(), &|| {
                dx.draw_polygon_indexed_2d_to_shader(&full, &SEQUENCE)
                    .unwrap();
            }],
        );
    }
    for (value, expected) in [position, diffuse, uv, (sub_uv, [0.0; 4])] {
        check(
            INPUT,
            value,
            expected,
            [&|| dx.draw_polygon_2d_to_shader(&small).unwrap(), &|| {
                dx.draw_polygon_indexed_2d_to_shader(&small, &SEQUENCE)
                    .unwrap();
            }],
        );
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

/// 3Dの頂点のすべての値が、変換されずに、利用者の頂点シェーダーに届くことを確かめる。
#[test]
fn 三次元の頂点のすべての値を利用者の頂点シェーダーに渡す() {
    let _lock = common::lock();
    let dx = init();
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    // 行列を設定しても、頂点の値は変わらない。
    dx.set_transform_to_world(MatrixD::translation(v(1.0, 2.0, 3.0)))
        .unwrap();
    use_pixel(
        &dx,
        "float4 main(float4 pos : SV_Position, float4 value : TEXCOORD0) : SV_Target { return value; }",
    );
    // 位置は、頂点の番号から決める。どの頂点も同じ値なので、画面のどこでも値を読める。
    let shader = |input: &str, value: &str| {
        format!(
            "struct Output {{ float4 pos : SV_Position; float4 value : TEXCOORD0; }};
            Output main({input}, uint id : SV_VertexID)
            {{
                Output output;
                output.pos = float4(id == 1 ? 3.0 : -1.0, id == 2 ? -3.0 : 1.0, 0.5, 1.0);
                output.value = {value};
                return output;
            }}"
        )
    };
    let full = [Vertex3dShader {
        position: Vector::new(-1.5, 2.5, 1000.25),
        sub_position: Float4::new(1.0, 2.0, 3.0, 4.0),
        normal: Vector::new(5.0, 6.0, 7.0),
        tangent: Vector::new(8.0, 9.0, 10.0),
        binormal: Vector::new(11.0, 12.0, 13.0),
        uv: (14.0, 15.0),
        sub_uv: (16.0, 17.0),
        diffuse: ColorU8::new(18, 19, 20, 21),
        specular: ColorU8::new(22, 23, 24, 25),
    }; 3];
    let small = full.map(|vertex| Vertex3d {
        position: vertex.position,
        normal: vertex.normal,
        uv: vertex.uv,
        diffuse: vertex.diffuse,
        specular: vertex.specular,
    });
    // 4番目がない値は、Direct3D 11の規則で、4番目が1になる。最後は、`Vertex3d`の頂点での値。
    for (input, value, expected, small_expected) in [
        (
            "float3 v : POSITION0",
            "float4(v, 0)",
            [-1.5, 2.5, 1000.25, 0.0],
            Some([-1.5, 2.5, 1000.25, 0.0]),
        ),
        ("float4 v : POSITION1", "v", [1.0, 2.0, 3.0, 4.0], None),
        (
            "float3 v : NORMAL0",
            "float4(v, 0)",
            [5.0, 6.0, 7.0, 0.0],
            Some([5.0, 6.0, 7.0, 0.0]),
        ),
        (
            "float3 v : TANGENT0",
            "float4(v, 0)",
            [8.0, 9.0, 10.0, 0.0],
            None,
        ),
        (
            "float3 v : BINORMAL0",
            "float4(v, 0)",
            [11.0, 12.0, 13.0, 0.0],
            None,
        ),
        (
            "float2 v : TEXCOORD0",
            "float4(v, 0, 0)",
            [14.0, 15.0, 0.0, 0.0],
            Some([14.0, 15.0, 0.0, 0.0]),
        ),
        (
            "float2 v : TEXCOORD1",
            "float4(v, 0, 0)",
            [16.0, 17.0, 0.0, 0.0],
            Some([0.0; 4]),
        ),
        (
            "float4 v : COLOR0",
            "v",
            bytes([18.0, 19.0, 20.0, 21.0]),
            Some(bytes([18.0, 19.0, 20.0, 21.0])),
        ),
        (
            "float4 v : COLOR1",
            "v",
            bytes([22.0, 23.0, 24.0, 25.0]),
            Some(bytes([22.0, 23.0, 24.0, 25.0])),
        ),
    ] {
        use_vertex(&dx, &shader(input, value));
        dx.clear_draw_screen().unwrap();
        dx.draw_polygon_3d_to_shader(&full).unwrap();
        assert_near(read_float(&dx, &target, 10, 20), expected, input);
        dx.clear_draw_screen().unwrap();
        dx.draw_polygon_indexed_3d_to_shader(&full, &SEQUENCE)
            .unwrap();
        assert_near(read_float(&dx, &target, 10, 20), expected, input);

        dx.clear_draw_screen().unwrap();
        for result in [
            dx.draw_polygon_3d_to_shader(&small),
            dx.draw_polygon_indexed_3d_to_shader(&small, &SEQUENCE),
        ] {
            match small_expected {
                Some(expected) => {
                    result.unwrap();
                    let label = format!("Vertex3d {input}");
                    assert_near(read_float(&dx, &target, 10, 20), expected, &label);
                }
                None => assert_eq!(
                    result,
                    Err(GraphicsError::VertexLayoutMismatch.into()),
                    "{input}"
                ),
            }
        }
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

const POINTS: [Point; 9] = [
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

/// `i`番目の頂点の色。
fn varied(i: usize) -> Rgba {
    let step = i as u8 * 20;
    [255 - step, 60 + step, step, 255]
}

fn varied_vertices<V>(vertex: impl Fn(Point, Rgba) -> V) -> Vec<V> {
    (POINTS.iter().enumerate())
        .map(|(i, &point)| vertex(point, varied(i)))
        .collect()
}

const NUMBERS: [u16; 6] = [0, 3, 1, 6, 5, 2];

/// ライブラリの2D描画で、同じ図形を描いた画面と比べる。
#[test]
fn 二次元のすべての種類の図形を描く() {
    let _lock = common::lock();
    let dx = init();
    let small = varied_vertices(vertex_2d);
    let full = varied_vertices(vertex_2d_shader);
    let large = NUMBERS.map(u32::from);
    dx.set_transform_to_2d(MatrixD::rotation_z(0.05) * MatrixD::translation(v(1.3, -1.2, 0.0)))
        .unwrap();
    for primitive_type in ALL_TYPES {
        // 新しい描画を先に描き、ほかの描画が残した設定に頼っていないことを確かめる。
        let actual = [
            render(&dx, || {
                dx.draw_primitive_2d_to_shader(&small[..6], primitive_type)
            }),
            render(&dx, || {
                dx.draw_primitive_2d_to_shader(&full[..6], primitive_type)
            }),
        ];
        let expected = render(&dx, || {
            dx.draw_primitive_2d(&small[..6], primitive_type, None, false)
        });
        for (index, actual) in actual.iter().enumerate() {
            assert_same(actual, &expected, &format!("{primitive_type:?} {index}"));
        }
        let actual = [
            render(&dx, || {
                dx.draw_primitive_indexed_2d_to_shader(&small, &NUMBERS, primitive_type)
            }),
            render(&dx, || {
                dx.draw_primitive_indexed_2d_to_shader(&full, &NUMBERS, primitive_type)
            }),
            render(&dx, || {
                dx.draw_primitive_indexed_2d_to_shader(&small, &large, primitive_type)
            }),
            render(&dx, || {
                dx.draw_primitive_indexed_2d_to_shader(&full, &large, primitive_type)
            }),
        ];
        let expected = render(&dx, || {
            dx.draw_primitive_indexed_2d(&small, &NUMBERS, primitive_type, None, false)
        });
        for (index, actual) in actual.iter().enumerate() {
            assert_same(
                actual,
                &expected,
                &format!("番号 {primitive_type:?} {index}"),
            );
        }
    }
}

/// 頂点シェーダーを設定しなければ、ライブラリの3D描画と同じ位置に描く。
#[test]
fn 三次元のすべての種類の図形をライブラリの頂点シェーダーで描く() {
    let _lock = common::lock();
    let dx = init();
    let world = MatrixD::rotation_y(0.2) * MatrixD::translation(v(2.0, 1.0, 3.0));
    let move_camera = |perspective: bool| {
        if perspective {
            // 奥行きが50の面で、平行投影と近い大きさになる。
            set_perspective_camera(&dx, 1.0, 200.0);
            dx.setup_camera_perspective(0.9).unwrap();
        } else {
            set_ortho_camera(&dx);
        }
        dx.set_camera_position_and_angle(v(3.0, -2.0, 1.0), 0.05, 0.1, 0.2)
            .unwrap();
        dx.set_transform_to_world(world).unwrap();
    };
    let small = varied_vertices(vertex_3d);
    let full = varied_vertices(vertex_3d_shader);
    let large = NUMBERS.map(u32::from);
    for perspective in [false, true] {
        move_camera(perspective);
        for primitive_type in ALL_TYPES {
            let actual = [
                render(&dx, || {
                    dx.draw_primitive_3d_to_shader(&small[..6], primitive_type)
                }),
                render(&dx, || {
                    dx.draw_primitive_3d_to_shader(&full[..6], primitive_type)
                }),
            ];
            let expected = render(&dx, || {
                dx.draw_primitive_3d(&small[..6], primitive_type, None, false)
            });
            for (index, actual) in actual.iter().enumerate() {
                let label = format!("{perspective} {primitive_type:?} {index}");
                assert_same(actual, &expected, &label);
            }
            let actual = [
                render(&dx, || {
                    dx.draw_primitive_indexed_3d_to_shader(&small, &NUMBERS, primitive_type)
                }),
                render(&dx, || {
                    dx.draw_primitive_indexed_3d_to_shader(&full, &NUMBERS, primitive_type)
                }),
                render(&dx, || {
                    dx.draw_primitive_indexed_3d_to_shader(&small, &large, primitive_type)
                }),
                render(&dx, || {
                    dx.draw_primitive_indexed_3d_to_shader(&full, &large, primitive_type)
                }),
            ];
            let expected = render(&dx, || {
                dx.draw_primitive_indexed_3d(&small, &NUMBERS, primitive_type, None, false)
            });
            for (index, actual) in actual.iter().enumerate() {
                let label = format!("番号 {perspective} {primitive_type:?} {index}");
                assert_same(actual, &expected, &label);
            }
        }
    }
}

/// `polygon`の関数は、3つの頂点ごとに三角形を描く。
#[test]
fn 三角形を描く() {
    let _lock = common::lock();
    let dx = init();
    let (first, second): ([Point; 3], [Point; 3]) = (
        [(3.2, 3.3), (30.4, 3.3), (3.2, 40.7)],
        [(60.6, 3.3), (60.6, 40.7), (33.2, 40.7)],
    );
    let inside = |points: [Point; 3], x, y| {
        in_polygon(&points.map(|(x, y)| (f64::from(x), f64::from(y))), x, y)
    };
    fn make<V>(first: [Point; 3], second: [Point; 3], vertex: fn(Point, Rgba) -> V) -> Vec<V> {
        let first = first.map(|point| vertex(point, RED));
        let second = second.map(|point| vertex(point, GREEN));
        first.into_iter().chain(second).collect()
    }
    let small_2d = make(first, second, vertex_2d);
    let full_2d = make(first, second, vertex_2d_shader);
    let small_3d = make(first, second, vertex_3d);
    let full_3d = make(first, second, vertex_3d_shader);
    let draws: [Draw; 4] = [
        &|| dx.draw_polygon_2d_to_shader(&small_2d),
        &|| dx.draw_polygon_2d_to_shader(&full_2d),
        &|| dx.draw_polygon_3d_to_shader(&small_3d),
        &|| dx.draw_polygon_3d_to_shader(&full_3d),
    ];
    for draw in draws {
        assert_pixels(&render(&dx, draw), |x, y| {
            if inside(first, x, y) {
                RED
            } else if inside(second, x, y) {
                GREEN
            } else {
                BACK
            }
        });
    }
    let (numbers, large) = ([4_u16, 5, 3], [4_u32, 5, 3]);
    let draws: [Draw; 6] = [
        &|| dx.draw_polygon_indexed_2d_to_shader(&small_2d, &numbers),
        &|| dx.draw_polygon_indexed_2d_to_shader(&full_2d, &large),
        &|| dx.draw_polygon_indexed_3d_to_shader(&small_3d, &numbers),
        &|| dx.draw_polygon_indexed_3d_to_shader(&full_3d, &large),
        &|| dx.draw_polygon_indexed_3d_to_shader(&small_3d, &large),
        &|| dx.draw_polygon_indexed_3d_to_shader(&full_3d, &numbers),
    ];
    for draw in draws {
        assert_polygon(&render(&dx, draw), &second, GREEN);
    }
}

/// 続けて描く図形は、番号の型の最大の値で切れる。
#[test]
fn 最大の番号で続けて描く図形を切る() {
    let _lock = common::lock();
    let dx = init();
    let corners = |left, right| [(left, 5.3), (left, 40.6), (right, 5.3), (right, 40.6)];
    let points = [corners(3.2, 25.4), corners(35.2, 60.4)].concat();
    let vertices_2d: Vec<_> = points.iter().map(|&point| vertex_2d(point, RED)).collect();
    let vertices_3d: Vec<_> = points.iter().map(|&point| vertex_3d(point, RED)).collect();
    let small = [0, 1, 2, 3, u16::MAX, 4, 5, 6, 7];
    let large = [0, 1, 2, 3, u32::MAX, 4, 5, 6, 7];
    let draws: [&dyn Fn(PrimitiveType) -> Result<(), Error>; 4] = [
        &|kind| dx.draw_primitive_indexed_2d_to_shader(&vertices_2d, &small, kind),
        &|kind| dx.draw_primitive_indexed_2d_to_shader(&vertices_2d, &large, kind),
        &|kind| dx.draw_primitive_indexed_3d_to_shader(&vertices_3d, &small, kind),
        &|kind| dx.draw_primitive_indexed_3d_to_shader(&vertices_3d, &large, kind),
    ];
    for draw in draws {
        assert_pixels(&render(&dx, || draw(STRIP)), |x, y| {
            let is_in = (3..25).contains(&x) || (35..60).contains(&x);
            if is_in && (5..41).contains(&y) {
                RED
            } else {
                BACK
            }
        });
        // 線も切れ、2つの四角形の間には描かない。
        let image = render(&dx, || draw(PrimitiveType::LineStrip));
        for y in 0..HEIGHT {
            for x in 27..34 {
                assert_eq!(image.pixel(x, y), BACK, "({x}, {y})");
            }
        }
        assert!(painted_bounds(&image, BACK).unwrap().right > 58);
    }

    // `u32`の番号では、65535は普通の番号である。頂点が足りなければ、続けて描く図形でも断る。
    let error = dx.draw_primitive_indexed_3d_to_shader(&vertices_3d, &[0, 1, 2, 65535_u32], STRIP);
    assert_invalid(error, "indices");
    // 続けて描かない図形では、最大の値も普通の番号である。
    for primitive_type in [
        PrimitiveType::PointList,
        PrimitiveType::LineList,
        PrimitiveType::TriangleList,
        PrimitiveType::TriangleFan,
    ] {
        let numbers = [0, 1, 2, 3, 4, u16::MAX];
        let error = dx.draw_primitive_indexed_3d_to_shader(&vertices_3d, &numbers, primitive_type);
        assert_invalid(error, "indices");
        let numbers = [0, 1, 2, 3, 4, u32::MAX];
        let error = dx.draw_primitive_indexed_2d_to_shader(&vertices_2d, &numbers, primitive_type);
        assert_invalid(error, "indices");
    }
    // 切る番号だけなら、何も描かない。
    let image = render(&dx, || {
        dx.draw_primitive_indexed_3d_to_shader(&vertices_3d, &[u16::MAX; 3], STRIP)
    });
    assert_pixels(&image, |_, _| BACK);
}

/// 16ビットの番号の最大の値と、それを超える番号の前後で、正しい頂点を描く。
#[test]
fn 多くの頂点を描く() {
    let _lock = common::lock();
    let dx = init();
    let points: [Point; 4] = [(3.2, 5.3), (3.2, 40.6), (60.4, 5.3), (60.4, 40.6)];
    let corners = [points[0], points[1], points[3], points[2]];
    // 最後の4つだけが、色のある四角形になる。
    let make = |num: usize| -> Vec<Vertex3d> {
        let hidden = vec![vertex_3d((-5.0, -5.0), BLUE); num - 4];
        let shown = points.map(|point| vertex_3d(point, RED));
        hidden.into_iter().chain(shown).collect()
    };
    for num in [65535, 65536, 65537, 65540, 70001] {
        let vertices = make(num);
        let first = num as u32 - 4;
        let numbers = [first, first + 1, first + 2, first + 3];
        for (primitive_type, numbers) in [
            (STRIP, numbers.to_vec()),
            // 切る番号の前後の両方を描く。
            (STRIP, [&numbers[..3], &[u32::MAX], &numbers[1..]].concat()),
            (LIST, [0, 1, 2, 2, 1, 3].map(|i| numbers[i]).to_vec()),
            (
                PrimitiveType::TriangleFan,
                [0, 1, 3, 2].map(|i| numbers[i]).to_vec(),
            ),
        ] {
            let image = render(&dx, || {
                dx.draw_primitive_indexed_3d_to_shader(&vertices, &numbers, primitive_type)
            });
            assert_polygon(&image, &corners, RED);
            // 1つでも頂点の数以上の番号があれば、断る。
            let mut bad = numbers.clone();
            bad[1] = num as u32;
            let error = dx.draw_primitive_indexed_3d_to_shader(&vertices, &bad, primitive_type);
            assert_invalid(error, "indices");
        }
        if num == 65536 {
            // `u16`の番号の最大の値は、続けて描かない図形では、最後の頂点を指す。
            let numbers = [65532, 65533, 65534, 65534, 65533, u16::MAX];
            let image = render(&dx, || {
                dx.draw_polygon_indexed_3d_to_shader(&vertices, &numbers)
            });
            assert_polygon(&image, &corners, RED);
        }
        if num == 65540 {
            // 頂点が65536個以上でも、`u16`の番号の最大の値で図形が切れる。
            let mut vertices = vertices.clone();
            let shown = [(3.2, 5.3), (3.2, 40.6), (25.4, 5.3), (25.4, 40.6)];
            let next = [(35.2, 5.3), (35.2, 40.6), (60.4, 5.3), (60.4, 40.6)];
            for (vertex, point) in vertices.iter_mut().zip([shown, next].concat()) {
                *vertex = vertex_3d(point, RED);
            }
            let numbers = [0, 1, 2, 3, u16::MAX, 4, 5, 6, 7];
            let image = render(&dx, || {
                dx.draw_primitive_indexed_3d_to_shader(&vertices, &numbers, STRIP)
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
        // 番号を使わない図形も、最後の頂点まで描く。
        let image = render(&dx, || dx.draw_primitive_3d_to_shader(&vertices, STRIP));
        // 隠した頂点から最初の角への三角形が、左上に描かれる。右下の角の近くは、最後の三角形だけが描く。
        assert_eq!(image.pixel(59, 39), RED, "{num}");
    }
    // 2Dの頂点でも同じ。扇は、三角形ごとの番号に直して描く。
    let mut fan = vec![vertex_2d(points[0], RED)];
    fan.extend(vec![vertex_2d(points[1], RED); 69_998]);
    fan.extend([points[3], points[2]].map(|point| vertex_2d(point, RED)));
    let image = render(&dx, || {
        dx.draw_primitive_2d_to_shader(&fan, PrimitiveType::TriangleFan)
    });
    assert_polygon(&image, &corners, RED);
    // 大きな描画の後で、小さな描画をしても、前の内容は残らない。
    let small: [Point; 3] = [(10.3, 10.3), (30.4, 10.3), (10.3, 30.8)];
    let image = render(&dx, || {
        dx.draw_polygon_2d_to_shader(&small.map(|point| vertex_2d(point, GREEN)))
    });
    assert_polygon(&image, &small, GREEN);
}

/// 画面と大きさの違う画像でも、描く位置は、描画先の大きさから決まる。
#[test]
fn 画面と大きさの違う画像に描く() {
    let _lock = common::lock();
    let dx = init();
    let target = dx.make_screen(16, 8, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    // 縦の8が、画像の高さの全体に映る。
    set_ortho_camera(&dx);
    dx.setup_camera_ortho(8.0).unwrap();
    let points: [Point; 4] = [(3.0, 2.0), (11.0, 2.0), (3.0, 7.0), (11.0, 7.0)];
    let vertices_2d = points.map(|point| vertex_2d(point, RED));
    let vertices_3d = points.map(|(x, y)| Vertex3d {
        position: Vector::new(x - 8.0, 4.0 - y, 50.0),
        ..vertex_3d((x, y), RED)
    });
    let draws: [Draw; 2] = [
        &|| dx.draw_primitive_2d_to_shader(&vertices_2d, STRIP),
        &|| dx.draw_primitive_3d_to_shader(&vertices_3d, STRIP),
    ];
    for draw in draws {
        clear(&dx, BACK);
        draw().unwrap();
        assert_pixels(&read_back_graph(&dx, &target, 0).unwrap(), |x, y| {
            if (3..11).contains(&x) && (2..7).contains(&y) {
                RED
            } else {
                BACK
            }
        });
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

#[test]
fn 続けて描いた図形はどれも残る() {
    let _lock = common::lock();
    let dx = init();
    dx.screen_flip().unwrap();
    clear(&dx, BACK);
    let area = |right| dx.set_draw_area(Rect::new(0, 0, right, HEIGHT as i32));
    let library = FULL.map(|point| vertex_2d(point, BLUE));
    area(50);
    dx.draw_polygon_2d_to_shader(&FULL.map(|point| vertex_2d(point, RED)))
        .unwrap();
    area(40);
    dx.draw_polygon_2d(&library, None, false).unwrap();
    area(30);
    dx.draw_polygon_indexed_3d_to_shader(&FULL.map(|point| vertex_3d(point, GREEN)), &SEQUENCE)
        .unwrap();
    area(20);
    dx.draw_polygon_3d_to_shader(&FULL.map(|point| vertex_3d_shader(point, WHITE)))
        .unwrap();
    area(10);
    dx.draw_polygon_2d(&library, None, false).unwrap();
    assert_pixels(&screen(&dx), |x, _| match x {
        0..10 => BLUE,
        10..20 => WHITE,
        20..30 => GREEN,
        30..40 => BLUE,
        40..50 => RED,
        _ => BACK,
    });
    dx.screen_flip().unwrap();
    assert_eq!(dx.draw_call_count(), 5);
}

/// 左端の奥行きが1、右端の奥行きが4の四角形を、遠近に合わせて補間する。
#[test]
fn 二次元の頂点の奥行きに合わせて補間する() {
    let _lock = common::lock();
    let dx = init();
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    use_pixel(
        &dx,
        &format!(
            "{INPUT} float4 main(Input input) : SV_Target {{ return float4(input.uv, input.pos.z, 0); }}"
        ),
    );
    let (w, h) = (WIDTH as f32, HEIGHT as f32);
    let corner = |x: f32, y: f32| Vertex2d {
        position: Vector::new(x * w, y * h, x),
        rhw: 1.0 - 0.75 * x,
        uv: (x, y),
        diffuse: color(WHITE),
    };
    let vertices = [
        corner(0.0, 0.0),
        corner(1.0, 0.0),
        corner(0.0, 1.0),
        corner(1.0, 1.0),
    ];
    dx.draw_primitive_2d_to_shader(&vertices, STRIP).unwrap();
    for x in [0, 20, 40, 63] {
        let s = (f64::from(x) + 0.5) / f64::from(w);
        let rhw = 1.0 - 0.75 * s;
        let ratio = s * 0.25 / rhw;
        let actual = read_float(&dx, &target, x, 10);
        // Z値は、画面の上でまっすぐ変わる。
        for (a, e) in [(actual[0], ratio), (actual[2], s)] {
            assert!((f64::from(a) - e).abs() < 1e-4, "{x} {actual:?} {e}");
        }
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

/// ピクセルシェーダーが読む`SV_Position`の4番目は、視点からの奥行き(`rhw`の逆数)になる。
///
/// Direct3D 11の仕様では、クリップ座標のWになる。Wineは、この逆数を渡すので失敗する。
#[test]
fn 画素の位置から奥行きを読める() {
    let _lock = common::lock();
    let dx = init();
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    use_pixel(
        &dx,
        "float4 main(float4 pos : SV_Position) : SV_Target { return pos; }",
    );
    let vertices = FULL.map(|point| Vertex2d {
        rhw: 0.5,
        ..vertex_2d(point, WHITE)
    });
    dx.draw_polygon_2d_to_shader(&vertices).unwrap();
    let actual = read_float(&dx, &target, 10, 20);
    assert_near(actual, [10.5, 20.5, 0.5, 2.0], "SV_Position");
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

/// 3Dの頂点の画像の座標と色も、遠近に合わせて補間し、2組の画像の座標を渡す。
#[test]
fn ライブラリの頂点シェーダーで画像の座標を渡す() {
    let _lock = common::lock();
    let dx = init();
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    set_perspective_camera(&dx, 0.5, 10.0);
    use_pixel(
        &dx,
        &format!(
            "{INPUT} float4 main(Input input) : SV_Target {{ return float4(input.uv, input.sub_uv); }}"
        ),
    );
    // 左端の奥行きが1、右端の奥行きが4で、画面のちょうど全体に映る四角形。
    let corner = |x: f32, y: f32| {
        let z = 1.0 + 3.0 * x;
        Vertex3dShader {
            position: Vector::new(
                (x * 64.0 - 32.0) / 24.0 * z,
                (24.0 - y * 48.0) / 24.0 * z,
                z,
            ),
            uv: (x, y),
            sub_uv: (2.0 - x, 3.0),
            diffuse: color(WHITE),
            ..Default::default()
        }
    };
    let vertices = [
        corner(0.0, 0.0),
        corner(1.0, 0.0),
        corner(0.0, 1.0),
        corner(1.0, 1.0),
    ];
    dx.draw_primitive_3d_to_shader(&vertices, STRIP).unwrap();
    for x in [0, 20, 40, 63] {
        let s = (f64::from(x) + 0.5) / 64.0;
        let ratio = s * 0.25 / (1.0 - 0.75 * s);
        let actual = read_float(&dx, &target, x, 10);
        for (a, e) in [
            (actual[0], ratio),
            (actual[2], 2.0 - ratio),
            (actual[3], 3.0),
        ] {
            assert!((f64::from(a) - e).abs() < 1e-4, "{x} {actual:?} {e}");
        }
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

/// 2D描画と3D描画は、それぞれのZバッファの設定に従い、頂点のZ値を書き込む。
#[test]
fn zバッファの設定に従う() {
    let _lock = common::lock();
    for reversed in [false, true] {
        let dx = builder()
            .z_buffer_bit_depth(ZBufferBitDepth::Bit32)
            .use_reversed_z(reversed)
            .init()
            .unwrap();
        set_ortho_camera(&dx);
        use_pixel(&dx, PASS);
        let depth_at = |x: u32, y: u32| {
            let bits = read_back_z_buffer(&dx).unwrap().unwrap()[(y * WIDTH + x) as usize];
            let depth = f32::from_bits(bits);
            if reversed { 1.0 - depth } else { depth }
        };
        // 頂点のZ値は、2Dでは0.25、3Dでは0.75。Zバッファの左半分は0.125、右半分は0.875。
        let vertices_2d = FULL.map(|(x, y)| Vertex2d {
            position: Vector::new(x, y, 0.25),
            ..vertex_2d((x, y), RED)
        });
        let vertices_3d = FULL.map(|(x, y)| Vertex3d {
            position: ortho(x.into(), y.into(), 75.0).to_f32(),
            ..vertex_3d((x, y), GREEN)
        });
        let half = WIDTH as i32 / 2;
        let height = HEIGHT as i32;
        let fill = || {
            clear(&dx, BACK);
            fill_z_buffer(&dx, Rect::new(0, 0, half, height), 0.125).unwrap();
            fill_z_buffer(&dx, Rect::new(half, 0, half * 2, height), 0.875).unwrap();
        };
        let set = |use_2d: bool, use_3d: bool| {
            dx.set_use_z_buffer_flag(use_2d);
            dx.set_write_z_buffer_flag(use_2d);
            dx.set_use_z_buffer_3d(use_3d);
            dx.set_write_z_buffer_3d(use_3d);
        };
        // 2D描画と3D描画の両方の設定を変えてから、3D描画だけを変える。
        let compare = |cmp_2d: CmpType, cmp_3d: CmpType| {
            dx.set_z_buffer_cmp_type(cmp_2d);
            dx.set_z_buffer_cmp_type_3d(cmp_3d);
        };
        let draws: [(bool, Rgba, f32, &dyn Fn()); 2] = [
            (false, RED, 0.25, &|| {
                dx.draw_polygon_2d_to_shader(&vertices_2d).unwrap();
            }),
            (true, GREEN, 0.75, &|| {
                dx.draw_polygon_3d_to_shader(&vertices_3d).unwrap();
            }),
        ];
        for (three_d, color, z, draw) in draws {
            // もう一方の設定だけがあっても、Zバッファを使わない。
            set(three_d, !three_d);
            let (own, other) = (CmpType::LessEqual, CmpType::Greater);
            if three_d {
                compare(other, own);
            } else {
                compare(own, other);
            }
            fill();
            draw();
            assert_pixels(&screen(&dx), |_, _| color);
            assert_eq!([depth_at(5, 5), depth_at(60, 5)], [0.125, 0.875]);

            set(!three_d, three_d);
            fill();
            draw();
            assert_pixels(
                &screen(&dx),
                |x, _| if x < WIDTH / 2 { BACK } else { color },
            );
            assert_eq!(depth_at(5, 5), 0.125, "{reversed} {three_d}");
            assert!((depth_at(60, 5) - z).abs() < 1e-6, "{reversed} {three_d}");

            if three_d {
                compare(own, other);
            } else {
                compare(other, own);
            }
            fill();
            draw();
            assert_pixels(
                &screen(&dx),
                |x, _| if x < WIDTH / 2 { color } else { BACK },
            );
        }
        dx.end().unwrap();
    }
}

#[test]
fn 描画の設定に従う() {
    let _lock = common::lock();
    let dx = init();
    let solid = [200, 100, 50, 51];
    let vertices_2d = FULL.map(|point| vertex_2d_shader(point, solid));
    let vertices_3d = FULL.map(|point| vertex_3d_shader(point, solid));
    let draws: [Draw; 2] = [&|| dx.draw_polygon_2d_to_shader(&vertices_2d), &|| {
        dx.draw_polygon_3d_to_shader(&vertices_3d)
    }];
    for draw in draws {
        // 輝度や足す色を使うかは、シェーダーが決める。
        dx.set_draw_bright(0, 0, 0);
        assert_pixels(&render(&dx, draw), |_, _| solid);
        dx.set_draw_bright(255, 255, 255);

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
        // アルファの51は、0.2倍に当たる。
        let expected = [9 + 40, 8 + 20, 7 + 10];
        let pixel = render(&dx, draw).pixel(30, 20);
        let near = pixel.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(near, "{pixel:?}");
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
    }
}

/// マスク画面のある画素には、どの関数も描かない。
#[test]
fn マスクが働く() {
    let _lock = common::lock();
    let dx = init();
    let vertices_2d = FULL.map(|point| vertex_2d(point, RED));
    let vertices_3d = FULL.map(|point| vertex_3d(point, RED));
    let graph = opaque_graph(&dx, 1, &[RED]);
    let style = BillboardStyle {
        size: 200.0,
        ..Default::default()
    };
    dx.create_mask_screen().unwrap();
    let shape = |x: u32, y: u32| (x / 5 + y / 3).is_multiple_of(2);
    let data: Vec<u8> = (0..WIDTH * HEIGHT)
        .map(|i| u8::from(!shape(i % WIDTH, i / WIDTH)) * 255)
        .collect();
    let mask = Mask::from_data(WIDTH, HEIGHT, data).unwrap();
    dx.draw_mask(0, 0, &mask, MaskTransMode::None).unwrap();
    let draws: [Draw; 3] = [
        &|| dx.draw_polygon_2d_to_shader(&vertices_2d),
        &|| dx.draw_polygon_3d_to_shader(&vertices_3d),
        &|| {
            use_pixel(
                &dx,
                "float4 main(float4 pos : SV_Position) : SV_Target { return float4(1, 0, 0, 1); }",
            );
            dx.draw_billboard_3d_to_shader(Vector::new(0.0, 0.0, 50.0), &style, &graph)
        },
    ];
    for draw in draws {
        assert_pixels(
            &render(&dx, draw),
            |x, y| {
                if shape(x, y) { RED } else { BACK }
            },
        );
    }
}

/// 頂点ごとの入力を受け取り、三角形を右に10画素ずらす、ジオメトリシェーダー。
fn shifting_geometry(input: &str) -> String {
    format!(
        "{input}
        [maxvertexcount(3)]
        void main(triangle Input input[3], inout TriangleStream<Input> stream)
        {{
            for (int i = 0; i < 3; i++) {{
                Input output = input[i];
                output.pos.x += 10.0 / 32.0 * output.pos.w;
                output.diffuse = output.diffuse.bgra;
                stream.Append(output);
            }}
        }}"
    )
}

/// 2D描画でも、索引の有無によらず、設定したジオメトリシェーダーを使う。
#[test]
fn ジオメトリシェーダーを使う() {
    let _lock = common::lock();
    let dx = init();
    let points: [Point; 3] = [(3.2, 3.3), (40.4, 3.3), (3.2, 40.7)];
    let moved = points.map(|(x, y)| (x + 10.0, y));
    let vertices_2d = points.map(|point| vertex_2d(point, RED));
    let full_2d = points.map(|point| vertex_2d_shader(point, RED));
    let vertices_3d = points.map(|point| vertex_3d(point, RED));
    let set = |input: &str| {
        let code = compile(&shifting_geometry(input), "gs_4_0");
        let shader = dx.load_geometry_shader_from_mem(&code).unwrap();
        dx.set_use_geometry_shader(Some(&shader)).unwrap();
    };
    let draws: [(&str, Draw); 6] = [
        (INPUT, &|| dx.draw_polygon_2d_to_shader(&vertices_2d)),
        (INPUT, &|| {
            dx.draw_polygon_indexed_2d_to_shader(&vertices_2d, &SEQUENCE)
        }),
        (INPUT_2D_SHADER, &|| dx.draw_polygon_2d_to_shader(&full_2d)),
        (INPUT_2D_SHADER, &|| {
            dx.draw_polygon_indexed_2d_to_shader(&full_2d, &SEQUENCE)
        }),
        (INPUT, &|| dx.draw_polygon_3d_to_shader(&vertices_3d)),
        (INPUT, &|| {
            dx.draw_polygon_indexed_3d_to_shader(&vertices_3d, &SEQUENCE)
        }),
    ];
    for (input, draw) in draws {
        set(input);
        assert_polygon(&render(&dx, draw), &moved, BLUE);
        dx.set_use_geometry_shader(None).unwrap();
        assert_polygon(&render(&dx, draw), &points, RED);
    }
}

/// 頂点シェーダーの設定を替えると、次の描画から変わる。2D描画では使わない。
#[test]
fn 利用者とライブラリの頂点シェーダーを切り替える() {
    let _lock = common::lock();
    let dx = init();
    let points: [Point; 3] = [(3.2, 3.3), (40.4, 3.3), (3.2, 40.7)];
    let vertices_2d = points.map(|point| vertex_2d(point, GREEN));
    let vertices_3d = points.map(|point| vertex_3d_shader(point, RED));
    let vertices_raw = points.map(|point| raw(point, BLUE));
    for _ in 0..2 {
        use_vertex(&dx, COLORED);
        let image = render(&dx, || dx.draw_polygon_3d_to_shader(&vertices_raw));
        assert_polygon(&image, &points, BLUE);
        let image = render(&dx, || dx.draw_polygon_2d_to_shader(&vertices_2d));
        assert_polygon(&image, &points, GREEN);
        dx.set_use_vertex_shader(None).unwrap();
        let image = render(&dx, || dx.draw_polygon_3d_to_shader(&vertices_3d));
        assert_polygon(&image, &points, RED);
    }
}

/// 画像の色を、そのまま描く。
const TEXTURE: &str = "
Texture2D Image : register(t0); SamplerState Sampler : register(s0);
float4 main(float4 pos : SV_Position, float4 color : COLOR0, float2 uv : TEXCOORD0) : SV_Target
{ return Image.Sample(Sampler, uv) * color; }";

/// 幅16、高さ8で、4つの角の色が違う画像。
fn quarters(dx: &Dx) -> Graph {
    let pixels: Vec<_> = (0..16 * 8)
        .map(|i| match (i % 16 >= 8, i / 16 >= 4) {
            (false, false) => RED,
            (true, false) => GREEN,
            (false, true) => BLUE,
            (true, true) => WHITE,
        })
        .collect();
    opaque_graph(dx, 16, &pixels)
}

/// ライブラリのビルボードと同じ位置に、同じ向きで描く。
#[test]
fn ビルボードを描く() {
    let _lock = common::lock();
    let dx = init();
    use_pixel(&dx, TEXTURE);
    let whole = quarters(&dx);
    let other = opaque_graph(&dx, 1, &[[90, 80, 70, 255]]);
    // 分割した画像では、元の画像の一部だけを読む。
    let part = dx.derivation_graph(&whole, Rect::new(4, 2, 16, 8)).unwrap();
    let world = MatrixD::rotation_z(0.3) * MatrixD::translation(v(2.0, 1.0, 3.0));
    let position = VectorD::new(3.3, -2.2, 40.0);
    dx.set_use_texture_to_shader(0, Some(&other)).unwrap();
    for perspective in [false, true] {
        if perspective {
            set_perspective_camera(&dx, 1.0, 200.0);
        } else {
            set_ortho_camera(&dx);
        }
        dx.set_camera_position_and_angle(v(3.0, -2.0, 1.0), 0.05, 0.1, 0.2)
            .unwrap();
        for world in [MatrixD::IDENTITY, world] {
            dx.set_transform_to_world(world).unwrap();
            for graph in [&whole, &part] {
                for (reverse_x, reverse_y) in
                    [(false, false), (true, false), (false, true), (true, true)]
                {
                    let style = BillboardStyle {
                        center: (0.4, 0.7),
                        size: 28.6,
                        angle: 0.4,
                        reverse_x,
                        reverse_y,
                    };
                    let actual = render(&dx, || {
                        dx.draw_billboard_3d_to_shader(position.to_f32(), &style, graph)
                    });
                    let expected =
                        render(&dx, || dx.draw_billboard_3d(position, &style, graph, false));
                    let label = format!("{perspective} {reverse_x} {reverse_y}");
                    let bounds = painted_bounds(&expected, BACK).unwrap();
                    assert!(bounds.right - bounds.left > 10, "{bounds:?}");
                    assert_same(&actual, &expected, &label);
                }
            }
        }
    }
    // 0番の画像の設定は変わらない。
    dx.set_transform_to_world(MatrixD::IDENTITY).unwrap();
    let full = FULL.map(|point| vertex_2d(point, WHITE));
    let image = render(&dx, || dx.draw_polygon_2d_to_shader(&full));
    assert_pixels(&image, |_, _| [90, 80, 70, 255]);
}

/// ビルボードの6つの頂点を、行列で変換せずに、利用者の頂点シェーダーに渡す。
#[test]
fn ビルボードの頂点の値を渡す() {
    let _lock = common::lock();
    let dx = init();
    let graph = quarters(&dx);
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    dx.set_transform_to_world(MatrixD::translation(v(100.0, 200.0, 0.0)))
        .unwrap();
    // `n`番目の頂点の値を、描画先の`(n, 0)`の画素に書く。
    let geometry = "
    struct Input { float4 value : TEXCOORD0; };
    struct Output { float4 pos : SV_Position; float4 value : TEXCOORD0; };
    [maxvertexcount(3)]
    void main(triangle Input input[3], uint id : SV_PrimitiveID, inout PointStream<Output> stream)
    {
        for (uint i = 0; i < 3; i++) {
            Output output;
            output.pos = float4((id * 3 + i + 0.5) / 32.0 - 1.0, 1.0 - 0.5 / 24.0, 0.5, 1.0);
            output.value = input[i].value;
            stream.Append(output);
        }
    }";
    let geometry = dx
        .load_geometry_shader_from_mem(&compile(geometry, "gs_4_0"))
        .unwrap();
    dx.set_use_geometry_shader(Some(&geometry)).unwrap();
    use_pixel(
        &dx,
        "float4 main(float4 pos : SV_Position, float4 value : TEXCOORD0) : SV_Target { return value; }",
    );
    dx.set_draw_bright(51, 102, 153);
    let style = BillboardStyle {
        size: 16.0,
        ..Default::default()
    };
    let check = |input: &str, value: &str, expected: [[f64; 4]; 6]| {
        use_vertex(
            &dx,
            &format!("float4 main({input}) : TEXCOORD0 {{ return {value}; }}"),
        );
        dx.clear_draw_screen().unwrap();
        dx.draw_billboard_3d_to_shader(Vector::new(3.0, 5.0, 40.0), &style, &graph)
            .unwrap();
        for (index, expected) in expected.into_iter().enumerate() {
            let actual = read_float(&dx, &target, index as i32, 0);
            assert_near(actual, expected, &format!("{input} {index}"));
        }
    };
    // 左上、右上、左下と、右下、左下、右上の順。画像は横が16、縦が8になる。
    let order = |corners: [[f64; 4]; 4]| [0, 1, 2, 3, 2, 1].map(|i: usize| corners[i]);
    let (left, right, top, bottom) = (-5.0, 11.0, 9.0, 1.0);
    let positions = [(left, top), (right, top), (left, bottom), (right, bottom)];
    check(
        "float3 v : POSITION0",
        "float4(v, 0)",
        order(positions.map(|(x, y)| [x, y, 40.0, 0.0])),
    );
    let uvs = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
    check(
        "float2 v : TEXCOORD0",
        "float4(v, 0, 0)",
        order(uvs.map(|(u, v)| [u, v, 0.0, 0.0])),
    );
    for (mode, param, alpha) in [
        (BlendMode::NoBlend, 77, 255.0),
        (BlendMode::Alpha, 77, 77.0),
    ] {
        dx.set_draw_blend_mode(mode, param);
        let color = bytes([51.0, 102.0, 153.0, alpha]);
        // 合成で値が変わらないように、色とアルファを、不透明な2つの色に分けて書く。
        check(
            "float4 v : COLOR0",
            "float4(v.rgb, 1)",
            [[color[0], color[1], color[2], 1.0]; 6],
        );
        check(
            "float4 v : COLOR0",
            "float4(v.a, 0, 0, 1)",
            [[color[3], 0.0, 0.0, 1.0]; 6],
        );
    }
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
    for (input, value) in [
        ("float4 v : POSITION1", "v"),
        ("float3 v : NORMAL", "float4(v, 0)"),
        ("float3 v : TANGENT", "float4(v, 0)"),
        ("float3 v : BINORMAL", "float4(v, 0)"),
        ("float2 v : TEXCOORD1", "float4(v, 0, 0)"),
        ("float4 v : COLOR1", "v"),
    ] {
        check(input, value, [[0.0; 4]; 6]);
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
}

/// すべての2D描画の関数。
fn draws_2d<V: dxrust::ShaderVertex2d>(dx: &Dx, vertices: &[V]) -> [Result<(), Error>; 4] {
    let numbers: Vec<_> = (0..vertices.len() as u32).collect();
    [
        dx.draw_polygon_2d_to_shader(vertices),
        dx.draw_primitive_2d_to_shader(vertices, LIST),
        dx.draw_polygon_indexed_2d_to_shader(vertices, &numbers),
        dx.draw_primitive_indexed_2d_to_shader(vertices, &numbers, LIST),
    ]
}

/// すべての3D描画の関数。
fn draws_3d<V: dxrust::ShaderVertex3d>(dx: &Dx, vertices: &[V]) -> [Result<(), Error>; 4] {
    let numbers: Vec<_> = (0..vertices.len() as u32).collect();
    [
        dx.draw_polygon_3d_to_shader(vertices),
        dx.draw_primitive_3d_to_shader(vertices, LIST),
        dx.draw_polygon_indexed_3d_to_shader(vertices, &numbers),
        dx.draw_primitive_indexed_3d_to_shader(vertices, &numbers, LIST),
    ]
}

/// 描画の関数を、すべて呼んだ結果。
fn all_draws(dx: &Dx, graph: &Graph) -> Vec<Result<(), Error>> {
    let position = Vector::new(0.0, 0.0, 50.0);
    let billboard = dx.draw_billboard_3d_to_shader(position, &BillboardStyle::default(), graph);
    (draws_2d(dx, &FULL.map(|point| vertex_2d(point, RED))).into_iter())
        .chain(draws_2d(
            dx,
            &FULL.map(|point| vertex_2d_shader(point, RED)),
        ))
        .chain(draws_3d(dx, &FULL.map(|point| vertex_3d(point, RED))))
        .chain(draws_3d(
            dx,
            &FULL.map(|point| vertex_3d_shader(point, RED)),
        ))
        .chain([billboard])
        .collect()
}

#[test]
fn 描けない設定を拒む() {
    let _lock = common::lock();
    let dx = init();
    let graph = opaque_graph(&dx, 1, &[RED]);
    clear(&dx, BACK);
    let check = |expected: Error| {
        for (index, result) in all_draws(&dx, &graph).into_iter().enumerate() {
            assert_eq!(result, Err(expected.clone()), "{index}");
        }
    };
    let target = dx.make_screen(8, 8, false).unwrap();
    // ビルボードは、0番の画像の設定を使わない。
    dx.set_use_texture_to_shader(1, Some(&target)).unwrap();
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    check(GraphicsError::DrawScreenInUse.into());
    dx.set_use_texture_to_shader(1, None).unwrap();
    dx.set_use_texture_to_shader(0, Some(&target)).unwrap();
    let position = Vector::new(0.0, 0.0, 50.0);
    let billboard =
        |graph| dx.draw_billboard_3d_to_shader(position, &BillboardStyle::default(), graph);
    assert_eq!(billboard(&graph), Ok(()));
    dx.set_use_texture_to_shader(0, None).unwrap();
    assert_eq!(
        billboard(&target),
        Err(GraphicsError::DrawScreenInUse.into())
    );
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    set_ortho_camera(&dx);

    dx.set_render_target_to_shader(1, Some((&target).into()))
        .unwrap();
    check(GraphicsError::RenderTargetMismatch.into());
    dx.set_render_target_to_shader(1, None).unwrap();

    let map = dx.make_shadow_map(8, 8).unwrap();
    dx.shadow_map_draw(&map, || {
        check(GraphicsError::ShadowMapDrawing.into());
        Ok(())
    })
    .unwrap();

    dx.set_use_pixel_shader(None).unwrap();
    for result in all_draws(&dx, &graph) {
        assert_invalid(result, "shader");
    }
    use_vertex(&dx, COLORED);
    for result in all_draws(&dx, &graph) {
        assert_invalid(result, "shader");
    }
    assert_pixels(&screen(&dx), |_, _| BACK);
}

/// 利用者の頂点シェーダーが、頂点にない値を読むとき。
#[test]
fn 頂点にない値を読むシェーダーを拒む() {
    let _lock = common::lock();
    let dx = init();
    use_vertex(
        &dx,
        "float4 main(float3 position : POSITION, float2 uv : TEXCOORD2) : SV_Position
        { return float4(position, uv.x); }",
    );
    let graph = opaque_graph(&dx, 1, &[RED]);
    for (index, result) in all_draws(&dx, &graph).into_iter().enumerate() {
        // 2Dの頂点には、ライブラリの頂点シェーダーを使う。
        let expected = if index < 8 {
            Ok(())
        } else {
            Err(GraphicsError::VertexLayoutMismatch.into())
        };
        assert_eq!(result, expected, "{index}");
    }
}

#[test]
fn 正しくない数と番号を拒む() {
    let _lock = common::lock();
    let dx = init();
    clear(&dx, BACK);
    let vertices_2d = [vertex_2d((1.0, 1.0), RED); 7];
    let vertices_3d = [vertex_3d((1.0, 1.0), RED); 7];
    let numbers = [0_u16; 7];
    // 図形を作れない数。
    for (primitive_type, bad) in [
        (PrimitiveType::LineList, &[1, 3, 7][..]),
        (PrimitiveType::LineStrip, &[1]),
        (PrimitiveType::TriangleList, &[1, 2, 4, 5, 7]),
        (PrimitiveType::TriangleStrip, &[1, 2]),
        (PrimitiveType::TriangleFan, &[1, 2]),
    ] {
        for &num in bad {
            assert_invalid(
                dx.draw_primitive_2d_to_shader(&vertices_2d[..num], primitive_type),
                "vertices",
            );
            assert_invalid(
                dx.draw_primitive_3d_to_shader(&vertices_3d[..num], primitive_type),
                "vertices",
            );
            assert_invalid(
                dx.draw_primitive_indexed_2d_to_shader(
                    &vertices_2d,
                    &numbers[..num],
                    primitive_type,
                ),
                "indices",
            );
            assert_invalid(
                dx.draw_primitive_indexed_3d_to_shader(
                    &vertices_3d,
                    &numbers[..num],
                    primitive_type,
                ),
                "indices",
            );
        }
    }
    for bad in [&[0, 1, 7][..], &[7, 0, 1], &[0, u16::MAX, 1]] {
        assert_invalid(
            dx.draw_polygon_indexed_2d_to_shader(&vertices_2d, bad),
            "indices",
        );
        assert_invalid(
            dx.draw_polygon_indexed_3d_to_shader(&vertices_3d, bad),
            "indices",
        );
    }
    // 頂点がなければ、どの番号も使えない。
    let none: [Vertex3d; 0] = [];
    assert_invalid(
        dx.draw_polygon_indexed_3d_to_shader(&none, &SEQUENCE),
        "indices",
    );
    // 描くものがなければ、シェーダーがなくても成功する。
    dx.set_use_pixel_shader(None).unwrap();
    for primitive_type in ALL_TYPES {
        let empty: [u32; 0] = [];
        dx.draw_primitive_2d_to_shader(&vertices_2d[..0], primitive_type)
            .unwrap();
        dx.draw_primitive_3d_to_shader(&vertices_3d[..0], primitive_type)
            .unwrap();
        dx.draw_primitive_indexed_2d_to_shader(&vertices_2d, &empty, primitive_type)
            .unwrap();
        dx.draw_primitive_indexed_3d_to_shader(&vertices_3d, &empty, primitive_type)
            .unwrap();
    }
    assert_pixels(&screen(&dx), |_, _| BACK);
}

#[test]
fn 二次元の頂点の正しくない値を拒む() {
    let _lock = common::lock();
    let dx = init();
    clear(&dx, BACK);
    let good = vertex_2d((1.0, 1.0), RED);
    let check = |position: Vector, rhw: f32| {
        let small = Vertex2d {
            position,
            rhw,
            ..good
        };
        let full = Vertex2dShader {
            position,
            rhw,
            ..vertex_2d_shader((1.0, 1.0), RED)
        };
        for index in 0..3 {
            let mut vertices = [good; 3];
            vertices[index] = small;
            for result in draws_2d(&dx, &vertices) {
                assert_invalid(result, "vertices");
            }
            let mut vertices = [vertex_2d_shader((1.0, 1.0), RED); 3];
            vertices[index] = full;
            for result in draws_2d(&dx, &vertices) {
                assert_invalid(result, "vertices");
            }
        }
    };
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        check(Vector::new(bad, 0.0, 0.5), 1.0);
        check(Vector::new(0.0, bad, 0.5), 1.0);
        check(Vector::new(0.0, 0.0, bad), 1.0);
        check(good.position, bad);
    }
    for z in [-0.001, 1.001] {
        check(Vector::new(1.0, 1.0, z), 1.0);
    }
    // 逆数を、`f32`の正規化数で表せない値。
    for rhw in [0.0, -1.0, 1e-40, 5e-39, 1.5e38] {
        check(good.position, rhw);
    }
    assert_pixels(&screen(&dx), |_, _| BACK);
    // 画像の座標は、シェーダーが何に使うか分からないので、調べない。
    for z in [0.0, 1.0] {
        let vertices = FULL.map(|(x, y)| Vertex2d {
            position: Vector::new(x, y, z),
            uv: (f32::NAN, f32::INFINITY),
            ..vertex_2d((x, y), RED)
        });
        assert_pixels(
            &render(&dx, || dx.draw_polygon_2d_to_shader(&vertices)),
            |_, _| RED,
        );
    }
}

/// ライブラリの頂点シェーダーでは、ビュー座標を表せない頂点を断る。利用者のシェーダーには、どんな値でも渡す。
#[test]
fn 三次元の頂点の表せない位置を拒む() {
    let _lock = common::lock();
    let dx = init();
    clear(&dx, BACK);
    dx.set_transform_to_world(MatrixD::scaling(v(10.0, 1.0, 1.0)))
        .unwrap();
    // 拡大する前の座標は、すべて表せる。
    let bad_positions = [
        Vector::new(f32::NAN, 0.0, 0.0),
        Vector::new(0.0, f32::INFINITY, 0.0),
        Vector::new(0.0, 0.0, f32::NEG_INFINITY),
        Vector::new(2e38, 0.0, 0.0),
    ];
    let good = vertex_3d_shader((1.0, 1.0), RED);
    let good_small = vertex_3d((1.0, 1.0), RED);
    for position in bad_positions {
        for index in 0..3 {
            let mut vertices = [good; 3];
            vertices[index].position = position;
            for result in draws_3d(&dx, &vertices) {
                assert_invalid(result, "vertices");
            }
            let mut vertices = [good_small; 3];
            vertices[index].position = position;
            for result in draws_3d(&dx, &vertices) {
                assert_invalid(result, "vertices");
            }
        }
    }
    let graph = opaque_graph(&dx, 1, &[RED]);
    let billboard =
        |position, style: BillboardStyle| dx.draw_billboard_3d_to_shader(position, &style, &graph);
    let far = Vector::new(2e38, 0.0, 0.0);
    let default = BillboardStyle::default();
    assert_invalid(billboard(far, default), "position, style");
    use_vertex(
        &dx,
        "struct Output { float4 pos : SV_Position; float4 color : COLOR0; };
        Output main(uint id : SV_VertexID, float4 color : COLOR0)
        {
            Output output;
            output.pos = float4(id % 3 == 1 ? 3.0 : -1.0, id % 3 == 2 ? -3.0 : 1.0, 0.5, 1.0);
            output.color = color;
            return output;
        }",
    );
    for position in bad_positions {
        let vertices = [Vertex3dShader { position, ..good }; 3];
        for result in draws_3d(&dx, &vertices) {
            result.unwrap();
        }
        assert_pixels(&screen(&dx), |_, _| RED);
        clear(&dx, BACK);
    }
    assert_eq!(billboard(far, default), Ok(()));
    // 画像の位置の計算に使う値は、利用者のシェーダーでも調べる。
    for position in [
        Vector::new(f32::NAN, 0.0, 0.0),
        Vector::new(0.0, f32::INFINITY, 0.0),
        Vector::new(0.0, 0.0, f32::NAN),
    ] {
        assert_invalid(billboard(position, default), "position");
    }
    for style in [
        BillboardStyle {
            size: f32::NAN,
            ..default
        },
        BillboardStyle {
            angle: f32::INFINITY,
            ..default
        },
        BillboardStyle {
            center: (f32::NAN, 0.0),
            ..default
        },
        BillboardStyle {
            center: (0.0, f32::NAN),
            ..default
        },
    ] {
        let result = billboard(Vector::default(), style);
        assert!(
            matches!(result, Err(Error::Core(CoreError::InvalidArgument { .. }))),
            "{result:?}"
        );
    }
    let huge = BillboardStyle {
        size: f32::MAX,
        ..default
    };
    assert_invalid(
        billboard(Vector::new(f32::MAX, 0.0, 0.0), huge),
        "position, style",
    );
}

#[test]
fn 別のdxの画像と描画を使わない設定を拒む() {
    let _lock = common::lock();
    let dx = init();
    let graph = alpha_graph(&dx, 1, &[RED]);
    dx.end().unwrap();
    let dx = init();
    let result =
        dx.draw_billboard_3d_to_shader(Vector::default(), &BillboardStyle::default(), &graph);
    assert_eq!(result, Err(Error::HandleOwnerMismatch));
    dx.end().unwrap();
    let dx = common::builder().not_draw(true).init().unwrap();
    let results = draws_2d(&dx, &FULL.map(|point| vertex_2d(point, RED)))
        .into_iter()
        .chain(draws_3d(&dx, &FULL.map(|point| vertex_3d(point, RED))));
    for result in results {
        assert_eq!(result, Err(GraphicsError::Disabled.into()));
    }
}
