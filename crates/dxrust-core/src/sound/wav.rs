//! WAV(RIFFとRF64)の読み取り。

use std::ops::Range;

use super::loop_area::LoopArea;
use crate::{SampleFormat, SoundDataError, SoundFormat};

const FORMAT_PCM: u16 = 1;
const FORMAT_IEEE_FLOAT: u16 = 3;
const FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// `WAVE_FORMAT_EXTENSIBLE`の`SubFormat`のうち、形式タグを除いた部分。
const SUBFORMAT_BASE: [u8; 14] = [
    0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Wav {
    pub(super) format: SoundFormat,
    /// ファイルの中で、標本が並ぶ範囲。
    pub(super) data: Range<usize>,
    /// `smpl`チャンクの最初のループ。音の長さと合うかは確かめていない。
    pub(super) loop_area: Option<LoopArea>,
}

/// WAVファイルを調べる。チャンクの順序は問わない。
pub(super) fn parse(bytes: &[u8]) -> Result<Wav, SoundDataError> {
    let rf64 = match bytes.first_chunk::<12>() {
        Some([b'R', b'I', b'F', b'F', .., b'W', b'A', b'V', b'E']) => false,
        Some([b'R', b'F', b'6', b'4', .., b'W', b'A', b'V', b'E']) => true,
        _ => return Err(SoundDataError::UnknownFileFormat),
    };

    let mut format = None;
    let mut data = None;
    let mut data_size_64 = None;
    let mut loop_area = None;
    let mut position = 12;
    while let Some(header) = bytes.get(position..position + 8) {
        let (id, size) = header.split_at(4);
        let start = position + 8;
        let mut size = u64::from(u32_at(size, 0).unwrap_or_default());
        if rf64
            && id == b"data"
            && let Some(size_64) = data_size_64
        {
            size = size_64;
        }
        // 大きさが実際より大きく書かれたファイルは多いため、ある分だけを使う。
        let size = usize::try_from(size)
            .unwrap_or(usize::MAX)
            .min(bytes.len() - start);
        let range = start..start + size;
        let body = &bytes[range.clone()];
        match id {
            b"ds64" if rf64 => data_size_64 = u64_at(body, 8),
            b"fmt " if format.is_none() => format = Some(parse_format(body)?),
            b"data" if data.is_none() => data = Some(range),
            b"smpl" if loop_area.is_none() => loop_area = parse_loop(body),
            _ => {}
        }
        // チャンクは偶数の位置から始まる。
        position = start + size + size % 2;
    }

    let invalid = |reason| SoundDataError::InvalidWav { reason };
    Ok(Wav {
        format: format.ok_or(invalid("fmtチャンクがありません"))?,
        data: data.ok_or(invalid("dataチャンクがありません"))?,
        loop_area,
    })
}

fn parse_format(body: &[u8]) -> Result<SoundFormat, SoundDataError> {
    let short = SoundDataError::InvalidWav {
        reason: "fmtチャンクが短すぎます",
    };
    let word = |at| u16_at(body, at).ok_or(short.clone());
    let mut format_tag = word(0)?;
    let channels = word(2)?;
    let samples_per_sec = u32_at(body, 4).ok_or(short.clone())?;
    let block_align = word(12)?;
    let bits_per_sample = word(14)?;
    let mut channel_mask = 0;
    if format_tag == FORMAT_EXTENSIBLE {
        channel_mask = u32_at(body, 20).ok_or(short.clone())?;
        let sub_format = body.get(24..40).ok_or(short.clone())?;
        if sub_format[2..] == SUBFORMAT_BASE {
            format_tag = u16::from_le_bytes([sub_format[0], sub_format[1]]);
        }
    }

    if channels == 0 {
        return Err(SoundDataError::UnsupportedFormat {
            channels,
            samples_per_sec,
        });
    }
    let unsupported = SoundDataError::UnsupportedSampleFormat {
        format_tag,
        bits_per_sample,
    };
    if !matches!(format_tag, FORMAT_PCM | FORMAT_IEEE_FLOAT) {
        return Err(unsupported);
    }
    // 12ビットなど、バイト単位でない標本は、上位に詰めて格納する。1つの標本が占めるバイト数だけで決まる。
    let bytes_per_sample = block_align / channels;
    if block_align % channels != 0 || bits_per_sample.div_ceil(8) > bytes_per_sample {
        return Err(SoundDataError::InvalidWav {
            reason: "nBlockAlignが、チャンネルの数とビット数に合いません",
        });
    }
    let sample = match (format_tag, bytes_per_sample) {
        (FORMAT_PCM, 1) => SampleFormat::U8,
        (FORMAT_PCM, 2) => SampleFormat::I16,
        (FORMAT_PCM, 3) => SampleFormat::I24,
        (FORMAT_PCM, 4) => SampleFormat::I32,
        (FORMAT_IEEE_FLOAT, 4) => SampleFormat::F32,
        (FORMAT_IEEE_FLOAT, 8) => SampleFormat::F64,
        _ => return Err(unsupported),
    };
    let format = SoundFormat {
        samples_per_sec,
        channels,
        sample,
        channel_mask,
    };
    format.validate()?;
    Ok(format)
}

/// `smpl`チャンクの最初のループを読む。ループがなければ`None`を返す。
///
/// 始まりが終わりより前にないループは、原典と同じく、ないものとする。
fn parse_loop(body: &[u8]) -> Option<LoopArea> {
    // 36バイトのヘッダーに、24バイトのループが続く。
    if u32_at(body, 28)? == 0 || body.len() < 36 + 24 {
        return None;
    }
    let start = u32_at(body, 36 + 8)?;
    let last = u32_at(body, 36 + 12)?;
    if start >= last {
        return None;
    }
    // 仕様では、終わりのサンプルも再生する。
    Some((u64::from(start)..u64::from(last) + 1).into())
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut bytes = id.to_vec();
        bytes.extend((body.len() as u32).to_le_bytes());
        bytes.extend(body);
        bytes.extend(&[0xEE][..body.len() % 2]);
        bytes
    }

    fn riff(id: &[u8; 4], chunks: &[Vec<u8>]) -> Vec<u8> {
        let body = chunks.concat();
        let mut bytes = id.to_vec();
        bytes.extend((body.len() as u32 + 4).to_le_bytes());
        bytes.extend(b"WAVE");
        bytes.extend(body);
        bytes
    }

    fn fmt(tag: u16, channels: u16, rate: u32, block: u16, bits: u16) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend(tag.to_le_bytes());
        body.extend(channels.to_le_bytes());
        body.extend(rate.to_le_bytes());
        body.extend((rate.wrapping_mul(block.into())).to_le_bytes());
        body.extend(block.to_le_bytes());
        body.extend(bits.to_le_bytes());
        body
    }

    fn extensible(tag: u16, tail: [u8; 14], mask: u32) -> Vec<u8> {
        let mut body = fmt(0xFFFE, 2, 48000, 6, 24);
        body.extend(22_u16.to_le_bytes());
        body.extend(24_u16.to_le_bytes());
        body.extend(mask.to_le_bytes());
        body.extend(tag.to_le_bytes());
        body.extend(tail);
        body
    }

    fn smpl(count: u32, start: u32, end: u32) -> Vec<u8> {
        let mut body = vec![0; 60];
        body[28..32].copy_from_slice(&count.to_le_bytes());
        body[44..48].copy_from_slice(&start.to_le_bytes());
        body[48..52].copy_from_slice(&end.to_le_bytes());
        body
    }

    fn simple() -> Vec<u8> {
        fmt(1, 1, 44100, 2, 16)
    }

    #[test]
    fn 基本的なwavを読む() {
        let bytes = riff(
            b"RIFF",
            &[chunk(b"fmt ", &simple()), chunk(b"data", &[1, 2, 3, 4])],
        );
        assert_eq!(
            parse(&bytes),
            Ok(Wav {
                format: SoundFormat::new(44100, 1, SampleFormat::I16),
                data: 44..48,
                loop_area: None,
            })
        );
    }

    #[test]
    fn 同じチャンクが2つあれば先のものを使う() {
        let bytes = riff(
            b"RIFF",
            &[
                chunk(b"fmt ", &simple()),
                chunk(b"fmt ", &fmt(1, 2, 8000, 2, 8)),
                chunk(b"smpl", &smpl(1, 1, 2)),
                chunk(b"smpl", &smpl(1, 0, 3)),
                chunk(b"data", &[0; 8]),
            ],
        );
        let wav = parse(&bytes).unwrap();
        assert_eq!(wav.format, SoundFormat::new(44100, 1, SampleFormat::I16));
        assert_eq!(wav.loop_area, Some((1..3).into()));
    }

    #[test]
    fn 標本の形式を見分ける() {
        for (tag, bits, expected) in [
            (1, 8, SampleFormat::U8),
            (1, 16, SampleFormat::I16),
            (1, 12, SampleFormat::I16),
            (1, 24, SampleFormat::I24),
            (1, 20, SampleFormat::I24),
            (1, 32, SampleFormat::I32),
            // 24ビットの値を4バイトに詰めたもの
            (1, 24, SampleFormat::I32),
            // ビット数が書かれていないもの
            (1, 0, SampleFormat::I16),
            (3, 32, SampleFormat::F32),
            (3, 64, SampleFormat::F64),
        ] {
            let block = 2 * expected.bytes() as u16;
            assert_eq!(
                parse_format(&fmt(tag, 2, 8000, block, bits)),
                Ok(SoundFormat::new(8000, 2, expected)),
                "{tag}, {bits}"
            );
        }
        // ADPCM、μ-law、16ビットの浮動小数点、64ビットの整数
        for (format_tag, block, bits_per_sample) in [(2, 256, 4), (7, 1, 8), (3, 2, 16), (1, 8, 64)]
        {
            assert_eq!(
                parse_format(&fmt(format_tag, 1, 8000, block, bits_per_sample)),
                Err(SoundDataError::UnsupportedSampleFormat {
                    format_tag,
                    bits_per_sample
                })
            );
        }
    }

    #[test]
    fn 拡張形式を読む() {
        assert_eq!(
            parse_format(&extensible(1, SUBFORMAT_BASE, 3)),
            Ok(SoundFormat {
                channel_mask: 3,
                ..SoundFormat::new(48000, 2, SampleFormat::I24)
            })
        );
        let unsupported = |format_tag| {
            Err(SoundDataError::UnsupportedSampleFormat {
                format_tag,
                bits_per_sample: 24,
            })
        };
        assert_eq!(
            parse_format(&extensible(0x55, SUBFORMAT_BASE, 3)),
            unsupported(0x55)
        );
        // 形式タグ以外の部分が異なるGUID
        assert_eq!(
            parse_format(&extensible(1, [0; 14], 3)),
            unsupported(0xFFFE)
        );
        let short = extensible(1, SUBFORMAT_BASE, 3);
        assert!(matches!(
            parse_format(&short[..39]),
            Err(SoundDataError::InvalidWav { .. })
        ));
    }

    #[test]
    fn 不正なfmtチャンクを拒否する() {
        let body = simple();
        for length in 0..body.len() {
            assert!(
                matches!(
                    parse_format(&body[..length]),
                    Err(SoundDataError::InvalidWav { .. })
                ),
                "{length}バイト"
            );
        }
        for (channels, block) in [(0, 0), (9, 18)] {
            assert_eq!(
                parse_format(&fmt(1, channels, 44100, block, 16)),
                Err(SoundDataError::UnsupportedFormat {
                    channels,
                    samples_per_sec: 44100
                })
            );
        }
        for (channels, block) in [(1, 0), (1, 1), (2, 2), (2, 5)] {
            assert!(matches!(
                parse_format(&fmt(1, channels, 44100, block, 16)),
                Err(SoundDataError::InvalidWav { .. })
            ));
        }
    }

    #[test]
    fn ほかのチャンクを読み飛ばす() {
        // 奇数の長さのチャンクの後には、1バイトの詰め物がある。
        let bytes = riff(
            b"RIFF",
            &[
                chunk(b"LIST", &[1, 2, 3]),
                chunk(b"smpl", &smpl(1, 1, 2)),
                chunk(b"fmt ", &simple()),
                chunk(b"cue ", &[5]),
                chunk(b"data", &[1, 2, 3, 4, 5, 6]),
                chunk(b"data", &[9, 9]),
            ],
        );
        let wav = parse(&bytes).unwrap();
        assert_eq!(bytes[wav.data], [1, 2, 3, 4, 5, 6]);
        assert_eq!(wav.loop_area, Some((1..3).into()));
    }

    #[test]
    fn dataの後のループ範囲を読む() {
        let parse_smpl = |body: &[u8]| {
            let chunks = [
                chunk(b"fmt ", &simple()),
                chunk(b"data", &[0; 5]),
                chunk(b"smpl", body),
            ];
            parse(&riff(b"RIFF", &chunks)).unwrap().loop_area
        };
        // 終わりの位置のサンプルも再生するため、範囲の終わりは1つ後になる。
        assert_eq!(parse_smpl(&smpl(1, 10, 19)), Some((10..20).into()));
        assert_eq!(
            parse_smpl(&smpl(2, 0, u32::MAX)),
            Some((0..0x1_0000_0000).into())
        );
        assert_eq!(parse_smpl(&smpl(0, 10, 19)), None);
        assert_eq!(parse_smpl(&smpl(1, 10, 11)), Some((10..12).into()));
        assert_eq!(parse_smpl(&smpl(1, 0, 0)), None);
        assert_eq!(parse_smpl(&smpl(1, 11, 10)), None);
        assert_eq!(parse_smpl(&smpl(1, 10, 19)[..59]), None);
        assert_eq!(parse_smpl(&[]), None);
    }

    #[test]
    fn rf64の64ビットの大きさを使う() {
        let mut ds64 = vec![0; 28];
        ds64[8..16].copy_from_slice(&4_u64.to_le_bytes());
        let mut data = chunk(b"data", &[1, 2, 3, 4]);
        data[4..8].fill(0xFF);
        let chunks = [
            chunk(b"ds64", &ds64),
            chunk(b"fmt ", &simple()),
            data,
            chunk(b"smpl", &smpl(1, 0, 1)),
        ];
        let bytes = riff(b"RF64", &chunks);
        let wav = parse(&bytes).unwrap();
        assert_eq!(bytes[wav.data], [1, 2, 3, 4]);
        assert_eq!(wav.loop_area, Some((0..2).into()));
        // RIFFでは、ds64を使わない。
        let wav = parse(&riff(b"RIFF", &chunks)).unwrap();
        assert_eq!(wav.data.end, bytes.len());
    }

    #[test]
    fn 大きすぎるdataはファイルの終わりまで使う() {
        let mut bytes = riff(
            b"RIFF",
            &[chunk(b"fmt ", &simple()), chunk(b"data", &[1, 2, 3, 4])],
        );
        bytes[40..44].copy_from_slice(&5_u32.to_le_bytes());
        assert_eq!(parse(&bytes).unwrap().data, 44..48);
        bytes[40..44].fill(0xFF);
        assert_eq!(parse(&bytes).unwrap().data, 44..48);
    }

    #[test]
    fn wavでないデータを拒否する() {
        let bytes = riff(b"RIFF", &[chunk(b"fmt ", &simple()), chunk(b"data", &[])]);
        for length in 0..12 {
            assert_eq!(
                parse(&bytes[..length]),
                Err(SoundDataError::UnknownFileFormat)
            );
        }
        for at in [0, 11] {
            let mut bytes = bytes.clone();
            bytes[at] ^= 1;
            assert_eq!(parse(&bytes), Err(SoundDataError::UnknownFileFormat));
        }
    }

    #[test]
    fn 必要なチャンクがなければ拒否する() {
        for chunks in [
            vec![],
            vec![chunk(b"fmt ", &simple())],
            vec![chunk(b"data", &[0; 4])],
        ] {
            assert!(matches!(
                parse(&riff(b"RIFF", &chunks)),
                Err(SoundDataError::InvalidWav { .. })
            ));
        }
    }

    #[test]
    fn 途中で切れてもpanicしない() {
        let bytes = riff(
            b"RF64",
            &[
                chunk(b"ds64", &[0xFF; 28]),
                chunk(b"smpl", &smpl(1, 1, 2)),
                chunk(b"fmt ", &extensible(1, SUBFORMAT_BASE, 3)),
                chunk(b"data", &[1, 2, 3, 4, 5, 6]),
            ],
        );
        for length in 0..bytes.len() {
            let _ = parse(&bytes[..length]);
        }
        assert_eq!(bytes[parse(&bytes).unwrap().data], [1, 2, 3, 4, 5, 6]);
    }
}
