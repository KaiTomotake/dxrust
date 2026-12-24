use std::{
    ops::Range,
    sync::atomic::{AtomicU64, Ordering},
    thread,
};

use super::*;
use crate::{LoopArea, Mixer, PlanChange, SampleFormat, SoundId, WavReader, sound::route::Route};

const TIMEOUT: Duration = Duration::from_secs(30);

/// 出力の周波数。音も同じにして、標本がそのまま出るようにする。
const RATE: u32 = 8000;

/// 標本の値が`base` + 位置 + チャンネルの番号 / 4になる音。
struct Ramp {
    base: u64,
    total: u64,
    channels: u16,
    log: Arc<Log>,
}

#[derive(Default)]
struct Log {
    /// 読んだ位置と、サンプル数。
    reads: Mutex<Vec<(u64, u64)>>,
    /// この範囲を読むと失敗する。
    fails: Mutex<Range<u64>>,
    /// この位置以降を読むとpanicする。0ならpanicしない。
    panics: AtomicU64,
    /// この位置以降を読むと、0に戻るまで待つ。0なら待たない。
    blocked: AtomicU64,
}

impl Ramp {
    fn new(base: u64, total: u64) -> Self {
        Self {
            base,
            total,
            channels: 1,
            log: Arc::default(),
        }
    }
}

fn value(position: u64, channel: usize) -> f32 {
    position as f32 + channel as f32 / 4.0
}

impl SampleDecoder for Ramp {
    fn format(&self) -> SoundFormat {
        SoundFormat::new(RATE, self.channels, SampleFormat::F32)
    }

    fn total_samples(&self) -> u64 {
        self.total
    }

