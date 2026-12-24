//! OSのファイルの読み込みと、読み込み方法の変更。

use std::{
    cell::RefCell,
    ffi::OsString,
    fmt,
    io,
    os::windows::{ffi::OsStringExt as _, fs::OpenOptionsExt as _},
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use dxrust_core::{
    FileError,
    FileInfo,
    FileRead,
    FindIterator,
    Stream,
    StreamFunction,
    system_time_from_file_time,
};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, FILETIME, HANDLE, WIN32_ERROR},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY,
            FILE_SHARE_READ,
            FindClose,
            FindFirstFileW,
            FindNextFileW,
            WIN32_FIND_DATAW,
        },
    },
    core::HSTRING,
};

use crate::{
    Dx,
    DxBuilder,
    Error,
    app::Inner,
    archive::{ArchiveConfig, ArchiveState},
};

type SharedStreamFunction = Arc<dyn StreamFunction>;

/// 初期化前の設定。
#[derive(Clone, Default)]
pub(crate) struct FileConfig {
    stream_function: Option<SharedStreamFunction>,
    pub(crate) archive: ArchiveConfig,
}

impl fmt::Debug for FileConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileConfig")
            .field(
                "is_stream_function_default",
                &self.stream_function.is_none(),
            )
            .field("archive", &self.archive)
            .finish()
    }
}

pub(crate) struct FileState {
    /// 利用者が設定した読み込み方法。既定では`None`。
    stream_function: RefCell<Option<SharedStreamFunction>>,
    pub(crate) archive: ArchiveState,
}

impl FileState {
    pub(crate) fn new(config: &FileConfig) -> Result<Self, Error> {
        Ok(Self {
            stream_function: RefCell::new(config.stream_function.clone()),
            archive: ArchiveState::new(&config.archive, Arc::new(ReadOnlyFileAccess))?,
        })
    }
}

impl Inner {
    /// 利用者が設定した読み込み方法と、開いた書庫を手放す。終了処理で呼ぶ。
    pub(crate) fn release_stream_function(&self) {
        let stream_function = self.file.stream_function.borrow_mut().take();
        self.panics.catch(|| drop(stream_function));
        self.panics.catch(|| self.file.archive.release_all());
    }
}

impl DxBuilder {
    /// ファイルを読む方法を設定します。初期化した後は[`Dx::change_stream_function`]で変えられます。
    pub fn stream_function(mut self, stream_function: Arc<dyn StreamFunction>) -> Self {
        self.file.stream_function = Some(stream_function);
        self
    }
}

impl Dx {
    /// ファイルを開きます。`FileRead_open`に当たります。
    ///
    /// 別のスレッドで読むときは、返した値の[`FileRead::read_async`]を使います。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let mut file = dx.file_read_open("scenario.txt")?;
    /// while let Some(line) = file.gets()? {
    ///     println!("{line}");
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - ファイルを開けないときは[`FileError::Open`]。
    /// - 開いた後に大きさを調べられないときは[`FileError::Io`]。
    pub fn file_read_open(&self, path: impl AsRef<Path>) -> Result<FileRead, Error> {
        let path = path.as_ref();
        let stream = self
            .stream_function()
            .open(path)
            .map_err(|error| FileError::open(path, error))?;
        Ok(FileRead::new(stream)?)
    }

    /// ファイルの大きさをバイト数で返します。`FileRead_size`に当たります。
    ///
    /// # Errors
    ///
    /// - ファイルを開けないときは[`FileError::Open`]。
    /// - 開いた後に大きさを調べられないときは[`FileError::Io`]。
    pub fn file_read_size(&self, path: impl AsRef<Path>) -> Result<u64, Error> {
        Ok(self.file_read_open(path)?.size())
    }

    /// ファイルの全体をメモリに読み込みます。`FileRead_fullyLoad`に当たります。
    ///
    /// # Errors
    ///
    /// - ファイルを開けないときは[`FileError::Open`]。
    /// - 大きさを調べられないとき、メモリを確保できないとき、読み込みに失敗したときは[`FileError::Io`]。
    pub fn file_read_fully_load(&self, path: impl AsRef<Path>) -> Result<Vec<u8>, Error> {
        Ok(self.file_read_open(path)?.fully_load()?)
    }

