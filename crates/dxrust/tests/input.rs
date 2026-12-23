//! キーボード、マウス、タッチの試験。
//!
//! キーとボタンの状態は、`SetKeyboardState`か`SendInput`で作る。カーソルの状態は、Win32から読み戻す。

#![cfg(windows)]

mod common;

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use dxrust::{
    CheckInput,
    DirectInputMouseMode,
    Dx,
    Error,
    HitInput,
    HitKeyCounts,
    InputError,
    KeyInput,
    MouseButton,
    MouseInputLog,
    MouseInputLog2,
    MouseLogType,
    Rect,
    TouchInputData,
    TouchInputPoint,
    WindowError,
    testing::{record_touch, set_message_hook},
    windows::{
        Win32::{
            Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
            Graphics::Gdi::ClientToScreen,
            UI::{
                Input::{
                    KeyboardAndMouse::{
                        INPUT,
                        INPUT_0,
                        INPUT_KEYBOARD,
                        INPUT_MOUSE,
                        KEYBD_EVENT_FLAGS,
                        KEYBDINPUT,
                        KEYEVENTF_EXTENDEDKEY,
                        KEYEVENTF_KEYUP,
                        MOUSE_EVENT_FLAGS,
                        MOUSEEVENTF_LEFTDOWN,
                        MOUSEEVENTF_LEFTUP,
                        MOUSEEVENTF_WHEEL,
                        MOUSEINPUT,
                        SendInput,
                        SetKeyboardState,
                        VIRTUAL_KEY,
                        VK_CAPITAL,
                        VK_LBUTTON,
                        VK_LCONTROL,
                        VK_LEFT,
                        VK_MBUTTON,
                        VK_OEM_COPY,
                        VK_OEM_ENLW,
                        VK_RBUTTON,
                        VK_RCONTROL,
                        VK_RETURN,
                        VK_RSHIFT,
                        VK_X,
                        VK_XBUTTON1,
                        VK_XBUTTON2,
                        VK_Z,
                    },
                    Pointer::{
                        InitializeTouchInjection,
                        InjectTouchInput,
                        POINTER_FLAG_DOWN,
                        POINTER_FLAG_INCONTACT,
                        POINTER_FLAG_INRANGE,
                        POINTER_FLAG_UP,
                        POINTER_FLAG_UPDATE,
                        POINTER_FLAGS,
                        POINTER_INFO,
                        POINTER_TOUCH_INFO,
                        TOUCH_FEEDBACK_NONE,
                    },
                    Touch::{
                        IsTouchWindow,
                        TOUCHEVENTF_DOWN,
                        TOUCHEVENTF_FLAGS,
                        TOUCHEVENTF_MOVE,
                        TOUCHEVENTF_UP,
                        TOUCHINPUT,
                    },
                },
                WindowsAndMessaging::{
                    ClipCursor,
                    CreateWindowExW,
                    DestroyWindow,
                    GetClientRect,
                    GetClipCursor,
                    GetCursor,
                    GetCursorPos,
                    GetForegroundWindow,
                    HTBOTTOMRIGHT,
                    HTCLIENT,
                    PT_TOUCH,
                    PostMessageW,
                    SendMessageW,
                    SetCursorPos,
                    SetForegroundWindow,
                    TOUCH_MASK_CONTACTAREA,
                    WINDOW_EX_STYLE,
                    WM_ACTIVATE,
                    WM_APP,
                    WM_CLOSE,
                    WM_LBUTTONDOWN,
                    WM_LBUTTONUP,
                    WM_MBUTTONDOWN,
                    WM_MBUTTONUP,
                    WM_MOUSEHWHEEL,
                    WM_MOUSEWHEEL,
                    WM_RBUTTONDOWN,
                    WM_RBUTTONUP,
                    WM_SETCURSOR,
                    WS_POPUP,
                    WS_VISIBLE,
                },
            },
        },
        core::w,
    },
};

fn hwnd(dx: &Dx) -> HWND {
    dx.main_window_handle().unwrap()
}

/// クライアント領域を画面座標で返す。
fn client_rect(dx: &Dx) -> Rect {
    let mut rect = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: `rect`と`origin`は書き込み可能である。
    unsafe {
        GetClientRect(hwnd(dx), &mut rect).unwrap();
        ClientToScreen(hwnd(dx), &mut origin).unwrap();
    }
    Rect::new(
        origin.x,
        origin.y,
        origin.x + rect.right,
        origin.y + rect.bottom,
    )
}

/// ウィンドウにメッセージを送り、結果を返す。
fn send(dx: &Dx, message: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe {
        SendMessageW(
            hwnd(dx),
            message,
            Some(WPARAM(wparam)),
            Some(LPARAM(lparam)),
        )
    }
    .0
}

/// マウスのメッセージを送る。
fn click(dx: &Dx, message: u32, x: i16, y: i16) {
    send(
        dx,
        message,
        0,
        (u32::from(y as u16) << 16 | u32::from(x as u16)) as isize,
    );
}

/// 回転量を`WM_MOUSEWHEEL`か`WM_MOUSEHWHEEL`で送る。下位のボタンの状態は無視される。
fn rotate(dx: &Dx, message: u32, delta: i16) {
    send(dx, message, (delta as u16 as usize) << 16 | 0x13, 0);
}

/// このスレッドで、`keys`だけを押した状態にする。
fn press_keys(keys: &[VIRTUAL_KEY]) {
    let mut state = [0; 256];
    for key in keys {
        state[usize::from(key.0)] = 0x80;
    }
    // SAFETY: このスレッドの状態を変えるだけで、前提条件はない。
    unsafe { SetKeyboardState(&state) }.unwrap();
}

/// このスレッドのキーとボタンの状態。破棄すると、すべて離す。
struct Keyboard;

impl Keyboard {
    fn new(keys: &[VIRTUAL_KEY]) -> Self {
        press_keys(keys);
        Self
    }

    /// `keys`だけを押した状態にする。
    fn set(&self, keys: &[VIRTUAL_KEY]) {
        press_keys(keys);
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        // SAFETY: このスレッドの状態を変えるだけで、前提条件はない。
        let _ = unsafe { SetKeyboardState(&[0; 256]) };
    }
}

fn process(dx: &Dx) {
    assert!(dx.process_message().unwrap());
}

/// アクティブな状態の`Dx`を返す。
fn active() -> Dx {
    let dx = common::builder().init().unwrap();
    process(&dx);
    send(&dx, WM_ACTIVATE, 1, 0);
    dx
}

/// `condition`が成り立つまで、メッセージを処理する。
#[track_caller]
fn wait_until(dx: &Dx, what: &str, mut condition: impl FnMut(&Dx) -> bool) {
    let limit = Instant::now() + Duration::from_secs(10);
    loop {
        process(dx);
        if condition(dx) {
            return;
        }
        assert!(Instant::now() < limit, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 右Shiftキー。拡張キーとして送らないと、OSは左Shiftキーとして扱う。
const RIGHT_SHIFT: (VIRTUAL_KEY, u16) = (VK_RSHIFT, 0x36);

/// 拡張キーではないキーを押すことを表す。
const NONE: KEYBD_EVENT_FLAGS = KEYBD_EVENT_FLAGS(0);

fn send_input(input: INPUT) {
    // SAFETY: `input`は有効で、大きさも正しい。
    assert_eq!(unsafe { SendInput(&[input], size_of::<INPUT>() as i32) }, 1);
}

/// 実際のキーの操作を、仮想キーコードとスキャンコードの組で送る。
fn send_key((key, scan): (VIRTUAL_KEY, u16), flags: KEYBD_EVENT_FLAGS) {
    send_input(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    });
}

fn send_mouse(flags: MOUSE_EVENT_FLAGS, data: i32) {
    send_input(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: data as u32,
                dwFlags: flags,
                ..Default::default()
            },
        },
    });
}

/// ウィンドウを前面に出す。
fn bring_to_front(dx: &Dx) {
    foreground(hwnd(dx));
    // フォーカスが移ってから、入力を送れるようにする。
    process(dx);
}

