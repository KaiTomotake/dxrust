use std::collections::BTreeMap;

use super::{
    beep::Beep,
    level::{milli_seconds_to_samples, samples_to_milli_seconds},
    loop_area::LoopArea,
    player::SamplePlayer,
    reverb::{Reverb, ReverbBuffer, SoundReverbParam},
    route::PlayPlan,
    source::SampleSource,
    spatial::{Emitter, NextEmitter, SoundListener, check_radius, check_vector},
    voice::{MixContext, Params, SoundCurrentTimeType, Voice},
};
use crate::{Error, SoundDataError, SoundFormat, math::VectorD};

/// ミキサーに登録した音の識別子です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SoundId(u64);

/// すべての音を混ぜて、ステレオの音にします。
///
/// 出力機器には触れません。[`Mixer::render`]を呼ぶたびに、続きの音を作ります。
pub struct Mixer {
    samples_per_sec: u32,
    sounds: BTreeMap<SoundId, MixerSound>,
    players: BTreeMap<SoundId, SamplePlayer>,
    next_id: u64,
    /// これまでに混ぜたフレームの数。
    mixed: u64,
    paused: bool,
    /// 取り除いた後、まだ破棄していない音。
    finished: Vec<MixerSound>,
    listener: SoundListener,
    beep: Beep,
}

/// 音の再生の仕方の変更です。[`Mixer::plan`]に渡します。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanChange {
    /// [`Mixer::play`]。
    Play {
        /// 全体を繰り返すか。
        looping: bool,
        /// 先頭から始めるか。
        top_position: bool,
    },
    /// [`Mixer::stop`]で、今の周回の終わりで止める。
    StopAtLoopEnd,
    /// [`Mixer::set_position`]。
    Position(u64),
    /// [`Mixer::set_loop_area`]。
    LoopArea(LoopArea),
}

impl Mixer {
    /// 出力のサンプリング周波数を指定して作ります。0は1として扱います。
    pub fn new(samples_per_sec: u32) -> Self {
        Self {
            samples_per_sec: samples_per_sec.max(1),
            sounds: BTreeMap::new(),
            players: BTreeMap::new(),
            next_id: 0,
            mixed: 0,
            paused: false,
            finished: Vec::new(),
            listener: SoundListener::default(),
            beep: Beep::default(),
        }
    }

    /// 3D音響で、音を聞く側の状態を返します。変えると、次に混ぜる音から適用します。
    pub fn listener_mut(&mut self) -> &mut SoundListener {
        &mut self.listener
    }

    /// ビープ音の周波数(Hz)を設定します。鳴っている間に変えると、続けて新しい高さで鳴らします。
    ///
    /// # Errors
    ///
    /// 1から22050までにないときは[`Error::InvalidArgument`]。
    pub fn set_beep_frequency(&mut self, frequency: u32) -> Result<(), Error> {
        self.beep.set_frequency(frequency)
    }

    /// ビープ音を鳴らし続けるか、止めます。
    pub fn set_beep_playing(&mut self, playing: bool) {
        self.beep.set_playing(playing);
    }

    /// これまでに混ぜたフレームの数を返します。
    pub fn mixed(&self) -> u64 {
        self.mixed
    }

