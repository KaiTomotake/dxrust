//! ストリーム再生の試験。
//!
//! 機器に渡る標本を調べ、継ぎ目で標本が欠けたり重なったりしないことを確かめる。先読みの細かい試験は`dxrust-core`にある。
#![cfg(windows)]

mod common;

use std::{
    io::{self, Cursor, ErrorKind, Read, Seek, SeekFrom},
    ops::Range,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use common::{
    TempDir,
    sound::{area, data_error, manual, mono, wav},
};
use dxrust::{
    CoreError,
    Dx,
    Error,
    FileError,
    FindIterator,
    LoopArea,
    PlayType,
    ReadSoundFunction,
    SampleFormat,
    Sound,
    SoundCurrentTimeType,
    SoundDataError,
    SoundDataType,
    SoundError,
    SoundFormat,
    Stream,
    StreamFunction,
    StreamLoop,
    StreamSound,
    testing::{ManualSoundOutput, sound_count, wait_stream_sound},
};

const BLOCK: usize = ManualSoundOutput::BLOCK_FRAMES;

const TYPES: [SoundDataType; 3] = [
    SoundDataType::MemNoPress,
    SoundDataType::MemPress,
    SoundDataType::File,
];

const ONCE: StreamLoop = StreamLoop::Count(0);

/// 44100Hzのステレオで、長さは9000サンプル。ループ範囲は、1000から2000サンプル。
const OGG: &[u8] = include_bytes!("../../dxrust-codec/tests/data/vorbis/stereo.ogg");

/// 音の`position`番目の標本。長い音でも、近くに同じ値がない。
fn value(position: usize) -> i16 {
    (position % 30011) as i16 - 15000
}

fn values(range: Range<usize>) -> Vec<i16> {
    range.map(value).collect()
}

/// 左右の標本の異なる、`range`の部分の音。
fn stereo(range: Range<usize>, smpl: Option<(u32, u32)>) -> Vec<u8> {
    let samples: Vec<_> = range.flat_map(|p| [value(p), -value(p)]).collect();
    wav(44100, 2, &samples, smpl)
}

/// 続きの音を受け取る。標本がそろうのを待ってから、次のブロックを求める。
fn render(dx: &Dx, output: &ManualSoundOutput, sound: &Sound, count: usize) -> Vec<[f32; 2]> {
    let mut frames = Vec::new();
    while frames.len() < count {
        wait_stream_sound(dx, sound);
        frames.extend(output.render(1));
    }
    frames
}

/// 続きの音の左の標本が、`expected`であることを確かめる。残りは無音とする。
#[track_caller]
fn assert_left(actual: &[[f32; 2]], expected: impl IntoIterator<Item = i16>) {
    let mut expected = expected.into_iter();
    for (index, [left, _]) in actual.iter().enumerate() {
        let expected = f32::from(expected.next().unwrap_or(0));
        assert!((left * 32768.0 - expected).abs() < 1e-2, "{index}: {left}");
    }
    assert_eq!(expected.next(), None);
}

/// `count`の分だけ取り出し、ブロックの単位に切り上げた長さにする。
fn blocks(count: usize) -> usize {
    count.next_multiple_of(BLOCK)
}

#[test]
fn どの種類でもループの継ぎ目まで同じ音になる() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.write("曲.wav", stereo(0..12000, None));
    dir.write("曲_loop.txt", b"LOOPSTART=5001 LOOPEND=11003");
    // `smpl`の終わりの位置のサンプルも、範囲に含む。
    let image = stereo(0..12000, Some((5001, 11002)));
    let (dx, output) = manual();
    assert_eq!(dx.create_sound_data_type(), SoundDataType::MemNoPress);
    for data_type in TYPES {
        dx.set_create_sound_data_type(data_type);
        assert_eq!(dx.create_sound_data_type(), data_type);
        for sound in [
            dx.load_sound_mem(&path).unwrap(),
            dx.load_sound_mem_by_mem_image(&image).unwrap(),
        ] {
            assert_eq!(dx.sound_total_sample(&sound), Ok(12000));
            assert_eq!(dx.sound_total_time(&sound), Ok(272));
            let loop_area = dx.loop_area_sample_pos_sound_mem(&sound);
            assert_eq!(loop_area, Ok(area(5001, 11003)));
            dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
            let actual = render(&dx, &output, &sound, 30000);
            for (index, [left, right]) in actual.iter().enumerate() {
                let position = if index < 11003 {
                    index
                } else {
                    5001 + (index - 5001) % (11003 - 5001)
                };
                let expected = f32::from(value(position));
                assert_eq!([left * 32768.0, right * 32768.0], [expected, -expected]);
            }
        }
    }
}

#[test]
fn oggもどの種類でも同じ音になる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let [memory, press, file] = TYPES.map(|data_type| {
        dx.set_create_sound_data_type(data_type);
        let sound = dx.load_sound_mem_by_mem_image(OGG).unwrap();
        assert_eq!(dx.sound_total_sample(&sound), Ok(9000));
        let loop_area = dx.loop_area_sample_pos_sound_mem(&sound);
        assert_eq!(loop_area, Ok(area(1000, 3000)));
        dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
        render(&dx, &output, &sound, 10000)
    });
    assert!(memory.iter().any(|frame| *frame != [0.0; 2]));
    assert!(memory == press && memory == file);
}

