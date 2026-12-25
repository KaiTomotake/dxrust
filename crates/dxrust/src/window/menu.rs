//! ウィンドウのメニュー。
//!
//! 項目の一覧は、OSのメニューだけが持つ。探すときは、毎回メニューをたどる。

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use dxrust_core::Error as CoreError;
use windows::{
    Win32::{
        Foundation::{HWND, LRESULT},
        UI::WindowsAndMessaging::{
            CreateMenu,
            CreatePopupMenu,
            DeleteMenu,
            DestroyMenu,
            DrawMenuBar,
            EnableMenuItem,
            GetMenuItemCount,
            GetMenuItemInfoW,
            HMENU,
            InsertMenuItemW,
            LoadMenuW,
            MENUITEMINFOW,
            MF_BYPOSITION,
            MF_DISABLED,
            MF_ENABLED,
            MF_GRAYED,
            MFS_CHECKED,
            MFS_DISABLED,
            MFT_RADIOCHECK,
            MFT_SEPARATOR,
            MIIM_FTYPE,
            MIIM_ID,
            MIIM_STATE,
            MIIM_STRING,
            MIIM_SUBMENU,
            SetMenu,
            SetMenuItemInfoW,
            WM_COMMAND,
        },
    },
    core::PWSTR,
};

use super::{
    KeptHeight,
    WindowState,
    accelerator::{AcceleratorState, Accelerators},
    message::Message,
    placement::Position,
    wide,
};
use crate::{
    Dx,
    Error,
    ResourceId,
    SystemError,
    WindowError,
    app::Inner,
    error::{OsError, OsResultExt as _},
};

/// フルスクリーンで、カーソルがこれより上にあるときにメニューを表示する。描画画面の座標で、
/// 原典がDirect3Dを使わないときの値と同じ。
const MENU_BAR_AREA: i32 = 60;

/// メニューの項目が選ばれたときに呼ぶ、利用者の関数。名前と番号を渡す。
pub(super) type SelectCallback = Rc<dyn Fn(&str, u16)>;

/// メニューの項目を、名前か番号で指定します。
///
/// 名前は、`&`や大文字と小文字も含めて、完全に一致する項目を指します。同じ名前の項目がいくつもあるときは、上から順に、
/// 子の項目も含めて探して、最初に見つかったものを指します。区切り線は指定できません。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuItemId<'a> {
    /// 項目の名前。
    Name(&'a str),
    /// 項目の番号。
    Id(u16),
}

impl<'a> From<&'a str> for MenuItemId<'a> {
    fn from(name: &'a str) -> Self {
        Self::Name(name)
    }
}

impl From<u16> for MenuItemId<'_> {
    fn from(id: u16) -> Self {
        Self::Id(id)
    }
}

/// メニューの項目を加える場所です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuParent<'a> {
    /// 一番上の、ウィンドウに並ぶ項目。DxLibの`MENUITEM_IDTOP`に当たります。
    Top,
    /// 項目の子。
    Item(MenuItemId<'a>),
}

impl<'a, T: Into<MenuItemId<'a>>> From<T> for MenuParent<'a> {
    fn from(item: T) -> Self {
        Self::Item(item.into())
    }
}

/// メニューの項目に付ける印です。DxLibの`MENUITEM_MARK_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MenuItemMark {
    /// 印を付けません。`MENUITEM_MARK_NONE`に当たります。
    #[default]
    None,
    /// チェックマークを付けます。`MENUITEM_MARK_CHECK`に当たります。
    Check,
    /// 丸い印を付けます。`MENUITEM_MARK_RADIO`に当たります。
    Radio,
}

/// 所有しているメニュー。子のメニューも一緒に解放する。
#[derive(Debug)]
pub(super) struct Menu(HMENU);

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: このメニューを所有しており、ウィンドウからは、解放する前に外してある。外せなかったときは、
        // 無効なハンドルとして失敗するだけである。
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

/// メニューの1つの項目。区切り線も含む。
#[derive(Debug, Clone, Copy)]
struct Entry {
    /// 項目が入っているメニュー。
    menu: HMENU,
    position: u32,
    /// 命令の番号。区切り線と、番号を持たない親の項目では`None`。
    id: Option<u16>,
    submenu: Option<HMENU>,
    separator: bool,
    /// 項目と、そのすべての親が有効か。
    enabled: bool,
}

/// 項目の場所。
struct Place {
    menu: HMENU,
    position: u32,
}

/// 加える項目。
enum NewItem<'a> {
    Item { name: &'a str, id: Option<u16> },
    Line,
}

fn count(menu: HMENU) -> Result<u32, OsError> {
    // SAFETY: 数を調べるだけで、無効なハンドルでは失敗する。
    let count = unsafe { GetMenuItemCount(Some(menu)) };
    u32::try_from(count).map_err(|_| OsError::last("GetMenuItemCount"))
}

fn item_info(menu: HMENU, position: u32, info: &mut MENUITEMINFOW) -> Result<(), OsError> {
    info.cbSize = size_of::<MENUITEMINFOW>() as u32;
    // SAFETY: `info`は大きさを設定済みで、読み書き可能である。文字列を受け取る場合は、`dwTypeData`が
    // 0か、`cch`個の要素を書き込める領域を指す。
    unsafe { GetMenuItemInfoW(menu, position, true, info) }.os("GetMenuItemInfoW")
}

fn set_item_info(menu: HMENU, position: u32, info: MENUITEMINFOW) -> Result<(), OsError> {
    let info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        ..info
    };
    // SAFETY: `info`は大きさを設定済みで、文字列は渡さない。
    unsafe { SetMenuItemInfoW(menu, position, true, &info) }.os("SetMenuItemInfoW")
}

