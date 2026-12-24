//! フィルターの範囲、書き込み先、混ぜ方、異常の試験。色の計算は`filter_color.rs`で試験する。
//!
//! 期待値は、原典の`DxGraphicsFilter.cpp`の範囲の計算と、`DxGraphicsFilterD3D11.cpp`のブレンドの設定から決めた。

#![cfg(windows)]

mod common;

use common::{
    assert_pixels,
    graph::{Rgba, base_image, clear, color, screen},
};
use dxrust::{
    BlendMode,
    BrightClipType,
    ChannelFormat,
    ChannelType,
    CmpType,
    ColorData,
    ColorF,
    CompressedFormat,
    CoreError,
    DrawScreen,
    Dx,
    Error,
    Graph,
    GraphColorBitDepth,
    GraphFilter,
    GraphFilterBltBlendMode,
    GraphOptions,
    GraphSurface,
    GraphicsError,
    HueType,
    ImageError,
    MultiSample,
    Rect,
    ScreenOptions,
    TextureFormat,
    TextureImage,
    TransColor,
    testing::read_back_graph_surface,
};

const INVERT: GraphFilter = GraphFilter::Invert {
    premul_alpha: false,
};
const BACK: Rgba = [9, 80, 7, 60];
const MSAA: MultiSample = MultiSample {
    samples: 4,
    quality: 0,
};

/// 画素ごとに違う色。
fn pattern(x: u32, y: u32) -> Rgba {
    [
        (x * 31 + 10) as u8,
        (y * 37 + 20) as u8,
        (x * 7 + y * 11 + 5) as u8,
        (x * 13 + y * 29 + 40) as u8,
    ]
}

fn inverted([r, g, b, a]: Rgba) -> Rgba {
    [255 - r, 255 - g, 255 - b, a]
}

fn channels(num: u8, channel_type: ChannelType) -> ChannelFormat {
    ChannelFormat::new(num, channel_type).unwrap()
}

fn graph_of(dx: &Dx, width: u32, height: u32, pixel: impl Fn(u32, u32) -> Rgba) -> Graph {
    let pixels: Vec<_> = (0..width * height)
        .map(|i| pixel(i % width, i / width))
        .collect();
    let image = base_image(ColorData::ARGB8, width, &pixels);
    dx.create_graph(&image, &GraphOptions::default()).unwrap()
}

fn draw_valid(screen: ScreenOptions) -> GraphOptions {
    GraphOptions {
        draw_valid: Some(screen),
        ..Default::default()
    }
}

/// `color`で塗った、描画先にできる画像。
fn target(dx: &Dx, width: u32, height: u32, pixel: Rgba) -> Graph {
    let graph = dx.make_screen(width, height, true).unwrap();
    dx.fill_graph(&graph, color(pixel)).unwrap();
    graph
}

fn mip_map_pixels(dx: &Dx, graph: &Graph, mip_map: u32) -> Vec<Rgba> {
    let image = read_back_graph_surface(dx, graph, 0, mip_map).unwrap();
    let (width, height) = (image.width() as i32, image.height() as i32);
    (0..width * height)
        .map(|i| {
            let pixel = image.get_pixel(i % width, i / width).unwrap();
            [pixel.r, pixel.g, pixel.b, pixel.a]
        })
        .collect()
}

/// テクスチャの全体を`expected`と比べる。
#[track_caller]
fn assert_texture(dx: &Dx, graph: &Graph, expected: impl Fn(u32, u32) -> Rgba) {
    let (width, height) = dx.graph_texture_size(graph).unwrap();
    for (i, pixel) in (0..).zip(mip_map_pixels(dx, graph, 0)) {
        let (x, y) = (i % width, i / width);
        assert!(y < height);
        assert_eq!(pixel, expected(x, y), "画素({x}, {y})");
    }
}

fn inside(rect: Rect, x: u32, y: u32) -> bool {
    rect.contains_point((x as i32, y as i32))
}

/// `name`の引数が不正なエラーか。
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

