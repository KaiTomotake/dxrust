//! カメラの方を向く画像の描画の試験。
//!
//! 期待値は、原典の`DrawBillboard3D`や`DrawRota2Graph3D`などの計算から決める。

#![cfg(windows)]

mod common;

use std::f64::consts::FRAC_PI_2;

use common::{
    assert_pixels,
    graph::{Rgba, alpha_graph, clear, opaque_graph, screen},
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
    BillboardStyle,
    BlendMode,
    ColorU8,
    CoreError,
    Culling,
    Dx,
    Error,
    Graph,
    GraphOptions,
    GraphicsError,
    ImageError,
    MatrixD,
    Rect,
    RotaGraph3dStyle,
    TextureAddressMode,
    Vector,
    VectorD,
    Vertex3d,
    math::Float2,
    testing::Image,
};

const BACK: Rgba = [9, 8, 7, 255];
const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];
const WHITE: Rgba = [255; 4];

/// 混ぜた色の誤差の上限。描画する色、アルファ、掛けた2つの値の丸めの誤差は、Direct3D 11の仕様で、それぞれ0.6以下になる。
const BLEND_TOLERANCE: f64 = 2.4;

/// 幅16、高さ8の画像。左上が赤、右上が緑、左下が青、右下が白になる。
const SIZE: (u32, u32) = (16, 8);

fn quarters(dx: &Dx) -> Graph {
    let pixels: Vec<_> = (0..SIZE.0 * SIZE.1)
        .map(|i| quarter(i % SIZE.0 >= SIZE.0 / 2, i / SIZE.0 >= SIZE.1 / 2))
        .collect();
    opaque_graph(dx, SIZE.0, &pixels)
}

fn quarter(right: bool, bottom: bool) -> Rgba {
    match (right, bottom) {
        (false, false) => RED,
        (true, false) => GREEN,
        (false, true) => BLUE,
        (true, true) => WHITE,
    }
}

/// 画面を消してから描き、結果を返す。
#[track_caller]
fn render(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

/// 画面の`rect`に、`quarters`の画像の全体が、反転の指定のとおりに描かれていることを確かめる。
#[track_caller]
fn assert_quarters(image: &Image, rect: Rect, (reverse_x, reverse_y): (bool, bool)) {
    let center = (rect.left + rect.right, rect.top + rect.bottom);
    assert_pixels(image, |x, y| {
        let (x, y) = (x as i32, y as i32);
        if (rect.left..rect.right).contains(&x) && (rect.top..rect.bottom).contains(&y) {
            quarter(
                (x * 2 + 1 > center.0) != reverse_x,
                (y * 2 + 1 > center.1) != reverse_y,
            )
        } else {
            BACK
        }
    });
}

#[track_caller]
fn assert_invalid(result: Result<(), Error>, name: &str) {
    assert!(
        matches!(&result, Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) if *actual == name),
        "{name}: {result:?}"
    );
}

const REVERSES: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];

/// どの関数も、`position`を中心に、幅16、高さ8で描く。
type Draw = fn(&Dx, VectorD, &Graph, bool) -> Result<(), Error>;

const FUNCTIONS: [(&str, Draw); 6] = [
    ("billboard", |dx, position, graph, trans| {
        let style = BillboardStyle {
            size: 16.0,
            ..Default::default()
        };
        dx.draw_billboard_3d(position, &style, graph, trans)
    }),
    ("rect", |dx, position, graph, trans| {
        let style = BillboardStyle {
            size: 16.0,
            ..Default::default()
        };
        dx.draw_rect_billboard_3d(position, Rect::new(0, 0, 16, 8), &style, graph, trans)
    }),
    ("modi", |dx, position, graph, trans| {
        let corners = [(-8.0, 4.0), (8.0, 4.0), (8.0, -4.0), (-8.0, -4.0)];
        dx.draw_modi_billboard_3d(position, corners, graph, trans)
    }),
    ("graph", |dx, position, graph, trans| {
        dx.draw_graph_3d(position, graph, trans)
    }),
    ("extend", |dx, position, graph, trans| {
        dx.draw_extend_graph_3d(position, (1.0, 1.0), graph, trans)
    }),
    ("rota", |dx, position, graph, trans| {
        dx.draw_rota_graph_3d(position, &RotaGraph3dStyle::default(), graph, trans)
    }),
];