    fn decode(&mut self, position: u64, samples: &mut [f32]) -> Result<(), SoundDataError> {
        let channels = usize::from(self.channels);
        assert_eq!(samples.len() % channels, 0);
        let count = (samples.len() / channels) as u64;
        let end = position + count;
        assert!(count > 0 && end <= self.total, "{position}..{end}");
        self.log.reads.lock().unwrap().push((position, count));
        let blocked = || self.log.blocked.load(Ordering::Acquire);
        while (1..end).contains(&blocked()) {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(
            !(1..end).contains(&self.log.panics.load(Ordering::Acquire)),
            "試験のためのpanic"
        );
        for (index, sample) in samples.iter_mut().enumerate() {
            let position = self.base + position + (index / channels) as u64;
            *sample = value(position, index % channels);
        }
        let fails = self.log.fails.lock().unwrap().clone();
        if position < fails.end && fails.start < end {
            return Err(SoundDataError::OutOfMemory);
        }
        Ok(())
    }
}

/// 用意するスレッドを動かしながら、`action`を行う。
fn with_stream(parts: StreamParts, action: impl FnOnce(&mut Mixer, SoundId, &Arc<StreamBuffer>)) {
    let buffer = Arc::new(StreamBuffer::new(&parts).unwrap());
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add(StreamSource::new(Arc::clone(&buffer)), []);
    thread::scope(|scope| {
        let thread = scope.spawn(|| buffer.run(parts));
        // `mixer`を先に破棄しないと、スレッドが終わらない。
        let mut mixer = mixer;
        action(&mut mixer, id, &buffer);
        drop(mixer);
        thread.join().unwrap();
    });
}

fn parts(sounds: impl IntoIterator<Item = (Ramp, StreamLoop)>) -> StreamParts {
    let mut parts = StreamParts::new();
    for (sound, loop_num) in sounds {
        parts.add(sound, loop_num).unwrap();
    }
    parts
}

const ONCE: StreamLoop = StreamLoop::Count(0);

/// 続きの`count`サンプルを混ぜる。そのたびに、標本がそろうのを待つ。
fn render(mixer: &mut Mixer, buffer: &StreamBuffer, count: usize) -> Vec<f32> {
    let mut output = vec![[0.0; 2]; count];
    for block in output.chunks_mut(441) {
        assert!(buffer.wait_filled(TIMEOUT));
        mixer.render(block);
    }
    assert!(output.iter().all(|[left, right]| left == right));
    output.into_iter().map(|[left, _]| left).collect()
}

fn play(mixer: &mut Mixer, id: SoundId, looping: bool, top_position: bool) {
    mixer.play(id, looping, top_position);
}

fn ramp(positions: impl IntoIterator<Item = u64>) -> Vec<f32> {
    let positions = positions.into_iter();
    positions.map(|position| value(position, 0)).collect()
}

fn joined(ranges: impl IntoIterator<Item = Range<u64>>) -> Vec<f32> {
    ramp(ranges.into_iter().flatten())
}

#[track_caller]
fn assert_samples(actual: &[f32], expected: &[f32]) {
    assert_eq!(actual.len(), expected.len());
    let wrong = actual.iter().zip(expected).position(|(a, b)| a != b);
    if let Some(at) = wrong {
        panic!("{at}: {}、期待値は{}", actual[at], expected[at]);
    }
}

#[test]
fn 塊の境目でも続けて再生する() {
    // 長さが塊の倍数のときと、その前後。
    for total in [
        1,
        BLOCK_SAMPLES - 1,
        BLOCK_SAMPLES,
        BLOCK_SAMPLES + 1,
        10 * BLOCK_SAMPLES + 5,
    ] {
        with_stream(parts([(Ramp::new(1, total), ONCE)]), |mixer, id, buffer| {
            assert_eq!(mixer.sound(id).unwrap().total_samples(), total);
            assert!(buffer.wait_filled(TIMEOUT));
            let last = (total - 1) / BLOCK_SAMPLES;
            if let Some(samples) = buffer.lock().blocks.get(&last) {
                // 最後の塊は、残りの分だけにする。
                let samples = samples.as_ref().ok().unwrap();
                assert_eq!(samples.len() as u64, total - last * BLOCK_SAMPLES);
            } else {
                // 長い音の終わりは、まだ用意しない。
                assert!(last > 3);
            }
            play(mixer, id, false, true);
            let mut expected = ramp(1..total + 1);
            expected.extend([0.0; 10]);
            assert_samples(&render(mixer, buffer, total as usize + 10), &expected);
            assert!(!mixer.is_audible(id, u64::MAX));
        });
    }
}

#[test]
fn 全体を繰り返しても途切れない() {
    let total = 5 * BLOCK_SAMPLES + 123;
    with_stream(parts([(Ramp::new(0, total), ONCE)]), |mixer, id, buffer| {
        play(mixer, id, true, true);
        let actual = render(mixer, buffer, 2 * total as usize + 1000);
        assert_samples(&actual, &joined([0..total, 0..total, 0..1000]));
        // 周回の途中で止めるように求めると、その周回の終わりまで鳴る。
        mixer.stop(id, true);
        let mut expected = ramp(1000..total);
        expected.extend([0.0; 5]);
        let actual = render(mixer, buffer, expected.len());
        assert_samples(&actual, &expected);
    });
}

#[test]
fn ループ範囲の継ぎ目で途切れない() {
    let total = 20 * BLOCK_SAMPLES;
    // 塊の境目と重なる範囲、重ならない範囲、1つの塊に収まる範囲、短い範囲。
    for (start, end) in [
        (2 * BLOCK_SAMPLES, 9 * BLOCK_SAMPLES),
        (50, 7 * BLOCK_SAMPLES + 77),
        (5000, 5001 + 300),
        (3, 4),
    ] {
        with_stream(parts([(Ramp::new(0, total), ONCE)]), |mixer, id, buffer| {
            mixer.set_loop_area(id, (start..end).into()).unwrap();
            play(mixer, id, false, true);
            let count = 3 * end as usize;
            let expected: Vec<_> = (0..end)
                .chain((start..end).cycle())
                .take(count)
                .map(|position| value(position, 0))
                .collect();
            assert_samples(&render(mixer, buffer, count), &expected);
        });
    }
}

#[test]
fn 音をつないで回数だけ繰り返す() {
    let block = BLOCK_SAMPLES;
    let sounds = parts([
        (Ramp::new(0, block + 10), ONCE),
        (Ramp::new(100_000, 7), StreamLoop::Count(2)),
        (Ramp::new(200_000, 0), StreamLoop::Infinite),
        (Ramp::new(300_000, 2 * block), StreamLoop::Count(1)),
        (Ramp::new(400_000, 3), ONCE),
    ]);
    let once = [
        0..block + 10,
        100_000..100_007,
        100_000..100_007,
        100_000..100_007,
        300_000..300_000 + 2 * block,
        300_000..300_000 + 2 * block,
        400_000..400_003,
    ];
    let expected = joined(once.clone());
    assert_eq!(sounds.total_samples(), expected.len() as u64);
    with_stream(sounds, |mixer, id, buffer| {
        play(mixer, id, false, true);
        let mut actual = render(mixer, buffer, expected.len() + 1);
        assert_eq!(actual.pop(), Some(0.0));
        assert_samples(&actual, &expected);
        // 位置は、繰り返しも含めて数える。
        let position = block + 10 + 7 + 2;
        mixer.set_position(id, position).unwrap();
        play(mixer, id, true, false);
        let actual = render(mixer, buffer, 2 * expected.len());
        let tail = expected[position as usize..]
            .iter()
            .chain(&expected)
            .chain(&expected);
        let tail: Vec<_> = tail.copied().take(actual.len()).collect();
        assert_samples(&actual, &tail);
    });
}

/// 前奏、終わりのないループ部、2回鳴らす音、終奏。
fn song() -> StreamParts {
    parts([
        (Ramp::new(0, 100), ONCE),
        (Ramp::new(10_000, 5000), StreamLoop::Infinite),
        (Ramp::new(20_000, 6000), StreamLoop::Count(1)),
        (Ramp::new(30_000, 50), ONCE),
    ])
}

#[test]
fn 終わりのない繰り返しを抜けて次の音に進む() {
    with_stream(song(), |mixer, id, buffer| {
        // 再生の方法によらず、ループ部を繰り返す。
        for looping in [false, true] {
            play(mixer, id, looping, true);
            let expected = joined([0..100, 10_000..15_000, 10_000..15_000, 10_000..14_990]);
            assert_samples(&render(mixer, buffer, expected.len()), &expected);
            // 終わりのすぐ手前で求めても、続きをそろえてから変えれば途切れない。
            let plan = mixer.plan(id, PlanChange::StopAtLoopEnd).unwrap().unwrap();
            let prepared = buffer.prepare(plan, TIMEOUT).unwrap();
            mixer.stop(id, true);
            drop(prepared);
            // 残りの回数を飛ばす。
            let mut expected = joined([14_990..15_000, 20_000..26_000, 30_000..30_050]);
            expected.extend([0.0; 3]);
            assert_samples(&render(mixer, buffer, expected.len()), &expected);
            assert!(!mixer.is_audible(id, u64::MAX));
        }
    });
}

#[test]
fn ループ部より後の位置から再生する() {
    with_stream(song(), |mixer, id, buffer| {
        mixer.set_position(id, 100 + 5000 + 5990).unwrap();
        play(mixer, id, true, false);
        let mut expected = joined([25_990..26_000, 20_000..26_000, 30_000..30_050]);
        // ループ部を抜けた後は、全体を繰り返さない。
        expected.extend([0.0; 3]);
        assert_samples(&render(mixer, buffer, expected.len()), &expected);
    });
}

#[test]
fn 位置を変えると標本を用意し直す() {
    let total = 100 * BLOCK_SAMPLES;
    with_stream(parts([(Ramp::new(0, total), ONCE)]), |mixer, id, buffer| {
        play(mixer, id, false, true);
        render(mixer, buffer, 10);
        for position in [70 * BLOCK_SAMPLES - 5, 3, total - 1, 30_000] {
            let plan = mixer.plan(id, PlanChange::Position(position));
            let _prepared = buffer.prepare(plan.unwrap().unwrap(), TIMEOUT).unwrap();
            mixer.set_position(id, position).unwrap();
            // ほかの標本がそろうのを待たなくても、0.2秒は鳴る。
            let count = (total - position).min(u64::from(RATE) / 5);
            let mut output = vec![[0.0; 2]; count as usize];
            mixer.render(&mut output);
            let output: Vec<_> = output.into_iter().map(|[left, _]| left).collect();
            assert_samples(&output, &ramp(position..position + count));
            play(mixer, id, false, false);
        }
        let error = mixer.plan(id, PlanChange::Position(total)).unwrap_err();
        assert_eq!(
            error,
            SoundDataError::PositionOutOfRange {
                position: total,
                total
            }
        );
    });
}

#[test]
fn 止めた位置と先頭のどちらからもすぐに再生できる() {
    let total = 100 * BLOCK_SAMPLES;
    let blocked = Ramp::new(0, total);
    let log = Arc::clone(&blocked.log);
    with_stream(parts([(blocked, ONCE)]), |mixer, id, buffer| {
        play(mixer, id, false, true);
        render(mixer, buffer, 50_000);
        mixer.stop(id, false);
        assert!(buffer.wait_filled(TIMEOUT));
        let reads = log.reads.lock().unwrap().len();
        let mut output = [[0.0; 2]; 100];
        play(mixer, id, false, false);
        mixer.render(&mut output);
        assert_eq!(output[99], [value(50_099, 0); 2]);
        play(mixer, id, false, true);
        mixer.render(&mut output);
        assert_eq!(output[99], [value(99, 0); 2]);
        // 先頭の塊は、用意し直していない。
        assert!(!log.reads.lock().unwrap()[reads..].contains(&(0, BLOCK_SAMPLES)));
    });
}

#[test]
fn 用意する量に上限がある() {
    let total = 1000 * BLOCK_SAMPLES;
    let sound = Ramp::new(0, total);
    let log = Arc::clone(&sound.log);
    with_stream(parts([(sound, ONCE)]), |mixer, id, buffer| {
        let last = |buffer: &StreamBuffer| {
            assert!(buffer.wait_filled(TIMEOUT));
            let state = buffer.lock();
            let blocks: Vec<_> = state.blocks.keys().copied().collect();
            blocks
        };
        // 2秒分の16000サンプルは、4つ目の塊で終わる。
        assert_eq!(last(buffer), [0, 1, 2, 3]);
        play(mixer, id, false, true);
        render(mixer, buffer, 5 * BLOCK_SAMPLES as usize);
        // 使い終えたものは捨てるが、先頭は残す。
        assert_eq!(last(buffer), [0, 5, 6, 7, 8]);
        // 速く再生するときは、その分だけ増やす。
        mixer.sound_mut(id).unwrap().set_frequency(4 * RATE);
        mixer.render(&mut [[0.0; 2]; 1]);
        assert_eq!(last(buffer), [vec![0], (5..=20).collect()].concat());
        // 極端な周波数でも、上限を超えない。
        mixer.sound_mut(id).unwrap().set_frequency(u32::MAX);
        mixer.set_position(id, 0).unwrap();
        assert_eq!(last(buffer).len() as u64, MAX_AHEAD_SAMPLES / BLOCK_SAMPLES);
        // どの塊も、必要になったときに1度だけ読む。
        mixer.sound_mut(id).unwrap().set_frequency(1);
        mixer.set_position(id, BLOCK_SAMPLES - 1).unwrap();
        assert_eq!(last(buffer)[..2], [0, 1]);
    });
    let reads = log.reads.lock().unwrap();
    let count = |block: u64| {
        let start = block * BLOCK_SAMPLES;
        reads
            .iter()
            .filter(|(position, _)| *position == start)
            .count()
    };
    // 1番の塊は、捨てた後にもう1度必要になる。
    assert_eq!([count(0), count(1), count(5), count(6)], [1, 2, 1, 1]);
}

#[test]
fn 遅い周波数の音も次の塊まで用意する() {
    let mut sound = StreamParts::new();
    // 1秒に1サンプルしか進まない音でも、塊の途中から始まる。
    let bytes = vec![7; 3 * BLOCK_SAMPLES as usize];
    let format = SoundFormat::new(1, 1, SampleFormat::U8);
    sound
        .add(PcmSound::new(format, bytes).unwrap(), ONCE)
        .unwrap();
    with_stream(sound, |_, _, buffer| {
        assert!(buffer.wait_filled(TIMEOUT));
        assert!(buffer.lock().blocks.keys().eq(&[0, 1]));
    });
}

#[test]
fn 間に合わない標本は無音にして先へ進む() {
    let sound = Ramp::new(1, 10 * BLOCK_SAMPLES);
    let log = Arc::clone(&sound.log);
    log.blocked.store(BLOCK_SAMPLES + 1, Ordering::Release);
    with_stream(parts([(sound, ONCE)]), |mixer, id, buffer| {
        // 先頭の塊だけがそろう。
        let plan = mixer.plan(
            id,
            PlanChange::Play {
                looping: false,
                top_position: true,
            },
        );
        let start = std::time::Instant::now();
        let prepared = buffer
            .prepare(plan.unwrap().unwrap(), Duration::from_millis(50))
            .unwrap();
        assert!(start.elapsed() < Duration::from_secs(10));
        play(mixer, id, false, true);
        drop(prepared);
        let (state, result) = buffer
            .changed
            .wait_timeout_while(buffer.lock(), TIMEOUT, |state| {
                !state.blocks.contains_key(&0)
            })
            .unwrap();
        drop(state);
        assert!(!result.timed_out());
        let mut output = vec![[9.0; 2]; BLOCK_SAMPLES as usize + 300];
        mixer.render(&mut output);
        let output: Vec<_> = output.into_iter().map(|[left, _]| left).collect();
        let mut expected = ramp(1..BLOCK_SAMPLES + 1);
        expected.extend([0.0; 300]);
        assert_samples(&output, &expected);
        // そろった後は、進んだ位置から鳴る。
        log.blocked.store(0, Ordering::Release);
        let output = render(mixer, buffer, 1000);
        let start = BLOCK_SAMPLES + 300 + 1;
        // 前に読んだ256サンプルまでは、無音のことがある。
        assert_samples(&output[256..], &ramp(start + 256..start + 1000));
    });
}

#[test]
fn 短い繰り返しも標本がそろえば鳴り始める() {
    // 256サンプル以下の音は、1度に全体を読む。
    for total in [100, 256, 300] {
        let sound = Ramp::new(1, total);
        let log = Arc::clone(&sound.log);
        log.blocked.store(1, Ordering::Release);
        with_stream(parts([(sound, ONCE)]), |mixer, id, buffer| {
            play(mixer, id, true, true);
            let mut output = [[9.0; 2]; 441];
            mixer.render(&mut output);
            assert_eq!(output, [[0.0; 2]; 441]);
            log.blocked.store(0, Ordering::Release);
            let expected = (0..1000).map(|index| (441 + index) % total + 1);
            assert_samples(&render(mixer, buffer, 1000), &ramp(expected));
        });
    }
}

#[test]
fn 鳴らしていない部分の失敗は伝えない() {
    let sound = Ramp::new(1, 100 * BLOCK_SAMPLES);
    let log = Arc::clone(&sound.log);
    let fails = |range| *log.fails.lock().unwrap() = range;
    with_stream(parts([(sound, ONCE)]), |mixer, id, buffer| {
        let far = 50 * BLOCK_SAMPLES;
        let prepare = |mixer: &Mixer, at| {
            let plan = mixer.plan(id, PlanChange::Position(at)).unwrap();
            buffer.prepare(plan.unwrap(), TIMEOUT).map(drop)
        };
        play(mixer, id, false, true);
        assert!(buffer.wait_filled(TIMEOUT));
        // 用意に失敗した変更をやめると、元の再生は続く。
        fails(far..far + 10 * BLOCK_SAMPLES);
        assert_eq!(prepare(mixer, far), Err(SoundDataError::OutOfMemory));
        assert_samples(&render(mixer, buffer, 9000), &ramp(1..9001));
        assert_eq!(buffer.take_error(), None);
        // 必要な部分だけがそろえば、その先を読めなくても成功する。
        fails(far + BLOCK_SAMPLES..far + BLOCK_SAMPLES + 1);
        assert_eq!(prepare(mixer, far), Ok(()));
        mixer.set_position(id, far).unwrap();
        render(mixer, buffer, 3000);
        assert_eq!(buffer.take_error(), None);
        // 無音になった原因は、次の変更に成功しても残る。
        render(mixer, buffer, 2000);
        fails(0..0);
        assert_eq!(prepare(mixer, 0), Ok(()));
        assert_eq!(buffer.take_error(), Some(SoundDataError::OutOfMemory));
        assert_eq!(buffer.take_error(), None);
    });
}

#[test]
fn 位置を変えずに続けても前の無音を使い回さない() {
    let sound = Ramp::new(1, 10 * BLOCK_SAMPLES);
    let log = Arc::clone(&sound.log);
    *log.fails.lock().unwrap() = 0..1;
    with_stream(parts([(sound, ONCE)]), |mixer, id, buffer| {
        play(mixer, id, false, true);
        assert_eq!(render(mixer, buffer, 10), [0.0; 10]);
        mixer.stop(id, false);
        *log.fails.lock().unwrap() = 0..0;
        let plan = mixer.plan(
            id,
            PlanChange::Play {
                looping: false,
                top_position: false,
            },
        );
        let _prepared = buffer.prepare(plan.unwrap().unwrap(), TIMEOUT).unwrap();
        play(mixer, id, false, false);
        assert_samples(&render(mixer, buffer, 10), &ramp(11..21));
    });
}

#[test]
fn 読めない部分は無音にして原因を1回返す() {
    let sound = Ramp::new(1, 10 * BLOCK_SAMPLES);
    let log = Arc::clone(&sound.log);
    *log.fails.lock().unwrap() = 2 * BLOCK_SAMPLES..2 * BLOCK_SAMPLES + 1;
    with_stream(parts([(sound, ONCE)]), |mixer, id, buffer| {
        play(mixer, id, false, true);
        let output = render(mixer, buffer, 4 * BLOCK_SAMPLES as usize);
        let mut expected = ramp(1..2 * BLOCK_SAMPLES + 1);
        expected.extend(vec![0.0; BLOCK_SAMPLES as usize]);
        expected.extend(ramp(3 * BLOCK_SAMPLES + 1..4 * BLOCK_SAMPLES + 1));
        assert_samples(&output, &expected);
        assert_eq!(buffer.take_error(), Some(SoundDataError::OutOfMemory));
        assert_eq!(buffer.take_error(), None);

        let position = |position| PlanChange::Position(position);
        let prepare = |mixer: &Mixer, at| {
            let plan = mixer.plan(id, position(at)).unwrap().unwrap();
            buffer.prepare(plan, TIMEOUT).map(drop)
        };
        // 失敗する部分を含むときだけ失敗する。
        let failed = Err(SoundDataError::OutOfMemory);
        assert_eq!(prepare(mixer, 2 * BLOCK_SAMPLES + 5), failed);
        assert_eq!(prepare(mixer, 3 * BLOCK_SAMPLES - 1), failed);
        assert_eq!(prepare(mixer, 3 * BLOCK_SAMPLES), Ok(()));
        // 読めるようになれば、読み直す。
        *log.fails.lock().unwrap() = 0..0;
        assert_eq!(prepare(mixer, 2 * BLOCK_SAMPLES), Ok(()));
        assert_eq!(buffer.take_error(), None);
    });
}

#[test]
fn 用意するスレッドがpanicしても待ち続けない() {
    let sound = Ramp::new(1, 10 * BLOCK_SAMPLES);
    sound.log.panics.store(BLOCK_SAMPLES + 1, Ordering::Release);
    let parts = parts([(sound, ONCE)]);
    let buffer = Arc::new(StreamBuffer::new(&parts).unwrap());
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add(StreamSource::new(Arc::clone(&buffer)), []);
    let thread = thread::spawn({
        let buffer = Arc::clone(&buffer);
        move || buffer.run(parts)
    });
    assert!(buffer.wait_filled(TIMEOUT));
    let plan = mixer.plan(id, PlanChange::Position(5 * BLOCK_SAMPLES));
    drop(buffer.prepare(plan.unwrap().unwrap(), TIMEOUT).unwrap());
    assert!(buffer.is_closed());
    assert!(thread.join().is_err());
    // 閉じた後は、そろわない標本を待たない。
    let start = std::time::Instant::now();
    let plan = mixer.plan(id, PlanChange::Position(7 * BLOCK_SAMPLES));
    drop(buffer.prepare(plan.unwrap().unwrap(), TIMEOUT).unwrap());
    assert!(buffer.wait_filled(TIMEOUT));
    assert!(start.elapsed() < TIMEOUT / 2);
    mixer.play(id, false, true);
    let mut output = vec![[9.0; 2]; BLOCK_SAMPLES as usize + 1];
    mixer.render(&mut output);
    assert_eq!(output.last(), Some(&[0.0; 2]));
}

#[test]
fn 供給元を破棄すると終わる() {
    let parts = parts([(Ramp::new(0, 10), ONCE)]);
    let buffer = Arc::new(StreamBuffer::new(&parts).unwrap());
    let source = StreamSource::new(Arc::clone(&buffer));
    assert!(!buffer.is_closed());
    drop(source);
    assert!(buffer.is_closed());
    buffer.run(parts);
}

#[test]
fn 用意した標本を変更が済むまで残す() {
    let total = 100 * BLOCK_SAMPLES;
    with_stream(parts([(Ramp::new(0, total), ONCE)]), |mixer, id, buffer| {
        play(mixer, id, false, true);
        let plan = mixer.plan(id, PlanChange::Position(50 * BLOCK_SAMPLES));
        let prepared = buffer.prepare(plan.unwrap().unwrap(), TIMEOUT).unwrap();
        // 再生が進んで予定が変わっても残す。
        render(mixer, buffer, 3 * BLOCK_SAMPLES as usize);
        assert!(buffer.wait_filled(TIMEOUT));
        assert!(buffer.lock().blocks.contains_key(&50));
        drop(prepared);
        assert!(buffer.wait_filled(TIMEOUT));
        assert!(!buffer.lock().blocks.contains_key(&50));
    });
}

#[test]
fn 多くのチャンネルの標本を区別する() {
    let sound = |base, total| Ramp {
        channels: 3,
        ..Ramp::new(base, total)
    };
    let sounds = parts([
        (sound(0, BLOCK_SAMPLES - 2), ONCE),
        (sound(50_000, 3), StreamLoop::Count(3)),
        (sound(90_000, 100), ONCE),
    ]);
    let buffer = Arc::new(StreamBuffer::new(&sounds).unwrap());
    let mut source = StreamSource::new(Arc::clone(&buffer));
    assert_eq!(SampleSource::format(&source).channels, 3);
    let route = Route {
        total: source.total_samples(),
        area: LoopArea::default(),
        looping: false,
        leaving: false,
        sections: source.sections(),
    };
    source.plan(&PlayPlan {
        position: 0,
        route,
        frequency: RATE,
    });
    thread::scope(|scope| {
        scope.spawn(|| buffer.run(sounds));
        // ここで破棄すると、スレッドが終わる。
        let mut source = source;
        assert!(buffer.wait_filled(TIMEOUT));
        let mut samples = vec![9.0; 16 * 3];
        SampleSource::read(&mut source, BLOCK_SAMPLES - 4, &mut samples);
        let positions = (BLOCK_SAMPLES - 4..BLOCK_SAMPLES - 2)
            .chain((50_000..50_003).cycle().take(12))
            .chain(90_000..90_002);
        let expected: Vec<_> = positions
            .flat_map(|position| [0, 1, 2].map(|channel| value(position, channel)))
            .collect();
        assert_samples(&samples, &expected);
    });
}

#[test]
fn 短い音の繰り返しで何度も読まない() {
    let sound = Ramp::new(0, 3);
    let log = Arc::clone(&sound.log);
    let mut parts = parts([(sound, StreamLoop::Count(u32::MAX))]);
    let mut samples = vec![9.0; BLOCK_SAMPLES as usize];
    parts.read(1_000_000_000, 1, &mut samples).unwrap();
    // 1,000,000,000を3で割った余りは1。
    let expected: Vec<_> = (0..3)
        .cycle()
        .skip(1)
        .map(|p| value(p, 0))
        .take(samples.len())
        .collect();
    assert_samples(&samples, &expected);
    assert_eq!(*log.reads.lock().unwrap(), [(1, 2), (0, 1)]);
}

#[test]
fn 合わない音を加えない() {
    let mut parts = StreamParts::new();
    assert_eq!((parts.format(), parts.total_samples()), (None, 0));
    assert!(StreamBuffer::new(&parts).is_none());
    let other = Ramp {
        channels: 9,
        ..Ramp::new(0, 1)
    };
    assert_eq!(
        parts.add(other, ONCE),
        Err(SoundDataError::UnsupportedFormat {
            channels: 9,
            samples_per_sec: RATE
        })
    );
    assert_eq!(parts.format(), None);
    parts.add(Ramp::new(0, 10), StreamLoop::Count(2)).unwrap();
    assert_eq!(
        parts.format(),
        Some(SoundFormat::new(RATE, 1, SampleFormat::F32))
    );
    let stereo = Ramp {
        channels: 2,
        ..Ramp::new(0, 1)
    };
    assert_eq!(parts.add(stereo, ONCE), Err(SoundDataError::FormatMismatch));
    // 4バイトの標本では、2の62乗サンプル未満まで数えられる。
    let limit = u64::MAX / 4;
    for (total, count) in [
        (limit - 30 + 1, ONCE),
        (u64::MAX, ONCE),
        (u64::MAX, StreamLoop::Infinite),
        (1 << 31, StreamLoop::Count(u32::MAX)),
        (u64::MAX / 2, StreamLoop::Count(1)),
    ] {
        let result = parts.add(Ramp::new(0, total), count);
        assert_eq!(result, Err(SoundDataError::TooLong), "{total}");
        assert_eq!(parts.total_samples(), 30);
    }
    parts
        .add(Ramp::new(0, limit - 30), StreamLoop::Infinite)
        .unwrap();
    assert_eq!(parts.total_samples(), limit);
}

#[test]
fn 長さが0の音はすぐに終わる() {
    let empty = [
        (Ramp::new(0, 0), ONCE),
        (Ramp::new(0, 0), StreamLoop::Infinite),
    ];
    with_stream(parts(empty), |mixer, id, buffer| {
        play(mixer, id, true, true);
        assert_eq!(render(mixer, buffer, 10), [0.0; 10]);
        assert!(!mixer.is_audible(id, u64::MAX));
        assert!(buffer.lock().blocks.is_empty());
    });
}

#[test]
fn 予定の道筋が変わったときだけ選び直す() {
    let buffer = StreamBuffer::new(&song()).unwrap();
    let mut source = StreamSource::new(Arc::new(buffer));
    let plan = |position, frequency, looping| PlayPlan {
        position,
        route: Route {
            total: 100_000,
            area: (5000..90_000).into(),
            looping,
            leaving: false,
            sections: Arc::default(),
        },
        frequency,
    };
    for (plan, expected) in [
        (plan(0, RATE, false), true),
        (plan(BLOCK_SAMPLES - 1, RATE, false), false),
        (plan(BLOCK_SAMPLES, RATE, false), true),
        (plan(BLOCK_SAMPLES + 1, RATE, false), false),
        (plan(BLOCK_SAMPLES, RATE + 1, false), true),
        (plan(BLOCK_SAMPLES, RATE + 1, true), true),
        (plan(BLOCK_SAMPLES, RATE + 1, true), false),
        // 同じ塊の中でも、範囲の終わりを過ぎると、戻る位置が変わる。
        (plan(89_999, RATE, true), true),
        (plan(89_998, RATE, true), false),
        (plan(95_000, RATE, true), true),
    ] {
        source.plan(&plan);
        let dirty = std::mem::take(&mut source.buffer.lock().dirty);
        assert_eq!(dirty, expected, "{plan:?}");
    }
}

#[test]
fn メモリの標本を読む() {
    let format = SoundFormat::new(RATE, 2, SampleFormat::I16);
    let bytes = [1_i16, -2, 3, -4, 5, -6].map(i16::to_le_bytes).concat();
    let mut sound = PcmSound::new(format, bytes).unwrap();
    let mut samples = [9.0; 4];
    sound.decode(1, &mut samples).unwrap();
    assert_eq!(
        samples.map(|sample| sample * 32768.0),
        [3.0, -4.0, 5.0, -6.0]
    );
}

/// 16ビットのモノラルのWAVファイル。標本は0から始まり、1ずつ増える。
fn wav(count: i16) -> Vec<u8> {
    let data: Vec<u8> = (0..count).flat_map(i16::to_le_bytes).collect();
    let format = SoundFormat::new(RATE, 1, SampleFormat::I16);
    let mut bytes = crate::sound::wav::header(&format, data.len() as u64);
    bytes.extend(data);
    bytes
}

#[test]
fn wavファイルを少しずつ読む() {
    let mut reader = WavReader::new(std::io::Cursor::new(wav(1000))).unwrap();
    assert_eq!(reader.total_samples(), 1000);
    assert_eq!(reader.loop_area(), None);
    assert_eq!(
        reader.format(),
        SoundFormat::new(RATE, 1, SampleFormat::I16)
    );
    for (position, count) in [(0, 10), (990, 10), (5, 3), (999, 1)] {
        let mut samples = vec![9.0; count];
        reader.decode(position, &mut samples).unwrap();
        let expected: Vec<_> = (0..count)
            .map(|index| (position as usize + index) as f32 / 32768.0)
            .collect();
        assert_eq!(samples, expected);
    }
}

/// 途中から読めなくなるファイル。
struct Broken {
    inner: std::io::Cursor<Vec<u8>>,
    limit: u64,
}

impl std::io::Read for Broken {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.inner.position() + buffer.len() as u64 > self.limit {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        self.inner.read(buffer)
    }
}

impl std::io::Seek for Broken {
    fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(position)
    }
}

