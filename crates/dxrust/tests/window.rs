//! ウィンドウとメッセージ処理の試験。

#![cfg(windows)]

mod common;

use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    time::{Duration, Instant},
};

use common::assert_pixels;
use dxrust::{
    Dx,
    Error,
    Rect,
    WindowError,
    testing::{read_back_screen, set_message_hook},
    windows::Win32::{
        Foundation::{LPARAM, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            ClientToScreen,
            GetMonitorInfoW,
            MONITOR_DEFAULTTOPRIMARY,
            MONITORINFO,
            MonitorFromPoint,
        },
        UI::WindowsAndMessaging::{
            DestroyWindow,
            GWL_STYLE,
            GetClassNameW,
            GetWindowLongPtrW,
            GetWindowRect,
            GetWindowTextW,
            IsIconic,
            IsWindow,
            IsWindowVisible,
            PostQuitMessage,
            SC_CLOSE,
            SC_MONITORPOWER,
            SW_MINIMIZE,
            SW_RESTORE,
            SWP_NOSIZE,
            SWP_NOZORDER,
            SendMessageW,
            SetWindowPos,
            ShowWindow,
            WM_ACTIVATE,
            WM_ACTIVATEAPP,
            WM_APP,
            WM_CLOSE,
            WM_SETTEXT,
            WM_SYSCOMMAND,
            WM_WINDOWPOSCHANGED,
            WS_CAPTION,
            WS_VISIBLE,
        },
    },
};

const PAUSE: Duration = Duration::from_millis(150);

fn window_rect(dx: &Dx) -> Rect {
    let mut rect = RECT::default();
    // SAFETY: `rect`は書き込み可能である。
    unsafe { GetWindowRect(dx.main_window_handle().unwrap(), &mut rect) }.unwrap();
    Rect::new(rect.left, rect.top, rect.right, rect.bottom)
}

fn style(dx: &Dx) -> u32 {
    // SAFETY: 様式を読むだけである。
    unsafe { GetWindowLongPtrW(dx.main_window_handle().unwrap(), GWL_STYLE) as u32 }
}

