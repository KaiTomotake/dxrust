//! OSのコーデックで読む音の試験。
//!
//! 圧縮したWAVファイルの一部は、仕様から組み立てて、復号した値の一致を確かめる。ほかは、計算して作った波形をOSの
//! 符号化器で変換し、元の波形と照合する。試験データの作り方は`common/sound_codec.rs`にある。
#![cfg(windows)]

mod common;

use std::{
    io::{self, Cursor, ErrorKind, Read, Seek, SeekFrom},
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

use common::{
    TempDir,
    sound::{area, data_error, manual, wav, wav_file},
    sound_codec::{
        Coded,
        G711_A,
        G711_MU,
        GSM610,
        IMA_ADPCM,
        MP3,
        MS_ADPCM,
        Wave,
        g711,
        ima_adpcm,
        ms_adpcm,
    },
};
use dxrust::{
    BaseImage,
    ColorData,
    CoreError,
    Dx,
    Error,
    FileError,
    FindIterator,
    GraphOptions,
    PlayType,
    ReadSoundFunction,
    SampleFormat,
    SoftSound,
    Sound,
    SoundDataError,
    SoundDataType,
    SoundFormat,
    Stream,
    StreamFunction,
    StreamLoop,
    StreamSound,
    get_color,
    testing::{ManualSoundOutput, sound_count, wait_stream_sound},
    windows::{
        Win32::Media::MediaFoundation::{
            MFAudioFormat_AAC,
            MFAudioFormat_FLAC,
            MFAudioFormat_MP3,
            MFAudioFormat_WMAudioV9,
        },
        core::GUID,
    },
};

const TYPES: [SoundDataType; 3] = [
    SoundDataType::MemNoPress,
    SoundDataType::MemPress,
    SoundDataType::File,
];

const ONCE: StreamLoop = StreamLoop::Count(0);

/// 標本を、チャンネルの順に並べた16ビットの整数で返す。
fn samples(sound: &SoftSound) -> Vec<i16> {
    let format = sound.format();
    let bytes = sound.data_image();
    match format.sample {
        SampleFormat::I16 => (bytes.as_chunks::<2>().0.iter())
            .map(|bytes| i16::from_le_bytes(*bytes))
            .collect(),
        // 復号器が浮動小数点数や32ビットを選んでも、同じ値として比べる。
        _ => (0..sound.sample_num())
            .flat_map(|position| (0..format.channels).map(move |channel| (position, channel)))
            .map(|(position, channel)| {
                let value = sound.read_data_f(position, channel.into()).unwrap();
                (value * 32768.0).round() as i16
            })
            .collect(),
    }
}

/// 続きの`count`組の標本を受け取り、16ビットの整数の大きさにして返す。
fn render(dx: &Dx, output: &ManualSoundOutput, sound: &Sound, count: usize) -> Vec<[f32; 2]> {
    let mut frames = Vec::new();
    while frames.len() < count {
        wait_stream_sound(dx, sound);
        frames.extend(output.render(1));
    }
    frames.truncate(count);
    for value in frames.as_flattened_mut() {
        *value *= 32768.0;
    }
    frames
}

fn is_read_error<T: std::fmt::Debug>(result: Result<T, Error>) -> bool {
    match result {
        Err(Error::Core(CoreError::Sound(SoundDataError::Read { source }))) => {
            source.kind() == ErrorKind::PermissionDenied
        }
        other => panic!("{other:?}"),
    }
}

// 仕様から組み立てたWAVファイル

#[test]
fn 仕様から組み立てた圧縮音を正確に復号する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    // G.711の表にある、両端と0の近くの値。
    let anchors = [
        (
            G711_MU,
            [0x00, 0x80, 0x7F, 0xFF, 0xFE],
            [-32124, 32124, 0, 0, 8],
        ),
        (
            G711_A,
            [0x2A, 0xAA, 0x55, 0xD5, 0xD4],
            [-32256, 32256, -8, 8, 24],
        ),
    ];
    for (tag, codes, expected) in anchors {
        let format = g711(tag, 1, 0).format;
        let sound = dx
            .load_soft_sound_from_mem_image(&wav_file(&format, &codes, &[], None))
            .unwrap();
        assert_eq!(samples(&sound), expected, "{tag}");
    }
    for channels in [1, 2] {
        for (name, coded) in [
            ("A-law", g711(G711_A, channels, 10_000)),
            ("μ-law", g711(G711_MU, channels, 10_000)),
            ("IMA ADPCM", ima_adpcm(channels, 5)),
            ("MS ADPCM", ms_adpcm(channels, 7)),
        ] {
            let sound = dx
                .load_soft_sound_from_mem_image(&coded.wav(None, None))
                .unwrap();
            let format = SoundFormat::new(44100, channels, SampleFormat::I16);
            assert_eq!(sound.format(), format, "{name}");
            let actual = samples(&sound);
            let differs = actual.iter().zip(&coded.samples).position(|(a, b)| a != b);
            assert_eq!(differs, None, "{name}、{channels}チャンネル");
            assert_eq!(actual.len(), coded.samples.len(), "{name}");
        }
    }
}

