//! 音量、パン、時間の単位の変換。

/// 無音を表す音量(100分の1デシベル)。
pub const MIN_VOLUME: i32 = -10000;

/// 最大の音量(100分の1デシベル)。振幅が10万倍になる。計算の桁あふれを防ぐために設ける。
const MAX_VOLUME: i32 = 10000;

/// 0から255までの音量とパンを、100分の1デシベルに変換するときの曲線です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VolumeCurve {
    /// 既定の曲線。
    #[default]
    Standard,
    /// `SetUseOldVolumeCalcFlag`で選ぶ、古い曲線。
    Old,
}

impl VolumeCurve {
    fn scale(self) -> f64 {
        match self {
            Self::Standard => 5000.0,
            Self::Old => 1000.0,
        }
    }

    /// 255を基準とする音量を、100分の1デシベルに変換します。255を超えると、元の音より大きくなります。
    pub fn volume(self, volume: u32) -> i32 {
        if volume == 0 {
            return MIN_VOLUME;
        }
        let decibels = (f64::from(volume) / 255.0).log10() * self.scale();
        (decibels as i32).clamp(MIN_VOLUME, MAX_VOLUME)
    }

    /// 100分の1デシベルの音量を、255を基準とする値に変換します。
    pub fn volume_to_255(self, volume: i32) -> u32 {
        if volume <= MIN_VOLUME {
            return 0;
        }
        (10_f64.powf(f64::from(volume) / self.scale()) * 255.0).round() as u32
    }

    /// -255から255までのパンを、100分の1デシベルに変換します。範囲の外の値は、近いほうの端の値とします。
    pub fn pan(self, pan: i32) -> i32 {
        // 残りの音量が0なら、反対側を完全に消す。
        -self.volume(255 - pan.unsigned_abs().min(255)) * pan.signum()
    }
}

/// 無音を0、元の音を10000とする音量を、内部の値に変換します。
pub fn clamp_volume(volume: u32) -> i32 {
    i32::try_from(volume)
        .unwrap_or(i32::MAX)
        .saturating_add(MIN_VOLUME)
        .min(MAX_VOLUME)
}

/// 100分の1デシベルのパンを、-10000から10000までに収めます。
pub fn clamp_pan(pan: i32) -> i32 {
    pan.clamp(-10000, 10000)
}

/// 音量を振幅の倍率に変換する。
pub(super) fn amplitude(volume: i32) -> f32 {
    if volume <= MIN_VOLUME {
        0.0
    } else {
        10_f64.powf(f64::from(volume) / 2000.0) as f32
    }
}

const FRONT_LEFT: u32 = 0x1;
const FRONT_RIGHT: u32 = 0x2;
const FRONT_CENTER: u32 = 0x4;
const LOW_FREQUENCY: u32 = 0x8;
const BACK_LEFT: u32 = 0x10;
const BACK_RIGHT: u32 = 0x20;
const FRONT_LEFT_OF_CENTER: u32 = 0x40;
const FRONT_RIGHT_OF_CENTER: u32 = 0x80;
const BACK_CENTER: u32 = 0x100;
const SIDE_LEFT: u32 = 0x200;
const SIDE_RIGHT: u32 = 0x400;

/// チャンネルの数ごとの標準の配置。XAudio2の既定値と同じ。
fn default_mask(channels: usize) -> u32 {
    let stereo = FRONT_LEFT | FRONT_RIGHT;
    let back = BACK_LEFT | BACK_RIGHT;
    match channels {
        3 => stereo | LOW_FREQUENCY,
        4 => stereo | back,
        5 => stereo | LOW_FREQUENCY | back,
        6 => stereo | FRONT_CENTER | LOW_FREQUENCY | back,
        7 => stereo | FRONT_CENTER | LOW_FREQUENCY | back | BACK_CENTER,
        8 => stereo | FRONT_CENTER | LOW_FREQUENCY | back | SIDE_LEFT | SIDE_RIGHT,
        _ => 0,
    }
}

/// スピーカーの位置ごとの、左右への振り分け。
fn speaker(position: u32) -> [f32; 2] {
    const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match position {
        FRONT_LEFT => [1.0, 0.0],
        FRONT_RIGHT => [0.0, 1.0],
        LOW_FREQUENCY => [0.0, 0.0],
        BACK_LEFT | SIDE_LEFT | FRONT_LEFT_OF_CENTER => [HALF, 0.0],
        BACK_RIGHT | SIDE_RIGHT | FRONT_RIGHT_OF_CENTER => [0.0, HALF],
        // 中央と、ここにない位置は、左右から同じ大きさで鳴らす。
        _ => [HALF, HALF],
    }
}

