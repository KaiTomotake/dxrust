//! 画像の拡大、回転、反転、自由変形、矩形の試験。

#![cfg(windows)]

mod common;

use std::f64::consts::PI;

use common::{
    TempDir,
    graph::{Rgba, alpha_graph, base_image, clear, opaque_graph, screen},
    sprite::{BACK, Position, assert_mapped, assert_texels, parallelogram, sheet, texel},
};
use dxrust::{
    BlendGraph,
    BlendGraphType,
    BlendMode,
    ChipMap,
    CircleGaugeStyle,
    ColorData,
    CoreError,
    DrawMode,
    Dx,
    Error,
    Graph,
    GraphOptions,
    GraphicsError,
    HandleType,
    ImageError,
    MatrixD,
    Rect,
    RectF,
    RotaGraphStyle,
    ZWriteMode,
    testing::Image,
};

const WIDTH: u32 = 48;
const HEIGHT: u32 = 40;

fn builder() -> dxrust::DxBuilder {
    common::builder().graph_mode(WIDTH, HEIGHT)
}

/// 背景を塗ってから`draw`で描いた画面。
#[track_caller]
fn draw(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

fn is_invalid_argument(result: Result<(), Error>, expected: &str) -> bool {
    matches!(
        result,
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) if name == expected
    )
}

/// 左右、上下の順に反転した、大きさが`size`の画像の画素の位置。
fn reversed(
    (x, y): (i32, i32),
    (reverse_x, reverse_y): (bool, bool),
    size: (i32, i32),
) -> (i32, i32) {
    (
        if reverse_x { size.0 - 1 - x } else { x },
        if reverse_y { size.1 - 1 - y } else { y },
    )
}

/// `rect`の内側なら、`rect`の左上からの位置。
fn within(rect: Rect, x: i32, y: i32) -> Option<(i32, i32)> {
    rect.contains_point((x, y))
        .then_some((x - rect.left, y - rect.top))
}

const REVERSES: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];

#[test]
fn 左右と上下を反転して描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 7, 4);
    for reverse in REVERSES {
        // 画面の内側と、端からはみ出す位置。
        for (x, y) in [(5, 6), (-3, -2), (45, 38)] {
            let rect = Rect::new(x, y, x + 7, y + 4);
            let expected =
                |x, y| within(rect, x, y).map(|position| reversed(position, reverse, (7, 4)));
            let image = draw(&dx, || dx.draw_reverse_graph(x, y, reverse, &graph, false));
            assert_texels(&image, expected);
            let image = draw(&dx, || {
                dx.draw_reverse_graph_f(x as f32, y as f32, reverse, &graph, false)
            });
            assert_texels(&image, expected);
        }
        // 2.4からは画素2、2.6からは画素3が最初になる。
        for (x, first) in [(2.4, 2), (2.6, 3)] {
            let image = draw(&dx, || {
                dx.draw_reverse_graph_f(x, 3.3, reverse, &graph, false)
            });
            let rect = Rect::new(first, 3, first + 7, 7);
            assert_texels(&image, |x, y| {
                within(rect, x, y).map(|position| reversed(position, reverse, (7, 4)))
            });
        }
    }
}

#[test]
fn 矩形に合わせて拡大して描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 4, 3);
    // 横に5倍、縦に3倍。右と下の辺は含まない。
    let rect = Rect::new(6, 8, 26, 17);
    for reverse in REVERSES {
        let (left, right) = if reverse.0 { (26, 6) } else { (6, 26) };
        let (top, bottom) = if reverse.1 { (17, 8) } else { (8, 17) };
        let expected =
            |x, y| within(rect, x, y).map(|(x, y)| reversed((x / 5, y / 3), reverse, (4, 3)));
        let image = draw(&dx, || {
            dx.draw_extend_graph(Rect::new(left, top, right, bottom), &graph, false)
        });
        assert_texels(&image, expected);
        let image = draw(&dx, || {
            let corner = |x: i32, y: i32| (x as f32, y as f32);
            dx.draw_extend_graph_f(corner(left, top), corner(right, bottom), &graph, false)
        });
        assert_texels(&image, expected);
    }
}

#[test]
fn 縮小と小数の範囲では画素の中心の色になる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 30, 27);
    // 横は10画素に縮め、画素の中心は、画像の画素1、4、…の中心になる。
    let image = draw(&dx, || {
        dx.draw_extend_graph(Rect::new(3, 2, 13, 11), &graph, false)
    });
    assert_texels(&image, |x, y| {
        within(Rect::new(3, 2, 13, 11), x, y).map(|(x, y)| (x * 3 + 1, y * 3 + 1))
    });
    let (left, top, right, bottom) = (3.3, 4.2, 30.8, 20.7);
    let image = draw(&dx, || {
        dx.draw_extend_graph_f((3.3, 4.2), (30.8, 20.7), &graph, false)
    });
    let corners = [(left, top), (right, top), (right, bottom), (left, bottom)];
    assert_mapped(&image, |x, y| parallelogram(corners, (30.0, 27.0), x, y));
}

#[test]
fn 大きさが0なら何も描かない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 4, 3);
    let zero = RotaGraphStyle::new(0.0, 1.0);
    let image = draw(&dx, || {
        dx.draw_extend_graph(Rect::new(5, 5, 5, 20), &graph, false)?;
        dx.draw_extend_graph(Rect::new(5, 5, 20, 5), &graph, false)?;
        dx.draw_extend_graph_f((5.0, 5.0), (5.0, 20.0), &graph, false)?;
        dx.draw_rota_graph(20, 20, &zero, &graph, false)?;
        dx.draw_rota_graph_f(20.0, 20.0, &zero, &graph, false)?;
        dx.draw_modi_graph([(9, 9); 4], &graph, false)
    });
    assert_texels(&image, |_, _| None);
}

#[test]
fn 画面よりはるかに大きく拡大しても画面の中を正しく描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 2, 2);
    // 画像の中心の画素の境が、画面の(20, 12)になる。
    let image = draw(&dx, || {
        let rect = Rect::new(20 - 100_000, 12 - 100_000, 100_020, 100_012);
        dx.draw_extend_graph(rect, &graph, false)
    });
    assert_texels(&image, |x, y| {
        Some((i32::from(x >= 20), i32::from(y >= 12)))
    });
    // 座標の端でも、失敗しない。
    draw(&dx, || {
        let rect = Rect::new(i32::MIN, i32::MAX, i32::MAX, i32::MIN);
        dx.draw_extend_graph(rect, &graph, false)?;
        dx.draw_modi_graph(
            [
                (i32::MIN, i32::MIN),
                (i32::MAX, i32::MIN),
                (0, i32::MAX),
                (i32::MIN, i32::MAX),
            ],
            &graph,
            false,
        )
    });
}

