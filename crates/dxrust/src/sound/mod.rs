//! サウンドの読み込みと再生。
//!
//! 音を混ぜる処理は`dxrust_core::Mixer`にあり、ここでは公開する関数と、機器への出力を扱う。

mod acm;
pub(crate) mod backend;
mod beep;
mod capture;
mod codec;
mod level;
mod load;
mod media_foundation;
mod mp3;
mod ogg;
mod output;
mod pitch;
mod play;
mod position;
mod prepare;
mod reverb;
mod soft_player;
mod soft_sound;
mod spatial;
mod stream;

use std::{
    cell::{Cell, RefCell},
    fmt,
    ops::Range,
    sync::{Arc, Weak},
};

use dxrust_core::{
    Mixer,
    MixerSound,
    PcmSound,
    PlanChange,
    PreparedStream,
    SoundCurrentTimeType,
    SoundFormat,
    SoundId,
    StreamBuffer,
    VolumeCurve,
};

pub(crate) use self::prepare::{PreparedSound, SoundLoadSettings};
use self::{
    backend::{Backend, DirectSoundSlot, OutputThread, Shared},
    pitch::PitchSettings,
    stream::StreamThread,
};
pub use self::{
    load::ReadSoundFunction,
    output::SoundOutput,
    soft_player::SoftSoundPlayer,
    stream::{SoundDataType, StreamSound},
};
use crate::{
    Error,
    SoundError,
    app::Inner,
    handle::{Handle, HandleType, Resource},
};

/// 初期化前の設定。
#[derive(Clone)]
pub(crate) struct SoundConfig {
    /// 試験のために、`Silent`のほかの出力方式の代わりに使うもの。
    pub(crate) backend: Option<Arc<dyn Backend>>,
    /// 試す順に並んだ出力方式。
    outputs: Vec<SoundOutput>,
    /// 音を混ぜるサンプリング周波数。
    samples_per_sec: u32,
    /// 音の機能を使わないか。
    not_sound: bool,
    /// 3D音響で、1メートルとする座標の長さ。
    one_metre: f32,
}

impl Default for SoundConfig {
    fn default() -> Self {
        Self {
            backend: None,
            outputs: vec![SoundOutput::default()],
            samples_per_sec: output::DEFAULT_SAMPLES_PER_SEC,
            not_sound: false,
            one_metre: 1.0,
        }
    }
}

impl fmt::Debug for SoundConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SoundConfig")
            .field("is_backend_default", &self.backend.is_none())
            .field("outputs", &self.outputs)
            .field("samples_per_sec", &self.samples_per_sec)
            .field("not_sound", &self.not_sound)
            .field("one_metre", &self.one_metre)
            .finish()
    }
}

pub(crate) struct SoundState {
    pub(crate) shared: Arc<Shared>,
    backend: Arc<dyn Backend>,
    /// 最初に音を読み込むときに始める。
    thread: RefCell<Option<OutputThread>>,
    /// 音を出力するスレッドを始めたことがあるか。キャプチャの間に始めようとしたときも含む。
    is_started: Cell<bool>,
    /// 音の機能を使わないか。
    not_sound: bool,
    /// 使っているDirectSoundのオブジェクト。
    direct_sound: DirectSoundSlot,
    /// 音を機器に出さず、キャプチャするか。
    is_capturing: Cell<bool>,
    /// ストリーム再生の音の標本。
    streams: RefCell<Vec<Weak<StreamBuffer>>>,
    /// `play_sound_file`で再生している音。
    file_sound: RefCell<Option<Sound>>,
    volume_curve: Cell<VolumeCurve>,
    current_time_type: Cell<SoundCurrentTimeType>,
    create: CreateSettings,
    one_metre: f64,
}

/// 音を読み込むときに使う設定。
#[derive(Default)]
struct CreateSettings {
    loop_area: RefCell<Option<CreateLoopArea>>,
    ignore_loop_area: Cell<bool>,
    disabled_functions: RefCell<Vec<ReadSoundFunction>>,
    data_type: Cell<SoundDataType>,
    pitch: Cell<PitchSettings>,
    is_3d: Cell<bool>,
}

/// 読み込む音に設定するループ範囲。
#[derive(Debug, Clone, PartialEq, Eq)]
enum CreateLoopArea {
    /// ミリ秒。
    Time(Range<u64>),
    /// サンプル数。
    Samples(Range<u64>),
}

impl SoundState {
    pub(crate) fn new(config: &SoundConfig) -> Self {
        let direct_sound = DirectSoundSlot::default();
        Self {
            shared: Arc::new(Shared::new(config.samples_per_sec)),
            backend: config.create_backend(&direct_sound),
            thread: RefCell::new(None),
            is_started: Cell::new(false),
            not_sound: config.not_sound,
            direct_sound,
            is_capturing: Cell::new(false),
            streams: RefCell::default(),
            file_sound: RefCell::new(None),
            volume_curve: Cell::default(),
            current_time_type: Cell::default(),
            create: CreateSettings::default(),
            one_metre: config.one_metre.into(),
        }
    }

    /// 音の機能を使う設定かを調べる。
    pub(crate) fn check_enabled(&self) -> Result<(), SoundError> {
        if self.not_sound {
            Err(SoundError::Disabled)
        } else {
            Ok(())
        }
    }

