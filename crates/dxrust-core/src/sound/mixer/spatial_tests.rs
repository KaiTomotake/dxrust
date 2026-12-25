//! 3D音響、残響、ビープ音の試験。

use super::*;
use crate::{PcmSound, ReverbPreset, SampleFormat};

/// 試験を速くするため、実際の出力より低くする。
const RATE: u32 = 8000;

fn format(channels: u16) -> SoundFormat {
    SoundFormat::new(RATE, channels, SampleFormat::F32)
}

fn sound(format: SoundFormat, values: &[f32]) -> PcmSound {
    let bytes = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    PcmSound::new(format, bytes).unwrap()
}

/// 3D音響の音を1つ登録し、繰り返して再生しているミキサーを作る。
fn playing(values: &[f32], voices: usize) -> (Mixer, SoundId) {
    let mut mixer = Mixer::new(RATE);
    let sound = sound(format(1), values);
    let id = mixer.add_3d(sound.clone(), vec![sound; voices - 1]);
    mixer.play(id, true, true);
    (mixer, id)
}

fn render(mixer: &mut Mixer, count: usize) -> Vec<[f32; 2]> {
    let mut output = vec![[7.0; 2]; count];
    mixer.render(&mut output);
    output
}

/// 設定が行き渡った後の、最後のフレームを返す。
fn settle(mixer: &mut Mixer) -> [f32; 2] {
    render(mixer, 100);
    render(mixer, 100)[99]
}

const fn v(x: f64, y: f64, z: f64) -> VectorD {
    VectorD::new(x, y, z)
}

#[track_caller]
fn assert_frame(actual: [f32; 2], expected: [f32; 2]) {
    for side in 0..2 {
        assert!(
            (actual[side] - expected[side]).abs() < 1e-4,
            "{actual:?} != {expected:?}"
        );
    }
}

fn sound_mut(mixer: &mut Mixer, id: SoundId) -> &mut MixerSound {
    mixer.sound_mut(id).unwrap()
}

/// 残響を設定する。
fn set_reverb(mixer: &mut Mixer, id: SoundId, param: impl Into<SoundReverbParam>) {
    let sound = sound_mut(mixer, id);
    sound
        .set_reverb(param.into(), Some(ReverbBuffer::new(RATE)))
        .unwrap();
}

/// 残響に送った音がそのまま出る設定。
fn dry() -> SoundReverbParam {
    SoundReverbParam {
        wet_dry_mix: 0.0,
        ..SoundReverbParam::default()
    }
}

#[test]
fn 原点の音は最初の標本から左右に半分ずつ出る() {
    let (mut mixer, id) = playing(&[0.5, -1.0, 0.25], 1);
    assert!(mixer.sound(id).unwrap().is_3d());
    let output = render(&mut mixer, 4);
    for (frame, value) in output.iter().zip([0.25, -0.5, 0.125, 0.25]) {
        assert_frame(*frame, [value; 2]);
    }
}

#[test]
fn 音源とリスナーの位置に合わせて鳴らす() {
    let (mut mixer, id) = playing(&[1.0], 1);
    sound_mut(&mut mixer, id)
        .set_3d_position(v(7.0, 0.0, 7.0))
        .unwrap();
    // 右に45度の音の、左右の差。
    let side = std::f32::consts::FRAC_PI_8.tan();
    let share = [(1.0 - side) / 2.0, (1.0 + side) / 2.0];
    let total = 1.0 - 0.5_f32.sqrt();
    assert_frame(settle(&mut mixer), share.map(|share| total * share));
    sound_mut(&mut mixer, id).set_3d_radius(28.0).unwrap();
    let total = 1.0 - 0.125_f32.sqrt();
    assert_frame(settle(&mut mixer), share.map(|share| total * share));
    mixer
        .listener_mut()
        .set_position(v(14.0, 0.0, 7.0), v(14.0, 0.0, 8.0), v(0.0, 1.0, 0.0))
        .unwrap();
    mixer.listener_mut().set_cone_volume(1.0, 1.0).unwrap();
    assert_frame(settle(&mut mixer), [0.75, 0.0]);
}

