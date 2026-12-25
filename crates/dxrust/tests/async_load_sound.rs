//! 音、曲、動画の、非同期読み込みの試験。
//!
//! 別のスレッドで行わない関数と、同じ結果になることを確かめる。その関数の正しさは、分野ごとの試験で確かめている。

#![cfg(windows)]

mod common;

use std::{path::Path, sync::atomic::Ordering, thread, time::Duration};

use common::{
    TempDir,
    async_load::{CountOpened, Gate, Hold, failed, finish, result},
    movie::{self, Source},
    sound::{area, manual, mono, wav},
    sound_codec::{G711_MU, g711, ima_adpcm, ms_adpcm},
};
use dxrust::{
    AsyncLoadTask,
    Dx,
    Error,
    HandleType,
    LoopArea,
    Movie,
    Music,
    OpenMovieOptions,
    PlayType,
    ReadSoundFunction,
    SampleFormat,
    SoftSound,
    Sound,
    SoundDataType,
    SoundError,
    SoundFormat,
    testing::{
        ManualMidiOutput,
        ManualSoundOutput,
        music_sound,
        read_back_graph,
        set_movie_clock,
        wait_stream_sound,
    },
    windows::{Win32::Foundation::FreeLibrary, core::w},
};

const TYPES: [SoundDataType; 3] = [
    SoundDataType::MemNoPress,
    SoundDataType::MemPress,
    SoundDataType::File,
];

const OGG: &[u8] = include_bytes!("../../dxrust-codec/tests/data/vorbis/stereo.ogg");
const THEORA: &[u8] = include_bytes!("../../dxrust-codec/tests/data/theora/cropped.ogv");

/// 近くに同じ値がない標本。
fn samples(len: i16, scale: i16) -> Vec<i16> {
    (0..len).map(|i| i * scale - 9000).collect()
}

/// 長さ、ループ範囲、繰り返して再生した音。
#[track_caller]
fn state(dx: &Dx, output: &ManualSoundOutput, sound: &Sound) -> (u64, LoopArea, Vec<[f32; 2]>) {
    dx.play_sound_mem(sound, PlayType::Loop, true).unwrap();
    let mut frames = Vec::new();
    for _ in 0..30 {
        wait_stream_sound(dx, sound);
        frames.extend(output.render(1));
    }
    assert!(frames.iter().any(|frame| *frame != [0.0; 2]));
    dx.stop_sound_mem(sound, false).unwrap();
    (
        dx.sound_total_sample(sound).unwrap(),
        dx.loop_area_sample_pos_sound_mem(sound).unwrap(),
        frames,
    )
}

#[track_caller]
fn assert_same(dx: &Dx, output: &ManualSoundOutput, actual: &Sound, expected: &Sound) {
    let (actual, expected) = (state(dx, output, actual), state(dx, output, expected));
    assert_eq!((actual.0, &actual.1), (expected.0, &expected.1));
    assert!(actual.2 == expected.2, "音が違う");
}

/// 同じエラーになることを確かめる。
#[track_caller]
fn assert_same_error<T>(dx: &Dx, task: AsyncLoadTask<T>, expected: Result<T, Error>) {
    assert_eq!(
        finish(dx, task).map(drop),
        Err(expected.map(drop).unwrap_err())
    );
}

