//! メインウィンドウの作成と破棄、メッセージ処理。
//!
//! ウィンドウの機能を追加する作業単位は、このディレクトリに独立したファイルを作る。
//! ウィンドウメッセージを扱う場合は、`message::HANDLERS`に関数を1つ登録する。

mod message;
mod placement;

use std::cell::Cell;

use dxrust_core::Error as CoreError;
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, POINT, RECT, SetLastError, WIN32_ERROR},
        Graphics::Gdi::{
            BLACK_BRUSH,
            GetMonitorInfoW,
            GetStockObject,
            HBRUSH,
            HMONITOR,
            MONITOR_DEFAULTTONEAREST,
            MONITOR_DEFAULTTOPRIMARY,
            MONITORINFO,
            MonitorFromPoint,
            MonitorFromWindow,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            BringWindowToTop,
            CreateWindowExW,
            DestroyWindow,
            GWL_STYLE,
            GWLP_USERDATA,
            GetClientRect,
            GetWindowLongPtrW,
            GetWindowPlacement,
            GetWindowRect,
            IDC_ARROW,
            IsIconic,
            IsWindowVisible,
            LoadCursorW,
            PostQuitMessage,
            RegisterClassExW,
            SW_HIDE,
            SW_SHOW,
            SW_SHOWMINNOACTIVE,
            SWP_FRAMECHANGED,
            SWP_NOACTIVATE,
            SWP_NOZORDER,
            SetForegroundWindow,
            SetWindowLongPtrW,
            SetWindowPlacement,
            SetWindowPos,
            SetWindowTextW,
            ShowWindow,
            UnregisterClassW,
            WINDOW_EX_STYLE,
            WINDOW_STYLE,
            WINDOWPLACEMENT,
            WNDCLASSEXW,
            WS_MINIMIZE,
            WS_VISIBLE,
        },
    },
    core::PCWSTR,
};

#[cfg(feature = "testing")]
pub(crate) use self::message::Message;
use crate::{
    Dx,
    DxBuilder,
    Error,
    Rect,
    WindowError,
    app::Inner,
    error::{OsError, OsResultExt as _},
};

/// Direct3D 11が扱えるテクスチャの最大の大きさ(`D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION`)。
const MAX_SCREEN_SIZE: u32 = 16384;
/// 終端を除いたウィンドウクラス名の最大の長さ。UTF-16の要素数で数える。
const MAX_CLASS_NAME: usize = 255;

/// 配置のたびに設定を変えるコールバックがあっても、終わるようにするための回数の上限。
const MAX_PLACEMENTS: u32 = 8;

/// 初期化前の、ウィンドウとメッセージ処理の設定。
#[derive(Debug, Clone)]
pub(crate) struct WindowConfig {
    window_mode: bool,
    screen_size: (u32, u32),
    text: String,
    class_name: String,
    pub(crate) not_win: bool,
    always_run: bool,
    user_close_enabled: bool,
    end_post_quit_message: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            window_mode: false,
            screen_size: (640, 480),
            text: "dxrust".to_owned(),
            class_name: "dxrust".to_owned(),
            not_win: false,
            always_run: false,
            user_close_enabled: true,
            end_post_quit_message: false,
        }
    }
}

impl WindowConfig {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        let (width, height) = self.screen_size;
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
        Ok(())
    }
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
fn wide(name: &'static str, text: &str) -> Result<Vec<u16>, CoreError> {
    if text.contains('\0') {
        return Err(CoreError::invalid_argument(
            name,
            "ヌル文字を含めることはできません",
        ));
    }
    Ok(text.encode_utf16().chain([0]).collect())
}

/// 初期化後の、ウィンドウとメッセージ処理の状態。
pub(crate) struct WindowState {
    hwnd: Cell<Option<HWND>>,
    /// 登録したウィンドウクラスの名前。登録していない間は`None`。
    class_name: Cell<Option<Vec<u16>>>,
    not_win: bool,
    screen_size: Cell<(u32, u32)>,
    window_mode: Cell<bool>,
    always_run: Cell<bool>,
    active: Cell<bool>,
    /// メインループの終了が決まったか。
    quit: Cell<bool>,
    user_close_enabled: Cell<bool>,
    user_close_requested: Cell<bool>,
    end_post_quit_message: Cell<bool>,
}