/// 開いたファイルを数え、読み取りを失敗させられる読み込み方法。
#[derive(Clone)]
struct Files {
    data: Arc<Vec<(&'static str, Vec<u8>)>>,
    state: Arc<State>,
}

#[derive(Default)]
struct State {
    /// 開いているファイルの数。
    opened: AtomicU32,
    /// 読んだバイト数。
    bytes: AtomicU64,
    mode: AtomicU32,
}

/// `state.mode`の値。0なら正しく読む。
const FAIL: u32 = 1;
const PANIC: u32 = 2;
/// 読むたびに、少し待つ。
const SLOW: u32 = 3;
/// ほかの読み方に変わるまで戻らない。
const BLOCKED: u32 = 4;

impl Files {
    fn new(data: Vec<(&'static str, Vec<u8>)>) -> Self {
        Self {
            data: Arc::new(data),
            state: Arc::default(),
        }
    }

    fn file(&self, name: &str) -> io::Result<File> {
        let file = self.data.iter().find(|(other, _)| *other == name);
        let (_, bytes) = file.ok_or(ErrorKind::NotFound)?;
        self.state.opened.fetch_add(1, Ordering::SeqCst);
        Ok(File {
            data: Cursor::new(bytes.clone()),
            state: Arc::clone(&self.state),
        })
    }

    fn opened(&self) -> u32 {
        self.state.opened.load(Ordering::SeqCst)
    }

    fn set_mode(&self, mode: u32) {
        self.state.mode.store(mode, Ordering::SeqCst);
    }
}

impl StreamFunction for Files {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        Ok(Box::new(self.file(path.to_str().unwrap())?))
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        Err(ErrorKind::Unsupported.into())
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        Err(ErrorKind::Unsupported.into())
    }
}

struct File {
    data: Cursor<Vec<u8>>,
    state: Arc<State>,
}

impl Read for File {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.state.mode.load(Ordering::SeqCst) {
            FAIL => return Err(ErrorKind::PermissionDenied.into()),
            PANIC => resume_unwind(Box::new("読み込みでのpanic")),
            SLOW => std::thread::sleep(Duration::from_millis(50)),
            BLOCKED => {
                while self.state.mode.load(Ordering::SeqCst) == BLOCKED {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            _ => {}
        }
        let read = self.data.read(buffer)?;
        self.state.bytes.fetch_add(read as u64, Ordering::SeqCst);
        Ok(read)
    }
}

impl Seek for File {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.data.seek(position)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        self.state.opened.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 約5.4MBの音。先読みとファイルの読み取りの単位より、十分に長い。
const LONG: usize = 2_700_000;

/// `LONG`サンプルの`long.wav`を読む`Dx`を作る。
fn long() -> (Dx, ManualSoundOutput, Files) {
    let (dx, output) = manual();
    let files = Files::new(vec![("long.wav", mono(&values(0..LONG)))]);
    dx.change_stream_function(Some(Arc::new(files.clone())));
    (dx, output, files)
}

#[test]
fn 種類に応じてファイルを読む() {
    let _lock = common::lock();
    let (dx, _output, files) = long();
    for data_type in TYPES {
        dx.set_create_sound_data_type(data_type);
        let sound = dx.load_sound_mem("long.wav").unwrap();
        wait_stream_sound(&dx, &sound);
        let is_file = data_type == SoundDataType::File;
        // `File`だけが、ファイルを開いたままにして、必要な部分だけを読む。
        assert_eq!(files.opened(), u32::from(is_file));
        let bytes = files.state.bytes.swap(0, Ordering::SeqCst);
        assert_eq!(bytes < LONG as u64, is_file, "{bytes}");
        // 破棄すると、すぐにファイルを閉じる。
        drop(sound);
        assert_eq!(files.opened(), 0);
        assert_eq!(sound_count(&dx), 0);
    }
}

#[test]
fn 再生しながら位置を変える() {
    let _lock = common::lock();
    let (dx, output, _files) = long();
    dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
    dx.set_create_sound_data_type(SoundDataType::File);
    let sound = dx.load_sound_mem("long.wav").unwrap();
    let state = || {
        (
            dx.current_position_sound_mem(&sound).unwrap(),
            dx.sound_current_position(&sound).unwrap(),
            dx.sound_current_time(&sound).unwrap(),
        )
    };
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    assert_eq!(state(), (0, 0, 0));
    assert_left(&output.render(1), values(0..BLOCK));
    assert_eq!(state(), (441, 882, 10));
    // 離れた位置に移っても、先頭の標本から欠けずに鳴る。`wait_stream_sound`は使わない。
    for position in [2_000_000, 1_000_001, 5, LONG - 400] {
        dx.set_current_position_sound_mem(position as u64, &sound)
            .unwrap();
        assert_eq!(state().0, position as u64);
        let expected = (position..LONG).chain(0..BLOCK);
        assert_left(&output.render(1), expected.take(BLOCK).map(value));
    }
    // 44100 * 30000 / 1000 = 1323000
    dx.set_sound_current_time(30_000, &sound).unwrap();
    assert_eq!(state(), (1_323_000, 2_646_000, 30_000));
    assert_left(&output.render(1), values(1_323_000..1_323_000 + BLOCK));
    dx.set_sound_current_position(4_000_001, &sound).unwrap();
    assert_left(&output.render(1), values(2_000_000..2_000_000 + BLOCK));

    // 止めた位置から続ける。
    dx.stop_sound_mem(&sound, false).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    dx.play_sound_mem(&sound, PlayType::Back, false).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
    let start = 2_000_000 + BLOCK;
    assert_left(&output.render(1), values(start..start + BLOCK));

    let error = SoundDataError::PositionOutOfRange {
        position: LONG as u64,
        total: LONG as u64,
    };
    let result = dx.set_current_position_sound_mem(LONG as u64, &sound);
    assert_eq!(data_error(result), error);
    assert_eq!(state().0, (start + BLOCK) as u64);
}

#[test]
fn 再生中にループ範囲を変える() {
    let _lock = common::lock();
    let (dx, output, _files) = long();
    dx.set_create_sound_data_type(SoundDataType::File);
    let sound = dx.load_sound_mem("long.wav").unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_left(&output.render(1), values(0..BLOCK));
    // すぐに範囲の終わりに達しても、離れた戻る位置の標本が欠けない。
    dx.set_loop_area_sample_pos_sound_mem(Some(1_000_000..1_000_100), &sound)
        .unwrap();
    dx.set_current_position_sound_mem(1_000_090, &sound)
        .unwrap();
    let expected = (1_000_090..1_000_100)
        .chain((1_000_000..1_000_100).cycle())
        .map(value);
    assert_left(&output.render(1), expected.take(BLOCK));
    dx.set_loop_area_sample_pos_sound_mem(Some(300..2_000_000), &sound)
        .unwrap();
    dx.set_current_position_sound_mem(1_999_990, &sound)
        .unwrap();
    let expected = (1_999_990..2_000_000).chain(300..).map(value);
    assert_left(&output.render(1), expected.take(BLOCK));
    let error = dx.set_loop_area_sample_pos_sound_mem(Some(5..5), &sound);
    assert_eq!(
        data_error(error),
        SoundDataError::EmptyLoopArea { start: 5, end: 5 }
    );
    assert_eq!(
        dx.loop_area_sample_pos_sound_mem(&sound),
        Ok(area(300, 2_000_000))
    );
}

/// 前奏、2回鳴らす音、終わりのない繰り返し、終奏をつないだ音を、3つの加え方で作る。
fn song(dx: &Dx, dir: &TempDir, data_type: SoundDataType) -> Sound {
    let mut stream = StreamSound::new();
    assert_eq!(stream.total_samples(), 0);
    // ファイルに書かれたループ範囲は使わない。
    let intro = dir.write("intro.wav", wav(44100, 1, &values(0..5000), Some((1, 2))));
    dir.write("intro_loop.txt", b"LOOPSTART=1 LOOPEND=2");
    dx.add_stream_sound_mem_to_file(&mut stream, &intro, ONCE, data_type)
        .unwrap();
    assert_eq!(stream.total_samples(), 5000);
    let twice = mono(&values(5000..5333));
    let count = StreamLoop::Count(1);
    dx.add_stream_sound_mem_to_mem(&mut stream, &twice, count, data_type)
        .unwrap();
    assert_eq!(stream.total_samples(), 5666);
    let repeat = Cursor::new(mono(&values(6000..11000)));
    dx.add_stream_sound_mem(&mut stream, repeat, StreamLoop::Infinite, data_type)
        .unwrap();
    assert_eq!(stream.total_samples(), 10666);
    let ending = mono(&values(11000..11100));
    dx.add_stream_sound_mem_to_mem(&mut stream, &ending, ONCE, data_type)
        .unwrap();
    // 設定した範囲も使わない。
    dx.set_create_sound_loop_area_sample_pos(Some(3..4))
        .unwrap();
    let sound = dx.setup_stream_sound_mem(stream).unwrap();
    dx.set_create_sound_loop_area_sample_pos(None).unwrap();
    sound
}

#[test]
fn 音をつないで続けて再生する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
    let intro = || (0..5000).chain(5000..5333).chain(5000..5333);
    for data_type in TYPES {
        let dir = TempDir::new();
        let sound = song(&dx, &dir, data_type);
        assert_eq!(dx.sound_total_sample(&sound), Ok(10766));
        // 10766 * 1000 / 44100 = 244.1
        assert_eq!(dx.sound_total_time(&sound), Ok(244));
        assert_eq!(
            dx.loop_area_sample_pos_sound_mem(&sound),
            Ok(LoopArea::default())
        );
        dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
        let actual = render(&dx, &output, &sound, 20000);
        let count = actual.len();
        let expected = intro().chain((6000..11000).cycle()).take(count);
        assert_left(&actual, expected.map(value));
        // 位置は、終わりのない繰り返しの中では、戻る。
        let position = 5666 + (count - 5666) % 5000;
        let current = dx.current_position_sound_mem(&sound);
        assert_eq!(current, Ok(position as u64));

        // 今の周回が終わると、終奏に進み、再生を終える。
        dx.stop_sound_mem(&sound, true).unwrap();
        assert_eq!(dx.check_sound_mem(&sound), Ok(true));
        let expected = || (position + 334..11000).chain(11000..11100).map(value);
        let actual = render(&dx, &output, &sound, blocks(expected().count()) + BLOCK);
        assert_left(&actual, expected());
        assert_eq!(dx.check_sound_mem(&sound), Ok(false));

        // 位置は、繰り返しも含めて数える。
        dx.set_current_position_sound_mem(5333 + 300, &sound)
            .unwrap();
        dx.play_sound_mem(&sound, PlayType::Loop, false).unwrap();
        let expected = (5300..5333).chain((6000..11000).cycle());
        assert_left(&output.render(1), expected.map(value).take(BLOCK));

        // ループ範囲を設定すると、終わりのない繰り返しより優先する。
        dx.set_loop_area_sample_pos_sound_mem(Some(10600..10766), &sound)
            .unwrap();
        dx.set_current_position_sound_mem(10600, &sound).unwrap();
        let expected = (10934..11000).chain(11000..11100).cycle();
        assert_left(&output.render(1), expected.map(value).take(BLOCK));
        dx.stop_sound_mem(&sound, false).unwrap();
    }
}

#[test]
fn 終わりのある音をつないで全体を繰り返す() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let mut stream = StreamSound::default();
    let sounds = [(0..700, 0), (1000..1001, 5), (2000..2300, 1)];
    let mut once = Vec::new();
    for (range, count) in sounds {
        let image = mono(&values(range.clone()));
        let loop_num = StreamLoop::Count(count);
        dx.add_stream_sound_mem_to_mem(&mut stream, &image, loop_num, SoundDataType::File)
            .unwrap();
        for _ in 0..=count {
            once.extend(values(range.clone()));
        }
    }
    let sound = dx.setup_stream_sound_mem(stream).unwrap();
    assert_eq!(dx.sound_total_sample(&sound), Ok(once.len() as u64));
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    let actual = render(&dx, &output, &sound, 3 * once.len());
    let expected = once.iter().copied().cycle().take(actual.len());
    assert_left(&actual, expected);
    // `PlayType::Normal`は、終わるまで待つ。
    std::thread::scope(|scope| {
        let (sender, receiver) = mpsc::channel::<()>();
        let output = &output;
        scope.spawn(move || {
            while receiver.try_recv().is_err() {
                output.render(1);
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        dx.play_sound_mem(&sound, PlayType::Normal, true).unwrap();
        assert_eq!(dx.check_sound_mem(&sound), Ok(false));
        sender.send(()).unwrap();
    });
}

#[test]
fn 加えられない音で並びを変えない() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let empty = dx.setup_stream_sound_mem(StreamSound::new());
    assert!(matches!(
        empty,
        Err(Error::Core(CoreError::InvalidArgument {
            name: "stream",
            ..
        }))
    ));
    for data_type in TYPES {
        let mut stream = StreamSound::new();
        let mut add = |image: &[u8], loop_num| {
            let result = dx.add_stream_sound_mem_to_mem(&mut stream, image, loop_num, data_type);
            (result, stream.total_samples())
        };
        assert_eq!(add(&mono(&[1; 10]), ONCE), (Ok(()), 10));
        let (result, total) = add(&stereo(0..3, None), ONCE);
        assert_eq!(data_error(result), SoundDataError::FormatMismatch);
        assert_eq!(total, 10);
        let (result, total) = add(&wav(22050, 1, &[1], None), ONCE);
        assert_eq!(data_error(result), SoundDataError::FormatMismatch);
        assert_eq!(total, 10);
        let (result, _) = add(b"none", ONCE);
        assert!(matches!(
            data_error(result),
            SoundDataError::UnknownFileFormat | SoundDataError::InvalidOgg { .. }
        ));
        let mut broken = mono(&[1]);
        broken[36..40].copy_from_slice(b"none");
        let (result, total) = add(&broken, ONCE);
        assert!(matches!(
            data_error(result),
            SoundDataError::InvalidWav { .. }
        ));
        assert_eq!(total, 10);
        let missing =
            dx.add_stream_sound_mem_to_file(&mut stream, "存在しない.wav", ONCE, data_type);
        assert!(matches!(
            missing,
            Err(Error::Core(CoreError::File(FileError::Open { .. })))
        ));
        assert_eq!(stream.total_samples(), 10);
    }
}

#[test]
fn oggとwavをつなぐ() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let mut stream = StreamSound::new();
    // どちらも、44100Hzのステレオの16ビットの整数とする。
    dx.add_stream_sound_mem_to_mem(&mut stream, OGG, ONCE, SoundDataType::MemPress)
        .unwrap();
    let next = stereo(0..500, None);
    dx.add_stream_sound_mem_to_mem(&mut stream, &next, ONCE, SoundDataType::MemNoPress)
        .unwrap();
    let sound = dx.setup_stream_sound_mem(stream).unwrap();
    dx.set_current_position_sound_mem(9000, &sound).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, false).unwrap();
    assert_left(&output.render(1), values(0..BLOCK));
}

#[test]
fn bgmを読み込む() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let image = mono(&values(0..1000));
    let files = Files::new(vec![
        ("a.wav", image.clone()),
        ("a.WaV", image.clone()),
        ("a.ogg", OGG.to_vec()),
        ("a.bin", image.clone()),
        ("wav", image),
        ("a_loop.txt", b"LOOPSTART=5 LOOPEND=800".to_vec()),
    ]);
    dx.change_stream_function(Some(Arc::new(files.clone())));
    for data_type in TYPES {
        dx.set_create_sound_data_type(data_type);
        // 拡張子がWAVのファイルだけを、開いたままにする。
        for (name, is_file) in [
            ("a.wav", true),
            ("a.WaV", true),
            ("a.ogg", false),
            ("a.bin", false),
            ("wav", false),
        ] {
            let sound = dx.load_bgm(name).unwrap();
            assert_eq!(files.opened(), u32::from(is_file), "{name}");
            // どちらも、ストリーム再生になる。
            assert_eq!(
                dx.duplicate_sound_mem(&sound, 1).err(),
                Some(SoundError::StreamDuplication.into())
            );
        }
        // 設定は変わらない。
        assert_eq!(dx.create_sound_data_type(), data_type);
    }
    let sound = dx.load_bgm("a.wav").unwrap();
    assert_eq!(dx.loop_area_sample_pos_sound_mem(&sound), Ok(area(5, 800)));
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    let actual = render(&dx, &output, &sound, 3000);
    let expected = (0..5).chain((5..800).cycle()).map(value);
    assert_left(&actual, expected.take(actual.len()));
    assert!(matches!(
        dx.load_bgm("none.wav"),
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));
}

