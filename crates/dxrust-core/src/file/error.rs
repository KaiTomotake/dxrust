use std::{io, path::PathBuf};

use crate::{ArchiveError, CharCodeFormat};

/// ファイルの読み込みで起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FileError {
    /// ファイルを開けません。
    #[error("ファイル`{}`を開けません", path.display())]
    Open {
        /// 開こうとしたファイル。
        path: PathBuf,
        /// 原因。
        source: FileIoError,
    },
    /// ファイルを検索できません。
    #[error("`{}`を検索できません", pattern.display())]
    Find {
        /// 検索の条件。
        pattern: PathBuf,
        /// 原因。
        source: FileIoError,
    },
    /// 読み込みなどの処理に失敗しました。
    #[error("{operation}に失敗しました")]
    Io {
        /// 失敗した処理の名前。
        operation: &'static str,
        /// 原因。
        source: FileIoError,
    },
    /// 文字コードの形式を判定できません。
    #[error("文字コードの形式を判定できません")]
    UnknownCharCodeFormat,
    /// 指定した形式、または判定した形式の文字として読めないデータがあります。
    #[error("ファイルの{offset}バイト目からのデータを{format:?}の文字として読めません")]
    InvalidCharacter {
        /// 読み取りに使った形式。
        format: CharCodeFormat,
        /// 読めない文字の位置。ファイルの先頭からのバイト数です。
        offset: u64,
    },
    /// `scanf`の書式、または書式と引数の組み合わせが不正です。
    #[error("scanfの書式が不正です: {reason}")]
    InvalidScanfFormat {
        /// 受け付けない理由。
        reason: &'static str,
    },
    /// `scanf`で読んだ整数が、引数の型の範囲にありません。
    #[error("ファイルの{offset}バイト目からの整数が、引数の型の範囲にありません")]
    IntegerOutOfRange {
        /// 整数の位置。ファイルの先頭からのバイト数です。
        offset: u64,
    },
    /// 別のスレッドで動く読み込み処理がpanicしました。
    #[error("読み込み処理がpanicしました: {message}")]
    Panicked {
        /// panicのメッセージ。文字列でない場合は、その旨を表す文です。
        message: String,
    },
}

impl FileError {
    /// [`FileError::Open`]を作ります。
    pub fn open(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Open {
            path: path.into(),
            source: source.into(),
        }
    }

    /// [`FileError::Find`]を作ります。
    pub fn find(pattern: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Find {
            pattern: pattern.into(),
            source: source.into(),
        }
    }

    /// [`FileError::Io`]を作ります。
    pub fn io(operation: &'static str, source: io::Error) -> Self {
        Self::Io {
            operation,
            source: source.into(),
        }
    }
}

/// 比較と複製ができるように、[`io::Error`]の内容を写したものです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct FileIoError {
    kind: io::ErrorKind,
    code: Option<i32>,
    archive_error: Option<ArchiveError>,
    message: String,
}

impl FileIoError {
    /// エラーの種類を返します。
    pub fn kind(&self) -> io::ErrorKind {
        self.kind
    }

    /// OSのエラーコードを返します。OSのエラーでなければ`None`です。
    pub fn raw_os_error(&self) -> Option<i32> {
        self.code
    }

    /// DXアーカイブの内容を読めないことが原因なら、その詳細を返します。
    pub fn archive_error(&self) -> Option<&ArchiveError> {
        self.archive_error.as_ref()
    }
}

impl From<io::Error> for FileIoError {
    fn from(error: io::Error) -> Self {
        Self {
            kind: error.kind(),
            code: error.raw_os_error(),
            archive_error: error
                .get_ref()
                .and_then(|error| error.downcast_ref::<ArchiveError>())
                .cloned(),
            message: error.to_string(),
        }
    }
}
