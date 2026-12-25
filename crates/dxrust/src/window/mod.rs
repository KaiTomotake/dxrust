//! メインウィンドウの作成と破棄、メッセージ処理。
//!
//! ウィンドウの機能を追加する作業単位は、このディレクトリに独立したファイルを作る。
//! ウィンドウメッセージを扱う場合は、`message::HANDLERS`に関数を1つ登録する。

mod accelerator;
mod basic;
mod capture;
mod desktop;
mod double_start;
mod drag_drop;
mod full_screen;
mod hook;
mod layered;
mod menu;
mod message;
mod placement;
mod region;
mod sizing;
mod task_switch;
mod toolbar;
mod user_window;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use dxrust_core::{ColorU8, Error as CoreError};
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, POINT, RECT, SetLastError, WIN32_ERROR},
        Graphics::Gdi::{
            BLACK_BRUSH,
            GetMonitorInfoW,
            GetStockObject,
            HBRUSH,
            HMONITOR,
            MONITOR_DEFAULTTOPRIMARY,
            MONITORINFO,
            MonitorFromPoint,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            BringWindowToTop,
            CreateWindowExW,
            DestroyWindow,
            GWL_EXSTYLE,
            GWL_STYLE,
            GWLP_USERDATA,
            GetWindowLongPtrW,
            GetWindowPlacement,
            GetWindowRect,
            IDC_ARROW,
            IsIconic,
            IsWindowVisible,
            IsZoomed,
            LoadCursorW,
            PostQuitMessage,
            RegisterClassExW,
            SHOW_WINDOW_CMD,
            SW_HIDE,
            SW_MINIMIZE,
            SW_RESTORE,
            SW_SHOW,
            SW_SHOWMAXIMIZED,
            SW_SHOWMINNOACTIVE,
            SW_SHOWNOACTIVATE,
            SWP_FRAMECHANGED,
            SWP_NOACTIVATE,
            SWP_NOMOVE,
            SWP_NOZORDER,
            SetForegroundWindow,
            SetWindowLongPtrW,
            SetWindowPlacement,
            SetWindowPos,
            SetWindowTextW,
            ShowWindow,
            UnregisterClassW,
            WINDOW_EX_STYLE,
            WINDOW_LONG_PTR_INDEX,
            WINDOWPLACEMENT,
            WNDCLASSEXW,
            WPF_RESTORETOMAXIMIZED,
            WS_CLIPCHILDREN,
            WS_EX_LAYERED,
            WS_EX_TOOLWINDOW,
            WS_EX_TRANSPARENT,
            WS_MAXIMIZE,
            WS_MINIMIZE,
            WS_VISIBLE,
        },
    },
    core::PCWSTR,
};

pub use self::{
    accelerator::KeyAccelModifiers,
    basic::{WindowMaximizeButtonBehavior, WindowStyleMode, WindowZOrder},
    desktop::DefaultState,
    menu::{MenuItemId, MenuItemMark, MenuParent},
    region::WindowRgn,
    toolbar::{ToolBarButtonState, ToolBarButtonType, ToolBarImage},
};
use self::{
    basic::WindowIcon,
    drag_drop::DragFiles,
    full_screen::{FullScreen, FullScreenConfig, find_monitor},
    hook::SpecialState,
    menu::MenuState,
    placement::{Layout, Placement, Position},
    task_switch::TaskSwitchBlock,
    toolbar::ToolBar,
    user_window::UserWindowConfig,
};
pub(crate) use self::{
    message::Message,
    user_window::{check_window, client_size_of},
};
use crate::{
    Dx,
    DxBuilder,
    Error,
    Rect,
    UseDisplay,
    WindowError,
    app::Inner,
    error::{OsError, OsResultExt as _},
    graphics::monitor_info,
};

/// Direct3D 11が扱えるテクスチャの最大の大きさ(`D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION`)。
const MAX_SCREEN_SIZE: u32 = 16384;
/// 終端を除いたウィンドウクラス名の最大の長さ。UTF-16の要素数で数える。
const MAX_CLASS_NAME: usize = 255;

/// `graph_mode`を設定しないときの、描画画面の大きさ。
const DEFAULT_SCREEN_SIZE: (u32, u32) = (640, 480);

/// `emulation_320x240`での描画画面の大きさ。
const EMULATION_SIZE: (u32, u32) = (320, 240);

/// 配置や表示のたびに設定を変えるコールバックがあっても、終わるようにするための回数の上限。
const MAX_ATTEMPTS: u32 = 8;

/// アクティブになったかを渡す、利用者のコールバック。
type ActiveCallback = Rc<dyn Fn(bool)>;

/// 初期化前の、ウィンドウとメッセージ処理の設定。
#[derive(Debug, Clone)]
pub(crate) struct WindowConfig {
    window_mode: bool,
    /// 設定しなければ`None`。
    screen_size: Option<(u32, u32)>,
    text: String,
    class_name: String,
    pub(crate) not_win: bool,
    always_run: bool,
    user_close_enabled: bool,
    end_post_quit_message: bool,
    style: WindowStyleMode,
    z_order: WindowZOrder,
    resizable: bool,
    fit_screen: bool,
    extend_rate: Option<(f64, f64)>,
    client_size: Option<(u32, u32)>,
    min_size: Option<(u32, u32)>,
    max_size: Option<(u32, u32)>,
    position: Option<(i32, i32)>,
    borderless: bool,
    visible: bool,
    minimized: bool,
    icon: WindowIcon,
    pub(crate) full_screen: FullScreenConfig,
    pub(crate) emulation_320x240: bool,
    pub(crate) display_area: Option<Rect>,
    pub(crate) display: Option<UseDisplay>,
    trans_color: Option<ColorU8>,
    use_layered: bool,
    mouse_transparent: bool,
    drag_file_valid: bool,
    double_start_valid: bool,
    user_window: UserWindowConfig,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            window_mode: false,
            screen_size: None,
            text: "dxrust".to_owned(),
            class_name: "dxrust".to_owned(),
            not_win: false,
            always_run: false,
            user_close_enabled: true,
            end_post_quit_message: false,
            style: WindowStyleMode::default(),
            z_order: WindowZOrder::default(),
            resizable: false,
            fit_screen: true,
            extend_rate: None,
            client_size: None,
            min_size: None,
            max_size: None,
            position: None,
            borderless: false,
            visible: true,
            minimized: false,
            icon: WindowIcon::default(),
            full_screen: FullScreenConfig::default(),
            emulation_320x240: false,
            display_area: None,
            display: None,
            trans_color: None,
            use_layered: false,
            mouse_transparent: false,
            drag_file_valid: false,
            double_start_valid: false,
            user_window: UserWindowConfig::default(),
        }
    }
}

impl WindowConfig {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        let (width, height) = self.graph_mode();
        validate_screen_size(width, height)?;
        wide("text", &self.text)?;
        let class_name = wide("class_name", &self.class_name)?;
        if class_name.len() == 1 {
            return Err(CoreError::invalid_argument("class_name", "空にはできません").into());
        }
        if class_name.len() - 1 > MAX_CLASS_NAME {
            return Err(CoreError::invalid_argument(
                "class_name",
                "UTF-16で255要素以下にしてください",
            )
            .into());
        }
        if let Some((x, y)) = self.extend_rate {
            validate_extend_rate(x, y)?;
        }
        for (width, height) in [self.client_size, self.min_size, self.max_size]
            .into_iter()
            .flatten()
        {
            validate_screen_size(width, height)?;
        }
        self.icon.validate()?;
        self.full_screen.validate()?;
        visible_area(&self.layout())?;
        Ok(())
    }

    /// 描画画面の大きさを返す。`emulation_320x240`では、`graph_mode`の設定と異なる。
    pub(crate) fn draw_screen_size(&self) -> (u32, u32) {
        if self.emulation_320x240 {
            EMULATION_SIZE
        } else {
            self.graph_mode()
        }
    }

    fn graph_mode(&self) -> (u32, u32) {
        self.screen_size.unwrap_or(DEFAULT_SCREEN_SIZE)
    }

    fn layout(&self) -> Layout {
        let is_user_window = self.user_window.hwnd.is_some();
        let mut layout = Layout {
            window_mode: self.window_mode,
            screen_size: self.draw_screen_size(),
            emulation_320x240: self.emulation_320x240,
            display_area: self.display_area,
            style: self.style,
            resizable: self.resizable,
            fit_screen: self.fit_screen,
            extend_rate: self.extend_rate.unwrap_or((1.0, 1.0)),
            client_size: self.graph_mode(),
            borderless: self.borderless,
            min_size: self.min_size,
            max_size: self.max_size,
            maximize_box: false,
            trans_color: self.trans_color.filter(|_| !is_user_window),
            use_layered: self.use_layered && !is_user_window,
            mouse_transparent: self.mouse_transparent,
            menu: false,
            menu_in_full_screen: false,
            tool_bar_height: 0,
        };
        layout.client_size = layout.image_size();
        if let Some(size) = self.client_size {
            layout.resize(size);
        }
        layout
    }
}