#[test]
fn 圧縮したwavの長さとループ範囲を決める() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let coded = ima_adpcm(1, 3);
    // 1ブロックは、4バイトの先頭の部分と、1020バイトの4ビットの標本からなる。
    let (block, total) = (2041, 6123);
    for data_type in TYPES {
        dx.set_create_sound_data_type(data_type);
        let load = |fact, smpl| {
            dx.load_sound_mem_by_mem_image(&coded.wav(fact, smpl))
                .unwrap()
        };
        for (fact, expected) in [
            (None, total),
            (Some(total as u32), total),
            (Some(total as u32 - 1), total - 1),
            // 最後のブロックに1つだけ標本がある。
            (Some(total as u32 - block + 1), total - u64::from(block) + 1),
            // 1ブロック以上短い値と、長い値は、間違いとみなす。
            (Some(total as u32 - block), total),
            (Some(total as u32 + 1), total),
            (Some(0), total),
        ] {
            let sound = load(fact, None);
            assert_eq!(dx.sound_total_sample(&sound), Ok(expected), "{fact:?}");
        }
        let sound = load(None, Some((3000, 4999)));
        let loop_area = dx.loop_area_sample_pos_sound_mem(&sound);
        assert_eq!(loop_area, Ok(area(3000, 5000)));
        // 切った長さに合わせる。
        let sound = load(Some(5000), Some((3000, 5999)));
        let loop_area = dx.loop_area_sample_pos_sound_mem(&sound);
        assert_eq!(loop_area, Ok(area(3000, 5000)));

        // 最後の、ブロックに満たない部分は捨てる。
        let mut cut = ima_adpcm(1, 3);
        cut.data.truncate(1024 * 2 + 1023);
        let sound = dx
            .load_sound_mem_by_mem_image(&cut.wav(None, None))
            .unwrap();
        assert_eq!(dx.sound_total_sample(&sound), Ok(4082));
    }
}

#[test]
fn 圧縮したwavをどの種類でも同じように再生する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual();
    for (name, coded) in [
        ("μ-law", g711(G711_MU, 2, 30_000)),
        ("IMA ADPCM", ima_adpcm(2, 15)),
        ("MS ADPCM", ms_adpcm(2, 15)),
    ] {
        let total = coded.samples.len() / 2;
        let frames: Vec<_> = (coded.samples.as_chunks::<2>().0.iter())
            .map(|frame| frame.map(f32::from))
            .collect();
        // ブロックの途中から途中までを繰り返す。
        let (start, end) = (5001, 20_003);
        let path = dir.write(
            "圧縮.wav",
            coded.wav(None, Some((start as u32, end as u32 - 1))),
        );
        for data_type in TYPES {
            let check = |actual: &[[f32; 2]], from: usize| {
                for (index, actual) in actual.iter().enumerate() {
                    let mut position = from + index;
                    if position >= end {
                        position = start + (position - start) % (end - start);
                    }
                    assert_eq!(
                        actual, &frames[position],
                        "{name}、{data_type:?}、{position}"
                    );
                }
            };
            dx.set_create_sound_data_type(data_type);
            let sound = dx.load_sound_mem(&path).unwrap();
            assert_eq!(dx.sound_total_sample(&sound), Ok(total as u64));
            dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
            check(&render(&dx, &output, &sound, 40_000), 0);
            for position in [19_000, 2041, 0, 4096] {
                dx.set_current_position_sound_mem(position as u64, &sound)
                    .unwrap();
                check(&render(&dx, &output, &sound, 2000), position);
            }
        }
    }
}

// 使う処理の選択とエラー

