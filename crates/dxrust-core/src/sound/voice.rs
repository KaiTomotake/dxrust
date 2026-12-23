//! 1つの音を重ねて鳴らすときの、1回分の再生。

use std::collections::VecDeque;

use super::{
    level::gains,
    loop_area::LoopArea,
    source::{MAX_CHANNELS, SampleSource},
};

/// 供給元から一度に読むサンプル数。
const CHUNK_SAMPLES: usize = 256;

/// 残しておく位置の記録の数。出力機器の遅れより長い間の記録があればよい。
const MAX_SNAPSHOTS: usize = 64;

/// 音の再生方法です。DxLibの`DX_PLAYTYPE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlayType {
    /// 再生を始め、終わるまで待ちます。
    Normal,
    /// 再生を始め、待たずに戻ります。
    Back,
    /// 繰り返しの再生を始め、待たずに戻ります。
    Loop,
}

/// 再生位置の数え方です。DxLibの`DX_SOUNDCURRENTTIME_TYPE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SoundCurrentTimeType {
    /// 出力機器が再生し終えた位置。聞こえている音に近く、滑らかに増えます。
    #[default]
    LowLevel,
    /// ミキサーが混ぜ終えた位置。出力機器に渡した分だけ、聞こえている音より先に進みます。
    Soft,
}

/// 音量などの設定。再生ごとに変えられる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Params {
    /// チャンネルごとの音量(100分の1デシベル)。
    pub(super) volumes: Vec<i32>,
    /// パン(100分の1デシベル)。
    pub(super) pan: i32,
    /// 再生する周波数(Hz)。
    pub(super) frequency: u32,
}

/// 再生を折り返す、または終える位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Route {
    end: u64,
    /// 終わりに達したときに戻る位置。`None`なら再生を終える。
    restart: Option<u64>,
}

impl Route {
    /// `position`から`count`サンプル進んだ位置。再生を終えたら`Err`で終わりの位置を返す。
    ///
    /// 終わり以降の位置は、終わりに達したものとみなす。
    fn advance(self, position: u64, count: u128) -> Result<u64, u64> {
        let target = u128::from(position.min(self.end)) + count;
        let Some(over) = target.checked_sub(self.end.into()) else {
            return Ok(target as u64);
        };
        match self.restart {
            Some(restart) if restart < self.end => {
                let length = u128::from(self.end - restart);
                Ok(restart + (over % length) as u64)
            }
            _ => Err(self.end),
        }
    }
}

/// 位置の記録。`frame`番目の出力の時点の状態を表す。
#[derive(Debug, Clone, Copy)]
struct Snapshot {
    frame: u64,
    position: u64,
    phase: u32,
    /// 記録の後に進む速さ(Hz)。止まっていれば0。
    frequency: u32,
    route: Route,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Stopped,
    Playing,
    /// 最後まで再生した。値は、音が終わった出力フレームの番号。その後に止めたときは0。
    Finished(u64),
}

pub(super) struct Voice {
    reader: Reader,
    pub(super) params: Params,
    state: State,
    position: u64,
    /// `position`からの端数。出力のサンプリング周波数を分母とする。
    phase: u32,
    looping: bool,
    /// 次にループの終わりに達したときに、再生を終える。
    stop_at_loop_end: bool,
    snapshots: VecDeque<Snapshot>,
}

impl Voice {
    pub(super) fn new(source: Box<dyn SampleSource>, params: Params) -> Self {
        Self {
            reader: Reader::new(source),
            params,
            state: State::Stopped,
            position: 0,
            phase: 0,
            looping: false,
            stop_at_loop_end: false,
            snapshots: VecDeque::new(),
        }
    }

    pub(super) fn is_playing(&self) -> bool {
        self.state == State::Playing
    }

    /// 出力機器が`played`フレームを再生し終えた時点で、まだ聞こえているか。
    pub(super) fn is_audible(&self, played: u64) -> bool {
        match self.state {
            State::Stopped => false,
            State::Playing => true,
            State::Finished(frame) => played < frame,
        }
    }

