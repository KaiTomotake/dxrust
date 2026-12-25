//! 音の出力方式の選択、無音での続行、音を使わない設定、サウンドキャプチャの試験。
//!
//! 各方式が機器に渡す内容の試験は、`src/sound/backend/`にある。
#![cfg(windows)]

mod common;

use std::time::{Duration, Instant};

use common::sound::{data_error, manual, mono, wav};
use dxrust::{
    CoreError,
    Dx,
    DxBuilder,
    Error,
    PlayType,
    ReverbPreset,
    SampleFormat,
    SoftSound,
    Sound,
    SoundDataError,
    SoundDataType,
    SoundError,
    SoundFormat,
    SoundOutput,
    SoundReverbParam,
    math::Vector,
    testing::{ManualMidiOutput, ManualSoundOutput, use_missing_sound_device},
};

const BLOCK: usize = ManualSoundOutput::BLOCK_FRAMES;

const SHARED: SoundOutput = SoundOutput::Wasapi {
    exclusive: false,
    device_period: None,
};

fn builder() -> DxBuilder {
    common::builder().not_win(true)
}

/// 試験用の出力先と、`outputs`の設定を使う`Dx`を作る。
fn manual_with(outputs: &[SoundOutput]) -> (Dx, ManualSoundOutput) {
    let output = ManualSoundOutput::default();
    let builder = output.apply(builder().sound_output(outputs));
    (builder.init().unwrap(), output)
}

fn load(dx: &Dx, samples: &[i16]) -> Sound {
    dx.load_sound_mem_by_mem_image(&mono(samples)).unwrap()
}

/// 値が1つずつ増える、`len`サンプルの音。
fn ramp(len: usize) -> Vec<i16> {
    (1..).take(len).collect()
}

/// 受け取った音の左右の値を、16ビットの整数の単位で返す。
fn values(captured: &SoftSound) -> Vec<[f32; 2]> {
    let format = captured.format();
    assert_eq!((format.channels, format.sample), (2, SampleFormat::F32));
    let (samples, rest) = captured.data_image().as_chunks::<4>();
    assert!(rest.is_empty());
    let samples: Vec<_> = samples
        .iter()
        .map(|&bytes| f32::from_le_bytes(bytes) * 32768.0)
        .collect();
    samples.as_chunks::<2>().0.to_vec()
}

/// 左右とも`samples`と同じ値の音。
fn both(samples: impl IntoIterator<Item = i16>) -> Vec<[f32; 2]> {
    samples.into_iter().map(|value| [value.into(); 2]).collect()
}

/// 長さが0のMIDIファイル。
fn empty_song() -> Vec<u8> {
    let header = [0, 0, 0, 6, 0, 0, 0, 1, 1, 0xF4];
    let end = [0, 0, 0, 4, 0, 0xFF, 0x2F, 0];
    [b"MThd", &header[..], b"MTrk", &end].concat()
}

fn capturing() -> (Dx, ManualSoundOutput) {
    let (dx, output) = manual();
    dx.set_enable_sound_capture_flag(true).unwrap();
    (dx, output)
}

/// `done`が`true`を返すまで待つ。
#[track_caller]
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(30), "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn is_unavailable<T: std::fmt::Debug>(result: Result<T, Error>) -> bool {
    match result {
        Ok(_) => false,
        Err(Error::Sound(SoundError::OutputUnavailable(_))) => true,
        Err(error) => panic!("{error:?}"),
    }
}

// 設定

