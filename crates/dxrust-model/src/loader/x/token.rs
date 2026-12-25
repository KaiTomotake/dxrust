//! テキスト形式とバイナリ形式のXファイルを、同じ手順で読むための処理。

use std::str::FromStr;

use super::Result;
use crate::ModelError;

const TRUNCATED: ModelError = ModelError::corrupted("データの途中で終わっています");
const UNEXPECTED: ModelError = ModelError::corrupted("数値か文字列があるはずの所に、ありません");

/// オブジェクトの中に並ぶもの。
#[derive(Debug, PartialEq, Eq)]
pub enum Item<'a> {
    /// `テンプレート 名前 {`。続けて、テンプレートの値か、[`Tokens::skip_object`]を読む。
    Object { template: &'a [u8], name: &'a [u8] },
    /// `{名前}`。
    Reference(&'a [u8]),
    /// `}`。
    Close,
    /// データの終わり。
    End,
}

/// 並んだ値を、先頭から順に読む。
///
/// 値の間の`;`と`,`は、個数も種類も区別せずに読み飛ばす。区切りの付け方が仕様と違うファイルが多いため。
pub trait Tokens<'a> {
    /// 次のオブジェクト、参照、終わりのどれかを読む。その前に残っている値は読み飛ばす。
    fn item(&mut self) -> Result<Item<'a>>;
    fn integer(&mut self) -> Result<u32>;
    /// 負の数もある整数を読む。
    fn signed(&mut self) -> Result<i32>;
    fn float(&mut self) -> Result<f32>;
    fn string(&mut self) -> Result<&'a [u8]>;
    /// `{`の後から、対応する`}`までを読み飛ばす。
    fn skip_object(&mut self) -> Result<()>;
}

pub struct Text<'a> {
    rest: &'a [u8],
}

/// `text`の先頭の文字の、バイト数。`text`は空でないこと。
///
/// Shift_JISの2バイト文字の2バイト目には、`{`や`}`と同じ値がある。
fn char_len(text: &[u8]) -> usize {
    match text {
        [0x81..=0x9f | 0xe0..=0xfc, 0x40..=0x7e | 0x80..=0xfc, ..] => 2,
        _ => 1,
    }
}

/// 値を区切る文字か。ファイルの終わりを表す、制御文字も含む。
const fn is_separator(byte: u8) -> bool {
    matches!(byte, 0..=b' ' | b';' | b',')
}

impl<'a> Text<'a> {
    pub const fn new(rest: &'a [u8]) -> Self {
        Self { rest }
    }

    /// `is_end`が、残りの部分に対して初めて`true`を返す文字の前までを読む。なければ、終わりまでを読む。
    fn take_until(&mut self, is_end: impl Fn(&[u8]) -> bool) -> &'a [u8] {
        let mut length = 0;
        while let rest @ [_, ..] = &self.rest[length..]
            && !is_end(rest)
        {
            length += char_len(rest);
        }
        let (head, rest) = self.rest.split_at(length);
        self.rest = rest;
        head
    }

    /// 次の1バイトを読む。
    fn next(&mut self) -> Result<u8> {
        let (&byte, rest) = self.rest.split_first().ok_or(TRUNCATED)?;
        self.rest = rest;
        Ok(byte)
    }

    /// `//`のコメントかGUIDがあれば、読み飛ばして`true`を返す。
    fn skip_comment(&mut self) -> bool {
        match self.rest {
            [b'/', b'/', ..] => {
                self.take_until(|rest| rest[0] == b'\n');
            }
            [b'<', ..] => {
                self.take_until(|rest| matches!(rest[0], b'>' | b'{' | b'}'));
                self.rest = self.rest.strip_prefix(b">").unwrap_or(self.rest);
            }
            _ => return false,
        }
        true
    }

    /// 区切りとコメントを読み飛ばす。
    fn skip_separators(&mut self) {
        loop {
            match self.rest {
                [byte, rest @ ..] if is_separator(*byte) => self.rest = rest,
                // 名前の途中の`#`は、コメントではない。
                [b'#', ..] => {
                    self.take_until(|rest| rest[0] == b'\n');
                }
                _ => {
                    if !self.skip_comment() {
                        break;
                    }
                }
            }
        }
    }

    /// 次の値の、区切りか括弧の前までの文字を読む。
    fn word(&mut self) -> &'a [u8] {
        self.skip_separators();
        self.take_until(|rest| {
            is_separator(rest[0])
                || matches!(rest[0], b'{' | b'}' | b'"' | b'<')
                || rest.starts_with(b"//")
        })
    }

    /// `end`の前にある名前を読み、`end`の次に進む。名前がなければ、空の文字列を返す。
    fn name(&mut self, end: u8) -> Result<&'a [u8]> {
        let mut name: &[u8] = &[];
        loop {
            // 空白や`#`を含む名前もある。
            let part = self.take_until(|rest| {
                matches!(rest[0], b'{' | b'}' | b'<' | b'"') || rest.starts_with(b"//")
            });
            if name.is_empty() {
                name = part.trim_ascii();
            }
            if !self.skip_comment() {
                break;
            }
        }
        if self.next()? == end {
            Ok(name)
        } else {
            Err(ModelError::corrupted("括弧の対応が正しくありません"))
        }
    }

    /// 開いた`"`の次から、閉じる`"`までを読む。
    fn quoted(&mut self) -> Result<&'a [u8]> {
        let text = self.take_until(|rest| rest[0] == b'"');
        self.next()?;
        Ok(text)
    }
}

