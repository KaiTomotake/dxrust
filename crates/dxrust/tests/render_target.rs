//! 描画先の設定、描画先にする画像、Zバッファの試験。
//!
//! 期待値は、原典の`DxGraphics.cpp`とヘッダーの説明、Direct3D 11の仕様から決めた。
//! `SetDrawZBuffer`と`CopyGraphZBufferImage`は、原典のDirect3D 11版が実装していないため、ヘッダーの説明に従う。

#![cfg(windows)]

mod common;

use std::time::{Duration, Instant};

use common::{
    TempDir,
    assert_pixels,
    graph::{Rgba, alpha_graph, base_image, clear, color, opaque_graph, screen},
};
use dxrust::{
    BaseImage,
    BlendMode,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    CompressedFormat,
    CoreError,
    DrawScreen,
    Dx,
    Error,
    Graph,
    GraphColorBitDepth,
    GraphDivision,
    GraphOptions,
    GraphicsError,
    ImageError,
    Matrix,
    MultiSample,
    Rect,
    ScreenOptions,
    SwapEffect,
    TextureFormat,
    TextureImage,
    TransColor,
    Vector,
    ZBufferBitDepth,
    testing::{
        compose,
        draw_screen_multi_sample,
        fill_z_buffer,
        presentation,
        read_back_graph_surface,
        read_back_z_buffer,
        z_buffer_settings,
    },
    windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{SendMessageW, WM_ACTIVATE},
    },
};

const BACK: Rgba = [9, 8, 7, 6];
const RED: Rgba = [200, 0, 40, 255];
const BLUE: Rgba = [40, 80, 120, 255];
const CLEAR: Rgba = [0; 4];
/// アルファのない画像の、何も描いていない画素。
const BLACK: Rgba = [0, 0, 0, 255];

const MSAA: MultiSample = MultiSample {
    samples: 4,
    quality: 0,
};

const BIT_DEPTHS: [ZBufferBitDepth; 3] = [
    ZBufferBitDepth::Bit16,
    ZBufferBitDepth::Bit24,
    ZBufferBitDepth::Bit32,
];

fn image_error<T>(error: ImageError) -> Result<T, Error> {
    Err(Error::Core(CoreError::Image(error)))
}

/// `name`の引数が不正なエラーか。
#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, expected: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, expected),
        result => panic!("引数のエラーにならない: {result:?}"),
    }
}

fn in_use<T>() -> Result<T, Error> {
    Err(Error::Graphics(GraphicsError::DrawScreenInUse))
}

fn channels(num: u8, channel_type: ChannelType) -> ChannelFormat {
    ChannelFormat::new(num, channel_type).unwrap()
}

fn draw_valid(screen: ScreenOptions) -> GraphOptions {
    GraphOptions {
        draw_valid: Some(screen),
        ..Default::default()
    }
}

fn make(dx: &Dx, width: u32, height: u32, screen: ScreenOptions) -> Graph {
    dx.make_graph_with_options(width, height, &draw_valid(screen))
        .unwrap()
}

fn solid(dx: &Dx, width: u32, height: u32, pixel: Rgba) -> Graph {
    opaque_graph(dx, width, &vec![pixel; (width * height) as usize])
}

/// 画素ごとに違う色。
fn pattern(x: u32, y: u32) -> Rgba {
    [
        (x * 31 + 10) as u8,
        (y * 37 + 20) as u8,
        (x * 7 + y * 11 + 5) as u8,
        255,
    ]
}

fn pattern_graph(dx: &Dx, width: u32, height: u32) -> Graph {
    let pixels: Vec<_> = (0..width * height)
        .map(|i| pattern(i % width, i / width))
        .collect();
    opaque_graph(dx, width, &pixels)
}

/// 描画先にできる画像の、最も大きいミップマップの画素を、左上から順に返す。形式は問わない。
fn pixels(dx: &Dx, graph: &Graph) -> Vec<Rgba> {
    surface_pixels(dx, graph, 0, 0)
}

fn surface_pixels(dx: &Dx, graph: &Graph, surface: u32, mip_map: u32) -> Vec<Rgba> {
    let image = read_back_graph_surface(dx, graph, surface, mip_map).unwrap();
    let (width, height) = (image.width() as i32, image.height() as i32);
    (0..width * height)
        .map(|i| {
            let pixel = image.get_pixel(i % width, i / width).unwrap();
            [pixel.r, pixel.g, pixel.b, pixel.a]
        })
        .collect()
}

#[track_caller]
fn assert_graph(dx: &Dx, graph: &Graph, expected: impl Fn(u32, u32) -> Rgba) {
    let (width, height) = dx.graph_size(graph).unwrap();
    let pixels = pixels(dx, graph);
    for y in 0..height {
        for x in 0..width {
            let pixel = pixels[(y * width + x) as usize];
            assert_eq!(pixel, expected(x, y), "画素({x}, {y})");
        }
    }
}

/// `x`と`y`が、`rect`の内側にあるか。
fn inside(rect: Rect, x: u32, y: u32) -> bool {
    rect.contains_point((x as i32, y as i32))
}

/// `(x, y)`の順に並ぶ、`width`の幅の値の添え字。
fn index(x: u32, y: u32, width: u32) -> usize {
    (y * width + x) as usize
}

/// メッセージをすぐに処理させる。
fn send(dx: &Dx, message: u32, wparam: usize) {
    let hwnd = dx.main_window_handle().unwrap();
    // SAFETY: ウィンドウはこのスレッドで作った。ポインターを含まないメッセージだけを送る。
    unsafe { SendMessageW(hwnd, message, Some(WPARAM(wparam)), Some(LPARAM(0))) };
}

#[test]
fn 画像に描いてから裏画面に描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(12, 10).init().unwrap();
    assert!(matches!(dx.draw_screen(), DrawScreen::Back));
    assert_eq!(dx.draw_screen_size(), (12, 10));
    clear(&dx, BACK);

    let source = pattern_graph(&dx, 3, 2);
    let graph = dx.make_screen(8, 6, false).unwrap();
    assert_eq!(dx.graph_size(&graph), Ok((8, 6)));
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(1));
    assert_eq!(dx.check_draw_valid_graph(&graph), Ok(true));
    assert_eq!(dx.check_draw_valid_graph(&source), Ok(false));
    assert_graph(&dx, &graph, |_, _| BLACK);

    // 裏画面にまだ描いていないものは、裏画面に描かれる。
    dx.draw_graph(9, 8, &source, false).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    assert!(matches!(dx.draw_screen(), DrawScreen::Graph(_)));
    assert_eq!(dx.draw_screen_size(), (8, 6));
    dx.draw_graph(6, 1, &source, false).unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert!(matches!(dx.draw_screen(), DrawScreen::Back));
    assert_eq!(dx.draw_screen_size(), (12, 10));

    let placed = |x: u32, y: u32, left: u32, top: u32| {
        (x >= left && x < left + 3 && y >= top && y < top + 2).then(|| pattern(x - left, y - top))
    };
    let drawn = |x, y| placed(x, y, 6, 1).unwrap_or(BLACK);
    assert_graph(&dx, &graph, drawn);
    dx.draw_graph(1, 2, &graph, true).unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        placed(x, y, 9, 8).unwrap_or_else(|| {
            if (1..9).contains(&x) && (2..8).contains(&y) {
                drawn(x - 1, y - 2)
            } else {
                BACK
            }
        })
    });

    // もう一度描画先にしても、内容は残る。値を渡しても設定できる。
    dx.set_draw_screen(graph.clone()).unwrap();
    dx.draw_graph(0, 4, &source, false).unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_graph(&dx, &graph, |x, y| {
        placed(x, y, 0, 4).unwrap_or_else(|| drawn(x, y))
    });
}

#[test]
fn アルファを持つ画像は透過して描ける() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 1).init().unwrap();
    let source = alpha_graph(&dx, 3, &[[250, 100, 50, 255], [100, 200, 40, 51], CLEAR]);
    let expected = [
        [250, 100, 50, 255],
        // 不透明度は51/255=0.2。
        [28, 48, 16, 51],
        [10, 10, 10, 0],
    ];
    for alpha in [true, false] {
        let graph = dx.make_screen(3, 1, alpha).unwrap();
        let format = if alpha {
            channels(4, ChannelType::U8).into()
        } else {
            ColorData::XRGB8
        };
        assert_eq!(
            dx.graph_texture_format(&graph),
            Ok(TextureFormat::Normal(format))
        );
        dx.set_draw_screen(&graph).unwrap();
        // アルファもそのまま書き込む。
        dx.set_draw_blend_mode(BlendMode::SrcColor, 255);
        dx.draw_graph(0, 0, &source, true).unwrap();
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
        dx.set_draw_screen(DrawScreen::Back).unwrap();

        for trans in [true, false] {
            clear(&dx, [10, 10, 10, 0]);
            dx.draw_graph(0, 0, &graph, trans).unwrap();
            let screen = screen(&dx);
            if alpha && trans {
                let rgb = |[r, g, b, _]: Rgba| [r, g, b];
                let pixel = |x| rgb(screen.pixel(x, 0));
                assert_eq!([0, 1, 2].map(pixel), expected.map(rgb));
            } else {
                let opaque = |[r, g, b, _]: Rgba| [r, g, b, 255];
                assert_pixels(&screen, |x, _| {
                    opaque([[250, 100, 50, 0], [100, 200, 40, 0], CLEAR][x as usize])
                });
            }
        }
    }
}

#[test]
fn 描画先の画像は入力に使えない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 4).init().unwrap();
    let source = solid(&dx, 4, 4, RED);
    let other = dx.make_screen(4, 4, false).unwrap();
    let normal = dx.make_graph(4, 4).unwrap();
    let rect = Rect::new(0, 0, 4, 4);
    for multi_sample in [MultiSample::default(), MSAA] {
        let screen_options = ScreenOptions {
            multi_sample,
            ..Default::default()
        };
        let graph = make(&dx, 4, 4, screen_options);
        dx.set_draw_screen(&graph).unwrap();
        dx.draw_graph(0, 0, &source, false).unwrap();
        assert_eq!(dx.draw_graph(0, 0, &graph, false), in_use());
        assert_eq!(dx.draw_graph_f(0.0, 0.0, &graph.clone(), true), in_use());
        assert_eq!(
            dx.blt_draw_valid_graph(&graph, rect, 0, 0, &other),
            in_use()
        );
        assert_eq!(
            dx.blt_draw_valid_graph(&graph, rect, 0, 0, &normal),
            in_use()
        );
        // 失敗しても、描画先には影響しない。別の画像は使える。
        dx.draw_graph(2, 0, &other, false).unwrap();
        assert_graph(&dx, &graph, |x, _| if x < 2 { RED } else { BLACK });

        dx.set_draw_screen(DrawScreen::Back).unwrap();
        assert_eq!(dx.draw_graph(0, 0, &graph, false), Ok(()));
        assert_eq!(dx.blt_draw_valid_graph(&graph, rect, 0, 0, &normal), Ok(()));
        assert_pixels(&screen(&dx), |x, _| if x < 2 { RED } else { BLACK });
        // 描き終えてから、描画先にする。描いた結果は、以前の内容になる。
        dx.draw_graph(0, 0, &graph, false).unwrap();
        dx.set_draw_screen(&graph).unwrap();
        clear(&dx, BLUE);
        assert_pixels(&screen(&dx), |x, _| if x < 2 { RED } else { BLACK });
        assert_graph(&dx, &graph, |_, _| BLUE);
        dx.set_draw_screen(DrawScreen::Back).unwrap();
    }
}

