//! 3D音響の残響の計算。

mod param;

use self::param::{
    DEFAULT_POSITION,
    DEFAULT_POSITION_MATRIX,
    MAX_DECAY_TIME,
    MAX_REFLECTIONS_DELAY,
    MAX_REVERB_DELAY,
};
pub use self::param::{ReverbPreset, SoundReverbParam};
use crate::Error;

/// デシベルを振幅の倍率に変換する。
fn amplitude(decibels: f64) -> f64 {
    if decibels <= -100.0 {
        0.0
    } else {
        10_f64.powf(decibels / 20.0)
    }
}

/// 後部残響の、遅延線の数。
const LINES: usize = 8;

/// `LINES`の平方根。
const SQRT_LINES: f32 = 2.0 * std::f32::consts::SQRT_2;

/// 遅延線の長さ(ミリ秒)。部屋の大きさと密度が最大のときの値。周期が重ならないように、比を簡単な整数にしない。
const LINE_MILLIS: [f64; LINES] = [23.1, 26.7, 29.9, 33.7, 37.3, 41.1, 44.9, 47.9];

/// 密度が最小のときに、遅延線を長くする倍率。
const SPARSE_SCALE: f64 = 2.0;

/// 初期反射の時刻(全体の長さに対する比)と大きさ。左右で異なる並びにして、広がりを出す。
const TAPS: [[(f64, f64); 6]; 2] = [
    [
        (0.0, 1.0),
        (0.17, -0.8),
        (0.31, 0.7),
        (0.52, 0.55),
        (0.73, -0.45),
        (1.0, 0.35),
    ],
    [
        (0.0, 1.0),
        (0.13, 0.8),
        (0.37, -0.7),
        (0.47, 0.55),
        (0.79, 0.45),
        (0.93, -0.35),
    ],
];

/// 部屋の大きさが最大のときの、初期反射の長さ(ミリ秒)。
const TAP_MILLIS: f64 = 50.0;

/// 初期反射と後部残響を拡散させるフィルターの長さ(ミリ秒)。
const EARLY_DIFFUSER_MILLIS: [f64; 2] = [1.3, 2.1];
const LATE_DIFFUSER_MILLIS: [f64; 4] = [4.7, 3.6, 1.7, 0.9];

/// 拡散を最大にしたときの、フィルターの係数。
const MAX_DIFFUSION: f64 = 0.7;

/// これより小さい音は、聞こえないものとする。
const QUIET: f32 = 1e-7;

/// 過去の標本を残しておく遅延線。
struct Delay {
    samples: Vec<f32>,
    /// 次に書く位置。
    at: usize,
}

impl Delay {
    /// `max`個前までの標本を読める遅延線を作る。
    fn new(max: usize) -> Self {
        Self {
            samples: vec![0.0; max + 1],
            at: 0,
        }
    }

    fn push(&mut self, sample: f32) {
        self.samples[self.at] = sample;
        self.at += 1;
        if self.at == self.samples.len() {
            self.at = 0;
        }
    }

    /// 最後に書いた標本から、`delay`個前の標本を返す。
    fn get(&self, delay: usize) -> f32 {
        let len = self.samples.len();
        let back = delay.min(len - 1) + 1;
        let index = if self.at >= back {
            self.at - back
        } else {
            self.at + len - back
        };
        self.samples[index]
    }

    fn clear(&mut self) {
        self.samples.fill(0.0);
    }
}

/// 周波数ごとの大きさを変えずに、音を時間方向に散らすフィルター。
struct Diffuser(Delay);

impl Diffuser {
    fn process(&mut self, input: f32, gain: f32) -> f32 {
        let delayed = self.0.get(self.0.samples.len() - 2);
        let inner = input + gain * delayed;
        self.0.push(inner);
        delayed - gain * inner
    }
}

/// 後部残響の遅延線。1周するごとに、高さによって異なる割合で音を小さくする。
struct Line {
    delay: Delay,
    /// 高い音と低い音を分けるフィルターの状態。
    high: f32,
    low: f32,
}

/// 遅延線ごとの係数。
#[derive(Clone, Copy, Default)]
struct LineGain {
    length: usize,
    /// 1周したときの、1kHzの音の倍率。
    middle: f32,
    /// `middle`に対する、低い音と高い音の倍率。
    low: f32,
    high: f32,
}

impl Line {
    /// 1周した音を返す。返した音を小さくしてから、書き戻す。
    fn read(&mut self, gain: &LineGain, low_rate: f32, high_rate: f32) -> (f32, f32) {
        // 書き込む前に読むので、1つ少なく数える。
        let output = self.delay.get(gain.length - 1);
        self.high += high_rate * (output - self.high);
        let sample = self.high + gain.high * (output - self.high);
        self.low += low_rate * (sample - self.low);
        let sample = sample + (gain.low - 1.0) * self.low;
        (output, sample * gain.middle)
    }
}