/// 画像の`center`を`position`に置いて、拡大してから右回りに回した、画像の左上、右上、右下、左下の位置。
fn rota_corners(
    position: Position,
    size: Position,
    center: Position,
    rate: Position,
    angle: f64,
) -> [Position; 4] {
    [(0.0, 0.0), (size.0, 0.0), size, (0.0, size.1)].map(|(u, v)| {
        let (x, y) = ((u - center.0) * rate.0, (v - center.1) * rate.1);
        // 画面のY座標は下向きなので、この向きが右回りになる。
        (
            position.0 + x * angle.cos() - y * angle.sin(),
            position.1 + x * angle.sin() + y * angle.cos(),
        )
    })
}

#[test]
fn 拡大と回転と反転を組み合わせて描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 16, 10);
    let size = (16.0, 10.0);
    for (center, rate, angle) in [
        (None, (1.0, 1.0), 0.32),
        (None, (2.1, 2.1), -0.61),
        (None, (1.3, 1.3), 100.0),
        (Some((0.0, 0.0)), (1.5, 1.5), 0.41),
        (Some((3.0, 9.0)), (0.8, 2.3), 2.06),
        // 画像の外も中心にできる。
        (Some((-4.5, 20.25)), (1.1, 1.2), 0.2),
        // 負の拡大率は、中心を基準に裏返す。
        (Some((4.0, 3.0)), (-1.4, 1.2), 0.63),
        (None, (-1.2, -1.2), 0.51),
    ] {
        for (reverse_x, reverse_y) in REVERSES {
            let style = RotaGraphStyle {
                center,
                rate,
                angle,
                reverse_x,
                reverse_y,
            };
            let center = center.map_or((8.0, 5.0), |(x, y): (f32, f32)| (x.into(), y.into()));
            let expected = |position: Position| {
                let corners = rota_corners(position, size, center, rate, angle);
                // 描く範囲は、反転しても変わらない。
                move |x, y| {
                    parallelogram(corners, size, x, y).map(|(u, v)| {
                        (
                            if reverse_x { size.0 - u } else { u },
                            if reverse_y { size.1 - v } else { v },
                        )
                    })
                }
            };
            let image = draw(&dx, || dx.draw_rota_graph(22, 19, &style, &graph, false));
            assert_mapped(&image, expected((22.0, 19.0)));
            let image = draw(&dx, || {
                dx.draw_rota_graph_f(21.25, 18.625, &style, &graph, false)
            });
            assert_mapped(&image, expected((21.25, 18.625)));
        }
    }
}

/// 右回りに90度ずつ`turns`回した画像で、`(x, y)`にある画素。`size`は回す前の大きさ。
fn turned((x, y): (i32, i32), turns: usize, (width, height): (i32, i32)) -> (i32, i32) {
    match turns {
        0 => (x, y),
        // 画像の左端が上、下端が左になる。
        1 => (y, height - 1 - x),
        2 => (width - 1 - x, height - 1 - y),
        _ => (width - 1 - y, x),
    }
}

#[test]
fn 整数の座標では直角の回転が画素の境に合う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    for (width, height) in [(4, 6), (5, 3), (4, 3), (5, 6), (1, 1)] {
        let graph = sheet(&dx, width as u32, height as u32);
        for turns in 0..4 {
            for rate in [1, 2, 3] {
                let (across, down) = if turns % 2 == 0 {
                    (width * rate, height * rate)
                } else {
                    (height * rate, width * rate)
                };
                // 大きさが奇数なら、中央の画素が(20, 17)になる。
                let (left, top) = (20 - across / 2, 17 - down / 2);
                let rect = Rect::new(left, top, left + across, top + down);
                let style = RotaGraphStyle::new(f64::from(rate), PI / 2.0 * turns as f64);
                let image = draw(&dx, || dx.draw_rota_graph(20, 17, &style, &graph, false));
                assert_texels(&image, |x, y| {
                    let (x, y) = within(rect, x, y)?;
                    Some(turned((x / rate, y / rate), turns, (width, height)))
                });
            }
        }
    }
}

#[test]
fn 小数の座標では半画素のずれを直さない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 5, 3);
    let style = RotaGraphStyle::default();
    // 整数の座標では、左上が(18, 16)になる。小数の座標では(17.5 + 小数, 15.5 + 小数)になる。
    let expected = |left, top| move |x, y| within(Rect::new(left, top, left + 5, top + 3), x, y);
    let image = draw(&dx, || dx.draw_rota_graph(20, 17, &style, &graph, false));
    assert_texels(&image, expected(18, 16));
    for (offset, left, top) in [(0.25, 18, 16), (-0.25, 17, 15), (0.75, 18, 16)] {
        let image = draw(&dx, || {
            dx.draw_rota_graph_f(20.0 + offset, 17.0 + offset, &style, &graph, false)
        });
        assert_texels(&image, expected(left, top));
    }
    // 回転の中心を指定しても同じ規則になる。中心が画素の境なら、ずれない。
    let style = RotaGraphStyle {
        center: Some((1.0, 1.5)),
        ..style
    };
    let image = draw(&dx, || dx.draw_rota_graph(20, 17, &style, &graph, false));
    assert_texels(&image, expected(19, 16));
    // 傾いていれば、整数の座標でもずらさない。
    let style = RotaGraphStyle::new(1.0, 0.3);
    let image = draw(&dx, || dx.draw_rota_graph(20, 17, &style, &graph, false));
    let corners = rota_corners((20.0, 17.0), (5.0, 3.0), (2.5, 1.5), (1.0, 1.0), 0.3);
    assert_mapped(&image, |x, y| parallelogram(corners, (5.0, 3.0), x, y));
}

#[test]
fn 平行四辺形に合わせて描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 12, 9);
    for corners in [
        [(4, 3), (34, 6), (40, 31), (10, 28)],
        // 裏返した形。
        [(34, 6), (4, 3), (10, 28), (40, 31)],
    ] {
        let image = draw(&dx, || dx.draw_modi_graph(corners, &graph, false));
        let corners = corners.map(|(x, y): (i32, i32)| (f64::from(x), f64::from(y)));
        assert_mapped(&image, |x, y| parallelogram(corners, (12.0, 9.0), x, y));
    }
    let corners = [(4.375, 3.25), (33.0, 6.0), (39.125, 31.5), (10.5, 28.75)];
    let image = draw(&dx, || dx.draw_modi_graph_f(corners, &graph, false));
    let corners = corners.map(|(x, y): (f32, f32)| (x.into(), y.into()));
    assert_mapped(&image, |x, y| parallelogram(corners, (12.0, 9.0), x, y));
}

