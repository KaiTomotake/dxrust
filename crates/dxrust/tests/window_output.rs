//! 画面の取得と、表示先の変更、停止中の表示の試験。

#![cfg(windows)]

mod common;

use std::{cell::Cell, rc::Rc, time::Duration};

use common::{
    assert_pixels,
    graph::{Rgba, base_image, clear, color},
    window::{ColorWindow, handle, read_pixels, redraw, send, wait_screen},
};
use dxrust::{
    BaseImage,
    ColorData,
    CoreError,
    Dx,
    DxBuilder,
    Error,
    FullScreenScalingMode,
    GraphicsError,
    ImageError,
    ImageFileError,
    Rect,
    SwapEffect,
    WindowError,
    testing::{Image, flip_target_presentation, presentation, read_back_graph, read_back_screen},
    windows::Win32::{
        Foundation::HWND,
        Graphics::Gdi::{GetDC, ReleaseDC},
        UI::WindowsAndMessaging::{
            GetSystemMetrics,
            HWND_TOPMOST,
            SM_CXVIRTUALSCREEN,
            SM_CYVIRTUALSCREEN,
            SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
            SWP_NOMOVE,
            SWP_NOSIZE,
            SetWindowPos,
            WM_ACTIVATE,
            WM_APP,
            WM_PAINT,
        },
    },
};

const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];
const BLACK: Rgba = [0, 0, 0, 255];
const GRAY: Rgba = [40, 50, 60, 255];

fn builder() -> DxBuilder {
    common::builder()
        .graph_mode(16, 12)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
}

fn fill(dx: &Dx, rect: Rect, color: Rgba) {
    dx.set_background_color(color[0], color[1], color[2], color[3]);
    dx.clear_draw_screen_rect(rect).unwrap();
}

/// 画素ごとに違う、不透明な色。
fn pattern(x: i32, y: i32) -> Rgba {
    [(x * 15) as u8, (y * 20) as u8, (x + y * 16) as u8, 255]
}

/// `width`×`height`の`pattern`のイメージ。
fn pattern_image(width: u32, height: u32) -> BaseImage {
    let pixels: Vec<_> = (0..height as i32)
        .flat_map(|y| (0..width as i32).map(move |x| pattern(x, y)))
        .collect();
    base_image(ColorData::ARGB8, width, &pixels)
}

/// 裏画面を`pattern`にする。
fn draw_pattern(dx: &Dx) {
    let image = pattern_image(16, 12);
    common::graph::draw_raw(
        dx,
        16,
        &(0..12)
            .flat_map(|y| (0..16).map(move |x| pattern(x, y)))
            .collect::<Vec<_>>(),
    );
    let screen = read_back_screen(dx).unwrap();
    assert_pixels(&screen, |x, y| {
        common::graph::rgba(image.get_pixel(x as i32, y as i32).unwrap())
    });
}

/// 赤、緑、青、白を4分割で並べた、画面の手前のウィンドウ。左上は(60, 70)、大きさは40×30。
struct Quarters(#[expect(dead_code, reason = "破棄するまで表示しておく")] Vec<ColorWindow>);

const QUARTERS: Rect = Rect::new(60, 70, 100, 100);

impl Quarters {
    fn new() -> Self {
        let windows: Vec<_> = [(0, 0), (1, 0), (0, 1), (1, 1)]
            .into_iter()
            .map(|(x, y)| {
                let (left, top) = (60 + x * 20, 70 + y * 15);
                let rect = Rect::new(left, top, left + 20, top + 15);
                let window = ColorWindow::new(rect, Self::color(x * 20, y * 15));
                to_front(window.0);
                window.paint();
                window
            })
            .collect();
        let image = wait_screen(QUARTERS, |image| {
            (0..40).all(|x| (0..30).all(|y| image.pixel(x, y) == Self::color(x as i32, y as i32)))
        });
        assert_pixels(&image, |x, y| Self::color(x as i32, y as i32));
        Self(windows)
    }

    /// 左上からの位置の色。
    fn color(x: i32, y: i32) -> Rgba {
        match (x < 20, y < 15) {
            (true, true) => RED,
            (false, true) => GREEN,
            (true, false) => BLUE,
            (false, false) => [255, 255, 255, 255],
        }
    }
}

/// ウィンドウを、画面の一番手前に出す。
fn to_front(hwnd: HWND) {
    // SAFETY: このスレッドのウィンドウの順序を変えるだけである。
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE;
        SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags).unwrap();
    }
}

