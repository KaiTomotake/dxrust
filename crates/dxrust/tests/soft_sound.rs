//! 標本を操作できる音と、標本を追加しながら再生するプレイヤーの試験。
//!
//! 標本の計算の詳しい試験は`dxrust-core`にある。
#![cfg(windows)]

mod common;

use dxrust::{
    CoreError,
    Dx,
    Error,
    FileError,
    HandleType,
    PlayType,
    ReadSoundFunction,
    SampleFormat,
    SoftSound,
    SoftSoundPlayer,
    SoftSoundPlayerStock,
    SoundDataError,
    SoundError,
    SoundFormat,
    testing::{ManualSoundOutput, player_count},
    windows::Win32::Foundation::ERROR_PATH_NOT_FOUND,
};

const BLOCK: usize = ManualSoundOutput::BLOCK_FRAMES;

const STEREO: SoundFormat = SoundFormat::new(44100, 2, SampleFormat::I16);
const MONO: SoundFormat = SoundFormat::new(44100, 1, SampleFormat::I16);

/// ウィンドウと描画を使わない`Dx`と、その出力先を作る。
fn manual() -> (Dx, ManualSoundOutput) {
    let output = ManualSoundOutput::default();
    let builder = common::builder().not_win(true);
    (output.apply(builder).init().unwrap(), output)
}

/// 16ビットの標本を並べた音。
fn soft(format: SoundFormat, values: &[i16]) -> SoftSound {
    let len = values.len() / usize::from(format.channels);
    let mut sound = SoftSound::new(format, len as u64).unwrap();
    sound.data_image_mut().copy_from_slice(&bytes(values));
    sound
}

fn bytes(values: &[i16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// 次の1ブロックを受け取り、先頭の標本を16ビットの整数の単位で返す。
fn next<const N: usize>(output: &ManualSoundOutput) -> [[f32; 2]; N] {
    let block = output.render(1);
    assert_eq!(block.len(), BLOCK);
    std::array::from_fn(|i| block[i].map(|value| value * 32768.0))
}

fn stock(samples: u64, sound_buffer_samples: u64) -> Result<SoftSoundPlayerStock, Error> {
    Ok(SoftSoundPlayerStock {
        samples,
        sound_buffer_samples,
    })
}

#[track_caller]
fn assert_invalid_argument<T: std::fmt::Debug>(result: Result<T, Error>, argument: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, argument),
        other => panic!("{other:?}"),
    }
}

// 標本を操作できる音

#[test]
fn 保存した音を読み込む() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let dir = common::TempDir::new();
    let path = dir.0.join("音.wav");
    let sound = soft(STEREO, &[1, -2, i16::MAX, i16::MIN]);
    // 前にあった長いファイルの内容は残らない。
    dir.write("音.wav", [0xAA; 1000]);
    dx.save_soft_sound(&sound, &path).unwrap();
    let mut expected = b"RIFF\x2C\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
    expected.extend(44100_u32.to_le_bytes());
    expected.extend(176_400_u32.to_le_bytes());
    expected.extend(b"\x04\0\x10\0data\x08\0\0\0");
    expected.extend([1, 0, 0xFE, 0xFF, 0xFF, 0x7F, 0x00, 0x80]);
    assert_eq!(std::fs::read(&path).unwrap(), expected);

    assert_eq!(dx.load_soft_sound(&path), Ok(sound.clone()));
    assert_eq!(dx.load_soft_sound_from_mem_image(&expected), Ok(sound));
}

