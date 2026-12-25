//! メッセージのフック、コールバック、ドラッグ&ドロップ、二重起動の試験。

#![cfg(windows)]

mod common;

use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    rc::{Rc, Weak},
};

use common::window::{ColorWindow, drop_files, handle, redraw, send, style, window_rect};
use dxrust::{
    Dx,
    DxBuilder,
    Error,
    Rect,
    ShapeStyle,
    SystemError,
    WindowError,
    WindowStyleMode,
    testing::presentation,
    windows::{
        Win32::{
            Foundation::{GlobalFree, HWND, LPARAM, LRESULT, WPARAM},
            System::Shutdown::ShutdownBlockReasonQuery,
            UI::{
                Input::KeyboardAndMouse::{GetFocus, SetFocus},
                WindowsAndMessaging::{
                    CreateWindowExW,
                    IsIconic,
                    IsWindowVisible,
                    PostMessageW,
                    SC_MAXIMIZE,
                    SC_RESTORE,
                    WINDOW_EX_STYLE,
                    WM_APP,
                    WM_CLOSE,
                    WM_DESTROY,
                    WM_DESTROYCLIPBOARD,
                    WM_ENDSESSION,
                    WM_KEYDOWN,
                    WM_NCDESTROY,
                    WM_PAINT,
                    WM_SYSCHAR,
                    WM_SYSCOMMAND,
                    WM_WINDOWPOSCHANGED,
                    WS_CHILD,
                    WS_EX_ACCEPTFILES,
                    WS_MAXIMIZEBOX,
                    WS_POPUP,
                    WS_TABSTOP,
                    WS_VISIBLE,
                },
            },
        },
        core::{PWSTR, w},
    },
};

fn is_visible(hwnd: HWND) -> bool {
    // SAFETY: 表示状態を調べるだけである。
    unsafe { IsWindowVisible(hwnd) }.as_bool()
}

fn is_minimized(hwnd: HWND) -> bool {
    // SAFETY: 状態を調べるだけである。
    unsafe { IsIconic(hwnd) }.as_bool()
}

/// `f`のpanicの内容を返す。
#[track_caller]
fn panic_message(f: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(f)).expect_err("panicしなかった");
    payload.downcast_ref::<&str>().unwrap().to_string()
}

/// 呼ばれた回数を数える関数を作る。
fn counter() -> (Rc<Cell<u32>>, impl Fn() + 'static) {
    let count = Rc::new(Cell::new(0));
    let shared = Rc::clone(&count);
    (count, move || shared.set(shared.get() + 1))
}

#[test]
fn フックがメッセージを先に受け取って結果を決める() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = handle(&dx);
    let received = Rc::new(RefCell::new(Vec::new()));
    let list = Rc::clone(&received);
    dx.set_hook_win_proc(move |window, message, wparam, lparam| {
        if message == WM_APP {
            list.borrow_mut().push((window, wparam.0, lparam.0));
            return (wparam.0 == 1).then_some(LRESULT(77));
        }
        // ライブラリに渡さなければ、閉じる操作も働かない。
        (message == WM_CLOSE).then_some(LRESULT(0))
    });
    assert_eq!(send(hwnd, WM_APP, 1, -5), 77);
    assert_eq!(send(hwnd, WM_APP, 2, 6), 0);
    assert_eq!(*received.borrow(), [(hwnd, 1, -5), (hwnd, 2, 6)]);
    common::post(&dx, WM_CLOSE, 0);
    assert_eq!(dx.process_message(), Ok(true));

    dx.clear_hook_win_proc();
    assert_eq!(send(hwnd, WM_APP, 1, 0), 0);
    assert_eq!(received.borrow().len(), 2);
    assert_eq!(Rc::strong_count(&received), 1, "前の関数が残っている");
    common::post(&dx, WM_CLOSE, 0);
    assert_eq!(dx.process_message(), Ok(false));
}