#[test]
fn 音を読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual();
    let load = dx.async_load();
    let wave = wav(44100, 1, &samples(2000, 7), Some((500, 1500)));
    let path = dir.write("a.wav", &wave);
    dir.write("a_loop.txt", b"LOOPSTART=100 LOOPEND=900");
    let ogg = dir.write("b.ogg", OGG);
    for data_type in TYPES {
        dx.set_create_sound_data_type(data_type);
        for path in [&path, &ogg] {
            let file = std::fs::read(path).unwrap();
            let expected = dx.load_sound_mem(path).unwrap();
            let actual = finish(&dx, load.load_sound_mem(path)).unwrap();
            assert_same(&dx, &output, &actual, &expected);
            let actual = finish(&dx, load.load_sound_mem_base(path, 1)).unwrap();
            assert_same(&dx, &output, &actual, &expected);
            let expected = dx.load_sound_mem_by_mem_image(&file).unwrap();
            let actual = finish(&dx, load.load_sound_mem_by_mem_image(&file[..])).unwrap();
            assert_same(&dx, &output, &actual, &expected);
            let actual = finish(&dx, load.load_sound_mem_by_mem_image_base(file, 1)).unwrap();
            assert_same(&dx, &output, &actual, &expected);
            // 種類は、設定ではなくファイルから決まる。
            let expected = dx.load_bgm(path).unwrap();
            let actual = finish(&dx, load.load_bgm(path)).unwrap();
            assert_same(&dx, &output, &actual, &expected);
        }
        let second = dir.write("c.wav", mono(&samples(1500, 11)));
        for (intro, repeat) in [(&path, &second), (&ogg, &ogg)] {
            let expected = dx.load_sound_mem2(intro, repeat).unwrap();
            let actual = finish(&dx, load.load_sound_mem2(intro, repeat)).unwrap();
            assert_same(&dx, &output, &actual, &expected);
            let [intro, repeat] = [intro, repeat].map(|path| std::fs::read(path).unwrap());
            let expected = dx.load_sound_mem2_by_mem_image(&intro, &repeat).unwrap();
            let actual = finish(&dx, load.load_sound_mem2_by_mem_image(intro, repeat));
            assert_same(&dx, &output, &actual.unwrap(), &expected);
        }
    }
    let format = SoundFormat {
        sample: SampleFormat::I16,
        channels: 1,
        samples_per_sec: 44100,
        channel_mask: 0,
    };
    let bytes: Vec<_> = samples(2000, 5)
        .into_iter()
        .flat_map(i16::to_le_bytes)
        .collect();
    let expected = dx.load_sound_mem_by_mem_image2(&bytes, format).unwrap();
    let actual = finish(&dx, load.load_sound_mem_by_mem_image2(bytes, format)).unwrap();
    assert_same(&dx, &output, &actual, &expected);
}

/// OSのコーデックも別のスレッドで使い、続きは音のスレッドで復号する。
#[test]
fn osのコーデックで音を読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual();
    let load = dx.async_load();
    let acm = [
        ReadSoundFunction::Pcm,
        ReadSoundFunction::Ogg,
        ReadSoundFunction::MediaFoundation,
    ];
    let media_foundation = [
        ReadSoundFunction::Pcm,
        ReadSoundFunction::Ogg,
        ReadSoundFunction::Acm,
    ];
    let compressed = [g711(G711_MU, 2, 5000), ima_adpcm(1, 20), ms_adpcm(2, 20)];
    let mut files = compressed
        .map(|sound| (sound.wav(None, Some((300, 2000))), &acm))
        .to_vec();
    // Media Foundationは、圧縮していないWAVファイルも読める。
    files.push((wav(44100, 2, &samples(8000, 3), None), &media_foundation));
    for (file, disabled) in files {
        let path = dir.write("a.wav", &file);
        dx.set_disable_read_sound_function_mask(disabled);
        for data_type in TYPES {
            dx.set_create_sound_data_type(data_type);
            let expected = dx.load_sound_mem(&path).unwrap();
            let gate = Gate::install(&dx, &[]);
            let actual = finish(&dx, load.load_sound_mem(&path)).unwrap();
            assert!(!gate.threads().contains(&thread::current().id()));
            dx.change_stream_function(None);
            assert_same(&dx, &output, &actual, &expected);
            let task = load.load_sound_mem_by_mem_image(&file[..]);
            assert_same(&dx, &output, &finish(&dx, task).unwrap(), &expected);
            let expected = dx.load_sound_mem2(&path, &path).unwrap();
            let actual = finish(&dx, load.load_sound_mem2(&path, &path)).unwrap();
            assert_same(&dx, &output, &actual, &expected);
            // 受け取る前に捨てる。
            drop(load.load_sound_mem(&path));
        }
        let expected = dx.load_soft_sound(&path).unwrap();
        let actual = finish(&dx, load.load_soft_sound(&path)).unwrap();
        assert_eq!(actual.format(), expected.format());
        assert_eq!(actual.data_image(), expected.data_image());
        let expected = dx.load_music_mem(&path).unwrap();
        let actual = finish(&dx, load.load_music_mem(&path)).unwrap();
        let sound = |music: &Music| music_sound(&dx, music).unwrap().unwrap();
        assert_same(&dx, &output, &sound(&actual), &sound(&expected));
    }
}

