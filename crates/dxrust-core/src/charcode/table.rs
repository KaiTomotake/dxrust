//! 文字コードとUTF-16の対応表です。
//!
//! `encoding_rs`の表に、Windowsのコードページとの違いを補って作ります。
//! `encoding_rs`はWebの規格に従うため、外字領域と、Big5の拡張文字などがWindowsと異なります。

use std::{ops::RangeInclusive, sync::LazyLock};

use encoding_rs::Encoding;

use super::CharCodeFormat;

const CODE_COUNT: usize = 0x10000;

/// 値はどちらも、対応がなければ0です。U+0000は表を使わずに変換します。
pub(super) struct Table {
    /// 1バイトの文字はその値、2バイトの文字は最初のバイトを上位とする値から、UTF-16への対応。
    decode: Vec<u16>,
    /// UTF-16から、`decode`の添え字への対応。
    encode: Vec<u16>,
}

static SHIFT_JIS: LazyLock<Table> = LazyLock::new(|| {
    Table::new(encoding_rs::SHIFT_JIS, |codes| {
        fill(codes, 0xf0..=0xf9, (0x40..=0x7e).chain(0x80..=0xfc), 0xe000);
    })
});

static GB2312: LazyLock<Table> = LazyLock::new(|| {
    Table::new(encoding_rs::GBK, |codes| {
        // encoding_rsが、後の規格で決まった文字に対応させている箇所。コードページ936では外字のまま。
        fill(codes, 0xa1..=0xa7, (0x40..=0x7e).chain(0x80..=0xa0), 0xe4c6);
        fill(codes, 0xa2..=0xa2, 0xe3..=0xe3, 0xe76c);
        fill(codes, 0xa6..=0xa6, 0xd9..=0xdf, 0xe78d);
        fill(codes, 0xa6..=0xa6, 0xec..=0xed, 0xe794);
        fill(codes, 0xa6..=0xa6, 0xf3..=0xf3, 0xe796);
        fill(codes, 0xa8..=0xa8, 0xbc..=0xbc, 0xe7c7);
        fill(codes, 0xa8..=0xa8, 0xbf..=0xbf, 0xe7c8);
        fill(codes, 0xa9..=0xa9, 0x89..=0x95, 0xe7e7);
        fill(codes, 0xfe..=0xfe, (0x50..=0x7e).chain(0x80..=0xa0), 0xe815);
    })
});

static UHC: LazyLock<Table> = LazyLock::new(|| {
    Table::new(encoding_rs::EUC_KR, |codes| {
        codes[0x80] = 0x80;
        fill(codes, 0xc9..=0xc9, 0xa1..=0xfe, 0xe000);
        fill(codes, 0xfe..=0xfe, 0xa1..=0xfe, 0xe05e);
    })
});

static BIG5: LazyLock<Table> = LazyLock::new(|| {
    let trails = || (0x40..=0x7e).chain(0xa1..=0xfe);
    Table::new(encoding_rs::BIG5, |codes| {
        codes[0x80] = 0x80;
        // encoding_rsは、香港の拡張文字に対応させている。
        fill(codes, 0xfa..=0xfe, trails(), 0xe000);
        fill(codes, 0x8e..=0xa0, trails(), 0xe311);
        fill(codes, 0x81..=0x8d, trails(), 0xeeb8);
        fill(codes, 0xc6..=0xc6, 0xa1..=0xfe, 0xf6b1);
        fill(codes, 0xc7..=0xc8, trails(), 0xf70f);
        // コードページ950にない、制御文字の記号。
        codes[0xa3c0..=0xa3e0].fill(0);
        codes[0xf9fe] = 0x2593;
    })
});

static WINDOWS_1252: LazyLock<Table> =
    LazyLock::new(|| Table::new(encoding_rs::WINDOWS_1252, |_| {}));

static ISO_8859_15: LazyLock<Table> =
    LazyLock::new(|| Table::new(encoding_rs::ISO_8859_15, |_| {}));