#[test]
fn 範囲外の設定を拒否する() {
    let _lock = common::lock();
    let wasapi = |period| SoundOutput::Wasapi {
        exclusive: true,
        device_period: Some(period),
    };
    let wave_out = |samples| SoundOutput::WaveOut {
        buffer_samples: Some(samples),
    };
    let with = |output| builder().sound_output(&[SoundOutput::XAudio2, output]);
    let second = Duration::from_secs(1);
    for (builder, name) in [
        (builder().sound_output(&[]), "outputs"),
        (
            with(wasapi(second + Duration::from_nanos(1))),
            "device_period",
        ),
        (with(wave_out(0)), "buffer_samples"),
        (with(wave_out(44101)), "buffer_samples"),
        (
            with(wave_out(8001)).sound_samples_per_sec(8000),
            "buffer_samples",
        ),
        (builder().sound_samples_per_sec(0), "samples_per_sec"),
        (builder().sound_samples_per_sec(7999), "samples_per_sec"),
        (builder().sound_samples_per_sec(192_001), "samples_per_sec"),
    ] {
        match builder.init() {
            Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) => {
                assert_eq!(actual, name);
            }
            other => panic!("{name}: {other:?}"),
        }
    }
    for builder in [
        with(wasapi(second)),
        with(wasapi(Duration::ZERO)),
        with(wave_out(1)),
        with(wave_out(44100)),
        builder().sound_samples_per_sec(8000),
        builder().sound_samples_per_sec(192_000),
    ] {
        drop(builder.init().unwrap());
    }
}

#[test]
fn 指定した周波数で混ぜる() {
    let _lock = common::lock();
    let output = ManualSoundOutput::default();
    let builder = output.apply(builder()).sound_samples_per_sec(48000);
    let dx = builder.init().unwrap();
    let samples = ramp(500);
    let sound = dx
        .load_sound_mem_by_mem_image(&wav(48000, 1, &samples, None))
        .unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    // 同じ周波数の音は、標本がそのまま出る。1ブロックは1/100秒。
    let frames = output.render(1);
    let frames: Vec<_> = frames.iter().map(|it| it.map(|v| v * 32768.0)).collect();
    assert_eq!(frames, both(samples[..480].iter().copied()));

    // 半分の周波数の音は、2倍の長さになる。
    let half = dx
        .load_sound_mem_by_mem_image(&wav(24000, 1, &[100; 1200], None))
        .unwrap();
    output.render(1);
    dx.play_sound_mem(&half, PlayType::Back, true).unwrap();
    let frames = output.render(6);
    let len = frames.iter().filter(|frame| frame[0] > 0.0015).count();
    assert!((2395..=2405).contains(&len), "{len}");
}

/// 音が終わってから、残響が聞こえ始めるまでの時間をミリ秒で返す。
fn reverb_start(samples_per_sec: u32, set: impl Fn(&Dx, SoundReverbParam, &Sound)) -> f64 {
    let output = ManualSoundOutput::default();
    let builder = output.apply(builder());
    let dx = builder
        .sound_samples_per_sec(samples_per_sec)
        .init()
        .unwrap();
    dx.set_create_3d_sound_flag(true);
    let len = samples_per_sec as usize / 100;
    let image = wav(samples_per_sec, 1, &vec![16384; len], None);
    let sound = dx.load_sound_mem_by_mem_image(&image).unwrap();
    let param = SoundReverbParam {
        reflections_delay: 200,
        ..ReverbPreset::Bathroom.into()
    };
    set(&dx, param, &sound);
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    let frames = output.render(60);
    // 音の終わりの、フィルターの余韻を除く。
    let silence = 5 * len;
    let start = frames[silence..]
        .iter()
        .position(|frame| frame[0].abs() > 1e-4)
        .unwrap();
    (silence + start) as f64 * 1000.0 / f64::from(samples_per_sec)
}

#[test]
fn 残響の遅れは混ぜる周波数によらない() {
    let _lock = common::lock();
    let one = |dx: &Dx, param, sound: &Sound| {
        dx.set_3d_reverb_param_sound_mem(param, sound).unwrap();
    };
    let all = |dx: &Dx, param, _: &Sound| {
        dx.set_3d_reverb_param_sound_mem_all(param, false).unwrap();
    };
    let expected = reverb_start(44100, one);
    assert!((195.0..230.0).contains(&expected), "{expected}");
    for (actual, name) in [
        (reverb_start(88200, one), "1つ"),
        (reverb_start(88200, all), "すべて"),
    ] {
        assert!(
            (actual - expected).abs() < 2.0,
            "{name}: {actual} {expected}"
        );
    }
}

