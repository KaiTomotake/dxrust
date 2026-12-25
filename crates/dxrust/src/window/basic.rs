//! ウィンドウの基本操作。大きさ、位置、様式、表示状態、奥行き、アイコン、アクティブ状態。

use std::rc::Rc;

use dxrust_core::Error as CoreError;
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LRESULT, POINT, RECT, SetLastError, WIN32_ERROR},
        Graphics::{
            Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::ClientToScreen,
        },
        UI::{
            Input::KeyboardAndMouse::SetActiveWindow,
            WindowsAndMessaging::{
                GCLP_HICON,
                HICON,
                HWND_BOTTOM,
                HWND_NOTOPMOST,
                HWND_TOP,
                HWND_TOPMOST,
                IDI_APPLICATION,
                IsWindowVisible,
                LoadIconW,
                SC_KEYMENU,
                SC_MAXIMIZE,
                SW_HIDE,
                SW_MINIMIZE,
                SW_RESTORE,
                SWP_NOACTIVATE,
                SWP_NOMOVE,
                SWP_NOSIZE,
                SetClassLongPtrW,
                SetWindowPos,
                WM_SYSCOMMAND,
            },
        },
    },
    core::PCWSTR,
};

use super::{
    ActiveCallback,
    WindowState,
    client_size_of,
    instance,
    message::Message,
    placement::{Layout, Position},
    show_window,
    task_switch::TaskSwitchBlock,
    to_rect,
    validate_extend_rate,
    validate_screen_size,
};
use crate::{
    Dx,
    DxBuilder,
    Error,
    Rect,
    WindowError,
    app::Inner,
    error::{OsError, OsResultExt as _},
    graphics::ImageView,
};

/// メインウィンドウの様式です。DxLibの`SetWindowStyleMode`に渡す番号に当たります。
///
/// DxLibの番号のうち、見た目と動作が同じものは1つにまとめています。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WindowStyleMode {
    /// タイトルバーと、最小化ボタン、閉じるボタンがあります。0、6、9番に当たります。
    #[default]
    Default,
    /// タイトルバーと枠がありません。1、2番に当たります。
    NoTitleBar,
    /// 小さいタイトルバーを持ち、タスクバーに表示されません。3番に当たります。
    ///
    /// 表示している間にこの様式に変えると、いったん隠して表示し直すまで、タスクバーに残ることがあります。
    ToolWindow,
    /// タイトルバーと枠がなく、タスクバーに表示されません。4番に当たります。
    ToolWindowNoTitleBar,
    /// タイトルバーと閉じるボタンがあり、最小化ボタンがありません。5番に当たります。
    NoMinimizeButton,
    /// [`Default`](Self::Default)に、最大化ボタンを加えたものです。7、10番に当たります。
    MaximizeButton,
    /// [`MaximizeButton`](Self::MaximizeButton)と同じ見た目で、最大化した状態から始まります。
    /// 8番に当たります。
    ///
    /// 最大化している間に大きさや位置などを変えても、最大化したままです。変更は、最大化を解除したときに
    /// 現れます。フルスクリーンからウィンドウモードに戻したときも、最大化します。
    StartMaximized,
    /// タイトルバーがあり、ボタンがありません。11番に当たります。
    TitleBarOnly,
}

/// メインウィンドウの奥行きです。DxLibの`DX_WIN_ZTYPE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WindowZOrder {
    /// 最前面の固定をやめて、一番手前に出します。`DX_WIN_ZTYPE_NORMAL`に当たります。
    #[default]
    Normal,
    /// すべてのウィンドウの一番奥に置きます。`DX_WIN_ZTYPE_BOTTOM`に当たります。
    Bottom,
    /// 一番手前に出します。最前面に固定しているときは、固定したままです。`DX_WIN_ZTYPE_TOP`に当たります。
    Top,
    /// 最前面に固定します。アクティブでないときも手前に表示されます。`DX_WIN_ZTYPE_TOPMOST`に当たります。
    Topmost,
}

/// 最大化ボタンが押されたときの動作です。DxLibの`SetWindowMaximizeButtonBehavior`に渡す番号に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WindowMaximizeButtonBehavior {
    /// ウィンドウを最大化します。0番に当たります。
    #[default]
    Maximize,
    /// 最大化せず、押されたことだけを記録します。1番に当たります。
    ///
    /// 記録は[`Dx::check_window_maximize_button_input`]で調べます。
    RecordOnly,
}

/// メインウィンドウのアイコン。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum WindowIcon {
    /// OSが用意している、アプリの標準のアイコン。
    #[default]
    Application,
    /// 実行ファイルのリソースの番号。
    Resource(u16),
    /// `HICON`の値。
    Handle(isize),
}

impl WindowIcon {
    fn from_id(id: u16) -> Self {
        match id {
            0 => Self::Application,
            id => Self::Resource(id),
        }
    }

    pub(super) fn validate(self) -> Result<(), CoreError> {
        if self == Self::Handle(0) {
            return Err(CoreError::invalid_argument("icon", "無効なハンドルです"));
        }
        Ok(())
    }