#[test]
fn 重なる範囲だけに書き込む() {
    let _lock = common::lock();
    let dx = init(8, 6);
    let source = graph_of(&dx, 6, 5, pattern);
    // 元の範囲、書き込む位置、実際に書き込む範囲、元の画像との位置の差。
    for (rect, (x, y), written, (shift_x, shift_y)) in [
        // 一部だけ。
        (
            Rect::new(1, 2, 4, 5),
            (3, 1),
            Rect::new(3, 1, 6, 4),
            (2, -1),
        ),
        // 元の画像からはみ出す。
        (
            Rect::new(-1, -2, 9, 9),
            (1, 1),
            Rect::new(2, 3, 8, 6),
            (2, 3),
        ),
        // 書き込み先からはみ出す。
        (
            Rect::new(0, 0, 6, 5),
            (-2, -3),
            Rect::new(0, 0, 4, 2),
            (-2, -3),
        ),
        (Rect::new(0, 0, 6, 5), (5, 4), Rect::new(5, 4, 8, 6), (5, 4)),
        // 残る部分がない。
        (Rect::new(6, 0, 9, 5), (0, 0), Rect::new(0, 0, 0, 0), (0, 0)),
        (Rect::new(0, 0, 6, 5), (8, 0), Rect::new(0, 0, 0, 0), (0, 0)),
        (
            Rect::new(0, 0, 6, 5),
            (i32::MIN, i32::MAX),
            Rect::new(0, 0, 0, 0),
            (0, 0),
        ),
    ] {
        let expected = |x: u32, y: u32| {
            if inside(written, x, y) {
                inverted(pattern(
                    x.strict_sub_signed(shift_x),
                    y.strict_sub_signed(shift_y),
                ))
            } else {
                BACK
            }
        };
        // 描画先にできる画像、できない画像、裏画面。
        for dest in [target(&dx, 8, 6, BACK), graph_of(&dx, 8, 6, |_, _| BACK)] {
            dx.graph_filter_rect_blt(&source, rect, &dest, x, y, &INVERT)
                .unwrap();
            assert_texture(&dx, &dest, expected);
        }
        for dest in [DrawScreen::Back, DrawScreen::Front] {
            clear(&dx, BACK);
            dx.graph_filter_rect_blt(&source, rect, dest, x, y, &INVERT)
                .unwrap();
            assert_pixels(&screen(&dx), expected);
        }
    }
    assert_texture(&dx, &source, pattern);

    // 範囲を指定しなければ、全体を左上に書き込む。
    let dest = target(&dx, 8, 6, BACK);
    dx.graph_filter_blt(&source, &dest, &INVERT).unwrap();
    assert_texture(&dx, &dest, |x, y| {
        if x < 6 && y < 5 {
            inverted(pattern(x, y))
        } else {
            BACK
        }
    });
}

#[test]
fn 同じ画像の別の位置に書き込む() {
    let _lock = common::lock();
    let dx = init(8, 6);
    for draw_valid in [false, true] {
        let graph = graph_of(&dx, 8, 6, pattern);
        let graph = if draw_valid {
            let screen = target(&dx, 8, 6, BACK);
            let rect = Rect::new(0, 0, 8, 6);
            dx.blt_draw_valid_graph(&graph, rect, 0, 0, &screen)
                .unwrap();
            screen
        } else {
            graph
        };
        // 重なる範囲でも、書き込む前の色を読む。混ぜる設定は使わない。
        dx.set_graph_filter_blt_blend_mode(GraphFilterBltBlendMode::Alpha);
        dx.graph_filter_rect_blt(&graph, Rect::new(0, 0, 5, 4), &graph, 2, 1, &INVERT)
            .unwrap();
        let expected = |x, y| {
            if inside(Rect::new(2, 1, 7, 5), x, y) {
                inverted(pattern(x - 2, y - 1))
            } else {
                pattern(x, y)
            }
        };
        assert_texture(&dx, &graph, expected);
        // 全体に掛ける。
        dx.graph_filter(&graph, &INVERT).unwrap();
        assert_texture(&dx, &graph, |x, y| inverted(expected(x, y)));
    }
}

#[test]
fn 書き込み先と混ぜる() {
    let _lock = common::lock();
    let dx = init(6, 5);
    assert_eq!(
        dx.graph_filter_blt_blend_mode(),
        GraphFilterBltBlendMode::NoBlend
    );
    dx.set_graph_filter_blt_blend_mode(GraphFilterBltBlendMode::Alpha);
    assert_eq!(
        dx.graph_filter_blt_blend_mode(),
        GraphFilterBltBlendMode::Alpha
    );
    // アルファも、色と同じ式で混ぜる。
    let blend = |source: Rgba, dest: Rgba| {
        let alpha = f64::from(source[3]) / 255.0;
        std::array::from_fn(|i| f64::from(source[i]) * alpha + f64::from(dest[i]) * (1.0 - alpha))
    };
    // 仕様では、ブレンドの計算の精度は描画先の形式以上なので、2つの積も8ビットに丸めてよい。変換の誤差は1回に0.6までで、
    // 2つの積と最後の変換の合計は1.8になるが、それより厳しい1.0で比べる。
    let near = |actual: Rgba, expected: [f64; 4]| {
        actual
            .iter()
            .zip(expected)
            .all(|(&actual, expected)| (f64::from(actual) - expected).abs() <= 1.0)
    };
    let source = graph_of(&dx, 6, 5, pattern);
    let dest_pixel = |x, y| pattern(y + 3, x);
    let targets = [graph_of(&dx, 6, 5, dest_pixel), target(&dx, 6, 5, BACK)];
    let all = Rect::new(0, 0, 6, 5);
    dx.blt_draw_valid_graph(&targets[0], all, 0, 0, &targets[1])
        .unwrap();
    for dest in &targets {
        dx.graph_filter_rect_blt(&source, Rect::new(0, 0, 4, 3), dest, 1, 2, &INVERT)
            .unwrap();
        let actual = mip_map_pixels(&dx, dest, 0);
        for y in 0..5 {
            for x in 0..6 {
                let actual = actual[(y * 6 + x) as usize];
                if inside(Rect::new(1, 2, 5, 5), x, y) {
                    let expected = blend(inverted(pattern(x - 1, y - 2)), dest_pixel(x, y));
                    assert!(near(actual, expected), "({x}, {y}) {actual:?} {expected:?}");
                } else {
                    assert_eq!(actual, dest_pixel(x, y), "({x}, {y})");
                }
            }
        }
    }
    clear(&dx, BACK);
    dx.graph_filter_blt(&source, DrawScreen::Back, &INVERT)
        .unwrap();
    let actual = screen(&dx);
    for y in 0..5 {
        for x in 0..6 {
            let expected = blend(inverted(pattern(x, y)), BACK);
            assert!(near(actual.pixel(x, y), expected), "({x}, {y})");
        }
    }
    // 戻すと置き換える。
    dx.set_graph_filter_blt_blend_mode(GraphFilterBltBlendMode::NoBlend);
    dx.graph_filter_blt(&source, DrawScreen::Back, &INVERT)
        .unwrap();
    assert_pixels(&screen(&dx), |x, y| inverted(pattern(x, y)));
}