    /// 音を登録します。`source`は、同時に重ねて鳴らせる数だけ渡します。
    ///
    /// 供給元はどれも、同じ形式と長さでなければなりません。1つ目の供給元の形式と長さを、音の形式と長さとします。
    pub fn add<S: SampleSource + 'static>(
        &mut self,
        source: S,
        others: impl IntoIterator<Item = S>,
    ) -> SoundId {
        self.add_sound(source, others, false)
    }

    /// 3D音響で鳴らす音を登録します。引数は[`Self::add`]と同じです。
    ///
    /// 音源は原点に置きます。すべてのチャンネルの音を足し合わせ、リスナーとの位置の関係に合わせて鳴らします。
    pub fn add_3d<S: SampleSource + 'static>(
        &mut self,
        source: S,
        others: impl IntoIterator<Item = S>,
    ) -> SoundId {
        self.add_sound(source, others, true)
    }

    fn add_sound<S: SampleSource + 'static>(
        &mut self,
        source: S,
        others: impl IntoIterator<Item = S>,
        is_3d: bool,
    ) -> SoundId {
        let format = source.format();
        let params = Params {
            volumes: vec![0; format.channels.into()],
            pan: 0,
            frequency: format.samples_per_sec,
            emitter: Emitter::default(),
        };
        let total_samples = source.total_samples();
        let voices = std::iter::once(source)
            .chain(others)
            .map(|source| Voice::new(Box::new(source), params.clone(), is_3d))
            .collect();
        let mut sound = MixerSound {
            samples_per_sec: format.samples_per_sec,
            total_samples,
            voices,
            current: 0,
            next: NextPlay {
                volumes: vec![None; params.volumes.len()],
                ..NextPlay::default()
            },
            params,
            loop_area: LoopArea::default(),
            delete_on_finish: false,
            released: false,
            reverb: is_3d.then(Reverb::default),
        };
        sound.announce(&self.listener);
        let id = self.new_id();
        self.sounds.insert(id, sound);
        id
    }

    fn new_id(&mut self) -> SoundId {
        let id = SoundId(self.next_id);
        self.next_id += 1;
        id
    }

    /// 標本を追加しながら再生するプレイヤーを登録します。
    ///
    /// # Errors
    ///
    /// 形式を扱えないときは[`SoundDataError::UnsupportedFormat`]。
    pub fn add_player(&mut self, format: SoundFormat) -> Result<SoundId, SoundDataError> {
        let player = SamplePlayer::new(format, self.samples_per_sec)?;
        let id = self.new_id();
        self.players.insert(id, player);
        Ok(id)
    }

    /// プレイヤーを取り除いて返します。
    pub fn remove_player(&mut self, id: SoundId) -> Option<SamplePlayer> {
        self.players.remove(&id)
    }

    /// 登録したプレイヤーを返します。
    pub fn player_mut(&mut self, id: SoundId) -> Option<&mut SamplePlayer> {
        self.players.get_mut(&id)
    }

    /// 登録したプレイヤーの数を返します。
    pub fn player_count(&self) -> usize {
        self.players.len()
    }

    /// すべてのプレイヤーを、作った直後の状態に戻します。戻り値は[`SamplePlayer::reset`]と同じです。
    #[must_use = "ミキサーのロックを手放してから破棄してください"]
    pub fn reset_players(&mut self) -> Vec<SamplePlayer> {
        self.players.values_mut().map(SamplePlayer::reset).collect()
    }

    /// 音の持ち主がいなくなったことを伝えます。
    ///
    /// すぐに破棄できるときは、その音を返します。[`MixerSound::set_delete_on_finish`]を設定した音が鳴っている
    /// 間は、鳴り終わるまで残します。
    pub fn release(&mut self, id: SoundId) -> Option<MixerSound> {
        let sound = self.sounds.get_mut(&id)?;
        if sound.delete_on_finish && sound.is_sounding() {
            sound.released = true;
            None
        } else {
            self.sounds.remove(&id)
        }
    }

    /// 登録した音を返します。
    pub fn sound(&self, id: SoundId) -> Option<&MixerSound> {
        self.sounds.get(&id)
    }

    /// 登録した音を、設定を変えられる形で返します。
    pub fn sound_mut(&mut self, id: SoundId) -> Option<&mut MixerSound> {
        self.sounds.get_mut(&id)
    }

    /// 登録した音の数を返します。鳴り終わるのを待って破棄する音も含みます。
    pub fn sound_count(&self) -> usize {
        self.sounds.len()
    }

    /// 登録したすべての音を、設定を変えられる形で返します。
    pub fn sounds_mut(&mut self) -> impl Iterator<Item = &mut MixerSound> {
        self.sounds.values_mut()
    }

    /// すべての音の再生位置を止めるか、再び進めます。止めている間は、無音を作ります。
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// すべての音の再生と残響を止めます。プレイヤーとビープ音は止めません。
    ///
    /// 鳴り終わるのを待っていた音は取り除きます。[`Self::take_finished`]で受け取ってください。
    pub fn stop_all(&mut self) {
        for sound in self.sounds.values_mut() {
            sound.stop(self.mixed, &self.listener);
            if let Some(reverb) = &mut sound.reverb {
                reverb.stop();
            }
        }
        self.remove_finished();
    }

    fn remove_finished(&mut self) {
        let finished = self
            .sounds
            .extract_if(.., |_, sound| sound.released && !sound.is_sounding());
        self.finished.extend(finished.map(|(_, sound)| sound));
    }

    /// 持ち主がいなくなり、鳴り終わったために取り除いた音を返します。
    #[must_use = "ミキサーのロックを手放してから破棄してください"]
    pub fn take_finished(&mut self) -> Vec<MixerSound> {
        std::mem::take(&mut self.finished)
    }

    /// 続きの音を作り、`output`に書き込みます。値は-1から1までを超えることがあります。
    ///
    /// 計算できる範囲を超えた値は、0にします。鳴り終わるのを待っていた音は、鳴り終わると取り除きます。
    /// [`Self::take_finished`]で受け取ってください。
    pub fn render(&mut self, output: &mut [[f32; 2]]) {
        output.fill([0.0; 2]);
        let context = MixContext {
            frame: self.mixed,
            out_rate: self.samples_per_sec,
            paused: self.paused,
            listener: &self.listener,
        };
        for sound in self.sounds.values_mut() {
            sound.mix(output, context);
        }
        if !self.paused {
            self.beep.mix(output, self.samples_per_sec);
            for player in self.players.values_mut() {
                player.mix(output, self.mixed);
            }
        }
        for value in output.as_flattened_mut() {
            if !value.is_finite() {
                *value = 0.0;
            }
        }
        self.remove_finished();
        self.mixed += output.len() as u64;
    }

    /// 音の再生を始めます。
    ///
    /// 重ねて鳴らせる数だけ順番に使い、使い切ると、最も古い再生を止めて使います。ループ範囲を設定した音は、
    /// 重ねずに、前の再生を止めます。
    ///
    /// `top_position`が`false`なら、直前の再生の位置の続きから始めます。そのとき、次に使う分がまだ
    /// 再生中なら何もしません。
    pub fn play(&mut self, id: SoundId, looping: bool, top_position: bool) {
        let frame = self.mixed;
        if let Some(sound) = self.sounds.get_mut(&id) {
            sound.play(looping, top_position, frame, &self.listener);
        }
    }

    /// 音の再生を止めます。`next_loop_end`が`true`なら、今の周回の終わりで止めます。
    pub fn stop(&mut self, id: SoundId, next_loop_end: bool) {
        let frame = self.mixed;
        let Some(sound) = self.sounds.get_mut(&id) else {
            return;
        };
        if next_loop_end {
            sound.voices.iter_mut().for_each(Voice::stop_at_loop_end);
            sound.announce(&self.listener);
        } else {
            sound.stop(frame, &self.listener);
        }
    }

    /// 音が鳴っているかを返します。
    ///
    /// `played`は、出力機器が再生し終えたフレームの数です。混ぜ終えた音も、機器が再生し終えるまでは
    /// 鳴っているとみなします。
    pub fn is_audible(&self, id: SoundId, played: u64) -> bool {
        self.sound(id)
            .is_some_and(|sound| sound.voices.iter().any(|voice| voice.is_audible(played)))
    }

    /// 最後に始めた再生の位置を、サンプル数で返します。登録していない音では0です。
    pub fn position(&self, id: SoundId, kind: SoundCurrentTimeType, played: u64) -> u64 {
        let Some(voice) = self.sound(id).and_then(MixerSound::current) else {
            return 0;
        };
        match kind {
            SoundCurrentTimeType::LowLevel => voice.played_position(played, self.samples_per_sec),
            SoundCurrentTimeType::Soft => voice.position(),
        }
    }

    /// 最後に始めた再生の位置を変えます。再生中なら、続けて新しい位置から鳴らします。
    ///
    /// # Errors
    ///
    /// 音の長さ以上の位置を指定したときは[`SoundDataError::PositionOutOfRange`]。
    pub fn set_position(&mut self, id: SoundId, position: u64) -> Result<(), SoundDataError> {
        let frame = self.mixed;
        let Some(sound) = self.sounds.get_mut(&id) else {
            return Ok(());
        };
        check_position(position, sound.total_samples)?;
        if let Some(voice) = sound.voices.get_mut(sound.current) {
            voice.move_to(position, frame);
        }
        sound.announce(&self.listener);
        Ok(())
    }

    /// ループ範囲を設定します。再生中の音にも、すぐに適用します。
    ///
    /// 範囲を設定した音は重ねて鳴らさないため、最後に始めた再生のほかは止めます。
    ///
    /// # Errors
    ///
    /// - 範囲が音の長さを超えるときは[`SoundDataError::PositionOutOfRange`]。
    /// - 始まりが終わりより前にないときは[`SoundDataError::EmptyLoopArea`]。
    pub fn set_loop_area(&mut self, id: SoundId, area: LoopArea) -> Result<(), SoundDataError> {
        let frame = self.mixed;
        let Some(sound) = self.sounds.get_mut(&id) else {
            return Ok(());
        };
        area.validate(sound.total_samples)?;
        sound.loop_area = area;
        if sound.is_single() {
            for (index, voice) in sound.voices.iter_mut().enumerate() {
                if index != sound.current {
                    voice.stop(frame);
                }
            }
        }
        sound.announce(&self.listener);
        Ok(())
    }

    /// `change`の後に、最後に始めた再生か、次に始める再生で鳴らす位置と順路を返します。まだ何も変えません。
    ///
    /// 標本を先に用意する供給元では、変える前に、これを使って標本をそろえておきます。登録していない音と、
    /// 変更しても何も起きないときは`None`です。
    ///
    /// # Errors
    ///
    /// 変更が失敗するときは、それと同じエラー。
    pub fn plan(
        &self,
        id: SoundId,
        change: PlanChange,
    ) -> Result<Option<PlayPlan>, SoundDataError> {
        let Some(sound) = self.sounds.get(&id) else {
            return Ok(None);
        };
        let Some(voice) = sound.current() else {
            return Ok(None);
        };
        let mut plan = voice.plan(sound.loop_area, &self.listener);
        match change {
            PlanChange::Play {
                looping,
                top_position,
            } => {
                if !top_position && sound.voices[sound.next_index()].is_playing() {
                    return Ok(None);
                }
                let position = if top_position {
                    0
                } else {
                    voice.resume_position()
                };
                plan = voice.plan_from(position, sound.loop_area, looping, &self.listener);
                plan.frequency = voice.heard_frequency(&sound.next_params(), &self.listener);
            }
            PlanChange::StopAtLoopEnd => {
                if !sound.is_playing() {
                    return Ok(None);
                }
                plan.route.leaving = true;
            }
            PlanChange::Position(position) => {
                check_position(position, sound.total_samples)?;
                plan.position = position;
            }
            PlanChange::LoopArea(area) => {
                area.validate(sound.total_samples)?;
                plan.route.area = area;
            }
        }
        Ok(Some(plan))
    }
}

