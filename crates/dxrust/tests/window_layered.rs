//! ウィンドウの形と、透明な部分を持つウィンドウの試験。

#![cfg(windows)]

mod common;

use std::time::Duration;

use common::{
    graph::{Rgba, base_image, clear, color},
    window::{ColorWindow, client_rect, ex_style, handle, redraw, send, wait_screen, window_rect},
};
use dxrust::{
    BaseImage,
    ColorData,
    CoreError,
    Dx,
    DxBuilder,
    Error,
    FullScreenScalingMode,
    Rect,
    WindowError,
    WindowRgn,
    WindowStyleMode,
    testing::{Image, presentation},
    windows::Win32::{
        Foundation::{HWND, POINT},
        Graphics::Gdi::{
            CreateRectRgn,
            DeleteObject,
            GDI_REGION_TYPE,
            GetWindowRgn,
            HRGN,
            NULLREGION,
            PtInRegion,
            RGN_ERROR,
        },
        System::Threading::{GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources},
        UI::WindowsAndMessaging::{
            HWND_TOPMOST,
            SWP_NOACTIVATE,
            SWP_NOMOVE,
            SWP_NOSIZE,
            SetWindowPos,
            WM_ACTIVATE,
            WM_APP,
            WS_EX_LAYERED,
            WS_EX_TOOLWINDOW,
            WS_EX_TRANSPARENT,
            WindowFromPoint,
        },
    },
};

const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];

/// ウィンドウに設定されている領域。
struct ActualRgn {
    region: HRGN,
    kind: GDI_REGION_TYPE,
}

impl ActualRgn {
    fn of(hwnd: HWND) -> Self {
        // SAFETY: 作った領域に、ウィンドウの領域の写しを受け取る。
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            let kind = GetWindowRgn(hwnd, region);
            Self { region, kind }
        }
    }

    /// 領域が設定されていない。
    fn is_none(&self) -> bool {
        self.kind == RGN_ERROR
    }
}

impl Drop for ActualRgn {
    fn drop(&mut self) {
        // SAFETY: 所有している領域である。
        let _ = unsafe { DeleteObject(self.region.into()) };
    }
}

fn contains(region: HRGN, x: i32, y: i32) -> bool {
    // SAFETY: 調べるだけである。
    unsafe { PtInRegion(region, x, y) }.as_bool()
}

/// `size`より1画素広い範囲で、領域が`expected`と一致することを確かめる。
#[track_caller]
fn assert_region(region: HRGN, size: (i32, i32), expected: impl Fn(i32, i32) -> bool) {
    for y in -1..=size.1 {
        for x in -1..=size.0 {
            let inside = (0..size.0).contains(&x) && (0..size.1).contains(&y);
            let expected = inside && expected(x, y);
            assert_eq!(contains(region, x, y), expected, "({x}, {y})");
        }
    }
}

/// 枠がなく、裏画面とウィンドウの座標が同じになる設定。
fn borderless() -> DxBuilder {
    common::builder()
        .graph_mode(64, 48)
        .window_style_mode(WindowStyleMode::NoTitleBar)
        .window_init_position(100, 100)
}

fn fill(dx: &Dx, rect: Rect, color: Rgba) {
    dx.set_background_color(color[0], color[1], color[2], color[3]);
    dx.clear_draw_screen_rect(rect).unwrap();
}

#[test]
fn 条件を満たす画素の領域を作る() {
    // 行ごとに違う、複数の範囲。左右の端に接するものと、同じ範囲が続く行を含む。
    let pattern = |x: i32, y: i32| match y {
        0 | 1 => !(2..5).contains(&x),
        2 => x == 3,
        4 => x < 7,
        _ => y == 5 && x >= 6,
    };
    let region = WindowRgn::from_fn(8, 7, |x, y| pattern(x as i32, y as i32)).unwrap();
    assert_region(region.handle(), (8, 7), pattern);

    // 5000個の矩形になる市松模様。
    let checker = |x: i32, y: i32| (x + y) % 2 == 0;
    let region = WindowRgn::from_fn(100, 100, |x, y| checker(x as i32, y as i32)).unwrap();
    assert_region(region.handle(), (100, 100), checker);
}

