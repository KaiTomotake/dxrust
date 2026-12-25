//! MQOファイルの、値の並びを読む処理。

use super::{
    super::number::{TRUNCATED, UNEXPECTED, parse_float, parse_integer},
    Result,
};
use crate::ModelError;

/// 値を区切る文字か。ファイルの終わりを表す、制御文字も含む。
const fn is_space(byte: u8) -> bool {
    byte <= b' '
}

/// 並んだ値を、先頭から順に読む。
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub const fn new(rest: &'a [u8]) -> Self {
        Self { rest }
    }

    /// `is_end`が`true`を返す最初の文字の前までを読む。なければ、終わりまでを読む。
    fn take_until(&mut self, is_end: impl Fn(u8) -> bool) -> &'a [u8] {
        let length = self.rest.iter().position(|&byte| is_end(byte));
        let (head, rest) = self.rest.split_at(length.unwrap_or(self.rest.len()));
        self.rest = rest;
        head
    }

    /// 空白を読み飛ばして、次の文字を返す。データの終わりなら`None`を返す。
    pub fn peek(&mut self) -> Option<u8> {
        self.take_until(|byte| !is_space(byte));
        self.rest.first().copied()
    }

    /// 次が`byte`なら、その次に進んで`true`を返す。
    pub fn skip(&mut self, byte: u8) -> bool {
        let is_next = self.peek() == Some(byte);
        if is_next {
            self.rest = &self.rest[1..];
        }
        is_next
    }

    /// 次にあるはずの括弧を読む。
    pub fn bracket(&mut self, bracket: u8) -> Result<()> {
        if self.skip(bracket) {
            Ok(())
        } else if self.rest.is_empty() {
            Err(TRUNCATED)
        } else {
            Err(ModelError::corrupted("括弧の対応が正しくありません"))
        }
    }

    /// 次が英字なら、項目の名前を読む。
    pub fn keyword(&mut self) -> Option<&'a [u8]> {
        self.peek()
            .filter(u8::is_ascii_alphabetic)
            .map(|_| self.take_until(|byte| !byte.is_ascii_alphanumeric() && byte != b'_'))
    }

    /// 次が英字なら、大文字と小文字を区別しない項目の名前を、小文字にして読む。
    pub fn chunk_name(&mut self) -> Option<Vec<u8>> {
        self.keyword().map(<[u8]>::to_ascii_lowercase)
    }

    /// 空白か括弧の前までの文字を読む。
    fn word(&mut self) -> &'a [u8] {
        self.peek();
        self.take_until(|byte| is_space(byte) || matches!(byte, b'(' | b')' | b'{' | b'}' | b'"'))
    }

    pub fn integer(&mut self) -> Result<i64> {
        parse_integer(self.word())
    }

    pub fn float(&mut self) -> Result<f32> {
        parse_float(self.word())
    }

    pub fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut values = [0.0; N];
        for value in &mut values {
            *value = self.float()?;
        }
        Ok(values)
    }

    /// `"`で囲まれた文字列を読む。
    pub fn string(&mut self) -> Result<&'a [u8]> {
        if !self.skip(b'"') {
            return Err(UNEXPECTED);
        }
        // Shift_JISなどの2バイト文字の2バイト目に、`"`と同じ値はない。
        let text = self.take_until(|byte| byte == b'"');
        self.rest = self.rest.strip_prefix(b"\"").ok_or(TRUNCATED)?;
        Ok(text)
    }

    /// 使わない値を1つ読み飛ばす。括弧で始まれば、対応する閉じ括弧までを読み飛ばす。
    ///
    /// 開いていない括弧が閉じるときと、バイナリ形式の頂点があるときは、エラーを返す。
    pub fn skip_value(&mut self) -> Result<()> {
        let mut depth = 0_usize;
        loop {
            match self.peek().ok_or(TRUNCATED)? {
                b'"' => {
                    self.string()?;
                }
                bracket @ (b'(' | b'{') => {
                    self.bracket(bracket)?;
                    depth += 1;
                }
                bracket @ (b')' | b'}') => {
                    depth = (depth.checked_sub(1))
                        .ok_or(ModelError::corrupted("括弧の対応が正しくありません"))?;
                    self.bracket(bracket)?;
                }
                // 中身のバイト列には、括弧と同じ値も含まれるので、終わりを探せない。
                _ if self.word().eq_ignore_ascii_case(b"BVertex") => {
                    return Err(ModelError::Unsupported {
                        reason: "バイナリ形式の頂点を含むMQOファイル",
                    });
                }
                _ => {}
            }
            if depth == 0 {
                return Ok(());
            }
        }
    }

    /// 1行の残りを読み飛ばす。
    pub fn skip_line(&mut self) {
        self.take_until(|byte| byte == b'\n');
    }
}