#[test]
fn コーデックがなければエラーを返す() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    // どのコーデックにも割り当てられていない形式タグ。
    let mut unknown = g711(G711_MU, 1, 1000);
    unknown.format[..2].copy_from_slice(&0x7A7A_u16.to_le_bytes());
    let unknown = unknown.wav(None, None);
    use ReadSoundFunction::{Acm, MediaFoundation, Pcm};
    for data_type in TYPES {
        dx.set_create_sound_data_type(data_type);
        let error = |image: &[u8]| data_error(dx.load_sound_mem_by_mem_image(image));
        dx.set_disable_read_sound_function_mask(&[]);
        assert_eq!(
            error(&unknown),
            SoundDataError::UnsupportedSampleFormat {
                format_tag: 0x7A7A,
                bits_per_sample: 8
            }
        );
        // dxrustの処理を使わなければ、OSのエラーを返す。
        dx.set_disable_read_sound_function_mask(&[Pcm, MediaFoundation]);
        let result = error(&unknown);
        assert!(
            // MMSYSERR_NODRIVERか、ACMERR_NOTPOSSIBLE。`acmFormatSuggest`は、どちらも返すことがある。
            matches!(
                result,
                SoundDataError::CodecUnavailable { code: 6 | 512, .. }
            ),
            "{result:?}"
        );
        // 0で割って異常終了するコーデックがあるので、渡さない。
        let gsm = || {
            let mut coded = g711(G711_MU, 1, 650);
            coded.format = [GSM610, 1].map(u16::to_le_bytes).concat();
            coded
                .format
                .extend([8000, 1625].map(u32::to_le_bytes).concat());
            coded
                .format
                .extend([65, 0, 2, 320].map(u16::to_le_bytes).concat());
            coded
        };
        let edit = |mut coded: Coded, range: std::ops::Range<usize>, value: u16| {
            coded.format[range.clone()].fill(0);
            coded.format[range.start..range.start + 2].copy_from_slice(&value.to_le_bytes());
            coded.wav(None, None)
        };
        for range in [2..4, 4..8] {
            assert!(matches!(
                error(&edit(ima_adpcm(1, 1), range, 0)),
                SoundDataError::UnsupportedFormat { .. }
            ));
        }
        let mut uneven = ima_adpcm(2, 4);
        uneven.format[12..14].copy_from_slice(&2012_u16.to_le_bytes());
        uneven.format[18..20].copy_from_slice(&2005_u16.to_le_bytes());
        let uneven = uneven.wav(None, None);
        for image in [
            // nAvgBytesPerSec、nBlockAlign
            edit(ima_adpcm(1, 1), 8..12, 0),
            edit(ima_adpcm(1, 1), 12..14, 0),
            edit(g711(G711_MU, 1, 1000), 12..14, 0),
            // wSamplesPerBlock。nBlockAlignに合わない値を渡すと、範囲外を読み書きするコーデックがある。
            edit(ima_adpcm(1, 1), 18..20, 0),
            edit(ima_adpcm(2, 1), 18..20, 1701),
            edit(ima_adpcm(2, 1), 18..20, 51781),
            // 2つの値は合うが、チャンネルごとに4バイトずつの並びに合わない。
            uneven,
            edit(ms_adpcm(2, 1), 18..20, 0),
            edit(ms_adpcm(2, 1), 18..20, u16::MAX),
            // ブロックの先頭の情報より小さい、nBlockAlign。
            edit(ms_adpcm(2, 1), 12..14, 1),
            edit(gsm(), 18..20, 0),
            edit(gsm(), 18..20, 321),
        ] {
            let result = error(&image);
            assert!(
                matches!(result, SoundDataError::InvalidWav { .. }),
                "{result:?}"
            );
        }
        // MPEG音声では、値を直して渡すので、異常終了しない。中身はMPEG音声ではないので、復号の結果は決まらない。
        let mpeg = |tag: u16, byte_rate: u32| {
            let mut coded = g711(G711_MU, 1, 1000);
            coded.format[..2].copy_from_slice(&tag.to_le_bytes());
            coded.format[8..12].copy_from_slice(&byte_rate.to_le_bytes());
            coded.wav(None, None)
        };
        let mpegs = [0x0050, MP3]
            .map(|tag| [0, 1, 999, 0x0400_1F40, 0x8000_0000].map(|rate| mpeg(tag, rate)));
        for image in mpegs.as_flattened() {
            let _ = dx.load_sound_mem_by_mem_image(image);
        }
        // `cbSize`が0で、wSamplesPerBlockがない。
        let mut short = ms_adpcm(1, 1);
        short.format.truncate(18);
        assert!(matches!(
            error(&short.wav(None, None)),
            SoundDataError::InvalidWav { .. }
        ));
        let mut no_data = ima_adpcm(1, 1).wav(None, None);
        let at = no_data.windows(4).position(|id| id == b"data").unwrap();
        no_data[at..at + 4].copy_from_slice(b"none");
        assert!(matches!(error(&no_data), SoundDataError::InvalidWav { .. }));
        dx.set_disable_read_sound_function_mask(&[Pcm, Acm]);
        // Media Foundationには、直した値を渡せない。
        for image in mpegs.as_flattened() {
            let result = error(image);
            assert!(
                matches!(result, SoundDataError::InvalidWav { .. }),
                "{result:?}"
            );
        }
        assert!(matches!(
            error(&unknown),
            SoundDataError::UnknownFileFormat
                | SoundDataError::CodecUnavailable { .. }
                | SoundDataError::Codec { .. }
        ));
    }
}

#[test]
fn 形式の情報が短くても安全に扱う() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    // 省略された情報を補って復号するコーデックもあるので、読めるかどうかは確かめない。
    for coded in [ms_adpcm(2, 2), ima_adpcm(2, 2)] {
        for len in 0..coded.format.len() {
            let image = wav_file(&coded.format[..len], &coded.data, &[], None);
            let result = dx.load_soft_sound_from_mem_image(&image);
            if len < 16 {
                assert!(matches!(
                    data_error(result),
                    SoundDataError::InvalidWav { .. }
                ));
            } else if len < 20 || result.is_err() {
                // 1ブロックのサンプル数がないものは、必ず拒否する。
                assert!(matches!(
                    data_error(result),
                    SoundDataError::UnsupportedSampleFormat { .. }
                ));
            }
        }
    }
}

