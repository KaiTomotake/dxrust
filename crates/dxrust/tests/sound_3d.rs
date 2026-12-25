//! 3D音響と残響の試験。
//!
//! 機器に渡る標本を調べる。聞こえ方の細かい試験は`dxrust-core`にある。
#![cfg(windows)]

mod common;

use common::{
    TempDir,
    sound::{manual, mono, wav},
};
use dxrust::{
    CoreError,
    Dx,
    Error,
    PlayType,
    ReverbPreset,
    SampleFormat,
    SoftSound,
    Sound,
    SoundCurrentTimeType,
    SoundDataError,
    SoundDataType,
    SoundFormat,
    SoundReverbParam,
    StreamLoop,
    StreamSound,
    math::Vector,
    testing::{ManualSoundOutput, wait_stream_sound},
};

const ZERO: Vector = Vector::new(0.0, 0.0, 0.0);

const fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// 値が0.5の標本が続く音。
fn constant() -> Vec<u8> {
    mono(&[16384; 100])
}

/// 3D音響の音を読み込む。
fn load(dx: &Dx, file_image: &[u8]) -> Sound {
    dx.set_create_3d_sound_flag(true);
    let sound = dx.load_sound_mem_by_mem_image(file_image).unwrap();
    dx.set_create_3d_sound_flag(false);
    sound
}

/// 値が0.5の、3D音響の音を繰り返して再生する。
fn playing() -> (Dx, ManualSoundOutput, Sound) {
    let (dx, output) = manual();
    let sound = load(&dx, &constant());
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    (dx, output, sound)
}

/// 設定が行き渡った後の、最後のフレームを返す。
fn settle(output: &ManualSoundOutput) -> [f32; 2] {
    *output.render(2).last().unwrap()
}

