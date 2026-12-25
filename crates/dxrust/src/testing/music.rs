//! MIDIの演奏の試験のための機能。

use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use crate::{
    Dx,
    DxBuilder,
    Error,
    Music,
    MusicError,
    Sound,
    music::{
        MidiOut,
        player::{MidiBackend, MidiOutput},
    },
};

/// 応答を待つ最長の時間。これを過ぎたら、試験の失敗とする。
const TIMEOUT: Duration = Duration::from_secs(30);

/// 演奏するスレッドが1回に待ってよい、最長の時間。
const MAX_WAIT: Duration = Duration::from_millis(10);

/// 音源の代わりに、送られたメッセージを記録する出力先。複製した値は、同じ出力先を指します。
///
/// 時刻は、[`Self::advance`]を呼んだときだけ進みます。
#[derive(Clone, Default)]
pub struct ManualMidiOutput(Arc<Manual>);

#[derive(Default)]
struct Manual {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    now: Duration,
    messages: Vec<Vec<u8>>,
    /// 演奏するスレッドが、送り終えて待った回数。
    waits: u64,
    /// 演奏するスレッドが待とうとした、短すぎるか長すぎる時間。
    bad_wait: Option<Duration>,
    is_open: bool,
    /// 音源を開いた回数。
    opened: usize,
    open_error: Option<MusicError>,
    send_error: Option<MusicError>,
}

impl Manual {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn error(operation: &'static str, code: Option<u32>) -> Option<MusicError> {
    code.map(|code| MusicError::OutputUnavailable { operation, code })
}

impl ManualMidiOutput {
    /// MIDIの音源を、この値にします。
    pub fn apply(&self, mut builder: DxBuilder) -> DxBuilder {
        builder.music.backend = Some(Arc::new(self.clone()));
        builder
    }

    /// 時刻を進め、その時刻までのメッセージが送られるのを待って、前に受け取った後のメッセージを返します。
    pub fn advance(&self, duration: Duration) -> Vec<Vec<u8>> {
        let mut state = self.0.lock();
        state.now += duration;
        // 進める前の時刻で処理している途中かもしれないので、もう1回分を待つ。
        let target = state.waits + 2;
        let (mut state, result) = self
            .0
            .changed
            .wait_timeout_while(state, TIMEOUT, |state| {
                state.is_open && state.waits < target
            })
            .unwrap_or_else(PoisonError::into_inner);
        assert!(!result.timed_out(), "演奏が進むのを待てませんでした");
        // 長く待つと、停止や音量の変更にすぐに応じられない。待たないと、CPUを使い続ける。
        assert_eq!(state.bad_wait, None, "待つ時間が不正です");
        std::mem::take(&mut state.messages)
    }

    /// 音源を開けない状態にします。`None`なら、開ける状態に戻します。
    pub fn set_open_error(&self, code: Option<u32>) {
        self.0.lock().open_error = error("open", code);
    }

    /// メッセージを送れない状態にします。`None`なら、送れる状態に戻します。
    pub fn set_send_error(&self, code: Option<u32>) {
        self.0.lock().send_error = error("send", code);
    }

    /// 音源を開いているか。
    pub fn is_open(&self) -> bool {
        self.0.lock().is_open
    }

    /// 音源を開いた回数。
    pub fn opened(&self) -> usize {
        self.0.lock().opened
    }
}

impl MidiBackend for ManualMidiOutput {
    fn open(&self) -> Result<Box<dyn MidiOutput>, MusicError> {
        let mut state = self.0.lock();
        if let Some(error) = &state.open_error {
            return Err(error.clone());
        }
        assert!(!state.is_open, "音源を閉じる前に、もう一度開きました");
        state.is_open = true;
        state.opened += 1;
        Ok(Box::new(Output(Arc::clone(&self.0))))
    }
}

struct Output(Arc<Manual>);

impl MidiOutput for Output {
    fn send(&mut self, message: &[u8]) -> Result<(), MusicError> {
        let mut state = self.0.lock();
        if let Some(error) = &state.send_error {
            return Err(error.clone());
        }
        state.messages.push(message.to_vec());
        Ok(())
    }

    fn now(&self) -> Duration {
        self.0.lock().now
    }

    fn wait(&self, duration: Duration) {
        {
            let mut state = self.0.lock();
            state.waits += 1;
            if duration.is_zero() || duration > MAX_WAIT {
                state.bad_wait = Some(duration);
            }
        }
        self.0.changed.notify_all();
        std::thread::sleep(Duration::from_millis(1));
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.0.lock().is_open = false;
        self.0.changed.notify_all();
    }
}

/// MIDIの音源を、存在しない番号の機器にします。
pub fn use_missing_midi_device(mut builder: DxBuilder) -> DxBuilder {
    builder.music.backend = Some(Arc::new(MidiOut { device_id: 0xFFFE }));
    builder
}

/// MIDIではない曲を再生する音を返します。MIDIの曲なら`None`を返します。
pub fn music_sound(dx: &Dx, music: &Music) -> Result<Option<Sound>, Error> {
    music.sound(dx.enter())
}