fn foreground(window: HWND) {
    // 直前の試験のウィンドウが閉じると、OSは、遅れてほかのアプリを前面に出すことがある(CIでは20〜40ミリ秒後)。
    // 送った入力を横取りされないように、前面のまま落ち着くまで待つ。
    let limit = Instant::now() + Duration::from_secs(5);
    let mut since = None;
    loop {
        // SAFETY: 前面のウィンドウを調べ、このスレッドのウィンドウを前面に出すだけである。
        unsafe {
            if GetForegroundWindow() != window {
                since = None;
                // OSは、最後に入力を送ったプロセスに、前面のウィンドウの変更を許す。
                send_mouse(MOUSE_EVENT_FLAGS(0), 0);
                let _ = SetForegroundWindow(window);
                assert_eq!(GetForegroundWindow(), window);
            }
        }
        if since.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(100) {
            return;
        }
        assert!(
            Instant::now() < limit,
            "前面に出したウィンドウが落ち着かない"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn cursor() -> (i32, i32) {
    let mut point = POINT::default();
    // SAFETY: `point`は書き込み可能である。
    unsafe { GetCursorPos(&mut point) }.unwrap();
    (point.x, point.y)
}

/// カーソルを動かす`operation`を行い、落ち着いた位置を返す。
///
/// ウィンドウがあると、Windowsは、動かした直後のカーソルを直前の位置に戻すことがある。`dxrust`を使わない
/// ウィンドウでも起きる。戻された位置を結果としないように、同じ位置が2回続くまで繰り返す。
#[track_caller]
fn settle_cursor(operation: impl Fn()) -> (i32, i32) {
    let mut last = None;
    for _ in 0..10 {
        operation();
        // 戻されるのは、動かしてから0.1ミリ秒ほどの間である。
        std::thread::sleep(Duration::from_millis(1));
        let now = cursor();
        if last == Some(now) {
            return now;
        }
        last = Some(now);
    }
    panic!("カーソルの位置が定まらない: {last:?}");
}

#[track_caller]
fn move_cursor(x: i32, y: i32) {
    // SAFETY: カーソルを動かすだけで、前提条件はない。
    let position = settle_cursor(|| unsafe { SetCursorPos(x, y) }.unwrap());
    assert_eq!(position, (x, y));
}

fn clip() -> Rect {
    let mut rect = RECT::default();
    // SAFETY: `rect`は書き込み可能である。
    unsafe { GetClipCursor(&mut rect) }.unwrap();
    Rect::new(rect.left, rect.top, rect.right, rect.bottom)
}

#[track_caller]
fn assert_disabled<T: std::fmt::Debug>(result: Result<T, Error>) {
    assert!(
        matches!(result, Err(Error::Input(InputError::Disabled))),
        "{result:?}"
    );
}

#[track_caller]
fn assert_window_disabled<T: std::fmt::Debug>(result: Result<T, Error>) {
    assert!(
        matches!(result, Err(Error::Window(WindowError::Disabled))),
        "{result:?}"
    );
}

// ---- キーボード ----

#[test]
fn キーの状態はメッセージを処理したときに変わる() {
    let _lock = common::lock();
    let dx = active();
    let keyboard = Keyboard::new(&[]);
    process(&dx);
    assert!(dx.hit_key_state_all().unwrap().is_empty());

    keyboard.set(&[VK_Z, VK_RETURN]);
    assert!(!dx.check_hit_key(KeyInput::Z).unwrap());
    process(&dx);
    assert!(dx.check_hit_key(KeyInput::Z).unwrap());
    assert!(!dx.check_hit_key(KeyInput::X).unwrap());
    // 標準の機能では、2つのEnterキーを区別できない。
    let expected = [KeyInput::Return, KeyInput::Z, KeyInput::NumPadEnter];
    assert!(dx.hit_key_state_all().unwrap().iter().eq(expected));

    keyboard.set(&[VK_X]);
    process(&dx);
    assert!(dx.hit_key_state_all().unwrap().iter().eq([KeyInput::X]));
}

#[test]
fn 非アクティブの間はすべて離されているものとする() {
    let _lock = common::lock();
    let dx = active();
    let _keyboard = Keyboard::new(&[VK_Z, VK_LBUTTON]);
    process(&dx);
    assert!(dx.check_hit_key(KeyInput::Z).unwrap());
    assert!(dx.mouse_input().unwrap().is_pressed(MouseButton::Left));

    send(&dx, WM_ACTIVATE, 0, 0);
    process(&dx);
    assert!(dx.hit_key_state_all().unwrap().is_empty());
    assert!(dx.mouse_input().unwrap().is_empty());

    send(&dx, WM_ACTIVATE, 1, 0);
    process(&dx);
    assert!(dx.check_hit_key(KeyInput::Z).unwrap());
    assert!(dx.mouse_input().unwrap().is_pressed(MouseButton::Left));
}

#[test]
fn 押しているフレーム数を数える() {
    let _lock = common::lock();
    let dx = active();
    let keyboard = Keyboard::new(&[VK_Z]);
    let mut counts = HitKeyCounts::new();
    let mut update = || {
        process(&dx);
        dx.hit_key_state_all_ex(&mut counts).unwrap();
        (counts.get(KeyInput::Z), counts.get(KeyInput::X))
    };
    assert_eq!(update(), (1, 0));
    assert_eq!(update(), (2, 0));
    keyboard.set(&[VK_X]);
    assert_eq!(update(), (-1, 1));
    assert_eq!(update(), (-2, 2));
}

#[test]
fn 何か入力されているかを調べる() {
    let _lock = common::lock();
    let dx = active();
    let client = client_rect(&dx);
    move_cursor(client.left, client.top);
    let keyboard = Keyboard::new(&[VK_OEM_ENLW, VK_CAPITAL, VK_OEM_COPY]);
    process(&dx);
    // 押されたままの状態になりうるキーは調べない。
    let ignored = [KeyInput::Kana, KeyInput::CapsLock, KeyInput::Kanji];
    for key in ignored {
        assert!(dx.check_hit_key(key).unwrap(), "{key:?}");
    }
    assert_eq!(dx.check_hit_key_all(CheckInput::ALL).unwrap(), None);

    keyboard.set(&[VK_CAPITAL, VK_X, VK_Z, VK_LBUTTON]);
    process(&dx);
    let buttons = dx.mouse_input().unwrap();
    // `Z`の番号(0x2C)は、`X`(0x2D)より小さい。
    let key = Some(HitInput::Key(KeyInput::Z));
    let mouse = Some(HitInput::Mouse(buttons));
    assert_eq!(dx.check_hit_key_all(CheckInput::KEY).unwrap(), key);
    assert_eq!(dx.check_hit_key_all(CheckInput::MOUSE).unwrap(), mouse);
    assert_eq!(
        dx.check_hit_key_all(CheckInput::MOUSE | CheckInput::KEY)
            .unwrap(),
        key
    );

    keyboard.set(&[VK_LBUTTON]);
    process(&dx);
    assert_eq!(dx.check_hit_key_all(CheckInput::KEY).unwrap(), None);
    assert_eq!(dx.check_hit_key_all(CheckInput::ALL).unwrap(), mouse);
    // クライアント領域の外では、ボタンを調べない。
    move_cursor(client.right - 1, client.bottom - 1);
    assert_eq!(dx.check_hit_key_all(CheckInput::ALL).unwrap(), mouse);
    move_cursor(client.right, client.bottom - 1);
    assert_eq!(dx.check_hit_key_all(CheckInput::ALL).unwrap(), None);
    assert!(dx.mouse_input().unwrap().is_pressed(MouseButton::Left));
}

const RELEASE: u32 = WM_APP + 1;
const PRESS: u32 = WM_APP + 2;

#[test]
fn 一度離されてから次の入力を待つ() {
    let _lock = common::lock();
    let dx = active();
    let _keyboard = Keyboard::new(&[VK_Z]);
    process(&dx);
    let released = Rc::new(Cell::new(false));
    let flag = Rc::clone(&released);
    // 離した状態を取得してから次のキーを押すように、離した後に時間を数え始める。
    let window = hwnd(&dx).0 as usize;
    set_message_hook(&dx, move |message, _| match message {
        RELEASE => {
            flag.set(true);
            press_keys(&[]);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                let window = HWND(window as *mut _);
                // SAFETY: ポインターを含まないメッセージだけを送る。
                unsafe { PostMessageW(Some(window), PRESS, WPARAM(0), LPARAM(0)) }.unwrap();
            });
        }
        PRESS => press_keys(&[VK_X]),
        _ => {}
    });
    let thread = common::post_later(&dx, Duration::from_millis(100), RELEASE, 0);
    assert_eq!(dx.wait_key().unwrap(), Some(HitInput::Key(KeyInput::X)));
    assert!(released.get());
    thread.join().unwrap();
}

#[test]
fn 終了が決まると入力を待つのをやめる() {
    let _lock = common::lock();
    let dx = active();
    let _keyboard = Keyboard::new(&[]);
    let thread = common::post_later(&dx, Duration::from_millis(100), WM_CLOSE, 0);
    assert_eq!(dx.wait_key().unwrap(), None);
    thread.join().unwrap();
}

#[test]
fn 実際のキー操作を取得する() {
    let _lock = common::lock();
    let dx = active();
    bring_to_front(&dx);
    // 左Ctrl(0x1D)と、拡張キーである右Ctrlを区別する。
    for (input, flags, key) in [
        ((VK_Z, 0x2C), NONE, KeyInput::Z),
        ((VK_LCONTROL, 0x1D), NONE, KeyInput::LControl),
        (
            (VK_RCONTROL, 0x1D),
            KEYEVENTF_EXTENDEDKEY,
            KeyInput::RControl,
        ),
        (RIGHT_SHIFT, KEYEVENTF_EXTENDEDKEY, KeyInput::RShift),
        ((VK_LEFT, 0x4B), KEYEVENTF_EXTENDEDKEY, KeyInput::Left),
    ] {
        send_key(input, flags);
        wait_until(&dx, "押した", |dx| dx.check_hit_key(key).unwrap());
        assert!(dx.hit_key_state_all().unwrap().iter().eq([key]), "{key:?}");
        send_key(input, flags | KEYEVENTF_KEYUP);
        wait_until(&dx, "離した", |dx| {
            dx.hit_key_state_all().unwrap().is_empty()
        });
    }
}

// ---- マウスのボタンとホイール ----

#[test]
fn マウスのボタンの状態を取得する() {
    let _lock = common::lock();
    let dx = active();
    let keyboard = Keyboard::new(&[]);
    for (key, button) in [
        (VK_LBUTTON, MouseButton::Left),
        (VK_RBUTTON, MouseButton::Right),
        (VK_MBUTTON, MouseButton::Middle),
        (VK_XBUTTON1, MouseButton::Button4),
        (VK_XBUTTON2, MouseButton::Button5),
    ] {
        keyboard.set(&[key]);
        process(&dx);
        assert!(dx.mouse_input().unwrap().iter().eq([button]), "{button:?}");
        assert!(dx.hit_key_state_all().unwrap().is_empty());
    }
}

#[test]
fn 垂直と水平のホイールを別に数える() {
    let _lock = common::lock();
    let dx = active();
    assert_eq!(dx.mouse_wheel_rot_vol(true).unwrap(), 0);
    rotate(&dx, WM_MOUSEWHEEL, 300);
    rotate(&dx, WM_MOUSEHWHEEL, -180);
    assert_eq!(dx.mouse_wheel_rot_vol(false).unwrap(), 2);
    assert_eq!(dx.mouse_wheel_rot_vol(true).unwrap(), 2);
    assert_eq!(dx.mouse_wheel_rot_vol(true).unwrap(), 0);
    // 端数の60が残る。
    assert_eq!(dx.mouse_wheel_rot_vol_f(false).unwrap(), 0.5);
    assert_eq!(dx.mouse_wheel_rot_vol_f(true).unwrap(), 0.5);
    assert_eq!(dx.mouse_wheel_rot_vol_f(true).unwrap(), 0.0);

    assert_eq!(dx.mouse_h_wheel_rot_vol_f(false).unwrap(), -1.5);
    assert_eq!(dx.mouse_h_wheel_rot_vol(false).unwrap(), -1);
    assert_eq!(dx.mouse_h_wheel_rot_vol(true).unwrap(), -1);
    assert_eq!(dx.mouse_h_wheel_rot_vol_f(true).unwrap(), -0.5);
    assert_eq!(dx.mouse_h_wheel_rot_vol_f(true).unwrap(), 0.0);
}

fn log2(button: MouseButton, log_type: MouseLogType, position: (i32, i32)) -> MouseInputLog2 {
    MouseInputLog2 {
        button,
        log_type,
        position: Some(position),
    }
}

#[test]
fn クリックを画面の座標で記録する() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_extend_rate(2.0, 2.0)
        .init()
        .unwrap();
    process(&dx);
    click(&dx, WM_LBUTTONDOWN, 0, 0);
    click(&dx, WM_LBUTTONUP, -1, -2);
    click(&dx, WM_RBUTTONDOWN, 639, 479);
    click(&dx, WM_RBUTTONUP, 640, 480);
    click(&dx, WM_MBUTTONDOWN, 21, 41);
    click(&dx, WM_MBUTTONUP, 22, 42);

    // 押した記録だけが残る。
    let clicks = [
        (MouseButton::Left, (0, 0)),
        (MouseButton::Right, (319, 239)),
        (MouseButton::Middle, (10, 20)),
    ]
    .map(|(button, position)| MouseInputLog { button, position });
    assert_eq!(dx.mouse_input_log(false).unwrap(), Some(clicks[0]));
    for entry in clicks {
        assert_eq!(dx.mouse_input_log(true).unwrap(), Some(entry));
    }
    assert_eq!(dx.mouse_input_log(true).unwrap(), None);

    let operations = [
        log2(MouseButton::Left, MouseLogType::Down, (0, 0)),
        log2(MouseButton::Left, MouseLogType::Up, (-1, -1)),
        log2(MouseButton::Right, MouseLogType::Down, (319, 239)),
        log2(MouseButton::Right, MouseLogType::Up, (320, 240)),
        log2(MouseButton::Middle, MouseLogType::Down, (10, 20)),
        log2(MouseButton::Middle, MouseLogType::Up, (11, 21)),
    ];
    assert_eq!(dx.mouse_input_log2(false).unwrap(), Some(operations[0]));
    for entry in operations {
        assert_eq!(dx.mouse_input_log2(true).unwrap(), Some(entry));
    }
    assert_eq!(dx.mouse_input_log2(true).unwrap(), None);
}