#[test]
fn 描画先にできない画像と別のdxの画像は拒否する() {
    let _lock = common::lock();
    let old = common::builder().init().unwrap();
    let foreign = old.make_screen(4, 4, false).unwrap();
    // 描画先とZバッファに設定したまま終了できる。
    old.set_draw_screen(&foreign).unwrap();
    old.set_draw_z_buffer(Some(&foreign)).unwrap();
    old.end().unwrap();

    let dx = common::builder().graph_mode(4, 4).init().unwrap();
    let normal = dx.make_graph(4, 4).unwrap();
    let target = dx.make_screen(4, 4, false).unwrap();
    let no_z = make(
        &dx,
        4,
        4,
        ScreenOptions {
            z_buffer: None,
            ..Default::default()
        },
    );
    dx.set_draw_screen(&target).unwrap();

    assert_invalid(dx.set_draw_screen(&normal), "draw_screen");
    assert_invalid(dx.set_draw_z_buffer(Some(&normal)), "graph");
    assert_invalid(dx.set_draw_z_buffer(Some(&no_z)), "graph");
    assert_invalid(
        dx.set_use_graph_z_buffer(&normal, Some(ZBufferBitDepth::Bit16)),
        "graph",
    );
    assert_invalid(dx.copy_graph_z_buffer_image(&normal, &target), "dest");
    assert_invalid(dx.copy_graph_z_buffer_image(&target, &normal), "source");
    assert_invalid(dx.copy_graph_z_buffer_image(&no_z, &target), "dest");
    assert_invalid(dx.copy_graph_z_buffer_image(&target, &no_z), "source");

    let mismatch = Error::HandleOwnerMismatch;
    let rect = Rect::new(0, 0, 1, 1);
    assert_eq!(dx.set_draw_screen(&foreign), Err(mismatch.clone()));
    assert_eq!(dx.set_draw_z_buffer(Some(&foreign)), Err(mismatch.clone()));
    assert_eq!(dx.check_draw_valid_graph(&foreign), Err(mismatch.clone()));
    assert_eq!(
        dx.set_use_graph_z_buffer(&foreign, None),
        Err(mismatch.clone())
    );
    for (first, second) in [(&foreign, &normal), (&normal, &foreign)] {
        assert_eq!(
            dx.blt_draw_valid_graph(first, rect, 0, 0, second),
            Err(mismatch.clone())
        );
    }
    for (first, second) in [(&foreign, &target), (&target, &foreign)] {
        assert_eq!(
            dx.copy_graph_z_buffer_image(first, second),
            Err(mismatch.clone())
        );
    }
    // 失敗したときは、描画先は変わらない。
    clear(&dx, BLUE);
    assert_graph(&dx, &target, |_, _| BLUE);
}

#[test]
fn 描画先の画像は破棄しても残る() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 4).init().unwrap();
    let source = solid(&dx, 4, 4, RED);
    let graph = dx.make_screen(4, 4, false).unwrap();
    assert_eq!(dx.graph_num(), 2);
    dx.set_draw_screen(&graph).unwrap();
    drop(graph);
    assert_eq!(dx.graph_num(), 2);
    dx.draw_graph(0, 0, &source, false).unwrap();
    let DrawScreen::Graph(graph) = dx.draw_screen() else {
        panic!("描画先が変わった");
    };
    assert_graph(&dx, &graph, |_, _| RED);
    drop(graph);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_eq!(dx.graph_num(), 1);

    let graph = dx.make_screen(4, 4, false).unwrap();
    dx.set_draw_z_buffer(Some(&graph)).unwrap();
    drop(graph);
    assert_eq!(dx.graph_num(), 2);
    dx.set_draw_z_buffer(None).unwrap();
    assert_eq!(dx.graph_num(), 1);
}

#[test]
fn 描画先の全体と一部を消す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    clear(&dx, BACK);
    for multi_sample in [MultiSample::default(), MSAA] {
        for (channel_type, blank) in [(ChannelType::U8, BLACK), (ChannelType::U16, CLEAR)] {
            let screen_options = ScreenOptions {
                multi_sample,
                channel_format: channels(4, channel_type),
                ..Default::default()
            };
            let graph = make(&dx, 6, 5, screen_options);
            dx.set_draw_screen(&graph).unwrap();
            let rect = Rect::new(4, 1, 9, 3);
            let [r, g, b, a] = RED;
            dx.set_background_color(r, g, b, a);
            dx.clear_draw_screen_rect(rect).unwrap();
            dx.clear_draw_screen_rect(Rect::new(6, 0, 8, 5)).unwrap();
            assert_graph(
                &dx,
                &graph,
                |x, y| {
                    if inside(rect, x, y) { RED } else { blank }
                },
            );
            clear(&dx, BLUE);
            assert_graph(&dx, &graph, |_, _| BLUE);
            dx.set_draw_screen(DrawScreen::Back).unwrap();
        }
    }
    assert_pixels(&screen(&dx), |_, _| BACK);
}

#[test]
fn 描く範囲は描画先ごとに決まる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(6, 4).init().unwrap();
    let source = solid(&dx, 10, 10, RED);
    let graph = dx.make_screen(8, 3, false).unwrap();
    let draw = || {
        clear(&dx, BLUE);
        dx.draw_graph(0, 0, &source, false).unwrap();
    };
    let assert_area = |expected: Rect| {
        draw();
        assert_eq!(dx.draw_area(), expected);
        let expected = |x, y| if inside(expected, x, y) { RED } else { BLUE };
        match dx.draw_screen() {
            DrawScreen::Graph(graph) => assert_graph(&dx, &graph, expected),
            _ => assert_pixels(&screen(&dx), expected),
        }
    };

    assert!(dx.use_set_draw_screen_setting_reset());
    dx.set_draw_area(Rect::new(1, 1, 4, 3));
    assert_area(Rect::new(1, 1, 4, 3));
    dx.set_draw_screen(&graph).unwrap();
    assert_area(Rect::new(0, 0, 8, 3));
    // 画像の大きさで切り捨てる。
    dx.set_draw_area(Rect::new(7, 9, -2, 1));
    assert_area(Rect::new(0, 1, 7, 3));
    // 同じ描画先を設定しても、描く範囲は戻る。
    dx.set_draw_screen(&graph).unwrap();
    assert_area(Rect::new(0, 0, 8, 3));

    // 戻さない設定では、切り捨てる前の範囲を、新しい描画先に合わせる。
    dx.set_use_set_draw_screen_setting_reset(false);
    assert!(!dx.use_set_draw_screen_setting_reset());
    dx.set_draw_area(Rect::new(2, 1, 20, 20));
    assert_area(Rect::new(2, 1, 8, 3));
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_area(Rect::new(2, 1, 6, 4));
    // 新しい描画先の外側だけの範囲では、何も描かない。
    dx.set_draw_screen(&graph).unwrap();
    dx.set_draw_area(Rect::new(6, 0, 8, 3));
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert!(dx.draw_area().is_empty());
    draw();
    assert_pixels(&screen(&dx), |_, _| BLUE);
    // 範囲を設定していなければ、新しい描画先の全体になる。
    dx.set_draw_area_full();
    dx.set_draw_screen(&graph).unwrap();
    assert_area(Rect::new(0, 0, 8, 3));
}

#[test]
fn 画像を描画先にしたまま画面の大きさを変える() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(200, 100).init().unwrap();
    let source = solid(&dx, 4, 4, RED);
    let graph = dx.make_screen(4, 4, false).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    dx.set_draw_area(Rect::new(1, 0, 4, 4));
    dx.draw_graph(0, 0, &source, false).unwrap();
    dx.set_graph_mode(210, 110).unwrap();
    // 描画先、描く範囲、まだ描いていないものは、変わらない。
    assert_eq!(dx.draw_screen_size(), (4, 4));
    assert_eq!(dx.draw_area(), Rect::new(1, 0, 4, 4));
    assert_graph(&dx, &graph, |x, _| if x >= 1 { RED } else { BLACK });
    assert_pixels(&screen(&dx), |_, _| CLEAR);

    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_eq!(dx.draw_screen_size(), (210, 110));
    clear(&dx, BLUE);
    assert_pixels(&screen(&dx), |_, _| BLUE);
    assert_eq!(screen(&dx).width, 210);
    dx.set_draw_area(Rect::new(1, 0, 4, 4));
    dx.set_graph_mode(200, 100).unwrap();
    assert_eq!(dx.draw_area(), Rect::new(0, 0, 200, 100));
}

#[test]
fn 表画面を描画先にしたまま画面の大きさを変える() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(200, 100).init().unwrap();
    dx.set_draw_screen(DrawScreen::Front).unwrap();
    clear(&dx, BLUE);
    dx.set_draw_area(Rect::new(1, 2, 3, 4));
    dx.set_graph_mode(210, 110).unwrap();
    assert!(matches!(dx.draw_screen(), DrawScreen::Front));
    assert_eq!(dx.draw_screen_size(), (210, 110));
    assert_eq!(dx.draw_area(), Rect::new(0, 0, 210, 110));
    // 新しい裏画面に描く。
    clear(&dx, RED);
    let screen = screen(&dx);
    assert_eq!((screen.width, screen.height), (210, 110));
    assert_pixels(&screen, |_, _| RED);
}

#[test]
fn 画面の大きさを変えても画面の設定は残る() {
    let _lock = common::lock();
    let dx = common::builder()
        .graph_mode(200, 100)
        .z_buffer_bit_depth(ZBufferBitDepth::Bit32)
        .full_scene_anti_aliasing_mode(MSAA)
        .init()
        .unwrap();
    dx.set_graph_mode(210, 110).unwrap();
    assert_eq!(draw_screen_multi_sample(&dx), Ok(MSAA));
    assert_eq!(
        z_buffer_settings(&dx),
        Ok(Some((ZBufferBitDepth::Bit32, MSAA)))
    );
    drop(dx);

    let dx = common::builder()
        .graph_mode(200, 100)
        .z_buffer_bit_depth(ZBufferBitDepth::Bit32)
        .init()
        .unwrap();
    dx.set_graph_mode(210, 110).unwrap();
    assert_eq!(
        read_back_z_buffer(&dx),
        Ok(Some(vec![1.0_f32.to_bits(); 210 * 110]))
    );
}

#[test]
fn 画像が描画先でも裏画面を表示する() {
    let _lock = common::lock();
    let dx = common::builder()
        .graph_mode(200, 100)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    clear(&dx, BLUE);
    let graph = dx.make_screen(30, 20, false).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    clear(&dx, RED);
    for _ in 0..2 {
        dx.screen_flip().unwrap();
    }
    let shown = presentation(&dx).unwrap().image;
    assert_eq!((shown.width, shown.height), (200, 100));
    assert_pixels(&shown, |_, _| BLUE);
    assert_eq!(dx.draw_screen_size(), (30, 20));
    assert_graph(&dx, &graph, |_, _| RED);
}

