//! 実際の入力を送り、前面のウィンドウとカーソルが落ち着くまで待つ処理。

use std::time::{Duration, Instant};

use dxrust::windows::Win32::{
    Foundation::{HWND, POINT},
    UI::{
        Input::KeyboardAndMouse::{
            INPUT,
            INPUT_0,
            INPUT_MOUSE,
            MOUSE_EVENT_FLAGS,
            MOUSEINPUT,
            SendInput,
        },
        WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, SetForegroundWindow},
    },
};

/// 実際の入力を1つ送る。
pub fn send_input(input: INPUT) {
    // SAFETY: `input`は有効で、大きさも正しい。
    assert_eq!(unsafe { SendInput(&[input], size_of::<INPUT>() as i32) }, 1);
}

/// 実際のマウスの操作を送る。
pub fn send_mouse(flags: MOUSE_EVENT_FLAGS, data: i32) {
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

/// ウィンドウを前面に出し、落ち着くまで待つ。
pub fn foreground(window: HWND) {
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

/// カーソルの、画面の座標での位置。
pub fn cursor() -> (i32, i32) {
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
pub fn settle_cursor(operation: impl Fn()) -> (i32, i32) {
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
