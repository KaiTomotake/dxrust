//! ウィンドウのツールバー。
//!
//! クライアント領域の一番上に、OSのツールバーを子ウィンドウとして置く。描画画面は、その下に表示する。

use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};

use dxrust_core::{BaseImage, ColorData, Error as CoreError};
use windows::{
    Win32::{
        Foundation::{E_FAIL, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{BITMAP, GetObjectW, HBITMAP},
        UI::{
            Controls::{
                BTNS_BUTTON,
                BTNS_CHECK,
                BTNS_GROUP,
                BTNS_SEP,
                ICC_BAR_CLASSES,
                INITCOMMONCONTROLSEX,
                InitCommonControlsEx,
                TB_ADDBITMAP,
                TB_ADDBUTTONSW,
                TB_AUTOSIZE,
                TB_BUTTONSTRUCTSIZE,
                TB_GETSTATE,
                TB_SETBITMAPSIZE,
                TB_SETSTATE,
                TBADDBITMAP,
                TBBUTTON,
                TBSTATE_CHECKED,
                TBSTATE_ENABLED,
                TBSTATE_INDETERMINATE,
                TBSTATE_PRESSED,
                TOOLBARCLASSNAMEW,
            },
            WindowsAndMessaging::{
                CreateWindowExW,
                DestroyWindow,
                GetWindowRect,
                IMAGE_BITMAP,
                LR_CREATEDIBSECTION,
                LoadImageW,
                SW_HIDE,
                SW_SHOWNA,
                SendMessageW,
                WINDOW_EX_STYLE,
                WM_COMMAND,
                WM_SIZE,
                WS_CHILD,
            },
        },
    },
    core::PCWSTR,
};

use super::{
    MAX_ATTEMPTS,
    WindowState,
    instance,
    menu::is_same,
    message::Message,
    placement::Position,
    show_window,
    to_rect,
};
use crate::{
    DibGraph,
    DibGraphOptions,
    Dx,
    Error,
    LoadImageOptions,
    ResourceId,
    SystemError,
    WindowError,
    app::Inner,
    error::{OsError, OsResultExt as _},
};

/// ツールバーに渡せる、1つのボタンの画像の最大の幅と高さ。16ビットの符号付きの値で渡す。
const MAX_BUTTON_SIZE: u32 = i16::MAX as u32;

/// 区切りの番号。ボタンの番号と重ならないように、16ビットに収まらない値にする。
const SEPARATOR_ID: i32 = 0x1_0000;

/// ツールバーのボタンに使う画像です。すべてのボタンの画像を、左から順に、同じ幅で並べたものです。
#[derive(Debug, Clone, Copy)]
pub enum ToolBarImage<'a> {
    /// 画像ファイル。[`Dx::create_base_image_to_file`]で読める形式を使えます。
    File(&'a Path),
    /// イメージ。
    BaseImage(&'a BaseImage),
    /// ビットマップのリソース(`RT_BITMAP`)。[`Dx::set_resource_module`]で設定したモジュールから探します。
    Resource(ResourceId<'a>),
}

/// ツールバーのボタンの種類です。DxLibの`TOOLBUTTON_TYPE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToolBarButtonType {
    /// 普通のボタンです。`TOOLBUTTON_TYPE_NORMAL`に当たります。
    #[default]
    Normal,
    /// 押すたびに、押した状態と離した状態が切り替わります。`TOOLBUTTON_TYPE_CHECK`に当たります。
    Check,
    /// 押すと、隣り合うほかの`Group`のボタンが離した状態になります。グループは、[`Dx::add_tool_bar_sep`]の隙間などで分けます。
    /// `TOOLBUTTON_TYPE_GROUP`に当たります。
    Group,
}

/// ツールバーのボタンの状態です。DxLibの`TOOLBUTTON_STATE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToolBarButtonState {
    /// 押せます。`TOOLBUTTON_STATE_ENABLE`に当たります。
    #[default]
    Enable,
    /// 押された状態です。`TOOLBUTTON_STATE_PRESSED`に当たります。
    Pressed,
    /// 押せません。`TOOLBUTTON_STATE_DISABLE`に当たります。
    Disable,
    /// 押された状態で、押せません。`TOOLBUTTON_STATE_PRESSED_DISABLE`に当たります。
    PressedDisable,
}

impl ToolBarButtonState {
    fn is_pressed(self) -> bool {
        matches!(self, Self::Pressed | Self::PressedDisable)
    }

    /// `TBSTATE_…`の値を返す。
    fn to_win32(self, button_type: ToolBarButtonType) -> u32 {
        let pressed = match button_type {
            ToolBarButtonType::Normal => TBSTATE_PRESSED,
            ToolBarButtonType::Check | ToolBarButtonType::Group => TBSTATE_CHECKED,
        };
        let enabled = match self {
            Self::Enable | Self::Pressed => TBSTATE_ENABLED,
            Self::Disable | Self::PressedDisable => TBSTATE_INDETERMINATE,
        };
        if self.is_pressed() {
            enabled | pressed
        } else {
            enabled
        }
    }
}

struct Button {
    id: u16,
    button_type: ToolBarButtonType,
    image_index: u32,
    /// 最後に設定した状態。
    state: Cell<ToolBarButtonState>,
    /// 前に調べた後で押されたか。
    clicked: Cell<bool>,
}

/// ツールバーに並べるもの。作り直したツールバーと、元のツールバーで共有する。
#[derive(Clone)]
enum Item {
    Button(Rc<Button>),
    Separator,
}

impl Item {
    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Button(a), Self::Button(b)) => Rc::ptr_eq(a, b),
            (Self::Separator, Self::Separator) => true,
            _ => false,
        }
    }

    /// 加えるときに渡す値を返す。`index`は、左から数えた番号。
    fn to_win32(&self, index: usize) -> TBBUTTON {
        match self {
            Self::Button(button) => TBBUTTON {
                iBitmap: button.image_index as i32,
                idCommand: button.id.into(),
                fsState: button.state.get().to_win32(button.button_type) as u8,
                fsStyle: match button.button_type {
                    ToolBarButtonType::Normal => BTNS_BUTTON,
                    ToolBarButtonType::Check => BTNS_CHECK,
                    ToolBarButtonType::Group => BTNS_CHECK | BTNS_GROUP,
                } as u8,
                ..Default::default()
            },
            Self::Separator => TBBUTTON {
                idCommand: SEPARATOR_ID.saturating_add(i32::try_from(index).unwrap_or(i32::MAX)),
                fsState: TBSTATE_ENABLED as u8,
                fsStyle: BTNS_SEP as u8,
                ..Default::default()
            },
        }
    }
}