#[track_caller]
fn assert_invalid_rect(result: Result<(), Error>, rect: Rect) {
    assert_eq!(
        result,
        Err(CoreError::from(ImageError::InvalidRect(rect)).into())
    );
}

#[track_caller]
fn assert_invalid_argument(result: Result<(), Error>, name: &str) {
    assert!(
        matches!(&result, Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) if *actual == name),
        "{result:?}"
    );
}

#[test]
fn デスクトップの画素をイメージに写す() {
    let _lock = common::lock();
    let dx = common::builder().not_win(true).init().unwrap();
    let _windows = Quarters::new();
    for color_data in [ColorData::ARGB8, ColorData::RGB8, ColorData::ARGBF32] {
        let mut image = BaseImage::new(50, 40, color_data).unwrap();
        image.fill(color(GRAY));
        // 左上の角から(3, 4)の位置から、30×20の範囲。
        let rect = Rect::new(63, 74, 93, 94);
        dx.get_desktop_screen_base_image(rect, &mut image, 6, 7)
            .unwrap();
        for (x, y) in (0..40).flat_map(|y| (0..50).map(move |x| (x, y))) {
            let expected = if (6..36).contains(&x) && (7..27).contains(&y) {
                Quarters::color(x - 6 + 3, y - 7 + 4)
            } else {
                GRAY
            };
            assert_eq!(
                common::graph::rgba(image.get_pixel(x, y).unwrap()),
                expected,
                "({x}, {y})"
            );
        }
    }
}

#[test]
fn 写す先からはみ出す部分は写さない() {
    let _lock = common::lock();
    let dx = common::builder().not_win(true).init().unwrap();
    let _windows = Quarters::new();
    for (dest_x, dest_y) in [(-15, -10), (5, 5)] {
        let mut image = BaseImage::new(20, 16, ColorData::XRGB8).unwrap();
        image.fill(color(GRAY));
        dx.get_desktop_screen_base_image(QUARTERS, &mut image, dest_x, dest_y)
            .unwrap();
        for (x, y) in (0..16).flat_map(|y| (0..20).map(move |x| (x, y))) {
            let expected = if x >= dest_x && y >= dest_y {
                Quarters::color(x - dest_x, y - dest_y)
            } else {
                GRAY
            };
            assert_eq!(
                common::graph::rgba(image.get_pixel(x, y).unwrap()),
                expected,
                "({x}, {y})"
            );
        }
    }
}

#[test]
fn ディスプレイの外は写さない() {
    let _lock = common::lock();
    let dx = common::builder().not_win(true).init().unwrap();
    // SAFETY: 番号を渡して、値を得るだけである。
    let [left, top, width, height] = [
        SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
        SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN,
    ]
    .map(|index| unsafe { GetSystemMetrics(index) });
    let (right, bottom) = (left + width, top + height);
    let mut image = BaseImage::new(10, 10, ColorData::XRGB8).unwrap();
    image.fill(color([1, 2, 3, 255]));
    // 左上の角の外側の部分は、`image`に残る。
    let window = ColorWindow::new(Rect::new(left, top, left + 20, top + 20), RED);
    to_front(window.0);
    window.paint();
    wait_screen(Rect::new(left, top, left + 20, top + 20), |image| {
        image.pixels.iter().all(|pixel| *pixel == RED)
    });
    let corner = Rect::new(left - 4, top - 3, left + 6, top + 7);
    dx.get_desktop_screen_base_image(corner, &mut image, 0, 0)
        .unwrap();
    for (x, y) in (0..10).flat_map(|y| (0..10).map(move |x| (x, y))) {
        let expected = if x >= 4 && y >= 3 {
            RED
        } else {
            [1, 2, 3, 255]
        };
        assert_eq!(
            common::graph::rgba(image.get_pixel(x, y).unwrap()),
            expected,
            "({x}, {y})"
        );
    }

    for rect in [
        Rect::new(right, top, right + 1, top + 1),
        Rect::new(left, bottom, left + 1, bottom + 1),
        Rect::new(left - 1, top, left, top + 1),
        Rect::new(left, top, left, top + 5),
        Rect::new(left + 5, top + 5, left, top),
    ] {
        assert_invalid_rect(
            dx.get_desktop_screen_base_image(rect, &mut image, 0, 0),
            rect,
        );
    }
    // 端の1画素は写せる。
    let last = Rect::new(right - 1, bottom - 1, right, bottom);
    dx.get_desktop_screen_base_image(last, &mut image, 9, 9)
        .unwrap();
    assert_invalid_rect(
        dx.get_desktop_screen_base_image(last, &mut image, 10, 9),
        last,
    );
}

