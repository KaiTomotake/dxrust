use std::f64::consts::{PI, TAU};

use super::*;

/// 60個の標本と、原典の`WriteTimeStretchSoftSoundData`(32ビット浮動小数点数、1000Hz)で変えた結果。
///
/// 長さの比が512分の1の倍数なので、原典の計算に、比を丸める誤差はない。
const SOURCE: [f32; 60] = [
    -11.0, 28.0, 57.0, 70.0, 42.0, 22.0, -4.0, -49.0, -59.0, -51.0, -50.0, -13.0, 27.0, 60.0, 55.0,
    55.0, 39.0, -9.0, -33.0, -48.0, -69.0, -49.0, -15.0, 2.0, 38.0, 61.0, 67.0, 32.0, 9.0, -16.0,
    -58.0, -61.0, -46.0, -39.0, 0.0, 38.0, 66.0, 54.0, 48.0, 27.0, -22.0, -43.0, -52.0, -65.0,
    -39.0, -2.0, 15.0, 47.0, 63.0, 61.0, 21.0, -4.0, -28.0, -64.0, -60.0, -38.0, -26.0, 13.0, 48.0,
    70.0,
];
#[rustfmt::skip]
const STRETCHED: [&[f32]; 4] = [
    &[
        -11.0, 28.0, 57.0, 70.0, 42.0, 22.0, -4.0, -49.0, -59.0, -51.0,
        -50.0, -13.0, 27.0909, 59.4545, 59.0909, 50.2727, 31.2727, -6.2727, -43.1818, -56.0,
        -54.2727, -49.9091, -13.0, 27.0, 60.0, 55.0, 55.0, 39.0, -9.0, -33.0,
        -48.0, -69.0, -49.0, -15.0, 2.0, 38.0, 61.0, 67.0, 32.0, 9.0,
        -16.0, -58.0, -61.0, -46.0, -39.0, 0.0, 38.0, 66.0, 54.0, 48.0,
        27.0, -22.0, -43.0, -52.0, -65.0, -39.0, -1.8182, 19.1818, 52.1818, 59.7273,
        55.0909, 24.2727, -15.4545, -38.9091, -54.1818, -64.5455, -39.0, -2.0, 15.0, 47.0,
        63.0, 61.0, 21.0, -4.0, -28.0, -64.0, -60.0, -38.0, -26.0, 13.0,
    ],
    &[
        -11.0, 28.0, 57.0, 70.0, 42.0, 22.0, -4.0, -49.0, -59.0, -51.0,
        -50.0, -13.0, 27.0909, 59.4545, 59.0909, 50.2727, 31.2727, -6.2727, -43.1818, -56.0,
        -54.2727, -49.9091, -13.0, 27.0, 60.0, 55.0, 55.0, 39.0, -9.0, -33.0,
        -48.0, -69.0, -49.0, -15.0, 2.0, 37.0833, 60.8333, 64.0, 39.6667, 21.5,
        -12.5, -43.4167, -52.3333, -63.25, -47.3333, -13.75, 2.0, 38.0, 61.0, 67.0,
        32.0, 9.0, -16.0, -58.0, -61.0, -46.0, -39.0, 0.0, 38.0, 65.0909,
        57.5455, 42.1818, 18.8182, -18.7273, -52.5455, -58.5455, -49.4545, -39.0, 0.0, 38.0,
        66.0, 54.0, 48.0, 27.0, -22.0, -43.0, -52.0, -65.0, -39.0, -2.0,
        15.0, 46.25, 63.5, 59.25, 30.0, 8.9167, -25.0, -51.75, -54.6667, -58.25,
        -36.8333, -0.75, 15.0, 47.0, 63.0, 61.0, 21.0, -4.0, -28.0, -64.0,
        -60.0, -38.0, -26.0, 16.4, 51.0, 67.3, 8.4, -2.0, -16.8, -44.8,
        -48.0, -34.2, -26.0, 13.0, 48.0, 70.0, 0.0, 0.0, 2.6, 19.2,
    ],
    &[
        -11.0, 27.9091, 57.5455, 65.9091, 46.7273, 29.7273, -6.7273, -38.8182, -51.0, -65.7273,
        -49.0909, -15.0, 2.0, 38.0, 61.0, 67.0, 32.0, 9.0, -16.0, -58.0,
        -61.0, -46.0, -39.0, -0.1818, 33.8182, 60.8182, 57.2727, 53.9091, 23.7273, -10.5455,
        -32.0909, -61.8182, -60.4545, -38.0, -26.0, 13.0, 48.0, 70.0, 0.0, 0.0,
    ],
    &[
        -11.0, 27.9091, 57.5455, 65.9091, 46.7273, 29.7273, -6.7273, -38.8182, -51.0, -65.7273,
        -49.0909, -15.0, 1.8182, 38.0, 62.3636, 62.2727, 39.2727, 18.8182, -19.8182, -47.0909,
        -53.6364, -63.2727, -39.0, -5.6, 6.8, 36.8, 57.0, 65.5, 8.4, -1.2,
    ],
];

const F32: SampleFormat = SampleFormat::F32;
const FORMATS: [SampleFormat; 6] = [
    SampleFormat::U8,
    SampleFormat::I16,
    SampleFormat::I24,
    SampleFormat::I32,
    SampleFormat::F32,
    SampleFormat::F64,
];

/// `values`をそのまま持つ、32ビット浮動小数点数の音。
fn floats(rate: u32, channels: u16, values: &[f32]) -> SoftSound {
    let bytes = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    let sound = PcmSound::new(SoundFormat::new(rate, channels, F32), bytes).unwrap();
    SoftSound::from_pcm(&sound).unwrap()
}

