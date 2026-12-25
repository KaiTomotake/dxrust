//! MIDIの演奏。MIDIではない音声ファイルは、`sound`に再生を任せる。

mod midi_out;
pub(crate) mod player;

use std::{
    cell::{Cell, RefCell},
    fmt,
    path::Path,
    sync::Arc,
    time::Duration,
};

use dxrust_core::{MidiSequencer, MidiSong};

pub(crate) use self::midi_out::MidiOut;
use self::player::{MidiBackend, MidiPlayback};
use crate::{
    AsyncLoad,
    AsyncLoadTask,
    Dx,
    Error,
    PlayType,
    ResourceId,
    Sound,
    handle::{Handle, HandleType, Resource, WeakHandle},
    loader::Loader,
    sound::{PreparedSound, SoundLoadSettings},
};

/// 音量の既定値。
const DEFAULT_VOLUME: u32 = 255;

/// 初期化前の設定。
#[derive(Clone, Default)]
pub(crate) struct MusicConfig {
    /// MIDIの音源。`None`なら、OSの既定の音源を使う。
    pub(crate) backend: Option<Arc<dyn MidiBackend>>,
}

impl fmt::Debug for MusicConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MusicConfig")
            .field("is_backend_default", &self.backend.is_none())
            .finish()
    }
}

pub(crate) struct MusicState {
    backend: Arc<dyn MidiBackend>,
    mode: Cell<MidiMode>,
    /// 最後に再生を始めた曲。
    playing: RefCell<Option<WeakHandle<MusicResource>>>,
    /// `play_music`で再生している曲。
    default_music: RefCell<Option<Music>>,
    /// `play_music`の曲の音量。
    default_volume: Cell<u32>,
}

impl MusicState {
    pub(crate) fn new(config: &MusicConfig) -> Self {
        Self {
            backend: config
                .backend
                .clone()
                .unwrap_or_else(|| Arc::new(MidiOut::default())),
            mode: Cell::default(),
            playing: RefCell::new(None),
            default_music: RefCell::new(None),
            default_volume: Cell::new(DEFAULT_VOLUME),
        }
    }

    /// 演奏するスレッドを終える。
    pub(crate) fn shut_down(&self) {
        self.default_music.take();
        if let Some(music) = self.playing.take().and_then(|music| music.upgrade())
            && let MusicData::Midi { playback, .. } = &music.resource().data
        {
            playback.take();
        }
    }
}

/// MIDIの演奏の仕方です。`DX_MIDIMODE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MidiMode {
    /// 曲の指定と音源の既定のとおりに、残響(リバーブ)を付けます。
    #[default]
    #[doc(alias = "DX_MIDIMODE_MCI")]
    #[doc(alias = "DX_MIDIMODE_DM")]
    #[doc(alias = "DX_MIDIMODE_DIRECT_MUSIC_REVERB")]
    Reverb,
    /// 曲の指定によらず、残響を付けません。
    #[doc(alias = "DX_MIDIMODE_DIRECT_MUSIC_NORMAL")]
    Normal,
}

/// 曲のハンドルです。DxLibのミュージックハンドルに当たります。
///
/// [`Dx::load_music_mem`]などで作ります。複製(`clone`)した値は、同じ曲を指します。
///
/// 最後の値を破棄すると、再生を止めて解放します。`DeleteMusicMem`に当たる関数はありません。
#[doc(alias = "DeleteMusicMem")]
#[derive(Clone)]
pub struct Music(Handle<MusicResource>);

struct MusicResource {
    data: MusicData,
    volume: Cell<u32>,
}

enum MusicData {
    Midi {
        song: Arc<MidiSong>,
        /// 最後に始めた演奏。止めると`None`になる。
        playback: RefCell<Option<MidiPlayback>>,
    },
    /// MIDIではない音声ファイル。
    Sound(Sound),
}

