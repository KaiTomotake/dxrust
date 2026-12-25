//! 読み込むときの音程と長さの変更と、ビープ音の試験。
#![cfg(windows)]

mod common;

use common::{
    TempDir,
    sound::{area, data_error, manual, mono, wav},
};
use dxrust::{
    CoreError,
    Dx,
    Error,
    LoopArea,
    PlayType,
    SampleFormat,
    SoftSound,
    Sound,
    SoundDataError,
    SoundDataType,
    SoundError,
    SoundFormat,
    StreamLoop,
    StreamSound,
    testing::ManualSoundOutput,
};

const RATE: usize = 44100;

fn sine(frequency: f64, count: usize) -> Vec<i16> {
    (0..count)
        .map(|index| index as f64 * frequency / RATE as f64 * std::f64::consts::TAU)
        .map(|angle| (angle.sin() * 16384.0) as i16)
        .collect()
}

/// 1秒間に、負から正に変わる回数。
fn frequency(frames: &[[f32; 2]]) -> f64 {
    let count = frames
        .windows(2)
        .filter(|pair| pair[0][0] < 0.0 && pair[1][0] >= 0.0)
        .count();
    count as f64 * RATE as f64 / frames.len() as f64
}

/// 再生した音の、中ほどの高さを求める。
fn play_and_measure(dx: &Dx, output: &ManualSoundOutput, sound: &Sound) -> f64 {
    dx.play_sound_mem(sound, PlayType::Back, true).unwrap();
    let blocks = dx.sound_total_sample(sound).unwrap() as usize / ManualSoundOutput::BLOCK_FRAMES;
    let frames = output.render(blocks);
    dx.stop_sound_mem(sound, false).unwrap();
    frequency(&frames[frames.len() / 4..frames.len() * 3 / 4])
}

#[track_caller]
fn assert_near(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.0).abs() < 0.03,
        "{actual} != {expected}"
    );
}

#[track_caller]
fn assert_invalid(result: Result<(), Error>, name: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) => {
            assert_eq!(actual, name);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn 読み込む音の音程を変える() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let tone = mono(&sine(1000.0, 22050));
    assert_eq!(dx.create_sound_pitch_rate(), 0.0);
    let plain = dx.load_sound_mem_by_mem_image(&tone).unwrap();
    for (cents, expected) in [(1200.0, 2000.0), (-1200.0, 500.0), (700.0, 1498.3)] {
        dx.set_create_sound_pitch_rate(cents).unwrap();
        assert_eq!(dx.create_sound_pitch_rate(), cents);
        let sound = dx.load_sound_mem_by_mem_image(&tone).unwrap();
        assert_eq!(dx.sound_total_sample(&sound), Ok(22050));
        assert_near(play_and_measure(&dx, &output, &sound), expected);
    }
    // 前に読み込んだ音には影響しない。
    assert_near(play_and_measure(&dx, &output, &plain), 1000.0);
    dx.set_create_sound_pitch_rate(0.0).unwrap();
    let sound = dx.load_sound_mem_by_mem_image(&tone).unwrap();
    assert_near(play_and_measure(&dx, &output, &sound), 1000.0);
}

#[test]
fn 読み込む音の長さを変える() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let tone = mono(&sine(1000.0, 22050));
    assert_eq!(dx.create_sound_time_stretch_rate(), 1.0);
    for (rate, total) in [(2.0, 44100), (0.5, 11025)] {
        dx.set_create_sound_time_stretch_rate(rate).unwrap();
        assert_eq!(dx.create_sound_time_stretch_rate(), rate);
        let sound = dx.load_sound_mem_by_mem_image(&tone).unwrap();
        assert_eq!(dx.sound_total_sample(&sound), Ok(total));
        assert_near(play_and_measure(&dx, &output, &sound), 1000.0);
    }
    // 音程と長さの設定は、互いに影響しない。
    dx.set_create_sound_pitch_rate(1200.0).unwrap();
    assert_eq!(dx.create_sound_time_stretch_rate(), 0.5);
    let sound = dx.load_sound_mem_by_mem_image(&tone).unwrap();
    assert_eq!(dx.sound_total_sample(&sound), Ok(11025));
    assert_near(play_and_measure(&dx, &output, &sound), 2000.0);
    dx.set_create_sound_time_stretch_rate(1.0).unwrap();
    assert_eq!(dx.create_sound_pitch_rate(), 1200.0);
}