// 出力機器

/// 方式ごとの、使えないときに失敗する関数の名前。
fn operations(output: SoundOutput) -> &'static [&'static str] {
    match output {
        SoundOutput::XAudio2 => &["XAudio2Create", "CreateMasteringVoice"],
        SoundOutput::Wasapi { .. } => &[
            "GetDefaultAudioEndpoint",
            "IMMDevice::Activate",
            "IAudioClient::IsFormatSupported",
            "IAudioClient::Initialize",
        ],
        SoundOutput::DirectSound { .. } => &["DirectSoundCreate8"],
        SoundOutput::WaveOut { .. } => &["waveOutOpen"],
        _ => &[],
    }
}

#[test]
fn 各方式で機器に出力する() {
    let _lock = common::lock();
    for output in [
        SoundOutput::XAudio2,
        SHARED,
        SoundOutput::Wasapi {
            exclusive: true,
            device_period: Some(Duration::from_millis(10)),
        },
        SoundOutput::DirectSound {
            software_mixing: false,
        },
        SoundOutput::DirectSound {
            software_mixing: true,
        },
        SoundOutput::WaveOut {
            buffer_samples: None,
        },
        SoundOutput::WaveOut {
            // 機器によっては、受け取っただけの音も再生し終えたと知らせるため、バッファは短くする。
            buffer_samples: Some(300),
        },
    ] {
        for samples_per_sec in [44100, 8000] {
            let builder = builder().sound_samples_per_sec(samples_per_sec);
            let dx = builder.sound_output(&[output]).init().unwrap();
            let sound = load(&dx, &[0; 44100 / 5]);
            let start = Instant::now();
            match dx.play_sound_mem(&sound, PlayType::Normal, true) {
                Ok(()) => {
                    // 0.2秒の音が、機器の速さで終わる。
                    let elapsed = start.elapsed();
                    assert!(
                        (Duration::from_millis(150)..Duration::from_secs(5)).contains(&elapsed),
                        "{output:?}: {elapsed:?}"
                    );
                    println!("{output:?} {samples_per_sec}Hz: {elapsed:?}");
                    assert_eq!(
                        dx.direct_sound_obj().unwrap().is_some(),
                        matches!(output, SoundOutput::DirectSound { .. })
                    );
                }
                // 機器のない環境では、選んだ方式の関数が失敗する。
                Err(Error::Sound(SoundError::OutputUnavailable(error))) => {
                    println!("{output:?} {samples_per_sec}Hz: {error}");
                    assert!(
                        operations(output).contains(&error.operation()),
                        "{output:?}: {error:?}"
                    );
                    assert!(is_unavailable(dx.direct_sound_obj()));
                }
                Err(error) => panic!("{output:?}: {error:?}"),
            }
        }
    }
}

#[test]
fn directsoundのオブジェクトを使える() {
    let _lock = common::lock();
    let output = SoundOutput::DirectSound {
        software_mixing: false,
    };
    let dx = builder().sound_output(&[output]).init().unwrap();
    // 音を読み込んでいなくても得られる。
    let result = dx.direct_sound_obj();
    if is_unavailable(result.clone()) {
        println!("機器がないため、確かめられません");
        return;
    }
    let object = result.unwrap().unwrap();
    // SAFETY: オブジェクトは有効である。
    unsafe { object.GetSpeakerConfig() }.unwrap();
    assert_eq!(dx.direct_sound_obj().unwrap(), Some(object.clone()));
    // 終了した後も、参照を持つ間は使える。
    dx.end().unwrap();
    // SAFETY: 同上。
    unsafe { object.GetSpeakerConfig() }.unwrap();
}

#[test]
fn ほかの方式ではdirectsoundのオブジェクトがない() {
    let _lock = common::lock();
    let (dx, output) = manual();
    assert_eq!(dx.direct_sound_obj().unwrap(), None);
    assert!(output.is_open());
}

