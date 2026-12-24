//! 動画の音声を、少しずつ復号しながらミキサーで鳴らす処理。
//!
//! 復号は専用のスレッドで行い、ミキサーが読む少し先まで[`Buffer`]に溜める。復号する処理は、[`SoundInput`]で選ぶ。

use std::{
    cell::Cell,
    collections::VecDeque,
    panic::resume_unwind,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use dxrust_codec::theora::TheoraTiming;
use dxrust_core::{FileRead, SampleFormat, SampleSource, SoundFormat, SoundId};

use super::{
    MovieDecodeError,
    MovieError,
    media_foundation::{AudioChunk, AudioDecoder, AudioFormat},
    theora,
};
use crate::{com::Com, error::OsError, sound::backend::Shared};

/// 再生を始めるときに、標本が溜まるのを待つ最長の時間。過ぎたら、音が遅れても再生を始める。
const PREPARE_TIMEOUT: Duration = Duration::from_secs(1);

/// Media Foundationでは、時刻のずれが1秒のこの数分の1より小さければ、前の標本の続きとみなす。時刻の丸めによる誤差に当たる。
const TOLERANCE_DIVISOR: u64 = 20;

/// 音声の周波数の上限。1秒分の標本を溜めるので、壊れたファイルで大量のメモリを使わないようにする。
pub(super) const MAX_SAMPLES_PER_SEC: u32 = 768_000;

/// 読んだ位置より前に残す標本の組の数。ミキサーは、標本の間を補うために、少し前の位置から読み直すことがある。
const KEPT: u64 = 256;

/// 先に復号しておく標本と、復号するスレッドへの指示。位置と数は、標本の組を単位とする。
struct State {
    /// `samples`の先頭の位置。
    start: u64,
    /// チャンネルの順に並べた標本の組。
    samples: VecDeque<f32>,
    /// ミキサーが次に読む位置。
    read_position: u64,
    /// 次に復号する位置。スレッドが受け取ると`None`に戻る。
    seek: Option<u64>,
    /// これより先の標本がない。
    finished: bool,
    /// 復号に失敗して終わった。溜めた範囲から再生するときも、復号をやり直す。
    failed: bool,
    /// 復号の失敗の原因。`take_error`で取り出すまで残す。
    error: Option<MovieDecodeError>,
    /// 音の持ち主がいなくなったか、復号するスレッドが終わった。
    closed: bool,
}

struct Buffer {
    state: Mutex<State>,
    changed: Condvar,
    channels: usize,
    samples_per_sec: u32,
    /// これより小さい時刻のずれは、誤差とみなす。
    tolerance: u64,
}

impl Buffer {
    fn new(channels: usize, samples_per_sec: u32, tolerance: u64) -> Self {
        Self {
            state: Mutex::new(State {
                start: 0,
                samples: VecDeque::new(),
                read_position: 0,
                seek: None,
                finished: false,
                failed: false,
                error: None,
                closed: false,
            }),
            changed: Condvar::new(),
            channels,
            samples_per_sec,
            tolerance,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 溜めた標本の終わりの位置。
    fn end(&self, state: &State) -> u64 {
        state.start + (state.samples.len() / self.channels) as u64
    }

    /// `position`から読めるようにし、再生を始められるだけの標本が溜まるまで待つ。
    fn prepare(&self, position: u64) {
        let ready = u64::from(self.samples_per_sec) / 5;
        let mut state = self.lock();
        state.read_position = position;
        if state.failed
            || state.seek.is_some()
            || !(state.start..=self.end(&state)).contains(&position)
        {
            state.seek = Some(position);
        }
        self.changed.notify_all();
        // 時間切れの場合も、続けて再生する。
        let _ = self
            .changed
            .wait_timeout_while(state, PREPARE_TIMEOUT, |state| {
                !state.closed
                    && (state.seek.is_some()
                        || !state.finished && self.end(state) < position.saturating_add(ready))
            });
    }

    /// `position`からの標本を取り出す。まだない標本は0にする。
    fn read(&self, position: u64, output: &mut [f32]) {
        output.fill(0.0);
        let mut state = self.lock();
        state.read_position = position + (output.len() / self.channels) as u64;
        // 使い終えた標本を捨てる。
        let used = position
            .saturating_sub(KEPT)
            .saturating_sub(state.start)
            .min(self.end(&state) - state.start);
        state.samples.drain(..used as usize * self.channels);
        state.start += used;
        let skip = (state.start.saturating_sub(position)).min(output.len() as u64) as usize;
        if position <= self.end(&state) {
            let output = output.iter_mut().skip(skip * self.channels);
            let passed = position.saturating_sub(state.start) as usize * self.channels;
            for (output, sample) in output.zip(state.samples.iter().skip(passed)) {
                *output = *sample;
            }
        }
        drop(state);
        self.changed.notify_all();
    }

    fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_all();
    }

    /// 復号を続ける。音の持ち主がいなくなると戻る。
    fn run(&self, decoder: &mut dyn Decode) {
        struct Close<'a>(&'a Buffer);
        impl Drop for Close<'_> {
            fn drop(&mut self) {
                self.0.close();
            }
        }
        // panicで抜けたときも、待っている側に知らせる。
        let _close = Close(self);

        let ahead = u64::from(self.samples_per_sec);
        // 位置を変えてから標本を溜めるまでは、ずれを誤差とみなさず、書かれた時刻に合わせる。
        let mut exact = true;
        let mut held: Option<Samples> = None;
        loop {
            let mut state = self
                .changed
                .wait_while(self.lock(), |state| {
                    !state.closed
                        && state.seek.is_none()
                        && (state.finished
                            || self.end(state) >= state.read_position.saturating_add(ahead))
                })
                .unwrap_or_else(PoisonError::into_inner);
            if state.closed {
                return;
            }
            let seek = state.seek.take();
            if let Some(position) = seek {
                state.start = position;
                state.samples.clear();
                state.finished = false;
                state.failed = false;
                held = None;
                exact = true;
            }
            drop(state);

            let result = match (seek, held.take()) {
                (Some(position), _) => decoder.seek(position).and_then(|()| decoder.read()),
                (None, Some(chunk)) => Ok(Some(chunk)),
                (None, None) => decoder.read(),
            };
            let mut state = self.lock();
            if state.seek.is_none() {
                match result {
                    Ok(Some(chunk)) => {
                        held = self.append(&mut state, chunk, exact);
                        // 無音で埋めている途中なら、残りも時刻に合わせる。
                        exact = held.is_some() || exact && state.samples.is_empty();
                    }
                    Ok(None) => state.finished = true,
                    // 途中で復号できなくなっても、映像の再生は続ける。残りは無音になる。
                    Err(error) => {
                        state.finished = true;
                        state.failed = true;
                        state.error = Some(error);
                    }
                }
            }
            drop(state);
            self.changed.notify_all();
        }
    }

    /// `chunk`を続きに加える。間が空いていれば無音で埋め、長ければ、残りを次に加えるために返す。
    fn append(&self, state: &mut State, chunk: Samples, exact: bool) -> Option<Samples> {
        let end = self.end(state);
        let tolerance = if exact { 0 } else { self.tolerance };
        if chunk.position > end && chunk.position - end >= tolerance.max(1) {
            let gap = (chunk.position - end).min(self.samples_per_sec.into()) as usize;
            let len = state.samples.len() + gap * self.channels;
            state.samples.resize(len, 0.0);
            return Some(chunk);
        }
        let late = end.saturating_sub(chunk.position);
        let skip = if late >= tolerance { late } else { 0 };
        let skip = usize::try_from(skip)
            .unwrap_or(usize::MAX)
            .saturating_mul(self.channels);
        state.samples.extend(chunk.data.iter().skip(skip));
        None
    }
}

