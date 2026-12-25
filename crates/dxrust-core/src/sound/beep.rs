//! ビープ音。

use std::{f64::consts::TAU, ops::RangeInclusive};

use crate::Error;

const FREQUENCIES: RangeInclusive<u32> = 1..=22050;

/// 始まりと終わりで、雑音が出ないように音量を変える時間(秒)。
const FADE_SECONDS: f32 = 0.005;

/// 鳴らし続ける正弦波。
pub(super) struct Beep {
    frequency: u32,
    playing: bool,
    /// 0から1までの音量。鳴らす間は1に、止めた後は0に向けて変える。
    level: f32,
    /// 1周期を1とする、波の中の位置。
    phase: f64,
}

impl Default for Beep {
    fn default() -> Self {
        Self {
            // 原典の既定値。
            frequency: 1500,
            playing: false,
            level: 0.0,
            phase: 0.0,
        }
    }
}

impl Beep {
    pub(super) fn set_frequency(&mut self, frequency: u32) -> Result<(), Error> {
        if !FREQUENCIES.contains(&frequency) {
            return Err(Error::invalid_argument(
                "frequency",
                "1から22050までにしてください",
            ));
        }
        self.frequency = frequency;
        Ok(())
    }

    pub(super) fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    /// `output`に音を加える。
    pub(super) fn mix(&mut self, output: &mut [[f32; 2]], out_rate: u32) {
        let fade = 1.0 / (FADE_SECONDS * out_rate as f32);
        for output in output {
            if !self.playing && self.level == 0.0 {
                self.phase = 0.0;
                return;
            }
            let target = if self.playing { fade } else { -fade };
            let sample = (self.phase * TAU).sin() as f32 * self.level;
            output[0] += sample;
            output[1] += sample;
            self.level = (self.level + target).clamp(0.0, 1.0);
            self.phase = (self.phase + f64::from(self.frequency) / f64::from(out_rate)).fract();
        }
    }
}

#[cfg(test)]
mod tests;
