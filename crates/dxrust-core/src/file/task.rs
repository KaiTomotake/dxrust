use std::{any::Any, fmt, thread::JoinHandle};

use super::{FileError, FileRead, read::read_error};

type Outcome = Result<(FileRead, Vec<u8>), FileError>;

/// 別のスレッドで進む読み込みです。[`FileRead::read_async`]で始めます。
///
/// 破棄すると、読み込みが終わるのを待ってからファイルを閉じます。このとき、読んだデータもエラーも失われます。
#[must_use = "`wait`を呼ぶまで、読んだデータを受け取れません"]
pub struct FileReadTask {
    /// `wait`か破棄で取り出すまで`Some`。
    thread: Option<JoinHandle<Outcome>>,
}

impl FileRead {
    /// 最大で`size`バイトを、別のスレッドで読み始めます。
    ///
    /// DxLibで`FileRead_open`の`ASync`を`TRUE`にした場合の`FileRead_read`に当たります。
    /// 読んでいる間はファイルを使えません。[`FileReadTask::wait`]がデータとともに返します。
    ///
    /// ```
    /// # use dxrust_core::FileRead;
    /// let file = FileRead::open_mem("abcdef");
    /// let task = file.read_async(4)?;
    /// while !task.idle_chk() {
    ///     // 読み終わるまで、画面の更新などを続けられる。
    /// #   std::thread::yield_now();
    /// }
    /// let (file, data) = task.wait()?;
    /// assert_eq!(data, b"abcd");
    /// assert_eq!(file.tell(), 4);
    /// # Ok::<(), dxrust_core::FileError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// スレッドを作れないときは[`FileError::Io`]を返します。このときファイルは閉じます。
    pub fn read_async(mut self, size: usize) -> Result<FileReadTask, FileError> {
        let thread = std::thread::Builder::new()
            .name("dxrust-file-read".to_owned())
            .spawn(move || {
                let data = self.read_vec(size as u64).map_err(read_error)?;
                Ok((self, data))
            })
            .map_err(|error| FileError::io("読み込み用のスレッドの作成", error))?;
        Ok(FileReadTask {
            thread: Some(thread),
        })
    }
}

impl FileReadTask {
    /// 読み込みが終わったかを返します。`FileRead_idle_chk`に当たります。
    ///
    /// 失敗して終わった場合も`true`です。
    pub fn idle_chk(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// 読み込みが終わるのを待ち、ファイルと、読んだデータを返します。
    ///
    /// データは、終端に達したときだけ`size`より短くなります。
    ///
    /// # Errors
    ///
    /// - 読み込みに失敗したときは[`FileError::Io`]。
    /// - 利用者が定義した読み込み元がpanicしたときは[`FileError::Panicked`]。
    ///
    /// どちらの場合も、ファイルは閉じます。
    pub fn wait(mut self) -> Result<(FileRead, Vec<u8>), FileError> {
        let Some(thread) = self.thread.take() else {
            unreachable!("`thread`を取り出すのは、値を消費する`wait`と`drop`だけ");
        };
        thread.join().unwrap_or_else(|payload| {
            let message = message(payload.as_ref());
            // ペイロードの`Drop`がpanicしても巻き込まれないように、破棄せずに手放す。
            std::mem::forget(payload);
            Err(FileError::Panicked { message })
        })
    }
}

impl Drop for FileReadTask {
    fn drop(&mut self) {
        if let Some(Err(payload)) = self.thread.take().map(JoinHandle::join) {
            std::mem::forget(payload);
        }
    }
}

impl fmt::Debug for FileReadTask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileReadTask")
            .field("idle", &self.idle_chk())
            .finish_non_exhaustive()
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