/// ツールバーのウィンドウ。
pub(super) struct ToolBar {
    hwnd: HWND,
    /// ボタンの画像の数。
    image_num: u32,
    /// クライアント領域のうち、ツールバーが使う高さ。
    height: u32,
    items: RefCell<Vec<Item>>,
    /// ツールバーが使う間、残しておく画像。ウィンドウを破棄した後に解放する。
    image: Rc<DibGraph>,
}

impl Drop for ToolBar {
    fn drop(&mut self) {
        // SAFETY: このスレッドが作ったウィンドウである。親のウィンドウと一緒に破棄されていれば、失敗するだけである。
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

impl ToolBar {
    /// 非表示のツールバーを作る。
    fn new(parent: HWND, image: Rc<DibGraph>, image_num: u32) -> Result<Self, Error> {
        let (width, height) = bitmap_size(image.handle())?;
        let invalid = |name, reason| Error::from(CoreError::invalid_argument(name, reason));
        if image_num == 0 || image_num > width {
            return Err(invalid("div_num", "1以上、画像の幅以下にしてください"));
        }
        let button_width = width / image_num;
        if button_width > MAX_BUTTON_SIZE || height > MAX_BUTTON_SIZE {
            let reason = "1つのボタンの幅と高さを、32767以下にしてください";
            return Err(invalid("image", reason));
        }
        let (hwnd, bar_height) = create(parent, image.handle(), image_num, (button_width, height))?;
        Ok(Self {
            hwnd,
            image_num,
            height: bar_height,
            items: RefCell::default(),
            image,
        })
    }

    /// 空のツールバーに、`items`を並べる。切り替わるボタンは、`source`での今の状態にする。
    fn fill(&self, source: &Self, items: Vec<Item>) -> Result<(), OsError> {
        for (index, item) in items.iter().enumerate() {
            let mut value = item.to_win32(index);
            if let Item::Button(button) = item
                && button.button_type != ToolBarButtonType::Normal
                && let Some(state) = source.os_state(button.id)
            {
                // 押している途中であることは、引き継がない。
                value.fsState = (state & !TBSTATE_PRESSED) as u8;
            }
            self.send_button(&value)?;
        }
        self.items.replace(items);
        Ok(())
    }

    fn send(&self, message: u32, wparam: usize, lparam: isize) -> isize {
        send(self.hwnd, message, wparam, lparam)
    }

    /// 番号が`id`のボタンの、`TBSTATE_…`の値を返す。まだ加えていなければ`None`。
    fn os_state(&self, id: u16) -> Option<u32> {
        let state = self.send(TB_GETSTATE, id.into(), 0) as i32;
        (state != -1).then_some(state as u32)
    }

    fn send_button(&self, button: &TBBUTTON) -> Result<(), OsError> {
        // `button`は、メッセージの処理が終わるまで有効である。
        if self.send(TB_ADDBUTTONSW, 1, std::ptr::from_ref(button) as isize) == 0 {
            return Err(OsError::new("TB_ADDBUTTONS", E_FAIL));
        }
        Ok(())
    }

    /// 右端に加える。ツールバーがメッセージを処理している間は、呼んではならない。
    fn add(&self, item: Item) -> Result<(), OsError> {
        let index = self.items.borrow().len();
        // 途中で呼ばれたコールバックが作り直しても残るように、先に加えておく。
        self.items.borrow_mut().push(item.clone());
        let result = self.send_button(&item.to_win32(index));
        if result.is_err() {
            let mut items = self.items.borrow_mut();
            if let Some(index) = items.iter().rposition(|it| it.is_same(&item)) {
                items.remove(index);
            }
        }
        result
    }

    fn button(&self, id: u16) -> Result<Rc<Button>, WindowError> {
        self.items
            .borrow()
            .iter()
            .find_map(|item| match item {
                Item::Button(button) if button.id == id => Some(button.clone()),
                _ => None,
            })
            .ok_or(WindowError::ToolBarButtonNotFound)
    }
}

/// ツールバーのウィンドウに、メッセージを送る。
///
/// ポインターを渡すメッセージでは、指す先が、呼び出しの間有効でなければならない。
fn send(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: このスレッドのウィンドウに送る。ポインターを渡す場合は、呼び出し元が、呼び出しの間有効なものを渡す。
    unsafe { SendMessageW(hwnd, message, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
}

fn bitmap_size(bitmap: HBITMAP) -> Result<(u32, u32), Error> {
    let mut info = BITMAP::default();
    // SAFETY: `info`は、渡した大きさの、書き込み可能な領域である。
    let written = unsafe {
        GetObjectW(
            bitmap.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut info).cast()),
        )
    };
    if written == 0 {
        return Err(WindowError::from(OsError::new("GetObjectW", E_FAIL)).into());
    }
    Ok((info.bmWidth.unsigned_abs(), info.bmHeight.unsigned_abs()))
}

/// ツールバーのウィンドウを作り、ボタンの画像を設定する。ハンドルと高さを返す。
fn create(
    parent: HWND,
    image: HBITMAP,
    image_num: u32,
    size: (u32, u32),
) -> Result<(HWND, u32), WindowError> {
    let classes = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES,
    };
    // SAFETY: `classes`は大きさを設定済みである。
    unsafe { InitCommonControlsEx(&classes) }
        .ok()
        .os("InitCommonControlsEx")?;
    // SAFETY: クラスは登録済みで、親は、このスレッドのウィンドウである。
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            TOOLBARCLASSNAMEW,
            PCWSTR::null(),
            WS_CHILD,
            0,
            0,
            0,
            0,
            Some(parent),
            None,
            Some(instance()?),
            None,
        )
    }
    .os("CreateWindowExW")?;
    let height = prepare(hwnd, image, image_num, size);
    if height.is_err() {
        // SAFETY: 上で作ったウィンドウである。返すのは最初の原因なので、破棄できなかったことは伝えない。
        let _ = unsafe { DestroyWindow(hwnd) };
    }
    Ok((hwnd, height?))
}