/// 続いた標本。
pub(super) struct Samples {
    pub(super) position: u64,
    pub(super) data: Vec<f32>,
}

/// 音声の復号。位置は、標本の組を単位とする。
pub(super) trait Decode {
    /// `position`か、それより前の位置に移る。標本のない位置なら、次の標本に移ってもよい。
    fn seek(&mut self, position: u64) -> Result<(), MovieDecodeError>;

    /// 続きの標本を返す。終わりに達していれば`None`を返す。
    fn read(&mut self) -> Result<Option<Samples>, MovieDecodeError>;
}

impl Decode for AudioDecoder {
    fn seek(&mut self, position: u64) -> Result<(), MovieDecodeError> {
        // Windowsは、AVIでは、移った位置から約2ミリ秒の音を返さない。10ミリ秒前に移り、余分な音は`append`で捨てる。
        let position = position.saturating_sub(u64::from(self.format.samples_per_sec) / 100);
        let time = u128::from(position) * 10_000_000 / u128::from(self.format.samples_per_sec);
        Ok(Self::seek(self, u64::try_from(time).unwrap_or(u64::MAX))?)
    }

    fn read(&mut self) -> Result<Option<Samples>, MovieDecodeError> {
        let samples_per_sec = self.format.samples_per_sec;
        Ok(
            Self::read(self)?.map(|AudioChunk { timestamp, samples }| Samples {
                position: samples_of_time(u64::try_from(timestamp).unwrap_or(0), samples_per_sec),
                data: samples,
            }),
        )
    }
}