#[test]
fn 画像が描画先でも利用者の画像を画面の大きさで表示する() {
    let _lock = common::lock();
    let dx = common::builder()
        .graph_mode(200, 100)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    let graph = dx.make_screen(30, 20, false).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    for (width, height) in [(200, 100), (220, 110)] {
        dx.set_graph_mode(width, height).unwrap();
        let mut image = BaseImage::new(width, height, ColorData::XRGB8).unwrap();
        image.fill(color(BLUE));
        for _ in 0..2 {
            dx.screen_flip_user_screen_image(&image).unwrap();
        }
        let shown = presentation(&dx).unwrap().image;
        assert_eq!(shown.pixels[0], BLUE, "{width}");
        assert_eq!(dx.draw_screen_size(), (30, 20));
        let image = BaseImage::new(30, 20, ColorData::XRGB8).unwrap();
        assert_invalid(dx.screen_flip_user_screen_image(&image), "image");
    }
}

#[test]
fn シャドウマップに描いている間は表画面を表示しない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(200, 100).init().unwrap();
    let map = dx.make_shadow_map(16, 16).unwrap();
    send(&dx, WM_ACTIVATE, 1);
    dx.set_draw_screen(DrawScreen::Front).unwrap();
    let count = || presentation(&dx).unwrap().present_count;
    let wait = |until: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !until() {
            assert_eq!(dx.process_message(), Ok(true));
            assert!(start.elapsed() < Duration::from_secs(20), "表示しない");
        }
    };
    let before = count();
    wait(&|| count() > before);
    dx.shadow_map_draw(&map, || {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(100) {
            dx.process_message()?;
        }
        Ok(())
    })
    .unwrap();
    // 描き終えると、続けて表示する。
    let before = count();
    wait(&|| count() > before);
    dx.end().unwrap();
}

#[test]
fn 表画面に描いたものは反転しなくても表示する() {
    let _lock = common::lock();
    let dx = common::builder()
        .graph_mode(200, 100)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    let count = || presentation(&dx).unwrap().present_count;
    let run = |time| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(time) {
            assert_eq!(dx.process_message(), Ok(true));
        }
    };
    send(&dx, WM_ACTIVATE, 1);
    assert_eq!(dx.process_message(), Ok(true));

    // 裏画面では、表示しない。
    let before = count();
    run(100);
    assert_eq!(count(), before);

    dx.set_draw_screen(DrawScreen::Front).unwrap();
    assert!(matches!(dx.draw_screen(), DrawScreen::Front));
    assert_eq!(dx.draw_screen_size(), (200, 100));
    assert_eq!(count(), before);
    clear(&dx, RED);
    let start = Instant::now();
    // 2枚のバッファの両方に、同じ内容を表示するまで待つ。
    while count() < before + 2 {
        assert_eq!(dx.process_message(), Ok(true));
        assert!(start.elapsed() < Duration::from_secs(20), "表示しない");
    }
    // `start`は描画先を替えた後なので、1回目の間隔は少し短い。2回目は、必ず32ミリ秒以上空く。
    assert!(start.elapsed() >= Duration::from_millis(32));
    assert_pixels(&presentation(&dx).unwrap().image, |_, _| RED);
    // 描く先は裏画面と同じなので、裏画面からも読める。
    assert_pixels(&screen(&dx), |_, _| RED);

    // 非アクティブの間は、表示しない。
    send(&dx, WM_ACTIVATE, 0);
    let before = count();
    run(100);
    assert_eq!(count(), before);

    // 替えるときに、最後に描いたものを表示する。
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_eq!(count(), before + 1);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_eq!(count(), before + 1);
    send(&dx, WM_ACTIVATE, 1);
    run(100);
    assert_eq!(count(), before + 1);
}

#[test]
fn 成分の数と型を選んで画像を作る() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let source = [51, 102, 204, 153];
    let white = solid(&dx, 1, 1, [255; 4]);
    for channel_type in [
        ChannelType::U8,
        ChannelType::U16,
        ChannelType::F16,
        ChannelType::F32,
    ] {
        for num in [1, 2, 4] {
            let format = channels(num, channel_type);
            let screen_options = ScreenOptions {
                alpha_channel: true,
                channel_format: format,
                ..Default::default()
            };
            let graph = make(&dx, 1, 1, screen_options);
            assert_eq!(
                dx.graph_texture_format(&graph),
                Ok(TextureFormat::Normal(format.into()))
            );
            let read = || {
                let image = read_back_graph_surface(&dx, &graph, 0, 0).unwrap();
                let ColorF { r, g, b, a } = image.get_pixel_f(0, 0).unwrap();
                [r, g, b, a].map(f64::from)
            };
            // 段階の幅か、浮動小数点数の相対誤差。8ビットと16ビットの整数では、値を正確に表せる。
            let assert_near = |expected: [f64; 4]| {
                let error: f64 = match channel_type {
                    ChannelType::U8 | ChannelType::U16 | ChannelType::F32 => 1e-6,
                    ChannelType::F16 => 1.0 / 1024.0,
                };
                for (i, (value, expected)) in read().into_iter().zip(expected).enumerate() {
                    // ない成分は、最大値とみなす。
                    let expected = if i < usize::from(num) { expected } else { 1.0 };
                    assert!(
                        (value - expected).abs() <= error * expected.max(1.0),
                        "{format:?} 成分{i}: {value} {expected}"
                    );
                }
            };
            dx.set_draw_screen(&graph).unwrap();
            clear(&dx, source);
            assert_near(source.map(|value| f64::from(value) / 255.0));
            // 小数の画像だけが、1.0より明るい色を残す。
            dx.set_draw_blend_mode(BlendMode::Add, 255);
            for _ in 0..2 {
                dx.draw_graph(0, 0, &white, false).unwrap();
            }
            dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
            let float = matches!(channel_type, ChannelType::F16 | ChannelType::F32);
            assert_near(source.map(|value| {
                let value = f64::from(value) / 255.0 + 2.0;
                if float { value } else { 1.0 }
            }));

            // 入力に使うと、ない色の成分は0、ないアルファは1になる。
            clear(&dx, source);
            dx.set_draw_screen(DrawScreen::Back).unwrap();
            dx.draw_graph(0, 0, &graph, false).unwrap();
            let [r, g, b, _] = source;
            let expected = match num {
                1 => [r, 0, 0, 255],
                2 => [r, g, 0, 255],
                _ => [r, g, b, 255],
            };
            assert_pixels(&screen(&dx), |_, _| expected);
        }
    }
    // 3成分は、4成分とみなす。
    let graph = make(
        &dx,
        1,
        1,
        ScreenOptions {
            channel_format: channels(3, ChannelType::F32),
            ..Default::default()
        },
    );
    assert_eq!(
        dx.graph_texture_format(&graph),
        Ok(TextureFormat::Normal(channels(4, ChannelType::F32).into()))
    );
}

#[test]
fn 描画先を16ビットの画像にする() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 2).init().unwrap();
    let options = GraphOptions {
        color_bit_depth: GraphColorBitDepth::Bit16,
        ..draw_valid(ScreenOptions::default())
    };
    let graph = dx.make_graph_with_options(2, 2, &options).unwrap();
    assert_eq!(
        dx.graph_texture_format(&graph),
        Ok(TextureFormat::Normal(ColorData::R5G6B5))
    );
    dx.set_draw_screen(&graph).unwrap();
    // 赤と青は31段階の10と21、緑は63段階の30に近い値。8ビットに戻すと、段階*255/31か段階*255/63になる。
    clear(&dx, [82, 121, 173, 255]);
    assert_graph(&dx, &graph, |_, _| [82, 121, 172, 255]);
}

#[test]
fn 画像の設定の異常を拒否する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    for (width, height) in [(0, 1), (1, 0), (16385, 1), (1, 16385)] {
        assert_eq!(
            dx.make_screen(width, height, true).map(|_| ()),
            image_error(ImageError::InvalidSize { width, height })
        );
    }
    // 幅8なら、8、4、2、1の4つまで作れる。
    for mip_levels in 0..7 {
        let options = draw_valid(ScreenOptions {
            mip_levels,
            ..Default::default()
        });
        let result = dx
            .make_graph_with_options(5, 8, &options)
            .map(|graph| dx.graph_mipmap_count(&graph).unwrap());
        let expected = if (1..=4).contains(&mip_levels) {
            Ok(mip_levels)
        } else {
            image_error(ImageError::InvalidMipMapCount(mip_levels))
        };
        assert_eq!(result, expected);
    }
    // 大きさの上限。
    let graph = make(
        &dx,
        16384,
        1,
        ScreenOptions {
            mip_levels: 15,
            z_buffer: None,
            ..Default::default()
        },
    );
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(15));
}

#[test]
fn 描画の後に小さいミップマップを作り直す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 4).init().unwrap();
    for multi_sample in [MultiSample::default(), MSAA] {
        let screen_options = ScreenOptions {
            alpha_channel: true,
            mip_levels: 3,
            multi_sample,
            ..Default::default()
        };
        let graph = make(&dx, 8, 4, screen_options);
        let assert_mip_maps = |expected: Rgba| {
            for (mip_map, count) in [(0, 32), (1, 8), (2, 2)] {
                assert_eq!(
                    surface_pixels(&dx, &graph, 0, mip_map),
                    vec![expected; count],
                    "{multi_sample:?} {mip_map}"
                );
            }
        };
        assert_mip_maps(CLEAR);
        for color in [RED, BLUE] {
            dx.set_draw_screen(&graph).unwrap();
            dx.draw_graph(0, 0, &solid(&dx, 8, 4, color), false)
                .unwrap();
            dx.set_draw_screen(DrawScreen::Back).unwrap();
            assert_mip_maps(color);
        }
        dx.fill_graph(&graph, color([1, 2, 3, 4])).unwrap();
        assert_mip_maps([1, 2, 3, 4]);
        let source = solid(&dx, 8, 4, RED);
        dx.blt_draw_valid_graph(&source, Rect::new(0, 0, 8, 4), 0, 0, &graph)
            .unwrap();
        assert_mip_maps(RED);
    }
}