/// 画像の中の割合が`(s, t)`の点の、画面の座標。向かい合う辺を同じ割合で分ける点を結ぶ。
fn bilinear([a, b, c, d]: [Position; 4], s: f64, t: f64) -> Position {
    let mix = |a: f64, b: f64, c: f64, d: f64| {
        (a * (1.0 - s) + b * s) * (1.0 - t) + (d * (1.0 - s) + c * s) * t
    };
    (mix(a.0, b.0, c.0, d.0), mix(a.1, b.1, c.1, d.1))
}

/// 画素の中心と、その色の画像の画素の中心を描くはずの位置との距離の、最大値。
fn max_modi_error(image: &Image, corners: [Position; 4], (width, height): (u32, u32)) -> f64 {
    let mut max: f64 = 0.0;
    for y in 0..image.height {
        for x in 0..image.width {
            let [column, row, blue, _] = image.pixel(x, y);
            let inside = common::scene::in_polygon(&corners, x, y);
            assert_eq!(blue == 200, inside, "画素({x}, {y})");
            if inside {
                let rate = |i: u8, size: u32| (f64::from(i) - 20.0 + 0.5) / f64::from(size);
                let position = bilinear(corners, rate(column, width), rate(row, height));
                let distance =
                    (position.0 - f64::from(x) - 0.5).hypot(position.1 - f64::from(y) - 0.5);
                max = max.max(distance);
            }
        }
    }
    max
}

#[test]
fn 台形でも画像が折れ曲がらない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let size = (40, 30);
    let graph = sheet(&dx, size.0, size.1);
    let corners = [(18.37, 4.21), (27.13, 4.74), (45.81, 36.62), (2.43, 35.34)];
    let target = corners.map(|(x, y): (f32, f32)| (f64::from(x), f64::from(y)));
    let image = draw(&dx, || dx.draw_modi_graph_f(corners, &graph, false));
    // 画像の1画素は、最も大きい下の辺で、横が1.1画素、縦が1.2画素になる。対角線の半分と、分割の誤差の0.25画素を許す。
    let error = max_modi_error(&image, target, size);
    assert!(error < 1.1, "{error}");
    // 整数の座標でも、同じ方法で描く。
    let integers = [(18, 4), (28, 5), (46, 37), (2, 35)];
    let image = draw(&dx, || dx.draw_modi_graph(integers, &graph, false));
    let target_integers = integers.map(|(x, y): (i32, i32)| (f64::from(x), f64::from(y)));
    let error = max_modi_error(&image, target_integers, size);
    assert!(error < 1.1, "{error}");
    // 2つの三角形だけで描くと、本来の位置から大きくずれる。
    dx.set_use_old_draw_modi_graph_code_flag(true);
    let image = draw(&dx, || dx.draw_modi_graph_f(corners, &graph, false));
    let error = max_modi_error(&image, target, size);
    assert!(error > 5.0, "{error}");
    // 左上の三角形の中では、三角形の頂点から一次式で決まる。
    let [a, b, _, d] = target;
    let fourth = (b.0 + d.0 - a.0, b.1 + d.1 - a.1);
    let (u, v) = parallelogram([a, b, fourth, d], (40.0, 30.0), 18, 12).unwrap();
    assert_eq!(image.pixel(18, 12), texel(u as u32, v as u32));
}

#[test]
fn 画像の一部を描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let whole = sheet(&dx, 40, 30);
    // 分割した画像では、その左上が原点になる。
    let part = dx
        .derivation_graph(&whole, Rect::new(10, 6, 34, 26))
        .unwrap();
    for (graph, origin, size) in [(&whole, (0, 0), (40, 30)), (&part, (10, 6), (24, 20))] {
        // 画像の内側、4つの辺のそれぞれと両側からはみ出す範囲、完全に外側。
        for source in [
            Rect::new(5, 4, 17, 11),
            Rect::new(-4, 4, 8, 11),
            Rect::new(5, -3, 17, 4),
            Rect::new(size.0 - 3, 4, size.0 + 6, 11),
            Rect::new(5, size.1 - 3, 17, size.1 + 4),
            Rect::new(-2, -3, size.0 + 2, size.1 + 1),
            Rect::new(-20, 0, 0, 10),
            Rect::new(size.0, 0, size.0 + 5, 10),
        ] {
            let (width, height) = (source.width() as i32, source.height() as i32);
            for reverse in REVERSES {
                let (x, y) = (2, 3);
                let expected = |px, py| {
                    let position = within(Rect::new(x, y, x + width, y + height), px, py)?;
                    let (u, v) = reversed(position, reverse, (width, height));
                    let (u, v) = (source.left + u, source.top + v);
                    Rect::new(0, 0, size.0, size.1)
                        .contains_point((u, v))
                        .then_some((origin.0 + u, origin.1 + v))
                };
                let image = draw(&dx, || {
                    dx.draw_rect_reverse_graph(x, y, source, reverse, graph, false)
                });
                assert_texels(&image, expected);
                let image = draw(&dx, || {
                    dx.draw_rect_reverse_graph_f(2.0, 3.0, source, reverse, graph, false)
                });
                assert_texels(&image, expected);
                if reverse == (false, false) {
                    let image = draw(&dx, || dx.draw_rect_graph(x, y, source, graph, false));
                    assert_texels(&image, expected);
                    let image = draw(&dx, || dx.draw_rect_graph_f(2.0, 3.0, source, graph, false));
                    assert_texels(&image, expected);
                }
            }
        }
    }
}

