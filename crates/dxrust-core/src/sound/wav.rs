//! WAV(RIFFとRF64)の読み取り。

use std::{
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
};

use super::{loop_area::LoopArea, stream::SampleDecoder};
use crate::{SampleFormat, SoundDataError, SoundFormat};

const FORMAT_PCM: u16 = 1;
const FORMAT_IEEE_FLOAT: u16 = 3;
const FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// `WAVE_FORMAT_EXTENSIBLE`の`SubFormat`のうち、形式タグを除いた部分。
const SUBFORMAT_BASE: [u8; 14] = [
    0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

/// `WAVEFORMATEX`のバイト数。最後の2バイトは、後に続く、形式ごとの情報のバイト数を表す。
const WAVE_FORMAT_BYTES: usize = 18;

/// 標本のデータでないチャンクを読む、最大のバイト数。`smpl`チャンクの最初のループまでが収まる。
const MAX_BODY: usize = 64;

/// `fmt `チャンクを読む、最大のバイト数。形式ごとの情報の最大の大きさまでが収まる。
const MAX_FORMAT: usize = WAVE_FORMAT_BYTES + u16::MAX as usize;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Wav {
    pub(super) format: SoundFormat,
    /// ファイルの中で、標本が並ぶ範囲。
    pub(super) data: Range<u64>,
    /// `smpl`チャンクの最初のループ。音の長さと合うかは確かめていない。
    pub(super) loop_area: Option<LoopArea>,
}

/// RF64なら`true`、RIFFなら`false`を返す。WAVファイルでなければ`None`を返す。
pub(super) fn is_rf64(header: &[u8; 12]) -> Option<bool> {
    match header {
        [b'R', b'I', b'F', b'F', .., b'W', b'A', b'V', b'E'] => Some(false),
        [b'R', b'F', b'6', b'4', .., b'W', b'A', b'V', b'E'] => Some(true),
        _ => None,
    }
}

/// WAVファイルを調べる。チャンクの順序は問わない。標本のデータは読まない。
pub(super) fn read(source: &mut (impl Read + Seek)) -> Result<Wav, SoundDataError> {
    let chunks = Chunks::read(source)?;
    Ok(Wav {
        format: parse_format(chunks.format()?)?,
        data: chunks.data()?,
        loop_area: chunks.loop_area,
    })
}

fn invalid(reason: &'static str) -> SoundDataError {
    SoundDataError::InvalidWav { reason }
}

/// 音を読むために使うチャンク。
#[derive(Default)]
struct Chunks {
    format: Option<Vec<u8>>,
    data: Option<Range<u64>>,
    /// `fact`チャンクに書かれた、音の長さ。
    fact: Option<u32>,
    loop_area: Option<LoopArea>,
}

impl Chunks {
    fn read(source: &mut (impl Read + Seek)) -> Result<Self, SoundDataError> {
        let file_size = source.seek(SeekFrom::End(0)).map_err(read_error)?;
        let mut header = [0; 12];
        if file_size < header.len() as u64 {
            return Err(SoundDataError::UnknownFileFormat);
        }
        read_at(source, 0, &mut header)?;
        let rf64 = is_rf64(&header).ok_or(SoundDataError::UnknownFileFormat)?;

        let mut chunks = Self::default();
        let mut data_size_64 = None;
        let mut position = header.len() as u64;
        while file_size.saturating_sub(position) >= 8 {
            let mut header = [0; 8];
            read_at(source, position, &mut header)?;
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
            let size = size.min(file_size - start);
            let mut body = |max: usize| {
                let mut body = vec![0; size.min(max as u64) as usize];
                read_at(source, start, &mut body).map(|()| body)
            };
            match id {
                b"ds64" if rf64 => data_size_64 = u64_at(&body(MAX_BODY)?, 8),
                b"fmt " if chunks.format.is_none() => chunks.format = Some(body(MAX_FORMAT)?),
                b"data" if chunks.data.is_none() => chunks.data = Some(start..start + size),
                b"fact" if chunks.fact.is_none() => chunks.fact = u32_at(&body(MAX_BODY)?, 0),
                b"smpl" if chunks.loop_area.is_none() => {
                    chunks.loop_area = parse_loop(&body(MAX_BODY)?);
                }
                _ => {}
            }
            // チャンクは偶数の位置から始まる。
            position = (start + size).saturating_add(size % 2);
        }
        Ok(chunks)
    }

    fn format(&self) -> Result<&[u8], SoundDataError> {
        (self.format.as_deref()).ok_or(invalid("fmtチャンクがありません"))
    }

    fn data(&self) -> Result<Range<u64>, SoundDataError> {
        (self.data.clone()).ok_or(invalid("dataチャンクがありません"))
    }
}

/// WAVファイルの、標本の形式によらない情報です。圧縮した音を、ほかの処理で復号するときに使います。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WavInfo {
    wave_format: Vec<u8>,
    data: Range<u64>,
    fact: Option<u32>,
    loop_area: Option<LoopArea>,
}

