//! 音の読み込みと再生の試験。
//!
//! 出力機器の代わりに`ManualSoundOutput`を使い、機器に渡る標本を調べる。混ぜ方の詳しい試験は`dxrust-core`にある。
#![cfg(windows)]

mod common;

use std::{
    ffi::c_void,
    io::{self, Cursor, ErrorKind},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use dxrust::{
    CoreError,
    Dx,
    Error,
    FileError,
    FindIterator,
    LoopArea,
    OggComment,
    PlayType,
    ReadSoundFunction,
    SampleFormat,
    Sound,
    SoundCurrentTimeType,
    SoundDataError,
    SoundError,
    SoundFormat,
    Stream,
    StreamFunction,
    testing::{ManualSoundOutput, set_message_hook, sound_count, use_missing_sound_device},
    windows::{
        Win32::{
            Foundation::FreeLibrary,
            System::LibraryLoader::{
                BeginUpdateResourceW,
                EndUpdateResourceW,
                LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE,
                LoadLibraryExW,
                UpdateResourceW,
            },
            UI::WindowsAndMessaging::{WM_ACTIVATE, WM_APP, WM_CLOSE},
        },
        core::{HSTRING, w},
    },
};

const BLOCK: usize = ManualSoundOutput::BLOCK_FRAMES;

/// ウィンドウと描画を使わない`Dx`と、その出力先を作る。
fn manual() -> (Dx, ManualSoundOutput) {
    let output = ManualSoundOutput::default();
    let builder = common::builder().not_win(true);
    (output.apply(builder).init().unwrap(), output)
}

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut bytes = id.to_vec();
    bytes.extend((body.len() as u32).to_le_bytes());
    bytes.extend(body);
    bytes.extend(&[0][..body.len() % 2]);
    bytes
}

/// 16ビットのWAVファイルの内容を作る。`smpl`は、`smpl`チャンクに書く最初と最後の位置。
fn wav(rate: u32, channels: u16, samples: &[i16], smpl: Option<(u32, u32)>) -> Vec<u8> {
    let block = channels * 2;
    let mut format = Vec::new();
    format.extend(1_u16.to_le_bytes());
    format.extend(channels.to_le_bytes());
    format.extend(rate.to_le_bytes());
    format.extend((rate * u32::from(block)).to_le_bytes());
    format.extend(block.to_le_bytes());
    format.extend(16_u16.to_le_bytes());
    let data: Vec<u8> = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mut body = [chunk(b"fmt ", &format), chunk(b"data", &data)].concat();
    if let Some((first, last)) = smpl {
        let mut values = [0_u32; 15];
        (values[7], values[11], values[12]) = (1, first, last);
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        body.extend(chunk(b"smpl", &bytes));
    }
    [
        &b"RIFF"[..],
        &(body.len() as u32 + 4).to_le_bytes(),
        b"WAVE",
        &body,
    ]
    .concat()
}

/// 44100Hzのモノラルの音。出力と同じ周波数なので、標本がそのまま出る。
fn mono(samples: &[i16]) -> Vec<u8> {
    wav(44100, 1, samples, None)
}

/// 次の1ブロックを受け取り、先頭の標本を16ビットの整数の単位で返す。
fn next<const N: usize>(output: &ManualSoundOutput) -> [[f32; 2]; N] {
    let block = output.render(1);
    assert_eq!(block.len(), BLOCK);
    std::array::from_fn(|i| block[i].map(|value| value * 32768.0))
}

/// 次の1ブロックの先頭が、左右とも`expected`であることを確かめる。
#[track_caller]
fn assert_next<const N: usize>(output: &ManualSoundOutput, expected: [f32; N]) {
    let samples = next::<N>(output);
    for (index, (sample, expected)) in samples.iter().zip(expected).enumerate() {
        for value in sample {
            assert!((value - expected).abs() < 1e-2, "{index}: {samples:?}");
        }
    }
}

fn data_error<T: std::fmt::Debug>(result: Result<T, Error>) -> SoundDataError {
    match result {
        Err(Error::Core(CoreError::Sound(error))) => error,
        other => panic!("{other:?}"),
    }
}

#[track_caller]
fn assert_invalid_argument<T: std::fmt::Debug>(result: Result<T, Error>, argument: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, argument),
        other => panic!("{other:?}"),
    }
}

fn area(start: u64, end: u64) -> LoopArea {
    (start..end).into()
}

/// 破棄すると中身ごと消える、一時フォルダー。
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("dxrust-sound-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// 読み込み

#[test]
fn ファイルを読み込んで再生する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let dir = TempDir::new("load");
    let path = dir.write("音.wav", &wav(44100, 2, &[1, -2, 3, -4], None));
    let sound = dx.load_sound_mem(&path).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    assert_eq!(next(&output), [[0.0; 2]]);
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
    assert_eq!(next(&output), [[1.0, -2.0], [3.0, -4.0], [0.0, 0.0]]);
    assert_eq!(dx.sound_total_sample(&sound), Ok(2));

    let error = dx.load_sound_mem(dir.0.join("none.wav")).unwrap_err();
    assert!(matches!(
        error,
        Error::Core(CoreError::File(FileError::Open { .. }))
    ));
    let broken = dir.write("broken.wav", b"not a wave file");
    assert_eq!(
        data_error(dx.load_sound_mem(broken)),
        SoundDataError::UnknownFileFormat
    );
}

#[test]
fn 重ねて再生できる数を指定する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let dir = TempDir::new("buffer");
    let image = wav(44100, 1, &[1; 2 * BLOCK], None);
    let path = dir.write("a.wav", &image);
    let layers = |sound: &Sound| {
        for _ in 0..12 {
            dx.play_sound_mem(sound, PlayType::Loop, true).unwrap();
        }
        let [[left, _]] = next(&output);
        dx.stop_sound_mem(sound, false).unwrap();
        left
    };
    assert_eq!(layers(&dx.load_sound_mem(&path).unwrap()), 3.0);
    assert_eq!(
        layers(&dx.load_sound_mem_by_mem_image(&image).unwrap()),
        3.0
    );
    for buffer_num in [1, 2, 10] {
        let expected = buffer_num as f32;
        let sound = dx.load_sound_mem_base(&path, buffer_num).unwrap();
        assert_eq!(layers(&sound), expected);
        let sound = dx
            .load_sound_mem_by_mem_image_base(&image, buffer_num)
            .unwrap();
        assert_eq!(layers(&sound), expected);
        let sound = dx.duplicate_sound_mem(&sound, buffer_num).unwrap();
        assert_eq!(layers(&sound), expected);
    }
    let sound = dx.load_sound_mem(&path).unwrap();
    for buffer_num in [0, 11, usize::MAX] {
        assert_invalid_argument(dx.load_sound_mem_base(&path, buffer_num), "buffer_num");
        assert_invalid_argument(
            dx.load_sound_mem_by_mem_image_base(&image, buffer_num),
            "buffer_num",
        );
        assert_invalid_argument(dx.duplicate_sound_mem(&sound, buffer_num), "buffer_num");
    }
}

#[test]
fn 標本だけのデータから作る() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let format = SoundFormat::new(44100, 2, SampleFormat::U8);
    let sound = dx
        .load_sound_mem_by_mem_image2(&[128, 129, 0, 255, 7], format)
        .unwrap();
    assert_eq!(dx.sound_total_sample(&sound), Ok(2));
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_eq!(
        next(&output),
        [[0.0, 256.0], [-32768.0, 127.0 * 256.0], [0.0, 0.0]]
    );
    // 重ねて再生できない。
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    assert_eq!(next(&output), [[0.0, 256.0]]);
    let format = SoundFormat::new(0, 1, SampleFormat::U8);
    assert_eq!(
        data_error(dx.load_sound_mem_by_mem_image2(&[], format)),
        SoundDataError::UnsupportedFormat {
            channels: 1,
            samples_per_sec: 0
        }
    );
}

