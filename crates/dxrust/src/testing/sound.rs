//! 音の出力の試験のための機能。

use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::{self, Thread},
    time::Duration,
};

use windows::{Win32::Foundation::E_FAIL, core::h};

use crate::{
    Dx,
    DxBuilder,
    Sound,
    error::OsError,
    sound::backend::{Backend, Body, Demand, OutputStream, XAudio2, block_frames},
};

/// 応答を待つ最長の時間。これを過ぎたら、試験の失敗とする。
const TIMEOUT: Duration = Duration::from_secs(30);

/// 機器の代わりに、求めた分だけ音を受け取る出力先。複製した値は、同じ出力先を指します。
#[derive(Clone, Default)]
pub struct ManualSoundOutput(Arc<Manual>);

#[derive(Debug, Default)]
struct Manual {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct State {
    disconnected: bool,
    /// 受け取ると約束したブロックの数。
    requested: usize,
    /// 受け取ったブロックの数。
    received: usize,
    /// 受け取った音。`render`が取り出す。
    frames: Vec<[f32; 2]>,
    /// 音を出力するスレッド。機器を開いている間だけある。
    thread: Option<Thread>,
    /// 機器を開いた回数。
    opened: usize,
    /// 機器を開こうとした回数。
    attempts: usize,
    /// 最後に機器を開くまでに受け取ったブロックの数。
    received_before_open: usize,
    /// 受け取ってから、再生し終えるまでのブロックの数。
    delay: usize,
}

impl Manual {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 条件が満たされるまで待つ。
    fn wait(&self, what: &str, done: impl Fn(&State) -> bool) -> MutexGuard<'_, State> {
        let (state, result) = self
            .changed
            .wait_timeout_while(self.lock(), TIMEOUT, |state| !done(state))
            .unwrap_or_else(PoisonError::into_inner);
        assert!(!result.timed_out(), "{what}のを待てませんでした");
        state
    }
}

impl ManualSoundOutput {
    /// 音の出力先を、この値にします。
    pub fn apply(&self, mut builder: DxBuilder) -> DxBuilder {
        builder.sound.backend = Some(self.0.clone());
        builder
    }

    /// `render`が一度に作るフレームの単位。サンプリング周波数が既定値のときの値で、1/100秒に当たる。
    pub const BLOCK_FRAMES: usize = block_frames(44100);

    /// 続きの`blocks`ブロックの音を受け取ります。
    pub fn render(&self, blocks: usize) -> Vec<[f32; 2]> {
        let target = {
            let mut state = self.0.lock();
            state.requested += blocks;
            if let Some(thread) = &state.thread {
                thread.unpark();
            }
            state.requested
        };
        let mut state = self.0.wait("音ができる", |state| state.received >= target);
        std::mem::take(&mut state.frames)
    }

    /// 機器が取り外された状態にします。
    pub fn disconnect(&self) {
        let mut state = self.0.lock();
        state.disconnected = true;
        if let Some(thread) = &state.thread {
            thread.unpark();
        }
        drop(state);
        drop(self.0.wait("機器を閉じる", |state| state.thread.is_none()));
    }

    /// 初めから機器がない状態にします。機器を開く前に呼びます。
    pub fn disconnect_unopened(&self) {
        self.0.lock().disconnected = true;
    }

    /// 機器を開こうとした回数。失敗したものも数えます。
    pub fn attempts(&self) -> usize {
        self.0.lock().attempts
    }

    /// 機器が再び使える状態にし、開き直されるのを待ちます。
    pub fn reconnect(&self) {
        self.0.lock().disconnected = false;
        drop(self.0.wait("機器を開く", |state| state.thread.is_some()));
    }

    /// 受け取った音を、さらに`blocks`ブロックを受け取った時点で再生し終えたものとします。
    ///
    /// 既定値は0で、受け取った音をすぐに再生し終えたものとします。
    pub fn set_delay(&self, blocks: usize) {
        self.0.lock().delay = blocks;
    }

    /// 機器を開いた回数。
    pub fn opened(&self) -> usize {
        self.0.lock().opened
    }

    /// 機器を開いているか。
    pub fn is_open(&self) -> bool {
        self.0.lock().thread.is_some()
    }
}

impl Backend for Manual {
    fn run(&self, samples_per_sec: u32, body: Body<'_>) -> Result<(), OsError> {
        {
            let mut state = self.lock();
            state.attempts += 1;
            if state.disconnected {
                return Err(OsError::new("機器を開く処理", E_FAIL));
            }
            state.thread = Some(thread::current());
            state.opened += 1;
            state.received_before_open = state.received;
        }
        self.changed.notify_all();
        let result = body(&mut ManualStream {
            manual: self,
            block: block_frames(samples_per_sec),
        });
        self.lock().thread = None;
        self.changed.notify_all();
        result
    }
}

struct ManualStream<'a> {
    manual: &'a Manual,
    /// 1ブロックのフレームの数。
    block: usize,
}

impl OutputStream for ManualStream<'_> {
    fn demand(&mut self) -> Result<Demand, OsError> {
        let state = self.manual.lock();
        if state.disconnected {
            return Err(OsError::new("機器への出力", E_FAIL));
        }
        Ok(if state.received < state.requested {
            Demand::Frames(self.block)
        } else {
            Demand::Wait
        })
    }

    fn submit(&mut self, frames: &[[f32; 2]]) -> Result<(), OsError> {
        let mut state = self.manual.lock();
        state.frames.extend_from_slice(frames);
        state.received += 1;
        drop(state);
        self.manual.changed.notify_all();
        Ok(())
    }

    fn played(&mut self) -> Result<u64, OsError> {
        let state = self.manual.lock();
        let received = state.received - state.received_before_open;
        Ok((received.saturating_sub(state.delay) * self.block) as u64)
    }
}

/// 音の出力先を、XAudio2の存在しない機器にします。
pub fn use_missing_sound_device(mut builder: DxBuilder) -> DxBuilder {
    builder.sound.backend = Some(Arc::new(XAudio2 {
        device_id: Some(h!("dxrustの試験のための、存在しない機器").clone()),
    }));
    builder
}

/// 登録されている[`SoftSoundPlayer`](crate::SoftSoundPlayer)の数を返します。
pub fn player_count(dx: &Dx) -> usize {
    dx.enter().sound.shared.mixer().player_count()
}

/// ミキサーに登録されている音の数を返します。
pub fn sound_count(dx: &Dx) -> usize {
    dx.enter().sound.shared.mixer().sound_count()
}

/// ストリーム再生の音で、先に用意する標本がすべてそろうのを待ちます。
pub fn wait_stream_sound(dx: &Dx, sound: &Sound) {
    assert!(
        sound.wait_stream(dx.enter(), TIMEOUT),
        "標本がそろうのを待てませんでした"
    );
}
