//! MIDIを演奏するスレッドと、音源の共通の形。

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use dxrust_core::MidiSequencer;
use windows::Win32::Foundation::E_UNEXPECTED;

use crate::{MusicError, error::OsError};

/// 送るメッセージがないときに、音量の変更や停止を調べる間隔。
const POLL: Duration = Duration::from_millis(2);

/// 1回に進める最長の時間。PCの休止などで長く止まっていても、その間のメッセージをまとめて送らない。
const MAX_STEP: Duration = Duration::from_secs(1);

/// 開いた音源。破棄すると、鳴っている音を止めて閉じる。
pub(crate) trait MidiOutput {
    /// 1つのメッセージを送る。0xF0で始まるものは、システムエクスクルーシブメッセージ。
    fn send(&mut self, message: &[u8]) -> Result<(), MusicError>;

    /// 演奏の速さの基準にする時刻を返す。
    fn now(&self) -> Duration;

    /// `duration`だけ待つ。
    fn wait(&self, duration: Duration);
}

/// 音源の種類。
pub(crate) trait MidiBackend: Send + Sync {
    /// 音源を開く。演奏するスレッドで呼ぶ。
    fn open(&self) -> Result<Box<dyn MidiOutput>, MusicError>;
}

struct State {
    stop: bool,
    volume: i32,
    position: Duration,
    /// 演奏中か。
    playing: bool,
    /// 演奏が途中で終わった原因。
    error: Option<MusicError>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 1回の演奏。破棄すると、演奏を止め、音源を閉じるのを待つ。
pub(crate) struct MidiPlayback {
    state: Arc<Mutex<State>>,
    thread: Option<JoinHandle<()>>,
}

impl MidiPlayback {
    /// 音源を開いて、演奏を始める。
    pub(super) fn start(
        backend: Arc<dyn MidiBackend>,
        mut sequencer: MidiSequencer,
    ) -> Result<Self, MusicError> {
        let state = Arc::new(Mutex::new(State {
            stop: false,
            volume: sequencer.volume(),
            position: Duration::ZERO,
            playing: true,
            error: None,
        }));
        let (opened, receiver) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("dxrust-midi".to_owned())
            .spawn({
                let state = Arc::clone(&state);
                move || {
                    let mut output = match backend.open() {
                        Ok(output) => output,
                        Err(error) => {
                            // 受け取る側は、必ず待っている。
                            let _ = opened.send(Err(error));
                            return;
                        }
                    };
                    let _ = opened.send(Ok(()));
                    let result = run(&state, &mut sequencer, &mut *output);
                    let mut state = lock(&state);
                    state.playing = false;
                    state.error = result.err();
                }
            })
            .map_err(|error| MusicError::CreateThread(OsError::from_io("CreateThread", &error)))?;
        // 失敗したときは、`playback`の破棄がスレッドの終わりを待つ。
        let playback = Self {
            state,
            thread: Some(thread),
        };
        receiver.recv().unwrap_or_else(|_| Err(thread_panicked()))?;
        Ok(playback)
    }

    /// 演奏中かを返す。途中で失敗していれば、原因を1回だけ返す。
    pub(super) fn check(&self) -> Result<bool, MusicError> {
        let mut state = lock(&self.state);
        match state.error.take() {
            Some(error) => Err(error),
            // スレッドは`playing`を戻してから終わる。戻さずに終わるのは、panicしたときだけである。
            None if state.playing && self.thread.as_ref().is_none_or(JoinHandle::is_finished) => {
                state.playing = false;
                Err(thread_panicked())
            }
            None => Ok(state.playing),
        }
    }

    /// 曲の中の位置を返す。
    pub(super) fn position(&self) -> Duration {
        lock(&self.state).position
    }