    pub(super) fn load(self, instance: HINSTANCE) -> Result<HICON, OsError> {
        let (instance, name) = match self {
            Self::Application => (None, IDI_APPLICATION),
            // 番号を、名前のポインターの代わりに渡す。
            Self::Resource(id) => (Some(instance), PCWSTR(usize::from(id) as *const u16)),
            Self::Handle(handle) => return Ok(HICON(handle as *mut _)),
        };
        // SAFETY: 名前には、リソースの番号か、OSが定義した値を渡す。得られるのは共有のアイコンで、
        // 解放は不要である。
        unsafe { LoadIconW(instance, name) }.os("LoadIconW")
    }
}

/// `hwnd`のクライアント領域の矩形を、画面座標で返す。
fn client_rect_of(hwnd: HWND) -> Result<Rect, WindowError> {
    let (width, height) = client_size_of(hwnd)?;
    let mut origin = POINT::default();
    // SAFETY: `origin`は読み書き可能である。
    if !unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
        return Err(OsError::last("ClientToScreen").into());
    }
    Ok(Rect::new(
        origin.x,
        origin.y,
        origin.x + width as i32,
        origin.y + height as i32,
    ))
}

impl WindowState {
    /// クライアント領域のうち、描画画面を表示する、ツールバーを除いた部分の矩形を、画面座標で返す。
    pub(crate) fn client_rect(&self) -> Result<Rect, WindowError> {
        let rect = client_rect_of(self.display_hwnd()?)?;
        let height = self.tool_bar_height().min(rect.height());
        Ok(Rect::new(
            rect.left,
            rect.top + height as i32,
            rect.right,
            rect.bottom,
        ))
    }

    /// ツールバーと、フルスクリーンのメニューを含めた、マウスで操作する範囲の矩形を、画面座標で返す。
    pub(crate) fn mouse_area(&self) -> Result<Rect, WindowError> {
        if !self.window_mode() && self.shows_menu() {
            return self.window_rect();
        }
        client_rect_of(self.display_hwnd()?)
    }

    /// 影などを除いた、見えている枠の矩形を返す。
    fn frame_rect(&self) -> Result<Rect, WindowError> {
        let mut rect = RECT::default();
        // SAFETY: `rect`は書き込み可能で、属性の型と大きさに合う。
        let result = unsafe {
            DwmGetWindowAttribute(
                self.hwnd()?,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut rect).cast(),
                size_of::<RECT>() as u32,
            )
        };
        match result {
            Ok(()) => Ok(to_rect(rect)),
            // 原典と同じく、取得できない環境では影を含めた矩形を返す。
            Err(_) => self.window_rect(),
        }
    }

    /// 大きさが`client`のクライアント領域の左上に、決まった大きさで表示する画像の大きさを返す。
    ///
    /// 縦横比を保って収まる大きさにし、中央に表示するときは`None`を返す。フルスクリーンのほか、最大化などで
    /// 設定した比率と大きさが合わないときが当たる。
    pub(crate) fn fixed_image_size(&self, client: (u32, u32)) -> Option<(u32, u32)> {
        let layout = self.layout.get();
        let image = layout.image_size();
        (layout.window_mode && (!layout.fit_screen || client == image)).then_some(image)
    }

    /// 描画画面を表示している場所を返す。最小化などで、クライアント領域がない間は`None`を返す。
    pub(crate) fn image_view(&self) -> Result<Option<ImageView>, WindowError> {
        let client = self.client_rect()?;
        if self.is_minimized() || client.is_empty() {
            return Ok(None);
        }
        let Some(area) = self.layout.get().visible_area() else {
            return Ok(None);
        };
        let size = (client.width(), client.height());
        Ok(Some(ImageView::new(
            area,
            self.screen_size(),
            client,
            self.fixed_image_size(size),
        )))
    }

    pub(super) fn extend_rate(&self) -> Result<(f64, f64), WindowError> {
        let layout = self.layout.get();
        if !layout.window_mode {
            return Ok((1.0, 1.0));
        }
        let client = self.client_size()?;
        if self.is_minimized() || self.fixed_image_size(client).is_some() {
            return Ok(layout.extend_rate);
        }
        let rate = (f64::from(client.0) / f64::from(layout.base_size().0))
            .min(f64::from(client.1) / f64::from(layout.base_size().1));
        Ok((rate, rate))
    }

    /// 設定した比率が、そのままウィンドウの大きさになっているか。
    fn is_rate_applied(&self) -> Result<bool, WindowError> {
        Ok(self.is_minimized()
            || !self.window_mode()
            || self.fixed_image_size(self.client_size()?).is_some())
    }

    pub(super) fn is_visible(&self) -> bool {
        // SAFETY: 表示状態を調べるだけで、無効なハンドルではFALSEが返る。
        self.hwnd
            .get()
            .is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd) }.as_bool())
    }
}