#[test]
fn すべてのチャンネルを足し合わせる() {
    let mut mixer = Mixer::new(RATE);
    // 低音専用のチャンネル(0x8)も、ほかと同じく足す。
    let format = SoundFormat {
        channel_mask: 0xB,
        ..format(3)
    };
    let id = mixer.add_3d(sound(format, &[0.1, 0.2, 0.4]), []);
    mixer.play(id, true, true);
    assert_frame(settle(&mut mixer), [0.35; 2]);
    // -2000は10分の1の大きさ。
    sound_mut(&mut mixer, id)
        .set_volume(Some(2), -2000)
        .unwrap();
    assert_frame(settle(&mut mixer), [0.17; 2]);
    sound_mut(&mut mixer, id).set_volume(None, -2000).unwrap();
    assert_frame(settle(&mut mixer), [0.035; 2]);
}

#[test]
fn パンを左右の振り分けに重ねる() {
    let (mut mixer, id) = playing(&[1.0], 1);
    sound_mut(&mut mixer, id)
        .set_3d_position(v(0.0, 0.0, 7.0))
        .unwrap();
    for (pan, expected) in [
        (2000, [0.025, 0.25]),
        (-2000, [0.25, 0.025]),
        (10000, [0.0, 0.25]),
        (0, [0.25, 0.25]),
    ] {
        sound_mut(&mut mixer, id).set_pan(pan);
        assert_frame(settle(&mut mixer), expected);
    }
}

#[test]
fn 位置の変更を1回の範囲の中で滑らかに適用する() {
    let (mut mixer, id) = playing(&[1.0], 1);
    render(&mut mixer, 100);
    sound_mut(&mut mixer, id)
        .set_3d_position(v(0.0, 0.0, 7.0))
        .unwrap();
    let output = render(&mut mixer, 200);
    for (index, frame) in output.iter().enumerate() {
        let ratio = (index + 1) as f32 / 200.0;
        // 低域通過フィルターの遅れの分だけ、直線からずれる。
        assert!((frame[0] - (0.5 - 0.25 * ratio)).abs() < 3e-3);
    }
    assert_frame(output[199], [0.25; 2]);

    // 再生を始め直すと、最初から新しい位置で鳴る。
    sound_mut(&mut mixer, id)
        .set_3d_position(v(0.0, 0.0, 0.0))
        .unwrap();
    mixer.play(id, true, true);
    assert_frame(render(&mut mixer, 1)[0], [0.5; 2]);
}

#[test]
fn 残響とこもり方も滑らかに変える() {
    // 一定の音は残響に送る大きさ、細かく揺れる音はフィルターの係数の変化を表す。
    for values in [[1.0, 1.0], [1.0, -1.0]] {
        let (mut mixer, id) = playing(&values, 1);
        set_reverb(&mut mixer, id, dry());
        settle(&mut mixer);
        let mut output = render(&mut mixer, 2);
        for position in [v(0.0, 0.0, 10.5), v(0.0, 0.0, -7.0), v(0.0, 0.0, 0.0)] {
            sound_mut(&mut mixer, id).set_3d_position(position).unwrap();
            output.extend(render(&mut mixer, 400));
        }
        let level: Vec<f32> = output
            .iter()
            .zip(values.iter().cycle())
            .map(|(frame, value)| frame[0] * value)
            .collect();
        for (index, pair) in level.windows(2).enumerate() {
            assert!((pair[1] - pair[0]).abs() < 0.01, "{index}: {pair:?}");
        }
    }
}

#[test]
fn 再生を始め直すと前の音が残らない() {
    let start = |mixer: &mut Mixer, id| {
        let position = v(0.0, 0.0, 7.0);
        sound_mut(mixer, id).set_3d_position(position).unwrap();
        mixer.play(id, true, true);
        render(mixer, 20)
    };
    let values = [1.0, 0.5, 0.25, -1.0, 0.0];
    let (mut mixer, id) = playing(&values, 1);
    set_reverb(&mut mixer, id, dry());
    let first = start(&mut mixer, id);
    render(&mut mixer, 3);
    assert_eq!(start(&mut mixer, id), first);
}