/// ボタンの画像を設定し、ツールバーの高さを返す。
fn prepare(hwnd: HWND, image: HBITMAP, image_num: u32, size: (u32, u32)) -> Result<u32, OsError> {
    send(hwnd, TB_BUTTONSTRUCTSIZE, size_of::<TBBUTTON>(), 0);
    // 大きさは、画像を加える前に設定しなければならない。
    let packed = (size.1 << 16 | size.0) as isize;
    if send(hwnd, TB_SETBITMAPSIZE, 0, packed) == 0 {
        return Err(OsError::new("TB_SETBITMAPSIZE", E_FAIL));
    }
    let bitmap = TBADDBITMAP {
        hInst: HINSTANCE::default(),
        nID: image.0 as usize,
    };
    // `bitmap`は、メッセージの処理が終わるまで有効である。
    let address = (&raw const bitmap) as isize;
    if send(hwnd, TB_ADDBITMAP, image_num as usize, address) as i32 == -1 {
        return Err(OsError::new("TB_ADDBITMAP", E_FAIL));
    }
    send(hwnd, TB_AUTOSIZE, 0, 0);
    let mut rect = RECT::default();
    // SAFETY: `rect`は書き込み可能である。
    unsafe { GetWindowRect(hwnd, &mut rect) }.os("GetWindowRect")?;
    Ok(to_rect(rect).height())
}

