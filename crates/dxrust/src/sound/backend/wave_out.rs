//! Windowsの`waveOut…`関数による出力。

use std::{mem::offset_of, ptr::NonNull, slice, time::Duration};

use dxrust_core::SampleFormat;
use windows::{
    Win32::{
        Foundation::E_UNEXPECTED,
        Media::{
            Audio::{
                CALLBACK_EVENT,
                HWAVEOUT,
                WAVE_MAPPER,
                WAVEHDR,
                WHDR_DONE,
                waveOutClose,
                waveOutGetPosition,
                waveOutOpen,
                waveOutPrepareHeader,
                waveOutReset,
                waveOutUnprepareHeader,
                waveOutWrite,
            },
            MMTIME,
            TIME_BYTES,
            TIME_SAMPLES,
        },
    },
    core::{HRESULT, PSTR},
};

use super::{
    Backend,
    Body,
    Demand,
    OutputStream,
    event::Event,
    format::{I16_FRAME, encode_i16, stereo_format},
};
use crate::error::OsError;

/// 交互に使うバッファの数。原典と同じ。
const BUFFERS: usize = 2;

const HEADER_SIZE: u32 = size_of::<WAVEHDR>() as u32;

/// OSの既定の機器に、`waveOut…`関数で出力する。
#[derive(Debug)]
pub(crate) struct WaveOut {
    /// バッファ1つのフレームの数。`None`なら、1/30秒分とする。原典と同じ。
    pub(crate) buffer_samples: Option<u32>,
}

impl Backend for WaveOut {
    fn run(&self, samples_per_sec: u32, body: Body<'_>) -> Result<(), OsError> {
        // 機器を閉じた後に破棄する。
        let event = Event::new()?;
        let format = stereo_format(samples_per_sec, SampleFormat::I16);
        let mut device = HWAVEOUT::default();
        // SAFETY: `device`は書き込み可能で、`format`は正しい形式である。`event`は、機器を閉じるまで有効である。
        let result = unsafe {
            waveOutOpen(
                Some(&mut device),
                WAVE_MAPPER,
                &format,
                Some(event.handle().0 as usize),
                None,
                CALLBACK_EVENT,
            )
        };
        check("waveOutOpen", result)?;
        let frames = self.buffer_frames(samples_per_sec);
        body(&mut Stream::new(OsDevice(device), &event, frames)?)
    }
}

impl WaveOut {
    /// バッファ1つのフレームの数。
    fn buffer_frames(&self, samples_per_sec: u32) -> usize {
        self.buffer_samples.unwrap_or(samples_per_sec / 30) as usize
    }
}

/// `waveOut…`関数の戻り値を調べる。
///
/// 戻り値は`HRESULT`ではないため、利用者が定義する`HRESULT`の下位16ビットに入れる。
fn check(operation: &'static str, code: u32) -> Result<(), OsError> {
    match code {
        0 => Ok(()),
        _ => Err(OsError::new(
            operation,
            HRESULT((0xA000_0000 | (code & 0xFFFF)) as i32),
        )),
    }
}

/// 開いた機器の操作。戻り値は、`waveOut…`関数の戻り値。
///
/// # Safety
///
/// 渡されたデータを、`WHDR_DONE`にした後は読んではならない。ヘッダーとデータを、`unprepare`が0を返した後は使ってはならない。
unsafe trait Device {
    /// # Safety
    ///
    /// `header`とそのデータは、`unprepare`が成功するまで有効でなければならない。
    unsafe fn prepare(&self, header: *mut WAVEHDR) -> u32;

    /// # Safety
    ///
    /// `header`は、この機器で準備してあり、`WHDR_DONE`になるまで変更しない。
    unsafe fn write(&self, header: *mut WAVEHDR) -> u32;

    /// # Safety
    ///
    /// `header`は、`prepare`に渡したものでなければならない。
    unsafe fn unprepare(&self, header: *mut WAVEHDR) -> u32;

    fn position(&self, time: &mut MMTIME) -> u32;

    /// 再生を止め、すべてのバッファを手放させる。
    fn reset(&self);

    fn close(&self);
}

/// 開いた機器。
struct OsDevice(HWAVEOUT);