#[test]
fn 前奏とループ部を続けて再生する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let dir = TempDir::new("intro");
    // ファイルに書かれた範囲と、読み込みのときの設定は使わない。
    let intro = wav(44100, 1, &[1, 2], Some((0, 1)));
    let repeat = wav(44100, 1, &[3, 4, 5], Some((0, 1)));
    dx.set_create_sound_loop_area_sample_pos(Some(0..1))
        .unwrap();
    let from_file = dx
        .load_sound_mem2(dir.write("a.wav", &intro), dir.write("b.wav", &repeat))
        .unwrap();
    let from_memory = dx.load_sound_mem2_by_mem_image(&intro, &repeat).unwrap();
    for sound in [from_file, from_memory] {
        assert_eq!(dx.sound_total_sample(&sound), Ok(5));
        dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
        assert_next(&output, [1.0, 2.0, 3.0, 4.0, 5.0, 3.0, 4.0, 5.0, 3.0]);
        dx.stop_sound_mem(&sound, false).unwrap();
    }
    let other = wav(22050, 1, &[1], None);
    assert_eq!(
        data_error(dx.load_sound_mem2_by_mem_image(&intro, &other)),
        SoundDataError::FormatMismatch
    );
    assert_eq!(
        data_error(dx.load_sound_mem2(dir.0.join("a.wav"), dir.write("c.wav", &other))),
        SoundDataError::FormatMismatch
    );
}

#[test]
fn 埋め込んだリソースから読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new("resource");
    let file = dir.0.join("module.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &file).unwrap();
    let path = HSTRING::from(file.as_path());
    let image = mono(&[5, 6]);
    // SAFETY: 名前と種類は終端付きの文字列で、データは呼び出しの間有効である。
    unsafe {
        let update = BeginUpdateResourceW(&path, true).unwrap();
        let address = image.as_ptr().cast::<c_void>();
        let size = image.len() as u32;
        UpdateResourceW(update, w!("WAVE"), w!("SHOT"), 0, Some(address), size).unwrap();
        EndUpdateResourceW(update, false).unwrap();
    }
    // SAFETY: データとして読むだけで、コードは実行しない。`dx`を破棄した後に解放する。
    unsafe {
        let module = LoadLibraryExW(&path, None, LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE).unwrap();
        let (dx, output) = manual();
        dx.set_resource_module(Some(module));
        let sound = dx.load_sound_mem_by_resource("SHOT", "WAVE", 1).unwrap();
        dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
        assert_next(&output, [5.0, 6.0, 0.0]);
        let twice = dx.load_sound_mem_by_resource("SHOT", "WAVE", 2).unwrap();
        for _ in 0..3 {
            dx.play_sound_mem(&twice, PlayType::Back, true).unwrap();
        }
        assert_next(&output, [10.0, 12.0, 0.0]);
        assert_invalid_argument(
            dx.load_sound_mem_by_resource("SHOT", "WAVE", 0),
            "buffer_num",
        );
        assert!(matches!(
            dx.load_sound_mem_by_resource("NONE", "WAVE", 1),
            Err(Error::System(_))
        ));
        drop(dx);
        FreeLibrary(module).unwrap();
    }
}

#[test]
fn 複製した音は独立している() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = dx
        .load_sound_mem_by_mem_image(&mono(&[100, 200, 300]))
        .unwrap();
    dx.set_loop_area_sample_pos_sound_mem(Some(0..2), &sound)
        .unwrap();
    dx.set_volume_sound_mem(8000, &sound).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    let copy = dx.duplicate_sound_mem(&sound, 1).unwrap();
    assert_eq!(dx.check_sound_mem(&copy), Ok(false));
    assert_eq!(dx.volume_sound_mem(&copy), Ok(10000));
    assert_eq!(dx.loop_area_sample_pos_sound_mem(&copy), Ok(area(0, 2)));
    // 元の音を破棄しても使える。
    drop(sound);
    dx.play_sound_mem(&copy, PlayType::Back, true).unwrap();
    assert_next(&output, [100.0, 200.0, 100.0]);
    // 読み込みのときの設定は、複製に影響しない。
    let range = |sound: &Sound| dx.loop_area_sample_pos_sound_mem(sound).unwrap();
    dx.set_create_sound_loop_area_sample_pos(Some(1..2))
        .unwrap();
    assert_eq!(
        range(&dx.duplicate_sound_mem(&copy, 1).unwrap()),
        area(0, 2)
    );
    dx.set_create_sound_ignore_loop_area_info(true);
    assert_eq!(
        range(&dx.duplicate_sound_mem(&copy, 1).unwrap()),
        area(0, 2)
    );
}

