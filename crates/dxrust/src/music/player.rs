//! MIDIを演奏するスレッドと、音源の共通の形。

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use dxrust_core::MidiSequencer;
use windows::Win32::Foundation::E_UNEXPECTED;

use crate::{MusicError, error::OsError};

/// 音量の変更や停止に応じるまでの、最長の時間。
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
        receiver.recv().unwrap_or_else(|_| {
            let error = OsError::new("MIDIを演奏するスレッド", E_UNEXPECTED);
            Err(MusicError::CreateThread(error))
        })?;
        Ok(playback)
    }

    /// 演奏中かを返す。途中で失敗していれば、原因を1回だけ返す。
    pub(super) fn check(&self) -> Result<bool, MusicError> {
        let mut state = lock(&self.state);
        match state.error.take() {
            Some(error) => Err(error),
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
        sequencer.set_volume(volume, |message| output.send(message))?;
        sequencer.advance(elapsed, |message| output.send(message))?;
        if sequencer.is_finished() {
            return Ok(());
        }
        lock(state).position = sequencer.position();
        output.wait(sequencer.next_event_in().min(POLL));
    }
}