// SAFETY: `waveOut…`関数は、渡したバッファを`WHDR_DONE`にした後は使わない。
unsafe impl Device for OsDevice {
    unsafe fn prepare(&self, header: *mut WAVEHDR) -> u32 {
        // SAFETY: 機器は開いていて、`header`は呼び出し側が保証する。
        unsafe { waveOutPrepareHeader(self.0, header, HEADER_SIZE) }
    }

    unsafe fn write(&self, header: *mut WAVEHDR) -> u32 {
        // SAFETY: 同上。
        unsafe { waveOutWrite(self.0, header, HEADER_SIZE) }
    }

    unsafe fn unprepare(&self, header: *mut WAVEHDR) -> u32 {
        // SAFETY: 同上。
        unsafe { waveOutUnprepareHeader(self.0, header, HEADER_SIZE) }
    }

    fn position(&self, time: &mut MMTIME) -> u32 {
        // SAFETY: 機器は開いていて、`time`は書き込み可能である。
        unsafe { waveOutGetPosition(self.0, time, size_of::<MMTIME>() as u32) }
    }

    fn reset(&self) {
        // SAFETY: 機器は開いている。失敗するのは取り外されたときなどで、ほかにできることはない。
        unsafe { waveOutReset(self.0) };
    }

    fn close(&self) {
        // SAFETY: 機器は開いていて、この後は使わない。
        unsafe { waveOutClose(self.0) };
    }
}

/// 整列した[`WAVEHDR`]。`WAVEHDR`は整列が1の型なので、そのままでは、メンバーの番地の整列が保証されない。
#[repr(C, align(16))]
struct Header(WAVEHDR);

/// 機器に渡すバッファ。
///
/// 機器が別のスレッドで読み書きするため、参照を作らずにポインターで持つ。解放は`Stream`が行う。
struct Buffer {
    header: NonNull<Header>,
    data: NonNull<[u8]>,
    /// 機器に渡したか。
    is_submitted: bool,
}

impl Buffer {
    fn new(frames: usize) -> Self {
        let data = vec![0; frames * I16_FRAME].into_boxed_slice();
        let data = NonNull::from(Box::leak(data));
        let header = WAVEHDR {
            lpData: PSTR(data.as_ptr().cast()),
            dwBufferLength: data.len() as u32,
            ..Default::default()
        };
        Self {
            header: NonNull::from(Box::leak(Box::new(Header(header)))),
            data,
            is_submitted: false,
        }
    }

    /// `waveOut…`関数に渡すポインターを返す。
    fn as_ptr(&self) -> *mut WAVEHDR {
        // `Header`の先頭にある。
        self.header.as_ptr().cast()
    }

    /// メモリを解放する。
    ///
    /// # Safety
    ///
    /// 機器が使っておらず、この後に`self`を使わないときに、1回だけ呼ぶ。
    unsafe fn free(&self) {
        #[cfg(test)]
        tests::FREED.set(tests::FREED.get() + 1);
        // SAFETY: `new`で`Box`から作り、呼び出し側の約束により、ここで1回だけ戻す。
        unsafe {
            drop(Box::from_raw(self.header.as_ptr()));
            drop(Box::from_raw(self.data.as_ptr()));
        }
    }

    /// 機器が使っていないか。
    fn is_free(&self) -> bool {
        const { assert!(offset_of!(WAVEHDR, dwFlags).is_multiple_of(align_of::<u32>())) };
        // SAFETY: `header`は有効である。`Header`の整列は16で、`dwFlags`の位置は4の倍数なので、整列している。
        // 機器が別のスレッドで書き換えるため、読み取りを省かせない。
        let flags = unsafe { (&raw const (*self.as_ptr()).dwFlags).read_volatile() };
        !self.is_submitted || flags & WHDR_DONE != 0
    }
}

struct Stream<'a, D: Device> {
    device: D,
    event: &'a Event,
    buffers: Vec<Buffer>,
    /// これまでに渡したバッファの数。
    submitted: usize,
    position: Position,
    /// 変換した標本。
    bytes: Vec<u8>,
}