#[test]
fn 画像の一部を変形して描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 20, 14);
    let source = Rect::new(-2, 3, 10, 11);
    let size = (12.0, 8.0);
    // 範囲の中の位置から、画像の座標を求める。画像の外なら描かない。
    let in_source = |position: Option<Position>| {
        let (u, v) = position?;
        assert!((u - 2.0).abs() > 0.003, "画像の端に近すぎる");
        (u > 2.0).then_some((u - 2.0, v + 3.0))
    };

    let rect = Rect::new(4, 5, 41, 28);
    let image = draw(&dx, || {
        dx.draw_rect_extend_graph(rect, source, &graph, false)
    });
    let corners = [(4.0, 5.0), (41.0, 5.0), (41.0, 28.0), (4.0, 28.0)];
    assert_mapped(&image, |x, y| in_source(parallelogram(corners, size, x, y)));
    // 左右が逆なら、範囲の中で反転する。
    let rect = Rect::new(41, 5, 4, 28);
    let image = draw(&dx, || {
        dx.draw_rect_extend_graph(rect, source, &graph, false)
    });
    let flipped = [(41.0, 5.0), (4.0, 5.0), (4.0, 28.0), (41.0, 28.0)];
    assert_mapped(&image, |x, y| in_source(parallelogram(flipped, size, x, y)));
    let image = draw(&dx, || {
        dx.draw_rect_extend_graph_f((41.0, 5.0), (4.0, 28.0), source, &graph, false)
    });
    assert_mapped(&image, |x, y| in_source(parallelogram(flipped, size, x, y)));

    for (center, center_f64) in [(None, (6.0, 4.0)), (Some((1.0, 7.0)), (1.0, 7.0))] {
        let style = RotaGraphStyle {
            center,
            rate: (2.08, 2.25),
            angle: 0.46,
            ..Default::default()
        };
        let corners = |position| rota_corners(position, size, center_f64, (2.08, 2.25), 0.46);
        let image = draw(&dx, || {
            dx.draw_rect_rota_graph(20, 21, source, &style, &graph, false)
        });
        let target = corners((20.0, 21.0));
        assert_mapped(&image, |x, y| in_source(parallelogram(target, size, x, y)));
        let image = draw(&dx, || {
            dx.draw_rect_rota_graph_f(19.75, 20.5, source, &style, &graph, false)
        });
        let target = corners((19.75, 20.5));
        assert_mapped(&image, |x, y| in_source(parallelogram(target, size, x, y)));
    }

    let corners = [(6, 3), (40, 8), (43, 34), (9, 29)];
    let target = corners.map(|(x, y): (i32, i32)| (f64::from(x), f64::from(y)));
    let image = draw(&dx, || {
        dx.draw_rect_modi_graph(corners, source, &graph, false)
    });
    assert_mapped(&image, |x, y| in_source(parallelogram(target, size, x, y)));
    let image = draw(&dx, || {
        let corners = corners.map(|(x, y)| (x as f32, y as f32));
        dx.draw_rect_modi_graph_f(corners, source, &graph, false)
    });
    assert_mapped(&image, |x, y| in_source(parallelogram(target, size, x, y)));
}

#[test]
fn 整数の座標では画像の一部の回転も画素の境に合う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 20, 14);
    let source = Rect::new(3, 2, 8, 9);
    let style = RotaGraphStyle::default();
    let image = draw(&dx, || {
        dx.draw_rect_rota_graph(20, 17, source, &style, &graph, false)
    });
    assert_texels(&image, |x, y| {
        within(Rect::new(18, 14, 23, 21), x, y).map(|(x, y)| (x + 3, y + 2))
    });
}

#[test]
fn 画像の一部を小数で指定する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 20, 14);
    let source = RectF::new(2.25, 1.5, 9.75, 6.5);
    let size = (7.5, 5.0);
    let in_source = |position: Option<Position>| position.map(|(u, v)| (u + 2.25, v + 1.5));
    let upright = |left: f64, top: f64, right: f64, bottom: f64| {
        [(left, top), (right, top), (right, bottom), (left, bottom)]
    };
    let image = draw(&dx, || {
        dx.draw_rect_graph_f(3.1, 4.3, source, &graph, false)
    });
    let corners = upright(3.1, 4.3, 10.6, 9.3);
    assert_mapped(&image, |x, y| in_source(parallelogram(corners, size, x, y)));
    let image = draw(&dx, || {
        dx.draw_rect_extend_graph_f((3.1, 4.3), (44.4, 33.2), source, &graph, false)
    });
    let corners = upright(3.1, 4.3, 44.4, 33.2);
    assert_mapped(&image, |x, y| in_source(parallelogram(corners, size, x, y)));
    let style = RotaGraphStyle::new(3.0, 0.3);
    let image = draw(&dx, || {
        dx.draw_rect_rota_graph_f(20.0, 20.0, source, &style, &graph, false)
    });
    let corners = rota_corners((20.0, 20.0), size, (3.75, 2.5), (3.0, 3.0), 0.3);
    assert_mapped(&image, |x, y| in_source(parallelogram(corners, size, x, y)));
    let corners = [(4.375, 3.25), (33.0, 6.0), (39.125, 31.5), (10.5, 28.75)];
    let image = draw(&dx, || {
        dx.draw_rect_modi_graph_f(corners, source, &graph, false)
    });
    let corners = corners.map(|(x, y): (f32, f32)| (x.into(), y.into()));
    assert_mapped(&image, |x, y| in_source(parallelogram(corners, size, x, y)));
    let reverse = (true, true);
    let image = draw(&dx, || {
        dx.draw_rect_reverse_graph_f(3.1, 4.3, source, reverse, &graph, false)
    });
    let corners = [(10.6, 9.3), (3.1, 9.3), (3.1, 4.3), (10.6, 4.3)];
    assert_mapped(&image, |x, y| in_source(parallelogram(corners, size, x, y)));
}

#[test]
fn 分割した画像を回転しても隣の画素が混ざらない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    // 外側が赤、内側の4×4画素だけが緑の画像。
    let pixels: Vec<Rgba> = (0..100)
        .map(|i| {
            let inside = (3..7).contains(&(i % 10)) && (3..7).contains(&(i / 10));
            if inside {
                [0, 255, 0, 255]
            } else {
                [255, 0, 0, 255]
            }
        })
        .collect();
    let whole = opaque_graph(&dx, 10, &pixels);
    let part = dx.derivation_graph(&whole, Rect::new(3, 3, 7, 7)).unwrap();
    for i in 0..60 {
        let style = RotaGraphStyle::new(4.0 + f64::from(i) * 0.05, f64::from(i) * 0.11);
        let image = draw(&dx, || dx.draw_rota_graph(24, 20, &style, &part, false));
        assert!(image.pixels.iter().all(|pixel| pixel[0] != 255), "{i}");
        let source = Rect::new(3, 3, 7, 7);
        let image = draw(&dx, || {
            dx.draw_rect_rota_graph(24, 20, source, &style, &whole, false)
        });
        assert!(image.pixels.iter().all(|pixel| pixel[0] != 255), "{i}");
    }
}

type Draw<'a> = Box<dyn Fn() -> Result<(), Error> + 'a>;