fn check_position(position: u64, total: u64) -> Result<(), SoundDataError> {
    if position < total {
        Ok(())
    } else {
        Err(SoundDataError::PositionOutOfRange { position, total })
    }
}

/// 次の再生だけに使う設定。
#[derive(Default)]
struct NextPlay {
    volumes: Vec<Option<i32>>,
    pan: Option<i32>,
    frequency: Option<u32>,
    emitter: NextEmitter,
}

/// ミキサーに登録した1つの音です。
pub struct MixerSound {
    samples_per_sec: u32,
    total_samples: u64,
    voices: Vec<Voice>,
    /// 最後に再生を始めた`voices`の番号。
    current: usize,
    params: Params,
    next: NextPlay,
    loop_area: LoopArea,
    delete_on_finish: bool,
    /// 持ち主がいなくなり、鳴り終わるのを待っている。
    released: bool,
    /// 3D音響で鳴らさない音では`None`。
    reverb: Option<Reverb>,
}

impl MixerSound {
    fn current(&self) -> Option<&Voice> {
        self.voices.get(self.current)
    }

    /// 重ねた再生のどれかが、続いているかを返します。
    pub fn is_playing(&self) -> bool {
        self.voices.iter().any(Voice::is_playing)
    }

    /// 再生中か、残響が残っているか。
    fn is_sounding(&self) -> bool {
        self.is_playing() || self.reverb.as_ref().is_some_and(Reverb::is_ringing)
    }