#[test]
fn クリックの記録は64件を超えると新しいものを捨てる() {
    let _lock = common::lock();
    let dx = active();
    for x in 0..65 {
        click(&dx, WM_LBUTTONDOWN, x, 0);
        click(&dx, WM_LBUTTONUP, x, 0);
    }
    let positions: Vec<_> = std::iter::from_fn(|| dx.mouse_input_log(true).unwrap())
        .map(|log| log.position.0)
        .collect();
    assert!(positions.into_iter().eq(0..64));
    let operations = std::iter::from_fn(|| dx.mouse_input_log2(true).unwrap());
    assert!(
        operations
            .map(|log| log.position.unwrap().0)
            .eq((0..64).map(|index| index / 2))
    );
}

#[test]
fn ウィンドウの外で離したことを状態から補う() {
    let _lock = common::lock();
    let dx = active();
    let client = client_rect(&dx);
    let keyboard = Keyboard::new(&[VK_LBUTTON]);
    click(&dx, WM_LBUTTONDOWN, 5, 6);
    process(&dx);
    keyboard.set(&[]);
    move_cursor(client.left - 7, client.top + 8);
    process(&dx);
    process(&dx);
    let operations = [
        log2(MouseButton::Left, MouseLogType::Down, (5, 6)),
        log2(MouseButton::Left, MouseLogType::Up, (-7, 8)),
    ];
    for entry in operations {
        assert_eq!(dx.mouse_input_log2(true).unwrap(), Some(entry));
    }
    assert_eq!(dx.mouse_input_log2(true).unwrap(), None);
    assert!(dx.mouse_input_log(true).unwrap().is_some());
    assert_eq!(dx.mouse_input_log(true).unwrap(), None);
}

#[test]
fn 最小化している間のクリックは記録しない() {
    let _lock = common::lock();
    let dx = active();
    dx.set_window_minimize_flag(true).unwrap();
    process(&dx);
    click(&dx, WM_LBUTTONDOWN, 1, 1);
    click(&dx, WM_LBUTTONUP, 1, 1);
    assert_eq!(dx.mouse_input_log(true).unwrap(), None);
    assert_eq!(dx.mouse_input_log2(true).unwrap(), None);
}

#[test]
fn 実際のマウス操作を取得する() {
    let _lock = common::lock();
    let dx = active();
    bring_to_front(&dx);
    let client = client_rect(&dx);
    move_cursor(client.left + 30, client.top + 40);
    process(&dx);
    send_mouse(MOUSEEVENTF_LEFTDOWN, 0);
    wait_until(&dx, "押した", |dx| {
        dx.mouse_input().unwrap().iter().eq([MouseButton::Left])
    });
    send_mouse(MOUSEEVENTF_LEFTUP, 0);
    wait_until(&dx, "離した", |dx| dx.mouse_input().unwrap().is_empty());
    let entry = MouseInputLog {
        button: MouseButton::Left,
        position: (30, 40),
    };
    assert_eq!(dx.mouse_input_log(true).unwrap(), Some(entry));
    for log_type in [MouseLogType::Down, MouseLogType::Up] {
        let entry = log2(MouseButton::Left, log_type, (30, 40));
        assert_eq!(dx.mouse_input_log2(true).unwrap(), Some(entry));
    }
    assert_eq!(dx.mouse_input_log2(true).unwrap(), None);

    send_mouse(MOUSEEVENTF_WHEEL, -240);
    wait_until(&dx, "ホイール", |dx| {
        dx.mouse_wheel_rot_vol(false).unwrap() == -2
    });
}