#[test]
fn フックの中でフックを替えて別の関数も使える() {
    let _lock = common::lock();
    let dx = Rc::new(common::builder().init().unwrap());
    let hwnd = handle(&dx);
    let weak: Weak<Dx> = Rc::downgrade(&dx);
    dx.set_hook_win_proc(move |_, message, _, _| {
        if message != WM_APP {
            return None;
        }
        let dx = weak.upgrade().unwrap();
        dx.set_window_position(11, 22).unwrap();
        dx.set_hook_win_proc(|_, message, _, _| (message == WM_APP).then_some(LRESULT(2)));
        Some(LRESULT(1))
    });
    assert_eq!(send(hwnd, WM_APP, 0, 0), 1);
    assert_eq!(window_rect(hwnd).left, 11);
    assert_eq!(send(hwnd, WM_APP, 0, 0), 2);
}

#[test]
fn フックは破棄の処理を止められず終了処理では呼ばれない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = handle(&dx);
    let messages = Rc::new(RefCell::new(Vec::new()));
    let list = Rc::clone(&messages);
    dx.set_hook_win_proc(move |_, message, _, _| {
        list.borrow_mut().push(message);
        Some(LRESULT(0))
    });
    // SAFETY: このスレッドが作ったウィンドウである。
    unsafe { dxrust::windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd) }.unwrap();
    assert!(messages.borrow().contains(&WM_DESTROY));
    assert!(messages.borrow().contains(&WM_NCDESTROY));
    assert_eq!(dx.window_size(), Err(WindowError::Destroyed.into()));
    assert_eq!(dx.process_message(), Ok(false));
    dx.end().unwrap();

    let dx = common::builder().init().unwrap();
    let (count, add) = counter();
    dx.set_hook_win_proc(move |_, _, _, _| {
        add();
        None
    });
    count.set(0);
    dx.end().unwrap();
    assert_eq!(count.get(), 0);
}

#[test]
fn コールバックのpanicを呼び出し元で再開する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = handle(&dx);
    dx.set_hook_win_proc(|_, message, _, _| {
        if message == WM_APP {
            panic!("フック");
        }
        None
    });
    // `SendMessageW`を越えて巻き戻らない。
    assert_eq!(send(hwnd, WM_APP, 0, 0), 0);
    assert_eq!(panic_message(|| dx.clear_hook_win_proc()), "フック");
    dx.clear_hook_win_proc();

    dx.set_shutdown_callback_function(|| panic!("終了"), "")
        .unwrap();
    send(hwnd, WM_ENDSESSION, 1, 0);
    assert_eq!(panic_message(|| drop(dx.process_message())), "終了");
    assert_eq!(dx.process_message(), Ok(true));

    dx.set_use_async_change_window_mode_function(|| panic!("切り替え"))
        .unwrap();
    send(hwnd, WM_SYSCHAR, 0x0D, 0);
    assert_eq!(panic_message(|| drop(dx.process_message())), "切り替え");
    assert!(!dx.window_mode_flag());
    // 次の呼び出しで、もう一度切り替えない。
    assert_eq!(dx.process_message(), Ok(true));
    assert!(!dx.window_mode_flag());
}

#[test]
fn 最大化とaltと改行で画面モードを切り替える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = handle(&dx);
    let has_box = || style(hwnd) & WS_MAXIMIZEBOX.0 != 0;
    let rect = window_rect(hwnd);
    let client = dx.window_size();
    assert!(!has_box());
    // 設定するまでは切り替えない。
    send(hwnd, WM_SYSCHAR, 0x0D, 0);
    dx.process_message().unwrap();
    assert!(dx.window_mode_flag());

    let (count, add) = counter();
    dx.set_use_async_change_window_mode_function(add).unwrap();
    assert!(has_box());
    assert_eq!(dx.window_size(), client);
    assert_eq!(
        (window_rect(hwnd).left, window_rect(hwnd).top),
        (rect.left, rect.top)
    );

    send(hwnd, WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
    // 次の`process_message`で切り替える。
    assert!(dx.window_mode_flag());
    assert_eq!(count.get(), 0);
    dx.process_message().unwrap();
    assert!(!dx.window_mode_flag());
    assert_eq!(count.get(), 1);

    // フルスクリーンから戻る。押し続けて繰り返し届いたものと、ほかの文字では切り替えない。
    send(hwnd, WM_SYSCHAR, 0x0D, 1 << 30);
    send(hwnd, WM_SYSCHAR, 'a' as usize, 0);
    dx.process_message().unwrap();
    assert!(!dx.window_mode_flag());
    send(hwnd, WM_SYSCHAR, 0x0D, 1 << 29);
    dx.process_message().unwrap();
    assert!(dx.window_mode_flag());
    assert_eq!(count.get(), 2);
    assert!(has_box());
    assert_eq!(dx.window_size(), client);
    dx.process_message().unwrap();
    assert_eq!(count.get(), 2);

    // 解除すると、記録した操作も忘れる。
    send(hwnd, WM_SYSCHAR, 0x0D, 0);
    dx.clear_use_async_change_window_mode_function().unwrap();
    assert!(!has_box());
    dx.set_use_async_change_window_mode_function(|| {}).unwrap();
    dx.process_message().unwrap();
    assert!(dx.window_mode_flag());
}