#[test]
fn 前奏とループ部をストリームで再生する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let intro = wav(44100, 1, &values(0..4500), Some((1, 2)));
    let repeat = wav(44100, 1, &values(4500..9500), Some((3, 4)));
    let files = Files::new(vec![
        ("intro.wav", intro.clone()),
        ("loop.wav", repeat.clone()),
        ("empty.wav", mono(&[])),
        ("stereo.wav", stereo(0..5, None)),
    ]);
    dx.change_stream_function(Some(Arc::new(files.clone())));
    for data_type in TYPES {
        dx.set_create_sound_data_type(data_type);
        for sound in [
            dx.load_sound_mem2("intro.wav", "loop.wav").unwrap(),
            dx.load_sound_mem2_by_mem_image(&intro, &repeat).unwrap(),
        ] {
            assert_eq!(dx.sound_total_sample(&sound), Ok(9500));
            dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
            let actual = render(&dx, &output, &sound, 25000);
            let expected = (0..4500).chain((4500..9500).cycle()).map(value);
            assert_left(&actual, expected.take(actual.len()));
        }
        // ループ部が空なら、前奏だけを再生する。
        let sound = dx.load_sound_mem2("intro.wav", "empty.wav").unwrap();
        dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
        assert_left(&render(&dx, &output, &sound, 5000), values(0..4500));
        assert_eq!(dx.check_sound_mem(&sound), Ok(false));
        drop(sound);
        let result = dx.load_sound_mem2("intro.wav", "stereo.wav");
        assert_eq!(data_error(result), SoundDataError::FormatMismatch);
        assert_eq!(files.opened(), 0);
    }
}

