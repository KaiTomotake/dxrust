//! 利用者が用意したウィンドウを使うための処理。

use std::{cell::RefCell, rc::Rc};

use dxrust_core::Error as CoreError;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        CallWindowProcW,
        DefWindowProcW,
        GWL_EXSTYLE,
        GWLP_WNDPROC,
        GetClientRect,
        GetWindowLongPtrW,
        GetWindowThreadProcessId,
        IsWindow,
        SetWindowLongPtrW,
        WM_NCDESTROY,
        WM_PAINT,
        WM_SYSCHAR,
        WNDPROC,
        WS_EX_ACCEPTFILES,
    },
};

use super::{
    WindowConfig,
    WindowState,
    message::{self, Message},
    to_rect,
    validate_screen_size,
};
use crate::{DxBuilder, Error, OsError, WindowError, app::Inner, error::OsResultExt as _};

/// 利用者が用意したウィンドウの設定。ハンドルは、`DxBuilder`を`Send`のままにするため、数値で持つ。
#[derive(Debug, Clone, Copy)]
pub(super) struct UserWindowConfig {
    pub(super) hwnd: Option<isize>,
    pub(super) child: Option<isize>,
    /// ライブラリがメッセージを取り出すか。
    pub(super) processes_message: bool,
}

impl Default for UserWindowConfig {
    fn default() -> Self {
        Self {
            hwnd: None,
            child: None,
            processes_message: true,
        }
    }
}

impl UserWindowConfig {
    pub(super) fn hwnd(&self) -> Option<HWND> {
        self.hwnd.map(|hwnd| HWND(hwnd as *mut _))
    }

    /// 描画画面を表示する、メインウィンドウ以外のウィンドウ。
    pub(super) fn child(&self) -> Option<HWND> {
        self.child.map(|hwnd| HWND(hwnd as *mut _))
    }
}

/// ウィンドウがなければ`Error`にする。
pub(crate) fn check_window(hwnd: HWND) -> Result<(), WindowError> {
    // SAFETY: ハンドルを調べるだけである。
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return Err(WindowError::InvalidHandle);
    }
    Ok(())
}

/// `hwnd`のクライアント領域の大きさを返す。
pub(crate) fn client_size_of(hwnd: HWND) -> Result<(u32, u32), OsError> {
    let mut rect = RECT::default();
    // SAFETY: `rect`は書き込み可能で、呼び出しの間だけ使われる。
    unsafe { GetClientRect(hwnd, &mut rect) }.os("GetClientRect")?;
    let rect = to_rect(rect);
    Ok((rect.width(), rect.height()))
}

impl WindowConfig {
    /// 利用者が用意したウィンドウを使うときの設定にする。使わないときは何もしない。
    pub(crate) fn resolve_user_window(&mut self) -> Result<(), Error> {
        let config = self.user_window;
        let Some(hwnd) = config.hwnd().filter(|_| !self.not_win) else {
            if config.child.is_some() && !self.not_win {
                let reason = "`user_window`も設定してください";
                return Err(CoreError::invalid_argument("user_child_window", reason).into());
            }
            return Ok(());
        };
        check_window(hwnd)?;
        // SAFETY: どちらも番号を得るだけである。
        if unsafe { GetWindowThreadProcessId(hwnd, None) != GetCurrentThreadId() } {
            let reason = "`init`を呼ぶスレッドが作ったウィンドウが必要です";
            return Err(CoreError::invalid_argument("user_window", reason).into());
        }
        let display = config.child().unwrap_or(hwnd);
        check_window(display)?;
        self.window_mode = true;
        self.fit_screen = true;
        self.borderless = false;
        self.minimized = false;
        self.visible = true;
        self.extend_rate = Some((1.0, 1.0));
        self.client_size = None;
        if self.screen_size.is_none() {
            let (width, height) = client_size_of(display).map_err(WindowError::from)?;
            validate_screen_size(width, height)?;
            self.screen_size = Some((width, height));
        }
        Ok(())
    }
}

impl WindowState {
    pub(crate) fn is_user_window(&self) -> bool {
        self.user_window.hwnd.is_some()
    }

    /// ライブラリが、メッセージをキューから取り出すか。
    pub(super) fn takes_messages(&self) -> bool {
        !self.is_user_window() || self.user_window.processes_message
    }

    /// ライブラリが作ったウィンドウのハンドルを返す。利用者が用意したウィンドウなら`Error`にする。
    pub(super) fn library_hwnd(&self) -> Result<HWND, WindowError> {
        let hwnd = self.hwnd()?;
        if self.is_user_window() {
            return Err(WindowError::UserWindow);
        }
        Ok(hwnd)
    }

    /// 描画画面を表示するウィンドウのハンドルを返す。
    pub(crate) fn display_hwnd(&self) -> Result<HWND, WindowError> {
        let hwnd = self.hwnd()?;
        Ok(self.user_window.child().unwrap_or(hwnd))
    }
}

