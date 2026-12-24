use std::ops::Range;

use crate::{CharCodeFormat, SoundDataError};

/// ループする範囲です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct LoopArea {
    /// ループして戻る位置。`None`なら、戻る位置を指定していません。
    pub start: Option<u64>,
    /// ループが始まる位置。ここまで再生すると、`start`に戻ります。`None`なら、音の終わりです。
    pub end: Option<u64>,
}

impl LoopArea {
    /// 長さ`total`の音に設定できる範囲かを確かめる。
    pub(crate) fn validate(self, total: u64) -> Result<(), SoundDataError> {
        if let Some(position) = self.start.filter(|&start| start >= total) {
            return Err(SoundDataError::PositionOutOfRange { position, total });
        }
        if let Some(position) = self.end.filter(|&end| end == 0 || end > total) {
            return Err(SoundDataError::PositionOutOfRange { position, total });
        }
        match (self.start, self.end) {
            (Some(start), Some(end)) if start >= end => {
                Err(SoundDataError::EmptyLoopArea { start, end })
            }
            _ => Ok(()),
        }
    }

    /// 長さ`total`の音に合わせます。終わりが音の長さを超えるときは、音の終わりまでとします。始まりが終わりより
    /// 前になければ、`None`を返します。
    pub fn fit(self, total: u64) -> Option<Self> {
        let area = Self {
            end: self.end.map(|end| end.min(total)),
            ..self
        };
        area.validate(total).is_ok().then_some(area)
    }

    /// `音声ファイル名_loop.txt`の内容から、ループする範囲を読み取ります。単位はサンプル数です。
    ///
    /// `LOOPSTART=始まり`に続けて、`LOOPEND=終わり`か`LOOPLENGTH=長さ`を書きます。
    /// 文字コードは、BOMがあればそれに従い、なければShift_JISとします。
    ///
    /// # Errors
    ///
    /// 読み取れないときは[`SoundDataError::InvalidLoopText`]、始まりが終わりより前にないときは
    /// [`SoundDataError::EmptyLoopArea`]を返します。
    pub fn parse_text(bytes: &[u8]) -> Result<Self, SoundDataError> {
        let (format, bytes) = match bytes {
            [0xFF, 0xFE, rest @ ..] => (CharCodeFormat::Utf16Le, rest),
            [0xFE, 0xFF, rest @ ..] => (CharCodeFormat::Utf16Be, rest),
            [0xEF, 0xBB, 0xBF, rest @ ..] => (CharCodeFormat::Utf8, rest),
            _ => (CharCodeFormat::ShiftJis, bytes),
        };
        let text = format
            .decode(bytes)
            .map_err(|_| SoundDataError::InvalidLoopText)?;
        parse(&text)
            .ok_or(SoundDataError::InvalidLoopText)
            .and_then(|range| {
                if range.is_empty() {
                    let Range { start, end } = range;
                    Err(SoundDataError::EmptyLoopArea { start, end })
                } else {
                    Ok(range.into())
                }
            })
    }
}

impl From<Range<u64>> for LoopArea {
    fn from(range: Range<u64>) -> Self {
        Self {
            start: Some(range.start),
            end: Some(range.end),
        }
    }
}

fn parse(text: &str) -> Option<Range<u64>> {
    let (start, rest) = value(text.split_once("LOOPSTART")?.1)?;
    let end = rest.find("LOOPEND");
    let length = rest.find("LOOPLENGTH");
    // 両方あるときは、先に書いたほうを使う。
    let end = if let Some(at) = end.filter(|end| length.is_none_or(|length| *end < length)) {
        value(&rest[at + "LOOPEND".len()..])?.0
    } else {
        start.checked_add(value(&rest[length? + "LOOPLENGTH".len()..])?.0)?
    };
    Some(start..end)
}