    /// 条件に合うファイルとフォルダーを、1つずつ検索します。`FileRead_findFirst`に当たります。
    ///
    /// `FileRead_findNext`の代わりに、返したイテレーターを使います。破棄すると検索を終えます。
    /// `pattern`の最後の部分では、`*`と`?`をワイルドカードとして使えます。
    /// 合うものがなければ、空のイテレーターを返します。順序は決まっていません。
    /// 既定の読み込み方法では、Windowsの制限により、フルパスにした`pattern`が約260文字を超えると失敗することがあります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// for info in dx.file_read_find("save/*.dat")? {
    ///     let info = info?;
    ///     println!("{}: {}バイト", info.name.display(), info.size);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 検索するフォルダーがないときなどに[`FileError::Find`]を返します。
    pub fn file_read_find(&self, pattern: impl AsRef<Path>) -> Result<FindFiles, Error> {
        let pattern = pattern.as_ref();
        let files = self
            .stream_function()
            .find(pattern)
            .map_err(|error| FileError::find(pattern, error))?;
        Ok(FindFiles {
            pattern: pattern.to_owned(),
            files,
        })
    }

    /// 条件に合うファイルとフォルダーの一覧を作ります。`FileRead_createInfo`に当たります。
    ///
    /// 条件の書き方は[`Dx::file_read_find`]と同じです。
    ///
    /// # Errors
    ///
    /// 検索に失敗すると[`FileError::Find`]を返します。
    pub fn file_read_create_info(&self, pattern: impl AsRef<Path>) -> Result<Vec<FileInfo>, Error> {
        self.file_read_find(pattern)?.collect()
    }

    /// ファイルを読む方法を変えます。`ChangeStreamFunction`に当たります。`None`で既定に戻します。
    ///
    /// 既定の方法は、OSのファイルとDXアーカイブを読みます。別の方法に変えると、DXアーカイブは使われません。
    /// 変える前に[`Dx::stream_function`]で得た既定の方法を呼べば、独自の方法からも使えます。
    ///
    /// すでに開いたファイルには影響しません。
    pub fn change_stream_function(&self, stream_function: Option<Arc<dyn StreamFunction>>) {
        let previous = self.enter().file.stream_function.replace(stream_function);
        // 利用者の`Drop`を、借用がない状態で呼ぶ。
        drop(previous);
    }

    /// ファイルを読む方法が既定のものかを返します。`GetStreamFunctionDefault`に当たります。
    pub fn stream_function_default(&self) -> bool {
        self.enter().file.stream_function.borrow().is_none()
    }

    /// ファイルを読む方法を返します。
    ///
    /// 独自の[`StreamFunction`]から、変更する前の方法を呼ぶときなどに使います。
    pub fn stream_function(&self) -> Arc<dyn StreamFunction> {
        let file = &self.enter().file;
        let stream_function = file.stream_function.borrow().clone();
        stream_function.unwrap_or_else(|| file.archive.stream_function())
    }

    /// パスをフルパスに変換します。`ConvertFullPath`に当たります。
    ///
    /// `current_dir`は、相対パスの基準になるフォルダーのフルパスです。
    /// `None`なら、[`StreamFunction::current_dir`]が返すフォルダーを使います。既定ではカレントディレクトリです。
    ///
    /// `.`と`..`を取り除きます。`\`で始まるパスは`current_dir`のドライブのルートから、`C:data`のように
    /// ドライブ名の直後に`\`がないパスは、そのドライブのルートからのパスとして扱います。
    /// ファイルがあるかは確かめません。
    ///
    /// # Errors
    ///
    /// - 基準になるフォルダーが必要なのにフルパスでないとき、`src`が`\\server`のように共有名のない
    ///   ネットワークのパスのときは[`Error::Core`]。
    /// - 基準になるフォルダーが必要なのに、取得できないときは[`FileError::Io`]。
    pub fn convert_full_path(
        &self,
        src: impl AsRef<Path>,
        current_dir: Option<&Path>,
    ) -> Result<PathBuf, Error> {
        self.enter();
        let src = src.as_ref();
        let needs_base = !matches!(src.components().next(), Some(Component::Prefix(_)));
        let current_dir = match current_dir {
            Some(current_dir) => current_dir.to_owned(),
            None if !needs_base => PathBuf::new(),
            None => self
                .stream_function()
                .current_dir()
                .map_err(|error| FileError::io("カレントディレクトリの取得", error))?,
        };
        Ok(dxrust_core::convert_full_path(src, current_dir)?)
    }
}

/// [`Dx::file_read_find`]が返す、検索結果のイテレーターです。
#[must_use = "イテレーターは、使うまで検索を進めません"]
pub struct FindFiles {
    pattern: PathBuf,
    files: FindIterator,
}

impl Iterator for FindFiles {
    type Item = Result<FileInfo, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let info = self.files.next()?;
        Some(info.map_err(|error| FileError::find(&self.pattern, error).into()))
    }
}

impl fmt::Debug for FindFiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FindFiles")
            .field("pattern", &self.pattern)
            .finish_non_exhaustive()
    }
}

/// OSのファイルを直接読む方法。
struct ReadOnlyFileAccess;

