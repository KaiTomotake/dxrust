use super::*;
use crate::{Mixer, PcmSound, SampleFormat, SoundId};

const RATE: u32 = 1000;

fn format(samples_per_sec: u32, channels: u16) -> SoundFormat {
    SoundFormat::new(samples_per_sec, channels, SampleFormat::F32)
}

/// 左右に同じ値を並べる。
fn frames(values: &[f32]) -> StereoFrames {
    StereoFrames::new(values.iter().map(|&value| [value; 2])).unwrap()
}

/// `values`を追加し、再生を始めたプレイヤーを持つミキサーを作る。
fn playing(samples_per_sec: u32, values: &[f32]) -> (Mixer, SoundId) {
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add_player(format(samples_per_sec, 1)).unwrap();
    let player = mixer.player_mut(id).unwrap();
    player.add(frames(values)).unwrap();
    player.start();
    (mixer, id)
}

#[track_caller]
fn assert_next(mixer: &mut Mixer, expected: &[f32]) {
    let mut output = vec![[7.0; 2]; expected.len()];
    mixer.render(&mut output);
    for (frame, &expected) in output.iter().zip(expected) {
        for value in frame {
            assert!((value - expected).abs() < 1e-5, "{output:?}");
        }
    }
}

/// 再生していない標本の数。
fn stock(mixer: &mut Mixer, id: SoundId, played: u64) -> (u64, u64) {
    let stock = mixer.player_mut(id).unwrap().stock(played);
    (stock.samples, stock.sound_buffer_samples)
}

#[test]
fn 追加した順に再生し尽きたら無音になる() {
    let (mut mixer, id) = playing(RATE, &[1.0, 2.0]);
    let player = mixer.player_mut(id).unwrap();
    player.add(frames(&[3.0])).unwrap();
    assert_next(&mut mixer, &[1.0, 2.0]);
    assert_next(&mut mixer, &[3.0, 0.0, 0.0]);
    assert_next(&mut mixer, &[0.0]);
    let player = mixer.player_mut(id).unwrap();
    assert!(player.is_playing());
    player.add(frames(&[4.0, 5.0])).unwrap();
    assert_next(&mut mixer, &[4.0, 5.0, 0.0]);
}

#[test]
fn 始めるまで鳴らさず止めたら続きから鳴らす() {
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add_player(format(RATE, 1)).unwrap();
    let player = mixer.player_mut(id).unwrap();
    player.add(frames(&[1.0, 2.0, 3.0])).unwrap();
    assert!(!player.is_playing());
    assert_next(&mut mixer, &[0.0, 0.0]);
    mixer.player_mut(id).unwrap().start();
    assert_next(&mut mixer, &[1.0]);
    mixer.player_mut(id).unwrap().start();
    assert_next(&mut mixer, &[2.0]);
    let player = mixer.player_mut(id).unwrap();
    player.stop();
    assert!(!player.is_playing());
    assert_next(&mut mixer, &[0.0, 0.0]);
    assert_eq!(stock(&mut mixer, id, 6), (1, 0));
    mixer.player_mut(id).unwrap().start();
    assert_next(&mut mixer, &[3.0, 0.0]);
}

#[test]
fn 再生の途中で始めても止めても続きの位置と記録を失わない() {
    // 1標本が2フレームになるので、奇数のフレームで端数が残る。
    let (mut mixer, id) = playing(500, &[1.0, 3.0, 5.0]);
    assert_next(&mut mixer, &[1.0]);
    mixer.player_mut(id).unwrap().start();
    assert_next(&mut mixer, &[2.0]);
    assert_next(&mut mixer, &[3.0]);
    assert_eq!(stock(&mut mixer, id, 0), (2, 1));
    mixer.player_mut(id).unwrap().stop();
    assert_eq!(stock(&mut mixer, id, 0), (2, 1));
    mixer.player_mut(id).unwrap().start();
    assert_eq!(stock(&mut mixer, id, 0), (2, 1));
    assert_next(&mut mixer, &[4.0, 5.0]);
}

#[test]
fn 標本が尽きた後に止める() {
    let (mut mixer, id) = playing(RATE, &[1.0]);
    assert_next(&mut mixer, &[1.0, 0.0]);
    let player = mixer.player_mut(id).unwrap();
    player.stop();
    assert!(!player.is_playing());
    player.add(frames(&[2.0])).unwrap();
    assert_next(&mut mixer, &[0.0]);
}

