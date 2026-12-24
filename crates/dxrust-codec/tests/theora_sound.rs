//! 映像の時刻に合わせた、Ogg Theoraの音声の読み取りの試験。
//!
//! 期待する標本は、同じ音声だけのファイルを`VorbisReader`で読んだものと比べる。`VorbisReader`は、`vorbis.rs`で
//! 公式のライブラリと比べている。

mod common;

use std::{
    cell::Cell,
    io::{self, Cursor, Read, Seek, SeekFrom},
    rc::Rc,
};

use common::{
    ogg::{LAST, Page, shift, small_config as sound_config, small_packets},
    theora::{Config as VideoConfig, key, small_config as video_config},
};
use dxrust_codec::{
    theora::{TheoraReader, TheoraSound, TheoraTiming},
    vorbis::VorbisReader,
};
use dxrust_core::SoundDataError;

/// 1つの長いブロックで得られる標本の数。`sound_config`は毎秒8000標本。
const BLOCK: usize = 128;

type Sound<'a> = TheoraSound<Cursor<&'a [u8]>>;

/// 毎秒30フレームで、最初のフレームが、書かれた時刻で`first`番目の映像。
fn video(first: i64, count: i64) -> Vec<Page> {
    video_with(&video_config(1, 1), first, count)
}

fn video_with(config: &VideoConfig, first: i64, count: i64) -> Vec<Page> {
    let mut pages = config.pages(1, 1, &[]);
    for frame in first..first + count {
        let sequence = pages.len() as u32;
        let packet = key(config, 10);
        let granule = config.granule(frame, frame);
        pages.push(Page::new(0, granule, 1, sequence, &[&packet]));
    }
    pages
}

/// `blocks`×128サンプルの音声。1ページに、256サンプルに当たる2つのパケットが入る。
fn sound(blocks: usize) -> Vec<Page> {
    sound_config().pages(2, &small_packets(&vec![1; blocks + 1]))
}

/// 同時に流れるストリームを1つにまとめる。始まりのページを先に並べる。
fn mux(streams: &[&[Page]]) -> Vec<u8> {
    let first = streams.iter().map(|pages| pages[0].clone());
    let rest = streams.iter().flat_map(|pages| pages[1..].iter().cloned());
    Page::join(&first.chain(rest).collect::<Vec<_>>())
}

fn timing(bytes: &[u8]) -> TheoraTiming {
    TheoraReader::new(Cursor::new(bytes)).unwrap().timing()
}

fn open(bytes: &[u8]) -> Sound<'_> {
    TheoraSound::new(Cursor::new(bytes), &timing(bytes)).unwrap()
}

/// 音声だけを、書かれた時刻を使わずに読む。
fn samples(pages: &[Page]) -> Vec<f32> {
    let mut reader = VorbisReader::new(Cursor::new(Page::join(pages))).unwrap();
    let mut samples = vec![0.0; reader.total_samples() as usize];
    assert_eq!(reader.read(&mut samples), Ok(samples.len()));
    samples
}

/// 今の位置から終わりまで読み、続いた範囲ごとに、始まりの位置と標本を返す。
fn read_all<R: Read + Seek>(sound: &mut TheoraSound<R>, chunk: usize) -> Vec<(u64, Vec<f32>)> {
    let mut ranges: Vec<(u64, Vec<f32>)> = Vec::new();
    let mut buffer = vec![0.0; chunk];
    while let Some(position) = sound.position() {
        let count = sound.read(&mut buffer).unwrap();
        assert!(count > 0);
        match ranges.last_mut() {
            Some((start, samples)) if *start + samples.len() as u64 == position => {
                samples.extend(&buffer[..count]);
            }
            _ => ranges.push((position, buffer[..count].to_vec())),
        }
    }
    assert_eq!(sound.read(&mut buffer), Ok(0));
    ranges
}

fn read(bytes: &[u8]) -> Vec<(u64, Vec<f32>)> {
    read_all(&mut open(bytes), 100)
}

#[test]
fn 同時に始まる音声をそのまま読む() {
    let sound = sound(20);
    let expected = samples(&sound);
    assert_eq!(expected.len(), 20 * BLOCK);
    // 2フレームは533サンプルに当たる。最後の部分の音声は、映像より長くても残す。
    for frames in [2, 100] {
        let bytes = mux(&[&video(0, frames), &sound]);
        assert_eq!(read(&bytes), [(0, expected.clone())]);
        assert_eq!(open(&bytes).format().samples_per_sec, 8000);
    }
    // ストリームの順は問わない。
    assert_eq!(read(&mux(&[&sound, &video(0, 9)])), [(0, expected)]);
}

