//! 動画の再生位置の計算。OSの機能を使わない。
//!
//! 動画の中の時刻は100ナノ秒を、時計はマイクロ秒を単位とする。

/// 1秒を100ナノ秒で表した数。
const SECOND: u64 = 10_000_000;

/// 1秒当たりのフレームの数を表す分数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FrameRate {
    numerator: u32,
    denominator: u32,
}

impl FrameRate {
    /// 分子か分母が0なら、毎秒60フレームとする。原典が、このときの1フレームの時間に使う値と同じ。
    pub(super) fn new(numerator: u32, denominator: u32) -> Self {
        if numerator == 0 || denominator == 0 {
            Self {
                numerator: 60,
                denominator: 1,
            }
        } else {
            Self {
                numerator,
                denominator,
            }
        }
    }

    /// `time`に表示するフレームの番号。
    pub(super) fn frame_at(self, time: u64) -> u64 {
        let frame = u128::from(time) * u128::from(self.numerator)
            / (u128::from(self.denominator) * u128::from(SECOND));
        u64::try_from(frame).unwrap_or(u64::MAX)
    }

    /// `frame`を表示し始める時刻。`frame_at`に渡すと`frame`になるように、端数は切り上げる。
    pub(super) fn time_of(self, frame: u64) -> u64 {
        let time = (u128::from(frame) * u128::from(self.denominator) * u128::from(SECOND))
            .div_ceil(u128::from(self.numerator));
        u64::try_from(time).unwrap_or(u64::MAX)
    }

    /// 1フレームの時間の4分の1。ファイルに書かれた時刻の、丸めによる誤差とみなす幅。
    fn tolerance(self) -> u64 {
        self.time_of(1) / 4
    }

    /// ファイルに書かれた時刻のフレームの番号。
    pub(super) fn frame_of_timestamp(self, timestamp: i64) -> u64 {
        let time = u64::try_from(timestamp).unwrap_or(0);
        self.frame_at(time.saturating_add(self.tolerance()))
    }

    /// 長さが`duration`の動画のフレームの数。1より小さくはならない。
    pub(super) fn total_frames(self, duration: u64) -> u64 {
        self.frame_at(duration.saturating_add(self.tolerance()))
            .max(1)
    }

    /// `frame`を表示し始める時刻(ミリ秒)。端数は切り捨てる。
    pub(super) fn milli_seconds_of(self, frame: u64) -> u64 {
        let time =
            u128::from(frame) * u128::from(self.denominator) * 1000 / u128::from(self.numerator);
        u64::try_from(time).unwrap_or(u64::MAX)
    }

    /// 1フレームの時間(マイクロ秒)。端数は切り捨てる。
    pub(super) fn one_frame_micro_seconds(self) -> u64 {
        u64::from(self.denominator) * 1_000_000 / u64::from(self.numerator)
    }
}

/// `Timeline::advance`で進めた結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// 同じフレームを表示し続ける。
    Same,
    /// 先のフレームに進んだ。
    Forward,
    /// 終わりに達し、先頭に戻って続けた。
    Restarted,
}

/// 動画の再生位置。
#[derive(Debug)]
pub(super) struct Timeline {
    rate: FrameRate,
    total: u64,
    frame: u64,
    speed: f64,
    looping: bool,
    /// 再生中なら、基準にする時計の値と、その時点の動画の中の時刻。
    playing: Option<(u64, u64)>,
}

impl Timeline {
    /// 先頭で止まった状態で作る。`total`は1以上でなければならない。
    pub(super) fn new(rate: FrameRate, total: u64) -> Self {
        Self {
            rate,
            total,
            frame: 0,
            speed: 1.0,
            looping: false,
            playing: None,
        }
    }

    pub(super) fn rate(&self) -> FrameRate {
        self.rate
    }

    pub(super) fn total(&self) -> u64 {
        self.total
    }

    pub(super) fn frame(&self) -> u64 {
        self.frame
    }

    pub(super) fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    /// 今のフレームを表示し始める時刻。
    pub(super) fn frame_time(&self) -> u64 {
        self.rate.time_of(self.frame)
    }

    /// 動画の中の、今の時刻。
    pub(super) fn time(&self, now: u64) -> u64 {
        match self.playing {
            Some((start, time)) => {
                // 大きすぎる値は、`u64`への変換で上限になる。
                let elapsed = now.saturating_sub(start) as f64 * 10.0 * self.speed;
                time.saturating_add(elapsed as u64)
            }
            None => self.frame_time(),
        }
    }