#[test]
fn 使わない処理を飛ばして次の処理で読む() {
    use ReadSoundFunction::{Acm, MediaFoundation, Ogg, Pcm};

    let _lock = common::lock();
    let (dx, _output) = manual();
    let pcm_samples: Vec<_> = (0..5000).map(|value| value * 6 - 15000).collect();
    let pcm = wav(44100, 2, &pcm_samples, None);
    let coded = ima_adpcm(2, 2);
    let compressed = coded.wav(None, None);
    let unknown = SoundDataError::UnknownFileFormat;
    let unsupported = SoundDataError::UnsupportedSampleFormat {
        format_tag: IMA_ADPCM,
        bits_per_sample: 4,
    };
    for data_type in TYPES {
        let load = |disabled: &[ReadSoundFunction], image: &[u8]| {
            dx.set_disable_read_sound_function_mask(disabled);
            let mut stream = StreamSound::new();
            dx.add_stream_sound_mem_to_mem(&mut stream, image, ONCE, data_type)
                .map(|()| stream.total_samples())
        };
        assert_eq!(load(&[], &pcm), Ok(2500));
        assert_eq!(load(&[Pcm], &pcm), Ok(2500));
        assert_eq!(load(&[Pcm, Ogg, MediaFoundation], &pcm), Ok(2500));
        assert_eq!(load(&[Pcm, Ogg, Acm], &pcm), Ok(2500));
        let error = data_error(load(&[Pcm, Ogg, Acm, MediaFoundation], &pcm));
        assert_eq!(error, unknown);
        assert_eq!(load(&[Pcm, Ogg, MediaFoundation], &compressed), Ok(4082));
        let error = data_error(load(&[Ogg, Acm, MediaFoundation], &compressed));
        assert_eq!(error, unsupported);
        // どの処理で読んでも、`smpl`チャンクのループ範囲を使う。
        let looped = wav(44100, 2, &pcm_samples, Some((1000, 1999)));
        for disabled in [&[][..], &[Pcm], &[Pcm, MediaFoundation], &[Pcm, Acm]] {
            dx.set_disable_read_sound_function_mask(disabled);
            dx.set_create_sound_data_type(data_type);
            let sound = dx.load_sound_mem_by_mem_image(&looped).unwrap();
            assert_eq!(
                dx.loop_area_sample_pos_sound_mem(&sound),
                Ok(area(1000, 2000)),
                "{disabled:?}"
            );
        }
        // どの処理でも読めない内容。
        for image in [&b"not a sound file"[..], b"", &[0xFF; 5000]] {
            assert_eq!(data_error(load(&[], image)), unknown);
        }
    }
    // OSの処理で読んだ値も、dxrustが読んだ値と一致する。
    for disabled in [[Pcm, MediaFoundation], [Pcm, Acm]] {
        dx.set_disable_read_sound_function_mask(&disabled);
        let sound = dx.load_soft_sound_from_mem_image(&pcm).unwrap();
        assert_eq!(samples(&sound), pcm_samples, "{disabled:?}");
    }
}

// OSの符号化器で作ったファイル

/// 符号化と復号でずれる長さと、誤差の上限。
#[derive(Clone, Copy)]
struct Limit {
    /// 音の始まりの遅れ(標本の組の数)。
    delay: usize,
    /// 遅れを除いた、誤差に対する元の波形の電力の比(デシベル)。
    ratio: f64,
}

/// 誤差は1/1000(30デシベル)までとする。左右の入れ替わり、標本の形式や周波数の間違い、途中の欠けなどがあれば、
/// 誤差は元の波形と同じくらいの大きさになる。3%の音量の違いでも、これを超える。最も高いビットレートでの圧縮の誤差は、
/// これよりずっと小さい。
const RATIO: f64 = 30.0;

/// 1標本が4ビットのADPCMと8ビットのG.711は、誤差がより大きいので、1/100(20デシベル)までとする。
const LOW_BIT_RATIO: f64 = 20.0;

/// 1152標本のフレーム3つ分。符号化器が次のフレームを先に読む分と、フィルターの遅延の和を上回る。
const MP3_LIMIT: Limit = Limit {
    delay: 1152 * 3,
    ratio: RATIO,
};

/// 1024標本のフレーム3つ分。広く使われる2112標本の遅延を上回る。
const AAC_LIMIT: Limit = Limit {
    delay: 1024 * 3,
    ratio: RATIO,
};

/// 2048標本のフレーム2つ分。
const WMA_LIMIT: Limit = Limit {
    delay: 2048 * 2,
    ratio: RATIO,
};

/// 元の波形と照合し、遅れを返す。
#[track_caller]
fn assert_similar(wave: &Wave, sound: &SoftSound, limit: Limit) -> usize {
    let format = sound.format();
    assert_eq!(
        (format.samples_per_sec, format.channels),
        (wave.samples_per_sec, wave.channels)
    );
    let actual = samples(sound);
    let channels = usize::from(wave.channels);
    let (len, actual_len) = (wave.len(), actual.len() / channels);
    // 長さは、前後に付く無音の分だけ異なることがある。元の波形の終わりは、これより長い無音にしてある。
    assert!(
        actual_len.abs_diff(len) <= 2 * limit.delay,
        "長さ: {actual_len}、元の長さ: {len}"
    );
    // 遅れた分だけずらして、2つの波形の全体を比べる。片方しかない部分では、もう片方を無音とみなす。
    let error = |delay: usize, step: usize| -> f64 {
        (0..actual_len.max(len + delay))
            .step_by(step)
            .flat_map(|position| (0..channels).map(move |channel| (position, channel)))
            .map(|(position, channel)| {
                let expected = position
                    .checked_sub(delay)
                    .and_then(|position| wave.samples.get(position * channels + channel));
                let actual = actual.get(position * channels + channel);
                (f64::from(*expected.unwrap_or(&0)) - f64::from(*actual.unwrap_or(&0))).powi(2)
            })
            .sum()
    };
    // 間引いた標本で遅れを探し、すべての標本で誤差を求める。
    let delay = (0..=limit.delay)
        .min_by(|a, b| error(*a, 53).total_cmp(&error(*b, 53)))
        .unwrap();
    let power: f64 = wave.samples.iter().map(|v| f64::from(*v).powi(2)).sum();
    let ratio = 10.0 * (power / error(delay, 1).max(f64::MIN_POSITIVE)).log10();
    println!("長さ{actual_len}、遅れ{delay}、{ratio:.1}デシベル、{format:?}");
    assert!(ratio >= limit.ratio, "遅れ{delay}で{ratio}デシベル");
    delay
}

