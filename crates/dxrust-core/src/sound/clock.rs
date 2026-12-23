use std::time::Duration;

/// 出力機器が再生し終えたフレームの数を、滑らかに推定します。
///
/// 機器が知らせる数は、数ミリ秒ごとにまとめて増えます。その間は、経過した時間で補います。
#[derive(Debug, Clone)]
pub struct OutputClock {
    samples_per_sec: u32,
    played: u64,
    /// `played`を知らされた時刻。
    at: Duration,
    /// 最後に返した値。推定を直したときに、値が戻らないようにする。
    last: u64,
}

impl OutputClock {
    /// 出力のサンプリング周波数を指定して作ります。
    pub fn new(samples_per_sec: u32) -> Self {
        Self {
            samples_per_sec,
            played: 0,
            at: Duration::ZERO,
            last: 0,
        }
    }

    /// 時刻`now`に、機器が`played`フレームまで再生し終えていたことを記録します。
    pub fn update(&mut self, played: u64, now: Duration) {
        if played != self.played {
            self.played = played;
            self.at = now;
        }
    }

    /// 時刻`now`に再生し終えているフレームの数を推定します。`mixed`は、混ぜ終えたフレームの数です。
    pub fn played(&mut self, now: Duration, mixed: u64) -> u64 {
        let elapsed = now.saturating_sub(self.at).as_nanos() * u128::from(self.samples_per_sec)
            / 1_000_000_000;
        let elapsed = u64::try_from(elapsed).unwrap_or(u64::MAX);
        let estimated = self.played.saturating_add(elapsed).min(mixed);
        self.last = self.last.max(estimated);
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn 知らされるまでの間を時間で補う() {
        let mut clock = OutputClock::new(1000);
        clock.update(100, ms(50));
        assert_eq!(clock.played(ms(50), 1000), 100);
        assert_eq!(clock.played(ms(57), 1000), 107);
        // 同じ値を知らされても、補った分を失わない。
        clock.update(100, ms(58));
        assert_eq!(clock.played(ms(60), 1000), 110);
    }

    #[test]
    fn 混ぜ終えた数を超えない() {
        let mut clock = OutputClock::new(1000);
        clock.update(100, ms(0));
        assert_eq!(clock.played(ms(500), 130), 130);
    }

    #[test]
    fn 推定が進みすぎていても戻らない() {
        let mut clock = OutputClock::new(1000);
        clock.update(100, ms(0));
        assert_eq!(clock.played(ms(20), 1000), 120);
        clock.update(110, ms(20));
        assert_eq!(clock.played(ms(20), 1000), 120);
        assert_eq!(clock.played(ms(35), 1000), 125);
    }

    #[test]
    fn 記録より前の時刻でもpanicしない() {
        let mut clock = OutputClock::new(44100);
        clock.update(10, ms(30));
        assert_eq!(clock.played(ms(10), 100), 10);
        assert_eq!(clock.played(Duration::MAX, u64::MAX), u64::MAX);
    }
}
