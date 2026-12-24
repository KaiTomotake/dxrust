//! 頂点を渡して描くポリゴン、線、点の試験。
//!
//! 期待値は、原典の`DrawPrimitive2D`や`DrawPrimitive3D`などの計算と、Direct3Dの仕様から計算する。

#![cfg(windows)]

mod common;

use common::{
    TempDir,
    assert_pixels,
    graph::{Rgba, alpha_graph, clear, color, opaque_graph, screen},
    scene::{
        FACING,
        HEIGHT,
        WIDTH,
        builder,
        in_polygon,
        ortho,
        painted_bounds,
        set_ortho_camera,
        v,
    },
};
use dxrust::{
    BlendMode,
    ChannelFormat,
    ChannelType,
    ColorU8,
    CoreError,
    Culling,
    DrawMode,
    Dx,
    Error,
    Graph,
    GraphOptions,
    GraphicsError,
    MatrixD,
    PolygonVertex,
    PrimitiveType,
    Rect,
    TextureAddressMode,
    TextureFormat,
    TextureImage,
    Vector,
    VectorD,
    Vertex2d,
    Vertex3d,
    ZBufferBitDepth,
    testing::{Image, read_back_z_buffer},
};

const BACK: Rgba = [9, 8, 7, 255];
const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];
const WHITE: Rgba = [255; 4];

/// 混ぜた色の誤差の上限。描画する色、アルファ、掛けた2つの値の丸めの誤差は、Direct3D 11の仕様で、それぞれ0.6以下になる。
const BLEND_TOLERANCE: f64 = 2.4;

/// 画面の座標、画像の座標、色。
type Point = ((f32, f32), (f32, f32), Rgba);

/// 描く方法。どれも、`set_ortho_camera`のときに、同じ画面の座標に描く。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    /// `draw_primitive`。
    Plain,
    /// `draw_primitive_2d`。
    TwoD,
    /// `draw_primitive_3d`。
    ThreeD,
    /// `draw_primitive_indexed_2d`。
    Indexed2d,
    /// `draw_primitive_indexed_3d`。
    Indexed3d,
}

const METHODS: [Method; 5] = [
    Method::Plain,
    Method::TwoD,
    Method::ThreeD,
    Method::Indexed2d,
    Method::Indexed3d,
];

fn vertex((position, uv, rgba): Point) -> PolygonVertex {
    PolygonVertex {
        position,
        uv,
        diffuse: color(rgba),
    }
}

fn vertex_2d(((x, y), uv, rgba): Point) -> Vertex2d {
    Vertex2d {
        position: Vector::new(x, y, 0.5),
        rhw: 1.0,
        uv,
        diffuse: color(rgba),
    }
}

fn vertex_3d(((x, y), uv, rgba): Point) -> Vertex3d<f64> {
    Vertex3d {
        position: ortho(x.into(), y.into(), 20.0),
        normal: FACING,
        uv,
        diffuse: color(rgba),
        specular: color([0; 4]),
    }
}

impl Method {
    fn draw(
        self,
        dx: &Dx,
        points: &[Point],
        primitive_type: PrimitiveType,
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        let vertices_2d: Vec<_> = points.iter().copied().map(vertex_2d).collect();
        let vertices_3d: Vec<_> = points.iter().copied().map(vertex_3d).collect();
        let vertices: Vec<_> = points.iter().copied().map(vertex).collect();
        // 頂点を逆の順に並べて、番号で元に戻す。
        let indices: Vec<_> = (0..points.len() as u16).rev().collect();
        match self {
            Self::Plain => dx.draw_primitive(&vertices, primitive_type, graph, trans, false),
            Self::TwoD => dx.draw_primitive_2d(&vertices_2d, primitive_type, graph, trans),
            Self::ThreeD => dx.draw_primitive_3d(&vertices_3d, primitive_type, graph, trans),
            Self::Indexed2d => {
                let vertices: Vec<_> = vertices_2d.into_iter().rev().collect();
                dx.draw_primitive_indexed_2d(&vertices, &indices, primitive_type, graph, trans)
            }
            Self::Indexed3d => {
                let vertices: Vec<_> = vertices_3d.into_iter().rev().collect();
                dx.draw_primitive_indexed_3d(&vertices, &indices, primitive_type, graph, trans)
            }
        }
    }
}

fn point(x: f32, y: f32, rgba: Rgba) -> Point {
    ((x, y), (0.0, 0.0), rgba)
}

/// 画面の`rect`に、画像の`(0, 0)`から`(1, 1)`までを貼る四角形。
fn rectangle(rect: Rect, rgba: Rgba) -> [Point; 6] {
    let [left, top, right, bottom] =
        [rect.left, rect.top, rect.right, rect.bottom].map(|value| value as f32);
    let [a, b, c, d] = [
        ((left, top), (0.0, 0.0), rgba),
        ((right, top), (1.0, 0.0), rgba),
        ((left, bottom), (0.0, 1.0), rgba),
        ((right, bottom), (1.0, 1.0), rgba),
    ];
    [a, b, c, d, c, b]
}

const ALL: Rect = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);

/// 画面を消してから描き、結果を返す。
#[track_caller]
fn render(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

#[track_caller]
fn assert_invalid(result: Result<(), Error>, name: &str) {
    assert!(
        matches!(&result, Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) if *actual == name),
        "{name}: {result:?}"
    );
}