/// 1つのチャンネルの標本を返す。
fn channel(sound: &SoftSound, channel: usize) -> Vec<f32> {
    (0..sound.sample_num())
        .map(|position| sound.read_data_f(position, channel).unwrap())
        .collect()
}

fn stretch(source: &SoftSound, len: u64) -> SoftSound {
    let mut dest = SoftSound::new(source.format(), len).unwrap();
    source.write_time_stretch(&mut dest).unwrap();
    dest
}

fn shift(source: &SoftSound, len: u64) -> SoftSound {
    let mut dest = SoftSound::new(source.format(), len).unwrap();
    source.write_pitch_shift(&mut dest).unwrap();
    dest
}

#[track_caller]
fn assert_close(actual: &[f32], expected: impl IntoIterator<Item = f64>, tolerance: f64) {
    let mut count = 0;
    for (index, expected) in expected.into_iter().enumerate() {
        let actual = f64::from(actual[index]);
        assert!(
            (actual - expected).abs() <= tolerance,
            "{index}: {actual} != {expected}"
        );
        count += 1;
    }
    assert_eq!(count, actual.len());
}

// 作成と保存

#[test]
fn 無音の音を作る() {
    for sample in FORMATS {
        let format = SoundFormat::new(22050, 2, sample);
        let sound = SoftSound::new(format, 3).unwrap();
        assert_eq!(sound.format(), format);
        assert_eq!(sound.sample_num(), 3);
        assert_eq!(sound.data_image().len(), 3 * 2 * sample.bytes());
        assert_eq!(channel(&sound, 0), [0.0; 3], "{sample:?}");
        assert_eq!(channel(&sound, 1), [0.0; 3], "{sample:?}");
        assert_eq!(SoftSound::new(format, 0).unwrap().sample_num(), 0);
    }
}

#[test]
fn 作れない音を拒否する() {
    let format = SoundFormat::new(44100, 9, SampleFormat::I16);
    assert_eq!(
        SoftSound::new(format, 1),
        Err(SoundDataError::UnsupportedFormat {
            channels: 9,
            samples_per_sec: 44100
        })
    );
    let format = SoundFormat::new(44100, 2, SampleFormat::I16);
    // バイト数が、`isize`の範囲を超えるもの、`usize`の範囲を超えるもの、掛けると一周して小さくなるもの
    for sample_num in [u64::MAX / 8 + 1, u64::MAX, u64::MAX / 4 + 2] {
        assert_eq!(
            SoftSound::new(format, sample_num),
            Err(SoundDataError::OutOfMemory)
        );
    }
}

#[test]
fn 読み込んだ音の標本だけを複製する() {
    let format = SoundFormat::new(8000, 2, SampleFormat::U8);
    // 前奏の最後の1バイトは、組の途中なので捨てる。
    let intro = PcmSound::new(format, vec![1, 2, 3]).unwrap();
    let repeat = PcmSound::new(format, vec![4, 5, 6, 7]).unwrap();
    let sound = SoftSound::from_pcm(&PcmSound::with_intro(intro, repeat).unwrap()).unwrap();
    assert_eq!(sound.format(), format);
    assert_eq!(sound.data_image(), [1, 2, 4, 5, 6, 7]);
}

#[test]
fn wavの形式で保存する() {
    let mut sound = SoftSound::new(SoundFormat::new(8000, 1, SampleFormat::U8), 3).unwrap();
    sound.data_image_mut().copy_from_slice(&[10, 20, 30]);
    let mut file = Vec::new();
    sound.write_wav(&mut file).unwrap();
    // WAVの仕様どおりに並べたもの。奇数のデータの後に、大きさに含めない1バイトを置く。
    let expected = [
        b"RIFF".as_slice(),
        &40_u32.to_le_bytes(),
        b"WAVEfmt ",
        &16_u32.to_le_bytes(),
        &1_u16.to_le_bytes(),
        &1_u16.to_le_bytes(),
        &8000_u32.to_le_bytes(),
        &8000_u32.to_le_bytes(),
        &1_u16.to_le_bytes(),
        &8_u16.to_le_bytes(),
        b"data",
        &3_u32.to_le_bytes(),
        &[10, 20, 30, 0],
    ]
    .concat();
    assert_eq!(file, expected);

    // 偶数のデータの後には、何も置かない。
    let sound = SoftSound::new(sound.format(), 2).unwrap();
    let mut file = Vec::new();
    sound.write_wav(&mut file).unwrap();
    assert_eq!(file.len(), 44 + 2);
}

#[test]
fn 配置のある小数の音を保存する() {
    let format = SoundFormat {
        channel_mask: 0x3F,
        ..SoundFormat::new(48000, 6, F32)
    };
    let mut sound = SoftSound::new(format, 2).unwrap();
    for (index, bytes) in sound.data_image_mut().chunks_mut(4).enumerate() {
        bytes.copy_from_slice(&(index as f32 * 0.1).to_le_bytes());
    }
    let mut file = Vec::new();
    sound.write_wav(&mut file).unwrap();
    // `WAVEFORMATEXTENSIBLE`の定義どおりに並べたもの。
    let expected = [
        b"RIFF".as_slice(),
        &(4 + 48 + 12 + 8 + 48_u32).to_le_bytes(),
        b"WAVEfmt ",
        &40_u32.to_le_bytes(),
        &0xFFFE_u16.to_le_bytes(),
        &6_u16.to_le_bytes(),
        &48000_u32.to_le_bytes(),
        &(48000 * 24_u32).to_le_bytes(),
        &24_u16.to_le_bytes(),
        &32_u16.to_le_bytes(),
        &22_u16.to_le_bytes(),
        &32_u16.to_le_bytes(),
        &0x3F_u32.to_le_bytes(),
        // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        &[
            3, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71,
        ],
        b"fact",
        &4_u32.to_le_bytes(),
        &2_u32.to_le_bytes(),
        b"data",
        &48_u32.to_le_bytes(),
        sound.data_image(),
    ]
    .concat();
    assert_eq!(file, expected);
    let loaded = SoftSound::from_pcm(&PcmSound::from_wav(file).unwrap()).unwrap();
    assert_eq!(loaded, sound);
}