impl WavInfo {
    /// WAVファイルを調べます。音のデータは読みません。
    ///
    /// # Errors
    ///
    /// - ファイルを読めないときは[`SoundDataError::Read`]。
    /// - WAVファイルでないときは[`SoundDataError::UnknownFileFormat`]。
    /// - 内容が壊れているときは[`SoundDataError::InvalidWav`]。
    pub fn read(source: &mut (impl Read + Seek)) -> Result<Self, SoundDataError> {
        let chunks = Chunks::read(source)?;
        let mut wave_format = chunks.format()?.to_vec();
        if wave_format.len() < WAVE_FORMAT_BYTES - 2 {
            return Err(invalid("fmtチャンクが短すぎます"));
        }
        // 古い形式では、続く情報の大きさが省略されている。
        let extra = u16_at(&wave_format, WAVE_FORMAT_BYTES - 2).unwrap_or(0);
        wave_format.resize(wave_format.len().max(WAVE_FORMAT_BYTES), 0);
        wave_format.truncate(WAVE_FORMAT_BYTES + usize::from(extra));
        let extra = (wave_format.len() - WAVE_FORMAT_BYTES) as u16;
        wave_format[WAVE_FORMAT_BYTES - 2..WAVE_FORMAT_BYTES].copy_from_slice(&extra.to_le_bytes());
        Ok(Self {
            wave_format,
            data: chunks.data()?,
            fact: chunks.fact,
            loop_area: chunks.loop_area,
        })
    }

    /// `WAVEFORMATEX`と、それに続く、形式ごとの情報を返します。
    ///
    /// 長さは18バイト以上で、続く情報の長さは、`cbSize`の値に等しくなります。
    pub fn wave_format(&self) -> &[u8] {
        &self.wave_format
    }

    /// ファイルの中で、音のデータが並ぶ範囲を返します。
    pub fn data(&self) -> Range<u64> {
        self.data.clone()
    }

    /// `fact`チャンクに書かれた、音の長さ(サンプル数)を返します。実際の長さと合うとは限りません。
    pub fn fact(&self) -> Option<u32> {
        self.fact
    }

    /// `smpl`チャンクに書かれたループ範囲を返します。音の長さと合うかは確かめていません。
    pub fn loop_area(&self) -> Option<LoopArea> {
        self.loop_area
    }
}

fn read_at(
    source: &mut (impl Read + Seek),
    position: u64,
    bytes: &mut [u8],
) -> Result<(), SoundDataError> {
    source
        .seek(SeekFrom::Start(position))
        .and_then(|_| source.read_exact(bytes))
        .map_err(read_error)
}

pub(super) fn read_error(error: io::Error) -> SoundDataError {
    SoundDataError::Read {
        source: error.into(),
    }
}

/// WAVファイルの音を、少しずつ読みます。
///
/// 開くときに標本のデータを読みません。小さな単位でも読むので、[`FileRead`](crate::FileRead)のように、まとめて
/// 読んでおく型を渡してください。
pub struct WavReader<R> {
    source: R,
    format: SoundFormat,
    /// 標本のデータの始まりの位置。
    start: u64,
    total_samples: u64,
    loop_area: Option<LoopArea>,
    bytes: Vec<u8>,
}

impl<R: Read + Seek> WavReader<R> {
    /// WAVファイルを調べて、読めるようにします。
    ///
    /// # Errors
    ///
    /// ファイルを読めないときは[`SoundDataError::Read`]。ほかは[`PcmSound::from_wav`](crate::PcmSound::from_wav)と
    /// 同じです。
    pub fn new(mut source: R) -> Result<Self, SoundDataError> {
        let wav = read(&mut source)?;
        let total_samples = (wav.data.end - wav.data.start) / wav.format.block_align() as u64;
        Ok(Self {
            source,
            format: wav.format,
            start: wav.data.start,
            total_samples,
            loop_area: wav.loop_area.and_then(|area| area.fit(total_samples)),
            bytes: Vec::new(),
        })
    }

    /// ファイルに書かれたループ範囲を返します。[`PcmSound::loop_area`](crate::PcmSound::loop_area)と同じです。
    pub fn loop_area(&self) -> Option<LoopArea> {
        self.loop_area
    }
}