#[test]
fn 空の標本を追加しても続きの位置が変わらない() {
    let (mut mixer, id) = playing(500, &[1.0, 3.0]);
    assert_next(&mut mixer, &[1.0]);
    mixer.player_mut(id).unwrap().add(frames(&[])).unwrap();
    assert_next(&mut mixer, &[2.0, 3.0, 1.5, 0.0]);
}

#[test]
fn 作った直後の状態に戻す() {
    let (mut mixer, id) = playing(400, &[1.0, 2.0, 3.0, 4.0]);
    assert_next(&mut mixer, &[1.0, 1.4, 1.8, 2.2]);
    assert_next(&mut mixer, &[2.6, 3.0, 3.4, 3.8]);
    // 戻り値は、戻す前の状態を持つ。
    let before = mixer.player_mut(id).unwrap().reset();
    assert!(before.is_playing());
    assert_eq!(before.stock(8).samples, 1);
    // 機器の再生が遅れていても、戻す前の記録を使わない。
    for played in 0..=8 {
        assert_eq!(stock(&mut mixer, id, played), (0, 0), "{played}");
    }
    assert!(!mixer.player_mut(id).unwrap().is_playing());
    let player = mixer.player_mut(id).unwrap();
    player.add(frames(&[5.0, 5.0])).unwrap();
    assert_next(&mut mixer, &[0.0]);
    mixer.player_mut(id).unwrap().start();
    // 端数も残らない。
    assert_next(&mut mixer, &[5.0, 5.0, 5.0, 4.0]);
    assert_eq!(stock(&mut mixer, id, 9), (1, 1));
}

#[test]
fn すべてのプレイヤーを戻す() {
    let (mut mixer, first) = playing(RATE, &[1.0]);
    let second = mixer.add_player(format(RATE, 1)).unwrap();
    assert_ne!(first, second);
    mixer.player_mut(second).unwrap().start();
    // 標本があり、始めていないもの
    let third = mixer.add_player(format(RATE, 1)).unwrap();
    let player = mixer.player_mut(third).unwrap();
    player.add(frames(&[1.0, 2.0])).unwrap();
    assert_eq!(mixer.player_count(), 3);
    assert_eq!(mixer.reset_players().len(), 3);
    assert_eq!(mixer.player_count(), 3);
    for id in [first, second, third] {
        assert!(!mixer.player_mut(id).unwrap().is_playing());
        assert_eq!(stock(&mut mixer, id, 0), (0, 0));
    }
}

#[test]
fn 出力の周波数に合わせて補間する() {
    // 1標本が2フレームになる。最後の標本の後は無音とみなす。
    let (mut mixer, _) = playing(500, &[1.0, 3.0, -1.0]);
    assert_next(&mut mixer, &[1.0, 2.0, 3.0, 1.0, -1.0, -0.5, 0.0]);
    // 2標本ごとに1つを使う。
    let (mut mixer, id) = playing(2000, &[1.0, 9.0, 2.0, 9.0, 3.0]);
    assert_next(&mut mixer, &[1.0, 2.0]);
    assert_eq!(stock(&mut mixer, id, 0), (1, 4));
    assert_next(&mut mixer, &[3.0, 0.0]);
    assert_eq!(stock(&mut mixer, id, 0), (0, 5));
    // 1.5倍の速さ
    let (mut mixer, _) = playing(1500, &[0.0, 1.0, 2.0, 3.0, 4.0]);
    assert_next(&mut mixer, &[0.0, 1.5, 3.0, 2.0]);
}

#[test]
fn 左右を別々に補間する() {
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add_player(format(500, 2)).unwrap();
    let player = mixer.player_mut(id).unwrap();
    let frames = [[1.0, 0.0], [0.0, 1.0]];
    player
        .add(StereoFrames::new(frames.into_iter()).unwrap())
        .unwrap();
    player.start();
    let mut output = [[7.0; 2]; 5];
    mixer.render(&mut output);
    assert_eq!(
        output,
        [[1.0, 0.0], [0.5, 0.5], [0.0, 1.0], [0.0, 0.5], [0.0, 0.0]]
    );
}