    /// 今のフレームから再生を始める。
    pub(super) fn play(&mut self, now: u64, looping: bool) {
        self.looping = looping;
        self.playing = Some((now, self.frame_time()));
    }

    /// 今のフレームで止める。
    pub(super) fn stop(&mut self) {
        self.playing = None;
    }

    /// `frame`に移る。再生中なら、そこから再生を続ける。
    pub(super) fn seek(&mut self, now: u64, frame: u64) {
        self.frame = frame;
        if self.playing.is_some() {
            self.playing = Some((now, self.frame_time()));
        }
    }

    pub(super) fn set_speed(&mut self, now: u64, speed: f64) {
        // ここまでは、前の速度で進んだものとする。
        let time = self.time(now);
        if self.playing.is_some() {
            self.playing = Some((now, time));
        }
        self.speed = speed;
    }

    /// 再生中なら、`now`のフレームまで進める。
    ///
    /// 繰り返さない動画は、最後のフレームを表示する時間が終わると、最後のフレームで止まる。
    pub(super) fn advance(&mut self, now: u64) -> Step {
        if self.playing.is_none() {
            return Step::Same;
        }
        let time = self.time(now);
        let end = self.rate.time_of(self.total);
        if time >= end {
            if self.looping {
                let time = time % end;
                self.playing = Some((now, time));
                self.frame = self.rate.frame_at(time);
                return Step::Restarted;
            }
            self.stop();
        }
        let frame = self.rate.frame_at(time).min(self.total - 1);
        if frame > self.frame {
            self.frame = frame;
            Step::Forward
        } else {
            Step::Same
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NTSC: FrameRate = FrameRate {
        numerator: 30000,
        denominator: 1001,
    };

    fn rate(frames: u32) -> FrameRate {
        FrameRate::new(frames, 1)
    }

    #[test]
    fn 時刻とフレームの番号を変換する() {
        // 1/25秒は400000。
        for (time, frame) in [(0, 0), (399_999, 0), (400_000, 1), (10_000_000, 25)] {
            assert_eq!(rate(25).frame_at(time), frame, "{time}");
        }
        assert_eq!(rate(25).time_of(3), 1_200_000);
        // 1/30秒は333333.3…なので、切り上げる。
        assert_eq!(rate(30).time_of(1), 333_334);
        // 1001/30000秒は333666.6…。
        assert_eq!(NTSC.time_of(1), 333_667);
        assert_eq!(NTSC.time_of(30000), 10_010_000_000);
        for rate in [
            rate(24),
            rate(30),
            rate(60),
            NTSC,
            FrameRate::new(24000, 1001),
        ] {
            for frame in (0..200).chain([1_000_000, 1_000_001]) {
                assert_eq!(rate.frame_at(rate.time_of(frame)), frame, "{rate:?}");
                assert_eq!(
                    rate.frame_at(rate.time_of(frame + 1) - 1),
                    frame,
                    "{rate:?}"
                );
            }
        }
        assert_eq!(rate(1).time_of(u64::MAX), u64::MAX);
        assert_eq!(FrameRate::new(u32::MAX, 1).frame_at(u64::MAX), u64::MAX);
    }

    #[test]
    fn フレームレートがなければ毎秒60フレームとする() {
        assert_eq!(FrameRate::new(0, 1), rate(60));
        assert_eq!(FrameRate::new(30, 0), rate(60));
        assert_eq!(FrameRate::new(30, 2).time_of(1), 666_667);
    }

    #[test]
    fn ファイルの時刻の丸めによる誤差を許す() {
        // 30分の1秒の3倍は1000000で、切り捨てを重ねた値は999999。
        assert_eq!(rate(30).frame_of_timestamp(999_999), 3);
        // 1フレームの4分の1(83333)より前なら、1つ前のフレームとする。
        assert_eq!(rate(30).frame_of_timestamp(1_000_000 - 83_333), 3);
        assert_eq!(rate(30).frame_of_timestamp(1_000_000 - 83_335), 2);
        assert_eq!(rate(30).frame_of_timestamp(-5), 0);
        // 10フレームの長さを、切り捨てた1フレームの時間の10倍で書いたファイル。
        assert_eq!(rate(30).total_frames(3_333_330), 10);
        assert_eq!(rate(30).total_frames(3_333_333 + 200_000), 10);
        assert_eq!(rate(30).total_frames(0), 1);
    }

    #[test]
    fn 表示用の時間に変換する() {
        assert_eq!(rate(30).milli_seconds_of(1), 33);
        assert_eq!(rate(30).milli_seconds_of(29), 966);
        assert_eq!(NTSC.milli_seconds_of(100), 3336);
        assert_eq!(rate(30).one_frame_micro_seconds(), 33_333);
        assert_eq!(NTSC.one_frame_micro_seconds(), 33_366);
    }

    /// 毎秒10フレームで5フレームの動画。1フレームは100000マイクロ秒。
    fn timeline() -> Timeline {
        Timeline::new(rate(10), 5)
    }

    #[test]
    fn 時計に合わせて進み最後のフレームで止まる() {
        let mut timeline = timeline();
        assert_eq!(timeline.advance(5_000_000), Step::Same);
        assert_eq!((timeline.frame(), timeline.is_playing()), (0, false));

        timeline.play(1_000_000, false);
        assert_eq!(timeline.advance(1_099_999), Step::Same);
        assert_eq!(timeline.advance(1_100_000), Step::Forward);
        assert_eq!(timeline.frame(), 1);
        assert_eq!(timeline.time(1_150_000), 1_500_000);
        // 途中のフレームを飛ばす。
        assert_eq!(timeline.advance(1_450_000), Step::Forward);
        assert_eq!((timeline.frame(), timeline.is_playing()), (4, true));
        assert_eq!(timeline.advance(1_499_999), Step::Same);
        assert!(timeline.is_playing());
        assert_eq!(timeline.advance(1_500_000), Step::Same);
        assert_eq!((timeline.frame(), timeline.is_playing()), (4, false));
        assert_eq!(timeline.time(9_000_000), 4_000_000);
    }

    #[test]
    fn 一度に終わりを過ぎても最後のフレームに進む() {
        let mut timeline = timeline();
        timeline.play(0, false);
        assert_eq!(timeline.advance(u64::MAX), Step::Forward);
        assert_eq!((timeline.frame(), timeline.is_playing()), (4, false));
    }

    #[test]
    fn 繰り返すときは過ぎた時間を引き継ぐ() {
        let mut timeline = timeline();
        timeline.play(0, true);
        timeline.advance(400_000);
        assert_eq!(timeline.advance(730_000), Step::Restarted);
        assert_eq!((timeline.frame(), timeline.is_playing()), (2, true));
        assert_eq!(timeline.time(730_000), 2_300_000);
        assert_eq!(timeline.advance(799_999), Step::Same);
        assert_eq!(timeline.advance(800_000), Step::Forward);
        // 番号が進んでいても、終わりを過ぎたことが分かる。
        assert_eq!(timeline.advance(1_400_000), Step::Restarted);
        assert_eq!(timeline.frame(), 4);
    }

    #[test]
    fn 止めた位置から続ける() {
        let mut timeline = timeline();
        timeline.play(0, false);
        timeline.advance(250_000);
        timeline.stop();
        // 止めている間は進まない。続きは、フレームの始まりからとする。
        assert_eq!(timeline.advance(900_000), Step::Same);
        timeline.play(1_000_000, false);
        assert_eq!(timeline.advance(1_099_999), Step::Same);
        assert_eq!(timeline.advance(1_100_000), Step::Forward);
        assert_eq!(timeline.frame(), 3);
    }

    #[test]
    fn 位置を変える() {
        let mut timeline = timeline();
        timeline.seek(0, 3);
        assert_eq!((timeline.frame(), timeline.is_playing()), (3, false));
        timeline.play(0, false);
        timeline.seek(50_000, 1);
        assert_eq!(timeline.time(50_000), 1_000_000);
        assert_eq!(timeline.advance(149_999), Step::Same);
        assert_eq!(timeline.advance(150_000), Step::Forward);
        assert_eq!(timeline.frame(), 2);
    }

    #[test]
    fn 途中で速度を変える() {
        let mut timeline = timeline();
        timeline.set_speed(0, 0.5);
        timeline.play(0, false);
        assert_eq!(timeline.time(100_000), 500_000);
        timeline.set_speed(100_000, 2.0);
        assert_eq!(timeline.time(100_000), 500_000);
        assert_eq!(timeline.time(150_000), 1_500_000);
        // 計算できないほど速くても、終わりで止まる。
        timeline.set_speed(150_000, f64::MAX);
        timeline.advance(150_001);
        assert_eq!((timeline.frame(), timeline.is_playing()), (4, false));
    }
}