#[test]
fn 極端な位置の音がほかの音を消さない() {
    let (mut mixer, id) = playing(&[1.0], 1);
    let other = mixer.add(sound(format(1), &[0.5]), []);
    mixer.play(other, true, true);
    set_reverb(&mut mixer, id, dry());
    let near = settle(&mut mixer);
    let (far, zero) = (v(f64::MAX, 0.0, 0.0), v(0.0, 0.0, 0.0));
    let front = v(0.0, 0.0, 1.0);
    let up = v(0.0, 1.0, 0.0);
    let listener = mixer.listener_mut();
    listener.set_position(far * -1.0, zero, up).unwrap();
    sound_mut(&mut mixer, id).set_3d_position(far).unwrap();
    assert_frame(settle(&mut mixer), [0.5; 2]);
    let listener = mixer.listener_mut();
    listener.set_position(zero, front, up).unwrap();
    sound_mut(&mut mixer, id).set_3d_position(zero).unwrap();
    assert_frame(settle(&mut mixer), near);

    // ごく狭い円錐の、内側と外側の間。
    let position = v(2e-9, 0.0, 1.0);
    sound_mut(&mut mixer, id).set_3d_position(position).unwrap();
    let before = settle(&mut mixer);
    mixer.listener_mut().set_cone_angle(0.0, 1e-8).unwrap();
    assert!(settle(&mut mixer)[0] > 0.5);
    mixer.listener_mut().set_cone_angle(1.0, 2.0).unwrap();
    assert_frame(settle(&mut mixer), before);
}

#[test]
fn 分けて混ぜても結果が変わらない() {
    let values: Vec<f32> = (0..1000).map(|index| (index % 13) as f32 / 13.0).collect();
    let run = |sizes: &[usize]| {
        let (mut mixer, id) = playing(&values, 1);
        let sound = sound_mut(&mut mixer, id);
        sound.set_3d_position(v(3.0, 1.0, 5.0)).unwrap();
        sound.set_3d_velocity(v(-20.0, 0.0, 0.0)).unwrap();
        set_reverb(&mut mixer, id, ReverbPreset::Room);
        let mut output = Vec::new();
        for &size in sizes.iter().cycle() {
            output.extend(render(&mut mixer, size));
            if output.len() >= 3000 {
                break;
            }
        }
        output.truncate(3000);
        output
    };
    assert_eq!(run(&[3000]), run(&[1, 441, 50]));
}

#[test]
fn 次の再生だけの設定は1回だけ使う() {
    let (mut mixer, id) = playing(&[1.0], 2);
    let sound = sound_mut(&mut mixer, id);
    sound.set_next_3d_position(v(0.0, 0.0, 10.0)).unwrap();
    sound.set_next_3d_radius(40.0).unwrap();
    // 今の再生には影響しない。
    assert_frame(settle(&mut mixer), [0.5; 2]);
    mixer.play(id, true, true);
    assert_frame(settle(&mut mixer), [0.5 + 0.375; 2]);
    mixer.play(id, true, true);
    assert_frame(settle(&mut mixer), [0.375 + 0.5; 2]);
    mixer.play(id, true, true);
    assert_frame(settle(&mut mixer), [1.0; 2]);
}

#[test]
fn 重ねた再生のすべてに設定する() {
    let (mut mixer, id) = playing(&[1.0], 2);
    mixer.play(id, true, true);
    assert_frame(settle(&mut mixer), [1.0; 2]);
    sound_mut(&mut mixer, id)
        .set_3d_position(v(0.0, 0.0, 7.0))
        .unwrap();
    assert_frame(settle(&mut mixer), [0.5; 2]);
    // これから始める再生にも使う。
    mixer.play(id, true, true);
    assert_frame(settle(&mut mixer), [0.5; 2]);
}

/// 100フレームを混ぜる間に進む位置。
fn advance(mixer: &mut Mixer, id: SoundId) -> u64 {
    let position = |mixer: &Mixer| mixer.position(id, SoundCurrentTimeType::Soft, 0);
    let before = position(mixer);
    render(mixer, 100);
    position(mixer) - before
}