#[test]
fn ビルボードの大きさと位置() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let graph = quarters(&dx);
    // 画面の(20, 28)に映る位置。
    let position = ortho(20.0, 28.0, 30.0);
    for (reverse_x, reverse_y) in REVERSES {
        // 高さは、画像の縦横比から決まる。中心は、画像の左下から測る。
        for (center, rect) in [
            ((0.5, 0.5), Rect::new(4, 20, 36, 36)),
            ((0.0, 0.0), Rect::new(20, 12, 52, 28)),
            ((0.25, 1.0), Rect::new(12, 28, 44, 44)),
        ] {
            let style = BillboardStyle {
                center,
                size: 32.0,
                angle: 0.0,
                reverse_x,
                reverse_y,
            };
            let image = render(&dx, || {
                dx.draw_billboard_3d(position, &style, &graph, false)
            });
            assert_quarters(&image, rect, (reverse_x, reverse_y));
        }
    }
    // 既定値では、幅が1、高さが0.5の画像を、中心に置く。上下に0.25ずつなので、
    // 画素の中心から0.375離すと描かれず、中心に合わせると1画素だけに描かれる。
    let image = render(&dx, || {
        let position = Vector::new(0.5, 0.125, 30.0);
        dx.draw_billboard_3d(position, &BillboardStyle::default(), &graph, false)
    });
    assert_eq!(painted_bounds(&image, BACK), None);
    let image = render(&dx, || {
        let position = Vector::new(0.5, 0.5, 30.0);
        dx.draw_billboard_3d(position, &BillboardStyle::default(), &graph, false)
    });
    assert_eq!(
        painted_bounds(&image, BACK),
        Some(Rect::new(32, 23, 33, 24))
    );
    dx.end().unwrap();
}

/// 中心から、画面の右と上へ離れた長さで表した画像の範囲を、左回りに回転した四角形で調べる。
///
/// `quarters`の画像を、反転の指定のとおりに描いたときの、画素の色を返す。
fn rotated(
    (center_x, center_y): (f64, f64),
    [left, bottom, right, top]: [f64; 4],
    angle: f64,
    (reverse_x, reverse_y): (bool, bool),
) -> impl Fn(u32, u32) -> Rgba {
    let (sin, cos) = angle.sin_cos();
    let to_screen =
        move |x: f64, y: f64| (center_x + x * cos - y * sin, center_y - (x * sin + y * cos));
    let (middle_x, middle_y) = ((left + right) / 2.0, (bottom + top) / 2.0);
    move |x, y| {
        for right_half in [false, true] {
            for bottom_half in [false, true] {
                let xs = if right_half {
                    [middle_x, right]
                } else {
                    [left, middle_x]
                };
                let ys = if bottom_half {
                    [bottom, middle_y]
                } else {
                    [middle_y, top]
                };
                let corners = [
                    to_screen(xs[0], ys[0]),
                    to_screen(xs[1], ys[0]),
                    to_screen(xs[1], ys[1]),
                    to_screen(xs[0], ys[1]),
                ];
                if in_polygon(&corners, x, y) {
                    return quarter(right_half != reverse_x, bottom_half != reverse_y);
                }
            }
        }
        BACK
    }
}

