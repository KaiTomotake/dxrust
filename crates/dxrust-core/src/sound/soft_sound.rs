//! メモリ上で標本を操作できる音。

use std::io::{self, Write};

use super::{fft, resample::resample, stretch::time_stretch, wav};
use crate::{Error, PcmSound, SampleFormat, SoundDataError, SoundFormat};

/// `len`個の`value`を並べる。メモリが足りなければ`Error`を返す。
pub(super) fn try_vec<T: Clone>(len: usize, value: T) -> Result<Vec<T>, SoundDataError> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(len)
        .map_err(|_| SoundDataError::OutOfMemory)?;
    values.resize(len, value);
    Ok(values)
}

/// `sample_num`組の標本のバイト数。`usize`に収まらなければ、メモリに置けないものとする。
fn byte_len(format: &SoundFormat, sample_num: u64) -> Result<usize, SoundDataError> {
    usize::try_from(sample_num)
        .ok()
        .and_then(|num| num.checked_mul(format.block_align()))
        .ok_or(SoundDataError::OutOfMemory)
}

/// 標本を読み書きできる音です。DxLibのソフトウエアサウンドハンドルに当たります。
///
/// メモリ上のデータなので、音を出力する機器や、ライブラリの初期化がなくても使えます。再生するときは、
/// `dxrust`の`Dx::load_sound_mem_from_soft_sound`か`SoftSoundPlayer`に渡します。
///
/// 位置と長さは、すべてのチャンネルの標本を1組として数えます。
///
/// ```
/// use dxrust_core::{SampleFormat, SoftSound, SoundFormat};
///
/// # fn main() -> Result<(), dxrust_core::Error> {
/// // 1秒間の、440Hzの音を作る。
/// let format = SoundFormat::new(44100, 2, SampleFormat::I16);
/// let mut sound = SoftSound::new(format, 44100)?;
/// for position in 0..sound.sample_num() {
///     let angle = position as f32 * 440.0 * std::f32::consts::TAU / 44100.0;
///     sound.write_data_f(position, 0, angle.sin() * 0.5)?;
///     sound.write_data_f(position, 1, angle.cos() * 0.5)?;
/// }
///
/// // 音程を変えずに、長さを2倍にする。
/// let mut slow = SoftSound::new(format, 88200)?;
/// sound.write_time_stretch(&mut slow)?;
/// # Ok(())
/// # }
/// ```
#[doc(alias = "MakeSoftSoundCustom")]
#[doc(alias = "DeleteSoftSound")]
#[derive(Clone, PartialEq, Eq)]
pub struct SoftSound {
    format: SoundFormat,
    /// 長さは、`format.block_align()`の倍数。
    bytes: Vec<u8>,
}

impl std::fmt::Debug for SoftSound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SoftSound")
            .field("format", &self.format)
            .field("sample_num", &self.sample_num())
            .finish_non_exhaustive()
    }
}

/// 音を作り、保存する関数です。
impl SoftSound {
    /// 指定した形式と長さの、無音の音を作ります。`MakeSoftSoundCustom`、`MakeSoftSound2Ch16Bit44KHz`などに当たります。
    ///
    /// `MakeSoftSound`のように、ほかの音と同じ形式にするときは、[`Self::format`]の値を渡します。
    ///
    /// # Errors
    ///
    /// - 形式を扱えないときは[`SoundDataError::UnsupportedFormat`]。
    /// - メモリが足りないときは[`SoundDataError::OutOfMemory`]。
    #[doc(alias = "MakeSoftSound")]
    pub fn new(format: SoundFormat, sample_num: u64) -> Result<Self, SoundDataError> {
        format.validate()?;
        let len = byte_len(&format, sample_num)?;
        let silence = if format.sample == SampleFormat::U8 {
            128
        } else {
            0
        };
        Ok(Self {
            format,
            bytes: try_vec(len, silence)?,
        })
    }

