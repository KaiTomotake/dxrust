//! 標本を少しずつ用意しながら鳴らす音。
//!
//! 標本は、専用のスレッドが[`StreamBuffer::run`]で先に用意する。用意する範囲は、[`Mixer`](super::Mixer)が
//! [`SampleSource::plan`]で伝える予定から決める。ループで戻る先も予定に含まれるため、継ぎ目で途切れない。

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use super::{
    pcm::PcmSound,
    route::{PlayPlan, StreamSection},
    source::SampleSource,
};
use crate::{SoundDataError, SoundFormat};

/// まとめて用意するサンプル数。
const BLOCK_SAMPLES: u64 = 4096;

/// 先に用意しておく時間(秒)。
const AHEAD_SECONDS: u64 = 2;

/// 先に用意しておくサンプル数の上限。極端な周波数の音で、大量のメモリを使わないようにする。
const MAX_AHEAD_SAMPLES: u64 = 1 << 20;

/// [`StreamBuffer::prepare`]は、1秒のこの数分の1の標本がそろうのを待つ。
const READY_DIVISOR: u64 = 5;

/// 標本を読む処理です。用意するスレッドから呼ぶため、時間がかかってもかまいません。
pub trait SampleDecoder: Send {
    /// 音の形式を返します。途中で変えることはできません。
    fn format(&self) -> SoundFormat;

    /// 音の長さをサンプル数で返します。途中で変えることはできません。
    fn total_samples(&self) -> u64;

    /// `position`からの標本を`samples`に書き込みます。値は、-1から1までを基準とします。
    ///
    /// `samples`には、チャンネルの順に並べた標本の組が、ちょうど収まります。範囲は[`Self::total_samples`]を
    /// 超えません。失敗したときの`samples`の内容は使いません。失敗した後も、続けて呼ばれることがあります。
    ///
    /// # Errors
    ///
    /// 読めないときは、その原因。
    fn decode(&mut self, position: u64, samples: &mut [f32]) -> Result<(), SoundDataError>;
}

impl SampleDecoder for PcmSound {
    fn format(&self) -> SoundFormat {
        self.format()
    }

    fn total_samples(&self) -> u64 {
        self.total_samples()
    }

    fn decode(&mut self, position: u64, samples: &mut [f32]) -> Result<(), SoundDataError> {
        SampleSource::read(self, position, samples);
        Ok(())
    }
}

/// つなげる音を繰り返す回数です。DxLibの`AddStreamSoundMem`の`LoopNum`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamLoop {
    /// 1回再生した後に、この回数だけ繰り返してから、次の音に進みます。0なら1回だけ再生します。
    Count(u32),
    /// 止めるまで繰り返します。DxLibの`-1`に当たります。
    Infinite,
}

/// 続けて鳴らす音の並びです。
#[derive(Default)]
pub struct StreamParts {
    /// 最初に加えた音の形式。
    format: Option<SoundFormat>,
    decoders: Vec<Box<dyn SampleDecoder>>,
    /// `decoders`のそれぞれの範囲。
    sections: Vec<StreamSection>,
}

impl fmt::Debug for StreamParts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamParts")
            .field("format", &self.format)
            .field("sections", &self.sections)
            .finish_non_exhaustive()
    }
}

impl StreamParts {
    /// 空の並びを作ります。
    pub fn new() -> Self {
        Self::default()
    }

    /// 音の形式を返します。まだ音を加えていなければ`None`です。
    pub fn format(&self) -> Option<SoundFormat> {
        self.format
    }

    /// 全体の長さをサンプル数で返します。決まった回数の繰り返しは、すべて含めます。終わりのない繰り返しは、
    /// 1回分だけを含めます。
    pub fn total_samples(&self) -> u64 {
        self.sections.last().map_or(0, |section| section.end)
    }

    /// 最後に音を加えます。失敗したときは何も変えません。
    ///
    /// # Errors
    ///
    /// - 形式を扱えないときは[`SoundDataError::UnsupportedFormat`]。
    /// - 前に加えた音と形式が異なるときは[`SoundDataError::FormatMismatch`]。
    /// - 全体のバイト数を64ビットで表せないときは[`SoundDataError::TooLong`]。
    pub fn add(
        &mut self,
        decoder: impl SampleDecoder + 'static,
        loop_num: StreamLoop,
    ) -> Result<(), SoundDataError> {
        let format = decoder.format();
        format.validate()?;
        if (self.format).is_some_and(|expected| !expected.is_compatible(&format)) {
            return Err(SoundDataError::FormatMismatch);
        }
        let len = decoder.total_samples();
        let (count, infinite) = match loop_num {
            StreamLoop::Count(count) => (u64::from(count) + 1, false),
            StreamLoop::Infinite => (1, true),
        };
        let start = self.total_samples();
        let end = len
            .checked_mul(count)
            .and_then(|len| start.checked_add(len))
            .filter(|end| end.checked_mul(format.block_align() as u64).is_some())
            .ok_or(SoundDataError::TooLong)?;
        self.format.get_or_insert(format);
        // 長さが0の音は、鳴らすものがない。
        if len > 0 {
            self.decoders.push(Box::new(decoder));
            self.sections.push(StreamSection {
                start,
                end,
                len,
                infinite,
            });
        }
        Ok(())
    }