impl WindowState {
    pub(crate) fn new(config: &WindowConfig) -> Self {
        Self {
            hwnd: Cell::new(None),
            class_name: Cell::new(None),
            not_win: config.not_win,
            screen_size: Cell::new(config.screen_size),
            window_mode: Cell::new(config.window_mode),
            always_run: Cell::new(config.always_run),
            active: Cell::new(true),
            quit: Cell::new(false),
            user_close_enabled: Cell::new(config.user_close_enabled),
            user_close_requested: Cell::new(false),
            // 初期化に失敗したときは送らないように、初期化の最後に設定する。
            end_post_quit_message: Cell::new(false),
        }
    }

    /// メインウィンドウのハンドルを返す。
    pub(crate) fn hwnd(&self) -> Result<HWND, WindowError> {
        if self.not_win {
            return Err(WindowError::Disabled);
        }
        self.hwnd.get().ok_or(WindowError::Destroyed)
    }

    /// 描画画面の大きさを返す。
    pub(crate) fn screen_size(&self) -> (u32, u32) {
        self.screen_size.get()
    }

    /// ウィンドウモードなら`true`、フルスクリーンなら`false`を返す。
    pub(crate) fn window_mode(&self) -> bool {
        self.window_mode.get()
    }

    /// メインウィンドウが最小化されているかを返す。
    pub(crate) fn is_minimized(&self) -> bool {
        // SAFETY: ハンドルの状態を調べるだけで、無効なハンドルではFALSEが返る。
        self.hwnd
            .get()
            .is_some_and(|hwnd| unsafe { IsIconic(hwnd) }.as_bool())
    }

    /// クライアント領域の大きさを返す。
    pub(crate) fn client_size(&self) -> Result<(u32, u32), WindowError> {
        let mut rect = RECT::default();
        // SAFETY: `rect`は書き込み可能で、呼び出しの間だけ使われる。
        unsafe { GetClientRect(self.hwnd()?, &mut rect) }.os("GetClientRect")?;
        let rect = Rect::new(rect.left, rect.top, rect.right, rect.bottom);
        Ok((rect.width(), rect.height()))
    }
}

impl WindowState {
    /// 枠を含めたウィンドウの矩形を、画面座標で返す。
    pub(crate) fn window_rect(&self) -> Result<Rect, WindowError> {
        let mut rect = RECT::default();
        // SAFETY: `rect`は書き込み可能で、呼び出しの間だけ使われる。
        unsafe { GetWindowRect(self.hwnd()?, &mut rect) }.os("GetWindowRect")?;
        Ok(Rect::new(rect.left, rect.top, rect.right, rect.bottom))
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
        let text = wide("text", &config.text)?;
        let class_name = wide("class_name", &config.class_name)?;
        let class_name_ptr = PCWSTR(class_name.as_ptr());
        let instance = instance()?;

        // SAFETY: OSが用意している共有のカーソルとブラシを得るだけで、解放は不要。
        let (cursor, brush) =
            unsafe { (LoadCursorW(None, IDC_ARROW), GetStockObject(BLACK_BRUSH)) };
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(message::window_proc),
            hInstance: instance,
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

        // SAFETY: 座標を調べるだけで、必ずプライマリモニターが返る。
        let monitor = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
        let place = self.window.placement(monitor)?;
        // SAFETY: クラスは登録済みで、文字列は呼び出しの間有効である。
        // `lpparam`は`Rc`が指すアドレスで、`destroy_window`がウィンドウとの対応を消すまで有効である。
        // ハンドルは、`window_proc`が`WM_NCCREATE`で`self.window.hwnd`に記録する。
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name_ptr,
                PCWSTR(text.as_ptr()),
                place.style,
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
    pub(crate) fn finish_window_init(&self, config: &WindowConfig) {
        if let Some(hwnd) = self.window.hwnd.get() {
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
        }
        // 原典と同じく、作成した直後はアクティブとして扱う。
        self.window.active.set(true);
        self.window
            .end_post_quit_message
            .set(config.end_post_quit_message && !config.not_win);
    }

    /// ウィンドウを破棄し、クラスの登録を消す。2回目以降は何もしない。
    pub(crate) fn destroy_window(&self) -> Result<(), Error> {
        let mut result = Ok(());
        if let Some(hwnd) = self.window.hwnd.get() {
            // SAFETY: `Dx`は`!Send`なので、ウィンドウを作ったスレッドから呼んでいる。
            result = unsafe { DestroyWindow(hwnd) }.os("DestroyWindow");
            if result.is_err() {
                // ウィンドウが残っても、解放後の`Inner`を参照しないようにする。
                // SAFETY: このウィンドウのユーザーデータは、`window_proc`だけが使う。
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            }
            self.window.hwnd.set(None);
        }
        if let Some(class_name) = self.window.class_name.take() {
            // SAFETY: `class_name`は終端付きで、呼び出しの間有効である。
            let unregistered =
                unsafe { UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(instance()?)) }
                    .os("UnregisterClassW");
            result = result.and(unregistered);
        }
        if self.window.end_post_quit_message.take() {
            // SAFETY: 呼び出したスレッドのキューに終了を記録するだけで、前提条件はない。
            unsafe { PostQuitMessage(0) };
        }
        result.map_err(|error| WindowError::from(error).into())
    }

