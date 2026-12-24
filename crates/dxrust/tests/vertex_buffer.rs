//! 頂点バッファと索引バッファの作成と更新、ライブラリのシェーダーで描く関数の試験。
//!
//! 描く範囲の期待値は、頂点の座標と、Direct3D 11の図形の作り方から決めた。設定との組み合わせの期待値は、同じ頂点を
//! `draw_primitive_3d`で描いた画面にする。`draw_primitive_3d`の結果は、`polygon.rs`、`light.rs`、`depth_fog.rs`などの
//! 試験で、仕様から求めた値と比べている。

#![cfg(windows)]

mod common;

use std::ops::{Bound, RangeBounds};

use common::{
    TempDir,
    assert_pixels,
    graph::{Rgba, alpha_graph, clear, color, screen},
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
};
use dxrust::{
    BlendMode,
    BufferIndex,
    BufferVertex,
    CmpType,
    ColorF,
    ColorU8,
    CoreError,
    Culling,
    Dx,
    Error,
    FeatureLevel,
    Float2,
    FogMode,
    Graph,
    GraphicsError,
    HandleType,
    IndexBuffer,
    LightRangeAtten,
    MaterialParam,
    MatrixD,
    PrimitiveType,
    Rect,
    ShadowMap,
    ShapeStyle,
    TextureAddressMode,
    Vector,
    VectorD,
    Vertex3d,
    Vertex3dShader,
    VertexBuffer,
    testing::{Image, read_back_shadow_map},
};

const BACK: Rgba = [90, 80, 70, 255];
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

fn to_vector(VectorD { x, y, z }: VectorD) -> Vector {
    Vector::new(x as f32, y as f32, z as f32)
}

fn vertex(position: VectorD, diffuse: Rgba) -> Vertex3d {
    Vertex3d {
        position: to_vector(position),
        normal: Vector::new(0.0, 0.0, -1.0),
        uv: (0.0, 0.0),
        diffuse: color(diffuse),
        specular: color([0; 4]),
    }
}

/// 画面の座標の点を並べた、1色の頂点。
fn flat(points: &[(f64, f64)], diffuse: Rgba) -> Vec<Vertex3d> {
    points
        .iter()
        .map(|&(x, y)| vertex(ortho(x, y, 10.0), diffuse))
        .collect()
}

fn vertex_buffer<V: BufferVertex>(dx: &Dx, vertices: &[V]) -> VertexBuffer<V> {
    let buffer = dx.create_vertex_buffer(vertices.len()).unwrap();
    dx.set_vertex_buffer_data(0, vertices, &buffer).unwrap();
    buffer
}

fn index_buffer<I: BufferIndex>(dx: &Dx, indices: &[I]) -> IndexBuffer<I> {
    let buffer = dx.create_index_buffer(indices.len()).unwrap();
    dx.set_index_buffer_data(0, indices, &buffer).unwrap();
    buffer
}

fn vertex_data<V: BufferVertex>(dx: &Dx, buffer: &VertexBuffer<V>) -> Vec<V> {
    dx.update_vertex_buffer(buffer, .., |vertices| vertices.to_vec())
        .unwrap()
}

fn index_data<I: BufferIndex>(dx: &Dx, buffer: &IndexBuffer<I>) -> Vec<I> {
    dx.update_index_buffer(buffer, .., |indices| indices.to_vec())
        .unwrap()
}

#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, name: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) => {
            assert_eq!(actual, name);
        }
        result => panic!("{result:?}"),
    }
}

/// 画面を塗り、Zバッファを初めの値に戻してから描いた画面を返す。
#[track_caller]
fn render(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

/// 2つの画面が、丸めの誤差の1を除いて等しく、何かを描いていることを確かめる。
#[track_caller]
fn assert_same(actual: &Image, expected: &Image, label: &str) {
    assert!(
        painted_bounds(expected, BACK).is_some(),
        "{label}: 描いていない"
    );
    for y in 0..expected.height {
        for x in 0..expected.width {
            let (a, b) = (actual.pixel(x, y), expected.pixel(x, y));
            let near = a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1);
            assert!(near, "{label}: 画素({x}, {y}) {a:?} {b:?}");
        }
    }
}

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx
}

const TRIANGLE: [(f64, f64); 3] = [(5.2, 3.3), (50.7, 8.1), (20.4, 40.6)];

#[test]
fn 頂点バッファの全体を三角形として描く() {
    let _lock = common::lock();
    let dx = init();
    let other = [(40.3, 25.2), (60.6, 25.2), (60.6, 45.1)];
    let vertices = [flat(&TRIANGLE, RED), flat(&other, GREEN)].concat();
    let buffer = vertex_buffer(&dx, &vertices);
    let expected = |x, y| {
        if in_polygon(&other, x, y) {
            GREEN
        } else if in_polygon(&TRIANGLE, x, y) {
            RED
        } else {
            BACK
        }
    };
    let image = render(&dx, || {
        dx.draw_polygon_3d_use_vertex_buffer(&buffer, None, false)
    });
    assert_pixels(&image, expected);

    // 番号で、2つの三角形の順序と、頂点の順序を替える。
    let small = index_buffer(&dx, &[5_u16, 3, 4, 1, 2, 0]);
    let image = render(&dx, || {
        dx.draw_polygon_indexed_3d_use_vertex_buffer(&buffer, &small, None, false)
    });
    assert_pixels(&image, expected);
    let large = index_buffer(&dx, &[0_u32, 1, 2]);
    let image = render(&dx, || {
        dx.draw_polygon_indexed_3d_use_vertex_buffer(&buffer, &large, None, false)
    });
    assert_pixels(&image, |x, y| {
        if in_polygon(&TRIANGLE, x, y) {
            RED
        } else {
            BACK
        }
    });
}

/// 頂点ごとに違う色と画像の座標を持ち、どの種類の図形でも重なり方が変わる頂点。
fn varied_vertices() -> Vec<Vertex3d> {
    [
        (4.3, 4.2, 5.0),
        (21.2, 2.4, 90.0),
        (12.6, 24.3, 20.0),
        (35.4, 17.8, 60.0),
        (25.3, 44.6, 30.0),
        (48.7, 29.4, 10.0),
        (43.6, 6.7, 40.0),
        (61.3, 14.2, 70.0),
        (58.2, 43.4, 15.0),
        (7.4, 38.3, 35.0),
        (30.2, 9.7, 45.0),
        (16.8, 33.6, 25.0),
    ]
    .iter()
    .enumerate()
    .map(|(i, &(x, y, z))| {
        let step = i as u8 * 15;
        Vertex3d {
            position: to_vector(ortho(x, y, z)),
            normal: Vector::new(x as f32 / 32.0 - 1.0, 1.0 - y as f32 / 24.0, -1.5),
            uv: (x as f32 / 40.0, y as f32 / 30.0),
            diffuse: ColorU8::new(255 - step, 60 + step, (i * 35 % 250) as u8, 255 - step),
            specular: ColorU8::new(step, 255 - step, 100, 0),
        }
    })
    .collect()
}