#[test]
fn 重ねて再生できる数を指定する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual();
    let load = dx.async_load();
    let file = mono(&[1000; 2 * ManualSoundOutput::BLOCK_FRAMES]);
    let path = dir.write("a.wav", &file);
    let module = common::resource_module(&dir.0, w!("WAVE"), w!("SHOT"), &file);
    // SAFETY: 設定を戻すまで、モジュールを解放しない。
    unsafe { dx.set_resource_module(Some(module)) };
    let layers = |sound: Sound| {
        for _ in 0..12 {
            dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
        }
        let frame = output.render(1)[0][0] * 32768.0 / 1000.0;
        dx.stop_sound_mem(&sound, false).unwrap();
        frame.round()
    };
    // 既定値は、原典と同じ3。
    assert_eq!(
        layers(finish(&dx, load.load_sound_mem(&path)).unwrap()),
        3.0
    );
    let task = load.load_sound_mem_by_mem_image(&file[..]);
    assert_eq!(layers(finish(&dx, task).unwrap()), 3.0);
    for (buffer_num, expected) in [(1, 1.0), (2, 2.0), (10, 10.0)] {
        let task = load.load_sound_mem_base(&path, buffer_num);
        assert_eq!(layers(finish(&dx, task).unwrap()), expected);
        let task = load.load_sound_mem_by_mem_image_base(&file[..], buffer_num);
        assert_eq!(layers(finish(&dx, task).unwrap()), expected);
        let task = load.load_sound_mem_by_resource("SHOT", "WAVE", buffer_num);
        assert_eq!(layers(finish(&dx, task).unwrap()), expected);
    }
    for buffer_num in [0, 11] {
        let expected = dx.load_sound_mem_base(&path, buffer_num).map(drop);
        let expected = expected.unwrap_err();
        let task = load.load_sound_mem_base(&path, buffer_num);
        assert_eq!(failed(&dx, task), expected);
        let task = load.load_sound_mem_by_mem_image_base(&file[..], buffer_num);
        assert_eq!(failed(&dx, task), expected);
        let task = load.load_sound_mem_by_resource("SHOT", "WAVE", buffer_num);
        assert_eq!(failed(&dx, task), expected);
    }
    // SAFETY: 設定を戻した後で解放し、以後は使わない。
    unsafe {
        dx.set_resource_module(None);
        FreeLibrary(module).unwrap();
    }
}

/// 読み込みを始めた後、ファイルを開く前にフォルダーを変えても、始めたときのフォルダーのファイルを読む。
#[test]
fn 始めたときのフォルダーのファイルを読む() {
    let _lock = common::lock();
    let (dir, other) = (TempDir::new(), TempDir::new());
    dir.write("a.wav", mono(&samples(2000, 7)));
    dir.write("a.avi", MOVIE.avi(32));
    let output = ManualSoundOutput::default();
    let dx = output.apply(common::builder()).init().unwrap();
    let load = dx.async_load();
    let _restore = common::RestoreDir::change(&dir.0);
    let hold = Hold::start(&dx);
    let sound = load.load_sound_mem("a.wav");
    let bgm = load.load_bgm("a.wav");
    let joined = load.load_sound_mem2("a.wav", "a.wav");
    let soft_sound = load.load_soft_sound("a.wav");
    let music = load.load_music_mem("a.wav");
    let movie = load.open_movie_to_graph("a.avi");
    std::env::set_current_dir(&other.0).unwrap();
    hold.release(&dx);
    result(&dx, sound).unwrap();
    result(&dx, bgm).unwrap();
    result(&dx, joined).unwrap();
    result(&dx, soft_sound).unwrap();
    result(&dx, music).unwrap();
    result(&dx, movie).unwrap();
}