    /// 現在の画面の大きさとモードに合わせて、ウィンドウの様式、位置、大きさを変える。
    ///
    /// 途中で呼ばれたコールバックが設定を変えると、古い設定で上書きしてしまうため、やり直す。
    fn apply_placement(&self) -> Result<(), WindowError> {
        for _ in 0..MAX_PLACEMENTS {
            let target = (self.window.window_mode(), self.window.screen_size());
            self.place_window()?;
            if target == (self.window.window_mode(), self.window.screen_size()) {
                break;
            }
        }
        Ok(())
    }

    fn place_window(&self) -> Result<(), WindowError> {
        let hwnd = self.window.hwnd()?;
        // SAFETY: ウィンドウの位置を調べるだけで、必ずいずれかのモニターが返る。
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let place = self.window.placement(monitor)?;

        // SAFETY: 様式を読むだけである。
        let old_style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
        // 表示と最小化の状態は、OSが様式に記録しているため、そのまま残す。
        let kept = old_style & (WS_VISIBLE.0 | WS_MINIMIZE.0);
        set_style(hwnd, place.style.0 | kept)?;
        let moved = if self.window.is_minimized() {
            set_restored_rect(hwnd, &place)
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
            .os("SetWindowPos")
        };
        if moved.is_err() {
            // 返すのは最初の原因なので、様式を戻せなかったことは伝えない。
            let _ = set_style(hwnd, old_style);
        }
        Ok(moved?)
    }

    fn change_window_mode(&self, window_mode: bool) -> Result<(), Error> {
        self.window.hwnd()?;
        let old = self.window.window_mode.replace(window_mode);
        if old != window_mode
            && let Err(error) = self.apply_placement()
        {
            self.window.window_mode.set(old);
            return Err(error.into());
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
        let screen = self.graphics.prepare_screen(width, height)?;
        self.window.screen_size.set((width, height));
        let applied = self.apply_placement();
        // 途中で呼ばれたコールバックが大きさを変えていれば、後から設定された方を残す。
        if self.window.screen_size() != (width, height) {
            return Ok(applied?);
        }
        if let Err(error) = applied {
            self.window.screen_size.set(old);
            return Err(error.into());
        }
        self.graphics.replace_screen(screen);
        Ok(())
    }
}

fn set_style(hwnd: HWND, style: u32) -> Result<(), OsError> {
    // SAFETY: 様式を設定するだけで、ポインターを渡さない。
    unsafe {
        // 以前の値が0の場合と失敗を区別するため、先にエラーを消す。
        SetLastError(WIN32_ERROR(0));
        if SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize) == 0 {
            let error = OsError::last("SetWindowLongPtrW");
            if error.code() != 0 {
                return Err(error);
            }
        }
    }
    Ok(())
}

