use crate::{SoundDataError, sound::MAX_CHANNELS};

/// 標本1つの形式です。値はリトルエンディアンで並びます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SampleFormat {
    /// 符号なし8ビット整数。128が無音です。
    U8,
    /// 符号付き16ビット整数。
    I16,
    /// 符号付き24ビット整数。3バイトで表します。
    I24,
    /// 符号付き32ビット整数。
    I32,
    /// 32ビット浮動小数点数。-1から1までが、割れずに鳴る範囲です。
    F32,
    /// 64ビット浮動小数点数。範囲は[`Self::F32`]と同じです。
    F64,
}

impl SampleFormat {
    /// 標本1つのバイト数を返します。
    pub const fn bytes(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::I16 => 2,
            Self::I24 => 3,
            Self::I32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }

    /// `bytes`の標本を、-1から1までを基準とする値に変換します。長さは`samples`に合わせてください。
    pub(crate) fn decode(self, bytes: &[u8], samples: &mut [f32]) {
        fn each<const N: usize>(bytes: &[u8], samples: &mut [f32], f: impl Fn([u8; N]) -> f32) {
            let (bytes, _) = bytes.as_chunks::<N>();
            for (sample, bytes) in samples.iter_mut().zip(bytes) {
                *sample = f(*bytes);
            }
        }
        // 24ビットを超える整数は、`f32`に丸めてから縮める。2のべき乗で割るため、誤差は増えない。
        match self {
            Self::U8 => each(bytes, samples, |[b]| (f32::from(b) - 128.0) / 128.0),
            Self::I16 => each(bytes, samples, |b| {
                f32::from(i16::from_le_bytes(b)) / 32768.0
            }),
            Self::I24 => each(bytes, samples, |[a, b, c]| {
                i32::from_le_bytes([0, a, b, c]) as f32 / 2_147_483_648.0
            }),
            Self::I32 => each(bytes, samples, |b| {
                i32::from_le_bytes(b) as f32 / 2_147_483_648.0
            }),
            Self::F32 => each(bytes, samples, |b| finite(f32::from_le_bytes(b))),
            Self::F64 => each(bytes, samples, |b| finite(f64::from_le_bytes(b) as f32)),
        }
    }
}

/// 無限大と非数が、混ぜた音の全体に広がるのを防ぐ。
fn finite(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

/// 音のデータの形式です。DxLibで使う`WAVEFORMATEX`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SoundFormat {
    /// サンプリング周波数(Hz)。
    pub samples_per_sec: u32,
    /// チャンネルの数。1から8までです。
    pub channels: u16,
    /// 標本1つの形式。
    pub sample: SampleFormat,
    /// 各チャンネルのスピーカーの位置。`WAVEFORMATEXTENSIBLE`の`dwChannelMask`と同じ値です。
    ///
    /// 3チャンネル以上の音をステレオにまとめるときに使います。0なら、チャンネルの数ごとの標準の配置とします。
    pub channel_mask: u32,
}

impl SoundFormat {
    /// 標準の配置の形式を作ります。
    pub const fn new(samples_per_sec: u32, channels: u16, sample: SampleFormat) -> Self {
        Self {
            samples_per_sec,
            channels,
            sample,
            channel_mask: 0,
        }
    }

    /// 同時に鳴る標本の1組のバイト数を返します。
    pub fn block_align(&self) -> usize {
        self.sample.bytes() * usize::from(self.channels)
    }

    pub(crate) fn validate(&self) -> Result<(), SoundDataError> {
        if (1..=MAX_CHANNELS).contains(&usize::from(self.channels)) && self.samples_per_sec > 0 {
            Ok(())
        } else {
            Err(SoundDataError::UnsupportedFormat {
                channels: self.channels,
                samples_per_sec: self.samples_per_sec,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn assert_decode(format: SampleFormat, bytes: &[u8], expected: &[f32]) {
        let mut samples = vec![9.0; expected.len()];
        format.decode(bytes, &mut samples);
        assert_eq!(samples, expected, "{format:?}");
    }

    #[test]
    fn 整数の標本を変換する() {
        assert_decode(
            SampleFormat::U8,
            &[0, 128, 192, 255],
            &[-1.0, 0.0, 0.5, 127.0 / 128.0],
        );
        assert_decode(
            SampleFormat::I16,
            &[0x00, 0x80, 0x00, 0x00, 0x00, 0x40, 0xFF, 0x7F],
            &[-1.0, 0.0, 0.5, 32767.0 / 32768.0],
        );
        assert_decode(
            SampleFormat::I24,
            &[0, 0, 0x80, 0, 0, 0, 0, 0, 0x40, 1, 0, 0, 0xFF, 0xFF, 0xFF],
            &[-1.0, 0.0, 0.5, 1.0 / 8_388_608.0, -1.0 / 8_388_608.0],
        );
        assert_decode(
            SampleFormat::I32,
            &[0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0x40, 1, 0, 0, 0],
            &[-1.0, 0.0, 0.5, 1.0 / 2_147_483_648.0],
        );
    }

    #[test]
    fn 浮動小数点の標本を変換する() {
        let values = [0.25_f32, -2.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_decode(SampleFormat::F32, &bytes, &[0.25, -2.0, 0.0, 0.0, 0.0]);
        // 最後の値は`f32`で表せる範囲を超える。
        let values = [0.25_f64, -2.0, f64::NAN, 1e300];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_decode(SampleFormat::F64, &bytes, &[0.25, -2.0, 0.0, 0.0]);
    }

    #[test]
    fn 一組のバイト数を求める() {
        for (sample, bytes) in [
            (SampleFormat::U8, 1),
            (SampleFormat::I16, 2),
            (SampleFormat::I24, 3),
            (SampleFormat::I32, 4),
            (SampleFormat::F32, 4),
            (SampleFormat::F64, 8),
        ] {
            assert_eq!(SoundFormat::new(44100, 6, sample).block_align(), bytes * 6);
        }
    }

    #[test]
    fn 扱える範囲を確かめる() {
        let format = |samples_per_sec, channels| {
            SoundFormat::new(samples_per_sec, channels, SampleFormat::I16)
        };
        for valid in [format(1, 1), format(u32::MAX, 8)] {
            assert_eq!(valid.validate(), Ok(()));
        }
        for (samples_per_sec, channels) in [(0, 1), (44100, 0), (44100, 9)] {
            assert_eq!(
                format(samples_per_sec, channels).validate(),
                Err(SoundDataError::UnsupportedFormat {
                    channels,
                    samples_per_sec
                })
            );
        }
    }
}
