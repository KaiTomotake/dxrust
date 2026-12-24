use std::sync::{
    Arc,
    Mutex,
    atomic::{AtomicU32, Ordering},
};

use super::*;
use crate::{
    PcmSound,
    SampleFormat,
    SampleSource,
    SoundFormat,
    clamp_volume,
    sound::route::PlayPlan,
};

const RATE: u32 = 1000;

/// 16ビットの標本から音を作る。
fn sound(channels: u16, rate: u32, values: &[i16]) -> PcmSound {
    let bytes = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    PcmSound::new(SoundFormat::new(rate, channels, SampleFormat::I16), bytes).unwrap()
}

/// 標本を、16ビットの整数の単位で表す。
fn unit(value: f32) -> f32 {
    value * 32768.0
}

/// `voices`回まで重ねられる音を1つ登録したミキサーを作る。
fn mixer(sound: PcmSound, voices: usize) -> (Mixer, SoundId) {
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add(sound.clone(), vec![sound; voices - 1]);
    (mixer, id)
}

fn render(mixer: &mut Mixer, count: usize) -> Vec<[f32; 2]> {
    // 前の内容が残らないことも確かめる。
    let mut output = vec![[7.0; 2]; count];
    mixer.render(&mut output);
    output.iter().map(|frame| frame.map(unit)).collect()
}

/// 左右に同じ値が出ることを確かめる。
#[track_caller]
fn assert_mono(mixer: &mut Mixer, expected: &[f32]) {
    let output = render(mixer, expected.len());
    for (index, (frame, &expected)) in output.iter().zip(expected).enumerate() {
        for value in frame {
            assert!((value - expected).abs() < 1e-3, "{index}: {output:?}");
        }
    }
}

#[test]
fn 標本をそのまま再生して終わる() {
    let (mut mixer, id) = mixer(sound(2, RATE, &[1, -2, 3, -4, i16::MIN, i16::MAX]), 1);
    assert_eq!(render(&mut mixer, 1), [[0.0; 2]]);
    mixer.play(id, false, true);
    assert_eq!(
        render(&mut mixer, 4),
        [[1.0, -2.0], [3.0, -4.0], [-32768.0, 32767.0], [0.0, 0.0]]
    );
    assert_eq!(mixer.position(id, SoundCurrentTimeType::Soft, 0), 3);
    assert!(!mixer.sound(id).unwrap().is_playing());
    assert_eq!(mixer.mixed(), 5);
}

#[test]
fn 分けて作っても結果が変わらない() {
    let values: Vec<i16> = (0..2000).map(|v| v * 7).collect();
    let run = |sizes: &[usize]| {
        let (mut mixer, id) = mixer(sound(1, 700, &values), 1);
        mixer.play(id, true, true);
        let sizes = sizes.iter().cycle();
        let mut output = Vec::new();
        for &size in sizes {
            if output.len() >= 6000 {
                break;
            }
            output.extend(render(&mut mixer, size));
        }
        output.truncate(6000);
        output
    };
    assert_eq!(run(&[6000]), run(&[1, 7, 441, 256, 3]));
}

#[test]
fn 周波数の違いを線形に補う() {
    // 半分の速さ。最後の標本の次は、無音とみなす。
    let (mut mixer, id) = mixer(sound(1, 500, &[0, 100, 200]), 1);
    mixer.play(id, false, true);
    assert_mono(
        &mut mixer,
        &[0.0, 50.0, 100.0, 150.0, 200.0, 100.0, 0.0, 0.0],
    );

    // 2.5倍の速さ
    let values: Vec<i16> = (0..10).map(|v| v * 10).collect();
    let (mut mixer, id) = self::mixer(sound(1, 2500, &values), 1);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[0.0, 25.0, 50.0, 75.0, 0.0]);
}

#[test]
fn 端数の誤差がたまらない() {
    // 44100と48000の比は割り切れない。1秒後に、ちょうど44100サンプル進む。
    let mut mixer = Mixer::new(48000);
    let id = mixer.add(sound(1, 44100, &vec![0; 44100 * 3]), []);
    mixer.play(id, false, true);
    for second in 1..=2 {
        mixer.render(&mut vec![[0.0; 2]; 48000]);
        assert_eq!(
            mixer.position(id, SoundCurrentTimeType::Soft, 0),
            44100 * second
        );
    }
}

#[test]
fn 再生中に周波数を変える() {
    let values: Vec<i16> = (0..100).collect();
    let (mut mixer, id) = mixer(sound(1, RATE, &values), 1);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[0.0, 1.0]);
    mixer.sound_mut(id).unwrap().set_frequency(3000);
    assert_eq!(mixer.sound(id).unwrap().frequency(), 3000);
    assert_mono(&mut mixer, &[2.0, 5.0, 8.0]);
    mixer.sound_mut(id).unwrap().set_frequency(u32::MAX);
    assert_mono(&mut mixer, &[11.0, 0.0]);
    assert_eq!(mixer.position(id, SoundCurrentTimeType::Soft, 0), 100);
}

#[test]
fn 音量とパンを適用する() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[10000; 20]), 1);
    mixer.play(id, true, true);
    // -20デシベル
    let sound = mixer.sound_mut(id).unwrap();
    sound.set_volume(None, clamp_volume(8000)).unwrap();
    assert_mono(&mut mixer, &[1000.0]);
    // 右に寄せると、左が下がる。
    mixer.sound_mut(id).unwrap().set_pan(2000);
    let [left, right] = render(&mut mixer, 1)[0];
    assert!((left - 100.0).abs() < 0.01 && (right - 1000.0).abs() < 0.01);
    mixer.sound_mut(id).unwrap().set_pan(-10000);
    let [left, right] = render(&mut mixer, 1)[0];
    assert!((left - 1000.0).abs() < 0.01 && right == 0.0);
    mixer
        .sound_mut(id)
        .unwrap()
        .set_volume(None, -10000)
        .unwrap();
    assert_eq!(render(&mut mixer, 1), [[0.0; 2]]);
}

