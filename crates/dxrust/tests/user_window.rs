//! 利用者が用意したウィンドウを使う試験。

#![cfg(windows)]

mod common;

use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

use common::{
    assert_pixels,
    graph::{Rgba, clear},
    window::{
        ColorWindow,
        client_rect,
        drop_files,
        ex_style,
        handle,
        read_pixels,
        redraw,
        send,
        style,
        window_rect,
    },
};
use dxrust::{
    CoreError,
    Dx,
    DxBuilder,
    Error,
    Rect,
    SwapEffect,
    WindowError,
    WindowRgn,
    WindowStyleMode,
    WindowZOrder,
    testing::presentation,
    windows::Win32::{
        Foundation::{GlobalFree, HWND, LPARAM, WPARAM},
        UI::{
            Input::Touch::{IsTouchWindow, REGISTER_TOUCH_WINDOW_FLAGS, RegisterTouchWindow},
            Shell::DragAcceptFiles,
            WindowsAndMessaging::{
                DestroyWindow,
                GWLP_WNDPROC,
                GetWindowLongPtrW,
                GetWindowTextW,
                HICON,
                IsWindow,
                IsWindowVisible,
                PostMessageW,
                SWP_NOMOVE,
                SWP_NOZORDER,
                SetWindowLongPtrW,
                SetWindowPos,
                WM_ACTIVATE,
                WM_APP,
                WM_CLOSE,
                WM_DROPFILES,
                WM_ENDSESSION,
                WM_KEYDOWN,
                WM_MOUSEWHEEL,
                WM_PAINT,
                WM_SYSCHAR,
                WS_CHILD,
                WS_EX_ACCEPTFILES,
                WS_OVERLAPPEDWINDOW,
                WS_VISIBLE,
            },
        },
    },
};

const GRAY: Rgba = [40, 50, 60, 255];
const RED: Rgba = [255, 0, 0, 255];
const BLACK: Rgba = [0, 0, 0, 255];

/// 大きさを設定していない、試験用の設定。
fn builder(window: &ColorWindow) -> DxBuilder {
    Dx::builder()
        .always_run_flag(true)
        .wait_vsync_flag(false)
        .use_direct3d11_warp_driver(true)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .out_application_log_valid_flag(false)
        .user_window(window.0)
}

fn window() -> ColorWindow {
    ColorWindow::new(Rect::new(60, 70, 160, 150), GRAY)
}

fn window_proc(window: &ColorWindow) -> isize {
    // SAFETY: 値を読むだけである。
    unsafe { GetWindowLongPtrW(window.0, GWLP_WNDPROC) }
}

fn post(window: &ColorWindow, message: u32, wparam: usize) {
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe { PostMessageW(Some(window.0), message, WPARAM(wparam), LPARAM(0)) }.unwrap();
}

fn title(window: &ColorWindow) -> String {
    let mut text = [0; 64];
    // SAFETY: `text`は書き込み可能である。
    let length = unsafe { GetWindowTextW(window.0, &mut text) };
    String::from_utf16(&text[..length as usize]).unwrap()
}

#[test]
fn 利用者のウィンドウを変えずに使い元に戻す() {
    let _lock = common::lock();
    let window = ColorWindow::with_style(
        Rect::new(60, 70, 260, 270),
        GRAY,
        WS_OVERLAPPEDWINDOW | WS_VISIBLE,
        None,
    );
    let state = || {
        (
            style(window.0),
            ex_style(window.0),
            window_rect(window.0),
            window_proc(&window),
            title(&window),
        )
    };
    let before = state();
    let client = client_rect(window.0);
    // ウィンドウを作るときの設定は、すべて無視する。
    let dx = builder(&window)
        .window_mode(false)
        .main_window_text("使わない")
        .window_style_mode(WindowStyleMode::NoTitleBar)
        .window_init_position(1, 2)
        .window_size(10, 10)
        .window_visible_flag(false)
        .init()
        .unwrap();
    assert_eq!(handle(&dx), window.0);
    assert!(dx.window_mode_flag());
    let after = state();
    assert_eq!(
        (after.0, after.1, after.2, &after.4),
        (before.0, before.1, before.2, &before.4)
    );
    assert_ne!(after.3, before.3);
    // 描画画面は、クライアント領域と同じ大きさになる。
    assert_eq!(dx.draw_screen_size(), (client.width(), client.height()));
    assert_eq!(dx.window_client_rect(), Ok(client));
    assert_eq!(dx.window_position(), Ok((before.2.left, before.2.top)));
    assert_eq!(
        dx.window_edge_width(),
        Ok((
            (client.left - before.2.left) as u32,
            (before.2.right - client.right) as u32,
            (client.top - before.2.top) as u32,
            (before.2.bottom - client.bottom) as u32,
        ))
    );

    let region = WindowRgn::from_fn(50, 50, |_, _| true).unwrap();
    dx.set_window_rgn(Some(region)).unwrap();
    dx.set_drag_file_valid_flag(true).unwrap();
    assert_ne!(ex_style(window.0), before.1);
    dx.end().unwrap();
    assert_eq!(state(), before);
    // SAFETY: どれも調べるだけである。
    unsafe {
        use dxrust::windows::Win32::Graphics::Gdi::{
            CreateRectRgn,
            DeleteObject,
            GetWindowRgn,
            RGN_ERROR,
        };
        assert!(IsWindow(Some(window.0)).as_bool());
        assert!(IsWindowVisible(window.0).as_bool());
        let region = CreateRectRgn(0, 0, 0, 0);
        assert_eq!(GetWindowRgn(window.0, region), RGN_ERROR);
        let _ = DeleteObject(region.into());
    }
}