/// メモリの中のファイルを返す。
struct Files(Vec<(&'static str, Vec<u8>)>);

impl StreamFunction for Files {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        if path == Path::new("denied_loop.txt") {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let file = self.0.iter().find(|(name, _)| path == Path::new(name));
        let (_, bytes) = file.ok_or(ErrorKind::NotFound)?;
        Ok(Box::new(Cursor::new(bytes.clone())))
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        Err(ErrorKind::Unsupported.into())
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        Err(ErrorKind::Unsupported.into())
    }
}

#[test]
fn 決まった順にループ範囲を選ぶ() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let image = wav(1000, 1, &[0; 100], Some((10, 19)));
    dx.change_stream_function(Some(Arc::new(Files(vec![
        ("plain.wav", wav(1000, 1, &[0; 100], None)),
        ("chunk.wav", image.clone()),
        ("text.wav", image.clone()),
        ("text_loop.txt", b"LOOPSTART=30 LOOPLENGTH=10".to_vec()),
    ]))));
    let load = |name: &str| {
        let sound = dx.load_sound_mem(name).unwrap();
        dx.loop_area_sample_pos_sound_mem(&sound).unwrap()
    };
    let load_image = || {
        let sound = dx.load_sound_mem_by_mem_image(&image).unwrap();
        dx.loop_area_sample_pos_sound_mem(&sound).unwrap()
    };
    assert_eq!(load("plain.wav"), LoopArea::default());
    // `smpl`の終わりの位置のサンプルも、範囲に含む。
    assert_eq!(load("chunk.wav"), area(10, 20));
    assert_eq!(load("text.wav"), area(30, 40));
    assert_eq!(load_image(), area(10, 20));
    // 終わりが音の長さを超えていれば、音の終わりまでとする。
    let sound = dx
        .load_sound_mem_by_mem_image(&wav(1000, 1, &[0; 100], Some((10, 100))))
        .unwrap();
    assert_eq!(dx.loop_area_sample_pos_sound_mem(&sound), Ok(area(10, 100)));

    dx.set_create_sound_loop_area_sample_pos(Some(5..6))
        .unwrap();
    for name in ["plain.wav", "chunk.wav", "text.wav"] {
        assert_eq!(load(name), area(5, 6));
    }
    assert_eq!(load_image(), area(5, 6));
    let format = SoundFormat::new(1000, 1, SampleFormat::U8);
    let sound = dx.load_sound_mem_by_mem_image2(&[0; 10], format).unwrap();
    assert_eq!(dx.loop_area_sample_pos_sound_mem(&sound), Ok(area(5, 6)));

    dx.set_create_sound_ignore_loop_area_info(true);
    assert!(dx.create_sound_ignore_loop_area_info());
    assert_eq!(load("text.wav"), LoopArea::default());
    assert_eq!(load_image(), LoopArea::default());
    dx.set_create_sound_ignore_loop_area_info(false);
    assert!(!dx.create_sound_ignore_loop_area_info());

    dx.set_create_sound_loop_area_sample_pos(None).unwrap();
    assert_eq!(load("text.wav"), area(30, 40));
}

#[test]
fn ループ範囲の設定を確かめる() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    assert_eq!(dx.create_sound_loop_area_time_pos(), None);
    assert_eq!(dx.create_sound_loop_area_sample_pos(), None);
    assert!(!dx.create_sound_ignore_loop_area_info());

    // 2つの単位の設定は、後のほうだけが有効になる。
    dx.set_create_sound_loop_area_sample_pos(Some(1..2))
        .unwrap();
    dx.set_create_sound_loop_area_time_pos(Some(10..20))
        .unwrap();
    assert_eq!(dx.create_sound_loop_area_time_pos(), Some(10..20));
    assert_eq!(dx.create_sound_loop_area_sample_pos(), None);
    // 2000Hzなので、1ミリ秒は2サンプル。
    let image = wav(2000, 1, &[0; 100], None);
    let sound = dx.load_sound_mem_by_mem_image(&image).unwrap();
    assert_eq!(dx.loop_area_sample_pos_sound_mem(&sound), Ok(area(20, 40)));

    dx.set_create_sound_loop_area_sample_pos(Some(3..101))
        .unwrap();
    assert_eq!(dx.create_sound_loop_area_time_pos(), None);
    assert_eq!(dx.create_sound_loop_area_sample_pos(), Some(3..101));
    let before = sound_count(&dx);
    assert_eq!(
        data_error(dx.load_sound_mem_by_mem_image(&image)),
        SoundDataError::PositionOutOfRange {
            position: 101,
            total: 100
        }
    );
    // 失敗した読み込みの音は残らない。
    assert_eq!(sound_count(&dx), before);

    for (start, end) in [(5, 5), (6, 5)] {
        let error = SoundDataError::EmptyLoopArea { start, end };
        assert_eq!(
            data_error(dx.set_create_sound_loop_area_sample_pos(Some(start..end))),
            error
        );
        assert_eq!(
            data_error(dx.set_create_sound_loop_area_time_pos(Some(start..end))),
            error
        );
    }
    assert_eq!(dx.create_sound_loop_area_sample_pos(), Some(3..101));
    dx.set_create_sound_loop_area_time_pos(None).unwrap();
    assert_eq!(dx.create_sound_loop_area_sample_pos(), None);
}

#[test]
fn ループ範囲のテキストの失敗を返す() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let image = mono(&[0; 10]);
    dx.change_stream_function(Some(Arc::new(Files(vec![
        ("broken.wav", image.clone()),
        ("broken_loop.txt", b"LOOPSTART".to_vec()),
        ("long.wav", image.clone()),
        ("long_loop.txt", b"LOOPSTART=0 LOOPEND=11".to_vec()),
        ("denied.wav", image),
    ]))));
    assert_eq!(
        data_error(dx.load_sound_mem("broken.wav")),
        SoundDataError::InvalidLoopText
    );
    assert_eq!(
        data_error(dx.load_sound_mem("long.wav")),
        SoundDataError::PositionOutOfRange {
            position: 11,
            total: 10
        }
    );
    assert!(matches!(
        dx.load_sound_mem("denied.wav"),
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));
    // 使わないテキストは、開かない。
    dx.set_create_sound_ignore_loop_area_info(true);
    dx.load_sound_mem("broken.wav").unwrap();
    dx.set_create_sound_ignore_loop_area_info(false);
    dx.set_create_sound_loop_area_sample_pos(Some(0..1))
        .unwrap();
    dx.load_sound_mem("denied.wav").unwrap();
}

#[test]
fn 使わない読み込み処理を設定する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    assert_eq!(dx.disable_read_sound_function_mask(), []);
    let image = mono(&[1]);
    dx.set_disable_read_sound_function_mask(&[ReadSoundFunction::Pcm]);
    assert_eq!(
        dx.disable_read_sound_function_mask(),
        [ReadSoundFunction::Pcm]
    );
    assert_eq!(
        data_error(dx.load_sound_mem_by_mem_image(&image)),
        SoundDataError::UnknownFileFormat
    );
    assert_eq!(
        data_error(dx.load_sound_mem2_by_mem_image(&image, &image)),
        SoundDataError::UnknownFileFormat
    );
    let dir = TempDir::new("disabled");
    let path = dir.write("a.wav", &image);
    assert_eq!(
        data_error(dx.load_sound_mem2(&path, &path)),
        SoundDataError::UnknownFileFormat
    );
    // 使わない処理の形式だけを読めなくなる。
    dx.load_sound_mem_by_mem_image(OGG).unwrap();
    dx.set_disable_read_sound_function_mask(&[ReadSoundFunction::Ogg]);
    dx.load_sound_mem_by_mem_image(&image).unwrap();
    assert_eq!(
        data_error(dx.load_sound_mem_by_mem_image(OGG)),
        SoundDataError::UnknownFileFormat
    );
    dx.set_disable_read_sound_function_mask(&[ReadSoundFunction::Ogg, ReadSoundFunction::Pcm]);
    for image in [&image, OGG] {
        assert_eq!(
            data_error(dx.load_sound_mem_by_mem_image(image)),
            SoundDataError::UnknownFileFormat
        );
    }
    dx.set_disable_read_sound_function_mask(&[]);
    dx.load_sound_mem_by_mem_image(&image).unwrap();
    dx.load_sound_mem_by_mem_image(OGG).unwrap();
}

// Ogg Vorbis

/// 44100Hzのステレオで、長さは9000サンプル。ループ範囲は、1000から2000サンプル。
/// 復号の正しさは、`dxrust-codec`の試験で確かめている。
const OGG: &[u8] = include_bytes!("../../dxrust-codec/tests/data/vorbis/stereo.ogg");
/// `OGG`を公式のライブラリで復号した標本。
const OGG_SAMPLES: &[u8] = include_bytes!("../../dxrust-codec/tests/data/vorbis/stereo.f32");

/// `start`番目からの標本が、次の1ブロックに出ることを確かめる。
#[track_caller]
fn assert_next_ogg(output: &ManualSoundOutput, start: usize) {
    let expected = OGG_SAMPLES.as_chunks::<4>().0;
    let expected = expected[start * 2..].as_chunks::<2>().0;
    let block = output.render(1);
    assert_eq!(block.len(), BLOCK);
    for (index, (actual, expected)) in block.iter().zip(expected).enumerate() {
        for (actual, expected) in actual.iter().zip(expected) {
            // 16ビットに丸めるため、最小の差の半分までずれる。残りは復号の誤差。
            let error = (actual - f32::from_le_bytes(*expected)).abs() * 32768.0;
            assert!(error <= 0.75, "{index}: {error}");
        }
    }
}

