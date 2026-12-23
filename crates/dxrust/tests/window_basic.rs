//! ウィンドウの基本操作の試験。
//!
//! 期待値は、公開APIの値ではなく、Win32から読み戻した値と比べる。

#![cfg(windows)]

mod common;

use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use dxrust::{
    Dx,
    DxBuilder,
    Error,
    Rect,
    WindowError,
    WindowMaximizeButtonBehavior,
    WindowStyleMode,
    WindowZOrder,
    testing::{presentation, set_message_hook},
    windows::{
        Win32::{
            Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
            Graphics::{
                Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
                Gdi::{
                    ClientToScreen,
                    DEVMODEW,
                    ENUM_CURRENT_SETTINGS,
                    EnumDisplaySettingsW,
                    GetMonitorInfoW,
                    MONITOR_DEFAULTTOPRIMARY,
                    MONITORINFO,
                    MonitorFromPoint,
                },
            },
            System::LibraryLoader::{
                BeginUpdateResourceW,
                EndUpdateResourceW,
                GetModuleHandleW,
                UpdateResourceW,
            },
            UI::{
                Input::KeyboardAndMouse::{
                    INPUT,
                    INPUT_0,
                    INPUT_KEYBOARD,
                    INPUT_MOUSE,
                    KEYBD_EVENT_FLAGS,
                    KEYBDINPUT,
                    KEYEVENTF_KEYUP,
                    SendInput,
                    VIRTUAL_KEY,
                    VK_CONTROL,
                    VK_ESCAPE,
                    VK_F4,
                    VK_F13,
                    VK_MENU,
                    VK_TAB,
                },
                WindowsAndMessaging::{
                    CallNextHookEx,
                    CreateIcon,
                    DestroyIcon,
                    DestroyWindow,
                    GCLP_HICON,
                    GW_HWNDNEXT,
                    GWL_EXSTYLE,
                    GWL_STYLE,
                    GetClassLongPtrW,
                    GetForegroundWindow,
                    GetWindow,
                    GetWindowLongPtrW,
                    GetWindowRect,
                    HHOOK,
                    HICON,
                    IDI_APPLICATION,
                    IsIconic,
                    IsWindowVisible,
                    IsZoomed,
                    KBDLLHOOKSTRUCT,
                    LoadIconW,
                    PostMessageW,
                    RT_GROUP_ICON,
                    RT_ICON,
                    SC_KEYMENU,
                    SC_MAXIMIZE,
                    SC_MINIMIZE,
                    SC_RESTORE,
                    SWP_NOACTIVATE,
                    SWP_NOZORDER,
                    SendMessageW,
                    SetForegroundWindow,
                    SetWindowPos,
                    SetWindowsHookExW,
                    UnhookWindowsHookEx,
                    WH_KEYBOARD_LL,
                    WM_ACTIVATE,
                    WM_ACTIVATEAPP,
                    WM_CANCELMODE,
                    WM_CLOSE,
                    WM_ENTERMENULOOP,
                    WM_EXITSIZEMOVE,
                    WM_SIZING,
                    WM_SYSCOMMAND,
                    WM_WINDOWPOSCHANGED,
                    WM_WINDOWPOSCHANGING,
                    WMSZ_BOTTOMRIGHT,
                    WMSZ_RIGHT,
                    WS_CAPTION,
                    WS_EX_TOOLWINDOW,
                    WS_EX_TOPMOST,
                    WS_MAXIMIZEBOX,
                    WS_MINIMIZEBOX,
                    WS_SYSMENU,
                    WS_THICKFRAME,
                },
            },
        },
        core::{PCWSTR, w},
    },
};

fn hwnd(dx: &Dx) -> HWND {
    dx.main_window_handle().unwrap()
}

fn to_rect(rect: RECT) -> Rect {
    Rect::new(rect.left, rect.top, rect.right, rect.bottom)
}

fn window_rect(dx: &Dx) -> Rect {
    let mut rect = RECT::default();
    // SAFETY: `rect`は書き込み可能である。
    unsafe { GetWindowRect(hwnd(dx), &mut rect) }.unwrap();
    to_rect(rect)
}

/// クライアント領域の矩形を、画面座標で返す。
fn client_rect(dx: &Dx) -> Rect {
    let (width, height) = common::client_size(dx);
    let mut origin = POINT::default();
    // SAFETY: `origin`は読み書き可能である。
    assert!(unsafe { ClientToScreen(hwnd(dx), &mut origin) }.as_bool());
    Rect::new(origin.x, origin.y, origin.x + width, origin.y + height)
}