/// `actual`の色が、`expected`から`tolerance`段階までしか違わないことを確かめる。
#[track_caller]
fn assert_color(actual: Rgba, expected: [f64; 4], tolerance: f64) {
    for (actual_channel, expected_channel) in actual.into_iter().zip(expected) {
        assert!(
            (f64::from(actual_channel) - expected_channel).abs() <= tolerance,
            "{actual:?} {expected:?}"
        );
    }
}

#[test]
fn 頂点の並びから図形を作る() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    // 表の三角形だけを描き、頂点の順序も調べる。
    dx.set_use_back_culling(Culling::Left);
    let red = |points: &[(f32, f32)]| -> Vec<Point> {
        points.iter().map(|&(x, y)| point(x, y, RED)).collect()
    };
    for method in METHODS {
        let draw = |points: &[(f32, f32)], primitive_type| {
            render(&dx, || {
                method.draw(&dx, &red(points), primitive_type, None, false)
            })
        };

        let image = draw(
            &[(3.5, 4.5), (10.5, 4.5), (20.5, 30.5)],
            PrimitiveType::PointList,
        );
        assert_pixels(&image, |x, y| match (x, y) {
            (3 | 10, 4) | (20, 30) => RED,
            _ => BACK,
        });

        // 終点の画素は描かない。中心ちょうどで終わる線は、GPUによって結果が違うため、始点の側にずらす。
        let lines = [(3.3, 4.3), (10.3, 4.3), (10.3, 9.3), (20.3, 9.3)];
        let image = draw(&lines, PrimitiveType::LineList);
        assert_pixels(&image, |x, y| match (x, y) {
            (3..10, 4) | (10..20, 9) => RED,
            _ => BACK,
        });
        // 線をつなぐと、2つ目の線分も描く。
        let image = draw(&lines, PrimitiveType::LineStrip);
        assert_pixels(&image, |x, y| match (x, y) {
            (3..10, 4) | (10, 4..9) | (10..20, 9) => RED,
            _ => BACK,
        });

        // 1つ目は表、2つ目は裏の三角形。
        let triangles = [
            (2.0, 2.2),
            (30.0, 2.2),
            (2.0, 30.3),
            (60.0, 2.2),
            (34.0, 2.2),
            (60.0, 30.3),
        ];
        let inside = |points: &[(f32, f32)], x, y| {
            let points: Vec<_> = points
                .iter()
                .map(|&(x, y)| (f64::from(x), f64::from(y)))
                .collect();
            in_polygon(&points, x, y)
        };
        let image = draw(&triangles, PrimitiveType::TriangleList);
        assert_pixels(&image, |x, y| {
            if inside(&triangles[..3], x, y) {
                RED
            } else {
                BACK
            }
        });

        // 5つの頂点から3つの三角形を作る。どれも表を向く。
        let strip = [
            (4.0, 4.2),
            (30.0, 5.2),
            (5.0, 24.3),
            (31.0, 25.3),
            (15.0, 45.3),
        ];
        let image = draw(&strip, PrimitiveType::TriangleStrip);
        assert_pixels(&image, |x, y| {
            let painted = strip.windows(3).any(|points| inside(points, x, y));
            if painted { RED } else { BACK }
        });

        // 最初の頂点を、すべての三角形で使う。
        let fan = [
            (10.0, 30.1),
            (6.0, 4.2),
            (30.0, 6.2),
            (50.0, 26.3),
            (46.0, 40.3),
        ];
        let image = draw(&fan, PrimitiveType::TriangleFan);
        assert_pixels(&image, |x, y| if inside(&fan, x, y) { RED } else { BACK });

        // どの三角形も、向きを逆にすると描かない。
        dx.set_use_back_culling(Culling::Right);
        for (points, primitive_type) in [
            (&strip, PrimitiveType::TriangleStrip),
            (&fan, PrimitiveType::TriangleFan),
        ] {
            assert_eq!(painted_bounds(&draw(points, primitive_type), BACK), None);
        }
        dx.set_use_back_culling(Culling::Left);
    }
    dx.end().unwrap();
}

#[test]
fn 図形を作れない数の頂点を拒む() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    clear(&dx, BACK);
    let points = [point(5.5, 5.5, RED); 6];
    for (primitive_type, valid) in [
        (PrimitiveType::PointList, vec![0, 1, 2, 3, 4, 5, 6]),
        (PrimitiveType::LineList, vec![0, 2, 4, 6]),
        (PrimitiveType::LineStrip, vec![0, 2, 3, 4, 5, 6]),
        (PrimitiveType::TriangleList, vec![0, 3, 6]),
        (PrimitiveType::TriangleStrip, vec![0, 3, 4, 5, 6]),
        (PrimitiveType::TriangleFan, vec![0, 3, 4, 5, 6]),
    ] {
        for method in METHODS {
            let name = match method {
                Method::Indexed2d | Method::Indexed3d => "indices",
                _ => "vertices",
            };
            for num in 0..=points.len() {
                let result = method.draw(&dx, &points[..num], primitive_type, None, false);
                if valid.contains(&num) {
                    assert_eq!(result, Ok(()), "{method:?} {primitive_type:?} {num}");
                } else {
                    assert_invalid(result, name);
                }
            }
        }
    }
    // 三角形だけを描く関数も、3の倍数だけを受け取る。
    let vertices = points.map(vertex);
    let (vertices_2d, vertices_3d) = (points.map(vertex_2d), points.map(vertex_3d));
    for num in 0..=points.len() {
        let results = [
            dx.draw_polygon(&vertices[..num], None, false, false),
            dx.draw_polygon_2d(&vertices_2d[..num], None, false),
            dx.draw_polygon_3d(&vertices_3d[..num], None, false),
            dx.draw_polygon_indexed_2d(&vertices_2d, &[0_u16; 6][..num], None, false),
            dx.draw_polygon_indexed_3d(&vertices_3d, &[0_u16; 6][..num], None, false),
        ];
        for (i, result) in results.into_iter().enumerate() {
            if num % 3 == 0 {
                assert_eq!(result, Ok(()), "{i} {num}");
            } else {
                assert_invalid(result, if i < 3 { "vertices" } else { "indices" });
            }
        }
    }
    dx.end().unwrap();
}