impl WindowState {
    /// クライアント領域の上端で、ツールバーが使っている高さを返す。
    pub(crate) fn tool_bar_height(&self) -> u32 {
        self.layout.get().shown_tool_bar_height()
    }

    /// 今の設定に合わせて、ツールバーを表示するか隠し、幅をウィンドウに合わせる。
    pub(super) fn update_tool_bar(&self) {
        let tool_bar = self.tool_bar.borrow().clone();
        if let Some(tool_bar) = tool_bar {
            let shows = self.tool_bar_height() != 0;
            tool_bar.send(TB_AUTOSIZE, 0, 0);
            show_window(tool_bar.hwnd, if shows { SW_SHOWNA } else { SW_HIDE });
        }
    }

    /// 使わなくなったツールバーを隠し、破棄できるときに破棄する。
    ///
    /// ツールバーがメッセージを処理している途中で破棄すると、戻ったOSの処理が、なくなったボタンを使うおそれがある。
    /// 利用者の関数は、親のウィンドウプロシージャからだけ呼ばれるので、その外なら途中ではない。
    fn retire_tool_bar(&self, tool_bar: Option<Rc<ToolBar>>) {
        if let Some(tool_bar) = tool_bar {
            show_window(tool_bar.hwnd, SW_HIDE);
            self.retired_tool_bars.borrow_mut().push(tool_bar);
        }
        self.release_retired_tool_bars();
    }

    /// 使わなくなったツールバーを、ウィンドウプロシージャの外なら破棄する。
    pub(super) fn release_retired_tool_bars(&self) {
        if self.proc_depth.get() == 0 {
            let retired = self.retired_tool_bars.take();
            drop(retired);
        }
    }

    /// 破棄されるウィンドウのツールバーを、すべて破棄する。
    pub(super) fn destroy_tool_bars(&self) {
        // 親より先に破棄し、ツールバーが使っている画像を、その後で解放する。
        let (current, retired) = (self.tool_bar.take(), self.retired_tool_bars.take());
        drop((current, retired));
    }

    fn current_tool_bar(&self) -> Result<Rc<ToolBar>, WindowError> {
        self.library_hwnd()?;
        self.tool_bar
            .borrow()
            .clone()
            .ok_or(WindowError::ToolBarNotCreated)
    }
}