#[test]
fn ビルボードを回転する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let graph = quarters(&dx);
    // 中心を軸に回る。画素の中心が辺に重ならないように、少しずらす。
    let screen_pos = (30.75, 25.1);
    let position = ortho(screen_pos.0, screen_pos.1, 30.0);
    // 反転しても、回転の向きと画像の範囲は変わらない。
    for (angle, reverse) in [0.5_f32, -1.2, 2.5]
        .into_iter()
        .flat_map(|angle| REVERSES.map(|reverse| (angle, reverse)))
    {
        let (reverse_x, reverse_y) = reverse;
        let style = BillboardStyle {
            center: (0.25, 0.75),
            size: 28.0,
            angle,
            reverse_x,
            reverse_y,
        };
        let image = render(&dx, || {
            dx.draw_billboard_3d(position, &style, &graph, false)
        });
        assert_pixels(
            &image,
            rotated(screen_pos, [-7.0, -10.5, 21.0, 3.5], angle.into(), reverse),
        );
        // 中心は、画像の左下から画素の数で測る。
        let style = RotaGraph3dStyle {
            center: Some((4.0, 6.0)),
            rate: (1.75, 2.5),
            angle: angle.into(),
            reverse_x,
            reverse_y,
        };
        let image = render(&dx, || {
            dx.draw_rota_graph_3d(position, &style, &graph, false)
        });
        assert_pixels(
            &image,
            rotated(screen_pos, [-7.0, -15.0, 21.0, 5.0], angle.into(), reverse),
        );
    }
    dx.end().unwrap();
}

#[test]
fn ビルボードの一部だけを描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let graph = quarters(&dx);
    let position = ortho(32.0, 24.0, 30.0);
    let style = BillboardStyle {
        size: 24.0,
        ..Default::default()
    };
    // 右の4分の3と、下の4分の3。大きさは12×6になる。
    let rect = Rect::new(4, 2, 16, 8);
    let image = render(&dx, || {
        dx.draw_rect_billboard_3d(position, rect, &style, &graph, false)
    });
    let expected = |x: u32, y: u32| {
        if (20..44).contains(&x) && (18..30).contains(&y) {
            quarter(x >= 28, y >= 22)
        } else {
            BACK
        }
    };
    assert_pixels(&image, expected);
    assert_eq!(dx.graph_num(), 1);
    // 分割した画像では、分割した範囲だけを使う。
    let part = dx.derivation_graph(&graph, rect).unwrap();
    let image = render(&dx, || dx.draw_billboard_3d(position, &style, &part, false));
    assert_pixels(&image, expected);
    let image = render(&dx, || {
        dx.draw_extend_graph_3d(position, (2.0, 2.0), &part, false)
    });
    assert_pixels(&image, expected);

    clear(&dx, BACK);
    for rect in [Rect::new(4, 2, 4, 8), Rect::new(0, 0, 17, 8)] {
        assert_eq!(
            dx.draw_rect_billboard_3d(position, rect, &style, &graph, false),
            Err(Error::Core(CoreError::Image(ImageError::InvalidRect(rect))))
        );
    }
    assert_eq!(painted_bounds(&screen(&dx), BACK), None);
    dx.end().unwrap();
}