#[test]
fn 塗らずに除いた画素では書き込み先が残る() {
    let _lock = common::lock();
    let dx = init(4, 2);
    let gray = |x: u32, _| {
        let value = [50, 100, 150, 200][x as usize];
        [value, value, value, 80]
    };
    let filter = |premul_alpha| GraphFilter::BrightClip {
        clip_type: BrightClipType::Less,
        threshold: 120,
        fill: None,
        premul_alpha,
    };
    let source = graph_of(&dx, 4, 2, gray);
    let other = |x, y| pattern(x + 1, y);
    let expected = |x, y| if x < 2 { other(x, y) } else { gray(x, y) };
    // 作業用のテクスチャに、前の内容を残しておく。
    let before = graph_of(&dx, 4, 2, |_, _| [1, 2, 3, 4]);
    dx.graph_filter(&before, &INVERT).unwrap();

    let dest = graph_of(&dx, 4, 2, other);
    dx.graph_filter_blt(&source, &dest, &filter(false)).unwrap();
    assert_texture(&dx, &dest, expected);

    let dest = target(&dx, 4, 2, BACK);
    dx.graph_filter_blt(&source, &dest, &filter(false)).unwrap();
    assert_texture(&dx, &dest, |x, y| if x < 2 { BACK } else { gray(x, y) });

    // 同じ画像では、除いた画素は元の色のまま残る。
    dx.graph_filter(&source, &filter(false)).unwrap();
    assert_texture(&dx, &source, gray);
    let premul = |x: u32, _| [[30, 30, 30, 80], [50, 50, 50, 80]][(x % 2) as usize];
    let source = graph_of(&dx, 4, 2, premul);
    let dest = target(&dx, 4, 2, BACK);
    dx.graph_filter_blt(&source, &dest, &filter(true)).unwrap();
    // アルファで割ると、96と159になる。
    assert_texture(
        &dx,
        &dest,
        |x, y| if x % 2 == 0 { BACK } else { premul(x, y) },
    );
}

#[test]
fn テクスチャの一部を使う画像では範囲の内側だけを使う() {
    let _lock = common::lock();
    let dx = init(8, 6);
    let source = graph_of(&dx, 9, 8, pattern);
    let part = dx.derivation_graph(&source, Rect::new(2, 1, 6, 5)).unwrap();
    let dest = graph_of(&dx, 9, 8, |_, _| BACK);
    let dest_part = dx.derivation_graph(&dest, Rect::new(3, 2, 8, 7)).unwrap();
    dx.graph_filter_rect_blt(&part, Rect::new(-9, 1, 9, 9), &dest_part, -8, 2, &INVERT)
        .unwrap();
    // 部分の(0, 1)から(4, 4)が、書き込み先の部分の(1, 2)から(5, 5)になる。
    assert_texture(&dx, &dest, |x, y| {
        if inside(Rect::new(4, 4, 8, 7), x, y) {
            inverted(pattern(x - 4 + 2, y - 4 + 2))
        } else {
            BACK
        }
    });

    // 同じテクスチャの一部を使う画像は、重なっていても別の画像とみなし、混ぜる。
    dx.set_graph_filter_blt_blend_mode(GraphFilterBltBlendMode::Alpha);
    let opaque = |x, y| {
        let [r, g, b, _] = pattern(x, y);
        // 半分を透明にする。
        [r, g, b, if (x + y) % 2 == 0 { 0 } else { 255 }]
    };
    let graph = graph_of(&dx, 9, 8, opaque);
    let first = dx.derivation_graph(&graph, Rect::new(0, 0, 4, 4)).unwrap();
    let second = dx.derivation_graph(&graph, Rect::new(2, 1, 6, 5)).unwrap();
    dx.graph_filter_blt(&first, &second, &INVERT).unwrap();
    let expected = |x, y| {
        if inside(Rect::new(2, 1, 6, 5), x, y) && (x - 2 + y - 1) % 2 != 0 {
            inverted(opaque(x - 2, y - 1))
        } else {
            opaque(x, y)
        }
    };
    assert_texture(&dx, &graph, expected);
    // 自分自身には、混ぜずに書き込む。
    dx.graph_filter(&second, &INVERT).unwrap();
    assert_texture(&dx, &graph, |x, y| {
        if inside(Rect::new(2, 1, 6, 5), x, y) {
            inverted(expected(x, y))
        } else {
            expected(x, y)
        }
    });
}

