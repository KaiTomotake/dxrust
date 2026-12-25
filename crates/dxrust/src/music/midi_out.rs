//! Windowsの`midiOut…`関数による演奏。

use std::{
    mem::offset_of,
    ptr::NonNull,
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Media::Audio::{
            CALLBACK_NULL,
            HMIDIOUT,
            MHDR_DONE,
            MIDIERR_NOTREADY,
            MIDIHDR,
            midiOutClose,
            midiOutLongMsg,
            midiOutOpen,
            midiOutPrepareHeader,
            midiOutReset,
            midiOutShortMsg,
            midiOutUnprepareHeader,
        },
        System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST},
    },
    core::PSTR,
};

use super::player::{MidiBackend, MidiOutput};
use crate::MusicError;

/// OSの既定の音源を表す番号(`MIDI_MAPPER`)。
const MIDI_MAPPER: u32 = u32::MAX;

/// 音源がほかのデータを処理しているときに、送り直す回数。1ミリ秒ずつ待つ。
const RETRIES: usize = 100;

const HEADER_SIZE: u32 = size_of::<MIDIHDR>() as u32;

/// OSの音源。
pub(crate) struct MidiOut {
    pub(crate) device_id: u32,
}

impl Default for MidiOut {
    fn default() -> Self {
        Self {
            device_id: MIDI_MAPPER,
        }
    }
}

impl MidiBackend for MidiOut {
    fn open(&self) -> Result<Box<dyn MidiOutput>, MusicError> {
        // SAFETY: 擬似ハンドルを、同じスレッドで使う。
        // 失敗しても、混んでいるときに演奏が乱れやすくなるだけなので、続ける。
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
        let mut device = HMIDIOUT::default();
        // SAFETY: `device`は書き込み可能で、コールバックは使わない。
        let result = unsafe { midiOutOpen(&mut device, self.device_id, None, None, CALLBACK_NULL) };
        check("midiOutOpen", result)?;
        Ok(Box::new(Output {
            device,
            pending: Vec::new(),
            opened_at: Instant::now(),
        }))
    }
}

/// `midiOut…`関数の戻り値を調べる。
fn check(operation: &'static str, code: u32) -> Result<(), MusicError> {
    match code {
        0 => Ok(()),
        _ => Err(MusicError::OutputUnavailable { operation, code }),
    }
}

/// 音源がほかのデータを処理している間は、送り直す。
fn retry(operation: &'static str, send: impl Fn() -> u32) -> Result<(), MusicError> {
    for _ in 0..RETRIES {
        match send() {
            MIDIERR_NOTREADY => thread::sleep(Duration::from_millis(1)),
            code => return check(operation, code),
        }
    }
    check(operation, MIDIERR_NOTREADY)
}

/// 3バイトまでのメッセージを、最初のバイトを最下位にして、1つの値にまとめる。
fn pack(message: &[u8]) -> u32 {
    let mut bytes = [0; 4];
    for (byte, value) in bytes.iter_mut().zip(message) {
        *byte = *value;
    }
    u32::from_le_bytes(bytes)
}

struct Output {
    device: HMIDIOUT,
    /// 音源が送り終えていない、システムエクスクルーシブメッセージ。
    pending: Vec<LongMessage>,
    opened_at: Instant,
}

impl Output {
    fn send_long(&mut self, message: &[u8]) -> Result<(), MusicError> {
        self.pending.retain(|pending| !pending.is_done());
        let message = LongMessage::new(self.device, message)?;
        let header = message.as_ptr();
        // SAFETY: `device`は開いていて、`header`は準備済みである。`LongMessage`は、送り終えるまで解放しない。
        retry("midiOutLongMsg", || unsafe {
            midiOutLongMsg(self.device, header, HEADER_SIZE)
        })?;
        self.pending.push(message);
        Ok(())
    }
}

impl MidiOutput for Output {
    fn send(&mut self, message: &[u8]) -> Result<(), MusicError> {
        if message.first() == Some(&0xF0) {
            return self.send_long(message);
        }
        let message = pack(message);
        // SAFETY: `device`は開いている。
        retry("midiOutShortMsg", || unsafe {
            midiOutShortMsg(self.device, message)
        })
    }

    fn now(&self) -> Duration {
        self.opened_at.elapsed()
    }

    fn wait(&self, duration: Duration) {
        thread::sleep(duration);
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        // SAFETY: `device`は開いている。鳴っている音を止め、送信中のデータを手放させる。
        // 失敗するのは音源が取り外されたときなどで、ほかにできることはない。
        unsafe { midiOutReset(self.device) };
        // 音源を閉じる前に解放する。
        self.pending.clear();
        // SAFETY: `device`は開いていて、この後は使わない。
        unsafe { midiOutClose(self.device) };
    }
}