#[test]
fn 自由な形の四角形に画像を描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let graph = quarters(&dx);
    let position = ortho(32.0, 24.0, 30.0);
    // 左上、右上、右下、左下の順に、右と上へ離す長さを渡す。
    let corners = [(-20.0, 10.2), (15.0, 18.2), (25.0, -12.2), (-10.0, -20.2)];
    let image = render(&dx, || {
        dx.draw_modi_billboard_3d(position, corners, &graph, false)
    });
    let points = corners.map(|(x, y): (f32, f32)| (32.0 + f64::from(x), 24.0 - f64::from(y)));
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let pixel = image.pixel(x, y);
            assert_eq!(pixel != BACK, in_polygon(&points, x, y), "({x}, {y})");
        }
    }
    // 平行四辺形なので、画像の座標は角の座標の比で決まる。角の近くの画素で、向きを調べる。
    for (i, (point, expected)) in points
        .into_iter()
        .zip([RED, GREEN, WHITE, BLUE])
        .enumerate()
    {
        let x = point.0 + (32.0 - point.0) * 0.2;
        let y = point.1 + (24.0 - point.1) * 0.2;
        assert_eq!(image.pixel(x as u32, y as u32), expected, "{i}");
    }

    // 平行四辺形でなければ、左上と右下ではなく、右上と左下を結ぶ対角線で、2つの三角形に分ける。
    let corners = [(-20.0, 18.2), (12.0, 10.2), (25.0, -20.2), (-6.0, -8.2)];
    let image = render(&dx, || {
        dx.draw_modi_billboard_3d(position, corners, &graph, false)
    });
    let [left_top, right_top, right_bottom, left_bottom] =
        corners.map(|(x, y): (f32, f32)| position + v(x.into(), y.into(), 0.0));
    let vertices = [
        (left_top, (0.0, 0.0)),
        (right_top, (1.0, 0.0)),
        (left_bottom, (0.0, 1.0)),
        (right_bottom, (1.0, 1.0)),
    ]
    .map(|(position, uv)| Vertex3d {
        position,
        normal: FACING,
        uv,
        diffuse: ColorU8::new(255, 255, 255, 255),
        specular: ColorU8::default(),
    });
    let draw = |indices: [u16; 6]| {
        render(&dx, || {
            dx.draw_polygon_indexed_3d(&vertices, &indices, Some(&graph), false)
        })
    };
    assert_eq!(image, draw([0, 1, 2, 3, 2, 1]));
    assert_ne!(image, draw([0, 1, 3, 0, 3, 2]));
    dx.end().unwrap();
}

#[test]
fn 画像の大きさのまま描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let graph = quarters(&dx);
    let position = ortho(30.0, 20.0, 30.0);
    let normal = (false, false);
    for (name, draw) in FUNCTIONS {
        let image = render(&dx, || draw(&dx, position, &graph, false));
        assert_quarters(&image, Rect::new(22, 16, 38, 24), normal);
        assert!(painted_bounds(&image, BACK).is_some(), "{name}");
    }
    let image = render(&dx, || {
        dx.draw_extend_graph_3d(position, (0.5, 3.0), &graph, false)
    });
    assert_quarters(&image, Rect::new(26, 8, 34, 32), normal);
    for reverse in REVERSES {
        for (center, rate, rect) in [
            (None, (2.0, 1.5), Rect::new(14, 14, 46, 26)),
            (Some((0.0, 0.0)), (2.0, 1.5), Rect::new(30, 8, 62, 20)),
            (Some((4.0, 8.0)), (1.0, 2.0), Rect::new(26, 20, 42, 36)),
        ] {
            let style = RotaGraph3dStyle {
                center,
                rate,
                angle: 0.0,
                reverse_x: reverse.0,
                reverse_y: reverse.1,
            };
            let image = render(&dx, || {
                dx.draw_rota_graph_3d(position, &style, &graph, false)
            });
            assert_quarters(&image, rect, reverse);
        }

        // 負の拡大率では、画像の範囲が反対側に移り、裏返る。
        for (rate, rect, flip) in [
            ((-1.0, 1.0), Rect::new(14, 12, 30, 20), (true, false)),
            ((1.0, -2.0), Rect::new(30, 20, 46, 36), (false, true)),
        ] {
            let style = RotaGraph3dStyle {
                center: Some((0.0, 0.0)),
                rate,
                angle: 0.0,
                reverse_x: reverse.0,
                reverse_y: reverse.1,
            };
            let image = render(&dx, || {
                dx.draw_rota_graph_3d(position, &style, &graph, false)
            });
            assert_quarters(&image, rect, (reverse.0 != flip.0, reverse.1 != flip.1));
        }
    }
    let image = render(&dx, || {
        dx.draw_extend_graph_3d(position, (-1.0, 1.0), &graph, false)
    });
    assert_quarters(&image, Rect::new(22, 16, 38, 24), (true, false));
    // 負の大きさでは、幅と高さがどちらも反対側に移る。
    let style = |size| BillboardStyle {
        center: (0.0, 0.0),
        size,
        ..Default::default()
    };
    let image = render(&dx, || {
        dx.draw_billboard_3d(position, &style(-16.0), &graph, false)
    });
    assert_quarters(&image, Rect::new(14, 20, 30, 28), (true, true));
    // 大きさが0なら、何も描かない。
    let image = render(&dx, || {
        dx.draw_billboard_3d(position, &style(0.0), &graph, false)?;
        dx.draw_extend_graph_3d(position, (0.0, 1.0), &graph, false)?;
        dx.draw_extend_graph_3d(position, (1.0, 0.0), &graph, false)
    });
    assert_eq!(painted_bounds(&image, BACK), None);
    dx.end().unwrap();
}