fn validate_extend_rate(x: f64, y: f64) -> Result<(), CoreError> {
    for (name, value) in [("ex_rate_x", x), ("ex_rate_y", y)] {
        if !(value.is_finite() && value > 0.0) {
            return Err(CoreError::invalid_argument(
                name,
                "0より大きい有限の値にしてください",
            ));
        }
    }
    Ok(())
}

/// 描画画面のうち、表示する範囲を返す。設定した範囲が画面と重ならなければ`Error`にする。
fn visible_area(layout: &Layout) -> Result<Rect, CoreError> {
    layout.visible_area().ok_or_else(|| {
        CoreError::invalid_argument(
            "graph_display_area",
            "描画画面と重なる、空でない範囲にしてください",
        )
    })
}

fn validate_screen_size(width: u32, height: u32) -> Result<(), CoreError> {
    for (name, value) in [("width", width), ("height", height)] {
        if value == 0 || value > MAX_SCREEN_SIZE {
            return Err(CoreError::invalid_argument(
                name,
                "1以上16384以下にしてください",
            ));
        }
    }
    Ok(())
}

/// Win32に渡す、終端付きのUTF-16に変換する。途中の終端は、文字列が切れるため受け付けない。
pub(crate) fn wide(name: &'static str, text: &str) -> Result<Vec<u16>, CoreError> {
    if text.contains('\0') {
        return Err(CoreError::invalid_argument(
            name,
            "ヌル文字を含めることはできません",
        ));
    }
    Ok(text.encode_utf16().chain([0]).collect())
}

/// 最小化と最大化の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ShowState {
    minimized: bool,
    /// 最小化しているときは、元に戻すと最大化するか。
    maximized: bool,
}

/// 枠をつかんで変えるのを許した大きさ。
#[derive(Clone, Copy)]
struct Dragged {
    /// 枠を含めた大きさ。
    outer: (u32, u32),
    client: (u32, u32),
    rate: f64,
}

/// メニューを変える前の、クライアント領域の高さ。
struct KeptHeight {
    height: u32,
    /// 高さを調べたときの`WindowState::placement_state`。
    state: (u32, bool, bool),
}

/// 初期化後の、ウィンドウとメッセージ処理の状態。
pub(crate) struct WindowState {
    hwnd: Cell<Option<HWND>>,
    /// 登録したウィンドウクラスの名前。登録していない間は`None`。
    class_name: Cell<Option<Vec<u16>>>,
    not_win: bool,
    layout: Cell<Layout>,
    /// 次にウィンドウモードで配置するときの位置。
    position: Cell<Position>,
    /// 利用者が`layout`か`position`を変えるたびに増える番号。
    revision: Cell<u32>,
    /// ライブラリがウィンドウを配置している深さ。
    placing: Cell<u32>,
    /// 配置するウィンドウの、元の大きさでの左上。`Position::Keep`で使う。
    origin: Cell<(i32, i32)>,
    /// 枠をつかんで大きさを変えている間の、最後に許した大きさ。
    dragged: Cell<Option<Dragged>>,
    z_order: Cell<WindowZOrder>,
    visible: Cell<bool>,
    /// 隠れている間に変えた、次に表示するときの状態。変えていなければ`None`。
    pending_show: Cell<Option<ShowState>>,
    /// 隠れたウィンドウを表示している途中か。
    revealing: Cell<bool>,
    maximize_button: Cell<WindowMaximizeButtonBehavior>,
    maximize_button_pressed: Cell<bool>,
    always_run: Cell<bool>,
    active: Cell<bool>,
    /// 非アクティブか最小化で、メインループが止まったことがあるか。
    paused: Cell<bool>,
    active_callback: RefCell<Option<ActiveCallback>>,
    task_switch: RefCell<Option<TaskSwitchBlock>>,
    full_screen: FullScreen,
    /// メインループの終了が決まったか。
    quit: Cell<bool>,
    user_close_enabled: Cell<bool>,
    user_close_requested: Cell<bool>,
    special: SpecialState,
    menu: MenuState,
    /// ツールバー。準備していなければ`None`。
    tool_bar: RefCell<Option<Rc<ToolBar>>>,
    /// 使わなくなり、まだ破棄していないツールバー。
    retired_tool_bars: RefCell<Vec<Rc<ToolBar>>>,
    /// 処理中の、メインウィンドウのウィンドウプロシージャの数。
    proc_depth: Cell<u32>,
    /// 元の大きさに戻ったときに、メニューの行数に合わせて高さを直すか。
    height_pending: Cell<bool>,
    user_window: UserWindowConfig,
    drag_valid: Cell<bool>,
    /// 利用者のウィンドウが、使う前からドロップを受け付けていたか。
    accepted_files: Cell<bool>,
    drag_files: RefCell<DragFiles>,
    end_post_quit_message: Cell<bool>,
}

impl WindowState {
    pub(crate) fn new(config: &WindowConfig) -> Self {
        Self {
            hwnd: Cell::new(None),
            class_name: Cell::new(None),
            not_win: config.not_win,
            layout: Cell::new(config.layout()),
            position: Cell::new(match config.position {
                Some((x, y)) => Position::At(x, y),
                None => Position::Center,
            }),
            revision: Cell::new(0),
            placing: Cell::new(0),
            origin: Cell::new((0, 0)),
            dragged: Cell::new(None),
            z_order: Cell::new(config.z_order),
            visible: Cell::new(config.visible),
            pending_show: Cell::new(None),
            revealing: Cell::new(false),
            maximize_button: Cell::default(),
            maximize_button_pressed: Cell::new(false),
            always_run: Cell::new(config.always_run),
            active: Cell::new(true),
            paused: Cell::new(false),
            active_callback: RefCell::new(None),
            task_switch: RefCell::new(None),
            full_screen: FullScreen::new(config.full_screen),
            quit: Cell::new(false),
            user_close_enabled: Cell::new(config.user_close_enabled),
            user_close_requested: Cell::new(false),
            special: SpecialState::new(),
            menu: MenuState::new(),
            tool_bar: RefCell::default(),
            retired_tool_bars: RefCell::default(),
            proc_depth: Cell::new(0),
            height_pending: Cell::new(false),
            user_window: config.user_window,
            drag_valid: Cell::new(false),
            accepted_files: Cell::new(false),
            drag_files: RefCell::default(),
            // 初期化に失敗したときは送らないように、初期化の最後に設定する。
            end_post_quit_message: Cell::new(false),
        }
    }

    /// メインウィンドウのハンドルを返す。
    pub(crate) fn hwnd(&self) -> Result<HWND, WindowError> {
        self.check_enabled()?;
        self.hwnd.get().ok_or(WindowError::Destroyed)
    }

    /// ウィンドウを使わない設定なら`Error`にする。
    pub(crate) fn check_enabled(&self) -> Result<(), WindowError> {
        if self.not_win {
            return Err(WindowError::Disabled);
        }
        Ok(())
    }