#[test]
fn wavファイルを読めない原因を返す() {
    let open = |limit| {
        WavReader::new(Broken {
            inner: std::io::Cursor::new(wav(1000)),
            limit,
        })
    };
    let is_read_error = |error| match error {
        SoundDataError::Read { source } => source.kind() == std::io::ErrorKind::PermissionDenied,
        _ => false,
    };
    for limit in [0, 12, 20, 36] {
        assert!(is_read_error(open(limit).err().unwrap()), "{limit}");
    }
    // 標本のデータは、開くときに読まない。
    let mut reader = open(44 + 100).unwrap();
    assert_eq!(reader.decode(0, &mut [0.0; 50]), Ok(()));
    assert!(is_read_error(reader.decode(1, &mut [0.0; 50]).unwrap_err()));
}

#[test]
fn 同じ塊の残りでは原因をもう一度返さない() {
    let sound = Ramp::new(1, 10 * BLOCK_SAMPLES);
    let log = Arc::clone(&sound.log);
    *log.fails.lock().unwrap() = 2 * BLOCK_SAMPLES..4 * BLOCK_SAMPLES;
    with_stream(parts([(sound, ONCE)]), |mixer, id, buffer| {
        play(mixer, id, false, true);
        let half = BLOCK_SAMPLES as usize / 2;
        render(mixer, buffer, 5 * half);
        assert_eq!(buffer.take_error(), Some(SoundDataError::OutOfMemory));
        // 同じ塊の残りでは、もう一度伝えない。
        render(mixer, buffer, half - 300);
        assert_eq!(buffer.take_error(), None);
    });
}