/// ファイルから少しずつ読む音は、複製できないことで区別する。
#[test]
fn 始めたときの音の種類を使う() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, _output) = manual();
    let load = dx.async_load();
    let ogg = dir.write("b.ogg", OGG);
    let wave = dir.write("a.wav", mono(&samples(2000, 7)));
    let duplicate = |sound: &Sound| dx.duplicate_sound_mem(sound, 1).map(drop);
    for data_type in TYPES {
        dx.set_create_sound_data_type(data_type);
        let expected = [
            dx.load_sound_mem(&ogg),
            dx.load_sound_mem_by_mem_image(OGG),
            dx.load_sound_mem2(&ogg, &ogg),
            dx.load_bgm(&ogg),
            dx.load_bgm(&wave),
        ];
        let actual = [
            load.load_sound_mem(&ogg),
            load.load_sound_mem_by_mem_image(OGG),
            load.load_sound_mem2(&ogg, &ogg),
            load.load_bgm(&ogg),
            load.load_bgm(&wave),
        ];
        dx.set_create_sound_data_type(SoundDataType::MemNoPress);
        for (actual, expected) in actual.into_iter().zip(expected) {
            let actual = duplicate(&result(&dx, actual).unwrap());
            assert_eq!(actual, duplicate(&expected.unwrap()));
        }
    }
    dx.set_create_sound_data_type(SoundDataType::File);
    let stream = load.load_sound_mem(&ogg);
    dx.set_create_sound_data_type(SoundDataType::MemNoPress);
    let memory = load.load_sound_mem(&ogg);
    assert!(duplicate(&result(&dx, stream).unwrap()).is_err());
    assert_eq!(duplicate(&result(&dx, memory).unwrap()), Ok(()));
}

#[test]
fn リソースの音と曲を読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual();
    let load = dx.async_load();
    let file = mono(&samples(2000, 7));
    let module = common::resource_module(&dir.0, w!("WAVE"), w!("SHOT"), &file);
    // SAFETY: 設定を戻すまで、モジュールを解放しない。
    unsafe { dx.set_resource_module(Some(module)) };
    let sound = finish(&dx, load.load_sound_mem_by_resource("SHOT", "WAVE", 1)).unwrap();
    let music = finish(&dx, load.load_music_mem_by_resource("SHOT", "WAVE")).unwrap();
    // 読み込みを始めた後は、モジュールを使わない。
    let last = load.load_sound_mem_by_resource("SHOT", "WAVE", 1);
    let missing = load.load_sound_mem_by_resource("NONE", "WAVE", 1);
    let missing_music = load.load_music_mem_by_resource("NONE", "WAVE");
    let expected = dx.load_sound_mem_by_resource("NONE", "WAVE", 1);
    let expected = expected.map(drop).unwrap_err();
    // SAFETY: 設定を戻した後で解放し、以後は使わない。
    unsafe {
        dx.set_resource_module(None);
        FreeLibrary(module).unwrap();
    }
    let last = result(&dx, last).unwrap();
    let expected_sound = dx.load_sound_mem_by_mem_image(&file).unwrap();
    assert_same(&dx, &output, &sound, &expected_sound);
    assert_same(&dx, &output, &last, &expected_sound);
    assert!(music_sound(&dx, &music).unwrap().is_some());
    assert_eq!(failed(&dx, missing), expected);
    assert_eq!(failed(&dx, missing_music), expected);
}