#[test]
fn 読み込むときの設定に従う() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let image = mono(&values(0..100));
    for data_type in [SoundDataType::MemPress, SoundDataType::File] {
        dx.set_create_sound_data_type(data_type);
        dx.set_create_sound_loop_area_sample_pos(Some(10..20))
            .unwrap();
        let sound = dx.load_sound_mem_by_mem_image(&image).unwrap();
        assert_eq!(dx.loop_area_sample_pos_sound_mem(&sound), Ok(area(10, 20)));
        dx.set_create_sound_loop_area_time_pos(Some(1..2)).unwrap();
        let sound = dx.load_sound_mem_by_mem_image(&image).unwrap();
        assert_eq!(dx.loop_area_sample_pos_sound_mem(&sound), Ok(area(44, 88)));
        // 音の長さに合わない設定は、読み込みの失敗になる。
        dx.set_create_sound_loop_area_sample_pos(Some(10..101))
            .unwrap();
        let count = sound_count(&dx);
        assert_eq!(
            data_error(dx.load_sound_mem_by_mem_image(&image)),
            SoundDataError::PositionOutOfRange {
                position: 101,
                total: 100
            }
        );
        assert_eq!(sound_count(&dx), count);
        dx.set_create_sound_loop_area_sample_pos(None).unwrap();

        // OSのコーデックもWAVファイルを読めるので、使わないようにする。
        let disable = |function| {
            let os = [ReadSoundFunction::Acm, ReadSoundFunction::MediaFoundation];
            dx.set_disable_read_sound_function_mask(&[&[function], &os[..]].concat());
        };
        disable(ReadSoundFunction::Pcm);
        let result = dx.load_sound_mem_by_mem_image(&image);
        assert!(matches!(
            data_error(result),
            SoundDataError::UnknownFileFormat
        ));
        dx.load_sound_mem_by_mem_image(OGG).unwrap();
        disable(ReadSoundFunction::Ogg);
        dx.load_sound_mem_by_mem_image(&image).unwrap();
        let result = dx.load_sound_mem_by_mem_image(OGG);
        assert_eq!(data_error(result), SoundDataError::UnknownFileFormat);
        dx.set_disable_read_sound_function_mask(&[]);

        // 標本だけのデータは、設定によらず、すべてメモリに置く。
        let format = SoundFormat::new(44100, 1, SampleFormat::I16);
        let raw = dx.load_sound_mem_by_mem_image2(&[0; 10], format).unwrap();
        dx.duplicate_sound_mem(&raw, 1).unwrap();

        // `buffer_num`は、範囲だけを確かめる。
        assert!(dx.load_sound_mem_by_mem_image_base(&image, 11).is_err());
        let sound = dx.load_sound_mem_by_mem_image_base(&image, 10).unwrap();
        dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
        dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
        assert_left(&output.render(1), values(0..100));
    }
}