/// `=`に続く数を読み、数と残りの文字列を返す。`=`の前後には空白を置ける。
fn value(text: &str) -> Option<(u64, &str)> {
    let text = text.trim_start().strip_prefix('=')?.trim_start();
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (digits, rest) = text.split_at(end);
    Some((digits.parse().ok()?, rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert_string_char_code_format;

    fn area(start: u64, end: u64) -> Result<LoopArea, SoundDataError> {
        Ok((start..end).into())
    }

    #[test]
    fn テキストからループ範囲を読み取る() {
        for (text, expected) in [
            ("LOOPSTART=100\r\nLOOPEND=200\r\n", area(100, 200)),
            ("LOOPSTART=100\r\nLOOPLENGTH=200", area(100, 300)),
            ("LOOPSTART = 0 LOOPEND = 1", area(0, 1)),
            ("曲の説明\nLOOPSTART=5,LOOPLENGTH=6", area(5, 11)),
            ("LOOPSTART=1 LOOPEND=2 LOOPLENGTH=9", area(1, 2)),
            ("LOOPSTART=1 LOOPLENGTH=9 LOOPEND=2", area(1, 10)),
        ] {
            assert_eq!(LoopArea::parse_text(&sjis(text)), expected, "{text}");
        }
    }

    fn sjis(text: &str) -> Vec<u8> {
        CharCodeFormat::ShiftJis.encode(text).unwrap()
    }

    #[test]
    fn bomに従って文字コードを選ぶ() {
        let text = "あ LOOPSTART=100 LOOPEND=200";
        for (bom, format) in [
            (&[0xFF, 0xFE][..], CharCodeFormat::Utf16Le),
            (&[0xFE, 0xFF], CharCodeFormat::Utf16Be),
            (&[0xEF, 0xBB, 0xBF], CharCodeFormat::Utf8),
        ] {
            let body =
                convert_string_char_code_format(CharCodeFormat::Utf8, text.as_bytes(), format)
                    .unwrap();
            assert_eq!(LoopArea::parse_text(&[bom, &body].concat()), area(100, 200));
        }
    }

    #[test]
    fn 読み取れないテキストを拒否する() {
        for text in [
            "",
            "LOOPSTART=1",
            "LOOPEND=2",
            "LOOPEND=2 LOOPSTART=1",
            "LOOPSTART=x LOOPEND=2",
            "LOOPSTART 1 LOOPEND=2",
            "LOOPSTART=1 LOOPEND=",
            "LOOPSTART=-1 LOOPEND=2",
            "LOOPSTART=1 LOOPEND=99999999999999999999",
            "LOOPSTART=1 LOOPLENGTH=18446744073709551615",
        ] {
            assert_eq!(
                LoopArea::parse_text(text.as_bytes()),
                Err(SoundDataError::InvalidLoopText),
                "{text}"
            );
        }
        // Shift_JISの途中で切れた文字
        assert_eq!(
            LoopArea::parse_text(b"LOOPSTART=1 LOOPEND=2 \x82"),
            Err(SoundDataError::InvalidLoopText)
        );
        for (text, start, end) in [
            ("LOOPSTART=2 LOOPEND=2", 2, 2),
            ("LOOPSTART=2 LOOPLENGTH=0", 2, 2),
            ("LOOPSTART=3 LOOPEND=2", 3, 2),
        ] {
            assert_eq!(
                LoopArea::parse_text(text.as_bytes()),
                Err(SoundDataError::EmptyLoopArea { start, end })
            );
        }
    }

    #[test]
    fn 音の長さと範囲を照らし合わせる() {
        let validate = |start, end| LoopArea { start, end }.validate(100);
        for (start, end) in [
            (None, None),
            (Some(0), None),
            (Some(99), Some(100)),
            (None, Some(1)),
        ] {
            assert_eq!(validate(start, end), Ok(()));
        }
        let out = |position| {
            Err(SoundDataError::PositionOutOfRange {
                position,
                total: 100,
            })
        };
        assert_eq!(validate(Some(100), None), out(100));
        assert_eq!(validate(None, Some(101)), out(101));
        assert_eq!(validate(None, Some(0)), out(0));
        for (start, end) in [(50, 50), (51, 50)] {
            assert_eq!(
                validate(Some(start), Some(end)),
                Err(SoundDataError::EmptyLoopArea { start, end })
            );
        }
    }

    #[test]
    fn 音の長さに範囲を合わせる() {
        let part = |start, end| LoopArea { start, end };
        for (area, expected) in [
            (part(Some(3), Some(10)), Some(part(Some(3), Some(10)))),
            (part(Some(3), Some(11)), Some(part(Some(3), Some(10)))),
            (part(Some(9), None), Some(part(Some(9), None))),
            (part(None, Some(99)), Some(part(None, Some(10)))),
            (part(Some(10), Some(11)), None),
            (part(Some(3), Some(3)), None),
            (part(None, Some(0)), None),
        ] {
            assert_eq!(area.fit(10), expected, "{area:?}");
        }
    }
}