/// 時刻(100ナノ秒)を、最も近い標本の位置に変換する。
fn samples_of_time(time: u64, samples_per_sec: u32) -> u64 {
    const SECOND: u128 = 10_000_000;
    let position = (u128::from(time) * u128::from(samples_per_sec) + SECOND / 2) / SECOND;
    u64::try_from(position).unwrap_or(u64::MAX)
}

/// ミキサーに登録する、標本の供給元。
struct Source {
    buffer: Arc<Buffer>,
    format: SoundFormat,
    total_samples: u64,
}

impl SampleSource for Source {
    fn format(&self) -> SoundFormat {
        self.format
    }

    fn total_samples(&self) -> u64 {
        self.total_samples
    }

    fn read(&mut self, position: u64, samples: &mut [f32]) {
        self.buffer.read(position, samples);
    }
}

/// 音声の復号の方法。
pub(super) enum SoundInput {
    /// Media Foundation。値は、形式を判定するときの手掛かりにする、ファイルの名前。
    MediaFoundation(Option<String>),
    /// Ogg Theoraの動画に入っている、Ogg Vorbis。
    Theora(TheoraTiming),
}

/// 復号する処理と、溜める場所。
struct Opened {
    decoder: Box<dyn Decode>,
    format: SoundFormat,
    buffer: Arc<Buffer>,
}

impl SoundInput {
    /// 音声がなければ`None`を返す。
    fn open(self, file: FileRead) -> Result<Option<Opened>, MovieError> {
        let (decoder, format, tolerance): (Box<dyn Decode>, _, _) = match self {
            Self::MediaFoundation(name) => {
                let Some(decoder) = AudioDecoder::open(file, name.as_deref())? else {
                    return Ok(None);
                };
                let AudioFormat {
                    samples_per_sec,
                    channels,
                    channel_mask,
                } = decoder.format;
                let format = SoundFormat {
                    channel_mask,
                    ..SoundFormat::new(samples_per_sec, channels, SampleFormat::F32)
                };
                let tolerance = u64::from(samples_per_sec) / TOLERANCE_DIVISOR;
                (Box::new(decoder), format, tolerance)
            }
            Self::Theora(timing) => {
                let sound = theora::open_sound(file, &timing).map_err(MovieError::Open)?;
                let Some(sound) = sound else {
                    return Ok(None);
                };
                let format = sound.format();
                // 小さな時刻のずれは`TheoraSound`が取り除くので、返された位置にそのまま置く。
                (Box::new(sound), format, 0)
            }
        };
        let channels = usize::from(format.channels);
        let buffer = Buffer::new(channels, format.samples_per_sec, tolerance);
        Ok(Some(Opened {
            decoder,
            format,
            buffer: Arc::new(buffer),
        }))
    }
}