#[test]
fn 三角形だけを描く関数() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let rect = Rect::new(5, 6, 40, 30);
    let points = rectangle(rect, GREEN);
    let corners = [points[0], points[1], points[2], points[3]];
    let indices = [0, 1, 2, 3, 2, 1];
    let expected = |x: u32, y: u32| {
        if (5..40).contains(&x) && (6..30).contains(&y) {
            GREEN
        } else {
            BACK
        }
    };
    let image = render(&dx, || {
        dx.draw_polygon(&points.map(vertex), None, false, false)
    });
    assert_pixels(&image, expected);
    let image = render(&dx, || {
        dx.draw_polygon_2d(&points.map(vertex_2d), None, false)
    });
    assert_pixels(&image, expected);
    let image = render(&dx, || {
        dx.draw_polygon_3d(&points.map(vertex_3d), None, false)
    });
    assert_pixels(&image, expected);
    // 番号の型は、整数なら何でもよい。
    let vertices = corners.map(vertex_2d);
    let image = render(&dx, || {
        dx.draw_polygon_indexed_2d(&vertices, &indices.map(|i| i as u16), None, false)
    });
    assert_pixels(&image, expected);
    let image = render(&dx, || {
        dx.draw_polygon_indexed_2d(&vertices, &indices.map(|i| i as usize), None, false)
    });
    assert_pixels(&image, expected);
    let vertices = corners.map(vertex_3d);
    let image = render(&dx, || {
        dx.draw_polygon_indexed_3d(&vertices, &indices.map(|i| i as u32), None, false)
    });
    assert_pixels(&image, expected);
    let image = render(&dx, || {
        dx.draw_polygon_indexed_3d(&vertices, &indices, None, false)
    });
    assert_pixels(&image, expected);
    dx.end().unwrap();
}

#[test]
fn 範囲の外の番号を拒む() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    clear(&dx, BACK);
    let points = [
        point(0.0, 0.0, RED),
        point(60.0, 0.0, RED),
        point(0.0, 40.0, RED),
    ];
    let (vertices_2d, vertices_3d) = (points.map(vertex_2d), points.map(vertex_3d));

    /// どの関数でも、最初の三角形が正しくても、`bad`の番号があれば描かない。
    #[track_caller]
    fn check<I: Copy + TryInto<usize>>(
        dx: &Dx,
        vertices_2d: &[Vertex2d],
        vertices_3d: &[Vertex3d<f64>],
        [zero, one, two]: [I; 3],
        bad: I,
    ) {
        for i in 0..3 {
            let mut indices = [zero, one, two, zero, one, two];
            indices[3 + i] = bad;
            let list = PrimitiveType::TriangleList;
            for result in [
                dx.draw_polygon_indexed_2d(vertices_2d, &indices, None, false),
                dx.draw_polygon_indexed_3d(vertices_3d, &indices, None, false),
                dx.draw_primitive_indexed_2d(vertices_2d, &indices, list, None, false),
                dx.draw_primitive_indexed_3d(vertices_3d, &indices, list, None, false),
            ] {
                assert_invalid(result, "indices");
            }
        }
    }
    check(&dx, &vertices_2d, &vertices_3d, [0_u16, 1, 2], 3);
    check(&dx, &vertices_2d, &vertices_3d, [0, 1, 2], u16::MAX);
    check(&dx, &vertices_2d, &vertices_3d, [0_u32, 1, 2], 3);
    check(&dx, &vertices_2d, &vertices_3d, [0, 1, 2], u32::MAX);
    check(&dx, &vertices_2d, &vertices_3d, [0, 1, 2], -1);
    check(&dx, &vertices_2d, &vertices_3d, [0_u64, 1, 2], u64::MAX);
    check(&dx, &vertices_2d, &vertices_3d, [0_usize, 1, 2], usize::MAX);
    // 頂点がなければ、どの番号も使えない。
    assert_invalid(
        dx.draw_polygon_indexed_2d(&[], &[0, 0, 0], None, false),
        "indices",
    );
    assert_invalid(
        dx.draw_polygon_indexed_3d::<f32, _>(&[], &[0, 0, 0], None, false),
        "indices",
    );
    assert_eq!(painted_bounds(&screen(&dx), BACK), None);
    // 最後の番号は使える。
    dx.draw_polygon_indexed_2d(&vertices_2d, &[0, 1, 2], None, false)
        .unwrap();
    assert!(painted_bounds(&screen(&dx), BACK).is_some());
    dx.end().unwrap();
}

