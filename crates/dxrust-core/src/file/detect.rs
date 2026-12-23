//! 文字コードの形式の判定。

use crate::{CharCodeError, CharCodeFormat};

const BOMS: [(CharCodeFormat, &[u8]); 5] = [
    // UTF-32LEのBOMはUTF-16LEのBOMで始まるため、先に調べる。
    (CharCodeFormat::Utf32Le, b"\xff\xfe\0\0"),
    (CharCodeFormat::Utf32Be, b"\0\0\xfe\xff"),
    (CharCodeFormat::Utf16Le, b"\xff\xfe"),
    (CharCodeFormat::Utf16Be, b"\xfe\xff"),
    (CharCodeFormat::Utf8, b"\xef\xbb\xbf"),
];

/// `head`が`format`のBOMで始まるときに、その長さを返す。始まらなければ0。
pub(super) fn bom_length(format: CharCodeFormat, head: &[u8]) -> usize {
    BOMS.iter()
        .find(|(bom_format, bom)| *bom_format == format && head.starts_with(bom))
        .map_or(0, |(_, bom)| bom.len())
}

/// `head`の先頭のBOMが表す形式を返す。
pub(super) fn from_bom(head: &[u8]) -> Option<CharCodeFormat> {
    BOMS.iter()
        .find(|(_, bom)| head.starts_with(bom))
        .map(|(format, _)| *format)
}

/// 全体を文字として読める形式を返す。
///
/// `is_complete`が`false`なら、`sample`は長いデータの先頭で、最後の文字が途中で切れていてもよい。
///
/// 原典はUTF-32とUTF-16を最初に試すため、ASCIIの文章も漢字の並びとみなすことがある。ここでは、
/// NULのバイトがあるときだけUTF-32とUTF-16を試す。次に、偶然に一致することがほとんどないUTF-8を試す。
/// 残りは原典と同じ順に試す。
pub(super) fn from_content(sample: &[u8], is_complete: bool) -> Option<CharCodeFormat> {
    use CharCodeFormat::*;

    if sample.contains(&0) {
        // 半角文字や改行は、上位のバイトが0になる。
        let zeros = |parity| {
            let bytes = sample.iter().skip(parity).step_by(2);
            bytes.filter(|&&byte| byte == 0).count()
        };
        let utf16 = if zeros(0) > zeros(1) {
            [Utf16Be, Utf16Le]
        } else {
            [Utf16Le, Utf16Be]
        };
        let found = [Utf32Le, Utf32Be]
            .into_iter()
            .chain(utf16)
            .find(|&format| matches(format, sample, is_complete));
        if found.is_some() {
            return found;
        }
    }
    [Utf8, ShiftJis, Gb2312, Uhc, Big5]
        .into_iter()
        .find(|&format| matches(format, sample, is_complete))
}

fn matches(format: CharCodeFormat, sample: &[u8], is_complete: bool) -> bool {
    let result = format.for_each_char(sample, |offset, character| {
        let is_unlikely = match format {
            // UTF-16の2文字が、割り当てのない面の1文字に見えることがある。
            CharCodeFormat::Utf32Le | CharCodeFormat::Utf32Be => {
                ('\u{40000}'..'\u{e0000}').contains(&character)
            }
            // ほかの形式の文字が、外字に見えることがある。
            CharCodeFormat::Gb2312 | CharCodeFormat::Uhc | CharCodeFormat::Big5 => {
                ('\u{e000}'..'\u{f900}').contains(&character)
            }
            _ => false,
        };
        if is_unlikely {
            return Err(CharCodeError::InvalidSequence { format, offset });
        }
        Ok(())
    });
    match result {
        Ok(()) => true,
        // 1文字は最長で4バイト。
        Err(CharCodeError::InvalidSequence { offset, .. }) => {
            !is_complete && sample.len() - offset < 4
        }
        Err(_) => false,
    }
}
