//! ブレンド画像を合成する描画の試験。

#![cfg(windows)]

mod common;

use common::graph::{Rgba, alpha_graph, clear, load, opaque_graph, screen};
use dxrust::{
    BlendGraph,
    BlendGraphPosMode,
    BlendGraphType,
    BlendMode,
    CmpType,
    ColorData,
    CoreError,
    DrawMode,
    DrawScreen,
    Dx,
    Error,
    Graph,
    GraphOptions,
    GraphicsError,
    HandleType,
    MatrixD,
    Rect,
    RotaGraphStyle,
    testing::Image,
};

const WIDTH: u32 = 40;
const HEIGHT: u32 = 32;
const BACK: Rgba = [90, 30, 200, 60];

/// 描く画像とブレンド画像の大きさ。
const SIZE: (i32, i32) = (8, 6);
const BLEND_SIZE: (i32, i32) = (14, 11);

fn builder() -> dxrust::DxBuilder {
    common::builder().graph_mode(WIDTH, HEIGHT)
}

/// 描く画像の画素。
fn target_pixel((x, y): (i32, i32)) -> Rgba {
    [
        10 + 30 * x as u8,
        240 - 40 * y as u8,
        (x * 7 + y * 50) as u8,
        55 + 40 * y as u8,
    ]
}

/// ブレンド画像の画素。外側では、最も近い端の画素。
fn blend_pixel((x, y): (i32, i32)) -> Rgba {
    let (x, y) = (
        x.clamp(0, BLEND_SIZE.0 - 1) as u8,
        y.clamp(0, BLEND_SIZE.1 - 1) as u8,
    );
    [250 - 15 * x, 20 * y, 5 * x + 9 * y, 255 - 18 * x - y]
}

fn pixels(size: (i32, i32), pixel: impl Fn((i32, i32)) -> Rgba) -> Vec<Rgba> {
    (0..size.0 * size.1)
        .map(|i| pixel((i % size.0, i / size.0)))
        .collect()
}

fn target_graph(dx: &Dx) -> Graph {
    alpha_graph(dx, SIZE.0 as u32, &pixels(SIZE, target_pixel))
}

fn blend_graph(dx: &Dx) -> Graph {
    alpha_graph(dx, BLEND_SIZE.0 as u32, &pixels(BLEND_SIZE, blend_pixel))
}