#[test]
fn 再生できる音に変換する() {
    let format = SoundFormat {
        channel_mask: 0xB,
        ..SoundFormat::new(8000, 3, SampleFormat::U8)
    };
    let mut sound = SoftSound::new(format, 2).unwrap();
    sound.data_image_mut().copy_from_slice(&[1, 2, 3, 4, 5, 6]);
    let pcm = sound.to_pcm().unwrap();
    assert_eq!(pcm.format(), format);
    assert_eq!(pcm.total_samples(), 2);
    assert_eq!(pcm.loop_area(), None);
    assert_eq!(SoftSound::from_pcm(&pcm).unwrap(), sound);
}

#[test]
fn 書き込みの失敗を返す() {
    let sound = SoftSound::new(SoundFormat::new(8000, 1, SampleFormat::U8), 3).unwrap();
    // 先頭の部分、標本、最後の1バイトのそれぞれで、書き込む場所が足りなくなる。
    for size in [43, 46, 47] {
        let mut buffer = vec![0; size];
        let error = sound.write_wav(&mut buffer.as_mut_slice()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WriteZero, "{size}");
    }
    let mut buffer = vec![0; 48];
    sound.write_wav(&mut buffer.as_mut_slice()).unwrap();
    // 偶数の長さなら、標本が最後に書き込むものになる。
    let sound = SoftSound::new(sound.format(), 2).unwrap();
    let mut buffer = vec![0; 45];
    let error = sound.write_wav(&mut buffer.as_mut_slice()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WriteZero);
}

// 標本の読み書き

#[test]
fn 整数で読み書きする() {
    // 書く値、格納されるバイト列、読める値
    type Case = (i32, &'static [u8], i32);
    let cases: [(SampleFormat, &[Case]); 6] = [
        (
            SampleFormat::U8,
            &[
                (0, &[0], 0),
                (255, &[255], 255),
                (-1, &[0], 0),
                (256, &[255], 255),
            ],
        ),
        (
            SampleFormat::I16,
            &[
                (-2, &[0xFE, 0xFF], -2),
                (32768, &[0xFF, 0x7F], 32767),
                (-32769, &[0x00, 0x80], -32768),
            ],
        ),
        (
            SampleFormat::I24,
            &[
                (0x01_0203, &[3, 2, 1], 0x01_0203),
                (-2, &[0xFE, 0xFF, 0xFF], -2),
                (8_388_608, &[0xFF, 0xFF, 0x7F], 8_388_607),
                (-8_388_609, &[0, 0, 0x80], -8_388_608),
            ],
        ),
        (
            SampleFormat::I32,
            &[
                (0x0102_0304, &[4, 3, 2, 1], 0x0102_0304),
                (i32::MIN, &[0, 0, 0, 0x80], i32::MIN),
            ],
        ),
        // 32768を1とする。0.5は0x3F000000、-1は0xBF800000。
        (
            SampleFormat::F32,
            &[
                (16384, &[0, 0, 0, 0x3F], 16384),
                (-32768, &[0, 0, 0x80, 0xBF], -32768),
            ],
        ),
        // 0.5は0x3FE0000000000000、-2は0xC000000000000000。
        (
            SampleFormat::F64,
            &[
                (16384, &[0, 0, 0, 0, 0, 0, 0xE0, 0x3F], 16384),
                (-65536, &[0, 0, 0, 0, 0, 0, 0, 0xC0], -65536),
            ],
        ),
    ];
    for (sample, cases) in cases {
        let bytes = sample.bytes();
        let mut sound = SoftSound::new(SoundFormat::new(44100, 3, sample), 3).unwrap();
        let silence = sound.data_image().to_vec();
        for &(value, stored, read) in cases {
            sound.write_data(1, 2, value).unwrap();
            assert_eq!(sound.read_data(1, 2), Ok(read), "{sample:?}, {value}");
            // 2組目の3つ目だけが変わる。
            let mut expected = silence.clone();
            expected[5 * bytes..6 * bytes].copy_from_slice(stored);
            assert_eq!(sound.data_image(), expected, "{sample:?}, {value}");
        }
    }
}

#[test]
fn 浮動小数点数の標本を最も近い整数で読む() {
    let unit = 1.0 / 32768.0;
    let values = [0.6 * unit, -0.6 * unit, 0.4 * unit, 1.5, f32::NAN];
    let sound = floats(44100, 1, &values);
    let read: Vec<_> = (0..5).map(|at| sound.read_data(at, 0).unwrap()).collect();
    assert_eq!(read, [1, -1, 0, 49152, 0]);

    let mut sound = SoftSound::new(SoundFormat::new(44100, 1, SampleFormat::F64), 1).unwrap();
    for (value, expected) in [(0.6, 1), (-0.6, -1), (0.4, 0)] {
        let value: f64 = value / 32768.0;
        sound.data_image_mut().copy_from_slice(&value.to_le_bytes());
        assert_eq!(sound.read_data(0, 0), Ok(expected));
    }
}

#[test]
fn 小数で読み書きする() {
    // 整数の形式では、-1から1までを2の(ビット数-1)乗倍して丸めた値になる。
    for (sample, scale, zero) in [
        (SampleFormat::U8, 128.0, 128),
        (SampleFormat::I16, 32768.0, 0),
        (SampleFormat::I24, 8_388_608.0, 0),
        (SampleFormat::I32, 2_147_483_648.0, 0),
    ] {
        let mut sound = SoftSound::new(SoundFormat::new(44100, 2, sample), 2).unwrap();
        let largest = (scale - 1.0) as i32;
        for (value, expected) in [
            (0.5, (scale * 0.5) as i32),
            (-0.25, (-scale * 0.25) as i32),
            (0.75 / scale, 1),
            (0.25 / scale, 0),
            (-0.75 / scale, -1),
            (1.0, largest),
            (7.0, largest),
            (-1.0, (-scale) as i32),
            (-7.0, (-scale) as i32),
            (f64::INFINITY, largest),
            (f64::NEG_INFINITY, (-scale) as i32),
            (f64::NAN, 0),
        ] {
            sound.write_data_f(1, 1, value as f32).unwrap();
            let actual = sound.read_data(1, 1).unwrap() - zero;
            assert_eq!(actual, expected, "{sample:?}, {value}");
            let read = f64::from(sound.read_data_f(1, 1).unwrap());
            // `f32`は、32ビットの整数の最大値を表せず、1に丸める。
            assert_eq!(read, f64::from((f64::from(expected) / scale) as f32));
        }
        assert_eq!(sound.read_data(1, 0), Ok(zero));
        assert_eq!(sound.read_data(0, 1), Ok(zero));
    }
    for sample in [SampleFormat::F32, SampleFormat::F64] {
        let mut sound = SoftSound::new(SoundFormat::new(44100, 2, sample), 2).unwrap();
        for value in [0.1, -3.5] {
            sound.write_data_f(1, 1, value).unwrap();
            assert_eq!(sound.read_data_f(1, 1), Ok(value));
        }
        sound.write_data_f(1, 1, f32::NAN).unwrap();
        assert_eq!(channel(&sound, 1), [0.0; 2]);
    }
}

#[test]
fn 浮動小数点数の形式に非数と無限大をそのまま書く() {
    let sound = |sample| SoftSound::new(SoundFormat::new(44100, 1, sample), 1).unwrap();
    let (mut single, mut double) = (sound(F32), sound(SampleFormat::F64));
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        single.write_data_f(0, 0, value).unwrap();
        assert_eq!(single.data_image(), value.to_le_bytes());
        double.write_data_f(0, 0, value).unwrap();
        assert_eq!(double.data_image(), f64::from(value).to_le_bytes());
    }
}