#[test]
fn 音程と長さの不正な値を拒む() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    for cents in [12000.5, -12000.5, f32::NAN, f32::INFINITY] {
        assert_invalid(dx.set_create_sound_pitch_rate(cents), "cents");
    }
    for rate in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert_invalid(dx.set_create_sound_time_stretch_rate(rate), "rate");
    }
    assert_eq!(dx.create_sound_pitch_rate(), 0.0);
    assert_eq!(dx.create_sound_time_stretch_rate(), 1.0);
    let tone = mono(&sine(1000.0, 100));
    for cents in [12000.0, -12000.0] {
        dx.set_create_sound_pitch_rate(cents).unwrap();
        let sound = dx.load_sound_mem_by_mem_image(&tone).unwrap();
        assert_eq!(dx.sound_total_sample(&sound), Ok(100));
    }
    // 作れないほど長くする。
    dx.set_create_sound_time_stretch_rate(f32::MAX).unwrap();
    assert_eq!(
        data_error(dx.load_sound_mem_by_mem_image(&tone)),
        SoundDataError::OutOfMemory
    );
}

#[test]
fn 一つの音から作る関数だけに影響する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let dir = TempDir::new();
    let samples = sine(1000.0, 2000);
    let tone = mono(&samples);
    let path = dir.write("a.wav", &tone);
    let bytes: Vec<u8> = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
    let format = SoundFormat::new(44100, 1, SampleFormat::I16);
    let soft_sound = SoftSound::new(format, 2000).unwrap();
    dx.set_create_sound_time_stretch_rate(2.0).unwrap();
    for data_type in [
        SoundDataType::MemNoPress,
        SoundDataType::MemPress,
        SoundDataType::File,
    ] {
        dx.set_create_sound_data_type(data_type);
        let changed = [
            dx.load_sound_mem(&path).unwrap(),
            dx.load_sound_mem_by_mem_image(&tone).unwrap(),
            dx.load_sound_mem_by_mem_image2(&bytes, format).unwrap(),
            dx.load_sound_mem_from_soft_sound(&soft_sound, 1).unwrap(),
            dx.load_bgm(&path).unwrap(),
        ];
        for (index, sound) in changed.iter().enumerate() {
            assert_eq!(dx.sound_total_sample(sound), Ok(4000), "{index}");
            // どの種類でも、すべてメモリに置くので、複製できる。
            let copy = dx.duplicate_sound_mem(sound, 1).unwrap();
            assert_eq!(dx.sound_total_sample(&copy), Ok(4000), "{index}");
        }
        let joined = dx.load_sound_mem2(&path, &path).unwrap();
        assert_eq!(dx.sound_total_sample(&joined), Ok(4000));
    }
    let mut stream = StreamSound::new();
    let once = StreamLoop::Count(0);
    dx.add_stream_sound_mem_to_file(&mut stream, &path, once, SoundDataType::File)
        .unwrap();
    let stream = dx.setup_stream_sound_mem(stream).unwrap();
    assert_eq!(dx.sound_total_sample(&stream), Ok(2000));
    assert!(matches!(
        dx.duplicate_sound_mem(&stream, 1),
        Err(Error::Sound(SoundError::StreamDuplication))
    ));
}