#[test]
fn oggを読み込んで再生する() {
    let _lock = common::lock();
    let dir = TempDir::new("ogg");
    let path = dir.write("曲.ogg", OGG);
    let (dx, output) = manual();
    for sound in [
        dx.load_sound_mem(&path).unwrap(),
        dx.load_sound_mem_by_mem_image(OGG).unwrap(),
    ] {
        assert_eq!(dx.sound_total_sample(&sound), Ok(9000));
        assert_eq!(
            dx.loop_area_sample_pos_sound_mem(&sound),
            Ok(area(1000, 3000))
        );
        dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
        assert_next_ogg(&output, 0);
        assert_next_ogg(&output, BLOCK);
        dx.set_current_position_sound_mem(3000 - BLOCK as u64, &sound)
            .unwrap();
        dx.play_sound_mem(&sound, PlayType::Loop, false).unwrap();
        assert_next_ogg(&output, 3000 - BLOCK);
        assert_next_ogg(&output, 1000);
        dx.stop_sound_mem(&sound, true).unwrap();
        output.render(1);
    }
    // テキストの範囲を、コメントの範囲より優先する。
    dir.write("曲_loop.txt", b"LOOPSTART=5,LOOPEND=50");
    let sound = dx.load_sound_mem(&path).unwrap();
    assert_eq!(dx.loop_area_sample_pos_sound_mem(&sound), Ok(area(5, 50)));
    let sound = dx.load_soft_sound(&path).unwrap();
    assert_eq!(
        sound.format(),
        SoundFormat::new(44100, 2, SampleFormat::I16)
    );
    assert_eq!(sound.sample_num(), 9000);
    // 壊れたファイルや対応しないファイルでは、形式に応じて、理由の分かるエラーを返す。
    let mut broken = mono(&[1]);
    broken[36..40].copy_from_slice(b"none");
    assert!(matches!(
        data_error(dx.load_sound_mem_by_mem_image(&broken)),
        SoundDataError::InvalidWav { .. }
    ));
    let mut unsupported = mono(&[1]);
    unsupported[20] = 2;
    assert_eq!(
        data_error(dx.load_sound_mem_by_mem_image(&unsupported)),
        SoundDataError::UnsupportedSampleFormat {
            format_tag: 2,
            bits_per_sample: 16
        }
    );
    assert!(matches!(
        data_error(dx.load_sound_mem_by_mem_image(&OGG[..1000])),
        SoundDataError::InvalidOgg { .. }
    ));
}

#[test]
fn oggのコメントを読む() {
    let _lock = common::lock();
    let dir = TempDir::new("ogg_comment");
    let (dx, _output) = manual();
    let comment = |name: &str, comment: &str| OggComment {
        name: name.to_owned(),
        comment: comment.to_owned(),
    };
    assert_eq!(
        dx.ogg_comments(dir.write("曲.ogg", OGG)),
        Ok(vec![
            comment("TITLE", "試験"),
            comment("LOOPSTART", "1000"),
            comment("LOOPLENGTH", "2000"),
        ])
    );
    assert!(matches!(
        dx.ogg_comments(dir.0.join("none.ogg")),
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));
    assert_eq!(
        data_error(dx.ogg_comments(dir.write("a.wav", &mono(&[1])))),
        SoundDataError::UnknownFileFormat
    );
    assert!(matches!(
        data_error(dx.ogg_comments(dir.write("short.ogg", &OGG[..1000]))),
        SoundDataError::InvalidOgg { .. }
    ));
}

// 再生

#[test]
fn 続きからの再生と停止() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let samples: Vec<i16> = (0..2 * BLOCK as i16).collect();
    let sound = dx.load_sound_mem_by_mem_image(&mono(&samples)).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_next(&output, [0.0, 1.0]);
    dx.stop_sound_mem(&sound, false).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    assert_next(&output, [0.0, 0.0]);
    dx.play_sound_mem(&sound, PlayType::Back, false).unwrap();
    assert_next(&output, [441.0, 442.0]);
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_next(&output, [0.0, 1.0]);
}

#[test]
fn 今の周回の終わりで止める() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = dx
        .load_sound_mem_by_mem_image(&mono(&[1; BLOCK + 2]))
        .unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    output.render(1);
    dx.stop_sound_mem(&sound, true).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
    assert_next(&output, [1.0, 1.0, 0.0]);
}

/// 別のスレッドで、出力先に音を受け取らせ続ける。
struct Pump {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Pump {
    fn start(output: &ManualSoundOutput) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let (output, stop) = (output.clone(), Arc::clone(&stop));
            move || {
                while !stop.load(Ordering::Relaxed) {
                    if output.is_open() {
                        output.render(1);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Pump {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap();
    }
}

#[test]
fn 終わるまで待つ再生() {
    let _lock = common::lock();
    let output = ManualSoundOutput::default();
    let dx = output
        .apply(common::builder().not_draw(true))
        .init()
        .unwrap();
    let sound = dx
        .load_sound_mem_by_mem_image(&mono(&[1; 10 * BLOCK]))
        .unwrap();
    // 待つ間も、メッセージを処理する。
    let received = std::rc::Rc::new(std::cell::Cell::new(false));
    set_message_hook(&dx, {
        let received = received.clone();
        move |message, _| received.set(received.get() || message == WM_APP)
    });
    common::post(&dx, WM_APP, 0);
    let pump = Pump::start(&output);
    dx.play_sound_mem(&sound, PlayType::Normal, true).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    assert_eq!(dx.current_position_sound_mem(&sound), Ok(10 * BLOCK as u64));
    assert!(received.get());
    drop(pump);

    // ウィンドウが閉じられたら、再生を続けたまま戻る。
    common::post(&dx, WM_CLOSE, 0);
    dx.play_sound_mem(&sound, PlayType::Normal, true).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
}

#[test]
fn ウィンドウが非アクティブの間は再生を止める() {
    let _lock = common::lock();
    let output = ManualSoundOutput::default();
    let dx = output
        .apply(common::builder().not_draw(true))
        .init()
        .unwrap();
    let samples: Vec<i16> = (0..70 * BLOCK as i16).collect();
    let sound = dx.load_sound_mem_by_mem_image(&mono(&samples)).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_next(&output, [0.0]);

    // 常に実行する設定では、止めない。
    common::post(&dx, WM_ACTIVATE, 0);
    dx.process_message().unwrap();
    assert_next(&output, [441.0]);

    dx.set_always_run_flag(false);
    let last = send_after_pause(&dx, &output, WM_ACTIVATE, 1, 881.0);
    assert_eq!(dx.process_message(), Ok(true));
    let last = last.join().unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
    // 止めた位置の続きから鳴る。
    assert_next(&output, [last + 1.0]);
}

/// 音が止まるまで1ブロックずつ受け取り、止まったら`dx`のウィンドウにメッセージを送る。
///
/// 止まる前の最後の標本を返す。`last`は、これまでに受け取った最後の標本。
fn send_after_pause(
    dx: &Dx,
    output: &ManualSoundOutput,
    message: u32,
    wparam: usize,
    mut last: f32,
) -> JoinHandle<f32> {
    let post = common::poster(dx, message, wparam);
    let output = output.clone();
    std::thread::spawn(move || {
        loop {
            let block = output.render(1);
            if block.iter().all(|frame| *frame == [0.0; 2]) {
                break;
            }
            last = block[BLOCK - 1][0] * 32768.0;
            std::thread::sleep(Duration::from_millis(20));
        }
        post();
        last
    })
}

#[test]
fn 非アクティブのまま終了しても音は止まらない() {
    let _lock = common::lock();
    let output = ManualSoundOutput::default();
    let dx = output
        .apply(common::builder().not_draw(true))
        .init()
        .unwrap();
    let samples: Vec<i16> = (0..70 * BLOCK as i16).collect();
    let sound = dx.load_sound_mem_by_mem_image(&mono(&samples)).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    dx.set_always_run_flag(false);
    common::post(&dx, WM_ACTIVATE, 0);
    let last = send_after_pause(&dx, &output, WM_CLOSE, 0, -1.0);
    assert_eq!(dx.process_message(), Ok(false));
    let last = last.join().unwrap();
    assert_next(&output, [last + 1.0]);
}

#[test]
fn 最後のハンドルを破棄すると止まる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = dx.load_sound_mem_by_mem_image(&mono(&[1; 1000])).unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    let clone = sound.clone();
    drop(sound);
    assert_next(&output, [1.0]);
    assert_eq!(dx.check_sound_mem(&clone), Ok(true));
    drop(clone);
    assert_eq!(sound_count(&dx), 0);
    assert_next(&output, [0.0]);
}

#[test]
fn 再生が終わるまで破棄を遅らせる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let image = mono(&[1; BLOCK + 1]);
    let sound = dx.load_sound_mem_by_mem_image(&image).unwrap();
    dx.set_play_finish_delete_sound_mem(true, &sound).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    drop(sound);
    assert_eq!(sound_count(&dx), 1);
    assert_next(&output, [1.0]);
    assert_next(&output, [1.0, 0.0]);
    assert_eq!(sound_count(&dx), 0);

    let sound = dx.load_sound_mem_by_mem_image(&image).unwrap();
    dx.set_play_finish_delete_sound_mem(true, &sound).unwrap();
    dx.set_play_finish_delete_sound_mem(false, &sound).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    drop(sound);
    assert_eq!(sound_count(&dx), 0);
}

#[test]
fn すべての音を止める() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let dir = TempDir::new("init");
    let image = mono(&[1; 10]);
    let sound = dx.load_sound_mem_by_mem_image(&image).unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    dx.play_sound_file(dir.write("a.wav", &image), PlayType::Loop)
        .unwrap();
    assert_next(&output, [2.0]);
    dx.init_sound_mem();
    assert_next(&output, [0.0]);
    assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    assert_eq!(dx.check_sound_file(), Ok(false));
    assert_eq!(sound_count(&dx), 1);
    // 止めた音は、また再生できる。
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    assert_next(&output, [1.0]);
}

#[test]
fn ハンドルなしの再生方法を選ぶ() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let dir = TempDir::new("types");
    let path = dir.write("a.wav", &mono(&[1; 10]));
    dx.play_sound_file(&path, PlayType::Loop).unwrap();
    output.render(1);
    // 1ブロックより短い音が、次のブロックでも鳴っている。
    assert_next(&output, [1.0]);
    let pump = Pump::start(&output);
    dx.play_sound_file(&path, PlayType::Normal).unwrap();
    assert_eq!(dx.check_sound_file(), Ok(false));
    drop(pump);
}