#[test]
fn いつもカメラの方を向く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let graph = quarters(&dx);
    let position = v(100.0, 50.0, 70.0);
    // カメラが、横や上から見ても、ひねっても、画面と平行な長方形になる。
    for (vertical, horizontal, twist) in [
        (0.0, 0.0, 0.0),
        (0.0, FRAC_PI_2, 0.0),
        (0.7, -2.0, 0.0),
        (-1.1, 0.4, 0.9),
    ] {
        dx.set_camera_position_and_angle(v(0.0, 0.0, 0.0), vertical, horizontal, twist)
            .unwrap();
        let front = dx.camera_front_vector();
        dx.set_camera_position_and_angle(position - front * 50.0, vertical, horizontal, twist)
            .unwrap();
        // 裏の面を除く設定にも、従わない。
        for culling in [Culling::None, Culling::Left, Culling::Right] {
            dx.set_use_back_culling(culling);
            for (name, draw) in FUNCTIONS {
                let image = render(&dx, || draw(&dx, position, &graph, false));
                assert_quarters(&image, Rect::new(24, 20, 40, 28), (false, false));
                assert!(painted_bounds(&image, BACK).is_some(), "{name}");
            }
        }
    }
    dx.set_use_back_culling(Culling::None);

    // 遠いほど小さくなる。画面の座標は、`(32 + 24 * x / z, 24 - 24 * y / z)`になる。
    set_perspective_camera(&dx, 1.0, 1000.0);
    dx.set_camera_position_and_target_up_vec_y(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0))
        .unwrap();
    for (name, draw) in FUNCTIONS {
        let image = render(&dx, || draw(&dx, v(0.0, 0.0, 12.0), &graph, false));
        assert_quarters(&image, Rect::new(16, 16, 48, 32), (false, false));
        let image = render(&dx, || draw(&dx, v(0.0, 0.0, 48.0), &graph, false));
        assert_quarters(&image, Rect::new(28, 22, 36, 26), (false, false));
        assert!(painted_bounds(&image, BACK).is_some(), "{name}");
    }
    dx.end().unwrap();
}

#[test]
fn ワールド行列はカメラに向けた後の画像に掛ける() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let graph = quarters(&dx);
    // Z軸の周りに、X軸からY軸へ90度回して、動かす。
    dx.set_transform_to_world(
        MatrixD::rotation_z(FRAC_PI_2) * MatrixD::translation(v(3.0, 2.0, 0.0)),
    )
    .unwrap();
    for (name, draw) in FUNCTIONS {
        // (4, 1)は(-1, 4)に回り、(2, 6)へ動く。画面では(34, 18)になる。
        let image = render(&dx, || draw(&dx, v(4.0, 1.0, 30.0), &graph, false));
        assert_pixels(&image, |x, y| {
            if (30..38).contains(&x) && (10..26).contains(&y) {
                // 画像の右が画面の上、画像の上が画面の左になる。
                quarter(y < 18, x >= 34)
            } else {
                BACK
            }
        });
        assert!(painted_bounds(&image, BACK).is_some(), "{name}");
    }
    dx.end().unwrap();
}