#[test]
fn 読めない音はエラーになる() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, _output) = manual();
    let load = dx.async_load();
    let good = dir.write("good.wav", mono(&[1, 2]));
    let broken = dir.write("broken.wav", b"broken");
    let missing = dir.0.join("none.wav");
    for path in [&broken, &missing] {
        let path = &dx.convert_full_path(path, None).unwrap();
        assert_same_error(&dx, load.load_sound_mem(path), dx.load_sound_mem(path));
        assert_same_error(&dx, load.load_bgm(path), dx.load_bgm(path));
        assert_same_error(&dx, load.load_soft_sound(path), dx.load_soft_sound(path));
        assert_same_error(&dx, load.load_music_mem(path), dx.load_music_mem(path));
        for (intro, repeat) in [(&good, path), (path, &good)] {
            assert_same_error(
                &dx,
                load.load_sound_mem2(intro, repeat),
                dx.load_sound_mem2(intro, repeat),
            );
        }
    }
    assert_same_error(
        &dx,
        load.load_sound_mem_by_mem_image(b"broken"),
        dx.load_sound_mem_by_mem_image(b"broken"),
    );
    assert_same_error(
        &dx,
        load.load_soft_sound_from_mem_image(b"broken"),
        dx.load_soft_sound_from_mem_image(b"broken"),
    );
    // 同時に再生できる数の間違いは、読む前に分かる。
    let expected = dx.load_sound_mem_base(&good, 0).map(drop).unwrap_err();
    assert_eq!(failed(&dx, load.load_sound_mem_base(&good, 0)), expected);
    let task = load.load_sound_mem_by_mem_image_base(mono(&[1]), 0);
    assert_eq!(failed(&dx, task), expected);
    assert_eq!(dx.handle_num(HandleType::Sound), 0);
}

/// 読み込む前に設定を変えても、始めたときの設定を使う。
#[test]
fn 始めたときの設定で音を作る() {
    let _lock = common::lock();
    let output = ManualSoundOutput::default();
    let builder = common::builder().not_win(true).async_load_thread_num(1);
    let dx = output.apply(builder).init().unwrap();
    let file = wav(44100, 1, &samples(3000, 5), Some((500, 1500)));
    let reset = || {
        dx.set_create_sound_pitch_rate(0.0).unwrap();
        dx.set_create_sound_time_stretch_rate(1.0).unwrap();
        dx.set_create_sound_loop_area_sample_pos(None).unwrap();
        dx.set_create_sound_ignore_loop_area_info(false);
    };
    let settings: [&dyn Fn(); 5] = [
        &|| (),
        &|| dx.set_create_sound_pitch_rate(700.0).unwrap(),
        &|| dx.set_create_sound_time_stretch_rate(0.5).unwrap(),
        &|| {
            dx.set_create_sound_loop_area_sample_pos(Some(100..200))
                .unwrap();
        },
        &|| dx.set_create_sound_ignore_loop_area_info(true),
    ];
    let mut states = Vec::new();
    for set in settings {
        reset();
        let gate = Gate::install(&dx, &["a"]);
        let blocked = dx.async_load().file_read_fully_load("a");
        gate.wait_opened(1);
        set();
        let expected = dx.load_sound_mem_by_mem_image(&file).unwrap();
        let actual = dx.async_load().load_sound_mem_by_mem_image(&file[..]);
        reset();
        gate.release("a");
        let actual = state(&dx, &output, &result(&dx, actual).unwrap());
        assert!(actual == state(&dx, &output, &expected));
        // どの設定も、音に違いが出る。
        assert!(!states.contains(&actual));
        states.push(actual);
        drop(blocked);
    }

    // 3D音響、音の種類、使わない処理。
    let gate = Gate::install(&dx, &["a"]);
    let blocked = dx.async_load().file_read_fully_load("a");
    gate.wait_opened(1);
    let load = || dx.async_load().load_sound_mem_by_mem_image(&file[..]);
    dx.set_create_3d_sound_flag(true);
    let sound_3d = load();
    let bgm = dx.async_load().load_music_mem_by_mem_image(&file[..]);
    dx.set_create_3d_sound_flag(false);
    let sound = load();
    dx.set_disable_read_sound_function_mask(&[
        ReadSoundFunction::Pcm,
        ReadSoundFunction::Acm,
        ReadSoundFunction::MediaFoundation,
    ]);
    let unsupported = load();
    let soft_sound = dx.async_load().load_soft_sound_from_mem_image(&file[..]);
    let expected = dx.load_sound_mem_by_mem_image(&file).map(drop);
    assert!(expected.is_err());
    dx.set_disable_read_sound_function_mask(&[]);
    gate.release("a");
    assert_eq!(result(&dx, unsupported).map(drop), expected);
    assert_eq!(result(&dx, soft_sound).map(drop), expected);
    let is_3d = |sound: &Sound| dx.set_3d_radius_sound_mem(100.0, sound).is_ok();
    assert!(is_3d(&result(&dx, sound_3d).unwrap()));
    assert!(!is_3d(&result(&dx, sound).unwrap()));
    // 曲は、3D音響で鳴らさない。
    let bgm = result(&dx, bgm).unwrap();
    assert!(!is_3d(&music_sound(&dx, &bgm).unwrap().unwrap()));
    drop(blocked);
}