#[test]
fn まとめる上限を超える数の三角形を描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    // 画素ごとの四角形を5回重ねる。頂点の数は92160個で、16ビットの番号の範囲も超える。
    let color_at = |x: u32, y: u32| [(x * 4) as u8, (y * 5) as u8, 128, 255];
    let mut points = Vec::new();
    for i in 0..WIDTH * HEIGHT * 5 {
        let layer = i / (WIDTH * HEIGHT);
        let (x, y) = (i % WIDTH, i / WIDTH % HEIGHT);
        let rect = Rect::new(x as i32, y as i32, x as i32 + 1, y as i32 + 1);
        let rgba = if layer == 4 { color_at(x, y) } else { RED };
        points.extend(rectangle(rect, rgba));
    }
    let vertices: Vec<_> = points.iter().copied().map(vertex_2d).collect();
    let image = render(&dx, || dx.draw_polygon_2d(&vertices, None, false));
    assert_pixels(&image, color_at);

    let vertices: Vec<_> = points.iter().copied().map(vertex_3d).collect();
    let indices: Vec<_> = (0..vertices.len() as u32).collect();
    let image = render(&dx, || {
        dx.draw_polygon_indexed_3d(&vertices, &indices, None, false)
    });
    assert_pixels(&image, color_at);
    dx.end().unwrap();
}

/// 4×4の、画素ごとに色の違う画像の画素。
fn pattern() -> Vec<Rgba> {
    (0..16_u8)
        .map(|i| [i % 4 * 80, i / 4 * 80, 40, 255])
        .collect()
}

#[test]
fn 画像の座標の基準() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let pixels = pattern();
    let graph = opaque_graph(&dx, 4, &pixels);
    let part = dx.derivation_graph(&graph, Rect::new(1, 2, 4, 4)).unwrap();
    let list = PrimitiveType::TriangleList;
    let points = rectangle(ALL, WHITE);
    let whole = |x: u32, y: u32| pixels[(y / 12 * 4 + x / 16) as usize];
    for method in METHODS {
        for graph in [&graph, &part] {
            let image = render(&dx, || method.draw(&dx, &points, list, Some(graph), false));
            assert_pixels(&image, whole);
        }
    }

    let vertices = points.map(vertex);
    let part_pixel =
        |x: u32, y: u32| pixels[((2 + y / 24) * 4 + 1 + (x * 2 + 1) * 3 / 128) as usize];
    let image = render(&dx, || dx.draw_polygon(&vertices, Some(&part), false, true));
    assert_pixels(&image, part_pixel);
    let image = render(&dx, || {
        dx.draw_primitive(&vertices, list, Some(&part), false, true)
    });
    assert_pixels(&image, part_pixel);
    let image = render(&dx, || {
        dx.draw_polygon(&vertices, Some(&part), false, false)
    });
    assert_pixels(&image, whole);
    // テクスチャの全体を使う画像では、変わらない。
    let image = render(&dx, || {
        dx.draw_polygon(&vertices, Some(&graph), false, true)
    });
    assert_pixels(&image, whole);
    dx.end().unwrap();
}

#[test]
fn 範囲の外の画像の座標() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let pixels = pattern();
    let graph = opaque_graph(&dx, 4, &pixels);
    // 横に2つ、縦に2つ並べる。
    let points =
        rectangle(ALL, WHITE).map(|(position, (u, v), rgba)| (position, (u * 2.0, v * 2.0), rgba));
    for method in METHODS {
        for mode in [TextureAddressMode::Wrap, TextureAddressMode::Clamp] {
            dx.set_texture_address_mode_uv(mode, mode, Some(0)).unwrap();
            let list = PrimitiveType::TriangleList;
            let image = render(&dx, || method.draw(&dx, &points, list, Some(&graph), false));
            assert_pixels(&image, |x, y| {
                let (x, y) = (x / 8, y / 6);
                let (x, y) = match mode {
                    TextureAddressMode::Wrap => (x % 4, y % 4),
                    _ => (x.min(3), y.min(3)),
                };
                pixels[(y * 4 + x) as usize]
            });
        }
    }
    dx.end().unwrap();
}

#[test]
fn 画像がなければ画像の座標は結果を変えない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let border = TextureAddressMode::Border;
    dx.set_texture_address_mode_uv(border, border, Some(0))
        .unwrap();
    let points =
        rectangle(ALL, RED).map(|(position, (u, v), rgba)| (position, (u + 2.0, v - 3.0), rgba));
    let list = PrimitiveType::TriangleList;
    for method in METHODS {
        for trans in [false, true] {
            let image = render(&dx, || method.draw(&dx, &points, list, None, trans));
            assert_pixels(&image, |_, _| RED);
        }
    }
    dx.end().unwrap();
}