#[test]
fn デスクトップの画素を画像に写す() {
    let _lock = common::lock();
    let dx = builder().window_init_position(300, 300).init().unwrap();
    let _windows = Quarters::new();
    let graph = dx.make_graph(50, 40).unwrap();
    dx.fill_graph(&graph, color(GRAY)).unwrap();
    let rect = Rect::new(63, 74, 93, 94);
    dx.get_desktop_screen_graph(rect, &graph, 6, 7).unwrap();
    let image = read_back_graph(&dx, &graph, 0).unwrap();
    assert_pixels(&image, |x, y| {
        if (6..36).contains(&x) && (7..27).contains(&y) {
            Quarters::color(x as i32 - 6 + 3, y as i32 - 7 + 4)
        } else {
            GRAY
        }
    });
    // 黒を、透過色として扱わない。
    let black = ColorWindow::new(QUARTERS, BLACK);
    to_front(black.0);
    black.paint();
    wait_screen(QUARTERS, |image| {
        image.pixels.iter().all(|pixel| *pixel == BLACK)
    });
    dx.get_desktop_screen_graph(QUARTERS, &graph, 0, 0).unwrap();
    assert_eq!(read_back_graph(&dx, &graph, 0).unwrap().pixel(9, 9), BLACK);
    dx.fill_graph(&graph, color(GRAY)).unwrap();
    dx.get_other_window_graph(black.0, Rect::new(0, 0, 9, 9), &graph, 0, 0)
        .unwrap();
    assert_eq!(read_back_graph(&dx, &graph, 0).unwrap().pixel(8, 8), BLACK);

    let empty = Rect::new(60, 70, 60, 80);
    assert_invalid_rect(dx.get_desktop_screen_graph(empty, &graph, 0, 0), empty);
}

#[test]
fn ほかのウィンドウの画素を画像に写す() {
    let _lock = common::lock();
    let dx = builder().window_init_position(300, 300).init().unwrap();
    // 画面での位置に関係なく、クライアント領域の座標を使う。
    let window = ColorWindow::new(Rect::new(60, 70, 100, 100), RED);
    // SAFETY: このウィンドウの一部に描くだけである。
    unsafe {
        use dxrust::windows::Win32::{Foundation::COLORREF, Graphics::Gdi::SetPixelV};
        let dc = GetDC(Some(window.0));
        for x in 0..40 {
            SetPixelV(dc, x, 5, COLORREF(0x00ff00)).unwrap();
        }
        ReleaseDC(Some(window.0), dc);
    }
    let graph = dx.make_graph(50, 40).unwrap();
    dx.fill_graph(&graph, color(GRAY)).unwrap();
    // 左上と右下にはみ出す範囲。
    let rect = Rect::new(-2, -1, 100, 100);
    dx.get_other_window_graph(window.0, rect, &graph, 3, 4)
        .unwrap();
    let image = read_back_graph(&dx, &graph, 0).unwrap();
    assert_pixels(&image, |x, y| {
        let (x, y) = (x as i32 - 3 - 2, y as i32 - 4 - 1);
        match (x, y) {
            _ if !(0..40).contains(&x) || !(0..30).contains(&y) => GRAY,
            (_, 5) => GREEN,
            _ => RED,
        }
    });

    let outside = Rect::new(40, 0, 50, 10);
    assert_invalid_rect(
        dx.get_other_window_graph(window.0, outside, &graph, 0, 0),
        outside,
    );
    let hwnd = window.0;
    drop(window);
    for hwnd in [hwnd, HWND::default()] {
        assert_eq!(
            dx.get_other_window_graph(hwnd, rect, &graph, 0, 0),
            Err(WindowError::InvalidHandle.into())
        );
    }
}