#[test]
fn 取り出す前に鳴らした塊を後で伝えない() {
    let sound = Ramp::new(1, 10 * BLOCK_SAMPLES);
    let log = Arc::clone(&sound.log);
    *log.fails.lock().unwrap() = 2 * BLOCK_SAMPLES..4 * BLOCK_SAMPLES;
    with_stream(parts([(sound, ONCE)]), |mixer, id, buffer| {
        play(mixer, id, false, true);
        let half = BLOCK_SAMPLES as usize / 2;
        render(mixer, buffer, 7 * half);
        assert_eq!(buffer.take_error(), Some(SoundDataError::OutOfMemory));
        render(mixer, buffer, half);
        assert_eq!(buffer.take_error(), None);
    });
}

#[test]
fn 塊の一部だけが無いときも読み直す() {
    let parts = parts([(Ramp::new(1, 3 * BLOCK_SAMPLES), ONCE)]);
    let buffer = Arc::new(StreamBuffer::new(&parts).unwrap());
    buffer
        .lock()
        .blocks
        .insert(1, Ok(vec![1.0; BLOCK_SAMPLES as usize]));
    let mut source = StreamSource::new(Arc::clone(&buffer));
    let mut samples = [9.0; 256];
    source.read(BLOCK_SAMPLES - 100, &mut samples);
    assert!(source.is_incomplete());
    source.read(BLOCK_SAMPLES, &mut samples);
    assert!(!source.is_incomplete());
}