    pub(super) fn position(&self) -> u64 {
        self.position
    }

    /// 続きから再生するときの位置。最後まで再生した後は、先頭とする。
    pub(super) fn resume_position(&self) -> u64 {
        match self.state {
            State::Finished(_) => 0,
            State::Stopped | State::Playing => self.position,
        }
    }

    /// 出力機器が`played`フレームを再生し終えた時点の位置。
    pub(super) fn played_position(&self, played: u64, out_rate: u32) -> u64 {
        let snapshot = self
            .snapshots
            .iter()
            .rev()
            .find(|snapshot| snapshot.frame <= played)
            .or(self.snapshots.front());
        let Some(snapshot) = snapshot else {
            return self.position;
        };
        let elapsed = played.saturating_sub(snapshot.frame);
        let phase =
            u128::from(snapshot.phase) + u128::from(elapsed) * u128::from(snapshot.frequency);
        let count = phase / u128::from(out_rate);
        if count == 0 {
            return snapshot.position;
        }
        let (Ok(position) | Err(position)) = snapshot.route.advance(snapshot.position, count);
        position
    }

    pub(super) fn play(&mut self, position: u64, looping: bool, frame: u64) {
        self.state = State::Playing;
        self.looping = looping;
        self.stop_at_loop_end = false;
        self.move_to(position, frame);
    }

    pub(super) fn stop(&mut self, frame: u64) {
        if let State::Finished(_) = self.state {
            self.state = State::Finished(0);
            self.snapshots.clear();
        } else {
            self.state = State::Stopped;
            self.move_to(self.position, frame);
        }
    }

    pub(super) fn stop_at_loop_end(&mut self) {
        self.stop_at_loop_end = true;
    }

    /// 位置を変える。次に混ぜる`frame`から、新しい位置の音を鳴らす。
    pub(super) fn move_to(&mut self, position: u64, frame: u64) {
        self.position = position;
        self.phase = 0;
        if let State::Finished(_) = self.state {
            self.state = State::Stopped;
        }
        self.snapshots.clear();
        self.snapshots.push_back(Snapshot {
            frame,
            position,
            phase: 0,
            frequency: 0,
            route: self.route(LoopArea::default()),
        });
    }

    fn route(&self, area: LoopArea) -> Route {
        let total = self.reader.total;
        let restart = if self.stop_at_loop_end {
            None
        } else {
            area.start.or(self.looping.then_some(0))
        };
        Route {
            end: area.end.map_or(total, |end| end.min(total)),
            restart,
        }
    }

    fn record(&mut self, frame: u64, frequency: u32, route: Route) {
        if self.snapshots.len() == MAX_SNAPSHOTS {
            self.snapshots.pop_front();
        }
        self.snapshots.push_back(Snapshot {
            frame,
            position: self.position,
            phase: self.phase,
            frequency,
            route,
        });
    }

