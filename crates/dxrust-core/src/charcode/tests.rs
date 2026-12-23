use super::{CharCodeFormat::*, *};

const ALL: [CharCodeFormat; 12] = [
    ShiftJis,
    Gb2312,
    Uhc,
    Big5,
    Utf16Le,
    Utf16Be,
    Windows1252,
    Iso8859_15,
    Utf8,
    Ascii,
    Utf32Le,
    Utf32Be,
];

/// 期待するバイト列は、各文字コードの仕様で決まる値。
const SAMPLES: &[(CharCodeFormat, &str, &[u8])] = &[
    (
        ShiftJis,
        "A\\~表ソあｱ漢字",
        &[
            0x41, 0x5c, 0x7e, 0x95, 0x5c, 0x83, 0x5c, 0x82, 0xa0, 0xb1, 0x8a, 0xbf, 0x8e, 0x9a,
        ],
    ),
    // JISとMicrosoftで対応先が違う文字は、Microsoftの対応に従う。
    (
        ShiftJis,
        "～∥－￠￡￢―",
        &[
            0x81, 0x60, 0x81, 0x61, 0x81, 0x7c, 0x81, 0x91, 0x81, 0x92, 0x81, 0xca, 0x81, 0x5c,
        ],
    ),
    // NECの特殊文字とIBMの拡張文字。
    (ShiftJis, "①ⅰ髙", &[0x87, 0x40, 0xfa, 0x40, 0xfb, 0xfc]),
    (
        ShiftJis,
        "\u{e000}\u{e03f}\u{e757}",
        &[0xf0, 0x40, 0xf0, 0x80, 0xf9, 0xfc],
    ),
    // 丂は、GB2312にないGBKの文字。
    (
        Gb2312,
        "A中文€丂",
        &[0x41, 0xd6, 0xd0, 0xce, 0xc4, 0x80, 0x81, 0x40],
    ),
    (
        Gb2312,
        "\u{e000}\u{e4c5}\u{e4c6}\u{e76c}\u{e864}",
        &[0xaa, 0xa1, 0xfe, 0xfe, 0xa1, 0x40, 0xa2, 0xe3, 0xfe, 0xa0],
    ),
    // 갂は、EUC-KRにない拡張完成型の文字。
    (Uhc, "A한글갂", &[0x41, 0xc7, 0xd1, 0xb1, 0xdb, 0x81, 0x41]),
    (
        Uhc,
        "\u{80}\u{e000}\u{e05e}\u{e0bb}",
        &[0x80, 0xc9, 0xa1, 0xfe, 0xa1, 0xfe, 0xfe],
    ),
    (
        Big5,
        "A中文功€",
        &[0x41, 0xa4, 0xa4, 0xa4, 0xe5, 0xa5, 0x5c, 0xa3, 0xe1],
    ),
    (
        Big5,
        "\u{80}▓\u{e000}\u{e311}\u{eeb8}\u{f6b1}\u{f848}",
        &[
            0x80, 0xf9, 0xfe, 0xfa, 0x40, 0x8e, 0x40, 0x81, 0x40, 0xc6, 0xa1, 0xc8, 0xfe,
        ],
    ),
    (Windows1252, "é€Ÿ\u{81}ÿ", &[0xe9, 0x80, 0x9f, 0x81, 0xff]),
    (
        Iso8859_15,
        "é€ŠšŽžŒœŸ",
        &[0xe9, 0xa4, 0xa6, 0xa8, 0xb4, 0xb8, 0xbc, 0xbd, 0xbe],
    ),
    (Iso8859_15, "\u{80}\u{9f}", &[0x80, 0x9f]),
    (Ascii, "\u{1} ~\u{7f}", &[0x01, 0x20, 0x7e, 0x7f]),
    (
        Utf8,
        "\u{7f}\u{80}\u{7ff}\u{800}\u{ffff}\u{10000}\u{10ffff}",
        &[
            0x7f, 0xc2, 0x80, 0xdf, 0xbf, 0xe0, 0xa0, 0x80, 0xef, 0xbf, 0xbf, 0xf0, 0x90, 0x80,
            0x80, 0xf4, 0x8f, 0xbf, 0xbf,
        ],
    ),
    (
        Utf16Le,
        "\u{feff}Aあ\u{d7ff}\u{e000}😀\u{10ffff}",
        &[
            0xff, 0xfe, 0x41, 0x00, 0x42, 0x30, 0xff, 0xd7, 0x00, 0xe0, 0x3d, 0xd8, 0x00, 0xde,
            0xff, 0xdb, 0xff, 0xdf,
        ],
    ),
    (
        Utf16Be,
        "\u{feff}Aあ\u{d7ff}\u{e000}😀\u{10ffff}",
        &[
            0xfe, 0xff, 0x00, 0x41, 0x30, 0x42, 0xd7, 0xff, 0xe0, 0x00, 0xd8, 0x3d, 0xde, 0x00,
            0xdb, 0xff, 0xdf, 0xff,
        ],
    ),
    (
        Utf32Le,
        "Aあ😀\u{10ffff}",
        &[
            0x41, 0, 0, 0, 0x42, 0x30, 0, 0, 0x00, 0xf6, 0x01, 0, 0xff, 0xff, 0x10, 0,
        ],
    ),
    (
        Utf32Be,
        "Aあ😀\u{10ffff}",
        &[
            0, 0, 0, 0x41, 0, 0, 0x30, 0x42, 0, 0x01, 0xf6, 0x00, 0, 0x10, 0xff, 0xff,
        ],
    ),
];