#[track_caller]
fn assert_frame(actual: [f32; 2], expected: [f32; 2]) {
    for side in 0..2 {
        assert!(
            (actual[side] - expected[side]).abs() < 1e-3,
            "{actual:?} != {expected:?}"
        );
    }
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

fn is_3d(dx: &Dx, sound: &Sound) -> bool {
    match dx.get_3d_reverb_param_sound_mem(sound) {
        Ok(_) => true,
        Err(Error::Core(CoreError::Sound(SoundDataError::Not3dSound))) => false,
        Err(error) => panic!("{error:?}"),
    }
}

#[test]
fn 設定した後に読み込む音を3d音響にする() {
    let _lock = common::lock();
    let (dx, _output) = manual();
    let dir = TempDir::new();
    let path = dir.write("a.wav", constant());
    let samples = [0; 200];
    let format = SoundFormat::new(44100, 1, SampleFormat::I16);
    let soft_sound = SoftSound::new(format, 100).unwrap();
    let stream = || {
        let mut stream = StreamSound::new();
        let file = SoundDataType::File;
        dx.add_stream_sound_mem_to_file(&mut stream, &path, StreamLoop::Count(0), file)
            .unwrap();
        dx.setup_stream_sound_mem(stream)
    };
    let load_all = || {
        [
            dx.load_sound_mem(&path),
            dx.load_sound_mem_base(&path, 2),
            dx.load_sound_mem2(&path, &path),
            dx.load_sound_mem_by_mem_image(&constant()),
            dx.load_sound_mem_by_mem_image2(&samples, format),
            dx.load_sound_mem2_by_mem_image(&constant(), &constant()),
            dx.load_sound_mem_from_soft_sound(&soft_sound, 1),
            dx.load_bgm(&path),
            stream(),
        ]
        .map(Result::unwrap)
    };
    for data_type in [SoundDataType::MemNoPress, SoundDataType::File] {
        dx.set_create_sound_data_type(data_type);
        dx.set_create_3d_sound_flag(false);
        let normal = load_all();
        dx.set_create_3d_sound_flag(true);
        let spatial = load_all();
        for (index, sound) in normal.iter().enumerate() {
            assert!(!is_3d(&dx, sound), "{index}");
        }
        for (index, sound) in spatial.iter().enumerate() {
            assert!(is_3d(&dx, sound), "{index}");
        }
    }
    // 複製は、設定ではなく元の音に合わせる。
    dx.set_create_sound_data_type(SoundDataType::MemNoPress);
    let spatial = dx.load_sound_mem(&path).unwrap();
    dx.set_create_3d_sound_flag(false);
    let normal = dx.load_sound_mem(&path).unwrap();
    assert!(is_3d(&dx, &dx.duplicate_sound_mem(&spatial, 1).unwrap()));
    dx.set_create_3d_sound_flag(true);
    assert!(!is_3d(&dx, &dx.duplicate_sound_mem(&normal, 1).unwrap()));
}

#[test]
fn 重ねて再生できる数を3d音響の音でも守る() {
    let _lock = common::lock();
    let (dx, output) = manual();
    dx.set_create_3d_sound_flag(true);
    let format = SoundFormat::new(44100, 1, SampleFormat::F32);
    let mut soft_sound = SoftSound::new(format, 100).unwrap();
    for position in 0..100 {
        soft_sound.write_data_f(position, 0, 0.5).unwrap();
    }
    let base = (dx.load_sound_mem_by_mem_image_base(&constant(), 2)).unwrap();
    let single = (dx.load_sound_mem_by_mem_image_base(&constant(), 1)).unwrap();
    let copied = dx.duplicate_sound_mem(&single, 2).unwrap();
    let soft = dx.load_sound_mem_from_soft_sound(&soft_sound, 2).unwrap();
    let dir = TempDir::new();
    let file = (dx.load_sound_mem_base(dir.write("a.wav", constant()), 2)).unwrap();
    for (name, sound, count) in [
        ("base", &base, 2.0),
        ("single", &single, 1.0),
        ("copied", &copied, 2.0),
        ("soft", &soft, 2.0),
        ("file", &file, 2.0),
    ] {
        for _ in 0..3 {
            dx.play_sound_mem(sound, PlayType::Loop, true).unwrap();
        }
        let actual = settle(&output);
        assert!(
            (actual[0] - 0.25 * count).abs() < 1e-3,
            "{name}: {actual:?}"
        );
        dx.init_sound_mem();
    }
}

#[test]
fn 曲は3d音響にしない() {
    let _lock = common::lock();
    let (dx, output) = manual();
    dx.set_create_3d_sound_flag(true);
    let stereo = wav(44100, 2, &[16384, 0].repeat(4410), None);
    let dir = TempDir::new();
    for music in [
        dx.load_music_mem_by_mem_image(&stereo),
        dx.load_music_mem(dir.write("a.wav", stereo.clone())),
    ] {
        let music = music.unwrap();
        dx.play_music_mem(&music, PlayType::Loop).unwrap();
        let frame = settle(&output);
        assert!(frame[0] > 0.1, "{frame:?}");
        assert_eq!(frame[1], 0.0);
    }
}

#[test]
fn 初めは原点に置く() {
    let _lock = common::lock();
    let (_dx, output, _sound) = playing();
    assert_frame(output.render(1)[0], [0.25; 2]);
}

#[test]
fn 位置と距離に合わせて鳴らす() {
    let _lock = common::lock();
    let (dx, output, sound) = playing();
    // 距離の既定値は14メートル。
    dx.set_3d_position_sound_mem(v(0.0, 0.0, 7.0), &sound)
        .unwrap();
    assert_frame(settle(&output), [0.125; 2]);
    dx.set_3d_position_sound_mem(v(0.0, 0.0, 14.0), &sound)
        .unwrap();
    assert_frame(settle(&output), [0.0; 2]);
    dx.set_3d_radius_sound_mem(28.0, &sound).unwrap();
    assert_frame(settle(&output), [0.125; 2]);
    dx.set_3d_position_sound_mem(v(14.0, 0.0, 14.0), &sound)
        .unwrap();
    // 右に45度の音の、左右の大きさ。
    let side = std::f32::consts::FRAC_PI_8.tan();
    let [small, large] =
        [1.0 - side, 1.0 + side].map(|share| 0.5 * (1.0 - 0.5_f32.sqrt()) * share / 2.0);
    assert_frame(settle(&output), [small, large]);
    dx.set_3d_position_sound_mem(v(-14.0, 0.0, 14.0), &sound)
        .unwrap();
    assert_frame(settle(&output), [large, small]);

    assert_invalid(
        dx.set_3d_position_sound_mem(v(f32::NAN, 0.0, 0.0), &sound),
        "position",
    );
    assert_invalid(dx.set_3d_radius_sound_mem(0.0, &sound), "radius");
    assert_invalid(dx.set_3d_radius_sound_mem(f32::INFINITY, &sound), "radius");
    assert_frame(settle(&output), [large, small]);
}

#[test]
fn 次の再生だけの位置と距離と速度を設定する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    dx.set_create_3d_sound_flag(true);
    let sound = dx
        .load_sound_mem_by_mem_image_base(&mono(&[16384; 9000]), 1)
        .unwrap();
    dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
    dx.set_next_play_3d_position_sound_mem(v(0.0, 0.0, 10.0), &sound)
        .unwrap();
    dx.set_next_play_3d_radius_sound_mem(20.0, &sound).unwrap();
    dx.set_next_play_3d_velocity_sound_mem(v(0.0, 0.0, 343.5), &sound)
        .unwrap();
    for (expected, position) in [(0.125, 441), (0.25, 882)] {
        dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
        assert_frame(settle(&output), [expected; 2]);
        assert_eq!(dx.current_position_sound_mem(&sound), Ok(position));
    }

    let bad = v(0.0, f32::INFINITY, 0.0);
    assert_invalid(
        dx.set_next_play_3d_position_sound_mem(bad, &sound),
        "position",
    );
    assert_invalid(
        dx.set_next_play_3d_velocity_sound_mem(bad, &sound),
        "velocity",
    );
    assert_invalid(dx.set_next_play_3d_radius_sound_mem(-1.0, &sound), "radius");
}

