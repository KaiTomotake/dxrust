use std::{io, path::PathBuf};

use dxrust_core::{FileIoError, ImageError};

/// 画像ファイルの読み込みと保存で起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ImageFileError {
    /// 対応している画像ファイルの形式ではありません。
    #[error("対応している画像ファイルの形式ではありません")]
    UnknownFormat,
    /// データが途中で終わっています。
    #[error("{format}のデータが途中で終わっています")]
    Truncated {
        /// ファイルの形式の名前。
        format: &'static str,
    },
    /// ファイルの内容が、形式の仕様に合いません。
    #[error("{format}のデータが不正です: {reason}")]
    InvalidData {
        /// ファイルの形式の名前。
        format: &'static str,
        /// 不正な箇所の説明。
        reason: &'static str,
    },
    /// ファイルの形式には含まれるものの、対応していない機能です。
    #[error("対応していない{format}です: {reason}")]
    Unsupported {
        /// ファイルの形式の名前。
        format: &'static str,
        /// 対応していない機能の説明。
        reason: &'static str,
    },
    /// 画像の大きさや画素の形式が不正か、メモリが足りません。
    #[error(transparent)]
    Image(#[from] ImageError),
    /// 利用者が登録した読み込み関数のエラーです。
    #[error("登録した読み込み関数が失敗しました: {message}")]
    UserGraphLoadFunction {
        /// 読み込み関数が設定した説明。
        message: String,
    },
    /// 画像ファイルを書き込めません。
    #[error("画像ファイル`{}`を書き込めません", path.display())]
    Save {
        /// 保存しようとしたファイル。
        path: PathBuf,
        /// 原因。
        source: FileIoError,
    },
}

impl ImageFileError {
    /// [`ImageFileError::Save`]を作ります。
    pub fn save(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Save {
            path: path.into(),
            source: source.into(),
        }
    }
}
