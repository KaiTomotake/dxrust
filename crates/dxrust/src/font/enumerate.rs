//! 使えるフォントの列挙。

use windows::Win32::{
    Foundation::LPARAM,
    Graphics::Gdi::{
        DEFAULT_CHARSET,
        ENUMLOGFONTEXW,
        EnumFontFamiliesExW,
        FONT_CHARSET,
        LOGFONTW,
        TEXTMETRICW,
        TRUETYPE_FONTTYPE,
    },
};

use super::{CharSet, gdi::MemoryDc};
use crate::Error;

/// フォントの名前の、終わりのヌル文字を含む長さの上限。
pub(super) const FACE_NAME_LEN: usize = 32;

/// GDIに渡せる形にした、フォントの名前。長すぎるか、ヌル文字を含むなら`None`。
pub(super) fn to_face_name(name: &str) -> Option<[u16; FACE_NAME_LEN]> {
    let mut face_name = [0; FACE_NAME_LEN];
    // 最後の1つは、ヌル文字のために残す。
    let (dest, _) = face_name.split_at_mut(FACE_NAME_LEN - 1);
    let mut dest = dest.iter_mut();
    for unit in name.encode_utf16() {
        if unit == 0 {
            return None;
        }
        *dest.next()? = unit;
    }
    Some(face_name)
}

/// ヌル文字の前までを、文字列にする。
pub(super) fn from_face_name(name: &[u16]) -> String {
    let len = name.iter().position(|unit| *unit == 0);
    String::from_utf16_lossy(&name[..len.unwrap_or(name.len())])
}

struct Search {
    true_type_only: bool,
    names: Vec<String>,
}

/// 見つかったフォントの名前を、`lparam`が指す`Search`に加える。続けるため、常に1を返す。
unsafe extern "system" fn add_font(
    font: *const LOGFONTW,
    _: *const TEXTMETRICW,
    font_type: u32,
    lparam: LPARAM,
) -> i32 {
    // SAFETY: `EnumFontFamiliesExW`は、`ENUMLOGFONTEXW`から始まる有効な構造体を渡す。
    // `lparam`は、`search`が渡した`Search`への、ほかに使われていない参照である。
    let (font, search) = unsafe {
        (
            &*font.cast::<ENUMLOGFONTEXW>(),
            &mut *(lparam.0 as *mut Search),
        )
    };
    if search.true_type_only && font_type & TRUETYPE_FONTTYPE == 0 {
        return 1;
    }
    let name = from_face_name(&font.elfFullName);
    // `@`で始まるものは、同じフォントの縦書き用である。
    if !name.starts_with('@') && !search.names.contains(&name) {
        search.names.push(name);
    }
    1
}

fn search(
    name: Option<&str>,
    char_set: FONT_CHARSET,
    true_type_only: bool,
) -> Result<Vec<String>, Error> {
    let mut font = LOGFONTW {
        lfCharSet: char_set,
        ..Default::default()
    };
    if let Some(name) = name {
        match to_face_name(name) {
            Some(face_name) if !name.is_empty() => font.lfFaceName = face_name,
            // この名前のフォントはない。空の名前は、GDIではすべてのフォントを表す。
            _ => return Ok(Vec::new()),
        }
    }
    let dc = MemoryDc::new()?;
    let mut search = Search {
        true_type_only,
        names: Vec::new(),
    };
    // SAFETY: `font`は有効な構造体で、`search`は、`add_font`だけが、呼び出しの間に限って使う。
    unsafe {
        EnumFontFamiliesExW(
            dc.handle(),
            &font,
            Some(add_font),
            LPARAM(std::ptr::from_mut(&mut search) as isize),
            0,
        );
    }
    Ok(search.names)
}

/// 使えるフォントの名前を返します。`EnumFontName`に当たります。
///
/// `japanese_only`が`true`なら、日本語の文字セットを持つTrueTypeフォントだけを返します。
/// 縦書き用の、名前が`@`で始まるものは返しません。
///
/// ```no_run
/// # fn example() -> Result<(), dxrust::Error> {
/// for name in dxrust::enum_font_name(true)? {
///     println!("{name}");
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// OSの資源が足りないとき、[`Error::Font`]を返します。
pub fn enum_font_name(japanese_only: bool) -> Result<Vec<String>, Error> {
    let char_set = if japanese_only {
        CharSet::ShiftJis.to_gdi()
    } else {
        DEFAULT_CHARSET
    };
    search(None, char_set, japanese_only)
}

/// 名前か文字セットを指定して、使えるフォントの名前を返します。`EnumFontNameEx`と`EnumFontNameEx2`に当たります。
///
/// `name`を指定すると、その名前のフォントの、太字や斜体などの名前を返します。なければ、空の値を返します。
/// 太さや斜体を含む名前は、[`FontOptions::name`](crate::FontOptions::name)に渡せる長さを超えることがあります。
/// `char_set`を指定すると、その文字セットを持つフォントだけを返します。
/// 縦書き用の、名前が`@`で始まるものは返しません。
///
/// # Errors
///
/// [`enum_font_name`]と同じです。
#[doc(alias = "EnumFontNameEx2")]
pub fn enum_font_name_ex(
    name: Option<&str>,
    char_set: Option<CharSet>,
) -> Result<Vec<String>, Error> {
    search(name, char_set.unwrap_or_default().to_gdi(), false)
}

/// 指定した名前のフォントがあるかを返します。`CheckFontName`に当たります。
///
/// `char_set`を指定すると、その文字セットを持つフォントだけを調べます。
/// 日本語のフォントは、`MS Gothic`と`ＭＳ ゴシック`のように、どちらの言語の名前でも調べられます。
/// 縦書き用の、`@`で始まる名前には`false`を返します。
///
/// # Errors
///
/// [`enum_font_name`]と同じです。
pub fn check_font_name(name: &str, char_set: Option<CharSet>) -> Result<bool, Error> {
    Ok(!enum_font_name_ex(Some(name), char_set)?.is_empty())
}