#[test]
fn 種類の違う図形を続けて描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    for method in METHODS {
        let image = render(&dx, || {
            let draw = |points: &[Point], primitive_type| {
                method.draw(&dx, points, primitive_type, None, false)
            };
            draw(
                &[point(2.3, 20.5, GREEN), point(12.3, 20.5, GREEN)],
                PrimitiveType::LineList,
            )?;
            draw(
                &rectangle(Rect::new(2, 3, 12, 13), RED),
                PrimitiveType::TriangleList,
            )?;
            draw(
                &[30.5, 32.5, 34.5].map(|x| point(x, 5.5, BLUE)),
                PrimitiveType::PointList,
            )?;
            draw(
                &rectangle(Rect::new(20, 30, 40, 40), WHITE),
                PrimitiveType::TriangleList,
            )
        });
        assert_pixels(&image, |x, y| match (x, y) {
            (2..12, 20) => GREEN,
            (2..12, 3..13) => RED,
            (30 | 32 | 34, 5) => BLUE,
            (20..40, 30..40) => WHITE,
            _ => BACK,
        });
    }
    dx.end().unwrap();
}

#[test]
fn 透過色だけの画像は線形補間のときだけ混ぜる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    // `make_graph`で作った画像のアルファは、描くかを決めるためだけに使う。
    let graph = dx.make_graph(2, 1).unwrap();
    let texel = [200, 100, 50, 102];
    dx.fill_graph(&graph, color(texel)).unwrap();
    let points = rectangle(ALL, WHITE);
    let list = PrimitiveType::TriangleList;
    for method in METHODS {
        for (draw_mode, expected) in [
            (DrawMode::Nearest, texel),
            // 色は 200 * 0.4 + 100 * 0.6 など、アルファは 102 * 0.4 + 255 * 0.6 = 40.8 + 153
            (DrawMode::Bilinear, [140, 100, 80, 194]),
        ] {
            dx.set_draw_mode(draw_mode);
            clear(&dx, [100, 100, 100, 255]);
            method.draw(&dx, &points, list, Some(&graph), true).unwrap();
            assert_pixels(&screen(&dx), |_, _| expected);
        }
    }
    dx.end().unwrap();
}

#[test]
fn 頂点の色と設定を掛ける() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let list = PrimitiveType::TriangleList;
    let texel = [200, 150, 100, 255];
    let opaque = opaque_graph(&dx, 1, &[texel]);
    let points = rectangle(ALL, [250, 131, 60, 128]);
    let bright = [201, 99, 255];
    // 原典と同じく、頂点の色と輝度の積は、小数を切り捨てる。
    let diffuse = [(250 * 201 / 255) as f64, (131 * 99 / 255) as f64, 60.0];
    for method in METHODS {
        dx.set_draw_bright(bright[0], bright[1], bright[2]);
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
        let draw = |graph, trans| {
            let image = render(&dx, || method.draw(&dx, &points, list, graph, trans));
            // どの画素も同じ色になる。
            assert_pixels(&image, |_, _| image.pixel(0, 0));
            image.pixel(0, 0)
        };
        // 画像がなければ、頂点の色になる。混ぜずに、アルファも書き込む。
        let [r, g, b] = diffuse;
        assert_eq!(draw(None, false), [r as u8, g as u8, b as u8, 128]);
        // `set_use_no_blend_mode_param`を使うと、`param`も掛ける。
        dx.set_use_no_blend_mode_param(true);
        dx.set_draw_blend_mode(BlendMode::NoBlend, 200);
        let alpha = (128 * 200 / 255) as u8;
        assert_eq!(draw(None, false), [r as u8, g as u8, b as u8, alpha]);
        dx.set_use_no_blend_mode_param(false);
        assert_eq!(draw(None, false), [r as u8, g as u8, b as u8, 128]);
        // 画像があれば、画像の色を掛ける。
        let textured = [0, 1, 2].map(|i| diffuse[i] * f64::from(texel[i]) / 255.0);
        let [r, g, b] = textured;
        assert_color(draw(Some(&opaque), false), [r, g, b, 128.0], 0.65);

        // 不透明度は、頂点のアルファと`param`の積になる。
        dx.set_draw_blend_mode(BlendMode::Alpha, 200);
        let alpha = f64::from(128 * 200 / 255) / 255.0;
        let blend = |color: [f64; 3]| {
            let [r, g, b] =
                [0, 1, 2].map(|i| color[i] * alpha + f64::from(BACK[i]) * (1.0 - alpha));
            [r, g, b]
        };
        for (graph, expected) in [(None, diffuse), (Some(&opaque), textured)] {
            let [r, g, b, _] = draw(graph, false);
            let [er, eg, eb] = blend(expected);
            assert_color([r, g, b, 0], [er, eg, eb, 0.0], BLEND_TOLERANCE);
        }

        // 色を反転するブレンドモードでは、画像があれば画像の色を、なければ頂点の色を反転する。
        dx.set_draw_blend_mode(BlendMode::InvSrc, 200);
        let [r, g, b, _] = draw(None, false);
        let [er, eg, eb] = blend(diffuse.map(|value| 255.0 - value));
        assert_color([r, g, b, 0], [er, eg, eb, 0.0], BLEND_TOLERANCE);
        let [r, g, b, _] = draw(Some(&opaque), false);
        let inverted = [0, 1, 2].map(|i| diffuse[i] * f64::from(255 - texel[i]) / 255.0);
        let [er, eg, eb] = blend(inverted);
        assert_color([r, g, b, 0], [er, eg, eb, 0.0], BLEND_TOLERANCE);
    }

    // 画像の色を白とみなす設定。
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
    dx.set_ignore_draw_graph_color(true);
    for graph in [None, Some(&opaque)] {
        let image = render(&dx, || Method::Plain.draw(&dx, &points, list, graph, false));
        let [r, g, b] = diffuse;
        assert_color(image.pixel(0, 0), [r, g, b, 128.0], 0.0);
    }
    dx.end().unwrap();
}