impl StreamFunction for ReadOnlyFileAccess {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        // 原典と同じく、読んでいる間の書き込みと削除を許さない。
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(path)?;
        Ok(Box::new(file))
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        std::env::current_dir()
    }

    fn find(&self, pattern: &Path) -> io::Result<FindIterator> {
        if pattern.as_os_str().as_encoded_bytes().contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "パスにヌル文字があります",
            ));
        }
        let mut data = WIN32_FIND_DATAW::default();
        // SAFETY: 文字列と`data`は呼び出しの間有効で、`data`は書き込み可能である。
        match unsafe { FindFirstFileW(&HSTRING::from(pattern), &mut data) } {
            Ok(handle) => Ok(Box::new(Find {
                handle: FindHandle(handle),
                next: Some(Ok(data)),
            })),
            Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => {
                Ok(Box::new(std::iter::empty()))
            }
            Err(error) => Err(io_error(&error)),
        }
    }
}

/// `io::Error::kind`で原因を区別できるように、`HRESULT`を元のエラーコードに戻す。
fn io_error(error: &windows::core::Error) -> io::Error {
    match WIN32_ERROR::from_error(error) {
        Some(code) => io::Error::from_raw_os_error(code.0.cast_signed()),
        None => io::Error::from_raw_os_error(error.code().0),
    }
}

/// `FindFirstFileW`のハンドル。
struct FindHandle(HANDLE);

impl Drop for FindHandle {
    fn drop(&mut self) {
        // SAFETY: `FindFirstFileW`が返した有効なハンドルで、ここで1回だけ閉じる。
        // 失敗しても、利用者にできることはない。
        let _ = unsafe { FindClose(self.0) };
    }
}

struct Find {
    handle: FindHandle,
    /// 次に返す情報か、その取得に失敗した原因。検索が終わったら`None`。
    next: Option<io::Result<WIN32_FIND_DATAW>>,
}

impl Iterator for Find {
    type Item = io::Result<FileInfo>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let info = match self.next.take()? {
                Ok(data) => file_info(&data),
                Err(error) => return Some(Err(error)),
            };
            let mut data = WIN32_FIND_DATAW::default();
            // SAFETY: ハンドルは有効で、`data`は書き込み可能である。
            self.next = match unsafe { FindNextFileW(self.handle.0, &mut data) } {
                Ok(()) => Some(Ok(data)),
                Err(error) if error.code() == ERROR_NO_MORE_FILES.to_hresult() => None,
                Err(error) => Some(Err(io_error(&error))),
            };
            // そのフォルダー自身と親のフォルダーは除く。
            if info.name != "." && info.name != ".." {
                return Some(Ok(info));
            }
        }
    }
}

fn file_info(data: &WIN32_FIND_DATAW) -> FileInfo {
    let name = data.cFileName.split(|&unit| unit == 0).next();
    FileInfo {
        name: OsString::from_wide(name.unwrap_or_default()),
        is_dir: data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
        size: join(data.nFileSizeHigh, data.nFileSizeLow),
        creation_time: system_time(data.ftCreationTime),
        last_write_time: system_time(data.ftLastWriteTime),
    }
}

fn join(high: u32, low: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

fn system_time(time: FILETIME) -> Option<SystemTime> {
    system_time_from_file_time(join(time.dwHighDateTime, time.dwLowDateTime))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;

    const fn file_time(ticks: u64) -> FILETIME {
        FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        }
    }

    #[test]
    fn 検索結果のデータを変換する() {
        let mut data = WIN32_FIND_DATAW {
            // FILE_ATTRIBUTE_DIRECTORYとFILE_ATTRIBUTE_HIDDEN
            dwFileAttributes: 0x12,
            // 2^32 + 5バイト
            nFileSizeHigh: 1,
            nFileSizeLow: 5,
            ftCreationTime: file_time(0),
            // Unixエポック
            ftLastWriteTime: file_time(0x019D_B1DE_D53E_8000),
            ..Default::default()
        };
        // 終端の後に、前の名前が残っている。
        data.cFileName[..4].copy_from_slice(&[0x7d75, 0x61, 0, 0x62]);
        assert_eq!(
            file_info(&data),
            FileInfo {
                name: "絵a".into(),
                is_dir: true,
                size: 0x1_0000_0005,
                creation_time: None,
                last_write_time: Some(UNIX_EPOCH),
            }
        );
        data.dwFileAttributes = 0x20;
        data.ftCreationTime = file_time(1);
        let info = file_info(&data);
        assert!(!info.is_dir);
        // 1601年1月1日の、100ナノ秒後。
        let expected = UNIX_EPOCH - Duration::new(11_644_473_599, 999_999_900);
        assert_eq!(info.creation_time, Some(expected));
    }
}