#[test]
fn 描画の設定と順序を守る() {
    let _lock = common::lock();
    let dx = init(8, 6);
    let source = graph_of(&dx, 4, 4, pattern);
    let white = graph_of(&dx, 8, 6, |_, _| [255; 4]);
    // 描画の設定は使わない。
    dx.set_draw_area(Rect::new(1, 1, 2, 2));
    dx.set_draw_bright(1, 2, 3);
    dx.set_draw_add_color(50, 60, 70);
    dx.set_draw_blend_mode(BlendMode::Sub, 100);
    dx.set_write_alpha_channel_flag(false);
    dx.set_use_z_buffer_flag(true);
    dx.set_z_buffer_cmp_type(CmpType::Never);
    clear(&dx, BACK);
    dx.graph_filter_blt(&source, DrawScreen::Back, &INVERT)
        .unwrap();
    let expected = |x, y| {
        if x < 4 && y < 4 {
            inverted(pattern(x, y))
        } else {
            BACK
        }
    };
    assert_pixels(&screen(&dx), expected);
    // 設定は変わらない。
    assert_eq!(dx.draw_blend_mode(), (BlendMode::Sub, 100));
    assert_eq!(dx.draw_area(), Rect::new(1, 1, 2, 2));
    assert!(dx.use_z_buffer_flag());

    // 先に描いたものの上に書き込み、後から描いたものは手前になる。
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.set_draw_bright(255, 255, 255);
    dx.set_draw_add_color(0, 0, 0);
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
    dx.set_write_alpha_channel_flag(true);
    dx.set_use_z_buffer_flag(false);
    dx.draw_graph(0, 0, &white, false).unwrap();
    dx.graph_filter_blt(&source, DrawScreen::Back, &INVERT)
        .unwrap();
    dx.draw_graph(-7, 0, &white, false).unwrap();
    let expected = |x, y| {
        if (1..4).contains(&x) && y < 4 {
            inverted(pattern(x, y))
        } else {
            [255; 4]
        }
    };
    assert_pixels(&screen(&dx), expected);

    // 先に描いた画像を後で変えても、描いた結果は変わらない。
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &source, false).unwrap();
    dx.graph_filter(&source, &INVERT).unwrap();
    dx.draw_graph(4, 0, &source, false).unwrap();
    let actual = screen(&dx);
    for y in 0..4 {
        for x in 0..4 {
            let [r, g, b, _] = pattern(x, y);
            assert_eq!(actual.pixel(x, y)[..3], [r, g, b]);
            assert_eq!(actual.pixel(x + 4, y)[..3], [255 - r, 255 - g, 255 - b]);
        }
    }
}

#[test]
fn 現在の描画先も使える() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let source = graph_of(&dx, 4, 4, |x, y| {
        let [r, g, b, _] = pattern(x, y);
        [r, g, b, 255]
    });
    let opaque = |x, y| {
        let [r, g, b, _] = pattern(x, y);
        [r, g, b, 255]
    };
    for multi_sample in [MultiSample::default(), MSAA] {
        let options = draw_valid(ScreenOptions {
            alpha_channel: true,
            multi_sample,
            ..Default::default()
        });
        let current = dx.make_graph_with_options(4, 4, &options).unwrap();
        dx.set_draw_screen(&current).unwrap();
        clear(&dx, BACK);
        // まだ描いていない内容も読む。
        dx.draw_graph(0, 0, &source, false).unwrap();
        let copy = target(&dx, 4, 4, BACK);
        dx.graph_filter_blt(&current, &copy, &INVERT).unwrap();
        assert_texture(&dx, &copy, |x, y| inverted(opaque(x, y)));
        // 描画先の全体に掛ける。
        dx.graph_filter(&current, &INVERT).unwrap();
        assert_texture(&dx, &current, |x, y| inverted(opaque(x, y)));
        // 描画先に、別の画像から書き込む。
        dx.graph_filter_rect_blt(&source, Rect::new(0, 0, 1, 4), &current, 3, 0, &INVERT)
            .unwrap();
        let expected = |x, y| {
            if x == 3 {
                inverted(opaque(0, y))
            } else {
                inverted(opaque(x, y))
            }
        };
        assert_texture(&dx, &current, expected);
        // 描画先は変わらず、続けて描ける。
        dx.draw_graph(2, 0, &source, false).unwrap();
        assert_texture(&dx, &current, |x, y| {
            if x >= 2 {
                opaque(x - 2, y)
            } else {
                expected(x, y)
            }
        });
        // 裏画面には、画像が描画先でも書き込める。
        dx.graph_filter_blt(&source, DrawScreen::Back, &INVERT)
            .unwrap();
        assert_pixels(&screen(&dx), |x, y| inverted(opaque(x, y)));
        dx.set_draw_screen(DrawScreen::Back).unwrap();
    }
}

#[test]
fn マルチサンプルの裏画面に書き込む() {
    let _lock = common::lock();
    let dx = common::builder()
        .graph_mode(8, 6)
        .full_scene_anti_aliasing_mode(MSAA)
        .init()
        .unwrap();
    let source = graph_of(&dx, 4, 4, pattern);
    clear(&dx, BACK);
    dx.graph_filter_rect_blt(
        &source,
        Rect::new(0, 0, 4, 4),
        DrawScreen::Back,
        2,
        1,
        &INVERT,
    )
    .unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        if inside(Rect::new(2, 1, 6, 5), x, y) {
            inverted(pattern(x - 2, y - 1))
        } else {
            BACK
        }
    });
}

