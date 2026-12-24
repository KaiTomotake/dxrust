use std::{any::Any, thread::JoinHandle};

use super::FileError;

/// 別のスレッドで進む処理。破棄すると、終わるのを待つ。
pub(crate) struct Worker<T> {
    /// `join`か破棄で取り出すまで`Some`。
    thread: Option<JoinHandle<T>>,
}

impl<T: Send + 'static> Worker<T> {
    pub(crate) fn spawn(
        name: &str,
        action: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Self, FileError> {
        let thread = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(action)
            .map_err(|error| FileError::io("読み込み用のスレッドの作成", error))?;
        Ok(Self {
            thread: Some(thread),
        })
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// 終わるのを待ち、結果を返す。panicしていれば[`FileError::Panicked`]を返す。
    pub(crate) fn join(mut self) -> Result<T, FileError> {
        let Some(thread) = self.thread.take() else {
            unreachable!("`thread`を取り出すのは、値を消費する`join`と`drop`だけ");
        };
        thread.join().map_err(|payload| {
            let message = message(payload.as_ref());
            // ペイロードの`Drop`がpanicしても巻き込まれないように、破棄せずに手放す。
            std::mem::forget(payload);
            FileError::Panicked { message }
        })
    }
}

impl<T> Drop for Worker<T> {
    fn drop(&mut self) {
        if let Some(Err(payload)) = self.thread.take().map(JoinHandle::join) {
            std::mem::forget(payload);
        }
    }
}

fn message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "文字列でないpanic".to_owned()
    }
}