#[test]
fn チャンネルごとに音量を変える() {
    let (mut mixer, id) = mixer(sound(2, RATE, &[1000; 20]), 1);
    mixer.play(id, true, true);
    let sound = mixer.sound_mut(id).unwrap();
    sound.set_volume(Some(1), -2000).unwrap();
    assert_eq!((sound.volume(0), sound.volume(1)), (Ok(0), Ok(-2000)));
    let [left, right] = render(&mut mixer, 1)[0];
    assert!((left - 1000.0).abs() < 0.01 && (right - 100.0).abs() < 0.01);
    let sound = mixer.sound_mut(id).unwrap();
    let error = SoundDataError::ChannelNotFound {
        channel: 2,
        channels: 2,
    };
    assert_eq!(sound.set_volume(Some(2), 0), Err(error.clone()));
    assert_eq!(sound.set_next_volume(Some(2), 0), Err(error.clone()));
    assert_eq!(sound.volume(2), Err(error));
}

#[test]
fn 複数の音を加える() {
    let (mut mixer, first) = mixer(sound(1, RATE, &[30000, 1, 2]), 1);
    let second = mixer.add(sound(1, RATE, &[20000, 10]), []);
    assert_eq!(mixer.sound_count(), 2);
    mixer.play(first, false, true);
    mixer.play(second, false, true);
    // 範囲を超えても、ここでは切り詰めない。
    assert_mono(&mut mixer, &[50000.0, 11.0, 2.0, 0.0]);
}

#[test]
fn 重ねられる数まで重ねて鳴らす() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 10, 100, 1000, 10000]), 2);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0]);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[11.0]);
    // 3回目は、最も古い再生を止めて使う。
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[11.0, 110.0, 1100.0, 11000.0, 10000.0, 0.0]);
}

#[test]
fn 止めた位置の続きから再生する() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3, 4, 5]), 3);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0, 2.0]);
    mixer.stop(id, false);
    assert_mono(&mut mixer, &[0.0, 0.0]);
    assert_eq!(mixer.position(id, SoundCurrentTimeType::Soft, 0), 2);
    mixer.play(id, false, false);
    assert_mono(&mut mixer, &[3.0, 4.0, 5.0, 0.0]);
    // 終わりまで再生した後は、先頭から始める。
    mixer.play(id, false, false);
    assert_mono(&mut mixer, &[1.0]);
    // 先頭からの指定なら、止めた位置を使わない。
    mixer.stop(id, false);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0]);
}

#[test]
fn 続きからの指定では再生中の分を止めない() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3, 4]), 1);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0]);
    mixer
        .sound_mut(id)
        .unwrap()
        .set_next_volume(None, -10000)
        .unwrap();
    mixer.play(id, false, false);
    assert_mono(&mut mixer, &[2.0]);
    // 何もしなかった再生は、次の再生のための設定を使わない。
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[0.0]);
}

#[test]
fn 重ねて鳴らす音をすべて止める() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1; 9]), 3);
    mixer.play(id, true, true);
    mixer.play(id, true, true);
    assert_mono(&mut mixer, &[2.0]);
    mixer.stop(id, false);
    assert_mono(&mut mixer, &[0.0]);
    assert!(!mixer.is_audible(id, 0));
}

#[test]
fn 次の再生だけ設定を変える() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1000, 2000, 3000, 4000]), 1);
    let sound = mixer.sound_mut(id).unwrap();
    sound.set_next_volume(None, -2000).unwrap();
    sound.set_next_pan(-10000);
    sound.set_next_frequency(2000);
    // 再生するまでは、今の設定のまま。
    assert_eq!(
        (sound.volume(0), sound.pan(), sound.frequency()),
        (Ok(0), 0, 1000)
    );
    mixer.play(id, false, true);
    let sound = mixer.sound(id).unwrap();
    assert_eq!(
        (sound.volume(0), sound.pan(), sound.frequency()),
        (Ok(-2000), -10000, 2000)
    );
    let output = render(&mut mixer, 3);
    for (frame, expected) in output.iter().zip([100.0, 300.0, 0.0]) {
        assert!(
            (frame[0] - expected).abs() < 0.01 && frame[1] == 0.0,
            "{output:?}"
        );
    }
    mixer.play(id, false, true);
    let sound = mixer.sound(id).unwrap();
    assert_eq!(
        (sound.volume(0), sound.pan(), sound.frequency()),
        (Ok(0), 0, 1000)
    );
    assert_mono(&mut mixer, &[1000.0, 2000.0]);
}

#[test]
fn 全体を繰り返す() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3]), 1);
    mixer.play(id, true, true);
    assert_mono(&mut mixer, &[1.0, 2.0, 3.0, 1.0, 2.0, 3.0, 1.0]);
    assert_eq!(mixer.position(id, SoundCurrentTimeType::Soft, 0), 1);
}

#[test]
fn 繰り返しの継ぎ目を補う() {
    let (mut mixer, id) = mixer(sound(1, 500, &[100, 200]), 1);
    mixer.play(id, true, true);
    assert_mono(&mut mixer, &[100.0, 150.0, 200.0, 150.0, 100.0, 150.0]);
}