impl Resource for MusicResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Music);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.data {
            MusicData::Midi { song, .. } => {
                write!(f, "MIDI、長さ {}ミリ秒", song.length().as_millis())
            }
            MusicData::Sound(_) => write!(f, "MIDI以外の音声"),
        }
    }
}

impl fmt::Debug for Music {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Music").finish_non_exhaustive()
    }
}

impl Music {
    /// 試験のために、MIDIではない曲を再生する音を返す。
    #[cfg(feature = "testing")]
    pub(crate) fn sound(&self, inner: &crate::app::Inner) -> Result<Option<Sound>, Error> {
        Ok(match &self.0.get(inner)?.data {
            MusicData::Midi { .. } => None,
            MusicData::Sound(sound) => Some(sound.clone()),
        })
    }
}

fn milli_seconds(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

/// 曲を読み込んで再生する関数です。
///
/// 標準MIDIファイル(形式0と1)と、それを包んだRIFFファイル(RMID)を、OSの既定の音源で演奏します。
/// それ以外のファイルは、[`Dx::load_sound_mem`]と同じ形式の音声として再生します。
///
/// MIDIファイルが途中で切れているか、正しくない値を含むときは、読める部分があっても
/// [`MidiError`](crate::MidiError)にします。トラックの終わりの印は、なくても構いません。
/// 任意のバイト列を送るイベント(0xF7で始まるもの)は、分割したシステムエクスクルーシブメッセージの続きを除き、
/// 送りません。
///
/// 同時に再生できる曲は1つです。再生を始めると、[`Dx::play_music`]の曲も含めて、前の曲を止めます。
/// [`Dx::play_sound_mem`]などで再生した音には影響しません。
///
/// ウィンドウが非アクティブで[`Dx::process_message`]が待つ間も、MIDIの演奏は続きます。ほかの音声は、
/// [`Dx::play_sound_mem`]の音と同じく止まります。
///
/// どの関数も、別の[`Dx`]で作った曲を渡したときは[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// 曲を読み込みます。`LoadMusicMem`に当たります。
    ///
    /// ```no_run
    /// use dxrust::PlayType;
    ///
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let stage = dx.load_music_mem("stage.mid")?;
    /// dx.play_music_mem(&stage, PlayType::Loop)?;
    /// while dx.process_message()? {
    ///     dx.screen_flip()?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`DxBuilder::not_sound`](crate::DxBuilder::not_sound)の設定のときは[`SoundError::Disabled`](crate::SoundError::Disabled)。
    /// - ファイルを読めないときは[`FileError`](crate::FileError)。
    /// - MIDIファイルの内容を扱えないときは[`MidiError`](crate::MidiError)。
    /// - MIDIファイルではないときは、[`Dx::load_sound_mem`]と同じエラー。
    pub fn load_music_mem(&self, path: impl AsRef<Path>) -> Result<Music, Error> {
        let settings = self.music_load_settings()?;
        self.create_music(PreparedMusic::load_file(
            &self.loader(),
            &settings,
            path.as_ref(),
        )?)
    }

    /// メモリにあるファイルの内容から、曲を作ります。`LoadMusicMemByMemImage`に当たります。
    ///
    /// 戻った後に`file_image`を破棄できます。
    ///
    /// # Errors
    ///
    /// ファイルのエラーを除き、[`Dx::load_music_mem`]と同じです。
    pub fn load_music_mem_by_mem_image(&self, file_image: &[u8]) -> Result<Music, Error> {
        let settings = self.music_load_settings()?;
        self.create_music(PreparedMusic::load_image(&settings, file_image.to_vec())?)
    }

    /// 埋め込まれたリソースから、曲を作ります。`LoadMusicMemByResource`に当たります。
    ///
    /// リソースの指定の仕方は[`Dx::resource_info`]と同じです。
    ///
    /// # Errors
    ///
    /// リソースを読めないときは、[`Dx::resource_info`]と同じエラー。
    /// ほかは[`Dx::load_music_mem_by_mem_image`]と同じです。
    pub fn load_music_mem_by_resource<'a>(
        &self,
        name: impl Into<ResourceId<'a>>,
        kind: impl Into<ResourceId<'a>>,
    ) -> Result<Music, Error> {
        self.load_music_mem_by_mem_image(self.resource_info(name, kind)?)
    }

    /// 音を使わない設定なら、曲を読む前にエラーを返す。
    fn music_load_settings(&self) -> Result<SoundLoadSettings, Error> {
        self.enter().sound.check_enabled()?;
        Ok(self.sound_load_settings().for_music())
    }

    fn create_music(&self, music: PreparedMusic) -> Result<Music, Error> {
        let data = match music {
            PreparedMusic::Midi(song) => MusicData::Midi {
                song,
                playback: RefCell::default(),
            },
            PreparedMusic::Sound(sound) => MusicData::Sound(self.register_sound(*sound)?),
        };
        let volume = Cell::new(DEFAULT_VOLUME);
        Ok(Music(Handle::new(
            self.enter(),
            MusicResource { data, volume },
        )))
    }

    /// 曲を先頭から再生します。`PlayMusicMem`に当たります。
    ///
    /// 前に再生した曲は、同じ曲も含めて止めます。[`PlayType::Loop`]では、止めるまで繰り返します。
    /// 長さが0のMIDIは繰り返しません。
    ///
    /// [`PlayType::Normal`]では、[`Dx::process_message`]を呼びながら、終わるまで待ちます。待つ間に
    /// `process_message`が`false`を返すか失敗したときは、曲を止めて戻ります。
    ///
    /// # Errors
    ///
    /// - MIDIの音源を使えないときは[`MusicError`](crate::MusicError)。
    /// - MIDIではない曲では、[`Dx::play_sound_mem`]と同じエラー。
    /// - 待つ間は、[`Dx::check_music_mem`]と`process_message`のエラー。
    pub fn play_music_mem(&self, music: &Music, play_type: PlayType) -> Result<(), Error> {
        let inner = self.enter();
        let resource = music.0.get(inner)?;
        if play_type == PlayType::Normal && matches!(resource.data, MusicData::Sound(_)) {
            inner.sound.check_waitable()?;
        }
        self.stop_playing_music()?;
        inner.music.playing.replace(Some(music.0.downgrade()));
        let looping = play_type == PlayType::Loop;
        match &resource.data {
            MusicData::Midi { song, playback } => {
                let sequencer = MidiSequencer::new(
                    Arc::clone(song),
                    looping,
                    inner.music.mode.get() == MidiMode::Reverb,
                    self.midi_volume(resource.volume.get()),
                );
                let started = MidiPlayback::start(Arc::clone(&inner.music.backend), sequencer)?;
                playback.replace(Some(started));
            }
            MusicData::Sound(sound) => {
                let play_type = if looping { play_type } else { PlayType::Back };
                self.play_sound_mem(sound, play_type, true)?;
            }
        }
        if play_type == PlayType::Normal {
            let result = self.wait_music(music);
            self.stop_music_mem(music)?;
            result?;
        }
        Ok(())
    }

    fn wait_music(&self, music: &Music) -> Result<(), Error> {
        let inner = self.enter();
        let is_sound = matches!(music.0.get(inner)?.data, MusicData::Sound(_));
        while self.check_music_mem(music)? {
            if is_sound {
                inner.sound.shared.check_output()?;
            }
            if !self.process_message()? {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    /// 最後に再生を始めた曲を止める。
    fn stop_playing_music(&self) -> Result<(), Error> {
        let playing = self.enter().music.playing.take();
        match playing.and_then(|music| music.upgrade()) {
            Some(music) => self.stop_music_mem(&Music(music)),
            None => Ok(()),
        }
    }

    /// 曲の再生を止めます。`StopMusicMem`に当たります。
    ///
    /// 再生中でなければ、何もしません。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った曲を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn stop_music_mem(&self, music: &Music) -> Result<(), Error> {
        match &music.0.get(self.enter())?.data {
            MusicData::Midi { playback, .. } => {
                playback.take();
                Ok(())
            }
            MusicData::Sound(sound) => self.stop_sound_mem(sound, false),
        }
    }

    /// 曲が再生中かを返します。`CheckMusicMem`に当たります。
    ///
    /// # Errors
    ///
    /// - 演奏の途中でMIDIの音源を使えなくなったときは、その原因の[`MusicError`](crate::MusicError)。1回だけ返し、
    ///   その後は`false`を返します。
    /// - MIDIではない曲では、[`Dx::check_sound_mem`]と同じエラー。
    pub fn check_music_mem(&self, music: &Music) -> Result<bool, Error> {
        match &music.0.get(self.enter())?.data {
            MusicData::Midi { playback, .. } => match &*playback.borrow() {
                Some(playback) => Ok(playback.check()?),
                None => Ok(false),
            },
            MusicData::Sound(sound) => self.check_sound_mem(sound),
        }
    }

    /// 曲の音量を設定します。`SetVolumeMusicMem`に当たります。
    ///
    /// 0が無音、255が元の音量です。[`Dx::change_volume_sound_mem`]と同じ計算をします。再生中の曲にもすぐに適用し、
    /// 止めた後も残ります。ほかの曲には影響しません。
    ///
    /// MIDIでは、チャンネルごとの音量に掛けます。音源で表せる最大の音量より大きくはなりません。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った曲を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn set_volume_music_mem(&self, volume: u32, music: &Music) -> Result<(), Error> {
        let resource = music.0.get(self.enter())?;
        resource.volume.set(volume);
        match &resource.data {
            MusicData::Midi { playback, .. } => {
                if let Some(playback) = &*playback.borrow() {
                    playback.set_volume(self.midi_volume(volume));
                }
                Ok(())
            }
            MusicData::Sound(sound) => self.change_volume_sound_mem(volume, sound),
        }
    }

    /// 曲の再生位置をミリ秒で返します。`GetMusicMemPosition`に当たります。
    ///
    /// 再生中でなければ`None`を返します。繰り返す曲では、先頭に戻るたびに0に戻ります。
    ///
    /// # Errors
    ///
    /// [`Dx::check_music_mem`]と同じです。
    pub fn music_mem_position(&self, music: &Music) -> Result<Option<u64>, Error> {
        if !self.check_music_mem(music)? {
            return Ok(None);
        }
        match &music.0.get(self.enter())?.data {
            MusicData::Midi { playback, .. } => {
                let playback = playback.borrow();
                Ok(playback
                    .as_ref()
                    .map(|playback| milli_seconds(playback.position())))
            }
            MusicData::Sound(sound) => self.sound_current_time(sound).map(Some),
        }
    }

    /// 再生中の曲を止めます。`InitMusicMem`に当たります。
    ///
    /// [`Dx::play_music`]で再生した曲は解放します。ほかの曲は、[`Music`]を破棄したときに解放します。
    ///
    /// # Errors
    ///
    /// [`Dx::stop_music_mem`]と同じです。
    pub fn init_music_mem(&self) -> Result<(), Error> {
        self.stop_playing_music()?;
        self.enter().music.default_music.take();
        Ok(())
    }

    /// MIDIの演奏の仕方を選びます。`SelectMidiMode`に当たります。
    ///
    /// 次に再生を始める曲から使います。既定値は[`MidiMode::Reverb`]です。
    pub fn select_midi_mode(&self, mode: MidiMode) {
        self.enter().music.mode.set(mode);
    }

    /// 255を元の音量とする値を、100分の1デシベルに変換する。
    fn midi_volume(&self, volume: u32) -> i32 {
        self.volume_curve().volume(volume)
    }
}