/// 先頭の、10進数の数字が続く部分を返す。
fn digits(text: &[u8]) -> &[u8] {
    let length = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
    &text[..length]
}

/// 先頭の、整数として読める部分を読む。後に文字が続いてもよい。
fn parse_integer<T: FromStr>(text: &[u8]) -> Result<T> {
    let sign = usize::from(matches!(text.first(), Some(b'+' | b'-')));
    let length = sign + digits(&text[sign..]).len();
    let text = str::from_utf8(&text[..length]).map_err(|_| UNEXPECTED)?;
    text.parse().map_err(|_| UNEXPECTED)
}

/// 先頭の、小数として読める部分を読む。`1.0f`のように、後に文字が続いてもよい。
fn parse_float(text: &[u8]) -> Option<f32> {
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
    str::from_utf8(&text[..length]).ok()?.parse().ok()
}

impl<'a> Tokens<'a> for Text<'a> {
    fn item(&mut self) -> Result<Item<'a>> {
        loop {
            self.skip_separators();
            match self.rest {
                [] => return Ok(Item::End),
                [b'}', rest @ ..] => {
                    self.rest = rest;
                    return Ok(Item::Close);
                }
                [b'{', rest @ ..] => {
                    self.rest = rest;
                    return Ok(Item::Reference(self.name(b'}')?));
                }
                [b'"', rest @ ..] => {
                    self.rest = rest;
                    self.quoted()?;
                }
                [b'0'..=b'9' | b'+' | b'-' | b'.', ..] => {
                    self.word();
                }
                _ => {
                    return Ok(Item::Object {
                        template: self.word(),
                        name: self.name(b'{')?,
                    });
                }
            }
        }
    }

    fn integer(&mut self) -> Result<u32> {
        parse_integer(self.word())
    }

    fn signed(&mut self) -> Result<i32> {
        parse_integer(self.word())
    }

    fn float(&mut self) -> Result<f32> {
        parse_float(self.word()).ok_or(UNEXPECTED)
    }

    fn string(&mut self) -> Result<&'a [u8]> {
        self.skip_separators();
        self.rest = self.rest.strip_prefix(b"\"").ok_or(UNEXPECTED)?;
        self.quoted()
    }

    fn skip_object(&mut self) -> Result<()> {
        let mut depth = 1_usize;
        while depth > 0 {
            self.take_until(|rest| {
                matches!(rest[0], b'{' | b'}' | b'"') || rest.starts_with(b"//")
            });
            if self.skip_comment() {
                continue;
            }
            match self.next()? {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {
                    self.quoted()?;
                }
            }
        }
        Ok(())
    }
}

/// バイナリ形式の、トークンの種類。
mod kind {
    pub const NAME: u16 = 1;
    pub const STRING: u16 = 2;
    pub const INTEGER: u16 = 3;
    pub const GUID: u16 = 5;
    pub const INTEGER_LIST: u16 = 6;
    pub const FLOAT_LIST: u16 = 7;
    pub const OPEN_BRACE: u16 = 10;
    pub const CLOSE_BRACE: u16 = 11;
    /// ほかの括弧と区切り。値を持たない。
    pub const FIRST_SYMBOL: u16 = 12;
    pub const LAST_SYMBOL: u16 = 20;
    pub const TEMPLATE: u16 = 31;
    /// テンプレートの宣言で使う、型の名前。値を持たない。
    pub const FIRST_TYPE: u16 = 40;
    pub const LAST_TYPE: u16 = 52;
}