impl Inner {
    /// 奥行きを変える。フルスクリーンでは、常に通常の設定として扱う。
    pub(super) fn apply_z_order(
        &self,
        order: WindowZOrder,
        activate: bool,
    ) -> Result<(), WindowError> {
        let hwnd = self.window.library_hwnd()?;
        let order = if self.window.window_mode() {
            order
        } else {
            WindowZOrder::Normal
        };
        let positions: &[HWND] = match order {
            WindowZOrder::Normal => &[HWND_NOTOPMOST, HWND_TOP],
            WindowZOrder::Bottom => &[HWND_BOTTOM],
            WindowZOrder::Top => &[HWND_TOP],
            WindowZOrder::Topmost => &[HWND_TOPMOST],
        };
        for position in positions {
            // SAFETY: このスレッドが作ったウィンドウである。
            unsafe {
                SetWindowPos(
                    hwnd,
                    Some(*position),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            }
            .os("SetWindowPos")?;
        }
        // アクティブにすると手前に出るため、一番奥に置くときはアクティブにしない。
        if activate && order != WindowZOrder::Bottom && self.window.is_visible() {
            // アクティブにできるかはOSが決めるため、失敗しても奥行きの変更は成功とする。
            // SAFETY: このスレッドが作ったウィンドウである。
            let _ = unsafe { SetActiveWindow(hwnd) };
        }
        Ok(())
    }

    /// 1つの設定を変える。今と同じなら何もしない。
    pub(super) fn change_layout(
        &self,
        position: Position,
        change: impl Fn(&mut Layout),
    ) -> Result<(), WindowError> {
        self.window.library_hwnd()?;
        let old = self.window.layout.get();
        let mut new = old;
        change(&mut new);
        if new == old {
            return Ok(());
        }
        self.relayout(position, change)
    }

    fn set_window_style_mode(&self, style: WindowStyleMode) -> Result<(), WindowError> {
        if self.window.layout.get().style == style {
            self.window.library_hwnd()?;
            return Ok(());
        }
        self.change_layout(Position::Center, |layout| layout.style = style)?;
        if self.window.layout.get().keeps_maximized() {
            self.maximize()?;
        }
        Ok(())
    }

    fn set_window_size_extend_rate(&self, rate: (f64, f64)) -> Result<(), WindowError> {
        self.window.library_hwnd()?;
        if self.window.layout.get().extend_rate == rate && self.window.is_rate_applied()? {
            return Ok(());
        }
        self.relayout(Position::Center, |layout| layout.extend_rate = rate)
    }

    fn set_window_size(&self, size: (u32, u32)) -> Result<(), WindowError> {
        let mut layout = self.window.layout.get();
        if layout.fit_screen {
            layout.resize(size);
            self.set_window_size_extend_rate(layout.extend_rate)
        } else {
            self.relayout(Position::Keep, |layout| layout.resize(size))
        }
    }

    fn set_window_visible(&self, visible: bool) -> Result<(), WindowError> {
        let hwnd = self.window.library_hwnd()?;
        if self.window.visible.replace(visible) == visible {
            return Ok(());
        }
        if !visible {
            if !self.window.revealing.get() {
                self.window.pending_show.set(None);
            }
            show_window(hwnd, SW_HIDE);
        } else if !self.window.quit.get() {
            // 閉じて隠したウィンドウは、表示し直さない。
            self.reveal()?;
        }
        Ok(())
    }

    fn set_window_minimized(&self, minimize: bool) -> Result<(), WindowError> {
        let hwnd = self.window.library_hwnd()?;
        if !self.window.defer_show(|state| state.minimized = minimize)?
            && self.window.is_minimized() != minimize
        {
            show_window(hwnd, if minimize { SW_MINIMIZE } else { SW_RESTORE });
        }
        self.window.keep_hidden();
        Ok(())
    }

    fn set_window_icon(&self, icon: WindowIcon) -> Result<(), Error> {
        icon.validate()?;
        let hwnd = self.window.library_hwnd()?;
        let icon = icon.load(instance()?).map_err(WindowError::from)?;
        // SAFETY: ハンドルの値を設定するだけで、メモリを参照しない。無効な値は、OSが使うときに失敗する。
        unsafe {
            // 以前の値が0の場合と失敗を区別するため、先にエラーを消す。
            SetLastError(WIN32_ERROR(0));
            if SetClassLongPtrW(hwnd, GCLP_HICON, icon.0 as isize) == 0 {
                let error = OsError::last("SetClassLongPtrW");
                if error.code() != 0 {
                    return Err(WindowError::from(error).into());
                }
            }
        }
        Ok(())
    }

    /// アクティブ状態が変わったときの処理をする。
    pub(super) fn active_state_changed(&self, active: bool) {
        if self.panics.is_pending() {
            return;
        }
        // 呼び出す前に借用を手放す。
        let callback = self.window.active_callback.borrow().clone();
        if let Some(callback) = callback {
            callback(active);
        }
    }
}

/// 最大化ボタンと、メニューを開くキー操作を扱う。
pub(super) fn handle_command(inner: &Inner, message: &Message) -> Option<LRESULT> {
    if message.id != WM_SYSCOMMAND {
        return None;
    }
    let window = &inner.window;
    // 下位4ビットはOSが内部で使う。
    match (message.wparam.0 & 0xFFF0) as u32 {
        SC_MAXIMIZE if window.maximize_button.get() == WindowMaximizeButtonBehavior::RecordOnly => {
            window.maximize_button_pressed.set(true);
            Some(LRESULT(0))
        }
        SC_KEYMENU if window.task_switch.borrow().is_some() => Some(LRESULT(0)),
        _ => None,
    }
}

/// ウィンドウの基本操作の設定です。
impl DxBuilder {
    /// メインウィンドウの様式を設定します。[`Dx::set_window_style_mode`]を参照してください。
    pub fn window_style_mode(mut self, style: WindowStyleMode) -> Self {
        self.window.style = style;
        self
    }