/// 大きさが4×4の画像を、画面の(8, 8)から(12, 12)に描く、すべての変形の関数。
fn all_functions<'a>(dx: &'a Dx, graph: &'a Graph, trans: bool) -> Vec<(&'static str, Draw<'a>)> {
    let style = RotaGraphStyle::default();
    let source = Rect::new(0, 0, 4, 4);
    let corners = [(8, 8), (12, 8), (12, 12), (8, 12)];
    let corners_f = corners.map(|(x, y)| (x as f32, y as f32));
    let rect = Rect::new(8, 8, 12, 12);
    let none = (false, false);
    let (corner1, corner2) = ((8.0, 8.0), (12.0, 12.0));
    let gauge = CircleGaugeStyle::default();
    macro_rules! functions {
        ($($name:ident($($arg:expr),*);)*) => {
            vec![
                $((stringify!($name), Box::new(move || dx.$name($($arg),*, graph, trans)) as Draw<'a>),)*
                ("draw_chip_map", Box::new(move || {
                    let map = ChipMap { data: &[Some(0)], width: 1 };
                    dx.draw_chip_map(8, 8, &map, std::slice::from_ref(graph), trans)
                })),
                ("draw_circle_gauge", Box::new(move || dx.draw_circle_gauge(10, 10, 100.0, &gauge, graph))),
                ("draw_circle_gauge_f", Box::new(move || dx.draw_circle_gauge_f(10.0, 10.0, 100.0, &gauge, graph))),
            ]
        };
    }
    functions! {
        draw_reverse_graph(8, 8, none);
        draw_reverse_graph_f(8.0, 8.0, none);
        draw_extend_graph(rect);
        draw_extend_graph_f(corner1, corner2);
        draw_rota_graph(10, 10, &style);
        draw_rota_graph_f(10.0, 10.0, &style);
        draw_modi_graph(corners);
        draw_modi_graph_f(corners_f);
        draw_rect_graph(8, 8, source);
        draw_rect_graph_f(8.0, 8.0, source);
        draw_rect_reverse_graph(8, 8, source, none);
        draw_rect_reverse_graph_f(8.0, 8.0, source, none);
        draw_rect_extend_graph(rect, source);
        draw_rect_extend_graph_f(corner1, corner2, source);
        draw_rect_rota_graph(10, 10, source, &style);
        draw_rect_rota_graph_f(10.0, 10.0, source, &style);
        draw_rect_modi_graph(corners, source);
        draw_rect_modi_graph_f(corners_f, source);
        draw_tile(rect, (0, 0), 1.0, 0.0);
    }
}

const TARGET: Rect = Rect::new(8, 8, 12, 12);

/// `TARGET`の内側が`inside`、外側が背景になっていることを確かめる。
#[track_caller]
fn assert_target(image: &Image, inside: Rgba) {
    common::assert_pixels(image, |x, y| {
        if TARGET.contains_point((x as i32, y as i32)) {
            // 合成した値の丸め方は、GPUによって1だけ違ってよい。
            let actual = image.pixel(x, y);
            let near = actual.iter().zip(inside).all(|(a, b)| a.abs_diff(b) <= 1);
            if near { actual } else { inside }
        } else {
            BACK
        }
    });
}

#[test]
fn すべての関数が描画の設定と透過に従う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let [r, g, b, a] = [100, 200, 50, 102];
    let graph = alpha_graph(&dx, 4, &[[r, g, b, a]; 16]);
    for (name, function) in all_functions(&dx, &graph, false) {
        // 円グラフは、いつも透過する。
        if !name.contains("gauge") {
            assert_target(&draw(&dx, &function), [r, g, b, 255]);
        }
    }
    // 不透明度は102 / 255 = 0.4。アルファも同じ割合で混ざる。
    let mixed = |color: Rgba, rate: f64| {
        let mut index = 0;
        color.map(|value| {
            let back = BACK[index];
            index += 1;
            (f64::from(value) * rate + f64::from(back) * (1.0 - rate)).round() as u8
        })
    };
    for (_, function) in all_functions(&dx, &graph, true) {
        assert_target(&draw(&dx, &function), mixed([r, g, b, a], 0.4));
    }
    // 輝度、不透明度、足す色。
    dx.set_draw_bright(51, 102, 255);
    dx.set_draw_blend_mode(BlendMode::Alpha, 127);
    dx.set_draw_add_color(10, 20, 30);
    let color = [r / 5 + 10, g / 5 * 2 + 20, b + 30, 0];
    for (_, function) in all_functions(&dx, &graph, true) {
        let rate = 0.4 * 127.0 / 255.0;
        let expected = mixed([color[0], color[1], color[2], (rate * 255.0) as u8], rate);
        assert_target(&draw(&dx, &function), expected);
    }
}

#[test]
fn すべての関数が描く範囲と変換行列に従う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let color = [100, 200, 50, 255];
    let graph = opaque_graph(&dx, 4, &[color; 16]);
    dx.set_draw_area(Rect::new(10, 9, 30, 11));
    for (_, function) in all_functions(&dx, &graph, false) {
        common::assert_pixels(&draw(&dx, &function), |x, y| {
            let inside = (10..12).contains(&x) && (9..11).contains(&y);
            if inside { color } else { BACK }
        });
        assert_eq!(dx.draw_area(), Rect::new(10, 9, 30, 11));
    }
    dx.set_draw_area_full();
    // 2倍に拡大して、(5, 7)だけずらす。
    dx.set_transform_to_2d(MatrixD::new([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [5.0, 7.0, 0.0, 1.0],
    ]))
    .unwrap();
    for (_, function) in all_functions(&dx, &graph, false) {
        common::assert_pixels(&draw(&dx, &function), |x, y| {
            let inside = (21..29).contains(&x) && (23..31).contains(&y);
            if inside { color } else { BACK }
        });
    }
}

#[test]
fn 透過色だけの画像は変形しても透過色を描かない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("key.bmp");
    // 左半分が黒(既定の透過色)、右半分が明るい灰色。
    let pixels: Vec<Rgba> = (0..16)
        .map(|i| {
            if i % 4 < 2 {
                [0, 0, 0, 255]
            } else {
                [200, 200, 200, 255]
            }
        })
        .collect();
    dx.save_base_image_to_bmp(&path, &base_image(ColorData::XRGB8, 4, &pixels))
        .unwrap();
    let graph = dx.load_graph(&path).unwrap();
    for (name, function) in all_functions(&dx, &graph, true) {
        let image = draw(&dx, &function);
        assert_eq!(image.pixel(9, 9), BACK, "{name}");
        assert_eq!(image.pixel(10, 9)[..3], [200; 3], "{name}");
    }
}

#[test]
fn 線形補間では拡大した画素の間を混ぜる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 2, &[[40, 0, 200, 255], [240, 0, 40, 255]]);
    dx.set_draw_mode(DrawMode::Bilinear);
    let image = draw(&dx, || {
        dx.draw_extend_graph(Rect::new(0, 0, 8, 4), &graph, false)
    });
    // 画像の画素の中心は、画面の2.0と6.0になる。画素の中心は.5にある。
    for x in 0..8 {
        let rate = ((f64::from(x) + 0.5 - 2.0) / 4.0).clamp(0.0, 1.0);
        let expected = [40.0 + 200.0 * rate, 0.0, 200.0 - 160.0 * rate, 255.0];
        for (actual, expected) in image.pixel(x, 1).into_iter().zip(expected) {
            assert!((f64::from(actual) - expected).abs() <= 1.0, "{x}");
        }
    }
}