#[test]
fn ハンドルなしで再生する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let dir = TempDir::new("file");
    // 再生した音がなければ、何もしない。
    assert_eq!(dx.check_sound_file(), Ok(false));
    dx.stop_sound_file().unwrap();
    dx.set_volume_sound_file(0).unwrap();

    let first = dir.write("a.wav", &mono(&[1000; 10]));
    dx.play_sound_file(dir.write("b.wav", &mono(&[1; 2])), PlayType::Back)
        .unwrap();
    assert_next(&output, [1.0, 1.0, 0.0]);
    dx.play_sound_file(&first, PlayType::Loop).unwrap();
    assert_eq!(dx.check_sound_file(), Ok(true));
    dx.set_volume_sound_file(8000).unwrap();
    assert_next(&output, [100.0]);
    // 前の音は止める。
    let second = dir.write("b.wav", &mono(&[2000; BLOCK + 1]));
    dx.play_sound_file(&second, PlayType::Back).unwrap();
    assert_eq!(sound_count(&dx), 1);
    assert_next(&output, [2000.0]);
    dx.stop_sound_file().unwrap();
    assert_eq!(dx.check_sound_file(), Ok(false));
    assert_next(&output, [0.0]);
    // 読み込みに失敗しても、前の音は残らない。
    dx.play_sound_file(&second, PlayType::Loop).unwrap();
    assert!(
        dx.play_sound_file(dir.0.join("none.wav"), PlayType::Back)
            .is_err()
    );
    assert_eq!(dx.check_sound_file(), Ok(false));
    assert_eq!(sound_count(&dx), 0);
}

// 音量、パン、周波数

#[test]
fn 音量を設定する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = dx.load_sound_mem_by_mem_image(&mono(&[10000; 10])).unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    assert_eq!(dx.volume_sound_mem(&sound), Ok(10000));
    assert_eq!(dx.volume_sound_mem2(&sound), Ok(255));
    // (音量, 取得する値, 標本)。100分の2000デシベルで10倍になる。
    for (volume, get, sample) in [
        (0, 0, 0.0),
        (6000, 6000, 100.0),
        (8000, 8000, 1000.0),
        (12000, 12000, 100_000.0),
        (20001, 20000, 1e9),
    ] {
        dx.set_volume_sound_mem(volume, &sound).unwrap();
        assert_eq!(dx.volume_sound_mem(&sound), Ok(get));
        let [[left, right]] = next(&output);
        assert_eq!(left, right);
        assert!((left - sample).abs() <= sample * 1e-5, "{volume}: {left}");
    }
    // 5000 * log10(v / 255)
    for (volume, get) in [(0, 0), (64, 6999), (128, 8504), (255, 10000), (510, 11505)] {
        dx.change_volume_sound_mem(volume, &sound).unwrap();
        assert_eq!(dx.volume_sound_mem(&sound), Ok(get), "{volume}");
        assert_eq!(dx.volume_sound_mem2(&sound), Ok(volume));
    }
    dx.change_channel_volume_sound_mem(0, 128, &sound).unwrap();
    assert_eq!(dx.volume_sound_mem(&sound), Ok(8504));
    // 1000 * log10(v / 255)
    dx.set_use_old_volume_calc_flag(true);
    dx.change_volume_sound_mem(128, &sound).unwrap();
    assert_eq!(dx.volume_sound_mem(&sound), Ok(9701));
    assert_eq!(dx.volume_sound_mem2(&sound), Ok(128));
    dx.set_volume_sound_mem(10000, &sound).unwrap();
    dx.change_channel_volume_sound_mem(0, 128, &sound).unwrap();
    assert_eq!(dx.volume_sound_mem(&sound), Ok(9701));
    dx.set_use_old_volume_calc_flag(false);
    dx.change_volume_sound_mem(128, &sound).unwrap();
    assert_eq!(dx.volume_sound_mem(&sound), Ok(8504));
}