#[test]
fn すべての種類の図形を範囲と番号で描く() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_z_buffer_3d(true);
    dx.set_write_z_buffer_3d(true);
    let vertices = varied_vertices();
    let buffer = vertex_buffer(&dx, &vertices);
    // 0番目から3番目は、`base_vertex`の3を足すと、3番目から6番目の頂点になる。
    let indices = [9_u16, 9, 0, 3, 1, 8, 5, 2, 9];
    let small = index_buffer(&dx, &indices);
    let large = index_buffer(&dx, &indices.map(u32::from));
    for primitive_type in ALL_TYPES {
        // 全体、始めから、途中から途中まで、終わりまで、1つの図形。
        for (range, label) in [
            (0..12, "全体"),
            (0..6, "始め"),
            (3..9, "途中"),
            (6..12, "終わり"),
        ] {
            let label = format!("{primitive_type:?} {label}");
            let expected = render(&dx, || {
                dx.draw_primitive_3d(&vertices[range.clone()], primitive_type, None, true)
            });
            let actual = render(&dx, || {
                let range = range.clone();
                dx.draw_primitive_3d_use_vertex_buffer(&buffer, primitive_type, range, None, true)
            });
            assert_same(&actual, &expected, &label);
        }
        for base_vertex in [0, 2] {
            let label = format!("{primitive_type:?} 番号 {base_vertex}");
            let used = &indices[2..8];
            let expected = render(&dx, || {
                let vertices = &vertices[base_vertex..];
                dx.draw_primitive_indexed_3d(vertices, used, primitive_type, None, true)
            });
            let base_vertex = base_vertex as i32;
            let actual = render(&dx, || {
                dx.draw_primitive_indexed_3d_use_vertex_buffer(
                    &buffer,
                    &small,
                    primitive_type,
                    base_vertex,
                    2..8,
                    None,
                    true,
                )
            });
            assert_same(&actual, &expected, &label);
            let actual = render(&dx, || {
                dx.draw_primitive_indexed_3d_use_vertex_buffer(
                    &buffer,
                    &large,
                    primitive_type,
                    base_vertex,
                    2..8,
                    None,
                    true,
                )
            });
            assert_same(&actual, &expected, &label);
        }
    }
}

#[test]
fn 負の値を番号に足す() {
    let _lock = common::lock();
    let dx = init();
    let vertices = varied_vertices();
    let buffer = vertex_buffer(&dx, &vertices);
    let indices = index_buffer(&dx, &[100_u16, 101, 102, 103, 104, 105]);
    for primitive_type in ALL_TYPES {
        let draw = |base_vertex| {
            dx.draw_primitive_indexed_3d_use_vertex_buffer(
                &buffer,
                &indices,
                primitive_type,
                base_vertex,
                ..,
                None,
                false,
            )
        };
        for (base_vertex, start) in [(-100, 0), (-97, 3), (-94, 6)] {
            let expected = render(&dx, || {
                let vertices = &vertices[start..start + 6];
                dx.draw_primitive_3d(vertices, primitive_type, None, false)
            });
            let label = format!("{primitive_type:?} {base_vertex}");
            assert_same(&render(&dx, || draw(base_vertex)), &expected, &label);
        }
        // 最小の番号が負になる値と、最大の番号が頂点の数になる値。
        for base_vertex in [-101, -93, i32::MIN, i32::MAX] {
            clear(&dx, BACK);
            assert_invalid(draw(base_vertex), "base_vertex");
            assert_pixels(&screen(&dx), |_, _| BACK);
        }
    }
}

/// 頂点バッファの2つの関数で描いた画面を、`draw_polygon_3d`と比べる。
///
/// `draw_polygon_3d`が設定したライトなどに頼っていないことも確かめるため、頂点バッファを先に描く。
#[track_caller]
fn compare(dx: &Dx, graph: Option<&Graph>, trans: bool, label: &str) {
    let vertices = varied_vertices();
    let buffer = vertex_buffer(dx, &vertices);
    let indices: Vec<_> = (0..12_u16).collect();
    let indices = index_buffer(dx, &indices);
    let actual = render(dx, || {
        dx.draw_polygon_3d_use_vertex_buffer(&buffer, graph, trans)
    });
    let expected = render(dx, || dx.draw_polygon_3d(&vertices, graph, trans));
    assert_same(&actual, &expected, label);
    let actual = render(dx, || {
        dx.draw_polygon_indexed_3d_use_vertex_buffer(&buffer, &indices, graph, trans)
    });
    assert_same(&actual, &expected, label);
}

/// 輝度や不透明度を掛けても、頂点の色が整数になる値にする。
fn set_exact_bright(dx: &Dx) {
    dx.set_draw_bright(102, 204, 153);
}

fn small_graph(dx: &Dx) -> Graph {
    let pixels = [
        [255, 100, 50, 255],
        [50, 255, 100, 200],
        [100, 50, 255, 128],
        [255, 255, 255, 60],
    ];
    alpha_graph(dx, 2, &pixels)
}

#[test]
fn ブレンドモードと画像と輝度に従う() {
    let _lock = common::lock();
    let dx = init();
    let graph = small_graph(&dx);
    set_exact_bright(&dx);
    for blend in [
        BlendMode::NoBlend,
        BlendMode::Alpha,
        BlendMode::Add,
        BlendMode::Sub,
        BlendMode::Mul,
        BlendMode::InvDestColor,
        BlendMode::InvSrc,
        BlendMode::MulAlpha,
        BlendMode::AlphaX4,
        BlendMode::AddX4,
        BlendMode::SrcColor,
        BlendMode::HalfAdd,
        BlendMode::PmaAlpha,
        BlendMode::PmaAdd,
        BlendMode::PmaSub,
        BlendMode::PmaInvSrc,
        BlendMode::PmaAlphaX4,
        BlendMode::PmaAddX4,
        BlendMode::SpineNormal,
        BlendMode::SpineAdditive,
        BlendMode::SpineMultiply,
        BlendMode::SpineScreen,
    ] {
        dx.set_draw_blend_mode(blend, 204);
        for graph in [None, Some(&graph)] {
            for trans in [false, true] {
                let label = format!("{blend:?} 画像{} {trans}", graph.is_some());
                compare(&dx, graph, trans, &label);
            }
        }
    }
}

#[test]
fn 描画の設定に従う() {
    let _lock = common::lock();
    let dx = init();
    let graph = small_graph(&dx);
    let check = |label: &str| {
        compare(&dx, None, true, label);
        compare(&dx, Some(&graph), true, label);
    };
    dx.set_draw_alpha_test(Some((CmpType::Greater, 150)));
    check("アルファテスト");
    dx.set_draw_alpha_test(None);
    dx.set_ignore_draw_graph_color(true);
    check("画像の色を使わない");
    dx.set_ignore_draw_graph_color(false);
    dx.set_draw_area(Rect::new(10, 12, 50, 33));
    check("描く範囲");
    dx.set_draw_area_full();
    for culling in [Culling::Left, Culling::Right] {
        dx.set_use_back_culling(culling);
        check(&format!("{culling:?}"));
    }
    dx.set_use_back_culling(Culling::None);
    dx.set_texture_address_mode(TextureAddressMode::Wrap, None)
        .unwrap();
    dx.set_texture_address_transform(
        Float2::new(0.25, 0.5),
        Float2::new(2.0, 1.5),
        Float2::new(0.0, 0.0),
        0.3,
    )
    .unwrap();
    check("画像の座標の変換");
}

#[test]
fn ワールド行列とカメラとフォグに従う() {
    let _lock = common::lock();
    let dx = init();
    set_perspective_camera(&dx, 1.0, 1000.0);
    let world = MatrixD::scaling(v(1.0, 1.3, 0.4))
        * MatrixD::rotation_y(0.4)
        * MatrixD::rotation_z(-0.2)
        * MatrixD::translation(v(3.0, -2.0, 40.0));
    dx.set_transform_to_world(world).unwrap();
    compare(&dx, None, false, "フォグなし");
    dx.set_fog_enable(true);
    dx.set_fog_mode(FogMode::Linear);
    dx.set_fog_color(200, 100, 50);
    dx.set_fog_start_end(40.0, 80.0).unwrap();
    compare(&dx, None, false, "奥行きのフォグ");
    dx.set_vertical_fog_enable(true);
    dx.set_vertical_fog_mode(FogMode::Linear);
    dx.set_vertical_fog_color(20, 200, 250);
    dx.set_vertical_fog_start_end(-30.0, 30.0).unwrap();
    compare(&dx, None, false, "両方のフォグ");
    dx.set_fog_enable(false);
    compare(&dx, None, false, "高さのフォグ");
}

