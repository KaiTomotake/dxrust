//! 文字コードの変換です。
//!
//! 複数バイトの文字コードと欧文の文字コードは、最初に使うときに作る対応表で変換します。

mod table;

use table::Table;

/// 文字コードの形式です。DxLibの`DX_CHARCODEFORMAT_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CharCodeFormat {
    /// Shift_JIS(Windowsのコードページ932)。
    ShiftJis,
    /// 簡体字中国語(コードページ936)。GB2312を含むGBKとして扱います。
    Gb2312,
    /// 韓国語(コードページ949)。EUC-KRを含む拡張完成型です。
    Uhc,
    /// 繁体字中国語(コードページ950)。
    Big5,
    /// リトルエンディアンのUTF-16。
    Utf16Le,
    /// ビッグエンディアンのUTF-16。
    Utf16Be,
    /// 欧文(コードページ1252)。
    Windows1252,
    /// 欧文(ISO/IEC 8859-15)。
    Iso8859_15,
    /// UTF-8。
    Utf8,
    /// 7ビットのASCII。
    Ascii,
    /// リトルエンディアンのUTF-32。
    Utf32Le,
    /// ビッグエンディアンのUTF-32。
    Utf32Be,
}

/// 文字コードの変換で起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CharCodeError {
    /// 変換元に、その形式の文字として読めないバイト列があります。途中で切れた文字も含みます。
    #[error("{offset}バイト目からのデータを{format:?}の文字として読めません")]
    InvalidSequence {
        /// 変換元の形式。
        format: CharCodeFormat,
        /// 読めない文字の先頭の位置。変換元の先頭からのバイト数です。
        offset: usize,
    },
    /// 変換先の形式で表せない文字があります。
    #[error("{offset}バイト目の文字{character:?}は{format:?}で表せません")]
    Unmappable {
        /// 変換先の形式。
        format: CharCodeFormat,
        /// 表せない文字。
        character: char,
        /// 文字の位置。変換元の先頭からのバイト数です。
        offset: usize,
    },
}

impl CharCodeFormat {
    /// バイト列を文字列に変換します。
    ///
    /// U+0000で打ち切らず、`bytes`の全体を変換します。先頭のBOMは取り除かず、U+FEFFにします。
    ///
    /// # Errors
    ///
    /// この形式の文字として読めない部分があると、[`CharCodeError::InvalidSequence`]を返します。
    ///
    /// ```
    /// # use dxrust_core::CharCodeFormat;
    /// let text = CharCodeFormat::ShiftJis.decode(&[0x82, 0xa0, 0xb1])?;
    /// assert_eq!(text, "あｱ");
    /// # Ok::<(), dxrust_core::CharCodeError>(())
    /// ```
    pub fn decode(self, bytes: &[u8]) -> Result<String, CharCodeError> {
        let mut text = String::with_capacity(bytes.len());
        self.for_each_char(bytes, |_, character| {
            text.push(character);
            Ok(())
        })?;
        Ok(text)
    }

    /// 文字列をバイト列に変換します。
    ///
    /// 終端のヌル文字とBOMは付けません。
    ///
    /// # Errors
    ///
    /// この形式で表せない文字があると、[`CharCodeError::Unmappable`]を返します。
    ///
    /// ```
    /// # use dxrust_core::CharCodeFormat;
    /// assert_eq!(CharCodeFormat::Utf16Le.encode("あ")?, [0x42, 0x30]);
    /// assert!(CharCodeFormat::ShiftJis.encode("😀").is_err());
    /// # Ok::<(), dxrust_core::CharCodeError>(())
    /// ```
    pub fn encode(self, text: &str) -> Result<Vec<u8>, CharCodeError> {
        let mut bytes = Vec::with_capacity(text.len());
        for (offset, character) in text.char_indices() {
            self.push_char(offset, character, &mut bytes)?;
        }
        Ok(bytes)
    }

    /// `bytes`の文字を、位置とともに順に`action`へ渡します。
    pub(crate) fn for_each_char(
        self,
        bytes: &[u8],
        mut action: impl FnMut(usize, char) -> Result<(), CharCodeError>,
    ) -> Result<(), CharCodeError> {
        let mut offset = 0;
        while offset < bytes.len() {
            let (character, length) =
                self.first_char(&bytes[offset..])
                    .ok_or(CharCodeError::InvalidSequence {
                        format: self,
                        offset,
                    })?;
            action(offset, character)?;
            offset += length;
        }
        Ok(())
    }