#[test]
fn ドップラー効果で速さを変える() {
    let (mut mixer, id) = playing(&[0.0; 5000], 1);
    sound_mut(&mut mixer, id)
        .set_3d_position(v(0.0, 0.0, 5.0))
        .unwrap();
    assert_eq!(advance(&mut mixer, id), 100);
    let sound = sound_mut(&mut mixer, id);
    sound.set_3d_velocity(v(0.0, 0.0, -343.5 / 2.0)).unwrap();
    assert_eq!(advance(&mut mixer, id), 200);
    // 設定した周波数に掛け合わせ、設定した値は変えない。
    sound_mut(&mut mixer, id).set_frequency(RATE / 2);
    assert_eq!(advance(&mut mixer, id), 100);
    assert_eq!(mixer.sound(id).unwrap().frequency(), RATE / 2);
    // リスナーが同じ速さで離れると、元の周波数に戻る。
    let listener = mixer.listener_mut();
    listener.set_velocity(v(0.0, 0.0, -343.5 / 2.0)).unwrap();
    assert_eq!(advance(&mut mixer, id), 50);

    mixer.listener_mut().set_velocity(v(0.0, 0.0, 0.0)).unwrap();
    let sound = sound_mut(&mut mixer, id);
    sound.set_frequency(RATE);
    sound.set_3d_velocity(v(0.0, 0.0, 0.0)).unwrap();
    sound.set_next_3d_velocity(v(0.0, 0.0, 343.5)).unwrap();
    assert_eq!(advance(&mut mixer, id), 100);
    mixer.play(id, true, true);
    assert_eq!(advance(&mut mixer, id), 50);
    mixer.play(id, true, true);
    assert_eq!(advance(&mut mixer, id), 100);
}

#[test]
fn ドップラー効果を位置の推定と先読みの予定に含める() {
    let (mut mixer, id) = playing(&[0.0; 5000], 1);
    let sound = sound_mut(&mut mixer, id);
    sound.set_3d_position(v(0.0, 0.0, 5.0)).unwrap();
    sound.set_3d_velocity(v(0.0, 0.0, -343.5 / 2.0)).unwrap();
    render(&mut mixer, 100);
    assert_eq!(mixer.position(id, SoundCurrentTimeType::LowLevel, 50), 100);

    let frequency = |mixer: &Mixer, change| mixer.plan(id, change).unwrap().unwrap().frequency;
    let play = PlanChange::Play {
        looping: false,
        top_position: true,
    };
    assert_eq!(frequency(&mixer, PlanChange::Position(0)), RATE * 2);
    assert_eq!(frequency(&mixer, play), RATE * 2);
    let sound = sound_mut(&mut mixer, id);
    sound.set_next_frequency(100);
    sound.set_next_3d_velocity(v(0.0, 0.0, 343.5)).unwrap();
    assert_eq!(frequency(&mixer, play), 50);
}

/// 伝えられた周波数を記録する供給元。
struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<u32>>>);

impl SampleSource for Recorder {
    fn format(&self) -> SoundFormat {
        format(1)
    }

    fn total_samples(&self) -> u64 {
        10000
    }

    fn read(&mut self, _position: u64, samples: &mut [f32]) {
        samples.fill(0.0);
    }

    fn plan(&mut self, plan: &PlayPlan) {
        self.0.lock().unwrap().push(plan.frequency);
    }
}

#[test]
fn ドップラー効果を供給元に伝える() {
    let frequencies = std::sync::Arc::default();
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add_3d(Recorder(std::sync::Arc::clone(&frequencies)), []);
    let last = || frequencies.lock().unwrap().pop();
    let sound = sound_mut(&mut mixer, id);
    sound.set_3d_position(v(0.0, 0.0, 5.0)).unwrap();
    // リスナーと音源の両方の速度で、倍率が決まる。
    let listener = mixer.listener_mut();
    listener.set_velocity(v(0.0, 0.0, 343.5)).unwrap();
    let play = PlanChange::Play {
        looping: true,
        top_position: true,
    };
    let plan = mixer.plan(id, play).unwrap().unwrap();
    assert_eq!(plan.frequency, RATE * 2);
    mixer.play(id, true, true);
    assert_eq!(last(), Some(RATE * 2));
    let sound = sound_mut(&mut mixer, id);
    sound.set_3d_velocity(v(0.0, 0.0, 343.5)).unwrap();
    render(&mut mixer, 10);
    assert_eq!(last(), Some(RATE));
    mixer.listener_mut().set_velocity(v(0.0, 0.0, 0.0)).unwrap();
    render(&mut mixer, 10);
    assert_eq!(last(), Some(RATE / 2));
}

