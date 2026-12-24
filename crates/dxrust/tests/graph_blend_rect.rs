//! 2つの画像の合成の、位置、拡大率、書き込み先、異常の試験。色の計算は`graph_blend.rs`で試験する。
//!
//! 期待値は、原典の`DxGraphicsFilter.cpp`の範囲の計算と、`DxGraphicsFilterD3D11.cpp`から決めた。原典と意図的に
//! 変えた点は、`docs/differences.md`の説明から決めた。

#![cfg(windows)]

mod common;

use common::{
    assert_pixels,
    graph::{Rgba, base_image, clear, color, screen},
};
use dxrust::{
    ChannelFormat,
    ChannelType,
    ColorData,
    CompressedFormat,
    CoreError,
    DrawScreen,
    Dx,
    Error,
    Graph,
    GraphBlend,
    GraphBlendScalingFilterMode,
    GraphFilterBltBlendMode,
    GraphOptions,
    GraphSurface,
    GraphicsError,
    ImageError,
    Rect,
    RgbaSelect,
    ScreenOptions,
    TextureFormat,
    TextureImage,
    testing::read_back_graph_surface,
};

/// 元の画像の赤と青、ブレンド画像の緑とアルファを使う。どちらの画像のどの画素を読んだかが分かる。
const PICK: GraphBlend = GraphBlend::RgbaSelectMix {
    r: RgbaSelect::SrcR,
    g: RgbaSelect::BlendG,
    b: RgbaSelect::SrcB,
    a: RgbaSelect::BlendA,
    premul_alpha: false,
};
/// ブレンド画像の画素をそのまま使う。
const COPY: GraphBlend = GraphBlend::RgbaSelectMix {
    r: RgbaSelect::BlendR,
    g: RgbaSelect::BlendG,
    b: RgbaSelect::BlendB,
    a: RgbaSelect::BlendA,
    premul_alpha: false,
};
const BACK: Rgba = [9, 80, 7, 60];

/// 画素ごとに違う色。
fn pattern(x: u32, y: u32) -> Rgba {
    [
        (x * 21 + y * 3 + 10) as u8,
        (y * 23 + x * 5 + 20) as u8,
        (x * 7 + y * 11 + 5) as u8,
        (x * 13 + y * 17 + 40) as u8,
    ]
}

/// ブレンド画像の、画素ごとに違う色。
fn blend_pattern(x: u32, y: u32) -> Rgba {
    [
        (250 - x * 19 - y * 2) as u8,
        (240 - y * 15 - x * 7) as u8,
        (x * 9 + y * 13 + 3) as u8,
        (230 - x * 11 - y * 9) as u8,
    ]
}

fn pick([r, _, b, _]: Rgba, [_, g, _, a]: Rgba) -> Rgba {
    [r, g, b, a]
}

fn graph_of(dx: &Dx, width: u32, height: u32, pixel: impl Fn(u32, u32) -> Rgba) -> Graph {
    let pixels: Vec<_> = (0..width * height)
        .map(|i| pixel(i % width, i / width))
        .collect();
    let image = base_image(ColorData::ARGB8, width, &pixels);
    dx.create_graph(&image, &GraphOptions::default()).unwrap()
}

/// 描画先にできる画像。
fn screen_of(dx: &Dx, width: u32, height: u32, pixel: impl Fn(u32, u32) -> Rgba) -> Graph {
    let graph = dx.make_screen(width, height, true).unwrap();
    let rect = Rect::new(0, 0, width as i32, height as i32);
    dx.blt_draw_valid_graph(&graph_of(dx, width, height, pixel), rect, 0, 0, &graph)
        .unwrap();
    graph
}

fn pixels(dx: &Dx, graph: &Graph) -> Vec<Rgba> {
    let image = read_back_graph_surface(dx, graph, 0, 0).unwrap();
    let (width, height) = (image.width() as i32, image.height() as i32);
    (0..width * height)
        .map(|i| common::graph::rgba(image.get_pixel(i % width, i / width).unwrap()))
        .collect()
}

/// テクスチャの全体を`expected`と比べる。
#[track_caller]
fn assert_texture(dx: &Dx, graph: &Graph, expected: impl Fn(u32, u32) -> Rgba) {
    let (width, height) = dx.graph_texture_size(graph).unwrap();
    let pixels = pixels(dx, graph);
    assert_eq!(pixels.len() as u32, width * height);
    for (i, pixel) in (0..).zip(pixels) {
        let (x, y) = (i % width, i / width);
        assert_eq!(pixel, expected(x, y), "画素({x}, {y})");
    }
}

fn inside(rect: Rect, x: u32, y: u32) -> bool {
    rect.contains_point((x as i32, y as i32))
}

#[track_caller]
fn assert_invalid(result: Result<(), Error>, expected: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, expected),
        result => panic!("引数のエラーにならない: {result:?}"),
    }
}

fn image_error(error: ImageError) -> Result<(), Error> {
    Err(Error::Core(CoreError::Image(error)))
}

fn init(width: u32, height: u32) -> Dx {
    common::builder().graph_mode(width, height).init().unwrap()
}

/// 端の画素に収めた座標。
fn clamped(position: f64, size: u32) -> f64 {
    position.clamp(0.5, f64::from(size) - 0.5)
}

/// `position`に最も近い画素。
fn nearest([x, y]: [f64; 2], (width, height): (u32, u32), pixel: fn(u32, u32) -> Rgba) -> Rgba {
    pixel(clamped(x, width) as u32, clamped(y, height) as u32)
}

/// `position`の周りの4画素を、線形に補間した値。
fn bilinear(
    [x, y]: [f64; 2],
    (width, height): (u32, u32),
    pixel: impl Fn(u32, u32) -> Rgba,
) -> [f64; 4] {
    let (x, y) = (clamped(x, width) - 0.5, clamped(y, height) - 0.5);
    let mut total = [0.0; 4];
    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let (left, top) = (x as u32 + dx, y as u32 + dy);
        let weight = (1.0 - (x - f64::from(left)).abs()) * (1.0 - (y - f64::from(top)).abs());
        let color = pixel(left.min(width - 1), top.min(height - 1));
        for (total, value) in total.iter_mut().zip(color) {
            *total += weight * f64::from(value);
        }
    }
    total
}