#[test]
fn ファイルなしの再生でもストリームを使う() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let files = Files::new(vec![("a.wav", mono(&values(0..1000)))]);
    dx.change_stream_function(Some(Arc::new(files.clone())));
    dx.set_create_sound_data_type(SoundDataType::File);
    dx.play_sound_file("a.wav", PlayType::Back).unwrap();
    assert_eq!(files.opened(), 1);
    assert_left(&output.render(1), values(0..BLOCK));
    assert_eq!(dx.check_sound_file(), Ok(true));
    dx.init_sound_mem();
    assert_eq!(files.opened(), 0);
    assert_eq!(dx.check_sound_file(), Ok(false));
}

fn is_denied<T: std::fmt::Debug>(result: Result<T, Error>) -> bool {
    match data_error(result) {
        SoundDataError::Read { source } => source.kind() == ErrorKind::PermissionDenied,
        _ => false,
    }
}

/// ファイルが閉じるのを待つ。
#[track_caller]
fn wait_closed(files: &Files) {
    let start = Instant::now();
    while files.opened() > 0 {
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn 鳴り終わった後や終了したときにファイルを閉じる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let files = Files::new(vec![("a.wav", mono(&values(0..1000)))]);
    dx.change_stream_function(Some(Arc::new(files.clone())));
    dx.set_create_sound_data_type(SoundDataType::File);
    let load = || dx.load_sound_mem("a.wav").unwrap();
    let sound = load();
    wait_stream_sound(&dx, &sound);
    dx.set_play_finish_delete_sound_mem(true, &sound).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    output.render(1);
    drop(sound);
    // 破棄した後も鳴り続ける。
    assert_eq!(files.opened(), 1);
    assert_left(&output.render(2), values(BLOCK..1000));
    wait_closed(&files);
    assert_eq!(sound_count(&dx), 0);

    let sound = load();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    // 鳴り終わるのを待つ音は、ほかの音が残っていても、終了すると閉じる。
    let other = load();
    dx.set_play_finish_delete_sound_mem(true, &other).unwrap();
    dx.play_sound_mem(&other, PlayType::Loop, true).unwrap();
    drop(other);
    assert_eq!(files.opened(), 2);
    drop(dx);
    let start = Instant::now();
    while files.opened() > 1 {
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(sound);
    wait_closed(&files);
}

#[test]
fn 再生中に読めなくなった原因を返す() {
    let _lock = common::lock();
    let (dx, output, files) = long();
    // 既定の数え方は時計による推定なので、1ブロックほど遅れることがある。
    dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
    dx.set_create_sound_data_type(SoundDataType::File);
    let sound = dx.load_sound_mem("long.wav").unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    render(&dx, &output, &sound, BLOCK);
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
    let position = || dx.current_position_sound_mem(&sound).unwrap();
    let before = position();

    // 続きの標本を読めなければ、位置を変えない。
    files.set_mode(FAIL);
    let far = LONG as u64 / 2;
    let result = dx.set_current_position_sound_mem(far, &sound);
    assert!(is_denied(result));
    assert_eq!(position(), before);

    // 失敗した変更の原因を、再生の原因としてもう一度返さない。用意してあった約2秒分は、続けて鳴る。
    let ready = 80_000;
    let actual = render(&dx, &output, &sound, ready);
    let start = before as usize;
    assert_left(&actual, values(start..start + actual.len()));
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));

    // 進んだ先を読めないと、無音にして進み、原因を1回だけ返す。
    let actual = render(&dx, &output, &sound, ready);
    assert_eq!(actual.last(), Some(&[0.0; 2]));
    assert!(is_denied(dx.check_sound_mem(&sound)));
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
    assert_eq!(position(), before + 2 * blocks(ready) as u64);
    dx.stop_sound_mem(&sound, false).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(false));

    // 読めるようになれば、続けられる。
    files.set_mode(0);
    dx.set_current_position_sound_mem(far, &sound).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, false).unwrap();
    let far = far as usize;
    assert_left(&output.render(1), values(far..far + BLOCK));

    // 無音になった後に位置を変えても、原因を捨てない。
    dx.set_current_position_sound_mem(0, &sound).unwrap();
    render(&dx, &output, &sound, BLOCK);
    files.set_mode(FAIL);
    let actual = render(&dx, &output, &sound, 2 * ready);
    assert_eq!(actual.last(), Some(&[0.0; 2]));
    files.set_mode(0);
    dx.set_current_position_sound_mem(0, &sound).unwrap();
    assert!(is_denied(dx.check_sound_mem(&sound)));
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
}