#[test]
fn 分けて追加し分けて混ぜても途切れない() {
    let values: Vec<f32> = (0..300).map(|i| (i as f32 * 0.37).sin()).collect();
    let (mut whole, _) = playing(700, &values);
    let mut expected = vec![[0.0; 2]; 400];
    whole.render(&mut expected);
    let (mut mixer, id) = playing(700, &values[..50]);
    let mut output = Vec::new();
    for (index, added) in values[50..].chunks(25).enumerate() {
        mixer.player_mut(id).unwrap().add(frames(added)).unwrap();
        let mut part = vec![[0.0; 2]; 30 + index % 3];
        mixer.render(&mut part);
        output.extend(part);
    }
    assert_eq!(output, expected[..output.len()]);
}

#[test]
fn 尽きた後に追加した標本は先頭から鳴る() {
    // 1標本が2.5フレームなので、尽きたときに端数が残る。
    let (mut mixer, id) = playing(400, &[1.0]);
    assert_next(&mut mixer, &[1.0, 0.6, 0.2, 0.0]);
    let player = mixer.player_mut(id).unwrap();
    player.add(frames(&[2.0, 4.0])).unwrap();
    assert_next(&mut mixer, &[2.0, 2.8, 3.6]);
}

#[test]
fn 音と混ざり一緒に止まる() {
    let (mut mixer, id) = playing(RATE, &[0.25; 6]);
    let second = mixer.add_player(format(RATE, 1)).unwrap();
    let player = mixer.player_mut(second).unwrap();
    player.add(frames(&[0.125; 2])).unwrap();
    player.start();
    let bytes = [0.5_f32; 4].iter().flat_map(|v| v.to_le_bytes()).collect();
    let sound = mixer.add(PcmSound::new(format(RATE, 1), bytes).unwrap(), []);
    mixer.play(sound, false, true);
    assert_next(&mut mixer, &[0.875]);
    mixer.set_paused(true);
    assert_next(&mut mixer, &[0.0, 0.0]);
    assert_eq!(stock(&mut mixer, id, 3), (5, 0));
    mixer.set_paused(false);
    assert_next(&mut mixer, &[0.875, 0.75]);
    // 音をすべて止めても、プレイヤーは止まらない。
    mixer.stop_all();
    assert_next(&mut mixer, &[0.25]);
    // 取り除くと鳴らない。
    let removed = mixer.remove_player(id).unwrap();
    assert_eq!(removed.format(), format(RATE, 1));
    assert_next(&mut mixer, &[0.0]);
    assert!(mixer.player_mut(id).is_none());
    assert!(mixer.remove_player(id).is_none());
}

#[test]
fn 機器が再生し終えていない数を返す() {
    let (mut mixer, id) = playing(RATE, &[1.0; 25]);
    assert_eq!(stock(&mut mixer, id, 0), (25, 0));
    assert_next(&mut mixer, &[1.0; 10]);
    assert_next(&mut mixer, &[1.0; 10]);
    for (played, expected) in [
        (0, 20),
        (1, 19),
        (9, 11),
        (10, 10),
        (19, 1),
        (20, 0),
        (99, 0),
    ] {
        assert_eq!(stock(&mut mixer, id, played), (5, expected), "{played}");
    }
    // 途中で尽きた後の無音は数えない。
    let mut output = [[0.0; 2]; 10];
    mixer.render(&mut output);
    for (played, expected) in [(20, 5), (24, 1), (25, 0), (30, 0)] {
        assert_eq!(stock(&mut mixer, id, played), (0, expected), "{played}");
    }
    // 無音の間に進んだ分を、次に追加した標本から引かない。
    mixer.render(&mut output);
    let player = mixer.player_mut(id).unwrap();
    player.add(frames(&[1.0; 5])).unwrap();
    mixer.render(&mut output);
    for (played, expected) in [
        (24, 6),
        (25, 5),
        (30, 5),
        (39, 5),
        (40, 5),
        (42, 3),
        (45, 0),
    ] {
        assert_eq!(stock(&mut mixer, id, played), (0, expected), "{played}");
    }
}

