//! メニューの項目に割り当てるキー。

use std::{
    cell::RefCell,
    ops::{BitOr, BitOrAssign},
    rc::Rc,
};

use dxrust_core::Error as CoreError;
use windows::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::{
            VIRTUAL_KEY,
            VK_LCONTROL,
            VK_LMENU,
            VK_LSHIFT,
            VK_RCONTROL,
            VK_RMENU,
            VK_RSHIFT,
        },
        WindowsAndMessaging::{
            ACCEL,
            CreateAcceleratorTableW,
            DestroyAcceleratorTable,
            FALT,
            FCONTROL,
            FSHIFT,
            FVIRTKEY,
            HACCEL,
            IsChild,
            MSG,
            TranslateAcceleratorW,
        },
    },
};

use super::menu::MenuItemId;
use crate::{
    Dx,
    Error,
    KeyInput,
    WindowError,
    app::Inner,
    error::{OsError, OsResultExt as _},
};

/// [`Dx::add_key_accel`]で割り当てるキーと、同時に押すキーです。`|`で組み合わせます。
///
/// 含まれていないキーを押していると、働きません。
///
/// ```
/// use dxrust::KeyAccelModifiers;
///
/// let modifiers = KeyAccelModifiers::CTRL | KeyAccelModifiers::SHIFT;
/// assert!(modifiers.contains(KeyAccelModifiers::CTRL));
/// assert!(!modifiers.contains(KeyAccelModifiers::ALT));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct KeyAccelModifiers(u8);

impl KeyAccelModifiers {
    /// 何も押しません。
    pub const NONE: Self = Self(0);
    /// Ctrlキーです。左右は区別しません。
    pub const CTRL: Self = Self(1);
    /// Altキーです。左右は区別しません。
    pub const ALT: Self = Self(2);
    /// Shiftキーです。左右は区別しません。
    pub const SHIFT: Self = Self(4);