/// ビュー行列に回転があるカメラを使う。
#[test]
fn 傾いたカメラとフォグとライトに従う() {
    let _lock = common::lock();
    let dx = init();
    set_perspective_camera(&dx, 1.0, 1000.0);
    dx.set_camera_position_and_target_up_vec_y(v(30.0, 25.0, -20.0), v(0.0, 0.0, 40.0))
        .unwrap();
    let world = MatrixD::scaling(v(1.0, 1.3, 0.4)) * MatrixD::translation(v(3.0, -2.0, 40.0));
    dx.set_transform_to_world(world).unwrap();
    compare(&dx, None, false, "フォグなし");
    dx.set_use_lighting(true);
    for pixel_lighting in [true, false] {
        dx.set_use_pixel_lighting(pixel_lighting);
        compare(&dx, None, false, "ライト");
    }
    dx.set_use_lighting(false);
    dx.set_vertical_fog_enable(true);
    dx.set_vertical_fog_mode(FogMode::Linear);
    dx.set_vertical_fog_color(20, 200, 250);
    dx.set_vertical_fog_start_end(-30.0, 30.0).unwrap();
    compare(&dx, None, false, "高さのフォグ");
    dx.set_use_lighting(true);
    compare(&dx, None, false, "高さのフォグとライト");
}

#[test]
fn ライトとマテリアルに従う() {
    let _lock = common::lock();
    let dx = init();
    let graph = small_graph(&dx);
    dx.set_use_lighting(true);
    let range_atten = LightRangeAtten {
        range: 200.0,
        atten0: 0.5,
        atten1: 0.01,
        atten2: 0.0,
    };
    let _light = dx
        .create_point_light_handle(v(5.0, 10.0, -20.0), range_atten)
        .unwrap();
    // 拡大率が軸ごとに違うと、法線は、座標とは違う変わり方をする。
    let world = MatrixD::scaling(v(1.1, 0.7, 2.0)) * MatrixD::rotation_z(0.2);
    dx.set_transform_to_world(world).unwrap();
    let material = MaterialParam {
        diffuse: ColorF::new(0.9, 0.4, 0.6, 0.8),
        ambient: ColorF::new(0.2, 0.1, 0.0, 1.0),
        specular: ColorF::new(0.3, 0.8, 0.5, 1.0),
        emissive: ColorF::new(0.0, 0.05, 0.1, 1.0),
        power: 7.0,
    };
    dx.set_material_param(material).unwrap();
    set_exact_bright(&dx);
    dx.set_draw_blend_mode(BlendMode::Alpha, 204);
    for pixel_lighting in [true, false] {
        dx.set_use_pixel_lighting(pixel_lighting);
        for (diffuse, vertex_specular, specular) in [
            (true, true, true),
            (false, true, true),
            (true, false, true),
            (false, false, true),
            (true, true, false),
        ] {
            dx.set_material_use_vert_dif_color(diffuse);
            dx.set_material_use_vert_spc_color(vertex_specular);
            dx.set_use_specular(specular);
            for blend in [BlendMode::Alpha, BlendMode::InvSrc] {
                dx.set_draw_blend_mode(blend, 204);
                let label = format!(
                    "画素ごと{pixel_lighting} {diffuse} {vertex_specular} {specular} {blend:?}"
                );
                compare(&dx, None, true, &label);
                compare(&dx, Some(&graph), true, &label);
            }
        }
    }
    // ライトを使わなくても、マテリアルの色は使う。
    dx.set_use_lighting(false);
    dx.set_material_use_vert_dif_color(false);
    compare(&dx, Some(&graph), true, "ライトなし");
}

#[test]
fn 法線の長さは結果に影響しない() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(true);
    let mut vertices = varied_vertices();
    for pixel_lighting in [true, false] {
        dx.set_use_pixel_lighting(pixel_lighting);
        let mut draw = |scales: [f32; 3]| {
            for (i, vertex) in vertices.iter_mut().enumerate() {
                let normal = varied_vertices()[i].normal;
                vertex.normal = normal * scales[i % 3];
            }
            let buffer = vertex_buffer(&dx, &vertices);
            render(&dx, || {
                dx.draw_polygon_3d_use_vertex_buffer(&buffer, None, false)
            })
        };
        let expected = draw([1.0; 3]);
        // 頂点ごとに長さが違っても、間の向きは変わらない。
        for scales in [[1e-30, 1.0, 100.0], [1e30, 1e-3, 1e37]] {
            assert_same(&draw(scales), &expected, &format!("{scales:?}"));
        }
        // 長さが0の法線でも、色が決まる。
        let zero = draw([0.0; 3]);
        let vertices: Vec<_> = varied_vertices()
            .into_iter()
            .map(|vertex| Vertex3d {
                normal: Vector::new(0.0, 0.0, 0.0),
                ..vertex
            })
            .collect();
        let expected = render(&dx, || dx.draw_polygon_3d(&vertices, None, false));
        assert_same(&zero, &expected, "長さが0の法線");
    }
}

/// シャドウマップの試験で使う光の向き。
const LIGHT_DIRECTION: VectorD = VectorD::new(0.3, -0.4, 0.8);

fn make_shadow_map(dx: &Dx) -> ShadowMap {
    let map = dx.make_shadow_map(128, 128).unwrap();
    dx.set_shadow_map_light_direction(&map, LIGHT_DIRECTION)
        .unwrap();
    dx.set_shadow_map_draw_area(&map, v(-60.0, -50.0, 0.0), v(60.0, 50.0, 100.0))
        .unwrap();
    map
}

/// `draw`で描いたシャドウマップの深度。
#[track_caller]
fn record_depths(dx: &Dx, map: &ShadowMap, draw: impl FnOnce() -> Result<(), Error>) -> Vec<f32> {
    dx.shadow_map_draw(map, draw).unwrap();
    read_back_shadow_map(dx, map).unwrap()
}

#[test]
fn シャドウマップに深度を描く() {
    let _lock = common::lock();
    for reversed_z in [false, true] {
        let dx = builder().use_reversed_z(reversed_z).init().unwrap();
        set_ortho_camera(&dx);
        let map = make_shadow_map(&dx);
        let graph = small_graph(&dx);
        let mut vertices = varied_vertices();
        for vertex in &mut vertices {
            vertex.diffuse.a = 255;
        }
        let buffer = vertex_buffer(&dx, &vertices);
        let indices = index_buffer(&dx, &(0..12).collect::<Vec<u16>>());
        dx.set_transform_to_world(
            MatrixD::rotation_z(0.3) * MatrixD::translation(v(2.0, 1.0, 5.0)),
        )
        .unwrap();
        // ライトは、深度に影響しない。
        dx.set_use_lighting(true);
        let mut covered = Vec::new();
        for (graph, trans) in [(None, false), (Some(&graph), true)] {
            let actual = [
                record_depths(&dx, &map, || {
                    dx.draw_polygon_3d_use_vertex_buffer(&buffer, graph, trans)
                }),
                record_depths(&dx, &map, || {
                    dx.draw_polygon_indexed_3d_use_vertex_buffer(&buffer, &indices, graph, trans)
                }),
            ];
            let expected = record_depths(&dx, &map, || dx.draw_polygon_3d(&vertices, graph, trans));
            covered.push(expected.iter().filter(|&&depth| depth < 1.0).count());
            for actual in actual {
                assert_eq!(actual.len(), expected.len());
                for (i, (actual, expected)) in actual.iter().zip(&expected).enumerate() {
                    // 16ビットの小数の間隔は、1未満では最大で2^-11になる。
                    assert!(
                        (actual - expected).abs() <= 1.0 / 2048.0,
                        "{i} {actual} {expected}"
                    );
                }
            }
        }
        // 画像の、不透明度が半分より小さい部分は、記録しない。
        assert!(
            covered[1] > 100 && covered[0] > covered[1] + 100,
            "{covered:?}"
        );
        dx.end().unwrap();
    }
}

