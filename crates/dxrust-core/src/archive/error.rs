use std::io;

/// DXアーカイブの内容を読めないときのエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ArchiveError {
    /// DXアーカイブではありません。
    #[error("DXアーカイブではありません")]
    InvalidSignature,
    /// 対応していない版です。読めるのは、版8(`0x0008`)だけです。
    #[error("DXアーカイブの版{version}には対応していません")]
    UnsupportedVersion {
        /// ファイルに記録されている版。
        version: u16,
    },
    /// 鍵文字列が違うか、データが壊れています。この2つは区別できません。
    #[error("DXアーカイブの鍵文字列が違うか、データが壊れています: {reason}")]
    Corrupted {
        /// 検出した異常。
        reason: &'static str,
    },
}

/// [`StreamFunction`](crate::StreamFunction)のエラーとして返すための変換です。
impl From<ArchiveError> for io::Error {
    fn from(error: ArchiveError) -> Self {
        Self::new(io::ErrorKind::InvalidData, error)
    }
}