/// `wave`を変換したファイルの内容。
fn encode(dir: &TempDir, wave: &Wave, subtype: &GUID, name: &str) -> Vec<u8> {
    let path = dir.0.join(name);
    wave.encode_file(subtype, &path)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    let image = std::fs::read(path).unwrap();
    println!("{name}、{}チャンネル、{}バイト", wave.channels, image.len());
    image
}

/// 試験に使う波形。長さは1.5秒。
fn sweep(channels: u16) -> Wave {
    Wave::sweep(44100, channels, 66_150)
}

#[test]
fn osの符号化器で作ったファイルを復号する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, _output) = manual();
    let exact = Limit {
        delay: 0,
        ratio: f64::INFINITY,
    };
    for channels in [2, 1] {
        let wave = sweep(channels);
        for (name, subtype, limit) in [
            ("a.mp3", &MFAudioFormat_MP3, MP3_LIMIT),
            ("a.m4a", &MFAudioFormat_AAC, AAC_LIMIT),
            ("a.aac", &MFAudioFormat_AAC, AAC_LIMIT),
            ("a.wma", &MFAudioFormat_WMAudioV9, WMA_LIMIT),
            ("a.flac", &MFAudioFormat_FLAC, exact),
        ] {
            if (name, channels) == ("a.wma", 1) {
                // Windowsの符号化器には、44100Hzのモノラルの設定がない。
                continue;
            }
            let image = encode(&dir, &wave, subtype, name);
            let sound = dx.load_soft_sound(dir.0.join(name)).unwrap();
            if limit.ratio == f64::INFINITY {
                assert_eq!(samples(&sound), wave.samples, "{name}");
            } else {
                assert_similar(&wave, &sound, limit);
            }
            // 名前が分からなくても、内容だけで判定する。
            let memory = dx.load_soft_sound_from_mem_image(&image).unwrap();
            assert!(memory == sound, "{name}");
        }
    }
}

#[test]
fn acmの符号化器で作ったファイルを復号する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let limit = |delay, ratio| Limit { delay, ratio };
    for (tag, rate, limit) in [
        // 復号に遅れはなく、`fact`に書いた長さに切る。
        (G711_A, 44100, limit(0, LOW_BIT_RATIO)),
        (G711_MU, 44100, limit(0, LOW_BIT_RATIO)),
        (MS_ADPCM, 44100, limit(0, LOW_BIT_RATIO)),
        (IMA_ADPCM, 44100, limit(0, LOW_BIT_RATIO)),
        // 電話の声のための、圧縮率の高い方式なので、誤差が大きい。
        (GSM610, 8000, limit(0, 6.0)),
    ] {
        for channels in [1, 2] {
            if (tag, channels) == (GSM610, 2) {
                // この方式には、モノラルしかない。
                continue;
            }
            println!("形式タグ{tag}、{channels}チャンネル");
            let wave = Wave::sweep(rate, channels, 60_001);
            let image = wave
                .encode_acm(tag)
                .unwrap_or_else(|code| panic!("{tag}: {code}"));
            let sound = dx.load_soft_sound_from_mem_image(&image).unwrap();
            assert_eq!(sound.sample_num(), 60_001, "{tag}");
            assert_similar(&wave, &sound, limit);

            // 途中のブロックに戻っても、最初から復号したときと同じ標本になる。
            let expected = samples(&sound);
            let mut stream = StreamSound::new();
            dx.add_stream_sound_mem_to_mem(&mut stream, &image, ONCE, SoundDataType::File)
                .unwrap();
            let sound = dx.setup_stream_sound_mem(stream).unwrap();
            // 出力と同じ周波数にして、標本がそのまま出るようにする。
            dx.set_frequency_sound_mem(44100, &sound).unwrap();
            dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
            // 前のブロックの状態を引き継ぐ形式では、復号し直した直後の標本だけが、誤りの影響を受ける。先読みの1ブロックは
            // 4096標本なので、その間隔で戻れば、どこから復号し直しても、直後の標本を確かめられる。
            for position in (0..60_001).step_by(4096).rev() {
                dx.set_current_position_sound_mem(position as u64, &sound)
                    .unwrap();
                let actual = render(&dx, &output, &sound, 2000.min(60_001 - position));
                for (index, [left, right]) in actual.into_iter().enumerate() {
                    let at = (position + index) * usize::from(channels);
                    let expected = [expected[at], expected[at + usize::from(channels) - 1]];
                    assert_eq!([left, right], expected.map(f32::from), "{tag}: {at}");
                }
            }
        }
    }
}