fn primary_monitor() -> Rect {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info`は大きさを設定済みで、書き込み可能である。
    unsafe {
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        assert!(GetMonitorInfoW(monitor, &mut info).as_bool());
    }
    let area = info.rcMonitor;
    Rect::new(area.left, area.top, area.right, area.bottom)
}

fn text(dx: &Dx) -> String {
    let mut buffer = [0; 256];
    // SAFETY: バッファの長さはスライスから渡る。
    let length = unsafe { GetWindowTextW(dx.main_window_handle().unwrap(), &mut buffer) };
    String::from_utf16(&buffer[..length as usize]).unwrap()
}

fn class_name(dx: &Dx) -> String {
    let mut buffer = [0; 256];
    // SAFETY: バッファの長さはスライスから渡る。
    let length = unsafe { GetClassNameW(dx.main_window_handle().unwrap(), &mut buffer) };
    String::from_utf16(&buffer[..length as usize]).unwrap()
}

fn send(dx: &Dx, message: u32, wparam: usize) -> isize {
    let hwnd = dx.main_window_handle().unwrap();
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe { SendMessageW(hwnd, message, Some(WPARAM(wparam)), Some(LPARAM(0))) }.0
}

fn is_visible(dx: &Dx) -> bool {
    // SAFETY: 表示状態を調べるだけである。
    unsafe { IsWindowVisible(dx.main_window_handle().unwrap()) }.as_bool()
}

#[test]
fn ウィンドウモードの大きさと位置() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert!(dx.window_mode_flag());
    assert_eq!(common::client_size(&dx), (320, 240));
    assert_eq!(style(&dx) & WS_CAPTION.0, WS_CAPTION.0);
    assert!(is_visible(&dx));

    let (window, monitor) = (window_rect(&dx), primary_monitor());
    let margin = |low: i32, high: i32| (low - high).abs();
    // 端数があるため、左右と上下の余白の差は1以下になる。
    assert!(margin(window.left - monitor.left, monitor.right - window.right) <= 1);
    assert!(margin(window.top - monitor.top, monitor.bottom - window.bottom) <= 1);
}

#[test]
fn フルスクリーンはモニター全体を覆う() {
    let _lock = common::lock();
    let dx = common::builder().window_mode(false).init().unwrap();
    assert!(!dx.window_mode_flag());
    assert_eq!(window_rect(&dx), primary_monitor());
    let mut origin = POINT::default();
    // SAFETY: `origin`は読み書き可能である。
    assert!(unsafe { ClientToScreen(dx.main_window_handle().unwrap(), &mut origin) }.as_bool());
    assert_eq!((origin.x, origin.y), (0, 0));
    assert_eq!(style(&dx) & WS_CAPTION.0, 0);
    assert_eq!(dx.screen_flip(), Ok(()));
}

#[test]
fn 起動後にウィンドウモードを切り替える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let windowed = window_rect(&dx);

    assert_eq!(dx.change_window_mode(false), Ok(()));
    assert!(!dx.window_mode_flag());
    assert_eq!(window_rect(&dx), primary_monitor());
    assert_eq!(style(&dx) & (WS_CAPTION.0 | WS_VISIBLE.0), WS_VISIBLE.0);
    assert_eq!(dx.screen_flip(), Ok(()));

    assert_eq!(dx.change_window_mode(true), Ok(()));
    assert!(dx.window_mode_flag());
    assert_eq!(window_rect(&dx), windowed);
    assert_eq!(common::client_size(&dx), (320, 240));
    assert_eq!(dx.screen_flip(), Ok(()));

    // 同じモードと同じ大きさなら、動かしたウィンドウも画面の内容もそのまま残る。
    // SAFETY: このスレッドが作ったウィンドウである。
    unsafe {
        let hwnd = dx.main_window_handle().unwrap();
        SetWindowPos(hwnd, None, 5, 6, 0, 0, SWP_NOSIZE | SWP_NOZORDER).unwrap();
    }
    let moved = window_rect(&dx);
    assert_ne!(moved, windowed);
    dx.set_background_color(1, 2, 3, 4);
    dx.clear_draw_screen().unwrap();
    assert_eq!(dx.change_window_mode(true), Ok(()));
    assert_eq!(dx.set_graph_mode(320, 240), Ok(()));
    assert_eq!(window_rect(&dx), moved);
    assert_pixels(&read_back_screen(&dx).unwrap(), |_, _| [1, 2, 3, 4]);
}

#[test]
fn 最小化中の変更を元に戻したときに反映する() {
    let _lock = common::lock();
    let show = |dx: &Dx, command| {
        // SAFETY: このスレッドが作ったウィンドウである。
        let _ = unsafe { ShowWindow(dx.main_window_handle().unwrap(), command) };
        dx.process_message().unwrap();
    };
    let is_minimized = |dx: &Dx| {
        // SAFETY: 状態を調べるだけである。
        unsafe { IsIconic(dx.main_window_handle().unwrap()) }.as_bool()
    };
    let dx = common::builder().init().unwrap();
    let expected = {
        dx.set_graph_mode(400, 300).unwrap();
        window_rect(&dx)
    };
    dx.set_graph_mode(320, 240).unwrap();

    show(&dx, SW_MINIMIZE);
    assert_eq!(dx.set_graph_mode(400, 300), Ok(()));
    assert!(is_minimized(&dx));
    show(&dx, SW_RESTORE);
    assert_eq!(common::client_size(&dx), (400, 300));
    assert_eq!(window_rect(&dx), expected);

    show(&dx, SW_MINIMIZE);
    assert_eq!(dx.change_window_mode(false), Ok(()));
    assert!(is_minimized(&dx));
    show(&dx, SW_RESTORE);
    assert_eq!(window_rect(&dx), primary_monitor());
    let (monitor, client) = (primary_monitor(), common::client_size(&dx));
    assert_eq!(client, (monitor.right, monitor.bottom));

    show(&dx, SW_MINIMIZE);
    assert_eq!(dx.change_window_mode(true), Ok(()));
    show(&dx, SW_RESTORE);
    assert_eq!(window_rect(&dx), expected);
    assert_eq!(dx.screen_flip(), Ok(()));

    // 閉じて隠したウィンドウは、大きさを変えても表示しない。
    show(&dx, SW_MINIMIZE);
    send(&dx, WM_CLOSE, 0);
    assert_eq!(dx.set_graph_mode(320, 240), Ok(()));
    assert!(!is_visible(&dx));
}

#[test]
fn 既定の設定() {
    let _lock = common::lock();
    // 描画だけは環境に依存しないように止める。
    let dx = Dx::builder().not_draw(true).init().unwrap();
    assert_eq!(text(&dx), "dxrust");
    assert_eq!(class_name(&dx), "dxrust");
    assert!(!dx.window_mode_flag());
    assert!(!dx.always_run_flag());
    assert!(dx.wait_vsync_flag());
    assert_eq!(dx.background_color(), (0, 0, 0, 0));
    assert!(!dx.window_close_flag());
    assert!(!dx.window_user_close_flag(false));
    dx.change_window_mode(true).unwrap();
    assert_eq!(common::client_size(&dx), (640, 480));
}

#[test]
fn 設定した値を取得できる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert!(dx.always_run_flag());
    assert!(!dx.wait_vsync_flag());
    dx.set_always_run_flag(false);
    dx.set_wait_vsync_flag(true);
    assert!(!dx.always_run_flag());
    assert!(dx.wait_vsync_flag());
}

#[test]
fn タイトルとクラス名() {
    let _lock = common::lock();
    let dx = common::builder()
        .main_window_text("題名𠮷")
        .main_window_class_name("dxrust-試験")
        .init()
        .unwrap();
    assert_eq!(text(&dx), "題名𠮷");
    assert_eq!(class_name(&dx), "dxrust-試験");

    assert_eq!(dx.set_main_window_text("変更後"), Ok(()));
    assert_eq!(text(&dx), "変更後");
    assert_eq!(dx.set_main_window_text(""), Ok(()));
    assert_eq!(text(&dx), "");
    assert_eq!(dx.set_main_window_text("残る"), Ok(()));
    assert!(matches!(
        dx.set_main_window_text("a\0b"),
        Err(Error::Core(_))
    ));
    assert_eq!(text(&dx), "残る");
}

#[test]
fn 閉じるボタンで終了する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert_eq!(dx.process_message(), Ok(true));
    // 閉じるボタンを押したときと同じ順に、WM_SYSCOMMANDからWM_CLOSEが送られる。
    common::post(&dx, WM_SYSCOMMAND, SC_CLOSE as usize);
    assert_eq!(dx.process_message(), Ok(false));
    assert_eq!(dx.process_message(), Ok(false));
    assert!(dx.window_close_flag());
    assert!(!is_visible(&dx));
    // 終了が決まった後は、記録を消せない。
    assert!(dx.window_user_close_flag(true));
    assert!(dx.window_user_close_flag(false));
    // ループを抜けるまでの描画は失敗しない。
    assert_eq!(dx.screen_flip(), Ok(()));
    assert_eq!(dx.end(), Ok(()));
}

#[test]
fn 閉じるボタンで終了しない設定() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_user_close_enable_flag(false)
        .init()
        .unwrap();
    common::post(&dx, WM_CLOSE, 0);
    assert_eq!(dx.process_message(), Ok(true));
    assert!(is_visible(&dx));
    assert!(!dx.window_close_flag());
    assert!(dx.window_user_close_flag(false));
    assert!(dx.window_user_close_flag(true));
    assert!(!dx.window_user_close_flag(false));

    dx.set_window_user_close_enable_flag(true);
    common::post(&dx, WM_CLOSE, 0);
    assert_eq!(dx.process_message(), Ok(false));
}

#[test]
fn wm_quitで終了する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    // SAFETY: このスレッドのキューに終了を記録するだけである。
    unsafe { PostQuitMessage(0) };
    assert_eq!(dx.process_message(), Ok(false));
    assert!(dx.window_close_flag());
    assert!(!dx.window_user_close_flag(false));
}

#[test]
fn ウィンドウを外部から破棄された場合() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = dx.main_window_handle().unwrap();
    // SAFETY: このスレッドが作ったウィンドウである。
    unsafe { DestroyWindow(hwnd) }.unwrap();
    assert_eq!(dx.process_message(), Ok(false));
    let destroyed = Error::Window(WindowError::Destroyed);
    assert_eq!(dx.main_window_handle(), Err(destroyed.clone()));
    assert_eq!(dx.screen_flip(), Err(destroyed.clone()));
    assert_eq!(dx.set_main_window_text("a"), Err(destroyed.clone()));
    assert_eq!(dx.set_graph_mode(10, 10), Err(destroyed));
    assert_eq!(dx.end(), Ok(()));
}

#[test]
fn 終了時のpostquitmessage() {
    let _lock = common::lock();
    common::builder().init().unwrap().end().unwrap();
    assert!(!common::take_quit_message());

    let dx = common::builder()
        .end_post_quit_message_flag(true)
        .init()
        .unwrap();
    dx.end().unwrap();
    assert!(common::take_quit_message());

    let dx = common::builder().init().unwrap();
    dx.set_end_post_quit_message_flag(true);
    drop(dx);
    assert!(common::take_quit_message());

    let dx = common::builder()
        .not_win(true)
        .end_post_quit_message_flag(true)
        .init()
        .unwrap();
    dx.set_end_post_quit_message_flag(true);
    drop(dx);
    assert!(!common::take_quit_message());
}

/// `process_message`が、`resume`のメッセージが届くまで戻らないことを確かめる。
fn assert_waits(dx: &Dx, resume: (u32, usize), running: bool) {
    let start = Instant::now();
    let sender = common::post_later(dx, PAUSE, resume.0, resume.1);
    assert_eq!(dx.process_message(), Ok(running));
    let elapsed = start.elapsed();
    sender.join().unwrap();
    assert!(elapsed >= PAUSE, "待たずに戻った: {elapsed:?}");
}

#[test]
fn 非アクティブの間は待つ() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    dx.process_message().unwrap();
    dx.set_always_run_flag(false);

    // WA_INACTIVE → WA_ACTIVE
    send(&dx, WM_ACTIVATE, 0);
    assert_waits(&dx, (WM_ACTIVATE, 1), true);
    // アクティブなら待たない。
    assert_eq!(dx.process_message(), Ok(true));

    // ほかのアプリがアクティブになった場合。WA_CLICKACTIVEで戻る。
    send(&dx, WM_ACTIVATEAPP, 0);
    assert_waits(&dx, (WM_ACTIVATE, 2), true);

    // ほかのアプリから切り替わった通知だけでは戻らない。
    send(&dx, WM_ACTIVATE, 0);
    send(&dx, WM_ACTIVATEAPP, 1);
    assert_waits(&dx, (WM_ACTIVATE, 1), true);

    // 上位16ビットが0でなければ、最小化されているため非アクティブとして扱う。
    send(&dx, WM_ACTIVATE, 0x0001_0001);
    assert_waits(&dx, (WM_ACTIVATE, 1), true);

    // 待っている間に閉じられたら、終了する。
    send(&dx, WM_ACTIVATE, 0);
    assert_waits(&dx, (WM_CLOSE, 0), false);
}

#[test]
fn 常に実行する設定では非アクティブでも待たない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    send(&dx, WM_ACTIVATE, 0);
    assert_eq!(dx.process_message(), Ok(true));
}

#[test]
fn 最小化している間は待つ() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = dx.main_window_handle().unwrap();
    // SAFETY: このスレッドが作ったウィンドウである。
    let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
    // 大きさが0でも表示に失敗しない。
    assert_eq!(dx.process_message(), Ok(true));
    assert_eq!(dx.screen_flip(), Ok(()));

    dx.set_always_run_flag(false);
    // アクティブ化の通知だけでは、最小化が解けないため戻らない。
    common::post(&dx, WM_ACTIVATE, 1);
    assert_waits(&dx, (WM_CLOSE, 0), false);
}

#[test]
fn 最小化から戻した後も表示できる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = dx.main_window_handle().unwrap();
    for command in [SW_MINIMIZE, SW_RESTORE] {
        // SAFETY: このスレッドが作ったウィンドウである。
        let _ = unsafe { ShowWindow(hwnd, command) };
        assert_eq!(dx.process_message(), Ok(true));
        assert_eq!(dx.screen_flip(), Ok(()));
    }
    assert_eq!(common::client_size(&dx), (320, 240));
}

#[test]
fn スクリーンセーバーと省電力を止める() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    const SC_SCREENSAVE: u32 = 0xF140;
    for command in [SC_SCREENSAVE, SC_MONITORPOWER, SC_SCREENSAVE | 0xF] {
        assert_eq!(send(&dx, WM_SYSCOMMAND, command as usize), 0);
    }
    assert_eq!(dx.process_message(), Ok(true));
}

#[test]
fn キューにあるメッセージをすべて処理する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let received = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&received);
    set_message_hook(&dx, move |message, wparam| {
        if message == WM_APP {
            log.borrow_mut().push(wparam);
        }
    });
    for value in 0..100 {
        common::post(&dx, WM_APP, value);
    }
    assert_eq!(dx.process_message(), Ok(true));
    assert_eq!(*received.borrow(), (0..100).collect::<Vec<_>>());
}

/// `WM_APP`を受け取ると、`wparam`を文にしてpanicするようにする。
fn panic_on_app_message(dx: &Dx) {
    set_message_hook(dx, |message, wparam| {
        if message == WM_APP {
            panic!("コールバック{wparam}");
        }
    });
}

fn panic_message(f: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(f)).unwrap_err();
    match payload.downcast::<String>() {
        Ok(message) => *message,
        Err(payload) => (*payload.downcast_ref::<&str>().unwrap()).to_owned(),
    }
}

#[test]
fn コールバックのpanicをprocess_messageから再開する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    panic_on_app_message(&dx);
    common::post(&dx, WM_APP, 1);
    let message = panic_message(|| {
        let _ = dx.process_message();
    });
    assert_eq!(message, "コールバック1");
    // 再開した後は、続けて使える。
    assert_eq!(dx.process_message(), Ok(true));
    assert_eq!(dx.end(), Ok(()));
}

#[test]
fn 待っている間のpanicも再開する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    dx.process_message().unwrap();
    panic_on_app_message(&dx);
    dx.set_always_run_flag(false);
    send(&dx, WM_ACTIVATE, 0);
    common::post(&dx, WM_APP, 6);
    let message = panic_message(|| {
        let _ = dx.process_message();
    });
    assert_eq!(message, "コールバック6");
}

#[test]
fn コールバックのpanicを次の関数で再開する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    panic_on_app_message(&dx);
    // `Dx`の関数の外で受け取ったメッセージは、次の関数で再開する。
    send(&dx, WM_APP, 2);
    let message = panic_message(|| {
        dx.background_color();
    });
    assert_eq!(message, "コールバック2");
    assert_eq!(dx.background_color(), (0, 0, 0, 0));
}

#[test]
fn 関数の中で起きたpanicをその関数で再開する() {
    let _lock = common::lock();
    type Call = (u32, fn(&Dx));
    let calls: [Call; 3] = [
        (WM_SETTEXT, |dx| drop(dx.set_main_window_text("a"))),
        (WM_WINDOWPOSCHANGED, |dx| drop(dx.change_window_mode(false))),
        (WM_WINDOWPOSCHANGED, |dx| drop(dx.set_graph_mode(200, 150))),
    ];
    for (target, call) in calls {
        let dx = common::builder().init().unwrap();
        set_message_hook(&dx, move |message, _| {
            if message == target {
                panic!("処理中");
            }
        });
        assert_eq!(panic_message(|| call(&dx)), "処理中");
    }
}

#[test]
fn コールバックがpanicしてもライブラリの処理は行う() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_user_close_enable_flag(false)
        .init()
        .unwrap();
    set_message_hook(&dx, |message, _| {
        if message == WM_CLOSE {
            panic!("閉じる");
        }
    });
    common::post(&dx, WM_CLOSE, 0);
    let message = panic_message(|| drop(dx.process_message()));
    assert_eq!(message, "閉じる");
    // 既定の処理に渡ると、ウィンドウが破棄される。
    assert!(is_visible(&dx));
    assert!(dx.window_user_close_flag(false));
    assert_eq!(dx.process_message(), Ok(true));
}

#[test]
fn コールバックの中でdxを破棄できる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = dx.main_window_handle().unwrap();
    let holder = Rc::new(RefCell::new(None));
    let alive_in_callback = Rc::new(Cell::new(false));
    let (slot, alive) = (Rc::clone(&holder), Rc::clone(&alive_in_callback));
    set_message_hook(&dx, move |message, _| {
        if message == WM_APP {
            let dx: Option<Dx> = slot.borrow_mut().take();
            drop(dx);
            // ウィンドウプロシージャが使っている間は、中身が残る。
            alive.set(Dx::is_init());
        }
    });
    *holder.borrow_mut() = Some(dx);
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe { SendMessageW(hwnd, WM_APP, None, None) };
    assert!(alive_in_callback.get());
    assert!(!Dx::is_init());
}

#[test]
fn コールバックの破棄で起きたpanicもエラーにする() {
    struct PanicOnDrop;
    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("コールバックの破棄");
        }
    }

    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let guard = PanicOnDrop;
    set_message_hook(&dx, move |_, _| {
        let _ = &guard;
    });
    assert_eq!(
        dx.end(),
        Err(Error::CallbackPanicked {
            message: "コールバックの破棄".to_owned()
        })
    );
    assert!(!Dx::is_init());
}

#[test]
fn コールバックの中で大きさを変えると後の指定が残る() {
    let _lock = common::lock();
    let dx = Rc::new(common::builder().init().unwrap());
    let inner = Rc::downgrade(&dx);
    let called = Cell::new(false);
    set_message_hook(&dx, move |message, _| {
        if message == WM_WINDOWPOSCHANGED && !called.replace(true) {
            inner.upgrade().unwrap().set_graph_mode(200, 150).unwrap();
        }
    });
    assert_eq!(dx.set_graph_mode(400, 300), Ok(()));
    assert_eq!(common::client_size(&dx), (200, 150));
    let image = read_back_screen(&dx).unwrap();
    assert_eq!((image.width, image.height), (200, 150));
}

#[test]
fn 再開していないpanicは終了関数がエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = dx.main_window_handle().unwrap();
    panic_on_app_message(&dx);
    send(&dx, WM_APP, 3);
    assert_eq!(
        dx.end(),
        Err(Error::CallbackPanicked {
            message: "コールバック3".to_owned()
        })
    );
    assert!(!Dx::is_init());
    // SAFETY: ハンドルの有効性を調べるだけである。
    assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
}

#[test]
fn 破棄ではpanicを再開しない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    panic_on_app_message(&dx);
    send(&dx, WM_APP, 4);
    drop(dx);
    assert!(!Dx::is_init());
}

#[test]
fn 破棄で捨てたpanicを標準エラーに出力する() {
    const CHILD: &str = "DXRUST_TEST_REPORT_PANIC";
    if std::env::var_os(CHILD).is_some() {
        let dx = common::builder().init().unwrap();
        panic_on_app_message(&dx);
        send(&dx, WM_APP, 7);
        return;
    }
    let _lock = common::lock();
    let name = "破棄で捨てたpanicを標準エラーに出力する";
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let expected = "dxrust: コールバックのpanicが再開されないまま終了しました: コールバック7";
    assert!(stderr.contains(expected), "{stderr}");
}

#[test]
fn 巻き戻し中の破棄でも異常終了しない() {
    let _lock = common::lock();
    let message = panic_message(|| {
        let dx = common::builder().init().unwrap();
        panic_on_app_message(&dx);
        send(&dx, WM_APP, 5);
        panic!("外側");
    });
    assert_eq!(message, "外側");
    assert!(!Dx::is_init());
}

#[test]
fn 終了処理の途中で呼ばれたコールバックのpanicもエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    const WM_DESTROY: u32 = 2;
    set_message_hook(&dx, |message, _| {
        if message == WM_DESTROY {
            panic!("破棄中");
        }
    });
    assert_eq!(
        dx.end(),
        Err(Error::CallbackPanicked {
            message: "破棄中".to_owned()
        })
    );
    assert!(!Dx::is_init());
}

#[test]
fn コールバックの中からwin32を呼んでも再入できる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = dx.main_window_handle().unwrap();
    let depth = Rc::new(Cell::new(0));
    let seen = Rc::clone(&depth);
    set_message_hook(&dx, move |message, wparam| {
        if message == WM_APP {
            seen.set(seen.get() + 1);
            if wparam > 0 {
                // SAFETY: ポインターを含まないメッセージだけを送る。
                unsafe { SendMessageW(hwnd, WM_APP, Some(WPARAM(wparam - 1)), None) };
            }
        }
    });
    common::post(&dx, WM_APP, 3);
    assert_eq!(dx.process_message(), Ok(true));
    assert_eq!(depth.get(), 4);
    // `SetWindowPos`などが送るメッセージも、コールバックに届く。
    assert_eq!(dx.set_graph_mode(200, 150), Ok(()));
    assert_eq!(dx.change_window_mode(false), Ok(()));
    assert_eq!(dx.screen_flip(), Ok(()));
}