#[test]
fn 読み書きの失敗を返す() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let dir = common::TempDir::new();
    let path = dir.0.join("none").join("a.wav");
    assert!(matches!(
        dx.load_soft_sound(&path),
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));
    match dx.save_soft_sound(&soft(MONO, &[1]), &path) {
        Err(Error::Sound(SoundError::Save {
            path: failed,
            source,
        })) => {
            assert_eq!(failed, path);
            assert_eq!(source.code(), ERROR_PATH_NOT_FOUND.to_hresult().0);
        }
        other => panic!("{other:?}"),
    }
    let broken = dir.write("broken.wav", b"not a wave file");
    let unknown: Result<SoftSound, Error> = Err(SoundDataError::UnknownFileFormat.into());
    assert_eq!(dx.load_soft_sound(broken), unknown);
    assert_eq!(dx.load_soft_sound_from_mem_image(b""), unknown);

    // 使わない設定にした処理は、ここでも使わない。
    let path = dir.0.join("a.wav");
    dx.save_soft_sound(&soft(MONO, &[1]), &path).unwrap();
    dx.set_disable_read_sound_function_mask(&[
        ReadSoundFunction::Pcm,
        ReadSoundFunction::Acm,
        ReadSoundFunction::MediaFoundation,
    ]);
    assert_eq!(dx.load_soft_sound(&path), unknown);
}

#[test]
fn 標本を操作できる音を再生する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let mut soft_sound = soft(STEREO, &[1, -2, 3, -4]);
    let sound = dx.load_sound_mem_from_soft_sound(&soft_sound, 2).unwrap();
    // 作った後に変えても影響しない。
    soft_sound.write_data(0, 0, 100).unwrap();
    assert_eq!(dx.sound_total_sample(&sound), Ok(2));
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    // 指定した2つまで重なる。
    assert_eq!(next(&output), [[2.0, -4.0], [6.0, -8.0], [0.0, 0.0]]);

    for buffer_num in [0, 11] {
        let result = dx.load_sound_mem_from_soft_sound(&soft_sound, buffer_num);
        assert_invalid_argument(result, "buffer_num");
    }
    for buffer_num in [1, 10] {
        dx.load_sound_mem_from_soft_sound(&soft_sound, buffer_num)
            .unwrap();
    }
    // 読み込みのときのループ範囲の設定も使う。
    dx.set_create_sound_loop_area_sample_pos(Some(1..2))
        .unwrap();
    let sound = dx.load_sound_mem_from_soft_sound(&soft_sound, 1).unwrap();
    assert_eq!(dx.loop_area_sample_pos_sound_mem(&sound), Ok((1..2).into()));
}

// プレイヤー

/// 再生を始めたプレイヤーを作る。
fn started(dx: &Dx, format: SoundFormat) -> SoftSoundPlayer {
    let player = dx.make_soft_sound_player(format).unwrap();
    dx.start_soft_sound_player(&player).unwrap();
    player
}

#[test]
fn 三つの方法で追加した標本を順に再生する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let player = started(&dx, STEREO);
    assert_eq!(dx.soft_sound_player_format(&player), Ok(STEREO));
    let source = soft(STEREO, &[1, -1, 2, -2, 3, -3, 4, -4]);
    dx.add_data_soft_sound_player(&player, &source, 1, 2)
        .unwrap();
    dx.add_direct_data_soft_sound_player(&player, &bytes(&[5, -5, 6, -6]))
        .unwrap();
    dx.add_one_data_soft_sound_player(&player, &[7, -40000])
        .unwrap();
    assert_eq!(
        next(&output),
        [
            [2.0, -2.0],
            [3.0, -3.0],
            [5.0, -5.0],
            [6.0, -6.0],
            [7.0, -32768.0],
            [0.0, 0.0]
        ]
    );
    // 尽きた後も、追加すると続けて再生する。
    dx.add_data_soft_sound_player(&player, &source, 0, 1)
        .unwrap();
    assert_eq!(next(&output), [[1.0, -1.0], [0.0, 0.0]]);
    assert_eq!(dx.check_start_soft_sound_player(&player), Ok(true));
}

