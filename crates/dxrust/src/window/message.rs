//! メッセージループとウィンドウプロシージャ。

use std::rc::Rc;

use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WAIT_FAILED, WPARAM},
    UI::WindowsAndMessaging::{
        CREATESTRUCTW,
        DefWindowProcW,
        DispatchMessageW,
        GWLP_USERDATA,
        GetWindowLongPtrW,
        MSG,
        MWMO_INPUTAVAILABLE,
        MsgWaitForMultipleObjectsEx,
        PM_REMOVE,
        PeekMessageW,
        QS_ALLINPUT,
        SC_MONITORPOWER,
        SW_HIDE,
        SetWindowLongPtrW,
        ShowWindow,
        TranslateMessage,
        WM_ACTIVATE,
        WM_ACTIVATEAPP,
        WM_CLOSE,
        WM_DESTROY,
        WM_NCCREATE,
        WM_NCDESTROY,
        WM_QUIT,
        WM_SYSCOMMAND,
    },
};

use crate::{Dx, WindowError, app::Inner, error::OsError};

/// 停止中に、次のメッセージを待つ最長の時間(ミリ秒)。
///
/// 停止中も一定の間隔で行う処理(音声や通信など)は、待つ前に行う。
const PAUSE_INTERVAL: u32 = 10;

/// スクリーンセーバーを始める`WM_SYSCOMMAND`。`windows`クレートに定義がない。
const SC_SCREENSAVE: u32 = 0xF140;

/// ウィンドウプロシージャが受け取ったメッセージ。
pub(crate) struct Message {
    pub(crate) hwnd: HWND,
    pub(crate) id: u32,
    pub(crate) wparam: WPARAM,
    /// 指す先の型と有効性は、`id`ごとにWin32が決めている。
    pub(crate) lparam: LPARAM,
}

/// メッセージを処理する関数。`Some`を返すと、その値を結果とし、残りの関数と既定の処理を呼ばない。
type Handler = fn(&Inner, &Message) -> Option<LRESULT>;

/// 先頭から順に呼ぶ処理の一覧。メッセージを扱う作業単位は、ここに1行を追加する。
const HANDLERS: &[Handler] = &[
    #[cfg(feature = "testing")]
    crate::testing::handle_message,
    super::hook::handle_hook,
    super::hook::handle_async_change,
    super::hook::handle_shutdown,
    super::hook::handle_paint,
    super::drag_drop::handle_drop,
    handle_lifecycle,
    handle_activation,
    handle_power,
    super::menu::handle_command,
    super::toolbar::handle_tool_bar,
    super::sizing::handle_sizing,
    super::sizing::handle_frame,
    super::basic::handle_command,
    crate::input::handle_message,
    crate::text_input::handle_message,
];

/// 利用者が用意したウィンドウで、先頭から順に呼ぶ処理の一覧。閉じる操作と、大きさや枠は、利用者に任せる。
const USER_WINDOW_HANDLERS: &[Handler] = &[
    #[cfg(feature = "testing")]
    crate::testing::handle_message,
    super::hook::handle_hook,
    super::hook::handle_shutdown,
    super::hook::handle_paint,
    super::drag_drop::handle_drop,
    handle_activation,
    handle_power,
    crate::input::handle_message,
    crate::text_input::handle_message,
];

fn run_handlers(handlers: &[Handler], inner: &Inner, message: &Message) -> Option<LRESULT> {
    // FFI境界を越えて巻き戻さないように、panicをここで止める。利用者のコールバックがpanicしても、
    // 残りの処理は行う。
    handlers
        .iter()
        .find_map(|handler| inner.panics.catch(|| handler(inner, message)).flatten())
}

/// 利用者が用意したウィンドウのメッセージを処理する。
pub(super) fn handle_user_message(inner: &Inner, message: &Message) -> Option<LRESULT> {
    run_handlers(USER_WINDOW_HANDLERS, inner, message)
}