    /// 読み込んだ音の標本を複製して作ります。ループ範囲は引き継ぎません。
    ///
    /// # Errors
    ///
    /// メモリが足りないときは[`SoundDataError::OutOfMemory`]。
    pub fn from_pcm(sound: &PcmSound) -> Result<Self, SoundDataError> {
        let format = sound.format();
        // 1つのデータを何度もつなげた音では、実際のメモリより長くなりうる。
        let len = byte_len(&format, sound.total_samples())?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len)
            .map_err(|_| SoundDataError::OutOfMemory)?;
        sound.parts().for_each(|part| bytes.extend_from_slice(part));
        Ok(Self { format, bytes })
    }

    /// 標本を複製して、再生できる音を作ります。
    ///
    /// # Errors
    ///
    /// メモリが足りないときは[`SoundDataError::OutOfMemory`]。
    pub fn to_pcm(&self) -> Result<PcmSound, SoundDataError> {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(self.bytes.len())
            .map_err(|_| SoundDataError::OutOfMemory)?;
        bytes.extend_from_slice(&self.bytes);
        PcmSound::new(self.format, bytes)
    }

    /// WAVファイルの形式で書き込みます。
    ///
    /// 4ギガバイトを超えるときはRF64の形式にします。
    ///
    /// # Errors
    ///
    /// `writer`のエラーをそのまま返します。
    pub fn write_wav(&self, writer: &mut impl Write) -> io::Result<()> {
        writer.write_all(&wav::header(&self.format, self.bytes.len() as u64))?;
        writer.write_all(&self.bytes)?;
        writer.write_all(&[0][..self.bytes.len() % 2])
    }

    /// 音の形式を返します。`GetSoftSoundFormat`に当たります。
    #[doc(alias = "GetSoftSoundFormat")]
    pub fn format(&self) -> SoundFormat {
        self.format
    }

    /// 音の長さをサンプル数で返します。`GetSoftSoundSampleNum`に当たります。
    #[doc(alias = "GetSoftSoundSampleNum")]
    pub fn sample_num(&self) -> u64 {
        (self.bytes.len() / self.format.block_align()) as u64
    }
}

/// 標本を読み書きする関数です。
///
/// `channel`は、左が0、右が1です。3チャンネル以上の音では、音声ファイルでの並び順の番号です。
///
/// どの関数も、位置が音の長さ以上のときは[`SoundDataError::PositionOutOfRange`]、チャンネルがないときは
/// [`SoundDataError::ChannelNotFound`]を返します。
impl SoftSound {
    /// `position`番目の組のうち、`channel`の標本が占める範囲。
    fn range(
        &self,
        position: u64,
        channel: usize,
    ) -> Result<std::ops::Range<usize>, SoundDataError> {
        let total = self.sample_num();
        if position >= total {
            return Err(SoundDataError::PositionOutOfRange { position, total });
        }
        let channels = usize::from(self.format.channels);
        if channel >= channels {
            return Err(SoundDataError::ChannelNotFound { channel, channels });
        }
        let bytes = self.format.sample.bytes();
        // 音の長さより小さいので、`usize`に収まる。
        let start = position as usize * self.format.block_align() + channel * bytes;
        Ok(start..start + bytes)
    }

    /// 標本を整数で読みます。`ReadSoftSoundData`に当たります。
    ///
    /// 整数の形式では、格納されている値をそのまま返します。範囲は、8ビットでは0から255まで(128が無音)、
    /// 16ビットでは-32768から32767までです。浮動小数点数の形式では、32768を掛けて最も近い整数に丸め、
    /// `i32`で表せる範囲に収めます。非数は0とします。
    ///
    /// # Errors
    ///
    /// 位置が範囲にないときと、チャンネルがないとき。
    #[doc(alias = "ReadSoftSoundData")]
    pub fn read_data(&self, position: u64, channel: usize) -> Result<i32, SoundDataError> {
        let range = self.range(position, channel)?;
        Ok(self.format.sample.read_i32(&self.bytes[range]))
    }

    /// 標本を、-1から1までを基準とする値で読みます。`ReadSoftSoundDataF`に当たります。
    ///
    /// 浮動小数点数の形式では、1を超える値もそのまま返します。無限大と非数、`f32`で表せない
    /// 大きさの値は0とします。
    ///
    /// # Errors
    ///
    /// 位置が範囲にないときと、チャンネルがないとき。
    #[doc(alias = "ReadSoftSoundDataF")]
    pub fn read_data_f(&self, position: u64, channel: usize) -> Result<f32, SoundDataError> {
        let range = self.range(position, channel)?;
        let mut sample = [0.0];
        self.format.sample.decode(&self.bytes[range], &mut sample);
        Ok(sample[0])
    }

    /// 標本を整数で書き込みます。`WriteSoftSoundData`に当たります。
    ///
    /// 値の単位は[`Self::read_data`]と同じです。整数の形式では、表せる範囲に収めます。
    ///
    /// # Errors
    ///
    /// 位置が範囲にないときと、チャンネルがないとき。
    #[doc(alias = "WriteSoftSoundData")]
    pub fn write_data(
        &mut self,
        position: u64,
        channel: usize,
        value: i32,
    ) -> Result<(), SoundDataError> {
        let range = self.range(position, channel)?;
        self.format.sample.write_i32(&mut self.bytes[range], value);
        Ok(())
    }