impl<'a, D: Device> Stream<'a, D> {
    fn new(device: D, event: &'a Event, frames: usize) -> Result<Self, OsError> {
        let mut stream = Self {
            device,
            event,
            buffers: Vec::new(),
            submitted: 0,
            position: Position::default(),
            bytes: Vec::new(),
        };
        for _ in 0..BUFFERS {
            let buffer = Buffer::new(frames);
            let header = buffer.as_ptr();
            stream.buffers.push(buffer);
            // SAFETY: バッファは、`unprepare`が成功するまで解放しない。準備に失敗しても、準備していない
            // バッファの`unprepare`は、何もせず成功する。
            let result = unsafe { stream.device.prepare(header) };
            check("waveOutPrepareHeader", result)?;
        }
        Ok(stream)
    }
}

impl<D: Device> OutputStream for Stream<'_, D> {
    fn demand(&mut self) -> Result<Demand, OsError> {
        // 渡した順に再生し終えるため、最も古いものを使う。
        let buffer = &self.buffers[self.submitted % BUFFERS];
        Ok(if buffer.is_free() {
            Demand::Frames(buffer.data.len() / I16_FRAME)
        } else {
            Demand::Wait
        })
    }

    fn submit(&mut self, frames: &[[f32; 2]]) -> Result<(), OsError> {
        encode_i16(frames, &mut self.bytes);
        let buffer = &mut self.buffers[self.submitted % BUFFERS];
        // 機器が読んでいるバッファを書き換えないように、必ず確かめる。
        if !buffer.is_free() || self.bytes.len() != buffer.data.len() {
            return Err(OsError::new("waveOutWrite", E_UNEXPECTED));
        }
        // SAFETY: `data`は有効で、機器は使っていない。ほかに参照はない。
        unsafe { slice::from_raw_parts_mut(buffer.data.as_ptr().cast(), buffer.data.len()) }
            .copy_from_slice(&self.bytes);
        buffer.is_submitted = true;
        // SAFETY: バッファは準備済みで、`WHDR_DONE`になるまで変更しない。
        let result = unsafe { self.device.write(buffer.as_ptr()) };
        if result != 0 {
            buffer.is_submitted = false;
        }
        self.submitted += 1;
        check("waveOutWrite", result)
    }

    fn played(&mut self) -> Result<u64, OsError> {
        let mut time = MMTIME {
            // 機器はバイト数で数えている。サンプル数を頼むと、換算の途中で桁があふれ、早く1周することがある。
            wType: TIME_BYTES,
            ..Default::default()
        };
        // 機器が取り外されると、ここで失敗する。
        check("waveOutGetPosition", self.device.position(&mut time))?;
        Ok(self.position.update(&time))
    }

    fn wait(&mut self, timeout: Duration) {
        self.event.wait(timeout);
    }
}

impl<D: Device> Drop for Stream<'_, D> {
    fn drop(&mut self) {
        self.device.reset();
        for buffer in &self.buffers {
            // SAFETY: `new`で`prepare`に渡したバッファである。
            let result = unsafe { self.device.unprepare(buffer.as_ptr()) };
            // 機器がまだ使っているかもしれないときは、解放せずに残す。
            if result == 0 {
                // SAFETY: `unprepare`が成功したので、機器はもう使わない。この後は使わない。
                unsafe { buffer.free() };
            }
        }
        self.device.close();
    }
}

/// 32ビットで1周する再生位置を、数え続ける。
#[derive(Debug, Default)]
struct Position {
    last: u32,
    /// 機器が知らせた単位での合計。
    total: u64,
    /// `total`をフレームの数に直した値。
    frames: u64,
}

impl Position {
    /// 再生し終えたフレームの数を返す。
    fn update(&mut self, time: &MMTIME) -> u64 {
        let frame = match time.wType {
            TIME_BYTES => I16_FRAME as u64,
            // 頼んだ単位に対応しない機器は、ほかの単位で返す。
            TIME_SAMPLES => 1,
            _ => return self.frames,
        };
        // SAFETY: `sample`と`cb`は同じ場所にあり、どのビットの値も正しい32ビット整数である。
        let value = unsafe { time.u.cb };
        let advanced = value.wrapping_sub(self.last);
        // わずかに戻ったときは、1周したと数えない。
        if advanced <= u32::MAX / 2 {
            self.total += u64::from(advanced);
            self.last = value;
        }
        self.frames = self.total / frame;
        self.frames
    }
}

#[cfg(test)]
mod tests;