    /// メインウィンドウの奥行きを設定します。[`Dx::set_window_z_order`]を参照してください。
    pub fn window_z_order(mut self, order: WindowZOrder) -> Self {
        self.window.z_order = order;
        self
    }

    /// 枠をつかんで大きさを変えられるかを設定します。
    /// [`Dx::set_window_size_change_enable_flag`]を参照してください。
    pub fn window_size_change_enable_flag(mut self, enabled: bool, fit_screen: bool) -> Self {
        self.window.resizable = enabled;
        self.window.fit_screen = fit_screen;
        self
    }

    /// 描画画面に対するウィンドウの大きさの比率を設定します。
    /// [`Dx::set_window_size_extend_rate`]を参照してください。
    ///
    /// これも[`DxBuilder::window_size`]も設定しなければ、ディスプレイの拡大率に合わせます。
    /// DPIに対応していないプロセスでは、常に等倍です。先に設定した[`DxBuilder::window_size`]は無効になります。
    pub fn window_size_extend_rate(mut self, x: f64, y: f64) -> Self {
        self.window.extend_rate = Some((x, y));
        self.window.client_size = None;
        self
    }

    /// ウィンドウのクライアント領域の大きさを設定します。[`Dx::set_window_size`]を参照してください。
    pub fn window_size(mut self, width: u32, height: u32) -> Self {
        self.window.client_size = Some((width, height));
        self
    }

    /// クライアント領域の最大の大きさを設定します。[`Dx::set_window_max_size`]を参照してください。
    pub fn window_max_size(mut self, width: u32, height: u32) -> Self {
        self.window.max_size = Some((width, height));
        self
    }

    /// クライアント領域の最小の大きさを設定します。[`Dx::set_window_min_size`]を参照してください。
    pub fn window_min_size(mut self, width: u32, height: u32) -> Self {
        self.window.min_size = Some((width, height));
        self
    }

    /// ウィンドウモードで起動したときの、枠を含めた左上の位置を設定します。
    /// `SetWindowInitPosition`に当たります。
    ///
    /// 設定しなければ、プライマリディスプレイの中央に置きます。フルスクリーンで起動したときは使いません。
    pub fn window_init_position(mut self, x: i32, y: i32) -> Self {
        self.window.position = Some((x, y));
        self
    }

    /// 境界なし表示にするかを設定します。[`Dx::set_use_borderless_window_flag`]を参照してください。
    pub fn use_borderless_window_flag(mut self, borderless: bool) -> Self {
        self.window.borderless = borderless;
        self
    }

    /// メインウィンドウを表示するかを設定します。[`Dx::set_window_visible_flag`]を参照してください。
    pub fn window_visible_flag(mut self, visible: bool) -> Self {
        self.window.visible = visible;
        self
    }

    /// 最小化した状態で起動するかを設定します。[`Dx::set_window_minimize_flag`]を参照してください。
    pub fn window_minimize_flag(mut self, minimize: bool) -> Self {
        self.window.minimized = minimize;
        self
    }

    /// メインウィンドウのアイコンを、リソースの番号で設定します。
    /// [`Dx::set_window_icon_id`]を参照してください。
    pub fn window_icon_id(mut self, id: u16) -> Self {
        self.window.icon = WindowIcon::from_id(id);
        self
    }

    /// メインウィンドウのアイコンを、ハンドルで設定します。
    /// [`Dx::set_window_icon_handle`]を参照してください。
    ///
    /// ハンドルが0だと、[`DxBuilder::init`]が`Error`を返します。
    pub fn window_icon_handle(mut self, icon: HICON) -> Self {
        self.window.icon = WindowIcon::Handle(icon.0 as isize);
        self
    }
}

/// ウィンドウの基本操作の関数です。
///
/// `Result`を返す関数は、ウィンドウを使わない設定のときに[`WindowError::Disabled`]、
/// ウィンドウが破棄されているときに[`WindowError::Destroyed`]を返します。
impl Dx {
    /// クライアント領域の矩形を、画面座標で返します。
    /// `GetWindowClientRect`と、その旧名称の`GetWindowCRect`に当たります。
    ///
    /// ツールバー([`Dx::setup_tool_bar`])の部分は含みません。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、取得に失敗したときは[`Error::Window`]を返します。
    pub fn window_client_rect(&self) -> Result<Rect, Error> {
        Ok(self.enter().window.client_rect()?)
    }

    /// 枠を含めたウィンドウの矩形を、画面座標で返します。`GetWindowFrameRect`に当たります。
    ///
    /// 見えている枠の矩形です。Windows 10以降のウィンドウには、大きさを変えるための透明な縁があるため、
    /// [`Dx::window_position`]の位置とは異なることがあります。DPIに対応していないプロセスでは、
    /// この関数だけが、OSが拡大する前の座標ではなく、実際の画素の座標を返すことがあります。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、取得に失敗したときは[`Error::Window`]を返します。
    pub fn window_frame_rect(&self) -> Result<Rect, Error> {
        Ok(self.enter().window.frame_rect()?)
    }