/// 背景を塗ってから`draw`で描いた画面。
#[track_caller]
fn draw(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

/// 画素ごとに、`expected`が返す0から255までの実数か、`None`なら背景になっていることを確かめる。
#[track_caller]
fn assert_blended(image: &Image, expected: impl Fn(i32, i32) -> Option<[f64; 4]>) {
    let mut drawn = 0;
    for y in 0..image.height {
        for x in 0..image.width {
            let actual = image.pixel(x, y);
            let Some(expected) = expected(x as i32, y as i32) else {
                assert_eq!(actual, BACK, "画素({x}, {y})");
                continue;
            };
            drawn += 1;
            for (value, expected) in actual.into_iter().zip(expected) {
                // 混ぜる前の色と、混ぜる2つの値を、それぞれ丸めるGPUがある。
                assert!(
                    (f64::from(value) - expected).abs() <= 1.51,
                    "画素({x}, {y}): {actual:?}, {expected}"
                );
            }
        }
    }
    assert!(drawn > 0, "何も描かれない");
}

/// `ratio`の割合で`blend`にした色。
fn mix(target: Rgba, blend: Rgba, ratio: f64) -> [f64; 4] {
    [0, 1, 2, 3].map(|i| f64::from(target[i]) * (1.0 - ratio) + f64::from(blend[i]) * ratio)
}

/// `color`を、`alpha`(1を1とする)の不透明度で背景に混ぜた色。
fn over([r, g, b, _]: [f64; 4], alpha: f64) -> [f64; 4] {
    let source = [r, g, b, alpha * 255.0];
    [0, 1, 2, 3].map(|i| source[i] * alpha + f64::from(BACK[i]) * (1.0 - alpha))
}

/// 画像を(x, y)に置いたときの、画像の中の画素。
fn within(origin: (i32, i32), size: (i32, i32), pixel: (i32, i32)) -> Option<(i32, i32)> {
    let (x, y) = (pixel.0 - origin.0, pixel.1 - origin.1);
    ((0..size.0).contains(&x) && (0..size.1).contains(&y)).then_some((x, y))
}

/// 合成の方法が決める、ブレンド画像の割合と、描く割合。
fn effect(blend_type: BlendGraphType, blend: Rgba) -> (f64, f64) {
    let alpha = f64::from(blend[3]);
    match blend_type {
        BlendGraphType::Normal { ratio } => (f64::from(ratio) / 255.0, 1.0),
        BlendGraphType::Wipe { border, range } if range <= 1 => {
            (0.0, f64::from(u8::from(blend[3] >= border)))
        }
        // 境界は、範囲の幅の分だけ余分に動く。
        BlendGraphType::Wipe { border, range } => {
            let width = if range == 255 {
                1.0
            } else {
                f64::from(range) / 256.0
            };
            let end = f64::from(border) * (1.0 + width);
            (0.0, (1.0 - (end - alpha) / (255.0 * width)).clamp(0.0, 1.0))
        }
        BlendGraphType::Alpha => (0.0, alpha / 255.0),
    }
}

const TYPES: [BlendGraphType; 10] = [
    BlendGraphType::Normal { ratio: 0 },
    BlendGraphType::Normal { ratio: 100 },
    BlendGraphType::Normal { ratio: 255 },
    BlendGraphType::Wipe {
        border: 0,
        range: 1,
    },
    BlendGraphType::Wipe {
        border: 180,
        range: 1,
    },
    BlendGraphType::Wipe {
        border: 180,
        range: 64,
    },
    BlendGraphType::Wipe {
        border: 150,
        range: 128,
    },
    BlendGraphType::Wipe {
        border: 120,
        range: 255,
    },
    BlendGraphType::Wipe {
        border: 100,
        range: 30,
    },
    BlendGraphType::Alpha,
];

/// 画像の画素とブレンド画像の画素から決まる、画面の色。描かなければ`None`。
fn expected_pixel(
    blend_type: BlendGraphType,
    (target, blend): (Rgba, Rgba),
    trans: bool,
) -> Option<[f64; 4]> {
    let (ratio, rate) = effect(blend_type, blend);
    let color = mix(target, blend, ratio);
    if rate * 255.0 < 0.5 {
        return None;
    }
    let is_normal = matches!(blend_type, BlendGraphType::Normal { .. });
    match (trans, is_normal) {
        // 透過しない`Normal`は、混ぜずに上書きする。
        (false, true) => Some([color[0], color[1], color[2], 255.0]),
        (false, false) => Some(over(color, rate)),
        (true, _) => Some(over(color, color[3] / 255.0 * rate)),
    }
}

#[test]
fn 合成の方法ごとに描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let (graph, blend) = (target_graph(&dx), blend_graph(&dx));
    for blend_type in TYPES {
        for trans in [false, true] {
            let expected = |x, y| {
                let pixel = within((5, 7), SIZE, (x, y))?;
                expected_pixel(blend_type, (target_pixel(pixel), blend_pixel(pixel)), trans)
            };
            let setting = BlendGraph::new(&blend, blend_type);
            let image = draw(&dx, || dx.draw_blend_graph(5, 7, &graph, trans, &setting));
            assert_blended(&image, expected);
            let image = draw(&dx, || {
                dx.draw_blend_graph_f(5.0, 7.0, &graph, trans, &setting)
            });
            assert_blended(&image, expected);
            dx.set_blend_graph(Some(&setting)).unwrap();
            let image = draw(&dx, || dx.draw_graph(5, 7, &graph, trans));
            assert_blended(&image, expected);
            dx.set_blend_graph(None).unwrap();
        }
    }
}

#[test]
fn ワイプの境界が端なら全体を描くか何も描かない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    // アルファが0と255の画素を含む。
    let graph = opaque_graph(&dx, 3, &[[200, 100, 50, 255]; 3]);
    let blend = alpha_graph(&dx, 3, &[[0, 0, 0, 0], [0, 0, 0, 128], [0, 0, 0, 255]]);
    for range in [0, 1, 2, 64, 128, 255] {
        let wipe = |border| BlendGraph::new(&blend, BlendGraphType::Wipe { border, range });
        let image = draw(&dx, || dx.draw_blend_graph(1, 1, &graph, false, &wipe(0)));
        common::assert_pixels(&image, |x, y| {
            if (1..4).contains(&x) && y == 1 {
                [200, 100, 50, 255]
            } else {
                BACK
            }
        });
        let image = draw(&dx, || dx.draw_blend_graph(1, 1, &graph, false, &wipe(255)));
        common::assert_pixels(&image, |_, _| BACK);
    }
}