#[test]
fn ループ範囲を長さに合わせる() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let dir = TempDir::new();
    let tone = wav(44100, 1, &sine(1000.0, 2000), Some((500, 999)));
    dx.set_create_sound_time_stretch_rate(3.0).unwrap();
    let loop_area = |sound: &Sound| dx.loop_area_sample_pos_sound_mem(sound).unwrap();
    let sound = dx.load_sound_mem_by_mem_image(&tone).unwrap();
    assert_eq!(loop_area(&sound), area(1500, 3000));

    let path = dir.write("a.wav", &tone);
    dir.write("a_loop.txt", "LOOPSTART=100 LOOPEND=2000");
    let sound = dx.load_sound_mem(&path).unwrap();
    assert_eq!(loop_area(&sound), area(300, 6000));
    // 元の音の長さを超える範囲は、長くした後の長さに収まっても拒む。
    dir.write("a_loop.txt", "LOOPSTART=100 LOOPEND=2001");
    assert_eq!(
        data_error(dx.load_sound_mem(&path)),
        SoundDataError::PositionOutOfRange {
            position: 2001,
            total: 2000
        }
    );

    // 設定した範囲は、長くした後の範囲とする。
    dx.set_create_sound_loop_area_sample_pos(Some(10..5000))
        .unwrap();
    let sound = dx.load_sound_mem_by_mem_image(&tone).unwrap();
    assert_eq!(loop_area(&sound), area(10, 5000));
    dx.set_create_sound_loop_area_time_pos(Some(0..100))
        .unwrap();
    let sound = dx.load_sound_mem_by_mem_image(&tone).unwrap();
    assert_eq!(loop_area(&sound), area(0, 4410));
    dx.set_create_sound_ignore_loop_area_info(true);
    let sound = dx.load_sound_mem_by_mem_image(&tone).unwrap();
    assert_eq!(loop_area(&sound), LoopArea::default());
}

#[test]
fn ビープ音を鳴らして止める() {
    let _lock = common::lock();
    let (dx, output) = manual();
    // 鳴っていないときに止めても、何も起きない。
    dx.stop_beep();
    dx.play_beep().unwrap();
    let frames = output.render(50);
    assert!((frequency(&frames) - 1500.0).abs() < 5.0);
    let loudest = frames
        .iter()
        .map(|frame| frame[0].abs())
        .fold(0.0, f32::max);
    assert!((loudest - 1.0).abs() < 1e-3);
    assert!(frames.iter().all(|frame| frame[0] == frame[1]));

    // 鳴らしたまま高さを変える。
    dx.set_beep_frequency(3000).unwrap();
    dx.play_beep().unwrap();
    assert!((frequency(&output.render(50)) - 3000.0).abs() < 5.0);
    for bad in [0, 22051] {
        assert_invalid(dx.set_beep_frequency(bad), "frequency");
    }
    // すべての音を止める関数は、ビープ音を止めない。
    dx.init_sound_mem();
    assert!((frequency(&output.render(50)) - 3000.0).abs() < 5.0);

    dx.stop_beep();
    output.render(1);
    assert_eq!(
        output.render(1),
        [[0.0; 2]; ManualSoundOutput::BLOCK_FRAMES]
    );
}

#[test]
fn 機器がなければビープ音を鳴らせない() {
    let _lock = common::lock();
    let output = ManualSoundOutput::default();
    output.disconnect();
    let dx = output
        .apply(common::builder().not_win(true))
        .init()
        .unwrap();
    assert!(matches!(
        dx.play_beep(),
        Err(Error::Sound(SoundError::OutputUnavailable(_)))
    ));
    dx.set_beep_frequency(1000).unwrap();
    output.reconnect();
    // 失敗したときは、後で機器が戻っても鳴らさない。
    assert_eq!(
        output.render(2),
        [[0.0; 2]; 2 * ManualSoundOutput::BLOCK_FRAMES]
    );
    dx.play_beep().unwrap();
    assert!(output.render(2)[500][0] != 0.0);
}
