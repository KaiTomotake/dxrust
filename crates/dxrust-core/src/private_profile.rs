//! iniファイルの解析です。

use crate::{CharCodeError, CharCodeFormat};

/// 読み込んだiniファイルです。
///
/// DxLibの`GetPrivateProfileStringDx`や`GetPrivateProfileIntDxForMem`などに当たります。
///
/// 書式はDxLibと同じです。
///
/// - `[セクション]`の行の後に、`キー=値`の行を書きます。
/// - `;`で始まる行はコメントです。値の後ろに書いた`;`は、値の一部になります。
/// - 行の先頭と、`=`の前後にある空白とタブは無視します。値の末尾の空白は残します。
/// - セクションとキーの名前は、大文字と小文字を区別します。空白、タブ、`]`は含められず、そこで終わります。
///   キーの名前には`=`も含められません。
/// - 同じ名前のセクションやキーが複数あれば、最初のものを使います。
///
/// ```
/// # use dxrust_core::{CharCodeFormat, PrivateProfile};
/// let ini = "[player]\nname = アリス\nlevel = 12\n";
/// let profile = PrivateProfile::from_bytes(ini.as_bytes(), CharCodeFormat::Utf8)?;
/// assert_eq!(profile.string("player", "name"), Some("アリス"));
/// assert_eq!(profile.int("player", "level"), Some(12));
/// assert_eq!(profile.int("player", "score").unwrap_or(0), 0);
/// # Ok::<(), dxrust_core::CharCodeError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivateProfile {
    sections: Vec<Section>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Section {
    /// 名前。`[`だけの行では`None`。
    name: Option<String>,
    entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    key: String,
    /// 値。キーの直後に`=`がなければ`None`。
    value: Option<String>,
}

impl PrivateProfile {
    /// メモリにあるiniファイルを読み込みます。
    /// `GetPrivateProfileStringDxForMem`と`GetPrivateProfileIntDxForMem`に当たります。
    ///
    /// UTF-8かUTF-16のBOMがあれば、`format`より優先します。
    /// UTF-32のBOMは、`format`に同じ形式を指定したときだけ認識します。
    ///
    /// # Errors
    ///
    /// 文字コードとして読めない部分があると、[`CharCodeError::InvalidSequence`]を返します。
    pub fn from_bytes(bytes: &[u8], format: CharCodeFormat) -> Result<Self, CharCodeError> {
        let (format, bom) = detect_format(bytes, format);
        let text = format.decode(&bytes[bom..]).map_err(|error| match error {
            CharCodeError::InvalidSequence { format, offset } => CharCodeError::InvalidSequence {
                format,
                offset: offset + bom,
            },
            other => other,
        })?;
        Ok(Self::parse(&text))
    }

    /// キーの値を返します。セクションかキーがないときと、キーの後に`=`がないときは`None`です。
    ///
    /// 値が空のときは、空の文字列を返します。
    pub fn string(&self, app_name: &str, key_name: &str) -> Option<&str> {
        let entry = self
            .section(app_name)?
            .entries
            .iter()
            .find(|entry| entry.key == key_name)?;
        entry.value.as_deref()
    }

    /// キーの値を10進数の整数として返します。
    ///
    /// 数字の後に続く文字は無視します。`i32`の範囲を超える値は、最も近い`i32`の値にします。
    /// [`PrivateProfile::string`]が`None`になるときと、値が数字で始まらないときは`None`です。
    pub fn int(&self, app_name: &str, key_name: &str) -> Option<i32> {
        leading_int(self.string(app_name, key_name)?)
    }

    /// セクションの名前を、書かれた順に返します。
    ///
    /// `AppName`に`NULL`を渡した`GetPrivateProfileStringDx`に当たります。
    pub fn app_names(&self) -> impl Iterator<Item = &str> {
        self.sections
            .iter()
            .filter_map(|section| section.name.as_deref())
            .filter(|name| !name.is_empty())
    }

    /// セクションにあるキーの名前を、書かれた順に返します。`=`のない行は含めません。
    ///
    /// `KeyName`に`NULL`を渡した`GetPrivateProfileStringDx`に当たります。
    /// セクションがなければ、何も返しません。
    pub fn key_names(&self, app_name: &str) -> impl Iterator<Item = &str> {
        self.section(app_name)
            .into_iter()
            .flat_map(|section| &section.entries)
            .filter(|entry| entry.value.is_some() && !entry.key.is_empty())
            .map(|entry| entry.key.as_str())
    }

    fn section(&self, name: &str) -> Option<&Section> {
        self.sections
            .iter()
            .find(|section| section.name.as_deref() == Some(name))
    }

    fn parse(text: &str) -> Self {
        let mut sections: Vec<Section> = Vec::new();
        for line in text.split('\n') {
            let line = line.trim_start_matches(is_blank);
            if line.is_empty() || line.starts_with(';') {
                continue;
            }
            if let Some(rest) = line.strip_prefix('[') {
                let rest = rest.trim_start_matches(is_blank);
                sections.push(Section {
                    name: (!rest.is_empty()).then(|| split_name(rest, false).0.to_owned()),
                    entries: Vec::new(),
                });
            } else if let Some(section) = sections.last_mut() {
                let (key, rest) = split_name(line, true);
                let value = rest.trim_start_matches(is_blank).strip_prefix('=');
                section.entries.push(Entry {
                    key: key.to_owned(),
                    value: value.map(|value| {
                        let value = value.trim_start_matches(is_blank);
                        value.split('\r').next().unwrap_or_default().to_owned()
                    }),
                });
            }
        }
        Self { sections }
    }
}

/// BOMから文字コードを決め、BOMの長さとともに返す。
fn detect_format(bytes: &[u8], format: CharCodeFormat) -> (CharCodeFormat, usize) {
    use CharCodeFormat::{Utf8, Utf16Be, Utf16Le, Utf32Be, Utf32Le};

    match (format, bytes) {
        // UTF-32LEのBOMは、UTF-16LEのBOMで始まる。UTF-32と指定されたときだけ区別する。
        (Utf32Le, [0xff, 0xfe, 0, 0, ..]) | (Utf32Be, [0, 0, 0xfe, 0xff, ..]) => (format, 4),
        (_, [0xef, 0xbb, 0xbf, ..]) => (Utf8, 3),
        (_, [0xff, 0xfe, ..]) => (Utf16Le, 2),
        (_, [0xfe, 0xff, ..]) => (Utf16Be, 2),
        _ => (format, 0),
    }
}

/// 原典が読み飛ばす文字。改行(LF)は、行に分けるときに取り除いている。
fn is_blank(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\r')
}

/// 先頭の名前と、残りに分ける。
fn split_name(text: &str, equal_end: bool) -> (&str, &str) {
    let end = text
        .find(|c| is_blank(c) || c == ']' || (equal_end && c == '='))
        .unwrap_or(text.len());
    text.split_at(end)
}

/// 先頭の整数を、`i32`の範囲に収めて返す。
fn leading_int(text: &str) -> Option<i32> {
    let text = text.trim_start_matches([' ', '\t', '\r', '\n', '\x0b', '\x0c']);
    let (negative, digits) = match text.as_bytes() {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        rest => (false, rest),
    };
    let mut total: Option<i32> = None;
    for digit in digits.iter().take_while(|byte| byte.is_ascii_digit()) {
        let digit = i32::from(digit - b'0');
        // 負の数の方が範囲が広いため、符号を付けて足していく。
        let digit = if negative { -digit } else { digit };
        total = Some(total.unwrap_or(0).saturating_mul(10).saturating_add(digit));
    }
    total
}

#[cfg(test)]
mod tests;
