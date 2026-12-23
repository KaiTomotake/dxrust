//! 文字コードの変換を、Windowsの変換と全文字で比べます。
#![cfg(windows)]

use dxrust::{
    CharCodeError,
    CharCodeFormat::{self, *},
    CoreError,
    Error,
    convert_string_char_code_format,
    windows::{
        Win32::Globalization::{
            MB_ERR_INVALID_CHARS,
            MultiByteToWideChar,
            WC_NO_BEST_FIT_CHARS,
            WideCharToMultiByte,
        },
        core::{BOOL, PCSTR},
    },
};

const CODE_PAGES: [(CharCodeFormat, u32); 6] = [
    (ShiftJis, 932),
    (Gb2312, 936),
    (Uhc, 949),
    (Big5, 950),
    (Windows1252, 1252),
    (Iso8859_15, 28605),
];

/// Windowsで、1文字として読む。
fn decode_with_windows(code_page: u32, bytes: &[u8]) -> Option<char> {
    let mut units = [0; 8];
    // SAFETY: 渡すスライスは、呼び出しの間有効。
    let length =
        unsafe { MultiByteToWideChar(code_page, MB_ERR_INVALID_CHARS, bytes, Some(&mut units)) };
    (length == 1).then(|| char::from_u32(units[0].into()))?
}

/// Windowsで1文字を変換する。似た文字への置き換えは、表せないものとして扱う。
///
/// Windowsは、U+F8F0などの外字を、自身が文字として読めない1バイト(コードページ932の0xA0など)に変換する。
/// 原典は読める符号だけで対応表を作るため、これも表せないものとして扱う。
fn encode_with_windows(code_page: u32, character: char) -> Option<Vec<u8>> {
    let mut bytes = [0; 8];
    let mut replaced = BOOL(0);
    // SAFETY: 渡すスライスと`replaced`は、呼び出しの間有効。
    let length = unsafe {
        WideCharToMultiByte(
            code_page,
            WC_NO_BEST_FIT_CHARS,
            character.encode_utf16(&mut [0; 2]),
            Some(&mut bytes),
            PCSTR::null(),
            Some(&mut replaced),
        )
    };
    let length = usize::try_from(length).unwrap();
    (length > 0 && !replaced.as_bool())
        .then(|| bytes[..length].to_vec())
        .filter(|bytes| decode_with_windows(code_page, bytes).is_some())
}

#[test]
fn 全符号の読み方がwindowsと一致する() {
    let mut differences = vec![];
    for (format, code_page) in CODE_PAGES {
        for code in 0..=u16::MAX {
            let bytes = code.to_be_bytes();
            let bytes = &bytes[usize::from(code < 0x100)..];
            let actual = format
                .decode(bytes)
                .ok()
                .filter(|text| text.chars().count() == 1)
                .and_then(|text| text.chars().next());
            let expected = decode_with_windows(code_page, bytes);
            if actual != expected {
                differences.push((format, code, actual, expected));
            }
        }
    }
    assert!(
        differences.is_empty(),
        "{}件: {:x?}",
        differences.len(),
        &differences[..differences.len().min(100)]
    );
}

#[test]
fn 全文字の符号がwindowsと一致する() {
    let mut differences = vec![];
    for (format, code_page) in CODE_PAGES {
        for character in '\0'..='\u{ffff}' {
            let actual = format.encode(character.encode_utf8(&mut [0; 4])).ok();
            let expected = encode_with_windows(code_page, character);
            if actual != expected {
                differences.push((format, character, actual, expected));
            }
        }
    }
    assert!(
        differences.is_empty(),
        "{}件: {:x?}",
        differences.len(),
        &differences[..differences.len().min(100)]
    );
}

#[test]
fn 変換のエラーをdxrustのエラーにまとめる() {
    fn convert() -> Result<Vec<u8>, Error> {
        Ok(convert_string_char_code_format(Utf8, b"a\xff", ShiftJis)?)
    }
    assert_eq!(
        convert(),
        Err(Error::Core(CoreError::CharCode(
            CharCodeError::InvalidSequence {
                format: Utf8,
                offset: 1
            }
        )))
    );
}