    /// `position`から、`samples`に収まる分を読む。
    fn read(
        &mut self,
        mut position: u64,
        channels: usize,
        mut samples: &mut [f32],
    ) -> Result<(), SoundDataError> {
        while !samples.is_empty() {
            let index = self
                .sections
                .partition_point(|section| section.end <= position);
            let (Some(section), Some(decoder)) =
                (self.sections.get(index), self.decoders.get_mut(index))
            else {
                samples.fill(0.0);
                break;
            };
            let count = (section.end - position).min((samples.len() / channels) as u64);
            let (now, rest) = samples.split_at_mut(count as usize * channels);
            read_repeated(
                &mut **decoder,
                (position - section.start) % section.len,
                channels,
                now,
            )?;
            position += count;
            samples = rest;
        }
        Ok(())
    }
}

/// 繰り返し続く音の、`offset`からの標本を読む。短い音を何度も読まないように、2周目からは複製する。
fn read_repeated(
    decoder: &mut dyn SampleDecoder,
    offset: u64,
    channels: usize,
    samples: &mut [f32],
) -> Result<(), SoundDataError> {
    let total = decoder.total_samples();
    let len = |count: u64, samples: &[f32]| {
        usize::try_from(count)
            .unwrap_or(usize::MAX)
            .saturating_mul(channels)
            .min(samples.len())
    };
    let first = len(total - offset, samples);
    let one_pass = len(total, samples);
    decoder.decode(offset, &mut samples[..first])?;
    if first < one_pass {
        decoder.decode(0, &mut samples[first..one_pass])?;
    }
    let mut filled = one_pass;
    while filled < samples.len() {
        let count = filled.min(samples.len() - filled);
        samples.copy_within(..count, filled);
        filled += count;
    }
    Ok(())
}

/// 読めなかった塊。
struct Failure {
    error: SoundDataError,
    /// この塊を無音にした原因として、`State::error`に伝えた。
    reported: bool,
}

/// 用意した標本と、用意するスレッドへの指示。
struct State {
    /// `BLOCK_SAMPLES`ごとに分けた標本。
    blocks: BTreeMap<u64, Result<Vec<f32>, Failure>>,
    /// ミキサーが伝えた予定。
    plan: Option<PlayPlan>,
    /// `StreamBuffer::prepare`で求められた予定。
    request: Option<PlayPlan>,
    /// 予定が変わり、用意する範囲を求め直していない。
    dirty: bool,
    /// 予定した範囲を、すべて用意した。
    filled: bool,
    /// 読めない標本を無音にして鳴らした原因。取り出すまで残す。
    error: Option<SoundDataError>,
    closed: bool,
}

impl State {
    fn is_ready(&self, blocks: &[u64]) -> bool {
        blocks.iter().all(|block| self.blocks.contains_key(block))
    }

    fn change(&mut self) {
        self.dirty = true;
        self.filled = false;
    }
}

/// 用意した標本を、用意するスレッドと、音を出力するスレッドで共有する場所です。
pub struct StreamBuffer {
    state: Mutex<State>,
    changed: Condvar,
    format: SoundFormat,
    channels: usize,
    total_samples: u64,
    sections: Arc<[StreamSection]>,
}

impl fmt::Debug for StreamBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamBuffer")
            .field("format", &self.format)
            .field("total_samples", &self.total_samples)
            .finish_non_exhaustive()
    }
}