#[test]
fn ブレンド画像の位置() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let (graph, blend) = (target_graph(&dx), blend_graph(&dx));
    // 分割した画像でも、それぞれの左上を基準にし、範囲の外の画素は使わない。
    let part = Rect::new(2, 1, 7, 5);
    let blend_part = Rect::new(3, 2, 12, 9);
    let graphs = [
        (graph.clone(), Rect::new(0, 0, SIZE.0, SIZE.1)),
        (dx.derivation_graph(&graph, part).unwrap(), part),
    ];
    let blends = [
        (blend.clone(), Rect::new(0, 0, BLEND_SIZE.0, BLEND_SIZE.1)),
        (dx.derivation_graph(&blend, blend_part).unwrap(), blend_part),
    ];
    let blend_type = BlendGraphType::Normal { ratio: 100 };
    for (graph, area) in &graphs {
        for (blend, blend_area) in &blends {
            for position in [(0, 0), (4, 3), (-3, -2), (100, -100)] {
                for pos_mode in [BlendGraphPosMode::DrawGraph, BlendGraphPosMode::Screen] {
                    let setting = BlendGraph {
                        position,
                        pos_mode,
                        ..BlendGraph::new(blend, blend_type)
                    };
                    let image = draw(&dx, || dx.draw_blend_graph(6, 4, graph, false, &setting));
                    assert_blended(&image, |x, y| {
                        let size = (area.right - area.left, area.bottom - area.top);
                        let pixel = within((6, 4), size, (x, y))?;
                        let (u, v) = match pos_mode {
                            BlendGraphPosMode::DrawGraph => {
                                (pixel.0 + position.0, pixel.1 + position.1)
                            }
                            BlendGraphPosMode::Screen => (x - position.0, y - position.1),
                        };
                        let Rect {
                            left,
                            top,
                            right,
                            bottom,
                        } = *blend_area;
                        let blend = blend_pixel((
                            (u + left).clamp(left, right - 1),
                            (v + top).clamp(top, bottom - 1),
                        ));
                        let target = target_pixel((pixel.0 + area.left, pixel.1 + area.top));
                        expected_pixel(blend_type, (target, blend), false)
                    });
                }
            }
        }
    }
}

#[test]
fn ブレンド画像も変形に従う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let (graph, blend) = (target_graph(&dx), blend_graph(&dx));
    let blend_type = BlendGraphType::Normal { ratio: 100 };
    let pixel_at = |pixel, position: (i32, i32)| {
        let blend = blend_pixel(position);
        expected_pixel(blend_type, (target_pixel(pixel), blend), false)
    };
    let mut setting = BlendGraph {
        position: (2, 1),
        ..BlendGraph::new(&blend, blend_type)
    };
    dx.set_blend_graph(Some(&setting)).unwrap();
    // 3倍に拡大して、左右を反転する。
    let rect = Rect::new(29, 3, 5, 21);
    let image = draw(&dx, || dx.draw_extend_graph(rect, &graph, false));
    let extended =
        |x: i32, y: i32| within((5, 3), (24, 18), (x, y)).map(|(x, y)| (SIZE.0 - 1 - x / 3, y / 3));
    assert_blended(&image, |x, y| {
        let (u, v) = extended(x, y)?;
        pixel_at((u, v), (u + 2, v + 1))
    });
    // 右回りに90度。画像の上が右になる。
    let style = RotaGraphStyle::new(1.0, std::f64::consts::FRAC_PI_2);
    let image = draw(&dx, || dx.draw_rota_graph(20, 15, &style, &graph, false));
    assert_blended(&image, |x, y| {
        let (x, y) = within((17, 11), (6, 8), (x, y))?;
        let (u, v) = (y, 5 - x);
        pixel_at((u, v), (u + 2, v + 1))
    });
    // 画像の一部を描くと、その左上が基準になる。画像の外を含む範囲でも同じ。
    for source in [Rect::new(3, 2, 7, 6), Rect::new(-2, -1, 5, 4)] {
        let image = draw(&dx, || dx.draw_rect_graph(9, 8, source, &graph, false));
        assert_blended(&image, |x, y| {
            let size = (source.right - source.left, source.bottom - source.top);
            let (x, y) = within((9, 8), size, (x, y))?;
            let pixel = within((0, 0), SIZE, (x + source.left, y + source.top))?;
            pixel_at(pixel, (x + 2, y + 1))
        });
    }
    // 画面を基準にすると、変形に従わない。
    setting.pos_mode = BlendGraphPosMode::Screen;
    dx.set_blend_graph(Some(&setting)).unwrap();
    let image = draw(&dx, || dx.draw_extend_graph(rect, &graph, false));
    assert_blended(&image, |x, y| pixel_at(extended(x, y)?, (x - 2, y - 1)));
    // 行列は、ブレンド画像を置いた後に掛ける。
    dx.set_transform_to_2d(MatrixD::new([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [4.0, 6.0, 0.0, 1.0],
    ]))
    .unwrap();
    let image = draw(&dx, || dx.draw_graph(3, 2, &graph, false));
    assert_blended(&image, |x, y| {
        let (x, y) = ((x - 4).div_euclid(2), (y - 6).div_euclid(2));
        pixel_at(within((3, 2), SIZE, (x, y))?, (x - 2, y - 1))
    });
}