/// 曲を作るだけの状態にしたもの。
enum PreparedMusic {
    Midi(Arc<MidiSong>),
    Sound(Box<PreparedSound>),
}

impl PreparedMusic {
    /// `settings`は、`Dx::music_load_settings`で得たもの。
    fn load_file(
        loader: &Loader,
        settings: &SoundLoadSettings,
        path: &Path,
    ) -> Result<Self, Error> {
        let mut file = loader.file_read_open(path)?;
        let mut header = [0; MidiSong::SIGNATURE_LEN];
        let len = file.read(&mut header)?;
        if MidiSong::is_midi(&header[..len]) {
            return Self::midi(&file.fully_load()?);
        }
        drop(file);
        Ok(Self::Sound(settings.load_file(loader, path, 1)?.into()))
    }

    /// `settings`は、`Dx::music_load_settings`で得たもの。
    fn load_image(settings: &SoundLoadSettings, file_image: Vec<u8>) -> Result<Self, Error> {
        if MidiSong::is_midi(&file_image) {
            return Self::midi(&file_image);
        }
        Ok(Self::Sound(settings.load_image(file_image, 1)?.into()))
    }

    fn midi(file_image: &[u8]) -> Result<Self, Error> {
        Ok(Self::Midi(Arc::new(MidiSong::parse(file_image)?)))
    }
}