#[test]
fn 描画先でないマルチサンプルの画像に書き込む() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let source = graph_of(&dx, 4, 4, pattern);
    let options = draw_valid(ScreenOptions {
        alpha_channel: true,
        multi_sample: MSAA,
        ..Default::default()
    });
    let dest = dx.make_graph_with_options(4, 4, &options).unwrap();
    dx.graph_filter_blt(&source, &dest, &INVERT).unwrap();
    // 読み戻しと、描く側のテクスチャの両方に反映されている。
    assert_texture(&dx, &dest, |x, y| inverted(pattern(x, y)));
    dx.set_draw_screen(&dest).unwrap();
    assert_texture(&dx, &dest, |x, y| inverted(pattern(x, y)));
}

#[test]
fn いろいろな形式の画像に書き込む() {
    let _lock = common::lock();
    let dx = init(8, 8);
    // どの形式でも誤差なく表せる値だけを使う。
    let pixel = |x: u32, y: u32| {
        [
            if x.is_multiple_of(2) { 0 } else { 255 },
            if y.is_multiple_of(2) { 255 } else { 0 },
            if (x / 2).is_multiple_of(2) { 0 } else { 255 },
            if (y / 2).is_multiple_of(2) { 255 } else { 0 },
        ]
    };
    let source = graph_of(&dx, 4, 4, pixel);
    let create = |format: ColorData, options: &GraphOptions| {
        let image = base_image(format, 4, &[[0; 4]; 16]);
        dx.create_graph(&image, options).unwrap()
    };
    let raw = GraphOptions {
        trans_color: TransColor::None,
        ..Default::default()
    };
    let bit16 = GraphOptions {
        color_bit_depth: GraphColorBitDepth::Bit16,
        ..raw.clone()
    };
    let mut dests = vec![
        create(ColorData::ARGB8, &raw),
        create(ColorData::XRGB8, &raw),
        create(ColorData::ARGB4, &bit16),
        create(ColorData::R5G6B5, &bit16),
        create(ColorData::A1R5G5B5, &bit16),
    ];
    for channel_type in [
        ChannelType::U8,
        ChannelType::U16,
        ChannelType::F16,
        ChannelType::F32,
    ] {
        for num in [1, 2, 4] {
            let format = channels(num, channel_type);
            dests.push(create(format.into(), &raw));
            let options = draw_valid(ScreenOptions {
                alpha_channel: true,
                channel_format: format,
                ..Default::default()
            });
            dests.push(dx.make_graph_with_options(4, 4, &options).unwrap());
        }
    }
    for dest in &dests {
        let TextureFormat::Normal(format) = dx.graph_texture_format(dest).unwrap() else {
            panic!("圧縮形式になった");
        };
        // 成分のない値の読み方は、イメージの読み方に合わせる。
        let expected: Vec<_> = {
            let pixels: Vec<_> = (0..16).map(|i| inverted(pixel(i % 4, i / 4))).collect();
            let image = base_image(format, 4, &pixels);
            (0..16)
                .map(|i| common::graph::rgba(image.get_pixel(i % 4, i / 4).unwrap()))
                .collect()
        };
        dx.graph_filter_blt(&source, dest, &INVERT).unwrap();
        assert_eq!(mip_map_pixels(&dx, dest, 0), expected, "{format:?}");
    }
}

#[test]
fn 小数の画像は作業用のテクスチャでも値を保つ() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let filter = |scale: f32| GraphFilter::FloatColorScale {
        scale: ColorF::new(scale, scale, scale, scale),
        pre_sub: ColorF::new(0.0, 0.0, 0.0, 0.0),
    };
    let value = [51, 102, 204, 255];
    let image = base_image(channels(4, ChannelType::U8).into(), 1, &[value]);
    // 8ビットの作業用のテクスチャを作った後でも、小数の形式を使う。
    let small = dx.create_graph(&image, &GraphOptions::default()).unwrap();
    dx.graph_filter(&small, &filter(1.0)).unwrap();
    for (channel_type, error) in [(ChannelType::F16, 0.01), (ChannelType::F32, 1e-5)] {
        let image = base_image(channels(4, channel_type).into(), 1, &[value]);
        let graph = dx.create_graph(&image, &GraphOptions::default()).unwrap();
        dx.graph_filter(&graph, &filter(-10.0)).unwrap();
        let image = read_back_graph_surface(&dx, &graph, 0, 0).unwrap();
        let ColorF { r, g, b, a } = image.get_pixel_f(0, 0).unwrap();
        for (actual, expected) in [r, g, b, a].into_iter().zip([-2.0, -4.0, -8.0, -10.0]) {
            // F16の誤差は、8から16の範囲で1/128まで。
            assert!(
                (actual - expected).abs() < error,
                "{channel_type:?} {actual} {expected}"
            );
        }
    }
    // 16ビットの整数の画像では、8ビットより細かい差が残る。
    let image = base_image(channels(4, ChannelType::U16).into(), 1, &[value]);
    let graph = dx.create_graph(&image, &GraphOptions::default()).unwrap();
    dx.graph_filter(&graph, &filter(0.01)).unwrap();
    dx.graph_filter(&graph, &filter(100.0)).unwrap();
    let image = read_back_graph_surface(&dx, &graph, 0, 0).unwrap();
    let ColorF { r, g, b, a } = image.get_pixel_f(0, 0).unwrap();
    for (actual, expected) in [r, g, b, a].into_iter().zip([0.2, 0.4, 0.8, 1.0]) {
        // 65535段階の誤差を100倍し、切り捨ての誤差を加えたもの。
        assert!(
            (actual - expected).abs() < 101.0 / 65535.0,
            "{actual} {expected}"
        );
    }
}