#[test]
fn ほかの描画の設定と組み合わせる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    // 乗算済みの画像としても正しい色。
    let color: Rgba = [100, 40, 120, 150];
    let blend_color: Rgba = [30, 60, 10, 102];
    let graph = alpha_graph(&dx, 1, &[color]);
    let blend = alpha_graph(&dx, 1, &[blend_color]);
    let back = BACK.map(f64::from);
    let pixel = |blend_type| {
        let setting = BlendGraph::new(&blend, blend_type);
        draw(&dx, || dx.draw_blend_graph(2, 3, &graph, true, &setting))
    };
    // どちらの方法も、不透明度に掛ける割合が0.4になる。
    let alpha = BlendGraphType::Alpha;
    let mixed = BlendGraphType::Normal { ratio: 51 };
    let mixed_color = mix(color, blend_color, 0.2);
    let check = |image: &Image, expected: [f64; 3], what: &str| {
        let actual = image.pixel(2, 3);
        for (actual, expected) in actual.into_iter().zip(expected) {
            let expected = expected.clamp(0.0, 255.0);
            let difference = (f64::from(actual) - expected).abs();
            assert!(difference <= 1.51, "{what}: {actual}, {expected}");
        }
    };
    for param in [255, 100] {
        let opacity = f64::from(param) / 255.0;
        for (blend_type, [r, g, b, a], rate) in [
            (alpha, color.map(f64::from), 0.4),
            (mixed, mixed_color, 1.0),
        ] {
            let source = [r, g, b];
            let all = a / 255.0 * opacity * rate;
            let each = |f: &dyn Fn(f64, f64) -> f64| [0, 1, 2].map(|i| f(source[i], back[i]));
            dx.set_draw_blend_mode(BlendMode::Alpha, param);
            let expected = each(&|s, d| s * all + d * (1.0 - all));
            check(&pixel(blend_type), expected, "Alpha");
            dx.set_draw_blend_mode(BlendMode::Add, param);
            check(&pixel(blend_type), each(&|s, d| s * all + d), "Add");
            dx.set_draw_blend_mode(BlendMode::Sub, param);
            check(&pixel(blend_type), each(&|s, d| d - s * all), "Sub");
            dx.set_draw_blend_mode(BlendMode::InvSrc, param);
            let expected = each(&|s, d| (255.0 - s) * all + d * (1.0 - all));
            check(&pixel(blend_type), expected, "InvSrc");
            // 乗算済みなら、色にも割合と不透明度を掛ける。
            dx.set_draw_blend_mode(BlendMode::PmaAlpha, param);
            let expected = each(&|s, d| s * opacity * rate + d * (1.0 - all));
            check(&pixel(blend_type), expected, "PmaAlpha");
            dx.set_draw_blend_mode(BlendMode::PmaAdd, param);
            let expected = each(&|s, d| s * opacity * rate + d);
            check(&pixel(blend_type), expected, "PmaAdd");
        }
    }
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
    // 輝度と足す色は、合成した後の色に効く。
    dx.set_draw_bright(51, 255, 204);
    dx.set_draw_add_color(20, -10, 0);
    let all = mixed_color[3] / 255.0;
    let bright = [0.2, 1.0, 0.8];
    let expected = [0, 1, 2].map(|i| {
        let source = mixed_color[i] * bright[i] + [20.0, -10.0, 0.0][i];
        source * all + back[i] * (1.0 - all)
    });
    check(&pixel(mixed), expected, "輝度と足す色");
    dx.set_draw_bright(255, 255, 255);
    dx.set_draw_add_color(0, 0, 0);
    // 色を白にする設定では、合成した後の色も白になる。
    dx.set_ignore_draw_graph_color(true);
    let expected = back.map(|back| 255.0 * all + back * (1.0 - all));
    check(
        &pixel(mixed),
        [expected[0], expected[1], expected[2]],
        "色を使わない",
    );
    dx.set_ignore_draw_graph_color(false);
    // アルファテストは、割合を掛けた後の不透明度(60)で決まる。
    for (threshold, drawn) in [(58, true), (62, false)] {
        dx.set_draw_alpha_test(Some((CmpType::Greater, threshold)));
        assert_eq!(pixel(alpha).pixel(2, 3) != BACK, drawn, "{threshold}");
    }
}