#[test]
fn 使えない方式の次の方式を使う() {
    let _lock = common::lock();
    let (dx, output) = manual_with(&[SHARED, SoundOutput::XAudio2]);
    output.disconnect_unopened();
    let sound = load(&dx, &ramp(BLOCK));
    // 1つでも残っていれば試し、すべて使えなければエラーになる。
    assert!(is_unavailable(dx.play_sound_mem(
        &sound,
        PlayType::Back,
        true
    )));
    assert!(output.attempts() >= 2);
    assert_eq!(output.attempts() % 2, 0);
}

// 無音での続行

#[test]
fn 機器を使わずに再生を進める() {
    let _lock = common::lock();
    // `Silent`より後の方式は使わない。
    let (dx, output) = manual_with(&[SoundOutput::Silent, SoundOutput::XAudio2]);
    let sound = load(&dx, &[1; 44100 / 5]);
    let start = Instant::now();
    dx.play_sound_mem(&sound, PlayType::Normal, true).unwrap();
    let elapsed = start.elapsed();
    assert!(
        (Duration::from_millis(150)..Duration::from_secs(5)).contains(&elapsed),
        "{elapsed:?}"
    );
    assert_eq!(dx.current_position_sound_mem(&sound), Ok(44100 / 5));
    assert_eq!(output.attempts(), 0);
}

#[test]
fn 機器がなければ無音で続け見つかれば鳴らす() {
    let _lock = common::lock();
    let (dx, output) = manual_with(&[SoundOutput::XAudio2, SoundOutput::Silent]);
    output.disconnect_unopened();
    let sound = load(&dx, &[1000; 44100]);
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    wait_until("無音で進むのを待てません", || {
        dx.current_position_sound_mem(&sound).unwrap() > 4410
    });
    assert_eq!(output.opened(), 0);

    output.reconnect();
    assert_eq!(output.opened(), 1);
    assert!(
        output
            .render(1)
            .iter()
            .all(|frame| *frame == [1000.0 / 32768.0; 2])
    );

    // 使っている途中で外れたときも、エラーにせずに続ける。
    output.disconnect();
    let before = dx.current_position_sound_mem(&sound).unwrap();
    wait_until("外れた後に進むのを待てません", || {
        dx.play_beep().unwrap();
        dx.current_position_sound_mem(&sound).unwrap() != before
    });
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
}

#[test]
fn キャプチャの間の時間を無音で取り戻さない() {
    let _lock = common::lock();
    let dx = builder()
        .sound_output(&[SoundOutput::Silent])
        .init()
        .unwrap();
    let sound = load(&dx, &[0; 10 * 44100]);
    for _ in 0..3 {
        dx.set_enable_sound_capture_flag(true).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        let start = Instant::now();
        dx.set_enable_sound_capture_flag(false).unwrap();
        dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let position = dx.current_position_sound_mem(&sound).unwrap();
        let elapsed = start.elapsed().as_millis() as u64 * 441 / 10;
        assert!(position <= elapsed + BLOCK as u64, "{position} {elapsed}");
    }
}

#[test]
fn 機器を探し直す間も時間に遅れない() {
    let _lock = common::lock();
    let (dx, output) = manual_with(&[SoundOutput::XAudio2, SoundOutput::Silent]);
    output.disconnect_unopened();
    let sound = load(&dx, &[0; 10 * 44100]);
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    // 測る間に止まっても失敗しないように、位置を調べる前後の時刻で挟む。
    let measure = || {
        let before = Instant::now();
        let position = dx.current_position_sound_mem(&sound).unwrap();
        (before, position, Instant::now())
    };
    let first = measure();
    // 約1秒ごとに探し直す。
    wait_until("探し直すのを待てません", || {
        output.attempts() >= 5
    });
    std::thread::sleep(Duration::from_millis(100));
    let last = measure();
    let position = last.1 - first.1;
    let samples = |time: Duration| time.as_millis() as u64 * 441 / 10;
    let (min, max) = (samples(last.0 - first.2), samples(last.2 - first.0));
    let margin = 44100 / 20;
    assert!(
        position + margin > min && position < max + margin,
        "{min} {position} {max}"
    );
}