    /// `other`のキーをすべて含むかを返します。
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for KeyAccelModifiers {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for KeyAccelModifiers {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// 所有しているアクセラレーターの表。
#[derive(Debug)]
struct Table(HACCEL);

impl Table {
    /// 割り当てがなければ`None`を返す。
    fn new(accelerators: &[Accelerator]) -> Result<Option<Self>, OsError> {
        if accelerators.is_empty() {
            return Ok(None);
        }
        let accelerators: Vec<_> = accelerators.iter().map(|it| it.to_win32()).collect();
        // SAFETY: 表の内容は、呼び出しの間だけ使われる。`Drop`で解放する。
        let table = unsafe { CreateAcceleratorTableW(&accelerators) };
        Ok(Some(Self(table.os("CreateAcceleratorTableW")?)))
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        // SAFETY: この表を所有しており、ここで1回だけ解放する。
        let _ = unsafe { DestroyAcceleratorTable(self.0) };
    }
}

/// 1つの割り当て。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Accelerator {
    key: VIRTUAL_KEY,
    modifiers: KeyAccelModifiers,
    /// メニューの項目の番号。
    id: u16,
}

impl Accelerator {
    fn to_win32(self) -> ACCEL {
        let mut flags = FVIRTKEY;
        for (modifier, flag) in [
            (KeyAccelModifiers::CTRL, FCONTROL),
            (KeyAccelModifiers::ALT, FALT),
            (KeyAccelModifiers::SHIFT, FSHIFT),
        ] {
            if self.modifiers.contains(modifier) {
                flags.0 |= flag.0;
            }
        }
        ACCEL {
            fVirt: flags,
            key: self.key.0,
            cmd: self.id,
        }
    }
}

/// すべての割り当てと、それをOSに渡す表。
#[derive(Debug, Default)]
pub(super) struct Accelerators {
    list: Vec<Accelerator>,
    table: Option<Rc<Table>>,
}

impl Accelerators {
    fn new(list: Vec<Accelerator>) -> Result<Self, OsError> {
        let table = Table::new(&list)?.map(Rc::new);
        Ok(Self { list, table })
    }
}

#[derive(Debug, Default)]
pub(super) struct AcceleratorState(RefCell<Accelerators>);

impl AcceleratorState {
    /// `change`で割り当てを変え、表を作り直す。失敗したときは変えない。
    fn update(&self, change: impl FnOnce(&mut Vec<Accelerator>)) -> Result<(), OsError> {
        let mut list = self.0.borrow().list.clone();
        change(&mut list);
        if list != self.0.borrow().list {
            self.replace(Accelerators::new(list)?);
        }
        Ok(())
    }

    /// 番号が`ids`のどれかの項目への割り当てをなくす。
    pub(super) fn remove(&self, ids: &[u16]) -> Result<(), OsError> {
        self.update(|list| list.retain(|it| !ids.contains(&it.id)))
    }

    pub(super) fn replace(&self, accelerators: Accelerators) -> Accelerators {
        self.0.replace(accelerators)
    }
}

impl Inner {
    /// 割り当てたキーのメッセージなら、項目を選んで`true`を返す。
    pub(super) fn translate_accelerator(&self, message: &MSG) -> bool {
        // 途中で呼ばれるコールバックが割り当てを変えても、処理が終わるまで表を残す。
        let Some(table) = self.window.menu.accelerators.0.borrow().table.clone() else {
            return false;
        };
        let Ok(hwnd) = self.window.hwnd() else {
            return false;
        };
        if !belongs_to(hwnd, message.hwnd) {
            return false;
        }
        // SAFETY: ウィンドウと表は有効で、`message`は`PeekMessageW`が設定した値である。
        unsafe { TranslateAcceleratorW(hwnd, table.0, message) != 0 }
    }

    fn add_key_accel(
        &self,
        item: MenuItemId<'_>,
        key: KeyInput,
        modifiers: KeyAccelModifiers,
    ) -> Result<(), Error> {
        self.window.library_hwnd()?;
        let state = &self.window.menu;
        let invalid = |name, reason| Error::from(CoreError::invalid_argument(name, reason));
        let id = state
            .item_id(item)?
            .ok_or_else(|| invalid("item", "番号のない項目には割り当てられません"))?;
        let key = key.virtual_key();
        if is_modifier(key) {
            let reason = "Ctrlキー、Altキー、Shiftキーは、`modifiers`で指定してください";
            return Err(invalid("key", reason));
        }
        state
            .accelerators
            .update(|list| {
                list.retain(|it| (it.key, it.modifiers) != (key, modifiers));
                list.push(Accelerator { key, modifiers, id });
            })
            .map_err(WindowError::from)?;
        Ok(())
    }
}

/// `target`が、`hwnd`か、その子孫のウィンドウか。ほかのウィンドウへの入力を奪わないために調べる。
fn belongs_to(hwnd: HWND, target: HWND) -> bool {
    // SAFETY: 親子の関係を調べるだけで、無効なハンドルではFALSEが返る。
    target == hwnd || unsafe { IsChild(hwnd, target) }.as_bool()
}

/// 押したときのメッセージでは、左右を区別しない値が届くキーか。
fn is_modifier(key: VIRTUAL_KEY) -> bool {
    [
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_LMENU,
        VK_RMENU,
    ]
    .contains(&key)
}

/// メニューの項目にキーを割り当てる関数です。
///
/// ウィンドウを使わない設定のときは[`WindowError::Disabled`]、ウィンドウが破棄されているときは[`WindowError::Destroyed`]、
/// 利用者が用意したウィンドウでは[`WindowError::UserWindow`]を返します。
impl Dx {
    /// メニューの項目`item`に、キーを割り当てます。`modifiers`のキーと一緒に`key`を押すと、項目を選んだことになります。
    /// `AddKeyAccel`、`AddKeyAccel_Name`、`AddKeyAccel_ID`に当たります。
    ///
    /// 1つの項目に、いくつも割り当てられます。同じキーの組み合わせを割り当て直すと、後の方だけが働きます。
    /// 項目を取り除くと、割り当てもなくなります。メニューを表示していなくても働きます。
    ///
    /// 割り当てたキーを押すと、文字の入力([`Dx::input_char`]など)には届きません。
    /// [`Dx::check_hit_key`]などのキーの状態は変わりません。[`KeyInput::NumPadEnter`]は、[`KeyInput::Return`]と区別しません。
    ///
    /// # Errors
    ///
    /// - 項目がないとき: [`WindowError::MenuItemNotFound`]
    /// - `key`がCtrlキー、Altキー、Shiftキーのときと、リソースから読み込んだ、番号のない親の項目のとき: [`Error::Core`]
    /// - 割り当てられないとき: [`Error::Window`]
    #[doc(alias = "AddKeyAccel")]
    #[doc(alias = "AddKeyAccelWithStrLen")]
    #[doc(alias = "AddKeyAccel_Name")]
    #[doc(alias = "AddKeyAccel_NameWithStrLen")]
    #[doc(alias = "AddKeyAccel_ID")]
    pub fn add_key_accel<'a>(
        &self,
        item: impl Into<MenuItemId<'a>>,
        key: KeyInput,
        modifiers: KeyAccelModifiers,
    ) -> Result<(), Error> {
        self.enter().add_key_accel(item.into(), key, modifiers)
    }

    /// キーの割り当てを、すべてなくします。`ClearKeyAccel`と、`SetUseKeyAccelFlag`に`FALSE`を渡すことに当たります。
    #[doc(alias = "ClearKeyAccel")]
    #[doc(alias = "SetUseKeyAccelFlag")]
    pub fn clear_key_accel(&self) -> Result<(), Error> {
        let window = &self.enter().window;
        window.library_hwnd()?;
        window.menu.accelerators.replace(Accelerators::default());
        Ok(())
    }
}