impl Inner {
    /// `dx`は、`self`を持つ`Dx`。
    pub(super) fn process_message(&self, dx: &Dx) -> Result<bool, WindowError> {
        if self.window.not_win {
            self.process_net_message();
            return Ok(true);
        }
        let result = self.wait_until_active(dx);
        self.graphics.waiting.set(false);
        self.sound.set_paused(false);
        self.movie.set_paused(false);
        result
    }

    /// メッセージを処理し、ウィンドウが非アクティブなら、アクティブになるまで音と動画を止めて待つ。
    /// 終了が決まれば`false`を返す。
    fn wait_until_active(&self, dx: &Dx) -> Result<bool, WindowError> {
        loop {
            if self.window.takes_messages() {
                self.pump_messages();
            }
            self.window.release_retired_tool_bars();
            self.window.keep_hidden();
            self.process_net_message();
            self.update_display_mode()?;
            self.update_menu_display()?;
            self.update_clip();
            self.update_joypad_vibration();
            if self.window.quit.get() {
                return Ok(false);
            }
            let paused = !self.window.active.get() || self.window.is_minimized();
            // 利用者が用意したウィンドウでは、利用者のほかの処理を妨げないように、待たない。
            if self.window.is_user_window()
                || !paused
                || self.window.always_run.get()
                || self.panics.is_pending()
            {
                return Ok(true);
            }
            self.sound.set_paused(true);
            self.movie.set_paused(true);
            self.window.paused.set(true);
            self.show_pause_graph();
            // 待つ間も、非同期読み込みを終わらせる。panicは、次の繰り返しで見つけて、待つのをやめる。
            self.panics.catch(|| dx.process_async_load());
            // SAFETY: ハンドルを渡さず、このスレッドのメッセージだけを待つ。
            let waited = unsafe {
                MsgWaitForMultipleObjectsEx(None, PAUSE_INTERVAL, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
            };
            if waited == WAIT_FAILED {
                return Err(OsError::last("MsgWaitForMultipleObjectsEx").into());
            }
        }
    }

    /// キューにあるメッセージをすべて処理する。
    fn pump_messages(&self) {
        let mut message = MSG::default();
        // SAFETY: `message`は書き込み可能である。
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if message.message == WM_QUIT {
                self.window.quit.set(true);
                return;
            }
            if self.is_dialog_message(&message) {
                continue;
            }
            if self.translate_accelerator(&message) {
                continue;
            }
            // SAFETY: `message`は`PeekMessageW`が設定した値である。
            // `TranslateMessage`の戻り値は、文字に変換したかどうかで、失敗ではない。
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

/// メインウィンドウのウィンドウプロシージャ。
///
/// # Safety
///
/// `create_window`が作ったウィンドウに対して、OSだけが呼ぶ。`WM_NCCREATE`の`lparam`は正しくなければならない。
pub(super) unsafe extern "system" fn window_proc(
    hwnd: HWND,
    id: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // 作成後に偽の`WM_NCCREATE`が届いても、対応を書き換えない。
    // SAFETY: ユーザーデータを読むだけである。
    let creating = id == WM_NCCREATE && unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } == 0;
    if creating {
        // SAFETY: `WM_NCCREATE`の`lparam`は、有効な`CREATESTRUCTW`を指す。
        // `lpCreateParams`は、`create_window`が渡した`Inner`のアドレスである。
        unsafe {
            let create = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
    }

    // SAFETY: このウィンドウのユーザーデータには、0か、`Inner`のアドレスだけを設定する。
    let inner = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Inner;
    let mut result = None;
    if !inner.is_null() {
        // SAFETY: アドレスは`Rc::as_ptr`で得たもので、`Inner`の解放前に`destroy_window`か
        // `WM_NCDESTROY`が0に戻すため、参照先は生きている。処理中に`Dx`が破棄されても
        // 解放されないように、参照数を増やしてから使う。
        let inner = unsafe {
            Rc::increment_strong_count(inner);
            Rc::from_raw(inner)
        };
        if creating {
            inner.window.hwnd.set(Some(hwnd));
        }
        let message = Message {
            hwnd,
            id,
            wparam,
            lparam,
        };
        let window = &inner.window;
        window.proc_depth.update(|depth| depth + 1);
        // panicは、処理ごとに捕捉される。
        result = run_handlers(HANDLERS, &inner, &message);
        window.proc_depth.update(|depth| depth - 1);
        if id == WM_NCDESTROY {
            window.hwnd.set(None);
            // `WM_DESTROY`の後で、利用者の関数が加えたものを解放する。
            window.detach_menu(hwnd);
            window.destroy_tool_bars();
            // SAFETY: 破棄されるウィンドウとの対応を消すだけである。
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
        }
    }
    // SAFETY: OSから受け取った引数をそのまま渡す。
    result.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, id, wparam, lparam) })
}