#[test]
fn シャドウマップの影を受ける() {
    let _lock = common::lock();
    let dx = init();
    let map = make_shadow_map(&dx);
    // 画面の左側に影を落とす。光は右下に進むので、影の右端は、奥の面ほど右になる。
    let occluder = [(10.0, -200.0), (10.0, 250.0), (-400.0, 24.0)]
        .map(|(x, y)| vertex(ortho(x, y, 2.0), WHITE));
    dx.shadow_map_draw(&map, || dx.draw_polygon_3d(&occluder, None, false))
        .unwrap();
    dx.set_use_lighting(true);
    dx.set_light_direction(LIGHT_DIRECTION).unwrap();
    let vertices = varied_vertices();
    let buffer = vertex_buffer(&dx, &vertices);
    let draw = || {
        render(&dx, || {
            dx.draw_polygon_3d_use_vertex_buffer(&buffer, None, false)
        })
    };
    let check = |label: &str| {
        for pixel_lighting in [true, false] {
            dx.set_use_pixel_lighting(true);
            dx.set_use_shadow_map(1, None).unwrap();
            let lit = draw();
            dx.set_use_pixel_lighting(pixel_lighting);
            dx.set_use_shadow_map(1, Some(&map)).unwrap();
            compare(&dx, None, false, label);
            let shadowed = draw();
            let mut count = [0; 2];
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    if lit.pixel(x, y) != BACK {
                        count[usize::from(lit.pixel(x, y) != shadowed.pixel(x, y))] += 1;
                    }
                }
            }
            assert!(count.iter().all(|&count| count > 100), "{label} {count:?}");
        }
    };
    check("正面のカメラ");
    dx.set_transform_to_world(MatrixD::translation(v(1.0, -2.0, 3.0)))
        .unwrap();
    dx.set_camera_position_and_target_up_vec_y(v(9.0, 6.0, -10.0), v(0.0, 0.0, 40.0))
        .unwrap();
    check("傾いたカメラ");
}

#[test]
fn zバッファに従う() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_z_buffer_3d(true);
    dx.set_write_z_buffer_3d(true);
    let far = [(2.3, 2.3), (61.6, 2.3), (2.3, 45.1)];
    let near = [(2.3, 2.3), (30.6, 2.3), (2.3, 45.6)];
    let mut vertices = [flat(&near, RED), flat(&far, GREEN)].concat();
    for vertex in &mut vertices[3..] {
        vertex.position.z = 50.0;
    }
    let buffer = vertex_buffer(&dx, &vertices);
    // 奥の三角形を後に描いても、手前の三角形が残る。
    let image = render(&dx, || {
        dx.draw_polygon_3d_use_vertex_buffer(&buffer, None, false)
    });
    assert_pixels(&image, |x, y| {
        if in_polygon(&near, x, y) {
            RED
        } else if in_polygon(&far, x, y) {
            GREEN
        } else {
            BACK
        }
    });
    // 後の普通の描画も、頂点バッファの図形に隠れる。
    let mut middle = flat(&far, BLUE);
    for vertex in &mut middle {
        vertex.position.z = 30.0;
    }
    dx.draw_polygon_3d(&middle, None, false).unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        if in_polygon(&near, x, y) {
            RED
        } else if in_polygon(&far, x, y) {
            BLUE
        } else {
            BACK
        }
    });
}

#[test]
fn 最大の番号で続けて描く図形を切る() {
    let _lock = common::lock();
    let dx = init();
    let (left, right) = (
        [(3.2, 5.3), (3.2, 40.6), (25.4, 5.3), (25.4, 40.6)],
        [(35.2, 5.3), (35.2, 40.6), (60.4, 5.3), (60.4, 40.6)],
    );
    let vertices = [flat(&left, RED), flat(&right, GREEN)].concat();
    let buffer = vertex_buffer(&dx, &vertices);
    let draw_16 = |indices: &[u16], primitive_type, base_vertex| {
        let indices = index_buffer(&dx, indices);
        dx.draw_primitive_indexed_3d_use_vertex_buffer(
            &buffer,
            &indices,
            primitive_type,
            base_vertex,
            ..,
            None,
            false,
        )
    };
    let draw_32 = |indices: &[u32], primitive_type| {
        let indices = index_buffer(&dx, indices);
        dx.draw_primitive_indexed_3d_use_vertex_buffer(
            &buffer,
            &indices,
            primitive_type,
            0,
            ..,
            None,
            false,
        )
    };
    let two_boxes = |x: u32, y: u32| {
        let in_box = |left: f64, right: f64| {
            let (x, y) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            (left..right).contains(&x) && (5.3..40.6).contains(&y)
        };
        if in_box(3.2, 25.4) {
            RED
        } else if in_box(35.2, 60.4) {
            GREEN
        } else {
            BACK
        }
    };
    let strip = PrimitiveType::TriangleStrip;
    let image = render(&dx, || {
        draw_16(&[0, 1, 2, 3, u16::MAX, 4, 5, 6, 7], strip, 0)
    });
    assert_pixels(&image, two_boxes);
    let image = render(&dx, || draw_32(&[0, 1, 2, 3, u32::MAX, 4, 5, 6, 7], strip));
    assert_pixels(&image, two_boxes);

    // 線は、切れたところをつながない。
    let line = PrimitiveType::LineStrip;
    let image = render(&dx, || draw_16(&[0, 1, u16::MAX, 4, 5], line, 0));
    let joined = render(&dx, || draw_16(&[0, 1, 4, 5], line, 0));
    let middle = |image: &Image| (28..33).any(|x| (0..HEIGHT).any(|y| image.pixel(x, y) != BACK));
    assert!(!middle(&image));
    assert!(middle(&joined));

    // すべてが図形を切る番号なら、`base_vertex`によらず、何も描かない。
    clear(&dx, BACK);
    draw_16(&[u16::MAX; 3], strip, i32::MAX).unwrap();
    assert_pixels(&screen(&dx), |_, _| BACK);

    // 続けて描く種類でなければ、図形を切らない。16ビットの最大の番号は、32ビットでも切らない。
    let types = [
        PrimitiveType::PointList,
        PrimitiveType::TriangleList,
        PrimitiveType::TriangleFan,
    ];
    for primitive_type in types {
        assert_invalid(draw_16(&[0, 1, u16::MAX], primitive_type, 0), "base_vertex");
        assert_invalid(draw_32(&[0, 1, u32::MAX], primitive_type), "base_vertex");
    }
    let line_list = PrimitiveType::LineList;
    assert_invalid(draw_16(&[0, u16::MAX], line_list, 0), "base_vertex");
    assert_invalid(draw_32(&[0, 1, 0xffff], strip), "base_vertex");
}

#[test]
fn 描けない範囲と数を拒む() {
    let _lock = common::lock();
    let dx = init();
    let buffer = vertex_buffer(&dx, &varied_vertices());
    let indices = index_buffer(&dx, &[0_u16; 12]);
    // 図形を作れない数の例。
    let bad_num = |primitive_type| match primitive_type {
        PrimitiveType::PointList => None,
        PrimitiveType::LineList | PrimitiveType::LineStrip => Some(1),
        _ => Some(2),
    };
    clear(&dx, BACK);
    for primitive_type in ALL_TYPES {
        let draw = |range: std::ops::Range<usize>| {
            [
                dx.draw_primitive_3d_use_vertex_buffer(
                    &buffer,
                    primitive_type,
                    range.clone(),
                    None,
                    false,
                ),
                dx.draw_primitive_indexed_3d_use_vertex_buffer(
                    &buffer,
                    &indices,
                    primitive_type,
                    0,
                    range,
                    None,
                    false,
                ),
            ]
        };
        for start in [0, 12] {
            assert_eq!(draw(start..start), [Ok(()), Ok(())]);
        }
        #[expect(clippy::reversed_empty_ranges, reason = "逆の範囲を断ることを試すため")]
        let ranges = [0..13, 7..13, 13..13, 6..0, 0..usize::MAX];
        for range in ranges {
            for result in draw(range) {
                assert_invalid(result, "range");
            }
        }
        if let Some(num) = bad_num(primitive_type) {
            for result in draw(3..3 + num) {
                assert_invalid(result, "range");
            }
        }
    }
    let list = PrimitiveType::TriangleList;
    let result = dx.draw_primitive_3d_use_vertex_buffer(&buffer, list, 0..4, None, false);
    assert_invalid(result, "range");
    let odd = dx.create_vertex_buffer(4).unwrap();
    let result = dx.draw_polygon_3d_use_vertex_buffer(&odd, None, false);
    assert_invalid(result, "range");
    let odd = dx.create_index_buffer::<u32>(5).unwrap();
    let result = dx.draw_polygon_indexed_3d_use_vertex_buffer(&buffer, &odd, None, false);
    assert_invalid(result, "range");
    assert_pixels(&screen(&dx), |_, _| BACK);
}