    /// `output`に音を加え、位置を進める。`output`は、左右の標本の組が並ぶ。
    ///
    /// `frame`は`output`の先頭のフレームの番号。`paused`なら、位置を進めない。
    pub(super) fn mix(
        &mut self,
        output: &mut [[f32; 2]],
        area: LoopArea,
        frame: u64,
        out_rate: u32,
        paused: bool,
    ) {
        if self.state != State::Playing {
            return;
        }
        let route = self.route(area);
        if paused {
            self.record(frame, 0, route);
            return;
        }
        let mut finished = None;
        if self.position >= route.end {
            // 範囲の終わり以降から始めたか、再生中に範囲が手前に変わったか、長さが0の音。
            match route.advance(self.position, 0) {
                Ok(position) => self.position = position,
                Err(end) => {
                    self.position = end;
                    finished = Some(0);
                }
            }
            self.phase = 0;
        }
        let frequency = self.params.frequency;
        self.record(frame, frequency, route);

        let gains = gains(
            &self.params.volumes,
            self.reader.channel_mask,
            self.params.pan,
        );
        let mut current = None;
        if finished.is_none() {
            for (index, output) in output.iter_mut().enumerate() {
                let [now, next] = *current.get_or_insert_with(|| {
                    let next = route.advance(self.position, 1).ok();
                    [Some(self.position), next].map(|position| {
                        position.map_or([0.0; 2], |position| self.reader.stereo(position, &gains))
                    })
                });
                let ratio = (f64::from(self.phase) / f64::from(out_rate)) as f32;
                for channel in 0..2 {
                    output[channel] += if self.phase == 0 {
                        now[channel]
                    } else {
                        now[channel] + (next[channel] - now[channel]) * ratio
                    };
                }

                let phase = u64::from(self.phase) + u64::from(frequency);
                self.phase = (phase % u64::from(out_rate)) as u32;
                let count = phase / u64::from(out_rate);
                if count > 0 {
                    current = None;
                    match route.advance(self.position, count.into()) {
                        Ok(position) => self.position = position,
                        Err(end) => {
                            self.position = end;
                            self.phase = 0;
                            finished = Some(index as u64 + 1);
                            break;
                        }
                    }
                }
            }
        }
        if let Some(count) = finished {
            let frame = frame + count;
            self.state = State::Finished(frame);
            self.record(frame, 0, route);
        }
    }
}

/// 供給元から標本をまとめて読み、左右にまとめて返す。
struct Reader {
    source: Box<dyn SampleSource>,
    channels: usize,
    channel_mask: u32,
    total: u64,
    chunk: Vec<f32>,
    /// `chunk`の先頭の標本の位置。
    start: u64,
}

impl Reader {
    fn new(source: Box<dyn SampleSource>) -> Self {
        let format = source.format();
        Self {
            channels: usize::from(format.channels).clamp(1, MAX_CHANNELS),
            channel_mask: format.channel_mask,
            total: source.total_samples(),
            source,
            chunk: Vec::new(),
            start: 0,
        }
    }

    /// `position`の標本を左右にまとめる。`position`は、音の長さより小さくなければならない。
    fn stereo(&mut self, position: u64, gains: &[[f32; 2]; MAX_CHANNELS]) -> [f32; 2] {
        let len = (self.chunk.len() / self.channels) as u64;
        if position < self.start || position - self.start >= len {
            let count = (self.total - position).min(CHUNK_SAMPLES as u64) as usize;
            self.chunk.resize(count * self.channels, 0.0);
            self.source.read(position, &mut self.chunk);
            self.start = position;
        }
        let at = (position - self.start) as usize * self.channels;
        let samples = &self.chunk[at..at + self.channels];
        let mut stereo = [0.0; 2];
        for (sample, gain) in samples.iter().zip(gains) {
            stereo[0] += sample * gain[0];
            stereo[1] += sample * gain[1];
        }
        stereo
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 折り返しながら進む() {
        let route = Route {
            end: 10,
            restart: Some(4),
        };
        for (position, count, expected) in [
            (0, 0, 0),
            (0, 9, 9),
            (0, 10, 4),
            (9, 1, 4),
            (9, 7, 4),
            (9, 6, 9),
            (0, 1_000_001, 5),
            // 終わり以降の位置からは、すぐに戻る。
            (10, 0, 4),
            (12, 0, 4),
            (12, 1, 5),
        ] {
            assert_eq!(
                route.advance(position, count),
                Ok(expected),
                "{position}+{count}"
            );
        }
    }

    #[test]
    fn 戻る位置がなければ終わる() {
        let route = Route {
            end: 10,
            restart: None,
        };
        assert_eq!(route.advance(0, 9), Ok(9));
        assert_eq!(route.advance(0, 10), Err(10));
        assert_eq!(route.advance(0, u128::from(u64::MAX) * 2), Err(10));
        assert_eq!(route.advance(11, 0), Err(10));
        // 長さが0の音は、繰り返せない。
        let empty = Route {
            end: 0,
            restart: Some(0),
        };
        assert_eq!(empty.advance(0, 0), Err(0));
    }
}