/// 設定から求めた、残響の計算に使う値。
#[derive(Clone)]
struct Coefficients {
    /// 残響に送った音を、そのまま鳴らす倍率。
    dry: f32,
    /// 高い音を小さくするフィルターの係数と、全体の倍率。
    room_rate: f64,
    room_gain: f64,
    taps: [[(usize, f32); 6]; 2],
    early_diffusion: f32,
    late_delay: usize,
    late_diffusion: f32,
    late_gains: [f32; 2],
    lines: [LineGain; LINES],
    low_rate: f32,
    high_rate: f32,
}

fn millis_to_frames(rate: f64, millis: f64) -> usize {
    (rate * millis / 1000.0).round() as usize
}

/// 拡散のフィルターの遅延線の長さ。
fn diffuser_length(rate: f64, millis: f64) -> usize {
    millis_to_frames(rate, millis).max(1)
}

/// 遮断周波数が`frequency`の、1次の低域通過フィルターの係数を求める。
fn one_pole(rate: f64, frequency: f64) -> f32 {
    (1.0 - (-std::f64::consts::TAU * frequency / rate).exp()) as f32
}

/// `frequency`の音の振幅を`gain`倍にする、1次の低域通過フィルターの係数を求める。`gain`は0より大きく1以下とする。
fn room_rate(rate: f64, frequency: f64, gain: f64) -> f64 {
    let square = gain * gain;
    if square >= 1.0 {
        return 1.0;
    }
    let cos = (std::f64::consts::TAU * frequency.min(rate / 2.0) / rate).cos();
    // |1 - a| = gain * |1 - a * exp(-iw)|を満たす、1より小さいaを求める。
    let half = 1.0 - square * cos;
    let rest = 1.0 - square;
    let root = (half * half - rest * rest).max(0.0).sqrt();
    1.0 - (half - root) / rest
}

impl Coefficients {
    fn new(param: &SoundReverbParam, samples_per_sec: u32) -> Self {
        let rate = f64::from(samples_per_sec);
        let frames = |millis: f64| millis_to_frames(rate, millis);
        let wet = f64::from(param.wet_dry_mix) / 100.0;
        // 小さい部屋でも、音が1つの周期に固まらない長さを残す。
        let size = 0.25 + 0.75 * f64::from(param.room_size) / 100.0;
        let sparse = SPARSE_SCALE + (1.0 - SPARSE_SCALE) * f64::from(param.density) / 100.0;

        let decay_time = f64::from(param.decay_time).min(MAX_DECAY_TIME);
        // 減衰する時間の倍率。`low_eq_gain`などの1は、I3DL2の`DecayHFRatio`の常用対数の4分の1に当たる。
        let scale = |gain: u8| 10_f64.powf((f64::from(gain) - 8.0) / 4.0);
        let lines = LINE_MILLIS.map(|millis| {
            let length = frames(millis * size * sparse).max(1);
            let decay = |time: f64| 10_f64.powf(-3.0 * length as f64 / (rate * time));
            let middle = decay(decay_time);
            LineGain {
                length,
                middle: middle as f32,
                low: (decay(decay_time * scale(param.low_eq_gain)) / middle.max(1e-30)) as f32,
                high: (decay(decay_time * scale(param.high_eq_gain)) / middle.max(1e-30)) as f32,
            }
        });
        // 短い音を1つ送ったときの、後部残響全体のエネルギーを1にする。
        let kept = lines
            .iter()
            .map(|line| f64::from(line.middle).powi(2))
            .sum::<f64>()
            / LINES as f64;
        let normalize = (LINES as f64 * (1.0 - kept)).sqrt();

        let position = |position: u8, base: u8| (f64::from(position) - f64::from(base)) * 0.5;
        let early_gains = [param.position_left, param.position_right].map(|left_or_right| {
            wet * amplitude(param.reflections_gain.into())
                * amplitude(-position(left_or_right, DEFAULT_POSITION))
        });
        let late_gains =
            [param.position_matrix_left, param.position_matrix_right].map(|left_or_right| {
                let gain = wet
                    * amplitude(param.reverb_gain.into())
                    * amplitude(position(left_or_right, DEFAULT_POSITION_MATRIX))
                    * normalize;
                gain as f32
            });
        // 拡散のフィルターと遅延線を通る時間の分だけ、早く入れる。
        let diffuser_delay = |millis: &[f64]| -> usize {
            millis
                .iter()
                .map(|&millis| diffuser_length(rate, millis))
                .sum()
        };
        let start = frames(param.reflections_delay.into());
        let early_start = start.saturating_sub(diffuser_delay(&EARLY_DIFFUSER_MILLIS));
        let mut taps = [[(0, 0.0); 6]; 2];
        for ((taps, pattern), gain) in taps.iter_mut().zip(&TAPS).zip(early_gains) {
            let energy: f64 = pattern.iter().map(|(_, level)| level * level).sum();
            for (tap, (time, level)) in taps.iter_mut().zip(pattern) {
                *tap = (
                    early_start + frames(TAP_MILLIS * size * time),
                    (gain * level / energy.sqrt()) as f32,
                );
            }
        }
        let shortest = lines.iter().map(|line| line.length).min().unwrap_or(0);
        Self {
            dry: (1.0 - wet) as f32,
            // 遮断周波数が低すぎると、聞こえない音がいつまでも残る。
            room_rate: room_rate(
                rate,
                param.room_filter_freq.into(),
                10_f64.powf(f64::from(param.room_filter_hf) / 20.0),
            )
            .max(one_pole(rate, 1.0).into()),
            room_gain: amplitude(param.room_filter_main.into()),
            taps,
            early_diffusion: (MAX_DIFFUSION * f64::from(param.early_diffusion) / 15.0) as f32,
            late_delay: (start + frames(param.reverb_delay.into()))
                .saturating_sub(shortest + diffuser_delay(&LATE_DIFFUSER_MILLIS)),
            late_diffusion: (MAX_DIFFUSION * f64::from(param.late_diffusion) / 15.0) as f32,
            late_gains,
            lines,
            low_rate: one_pole(rate, 50.0 * (f64::from(param.low_eq_cutoff) + 1.0)),
            high_rate: one_pole(rate, 1000.0 + 500.0 * f64::from(param.high_eq_cutoff)),
        }
    }
}