// ---- マウスカーソル ----

#[test]
fn カーソルの位置を画面の座標で扱う() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_extend_rate(2.0, 2.0)
        .init()
        .unwrap();
    dx.set_window_position(50, 60).unwrap();
    process(&dx);
    let client = client_rect(&dx);
    assert_eq!((client.width(), client.height()), (640, 480));
    for (offset, expected) in [
        ((0, 0), (0, 0)),
        ((1, 3), (0, 1)),
        ((639, 479), (319, 239)),
        ((640, 482), (320, 241)),
        ((-1, -3), (-1, -2)),
    ] {
        move_cursor(client.left + offset.0, client.top + offset.1);
        assert_eq!(dx.mouse_point().unwrap(), expected, "{offset:?}");
    }

    for (point, offset) in [
        ((0, 0), (0, 0)),
        ((100, 7), (200, 14)),
        ((319, 239), (638, 478)),
        // 外側は端になる。
        ((-1, -100), (0, 0)),
        ((320, i32::MAX), (638, 478)),
    ] {
        assert_eq!(
            settle_cursor(|| dx.set_mouse_point(point.0, point.1).unwrap()),
            (client.left + offset.0, client.top + offset.1),
            "{point:?}"
        );
    }
}

#[test]
fn フルスクリーンではカーソルの位置から余白を除く() {
    let _lock = common::lock();
    let dx = common::builder().window_mode(false).init().unwrap();
    process(&dx);
    let client = client_rect(&dx);
    // 縦横比を保った最大の大きさで、中央に表示する。
    let (width, height) = (client.right - client.left, client.bottom - client.top);
    let scale = (width / 320).min(height / 240);
    let (image_width, image_height) = if width * 240 <= height * 320 {
        (width, width * 240 / 320)
    } else {
        (height * 320 / 240, height)
    };
    let left = client.left + (width - image_width) / 2;
    let top = client.top + (height - image_height) / 2;
    move_cursor(left, top);
    assert_eq!(dx.mouse_point().unwrap(), (0, 0));
    move_cursor(left + image_width - 1, top + image_height - 1);
    assert_eq!(dx.mouse_point().unwrap(), (319, 239));
    let (x, y) = settle_cursor(|| dx.set_mouse_point(160, 120).unwrap());
    assert!((x - (left + image_width / 2)).abs() <= scale);
    assert!((y - (top + image_height / 2)).abs() <= scale);
    assert_eq!(dx.mouse_point().unwrap(), (160, 120));
}

#[test]
fn 最小化している間は最後の位置を返す() {
    let _lock = common::lock();
    let dx = active();
    let client = client_rect(&dx);
    move_cursor(client.left + 12, client.top + 34);
    assert_eq!(dx.mouse_point().unwrap(), (12, 34));
    dx.set_window_minimize_flag(true).unwrap();
    process(&dx);
    move_cursor(client.left + 1, client.top + 2);
    assert_eq!(dx.mouse_point().unwrap(), (12, 34));
    dx.set_mouse_point(50, 50).unwrap();
    assert_eq!(cursor(), (client.left + 1, client.top + 2));
}

/// クライアント領域か枠の上で、カーソルを選ばせる。隠したかを返す。
fn choose_cursor(dx: &Dx, hit_test: u32) -> bool {
    let window = hwnd(dx).0 as usize;
    let result = send(dx, WM_SETCURSOR, window, hit_test as isize);
    // SAFETY: このスレッドのカーソルを調べるだけで、前提条件はない。
    let hidden = unsafe { GetCursor() }.is_invalid();
    if hidden {
        // 既定の処理に任せると、カーソルが選び直される。
        assert_eq!(result, 1);
    }
    hidden
}

#[test]
fn クライアント領域の中だけでカーソルを隠す() {
    let _lock = common::lock();
    let dx = active();
    assert!(dx.mouse_disp_flag());
    assert!(!choose_cursor(&dx, HTCLIENT));

    dx.set_mouse_disp_flag(false).unwrap();
    assert!(!dx.mouse_disp_flag());
    assert!(choose_cursor(&dx, HTCLIENT));
    assert!(!choose_cursor(&dx, HTBOTTOMRIGHT));
    assert!(choose_cursor(&dx, HTCLIENT));

    // 何度隠しても、1回で表示に戻る。
    dx.set_mouse_disp_flag(false).unwrap();
    dx.set_mouse_disp_flag(true).unwrap();
    assert!(dx.mouse_disp_flag());
    assert!(!choose_cursor(&dx, HTCLIENT));
}

#[test]
fn カーソルの表示はすぐに変わる() {
    let _lock = common::lock();
    let dx = active();
    bring_to_front(&dx);
    let client = client_rect(&dx);
    move_cursor(client.left + 5, client.top + 5);
    process(&dx);
    assert!(!choose_cursor(&dx, HTCLIENT));
    for visible in [false, true] {
        dx.set_mouse_disp_flag(visible).unwrap();
        // SAFETY: このスレッドのカーソルを調べるだけで、前提条件はない。
        assert_eq!(unsafe { GetCursor() }.is_invalid(), !visible);
    }
    // カーソルがクライアント領域になければ、何もしない。
    move_cursor(client.right, client.top + 5);
    process(&dx);
    choose_cursor(&dx, HTBOTTOMRIGHT);
    dx.set_mouse_disp_flag(false).unwrap();
    // SAFETY: 同上。
    assert!(!unsafe { GetCursor() }.is_invalid());
}

#[test]
fn 設定しなければフルスクリーンのときだけ隠す() {
    let _lock = common::lock();
    let dx = active();
    dx.change_window_mode(false).unwrap();
    assert!(!dx.mouse_disp_flag());
    assert!(choose_cursor(&dx, HTCLIENT));
    dx.change_window_mode(true).unwrap();
    assert!(dx.mouse_disp_flag());
    // 設定した後は、モードを変えても従う。
    dx.set_mouse_disp_flag(true).unwrap();
    dx.change_window_mode(false).unwrap();
    assert!(dx.mouse_disp_flag());
    assert!(!choose_cursor(&dx, HTCLIENT));
    drop(dx);

    let dx = common::builder().mouse_disp_flag(false).init().unwrap();
    assert!(!dx.mouse_disp_flag());
    assert!(choose_cursor(&dx, HTCLIENT));
}

#[test]
fn カーソルをクライアント領域に閉じ込める() {
    let _lock = common::lock();
    // SAFETY: 制限を解除するだけで、前提条件はない。
    unsafe { ClipCursor(None) }.unwrap();
    let free = clip();
    let dx = active();
    bring_to_front(&dx);
    dx.set_window_position(40, 50).unwrap();
    process(&dx);
    let client = client_rect(&dx);

    // 外にある間は閉じ込めない。
    move_cursor(client.right + 20, client.top);
    dx.set_valid_mouse_pointer_window_out_client_area_move_flag(false)
        .unwrap();
    process(&dx);
    assert_eq!(clip(), free);
    move_cursor(client.left + 10, client.top + 10);
    process(&dx);
    assert_eq!(clip(), client);

    // ウィンドウを動かすと、制限も動く。
    dx.set_window_position(90, 120).unwrap();
    process(&dx);
    let moved = client_rect(&dx);
    assert_ne!(moved, client);
    assert_eq!(clip(), moved);

    dx.set_window_minimize_flag(true).unwrap();
    process(&dx);
    assert_eq!(clip(), free);
    dx.set_window_minimize_flag(false).unwrap();
    bring_to_front(&dx);
    let client = client_rect(&dx);
    move_cursor(client.left + 10, client.top + 10);
    process(&dx);
    assert_eq!(clip(), client);

    dx.set_valid_mouse_pointer_window_out_client_area_move_flag(true)
        .unwrap();
    assert_eq!(clip(), free);
}

/// 破棄すると消える、ほかのアプリの代わりのウィンドウ。
struct OtherWindow(HWND);

impl OtherWindow {
    fn new() -> Self {
        // SAFETY: OSに登録済みのクラスで、ウィンドウを作るだけである。
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("ほかのウィンドウ"),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                10,
                10,
                None,
                None,
                None,
                None,
            )
        };
        Self(window.unwrap())
    }
}