#[test]
fn 位置を指定して合成する() {
    let _lock = common::lock();
    let dx = init(8, 6);
    let source = graph_of(&dx, 6, 5, pattern);
    let blend = graph_of(&dx, 7, 8, blend_pattern);
    // 元の範囲、ブレンド画像の位置、書き込む位置、実際に書き込む範囲。
    for (rect, (blend_x, blend_y), (x, y), written) in [
        (Rect::new(1, 2, 4, 5), (3, 1), (2, 1), Rect::new(2, 1, 5, 4)),
        // 元の画像からはみ出す。
        (
            Rect::new(-1, -2, 9, 9),
            (1, 0),
            (1, 1),
            Rect::new(2, 3, 8, 6),
        ),
        // 書き込み先からはみ出す。
        (
            Rect::new(0, 0, 6, 5),
            (0, 2),
            (-2, -3),
            Rect::new(0, 0, 4, 2),
        ),
        (Rect::new(0, 0, 6, 5), (1, 3), (5, 4), Rect::new(5, 4, 8, 6)),
        // ブレンド画像からはみ出す部分では、端の画素を使う。
        (
            Rect::new(0, 0, 6, 5),
            (-2, -3),
            (1, 0),
            Rect::new(1, 0, 7, 5),
        ),
        (Rect::new(0, 0, 6, 5), (4, 6), (0, 1), Rect::new(0, 1, 6, 6)),
        (
            Rect::new(0, 0, 6, 5),
            (50, -50),
            (0, 0),
            Rect::new(0, 0, 6, 5),
        ),
        // 残る部分がない。
        (Rect::new(6, 0, 9, 5), (0, 0), (0, 0), Rect::default()),
        (Rect::new(0, 0, 6, 5), (0, 0), (0, 6), Rect::default()),
    ] {
        let expected = |px: u32, py: u32| {
            if !inside(written, px, py) {
                return BACK;
            }
            // 範囲の左上からの位置。
            let (offset_x, offset_y) = (px as i32 - x, py as i32 - y);
            let source = pattern((rect.left + offset_x) as u32, (rect.top + offset_y) as u32);
            let blend = blend_pattern(
                (blend_x + offset_x).clamp(0, 6) as u32,
                (blend_y + offset_y).clamp(0, 7) as u32,
            );
            pick(source, blend)
        };
        let blt = |dest: DrawScreen| {
            dx.graph_blend_rect_blt(
                &source, rect, &blend, blend_x, blend_y, dest, x, y, 255, PICK,
            )
            .unwrap();
        };
        // 大きさが同じ範囲を指定しても、同じ結果になる。
        let blend_rect = Rect::new(
            blend_x,
            blend_y,
            blend_x + rect.width() as i32,
            blend_y + rect.height() as i32,
        );
        for dest in [
            screen_of(&dx, 8, 6, |_, _| BACK),
            graph_of(&dx, 8, 6, |_, _| BACK),
        ] {
            blt((&dest).into());
            assert_texture(&dx, &dest, expected);
            dx.fill_graph(&dest, color(BACK)).unwrap();
            dx.graph_blend_rect_blt2(&source, rect, &blend, blend_rect, &dest, x, y, 255, PICK)
                .unwrap();
            assert_texture(&dx, &dest, expected);
        }
        for dest in [DrawScreen::Back, DrawScreen::Front] {
            clear(&dx, BACK);
            blt(dest);
            assert_pixels(&screen(&dx), expected);
        }
    }
    assert_texture(&dx, &source, pattern);
    assert_texture(&dx, &blend, blend_pattern);
}

/// 拡大率、反転、はみ出す範囲の組。元の範囲、ブレンド画像の範囲、書き込む位置、実際に書き込む範囲。
///
/// 元の画像は12×10画素、ブレンド画像は9×8画素、書き込み先は14×11画素。
/// 最も近い画素が決まるように、書き込む画素の中心が、ブレンド画像の画素の境界に当たらない組にする。
fn scaled_cases() -> [(Rect, Rect, (i32, i32), Rect); 13] {
    [
        // 横に4倍、縦に2倍の拡大。
        (
            Rect::new(0, 0, 12, 10),
            Rect::new(1, 2, 4, 7),
            (0, 0),
            Rect::new(0, 0, 12, 10),
        ),
        // 縦だけの拡大。
        (
            Rect::new(1, 2, 9, 10),
            Rect::new(1, 0, 9, 4),
            (3, 1),
            Rect::new(3, 1, 11, 9),
        ),
        // 横だけの拡大。
        (
            Rect::new(0, 0, 8, 6),
            Rect::new(1, 1, 5, 7),
            (2, 3),
            Rect::new(2, 3, 10, 9),
        ),
        // 等倍の反転。
        (
            Rect::new(0, 0, 6, 5),
            Rect::new(7, 1, 1, 6),
            (1, 1),
            Rect::new(1, 1, 7, 6),
        ),
        (
            Rect::new(0, 0, 6, 5),
            Rect::new(1, 6, 7, 1),
            (1, 1),
            Rect::new(1, 1, 7, 6),
        ),
        (
            Rect::new(0, 0, 6, 5),
            Rect::new(7, 6, 1, 1),
            (1, 1),
            Rect::new(1, 1, 7, 6),
        ),
        // 3分の1への縮小。
        (
            Rect::new(2, 3, 5, 5),
            Rect::new(0, 1, 9, 7),
            (4, 4),
            Rect::new(4, 4, 7, 6),
        ),
        // 左右と上下の反転。
        (
            Rect::new(0, 0, 8, 10),
            Rect::new(6, 1, 2, 6),
            (1, 1),
            Rect::new(1, 1, 9, 11),
        ),
        (
            Rect::new(0, 0, 8, 10),
            Rect::new(2, 6, 6, 1),
            (1, 1),
            Rect::new(1, 1, 9, 11),
        ),
        // 元の画像からはみ出す。残る部分の、ブレンド画像の位置は変わらない。
        (
            Rect::new(-3, -5, 17, 15),
            Rect::new(0, 0, 5, 5),
            (0, 0),
            Rect::new(3, 5, 14, 11),
        ),
        // 書き込み先からはみ出す。
        (
            Rect::new(0, 0, 12, 10),
            Rect::new(2, 1, 8, 6),
            (-5, -3),
            Rect::new(0, 0, 7, 7),
        ),
        (
            Rect::new(0, 0, 12, 10),
            Rect::new(2, 1, 8, 6),
            (9, 6),
            Rect::new(9, 6, 14, 11),
        ),
        // ブレンド画像からはみ出す。
        (
            Rect::new(0, 0, 12, 10),
            Rect::new(-2, 5, 1, 10),
            (0, 0),
            Rect::new(0, 0, 12, 10),
        ),
    ]
}

