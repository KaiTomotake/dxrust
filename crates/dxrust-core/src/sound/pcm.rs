use std::{fmt, io::Cursor, ops::Range, sync::Arc};

use super::{SampleSource, loop_area::LoopArea, wav};
use crate::{SoundDataError, SoundFormat};

/// メモリに置いた、圧縮していない音です。
///
/// 複製した音や、同時に再生する音の間で、データを共有します。
#[derive(Clone)]
pub struct PcmSound {
    format: SoundFormat,
    parts: Vec<Arc<Part>>,
    total_samples: u64,
    loop_area: Option<LoopArea>,
}

struct Part {
    bytes: Vec<u8>,
    /// `bytes`のうち、標本が並ぶ範囲。標本の組の境界で終わる。
    range: Range<usize>,
}

impl PcmSound {
    /// 標本だけのデータから作ります。`LoadSoundMemByMemImage2`に当たります。
    ///
    /// 標本の組の途中で終わる場合は、最後の組を捨てます。
    ///
    /// # Errors
    ///
    /// 形式を扱えないときは[`SoundDataError::UnsupportedFormat`]。
    pub fn new(format: SoundFormat, bytes: Vec<u8>) -> Result<Self, SoundDataError> {
        let range = 0..bytes.len();
        Self::from_range(format, bytes, range, None)
    }

    /// WAVファイル(RIFFとRF64)の内容かどうかを、先頭の識別子で調べます。
    pub fn is_wav(bytes: &[u8]) -> bool {
        bytes
            .first_chunk()
            .is_some_and(|header| wav::is_rf64(header).is_some())
    }

    /// WAVファイルの内容から作ります。
    ///
    /// # Errors
    ///
    /// - WAVファイルでないときは[`SoundDataError::UnknownFileFormat`]。
    /// - 内容が壊れているときは[`SoundDataError::InvalidWav`]。
    /// - 形式を扱えないときは[`SoundDataError::UnsupportedSampleFormat`]か[`SoundDataError::UnsupportedFormat`]。
    pub fn from_wav(bytes: Vec<u8>) -> Result<Self, SoundDataError> {
        let wav = wav::read(&mut Cursor::new(&bytes))?;
        // 範囲は`bytes`に収まるので、変換しても変わらない。
        let range = wav.data.start as usize..wav.data.end as usize;
        Self::from_range(wav.format, bytes, range, wav.loop_area)
    }

    fn from_range(
        format: SoundFormat,
        bytes: Vec<u8>,
        range: Range<usize>,
        loop_area: Option<LoopArea>,
    ) -> Result<Self, SoundDataError> {
        format.validate()?;
        let samples = range.len() / format.block_align();
        let range = range.start..range.start + samples * format.block_align();
        Ok(Self {
            format,
            parts: vec![Arc::new(Part { bytes, range })],
            total_samples: samples as u64,
            loop_area,
        })
    }

    /// 前奏と、その後に繰り返す部分をつなげます。`LoadSoundMem2`に当たります。
    ///
    /// それぞれのデータに書かれたループ範囲は使いません。
    ///
    /// # Errors
    ///
    /// 2つの形式が異なるときは[`SoundDataError::FormatMismatch`]。
    pub fn with_intro(intro: Self, repeat: Self) -> Result<Self, SoundDataError> {
        if !intro.format.is_compatible(&repeat.format) {
            return Err(SoundDataError::FormatMismatch);
        }
        Ok(Self {
            format: intro.format,
            total_samples: intro.total_samples + repeat.total_samples,
            loop_area: Some(LoopArea {
                start: Some(intro.total_samples),
                end: None,
            }),
            parts: [intro.parts, repeat.parts].concat(),
        })
    }

    /// データに書かれていたループ範囲を設定します。[`Self::loop_area`]で得られます。
    pub fn with_loop_area(self, area: LoopArea) -> Self {
        Self {
            loop_area: Some(area),
            ..self
        }
    }

    /// 音の形式を返します。
    pub fn format(&self) -> SoundFormat {
        self.format
    }