fn handle_lifecycle(inner: &Inner, message: &Message) -> Option<LRESULT> {
    let window = &inner.window;
    match message.id {
        WM_CLOSE => {
            window.user_close_requested.set(true);
            if window.user_close_enabled.get() {
                window.quit.set(true);
                // 描画が参照しているため、ウィンドウの破棄は終了処理で行い、ここでは隠す。
                // SAFETY: 処理中のメッセージの宛先なので、有効なウィンドウである。
                // 戻り値は以前の表示状態で、失敗ではない。
                let _ = unsafe { ShowWindow(message.hwnd, SW_HIDE) };
            }
            Some(LRESULT(0))
        }
        WM_DESTROY => {
            window.quit.set(true);
            window.detach_menu(message.hwnd);
            window.destroy_tool_bars();
            None
        }
        _ => None,
    }
}

fn handle_activation(inner: &Inner, message: &Message) -> Option<LRESULT> {
    let low = message.wparam.0 & 0xFFFF;
    let high = (message.wparam.0 >> 16) & 0xFFFF;
    let active = match message.id {
        // 上位16ビットが0でなければ、最小化されている。
        WM_ACTIVATE => low != 0 && high == 0,
        WM_ACTIVATEAPP if message.wparam.0 == 0 => false,
        _ => return None,
    };
    if inner.window.active.replace(active) != active {
        inner.active_state_changed(active);
        if active {
            inner.request_ime_reopen();
        }
    }
    None
}

/// 実行中は、スクリーンセーバーと画面の省電力を始めない。
fn handle_power(_: &Inner, message: &Message) -> Option<LRESULT> {
    starts_power_saving(message.id, message.wparam.0).then_some(LRESULT(0))
}

/// スクリーンセーバーか画面の省電力を始めるメッセージかを調べる。
fn starts_power_saving(id: u32, wparam: usize) -> bool {
    // 下位4ビットはOSが内部で使う。
    let command = (wparam & 0xFFF0) as u32;
    id == WM_SYSCOMMAND && matches!(command, SC_SCREENSAVE | SC_MONITORPOWER)
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::{SC_CLOSE, WM_COMMAND};

    use super::*;

    #[test]
    fn 省電力を始めるメッセージを見分ける() {
        // SC_SCREENSAVE、下位4ビットを使ったSC_SCREENSAVE、SC_MONITORPOWER
        for wparam in [0xF140, 0xF14F, 0xF170] {
            assert!(starts_power_saving(WM_SYSCOMMAND, wparam), "{wparam:#X}");
            assert!(!starts_power_saving(WM_COMMAND, wparam), "{wparam:#X}");
        }
        for wparam in [SC_CLOSE as usize, 0xF130, 0xF150, 0] {
            assert!(!starts_power_saving(WM_SYSCOMMAND, wparam), "{wparam:#X}");
        }
    }
}
