//! 利用者のコールバックと、メッセージの特別な扱い。

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::ValidateRect,
        System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy},
        UI::WindowsAndMessaging::{
            IsDialogMessageW,
            MSG,
            SIZE_MAXIMIZED,
            WM_DESTROY,
            WM_ENDSESSION,
            WM_NCDESTROY,
            WM_PAINT,
            WM_SIZE,
            WM_SYSCHAR,
        },
    },
    core::PCWSTR,
};

use super::{WindowState, message::Message, placement::Position, wide};
use crate::{Dx, Error, WindowError, app::Inner};

/// メッセージを受け取る、利用者の関数。
type WinProcHook = Rc<dyn Fn(HWND, u32, WPARAM, LPARAM) -> Option<LRESULT>>;

type Callback = Rc<dyn Fn()>;

/// シャットダウンの前に呼ぶ関数と、その間に表示する文字列。
#[derive(Clone)]
struct ShutdownCallback {
    callback: Callback,
    message: Rc<[u16]>,
}

/// コールバックと、特別なウィンドウの状態。
pub(super) struct SpecialState {
    win_proc: RefCell<Option<WinProcHook>>,
    /// 最大化ボタンなどで画面モードを切り替えた後に呼ぶ関数。`None`なら切り替えない。
    async_change: RefCell<Option<Callback>>,
    /// 画面モードを切り替える操作があったか。
    change_requested: Cell<bool>,
    shutdown: RefCell<Option<ShutdownCallback>>,
    dialog: Cell<Option<HWND>>,
    painted: Cell<bool>,
    not_use_paint_process: Cell<bool>,
    /// ウィンドウの形を設定しているか。
    pub(super) uses_rgn: Cell<bool>,
    /// 利用者の画像で、ウィンドウの内容を決めているか。
    pub(super) shows_image: Cell<bool>,
}

impl SpecialState {
    pub(super) fn new() -> Self {
        Self {
            win_proc: RefCell::default(),
            async_change: RefCell::default(),
            change_requested: Cell::default(),
            shutdown: RefCell::default(),
            dialog: Cell::default(),
            painted: Cell::default(),
            not_use_paint_process: Cell::default(),
            uses_rgn: Cell::default(),
            shows_image: Cell::default(),
        }
    }
}

impl WindowState {
    /// ライブラリが、`WM_PAINT`で画面を表示し直すか。
    pub(crate) fn repaints(&self) -> bool {
        !self.special.not_use_paint_process.get()
    }
}

impl Inner {
    /// 利用者のコールバックを手放す。
    pub(super) fn release_special_callbacks(&self) {
        let state = &self.window.special;
        let hook = state.win_proc.take();
        self.panics.catch(|| drop(hook));
        let callback = state.async_change.take();
        self.panics.catch(|| drop(callback));
        let shutdown = state.shutdown.take();
        self.panics.catch(|| drop(shutdown));
    }

    /// 登録したダイアログボックスのメッセージなら、処理して`true`を返す。
    pub(super) fn is_dialog_message(&self, message: &MSG) -> bool {
        let Some(dialog) = self.window.special.dialog.get() else {
            return false;
        };
        // SAFETY: `message`は、OSから受け取った値である。無効なダイアログボックスでは、何もせずに失敗する。
        unsafe { IsDialogMessageW(dialog, message) }.as_bool()
    }

    /// 画面モードを切り替える操作があれば、切り替えてから利用者の関数を呼ぶ。
    fn change_window_mode_if_requested(&self) -> Result<(), Error> {
        let state = &self.window.special;
        if !state.change_requested.take() || self.window.quit.get() {
            return Ok(());
        }
        // 呼び出す前に借用を手放す。
        let Some(callback) = state.async_change.borrow().clone() else {
            return Ok(());
        };
        self.change_window_mode(!self.window.window_mode())?;
        // 切り替える間に届いたメッセージの処理でpanicしていれば、先に再開する。
        self.panics.resume();
        callback();
        Ok(())
    }