#[test]
fn すべての関数で使えない画像と設定がエラーになる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = dx.make_screen(4, 4, true).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    for (name, function) in all_functions(&dx, &graph, true) {
        assert_eq!(
            function(),
            Err(GraphicsError::DrawScreenInUse.into()),
            "{name}"
        );
    }
    let options = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let cube = dx.make_graph_with_options(4, 4, &options).unwrap();
    for (name, function) in all_functions(&dx, &cube, true) {
        assert!(is_invalid_argument(function(), "graph"), "{name}");
    }
    drop(dx);
    let dx = builder().init().unwrap();
    for (name, function) in all_functions(&dx, &graph, true) {
        assert_eq!(function(), Err(Error::HandleOwnerMismatch), "{name}");
    }
}

#[test]
fn 有限でない値がエラーになる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 4, 4);
    let source = Rect::new(0, 0, 2, 2);
    let none = (false, false);
    let normal = RotaGraphStyle::default();
    clear(&dx, BACK);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for (x, y) in [(bad, 0.0), (0.0, bad)] {
            for result in [
                dx.draw_graph_f(x, y, &graph, true),
                dx.draw_reverse_graph_f(x, y, none, &graph, true),
                dx.draw_rect_graph_f(x, y, source, &graph, true),
                dx.draw_rect_reverse_graph_f(x, y, source, none, &graph, true),
            ] {
                assert!(is_invalid_argument(result, "x, y"));
            }
            for result in [
                dx.draw_extend_graph_f((x, y), (5.0, 5.0), &graph, true),
                dx.draw_extend_graph_f((5.0, 5.0), (x, y), &graph, true),
                dx.draw_rect_extend_graph_f((x, y), (5.0, 5.0), source, &graph, true),
                dx.draw_rect_extend_graph_f((5.0, 5.0), (x, y), source, &graph, true),
            ] {
                assert!(is_invalid_argument(result, "corner1, corner2"));
            }
            for i in 0..4 {
                let mut corners = [(1.0, 1.0), (9.0, 1.0), (9.0, 9.0), (1.0, 9.0)];
                corners[i] = (x, y);
                let result = dx.draw_modi_graph_f(corners, &graph, true);
                assert!(is_invalid_argument(result, "corners"));
                let result = dx.draw_rect_modi_graph_f(corners, source, &graph, true);
                assert!(is_invalid_argument(result, "corners"));
            }
            for result in [
                dx.draw_rota_graph_f(x, y, &normal, &graph, true),
                dx.draw_rect_rota_graph_f(x, y, source, &normal, &graph, true),
            ] {
                assert!(is_invalid_argument(result, "x, y, style"));
            }
        }
        let bad_f64 = f64::from(bad);
        for style in [
            RotaGraphStyle {
                center: Some((bad, 0.0)),
                ..normal
            },
            RotaGraphStyle {
                center: Some((0.0, bad)),
                ..normal
            },
            RotaGraphStyle {
                rate: (bad_f64, 1.0),
                ..normal
            },
            RotaGraphStyle {
                rate: (1.0, bad_f64),
                ..normal
            },
            RotaGraphStyle {
                angle: bad_f64,
                ..normal
            },
        ] {
            for result in [
                dx.draw_rota_graph(5, 5, &style, &graph, true),
                dx.draw_rota_graph_f(5.0, 5.0, &style, &graph, true),
                dx.draw_rect_rota_graph(5, 5, source, &style, &graph, true),
                dx.draw_rect_rota_graph_f(5.0, 5.0, source, &style, &graph, true),
            ] {
                assert!(is_invalid_argument(result, "x, y, style"));
            }
        }
        for source in [
            RectF::new(bad, 0.0, 2.0, 2.0),
            RectF::new(0.0, bad, 2.0, 2.0),
            RectF::new(0.0, 0.0, bad, 2.0),
            RectF::new(0.0, 0.0, 2.0, bad),
        ] {
            let result = dx.draw_rect_graph_f(0.0, 0.0, source, &graph, true);
            assert!(is_invalid_argument(result, "source"));
        }
    }
    // 有限でも、位置が`f32`で表せない。
    let huge = RotaGraphStyle::new(1e200, 0.0);
    for result in [
        dx.draw_rota_graph(5, 5, &huge, &graph, true),
        dx.draw_rota_graph_f(5.0, 5.0, &huge, &graph, true),
        // 画像の外だけを描くときも、同じエラーになる。
        dx.draw_rect_rota_graph(5, 5, Rect::new(9, 9, 10, 10), &huge, &graph, true),
    ] {
        assert!(is_invalid_argument(result, "x, y, style"));
    }
    assert_texels(&screen(&dx), |_, _| None);
}

#[test]
fn 描く元の範囲が空ならエラーになる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 4, 4);
    let style = RotaGraphStyle::default();
    let corners = [(1, 1), (9, 1), (9, 9), (1, 9)];
    let corners_f = corners.map(|(x, y)| (x as f32, y as f32));
    let none = (false, false);
    for source in [
        Rect::new(1, 1, 1, 3),
        Rect::new(1, 1, 3, 1),
        Rect::new(3, 1, 1, 3),
        Rect::new(1, 3, 3, 1),
    ] {
        for result in [
            dx.draw_rect_graph(0, 0, source, &graph, true),
            dx.draw_rect_reverse_graph(0, 0, source, none, &graph, true),
            dx.draw_rect_extend_graph(Rect::new(0, 0, 9, 9), source, &graph, true),
            dx.draw_rect_rota_graph(0, 0, source, &style, &graph, true),
            dx.draw_rect_modi_graph(corners, source, &graph, true),
        ] {
            let error = Error::Core(CoreError::Image(ImageError::InvalidRect(source)));
            assert_eq!(result, Err(error));
        }
        for result in [
            dx.draw_rect_graph_f(0.0, 0.0, source, &graph, true),
            dx.draw_rect_reverse_graph_f(0.0, 0.0, source, none, &graph, true),
            dx.draw_rect_extend_graph_f((0.0, 0.0), (9.0, 9.0), source, &graph, true),
            dx.draw_rect_rota_graph_f(0.0, 0.0, source, &style, &graph, true),
            dx.draw_rect_modi_graph_f(corners_f, source, &graph, true),
        ] {
            assert!(is_invalid_argument(result, "source"));
        }
    }
}