#[test]
fn 音源とリスナーの速度で音の高さを変える() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = load(&dx, &mono(&[0; 40000]));
    dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
    dx.set_3d_position_sound_mem(v(5.0, 0.0, 0.0), &sound)
        .unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    let advance = || {
        dx.set_current_position_sound_mem(0, &sound).unwrap();
        output.render(10);
        dx.current_position_sound_mem(&sound).unwrap()
    };
    assert_eq!(advance(), 4410);
    dx.set_3d_velocity_sound_mem(v(-343.5 / 2.0, 0.0, 0.0), &sound)
        .unwrap();
    assert_eq!(advance(), 8820);
    dx.set_3d_sound_listener_velocity(v(-343.5 / 2.0, 0.0, 0.0))
        .unwrap();
    assert_eq!(advance(), 4410);
    assert_eq!(dx.frequency_sound_mem(&sound), Ok(44100));

    let bad = v(0.0, 0.0, f32::NAN);
    assert_invalid(dx.set_3d_velocity_sound_mem(bad, &sound), "velocity");
    assert_invalid(dx.set_3d_sound_listener_velocity(bad), "velocity");
    assert_eq!(advance(), 4410);
}

#[test]
fn リスナーの位置と向きを設定する() {
    let _lock = common::lock();
    let (dx, output, sound) = playing();
    dx.set_3d_sound_listener_cone_volume(1.0, 1.0).unwrap();
    dx.set_3d_position_sound_mem(v(7.0, 0.0, 0.0), &sound)
        .unwrap();
    assert_frame(settle(&output), [0.0, 0.25]);
    // 音源を正面に見る。
    dx.set_3d_sound_listener_pos_and_front_pos_up_vec_y(ZERO, v(1.0, 0.0, 0.0))
        .unwrap();
    assert_frame(settle(&output), [0.125; 2]);
    // 奥から手前を見る。
    dx.set_3d_sound_listener_pos_and_front_pos_up_vec_y(v(3.5, 0.0, 0.0), v(3.5, 0.0, -9.0))
        .unwrap();
    assert_frame(settle(&output), [0.375, 0.0]);
    // 上下を逆にすると、左右も逆になる。
    let up = v(0.0, -1.0, 0.0);
    dx.set_3d_sound_listener_pos_and_front_pos_and_up_vec(v(3.5, 0.0, 0.0), v(3.5, 0.0, -9.0), up)
        .unwrap();
    assert_frame(settle(&output), [0.0, 0.375]);

    let bad = v(f32::NAN, 0.0, 0.0);
    let front = v(0.0, 0.0, 1.0);
    let set_y =
        |position, front| dx.set_3d_sound_listener_pos_and_front_pos_up_vec_y(position, front);
    let set = |up| dx.set_3d_sound_listener_pos_and_front_pos_and_up_vec(ZERO, front, up);
    assert_invalid(set_y(bad, front), "position");
    assert_invalid(set_y(front, front), "front_position");
    assert_invalid(set_y(ZERO, v(0.0, 5.0, 0.0)), "up");
    assert_invalid(set(bad), "up");
    assert_invalid(set(ZERO), "up");
    assert_invalid(set(front), "up");
    assert_frame(settle(&output), [0.0, 0.375]);
}

#[test]
fn 後ろの音の範囲と音量を設定する() {
    let _lock = common::lock();
    let (dx, output, sound) = playing();
    dx.set_3d_position_sound_mem(v(0.0, 0.0, -7.0), &sound)
        .unwrap();
    assert_frame(settle(&output), [0.125 * 0.75; 2]);
    dx.set_3d_sound_listener_cone_volume(1.0, 0.5).unwrap();
    assert_frame(settle(&output), [0.0625; 2]);
    let tau = std::f32::consts::TAU;
    dx.set_3d_sound_listener_cone_angle(tau, tau).unwrap();
    assert_frame(settle(&output), [0.125; 2]);
    dx.set_3d_sound_listener_cone_angle(0.0, tau).unwrap();
    dx.set_3d_position_sound_mem(v(7.0, 0.0, 0.0), &sound)
        .unwrap();
    assert_frame(settle(&output), [0.0, 0.25 * 0.75]);

    assert_invalid(dx.set_3d_sound_listener_cone_angle(2.0, 1.0), "inner_angle");
    assert_invalid(dx.set_3d_sound_listener_cone_angle(0.0, 7.0), "outer_angle");
    assert_invalid(
        dx.set_3d_sound_listener_cone_volume(-1.0, 1.0),
        "inner_volume",
    );
    assert_invalid(
        dx.set_3d_sound_listener_cone_volume(1.0, f32::NAN),
        "outer_volume",
    );
    assert_frame(settle(&output), [0.0, 0.25 * 0.75]);
}