    /// `output`に音を加える。
    fn mix(&mut self, output: &mut [[f32; 2]], context: MixContext<'_>) {
        // 止めている間は、残響も止めておく。
        let mut reverb = self.reverb.as_mut().filter(|_| !context.paused);
        let mut input = (reverb.as_mut()).and_then(|reverb| reverb.input(output.len()));
        for voice in &mut self.voices {
            voice.mix(output, input.as_deref_mut(), self.loop_area, context);
        }
        if let Some(reverb) = reverb {
            reverb.mix(output);
        }
    }

    /// 重ねて鳴らさない音か。
    fn is_single(&self) -> bool {
        self.loop_area != LoopArea::default()
    }

    /// 次に再生を始める`voices`の番号。
    fn next_index(&self) -> usize {
        if self.is_single() {
            self.current
        } else {
            (self.current + 1) % self.voices.len()
        }
    }

    /// 次の再生に使う設定を返す。
    fn next_params(&self) -> Params {
        let volumes = self.params.volumes.iter().zip(&self.next.volumes);
        Params {
            volumes: volumes.map(|(base, next)| next.unwrap_or(*base)).collect(),
            pan: self.next.pan.unwrap_or(self.params.pan),
            frequency: self.next.frequency.unwrap_or(self.params.frequency),
            emitter: self.next.emitter.apply_to(self.params.emitter),
        }
    }