#[test]
fn 途中から復号できない音をどの種類でも同じように再生する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual();
    encode(&dir, &sweep(2), &MFAudioFormat_MP3, "曲.mp3");
    dir.write("曲_loop.txt", b"LOOPSTART=20001 LOOPEND=60003");
    let path = dir.0.join("曲.mp3");
    let expected = dx.load_soft_sound(&path).unwrap();
    let frames: Vec<_> = (0..expected.sample_num())
        .map(|position| [0, 1].map(|channel| expected.read_data_f(position, channel).unwrap()))
        .map(|frame| frame.map(|value| value * 32768.0))
        .collect();
    for data_type in TYPES {
        dx.set_create_sound_data_type(data_type);
        let sound = dx.load_sound_mem(&path).unwrap();
        assert_eq!(dx.sound_total_sample(&sound), Ok(frames.len() as u64));
        let loop_area = dx.loop_area_sample_pos_sound_mem(&sound);
        assert_eq!(loop_area, Ok(area(20_001, 60_003)));
        let check = |actual: &[[f32; 2]], from: usize| {
            for (index, actual) in actual.iter().enumerate() {
                let mut position = from + index;
                if position >= 60_003 {
                    position = 20_001 + (position - 20_001) % 40_002;
                }
                assert_eq!(actual, &frames[position], "{data_type:?}、{position}");
            }
        };
        dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
        check(&render(&dx, &output, &sound, 110_000), 0);
        for position in [50_000, 1, 30_000] {
            dx.set_current_position_sound_mem(position as u64, &sound)
                .unwrap();
            check(&render(&dx, &output, &sound, 3000), position);
        }
    }
}

#[test]
fn 動画ファイルの音声を読む() {
    use common::movie;

    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, _output) = manual();
    let source = |sound| movie::Source {
        size: (64, 48),
        rate: (30, 1),
        frame_num: 15,
        pixel: |_, _, _| [10, 20, 30, 255],
        sound,
    };
    let sound = movie::Sound {
        samples_per_sec: 22050,
        channels: 1,
        bits: 16,
        channel_mask: None,
        len: None,
        sample: |position, _| (position % 20_000) as i16 - 10_000,
    };
    // 背面の2つのスピーカー。
    let back = movie::Sound {
        channels: 2,
        channel_mask: Some(0x30),
        ..sound
    };
    let path = dir.write("back.avi", source(Some(back)).avi(24));
    let loaded = dx.load_soft_sound(path).unwrap();
    assert_eq!(loaded.format().channel_mask, 0x30);
    let path = dir.write("a.avi", source(Some(sound)).avi(24));
    let loaded = dx.load_soft_sound(path).unwrap();
    assert_eq!(loaded.format().samples_per_sec, 22050);
    let expected: Vec<_> = (0..11025)
        .map(|position| (sound.sample)(position, 0))
        .collect();
    // Windowsは、AVIでは、読み始めの約2ミリ秒(44標本)の音を返さない。動画の試験でも確かめている。
    let actual = samples(&loaded);
    let missing = expected.len() - actual.len();
    assert!(missing <= 45, "{missing}");
    assert!(actual == expected[missing..]);
    // 音声がなければ、音として扱えない。
    let path = dir.write("b.avi", source(None).avi(24));
    let error = data_error(dx.load_soft_sound(path));
    assert_eq!(error, SoundDataError::UnknownFileFormat);
}

// 読み込みの失敗

const FAIL: u32 = 1;
const PANIC: u32 = 2;

/// `mode`の値によって、読み込みに失敗する読み込み元。
struct Source {
    data: Cursor<Vec<u8>>,
    mode: Arc<AtomicU32>,
    /// この位置より後を読もうとすると、`mode`を`FAIL`にする。
    end: u64,
}

impl Read for Source {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.data.position() + buffer.len() as u64 > self.end {
            self.mode.store(FAIL, Ordering::SeqCst);
        }
        match self.mode.load(Ordering::SeqCst) {
            FAIL => Err(ErrorKind::PermissionDenied.into()),
            PANIC => resume_unwind(Box::new("読み込みでのpanic")),
            _ => self.data.read(buffer),
        }
    }
}

impl Seek for Source {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.data.seek(position)
    }
}

/// 読み込みの途中の失敗を試す。`image`は、先読みの単位より長い音とする。
fn check_failures(dx: &Dx, output: &ManualSoundOutput, image: &[u8]) {
    let mode = Arc::new(AtomicU32::new(0));
    let open = |end| {
        let source = Source {
            data: Cursor::new(image.to_vec()),
            mode: Arc::clone(&mode),
            end,
        };
        let mut stream = StreamSound::new();
        dx.add_stream_sound_mem(&mut stream, source, ONCE, SoundDataType::File)
            .map(|()| stream)
    };
    let set_mode = |value| mode.store(value, Ordering::SeqCst);

    // 開くときは全体を読むので、途中の失敗も分かる。
    assert!(is_read_error(open(image.len() as u64 / 2)));
    set_mode(0);

    let sound = dx.setup_stream_sound_mem(open(u64::MAX).unwrap()).unwrap();
    let total = dx.sound_total_sample(&sound).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    let first = render(dx, output, &sound, 1000);
    // 前へ戻ると、先頭か、近くのブロックから読み直す。後ろへ進むときは、OSがすでに読んでいて、失敗しないことがある。
    let set_position = |position| dx.set_current_position_sound_mem(position, &sound);
    // 前の位置のために用意した標本が、捨てられるのを待つ。
    let wait = || wait_stream_sound(dx, &sound);
    set_position(total - 1000).unwrap();
    wait();
    set_mode(FAIL);
    assert!(is_read_error(set_position(0)));
    // 読めるようになれば、続けて使える。
    set_mode(0);
    set_position(0).unwrap();
    assert!(first == render(dx, output, &sound, 1000));
    dx.check_sound_mem(&sound).unwrap();
    set_position(total - 1000).unwrap();
    wait();
    set_mode(PANIC);
    let payload = catch_unwind(AssertUnwindSafe(|| set_position(0))).unwrap_err();
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"読み込みでのpanic"));
    drop(sound);
    assert_eq!(sound_count(dx), 0);
}