#[test]
fn 座標の1メートルの長さを変える() {
    let _lock = common::lock();
    let output = ManualSoundOutput::default();
    let builder = || common::builder().not_win(true);
    let dx = output
        .apply(builder())
        .sound_3d_one_metre(100.0)
        .init()
        .unwrap();
    let sound = load(&dx, &mono(&[16384; 40000]));
    dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
    // 距離の既定値の14メートルは、座標では1400になる。
    dx.set_3d_position_sound_mem(v(0.0, 0.0, 700.0), &sound)
        .unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    assert_frame(settle(&output), [0.125; 2]);
    dx.set_3d_radius_sound_mem(1000.0, &sound).unwrap();
    assert_frame(settle(&output), [0.075; 2]);
    let position = v(0.0, 0.0, 200.0);
    dx.set_3d_sound_listener_pos_and_front_pos_up_vec_y(position, v(0.0, 0.0, 201.0))
        .unwrap();
    assert_frame(settle(&output), [0.125; 2]);
    dx.set_3d_velocity_sound_mem(v(0.0, 0.0, 34350.0), &sound)
        .unwrap();
    dx.set_current_position_sound_mem(0, &sound).unwrap();
    output.render(2);
    assert_eq!(dx.current_position_sound_mem(&sound), Ok(441));
    dx.set_next_play_3d_position_sound_mem(v(0.0, 0.0, 450.0), &sound)
        .unwrap();
    dx.set_next_play_3d_radius_sound_mem(500.0, &sound).unwrap();
    dx.set_next_play_3d_velocity_sound_mem(v(0.0, 0.0, -17175.0), &sound)
        .unwrap();
    dx.stop_sound_mem(&sound, false).unwrap();
    dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
    assert_frame(settle(&output), [0.125; 2]);
    assert_eq!(dx.current_position_sound_mem(&sound), Ok(1764));
    // リスナーが音源と同じ速さで離れるので、元の速さに戻る。
    dx.set_3d_sound_listener_velocity(v(0.0, 0.0, -17175.0))
        .unwrap();
    dx.set_current_position_sound_mem(0, &sound).unwrap();
    output.render(2);
    assert_eq!(dx.current_position_sound_mem(&sound), Ok(882));
    drop(dx);

    for one_metre in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let result = builder().sound_3d_one_metre(one_metre).init();
        assert_invalid(result.map(drop), "one_metre");
    }
}

#[test]
fn 通常の音と別の値の音を拒む() {
    let _lock = common::lock();
    let (other, _) = manual();
    let foreign = load(&other, &constant());
    drop(other);
    let (dx, _output) = manual();
    let normal = dx.load_sound_mem_by_mem_image(&constant()).unwrap();
    let not_3d = Error::from(CoreError::from(SoundDataError::Not3dSound));
    for (sound, error) in [(&normal, not_3d), (&foreign, Error::HandleOwnerMismatch)] {
        for (name, result) in [
            ("position", dx.set_3d_position_sound_mem(ZERO, sound)),
            ("radius", dx.set_3d_radius_sound_mem(1.0, sound)),
            ("velocity", dx.set_3d_velocity_sound_mem(ZERO, sound)),
            (
                "next_position",
                dx.set_next_play_3d_position_sound_mem(ZERO, sound),
            ),
            (
                "next_radius",
                dx.set_next_play_3d_radius_sound_mem(1.0, sound),
            ),
            (
                "next_velocity",
                dx.set_next_play_3d_velocity_sound_mem(ZERO, sound),
            ),
            (
                "reverb",
                dx.set_3d_reverb_param_sound_mem(ReverbPreset::Cave, sound),
            ),
            (
                "no_reverb",
                dx.set_3d_reverb_param_sound_mem(ReverbPreset::Default, sound),
            ),
            (
                "get_reverb",
                dx.get_3d_reverb_param_sound_mem(sound).map(drop),
            ),
        ] {
            assert_eq!(result, Err(error.clone()), "{name}");
        }
    }
}

