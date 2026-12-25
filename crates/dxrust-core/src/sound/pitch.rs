//! 音程と長さの変更。

use super::{
    PcmSound,
    SampleFormat,
    SampleSource,
    SoftSound,
    SoundDataError,
    SoundFormat,
    loop_area::LoopArea,
};
use crate::Error;

/// 一度に上げる音程の上限。これより上げるときは、何度かに分ける。原典と同じ。
const MAX_STEP: f64 = 2.0;

/// 音程の倍率の上限。10オクターブ。
const MAX_PITCH_RATIO: f64 = 1024.0;

/// 音程の差(セント)を、周波数の倍率に変換します。1200セントが1オクターブです。
pub fn pitch_ratio(cents: f32) -> f64 {
    2_f64.powf(f64::from(cents) / 1200.0)
}

/// 音程を`pitch_ratio`倍に、長さを`length_ratio`倍に変えた音と、それに合わせて変えたループ範囲を返します。
///
/// 標本は32ビットの浮動小数点数になります。
/// `area`は、元の音での範囲です。
///
/// # Errors
///
/// - `pitch_ratio`が0より大きく1024以下(10オクターブ)でないときと、`length_ratio`が0より大きい有限の値でないときは
///   [`Error::InvalidArgument`]。
/// - `area`が元の音の長さに合わないときは、[`Mixer::set_loop_area`](crate::Mixer::set_loop_area)と同じエラー。
/// - メモリが足りないときは[`SoundDataError::OutOfMemory`]。
pub fn change_pitch(
    sound: &PcmSound,
    area: LoopArea,
    pitch_ratio: f64,
    length_ratio: f64,
) -> Result<(PcmSound, LoopArea), Error> {
    if !(pitch_ratio > 0.0 && pitch_ratio <= MAX_PITCH_RATIO) {
        return Err(Error::invalid_argument(
            "pitch_ratio",
            "0より大きく1024以下にしてください",
        ));
    }
    if !(length_ratio > 0.0 && length_ratio.is_finite()) {
        return Err(Error::invalid_argument(
            "length_ratio",
            "0より大きい有限の値にしてください",
        ));
    }
    let total = sound.total_samples();
    area.validate(total)?;
    let mut samples = to_f32(sound.clone())?;
    // 音が消えないように、少なくとも1つの標本を残す。
    let scaled = |ratio: f64| ((total as f64 * ratio) as u64).max(total.min(1));

    let mut rest = pitch_ratio;
    while rest > MAX_STEP {
        shift(&mut samples, scaled(MAX_STEP))?;
        rest /= MAX_STEP;
    }
    shift(&mut samples, scaled(rest))?;

    let mut stretched = SoftSound::new(samples.format(), scaled(length_ratio))?;
    samples.write_time_stretch(&mut stretched)?;
    let total = [total, stretched.sample_num()];
    Ok((stretched.to_pcm()?, scale_area(area, total)))
}

/// 標本を32ビットの浮動小数点数に変換する。
fn to_f32(mut sound: PcmSound) -> Result<SoftSound, SoundDataError> {
    let format = SoundFormat {
        sample: SampleFormat::F32,
        ..sound.format()
    };
    let mut dest = SoftSound::new(format, sound.total_samples())?;
    let mut samples = [0.0_f32; 1024];
    let frames = samples.len() / usize::from(format.channels);
    let samples = &mut samples[..frames * usize::from(format.channels)];
    for (index, bytes) in dest
        .data_image_mut()
        .chunks_mut(frames * format.block_align())
        .enumerate()
    {
        let (bytes, _) = bytes.as_chunks_mut::<4>();
        let samples = &mut samples[..bytes.len()];
        sound.read(index as u64 * frames as u64, samples);
        for (bytes, sample) in bytes.iter_mut().zip(samples) {
            *bytes = sample.to_le_bytes();
        }
    }
    Ok(dest)
}

/// 音程を保って長さを`len`に変えた後、速く、または遅く再生して元の長さに戻し、音程を変える。
fn shift(samples: &mut SoftSound, len: u64) -> Result<(), SoundDataError> {
    let mut stretched = SoftSound::new(samples.format(), len)?;
    samples.write_time_stretch(&mut stretched)?;
    stretched.write_pitch_shift(samples)
}

/// 長さが`from`の音の範囲を、長さが`to`の音の、空ではない範囲に変える。
fn scale_area(area: LoopArea, [from, to]: [u64; 2]) -> LoopArea {
    let scale = |position: u64| {
        let scaled = u128::from(position) * u128::from(to) / u128::from(from.max(1));
        // 元の範囲は音の長さに収まっているので、`to`を超えない。
        scaled as u64
    };
    let start = area.start.map(scale);
    let end = area
        .end
        .map(|end| scale(end).max(start.unwrap_or(0) + 1).min(to));
    LoopArea { start, end }
}

#[cfg(test)]
mod tests;
