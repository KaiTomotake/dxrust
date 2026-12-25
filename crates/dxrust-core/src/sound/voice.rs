//! 1つの音を重ねて鳴らすときの、1回分の再生。

use std::collections::VecDeque;

use super::{
    level::{amplitude, gains, pan_gains},
    loop_area::LoopArea,
    route::{PlayPlan, Route},
    source::{MAX_CHANNELS, SampleSource},
    spatial::{Emitter, LowPass, SoundListener, doppler, hear},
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
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Params {
    /// チャンネルごとの音量(100分の1デシベル)。
    pub(super) volumes: Vec<i32>,
    /// パン(100分の1デシベル)。
    pub(super) pan: i32,
    /// 再生する周波数(Hz)。
    pub(super) frequency: u32,
    /// 3D音響の音源。3D音響で鳴らす音だけで使う。
    pub(super) emitter: Emitter,
}

/// 混ぜる処理に渡す、すべての音に共通の値。
#[derive(Clone, Copy)]
pub(super) struct MixContext<'a> {
    /// 混ぜる範囲の先頭のフレームの番号。
    pub(super) frame: u64,
    pub(super) out_rate: u32,
    /// `true`なら、位置を進めない。
    pub(super) paused: bool,
    pub(super) listener: &'a SoundListener,
}

/// 3D音響で鳴らすための状態。
#[derive(Default)]
struct Spatial {
    /// 直前に混ぜた範囲の終わりでの聞こえ方。次の範囲では、ここから滑らかに変える。
    last: Option<Heard>,
    low_pass: LowPass,
    reverb_low_pass: LowPass,
}

/// 標本に掛ける値。
#[derive(Debug, Clone, Copy)]
struct Heard {
    gains: [f32; 2],
    reverb: f32,
    /// 低域通過フィルターに渡す値。
    low_pass: f32,
    reverb_low_pass: f32,
}

impl Heard {
    fn new(listener: &SoundListener, params: &Params) -> Self {
        let hearing = hear(listener, &params.emitter);
        let pan = pan_gains(params.pan);
        Self {
            gains: [0, 1].map(|side| hearing.gains[side] as f32 * pan[side]),
            reverb: hearing.reverb as f32,
            low_pass: LowPass::frequency(hearing.low_pass),
            reverb_low_pass: LowPass::frequency(hearing.reverb_low_pass),
        }
    }

    /// `self`から`to`までを`ratio`で補間する。
    fn lerp(&self, to: &Self, ratio: f32) -> Self {
        let lerp = |from: f32, to: f32| from + (to - from) * ratio;
        Self {
            gains: [0, 1].map(|side| lerp(self.gains[side], to.gains[side])),
            reverb: lerp(self.reverb, to.reverb),
            low_pass: lerp(self.low_pass, to.low_pass),
            reverb_low_pass: lerp(self.reverb_low_pass, to.reverb_low_pass),
        }
    }
}

/// これより大きい標本は、フィルターの計算があふれないように、この大きさに収める。
const MAX_SPATIAL_INPUT: f32 = 1e9;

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
    /// 3D音響で鳴らさない音では`None`。
    spatial: Option<Spatial>,
}

impl Voice {
    pub(super) fn new(source: Box<dyn SampleSource>, params: Params, is_3d: bool) -> Self {
        Self {
            reader: Reader::new(source),
            params,
            state: State::Stopped,
            position: 0,
            phase: 0,
            looping: false,
            stop_at_loop_end: false,
            snapshots: VecDeque::new(),
            spatial: is_3d.then(Spatial::default),
        }
    }