#[test]
fn 読めなかった短い繰り返しも読めるようになれば鳴る() {
    let sound = Ramp::new(1, 100);
    let log = Arc::clone(&sound.log);
    *log.fails.lock().unwrap() = 0..1;
    with_stream(parts([(sound, ONCE)]), |mixer, id, buffer| {
        play(mixer, id, true, true);
        assert_samples(&render(mixer, buffer, 441), &[0.0; 441]);
        *log.fails.lock().unwrap() = 0..0;
        let plan = mixer.plan(id, PlanChange::LoopArea(LoopArea::default()));
        let prepared = buffer.prepare(plan.unwrap().unwrap(), TIMEOUT).unwrap();
        mixer.set_loop_area(id, LoopArea::default()).unwrap();
        drop(prepared);
        let expected = (0..1000).map(|index| (441 + index) % 100 + 1);
        assert_samples(&render(mixer, buffer, 1000), &ramp(expected));
    });
}

#[test]
fn 再生を始め直すと前の再生で無音にした塊の原因も返す() {
    let sound = Ramp::new(1, 10 * BLOCK_SAMPLES);
    let log = Arc::clone(&sound.log);
    // 再生の開始に必要な0.2秒分の外にある塊。
    *log.fails.lock().unwrap() = 3 * BLOCK_SAMPLES..4 * BLOCK_SAMPLES;
    with_stream(parts([(sound, ONCE)]), |mixer, id, buffer| {
        play(mixer, id, false, true);
        render(mixer, buffer, 3 * BLOCK_SAMPLES as usize - 500);
        assert_eq!(buffer.take_error(), None);
        let change = PlanChange::Play {
            looping: false,
            top_position: true,
        };
        let plan = mixer.plan(id, change).unwrap().unwrap();
        let prepared = buffer.prepare(plan, TIMEOUT).unwrap();
        // 始め直す直前に、前の再生が読めない塊を無音にして鳴らす。
        render(mixer, buffer, 1000);
        mixer.play(id, false, true);
        prepared.discard_error();
        drop(prepared);
        render(mixer, buffer, 3 * BLOCK_SAMPLES as usize - 500);
        assert_eq!(buffer.take_error(), None);
        render(mixer, buffer, 1000);
        assert_eq!(buffer.take_error(), Some(SoundDataError::OutOfMemory));
    });
}