#[test]
fn 条件を満たす画素がなければ空の領域を作る() {
    for (width, height, value) in [(4, 4, false), (0, 4, true), (4, 0, true)] {
        let region = WindowRgn::from_fn(width, height, |_, _| value).unwrap();
        assert_region(region.handle(), (4, 4), |_, _| false);
    }
}

#[test]
fn 領域を破棄すると解放し手放せば残す() {
    let region = WindowRgn::from_fn(3, 2, |_, _| true).unwrap();
    let handle = region.into_handle();
    assert_region(handle, (3, 2), |_, _| true);
    // SAFETY: 所有権を受け取った領域である。
    assert!(unsafe { DeleteObject(handle.into()) }.as_bool());

    // 解放した後のハンドルを使った結果は決まっていないため、プロセスが持つGDIのオブジェクトの数で確かめる。
    // SAFETY: このプロセスの数を調べるだけである。
    let count = || unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
    let before = count();
    for _ in 0..1000 {
        WindowRgn::from_fn(3, 2, |x, y| x != y).unwrap();
    }
    // 並行して動く試験も、オブジェクトを使う。
    let increase = count().saturating_sub(before);
    assert!(increase < 500, "{increase}個増えた");
}

#[test]
fn 透過色でない画素の領域を作る() {
    let rgb = [1, 2, 3, 255];
    // アルファだけが違う画素は、透過色と同じに扱う。1つの成分だけが違う画素は、違う色とする。
    let pixels = [
        rgb,
        [1, 2, 3, 0],
        [0, 2, 3, 255],
        [1, 0, 3, 255],
        [1, 2, 0, 255],
        [3, 2, 1, 255],
    ];
    let expected = |x: i32, y: i32| (x, y) != (0, 0) && (x, y) != (1, 0);
    let image = base_image(ColorData::ARGB8, 3, &pixels);
    for trans_color in [rgb, [1, 2, 3, 9]] {
        let region = WindowRgn::from_base_image(&image, color(trans_color)).unwrap();
        assert_region(region.handle(), (3, 2), expected);
    }
}

#[test]
fn どの形式の画像でも透過色を判定する() {
    let pixels = [RED, GREEN, GREEN, BLUE];
    for color_data in [
        ColorData::ARGB8,
        ColorData::XRGB8,
        ColorData::RGB8,
        ColorData::R5G6B5,
        ColorData::ARGBF32,
    ] {
        let image = base_image(color_data, 2, &pixels);
        let region = WindowRgn::from_base_image(&image, color(GREEN)).unwrap();
        assert_region(region.handle(), (2, 2), |x, y| x == y);
    }
    let mut image = BaseImage::new(2, 2, ColorData::PAL8).unwrap();
    let palette = image.palette_mut().unwrap();
    (palette[1], palette[2]) = (color(GREEN), color(RED));
    for (x, y, index) in [(0, 0, 2), (1, 0, 1), (0, 1, 1), (1, 1, 2)] {
        let pitch = image.pitch();
        image.data_mut()[y * pitch + x] = index;
    }
    let region = WindowRgn::from_base_image(&image, color(GREEN)).unwrap();
    assert_region(region.handle(), (2, 2), |x, y| x == y);
}

#[test]
fn ウィンドウの形を設定して解除する() {
    let _lock = common::lock();
    let dx = borderless().init().unwrap();
    assert!(!dx.use_window_rgn_flag());
    assert!(ActualRgn::of(handle(&dx)).is_none());

    let shape = |x: i32, y: i32| x < 20 || y == 30;
    for shape in [shape, |x, y| x == y] {
        let region = WindowRgn::from_fn(64, 48, |x, y| shape(x as i32, y as i32)).unwrap();
        dx.set_window_rgn(Some(region)).unwrap();
        assert!(dx.use_window_rgn_flag());
        assert_region(ActualRgn::of(handle(&dx)).region, (64, 48), shape);
    }

    dx.set_window_rgn(None).unwrap();
    assert!(!dx.use_window_rgn_flag());
    assert!(ActualRgn::of(handle(&dx)).is_none());
}

