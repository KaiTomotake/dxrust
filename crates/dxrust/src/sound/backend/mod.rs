//! 混ぜた音を機器に渡すスレッドと、出力方式の共通の形。
//!
//! 出力方式を増やすときは、[`Backend`]を実装する。

mod direct_sound;
mod event;
mod fallback;
mod format;
mod ring;
mod silent;
mod wasapi;
mod wave_out;
mod xaudio2;

use std::{
    fmt,
    sync::{
        Arc,
        Condvar,
        Mutex,
        MutexGuard,
        PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use dxrust_core::{Mixer, OutputClock};
use windows::Win32::{
    Foundation::E_UNEXPECTED,
    System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL},
};

pub(crate) use self::{
    direct_sound::{DirectSound, DirectSoundSlot},
    fallback::Fallback,
    silent::Silent,
    wasapi::Wasapi,
    wave_out::WaveOut,
    xaudio2::XAudio2,
};
use crate::{SoundError, error::OsError};

/// 機器に渡しておくブロックの数。多いほど途切れにくく、音の遅れが大きくなる。
pub(crate) const QUEUED_BLOCKS: usize = 3;

/// 機器からの知らせを待つ最長の時間。知らせがなくても、機器の状態を調べる。
const WAIT: Duration = Duration::from_millis(100);

/// 機器を使えないときに、探し直すまでの時間。
pub(crate) const RETRY: Duration = Duration::from_secs(1);

/// 一度に混ぜるフレームの数。約10ミリ秒。
pub(crate) const fn block_frames(samples_per_sec: u32) -> usize {
    samples_per_sec as usize / 100
}

/// 開いた機器が、次に求めること。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Demand {
    /// この数のフレームを渡す。
    Frames(usize),
    /// 空きができるまで待つ。
    Wait,
    /// 閉じて、開き直す。
    Reopen,
}

/// 開いた機器。
pub(crate) trait OutputStream {
    /// 音を渡し始める前に、それまでに混ぜたフレームの数を受け取る。
    fn start(&mut self, mixed: u64) {
        let _ = mixed;
    }

    /// 機器が次に求めることを返す。機器が使えなくなっていれば`Error`を返す。
    fn demand(&mut self) -> Result<Demand, OsError>;

    /// `demand`が求めた数のフレームを、機器に渡す。
    fn submit(&mut self, frames: &[[f32; 2]]) -> Result<(), OsError>;

    /// 開いてから、機器が再生し終えたフレームの数を返す。渡したフレームの数で数える。
    fn played(&mut self) -> Result<u64, OsError>;

    /// `demand`が変わりうるまで、`timeout`を上限として待つ。
    ///
    /// `unpark`で戻らない方式もあるため、終了は、最長で`timeout`だけ遅れる。
    fn wait(&mut self, timeout: Duration) {
        thread::park_timeout(timeout);
    }
}

/// 機器を開いた後に行う処理。
pub(crate) type Body<'a> = &'a mut dyn FnMut(&mut dyn OutputStream) -> Result<(), OsError>;

/// 出力方式。
pub(crate) trait Backend: fmt::Debug + Send + Sync {
    /// 機器を開いて`body`に渡し、`body`が戻ったら閉じる。音を出力するスレッドで呼ぶ。
    ///
    /// `body`には、`samples_per_sec`の音を渡させる。`body`の結果は、そのまま返す。
    /// `Ok`を返すとすぐに呼び直されるため、`body`を呼ばずに`Ok`を返してはならない。
    fn run(&self, samples_per_sec: u32, body: Body<'_>) -> Result<(), OsError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    /// 最初の機器を開いている。
    Connecting,
    Running,
    Unavailable(OsError),
}

/// `Dx`のスレッドと、音を出力するスレッドが共有する状態。
///
/// 複数のロックを同時に取るときは、`mixer`、`clock`の順に取る。
pub(crate) struct Shared {
    samples_per_sec: u32,
    mixer: Mutex<Mixer>,
    clock: Mutex<OutputClock>,
    status: Mutex<Status>,
    status_changed: Condvar,
    stop: AtomicBool,
    /// `clock`の時刻の基準。
    epoch: Instant,
}

/// ほかのスレッドがpanicした後も、続けて使う。どの値も、途中で止まって困る状態にはならない。
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub(crate) fn new(samples_per_sec: u32) -> Self {
        Self {
            samples_per_sec,
            mixer: Mutex::new(Mixer::new(samples_per_sec)),
            clock: Mutex::new(OutputClock::new(samples_per_sec)),
            status: Mutex::new(Status::Connecting),
            status_changed: Condvar::new(),
            stop: AtomicBool::new(false),
            epoch: Instant::now(),
        }
    }

    /// 音を混ぜるサンプリング周波数。機器の周波数には、OSか出力方式が変換する。
    pub(crate) fn samples_per_sec(&self) -> u32 {
        self.samples_per_sec
    }