#[test]
fn 周波数が異なっても再生し終えていない数を返す() {
    let (mut mixer, id) = playing(400, &[1.0; 10]);
    // 3フレームで1標本と、端数の0.2標本を使う。
    assert_next(&mut mixer, &[1.0; 3]);
    assert_next(&mut mixer, &[1.0; 3]);
    for (played, expected) in [(0, 2), (2, 2), (3, 1), (4, 1), (5, 0), (6, 0)] {
        assert_eq!(stock(&mut mixer, id, played), (8, expected), "{played}");
    }
}

#[test]
fn 古い記録を捨てても正しい数を返す() {
    let (mut mixer, id) = playing(RATE, &[1.0; 200]);
    for _ in 0..100 {
        assert_next(&mut mixer, &[1.0]);
    }
    for played in 36..=100 {
        assert_eq!(stock(&mut mixer, id, played), (100, 100 - played));
    }
    // 記録より前は、残っている中で最も古い記録の時点とみなす。
    assert_eq!(stock(&mut mixer, id, 0), (100, 64));
    assert_eq!(mixer.player_mut(id).unwrap().snapshots.len(), MAX_SNAPSHOTS);
}

/// 標本をまとめ、結果をすべて取り出す。
fn to_stereo(format: SoundFormat, bytes: &[u8]) -> Vec<[f32; 2]> {
    let mut frames = SamplePlayer::to_stereo(format, bytes).unwrap();
    let mut values = Vec::new();
    while let [Some(frame), _] = frames.first_two() {
        values.push(frame);
        frames.advance(1);
    }
    values
}

#[test]
fn 標本を左右にまとめる() {
    let bytes =
        |values: &[f32]| -> Vec<u8> { values.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let convert = |channels, values: &[f32]| to_stereo(format(RATE, channels), &bytes(values));
    assert_eq!(convert(1, &[1.0, 2.0]), [[1.0; 2], [2.0; 2]]);
    assert_eq!(convert(2, &[1.0, 2.0, 3.0, 4.0]), [[1.0, 2.0], [3.0, 4.0]]);
    assert_eq!(convert(2, &[1.0, 2.0, 3.0]), [[1.0, 2.0]]);
    // 4チャンネルでは、後ろの左右を、エネルギーが半分になる大きさで加える。
    let half = std::f32::consts::FRAC_1_SQRT_2;
    assert_eq!(
        convert(4, &[1.0, 2.0, 4.0, 8.0, 0.0, 0.0, 0.0, 1.0]),
        [[1.0 + 4.0 * half, 2.0 + 8.0 * half], [0.0, half]]
    );
    // 指定した配置に従う。前の中央、低音用、後ろの中央。
    let masked = SoundFormat {
        channel_mask: 0x4 | 0x8 | 0x100,
        ..format(RATE, 3)
    };
    assert_eq!(to_stereo(masked, &bytes(&[1.0, 2.0, 0.0])), [[half; 2]]);
    let bytes = [0, 128, 192];
    let format = SoundFormat::new(RATE, 1, SampleFormat::U8);
    assert_eq!(to_stereo(format, &bytes), [[-1.0; 2], [0.0; 2], [0.5; 2]]);
}

#[test]
fn 扱えない形式を拒否する() {
    let mut mixer = Mixer::new(RATE);
    for (samples_per_sec, channels) in [(0, 1), (RATE, 0), (RATE, 9)] {
        let error = SoundDataError::UnsupportedFormat {
            channels,
            samples_per_sec,
        };
        let format = format(samples_per_sec, channels);
        assert_eq!(mixer.add_player(format), Err(error.clone()));
        assert_eq!(
            SamplePlayer::to_stereo(format, &[0; 64]).unwrap_err(),
            error
        );
    }
}

#[test]
fn 極端な周波数でも壊れない() {
    let (mut mixer, id) = playing(u32::MAX, &[1.0; 100]);
    assert_next(&mut mixer, &[1.0, 0.0]);
    assert_eq!(stock(&mut mixer, id, u64::MAX), (0, 0));
    let (mut mixer, id) = playing(1, &[1.0, 1.0]);
    let samples = RATE as usize;
    assert_next(&mut mixer, &vec![1.0; samples]);
    assert_eq!(stock(&mut mixer, id, 999), (1, 1));
    assert_eq!(stock(&mut mixer, id, 1000), (1, 0));
}
