//! DirectSoundによる出力。

use std::{
    fmt,
    ptr::null_mut,
    slice,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use dxrust_core::SampleFormat;
use windows::{
    Win32::{
        Foundation::E_UNEXPECTED,
        Media::Audio::DirectSound::{
            DSBCAPS_GETCURRENTPOSITION2,
            DSBCAPS_GLOBALFOCUS,
            DSBCAPS_LOCSOFTWARE,
            DSBPLAY_LOOPING,
            DSBSTATUS_BUFFERLOST,
            DSBSTATUS_PLAYING,
            DSBUFFERDESC,
            DSSCL_PRIORITY,
            IDirectSound8,
            IDirectSoundBuffer,
        },
        UI::WindowsAndMessaging::GetDesktopWindow,
    },
    core::{GUID, HRESULT, IUnknown, s, w},
};

use super::{
    Backend,
    Body,
    Demand,
    OutputStream,
    QUEUED_BLOCKS,
    block_frames,
    format::{I16_FRAME, encode_i16, stereo_format},
    ring::Ring,
};
use crate::{
    com::Com,
    dll,
    error::{OsError, OsResultExt as _, required},
};

/// バッファを使い切ったときに返るエラー(`DSERR_BUFFERLOST`)。
const DSERR_BUFFERLOST: HRESULT = HRESULT(0x8878_0096_u32 as i32);

/// 再生位置を調べる間隔。
const INTERVAL: Duration = Duration::from_millis(5);

/// 繰り返し再生するバッファの長さ。
const RING: Duration = Duration::from_secs(1);

type CreateFn = unsafe extern "system" fn(
    *const GUID,
    *mut Option<IDirectSound8>,
    *mut std::ffi::c_void,
) -> HRESULT;

/// 使っているDirectSoundのオブジェクトを、ほかのスレッドに渡す場所。使っていなければ空になる。
#[derive(Clone, Default)]
pub(crate) struct DirectSoundSlot(Arc<Mutex<Option<Shared>>>);

struct Shared(IDirectSound8);

impl fmt::Debug for DirectSoundSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DirectSoundSlot({:p})", self.0)
    }
}

// SAFETY: `DirectSoundCreate8`が返すオブジェクトは、アパートメントに属さず、どのスレッドからも呼べる
// (`dsound.dll`のクラスの`ThreadingModel`は`Both`で、内部で排他制御をする)。
unsafe impl Send for Shared {}

impl DirectSoundSlot {
    pub(crate) fn get(&self) -> Option<IDirectSound8> {
        let slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        slot.as_ref().map(|shared| shared.0.clone())
    }

    fn set(&self, value: Option<IDirectSound8>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = value.map(Shared);
    }
}

/// OSの既定の機器に、DirectSoundで出力する。
#[derive(Debug)]
pub(crate) struct DirectSound {
    /// OSがソフトウェアで混ぜるバッファを使うか。
    pub(crate) software_mixing: bool,
    pub(crate) slot: DirectSoundSlot,
}

impl Backend for DirectSound {
    fn run(&self, samples_per_sec: u32, body: Body<'_>) -> Result<(), OsError> {
        let _com = Com::initialize_multithreaded()?;
        // SAFETY: `DirectSoundCreate8`は、`dsound.dll`で、この引数と戻り値の関数として公開されている。
        // `Option<IDirectSound8>`は、インターフェイスのポインターと同じ表現である。
        let create = unsafe { dll::load::<CreateFn>(w!("dsound.dll"), s!("DirectSoundCreate8")) }?;
        let mut device = None;
        // SAFETY: `device`は書き込み可能で、ほかの引数は省略できる。
        unsafe { create(std::ptr::null(), &mut device, null_mut()) }
            .ok()
            .os("DirectSoundCreate8")?;
        let device = required(device, "DirectSoundCreate8")?;
        self.run_with(&device, samples_per_sec, body)
    }
}

impl DirectSound {
    fn run_with(
        &self,
        device: &IDirectSound8,
        samples_per_sec: u32,
        body: Body<'_>,
    ) -> Result<(), OsError> {
        // SAFETY: デスクトップのウィンドウは、常に有効である。
        unsafe { device.SetCooperativeLevel(GetDesktopWindow(), DSSCL_PRIORITY) }
            .os("SetCooperativeLevel")?;
        let mut stream = Stream::new(device, self.software_mixing, samples_per_sec)?;
        self.slot.set(Some(device.clone()));
        // panicで抜けたときも、手放す。
        let _guard = SlotGuard(&self.slot);
        body(&mut stream)
    }
}

struct SlotGuard<'a>(&'a DirectSoundSlot);

impl Drop for SlotGuard<'_> {
    fn drop(&mut self) {
        self.0.set(None);
    }
}

struct Stream {
    buffer: IDirectSoundBuffer,
    ring: Ring,
    ring_frames: u32,
    /// 用意しておくフレームの数。
    lead: u64,
    /// 最後に再生位置を調べた時刻。
    advanced_at: Instant,
    /// 書き込む標本。
    bytes: Vec<u8>,
}

