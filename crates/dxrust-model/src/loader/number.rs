//! テキスト形式のファイルの数値を読む処理。

use std::str::FromStr;

use super::Result;
use crate::ModelError;

pub const TRUNCATED: ModelError = ModelError::corrupted("データの途中で終わっています");
pub const UNEXPECTED: ModelError =
    ModelError::corrupted("数値か文字列があるはずの所に、ありません");

/// 先頭の、10進数の数字が続く部分を返す。
fn digits(text: &[u8]) -> &[u8] {
    let length = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
    &text[..length]
}

/// 先頭の、整数として読める部分を読む。後に文字が続いてもよい。
pub fn parse_integer<T: FromStr>(text: &[u8]) -> Result<T> {
    let sign = usize::from(matches!(text.first(), Some(b'+' | b'-')));
    let length = sign + digits(&text[sign..]).len();
    let text = str::from_utf8(&text[..length]).map_err(|_| UNEXPECTED)?;
    text.parse().map_err(|_| UNEXPECTED)
}

/// 先頭の、小数として読める部分を読む。`1.0f`のように、後に文字が続いてもよい。
pub fn parse_float(text: &[u8]) -> Result<f32> {
    let mut length = usize::from(matches!(text.first(), Some(b'+' | b'-')));
    length += digits(&text[length..]).len();
    if text.get(length) == Some(&b'.') {
        length += 1 + digits(&text[length + 1..]).len();
    }
    if let Some(b'e' | b'E') = text.get(length) {
        let sign = usize::from(matches!(text.get(length + 1), Some(b'+' | b'-')));
        let exponent = digits(&text[length + 1 + sign..]).len();
        if exponent > 0 {
            length += 1 + sign + exponent;
        }
    }
    let text = str::from_utf8(&text[..length]).map_err(|_| UNEXPECTED)?;
    text.parse().map_err(|_| UNEXPECTED)
}