#[test]
fn 遅い音も進み続ける() {
    let mut mixer = Mixer::new(1);
    let id = mixer.add_3d(sound(format(1), &[0.0; 1000]), []);
    let sound = sound_mut(&mut mixer, id);
    sound.set_3d_position(v(0.0, 0.0, 5.0)).unwrap();
    sound.set_frequency(1);
    let listener = mixer.listener_mut();
    listener.set_velocity(v(0.0, 0.0, -9999.0)).unwrap();
    mixer.play(id, true, true);
    assert_eq!(advance(&mut mixer, id), 100);
    // 倍率を掛けても、最大の周波数を超えない。
    mixer.listener_mut().set_velocity(v(0.0, 0.0, 0.0)).unwrap();
    let sound = sound_mut(&mut mixer, id);
    sound.set_3d_velocity(v(0.0, 0.0, -9999.0)).unwrap();
    sound.set_frequency(u32::MAX);
    render(&mut mixer, 1);
    let plan = mixer.plan(id, PlanChange::Position(0)).unwrap().unwrap();
    assert_eq!(plan.frequency, u32::MAX);
}

#[test]
fn 通常の音では3d音響の関数を拒む() {
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add(sound(format(1), &[1.0; 9]), []);
    let zero = v(0.0, 0.0, 0.0);
    let sound = sound_mut(&mut mixer, id);
    assert!(!sound.is_3d());
    let error = Error::from(SoundDataError::Not3dSound);
    assert_eq!(sound.set_3d_position(zero).unwrap_err(), error);
    assert_eq!(sound.set_3d_radius(1.0).unwrap_err(), error);
    assert_eq!(sound.set_3d_velocity(zero).unwrap_err(), error);
    assert_eq!(sound.set_next_3d_position(zero).unwrap_err(), error);
    assert_eq!(sound.set_next_3d_radius(1.0).unwrap_err(), error);
    assert_eq!(sound.set_next_3d_velocity(zero).unwrap_err(), error);
    assert_eq!(
        sound.reverb_param().unwrap_err(),
        SoundDataError::Not3dSound
    );
    let cave = ReverbPreset::Cave.into();
    assert!(!sound.needs_reverb_buffer(&cave));
    assert_eq!(sound.set_reverb(cave, None).err(), Some(error));
    // リスナーの位置と速度は、通常の音に影響しない。
    let listener = mixer.listener_mut();
    listener
        .set_position(v(9.0, 0.0, 0.0), zero, v(0.0, 1.0, 0.0))
        .unwrap();
    listener.set_velocity(v(300.0, 0.0, 0.0)).unwrap();
    mixer.play(id, false, true);
    let output = render(&mut mixer, 10);
    assert_eq!(output[..9], [[1.0; 2]; 9]);
    assert_eq!(output[9], [0.0; 2]);
}

#[test]
fn 不正な設定では何も変えない() {
    let (mut mixer, id) = playing(&[1.0], 1);
    let sound = sound_mut(&mut mixer, id);
    for bad in [f64::NAN, f64::INFINITY] {
        let vector = v(0.0, bad, 0.0);
        assert!(sound.set_3d_position(vector).is_err());
        assert!(sound.set_3d_velocity(vector).is_err());
        assert!(sound.set_next_3d_position(vector).is_err());
        assert!(sound.set_next_3d_velocity(vector).is_err());
        assert!(sound.set_3d_radius(bad).is_err());
        assert!(sound.set_next_3d_radius(bad).is_err());
    }
    assert!(sound.set_3d_radius(0.0).is_err());
    assert!(sound.set_next_3d_radius(-1.0).is_err());
    assert_frame(settle(&mut mixer), [0.5; 2]);
    mixer.play(id, true, true);
    assert_frame(settle(&mut mixer), [0.5; 2]);
}

#[test]
fn 計算できない大きさの標本の後も正しく鳴る() {
    // 100デシベル大きくすると、`f32::MAX`は表せなくなり、1e33は表せるまま残る。
    for bad in [f32::NAN, f32::MAX, 1e33] {
        let mut values = vec![0.5; 100];
        values[..3].copy_from_slice(&[bad, -bad, bad]);
        let mut mixer = Mixer::new(RATE);
        let id = mixer.add_3d(self::sound(format(1), &values), []);
        set_reverb(&mut mixer, id, dry());
        let sound = sound_mut(&mut mixer, id);
        sound.set_3d_position(v(0.0, 0.0, 7.0)).unwrap();
        sound.set_volume(None, 10000).unwrap();
        mixer.play(id, false, true);
        let output = render(&mut mixer, 50);
        assert!(output.as_flattened().iter().all(|value| value.is_finite()));
        let expected = 0.5e5 * (0.25 + 5.0 / 6.0 * 0.708);
        for frame in &output[40..] {
            assert!((frame[0] / expected - 1.0).abs() < 1e-3, "{frame:?}");
        }
    }
}