#[test]
fn 仕様どおりのバイト列に変換する() {
    for &(format, text, bytes) in SAMPLES {
        assert_eq!(format.encode(text).as_deref(), Ok(bytes), "{format:?}");
        assert_eq!(format.decode(bytes).as_deref(), Ok(text), "{format:?}");
    }
}

#[test]
fn 全形式の組み合わせを変換する() {
    // どの組み合わせも、表せる文字だけの文字列を使う。
    let latin = |format| match format {
        Utf16Le => b"A\0\0\0z\0".to_vec(),
        Utf16Be => b"\0A\0\0\0z".to_vec(),
        Utf32Le => b"A\0\0\0\0\0\0\0z\0\0\0".to_vec(),
        Utf32Be => b"\0\0\0A\0\0\0\0\0\0\0z".to_vec(),
        _ => b"A\0z".to_vec(),
    };
    // 日中韓のどの文字コードにもある「中」と、欧文にもある「§」。
    let kanji = |format| -> Option<&[u8]> {
        Some(match format {
            ShiftJis => &[0x81, 0x98, 0x92, 0x86],
            Gb2312 => &[0xa1, 0xec, 0xd6, 0xd0],
            Uhc => &[0xa1, 0xd7, 0xf1, 0xe9],
            Big5 => &[0xa1, 0xb1, 0xa4, 0xa4],
            Utf16Le => &[0xa7, 0x00, 0x2d, 0x4e],
            Utf16Be => &[0x00, 0xa7, 0x4e, 0x2d],
            Utf8 => &[0xc2, 0xa7, 0xe4, 0xb8, 0xad],
            Utf32Le => &[0xa7, 0, 0, 0, 0x2d, 0x4e, 0, 0],
            Utf32Be => &[0, 0, 0, 0xa7, 0, 0, 0x4e, 0x2d],
            Windows1252 | Iso8859_15 | Ascii => return None,
        })
    };
    for src in ALL {
        for dest in ALL {
            assert_eq!(
                convert_string_char_code_format(src, &latin(src), dest),
                Ok(latin(dest)),
                "{src:?} -> {dest:?}"
            );
            if let (Some(from), Some(to)) = (kanji(src), kanji(dest)) {
                assert_eq!(
                    convert_string_char_code_format(src, from, dest).as_deref(),
                    Ok(to),
                    "{src:?} -> {dest:?}"
                );
            }
        }
        assert_eq!(src.decode(&[]).as_deref(), Ok(""));
        assert_eq!(src.encode(""), Ok(vec![]));
    }
}