#[test]
fn チャンネルごとに音量を設定する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = dx
        .load_sound_mem_by_mem_image_base(&wav(44100, 2, &[10000; 20], None), 1)
        .unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    let assert_levels = |left: f32, right: f32| {
        let [[l, r]] = next(&output);
        assert!(
            (l - left).abs() < 0.1 && (r - right).abs() < 0.1,
            "{l}, {r}"
        );
    };
    dx.set_channel_volume_sound_mem(1, 8000, &sound).unwrap();
    assert_eq!(dx.channel_volume_sound_mem(0, &sound), Ok(10000));
    assert_eq!(dx.channel_volume_sound_mem(1, &sound), Ok(8000));
    assert_levels(10000.0, 1000.0);
    dx.change_channel_volume_sound_mem(0, 0, &sound).unwrap();
    assert_eq!(dx.channel_volume_sound_mem2(0, &sound), Ok(0));
    // 10の(-2000 / 5000)乗の255倍は、101.5
    assert_eq!(dx.channel_volume_sound_mem2(1, &sound), Ok(102));
    assert_levels(0.0, 1000.0);

    dx.set_next_play_channel_volume_sound_mem(0, 6000, &sound)
        .unwrap();
    dx.change_next_play_channel_volume_sound_mem(1, 255, &sound)
        .unwrap();
    assert_levels(0.0, 1000.0);
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    assert_levels(100.0, 10000.0);
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    assert_levels(0.0, 1000.0);

    let error = SoundDataError::ChannelNotFound {
        channel: 2,
        channels: 2,
    };
    for result in [
        dx.set_channel_volume_sound_mem(2, 0, &sound),
        dx.change_channel_volume_sound_mem(2, 0, &sound),
        dx.set_next_play_channel_volume_sound_mem(2, 0, &sound),
        dx.change_next_play_channel_volume_sound_mem(2, 0, &sound),
        dx.channel_volume_sound_mem(2, &sound).map(drop),
        dx.channel_volume_sound_mem2(2, &sound).map(drop),
    ] {
        assert_eq!(data_error(result), error);
    }
}

#[test]
fn パンを設定する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = dx.load_sound_mem_by_mem_image(&mono(&[10000; 10])).unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    for (pan, get, levels) in [
        (0, 0, [10000.0, 10000.0]),
        (2000, 2000, [1000.0, 10000.0]),
        (-4000, -4000, [10000.0, 100.0]),
        (10001, 10000, [0.0, 10000.0]),
        (i32::MIN, -10000, [10000.0, 0.0]),
    ] {
        dx.set_pan_sound_mem(pan, &sound).unwrap();
        assert_eq!(dx.pan_sound_mem(&sound), Ok(get));
        let [[left, right]] = next(&output);
        assert!(
            (left - levels[0]).abs() < 0.1 && (right - levels[1]).abs() < 0.1,
            "{pan}: {left}, {right}"
        );
    }
    // -5000 * log10((255 - |v|) / 255)
    for (pan, get) in [
        (0, 0),
        (127, 1496),
        (-127, -1496),
        (255, 10000),
        (-999, -10000),
    ] {
        dx.change_pan_sound_mem(pan, &sound).unwrap();
        assert_eq!(dx.pan_sound_mem(&sound), Ok(get), "{pan}");
    }
    dx.set_use_old_volume_calc_flag(true);
    dx.change_pan_sound_mem(127, &sound).unwrap();
    assert_eq!(dx.pan_sound_mem(&sound), Ok(299));
}

#[test]
fn 周波数を設定する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let samples: Vec<i16> = (0..10000).collect();
    let sound = dx
        .load_sound_mem_by_mem_image(&wav(22050, 1, &samples, None))
        .unwrap();
    assert_eq!(dx.frequency_sound_mem(&sound), Ok(22050));
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_next(&output, [0.0, 0.5, 1.0]);
    dx.set_frequency_sound_mem(88200, &sound).unwrap();
    assert_eq!(dx.frequency_sound_mem(&sound), Ok(88200));
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    dx.stop_sound_mem(&sound, false).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_next(&output, [0.0, 2.0, 4.0]);
    dx.reset_frequency_sound_mem(&sound).unwrap();
    assert_eq!(dx.frequency_sound_mem(&sound), Ok(22050));
    assert_invalid_argument(dx.set_frequency_sound_mem(0, &sound), "frequency");
    assert_invalid_argument(dx.set_next_play_frequency_sound_mem(0, &sound), "frequency");
    assert_eq!(dx.frequency_sound_mem(&sound), Ok(22050));
}

#[test]
fn 次の再生だけ設定を変える() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let sound = dx.load_sound_mem_by_mem_image(&mono(&[1; 10])).unwrap();
    let state = || {
        (
            dx.volume_sound_mem(&sound).unwrap(),
            dx.pan_sound_mem(&sound).unwrap(),
            dx.frequency_sound_mem(&sound).unwrap(),
        )
    };
    let play = || dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    dx.set_next_play_volume_sound_mem(8000, &sound).unwrap();
    dx.set_next_play_pan_sound_mem(-20000, &sound).unwrap();
    dx.set_next_play_frequency_sound_mem(1000, &sound).unwrap();
    assert_eq!(state(), (10000, 0, 44100));
    play();
    assert_eq!(state(), (8000, -10000, 1000));
    play();
    assert_eq!(state(), (10000, 0, 44100));
    dx.change_next_play_volume_sound_mem(128, &sound).unwrap();
    dx.change_next_play_pan_sound_mem(127, &sound).unwrap();
    play();
    assert_eq!(state(), (8504, 1496, 44100));
    dx.set_use_old_volume_calc_flag(true);
    dx.change_next_play_volume_sound_mem(128, &sound).unwrap();
    dx.change_next_play_pan_sound_mem(127, &sound).unwrap();
    play();
    assert_eq!(state(), (9701, 299, 44100));
    dx.change_next_play_channel_volume_sound_mem(0, 128, &sound)
        .unwrap();
    play();
    assert_eq!(state(), (9701, 0, 44100));
    // `next_play`の付かない設定は、その後の再生にも残る。
    dx.set_volume_sound_mem(5000, &sound).unwrap();
    dx.set_pan_sound_mem(-300, &sound).unwrap();
    dx.set_frequency_sound_mem(2000, &sound).unwrap();
    play();
    play();
    assert_eq!(state(), (5000, -300, 2000));
}

// 位置とループ範囲

#[test]
fn 再生位置を設定して取得する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    // ミキサーが混ぜ終えた位置なら、時間の経過に左右されない。
    dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
    let samples: Vec<i16> = (0..4000).collect();
    let sound = dx
        .load_sound_mem_by_mem_image(&wav(44100, 2, &samples, None))
        .unwrap();
    assert_eq!(dx.sound_total_sample(&sound), Ok(2000));
    // 2000 * 1000 / 44100 = 45.35
    assert_eq!(dx.sound_total_time(&sound), Ok(45));
    let state = || {
        (
            dx.current_position_sound_mem(&sound).unwrap(),
            dx.sound_current_position(&sound).unwrap(),
            dx.sound_current_time(&sound).unwrap(),
        )
    };
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_eq!(state(), (0, 0, 0));
    output.render(1);
    assert_eq!(state(), (441, 1764, 10));

    dx.set_current_position_sound_mem(100, &sound).unwrap();
    assert_eq!(state(), (100, 400, 2));
    assert_eq!(next(&output), [[200.0, 201.0]]);
    // 端数のバイトは切り捨てる。
    dx.set_sound_current_position(403, &sound).unwrap();
    assert_eq!(state().0, 100);
    // 44100 * 3 / 1000 = 132.3
    dx.set_sound_current_time(3, &sound).unwrap();
    assert_eq!(state().0, 132);

    let error = |position| SoundDataError::PositionOutOfRange {
        position,
        total: 2000,
    };
    dx.set_current_position_sound_mem(1999, &sound).unwrap();
    assert_eq!(
        data_error(dx.set_current_position_sound_mem(2000, &sound)),
        error(2000)
    );
    dx.set_sound_current_position(7999, &sound).unwrap();
    assert_eq!(
        data_error(dx.set_sound_current_position(8000, &sound)),
        error(2000)
    );
    // 44100 * 46 / 1000 = 2028.6
    assert_eq!(
        data_error(dx.set_sound_current_time(46, &sound)),
        error(2028)
    );
    assert_eq!(state().0, 1999);
}