/// 曲の読み込みです。
impl AsyncLoad<'_> {
    /// [`Dx::load_music_mem`]の、別のスレッドで行う版です。
    pub fn load_music_mem(&self, path: impl AsRef<Path>) -> AsyncLoadTask<Music> {
        let path = self.dx.async_load_path(path.as_ref());
        self.load_music(Ok(path), |loader, settings, path| {
            PreparedMusic::load_file(loader, settings, &path)
        })
    }

    /// [`Dx::load_music_mem_by_mem_image`]の、別のスレッドで行う版です。
    pub fn load_music_mem_by_mem_image(
        &self,
        file_image: impl Into<Vec<u8>>,
    ) -> AsyncLoadTask<Music> {
        self.load_music(Ok(file_image.into()), |_, settings, file_image| {
            PreparedMusic::load_image(settings, file_image)
        })
    }

    /// [`Dx::load_music_mem_by_resource`]の、別のスレッドで行う版です。
    pub fn load_music_mem_by_resource<'a>(
        &self,
        name: impl Into<ResourceId<'a>>,
        kind: impl Into<ResourceId<'a>>,
    ) -> AsyncLoadTask<Music> {
        let file_image = self.dx.resource_info(name, kind).map(<[u8]>::to_vec);
        self.load_music(file_image, |_, settings, file_image| {
            PreparedMusic::load_image(settings, file_image)
        })
    }

    fn load_music<P: Send + 'static>(
        &self,
        source: Result<P, Error>,
        load: fn(&Loader, &SoundLoadSettings, P) -> Result<PreparedMusic, Error>,
    ) -> AsyncLoadTask<Music> {
        let settings = self.dx.music_load_settings();
        self.start(
            settings.and_then(|settings| Ok((settings, source?))),
            move |loader, (settings, source)| load(loader, &settings, source),
            |dx, prepared| dx.create_music(prepared),
        )
    }
}