    /// 音を出力するスレッドを始める。始めた後と、キャプチャの間は何もしない。
    pub(crate) fn start(&self) -> Result<(), Error> {
        self.check_enabled()?;
        self.is_started.set(true);
        if self.is_capturing.get() {
            return Ok(());
        }
        let mut thread = self.thread.borrow_mut();
        if thread.is_none() {
            let backend = Arc::clone(&self.backend);
            *thread = Some(OutputThread::start(Arc::clone(&self.shared), backend)?);
        }
        Ok(())
    }

    /// 音を出力するスレッドを始め、音を出力できるかを調べる。
    pub(crate) fn check_output(&self) -> Result<(), Error> {
        self.start()?;
        Ok(self.shared.check_output()?)
    }

    /// ウィンドウが非アクティブで待っている間、再生を止める。
    pub(crate) fn set_paused(&self, paused: bool) {
        self.shared.mixer().set_paused(paused);
    }

    /// すべての音を止め、鳴り終わるのを待っていた音を解放する。
    fn stop_all(&self) {
        self.file_sound.take();
        let finished = {
            let mut mixer = self.shared.mixer();
            mixer.stop_all();
            mixer.take_finished()
        };
        // 標本は、ミキサーのロックを手放してから解放する。
        drop(finished);
    }

    /// 終了処理。音を出力するスレッドを終える。
    pub(crate) fn shut_down(&self) {
        self.thread.take();
        self.stop_all();
    }
}

/// 音のハンドルです。DxLibのサウンドハンドルに当たります。
///
/// [`Dx::load_sound_mem`](crate::Dx::load_sound_mem)などで作ります。
/// 複製(`clone`)した値は、同じ音を指します。独立した音が必要なときは、
/// [`Dx::duplicate_sound_mem`](crate::Dx::duplicate_sound_mem)を使います。
///
/// 最後の値を破棄すると、再生を止めて音を解放します。`DeleteSoundMem`に当たる関数はありません。
#[derive(Clone)]
pub struct Sound(Handle<SoundResource>);

struct SoundResource {
    id: SoundId,
    format: SoundFormat,
    total_samples: u64,
    data: SoundData,
    shared: Arc<Shared>,
}

/// 音の標本を用意する方法。
enum SoundData {
    /// すべてメモリに置いている。
    Memory(PcmSound),
    /// 再生しながら、別のスレッドで用意する。
    Stream(StreamThread),
}

impl Resource for SoundResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Sound);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let format = self.format;
        write!(
            f,
            "周波数 {}Hz、チャンネル数 {}、長さ {}サンプル",
            format.samples_per_sec, format.channels, self.total_samples,
        )
    }
}

impl Drop for SoundResource {
    fn drop(&mut self) {
        // 音のデータは、ミキサーのロックを手放してから解放する。
        let released = self.shared.mixer().release(self.id);
        let is_released = released.is_some();
        drop(released);
        // 鳴り終わるまで残す音のスレッドは、鳴り終わると自分で終わる。
        if let SoundData::Stream(stream) = &self.data
            && is_released
        {
            stream.join();
        }
    }
}

impl fmt::Debug for Sound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sound").finish_non_exhaustive()
    }
}

impl Sound {
    /// ミキサーと、その中の識別子を使って`f`を呼ぶ。
    fn with_mixer<R>(
        &self,
        inner: &Inner,
        f: impl FnOnce(&mut Mixer, SoundId) -> R,
    ) -> Result<R, Error> {
        let resource = self.0.get(inner)?;
        Ok(f(&mut resource.shared.mixer(), resource.id))
    }

    /// ミキサーに登録した音を使って`f`を呼ぶ。
    fn with<R>(&self, inner: &Inner, f: impl FnOnce(&mut MixerSound) -> R) -> Result<R, Error> {
        self.with_mixer(inner, |mixer, id| mixer.sound_mut(id).map(f))?
            // ハンドルがある間は、必ず登録されている。
            .ok_or(Error::HandleOwnerMismatch)
    }

    /// `change`の後に鳴らす標本をそろえる。返した値は、ミキサーで`change`を行うまで残す。
    ///
    /// すべてメモリに置いている音では、何もしない。
    fn prepare(&self, inner: &Inner, change: PlanChange) -> Result<Option<PreparedStream>, Error> {
        let resource = self.0.get(inner)?;
        let SoundData::Stream(stream) = &resource.data else {
            return Ok(None);
        };
        let plan = resource.shared.mixer().plan(resource.id, change)?;
        plan.map(|plan| stream.prepare(plan)).transpose()
    }

    /// 再生しながら用意する標本を読めなかったときに、その原因を1回だけ返す。
    fn check_stream(&self, inner: &Inner) -> Result<(), Error> {
        match &self.0.get(inner)?.data {
            SoundData::Memory(_) => Ok(()),
            SoundData::Stream(stream) => stream.check(),
        }
    }

    /// 試験のために、予定した標本がすべてそろうのを待つ。時間を過ぎると`false`を返す。
    #[cfg(feature = "testing")]
    pub(crate) fn wait_stream(&self, inner: &Inner, timeout: std::time::Duration) -> bool {
        match self.0.get(inner).map(|resource| &resource.data) {
            Ok(SoundData::Stream(stream)) => stream.buffer().wait_filled(timeout),
            _ => true,
        }
    }
}