    /// メインウィンドウがアクティブかを返します。
    /// `GetWindowActiveFlag`と、その別名の`GetActiveFlag`に当たります。
    pub fn window_active_flag(&self) -> bool {
        self.enter().window.active.get()
    }

    /// メインウィンドウが最小化されているかを返します。`GetWindowMinSizeFlag`に当たります。
    pub fn window_min_size_flag(&self) -> bool {
        self.enter().window.is_minimized()
    }

    /// メインウィンドウが最大化されているかを返します。`GetWindowMaxSizeFlag`に当たります。
    pub fn window_max_size_flag(&self) -> bool {
        self.enter().window.is_zoomed()
    }

    /// 非アクティブか最小化されたために、[`Dx::process_message`]の中で処理が止まったことがあるかを返します。
    /// `GetNoActiveState`に当たります。
    ///
    /// `reset`が`true`なら、記録を消します。
    pub fn no_active_state(&self, reset: bool) -> bool {
        let paused = &self.enter().window.paused;
        if reset { paused.take() } else { paused.get() }
    }

    /// アクティブ状態が変わったときに呼ぶ関数を設定します。
    /// `SetActiveStateChangeCallBackFunction`に当たります。
    ///
    /// 引数は、アクティブになったときが`true`、非アクティブになったときが`false`です。
    /// 前に設定した関数は破棄します。終了処理の間は呼びません。
    ///
    /// 関数の中で`Dx`を使うときは、`Rc<Dx>`ではなく`Weak<Dx>`を持たせてください。`Rc<Dx>`を持たせると、
    /// 互いに参照し合うため、`Dx`が解放されません。
    ///
    /// 関数の中でpanicすると、そのとき実行している`Dx`の関数か、次に呼んだ`Dx`の関数から再開します。
    pub fn set_active_state_change_callback(&self, callback: impl Fn(bool) + 'static) {
        let callback: ActiveCallback = Rc::new(callback);
        let old = self.enter().window.active_callback.replace(Some(callback));
        drop(old);
    }

    /// [`Dx::set_active_state_change_callback`]の設定を解除します。
    /// `SetActiveStateChangeCallBackFunction`に`NULL`を渡すことに当たります。
    pub fn clear_active_state_change_callback(&self) {
        let old = self.enter().window.active_callback.replace(None);
        drop(old);
    }

    /// メインウィンドウのアイコンを、実行ファイルのリソースの番号で設定します。`SetWindowIconID`に当たります。
    ///
    /// 0は、OSが用意している標準のアイコンです。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、アイコンのリソースがないときは[`Error::Window`]を返します。
    pub fn set_window_icon_id(&self, id: u16) -> Result<(), Error> {
        let result = self.enter().set_window_icon(WindowIcon::from_id(id));
        self.enter();
        result
    }

    /// メインウィンドウのアイコンを、ハンドルで設定します。`SetWindowIconHandle`に当たります。
    ///
    /// アイコンは破棄しません。ウィンドウが使っている間は、呼び出し側で残しておいてください。
    ///
    /// # Errors
    ///
    /// ハンドルが0のときは[`Error::Core`]、ウィンドウがないときは[`Error::Window`]を返します。
    /// ほかの無効なハンドルは検出できず、アイコンが表示されないことがあります。
    pub fn set_window_icon_handle(&self, icon: HICON) -> Result<(), Error> {
        let result = self
            .enter()
            .set_window_icon(WindowIcon::Handle(icon.0 as isize));
        self.enter();
        result
    }

    /// メインウィンドウの様式を変えます。`SetWindowStyleMode`に当たります。
    ///
    /// ウィンドウは画面の中央に移り、最大化は解除されます。
    /// [`WindowStyleMode::StartMaximized`]に変えると、最大化します。最小化しているときは元に戻したとき、
    /// 隠しているときは表示したときに最大化します。フルスクリーンでは、ウィンドウモードに戻したときに
    /// 反映します。今と同じ様式なら何もしません。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、変更に失敗したときは[`Error::Window`]を返します。
    pub fn set_window_style_mode(&self, style: WindowStyleMode) -> Result<(), Error> {
        let result = self.enter().set_window_style_mode(style);
        self.enter();
        Ok(result?)
    }

    /// メインウィンドウの奥行きを変えます。`SetWindowZOrder`に当たります。
    ///
    /// `activate`が`true`なら、ウィンドウをアクティブにします。[`WindowZOrder::Bottom`]では、
    /// 手前に出てしまうためアクティブにしません。フルスクリーンでは、ウィンドウモードに戻したときに反映します。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、変更に失敗したときは[`Error::Window`]を返します。
    pub fn set_window_z_order(&self, order: WindowZOrder, activate: bool) -> Result<(), Error> {
        let inner = self.enter();
        inner.window.library_hwnd()?;
        // 固定したまま手前に出したときは、固定した設定が続く。
        if order != WindowZOrder::Top || inner.window.z_order.get() != WindowZOrder::Topmost {
            inner.window.z_order.set(order);
        }
        let result = if inner.window.window_mode() {
            inner.apply_z_order(order, activate)
        } else {
            Ok(())
        };
        self.enter();
        Ok(result?)
    }