impl Entry {
    fn read(menu: HMENU, position: u32, parent_enabled: bool) -> Result<Self, OsError> {
        let mut info = MENUITEMINFOW {
            fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU,
            ..Default::default()
        };
        item_info(menu, position, &mut info)?;
        let separator = info.fType.contains(MFT_SEPARATOR);
        let submenu = (!info.hSubMenu.is_invalid()).then_some(info.hSubMenu);
        // 番号を付けずに作った親の項目の番号は、0か、子のメニューのハンドルと同じ値になる。
        let unnumbered =
            submenu.is_some_and(|submenu| info.wID == 0 || info.wID == submenu.0 as usize as u32);
        Ok(Self {
            menu,
            position,
            id: u16::try_from(info.wID)
                .ok()
                .filter(|_| !separator && !unnumbered),
            submenu,
            separator,
            enabled: parent_enabled && info.fState.0 & MFS_DISABLED.0 == 0,
        })
    }

    /// 項目の名前を、終端を除いたUTF-16で返す。
    fn name(&self) -> Result<Vec<u16>, OsError> {
        let mut info = MENUITEMINFOW {
            fMask: MIIM_STRING,
            ..Default::default()
        };
        item_info(self.menu, self.position, &mut info)?;
        let mut buffer = vec![0; info.cch as usize + 1];
        info.cch = buffer.len() as u32;
        info.dwTypeData = PWSTR(buffer.as_mut_ptr());
        item_info(self.menu, self.position, &mut info)?;
        buffer.truncate(info.cch as usize);
        Ok(buffer)
    }

    fn matches(&self, item: MenuItemId<'_>) -> Result<bool, OsError> {
        Ok(match item {
            MenuItemId::Id(id) => self.id == Some(id),
            MenuItemId::Name(name) => !self.separator && name.encode_utf16().eq(self.name()?),
        })
    }
}

impl Menu {
    fn new() -> Result<Self, OsError> {
        // SAFETY: 空のメニューを作るだけである。`Drop`で解放する。
        Ok(Self(unsafe { CreateMenu() }.os("CreateMenu")?))
    }

    /// `menu`の中を上から順に、子の項目も含めて調べ、`visit`が`Some`を返した時点で終える。
    fn walk<T>(
        menu: HMENU,
        enabled: bool,
        mut visit: impl FnMut(&Entry) -> Result<Option<T>, OsError>,
    ) -> Result<Option<T>, OsError> {
        // 深いメニューでもスタックを使い切らないように、再帰しない。
        let mut rest = vec![(menu, 0, enabled)];
        while let Some((menu, position, enabled)) = rest.pop() {
            if position >= count(menu)? {
                continue;
            }
            rest.push((menu, position + 1, enabled));
            let entry = Entry::read(menu, position, enabled)?;
            if let Some(found) = visit(&entry)? {
                return Ok(Some(found));
            }
            if let Some(submenu) = entry.submenu {
                rest.push((submenu, 0, entry.enabled));
            }
        }
        Ok(None)
    }

    fn find(&self, item: MenuItemId<'_>) -> Result<Entry, WindowError> {
        Self::walk(self.0, true, |entry| {
            Ok(entry.matches(item)?.then_some(*entry))
        })?
        .ok_or(WindowError::MenuItemNotFound)
    }

    /// 使っている番号をすべて返す。
    fn ids(menu: HMENU) -> Result<Vec<u16>, OsError> {
        let mut ids = Vec::new();
        Self::walk::<()>(menu, true, |entry| {
            ids.extend(entry.id);
            Ok(None)
        })?;
        Ok(ids)
    }

    /// `position`に項目を加え、番号を返す。区切り線では`None`を返す。
    fn insert(&self, place: &Place, item: &NewItem<'_>) -> Result<Option<u16>, Error> {
        let mut info = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            ..Default::default()
        };
        let mut text = Vec::new();
        let mut new_id = None;
        match *item {
            NewItem::Item { name, id } => {
                text = wide("name", name)?;
                let id = self.choose_id(id)?;
                new_id = Some(id);
                info.fMask = MIIM_STRING | MIIM_ID;
                info.wID = id.into();
                info.dwTypeData = PWSTR(text.as_mut_ptr());
            }
            NewItem::Line => {
                info.fMask = MIIM_FTYPE;
                info.fType = MFT_SEPARATOR;
            }
        }
        // SAFETY: `info`は大きさを設定済みで、文字列は終端付きで、`text`が呼び出しの間保つ。OSは文字列を書き換えない。
        unsafe { InsertMenuItemW(place.menu, place.position, true, &info) }
            .os("InsertMenuItemW")
            .map_err(WindowError::from)?;
        drop(text);
        Ok(new_id)
    }

    /// 使っていない番号を返す。`id`があれば、それが使えるかを調べる。
    fn choose_id(&self, id: Option<u16>) -> Result<u16, Error> {
        let used = Self::ids(self.0).map_err(WindowError::from)?;
        let invalid = |reason| Error::from(CoreError::invalid_argument("id", reason));
        match id {
            Some(0) => Err(invalid("1以上にしてください")),
            Some(id) if used.contains(&id) => Err(invalid("ほかの項目が使っている番号です")),
            Some(id) => Ok(id),
            None => (1..=u16::MAX)
                .find(|id| !used.contains(id))
                .ok_or_else(|| invalid("使っていない番号がありません")),
        }
    }

    /// `parent`の子の、一番後ろの場所を返す。子のメニューがなければ作る。
    fn end_of(&self, parent: MenuParent<'_>) -> Result<Place, WindowError> {
        let menu = match parent {
            MenuParent::Top => self.0,
            MenuParent::Item(item) => {
                let entry = self.find(item)?;
                match entry.submenu {
                    Some(submenu) => submenu,
                    None => add_submenu(&entry)?,
                }
            }
        };
        Ok(Place {
            menu,
            position: count(menu)?,
        })
    }
}