#[test]
fn 画像のハンドルが残っていても同じウィンドウをもう一度使える() {
    let _lock = common::lock();
    let window = window();
    let mut graphs = Vec::new();
    for effect in [
        SwapEffect::Sequential,
        SwapEffect::FlipDiscard,
        SwapEffect::FlipSequential,
    ] {
        for _ in 0..2 {
            let dx = builder(&window)
                .graph_mode(32, 24)
                .use_direct3d11_swap_effect(effect)
                .init()
                .unwrap();
            assert_eq!(dx.draw_screen_size(), (32, 24));
            dx.screen_flip().unwrap();
            // 終了しても、デバイスが解放されない。
            graphs.push(dx.make_graph(4, 4).unwrap());
        }
    }
}

#[test]
fn メッセージをライブラリと利用者の両方が受け取る() {
    let _lock = common::lock();
    let window = window();
    let dx = builder(&window).init().unwrap();
    window.take_messages(WM_MOUSEWHEEL);
    let hooked = Rc::new(Cell::new(0));
    let counter = Rc::clone(&hooked);
    dx.set_hook_win_proc(move |_, message, wparam, _| {
        if message == WM_APP {
            counter.set(counter.get() + 1);
        }
        (message == WM_APP && wparam.0 == 2)
            .then_some(dxrust::windows::Win32::Foundation::LRESULT(9))
    });
    // ホイールを1段回す。
    send(window.0, WM_MOUSEWHEEL, 120 << 16, 0);
    dx.process_message().unwrap();
    assert_eq!(dx.mouse_wheel_rot_vol(true), Ok(1));
    assert_eq!(window.take_messages(WM_MOUSEWHEEL), [120 << 16]);
    // フックが結果を決めたメッセージは、利用者のプロシージャに渡さない。
    assert_eq!(send(window.0, WM_APP, 1, 0), 0);
    assert_eq!(send(window.0, WM_APP, 2, 0), 9);
    assert_eq!(hooked.get(), 2);
    assert_eq!(window.take_messages(WM_APP), [1]);
    drop(dx);
    send(window.0, WM_APP, 3, 0);
    assert_eq!(hooked.get(), 2);
    assert_eq!(window.take_messages(WM_APP), [3]);
}

#[test]
fn ライブラリの処理も利用者のウィンドウで働く() {
    let _lock = common::lock();
    let window = window();
    let dx = builder(&window).init().unwrap();
    let count = Rc::new(Cell::new(0));
    let counter = Rc::clone(&count);
    dx.set_shutdown_callback_function(move || counter.set(counter.get() + 1), "")
        .unwrap();
    send(window.0, WM_ENDSESSION, 1, 0);
    assert_eq!(count.get(), 1);
    assert_eq!(window.take_messages(WM_ENDSESSION), [1]);
    // メニューのキー操作は、利用者のプロシージャも受け取る。
    send(window.0, WM_SYSCHAR, 'a' as usize, 0);
    assert_eq!(window.take_messages(WM_SYSCHAR), ['a' as usize]);
    // 受け付けるときだけ、ドロップされたファイルをライブラリが受け取る。
    let path = std::path::Path::new(r"C:\あ.txt");
    let ignored = drop_files(window.0, &[path]);
    assert_eq!(window.take_messages(WM_DROPFILES).len(), 1);
    assert_eq!(dx.drag_file_num(), 0);
    // SAFETY: 受け取られなかったメモリを、1回だけ解放する。
    let _ = unsafe { GlobalFree(Some(ignored)) };
    dx.set_drag_file_valid_flag(true).unwrap();
    drop_files(window.0, &[path]);
    assert_eq!(window.take_messages(WM_DROPFILES), []);
    assert_eq!(dx.drag_file_path().as_deref(), Some(path));
}