    fn play(&mut self, looping: bool, top_position: bool, frame: u64, listener: &SoundListener) {
        let previous = self.current().map_or(0, Voice::resume_position);
        let index = self.next_index();
        if !top_position && self.voices[index].is_playing() {
            return;
        }
        self.current = index;

        let params = self.next_params();
        self.next = NextPlay {
            volumes: vec![None; params.volumes.len()],
            ..NextPlay::default()
        };
        let voice = &mut self.voices[index];
        voice.params = params;

        let position = if top_position { 0 } else { previous };
        voice.play(position, looping, frame);
        self.announce(listener);
    }

    fn stop(&mut self, frame: u64, listener: &SoundListener) {
        for voice in &mut self.voices {
            voice.stop(frame);
        }
        self.announce(listener);
    }

    /// これから再生する位置を、供給元に伝える。
    fn announce(&mut self, listener: &SoundListener) {
        for voice in &mut self.voices {
            voice.announce(self.loop_area, listener);
        }
    }

    /// 音のサンプリング周波数を返します。
    pub fn samples_per_sec(&self) -> u32 {
        self.samples_per_sec
    }

    /// チャンネルの数を返します。
    pub fn channels(&self) -> usize {
        self.params.volumes.len()
    }

    /// 音の長さをサンプル数で返します。
    pub fn total_samples(&self) -> u64 {
        self.total_samples
    }

    /// 時間(ミリ秒)を、この音のサンプル数に変換します。
    pub fn time_to_samples(&self, milli_seconds: u64) -> u64 {
        milli_seconds_to_samples(self.samples_per_sec, milli_seconds)
    }

    /// この音のサンプル数を、時間(ミリ秒)に変換します。
    pub fn samples_to_time(&self, samples: u64) -> u64 {
        samples_to_milli_seconds(self.samples_per_sec, samples)
    }

    /// ループ範囲を返します。
    pub fn loop_area(&self) -> LoopArea {
        self.loop_area
    }

    /// 持ち主がいなくなった後も、鳴り終わるまで再生を続けるかを設定します。
    pub fn set_delete_on_finish(&mut self, delete: bool) {
        self.delete_on_finish = delete;
    }