#[test]
fn 再生位置の数え方を選ぶ() {
    let _lock = common::lock();
    let (dx, output) = manual();
    assert_eq!(dx.sound_current_time_type(), SoundCurrentTimeType::LowLevel);
    let sound = dx
        .load_sound_mem_by_mem_image(&mono(&[0; 100 * BLOCK]))
        .unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    // 0.5秒分を一度に混ぜる。機器が再生し終えた位置は、時間に合わせて混ぜた位置に近付く。
    output.render(50);
    let mixed = 50 * BLOCK as u64;
    let mut previous = 0;
    let start = Instant::now();
    while previous < mixed {
        let position = dx.current_position_sound_mem(&sound).unwrap();
        assert!(
            (previous..=mixed).contains(&position),
            "{previous}, {position}"
        );
        previous = position;
        assert!(start.elapsed() < Duration::from_secs(30));
    }
    dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
    assert_eq!(dx.sound_current_time_type(), SoundCurrentTimeType::Soft);
    output.render(1);
    assert_eq!(
        dx.current_position_sound_mem(&sound),
        Ok(mixed + BLOCK as u64)
    );
}

#[test]
fn 機器が再生し終えた位置と混ぜ終えた位置を区別する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let short = dx.load_sound_mem_by_mem_image(&mono(&[0; 10])).unwrap();
    let long = dx
        .load_sound_mem_by_mem_image(&mono(&[0; 6000 * BLOCK]))
        .unwrap();
    // 機器は、受け取った60秒分の音を、まだ再生していない。
    output.set_delay(6000);
    output.render(3000);
    dx.play_sound_mem(&short, PlayType::Back, true).unwrap();
    dx.play_sound_mem(&long, PlayType::Back, true).unwrap();
    output.render(3000);
    let mixed = 3000 * BLOCK as u64;
    assert_eq!(dx.check_sound_mem(&short), Ok(true));
    // 60秒の遅れは位置の記録が残る長さを超えるため、残っている最も古い位置を返す。
    assert!(dx.current_position_sound_mem(&long).unwrap() < mixed);
    dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
    assert_eq!(dx.current_position_sound_mem(&long), Ok(mixed));

    // 機器がすべて再生し終えたことを知らせると、時間の経過を待たずに追い付く。
    dx.set_sound_current_time_type(SoundCurrentTimeType::LowLevel);
    output.set_delay(0);
    output.render(1);
    let start = Instant::now();
    while dx.check_sound_mem(&short).unwrap()
        || dx.current_position_sound_mem(&long).unwrap() < mixed
    {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn ループ範囲を設定する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let samples: Vec<i16> = (0..100).collect();
    let sound = dx
        .load_sound_mem_by_mem_image(&wav(2000, 1, &samples, None))
        .unwrap();
    let get = || dx.loop_area_sample_pos_sound_mem(&sound).unwrap();
    let get_time = || dx.loop_area_time_pos_sound_mem(&sound).unwrap();
    let part = |start, end| LoopArea { start, end };
    assert_eq!(get(), LoopArea::default());

    // 戻る位置と、範囲の終わりを別々に設定する。
    dx.set_loop_sample_pos_sound_mem(Some(3), &sound).unwrap();
    assert_eq!(get(), part(Some(3), None));
    dx.set_loop_start_sample_pos_sound_mem(Some(7), &sound)
        .unwrap();
    assert_eq!(get(), area(3, 7));
    // 3 / 2 = 1.5ミリ秒、7 / 2 = 3.5ミリ秒
    assert_eq!(get_time(), area(1, 3));
    dx.set_loop_sample_pos_sound_mem(None, &sound).unwrap();
    assert_eq!(get(), part(None, Some(7)));
    dx.set_loop_start_sample_pos_sound_mem(None, &sound)
        .unwrap();
    assert_eq!(get(), LoopArea::default());
    assert_eq!(get_time(), LoopArea::default());

    dx.set_loop_time_pos_sound_mem(Some(5), &sound).unwrap();
    dx.set_loop_start_time_pos_sound_mem(Some(20), &sound)
        .unwrap();
    assert_eq!(get(), area(10, 40));
    // 片側を変えても、もう片側は変わらない。
    dx.set_loop_time_pos_sound_mem(Some(6), &sound).unwrap();
    assert_eq!(get(), area(12, 40));
    dx.set_loop_time_pos_sound_mem(None, &sound).unwrap();
    assert_eq!(get(), part(None, Some(40)));
    dx.set_loop_start_time_pos_sound_mem(None, &sound).unwrap();
    assert_eq!(get(), LoopArea::default());

    dx.set_loop_area_time_pos_sound_mem(Some(5..50), &sound)
        .unwrap();
    assert_eq!(get(), area(10, 100));
    dx.set_loop_area_time_pos_sound_mem(None, &sound).unwrap();
    assert_eq!(get(), LoopArea::default());
    dx.set_loop_area_sample_pos_sound_mem(Some(1..3), &sound)
        .unwrap();
    assert_eq!(get(), area(1, 3));

    // 出力の周波数で再生すると、標本がそのまま出る。
    dx.set_frequency_sound_mem(44100, &sound).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_next(&output, [0.0, 1.0, 2.0, 1.0, 2.0, 1.0]);

    let total = 100;
    let out = |position| SoundDataError::PositionOutOfRange { position, total };
    let empty = |start, end| SoundDataError::EmptyLoopArea { start, end };
    for (result, error) in [
        (
            dx.set_loop_sample_pos_sound_mem(Some(100), &sound),
            out(100),
        ),
        (dx.set_loop_time_pos_sound_mem(Some(50), &sound), out(100)),
        (
            dx.set_loop_start_sample_pos_sound_mem(Some(101), &sound),
            out(101),
        ),
        (
            dx.set_loop_start_time_pos_sound_mem(Some(51), &sound),
            out(102),
        ),
        (
            dx.set_loop_area_sample_pos_sound_mem(Some(5..5), &sound),
            empty(5, 5),
        ),
        (
            dx.set_loop_area_time_pos_sound_mem(Some(Range { start: 6, end: 5 }), &sound),
            empty(12, 10),
        ),
        // 今の範囲は1から3まで。
        (
            dx.set_loop_sample_pos_sound_mem(Some(3), &sound),
            empty(3, 3),
        ),
        (
            dx.set_loop_start_sample_pos_sound_mem(Some(1), &sound),
            empty(1, 1),
        ),
    ] {
        assert_eq!(data_error(result), error);
        assert_eq!(get(), area(1, 3));
    }
    dx.set_loop_area_sample_pos_sound_mem(None, &sound).unwrap();
    assert_eq!(get(), LoopArea::default());
}

// 機器とハンドル