    /// 通知から記録した、アクティブ状態を返す。
    pub(crate) fn is_active(&self) -> bool {
        self.active.get()
    }

    /// 非アクティブでも処理を続ける設定かを返す。
    pub(crate) fn always_runs(&self) -> bool {
        self.always_run.get()
    }

    /// 描画画面の大きさを返す。
    pub(crate) fn screen_size(&self) -> (u32, u32) {
        self.layout.get().screen_size
    }

    /// 設定した、描画画面のうち表示する範囲を返す。
    pub(crate) fn display_area(&self) -> Option<Rect> {
        self.layout.get().display_area
    }

    /// ウィンドウモードなら`true`、フルスクリーンなら`false`を返す。
    pub(crate) fn window_mode(&self) -> bool {
        self.layout.get().window_mode
    }

    /// メインウィンドウが最小化されているかを返す。
    pub(crate) fn is_minimized(&self) -> bool {
        // SAFETY: ハンドルの状態を調べるだけで、無効なハンドルではFALSEが返る。
        self.hwnd
            .get()
            .is_some_and(|hwnd| unsafe { IsIconic(hwnd) }.as_bool())
    }

    fn is_zoomed(&self) -> bool {
        // SAFETY: ハンドルの状態を調べるだけで、無効なハンドルではFALSEが返る。
        self.hwnd
            .get()
            .is_some_and(|hwnd| unsafe { IsZoomed(hwnd) }.as_bool())
    }

    /// 次の配置で、ウィンドウの今の位置を保つようにする。
    ///
    /// フルスクリーンの間と、画面モードを変えている間は、これから使う位置を変えない。ウィンドウがまだ画面全体に
    /// あることや、別の画面モードの大きさで配置されていることがあるためである。
    fn keep_position(&self) {
        if self.window_mode() && !self.full_screen.is_settling() {
            self.position.set(Position::Keep);
        }
    }

    /// 大きさを決める設定と、表示の状態。変わっていないかを比べるために使う。
    fn placement_state(&self) -> (u32, bool, bool) {
        (self.revision.get(), self.is_minimized(), self.is_zoomed())
    }

    /// 表示の状態を変えるのを、後で行うか。隠れている間と、表示している途中では、目標の状態だけを変える。
    fn is_show_deferred(&self) -> bool {
        self.revealing.get() || !self.is_visible()
    }

    /// 今すぐ状態を変えられなければ、次に表示するときの状態を変えて`true`を返す。
    fn defer_show(&self, change: impl FnOnce(&mut ShowState)) -> Result<bool, WindowError> {
        if !self.is_show_deferred() {
            return Ok(false);
        }
        let mut state = self.target_show_state()?;
        change(&mut state);
        self.pending_show.set(Some(state));
        Ok(true)
    }

    fn target_show_state(&self) -> Result<ShowState, WindowError> {
        match self.pending_show.get() {
            Some(state) => Ok(state),
            None => self.show_state(),
        }
    }

    /// ウィンドウの今の状態を返す。
    fn show_state(&self) -> Result<ShowState, WindowError> {
        let minimized = self.is_minimized();
        let maximized = if minimized {
            window_placement(self.hwnd()?)?
                .flags
                .contains(WPF_RESTORETOMAXIMIZED)
        } else {
            self.is_zoomed()
        };
        Ok(ShowState {
            minimized,
            maximized,
        })
    }

    /// ウィンドウを表示し、目標の状態になるまで変える。
    ///
    /// 1回の`ShowWindow`では、目標の状態にならないことがある。途中で呼ばれたコールバックが、目標を変えることも、
    /// ウィンドウを隠すこともあるため、1回ごとに今の状態と目標を比べる。隠した場合は、目標を次の表示まで残す。
    fn show_until_settled(&self) -> Result<(), WindowError> {
        self.pending_show.set(Some(self.target_show_state()?));
        for _ in 0..MAX_ATTEMPTS {
            let hwnd = self.hwnd()?;
            if !self.visible.get() || self.quit.get() {
                // `ShowWindow`の途中で隠すと、続きの処理で表示されることがある。
                if self.is_visible() {
                    show_window(hwnd, SW_HIDE);
                }
                return Ok(());
            }
            let (current, target) = (self.show_state()?, self.target_show_state()?);
            let command = if current.maximized != target.maximized {
                if target.maximized {
                    SW_SHOWMAXIMIZED
                } else {
                    // 最小化しているときは、最大化した状態に戻る。次の`SW_RESTORE`で、最大化を解除する。
                    SW_RESTORE
                }
            } else if current.minimized != target.minimized {
                if target.minimized {
                    SW_MINIMIZE
                } else {
                    SW_RESTORE
                }
            } else if !self.is_visible() {
                SW_SHOW
            } else {
                break;
            };
            show_window(hwnd, command);
        }
        self.pending_show.set(None);
        Ok(())
    }

    /// 隠す設定なのに表示されていれば、隠す。
    ///
    /// 最小化や配置の途中で届いたメッセージの処理で、利用者のコールバックがウィンドウを隠すと、続きの処理で
    /// 表示されることがある。
    fn keep_hidden(&self) {
        if let Some(hwnd) = self.hwnd.get()
            && !self.is_user_window()
            && (!self.visible.get() || self.is_closed())
            && !self.revealing.get()
            && self.is_visible()
        {
            show_window(hwnd, SW_HIDE);
        }
    }

    /// 閉じる操作で、終了が決まったか。
    fn is_closed(&self) -> bool {
        self.quit.get() && self.user_close_requested.get() && self.user_close_enabled.get()
    }

    /// 裏画面のうち、透明にして表示する色を返す。
    pub(crate) fn trans_color(&self) -> Option<ColorU8> {
        self.layout.get().trans_color
    }

    /// メインウィンドウで表示する大きさに、`scale`を掛けた大きさを返す。
    pub(crate) fn scaled_image_size(&self, scale: (f64, f64)) -> Result<(u32, u32), WindowError> {
        let rate = self.extend_rate()?;
        let layout = Layout {
            extend_rate: (rate.0 * scale.0, rate.1 * scale.1),
            ..self.layout.get()
        };
        Ok(layout.image_size())
    }

    fn update_layout(&self, change: impl FnOnce(&mut Layout)) {
        let mut layout = self.layout.get();
        change(&mut layout);
        self.layout.set(layout);
    }

    /// クライアント領域のうち、描画画面を表示する、ツールバーを除いた部分の大きさを返す。
    pub(crate) fn client_size(&self) -> Result<(u32, u32), WindowError> {
        let (width, height) = self.whole_client_size()?;
        Ok((width, height.saturating_sub(self.tool_bar_height())))
    }

    /// ツールバーを含めた、クライアント領域の大きさを返す。
    pub(crate) fn whole_client_size(&self) -> Result<(u32, u32), WindowError> {
        Ok(client_size_of(self.display_hwnd()?)?)
    }
}

impl WindowState {
    /// 枠を含めたウィンドウの矩形を、画面座標で返す。
    pub(crate) fn window_rect(&self) -> Result<Rect, WindowError> {
        let mut rect = RECT::default();
        // SAFETY: `rect`は書き込み可能で、呼び出しの間だけ使われる。
        unsafe { GetWindowRect(self.hwnd()?, &mut rect) }.os("GetWindowRect")?;
        Ok(to_rect(rect))
    }
}