#[test]
fn ファイルを読み込んで描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("image.bmp");
    let pixels: Vec<_> = (0..12).map(|i| texel(i % 4, i / 4)).collect();
    dx.save_base_image_to_bmp(&path, &base_image(ColorData::XRGB8, 4, &pixels))
        .unwrap();
    let handles = dx.handle_num(HandleType::Graph);
    let image = draw(&dx, || dx.load_graph_screen(7, 5, &path, false));
    let actual = |x, y| image.pixel(x, y)[..3].to_vec();
    for (x, y) in [(7, 5), (10, 7), (8, 6)] {
        assert_eq!(actual(x, y), texel(x - 7, y - 5)[..3]);
    }
    for (x, y) in [(6, 5), (11, 7), (7, 4), (10, 8)] {
        assert_eq!(actual(x, y), BACK[..3]);
    }
    assert_eq!(dx.handle_num(HandleType::Graph), handles);
    assert!(
        dx.load_graph_screen(0, 0, dir.0.join("none.bmp"), false)
            .is_err()
    );
}

#[test]
fn すべての関数がブレンド画像とzバッファの設定に従う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let color = [100, 200, 50, 255];
    let graph = opaque_graph(&dx, 4, &[color; 16]);
    // 画素ごとに違うアルファ。
    let mask: Vec<Rgba> = (0..16).map(|i| [0, 0, 0, (i * 5 % 16) * 16]).collect();
    let blend = alpha_graph(&dx, 4, &mask);
    let border = 100;
    let wipe = BlendGraph::new(&blend, BlendGraphType::Wipe { border, range: 1 });
    dx.set_blend_graph(Some(&wipe)).unwrap();
    for (_, function) in all_functions(&dx, &graph, false) {
        common::assert_pixels(&draw(&dx, &function), |x, y| {
            let drawn = within(TARGET, x as i32, y as i32)
                .is_some_and(|(x, y)| mask[(y * 4 + x) as usize][3] >= border);
            if drawn { color } else { BACK }
        });
    }
    dx.set_blend_graph(None).unwrap();
    // 手前の値を書き込むと、奥の画像は描かれない。
    dx.set_use_z_buffer_flag(true);
    for (_, function) in all_functions(&dx, &graph, false) {
        clear(&dx, BACK);
        dx.draw_to_z_buffer(ZWriteMode::Mask, function).unwrap();
        let whole = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
        dx.draw_extend_graph(whole, &graph, false).unwrap();
        common::assert_pixels(&screen(&dx), |x, y| {
            if TARGET.contains_point((x as i32, y as i32)) {
                BACK
            } else {
                color
            }
        });
    }
}

#[test]
fn 小数の座標のほかの関数も整数の座標の規則を使わない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let color = [1, 2, 3, 255];
    let graph = opaque_graph(&dx, 5, &[color; 15]);
    let source = Rect::new(0, 0, 5, 3);
    let style = RotaGraphStyle::default();
    let gauge = CircleGaugeStyle::default();
    let assert_at = |image: &Image, left, top| {
        common::assert_pixels(image, |x, y| {
            let rect = Rect::new(left, top, left + 5, top + 3);
            if rect.contains_point((x as i32, y as i32)) {
                color
            } else {
                BACK
            }
        });
    };
    // 画像の中心を(20, 17)に置くと、左上は(17.5, 15.5)になる。画素の中心を通る左と上の辺は、範囲に含む。
    let draws: [Draw; 3] = [
        Box::new(|| dx.draw_rota_graph_f(20.0, 17.0, &style, &graph, false)),
        Box::new(|| dx.draw_rect_rota_graph_f(20.0, 17.0, source, &style, &graph, false)),
        Box::new(|| dx.draw_circle_gauge_f(20.0, 17.0, 100.0, &gauge, &graph)),
    ];
    for function in draws {
        assert_at(&draw(&dx, function), 17, 15);
    }
    // 整数の座標では、画素の境に合わせる。
    let draws: [Draw; 3] = [
        Box::new(|| dx.draw_rota_graph(20, 17, &style, &graph, false)),
        Box::new(|| dx.draw_rect_rota_graph(20, 17, source, &style, &graph, false)),
        Box::new(|| dx.draw_circle_gauge(20, 17, 100.0, &gauge, &graph)),
    ];
    for function in draws {
        assert_at(&draw(&dx, function), 18, 16);
    }
    // 座標の小数部を捨てない。
    let sheet = sheet(&dx, 5, 3);
    let blend = BlendGraph::new(&graph, BlendGraphType::Normal { ratio: 0 });
    let none = (false, false);
    let (corner1, corner2) = ((2.6, 3.6), (7.6, 6.6));
    let corners = [(2.6, 3.6), (7.6, 3.6), (7.6, 6.6), (2.6, 6.6)];
    let draws: [Draw; 9] = [
        Box::new(|| dx.draw_reverse_graph_f(2.6, 3.6, none, &sheet, false)),
        Box::new(|| dx.draw_rect_graph_f(2.6, 3.6, source, &sheet, false)),
        Box::new(|| dx.draw_rect_reverse_graph_f(2.6, 3.6, source, none, &sheet, false)),
        Box::new(|| dx.draw_blend_graph_f(2.6, 3.6, &sheet, false, &blend)),
        Box::new(|| dx.draw_extend_graph_f(corner1, corner2, &sheet, false)),
        Box::new(|| dx.draw_rect_extend_graph_f(corner1, corner2, source, &sheet, false)),
        Box::new(|| dx.draw_modi_graph_f(corners, &sheet, false)),
        Box::new(|| dx.draw_rect_modi_graph_f(corners, source, &sheet, false)),
        Box::new(|| dx.draw_rota_graph_f(5.1, 5.1, &style, &sheet, false)),
    ];
    for function in draws {
        assert_texels(&draw(&dx, function), |x, y| {
            within(Rect::new(3, 4, 8, 7), x, y)
        });
    }
}