impl Drop for OtherWindow {
    fn drop(&mut self) {
        // SAFETY: このスレッドが作ったウィンドウを1回だけ破棄する。
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

#[test]
fn ほかのウィンドウに切り替えるとカーソルを閉じ込めない() {
    let _lock = common::lock();
    // SAFETY: 制限を解除するだけで、前提条件はない。
    unsafe { ClipCursor(None) }.unwrap();
    let free = clip();
    let dx = active();
    bring_to_front(&dx);
    let client = client_rect(&dx);
    move_cursor(client.left + 10, client.top + 10);
    dx.set_valid_mouse_pointer_window_out_client_area_move_flag(false)
        .unwrap();
    assert_eq!(clip(), client);

    let other = OtherWindow::new();
    foreground(other.0);
    process(&dx);
    assert_eq!(clip(), free);
    bring_to_front(&dx);
    assert_eq!(clip(), client);
}

#[test]
fn フルスクリーンでもカーソルを閉じ込める() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_mode(false)
        .valid_mouse_pointer_window_out_client_area_move_flag(false)
        .init()
        .unwrap();
    bring_to_front(&dx);
    let client = client_rect(&dx);
    move_cursor(client.left + 10, client.top + 10);
    process(&dx);
    // ディスプレイが1つだと、解除した状態と区別できない。別の制限を設定し、設定し直されることで確かめる。
    let other = RECT {
        left: client.left,
        top: client.top,
        right: client.left + 50,
        bottom: client.top + 50,
    };
    // SAFETY: `other`は、呼び出しの間有効である。
    unsafe { ClipCursor(Some(&other)) }.unwrap();
    process(&dx);
    assert_eq!(clip(), client);
}

#[test]
fn 終了するとカーソルの制限を解除する() {
    let _lock = common::lock();
    // SAFETY: 制限を解除するだけで、前提条件はない。
    unsafe { ClipCursor(None) }.unwrap();
    let free = clip();
    let dx = common::builder()
        .valid_mouse_pointer_window_out_client_area_move_flag(false)
        .init()
        .unwrap();
    bring_to_front(&dx);
    process(&dx);
    let client = client_rect(&dx);
    move_cursor(client.left + 10, client.top + 10);
    process(&dx);
    assert_eq!(clip(), client);

    // ほかのアプリが設定した制限は、解除しない。
    let other = RECT {
        left: 1,
        top: 2,
        right: 30,
        bottom: 40,
    };
    // SAFETY: `other`は、呼び出しの間有効である。
    unsafe { ClipCursor(Some(&other)) }.unwrap();
    dx.set_valid_mouse_pointer_window_out_client_area_move_flag(true)
        .unwrap();
    assert_eq!(clip(), Rect::new(1, 2, 30, 40));
    // SAFETY: 制限を解除するだけで、前提条件はない。
    unsafe { ClipCursor(None) }.unwrap();

    move_cursor(client.left + 10, client.top + 10);
    dx.set_valid_mouse_pointer_window_out_client_area_move_flag(false)
        .unwrap();
    assert_eq!(clip(), client);
    drop(dx);
    assert_eq!(clip(), free);
}

// ---- タッチ ----

fn touch(id: u32, desktop: (i32, i32), flags: TOUCHEVENTF_FLAGS, time: u32) -> TOUCHINPUT {
    TOUCHINPUT {
        x: desktop.0,
        y: desktop.1,
        dwID: id,
        dwFlags: flags,
        dwTime: time,
        ..Default::default()
    }
}

fn point(id: u32, x: i32, y: i32) -> TouchInputPoint {
    TouchInputPoint {
        id,
        position: (x, y),
    }
}

#[test]
fn タッチの状態と履歴を返す() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_extend_rate(2.0, 2.0)
        .init()
        .unwrap();
    process(&dx);
    assert_eq!(dx.touch_input_num().unwrap(), 0);
    assert_eq!(dx.touch_input(0).unwrap(), None);

    // 位置は100分の1画素で届く。
    let client = client_rect(&dx);
    let at = |x: i32, y: i32| (client.left * 100 + x, client.top * 100 + y);
    record_touch(
        &dx,
        &[
            touch(7, at(2000, 4199), TOUCHEVENTF_DOWN, 1234),
            touch(9, at(63999, 47999), TOUCHEVENTF_DOWN, 1234),
        ],
    );
    assert_eq!(dx.touch_input_num().unwrap(), 2);
    assert_eq!(dx.touch_input(0).unwrap(), Some(point(7, 10, 20)));
    assert_eq!(dx.touch_input(1).unwrap(), Some(point(9, 319, 239)));
    assert_eq!(dx.touch_input(2).unwrap(), None);

    record_touch(
        &dx,
        &[
            touch(7, at(-1, -200), TOUCHEVENTF_MOVE, 1300),
            touch(9, at(0, 0), TOUCHEVENTF_UP, 1300),
        ],
    );
    record_touch(&dx, &[]);
    record_touch(&dx, &[touch(7, at(0, 0), TOUCHEVENTF_UP, 1400)]);
    assert_eq!(dx.touch_input_num().unwrap(), 0);

    let states = [
        (1234, vec![point(7, 10, 20), point(9, 319, 239)]),
        (1300, vec![point(7, -1, -1)]),
        (1400, vec![]),
    ]
    .map(|(time, points)| TouchInputData {
        time: Duration::from_millis(time),
        points,
    });
    assert_eq!(dx.touch_input_log_num().unwrap(), 3);
    assert_eq!(dx.touch_input_log(2, true).unwrap(), states[..2]);
    assert_eq!(
        dx.touch_input_log_one(true).unwrap().as_ref(),
        Some(&states[0])
    );
    assert_eq!(
        dx.touch_input_log_one(false).unwrap().as_ref(),
        Some(&states[0])
    );
    assert_eq!(dx.touch_input_log(9, false).unwrap(), states[1..]);
    assert_eq!(dx.touch_input_log_one(false).unwrap(), None);

    let down = [point(7, 10, 20), point(9, 319, 239)];
    assert_eq!(dx.touch_input_down_log_num().unwrap(), 2);
    assert_eq!(dx.touch_input_down_log(9, true).unwrap(), down);
    assert_eq!(dx.touch_input_down_log_one(true).unwrap(), Some(down[0]));
    assert_eq!(dx.touch_input_down_log_one(false).unwrap(), Some(down[0]));
    assert_eq!(dx.touch_input_down_log(1, false).unwrap(), down[1..]);
    assert_eq!(dx.touch_input_down_log_num().unwrap(), 0);

    // 離れる直前の位置になる。
    let up = [point(9, 319, 239), point(7, -1, -1)];
    assert_eq!(dx.touch_input_up_log_num().unwrap(), 2);
    assert_eq!(dx.touch_input_up_log(9, true).unwrap(), up);
    assert_eq!(dx.touch_input_up_log_one(true).unwrap(), Some(up[0]));
    assert_eq!(dx.touch_input_up_log_one(false).unwrap(), Some(up[0]));
    assert_eq!(dx.touch_input_up_log(1, false).unwrap(), up[1..]);
    assert_eq!(dx.touch_input_up_log_num().unwrap(), 0);
}

#[test]
fn タッチの履歴を別々に消す() {
    let _lock = common::lock();
    let dx = active();
    record_touch(&dx, &[touch(1, (0, 0), TOUCHEVENTF_DOWN, 1)]);
    record_touch(&dx, &[touch(1, (0, 0), TOUCHEVENTF_UP, 2)]);
    record_touch(&dx, &[touch(2, (0, 0), TOUCHEVENTF_DOWN, 3)]);
    let counts = || {
        (
            dx.touch_input_log_num().unwrap(),
            dx.touch_input_down_log_num().unwrap(),
            dx.touch_input_up_log_num().unwrap(),
        )
    };
    assert_eq!(counts(), (3, 2, 1));
    dx.clear_touch_input_down_log().unwrap();
    assert_eq!(counts(), (3, 0, 1));
    dx.clear_touch_input_log().unwrap();
    assert_eq!(counts(), (0, 0, 1));
    dx.clear_touch_input_up_log().unwrap();
    assert_eq!(counts(), (0, 0, 0));
    // 履歴を消しても、今の状態は残る。
    assert_eq!(dx.touch_input_num().unwrap(), 1);
}

#[test]
fn 画面の左上の外側に触れると負の座標になる() {
    let _lock = common::lock();
    let dx = active();
    let client = client_rect(&dx);
    // 仮想画面の原点より100分の1画素だけ外側は、-1の画素にある。
    record_touch(&dx, &[touch(1, (-1, -101), TOUCHEVENTF_DOWN, 1)]);
    let expected = point(1, -1 - client.left, -2 - client.top);
    assert_eq!(dx.touch_input(0).unwrap(), Some(expected));
}