#[test]
fn 圧縮したwavを読めない原因を返す() {
    let _lock = common::lock();
    let (dx, output) = manual();
    // 約8秒。
    check_failures(&dx, &output, &ima_adpcm(2, 170).wav(None, None));
}

#[test]
fn media_foundationで読めない原因を返す() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, output) = manual();
    let wave = Wave::sweep(44100, 2, 44100 * 8);
    check_failures(
        &dx,
        &output,
        &encode(&dir, &wave, &MFAudioFormat_MP3, "a.mp3"),
    );
}

// タグ

/// ID3v2.3のタグ。`frames`は、フレームの名前と内容。
fn id3v2(frames: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (id, data) in frames {
        body.extend_from_slice(*id);
        body.extend((data.len() as u32).to_be_bytes());
        body.extend([0; 2]);
        body.extend_from_slice(data);
    }
    let size = body.len() as u32;
    let mut tag = b"ID3\x03\x00\x00".to_vec();
    // 1バイトに7ビットずつ書く。
    tag.extend([21, 14, 7, 0].map(|shift| (size >> shift & 0x7F) as u8));
    tag.extend(body);
    tag
}

#[test]
fn mp3のタグとジャケットの画像を読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = common::builder().init().unwrap();
    let mut image = BaseImage::new(3, 2, ColorData::ARGB8).unwrap();
    image.fill(get_color(10, 200, 30));
    let png = dir.0.join("jacket.png");
    dx.save_base_image_to_png(&png, &image, 6).unwrap();
    let png = std::fs::read(png).unwrap();
    // 文字コード(UTF-16)、曲名。
    let title: Vec<u8> = [0xFEFF, 0x66F2, 0x540D]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let title = [&[1], &title[..]].concat();
    let picture = [&b"\x00image/png\x00\x03\x00"[..], &png].concat();
    let tag = id3v2(&[(b"TIT2", &title), (b"APIC", &picture)]);
    let path = dir.write("曲.mp3", &tag);
    let info = dx.mp3_tag_info(&path).unwrap().unwrap();
    assert_eq!(info.title.as_deref(), Some("曲名"));
    assert_eq!(info.artist, None);
    let picture = info.picture.unwrap();
    assert!(picture == png);
    let graph = dx.create_graph(&picture, &GraphOptions::default()).unwrap();
    assert_eq!(dx.graph_size(&graph), Ok((3, 2)));

    let path = dir.write("なし.mp3", [0xFF, 0xFB, 0x90, 0]);
    assert_eq!(dx.mp3_tag_info(path), Ok(None));
    assert!(matches!(
        dx.mp3_tag_info("存在しない.mp3"),
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));

    // 開いた後の、読み取りの失敗。
    dx.change_stream_function(Some(Arc::new(Unreadable)));
    let result = dx.mp3_tag_info("a.mp3");
    let Err(Error::Core(CoreError::File(FileError::Io { source, .. }))) = result else {
        panic!("{result:?}");
    };
    assert_eq!(source.kind(), ErrorKind::PermissionDenied);
}

/// 開けるが、読めないファイル。
struct Unreadable;

impl StreamFunction for Unreadable {
    fn open(&self, _: &Path) -> io::Result<Box<dyn Stream>> {
        Ok(Box::new(Source {
            data: Cursor::new(vec![0; 1000]),
            mode: Arc::new(AtomicU32::new(FAIL)),
            end: u64::MAX,
        }))
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        Err(ErrorKind::Unsupported.into())
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        Err(ErrorKind::Unsupported.into())
    }
}