#[test]
fn キューブマップでは最初の面に描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 4).init().unwrap();
    let options = GraphOptions {
        cube_map: true,
        // キューブマップでは、マルチサンプルは使わない。
        ..draw_valid(ScreenOptions {
            multi_sample: MSAA,
            ..Default::default()
        })
    };
    let graph = dx.make_graph_with_options(4, 4, &options).unwrap();
    let source = pattern_graph(&dx, 4, 4);
    dx.set_draw_screen(&graph).unwrap();
    assert_eq!(draw_screen_multi_sample(&dx), Ok(MultiSample::default()));
    dx.draw_graph(0, 0, &source, false).unwrap();
    // 色とZバッファの両方に、同時に書き込める。
    let rect = Rect::new(1, 0, 3, 2);
    dx.set_background_color(RED[0], RED[1], RED[2], RED[3]);
    fill_z_buffer(&dx, Rect::new(0, 0, 4, 4), 0.0).unwrap();
    dx.clear_draw_screen_rect(rect).unwrap();
    let z = read_back_z_buffer(&dx).unwrap().unwrap();
    for y in 0..4 {
        for x in 0..4 {
            let expected = if inside(rect, x, y) { 0xFFFF } else { 0 };
            assert_eq!(z[index(x, y, 4)], expected);
        }
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_graph(&dx, &graph, |x, y| {
        if inside(rect, x, y) {
            RED
        } else {
            pattern(x, y)
        }
    });
    for surface in 1..6 {
        assert_eq!(surface_pixels(&dx, &graph, surface, 0), [BLACK; 16]);
    }
    dx.fill_graph(&graph, color(RED)).unwrap();
    for surface in 0..6 {
        assert_eq!(surface_pixels(&dx, &graph, surface, 0), [RED; 16]);
    }

    let flat = dx.make_screen(4, 4, false).unwrap();
    let rect = Rect::new(0, 0, 4, 4);
    assert_invalid(dx.blt_draw_valid_graph(&graph, rect, 0, 0, &flat), "source");
    assert_invalid(dx.blt_draw_valid_graph(&flat, rect, 0, 0, &graph), "dest");
    assert_invalid(dx.draw_graph(0, 0, &graph, false), "graph");
}

#[test]
fn マルチサンプルでは縁を平均する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(6, 5).init().unwrap();
    let source = solid(&dx, 2, 2, RED);
    // 4サンプルの標準の配置では、画素の中心の左右と上下に、2つずつサンプルがある。
    let middle = [120, 40, 80, 255];
    for alpha_channel in [false, true] {
        let screen_options = ScreenOptions {
            alpha_channel,
            multi_sample: MSAA,
            ..Default::default()
        };
        let graph = make(&dx, 6, 5, screen_options);
        dx.set_draw_screen(&graph).unwrap();
        assert_eq!(draw_screen_multi_sample(&dx), Ok(MSAA));
        for (x, y) in [(1.5, 1.0), (1.0, 1.5), (1.0, 1.0)] {
            clear(&dx, BLUE);
            dx.draw_graph_f(x, y, &source, false).unwrap();
            let coverage = |position: u32, start: f32| {
                let position = position as f32;
                (position + 1.0).min(start + 2.0) - position.max(start)
            };
            let expected = |px, py| match (coverage(px, x), coverage(py, y)) {
                (1.0, 1.0) => RED,
                (0.5, 1.0) | (1.0, 0.5) => middle,
                _ => BLUE,
            };
            assert_graph(&dx, &graph, expected);
            // 描画先を替えるだけで、入力に使える。
            dx.set_draw_screen(DrawScreen::Back).unwrap();
            dx.draw_graph(0, 0, &graph, false).unwrap();
            assert_pixels(&screen(&dx), expected);
            dx.set_draw_screen(&graph).unwrap();
        }
    }
    // 使わなければ、中心が入る画素だけに描く。中心がちょうど左の縁にある画素は含む。
    let graph = dx.make_screen(6, 5, false).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    assert_eq!(draw_screen_multi_sample(&dx), Ok(MultiSample::default()));
    clear(&dx, BLUE);
    dx.draw_graph_f(1.5, 1.0, &source, false).unwrap();
    let rect = Rect::new(1, 1, 3, 3);
    assert_graph(
        &dx,
        &graph,
        |x, y| {
            if inside(rect, x, y) { RED } else { BLUE }
        },
    );
}

#[test]
fn 画面にマルチサンプルを使う() {
    let _lock = common::lock();
    let dx = common::builder()
        .graph_mode(200, 100)
        .full_scene_anti_aliasing_mode(MSAA)
        .init()
        .unwrap();
    assert_eq!(draw_screen_multi_sample(&dx), Ok(MSAA));
    let source = solid(&dx, 2, 2, RED);
    for (width, height) in [(200, 100), (210, 110)] {
        // 大きさを変えても、設定は残る。
        dx.set_graph_mode(width, height).unwrap();
        assert_eq!(draw_screen_multi_sample(&dx), Ok(MSAA));
        clear(&dx, BLUE);
        let rect = Rect::new(10, 0, 12, 3);
        dx.set_background_color(1, 2, 3, 4);
        dx.clear_draw_screen_rect(rect).unwrap();
        dx.draw_graph_f(1.5, 1.0, &source, false).unwrap();
        let expected = |x, y| match (x, y) {
            (1 | 3, 1 | 2) => [120, 40, 80, 255],
            (2, 1 | 2) => RED,
            _ if inside(rect, x, y) => [1, 2, 3, 4],
            _ => BLUE,
        };
        assert_pixels(&screen(&dx), expected);
        // 表示にも、平均した結果を使う。
        assert_pixels(&compose(&dx, width, height, true).unwrap(), expected);
        assert_eq!(dx.screen_flip(), Ok(()));
    }
}

#[test]
fn マルチサンプルの設定を使える範囲に下げる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 4).init().unwrap();
    let default = ScreenOptions::default();
    let quality = |samples| dx.multi_sample_quality(samples, &default).unwrap();
    assert_eq!(quality(0), None);
    assert_eq!(quality(1), Some(0));
    assert_eq!(quality(17), None);
    assert_eq!(quality(u32::MAX), None);
    // 機能レベル10.1以上では、必ず4サンプルを使える。
    assert!(quality(4).is_some());

    for (samples, requested) in [
        (0, 0),
        (1, 5),
        (3, 0),
        (4, 1000),
        (7, 1000),
        (16, 0),
        (u32::MAX, u32::MAX),
    ] {
        let screen_options = ScreenOptions {
            multi_sample: MultiSample {
                samples,
                quality: requested,
            },
            ..Default::default()
        };
        let graph = make(&dx, 4, 4, screen_options);
        dx.set_draw_screen(&graph).unwrap();
        let expected = (2..=samples.min(16))
            .rev()
            .find_map(|samples| {
                Some(MultiSample {
                    samples,
                    quality: requested.min(quality(samples)?),
                })
            })
            .unwrap_or_default();
        assert_eq!(draw_screen_multi_sample(&dx), Ok(expected));
        if samples >= 4 {
            assert!(expected.samples >= 4);
        }
    }
}

#[test]
fn zバッファの値はビット数ごとに決まる() {
    let _lock = common::lock();
    // 0.25に、段階の数を掛けて四捨五入した値。
    let quarter = |bit_depth| match bit_depth {
        ZBufferBitDepth::Bit16 => (16384, 0xFFFF),
        ZBufferBitDepth::Bit24 => (4_194_304, 0xFF_FFFF),
        ZBufferBitDepth::Bit32 => (0.25_f32.to_bits(), 1.0_f32.to_bits()),
    };
    for bit_depth in BIT_DEPTHS {
        let dx = common::builder()
            .graph_mode(4, 3)
            .z_buffer_bit_depth(bit_depth)
            .init()
            .unwrap();
        let screen_options = ScreenOptions {
            z_buffer: Some(bit_depth),
            ..Default::default()
        };
        // 画面とは大きさが違うので、画像専用のZバッファを使う。
        let graph = make(&dx, 5, 6, screen_options);
        for (draw_screen, (width, height)) in [
            (DrawScreen::Back, (4, 3)),
            (DrawScreen::Graph(graph.clone()), (5, 6)),
        ] {
            dx.set_draw_screen(draw_screen).unwrap();
            clear(&dx, BLUE);
            let (near, far) = quarter(bit_depth);
            let assert_z = |expected: &dyn Fn(u32, u32) -> u32| {
                let values = read_back_z_buffer(&dx).unwrap().unwrap();
                assert_eq!(values.len(), (width * height) as usize);
                for y in 0..height {
                    for x in 0..width {
                        let value = values[index(x, y, width)];
                        assert_eq!(value, expected(x, y), "{bit_depth:?} ({x}, {y})");
                    }
                }
            };
            assert_z(&|_, _| far);
            let all = Rect::new(0, 0, 100, 100);
            fill_z_buffer(&dx, all, 0.25).unwrap();
            assert_z(&|_, _| near);

            // 一部だけを消す。はみ出す部分は無視する。
            let rect = Rect::new(2, 1, 9, 2);
            dx.clear_draw_screen_z_buffer_rect(rect).unwrap();
            dx.clear_draw_screen_z_buffer_rect(Rect::new(-5, -5, 0, 0))
                .unwrap();
            let partial = |x, y| if inside(rect, x, y) { far } else { near };
            assert_z(&partial);
            dx.clear_draw_screen_z_buffer().unwrap();
            assert_z(&|_, _| far);

            // 画面を消すと、Zバッファも消える。
            fill_z_buffer(&dx, all, 0.25).unwrap();
            dx.set_background_color(RED[0], RED[1], RED[2], RED[3]);
            dx.clear_draw_screen_rect(rect).unwrap();
            assert_z(&partial);
            // Zバッファだけを消す関数は、色を変えない。
            let colors = |x, y| if inside(rect, x, y) { RED } else { BLUE };
            match dx.draw_screen() {
                DrawScreen::Graph(graph) => assert_graph(&dx, &graph, colors),
                _ => assert_pixels(&screen(&dx), colors),
            }
            dx.clear_draw_screen().unwrap();
            assert_z(&|_, _| far);
        }
    }
}

/// 現在の描画先のZバッファ全体が同じ値なら、それを返す。
fn uniform_z(dx: &Dx) -> Option<u32> {
    let values = read_back_z_buffer(dx).unwrap()?;
    assert!(values.iter().all(|value| *value == values[0]));
    Some(values[0])
}