#[test]
fn 最小化するとタッチはすべて離されたものとする() {
    let _lock = common::lock();
    let dx = active();
    record_touch(&dx, &[touch(1, (0, 0), TOUCHEVENTF_DOWN, 1)]);
    assert_eq!(dx.touch_input_num().unwrap(), 1);
    dx.set_window_minimize_flag(true).unwrap();
    process(&dx);
    record_touch(&dx, &[touch(1, (0, 0), TOUCHEVENTF_MOVE, 2)]);
    assert_eq!(dx.touch_input_num().unwrap(), 0);
    assert_eq!(dx.touch_input_up_log_num().unwrap(), 1);
}

/// OSに、タッチの操作を送る。
fn inject_touch(position: (i32, i32), flags: POINTER_FLAGS) -> dxrust::windows::core::Result<()> {
    let (x, y) = position;
    let contact = POINTER_TOUCH_INFO {
        pointerInfo: POINTER_INFO {
            pointerType: PT_TOUCH,
            pointerFlags: flags,
            ptPixelLocation: POINT { x, y },
            ..Default::default()
        },
        touchMask: TOUCH_MASK_CONTACTAREA,
        rcContact: RECT {
            left: x - 4,
            top: y - 4,
            right: x + 4,
            bottom: y + 4,
        },
        ..Default::default()
    };
    // SAFETY: `contact`は有効である。
    unsafe { InjectTouchInput(&[contact]) }
}

// Wineはタッチに対応していないため、Windowsでだけ成功する。
#[test]
fn 実際のタッチ操作を取得する() {
    let _lock = common::lock();
    let dx = active();
    bring_to_front(&dx);
    process(&dx);
    let client = client_rect(&dx);
    let position = (client.left + 30, client.top + 40);
    // SAFETY: このスレッドのウィンドウの設定を調べるだけである。
    assert!(unsafe { IsTouchWindow(hwnd(&dx), None) }.as_bool());
    // SAFETY: タッチを送る準備をするだけで、前提条件はない。
    unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) }.unwrap();
    let down = POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    let hold = POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    inject_touch(position, down).unwrap();
    wait_until(&dx, "触れた", |dx| {
        // 触れたままにするには、送り続ける。送らないと、OSが操作を取り消す。
        inject_touch(position, hold).unwrap();
        dx.touch_input_num().unwrap() == 1
    });
    let touched = dx.touch_input(0).unwrap().unwrap();
    assert_eq!(touched.position, (30, 40));
    inject_touch(position, POINTER_FLAG_UP).unwrap();
    wait_until(&dx, "離した", |dx| dx.touch_input_num().unwrap() == 0);
    assert_eq!(dx.touch_input_down_log(9, true).unwrap(), [touched]);
    assert_eq!(dx.touch_input_up_log(9, true).unwrap(), [touched]);
}

