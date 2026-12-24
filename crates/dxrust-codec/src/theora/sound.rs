//! 映像の時刻に合わせた、音声の読み取り。

use std::io::{Read, Seek};

use dxrust_core::{SoundDataError, SoundFormat};

use crate::vorbis::{Span, VorbisReader};

/// Ogg Theoraの映像の時刻です。[`TheoraReader::timing`](super::TheoraReader::timing)で得て、
/// [`TheoraSound::new`]に渡します。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TheoraTiming {
    /// 1秒当たりのフレームの数の、分子と分母。
    pub(super) frame_rate: [u32; 2],
    /// フレームのある部分だけを、`start`の順に並べたもの。
    pub(super) links: Vec<TimingLink>,
}

/// つながれた部分の1つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TimingLink {
    /// つながれた部分の番号。
    pub section: u64,
    /// 最初のフレームの、つないだ動画の中での番号。
    pub start: u64,
    /// 最初のフレームの、ファイルに書かれた時刻。単位はフレームの数。
    pub first_time: u64,
}

impl TheoraTiming {
    /// `frames`個のフレームの時間に最も近い、標本の数。
    fn samples_of(&self, frames: u64, samples_per_sec: u32) -> u64 {
        let [numerator, denominator] = self.frame_rate.map(u128::from);
        // 積は(2^64 - 1)×(2^32 - 1)^2以下なので、あふれない。
        let scale = denominator * u128::from(samples_per_sec);
        let samples = (u128::from(frames) * scale + numerator / 2) / numerator;
        u64::try_from(samples).unwrap_or(u64::MAX)
    }
}

/// Ogg Theoraの動画の音声(Ogg Vorbis)を、映像の時刻に合わせて読みます。
///
/// 位置は、動画の最初のフレームの時刻を0とする標本の数で表します。ファイルに書かれた時刻から求めるため、音声が映像より
/// 遅れて始まるときや、途中のデータが失われたときは、標本のない範囲があります。途中の時刻のずれが5ミリ秒以下なら、
/// 続いた音とみなします。動画の最初のフレームより前の音声は
/// 読みません。
///
/// 複数のストリームをつないだファイルでは、部分ごとに音声を映像に合わせます。次の部分の映像が始まると、前の部分の
/// 残りの音声は読みません。
///
/// ```no_run
/// use std::{fs::File, io::BufReader};
///
/// use dxrust_codec::theora::{TheoraReader, TheoraSound};
///
/// let open = || File::open("movie.ogv").map(BufReader::new);
/// let video = TheoraReader::new(open()?)?;
/// let mut sound = TheoraSound::new(open()?, &video.timing())?;
/// let mut samples = vec![0.0; 1024 * usize::from(sound.format().channels)];
/// while let Some(position) = sound.position() {
///     let count = sound.read(&mut samples)?;
///     println!("{position}から{count}サンプル");
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct TheoraSound<R> {
    reader: VorbisReader<R>,
    /// 空ではない範囲を、時刻の順に並べたもの。重ならない。
    segments: Vec<Segment>,
    /// `reader`が今読んでいる範囲の番号。すべて読み終えていれば、範囲の数。
    current: usize,
}

/// 動画の`time`から続く、`VorbisReader`の`start`から`end`までの標本。
#[derive(Debug, PartialEq, Eq)]
struct Segment {
    time: u64,
    start: u64,
    end: u64,
}

impl Segment {
    fn end_time(&self) -> u64 {
        self.time + (self.end - self.start)
    }
}

/// 書かれた時刻の続く範囲を、映像の時刻に置き換える。
fn segments(
    spans: impl Iterator<Item = Span>,
    timing: &TheoraTiming,
    samples_per_sec: u32,
) -> Vec<Segment> {
    let samples_of = |frames| timing.samples_of(frames, samples_per_sec);
    spans
        .filter_map(|span| {
            let number = (timing.links)
                .binary_search_by_key(&span.section, |link| link.section)
                .ok()?;
            let link = &timing.links[number];
            let window_start = samples_of(link.start);
            // 最後の部分の音声は、映像より長くても残す。上限は、時刻の計算があふれないように決めた。
            let window_end = (timing.links.get(number + 1))
                .map_or(i64::MAX as u64, |next| samples_of(next.start));
            let time = i128::from(span.time) - i128::from(samples_of(link.first_time))
                + i128::from(window_start);
            let len = span.end - span.start;
            // 範囲の中の標本のうち、映像の時刻に収まるもの。
            let inside = |limit: u64| (i128::from(limit) - time).clamp(0, len.into()) as u64;
            let (first, last) = (inside(window_start), inside(window_end));
            (first < last).then(|| Segment {
                time: (time + i128::from(first)) as u64,
                start: span.start + first,
                end: span.start + last,
            })
        })
        .collect()
}

impl<R: Read + Seek> TheoraSound<R> {
    /// `source`の音声を、先頭から読めるようにします。
    ///
    /// `timing`は、同じファイルの[`TheoraReader`](super::TheoraReader)から得たものを渡します。
    ///
    /// # Errors
    ///
    /// [`VorbisReader::new`]と同じです。音声がないときは[`SoundDataError::UnknownFileFormat`]です。
    pub fn new(source: R, timing: &TheoraTiming) -> Result<Self, SoundDataError> {
        let reader = VorbisReader::new(source)?;
        let segments = segments(reader.spans(), timing, reader.format().samples_per_sec);
        let mut sound = Self {
            reader,
            segments,
            current: 0,
        };
        sound.seek(0);
        Ok(sound)
    }

    /// [`Self::read`]で読む標本の形式を返します。[`VorbisReader::format`]と同じです。
    pub fn format(&self) -> SoundFormat {
        self.reader.format()
    }

    /// 次に読む標本の位置を返します。標本が残っていなければ`None`を返します。
    pub fn position(&self) -> Option<u64> {
        let segment = self.segments.get(self.current)?;
        Some(segment.time + (self.reader.position() - segment.start))
    }

    /// `position`以降の、最初の標本に移ります。
    ///
    /// `position`に標本がなければ、その後の最初の標本に移ります。後にも標本がなければ、[`Self::position`]は
    /// `None`になります。
    pub fn seek(&mut self, position: u64) {
        self.current = (self.segments).partition_point(|segment| segment.end_time() <= position);
        if let Some(segment) = self.segments.get(self.current) {
            let passed = position.saturating_sub(segment.time);
            self.reader.move_to(segment.start + passed);
        }
    }

    /// [`Self::position`]からの続いた標本を読み、読んだサンプル数を返します。
    ///
    /// 標本のない範囲の手前では、`samples`に入る数より少なくなります。標本が残っていなければ0を返します。
    /// ほかは[`VorbisReader::read`]と同じです。
    ///
    /// # Errors
    ///
    /// [`VorbisReader::read`]と同じです。
    pub fn read(&mut self, samples: &mut [f32]) -> Result<usize, SoundDataError> {
        let Some(segment) = self.segments.get(self.current) else {
            return Ok(0);
        };
        let rest = usize::try_from(segment.end - self.reader.position()).unwrap_or(usize::MAX);
        let limit = rest.saturating_mul(self.format().channels.into());
        let len = samples.len().min(limit);
        let count = self.reader.read(&mut samples[..len])?;
        if self.reader.position() >= segment.end {
            self.current += 1;
            if let Some(next) = self.segments.get(self.current) {
                self.reader.move_to(next.start);
            }
        }
        Ok(count)
    }
}