/// 整列した[`MIDIHDR`]。`MIDIHDR`は整列が1の型なので、そのままでは、メンバーの番地の整列が保証されない。
#[repr(C, align(16))]
struct Header(MIDIHDR);

/// 音源に渡すシステムエクスクルーシブメッセージ。
///
/// 音源が別のスレッドで読み書きするため、参照を作らずにポインターで持つ。
struct LongMessage {
    device: HMIDIOUT,
    header: NonNull<Header>,
    data: NonNull<[u8]>,
}

impl LongMessage {
    fn new(device: HMIDIOUT, message: &[u8]) -> Result<Self, MusicError> {
        let data = NonNull::from(Box::leak(Box::<[u8]>::from(message)));
        let header = MIDIHDR {
            lpData: PSTR(data.as_ptr().cast()),
            dwBufferLength: message.len() as u32,
            dwBytesRecorded: message.len() as u32,
            ..Default::default()
        };
        let message = Self {
            device,
            header: NonNull::from(Box::leak(Box::new(Header(header)))),
            data,
        };
        // SAFETY: `device`は開いていて、`header`と`data`は`message`を破棄するまで有効である。
        // 準備に失敗しても、`Drop`の`midiOutUnprepareHeader`は、準備していないデータには何もせず成功する。
        let result = unsafe { midiOutPrepareHeader(device, message.as_ptr(), HEADER_SIZE) };
        check("midiOutPrepareHeader", result)?;
        Ok(message)
    }

    /// `midiOut…`関数に渡すポインターを返す。
    fn as_ptr(&self) -> *mut MIDIHDR {
        // `Header`の先頭にある。
        self.header.as_ptr().cast()
    }

    /// 音源が送り終えたか。
    fn is_done(&self) -> bool {
        const { assert!(offset_of!(MIDIHDR, dwFlags).is_multiple_of(align_of::<u32>())) };
        // SAFETY: `header`は有効である。`Header`の整列は16で、`dwFlags`の位置は4の倍数なので、整列している。
        // 音源が別のスレッドで書き換えるため、読み取りを省かせない。
        let flags = unsafe { (&raw const (*self.as_ptr()).dwFlags).read_volatile() };
        flags & MHDR_DONE != 0
    }
}

impl Drop for LongMessage {
    fn drop(&mut self) {
        // SAFETY: `device`は、`Output`がすべての`LongMessage`を破棄するまで開いている。`header`は有効である。
        let result = unsafe { midiOutUnprepareHeader(self.device, self.as_ptr(), HEADER_SIZE) };
        // 音源がまだ使っているかもしれないときは、解放せずに残す。
        if result == 0 {
            // SAFETY: `new`で`Box`から作り、ここで1回だけ戻す。`midiOutUnprepareHeader`が成功したので、
            // 音源はもう使わない(使っている間は`MIDIERR_STILLPLAYING`を返す)。
            unsafe {
                drop(Box::from_raw(self.header.as_ptr()));
                drop(Box::from_raw(self.data.as_ptr()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn 短いメッセージを1つの値にまとめる() {
        // `midiOutShortMsg`は、状態のバイトを最下位に、続くデータをその上に置く。
        assert_eq!(pack(&[0x93, 0x3C, 0x64]), 0x0064_3C93);
        assert_eq!(pack(&[0xC1, 0x05]), 0x05C1);
    }

    #[test]
    fn 音源が処理している間だけ送り直す() {
        let calls = Cell::new(0);
        // 初めの`busy`回は、処理している途中と返す。
        let send = |busy: usize, code: u32| {
            calls.set(0);
            retry("send", || {
                calls.set(calls.get() + 1);
                if calls.get() <= busy {
                    MIDIERR_NOTREADY
                } else {
                    code
                }
            })
        };
        let error = |code| {
            Err(MusicError::OutputUnavailable {
                operation: "send",
                code,
            })
        };
        assert_eq!(send(0, 0), Ok(()));
        assert_eq!(calls.get(), 1);
        assert_eq!(send(RETRIES - 1, 0), Ok(()));
        assert_eq!(calls.get(), RETRIES);
        // MMSYSERR_INVALHANDLEは、送り直さない。
        assert_eq!(send(1, 5), error(5));
        assert_eq!(calls.get(), 2);
        assert_eq!(send(usize::MAX, 0), error(MIDIERR_NOTREADY));
        assert_eq!(calls.get(), RETRIES);
    }
}