#[test]
fn 途中から始まる映像に合わせる() {
    let sound = sound(20);
    let expected = samples(&sound);
    // 3フレームは800サンプルに当たる。
    let bytes = mux(&[&video(3, 5), &sound]);
    assert_eq!(read(&bytes), [(0, expected[800..].to_vec())]);
    // 1フレームは266.67サンプルに当たる。
    let bytes = mux(&[&video(1, 5), &sound]);
    assert_eq!(read(&bytes), [(0, expected[267..].to_vec())]);
    // 1000×1001/30000秒は、266933.33サンプルに当たる。
    let mut config = video_config(1, 1);
    config.frame_rate = [30000, 1001];
    let mut late = sound.clone();
    shift(&mut late, 266_900);
    let bytes = mux(&[&video_with(&config, 1000, 1), &late]);
    assert_eq!(read(&bytes), [(0, expected[33..].to_vec())]);

    // 3.2.0版では、位置の情報が0から始まる。
    config = video_config(1, 1);
    config.version = [3, 2, 0];
    let bytes = mux(&[&video_with(&config, 3, 5), &sound]);
    assert_eq!(read(&bytes), [(0, expected[1067..].to_vec())]);
}

#[test]
fn 音声が映像より遅れて始まる() {
    let mut late = sound(20);
    let expected = samples(&late);
    shift(&mut late, 1000);
    let bytes = mux(&[&video(0, 5), &late]);
    assert_eq!(read(&bytes), [(1000, expected.clone())]);
    let bytes = mux(&[&video(3, 5), &late]);
    assert_eq!(read(&bytes), [(200, expected.clone())]);

    // 1ページだけのときも同じになる。最後のページの位置は、終わりを切り落とすためにも使う。
    let mut short = sound(1);
    let expected = samples(&short);
    assert_eq!(short.len(), 3);
    short[2].granule = 1000 + BLOCK as i64;
    let bytes = mux(&[&video(0, 5), &short]);
    assert_eq!(read(&bytes), [(1000, expected.clone())]);
    short[2].granule = 100;
    let bytes = mux(&[&video(0, 5), &short]);
    assert_eq!(read(&bytes), [(0, expected[..100].to_vec())]);
}

#[test]
fn 時刻0より前の音声は読まない() {
    let mut early = sound(20);
    let expected = samples(&early);
    shift(&mut early, -30);
    early.last_mut().unwrap().granule -= 7;
    let end = expected.len() - 7;
    let bytes = mux(&[&video(0, 5), &early]);
    assert_eq!(read(&bytes), [(0, expected[30..end].to_vec())]);
    let bytes = mux(&[&video(3, 5), &early]);
    assert_eq!(read(&bytes), [(0, expected[830..end].to_vec())]);
}

#[test]
fn 遅れて始まる音声の終わりを切り落とす() {
    let mut late = sound(20);
    let expected = samples(&late);
    shift(&mut late, 1000);
    late.last_mut().unwrap().granule -= 7;
    let bytes = mux(&[&video(0, 5), &late]);
    let end = expected.len() - 7;
    assert_eq!(read(&bytes), [(1000, expected[..end].to_vec())]);
}

#[test]
fn 時刻の小さな揺れでは音を途切れさせない() {
    let whole = sound(39);
    let expected = samples(&whole);
    // 5ミリ秒は、毎秒8000標本では40標本、44100標本では220.5標本に当たる。時刻が戻るときは、そのまま続ける。
    for (rate, offsets, gap) in [
        (8000, [0, 8, -8, 40], None),
        (8000, [0, 20, 40, 41], Some(41)),
        (8000, [0, -500, -500, -500], None),
        (44100, [0, 100, -100, 220], None),
        (44100, [0, 100, 200, 221], Some(221)),
    ] {
        let mut config = sound_config();
        config.rate = rate;
        let mut pages = whole.clone();
        pages[0] = config.pages(2, &small_packets(&[1])).remove(0);
        // 最初のページの位置は、音声の始まりを決めるので変えない。最後のページは、終わりも決めるので変えない。
        for (page, offset) in pages[3..].iter_mut().zip(offsets) {
            page.granule += offset;
        }
        let bytes = mux(&[&video(0, 5), &pages]);
        let ranges = read(&bytes);
        let Some(gap) = gap else {
            assert_eq!(ranges, [(0, expected.clone())]);
            continue;
        };
        // 6番のページの前に、128 + 3 × 256サンプルがある。
        let start = 128 + 3 * 256;
        assert_eq!(
            ranges,
            [
                (0, expected[..start].to_vec()),
                (start as u64 + gap, expected[start..].to_vec())
            ]
        );
    }
}