#[test]
fn 大きい値を整数で読むと範囲に収まる() {
    let values = [1e9, -1e9, f32::INFINITY, f32::NEG_INFINITY];
    let mut double = SoftSound::new(SoundFormat::new(44100, 1, SampleFormat::F64), 4).unwrap();
    for (position, value) in (0..).zip(values) {
        double.write_data_f(position, 0, value).unwrap();
    }
    for sound in [floats(44100, 1, &values), double] {
        let read: Vec<_> = (0..4).map(|at| sound.read_data(at, 0).unwrap()).collect();
        assert_eq!(read, [i32::MAX, i32::MIN, i32::MAX, i32::MIN]);
    }
}

#[test]
fn 倍精度の標本を整数で読み書きしても精度を失わない() {
    let mut sound = SoftSound::new(SoundFormat::new(44100, 1, SampleFormat::F64), 1).unwrap();
    // 16777217は、`f32`では表せない最も小さい正の整数。
    for value in [16_777_217, i32::MAX, i32::MIN] {
        sound.write_data(0, 0, value).unwrap();
        let stored = f64::from(value) / 32768.0;
        assert_eq!(sound.data_image(), stored.to_le_bytes());
        assert_eq!(sound.read_data(0, 0), Ok(value));
    }
    sound.write_data_f(0, 0, f32::NAN).unwrap();
    assert_eq!(sound.read_data(0, 0), Ok(0));
    for value in [f32::INFINITY, f32::NEG_INFINITY] {
        sound.write_data_f(0, 0, value).unwrap();
        assert_eq!(sound.read_data_f(0, 0), Ok(0.0));
    }
}

#[test]
fn 単精度の標本に範囲を超える整数を書く() {
    let mut sound = SoftSound::new(SoundFormat::new(44100, 1, F32), 1).unwrap();
    for (value, stored) in [(65536, 2.0_f32), (-98304, -3.0)] {
        sound.write_data(0, 0, value).unwrap();
        assert_eq!(sound.data_image(), stored.to_le_bytes());
    }
}

#[test]
fn 範囲にない標本を拒否する() {
    let mut sound = SoftSound::new(SoundFormat::new(44100, 2, SampleFormat::I16), 3).unwrap();
    let before = sound.clone();
    for position in [3, u64::MAX] {
        let error = SoundDataError::PositionOutOfRange { position, total: 3 };
        assert_eq!(sound.read_data(position, 0), Err(error.clone()));
        assert_eq!(sound.read_data_f(position, 0), Err(error.clone()));
        assert_eq!(sound.write_data(position, 0, 1), Err(error.clone()));
        assert_eq!(sound.write_data_f(position, 0, 1.0), Err(error));
    }
    for channel in [2, usize::MAX] {
        let error = SoundDataError::ChannelNotFound {
            channel,
            channels: 2,
        };
        assert_eq!(sound.read_data(0, channel), Err(error.clone()));
        assert_eq!(sound.read_data_f(0, channel), Err(error.clone()));
        assert_eq!(sound.write_data(0, channel, 1), Err(error.clone()));
        assert_eq!(sound.write_data_f(0, channel, 1.0), Err(error));
    }
    assert_eq!(sound, before);
    sound.write_data(2, 1, 1).unwrap();
    assert_eq!(sound.read_data(2, 1), Ok(1));
}

// 長さと音程の変更