/// 1つだけの曲を、ハンドルなしで再生する関数です。
impl Dx {
    /// ファイルを読み込んで再生します。`PlayMusic`に当たります。
    ///
    /// 前にこの関数で再生した曲は、止めて解放します。扱えるファイルと再生の仕方は、[`Dx::load_music_mem`]と
    /// [`Dx::play_music_mem`]と同じです。
    ///
    /// ```no_run
    /// use dxrust::PlayType;
    ///
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// dx.play_music("title.mid", PlayType::Loop)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Dx::load_music_mem`]と[`Dx::play_music_mem`]のエラー。
    pub fn play_music(&self, path: impl AsRef<Path>, play_type: PlayType) -> Result<(), Error> {
        self.play_default_music(play_type, || self.load_music_mem(path))
    }

    /// メモリにあるファイルの内容を再生します。`PlayMusicByMemImage`に当たります。
    ///
    /// 戻った後に`file_image`を破棄できます。前に[`Dx::play_music`]などで再生した曲は、止めて解放します。
    ///
    /// # Errors
    ///
    /// [`Dx::load_music_mem_by_mem_image`]と[`Dx::play_music_mem`]のエラー。
    pub fn play_music_by_mem_image(
        &self,
        file_image: &[u8],
        play_type: PlayType,
    ) -> Result<(), Error> {
        self.play_default_music(play_type, || self.load_music_mem_by_mem_image(file_image))
    }