#[test]
fn 最大化を保つ様式では最大化で画面モードを切り替えない() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_style_mode(WindowStyleMode::StartMaximized)
        .init()
        .unwrap();
    let (count, add) = counter();
    dx.set_use_async_change_window_mode_function(add).unwrap();
    for command in [SC_RESTORE, SC_MAXIMIZE] {
        send(handle(&dx), WM_SYSCOMMAND, command as usize, 0);
        dx.process_message().unwrap();
    }
    assert!(dx.window_mode_flag());
    assert_eq!(count.get(), 0);
}

#[test]
fn シャットダウンの前に関数を呼ぶ() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = handle(&dx);
    send(hwnd, WM_ENDSESSION, 1, 0);
    let count = Rc::new(Cell::new(0));
    for message in ["", "保存しています"] {
        let add = {
            let count = Rc::clone(&count);
            move || count.set(count.get() + 1)
        };
        count.set(0);
        dx.set_shutdown_callback_function(add, message).unwrap();
        // 取り消された。
        send(hwnd, WM_ENDSESSION, 0, 0);
        assert_eq!(count.get(), 0);
        send(hwnd, WM_ENDSESSION, 1, 0);
        assert_eq!(count.get(), 1);
    }

    // 失敗したら、前の関数が残る。
    let result = dx.set_shutdown_callback_function(|| panic!("呼ばれない"), "a\0b");
    assert!(matches!(result, Err(Error::Core(_))));
    send(hwnd, WM_ENDSESSION, 1, 0);
    assert_eq!(count.get(), 2);

    dx.clear_shutdown_callback_function();
    send(hwnd, WM_ENDSESSION, 1, 0);
    assert_eq!(count.get(), 2);
    assert_eq!(Rc::strong_count(&count), 1, "前の関数が残っている");
}

/// 終了を待たせる理由として表示している文字列。
fn shutdown_reason(hwnd: HWND) -> Option<String> {
    let mut text = [0; 64];
    let mut length = text.len() as u32;
    // SAFETY: `text`は書き込み可能で、`length`はその大きさである。
    unsafe { ShutdownBlockReasonQuery(hwnd, Some(PWSTR(text.as_mut_ptr())), &mut length) }.ok()?;
    let end = text.iter().position(|unit| *unit == 0).unwrap();
    Some(String::from_utf16(&text[..end]).unwrap())
}

#[test]
fn シャットダウンを待たせる間に文字列を表示する() {
    // Wineには`ShutdownBlockReasonQuery`がないため、この試験は動かない。
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = handle(&dx);
    assert_eq!(shutdown_reason(hwnd), None);
    for (message, expected) in [("", "Wait..."), ("保存しています", "保存しています")]
    {
        let shown = Rc::new(RefCell::new(None));
        let record = Rc::clone(&shown);
        let callback = move || *record.borrow_mut() = shutdown_reason(hwnd);
        dx.set_shutdown_callback_function(callback, message)
            .unwrap();
        send(hwnd, WM_ENDSESSION, 1, 0);
        assert_eq!(shown.take().as_deref(), Some(expected));
        assert_eq!(shutdown_reason(hwnd), None);
    }
}

#[test]
fn 描き直しの通知の結果をフックが決めても繰り返し届かない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    dx.process_message().unwrap();
    dx.paint_message_flag();
    let (count, add) = counter();
    let shown = presentation(&dx).unwrap().present_count;
    dx.set_hook_win_proc(move |_, message, _, _| {
        (message == WM_PAINT).then(|| {
            add();
            LRESULT(0)
        })
    });
    redraw(handle(&dx));
    // 描き終えたことになっていなければ、ここから戻らない。
    dx.process_message().unwrap();
    assert_eq!(count.get(), 1);
    assert_eq!(presentation(&dx).unwrap().present_count, shown);
    assert!(!dx.paint_message_flag());
}