#[test]
fn 透過を有効にして描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let list = PrimitiveType::TriangleList;
    let alpha = alpha_graph(&dx, 1, &[[255, 255, 255, 100]]);
    let opaque = opaque_graph(&dx, 1, &[WHITE]);
    let points = rectangle(ALL, [200, 100, 50, 128]);
    for method in METHODS {
        let draw = |graph, trans| {
            render(&dx, || method.draw(&dx, &points, list, graph, trans)).pixel(3, 3)
        };
        let blended = |alpha: f64| {
            [200.0, 100.0, 50.0]
                .into_iter()
                .zip(BACK)
                .map(move |(color, back)| color * alpha + f64::from(back) * (1.0 - alpha))
        };
        let assert_blended = |actual: Rgba, alpha: f64| {
            for (actual, expected) in actual.into_iter().zip(blended(alpha)) {
                assert!(
                    (f64::from(actual) - expected).abs() < BLEND_TOLERANCE,
                    "{method:?}"
                );
            }
        };
        // 透過を無効にすると、`NoBlend`では、アルファによらず上書きする。
        for graph in [None, Some(&alpha), Some(&opaque)] {
            assert_eq!(draw(graph, false), [200, 100, 50, 128], "{method:?}");
        }
        // アルファを持つ画像と、画像がないときは、頂点のアルファも使って混ぜる。
        assert_blended(draw(None, true), 128.0 / 255.0);
        assert_blended(draw(Some(&alpha), true), 128.0 * 100.0 / 255.0 / 255.0);
        // アルファを持たない画像では、混ぜない。
        assert_eq!(draw(Some(&opaque), true), [200, 100, 50, 128], "{method:?}");
    }
    dx.end().unwrap();
}

#[test]
fn 二次元の頂点の奥行きに合わせて補間する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    dx.set_draw_mode(DrawMode::Nearest);
    // 左端の奥行きが1、右端の奥行きが4の四角形。
    let vertices = rectangle(ALL, WHITE).map(|((x, y), uv, _)| {
        let left = x == 0.0;
        Vertex2d {
            position: Vector::new(x, y, 0.5),
            rhw: if left { 1.0 } else { 0.25 },
            uv,
            diffuse: if left {
                ColorU8::new(0, 0, 0, 255)
            } else {
                ColorU8::new(255, 0, 0, 255)
            },
        }
    });
    // 遠近に合わせた補間では、割合が`(t / w1) / ((1 - t) / w0 + t / w1)`になる。
    let ratio = |x: u32| {
        let t = (f64::from(x) + 0.5) / f64::from(WIDTH);
        t * 0.25 / ((1.0 - t) + t * 0.25)
    };
    for indexed in [false, true] {
        let draw = |graph| {
            if indexed {
                dx.draw_polygon_indexed_2d(&vertices, &[0, 1, 2, 3, 4, 5], graph, false)
            } else {
                dx.draw_polygon_2d(&vertices, graph, false)
            }
        };
        let image = render(&dx, || draw(None));
        for x in 0..WIDTH {
            let expected = [ratio(x) * 255.0, 0.0, 0.0, 255.0];
            assert_color(image.pixel(x, 20), expected, 0.65);
        }
    }

    // 画像の座標も同じ割合で変わる。画面の位置は、変換行列を設定していても変わらない。
    let pixels = &pattern()[..4];
    let graph = opaque_graph(&dx, 4, pixels);
    let white = vertices.map(|vertex| Vertex2d {
        diffuse: color(WHITE),
        ..vertex
    });
    dx.set_transform_to_2d(MatrixD::translation(v(3.0, 2.0, 0.0)))
        .unwrap();
    let image = render(&dx, || dx.draw_polygon_2d(&white, Some(&graph), false));
    assert_pixels(&image, |x, y| match x.checked_sub(3) {
        Some(x) if y >= 2 => pixels[(ratio(x) * 4.0) as usize],
        _ => BACK,
    });
    dx.end().unwrap();
}

#[test]
fn 二次元の頂点のz値() {
    let _lock = common::lock();
    for reversed in [false, true] {
        let dx = builder()
            .z_buffer_bit_depth(ZBufferBitDepth::Bit32)
            .use_reversed_z(reversed)
            .init()
            .unwrap();
        dx.set_use_z_buffer_flag(true);
        dx.set_write_z_buffer_flag(true);
        dx.set_draw_z(0.75).unwrap();
        // 左端が0、右端が1の四角形。
        let vertices = rectangle(ALL, RED).map(|point @ ((x, _), ..)| Vertex2d {
            position: Vector::new(point.0.0, point.0.1, x / WIDTH as f32),
            ..vertex_2d(point)
        });
        let depth = |x: u32| {
            let bits = read_back_z_buffer(&dx).unwrap().unwrap()[(5 * WIDTH + x) as usize];
            let depth = f32::from_bits(bits);
            if reversed { 1.0 - depth } else { depth }
        };
        clear(&dx, BACK);
        dx.draw_polygon_2d(&vertices, None, false).unwrap();
        // 頂点が値を持たない図形は、`set_draw_z`の値で比べる。
        dx.draw_polygon(&rectangle(ALL, GREEN).map(vertex), None, false, false)
            .unwrap();
        let image = screen(&dx);
        for x in [0, 20, 47] {
            let expected = (x as f32 + 0.5) / WIDTH as f32;
            assert!((depth(x) - expected).abs() < 1e-6, "{x}");
            assert_eq!(image.pixel(x, 5), RED, "{x}");
        }
        for x in [48, 63] {
            assert!((depth(x) - 0.75).abs() < 1e-6, "{x}");
            assert_eq!(image.pixel(x, 5), GREEN, "{x}");
        }
        dx.end().unwrap();
    }
}