#[test]
fn 読めないバイト列の位置を返す() {
    let cases: &[(CharCodeFormat, &[u8], usize)] = &[
        // 途中で切れた文字。
        (ShiftJis, &[0x41, 0x82], 1),
        (Gb2312, &[0xd6], 0),
        (Uhc, &[0x41, 0xc7], 1),
        (Big5, &[0xa4, 0xa4, 0xa4], 2),
        (Utf8, &[0x41, 0xe3, 0x81], 1),
        (Utf8, &[0xf0, 0x9f, 0x98], 0),
        (Utf16Le, &[0x41, 0x00, 0x42], 2),
        (Utf16Be, &[0x00, 0x41, 0xd8, 0x3d], 2),
        (Utf32Le, &[0x41, 0, 0, 0, 0x42, 0, 0], 4),
        (Utf32Be, &[0, 0, 0], 0),
        // 割り当てのない符号。
        (ShiftJis, &[0x82, 0xa0, 0x82, 0x40], 2),
        (ShiftJis, &[0x81, 0xad], 0),
        (ShiftJis, &[0x41, 0xa0], 1),
        (ShiftJis, &[0xfd, 0x40], 0),
        (Gb2312, &[0xff], 0),
        (Uhc, &[0xff, 0xa1], 0),
        (Big5, &[0xa3, 0xc0], 0),
        // GB18030の4バイトの文字は、GB2312の範囲にない。
        (Gb2312, &[0x41, 0x81, 0x30, 0x81, 0x30], 1),
        (Ascii, &[0x7f, 0x80], 1),
        (Ascii, &[0xff], 0),
        // 冗長な表現、サロゲート、範囲外、5バイトと6バイトの表現、続きだけのバイト。
        (Utf8, &[0xc0, 0x80], 0),
        (Utf8, &[0xc1, 0xbf], 0),
        (Utf8, &[0xe0, 0x9f, 0xbf], 0),
        (Utf8, &[0xf0, 0x8f, 0xbf, 0xbf], 0),
        (Utf8, &[0xed, 0xa0, 0x80], 0),
        (Utf8, &[0xf4, 0x90, 0x80, 0x80], 0),
        (Utf8, &[0xf8, 0x88, 0x80, 0x80, 0x80], 0),
        (Utf8, &[0xfc, 0x84, 0x80, 0x80, 0x80, 0x80], 0),
        (Utf8, &[0xe3, 0x81, 0x82, 0x80], 3),
        (Utf8, &[0xe3, 0x81, 0x41], 0),
        // 対になっていないサロゲート。
        (Utf16Le, &[0x3d, 0xd8, 0x41, 0x00], 0),
        (Utf16Le, &[0x41, 0x00, 0x00, 0xde], 2),
        (Utf16Be, &[0xde, 0x00, 0xd8, 0x3d], 0),
        (Utf32Le, &[0x00, 0xd8, 0, 0], 0),
        (Utf32Le, &[0x41, 0, 0, 0, 0, 0, 0x11, 0], 4),
        (Utf32Le, &[0x41, 0, 0x20, 0], 0),
        (Utf32Le, &[0x41, 0, 0, 1], 0),
        (Utf32Be, &[0, 0, 0xdf, 0xff], 0),
        (Utf32Be, &[0xff, 0xff, 0xff, 0xff], 0),
    ];
    for &(format, bytes, offset) in cases {
        let error = CharCodeError::InvalidSequence { format, offset };
        assert_eq!(format.decode(bytes), Err(error.clone()), "{bytes:x?}");
        for dest in [format, ShiftJis, Utf8, Utf16Be, Utf32Le] {
            assert_eq!(
                convert_string_char_code_format(format, bytes, dest),
                Err(error.clone()),
                "{bytes:x?} -> {dest:?}"
            );
        }
    }
}

#[test]
fn 表せない文字と位置を返す() {
    let cases = [
        // コードページ932は、円記号、オーバーライン、マイナス記号を持たない。
        (ShiftJis, "あ¥", '¥', 3),
        (ShiftJis, "\u{203e}", '\u{203e}', 0),
        (ShiftJis, "A\u{2212}", '\u{2212}', 1),
        (ShiftJis, "한", '한', 0),
        (ShiftJis, "あ😀", '😀', 3),
        (ShiftJis, "\u{e758}", '\u{e758}', 0),
        (Gb2312, "\u{1f9}", '\u{1f9}', 0),
        (Uhc, "\u{e0bc}", '\u{e0bc}', 0),
        // 香港の拡張文字は、コードページ950にない。
        (Big5, "中\u{2400}", '\u{2400}', 3),
        (Big5, "Ёа", 'Ё', 0),
        (Windows1252, "aあ", 'あ', 1),
        (Iso8859_15, "¤", '¤', 0),
        (Iso8859_15, "–", '–', 0),
        (Ascii, "a\u{80}", '\u{80}', 1),
        // 下位の16ビットだけを見ると、「A」と区別できない文字。
        (Ascii, "\u{10041}", '\u{10041}', 0),
        (ShiftJis, "\u{10041}", '\u{10041}', 0),
    ];
    for (format, text, character, offset) in cases {
        assert_eq!(
            format.encode(text),
            Err(CharCodeError::Unmappable {
                format,
                character,
                offset
            }),
            "{text:?}"
        );
    }
}