/// クライアント領域の全体を読む。
fn window_pixels(hwnd: HWND, width: i32, height: i32) -> Image {
    read_pixels(Some(hwnd), Rect::new(0, 0, width, height))
}

#[test]
fn 裏画面をほかのウィンドウに転送する() {
    let _lock = common::lock();
    let dx = builder().window_init_position(300, 300).init().unwrap();
    draw_pattern(&dx);
    let window = ColorWindow::new(Rect::new(60, 70, 100, 100), GRAY);
    // 中、左上へのはみ出し、右下へのはみ出し。
    for (left, top) in [(5, 6), (-3, -4), (30, 25)] {
        window.paint();
        dx.blt_back_screen_to_window(window.0, left, top).unwrap();
        assert_pixels(&window_pixels(window.0, 40, 30), |x, y| {
            let (x, y) = (x as i32 - left, y as i32 - top);
            if (0..16).contains(&x) && (0..12).contains(&y) {
                pattern(x, y)
            } else {
                GRAY
            }
        });
    }
    // 見えない位置では、何もしない。
    window.paint();
    for (x, y) in [
        (40, 0),
        (0, 30),
        (-16, 0),
        (0, -12),
        (i32::MAX, i32::MAX),
        (i32::MIN, i32::MIN),
    ] {
        assert_eq!(dx.blt_back_screen_to_window(window.0, x, y), Ok(()));
    }
    assert_pixels(&window_pixels(window.0, 40, 30), |_, _| GRAY);
    // 表示する画面には影響しない。
    assert_pixels(&read_back_screen(&dx).unwrap(), |x, y| {
        pattern(x as i32, y as i32)
    });
}

#[test]
fn 裏画面の一部を拡大してほかのウィンドウに転送する() {
    let _lock = common::lock();
    let dx = builder().window_init_position(300, 300).init().unwrap();
    dx.set_full_screen_scaling_mode(FullScreenScalingMode::Nearest);
    draw_pattern(&dx);
    let window = ColorWindow::new(Rect::new(60, 70, 100, 100), GRAY);
    let area = Rect::new(2, 3, 10, 9);
    // 横に3倍、縦に2倍。左上へはみ出す位置と、右下へはみ出す位置も試す。
    for (left, top) in [(4, 5), (-7, -3), (25, 21)] {
        window.paint();
        let dest = Rect::new(left, top, left + 24, top + 12);
        dx.blt_rect_back_screen_to_window(window.0, area, dest)
            .unwrap();
        assert_pixels(&window_pixels(window.0, 40, 30), |x, y| {
            let (x, y) = (x as i32 - left, y as i32 - top);
            if (0..24).contains(&x) && (0..12).contains(&y) {
                pattern(2 + x / 3, 3 + y / 2)
            } else {
                GRAY
            }
        });
    }
    // 等倍。
    for (left, top) in [(1, 2), (-3, -1), (35, 27)] {
        window.paint();
        let dest = Rect::new(left, top, left + 8, top + 6);
        dx.blt_rect_back_screen_to_window(window.0, area, dest)
            .unwrap();
        assert_pixels(&window_pixels(window.0, 40, 30), |x, y| {
            let (x, y) = (x as i32 - left, y as i32 - top);
            if (0..8).contains(&x) && (0..6).contains(&y) {
                pattern(2 + x, 3 + y)
            } else {
                GRAY
            }
        });
    }
}

#[test]
fn 設定した方法で拡大して転送する() {
    let _lock = common::lock();
    let dx = builder().window_init_position(300, 300).init().unwrap();
    clear(&dx, RED);
    fill(&dx, Rect::new(1, 0, 16, 12), BLUE);
    let window = ColorWindow::new(Rect::new(60, 70, 100, 100), GRAY);
    let (area, dest) = (Rect::new(0, 0, 2, 2), Rect::new(0, 0, 40, 30));
    for (scaling, mixed) in [
        (FullScreenScalingMode::Nearest, false),
        (FullScreenScalingMode::Bilinear, true),
    ] {
        dx.set_full_screen_scaling_mode(scaling);
        dx.blt_rect_back_screen_to_window(window.0, area, dest)
            .unwrap();
        let image = window_pixels(window.0, 40, 30);
        assert_eq!((image.pixel(2, 15), image.pixel(37, 15)), (RED, BLUE));
        // 境目の色。
        let [r, _, b, _] = image.pixel(19, 15);
        assert_eq!(r > 0 && b > 0, mixed, "{scaling:?}");
    }
}