    fn check_channel(&self, channel: usize) -> Result<(), SoundDataError> {
        let channels = self.channels();
        if channel < channels {
            Ok(())
        } else {
            Err(SoundDataError::ChannelNotFound { channel, channels })
        }
    }

    /// 音量(100分の1デシベル)を設定します。`channel`が`None`なら、すべてのチャンネルに設定します。
    ///
    /// # Errors
    ///
    /// チャンネルがないときは[`SoundDataError::ChannelNotFound`]。
    pub fn set_volume(
        &mut self,
        channel: Option<usize>,
        volume: i32,
    ) -> Result<(), SoundDataError> {
        if let Some(channel) = channel {
            self.check_channel(channel)?;
        }
        let voices = self.voices.iter_mut().map(|voice| &mut voice.params);
        for params in voices.chain([&mut self.params]) {
            match channel {
                Some(channel) => params.volumes[channel] = volume,
                None => params.volumes.fill(volume),
            }
        }
        Ok(())
    }

    /// 次の再生だけに使う音量を設定します。引数とエラーは[`Self::set_volume`]と同じです。
    ///
    /// # Errors
    ///
    /// チャンネルがないときは[`SoundDataError::ChannelNotFound`]。
    pub fn set_next_volume(
        &mut self,
        channel: Option<usize>,
        volume: i32,
    ) -> Result<(), SoundDataError> {
        match channel {
            Some(channel) => {
                self.check_channel(channel)?;
                self.next.volumes[channel] = Some(volume);
            }
            None => self.next.volumes.fill(Some(volume)),
        }
        Ok(())
    }

    /// 最後に始めた再生の音量(100分の1デシベル)を返します。
    ///
    /// # Errors
    ///
    /// チャンネルがないときは[`SoundDataError::ChannelNotFound`]。
    pub fn volume(&self, channel: usize) -> Result<i32, SoundDataError> {
        self.check_channel(channel)?;
        Ok(self.current_params().volumes[channel])
    }

    fn current_params(&self) -> &Params {
        self.current().map_or(&self.params, |voice| &voice.params)
    }

    /// パン(100分の1デシベル)を設定します。負なら左、正なら右に寄せます。
    pub fn set_pan(&mut self, pan: i32) {
        self.params.pan = pan;
        for voice in &mut self.voices {
            voice.params.pan = pan;
        }
    }

    /// 次の再生だけに使うパンを設定します。
    pub fn set_next_pan(&mut self, pan: i32) {
        self.next.pan = Some(pan);
    }

    /// 最後に始めた再生のパンを返します。
    pub fn pan(&self) -> i32 {
        self.current_params().pan
    }

    /// 再生する周波数(Hz)を設定します。
    pub fn set_frequency(&mut self, frequency: u32) {
        self.params.frequency = frequency;
        for voice in &mut self.voices {
            voice.params.frequency = frequency;
        }
    }

    /// 次の再生だけに使う周波数を設定します。
    pub fn set_next_frequency(&mut self, frequency: u32) {
        self.next.frequency = Some(frequency);
    }

    /// 最後に始めた再生の周波数を返します。
    pub fn frequency(&self) -> u32 {
        self.current_params().frequency
    }
}

/// 3D音響の設定です。長さの単位はメートルです。
///
/// 3D音響で鳴らさない音では、どの関数も[`SoundDataError::Not3dSound`]を返します。
impl MixerSound {
    /// 3D音響で鳴らす音かを返します。
    pub fn is_3d(&self) -> bool {
        self.reverb.is_some()
    }

    fn reverb(&self) -> Result<&Reverb, SoundDataError> {
        self.reverb.as_ref().ok_or(SoundDataError::Not3dSound)
    }

    /// すべての再生の音源と、これからの再生の音源を変える。
    fn change_emitters(&mut self, change: impl Fn(&mut Emitter)) {
        change(&mut self.params.emitter);
        for voice in &mut self.voices {
            change(&mut voice.params.emitter);
        }
    }