#[test]
fn 本物の機器がなくても無音で続ける() {
    let _lock = common::lock();
    let outputs = [SoundOutput::XAudio2, SoundOutput::Silent];
    let dx = use_missing_sound_device(builder().sound_output(&outputs))
        .init()
        .unwrap();
    let sound = load(&dx, &[1; 4410]);
    dx.play_sound_mem(&sound, PlayType::Normal, true).unwrap();
    dx.play_beep().unwrap();
}

// 音を使わない設定

#[test]
fn 音を使わない設定で音を作れない() {
    let _lock = common::lock();
    let (output, midi) = (ManualSoundOutput::default(), ManualMidiOutput::default());
    let builder = midi.apply(output.apply(builder().not_sound(true)));
    let dx = builder.init().unwrap();
    let disabled = Error::Sound(SoundError::Disabled);
    let image = mono(&[1; 10]);
    let format = SoundFormat::new(44100, 1, SampleFormat::I16);
    let song = empty_song();
    let missing = "dxrustの試験のための、存在しないファイル.mid";
    for (name, result) in [
        ("sound", dx.load_sound_mem_by_mem_image(&image).map(drop)),
        (
            "samples",
            dx.load_sound_mem_by_mem_image2(&[0; 4], format).map(drop),
        ),
        ("player", dx.make_soft_sound_player(format).map(drop)),
        ("beep", dx.play_beep()),
        ("music", dx.load_music_mem_by_mem_image(&image).map(drop)),
        ("midi", dx.load_music_mem_by_mem_image(&song).map(drop)),
        ("music_file", dx.load_music_mem(missing).map(drop)),
        ("capture", dx.set_enable_sound_capture_flag(true)),
        ("direct_sound", dx.direct_sound_obj().map(drop)),
    ] {
        assert_eq!(result, Err(disabled.clone()), "{name}");
    }
    assert_eq!(output.attempts(), 0);
    // 鳴らさずに扱う関数は使える。
    let soft = dx.load_soft_sound_from_mem_image(&image).unwrap();
    assert_eq!(soft.sample_num(), 10);
    dx.stop_beep();
    dx.init_sound_mem();
}

// サウンドキャプチャ

#[test]
fn 鳴る音をそのまま受け取る() {
    let _lock = common::lock();
    let (dx, output) = capturing();
    let samples = ramp(2 * BLOCK + 100);
    let sound = load(&dx, &samples);
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    // 時間が過ぎても、受け取るまで進まない。
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(dx.current_position_sound_mem(&sound), Ok(0));

    // 1ブロックの大きさと合わない数でも、続きから隙間なく受け取る。
    let mut captured = Vec::new();
    for len in [1, 0, 99, BLOCK, 7, BLOCK + 50] {
        let part = dx.capture_sound(len as u64).unwrap();
        assert_eq!(part.format().samples_per_sec, 44100);
        assert_eq!(part.sample_num(), len as u64);
        captured.extend(values(&part));
        assert_eq!(
            dx.current_position_sound_mem(&sound),
            Ok(captured.len().min(samples.len()) as u64)
        );
    }
    let mut expected = both(samples);
    expected.resize(captured.len(), [0.0; 2]);
    assert_eq!(captured, expected);
    assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    assert_eq!(output.attempts(), 0);
}

#[test]
fn 大きすぎる音も割らずに受け取る() {
    let _lock = common::lock();
    let (dx, _output) = capturing();
    let sound = dx
        .load_sound_mem_by_mem_image(&wav(44100, 2, &[30000, -20000], None))
        .unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    let captured = values(&dx.capture_sound(1).unwrap());
    assert_eq!(captured, [[60000.0, -40000.0]]);
}

#[test]
fn 指定した周波数で受け取る() {
    let _lock = common::lock();
    let builder = builder().sound_samples_per_sec(48000);
    let dx = builder.init().unwrap();
    dx.set_enable_sound_capture_flag(true).unwrap();
    let samples = ramp(1000);
    let image = wav(48000, 1, &samples, None);
    let sound = dx.load_sound_mem_by_mem_image(&image).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    let captured = dx.capture_sound(1000).unwrap();
    assert_eq!(captured.format().samples_per_sec, 48000);
    assert_eq!(values(&captured), both(samples));
}