#[test]
fn 描画先に合うzバッファを選ぶ() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 3).init().unwrap();
    let with = |width, z_buffer, multi_sample| {
        let screen_options = ScreenOptions {
            z_buffer,
            multi_sample,
            ..Default::default()
        };
        make(&dx, width, 3, screen_options)
    };
    let bit16 = Some(ZBufferBitDepth::Bit16);
    let single = MultiSample::default();
    let graph = with(4, bit16, single);
    let selected = with(4, bit16, single);
    let without = with(4, None, single);
    let other_size = with(5, None, single);
    let other_sample = with(4, None, MSAA);
    let other_selected = with(5, bit16, single);
    let sample_selected = with(4, bit16, MSAA);

    // 描画先ごとに、違う値を書き込む。0、1/5、2/5、3/5は、どれも65535段階で正確に表せる。
    let all = Rect::new(0, 0, 9, 9);
    let fill = |draw_screen: DrawScreen, depth| {
        dx.set_draw_screen(draw_screen).unwrap();
        fill_z_buffer(&dx, all, depth).unwrap();
    };
    const MAIN: u32 = 0;
    const GRAPH: u32 = 13107;
    const SELECTED: u32 = 26214;
    const OTHER: u32 = 39321;
    fill(DrawScreen::Back, 0.0);
    fill((&graph).into(), 0.2);
    fill((&selected).into(), 0.4);
    fill((&other_selected).into(), 0.6);

    let z = |draw_screen: DrawScreen| {
        dx.set_draw_screen(draw_screen).unwrap();
        uniform_z(&dx)
    };
    let assert_default = || {
        assert_eq!(z(DrawScreen::Back), Some(MAIN));
        assert_eq!(z(DrawScreen::Front), Some(MAIN));
        assert_eq!(z((&graph).into()), Some(GRAPH));
        // 専用のZバッファがなければ、大きさとサンプル数が同じ画面のものを使う。
        assert_eq!(z((&without).into()), Some(MAIN));
        assert_eq!(z((&other_size).into()), None);
        dx.set_draw_screen(&other_sample).unwrap();
        assert_eq!(read_back_z_buffer(&dx), Ok(None));
    };
    assert_default();
    // Zバッファがなくても、消す関数は失敗しない。
    dx.set_draw_screen(&other_size).unwrap();
    assert_eq!(dx.clear_draw_screen_z_buffer(), Ok(()));
    assert_eq!(dx.clear_draw_screen_z_buffer_rect(all), Ok(()));
    clear(&dx, BLUE);
    assert_graph(&dx, &other_size, |_, _| BLUE);

    // 指定したZバッファは、描画先を替えても使い続ける。
    dx.set_draw_z_buffer(Some(&selected)).unwrap();
    for draw_screen in [
        DrawScreen::Back,
        (&graph).into(),
        (&without).into(),
        (&selected).into(),
    ] {
        assert_eq!(z(draw_screen), Some(SELECTED));
    }
    // 大きさかサンプル数が違う描画先では、使わない。
    assert_eq!(z((&other_size).into()), None);
    dx.set_draw_z_buffer(Some(&other_selected)).unwrap();
    assert_eq!(z((&other_size).into()), Some(OTHER));
    assert_eq!(z((&graph).into()), Some(GRAPH));
    assert_eq!(z(DrawScreen::Back), Some(MAIN));
    dx.set_draw_z_buffer(Some(&sample_selected)).unwrap();
    assert_eq!(z((&graph).into()), Some(GRAPH));
    assert_eq!(z(DrawScreen::Back), Some(MAIN));

    dx.set_draw_z_buffer(None).unwrap();
    assert_default();

    // 指定した後にZバッファを解放すると、元の選び方に戻る。
    dx.set_draw_z_buffer(Some(&selected)).unwrap();
    dx.set_use_graph_z_buffer(&selected, None).unwrap();
    assert_default();
}

#[test]
fn 画像専用のzバッファを付け替える() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let all = Rect::new(0, 0, 9, 9);
    for multi_sample in [MultiSample::default(), MSAA] {
        let screen_options = ScreenOptions {
            multi_sample,
            ..Default::default()
        };
        let graph = make(&dx, 4, 4, screen_options);
        dx.set_draw_screen(&graph).unwrap();
        clear(&dx, RED);
        dx.set_use_graph_z_buffer(&graph, None).unwrap();
        assert_eq!(read_back_z_buffer(&dx), Ok(None));
        // ないものを外しても、失敗しない。
        assert_eq!(dx.set_use_graph_z_buffer(&graph, None), Ok(()));
        for bit_depth in BIT_DEPTHS {
            dx.set_use_graph_z_buffer(&graph, Some(bit_depth)).unwrap();
            // 画像と同じサンプル数でなければ、使うZバッファに選ばれない。マルチサンプルのZバッファは、読み戻せない。
            assert_eq!(
                z_buffer_settings(&dx),
                Ok(Some((bit_depth, draw_screen_multi_sample(&dx).unwrap())))
            );
            fill_z_buffer(&dx, all, 0.0).unwrap();
            // 同じビット数なら、内容は残る。
            dx.set_use_graph_z_buffer(&graph, Some(bit_depth)).unwrap();
            if multi_sample == MultiSample::default() {
                assert_eq!(uniform_z(&dx), Some(0));
                let next = match bit_depth {
                    ZBufferBitDepth::Bit16 => ZBufferBitDepth::Bit24,
                    ZBufferBitDepth::Bit24 => ZBufferBitDepth::Bit32,
                    ZBufferBitDepth::Bit32 => ZBufferBitDepth::Bit16,
                };
                // 作り直すと、最も遠い値になる。
                dx.set_use_graph_z_buffer(&graph, Some(next)).unwrap();
                assert_eq!(
                    uniform_z(&dx),
                    Some(match next {
                        ZBufferBitDepth::Bit16 => 0xFFFF,
                        ZBufferBitDepth::Bit24 => 0xFF_FFFF,
                        ZBufferBitDepth::Bit32 => 1.0_f32.to_bits(),
                    })
                );
            }
        }
        // 色は変わらない。
        assert_graph(&dx, &graph, |_, _| RED);
    }
}

#[test]
fn zバッファの内容を別の画像に複製する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let make = |width, bit_depth, multi_sample| {
        let screen_options = ScreenOptions {
            z_buffer: Some(bit_depth),
            multi_sample,
            ..Default::default()
        };
        make(&dx, width, 4, screen_options)
    };
    let single = MultiSample::default();
    for bit_depth in BIT_DEPTHS {
        let source = make(5, bit_depth, single);
        let dest = make(5, bit_depth, single);
        dx.set_draw_screen(&source).unwrap();
        clear(&dx, RED);
        fill_z_buffer(&dx, Rect::new(1, 1, 4, 3), 0.25).unwrap();
        fill_z_buffer(&dx, Rect::new(2, 0, 3, 2), 0.0).unwrap();
        let expected = read_back_z_buffer(&dx).unwrap();
        dx.set_draw_screen(&dest).unwrap();
        assert_ne!(read_back_z_buffer(&dx).unwrap(), expected);
        dx.copy_graph_z_buffer_image(&dest, &source).unwrap();
        assert_eq!(read_back_z_buffer(&dx).unwrap(), expected);
        // 色は複製しない。
        assert_graph(&dx, &dest, |_, _| BLACK);
        // 同じ画像では、何も変わらない。
        dx.copy_graph_z_buffer_image(&dest, &dest).unwrap();
        assert_eq!(read_back_z_buffer(&dx).unwrap(), expected);
    }

    let base = make(5, ZBufferBitDepth::Bit16, single);
    for other in [
        make(6, ZBufferBitDepth::Bit16, single),
        make(5, ZBufferBitDepth::Bit24, single),
        make(5, ZBufferBitDepth::Bit16, MSAA),
    ] {
        assert_invalid(dx.copy_graph_z_buffer_image(&base, &other), "source");
        assert_invalid(dx.copy_graph_z_buffer_image(&other, &base), "source");
    }
    let (first, second) = (
        make(5, ZBufferBitDepth::Bit16, MSAA),
        make(5, ZBufferBitDepth::Bit16, MSAA),
    );
    assert_invalid(dx.copy_graph_z_buffer_image(&first, &second), "source");
}

#[test]
fn 画像の一部を別の画像に写す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let pixels: Vec<_> = (0..48)
        .map(|i| {
            let [r, g, b, _] = pattern(i % 8, i / 8);
            [r, g, b, (i * 5) as u8]
        })
        .collect();
    let normal = alpha_graph(&dx, 8, &pixels);
    let rect = Rect::new(2, 1, 6, 5);
    let (left, top) = (3, 2);
    let wide = channels(4, ChannelType::U16);
    // 写した結果に、描画の設定は影響しない。
    dx.set_draw_blend_mode(BlendMode::Add, 100);
    dx.set_draw_bright(1, 2, 3);
    dx.set_transform_to_2d(Matrix::scaling(Vector::new(0.5, 0.5, 1.0)))
        .unwrap();
    for multi_sample in [MultiSample::default(), MSAA] {
        for channel_format in [channels(4, ChannelType::U8), wide] {
            let screen_options = ScreenOptions {
                alpha_channel: true,
                channel_format,
                multi_sample,
                ..Default::default()
            };
            // 描画先にできない画像から、描画先にできる画像へ写す。
            let source = make(&dx, 8, 6, screen_options);
            dx.blt_draw_valid_graph(&normal, Rect::new(0, 0, 8, 6), 0, 0, &source)
                .unwrap();
            assert_graph(&dx, &source, |x, y| pixels[index(x, y, 8)]);

            let copied = |x: u32, y: u32| {
                let source = Rect::new(left, top, left + 4, top + 4);
                inside(source, x, y)
                    .then(|| pixels[index(x - left as u32 + 2, y - top as u32 + 1, 8)])
            };
            let dest = make(&dx, 7, 6, screen_options);
            // 描画先にしている画像にも写せる。先に描いたものの上に重なる。
            for current in [false, true] {
                if current {
                    dx.set_draw_screen(&dest).unwrap();
                    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
                    dx.set_draw_bright(255, 255, 255);
                    // 描画先を替えても、2D描画の行列は残る。半分の大きさになる。
                    dx.draw_graph(0, 0, &solid(&dx, 14, 12, BLUE), false)
                        .unwrap();
                }
                dx.blt_draw_valid_graph(&source, rect, left, top, &dest)
                    .unwrap();
                assert_graph(&dx, &dest, |x, y| {
                    copied(x, y).unwrap_or(if current { BLUE } else { CLEAR })
                });
                dx.set_draw_screen(DrawScreen::Back).unwrap();
            }

            // 描画先にできない画像へ写す。
            for color_bit_depth in [GraphColorBitDepth::Bit32, GraphColorBitDepth::Bit16] {
                let options = GraphOptions {
                    alpha_channel: true,
                    color_bit_depth,
                    ..Default::default()
                };
                let dest = dx.make_graph_with_options(7, 6, &options).unwrap();
                dx.blt_draw_valid_graph(&source, rect, left, top, &dest)
                    .unwrap();
                assert_graph(&dx, &dest, |x, y| {
                    let pixel = copied(x, y).unwrap_or(CLEAR);
                    match color_bit_depth {
                        GraphColorBitDepth::Bit32 => pixel,
                        // 4ビットに切り捨ててから、8ビットに戻す。
                        GraphColorBitDepth::Bit16 => pixel.map(|value| (value >> 4) * 17),
                    }
                });
            }
        }
    }
}

#[test]
fn 成分の少ない画像を写すとない色は0になる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let normal = solid(&dx, 2, 2, [100, 60, 30, 255]);
    let all = Rect::new(0, 0, 2, 2);
    let options = GraphOptions {
        alpha_channel: true,
        ..Default::default()
    };
    // 小数の形式では8ビットの値を正確に表せないため、整数の形式だけを使う。
    for channel_type in [ChannelType::U8, ChannelType::U16] {
        for (num, expected) in [
            (1, [100, 0, 0, 255]),
            (2, [100, 60, 0, 255]),
            (4, [100, 60, 30, 255]),
        ] {
            let screen_options = ScreenOptions {
                channel_format: channels(num, channel_type),
                ..Default::default()
            };
            let source = make(&dx, 2, 2, screen_options);
            dx.blt_draw_valid_graph(&normal, all, 0, 0, &source)
                .unwrap();
            for dest in [
                dx.make_screen(2, 2, true).unwrap(),
                dx.make_graph_with_options(2, 2, &options).unwrap(),
            ] {
                dx.blt_draw_valid_graph(&source, all, 0, 0, &dest).unwrap();
                assert_graph(&dx, &dest, |_, _| expected);
            }
        }
    }
}