    /// 音量を、100分の1デシベルで設定する。
    pub(super) fn set_volume(&self, volume: i32) {
        lock(&self.state).volume = volume;
    }
}

impl Drop for MidiPlayback {
    fn drop(&mut self) {
        lock(&self.state).stop = true;
        if let Some(thread) = self.thread.take() {
            // panicした場合は、標準エラーに出力済みである。
            let _ = thread.join();
        }
    }
}

fn thread_panicked() -> MusicError {
    MusicError::CreateThread(OsError::new("MIDIを演奏するスレッド", E_UNEXPECTED))
}

/// 送るのを途中でやめた理由。
enum Interrupted {
    Stopped,
    Failed(MusicError),
}

fn run(
    state: &Mutex<State>,
    sequencer: &mut MidiSequencer,
    output: &mut dyn MidiOutput,
) -> Result<(), MusicError> {
    let mut last = output.now();
    loop {
        let volume = {
            let state = lock(state);
            if state.stop {
                return Ok(());
            }
            state.volume
        };
        let now = output.now();
        let elapsed = now.saturating_sub(last).min(MAX_STEP);
        last = now;
        // 送るメッセージが多いと時間がかかるので、1つごとに停止を調べる。
        let mut send = |message: &[u8]| {
            if lock(state).stop {
                return Err(Interrupted::Stopped);
            }
            output.send(message).map_err(Interrupted::Failed)
        };
        let result = sequencer
            .set_volume(volume, &mut send)
            .and_then(|()| sequencer.advance(elapsed, &mut send));
        match result {
            Ok(()) => {}
            Err(Interrupted::Stopped) => return Ok(()),
            Err(Interrupted::Failed(error)) => return Err(error),
        }
        if sequencer.is_finished() {
            return Ok(());
        }
        lock(state).position = sequencer.position();
        output.wait(sequencer.next_event_in().min(POLL));
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Instant,
    };

    use dxrust_core::MidiSong;

    use super::*;

    /// メッセージを送るたびに、送った数を渡して関数を呼ぶ音源。
    #[derive(Clone)]
    struct Fake {
        sent: Arc<AtomicUsize>,
        on_send: fn(usize),
    }

    impl MidiBackend for Fake {
        fn open(&self) -> Result<Box<dyn MidiOutput>, MusicError> {
            Ok(Box::new(self.clone()))
        }
    }

    impl MidiOutput for Fake {
        fn send(&mut self, _: &[u8]) -> Result<(), MusicError> {
            (self.on_send)(self.sent.fetch_add(1, Ordering::SeqCst));
            Ok(())
        }

        fn now(&self) -> Duration {
            Duration::ZERO
        }

        fn wait(&self, duration: Duration) {
            thread::sleep(duration);
        }
    }

    /// 始めに`count`個のメッセージを送る曲を演奏する。
    fn play(count: usize, on_send: fn(usize)) -> (MidiPlayback, Arc<AtomicUsize>) {
        let mut track = [0, 0x90, 60, 1].repeat(count);
        track.extend([0x7F, 0xFF, 0x2F, 0]);
        let len = (track.len() as u32).to_be_bytes();
        let header = b"MThd\0\0\0\x06\0\0\0\x01\x01\xF4MTrk";
        let song = MidiSong::parse(&[&header[..], &len, &track].concat()).unwrap();
        let sequencer = MidiSequencer::new(Arc::new(song), false, true, 0);
        let sent = Arc::default();
        let backend = Arc::new(Fake {
            sent: Arc::clone(&sent),
            on_send,
        });
        (MidiPlayback::start(backend, sequencer).unwrap(), sent)
    }

    #[test]
    fn まとめて送る途中でも止まる() {
        const COUNT: usize = 20000;
        let (playback, sent) = play(COUNT, |_| thread::sleep(Duration::from_millis(1)));
        while sent.load(Ordering::SeqCst) == 0 {
            thread::yield_now();
        }
        drop(playback);
        // 全部を送るには、20秒以上かかる。
        assert!(sent.load(Ordering::SeqCst) < COUNT);
    }

    #[test]
    fn 演奏するスレッドがpanicしたら1回だけ失敗を返す() {
        let (playback, _) = play(1, |index| assert_eq!(index, 0, "試験のためのpanic"));
        let start = Instant::now();
        let error = loop {
            match playback.check() {
                Ok(true) => assert!(start.elapsed() < Duration::from_secs(30)),
                Ok(false) => panic!("失敗を返しません"),
                Err(error) => break error,
            }
            thread::sleep(Duration::from_millis(1));
        };
        assert!(matches!(error, MusicError::CreateThread(_)), "{error:?}");
        assert_eq!(playback.check(), Ok(false));
    }
}