    /// 最大化などの操作で画面モードを切り替える設定を変える。
    fn set_async_change(&self, callback: Option<Callback>) -> Result<(), WindowError> {
        self.window.library_hwnd()?;
        let enabled = callback.is_some();
        self.change_layout(Position::Keep, |layout| layout.maximize_box = enabled)?;
        if !enabled {
            self.window.special.change_requested.set(false);
        }
        let old = self.window.special.async_change.replace(callback);
        drop(old);
        Ok(())
    }
}

/// 利用者の関数にメッセージを渡す。
pub(super) fn handle_hook(inner: &Inner, message: &Message) -> Option<LRESULT> {
    if inner.panics.is_pending() {
        return None;
    }
    // 呼び出す前に借用を手放す。
    let hook = inner.window.special.win_proc.borrow().clone()?;
    let result = hook(message.hwnd, message.id, message.wparam, message.lparam);
    if message.id == WM_PAINT && result.is_some() {
        // 描き終えたことを伝えないと、`WM_PAINT`が届き続ける。
        // SAFETY: ハンドルはOSが確かめる。
        let _ = unsafe { ValidateRect(Some(message.hwnd), None) };
    }
    // 破棄の処理は、必ず行う。
    result.filter(|_| !matches!(message.id, WM_DESTROY | WM_NCDESTROY))
}

