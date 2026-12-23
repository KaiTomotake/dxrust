//! ほかのアプリへ切り替えるキー操作の無効化。

use std::cell::Cell;

use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState,
            VIRTUAL_KEY,
            VK_CONTROL,
            VK_ESCAPE,
            VK_F4,
            VK_MENU,
            VK_TAB,
        },
        WindowsAndMessaging::{
            CallNextHookEx,
            GetForegroundWindow,
            HC_ACTION,
            HHOOK,
            KBDLLHOOKSTRUCT,
            LLKHF_ALTDOWN,
            LLKHF_UP,
            SetWindowsHookExW,
            UnhookWindowsHookEx,
            WH_KEYBOARD_LL,
        },
    },
};

use super::instance;
use crate::{WindowError, error::OsResultExt as _};

thread_local! {
    /// キー操作を止める間、前面にあるかを調べるウィンドウ。フックは、設定したスレッドで呼ばれる。
    static TARGET: Cell<Option<HWND>> = const { Cell::new(None) };
}

/// 有効な間、切り替えのキー操作を止めるフック。破棄すると外す。
pub(super) struct TaskSwitchBlock(HHOOK);

impl TaskSwitchBlock {
    /// フックを設定する。`window`が前面にある間だけ、キー操作を止める。
    pub(super) fn new(window: HWND) -> Result<Self, WindowError> {
        let instance = instance()?;
        // SAFETY: `keyboard_proc`は、このプロセスが終わるまで有効な関数である。
        let hook =
            unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(instance), 0) }
                .os("SetWindowsHookExW")?;
        TARGET.set(Some(window));
        Ok(Self(hook))
    }
}

impl Drop for TaskSwitchBlock {
    fn drop(&mut self) {
        TARGET.set(None);
        // 失敗するのは、OSがすでにフックを外しているときだけなので、無視する。
        // SAFETY: `new`で得たフックで、ここで1回だけ外す。
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

/// 対象のウィンドウが前面にあるかを調べる。
///
/// キー操作はOS全体に影響するため、通知から記録したアクティブ状態ではなく、OSの状態を使う。
fn is_target_foreground() -> bool {
    // SAFETY: 前面のウィンドウを調べるだけで、前提条件はない。
    TARGET
        .get()
        .is_some_and(|target| unsafe { GetForegroundWindow() } == target)
}

/// # Safety
///
/// `WH_KEYBOARD_LL`のフックとして、OSだけが呼ぶ。
unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && is_target_foreground() {
        // SAFETY: `HC_ACTION`のとき、`lparam`は有効な`KBDLLHOOKSTRUCT`を指す。
        let key = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        // 離した通知は止めない。押した後に前面のウィンドウが変わると、キーが押されたままになるため。
        let up = key.flags.contains(LLKHF_UP);
        // 送り元によっては`LLKHF_ALTDOWN`が付かないため、キーの状態も調べる。
        let alt = key.flags.contains(LLKHF_ALTDOWN) || is_pressed(VK_MENU);
        if !up && switches_task(key.vkCode, alt, is_pressed(VK_CONTROL)) {
            return LRESULT(1);
        }
    }
    // SAFETY: OSから受け取った引数をそのまま渡す。
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn is_pressed(key: VIRTUAL_KEY) -> bool {
    // SAFETY: キーの状態を調べるだけである。最上位ビットが、押されているかを表す。
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

/// Alt+Tab、Alt+Esc、Ctrl+Esc、Alt+F4かを調べる。
fn switches_task(key: u32, alt: bool, control: bool) -> bool {
    let is = |code: u16| key == u32::from(code);
    (alt && (is(VK_TAB.0) || is(VK_ESCAPE.0) || is(VK_F4.0))) || (control && is(VK_ESCAPE.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    // 期待値は、原典の`LowLevelKeyboardProc`の条件。
    #[test]
    fn 切り替えのキー操作を見分ける() {
        const TAB: u32 = 0x09;
        const ESCAPE: u32 = 0x1B;
        const F4: u32 = 0x73;
        const SPACE: u32 = 0x20;
        for (key, alone, alt, control) in [
            (TAB, false, true, false),
            (ESCAPE, false, true, true),
            (F4, false, true, false),
            (SPACE, false, false, false),
        ] {
            assert_eq!(switches_task(key, false, false), alone, "{key:#X}");
            assert_eq!(switches_task(key, true, false), alt, "{key:#X}");
            assert_eq!(switches_task(key, false, true), control, "{key:#X}");
        }
    }
}
