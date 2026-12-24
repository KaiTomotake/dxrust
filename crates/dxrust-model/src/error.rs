use std::{io, path::PathBuf};

use dxrust_core::FileIoError;

/// 3Dモデルの読み込み、作成、保存で起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ModelError {
    /// 対応している3Dモデルの形式ではありません。
    #[error("対応している3Dモデルの形式ではありません")]
    UnknownFormat,
    /// データが壊れています。
    #[error("3Dモデルのデータが壊れています: {reason}")]
    Corrupted {
        /// 壊れていると判断した理由。
        reason: &'static str,
    },
    /// 対応していない内容が含まれます。
    #[error("対応していない内容が3Dモデルに含まれます: {reason}")]
    Unsupported {
        /// 対応していない内容。
        reason: &'static str,
    },
    /// 個数か大きさが、扱える上限を超えています。
    #[error("3Dモデルが大きすぎます: {reason}")]
    TooLarge {
        /// 上限を超えたもの。
        reason: &'static str,
    },
    /// 作成に使うデータが不正です。
    #[error("3Dモデルを作るデータが不正です: {reason}")]
    InvalidSource {
        /// 不正な内容。
        reason: &'static str,
    },
    /// アニメーションの対象に当たるフレームかシェイプが、保存先のモデルにありません。
    #[error("アニメーションの対象`{name}`が、保存するモデルにありません")]
    AnimTargetNotFound {
        /// 見つからないフレームかシェイプの名前。
        name: String,
    },
    /// メモリが足りません。
    #[error("3Dモデルを扱うメモリが足りません")]
    OutOfMemory,
    /// ファイルを書き込めません。
    #[error("3Dモデルのファイル`{}`を書き込めません", path.display())]
    Save {
        /// 保存しようとしたファイル。
        path: PathBuf,
        /// 原因。
        source: FileIoError,
    },
}

impl ModelError {
    /// [`ModelError::Save`]を作ります。
    pub fn save(path: impl Into<PathBuf>, source: io::Error) -> Self {
        Self::Save {
            path: path.into(),
            source: source.into(),
        }
    }

    pub(crate) const fn corrupted(reason: &'static str) -> Self {
        Self::Corrupted { reason }
    }
}