/// プライマリモニターの全体と、タスクバーなどを除いた領域を返す。
fn primary_areas() -> (Rect, Rect) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info`は大きさを設定済みで、書き込み可能である。
    unsafe {
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        assert!(GetMonitorInfoW(monitor, &mut info).as_bool());
    }
    (to_rect(info.rcMonitor), to_rect(info.rcWork))
}

fn style(dx: &Dx) -> u32 {
    // SAFETY: 様式を読むだけである。
    unsafe { GetWindowLongPtrW(hwnd(dx), GWL_STYLE) as u32 }
}

fn ex_style(dx: &Dx) -> u32 {
    // SAFETY: 様式を読むだけである。
    unsafe { GetWindowLongPtrW(hwnd(dx), GWL_EXSTYLE) as u32 }
}

fn is_visible(dx: &Dx) -> bool {
    // SAFETY: 表示状態を調べるだけである。
    unsafe { IsWindowVisible(hwnd(dx)) }.as_bool()
}

fn is_minimized(dx: &Dx) -> bool {
    // SAFETY: 状態を調べるだけである。
    unsafe { IsIconic(hwnd(dx)) }.as_bool()
}

fn is_maximized(dx: &Dx) -> bool {
    // SAFETY: 状態を調べるだけである。
    unsafe { IsZoomed(hwnd(dx)) }.as_bool()
}

fn send(dx: &Dx, message: u32, wparam: usize) -> isize {
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe { SendMessageW(hwnd(dx), message, Some(WPARAM(wparam)), Some(LPARAM(0))) }.0
}

fn command(dx: &Dx, command: u32) {
    send(dx, WM_SYSCOMMAND, command as usize);
}

/// ライブラリを通さずに、ウィンドウの矩形を変える。
fn move_window(dx: &Dx, rect: Rect) {
    // SAFETY: このスレッドが作ったウィンドウである。
    unsafe {
        SetWindowPos(
            hwnd(dx),
            None,
            rect.left,
            rect.top,
            rect.width() as i32,
            rect.height() as i32,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .unwrap();
}

#[track_caller]
fn assert_centered(dx: &Dx) {
    let (window, work) = (window_rect(dx), primary_areas().1);
    // 端数があるため、左右と上下の余白の差は1以下になる。
    let differs = |low: i32, high: i32| (low - high).abs() > 1;
    assert!(
        !differs(window.left - work.left, work.right - window.right)
            && !differs(window.top - work.top, work.bottom - window.bottom),
        "{window:?} {work:?}"
    );
}

/// 枠をつかんで`rect`に変える操作と同じメッセージを送る。
fn drag(dx: &Dx, edge: u32, rect: Rect) -> Rect {
    let mut rect = RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    };
    // SAFETY: `rect`は、処理が終わるまで有効で、読み書き可能である。
    let result = unsafe {
        SendMessageW(
            hwnd(dx),
            WM_SIZING,
            Some(WPARAM(edge as usize)),
            Some(LPARAM(&raw mut rect as isize)),
        )
    };
    assert_eq!(result.0, 1);
    to_rect(rect)
}

/// ウィンドウが必要な関数が、すべて`error`を返すことを確かめる。
fn assert_window_error(dx: &Dx, error: &WindowError) {
    fn check<T: std::fmt::Debug + PartialEq>(result: Result<T, Error>, error: &WindowError) {
        assert!(
            matches!(&result, Err(Error::Window(actual)) if actual == error),
            "{result:?}"
        );
    }
    check(dx.window_client_rect(), error);
    check(dx.window_frame_rect(), error);
    check(dx.window_size(), error);
    check(dx.window_size_extend_rate(), error);
    check(dx.window_position(), error);
    check(dx.window_edge_width(), error);
    check(dx.set_window_icon_id(0), error);
    check(
        dx.set_window_icon_handle(HICON(std::ptr::dangling_mut())),
        error,
    );
    check(dx.set_window_style_mode(WindowStyleMode::Default), error);
    check(dx.set_window_style_mode(WindowStyleMode::NoTitleBar), error);
    check(dx.set_window_z_order(WindowZOrder::Top, true), error);
    check(dx.set_window_size_change_enable_flag(true, true), error);
    check(dx.set_window_size_extend_rate(1.0, 1.0), error);
    check(dx.set_window_size(10, 10), error);
    check(dx.set_window_position(0, 0), error);
    check(dx.set_sys_command_off_flag(true), error);
    check(dx.set_window_visible_flag(false), error);
    check(dx.set_window_minimize_flag(true), error);
    check(dx.set_use_borderless_window_flag(true), error);
    check(dx.set_window_max_size(10, 10), error);
    check(dx.set_window_min_size(10, 10), error);
    assert!(!dx.window_min_size_flag());
    assert!(!dx.window_max_size_flag());
}

#[test]
fn 位置と大きさをwin32と同じ値で返す() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    for change in [
        |_: &Dx| {},
        |dx: &Dx| dx.set_window_position(31, 42).unwrap(),
        |dx: &Dx| dx.change_window_mode(false).unwrap(),
    ] {
        change(&dx);
        let (window, client) = (window_rect(&dx), client_rect(&dx));
        assert_eq!(dx.window_client_rect(), Ok(client));
        assert_eq!(dx.window_size(), Ok((client.width(), client.height())));
        assert_eq!(dx.window_position(), Ok((window.left, window.top)));
        assert_eq!(
            dx.window_edge_width(),
            Ok((
                (client.left - window.left) as u32,
                (window.right - client.right) as u32,
                (client.top - window.top) as u32,
                (window.bottom - client.bottom) as u32,
            ))
        );
        let mut visible = RECT::default();
        // SAFETY: `visible`は書き込み可能で、属性の型と大きさに合う。
        let result = unsafe {
            DwmGetWindowAttribute(
                hwnd(&dx),
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut visible).cast(),
                size_of::<RECT>() as u32,
            )
        };
        let expected = result.map_or(window, |()| to_rect(visible));
        assert_eq!(dx.window_frame_rect(), Ok(expected));
    }
}

#[test]
fn 初期化前の設定を反映する() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_init_position(12, 34)
        .window_size_extend_rate(1.5, 0.5)
        .window_style_mode(WindowStyleMode::NoMinimizeButton)
        .window_size_change_enable_flag(true, true)
        .window_z_order(WindowZOrder::Topmost)
        .init()
        .unwrap();
    let window = window_rect(&dx);
    assert_eq!((window.left, window.top), (12, 34));
    assert_eq!(common::client_size(&dx), (480, 120));
    assert_eq!(style(&dx) & WS_MINIMIZEBOX.0, 0);
    assert_eq!(style(&dx) & WS_THICKFRAME.0, WS_THICKFRAME.0);
    assert_eq!(ex_style(&dx) & WS_EX_TOPMOST.0, WS_EX_TOPMOST.0);
    assert!(dx.window_size_change_enable_flag());
    assert!(dx.window_fit_screen_flag());

    // 初期位置を使うのは、作成したときだけ。
    dx.set_graph_mode(300, 200).unwrap();
    assert_centered(&dx);
    drop(dx);

    let dx = common::builder().window_size(200, 300).init().unwrap();
    assert_eq!(common::client_size(&dx), (200, 300));
    assert_eq!(dx.window_size_extend_rate(), Ok((0.625, 1.25)));
    assert_centered(&dx);
    drop(dx);

    let dx = common::builder()
        .window_size_change_enable_flag(false, false)
        .window_size(200, 100)
        .window_min_size(1, 150)
        .window_max_size(190, 9999)
        .init()
        .unwrap();
    assert_eq!(common::client_size(&dx), (190, 150));
    assert_eq!(dx.window_size_extend_rate(), Ok((1.0, 1.0)));
    drop(dx);

    // フルスクリーンでは初期位置を使わず、ウィンドウモードに変えると中央に置く。
    let dx = common::builder()
        .window_mode(false)
        .window_init_position(12, 34)
        .init()
        .unwrap();
    assert_eq!(window_rect(&dx), primary_areas().0);
    dx.change_window_mode(true).unwrap();
    assert_centered(&dx);
}

#[test]
fn 既定では大きさも位置も変えない() {
    let _lock = common::lock();
    let dx = Dx::builder()
        .window_mode(true)
        .not_draw(true)
        .out_application_log_valid_flag(false)
        .init()
        .unwrap();
    // 試験の実行ファイルはDPIに対応していないため、等倍になる。
    assert_eq!(common::client_size(&dx), (640, 480));
    assert_eq!(dx.window_size_extend_rate(), Ok((1.0, 1.0)));
    assert!(!dx.window_size_change_enable_flag());
    assert!(dx.window_fit_screen_flag());
    assert_eq!(ex_style(&dx) & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW).0, 0);
    let buttons = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME;
    assert_eq!(
        style(&dx) & buttons.0,
        (WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX).0
    );
    assert!(is_visible(&dx));
    assert!(!dx.window_min_size_flag());
    assert!(!dx.window_max_size_flag());
    assert!(!dx.check_window_maximize_button_input(false));
    assert!(!dx.no_active_state(false));
}

#[test]
fn 位置を変える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let size = common::client_size(&dx);
    for (x, y) in [(10, 20), (0, 0), (-50, -30)] {
        assert_eq!(dx.set_window_position(x, y), Ok(()));
        let window = window_rect(&dx);
        assert_eq!((window.left, window.top), (x, y));
        assert_eq!(common::client_size(&dx), size);
    }

    // 最小化中の変更は、元に戻したときに反映する。
    dx.set_window_minimize_flag(true).unwrap();
    assert_eq!(dx.set_window_position(77, 88), Ok(()));
    assert!(is_minimized(&dx));
    dx.set_window_minimize_flag(false).unwrap();
    assert_eq!(dx.window_position(), Ok((77, 88)));
    let window = window_rect(&dx);
    assert_eq!((window.left, window.top), (77, 88));

    // フルスクリーンでは、次にウィンドウモードに戻したときだけ使う。間にほかの設定を変えても残る。
    dx.change_window_mode(false).unwrap();
    assert_eq!(dx.set_window_position(55, 66), Ok(()));
    dx.set_graph_mode(300, 200).unwrap();
    assert_eq!(window_rect(&dx), primary_areas().0);
    dx.change_window_mode(true).unwrap();
    let window = window_rect(&dx);
    assert_eq!((window.left, window.top), (55, 66));
    dx.change_window_mode(false).unwrap();
    dx.change_window_mode(true).unwrap();
    assert_centered(&dx);
}

#[test]
fn 極端な位置でも大きさを保つ() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    for value in [i32::MAX, i32::MAX - 100, i32::MIN, i32::MIN + 100] {
        assert_eq!(dx.set_window_position(value, value), Ok(()));
        assert_eq!(common::client_size(&dx), (320, 240), "{value}");
    }
    dx.set_window_position(10, 20).unwrap();
    assert_eq!(dx.window_position(), Ok((10, 20)));
    drop(dx);
    let builder = common::builder().window_init_position(i32::MAX, i32::MIN);
    assert_eq!(common::client_size(&builder.init().unwrap()), (320, 240));
}

#[test]
fn 様式を変える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let mask = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME;
    use WindowStyleMode::*;
    // 期待値は、原典の`WStyle_WindowModeTable`と`WExStyle_WindowModeTable`の値。
    for (mode, expected, tool) in [
        (NoTitleBar, WS_SYSMENU, false),
        (ToolWindow, WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, true),
        (ToolWindowNoTitleBar, WS_SYSMENU, true),
        (NoMinimizeButton, WS_CAPTION | WS_SYSMENU, false),
        (
            MaximizeButton,
            WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX,
            false,
        ),
        (TitleBarOnly, WS_CAPTION, false),
        (Default, WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, false),
    ] {
        dx.set_window_position(3, 4).unwrap();
        assert_eq!(dx.set_window_style_mode(mode), Ok(()));
        assert_eq!(style(&dx) & mask.0, expected.0, "{mode:?}");
        assert_eq!(ex_style(&dx) & WS_EX_TOOLWINDOW.0 != 0, tool, "{mode:?}");
        // 枠の幅が変わっても、クライアント領域の大きさは変わらない。
        assert_eq!(common::client_size(&dx), (320, 240), "{mode:?}");
        assert!(is_visible(&dx));
        assert_centered(&dx);
    }

    // 最小化している間に変えても、最小化したままにする。
    dx.set_window_minimize_flag(true).unwrap();
    dx.set_window_style_mode(NoTitleBar).unwrap();
    assert!(is_minimized(&dx));
    dx.set_window_minimize_flag(false).unwrap();
    assert_eq!(style(&dx) & mask.0, WS_SYSMENU.0);
    dx.set_window_style_mode(Default).unwrap();

    // 今と同じ様式なら動かさない。
    dx.set_window_position(3, 4).unwrap();
    dx.set_window_style_mode(Default).unwrap();
    assert_eq!(dx.window_position(), Ok((3, 4)));

    // フルスクリーンでは、ウィンドウモードに戻したときに反映する。
    dx.change_window_mode(false).unwrap();
    dx.set_window_style_mode(ToolWindowNoTitleBar).unwrap();
    assert_eq!(window_rect(&dx), primary_areas().0);
    assert_eq!(ex_style(&dx) & WS_EX_TOOLWINDOW.0, 0);
    dx.change_window_mode(true).unwrap();
    assert_eq!(style(&dx) & mask.0, WS_SYSMENU.0);
    assert_ne!(ex_style(&dx) & WS_EX_TOOLWINDOW.0, 0);
    assert_eq!(dx.window_edge_width(), Ok((0, 0, 0, 0)));
}

#[test]
fn 最大化した状態から始まる様式() {
    let _lock = common::lock();
    let builder = || common::builder().window_style_mode(WindowStyleMode::StartMaximized);
    let dx = builder().init().unwrap();
    assert!(is_maximized(&dx) && is_visible(&dx));
    assert!(dx.window_max_size_flag());
    let work = primary_areas().1;
    let client = client_rect(&dx);
    assert!(client.width() + 40 >= work.width() && client.width() <= work.width());

    // 大きさを変えても最大化したままで、元に戻すと変えた大きさになる。
    dx.set_graph_mode(300, 200).unwrap();
    assert!(is_maximized(&dx));
    assert_eq!(client_rect(&dx), client);
    dx.set_window_minimize_flag(true).unwrap();
    dx.set_graph_mode(280, 210).unwrap();
    dx.set_window_minimize_flag(false).unwrap();
    assert!(is_maximized(&dx));
    command(&dx, SC_RESTORE);
    assert!(!is_maximized(&dx));
    assert_eq!(common::client_size(&dx), (280, 210));
    drop(dx);

    // 実行中に変えた場合。
    let dx = common::builder().init().unwrap();
    dx.set_window_style_mode(WindowStyleMode::StartMaximized)
        .unwrap();
    assert!(is_maximized(&dx));
    command(&dx, SC_RESTORE);
    assert_eq!(common::client_size(&dx), (320, 240));
    drop(dx);

    // 表示していない間は、表示したときに最大化する。
    let dx = builder().window_visible_flag(false).init().unwrap();
    assert!(!is_visible(&dx));
    dx.set_window_visible_flag(true).unwrap();
    assert!(is_visible(&dx) && is_maximized(&dx));
    drop(dx);

    let dx = common::builder().window_visible_flag(false).init().unwrap();
    dx.set_window_style_mode(WindowStyleMode::StartMaximized)
        .unwrap();
    assert!(!is_visible(&dx) && !is_maximized(&dx));
    dx.set_window_visible_flag(true).unwrap();
    assert!(is_visible(&dx) && is_maximized(&dx));
    drop(dx);

    // 表示する前に様式を戻したら、最大化しない。
    let dx = common::builder().window_visible_flag(false).init().unwrap();
    dx.set_window_style_mode(WindowStyleMode::StartMaximized)
        .unwrap();
    dx.set_window_style_mode(WindowStyleMode::Default).unwrap();
    dx.set_window_visible_flag(true).unwrap();
    assert!(is_visible(&dx) && !is_maximized(&dx));
    assert_eq!(common::client_size(&dx), (320, 240));
    drop(dx);
    let dx = builder().init().unwrap();
    dx.set_window_visible_flag(false).unwrap();
    dx.set_graph_mode(300, 200).unwrap();
    dx.set_window_style_mode(WindowStyleMode::NoTitleBar)
        .unwrap();
    dx.set_window_visible_flag(true).unwrap();
    assert!(!is_maximized(&dx));
    assert_eq!(common::client_size(&dx), (300, 200));
    drop(dx);

    // 隠している間に最小化と最大化の両方を設定した場合。
    for minimize in [false, true] {
        let dx = common::builder().window_visible_flag(false).init().unwrap();
        dx.set_window_style_mode(WindowStyleMode::StartMaximized)
            .unwrap();
        dx.set_window_minimize_flag(true).unwrap();
        dx.set_window_minimize_flag(minimize).unwrap();
        dx.set_window_visible_flag(true).unwrap();
        assert_eq!(is_minimized(&dx), minimize);
        dx.set_window_minimize_flag(false).unwrap();
        assert!(is_maximized(&dx));
    }

    // 表示する前にフルスクリーンにしたら、最大化しない。
    let dx = common::builder().window_visible_flag(false).init().unwrap();
    dx.set_window_style_mode(WindowStyleMode::StartMaximized)
        .unwrap();
    dx.change_window_mode(false).unwrap();
    dx.set_window_visible_flag(true).unwrap();
    assert!(is_visible(&dx) && !is_maximized(&dx));
    assert_eq!(window_rect(&dx), primary_areas().0);
}

#[test]
fn すぐに最大化できないときは後で最大化する() {
    let _lock = common::lock();
    let screen = primary_areas().0;
    let start = WindowStyleMode::StartMaximized;

    // フルスクリーンでは、ウィンドウモードに戻したとき。
    let dx = common::builder().init().unwrap();
    dx.change_window_mode(false).unwrap();
    dx.set_window_style_mode(start).unwrap();
    assert!(!is_maximized(&dx));
    assert_eq!(window_rect(&dx), screen);
    dx.change_window_mode(true).unwrap();
    assert!(is_maximized(&dx));
    command(&dx, SC_RESTORE);
    assert_eq!(common::client_size(&dx), (320, 240));
    // 最大化を解除していても、フルスクリーンから戻すと最大化する。
    dx.change_window_mode(false).unwrap();
    assert!(!is_maximized(&dx));
    dx.change_window_mode(true).unwrap();
    assert!(is_maximized(&dx));
    drop(dx);

    let builder = || common::builder().window_mode(false);
    let dx = builder().window_style_mode(start).init().unwrap();
    assert!(!is_maximized(&dx));
    assert_eq!(window_rect(&dx), screen);
    dx.change_window_mode(true).unwrap();
    assert!(is_maximized(&dx));
    drop(dx);

    // 最小化中は、元に戻したとき。
    let dx = common::builder().init().unwrap();
    dx.set_window_minimize_flag(true).unwrap();
    dx.set_window_style_mode(start).unwrap();
    assert!(is_minimized(&dx));
    dx.set_window_minimize_flag(false).unwrap();
    assert!(is_maximized(&dx));
    // 最大化したまま最小化し、様式を戻した場合は、最大化しない。
    dx.set_window_minimize_flag(true).unwrap();
    dx.set_window_style_mode(WindowStyleMode::Default).unwrap();
    dx.set_window_minimize_flag(false).unwrap();
    assert!(!is_maximized(&dx) && !is_minimized(&dx));
    assert_eq!(common::client_size(&dx), (320, 240));
}

#[test]
fn 最大化から始まる様式では設定を変えても最大化したままにする() {
    let _lock = common::lock();
    let builder = common::builder().window_style_mode(WindowStyleMode::StartMaximized);
    let dx = builder.init().unwrap();
    let maximized = client_rect(&dx);
    dx.set_window_position(10, 20).unwrap();
    assert!(is_maximized(&dx));
    assert_eq!(client_rect(&dx), maximized);
    dx.set_window_size_extend_rate(1.25, 1.5).unwrap();
    dx.set_window_position(10, 20).unwrap();
    assert!(is_maximized(&dx));
    // 同じ様式を設定しても、解除した最大化は戻らない。
    command(&dx, SC_RESTORE);
    dx.set_window_style_mode(WindowStyleMode::StartMaximized)
        .unwrap();
    assert!(!is_maximized(&dx));
    assert_eq!(dx.window_position(), Ok((10, 20)));
    assert_eq!(common::client_size(&dx), (400, 360));
}

#[test]
fn 最大化と解除() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_style_mode(WindowStyleMode::MaximizeButton)
        .init()
        .unwrap();
    let normal = window_rect(&dx);
    assert!(!dx.window_max_size_flag());
    command(&dx, SC_MAXIMIZE);
    assert!(is_maximized(&dx) && dx.window_max_size_flag());
    assert_eq!(dx.screen_flip(), Ok(()));
    command(&dx, SC_RESTORE);
    assert!(!dx.window_max_size_flag());
    assert_eq!(window_rect(&dx), normal);

    // 大きさや位置を指定すると、最大化を解除する。
    let changes: [fn(&Dx); 4] = [
        |dx| dx.set_window_size(200, 100).unwrap(),
        |dx| dx.set_window_position(9, 8).unwrap(),
        |dx| dx.set_window_size_extend_rate(1.0, 1.0).unwrap(),
        |dx| dx.set_graph_mode(200, 150).unwrap(),
    ];
    let sizes = [(200, 100), (200, 100), (320, 240), (200, 150)];
    for (change, size) in changes.into_iter().zip(sizes) {
        command(&dx, SC_MAXIMIZE);
        assert!(is_maximized(&dx));
        change(&dx);
        assert!(!is_maximized(&dx), "{size:?}");
        assert_eq!(common::client_size(&dx), size);
    }

    // 境界なし表示では、最大化する前の左上を保つ。
    dx.set_window_position(40, 50).unwrap();
    command(&dx, SC_MAXIMIZE);
    dx.set_use_borderless_window_flag(true).unwrap();
    assert!(!is_maximized(&dx));
    assert_eq!(window_rect(&dx), Rect::new(40, 50, 240, 200));
    dx.set_use_borderless_window_flag(false).unwrap();

    // フルスクリーンから戻すと、通常の大きさになる。
    command(&dx, SC_MAXIMIZE);
    dx.change_window_mode(false).unwrap();
    assert!(!is_maximized(&dx));
    assert_eq!(window_rect(&dx), primary_areas().0);
    dx.change_window_mode(true).unwrap();
    assert!(!is_maximized(&dx));
    assert_eq!(common::client_size(&dx), (200, 150));
}

#[test]
fn 最大化から最小化した場合も指定した矩形に戻る() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_style_mode(WindowStyleMode::MaximizeButton)
        .init()
        .unwrap();
    command(&dx, SC_MAXIMIZE);
    command(&dx, SC_MINIMIZE);
    assert!(is_minimized(&dx));
    dx.set_window_position(21, 22).unwrap();
    assert!(is_minimized(&dx));
    dx.set_window_minimize_flag(false).unwrap();
    assert!(!is_maximized(&dx) && !is_minimized(&dx));
    assert_eq!(dx.window_position(), Ok((21, 22)));
    assert_eq!(common::client_size(&dx), (320, 240));

    // 最小化したまま隠した場合。表示する前か後に、最小化を解除する。
    for restore_first in [true, false] {
        command(&dx, SC_MAXIMIZE);
        command(&dx, SC_MINIMIZE);
        dx.set_window_visible_flag(false).unwrap();
        dx.set_window_position(5, 6).unwrap();
        assert!(!is_visible(&dx));
        if restore_first {
            dx.set_window_minimize_flag(false).unwrap();
        }
        dx.set_window_visible_flag(true).unwrap();
        assert_eq!(is_minimized(&dx), !restore_first);
        dx.set_window_minimize_flag(false).unwrap();
        assert!(is_visible(&dx) && !is_maximized(&dx) && !is_minimized(&dx));
        assert_eq!(dx.window_position(), Ok((5, 6)));
        assert_eq!(common::client_size(&dx), (320, 240));
    }
}

#[test]
fn 最大化ボタンの動作を変える() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_style_mode(WindowStyleMode::MaximizeButton)
        .init()
        .unwrap();
    command(&dx, SC_MAXIMIZE);
    assert!(is_maximized(&dx));
    assert!(!dx.check_window_maximize_button_input(true));
    command(&dx, SC_RESTORE);

    dx.set_window_maximize_button_behavior(WindowMaximizeButtonBehavior::RecordOnly);
    // 下位4ビットはOSが使うため、無視する。
    for low in [0, 2] {
        command(&dx, SC_MAXIMIZE | low);
        assert!(!is_maximized(&dx));
        assert!(dx.check_window_maximize_button_input(false));
        assert!(dx.check_window_maximize_button_input(true));
        assert!(!dx.check_window_maximize_button_input(false));
    }

    dx.set_window_maximize_button_behavior(WindowMaximizeButtonBehavior::Maximize);
    command(&dx, SC_MAXIMIZE);
    assert!(is_maximized(&dx));
}

#[test]
fn 比率で大きさを変える() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(321, 200).init().unwrap();
    dx.set_window_position(5, 6).unwrap();
    assert_eq!(dx.set_window_size_extend_rate(1.5, 0.5), Ok(()));
    // 321 * 1.5 = 481.5の端数を切り捨てる。
    assert_eq!(common::client_size(&dx), (481, 100));
    assert_eq!(dx.window_size_extend_rate(), Ok((1.5, 0.5)));
    assert_centered(&dx);

    // 同じ比率なら動かさない。
    dx.set_window_position(5, 6).unwrap();
    dx.set_window_size_extend_rate(1.5, 0.5).unwrap();
    assert_eq!(dx.window_position(), Ok((5, 6)));

    // 比率は、描画画面の大きさを変えても残る。
    dx.set_graph_mode(200, 300).unwrap();
    assert_eq!(common::client_size(&dx), (300, 150));

    for (x, y) in [
        (0.0, 1.0),
        (1.0, -1.0),
        (f64::NAN, 1.0),
        (1.0, f64::INFINITY),
    ] {
        let result = dx.set_window_size_extend_rate(x, y);
        assert!(matches!(result, Err(Error::Core(_))), "{x} {y}");
    }
    assert_eq!(dx.window_size_extend_rate(), Ok((1.5, 0.5)));

    // フルスクリーンでは等倍を返し、戻したときに反映する。
    dx.change_window_mode(false).unwrap();
    assert_eq!(dx.window_size_extend_rate(), Ok((1.0, 1.0)));
    dx.set_window_size_extend_rate(1.0, 1.0).unwrap();
    assert_eq!(window_rect(&dx), primary_areas().0);
    dx.change_window_mode(true).unwrap();
    assert_eq!(common::client_size(&dx), (200, 300));

    // 最小化している間も、設定した比率を返す。
    dx.set_window_minimize_flag(true).unwrap();
    dx.set_window_size_extend_rate(1.25, 1.0).unwrap();
    assert_eq!(dx.window_size_extend_rate(), Ok((1.25, 1.0)));
    dx.set_window_minimize_flag(false).unwrap();
    assert_eq!(common::client_size(&dx), (250, 300));

    // 最小化中に同じ比率を設定しても、動かさない。
    dx.set_window_position(5, 6).unwrap();
    dx.set_window_minimize_flag(true).unwrap();
    dx.set_window_size_extend_rate(1.25, 1.0).unwrap();
    dx.set_window_minimize_flag(false).unwrap();
    assert_eq!(dx.window_position(), Ok((5, 6)));
}

#[test]
fn 画面を合わせる設定で大きさを変える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert_eq!(dx.set_window_size(480, 120), Ok(()));
    assert_eq!(common::client_size(&dx), (480, 120));
    assert_eq!(dx.window_size_extend_rate(), Ok((1.5, 0.5)));
    // 最大と最小は、枠をつかんだときだけに使う。
    dx.set_window_max_size(100, 100).unwrap();
    assert_eq!(dx.set_window_size(333, 111), Ok(()));
    assert_eq!(common::client_size(&dx), (333, 111));
    for (width, height) in [(0, 1), (1, 0), (16385, 1), (1, 16385)] {
        for result in [
            dx.set_window_size(width, height),
            dx.set_window_max_size(width, height),
            dx.set_window_min_size(width, height),
        ] {
            assert!(matches!(result, Err(Error::Core(_))));
        }
    }
    assert_eq!(common::client_size(&dx), (333, 111));
}

#[test]
fn 画面を合わせない設定で大きさを変える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    dx.set_window_size_change_enable_flag(false, false).unwrap();
    assert!(!dx.window_size_change_enable_flag());
    assert!(!dx.window_fit_screen_flag());
    assert_eq!(common::client_size(&dx), (320, 240));

    // 位置を保って、大きさだけを変える。
    dx.set_window_position(15, 16).unwrap();
    dx.set_window_size(200, 100).unwrap();
    assert_eq!(common::client_size(&dx), (200, 100));
    assert_eq!(dx.window_position(), Ok((15, 16)));
    assert_eq!(dx.window_size_extend_rate(), Ok((1.0, 1.0)));
    // 描画画面より大きくできない。
    dx.set_window_size(400, 230).unwrap();
    assert_eq!(common::client_size(&dx), (320, 230));
    dx.set_window_min_size(150, 160).unwrap();
    dx.set_window_max_size(310, 300).unwrap();
    // 設定しただけでは変わらない。
    assert_eq!(common::client_size(&dx), (320, 230));
    dx.set_window_size(400, 100).unwrap();
    assert_eq!(common::client_size(&dx), (310, 160));

    // 最小化中も位置を保つ。
    dx.set_window_minimize_flag(true).unwrap();
    dx.set_window_size(180, 170).unwrap();
    dx.set_window_minimize_flag(false).unwrap();
    assert_eq!(common::client_size(&dx), (180, 170));
    assert_eq!(dx.window_position(), Ok((15, 16)));

    // 描画画面を大きくしても、ウィンドウの大きさは変わらない。
    dx.set_graph_mode(500, 400).unwrap();
    assert_eq!(common::client_size(&dx), (180, 170));
    // OSなどが変えた大きさも、フルスクリーンから戻したときに残る。
    let window = window_rect(&dx);
    move_window(
        &dx,
        Rect::new(window.left, window.top, window.right + 20, window.bottom),
    );
    assert_eq!(common::client_size(&dx), (200, 170));
    dx.change_window_mode(false).unwrap();
    dx.change_window_mode(true).unwrap();
    assert_eq!(common::client_size(&dx), (200, 170));

    // フルスクリーンで起動しても、設定した大きさが残る。
    drop(dx);
    let dx = common::builder()
        .window_mode(false)
        .window_size_change_enable_flag(false, false)
        .window_size(200, 100)
        .init()
        .unwrap();
    assert_eq!(window_rect(&dx), primary_areas().0);
    dx.change_window_mode(true).unwrap();
    assert_eq!(common::client_size(&dx), (200, 100));
    dx.set_graph_mode(500, 400).unwrap();

    // 合わせる設定に戻すと、比率で決まる大きさになる。
    dx.set_window_size_change_enable_flag(false, true).unwrap();
    assert_eq!(common::client_size(&dx), (500, 400));
}

#[test]
fn 枠をつかめるようにする() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    dx.set_window_position(1, 2).unwrap();
    dx.set_window_size_change_enable_flag(true, true).unwrap();
    assert_ne!(style(&dx) & WS_THICKFRAME.0, 0);
    assert_eq!(common::client_size(&dx), (320, 240));
    assert_centered(&dx);
    dx.set_window_position(1, 2).unwrap();
    dx.set_window_size_change_enable_flag(true, true).unwrap();
    assert_eq!(dx.window_position(), Ok((1, 2)));
    dx.change_window_mode(false).unwrap();
    assert_eq!(style(&dx) & WS_THICKFRAME.0, 0);
    dx.change_window_mode(true).unwrap();
    assert_ne!(style(&dx) & WS_THICKFRAME.0, 0);
    dx.set_window_size_change_enable_flag(false, true).unwrap();
    assert_eq!(style(&dx) & WS_THICKFRAME.0, 0);
}

#[test]
fn 枠をつかんで縦横比を保つ() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_change_enable_flag(true, true)
        .window_init_position(10, 10)
        .init()
        .unwrap();
    let start = window_rect(&dx);
    let frame = (start.width() - 320, start.height() - 240);
    let wanted = Rect::new(10, 10, start.right + 80, start.bottom);
    // 幅が400になると、高さは300になる。
    let sized = drag(&dx, WMSZ_RIGHT, wanted);
    assert_eq!((sized.left, sized.top), (10, 10));
    assert_eq!(
        (sized.width(), sized.height()),
        (400 + frame.0, 300 + frame.1)
    );
    move_window(&dx, sized);
    send(&dx, WM_EXITSIZEMOVE, 0);
    assert_eq!(common::client_size(&dx), (400, 300));
    assert_eq!(dx.window_size_extend_rate(), Ok((1.25, 1.25)));
    // 変えた比率は、次に配置するときも使う。
    dx.set_graph_mode(200, 200).unwrap();
    assert_eq!(common::client_size(&dx), (250, 250));
    dx.set_graph_mode(320, 240).unwrap();
    // 操作で変えた比率は、後で設定した、同じ大きさになる比率を上書きしない。
    dx.set_window_size_extend_rate(1.2501, 1.2501).unwrap();
    assert_eq!(common::client_size(&dx), (400, 300));
    send(&dx, WM_EXITSIZEMOVE, 0);
    assert_eq!(dx.window_size_extend_rate(), Ok((1.2501, 1.2501)));
    dx.set_window_size_extend_rate(1.25, 1.25).unwrap();
    dx.set_graph_mode(200, 200).unwrap();
    assert_eq!(common::client_size(&dx), (250, 250));

    // 途中で取り消すと、大きさも比率も変わらない。
    let before = window_rect(&dx);
    let sized = drag(
        &dx,
        WMSZ_RIGHT,
        Rect::new(before.left, before.top, before.right + 50, before.bottom),
    );
    move_window(&dx, sized);
    move_window(&dx, before);
    send(&dx, WM_EXITSIZEMOVE, 0);
    dx.set_graph_mode(240, 200).unwrap();
    assert_eq!(common::client_size(&dx), (300, 250));

    // 最大の大きさを超えない。
    dx.set_window_max_size(360, 9999).unwrap();
    let before = window_rect(&dx);
    let sized = drag(
        &dx,
        WMSZ_BOTTOMRIGHT,
        Rect::new(
            before.left,
            before.top,
            before.right + 200,
            before.bottom + 200,
        ),
    );
    assert_eq!(
        (sized.width() - frame.0, sized.height() - frame.1),
        (360, 300)
    );
}

#[test]
fn 枠をつかんで画面を合わせない() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_change_enable_flag(true, false)
        .init()
        .unwrap();
    let start = window_rect(&dx);
    let sized = drag(
        &dx,
        WMSZ_BOTTOMRIGHT,
        Rect::new(start.left, start.top, start.right - 20, start.bottom - 50),
    );
    assert_eq!(
        sized,
        Rect::new(start.left, start.top, start.right - 20, start.bottom - 50)
    );
    move_window(&dx, sized);
    send(&dx, WM_EXITSIZEMOVE, 0);
    assert_eq!(common::client_size(&dx), (300, 190));
    assert_eq!(dx.window_size_extend_rate(), Ok((1.0, 1.0)));
    // 表示する画像より大きくできない。
    let larger = Rect::new(start.left, start.top, start.right + 1, start.bottom + 9);
    assert_eq!(drag(&dx, WMSZ_BOTTOMRIGHT, larger), start);
    // 変えた大きさは、配置し直しても残る。
    dx.set_window_style_mode(WindowStyleMode::NoMinimizeButton)
        .unwrap();
    assert_eq!(common::client_size(&dx), (300, 190));
}

const BACKGROUND: [u8; 4] = [10, 20, 30, 40];
const LEFT: [u8; 4] = [255, 0, 0, 255];
const RIGHT: [u8; 4] = [0, 0, 255, 255];

/// 左半分と右半分を別の色で塗って2回表示し、ウィンドウに表示する画像を返す。
fn show_halves(dx: &Dx, width: u32, height: u32) -> dxrust::testing::Image {
    let middle = (width / 2) as i32;
    for (color, left, right) in [(LEFT, 0, middle), (RIGHT, middle, width as i32)] {
        dx.set_background_color(color[0], color[1], color[2], color[3]);
        dx.clear_draw_screen_rect(Rect::new(left, 0, right, height as i32))
            .unwrap();
    }
    let [red, green, blue, alpha] = BACKGROUND;
    dx.set_background_color(red, green, blue, alpha);
    // バッファは2枚あるため、両方に同じ内容を表示する。
    dx.screen_flip().unwrap();
    dx.screen_flip().unwrap();
    presentation(dx).unwrap().image
}

fn drawing_builder() -> DxBuilder {
    common::builder().use_direct3d11_swap_effect(dxrust::SwapEffect::Sequential)
}

#[test]
fn 比率に合わせて画面を拡大する() {
    let _lock = common::lock();
    let dx = drawing_builder()
        .graph_mode(200, 100)
        .window_size_extend_rate(2.0, 3.0)
        .init()
        .unwrap();
    let image = show_halves(&dx, 200, 100);
    assert_eq!((image.width, image.height), (400, 300));
    // 境目の前後は補間されるため除く。拡大率が2なので、影響は境目から1画素に収まる。
    for y in 0..300 {
        for x in (0..199).chain(201..400) {
            let expected = if x < 200 { LEFT } else { RIGHT };
            assert_eq!(image.pixel(x, y), expected, "({x}, {y})");
        }
    }
}

#[test]
fn 大きさが比率と合わないときは縦横比を保って中央に表示する() {
    let _lock = common::lock();
    let dx = drawing_builder().graph_mode(200, 100).init().unwrap();
    let window = window_rect(&dx);
    // クライアント領域を400×260にする。画像は400×200になり、上下に30ずつ余る。
    move_window(
        &dx,
        Rect::new(
            window.left,
            window.top,
            window.right + 200,
            window.bottom + 160,
        ),
    );
    assert_eq!(common::client_size(&dx), (400, 260));
    assert_eq!(dx.window_size_extend_rate(), Ok((2.0, 2.0)));
    let image = show_halves(&dx, 200, 100);
    assert_eq!((image.width, image.height), (400, 260));
    for y in 0..260 {
        for x in (0..199).chain(201..400) {
            let expected = match (y, x) {
                (0..30 | 230..260, _) => BACKGROUND,
                (_, 0..200) => LEFT,
                _ => RIGHT,
            };
            assert_eq!(image.pixel(x, y), expected, "({x}, {y})");
        }
    }

    // 同じ比率を設定し直すと、比率どおりの大きさに戻る。
    dx.set_window_size_extend_rate(1.0, 1.0).unwrap();
    assert_eq!(common::client_size(&dx), (200, 100));
}

#[test]
fn 画面を合わせないときは左上から表示する() {
    let _lock = common::lock();
    let dx = drawing_builder()
        .graph_mode(200, 100)
        .window_size_change_enable_flag(false, false)
        .window_size_extend_rate(2.0, 2.0)
        .window_size(300, 150)
        .init()
        .unwrap();
    assert_eq!(common::client_size(&dx), (300, 150));
    let image = show_halves(&dx, 200, 100);
    for y in 0..150 {
        for x in (0..199).chain(201..300) {
            let expected = if x < 200 { LEFT } else { RIGHT };
            assert_eq!(image.pixel(x, y), expected, "({x}, {y})");
        }
    }

    // 画像より大きい部分は背景色になる。
    let window = window_rect(&dx);
    move_window(
        &dx,
        Rect::new(
            window.left,
            window.top,
            window.right + 150,
            window.bottom + 100,
        ),
    );
    assert_eq!(common::client_size(&dx), (450, 250));
    let image = show_halves(&dx, 200, 100);
    for y in 0..250 {
        for x in (0..199).chain(201..450) {
            let expected = match (x, y) {
                (400.., _) | (_, 200..) => BACKGROUND,
                (0..200, _) => LEFT,
                _ => RIGHT,
            };
            assert_eq!(image.pixel(x, y), expected, "({x}, {y})");
        }
    }
}

#[test]
fn 境界なし表示にする() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_init_position(40, 50)
        .init()
        .unwrap();
    let framed = window_rect(&dx);
    let whole = Rect::new(40, 50, 360, 290);

    assert_eq!(dx.set_use_borderless_window_flag(true), Ok(()));
    assert_eq!(window_rect(&dx), whole);
    assert_eq!(client_rect(&dx), whole);
    assert_eq!(dx.window_edge_width(), Ok((0, 0, 0, 0)));
    // 影や動きのために、様式は残す。
    assert_eq!(style(&dx) & WS_CAPTION.0, WS_CAPTION.0);
    assert_eq!(dx.screen_flip(), Ok(()));

    dx.set_window_size(200, 100).unwrap();
    assert_eq!(client_rect(&dx), window_rect(&dx));
    assert_eq!(common::client_size(&dx), (200, 100));
    dx.set_window_size(320, 240).unwrap();
    dx.set_window_position(40, 50).unwrap();

    dx.change_window_mode(false).unwrap();
    assert_eq!(client_rect(&dx), primary_areas().0);
    dx.change_window_mode(true).unwrap();
    assert_eq!(client_rect(&dx), window_rect(&dx));

    dx.set_window_position(40, 50).unwrap();
    assert_eq!(dx.set_use_borderless_window_flag(false), Ok(()));
    assert_eq!(window_rect(&dx), framed);
    assert_eq!(common::client_size(&dx), (320, 240));
    drop(dx);

    // 最大化しても、クライアント領域が作業領域の外に出ない。
    let dx = common::builder()
        .use_borderless_window_flag(true)
        .window_size_change_enable_flag(true, true)
        .window_style_mode(WindowStyleMode::MaximizeButton)
        .init()
        .unwrap();
    assert_eq!(client_rect(&dx), window_rect(&dx));
    command(&dx, SC_MAXIMIZE);
    assert!(is_maximized(&dx));
    assert_eq!(client_rect(&dx), primary_areas().1);
}

#[test]
fn 表示と非表示を切り替える() {
    let _lock = common::lock();
    let dx = common::builder().window_visible_flag(false).init().unwrap();
    assert!(!is_visible(&dx));
    // 隠したまま設定を変えられる。
    dx.set_graph_mode(200, 150).unwrap();
    dx.change_window_mode(false).unwrap();
    dx.change_window_mode(true).unwrap();
    dx.set_window_z_order(WindowZOrder::Top, true).unwrap();
    assert!(!is_visible(&dx));
    assert_eq!(dx.screen_flip(), Ok(()));

    assert_eq!(dx.set_window_visible_flag(true), Ok(()));
    assert!(is_visible(&dx));
    assert_eq!(common::client_size(&dx), (200, 150));
    assert_eq!(dx.set_window_visible_flag(false), Ok(()));
    assert!(!is_visible(&dx));
    assert_eq!(dx.set_window_visible_flag(true), Ok(()));
    assert!(is_visible(&dx));

    // 閉じた後は、表示し直さない。
    dx.set_window_visible_flag(false).unwrap();
    send(&dx, WM_CLOSE, 0);
    assert_eq!(dx.set_window_visible_flag(true), Ok(()));
    assert!(!is_visible(&dx));
}

#[test]
fn 最小化と解除() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let normal = window_rect(&dx);
    assert_eq!(dx.set_window_minimize_flag(true), Ok(()));
    assert!(is_minimized(&dx) && dx.window_min_size_flag());
    assert_eq!(dx.window_size(), Ok((0, 0)));
    assert_eq!(dx.set_window_minimize_flag(true), Ok(()));
    assert!(is_minimized(&dx));
    assert_eq!(dx.set_window_minimize_flag(false), Ok(()));
    assert!(!is_minimized(&dx) && !dx.window_min_size_flag());
    assert_eq!(window_rect(&dx), normal);

    // 利用者が操作して状態が変わった後も、設定できる。
    dx.set_window_minimize_flag(true).unwrap();
    command(&dx, SC_RESTORE);
    assert!(!is_minimized(&dx));
    dx.set_window_minimize_flag(true).unwrap();
    assert!(is_minimized(&dx));
    drop(dx);

    let dx = common::builder().window_minimize_flag(true).init().unwrap();
    assert!(is_minimized(&dx) && is_visible(&dx));
    dx.set_window_minimize_flag(false).unwrap();
    assert_eq!(common::client_size(&dx), (320, 240));
    assert_centered(&dx);
}

#[test]
fn 隠している間の最小化は表示したときに反映する() {
    let _lock = common::lock();
    let hidden = || common::builder().window_visible_flag(false);
    let dx = hidden().init().unwrap();
    dx.set_window_minimize_flag(true).unwrap();
    assert!(!is_visible(&dx) && !is_minimized(&dx));
    dx.set_window_visible_flag(true).unwrap();
    assert!(is_visible(&dx) && is_minimized(&dx));
    // 最小化したまま隠し、解除してから表示する。
    dx.set_window_visible_flag(false).unwrap();
    dx.set_window_minimize_flag(false).unwrap();
    assert!(!is_visible(&dx));
    dx.set_window_visible_flag(true).unwrap();
    assert!(is_visible(&dx) && !is_minimized(&dx));
    drop(dx);

    let dx = hidden().window_minimize_flag(true).init().unwrap();
    assert!(!is_visible(&dx));
    dx.set_window_visible_flag(true).unwrap();
    assert!(is_visible(&dx) && is_minimized(&dx));

    // 最小化したまま隠し、解除を取り消した場合。
    dx.set_window_visible_flag(false).unwrap();
    dx.set_window_minimize_flag(false).unwrap();
    dx.set_window_minimize_flag(true).unwrap();
    dx.set_window_visible_flag(true).unwrap();
    assert!(is_minimized(&dx));
    drop(dx);

    // 反映した最小化は、次に表示するときには残らない。
    let dx = hidden().window_minimize_flag(true).init().unwrap();
    dx.set_window_style_mode(WindowStyleMode::StartMaximized)
        .unwrap();
    dx.set_window_visible_flag(true).unwrap();
    assert!(is_minimized(&dx));
    command(&dx, SC_RESTORE);
    dx.set_window_visible_flag(false).unwrap();
    dx.set_window_visible_flag(true).unwrap();
    assert!(is_maximized(&dx) && !is_minimized(&dx));
    drop(dx);

    // 表示する前に取り消した場合。
    let dx = hidden().window_minimize_flag(true).init().unwrap();
    dx.set_window_minimize_flag(false).unwrap();
    dx.set_window_visible_flag(true).unwrap();
    assert!(is_visible(&dx) && !is_minimized(&dx));
}

/// 表示、最小化、最大化の状態と、最小化を解除した後の状態。
#[derive(Debug, Clone, PartialEq)]
struct ShowState {
    visible: bool,
    minimized: bool,
    maximized_after_restore: bool,
    rect_after_restore: Rect,
}

/// ウィンドウの状態を変える操作。
type Step = fn(&Dx);

const HIDE: Step = |dx| dx.set_window_visible_flag(false).unwrap();
const SHOW: Step = |dx| dx.set_window_visible_flag(true).unwrap();
const MINIMIZE: Step = |dx| dx.set_window_minimize_flag(true).unwrap();
const RESTORE: Step = |dx| dx.set_window_minimize_flag(false).unwrap();
const START_MAXIMIZED: Step = |dx| {
    dx.set_window_style_mode(WindowStyleMode::StartMaximized)
        .unwrap();
};
const NORMAL: Step = |dx| dx.set_window_style_mode(WindowStyleMode::Default).unwrap();
const PLACE: Step = |dx| dx.set_window_position(5, 6).unwrap();

fn apply(dx: &Dx, steps: &[Step]) {
    steps.iter().for_each(|step| step(dx));
}

/// `preparation`で隠したウィンドウを表示する途中のコールバックで操作しても、表示が終わった後に同じ操作を
/// した場合と、同じ状態になることを確かめる。操作しない場合は、表示すると`minimized`の状態になり、最小化を
/// 解除すると`maximized`の状態になる。
fn assert_nested_steps(preparation: &[Step], minimized: bool, maximized: bool) {
    const CALLBACKS: [&[Step]; 10] = [
        &[HIDE],
        &[HIDE, SHOW],
        &[RESTORE, HIDE],
        &[HIDE, MINIMIZE],
        &[MINIMIZE],
        &[START_MAXIMIZED],
        &[NORMAL, PLACE],
        &[HIDE, NORMAL, PLACE],
        &[PLACE, HIDE],
        &[NORMAL, START_MAXIMIZED, HIDE],
    ];

    let _lock = common::lock();
    let dx = Rc::new(common::builder().init().unwrap());
    // 同じ状態から始め、`preparation`で隠した後に表示する。
    let show = |callback: Option<(&'static [Step], u32)>| {
        apply(&dx, &[SHOW, RESTORE, NORMAL, PLACE]);
        apply(&dx, preparation);
        assert!(!is_visible(&dx));
        let weak = Rc::downgrade(&dx);
        // 表示の通知が`nth`回届いた後の、次の通知で操作する。
        let remaining = Rc::new(Cell::new(callback.map(|(_, nth)| nth)));
        let count = Rc::clone(&remaining);
        set_message_hook(&dx, move |message, _| {
            if message == WM_WINDOWPOSCHANGED
                && let Some(nth) = count.get()
            {
                count.set(nth.checked_sub(1));
                if let (0, Some((steps, _))) = (nth, callback) {
                    apply(&weak.upgrade().unwrap(), steps);
                }
            }
        });
        SHOW(&dx);
        // 操作しなかった場合に、後の操作の途中で行わないようにする。
        remaining.take().is_none()
    };
    let finish = || {
        let visible = is_visible(&dx);
        SHOW(&dx);
        let minimized = is_minimized(&dx);
        RESTORE(&dx);
        ShowState {
            visible,
            minimized,
            maximized_after_restore: is_maximized(&dx),
            rect_after_restore: window_rect(&dx),
        }
    };

    show(None);
    let state = finish();
    assert_eq!(
        (
            state.visible,
            state.minimized,
            state.maximized_after_restore
        ),
        (true, minimized, maximized)
    );
    if !maximized {
        let rect = state.rect_after_restore;
        assert_eq!((rect.left, rect.top), (5, 6));
        assert_eq!(common::client_size(&dx), (320, 240));
    }

    let mut failures = Vec::new();
    for (index, callback) in CALLBACKS.into_iter().enumerate() {
        show(None);
        apply(&dx, callback);
        let expected = finish();
        for nth in 0..2 {
            let called = show(Some((callback, nth)));
            // 1回の通知で表示が終わる場合は、2回目はない。
            assert!(called || nth > 0);
            if called {
                let actual = finish();
                if actual != expected {
                    failures.push((index, nth, actual, expected.clone()));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn 表示の途中の操作_通常の表示() {
    assert_nested_steps(&[HIDE], false, false);
}

#[test]
fn 表示の途中の操作_最小化() {
    assert_nested_steps(&[HIDE, MINIMIZE], true, false);
}

#[test]
fn 表示の途中の操作_最小化の解除() {
    assert_nested_steps(&[MINIMIZE, HIDE, RESTORE], false, false);
}

#[test]
fn 表示の途中の操作_最大化() {
    assert_nested_steps(&[HIDE, START_MAXIMIZED], false, true);
}

#[test]
fn 表示の途中の操作_最大化と最小化() {
    assert_nested_steps(&[HIDE, START_MAXIMIZED, MINIMIZE], true, true);
}

#[test]
fn 表示の途中の操作_最小化したままの最大化() {
    assert_nested_steps(&[MINIMIZE, HIDE, START_MAXIMIZED], true, true);
}

#[test]
fn 表示の途中の操作_最大化の解除と最小化() {
    assert_nested_steps(
        &[START_MAXIMIZED, MINIMIZE, HIDE, NORMAL, PLACE],
        true,
        false,
    );
}

#[test]
fn 表示の途中の操作_最大化と最小化の解除() {
    assert_nested_steps(
        &[START_MAXIMIZED, MINIMIZE, HIDE, NORMAL, PLACE, RESTORE],
        false,
        false,
    );
}

#[test]
fn 表示の途中で閉じたときは隠したままにする() {
    let _lock = common::lock();
    let dx = Rc::new(common::builder().init().unwrap());
    apply(&dx, &[HIDE, START_MAXIMIZED, MINIMIZE]);
    let weak = Rc::downgrade(&dx);
    let called = Cell::new(false);
    set_message_hook(&dx, move |message, _| {
        if message == WM_WINDOWPOSCHANGED && !called.replace(true) {
            send(&weak.upgrade().unwrap(), WM_CLOSE, 0);
        }
    });
    SHOW(&dx);
    assert!(dx.window_user_close_flag(false));
    assert!(!is_visible(&dx));
}

/// `upper`が`lower`より手前にあるかを調べる。
fn is_above(upper: HWND, lower: HWND) -> bool {
    let mut current = upper;
    // SAFETY: 奥行きの順にウィンドウをたどるだけである。最後では`Err`が返る。
    while let Ok(next) = unsafe { GetWindow(current, GW_HWNDNEXT) } {
        if next == lower {
            return true;
        }
        current = next;
    }
    false
}

/// 奥行きを比べるためのウィンドウ。
struct Other(HWND);

impl Other {
    fn new() -> Self {
        use dxrust::windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW,
            WINDOW_EX_STYLE,
            WS_POPUP,
            WS_VISIBLE,
        };
        // SAFETY: OSが用意しているクラスのウィンドウを作るだけである。
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("dxrustの試験"),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                50,
                50,
                None,
                None,
                None,
                None,
            )
        };
        Self(hwnd.unwrap())
    }

    fn raise(&self) {
        use dxrust::windows::Win32::UI::WindowsAndMessaging::{HWND_TOP, SWP_NOMOVE, SWP_NOSIZE};
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        // SAFETY: このスレッドが作ったウィンドウである。
        unsafe { SetWindowPos(self.0, Some(HWND_TOP), 0, 0, 0, 0, flags) }.unwrap();
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        // SAFETY: このスレッドが作ったウィンドウである。
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

#[test]
fn 奥行きを変える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let other = Other::new();
    let topmost = |dx: &Dx| ex_style(dx) & WS_EX_TOPMOST.0 != 0;
    let rect = window_rect(&dx);
    other.raise();
    assert!(is_above(other.0, hwnd(&dx)));

    assert_eq!(dx.set_window_z_order(WindowZOrder::Topmost, false), Ok(()));
    assert!(topmost(&dx));
    other.raise();
    assert!(is_above(hwnd(&dx), other.0));
    // 最前面に固定しているときは、固定したまま一番手前に出る。
    dx.set_window_z_order(WindowZOrder::Top, false).unwrap();
    assert!(topmost(&dx));
    // フルスクリーンにしている間だけ、固定をやめる。
    dx.change_window_mode(false).unwrap();
    assert!(!topmost(&dx));
    dx.change_window_mode(true).unwrap();
    assert!(topmost(&dx));

    dx.set_window_z_order(WindowZOrder::Normal, false).unwrap();
    assert!(!topmost(&dx));
    assert!(is_above(hwnd(&dx), other.0));
    other.raise();
    assert!(is_above(other.0, hwnd(&dx)));

    dx.set_window_z_order(WindowZOrder::Top, false).unwrap();
    assert!(!topmost(&dx));
    assert!(is_above(hwnd(&dx), other.0));

    // アクティブにする指定でも、一番奥に置く。
    dx.set_window_z_order(WindowZOrder::Bottom, true).unwrap();
    assert!(is_above(other.0, hwnd(&dx)));
    // 配置し直しても、奥行きは変わらない。
    dx.set_graph_mode(300, 240).unwrap();
    assert!(is_above(other.0, hwnd(&dx)));
    dx.set_graph_mode(320, 240).unwrap();
    assert_eq!(window_rect(&dx), rect);

    // フルスクリーンでは手前に出し、戻すと設定した奥行きになる。
    dx.change_window_mode(false).unwrap();
    assert!(is_above(hwnd(&dx), other.0));
    dx.change_window_mode(true).unwrap();
    assert!(is_above(other.0, hwnd(&dx)));

    dx.change_window_mode(false).unwrap();
    dx.set_window_z_order(WindowZOrder::Topmost, true).unwrap();
    assert!(!topmost(&dx));
    dx.change_window_mode(true).unwrap();
    assert!(topmost(&dx));
    dx.change_window_mode(false).unwrap();
    assert!(!topmost(&dx));
}

#[test]
fn 奥行きの変更でアクティブにする() {
    let _lock = common::lock();
    use dxrust::windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, SetActiveWindow};
    let dx = common::builder().init().unwrap();
    let other = Other::new();
    // SAFETY: どちらも、このスレッドのウィンドウを扱うだけである。
    let (activate_other, active) = (
        || unsafe { SetActiveWindow(other.0) }.unwrap(),
        || unsafe { GetActiveWindow() },
    );
    activate_other();
    assert_eq!(active(), other.0);
    dx.set_window_z_order(WindowZOrder::Top, false).unwrap();
    assert_eq!(active(), other.0);
    dx.set_window_z_order(WindowZOrder::Top, true).unwrap();
    assert_eq!(active(), hwnd(&dx));
    activate_other();
    dx.set_window_z_order(WindowZOrder::Bottom, true).unwrap();
    assert_eq!(active(), other.0);
    // 隠しているウィンドウは、アクティブにしない。
    dx.set_window_visible_flag(false).unwrap();
    activate_other();
    dx.set_window_z_order(WindowZOrder::Top, true).unwrap();
    assert_eq!(active(), other.0);
}

#[test]
fn アクティブ状態の変化を知らせる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    dx.process_message().unwrap();
    send(&dx, WM_ACTIVATE, 1);
    assert!(dx.window_active_flag());

    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&log);
    dx.set_active_state_change_callback(move |active| sink.borrow_mut().push(active));
    // 同じ状態の通知では呼ばない。
    send(&dx, WM_ACTIVATE, 2);
    assert!(log.borrow().is_empty());
    send(&dx, WM_ACTIVATE, 0);
    assert!(!dx.window_active_flag());
    send(&dx, WM_ACTIVATEAPP, 0);
    send(&dx, WM_ACTIVATE, 1);
    assert!(dx.window_active_flag());
    // 上位16ビットが0でなければ、最小化されているため非アクティブになる。
    send(&dx, WM_ACTIVATE, 0x0001_0001);
    assert!(!dx.window_active_flag());
    send(&dx, WM_ACTIVATE, 1);
    send(&dx, WM_ACTIVATEAPP, 0);
    assert_eq!(*log.borrow(), [false, true, false, true, false]);

    dx.clear_active_state_change_callback();
    assert_eq!(Rc::strong_count(&log), 1);
    send(&dx, WM_ACTIVATE, 1);
    assert_eq!(log.borrow().len(), 5);
}

#[test]
fn アクティブ状態のコールバックの寿命() {
    let _lock = common::lock();
    let dx = Rc::new(common::builder().init().unwrap());
    send(&dx, WM_ACTIVATE, 1);
    // コールバックの中から`Dx`を使い、自分自身を解除できる。
    let calls = Rc::new(Cell::new(0));
    let (count, weak) = (Rc::clone(&calls), Rc::downgrade(&dx));
    dx.set_active_state_change_callback(move |active| {
        let dx = weak.upgrade().unwrap();
        assert_eq!(dx.window_active_flag(), active);
        dx.clear_active_state_change_callback();
        count.set(count.get() + 1);
    });
    send(&dx, WM_ACTIVATE, 0);
    send(&dx, WM_ACTIVATE, 1);
    assert_eq!(calls.get(), 1);
    assert_eq!(Rc::strong_count(&calls), 1);

    // panicは、次に呼んだ関数から再開する。
    let count = Rc::clone(&calls);
    dx.set_active_state_change_callback(move |_| {
        count.set(count.get() + 1);
        panic!("状態の変化");
    });
    let window = hwnd(&dx);
    // `Dx`の関数を呼ぶと再開するため、直接送る。2回目は、panicが残っているため呼ばない。
    for active in [0, 1] {
        // SAFETY: ポインターを含まないメッセージだけを送る。
        unsafe { SendMessageW(window, WM_ACTIVATE, Some(WPARAM(active)), Some(LPARAM(0))) };
    }
    let payload = catch_unwind(AssertUnwindSafe(|| dx.window_active_flag())).unwrap_err();
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"状態の変化"));
    assert!(dx.window_active_flag());
    assert_eq!(calls.get(), 2);

    // 終了処理では呼ばずに手放す。
    let called = Rc::new(Cell::new(false));
    let flag = Rc::clone(&called);
    dx.set_active_state_change_callback(move |_| flag.set(true));
    assert_eq!(Rc::into_inner(dx).unwrap().end(), Ok(()));
    assert!(!called.get());
    assert_eq!(Rc::strong_count(&called), 1);
}

#[test]
fn アクティブ状態のコールバックの破棄で起きたpanicもエラーにする() {
    struct PanicOnDrop;
    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("破棄");
        }
    }

    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let guard = PanicOnDrop;
    dx.set_active_state_change_callback(move |_| {
        let _ = &guard;
    });
    assert_eq!(
        dx.end(),
        Err(Error::CallbackPanicked {
            message: "破棄".to_owned()
        })
    );
    // 終了処理は最後まで行われ、もう一度初期化できる。
    assert!(!Dx::is_init());
    common::builder().init().unwrap();
}

#[test]
fn 処理が止まったことを記録する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    dx.process_message().unwrap();
    // 常に実行する設定では止まらない。
    send(&dx, WM_ACTIVATE, 0);
    dx.process_message().unwrap();
    assert!(!dx.no_active_state(false));

    dx.set_always_run_flag(false);
    send(&dx, WM_ACTIVATE, 0);
    let sender = common::post_later(&dx, Duration::from_millis(500), WM_ACTIVATE, 1);
    assert_eq!(dx.process_message(), Ok(true));
    sender.join().unwrap();
    assert!(dx.no_active_state(false));
    assert!(dx.no_active_state(true));
    assert!(!dx.no_active_state(false));
    dx.process_message().unwrap();
    assert!(!dx.no_active_state(false));
}

fn class_icon(dx: &Dx) -> usize {
    // SAFETY: クラスの設定を読むだけである。
    unsafe { GetClassLongPtrW(hwnd(dx), GCLP_HICON) }
}

fn application_icon() -> usize {
    // SAFETY: OSが用意している共有のアイコンを得るだけである。
    unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap().0 as usize
}

/// 不透明な16×16のアイコンを作る。
fn create_icon() -> HICON {
    let (and, xor) = ([0_u8; 32], [0xFF_u8; 32]);
    // SAFETY: 16×16の1ビットの画像には、それぞれ32バイトが必要で、その長さがある。
    unsafe { CreateIcon(None, 16, 16, 1, 1, and.as_ptr(), xor.as_ptr()) }.unwrap()
}

#[test]
fn アイコンをハンドルで設定する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert_eq!(class_icon(&dx), application_icon());
    let icon = create_icon();
    assert_eq!(dx.set_window_icon_handle(icon), Ok(()));
    assert_eq!(class_icon(&dx), icon.0 as usize);
    assert!(matches!(
        dx.set_window_icon_handle(HICON::default()),
        Err(Error::Core(_))
    ));
    assert_eq!(class_icon(&dx), icon.0 as usize);
    assert_eq!(dx.set_window_icon_id(0), Ok(()));
    assert_eq!(class_icon(&dx), application_icon());
    drop(dx);

    let dx = common::builder().window_icon_handle(icon).init().unwrap();
    assert_eq!(class_icon(&dx), icon.0 as usize);
    drop(dx);
    // SAFETY: `create_icon`が作ったもので、使っていたウィンドウは破棄した。
    unsafe { DestroyIcon(icon) }.unwrap();
}

/// 試験が終わると消すファイル。
struct TemporaryFile(PathBuf);

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `path`の実行ファイルに、番号3のアイコンのリソースを加える。
fn add_icon_resource(path: &Path) -> dxrust::windows::core::Result<()> {
    // BITMAPINFOHEADER。高さは、画像とマスクを合わせた値にする。
    let mut image = Vec::new();
    for value in [40_u32, 16, 32, 0x0001_0001, 0, 0, 0, 0, 0, 0] {
        image.extend(value.to_le_bytes());
    }
    image[12..16].copy_from_slice(&[1, 0, 1, 0]);
    // 2色のパレットと、画像、マスク。1行は4バイトに揃える。
    image.extend([0, 0, 0, 0, 255, 255, 255, 0]);
    image.extend([0xFF; 64]);
    image.extend([0; 64]);

    // GRPICONDIRと、1つのGRPICONDIRENTRY。
    let mut group = vec![0, 0, 1, 0, 1, 0, 16, 16, 2, 0, 1, 0, 1, 0];
    group.extend((image.len() as u32).to_le_bytes());
    group.extend(1_u16.to_le_bytes());

    let name: Vec<u16> = path.to_str().unwrap().encode_utf16().chain([0]).collect();
    // SAFETY: 名前は終端付きで、データは呼び出しの間有効である。
    unsafe {
        let update = BeginUpdateResourceW(PCWSTR(name.as_ptr()), false)?;
        for (kind, id, data) in [(RT_ICON, 1, &image), (RT_GROUP_ICON, 3, &group)] {
            UpdateResourceW(
                update,
                kind,
                PCWSTR(id as *const u16),
                0,
                Some(data.as_ptr().cast()),
                data.len() as u32,
            )?;
        }
        EndUpdateResourceW(update, false)
    }
}

#[test]
fn アイコンをリソースの番号で設定する() {
    const CHILD: &str = "DXRUST_TEST_ICON_RESOURCE";
    if std::env::var_os(CHILD).is_some() {
        // SAFETY: 実行ファイル自身のハンドルと、共有のアイコンを得るだけである。
        let expected = unsafe {
            let module: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            LoadIconW(Some(module), PCWSTR(3 as *const u16)).unwrap().0 as usize
        };
        assert_ne!(expected, application_icon());
        let dx = common::builder().init().unwrap();
        assert_eq!(dx.set_window_icon_id(3), Ok(()));
        assert_eq!(class_icon(&dx), expected);
        assert!(dx.set_window_icon_id(1).is_err());
        assert_eq!(class_icon(&dx), expected);
        drop(dx);
        let dx = common::builder().window_icon_id(3).init().unwrap();
        assert_eq!(class_icon(&dx), expected);
        return;
    }
    let _lock = common::lock();
    // 試験の実行ファイルにはリソースがない。
    assert!(matches!(
        common::builder().window_icon_id(3).init(),
        Err(Error::Window(WindowError::Os(error))) if error.operation() == "LoadIconW"
    ));

    // リソースを加えた写しで、同じ試験を実行する。
    let name = format!("dxrust-icon-{}.exe", std::process::id());
    let file = TemporaryFile(std::env::temp_dir().join(name));
    // 作った直後の写しをウイルス対策ソフトが開いていると書き込めないため、写しからやり直す。
    let mut result = Ok(());
    for _ in 0..10 {
        result = std::fs::copy(std::env::current_exe().unwrap(), &file.0)
            .map_err(|error| error.to_string())
            .and_then(|_| add_icon_resource(&file.0).map_err(|error| error.to_string()));
        if result.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    result.unwrap();
    let output = std::process::Command::new(&file.0)
        .args([
            "--exact",
            "アイコンをリソースの番号で設定する",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("1 passed"), "{text}");
}

thread_local! {
    /// 試験用のフックに届いた、押したキー。
    static KEYS: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
    /// 試験用のフックに届いた、離したキー。
    static RELEASED: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
}

/// 届いたキーを記録し、OSには渡さない。
unsafe extern "system" fn record_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        // SAFETY: OSから受け取った引数をそのまま渡す。
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }
    // SAFETY: `code`が0以上のとき、`lparam`は有効な`KBDLLHOOKSTRUCT`を指す。
    let key = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
    let modifier = [VK_MENU.0, VK_CONTROL.0, 0xA2, 0xA3, 0xA4, 0xA5].contains(&(key.vkCode as u16));
    if modifier {
        // 組み合わせを判定できるように、修飾キーは通す。
        // SAFETY: 同上。
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }
    const LLKHF_UP: u32 = 0x80;
    if key.flags.0 & LLKHF_UP == 0 {
        KEYS.with_borrow_mut(|keys| keys.push(key.vkCode as u16));
    } else {
        RELEASED.with_borrow_mut(|keys| keys.push(key.vkCode as u16));
    }
    LRESULT(1)
}

/// `modifier`を押しながら`key`を押し、試験用のフックに届いたキーを返す。
fn press(dx: &Dx, modifier: VIRTUAL_KEY, key: VIRTUAL_KEY) -> Vec<u16> {
    let input = |key, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let down = KEYBD_EVENT_FLAGS(0);
    KEYS.take();
    // キーの状態が反映されるように、1つずつ送る。
    for event in [
        input(modifier, down),
        input(key, down),
        input(key, KEYEVENTF_KEYUP),
        input(modifier, KEYEVENTF_KEYUP),
    ] {
        // SAFETY: `event`は有効で、大きさも正しい。
        assert_eq!(unsafe { SendInput(&[event], size_of::<INPUT>() as i32) }, 1);
        dx.process_message().unwrap();
    }
    KEYS.take()
}

/// ウィンドウを前面に出す。
fn bring_to_front(hwnd: HWND) {
    // OSは、最後に入力を送ったプロセスに、前面のウィンドウの変更を許す。
    let input = INPUT {
        r#type: INPUT_MOUSE,
        ..Default::default()
    };
    // SAFETY: 何も動かさないマウスの入力を送り、このスレッドのウィンドウを前面に出すだけである。
    unsafe {
        assert_eq!(SendInput(&[input], size_of::<INPUT>() as i32), 1);
        let _ = SetForegroundWindow(hwnd);
        assert_eq!(GetForegroundWindow(), hwnd);
    }
}

/// メニューが開いたら、すぐに閉じる。開いた回数を返す。
///
/// メニューは、次の入力があるまで処理を戻さないため、閉じないと試験が終わらない。
fn close_menus(dx: &Dx) -> Rc<Cell<u32>> {
    let opened = Rc::new(Cell::new(0));
    let (count, window) = (Rc::clone(&opened), hwnd(dx));
    set_message_hook(dx, move |message, _| {
        if message == WM_ENTERMENULOOP {
            count.set(count.get() + 1);
            // SAFETY: ポインターを含まないメッセージだけを送る。
            unsafe { PostMessageW(Some(window), WM_CANCELMODE, WPARAM(0), LPARAM(0)) }.unwrap();
        }
    });
    opened
}

/// 試験用のフック。破棄すると外す。
struct KeyRecorder(HHOOK);

impl KeyRecorder {
    fn new() -> Self {
        // SAFETY: `record_key`は、フックを外すまで有効である。
        let hook = unsafe {
            let module: HINSTANCE = GetModuleHandleW(None).unwrap().into();
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(record_key), Some(module), 0)
        };
        Self(hook.unwrap())
    }
}

impl Drop for KeyRecorder {
    fn drop(&mut self) {
        // SAFETY: `new`で設定したフックを1回だけ外す。
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

#[track_caller]
fn assert_switches(dx: &Dx, blocked: bool) {
    for (modifier, key) in [
        (VK_MENU, VK_TAB),
        (VK_MENU, VK_ESCAPE),
        (VK_MENU, VK_F4),
        (VK_CONTROL, VK_ESCAPE),
    ] {
        let expected = if blocked { vec![] } else { vec![key.0] };
        assert_eq!(press(dx, modifier, key), expected, "{modifier:?} {key:?}");
    }
}

#[test]
fn ほかのアプリへの切り替えを止める() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    close_menus(&dx);
    // フックは後に設定した方から呼ばれるため、ライブラリが止めたキーはここに届かない。
    let _recorder = KeyRecorder::new();
    let other = Other::new();
    bring_to_front(hwnd(&dx));
    assert_switches(&dx, false);
    assert_eq!(dx.set_sys_command_off_flag(true), Ok(()));
    assert_eq!(dx.set_sys_command_off_flag(true), Ok(()));
    assert_switches(&dx, true);
    // ほかのキーは止めない。
    assert_eq!(press(&dx, VK_MENU, VK_F13), [VK_F13.0]);
    assert_eq!(press(&dx, VK_CONTROL, VK_F4), [VK_F4.0]);
    // 離した通知は止めない。押した後に前面のウィンドウが変わっても、押したままにならないようにする。
    RELEASED.take();
    press(&dx, VK_MENU, VK_TAB);
    assert_eq!(RELEASED.take(), [VK_TAB.0]);
    // 前面にない間は止めない。
    bring_to_front(other.0);
    assert_switches(&dx, false);
    bring_to_front(hwnd(&dx));
    assert_switches(&dx, true);
    assert_eq!(dx.set_sys_command_off_flag(false), Ok(()));
    assert_switches(&dx, false);
}

#[test]
fn 前面にないまま起動しても切り替えを止めない() {
    let _lock = common::lock();
    for builder in [
        common::builder().window_visible_flag(false),
        common::builder().window_minimize_flag(true),
    ] {
        let other = Other::new();
        let dx = builder.init().unwrap();
        close_menus(&dx);
        let _recorder = KeyRecorder::new();
        bring_to_front(other.0);
        dx.set_sys_command_off_flag(true).unwrap();
        assert_switches(&dx, false);
        dx.set_window_visible_flag(true).unwrap();
        dx.set_window_minimize_flag(false).unwrap();
        bring_to_front(hwnd(&dx));
        assert_switches(&dx, true);
    }
}

#[test]
fn 切り替えを止めている間はキーでメニューを開かない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let (opened, window) = (close_menus(&dx), hwnd(&dx));
    // Alt+スペースと同じ通知を送る。
    let press_alt_space = || {
        // SAFETY: ポインターを含まないメッセージだけを送る。
        unsafe {
            SendMessageW(
                window,
                WM_SYSCOMMAND,
                Some(WPARAM(SC_KEYMENU as usize)),
                Some(LPARAM(' ' as isize)),
            )
        }
    };
    dx.set_sys_command_off_flag(true).unwrap();
    press_alt_space();
    assert_eq!(opened.get(), 0);
    dx.set_sys_command_off_flag(false).unwrap();
    press_alt_space();
    assert_eq!(opened.get(), 1);
}

#[test]
fn デスクトップの情報を返す() {
    let _lock = common::lock();
    // 初期化する前に呼べる。
    assert!(!Dx::is_init());
    let state = Dx::default_state().unwrap();
    let monitor = primary_areas().0;
    assert_eq!((state.left, state.top), (monitor.left, monitor.top));
    assert_eq!(
        (state.width, state.height),
        (monitor.width(), monitor.height())
    );
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: `mode`は大きさを設定済みで、書き込み可能である。
    assert!(unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool());
    assert_eq!(state.color_bit_depth, mode.dmBitsPerPel);
    // どちらの取得方法でも、0と1は「ハードウェアの既定値」を表す。
    assert_eq!(state.refresh_rate.max(1), mode.dmDisplayFrequency.max(1));
    assert_eq!(
        (state.pixel_width, state.pixel_height),
        (mode.dmPelsWidth, mode.dmPelsHeight)
    );
    // 試験の実行ファイルはDPIに対応していないため、常に96になる。
    assert_eq!((state.dpi_x, state.dpi_y), (96, 96));
}

#[test]
fn ウィンドウがない場合() {
    let _lock = common::lock();
    let dx = common::builder().not_win(true).init().unwrap();
    assert_window_error(&dx, &WindowError::Disabled);
    drop(dx);

    let dx = common::builder().init().unwrap();
    // SAFETY: このスレッドが作ったウィンドウである。
    unsafe { DestroyWindow(hwnd(&dx)) }.unwrap();
    assert_window_error(&dx, &WindowError::Destroyed);
}

#[test]
fn 変更中のコールバックで変えた設定が残る() {
    let _lock = common::lock();
    let run = |outer: fn(&Dx), nested: fn(&Dx)| {
        let builder = common::builder().window_init_position(1, 2);
        let dx = Rc::new(builder.init().unwrap());
        let weak = Rc::downgrade(&dx);
        let called = Rc::new(Cell::new(false));
        let flag = Rc::clone(&called);
        set_message_hook(&dx, move |message, _| {
            if message == WM_WINDOWPOSCHANGING && !flag.replace(true) {
                nested(&weak.upgrade().unwrap());
            }
        });
        outer(&dx);
        assert!(called.get());
        dx
    };
    let dx = run(
        |dx| dx.set_graph_mode(300, 200).unwrap(),
        |dx| dx.set_window_position(71, 72).unwrap(),
    );
    assert_eq!(dx.window_position(), Ok((71, 72)));
    assert_eq!(common::client_size(&dx), (300, 200));
    drop(dx);

    let dx = run(
        |dx| dx.set_window_position(71, 72).unwrap(),
        |dx| dx.set_window_size(200, 100).unwrap(),
    );
    assert_eq!(common::client_size(&dx), (200, 100));
    assert_centered(&dx);
    drop(dx);

    let dx = run(
        |dx| dx.set_window_size_change_enable_flag(false, false).unwrap(),
        |dx| dx.set_window_size(200, 100).unwrap(),
    );
    assert_eq!(common::client_size(&dx), (200, 100));
    drop(dx);

    // 最大と最小の大きさも、配置している途中で変えれば反映する。
    let limits: [fn(&Dx); 2] = [
        |dx| dx.set_window_max_size(300, 200).unwrap(),
        |dx| dx.set_window_min_size(330, 250).unwrap(),
    ];
    for (limit, size) in limits.into_iter().zip([(300, 200), (330, 250)]) {
        let dx = run(
            |dx| dx.set_window_size_change_enable_flag(false, false).unwrap(),
            limit,
        );
        assert_eq!(common::client_size(&dx), size);
    }
}

#[test]
fn 関数の中で起きたpanicをその関数で再開する() {
    let _lock = common::lock();
    let calls: [fn(&Dx); 9] = [
        |dx| drop(dx.set_window_style_mode(WindowStyleMode::NoTitleBar)),
        |dx| drop(dx.set_window_z_order(WindowZOrder::Bottom, false)),
        |dx| drop(dx.set_window_size_change_enable_flag(true, true)),
        |dx| drop(dx.set_window_size(100, 100)),
        |dx| drop(dx.set_window_size_extend_rate(1.5, 1.5)),
        |dx| drop(dx.set_window_visible_flag(false)),
        |dx| drop(dx.set_window_position(1, 1)),
        |dx| drop(dx.set_window_minimize_flag(true)),
        |dx| drop(dx.set_use_borderless_window_flag(true)),
    ];
    for call in calls {
        let dx = common::builder().init().unwrap();
        set_message_hook(&dx, |message, _| {
            if message == WM_WINDOWPOSCHANGING {
                panic!("処理中");
            }
        });
        let payload = catch_unwind(AssertUnwindSafe(|| call(&dx))).unwrap_err();
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"処理中"));
    }
}