#[test]
fn 残響に送る大きさを距離で変える() {
    let (mut mixer, id) = playing(&[1.0], 1);
    set_reverb(&mut mixer, id, dry());
    for (distance, direct, reverb) in [
        (0.0, 0.5, 0.5),
        (7.0, 0.25, 5.0 / 6.0),
        (10.5, 0.125, 1.0),
        (14.0, 0.0, 0.0),
    ] {
        let position = v(0.0, 0.0, distance);
        sound_mut(&mut mixer, id).set_3d_position(position).unwrap();
        // 残響に送った音は、左右の両方からそのまま鳴る。パンは影響しない。
        assert_frame(settle(&mut mixer), [direct + reverb * 0.708; 2]);
    }
    sound_mut(&mut mixer, id)
        .set_3d_position(v(7.0, 0.0, 0.0))
        .unwrap();
    sound_mut(&mut mixer, id).set_pan(-10000);
    let [left, right] = settle(&mut mixer);
    assert_eq!(left, right);
    assert!(left > 0.5);
}

#[test]
fn 残響に送る高い音を弱くする() {
    // サンプリング周波数の半分の高さの音。
    let (mut mixer, id) = playing(&[1.0, -1.0], 1);
    set_reverb(&mut mixer, id, dry());
    let level = settle(&mut mixer)[0].abs();
    // 直接の音は、距離0ではそのまま通る。残響に送る音の係数は、常に0.75になる。
    let f = 2.0 * (std::f32::consts::FRAC_PI_6 * 0.75).sin();
    let filtered = f * f / (1.0 + (2.0 - f - f * f) + 1.0 - f);
    assert!(
        (level - (0.5 + filtered * 0.5 * 0.708)).abs() < 1e-3,
        "{level}"
    );
}

#[test]
fn 残響が聞こえる設定で1度だけメモリを求める() {
    let (mut mixer, id) = playing(&[1.0], 1);
    let (quiet, audible) = (SoundReverbParam::default(), ReverbPreset::Cave.into());
    let sound = sound_mut(&mut mixer, id);
    assert!(!sound.needs_reverb_buffer(&quiet));
    assert!(sound.needs_reverb_buffer(&audible));
    // 渡さなければ、設定だけが変わる。
    assert!(sound.set_reverb(audible, None).unwrap().is_none());
    assert_eq!(sound.reverb_param(), Ok(audible));
    assert!(sound.needs_reverb_buffer(&audible));
    let unused = sound.set_reverb(audible, Some(ReverbBuffer::new(RATE)));
    assert!(unused.unwrap().is_none());
    assert!(!sound.needs_reverb_buffer(&audible));
    // 使わなかったものは返す。
    let unused = sound.set_reverb(audible, Some(ReverbBuffer::new(RATE)));
    assert!(unused.unwrap().is_some());

    let id = mixer.add(self::sound(format(1), &[1.0]), []);
    assert!(!sound_mut(&mut mixer, id).needs_reverb_buffer(&audible));
}

#[test]
fn 鳴り終わった後も残響が続く() {
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add_3d(sound(format(1), &[1.0; 10]), []);
    set_reverb(&mut mixer, id, ReverbPreset::Bathroom);
    mixer.play(id, false, true);
    render(&mut mixer, 10);
    // 残響は、鳴っているかの判定に含めない。
    assert!(!mixer.is_audible(id, 10));
    let is_silent = |output: &[[f32; 2]]| output.iter().all(|frame| *frame == [0.0; 2]);
    assert!(!is_silent(&render(&mut mixer, 1000)));

    // 止めている間は、残響も止まる。
    let mut other = Mixer::new(RATE);
    let same = other.add_3d(sound(format(1), &[1.0; 10]), []);
    set_reverb(&mut other, same, ReverbPreset::Bathroom);
    other.play(same, false, true);
    render(&mut other, 1010);
    other.set_paused(true);
    assert!(is_silent(&render(&mut other, 500)));
    other.set_paused(false);
    assert_eq!(render(&mut other, 1000), render(&mut mixer, 1000));

    // 止めただけでは、残響は消えない。
    mixer.play(id, true, true);
    render(&mut mixer, 100);
    mixer.stop(id, false);
    assert!(!is_silent(&render(&mut mixer, 1000)));
    mixer.stop_all();
    assert!(is_silent(&render(&mut mixer, 1000)));
    // 再生している途中でも、すべて止めると残響も消える。
    mixer.play(id, true, true);
    render(&mut mixer, 100);
    mixer.stop_all();
    assert!(is_silent(&render(&mut mixer, 1000)));
}