/// 項目に、空の子のメニューを付ける。
fn add_submenu(entry: &Entry) -> Result<HMENU, OsError> {
    // SAFETY: 空のメニューを作るだけである。項目に付くまでは、`submenu`が所有する。
    let submenu = Menu(unsafe { CreatePopupMenu() }.os("CreatePopupMenu")?);
    let info = MENUITEMINFOW {
        fMask: MIIM_SUBMENU,
        hSubMenu: submenu.0,
        ..Default::default()
    };
    set_item_info(entry.menu, entry.position, info)?;
    // 所有権は、親のメニューに移った。
    Ok(std::mem::ManuallyDrop::new(submenu).0)
}

/// 位置で指定した項目を、子の項目も含めて取り除く。
fn delete(place: &Place) -> Result<(), OsError> {
    // SAFETY: 位置で指定した項目を取り除くだけで、範囲の外では失敗する。
    unsafe { DeleteMenu(place.menu, place.position, MF_BYPOSITION) }.os("DeleteMenu")
}

/// 同じものを指しているか。どちらも`None`なら`true`を返す。
pub(super) fn is_same<T>(a: Option<&Rc<T>>, b: Option<&Rc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// メニューの状態。
pub(super) struct MenuState {
    /// 使っているメニュー。使っていなければ`None`。
    menu: RefCell<Option<Rc<Menu>>>,
    /// ウィンドウに付けたメニュー。
    attached: RefCell<Option<Rc<Menu>>>,
    display: Cell<bool>,
    /// フルスクリーンで、カーソルの位置に合わせて表示するか。
    auto_display: Cell<bool>,
    /// 選ばれて、まだ調べていない項目の番号。
    selected: RefCell<Vec<u16>>,
    callback: RefCell<Option<SelectCallback>>,
    pub(super) accelerators: AcceleratorState,
}

/// メニューと、メニューを替えるとなくなる記録。
#[derive(Default)]
struct Contents {
    menu: Option<Rc<Menu>>,
    selected: Vec<u16>,
    accelerators: Accelerators,
}

impl MenuState {
    pub(super) fn new() -> Self {
        Self {
            menu: RefCell::default(),
            attached: RefCell::default(),
            display: Cell::new(true),
            auto_display: Cell::new(true),
            selected: RefCell::default(),
            callback: RefCell::default(),
            accelerators: AcceleratorState::default(),
        }
    }

    fn current(&self) -> Result<Rc<Menu>, WindowError> {
        // メニューを使っていないときは、どの項目もない。
        self.menu
            .borrow()
            .clone()
            .ok_or(WindowError::MenuItemNotFound)
    }

    /// 項目の番号を返す。番号を持たない親の項目では`None`を返す。
    pub(super) fn item_id(&self, item: MenuItemId<'_>) -> Result<Option<u16>, WindowError> {
        Ok(self.current()?.find(item)?.id)
    }

    /// 取り除いた項目の、選ばれた記録と、キーの割り当てを消す。
    fn forget(&self, ids: &[u16]) -> Result<(), OsError> {
        self.selected.borrow_mut().retain(|id| !ids.contains(id));
        self.accelerators.remove(ids)
    }

    /// メニューと、その項目に結び付いた記録を、まとめて替える。前のものを返す。
    fn replace(&self, contents: Contents) -> Contents {
        Contents {
            menu: self.menu.replace(contents.menu),
            selected: self.selected.replace(contents.selected),
            accelerators: self.accelerators.replace(contents.accelerators),
        }
    }

    /// 項目があり、表示する設定か。
    fn is_wanted(&self) -> Result<bool, OsError> {
        let menu = self.menu.borrow().clone();
        Ok(match menu {
            Some(menu) => self.display.get() && count(menu.0)? != 0,
            None => false,
        })
    }

    /// ウィンドウに付けているメニューを返す。
    pub(super) fn attached(&self) -> Option<Rc<Menu>> {
        self.attached.borrow().clone()
    }

    fn is_current_attached(&self) -> bool {
        let attached = self.attached.borrow();
        attached.is_some() && is_same(self.menu.borrow().as_ref(), attached.as_ref())
    }

    /// 利用者の関数を手放す。
    pub(super) fn take_callback(&self) -> Option<SelectCallback> {
        self.callback.take()
    }
}

impl WindowState {
    /// ウィンドウにメニューを表示しているか。
    pub(crate) fn shows_menu(&self) -> bool {
        self.layout.get().shows_menu()
    }

    /// `shows`に合わせて、メニューをウィンドウに付けるか外す。大きさは変えない。
    pub(super) fn attach_menu(&self, hwnd: HWND, shows: bool) -> Result<(), OsError> {
        let menu = self.menu.menu.borrow().clone();
        self.set_attached_menu(hwnd, menu.filter(|_| shows))
    }

    /// ウィンドウに付けるメニューを`next`にする。`None`なら外す。
    pub(super) fn set_attached_menu(
        &self,
        hwnd: HWND,
        next: Option<Rc<Menu>>,
    ) -> Result<(), OsError> {
        if is_same(next.as_ref(), self.menu.attached.borrow().as_ref()) {
            return Ok(());
        }
        // 途中で呼ばれたコールバックが別のメニューを付けても、記録が合うように、先に記録する。
        let old = self.menu.attached.replace(next.clone());
        // SAFETY: このスレッドのウィンドウに、所有しているメニューを付けるか、外す。付いている間は`attached`が、
        // この関数の間は`next`が保つ。前のメニューは、外れた後に手放す。
        let result = unsafe { SetMenu(hwnd, next.as_ref().map(|menu| menu.0)) }.os("SetMenu");
        if result.is_err() && is_same(next.as_ref(), self.menu.attached.borrow().as_ref()) {
            self.menu.attached.replace(old);
        }
        result
    }

    /// 破棄されるウィンドウから、メニューを外す。付いたままだと、OSがメニューも解放する。
    pub(super) fn detach_menu(&self, hwnd: HWND) {
        self.menu.replace(Contents::default());
        if self.attach_menu(hwnd, false).is_err() {
            // 外せなければOSが解放するため、所有権を手放す。
            std::mem::forget(self.menu.attached.take());
        }
    }
}

impl Inner {
    /// メニューの設定と項目に合わせて、表示を変える。クライアント領域の高さは保つ。
    fn update_menu(&self) -> Result<(), WindowError> {
        self.update_menu_with(&self.kept_height()?)
    }

    /// `update_menu`と同じ。表示したままのメニューの行数が変わっても、クライアント領域の高さを`kept`に保つ。
    fn update_menu_with(&self, kept: &KeptHeight) -> Result<(), WindowError> {
        let hwnd = self.window.library_hwnd()?;
        let state = &self.window.menu;
        let menu = state.is_wanted()?;
        let layout = self.window.layout.get();
        let in_full_screen = !state.auto_display.get() || self.is_mouse_in_menu_bar();
        let mut next = layout;
        next.menu = menu;
        next.menu_in_full_screen = in_full_screen;
        if next.shows_menu() != layout.shows_menu() {
            return self.relayout(Position::Keep, |layout| {
                layout.menu = menu;
                layout.menu_in_full_screen = in_full_screen;
            });
        }
        // 表示が変わらなければ、最大化などを解除しないように、配置し直さない。
        self.window.layout.set(next);
        if next.shows_menu() {
            // メニューを替えるか項目を変えると、1行に収まらなくなることや、その逆がある。
            self.keep_client_height(kept, || {
                self.window.attach_menu(hwnd, true)?;
                // SAFETY: このスレッドのウィンドウの、メニューを描き直すだけである。
                unsafe { DrawMenuBar(hwnd) }.os("DrawMenuBar")
            })?;
        }
        Ok(())
    }

    /// カーソルが、フルスクリーンでメニューを表示する範囲にあるか。調べられない間は、前の状態を保つ。
    fn is_mouse_in_menu_bar(&self) -> bool {
        let window = &self.window;
        if window.window_mode() {
            return false;
        }
        if !window.is_active() || window.is_minimized() {
            return false;
        }
        let shown = window.layout.get().menu_in_full_screen;
        let (Ok(Some(view)), Ok(Some(position)), Ok(rect)) = (
            window.image_view(),
            crate::input::cursor_position(),
            window.window_rect(),
        ) else {
            return shown;
        };
        rect.contains_point(position) && view.desktop_to_screen(position).1 < MENU_BAR_AREA
    }

    /// フルスクリーンで、カーソルの位置に合わせてメニューを表示するか隠す。
    pub(super) fn update_menu_display(&self) -> Result<(), WindowError> {
        let window = &self.window;
        let layout = window.layout.get();
        if !window.menu.auto_display.get()
            || layout.window_mode
            || !layout.menu
            || window.quit.get()
            || layout.menu_in_full_screen == self.is_mouse_in_menu_bar()
        {
            return Ok(());
        }
        self.update_menu()
    }

    /// 新しいメニューに替える。失敗したときは元に戻す。
    fn replace_menu(&self, menu: Option<Rc<Menu>>) -> Result<(), WindowError> {
        let state = &self.window.menu;
        let kept = self.kept_height()?;
        let old = state.replace(Contents {
            menu: menu.clone(),
            ..Default::default()
        });
        let result = self.update_menu_with(&kept);
        let is_current = is_same(state.menu.borrow().as_ref(), menu.as_ref());
        // 途中で呼ばれたコールバックが替えていれば、そのまま残す。
        if result.is_err() && is_current {
            state.replace(old);
            // 返すのは最初の原因なので、戻せなかったことは伝えない。
            let _ = self.update_menu_with(&kept);
        }
        result
    }

    /// メニューを使っていなければ、空のメニューを使い始める。
    fn prepare_menu(&self) -> Result<Rc<Menu>, WindowError> {
        self.window.library_hwnd()?;
        if let Ok(menu) = self.window.menu.current() {
            return Ok(menu);
        }
        let menu = Rc::new(Menu::new()?);
        self.window.menu.menu.replace(Some(menu.clone()));
        Ok(menu)
    }

    fn set_use_menu_flag(&self, use_menu: bool) -> Result<(), WindowError> {
        if use_menu {
            self.prepare_menu()?;
            return Ok(());
        }
        self.window.library_hwnd()?;
        if self.window.menu.current().is_err() {
            return Ok(());
        }
        self.replace_menu(None)
    }

    /// `find`が返す場所に、項目を加える。
    fn insert_item(
        &self,
        menu: &Rc<Menu>,
        place: &Place,
        item: &NewItem<'_>,
    ) -> Result<Option<u16>, Error> {
        let kept = self.kept_height()?;
        let id = menu.insert(place, item)?;
        if place.menu == menu.0
            && let Err(error) = self.update_menu_with(&kept)
        {
            // 途中で呼ばれたコールバックが項目を変えていなければ、加えた項目を取り除く。
            let is_added = Entry::read(place.menu, place.position, true).is_ok_and(|it| match id {
                Some(_) => it.id == id,
                None => it.separator,
            });
            if is_added {
                // 返すのは最初の原因なので、戻せなかったことは伝えない。
                let _ = delete(place);
                let _ = self.update_menu_with(&kept);
            }
            return Err(error.into());
        }
        Ok(id)
    }

    fn add_item(&self, parent: MenuParent<'_>, item: &NewItem<'_>) -> Result<Option<u16>, Error> {
        if let NewItem::Item { name, .. } = item {
            // 名前が誤っているときは、メニューも子のメニューも作らない。
            wide("name", name)?;
        }
        self.window.library_hwnd()?;
        let menu = match parent {
            MenuParent::Top => self.prepare_menu()?,
            // 使っていなければ、親の項目もない。
            MenuParent::Item(_) => self.window.menu.current()?,
        };
        if let NewItem::Item { id, .. } = item {
            menu.choose_id(*id)?;
        }
        let place = menu.end_of(parent)?;
        self.insert_item(&menu, &place, item)
    }

    fn insert_item_before(
        &self,
        next: MenuItemId<'_>,
        item: &NewItem<'_>,
    ) -> Result<Option<u16>, Error> {
        self.window.library_hwnd()?;
        let menu = self.window.menu.current()?;
        let entry = menu.find(next)?;
        let place = Place {
            menu: entry.menu,
            position: entry.position,
        };
        self.insert_item(&menu, &place, item)
    }

    fn delete_item(&self, item: MenuItemId<'_>) -> Result<(), WindowError> {
        self.window.library_hwnd()?;
        let menu = self.window.menu.current()?;
        let entry = menu.find(item)?;
        let mut ids = match entry.submenu {
            Some(submenu) => Menu::ids(submenu)?,
            None => Vec::new(),
        };
        ids.extend(entry.id);
        delete(&Place {
            menu: entry.menu,
            position: entry.position,
        })?;
        self.window.menu.forget(&ids)?;
        if entry.menu == menu.0 {
            self.update_menu()?;
        }
        Ok(())
    }

    fn delete_all_items(&self) -> Result<(), WindowError> {
        self.window.library_hwnd()?;
        if self.window.menu.current().is_err() {
            return Ok(());
        }
        self.replace_menu(Some(Rc::new(Menu::new()?)))
    }

    fn load_menu(&self, name: ResourceId<'_>) -> Result<(), Error> {
        self.window.library_hwnd()?;
        let menu = self.with_resource(name, |module, name| {
            // SAFETY: モジュールは、実行ファイルか、`set_resource_module`の条件を満たすものである。
            // 名前は、番号か、呼び出しの間有効な終端付きの文字列である。
            unsafe { LoadMenuW(Some(module.into()), name) }.os("LoadMenuW")
        })?;
        let menu = Rc::new(Menu(menu.map_err(SystemError::from)?));
        Ok(self.replace_menu(Some(menu))?)
    }

    fn set_item_enabled(&self, item: MenuItemId<'_>, enabled: bool) -> Result<(), WindowError> {
        let hwnd = self.window.library_hwnd()?;
        let menu = self.window.menu.current()?;
        let entry = menu.find(item)?;
        let state = if enabled {
            MF_ENABLED
        } else {
            MF_GRAYED | MF_DISABLED
        };
        // SAFETY: 位置で指定した項目の状態を変えるだけで、範囲の外では失敗する。
        // `EnableMenuItem`は、項目がないと`BOOL`として-1を返す。
        if unsafe { EnableMenuItem(entry.menu, entry.position, MF_BYPOSITION | state) }.0 == -1 {
            return Err(WindowError::MenuItemNotFound);
        }
        if entry.menu == menu.0 && self.window.menu.is_current_attached() {
            // SAFETY: このスレッドのウィンドウの、メニューを描き直すだけである。
            unsafe { DrawMenuBar(hwnd) }.os("DrawMenuBar")?;
        }
        Ok(())
    }

    fn set_item_mark(&self, item: MenuItemId<'_>, mark: MenuItemMark) -> Result<(), WindowError> {
        self.window.library_hwnd()?;
        let entry = self.window.menu.current()?.find(item)?;
        let mut info = MENUITEMINFOW {
            fMask: MIIM_FTYPE | MIIM_STATE,
            ..Default::default()
        };
        item_info(entry.menu, entry.position, &mut info)?;
        info.fType.0 &= !MFT_RADIOCHECK.0;
        info.fState.0 &= !MFS_CHECKED.0;
        match mark {
            MenuItemMark::None => {}
            MenuItemMark::Check => info.fState |= MFS_CHECKED,
            MenuItemMark::Radio => {
                info.fType |= MFT_RADIOCHECK;
                info.fState |= MFS_CHECKED;
            }
        }
        Ok(set_item_info(entry.menu, entry.position, info)?)
    }

    /// 番号が`id`の項目が選ばれたことを記録し、利用者の関数を呼ぶ。使える項目がなければ`false`を返す。
    fn select_menu_item(&self, id: u16) -> bool {
        let state = &self.window.menu;
        let Ok(entry) = state
            .current()
            .and_then(|menu| menu.find(MenuItemId::Id(id)))
        else {
            return false;
        };
        if !entry.enabled || entry.submenu.is_some() {
            return false;
        }
        {
            let mut selected = state.selected.borrow_mut();
            if !selected.contains(&id) {
                selected.push(id);
            }
        }
        if self.panics.is_pending() {
            return true;
        }
        // 呼び出す前に借用を手放す。
        let callback = state.callback.borrow().clone();
        if let Some(callback) = callback {
            let name = entry.name().unwrap_or_default();
            callback(&String::from_utf16_lossy(&name), id);
        }
        true
    }

    fn set_select_callback(&self, callback: Option<SelectCallback>) -> Result<(), WindowError> {
        self.window.library_hwnd()?;
        let old = self.window.menu.callback.replace(callback);
        drop(old);
        Ok(())
    }
}

/// メニューの項目を選ぶ操作と、割り当てたキーの操作を扱う。
pub(super) fn handle_command(inner: &Inner, message: &Message) -> Option<LRESULT> {
    // 上位16ビットは、メニューなら0、キーなら1。ほかのウィンドウからの通知では、`lparam`が0でない。
    let source = (message.wparam.0 >> 16) & 0xFFFF;
    if message.id != WM_COMMAND || message.lparam.0 != 0 || source > 1 {
        return None;
    }
    inner
        .select_menu_item(message.wparam.0 as u16)
        .then_some(LRESULT(0))
}

/// メニューの関数です。
///
/// メニューは、ウィンドウモードと、フルスクリーンの両方で使えます。境界なし表示と、透明な部分を持つウィンドウでは
/// 表示しません。一番上の項目を1つ以上加えると表示します。表示すると、その分だけウィンドウが高くなり、
/// クライアント領域の大きさは変わりません。フルスクリーンでは、画面の表示が小さくなります。
///
/// ウィンドウを使わない設定のときは[`WindowError::Disabled`]、ウィンドウが破棄されているときは[`WindowError::Destroyed`]、
/// 利用者が用意したウィンドウでは[`WindowError::UserWindow`]を返します。
///
/// ```no_run
/// # fn main() -> Result<(), dxrust::Error> {
/// use dxrust::{Dx, KeyAccelModifiers, KeyInput, MenuParent};
///
/// let dx = Dx::builder().window_mode(true).init()?;
/// dx.add_menu_item(MenuParent::Top, "ファイル", None)?;
/// let open = dx.add_menu_item("ファイル", "開く\tCtrl+O", None)?;
/// dx.add_menu_line("ファイル")?;
/// let exit = dx.add_menu_item("ファイル", "終了", None)?;
/// dx.add_key_accel(open, KeyInput::O, KeyAccelModifiers::CTRL)?;
/// while dx.process_message()? {
///     if dx.check_menu_item_select(open)? {
///         // ファイルを開く。
///     }
///     if dx.check_menu_item_select(exit)? {
///         break;
///     }
///     dx.screen_flip()?;
/// }
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// メニューを使うかを設定します。`SetUseMenuFlag`に当たります。
    ///
    /// `true`にすると、空のメニューを使い始めます。項目を加えるか、リソースから読み込むと、呼ばなくても使い始めます。
    /// `false`にすると、項目、選ばれた記録、[`Dx::add_key_accel`]の割り当てがすべてなくなります。
    ///
    /// # Errors
    ///
    /// ウィンドウを変えられないときも[`Error::Window`]を返します。そのときは、元のメニューが残ります。
    #[doc(alias = "SetUseMenuFlag")]
    pub fn set_use_menu_flag(&self, use_menu: bool) -> Result<(), Error> {
        let result = self.enter().set_use_menu_flag(use_menu);
        self.enter();
        Ok(result?)
    }

    /// メニューを使っているかを返します。`GetUseMenuFlag`に当たります。
    #[doc(alias = "GetUseMenuFlag")]
    pub fn use_menu_flag(&self) -> bool {
        self.enter().window.menu.menu.borrow().is_some()
    }

    /// `parent`の子の一番後ろに、`name`という項目を加え、その番号を返します。
    /// `AddMenuItem`の`MENUITEM_ADD_CHILD`、`AddMenuItem_Name`、`AddMenuItem_ID`に当たります。
    ///
    /// `id`は項目の番号で、`None`なら、使っていない一番小さい番号を付けます。`name`の`&`の次の文字は、Altキーと一緒に押して
    /// 選ぶキーになります。`name`の`\t`より後ろは、右に寄せて表示します。
    ///
    /// # Errors
    ///
    /// - `parent`の項目がないとき: [`WindowError::MenuItemNotFound`]
    /// - `name`がヌル文字を含むとき、`id`が0のとき、ほかの項目が`id`を使っているとき: [`Error::Core`]
    /// - ウィンドウを変えられないとき: [`Error::Window`]
    #[doc(alias = "AddMenuItem")]
    #[doc(alias = "AddMenuItemWithStrLen")]
    #[doc(alias = "AddMenuItem_Name")]
    #[doc(alias = "AddMenuItem_NameWithStrLen")]
    #[doc(alias = "AddMenuItem_ID")]
    #[doc(alias = "AddMenuItem_IDWithStrLen")]
    pub fn add_menu_item<'a>(
        &self,
        parent: impl Into<MenuParent<'a>>,
        name: &str,
        id: Option<u16>,
    ) -> Result<u16, Error> {
        let item = NewItem::Item { name, id };
        let result = self.enter().add_item(parent.into(), &item);
        self.enter();
        Ok(result?.unwrap_or_default())
    }

    /// `parent`の子の一番後ろに、区切り線を加えます。
    /// `AddMenuLine_Name`、`AddMenuLine_ID`に当たります。
    ///
    /// # Errors
    ///
    /// - `parent`の項目がないとき: [`WindowError::MenuItemNotFound`]
    /// - ウィンドウを変えられないとき: [`Error::Window`]
    #[doc(alias = "AddMenuLine_Name")]
    #[doc(alias = "AddMenuLine_NameWithStrLen")]
    #[doc(alias = "AddMenuLine_ID")]
    pub fn add_menu_line<'a>(&self, parent: impl Into<MenuParent<'a>>) -> Result<(), Error> {
        let result = self.enter().add_item(parent.into(), &NewItem::Line);
        self.enter();
        result.map(|_| ())
    }

    /// 項目`next`のすぐ上に、`name`という項目を加え、その番号を返します。一番上の項目では、左に加えます。
    /// `AddMenuItem`の`MENUITEM_ADD_INSERT`、`InsertMenuItem_Name`、`InsertMenuItem_ID`に当たります。
    ///
    /// `name`と`id`は[`Dx::add_menu_item`]と同じです。
    ///
    /// # Errors
    ///
    /// `next`の項目がないときは[`WindowError::MenuItemNotFound`]を返します。ほかは[`Dx::add_menu_item`]と同じです。
    #[doc(alias = "InsertMenuItem_Name")]
    #[doc(alias = "InsertMenuItem_NameWithStrLen")]
    #[doc(alias = "InsertMenuItem_ID")]
    pub fn insert_menu_item<'a>(
        &self,
        next: impl Into<MenuItemId<'a>>,
        name: &str,
        id: Option<u16>,
    ) -> Result<u16, Error> {
        let item = NewItem::Item { name, id };
        let result = self.enter().insert_item_before(next.into(), &item);
        self.enter();
        Ok(result?.unwrap_or_default())
    }

    /// 項目`next`のすぐ上に、区切り線を加えます。`InsertMenuLine_Name`、`InsertMenuLine_ID`に当たります。
    ///
    /// # Errors
    ///
    /// - `next`の項目がないとき: [`WindowError::MenuItemNotFound`]
    /// - ウィンドウを変えられないとき: [`Error::Window`]
    #[doc(alias = "InsertMenuLine_Name")]
    #[doc(alias = "InsertMenuLine_NameWithStrLen")]
    #[doc(alias = "InsertMenuLine_ID")]
    pub fn insert_menu_line<'a>(&self, next: impl Into<MenuItemId<'a>>) -> Result<(), Error> {
        let result = self.enter().insert_item_before(next.into(), &NewItem::Line);
        self.enter();
        result.map(|_| ())
    }

    /// 項目を、子の項目も含めて取り除きます。
    /// `DeleteMenuItem`、`DeleteMenuItem_Name`、`DeleteMenuItem_ID`に当たります。
    ///
    /// 取り除いた項目が選ばれた記録と、[`Dx::add_key_accel`]の割り当てもなくなります。
    ///
    /// # Errors
    ///
    /// - 項目がないとき: [`WindowError::MenuItemNotFound`]
    /// - ウィンドウを変えられないとき: [`Error::Window`]。項目は取り除かれています。
    #[doc(alias = "DeleteMenuItem")]
    #[doc(alias = "DeleteMenuItemWithStrLen")]
    #[doc(alias = "DeleteMenuItem_Name")]
    #[doc(alias = "DeleteMenuItem_NameWithStrLen")]
    #[doc(alias = "DeleteMenuItem_ID")]
    pub fn delete_menu_item<'a>(&self, item: impl Into<MenuItemId<'a>>) -> Result<(), Error> {
        let result = self.enter().delete_item(item.into());
        self.enter();
        Ok(result?)
    }

    /// すべての項目を取り除きます。`DeleteMenuItemAll`に当たります。
    ///
    /// 選ばれた記録と、[`Dx::add_key_accel`]の割り当てもなくなります。メニューを使っていなければ何もしません。
    ///
    /// # Errors
    ///
    /// ウィンドウを変えられないときも[`Error::Window`]を返します。そのときは、元の項目が残ります。
    #[doc(alias = "DeleteMenuItemAll")]
    pub fn delete_menu_item_all(&self) -> Result<(), Error> {
        let result = self.enter().delete_all_items();
        self.enter();
        Ok(result?)
    }

    /// 項目が選ばれたかを返し、その記録を消します。
    /// `CheckMenuItemSelect`、`CheckMenuItemSelect_Name`、`CheckMenuItemSelect_ID`に当たります。
    ///
    /// マウスかキーで項目を選ぶと、[`Dx::process_message`]の中で記録します。何回選んでも、記録は1つです。
    /// 子を持つ項目は、常に`false`です。
    ///
    /// # Errors
    ///
    /// 項目がないときは[`WindowError::MenuItemNotFound`]を返します。
    #[doc(alias = "CheckMenuItemSelect")]
    #[doc(alias = "CheckMenuItemSelectWithStrLen")]
    #[doc(alias = "CheckMenuItemSelect_Name")]
    #[doc(alias = "CheckMenuItemSelect_NameWithStrLen")]
    #[doc(alias = "CheckMenuItemSelect_ID")]
    pub fn check_menu_item_select<'a>(
        &self,
        item: impl Into<MenuItemId<'a>>,
    ) -> Result<bool, Error> {
        let window = &self.enter().window;
        window.library_hwnd()?;
        let id = window.menu.item_id(item.into())?;
        let mut selected = window.menu.selected.borrow_mut();
        let index = selected.iter().position(|it| Some(*it) == id);
        Ok(index.map(|index| selected.remove(index)).is_some())
    }

    /// どれかの項目が選ばれたかを返します。記録は消しません。`CheckMenuItemSelectAll`に当たります。
    #[doc(alias = "CheckMenuItemSelectAll")]
    pub fn check_menu_item_select_all(&self) -> bool {
        !self.enter().window.menu.selected.borrow().is_empty()
    }

    /// 項目が選ばれた記録を、すべて消します。`ClearMenuItemSelect`に当たります。
    #[doc(alias = "ClearMenuItemSelect")]
    pub fn clear_menu_item_select(&self) {
        self.enter().window.menu.selected.borrow_mut().clear();
    }

    /// 項目を選べるようにするかを設定します。
    /// `SetMenuItemEnable`、`SetMenuItemEnable_Name`、`SetMenuItemEnable_ID`に当たります。
    ///
    /// 選べない項目は灰色で表示します。その子の項目と、[`Dx::add_key_accel`]で割り当てたキーも働きません。
    ///
    /// # Errors
    ///
    /// 項目がないときは[`WindowError::MenuItemNotFound`]を返します。
    #[doc(alias = "SetMenuItemEnable")]
    #[doc(alias = "SetMenuItemEnableWithStrLen")]
    #[doc(alias = "SetMenuItemEnable_Name")]
    #[doc(alias = "SetMenuItemEnable_NameWithStrLen")]
    #[doc(alias = "SetMenuItemEnable_ID")]
    pub fn set_menu_item_enable<'a>(
        &self,
        item: impl Into<MenuItemId<'a>>,
        enabled: bool,
    ) -> Result<(), Error> {
        let result = self.enter().set_item_enabled(item.into(), enabled);
        self.enter();
        Ok(result?)
    }

    /// 項目に付ける印を設定します。
    /// `SetMenuItemMark`、`SetMenuItemMark_Name`、`SetMenuItemMark_ID`に当たります。
    ///
    /// 一番上の項目では、印は表示されません。
    ///
    /// # Errors
    ///
    /// 項目がないときは[`WindowError::MenuItemNotFound`]を返します。
    #[doc(alias = "SetMenuItemMark")]
    #[doc(alias = "SetMenuItemMarkWithStrLen")]
    #[doc(alias = "SetMenuItemMark_Name")]
    #[doc(alias = "SetMenuItemMark_NameWithStrLen")]
    #[doc(alias = "SetMenuItemMark_ID")]
    pub fn set_menu_item_mark<'a>(
        &self,
        item: impl Into<MenuItemId<'a>>,
        mark: MenuItemMark,
    ) -> Result<(), Error> {
        Ok(self.enter().set_item_mark(item.into(), mark)?)
    }

    /// 名前が`name`の項目の番号を返します。`GetMenuItemID`に当たります。
    ///
    /// # Errors
    ///
    /// 項目がないときと、リソースから読み込んだ、番号のない親の項目のときは[`WindowError::MenuItemNotFound`]を返します。
    #[doc(alias = "GetMenuItemID")]
    #[doc(alias = "GetMenuItemIDWithStrLen")]
    #[doc(alias = "GetMenuItemIDDX")]
    pub fn menu_item_id(&self, name: &str) -> Result<u16, Error> {
        let window = &self.enter().window;
        window.library_hwnd()?;
        let id = window.menu.item_id(MenuItemId::Name(name))?;
        Ok(id.ok_or(WindowError::MenuItemNotFound)?)
    }

    /// 番号が`id`の項目の名前を返します。`GetMenuItemName`に当たります。
    ///
    /// UTF-16として正しくない部分は、`�`に置き換えます。
    ///
    /// # Errors
    ///
    /// 項目がないときは[`WindowError::MenuItemNotFound`]を返します。
    #[doc(alias = "GetMenuItemName")]
    pub fn menu_item_name(&self, id: u16) -> Result<String, Error> {
        let window = &self.enter().window;
        window.library_hwnd()?;
        let entry = window.menu.current()?.find(MenuItemId::Id(id))?;
        let name = entry.name().map_err(WindowError::from)?;
        Ok(String::from_utf16_lossy(&name))
    }

    /// リソースからメニューを読み込みます。`LoadMenuResource`と`SetWindowMenu`に当たります。
    ///
    /// 今のメニューは、選ばれた記録と、[`Dx::add_key_accel`]の割り当ても含めて、なくなります。
    /// リソースは、[`Dx::set_resource_module`]で設定したモジュールから探します。
    ///
    /// # Errors
    ///
    /// - リソースを読み込めないとき: [`Error::System`]
    /// - 名前がヌル文字を含むとき: [`Error::Core`]
    /// - ウィンドウを変えられないとき: [`Error::Window`]
    ///
    /// 失敗したときは、元のメニューが残ります。
    #[doc(alias = "LoadMenuResource")]
    #[doc(alias = "SetWindowMenu")]
    pub fn load_menu_resource<'a>(&self, name: impl Into<ResourceId<'a>>) -> Result<(), Error> {
        let result = self.enter().load_menu(name.into());
        self.enter();
        result
    }

    /// 項目が選ばれたときに呼ぶ関数を設定します。`SetMenuItemSelectCallBackFunction`に当たります。
    ///
    /// 項目の名前と番号を渡します。呼ぶのは[`Dx::process_message`]などの、メッセージを処理する関数の中です。選ばれたことは、
    /// 呼ぶ前に記録します。`callback`は、[`Dx`]の関数を呼べます。
    #[doc(alias = "SetMenuItemSelectCallBackFunction")]
    pub fn set_menu_item_select_call_back_function(
        &self,
        callback: impl Fn(&str, u16) + 'static,
    ) -> Result<(), Error> {
        Ok(self.enter().set_select_callback(Some(Rc::new(callback)))?)
    }

    /// [`Dx::set_menu_item_select_call_back_function`]の設定を解除します。
    /// `SetMenuItemSelectCallBackFunction`に`NULL`を渡すことに当たります。
    pub fn clear_menu_item_select_call_back_function(&self) -> Result<(), Error> {
        Ok(self.enter().set_select_callback(None)?)
    }

    /// メニューを表示するかを設定します。`SetDisplayMenuFlag`に当たります。
    ///
    /// 既定値は`true`です。`false`にしても、項目と、[`Dx::add_key_accel`]で割り当てたキーは使えます。
    /// 最大化しているウィンドウで表示を変えると、様式が[`WindowStyleMode::StartMaximized`](crate::WindowStyleMode::StartMaximized)で
    /// なければ、最大化を解除します。
    ///
    /// # Errors
    ///
    /// ウィンドウを変えられないときも[`Error::Window`]を返します。設定は変わりません。
    #[doc(alias = "SetDisplayMenuFlag")]
    pub fn set_display_menu_flag(&self, display: bool) -> Result<(), Error> {
        let inner = self.enter();
        let result = inner.change_menu_setting(|state| &state.display, display);
        self.enter();
        Ok(result?)
    }

    /// メニューを表示する設定かを返します。`GetDisplayMenuFlag`に当たります。
    #[doc(alias = "GetDisplayMenuFlag")]
    pub fn display_menu_flag(&self) -> bool {
        self.enter().window.menu.display.get()
    }

    /// フルスクリーンで、カーソルの位置に合わせて、メニューの表示を切り替えるかを設定します。
    /// `SetAutoMenuDisplayFlag`に当たります。
    ///
    /// 既定値は`true`で、フルスクリーンでは、カーソルが描画画面の上から60ピクセルの範囲にある間だけメニューを表示します。
    /// [`Dx::process_message`]のたびに調べます。`false`にすると、フルスクリーンでも常に表示します。
    /// ウィンドウモードでは、どちらでも常に表示します。
    ///
    /// # Errors
    ///
    /// ウィンドウを変えられないときも[`Error::Window`]を返します。設定は変わりません。
    #[doc(alias = "SetAutoMenuDisplayFlag")]
    pub fn set_auto_menu_display_flag(&self, auto_display: bool) -> Result<(), Error> {
        let inner = self.enter();
        let result = inner.change_menu_setting(|state| &state.auto_display, auto_display);
        self.enter();
        Ok(result?)
    }
}

impl Inner {
    /// 1つの設定を変え、表示に反映する。失敗したときは元に戻す。
    fn change_menu_setting(
        &self,
        setting: impl Fn(&MenuState) -> &Cell<bool>,
        value: bool,
    ) -> Result<(), WindowError> {
        self.window.library_hwnd()?;
        let setting = setting(&self.window.menu);
        let old = setting.replace(value);
        let result = self.update_menu();
        if result.is_err() && setting.get() == value {
            setting.set(old);
        }
        result
    }
}