#[test]
fn 写す前に描いたものは写した後の内容にならない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 2).init().unwrap();
    let all = Rect::new(0, 0, 2, 2);
    for dest in [
        dx.make_screen(2, 2, false).unwrap(),
        dx.make_graph(2, 2).unwrap(),
    ] {
        dx.blt_draw_valid_graph(&solid(&dx, 2, 2, BLUE), all, 0, 0, &dest)
            .unwrap();
        dx.draw_graph(0, 0, &dest, false).unwrap();
        dx.blt_draw_valid_graph(&solid(&dx, 2, 2, RED), all, 0, 0, &dest)
            .unwrap();
        assert_pixels(&screen(&dx), |_, _| BLUE);
        assert_graph(&dx, &dest, |_, _| RED);
    }
}

#[test]
fn 写す範囲の異常を拒否する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let source = dx.make_screen(6, 5, false).unwrap();
    dx.fill_graph(&source, color(RED)).unwrap();
    for dest in [
        dx.make_screen(4, 3, false).unwrap(),
        dx.make_graph(4, 3).unwrap(),
    ] {
        for rect in [
            Rect::new(-1, 0, 2, 2),
            Rect::new(0, -1, 2, 2),
            Rect::new(5, 0, 7, 2),
            Rect::new(0, 4, 2, 6),
            Rect::new(1, 1, 1, 2),
            Rect::new(1, 1, 2, 1),
            Rect::new(3, 0, 1, 2),
        ] {
            assert_eq!(
                dx.blt_draw_valid_graph(&source, rect, 0, 0, &dest),
                image_error(ImageError::InvalidRect(rect))
            );
        }
        let rect = Rect::new(1, 1, 3, 3);
        for (x, y, right, bottom) in [
            (-1, 0, 1, 2),
            (0, -1, 2, 1),
            (3, 0, 5, 2),
            (0, 2, 2, 4),
            (i32::MAX, i32::MIN, i32::MAX, i32::MIN + 2),
        ] {
            assert_eq!(
                dx.blt_draw_valid_graph(&source, rect, x, y, &dest),
                image_error(ImageError::InvalidRect(Rect::new(x, y, right, bottom)))
            );
        }
        let before = pixels(&dx, &dest);
        // 角にちょうど収まる位置には写せる。
        assert_eq!(dx.blt_draw_valid_graph(&source, rect, 2, 1, &dest), Ok(()));
        assert_graph(&dx, &dest, |x, y| {
            if x >= 2 && y >= 1 {
                RED
            } else {
                before[index(x, y, 4)]
            }
        });
        let one = Rect::new(0, 0, 1, 1);
        assert_invalid(dx.blt_draw_valid_graph(&dest, one, 2, 2, &dest), "dest");
    }

    // 圧縮形式の画像からは、描画先にできる画像にだけ写せる。
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    // 2つの色が同じ赤の、4×4画素のブロック。
    let data = vec![0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0];
    let image = TextureImage::new(format, 4, 4, 1, false, data).unwrap();
    dx.save_texture_image_to_dds(&path, &image).unwrap();
    let compressed = dx.load_graph(&path).unwrap();
    assert_eq!(dx.graph_texture_format(&compressed), Ok(format));
    let rect = Rect::new(0, 0, 4, 4);
    let unsupported = image_error(ImageError::UnsupportedFormat);
    let normal = dx.make_graph(4, 4).unwrap();
    assert_eq!(
        dx.blt_draw_valid_graph(&compressed, rect, 0, 0, &normal),
        unsupported
    );
    assert_eq!(
        dx.blt_draw_valid_graph(&normal, rect, 0, 0, &compressed),
        unsupported
    );
    let target = dx.make_screen(4, 4, false).unwrap();
    dx.blt_draw_valid_graph(&compressed, rect, 0, 0, &target)
        .unwrap();
    assert_graph(&dx, &target, |_, _| [255, 0, 0, 255]);
}

#[test]
fn 描画先にできる画像を塗る() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    for multi_sample in [MultiSample::default(), MSAA] {
        for current in [false, true] {
            let screen_options = ScreenOptions {
                alpha_channel: true,
                multi_sample,
                ..Default::default()
            };
            let graph = make(&dx, 6, 5, screen_options);
            if current {
                dx.set_draw_screen(&graph).unwrap();
                // 先に描いたものの上に塗る。
                dx.draw_graph(0, 0, &solid(&dx, 6, 5, BLUE), false).unwrap();
            }
            let rect = Rect::new(1, 2, 5, 4);
            let partial = [1, 2, 3, 4];
            dx.fill_rect_graph(&graph, rect, color(partial)).unwrap();
            let outside = if current { BLUE } else { CLEAR };
            assert_graph(&dx, &graph, |x, y| {
                if inside(rect, x, y) { partial } else { outside }
            });
            dx.fill_graph(&graph, color(BACK)).unwrap();
            assert_graph(&dx, &graph, |_, _| BACK);
            dx.set_draw_screen(DrawScreen::Back).unwrap();
        }
    }
}

#[test]
fn 画像ファイルを描画先にできる画像として読み込む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 1).init().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    let source = [[250, 100, 50, 255], [100, 200, 40, 51], [0, 0, 0, 153]];
    let save = |color_data| {
        let image = base_image(color_data, 3, &source);
        dx.save_base_image_to_dds(&path, &image).unwrap();
    };
    let opaque = |[r, g, b, _]: Rgba| [r, g, b, 255];
    for multi_sample in [MultiSample::default(), MSAA] {
        for alpha_channel in [true, false] {
            save(ColorData::ARGB8);
            let options = draw_valid(ScreenOptions {
                alpha_channel,
                multi_sample,
                ..Default::default()
            });
            let graph = dx.load_graph_with_options(&path, &options).unwrap();
            assert_eq!(dx.check_draw_valid_graph(&graph), Ok(true));
            let expected = if alpha_channel {
                source
            } else {
                source.map(opaque)
            };
            assert_eq!(pixels(&dx, &graph), expected);
            // 描画先にしても、読み込んだ内容が残る。
            dx.set_draw_screen(&graph).unwrap();
            dx.draw_graph(2, 0, &solid(&dx, 1, 1, RED), false).unwrap();
            assert_eq!(pixels(&dx, &graph), [expected[0], expected[1], RED]);
            dx.set_draw_screen(DrawScreen::Back).unwrap();
        }
    }

    // アルファのない画像では、透過色のアルファが0になる。アルファを使わない画像では、不透明に描く。
    save(ColorData::XRGB8);
    for alpha_channel in [true, false] {
        let options = draw_valid(ScreenOptions {
            alpha_channel,
            ..Default::default()
        });
        let graph = dx.load_graph_with_options(&path, &options).unwrap();
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        let screen = screen(&dx);
        let pixel = |x| screen.pixel(x, 0);
        assert_eq!([pixel(0), pixel(1)], [opaque(source[0]), opaque(source[1])]);
        assert_eq!(pixel(2), if alpha_channel { BACK } else { BLACK });
    }

    // 赤の成分をアルファにする。
    let options = GraphOptions {
        blend_graph: true,
        ..draw_valid(ScreenOptions {
            alpha_channel: true,
            ..Default::default()
        })
    };
    let graph = dx.load_graph_with_options(&path, &options).unwrap();
    assert_eq!(pixels(&dx, &graph), source.map(|[r, g, b, _]| [r, g, b, r]));
}

#[test]
fn ミップマップや面を持つファイルを描画先にできる画像として読み込む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    let argb = |[r, g, b, a]: Rgba, count: usize| [b, g, r, a].repeat(count);
    let format = TextureFormat::Normal(ColorData::ARGB8);
    // 小さいミップマップだけ、違う色にする。
    let data = [argb(RED, 4), argb(BLUE, 1)].concat();
    let image = TextureImage::new(format, 2, 2, 2, false, data).unwrap();
    dx.save_texture_image_to_dds(&path, &image).unwrap();
    for (mip_levels, multi_sample) in [
        (1, MultiSample::default()),
        (2, MSAA),
        (2, MultiSample::default()),
    ] {
        let options = draw_valid(ScreenOptions {
            mip_levels,
            multi_sample,
            ..Default::default()
        });
        let graph = dx.load_graph_with_options(&path, &options).unwrap();
        assert_eq!(dx.graph_mipmap_count(&graph), Ok(mip_levels));
        assert_eq!(surface_pixels(&dx, &graph, 0, 0), [RED; 4]);
        // 小さいミップマップは、ファイルのものを使わずに作る。
        if mip_levels == 2 {
            assert_eq!(surface_pixels(&dx, &graph, 0, 1), [RED]);
        }
    }

    let faces: Vec<Rgba> = (0..6).map(|i| pattern(i, i)).collect();
    let data = faces.iter().flat_map(|face| argb(*face, 4)).collect();
    let image = TextureImage::new(format, 2, 2, 1, true, data).unwrap();
    dx.save_texture_image_to_dds(&path, &image).unwrap();
    let options = GraphOptions {
        cube_map: true,
        ..draw_valid(ScreenOptions::default())
    };
    let graph = dx.load_graph_with_options(&path, &options).unwrap();
    for (surface, face) in (0..).zip(&faces) {
        assert_eq!(surface_pixels(&dx, &graph, surface, 0), [*face; 4]);
    }

    // 面とミップマップの両方を持つ画像。
    let options = GraphOptions {
        cube_map: true,
        ..draw_valid(ScreenOptions {
            mip_levels: 2,
            ..Default::default()
        })
    };
    let graph = dx.load_graph_with_options(&path, &options).unwrap();
    let assert_faces = |faces: &[Rgba]| {
        for (surface, face) in (0..).zip(faces) {
            assert_eq!(surface_pixels(&dx, &graph, surface, 0), [*face; 4]);
        }
        for (surface, face) in (0..).zip(faces) {
            assert_eq!(surface_pixels(&dx, &graph, surface, 1), [*face]);
        }
    };
    assert_faces(&faces);
    // 最初の面に描くと、その面のミップマップだけが変わる。
    dx.set_draw_screen(&graph).unwrap();
    clear(&dx, RED);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    let mut drawn = faces.clone();
    drawn[0] = RED;
    assert_faces(&drawn);

    // 圧縮形式は展開する。
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let data = vec![0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0];
    let image = TextureImage::new(format, 4, 4, 1, false, data).unwrap();
    dx.save_texture_image_to_dds(&path, &image).unwrap();
    let options = draw_valid(ScreenOptions::default());
    let graph = dx.load_graph_with_options(&path, &options).unwrap();
    assert_eq!(
        dx.graph_texture_format(&graph),
        Ok(TextureFormat::Normal(ColorData::XRGB8))
    );
    assert_eq!(pixels(&dx, &graph), [[255, 0, 0, 255]; 16]);
}

