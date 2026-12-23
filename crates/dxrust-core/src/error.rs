use crate::CharCodeError;

/// OSに依存しない処理で起きるエラーです。
///
/// 分野ごとのエラーは、対応する機能とともに追加します。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// 引数の値が、受け付ける範囲にありません。
    #[error("引数`{name}`が不正です: {reason}")]
    InvalidArgument {
        /// 引数の名前。
        name: &'static str,
        /// 受け付けない理由。
        reason: &'static str,
    },
    /// 文字コードの変換のエラーです。
    #[error(transparent)]
    CharCode(#[from] CharCodeError),
}

impl Error {
    /// [`Error::InvalidArgument`]を作ります。
    pub const fn invalid_argument(name: &'static str, reason: &'static str) -> Self {
        Self::InvalidArgument { name, reason }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 引数の名前と理由を表示する() {
        let error = Error::invalid_argument("width", "1以上にしてください");
        assert_eq!(
            error.to_string(),
            "引数`width`が不正です: 1以上にしてください"
        );
    }
}