fn output_operation(result: Result<(), Error>) -> &'static str {
    match result {
        Err(Error::Sound(SoundError::OutputUnavailable(error))) => {
            assert!(error.code() < 0, "{error}");
            error.operation()
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn 機器がなくても読み込める() {
    let _lock = common::lock();
    let dx = use_missing_sound_device(common::builder().not_win(true))
        .init()
        .unwrap();
    let dir = TempDir::new("missing");
    let image = mono(&[1; 44100]);
    let sound = dx.load_sound_mem_by_mem_image(&image).unwrap();
    assert_eq!(dx.sound_total_time(&sound), Ok(1000));
    dx.set_volume_sound_mem(5000, &sound).unwrap();
    // 再生は、XAudio2が返した原因とともに失敗する。
    for play_type in [PlayType::Back, PlayType::Normal, PlayType::Loop] {
        // 機器のない環境では、エンジンの作成で失敗することもある。
        let operation = output_operation(dx.play_sound_mem(&sound, play_type, true));
        assert!(
            ["CreateMasteringVoice", "XAudio2Create"].contains(&operation),
            "{operation}"
        );
        assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    }
    output_operation(dx.play_sound_file(dir.write("a.wav", &image), PlayType::Back));
    dx.stop_sound_mem(&sound, false).unwrap();
    // 探し直しを待たずに終了する。
    let start = Instant::now();
    dx.end().unwrap();
    assert!(start.elapsed() < Duration::from_millis(900));
}

#[test]
fn 機器が外れてから戻るまで() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = dx
        .load_sound_mem_by_mem_image(&mono(&[1; 44100 / 5]))
        .unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    output.render(1);
    assert_eq!(output.opened(), 1);
    // 機器がない間も、時間に合わせて再生が進み、終わる。
    let start = Instant::now();
    output.disconnect();
    while dx.check_sound_mem(&sound).unwrap() {
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(start.elapsed() >= Duration::from_millis(150));
    let play = || dx.play_sound_mem(&sound, PlayType::Back, true);
    output_operation(play());
    output.reconnect();
    assert_eq!(output.opened(), 2);
    // 開いた後、使える状態になるまでには、わずかな時間がかかる。
    while play().is_err() {
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_next(&output, [1.0]);
}

#[test]
fn つなぎ直した後も再生位置が進む() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = dx
        .load_sound_mem_by_mem_image(&mono(&[0; 100 * BLOCK]))
        .unwrap();
    // 60秒分を混ぜておく。機器を開き直した後の再生済みの数は、0から数え直す。
    output.render(6000);
    output.disconnect();
    output.reconnect();
    let start = Instant::now();
    while dx.play_sound_mem(&sound, PlayType::Back, true).is_err() {
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(1));
    }
    output.render(10);
    let start = Instant::now();
    while dx.current_position_sound_mem(&sound).unwrap() < 10 * BLOCK as u64 {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn 初めから機器が使えなければ再生に失敗する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    output.disconnect();
    let sound = dx.load_sound_mem_by_mem_image(&mono(&[1; 10])).unwrap();
    for play_type in [PlayType::Back, PlayType::Normal, PlayType::Loop] {
        let result = dx.play_sound_mem(&sound, play_type, true);
        assert_eq!(output_operation(result), "機器を開く処理");
        assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    }
    assert_eq!(output.opened(), 0);
    // 使えるようになったら、自動で開く。
    output.reconnect();
    assert_eq!(output.opened(), 1);
}

#[test]
fn 終わるまで待つ間に機器が外れたら戻る() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = dx.load_sound_mem_by_mem_image(&mono(&[1; 10])).unwrap();
    dx.set_loop_sample_pos_sound_mem(Some(0), &sound).unwrap();
    let other = std::thread::spawn({
        let output = output.clone();
        move || {
            std::thread::sleep(Duration::from_millis(100));
            output.disconnect();
        }
    });
    output_operation(dx.play_sound_mem(&sound, PlayType::Normal, true));
    other.join().unwrap();
}

#[test]
fn 終了すると出力を閉じる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    // 音を使わなければ、機器を開かない。
    assert_eq!(output.opened(), 0);
    let sound = dx.load_sound_mem_by_mem_image(&mono(&[1; 10])).unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    output.render(1);
    assert!(output.is_open());
    dx.end().unwrap();
    assert!(!output.is_open());
    // `Dx`より後に破棄してもよい。
    drop(sound);
}

#[test]
fn 別のdxの音を拒否する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let sound = dx.load_sound_mem_by_mem_image(&mono(&[1; 10])).unwrap();
    drop(dx);
    let (dx, _output) = manual();
    let s = &sound;
    for (name, result) in [
        ("duplicate", dx.duplicate_sound_mem(s, 1).map(drop)),
        ("play", dx.play_sound_mem(s, PlayType::Back, true)),
        ("stop", dx.stop_sound_mem(s, false)),
        ("check", dx.check_sound_mem(s).map(drop)),
        ("finish", dx.set_play_finish_delete_sound_mem(true, s)),
        ("set_volume", dx.set_volume_sound_mem(0, s)),
        ("change_volume", dx.change_volume_sound_mem(0, s)),
        ("volume", dx.volume_sound_mem(s).map(drop)),
        ("volume2", dx.volume_sound_mem2(s).map(drop)),
        ("set_channel", dx.set_channel_volume_sound_mem(0, 0, s)),
        (
            "change_channel",
            dx.change_channel_volume_sound_mem(0, 0, s),
        ),
        ("channel", dx.channel_volume_sound_mem(0, s).map(drop)),
        ("channel2", dx.channel_volume_sound_mem2(0, s).map(drop)),
        ("next_volume", dx.set_next_play_volume_sound_mem(0, s)),
        ("change_next", dx.change_next_play_volume_sound_mem(0, s)),
        (
            "next_channel",
            dx.set_next_play_channel_volume_sound_mem(0, 0, s),
        ),
        (
            "change_next_channel",
            dx.change_next_play_channel_volume_sound_mem(0, 0, s),
        ),
        ("set_pan", dx.set_pan_sound_mem(0, s)),
        ("change_pan", dx.change_pan_sound_mem(0, s)),
        ("pan", dx.pan_sound_mem(s).map(drop)),
        ("next_pan", dx.set_next_play_pan_sound_mem(0, s)),
        ("change_next_pan", dx.change_next_play_pan_sound_mem(0, s)),
        ("set_frequency", dx.set_frequency_sound_mem(1, s)),
        ("frequency", dx.frequency_sound_mem(s).map(drop)),
        ("reset_frequency", dx.reset_frequency_sound_mem(s)),
        ("next_frequency", dx.set_next_play_frequency_sound_mem(1, s)),
        ("set_position", dx.set_current_position_sound_mem(0, s)),
        ("position", dx.current_position_sound_mem(s).map(drop)),
        ("set_byte", dx.set_sound_current_position(0, s)),
        ("byte", dx.sound_current_position(s).map(drop)),
        ("set_time", dx.set_sound_current_time(0, s)),
        ("time", dx.sound_current_time(s).map(drop)),
        ("total_sample", dx.sound_total_sample(s).map(drop)),
        ("total_time", dx.sound_total_time(s).map(drop)),
        ("loop_time", dx.set_loop_time_pos_sound_mem(None, s)),
        ("loop_sample", dx.set_loop_sample_pos_sound_mem(None, s)),
        (
            "loop_start_time",
            dx.set_loop_start_time_pos_sound_mem(None, s),
        ),
        (
            "loop_start_sample",
            dx.set_loop_start_sample_pos_sound_mem(None, s),
        ),
        ("area_time", dx.set_loop_area_time_pos_sound_mem(None, s)),
        (
            "get_area_time",
            dx.loop_area_time_pos_sound_mem(s).map(drop),
        ),
        (
            "area_sample",
            dx.set_loop_area_sample_pos_sound_mem(None, s),
        ),
        (
            "get_area_sample",
            dx.loop_area_sample_pos_sound_mem(s).map(drop),
        ),
    ] {
        assert_eq!(result, Err(Error::HandleOwnerMismatch), "{name}");
    }
}