/// 連続する符号に、`first`から始まる連続した文字を割り当てます。
fn fill(
    codes: &mut [u16],
    leads: RangeInclusive<u8>,
    trails: impl Iterator<Item = u8> + Clone,
    first: u16,
) {
    let pairs = leads.flat_map(|lead| {
        trails
            .clone()
            .map(move |trail| u16::from_be_bytes([lead, trail]))
    });
    for (code, unicode) in pairs.zip(first..) {
        codes[usize::from(code)] = unicode;
    }
}

impl Table {
    /// 表を使う形式なら、その表を返します。
    pub(super) fn of(format: CharCodeFormat) -> Option<&'static Self> {
        match format {
            CharCodeFormat::ShiftJis => Some(&SHIFT_JIS),
            CharCodeFormat::Gb2312 => Some(&GB2312),
            CharCodeFormat::Uhc => Some(&UHC),
            CharCodeFormat::Big5 => Some(&BIG5),
            CharCodeFormat::Windows1252 => Some(&WINDOWS_1252),
            CharCodeFormat::Iso8859_15 => Some(&ISO_8859_15),
            CharCodeFormat::Utf16Le
            | CharCodeFormat::Utf16Be
            | CharCodeFormat::Utf8
            | CharCodeFormat::Ascii
            | CharCodeFormat::Utf32Le
            | CharCodeFormat::Utf32Be => None,
        }
    }

    fn new(encoding: &'static Encoding, adjust: impl FnOnce(&mut [u16])) -> Self {
        let mut decode: Vec<u16> = (0..=u16::MAX)
            .map(|code| decode_with(encoding, code).unwrap_or(0))
            .collect();
        adjust(&mut decode);

        let mut encode = vec![0; CODE_COUNT];
        for (code, &unicode) in (0..=u16::MAX).zip(&decode) {
            if unicode == 0 {
                continue;
            }
            let slot = &mut encode[usize::from(unicode)];
            // 複数の符号を持つ文字では、Windowsと同じ符号を選ぶencoding_rsに従う。
            *slot = if *slot == 0 {
                code
            } else {
                encode_with(encoding, unicode).unwrap_or(*slot)
            };
        }
        Self { decode, encode }
    }

    /// 先頭の1文字と、そのバイト数を返します。
    pub(super) fn first_char(&self, bytes: &[u8]) -> Option<(char, usize)> {
        let &lead = bytes.first()?;
        if lead == 0 {
            return Some(('\0', 1));
        }
        if let Some(character) = self.character(u16::from(lead)) {
            return Some((character, 1));
        }
        let character = self.character(u16::from_be_bytes(*bytes.first_chunk()?))?;
        Some((character, 2))
    }

    fn character(&self, code: u16) -> Option<char> {
        match self.decode[usize::from(code)] {
            0 => None,
            unicode => char::from_u32(unicode.into()),
        }
    }

    /// 文字の符号を返します。0x100未満なら1バイト、それ以外は2バイトの文字です。
    pub(super) fn code(&self, character: char) -> Option<u16> {
        if character == '\0' {
            return Some(0);
        }
        let unicode = u16::try_from(u32::from(character)).ok()?;
        Some(self.encode[usize::from(unicode)]).filter(|&code| code != 0)
    }
}

/// 1文字として読め、UTF-16の1単位で表せるときだけ、その値を返します。
fn decode_with(encoding: &'static Encoding, code: u16) -> Option<u16> {
    let bytes = code.to_be_bytes();
    let bytes = if code < 0x100 {
        &bytes[1..]
    } else {
        &bytes[..]
    };
    let text = encoding.decode_without_bom_handling_and_without_replacement(bytes)?;
    let mut units = text.encode_utf16();
    let unicode = units.next()?;
    units.next().is_none().then_some(unicode)
}

fn encode_with(encoding: &'static Encoding, unicode: u16) -> Option<u16> {
    let text = char::from_u32(unicode.into())?.to_string();
    let (bytes, _, had_errors) = encoding.encode(&text);
    if had_errors {
        return None;
    }
    match *bytes {
        [single] => Some(single.into()),
        [lead, trail] => Some(u16::from_be_bytes([lead, trail])),
        _ => None,
    }
}