#[test]
fn 変換のエラーは変換元の位置を返す() {
    // 「あ」はShift_JISで2バイト、UTF-8で3バイト、UTF-16で2バイト。
    assert_eq!(
        convert_string_char_code_format(ShiftJis, &[0x41, 0x82, 0xa0, 0xb1], Ascii),
        Err(CharCodeError::Unmappable {
            format: Ascii,
            character: 'あ',
            offset: 1
        })
    );
    assert_eq!(
        convert_string_char_code_format(Utf16Le, &[0x2d, 0x4e, 0x3d, 0xd8, 0x00, 0xde], Big5),
        Err(CharCodeError::Unmappable {
            format: Big5,
            character: '😀',
            offset: 2
        })
    );
    // 変換先では4バイト目に当たる位置でも、変換元の6バイト目として返す。
    assert_eq!(
        convert_string_char_code_format(Utf8, "あ中😀".as_bytes(), ShiftJis),
        Err(CharCodeError::Unmappable {
            format: ShiftJis,
            character: '😀',
            offset: 6
        })
    );
    // 表せない文字と読めないバイト列の両方があるときは、先にあるほうを返す。
    assert_eq!(
        convert_string_char_code_format(ShiftJis, &[0x82, 0xa0, 0x82], Ascii),
        Err(CharCodeError::Unmappable {
            format: Ascii,
            character: 'あ',
            offset: 0
        })
    );
    assert_eq!(
        convert_string_char_code_format(ShiftJis, &[0xa0, 0x82, 0xa0], Ascii),
        Err(CharCodeError::InvalidSequence {
            format: ShiftJis,
            offset: 0
        })
    );
}

#[test]
fn 先頭のbomを1つの文字として変換する() {
    assert_eq!(
        convert_string_char_code_format(Utf8, &[0xef, 0xbb, 0xbf, 0x41], Utf16Le).as_deref(),
        Ok(&[0xff, 0xfe, 0x41, 0x00][..])
    );
    assert_eq!(Utf8.decode(&[0xef, 0xbb, 0xbf]).as_deref(), Ok("\u{feff}"));
}

#[test]
fn bomと外字とサロゲートを含む文字列を相互に変換する() {
    // U+FEFF、U+1F600、U+E000、U+FEFF。
    let samples: [(CharCodeFormat, &[u8]); 3] = [
        (
            Utf8,
            &[
                0xef, 0xbb, 0xbf, 0xf0, 0x9f, 0x98, 0x80, 0xee, 0x80, 0x80, 0xef, 0xbb, 0xbf,
            ],
        ),
        (
            Utf16Le,
            &[0xff, 0xfe, 0x3d, 0xd8, 0x00, 0xde, 0x00, 0xe0, 0xff, 0xfe],
        ),
        (
            Utf16Be,
            &[0xfe, 0xff, 0xd8, 0x3d, 0xde, 0x00, 0xe0, 0x00, 0xfe, 0xff],
        ),
    ];
    for (src_format, src) in samples {
        for (dest_format, dest) in samples {
            assert_eq!(
                convert_string_char_code_format(src_format, src, dest_format).as_deref(),
                Ok(dest),
                "{src_format:?} -> {dest_format:?}"
            );
        }
    }
}

#[test]
fn 欧文どうしで符号の異なる文字を変換する() {
    assert_eq!(
        convert_string_char_code_format(Windows1252, &[0x80, 0x8a], Iso8859_15).as_deref(),
        Ok(&[0xa4, 0xa6][..])
    );
    assert_eq!(
        convert_string_char_code_format(Iso8859_15, &[0xa4, 0xa6], Windows1252).as_deref(),
        Ok(&[0x80, 0x8a][..])
    );
}