#[test]
fn ループ範囲を繰り返す() {
    let area = |start, end| LoopArea { start, end };
    // (範囲, 繰り返す再生か, 期待する標本)
    let cases: [(LoopArea, bool, [f32; 8]); 7] = [
        // 戻る位置を設定すると、繰り返さない再生でも繰り返す。
        (
            area(Some(1), Some(3)),
            false,
            [1.0, 2.0, 3.0, 2.0, 3.0, 2.0, 3.0, 2.0],
        ),
        (
            area(Some(1), Some(3)),
            true,
            [1.0, 2.0, 3.0, 2.0, 3.0, 2.0, 3.0, 2.0],
        ),
        (
            area(Some(2), None),
            false,
            [1.0, 2.0, 3.0, 4.0, 3.0, 4.0, 3.0, 4.0],
        ),
        (
            area(Some(0), None),
            false,
            [1.0, 2.0, 3.0, 4.0, 1.0, 2.0, 3.0, 4.0],
        ),
        // 終わりだけを設定した場合
        (
            area(None, Some(3)),
            false,
            [1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        ),
        (
            area(None, Some(3)),
            true,
            [1.0, 2.0, 3.0, 1.0, 2.0, 3.0, 1.0, 2.0],
        ),
        (
            area(None, None),
            false,
            [1.0, 2.0, 3.0, 4.0, 0.0, 0.0, 0.0, 0.0],
        ),
    ];
    for (area, looping, expected) in cases {
        let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3, 4]), 3);
        mixer.set_loop_area(id, area).unwrap();
        assert_eq!(mixer.sound(id).unwrap().loop_area(), area);
        mixer.play(id, looping, true);
        assert_mono(&mut mixer, &expected);
    }
}

#[test]
fn 前奏の後を繰り返す() {
    let sound = PcmSound::with_intro(sound(1, RATE, &[1, 2, 3]), sound(1, RATE, &[4, 5])).unwrap();
    let area = sound.loop_area().unwrap();
    let (mut mixer, id) = mixer(sound, 1);
    mixer.set_loop_area(id, area).unwrap();
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0, 2.0, 3.0, 4.0, 5.0, 4.0, 5.0, 4.0]);
}

#[test]
fn 今の周回の終わりで止める() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3, 4]), 2);
    mixer.play(id, true, true);
    assert_mono(&mut mixer, &[1.0, 2.0, 3.0, 4.0, 1.0]);
    mixer.stop(id, true);
    assert!(mixer.is_audible(id, 0));
    assert_mono(&mut mixer, &[2.0, 3.0, 4.0, 0.0]);

    mixer.set_loop_area(id, (1..3).into()).unwrap();
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0, 2.0, 3.0, 2.0]);
    mixer.stop(id, true);
    assert_mono(&mut mixer, &[3.0, 0.0]);
    // 終わりから続けると、先頭に戻る。次の再生には、止める指定を引き継がない。
    mixer.play(id, false, false);
    assert_mono(&mut mixer, &[1.0, 2.0, 3.0, 2.0, 3.0, 2.0]);
}

#[test]
fn ループ範囲を設定した音は重ねない() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 10, 100, 1000]), 3);
    mixer.play(id, true, true);
    assert_mono(&mut mixer, &[1.0]);
    mixer.play(id, true, true);
    assert_mono(&mut mixer, &[11.0]);
    // 最後に始めた再生だけが、止まらずに続く。
    mixer.set_loop_area(id, (0..2).into()).unwrap();
    assert_mono(&mut mixer, &[10.0, 1.0]);
    mixer.play(id, true, true);
    assert_mono(&mut mixer, &[1.0, 10.0]);
    // 解除すると、また重ねて鳴らせる。
    mixer.set_loop_area(id, LoopArea::default()).unwrap();
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[2.0, 20.0, 200.0]);
}

#[test]
fn 合わないループ範囲を拒否する() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3, 4]), 1);
    mixer.set_loop_area(id, (1..4).into()).unwrap();
    assert_eq!(
        mixer.set_loop_area(id, (1..5).into()),
        Err(SoundDataError::PositionOutOfRange {
            position: 5,
            total: 4
        })
    );
    // 失敗したときは、元の範囲のまま。
    assert_eq!(mixer.sound(id).unwrap().loop_area(), (1..4).into());
}

#[test]
fn 再生位置を変える() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3, 4]), 3);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0]);
    mixer.set_position(id, 3).unwrap();
    assert_eq!(mixer.position(id, SoundCurrentTimeType::Soft, 0), 3);
    assert_mono(&mut mixer, &[4.0, 0.0]);
    // 止まっている音では、次の「続きから」の位置になる。
    mixer.set_position(id, 1).unwrap();
    assert_mono(&mut mixer, &[0.0]);
    mixer.play(id, false, false);
    assert_mono(&mut mixer, &[2.0]);
    for position in [4, u64::MAX] {
        assert_eq!(
            mixer.set_position(id, position),
            Err(SoundDataError::PositionOutOfRange { position, total: 4 })
        );
    }
}

#[test]
fn 範囲の終わり以降の位置からはすぐに戻る() {
    for position in [5, 6, 7] {
        let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3, 4, 5, 6, 7, 8]), 1);
        mixer.set_loop_area(id, (2..5).into()).unwrap();
        mixer.set_position(id, position).unwrap();
        mixer.play(id, false, false);
        assert_mono(&mut mixer, &[3.0, 4.0, 5.0, 3.0]);
        // 再生中に位置を変えたとき
        mixer.set_position(id, position).unwrap();
        assert_mono(&mut mixer, &[3.0, 4.0]);
        assert_eq!(mixer.position(id, SoundCurrentTimeType::Soft, 0), 4);
        assert_eq!(mixer.position(id, SoundCurrentTimeType::LowLevel, 5), 3);
    }
}