#[test]
fn ソフトウェアで扱う音を読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, _output) = manual();
    let load = dx.async_load();
    for file in [&wav(22050, 2, &samples(2000, 7), None), OGG] {
        let path = dir.write("a", file);
        let state = |sound: &SoftSound| {
            let mut file = Vec::new();
            sound.write_wav(&mut file).unwrap();
            (sound.format(), sound.sample_num(), file)
        };
        let expected = state(&dx.load_soft_sound(&path).unwrap());
        let actual = finish(&dx, load.load_soft_sound(&path)).unwrap();
        assert_eq!(state(&actual), expected);
        let actual = finish(&dx, load.load_soft_sound_from_mem_image(file)).unwrap();
        assert_eq!(state(&actual), expected);
    }
}

#[test]
fn 曲を読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (midi, output) = (ManualMidiOutput::default(), ManualSoundOutput::default());
    let builder = output.apply(midi.apply(common::builder().not_win(true)));
    let dx = builder.init().unwrap();
    let load = dx.async_load();
    // 始めに音を鳴らす、1ティックが1ミリ秒のMIDIファイル。
    let track = [0, 0x90, 60, 100, 20, 0xFF, 0x2F, 0];
    let header = [0, 0, 0, 6, 0, 0, 0, 1, 1, 0xF4, b'M', b'T', b'r', b'k'];
    let song = [b"MThd", &header[..], &[0, 0, 0, 8], &track].concat();
    let path = dir.write("a.mid", &song);
    let play = |music: &Music| {
        dx.play_music_mem(music, PlayType::Back).unwrap();
        let messages = midi.advance(Duration::from_millis(5));
        dx.stop_music_mem(music).unwrap();
        assert!(messages.contains(&vec![0x90, 60, 100]), "{messages:?}");
        messages
    };
    let expected = play(&dx.load_music_mem(&path).unwrap());
    let actual = finish(&dx, load.load_music_mem(&path)).unwrap();
    assert_eq!(play(&actual), expected);
    let actual = finish(&dx, load.load_music_mem_by_mem_image(song)).unwrap();
    assert_eq!(play(&actual), expected);

    // MIDIではない曲。
    let file = wav(44100, 1, &samples(2000, 7), Some((500, 1500)));
    let path = dir.write("b.wav", file);
    let sound = |music: &Music| music_sound(&dx, music).unwrap().unwrap();
    let expected = dx.load_music_mem(&path).unwrap();
    let actual = finish(&dx, load.load_music_mem(&path)).unwrap();
    assert_same(&dx, &output, &sound(&actual), &sound(&expected));
    assert_eq!(
        dx.loop_area_sample_pos_sound_mem(&sound(&actual)),
        Ok(area(500, 1501))
    );
}