#[test]
fn タグの付いたmp3も再生できる() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let (dx, _output) = manual();
    let wave = sweep(2);
    let plain = encode(&dir, &wave, &MFAudioFormat_MP3, "a.mp3");
    // OSの符号化器が付けたタグがあれば、除く。
    let tag = id3v2(&[(b"TIT2", b"\x00title")]);
    let start = match plain.strip_prefix(b"ID3") {
        Some(rest) => {
            10 + rest[3..7]
                .iter()
                .fold(0, |size, byte| size << 7 | usize::from(*byte))
        }
        None => 0,
    };
    let bare = &plain[start..];
    assert_eq!((bare[0], bare[1] & 0xE0), (0xFF, 0xE0));
    let expected = dx.load_soft_sound_from_mem_image(bare).unwrap();
    assert_similar(&wave, &expected, MP3_LIMIT);
    let mut v1 = b"TAGname".to_vec();
    v1.resize(128, 0);
    let path = dir.write("b.mp3", [&tag[..], bare, &v1].concat());
    assert_eq!(
        dx.mp3_tag_info(&path).unwrap().unwrap().title.as_deref(),
        Some("title")
    );
    assert!(dx.load_soft_sound(&path).unwrap() == expected);

    // WAVファイルに入れたMP3。形式の情報は、`MPEGLAYER3WAVEFORMAT`で表す。
    let byte_rate = {
        const KBPS: [u32; 15] = [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ];
        KBPS[usize::from(bare[2] >> 4)] * 125
    };
    let mut format = [MP3, 2].map(u16::to_le_bytes).concat();
    format.extend([44100, byte_rate].map(u32::to_le_bytes).concat());
    format.extend([1, 0, 12].map(u16::to_le_bytes).concat());
    // wID、fdwFlags(MPEGLAYER3_FLAG_PADDING_ISO)、nBlockSize、nFramesPerBlock、nCodecDelay
    let frame = (byte_rate * 1152 / 44100) as u16;
    format.extend([1, 0, 0, frame, 1, 1393].map(u16::to_le_bytes).concat());
    let load = |format: &[u8], data: &[u8]| {
        dx.load_soft_sound_from_mem_image(&wav_file(format, data, &[], None))
            .unwrap()
    };
    let sound = load(&format, bare);
    assert_similar(&wave, &sound, MP3_LIMIT);

    // nBlockAlignを、1フレームの標本の数にする符号化器がある。その大きさに満たない終わりの部分も復号する。
    let mut large_block = format.clone();
    large_block[12..14].copy_from_slice(&1152_u16.to_le_bytes());
    let remainder = bare.len() % 1152;
    for cut in [0, remainder, remainder + 1] {
        let data = &bare[..bare.len() - cut];
        assert!(load(&large_block, data) == load(&format, data), "{cut}");
    }
    // 全体が、その大きさに満たない。
    let mut huge_block = format.clone();
    huge_block[12..14].copy_from_slice(&u16::MAX.to_le_bytes());
    let short = load(&huge_block, &bare[..30_000]);
    assert!(short.sample_num() > 1152 * 20);
    assert!(short == load(&format, &bare[..30_000]));

    // 可変ビットレートのファイルでは、nAvgBytesPerSecに0を書く符号化器がある。壊れた大きな値も直す。
    for byte_rate in [0, 0x8000_0000_u32] {
        let mut format = format.clone();
        format[8..12].copy_from_slice(&byte_rate.to_le_bytes());
        assert!(load(&format, bare) == sound, "{byte_rate}");
    }

    // 可変ビットレートの、静かな部分が長く続く音。毎秒32キロビットの無音のフレームを間に挟んで作る。
    // MPEG-1、レイヤー3、CRCなし、44100Hz、2チャンネル。ほかをすべて0にすると、無音になる。
    const SILENT_FRAMES: usize = 200;
    let mut silent = [0; 144 * 32_000 / 44_100];
    silent[..4].copy_from_slice(&[0xFF, 0xFB, 0x10, 0]);
    let data = [bare, &silent.repeat(SILENT_FRAMES), bare].concat();
    let mut frame_num = 0;
    let mut rest = bare;
    while rest.len() >= 4 && rest[0] == 0xFF {
        assert_eq!(rest[2] >> 4, bare[2] >> 4);
        let padding = usize::from(rest[2] >> 1 & 1);
        let len = 144 * 8 * byte_rate as usize / 44_100 + padding;
        rest = &rest[len.min(rest.len())..];
        frame_num += 1;
    }
    let total = (frame_num * 2 + SILENT_FRAMES) * 1152;
    let second = (frame_num + SILENT_FRAMES) * 1152;
    let mut expected = Wave {
        samples: vec![0; total * 2],
        ..wave
    };
    for start in [0, second * 2] {
        let len = wave.samples.len().min(expected.samples.len() - start);
        expected.samples[start..start + len].copy_from_slice(&wave.samples[..len]);
    }
    // 平均の値、0、最も高い値。
    let average = (data.len() * 44_100 / total) as u32;
    let mut load_vbr = |byte_rate: u32| {
        format[8..12].copy_from_slice(&byte_rate.to_le_bytes());
        load(&format, &data)
    };
    let sound = load_vbr(average);
    assert_similar(&expected, &sound, MP3_LIMIT);
    for byte_rate in [0, 40_000] {
        assert!(load_vbr(byte_rate) == sound, "{byte_rate}");
    }
}

#[test]
fn 最も低いビットレートのmp3も欠けずに復号する() {
    const FRAMES: u64 = 1000;

    let _lock = common::lock();
    let (dx, _output) = manual();
    // MPEG-2、レイヤー3、毎秒8キロビット、24000Hz、2チャンネルの無音。576標本が24バイトに入る。
    // 1バイト当たりの標本が最も多い。
    let mut frame = [0; 72 * 8000 / 24_000];
    frame[..4].copy_from_slice(&[0xFF, 0xF3, 0x14, 0]);
    // 正しい値と、出力の大きさの見積もりが小さくなる値。
    for byte_rate in [1000, 8000, 40_000] {
        let mut format = [MP3, 2].map(u16::to_le_bytes).concat();
        format.extend([24_000, byte_rate].map(u32::to_le_bytes).concat());
        format.extend([1, 0, 12].map(u16::to_le_bytes).concat());
        format.extend([1, 0, 2, 24, 1, 0].map(u16::to_le_bytes).concat());
        let image = wav_file(&format, &frame.repeat(FRAMES as usize), &[], None);
        let sound = dx.load_soft_sound_from_mem_image(&image).unwrap();
        // 始まりと終わりの1フレームずつは、復号器によって出ないことがある。途中の欠けは、フレームの倍数にならないか、
        // 2フレームを超える。
        let len = sound.sample_num();
        println!("{byte_rate}: {len}");
        assert_eq!(len % 576, 0);
        assert!((FRAMES - 2..=FRAMES).contains(&(len / 576)), "{len}");
    }
}