    /// 音源の位置を設定します。
    ///
    /// # Errors
    ///
    /// 有限でない値があるときは[`Error::InvalidArgument`]。
    pub fn set_3d_position(&mut self, position: VectorD) -> Result<(), Error> {
        self.reverb()?;
        check_vector("position", position)?;
        self.change_emitters(|emitter| emitter.position = position);
        Ok(())
    }

    /// 音が聞こえる距離を設定します。
    ///
    /// # Errors
    ///
    /// 0より大きい有限の値でないときは[`Error::InvalidArgument`]。
    pub fn set_3d_radius(&mut self, radius: f64) -> Result<(), Error> {
        self.reverb()?;
        check_radius(radius)?;
        self.change_emitters(|emitter| emitter.radius = radius);
        Ok(())
    }

    /// 音源が1秒間に進む距離を設定します。
    ///
    /// # Errors
    ///
    /// 有限でない値があるときは[`Error::InvalidArgument`]。
    pub fn set_3d_velocity(&mut self, velocity: VectorD) -> Result<(), Error> {
        self.reverb()?;
        check_vector("velocity", velocity)?;
        self.change_emitters(|emitter| emitter.velocity = velocity);
        Ok(())
    }

    /// 次の再生だけに使う音源の位置を設定します。
    ///
    /// # Errors
    ///
    /// [`Self::set_3d_position`]と同じです。
    pub fn set_next_3d_position(&mut self, position: VectorD) -> Result<(), Error> {
        self.reverb()?;
        check_vector("position", position)?;
        self.next.emitter.position = Some(position);
        Ok(())
    }

    /// 次の再生だけに使う、音が聞こえる距離を設定します。
    ///
    /// # Errors
    ///
    /// [`Self::set_3d_radius`]と同じです。
    pub fn set_next_3d_radius(&mut self, radius: f64) -> Result<(), Error> {
        self.reverb()?;
        check_radius(radius)?;
        self.next.emitter.radius = Some(radius);
        Ok(())
    }

    /// 次の再生だけに使う、音源が1秒間に進む距離を設定します。
    ///
    /// # Errors
    ///
    /// [`Self::set_3d_velocity`]と同じです。
    pub fn set_next_3d_velocity(&mut self, velocity: VectorD) -> Result<(), Error> {
        self.reverb()?;
        check_vector("velocity", velocity)?;
        self.next.emitter.velocity = Some(velocity);
        Ok(())
    }

    /// 残響の設定を返します。
    ///
    /// # Errors
    ///
    /// 3D音響で鳴らさない音では[`SoundDataError::Not3dSound`]。
    pub fn reverb_param(&self) -> Result<SoundReverbParam, SoundDataError> {
        Ok(self.reverb()?.param())
    }

    /// `param`を設定するときに、[`Self::set_reverb`]に[`ReverbBuffer`]を渡す必要があるかを返します。
    ///
    /// 3D音響で鳴らさない音、残響が聞こえない設定、前に渡した音では`false`です。
    pub fn needs_reverb_buffer(&self, param: &SoundReverbParam) -> bool {
        (self.reverb.as_ref()).is_some_and(|reverb| reverb.needs_buffer(param))
    }

    /// 残響を設定します。鳴っている残響にも、すぐに適用します。
    ///
    /// `buffer`には、[`Self::needs_reverb_buffer`]が`true`のとき、出力と同じサンプリング周波数で作った値を渡します。
    /// `None`を渡すと、設定だけを変え、残響は鳴りません。使わなかった`buffer`は、ミキサーのロックを手放してから
    /// 破棄できるように、そのまま返します。
    ///
    /// # Errors
    ///
    /// - `param`の値が範囲にないときは[`Error::InvalidArgument`]。
    /// - 3D音響で鳴らさない音では[`SoundDataError::Not3dSound`]。
    pub fn set_reverb(
        &mut self,
        param: SoundReverbParam,
        buffer: Option<ReverbBuffer>,
    ) -> Result<Option<ReverbBuffer>, Error> {
        let reverb = self.reverb.as_mut().ok_or(SoundDataError::Not3dSound)?;
        reverb.set_param(param, buffer)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod spatial_tests;