impl Inner {
    /// ウィンドウクラスを登録し、非表示のメインウィンドウを作る。
    pub(crate) fn create_window(
        self: &std::rc::Rc<Self>,
        config: &WindowConfig,
    ) -> Result<(), Error> {
        if config.not_win {
            return Ok(());
        }
        if let Some(hwnd) = config.user_window.hwnd() {
            return Ok(self.attach_user_window(hwnd)?);
        }
        let text = wide("text", &config.text)?;
        let class_name = wide("class_name", &config.class_name)?;
        let class_name_ptr = PCWSTR(class_name.as_ptr());
        let instance = instance()?;
        let icon = config.icon.load(instance).map_err(WindowError::from)?;

        // SAFETY: OSが用意している共有のカーソルとブラシを得るだけで、解放は不要。
        let (cursor, brush) =
            unsafe { (LoadCursorW(None, IDC_ARROW), GetStockObject(BLACK_BRUSH)) };
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(message::window_proc),
            hInstance: instance,
            hIcon: icon,
            hCursor: cursor.os("LoadCursorW").map_err(WindowError::from)?,
            hbrBackground: HBRUSH(brush.0),
            lpszClassName: class_name_ptr,
            ..Default::default()
        };
        // SAFETY: `class`と、それが指す名前は、呼び出しの間有効である。
        if unsafe { RegisterClassExW(&class) } == 0 {
            return Err(WindowError::from(OsError::last("RegisterClassExW")).into());
        }
        // `Vec`を移動しても、`class_name_ptr`が指すヒープ上の位置は変わらない。
        self.window.class_name.set(Some(class_name));