#[test]
fn ミップマップを作り直し最も大きい画像だけを読む() {
    let _lock = common::lock();
    let dx = init(8, 8);
    let format = ColorData::from(channels(4, ChannelType::U8)).into();
    let mip_mapped = |width: u32, height: u32, first: &dyn Fn(u32) -> Rgba, rest: Rgba| {
        let count = width.max(height).ilog2() + 1;
        let mut data: Vec<u8> = (0..width * height).flat_map(first).collect();
        for level in 1..count {
            let pixels = (width >> level).max(1) * (height >> level).max(1);
            data.extend(rest.repeat(pixels as usize));
        }
        let image = TextureImage::new(format, width, height, count, false, data).unwrap();
        dx.create_graph(&image, &GraphOptions::default()).unwrap()
    };
    let gray = |value: u8| [value, value, value, 255];
    // 書き込み先は、描画先にできない画像と、できる画像。
    let screen_options = draw_valid(ScreenOptions {
        alpha_channel: true,
        mip_levels: 3,
        ..Default::default()
    });
    let source = graph_of(&dx, 4, 4, |x, _| if x < 2 { gray(0) } else { gray(200) });
    for dest in [
        mip_mapped(4, 4, &|_| gray(9), gray(9)),
        dx.make_graph_with_options(4, 4, &screen_options).unwrap(),
    ] {
        assert_eq!(dx.graph_mipmap_count(&dest), Ok(3));
        dx.graph_filter_blt(&source, &dest, &INVERT).unwrap();
        assert_eq!(
            mip_map_pixels(&dx, &dest, 1),
            [gray(255), gray(55), gray(255), gray(55)],
        );
        assert_eq!(mip_map_pixels(&dx, &dest, 2), [gray(155)]);
    }
    // 元の画像は、最も大きいものだけを読む。
    let source = mip_mapped(8, 8, &|i| pattern(i % 8, i / 8), [1, 2, 3, 4]);
    let dest = target(&dx, 8, 8, BACK);
    dx.graph_filter_blt(&source, &dest, &INVERT).unwrap();
    assert_texture(&dx, &dest, |x, y| inverted(pattern(x, y)));
    // グラデーションマップは、読む位置が大きく変わっても、最も大きいものを読む。
    let map = mip_mapped(256, 1, &|x| [x as u8, 255 - x as u8, 7, 255], [100; 4]);
    let bright = |x: u32, y: u32| {
        gray(if (x + y).is_multiple_of(2) {
            x as u8
        } else {
            250 - y as u8
        })
    };
    let source = graph_of(&dx, 8, 8, bright);
    let filter = GraphFilter::GradientMap {
        map,
        reverse: false,
        premul_alpha: false,
    };
    dx.graph_filter_blt(&source, &dest, &filter).unwrap();
    assert_texture(&dx, &dest, |x, y| {
        let [value, ..] = bright(x, y);
        [value, 255 - value, 7, 255]
    });
}

#[test]
fn 一部を使う画像や書き込み先と同じ画像をマップにする() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let gray = |value: u8| [value, value, value, 255];
    // 明るさを4つに分ける。値は、境界の両側。
    let source_pixel =
        |x: u32, y: u32| gray([0, 63, 64, 127, 128, 191, 192, 255][(y * 4 + x) as usize]);
    let step = |x: u32, y: u32| (y * 4 + x) / 2;
    let filter = |map: &Graph| GraphFilter::GradientMap {
        map: map.clone(),
        reverse: false,
        premul_alpha: false,
    };
    let opaque = |x, y| {
        let [r, g, b, _] = pattern(x, y);
        [r, g, b, 255]
    };
    let texture = graph_of(&dx, 9, 5, opaque);
    let map = dx
        .derivation_graph(&texture, Rect::new(3, 2, 7, 5))
        .unwrap();
    let source = graph_of(&dx, 4, 2, source_pixel);
    let dest = target(&dx, 4, 2, BACK);
    dx.graph_filter_blt(&source, &dest, &filter(&map)).unwrap();
    assert_texture(&dx, &dest, |x, y| opaque(3 + step(x, y), 2));

    // マップの画像に書き込む。描画先にできる画像でも、書き込む前の色を読む。
    let texture_screen = target(&dx, 9, 5, BACK);
    let rect = Rect::new(0, 0, 9, 5);
    dx.blt_draw_valid_graph(&texture, rect, 0, 0, &texture_screen)
        .unwrap();
    let map_screen = dx
        .derivation_graph(&texture_screen, Rect::new(3, 2, 7, 5))
        .unwrap();
    for (map, texture) in [(&map, &texture), (&map_screen, &texture_screen)] {
        dx.graph_filter_blt(&source, map, &filter(map)).unwrap();
        assert_texture(&dx, texture, |x, y| {
            if inside(Rect::new(3, 2, 7, 4), x, y) {
                opaque(3 + step(x - 3, y - 2), 2)
            } else {
                opaque(x, y)
            }
        });
    }
}