fn energy(frames: &[[f32; 2]]) -> f32 {
    frames
        .as_flattened()
        .iter()
        .map(|value| value * value)
        .sum()
}

#[test]
fn 残響を設定して取得する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sound = load(&dx, &mono(&[16384; 441]));
    let default = SoundReverbParam::default();
    assert_eq!(dx.get_3d_reverb_param_sound_mem(&sound), Ok(default));
    // 初めは残響がない。
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    assert_frame(output.render(1)[440], [0.25; 2]);
    assert_eq!(energy(&output.render(20)), 0.0);

    dx.set_3d_reverb_param_sound_mem(ReverbPreset::Bathroom, &sound)
        .unwrap();
    let bathroom = SoundReverbParam::from(ReverbPreset::Bathroom);
    assert_eq!(dx.get_3d_reverb_param_sound_mem(&sound), Ok(bathroom));
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    // 2つ目の範囲を作るのは、機器が1つ目を再生し終えた後になる。
    output.render(2);
    // 音が終わった後も、残響だけが続く。
    assert_eq!(dx.check_sound_mem(&sound), Ok(false));
    let early = energy(&output.render(20));
    let late = energy(&output.render(20));
    assert!(early > late && late > 0.0, "{early} {late}");

    let param = SoundReverbParam {
        decay_time: 0.5,
        ..bathroom
    };
    dx.set_3d_reverb_param_sound_mem(param, &sound).unwrap();
    assert_eq!(dx.get_3d_reverb_param_sound_mem(&sound), Ok(param));
    let bad = SoundReverbParam {
        reverb_delay: 86,
        ..bathroom
    };
    assert_invalid(
        dx.set_3d_reverb_param_sound_mem(bad, &sound),
        "reverb_delay",
    );
    assert_invalid(
        dx.set_3d_reverb_param_sound_mem_all(bad, false),
        "reverb_delay",
    );
    assert_eq!(dx.get_3d_reverb_param_sound_mem(&sound), Ok(param));

    // すべての音を止めると、残響も消える。
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    output.render(5);
    dx.init_sound_mem();
    assert_eq!(energy(&output.render(20)), 0.0);
}

#[test]
fn 読み込んでいるすべての音に残響を設定する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    // 音がなくても成功する。
    dx.set_3d_reverb_param_sound_mem_all(ReverbPreset::Hallway, false)
        .unwrap();
    let normal = dx
        .load_sound_mem_by_mem_image(&mono(&[16384; 441]))
        .unwrap();
    let sounds = [(); 3].map(|()| load(&dx, &mono(&[16384; 441])));
    dx.set_3d_reverb_param_sound_mem(ReverbPreset::Room, &sounds[1])
        .unwrap();
    dx.set_3d_reverb_param_sound_mem_all(ReverbPreset::Cave, false)
        .unwrap();
    let after = load(&dx, &constant());
    for sound in &sounds {
        assert_eq!(
            dx.get_3d_reverb_param_sound_mem(sound),
            Ok(ReverbPreset::Cave.into())
        );
        dx.play_sound_mem(sound, PlayType::Back, true).unwrap();
        output.render(1);
        assert!(energy(&output.render(20)) > 0.0);
        dx.init_sound_mem();
    }
    assert_eq!(
        dx.get_3d_reverb_param_sound_mem(&after),
        Ok(SoundReverbParam::default())
    );
    assert!(!is_3d(&dx, &normal));
    dx.play_sound_mem(&normal, PlayType::Back, true).unwrap();
    output.render(1);
    assert_eq!(energy(&output.render(20)), 0.0);

    dx.set_3d_reverb_param_sound_mem_all(ReverbPreset::Default, false)
        .unwrap();
    dx.play_sound_mem(&sounds[0], PlayType::Back, true).unwrap();
    output.render(1);
    assert_eq!(energy(&output.render(20)), 0.0);
}

#[test]
fn 再生中の音だけに残響を設定する() {
    let _lock = common::lock();
    let (dx, output) = manual();
    let sounds = [(); 3].map(|()| load(&dx, &constant()));
    let normal = dx.load_sound_mem_by_mem_image(&constant()).unwrap();
    dx.play_sound_mem(&normal, PlayType::Loop, true).unwrap();
    dx.play_sound_mem(&sounds[0], PlayType::Loop, true).unwrap();
    // 終わった音は対象にしない。
    dx.play_sound_mem(&sounds[1], PlayType::Back, true).unwrap();
    output.render(1);
    dx.set_3d_reverb_param_sound_mem_all(ReverbPreset::Cave, true)
        .unwrap();
    for (sound, expected) in sounds.iter().zip([
        ReverbPreset::Cave,
        ReverbPreset::Default,
        ReverbPreset::Default,
    ]) {
        let param = dx.get_3d_reverb_param_sound_mem(sound);
        assert_eq!(param, Ok(expected.into()));
    }
    // 通常の音を止めると、残響だけが残る。
    output.render(20);
    dx.stop_sound_mem(&normal, false).unwrap();
    dx.stop_sound_mem(&sounds[0], false).unwrap();
    output.render(1);
    assert!(energy(&output.render(20)) > 0.0);
}

