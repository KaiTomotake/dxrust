//! マウスカーソルの位置、表示、移動の制限。

use windows::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, LPARAM, LRESULT, POINT, RECT, WPARAM},
    UI::WindowsAndMessaging::{
        ClipCursor,
        GetClipCursor,
        GetCursorPos,
        GetForegroundWindow,
        HTCLIENT,
        SendMessageW,
        SetCursor,
        SetCursorPos,
        WM_MOUSEMOVE,
        WM_SETCURSOR,
        WindowFromPoint,
    },
};

use crate::{
    Dx,
    Error,
    InputError,
    Rect,
    app::Inner,
    error::{OsError, OsResultExt as _},
    window::{Message, to_rect, to_win32},
};

/// ライブラリが設定した、カーソルの移動の制限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Clip {
    /// 設定しようとした矩形。
    wanted: Rect,
    /// OSが実際に設定した矩形。ディスプレイの外は除かれる。
    actual: Rect,
}

/// カーソルの位置を画面座標で返す。
///
/// ロック画面や、管理者の許可を求める画面を表示している間は、カーソルに触れられない。その間もゲームを
/// 続けられるように、失敗ではなく`None`にする。
pub(crate) fn cursor_position() -> Result<Option<(i32, i32)>, InputError> {
    let mut point = POINT::default();
    // SAFETY: `point`は書き込み可能である。
    let result = unsafe { GetCursorPos(&mut point) };
    Ok(accessible(result, "GetCursorPos")?.map(|()| (point.x, point.y)))
}

/// 画面に触れられないことを表す失敗を、`None`にする。
fn accessible<T>(
    result: windows::core::Result<T>,
    operation: &'static str,
) -> Result<Option<T>, OsError> {
    match result.os(operation) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.code() == ERROR_ACCESS_DENIED.to_hresult().0 => Ok(None),
        Err(error) => Err(error),
    }
}

fn clip_rect() -> Option<Rect> {
    let mut rect = RECT::default();
    // SAFETY: `rect`は書き込み可能である。
    unsafe { GetClipCursor(&mut rect) }.ok()?;
    Some(to_rect(rect))
}

impl Inner {
    /// カーソルの位置を、描画画面の座標で返す。取得できない間は、最後に得た位置を返す。
    pub(super) fn mouse_point(&self) -> Result<(i32, i32), Error> {
        if let Some(view) = self.window.image_view()?
            && let Some(position) = cursor_position()?
        {
            self.input.mouse_point.set(view.desktop_to_screen(position));
        }
        Ok(self.input.mouse_point.get())
    }

    fn set_mouse_point(&self, x: i32, y: i32) -> Result<(), Error> {
        let Some(view) = self.window.image_view()? else {
            return Ok(());
        };
        let (x, y) = view.screen_to_desktop((x, y));
        // SAFETY: カーソルを動かすだけで、前提条件はない。
        let result = unsafe { SetCursorPos(x, y) };
        accessible(result, "SetCursorPos").map_err(InputError::from)?;
        Ok(())
    }

    /// カーソルがクライアント領域の中にあるか。
    pub(super) fn is_mouse_in_client(&self) -> Result<bool, Error> {
        if self.window.is_minimized() {
            return Ok(false);
        }
        let client = self.window.client_rect()?;
        Ok(cursor_position()?.is_some_and(|position| client.contains_point(position)))
    }

    fn is_mouse_visible(&self) -> bool {
        self.input
            .mouse_visible
            .get()
            .unwrap_or_else(|| self.window.window_mode())
    }

    /// クライアント領域でカーソルを隠す。枠の上では、大きさを変える操作のために表示する。
    pub(super) fn handle_cursor(&self, message: &Message) -> Option<LRESULT> {
        let in_client = message.id == WM_SETCURSOR
            && message.wparam.0 == message.hwnd.0 as usize
            && message.lparam.0 as u32 & 0xFFFF == HTCLIENT;
        let shows_menu = !self.input.ignores_menu.get() && self.window.shows_menu();
        if !in_client || self.is_mouse_visible() || shows_menu {
            return None;
        }
        // SAFETY: カーソルを消すだけで、前提条件はない。
        unsafe { SetCursor(None) };
        Some(LRESULT(1))
    }