#[test]
fn 同じ形式への変換は元の符号を保つ() {
    // どちらも「≒」と「纊」の、選ばれないほうの符号。
    let bytes = [0x87, 0x90, 0xed, 0x40];
    assert_eq!(
        convert_string_char_code_format(ShiftJis, &bytes, ShiftJis).as_deref(),
        Ok(&bytes[..])
    );
    assert_eq!(
        ShiftJis.encode("≒纊").as_deref(),
        Ok(&[0x81, 0xe0, 0xfa, 0x5c][..])
    );
}

/// 1バイトか2バイトの符号を、1文字として読む。
fn decode_code(format: CharCodeFormat, code: u16) -> Option<char> {
    let bytes = code.to_be_bytes();
    let text = format
        .decode(&bytes[usize::from(code < 0x100)..])
        .ok()
        .filter(|text| text.chars().count() == 1)?;
    text.chars().next()
}

fn crc32(bytes: impl Iterator<Item = u8>) -> u32 {
    !bytes.fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

#[test]
fn 全符号の対応が原典の変換表と一致する() {
    // 原典の`DxCharCodeTable.cpp`を展開した、65536個の16ビット値(リトルエンディアン)のCRC-32。
    // 対応のない符号は0。ISO/IEC 8859-15だけは、0x80から0x9Fを規格どおりの制御文字に直した値。
    for (format, expected) in [
        (ShiftJis, 0x9ff6_efe8),
        (Gb2312, 0x5feb_1cce),
        (Uhc, 0xa5d1_1b2e),
        (Big5, 0xc6da_7d70),
        (Windows1252, 0x7366_8440),
        (Iso8859_15, 0xdadd_1f8e),
    ] {
        let units = (0..=u16::MAX).flat_map(|code| {
            let character = decode_code(format, code).unwrap_or('\0');
            u16::try_from(u32::from(character)).unwrap().to_le_bytes()
        });
        assert_eq!(crc32(units), expected, "{format:?}");
    }
    assert_eq!(crc32(b"123456789".iter().copied()), 0xcbf4_3926);
}

/// 1つの文字に複数の符号があるとき、Windowsが選ぶ順。小さいほど優先する。
fn priority(format: CharCodeFormat, code: u16) -> u8 {
    match (format, code >> 8) {
        // JIS X 0208、NECの特殊文字、IBMの拡張文字、NECが選んだIBMの拡張文字の順。
        (ShiftJis, 0x87) => 1,
        (ShiftJis, 0xfa..=0xfc) => 2,
        (ShiftJis, 0xed..=0xee) => 3,
        // 罫線の一部は後ろの拡張領域、数字の「十」と「卅」は漢字の領域を選ぶ。
        (Big5, 0xf9) => u8::from(!matches!(code, 0xf9e9..=0xf9eb | 0xf9f9)),
        (Big5, 0xa2) => u8::from(matches!(code, 0xa2a4..=0xa2a7 | 0xa2cc | 0xa2ce)),
        _ => 0,
    }
}

#[test]
fn 全文字を優先順位どおりの符号に変換する() {
    for format in [ShiftJis, Gb2312, Uhc, Big5, Windows1252, Iso8859_15] {
        let mut expected = vec![None::<u16>; 0x10000];
        for code in 0..=u16::MAX {
            let Some(character) = decode_code(format, code) else {
                continue;
            };
            let slot = &mut expected[character as usize];
            if slot.is_none_or(|old| priority(format, code) < priority(format, old)) {
                *slot = Some(code);
            }
        }
        for character in '\0'..='\u{ffff}' {
            let bytes = expected[character as usize].map(|code| match code.to_be_bytes() {
                [0, single] => vec![single],
                double => double.to_vec(),
            });
            assert_eq!(
                format.encode(character.encode_utf8(&mut [0; 4])).ok(),
                bytes,
                "{format:?} {character:?}"
            );
        }
    }
}

#[test]
fn エラーの内容を表示する() {
    let error = CharCodeError::InvalidSequence {
        format: Utf8,
        offset: 3,
    };
    assert_eq!(
        crate::Error::from(error).to_string(),
        "3バイト目からのデータをUtf8の文字として読めません"
    );
    let error = CharCodeError::Unmappable {
        format: Ascii,
        character: 'あ',
        offset: 0,
    };
    assert_eq!(error.to_string(), "0バイト目の文字'あ'はAsciiで表せません");
}