enum Token<'a> {
    Name(&'a [u8]),
    String(&'a [u8]),
    Integers(&'a [[u8; 4]]),
    /// 1つの値の大きさは、ファイルによって違う。
    Floats(&'a [u8]),
    OpenBrace,
    CloseBrace,
    Template,
}

pub struct Binary<'a> {
    rest: &'a [u8],
    is_f64: bool,
    /// 読みかけの整数の並び。
    integers: &'a [[u8; 4]],
    /// 読みかけの小数の並び。
    floats: &'a [u8],
}

impl<'a> Binary<'a> {
    pub const fn new(rest: &'a [u8], is_f64: bool) -> Self {
        Self {
            rest,
            is_f64,
            integers: &[],
            floats: &[],
        }
    }

    fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let (head, rest) = self.rest.split_at_checked(size).ok_or(TRUNCATED)?;
        self.rest = rest;
        Ok(head)
    }

    /// 個数と、`size`バイトの値の並びを読む。
    fn list(&mut self, size: usize) -> Result<&'a [u8]> {
        let (count, rest) = self.rest.split_first_chunk().ok_or(TRUNCATED)?;
        self.rest = rest;
        let count = usize::try_from(u32::from_le_bytes(*count)).map_err(|_| TRUNCATED)?;
        self.take(count.checked_mul(size).ok_or(TRUNCATED)?)
    }

    /// 次のトークンを読む。区切り、GUID、空の並びは読み飛ばす。データの終わりなら`None`を返す。
    fn token(&mut self) -> Result<Option<Token<'a>>> {
        while !self.rest.is_empty() {
            let (kind, rest) = self.rest.split_first_chunk().ok_or(TRUNCATED)?;
            self.rest = rest;
            let token = match u16::from_le_bytes(*kind) {
                kind::NAME => Token::Name(self.list(1)?),
                kind::STRING => {
                    let text = self.list(1)?;
                    // 続く区切りは、仕様書では4バイトだが、2バイトで書くソフトもある。
                    if let [20 | 19, 0, 0, 0, rest @ ..] = self.rest {
                        self.rest = rest;
                    }
                    Token::String(text)
                }
                kind::INTEGER => Token::Integers(self.take(4)?.as_chunks().0),
                kind::INTEGER_LIST => Token::Integers(self.list(4)?.as_chunks().0),
                kind::FLOAT_LIST => Token::Floats(self.list(if self.is_f64 { 8 } else { 4 })?),
                kind::OPEN_BRACE => Token::OpenBrace,
                kind::CLOSE_BRACE => Token::CloseBrace,
                kind::TEMPLATE => Token::Template,
                kind::GUID => {
                    self.take(16)?;
                    continue;
                }
                kind::FIRST_SYMBOL..=kind::LAST_SYMBOL | kind::FIRST_TYPE..=kind::LAST_TYPE => {
                    continue;
                }
                _ => return Err(ModelError::corrupted("知らない種類のトークンがあります")),
            };
            // 個数が0の配列は、値の種類によらず、空の並びとして書かれることがある。
            if !matches!(token, Token::Integers([]) | Token::Floats([])) {
                return Ok(Some(token));
            }
        }
        Ok(None)
    }

    /// 名前があれば読み、続く括弧を読む。
    fn name(&mut self, is_end: impl Fn(&Token<'_>) -> bool) -> Result<&'a [u8]> {
        let mut token = self.token()?.ok_or(TRUNCATED)?;
        let mut name: &[u8] = &[];
        if let Token::Name(text) = token {
            name = text;
            token = self.token()?.ok_or(TRUNCATED)?;
        }
        if is_end(&token) {
            Ok(name)
        } else {
            Err(ModelError::corrupted("括弧の対応が正しくありません"))
        }
    }
}

impl<'a> Tokens<'a> for Binary<'a> {
    fn item(&mut self) -> Result<Item<'a>> {
        self.integers = &[];
        self.floats = &[];
        loop {
            match self.token()? {
                None => return Ok(Item::End),
                Some(Token::CloseBrace) => return Ok(Item::Close),
                Some(Token::OpenBrace) => {
                    let name = self.name(|token| matches!(token, Token::CloseBrace))?;
                    return Ok(Item::Reference(name));
                }
                Some(Token::Name(template)) => {
                    let name = self.name(|token| matches!(token, Token::OpenBrace))?;
                    return Ok(Item::Object { template, name });
                }
                Some(Token::Template) => {
                    self.name(|token| matches!(token, Token::OpenBrace))?;
                    self.skip_object()?;
                }
                Some(Token::String(_) | Token::Integers(_) | Token::Floats(_)) => {}
            }
        }
    }

    fn integer(&mut self) -> Result<u32> {
        loop {
            if let [value, rest @ ..] = self.integers {
                self.integers = rest;
                return Ok(u32::from_le_bytes(*value));
            }
            let Some(Token::Integers(values)) = self.token()? else {
                return Err(UNEXPECTED);
            };
            self.integers = values;
        }
    }

    fn signed(&mut self) -> Result<i32> {
        self.integer().map(u32::cast_signed)
    }

    fn float(&mut self) -> Result<f32> {
        while self.floats.is_empty() {
            let Some(Token::Floats(values)) = self.token()? else {
                return Err(UNEXPECTED);
            };
            self.floats = values;
        }
        // 並びの長さは、1つの値の大きさの倍数。
        if self.is_f64 {
            let (value, rest) = self.floats.split_first_chunk().ok_or(TRUNCATED)?;
            self.floats = rest;
            Ok(f64::from_le_bytes(*value) as f32)
        } else {
            let (value, rest) = self.floats.split_first_chunk().ok_or(TRUNCATED)?;
            self.floats = rest;
            Ok(f32::from_le_bytes(*value))
        }
    }

    fn string(&mut self) -> Result<&'a [u8]> {
        match self.token()? {
            Some(Token::String(text)) => Ok(text),
            _ => Err(UNEXPECTED),
        }
    }

    fn skip_object(&mut self) -> Result<()> {
        let mut depth = 1_usize;
        while depth > 0 {
            match self.token()?.ok_or(TRUNCATED)? {
                Token::OpenBrace => depth += 1,
                Token::CloseBrace => depth -= 1,
                _ => {}
            }
        }
        Ok(())
    }
}