#[test]
fn 左右の異なるステレオの音声を読む() {
    let mut sound = Page::parse_all(include_bytes!("data/vorbis/stereo.ogg"));
    for page in &mut sound {
        page.serial = 2;
    }
    let mut reader = VorbisReader::new(Cursor::new(Page::join(&sound))).unwrap();
    assert_eq!(reader.format().channels, 2);
    let mut expected = vec![0.0; reader.total_samples() as usize * 2];
    reader.read(&mut expected).unwrap();
    let (pairs, _) = expected.as_chunks::<2>();
    assert!(pairs.iter().any(|[left, right]| left != right));

    // 1フレームは1470サンプルに当たる。
    let bytes = mux(&[&video(1, 5), &sound]);
    let mut sound = open(&bytes);
    let mut actual = Vec::new();
    let mut buffer = [0.0; 1000];
    while let Some(position) = sound.position() {
        assert_eq!(position as usize, actual.len() / 2);
        let count = sound.read(&mut buffer).unwrap();
        assert!(count > 0);
        actual.extend_from_slice(&buffer[..count * 2]);
    }
    assert!(actual == expected[1470 * 2..]);
}

#[test]
fn 失われたページの後の音声も時刻がずれない() {
    let whole = sound(39);
    let expected = samples(&whole);
    // 始まりが30サンプル切り落とされるファイルでも同じになる。
    for offset in [0, -30] {
        let mut pages = whole.clone();
        shift(&mut pages, offset);
        // 音声のページは2番から始まり、最初のページでは128、ほかでは256サンプルが得られる。
        for number in [15, 14, 6] {
            pages.remove(number);
        }
        let ranges = read(&mux(&[&video(0, 5), &pages]));
        let skip = (-offset) as usize;
        // ページの前後のブロックは、失われた隣と重ねられないので、1つ目のブロックの値が変わる。
        let position = |page: usize| (page - 2) * 2 * BLOCK - BLOCK - skip;
        let starts: Vec<_> = ranges.iter().map(|(start, _)| *start as usize).collect();
        assert_eq!(starts, [0, position(7), position(16)], "{offset}");
        let ends = [position(6), position(14), expected.len() - skip];
        for ((start, samples), end) in ranges.iter().zip(ends) {
            let start = *start as usize;
            assert_eq!(start + samples.len(), end);
            let changed = if start == 0 { 0 } else { BLOCK };
            assert_eq!(
                samples[changed..],
                expected[start + skip + changed..end + skip],
                "{offset} {start}"
            );
        }
    }
}

#[test]
fn つながれた部分ごとに映像に合わせる() {
    let long = sound(10);
    let short = sound(2);
    let (long_samples, short_samples) = (samples(&long), samples(&short));
    let mut late = short.clone();
    shift(&mut late, 100);
    let bytes = [
        // 3フレームは800サンプルに当たる。音声は1280サンプルあり、残りは次の映像と重なる。
        mux(&[&video(0, 3), &long]),
        // 音声は256サンプルで終わる。フレームの番号は3から8。
        mux(&[&video(0, 6), &short]),
        // 音声のない部分。番号は9から11。
        mux(&[&video(0, 3)]),
        // 映像のない部分と、フレームのない部分。
        mux(&[&long]),
        mux(&[&video(0, 0), &long]),
        // 番号は12と13。音声は、映像の1フレーム後に始まる267サンプル目から使う。
        mux(&[&video(1, 2), &long]),
        // 番号は14。最後の部分は、終わりまで読む。
        mux(&[&video(0, 1), &late]),
    ]
    .concat();
    let at = |frame: u64| (frame * 8000 + 15) / 30;
    let expected = [
        (0, [&long_samples[..800], &short_samples].concat()),
        (
            at(12),
            long_samples[267..][..(at(14) - at(12)) as usize].to_vec(),
        ),
        (at(14) + 100, short_samples),
    ];
    let actual = read(&bytes);
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(&expected) {
        assert_eq!(actual.0, expected.0);
        assert!(actual.1 == expected.1, "{}", actual.0);
    }

    // どの位置に移っても、続けて読んだときと同じになる。
    let mut sound = open(&bytes);
    for position in (0..at(14) + 500).rev().step_by(37) {
        sound.seek(position);
        let rest: Vec<_> = expected
            .iter()
            .filter_map(|(start, samples)| {
                let passed = position.saturating_sub(*start) as usize;
                let rest = samples.get(passed..).filter(|rest| !rest.is_empty())?;
                Some((start + passed as u64, rest.to_vec()))
            })
            .collect();
        assert!(read_all(&mut sound, 64) == rest, "{position}");
    }
}

