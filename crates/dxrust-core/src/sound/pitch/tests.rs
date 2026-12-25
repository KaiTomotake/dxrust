use std::f64::consts::TAU;

use super::*;

const RATE: u32 = 8000;

/// `frequency`Hzの正弦波。右のチャンネルは、左の半分の大きさにする。
fn tone(frequency: f64, count: u32, sample: SampleFormat) -> PcmSound {
    let mut sound = SoftSound::new(SoundFormat::new(RATE, 2, sample), count.into()).unwrap();
    for index in 0..count {
        let value = (f64::from(index) * frequency / f64::from(RATE) * TAU).sin() as f32 * 0.5;
        sound.write_data_f(index.into(), 0, value).unwrap();
        sound.write_data_f(index.into(), 1, value * 0.5).unwrap();
    }
    sound.to_pcm().unwrap()
}

/// 音の中ほどの、左右の振幅と、1秒間に負から正に変わる回数を求める。
fn analyze(sound: &PcmSound) -> ([f64; 2], f64) {
    let sound = SoftSound::from_pcm(sound).unwrap();
    let count = sound.sample_num();
    let range = count / 4..count * 3 / 4;
    let read = |channel| {
        range
            .clone()
            .map(|at| f64::from(sound.read_data_f(at, channel).unwrap()))
            .collect::<Vec<_>>()
    };
    let channels = [read(0), read(1)];
    let level = |samples: &[f64]| {
        (samples.iter().map(|v| v * v).sum::<f64>() * 2.0 / samples.len() as f64).sqrt()
    };
    let crossings = channels[0]
        .windows(2)
        .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
        .count();
    let seconds = channels[0].len() as f64 / f64::from(RATE);
    (
        [level(&channels[0]), level(&channels[1])],
        crossings as f64 / seconds,
    )
}

#[track_caller]
fn assert_tone(sound: &PcmSound, frequency: f64, total: u64) {
    assert_eq!(sound.total_samples(), total);
    let (levels, actual) = analyze(sound);
    assert!(
        (actual / frequency - 1.0).abs() < 0.02,
        "{actual} != {frequency}"
    );
    assert!((levels[0] - 0.5).abs() < 0.03, "{levels:?}");
    assert!((levels[1] - 0.25).abs() < 0.015, "{levels:?}");
}

const NO_AREA: LoopArea = LoopArea {
    start: None,
    end: None,
};

#[test]
fn セントを倍率に変換する() {
    for (cents, ratio) in [
        (0.0, 1.0),
        (1200.0, 2.0),
        (-1200.0, 0.5),
        (2400.0, 4.0),
        (700.0, 1.498_307_076_876_681_5),
    ] {
        assert!((pitch_ratio(cents) - ratio).abs() < 1e-12);
    }
}

#[test]
fn 長さを変えずに音程を変える() {
    let sound = tone(400.0, 16000, SampleFormat::I16);
    for ratio in [0.25, 0.5, 0.8, 1.25, 2.0, 3.0, 4.0] {
        let (sound, area) = change_pitch(&sound, NO_AREA, ratio, 1.0).unwrap();
        assert_tone(&sound, 400.0 * ratio, 16000);
        assert_eq!(area, NO_AREA);
    }
}