#[test]
fn 番号は使う範囲だけを今の内容で確かめる() {
    let _lock = common::lock();
    let dx = init();
    let buffer = vertex_buffer(&dx, &flat(&TRIANGLE, RED));
    let indices = index_buffer(&dx, &[3_u16, 0, 1, 2, 3]);
    let draw = |range| {
        dx.draw_primitive_indexed_3d_use_vertex_buffer(
            &buffer,
            &indices,
            PrimitiveType::TriangleList,
            0,
            range,
            None,
            false,
        )
    };
    for _ in 0..2 {
        assert_eq!(draw(1..4), Ok(()));
        assert_invalid(draw(0..3), "base_vertex");
        assert_invalid(draw(2..5), "base_vertex");
    }
    // 内容を変えると、調べ直す。
    dx.set_index_buffer_data(0, &[0], &indices).unwrap();
    assert_eq!(draw(0..3), Ok(()));
    dx.update_index_buffer(&indices, 2..3, |indices| indices[0] = 7)
        .unwrap();
    assert_invalid(draw(0..3), "base_vertex");
    assert_invalid(draw(1..4), "base_vertex");
}

/// 図形を切る番号かどうかは種類で変わるので、同じ範囲でも、種類ごとに調べる。
#[test]
fn 同じ番号を種類を替えて描く() {
    let _lock = common::lock();
    let dx = init();
    let buffer = vertex_buffer(&dx, &varied_vertices());
    let (strip, list) = (PrimitiveType::TriangleStrip, PrimitiveType::TriangleList);
    for order in [[strip, list], [list, strip]] {
        let indices = index_buffer(&dx, &[0_u16, 1, u16::MAX]);
        for primitive_type in order {
            let result = dx.draw_primitive_indexed_3d_use_vertex_buffer(
                &buffer,
                &indices,
                primitive_type,
                0,
                ..,
                None,
                false,
            );
            if primitive_type == strip {
                assert_eq!(result, Ok(()));
            } else {
                assert_invalid(result, "base_vertex");
            }
        }
    }
}

fn shader_vertex(seed: f32) -> Vertex3dShader {
    Vertex3dShader {
        position: Vector::new(seed, 1.0, 2.0),
        uv: (seed, 3.0),
        ..Default::default()
    }
}

#[test]
fn 頂点バッファの内容を部分的に変える() {
    fn check<V: BufferVertex + PartialEq + std::fmt::Debug>(dx: &Dx, zero: V, values: [V; 4]) {
        let buffer = dx.create_vertex_buffer::<V>(6).unwrap();
        assert_eq!(vertex_data(dx, &buffer), [zero; 6]);
        let [a, b, c, d] = values;
        dx.set_vertex_buffer_data(1, &[a, b], &buffer).unwrap();
        dx.set_vertex_buffer_data(5, &[c], &buffer).unwrap();
        dx.set_vertex_buffer_data(6, &[], &buffer).unwrap();
        let expected = [zero, a, b, zero, zero, c];
        assert_eq!(vertex_data(dx, &buffer), expected);

        // クロージャには、範囲の今の内容だけを渡し、戻り値を返す。
        let seen = dx
            .update_vertex_buffer(&buffer, 2..=3, |vertices| {
                let seen = vertices.to_vec();
                vertices[1] = d;
                seen
            })
            .unwrap();
        assert_eq!(seen, [b, zero]);
        let expected = [zero, a, b, d, zero, c];
        assert_eq!(vertex_data(dx, &buffer), expected);
        dx.update_vertex_buffer(&buffer, 6.., |vertices| assert!(vertices.is_empty()))
            .unwrap();

        // はみ出すと、何も変えない。
        assert_invalid(dx.set_vertex_buffer_data(5, &[a, b], &buffer), "set_index");
        assert_invalid(dx.set_vertex_buffer_data(7, &[], &buffer), "set_index");
        let result = dx.set_vertex_buffer_data(usize::MAX, &[a, b], &buffer);
        assert_invalid(result, "set_index");
        let result = dx.set_vertex_buffer_data(0, &[a; 7], &buffer);
        assert_invalid(result, "set_index");
        #[expect(clippy::reversed_empty_ranges, reason = "逆の範囲を断ることを試すため")]
        let ranges = [0..7, 7..7, 3..2];
        for range in ranges {
            let result = dx.update_vertex_buffer(&buffer, range, |_| panic!("呼ばれた"));
            assert_invalid::<()>(result, "range");
        }
        assert_eq!(vertex_data(dx, &buffer), expected);
    }

    let _lock = common::lock();
    let dx = init();
    let values: [Vertex3d; 4] = std::array::from_fn(|i| varied_vertices()[i]);
    let mut zero = vertex(v(0.0, 0.0, 0.0), [0; 4]);
    zero.normal = Vector::new(0.0, 0.0, 0.0);
    check(&dx, zero, values);
    let values = [1.0, 2.0, 3.0, 4.0].map(shader_vertex);
    check(&dx, Vertex3dShader::default(), values);
}

#[test]
fn 索引バッファの内容を部分的に変える() {
    fn check<I: BufferIndex + From<u8> + PartialEq + std::fmt::Debug>(dx: &Dx) {
        let i = I::from;
        let buffer = dx.create_index_buffer::<I>(5).unwrap();
        assert_eq!(index_data(dx, &buffer), [i(0); 5]);
        dx.set_index_buffer_data(1, &[i(7), i(8)], &buffer).unwrap();
        dx.set_index_buffer_data(5, &[], &buffer).unwrap();
        let seen = dx
            .update_index_buffer(&buffer, 2..4, |indices| {
                let seen = indices.to_vec();
                indices[1] = i(9);
                seen
            })
            .unwrap();
        assert_eq!(seen, [i(8), i(0)]);
        let expected = [i(0), i(7), i(8), i(9), i(0)];
        assert_eq!(index_data(dx, &buffer), expected);

        let result = dx.set_index_buffer_data(4, &[i(1), i(2)], &buffer);
        assert_invalid(result, "set_index");
        assert_invalid(dx.set_index_buffer_data(6, &[], &buffer), "set_index");
        let result = dx.set_index_buffer_data(usize::MAX, &[i(1)], &buffer);
        assert_invalid(result, "set_index");
        let result = dx.update_index_buffer(&buffer, 3..6, |_| panic!("呼ばれた"));
        assert_invalid::<()>(result, "range");
        assert_eq!(index_data(dx, &buffer), expected);
    }

    let _lock = common::lock();
    let dx = init();
    check::<u16>(&dx);
    check::<u32>(&dx);
}

#[test]
fn 有限でない頂点を拒む() {
    let _lock = common::lock();
    let dx = init();
    let good = varied_vertices()[0];
    let buffer = vertex_buffer(&dx, &[good; 3]);
    let changes: [fn(&mut Vertex3d, f32); 8] = [
        |vertex, value| vertex.position.x = value,
        |vertex, value| vertex.position.y = value,
        |vertex, value| vertex.position.z = value,
        |vertex, value| vertex.normal.x = value,
        |vertex, value| vertex.normal.y = value,
        |vertex, value| vertex.normal.z = value,
        |vertex, value| vertex.uv.0 = value,
        |vertex, value| vertex.uv.1 = value,
    ];
    for change in changes {
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut bad = good;
            change(&mut bad, value);
            let result = dx.set_vertex_buffer_data(0, &[bad, good], &buffer);
            assert_invalid(result, "vertices");
            let result = dx.set_vertex_buffer_data(1, &[good, bad], &buffer);
            assert_invalid(result, "vertices");
            let result = dx.update_vertex_buffer(&buffer, 1.., |vertices| {
                vertices[0].position.x = 1.0;
                change(&mut vertices[1], value);
            });
            assert_invalid(result, "vertices");
        }
    }
    assert_eq!(vertex_data(&dx, &buffer), [good; 3]);
    // 利用者のシェーダーに渡す頂点は、そのまま入れる。
    let buffer = vertex_buffer(&dx, &[shader_vertex(f32::INFINITY)]);
    assert_eq!(vertex_data(&dx, &buffer), [shader_vertex(f32::INFINITY)]);
}