        let mut monitor = match config.display {
            Some(display) => display.monitor()?,
            // SAFETY: 座標を調べるだけで、必ずプライマリモニターが返る。
            None => unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) },
        };
        if config.extend_rate.is_none() && config.client_size.is_none() {
            // 原典と同じく、大きさの指定がなければ、ディスプレイの拡大率に合わせる。
            let dpi = desktop::monitor_dpi(monitor).map_err(WindowError::from)?;
            self.window.update_layout(|layout| {
                layout.extend_rate = desktop::dpi_scale(dpi);
                layout.client_size = layout.image_size();
            });
        }
        // 最小化して始めるときは、元に戻したときに画面モードを変える。
        if !config.minimized {
            let device = monitor_info(monitor).map_err(WindowError::from)?.szDevice;
            let changed = self
                .window
                .with_destination(device, || self.settle_display_mode())?;
            // 画面モードを変えると、`HMONITOR`が変わることがある。
            if changed && let Some(found) = find_monitor(&device).map_err(WindowError::from)? {
                monitor = found;
            }
        }
        let layout = self.window.layout.get();
        let origin = match self.window.position.get() {
            Position::At(x, y) => Some((x, y)),
            Position::Center | Position::Keep => None,
        };
        let (area, work) = monitor_areas(monitor)?;
        let place = Placement::new(&layout, origin, area, work).map_err(WindowError::from)?;
        let mut style = place.style;
        if layout.window_mode && layout.style == WindowStyleMode::StartMaximized {
            style |= WS_MAXIMIZE;
        }
        // SAFETY: クラスは登録済みで、文字列は呼び出しの間有効である。
        // `lpparam`は`Rc`が指すアドレスで、`destroy_window`がウィンドウとの対応を消すまで有効である。
        // ハンドルは、`window_proc`が`WM_NCCREATE`で`self.window.hwnd`に記録する。
        unsafe {
            CreateWindowExW(
                place.ex_style,
                class_name_ptr,
                PCWSTR(text.as_ptr()),
                style,
                place.rect.left,
                place.rect.top,
                place.rect.width() as i32,
                place.rect.height() as i32,
                None,
                None,
                Some(instance),
                Some(std::rc::Rc::as_ptr(self).cast()),
            )
        }
        .os("CreateWindowExW")
        .map_err(WindowError::from)?;
        Ok(())
    }

    /// 描画の準備ができたウィンドウを表示する。
    pub(crate) fn finish_window_init(&self, config: &WindowConfig) -> Result<(), Error> {
        if config.drag_file_valid && !config.not_win {
            self.set_drag_file_valid(true)?;
        }
        let hwnd = self.window.hwnd.get();
        if self.window.is_user_window() {
            self.window.active.set(true);
            return Ok(());
        }
        if let Some(hwnd) = hwnd.filter(|_| config.visible && config.minimized) {
            // SAFETY: このスレッドが作ったウィンドウである。戻り値は以前の表示状態で、失敗ではない。
            let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
        } else if let Some(hwnd) = hwnd.filter(|_| config.visible) {
            // SAFETY: このスレッドが作ったウィンドウである。
            // 前面に出せるかはOSが決めるため、`SetForegroundWindow`と`BringWindowToTop`の失敗は、
            // 初期化の失敗ではない。`ShowWindow`の戻り値は、以前の表示状態である。
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = BringWindowToTop(hwnd);
                if !self.window.window_mode() {
                    let _ = SetForegroundWindow(hwnd);
                }
            }
        } else if config.minimized {
            self.window.defer_show(|state| state.minimized = true)?;
        }
        if hwnd.is_some() && config.z_order != WindowZOrder::Normal {
            self.apply_z_order(config.z_order, false)?;
        }
        // 初期位置は、作成したときだけ使う。
        self.window.position.set(Position::Center);
        // 原典と同じく、作成した直後はアクティブとして扱う。
        self.window.active.set(true);
        if hwnd.is_some() && config.minimized {
            // 使う画面モードを選ぶ。最小化しているため、まだ変えない。
            self.settle_display_mode()?;
        }
        self.window
            .end_post_quit_message
            .set(config.end_post_quit_message && !config.not_win);
        Ok(())
    }

    /// 利用者のコールバックとフックを手放す。
    pub(crate) fn release_window_hooks(&self) {
        self.window.task_switch.replace(None);
        let callback = self.window.active_callback.replace(None);
        self.panics.catch(|| drop(callback));
        let callback = self.window.menu.take_callback();
        self.panics.catch(|| drop(callback));
        self.release_special_callbacks();
        self.release_recovery_callbacks();
    }

    /// ウィンドウを破棄し、クラスの登録を消す。2回目以降は何もしない。
    pub(crate) fn destroy_window(&self) -> Result<(), Error> {
        if self.window.is_user_window() {
            self.detach_user_window();
        }
        let mut result = Ok(());
        if let Some(hwnd) = self.window.hwnd.get() {
            // SAFETY: `Dx`は`!Send`なので、ウィンドウを作ったスレッドから呼んでいる。
            result = unsafe { DestroyWindow(hwnd) }
                .os("DestroyWindow")
                .map_err(WindowError::from);
            if result.is_err() {
                self.window.detach_menu(hwnd);
                self.window.destroy_tool_bars();
                // ウィンドウが残っても、解放後の`Inner`を参照しないようにする。
                // SAFETY: このウィンドウのユーザーデータは、`window_proc`だけが使う。
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            }
            self.window.hwnd.set(None);
        }
        result = result.and(self.release_display_mode());
        if let Some(class_name) = self.window.class_name.take() {
            // SAFETY: `class_name`は終端付きで、呼び出しの間有効である。
            let unregistered =
                unsafe { UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(instance()?)) }
                    .os("UnregisterClassW")
                    .map_err(WindowError::from);
            result = result.and(unregistered);
        }
        if self.window.end_post_quit_message.take() {
            // SAFETY: 呼び出したスレッドのキューに終了を記録するだけで、前提条件はない。
            unsafe { PostQuitMessage(0) };
        }
        Ok(result?)
    }

    /// 設定を変え、ウィンドウモードと、画面モードが変わるときは反映する。失敗したときは元の設定に戻す。
    fn relayout(
        &self,
        position: Position,
        change: impl FnOnce(&mut Layout),
    ) -> Result<(), WindowError> {
        self.window.hwnd()?;
        let old = self.window.layout.get();
        self.window.update_layout(change);
        let revision = self.window.revision.get().wrapping_add(1);
        self.window.revision.set(revision);
        if self.window.is_user_window() {
            // ウィンドウの大きさは変えず、描画画面だけを変える。
            return Ok(());
        }
        // フルスクリーンの間は、ウィンドウモードに戻すときの位置だけを覚える。
        if matches!(position, Position::Keep) {
            self.window.keep_position();
        } else if old.window_mode || matches!(position, Position::At(..)) {
            self.window.position.set(position);
        }
        let result = self.settle_display_mode().and_then(|changed| {
            // フルスクリーンでメニューの表示を変えると、クライアント領域の大きさが変わる。
            let menu_changed = old.shows_menu() != self.window.shows_menu();
            if old.window_mode || changed || menu_changed {
                self.apply_placement()
            } else {
                Ok(())
            }
        });
        // 途中で呼ばれたコールバックが設定を変えていれば、その設定を消さないように、戻さない。
        if result.is_err() && self.window.revision.get() == revision {
            self.window.layout.set(old);
            self.recover_display_mode();
            self.window.update_tool_bar();
        }
        result
    }

    /// 現在の設定に合わせて、ウィンドウの様式、位置、大きさを変える。
    ///
    /// 途中で呼ばれたコールバックが設定を変えると、古い設定で上書きしてしまうため、やり直す。
    fn apply_placement(&self) -> Result<(), WindowError> {
        self.remember_origin()?;
        self.window.placing.update(|depth| depth + 1);
        let mut result = Ok(());
        for _ in 0..MAX_ATTEMPTS {
            let state = || (self.window.revision.get(), self.window.is_minimized());
            let before = state();
            let was_zoomed = self.window.is_zoomed();
            result = self.place_window();
            // 最大化したままにするのは、そのように設定したウィンドウを配置し直したときだけである。
            // 失敗すると、元の最大化に戻す。
            let keeps_maximized = result.is_err() || self.window.layout.get().keeps_maximized();
            let is_remaximized = self.window.is_zoomed() && !(was_zoomed && keeps_maximized);
            // 失敗しても、途中で設定か表示の状態が変わっていれば、新しい状態で試す。
            if before == state() && !is_remaximized {
                break;
            }
        }
        self.window.placing.update(|depth| depth - 1);
        self.window.keep_hidden();
        result
    }

    fn place_window(&self) -> Result<(), WindowError> {
        let hwnd = self.window.library_hwnd()?;
        let layout = self.window.layout.get();
        let (area, work) = monitor_areas(self.window.target_monitor()?)?;
        let zoomed = self.window.is_zoomed();
        let minimized = self.window.is_minimized();
        // SAFETY: 様式を読むだけである。
        let (old_style, old_ex_style) = unsafe {
            (
                GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
            )
        };
        let origin = match self.window.position.get() {
            Position::Center => None,
            Position::At(x, y) => Some((x, y)),
            Position::Keep => Some(self.window.origin.get()),
        };
        let place = Placement::new(&layout, origin, area, work)?;
        if layout.window_mode {
            // 途中で呼ばれたコールバックが位置を保つ設定を変えても、この位置に置く。
            self.window.origin.set((place.rect.left, place.rect.top));
            // 画面を合わせない設定に変えたときと、次に配置するときは、この大きさから始める。
            self.window
                .update_layout(|current| current.client_size = layout.target_client());
        }
        let maximize = zoomed && layout.keeps_maximized();
        if !layout.keeps_maximized() {
            self.window.defer_show(|state| state.maximized = false)?;
        }

        let old_menu = self.window.menu.attached();
        let old_rect = self.window.window_rect()?;
        let managed = WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let ex_style = place.ex_style.0 | (old_ex_style & !managed.0);
        // 表示と最小化の状態は、OSが様式に記録しているため、そのまま残す。メニューを変える途中で呼ばれた
        // コールバックが変えることがあるため、様式を変える直前に調べる。
        let state = WS_VISIBLE.0 | WS_MINIMIZE.0;
        // SAFETY: 様式を読むだけである。
        let shown_state = || unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 } & state;
        let mut kept = 0;
        if self.window.tool_bar.borrow().is_some() {
            // 画面を表示するときに、ツールバーを塗りつぶさないようにする。
            kept |= WS_CLIPCHILDREN.0;
        }
        let change = || -> Result<(), WindowError> {
            self.window.attach_menu(hwnd, layout.shows_menu())?;
            if ex_style != old_ex_style {
                set_window_long(hwnd, GWL_EXSTYLE, ex_style)?;
            }
            set_window_long(hwnd, GWL_STYLE, place.style.0 | kept | shown_state())?;
            #[cfg(feature = "testing")]
            crate::testing::check_placement()?;
            if self.window.is_minimized() {
                set_restored_rect(
                    hwnd,
                    &place,
                    layout.keeps_maximized(),
                    self.window.is_show_deferred(),
                )?;
            } else {
                // SAFETY: このスレッドが作ったウィンドウである。
                unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        place.rect.left,
                        place.rect.top,
                        place.rect.width() as i32,
                        place.rect.height() as i32,
                        SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                }
                .os("SetWindowPos")?;
            }
            self.window.update_tool_bar();
            if layout.window_mode && layout.shows_menu() {
                let (_, height) = layout.target_client();
                self.set_client_height(height + layout.shown_tool_bar_height())?;
            }
            Ok(())
        };
        let result = change();
        if result.is_err() {
            // 返すのは最初の原因なので、戻せなかったことは伝えない。
            let _ = set_window_long(hwnd, GWL_STYLE, (old_style & !state) | shown_state());
            let _ = set_window_long(hwnd, GWL_EXSTYLE, old_ex_style);
            let _ = self.window.set_attached_menu(hwnd, old_menu);
            let is_normal = !minimized && !zoomed && !self.window.is_minimized();
            if is_normal && self.window.window_rect() != Ok(old_rect) {
                // SAFETY: このスレッドが作ったウィンドウである。
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        old_rect.left,
                        old_rect.top,
                        old_rect.width() as i32,
                        old_rect.height() as i32,
                        SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                };
            }
            return result;
        }
        if maximize {
            self.maximize()?;
        }
        Ok(())
    }

    /// 位置を保つときの左上を覚える。
    ///
    /// 配置の途中では、OSの処理が古い位置に戻していることがあるため、配置する位置を覚えたままにする。
    fn remember_origin(&self) -> Result<(), WindowError> {
        if self.window.placing.get() == 0 {
            self.window.origin.set(self.normal_origin()?);
        }
        Ok(())
    }

    /// ウィンドウの左上を、画面座標で返す。最小化や最大化しているときは、元の大きさに戻ったときの位置を返す。
    fn normal_origin(&self) -> Result<(i32, i32), WindowError> {
        let window = &self.window;
        if !window.is_minimized() && !window.is_zoomed() {
            let rect = window.window_rect()?;
            return Ok((rect.left, rect.top));
        }
        let hwnd = window.library_hwnd()?;
        let (area, work) = monitor_areas(window.target_monitor()?)?;
        // SAFETY: 様式を読むだけである。
        let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        let normal = window_placement(hwnd)?.rcNormalPosition;
        let (x, y) = placement::workspace_offset(WINDOW_EX_STYLE(ex_style), area, work);
        Ok((normal.left + x, normal.top + y))
    }

    /// ツールバーを含めたクライアント領域の高さが、`height`になるようにする。
    ///
    /// メニューが1行に収まらないと、その分だけクライアント領域が低くなるため、ウィンドウを高くする。最小化や
    /// 最大化しているときは、元の大きさに戻ったときに直す。フルスクリーンでは、何もしない。
    fn set_client_height(&self, height: u32) -> Result<(), WindowError> {
        let window = &self.window;
        let hwnd = window.library_hwnd()?;
        if !window.window_mode() {
            return Ok(());
        }
        let revision = window.revision.get();
        let mut last = None;
        // 途中で呼ばれたコールバックがメニューの行数を変えると、高さが合わないため、測り直す。
        for _ in 0..MAX_ATTEMPTS {
            // 途中で変わった設定には、呼び出し元が合わせ直す。
            if window.revision.get() != revision {
                break;
            }
            let is_normal = !window.is_minimized() && !window.is_zoomed();
            window.height_pending.set(!is_normal);
            let current = window.whole_client_size()?.1;
            let rect = window.window_rect()?;
            let size = (rect.height(), current);
            // OSが大きさを制限しているときは、繰り返しても変わらない。
            if !is_normal || current == height || last == Some(size) {
                break;
            }
            last = Some(size);
            #[cfg(feature = "testing")]
            crate::testing::check_placement()?;
            let height = i64::from(rect.height()) + i64::from(height) - i64::from(current);
            // SAFETY: このスレッドが作ったウィンドウである。
            unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    rect.width() as i32,
                    height.clamp(0, i32::MAX.into()) as i32,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            }
            .os("SetWindowPos")?;
        }
        Ok(())
    }

    /// 最小化や最大化の間にメニューの行数が変わっていれば、元の大きさに戻ったときに、高さを合わせる。
    fn settle_client_height(&self) -> Result<(), WindowError> {
        let window = &self.window;
        let layout = window.layout.get();
        if !window.height_pending.get()
            || !layout.window_mode
            || window.is_minimized()
            || window.is_zoomed()
        {
            return Ok(());
        }
        window.height_pending.set(false);
        let (width, height) = layout.target_client();
        // OSが大きさを変えたウィンドウは、そのまま残す。
        if !layout.shows_menu() || window.client_size()?.0 != width {
            return Ok(());
        }
        self.settle_height(height + layout.shown_tool_bar_height())
    }

    /// `set_client_height`と同じ。途中で呼ばれたコールバックが設定を変えると、新しい設定に合わせる。
    fn settle_height(&self, height: u32) -> Result<(), WindowError> {
        let state = self.window.placement_state();
        self.keep_client_height(&KeptHeight { height, state }, || Ok(()))
    }

    /// 今のクライアント領域の高さを、`keep_client_height`に渡すために覚える。
    fn kept_height(&self) -> Result<KeptHeight, WindowError> {
        Ok(KeptHeight {
            height: self.window.whole_client_size()?.1,
            state: self.window.placement_state(),
        })
    }

    /// メニューの行数が変わるかもしれない`change`の後も、クライアント領域の高さを`kept`に保つ。
    ///
    /// `kept`を覚えた後に設定か表示の状態が変わっていれば、その高さは使えないため、今の設定に合わせる。
    fn keep_client_height(
        &self,
        kept: &KeptHeight,
        change: impl FnOnce() -> Result<(), OsError>,
    ) -> Result<(), WindowError> {
        let window = &self.window;
        self.remember_origin()?;
        let is_kept = || window.placement_state() == kept.state;
        // 途中で呼ばれたコールバックが変えた位置は、そのまま残す。
        if is_kept() {
            window.keep_position();
        }
        window.placing.update(|depth| depth + 1);
        let mut result = change().map_err(WindowError::from);
        if result.is_ok() && is_kept() {
            result = self.set_client_height(kept.height);
        }
        // 高さを合わせる途中にも、コールバックが呼ばれる。
        let is_kept = is_kept();
        let result = if result.is_err() || is_kept {
            result
        } else {
            self.settle_placement(kept)
        };
        window.placing.update(|depth| depth - 1);
        window.keep_hidden();
        result
    }

    /// メニューを変える途中で設定か表示の状態が変わったウィンドウを、今の設定に合わせる。
    ///
    /// OSの処理が、途中で変わった矩形を古い大きさに戻していることがある。
    fn settle_placement(&self, kept: &KeptHeight) -> Result<(), WindowError> {
        let window = &self.window;
        let (revision, _, was_zoomed) = kept.state;
        let maximized = window.is_zoomed() && window.window_mode();
        // 最大化は解除しない。
        if (maximized && was_zoomed) || (window.is_minimized() && window.revision.get() == revision)
        {
            window.height_pending.set(true);
            return Ok(());
        }
        let revision = window.revision.get();
        self.apply_placement()?;
        if maximized && window.revision.get() == revision {
            self.maximize()?;
        }
        Ok(())
    }

    /// ウィンドウを最大化する。最小化しているときは元に戻したとき、隠れているときは次に表示したときに
    /// 反映する。
    fn maximize(&self) -> Result<(), WindowError> {
        let hwnd = self.window.hwnd()?;
        if self.window.defer_show(|state| state.maximized = true)? {
            return Ok(());
        }
        if self.window.is_minimized() {
            let mut placement = window_placement(hwnd)?;
            placement.flags |= WPF_RESTORETOMAXIMIZED;
            placement.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
            // SAFETY: `placement`は、上で取得した値の一部を変えたものである。
            unsafe { SetWindowPlacement(hwnd, &placement) }.os("SetWindowPlacement")?;
        } else {
            show_window(hwnd, SW_SHOWMAXIMIZED);
        }
        self.window.keep_hidden();
        Ok(())
    }

    /// 隠れているウィンドウを、`pending_show`の状態で表示する。
    fn reveal(&self) -> Result<(), WindowError> {
        // 途中のコールバックから呼ばれた場合は、呼び出し元が続きを行う。
        if self.window.revealing.replace(true) {
            return Ok(());
        }
        let result = self.window.show_until_settled();
        self.window.revealing.set(false);
        result
    }

    fn change_window_mode(&self, window_mode: bool) -> Result<(), Error> {
        self.window.hwnd()?;
        let old = self.window.layout.get();
        if old.window_mode == window_mode {
            return Ok(());
        }
        self.window.library_hwnd()?;
        self.window
            .update_layout(|layout| layout.window_mode = window_mode);
        let revision = self.window.revision.get().wrapping_add(1);
        self.window.revision.set(revision);
        let position = self.window.position.get();
        if !window_mode {
            self.window.position.set(Position::Center);
        }
        let applied = self
            .settle_display_mode()
            .and_then(|_| self.apply_placement());
        if let Err(error) = applied {
            self.window
                .update_layout(|layout| layout.window_mode = old.window_mode);
            // 途中で呼ばれたコールバックが変えた位置は、そのまま残す。
            if self.window.revision.get() == revision {
                self.window.position.set(position);
            }
            self.recover_display_mode();
            self.window.update_tool_bar();
            return Err(error.into());
        }
        // フルスクリーンでは、奥行きの設定によらず手前に出す。
        let order = self.window.z_order.get();
        if order != WindowZOrder::Normal {
            self.apply_z_order(order, false)?;
        }
        if self.window.layout.get().keeps_maximized() {
            self.maximize()?;
        }
        Ok(())
    }

    fn set_graph_mode(&self, width: u32, height: u32) -> Result<(), Error> {
        validate_screen_size(width, height)?;
        self.window.hwnd()?;
        let old = self.window.screen_size();
        if old == (width, height) {
            return Ok(());
        }
        let layout = self.window.layout.get();
        if layout.emulation_320x240 {
            return Err(CoreError::invalid_argument(
                "width, height",
                "`emulation_320x240`の設定では、320×240から変えられません",
            )
            .into());
        }
        visible_area(&Layout {
            screen_size: (width, height),
            ..layout
        })?;
        let screen = self.graphics.prepare_screen(width, height)?;
        let applied = self.relayout(Position::Center, |layout| {
            layout.screen_size = (width, height);
        });
        // 途中で呼ばれたコールバックが大きさを変えていれば、後から設定された方を残す。
        // 失敗したときは、設定が元に戻っていなければ、画面も合わせる。途中でデバイスを作り直した後で、
        // 設定が元に戻ったときも、画面を合わせる。
        let size = self.window.screen_size();
        if size == (width, height) || !self.graphics.main_fits(size) {
            let screen = screen.filter(|screen| screen.size() == size);
            self.graphics.replace_screen(screen, size)?;
        }
        Ok(applied?)
    }
}