impl<R: Read + Seek + Send> SampleDecoder for WavReader<R> {
    fn format(&self) -> SoundFormat {
        self.format
    }

    fn total_samples(&self) -> u64 {
        self.total_samples
    }

    fn decode(&mut self, position: u64, samples: &mut [f32]) -> Result<(), SoundDataError> {
        self.bytes
            .resize(samples.len() * self.format.sample.bytes(), 0);
        let position = self.start + position * self.format.block_align() as u64;
        read_at(&mut self.source, position, &mut self.bytes)?;
        self.format.sample.decode(&self.bytes, samples);
        Ok(())
    }
}

/// 標本のデータの前に置く、WAVファイルの先頭の部分を作る。`data_bytes`は、標本のデータの大きさ。
///
/// 4ギガバイトに収まらなければRF64とする。データの大きさが奇数なら、後ろに1バイトの0を置く。
pub(super) fn header(format: &SoundFormat, data_bytes: u64) -> Vec<u8> {
    let is_float = matches!(format.sample, SampleFormat::F32 | SampleFormat::F64);
    let is_extensible = format.channels > 2 && format.channel_mask != 0;
    let samples = data_bytes / format.block_align() as u64;
    // 1つのブロックは最大でも64バイト。
    let block_align = format.block_align() as u16;
    let bits_per_sample = format.sample.bytes() as u16 * 8;
    let format_tag = if is_float {
        FORMAT_IEEE_FLOAT
    } else {
        FORMAT_PCM
    };

    let mut chunks = Vec::new();
    let mut put = |bytes: &[u8]| chunks.extend_from_slice(bytes);
    let format_bytes: u32 = if is_extensible { 40 } else { 16 };
    put(b"fmt ");
    put(&format_bytes.to_le_bytes());
    put(&if is_extensible {
        FORMAT_EXTENSIBLE
    } else {
        format_tag
    }
    .to_le_bytes());
    put(&format.channels.to_le_bytes());
    put(&format.samples_per_sec.to_le_bytes());
    put(&format
        .samples_per_sec
        .saturating_mul(block_align.into())
        .to_le_bytes());
    put(&block_align.to_le_bytes());
    put(&bits_per_sample.to_le_bytes());
    if is_extensible {
        put(&22_u16.to_le_bytes());
        put(&bits_per_sample.to_le_bytes());
        put(&format.channel_mask.to_le_bytes());
        put(&format_tag.to_le_bytes());
        put(&SUBFORMAT_BASE);
    }
    if is_float {
        // 整数でない形式では、標本の数を書くことになっている。
        put(b"fact");
        put(&4_u32.to_le_bytes());
        put(&u32::try_from(samples).unwrap_or(u32::MAX).to_le_bytes());
    }
    put(b"data");
    put(&u32::try_from(data_bytes).unwrap_or(u32::MAX).to_le_bytes());

    // `RIFF`と大きさを除いた、ファイル全体の大きさ。
    let riff_bytes = 4 + chunks.len() as u64 + data_bytes + data_bytes % 2;
    let mut header = Vec::with_capacity(12 + 36 + chunks.len());
    if let Ok(riff_bytes) = u32::try_from(riff_bytes) {
        header.extend_from_slice(b"RIFF");
        header.extend_from_slice(&riff_bytes.to_le_bytes());
        header.extend_from_slice(b"WAVE");
    } else {
        const DS64_BYTES: u32 = 28;
        header.extend_from_slice(b"RF64");
        header.extend_from_slice(&u32::MAX.to_le_bytes());
        header.extend_from_slice(b"WAVEds64");
        header.extend_from_slice(&DS64_BYTES.to_le_bytes());
        let riff_bytes = riff_bytes + 8 + u64::from(DS64_BYTES);
        for value in [riff_bytes, data_bytes, samples] {
            header.extend_from_slice(&value.to_le_bytes());
        }
        header.extend_from_slice(&0_u32.to_le_bytes());
        // 大きさは`ds64`に書いたものを使う。
        let size = chunks.len() - 4;
        chunks[size..].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    header.extend_from_slice(&chunks);
    header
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
    use std::io::Cursor;

    use super::*;

    fn parse(bytes: &[u8]) -> Result<Wav, SoundDataError> {
        read(&mut Cursor::new(bytes))
    }

    /// `wav`の標本のデータ。
    fn sample_data<'a>(bytes: &'a [u8], wav: &Wav) -> &'a [u8] {
        &bytes[wav.data.start as usize..wav.data.end as usize]
    }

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

    #[test]
    fn 整数の音の先頭の部分を作る() {
        // 標本の形式、チャンネルの数、1秒と1組のバイト数、ビット数
        for (sample, channels, block, bits) in [
            (SampleFormat::U8, 1, 1, 8),
            (SampleFormat::I16, 2, 4, 16),
            (SampleFormat::I24, 2, 6, 24),
            (SampleFormat::I32, 8, 32, 32),
        ] {
            let format = SoundFormat::new(8000, channels, sample);
            let data = vec![0; usize::from(block) * 2];
            let expected = riff(
                b"RIFF",
                &[
                    chunk(b"fmt ", &fmt(1, channels, 8000, block, bits)),
                    chunk(b"data", &data),
                ],
            );
            let header = header(&format, data.len() as u64);
            assert_eq!([header, data].concat(), expected, "{sample:?}");
        }
    }

    #[test]
    fn 浮動小数点数の音に標本の数を書く() {
        for (sample, block, bits) in [(SampleFormat::F32, 8, 32), (SampleFormat::F64, 16, 64)] {
            let format = SoundFormat::new(8000, 2, sample);
            let data = vec![0; usize::from(block) * 5];
            let expected = riff(
                b"RIFF",
                &[
                    chunk(b"fmt ", &fmt(3, 2, 8000, block, bits)),
                    chunk(b"fact", &5_u32.to_le_bytes()),
                    chunk(b"data", &data),
                ],
            );
            let header = header(&format, data.len() as u64);
            assert_eq!([header, data].concat(), expected, "{sample:?}");
        }
    }

    #[test]
    fn 三チャンネル以上の配置を残す() {
        let with_mask = |channels, channel_mask| SoundFormat {
            channel_mask,
            ..SoundFormat::new(48000, channels, SampleFormat::I16)
        };
        let mut body = fmt(0xFFFE, 3, 48000, 6, 16);
        body.extend(22_u16.to_le_bytes());
        body.extend(16_u16.to_le_bytes());
        body.extend(7_u32.to_le_bytes());
        body.extend(1_u16.to_le_bytes());
        body.extend(SUBFORMAT_BASE);
        let expected = riff(b"RIFF", &[chunk(b"fmt ", &body), chunk(b"data", &[])]);
        assert_eq!(header(&with_mask(3, 7), 0), expected);
        // 標準の配置と、配置に意味がない2チャンネルでは、基本の形式にする。
        for (format, expected) in [
            (with_mask(3, 0), fmt(1, 3, 48000, 6, 16)),
            (with_mask(2, 3), fmt(1, 2, 48000, 4, 16)),
        ] {
            let expected = riff(b"RIFF", &[chunk(b"fmt ", &expected), chunk(b"data", &[])]);
            assert_eq!(header(&format, 0), expected);
        }
    }

    #[test]
    fn 四ギガバイトを超える音をrf64にする() {
        let format = SoundFormat::new(44100, 1, SampleFormat::U8);
        // 全体の大きさから8を引いた値(標本のほかに36バイト)が、32ビットに収まる最大の長さ
        let largest = u64::from(u32::MAX) - 36 - 1;
        let small = header(&format, largest);
        assert_eq!(small.len(), 44);
        assert_eq!(&small[..4], b"RIFF");
        assert_eq!(small[4..8], (u32::MAX - 1).to_le_bytes());
        assert_eq!(small[40..], (largest as u32).to_le_bytes());

        // 奇数の長さでは、後ろに置く1バイトを加えて超える。
        for data in [largest + 1, largest + 2, 5_000_000_000] {
            let format_body = fmt(1, 1, 44100, 1, 8);
            let expected = [
                b"RF64".as_slice(),
                &u32::MAX.to_le_bytes(),
                b"WAVEds64",
                &28_u32.to_le_bytes(),
                &(data.next_multiple_of(2) + 72).to_le_bytes(),
                &data.to_le_bytes(),
                &data.to_le_bytes(),
                &0_u32.to_le_bytes(),
                &chunk(b"fmt ", &format_body),
                b"data",
                &u32::MAX.to_le_bytes(),
            ]
            .concat();
            assert_eq!(header(&format, data), expected, "{data}");
        }
        // 標本の数と、1秒のバイト数が32ビットに収まらない音
        let format = SoundFormat::new(u32::MAX, 1, SampleFormat::F32);
        let bytes = header(&format, 20_000_000_000);
        assert_eq!(bytes[36..44], 5_000_000_000_u64.to_le_bytes());
        assert_eq!(bytes[64..68], u32::MAX.to_le_bytes());
        assert_eq!(&bytes[72..76], b"fact");
        assert_eq!(bytes[80..84], u32::MAX.to_le_bytes());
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
        assert_eq!(sample_data(&bytes, &wav), [1, 2, 3, 4, 5, 6]);
        assert_eq!(wav.loop_area, Some((1..3).into()));
        let reader = WavReader::new(Cursor::new(&bytes)).unwrap();
        let total = reader.total_samples();
        assert_eq!(reader.loop_area(), LoopArea::from(1..3).fit(total));
        assert!(reader.loop_area().is_some());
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
        assert_eq!(sample_data(&bytes, &wav), [1, 2, 3, 4]);
        assert_eq!(wav.loop_area, Some((0..2).into()));
        // RIFFでは、ds64を使わない。
        let wav = parse(&riff(b"RIFF", &chunks)).unwrap();
        assert_eq!(wav.data.end, bytes.len() as u64);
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
    fn 圧縮した音の情報を読む() {
        let info = |chunks: &[Vec<u8>]| {
            let bytes = riff(b"RIFF", chunks);
            WavInfo::read(&mut Cursor::new(&bytes))
        };
        let with_extra = |declared: u16, extra: &[u8]| {
            [&fmt(2, 1, 8000, 256, 4)[..], &declared.to_le_bytes(), extra].concat()
        };
        let extra: Vec<u8> = (1..=70).collect();
        let bytes = riff(
            b"RIFF",
            &[
                chunk(b"fmt ", &with_extra(70, &extra)),
                chunk(b"fact", &500_u32.to_le_bytes()),
                chunk(b"fact", &600_u32.to_le_bytes()),
                chunk(b"data", &[1, 2, 3]),
                chunk(b"smpl", &smpl(1, 1, 2)),
            ],
        );
        let wav = WavInfo::read(&mut Cursor::new(&bytes)).unwrap();
        assert_eq!(wav.wave_format(), with_extra(70, &extra));
        assert_eq!(wav.fact(), Some(500));
        let data = wav.data();
        assert_eq!(bytes[data.start as usize..data.end as usize], [1, 2, 3]);
        assert_eq!(wav.loop_area(), Some((1..3).into()));

        // 続く情報の大きさを、実際にある分に合わせる。
        let data = chunk(b"data", &[]);
        for (body, expected) in [
            (fmt(2, 1, 8000, 256, 4), with_extra(0, &[])),
            (with_extra(0, &[])[..17].to_vec(), with_extra(0, &[])),
            (with_extra(0, &[]), with_extra(0, &[])),
            (with_extra(2, &[5, 6, 7]), with_extra(2, &[5, 6])),
            (with_extra(0, &[5, 6, 7]), with_extra(0, &[])),
            (with_extra(9, &[5, 6, 7]), with_extra(3, &[5, 6, 7])),
            (
                with_extra(u16::MAX, &[7; 65535]),
                with_extra(u16::MAX, &[7; 65535]),
            ),
        ] {
            let wav = info(&[chunk(b"fmt ", &body), data.clone()]).unwrap();
            assert_eq!(wav.wave_format(), expected);
            assert_eq!((wav.fact(), wav.loop_area()), (None, None));
        }
        for chunks in [
            vec![chunk(b"fmt ", &fmt(2, 1, 8000, 256, 4)[..15]), data.clone()],
            vec![data],
            vec![chunk(b"fmt ", &with_extra(0, &[]))],
        ] {
            assert!(matches!(
                info(&chunks),
                Err(SoundDataError::InvalidWav { .. })
            ));
        }
        assert_eq!(
            WavInfo::read(&mut Cursor::new(b"OggS")),
            Err(SoundDataError::UnknownFileFormat)
        );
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
        assert_eq!(
            sample_data(&bytes, &parse(&bytes).unwrap()),
            [1, 2, 3, 4, 5, 6]
        );
    }

    /// 大きさを`u64::MAX`と答えるファイル。
    struct Endless(Cursor<Vec<u8>>);

    impl Read for Endless {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl Seek for Endless {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            match position {
                SeekFrom::End(0) => Ok(u64::MAX),
                position => self.0.seek(position),
            }
        }
    }

    #[test]
    fn 極端な大きさを答えるファイルでも位置があふれない() {
        let mut sizes = [0; 28];
        sizes[8..16].fill(0xFF);
        let mut bytes = riff(
            b"RF64",
            &[
                chunk(b"ds64", &sizes),
                chunk(b"fmt ", &fmt(1, 1, 8000, 2, 16)),
                chunk(b"data", &[]),
            ],
        );
        let size = bytes.len() - 4;
        bytes[size..].fill(0xFF);
        let wav = read(&mut Endless(Cursor::new(bytes))).unwrap();
        assert_eq!(wav.data.end, u64::MAX);
    }
}