#[test]
fn 描画の設定に従う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let opaque = opaque_graph(&dx, 16, &[[200, 100, 50, 255]; 128]);
    let alpha = alpha_graph(&dx, 16, &[[200, 100, 50, 100]; 128]);
    let position = v(0.0, 0.0, 30.0);
    for (name, draw) in FUNCTIONS {
        let pixel = |graph, trans| render(&dx, || draw(&dx, position, graph, trans)).pixel(32, 24);
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
        assert_eq!(pixel(&opaque, true), [200, 100, 50, 255], "{name}");
        assert_eq!(pixel(&alpha, false), [200, 100, 50, 255], "{name}");
        let assert_blended = |actual: Rgba, color: [f64; 3], alpha: f64| {
            for i in 0..3 {
                let expected = color[i] * alpha + f64::from(BACK[i]) * (1.0 - alpha);
                assert!(
                    (f64::from(actual[i]) - expected).abs() < BLEND_TOLERANCE,
                    "{name} {actual:?} {expected}"
                );
            }
        };
        assert_blended(pixel(&alpha, true), [200.0, 100.0, 50.0], 100.0 / 255.0);
        dx.set_draw_bright(255, 128, 0);
        dx.set_draw_blend_mode(BlendMode::Alpha, 128);
        assert_blended(
            pixel(&opaque, false),
            [200.0, 100.0 * 128.0 / 255.0, 0.0],
            128.0 / 255.0,
        );
        dx.set_draw_bright(255, 255, 255);
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);

        // フォグ。
        dx.set_fog_enable(true);
        dx.set_fog_color(10, 20, 30);
        dx.set_fog_start_end(0.0, 10.0).unwrap();
        assert_eq!(pixel(&opaque, false), [10, 20, 30, 255], "{name}");
        dx.set_fog_enable(false);

        // Zバッファ。奥にある画像は描かない。
        dx.set_use_z_buffer_3d(true);
        dx.set_write_z_buffer_3d(true);
        let white = opaque_graph(&dx, 16, &[WHITE; 128]);
        let image = render(&dx, || {
            draw(&dx, v(0.0, 0.0, 20.0), &white, false)?;
            draw(&dx, v(0.0, 0.0, 21.0), &opaque, false)
        });
        assert_eq!(image.pixel(32, 24), WHITE, "{name}");
        dx.set_use_z_buffer_3d(false);
        dx.set_write_z_buffer_3d(false);

        // 画像の座標の変換と、範囲の外の扱い。横に1回分だけずらすと、元と同じになる。
        let graph = quarters(&dx);
        dx.set_texture_address_mode(TextureAddressMode::Wrap, Some(0))
            .unwrap();
        dx.set_texture_address_transform(
            Float2 { u: 1.0, v: 0.0 },
            Float2 { u: 1.0, v: 1.0 },
            Float2 { u: 0.0, v: 0.0 },
            0.0,
        )
        .unwrap();
        let image = render(&dx, || draw(&dx, position, &graph, false));
        assert_quarters(&image, Rect::new(24, 20, 40, 28), (false, false));
        dx.reset_texture_address_transform();
        dx.set_texture_address_mode(TextureAddressMode::Clamp, Some(0))
            .unwrap();
    }
    dx.end().unwrap();
}

