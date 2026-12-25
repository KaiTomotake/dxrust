//! 機器を使わず、音を捨てる出力。

use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use super::{Backend, Body, Demand, OutputStream, block_frames};
use crate::error::OsError;

/// まとめて進める最長の時間。PCの休止などで長く止まっていても、その分をまとめて混ぜない。
const MAX_DELAY: Duration = Duration::from_secs(1);

/// 時間を調べる間隔。
const INTERVAL: Duration = Duration::from_millis(10);

/// 時間に合わせて音を受け取り、捨てる。
#[derive(Debug)]
pub(crate) struct Silent {
    /// 開き直すまでの時間。使えなかった機器を探し直すために使う。`None`なら続ける。
    retry: Option<Duration>,
    /// 機器を探し直すために閉じたときの、受け取り終えた時点。探す間の遅れを、続きで取り戻すために使う。
    last: Mutex<Option<Mark>>,
}

/// 音を受け取り終えた時点。
#[derive(Clone, Copy, Debug)]
struct Mark {
    /// それまでに混ぜたフレームの数。
    mixed: u64,
    time: Instant,
}

impl Silent {
    pub(crate) fn new(retry: Option<Duration>) -> Self {
        Self {
            retry,
            last: Mutex::new(None),
        }
    }

    /// `mixed`フレームを混ぜた後に`now`で開くとき、時間を数え始める時刻を返す。
    ///
    /// 機器を探し直した後で、ほかの方式が音を受け取っていなければ、続きから数える。
    fn start(&self, mixed: u64, now: Instant) -> Instant {
        let last = self.lock().take();
        last.filter(|last| last.mixed == mixed)
            .map_or(now, |last| last.time)
    }

    fn lock(&self) -> MutexGuard<'_, Option<Mark>> {
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Backend for Silent {
    fn run(&self, samples_per_sec: u32, body: Body<'_>) -> Result<(), OsError> {
        let now = Instant::now();
        let mut stream = Stream {
            silent: self,
            samples_per_sec,
            retry_at: self.retry.map(|retry| now + retry),
            mixed: 0,
            opened_at: now,
            timeline: Timeline::default(),
            is_reopening: false,
        };
        let result = body(&mut stream);
        // 出力を終えたときは、始め直すまでの時間を遅れとしない。
        *self.lock() = stream.is_reopening.then(|| Mark {
            mixed: stream.mixed + stream.timeline.received,
            time: stream.opened_at + stream.timeline.received_time(samples_per_sec),
        });
        result
    }
}

struct Stream<'a> {
    silent: &'a Silent,
    samples_per_sec: u32,
    /// この時刻を過ぎ、求める音がなくなったら、開き直す。
    retry_at: Option<Instant>,
    /// 開いたときまでに混ぜたフレームの数。
    mixed: u64,
    /// 時間を数え始めた時刻。
    opened_at: Instant,
    timeline: Timeline,
    /// 開き直すことを求めたか。
    is_reopening: bool,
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
        let mut delay = elapsed.saturating_sub(self.received_time(samples_per_sec));
        if delay > MAX_DELAY {
            self.skipped += delay - MAX_DELAY;
            delay = MAX_DELAY;
        }
        let block = block_frames(samples_per_sec);
        if delay.as_nanos() * u128::from(samples_per_sec) / 1_000_000_000 >= block as u128 {
            Demand::Frames(block)
        } else {
            Demand::Wait
        }
    }

    /// 受け取り終えた音の長さ。飛ばした時間も含む。
    fn received_time(&self, samples_per_sec: u32) -> Duration {
        let received = u128::from(self.received) * 1_000_000_000 / u128::from(samples_per_sec);
        self.skipped + Duration::from_nanos(received as u64)
    }
}

impl OutputStream for Stream<'_> {
    fn start(&mut self, mixed: u64) {
        self.mixed = mixed;
        self.opened_at = self.silent.start(mixed, self.opened_at);
    }

    fn demand(&mut self) -> Result<Demand, OsError> {
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(self.opened_at);
        let demand = self.timeline.demand(elapsed, self.samples_per_sec);
        // 残りを受け取ってから開き直す。混ぜる処理が追いつかないときは、残っていても開き直す。
        let late = self.retry_at.and_then(|at| now.checked_duration_since(at));
        self.is_reopening = late.is_some_and(|late| demand == Demand::Wait || late >= MAX_DELAY);
        Ok(if self.is_reopening {
            Demand::Reopen
        } else {
            demand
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

    /// `mixed`フレームを混ぜた後に`silent`を開き、求められなくなるまで受け取る。受け取った数と、最後に求められたことを返す。
    fn run(silent: &Silent, mixed: u64, wait: Duration) -> (u64, Demand) {
        let (mut received, mut last) = (0, Demand::Wait);
        silent
            .run(8000, &mut |stream| {
                stream.start(mixed);
                std::thread::sleep(wait);
                loop {
                    last = stream.demand()?;
                    let Demand::Frames(len) = last else {
                        return Ok(());
                    };
                    stream.submit(&vec![[0.0; 2]; len])?;
                    received += len as u64;
                }
            })
            .unwrap();
        (received, last)
    }

    #[test]
    fn 決めた時間の分を受け取ってから開き直す() {
        let (received, last) = run(&Silent::new(None), 0, Duration::from_millis(50));
        assert!(received >= 400, "{received}");
        assert_eq!(last, Demand::Wait);
        let (received, last) = run(
            &Silent::new(Some(Duration::from_millis(50))),
            0,
            Duration::from_millis(50),
        );
        assert!(received >= 400, "{received}");
        assert_eq!(last, Demand::Reopen);
        let (_, last) = run(
            &Silent::new(Some(Duration::from_secs(3600))),
            0,
            Duration::from_millis(50),
        );
        assert_eq!(last, Demand::Wait);
    }

    #[test]
    fn 混ぜる処理が追いつかなくても開き直す() {
        let silent = Silent::new(Some(Duration::ZERO));
        let result = silent.run(8000, &mut |stream| {
            assert_eq!(stream.demand()?, Demand::Reopen);
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(stream.demand()?, Demand::Frames(80));
            std::thread::sleep(MAX_DELAY);
            assert_eq!(stream.demand()?, Demand::Reopen);
            Ok(())
        });
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn 開き直しても時間が遅れない() {
        let silent = Silent::new(Some(Duration::ZERO));
        let start = Instant::now();
        let mut received = 0;
        for _ in 0..20 {
            received += run(&silent, received, Duration::ZERO).0;
            // 機器を探し直す時間に当たる。
            std::thread::sleep(Duration::from_millis(7));
        }
        let before = start.elapsed().as_millis() as u64 * 8;
        received += run(&silent, received, Duration::ZERO).0;
        let after = start.elapsed().as_millis() as u64 * 8;
        // 1ブロックに満たない端数だけが残る。
        assert!(
            received <= after + 80 && before < received + 80,
            "{received} {before} {after}"
        );
    }

    #[test]
    fn 続きでなければ今から数える() {
        let now = Instant::now();
        let time = now + Duration::from_secs(10);
        let silent = Silent::new(None);
        let set = || {
            *silent.lock() = Some(Mark {
                mixed: 80,
                time: now,
            })
        };
        assert_eq!(silent.start(0, time), time);
        set();
        assert_eq!(silent.start(80, time), now);
        // ほかの方式が、音を受け取った後。
        set();
        assert_eq!(silent.start(81, time), time);
        // 開き直すためではなく、出力を終えた後。
        let (received, _) = run(&silent, 0, Duration::from_millis(50));
        assert_eq!(silent.start(received, time), time);
    }
}