/// 書き込み先の画素の中心に重なる、ブレンド画像の中の位置。
fn blend_position(rect: Rect, blend_rect: Rect, (x, y): (i32, i32), px: u32, py: u32) -> [f64; 2] {
    let axis = |pixel: u32, position: i32, size: u32, start: i32, end: i32| {
        let rate = (f64::from(pixel) + 0.5 - f64::from(position)) / f64::from(size);
        f64::from(start) + rate * f64::from(end - start)
    };
    [
        axis(px, x, rect.width(), blend_rect.left, blend_rect.right),
        axis(py, y, rect.height(), blend_rect.top, blend_rect.bottom),
    ]
}

/// 補間した結果との差の上限。
///
/// Direct3D 11の仕様では、補間の重みの精度は8ビット以上。試験の画像の隣り合う画素の差は、横と縦のどちらも23までなので、
/// 重みの誤差による差は、2方向の合計で46/256。8ビットへの変換の誤差は0.6まで。
const BILINEAR_TOLERANCE: f64 = 0.6 + 46.0 / 256.0;

#[test]
fn 拡大率と反転を指定して合成する() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let source = graph_of(&dx, 12, 10, pattern);
    let blend = graph_of(&dx, 9, 8, blend_pattern);
    for (rect, blend_rect, (x, y), written) in scaled_cases() {
        for mode in [
            GraphBlendScalingFilterMode::Nearest,
            GraphBlendScalingFilterMode::Bilinear,
        ] {
            dx.set_graph_blend_scaling_filter_mode(mode);
            for dest in [
                screen_of(&dx, 14, 11, |_, _| BACK),
                graph_of(&dx, 14, 11, |_, _| BACK),
            ] {
                dx.graph_blend_rect_blt2(&source, rect, &blend, blend_rect, &dest, x, y, 255, PICK)
                    .unwrap();
                for (i, actual) in (0..).zip(pixels(&dx, &dest)) {
                    let (px, py) = (i % 14, i / 14);
                    if !inside(written, px, py) {
                        assert_eq!(actual, BACK, "({px}, {py})");
                        continue;
                    }
                    let source = pattern(
                        (px as i32 - x + rect.left) as u32,
                        (py as i32 - y + rect.top) as u32,
                    );
                    // 元の画像は、補間せずに使う。
                    assert_eq!([actual[0], actual[2]], [source[0], source[2]]);
                    let position = blend_position(rect, blend_rect, (x, y), px, py);
                    let label = format!("{rect:?} {blend_rect:?} {mode:?} ({px}, {py})");
                    if mode == GraphBlendScalingFilterMode::Nearest {
                        let expected = nearest(position, (9, 8), blend_pattern);
                        assert_eq!(
                            [actual[1], actual[3]],
                            [expected[1], expected[3]],
                            "{label}"
                        );
                    } else {
                        let expected = bilinear(position, (9, 8), blend_pattern);
                        for i in [1, 3] {
                            let error = (f64::from(actual[i]) - expected[i]).abs();
                            assert!(
                                error <= BILINEAR_TOLERANCE,
                                "{label}: {actual:?} {expected:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

/// 読む位置がいつも画素の境界に当たっても、どこでも同じ側の画素を使う。
#[test]
fn 最も近い画素で半分に縮小しても間隔が揃う() {
    let _lock = common::lock();
    let dx = init(4, 4);
    dx.set_graph_blend_scaling_filter_mode(GraphBlendScalingFilterMode::Nearest);
    let position = |x: u32, y: u32| [x as u8, y as u8, 7, 255];
    for (width, height) in [(50, 5), (100, 33), (7, 120)] {
        let source = graph_of(&dx, width, height, |_, _| BACK);
        let blend = graph_of(&dx, width * 2, height * 2, position);
        let dest = screen_of(&dx, width, height, |_, _| BACK);
        dx.graph_blend_blt(&source, &blend, &dest, 255, COPY)
            .unwrap();
        assert_texture(&dx, &dest, |x, y| position(x * 2 + 1, y * 2 + 1));
        // 左上を切り取っても、残る部分は変わらない。
        let (w, h) = (width as i32, height as i32);
        dx.graph_blend_rect_blt2(
            &source,
            Rect::new(-3, -2, w - 3, h - 2),
            &blend,
            Rect::new(-6, -4, w * 2 - 6, h * 2 - 4),
            &dest,
            -3,
            -2,
            255,
            COPY,
        )
        .unwrap();
        assert_texture(&dx, &dest, |x, y| position(x * 2 + 1, y * 2 + 1));
        // 反転しても、ブレンド画像の中で右か下の画素を使う。
        dx.graph_blend_rect_blt2(
            &source,
            Rect::new(0, 0, w, h),
            &blend,
            Rect::new(w * 2, h * 2, 0, 0),
            &dest,
            0,
            0,
            255,
            COPY,
        )
        .unwrap();
        assert_texture(&dx, &dest, |x, y| {
            position((width - x) * 2 - 1, (height - y) * 2 - 1)
        });
    }
}

/// 境界に当たらない画素が、隣の画素を選ばない。
#[test]
fn 最も近い画素で大きく拡大しても間隔が揃う() {
    let _lock = common::lock();
    let dx = init(4, 4);
    dx.set_graph_blend_scaling_filter_mode(GraphBlendScalingFilterMode::Nearest);
    for scale in [60, 64, 160, 640] {
        let position = |x: u32, y: u32| [(x * 60) as u8, (y * 60) as u8, 7, 255];
        for (width, height) in [(4, 1), (1, 4)] {
            let (w, h) = if width > height {
                (width * scale, 2)
            } else {
                (2, height * scale)
            };
            let source = graph_of(&dx, w, h, |_, _| BACK);
            let blend = graph_of(&dx, width, height, position);
            let dest = screen_of(&dx, w, h, |_, _| BACK);
            dx.graph_blend_blt(&source, &blend, &dest, 255, COPY)
                .unwrap();
            assert_texture(&dx, &dest, |x, y| position(x * width / w, y * height / h));
        }
    }
    // もう一方の軸を縮小しても同じ。
    let position = |x: u32, y: u32| [(x * 60) as u8, (y * 60) as u8, 7, 255];
    for (width, height, w, h) in [(4, 3, 2560, 1), (3, 4, 1, 2560)] {
        let source = graph_of(&dx, w, h, |_, _| BACK);
        let blend = graph_of(&dx, width, height, position);
        let dest = screen_of(&dx, w, h, |_, _| BACK);
        dx.graph_blend_blt(&source, &blend, &dest, 255, COPY)
            .unwrap();
        let read = |i: u32, from: u32, to: u32| (2 * i + 1) * from / (2 * to);
        assert_texture(&dx, &dest, |x, y| {
            position(read(x, width, w), read(y, height, h))
        });
    }
}

/// 細長い画像や、大きなテクスチャの小さな範囲でも、同じ位置の画素を使う。
#[test]
fn 等倍なら画像の形によらず同じ位置の画素を使う() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let position = |x: u32, y: u32| [x as u8, y as u8, 7, 255];
    for mode in [
        GraphBlendScalingFilterMode::Nearest,
        GraphBlendScalingFilterMode::Bilinear,
    ] {
        dx.set_graph_blend_scaling_filter_mode(mode);
        for (width, height) in [(200, 1), (1, 200)] {
            let source = graph_of(&dx, width, height, |_, _| BACK);
            let blend = graph_of(&dx, width, height, position);
            let dest = screen_of(&dx, width, height, |_, _| BACK);
            dx.graph_blend_blt(&source, &blend, &dest, 255, COPY)
                .unwrap();
            assert_texture(&dx, &dest, position);
        }
        let sheet = graph_of(&dx, 200, 200, position);
        let part = dx
            .derivation_graph(&sheet, Rect::new(20, 30, 22, 32))
            .unwrap();
        let source = graph_of(&dx, 2, 2, |_, _| BACK);
        let dest = screen_of(&dx, 2, 2, |_, _| BACK);
        dx.graph_blend_blt(&source, &part, &dest, 255, COPY)
            .unwrap();
        assert_texture(&dx, &dest, |x, y| position(x + 20, y + 30));
    }
}

/// 補間するときは、読む位置をずらさない。
#[test]
fn 補間して拡大した値が左右と上下で対称になる() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let gray = |value: u8| [value, value, value, 255];
    for (width, height) in [(2, 1), (1, 2)] {
        let (w, h) = (width * width * width, height * height * height);
        let source = graph_of(&dx, w, h, |_, _| BACK);
        let blend = graph_of(&dx, width, height, |x, y| gray((x + y) as u8 * 255));
        let dest = screen_of(&dx, w, h, |_, _| BACK);
        dx.graph_blend_blt(&source, &blend, &dest, 255, COPY)
            .unwrap();
        for (i, [actual, ..]) in (0..).zip(pixels(&dx, &dest)) {
            let position = (f64::from(i) + 0.5) / 4.0 - 0.5;
            let expected = position.clamp(0.0, 1.0) * 255.0;
            // 8ビットへの変換の誤差0.6と、補間の割合の精度1/256。
            assert!(
                (f64::from(actual) - expected).abs() <= 0.6 + 255.0 / 256.0,
                "{width}×{height}の{i}番目: {actual}、期待値 {expected}"
            );
        }
    }
}

#[test]
fn 範囲を指定しても影響度を使う() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let source = graph_of(&dx, 1, 1, |_, _| [200, 100, 50, 255]);
    let blend = graph_of(&dx, 1, 1, |_, _| [0, 200, 250, 255]);
    let rect = Rect::new(0, 0, 1, 1);
    let normal = GraphBlend::Normal {
        premul_alpha: false,
    };
    // 影響度は51/255で、0.2。
    let expected = [160, 120, 90, 255];
    let dest = screen_of(&dx, 1, 1, |_, _| BACK);
    dx.graph_blend_rect_blt(&source, rect, &blend, 0, 0, &dest, 0, 0, 51, normal)
        .unwrap();
    assert_texture(&dx, &dest, |_, _| expected);
    let dest = screen_of(&dx, 1, 1, |_, _| BACK);
    dx.graph_blend_rect_blt2(&source, rect, &blend, rect, &dest, 0, 0, 51, normal)
        .unwrap();
    assert_texture(&dx, &dest, |_, _| expected);
}

#[test]
fn 範囲を指定しなければブレンド画像の全体を重ねる() {
    let _lock = common::lock();
    let dx = init(6, 5);
    // 既定では補間する。
    assert_eq!(
        dx.graph_blend_scaling_filter_mode(),
        GraphBlendScalingFilterMode::Bilinear
    );
    let blend = graph_of(&dx, 4, 2, blend_pattern);
    let all = Rect::new(0, 0, 8, 6);
    let blend_all = Rect::new(0, 0, 4, 2);
    let position = |x, y| blend_position(all, blend_all, (0, 0), x, y);
    for mode in [
        GraphBlendScalingFilterMode::Bilinear,
        GraphBlendScalingFilterMode::Nearest,
    ] {
        dx.set_graph_blend_scaling_filter_mode(mode);
        assert_eq!(dx.graph_blend_scaling_filter_mode(), mode);
        let assert_blended = |actual: Rgba, x: u32, y: u32| {
            let expected = match mode {
                GraphBlendScalingFilterMode::Nearest => {
                    nearest(position(x, y), (4, 2), blend_pattern).map(f64::from)
                }
                GraphBlendScalingFilterMode::Bilinear => {
                    bilinear(position(x, y), (4, 2), blend_pattern)
                }
            };
            let source = pattern(x, y).map(f64::from);
            let expected = [source[0], expected[1], source[2], expected[3]];
            for (actual, expected) in actual.into_iter().zip(expected) {
                let error = (f64::from(actual) - expected).abs();
                assert!(
                    error <= BILINEAR_TOLERANCE,
                    "{mode:?} ({x}, {y}): {actual} {expected}"
                );
            }
        };
        let source = graph_of(&dx, 8, 6, pattern);
        // 書き込み先が小さくても、重なる位置は変わらない。
        clear(&dx, BACK);
        dx.graph_blend_blt(&source, &blend, DrawScreen::Back, 255, PICK)
            .unwrap();
        let actual = screen(&dx);
        for y in 0..5 {
            for x in 0..6 {
                assert_blended(actual.pixel(x, y), x, y);
            }
        }
        dx.graph_blend(&source, &blend, 255, PICK).unwrap();
        for (i, actual) in (0..).zip(pixels(&dx, &source)) {
            assert_blended(actual, i % 8, i / 8);
        }
    }
}

#[test]
fn テクスチャの一部を使う画像では範囲の内側だけを使う() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let source_texture = graph_of(&dx, 9, 9, pattern);
    let source = dx
        .derivation_graph(&source_texture, Rect::new(2, 1, 8, 7))
        .unwrap();
    // 範囲の外側の色が混ざれば分かるようにする。
    let area = Rect::new(3, 2, 6, 5);
    let texture = graph_of(&dx, 10, 7, |x, y| {
        if inside(area, x, y) {
            blend_pattern(x, y)
        } else if (x + y) % 2 == 0 {
            [0; 4]
        } else {
            [255; 4]
        }
    });
    let blend = dx.derivation_graph(&texture, area).unwrap();
    let blend_color = |x, y| blend_pattern(x + 3, y + 2);
    // 書き込み先も、テクスチャの一部。
    for dest_texture in [
        graph_of(&dx, 11, 10, |_, _| BACK),
        screen_of(&dx, 11, 10, |_, _| BACK),
    ] {
        let dest_area = Rect::new(4, 3, 11, 10);
        let dest = dx.derivation_graph(&dest_texture, dest_area).unwrap();

        // 等倍。
        let rect = Rect::new(0, 0, 6, 6);
        dx.graph_blend_rect_blt(&source, rect, &blend, -1, -2, &dest, 1, 1, 255, PICK)
            .unwrap();
        assert_texture(&dx, &dest_texture, |x, y| {
            if !inside(Rect::new(5, 4, 11, 10), x, y) {
                return BACK;
            }
            let (x, y) = (x - 5, y - 4);
            let axis = |position: u32, offset: i32| (position as i32 + offset).clamp(0, 2) as u32;
            pick(pattern(x + 2, y + 1), blend_color(axis(x, -1), axis(y, -2)))
        });

        // 2倍の拡大と、反転した2倍の拡大。
        let whole = Rect::new(0, 0, 3, 3);
        for blend_rect in [None, Some(whole), Some(Rect::new(3, 3, 0, 0))] {
            match blend_rect {
                None => dx.graph_blend_blt(&source, &blend, &dest, 255, PICK),
                Some(blend_rect) => dx.graph_blend_rect_blt2(
                    &source, rect, &blend, blend_rect, &dest, 0, 0, 255, PICK,
                ),
            }
            .unwrap();
            let actual = pixels(&dx, &dest_texture);
            for y in 0..6 {
                for x in 0..6 {
                    let actual = actual[((y + 3) * 11 + x + 4) as usize];
                    let blend_rect = blend_rect.unwrap_or(whole);
                    let position = blend_position(rect, blend_rect, (0, 0), x, y);
                    let blended = bilinear(position, (3, 3), blend_color);
                    let source = pattern(x + 2, y + 1).map(f64::from);
                    let expected = [source[0], blended[1], source[2], blended[3]];
                    for (actual, expected) in actual.into_iter().zip(expected) {
                        let error = (f64::from(actual) - expected).abs();
                        assert!(
                            error <= BILINEAR_TOLERANCE,
                            "{blend_rect:?} ({x}, {y}): {actual} {expected}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn 同じ画像を何度も渡せる() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let multiply = |[r, g, b, a]: Rgba| {
        let square = |value: u8| f64::from(value) * f64::from(value) / 255.0;
        [square(r), square(g), square(b), f64::from(a)]
    };
    let opaque = |x, y| {
        let [r, g, b, _] = pattern(x, y);
        [r, g, b, 255]
    };
    let blend = GraphBlend::Multiple {
        premul_alpha: false,
    };
    // 描画先にできない画像と、できる画像。
    type Maker = fn(&Dx, fn(u32, u32) -> Rgba) -> Graph;
    let makers: [Maker; 2] = [
        |dx, pixel| graph_of(dx, 5, 4, pixel),
        |dx, pixel| screen_of(dx, 5, 4, pixel),
    ];
    for make in makers {
        // 自分自身を掛ける。
        let graph = make(&dx, opaque);
        dx.graph_blend(&graph, &graph, 255, blend).unwrap();
        for (i, actual) in (0..).zip(pixels(&dx, &graph)) {
            for (actual, expected) in actual.into_iter().zip(multiply(opaque(i % 5, i / 5))) {
                // 実数から8ビットへの変換の誤差と、計算の誤差。
                assert!((f64::from(actual) - expected).abs() <= 0.61);
            }
        }
        // ブレンド画像に書き込む。書き込む前の色を読む。
        let source = make(&dx, pattern);
        let blend_graph = make(&dx, blend_pattern);
        dx.graph_blend_blt(&source, &blend_graph, &blend_graph, 255, PICK)
            .unwrap();
        let expected = |x, y| pick(pattern(x, y), blend_pattern(x, y));
        assert_texture(&dx, &blend_graph, expected);
        // 位置をずらして、自分自身の画素を読む。
        let graph = make(&dx, pattern);
        let rect = Rect::new(0, 0, 3, 3);
        dx.graph_blend_rect_blt(&graph, rect, &graph, 2, 1, &graph, 1, 1, 255, PICK)
            .unwrap();
        assert_texture(&dx, &graph, |x, y| {
            if inside(Rect::new(1, 1, 4, 4), x, y) {
                pick(pattern(x - 1, y - 1), pattern(x + 1, y))
            } else {
                pattern(x, y)
            }
        });
    }
}

#[test]
fn 書き込み先と混ぜる() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let source = graph_of(&dx, 4, 4, pattern);
    // 不透明な画素と、透明な画素。
    let half = |x: u32, y: u32| {
        let [r, g, b, _] = blend_pattern(x, y);
        [r, g, b, if (x + y).is_multiple_of(2) { 0 } else { 255 }]
    };
    let blend = graph_of(&dx, 4, 4, half);
    dx.set_graph_filter_blt_blend_mode(GraphFilterBltBlendMode::Alpha);
    let expected = |x, y| {
        let [r, g, b, a] = pick(pattern(x, y), half(x, y));
        if a == 0 { BACK } else { [r, g, b, a] }
    };
    for dest in [
        screen_of(&dx, 4, 4, |_, _| BACK),
        graph_of(&dx, 4, 4, |_, _| BACK),
    ] {
        dx.graph_blend_blt(&source, &blend, &dest, 255, PICK)
            .unwrap();
        assert_texture(&dx, &dest, expected);
    }
    clear(&dx, BACK);
    dx.graph_blend_blt(&source, &blend, DrawScreen::Back, 255, PICK)
        .unwrap();
    assert_pixels(&screen(&dx), expected);
    // 書き込み先がブレンド画像なら、混ぜる。
    let dest = screen_of(&dx, 4, 4, half);
    dx.graph_blend_blt(&source, &dest, &dest, 255, PICK)
        .unwrap();
    assert_texture(&dx, &dest, |x, y| {
        let before = half(x, y);
        if before[3] == 0 {
            before
        } else {
            pick(pattern(x, y), before)
        }
    });
    // 元の画像に書き込むときは、混ぜずに置き換える。
    dx.graph_blend(&source, &blend, 255, PICK).unwrap();
    assert_texture(&dx, &source, |x, y| pick(pattern(x, y), half(x, y)));
}

#[test]
fn 現在の描画先を合成に使う() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let opaque = |x, y| {
        let [r, g, b, _] = blend_pattern(x, y);
        [r, g, b, 255]
    };
    let picture = graph_of(&dx, 4, 4, opaque);
    let source = graph_of(&dx, 4, 4, pattern);
    let current = screen_of(&dx, 4, 4, |_, _| BACK);
    let dest = screen_of(&dx, 4, 4, |_, _| BACK);
    dx.set_draw_screen(&current).unwrap();
    // まだ描いていない内容も読む。描画の設定は使わない。
    dx.draw_graph(0, 0, &picture, false).unwrap();
    dx.set_draw_area(Rect::new(1, 1, 2, 2));
    dx.set_draw_bright(1, 2, 3);
    dx.graph_blend_blt(&source, &current, &dest, 255, PICK)
        .unwrap();
    assert_texture(&dx, &dest, |x, y| pick(pattern(x, y), opaque(x, y)));
    // 描画先に書き込む。
    dx.graph_blend_blt(&source, &picture, &current, 255, COPY)
        .unwrap();
    assert_texture(&dx, &current, opaque);
    assert_eq!(dx.draw_area(), Rect::new(1, 1, 2, 2));
}

/// 1番大きいものと、それより小さいものの色が違うミップマップの画像。
fn mip_mapped(dx: &Dx, first: fn(u32, u32) -> Rgba) -> Graph {
    let format = ColorData::from(ChannelFormat::new(4, ChannelType::U8).unwrap()).into();
    let mut data: Vec<u8> = (0..64).flat_map(|i| first(i % 8, i / 8)).collect();
    for (size, value) in [(4, 100), (2, 150), (1, 200)] {
        data.extend(vec![value; size * size * 4]);
    }
    let image = TextureImage::new(format, 8, 8, 4, false, data).unwrap();
    dx.create_graph(&image, &GraphOptions::default()).unwrap()
}

/// 場所によって、大きさの違うミップマップが混ざらない。
#[test]
fn 割り切れない縮小でも画像の全体で同じミップマップを使う() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let mip_map = mip_mapped(&dx, |_, _| [10; 4]);
    // 最も近いミップマップの値。縮小の割合の2を底とする対数を、四捨五入した番号のもの。
    for (width, height, nearest) in [
        (7, 7, 10),
        (7, 9, 10),
        (5, 5, 100),
        (5, 8, 100),
        (8, 5, 100),
        (5, 16, 100),
        (16, 5, 100),
        (3, 3, 100),
        (3, 8, 100),
        (8, 3, 100),
        (1, 1, 200),
    ] {
        let source = graph_of(&dx, width, height, |_, _| BACK);
        let dest = screen_of(&dx, width, height, |_, _| BACK);
        dx.set_graph_blend_scaling_filter_mode(GraphBlendScalingFilterMode::Nearest);
        dx.graph_blend_blt(&source, &mip_map, &dest, 255, COPY)
            .unwrap();
        assert_texture(&dx, &dest, |_, _| [nearest; 4]);

        // 2つのミップマップの間も補間する。割合の精度は1/256なので、差は1段階まで。
        dx.set_graph_blend_scaling_filter_mode(GraphBlendScalingFilterMode::Bilinear);
        dx.graph_blend_blt(&source, &mip_map, &dest, 255, COPY)
            .unwrap();
        let values: Vec<_> = pixels(&dx, &dest).into_iter().map(|[r, ..]| r).collect();
        let (min, max) = (values.iter().min().unwrap(), values.iter().max().unwrap());
        assert!(max - min <= 1, "{width}×{height}: {values:?}");
        assert!(*min > 10, "{width}×{height}: {values:?}");
    }
    // 反転しても、ブレンド画像の範囲が左や上にはみ出しても同じ。
    dx.set_graph_blend_scaling_filter_mode(GraphBlendScalingFilterMode::Nearest);
    let source = graph_of(&dx, 5, 5, |_, _| BACK);
    for blend_rect in [
        Rect::new(8, 0, 0, 8),
        Rect::new(0, 8, 8, 0),
        Rect::new(8, 8, 0, 0),
        Rect::new(-4, -4, 4, 4),
        Rect::new(4, 4, 12, 12),
    ] {
        let dest = screen_of(&dx, 5, 5, |_, _| BACK);
        let rect = Rect::new(0, 0, 5, 5);
        dx.graph_blend_rect_blt2(&source, rect, &mip_map, blend_rect, &dest, 0, 0, 255, COPY)
            .unwrap();
        assert_texture(&dx, &dest, |_, _| [100; 4]);
    }
}

/// 画素の境界に当たらない縮小では、書き込む画素の中心に当たる画素を選ぶ。
#[test]
fn 最も近い画素で縮小すると中心の画素を使う() {
    let _lock = common::lock();
    let dx = init(4, 4);
    dx.set_graph_blend_scaling_filter_mode(GraphBlendScalingFilterMode::Nearest);
    let position = |x: u32, y: u32| [x as u8, y as u8, 7, 255];
    // `from`画素を`to`画素に縮める。
    for (from, to) in [(5, 1), (7, 5), (3, 1), (11, 7), (20, 17)] {
        let read = |i: u32| (2 * i + 1) * from / (2 * to);
        for (columns, rows) in [(10, 1), (1, 10), (10, 10)] {
            let (w, h) = (columns * to, rows * to);
            let source = graph_of(&dx, w, h, |_, _| BACK);
            let blend = graph_of(&dx, columns * from, rows * from, position);
            let dest = screen_of(&dx, w, h, |_, _| BACK);
            dx.graph_blend_blt(&source, &blend, &dest, 255, COPY)
                .unwrap();
            assert_texture(&dx, &dest, |x, y| position(read(x), read(y)));
        }
    }
}

#[test]
fn 縮小ではミップマップを使う() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let mip_map = mip_mapped(&dx, blend_pattern);
    let source = graph_of(&dx, 2, 2, pattern);
    let dest = screen_of(&dx, 2, 2, |_, _| BACK);
    for mode in [
        GraphBlendScalingFilterMode::Bilinear,
        GraphBlendScalingFilterMode::Nearest,
    ] {
        dx.set_graph_blend_scaling_filter_mode(mode);
        // 4分の1の縮小では、2×2画素のものを使う。
        dx.graph_blend_blt(&source, &mip_map, &dest, 255, COPY)
            .unwrap();
        assert_texture(&dx, &dest, |_, _| [150; 4]);
        // 等倍では、最も大きいものを使う。
        let rect = Rect::new(0, 0, 2, 2);
        dx.graph_blend_rect_blt(&source, rect, &mip_map, 5, 3, &dest, 0, 0, 255, COPY)
            .unwrap();
        assert_texture(&dx, &dest, |x, y| blend_pattern(x + 5, y + 3));
        // テクスチャの一部を使う画像では、隣の画像の色が混ざらないように、最も大きいものを使う。
        let part = dx
            .derivation_graph(&mip_map, Rect::new(1, 1, 7, 7))
            .unwrap();
        dx.graph_blend_blt(&source, &part, &dest, 255, COPY)
            .unwrap();
        // 3分の1の縮小なので、画素の中心を読む。
        assert_texture(&dx, &dest, |x, y| blend_pattern(x * 3 + 2, y * 3 + 2));
        // 左上から始まる画像も同じ。
        let part = dx
            .derivation_graph(&mip_map, Rect::new(0, 0, 6, 6))
            .unwrap();
        dx.graph_blend_blt(&source, &part, &dest, 255, COPY)
            .unwrap();
        assert_texture(&dx, &dest, |x, y| blend_pattern(x * 3 + 1, y * 3 + 1));
    }
    // 幅か高さだけがテクスチャと同じ画像も、テクスチャの一部として扱う。
    dx.set_graph_blend_scaling_filter_mode(GraphBlendScalingFilterMode::Nearest);
    for rect in [Rect::new(0, 0, 8, 6), Rect::new(0, 0, 6, 8)] {
        let part = dx.derivation_graph(&mip_map, rect).unwrap();
        let (width, height) = (rect.width() as u32, rect.height() as u32);
        dx.graph_blend_blt(&source, &part, &dest, 255, COPY)
            .unwrap();
        // 偶数の縮小では、境界の右か下の画素を使う。
        let read = |i: u32, size: u32| (2 * i + 1) * size / 4;
        assert_texture(&dx, &dest, |x, y| {
            blend_pattern(read(x, width), read(y, height))
        });
        // 範囲の外側は、範囲の端の画素とみなす。
        let whole = Rect::new(0, 0, 2, 2);
        let outside = Rect::new(8, 8, 10, 10);
        dx.graph_blend_rect_blt2(&source, whole, &part, outside, &dest, 0, 0, 255, COPY)
            .unwrap();
        assert_texture(&dx, &dest, |_, _| blend_pattern(width - 1, height - 1));
    }
    // 書き込み先のミップマップは作り直す。
    let source = graph_of(&dx, 8, 8, |_, _| [40; 4]);
    let dest = mip_mapped(&dx, pattern);
    dx.graph_blend_blt(&source, &source, &dest, 255, COPY)
        .unwrap();
    for level in 0..4 {
        let image = read_back_graph_surface(&dx, &dest, 0, level).unwrap();
        assert_eq!(image.get_pixel(0, 0).unwrap(), color([40; 4]), "{level}");
    }
}

#[test]
fn 極端な範囲でも失敗しない() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let source = graph_of(&dx, 4, 4, pattern);
    let blend = graph_of(&dx, 3, 3, blend_pattern);
    let (min, max) = (i32::MIN, i32::MAX);
    let rect = Rect::new(0, 0, 4, 4);
    let dest = screen_of(&dx, 4, 4, |_, _| BACK);
    // ブレンド画像から大きく離れた範囲では、端の画素になる。
    for ((x, y), (blend_x, blend_y)) in [((min, max), (0, 2)), ((max, min), (2, 0))] {
        dx.graph_blend_rect_blt(&source, rect, &blend, x, y, &dest, 0, 0, 255, COPY)
            .unwrap();
        assert_texture(&dx, &dest, |_, _| blend_pattern(blend_x, blend_y));
    }
    // 中央が、ブレンド画像の左上に当たる。
    let huge = Rect::new(min, min, max, max);
    dx.graph_blend_rect_blt2(&source, rect, &blend, huge, &dest, 0, 0, 255, COPY)
        .unwrap();
    assert_texture(&dx, &dest, |x, y| {
        blend_pattern(if x < 2 { 0 } else { 2 }, if y < 2 { 0 } else { 2 })
    });
    // 元の範囲と位置を同じだけ離しても、重なる画素は変わらない。
    dx.graph_blend_rect_blt(
        &source,
        huge,
        &blend,
        min + 1,
        min,
        &dest,
        min,
        min,
        255,
        COPY,
    )
    .unwrap();
    assert_texture(&dx, &dest, |x, y| blend_pattern((x + 1).min(2), y.min(2)));
    // 1画素だけの範囲と画像。
    let one = graph_of(&dx, 1, 1, |_, _| [1, 2, 3, 4]);
    dx.graph_blend(&source, &one, 255, COPY).unwrap();
    assert_texture(&dx, &source, |_, _| [1, 2, 3, 4]);
    dx.graph_blend_blt(&one, &blend, &dest, 255, COPY).unwrap();
    // 3分の1の縮小なので、中央の画素の色になる。
    assert_eq!(pixels(&dx, &dest)[0], blend_pattern(1, 1));
}

#[test]
fn 引数の異常を拒否する() {
    let _lock = common::lock();
    let old = init(4, 4);
    let foreign = graph_of(&old, 4, 4, pattern);
    old.end().unwrap();

    let dx = init(4, 4);
    let source = graph_of(&dx, 4, 4, pattern);
    let blend = graph_of(&dx, 4, 4, blend_pattern);
    let dest = screen_of(&dx, 4, 4, |_, _| BACK);
    let all = Rect::new(0, 0, 4, 4);
    let blt = |rect, blend_rect, dest_x| {
        dx.graph_blend_rect_blt2(
            &source, rect, &blend, blend_rect, &dest, dest_x, 0, 255, COPY,
        )
    };
    // 書き込む部分がなくても、引数を確かめる。
    for dest_x in [0, 100] {
        for rect in [
            Rect::new(2, 0, 2, 4),
            Rect::new(0, 3, 4, 3),
            Rect::new(3, 0, 1, 4),
            Rect::new(0, 3, 4, 1),
        ] {
            let error = image_error(ImageError::InvalidRect(rect));
            assert_eq!(blt(rect, all, dest_x), error);
            assert_eq!(
                dx.graph_blend_rect_blt(&source, rect, &blend, 0, 0, &dest, dest_x, 0, 255, COPY),
                error,
            );
        }
        for blend_rect in [Rect::new(2, 0, 2, 4), Rect::new(4, 3, 0, 3)] {
            let error = image_error(ImageError::InvalidRect(blend_rect));
            assert_eq!(blt(all, blend_rect, dest_x), error);
        }
    }

    let cube_options = GraphOptions {
        cube_map: true,
        draw_valid: Some(ScreenOptions::default()),
        ..Default::default()
    };
    let cube = dx.make_graph_with_options(4, 4, &cube_options).unwrap();
    // 色が1つだけの、圧縮形式の画像。
    let data = [0x00, 0xF8, 0, 0, 0, 0, 0, 0].to_vec();
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let image = TextureImage::new(format, 4, 4, 1, false, data).unwrap();
    let compressed = dx.create_graph(&image, &GraphOptions::default()).unwrap();
    let far = |source: &Graph, blend: &Graph, dest: &Graph| {
        dx.graph_blend_rect_blt(source, all, blend, 0, 0, dest, 100, 0, 255, COPY)
    };
    let near = |source: &Graph, blend: &Graph, dest: &Graph| {
        dx.graph_blend_blt(source, blend, dest, 255, COPY)
    };
    for blt in [
        &near as &dyn Fn(&Graph, &Graph, &Graph) -> Result<(), Error>,
        &far,
    ] {
        assert_invalid(blt(&cube, &blend, &dest), "source");
        assert_invalid(blt(&source, &cube, &dest), "blend_graph");
        assert_invalid(blt(&source, &blend, &cube), "dest");
        assert_eq!(
            blt(&source, &blend, &compressed),
            image_error(ImageError::UnsupportedFormat),
        );
        for (source, blend, dest) in [
            (&foreign, &blend, &dest),
            (&source, &foreign, &dest),
            (&source, &blend, &foreign),
        ] {
            assert_eq!(blt(source, blend, dest), Err(Error::HandleOwnerMismatch));
        }
    }
    assert_eq!(
        dx.graph_blend(&source, &foreign, 255, COPY),
        Err(Error::HandleOwnerMismatch),
    );
    let surface = GraphSurface {
        graph: dest.clone(),
        surface: 0,
        mip_level: 1,
    };
    assert_invalid(
        dx.graph_blend_blt(&source, &blend, surface, 255, COPY),
        "dest",
    );
    // 失敗しても、画像は変わらない。
    assert_texture(&dx, &dest, |_, _| BACK);
    assert_texture(&dx, &source, pattern);

    // 圧縮形式の画像も、ブレンド画像として読める。
    near(&source, &compressed, &dest).unwrap();
    assert_texture(&dx, &dest, |_, _| [255, 0, 0, 255]);
}

#[test]
fn 描画を使わない設定では合成できない() {
    let _lock = common::lock();
    let other = init(4, 4);
    let graph = graph_of(&other, 4, 4, pattern);
    other.end().unwrap();

    let dx = common::builder().not_draw(true).init().unwrap();
    let disabled = Err(Error::Graphics(GraphicsError::Disabled));
    let rect = Rect::new(0, 0, 1, 1);
    let back = DrawScreen::Back;
    assert_eq!(dx.graph_blend(&graph, &graph, 255, COPY), disabled);
    assert_eq!(
        dx.graph_blend_blt(&graph, &graph, back.clone(), 255, COPY),
        disabled,
    );
    assert_eq!(
        dx.graph_blend_rect_blt(&graph, rect, &graph, 0, 0, back.clone(), 0, 0, 255, COPY),
        disabled,
    );
    assert_eq!(
        dx.graph_blend_rect_blt2(&graph, rect, &graph, rect, back, 0, 0, 255, COPY),
        disabled,
    );
    let mode = GraphBlendScalingFilterMode::Nearest;
    dx.set_graph_blend_scaling_filter_mode(mode);
    assert_eq!(dx.graph_blend_scaling_filter_mode(), mode);
}