#[test]
fn 再生中に範囲の終わりを手前に変えるとすぐに戻る() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3, 4, 5, 6, 7, 8]), 1);
    mixer.play(id, true, true);
    assert_mono(&mut mixer, &[1.0, 2.0, 3.0, 4.0, 5.0]);
    mixer.set_loop_area(id, (0..3).into()).unwrap();
    assert_mono(&mut mixer, &[1.0, 2.0, 3.0, 1.0]);
}

#[test]
fn 機器が再生し終えた位置を求める() {
    let kind = SoundCurrentTimeType::LowLevel;
    let (mut mixer, id) = mixer(sound(1, 500, &[0; 10]), 1);
    render(&mut mixer, 10);
    mixer.play(id, true, true);
    render(&mut mixer, 10);
    // 再生を始めた音が、まだ機器に届いていない間は、始めの位置とする。
    assert_eq!(mixer.position(id, kind, 0), 0);
    assert_eq!(mixer.position(id, kind, 10), 0);
    assert_eq!(mixer.position(id, kind, 11), 0);
    assert_eq!(mixer.position(id, kind, 12), 1);
    assert_eq!(mixer.position(id, kind, 19), 4);
    assert_eq!(mixer.position(id, SoundCurrentTimeType::Soft, 12), 5);
    // 速さを変えても、変える前に混ぜた分は前の速さで数える。
    mixer.sound_mut(id).unwrap().set_frequency(2000);
    render(&mut mixer, 10);
    assert_eq!(mixer.position(id, kind, 18), 4);
    assert_eq!(mixer.position(id, kind, 22), 9);
    // 折り返した後
    assert_eq!(mixer.position(id, kind, 23), 1);
}

#[test]
fn 位置を変えた後と終わった後の位置を求める() {
    let kind = SoundCurrentTimeType::LowLevel;
    let (mut mixer, id) = mixer(sound(1, RATE, &[0; 20]), 1);
    mixer.play(id, false, true);
    render(&mut mixer, 10);
    mixer.set_position(id, 15).unwrap();
    assert_eq!(mixer.position(id, kind, 5), 15);
    render(&mut mixer, 10);
    assert_eq!(mixer.position(id, kind, 12), 17);
    assert_eq!(mixer.position(id, kind, 15), 20);
    assert_eq!(mixer.position(id, kind, 100), 20);
    // 混ぜ終えた音も、機器が再生し終えるまでは鳴っている。
    assert!(mixer.is_audible(id, 14));
    assert!(!mixer.is_audible(id, 15));
}

#[test]
fn 止めた後は位置を進めない() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[0; 100]), 1);
    mixer.play(id, false, true);
    render(&mut mixer, 10);
    mixer.stop(id, false);
    render(&mut mixer, 10);
    for kind in [SoundCurrentTimeType::LowLevel, SoundCurrentTimeType::Soft] {
        assert_eq!(mixer.position(id, kind, 20), 10);
    }
}

#[test]
fn 長く再生しても位置の記録が増え続けない() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[0; 10]), 1);
    mixer.play(id, true, true);
    for _ in 0..1000 {
        render(&mut mixer, 1);
    }
    let position = |played| mixer.position(id, SoundCurrentTimeType::LowLevel, played);
    // 995番目の出力の位置
    assert_eq!(position(995), 995 % 10);
    // 古い記録は残っていないため、残っている最も古い位置を返す。1000 - 64 = 936
    assert_eq!(position(1), 936 % 10);
}

#[test]
fn 一時停止中は位置を進めない() {
    let kind = SoundCurrentTimeType::LowLevel;
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3]), 1);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0]);
    mixer.set_paused(true);
    assert_mono(&mut mixer, &[0.0; 10]);
    assert!(mixer.is_audible(id, 11));
    assert_eq!(mixer.position(id, kind, 11), 1);
    mixer.set_paused(false);
    assert_mono(&mut mixer, &[2.0, 3.0, 0.0]);
    assert_eq!(mixer.position(id, kind, 12), 2);
}

#[test]
fn 音を破棄する() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3]), 1);
    mixer.play(id, false, true);
    assert!(mixer.release(id).is_some());
    assert!(mixer.release(id).is_none());
    assert!(mixer.sound(id).is_none());
    assert_mono(&mut mixer, &[0.0]);
    // 登録していない音を操作しても、何も起きない。
    mixer.play(id, false, true);
    mixer.stop(id, false);
    assert_eq!(mixer.set_position(id, 0), Ok(()));
    assert_eq!(mixer.set_loop_area(id, LoopArea::default()), Ok(()));
    assert_eq!(mixer.position(id, SoundCurrentTimeType::Soft, 0), 0);
    assert!(!mixer.is_audible(id, 0));
}

#[test]
fn 鳴り終わってから破棄する() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3]), 2);
    mixer.sound_mut(id).unwrap().set_delete_on_finish(true);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0]);
    assert!(mixer.release(id).is_none());
    assert_eq!(mixer.sound_count(), 1);
    assert_mono(&mut mixer, &[2.0, 3.0, 0.0]);
    assert_eq!(mixer.sound_count(), 0);

    // 鳴っていなければ、すぐに破棄する。
    let id = mixer.add(sound(1, RATE, &[1]), []);
    mixer.sound_mut(id).unwrap().set_delete_on_finish(true);
    assert!(mixer.release(id).is_some());
}

