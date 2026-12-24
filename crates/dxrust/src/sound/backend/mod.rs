//! 混ぜた音を機器に渡すスレッドと、出力方式の共通の形。
//!
//! 出力方式を増やすときは、[`Backend`]を実装する。

mod xaudio2;

use std::{
    sync::{
        Arc,
        Condvar,
        Mutex,
        MutexGuard,
        PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle, Thread},
    time::{Duration, Instant},
};

use dxrust_core::{Mixer, OutputClock};
use windows::Win32::Foundation::E_UNEXPECTED;

pub(crate) use self::xaudio2::XAudio2;
use crate::{SoundError, error::OsError};

/// 出力のサンプリング周波数。原典の既定値と同じ。機器の周波数には、OSが変換する。
pub(crate) const SAMPLES_PER_SEC: u32 = 44100;

/// 一度に混ぜるフレームの数。約10ミリ秒。
pub(crate) const BLOCK_FRAMES: usize = 441;

/// 機器に渡しておくブロックの数。多いほど途切れにくく、音の遅れが大きくなる。
pub(crate) const QUEUED_BLOCKS: usize = 3;

/// 機器からの知らせを待つ最長の時間。知らせがなくても、機器の状態を調べる。
const WAIT: Duration = Duration::from_millis(100);

/// 機器を使えないときに、探し直すまでの時間。
const RETRY: Duration = Duration::from_secs(1);

pub(crate) type Block = [[f32; 2]; BLOCK_FRAMES];

/// 開いた機器。
pub(crate) trait OutputStream {
    /// 渡したブロックのうち、機器がまだ再生し終えていない数を返す。機器が使えなくなっていれば`Error`を返す。
    fn queued(&self) -> Result<usize, OsError>;

    /// ブロックを機器に渡す。`queued`が[`QUEUED_BLOCKS`]より小さいときだけ呼ぶ。
    fn submit(&mut self, block: &Block) -> Result<(), OsError>;

    /// 開いてから、機器が再生し終えたフレームの数を返す。
    fn played(&self) -> u64;
}

/// 出力方式。
pub(crate) trait Backend: Send + Sync {
    /// 機器を開いて`body`に渡し、`body`が戻ったら閉じる。音を出力するスレッドで呼ぶ。
    ///
    /// 機器がブロックを再生し終えるたびに、`thread`の`unpark`を呼ぶ。`body`の結果は、そのまま返す。
    /// `Ok`を返すとすぐに呼び直されるため、`body`を呼ばずに`Ok`を返してはならない。
    fn run(
        &self,
        thread: Thread,
        body: &mut dyn FnMut(&mut dyn OutputStream) -> Result<(), OsError>,
    ) -> Result<(), OsError>;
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
    pub(crate) fn new() -> Self {
        Self {
            mixer: Mutex::new(Mixer::new(SAMPLES_PER_SEC)),
            clock: Mutex::new(OutputClock::new(SAMPLES_PER_SEC)),
            status: Mutex::new(Status::Connecting),
            status_changed: Condvar::new(),
            stop: AtomicBool::new(false),
            epoch: Instant::now(),
        }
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

    fn is_stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn update_clock(&self, played: u64) {
        lock(&self.clock).update(played, self.epoch.elapsed());
    }

    /// 続きの音を作り、これまでに混ぜたフレームの数を返す。
    fn render(&self, block: &mut Block) -> u64 {
        let (finished, mixed) = {
            let mut mixer = self.mixer();
            mixer.render(block);
            (mixer.take_finished(), mixer.mixed())
        };
        // 標本は、ミキサーのロックを手放してから解放する。
        drop(finished);
        mixed
    }

    /// 機器が使える間、音を渡し続ける。終了を求められると戻る。
    fn pump(&self, stream: &mut dyn OutputStream) -> Result<(), OsError> {
        let opened_at = self.mixer().mixed();
        let mut block = [[0.0; 2]; BLOCK_FRAMES];
        self.set_status(Status::Running);
        while !self.is_stopping() {
            let queued = stream.queued()?;
            self.update_clock(opened_at + stream.played());
            if queued < QUEUED_BLOCKS {
                self.render(&mut block);
                stream.submit(&block)?;
            } else {
                thread::park_timeout(WAIT);
            }
        }
        Ok(())
    }

    /// 機器がない間も、時間に合わせて再生位置を進める。音は捨てる。
    fn run_silently(&self, duration: Duration) {
        let start = Instant::now();
        let mut rendered = 0;
        let mut block = [[0.0; 2]; BLOCK_FRAMES];
        while !self.is_stopping() && start.elapsed() < duration {
            thread::park_timeout(Duration::from_millis(10));
            // PCの休止などで長く止まっていても、その分をまとめて混ぜない。
            let frames =
                start.elapsed().min(duration).as_millis() * u128::from(SAMPLES_PER_SEC) / 1000;
            while rendered + BLOCK_FRAMES as u128 <= frames {
                let mixed = self.render(&mut block);
                self.update_clock(mixed);
                rendered += BLOCK_FRAMES as u128;
            }
        }
    }

    fn run(&self, backend: &dyn Backend) {
        // panicで抜けたときも、待っている側に知らせる。
        let _guard = StatusGuard(self);
        while !self.is_stopping() {
            if let Err(error) = backend.run(thread::current(), &mut |stream| self.pump(stream)) {
                self.set_status(Status::Unavailable(error));
                self.run_silently(RETRY);
            }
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

/// 音を出力するスレッド。破棄すると、スレッドが終わるのを待つ。
pub(crate) struct OutputThread {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl OutputThread {
    pub(crate) fn start(
        shared: Arc<Shared>,
        backend: Arc<dyn Backend>,
    ) -> Result<Self, SoundError> {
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
mod tests {
    use super::*;

    struct Panicking;

    impl Backend for Panicking {
        fn run(
            &self,
            _: Thread,
            _: &mut dyn FnMut(&mut dyn OutputStream) -> Result<(), OsError>,
        ) -> Result<(), OsError> {
            panic!("試験のためのpanic");
        }
    }

    #[test]
    fn スレッドがpanicしても待ち続けない() {
        let shared = Arc::new(Shared::new());
        let thread = OutputThread::start(Arc::clone(&shared), Arc::new(Panicking)).unwrap();
        assert!(matches!(
            shared.check_output(),
            Err(SoundError::OutputUnavailable(error)) if error.code() == E_UNEXPECTED.0
        ));
        drop(thread);
    }
}