#[test]
fn 終了が決まった後は画面モードを切り替えない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let (count, add) = counter();
    dx.set_use_async_change_window_mode_function(add).unwrap();
    common::post(&dx, WM_CLOSE, 0);
    common::post(&dx, WM_SYSCHAR, 0x0D);
    assert_eq!(dx.process_message(), Ok(false));
    assert_eq!(dx.process_message(), Ok(false));
    assert!(dx.window_mode_flag());
    assert_eq!(count.get(), 0);
}

#[test]
fn ダイアログボックスのキー操作を処理する() {
    const VK_TAB: usize = 0x09;

    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dialog = ColorWindow::with_style(
        Rect::new(0, 0, 100, 100),
        [0, 0, 0, 255],
        WS_POPUP | WS_VISIBLE,
        None,
    );
    let buttons = [0, 1].map(|index| {
        // SAFETY: OSが用意しているクラスのウィンドウを作るだけである。
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                w!("ボタン"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                0,
                index * 40,
                50,
                30,
                Some(dialog.0),
                None,
                None,
                None,
            )
        }
        .unwrap()
    });
    let press_tab = || {
        // SAFETY: このスレッドのウィンドウに、キー操作のメッセージを送るだけである。
        unsafe {
            let _ = SetFocus(Some(buttons[0]));
            PostMessageW(Some(buttons[0]), WM_KEYDOWN, WPARAM(VK_TAB), LPARAM(1)).unwrap();
        }
        dx.process_message().unwrap();
        // SAFETY: 引数はない。
        unsafe { GetFocus() }
    };
    assert_eq!(press_tab(), buttons[0]);
    dx.set_dialog_box_handle(Some(dialog.0));
    assert_eq!(press_tab(), buttons[1]);
    dx.set_dialog_box_handle(None);
    assert_eq!(press_tab(), buttons[0]);

    // 破棄されたダイアログボックスを設定したままでも、ほかのメッセージを処理する。
    dx.set_dialog_box_handle(Some(dialog.0));
    drop(dialog);
    common::post(&dx, WM_CLOSE, 0);
    assert_eq!(dx.process_message(), Ok(false));
}

#[test]
fn 同じスレッドのほかのウィンドウのメッセージも処理する() {
    // `AddMessageTakeOverWindow`がなくても、ほかのウィンドウのメッセージが溜まらない。
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let other = ColorWindow::new(Rect::new(0, 0, 10, 10), [0, 0, 0, 255]);
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe { PostMessageW(Some(other.0), WM_APP, WPARAM(5), LPARAM(0)) }.unwrap();
    dx.process_message().unwrap();
    assert_eq!(other.take_messages(WM_APP), [5]);
}

#[test]
fn 描き直しの通知を記録して画面を表示し直す() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = handle(&dx);
    let count = || presentation(&dx).unwrap().present_count;
    dx.process_message().unwrap();
    dx.screen_flip().unwrap();
    dx.paint_message_flag();
    assert!(!dx.paint_message_flag());

    let shown = count();
    redraw(hwnd);
    assert_eq!(count(), shown + 1);
    assert!(dx.paint_message_flag());
    assert!(!dx.paint_message_flag());
    // 描き直しが終わったことを、OSに伝えている。
    dx.process_message().unwrap();
    assert_eq!(count(), shown + 1);

    dx.set_use_dx_lib_wm_paint_process(false);
    redraw(hwnd);
    assert_eq!(count(), shown + 1);
    assert!(dx.paint_message_flag());
    dx.set_use_dx_lib_wm_paint_process(true);
    redraw(hwnd);
    assert_eq!(count(), shown + 2);
}

#[test]
fn 表示し直しても描画の回数とフレーム数を変えない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let red = dxrust::get_color(255, 0, 0);
    dx.draw_box(Rect::new(0, 0, 10, 10), red, ShapeStyle::Fill)
        .unwrap();
    dx.screen_flip().unwrap();
    let calls = dx.draw_call_count();
    assert!(calls > 0);
    redraw(handle(&dx));
    assert_eq!(dx.draw_call_count(), calls);
    assert_eq!(dx.fps(), None);
}