#[test]
fn 透過しなくても不透明度の設定が効く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 1, &[[200, 100, 50, 255]]);
    let blend = alpha_graph(&dx, 1, &[[0, 0, 0, 102]]);
    let setting = BlendGraph::new(&blend, BlendGraphType::Alpha);
    for (blend_mode, use_param, opacity) in [
        // `NoBlend`は、`param`を使わない。
        (BlendMode::NoBlend, false, 1.0),
        (BlendMode::NoBlend, true, 0.6),
        (BlendMode::Alpha, false, 0.6),
    ] {
        dx.set_draw_blend_mode(blend_mode, 153);
        dx.set_use_no_blend_mode_param(use_param);
        let image = draw(&dx, || dx.draw_blend_graph(0, 0, &graph, false, &setting));
        assert_blended(&image, |x, y| {
            let color = [200.0, 100.0, 50.0, 255.0];
            (x == 0 && y == 0).then(|| over(color, 0.4 * opacity))
        });
    }
}

#[test]
fn 線形補間ではブレンド画像も補間する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 2, &[[0, 0, 0, 255]; 2]);
    // 分割した範囲の外の、明るい画素が混ざらない。
    let pixels = [[255; 4], [40, 40, 40, 255], [200, 200, 200, 255], [255; 4]];
    let sheet = alpha_graph(&dx, 4, &pixels);
    let blend = dx.derivation_graph(&sheet, Rect::new(1, 0, 3, 1)).unwrap();
    let setting = BlendGraph::new(&blend, BlendGraphType::Normal { ratio: 255 });
    dx.set_blend_graph(Some(&setting)).unwrap();
    dx.set_draw_mode(DrawMode::Bilinear);
    let rect = Rect::new(0, 0, 16, 4);
    let image = draw(&dx, || dx.draw_extend_graph(rect, &graph, false));
    // 画素の中心は、画面の4.0と12.0になる。
    for x in 0..16 {
        let rate = ((f64::from(x) + 0.5 - 4.0) / 8.0).clamp(0.0, 1.0);
        let expected = 40.0 + 160.0 * rate;
        let actual = f64::from(image.pixel(x, 2)[0]);
        assert!(
            (actual - expected).abs() <= 1.0,
            "{x}: {actual}, {expected}"
        );
    }
}