#[test]
fn 読み込み元でのpanicを呼んだスレッドで再開する() {
    let _lock = common::lock();
    let (dx, output, files) = long();
    let mut stream = StreamSound::new();
    let file = files.file("long.wav").unwrap();
    dx.add_stream_sound_mem(&mut stream, file, ONCE, SoundDataType::File)
        .unwrap();
    let sound = dx.setup_stream_sound_mem(stream).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    wait_stream_sound(&dx, &sound);
    files.set_mode(PANIC);
    let set_far = || dx.set_current_position_sound_mem(LONG as u64 / 2, &sound);
    let payload = catch_unwind(AssertUnwindSafe(set_far)).unwrap_err();
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"読み込みでのpanic"));
    // 2回目からは、無音として扱う。ほかの音には影響しない。
    dx.check_sound_mem(&sound).unwrap();
    let other = dx.load_sound_mem_by_mem_image(&mono(&[7])).unwrap();
    dx.stop_sound_mem(&sound, false).unwrap();
    dx.play_sound_mem(&other, PlayType::Back, true).unwrap();
    assert_left(&output.render(1), [7]);
    drop(sound);
    assert_eq!(files.opened(), 0);

    // 開くときのpanicは、そのまま伝わる。
    let file = files.file("long.wav").unwrap();
    let open = || {
        let mut stream = StreamSound::new();
        dx.add_stream_sound_mem(&mut stream, file, ONCE, SoundDataType::File)
    };
    assert!(catch_unwind(AssertUnwindSafe(open)).is_err());
    assert_eq!(files.opened(), 0);
}