#[test]
fn 範囲の端に移る() {
    let mut late = sound(2);
    let expected = samples(&late);
    shift(&mut late, 1000);
    let bytes = mux(&[&video(0, 5), &late]);
    let mut sound = open(&bytes);
    let end = 1000 + expected.len() as u64;
    for (position, start) in [
        (0, Some(1000)),
        (999, Some(1000)),
        (1000, Some(1000)),
        (1001, Some(1001)),
        (end - 1, Some(end - 1)),
        (end, None),
        (u64::MAX, None),
    ] {
        sound.seek(position);
        assert_eq!(sound.position(), start, "{position}");
        let mut buffer = [0.0];
        let count = usize::from(start.is_some());
        assert_eq!(sound.read(&mut buffer), Ok(count));
        if let Some(start) = start {
            assert_eq!(buffer[0], expected[start as usize - 1000]);
        }
    }
    // 空の配列では進まない。
    sound.seek(0);
    assert_eq!(sound.read(&mut []), Ok(0));
    assert_eq!(sound.position(), Some(1000));
}

#[test]
fn 音声がなければエラーを返す() {
    let bytes = mux(&[&video(0, 3)]);
    let result = TheoraSound::new(Cursor::new(&bytes), &timing(&bytes));
    assert_eq!(result.err(), Some(SoundDataError::UnknownFileFormat));
}

#[test]
fn 映像と重ならない音声は読まない() {
    // 映像は1000フレーム目(33秒)から始まり、音声は0.3秒しかない。
    for bytes in [
        mux(&[&video(1000, 3), &sound(20)]),
        mux(&[&video(0, 0), &sound(20)]),
        mux(&[&video(0, 3), &sound(0)]),
    ] {
        let mut sound = open(&bytes);
        assert_eq!(sound.position(), None);
        assert_eq!(read_all(&mut sound, 10), []);
        sound.seek(5);
        assert_eq!(sound.position(), None);
    }
}

#[test]
fn 極端な時刻でも異常終了しない() {
    let mut config = video_config(1, 1);
    let mut far = sound(4);
    let last = far.last_mut().unwrap();
    last.granule = i64::MAX;
    last.flags |= LAST;
    for frame_rate in [[1, u32::MAX], [u32::MAX, 1], [30, 1]] {
        config.frame_rate = frame_rate;
        config.granule_shift = 0;
        let mut pages = config.pages(1, 1, &[]);
        for (granule, sequence) in [(0, 2), (i64::MAX / 2, 3)] {
            pages.push(Page::new(0, granule, 1, sequence, &[&key(&config, 1)]));
        }
        let part = mux(&[&pages, &far]);
        let bytes = [part.clone(), part.clone(), part].concat();
        let mut sound = open(&bytes);
        let mut previous = 0;
        while let Some(position) = sound.position() {
            assert!(position >= previous);
            previous = position + sound.read(&mut [0.0; 1000]).unwrap() as u64;
        }
        for position in [0, 1 << 40, i64::MAX as u64, u64::MAX] {
            sound.seek(position);
            assert!(sound.position().is_none_or(|start| start >= position));
        }
    }
}

/// `fails`の間、読み取りに失敗するファイル。
struct Failing<'a> {
    inner: Cursor<&'a [u8]>,
    fails: Rc<Cell<bool>>,
}

impl Read for Failing<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.fails.get() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.inner.read(buffer)
    }
}

impl Seek for Failing<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.inner.seek(position)
    }
}

#[test]
fn 読み取りに失敗した後も読み直せる() {
    let mut late = sound(20);
    let expected = samples(&late);
    shift(&mut late, 1000);
    let bytes = mux(&[&video(0, 5), &late]);
    let fails = Rc::new(Cell::new(false));
    let source = Failing {
        inner: Cursor::new(&bytes),
        fails: Rc::clone(&fails),
    };
    let mut sound = TheoraSound::new(source, &timing(&bytes)).unwrap();
    fails.set(true);
    sound.seek(1500);
    let mut buffer = [0.0; 10];
    for _ in 0..2 {
        let result = sound.read(&mut buffer);
        assert!(
            matches!(result, Err(SoundDataError::Read { .. })),
            "{result:?}"
        );
        assert_eq!(sound.position(), Some(1500));
    }
    fails.set(false);
    assert_eq!(read_all(&mut sound, 10), [(1500, expected[500..].to_vec())]);
}

#[test]
fn 別のスレッドに渡せる() {
    fn assert_send<T: Send>() {}
    assert_send::<TheoraSound<Cursor<Vec<u8>>>>();
    assert_send::<TheoraTiming>();
}