#[test]
fn 画像ファイルの黒でない部分をウィンドウの形にする() {
    let _lock = common::lock();
    let dx = borderless().init().unwrap();
    let folder = common::TempDir::new();
    // アルファが0でも、黒でなければ形に含める。
    let pixels = [
        [0, 0, 0, 255],
        [1, 0, 0, 0],
        [0, 1, 0, 255],
        [0, 0, 1, 255],
        [0, 0, 0, 0],
        [255, 255, 255, 255],
    ];
    let path = folder.0.join("shape.png");
    dx.save_base_image_to_png(&path, &base_image(ColorData::ARGB8, 3, &pixels), 6)
        .unwrap();
    let expected = |x: i32, y: i32| (x, y) != (0, 0) && (x, y) != (1, 1);
    dx.set_window_rgn_graph(&path).unwrap();
    assert!(dx.use_window_rgn_flag());
    assert_region(ActualRgn::of(handle(&dx)).region, (3, 2), expected);

    // 失敗したら、形は変わらない。
    assert!(matches!(
        dx.set_window_rgn_graph(folder.0.join("ない.png")),
        Err(Error::Core(CoreError::File(_)))
    ));
    let broken = folder.write("broken.png", b"broken");
    assert!(dx.set_window_rgn_graph(broken).is_err());
    assert!(dx.use_window_rgn_flag());
    assert_region(ActualRgn::of(handle(&dx)).region, (3, 2), expected);
}

#[test]
fn 裏画面の透過色でない部分をウィンドウの形にする() {
    let _lock = common::lock();
    let dx = borderless().init().unwrap();
    clear(&dx, GREEN);
    fill(&dx, Rect::new(10, 20, 30, 25), RED);
    fill(&dx, Rect::new(63, 47, 64, 48), [0, 254, 0, 255]);
    dx.update_trans_color_window_rgn(color(GREEN)).unwrap();
    assert!(dx.use_window_rgn_flag());
    assert_region(ActualRgn::of(handle(&dx)).region, (64, 48), |x, y| {
        Rect::new(10, 20, 30, 25).contains_rect(Rect::new(x, y, x + 1, y + 1)) || (x, y) == (63, 47)
    });

    // 描き直すと、新しい内容に合わせる。すべて透過色なら、何も残らない。
    clear(&dx, GREEN);
    dx.update_trans_color_window_rgn(color(GREEN)).unwrap();
    assert_eq!(ActualRgn::of(handle(&dx)).kind, NULLREGION);
}

#[test]
fn 枠と拡大に合わせて裏画面の形を写す() {
    let _lock = common::lock();
    let dx = borderless()
        .window_style_mode(WindowStyleMode::Default)
        .window_size_extend_rate(3.0, 2.0)
        .init()
        .unwrap();
    // 補間すると、境目に透過色でない色が生じる。
    dx.set_full_screen_scaling_mode(FullScreenScalingMode::Bilinear);
    clear(&dx, GREEN);
    fill(&dx, Rect::new(10, 20, 30, 25), RED);
    dx.update_trans_color_window_rgn(color(GREEN)).unwrap();
    let hwnd = handle(&dx);
    let (window, client) = (window_rect(hwnd), client_rect(hwnd));
    let (left, top) = (client.left - window.left, client.top - window.top);
    assert!(top > 0, "タイトルバーがない");
    let size = (window.width() as i32, window.height() as i32);
    assert_region(ActualRgn::of(hwnd).region, size, |x, y| {
        (30..90).contains(&(x - left)) && (40..50).contains(&(y - top))
    });
}