#[test]
fn 分割した画像を縮小しても隣の画素が混ざらない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    // 中央の20×20が緑で、その周りが赤。
    let green = [0, 255, 0, 255];
    let pixels: Vec<Rgba> = (0..1600)
        .map(|i| {
            let inside = Rect::new(10, 10, 30, 30).contains_point((i % 40, i / 40));
            if inside {
                [0, 255, 0, 255]
            } else {
                [255, 0, 0, 255]
            }
        })
        .collect();
    let graph = opaque_graph(&dx, 40, &pixels);
    let part = Rect::new(10, 10, 30, 30);
    let mut drawn = 0;
    for i in 0..60 {
        let scale = 0.02 + 0.006 * f64::from(i);
        let shift = f64::from(i) * 0.37;
        // 半分は、行列で縮める。
        let image = if i % 2 == 0 {
            dx.set_transform_to_2d(MatrixD::new([
                [scale, 0.0, 0.0, 0.0],
                [0.0, scale, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [5.0 + shift, 6.0 + shift, 0.0, 1.0],
            ]))
            .unwrap();
            draw(&dx, || {
                for y in 0..6 {
                    for x in 0..6 {
                        dx.draw_rect_graph(x * 20, y * 20, part, &graph, false)?;
                    }
                }
                Ok(())
            })
        } else {
            dx.reset_transform_to_2d();
            draw(&dx, || {
                for x in 0..12 {
                    let style = RotaGraphStyle::new(scale, shift);
                    let x = 2.0 + x as f32 * 3.31;
                    dx.draw_rect_rota_graph_f(x, x, part, &style, &graph, false)?;
                }
                Ok(())
            })
        };
        dx.reset_transform_to_2d();
        let whole = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
        let part = dx.derivation_graph(&graph, part).unwrap();
        let tiled = draw(&dx, || {
            dx.draw_tile(whole, (i, i), scale, shift, &part, false)
        });
        let gauge = draw(&dx, || {
            let style = CircleGaugeStyle {
                scale,
                ..Default::default()
            };
            for x in 0..12 {
                let x = 2.0 + x as f32 * 3.31;
                dx.draw_circle_gauge_f(x, x, 90.0, &style, &part)?;
            }
            Ok(())
        });
        let pixels = image.pixels.into_iter().chain(gauge.pixels);
        for pixel in pixels.chain(tiled.pixels) {
            assert!(pixel == BACK || pixel == green, "{i}: {pixel:?}");
            drawn += i32::from(pixel != BACK);
        }
    }
    // タイルは、必ず画面の全体を埋める。
    let tiled = 60 * (WIDTH * HEIGHT) as i32;
    assert!(drawn > tiled + 1000, "{drawn}");
}

#[test]
fn 大きく拡大する行列でも自由変形の画像が折れ曲がらない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let size = (20, 16);
    let graph = sheet(&dx, size.0, size.1);
    // 変換する前の形は、1画素ほどしかない。
    let corners = [(0.01, 0.0), (0.2, 0.02), (1.0, 0.83), (-0.32, 0.76)];
    dx.set_transform_to_2d(MatrixD::new([
        [33.0, 0.0, 0.0, 0.0],
        [0.0, 41.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [12.1, 3.2, 0.0, 1.0],
    ]))
    .unwrap();
    let image = draw(&dx, || dx.draw_modi_graph_f(corners, &graph, false));
    let target =
        corners.map(|(x, y): (f32, f32)| (f64::from(x) * 33.0 + 12.1, f64::from(y) * 41.0 + 3.2));
    // 画像の1画素は、最も大きい下の辺で、横も縦も約2.1画素になる。対角線の半分と、分割の誤差の0.25画素を許す。
    let error = max_modi_error(&image, target, size);
    assert!(error < 1.8, "{error}");
}

#[test]
fn 遠近の付く行列で正方形に見える台形でも画像が折れ曲がらない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let size = (16, 16);
    let graph = sheet(&dx, size.0, size.1);
    // 下の辺ほど遠くなり、台形が正方形に見える行列。
    let (k, x, y) = (1.0 / 32.0, 20.0, 4.0);
    dx.set_transform_to_2d(MatrixD::new([
        [1.0, 0.0, 0.0, 0.0],
        [x * k, 1.0 + y * k, 0.0, k],
        [0.0, 0.0, 1.0, 0.0],
        [x, y, 0.0, 1.0],
    ]))
    .unwrap();
    let corners = [(-16.0, 0.0), (16.0, 0.0), (32.0, 32.0), (-32.0, 32.0)];
    let image = draw(&dx, || dx.draw_modi_graph_f(corners, &graph, false));
    let mut drawn = 0;
    for (px, py) in (0..WIDTH).flat_map(|px| (0..HEIGHT).map(move |py| (px, py))) {
        // 画面の座標から、変換する前の座標と、画像の中の割合を求める。
        let (sx, sy) = (f64::from(px) + 0.5 - x, f64::from(py) + 0.5 - y);
        let w = 1.0 / (1.0 - sy * k);
        let t = sy * w / 32.0;
        let s = (sx * w / (16.0 + 16.0 * t) + 1.0) / 2.0;
        let actual = image.pixel(px, py);
        if !(0.0..1.0).contains(&s) || !(0.0..1.0).contains(&t) {
            assert_eq!(actual, BACK, "画素({px}, {py})");
            continue;
        }
        drawn += 1;
        for (value, rate) in [(actual[0], s), (actual[1], t)] {
            // 画面の1画素は、下の端で、縦が画像の約2画素になる。許すのは、画素の半分と、分割の誤差の0.25画素。
            let error = (f64::from(value) - 20.0 + 0.5 - rate * 16.0).abs();
            assert!(error <= 0.5 + 0.25 * 2.0, "画素({px}, {py}): {error}");
        }
    }
    assert!(drawn > 400, "{drawn}");
}

#[test]
fn 整数の座標で一部を描いても画素を補間しない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = dx.make_graph(2, 2).unwrap();
    let color: Rgba = [200, 100, 50, 102];
    dx.fill_graph(&graph, common::graph::color(color)).unwrap();
    // 整数の座標では、縮尺も位置もずれないので、線形補間の設定でも補間しない。
    dx.set_draw_mode(DrawMode::Bilinear);
    let source = Rect::new(0, 0, 2, 2);
    let expected = draw(&dx, || dx.draw_graph(1, 1, &graph, true));
    let image = draw(&dx, || dx.draw_rect_graph(1, 1, source, &graph, true));
    assert_eq!(image.pixels, expected.pixels);
    let map = ChipMap {
        data: &[Some(0)],
        width: 1,
    };
    let image = draw(&dx, || {
        dx.draw_chip_map(1, 1, &map, std::slice::from_ref(&graph), true)
    });
    assert_eq!(image.pixels, expected.pixels);
    // 小数の座標と、変形する関数では補間する。
    let half = draw(&dx, || dx.draw_graph_f(1.0, 1.0, &graph, true));
    assert_ne!(half.pixels, expected.pixels);
    let rect = Rect::new(1, 1, 3, 3);
    let draws: [Draw; 3] = [
        Box::new(|| dx.draw_rect_graph_f(1.0, 1.0, source, &graph, true)),
        Box::new(|| dx.draw_extend_graph(rect, &graph, true)),
        Box::new(|| dx.draw_circle_gauge(2, 2, 99.999, &CircleGaugeStyle::default(), &graph)),
    ];
    for function in draws {
        assert_eq!(draw(&dx, function).pixel(2, 2), half.pixel(2, 2));
    }
}