#[test]
fn 原点から遠くても位置がずれない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = quarters(&dx);
    let far = v(1.0e10, -2.0e10, 3.0e10);
    // 画素の中心が辺に重ならない、`f64`で正確に表せる座標。
    let position = v(0.25, 0.25, 30.0);
    for (name, draw) in FUNCTIONS {
        set_ortho_camera(&dx);
        let expected = render(&dx, || draw(&dx, position, &graph, false));
        assert!(painted_bounds(&expected, BACK).is_some(), "{name}");
        dx.set_camera_position_and_target_up_vec_y(far, far + v(0.0, 0.0, 1.0))
            .unwrap();
        let image = render(&dx, || draw(&dx, far + position, &graph, false));
        assert_eq!(image, expected, "{name}");
        dx.set_transform_to_world(MatrixD::translation(far))
            .unwrap();
        let image = render(&dx, || draw(&dx, position, &graph, false));
        assert_eq!(image, expected, "{name}");
        dx.set_transform_to_world(MatrixD::IDENTITY).unwrap();
    }
    dx.end().unwrap();
}

#[test]
fn 正しくない値を拒む() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let graph = quarters(&dx);
    clear(&dx, BACK);
    let position = v(0.0, 0.0, 30.0);
    let billboard = |style| dx.draw_billboard_3d(position, &style, &graph, false);
    let rota = |style| dx.draw_rota_graph_3d(position, &style, &graph, false);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for (_, draw) in FUNCTIONS {
            for position in [v(bad, 0.0, 0.0), v(0.0, bad, 0.0), v(0.0, 0.0, bad)] {
                assert_invalid(draw(&dx, position, &graph, false), "position");
            }
        }
        for rate in [(bad, 1.0), (1.0, bad)] {
            assert_invalid(
                dx.draw_extend_graph_3d(position, rate, &graph, false),
                "rate",
            );
            assert_invalid(
                rota(RotaGraph3dStyle {
                    rate,
                    ..Default::default()
                }),
                "style",
            );
        }
        assert_invalid(
            rota(RotaGraph3dStyle {
                angle: bad,
                ..Default::default()
            }),
            "style",
        );
        let bad = bad as f32;
        for center in [(bad, 0.0), (0.0, bad)] {
            assert_invalid(
                rota(RotaGraph3dStyle {
                    center: Some(center),
                    ..Default::default()
                }),
                "style",
            );
            assert_invalid(
                billboard(BillboardStyle {
                    center,
                    ..Default::default()
                }),
                "style",
            );
        }
        assert_invalid(
            billboard(BillboardStyle {
                size: bad,
                ..Default::default()
            }),
            "style",
        );
        assert_invalid(
            billboard(BillboardStyle {
                angle: bad,
                ..Default::default()
            }),
            "style",
        );
        for i in 0..8 {
            let mut corners = [(0.0, 0.0); 4];
            let corner = &mut corners[i / 2];
            *(if i % 2 == 0 {
                &mut corner.0
            } else {
                &mut corner.1
            }) = bad;
            assert_invalid(
                dx.draw_modi_billboard_3d(position, corners, &graph, false),
                "corners",
            );
        }
    }
    let names = [
        "position, style",
        "position, style",
        "position, corners",
        "position",
        "position, rate",
        "position, style",
    ];
    for ((_, draw), name) in FUNCTIONS.into_iter().zip(names) {
        assert_invalid(draw(&dx, v(1e39, 0.0, 0.0), &graph, false), name);
    }
    let options = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let cube_map = dx.make_graph_with_options(4, 4, &options).unwrap();
    for (_, draw) in FUNCTIONS {
        assert_invalid(draw(&dx, position, &cube_map, false), "graph");
    }
    assert_eq!(painted_bounds(&screen(&dx), BACK), None);

    let target = dx.make_screen(16, 8, false).unwrap();
    dx.set_draw_screen(&target).unwrap();
    for (name, draw) in FUNCTIONS {
        assert_eq!(
            draw(&dx, position, &target, false),
            Err(Error::Graphics(GraphicsError::DrawScreenInUse)),
            "{name}"
        );
    }
    dx.end().unwrap();
    let dx = common::builder().not_draw(true).init().unwrap();
    for (name, draw) in FUNCTIONS {
        assert_eq!(
            draw(&dx, position, &graph, false),
            Err(Error::HandleOwnerMismatch),
            "{name}"
        );
    }
}
