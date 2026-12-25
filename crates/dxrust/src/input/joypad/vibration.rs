//! 振動の強さと時間。OSの関数を呼ばない。

use std::time::{Duration, Instant};

use dxrust_core::Error as CoreError;

/// 振動の強さの最大値。原典の`DX_FFNOMINALMAX / 10`。
pub(super) const MAX_POWER: u32 = 1000;

/// 振動させるモーターです。[`Dx::start_joypad_vibration`](crate::Dx::start_joypad_vibration)に渡します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JoypadMotor {
    /// 左のモーターです。DxLibの0に当たります。XInputでは、低い周波数の大きな揺れになります。
    Left,
    /// 右のモーターです。DxLibの1に当たります。XInputでは、高い周波数の細かな揺れになります。
    Right,
}

impl JoypadMotor {
    pub(super) const ALL: [Self; 2] = [Self::Left, Self::Right];
}

/// 振動しているモーター。
#[derive(Debug, Clone, Copy)]
struct Motor {
    /// 1から`MAX_POWER`。
    power: u32,
    /// 止める時刻。`None`なら、止めるまで続ける。
    end: Option<Instant>,
}

/// 利用者が求めた振動。添字は[`JoypadMotor`]の順。
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Vibration([Option<Motor>; 2]);

impl Vibration {
    /// `power`が0なら止める。
    pub(super) fn start(
        &mut self,
        motor: JoypadMotor,
        power: u32,
        time: Option<Duration>,
        now: Instant,
    ) {
        self.0[motor as usize] = (power > 0).then(|| Motor {
            power,
            // 表せないほど先の時刻なら、止めるまで続けるのと同じである。
            end: time.and_then(|time| now.checked_add(time)),
        });
    }

    pub(super) fn stop(&mut self, motor: JoypadMotor) {
        self.0[motor as usize] = None;
    }

    /// 時間が過ぎたモーターを止め、2つのモーターの強さを返す。
    pub(super) fn update(&mut self, now: Instant) -> [u32; 2] {
        for motor in &mut self.0 {
            motor.take_if(|motor| motor.end.is_some_and(|end| end <= now));
        }
        self.0.map(|motor| motor.map_or(0, |motor| motor.power))
    }
}

/// 強さを確かめる。
pub(super) fn check_power(power: u32) -> Result<(), CoreError> {
    if power > MAX_POWER {
        return Err(CoreError::invalid_argument(
            "power",
            "1000以下にしてください",
        ));
    }
    Ok(())
}

/// 1つの強さを、2つのモーターに分ける。弱い間は左だけを使い、強くなると右も使う。
pub(super) fn split(power: u32) -> [u32; 2] {
    let half = MAX_POWER / 2;
    [
        power.min(half) * 2,
        power.saturating_sub(half).min(half) * 2,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    // 期待値は、原典の`StartJoypadVibration`の式による。
    #[test]
    fn 強さを2つのモーターに分ける() {
        for (power, expected) in [
            (0, [0, 0]),
            (1, [2, 0]),
            (499, [998, 0]),
            (500, [1000, 0]),
            (501, [1000, 2]),
            (999, [1000, 998]),
            (1000, [1000, 1000]),
        ] {
            assert_eq!(split(power), expected, "{power}");
        }
    }

    #[test]
    fn 強さは1000まで() {
        assert!(check_power(1000).is_ok());
        assert!(check_power(1001).is_err());
    }

    #[test]
    fn 時間が過ぎると止まる() {
        let start = Instant::now();
        let at = |milliseconds| start + Duration::from_millis(milliseconds);
        let mut vibration = Vibration::default();
        assert_eq!(vibration.update(start), [0, 0]);
        let time = Some(Duration::from_millis(100));
        vibration.start(JoypadMotor::Left, 10, time, start);
        vibration.start(JoypadMotor::Right, 20, None, start);
        assert_eq!(vibration.update(at(99)), [10, 20]);
        assert_eq!(vibration.update(at(100)), [0, 20]);
        assert_eq!(vibration.update(at(1_000_000)), [0, 20]);

        // 振動の途中で始め直すと、時間を数え直す。
        vibration.start(JoypadMotor::Left, 30, time, at(200));
        vibration.start(JoypadMotor::Left, 40, time, at(250));
        assert_eq!(vibration.update(at(349)), [40, 20]);
        assert_eq!(vibration.update(at(350)), [0, 20]);
        vibration.start(JoypadMotor::Left, 30, Some(Duration::MAX), at(400));
        assert_eq!(vibration.update(at(500)), [30, 20]);
        vibration.start(JoypadMotor::Left, 0, None, at(500));
        assert_eq!(vibration.update(at(500)), [0, 20]);
        vibration.start(JoypadMotor::Left, 30, None, at(500));
        vibration.stop(JoypadMotor::Right);
        assert_eq!(vibration.update(at(500)), [30, 0]);
    }
}
