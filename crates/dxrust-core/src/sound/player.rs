//! 標本を追加しながら再生するプレイヤー。

use std::collections::VecDeque;

use super::{frames::StereoFrames, level::gains};
use crate::{SoundDataError, SoundFormat};

/// 残しておく記録の数。出力機器の遅れより長い間の記録があればよい。
const MAX_SNAPSHOTS: usize = 64;

/// プレイヤーに追加した標本のうち、まだ再生していない数です。
/// `GetStockDataLengthSoftSoundPlayer`で得られる2つの値に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SoftSoundPlayerStock {
    /// 出力機器にまだ渡していないサンプル数。`GetStockDataLengthSoftSoundPlayer`の戻り値に当たります。
    pub samples: u64,
    /// 出力機器に渡し、まだ再生し終えていないサンプル数。`SoundBufferStockSamples`に当たります。
    pub sound_buffer_samples: u64,
}

/// 混ぜ始める時点の記録。
#[derive(Debug, Clone, Copy)]
struct Snapshot {
    /// 出力フレームの番号。
    frame: u64,
    /// それまでに使い終えたサンプル数。
    consumed: u64,
    phase: u32,
}

/// 追加した標本を、順に再生するプレイヤーです。
///
/// 標本がなくなると無音になり、追加すると続けて再生します。[`Mixer::add_player`](crate::Mixer::add_player)で作ります。
#[derive(Debug)]
pub struct SamplePlayer {
    format: SoundFormat,
    /// 出力のサンプリング周波数。0ではない。
    out_rate: u32,
    /// 左右にまとめた、まだ使い終えていない標本。
    queue: StereoFrames,
    playing: bool,
    /// `queue`の先頭からの端数。出力のサンプリング周波数を分母とする。
    phase: u32,
    /// これまでに使い終えたサンプル数。
    consumed: u64,
    snapshots: VecDeque<Snapshot>,
}

impl SamplePlayer {
    pub(super) fn new(format: SoundFormat, out_rate: u32) -> Result<Self, SoundDataError> {
        format.validate()?;
        Ok(Self::empty(format, out_rate))
    }

    fn empty(format: SoundFormat, out_rate: u32) -> Self {
        Self {
            format,
            out_rate,
            queue: StereoFrames::default(),
            playing: false,
            phase: 0,
            consumed: 0,
            snapshots: VecDeque::new(),
        }
    }

    /// 標本のデータを、[`Self::add`]に渡せる形に変換します。組の途中で終わる分は捨てます。
    ///
    /// # Errors
    ///
    /// - 形式を扱えないときは[`SoundDataError::UnsupportedFormat`]。
    /// - メモリが足りないときは[`SoundDataError::OutOfMemory`]。
    pub fn to_stereo(format: SoundFormat, bytes: &[u8]) -> Result<StereoFrames, SoundDataError> {
        format.validate()?;
        let channels = usize::from(format.channels);
        let gains = gains(&vec![0; channels], format.channel_mask, 0);
        let block_align = format.block_align();
        let mut samples = [0.0; super::MAX_CHANNELS];
        let samples = &mut samples[..channels];
        StereoFrames::new(bytes.chunks_exact(block_align).map(|bytes| {
            let mut frame = [0.0; 2];
            format.sample.decode(bytes, samples);
            for (sample, gain) in samples.iter().zip(gains) {
                frame[0] += sample * gain[0];
                frame[1] += sample * gain[1];
            }
            frame
        }))
    }

    /// 扱う標本の形式を返します。
    pub fn format(&self) -> SoundFormat {
        self.format
    }

    /// 標本を追加します。`frames`は、[`Self::to_stereo`]で変換したものです。
    ///
    /// 標本を複製しないため、長い標本でも短い時間で終わります。
    ///
    /// # Errors
    ///
    /// メモリが足りないときは[`SoundDataError::OutOfMemory`]。何も追加しません。
    pub fn add(&mut self, frames: StereoFrames) -> Result<(), SoundDataError> {
        self.queue.append(frames)
    }

    /// 再生を始めます。止めたときの続きから再生します。
    pub fn start(&mut self) {
        self.playing = true;
    }

    /// 再生を止めます。追加した標本は残します。
    pub fn stop(&mut self) {
        self.playing = false;
    }

    /// 再生を始めているかを返します。標本がなくなって無音の間も`true`です。
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// 再生を止め、追加した標本を取り除きます。
    ///
    /// 戻り値は、戻す前のプレイヤーです。長い標本の解放には時間がかかるため、ミキサーのロックを手放してから破棄します。
    #[must_use = "ミキサーのロックを手放してから破棄してください"]
    pub fn reset(&mut self) -> Self {
        std::mem::replace(self, Self::empty(self.format, self.out_rate))
    }

    /// まだ再生していないサンプル数を返します。
    ///
    /// `played`は、出力機器が再生し終えたフレームの数です。
    pub fn stock(&self, played: u64) -> SoftSoundPlayerStock {
        SoftSoundPlayerStock {
            samples: self.queue.len() as u64,
            sound_buffer_samples: self.consumed - self.played_samples(played),
        }
    }

    /// 出力機器が`played`フレームを再生し終えた時点で、再生し終えたサンプル数。
    fn played_samples(&self, played: u64) -> u64 {
        let next = self
            .snapshots
            .partition_point(|snapshot| snapshot.frame <= played);
        // 次の記録までに使った分を超えない。途中で標本がなくなったか、止めたときに起きる。
        let limit = self
            .snapshots
            .get(next)
            .map_or(self.consumed, |snapshot| snapshot.consumed);
        let Some(snapshot) = next.checked_sub(1).map(|index| self.snapshots[index]) else {
            return limit;
        };
        let phase = u128::from(played - snapshot.frame) * u128::from(self.format.samples_per_sec)
            + u128::from(snapshot.phase);
        let count = u64::try_from(phase / u128::from(self.out_rate)).unwrap_or(u64::MAX);
        snapshot.consumed.saturating_add(count).min(limit)
    }

    /// `output`に音を加え、標本を使い進める。`frame`は`output`の先頭のフレームの番号。
    pub(super) fn mix(&mut self, output: &mut [[f32; 2]], frame: u64) {
        if !self.playing || self.queue.len() == 0 {
            return;
        }
        if self.snapshots.len() == MAX_SNAPSHOTS {
            self.snapshots.pop_front();
        }
        self.snapshots.push_back(Snapshot {
            frame,
            consumed: self.consumed,
            phase: self.phase,
        });
        for output in output {
            let [Some(now), next] = self.queue.first_two() else {
                break;
            };
            // 次の標本がまだなければ、無音が続くものとする。
            let next = next.unwrap_or_default();
            let ratio = (f64::from(self.phase) / f64::from(self.out_rate)) as f32;
            for channel in 0..2 {
                output[channel] += now[channel] + (next[channel] - now[channel]) * ratio;
            }

            let phase = u64::from(self.phase) + u64::from(self.format.samples_per_sec);
            self.phase = (phase % u64::from(self.out_rate)) as u32;
            let count = usize::try_from(phase / u64::from(self.out_rate)).unwrap_or(usize::MAX);
            self.consumed += self.queue.advance(count) as u64;
        }
        if self.queue.len() == 0 {
            // 次に追加する標本は、先頭から鳴らす。
            self.phase = 0;
        }
    }
}

#[cfg(test)]
mod tests;