#[test]
fn 二次元の頂点の正しくない値を拒む() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    clear(&dx, BACK);
    let good = vertex_2d(point(1.0, 1.0, RED));
    let check = |bad: Vertex2d| {
        let vertices = [good, good, bad];
        assert_invalid(dx.draw_polygon_2d(&vertices, None, false), "vertices");
        assert_invalid(
            dx.draw_polygon_indexed_2d(&vertices, &[0, 1, 2], None, false),
            "vertices",
        );
    };
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for position in [
            Vector::new(bad, 0.0, 0.5),
            Vector::new(0.0, bad, 0.5),
            Vector::new(0.0, 0.0, bad),
        ] {
            check(Vertex2d { position, ..good });
        }
        for uv in [(bad, 0.0), (0.0, bad)] {
            check(Vertex2d { uv, ..good });
        }
        check(Vertex2d { rhw: bad, ..good });
        for (position, uv) in [
            ((bad, 0.0), (0.0, 0.0)),
            ((0.0, bad), (0.0, 0.0)),
            ((0.0, 0.0), (bad, 0.0)),
            ((0.0, 0.0), (0.0, bad)),
        ] {
            let good = vertex(point(1.0, 1.0, RED));
            let bad = PolygonVertex {
                position,
                uv,
                ..good
            };
            let vertices = [good, good, bad];
            assert_invalid(dx.draw_polygon(&vertices, None, false, false), "vertices");
        }
    }
    for z in [-0.001, 1.001] {
        let position = Vector::new(1.0, 1.0, z);
        check(Vertex2d { position, ..good });
    }
    // 逆数を、`f32`の正規化数で表せない値。
    for rhw in [0.0, -1.0, 1e-40, 5e-39, 1.5e38] {
        check(Vertex2d { rhw, ..good });
    }
    for (z, rhw) in [(0.0, 1e-37), (1.0, 8e37)] {
        let vertex = Vertex2d {
            position: Vector::new(1.0, 1.0, z),
            rhw,
            ..good
        };
        assert_eq!(dx.draw_polygon_2d(&[vertex; 3], None, false), Ok(()));
    }
    assert_eq!(painted_bounds(&screen(&dx), BACK), None);
    dx.end().unwrap();
}

#[test]
fn 三次元の頂点の正しくない値を拒む() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    clear(&dx, BACK);
    let good = vertex_3d(point(1.0, 1.0, RED));
    let check = |bad: Vertex3d<f64>| {
        let vertices = [good, good, bad];
        assert_invalid(dx.draw_polygon_3d(&vertices, None, false), "vertices");
        assert_invalid(
            dx.draw_polygon_indexed_3d(&vertices, &[0, 1, 2], None, false),
            "vertices",
        );
    };
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for position in [v(bad, 0.0, 0.0), v(0.0, bad, 0.0), v(0.0, 0.0, bad)] {
            check(Vertex3d { position, ..good });
        }
        for normal in [v(bad, 0.0, 0.0), v(0.0, bad, 0.0), v(0.0, 0.0, bad)] {
            check(Vertex3d { normal, ..good });
        }
        let bad = bad as f32;
        for uv in [(bad, 0.0), (0.0, bad)] {
            check(Vertex3d { uv, ..good });
        }
    }
    for position in [v(1e39, 0.0, 0.0), v(0.0, -1e39, 0.0), v(0.0, 0.0, 1e39)] {
        check(Vertex3d { position, ..good });
    }
    assert_eq!(painted_bounds(&screen(&dx), BACK), None);
    dx.end().unwrap();
}

#[test]
fn 三次元の描画の設定に従う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let list = PrimitiveType::TriangleList;
    let points = rectangle(Rect::new(8, 6, 40, 30), RED);
    // ワールド行列は、3D描画だけに掛かる。2D描画の変換行列は、2D描画だけに掛かる。
    dx.set_transform_to_world(MatrixD::translation(v(10.0, -5.0, 0.0)))
        .unwrap();
    dx.set_transform_to_2d(MatrixD::translation(v(-3.0, 2.0, 0.0)))
        .unwrap();
    for method in METHODS {
        let image = render(&dx, || method.draw(&dx, &points, list, None, false));
        let expected = match method {
            Method::ThreeD | Method::Indexed3d => Rect::new(18, 11, 50, 35),
            _ => Rect::new(5, 8, 37, 32),
        };
        assert_eq!(painted_bounds(&image, BACK), Some(expected), "{method:?}");
    }
    dx.set_transform_to_world(MatrixD::IDENTITY).unwrap();
    dx.reset_transform_to_2d();

    // フォグも、3D描画だけに掛かる。
    dx.set_fog_enable(true);
    dx.set_fog_color(0, 0, 255);
    dx.set_fog_start_end(0.0, 10.0).unwrap();
    for method in METHODS {
        let image = render(&dx, || method.draw(&dx, &points, list, None, false));
        let expected = match method {
            Method::ThreeD | Method::Indexed3d => BLUE,
            _ => RED,
        };
        assert_eq!(image.pixel(20, 20), expected, "{method:?}");
    }
    dx.end().unwrap();
}