#[test]
fn ストリーム再生の音も3d音響で鳴らす() {
    let _lock = common::lock();
    let (dx, output) = manual();
    dx.set_create_sound_data_type(SoundDataType::MemPress);
    // 値が位置を表す音。速く再生しても、標本が欠けないことを確かめる。
    let samples: Vec<i16> = (0..30000).collect();
    let sound = load(&dx, &mono(&samples));
    dx.set_3d_position_sound_mem(v(0.0, 0.0, 1.4), &sound)
        .unwrap();
    dx.set_3d_velocity_sound_mem(v(0.0, 0.0, -343.5 / 2.0), &sound)
        .unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, true).unwrap();
    for block in 0..30 {
        wait_stream_sound(&dx, &sound);
        for (index, frame) in output.render(1).iter().enumerate() {
            let position = (block * 441 + index) as f32 * 2.0;
            let expected = position / 32768.0 * 0.9 / 2.0;
            assert_frame(*frame, [expected; 2]);
        }
    }
}

/// Windowsの`X3DAudioCalculate`と比べる。
///
/// WineのX3DAudioは計算の方法が異なるため、多くの試験はWindowsだけで成功する。
mod x3daudio {
    use std::ptr;

    use windows::{
        Win32::System::LibraryLoader::{
            GetProcAddress,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
            LoadLibraryExW,
        },
        core::{HRESULT, s, w},
    };

    use super::*;

    #[repr(C, packed(1))]
    struct Cone([f32; 8]);

    #[repr(C, packed(1))]
    struct Point([f32; 2]);

    #[repr(C, packed(1))]
    struct Curve {
        points: *const Point,
        count: u32,
    }

    #[repr(C, packed(1))]
    struct Listener {
        front: Vector,
        top: Vector,
        position: Vector,
        velocity: Vector,
        cone: *const Cone,
    }

    #[repr(C, packed(1))]
    struct Emitter {
        cone: *const Cone,
        front: Vector,
        top: Vector,
        position: Vector,
        velocity: Vector,
        inner_radius: f32,
        inner_radius_angle: f32,
        channel_count: u32,
        channel_radius: f32,
        channel_azimuths: *const f32,
        volume_curve: *const Curve,
        lfe_curve: *const Curve,
        low_pass_direct_curve: *const Curve,
        low_pass_reverb_curve: *const Curve,
        reverb_curve: *const Curve,
        curve_distance_scaler: f32,
        doppler_scaler: f32,
    }

    #[repr(C, packed(1))]
    struct Settings {
        matrix: *mut f32,
        delay_times: *mut f32,
        source_channels: u32,
        destination_channels: u32,
        low_pass_direct: f32,
        low_pass_reverb: f32,
        reverb_level: f32,
        doppler_factor: f32,
        emitter_to_listener_angle: f32,
        emitter_to_listener_distance: f32,
        emitter_velocity: f32,
        listener_velocity: f32,
    }

    type Initialize = unsafe extern "C" fn(u32, f32, *mut [u8; 20]) -> HRESULT;
    type Calculate =
        unsafe extern "C" fn(*const [u8; 20], *const Listener, *const Emitter, u32, *mut Settings);

    struct Heard {
        gains: [f32; 2],
        reverb: f32,
        /// 低域通過フィルターの係数。
        low_pass: f32,
        reverb_low_pass: f32,
        doppler: f32,
    }