    pub(crate) fn mixer(&self) -> MutexGuard<'_, Mixer> {
        lock(&self.mixer)
    }

    /// 機器が再生し終えたフレームの数を推定する。
    pub(crate) fn played(&self, mixer: &Mixer) -> u64 {
        lock(&self.clock).played(self.epoch.elapsed(), mixer.mixed())
    }

    /// 最初の機器を開き終えるのを待ち、使えなければ原因を返す。
    pub(crate) fn check_output(&self) -> Result<(), SoundError> {
        let status = self
            .status_changed
            .wait_while(lock(&self.status), |status| *status == Status::Connecting)
            .unwrap_or_else(PoisonError::into_inner);
        match &*status {
            Status::Unavailable(error) => Err(SoundError::OutputUnavailable(error.clone())),
            Status::Connecting | Status::Running => Ok(()),
        }
    }

    fn set_status(&self, status: Status) {
        *lock(&self.status) = status;
        self.status_changed.notify_all();
    }

    /// 機器を使わずに、音を受け取る処理を始める。音を出力するスレッドは、先に終える。
    pub(crate) fn begin_capture(&self) {
        self.set_status(Status::Running);
    }

    /// 機器を使わずに、続きの音を受け取る。
    pub(crate) fn capture(&self, frames: &mut [[f32; 2]]) {
        self.render(frames);
        let mixed = self.mixer().mixed();
        self.update_clock(mixed);
    }

    fn is_stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn update_clock(&self, played: u64) {
        lock(&self.clock).update(played, self.epoch.elapsed());
    }

    /// 続きの音を作る。
    fn render(&self, block: &mut [[f32; 2]]) {
        let finished = {
            let mut mixer = self.mixer();
            mixer.render(block);
            mixer.take_finished()
        };
        // 標本は、ミキサーのロックを手放してから解放する。
        drop(finished);
    }

    /// 機器が使える間、音を渡し続ける。終了か、開き直すことを求められると戻る。
    fn pump(&self, stream: &mut dyn OutputStream) -> Result<(), OsError> {
        self.set_status(Status::Running);
        self.feed(stream)
    }

    fn feed(&self, stream: &mut dyn OutputStream) -> Result<(), OsError> {
        let opened_at = self.mixer().mixed();
        stream.start(opened_at);
        let mut blocks = Blocks::new(self.samples_per_sec);
        let mut frames = Vec::new();
        while !self.is_stopping() {
            let demand = stream.demand()?;
            self.update_clock(opened_at + stream.played()?);
            match demand {
                Demand::Frames(len) => {
                    frames.resize(len, [0.0; 2]);
                    blocks.read(self, &mut frames);
                    stream.submit(&frames)?;
                }
                Demand::Wait => stream.wait(WAIT),
                Demand::Reopen => break,
            }
        }
        Ok(())
    }

    fn run(&self, backend: &dyn Backend) {
        // panicで抜けたときも、待っている側に知らせる。
        let _guard = StatusGuard(self);
        // SAFETY: 擬似ハンドルを、同じスレッドで使う。
        // 失敗しても、混んでいるときに途切れやすくなるだけなので、続ける。
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
        let silent = Silent::new(Some(RETRY));
        while !self.is_stopping() {
            let result = backend.run(self.samples_per_sec, &mut |stream| self.pump(stream));
            if let Err(error) = result {
                self.set_status(Status::Unavailable(error));
                // 機器がない間も、時間に合わせて再生位置を進める。
                // 音を捨てるだけなので、失敗しない。
                let _ = silent.run(self.samples_per_sec, &mut |stream| self.feed(stream));
            }
        }
    }
}

/// 混ぜた音を、求められた数のフレームに分けて渡す値。
///
/// 3D音響の変化などはブロックごとに進むため、出力方式によらず、いつも同じ大きさのブロックで混ぜる。
struct Blocks {
    block: Vec<[f32; 2]>,
    /// `block`のうち、渡し終えた数。
    used: usize,
}

impl Blocks {
    fn new(samples_per_sec: u32) -> Self {
        let block = vec![[0.0; 2]; block_frames(samples_per_sec)];
        Self {
            used: block.len(),
            block,
        }
    }

    /// `shared`の続きの音で、`frames`を満たす。
    fn read(&mut self, shared: &Shared, mut frames: &mut [[f32; 2]]) {
        while !frames.is_empty() {
            if self.used == self.block.len() {
                shared.render(&mut self.block);
                self.used = 0;
            }
            let rest = &self.block[self.used..];
            let len = rest.len().min(frames.len());
            let (head, tail) = frames.split_at_mut(len);
            head.copy_from_slice(&rest[..len]);
            self.used += len;
            frames = tail;
        }
    }
}

struct StatusGuard<'a>(&'a Shared);

impl Drop for StatusGuard<'_> {
    fn drop(&mut self) {
        let error = OsError::new("音を出力するスレッド", E_UNEXPECTED);
        self.0.set_status(Status::Unavailable(error));
    }
}

/// 音を出力するスレッド。破棄すると、スレッドが終わるのを待つ。1つの`Shared`につき、同時に1つだけ作る。
pub(crate) struct OutputThread {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl OutputThread {
    pub(crate) fn start(
        shared: Arc<Shared>,
        backend: Arc<dyn Backend>,
    ) -> Result<Self, SoundError> {
        shared.stop.store(false, Ordering::Release);
        shared.set_status(Status::Connecting);
        let thread = thread::Builder::new()
            .name("dxrust-sound".to_owned())
            .spawn({
                let shared = Arc::clone(&shared);
                move || shared.run(&*backend)
            })
            .map_err(|error| SoundError::CreateThread(OsError::from_io("CreateThread", &error)))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }
}

impl Drop for OutputThread {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            // panicした場合は、標準エラーに出力済みで、状態にも反映している。
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests;
