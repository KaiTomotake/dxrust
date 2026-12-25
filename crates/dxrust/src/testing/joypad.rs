//! ジョイパッドの試験のための機能。

use std::{cell::RefCell, rc::Rc};

pub use crate::input::joypad::JoypadApi;

thread_local! {
    static JOYPAD_API: RefCell<Option<Rc<dyn JoypadApi>>> = const { RefCell::new(None) };
}

/// このスレッドで次に初期化するときから、ジョイパッドを扱うOSの機能を`api`に替えます。
pub fn use_joypad_api(api: Rc<dyn JoypadApi>) {
    JOYPAD_API.set(Some(api));
}

pub(crate) fn joypad_api() -> Option<Rc<dyn JoypadApi>> {
    JOYPAD_API.with_borrow(Clone::clone)
}