#[test]
fn すべての音を止める() {
    let (mut mixer, first) = mixer(sound(1, RATE, &[1; 9]), 1);
    let second = mixer.add(sound(1, RATE, &[2; 9]), []);
    mixer.sound_mut(second).unwrap().set_delete_on_finish(true);
    mixer.play(first, true, true);
    mixer.play(second, true, true);
    mixer.release(second);
    assert_mono(&mut mixer, &[3.0]);
    mixer.stop_all();
    assert_mono(&mut mixer, &[0.0]);
    assert_eq!(mixer.sound_count(), 1);
}

#[test]
fn 長さが0の音はすぐに終わる() {
    for looping in [false, true] {
        let (mut mixer, id) = mixer(sound(1, RATE, &[]), 1);
        mixer.play(id, looping, true);
        assert_mono(&mut mixer, &[0.0, 0.0]);
        assert!(!mixer.is_audible(id, 0));
    }
}

#[test]
fn 時間とサンプル数を音の周波数で変換する() {
    let (mixer, id) = mixer(sound(2, 44100, &[0; 88200]), 1);
    let sound = mixer.sound(id).unwrap();
    assert_eq!((sound.samples_per_sec(), sound.channels()), (44100, 2));
    assert_eq!(sound.total_samples(), 44100);
    assert_eq!(sound.time_to_samples(500), 22050);
    assert_eq!(sound.samples_to_time(44100), 1000);
}

#[test]
fn 重ねた再生のすべてに設定を適用する() {
    let start = || {
        let (mut mixer, id) = mixer(sound(1, RATE, &[1000; 20]), 2);
        mixer.play(id, true, true);
        mixer.play(id, true, true);
        (mixer, id)
    };
    let (mut mixer, id) = start();
    let sound_mut = mixer.sound_mut(id).unwrap();
    sound_mut.set_volume(None, -2000).unwrap();
    assert_mono(&mut mixer, &[200.0]);

    let (mut mixer, id) = start();
    mixer.sound_mut(id).unwrap().set_pan(-10000);
    assert_eq!(render(&mut mixer, 1), [[2000.0, 0.0]]);

    let (mut mixer, id) = self::mixer(sound(1, RATE, &[0, 1, 2, 3, 4, 5]), 2);
    mixer.play(id, false, true);
    mixer.play(id, false, true);
    mixer.sound_mut(id).unwrap().set_frequency(2 * RATE);
    assert_mono(&mut mixer, &[0.0, 4.0, 8.0, 0.0]);
}

#[test]
fn 重ねた再生をどれも周回の終わりで止める() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3]), 2);
    mixer.play(id, true, true);
    assert_mono(&mut mixer, &[1.0]);
    mixer.play(id, true, true);
    mixer.stop(id, true);
    assert_mono(&mut mixer, &[3.0, 5.0, 3.0, 0.0]);
}

#[test]
fn 前の再生だけが続いていても鳴っている() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2]), 2);
    mixer.play(id, true, true);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[2.0, 4.0, 1.0]);
    assert!(mixer.is_audible(id, 3));
}

#[test]
fn 設定したパンを次の再生に引き継ぐ() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1000; 4]), 3);
    mixer.sound_mut(id).unwrap().set_pan(-10000);
    mixer.play(id, false, true);
    assert_eq!(mixer.sound(id).unwrap().pan(), -10000);
    assert_eq!(render(&mut mixer, 1), [[1000.0, 0.0]]);
}

#[test]
fn 音の配置に従って混ぜる() {
    // 3つ目のチャンネルは、既定の配置では低音用、このマスクでは中央になる。
    let format = SoundFormat {
        channel_mask: 0x7,
        ..SoundFormat::new(RATE, 3, SampleFormat::I16)
    };
    let bytes = [0_i16, 0, 1000].iter().flat_map(|v| v.to_le_bytes());
    let sound = PcmSound::new(format, bytes.collect()).unwrap();
    let (mut mixer, id) = mixer(sound, 1);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[707.1068]);
}

#[test]
fn 範囲の終わり以降の位置からは戻る位置がなければすぐに終わる() {
    for position in [2, 3] {
        let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3, 4]), 1);
        let area = LoopArea {
            start: None,
            end: Some(2),
        };
        mixer.set_loop_area(id, area).unwrap();
        mixer.set_position(id, position).unwrap();
        mixer.play(id, false, false);
        assert_mono(&mut mixer, &[0.0]);
        assert!(!mixer.is_audible(id, 0));
        assert_eq!(mixer.position(id, SoundCurrentTimeType::Soft, 0), 2);
        // 終わった後の続きは、先頭とする。
        mixer.play(id, false, false);
        assert_mono(&mut mixer, &[1.0, 2.0, 0.0]);
    }
}

#[test]
fn 終わった後に止めても続きは先頭とする() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2]), 1);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0, 2.0, 0.0]);
    // 機器が再生し終える前に止めると、鳴っていないとみなす。
    assert!(mixer.is_audible(id, 1));
    mixer.stop(id, false);
    assert!(!mixer.is_audible(id, 0));
    assert_eq!(mixer.position(id, SoundCurrentTimeType::LowLevel, 1), 2);
    mixer.play(id, false, false);
    assert_mono(&mut mixer, &[1.0, 2.0, 0.0]);
}

#[test]
fn 続きから始めなかったときは最後の再生を変えない() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 10, 100, 1000]), 2);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0]);
    mixer.play(id, false, true);
    mixer.play(id, false, false);
    assert_eq!(mixer.position(id, SoundCurrentTimeType::Soft, 0), 0);
    mixer.set_position(id, 3).unwrap();
    assert_mono(&mut mixer, &[1010.0, 100.0, 1000.0, 0.0]);
}

#[test]
fn 繰り返した後に繰り返さずに再生する() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2]), 1);
    mixer.play(id, true, true);
    assert_mono(&mut mixer, &[1.0, 2.0, 1.0]);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0, 2.0, 0.0]);
}