#[test]
fn 描いている途中の内容は描き直しで表示しない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    dx.process_message().unwrap();
    clear(&dx, RED);
    dx.screen_flip().unwrap();
    dx.screen_flip().unwrap();
    let blue = color(BLUE);
    dx.draw_box(Rect::new(0, 0, 16, 12), blue, dxrust::ShapeStyle::Fill)
        .unwrap();
    // バッファは2枚ある。
    redraw(handle(&dx));
    redraw(handle(&dx));
    assert_pixels(&presentation(&dx).unwrap().image, |_, _| RED);
    dx.screen_flip().unwrap();
    assert_pixels(&read_back_screen(&dx).unwrap(), |_, _| BLUE);
}

#[test]
fn シャドウマップに描いている間は表示先に写さない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    dx.process_message().unwrap();
    let window = ColorWindow::new(Rect::new(60, 70, 100, 100), GRAY);
    let map = dx.make_shadow_map(16, 16).unwrap();
    let shown = presentation(&dx).unwrap().present_count;
    dx.shadow_map_draw(&map, || {
        let error = Err(GraphicsError::ShadowMapDrawing.into());
        assert_eq!(dx.blt_back_screen_to_window(window.0, 0, 0), error);
        redraw(handle(&dx));
        Ok::<_, Error>(())
    })
    .unwrap();
    assert_eq!(presentation(&dx).unwrap().present_count, shown);
}

#[test]
fn 転送の範囲を検査する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let window = ColorWindow::new(Rect::new(60, 70, 100, 100), GRAY);
    let (area, dest) = (Rect::new(0, 0, 16, 12), Rect::new(0, 0, 8, 8));
    let blt = |area, dest| dx.blt_rect_back_screen_to_window(window.0, area, dest);
    for area in [
        Rect::new(0, 0, 17, 12),
        Rect::new(0, 0, 16, 13),
        Rect::new(-1, 0, 16, 12),
        Rect::new(0, -1, 16, 12),
        Rect::new(3, 3, 3, 8),
        Rect::new(3, 3, 2, 8),
    ] {
        assert_invalid_rect(blt(area, dest), area);
    }
    for dest in [
        Rect::new(0, 0, 0, 8),
        Rect::new(0, 8, 8, 0),
        Rect::new(-32769, 0, 8, 8),
        Rect::new(0, 0, 8, 32768),
    ] {
        assert_invalid_argument(blt(area, dest), "dest");
    }
    assert_eq!(blt(area, Rect::new(-32768, -32768, 32767, 32767)), Ok(()));

    for hwnd in [HWND::default(), HWND(0x7fff_0000 as *mut _)] {
        let error = Err(WindowError::InvalidHandle.into());
        assert_eq!(dx.blt_back_screen_to_window(hwnd, 0, 0), error);
        assert_eq!(
            dx.blt_back_screen_to_window(hwnd, i32::MAX, i32::MAX),
            error
        );
        assert_eq!(dx.blt_rect_back_screen_to_window(hwnd, area, dest), error);
        assert_eq!(dx.set_screen_flip_target_window(hwnd, 1.0, 1.0), error);
    }
}

/// 2枚のバッファの両方に表示し、表示先の内容を返す。
fn flip_to_target(dx: &Dx) -> Image {
    dx.screen_flip().unwrap();
    dx.screen_flip().unwrap();
    flip_target_presentation(dx).unwrap().unwrap().image
}