/// ツールバーの幅をウィンドウに合わせ、ボタンが押されたことを記録する。
pub(super) fn handle_tool_bar(inner: &Inner, message: &Message) -> Option<LRESULT> {
    let window = &inner.window;
    let tool_bar = window.tool_bar.borrow().clone();
    match message.id {
        WM_SIZE => {
            tool_bar?.send(TB_AUTOSIZE, 0, 0);
            None
        }
        WM_COMMAND if message.lparam.0 != 0 => {
            // 先に呼ばれた利用者の関数が作り直していれば、押されたのは元のツールバーである。
            let source = tool_bar
                .into_iter()
                .chain(window.retired_tool_bars.borrow().iter().cloned())
                .find(|tool_bar| message.lparam.0 == tool_bar.hwnd.0 as isize)?;
            if let Ok(button) = source.button(message.wparam.0 as u16) {
                button.clicked.set(true);
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}

impl Inner {
    /// 新しいツールバーに替えるか、なくす。失敗したときは元に戻す。
    fn replace_tool_bar(&self, tool_bar: Option<Rc<ToolBar>>) -> Result<(), WindowError> {
        let window = &self.window;
        let height = tool_bar.as_ref().map_or(0, |tool_bar| tool_bar.height);
        let old = window.tool_bar.replace(tool_bar.clone());
        let result = self.relayout_tool_bar(height);
        let is_current = is_same(window.tool_bar.borrow().as_ref(), tool_bar.as_ref());
        // 途中で呼ばれたコールバックが替えていれば、そのまま残す。
        let unused = if result.is_err() && is_current {
            let height = old.as_ref().map_or(0, |tool_bar| tool_bar.height);
            let new = window.tool_bar.replace(old);
            window.update_layout(|layout| layout.tool_bar_height = height);
            window.update_tool_bar();
            new
        } else {
            old
        };
        window.retire_tool_bar(unused);
        result
    }

    fn relayout_tool_bar(&self, height: u32) -> Result<(), WindowError> {
        if self.window.layout.get().tool_bar_height != height {
            self.relayout(Position::Keep, |layout| layout.tool_bar_height = height)?;
        }
        self.window.update_tool_bar();
        Ok(())
    }

    fn setup_tool_bar(&self, image: DibGraph, image_num: u32) -> Result<(), Error> {
        let hwnd = self.window.library_hwnd()?;
        let tool_bar = ToolBar::new(hwnd, Rc::new(image), image_num)?;
        Ok(self.replace_tool_bar(Some(Rc::new(tool_bar)))?)
    }

    fn delete_tool_bar(&self) -> Result<(), WindowError> {
        self.window.library_hwnd()?;
        if self.window.tool_bar.borrow().is_none() {
            return Ok(());
        }
        self.replace_tool_bar(None)
    }

    fn load_tool_bar_resource(&self, name: ResourceId<'_>) -> Result<DibGraph, Error> {
        let bitmap = self.with_resource(name, |module, name| {
            // SAFETY: モジュールは、実行ファイルか、`set_resource_module`の条件を満たすものである。
            // 名前は、番号か、呼び出しの間有効な終端付きの文字列である。
            unsafe {
                LoadImageW(
                    Some(module.into()),
                    name,
                    IMAGE_BITMAP,
                    0,
                    0,
                    LR_CREATEDIBSECTION,
                )
            }
            .os("LoadImageW")
        })?;
        let bitmap = bitmap.map_err(SystemError::from)?;
        // SAFETY: `IMAGE_BITMAP`では、呼び出し側が解放する、新しいビットマップが返る。
        Ok(unsafe { DibGraph::from_handle(HBITMAP(bitmap.0)) })
    }

    /// 並べるものを`change`で変え、ツールバーを作り直す。
    ///
    /// ボタンを1つずつ変えると、ツールバーがメッセージを処理している途中に、使っているボタンがなくなるおそれが
    /// ある。`change`は、途中で呼ばれたコールバックがツールバーを替えると、もう一度呼ばれる。
    fn rebuild_tool_bar(
        &self,
        change: impl Fn(&ToolBar, &mut Vec<Item>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let window = &self.window;
        for attempt in 1.. {
            let current = window.current_tool_bar()?;
            let hwnd = window.library_hwnd()?;
            let new = Rc::new(ToolBar::new(
                hwnd,
                current.image.clone(),
                current.image_num,
            )?);
            let mut items = current.items.borrow().clone();
            let filled = change(&current, &mut items)
                .and_then(|()| Ok(new.fill(&current, items).map_err(WindowError::from)?));
            let is_current = is_same(window.tool_bar.borrow().as_ref(), Some(&current));
            if filled.is_err() || (!is_current && attempt < MAX_ATTEMPTS) {
                window.retire_tool_bar(Some(new));
                filled?;
                continue;
            }
            self.replace_tool_bar(Some(new))?;
            break;
        }
        Ok(())
    }

    fn add_tool_bar_item(
        &self,
        item: &Item,
        check: impl Fn(&ToolBar) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.window.proc_depth.get() == 0 {
            let tool_bar = self.window.current_tool_bar()?;
            check(&tool_bar)?;
            return Ok(tool_bar.add(item.clone()).map_err(WindowError::from)?);
        }
        self.rebuild_tool_bar(|tool_bar, items| {
            check(tool_bar)?;
            items.push(item.clone());
            Ok(())
        })
    }

    fn add_tool_bar_button(
        &self,
        button_type: ToolBarButtonType,
        state: ToolBarButtonState,
        image_index: u32,
        id: u16,
    ) -> Result<(), Error> {
        let button = Item::Button(Rc::new(Button {
            id,
            button_type,
            image_index,
            state: Cell::new(state),
            clicked: Cell::new(false),
        }));
        self.add_tool_bar_item(&button, |tool_bar| {
            let invalid = |name, reason| Err(CoreError::invalid_argument(name, reason).into());
            if image_index >= tool_bar.image_num {
                return invalid(
                    "image_index",
                    "`setup_tool_bar`の`div_num`より小さくしてください",
                );
            }
            if tool_bar.button(id).is_ok() {
                return invalid("id", "ほかのボタンが使っている番号です");
            }
            Ok(())
        })
    }

    fn add_tool_bar_sep(&self) -> Result<(), Error> {
        self.add_tool_bar_item(&Item::Separator, |_| Ok(()))
    }

    fn tool_bar_button_state(&self, id: u16) -> Result<bool, WindowError> {
        let tool_bar = self.window.current_tool_bar()?;
        let button = tool_bar.button(id)?;
        Ok(match button.button_type {
            ToolBarButtonType::Normal if button.state.get() == ToolBarButtonState::Enable => {
                button.clicked.take()
            }
            ToolBarButtonType::Normal => button.state.get().is_pressed(),
            // 押している途中も、押した状態とする。
            ToolBarButtonType::Check | ToolBarButtonType::Group => tool_bar
                .os_state(id)
                .is_some_and(|state| state & (TBSTATE_CHECKED | TBSTATE_PRESSED) != 0),
        })
    }

    fn set_tool_bar_button_state(
        &self,
        id: u16,
        state: ToolBarButtonState,
    ) -> Result<(), WindowError> {
        let tool_bar = self.window.current_tool_bar()?;
        let button = tool_bar.button(id)?;
        let value = state.to_win32(button.button_type) as isize;
        if tool_bar.send(TB_SETSTATE, id.into(), value) == 0 {
            return Err(OsError::new("TB_SETSTATE", E_FAIL).into());
        }
        button.state.set(state);
        button.clicked.set(false);
        Ok(())
    }

    fn delete_tool_bar_buttons(&self) -> Result<(), Error> {
        self.rebuild_tool_bar(|_, items| {
            items.clear();
            Ok(())
        })
    }
}

/// ツールバーの関数です。
///
/// ツールバーは、ウィンドウモードで、クライアント領域の上端に表示します。その分だけウィンドウが高くなり、描画画面は
/// ツールバーの下に表示します。[`Dx::window_size`]、[`Dx::window_client_rect`]と、マウスの位置は、ツールバーを含みません。
/// フルスクリーンと、透明な部分を持つウィンドウでは表示しません。
///
/// ウィンドウを使わない設定のときは[`WindowError::Disabled`]、ウィンドウが破棄されているときは[`WindowError::Destroyed`]、
/// 利用者が用意したウィンドウでは[`WindowError::UserWindow`]を返します。
///
/// ```no_run
/// # fn main() -> Result<(), dxrust::Error> {
/// use std::path::Path;
///
/// use dxrust::{Dx, ToolBarButtonState, ToolBarButtonType, ToolBarImage};
///
/// let dx = Dx::builder().window_mode(true).init()?;
/// // 48×16の画像に、16×16のボタンの画像が3つ並んでいる。
/// dx.setup_tool_bar(ToolBarImage::File(Path::new("buttons.bmp")), 3)?;
/// let enable = ToolBarButtonState::Enable;
/// dx.add_tool_bar_button(ToolBarButtonType::Normal, enable, 0, 1)?;
/// dx.add_tool_bar_sep()?;
/// dx.add_tool_bar_button(ToolBarButtonType::Check, enable, 1, 2)?;
/// while dx.process_message()? {
///     if dx.tool_bar_button_state(1)? {
///         // 1番のボタンが押された。
///     }
///     dx.screen_flip()?;
/// }
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// ボタンの画像を設定し、ボタンのないツールバーを表示します。`SetupToolBar`に当たります。
    ///
    /// `image`は、`div_num`個のボタンの画像を横に並べたものです。1つの幅は、`image`の幅を`div_num`で割った値になり、
    /// 余った右端は使いません。アルファは使いません。すでにツールバーがあれば、ボタンも含めて作り直します。
    ///
    /// フルスクリーンのときは、ウィンドウモードに戻したときに表示します。
    /// 最大化しているウィンドウの高さが変わるときは、様式が[`WindowStyleMode::StartMaximized`](crate::WindowStyleMode::StartMaximized)で
    /// なければ、最大化を解除します。
    ///
    /// # Errors
    ///
    /// - `div_num`が0か、画像の幅より大きいときと、1つのボタンの幅か高さが32767より大きいとき: [`Error::Core`]
    /// - 画像ファイルを読めないとき: [`Dx::create_base_image_to_file`]と同じエラー
    /// - イメージを変換できないとき: [`DibGraph::new`]と同じエラー
    /// - リソースを読めないとき: [`Error::System`]
    /// - ツールバーを作れないときと、ウィンドウを変えられないとき: [`Error::Window`]
    ///
    /// 失敗したときは、元のツールバーが残ります。
    #[doc(alias = "SetupToolBar")]
    #[doc(alias = "SetupToolBarWithStrLen")]
    pub fn setup_tool_bar(&self, image: ToolBarImage<'_>, div_num: u32) -> Result<(), Error> {
        let inner = self.enter();
        inner.window.library_hwnd()?;
        if div_num == 0 {
            let reason = "1以上、画像の幅以下にしてください";
            return Err(CoreError::invalid_argument("div_num", reason).into());
        }
        let loaded;
        let image = match image {
            ToolBarImage::File(path) => {
                loaded = self.create_base_image_to_file(path, &LoadImageOptions::default())?;
                &loaded
            }
            ToolBarImage::BaseImage(image) => image,
            ToolBarImage::Resource(name) => {
                loaded = inner.load_tool_bar_resource(name)?.base_image()?;
                &loaded
            }
        };
        // Windowsのツールバーは、24ビットのDIBセクションの画像を真っ黒にするため、いつも32ビットで渡す。残りの8ビットは
        // アルファとして使われることがあるので、アルファのない形式に変えてから、値を揃える。
        let mut opaque = BaseImage::new(image.width(), image.height(), ColorData::RGB8)?;
        image.color_match_blt(image.rect(), &mut opaque, 0, 0, &Default::default())?;
        let options = DibGraphOptions {
            color_data: Some(ColorData::XRGB8),
            ..Default::default()
        };
        let image = DibGraph::new(&opaque, &options)?;
        let result = inner.setup_tool_bar(image, div_num);
        self.enter();
        result
    }

    /// ツールバーをなくします。`SetupToolBar`に`NULL`と-1を渡すことに当たります。
    ///
    /// ウィンドウは、ツールバーの分だけ低くなります。ツールバーがなければ何もしません。
    ///
    /// # Errors
    ///
    /// ウィンドウを変えられないときも[`Error::Window`]を返します。そのときは、ツールバーが残ります。
    pub fn delete_tool_bar(&self) -> Result<(), Error> {
        let result = self.enter().delete_tool_bar();
        self.enter();
        Ok(result?)
    }

    /// ツールバーの右端に、ボタンを加えます。`AddToolBarButton`に当たります。
    ///
    /// `image_index`は、使う画像の、左から数えた0から始まる番号です。`id`は、ほかの関数でボタンを指定する番号です。
    ///
    /// # Errors
    ///
    /// - ツールバーがないとき: [`WindowError::ToolBarNotCreated`]
    /// - `image_index`が[`Dx::setup_tool_bar`]の`div_num`以上のときと、ほかのボタンが`id`を使っているとき: [`Error::Core`]
    /// - 加えられないとき: [`Error::Window`]
    #[doc(alias = "AddToolBarButton")]
    pub fn add_tool_bar_button(
        &self,
        button_type: ToolBarButtonType,
        state: ToolBarButtonState,
        image_index: u32,
        id: u16,
    ) -> Result<(), Error> {
        let result = self
            .enter()
            .add_tool_bar_button(button_type, state, image_index, id);
        self.enter();
        result
    }

    /// ツールバーの右端に、隙間を加えます。`AddToolBarSep`に当たります。
    ///
    /// # Errors
    ///
    /// - ツールバーがないとき: [`WindowError::ToolBarNotCreated`]
    /// - 加えられないとき: [`Error::Window`]
    #[doc(alias = "AddToolBarSep")]
    pub fn add_tool_bar_sep(&self) -> Result<(), Error> {
        let result = self.enter().add_tool_bar_sep();
        self.enter();
        result
    }

    /// 番号が`id`のボタンが押されたかを返します。`GetToolBarButtonState`に当たります。
    ///
    /// [`ToolBarButtonType::Normal`]では、前に調べた後で押されていれば`true`を返し、その記録を消します。
    /// 状態を[`Pressed`](ToolBarButtonState::Pressed)か[`PressedDisable`](ToolBarButtonState::PressedDisable)にしている間は、
    /// 常に`true`です。ほかの種類では、今、押した状態なら`true`を返します。
    ///
    /// # Errors
    ///
    /// - ツールバーがないとき: [`WindowError::ToolBarNotCreated`]
    /// - ボタンがないとき: [`WindowError::ToolBarButtonNotFound`]
    #[doc(alias = "GetToolBarButtonState")]
    pub fn tool_bar_button_state(&self, id: u16) -> Result<bool, Error> {
        Ok(self.enter().tool_bar_button_state(id)?)
    }

    /// 番号が`id`のボタンの状態を変えます。`SetToolBarButtonState`に当たります。
    ///
    /// 押された記録は消えます。[`ToolBarButtonType::Group`]のボタンを押した状態にしても、グループのほかのボタンの状態は
    /// 変わりません。
    ///
    /// # Errors
    ///
    /// - ツールバーがないとき: [`WindowError::ToolBarNotCreated`]
    /// - ボタンがないとき: [`WindowError::ToolBarButtonNotFound`]
    /// - 変えられないとき: [`Error::Window`]
    #[doc(alias = "SetToolBarButtonState")]
    pub fn set_tool_bar_button_state(
        &self,
        id: u16,
        state: ToolBarButtonState,
    ) -> Result<(), Error> {
        let result = self.enter().set_tool_bar_button_state(id, state);
        self.enter();
        Ok(result?)
    }

    /// ツールバーのボタンと隙間を、すべて取り除きます。`DeleteAllToolBarButton`に当たります。
    ///
    /// ツールバーと、ボタンの画像は残ります。
    ///
    /// # Errors
    ///
    /// - ツールバーがないとき: [`WindowError::ToolBarNotCreated`]
    /// - 取り除けないとき: [`Error::Window`]。ボタンと隙間は残ります。
    #[doc(alias = "DeleteAllToolBarButton")]
    pub fn delete_all_tool_bar_button(&self) -> Result<(), Error> {
        let result = self.enter().delete_tool_bar_buttons();
        self.enter();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 期待値は`TBSTATE_…`の値(CHECKED: 1、PRESSED: 2、ENABLED: 4、INDETERMINATE: 16)。
    #[test]
    fn 状態をwin32の値にする() {
        for (state, normal, check) in [
            (ToolBarButtonState::Enable, 4, 4),
            (ToolBarButtonState::Pressed, 6, 5),
            (ToolBarButtonState::Disable, 16, 16),
            (ToolBarButtonState::PressedDisable, 18, 17),
        ] {
            assert_eq!(state.to_win32(ToolBarButtonType::Normal), normal);
            assert_eq!(state.to_win32(ToolBarButtonType::Check), check);
            assert_eq!(state.to_win32(ToolBarButtonType::Group), check);
        }
    }
}