#[test]
fn 再生しながら読む音を欠けずに受け取る() {
    let _lock = common::lock();
    let (dx, _output) = capturing();
    dx.set_create_sound_data_type(SoundDataType::MemPress);
    // 先に用意する約2秒より長い音を、一度に受け取る。
    let samples: Vec<_> = (0..10 * 44100)
        .map(|index| (index % 30011) as i16)
        .collect();
    let sounds = [load(&dx, &samples), load(&dx, &samples)];
    for sound in &sounds {
        dx.play_sound_mem(sound, PlayType::Back, true).unwrap();
    }
    let captured = values(&dx.capture_sound(samples.len() as u64).unwrap());
    for (index, (actual, expected)) in captured.iter().zip(&samples).enumerate() {
        assert_eq!(*actual, [2.0 * f32::from(*expected); 2], "{index}");
    }
    assert_eq!(captured.len(), samples.len());
    assert_eq!(dx.check_sound_mem(&sounds[0]), Ok(false));
}

#[test]
fn 設定を変えると音を止め読み込んだ音は残す() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = load(&dx, &[100; 44100]);
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    dx.play_beep().unwrap();
    // 同じ値では、何も変えない。
    dx.set_enable_sound_capture_flag(false).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
    assert!(output.is_open());

    dx.set_enable_sound_capture_flag(true).unwrap();
    assert!(!output.is_open());
    assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    dx.stop_beep();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    dx.set_enable_sound_capture_flag(true).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(true));
    assert_eq!(values(&dx.capture_sound(3).unwrap()), [[100.0; 2]; 3]);

    dx.set_enable_sound_capture_flag(false).unwrap();
    assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    assert_eq!(output.render(1), [[0.0; 2]; BLOCK]);
    assert_eq!(output.opened(), 2);
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_eq!(output.render(1), [[100.0 / 32768.0; 2]; BLOCK]);
    wait_until("再生位置が進むのを待てません", || {
        dx.current_position_sound_mem(&sound) == Ok(BLOCK as u64)
    });
}

#[test]
fn キャプチャを始める前に音を作っていなくても元に戻せる() {
    let _lock = common::lock();
    let (dx, output) = capturing();
    // スレッドを始めていれば、終えるまでに、機器を開く。
    dx.set_enable_sound_capture_flag(false).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    dx.set_enable_sound_capture_flag(true).unwrap();
    assert_eq!(output.attempts(), 0);
    // キャプチャの間に作った音も、元に戻すと機器で鳴らせる。
    let sound = load(&dx, &[7; BLOCK]);
    dx.set_enable_sound_capture_flag(false).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_eq!(output.render(1), [[7.0 / 32768.0; 2]; BLOCK]);
}

#[test]
fn キャプチャの間は機器を使わない() {
    let _lock = common::lock();
    let (dx, output) = manual();
    output.disconnect_unopened();
    dx.set_enable_sound_capture_flag(true).unwrap();
    let sound = load(&dx, &[5; 2]);
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_eq!(values(&dx.capture_sound(2).unwrap()), [[5.0; 2]; 2]);
    assert_eq!(dx.direct_sound_obj().unwrap(), None);
    dx.play_beep().unwrap();
    assert!(
        values(&dx.capture_sound(100).unwrap())
            .iter()
            .any(|it| it[0] != 0.0)
    );
    dx.stop_beep();

    // 元に戻すと、機器がないことを返す。
    dx.set_enable_sound_capture_flag(false).unwrap();
    assert!(is_unavailable(dx.play_sound_mem(
        &sound,
        PlayType::Back,
        true
    )));
}