#[test]
fn ほかのウィンドウに表示する() {
    let _lock = common::lock();
    let dx = builder()
        .window_init_position(300, 300)
        .window_size_extend_rate(2.0, 1.0)
        .init()
        .unwrap();
    dx.set_full_screen_scaling_mode(FullScreenScalingMode::Nearest);
    assert_eq!(flip_target_presentation(&dx), Ok(None));
    let window = ColorWindow::new(Rect::new(60, 70, 160, 130), BLACK);
    draw_pattern(&dx);
    dx.set_background_color(GRAY[0], GRAY[1], GRAY[2], 255);
    let shown = presentation(&dx).unwrap().present_count;

    // メインウィンドウの拡大率を掛ける。端数は切り捨てる。
    for (scale, size, rate) in [
        ((1.0, 1.0), (32, 12), (2, 1)),
        ((1.5, 2.0), (48, 24), (3, 2)),
        ((0.5, 1.09), (16, 13), (1, 0)),
    ] {
        dx.set_screen_flip_target_window(window.0, scale.0, scale.1)
            .unwrap();
        let image = flip_to_target(&dx);
        assert_eq!((image.width, image.height), (100, 60));
        assert_pixels(&image, |x, y| {
            let (x, y) = (x as i32, y as i32);
            if x >= size.0 || y >= size.1 {
                GRAY
            } else if rate.1 == 0 {
                // 13段のうち、`(y + 0.5) × 12 ÷ 13`の行。
                pattern(x, (2 * y + 1) * 12 / 26)
            } else {
                pattern(x / rate.0, y / rate.1)
            }
        });
    }
    // メインウィンドウには表示しない。
    assert_eq!(presentation(&dx).unwrap().present_count, shown);

    // 大きさが変わったら、合わせる。
    // SAFETY: このスレッドのウィンドウの大きさを変えるだけである。
    unsafe { SetWindowPos(window.0, None, 0, 0, 30, 20, SWP_NOMOVE) }.unwrap();
    let image = flip_to_target(&dx);
    assert_eq!((image.width, image.height), (30, 20));

    dx.clear_screen_flip_target_window().unwrap();
    assert_eq!(flip_target_presentation(&dx), Ok(None));
    dx.screen_flip().unwrap();
    assert_eq!(presentation(&dx).unwrap().present_count, shown + 1);
    // 解除した後に、同じウィンドウをもう一度設定できる。
    dx.set_screen_flip_target_window(window.0, 1.0, 1.0)
        .unwrap();
    flip_to_target(&dx);
}

#[test]
fn 表示先を続けて替える() {
    // `Flip`の方式では、1つのウィンドウに2つのスワップチェインを作れない。
    let _lock = common::lock();
    for effect in [SwapEffect::FlipSequential, SwapEffect::FlipDiscard] {
        let dx = builder().use_direct3d11_swap_effect(effect).init().unwrap();
        let windows = [60, 200].map(|x| ColorWindow::new(Rect::new(x, 70, x + 50, 100), BLACK));
        clear(&dx, RED);
        for index in [0, 1, 0, 1] {
            for scale in [1.0, 2.0] {
                dx.set_screen_flip_target_window(windows[index].0, scale, scale)
                    .unwrap();
            }
            dx.screen_flip().unwrap();
        }
        // 表示した後に、表示せずに続けて替える。
        for index in [0, 1, 0] {
            dx.set_screen_flip_target_window(windows[index].0, 1.0, 1.0)
                .unwrap();
        }
        dx.screen_flip().unwrap();
        dx.clear_screen_flip_target_window().unwrap();
        dx.set_screen_flip_target_window(windows[0].0, 1.0, 1.0)
            .unwrap();
        dx.screen_flip().unwrap();
    }
}

#[test]
fn 表示先のウィンドウが破棄されていれば何もしない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let window = ColorWindow::new(Rect::new(60, 70, 160, 130), BLACK);
    dx.set_screen_flip_target_window(window.0, 1.0, 1.0)
        .unwrap();
    drop(window);
    let shown = presentation(&dx).unwrap().present_count;
    assert_eq!(dx.screen_flip(), Ok(()));
    assert_eq!(presentation(&dx).unwrap().present_count, shown);
    let other = ColorWindow::new(Rect::new(60, 70, 160, 130), BLACK);
    dx.set_screen_flip_target_window(other.0, 1.0, 1.0).unwrap();
    clear(&dx, RED);
    assert_eq!(flip_to_target(&dx).pixel(15, 11), RED);
}

#[test]
fn 表示先の引数を検査する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let window = ColorWindow::new(Rect::new(60, 70, 160, 130), BLACK);
    for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let set = |x, y| dx.set_screen_flip_target_window(window.0, x, y);
        assert_invalid_argument(set(value, 1.0), "scale_x");
        assert_invalid_argument(set(1.0, value), "scale_y");
    }
    assert_invalid_argument(
        dx.set_screen_flip_target_window(handle(&dx), 1.0, 1.0),
        "hwnd",
    );
    assert_eq!(flip_target_presentation(&dx), Ok(None));
    assert_eq!(dx.clear_screen_flip_target_window(), Ok(()));
}