    /// 埋め込まれたリソースを再生します。`PlayMusicByResource`に当たります。
    ///
    /// 前に[`Dx::play_music`]などで再生した曲は、止めて解放します。
    ///
    /// # Errors
    ///
    /// [`Dx::load_music_mem_by_resource`]と[`Dx::play_music_mem`]のエラー。
    pub fn play_music_by_resource<'a>(
        &self,
        name: impl Into<ResourceId<'a>>,
        kind: impl Into<ResourceId<'a>>,
        play_type: PlayType,
    ) -> Result<(), Error> {
        self.play_default_music(play_type, || self.load_music_mem_by_resource(name, kind))
    }

    fn play_default_music(
        &self,
        play_type: PlayType,
        load: impl FnOnce() -> Result<Music, Error>,
    ) -> Result<(), Error> {
        let state = &self.enter().music;
        self.stop_music()?;
        let music = load()?;
        self.set_volume_music_mem(state.default_volume.get(), &music)?;
        state.default_music.replace(Some(music.clone()));
        let result = self.play_music_mem(&music, play_type);
        // 待つ間に呼ばれた関数が、次の曲の再生を始めていることがある。その曲は止めない。
        let is_current = |current: &mut Music| current.0.same_resource(&music.0);
        if result.is_err() || play_type == PlayType::Normal {
            state.default_music.borrow_mut().take_if(is_current);
        }
        result
    }

    /// [`Dx::play_music`]などの曲を止めて解放します。`StopMusic`に当たります。
    ///
    /// 再生した曲がなければ、何もしません。
    ///
    /// # Errors
    ///
    /// [`Dx::stop_music_mem`]と同じです。
    pub fn stop_music(&self) -> Result<(), Error> {
        // `play_music`が終わるのを待つ間は、そこでも曲を持っているため、破棄するだけでは止まらない。
        match self.enter().music.default_music.take() {
            Some(music) => self.stop_music_mem(&music),
            None => Ok(()),
        }
    }

    /// [`Dx::play_music`]などの曲が再生中かを返します。`CheckMusic`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::check_music_mem`]と同じです。
    pub fn check_music(&self) -> Result<bool, Error> {
        match self.default_music() {
            Some(music) => self.check_music_mem(&music),
            None => Ok(false),
        }
    }

    /// [`Dx::play_music`]などの曲の音量を設定します。`SetVolumeMusic`に当たります。
    ///
    /// 値の意味は[`Dx::set_volume_music_mem`]と同じです。この後に`play_music`などで再生する曲にも使います。
    ///
    /// # Errors
    ///
    /// [`Dx::set_volume_music_mem`]と同じです。
    pub fn set_volume_music(&self, volume: u32) -> Result<(), Error> {
        self.enter().music.default_volume.set(volume);
        match self.default_music() {
            Some(music) => self.set_volume_music_mem(volume, &music),
            None => Ok(()),
        }
    }

    /// [`Dx::play_music`]などの曲の再生位置をミリ秒で返します。`GetMusicPosition`に当たります。
    ///
    /// 再生中でなければ`None`を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::check_music_mem`]と同じです。
    pub fn music_position(&self) -> Result<Option<u64>, Error> {
        match self.default_music() {
            Some(music) => self.music_mem_position(&music),
            None => Ok(None),
        }
    }

    fn default_music(&self) -> Option<Music> {
        self.enter().music.default_music.borrow().clone()
    }
}