fn accepts_files(hwnd: HWND) -> bool {
    common::window::ex_style(hwnd) & WS_EX_ACCEPTFILES.0 != 0
}

#[test]
fn ドロップされたファイルを古い順に取り出す() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let hwnd = handle(&dx);
    assert!(!accepts_files(hwnd));
    assert_eq!((dx.drag_file_num(), dx.drag_file_path()), (0, None));
    // 受け付けない間は、送られても保管しない。
    let ignored = drop_files(hwnd, &[r"C:\x".as_ref()]);
    assert_eq!(dx.drag_file_num(), 0);
    // SAFETY: 受け取られなかったメモリを、1回だけ解放する。
    let _ = unsafe { GlobalFree(Some(ignored)) };
    dx.set_drag_file_valid_flag(true).unwrap();
    assert!(accepts_files(hwnd));

    // 260文字を超えるパスと、日本語や絵文字を含むパス。
    let long = format!(r"C:\{}\終わり😀.txt", "長い".repeat(200));
    let [a, b, c] = [r"C:\あ.txt", &long, r"D:\c"].map(PathBuf::from);
    drop_files(hwnd, &[&a, &b]);
    assert_eq!(dx.drag_file_num(), 2);
    drop_files(hwnd, &[&c]);
    assert_eq!(dx.drag_file_num(), 3);
    assert_eq!(dx.drag_file_path(), Some(a.clone()));
    assert_eq!(dx.drag_file_num(), 2);
    // 受け付けなくしても、保管したものは残る。
    dx.set_drag_file_valid_flag(false).unwrap();
    assert!(!accepts_files(hwnd));
    assert_eq!(dx.drag_file_path(), Some(b));
    assert_eq!(dx.drag_file_path(), Some(c));
    assert_eq!((dx.drag_file_num(), dx.drag_file_path()), (0, None));

    dx.set_drag_file_valid_flag(true).unwrap();
    drop_files(hwnd, &[&a]);
    dx.drag_file_info_clear();
    assert_eq!((dx.drag_file_num(), dx.drag_file_path()), (0, None));
}

#[test]
fn 初期化のときからドロップを受け付ける() {
    let _lock = common::lock();
    let dx = common::builder().drag_file_valid_flag(true).init().unwrap();
    assert!(accepts_files(handle(&dx)));
    // 様式を変えても、受け付けたままにする。
    dx.set_window_style_mode(WindowStyleMode::ToolWindow)
        .unwrap();
    dx.change_window_mode(false).unwrap();
    assert!(accepts_files(handle(&dx)));
    drop(dx);
    let dx = common::builder().not_win(true).init().unwrap();
    assert_eq!(
        dx.set_drag_file_valid_flag(true),
        Err(WindowError::Disabled.into())
    );
}

const CHILD: &str = "DXRUST_TEST_DOUBLE_START";

#[test]
fn 二重起動をエラーにする() {
    // 親のプロセスから、`Dx`の有無と、クラス名を変えて呼ばれる。
    let builder = || common::builder().main_window_class_name("dxrust二重起動の試験");
    if let Some(expected) = std::env::var_os(CHILD) {
        let started = expected == "started";
        assert_eq!(builder().check_double_start(), Ok(started));
        if started {
            assert!(matches!(
                builder().init(),
                Err(Error::Window(WindowError::DoubleStart))
            ));
            assert!(!Dx::is_init());
            // 許すか、ウィンドウを使わなければ、起動できる。
            builder().not_win(true).init().unwrap();
            // クラス名が違えば、別のアプリとして扱う。
            let other = common::builder().main_window_class_name("別のクラス");
            assert_eq!(other.check_double_start(), Ok(false));
            other.init().unwrap();
            builder().double_start_valid_flag(true).init().unwrap();
        } else {
            builder().init().unwrap();
        }
        return;
    }
    let _lock = common::lock();
    let run_child = |expected: &str| {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "二重起動をエラーにする", "--nocapture"])
            .env(CHILD, expected)
            .output()
            .unwrap();
        let text =
            String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{text}");
        assert!(text.contains("1 passed"), "{text}");
    };
    assert_eq!(builder().check_double_start(), Ok(false));
    run_child("none");
    let dx = builder().init().unwrap();
    assert_eq!(builder().check_double_start(), Ok(true));
    run_child("started");
    drop(dx);
    assert_eq!(builder().check_double_start(), Ok(false));

    assert!(matches!(
        common::builder()
            .main_window_class_name("a\0b")
            .check_double_start(),
        Err(Error::Core(_))
    ));
}