/// 非アクティブにして`process_message`を呼び、待つ間に描き直させて、表示した内容を返す。
/// `shows_pause`は、待ち始めたときに停止中の画像を表示するか。
fn shown_while_waiting(dx: &Dx, shows_pause: bool) -> Image {
    let hwnd = handle(dx);
    let count = presentation(dx).unwrap().present_count;
    let paints = Rc::new(Cell::new(0));
    let counter = Rc::clone(&paints);
    dx.set_hook_win_proc(move |_, message, _, _| {
        match message {
            WM_PAINT => counter.set(counter.get() + 1),
            WM_APP => {
                // バッファは2枚あるため、両方に同じ内容を表示させる。
                redraw(hwnd);
                redraw(hwnd);
                send(hwnd, WM_ACTIVATE, 1, 0);
            }
            _ => {}
        }
        None
    });
    send(hwnd, WM_ACTIVATE, 0, 0);
    let sender = common::post_later(dx, Duration::from_millis(500), WM_APP, 0);
    assert_eq!(dx.process_message(), Ok(true));
    sender.join().unwrap();
    dx.clear_hook_win_proc();
    let result = presentation(dx).unwrap();
    assert!(paints.get() > 0);
    assert_eq!(
        result.present_count,
        count + u32::from(shows_pause) + paints.get()
    );
    result.image
}

#[test]
fn 停止中に画像を表示する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    dx.set_full_screen_scaling_mode(FullScreenScalingMode::Nearest);
    dx.process_message().unwrap();
    dx.set_always_run_flag(false);
    clear(&dx, BLUE);
    dx.screen_flip().unwrap();

    // 設定しなければ、前に表示した内容のままにする。
    assert_pixels(&shown_while_waiting(&dx, false), |_, _| BLUE);

    // 黒も透過色として扱わない。アルファも使わない。
    let mut pixels: Vec<_> = (0..16 * 12).map(|i| pattern(i % 16, i / 16)).collect();
    pixels[0] = BLACK;
    pixels[20][3] = 0;
    let image = base_image(ColorData::ARGB8, 16, &pixels);
    dx.load_pause_graph(&image).unwrap();
    assert_pixels(&shown_while_waiting(&dx, true), |x, y| {
        let [r, g, b, _] = pixels[(y * 16 + x) as usize];
        [r, g, b, 255]
    });
    // 裏画面は変わらない。次の`screen_flip`で、画面の表示に戻る。
    assert_pixels(&read_back_screen(&dx).unwrap(), |_, _| BLUE);
    dx.screen_flip().unwrap();
    dx.screen_flip().unwrap();
    assert_pixels(&presentation(&dx).unwrap().image, |_, _| BLUE);
    redraw(handle(&dx));
    redraw(handle(&dx));
    assert_pixels(&presentation(&dx).unwrap().image, |_, _| BLUE);

    // 失敗したら、前の画像が残る。
    assert!(matches!(
        dx.load_pause_graph(&b"broken"[..]),
        Err(Error::ImageFile(ImageFileError::UnknownFormat))
    ));
    assert_eq!(shown_while_waiting(&dx, true).pixel(5, 6), pattern(5, 6));
    dx.clear_pause_graph().unwrap();
    assert_pixels(&shown_while_waiting(&dx, false), |_, _| BLUE);
}

#[test]
fn 描き直しをしない設定では停止中の画像も表示しない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    dx.process_message().unwrap();
    dx.set_always_run_flag(false);
    dx.load_pause_graph(&pattern_image(16, 12)).unwrap();
    dx.set_use_dx_lib_wm_paint_process(false);
    let shown = presentation(&dx).unwrap().present_count;
    let hwnd = handle(&dx);
    send(hwnd, WM_ACTIVATE, 0, 0);
    let waited = Rc::new(Cell::new(false));
    let received = Rc::clone(&waited);
    dx.set_hook_win_proc(move |_, message, _, _| {
        if message == WM_APP {
            received.set(true);
            send(hwnd, WM_ACTIVATE, 1, 0);
        }
        None
    });
    let sender = common::post_later(&dx, Duration::from_millis(500), WM_APP, 0);
    dx.process_message().unwrap();
    sender.join().unwrap();
    assert!(waited.get());
    assert_eq!(presentation(&dx).unwrap().present_count, shown);
}