/// 最大化と、Alt+Enterの操作を記録する。
pub(super) fn handle_async_change(inner: &Inner, message: &Message) -> Option<LRESULT> {
    const ENTER: usize = 0x0D;
    /// キーを押し続けて、繰り返し届いたメッセージ。
    const REPEATED: isize = 1 << 30;

    let window = &inner.window;
    window.special.async_change.borrow().as_ref()?;
    match message.id {
        WM_SIZE => {
            // ライブラリが最大化したときと、最大化を保つ様式のときは、切り替えない。
            let maximized = message.wparam.0 == SIZE_MAXIMIZED as usize
                && window.window_mode()
                && !window.layout.get().keeps_maximized()
                && window.placing.get() == 0
                && !window.revealing.get();
            if maximized {
                window.special.change_requested.set(true);
            }
            None
        }
        WM_SYSCHAR if message.wparam.0 == ENTER => {
            if message.lparam.0 & REPEATED == 0 {
                window.special.change_requested.set(true);
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}

/// シャットダウンやサインアウトの前に、利用者の関数を呼ぶ。
pub(super) fn handle_shutdown(inner: &Inner, message: &Message) -> Option<LRESULT> {
    // `wparam`が0なら、シャットダウンは取り消されている。
    if message.id != WM_ENDSESSION || message.wparam.0 == 0 || inner.panics.is_pending() {
        return None;
    }
    let shutdown = inner.window.special.shutdown.borrow().clone()?;
    // SAFETY: このスレッドのウィンドウと、終端付きの文字列を渡す。
    // 文字列を表示できなくても、関数は呼ぶ。
    let _ = unsafe { ShutdownBlockReasonCreate(message.hwnd, PCWSTR(shutdown.message.as_ptr())) };
    inner.panics.catch(|| (shutdown.callback)());
    // SAFETY: このスレッドのウィンドウを渡す。文字列を表示していなければ、失敗するだけである。
    let _ = unsafe { ShutdownBlockReasonDestroy(message.hwnd) };
    None
}

/// `WM_PAINT`が届いたことを記録し、画面を表示し直す。
pub(super) fn handle_paint(inner: &Inner, message: &Message) -> Option<LRESULT> {
    if message.id != WM_PAINT {
        return None;
    }
    let special = &inner.window.special;
    special.painted.set(true);
    if !inner.window.repaints() || inner.window.is_user_window() {
        return None;
    }
    if !inner.repaint() {
        return None;
    }
    // 背景で塗りつぶさないように、`BeginPaint`を呼ばずに、表示し終えたことだけを伝える。
    // SAFETY: 処理中のメッセージの宛先なので、有効なウィンドウである。
    let _ = unsafe { ValidateRect(Some(message.hwnd), None) };
    Some(LRESULT(0))
}

impl Inner {
    /// 利用者のウィンドウの`WM_PAINT`を、利用者のプロシージャが処理した後に、画面を表示し直す。
    pub(super) fn repaint_user_window(&self) {
        if self.window.repaints() {
            self.repaint();
        }
    }
}

/// メッセージの扱いの関数です。
impl Dx {
    /// メインウィンドウのメッセージを、ライブラリより先に受け取る関数を設定します。`SetHookWinProc`に当たります。
    ///
    /// 引数は、ウィンドウプロシージャと同じです。`Some`を返すと、その値をメッセージの結果とし、ライブラリの処理をしません。
    /// `SetUseHookWinProcReturnValue(TRUE)`に当たります。`None`を返すと、ライブラリが処理します。
    /// `WM_DESTROY`と`WM_NCDESTROY`では、何を返してもライブラリが処理します。
    ///
    /// `WM_PAINT`では、`Some`を返すと、ウィンドウの全体を描き終えたものとします。その前に、関数の中で`InvalidateRect`を呼んでも
    /// 効きません。`WM_TOUCH`や`WM_DROPFILES`のハンドルは、`Some`を返すなら、関数の中で解放してください。
    ///
    /// 前に設定した関数は破棄します。初期化と終了処理の間は呼びません。メッセージは、[`Dx::process_message`]のほか、
    /// ウィンドウを操作する関数などの中でも届きます。
    ///
    /// 関数の中で`Dx`を使うときは、`Rc<Dx>`ではなく`Weak<Dx>`を持たせてください。`Rc<Dx>`を持たせると、
    /// 互いに参照し合うため、`Dx`が解放されません。
    ///
    /// 関数の中でpanicすると、`None`を返したものとして続け、そのとき実行している`Dx`の関数か、次に呼んだ`Dx`の関数から再開します。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) {
    /// use dxrust::windows::Win32::{Foundation::LRESULT, UI::WindowsAndMessaging::WM_APP};
    ///
    /// dx.set_hook_win_proc(|_, message, wparam, _| {
    ///     if message == WM_APP {
    ///         println!("通知: {}", wparam.0);
    ///         return Some(LRESULT(0));
    ///     }
    ///     None
    /// });
    /// # }
    /// ```
    #[doc(alias = "SetHookWinProc")]
    #[doc(alias = "SetUseHookWinProcReturnValue")]
    pub fn set_hook_win_proc(
        &self,
        hook: impl Fn(HWND, u32, WPARAM, LPARAM) -> Option<LRESULT> + 'static,
    ) {
        let hook: WinProcHook = Rc::new(hook);
        let old = self.enter().window.special.win_proc.replace(Some(hook));
        drop(old);
    }

    /// [`Dx::set_hook_win_proc`]の設定を解除します。`SetHookWinProc`に`NULL`を渡すことに当たります。
    pub fn clear_hook_win_proc(&self) {
        let old = self.enter().window.special.win_proc.replace(None);
        drop(old);
    }

    /// 最大化とAlt+Enterの操作で、ウィンドウモードとフルスクリーンを切り替えるようにします。
    /// `SetUseASyncChangeWindowModeFunction`に`TRUE`を渡すことに当たります。
    ///
    /// ウィンドウに最大化ボタンを付けます。操作の後、次に[`Dx::process_message`]を呼んだときに切り替え、`callback`を呼びます。
    /// 最大化した状態を保つ様式([`WindowStyleMode::StartMaximized`](crate::WindowStyleMode::StartMaximized))では、
    /// Alt+Enterだけで切り替えます。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、最大化ボタンを付けられないとき、利用者が用意したウィンドウのときは[`Error::Window`]を返します。
    #[doc(alias = "SetUseASyncChangeWindowModeFunction")]
    pub fn set_use_async_change_window_mode_function(
        &self,
        callback: impl Fn() + 'static,
    ) -> Result<(), Error> {
        let result = self.enter().set_async_change(Some(Rc::new(callback)));
        self.enter();
        Ok(result?)
    }

    /// [`Dx::set_use_async_change_window_mode_function`]の設定を解除します。
    /// `SetUseASyncChangeWindowModeFunction`に`FALSE`を渡すことに当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_use_async_change_window_mode_function`]と同じです。
    pub fn clear_use_async_change_window_mode_function(&self) -> Result<(), Error> {
        let result = self.enter().set_async_change(None);
        self.enter();
        Ok(result?)
    }

    /// 切り替える操作があれば、画面モードを切り替える。
    pub(super) fn process_async_change(&self) -> Result<(), Error> {
        let result = self.enter().change_window_mode_if_requested();
        self.enter();
        result
    }

    /// シャットダウンやサインアウトでアプリが終了させられる前に呼ぶ関数を設定します。
    /// `SetShutdownCallbackFunction`に当たります。
    ///
    /// `message`は、関数が終わるのを待つ間、OSが利用者に表示する文字列です。空なら、DxLibと同じ「Wait...」にします。
    /// 前に設定した関数は破棄します。
    ///
    /// 関数が戻った後、アプリはいつでも終了させられます。データの保存などは、関数の中で終わらせてください。
    ///
    /// # Errors
    ///
    /// `message`がヌル文字を含むときは[`Error::Core`]を返します。
    #[doc(alias = "SetShutdownCallbackFunction")]
    pub fn set_shutdown_callback_function(
        &self,
        callback: impl Fn() + 'static,
        message: &str,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let message = if message.is_empty() {
            "Wait..."
        } else {
            message
        };
        let shutdown = ShutdownCallback {
            callback: Rc::new(callback),
            message: wide("message", message)?.into(),
        };
        let old = inner.window.special.shutdown.replace(Some(shutdown));
        drop(old);
        Ok(())
    }

    /// [`Dx::set_shutdown_callback_function`]の設定を解除します。
    pub fn clear_shutdown_callback_function(&self) {
        let old = self.enter().window.special.shutdown.replace(None);
        drop(old);
    }

    /// Tabキーなどの操作を処理するダイアログボックスを設定します。`SetDialogBoxHandle`に当たります。
    ///
    /// `CreateDialogW`などで作った、モードレスのダイアログボックスを渡します。[`Dx::process_message`]が、
    /// そのダイアログボックスのメッセージを`IsDialogMessageW`で処理します。`None`なら解除します。
    #[doc(alias = "SetDialogBoxHandle")]
    pub fn set_dialog_box_handle(&self, dialog: Option<HWND>) {
        self.enter().window.special.dialog.set(dialog);
    }

    /// 前に呼んだ後に、メインウィンドウに`WM_PAINT`が届いたかを返します。`GetPaintMessageFlag`に当たります。
    ///
    /// 呼ぶと記録を消すため、次に届くまで`false`を返します。
    #[doc(alias = "GetPaintMessageFlag")]
    pub fn paint_message_flag(&self) -> bool {
        self.enter().window.special.painted.take()
    }

    /// `WM_PAINT`が届いたときに、ライブラリが画面を表示し直すかを設定します。`SetUseDxLibWM_PAINTProcess`に当たります。
    ///
    /// 既定値は`true`で、[`Dx::screen_flip`]と同じ内容を、垂直同期を待たずに表示します。
    /// `false`では、ウィンドウを背景の黒で塗ります。
    #[doc(alias = "SetUseDxLibWM_PAINTProcess")]
    pub fn set_use_dx_lib_wm_paint_process(&self, use_process: bool) {
        self.enter()
            .window
            .special
            .not_use_paint_process
            .set(!use_process);
    }
}