#[test]
fn キャプチャの間は終わるまで待つ再生を拒否する() {
    let _lock = common::lock();
    let (dx, _output) = capturing();
    let capturing = Err(Error::Sound(SoundError::Capturing));
    let sound = load(&dx, &[3; 100]);
    let music = dx.load_music_mem_by_mem_image(&mono(&[4; 100])).unwrap();
    dx.play_music_mem(&music, PlayType::Loop).unwrap();
    assert_eq!(dx.play_sound_mem(&sound, PlayType::Normal, true), capturing);
    assert_eq!(dx.play_music_mem(&music, PlayType::Normal), capturing);
    // 鳴っていた曲を止めず、新しい音も鳴らさない。
    assert_eq!(values(&dx.capture_sound(1).unwrap()), [[4.0; 2]]);
}

#[test]
fn キャプチャの間もmidiを終わるまで待つ() {
    let _lock = common::lock();
    let midi = ManualMidiOutput::default();
    let dx = midi.apply(builder()).init().unwrap();
    dx.set_enable_sound_capture_flag(true).unwrap();
    // 長さが0の曲は、時計を進めなくても終わる。
    let music = dx.load_music_mem_by_mem_image(&empty_song()).unwrap();
    assert_eq!(dx.play_music_mem(&music, PlayType::Normal), Ok(()));
}

#[test]
fn 三d音響の変化を一度に受け取る数によらず滑らかにする() {
    let _lock = common::lock();
    let capture = |sizes: &[usize]| {
        let (dx, _output) = capturing();
        dx.set_create_3d_sound_flag(true);
        let sound = load(&dx, &[16384; 44100]);
        dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
        dx.capture_sound(BLOCK as u64).unwrap();
        let position = Vector::new(5.0, 0.0, 0.0);
        dx.set_3d_position_sound_mem(position, &sound).unwrap();
        let parts = (sizes.iter()).map(|&len| dx.capture_sound(len as u64).unwrap());
        parts.flat_map(|part| values(&part)).collect::<Vec<_>>()
    };
    let whole = capture(&[4 * BLOCK]);
    assert_ne!(whole[0], whole[BLOCK]);
    assert_eq!(capture(&[BLOCK, 3 * BLOCK]), whole);
}

#[test]
fn 追加した標本を受け取る() {
    let _lock = common::lock();
    let (dx, _output) = capturing();
    let format = SoundFormat::new(44100, 1, SampleFormat::I16);
    let player = dx.make_soft_sound_player(format).unwrap();
    for value in [1, -2, 3] {
        dx.add_one_data_soft_sound_player(&player, &[value])
            .unwrap();
    }
    dx.start_soft_sound_player(&player).unwrap();
    let captured = values(&dx.capture_sound(4).unwrap());
    assert_eq!(captured, both([1, -2, 3, 0]));
}

#[test]
fn 受け取れないときにエラーを返す() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    assert_eq!(
        dx.capture_sound(0).map(drop),
        Err(Error::Sound(SoundError::NotCapturing))
    );
    dx.set_enable_sound_capture_flag(true).unwrap();
    let sound = load(&dx, &[9; 10]);
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    for len in [u64::MAX, u64::MAX / 8] {
        assert_eq!(
            data_error(dx.capture_sound(len).map(drop)),
            SoundDataError::OutOfMemory
        );
    }
    // 失敗したときは、再生を進めない。
    assert_eq!(dx.current_position_sound_mem(&sound), Ok(0));
    assert_eq!(dx.capture_sound(0).unwrap().sample_num(), 0);
}

#[test]
fn 受け取った位置からすぐに変わる() {
    let _lock = common::lock();
    let (dx, _output) = capturing();
    let sound = load(&dx, &[100; 44100]);
    // 60分の1秒ずつ進む画面のように、ブロックの大きさと合わない間隔で操作する。
    for _ in 0..3 {
        dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
        assert_eq!(values(&dx.capture_sound(735).unwrap()), [[100.0; 2]; 735]);
        dx.stop_sound_mem(&sound, false).unwrap();
        assert_eq!(values(&dx.capture_sound(735).unwrap()), [[0.0; 2]; 735]);
    }
}