#[test]
fn 表示する範囲と画面の外側に合わせて裏画面の形を写す() {
    let _lock = common::lock();
    // 裏画面の(4, 0)から8×12の範囲だけを、3倍にして表示する。
    let dx = borderless()
        .graph_mode(16, 12)
        .graph_display_area(Rect::new(4, 0, 12, 12))
        .window_size_extend_rate(8.0, 4.0)
        .init()
        .unwrap();
    clear(&dx, GREEN);
    fill(&dx, Rect::new(0, 3, 6, 5), RED);
    dx.update_trans_color_window_rgn(color(GREEN)).unwrap();
    let client = client_rect(handle(&dx));
    let (width, height) = (client.width() as i32, client.height() as i32);
    assert_eq!((width % 8, height % 12), (0, 0));
    let (x_rate, y_rate) = (width / 8, height / 12);
    assert_region(
        ActualRgn::of(handle(&dx)).region,
        (width, height),
        |x, y| (0..2).contains(&(x / x_rate)) && (3..5).contains(&(y / y_rate)),
    );
    drop(dx);

    // 最大化すると、上下に画面の外側ができる。そこは形に含めない。
    let dx = maximized().init().unwrap();
    clear(&dx, RED);
    dx.update_trans_color_window_rgn(color(GREEN)).unwrap();
    let hwnd = handle(&dx);
    let (window, client) = (window_rect(hwnd), client_rect(hwnd));
    let region = ActualRgn::of(hwnd);
    let at = |x: i32, y: i32| {
        let offset = (client.left - window.left, client.top - window.top);
        contains(region.region, x + offset.0, y + offset.1)
    };
    let (width, height) = (client.width() as i32, client.height() as i32);
    let top = (height - width / 8) / 2;
    for x in [0, width / 2, width - 1] {
        for (y, expected) in [
            (0, false),
            (top - 2, false),
            (top + 2, true),
            (height / 2, true),
            (height - top - 2, true),
            (height - top + 2, false),
            (height - 1, false),
        ] {
            assert_eq!(at(x, y), expected, "({x}, {y})");
        }
    }
}

/// 横長の裏画面を、最大化したウィンドウに表示する設定。上下に、画面の外側ができる。
fn maximized() -> DxBuilder {
    borderless()
        .graph_mode(64, 8)
        .window_style_mode(WindowStyleMode::StartMaximized)
}

#[test]
fn 透過色がなければ画面の外側を背景色にする() {
    let _lock = common::lock();
    let dx = maximized()
        .use_update_layered_window_flag(true)
        .init()
        .unwrap();
    let _back = place_over_blue(&dx);
    clear(&dx, RED);
    dx.set_background_color(1, 2, 3, 0);
    dx.screen_flip().unwrap();
    let client = client_rect(handle(&dx));
    for (y, expected) in [
        (client.top, [1, 2, 3, 255]),
        ((client.top + client.bottom) / 2, RED),
    ] {
        let rect = Rect::new(client.left, y, client.left + 4, y + 1);
        let image = wait_screen(rect, |image| image.pixels == [expected; 4]);
        assert_eq!(image.pixels, [expected; 4]);
    }
}

#[test]
fn 最小化している間は裏画面の形を写さない() {
    let _lock = common::lock();
    let dx = borderless().init().unwrap();
    clear(&dx, RED);
    dx.set_window_minimize_flag(true).unwrap();
    dx.update_trans_color_window_rgn(color(GREEN)).unwrap();
    assert!(!dx.use_window_rgn_flag());
    assert!(ActualRgn::of(handle(&dx)).is_none());
}

/// 透明な部分を持つウィンドウの、拡張様式の値だけを返す。
fn layered_style(dx: &Dx) -> u32 {
    ex_style(handle(dx)) & (WS_EX_LAYERED | WS_EX_TRANSPARENT).0
}

const LAYERED: u32 = WS_EX_LAYERED.0;
const TRANSPARENT: u32 = WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;