/// 動画の音声。
pub(super) struct MovieSound {
    id: SoundId,
    shared: Arc<Shared>,
    buffer: Arc<Buffer>,
    samples_per_sec: u32,
    thread: Cell<Option<JoinHandle<()>>>,
}

impl MovieSound {
    /// `file`の音声を鳴らせるようにする。音声がなければ`None`を返す。
    ///
    /// `duration`は動画の長さ(100ナノ秒)で、音声もここで終わる。
    pub(super) fn open(
        shared: Arc<Shared>,
        file: FileRead,
        input: SoundInput,
        duration: u64,
    ) -> Result<Option<Self>, MovieError> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("dxrust-movie-sound".to_owned())
            .spawn(move || {
                let _com = match Com::initialize_multithreaded() {
                    Ok(com) => com,
                    Err(error) => {
                        let _ = sender.send(Err(MovieError::Open(error.into())));
                        return;
                    }
                };
                let Opened {
                    mut decoder,
                    format,
                    buffer,
                } = match input.open(file) {
                    Ok(Some(opened)) => opened,
                    Ok(None) => return,
                    Err(error) => {
                        let _ = sender.send(Err(error));
                        return;
                    }
                };
                if sender.send(Ok((format, Arc::clone(&buffer)))).is_ok() {
                    buffer.run(&mut *decoder);
                }
            })
            .map_err(|error| MovieError::Open(OsError::from_io("CreateThread", &error).into()))?;
        let Ok(result) = receiver.recv() else {
            // 何も送られないのは、音声がないときか、利用者の`Stream`でpanicしたとき。
            return thread
                .join()
                .map_or_else(|payload| resume_unwind(payload), |()| Ok(None));
        };
        let (format, buffer) = result?;
        let source = Source {
            buffer: Arc::clone(&buffer),
            format,
            total_samples: samples_of_time(duration, format.samples_per_sec),
        };
        let id = shared.mixer().add(source, []);
        Ok(Some(Self {
            id,
            shared,
            buffer,
            samples_per_sec: format.samples_per_sec,
            thread: Cell::new(Some(thread)),
        }))
    }

    /// 音を止め、`time`(100ナノ秒)から鳴らせるだけの標本が溜まるまで待つ。
    ///
    /// 待つ間にも時計が進むので、鳴らす時刻は、この後に求める。
    pub(super) fn prepare(&self, time: u64) {
        self.stop();
        self.buffer
            .prepare(samples_of_time(time, self.samples_per_sec));
    }

    /// 動画の中の時刻`time`(100ナノ秒)から鳴らす。先に`prepare`を呼ぶ。
    pub(super) fn play(&self, time: u64) {
        let position = samples_of_time(time, self.samples_per_sec);
        let mut mixer = self.shared.mixer();
        // 音声の長さ以上の位置では、鳴らすものがない。
        if mixer.set_position(self.id, position).is_ok() {
            mixer.play(self.id, false, false);
        }
    }

    /// 復号に失敗していれば、その原因を1回だけ返す。
    ///
    /// 利用者の`Stream`で起きたpanicは、ここで再開する。
    pub(super) fn take_error(&self) -> Option<MovieDecodeError> {
        let (error, closed) = {
            let mut state = self.buffer.lock();
            (state.error.take(), state.closed)
        };
        // 持ち主がいる間に閉じるのは、スレッドがpanicしたときだけである。
        if closed
            && let Some(thread) = self.thread.take()
            && let Err(payload) = thread.join()
        {
            resume_unwind(payload);
        }
        error
    }

    pub(super) fn stop(&self) {
        self.shared.mixer().stop(self.id, false);
    }

    /// 音量(100分の1デシベル)を設定する。
    pub(super) fn set_volume(&self, volume: i32) {
        if let Some(sound) = self.shared.mixer().sound_mut(self.id) {
            // チャンネルを指定しなければ、失敗しない。
            let _ = sound.set_volume(None, volume);
        }
    }

    pub(super) fn set_speed(&self, speed: f64) {
        // 表せない値は、変換で最も近い値になる。
        let frequency = (f64::from(self.samples_per_sec) * speed).round() as u32;
        if let Some(sound) = self.shared.mixer().sound_mut(self.id) {
            sound.set_frequency(frequency.max(1));
        }
    }
}