#[test]
fn 原典と同じ波形で長さを変える() {
    let source = floats(1000, 1, &SOURCE);
    for expected in STRETCHED {
        let dest = stretch(&source, expected.len() as u64);
        // 期待値は小数点以下4桁までで、計算の誤差は、値(100未満)の`f32`の丸めを数回重ねた程度。
        assert_close(
            &channel(&dest, 0),
            expected.iter().map(|&v| f64::from(v)),
            1e-4,
        );
    }
}

/// 周期が`period`サンプルの、振幅0.5の正弦波。
fn sine(period: f64, len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| ((TAU * i as f64 / period).sin() * 0.5) as f32)
        .collect()
}

#[test]
fn 長さを変えても周期的な波形は変わらない() {
    // 周期が80サンプル(10ミリ秒)の波形は、周期ごとに加えても取り除いても、同じ波形が続く。
    let source = floats(8000, 1, &sine(80.0, 8000));
    for len in [
        2000, 3000, 4000, 7990, 7999, 8001, 8010, 12000, 16000, 40000,
    ] {
        let dest = channel(&stretch(&source, len), 0);
        // 終わりの20ミリ秒の2倍ほどは、元の音の終わりとの境目になる。長くすると、その部分も長くなる。
        let kept = len as usize - 320 * (len as usize).div_ceil(8000);
        assert_close(
            &dest[..kept],
            (0..kept).map(|i| (TAU * i as f64 / 80.0).sin() * 0.5),
            1e-5,
        );
    }
}

#[test]
fn 長さを変えても音の中の時刻の比が保たれる() {
    // 1秒の音の、0.5秒からだけ大きい音にする。
    let mut values = sine(80.0, 8000);
    values[..4000].iter_mut().for_each(|v| *v *= 0.01);
    let source = floats(8000, 1, &values);
    for len in [
        1500_u64, 2700, 4100, 5555, 7777, 8100, 9001, 13000, 15999, 30000,
    ] {
        let dest = channel(&stretch(&source, len), 0);
        let start = dest.iter().position(|v| v.abs() > 0.25).unwrap() as f64;
        // ずれは、1回に加えるか取り除く長さ(20ミリ秒まで)に収まる。長さを2倍ずつ変えると、ずれも2倍になる。
        let repeats = (len as f64 / 8000.0).log2().abs().ceil().max(1.0);
        let tolerance = 160.0 * 1.0_f64.max(len as f64 / 8000.0) * repeats + 20.0;
        let expected = len as f64 / 2.0;
        assert!((start - expected).abs() <= tolerance, "{len}: {start}");
        // 終わりまで音がある。
        let end = dest.iter().rposition(|v| v.abs() > 0.25).unwrap() as f64;
        assert!(end >= len as f64 - tolerance, "{len}: {end}");
    }
}

#[test]
fn 左右で同じ周期を使って長さを変える() {
    // 左の大きい音の周期が、右の小さい音にも使われる。別々に求めると、右は90サンプルになる。
    let left = sine(80.0, 8000);
    let right: Vec<f32> = sine(90.0, 8000).iter().map(|v| v * 0.01).collect();
    let interleaved: Vec<f32> = left
        .iter()
        .zip(&right)
        .flat_map(|(&l, &r)| [l, r])
        .collect();
    let dest = stretch(&floats(8000, 2, &interleaved), 16000);
    let expected = channel(&stretch(&floats(8000, 1, &left), 16000), 0);
    assert_eq!(channel(&dest, 0), expected);
    // 最初の1周期の後は、`80 + n`番目から`n`番目へ移す。
    let fade: Vec<f32> = channel(&dest, 1)[80..160].to_vec();
    assert_close(
        &fade,
        (0..80).map(|n| {
            let ratio = n as f64 / 80.0;
            f64::from(right[80 + n]) * (1.0 - ratio) + f64::from(right[n]) * ratio
        }),
        1e-8,
    );
}

#[test]
fn 短い音の長さを変える() {
    // 5ミリ秒より短い音は、終わりの後に無音が続くものとして扱う。
    let source = floats(44100, 1, &[0.5, -0.5]);
    for change in [stretch, shift] {
        for len in 0..12 {
            let dest = channel(&change(&source, len), 0);
            assert_eq!(dest.len() as u64, len);
            assert!(dest.iter().all(|v| v.abs() <= 1.0), "{dest:?}");
        }
        let empty = SoftSound::new(source.format(), 0).unwrap();
        assert_eq!(channel(&change(&empty, 3), 0), [0.0; 3]);
        assert_eq!(channel(&change(&source, 2), 0), [0.5, -0.5]);
    }
    assert_eq!(channel(&stretch(&source, 4), 0), [0.5, -0.5, 0.0, 0.0]);
    // 1サンプルが5ミリ秒より長い音でも終わる。
    for rate in [1, 49, 199] {
        let dest = stretch(&floats(rate, 1, &[0.25; 10]), 20);
        assert_eq!(channel(&dest, 0)[..18], [0.25; 18], "{rate}Hz");
    }
}

#[test]
fn 高すぎる周波数の音は上限の周波数とみなす() {
    // 384000Hzの10ミリ秒を周期とする波形。
    let source = floats(u32::MAX, 1, &sine(3840.0, 9600));
    let dest = channel(&stretch(&source, 14400), 0);
    assert_close(
        &dest[..9600],
        (0..9600).map(|i| (TAU * i as f64 / 3840.0).sin() * 0.5),
        1e-5,
    );
}

#[test]
fn 異なる形式の音には書き込まない() {
    let source = SoftSound::new(SoundFormat::new(44100, 2, SampleFormat::I16), 10).unwrap();
    for (rate, channels, sample) in [
        (22050, 2, SampleFormat::I16),
        (44100, 1, SampleFormat::I16),
        (44100, 2, SampleFormat::U8),
    ] {
        // 長さが同じでも異なっても拒否する。
        for len in [10, 20] {
            let mut dest = SoftSound::new(SoundFormat::new(rate, channels, sample), len).unwrap();
            let before = dest.clone();
            let error = Err(SoundDataError::FormatMismatch);
            assert_eq!(source.write_time_stretch(&mut dest), error);
            assert_eq!(source.write_pitch_shift(&mut dest), error);
            assert_eq!(dest, before);
        }
    }
}

