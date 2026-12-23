//! 標本を追加しながら再生するプレイヤー。

use std::collections::VecDeque;

use super::{level::gains, soft_sound::try_vec};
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
    /// 左右にまとめた、まだ使い終えていない標本。
    queue: VecDeque<[f32; 2]>,
    playing: bool,
    /// `queue`の先頭からの端数。出力のサンプリング周波数を分母とする。
    phase: u32,
    /// これまでに使い終えたサンプル数。
    consumed: u64,
    snapshots: VecDeque<Snapshot>,
}

impl SamplePlayer {
    pub(super) fn new(format: SoundFormat) -> Result<Self, SoundDataError> {
        format.validate()?;
        Ok(Self {
            format,
            queue: VecDeque::new(),
            playing: false,
            phase: 0,
            consumed: 0,
            snapshots: VecDeque::new(),
        })
    }

    /// 標本のデータを、[`Self::add`]に渡せる形に変換します。組の途中で終わる分は捨てます。
    ///
    /// # Errors
    ///
    /// - 形式を扱えないときは[`SoundDataError::UnsupportedFormat`]。
    /// - メモリが足りないときは[`SoundDataError::OutOfMemory`]。
    pub fn to_stereo(format: SoundFormat, bytes: &[u8]) -> Result<Vec<[f32; 2]>, SoundDataError> {
        format.validate()?;
        let channels = usize::from(format.channels);
        let gains = gains(&vec![0; channels], format.channel_mask, 0);
        let block_align = format.block_align();
        let mut frames = try_vec(bytes.len() / block_align, [0.0; 2])?;
        let mut samples = [0.0; super::MAX_CHANNELS];
        let samples = &mut samples[..channels];
        for (frame, bytes) in frames.iter_mut().zip(bytes.chunks_exact(block_align)) {
            format.sample.decode(bytes, samples);
            for (sample, gain) in samples.iter().zip(gains) {
                frame[0] += sample * gain[0];
                frame[1] += sample * gain[1];
            }
        }
        Ok(frames)
    }

    /// 扱う標本の形式を返します。
    pub fn format(&self) -> SoundFormat {
        self.format
    }

    /// 標本を追加します。`frames`は、[`Self::to_stereo`]で変換したものです。
    ///
    /// # Errors
    ///
    /// メモリが足りないときは[`SoundDataError::OutOfMemory`]。何も追加しません。
    pub fn add(&mut self, frames: &[[f32; 2]]) -> Result<(), SoundDataError> {
        self.queue
            .try_reserve(frames.len())
            .map_err(|_| SoundDataError::OutOfMemory)?;
        self.queue.extend(frames);
        Ok(())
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

    /// 再生を止め、追加した標本を捨てます。
    pub fn reset(&mut self) {
        self.playing = false;
        self.queue = VecDeque::new();
        self.phase = 0;
        self.consumed = 0;
        self.snapshots.clear();
    }

    /// まだ再生していないサンプル数を返します。
    ///
    /// `played`は、出力機器が再生し終えたフレームの数、`out_rate`は、出力のサンプリング周波数です。
    pub fn stock(&self, played: u64, out_rate: u32) -> SoftSoundPlayerStock {
        SoftSoundPlayerStock {
            samples: self.queue.len() as u64,
            sound_buffer_samples: self.consumed - self.played_samples(played, out_rate),
        }
    }

    /// 出力機器が`played`フレームを再生し終えた時点で、再生し終えたサンプル数。
    fn played_samples(&self, played: u64, out_rate: u32) -> u64 {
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
        let count = u64::try_from(phase / u128::from(out_rate.max(1))).unwrap_or(u64::MAX);
        snapshot.consumed.saturating_add(count).min(limit)
    }

    /// `output`に音を加え、標本を使い進める。`frame`は`output`の先頭のフレームの番号。
    pub(super) fn mix(&mut self, output: &mut [[f32; 2]], frame: u64, out_rate: u32) {
        if !self.playing || self.queue.is_empty() {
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
            let Some(&now) = self.queue.front() else {
                break;
            };
            // 次の標本がまだなければ、無音が続くものとする。
            let next = self.queue.get(1).copied().unwrap_or_default();
            let ratio = (f64::from(self.phase) / f64::from(out_rate)) as f32;
            for channel in 0..2 {
                output[channel] += now[channel] + (next[channel] - now[channel]) * ratio;
            }

            let phase = u64::from(self.phase) + u64::from(self.format.samples_per_sec);
            self.phase = (phase % u64::from(out_rate)) as u32;
            let count = usize::try_from(phase / u64::from(out_rate)).unwrap_or(usize::MAX);
            let count = count.min(self.queue.len());
            self.queue.drain(..count);
            self.consumed += count as u64;
        }
        if self.queue.is_empty() {
            // 次に追加する標本は、先頭から鳴らす。
            self.phase = 0;
        }
    }
}

#[cfg(test)]
mod tests;