impl Drop for MovieSound {
    fn drop(&mut self) {
        // 標本は、ミキサーのロックを手放してから解放する。
        let released = self.shared.mixer().release(self.id);
        drop(released);
        self.buffer.close();
        if let Some(thread) = self.thread.take() {
            // 閉じる動画の音声で起きたpanicは、伝えない。
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use dxrust_core::Mixer;
    use windows::Win32::Foundation::E_FAIL;

    use super::*;

    /// 毎秒1000標本で、値が位置に等しい、ステレオの音声(右は符号が逆)。
    struct Ramp {
        position: u64,
        total: u64,
        /// 移るときに、この数の倍数の位置まで戻る。
        key: u64,
        /// 標本がない範囲。
        gap: std::ops::Range<u64>,
        /// この範囲の標本を読むと失敗する。
        fails: std::ops::Range<u64>,
    }

    impl Ramp {
        fn new(total: u64) -> Self {
            Self {
                position: 0,
                total,
                key: 1,
                gap: 0..0,
                fails: 0..0,
            }
        }
    }

    impl Decode for Ramp {
        fn seek(&mut self, position: u64) -> Result<(), MovieDecodeError> {
            self.position = position / self.key * self.key;
            Ok(())
        }

        fn read(&mut self) -> Result<Option<Samples>, MovieDecodeError> {
            if self.gap.contains(&self.position) {
                self.position = self.gap.end;
            }
            if self.fails.contains(&self.position) {
                return Err(OsError::new("試験", E_FAIL).into());
            }
            if self.position >= self.total {
                return Ok(None);
            }
            let start = self.position;
            let limit = if start < self.gap.start {
                self.gap.start
            } else {
                self.total
            };
            self.position = (start + 64).min(limit);
            Ok(Some(Samples {
                position: start,
                data: (start..self.position)
                    .flat_map(|value| [value as f32, -(value as f32)])
                    .collect(),
            }))
        }
    }

    /// 復号するスレッドを動かしながら、`action`を行う。
    fn with_buffer(mut decoder: Ramp, action: impl FnOnce(&Buffer)) {
        struct Close<'a>(&'a Buffer);
        impl Drop for Close<'_> {
            fn drop(&mut self) {
                self.0.close();
            }
        }
        let buffer = Buffer::new(2, 1000, 50);
        thread::scope(|scope| {
            scope.spawn(|| buffer.run(&mut decoder));
            let _close = Close(&buffer);
            action(&buffer);
        });
    }

