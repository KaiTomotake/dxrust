//! 機器からの知らせを待つ、OSのイベント。

use std::{
    os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
    time::Duration,
};

use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    System::Threading::{CreateEventW, SetEvent, WaitForSingleObject},
};

use crate::error::{OsError, OsResultExt as _};

/// 待っていた1回だけ通す、自動リセットのイベント。
#[derive(Debug)]
pub(super) struct Event(OwnedHandle);

impl Event {
    pub(super) fn new() -> Result<Self, OsError> {
        // SAFETY: 名前と属性のないイベントを作る。
        let handle = unsafe { CreateEventW(None, false, false, None) }.os("CreateEventW")?;
        // SAFETY: 作ったハンドルの持ち主は、この値だけである。
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle.0) }))
    }

    /// この値が生きている間だけ有効なハンドルを返す。
    pub(super) fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }

    pub(super) fn set(&self) {
        // SAFETY: ハンドルは有効である。有効なイベントでは失敗しない。
        let _ = unsafe { SetEvent(self.handle()) };
    }

    /// 知らせを待つ。知らせがあれば`true`、`timeout`を過ぎると`false`を返す。
    pub(super) fn wait(&self, timeout: Duration) -> bool {
        let milliseconds = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: ハンドルは有効である。
        unsafe { WaitForSingleObject(self.handle(), milliseconds) == WAIT_OBJECT_0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 知らせを1回だけ通す() {
        let event = Event::new().unwrap();
        assert!(!event.wait(Duration::ZERO));
        event.set();
        assert!(event.wait(Duration::MAX));
        assert!(!event.wait(Duration::from_millis(1)));
    }
}