/// 残響を計算するためのメモリです。
///
/// 1つで数百キロバイトを使います。ミキサーのロックを持たずに作り、[`MixerSound::set_reverb`]に渡します。
///
/// [`MixerSound::set_reverb`]: super::MixerSound::set_reverb
pub struct ReverbBuffer {
    samples_per_sec: u32,
    /// 残響に送られた音。
    input: Vec<f32>,
    room: f64,
    delay: Delay,
    early: [[Diffuser; 2]; 2],
    late: [Diffuser; 4],
    lines: [Line; LINES],
    /// 音が聞こえなくなってからのフレームの数。
    quiet_frames: usize,
    /// これだけ静かな状態が続けば、残っている音がない。
    longest_path: usize,
    /// 残っている音がないか。このとき、過去の標本はすべて0である。
    is_empty: bool,
}

impl ReverbBuffer {
    /// 出力のサンプリング周波数を指定して作ります。
    pub fn new(samples_per_sec: u32) -> Self {
        let rate = f64::from(samples_per_sec);
        let frames = |millis: f64| millis_to_frames(rate, millis);
        let start = f64::from(MAX_REFLECTIONS_DELAY);
        let delay = frames(start) + frames(TAP_MILLIS).max(frames(MAX_REVERB_DELAY.into())) + 1;
        let diffuser = |millis: f64| Diffuser(Delay::new(diffuser_length(rate, millis)));
        let lines = LINE_MILLIS.map(|millis| Line {
            delay: Delay::new(frames(millis * SPARSE_SCALE) + 1),
            high: 0.0,
            low: 0.0,
        });
        let longest_line = lines.iter().map(|line| line.delay.samples.len()).max();
        Self {
            samples_per_sec,
            input: Vec::new(),
            room: 0.0,
            longest_path: delay + longest_line.unwrap_or(0),
            delay: Delay::new(delay),
            early: [(); 2].map(|()| EARLY_DIFFUSER_MILLIS.map(diffuser)),
            late: LATE_DIFFUSER_MILLIS.map(diffuser),
            lines,
            quiet_frames: 0,
            is_empty: true,
        }
    }

    fn clear(&mut self) {
        if self.is_empty {
            return;
        }
        self.is_empty = true;
        self.quiet_frames = 0;
        self.room = 0.0;
        self.delay.clear();
        for diffuser in self.early.iter_mut().flatten().chain(&mut self.late) {
            diffuser.0.clear();
        }
        for line in &mut self.lines {
            line.delay.clear();
            (line.high, line.low) = (0.0, 0.0);
        }
    }

