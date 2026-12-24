//! ファイルの読み込みです。
//!
//! OSのファイルを開く処理は、`dxrust`が[`StreamFunction`]として実装します。

mod detect;
mod error;
mod path;
mod read;
mod scanf;
mod task;
mod worker;

use std::{
    ffi::OsString,
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub use error::{FileError, FileIoError};
pub use path::convert_full_path;
pub use read::FileRead;
pub use scanf::ScanfArg;
pub use task::FileReadTask;
pub(crate) use worker::Worker;

/// 読み込み元のデータです。DxLibの`STREAMDATASHRED`に当たります。
///
/// [`Read`]、[`Seek`]、[`Send`]を実装した型は、すべてこのトレイトを実装します。
/// ファイル、メモリ、利用者が定義した型を、[`FileRead`]で同じように読めます。
pub trait Stream: Read + Seek + Send {}

impl<T: Read + Seek + Send + ?Sized> Stream for T {}

/// ファイルを開く処理と検索する処理です。DxLibの`STREAMDATASHREDTYPE2`に当たります。
///
/// 独自の書庫などからファイルを読むときに実装し、`dxrust`の`Dx::change_stream_function`で設定します。
/// 別のスレッドからも呼ばれることがあります。
pub trait StreamFunction: Send + Sync {
    /// ファイルを開きます。
    ///
    /// 返した値は、長さが変わらないものとして扱います。
    ///
    /// # Errors
    ///
    /// ファイルを開けないときに、その原因を返します。
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>>;

    /// 相対パスの基準になるフォルダーを、フルパスで返します。
    ///
    /// # Errors
    ///
    /// フォルダーを取得できないときに、その原因を返します。
    fn current_dir(&self) -> io::Result<PathBuf>;

    /// 条件に合うファイルとフォルダーを検索します。
    ///
    /// `pattern`の最後の部分では、`*`と`?`をワイルドカードとして扱います。
    /// 合うものがなければ、空のイテレーターを返します。
    ///
    /// # Errors
    ///
    /// 検索するフォルダーがないときなどに、その原因を返します。
    fn find(&self, pattern: &Path) -> io::Result<FindIterator>;
}

/// [`StreamFunction::find`]が返す、検索結果のイテレーターです。
pub type FindIterator = Box<dyn Iterator<Item = io::Result<FileInfo>>>;

/// ファイルかフォルダーの情報です。DxLibの`FILEINFO`に当たります。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    /// 名前。フォルダーの部分は含みません。
    pub name: OsString,
    /// フォルダーなら`true`。
    pub is_dir: bool,
    /// 大きさ(バイト)。
    pub size: u64,
    /// 作成日時。記録されていなければ`None`です。
    pub creation_time: Option<SystemTime>,
    /// 最後に書き込んだ日時。記録されていなければ`None`です。
    pub last_write_time: Option<SystemTime>,
}

/// Windowsの`FILETIME`の値を変換します。0は、日時が記録されていないことを表します。
///
/// `ticks`は、1601年1月1日から数えた、100ナノ秒単位の時間です。
pub fn system_time_from_file_time(ticks: u64) -> Option<SystemTime> {
    /// 1601年1月1日から1970年1月1日までの秒数。
    const UNIX_EPOCH_SECONDS: u64 = 11_644_473_600;
    if ticks == 0 {
        return None;
    }
    let since_1601 =
        Duration::from_secs(ticks / 10_000_000) + Duration::from_nanos(ticks % 10_000_000 * 100);
    UNIX_EPOCH
        .checked_sub(Duration::from_secs(UNIX_EPOCH_SECONDS))?
        .checked_add(since_1601)
}

#[cfg(test)]
mod tests;