    /// 枠をつかんで大きさを変えられるかを設定します。`SetWindowSizeChangeEnableFlag`に当たります。
    ///
    /// 既定では変えられません。`fit_screen`が`true`(既定値)なら、クライアント領域に合わせて画面を拡大し、
    /// 縦横比を保ちます。`false`なら、画面を拡大せず、クライアント領域に入る部分だけを左上から表示します。
    ///
    /// 設定が変わると、ウィンドウは画面の中央に移ります。最大化は、様式が
    /// [`WindowStyleMode::StartMaximized`]でなければ解除されます。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、変更に失敗したときは[`Error::Window`]を返します。
    pub fn set_window_size_change_enable_flag(
        &self,
        enabled: bool,
        fit_screen: bool,
    ) -> Result<(), Error> {
        let result = self.enter().change_layout(Position::Center, |layout| {
            layout.resizable = enabled;
            layout.fit_screen = fit_screen;
        });
        self.enter();
        Ok(result?)
    }

    /// 枠をつかんで大きさを変えられるかを返します。`GetWindowSizeChangeEnableFlag`の戻り値に当たります。
    pub fn window_size_change_enable_flag(&self) -> bool {
        self.enter().window.layout.get().resizable
    }

    /// クライアント領域に合わせて画面を拡大するかを返します。
    /// `GetWindowSizeChangeEnableFlag`の`FitScreen`に当たります。
    pub fn window_fit_screen_flag(&self) -> bool {
        self.enter().window.layout.get().fit_screen
    }

    /// 描画画面に対するウィンドウの大きさの比率を、横、縦の順に設定します。
    /// `SetWindowSizeExtendRate`に当たります。
    ///
    /// クライアント領域は、描画画面の大きさに比率を掛け、端数を切り捨てた大きさになります。
    /// 1より小さくも、16384より大きくもなりません。ウィンドウは画面の中央に移り、最大化は、
    /// 様式が[`WindowStyleMode::StartMaximized`]でなければ解除されます。
    /// 今の表示が、設定した比率のとおりで、同じ比率なら何もしません。フルスクリーンでは、ウィンドウモードに戻したときに反映します。
    ///
    /// # Errors
    ///
    /// - 比率が0より大きい有限の値でないときは[`Error::Core`]。
    /// - ウィンドウがないときと、変更に失敗したときは[`Error::Window`]。
    pub fn set_window_size_extend_rate(&self, x: f64, y: f64) -> Result<(), Error> {
        let inner = self.enter();
        validate_extend_rate(x, y)?;
        let result = inner.set_window_size_extend_rate((x, y));
        self.enter();
        Ok(result?)
    }

    /// 描画画面に対する、表示している画像の大きさの比率を、横、縦の順に返します。
    /// `GetWindowSizeExtendRate`に当たります。
    ///
    /// 最大化しているときなどは、縦横比を保って表示している実際の比率を返します。フルスクリーンでは
    /// どちらも1です。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、大きさの取得に失敗したときは[`Error::Window`]を返します。
    pub fn window_size_extend_rate(&self) -> Result<(f64, f64), Error> {
        Ok(self.enter().window.extend_rate()?)
    }

    /// ウィンドウモードのときの、クライアント領域の大きさを変えます。`SetWindowSize`に当たります。
    ///
    /// 画面を合わせる設定(既定)では、この大きさになるように
    /// [比率](Dx::set_window_size_extend_rate)を変えます。
    ///
    /// 画面を合わせない設定では、位置を変えずに大きさだけを変えます。描画画面に比率を掛けた大きさ、
    /// [`Dx::set_window_max_size`]、[`Dx::set_window_min_size`]の範囲に収めます。
    ///
    /// 枠をつかんで大きさを変えられるウィンドウは、OSが、タイトルバーのボタンが収まる大きさから
    /// デスクトップの大きさまでに制限します。
    ///
    /// # Errors
    ///
    /// - 幅と高さが1以上16384以下でないときは[`Error::Core`]。
    /// - ウィンドウがないときと、変更に失敗したときは[`Error::Window`]。
    pub fn set_window_size(&self, width: u32, height: u32) -> Result<(), Error> {
        let inner = self.enter();
        validate_screen_size(width, height)?;
        let result = inner.set_window_size((width, height));
        self.enter();
        Ok(result?)
    }

    /// クライアント領域の大きさを、幅、高さの順に返します。`GetWindowSize`に当たります。
    ///
    /// ツールバー([`Dx::setup_tool_bar`])の部分は含みません。最小化しているときは、どちらも0です。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、取得に失敗したときは[`Error::Window`]を返します。
    pub fn window_size(&self) -> Result<(u32, u32), Error> {
        Ok(self.enter().window.client_size()?)
    }