    /// 先頭の1文字と、そのバイト数を返します。読めないときは`None`です。
    pub(crate) fn first_char(self, bytes: &[u8]) -> Option<(char, usize)> {
        if let Some(table) = Table::of(self) {
            return table.first_char(bytes);
        }
        match self {
            Self::Utf16Le => first_utf16(bytes, u16::from_le_bytes),
            Self::Utf16Be => first_utf16(bytes, u16::from_be_bytes),
            Self::Utf32Le => first_utf32(bytes, u32::from_le_bytes),
            Self::Utf32Be => first_utf32(bytes, u32::from_be_bytes),
            Self::Utf8 => first_utf8(bytes),
            // 残りはASCII。表を使う形式は、上で処理している。
            _ => bytes
                .first()
                .filter(|byte| byte.is_ascii())
                .map(|&byte| (char::from(byte), 1)),
        }
    }

    /// 1文字を`bytes`の末尾に書き込みます。`offset`は、エラーに含める変換元の位置です。
    fn push_char(
        self,
        offset: usize,
        character: char,
        bytes: &mut Vec<u8>,
    ) -> Result<(), CharCodeError> {
        let unmappable = CharCodeError::Unmappable {
            format: self,
            character,
            offset,
        };
        if let Some(table) = Table::of(self) {
            let code = table.code(character).ok_or(unmappable)?;
            match code.to_be_bytes() {
                [0, single] => bytes.push(single),
                double => bytes.extend(double),
            }
            return Ok(());
        }
        match self {
            Self::Utf16Le => {
                let units = &mut [0; 2];
                bytes.extend(
                    character
                        .encode_utf16(units)
                        .iter()
                        .flat_map(|unit| unit.to_le_bytes()),
                );
            }
            Self::Utf16Be => {
                let units = &mut [0; 2];
                bytes.extend(
                    character
                        .encode_utf16(units)
                        .iter()
                        .flat_map(|unit| unit.to_be_bytes()),
                );
            }
            Self::Utf32Le => bytes.extend(u32::from(character).to_le_bytes()),
            Self::Utf32Be => bytes.extend(u32::from(character).to_be_bytes()),
            Self::Utf8 => bytes.extend(character.encode_utf8(&mut [0; 4]).bytes()),
            // 残りはASCII。表を使う形式は、上で処理している。
            _ if character.is_ascii() => bytes.push(character as u8),
            _ => return Err(unmappable),
        }
        Ok(())
    }
}

fn first_utf8(bytes: &[u8]) -> Option<(char, usize)> {
    let length = match bytes.first()? {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    let character = str::from_utf8(bytes.get(..length)?).ok()?.chars().next()?;
    Some((character, length))
}

fn first_utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> Option<(char, usize)> {
    let (units, _) = bytes.as_chunks::<2>();
    let units = units.iter().take(2).map(|&bytes| unit(bytes));
    let character = char::decode_utf16(units).next()?.ok()?;
    Some((character, character.len_utf16() * 2))
}

fn first_utf32(bytes: &[u8], unit: fn([u8; 4]) -> u32) -> Option<(char, usize)> {
    let character = char::from_u32(unit(*bytes.first_chunk()?))?;
    Some((character, 4))
}

/// バイト列の文字コードを変換します。DxLibの`ConvertStringCharCodeFormat`に当たります。
///
/// U+0000で打ち切らず、`src`の全体を変換します。終端のヌル文字は付けません。BOMは1つの文字として変換します。
/// 変換元と変換先が同じ形式なら、読めることを確かめてからそのまま返します。
///
/// # Errors
///
/// `src`に`src_format`の文字として読めない部分があると[`CharCodeError::InvalidSequence`]を、
/// `dest_format`で表せない文字があると[`CharCodeError::Unmappable`]を返します。
/// 両方があるときは、先に現れるほうを返します。
///
/// ```
/// # use dxrust_core::{CharCodeFormat, convert_string_char_code_format};
/// let utf16 = convert_string_char_code_format(
///     CharCodeFormat::ShiftJis,
///     &[0x8a, 0xbf, 0x8e, 0x9a],
///     CharCodeFormat::Utf16Le,
/// )?;
/// assert_eq!(utf16, [0x22, 0x6f, 0x57, 0x5b]); // 漢字
/// # Ok::<(), dxrust_core::CharCodeError>(())
/// ```
pub fn convert_string_char_code_format(
    src_format: CharCodeFormat,
    src: &[u8],
    dest_format: CharCodeFormat,
) -> Result<Vec<u8>, CharCodeError> {
    if src_format == dest_format {
        // 1つの文字に複数の符号がある形式でも、元の符号を保つ。
        src_format.for_each_char(src, |_, _| Ok(()))?;
        return Ok(src.to_vec());
    }
    let mut dest = Vec::with_capacity(src.len());
    src_format.for_each_char(src, |offset, character| {
        dest_format.push_char(offset, character, &mut dest)
    })?;
    Ok(dest)
}

#[cfg(test)]
mod tests;