/// 更新が、GPUのバッファの同じ位置に届くことを確かめる。
#[test]
fn 更新した内容で描く() {
    let _lock = common::lock();
    let dx = init();
    let buffer = vertex_buffer(&dx, &flat(&[(0.0, 0.0); 9], BLUE));
    // 初めの内容は、面積のない三角形なので、描かれない。
    let boxes = [
        ((3.2, 20.4), RED),
        ((23.2, 40.4), GREEN),
        ((43.2, 60.4), WHITE),
    ];
    for (i, ((left, right), color)) in boxes.into_iter().enumerate().rev() {
        let vertices = flat(&[(left, 4.3), (right, 4.3), (left, 90.0)], color);
        if i == 1 {
            dx.update_vertex_buffer(&buffer, 3..6, |data| data.copy_from_slice(&vertices))
                .unwrap();
        } else {
            dx.set_vertex_buffer_data(i * 3, &vertices, &buffer)
                .unwrap();
        }
        let image = render(&dx, || {
            dx.draw_polygon_3d_use_vertex_buffer(&buffer, None, false)
        });
        assert_pixels(&image, |x, y| {
            for &((left, right), color) in &boxes[i..] {
                if in_polygon(&[(left, 4.3), (right, 4.3), (left, 90.0)], x, y) {
                    return color;
                }
            }
            BACK
        });
    }
}

#[test]
fn 描いた後の更新と破棄は描いたものを変えない() {
    let _lock = common::lock();
    let dx = init();
    let vertices = flat(&TRIANGLE, RED);
    let expected = render(&dx, || dx.draw_polygon_3d(&vertices, None, false));
    let buffer = vertex_buffer(&dx, &vertices);
    let indices = index_buffer(&dx, &[0_u16, 1, 2]);
    let image = render(&dx, || {
        dx.draw_polygon_indexed_3d_use_vertex_buffer(&buffer, &indices, None, false)?;
        dx.set_index_buffer_data(0, &[0; 3], &indices)?;
        dx.set_vertex_buffer_data(0, &flat(&[(0.0, 0.0); 3], GREEN), &buffer)?;
        drop((buffer, indices));
        Ok(())
    });
    assert_same(&image, &expected, "番号");
}

#[test]
fn 呼び出した順に描き描画の回数に数える() {
    let _lock = common::lock();
    let dx = init();
    let full = [(-0.7, -0.7), (200.3, -0.7), (-0.7, 200.3)];
    let red = vertex_buffer(&dx, &flat(&full, RED));
    let area = |left, right| dx.set_draw_area(Rect::new(left, 0, right, HEIGHT as i32));
    let draw_box = |rect| dx.draw_box(rect, color(GREEN), ShapeStyle::Fill).unwrap();
    let height = HEIGHT as i32;
    dx.screen_flip().unwrap();
    clear(&dx, BACK);
    // 普通の描画、頂点バッファ、普通の描画の順に重ねる。
    draw_box(Rect::new(0, 0, 40, height));
    area(10, 30);
    dx.draw_polygon_3d_use_vertex_buffer(&red, None, false)
        .unwrap();
    dx.set_draw_area_full();
    draw_box(Rect::new(20, 0, 25, height));
    assert_pixels(&screen(&dx), |x, _| match x {
        20..25 => GREEN,
        10..30 => RED,
        0..40 => GREEN,
        _ => BACK,
    });
    dx.screen_flip().unwrap();
    assert_eq!(dx.draw_call_count(), 3);
    // 描く範囲が画面の外なら、命令しない。
    area(WIDTH as i32, WIDTH as i32 + 5);
    dx.draw_polygon_3d_use_vertex_buffer(&red, None, false)
        .unwrap();
    dx.screen_flip().unwrap();
    assert_eq!(dx.draw_call_count(), 0);
}