#[test]
fn 別のdxのストリームを拒否する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let sound = dx.load_sound_mem_by_mem_image(&mono(&[1; 10])).unwrap();
    dx.set_create_sound_data_type(SoundDataType::MemPress);
    let stream = dx.load_sound_mem_by_mem_image(&mono(&[1; 10])).unwrap();
    drop(dx);
    let (dx, _output) = manual();
    // 新しい`Dx`は、設定を引き継がない。
    assert_eq!(dx.create_sound_data_type(), SoundDataType::MemNoPress);
    for sound in [sound, stream] {
        for result in [
            dx.play_sound_mem(&sound, PlayType::Back, true),
            dx.stop_sound_mem(&sound, true),
            dx.check_sound_mem(&sound).map(drop),
            dx.set_current_position_sound_mem(0, &sound),
            dx.set_loop_area_sample_pos_sound_mem(None, &sound),
            dx.duplicate_sound_mem(&sound, 1).map(drop),
        ] {
            assert_eq!(result, Err(Error::HandleOwnerMismatch));
        }
    }
}

#[test]
fn 読めなければ範囲を変えない() {
    let _lock = common::lock();
    let (dx, _output, files) = long();
    dx.set_create_sound_data_type(SoundDataType::File);
    let sound = dx.load_sound_mem("long.wav").unwrap();
    let far = area(500_000, 600_000);
    let set_area = || dx.set_loop_area_sample_pos_sound_mem(Some(500_000..600_000), &sound);
    dx.set_current_position_sound_mem(2_000_000, &sound)
        .unwrap();
    wait_stream_sound(&dx, &sound);
    // 今の位置は範囲の終わりを過ぎているので、範囲を変えると、離れた位置へ戻る。
    files.set_mode(FAIL);
    assert!(is_denied(set_area()));
    let current = || dx.loop_area_sample_pos_sound_mem(&sound).unwrap();
    assert_eq!(current(), LoopArea::default());
    files.set_mode(0);
    set_area().unwrap();
    assert_eq!(current(), far);
    wait_stream_sound(&dx, &sound);
}

#[test]
fn 始めの標本を読めなければ再生を始めない() {
    let _lock = common::lock();
    let (dx, output, files) = long();
    dx.set_create_sound_data_type(SoundDataType::File);
    let sound = dx.load_sound_mem("long.wav").unwrap();
    // 離れた位置に移すと、先頭の4096サンプルだけが残る。再生を始めるには、0.2秒分(8820サンプル)が要る。
    dx.set_current_position_sound_mem(2_000_000, &sound)
        .unwrap();
    wait_stream_sound(&dx, &sound);
    files.set_mode(FAIL);
    for play_type in [PlayType::Back, PlayType::Loop, PlayType::Normal] {
        assert!(is_denied(dx.play_sound_mem(&sound, play_type, true)));
        assert_eq!(output.render(1), [[0.0; 2]; BLOCK]);
        // 同じ原因を、もう一度返さない。
        assert_eq!(dx.check_sound_mem(&sound), Ok(false));
        let position = dx.current_position_sound_mem(&sound);
        assert_eq!(position, Ok(2_000_000));
    }
    files.set_mode(0);
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_left(&output.render(20), values(0..20 * BLOCK));
}

#[test]
fn 続きを読めなければ繰り返しを続ける() {
    let _lock = common::lock();
    let (dx, output, files) = long();
    let mut stream = StreamSound::new();
    let file = SoundDataType::File;
    dx.add_stream_sound_mem_to_mem(&mut stream, &mono(&[7; 100]), StreamLoop::Infinite, file)
        .unwrap();
    dx.add_stream_sound_mem_to_file(&mut stream, "long.wav", ONCE, file)
        .unwrap();
    let sound = dx.setup_stream_sound_mem(stream).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    wait_stream_sound(&dx, &sound);
    files.set_mode(FAIL);
    assert!(is_denied(dx.stop_sound_mem(&sound, true)));
    assert_left(&output.render(10), [7; 10 * BLOCK]);
    // 読めなくても、すぐに止められる。
    dx.stop_sound_mem(&sound, false).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_left(&output.render(10), [7; 10 * BLOCK]);
    // 続きをそろえてから抜ける。4410 % 100 = 10
    files.set_mode(SLOW);
    dx.stop_sound_mem(&sound, true).unwrap();
    let expected = std::iter::repeat_n(7, 90).chain(values(0..10 * BLOCK - 90));
    assert_left(&output.render(10), expected);
}

#[test]
fn 範囲を変えた直後に欠けない() {
    let _lock = common::lock();
    let (dx, output, files) = long();
    dx.set_create_sound_data_type(SoundDataType::File);
    let sound = dx.load_sound_mem("long.wav").unwrap();
    dx.set_current_position_sound_mem(2_000_000, &sound)
        .unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, false).unwrap();
    wait_stream_sound(&dx, &sound);
    files.set_mode(SLOW);
    dx.set_loop_area_sample_pos_sound_mem(Some(1_000_000..1_000_100), &sound)
        .unwrap();
    let expected = (1_000_000..1_000_100).cycle().map(value);
    assert_left(&output.render(1), expected.take(BLOCK));
}