    /// 標本を、-1から1までを基準とする値で書き込みます。`WriteSoftSoundDataF`に当たります。
    ///
    /// 整数の形式では、最も近い値に丸め、表せる範囲に収めます。非数は無音とします。
    /// 浮動小数点数の形式では、非数や無限大もそのまま書き込みます。
    ///
    /// # Errors
    ///
    /// 位置が範囲にないときと、チャンネルがないとき。
    #[doc(alias = "WriteSoftSoundDataF")]
    pub fn write_data_f(
        &mut self,
        position: u64,
        channel: usize,
        value: f32,
    ) -> Result<(), SoundDataError> {
        let range = self.range(position, channel)?;
        self.format.sample.write_f32(&mut self.bytes[range], value);
        Ok(())
    }

    /// すべての標本を、格納されている形のまま返します。`GetSoftSoundDataImage`に当たります。
    ///
    /// 標本は、位置の順に、同じ位置の中ではチャンネルの順に並びます。値はリトルエンディアンです。
    #[doc(alias = "GetSoftSoundDataImage")]
    pub fn data_image(&self) -> &[u8] {
        &self.bytes
    }

    /// すべての標本を、書き換えられる形で返します。並び方は[`Self::data_image`]と同じです。
    #[doc(alias = "GetSoftSoundDataImage")]
    pub fn data_image_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }
}

/// 波形を変換し、解析する関数です。
impl SoftSound {
    /// 音程を変えずに、長さを`dest`に合わせた波形を書き込みます。`WriteTimeStretchSoftSoundData`に当たります。
    ///
    /// 波形の周期を探し、5ミリ秒から20ミリ秒までの長さの波形を、加えるか取り除きます。長さを大きく変えると、
    /// 音質が下がります。終わりの20ミリ秒ほどは、無音になることがあります。
    /// 2倍を超えて長くすると、その部分も長くなります。
    /// 計算は32ビットの浮動小数点数で行います。
    ///
    /// # Errors
    ///
    /// - `dest`の形式が異なるときは[`SoundDataError::FormatMismatch`]。
    /// - メモリが足りないときは[`SoundDataError::OutOfMemory`]。
    #[doc(alias = "WriteTimeStretchSoftSoundData")]
    pub fn write_time_stretch(&self, dest: &mut Self) -> Result<(), SoundDataError> {
        self.convert(dest, |channels, len| {
            time_stretch(channels, len, self.format.samples_per_sec)
        })
    }

    /// 音程とともに、長さを`dest`に合わせた波形を書き込みます。`WritePitchShiftSoftSoundData`に当たります。
    ///
    /// 長さを半分にすると、音程は1オクターブ上がります。長さを変えずに音程だけを変えるときは、
    /// [`Self::write_time_stretch`]で長さを変えた波形を渡します。計算は32ビットの浮動小数点数で行います。
    ///
    /// 1つの標本の計算に100個以上の標本を使うため、数分の音では何秒もかかることがあります。
    ///
    /// # Errors
    ///
    /// [`Self::write_time_stretch`]と同じです。
    #[doc(alias = "WritePitchShiftSoftSoundData")]
    pub fn write_pitch_shift(&self, dest: &mut Self) -> Result<(), SoundDataError> {
        self.convert(dest, |channels, len| {
            channels
                .iter()
                .map(|samples| resample(samples, len))
                .collect()
        })
    }

    /// 各チャンネルの標本に`f`を適用し、結果を`dest`に書き込む。`f`は、渡した長さの標本を返す。
    fn convert(
        &self,
        dest: &mut Self,
        f: impl FnOnce(Vec<Vec<f32>>, usize) -> Result<Vec<Vec<f32>>, SoundDataError>,
    ) -> Result<(), SoundDataError> {
        if !self.format.is_compatible(&dest.format) {
            return Err(SoundDataError::FormatMismatch);
        }
        if self.bytes.len() == dest.bytes.len() {
            dest.bytes.copy_from_slice(&self.bytes);
            return Ok(());
        }
        let count = usize::from(self.format.channels);
        let block_align = self.format.block_align();
        let mut channels = Vec::new();
        for _ in 0..count {
            channels.push(try_vec(self.bytes.len() / block_align, 0.0)?);
        }
        let mut frame = [0.0; super::MAX_CHANNELS];
        let frame = &mut frame[..count];
        for (index, bytes) in self.bytes.chunks_exact(block_align).enumerate() {
            self.format.sample.decode(bytes, frame);
            for (channel, sample) in channels.iter_mut().zip(&*frame) {
                channel[index] = *sample;
            }
        }
        let channels = f(channels, dest.bytes.len() / block_align)?;
        for (index, bytes) in dest.bytes.chunks_exact_mut(block_align).enumerate() {
            for (sample, channel) in frame.iter_mut().zip(&channels) {
                *sample = channel[index];
            }
            self.format.sample.encode(frame, bytes);
        }
        Ok(())
    }