impl StreamBuffer {
    /// `parts`を鳴らすための場所を作ります。音を加えていなければ`None`を返します。
    pub fn new(parts: &StreamParts) -> Option<Self> {
        let format = parts.format?;
        Some(Self {
            state: Mutex::new(State {
                blocks: BTreeMap::new(),
                plan: None,
                request: None,
                dirty: false,
                filled: false,
                error: None,
                closed: false,
            }),
            changed: Condvar::new(),
            format,
            channels: format.channels.into(),
            total_samples: parts.total_samples(),
            sections: parts.sections.as_slice().into(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `plan`の最初の`count`サンプルを含む塊の番号を、再生する順に加える。
    fn blocks_of(plan: &PlayPlan, count: u64, blocks: &mut Vec<u64>) {
        let mut found: BTreeSet<u64> = blocks.iter().copied().collect();
        for range in plan.ranges(count) {
            let last = (range.end - 1) / BLOCK_SAMPLES;
            blocks
                .extend((range.start / BLOCK_SAMPLES..=last).filter(|&block| found.insert(block)));
        }
    }

    /// 用意しておく塊の番号を、先に必要になる順に返す。
    fn wanted(&self, state: &State) -> Vec<u64> {
        let mut blocks = Vec::new();
        for plan in [&state.request, &state.plan].into_iter().flatten() {
            // 塊の途中から始まるので、次の塊までは必ず用意する。
            let ahead = u64::from(plan.frequency.max(self.format.samples_per_sec))
                .saturating_mul(AHEAD_SECONDS)
                .clamp(2 * BLOCK_SAMPLES, MAX_AHEAD_SAMPLES);
            Self::blocks_of(plan, ahead, &mut blocks);
        }
        // 先頭からの再生を、すぐに始められるようにする。前と重なってもよい。
        if self.total_samples > 0 {
            blocks.push(0);
        }
        blocks
    }

    /// 標本を用意し続けます。[`Self::close`]を呼ぶか、[`StreamSource`]を破棄すると戻ります。
    ///
    /// 専用のスレッドで呼びます。`parts`は、[`Self::new`]に渡したものでなければなりません。
    pub fn run(&self, mut parts: StreamParts) {
        struct Close<'a>(&'a StreamBuffer);
        impl Drop for Close<'_> {
            fn drop(&mut self) {
                self.0.close();
            }
        }
        // panicで抜けたときも、待っている側に知らせる。
        let _close = Close(self);

        let mut wanted = Vec::new();
        while let Some(block) = self.next_block(&mut wanted) {
            let start = block * BLOCK_SAMPLES;
            let count = (self.total_samples - start).min(BLOCK_SAMPLES) as usize;
            let mut samples = vec![0.0; count * self.channels];
            let result = parts.read(start, self.channels, &mut samples);
            let samples = result.map(|()| samples).map_err(|error| Failure {
                error,
                reported: false,
            });
            self.lock().blocks.insert(block, samples);
            self.changed.notify_all();
        }
    }

    /// 次に用意する塊の番号を返す。必要になるまで待ち、閉じると`None`を返す。
    fn next_block(&self, wanted: &mut Vec<u64>) -> Option<u64> {
        let mut state = self.lock();
        loop {
            if state.closed {
                return None;
            }
            if state.dirty {
                state.dirty = false;
                *wanted = self.wanted(&state);
                let kept: BTreeSet<u64> = wanted.iter().copied().collect();
                let unused: Vec<_> = state
                    .blocks
                    .extract_if(.., |block, _| !kept.contains(block))
                    .collect();
                if !unused.is_empty() {
                    // 解放する間、音を出力するスレッドを待たせない。
                    drop(state);
                    drop(unused);
                    state = self.lock();
                    continue;
                }
            }
            if let Some(&block) = wanted
                .iter()
                .find(|block| !state.blocks.contains_key(block))
            {
                return Some(block);
            }
            state.filled = true;
            self.changed.notify_all();
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// [`Self::run`]を終わらせます。用意していない標本は無音になります。
    pub fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_all();
    }

    /// 閉じているかを返します。[`Self::run`]がpanicしたときも閉じます。
    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// `plan`の再生を始められるだけの標本がそろうまで待ちます。`timeout`を過ぎたら、そろわなくても戻ります。
    ///
    /// 返した値を破棄するまで、`plan`の標本を残します。破棄する前に、ミキサーで再生の仕方を変えてください。
    /// 前に読めなかった標本は、読み直します。ミキサーのロックを持ったまま呼ばないでください。
    ///
    /// # Errors
    ///
    /// 必要な標本を読めないときは、その原因。
    pub fn prepare(
        self: &Arc<Self>,
        plan: PlayPlan,
        timeout: Duration,
    ) -> Result<PreparedStream, SoundDataError> {
        let ready = u64::from(plan.frequency.max(self.format.samples_per_sec)) / READY_DIVISOR;
        let mut needed = Vec::new();
        Self::blocks_of(&plan, ready.clamp(1, MAX_AHEAD_SAMPLES), &mut needed);

        let mut state = self.lock();
        state.blocks.retain(|_, samples| samples.is_ok());
        state.request = Some(plan);
        state.change();
        self.changed.notify_all();
        let prepared = PreparedStream(Arc::clone(self));
        let (state, _) = self
            .changed
            .wait_timeout_while(state, timeout, |state| {
                !state.closed && !state.is_ready(&needed)
            })
            .unwrap_or_else(PoisonError::into_inner);
        // 必要な塊のほかの失敗は、その部分を鳴らすまで伝えない。
        let error = needed.iter().find_map(|block| {
            let failure = state.blocks.get(block)?.as_ref().err()?;
            Some(failure.error.clone())
        });
        drop(state);
        match error {
            Some(error) => Err(error),
            None => Ok(prepared),
        }
    }

    /// 読めない標本を無音にして鳴らしたときに、その原因を1回だけ返します。
    pub fn take_error(&self) -> Option<SoundDataError> {
        self.lock().error.take()
    }

    /// 今の予定の標本がすべてそろうまで待ちます。`timeout`を過ぎると`false`を返します。
    pub fn wait_filled(&self, timeout: Duration) -> bool {
        let (_state, result) = self
            .changed
            .wait_timeout_while(self.lock(), timeout, |state| !state.closed && !state.filled)
            .unwrap_or_else(PoisonError::into_inner);
        !result.timed_out()
    }
}

/// [`StreamBuffer::prepare`]で用意した標本を残しておくための値です。
#[must_use = "再生の仕方を変えるまで残してください"]
#[derive(Debug)]
pub struct PreparedStream(Arc<StreamBuffer>);

impl PreparedStream {
    /// 前の再生で標本を読めなかった原因を捨てます。新しい再生を始めた後に呼びます。
    pub fn discard_error(&self) {
        let mut state = self.0.lock();
        state.error = None;
        // 前の再生で無音にした塊も、新しい再生で無音にしたら、もう一度伝える。
        for failure in state
            .blocks
            .values_mut()
            .filter_map(|block| block.as_mut().err())
        {
            failure.reported = false;
        }
    }
}

impl Drop for PreparedStream {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.request = None;
        state.change();
        drop(state);
        self.0.changed.notify_all();
    }
}

/// [`StreamBuffer`]の標本を、ミキサーに渡す供給元です。破棄すると、[`StreamBuffer::run`]を終わらせます。
///
/// まだ用意していない標本と、読めなかった標本は無音になります。
#[derive(Debug)]
pub struct StreamSource {
    buffer: Arc<StreamBuffer>,
    /// 直前に読んだ標本に、無音にした部分がある。
    is_incomplete: bool,
}

impl StreamSource {
    /// `buffer`の標本を渡す供給元を作ります。1つの[`StreamBuffer`]から、1つだけ作ってください。
    pub fn new(buffer: Arc<StreamBuffer>) -> Self {
        Self {
            buffer,
            is_incomplete: false,
        }
    }
}

impl Drop for StreamSource {
    fn drop(&mut self) {
        self.buffer.close();
    }
}

impl SampleSource for StreamSource {
    fn format(&self) -> SoundFormat {
        self.buffer.format
    }

    fn total_samples(&self) -> u64 {
        self.buffer.total_samples
    }

    fn read(&mut self, mut position: u64, mut samples: &mut [f32]) {
        let channels = self.buffer.channels;
        let mut state = self.buffer.lock();
        let State { blocks, error, .. } = &mut *state;
        self.is_incomplete = false;
        while !samples.is_empty() {
            let offset = (position % BLOCK_SAMPLES) as usize * channels;
            let rest = BLOCK_SAMPLES as usize * channels - offset;
            let (now, later) = samples.split_at_mut(rest.min(samples.len()));
            let silence = match blocks.get_mut(&(position / BLOCK_SAMPLES)) {
                Some(Ok(block)) => match block.get(offset..offset + now.len()) {
                    Some(block) => {
                        now.copy_from_slice(block);
                        false
                    }
                    None => true,
                },
                Some(Err(failure)) => {
                    if !failure.reported {
                        failure.reported = true;
                        error.get_or_insert_with(|| failure.error.clone());
                    }
                    true
                }
                None => true,
            };
            if silence {
                now.fill(0.0);
                self.is_incomplete = true;
            }
            position += (now.len() / channels) as u64;
            samples = later;
        }
    }

    fn is_incomplete(&self) -> bool {
        self.is_incomplete
    }

    fn sections(&self) -> Arc<[StreamSection]> {
        Arc::clone(&self.buffer.sections)
    }

    fn plan(&mut self, plan: &PlayPlan) {
        let mut state = self.buffer.lock();
        let is_same = state.plan.as_ref().is_some_and(|old| {
            old.position / BLOCK_SAMPLES == plan.position / BLOCK_SAMPLES
                && old.follows_same_path(plan)
        });
        if !is_same {
            state.plan = Some(plan.clone());
            state.change();
            drop(state);
            self.buffer.changed.notify_all();
        }
    }
}

#[cfg(test)]
mod tests;