#[test]
fn 始めて止めて戻す() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let player = dx.make_soft_sound_player(MONO).unwrap();
    let source = soft(MONO, &[1; BLOCK + 2]);
    let add = |count| {
        dx.add_data_soft_sound_player(&player, &source, 0, count)
            .unwrap();
    };
    add(BLOCK as u64 + 2);
    assert_eq!(dx.check_start_soft_sound_player(&player), Ok(false));
    assert_eq!(next(&output), [[0.0; 2]]);
    dx.start_soft_sound_player(&player).unwrap();
    assert_eq!(dx.check_start_soft_sound_player(&player), Ok(true));
    assert_eq!(next(&output), [[1.0; 2]]);
    dx.stop_soft_sound_player(&player).unwrap();
    assert_eq!(dx.check_start_soft_sound_player(&player), Ok(false));
    assert_eq!(next(&output), [[0.0; 2]]);
    dx.start_soft_sound_player(&player).unwrap();
    assert_eq!(next(&output), [[1.0; 2], [1.0; 2], [0.0; 2]]);

    add(2);
    dx.reset_soft_sound_player(&player).unwrap();
    assert_eq!(dx.check_start_soft_sound_player(&player), Ok(false));
    dx.start_soft_sound_player(&player).unwrap();
    assert_eq!(next(&output), [[0.0; 2]]);

    // すべての音を止めても、プレイヤーは止まらない。
    add(1);
    dx.init_sound_mem();
    assert_eq!(next(&output), [[1.0; 2], [0.0; 2]]);
    add(1);
    dx.init_soft_sound_player();
    assert_eq!(dx.check_start_soft_sound_player(&player), Ok(false));
    assert_eq!(dx.stock_data_length_soft_sound_player(&player), stock(0, 0));
}

#[test]
fn まだ再生していない数を調べる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let player = dx.make_soft_sound_player(MONO).unwrap();
    let length = || dx.stock_data_length_soft_sound_player(&player);
    let is_empty = || dx.check_soft_sound_player_none_data(&player);
    assert_eq!(length(), stock(0, 0));
    assert_eq!(is_empty(), Ok(true));
    let count = 3000 * BLOCK as u64;
    let source = SoftSound::new(MONO, count + 10).unwrap();
    dx.add_data_soft_sound_player(&player, &source, 0, count + 10)
        .unwrap();
    assert_eq!(length(), stock(count + 10, 0));
    assert_eq!(is_empty(), Ok(false));

    // 60秒の遅れは、使った数の記録が残る長さ(64ブロック)を超えるため、試験にかかる時間によらず、
    // 残っている最も古い記録から後の分を、まだ再生していないものとする。
    output.set_delay(6000);
    dx.start_soft_sound_player(&player).unwrap();
    output.render(3000);
    assert_eq!(length(), stock(10, 64 * BLOCK as u64));
    output.render(1);
    assert_eq!(length(), stock(0, 63 * BLOCK as u64 + 10));
    assert_eq!(is_empty(), Ok(false));

    // 機器がすべて再生し終えたことを知らせる。
    output.set_delay(0);
    output.render(1);
    // 音を出力するスレッドが、機器の位置を調べるのを待つ。
    let start = std::time::Instant::now();
    while is_empty() != Ok(true) {
        assert!(start.elapsed().as_secs() < 30);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(length(), stock(0, 0));
}

#[test]
fn 出力と異なる周波数の標本を再生する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let player = started(&dx, SoundFormat::new(22050, 1, SampleFormat::I16));
    let count = 10 + BLOCK / 2;
    let values: Vec<i16> = (0..count as i16).map(|value| value * 2).collect();
    dx.add_direct_data_soft_sound_player(&player, &bytes(&values))
        .unwrap();
    // 1標本が2フレームになり、間は中央の値になる。
    assert_eq!(next(&output), [[0.0; 2], [1.0; 2], [2.0; 2], [3.0; 2]]);
    let length = dx.stock_data_length_soft_sound_player(&player).unwrap();
    assert_eq!(length.samples, 10);
    // 1ブロックは奇数のフレームなので、次は220番目と221番目の標本の中央から始まる。
    assert_eq!(BLOCK, 441);
    assert_eq!(next(&output), [[441.0; 2], [442.0; 2]]);
}