#[test]
fn 三チャンネル以上で配置が異なる音には書き込まない() {
    let format = SoundFormat::new(44100, 3, SampleFormat::I16);
    let source = SoftSound::new(format, 10).unwrap();
    let masked = SoundFormat {
        channel_mask: 7,
        ..format
    };
    for len in [10, 20] {
        let mut dest = SoftSound::new(masked, len).unwrap();
        let error = Err(SoundDataError::FormatMismatch);
        assert_eq!(source.write_time_stretch(&mut dest), error);
        assert_eq!(source.write_pitch_shift(&mut dest), error);
    }
}

#[test]
fn 書き込み先の元の内容を残さない() {
    let format = SoundFormat::new(8000, 1, F32);
    for source_len in [0, 100, 200, 300] {
        let source = SoftSound::new(format, source_len).unwrap();
        let mut stretched = floats(8000, 1, &[0.5; 200]);
        let mut shifted = stretched.clone();
        source.write_time_stretch(&mut stretched).unwrap();
        source.write_pitch_shift(&mut shifted).unwrap();
        assert_eq!(channel(&stretched, 0), [0.0; 200], "{source_len}");
        assert_eq!(channel(&shifted, 0), [0.0; 200], "{source_len}");
    }
}

#[test]
fn どの形式でも長さと音程を変える() {
    let wave = sine(80.0, 8000);
    for sample in FORMATS {
        let format = SoundFormat::new(8000, 2, sample);
        let mut source = SoftSound::new(format, 8000).unwrap();
        for (position, value) in (0..).zip(&wave) {
            source.write_data_f(position, 0, *value).unwrap();
            source.write_data_f(position, 1, -value).unwrap();
        }
        // 元の値の丸めと、書き込むときの丸めは、それぞれ最小の単位の半分まで。
        let unit = match sample {
            SampleFormat::U8 => 1.0 / 128.0,
            SampleFormat::I16 => 1.0 / 32768.0,
            _ => 1.0 / 8_388_608.0,
        };
        let stretched = stretch(&source, 12000);
        let shifted = shift(&source, 4000);
        for (index, sign) in [(0, 0.5), (1, -0.5)] {
            assert_close(
                &channel(&stretched, index)[..11000],
                (0..11000).map(|i| (TAU * i as f64 / 80.0).sin() * sign),
                unit + 1e-5,
            );
            // 補間の係数の絶対値の和は1を超えるため、元の丸めの影響は大きくなりうる。
            assert_close(
                &channel(&shifted, index)[200..3800],
                (200..3800).map(|i| (TAU * i as f64 / 40.0).sin() * sign),
                2.0 * unit + 1e-4,
            );
        }
    }
}

#[test]
fn 三チャンネル以上でもすべてのチャンネルを変える() {
    let wave = sine(73.0, 4000);
    let values: Vec<f32> = wave.iter().flat_map(|&v| [0.0, v * 0.5, v]).collect();
    let source = floats(8000, 3, &values);
    let mono = floats(8000, 1, &wave);
    for change in [stretch, shift] {
        for len in [3000, 5500] {
            let dest = change(&source, len);
            let expected = channel(&change(&mono, len), 0);
            assert_eq!(channel(&dest, 0), vec![0.0; len as usize]);
            assert_close(
                &channel(&dest, 1),
                expected.iter().map(|&v| f64::from(v) * 0.5),
                1e-7,
            );
            assert_eq!(channel(&dest, 2), expected);
        }
    }
}

#[test]
fn 同じ長さの音にはそのまま複製する() {
    for sample in FORMATS {
        // 2チャンネルの音では、配置の指定の有無が違ってもよい。
        let format = SoundFormat::new(8000, 2, sample);
        let mut source = SoftSound::new(format, 50).unwrap();
        for (index, byte) in source.data_image_mut().iter_mut().enumerate() {
            *byte = (index * 37 % 251) as u8;
        }
        let masked = SoundFormat {
            channel_mask: 3,
            ..format
        };
        let mut stretched = SoftSound::new(masked, 50).unwrap();
        let mut shifted = stretched.clone();
        source.write_time_stretch(&mut stretched).unwrap();
        source.write_pitch_shift(&mut shifted).unwrap();
        assert_eq!(stretched.data_image(), source.data_image(), "{sample:?}");
        assert_eq!(shifted.data_image(), source.data_image(), "{sample:?}");
        // 書き込み先の形式は変えない。
        assert_eq!(stretched.format(), masked);
        assert_eq!(shifted.format(), masked);
    }
}

/// 補間の係数。`x`は中心からの距離で、64以上では0。
fn kernel(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else if x.abs() >= 64.0 {
        0.0
    } else {
        (PI * x).sin() / (PI * x) * (0.5 + 0.5 * (PI * x / 64.0).cos())
    }
}

#[test]
fn 窓をかけたsinc関数で補間する() {
    let mut values = [0.0; 200];
    values[100] = 1.0;
    let source = floats(44100, 1, &values);
    // 係数の表を直線で補う誤差は、2階微分の最大値(円周率の2乗の3分の1)と刻み幅512分の1から、160万分の3ほど。
    let doubled = channel(&shift(&source, 400), 0);
    assert_close(
        &doubled,
        (0..400).map(|i| kernel(i as f64 / 2.0 - 100.0)),
        2e-6,
    );
    let longer = channel(&shift(&source, 270), 0);
    assert_close(
        &longer,
        (0..270).map(|i| kernel(i as f64 * 200.0 / 270.0 - 100.0)),
        2e-6,
    );
    // 減らすときは、幅を広げ、その分だけ小さくする。
    let halved = channel(&shift(&source, 100), 0);
    assert_close(
        &halved,
        (0..100).map(|i| 0.5 * kernel((i as f64 * 2.0 - 100.0) * 0.5)),
        2e-6,
    );
    let shorter = channel(&shift(&source, 150), 0);
    assert_close(
        &shorter,
        (0..150).map(|i| 0.75 * kernel((i as f64 / 0.75 - 100.0) * 0.75)),
        2e-6,
    );
}