#[test]
fn 残響が消えてから取り除く() {
    let short = SoundReverbParam {
        decay_time: 0.2,
        ..ReverbPreset::Room.into()
    };
    let ringing = |delete_on_finish| {
        let mut mixer = Mixer::new(RATE);
        let id = mixer.add_3d(sound(format(1), &[1.0; 10]), []);
        set_reverb(&mut mixer, id, short);
        sound_mut(&mut mixer, id).set_delete_on_finish(delete_on_finish);
        mixer.play(id, false, true);
        render(&mut mixer, 10);
        (mixer, id)
    };
    let (mut mixer, id) = ringing(false);
    assert!(mixer.release(id).is_some());

    let (mut mixer, id) = ringing(true);
    assert!(mixer.release(id).is_none());
    render(&mut mixer, 800);
    assert_eq!(mixer.sound_count(), 1);
    render(&mut mixer, RATE as usize * 2);
    assert_eq!(mixer.sound_count(), 0);
    assert_eq!(mixer.take_finished().len(), 1);

    let (mut mixer, id) = ringing(true);
    assert!(mixer.release(id).is_none());
    mixer.stop_all();
    assert_eq!(mixer.take_finished().len(), 1);

    // 途中で残響を聞こえない設定にしても、取り除く。
    let (mut mixer, id) = ringing(true);
    assert!(mixer.release(id).is_none());
    set_reverb(&mut mixer, id, ReverbPreset::Default);
    render(&mut mixer, RATE as usize * 4);
    assert_eq!(mixer.take_finished().len(), 1);
}

#[test]
fn 重ねた再生の残響を足し合わせる() {
    let (mut mixer, id) = playing(&[1.0], 2);
    set_reverb(&mut mixer, id, dry());
    let once = settle(&mut mixer);
    mixer.play(id, true, true);
    let twice = settle(&mut mixer);
    assert_frame(twice, once.map(|value| value * 2.0));
}

#[test]
fn 音ごとに残響を設定する() {
    let (mut mixer, id) = playing(&[1.0], 1);
    let other = mixer.add_3d(sound(format(1), &[1.0]), []);
    mixer.add(sound(format(1), &[1.0]), []);
    set_reverb(&mut mixer, id, ReverbPreset::Cave);
    let param = |id| mixer.sound(id).unwrap().reverb_param().unwrap();
    assert_eq!(param(id), ReverbPreset::Cave.into());
    assert_eq!(param(other), ReverbPreset::Default.into());
    assert_eq!(mixer.sounds_mut().filter(|sound| sound.is_3d()).count(), 2);
    assert_eq!(mixer.sounds_mut().count(), 3);
}

#[test]
fn ビープ音をほかの音に重ねる() {
    let mut mixer = Mixer::new(RATE);
    let id = mixer.add(sound(format(1), &[0.5]), []);
    mixer.play(id, true, true);
    assert!(mixer.set_beep_frequency(0).is_err());
    // 1周期が4フレームになる高さ。
    mixer.set_beep_frequency(RATE / 4).unwrap();
    mixer.set_beep_playing(true);
    render(&mut mixer, 400);
    let output = render(&mut mixer, 4);
    for (frame, value) in output.iter().zip([0.5, 1.5, 0.5, -0.5]) {
        assert_frame(*frame, [value; 2]);
    }
    // 音を止めている間は、ビープ音も止まり、続きから鳴る。
    render(&mut mixer, 1);
    mixer.set_paused(true);
    assert_eq!(render(&mut mixer, 9), [[0.0; 2]; 9]);
    mixer.set_paused(false);
    mixer.stop_all();
    assert_frame(render(&mut mixer, 1)[0], [1.0; 2]);
    mixer.set_beep_playing(false);
    render(&mut mixer, 100);
    assert_eq!(render(&mut mixer, 9), [[0.0; 2]; 9]);
}