    /// クライアント領域の最大の大きさを設定します。`SetWindowMaxSize`に当たります。
    ///
    /// 枠をつかんで大きさを変えるときと、画面を合わせない設定で大きさを決めるときに使います。
    /// 今の大きさは変えません。[`Dx::set_window_min_size`]と両立しないときは、最大の大きさを優先します。
    ///
    /// # Errors
    ///
    /// - 幅と高さが1以上16384以下でないときは[`Error::Core`]。
    /// - ウィンドウがないときは[`Error::Window`]。
    pub fn set_window_max_size(&self, width: u32, height: u32) -> Result<(), Error> {
        let inner = self.enter();
        validate_screen_size(width, height)?;
        inner.window.library_hwnd()?;
        inner
            .window
            .update_layout(|layout| layout.max_size = Some((width, height)));
        inner.window.revision.update(|value| value.wrapping_add(1));
        Ok(())
    }

    /// クライアント領域の最小の大きさを設定します。`SetWindowMinSize`に当たります。
    ///
    /// 使われる場面は[`Dx::set_window_max_size`]と同じです。
    ///
    /// # Errors
    ///
    /// - 幅と高さが1以上16384以下でないときは[`Error::Core`]。
    /// - ウィンドウがないときは[`Error::Window`]。
    pub fn set_window_min_size(&self, width: u32, height: u32) -> Result<(), Error> {
        let inner = self.enter();
        validate_screen_size(width, height)?;
        inner.window.library_hwnd()?;
        inner
            .window
            .update_layout(|layout| layout.min_size = Some((width, height)));
        inner.window.revision.update(|value| value.wrapping_add(1));
        Ok(())
    }

    /// 枠を含めたウィンドウの左上の位置を、画面座標で変えます。`SetWindowPosition`に当たります。
    ///
    /// 最大化は、様式が[`WindowStyleMode::StartMaximized`]でなければ解除されます。
    /// フルスクリーンでは、次にウィンドウモードに戻したときの位置になります。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、変更に失敗したときは[`Error::Window`]を返します。
    pub fn set_window_position(&self, x: i32, y: i32) -> Result<(), Error> {
        let inner = self.enter();
        inner.window.library_hwnd()?;
        let result = inner.relayout(Position::At(x, y), |_| {});
        self.enter();
        Ok(result?)
    }

    /// 枠を含めたウィンドウの左上の位置を、画面座標で返します。`GetWindowPosition`に当たります。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、取得に失敗したときは[`Error::Window`]を返します。
    pub fn window_position(&self) -> Result<(i32, i32), Error> {
        let rect = self.enter().window.window_rect()?;
        Ok((rect.left, rect.top))
    }

    /// ウィンドウの枠の幅を、左、右、上、下の順に返します。`GetWindowEdgeWidth`に当たります。
    ///
    /// 上には、タイトルバーの高さを含み、メニューとツールバーの高さを含みません。フルスクリーンと境界なし表示では、すべて0です。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、取得に失敗したときは[`Error::Window`]を返します。
    pub fn window_edge_width(&self) -> Result<(u32, u32, u32, u32), Error> {
        let window = &self.enter().window;
        let hwnd = window.hwnd()?;
        if window.is_user_window() {
            let (outer, client) = (window.window_rect()?, client_rect_of(hwnd)?);
            return Ok((
                Rect::new(outer.left, 0, client.left, 1).width(),
                Rect::new(client.right, 0, outer.right, 1).width(),
                Rect::new(0, outer.top, 1, client.top).height(),
                Rect::new(0, client.bottom, 1, outer.bottom).height(),
            ));
        }
        let layout = Layout {
            menu: false,
            ..window.layout.get()
        };
        let (width, height) = layout.screen_size;
        let frame = layout.frame((width, height)).map_err(WindowError::from)?;
        Ok((
            0_i32.saturating_sub(frame.left) as u32,
            (frame.right - width as i32) as u32,
            0_i32.saturating_sub(frame.top) as u32,
            (frame.bottom - height as i32) as u32,
        ))
    }

    /// ほかのアプリへの切り替えを無効にするかを設定します。`SetSysCommandOffFlag`に当たります。
    ///
    /// `true`にすると、メインウィンドウが前面にある間、Alt+Tab、Alt+Esc、Ctrl+Esc、Alt+F4の
    /// 操作と、キーでウィンドウのメニューを開く操作を止めます。既定値は`false`です。
    ///
    /// キー操作はOSの全体から受け取るため、[`Dx::process_message`]を呼ぶ間隔が長いと、
    /// ほかのアプリも含めて入力が遅れます。`false`にすると、ウィンドウが破棄された後でも、受け取るのをやめます。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、設定に失敗したときは[`Error::Window`]を返します。
    pub fn set_sys_command_off_flag(&self, off: bool) -> Result<(), Error> {
        let window = &self.enter().window;
        if !off {
            // ウィンドウが破棄された後も、フックは外す。
            window.task_switch.replace(None);
        }
        let hwnd = window.hwnd()?;
        let enabled = window.task_switch.borrow().is_some();
        if off && !enabled {
            let block = TaskSwitchBlock::new(hwnd)?;
            window.task_switch.replace(Some(block));
        }
        Ok(())
    }