#[test]
fn 大きすぎる停止中の画像をエラーにする() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    dx.load_pause_graph(&BaseImage::new(16384, 1, ColorData::XRGB8).unwrap())
        .unwrap();
    let image = BaseImage::new(16385, 1, ColorData::XRGB8).unwrap();
    assert_invalid_argument(dx.load_pause_graph(&image), "source");
}

#[test]
fn 停止中の画像を画面の全体に広げる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    dx.process_message().unwrap();
    dx.set_always_run_flag(false);
    let image = base_image(ColorData::XRGB8, 2, &[RED, BLUE]);
    dx.load_pause_graph(&image).unwrap();
    let shown = shown_while_waiting(&dx, true);
    // 左右の画素の中心より外側は、1つの色になる。
    for y in 0..12 {
        for x in 0..4 {
            assert_eq!(shown.pixel(x, y), RED);
            assert_eq!(shown.pixel(15 - x, y), BLUE);
        }
    }
    let middle = shown.pixel(8, 6);
    assert!(middle[0] > 0 && middle[2] > 0, "{middle:?}");
}

#[test]
fn 利用者の画像を表示した後の描き直しは同じ画像を表示する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    dx.set_full_screen_scaling_mode(FullScreenScalingMode::Nearest);
    clear(&dx, BLUE);
    let image = pattern_image(16, 12);
    dx.screen_flip_user_screen_image(&image).unwrap();
    redraw(handle(&dx));
    assert_pixels(&presentation(&dx).unwrap().image, |x, y| {
        pattern(x as i32, y as i32)
    });
    dx.screen_flip().unwrap();
    redraw(handle(&dx));
    assert_pixels(&presentation(&dx).unwrap().image, |_, _| BLUE);
}

#[test]
fn 描画を使わなければエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let window = ColorWindow::new(Rect::new(60, 70, 160, 130), BLACK);
    let rect = Rect::new(0, 0, 8, 8);
    for result in [
        dx.blt_back_screen_to_window(window.0, 0, 0),
        dx.blt_rect_back_screen_to_window(window.0, rect, rect),
        dx.set_screen_flip_target_window(window.0, 1.0, 1.0),
        dx.clear_screen_flip_target_window(),
        dx.load_pause_graph("ない.png"),
        dx.clear_pause_graph(),
        dx.update_trans_color_window_rgn(color(BLACK)),
    ] {
        assert_eq!(result, Err(GraphicsError::Disabled.into()));
    }
    // 描き直しの通知が届いても、異常終了しない。
    redraw(handle(&dx));
    assert!(dx.paint_message_flag());
}

#[test]
fn 透明にした部分の色を保つ() {
    // 拡大しても、透過色と混ざった色を作らない。補間する設定でも同じである。
    let _lock = common::lock();
    let dx = builder()
        .window_init_position(60, 70)
        .window_style_mode(dxrust::WindowStyleMode::NoTitleBar)
        .window_size_extend_rate(3.0, 3.0)
        .use_back_buffer_trans_color(Some(color(GREEN)))
        .init()
        .unwrap();
    dx.set_full_screen_scaling_mode(FullScreenScalingMode::Bilinear);
    clear(&dx, GREEN);
    fill(&dx, Rect::new(4, 4, 8, 8), RED);
    let back = ColorWindow::new(Rect::new(40, 50, 200, 200), BLUE);
    for hwnd in [back.0, handle(&dx)] {
        to_front(hwnd);
    }
    back.paint();
    dx.screen_flip().unwrap();
    let expected = |x: u32, y: u32| {
        if (12..24).contains(&x) && (12..24).contains(&y) {
            RED
        } else {
            BLUE
        }
    };
    let image = wait_screen(Rect::new(60, 70, 108, 106), |image| {
        (0..36).all(|y| (0..48).all(|x| image.pixel(x, y) == expected(x, y)))
    });
    assert_pixels(&image, expected);
}