#[test]
fn 端数の途中から再生し終えた位置を求める() {
    let (mut mixer, id) = mixer(sound(1, RATE / 2, &[0; 10]), 1);
    mixer.play(id, false, true);
    render(&mut mixer, 3);
    render(&mut mixer, 3);
    // 4フレーム目までで、ちょうど2サンプル進む。
    let kind = SoundCurrentTimeType::LowLevel;
    assert_eq!(mixer.position(id, kind, 3), 1);
    assert_eq!(mixer.position(id, kind, 4), 2);
}

#[test]
fn 混ぜ終えた後に位置を変えると鳴っていないとみなす() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2]), 1);
    mixer.play(id, false, true);
    render(&mut mixer, 3);
    assert!(mixer.is_audible(id, 0));
    mixer.set_position(id, 1).unwrap();
    assert!(!mixer.is_audible(id, 0));
    mixer.play(id, false, false);
    assert_mono(&mut mixer, &[2.0, 0.0]);
}

#[test]
fn 出力の周波数の0は1とみなす() {
    let mut mixer = Mixer::new(0);
    let id = mixer.add(sound(1, 1, &[1, 2]), []);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0, 2.0, 0.0]);
}

#[test]
fn 八つのチャンネルを混ぜる() {
    // 8つ目は右の横で、1/√2倍して右に足す。
    let (mut mixer, id) = mixer(sound(8, RATE, &[0, 0, 0, 0, 0, 0, 0, 1000]), 1);
    mixer.play(id, false, true);
    let [left, right] = render(&mut mixer, 1)[0];
    assert_eq!(left, 0.0);
    assert!((right - 707.1068).abs() < 1e-2, "{right}");
}

#[test]
fn 長さの違う供給元を重ねても範囲の外を読まない() {
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add(Ramp(10), [Ramp(2)]);
    mixer.set_position(id, 8).unwrap();
    for _ in 0..2 {
        mixer.play(id, true, false);
        render(&mut mixer, 20);
        mixer.stop(id, false);
    }
}

#[test]
fn 位置を変えると端数を捨てる() {
    let (mut mixer, id) = mixer(sound(1, RATE / 2, &[0, 10, 20, 30]), 1);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[0.0]);
    mixer.set_position(id, 2).unwrap();
    assert_mono(&mut mixer, &[20.0, 25.0, 30.0]);
}

#[test]
fn 大きすぎる標本でも有限の値を出す() {
    let format = SoundFormat::new(RATE, 1, SampleFormat::F32);
    let bytes = [f32::MAX, f32::MIN, 0.5]
        .iter()
        .flat_map(|v| v.to_le_bytes());
    let sound = PcmSound::new(format, bytes.collect()).unwrap();
    let (mut mixer, id) = mixer(sound, 1);
    let sound_mut = mixer.sound_mut(id).unwrap();
    sound_mut.set_volume(None, 2000).unwrap();
    mixer.play(id, false, true);
    let output = render(&mut mixer, 3);
    assert_eq!(output[..2], [[0.0; 2]; 2]);
    assert!((output[2][0] - 5.0 * 32768.0).abs() < 1.0);
}

#[test]
fn すべてのチャンネルの音量を変える() {
    let (mut mixer, id) = mixer(sound(2, RATE, &[1000; 20]), 1);
    let sound = mixer.sound_mut(id).unwrap();
    sound.set_volume(None, -2000).unwrap();
    assert_eq!(
        [0, 1].map(|channel| sound.volume(channel).unwrap()),
        [-2000; 2]
    );
    sound.set_next_volume(None, -4000).unwrap();
    mixer.play(id, false, true);
    let sound = mixer.sound(id).unwrap();
    assert_eq!(
        [0, 1].map(|channel| sound.volume(channel).unwrap()),
        [-4000; 2]
    );
}

#[test]
fn 前の再生が続く間は破棄しない() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2]), 2);
    mixer.sound_mut(id).unwrap().set_delete_on_finish(true);
    mixer.play(id, true, true);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[2.0, 4.0]);
    assert!(mixer.release(id).is_none());
    assert_mono(&mut mixer, &[1.0]);
}

#[test]
fn 最後に始めた再生の位置だけを変える() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 10, 100, 1000]), 2);
    mixer.play(id, false, true);
    mixer.play(id, false, true);
    mixer.set_position(id, 2).unwrap();
    assert_mono(&mut mixer, &[101.0, 1010.0, 100.0]);
}

#[test]
fn 範囲の片側だけを設定した音も重ねない() {
    for (start, end, expected) in [
        (Some(1), None, [1.0, 2.0, 3.0, 2.0]),
        (None, Some(2), [1.0, 2.0, 0.0, 0.0]),
    ] {
        let (mut mixer, id) = mixer(sound(1, RATE, &[1, 2, 3]), 3);
        mixer.set_loop_area(id, LoopArea { start, end }).unwrap();
        mixer.play(id, false, true);
        mixer.play(id, false, true);
        assert_mono(&mut mixer, &expected);
    }
}

#[test]
fn 破棄した後に登録しても別の音を保つ() {
    let (mut mixer, first) = mixer(sound(1, RATE, &[1; 4]), 1);
    let second = mixer.add(sound(1, RATE, &[2; 4]), []);
    mixer.release(first);
    mixer.add(sound(1, RATE, &[4; 4]), []);
    mixer.add(sound(1, RATE, &[8; 4]), []);
    assert_eq!(mixer.sound_count(), 3);
    mixer.play(second, false, true);
    assert_mono(&mut mixer, &[2.0]);
}