    /// ドップラー効果を含めて、実際に再生する周波数。
    pub(super) fn heard_frequency(&self, params: &Params, listener: &SoundListener) -> u32 {
        if self.spatial.is_none() {
            return params.frequency;
        }
        let frequency = f64::from(params.frequency) * doppler(listener, &params.emitter);
        (frequency.round() as u32).max(params.frequency.min(1))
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
        if let Some(spatial) = &mut self.spatial {
            *spatial = Spatial::default();
        }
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
    pub(super) fn plan_from(
        &self,
        position: u64,
        area: LoopArea,
        looping: bool,
        listener: &SoundListener,
    ) -> PlayPlan {
        PlayPlan {
            position,
            route: self.reader.route(area, looping, false),
            frequency: self.heard_frequency(&self.params, listener),
        }
    }

    /// 今の状態からの予定。止まっていれば、続きから再生するときのもの。
    pub(super) fn plan(&self, area: LoopArea, listener: &SoundListener) -> PlayPlan {
        let mut plan = self.plan_from(self.resume_position(), area, self.looping, listener);
        plan.route.leaving = self.stop_at_loop_end && self.is_playing();
        plan
    }

    /// 今の状態からの予定を、供給元に伝える。
    pub(super) fn announce(&mut self, area: LoopArea, listener: &SoundListener) {
        let plan = self.plan(area, listener);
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
    /// 3D音響で鳴らす音は、残響に送る音を`reverb`に加える。`reverb`の長さは、`output`と同じとする。
    pub(super) fn mix(
        &mut self,
        output: &mut [[f32; 2]],
        mut reverb: Option<&mut [f32]>,
        area: LoopArea,
        context: MixContext<'_>,
    ) {
        let MixContext {
            frame,
            out_rate,
            paused,
            listener,
        } = context;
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
        let frequency = self.heard_frequency(&self.params, listener);
        self.record(frame, frequency, route.clone());

        let gains = if self.spatial.is_some() {
            sum_gains(&self.params.volumes)
        } else {
            gains(
                &self.params.volumes,
                self.reader.channel_mask,
                self.params.pan,
            )
        };
        let heard = Heard::new(listener, &self.params);
        let count = output.len() as f32;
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
                let sample = [0, 1].map(|channel| {
                    if self.phase == 0 {
                        now[channel]
                    } else {
                        now[channel] + (next[channel] - now[channel]) * ratio
                    }
                });
                let sample = match &mut self.spatial {
                    None => sample,
                    Some(spatial) => {
                        let from = spatial.last.unwrap_or(heard);
                        let heard = from.lerp(&heard, (index + 1) as f32 / count);
                        let reverb = reverb.as_deref_mut().map(|reverb| &mut reverb[index]);
                        spatial.process(sample[0], &heard, reverb)
                    }
                };
                for channel in 0..2 {
                    output[channel] += sample[channel];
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
        if let Some(spatial) = &mut self.spatial {
            spatial.last = Some(heard);
        }
        if let Some(count) = finished {
            let frame = frame + count;
            self.state = State::Finished(frame);
            self.record(frame, 0, route);
        }
        self.announce(area, listener);
    }
}

/// すべてのチャンネルの音を足し合わせて、1つ目の値にする倍率を求める。
fn sum_gains(volumes: &[i32]) -> [[f32; 2]; MAX_CHANNELS] {
    let mut gains = [[0.0; 2]; MAX_CHANNELS];
    for (gain, &volume) in gains.iter_mut().zip(volumes) {
        gain[0] = amplitude(volume);
    }
    gains
}

impl Spatial {
    /// 1つの標本を左右に振り分け、残響に送る。
    fn process(&mut self, sample: f32, heard: &Heard, reverb: Option<&mut f32>) -> [f32; 2] {
        // フィルターに入れた非数や無限大は、その後のすべての音に残る。
        let sample = if sample.is_finite() {
            sample.clamp(-MAX_SPATIAL_INPUT, MAX_SPATIAL_INPUT)
        } else {
            0.0
        };
        if let Some(reverb) = reverb {
            let sample = self.reverb_low_pass.process(sample, heard.reverb_low_pass);
            *reverb += sample * heard.reverb;
        }
        let sample = self.low_pass.process(sample, heard.low_pass);
        heard.gains.map(|gain| sample * gain)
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