#[test]
fn 三次元の頂点は原点から遠くても位置がずれない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let far = v(1.0e10, -2.0e10, 3.0e10);
    let graph = opaque_graph(&dx, 4, &pattern());
    let list = PrimitiveType::TriangleList;
    // 画素の中心が辺に重ならない、`f64`で正確に表せる座標。
    let points = [(5.25, 6.25), (50.25, 10.25), (20.25, 40.25)]
        .map(|(x, y)| ((x, y), (x / 64.0, y / 48.0), WHITE));
    let vertices = points.map(vertex_3d);
    let moved = |offset: VectorD| {
        vertices.map(|vertex| Vertex3d {
            position: vertex.position + offset,
            ..vertex
        })
    };
    set_ortho_camera(&dx);
    let expected = render(&dx, || {
        dx.draw_primitive_3d(&vertices, list, Some(&graph), false)
    });
    let bounds = painted_bounds(&expected, BACK);
    assert_eq!(bounds, Some(Rect::new(5, 6, 50, 40)));

    dx.set_camera_position_and_target_up_vec_y(far, far + v(0.0, 0.0, 1.0))
        .unwrap();
    let image = render(&dx, || {
        dx.draw_primitive_3d(&moved(far), list, Some(&graph), false)
    });
    assert_eq!(image, expected);
    let image = render(&dx, || {
        dx.draw_primitive_indexed_3d(&moved(far), &[0, 1, 2], list, Some(&graph), false)
    });
    assert_eq!(image, expected);
    // `f32`の頂点でも、ワールド行列で遠くへ動かせばずれない。
    dx.set_transform_to_world(MatrixD::translation(far))
        .unwrap();
    let vertices = vertices.map(|vertex| Vertex3d {
        position: Vector::new(
            vertex.position.x as f32,
            vertex.position.y as f32,
            vertex.position.z as f32,
        ),
        normal: Vector::new(0.0, 0.0, -1.0),
        uv: vertex.uv,
        diffuse: vertex.diffuse,
        specular: vertex.specular,
    });
    let image = render(&dx, || dx.draw_polygon_3d(&vertices, Some(&graph), false));
    assert_eq!(image, expected);
    dx.end().unwrap();
}

#[test]
fn 使えない画像を拒む() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let list = PrimitiveType::TriangleList;
    let points = rectangle(ALL, RED);
    let options = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let cube_map = dx.make_graph_with_options(4, 4, &options).unwrap();
    for method in METHODS {
        assert_invalid(
            method.draw(&dx, &points, list, Some(&cube_map), false),
            "graph",
        );
    }
    let target = dx.make_screen(8, 8, false).unwrap();
    dx.set_draw_screen(&target).unwrap();
    for method in METHODS {
        assert_eq!(
            method.draw(&dx, &points, list, Some(&target), false),
            Err(Error::Graphics(GraphicsError::DrawScreenInUse)),
            "{method:?}"
        );
    }
    dx.end().unwrap();

    let graph = target;
    let dx = common::builder().not_draw(true).init().unwrap();
    for method in METHODS {
        assert_eq!(
            method.draw(&dx, &points, list, Some(&graph), false),
            Err(Error::HandleOwnerMismatch),
            "{method:?}"
        );
        assert_eq!(
            method.draw(&dx, &points, list, None, false),
            Err(Error::Graphics(GraphicsError::Disabled)),
            "{method:?}"
        );
    }
}

#[test]
fn 縮小して描くと大きさに合うミップマップを使う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    // 32×16から1×1までのミップマップ。大きさごとに色を変える。
    let level_color = |level: u8| [10 + level * 40, 200 - level * 30, level * 9, 255];
    let data = (0..6)
        .flat_map(|level| {
            let pixel_num = (32 >> level) * (16_usize >> level).max(1);
            std::iter::repeat_n(level_color(level), pixel_num).flatten()
        })
        .collect();
    let format = ChannelFormat::new(4, ChannelType::U8).unwrap();
    let format = TextureFormat::Normal(format.into());
    let image = TextureImage::new(format, 32, 16, 6, false, data).unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("texture.dds");
    dx.save_texture_image_to_dds(&path, &image).unwrap();
    let graph = dx.load_graph(&path).unwrap();
    for method in METHODS {
        for draw_mode in [DrawMode::Nearest, DrawMode::Bilinear] {
            dx.set_draw_mode(draw_mode);
            for level in 0..4 {
                let rect = Rect::new(8, 8, 8 + (32 >> level), 8 + (16 >> level));
                let points = rectangle(rect, WHITE);
                let image = render(&dx, || {
                    method.draw(
                        &dx,
                        &points,
                        PrimitiveType::TriangleList,
                        Some(&graph),
                        false,
                    )
                });
                assert_pixels(&image, |x, y| {
                    if rect.contains_point((x as i32, y as i32)) {
                        level_color(level)
                    } else {
                        BACK
                    }
                });
            }
        }
    }
    dx.end().unwrap();
}