    /// 1フレームの残響を作る。
    fn process(&mut self, input: f32, c: &Coefficients) -> [f32; 2] {
        self.room += c.room_rate * (f64::from(input) - self.room);
        let room = (self.room * c.room_gain) as f32;
        self.delay.push(room);

        let mut loudest = room.abs();
        let mut output = [input * c.dry; 2];
        for ((output, taps), diffusers) in output.iter_mut().zip(&c.taps).zip(&mut self.early) {
            let early = taps
                .iter()
                .map(|&(at, gain)| self.delay.get(at) * gain)
                .sum();
            let early = diffusers.iter_mut().fold(early, |sample, diffuser| {
                diffuser.process(sample, c.early_diffusion)
            });
            loudest = loudest.max(early.abs());
            *output += early;
        }

        let late = self
            .late
            .iter_mut()
            .fold(self.delay.get(c.late_delay), |sample, diffuser| {
                diffuser.process(sample, c.late_diffusion)
            });
        let mut kept = [0.0; LINES];
        for (index, (line, gain)) in self.lines.iter_mut().zip(&c.lines).enumerate() {
            let (sample, rest) = line.read(gain, c.low_rate, c.high_rate);
            kept[index] = rest;
            let sample = sample / SQRT_LINES;
            output[0] += if index % 2 == 0 { sample } else { -sample } * c.late_gains[0];
            output[1] += if index % 4 < 2 { sample } else { -sample } * c.late_gains[1];
        }
        // すべての遅延線の音を、エネルギーを変えずに混ぜる(アダマール行列)。
        let mut step = 1;
        while step < LINES {
            for index in 0..LINES {
                if index & step == 0 {
                    let (a, b) = (kept[index], kept[index + step]);
                    (kept[index], kept[index + step]) = (a + b, a - b);
                }
            }
            step *= 2;
        }
        for (line, sample) in self.lines.iter_mut().zip(kept) {
            let sample = (sample + late) / SQRT_LINES;
            loudest = loudest.max(sample.abs());
            line.delay.push(sample);
        }

        self.quiet_frames = if loudest < QUIET {
            self.quiet_frames + 1
        } else {
            0
        };
        output
    }
}

/// 1つの音の残響。
pub(super) struct Reverb {
    param: SoundReverbParam,
    is_silent: bool,
    /// 残響が聞こえる設定にするまでは、メモリを使わない。
    unit: Option<Unit>,
}

struct Unit {
    buffer: ReverbBuffer,
    coefficients: Coefficients,
}

impl Default for Reverb {
    fn default() -> Self {
        let param = SoundReverbParam::default();
        Self {
            is_silent: param.is_silent(),
            param,
            unit: None,
        }
    }
}

impl Reverb {
    pub(super) fn param(&self) -> SoundReverbParam {
        self.param
    }

    /// `param`を設定するときに、新しい[`ReverbBuffer`]が必要か。
    pub(super) fn needs_buffer(&self, param: &SoundReverbParam) -> bool {
        self.unit.is_none() && !param.is_silent()
    }

    /// 設定を変える。使わなかった`buffer`を返す。鳴っている残響は、新しい設定で続ける。
    pub(super) fn set_param(
        &mut self,
        param: SoundReverbParam,
        buffer: Option<ReverbBuffer>,
    ) -> Result<Option<ReverbBuffer>, Error> {
        param.validate()?;
        self.param = param;
        self.is_silent = param.is_silent();
        if let Some(unit) = &mut self.unit {
            unit.coefficients = Coefficients::new(&param, unit.buffer.samples_per_sec);
            return Ok(buffer);
        }
        if self.is_silent {
            return Ok(buffer);
        }
        self.unit = buffer.map(|buffer| Unit {
            coefficients: Coefficients::new(&param, buffer.samples_per_sec),
            buffer,
        });
        Ok(None)
    }

    /// これから`count`フレームの間、残響に送る音を加えていく場所を返す。残響が聞こえない設定なら`None`を返す。
    pub(super) fn input(&mut self, count: usize) -> Option<&mut [f32]> {
        let unit = self.unit.as_mut()?;
        unit.buffer.input.clear();
        unit.buffer.input.resize(count, 0.0);
        (!self.is_silent).then_some(&mut unit.buffer.input)
    }

    /// [`Self::input`]に加えた音の残響を、`output`に加える。
    pub(super) fn mix(&mut self, output: &mut [[f32; 2]]) {
        let Some(Unit {
            buffer,
            coefficients,
        }) = &mut self.unit
        else {
            return;
        };
        if buffer.is_empty && buffer.input.iter().all(|&input| input == 0.0) {
            return;
        }
        buffer.is_empty = false;
        for (index, output) in output.iter_mut().enumerate() {
            let reverb = buffer.process(buffer.input[index], coefficients);
            output[0] += reverb[0];
            output[1] += reverb[1];
        }
        if buffer.quiet_frames > buffer.longest_path {
            buffer.clear();
        }
    }

    /// 音が残っているか。
    pub(super) fn is_ringing(&self) -> bool {
        self.unit.as_ref().is_some_and(|unit| !unit.buffer.is_empty)
    }

    /// 残っている音を消す。
    pub(super) fn stop(&mut self) {
        if let Some(unit) = &mut self.unit {
            unit.buffer.clear();
        }
    }
}

#[cfg(test)]
mod tests;