#[test]
fn 調査_子() {
    use dxrust::windows::Win32::UI::{Controls::*, Input::Pointer::*, WindowsAndMessaging::*};
    let Ok(kind) = std::env::var("TOUCH_CASE") else {
        return;
    };
    let dx = active();
    bring_to_front(&dx);
    process(&dx);
    let client = client_rect(&dx);
    let (x, y) = (client.left + 30, client.top + 40);
    let seen = Rc::new(std::cell::RefCell::new(std::collections::BTreeMap::<
        u32,
        usize,
    >::new()));
    let sink = Rc::clone(&seen);
    set_message_hook(&dx, move |message, _| {
        *sink.borrow_mut().entry(message).or_default() += 1;
    });
    let start = Instant::now();
    let device = kind.contains('S').then(|| unsafe {
        CreateSyntheticPointerDevice(PT_TOUCH, 1, POINTER_FEEDBACK_NONE).unwrap()
    });
    if kind.contains('L') {
        unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) }.unwrap();
    }
    if kind.contains('W') {
        while start.elapsed() < Duration::from_millis(1500) {
            process(&dx);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let describe = |window: HWND| unsafe {
        let (mut class, mut title) = ([0; 80], [0; 80]);
        let (c, t) = (
            GetClassNameW(window, &mut class),
            GetWindowTextW(window, &mut title),
        );
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        let mut area = RECT::default();
        let _ = GetWindowRect(window, &mut area);
        format!(
            "{}|{}|pid{}|{:x}|{},{},{},{}",
            String::from_utf16_lossy(&class[..c as usize]),
            String::from_utf16_lossy(&title[..t as usize]),
            process,
            GetWindowLongW(window, GWL_EXSTYLE),
            area.left,
            area.top,
            area.right,
            area.bottom
        )
    };
    let mut changes = Vec::new();
    let mut previous = (HWND::default(), HWND::default());
    let mut first = None;
    let mut errors = Vec::new();
    let mut rounds = 0;
    while first.is_none() && start.elapsed() < Duration::from_secs(4) {
        rounds += 1;
        for step in 0..40 {
            let flags = match step {
                0 => POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
                39 => POINTER_FLAG_UP,
                _ => POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
            };
            let contact = POINTER_TOUCH_INFO {
                pointerInfo: POINTER_INFO {
                    pointerType: PT_TOUCH,
                    pointerFlags: flags,
                    ptPixelLocation: POINT { x, y },
                    ..Default::default()
                },
                touchMask: TOUCH_MASK_CONTACTAREA,
                rcContact: RECT {
                    left: x - 4,
                    top: y - 4,
                    right: x + 4,
                    bottom: y + 4,
                },
                ..Default::default()
            };
            let result = unsafe {
                if kind.contains('L') {
                    InjectTouchInput(&[contact])
                } else {
                    InjectSyntheticPointerInput(
                        device.unwrap(),
                        &[POINTER_TYPE_INFO {
                            r#type: PT_TOUCH,
                            Anonymous: POINTER_TYPE_INFO_0 { touchInfo: contact },
                        }],
                    )
                }
            };
            let now = unsafe { (GetForegroundWindow(), WindowFromPoint(POINT { x, y })) };
            if now != previous {
                previous = now;
                changes.push(format!(
                    "{}ms front={} over={}",
                    start.elapsed().as_millis(),
                    describe(now.0),
                    describe(now.1)
                ));
            }
            if let Err(error) = result {
                errors.push(error.code().0);
            }
            process(&dx);
            if first.is_none() && dx.touch_input_num().unwrap() == 1 {
                first = Some(start.elapsed().as_millis());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let mut devices = 0;
    unsafe { GetPointerDevices(&mut devices, None) }.unwrap();
    let (front, over) = unsafe {
        (
            GetForegroundWindow() == hwnd(&dx),
            WindowFromPoint(POINT { x, y }) == hwnd(&dx),
        )
    };
    let shown: Vec<_> = seen
        .borrow()
        .iter()
        .filter(|m| *m.0 >= 0x200)
        .map(|m| format!("{:x}:{}", m.0, m.1))
        .collect();
    println!(
        "CASE {kind} first={first:?} rounds={rounds} errors={} devices={devices} front={front} over={over} at={x},{y} {shown:?} CHANGES {changes:?} PROCESSES {}",
        errors.len(),
        if front {
            String::new()
        } else {
            let output = std::process::Command::new("tasklist")
                .args(["/fo", "csv", "/nh"])
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(|line| {
                    line.split(',')
                        .take(2)
                        .collect::<Vec<_>>()
                        .join(":")
                        .replace('"', "")
                })
                .collect::<Vec<_>>()
                .join(" ")
        }
    );
}

#[test]
fn 調査() {
    let _lock = common::lock();
    let mut report = String::new();
    for _ in 0..10 {
        for kind in ["L", "LS"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "調査_子", "--nocapture"])
                .env("TOUCH_CASE", kind)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&output.stdout).into_owned()
                + &String::from_utf8_lossy(&output.stderr);
            for line in text
                .lines()
                .filter(|l| l.contains("CASE") || l.contains("panicked"))
            {
                report += line;
                report += "\n";
            }
        }
    }
    panic!("{report}");
}

// ---- DirectInput ----

/// 実際にキーを押し、取得したキーを調べてから離す。
#[track_caller]
fn press_and_release(
    dx: &Dx,
    input: (VIRTUAL_KEY, u16),
    flags: KEYBD_EVENT_FLAGS,
    expected: &[KeyInput],
) {
    send_key(input, flags);
    wait_until(dx, "押した", |dx| {
        !dx.hit_key_state_all().unwrap().is_empty()
    });
    let hit = dx.hit_key_state_all().unwrap();
    send_key(input, flags | KEYEVENTF_KEYUP);
    wait_until(dx, "離した", |dx| {
        dx.hit_key_state_all().unwrap().is_empty()
    });
    assert!(hit.iter().eq(expected.iter().copied()), "{hit:?}");
}

const ENTER: (VIRTUAL_KEY, u16) = (VK_RETURN, 0x1C);

#[test]
fn 必要なときだけキーボードにdirect_inputを使う() {
    let _lock = common::lock();
    let dx = active();
    bring_to_front(&dx);
    let both = [KeyInput::Return, KeyInput::NumPadEnter];
    press_and_release(&dx, ENTER, NONE, &both);

    // DirectInputは、2つのEnterキーを区別する。
    dx.set_use_direct_input_flag(true).unwrap();
    press_and_release(&dx, ENTER, NONE, &both[..1]);
    press_and_release(&dx, ENTER, KEYEVENTF_EXTENDEDKEY, &both[1..]);
    press_and_release(&dx, RIGHT_SHIFT, KEYEVENTF_EXTENDEDKEY, &[KeyInput::RShift]);

    dx.set_keyboard_not_direct_input_flag(true).unwrap();
    press_and_release(&dx, ENTER, NONE, &both);
    dx.set_keyboard_not_direct_input_flag(false).unwrap();
    press_and_release(&dx, ENTER, NONE, &both[..1]);
    dx.set_use_direct_input_flag(false).unwrap();
    press_and_release(&dx, ENTER, NONE, &both);
}

#[test]
fn 初期化前の設定でdirect_inputを使う() {
    let _lock = common::lock();
    let single = [KeyInput::Return];
    let both = [KeyInput::Return, KeyInput::NumPadEnter];
    for (not_keyboard, exclusive, expected) in [
        (false, false, &single[..]),
        (false, true, &single[..]),
        (true, false, &both[..]),
    ] {
        let dx = common::builder()
            .use_direct_input_flag(true)
            .keyboard_not_direct_input_flag(not_keyboard)
            .key_exclusive_cooperative_level_flag(exclusive)
            .init()
            .unwrap();
        bring_to_front(&dx);
        process(&dx);
        press_and_release(&dx, ENTER, NONE, expected);
    }
}

#[test]
fn direct_inputは非アクティブの間もキーを取得する() {
    let _lock = common::lock();
    let dx = active();
    bring_to_front(&dx);
    dx.set_use_direct_input_flag(true).unwrap();
    process(&dx);
    send(&dx, WM_ACTIVATE, 0, 0);
    press_and_release(&dx, (VK_Z, 0x2C), NONE, &[KeyInput::Z]);
}

/// 左ボタンを押して離し、状態を取得できるかを返す。
fn sees_left_button(dx: &Dx) -> bool {
    send_mouse(MOUSEEVENTF_LEFTDOWN, 0);
    let limit = Instant::now() + Duration::from_millis(500);
    let mut seen = false;
    while !seen && Instant::now() < limit {
        process(dx);
        seen = dx.mouse_input().unwrap().iter().eq([MouseButton::Left]);
        std::thread::sleep(Duration::from_millis(5));
    }
    send_mouse(MOUSEEVENTF_LEFTUP, 0);
    wait_until(dx, "離した", |dx| dx.mouse_input().unwrap().is_empty());
    seen
}

#[test]
fn マウスにdirect_inputを使う() {
    let _lock = common::lock();
    let dx = active();
    bring_to_front(&dx);
    let client = client_rect(&dx);
    move_cursor(client.left + 30, client.top + 40);
    dx.set_use_direct_input_flag(true).unwrap();
    process(&dx);
    assert!(sees_left_button(&dx));
    // メッセージは、DirectInputの状態より遅れて届くことがある。それでも、1つの操作を2回記録しない。
    let mut types = Vec::new();
    wait_until(&dx, "記録", |dx| {
        types.extend(dx.mouse_input_log2(true).unwrap().map(|log| log.log_type));
        types.contains(&MouseLogType::Up)
    });
    for _ in 0..20 {
        process(&dx);
        types.extend(dx.mouse_input_log2(true).unwrap().map(|log| log.log_type));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(types, [MouseLogType::Down, MouseLogType::Up]);

    // ホイールは、メッセージではなくDirectInputの値を数える。
    rotate(&dx, WM_MOUSEWHEEL, 120);
    process(&dx);
    assert_eq!(dx.mouse_wheel_rot_vol(true).unwrap(), 0);
    send_mouse(MOUSEEVENTF_WHEEL, 240);
    wait_until(&dx, "ホイール", |dx| {
        dx.mouse_wheel_rot_vol(false).unwrap() != 0
    });
    process(&dx);
    assert_eq!(dx.mouse_wheel_rot_vol(true).unwrap(), 2);
    // DirectInputにない水平ホイールは、メッセージから数える。
    rotate(&dx, WM_MOUSEHWHEEL, 120);
    assert_eq!(dx.mouse_h_wheel_rot_vol(true).unwrap(), 1);
}

#[test]
fn direct_inputのマウスを非アクティブの間に使うかを選ぶ() {
    let _lock = common::lock();
    for from_builder in [true, false] {
        let mut builder = common::builder().use_direct_input_flag(true);
        if from_builder {
            builder = builder.direct_input_mouse_mode(DirectInputMouseMode::Always);
        }
        let dx = builder.init().unwrap();
        bring_to_front(&dx);
        process(&dx);
        let client = client_rect(&dx);
        move_cursor(client.left + 30, client.top + 40);
        // クリックでアクティブに戻らないように、OSではなくライブラリの状態だけを変える。
        send(&dx, WM_ACTIVATE, 0, 0);
        if !from_builder {
            assert!(!sees_left_button(&dx));
            dx.set_direct_input_mouse_mode(DirectInputMouseMode::Always)
                .unwrap();
        }
        assert!(sees_left_button(&dx));
        assert!(!dx.window_active_flag());

        // ボタンを取得できても、非アクティブの間は、入力の有無としては調べない。
        send_mouse(MOUSEEVENTF_LEFTDOWN, 0);
        wait_until(&dx, "押した", |dx| {
            dx.mouse_input().unwrap().is_pressed(MouseButton::Left)
        });
        let hit = dx.check_hit_key_all(CheckInput::MOUSE).unwrap();
        send_mouse(MOUSEEVENTF_LEFTUP, 0);
        wait_until(&dx, "離した", |dx| dx.mouse_input().unwrap().is_empty());
        assert_eq!(hit, None);
    }
}

#[test]
fn 非アクティブで止まっている間のdirect_inputのホイール() {
    let _lock = common::lock();
    for (mode, expected) in [
        (DirectInputMouseMode::ActiveOnly, 0),
        (DirectInputMouseMode::Always, 5),
    ] {
        let dx = common::builder()
            .always_run_flag(false)
            .use_direct_input_flag(true)
            .direct_input_mouse_mode(mode)
            .init()
            .unwrap();
        bring_to_front(&dx);
        send(&dx, WM_ACTIVATE, 1, 0);
        process(&dx);
        assert_eq!(dx.mouse_wheel_rot_vol(true).unwrap(), 0);

        // 止まっている間に別のスレッドで回し、その後でアクティブに戻す。
        send(&dx, WM_ACTIVATE, 0, 0);
        let thread = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(100));
            send_mouse(MOUSEEVENTF_WHEEL, 600);
        });
        let resume = common::post_later(&dx, Duration::from_millis(500), WM_ACTIVATE, 1);
        process(&dx);
        thread.join().unwrap();
        resume.join().unwrap();
        assert_eq!(dx.mouse_wheel_rot_vol(true).unwrap(), expected, "{mode:?}");

        // 再開した後の回転は、どちらでも加わる。
        send_mouse(MOUSEEVENTF_WHEEL, 240);
        wait_until(&dx, "ホイール", |dx| {
            dx.mouse_wheel_rot_vol(false).unwrap() == 2
        });
    }
}