/// `user_window_proc`が受け取るウィンドウ。
#[derive(Clone, Copy)]
struct Hooked {
    hwnd: HWND,
    /// 利用者のウィンドウプロシージャ。
    original: WNDPROC,
    /// 終了した後は、ヌルポインター。
    inner: *const Inner,
}

thread_local! {
    /// ウィンドウプロシージャを替えたウィンドウ。利用者のウィンドウの`GWLP_USERDATA`は、利用者が使う。
    static HOOKED: RefCell<Vec<Hooked>> = const { RefCell::new(Vec::new()) };
}

fn find_hooked(hwnd: HWND) -> Option<Hooked> {
    HOOKED
        .try_with(|hooked| hooked.borrow().iter().find(|it| it.hwnd == hwnd).copied())
        .ok()
        .flatten()
}

fn remove_hooked(hwnd: HWND) {
    // スレッドの終了処理の間に呼ばれたときは、何もしなくてよい。
    let _ = HOOKED.try_with(|hooked| hooked.borrow_mut().retain(|it| it.hwnd != hwnd));
}

fn window_proc_of(hwnd: HWND) -> isize {
    // SAFETY: 値を読むだけで、無効なハンドルでは0が返る。
    unsafe { GetWindowLongPtrW(hwnd, GWLP_WNDPROC) }
}

impl Inner {
    /// 利用者のウィンドウのメッセージを、ライブラリも受け取るようにする。
    pub(super) fn attach_user_window(self: &Rc<Self>, hwnd: HWND) -> Result<(), WindowError> {
        let inner = Rc::as_ptr(self);
        self.window.hwnd.set(Some(hwnd));
        // SAFETY: 値を読むだけである。
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        let accepts_files = style & WS_EX_ACCEPTFILES.0 != 0;
        self.window.accepted_files.set(accepts_files);
        let reused = HOOKED.with_borrow_mut(|hooked| {
            // 前に使ったときに、ほかの処理がさらにプロシージャを替えていて、戻せなかった場合に残っている。
            let old = hooked.iter_mut().find(|it| it.hwnd == hwnd);
            old.map(|old| old.inner = inner).is_some()
        });
        if reused {
            return Ok(());
        }
        let original = window_proc_of(hwnd);
        if original == 0 {
            return Err(OsError::last("GetWindowLongPtrW").into());
        }
        // SAFETY: `original`は、OSから得た、このウィンドウのプロシージャを表す0でない値で、`CallWindowProcW`だけに渡す。
        let proc = unsafe { std::mem::transmute::<isize, WNDPROC>(original) };
        HOOKED.with_borrow_mut(|hooked| {
            hooked.push(Hooked {
                hwnd,
                original: proc,
                inner,
            });
        });
        // SAFETY: このスレッドのウィンドウのプロシージャを、同じ呼び出し規約の関数に替える。
        // 受け取るために必要な情報は、上で登録した。
        let old = unsafe {
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, user_window_proc as *const () as isize)
        };
        if old == 0 {
            let error = OsError::last("SetWindowLongPtrW");
            remove_hooked(hwnd);
            return Err(error.into());
        }
        Ok(())
    }

    /// 利用者のウィンドウを、使う前の状態に戻す。
    pub(super) fn detach_user_window(&self) {
        self.release_window_rgn();
        self.unregister_touch_window();
        // ウィンドウがなければ、戻す必要もない。
        let _ = self.set_drag_file_valid(self.window.accepted_files.get());
        let Some(hwnd) = self.window.hwnd.take() else {
            return;
        };
        let Some(hooked) = find_hooked(hwnd) else {
            return;
        };
        if window_proc_of(hwnd) == user_window_proc as *const () as isize {
            let original = hooked.original.map_or(0, |proc| proc as *const () as isize);
            // SAFETY: このスレッドのウィンドウのプロシージャを、替える前の値に戻す。
            unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, original) };
            remove_hooked(hwnd);
        } else {
            // 後からほかの処理がプロシージャを替えていると、そこから呼ばれ続けるため、素通しする状態で残す。
            HOOKED.with_borrow_mut(|hooked| {
                for it in hooked.iter_mut().filter(|it| it.hwnd == hwnd) {
                    it.inner = std::ptr::null();
                }
            });
        }
    }
}