#[test]
fn 作業用のテクスチャは大きさを変えて使える() {
    let _lock = common::lock();
    let dx = init(4, 4);
    for (width, height) in [(5, 3), (2, 2), (5, 3), (3, 5), (5, 5)] {
        let graph = graph_of(&dx, width, height, pattern);
        for _ in 0..3 {
            dx.graph_filter(&graph, &INVERT).unwrap();
        }
        assert_texture(&dx, &graph, |x, y| inverted(pattern(x, y)));
    }
}

#[test]
fn 圧縮形式の画像からは読めるが書き込めない() {
    let _lock = common::lock();
    let dx = init(4, 4);
    // 1つ目の色(RGB565の赤)だけのブロック。
    let data = [0x00, 0xF8, 0, 0, 0, 0, 0, 0].to_vec();
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let image = TextureImage::new(format, 4, 4, 1, false, data).unwrap();
    let source = dx.create_graph(&image, &GraphOptions::default()).unwrap();
    assert_eq!(dx.graph_texture_format(&source), Ok(format));
    for dest in [target(&dx, 4, 4, BACK), graph_of(&dx, 4, 4, |_, _| BACK)] {
        dx.graph_filter_blt(&source, &dest, &INVERT).unwrap();
        assert_texture(&dx, &dest, |_, _| [0, 255, 255, 255]);
        assert_eq!(
            dx.graph_filter_blt(&dest, &source, &INVERT),
            image_error(ImageError::UnsupportedFormat),
        );
        // 書き込む部分がなくても確かめる。
        assert_eq!(
            dx.graph_filter_rect_blt(&dest, Rect::new(0, 0, 4, 4), &source, 100, 0, &INVERT),
            image_error(ImageError::UnsupportedFormat),
        );
    }
    assert_eq!(
        dx.graph_filter(&source, &INVERT),
        image_error(ImageError::UnsupportedFormat),
    );
}

#[test]
fn 引数の異常を拒否する() {
    let _lock = common::lock();
    let old = init(4, 4);
    let foreign = graph_of(&old, 4, 4, pattern);
    old.end().unwrap();

    let dx = init(4, 4);
    let source = graph_of(&dx, 4, 4, pattern);
    let dest = target(&dx, 4, 4, BACK);
    let cube_options = GraphOptions {
        cube_map: true,
        ..draw_valid(ScreenOptions::default())
    };
    let cube = dx.make_graph_with_options(4, 4, &cube_options).unwrap();
    let all = Rect::new(0, 0, 4, 4);
    // 書き込む部分がなくても、引数を確かめる。
    let far = |source: &Graph, dest: &Graph, filter: &GraphFilter| {
        dx.graph_filter_rect_blt(source, all, dest, 100, 0, filter)
    };

    for rect in [
        Rect::new(2, 0, 2, 4),
        Rect::new(0, 3, 4, 3),
        Rect::new(3, 0, 1, 4),
        Rect::new(0, 3, 4, 1),
    ] {
        assert_eq!(
            dx.graph_filter_rect_blt(&source, rect, &dest, 0, 0, &INVERT),
            image_error(ImageError::InvalidRect(rect)),
        );
    }

    assert_invalid(dx.graph_filter_blt(&cube, &dest, &INVERT), "source");
    assert_invalid(dx.graph_filter_blt(&source, &cube, &INVERT), "dest");
    assert_invalid(far(&cube, &dest, &INVERT), "source");
    assert_invalid(far(&source, &cube, &INVERT), "dest");
    let map = |map: &Graph| GraphFilter::GradientMap {
        map: map.clone(),
        reverse: false,
        premul_alpha: false,
    };
    let uv = |uv: &Graph| GraphFilter::YuvToRgb {
        uv: Some(uv.clone()),
        right_alpha: false,
    };
    assert_invalid(dx.graph_filter_blt(&source, &dest, &map(&cube)), "map");
    assert_invalid(far(&source, &dest, &uv(&cube)), "uv");

    let level = |gamma| GraphFilter::Level {
        min: 0,
        max: 255,
        gamma,
        after_min: 0,
        after_max: 255,
        premul_alpha: false,
    };
    assert_invalid(dx.graph_filter_blt(&source, &dest, &level(0)), "filter");
    assert_invalid(far(&source, &dest, &level(0)), "filter");
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for i in 0..8 {
            let mut values = [1.0; 8];
            values[i] = value;
            let [r, g, b, a, rest @ ..] = values;
            let scale = ColorF::new(r, g, b, a);
            let [r, g, b, a] = rest;
            let filter = GraphFilter::FloatColorScale {
                scale,
                pre_sub: ColorF::new(r, g, b, a),
            };
            assert_invalid(dx.graph_filter_blt(&source, &dest, &filter), "filter");
        }
    }
    for (width, height) in [(3, 4), (4, 3), (8, 4), (4, 8), (1, 3), (5, 4)] {
        let sub = graph_of(&dx, width, height, pattern);
        assert_invalid(dx.graph_filter_blt(&source, &dest, &uv(&sub)), "uv");
        assert_invalid(far(&source, &dest, &uv(&sub)), "uv");
    }

    for (source, dest, filter) in [
        (&foreign, &dest, INVERT),
        (&source, &foreign, INVERT),
        (&source, &dest, map(&foreign)),
        (&source, &dest, uv(&foreign)),
    ] {
        assert_eq!(
            dx.graph_filter_blt(source, dest, &filter),
            Err(Error::HandleOwnerMismatch),
        );
        assert_eq!(far(source, dest, &filter), Err(Error::HandleOwnerMismatch));
    }
    assert_eq!(
        dx.graph_filter(&foreign, &INVERT),
        Err(Error::HandleOwnerMismatch),
    );
    // 失敗しても、書き込み先は変わらない。
    assert_texture(&dx, &dest, |_, _| BACK);
}