const MOVIE: Source = Source {
    size: (16, 8),
    rate: (10, 1),
    frame_num: 5,
    pixel: |frame, x, y| [frame as u8 * 40, x as u8 * 9, y as u8 * 20, 255 - x as u8],
    sound: Some(movie::Sound {
        samples_per_sec: 44100,
        channels: 1,
        bits: 16,
        channel_mask: None,
        len: None,
        sample: |position, _| (position / 2) as i16,
    }),
};

/// 動画の情報と、`frame`番目のフレームの画像。
#[track_caller]
fn movie_state(dx: &Dx, movie: &Movie, frame: u64) -> impl PartialEq + std::fmt::Debug + use<> {
    dx.seek_movie_to_graph_to_frame(movie, frame).unwrap();
    (
        dx.movie_total_frame_to_graph(movie).unwrap(),
        dx.one_frame_time_movie_to_graph(movie).unwrap(),
        dx.movie_state_to_graph(movie).unwrap(),
        dx.tell_movie_to_graph_to_frame(movie).unwrap(),
        read_back_graph(dx, movie.graph(), 0).unwrap(),
    )
}

#[test]
fn 動画を開く() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let output = ManualSoundOutput::default();
    let dx = output.apply(common::builder()).init().unwrap();
    set_movie_clock(&dx, Some(0));
    let load = dx.async_load();
    let avi = MOVIE.avi(32);
    let path = dir.write("a.avi", &avi);
    let theora = dir.write("b.ogv", THEORA);
    let mut options = OpenMovieOptions::default();
    for _ in 0..2 {
        for (path, file) in [(&path, &avi[..]), (&theora, THEORA)] {
            let expected = dx.open_movie_to_graph_with_options(path, &options).unwrap();
            for task in [
                load.open_movie_to_graph_with_options(path, &options),
                load.open_movie_to_graph_from_mem(file, &options),
            ] {
                let actual = result(&dx, task).unwrap();
                for frame in [0, 3, 1] {
                    let expected = movie_state(&dx, &expected, frame);
                    assert_eq!(movie_state(&dx, &actual, frame), expected);
                }
            }
        }
        options.right_image_alpha = true;
    }
    let movie = finish(&dx, load.open_movie_to_graph(&path)).unwrap();
    let expected = dx.open_movie_to_graph(&path).unwrap();
    assert_eq!(movie_state(&dx, &movie, 2), movie_state(&dx, &expected, 2));

    // 再生すると、時計に合わせて進み、音も鳴る。
    dx.seek_movie_to_graph_to_frame(&movie, 0).unwrap();
    dx.play_movie_to_graph(&movie, PlayType::Back).unwrap();
    set_movie_clock(&dx, Some(250_000));
    dx.process_message().unwrap();
    assert_eq!(dx.tell_movie_to_graph_to_frame(&movie), Ok(2));

    let broken = dir.write("c.avi", b"broken");
    for path in [broken, dir.0.join("none.avi")] {
        let path = &dx.convert_full_path(path, None).unwrap();
        assert_same_error(
            &dx,
            load.open_movie_to_graph(path),
            dx.open_movie_to_graph(path),
        );
    }
    let options = OpenMovieOptions::default();
    assert_same_error(
        &dx,
        load.open_movie_to_graph_from_mem(&b"broken"[..], &options),
        dx.open_movie_to_graph_from_mem(&b"broken"[..], &options),
    );
}

/// 復号の処理は、`Movie`になるまでCOMを保持しないので、`Dx`の終了で破棄する。
#[test]
fn 終了すると受け取っていない動画を閉じる() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.write("a.avi", MOVIE.avi(32));
    let dx = common::builder().init().unwrap();
    let count = CountOpened::install(&dx);
    let first = dx.async_load().open_movie_to_graph(&path);
    while count.load(Ordering::SeqCst) == 0 {
        thread::sleep(Duration::from_millis(1));
    }
    thread::sleep(Duration::from_millis(300));
    assert!(count.load(Ordering::SeqCst) > 0);
    dx.end().unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 0);
    drop(first);
}