/// 利用者が用意したウィンドウのウィンドウプロシージャ。ライブラリの処理の後に、利用者のプロシージャを呼ぶ。
///
/// # Safety
///
/// `attach_user_window`が設定したウィンドウに対して、OSだけが呼ぶ。
unsafe extern "system" fn user_window_proc(
    hwnd: HWND,
    id: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(hooked) = find_hooked(hwnd) else {
        // SAFETY: OSから受け取った引数をそのまま渡す。
        return unsafe { DefWindowProcW(hwnd, id, wparam, lparam) };
    };
    let inner = (!hooked.inner.is_null()).then(|| {
        // SAFETY: アドレスは`Rc::as_ptr`で得たもので、`Inner`の解放前に`detach_user_window`が消すため、
        // 参照先は生きている。処理中に`Dx`が破棄されても解放されないように、参照数を増やしてから使う。
        unsafe {
            Rc::increment_strong_count(hooked.inner);
            Rc::from_raw(hooked.inner)
        }
    });
    let message = Message {
        hwnd,
        id,
        wparam,
        lparam,
    };
    if let Some(inner) = &inner
        && let Some(result) = message::handle_user_message(inner, &message)
        // 利用者のウィンドウのメニューやキー操作を妨げない。
        && id != WM_SYSCHAR
    {
        return result;
    }
    // SAFETY: 替える前のプロシージャに、OSから受け取った引数をそのまま渡す。
    let result = unsafe { CallWindowProcW(hooked.original, hwnd, id, wparam, lparam) };
    if id == WM_NCDESTROY {
        remove_hooked(hwnd);
    }
    if let Some(inner) = &inner {
        // 利用者のプロシージャの中で、`Dx`が終了していることもある。
        if inner.window.hwnd.get() == Some(hwnd) {
            match id {
                WM_PAINT => {
                    inner.panics.catch(|| inner.repaint_user_window());
                }
                WM_NCDESTROY => {
                    inner.window.hwnd.set(None);
                    inner.window.quit.set(true);
                }
                _ => {}
            }
        }
    }
    result
}

/// 利用者が用意したウィンドウを使う設定です。
impl DxBuilder {
    /// ライブラリがウィンドウを作る代わりに、`hwnd`をメインウィンドウとして使います。`SetUserWindow`に当たります。
    ///
    /// [`DxBuilder::init`]を呼ぶスレッドが作ったウィンドウが必要です。必ずウィンドウモードになり、描画画面の大きさは、
    /// [`DxBuilder::graph_mode`]を設定していなければ、`init`のときのクライアント領域と同じになります。
    ///
    /// ウィンドウの大きさ、位置、様式、表示状態は変えません。これらの設定は無視し、[`Dx`](crate::Dx)の関数は
    /// [`WindowError::UserWindow`]を返します。クライアント領域の大きさが変わると、縦横比を保って拡大します。
    /// 非アクティブでも、[`Dx::process_message`](crate::Dx::process_message)の中で待ちません。
    ///
    /// 終了すると、ウィンドウを使う前の状態に戻します。ただし、[`Dx::set_window_rgn`](crate::Dx::set_window_rgn)などで
    /// 形を変えたときは、四角形に戻します。ウィンドウは破棄しません。先にウィンドウが破棄されると、
    /// [`Dx::process_message`](crate::Dx::process_message)が`false`を返します。
    ///
    /// ウィンドウのメッセージは、ライブラリが先に処理してから、元のウィンドウプロシージャに渡します。
    /// IMEやドロップされたファイルなど、ライブラリが使ったメッセージは渡しません。
    /// `init`の後に、ほかの処理がウィンドウプロシージャを替えるときは、替える前のプロシージャに渡し続けてください。
    #[doc(alias = "SetUserWindow")]
    pub fn user_window(mut self, hwnd: HWND) -> Self {
        self.window.user_window.hwnd = Some(hwnd.0 as isize);
        self
    }

    /// [`DxBuilder::user_window`]のウィンドウの代わりに、描画画面を表示するウィンドウを設定します。
    /// `SetUserChildWindow`に当たります。
    ///
    /// ふつうは、[`DxBuilder::user_window`]の子ウィンドウを渡します。メッセージは受け取りません。
    /// [`DxBuilder::user_window`]を設定しなければ、[`DxBuilder::init`]が`Error`を返します。
    #[doc(alias = "SetUserChildWindow")]
    pub fn user_child_window(mut self, hwnd: HWND) -> Self {
        self.window.user_window.child = Some(hwnd.0 as isize);
        self
    }

    /// [`DxBuilder::user_window`]を使うときに、[`Dx::process_message`](crate::Dx::process_message)が、
    /// メッセージをキューから取り出して処理するかを設定します。`SetUserWindowMessageProcessDXLibFlag`に当たります。
    ///
    /// 既定値は`true`です。`false`にすると、利用者がメッセージループを用意します。
    /// その場合も、入力などを更新するために、[`Dx::process_message`](crate::Dx::process_message)を呼んでください。
    #[doc(alias = "SetUserWindowMessageProcessDXLibFlag")]
    pub fn user_window_message_process_dx_lib_flag(mut self, process: bool) -> Self {
        self.window.user_window.processes_message = process;
        self
    }
}