#[test]
fn 透明な部分を持つ様式に切り替える() {
    let _lock = common::lock();
    let dx = borderless().init().unwrap();
    let (rect, size) = (window_rect(handle(&dx)), dx.window_size());
    assert_eq!(layered_style(&dx), 0);
    // マウスの設定だけでは変わらない。
    dx.set_use_mouse_event_transparent_window_flag(true)
        .unwrap();
    assert_eq!(layered_style(&dx), 0);
    dx.set_use_back_buffer_trans_color(Some(color(GREEN)))
        .unwrap();
    assert_eq!(layered_style(&dx), TRANSPARENT);
    dx.set_use_mouse_event_transparent_window_flag(false)
        .unwrap();
    assert_eq!(layered_style(&dx), LAYERED);
    // どちらか一方が有効なら、様式を保つ。
    dx.set_use_update_layered_window_flag(true).unwrap();
    dx.set_use_back_buffer_trans_color(None).unwrap();
    assert_eq!(layered_style(&dx), LAYERED);
    dx.set_use_update_layered_window_flag(false).unwrap();
    assert_eq!(layered_style(&dx), 0);
    assert_eq!(window_rect(handle(&dx)), rect);
    assert_eq!(dx.window_size(), size);
}

#[test]
fn フルスクリーンの間は透明な部分を持たない() {
    let _lock = common::lock();
    let dx = borderless()
        .window_style_mode(WindowStyleMode::ToolWindow)
        .use_update_layered_window_flag(true)
        .use_mouse_event_transparent_window_flag(true)
        .init()
        .unwrap();
    let tool = |dx: &Dx| ex_style(handle(dx)) & WS_EX_TOOLWINDOW.0 != 0;
    assert_eq!(layered_style(&dx), TRANSPARENT);
    assert!(tool(&dx));
    dx.change_window_mode(false).unwrap();
    assert_eq!(layered_style(&dx), 0);
    assert!(!tool(&dx));
    let image = BaseImage::new(8, 8, ColorData::ARGB8).unwrap();
    assert_eq!(
        dx.update_layered_window_for_base_image(&image),
        Err(WindowError::NotLayered.into())
    );
    dx.change_window_mode(true).unwrap();
    assert_eq!(layered_style(&dx), TRANSPARENT);
    assert!(tool(&dx));
}

#[test]
fn 設定していなければ画像で内容を決められない() {
    let _lock = common::lock();
    // 透過色の設定だけでは、使えるようにならない。
    let dx = borderless()
        .use_back_buffer_trans_color(Some(color(GREEN)))
        .init()
        .unwrap();
    assert_eq!(layered_style(&dx), LAYERED);
    let rect = window_rect(handle(&dx));
    let image = BaseImage::new(8, 8, ColorData::ARGB8).unwrap();
    for result in [
        dx.update_layered_window_for_base_image(&image),
        dx.update_layered_window_for_premultiplied_alpha_base_image(&image),
    ] {
        assert_eq!(result, Err(WindowError::NotLayered.into()));
    }
    assert_eq!(window_rect(handle(&dx)), rect);
}

#[test]
fn クライアント領域を画像の大きさにする() {
    let _lock = common::lock();
    for style in [WindowStyleMode::NoTitleBar, WindowStyleMode::Default] {
        let dx = borderless()
            .window_style_mode(style)
            .use_update_layered_window_flag(true)
            .init()
            .unwrap();
        let hwnd = handle(&dx);
        let (window, client) = (window_rect(hwnd), client_rect(hwnd));
        let image = BaseImage::new(41, 23, ColorData::ARGB8).unwrap();
        let part = image.derivation(Rect::new(1, 2, 31, 22)).unwrap();
        dx.update_layered_window_for_base_image(&image).unwrap();
        assert_eq!(
            client_rect(hwnd),
            Rect::new(client.left, client.top, client.left + 41, client.top + 23)
        );
        dx.update_layered_window_for_premultiplied_alpha_base_image(&part)
            .unwrap();
        assert_eq!(
            client_rect(hwnd),
            Rect::new(client.left, client.top, client.left + 30, client.top + 20)
        );
        let moved = window_rect(hwnd);
        assert_eq!((moved.left, moved.top), (window.left, window.top));

        dx.set_window_minimize_flag(true).unwrap();
        assert_eq!(dx.update_layered_window_for_base_image(&image), Ok(()));
        dx.set_window_minimize_flag(false).unwrap();
        assert_eq!(
            (client_rect(hwnd).width(), client_rect(hwnd).height()),
            (30, 20)
        );
    }
}