#[test]
fn 描画先の画像に描く() {
    let _lock = common::lock();
    let dx = init();
    let target = dx.make_screen(WIDTH, HEIGHT, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    let buffer = vertex_buffer(&dx, &flat(&TRIANGLE, RED));
    clear(&dx, BACK);
    dx.draw_polygon_3d_use_vertex_buffer(&buffer, None, false)
        .unwrap();
    let image = dxrust::testing::read_back_graph(&dx, &target, 0).unwrap();
    assert_pixels(&image, |x, y| {
        if in_polygon(&TRIANGLE, x, y) {
            RED
        } else {
            BACK
        }
    });
    // 描画先の画像は貼れない。
    let result = dx.draw_polygon_3d_use_vertex_buffer(&buffer, Some(&target), false);
    assert_eq!(result, Err(GraphicsError::DrawScreenInUse.into()));
    let indices = index_buffer(&dx, &[0_u16, 1, 2]);
    let result =
        dx.draw_polygon_indexed_3d_use_vertex_buffer(&buffer, &indices, Some(&target), false);
    assert_eq!(result, Err(GraphicsError::DrawScreenInUse.into()));
}

#[test]
fn 原点から遠くてもずれない() {
    let _lock = common::lock();
    let dx = init();
    let vertices = flat(&TRIANGLE, RED);
    let buffer = vertex_buffer(&dx, &vertices);
    let far = v(1e9 + 0.25, -2e9, 3e9);
    dx.set_transform_to_world(MatrixD::translation(far))
        .unwrap();
    dx.set_camera_position_and_target_up_vec_y(far, far + v(0.0, 0.0, 1.0))
        .unwrap();
    let image = render(&dx, || {
        dx.draw_polygon_3d_use_vertex_buffer(&buffer, None, false)
    });
    assert_pixels(&image, |x, y| {
        if in_polygon(&TRIANGLE, x, y) {
            RED
        } else {
            BACK
        }
    });
}

#[test]
fn 位置を表せないほど遠くなる描画を拒む() {
    let _lock = common::lock();
    let dx = init();
    let mut vertices = flat(&TRIANGLE, RED);
    let buffer = vertex_buffer(&dx, &vertices);
    let indices = index_buffer(&dx, &[0_u16, 1, 2]);
    let draw = || {
        let result = dx.draw_polygon_3d_use_vertex_buffer(&buffer, None, false);
        let indexed = dx.draw_polygon_indexed_3d_use_vertex_buffer(&buffer, &indices, None, false);
        assert_eq!(result, indexed);
        result
    };
    // 行列の値、移動した位置、頂点の座標と掛けた値が、`f32`の範囲を超える。
    for world in [
        MatrixD::scaling(v(1e39, 1.0, 1.0)),
        MatrixD::translation(v(0.0, -1e39, 0.0)),
        MatrixD::scaling(v(1.0, 1.0, 5e37)),
    ] {
        dx.set_transform_to_world(world).unwrap();
        assert_invalid(draw(), "vertex_buffer");
    }
    dx.set_transform_to_world(MatrixD::scaling(v(1.0, 1.0, 1.0)))
        .unwrap();
    assert_eq!(draw(), Ok(()));
    // 座標の絶対値が1より小さくても、行列の値は`f32`で表せなければならない。
    let small = vertex_buffer(&dx, &[vertex(v(0.01, 0.01, 0.01), RED); 3]);
    dx.set_transform_to_world(MatrixD::scaling(v(1e39, 1.0, 1.0)))
        .unwrap();
    let result = dx.draw_polygon_3d_use_vertex_buffer(&small, None, false);
    assert_invalid(result, "vertex_buffer");
    // 頂点を変えると、調べ直す。
    dx.set_transform_to_world(MatrixD::scaling(v(1.0, 1.0, 1e20)))
        .unwrap();
    assert_eq!(draw(), Ok(()));
    let axes: [fn(&mut Vector) -> &mut f32; 3] = [|p| &mut p.x, |p| &mut p.y, |p| &mut p.z];
    for axis in axes {
        let old = std::mem::replace(axis(&mut vertices[2].position), -1e20);
        dx.set_vertex_buffer_data(0, &vertices, &buffer).unwrap();
        assert_invalid(draw(), "vertex_buffer");
        *axis(&mut vertices[2].position) = old;
    }
    vertices[2].position.y = -1e20;
    dx.set_vertex_buffer_data(0, &vertices, &buffer).unwrap();
    assert_invalid(draw(), "vertex_buffer");
    dx.update_vertex_buffer(&buffer, 2.., |vertices| vertices[0].position.y = 0.0)
        .unwrap();
    assert_eq!(draw(), Ok(()));

    // 高さは、高さのフォグを使うときだけ調べる。カメラも同じだけ動かすと、カメラから見た位置は表せる。
    let far = v(0.0, 1e39, 0.0);
    dx.set_transform_to_world(MatrixD::translation(far))
        .unwrap();
    dx.set_transform_to_view(MatrixD::translation(-far))
        .unwrap();
    assert_eq!(draw(), Ok(()));
    dx.set_vertical_fog_enable(true);
    assert_invalid(draw(), "vertex_buffer");
}

#[test]
fn 作れない大きさを拒む() {
    let _lock = common::lock();
    let dx = init();
    // 4GiB以上になる、最も小さい数。
    let limit = |size: usize| (1_usize << 32).div_ceil(size);
    for num in [0, limit(44), usize::MAX] {
        assert_invalid(dx.create_vertex_buffer::<Vertex3d>(num), "num");
    }
    for num in [0, limit(88), usize::MAX] {
        assert_invalid(dx.create_vertex_buffer::<Vertex3dShader>(num), "num");
    }
    for num in [0, limit(2), usize::MAX] {
        assert_invalid(dx.create_index_buffer::<u16>(num), "num");
    }
    for num in [0, limit(4), usize::MAX] {
        assert_invalid(dx.create_index_buffer::<u32>(num), "num");
    }
    assert_eq!(dx.handle_num(HandleType::VertexBuffer), 0);
    assert_eq!(dx.handle_num(HandleType::IndexBuffer), 0);
}

/// 一度に送る数より多い頂点と、16ビットで表せない番号を使う。
#[test]
fn 大きいバッファの離れた頂点を描く() {
    let _lock = common::lock();
    let dx = init();
    const NUM: usize = 70_000;
    let hidden = vertex(ortho(-50.0, -50.0, 10.0), BLUE);
    let mut vertices = vec![hidden; NUM];
    let start = NUM - 3;
    vertices[start..].copy_from_slice(&flat(&TRIANGLE, RED));
    let buffer = vertex_buffer(&dx, &vertices);
    assert_eq!(vertex_data(&dx, &buffer), vertices);
    let expected = |x, y| {
        if in_polygon(&TRIANGLE, x, y) {
            RED
        } else {
            BACK
        }
    };
    // `TriangleFan`では、三角形の番号も16ビットで表せない。
    for primitive_type in [PrimitiveType::TriangleList, PrimitiveType::TriangleFan] {
        let image = render(&dx, || {
            dx.draw_primitive_3d_use_vertex_buffer(&buffer, primitive_type, start.., None, false)
        });
        assert_pixels(&image, expected);
    }
    let last = NUM as u32 - 3;
    let indices = index_buffer(&dx, &[last, last + 1, last + 2]);
    let image = render(&dx, || {
        dx.draw_polygon_indexed_3d_use_vertex_buffer(&buffer, &indices, None, false)
    });
    assert_pixels(&image, expected);
    // 16ビットの番号でも、値を足せば届く。
    let indices = index_buffer(&dx, &[0_u16, 1, 2]);
    for primitive_type in [PrimitiveType::TriangleList, PrimitiveType::TriangleFan] {
        let image = render(&dx, || {
            dx.draw_primitive_indexed_3d_use_vertex_buffer(
                &buffer,
                &indices,
                primitive_type,
                start as i32,
                ..,
                None,
                false,
            )
        });
        assert_pixels(&image, expected);
    }
}

/// 16ビットで図形を切る番号になる65535の頂点も、続けて描かない種類では、普通の頂点として描く。
#[test]
fn 番号が65535の頂点を描く() {
    let _lock = common::lock();
    let dx = init();
    let mut vertices = vec![vertex(ortho(-50.0, -50.0, 10.0), BLUE); 65_536];
    vertices[..2].copy_from_slice(&flat(&TRIANGLE[..2], RED));
    vertices[65_533..].copy_from_slice(&flat(&TRIANGLE, RED));
    let buffer = vertex_buffer(&dx, &vertices);
    let expected = |x, y| {
        if in_polygon(&TRIANGLE, x, y) {
            RED
        } else {
            BACK
        }
    };
    let small = index_buffer(&dx, &[9, 0, 1, u16::MAX]);
    let large = index_buffer(&dx, &[9, 0, 1, 65_535_u32]);
    for primitive_type in [PrimitiveType::TriangleList, PrimitiveType::TriangleFan] {
        let image = render(&dx, || {
            let range = 65_533..;
            dx.draw_primitive_3d_use_vertex_buffer(&buffer, primitive_type, range, None, false)
        });
        assert_pixels(&image, expected);
        let image = render(&dx, || {
            dx.draw_primitive_indexed_3d_use_vertex_buffer(
                &buffer,
                &small,
                primitive_type,
                0,
                1..,
                None,
                false,
            )
        });
        assert_pixels(&image, expected);
        let image = render(&dx, || {
            dx.draw_primitive_indexed_3d_use_vertex_buffer(
                &buffer,
                &large,
                primitive_type,
                0,
                1..,
                None,
                false,
            )
        });
        assert_pixels(&image, expected);
    }
    // 65535番の頂点は、線の終わりと点でも使える。
    let indices = index_buffer(&dx, &[0, u16::MAX]);
    let points = flat(&[TRIANGLE[0], TRIANGLE[2]], RED);
    for primitive_type in [PrimitiveType::LineList, PrimitiveType::PointList] {
        let actual = render(&dx, || {
            dx.draw_primitive_indexed_3d_use_vertex_buffer(
                &buffer,
                &indices,
                primitive_type,
                0,
                ..,
                None,
                false,
            )
        });
        let expected = render(&dx, || {
            dx.draw_primitive_3d(&points, primitive_type, None, false)
        });
        assert_same(&actual, &expected, &format!("{primitive_type:?}"));
    }
    // 値を足した後の番号が小さくても、索引バッファの番号は65535のままになる。
    let vertices = vertex_buffer(&dx, &flat(&TRIANGLE, RED));
    let indices = index_buffer(&dx, &[65_533, 65_534, u16::MAX]);
    let image = render(&dx, || {
        dx.draw_primitive_indexed_3d_use_vertex_buffer(
            &vertices,
            &indices,
            PrimitiveType::TriangleList,
            -65_533,
            ..,
            None,
            false,
        )
    });
    assert_pixels(&image, expected);
}

#[test]
fn 機能レベルで決まる上限を返す() {
    let _lock = common::lock();
    let dx = init();
    assert!(dx.direct3d11_feature_level().unwrap() >= FeatureLevel::Level10_0);
    assert_eq!(dx.max_primitive_count(), Ok(u32::MAX));
    assert_eq!(dx.max_vertex_index(), Ok(u32::MAX));
}

#[test]
fn ハンドルの数と情報() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = builder()
        .out_application_log_valid_flag(true)
        .application_log_save_directory(&dir.0)
        .init()
        .unwrap();
    let vertices = dx.create_vertex_buffer::<Vertex3d>(3).unwrap();
    let shader_vertices = dx.create_vertex_buffer::<Vertex3dShader>(4).unwrap();
    let small = dx.create_index_buffer::<u16>(5).unwrap();
    let large = dx.create_index_buffer::<u32>(6).unwrap();
    assert_eq!(format!("{vertices:?}"), "VertexBuffer { .. }");
    assert_eq!(format!("{small:?}"), "IndexBuffer { .. }");
    dx.dump_handle_info(HandleType::VertexBuffer).unwrap();
    dx.dump_handle_info(HandleType::IndexBuffer).unwrap();
    let log = std::fs::read(dir.0.join("Log.txt")).unwrap();
    let log = String::from_utf8_lossy(&log).into_owned();
    let lines: Vec<_> = log.lines().collect();
    let expected = [
        ("VertexBuffer ", ": Vertex3d 3個"),
        ("VertexBuffer ", ": Vertex3dShader 4個"),
        ("VertexBuffer", "の合計: 2"),
        ("IndexBuffer ", ": u16 5個"),
        ("IndexBuffer ", ": u32 6個"),
        ("IndexBuffer", "の合計: 2"),
    ];
    for (line, (name, info)) in lines[lines.len() - 6..].iter().zip(expected) {
        assert!(line.contains(name) && line.ends_with(info), "{line}");
    }

    // 複製は同じバッファを共有し、合わせて1つと数える。
    let copy = vertices.clone();
    let index_copy = small.clone();
    dx.set_vertex_buffer_data(0, &varied_vertices()[..1], &copy)
        .unwrap();
    assert_eq!(vertex_data(&dx, &vertices)[0], varied_vertices()[0]);
    dx.set_index_buffer_data(0, &[9], &index_copy).unwrap();
    assert_eq!(index_data(&dx, &small)[0], 9);
    let count = |handle_type| dx.handle_num(handle_type);
    assert_eq!(count(HandleType::VertexBuffer), 2);
    assert_eq!(count(HandleType::IndexBuffer), 2);
    drop((vertices, shader_vertices, small, large));
    assert_eq!(count(HandleType::VertexBuffer), 1);
    assert_eq!(count(HandleType::IndexBuffer), 1);
    drop((copy, index_copy));
    assert_eq!(count(HandleType::VertexBuffer), 0);
    assert_eq!(count(HandleType::IndexBuffer), 0);
}