#[test]
fn 最も小さいガンマ値と極端な引数でも失敗しない() {
    let _lock = common::lock();
    let dx = init(4, 4);
    for (gamma, middle) in [(1, 0), (u32::MAX, 255)] {
        let graph = graph_of(&dx, 3, 1, |x, _| {
            [[0, 0, 0, 9], [128, 128, 128, 9], [255, 255, 255, 9]][x as usize]
        });
        let filter = GraphFilter::Level {
            min: 0,
            max: 255,
            gamma,
            after_min: 0,
            after_max: 255,
            premul_alpha: false,
        };
        dx.graph_filter(&graph, &filter).unwrap();
        let expected = [
            [0, 0, 0, 9],
            [middle, middle, middle, 9],
            [255, 255, 255, 9],
        ];
        assert_eq!(mip_map_pixels(&dx, &graph, 0), expected);
    }
    for value in [i32::MIN, i32::MAX] {
        let filter = GraphFilter::Hsb {
            hue: HueType::Relative(value),
            saturation: value,
            bright: value,
            premul_alpha: false,
        };
        let graph = graph_of(&dx, 1, 1, pattern);
        dx.graph_filter(&graph, &filter).unwrap();
        let bright = if value < 0 { 0 } else { 255 };
        assert_eq!(
            mip_map_pixels(&dx, &graph, 0),
            [[bright, bright, bright, 40]]
        );
    }
}

#[test]
fn 描画の命令の回数に数えない() {
    let _lock = common::lock();
    let dx = init(4, 4);
    let source = graph_of(&dx, 4, 4, pattern);
    dx.graph_filter_blt(&source, DrawScreen::Back, &INVERT)
        .unwrap();
    dx.graph_filter(&source, &INVERT).unwrap();
    dx.draw_graph(0, 0, &source, false).unwrap();
    dx.screen_flip().unwrap();
    assert_eq!(dx.draw_call_count(), 1);
}

#[test]
fn 描画を使わない設定ではフィルターを使えない() {
    let _lock = common::lock();
    let other = init(4, 4);
    let graph = graph_of(&other, 4, 4, pattern);
    other.end().unwrap();

    let dx = common::builder().not_draw(true).init().unwrap();
    let disabled = Err(Error::Graphics(GraphicsError::Disabled));
    let rect = Rect::new(0, 0, 1, 1);
    assert_eq!(dx.graph_filter(&graph, &INVERT), disabled);
    assert_eq!(
        dx.graph_filter_blt(&graph, DrawScreen::Back, &INVERT),
        disabled
    );
    assert_eq!(
        dx.graph_filter_rect_blt(&graph, rect, DrawScreen::Back, 0, 0, &INVERT),
        disabled,
    );
    dx.set_graph_filter_blt_blend_mode(GraphFilterBltBlendMode::Alpha);
    assert_eq!(
        dx.graph_filter_blt_blend_mode(),
        GraphFilterBltBlendMode::Alpha
    );
}

/// 最初の面の最も大きいミップマップだけを、書き込み先にできる。
#[test]
fn 書き込み先の面とミップマップを確かめる() {
    let _lock = common::lock();
    let dx = init(8, 8);
    let source = graph_of(&dx, 4, 4, pattern);
    let options = draw_valid(ScreenOptions {
        alpha_channel: true,
        mip_levels: 2,
        ..Default::default()
    });
    let dest = dx.make_graph_with_options(4, 4, &options).unwrap();
    let blt = |surface, mip_level| {
        let target = GraphSurface {
            graph: dest.clone(),
            surface,
            mip_level,
        };
        dx.graph_filter_rect_blt(&source, Rect::new(0, 0, 4, 4), target, 0, 0, &INVERT)
    };
    assert_invalid(blt(0, 1), "dest");
    assert_invalid(blt(1, 0), "dest");
    assert_texture(&dx, &dest, |_, _| [0; 4]);
    blt(0, 0).unwrap();
    assert_texture(&dx, &dest, |x, y| inverted(pattern(x, y)));
}