#[test]
fn 利用者が登録したタッチとドロップを保つ() {
    let _lock = common::lock();
    let window = window();
    // SAFETY: このスレッドのウィンドウを調べるだけである。
    let is_touch = || unsafe { IsTouchWindow(window.0, None) }.as_bool();
    let accepts = || ex_style(window.0) & WS_EX_ACCEPTFILES.0 != 0;
    // 登録していなければ、終了した後に登録を残さない。
    drop(builder(&window).drag_file_valid_flag(true).init().unwrap());
    assert!(!is_touch());
    assert!(!accepts());

    // SAFETY: このスレッドのウィンドウである。
    let supports_touch = unsafe {
        DragAcceptFiles(window.0, true);
        RegisterTouchWindow(window.0, REGISTER_TOUCH_WINDOW_FLAGS(0)).is_ok()
    };
    for valid in [true, false] {
        let dx = builder(&window).init().unwrap();
        assert!(accepts());
        dx.set_drag_file_valid_flag(valid).unwrap();
        assert_eq!(accepts(), valid);
        drop(dx);
        assert!(accepts());
        assert_eq!(is_touch(), supports_touch);
    }
}

#[test]
fn メッセージを取り出すかを選ぶ() {
    let _lock = common::lock();
    for takes in [true, false] {
        let window = window();
        let builder = builder(&window);
        // 既定では取り出す。
        let builder = if takes {
            builder
        } else {
            builder.user_window_message_process_dx_lib_flag(false)
        };
        let dx = builder.init().unwrap();
        window.take_messages(WM_APP);
        post(&window, WM_APP, 7);
        assert_eq!(dx.process_message(), Ok(true));
        let expected: &[usize] = if takes { &[7] } else { &[] };
        assert_eq!(window.take_messages(WM_APP), expected);
    }
}

#[test]
fn 非アクティブでも待たない() {
    let _lock = common::lock();
    let window = window();
    let dx = builder(&window).always_run_flag(false).init().unwrap();
    // 初めはアクティブとして扱う。
    assert!(dx.window_active_flag());
    send(window.0, WM_ACTIVATE, 0, 0);
    // 待つなら、ここから戻らない。
    assert_eq!(dx.process_message(), Ok(true));
    assert!(!dx.window_active_flag());
    send(window.0, WM_ACTIVATE, 1, 0);
    assert!(dx.window_active_flag());
}

#[test]
fn 閉じる操作は利用者が処理し破棄されると終わる() {
    let _lock = common::lock();
    let window = window();
    let proc = window_proc(&window);
    let dx = builder(&window).init().unwrap();
    window.take_messages(WM_CLOSE);
    let dx = {
        // プロシージャの既定の処理で、ウィンドウが破棄される。
        send(window.0, WM_CLOSE, 0, 0);
        assert_eq!(window.take_messages(WM_CLOSE), [0]);
        // SAFETY: 調べるだけである。
        assert!(!unsafe { IsWindow(Some(window.0)) }.as_bool());
        dx
    };
    assert_eq!(dx.process_message(), Ok(false));
    assert_eq!(dx.window_size(), Err(WindowError::Destroyed.into()));
    assert!(dx.screen_flip().is_err());
    dx.end().unwrap();
    assert!(!common::take_quit_message());

    // 次のウィンドウには影響しない。
    let next = self::window();
    assert_eq!(window_proc(&next), proc);
    let dx = builder(&next).init().unwrap();
    assert_eq!(dx.process_message(), Ok(true));
}