    /// 原典と同じ設定で計算する。リスナーは原点で正面を向く。`velocities`は、リスナーと音源の速度。
    fn calculate(cone: Option<&Cone>, position: Vector, velocities: [Vector; 2]) -> Heard {
        let name = w!("xaudio2_9.dll");
        // SAFETY: 名前は、有効な文字列。Windowsのフォルダーだけから読み込む。
        let library = unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.unwrap();
        // SAFETY: `library`は読み込んだままで、名前は有効な文字列。
        let initialize = unsafe { GetProcAddress(library, s!("X3DAudioInitialize")) }.unwrap();
        // SAFETY: 上と同じ。
        let calculate = unsafe { GetProcAddress(library, s!("X3DAudioCalculate")) }.unwrap();
        // SAFETY: `x3daudio.h`の宣言と同じ型。
        let initialize: Initialize = unsafe { std::mem::transmute(initialize) };
        // SAFETY: 上と同じ。
        let calculate: Calculate = unsafe { std::mem::transmute(calculate) };

        let mut instance = [0; 20];
        const SPEAKER_STEREO: u32 = 0x3;
        // SAFETY: `instance`は、`X3DAUDIO_HANDLE`と同じ大きさ。
        unsafe { initialize(SPEAKER_STEREO, 343.5, &mut instance) }.unwrap();

        let front = v(0.0, 0.0, 1.0);
        let top = v(0.0, 1.0, 0.0);
        let listener = Listener {
            front,
            top,
            position: ZERO,
            velocity: velocities[0],
            cone: cone.map_or(ptr::null(), ptr::from_ref),
        };
        let volume = [Point([0.0, 1.0]), Point([1.0, 0.0])];
        let reverb = [Point([0.0, 0.5]), Point([0.75, 1.0]), Point([1.0, 0.0])];
        let curve = |points: &[Point]| Curve {
            points: points.as_ptr(),
            count: points.len() as u32,
        };
        let (volume, reverb) = (curve(&volume), curve(&reverb));
        let azimuth = 0.0;
        // すべての向きに同じ音を出す。
        let emitter_cone = Cone([0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0]);
        let emitter = Emitter {
            cone: &emitter_cone,
            front,
            top,
            position,
            velocity: velocities[1],
            inner_radius: 2.0,
            inner_radius_angle: std::f32::consts::FRAC_PI_4,
            channel_count: 1,
            channel_radius: 0.1,
            channel_azimuths: &azimuth,
            volume_curve: &volume,
            lfe_curve: ptr::null(),
            low_pass_direct_curve: ptr::null(),
            low_pass_reverb_curve: ptr::null(),
            reverb_curve: &reverb,
            curve_distance_scaler: 14.0,
            doppler_scaler: 1.0,
        };
        let mut gains = [0.0; 2];
        let mut settings = Settings {
            matrix: gains.as_mut_ptr(),
            delay_times: ptr::null_mut(),
            source_channels: 1,
            destination_channels: 2,
            low_pass_direct: 0.0,
            low_pass_reverb: 0.0,
            reverb_level: 0.0,
            doppler_factor: 0.0,
            emitter_to_listener_angle: 0.0,
            emitter_to_listener_distance: 0.0,
            emitter_velocity: 0.0,
            listener_velocity: 0.0,
        };
        // MATRIX、LPF_DIRECT、LPF_REVERB、REVERB、DOPPLER。
        const FLAGS: u32 = 0x1 | 0x4 | 0x8 | 0x10 | 0x20;
        // SAFETY: どのポインターも、呼び出しの間は有効な、`x3daudio.h`の宣言と同じ配置の値を指す。
        unsafe { calculate(&instance, &listener, &emitter, FLAGS, &mut settings) };
        Heard {
            gains,
            reverb: settings.reverb_level,
            low_pass: settings.low_pass_direct,
            reverb_low_pass: settings.low_pass_reverb,
            doppler: settings.doppler_factor,
        }
    }

    /// 正面からの角度(度)と距離で、水平面上の位置を表す。
    fn polar(degrees: f32, distance: f32) -> Vector {
        let (sin, cos) = degrees.to_radians().sin_cos();
        v(sin * distance, 0.0, cos * distance)
    }

    /// 係数が`coefficient`の低域通過フィルターが、1標本ごとに向きの変わる音を通す割合。
    ///
    /// XAudio2の状態変数フィルターの伝達関数`F^2 / (z^2 - (2 - F - F^2) z + (1 - F))`の、`z = -1`での値。
    fn response(coefficient: f32) -> f32 {
        let f = 2.0 * (std::f32::consts::FRAC_PI_6 * coefficient).sin();
        f * f / (4.0 - 2.0 * f - f * f)
    }

    /// 音の大きさを`expected`と比べる。`is_high`は、1標本ごとに向きの変わる音か。
    #[track_caller]
    fn compare(
        output: &ManualSoundOutput,
        position: Vector,
        expected: &Heard,
        reverb: f32,
        is_high: bool,
    ) {
        let actual = settle(output).map(f32::abs);
        let filter = |coefficient| if is_high { response(coefficient) } else { 1.0 };
        for side in 0..2 {
            let direct = expected.gains[side] * filter(expected.low_pass);
            let expected = 0.5 * (direct + reverb * filter(expected.reverb_low_pass));
            assert!(
                (actual[side] - expected).abs() < 2e-3,
                "{position:?} {side}: {} != {expected}",
                actual[side]
            );
        }
    }

