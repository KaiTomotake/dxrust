//! XAudio2による出力。

use std::{
    ffi::c_void,
    ops::Deref,
    sync::{
        OnceLock,
        atomic::{AtomicI32, AtomicUsize, Ordering},
    },
    thread::Thread,
};

use windows::{
    Win32::{
        Media::Audio::{
            AudioCategory_GameEffects,
            WAVEFORMATEX,
            XAudio2::{
                IXAudio2,
                IXAudio2EngineCallback,
                IXAudio2EngineCallback_Impl,
                IXAudio2SourceVoice,
                IXAudio2Voice,
                IXAudio2VoiceCallback,
                IXAudio2VoiceCallback_Impl,
                XAUDIO2_BUFFER,
                XAUDIO2_DEFAULT_CHANNELS,
                XAUDIO2_DEFAULT_PROCESSOR,
                XAUDIO2_DEFAULT_SAMPLERATE,
                XAUDIO2_E_INVALID_CALL,
                XAUDIO2_VOICE_NOPITCH,
                XAUDIO2_VOICE_STATE,
            },
        },
        System::{
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL},
        },
    },
    core::{HRESULT, HSTRING, PCWSTR, ScopedInterface, s, w},
};

use super::{BLOCK_FRAMES, Backend, Block, OutputStream, QUEUED_BLOCKS, SAMPLES_PER_SEC};
use crate::{
    com::Com,
    error::{OsError, OsResultExt as _, required},
};

/// 標本が32ビット浮動小数点数であることを表す形式タグ。
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

type CreateFn = unsafe extern "system" fn(*mut Option<IXAudio2>, u32, u32) -> HRESULT;

/// Windows 10以降に含まれるXAudio2 2.9で出力する。
#[derive(Default)]
pub(crate) struct XAudio2 {
    /// 出力機器の識別子。`None`なら、OSの既定の機器を使い、既定が変われば追従する。
    pub(crate) device_id: Option<HSTRING>,
}

impl Backend for XAudio2 {
    fn run(
        &self,
        thread: Thread,
        body: &mut dyn FnMut(&mut dyn OutputStream) -> Result<(), OsError>,
    ) -> Result<(), OsError> {
        let _com = Com::initialize_multithreaded()?;
        // SAFETY: 擬似ハンドルを、同じスレッドで使う。
        // 失敗しても、混んでいるときに途切れやすくなるだけなので、続ける。
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };

        // 変数は宣言と逆の順に破棄される。声、エンジン、コールバックの順に片付ける。
        let events = Events {
            thread,
            finished: AtomicUsize::new(0),
            error: AtomicI32::new(0),
        };
        let engine = Engine::new(&events)?;
        let device_id = self
            .device_id
            .as_ref()
            .map_or(PCWSTR::null(), |id| PCWSTR(id.as_ptr()));
        let mut master = None;
        // SAFETY: `master`は書き込み可能で、`device_id`はヌルか、呼び出しの間有効な終端付きの文字列である。
        unsafe {
            engine.engine.CreateMasteringVoice(
                &mut master,
                XAUDIO2_DEFAULT_CHANNELS,
                XAUDIO2_DEFAULT_SAMPLERATE,
                0,
                device_id,
                None,
                AudioCategory_GameEffects,
            )
        }
        .os("CreateMasteringVoice")?;
        let _master = OwnedVoice(required(master, "CreateMasteringVoice")?);
        let mut stream = Stream::new(&engine, &events)?;
        body(&mut stream)
    }
}

/// `XAudio2Create`を探す。XAudio2がないOSでも起動できるように、使うときに読み込む。
fn create_function() -> Result<CreateFn, OsError> {
    static CREATE: OnceLock<CreateFn> = OnceLock::new();
    if let Some(create) = CREATE.get() {
        return Ok(*create);
    }
    // SAFETY: OSに含まれるDLLを、システムのフォルダーだけから探す。XAudio2の内部のスレッドが残っていても
    // 安全なように、解放しない。
    let library =
        unsafe { LoadLibraryExW(w!("xaudio2_9.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .os("LoadLibraryExW")?;
    // SAFETY: `library`は読み込み済みで、名前は終端付きの文字列である。
    let create = unsafe { GetProcAddress(library, s!("XAudio2Create")) }
        .ok_or_else(|| OsError::last("GetProcAddress"))?;
    // SAFETY: `XAudio2Create`は、`xaudio2_9.dll`で、この引数と戻り値の関数として公開されている。
    // `Option<IXAudio2>`は、インターフェイスのポインターと同じ表現である。
    let create =
        unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateFn>(create) };
    Ok(*CREATE.get_or_init(|| create))
}

/// XAudio2のスレッドから呼ばれるコールバック。
///
/// XAudio2の処理を止めないように、値を書いて知らせるだけにする。
struct Events {
    thread: Thread,
    /// 再生し終えたブロックの数。
    finished: AtomicUsize,
    /// 起きたエラー。なければ0。
    error: AtomicI32,
}

impl Events {
    fn fail(&self, error: HRESULT) {
        self.error.store(error.0, Ordering::Release);
        self.thread.unpark();
    }
}

impl IXAudio2EngineCallback_Impl for Events {
    fn OnProcessingPassStart(&self) {}

    fn OnProcessingPassEnd(&self) {}

    fn OnCriticalError(&self, error: HRESULT) {
        self.fail(error);
    }
}

impl IXAudio2VoiceCallback_Impl for Events {
    fn OnVoiceProcessingPassStart(&self, _: u32) {}

    fn OnVoiceProcessingPassEnd(&self) {}

    fn OnStreamEnd(&self) {}

    fn OnBufferStart(&self, _: *mut c_void) {}

    fn OnBufferEnd(&self, _: *mut c_void) {
        self.finished.fetch_add(1, Ordering::Release);
        self.thread.unpark();
    }

    fn OnLoopEnd(&self, _: *mut c_void) {}

    fn OnVoiceError(&self, _: *mut c_void, error: HRESULT) {
        self.fail(error);
    }
}

/// エンジン。破棄すると、止めてから解放する。
struct Engine<'a> {
    engine: IXAudio2,
    callback: ScopedInterface<'a, IXAudio2EngineCallback>,
}

impl<'a> Engine<'a> {
    fn new(events: &'a Events) -> Result<Self, OsError> {
        let create = create_function()?;
        let mut engine = None;
        // SAFETY: `engine`は書き込み可能である。フラグは、文書のとおり0を渡す。
        unsafe { create(&mut engine, 0, XAUDIO2_DEFAULT_PROCESSOR) }
            .ok()
            .os("XAudio2Create")?;
        let engine = Self {
            engine: required(engine, "XAudio2Create")?,
            callback: IXAudio2EngineCallback::new(events),
        };
        // SAFETY: `callback`は、`Drop`で登録を解除するまで生きている。
        unsafe { engine.engine.RegisterForCallbacks(&*engine.callback) }
            .os("RegisterForCallbacks")?;
        Ok(engine)
    }
}

impl Drop for Engine<'_> {
    fn drop(&mut self) {
        // SAFETY: 声はすべて先に破棄している。登録していないコールバックの解除は、何もしない。
        unsafe {
            self.engine.StopEngine();
            self.engine.UnregisterForCallbacks(&*self.callback);
        }
    }
}