#[test]
fn ほかの処理がプロシージャを替えていても壊さない() {
    use dxrust::windows::Win32::Foundation::LRESULT;

    thread_local! {
        static PREVIOUS: Cell<isize> = const { Cell::new(0) };
    }
    unsafe extern "system" fn proc(hwnd: HWND, id: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        use dxrust::windows::Win32::UI::WindowsAndMessaging::{CallWindowProcW, WNDPROC};
        // SAFETY: 替える前のプロシージャに、そのまま渡す。
        unsafe {
            let previous = std::mem::transmute::<isize, WNDPROC>(PREVIOUS.get());
            CallWindowProcW(previous, hwnd, id, w, l)
        }
    }

    let _lock = common::lock();
    let window = window();
    let dx = builder(&window).init().unwrap();
    // SAFETY: このスレッドのウィンドウのプロシージャを、同じ型の関数に替える。
    PREVIOUS.set(unsafe { SetWindowLongPtrW(window.0, GWLP_WNDPROC, proc as *const () as isize) });
    drop(dx);
    // 後から替えた関数を外さず、終了した後もメッセージが元の関数に届く。
    assert_eq!(window_proc(&window), proc as *const () as isize);
    window.take_messages(WM_APP);
    send(window.0, WM_APP, 1, 0);
    assert_eq!(window.take_messages(WM_APP), [1]);

    // 同じウィンドウをもう一度使っても、1回ずつ届く。
    let dx = builder(&window).init().unwrap();
    let count = Rc::new(Cell::new(0));
    let counter = Rc::clone(&count);
    dx.set_hook_win_proc(move |_, message, _, _| {
        counter.set(counter.get() + u32::from(message == WM_APP));
        None
    });
    send(window.0, WM_APP, 2, 0);
    assert_eq!(count.get(), 1);
    assert_eq!(window.take_messages(WM_APP), [2]);
    drop(dx);
    send(window.0, WM_APP, 3, 0);
    assert_eq!(window.take_messages(WM_APP), [3]);
}

#[test]
fn フックのpanicを利用者のプロシージャの外で再開する() {
    let _lock = common::lock();
    let window = window();
    let dx = builder(&window).init().unwrap();
    dx.set_hook_win_proc(|_, message, _, _| {
        if message == WM_APP {
            panic!("フック");
        }
        None
    });
    send(window.0, WM_APP, 1, 0);
    // 利用者のプロシージャには届く。
    assert_eq!(window.take_messages(WM_APP), [1]);
    let payload = catch_unwind(AssertUnwindSafe(|| drop(dx.process_message()))).unwrap_err();
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"フック"));
}

#[test]
fn 利用者のウィンドウに表示し描き直す() {
    let _lock = common::lock();
    let window = window();
    let dx = builder(&window).graph_mode(50, 20).init().unwrap();
    dx.process_message().unwrap();
    clear(&dx, RED);
    dx.set_background_color(0, 0, 0, 255);
    dx.screen_flip().unwrap();
    dx.screen_flip().unwrap();
    // 100×80のクライアント領域に、縦横比を保って広げる。
    let image = presentation(&dx).unwrap().image;
    assert_eq!((image.width, image.height), (100, 80));
    assert_pixels(
        &image,
        |_, y| {
            if (20..60).contains(&y) { RED } else { BLACK }
        },
    );

    // 利用者のプロシージャが塗った後に、表示し直す。
    let count = || presentation(&dx).unwrap().present_count;
    let shown = count();
    window.take_messages(WM_PAINT);
    redraw(window.0);
    assert_eq!(window.take_messages(WM_PAINT).len(), 1);
    assert_eq!(count(), shown + 1);
    assert!(dx.paint_message_flag());
    dx.set_use_dx_lib_wm_paint_process(false);
    redraw(window.0);
    assert_eq!(count(), shown + 1);

    // ウィンドウの大きさが変われば、合わせる。描画画面の大きさは変わらない。
    // SAFETY: このスレッドのウィンドウの大きさを変えるだけである。
    unsafe { SetWindowPos(window.0, None, 0, 0, 50, 20, SWP_NOMOVE | SWP_NOZORDER) }.unwrap();
    dx.screen_flip().unwrap();
    dx.screen_flip().unwrap();
    let image = presentation(&dx).unwrap().image;
    assert_eq!((image.width, image.height), (50, 20));
    assert_pixels(&image, |_, _| RED);
    // 描画画面の大きさは変えられる。ウィンドウは変わらない。
    let rect = window_rect(window.0);
    dx.set_graph_mode(64, 48).unwrap();
    assert_eq!(dx.draw_screen_size(), (64, 48));
    assert_eq!(window_rect(window.0), rect);
}

#[test]
fn 子ウィンドウに表示する() {
    let _lock = common::lock();
    let parent = window();
    let child = ColorWindow::with_style(
        Rect::new(10, 20, 50, 50),
        GRAY,
        WS_CHILD | WS_VISIBLE,
        Some(parent.0),
    );
    let dx = builder(&parent).user_child_window(child.0).init().unwrap();
    assert_eq!(handle(&dx), parent.0);
    assert_eq!(dx.draw_screen_size(), (40, 30));
    assert_eq!(dx.window_client_rect(), Ok(client_rect(child.0)));
    clear(&dx, RED);
    dx.screen_flip().unwrap();
    dx.screen_flip().unwrap();
    let image = presentation(&dx).unwrap().image;
    assert_eq!((image.width, image.height), (40, 30));
    assert_pixels(&image, |_, _| RED);
    // 親のウィンドウには表示しない。
    assert_eq!(
        read_pixels(Some(parent.0), Rect::new(0, 0, 10, 80)).pixels,
        [GRAY; 800]
    );
    assert!(matches!(
        dx.set_screen_flip_target_window(child.0, 1.0, 1.0),
        Err(Error::Core(CoreError::InvalidArgument { name: "hwnd", .. }))
    ));
    // 入力は、親のウィンドウで受け取る。
    send(parent.0, WM_KEYDOWN, 0x41, 0x1e_0001);
    assert_eq!(dx.process_message(), Ok(true));
}