    /// 音の一部を高速フーリエ変換し、周波数ごとの振幅を`buffer`に書き込みます。`GetFFTVibrationSoftSound`に当たります。
    ///
    /// `position`から`sample_num`個の標本を使います。`channel`が`None`なら、すべてのチャンネルの平均を使います。
    ///
    /// `buffer`には、0Hzからサンプリング周波数の半分までを等分した範囲ごとに、振幅の平均が入ります。
    /// `buffer`の長さが`sample_num / 2`なら、`i`番目は`サンプリング周波数 * i / sample_num`Hzの振幅です。
    /// 振幅が1の正弦波は、その周波数で1になります。ただし、0Hz(直流)は2倍の値になります。
    ///
    /// 音の終わりまでの標本が足りないときは、足りるようになるまで、使う数を半分にしていきます。
    ///
    /// # Errors
    ///
    /// - `sample_num`が、16から65536までの2のべき乗でないときは[`Error::InvalidArgument`]。
    /// - 音の終わりまでの標本が16個より少ないときも[`Error::InvalidArgument`]。
    /// - チャンネルがないときは[`SoundDataError::ChannelNotFound`]。
    #[doc(alias = "GetFFTVibrationSoftSound")]
    pub fn fft_vibration(
        &self,
        channel: Option<usize>,
        position: u64,
        sample_num: usize,
        buffer: &mut [f32],
    ) -> Result<(), Error> {
        let spectrum = self.spectrum(channel, position, sample_num)?;
        fft::average_into(
            |index| spectrum[index][0].hypot(spectrum[index][1]),
            spectrum.len(),
            buffer,
        );
        Ok(())
    }

    /// 音の一部を高速フーリエ変換し、周波数ごとの成分の実部と虚部を書き込みます。`GetFFTVibrationSoftSoundBase`に当たります。
    ///
    /// 引数と値の大きさは[`Self::fft_vibration`]と同じです。`position`で最大になる余弦波は実部が正に、
    /// `position`で0から増える正弦波は虚部が負になります。
    ///
    /// # Errors
    ///
    /// - `real_buffer`と`imag_buffer`の長さが異なるときは[`Error::InvalidArgument`]。
    /// - ほかは[`Self::fft_vibration`]と同じです。
    #[doc(alias = "GetFFTVibrationSoftSoundBase")]
    pub fn fft_vibration_base(
        &self,
        channel: Option<usize>,
        position: u64,
        sample_num: usize,
        real_buffer: &mut [f32],
        imag_buffer: &mut [f32],
    ) -> Result<(), Error> {
        if real_buffer.len() != imag_buffer.len() {
            return Err(Error::invalid_argument(
                "imag_buffer",
                "real_bufferと同じ長さにしてください",
            ));
        }
        let spectrum = self.spectrum(channel, position, sample_num)?;
        for (part, buffer) in [real_buffer, imag_buffer].into_iter().enumerate() {
            fft::average_into(|index| spectrum[index][part], spectrum.len(), buffer);
        }
        Ok(())
    }

    fn spectrum(
        &self,
        channel: Option<usize>,
        position: u64,
        mut sample_num: usize,
    ) -> Result<Vec<[f64; 2]>, Error> {
        if !sample_num.is_power_of_two() || !fft::SAMPLE_NUM.contains(&sample_num) {
            return Err(Error::invalid_argument(
                "sample_num",
                "16から65536までの2のべき乗にしてください",
            ));
        }
        let channels = usize::from(self.format.channels);
        if let Some(channel) = channel.filter(|&channel| channel >= channels) {
            return Err(SoundDataError::ChannelNotFound { channel, channels }.into());
        }
        let rest = self.sample_num().saturating_sub(position);
        while sample_num as u64 > rest {
            sample_num /= 2;
        }
        if !fft::SAMPLE_NUM.contains(&sample_num) {
            return Err(Error::invalid_argument(
                "position",
                "音の終わりまでに、16個以上の標本が必要です",
            ));
        }

        let block_align = self.format.block_align();
        let start = position as usize * block_align;
        let mut frame = [0.0; super::MAX_CHANNELS];
        let frame = &mut frame[..channels];
        let samples: Vec<f64> = self.bytes[start..start + sample_num * block_align]
            .chunks_exact(block_align)
            .map(|bytes| {
                self.format.sample.decode(bytes, frame);
                match channel {
                    Some(channel) => frame[channel].into(),
                    None => frame.iter().copied().map(f64::from).sum::<f64>() / channels as f64,
                }
            })
            .collect();
        Ok(fft::spectrum(&samples))
    }
}

#[cfg(test)]
mod tests;