#[test]
fn 多くのチャンネルの標本を足し合わせる() {
    // 前の左右に、後ろの左右を1/√2倍して足す。
    let (mut mixer, id) = mixer(sound(4, RATE, &[1000, 2000, 100, 200]), 1);
    mixer.play(id, false, true);
    let [left, right] = render(&mut mixer, 1)[0];
    assert!((left - 1070.7107).abs() < 1e-2, "{left}");
    assert!((right - 2141.4214).abs() < 1e-2, "{right}");
}

#[test]
fn 止めた音のほかは鳴り続ける() {
    let (mut mixer, first) = mixer(sound(1, RATE, &[1; 4]), 1);
    let second = mixer.add(sound(1, RATE, &[2; 4]), []);
    mixer.play(first, true, true);
    mixer.play(second, true, true);
    assert_mono(&mut mixer, &[3.0]);
    mixer.stop(first, false);
    assert_mono(&mut mixer, &[2.0]);
}

#[test]
fn 範囲を設定しなければ重ねた再生を止めない() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1; 4]), 2);
    mixer.play(id, true, true);
    mixer.play(id, true, true);
    mixer.set_loop_area(id, LoopArea::default()).unwrap();
    assert_mono(&mut mixer, &[2.0]);
    let area = LoopArea {
        start: Some(0),
        end: None,
    };
    mixer.set_loop_area(id, area).unwrap();
    assert_mono(&mut mixer, &[1.0]);
}

/// 求められた範囲が音の長さに収まることを確かめる供給元。左は位置、右はその符号を反転した値。
struct Ramp(u64);

impl SampleSource for Ramp {
    fn format(&self) -> SoundFormat {
        SoundFormat::new(RATE, 2, SampleFormat::F32)
    }

    fn total_samples(&self) -> u64 {
        self.0
    }

    fn read(&mut self, position: u64, samples: &mut [f32]) {
        let (frames, rest) = samples.as_chunks_mut::<2>();
        assert!(!frames.is_empty() && rest.is_empty());
        assert!(position + frames.len() as u64 <= self.0, "{position}");
        for (position, frame) in (position..).zip(frames) {
            let value = position as f32 / 32768.0;
            *frame = [value, -value];
        }
    }
}

#[test]
fn 長い音を音の長さの範囲だけ読んで混ぜる() {
    for total in [1, 255, 256, 257, 1000] {
        let mut mixer = Mixer::new(RATE);
        let id = mixer.add(Ramp(total), []);
        mixer.play(id, true, true);
        let expected: Vec<_> = (0..total)
            .chain(0..total)
            .map(|position| [position as f32, -(position as f32)])
            .collect();
        assert_eq!(render(&mut mixer, expected.len()), expected, "{total}");
    }
}

#[test]
fn 続きからの再生を空いた分に重ねる() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1, 10, 100, 1000]), 2);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0]);
    mixer.play(id, false, false);
    assert_mono(&mut mixer, &[20.0, 200.0]);
}

#[test]
fn 範囲が手前に変わって戻るときに端数を捨てる() {
    let (mut mixer, id) = mixer(sound(1, RATE / 2, &[0, 10, 20, 30]), 1);
    mixer.play(id, true, true);
    render(&mut mixer, 5);
    mixer.set_loop_area(id, (0..2).into()).unwrap();
    assert_mono(&mut mixer, &[0.0, 5.0, 10.0]);
}

/// 伝えられた予定を残す、長さが100の無音。
struct Planned(Arc<Mutex<Vec<PlayPlan>>>);

impl SampleSource for Planned {
    fn format(&self) -> SoundFormat {
        SoundFormat::new(RATE, 1, SampleFormat::I16)
    }

    fn total_samples(&self) -> u64 {
        100
    }

    fn read(&mut self, _position: u64, samples: &mut [f32]) {
        samples.fill(0.0);
    }

    fn plan(&mut self, plan: &PlayPlan) {
        self.0.lock().unwrap().push(plan.clone());
    }
}