#[test]
fn 音程を変えると周期が長さに比例する() {
    let source = floats(44100, 1, &sine(100.0, 10000));
    for len in [5000, 7500, 9999, 10001, 13000, 30000] {
        let dest = channel(&shift(&source, len), 0);
        let period = 100.0 * len as f64 / 10000.0;
        // 端では、元の音の外を無音として補間するため、比べない。
        let edge = 64 * (len as usize / 10000 + 1);
        let range = edge..len as usize - edge;
        assert_close(
            &dest[range.clone()],
            range.map(|i| (TAU * i as f64 / period).sin() * 0.5),
            1e-4,
        );
    }
}

#[test]
fn 音を高くしたときに表せない成分を取り除く() {
    // 周期が3サンプルの音は、長さを半分にすると、周期が1.5サンプルになり表せない。
    let dest = channel(&shift(&floats(44100, 1, &sine(3.0, 10000)), 5000), 0);
    assert_close(&dest[64..4936], (64..4936).map(|_| 0.0), 1e-4);
}

// 周波数の解析

/// 定義どおりに計算した離散フーリエ変換。前半だけを、標本の数の半分で割って返す。
fn dft(samples: &[f64]) -> Vec<[f64; 2]> {
    let len = samples.len();
    (0..len / 2)
        .map(|k| {
            let (mut real, mut imag) = (0.0, 0.0);
            for (n, sample) in samples.iter().enumerate() {
                let angle = TAU * ((k * n) % len) as f64 / len as f64;
                real += sample * angle.cos();
                imag -= sample * angle.sin();
            }
            [real, imag].map(|v| v / (len / 2) as f64)
        })
        .collect()
}

/// 規則性のない標本。
fn noise(len: usize) -> Vec<f32> {
    let mut state = 12345_u32;
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) as f32 / 32768.0 - 1.0
        })
        .collect()
}

#[test]
fn 定義どおりのdftと一致する() {
    let values = noise(2 * 2048 + 20);
    let sound = floats(44100, 2, &values);
    let samples = |channel: Option<usize>, len: usize| -> Vec<f64> {
        values[2 * 5..][..2 * len]
            .chunks(2)
            .map(|frame| match channel {
                Some(channel) => frame[channel].into(),
                None => (f64::from(frame[0]) + f64::from(frame[1])) / 2.0,
            })
            .collect()
    };
    for len in [16, 32, 64, 128, 256, 512, 1024, 2048] {
        for channel in [None, Some(0), Some(1)] {
            let expected = dft(&samples(channel, len));
            let mut buffer = vec![9.0; len / 2];
            sound.fft_vibration(channel, 5, len, &mut buffer).unwrap();
            // 値は2以下なので、`f32`への丸めは1.2e-7まで。左右の平均も`f32`で丸める。
            assert_close(
                &buffer,
                expected.iter().map(|[real, imag]| real.hypot(*imag)),
                5e-7,
            );
            let (mut real, mut imag) = (vec![9.0; len / 2], vec![9.0; len / 2]);
            sound
                .fft_vibration_base(channel, 5, len, &mut real, &mut imag)
                .unwrap();
            assert_close(&real, expected.iter().map(|value| value[0]), 5e-7);
            assert_close(&imag, expected.iter().map(|value| value[1]), 5e-7);
        }
    }
}

#[test]
fn 正弦波の周波数だけに振幅が出る() {
    for len in [16_usize, 4096, 65536] {
        for bin in [1, 5, len / 2 - 1] {
            let wave: Vec<f32> = (0..len)
                .map(|i| ((TAU * ((bin * i) % len) as f64 / len as f64).sin() * 0.75) as f32)
                .collect();
            let sound = floats(44100, 1, &wave);
            let mut buffer = vec![0.0; len / 2];
            sound.fft_vibration(None, 0, len, &mut buffer).unwrap();
            assert_close(
                &buffer,
                (0..len / 2).map(|i| if i == bin { 0.75 } else { 0.0 }),
                1e-6,
            );
            let mut real = buffer.clone();
            sound
                .fft_vibration_base(Some(0), 0, len, &mut real, &mut buffer)
                .unwrap();
            assert!((buffer[bin] + 0.75).abs() < 1e-6, "正弦波は虚部が負になる");
        }
    }
}

#[test]
fn 整数の形式の音を解析する() {
    for sample in FORMATS {
        let mut sound = SoftSound::new(SoundFormat::new(44100, 3, sample), 16).unwrap();
        for position in 0..16 {
            // 2サンプルごとに符号が変わる、周期が4サンプルの音。4番目の周波数に当たる。
            let value = if position % 4 < 2 { 0.5 } else { -0.5 };
            sound.write_data_f(position, 1, value).unwrap();
        }
        let mut buffer = [0.0; 8];
        for (channel, scale) in [
            (Some(0), 0.0),
            (Some(1), 1.0),
            (Some(2), 0.0),
            (None, 1.0 / 3.0),
        ] {
            sound.fft_vibration(channel, 0, 16, &mut buffer).unwrap();
            // 矩形波の基本波の振幅を、定義から求める。
            let expected = 0.5_f64.hypot(0.5) * scale;
            assert_close(
                &buffer,
                (0..8).map(|i| if i == 4 { expected } else { 0.0 }),
                1e-6,
            );
        }
    }
}

