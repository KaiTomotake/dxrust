//! 1つの音を重ねて鳴らすときの、1回分の再生。

use std::collections::VecDeque;

use super::{
    level::gains,
    loop_area::LoopArea,
    route::{PlayPlan, Route},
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

/// 位置の記録。`frame`番目の出力の時点の状態を表す。
#[derive(Debug, Clone)]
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
        // 読んだ後に、供給元の標本がそろうことがある。
        self.reader.chunk.clear();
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
        self.reader.route(area, self.looping, self.stop_at_loop_end)
    }

    /// `position`から再生するときの予定。`looping`は、全体を繰り返すか。
    pub(super) fn plan_from(&self, position: u64, area: LoopArea, looping: bool) -> PlayPlan {
        PlayPlan {
            position,
            route: self.reader.route(area, looping, false),
            frequency: self.params.frequency,
        }
    }

    /// 今の状態からの予定。止まっていれば、続きから再生するときのもの。
    pub(super) fn plan(&self, area: LoopArea) -> PlayPlan {
        let mut plan = self.plan_from(self.resume_position(), area, self.looping);
        plan.route.leaving = self.stop_at_loop_end && self.is_playing();
        plan
    }

    /// 今の状態からの予定を、供給元に伝える。
    pub(super) fn announce(&mut self, area: LoopArea) {
        let plan = self.plan(area);
        self.reader.announce(plan);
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
        // 短い繰り返しでは、読み直さないと、標本がそろった後も無音のままになる。
        if self.reader.source.is_incomplete() {
            self.reader.chunk.clear();
        }
        let mut finished = None;
        match route.advance(self.position, 0) {
            Ok(position) if position == self.position => {}
            // 範囲の終わり以降から始めたか、再生中に範囲が手前に変わったか、長さが0の音。
            moved => {
                self.phase = 0;
                self.position = moved.unwrap_or_else(|end| {
                    finished = Some(0);
                    end
                });
            }
        }
        let frequency = self.params.frequency;
        self.record(frame, frequency, route.clone());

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
        self.announce(area);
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
    /// 供給元に最後に伝えた予定。
    announced: Option<PlayPlan>,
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
            announced: None,
        }
    }

    fn route(&self, area: LoopArea, looping: bool, leaving: bool) -> Route {
        Route {
            total: self.total,
            area,
            looping,
            leaving,
            sections: self.source.sections(),
        }
    }

    fn announce(&mut self, plan: PlayPlan) {
        // 供給元は、予定にない位置の標本を用意していないことがある。
        if (self.announced.as_ref()).is_some_and(|announced| announced.route != plan.route) {
            self.chunk.clear();
        }
        self.source.plan(&plan);
        self.announced = Some(plan);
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