#[test]
fn 続けて描いてもブレンド画像を描き分ける() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 1, &[[0, 0, 0, 255]]);
    let red = opaque_graph(&dx, 1, &[[255, 0, 0, 255]]);
    let green = opaque_graph(&dx, 1, &[[0, 255, 0, 255]]);
    let normal = |graph, ratio| BlendGraph::new(graph, BlendGraphType::Normal { ratio });
    let (all_red, all_green) = (normal(&red, 255), normal(&green, 255));
    let image = draw(&dx, || {
        dx.draw_graph(0, 0, &graph, false)?;
        dx.draw_blend_graph(1, 0, &graph, false, &all_red)?;
        dx.draw_blend_graph(2, 0, &graph, false, &all_green)?;
        dx.draw_blend_graph(3, 0, &graph, false, &normal(&green, 51))?;
        dx.draw_graph(4, 0, &graph, false)?;
        // `draw_blend_graph`は、設定より優先し、設定を変えない。
        dx.set_blend_graph(Some(&all_red))?;
        dx.draw_blend_graph(5, 0, &graph, false, &all_green)?;
        dx.draw_graph(6, 0, &graph, false)?;
        // 図形には影響しない。
        let white = dxrust::get_color(255, 255, 255);
        dx.draw_box(Rect::new(7, 0, 8, 1), white, dxrust::ShapeStyle::Fill)?;
        dx.set_blend_graph(None)?;
        dx.draw_graph(8, 0, &graph, false)
    });
    let black = [0, 0, 0, 255];
    let expected = [
        black,
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 51, 0, 255],
        black,
        [0, 255, 0, 255],
        [255, 0, 0, 255],
        [255; 4],
        black,
    ];
    for (x, expected) in (0..).zip(expected) {
        assert_eq!(image.pixel(x, 0), expected, "{x}");
    }
}

#[test]
fn 設定したブレンド画像は元の値を捨てても残る() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 1, &[[0, 0, 0, 255]]);
    // 描いた画像も、描いてすぐにブレンド画像にできる。
    let blend = dx.make_screen(1, 1, false).unwrap();
    dx.set_draw_screen(&blend).unwrap();
    dx.draw_graph(0, 0, &opaque_graph(&dx, 1, &[[10, 200, 30, 255]]), false)
        .unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    let handles = dx.handle_num(HandleType::Graph);
    let setting = BlendGraph::new(&blend, BlendGraphType::Normal { ratio: 255 });
    dx.set_blend_graph(Some(&setting)).unwrap();
    drop((blend, setting));
    assert_eq!(dx.handle_num(HandleType::Graph), handles);
    let image = draw(&dx, || dx.draw_graph(0, 0, &graph, false));
    assert_eq!(image.pixel(0, 0), [10, 200, 30, 255]);
    dx.set_blend_graph(None).unwrap();
    assert_eq!(dx.handle_num(HandleType::Graph), handles - 1);
    let image = draw(&dx, || dx.draw_graph(0, 0, &graph, false));
    assert_eq!(image.pixel(0, 0), [0, 0, 0, 255]);
}

#[test]
fn 明るさから作ったブレンド画像() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let dir = common::TempDir::new();
    let path = dir.0.join("rule.bmp");
    let grays: Vec<Rgba> = (0..4).map(|i| [i * 80, i * 80, i * 80, 255]).collect();
    dx.save_base_image_to_bmp(
        &path,
        &common::graph::base_image(ColorData::XRGB8, 4, &grays),
    )
    .unwrap();
    let options = GraphOptions {
        blend_graph: true,
        ..Default::default()
    };
    let rule = dx.load_graph_with_options(&path, &options).unwrap();
    let graph = load(&dx, ColorData::XRGB8, 4, &[[200, 100, 50, 255]; 4]);
    let wipe = BlendGraphType::Wipe {
        border: 160,
        range: 1,
    };
    let setting = BlendGraph::new(&rule, wipe);
    let image = draw(&dx, || dx.draw_blend_graph(0, 0, &graph, true, &setting));
    for x in 0..4 {
        let expected = if x >= 2 { [200, 100, 50, 255] } else { BACK };
        assert_eq!(image.pixel(x, 0), expected, "{x}");
    }
}