/// 最小化しているウィンドウの、元に戻したときの矩形を設定する。
///
/// 最小化中の`SetWindowPos`は、元に戻したときの矩形を変えない。
fn set_restored_rect(hwnd: HWND, place: &Placement) -> Result<(), OsError> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: `placement`は大きさを設定済みで、読み書き可能である。
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.os("GetWindowPlacement")?;
    // 閉じるボタンで隠したウィンドウを、表示しないようにする。
    // SAFETY: 表示状態を調べるだけである。
    let show = if unsafe { IsWindowVisible(hwnd) }.as_bool() {
        SW_SHOWMINNOACTIVE
    } else {
        SW_HIDE
    };
    placement.showCmd = show.0 as u32;
    placement.rcNormalPosition = RECT {
        left: place.workspace_rect.left,
        top: place.workspace_rect.top,
        right: place.workspace_rect.right,
        bottom: place.workspace_rect.bottom,
    };
    // SAFETY: `placement`は、上で取得した値の一部を変えたものである。
    unsafe { SetWindowPlacement(hwnd, &placement) }.os("SetWindowPlacement")
}

struct Placement {
    style: WINDOW_STYLE,
    rect: Rect,
    /// 作業領域座標で表した`rect`。
    workspace_rect: Rect,
}

impl WindowState {
    fn placement(&self, monitor: HMONITOR) -> Result<Placement, WindowError> {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info`は大きさを設定済みで、書き込み可能である。
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return Err(OsError::last("GetMonitorInfoW").into());
        }
        let [area, work] = [info.rcMonitor, info.rcWork]
            .map(|rect| Rect::new(rect.left, rect.top, rect.right, rect.bottom));
        let (style, rect) = if self.window_mode() {
            let style = placement::WINDOW_MODE_STYLE;
            let (width, height) = self.screen_size();
            let frame = placement::frame(style, width, height)?;
            (style, placement::center(frame, (width, height), area, work))
        } else {
            (placement::FULL_SCREEN_STYLE, area)
        };
        Ok(Placement {
            style,
            rect,
            workspace_rect: placement::to_workspace(rect, area, work),
        })
    }
}

fn instance() -> Result<HINSTANCE, WindowError> {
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
    /// モニター全体に広げ、縦横比を保って拡大します。
    pub fn window_mode(mut self, window_mode: bool) -> Self {
        self.window.window_mode = window_mode;
        self
    }

    /// 描画画面の大きさを設定します。`SetGraphMode`に当たります。既定値は640×480です。
    ///
    /// 幅と高さが1以上16384以下でないと、[`DxBuilder::init`]が`Error`を返します。
    pub fn graph_mode(mut self, width: u32, height: u32) -> Self {
        self.window.screen_size = (width, height);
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
    /// ウィンドウメッセージを処理します。`ProcessMessage`に当たります。
    ///
    /// 続けてよいときは`true`、ウィンドウが閉じられるなどして終了するときは`false`を返します。
    /// 一度`false`を返した後は、常に`false`を返します。
    ///
    /// ウィンドウが非アクティブか最小化されている間は、[`Dx::set_always_run_flag`]で`true`を
    /// 設定していない限り、この関数の中で待ちます。
    ///
    /// # Errors
    ///
    /// メッセージを待てないときは[`Error::Window`]を返します。
    pub fn process_message(&self) -> Result<bool, Error> {
        let running = self.enter().process_message();
        // メッセージの処理中に起きたpanicを、次の呼び出しまで待たずに再開する。
        self.enter();
        Ok(running?)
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
    pub fn change_window_mode(&self, window_mode: bool) -> Result<(), Error> {
        let result = self.enter().change_window_mode(window_mode);
        self.enter();
        result
    }

    /// 描画画面の大きさを変えます。`SetGraphMode`に当たります。
    ///
    /// 今と同じ大きさなら何もしません。異なる大きさにすると、画面の内容は消え、透明な黒になります。
    /// ウィンドウは画面の中央に移ります。DxLibと異なり、作成済みの画像などのハンドルはそのまま使えます。
    ///
    /// # Errors
    ///
    /// - 幅と高さが1以上16384以下でないときは[`Error::Core`]。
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