#[test]
fn 非アクティブで動き続ける間のdirect_inputのホイール() {
    let _lock = common::lock();
    for (mode, expected) in [
        (DirectInputMouseMode::ActiveOnly, 0),
        (DirectInputMouseMode::Always, 5),
    ] {
        let dx = active();
        bring_to_front(&dx);
        dx.set_use_direct_input_flag(true).unwrap();
        dx.set_direct_input_mouse_mode(mode).unwrap();
        process(&dx);
        send(&dx, WM_ACTIVATE, 0, 0);
        // アクティブ状態が変わった直後の取得を済ませる。
        process(&dx);
        send_mouse(MOUSEEVENTF_WHEEL, 600);
        if mode == DirectInputMouseMode::Always {
            wait_until(&dx, "ホイール", |dx| {
                dx.mouse_wheel_rot_vol(false).unwrap() != 0
            });
        }
        for _ in 0..40 {
            process(&dx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(dx.mouse_wheel_rot_vol(true).unwrap(), expected, "{mode:?}");
    }
}

#[test]
fn direct_inputを使い始めた直後のホイールも加える() {
    let _lock = common::lock();
    let dx = active();
    bring_to_front(&dx);
    dx.set_use_direct_input_flag(true).unwrap();
    send_mouse(MOUSEEVENTF_WHEEL, 600);
    wait_until(&dx, "ホイール", |dx| {
        dx.mouse_wheel_rot_vol(false).unwrap() == 5
    });
}

#[test]
fn クリックの履歴はdirect_inputの状態から補わない() {
    let _lock = common::lock();
    let dx = active();
    bring_to_front(&dx);
    dx.set_use_direct_input_flag(true).unwrap();
    // メッセージと同じ順に変わるOSの状態だけを、押した状態にする。
    let _keyboard = Keyboard::new(&[VK_LBUTTON]);
    process(&dx);
    assert!(dx.mouse_input().unwrap().is_empty());
    let entry = dx.mouse_input_log2(true).unwrap().unwrap();
    assert_eq!(
        (entry.button, entry.log_type),
        (MouseButton::Left, MouseLogType::Down)
    );
}

#[test]
fn キーボードを占有すると前面にある間だけ取得する() {
    let _lock = common::lock();
    for exclusive in [false, true] {
        let dx = common::builder()
            .use_direct_input_flag(true)
            .key_exclusive_cooperative_level_flag(exclusive)
            .init()
            .unwrap();
        bring_to_front(&dx);
        let other = OtherWindow::new();
        foreground(other.0);
        // Wineは、前面でなくなってもアクセス権を失わないため、装置を準備し直す。
        dx.re_setup_input_system().unwrap();
        process(&dx);
        let input = (VK_Z, 0x2C);
        send_key(input, NONE);
        let mut seen = false;
        for _ in 0..60 {
            process(&dx);
            seen |= dx.check_hit_key(KeyInput::Z).unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        send_key(input, KEYEVENTF_KEYUP);
        process(&dx);
        assert_eq!(seen, !exclusive);
    }
}

#[test]
fn 右shiftはosの状態も使う() {
    let _lock = common::lock();
    let dx = active();
    bring_to_front(&dx);
    dx.set_use_direct_input_flag(true).unwrap();
    // DirectInputには届かない操作を、OSの状態だけで作る。
    let _keyboard = Keyboard::new(&[VK_RSHIFT, VK_Z]);
    process(&dx);
    let expected = [KeyInput::RShift];
    assert!(dx.hit_key_state_all().unwrap().iter().eq(expected));
}

// ---- 全体 ----

#[test]
fn 準備し直すと状態と履歴を消す() {
    let _lock = common::lock();
    let dx = active();
    let _keyboard = Keyboard::new(&[VK_Z, VK_LBUTTON]);
    click(&dx, WM_LBUTTONDOWN, 1, 1);
    rotate(&dx, WM_MOUSEWHEEL, 120);
    rotate(&dx, WM_MOUSEHWHEEL, 120);
    record_touch(&dx, &[touch(1, (0, 0), TOUCHEVENTF_DOWN, 1)]);
    process(&dx);
    dx.re_setup_input_system().unwrap();

    assert!(dx.hit_key_state_all().unwrap().is_empty());
    assert!(dx.mouse_input().unwrap().is_empty());
    assert_eq!(dx.mouse_input_log(true).unwrap(), None);
    assert_eq!(dx.mouse_input_log2(true).unwrap(), None);
    assert_eq!(dx.mouse_wheel_rot_vol_f(true).unwrap(), 0.0);
    assert_eq!(dx.mouse_h_wheel_rot_vol_f(true).unwrap(), 0.0);
    assert_eq!(dx.touch_input_num().unwrap(), 0);
    assert_eq!(dx.touch_input_log_num().unwrap(), 0);
    assert_eq!(dx.touch_input_down_log_num().unwrap(), 0);

    process(&dx);
    assert!(dx.check_hit_key(KeyInput::Z).unwrap());
    let first = dx.mouse_input_log2(true).unwrap().unwrap();
    assert_eq!(first.log_type, MouseLogType::Down);
}

#[test]
fn 準備し直してもdirect_inputを使う() {
    let _lock = common::lock();
    let dx = active();
    bring_to_front(&dx);
    dx.set_use_direct_input_flag(true).unwrap();
    dx.re_setup_input_system().unwrap();
    press_and_release(&dx, ENTER, NONE, &[KeyInput::Return]);
}

/// 状態や履歴を取得する、すべての関数の結果を調べる。
fn for_each_state(dx: &Dx, check: impl Fn(Result<(), Error>)) {
    check(dx.check_hit_key(KeyInput::Z).map(drop));
    check(dx.hit_key_state_all().map(drop));
    check(dx.hit_key_state_all_ex(&mut HitKeyCounts::new()));
    check(dx.check_hit_key_all(CheckInput::ALL).map(drop));
    check(dx.wait_key().map(drop));
    check(dx.re_setup_input_system());
    check(dx.mouse_input().map(drop));
    check(dx.mouse_point().map(drop));
    for flag in [false, true] {
        check(dx.mouse_wheel_rot_vol(flag).map(drop));
        check(dx.mouse_wheel_rot_vol_f(flag).map(drop));
        check(dx.mouse_h_wheel_rot_vol(flag).map(drop));
        check(dx.mouse_h_wheel_rot_vol_f(flag).map(drop));
        check(dx.mouse_input_log(flag).map(drop));
        check(dx.mouse_input_log2(flag).map(drop));
        check(dx.touch_input_log_one(flag).map(drop));
        check(dx.touch_input_log(1, flag).map(drop));
        check(dx.touch_input_down_log_one(flag).map(drop));
        check(dx.touch_input_down_log(1, flag).map(drop));
        check(dx.touch_input_up_log_one(flag).map(drop));
        check(dx.touch_input_up_log(1, flag).map(drop));
        check(dx.set_use_direct_input_flag(flag));
        check(dx.set_keyboard_not_direct_input_flag(flag));
    }
    check(dx.touch_input_num().map(drop));
    check(dx.touch_input(0).map(drop));
    check(dx.touch_input_log_num().map(drop));
    check(dx.touch_input_down_log_num().map(drop));
    check(dx.touch_input_up_log_num().map(drop));
    check(dx.clear_touch_input_log());
    check(dx.clear_touch_input_down_log());
    check(dx.clear_touch_input_up_log());
    check(dx.set_direct_input_mouse_mode(DirectInputMouseMode::Always));
}

#[test]
fn 入力を使わない設定ではカーソルだけを操作できる() {
    let _lock = common::lock();
    let dx = common::builder()
        .not_input(true)
        .use_direct_input_flag(true)
        .init()
        .unwrap();
    let _keyboard = Keyboard::new(&[VK_LBUTTON]);
    process(&dx);
    click(&dx, WM_LBUTTONDOWN, 1, 1);
    for_each_state(&dx, |result| assert_disabled(result));
    // SAFETY: このスレッドのウィンドウの設定を調べるだけである。
    assert!(!unsafe { IsTouchWindow(hwnd(&dx), None) }.as_bool());

    let client = client_rect(&dx);
    assert_eq!(
        settle_cursor(|| dx.set_mouse_point(3, 4).unwrap()),
        (client.left + 3, client.top + 4)
    );
    dx.set_mouse_disp_flag(false).unwrap();
    assert!(choose_cursor(&dx, HTCLIENT));
    dx.set_valid_mouse_pointer_window_out_client_area_move_flag(true)
        .unwrap();
}

#[test]
fn ウィンドウを使わない設定では入力もカーソルも使えない() {
    let _lock = common::lock();
    let dx = common::builder().not_win(true).init().unwrap();
    process(&dx);
    for_each_state(&dx, |result| assert_window_disabled(result));
    assert_window_disabled(dx.set_mouse_point(0, 0));
    assert_window_disabled(dx.set_mouse_disp_flag(false));
    assert_window_disabled(dx.set_valid_mouse_pointer_window_out_client_area_move_flag(false));
    // 失敗したときは、設定を変えない。
    assert!(dx.mouse_disp_flag());
}

#[test]
fn ウィンドウがなくなった後はウィンドウの操作がエラーになる() {
    let _lock = common::lock();
    let dx = active();
    // SAFETY: このスレッドが作ったウィンドウを破棄する。
    unsafe { DestroyWindow(hwnd(&dx)) }.unwrap();
    assert!(!dx.process_message().unwrap());
    for result in [
        dx.re_setup_input_system(),
        dx.set_use_direct_input_flag(true),
        dx.mouse_point().map(drop),
        dx.set_mouse_point(0, 0),
        dx.set_mouse_disp_flag(false),
        dx.set_valid_mouse_pointer_window_out_client_area_move_flag(false),
    ] {
        assert!(
            matches!(result, Err(Error::Window(WindowError::Destroyed))),
            "{result:?}"
        );
    }
    assert!(dx.mouse_disp_flag());
}