#[test]
fn 配置に従って再生する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    // 前の左、前の右、低音用。低音用は鳴らさない。
    let format = SoundFormat {
        channel_mask: 0x1 | 0x2 | 0x8,
        ..SoundFormat::new(44100, 3, SampleFormat::I16)
    };
    let player = started(&dx, format);
    assert_eq!(dx.soft_sound_player_format(&player), Ok(format));
    // 3チャンネル以上では、配置の違う音を追加できない。
    let unmasked = SoundFormat {
        channel_mask: 0,
        ..format
    };
    assert_eq!(
        dx.add_data_soft_sound_player(&player, &soft(unmasked, &[4, 5, 6]), 0, 1),
        Err(SoundDataError::FormatMismatch.into())
    );
    dx.add_data_soft_sound_player(&player, &soft(format, &[1, 2, 100]), 0, 1)
        .unwrap();
    assert_eq!(next(&output), [[1.0, 2.0], [0.0, 0.0]]);
    // 2チャンネルの音では、配置の指定の有無が違ってもよい。
    let player = started(&dx, STEREO);
    let masked = SoundFormat {
        channel_mask: 3,
        ..STEREO
    };
    dx.add_data_soft_sound_player(&player, &soft(masked, &[3, 4]), 0, 1)
        .unwrap();
    assert_eq!(next(&output), [[3.0, 4.0], [0.0, 0.0]]);
}

#[test]
fn 八ビットの標本を追加する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let player = started(&dx, SoundFormat::new(44100, 1, SampleFormat::U8));
    dx.add_one_data_soft_sound_player(&player, &[300]).unwrap();
    dx.add_one_data_soft_sound_player(&player, &[-5]).unwrap();
    dx.add_direct_data_soft_sound_player(&player, &[192])
        .unwrap();
    assert_eq!(
        next(&output),
        [[127.0 * 256.0; 2], [-32768.0; 2], [16384.0; 2], [0.0; 2]]
    );
}

#[test]
fn 追加できない標本を拒否する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let player = dx.make_soft_sound_player(STEREO).unwrap();
    for format in [
        MONO,
        SoundFormat::new(22050, 2, SampleFormat::I16),
        SoundFormat::new(44100, 2, SampleFormat::I24),
    ] {
        let source = SoftSound::new(format, 4).unwrap();
        assert_eq!(
            dx.add_data_soft_sound_player(&player, &source, 0, 1),
            Err(SoundDataError::FormatMismatch.into())
        );
    }
    let source = soft(STEREO, &[1; 8]);
    for (position, sample_num, end) in [
        (0, 5, 5),
        (4, 1, 5),
        (5, 0, 5),
        (u64::MAX, 2, u64::MAX),
        (1, u64::MAX, u64::MAX),
    ] {
        assert_eq!(
            dx.add_data_soft_sound_player(&player, &source, position, sample_num),
            Err(SoundDataError::PositionOutOfRange {
                position: end,
                total: 4
            }
            .into())
        );
    }
    for len in [1, 2, 3, 5] {
        let result = dx.add_direct_data_soft_sound_player(&player, &vec![0; len]);
        assert_invalid_argument(result, "sound_data");
    }
    for samples in [&[][..], &[1], &[1, 2, 3]] {
        let result = dx.add_one_data_soft_sound_player(&player, samples);
        assert_invalid_argument(result, "samples");
    }
    assert_eq!(dx.stock_data_length_soft_sound_player(&player), stock(0, 0));

    // 0個の追加と、最後までの追加はできる。
    dx.add_data_soft_sound_player(&player, &source, 4, 0)
        .unwrap();
    dx.add_direct_data_soft_sound_player(&player, &[]).unwrap();
    dx.add_data_soft_sound_player(&player, &source, 0, 4)
        .unwrap();
    assert_eq!(dx.stock_data_length_soft_sound_player(&player), stock(4, 0));

    let format = SoundFormat::new(0, 1, SampleFormat::I16);
    assert_eq!(
        dx.make_soft_sound_player(format).unwrap_err(),
        SoundDataError::UnsupportedFormat {
            channels: 1,
            samples_per_sec: 0
        }
        .into()
    );
}