fn show_window(hwnd: HWND, command: SHOW_WINDOW_CMD) {
    // SAFETY: 表示状態を変えるだけで、無効なハンドルでは何もしない。戻り値は以前の表示状態で、
    // 失敗ではない。
    let _ = unsafe { ShowWindow(hwnd, command) };
}

fn set_window_long(hwnd: HWND, index: WINDOW_LONG_PTR_INDEX, value: u32) -> Result<(), OsError> {
    // SAFETY: 様式を設定するだけで、ポインターを渡さない。
    unsafe {
        // 以前の値が0の場合と失敗を区別するため、先にエラーを消す。
        SetLastError(WIN32_ERROR(0));
        if SetWindowLongPtrW(hwnd, index, value as isize) == 0 {
            let error = OsError::last("SetWindowLongPtrW");
            if error.code() != 0 {
                return Err(error);
            }
        }
    }
    Ok(())
}

fn window_placement(hwnd: HWND) -> Result<WINDOWPLACEMENT, OsError> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: `placement`は大きさを設定済みで、読み書き可能である。
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.os("GetWindowPlacement")?;
    Ok(placement)
}

/// 最小化しているウィンドウの、元に戻したときの矩形を設定する。
///
/// 最小化中の`SetWindowPos`は、元に戻したときの矩形を変えない。
///
/// `deferred`なら、最大化に戻る状態は変えない。次に表示するときに解除する。
fn set_restored_rect(
    hwnd: HWND,
    place: &Placement,
    keeps_maximized: bool,
    deferred: bool,
) -> Result<(), OsError> {
    let mut placement = window_placement(hwnd)?;
    if !keeps_maximized {
        // 最大化した状態から最小化したウィンドウも、設定した矩形に戻るようにする。
        placement.flags &= !WPF_RESTORETOMAXIMIZED;
    }
    placement.rcNormalPosition = RECT {
        left: place.workspace_rect.left,
        top: place.workspace_rect.top,
        right: place.workspace_rect.right,
        bottom: place.workspace_rect.bottom,
    };
    let set = |show: SHOW_WINDOW_CMD| {
        let placement = WINDOWPLACEMENT {
            showCmd: show.0 as u32,
            ..placement
        };
        // SAFETY: `placement`は、上で取得した値の一部を変えたものである。
        unsafe { SetWindowPlacement(hwnd, &placement) }.os("SetWindowPlacement")
    };
    // 閉じるボタンで隠したウィンドウを、表示しないようにする。
    // SAFETY: 表示状態を調べるだけである。
    let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
    set(if visible { SW_SHOWMINNOACTIVE } else { SW_HIDE })?;
    if keeps_maximized
        || deferred
        || !window_placement(hwnd)?
            .flags
            .contains(WPF_RESTORETOMAXIMIZED)
    {
        return Ok(());
    }
    // フラグを外しても、最大化に戻る状態が残ることがある。その場合は、いったん最大化に戻し、
    // 最大化を解除してから、もう一度最小化する。
    set(SW_SHOWNOACTIVATE)?;
    set(SW_SHOWNOACTIVATE)?;
    set(SW_SHOWMINNOACTIVE)
}