impl Stream {
    fn new(
        device: &IDirectSound8,
        software_mixing: bool,
        samples_per_sec: u32,
    ) -> Result<Self, OsError> {
        let mut format = stereo_format(samples_per_sec, SampleFormat::I16);
        let ring_frames = samples_per_sec * RING.as_secs() as u32;
        let location = if software_mixing {
            DSBCAPS_LOCSOFTWARE
        } else {
            0
        };
        let description = DSBUFFERDESC {
            dwSize: size_of::<DSBUFFERDESC>() as u32,
            // ウィンドウが前面にないときに止めるかは、ミキサーが決める。
            dwFlags: DSBCAPS_GLOBALFOCUS | DSBCAPS_GETCURRENTPOSITION2 | location,
            dwBufferBytes: ring_frames * I16_FRAME as u32,
            lpwfxFormat: &mut format,
            ..Default::default()
        };
        let mut buffer = None;
        // SAFETY: `description`と、そこから指す`format`は、呼び出しの間有効である。`buffer`は書き込み可能である。
        unsafe { device.CreateSoundBuffer(&description, &mut buffer, None::<&IUnknown>) }
            .os("CreateSoundBuffer")?;
        let mut stream = Self {
            buffer: required(buffer, "CreateSoundBuffer")?,
            ring: Ring::new(ring_frames),
            ring_frames,
            lead: (block_frames(samples_per_sec) * QUEUED_BLOCKS) as u64,
            advanced_at: Instant::now(),
            bytes: Vec::new(),
        };
        // 作った直後の内容は、決まっていない。
        stream.silence(0..ring_frames.into())?;
        // SAFETY: バッファは有効である。
        unsafe { stream.buffer.Play(0, 0, DSBPLAY_LOOPING) }.os("IDirectSoundBuffer::Play")?;
        stream.advanced_at = Instant::now();
        Ok(stream)
    }

    /// `range`の位置に無音を書く。
    fn silence(&mut self, range: std::ops::Range<u64>) -> Result<(), OsError> {
        self.bytes.clear();
        self.bytes
            .resize((range.end - range.start) as usize * I16_FRAME, 0);
        self.write(range.start)
    }

    /// `bytes`を、フレーム単位の位置`start`から書く。
    fn write(&mut self, start: u64) -> Result<(), OsError> {
        if self.bytes.is_empty() {
            return Ok(());
        }
        let offset = (start % u64::from(self.ring_frames)) as u32 * I16_FRAME as u32;
        let len = self.bytes.len() as u32;
        let (mut first, mut second) = (null_mut(), null_mut());
        let (mut first_len, mut second_len) = (0, 0);
        // SAFETY: 出力の引数は、すべて書き込み可能である。
        unsafe {
            self.buffer.Lock(
                offset,
                len,
                &mut first,
                &mut first_len,
                Some(&mut second),
                Some(&mut second_len),
                0,
            )
        }
        .os("IDirectSoundBuffer::Lock")?;
        let mut rest = &self.bytes[..];
        for (pointer, len) in [(first, first_len), (second, second_len)] {
            let (part, tail) = rest.split_at(rest.len().min(len as usize));
            rest = tail;
            if !pointer.is_null() {
                // SAFETY: `Lock`に成功したので、`pointer`は`Unlock`まで、`len`バイトを書き込める。
                unsafe { slice::from_raw_parts_mut(pointer.cast::<u8>(), part.len()) }
                    .copy_from_slice(part);
            }
        }
        // SAFETY: `Lock`が返した範囲を、そのまま渡す。
        unsafe {
            self.buffer
                .Unlock(first, first_len, Some(second.cast_const()), second_len)
        }
        .os("IDirectSoundBuffer::Unlock")
    }
}

impl OutputStream for Stream {
    fn demand(&mut self) -> Result<Demand, OsError> {
        // 1周したかどうかが分からなくなる前に、開き直す。
        let now = Instant::now();
        if now - self.advanced_at >= RING * 9 / 10 {
            return Ok(Demand::Reopen);
        }
        // SAFETY: バッファは有効である。
        let status = unsafe { self.buffer.GetStatus() }.os("IDirectSoundBuffer::GetStatus")?;
        if status & DSBSTATUS_BUFFERLOST != 0 {
            return Err(OsError::new("IDirectSoundBuffer", DSERR_BUFFERLOST));
        }
        if status & DSBSTATUS_PLAYING == 0 {
            return Err(OsError::new("IDirectSoundBuffer", E_UNEXPECTED));
        }
        let (mut play, mut write) = (0, 0);
        // SAFETY: 2つの出力は、書き込み可能である。
        unsafe {
            self.buffer
                .GetCurrentPosition(Some(&mut play), Some(&mut write))
        }
        .os("IDirectSoundBuffer::GetCurrentPosition")?;
        self.advanced_at = now;
        let played = self
            .ring
            .advance(play / I16_FRAME as u32, write / I16_FRAME as u32);
        // 続きを書くのが間に合わないときに、前の音を繰り返さない。
        self.silence(played)?;
        Ok(self.ring.demand(self.lead))
    }

    fn submit(&mut self, frames: &[[f32; 2]]) -> Result<(), OsError> {
        encode_i16(frames, &mut self.bytes);
        let range = self.ring.write(frames.len());
        self.write(range.start)
    }

    fn played(&mut self) -> Result<u64, OsError> {
        Ok(self.ring.played())
    }

    fn wait(&mut self, timeout: Duration) {
        thread::park_timeout(timeout.min(INTERVAL));
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: バッファは有効である。失敗しても、直後に解放する。
        let _ = unsafe { self.buffer.Stop() };
    }
}

#[cfg(test)]
mod tests;
