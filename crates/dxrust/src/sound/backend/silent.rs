//! 機器を使わず、音を捨てる出力。

use std::time::{Duration, Instant};

use super::{Backend, Body, Demand, OutputStream, block_frames};
use crate::error::OsError;

/// まとめて進める最長の時間。PCの休止などで長く止まっていても、その分をまとめて混ぜない。
const MAX_DELAY: Duration = Duration::from_secs(1);

/// 時間を調べる間隔。
const INTERVAL: Duration = Duration::from_millis(10);

/// 時間に合わせて音を受け取り、捨てる。
pub(crate) struct Silent {
    /// 開き直すまでの時間。使えなかった機器を探し直すために使う。`None`なら続ける。
    pub(crate) retry: Option<Duration>,
}

impl Backend for Silent {
    fn run(&self, samples_per_sec: u32, body: Body<'_>) -> Result<(), OsError> {
        body(&mut Stream {
            samples_per_sec,
            retry: self.retry,
            opened_at: Instant::now(),
            timeline: Timeline::default(),
        })
    }
}

struct Stream {
    samples_per_sec: u32,
    retry: Option<Duration>,
    opened_at: Instant,
    timeline: Timeline,
}

/// 経過した時間と、受け取ったフレームの数の対応。
#[derive(Default)]
struct Timeline {
    received: u64,
    /// 止まっていたために、受け取らずに飛ばした時間。
    skipped: Duration,
}

impl Timeline {
    /// 開いてから`elapsed`が過ぎた時点で、受け取るフレームの数を返す。
    fn demand(&mut self, elapsed: Duration, samples_per_sec: u32) -> Demand {
        let rate = u128::from(samples_per_sec);
        let received =
            Duration::from_nanos((u128::from(self.received) * 1_000_000_000 / rate) as u64);
        let mut delay = elapsed.saturating_sub(self.skipped + received);
        if delay > MAX_DELAY {
            self.skipped += delay - MAX_DELAY;
            delay = MAX_DELAY;
        }
        let block = block_frames(samples_per_sec);
        if delay.as_nanos() * rate / 1_000_000_000 >= block as u128 {
            Demand::Frames(block)
        } else {
            Demand::Wait
        }
    }
}

impl OutputStream for Stream {
    fn demand(&mut self) -> Result<Demand, OsError> {
        let elapsed = self.opened_at.elapsed();
        Ok(if self.retry.is_some_and(|retry| elapsed >= retry) {
            Demand::Reopen
        } else {
            self.timeline.demand(elapsed, self.samples_per_sec)
        })
    }

    fn submit(&mut self, frames: &[[f32; 2]]) -> Result<(), OsError> {
        self.timeline.received += frames.len() as u64;
        Ok(())
    }

    fn played(&mut self) -> Result<u64, OsError> {
        Ok(self.timeline.received)
    }

    fn wait(&mut self, timeout: Duration) {
        std::thread::park_timeout(timeout.min(INTERVAL));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 時刻`ms`までに求めるだけ受け取り、受け取った数を返す。
    fn receive(timeline: &mut Timeline, ms: u64) -> u64 {
        let before = timeline.received;
        while let Demand::Frames(len) = timeline.demand(Duration::from_millis(ms), 8000) {
            assert_eq!(len, 80);
            timeline.received += len as u64;
        }
        timeline.received - before
    }

    #[test]
    fn 時間に合わせて受け取る() {
        let mut timeline = Timeline::default();
        assert_eq!(receive(&mut timeline, 9), 0);
        assert_eq!(receive(&mut timeline, 10), 80);
        assert_eq!(receive(&mut timeline, 19), 0);
        assert_eq!(receive(&mut timeline, 45), 240);
        assert_eq!(receive(&mut timeline, 50), 80);
    }

    #[test]
    fn 長く止まった分をまとめて受け取らない() {
        let mut timeline = Timeline::default();
        receive(&mut timeline, 100);
        // ちょうど1秒の遅れは、すべて受け取る。
        assert_eq!(receive(&mut timeline, 1100), 8000);
        assert_eq!(receive(&mut timeline, 3_601_100), 8000);
        // その後は、また時間に合わせて受け取る。
        assert_eq!(receive(&mut timeline, 3_601_109), 0);
        assert_eq!(receive(&mut timeline, 3_601_110), 80);
    }

    #[test]
    fn 決めた時間の後に開き直す() {
        let mut stream = Stream {
            samples_per_sec: 8000,
            retry: Some(Duration::from_secs(1000)),
            opened_at: Instant::now(),
            timeline: Timeline::default(),
        };
        assert_ne!(stream.demand(), Ok(Demand::Reopen));
        stream.retry = Some(Duration::ZERO);
        assert_eq!(stream.demand(), Ok(Demand::Reopen));
    }
}