    #[test]
    fn 左右の振り分けと距離による減衰が一致する() {
        let _lock = common::lock();
        let (dx, output, sound) = playing();
        dx.set_3d_sound_listener_cone_volume(1.0, 1.0).unwrap();
        let mut positions = vec![
            ZERO,
            v(0.0, 7.0, 0.0),
            v(1.0, -9.0, 0.5),
            v(-3.0, 4.0, 5.0),
            v(1.0, 3.0, 0.0),
            v(2.0, 5.0, -4.0),
        ];
        for degrees in (-180..180).step_by(20) {
            for distance in [0.3, 1.0, 1.7, 3.0, 9.0, 13.0, 20.0] {
                positions.push(polar(degrees as f32, distance));
            }
        }
        for position in positions {
            dx.set_3d_position_sound_mem(position, &sound).unwrap();
            let expected = calculate(None, position, [ZERO; 2]);
            compare(&output, position, &expected, 0.0, false);
        }
    }

    #[test]
    fn 距離によるこもり方が一致する() {
        let _lock = common::lock();
        let (dx, output) = manual();
        dx.set_3d_sound_listener_cone_volume(1.0, 1.0).unwrap();
        let sound = load(&dx, &mono(&[16384, -16384].repeat(50)));
        dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
        for distance in [0.0, 1.0, 5.0, 9.0, 13.0] {
            let position = polar(0.0, distance);
            dx.set_3d_position_sound_mem(position, &sound).unwrap();
            let expected = calculate(None, position, [ZERO; 2]);
            compare(&output, position, &expected, 0.0, true);
        }
    }

    #[test]
    fn ドップラー効果が一致する() {
        let _lock = common::lock();
        let (dx, output) = manual();
        let sound = load(&dx, &mono(&[0; 100_000]));
        dx.set_sound_current_time_type(SoundCurrentTimeType::Soft);
        dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
        let position = v(3.0, -4.0, 5.0);
        dx.set_3d_position_sound_mem(position, &sound).unwrap();
        let fast = v(-2000.0, 0.0, 0.0);
        for velocities in [
            [ZERO; 2],
            [ZERO, v(-30.0, 20.0, 10.0)],
            [v(10.0, 0.0, -50.0), v(30.0, -20.0, 100.0)],
            [ZERO, v(0.0, 0.0, -200.0)],
            // 上限に近い速さと、音より速い動き。
            [ZERO, v(-700.0, 0.0, 0.0)],
            [ZERO, v(2000.0, 0.0, 0.0)],
            [v(2000.0, 0.0, 0.0), ZERO],
            [v(-600.0, 0.0, 0.0), ZERO],
            [fast, fast],
        ] {
            let [listener, velocity] = velocities;
            dx.set_3d_sound_listener_velocity(listener).unwrap();
            dx.set_3d_velocity_sound_mem(velocity, &sound).unwrap();
            dx.set_current_position_sound_mem(0, &sound).unwrap();
            output.render(20);
            let actual = dx.current_position_sound_mem(&sound).unwrap() as f32 / 8820.0;
            let expected = calculate(None, position, velocities).doppler;
            assert!(
                (actual - expected).abs() < 2e-3,
                "{velocities:?}: {actual} != {expected}"
            );
        }
    }

    #[test]
    fn 後ろの音の聞こえ方が一致する() {
        use std::f32::consts::PI;

        let _lock = common::lock();
        let (dx, output) = manual();
        // 残響に送った音を、そのまま鳴らす。
        let dry = SoundReverbParam {
            wet_dry_mix: 0.0,
            ..SoundReverbParam::default()
        };
        // 原典の既定値。
        let cone = Cone([
            PI * 5.0 / 6.0,
            PI * 11.0 / 6.0,
            1.0,
            0.75,
            0.0,
            0.25,
            0.708,
            1.0,
        ]);
        let mut positions = vec![v(0.0, 7.0, 0.0), v(1.0, -9.0, 0.5), v(-3.0, 4.0, -5.0)];
        for degrees in [0.0, 60.0, 75.0, 100.0, -130.0, 165.0, 180.0] {
            for distance in [4.0, 10.0, 12.0] {
                positions.push(polar(degrees, distance));
            }
        }
        for is_high in [false, true] {
            let other = if is_high { -16384 } else { 16384 };
            let sound = load(&dx, &mono(&[16384, other].repeat(50)));
            dx.set_3d_reverb_param_sound_mem(dry, &sound).unwrap();
            dx.play_sound_mem(&sound, PlayType::Loop, true).unwrap();
            for &position in &positions {
                dx.set_3d_position_sound_mem(position, &sound).unwrap();
                let expected = calculate(Some(&cone), position, [ZERO; 2]);
                compare(&output, position, &expected, expected.reverb, is_high);
            }
        }
    }
}