#[test]
fn ほかのアプリの同じ名前のクラスは二重起動に数えない() {
    // Windowsのデスクトップなど、別の実行ファイルのウィンドウがあるクラス。
    let _lock = common::lock();
    let window = ColorWindow::new(Rect::new(0, 0, 10, 10), [0, 0, 0, 255]);
    let builder = |name: &str| common::builder().main_window_class_name(name);
    assert_eq!(builder("dxrustの試験の色").check_double_start(), Ok(true));
    drop(window);
    assert_eq!(builder("dxrustの試験の色").check_double_start(), Ok(false));
    for name in ["#32769", "Shell_TrayWnd", "Progman"] {
        assert_eq!(builder(name).check_double_start(), Ok(false), "{name}");
    }
}

/// 最初に`message`が届いたときに、`action`を実行するフックを設定する。
fn once(dx: &Rc<Dx>, message: u32, action: impl Fn(&Dx) + 'static) -> Rc<Cell<bool>> {
    let done = Rc::new(Cell::new(false));
    let (weak, flag) = (Rc::downgrade(dx), Rc::clone(&done));
    dx.set_hook_win_proc(move |_, id, _, _| {
        if id == message && !flag.replace(true) {
            action(&weak.upgrade().unwrap());
        }
        None
    });
    done
}

#[test]
fn 操作の途中で隠したウィンドウを隠したままにする() {
    let _lock = common::lock();
    /// 操作の名前、開始するときの設定、操作。
    type Operation = (&'static str, fn(DxBuilder) -> DxBuilder, fn(&Dx));
    let operations: [Operation; 5] = [
        (
            "最小化",
            |builder| builder,
            |dx| {
                dx.set_window_minimize_flag(true).unwrap();
            },
        ),
        (
            "元に戻す",
            |builder| builder.window_minimize_flag(true),
            |dx| {
                dx.set_window_minimize_flag(false).unwrap();
            },
        ),
        (
            "配置",
            |builder| builder,
            |dx| {
                dx.set_window_size(200, 100).unwrap();
            },
        ),
        (
            "様式",
            |builder| builder,
            |dx| {
                dx.set_window_style_mode(WindowStyleMode::StartMaximized)
                    .unwrap();
            },
        ),
        (
            "画面モード",
            |builder| builder,
            |dx| {
                dx.change_window_mode(false).unwrap();
            },
        ),
    ];
    for (name, configure, operate) in operations {
        let dx = Rc::new(configure(common::builder()).init().unwrap());
        let done = once(&dx, WM_WINDOWPOSCHANGED, |dx| {
            dx.set_window_visible_flag(false).unwrap();
        });
        operate(&dx);
        assert!(done.get(), "{name}: メッセージが届かない");
        assert!(!is_visible(handle(&dx)), "{name}");
        dx.process_message().unwrap();
        assert!(!is_visible(handle(&dx)), "{name}");
        dx.clear_hook_win_proc();
        dx.set_window_visible_flag(true).unwrap();
        assert!(is_visible(handle(&dx)), "{name}");
        assert_eq!(is_minimized(handle(&dx)), name == "最小化", "{name}");
    }
}

#[test]
fn クリップボードの処理の途中の呼び出しをエラーにする() {
    let _lock = common::lock();
    let dx = Rc::new(common::builder().init().unwrap());
    dx.set_clipboard_text("前").unwrap();
    // 前の内容を格納したウィンドウに、内容を消す途中で届く。
    let results = Rc::new(RefCell::new(Vec::new()));
    let list = Rc::clone(&results);
    let done = once(&dx, WM_DESTROYCLIPBOARD, move |dx| {
        let mut list = list.borrow_mut();
        list.push(dx.set_clipboard_text("途中").err());
        list.push(dx.clipboard_text().err());
    });
    dx.set_clipboard_text("後").unwrap();
    assert!(done.get());
    let error = Some(Error::System(SystemError::ClipboardInUse));
    assert_eq!(*results.borrow(), [error.clone(), error]);
    assert_eq!(dx.clipboard_text(), Ok(Some("後".into())));
}
