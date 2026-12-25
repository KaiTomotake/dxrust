//! FFI境界で捕捉したpanicの保管と再開。

use std::{
    any::Any,
    cell::RefCell,
    io::Write as _,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
};

type Payload = Box<dyn Any + Send>;

/// コールバックで起きたpanicを、FFI境界の外で再開するまで保管する。
#[derive(Default)]
pub(crate) struct PanicStore {
    payload: RefCell<Option<Payload>>,
}

impl PanicStore {
    /// `f`を実行する。panicした場合は保管し、`None`を返す。
    ///
    /// 保管できるのは最初の1つだけで、再開するまでに起きた次のpanicは捨てる。
    pub(crate) fn catch<R>(&self, f: impl FnOnce() -> R) -> Option<R> {
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(value) => Some(value),
            Err(payload) => {
                let mut slot = self.payload.borrow_mut();
                if slot.is_none() {
                    *slot = Some(payload);
                } else {
                    // ペイロードの`Drop`がpanicしてもFFI境界を越えないように、破棄せずに手放す。
                    std::mem::forget(payload);
                }
                None
            }
        }
    }

    /// 再開していないpanicがあるか。
    pub(crate) fn is_pending(&self) -> bool {
        self.payload.borrow().is_some()
    }

    /// 保管したpanicがあれば再開する。巻き戻しの途中では何もしない。
    pub(crate) fn resume(&self) {
        if std::thread::panicking() {
            return;
        }
        let payload = self.payload.borrow_mut().take();
        if let Some(payload) = payload {
            resume_unwind(payload);
        }
    }

    /// 保管したpanicがあれば、取り出さずにメッセージを返す。
    pub(crate) fn message(&self) -> Option<String> {
        self.payload.borrow().as_deref().map(panic_message)
    }

    /// 保管したpanicがあれば取り出し、メッセージを返す。
    pub(crate) fn take_message(&self) -> Option<String> {
        let payload = self.payload.borrow_mut().take()?;
        let message = panic_message(payload.as_ref());
        // ペイロードの`Drop`がpanicしても、終了処理を続ける。
        if let Err(second) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
            std::mem::forget(second);
        }
        Some(message)
    }

    /// 再開されなかったpanicを標準エラーに出力する。出力の失敗は無視する。
    pub(crate) fn report(&self) {
        if let Some(message) = self.take_message() {
            let _ = writeln!(
                std::io::stderr(),
                "dxrust: コールバックのpanicが再開されないまま終了しました: {message}"
            );
        }
    }
}

impl Drop for PanicStore {
    /// 終了処理の後にコールバックがpanicした場合も、気付けるようにする。
    fn drop(&mut self) {
        self.report();
    }
}

/// panicのメッセージ。文字列でなければ、その旨を表す文。
pub(crate) fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "文字列でないpanic".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panicしなければ値を返す() {
        let store = PanicStore::default();
        assert_eq!(store.catch(|| 5), Some(5));
        assert!(!store.is_pending());
        store.resume();
        assert_eq!(store.message(), None);
        assert_eq!(store.take_message(), None);
    }

    #[test]
    fn 捕捉したpanicを同じ値で1回だけ再開する() {
        let store = PanicStore::default();
        assert_eq!(store.catch(|| std::panic::panic_any(42_i32)), None);
        assert!(store.is_pending());
        let payload = catch_unwind(AssertUnwindSafe(|| store.resume())).unwrap_err();
        assert_eq!(payload.downcast_ref::<i32>(), Some(&42));
        assert!(!store.is_pending());
        store.resume();
    }

    #[test]
    fn 最初のpanicを残す() {
        let store = PanicStore::default();
        store.catch(|| panic!("1回目"));
        store.catch(|| panic!("2回目"));
        assert_eq!(store.take_message().as_deref(), Some("1回目"));
        assert_eq!(store.take_message(), None);
    }

    #[test]
    fn メッセージを取り出す() {
        let store = PanicStore::default();
        let number = 3;
        store.catch(|| panic!("番号{number}"));
        assert_eq!(store.take_message().as_deref(), Some("番号3"));
        store.catch(|| std::panic::panic_any(1_u8));
        assert_eq!(store.take_message().as_deref(), Some("文字列でないpanic"));
    }

    #[test]
    fn 巻き戻し中は再開しない() {
        struct ResumeOnDrop<'a>(&'a PanicStore);
        impl Drop for ResumeOnDrop<'_> {
            fn drop(&mut self) {
                // 巻き戻し中に再開すると、プロセスが異常終了する。
                self.0.resume();
            }
        }

        let store = PanicStore::default();
        store.catch(|| panic!("保管"));
        let payload = catch_unwind(AssertUnwindSafe(|| {
            let _guard = ResumeOnDrop(&store);
            panic!("外側");
        }))
        .unwrap_err();
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"外側"));
        assert_eq!(store.take_message().as_deref(), Some("保管"));
    }

    #[test]
    fn ペイロードの破棄がpanicしても続行する() {
        struct PanicOnDrop;
        impl Drop for PanicOnDrop {
            fn drop(&mut self) {
                panic!("破棄");
            }
        }

        let store = PanicStore::default();
        store.catch(|| std::panic::panic_any(PanicOnDrop));
        assert_eq!(store.take_message().as_deref(), Some("文字列でないpanic"));
        // 再開しないまま破棄した場合も同じ。
        store.catch(|| std::panic::panic_any(PanicOnDrop));
        drop(store);
    }
}