#[test]
fn 変更する前に求めた予定のとおりに再生する() {
    const PLAY: PlanChange = PlanChange::Play {
        looping: false,
        top_position: true,
    };
    const LOOP: PlanChange = PlanChange::Play {
        looping: true,
        top_position: true,
    };
    const RESUME: PlanChange = PlanChange::Play {
        looping: true,
        top_position: false,
    };
    let area = |start, end| PlanChange::LoopArea(LoopArea { start, end });
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add(Planned(Arc::clone(&log)), []);
    // 変更、その後に混ぜる長さ、予定の範囲(150サンプル先まで)。
    for (change, count, expected) in [
        (PLAY, 30, Some(vec![(0, 100)])),
        (LOOP, 30, Some(vec![(0, 100), (0, 50)])),
        // 続きからの再生は、鳴っていれば何もしない。
        (RESUME, 0, None),
        (area(Some(20), Some(60)), 15, Some(vec![(30, 60), (20, 60)])),
        (PlanChange::StopAtLoopEnd, 1, Some(vec![(45, 60)])),
        (PlanChange::Position(10), 0, Some(vec![(10, 60)])),
        // 再生し直すと、周回の終わりで止める指定はなくなる。
        (LOOP, 90, Some(vec![(0, 60), (20, 60)])),
        // 90サンプル進むと、60で1回戻って、50にいる。
        (area(None, Some(70)), 40, Some(vec![(50, 70), (0, 70)])),
        (area(None, None), 0, Some(vec![(20, 100), (0, 70)])),
        (PLAY, 100, Some(vec![(0, 100)])),
        // 終わった後は、周回の終わりで止めても何も起きず、続きは先頭からになる。
        (PlanChange::StopAtLoopEnd, 0, None),
        (RESUME, 7, Some(vec![(0, 100), (0, 50)])),
    ] {
        let plan = mixer.plan(id, change).unwrap();
        let ranges = plan.as_ref().map(|plan| {
            let ranges = plan.ranges(150);
            ranges
                .into_iter()
                .map(|range| (range.start, range.end))
                .collect()
        });
        assert_eq!(ranges, expected, "{change:?}");
        log.lock().unwrap().clear();
        match change {
            PlanChange::Play {
                looping,
                top_position,
            } => mixer.play(id, looping, top_position),
            PlanChange::StopAtLoopEnd => mixer.stop(id, true),
            PlanChange::Position(position) => mixer.set_position(id, position).unwrap(),
            PlanChange::LoopArea(area) => mixer.set_loop_area(id, area).unwrap(),
        }
        if plan.is_some() {
            assert_eq!(log.lock().unwrap().last(), plan.as_ref(), "{change:?}");
        }
        log.lock().unwrap().clear();
        render(&mut mixer, count);
        // 混ぜた後の位置も伝える。終わった後は、続きからの再生が始まる先頭になる。
        if let Some(plan) = log.lock().unwrap().last() {
            let position = mixer.position(id, SoundCurrentTimeType::Soft, 0);
            assert_eq!(plan.position, position % 100);
        }
    }
    // 止めた後は、続きからの予定になる。
    mixer.stop(id, false);
    let plan = log.lock().unwrap().last().unwrap().clone();
    assert_eq!(plan.position, 7);
    assert_eq!(mixer.plan(id, RESUME), Ok(Some(plan)));

    // 次の再生だけに使う周波数も、予定に含める。
    mixer.sound_mut(id).unwrap().set_frequency(3);
    mixer.sound_mut(id).unwrap().set_next_frequency(5);
    let frequency = |mixer: &Mixer, change| mixer.plan(id, change).unwrap().unwrap().frequency;
    assert_eq!(frequency(&mixer, PLAY), 5);
    assert_eq!(frequency(&mixer, PlanChange::Position(0)), 3);
    mixer.play(id, false, true);
    assert_eq!(log.lock().unwrap().last().unwrap().frequency, 5);
    assert_eq!(frequency(&mixer, PLAY), 3);
}

#[test]
fn 失敗する変更は予定でも同じエラーになる() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1; 10]), 1);
    for area in [
        LoopArea::from(5..5),
        LoopArea::from(5..11),
        LoopArea::from(10..11),
    ] {
        let error = mixer.plan(id, PlanChange::LoopArea(area)).unwrap_err();
        assert_eq!(mixer.set_loop_area(id, area), Err(error));
    }
    let error = mixer.plan(id, PlanChange::Position(10)).unwrap_err();
    assert_eq!(mixer.set_position(id, 10), Err(error));
    mixer.plan(id, PlanChange::Position(9)).unwrap().unwrap();
    // 重ねて鳴らせる音は、次に使う分が空いていれば、続きから始める。
    let resume = PlanChange::Play {
        looping: false,
        top_position: false,
    };
    let (mut mixer, id) = self::mixer(sound(1, RATE, &[1; 10]), 2);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0; 4]);
    assert_eq!(mixer.plan(id, resume).unwrap().unwrap().position, 4);
    mixer.play(id, false, false);
    assert_eq!(mixer.plan(id, resume), Ok(None));
    mixer.release(id).unwrap();
    assert_eq!(mixer.plan(id, resume), Ok(None));
}

#[test]
fn 鳴り終わって取り除いた音を1回だけ返す() {
    let (mut mixer, id) = mixer(sound(1, RATE, &[1; 10]), 1);
    let other = mixer.add(sound(1, RATE, &[1; 30]), []);
    for id in [id, other] {
        mixer.sound_mut(id).unwrap().set_delete_on_finish(true);
        mixer.play(id, false, true);
        assert!(mixer.release(id).is_none());
    }
    render(&mut mixer, 9);
    assert!(mixer.take_finished().is_empty());
    render(&mut mixer, 1);
    let finished = mixer.take_finished();
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].total_samples(), 10);
    assert!(mixer.take_finished().is_empty());
    mixer.stop_all();
    assert_eq!(mixer.take_finished()[0].total_samples(), 30);
}

/// すべての標本が、`Arc`の値になる音。
struct Changing(Arc<AtomicU32>);

impl SampleSource for Changing {
    fn format(&self) -> SoundFormat {
        SoundFormat::new(RATE, 1, SampleFormat::I16)
    }

    fn total_samples(&self) -> u64 {
        1000
    }

    fn read(&mut self, _position: u64, samples: &mut [f32]) {
        samples.fill(self.0.load(Ordering::Relaxed) as f32 / 32768.0);
    }
}

#[test]
fn 順路が変わったら標本を読み直す() {
    let value = Arc::new(AtomicU32::new(1));
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add(Changing(Arc::clone(&value)), []);
    mixer.play(id, false, true);
    assert_mono(&mut mixer, &[1.0]);
    value.store(2, Ordering::Relaxed);
    // 256サンプルずつ読むので、変わらなければ、読んだものを使う。
    assert_mono(&mut mixer, &[1.0]);
    mixer.set_loop_area(id, (0..900).into()).unwrap();
    assert_mono(&mut mixer, &[2.0]);
    value.store(3, Ordering::Relaxed);
    assert_mono(&mut mixer, &[2.0]);
    mixer.stop(id, true);
    assert_mono(&mut mixer, &[3.0]);
    value.store(4, Ordering::Relaxed);
    mixer.set_position(id, 4).unwrap();
    assert_mono(&mut mixer, &[4.0]);
}