#[test]
fn 最後のチャンネルも平均に含める() {
    let values: Vec<f32> = noise(16).iter().flat_map(|&v| [0.0, 0.0, v]).collect();
    let sound = floats(44100, 3, &values);
    let (mut average, mut last) = ([0.0; 8], [0.0; 8]);
    sound.fft_vibration(None, 0, 16, &mut average).unwrap();
    sound.fft_vibration(Some(2), 0, 16, &mut last).unwrap();
    assert_close(&average, last.map(|v| f64::from(v) / 3.0), 1e-7);
}

#[test]
fn 極端に大きい値の平均があふれない() {
    let sound = floats(44100, 2, &[f32::MAX; 32]);
    let mut buffer = [0.0; 8];
    sound.fft_vibration(None, 0, 16, &mut buffer).unwrap();
    // 直流は2倍の値になり、`f32`では表せない。
    assert_eq!(buffer[0], f32::INFINITY);
    assert_eq!(buffer[1..], [0.0; 7]);
}

#[test]
fn 指定した長さに等分して平均する() {
    let values = noise(16);
    let sound = floats(44100, 1, &values);
    let samples: Vec<f64> = values.iter().map(|&v| v.into()).collect();
    let spectrum = dft(&samples);
    let amplitude: Vec<f64> = spectrum.iter().map(|[r, i]| r.hypot(*i)).collect();
    // 8個の値を並べた線の、`start`から`end`までの平均。
    let average = |values: &dyn Fn(usize) -> f64, start: f64, end: f64| {
        let sum: f64 = (0..8)
            .map(|i| {
                let overlap = (end.min(i as f64 + 1.0) - start.max(i as f64)).max(0.0);
                values(i) * overlap
            })
            .sum();
        sum / (end - start)
    };
    for len in [1_usize, 2, 3, 5, 7, 8, 12, 16, 100] {
        let width = 8.0 / len as f64;
        let expected = |values: &dyn Fn(usize) -> f64| -> Vec<f64> {
            (0..len)
                .map(|i| average(values, i as f64 * width, (i + 1) as f64 * width))
                .collect()
        };
        let mut buffer = vec![0.0; len];
        sound.fft_vibration(None, 0, 16, &mut buffer).unwrap();
        assert_close(&buffer, expected(&|i| amplitude[i]), 5e-7);
        let mut imag = buffer.clone();
        sound
            .fft_vibration_base(None, 0, 16, &mut buffer, &mut imag)
            .unwrap();
        assert_close(&buffer, expected(&|i| spectrum[i][0]), 5e-7);
        assert_close(&imag, expected(&|i| spectrum[i][1]), 5e-7);
    }
    sound.fft_vibration(None, 0, 16, &mut []).unwrap();
}

#[test]
fn 標本が足りなければ使う数を半分にする() {
    let values = noise(100);
    let sound = floats(44100, 1, &values);
    // 終わりまでの標本の数と、使う数
    for (position, used) in [(0, 64), (36, 64), (37, 32), (68, 32), (69, 16), (84, 16)] {
        let mut buffer = vec![0.0; 8];
        sound
            .fft_vibration(None, position, 65536, &mut buffer)
            .unwrap();
        let mut expected = vec![9.0; 8];
        sound
            .fft_vibration(None, position, used, &mut expected)
            .unwrap();
        assert_eq!(buffer, expected, "{position}");
        // 使う数が違えば、結果も異なる。
        if used > 16 {
            sound
                .fft_vibration(None, position, used / 2, &mut expected)
                .unwrap();
            assert_ne!(buffer, expected);
        }
    }
}

#[test]
fn 解析できない指定を拒否する() {
    let sound = floats(44100, 2, &noise(200_000));
    let mut buffer = [7.0; 8];
    let mut other = [7.0; 8];
    let mut check = |channel, position, sample_num| {
        let result = sound.fft_vibration(channel, position, sample_num, &mut buffer);
        let base = sound.fft_vibration_base(channel, position, sample_num, &mut buffer, &mut other);
        assert_eq!(result, base);
        assert_eq!(
            (buffer, other),
            ([7.0; 8], [7.0; 8]),
            "失敗したら書き換えない"
        );
        result.unwrap_err()
    };
    for sample_num in [0, 1, 8, 15, 17, 48, 65535, 131_072, usize::MAX] {
        assert!(matches!(
            check(None, 0, sample_num),
            Error::InvalidArgument {
                name: "sample_num",
                ..
            }
        ));
    }
    for position in [100_000 - 15, 100_000, u64::MAX] {
        assert!(matches!(
            check(None, position, 1024),
            Error::InvalidArgument {
                name: "position",
                ..
            }
        ));
    }
    assert_eq!(
        check(Some(2), 0, 16),
        SoundDataError::ChannelNotFound {
            channel: 2,
            channels: 2
        }
        .into()
    );
    assert!(matches!(
        sound.fft_vibration_base(None, 0, 16, &mut buffer, &mut other[..7]),
        Err(Error::InvalidArgument {
            name: "imag_buffer",
            ..
        })
    ));
    assert!(matches!(
        sound.fft_vibration_base(None, 0, 16, &mut buffer[..7], &mut other),
        Err(Error::InvalidArgument {
            name: "imag_buffer",
            ..
        })
    ));
    sound
        .fft_vibration(None, 100_000 - 16, 65536, &mut buffer)
        .unwrap();
}

#[test]
fn 標本を表示しない() {
    let sound = SoftSound::new(SoundFormat::new(44100, 1, SampleFormat::U8), 3).unwrap();
    let text = format!("{sound:?}");
    assert!(text.contains("sample_num: 3"), "{text}");
    assert!(!text.contains("128"), "{text}");
}