#[test]
fn 終了後と別のdxのバッファを拒む() {
    let _lock = common::lock();
    let dx = init();
    let old = dx.create_vertex_buffer::<Vertex3d>(3).unwrap();
    let old_shader = dx.create_vertex_buffer::<Vertex3dShader>(3).unwrap();
    let old_indices = dx.create_index_buffer::<u16>(3).unwrap();
    dx.end().unwrap();

    let dx = init();
    let new = dx.create_vertex_buffer::<Vertex3d>(3).unwrap();
    let new_shader = dx.create_vertex_buffer::<Vertex3dShader>(3).unwrap();
    let new_indices = dx.create_index_buffer::<u16>(3).unwrap();
    let list = PrimitiveType::TriangleList;
    for result in [
        dx.set_vertex_buffer_data(0, &[], &old),
        dx.set_vertex_buffer_data(0, &[], &old_shader),
        dx.update_vertex_buffer(&old, .., |_| panic!("呼ばれた")),
        dx.set_index_buffer_data(0, &[], &old_indices),
        dx.update_index_buffer(&old_indices, .., |_| panic!("呼ばれた")),
        dx.draw_polygon_3d_use_vertex_buffer(&old, None, false),
        dx.draw_primitive_3d_use_vertex_buffer(&old, list, .., None, false),
        dx.draw_polygon_indexed_3d_use_vertex_buffer(&old, &new_indices, None, false),
        dx.draw_polygon_indexed_3d_use_vertex_buffer(&new, &old_indices, None, false),
        dx.draw_polygon_3d_to_shader_use_vertex_buffer(&old_shader),
        dx.draw_polygon_indexed_3d_to_shader_use_vertex_buffer(&old_shader, &new_indices),
        dx.draw_polygon_indexed_3d_to_shader_use_vertex_buffer(&new_shader, &old_indices),
    ] {
        assert_eq!(result, Err(Error::HandleOwnerMismatch));
    }
}

#[test]
fn 描画を使わない設定ではエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let disabled = Error::Graphics(GraphicsError::Disabled);
    for result in [
        dx.create_vertex_buffer::<Vertex3d>(0).map(drop),
        dx.create_vertex_buffer::<Vertex3dShader>(3).map(drop),
        dx.create_index_buffer::<u16>(3).map(drop),
        dx.create_index_buffer::<u32>(3).map(drop),
        dx.max_primitive_count().map(drop),
        dx.max_vertex_index().map(drop),
    ] {
        assert_eq!(result, Err(disabled.clone()));
    }
}

/// 更新のクロージャの中で、同じバッファを使う。
#[test]
fn 更新の途中で同じバッファを使える() {
    let _lock = common::lock();
    let dx = init();
    let vertices = varied_vertices();
    let buffer = vertex_buffer(&dx, &vertices);
    dx.update_vertex_buffer(&buffer, 0..3, |values| {
        dx.draw_polygon_3d_use_vertex_buffer(&buffer, None, false)
            .unwrap();
        dx.set_vertex_buffer_data(2, &[vertices[7]; 2], &buffer)
            .unwrap();
        values[0] = vertices[9];
    })
    .unwrap();
    // 範囲の中はクロージャに渡した複製の内容に、外は途中で書いた内容になる。
    let mut expected = vertices.clone();
    expected[0] = vertices[9];
    expected[3] = vertices[7];
    assert_eq!(vertex_data(&dx, &buffer), expected);
}

/// 範囲を調べるたびに、`action`を呼ぶ範囲。
struct ActiveRange<F>(F);

impl<F: Fn()> RangeBounds<usize> for ActiveRange<F> {
    fn start_bound(&self) -> Bound<&usize> {
        (self.0)();
        Bound::Unbounded
    }

    fn end_bound(&self) -> Bound<&usize> {
        (self.0)();
        Bound::Unbounded
    }
}

#[test]
fn 範囲を調べる処理が同じバッファを使える() {
    let _lock = common::lock();
    let dx = init();
    let vertices = flat(&TRIANGLE, RED);
    let buffer = dx.create_vertex_buffer(3).unwrap();
    let indices = dx.create_index_buffer::<u16>(3).unwrap();
    // 範囲を調べる間に書いた内容を使う。
    let range = || {
        ActiveRange(|| {
            dx.set_vertex_buffer_data(0, &vertices, &buffer).unwrap();
            dx.set_index_buffer_data(0, &[2, 1, 0], &indices).unwrap();
        })
    };
    let values = dx.update_vertex_buffer(&buffer, range(), |values| values.to_vec());
    assert_eq!(values.unwrap(), vertices);
    let values = dx.update_index_buffer(&indices, range(), |values| values.to_vec());
    assert_eq!(values.unwrap(), [2, 1, 0]);
    let list = PrimitiveType::TriangleList;
    let draws: [&dyn Fn() -> Result<(), Error>; 2] = [
        &|| dx.draw_primitive_3d_use_vertex_buffer(&buffer, list, range(), None, false),
        &|| {
            dx.draw_primitive_indexed_3d_use_vertex_buffer(
                &buffer,
                &indices,
                list,
                0,
                range(),
                None,
                false,
            )
        },
    ];
    for draw in draws {
        dx.set_vertex_buffer_data(0, &[vertices[0]; 3], &buffer)
            .unwrap();
        dx.set_index_buffer_data(0, &[0; 3], &indices).unwrap();
        let image = render(&dx, draw);
        assert_pixels(&image, |x, y| {
            if in_polygon(&TRIANGLE, x, y) {
                RED
            } else {
                BACK
            }
        });
    }
}