    fn set_mouse_visible(&self, visible: bool) -> Result<(), Error> {
        self.window.hwnd()?;
        self.input.mouse_visible.set(Some(visible));
        self.refresh_cursor()
    }

    fn set_mouse_ignores_menu(&self, ignores: bool) -> Result<(), Error> {
        self.window.hwnd()?;
        self.input.ignores_menu.set(ignores);
        self.refresh_cursor()
    }

    /// カーソルを表示するかを決め直す。
    fn refresh_cursor(&self) -> Result<(), Error> {
        let hwnd = self.window.hwnd()?;
        // カーソルが動かなくても反映されるように、カーソルを選び直す。
        let Some((x, y)) = cursor_position()? else {
            return Ok(());
        };
        // SAFETY: 位置を渡し、ウィンドウを調べるだけである。
        let is_over = unsafe { WindowFromPoint(POINT { x, y }) } == hwnd;
        if is_over && self.window.client_rect()?.contains_point((x, y)) {
            let lparam = (WM_MOUSEMOVE << 16 | HTCLIENT) as isize;
            // SAFETY: このスレッドのウィンドウに、ポインターを含まないメッセージを送る。
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_SETCURSOR,
                    Some(WPARAM(hwnd.0 as usize)),
                    Some(LPARAM(lparam)),
                )
            };
        }
        Ok(())
    }

    /// 今、カーソルを閉じ込める矩形を返す。閉じ込めないときは`None`。
    fn wanted_clip(&self) -> Option<Rect> {
        if !self.input.confine_mouse.get() {
            return None;
        }
        // ほかのアプリの操作を妨げないように、記録したアクティブ状態ではなく、OSの状態を使う。
        let hwnd = self.window.hwnd().ok()?;
        // SAFETY: 前面のウィンドウを調べるだけで、前提条件はない。
        if unsafe { GetForegroundWindow() } != hwnd || self.window.is_minimized() {
            return None;
        }
        self.window
            .mouse_area()
            .ok()
            .filter(|area| !area.is_empty())
    }

    /// カーソルの移動の制限を、今の設定とウィンドウの状態に合わせる。
    ///
    /// カーソルに触れられない間は失敗する。次に呼ばれたときにやり直すため、失敗は伝えない。
    pub(crate) fn update_clip(&self) {
        let current = self.input.clip.get();
        let Some(wanted) = self.wanted_clip() else {
            self.input.clip.set(None);
            // ほかのアプリが設定した制限は、解除しない。
            if current.is_some_and(|clip| clip_rect() == Some(clip.actual)) {
                // SAFETY: 制限を解除するだけで、前提条件はない。
                let _ = unsafe { ClipCursor(None) };
            }
            return;
        };
        if current.is_some_and(|clip| clip.wanted == wanted && clip_rect() == Some(clip.actual)) {
            return;
        }
        // 原典と同じく、カーソルが中に入ってから閉じ込める。閉じ込めた後は、ウィンドウの移動に合わせる。
        let is_inside =
            matches!(cursor_position(), Ok(Some(position)) if wanted.contains_point(position));
        if current.is_none() && !is_inside {
            return;
        }
        // SAFETY: `RECT`は、呼び出しの間有効である。
        if unsafe { ClipCursor(Some(&to_win32(wanted))) }.is_ok()
            && let Some(actual) = clip_rect()
        {
            self.input.clip.set(Some(Clip { wanted, actual }));
        }
    }
}

/// マウスカーソルの関数です。
///
/// [`Dx::mouse_disp_flag`]のほかは、ウィンドウを使わない設定のときに
/// [`WindowError::Disabled`](crate::WindowError::Disabled)を返します。
impl Dx {
    /// マウスカーソルの位置(x, y)を、描画画面の座標で返します。`GetMousePoint`に当たります。
    ///
    /// ウィンドウの拡大や、フルスクリーンでの表示位置を考慮します。描画画面の外にあるときは、負の値や、
    /// 画面の大きさ以上の値になります。
    ///
    /// ウィンドウを最小化している間と、ロック画面などを表示している間は、最後に得た位置を返します。
    /// まだ一度も得ていなければ(0, 0)です。
    ///
    /// # Errors
    ///
    /// - 入力を使わない設定のときと、取得に失敗したときは[`Error::Input`]。
    /// - ウィンドウがないときは[`Error::Window`]。
    pub fn mouse_point(&self) -> Result<(i32, i32), Error> {
        let inner = self.enter();
        inner.input()?;
        inner.mouse_point()
    }