#[test]
fn 作る形式を先に調べる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    for source in [ColorData::ARGB8, channels(2, ChannelType::U8).into()] {
        for (alpha_channel, format, expected) in [
            (false, channels(4, ChannelType::U8), ColorData::XRGB8),
            (
                true,
                channels(4, ChannelType::U8),
                channels(4, ChannelType::U8).into(),
            ),
            (
                false,
                channels(1, ChannelType::F16),
                channels(1, ChannelType::F16).into(),
            ),
        ] {
            let options = draw_valid(ScreenOptions {
                alpha_channel,
                channel_format: format,
                mip_levels: 2,
                ..Default::default()
            });
            assert_eq!(dx.tex_color_data(source, &options), Ok(expected));
        }
    }
}

#[test]
fn 同時に描画先にできる数を返す() {
    let _lock = common::lock();
    // WARPの機能レベルは10.0以上なので、上限の8になる。
    let dx = common::builder().init().unwrap();
    assert_eq!(dx.multi_draw_screen_num(), Ok(8));
}

#[test]
fn 描画先の設定の既定値() {
    // 原典の`Graphics_Image_InitSetting`などの初期値と、ヘッダーの説明の値。
    assert_eq!(
        ScreenOptions::default(),
        ScreenOptions {
            alpha_channel: false,
            channel_format: channels(4, ChannelType::U8),
            z_buffer: Some(ZBufferBitDepth::Bit16),
            mip_levels: 1,
            multi_sample: MultiSample {
                samples: 1,
                quality: 0,
            },
        }
    );
    assert_eq!(GraphOptions::default().draw_valid, None);
}

#[test]
fn 描画を使わない設定では描画先を変えられない() {
    let _lock = common::lock();
    let other = common::builder().init().unwrap();
    let graph = other.make_screen(1, 1, false).unwrap();
    other.end().unwrap();

    let dx = common::builder().not_draw(true).init().unwrap();
    let disabled = Error::Graphics(GraphicsError::Disabled);
    let rect = Rect::new(0, 0, 1, 1);
    assert_eq!(dx.draw_screen_size(), (320, 240));
    assert!(matches!(dx.draw_screen(), DrawScreen::Back));
    for result in [
        dx.make_screen(1, 1, false).map(|_| ()),
        dx.set_draw_screen(DrawScreen::Front),
        dx.set_draw_screen(&graph),
        dx.set_draw_z_buffer(None),
        dx.clear_draw_screen_z_buffer(),
        dx.clear_draw_screen_z_buffer_rect(rect),
        dx.multi_draw_screen_num().map(|_| ()),
        dx.multi_sample_quality(4, &ScreenOptions::default())
            .map(|_| ()),
    ] {
        assert_eq!(result, Err(disabled.clone()));
    }
    // 設定は、描画を使わなくても変えられる。
    dx.set_use_set_draw_screen_setting_reset(false);
    assert!(!dx.use_set_draw_screen_setting_reset());
    dx.set_draw_area(Rect::new(1, 2, 1000, 1000));
    assert_eq!(dx.draw_area(), Rect::new(1, 2, 320, 240));
    assert_eq!(dx.process_message(), Ok(true));
}

/// 内容を直接書き換えた後も、同じ画像に続けて描けるかを確かめるための設定。
fn writable_screens() -> Vec<ScreenOptions> {
    let mut screens = Vec::new();
    for multi_sample in [MultiSample::default(), MSAA] {
        for mip_levels in [1, 2] {
            screens.push(ScreenOptions {
                alpha_channel: true,
                multi_sample,
                mip_levels,
                ..Default::default()
            });
        }
    }
    screens
}

/// `width`×`height`の画像の内容と、小さいミップマップの内容が`expected`で、描いた後にも残るかを調べる。
///
/// `expected`は、2×2画素ごとに同じ色でなければならない。
#[track_caller]
fn assert_drawable(
    dx: &Dx,
    graph: &Graph,
    screen_options: ScreenOptions,
    expected: impl Fn(u32, u32) -> Rgba,
) {
    let assert_all = |expected: &dyn Fn(u32, u32) -> Rgba| {
        assert_graph(dx, graph, expected);
        if screen_options.mip_levels > 1 {
            let (width, height) = dx.graph_size(graph).unwrap();
            let small: Vec<_> = (0..width * height / 4)
                .map(|i| expected(i % (width / 2) * 2, i / (width / 2) * 2))
                .collect();
            assert_eq!(surface_pixels(dx, graph, 0, 1), small, "{screen_options:?}");
        }
    };
    assert_all(&expected);
    // 描くためのテクスチャにも、同じ内容が入っている。
    dx.set_draw_screen(graph).unwrap();
    dx.draw_graph(2, 0, &solid(dx, 2, 2, RED), false).unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    let rect = Rect::new(2, 0, 4, 2);
    assert_all(&|x, y| {
        if inside(rect, x, y) {
            RED
        } else {
            expected(x, y)
        }
    });
}

/// 2×2画素ごとに違う色。
fn blocks(x: u32, y: u32) -> Rgba {
    let [r, g, b, _] = pattern(x / 2, y / 2);
    [r, g, b, (100 + x / 2 * 20 + y / 2 * 7) as u8]
}

fn other_blocks(x: u32, y: u32) -> Rgba {
    let [r, g, b, a] = blocks(x, y);
    [b, r, g, a / 2]
}

fn image_of(width: u32, height: u32, pixel: impl Fn(u32, u32) -> Rgba) -> BaseImage {
    let pixels: Vec<_> = (0..width * height)
        .map(|i| pixel(i % width, i / width))
        .collect();
    base_image(ColorData::ARGB8, width, &pixels)
}

#[test]
fn 描画先にできる画像の内容を置き換える() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let rect = Rect::new(4, 2, 8, 4);
    // 転送では使わない設定。
    let ignored = draw_valid(ScreenOptions {
        channel_format: channels(1, ChannelType::F32),
        mip_levels: 9,
        ..Default::default()
    });
    for screen_options in writable_screens() {
        let options = draw_valid(screen_options);
        let create = || dx.create_graph(&image_of(8, 6, blocks), &options).unwrap();
        assert_drawable(&dx, &create(), screen_options, blocks);

        for current in [false, true] {
            // 現在の描画先でも、描いたものの上に書き込める。
            let start = || {
                let graph = create();
                if current {
                    dx.set_draw_screen(&graph).unwrap();
                    dx.draw_graph(0, 0, &solid(&dx, 8, 6, BLUE), false).unwrap();
                }
                graph
            };
            let before = |x, y| if current { BLUE } else { blocks(x, y) };
            let partial = |x, y| {
                if inside(rect, x, y) {
                    other_blocks(x - 4, y - 2)
                } else {
                    before(x, y)
                }
            };
            let finish = |graph: &Graph, expected: &dyn Fn(u32, u32) -> Rgba| {
                dx.set_draw_screen(DrawScreen::Back).unwrap();
                assert_drawable(&dx, graph, screen_options, expected);
            };

            let graph = start();
            let source = image_of(8, 6, other_blocks);
            dx.re_create_graph(&graph, &source, &ignored).unwrap();
            finish(&graph, &other_blocks);

            let graph = start();
            let source = image_of(4, 2, other_blocks);
            dx.blt_to_graph(&source, rect.left, rect.top, &graph, &ignored)
                .unwrap();
            finish(&graph, &partial);

            let graph = start();
            let part = dx.derivation_graph(&graph, rect).unwrap();
            dx.re_create_graph(&part, &source, &ignored).unwrap();
            finish(&graph, &partial);

            let graph = start();
            let part = dx.derivation_graph(&graph, rect).unwrap();
            let mut lock = dx.graph_lock(&part, true).unwrap();
            for y in 0..2 {
                for x in 0..4 {
                    lock.set_pixel(x, y, color(other_blocks(x as u32, y as u32)))
                        .unwrap();
                }
            }
            lock.unlock().unwrap();
            finish(&graph, &partial);

            let graph = start();
            let part = dx.derivation_graph(&graph, rect).unwrap();
            dx.fill_graph(&part, color(BACK)).unwrap();
            finish(&graph, &|x, y| {
                if inside(rect, x, y) {
                    BACK
                } else {
                    before(x, y)
                }
            });
        }
    }
}

#[test]
fn ミップマップを持つ画像から描画先の内容を置き換える() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    // 小さい方だけ色が違うミップマップ。描画先にできる画像では使わず、最も大きい画像から作る。
    let data = [(48, BACK), (12, RED)]
        .iter()
        .flat_map(|&(count, [r, g, b, a])| [b, g, r, a].repeat(count))
        .collect();
    let source = TextureImage::new(ColorData::ARGB8.into(), 8, 6, 2, false, data).unwrap();
    for screen_options in writable_screens() {
        let graph = make(&dx, 8, 6, screen_options);
        dx.re_create_graph(&graph, &source, &GraphOptions::default())
            .unwrap();
        assert_drawable(&dx, &graph, screen_options, |_, _| BACK);
    }
}

#[test]
fn 描画先にできる画像を分割する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let division = GraphDivision::new(4, 2, 2, 4, 2);
    for screen_options in writable_screens() {
        let options = draw_valid(screen_options);
        let graphs = dx
            .create_div_graph(&image_of(8, 4, blocks), &division, &options)
            .unwrap();
        assert_eq!(graphs.len(), 4);
        for (i, graph) in graphs.iter().enumerate() {
            let (left, top) = (i as i32 % 2 * 4, i as i32 / 2 * 2);
            let lock = dx.graph_lock(graph, false).unwrap();
            for y in 0..2 {
                for x in 0..4 {
                    let expected = blocks((left + x) as u32, (top + y) as u32);
                    assert_eq!(lock.get_pixel(x, y), Ok(color(expected)));
                }
            }
            // テクスチャの一部だけを使うため、描画先にはできない。
            assert_eq!(dx.check_draw_valid_graph(graph), Ok(false));
        }

        // すべての範囲を1つに戻した画像は、テクスチャの全体を使うので描画先にできる。
        let whole = GraphDivision::new(1, 1, 1, 8, 4);
        let graphs = dx
            .create_div_graph(&image_of(8, 4, blocks), &whole, &options)
            .unwrap();
        assert_drawable(&dx, &graphs[0], screen_options, blocks);
        let root = &graphs[0];
        let ignored = draw_valid(ScreenOptions {
            channel_format: channels(1, ChannelType::F32),
            ..Default::default()
        });
        for (count, width, height) in [(1, 8, 4), (4, 4, 2)] {
            let division = GraphDivision::new(count, 2, 2, width, height);
            let graphs: Vec<_> = (0..count as i32)
                .map(|i| {
                    let (width, height) = (width as i32, height as i32);
                    let (left, top) = (i % 2 * width, i / 2 * height);
                    let rect = Rect::new(left, top, left + width, top + height);
                    dx.derivation_graph(root, rect).unwrap()
                })
                .collect();
            dx.fill_graph(root, color(BACK)).unwrap();
            dx.re_create_div_graph(&graphs, &image_of(8, 4, other_blocks), &division, &ignored)
                .unwrap();
            assert_drawable(&dx, root, screen_options, other_blocks);
        }
    }
}