    /// 最大化ボタンが押されたときの動作を設定します。`SetWindowMaximizeButtonBehavior`に当たります。
    ///
    /// タイトルバーのダブルクリックなど、ほかの最大化の操作も対象です。
    pub fn set_window_maximize_button_behavior(&self, behavior: WindowMaximizeButtonBehavior) {
        self.enter().window.maximize_button.set(behavior);
    }

    /// 最大化ボタンが押されたかを返します。`CheckWindowMaximizeButtonInput`に当たります。
    ///
    /// [`WindowMaximizeButtonBehavior::RecordOnly`]を設定している間に押された場合だけ`true`になります。
    /// `reset`が`true`なら、記録を消します。
    pub fn check_window_maximize_button_input(&self, reset: bool) -> bool {
        let pressed = &self.enter().window.maximize_button_pressed;
        if reset { pressed.take() } else { pressed.get() }
    }

    /// メインウィンドウを表示するかを設定します。`SetWindowVisibleFlag`に当たります。
    ///
    /// 閉じるボタンで終了が決まった後は、`true`にしても表示しません。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときは[`Error::Window`]を返します。
    pub fn set_window_visible_flag(&self, visible: bool) -> Result<(), Error> {
        let result = self.enter().set_window_visible(visible);
        self.enter();
        Ok(result?)
    }

    /// メインウィンドウを最小化するかを設定します。`SetWindowMinimizeFlag`に当たります。
    ///
    /// `false`にすると、最小化する前の状態に戻します。ウィンドウを表示していない間は、
    /// 次に表示したときに反映します。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときは[`Error::Window`]を返します。
    pub fn set_window_minimize_flag(&self, minimize: bool) -> Result<(), Error> {
        let result = self.enter().set_window_minimized(minimize);
        self.enter();
        Ok(result?)
    }

    /// 境界なし表示にするかを設定します。`SetUseBorderlessWindowFlag`に当たります。
    ///
    /// `true`にすると、タイトルバーと枠を隠し、ウィンドウ全体をクライアント領域にします。影と、
    /// 最小化などの動きは残ります。ウィンドウの左上の位置は変わりません。
    /// 最大化は、様式が[`WindowStyleMode::StartMaximized`]でなければ解除されます。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、変更に失敗したときは[`Error::Window`]を返します。
    pub fn set_use_borderless_window_flag(&self, borderless: bool) -> Result<(), Error> {
        let result = self
            .enter()
            .change_layout(Position::Keep, |layout| layout.borderless = borderless);
        self.enter();
        Ok(result?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argument_name(builder: DxBuilder) -> Option<&'static str> {
        match builder.window.validate() {
            Err(Error::Core(CoreError::InvalidArgument { name, .. })) => Some(name),
            _ => None,
        }
    }

    #[test]
    fn 初期化前の設定の値を調べる() {
        let builder = Dx::builder;
        assert_eq!(argument_name(builder()), None);
        assert_eq!(
            argument_name(builder().window_size_extend_rate(f64::MIN_POSITIVE, f64::MAX)),
            None
        );
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                argument_name(builder().window_size_extend_rate(value, 1.0)),
                Some("ex_rate_x")
            );
            assert_eq!(
                argument_name(builder().window_size_extend_rate(1.0, value)),
                Some("ex_rate_y")
            );
        }
        let setters: [fn(DxBuilder, u32, u32) -> DxBuilder; 3] = [
            DxBuilder::window_size,
            DxBuilder::window_max_size,
            DxBuilder::window_min_size,
        ];
        for set in setters {
            assert_eq!(argument_name(set(builder(), 1, 16384)), None);
            assert_eq!(argument_name(set(builder(), 0, 1)), Some("width"));
            assert_eq!(argument_name(set(builder(), 1, 16385)), Some("height"));
        }
        assert_eq!(
            argument_name(builder().window_icon_handle(HICON::default())),
            Some("icon")
        );
    }

    #[test]
    fn 比率と大きさは後の設定を使う() {
        let layout = |builder: DxBuilder| builder.graph_mode(320, 240).window.layout();
        let rate = layout(
            Dx::builder()
                .window_size(100, 100)
                .window_size_extend_rate(2.0, 3.0),
        );
        assert_eq!(rate.target_client(), (640, 720));

        let size = layout(
            Dx::builder()
                .window_size_extend_rate(2.0, 3.0)
                .window_size(160, 480),
        );
        assert_eq!(size.extend_rate, (0.5, 2.0));
        assert_eq!(size.target_client(), (160, 480));

        // 画面を合わせない設定では、大きさと比率の両方を使う。
        let free = layout(
            Dx::builder()
                .window_size_change_enable_flag(false, false)
                .window_size_extend_rate(2.0, 2.0)
                .window_size(600, 9999),
        );
        assert_eq!(free.extend_rate, (2.0, 2.0));
        assert_eq!(free.target_client(), (600, 480));
    }

    #[test]
    fn アイコンの番号0は標準のアイコンを表す() {
        assert_eq!(WindowIcon::from_id(0), WindowIcon::Application);
        assert_eq!(WindowIcon::from_id(1), WindowIcon::Resource(1));
        assert_eq!(WindowIcon::from_id(65535), WindowIcon::Resource(65535));
    }
}