    /// 音の長さをサンプル数で返します。
    pub fn total_samples(&self) -> u64 {
        self.total_samples
    }

    /// 標本を並べたデータの各部分を、先頭から順に返す。
    pub(super) fn parts(&self) -> impl Iterator<Item = &[u8]> {
        self.parts
            .iter()
            .map(|part| &part.bytes[part.range.clone()])
    }

    /// データに書かれたループ範囲か、つなげた音の繰り返す範囲を返します。
    ///
    /// 範囲の終わりが音の長さを超えるときは、音の終わりまでとします。始まりが範囲の終わりより前に
    /// なければ、`None`を返します。
    pub fn loop_area(&self) -> Option<LoopArea> {
        self.loop_area.and_then(|area| area.fit(self.total_samples))
    }
}

impl fmt::Debug for PcmSound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PcmSound")
            .field("format", &self.format)
            .field("total_samples", &self.total_samples)
            .field("loop_area", &self.loop_area)
            .finish_non_exhaustive()
    }
}

impl SampleSource for PcmSound {
    fn format(&self) -> SoundFormat {
        self.format
    }

    fn total_samples(&self) -> u64 {
        self.total_samples
    }

    fn read(&mut self, position: u64, mut samples: &mut [f32]) {
        let sample_bytes = self.format.sample.bytes();
        let channels = usize::from(self.format.channels);
        let mut skip = usize::try_from(position)
            .unwrap_or(usize::MAX)
            .saturating_mul(self.format.block_align());
        for bytes in self.parts() {
            let Some(bytes) = bytes.get(skip..) else {
                skip -= bytes.len();
                continue;
            };
            skip = 0;
            let count = samples.len().min(bytes.len() / sample_bytes);
            debug_assert_eq!(count % channels, 0);
            let (now, rest) = samples.split_at_mut(count);
            self.format.sample.decode(bytes, now);
            samples = rest;
        }
        // 範囲は音の長さを超えない約束だが、超えた場合も前の値を残さない。
        samples.fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SampleFormat;

    fn mono(values: &[i16]) -> PcmSound {
        let bytes = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        PcmSound::new(SoundFormat::new(44100, 1, SampleFormat::I16), bytes).unwrap()
    }

    fn read(sound: &mut PcmSound, position: u64, count: usize) -> Vec<i16> {
        let mut samples = vec![9.0; count];
        sound.read(position, &mut samples);
        samples.iter().map(|v| (v * 32768.0) as i16).collect()
    }

    #[test]
    fn 識別子でwavファイルを見分ける() {
        for id in [b"RIFF", b"RF64"] {
            // 中身が壊れていても、WAVファイルとみなす。
            let bytes = [&id[..], &[0; 4], b"WAVE"].concat();
            assert!(PcmSound::is_wav(&bytes));
            assert!(!PcmSound::is_wav(&bytes[..11]));
        }
        for bytes in [
            &b""[..],
            b"RIFF\0\0\0\0WAVF",
            b"RIFX\0\0\0\0WAVE",
            b"OggS\0\0\0\0WAVE",
        ] {
            assert!(!PcmSound::is_wav(bytes));
        }
    }

    #[test]
    fn データに書かれた範囲を設定する() {
        let sound = mono(&[1, 2, 3, 4]).with_loop_area((1..3).into());
        assert_eq!(sound.loop_area(), Some((1..3).into()));
        // 終わりは音の長さに収め、空になる範囲は使わない。
        let sound = sound.with_loop_area((1..9).into());
        assert_eq!(sound.loop_area(), Some((1..4).into()));
        assert_eq!(sound.with_loop_area((4..9).into()).loop_area(), None);
    }

    #[test]
    fn 途中の位置から読む() {
        let mut sound = mono(&[1, 2, 3, 4]);
        assert_eq!(sound.total_samples(), 4);
        assert_eq!(read(&mut sound, 0, 4), [1, 2, 3, 4]);
        assert_eq!(read(&mut sound, 2, 2), [3, 4]);
        assert_eq!(read(&mut sound, 3, 3), [4, 0, 0]);
        assert_eq!(read(&mut sound, u64::MAX, 1), [0]);
    }

    #[test]
    fn 組の途中で終わるデータの端を捨てる() {
        let format = SoundFormat::new(8000, 2, SampleFormat::I16);
        for (length, samples) in [(0, 0), (3, 0), (4, 1), (7, 1), (8, 2)] {
            let sound = PcmSound::new(format, vec![0; length]).unwrap();
            assert_eq!(sound.total_samples(), samples, "{length}バイト");
        }
    }

    #[test]
    fn 前奏と繰り返す部分をつなげる() {
        let mut sound = PcmSound::with_intro(mono(&[1, 2, 3]), mono(&[4, 5])).unwrap();
        assert_eq!(sound.total_samples(), 5);
        assert_eq!(
            sound.loop_area(),
            Some(LoopArea {
                start: Some(3),
                end: None
            })
        );
        assert_eq!(read(&mut sound, 0, 5), [1, 2, 3, 4, 5]);
        assert_eq!(read(&mut sound, 1, 3), [2, 3, 4]);
        assert_eq!(read(&mut sound, 3, 2), [4, 5]);
        assert_eq!(read(&mut sound, 4, 1), [5]);
        // 端数を捨てたデータの後にも、正しくつながる。
        let bytes = vec![1, 0, 7];
        let format = SoundFormat::new(44100, 1, SampleFormat::I16);
        let odd = PcmSound::new(format, bytes).unwrap();
        let mut sound = PcmSound::with_intro(odd, mono(&[4, 5])).unwrap();
        assert_eq!(read(&mut sound, 0, 3), [1, 4, 5]);
        assert_eq!(read(&mut sound, 2, 1), [5]);
    }

    #[test]
    fn 配置の指定が結果に影響するときだけ違う形式とみなす() {
        for (channels, matches) in [(1, true), (2, true), (3, false)] {
            let sound = |channel_mask| {
                let format = SoundFormat {
                    channel_mask,
                    ..SoundFormat::new(44100, channels, SampleFormat::I16)
                };
                PcmSound::new(format, Vec::new()).unwrap()
            };
            for (intro, repeat) in [(0, 0x7), (0x7, 0)] {
                let result = PcmSound::with_intro(sound(intro), sound(repeat));
                assert_eq!(result.is_ok(), matches, "{channels}");
            }
        }
    }

    #[test]
    fn 形式の違う音をつなげない() {
        let other = |rate, channels, sample| {
            PcmSound::new(SoundFormat::new(rate, channels, sample), Vec::new()).unwrap()
        };
        for repeat in [
            other(22050, 1, SampleFormat::I16),
            other(44100, 2, SampleFormat::I16),
            other(44100, 1, SampleFormat::U8),
        ] {
            assert_eq!(
                PcmSound::with_intro(mono(&[1]), repeat).unwrap_err(),
                SoundDataError::FormatMismatch
            );
        }
    }

    #[test]
    fn 繰り返す部分が空ならループしない() {
        let sound = PcmSound::with_intro(mono(&[1]), mono(&[])).unwrap();
        assert_eq!(sound.loop_area(), None);
    }

    #[test]
    fn 書かれたループ範囲を音の長さに合わせる() {
        for (start, end, expected) in [
            (1, 3, Some(1..3)),
            (1, 4, Some(1..3)),
            (2, u64::MAX, Some(2..3)),
            (3, 4, None),
            (2, 2, None),
        ] {
            let mut sound = mono(&[1, 2, 3]);
            sound.loop_area = Some(LoopArea {
                start: Some(start),
                end: Some(end),
            });
            assert_eq!(
                sound.loop_area(),
                expected.map(LoopArea::from),
                "{start}..{end}"
            );
        }
    }

    #[test]
    fn 扱えない形式を拒否する() {
        let format = SoundFormat::new(44100, 9, SampleFormat::I16);
        assert_eq!(
            PcmSound::new(format, Vec::new()).unwrap_err(),
            SoundDataError::UnsupportedFormat {
                channels: 9,
                samples_per_sec: 44100
            }
        );
    }
}