/// パンによる、左右の倍率を求める。
pub(super) fn pan_gains(pan: i32) -> [f32; 2] {
    [amplitude(-pan.max(0)), amplitude(pan.min(0))]
}

/// 各チャンネルを左右に振り分ける倍率を求める。
///
/// `volumes`の数がチャンネルの数を表す。
pub(super) fn gains(volumes: &[i32], channel_mask: u32, pan: i32) -> [[f32; 2]; 8] {
    let pan = pan_gains(pan);
    let mut mask = if channel_mask == 0 {
        default_mask(volumes.len())
    } else {
        channel_mask
    };
    let mut gains = [[0.0; 2]; 8];
    for (index, (gain, &volume)) in gains.iter_mut().zip(volumes).enumerate() {
        let speaker = match volumes.len() {
            1 => [1.0, 1.0],
            2 => speaker(FRONT_LEFT << index),
            _ => {
                let position = mask.isolate_lowest_one();
                mask &= !position;
                speaker(position)
            }
        };
        let volume = amplitude(volume);
        *gain = [speaker[0] * volume * pan[0], speaker[1] * volume * pan[1]];
    }
    gains
}

/// 時間(ミリ秒)を、その時間に含まれるサンプル数に変換します。1未満は切り捨てます。
pub fn milli_seconds_to_samples(samples_per_sec: u32, milli_seconds: u64) -> u64 {
    let samples = u128::from(milli_seconds) * u128::from(samples_per_sec) / 1000;
    u64::try_from(samples).unwrap_or(u64::MAX)
}