/// モニターの全体と、タスクバーなどを除いた領域を返す。
fn monitor_areas(monitor: HMONITOR) -> Result<(Rect, Rect), WindowError> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info`は大きさを設定済みで、書き込み可能である。
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return Err(OsError::last("GetMonitorInfoW").into());
    }
    Ok((to_rect(info.rcMonitor), to_rect(info.rcWork)))
}

pub(crate) fn to_rect(rect: RECT) -> Rect {
    Rect::new(rect.left, rect.top, rect.right, rect.bottom)
}

pub(crate) fn to_win32(rect: Rect) -> RECT {
    RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

pub(crate) fn instance() -> Result<HINSTANCE, WindowError> {
    // SAFETY: 名前を渡さず、実行ファイル自身のハンドルを得る。解放は不要。
    Ok(unsafe { GetModuleHandleW(None) }
        .os("GetModuleHandleW")?
        .into())
}

/// ウィンドウとメッセージ処理の設定です。
impl DxBuilder {
    /// ウィンドウモードで起動するかを設定します。`ChangeWindowMode`に当たります。
    ///
    /// 既定値は、DxLibと同じ`false`(フルスクリーン)です。フルスクリーンでは、枠のないウィンドウを
    /// モニター全体に広げ、縦横比を保って拡大します。画面モードを変える方法は、
    /// [`DxBuilder::full_screen_resolution_mode`]で選べます。
    pub fn window_mode(mut self, window_mode: bool) -> Self {
        self.window.window_mode = window_mode;
        self
    }

    /// 描画画面の大きさを設定します。`SetGraphMode`に当たります。既定値は640×480です。
    /// [`DxBuilder::user_window`]を使うときは、既定では、そのクライアント領域と同じ大きさになります。
    ///
    /// 幅と高さが1以上16384以下でないと、[`DxBuilder::init`]が`Error`を返します。
    pub fn graph_mode(mut self, width: u32, height: u32) -> Self {
        self.window.screen_size = Some((width, height));
        self
    }

    /// メインウィンドウのタイトルを設定します。`SetMainWindowText`に当たります。
    ///
    /// ヌル文字を含むと、[`DxBuilder::init`]が`Error`を返します。
    pub fn main_window_text(mut self, text: impl Into<String>) -> Self {
        self.window.text = text.into();
        self
    }

    /// メインウィンドウのクラス名を設定します。`SetMainWindowClassName`に当たります。
    ///
    /// 空の名前、ヌル文字を含む名前、UTF-16で255要素を超える名前では、
    /// [`DxBuilder::init`]が`Error`を返します。
    pub fn main_window_class_name(mut self, class_name: impl Into<String>) -> Self {
        self.window.class_name = class_name.into();
        self
    }

    /// ウィンドウを使わないかを設定します。`SetNotWinFlag`に当たります。
    ///
    /// `true`にすると描画も使えません。[`Dx::process_message`]はメッセージを処理せず、常に`true`を返します。
    pub fn not_win(mut self, not_win: bool) -> Self {
        self.window.not_win = not_win;
        self
    }

    /// 非アクティブでも処理を続けるかを設定します。[`Dx::set_always_run_flag`]を参照してください。
    pub fn always_run_flag(mut self, always_run: bool) -> Self {
        self.window.always_run = always_run;
        self
    }

    /// 閉じるボタンで終了するかを設定します。
    /// [`Dx::set_window_user_close_enable_flag`]を参照してください。
    pub fn window_user_close_enable_flag(mut self, enabled: bool) -> Self {
        self.window.user_close_enabled = enabled;
        self
    }

    /// 終了処理で`PostQuitMessage`を呼ぶかを設定します。
    /// [`Dx::set_end_post_quit_message_flag`]を参照してください。
    pub fn end_post_quit_message_flag(mut self, post: bool) -> Self {
        self.window.end_post_quit_message = post;
        self
    }
}

/// ウィンドウとメッセージ処理の関数です。
impl Dx {
    /// ウィンドウメッセージを処理し、キー、マウスのボタン、ジョイパッドの状態を取得します。
    /// `ProcessMessage`に当たります。
    /// 入力された文字をアクティブな入力欄([`Dx::set_active_key_input`])に渡し、
    /// 再生中の動画([`Movie`](crate::Movie))を今の時刻のフレームまで進めます。
    /// 別のスレッドで読み込んだもの([`AsyncLoad`](crate::AsyncLoad))を使えるようにします。
    ///
    /// 続けてよいときは`true`、ウィンドウが閉じられるなどして終了するときは`false`を返します。
    /// 一度`false`を返した後は、常に`false`を返します。
    ///
    /// ウィンドウが非アクティブか最小化されている間は、[`Dx::set_always_run_flag`]で`true`を
    /// 設定していない限り、この関数の中で待ちます。
    ///
    /// # Errors
    ///
    /// - メッセージを待てないときと、フルスクリーンの画面モードを変えられないときは[`Error::Window`]。
    /// - キーやマウスの状態を取得できないときと、接続が変わったジョイパッドを検出し直せないときは[`Error::Input`]。
    /// - 入力欄の操作でクリップボードを使えなかったことや、準備できないジョイパッドがあることを、
    ///   ログに書けないときは[`Error::Log`]。
    /// - [`DrawScreen::Front`](crate::DrawScreen::Front)を描画先にしているときは、[`Dx::screen_flip`]と同じエラー。
    /// - 再生中の動画を復号できないときは[`MovieError::Decode`](crate::MovieError::Decode)。
    ///   その動画の再生は止まり、ほかの動画の再生は続きます。もう一度呼べば、処理を続けられます。
    ///   2つ以上の動画が失敗したときは、最初のエラーだけを返します。
    pub fn process_message(&self) -> Result<bool, Error> {
        self.process_async_change()?;
        let running = self.enter().process_message(self);
        // メッセージの処理中に起きたpanicを、次の呼び出しまで待たずに再開する。
        let inner = self.enter();
        if !running? {
            return Ok(false);
        }
        self.process_async_load();
        inner.update_input()?;
        let input = inner.process_key_input();
        let updated = self.enter().update_movies();
        let copied = self.copy_front_screen();
        // 動画のエラーは1回しか返らないので、優先する。
        updated?;
        input?;
        copied?;
        Ok(true)
    }

    /// メインウィンドウのハンドルを返します。`GetMainWindowHandle`に当たります。
    ///
    /// # Errors
    ///
    /// ウィンドウを使わない設定のときと、ウィンドウが破棄されているときは[`Error::Window`]を返します。
    pub fn main_window_handle(&self) -> Result<HWND, Error> {
        Ok(self.enter().window.hwnd()?)
    }

    /// メインウィンドウのタイトルを変えます。`SetMainWindowText`に当たります。
    ///
    /// # Errors
    ///
    /// ヌル文字を含むときは[`Error::Core`]、ウィンドウがないときは[`Error::Window`]を返します。
    pub fn set_main_window_text(&self, text: &str) -> Result<(), Error> {
        let inner = self.enter();
        let text = wide("text", text)?;
        let hwnd = inner.window.hwnd()?;
        // SAFETY: `text`は終端付きで、呼び出しの間有効である。
        let result = unsafe { SetWindowTextW(hwnd, PCWSTR(text.as_ptr())) }.os("SetWindowTextW");
        self.enter();
        Ok(result.map_err(WindowError::from)?)
    }

    /// ウィンドウモードとフルスクリーンを切り替えます。`ChangeWindowMode`に当たります。
    ///
    /// DxLibと異なり、作成済みの画像などのハンドルはそのまま使えます。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、変更に失敗したときは[`Error::Window`]を返します。失敗したときは元のモードのままです。
    /// ただし、奥行きや最大化だけを反映できなかったときは、新しいモードになっています。
    pub fn change_window_mode(&self, window_mode: bool) -> Result<(), Error> {
        let result = self.enter().change_window_mode(window_mode);
        self.enter();
        result
    }

    /// 描画画面の大きさを変えます。`SetGraphMode`に当たります。
    ///
    /// 今と同じ大きさなら何もしません。異なる大きさにすると、画面の内容は消え、透明な黒になります。
    /// ウィンドウは画面の中央に移ります。DxLibと異なり、作成済みの画像などのハンドルはそのまま使えます。
    /// 描く範囲、カメラ、ワールド行列は、既定の状態に戻ります([`Dx::set_def_transform_matrix`])。
    /// ただし、画像を描画先にしているときは、どれも変わりません。
    ///
    /// # Errors
    ///
    /// - 幅と高さが1以上16384以下でないときと、[`DxBuilder::graph_display_area`]の範囲と重ならない大きさのとき、
    ///   [`DxBuilder::emulation_320x240`]の設定で320×240以外にするときは[`Error::Core`]。
    /// - ウィンドウがないときと、大きさを変えられないときは[`Error::Window`]。
    /// - 画面を作れないときは[`Error::Graphics`]。
    ///
    /// 失敗したときは元の大きさのままです。
    pub fn set_graph_mode(&self, width: u32, height: u32) -> Result<(), Error> {
        let result = self.enter().set_graph_mode(width, height);
        self.enter();
        result
    }

    /// ウィンドウモードかを返します。`GetWindowModeFlag`に当たります。
    pub fn window_mode_flag(&self) -> bool {
        self.enter().window.window_mode()
    }

    /// 非アクティブでも処理を続けるかを設定します。`SetAlwaysRunFlag`に当たります。
    ///
    /// 既定値は`false`で、非アクティブの間は[`Dx::process_message`]の中で待ちます。
    pub fn set_always_run_flag(&self, always_run: bool) {
        self.enter().window.always_run.set(always_run);
    }

    /// 非アクティブでも処理を続けるかを返します。`GetAlwaysRunFlag`に当たります。
    pub fn always_run_flag(&self) -> bool {
        self.enter().window.always_run.get()
    }

    /// 閉じるボタンやAlt+F4で終了するかを設定します。`SetWindowUserCloseEnableFlag`に当たります。
    ///
    /// 既定値は`true`です。`false`にすると、閉じる操作をしてもウィンドウは残ります。操作されたことは、
    /// [`Dx::window_user_close_flag`]で分かります。
    pub fn set_window_user_close_enable_flag(&self, enabled: bool) {
        self.enter().window.user_close_enabled.set(enabled);
    }

    /// 利用者がウィンドウを閉じる操作をしたかを返します。`GetWindowUserCloseFlag`に当たります。
    ///
    /// `reset`が`true`で、閉じるボタンで終了しない設定のときは、操作の記録を消します。
    pub fn window_user_close_flag(&self, reset: bool) -> bool {
        let window = &self.enter().window;
        let requested = window.user_close_requested.get();
        if reset && !window.user_close_enabled.get() {
            window.user_close_requested.set(false);
        }
        requested
    }

    /// ウィンドウを閉じて終了しようとしているかを返します。`GetWindowCloseFlag`に当たります。
    ///
    /// `true`のとき、[`Dx::process_message`]は`false`を返します。
    pub fn window_close_flag(&self) -> bool {
        self.enter().window.quit.get()
    }

    /// 終了処理で`PostQuitMessage`を呼ぶかを設定します。`SetDxLibEndPostQuitMessageFlag`に当たります。
    ///
    /// 終了した後に、利用者のメッセージループも終わらせたいときに`true`にします。
    /// 記録された終了は、同じスレッドで次にメッセージを処理する相手が受け取ります。次に初期化した`Dx`や、
    /// メッセージボックスも対象になるため、既定値はDxLibと異なり`false`です。
    /// ウィンドウを使わない設定では何もしません。
    pub fn set_end_post_quit_message_flag(&self, post: bool) {
        let window = &self.enter().window;
        window.end_post_quit_message.set(post && !window.not_win);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argument_name(result: Result<(), Error>) -> Option<&'static str> {
        match result {
            Err(Error::Core(CoreError::InvalidArgument { name, .. })) => Some(name),
            _ => None,
        }
    }

    #[test]
    fn 画面の大きさは1以上16384以下() {
        assert_eq!(validate_screen_size(1, 16384), Ok(()));
        assert_eq!(validate_screen_size(16384, 1), Ok(()));
        for (width, height, name) in [
            (0, 1, "width"),
            (16385, 1, "width"),
            (1, 0, "height"),
            (1, 16385, "height"),
        ] {
            let result = validate_screen_size(width, height).map_err(Error::from);
            assert_eq!(argument_name(result), Some(name));
        }
    }

    #[test]
    fn 文字列を終端付きのutf16にする() {
        assert_eq!(wide("text", ""), Ok(vec![0]));
        assert_eq!(
            wide("text", "aあ𠮷"),
            Ok(vec![0x61, 0x3042, 0xD842, 0xDFB7, 0])
        );
        assert!(wide("text", "a\0b").is_err());
    }

    #[test]
    fn クラス名の長さを調べる() {
        let config = |class_name: String| WindowConfig {
            class_name,
            ..Default::default()
        };
        assert_eq!(config("a".repeat(255)).validate(), Ok(()));
        for name in [String::new(), "a".repeat(256), "a\0".to_owned()] {
            assert_eq!(argument_name(config(name).validate()), Some("class_name"));
        }
    }
}