#[test]
fn 音と曲と動画を別のスレッドで読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let output = ManualSoundOutput::default();
    let dx = output.apply(common::builder()).init().unwrap();
    let load = dx.async_load();
    let sound = dir.write("a.wav", mono(&samples(2000, 7)));
    let movie = dir.write("a.avi", MOVIE.avi(32));
    let check = |run: &dyn Fn(&Path), path: &Path| {
        let gate = Gate::install(&dx, &[]);
        run(path);
        assert!(!gate.opened().is_empty());
        assert!(!gate.threads().contains(&thread::current().id()));
        dx.change_stream_function(None);
    };
    let finish = |task| finish(&dx, task).unwrap();
    check(&|path| drop(finish(load.load_sound_mem(path))), &sound);
    check(&|path| drop(finish(load.load_bgm(path))), &sound);
    check(
        &|path| drop(finish(load.load_sound_mem2(path, path))),
        &sound,
    );
    check(
        &|path| drop(common::async_load::finish(&dx, load.load_soft_sound(path)).unwrap()),
        &sound,
    );
    check(
        &|path| drop(common::async_load::finish(&dx, load.load_music_mem(path)).unwrap()),
        &sound,
    );
    check(
        &|path| drop(common::async_load::finish(&dx, load.open_movie_to_graph(path)).unwrap()),
        &movie,
    );
}

#[test]
fn 描画を使わない設定では動画を読まない() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let gate = Gate::install(&dx, &[]);
    let expected = dx.open_movie_to_graph("a").map(drop).unwrap_err();
    let opened = gate.opened().len();
    let error = failed(&dx, dx.async_load().open_movie_to_graph("a"));
    assert_eq!(error, expected);
    assert_eq!(gate.opened().len(), opened);
}

#[test]
fn 音を使わない設定では動画の映像とソフトウェアで扱う音だけを読む() {
    let _lock = common::lock();
    let output = ManualSoundOutput::default();
    let builder = output.apply(common::builder().not_sound(true));
    let dx = builder.init().unwrap();
    let gate = Gate::install(&dx, &[]);
    let load = dx.async_load();
    let disabled = Error::Sound(SoundError::Disabled);
    // 曲は、読む前にエラーにする。
    assert_eq!(failed(&dx, load.load_music_mem("a")), disabled);
    assert!(gate.opened().is_empty());
    let image = mono(&samples(10, 100));
    assert_eq!(
        failed(&dx, load.load_music_mem_by_mem_image(&*image)),
        disabled
    );
    assert_eq!(
        finish(&dx, load.load_sound_mem_by_mem_image(&*image)).map(drop),
        Err(disabled)
    );
    let soft = finish(&dx, load.load_soft_sound_from_mem_image(&*image)).unwrap();
    assert_eq!(soft.sample_num(), 10);
    let options = OpenMovieOptions::default();
    let movie = finish(&dx, load.open_movie_to_graph_from_mem(THEORA, &options)).unwrap();
    let expected = dx.open_movie_to_graph_from_mem(THEORA, &options).unwrap();
    assert_eq!(movie_state(&dx, &movie, 1), movie_state(&dx, &expected, 1));
    assert_eq!(output.attempts(), 0);
}

#[test]
fn キャプチャの間に非同期で読み込んだ音を元に戻した後に鳴らす() {
    let _lock = common::lock();
    let (dx, output) = manual();
    dx.set_enable_sound_capture_flag(true).unwrap();
    let image = mono(&samples(900, 20));
    let task = dx.async_load().load_sound_mem_by_mem_image(&*image);
    let sound = finish(&dx, task).unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    let captured = dx.capture_sound(100).unwrap();
    assert!(captured.data_image().iter().any(|&byte| byte != 0));
    dx.stop_sound_mem(&sound, true).unwrap();
    dx.set_enable_sound_capture_flag(false).unwrap();
    let expected = dx.load_sound_mem_by_mem_image(&image).unwrap();
    assert_same(&dx, &output, &sound, &expected);
}