#[test]
fn 描いた直後の画素を取り出す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    for screen_options in writable_screens() {
        let graph = make(&dx, 8, 6, screen_options);
        dx.set_draw_screen(&graph).unwrap();
        let part = dx.derivation_graph(&graph, Rect::new(3, 2, 7, 5)).unwrap();
        for pixel in [BLUE, RED] {
            clear(&dx, BACK);
            dx.draw_graph(4, 3, &solid(&dx, 2, 2, pixel), false)
                .unwrap();
            for (graph, left, top) in [(&graph, 4, 3), (&part, 1, 1)] {
                let lock = dx.graph_lock(graph, false).unwrap();
                let rect = Rect::new(left, top, left + 2, top + 2);
                for y in 0..lock.height() as i32 {
                    for x in 0..lock.width() as i32 {
                        let drawn = rect.contains_point((x, y));
                        let expected = if drawn { pixel } else { BACK };
                        assert_eq!(lock.get_pixel(x, y), Ok(color(expected)), "({x}, {y})");
                    }
                }
            }
        }
        dx.set_draw_screen(DrawScreen::Back).unwrap();
    }
}

#[test]
fn 描画先にできる画像の一部は描画先にできない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 4).init().unwrap();
    let screen_options = ScreenOptions {
        alpha_channel: true,
        ..Default::default()
    };
    let graph = dx
        .create_graph(&image_of(4, 4, blocks), &draw_valid(screen_options))
        .unwrap();
    let whole = dx.derivation_graph(&graph, Rect::new(0, 0, 4, 4)).unwrap();
    assert_eq!(dx.check_draw_valid_graph(&whole), Ok(true));
    dx.set_draw_screen(&whole).unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    // 左上から始まる一部と、画素の境界にない一部も含む。
    let parts = [
        dx.derivation_graph(&graph, Rect::new(0, 0, 2, 2)).unwrap(),
        dx.derivation_graph(&graph, Rect::new(2, 2, 4, 4)).unwrap(),
        dx.derivation_graph_f(&graph, 0.5, 0.0, 3.5, 4.0).unwrap(),
    ];
    for part in &parts {
        assert_eq!(dx.check_draw_valid_graph(part), Ok(false));
        assert_invalid(dx.set_draw_screen(part), "draw_screen");
        assert_invalid(dx.set_draw_z_buffer(Some(part)), "graph");
        assert!(matches!(dx.draw_screen(), DrawScreen::Back));
    }
    // 元の画像を描画先にしている間は、一部も入力に使えない。
    dx.set_draw_screen(&graph).unwrap();
    for part in parts.iter().chain([&whole]) {
        assert_eq!(dx.draw_graph(0, 0, part, false), in_use());
        assert_eq!(dx.draw_graph_f(0.0, 0.0, part, true), in_use());
    }
    let dest = make(&dx, 4, 4, screen_options);
    let rect = Rect::new(0, 0, 1, 1);
    assert_eq!(
        dx.blt_draw_valid_graph(&parts[1], rect, 0, 0, &dest),
        in_use()
    );
    // 描画先を戻せば使える。
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    clear(&dx, BACK);
    dx.draw_graph(1, 1, &parts[1], false).unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        if inside(Rect::new(1, 1, 3, 3), x, y) {
            // アルファを混ぜないで描くと、アルファは255になる。
            let [r, g, b, _] = blocks(x + 1, y + 1);
            [r, g, b, 255]
        } else {
            BACK
        }
    });
}

#[test]
fn 派生した画像の間で写す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    for multi_sample in [MultiSample::default(), MSAA] {
        let options = draw_valid(ScreenOptions {
            alpha_channel: true,
            multi_sample,
            ..Default::default()
        });
        let plain = GraphOptions {
            alpha_channel: true,
            ..Default::default()
        };
        for (source_options, dest_options) in [
            (&options, &options),
            (&options, &plain),
            (&plain, &options),
            (&plain, &plain),
        ] {
            let source = dx
                .create_graph(&image_of(8, 6, pattern), source_options)
                .unwrap();
            let source = dx.derivation_graph(&source, Rect::new(2, 1, 7, 5)).unwrap();
            let dest = dx
                .create_graph(&image_of(7, 7, |_, _| BACK), dest_options)
                .unwrap();
            let part = dx.derivation_graph(&dest, Rect::new(1, 2, 6, 7)).unwrap();
            // 元の画像の(3, 3)から、写す先の画像の(3, 3)へ、3×2画素を写す。
            dx.blt_draw_valid_graph(&source, Rect::new(1, 2, 4, 4), 2, 1, &part)
                .unwrap();
            assert_graph(&dx, &dest, |x, y| {
                if inside(Rect::new(3, 3, 6, 5), x, y) {
                    pattern(x, y)
                } else {
                    BACK
                }
            });
            // 派生した範囲の外は、テクスチャの内側でも使えない。
            let outside = Rect::new(4, 0, 6, 1);
            assert_eq!(
                dx.blt_draw_valid_graph(&source, outside, 0, 0, &part),
                image_error(ImageError::InvalidRect(outside))
            );
            let row = Rect::new(0, 0, 2, 1);
            assert_eq!(
                dx.blt_draw_valid_graph(&source, row, 4, 0, &part),
                image_error(ImageError::InvalidRect(Rect::new(4, 0, 6, 1)))
            );
            // 同じテクスチャの別の部分にも写せない。
            let other = dx.derivation_graph(&dest, Rect::new(0, 0, 3, 2)).unwrap();
            assert_invalid(dx.blt_draw_valid_graph(&part, row, 0, 0, &other), "dest");
        }
    }
}

#[test]
fn 描画先にできる画像の作成と置き換えで同じようにアルファを掛ける() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let source = [200, 100, 50, 128];
    // 255で割って切り捨てても四捨五入しても同じになる。
    let multiplied = [100, 50, 25];
    let color_key = TransColor::Color(color([200, 100, 50, 255]));
    // 元の形式、透過色、`premul_alpha`、`blend_graph`、期待する色とアルファ。
    for (color_data, trans_color, premul_alpha, blend_graph, [r, g, b], alpha) in [
        (
            ColorData::ARGB8,
            TransColor::None,
            true,
            false,
            multiplied,
            128,
        ),
        // 赤の200をアルファにする。200 * 200 / 255 = 156.9、100 * 200 / 255 = 78.4、50 * 200 / 255 = 39.2
        (
            ColorData::XRGB8,
            TransColor::None,
            true,
            true,
            [156, 78, 39],
            200,
        ),
        (
            ColorData::ARGB8,
            TransColor::None,
            false,
            false,
            [200, 100, 50],
            128,
        ),
        (ColorData::XRGB8, color_key, true, false, [0, 0, 0], 0),
        // アルファも透過色もない画像は変えない。
        (
            ColorData::XRGB8,
            TransColor::None,
            true,
            false,
            [200, 100, 50],
            255,
        ),
    ] {
        let image = base_image(color_data, 2, &[source; 4]);
        for alpha_channel in [false, true] {
            let create_options = GraphOptions {
                trans_color,
                premul_alpha,
                blend_graph,
                ..draw_valid(ScreenOptions {
                    alpha_channel,
                    ..Default::default()
                })
            };
            let expected = [r, g, b, if alpha_channel { alpha } else { 255 }];
            let graph = dx.create_graph(&image, &create_options).unwrap();
            assert_graph(&dx, &graph, |_, _| expected);

            // 置き換えでは、`draw_valid`の値は影響しない。
            for screen_options in [None, Some(false), Some(true)] {
                let options = GraphOptions {
                    draw_valid: screen_options.map(|alpha_channel| ScreenOptions {
                        alpha_channel,
                        ..Default::default()
                    }),
                    ..create_options.clone()
                };
                let division = GraphDivision::new(1, 1, 1, 2, 2);
                let graphs = [graph.clone()];
                let replace: [&dyn Fn() -> Result<(), Error>; 3] = [
                    &|| dx.re_create_graph(&graph, &image, &options),
                    &|| dx.blt_to_graph(&image, 0, 0, &graph, &options),
                    &|| dx.re_create_div_graph(&graphs, &image, &division, &options),
                ];
                for replace in replace {
                    dx.fill_graph(&graph, color(BACK)).unwrap();
                    replace().unwrap();
                    assert_graph(&dx, &graph, |_, _| expected);
                }
            }
        }
    }
}

#[test]
fn アルファを持たない描画先はアルファを掛けた後も不透明に描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let image = base_image(ColorData::ARGB8, 1, &[[200, 100, 50, 128]]);
    // 4成分の形式では、テクスチャにアルファの値が残る。
    for channel_type in [ChannelType::U8, ChannelType::F16] {
        let options = GraphOptions {
            premul_alpha: true,
            ..draw_valid(ScreenOptions {
                channel_format: channels(4, channel_type),
                ..Default::default()
            })
        };
        let graph = dx.create_graph(&image, &options).unwrap();
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        assert_pixels(&screen(&dx), |_, _| [100, 50, 25, 255]);
    }
}

#[test]
fn 描画先にできない画像の置き換えでは描画先の設定を使わない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let options = draw_valid(ScreenOptions {
        mip_levels: 2,
        ..Default::default()
    });
    let data = [BACK; 60]
        .iter()
        .flat_map(|&[r, g, b, a]| [b, g, r, a])
        .collect();
    let source = TextureImage::new(ColorData::ARGB8.into(), 8, 6, 2, false, data).unwrap();
    let graph = dx.create_graph(&source, &GraphOptions::default()).unwrap();
    let assert_mip_maps = |pixel: &dyn Fn(u32, u32) -> Rgba| {
        assert_graph(&dx, &graph, pixel);
        let small: Vec<_> = (0..12).map(|i| pixel(i % 4 * 2, i / 4 * 2)).collect();
        assert_eq!(surface_pixels(&dx, &graph, 0, 1), small);
    };
    assert_mip_maps(&|_, _| BACK);
    dx.re_create_graph(&graph, &image_of(8, 6, blocks), &options)
        .unwrap();
    assert_mip_maps(&blocks);
    let whole = [graph.clone()];
    let division = GraphDivision::new(1, 1, 1, 8, 6);
    dx.re_create_div_graph(&whole, &image_of(8, 6, other_blocks), &division, &options)
        .unwrap();
    assert_mip_maps(&other_blocks);
}

#[test]
fn 描画先にできる画像の分割を並べ替えて置き換える() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let division = GraphDivision::new(2, 2, 1, 4, 4);
    for screen_options in writable_screens() {
        let graph = dx
            .create_graph(&image_of(8, 4, blocks), &draw_valid(screen_options))
            .unwrap();
        // 左右を入れ替えて、1つずつ置き換えさせる。
        let graphs = [4, 0].map(|left| {
            let rect = Rect::new(left, 0, left + 4, 4);
            dx.derivation_graph(&graph, rect).unwrap()
        });
        let source = image_of(8, 4, other_blocks);
        dx.re_create_div_graph(&graphs, &source, &division, &GraphOptions::default())
            .unwrap();
        assert_drawable(&dx, &graph, screen_options, |x, y| {
            other_blocks((x + 4) % 8, y)
        });
    }
}