    /// マウスカーソルを、描画画面の座標で指定した位置に動かします。`SetMousePoint`に当たります。
    ///
    /// 描画画面の外を指定すると、最も近い端に動かします。ウィンドウを最小化している間と、ロック画面などを
    /// 表示している間は、何もしません。動かした直後に、Windowsがカーソルを元の位置に戻すことがまれにあります。
    ///
    /// # Errors
    ///
    /// - 動かせないときは[`Error::Input`]。
    /// - ウィンドウがないときは[`Error::Window`]。
    pub fn set_mouse_point(&self, x: i32, y: i32) -> Result<(), Error> {
        self.enter().set_mouse_point(x, y)
    }

    /// マウスカーソルを表示するかを設定します。`SetMouseDispFlag`に当たります。
    ///
    /// 設定しなければ、ウィンドウモードでは表示し、フルスクリーンでは隠します。一度設定すると、
    /// どちらのモードでもその設定に従います。隠すのは、クライアント領域の中だけです。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときは[`Error::Window`]、すぐに反映できないときは[`Error::Input`]を返します。
    pub fn set_mouse_disp_flag(&self, visible: bool) -> Result<(), Error> {
        let result = self.enter().set_mouse_visible(visible);
        self.enter();
        result
    }

    /// メニューを表示していても、[`Dx::set_mouse_disp_flag`]の設定のとおりにカーソルを隠すかを設定します。
    /// `SetMouseDispIgnoreMenuFlag`に当たります。
    ///
    /// 既定値は`false`で、メニュー([`Dx::add_menu_item`])をウィンドウに表示している間は、設定によらず、
    /// カーソルを表示します。
    ///
    /// # Errors
    ///
    /// [`Dx::set_mouse_disp_flag`]と同じです。
    #[doc(alias = "SetMouseDispIgnoreMenuFlag")]
    pub fn set_mouse_disp_ignore_menu_flag(&self, ignore: bool) -> Result<(), Error> {
        let result = self.enter().set_mouse_ignores_menu(ignore);
        self.enter();
        result
    }

    /// マウスカーソルを表示する設定かを返します。`GetMouseDispFlag`に当たります。
    ///
    /// メニューを表示しているためにカーソルを表示していても、設定した値を返します。
    pub fn mouse_disp_flag(&self) -> bool {
        self.enter().is_mouse_visible()
    }

    /// マウスカーソルが、クライアント領域の外へ出られるかを設定します。
    /// `SetValidMousePointerWindowOutClientAreaMoveFlag`に当たります。
    ///
    /// 既定値は`true`です。`false`にすると、ウィンドウが前面にある間、カーソルがクライアント領域に入ると、
    /// 外へ出られなくなります。ツールバーと、フルスクリーンで表示しているメニューの上には動かせます。ほかのウィンドウに切り替えるか、最小化すると、出られるようになります。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときは[`Error::Window`]を返します。
    pub fn set_valid_mouse_pointer_window_out_client_area_move_flag(
        &self,
        valid: bool,
    ) -> Result<(), Error> {
        let inner = self.enter();
        inner.window.hwnd()?;
        inner.input.confine_mouse.set(!valid);
        inner.update_clip();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use windows::core::{Error, HRESULT};

    use super::*;

    #[test]
    fn 画面に触れられない失敗だけを無視する() {
        assert_eq!(accessible(Ok(3), "操作"), Ok(Some(3)));
        // ERROR_ACCESS_DENIED
        let denied = Error::from_hresult(HRESULT(0x8007_0005_u32 as i32));
        assert_eq!(accessible::<()>(Err(denied), "操作"), Ok(None));
        // ERROR_INVALID_PARAMETER
        let code = 0x8007_0057_u32 as i32;
        let invalid = Error::from_hresult(HRESULT(code));
        let error = accessible::<()>(Err(invalid), "操作").unwrap_err();
        assert_eq!(error.code(), code);
    }
}