#[test]
fn ウィンドウを変える関数をエラーにする() {
    #[track_caller]
    fn check<T: std::fmt::Debug + PartialEq>(result: Result<T, Error>) {
        assert_eq!(result, Err(WindowError::UserWindow.into()));
    }
    let _lock = common::lock();
    let window = window();
    let dx = builder(&window)
        .use_back_buffer_trans_color(Some(dxrust::get_color(0, 0, 0)))
        .use_update_layered_window_flag(true)
        .init()
        .unwrap();
    let state = || (style(window.0), ex_style(window.0), window_rect(window.0));
    let before = state();
    check(dx.change_window_mode(false));
    check(dx.set_window_icon_id(0));
    check(dx.set_window_icon_handle(HICON(std::ptr::dangling_mut())));
    check(dx.set_window_style_mode(WindowStyleMode::NoTitleBar));
    check(dx.set_window_z_order(WindowZOrder::Top, true));
    check(dx.set_window_size_change_enable_flag(true, true));
    check(dx.set_window_size_extend_rate(2.0, 2.0));
    check(dx.set_window_size(10, 10));
    check(dx.set_window_position(0, 0));
    check(dx.set_window_visible_flag(false));
    check(dx.set_window_minimize_flag(true));
    check(dx.set_use_borderless_window_flag(true));
    check(dx.set_window_max_size(10, 10));
    check(dx.set_window_min_size(10, 10));
    check(dx.set_use_back_buffer_trans_color(None));
    check(dx.set_use_update_layered_window_flag(true));
    check(dx.set_use_mouse_event_transparent_window_flag(true));
    check(dx.set_use_async_change_window_mode_function(|| {}));
    let image = dxrust::BaseImage::new(8, 8, dxrust::ColorData::ARGB8).unwrap();
    check(dx.update_layered_window_for_base_image(&image));
    assert_eq!(dx.change_window_mode(true), Ok(()));
    assert_eq!(state(), before);
    // 透明な部分を持つウィンドウの設定も無視し、ふつうに表示する。
    let shown = presentation(&dx).unwrap().present_count;
    dx.screen_flip().unwrap();
    assert_eq!(presentation(&dx).unwrap().present_count, shown + 1);
}

#[test]
fn 使えないウィンドウをエラーにする() {
    let _lock = common::lock();
    let window = window();
    let hwnd = window.0;
    let proc = window_proc(&window);
    let error = |builder: DxBuilder| builder.init().map(drop).unwrap_err();
    let invalid = Error::from(WindowError::InvalidHandle);
    let gone = self::window();
    let missing = gone.0;
    // SAFETY: このスレッドのウィンドウである。
    unsafe { DestroyWindow(missing) }.unwrap();
    for bad in [missing, HWND::default()] {
        assert_eq!(error(common::builder().user_window(bad)), invalid);
        assert_eq!(error(builder(&window).user_child_window(bad)), invalid);
    }
    assert!(matches!(
        error(common::builder().user_child_window(hwnd)),
        Error::Core(CoreError::InvalidArgument {
            name: "user_child_window",
            ..
        })
    ));
    // ほかのスレッドのウィンドウ。
    let builder = builder(&window);
    let result = std::thread::spawn(move || builder.init().map(drop))
        .join()
        .unwrap();
    assert!(matches!(
        result,
        Err(Error::Core(CoreError::InvalidArgument {
            name: "user_window",
            ..
        }))
    ));
    // 途中で失敗しても、元のプロシージャに戻す。
    let result = self::builder(&window)
        .use_direct3d11_warp_driver(false)
        .use_direct3d11_adapter_index(1000)
        .init();
    assert!(result.is_err());
    assert_eq!(window_proc(&window), proc);
    assert!(!Dx::is_init());

    // ウィンドウを使わない設定では、使わない。
    let dx = self::builder(&window).not_win(true).init().unwrap();
    assert_eq!(window_proc(&window), proc);
    assert_eq!(dx.window_size(), Err(WindowError::Disabled.into()));
}