    fn read(buffer: &Buffer, position: u64, count: usize) -> Vec<f32> {
        let mut samples = vec![9.0; count * 2];
        buffer.read(position, &mut samples);
        let (left, right): (Vec<_>, Vec<_>) = samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[l, r]| (*l, *r))
            .unzip();
        assert!(left.iter().zip(&right).all(|(left, right)| *left == -right));
        left
    }

    fn ramp(range: std::ops::Range<u64>) -> Vec<f32> {
        range.map(|value| value as f32).collect()
    }

    #[test]
    fn 続けて読める() {
        with_buffer(Ramp::new(5000), |buffer| {
            for start in (0..4900).step_by(100) {
                buffer.prepare(start);
                assert_eq!(read(buffer, start, 100), ramp(start..start + 100));
            }
        });
    }

    #[test]
    fn 溜める量に上限がある() {
        with_buffer(Ramp::new(1_000_000), |buffer| {
            buffer.prepare(0);
            let state = buffer
                .changed
                .wait_while(buffer.lock(), |state| buffer.end(state) < 1000)
                .unwrap();
            drop(state);
            thread::sleep(Duration::from_millis(20));
            // 1秒分(1000)と、最後の1回に復号した分まで。
            assert!(buffer.lock().samples.len() / 2 <= 1000 + 64);
        });
    }

    #[test]
    fn 離れた位置に移れる() {
        let mut decoder = Ramp::new(50_000);
        decoder.key = 500;
        with_buffer(decoder, |buffer| {
            for start in [30_123, 7, 49_990, 0] {
                buffer.prepare(start);
                let end = (start + 100).min(50_000);
                let mut expected = ramp(start..end);
                // 音声の終わりより後は無音になる。
                expected.resize(100, 0.0);
                assert_eq!(read(buffer, start, 100), expected);
            }
        });
    }

    #[test]
    fn 音声の終わりより後の位置では待ち続けない() {
        with_buffer(Ramp::new(300), |buffer| {
            let start = std::time::Instant::now();
            buffer.prepare(250);
            buffer.prepare(100_000);
            assert!(start.elapsed() < PREPARE_TIMEOUT);
            assert_eq!(read(buffer, 100_000, 10), [0.0; 10]);
        });
    }

    #[test]
    fn 空いた時間を無音で埋める() {
        let mut decoder = Ramp::new(6000);
        // 1回に埋める上限の1秒を超える。
        decoder.gap = 100..2600;
        with_buffer(decoder, |buffer| {
            buffer.prepare(0);
            assert_eq!(read(buffer, 50, 50), ramp(50..100));
            buffer.prepare(100);
            assert_eq!(read(buffer, 100, 100), [0.0; 100]);
            buffer.prepare(2550);
            let mut expected = vec![0.0; 50];
            expected.extend(ramp(2600..2650));
            assert_eq!(read(buffer, 2550, 100), expected);
        });
    }

    #[test]
    fn 途中で復号できなくなると無音になる() {
        let mut decoder = Ramp::new(6000);
        decoder.fails = 164..5000;
        with_buffer(decoder, |buffer| {
            buffer.prepare(100);
            let mut expected = ramp(100..164);
            expected.resize(100, 0.0);
            assert_eq!(read(buffer, 100, 100), expected);
            let error = buffer.lock().error.take();
            assert_eq!(error, Some(OsError::new("試験", E_FAIL).into()));
            // 溜めた範囲から再生するときも、復号をやり直す。
            buffer.prepare(130);
            let error = buffer.lock().error.take();
            assert_eq!(error, Some(OsError::new("試験", E_FAIL).into()));
            // 終わりに達しただけなら、エラーにならない。
            buffer.prepare(5990);
            assert_eq!(buffer.lock().error, None);
        });
    }

    #[test]
    fn 最初の標本の時刻が遅ければ先頭を無音にする() {
        let mut decoder = Ramp::new(6000);
        // 誤差とみなす幅(50標本)より小さい。
        decoder.gap = 0..30;
        with_buffer(decoder, |buffer| {
            buffer.prepare(0);
            let mut expected = vec![0.0; 30];
            expected.extend(ramp(30..100));
            assert_eq!(read(buffer, 0, 100), expected);
        });
    }

    /// `range`の標本を溜めたバッファを作る。
    fn filled(range: std::ops::Range<u64>) -> Buffer {
        let buffer = Buffer::new(2, 1000, 50);
        {
            let mut state = buffer.lock();
            state.start = range.start;
            let samples = range.flat_map(|value| [value as f32, -(value as f32)]);
            state.samples = samples.collect();
        }
        buffer
    }

    #[test]
    fn まだない標本と捨てた標本は無音になる() {
        let buffer = filled(10..13);
        assert_eq!(read(&buffer, 8, 4), [0.0, 0.0, 10.0, 11.0]);
        assert_eq!(read(&buffer, 11, 3), [11.0, 12.0, 0.0]);
        assert_eq!(read(&buffer, 0, 3), [0.0; 3]);
        assert_eq!(read(&buffer, 20, 3), [0.0; 3]);
        assert_eq!(buffer.lock().read_position, 23);

        let buffer = filled(0..1000);
        assert_eq!(read(&buffer, 600, 2), [600.0, 601.0]);
        // 直前の256個は残っていて、それより前は捨てられている。
        assert_eq!(read(&buffer, 343, 3), [0.0, 344.0, 345.0]);
        assert_eq!(read(&buffer, 998, 3), [998.0, 999.0, 0.0]);
        assert_eq!(read(&buffer, 2000, 1), [0.0]);
        assert_eq!(buffer.lock().samples.len(), 0);
    }

    #[test]
    fn 遅い速度でも音が途切れない() {
        // 290では、ブロックの境目で、読み終えた標本に戻る。
        for frequency in [250, 290, 333, 500, 900, 1000] {
            let source = Source {
                buffer: Arc::new(filled(0..5000)),
                format: SoundFormat::new(1000, 2, SampleFormat::F32),
                total_samples: 5000,
            };
            let mut mixer = Mixer::new(1000);
            let id = mixer.add(source, []);
            mixer.sound_mut(id).unwrap().set_frequency(frequency);
            mixer.play(id, false, true);
            let mut output = Vec::new();
            for _ in 0..11 {
                let mut block = [[0.0; 2]; 441];
                mixer.render(&mut block);
                output.extend(block);
            }
            // 値は位置に等しいので、間を補っても、位置に比例する。
            for (i, [left, _]) in output.into_iter().enumerate() {
                let expected = i as f32 * frequency as f32 / 1000.0;
                assert!((left - expected).abs() < 0.01, "{frequency} {i}: {left}");
            }
        }
    }

    fn append(end: u64, position: u64, exact: bool) -> (Vec<f32>, bool) {
        let buffer = Buffer::new(1, 1000, 50);
        let mut state = buffer.lock();
        state.start = end;
        let data = vec![1.0, 2.0, 3.0];
        let rest = buffer.append(&mut state, Samples { position, data }, exact);
        (state.samples.iter().copied().collect(), rest.is_some())
    }

    #[test]
    fn 小さな時刻のずれは続きとみなす() {
        let whole = vec![1.0, 2.0, 3.0];
        // 誤差とみなすのは、50標本より小さいずれ。
        assert_eq!(append(100, 149, false), (whole.clone(), false));
        assert_eq!(append(100, 51, false), (whole.clone(), false));
        assert_eq!(append(100, 150, false), (vec![0.0; 50], true));
        assert_eq!(append(100, 50, false), (vec![], false));
        // 位置を変えた直後は、書かれた時刻に合わせる。
        assert_eq!(append(100, 100, true), (whole, false));
        assert_eq!(append(100, 102, true), (vec![0.0; 2], true));
        assert_eq!(append(100, 98, true), (vec![3.0], false));
        assert_eq!(append(0, u64::MAX, false), (vec![0.0; 1000], true));
    }

    #[test]
    fn 時刻を標本の位置に変換する() {
        // 1/44100秒は226.757…。
        assert_eq!(samples_of_time(226, 44100), 1);
        assert_eq!(samples_of_time(113, 44100), 0);
        assert_eq!(samples_of_time(114, 44100), 1);
        assert_eq!(samples_of_time(10_000_000, 48000), 48000);
        assert_eq!(samples_of_time(u64::MAX, u32::MAX), u64::MAX);
    }
}