/// サンプル数を時間(ミリ秒)に変換します。1未満は切り捨てます。
pub fn samples_to_milli_seconds(samples_per_sec: u32, samples: u64) -> u64 {
    let milli_seconds = u128::from(samples) * 1000 / u128::from(samples_per_sec.max(1));
    u64::try_from(milli_seconds).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 期待値は、原典の式`_DTOL( _LOG10( v / 255.0 ) * 50.0 * 100.0 )`(古い曲線では`10.0 * 100.0`)と
    // -10000の下限を、手で計算したもの。

    #[test]
    fn 音量を100分の1デシベルに変換する() {
        for (volume, expected) in [
            (0, -10000),
            (1, -10000),
            (2, -10000),
            (3, -9647),
            (64, -3001),
            (128, -1496),
            (254, -8),
            (255, 0),
            (510, 1505),
            (u32::MAX, 10000),
        ] {
            assert_eq!(VolumeCurve::Standard.volume(volume), expected, "{volume}");
        }
        for (volume, expected) in [(0, -10000), (1, -2406), (128, -299), (255, 0), (510, 301)] {
            assert_eq!(VolumeCurve::Old.volume(volume), expected, "{volume}");
        }
    }

    #[test]
    fn 設定した音量が元の値に戻る() {
        for volume in 3..=1000 {
            let decibels = VolumeCurve::Standard.volume(volume);
            assert_eq!(VolumeCurve::Standard.volume_to_255(decibels), volume);
        }
        for volume in 0..3 {
            assert_eq!(
                VolumeCurve::Standard.volume_to_255(VolumeCurve::Standard.volume(volume)),
                0
            );
        }
        for volume in 0..=255 {
            let decibels = VolumeCurve::Old.volume(volume);
            assert!(VolumeCurve::Old.volume_to_255(decibels).abs_diff(volume) <= 1);
        }
        assert_eq!(VolumeCurve::Old.volume_to_255(-1000), 26);
    }

    #[test]
    fn パンを100分の1デシベルに変換する() {
        for (pan, expected) in [
            (0, 0),
            (1, 8),
            (127, 1496),
            (252, 9647),
            (253, 10000),
            (255, 10000),
            (256, 10000),
            (i32::MAX, 10000),
        ] {
            assert_eq!(VolumeCurve::Standard.pan(pan), expected, "{pan}");
            assert_eq!(VolumeCurve::Standard.pan(-pan), -expected, "-{pan}");
        }
        assert_eq!(VolumeCurve::Standard.pan(i32::MIN), -10000);
        assert_eq!(VolumeCurve::Old.pan(127), 299);
        assert_eq!(VolumeCurve::Old.pan(-254), -2406);
        assert_eq!(VolumeCurve::Old.pan(255), 10000);
    }

    #[test]
    fn 音量とパンを範囲に収める() {
        for (volume, expected) in [
            (0, -10000),
            (10000, 0),
            (20000, 10000),
            (20001, 10000),
            (u32::MAX, 10000),
        ] {
            assert_eq!(clamp_volume(volume), expected);
        }
        for (pan, expected) in [
            (-10001, -10000),
            (-10000, -10000),
            (10000, 10000),
            (10001, 10000),
        ] {
            assert_eq!(clamp_pan(pan), expected);
        }
    }

    #[track_caller]
    fn assert_gains(volumes: &[i32], mask: u32, pan: i32, expected: &[[f32; 2]]) {
        let gains = gains(volumes, mask, pan);
        for (index, (gain, expected)) in gains.iter().zip(expected).enumerate() {
            for (value, expected) in gain.iter().zip(expected) {
                assert!((value - expected).abs() < 1e-6, "{index}: {gains:?}");
            }
        }
    }

    #[test]
    fn 音量とパンから左右の倍率を求める() {
        // -6.02dBは約0.5倍、-20dBは0.1倍
        assert_gains(&[0], 0, 0, &[[1.0, 1.0]]);
        assert_gains(&[-2000], 0, 0, &[[0.1, 0.1]]);
        assert_gains(&[2000], 0, 0, &[[10.0, 10.0]]);
        assert_gains(&[0], 0, 2000, &[[0.1, 1.0]]);
        assert_gains(&[0], 0, -4000, &[[1.0, 0.01]]);
        assert_gains(&[0], 0, 10000, &[[0.0, 1.0]]);
        assert_gains(&[0], 0, -10000, &[[1.0, 0.0]]);
        assert_gains(&[-10000], 0, 0, &[[0.0, 0.0]]);
        assert_gains(&[-2000, 0], 0, 0, &[[0.1, 0.0], [0.0, 1.0]]);
        assert_gains(&[0, 0], 0, 2000, &[[0.1, 0.0], [0.0, 1.0]]);
    }

    #[test]
    fn 多くのチャンネルを左右にまとめる() {
        const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
        const L: [f32; 2] = [1.0, 0.0];
        const R: [f32; 2] = [0.0, 1.0];
        const LS: [f32; 2] = [H, 0.0];
        const RS: [f32; 2] = [0.0, H];
        const C: [f32; 2] = [H, H];
        const NONE: [f32; 2] = [0.0, 0.0];
        assert_gains(&[0; 3], 0, 0, &[L, R, NONE]);
        assert_gains(&[0; 4], 0, 0, &[L, R, LS, RS]);
        assert_gains(&[0; 5], 0, 0, &[L, R, NONE, LS, RS]);
        assert_gains(&[0; 6], 0, 0, &[L, R, C, NONE, LS, RS]);
        assert_gains(&[0; 7], 0, 0, &[L, R, C, NONE, LS, RS, C]);
        assert_gains(&[0; 8], 0, 0, &[L, R, C, NONE, LS, RS, LS, RS]);
        // 前の左右と中央
        assert_gains(&[0; 3], 0x7, 0, &[L, R, C]);
        // 中央寄りの左右、横の左右
        assert_gains(&[0; 4], 0x6C0, 0, &[LS, RS, LS, RS]);
        // 配置が決まっていないチャンネル
        assert_gains(&[0; 4], 0x3, 0, &[L, R, C, C]);
        // パンとチャンネルごとの音量は、まとめた後の左右に掛かる。
        assert_gains(
            &[0, 0, -2000],
            0x7,
            2000,
            &[[0.1, 0.0], R, [0.01 * H, 0.1 * H]],
        );
    }

    #[test]
    fn 時間とサンプル数を変換する() {
        assert_eq!(milli_seconds_to_samples(44100, 1), 44);
        assert_eq!(milli_seconds_to_samples(44100, 1000), 44100);
        assert_eq!(samples_to_milli_seconds(44100, 44), 0);
        assert_eq!(samples_to_milli_seconds(44100, 45), 1);
        assert_eq!(samples_to_milli_seconds(44100, 44099), 999);
        assert_eq!(milli_seconds_to_samples(u32::MAX, u64::MAX), u64::MAX);
        assert_eq!(samples_to_milli_seconds(1, u64::MAX), u64::MAX);
        assert_eq!(samples_to_milli_seconds(0, 5), 5000);
    }
}