#[test]
fn 使えないブレンド画像がエラーになる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = target_graph(&dx);
    let options = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let cube = dx.make_graph_with_options(4, 4, &options).unwrap();
    let old = blend_graph(&dx);
    let normal = |graph| BlendGraph::new(graph, BlendGraphType::Normal { ratio: 255 });
    let is_cube_error = |result| {
        matches!(
            result,
            Err(Error::Core(CoreError::InvalidArgument {
                name: "graph",
                ..
            }))
        )
    };
    clear(&dx, BACK);
    assert!(is_cube_error(dx.set_blend_graph(Some(&normal(&cube)))));
    let result = dx.draw_blend_graph(0, 0, &graph, false, &normal(&cube));
    assert!(is_cube_error(result));
    for (x, y) in [(f32::NAN, 0.0), (0.0, f32::INFINITY)] {
        assert!(matches!(
            dx.draw_blend_graph_f(x, y, &graph, false, &normal(&old)),
            Err(Error::Core(CoreError::InvalidArgument { name: "x, y", .. }))
        ));
    }
    common::assert_pixels(&screen(&dx), |_, _| BACK);

    let target = dx.make_screen(8, 8, false).unwrap();
    dx.set_draw_screen(&target).unwrap();
    let in_use = Err(GraphicsError::DrawScreenInUse.into());
    let result = dx.draw_blend_graph(0, 0, &graph, false, &normal(&target));
    assert_eq!(result, in_use);
    dx.set_blend_graph(Some(&normal(&target))).unwrap();
    assert_eq!(dx.draw_graph(0, 0, &graph, false), in_use);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.draw_graph(0, 0, &graph, false).unwrap();
    drop(dx);

    let dx = builder().init().unwrap();
    let graph = target_graph(&dx);
    let mismatch = Err(Error::HandleOwnerMismatch);
    assert_eq!(dx.set_blend_graph(Some(&normal(&old))), mismatch);
    let result = dx.draw_blend_graph(0, 0, &graph, false, &normal(&old));
    assert_eq!(result, mismatch);
    drop(dx);

    let dx = builder().not_draw(true).init().unwrap();
    let disabled = Err(GraphicsError::Disabled.into());
    assert_eq!(dx.set_blend_graph(None), disabled);
}

#[test]
fn 透過色だけの画像にもブレンド画像のアルファが混ざる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    // `make_graph`の画像は、透過色だけで透過する。
    let graph = dx.make_graph(1, 1).unwrap();
    dx.fill_graph(&graph, common::graph::color([200, 100, 50, 255]))
        .unwrap();
    let blend = alpha_graph(&dx, 1, &[[100, 50, 200, 102]]);
    let setting = BlendGraph::new(&blend, BlendGraphType::Normal { ratio: 255 });
    let image = draw(&dx, || dx.draw_blend_graph(0, 0, &graph, true, &setting));
    assert_blended(&image, |x, y| {
        (x == 0 && y == 0).then(|| over([100.0, 50.0, 200.0, 102.0], 0.4))
    });
}

#[test]
fn アルファを使わない混ぜ方でも境界の外を描かない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 1, &[[100, 50, 20, 255]]);
    let blend = alpha_graph(&dx, 1, &[[0, 0, 0, 50]]);
    let wipe = |border| BlendGraph::new(&blend, BlendGraphType::Wipe { border, range: 1 });
    for blend_mode in [
        BlendMode::Mul,
        BlendMode::InvDestColor,
        BlendMode::SrcColor,
        BlendMode::HalfAdd,
    ] {
        dx.set_draw_blend_mode(blend_mode, 255);
        for (border, drawn) in [(50, true), (51, false)] {
            let image = draw(&dx, || {
                dx.draw_blend_graph(0, 0, &graph, true, &wipe(border))
            });
            assert_eq!(image.pixel(0, 0) != BACK, drawn, "{blend_mode:?}, {border}");
        }
    }
}

#[test]
fn 乗算済みアルファでは足す色にも割合が掛かる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = alpha_graph(&dx, 1, &[[100, 40, 120, 150]]);
    let blend = alpha_graph(&dx, 1, &[[0, 0, 0, 102]]);
    dx.set_draw_blend_mode(BlendMode::PmaAlpha, 255);
    dx.set_draw_add_color(60, 80, 100);
    let setting = BlendGraph::new(&blend, BlendGraphType::Alpha);
    let actual = draw(&dx, || dx.draw_blend_graph(0, 0, &graph, true, &setting)).pixel(0, 0);
    let alpha = 150.0 / 255.0;
    for (i, (color, add)) in [(100.0, 60.0), (40.0, 80.0), (120.0, 100.0)]
        .into_iter()
        .enumerate()
    {
        // 足す色には、画像のアルファと、描く割合の0.4を1回ずつ掛ける。
        let source = (color + add * alpha) * 0.4;
        let expected = source + f64::from(BACK[i]) * (1.0 - alpha * 0.4);
        let difference = (f64::from(actual[i]) - expected).abs();
        assert!(difference <= 1.51, "{actual:?}, {expected}");
    }
}