/// 後ろに青いウィンドウを置いて、手前に`dx`のウィンドウを出す。
fn place_over_blue(dx: &Dx) -> ColorWindow {
    let back = ColorWindow::new(Rect::new(80, 80, 240, 240), BLUE);
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    for hwnd in [back.0, handle(dx)] {
        // SAFETY: このスレッドのウィンドウを、手前に出すだけである。
        unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) }.unwrap();
    }
    back.paint();
    back
}

/// `(100, 100)`からの画面が、`expected`と`tolerance`以内の差で一致するまで待つ。
#[track_caller]
fn assert_screen(size: (i32, i32), tolerance: u8, expected: impl Fn(u32, u32) -> Rgba) {
    let near = |image: &Image, x: u32, y: u32| {
        let (actual, expected) = (image.pixel(x, y), expected(x, y));
        std::iter::zip(actual, expected).all(|(a, b)| a.abs_diff(b) <= tolerance)
    };
    let rect = Rect::new(100, 100, 100 + size.0, 100 + size.1);
    let points = || (0..size.1 as u32).flat_map(|y| (0..size.0 as u32).map(move |x| (x, y)));
    let image = wait_screen(rect, |image| points().all(|(x, y)| near(image, x, y)));
    for (x, y) in points() {
        let (actual, expected) = (image.pixel(x, y), expected(x, y));
        assert!(
            near(&image, x, y),
            "({x}, {y}): {actual:?}, 期待値: {expected:?}"
        );
    }
}

#[test]
fn 裏画面の透過色の部分を透明にして表示する() {
    let _lock = common::lock();
    let dx = borderless()
        .use_back_buffer_trans_color(Some(color(GREEN)))
        .init()
        .unwrap();
    let back = place_over_blue(&dx);
    clear(&dx, GREEN);
    // アルファが0でも、色が違えば不透明にする。
    fill(&dx, Rect::new(10, 20, 30, 25), [255, 0, 0, 0]);
    // 透過色と少しだけ違う色。
    fill(&dx, Rect::new(40, 0, 64, 10), [0, 254, 0, 255]);
    let expected = |x: u32, y: u32| {
        if (10..30).contains(&x) && (20..25).contains(&y) {
            RED
        } else if x >= 40 && y < 10 {
            [0, 254, 0, 255]
        } else {
            BLUE
        }
    };
    dx.screen_flip().unwrap();
    assert_screen((64, 48), 0, expected);

    // クリックは、見えているウィンドウが受け取る。
    // SAFETY: 位置を渡して調べるだけである。
    let at = |x, y| unsafe { WindowFromPoint(POINT { x, y }) };
    assert_eq!(at(115, 122), handle(&dx));
    assert_eq!(at(102, 102), back.0);

    // 次に表示した内容に替わる。
    fill(&dx, Rect::new(10, 20, 30, 25), GREEN);
    fill(&dx, Rect::new(0, 0, 5, 5), RED);
    dx.screen_flip().unwrap();
    assert_screen((64, 48), 0, |x, y| match (x, y) {
        _ if x < 5 && y < 5 => RED,
        _ if x >= 40 && y < 10 => [0, 254, 0, 255],
        _ => BLUE,
    });
}

#[test]
fn 透過色を使わなければ裏画面を不透明に表示する() {
    let _lock = common::lock();
    let dx = borderless()
        .use_update_layered_window_flag(true)
        .init()
        .unwrap();
    let _back = place_over_blue(&dx);
    // アルファは使わない。
    clear(&dx, [0, 255, 0, 0]);
    fill(&dx, Rect::new(10, 20, 30, 25), [255, 0, 0, 7]);
    dx.screen_flip().unwrap();
    assert_screen((64, 48), 0, |x, y| {
        if (10..30).contains(&x) && (20..25).contains(&y) {
            RED
        } else {
            GREEN
        }
    });
}