#[test]
fn 読み込みが遅くてもキャプチャした音は欠けない() {
    let _lock = common::lock();
    let (dx, _output, files) = long();
    dx.set_enable_sound_capture_flag(true).unwrap();
    dx.set_create_sound_data_type(SoundDataType::File);
    let sound = dx.load_sound_mem("long.wav").unwrap();
    // 後から別の音を読み込んでも、待つ対象に残る。
    let _other = dx.load_sound_mem("long.wav").unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    files.set_mode(SLOW);
    // 先に用意する約2秒より長く受け取る。
    let len = 4 * 44100;
    let captured = dx.capture_sound(len as u64).unwrap();
    let (samples, _) = captured.data_image().as_chunks::<8>();
    let left = samples
        .iter()
        .map(|[a, b, c, d, ..]| f32::from_le_bytes([*a, *b, *c, *d]));
    assert_left(
        &left.map(|value| [value; 2]).collect::<Vec<_>>(),
        values(0..len),
    );
}

#[test]
fn 終わるまで待つ間に読めなくなったら戻る() {
    let _lock = common::lock();
    let (dx, output, files) = long();
    dx.set_create_sound_data_type(SoundDataType::File);
    let sound = dx.load_sound_mem("long.wav").unwrap();
    wait_stream_sound(&dx, &sound);
    // 前の再生で起きた失敗は、始め直した再生のものとしない。
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    files.set_mode(FAIL);
    render(&dx, &output, &sound, 150_000);
    files.set_mode(0);
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
    wait_stream_sound(&dx, &sound);

    files.set_mode(FAIL);
    std::thread::scope(|scope| {
        let (sender, receiver) = mpsc::channel::<()>();
        let output = &output;
        scope.spawn(move || {
            while receiver.recv_timeout(Duration::from_millis(1)) == Err(RecvTimeoutError::Timeout)
            {
                output.render(10);
            }
        });
        let result = dx.play_sound_mem(&sound, PlayType::Normal, true);
        drop(sender);
        assert!(is_denied(result));
    });
}

#[test]
fn 標本を待つ間もほかの音が鳴る() {
    let _lock = common::lock();
    let (dx, output, files) = long();
    let other = dx.load_sound_mem_by_mem_image(&mono(&[7; 10000])).unwrap();
    dx.play_sound_mem(&other, PlayType::Loop, true).unwrap();
    dx.set_create_sound_data_type(SoundDataType::File);
    let sound = dx.load_sound_mem("long.wav").unwrap();
    wait_stream_sound(&dx, &sound);
    files.set_mode(BLOCKED);
    let start = Instant::now();
    std::thread::scope(|scope| {
        let output = &output;
        let thread = scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            assert_left(&output.render(1), [7; BLOCK]);
            start.elapsed()
        });
        // 待つのは1秒までで、そろわなくても位置を変える。
        dx.set_current_position_sound_mem(2_000_000, &sound)
            .unwrap();
        let waited = start.elapsed();
        files.set_mode(0);
        let rendered = thread.join().unwrap();
        assert!(waited >= Duration::from_millis(900), "{waited:?}");
        assert!(waited < Duration::from_secs(10), "{waited:?}");
        assert!(rendered < waited, "{rendered:?} {waited:?}");
    });
    assert_eq!(dx.current_position_sound_mem(&sound), Ok(2_000_000));
}

#[test]
fn 再生と状態の取得でもpanicを再開する() {
    let _lock = common::lock();
    let (dx, output, files) = long();
    dx.set_create_sound_data_type(SoundDataType::File);
    for check in [true, false] {
        files.set_mode(0);
        let sound = dx.load_sound_mem("long.wav").unwrap();
        dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
        wait_stream_sound(&dx, &sound);
        files.set_mode(PANIC);
        // 用意してあった約2秒分を過ぎるまで進める。
        render(&dx, &output, &sound, 150_000);
        let run = || {
            if check {
                dx.check_sound_mem(&sound).map(drop)
            } else {
                dx.play_sound_mem(&sound, PlayType::Back, true)
            }
        };
        assert!(catch_unwind(AssertUnwindSafe(run)).is_err());
        // panicした後は、待たずに戻り、音は無音になる。
        let start = Instant::now();
        for _ in 0..10 {
            dx.set_current_position_sound_mem(2_000_000, &sound)
                .unwrap();
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        dx.play_sound_mem(&sound, PlayType::Back, false).unwrap();
        assert_left(&output.render(1), []);
    }
}

#[test]
fn ファイルの範囲を音の長さに合わせ設定に従う() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    // 終わりが音の長さを超える`smpl`。
    let image = wav(44100, 1, &values(0..100), Some((10, 500)));
    for data_type in TYPES {
        dx.set_create_sound_data_type(data_type);
        let load = || {
            let sound = dx.load_sound_mem_by_mem_image(&image).unwrap();
            dx.loop_area_sample_pos_sound_mem(&sound).unwrap()
        };
        assert_eq!(load(), area(10, 100));
        dx.set_create_sound_ignore_loop_area_info(true);
        assert_eq!(load(), LoopArea::default());
        dx.set_create_sound_ignore_loop_area_info(false);
        // 前奏とループ部の音では、設定した範囲を使わない。
        dx.set_create_sound_loop_area_sample_pos(Some(3..4))
            .unwrap();
        let sound = dx.load_sound_mem2_by_mem_image(&image, &image).unwrap();
        let loop_area = dx.loop_area_sample_pos_sound_mem(&sound).unwrap();
        assert_eq!(loop_area.start, Some(100));
        dx.set_create_sound_loop_area_sample_pos(None).unwrap();
    }
}