/// XAudio2の声。参照カウントを持たないため、破棄するときに自分で片付ける。
struct OwnedVoice<T: Deref<Target = IXAudio2Voice>>(T);

impl<T: Deref<Target = IXAudio2Voice>> Drop for OwnedVoice<T> {
    fn drop(&mut self) {
        // SAFETY: 作成に成功した声を、1回だけ破棄する。処理中のコールバックが終わるまで待つ。
        unsafe { self.0.DestroyVoice() };
    }
}

struct Stream<'a> {
    // フィールドは宣言順に破棄される。声を、コールバックとブロックより先に片付ける。
    voice: OwnedVoice<IXAudio2SourceVoice>,
    _callback: ScopedInterface<'a, IXAudio2VoiceCallback>,
    events: &'a Events,
    /// 機器に渡したブロックの内容。再生し終えるまで変更しない。
    blocks: [Box<Block>; QUEUED_BLOCKS],
    /// これまでに渡したブロックの数。
    submitted: usize,
}

impl<'a> Stream<'a> {
    fn new(engine: &Engine<'_>, events: &'a Events) -> Result<Self, OsError> {
        let block_align = size_of::<[f32; 2]>() as u16;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
            nChannels: 2,
            nSamplesPerSec: SAMPLES_PER_SEC,
            nAvgBytesPerSec: SAMPLES_PER_SEC * u32::from(block_align),
            nBlockAlign: block_align,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let callback = IXAudio2VoiceCallback::new(events);
        let mut voice = None;
        // SAFETY: `voice`は書き込み可能で、`format`は正しい形式である。
        // `callback`は、声を破棄するまで生きている。
        unsafe {
            engine.engine.CreateSourceVoice(
                &mut voice,
                &format,
                XAUDIO2_VOICE_NOPITCH,
                1.0,
                &*callback,
                None,
                None,
            )
        }
        .os("CreateSourceVoice")?;
        let stream = Self {
            voice: OwnedVoice(required(voice, "CreateSourceVoice")?),
            _callback: callback,
            events,
            blocks: std::array::from_fn(|_| Box::new([[0.0; 2]; BLOCK_FRAMES])),
            submitted: 0,
        };
        // SAFETY: 声は有効である。ブロックを渡すまでは、無音を再生する。
        unsafe { stream.voice.0.Start(0, 0) }.os("IXAudio2SourceVoice::Start")?;
        Ok(stream)
    }
}

impl OutputStream for Stream<'_> {
    fn queued(&self) -> Result<usize, OsError> {
        let error = HRESULT(self.events.error.load(Ordering::Acquire));
        if error.is_err() {
            return Err(OsError::new("XAudio2", error));
        }
        Ok(self.submitted - self.events.finished.load(Ordering::Acquire))
    }

    fn submit(&mut self, block: &Block) -> Result<(), OsError> {
        // 機器が読んでいるブロックを書き換えないように、空きがあることを必ず確かめる。
        if self.queued()? >= QUEUED_BLOCKS {
            return Err(OsError::new("SubmitSourceBuffer", XAUDIO2_E_INVALID_CALL));
        }
        // ブロックは渡した順に再生し終えるため、最も古い1つは空いている。
        let slot = &mut self.blocks[self.submitted % QUEUED_BLOCKS];
        **slot = *block;
        let buffer = XAUDIO2_BUFFER {
            AudioBytes: size_of::<Block>() as u32,
            pAudioData: slot.as_ptr().cast(),
            ..Default::default()
        };
        // SAFETY: `slot`は`AudioBytes`の長さがあり、声を破棄するか、再生し終えるまで、解放も変更もしない。
        unsafe { self.voice.0.SubmitSourceBuffer(&buffer, None) }.os("SubmitSourceBuffer")?;
        self.submitted += 1;
        Ok(())
    }

    fn played(&self) -> u64 {
        let mut state = XAUDIO2_VOICE_STATE::default();
        // SAFETY: `state`は書き込み可能である。
        unsafe { self.voice.0.GetState(&mut state, 0) };
        state.SamplesPlayed
    }
}