#[test]
fn 画像のアルファに合わせて後ろを透かす() {
    let _lock = common::lock();
    let dx = borderless()
        .use_update_layered_window_flag(true)
        .init()
        .unwrap();
    let _back = place_over_blue(&dx);
    let source = |x: u32| match x / 8 {
        0 => [200, 100, 50, 255],
        1 => [200, 100, 50, 128],
        2 => [200, 100, 50, 1],
        _ => [200, 100, 50, 0],
    };
    let pixels: Vec<_> = (0..32 * 8).map(|index| source(index % 32)).collect();
    let image = base_image(ColorData::ARGB8, 32, &pixels);
    dx.update_layered_window_for_base_image(&image).unwrap();
    // 色 × アルファ + 後ろの色 × (1 - アルファ)。OSが2回丸めるため、2までの差を許す。
    assert_screen((32, 8), 2, |x, _| {
        let [r, g, b, a] = source(x).map(f64::from);
        let blend = |color: f64, back: f64| ((color * a + back * (255.0 - a)) / 255.0) as u8;
        [blend(r, 0.0), blend(g, 0.0), blend(b, 255.0), 255]
    });

    // アルファを掛けてある画像では、色をそのまま加える。
    let source = |x: u32| match x / 8 {
        0 => [200, 100, 50, 255],
        1 => [100, 50, 25, 128],
        2 => [40, 0, 0, 64],
        _ => [0, 0, 0, 0],
    };
    let pixels: Vec<_> = (0..32 * 8).map(|index| source(index % 32)).collect();
    let image = base_image(ColorData::ARGB8, 32, &pixels);
    dx.update_layered_window_for_premultiplied_alpha_base_image(&image)
        .unwrap();
    assert_screen((32, 8), 1, |x, _| {
        let [r, g, b, a] = source(x);
        [r, g, b + (255 - a), 255]
    });
}

#[test]
fn アルファのない画像は不透明にする() {
    let _lock = common::lock();
    let dx = borderless()
        .use_update_layered_window_flag(true)
        .init()
        .unwrap();
    let _back = place_over_blue(&dx);
    let image = base_image(ColorData::XRGB8, 16, &[[200, 100, 50, 255]; 16 * 8]);
    dx.update_layered_window_for_base_image(&image).unwrap();
    assert_screen((16, 8), 0, |_, _| [200, 100, 50, 255]);
}

#[test]
fn 枠のある様式でもクライアント領域に画像を表示する() {
    let _lock = common::lock();
    let dx = borderless()
        .window_style_mode(WindowStyleMode::Default)
        .use_update_layered_window_flag(true)
        .init()
        .unwrap();
    let _back = place_over_blue(&dx);
    let image = base_image(ColorData::XRGB8, 16, &[RED; 16 * 8]);
    dx.update_layered_window_for_base_image(&image).unwrap();
    let client = client_rect(handle(&dx));
    assert_eq!((client.width(), client.height()), (16, 8));
    let top = client.top - 100;
    assert!(top > 0, "タイトルバーがない");
    let (left, right) = (client.left - 100, client.right - 100);
    // 枠とタイトルバーの部分は透明になる。
    let size = (right + 2, top + 8 + 2);
    assert_screen(size, 0, |x, y| {
        let inside = (left..right).contains(&(x as i32)) && (top..top + 8).contains(&(y as i32));
        if inside { RED } else { BLUE }
    });
    drop(dx);

    // 裏画面を表示しても、ウィンドウの大きさは変わらない。
    let dx = borderless()
        .window_style_mode(WindowStyleMode::Default)
        .use_update_layered_window_flag(true)
        .init()
        .unwrap();
    let _back = place_over_blue(&dx);
    let rects = || (window_rect(handle(&dx)), client_rect(handle(&dx)));
    let before = rects();
    clear(&dx, RED);
    dx.screen_flip().unwrap();
    assert_eq!(rects(), before);
    assert_screen((left + 64 + 2, top + 48 + 2), 0, |x, y| {
        let inside =
            (left..left + 64).contains(&(x as i32)) && (top..top + 48).contains(&(y as i32));
        if inside { RED } else { BLUE }
    });
}