#[test]
fn 大きく上げるときは2倍ずつ上げる() {
    let sound = tone(300.0, 8000, SampleFormat::F32);
    let raise = |sound: &PcmSound, ratio| change_pitch(sound, NO_AREA, ratio, 1.0).unwrap().0;
    let (once, twice) = (raise(&sound, 6.0), raise(&raise(&sound, 2.0), 2.0));
    let expected = raise(&twice, 1.5);
    for channel in 0..2 {
        let [actual, expected] = [&once, &expected].map(|sound| {
            let sound = SoftSound::from_pcm(sound).unwrap();
            (0..8000)
                .map(|at| sound.read_data_f(at, channel).unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(actual, expected);
    }
}

#[test]
fn 音程を変えずに長さを変える() {
    let sound = tone(400.0, 16000, SampleFormat::I16);
    for ratio in [0.5, 0.75, 1.5, 3.0] {
        let (sound, _) = change_pitch(&sound, NO_AREA, 1.0, ratio).unwrap();
        assert_tone(&sound, 400.0, (16000.0 * ratio) as u64);
    }
}

#[test]
fn 音程と長さを一緒に変える() {
    let sound = tone(400.0, 16000, SampleFormat::F64);
    let (sound, _) = change_pitch(&sound, NO_AREA, 1.5, 0.7001).unwrap();
    // 端数は捨てる。
    assert_tone(&sound, 600.0, 11201);
}

#[test]
fn 標本を浮動小数点数にし配置を引き継ぐ() {
    let format = SoundFormat {
        channel_mask: 0x7,
        ..SoundFormat::new(RATE, 3, SampleFormat::I16)
    };
    // 1024を割り切れないチャンネルの数で、まとめて読む範囲の境目も確かめる。
    let bytes: Vec<u8> = (0..3000_i16).flat_map(|v| (v * 10).to_le_bytes()).collect();
    let source = PcmSound::new(format, bytes).unwrap();
    let (sound, _) = change_pitch(&source, NO_AREA, 1.0, 1.0).unwrap();
    assert_eq!(
        sound.format(),
        SoundFormat {
            sample: SampleFormat::F32,
            ..format
        }
    );
    let sound = SoftSound::from_pcm(&sound).unwrap();
    for index in 0..3000 {
        let value = sound.read_data_f(index / 3, (index % 3) as usize).unwrap();
        assert_eq!(value, index as f32 * 10.0 / 32768.0);
    }
}

#[test]
fn ループ範囲を長さに合わせる() {
    let sound = tone(400.0, 1000, SampleFormat::I16);
    let change = |area: LoopArea, ratio| change_pitch(&sound, area, 1.5, ratio).unwrap().1;
    let end = LoopArea {
        start: None,
        end: Some(1000),
    };
    let start = LoopArea {
        start: Some(500),
        end: None,
    };
    assert_eq!(change((100..900).into(), 2.0), (200..1800).into());
    assert_eq!(change((101..901).into(), 0.5), (50..450).into());
    assert_eq!(change(start, 3.0).start, Some(1500));
    assert_eq!(change(start, 3.0).end, None);
    assert_eq!(change(end, 0.5).end, Some(500));
    assert_eq!(change(end, 0.5).start, None);
    // 短くしても、空の範囲や音の外の範囲にはしない。
    assert_eq!(change((500..501).into(), 0.01), (5..6).into());
    assert_eq!(change((999..1000).into(), 0.01), (9..10).into());
    assert_eq!(change((999..1000).into(), 0.0001), (0..1).into());
}

#[test]
fn 元の音に合わないループ範囲を拒む() {
    let sound = tone(400.0, 100, SampleFormat::I16);
    assert_eq!(
        change_pitch(&sound, (0..101).into(), 1.0, 2.0).unwrap_err(),
        Error::from(SoundDataError::PositionOutOfRange {
            position: 101,
            total: 100
        })
    );
    assert_eq!(
        change_pitch(&sound, (50..50).into(), 1.0, 2.0).unwrap_err(),
        Error::from(SoundDataError::EmptyLoopArea { start: 50, end: 50 })
    );
}

#[test]
fn 短い音と空の音を扱う() {
    for count in [0, 1, 2, 50] {
        for (pitch, length) in [(1.0, 0.001), (1024.0, 1.0), (1.0 / 1024.0, 1.0), (3.0, 7.0)] {
            let sound = tone(400.0, count, SampleFormat::I16);
            let (sound, _) = change_pitch(&sound, NO_AREA, pitch, length).unwrap();
            let expected = (f64::from(count) * length) as u64;
            assert_eq!(sound.total_samples(), expected.max(count.min(1).into()));
        }
    }
}

#[test]
fn 大きすぎる長さはメモリ不足とする() {
    let sound = tone(400.0, 100, SampleFormat::I16);
    for length in [1e16, 1e300] {
        assert_eq!(
            change_pitch(&sound, NO_AREA, 1.0, length).unwrap_err(),
            Error::from(SoundDataError::OutOfMemory)
        );
    }
}

#[test]
fn 範囲にない倍率を拒む() {
    let sound = tone(400.0, 100, SampleFormat::I16);
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for (pitch, length, expected) in [(bad, 1.0, "pitch_ratio"), (1.0, bad, "length_ratio")] {
            let error = change_pitch(&sound, NO_AREA, pitch, length).unwrap_err();
            assert!(
                matches!(error, Error::InvalidArgument { name, .. } if name == expected),
                "{error:?}"
            );
        }
    }
    let too_high = pitch_ratio(12001.0);
    assert!(change_pitch(&sound, NO_AREA, too_high, 1.0).is_err());
    assert!(change_pitch(&sound, NO_AREA, pitch_ratio(12000.0), 1.0).is_ok());
    assert!(change_pitch(&sound, NO_AREA, f64::MIN_POSITIVE, 1.0).is_ok());
}