#[test]
fn 最後の値を破棄すると止まる() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let player = started(&dx, MONO);
    dx.add_direct_data_soft_sound_player(&player, &bytes(&[1; 3 * BLOCK]))
        .unwrap();
    let copy = player.clone();
    assert_eq!(player_count(&dx), 1);
    assert_eq!(dx.handle_num(HandleType::SoftSoundPlayer), 1);
    drop(player);
    assert_eq!(next(&output), [[1.0; 2]]);
    drop(copy);
    assert_eq!(next(&output), [[0.0; 2]]);
    assert_eq!(player_count(&dx), 0);
    assert_eq!(dx.handle_num(HandleType::SoftSoundPlayer), 0);
}

#[test]
fn プレイヤーの情報をログに出力する() {
    let _lock = common::lock();
    let dir = common::TempDir::new();
    let output = ManualSoundOutput::default();
    let builder = common::builder()
        .not_win(true)
        .out_application_log_valid_flag(true)
        .application_log_save_directory(&dir.0);
    let dx = output.apply(builder).init().unwrap();
    let format = SoundFormat::new(22050, 1, SampleFormat::I16);
    let _player = dx.make_soft_sound_player(format).unwrap();
    // 標本を操作できる音と、再生する音は数えない。
    let sound = SoftSound::new(STEREO, 1).unwrap();
    let _sound = dx.load_sound_mem_from_soft_sound(&sound, 1).unwrap();
    dx.dump_handle_info(HandleType::SoftSoundPlayer).unwrap();
    let log = std::fs::read(dir.0.join("Log.txt")).unwrap();
    let log = String::from_utf8_lossy(&log).into_owned();
    let lines: Vec<_> = log.lines().rev().take(2).collect();
    assert!(
        lines[1].ends_with("SoftSoundPlayer 0: 周波数 22050Hz、チャンネル数 1"),
        "{log}"
    );
    assert!(lines[0].ends_with("SoftSoundPlayerの合計: 1"), "{log}");
}

#[test]
fn 機器がなければ再生を始められない() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let player = started(&dx, MONO);
    output.disconnect();
    // 機器を閉じてから、使えないことを記録するまでに、わずかな間がある。
    let start = std::time::Instant::now();
    let error = loop {
        match dx.start_soft_sound_player(&player) {
            Err(error) => break error,
            Ok(()) => assert!(start.elapsed().as_secs() < 30),
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert!(matches!(
        error,
        Error::Sound(SoundError::OutputUnavailable(_))
    ));
    // 機器がなくても、作成と追加はできる。
    let player = dx.make_soft_sound_player(MONO).unwrap();
    dx.add_one_data_soft_sound_player(&player, &[1]).unwrap();
    assert!(dx.start_soft_sound_player(&player).is_err());
    assert_eq!(dx.check_start_soft_sound_player(&player), Ok(false));
}

#[test]
fn 終了したdxのプレイヤーを拒否する() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let player = dx.make_soft_sound_player(MONO).unwrap();
    dx.end().unwrap();
    let (dx, _output) = manual();
    let error = || Err(Error::HandleOwnerMismatch);
    let source = soft(MONO, &[1]);
    assert_eq!(
        dx.add_data_soft_sound_player(&player, &source, 0, 1),
        error()
    );
    assert_eq!(
        dx.add_direct_data_soft_sound_player(&player, &[0; 2]),
        error()
    );
    assert_eq!(dx.add_one_data_soft_sound_player(&player, &[1]), error());
    assert_eq!(
        dx.soft_sound_player_format(&player),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(dx.start_soft_sound_player(&player), error());
    assert_eq!(
        dx.check_start_soft_sound_player(&player),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(dx.stop_soft_sound_player(&player), error());
    assert_eq!(dx.reset_soft_sound_player(&player), error());
    assert_eq!(
        dx.stock_data_length_soft_sound_player(&player),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(
        dx.check_soft_sound_player_none_data(&player),
        Err(Error::HandleOwnerMismatch)
    );
    // `Dx`より後に破棄してもよい。
    drop(dx);
    drop(player);
}