#[test]
fn 画像の表示をやめると描き直しで画面を表示する() {
    let _lock = common::lock();
    let dx = borderless()
        .use_update_layered_window_flag(true)
        .init()
        .unwrap();
    dx.process_message().unwrap();
    clear(&dx, GREEN);
    dx.screen_flip().unwrap();
    let image = base_image(ColorData::XRGB8, 64, &[RED; 64 * 48]);
    dx.update_layered_window_for_base_image(&image).unwrap();
    let count = || presentation(&dx).unwrap().present_count;
    dx.set_use_update_layered_window_flag(false).unwrap();
    let shown = count();
    redraw(handle(&dx));
    assert_eq!(count(), shown + 1);
    // その後でもう一度有効にしても、画面を表示し直す。
    let _back = place_over_blue(&dx);
    dx.set_use_update_layered_window_flag(true).unwrap();
    redraw(handle(&dx));
    assert_screen((64, 48), 0, |_, _| GREEN);
}

#[test]
fn 画像で決めた内容を描き直しと停止で変えない() {
    let _lock = common::lock();
    let dx = borderless()
        .use_update_layered_window_flag(true)
        .init()
        .unwrap();
    dx.process_message().unwrap();
    let _back = place_over_blue(&dx);
    let hwnd = handle(&dx);
    // 停止中の画像も、表示しない。
    dx.load_pause_graph(&base_image(ColorData::XRGB8, 1, &[GREEN]))
        .unwrap();
    dx.set_always_run_flag(false);
    let image = base_image(ColorData::XRGB8, 64, &[RED; 64 * 48]);
    dx.update_layered_window_for_base_image(&image).unwrap();
    let size = client_rect(hwnd);
    let stop = |check: &dyn Fn()| {
        send(hwnd, WM_ACTIVATE, 0, 0);
        dx.set_hook_win_proc(move |_, message, _, _| {
            if message == WM_APP {
                redraw(hwnd);
                send(hwnd, WM_ACTIVATE, 1, 0);
            }
            None
        });
        let sender = common::post_later(&dx, Duration::from_millis(500), WM_APP, 0);
        dx.process_message().unwrap();
        sender.join().unwrap();
        check();
    };
    stop(&|| {
        assert_eq!(client_rect(hwnd), size);
        assert_screen((64, 48), 0, |_, _| RED);
    });
    redraw(hwnd);
    assert_screen((64, 48), 0, |_, _| RED);

    // 裏画面を表示した後は、停止中の画像と裏画面を表示する。
    clear(&dx, [9, 8, 7, 255]);
    dx.screen_flip().unwrap();
    let shown = |expected| assert_screen((64, 48), 0, |_, _| expected);
    shown([9, 8, 7, 255]);
    stop(&|| shown(GREEN));
    redraw(hwnd);
    shown([9, 8, 7, 255]);
}

#[test]
fn ウィンドウがなければエラーにする() {
    fn check<T: std::fmt::Debug + PartialEq>(result: Result<T, Error>, expected: &WindowError) {
        assert_eq!(result, Err(expected.clone().into()));
    }
    let _lock = common::lock();
    let dx = common::builder().not_win(true).init().unwrap();
    let image = BaseImage::new(8, 8, ColorData::ARGB8).unwrap();
    let error = WindowError::Disabled;
    check(dx.set_window_rgn(None), &error);
    check(dx.set_window_rgn_graph("ない.png"), &error);
    check(dx.set_use_back_buffer_trans_color(None), &error);
    check(dx.set_use_update_layered_window_flag(true), &error);
    check(dx.set_use_mouse_event_transparent_window_flag(true), &error);
    check(dx.update_layered_window_for_base_image(&image), &error);
}
