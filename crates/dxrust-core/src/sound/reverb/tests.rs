use super::{ReverbPreset::*, *};

const RATE: u32 = 44100;

fn param(change: impl FnOnce(&mut SoundReverbParam)) -> SoundReverbParam {
    let mut param = SoundReverbParam {
        reflections_delay: 100,
        reverb_delay: 50,
        early_diffusion: 0,
        late_diffusion: 0,
        room_filter_main: 0.0,
        reflections_gain: -100.0,
        reverb_gain: -100.0,
        ..Default.into()
    };
    change(&mut param);
    param
}

fn reverb(param: SoundReverbParam) -> Reverb {
    let mut reverb = Reverb::default();
    let unused = reverb.set_param(param, Some(ReverbBuffer::new(RATE)));
    assert!(unused.unwrap().is_none());
    reverb
}

/// `input`に続けて無音を送り、`count`フレームの残響を作る。
fn respond(reverb: &mut Reverb, input: &[f32], count: usize) -> Vec<[f32; 2]> {
    let mut output = Vec::new();
    while output.len() < count {
        // 出力のブロックと同じ大きさに分ける。
        let mut block = [[0.0; 2]; 441];
        let sent = reverb.input(block.len()).unwrap();
        for (index, sent) in sent.iter_mut().enumerate() {
            *sent = input.get(output.len() + index).copied().unwrap_or(0.0);
        }
        reverb.mix(&mut block);
        output.extend(block);
    }
    output.truncate(count);
    output
}

fn impulse(param: SoundReverbParam, count: usize) -> Vec<[f32; 2]> {
    respond(&mut reverb(param), &[1.0], count)
}

fn energy(output: &[[f32; 2]], side: usize) -> f64 {
    output
        .iter()
        .map(|frame| f64::from(frame[side]).powi(2))
        .sum()
}

fn decibels(ratio: f64) -> f64 {
    10.0 * ratio.log10()
}

/// 長さが1秒の正弦波。
fn sine(frequency: f64) -> Vec<f32> {
    (0..RATE)
        .map(|index| f64::from(index) * frequency / f64::from(RATE))
        .map(|phase| (phase * std::f64::consts::TAU).sin() as f32)
        .collect()
}

#[track_caller]
fn assert_near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "{actual} != {expected}"
    );
}

type Expected = (ReverbPreset, f32, f32, f32, f32, [u8; 3], [u8; 2], f32, f32);

/// 原典の`D_XAUDIO2FX_I3DL2_PRESET_…`を、原典の式で`D_XAUDIO2FX_REVERB_PARAMETERS`に変換した値。
///
/// 全体、高い音、初期反射、後部残響の音量、遅れと拡散、低い音と高い音の減衰、減衰する時間、密度の順。
/// `Mountains`の初期反射の遅れは299で、`u8`に収まらないため、試験の中で置き換える。
#[rustfmt::skip]
const PRESETS: [Expected; 30] = [
    (Default, -100.0, 0.0, -100.0, -100.0, [20, 40, 15], [8, 7], 1.0, 100.0),
    (Generic, -10.0, -1.0, -26.02, 2.0, [7, 11, 15], [8, 8], 1.49, 100.0),
    (PaddedCell, -10.0, -60.0, -12.04, 2.07, [1, 2, 15], [8, 5], 0.17, 100.0),
    (Room, -10.0, -4.54, -16.46, 0.53, [2, 3, 15], [8, 8], 0.4, 100.0),
    (Bathroom, -10.0, -12.0, -3.7, 10.3, [7, 11, 15], [8, 7], 1.49, 60.0),
    (LivingRoom, -10.0, -60.0, -13.76, -11.04, [3, 4, 15], [8, 5], 0.5, 100.0),
    (StoneRoom, -10.0, -3.0, -7.11, 0.83, [12, 17, 15], [8, 8], 2.31, 100.0),
    (Auditorium, -10.0, -4.76, -7.89, -2.89, [20, 30, 15], [8, 8], 4.32, 100.0),
    (ConcertHall, -10.0, -5.0, -12.3, -0.02, [20, 29, 15], [8, 8], 3.92, 100.0),
    (Cave, -10.0, 0.0, -6.02, -3.02, [15, 22, 15], [8, 8], 3.783, 100.0),
    (Arena, -10.0, -6.98, -11.66, 0.16, [20, 30, 15], [8, 7], 7.24, 100.0),
    (Hangar, -10.0, -10.0, -6.02, 1.98, [20, 30, 15], [8, 6], 10.05, 100.0),
    (CarpetedHallway, -10.0, -40.0, -18.31, -16.3, [2, 30, 15], [8, 5], 0.3, 100.0),
    (Hallway, -10.0, -3.0, -12.19, 4.41, [7, 11, 15], [8, 8], 1.49, 100.0),
    (StoneCorridor, -10.0, -2.37, -12.14, 3.95, [13, 20, 15], [8, 8], 2.7, 100.0),
    (Alley, -10.0, -2.7, -12.04, -0.04, [7, 11, 15], [8, 8], 1.49, 100.0),
    (Forest, -10.0, -33.0, -25.6, -6.13, [162, 84, 11], [8, 7], 1.49, 100.0),
    (City, -10.0, -8.0, -22.73, -22.17, [7, 11, 7], [8, 8], 1.49, 100.0),
    (Mountains, -10.0, -25.0, -27.8, -20.14, [255, 84, 4], [8, 6], 1.49, 100.0),
    (Quarry, -10.0, -10.0, -100.0, 5.0, [61, 25, 15], [8, 8], 1.49, 100.0),
    (Plain, -10.0, -20.0, -24.66, -25.14, [179, 84, 3], [8, 7], 1.49, 100.0),
    (ParkingLot, -10.0, 0.0, -13.63, -11.53, [8, 12, 15], [8, 8], 2.475, 100.0),
    (SewerPipe, -10.0, -10.0, 4.29, 6.48, [14, 21, 12], [8, 5], 2.81, 60.0),
    (Underwater, -10.0, -40.0, -4.49, 17.0, [7, 11, 15], [8, 5], 1.49, 100.0),
    (SmallRoom, -10.0, -6.0, -4.0, 5.0, [5, 10, 15], [8, 8], 1.1, 100.0),
    (MediumRoom, -10.0, -6.0, -10.0, -2.0, [10, 20, 15], [8, 8], 1.3, 100.0),
    (LargeRoom, -10.0, -6.0, -16.0, -10.0, [20, 40, 15], [8, 8], 1.5, 100.0),
    (MediumHall, -10.0, -6.0, -13.0, -8.0, [15, 30, 15], [8, 8], 1.8, 100.0),
    (LargeHall, -10.0, -6.0, -20.0, -14.0, [30, 60, 15], [8, 8], 1.8, 100.0),
    (Plate, -10.0, -2.0, 0.0, 0.0, [2, 10, 15], [8, 8], 1.3, 75.0),
];

#[test]
fn 種類ごとの値を原典と同じ式で変換する() {
    for expected in PRESETS {
        let preset = expected.0;
        let [reflections_delay, reverb_delay, diffusion] = expected.5;
        let expected = SoundReverbParam {
            wet_dry_mix: 100.0,
            reflections_delay: if preset == Mountains {
                299
            } else {
                reflections_delay.into()
            },
            reverb_delay,
            position_left: 6,
            position_right: 6,
            position_matrix_left: 27,
            position_matrix_right: 27,
            early_diffusion: diffusion,
            late_diffusion: diffusion,
            low_eq_gain: expected.6[0],
            low_eq_cutoff: 4,
            high_eq_gain: expected.6[1],
            high_eq_cutoff: 6,
            room_filter_freq: 5000.0,
            room_filter_main: expected.1,
            room_filter_hf: expected.2,
            reflections_gain: expected.3,
            reverb_gain: expected.4,
            decay_time: expected.7,
            density: expected.8,
            room_size: 100.0,
        };
        assert_eq!(SoundReverbParam::from(preset), expected, "{preset:?}");
        expected.validate().unwrap();
    }
    assert_eq!(SoundReverbParam::default(), Default.into());
}

#[test]
fn 範囲の端を受け入れて外を拒む() {
    fn check(set: fn(&mut SoundReverbParam, f64), name: &str, min: f64, max: f64, step: f64) {
        let validate = |value| {
            let mut param = SoundReverbParam::default();
            set(&mut param, value);
            param.validate()
        };
        validate(min).unwrap();
        validate(max).unwrap();
        let mut outside = vec![max + step];
        if min != 0.0 || step < 1.0 {
            outside.push(min - step);
            outside.extend([f64::NAN, f64::INFINITY, f64::NEG_INFINITY]);
        }
        for value in outside {
            match validate(value) {
                Err(Error::InvalidArgument { name: actual, .. }) => assert_eq!(actual, name),
                other => panic!("{name}: {value}: {other:?}"),
            }
        }
    }
    macro_rules! check {
        ($($name:ident: $type:ty, $min:expr, $max:expr, $step:expr;)*) => {
            $(check(|param, value| param.$name = value as $type, stringify!($name), $min, $max, $step);)*
        };
    }
    check! {
        wet_dry_mix: f32, 0.0, 100.0, 0.01;
        reflections_delay: u32, 0.0, 300.0, 1.0;
        reverb_delay: u8, 0.0, 85.0, 1.0;
        position_left: u8, 0.0, 30.0, 1.0;
        position_right: u8, 0.0, 30.0, 1.0;
        position_matrix_left: u8, 0.0, 30.0, 1.0;
        position_matrix_right: u8, 0.0, 30.0, 1.0;
        early_diffusion: u8, 0.0, 15.0, 1.0;
        late_diffusion: u8, 0.0, 15.0, 1.0;
        low_eq_gain: u8, 0.0, 12.0, 1.0;
        low_eq_cutoff: u8, 0.0, 9.0, 1.0;
        high_eq_gain: u8, 0.0, 8.0, 1.0;
        high_eq_cutoff: u8, 0.0, 14.0, 1.0;
        room_filter_freq: f32, 20.0, 20000.0, 0.01;
        room_filter_main: f32, -100.0, 0.0, 0.01;
        room_filter_hf: f32, -100.0, 0.0, 0.01;
        reflections_gain: f32, -100.0, 20.0, 0.01;
        reverb_gain: f32, -100.0, 20.0, 0.01;
        density: f32, 0.0, 100.0, 0.01;
        room_size: f32, 1.0, 100.0, 0.01;
    }
    for (decay_time, valid) in [
        (0.1, true),
        (f32::MAX, true),
        (0.099, false),
        (f32::INFINITY, false),
        (f32::NAN, false),
    ] {
        let param = param(|param| param.decay_time = decay_time);
        assert_eq!(param.validate().is_ok(), valid, "{decay_time}");
    }
}

#[test]
fn 不正な設定では前の設定を残す() {
    let mut reverb = reverb(Cave.into());
    let bad = param(|param| param.density = -1.0);
    assert!(reverb.set_param(bad, None).is_err());
    assert_eq!(reverb.param(), Cave.into());
}

#[test]
fn 遅延線が過去の標本を返す() {
    let mut delay = Delay::new(3);
    for (index, expected) in [
        [1.0, 0.0, 0.0, 0.0],
        [2.0, 1.0, 0.0, 0.0],
        [3.0, 2.0, 1.0, 0.0],
        [4.0, 3.0, 2.0, 1.0],
        [5.0, 4.0, 3.0, 2.0],
        [6.0, 5.0, 4.0, 3.0],
    ]
    .into_iter()
    .enumerate()
    {
        delay.push(index as f32 + 1.0);
        assert_eq!([0, 1, 2, 3].map(|at| delay.get(at)), expected);
        // 長さを超えるときは、残っている最も古い標本を返す。
        assert_eq!([4, usize::MAX].map(|at| delay.get(at)), [expected[3]; 2]);
    }
}

#[test]
fn 初期反射を遅らせて鳴らす() {
    let output = impulse(param(|param| param.reflections_gain = 6.0), 8820);
    // 100ミリ秒後に始まり、50ミリ秒続く。
    let is_sounding = |frame: &[f32; 2]| *frame != [0.0; 2];
    assert_eq!(output.iter().position(is_sounding), Some(4410));
    assert_eq!(output.iter().rposition(is_sounding), Some(6615));
    for side in 0..2 {
        assert_near(decibels(energy(&output, side)), 6.0, 0.01);
    }
    // 最初の反射は、左右とも元の音と同じ向きの波になる。
    assert!(output[4410][0] > 0.5 && output[4410][1] > 0.5);
    // 左右で異なる時刻に反射する。
    assert!(
        output
            .iter()
            .any(|frame| (frame[0] == 0.0) != (frame[1] == 0.0))
    );
}

#[test]
fn 後部残響を遅らせて鳴らす() {
    for reverb_gain in [0.0, -12.0] {
        let output = impulse(
            param(|param| {
                param.reverb_gain = reverb_gain;
                param.decay_time = 1.0;
                (param.low_eq_gain, param.high_eq_gain) = (8, 8);
            }),
            66150,
        );
        let start = output.iter().position(|frame| *frame != [0.0; 2]);
        assert_eq!(start, Some(6615));
        assert!(output[6615][0] > 0.0 && output[6615][1] > 0.0);
        for side in 0..2 {
            let actual = decibels(energy(&output, side));
            assert_near(actual, reverb_gain.into(), 1.0);
        }
    }
}

#[test]
fn 後部残響の左右に異なる波を出す() {
    let param = param(|param| (param.reverb_gain, param.late_diffusion) = (0.0, 15));
    let output = impulse(param, 44100);
    let product: f64 = (output.iter())
        .map(|&[left, right]| f64::from(left) * f64::from(right))
        .sum();
    // 左右の波の相関係数。同じ波なら1、逆の向きの波なら-1になる。
    let correlation = product / (energy(&output, 0) * energy(&output, 1)).sqrt();
    assert!(correlation.abs() < 0.15, "{correlation}");
}

/// `frequency`Hzの音の後部残響が、60デシベル減衰する時間を求める。
fn measure_decay(param: SoundReverbParam, frequency: f64) -> f64 {
    let mut reverb = reverb(param);
    respond(&mut reverb, &sine(frequency), RATE as usize);
    // 音を止めて遅れの分を過ぎた後の、0.5秒離れた2つの区間を比べる。
    respond(&mut reverb, &[], 13230);
    let output = respond(&mut reverb, &[], 30870);
    let total = |output: &[[f32; 2]]| energy(output, 0) + energy(output, 1);
    0.5 * 60.0 / decibels(total(&output[..8820]) / total(&output[22050..]))
}

#[test]
fn 指定した時間で減衰する() {
    for decay_time in [0.4, 1.0, 3.0] {
        for (density, room_size) in [(100.0, 100.0), (0.0, 100.0), (50.0, 1.0)] {
            let param = param(|param| {
                param.reverb_gain = 0.0;
                param.decay_time = decay_time;
                param.density = density;
                param.room_size = room_size;
                (param.low_eq_gain, param.high_eq_gain) = (8, 8);
            });
            let mut reverb = reverb(param);
            let output = respond(&mut reverb, &[1.0], 66150);
            let total = |from: usize| {
                let range = &output[from..from + 6615];
                energy(range, 0) + energy(range, 1)
            };
            let from = 11025;
            let actual = 0.3 * 60.0 / decibels(total(from) / total(from + 13230));
            assert_near(actual / f64::from(decay_time), 1.0, 0.1);
        }
    }
}

#[test]
fn 高さごとに減衰する時間を変える() {
    let decay = |low, high, frequency| {
        let param = param(|param| {
            param.reverb_gain = 0.0;
            param.decay_time = 1.0;
            (param.low_eq_gain, param.low_eq_cutoff) = (low, 9);
            (param.high_eq_gain, param.high_eq_cutoff) = (high, 0);
        });
        measure_decay(param, frequency)
    };
    // 8より1小さくするごとに、時間を10の4分の1乗分の1にする。
    let ratio = 10_f64.powf(0.25);
    assert_near(decay(8, 8, 60.0), 1.0, 0.1);
    assert_near(decay(8, 8, 12000.0), 1.0, 0.1);
    assert_near(decay(7, 8, 60.0), 1.0 / ratio, 0.07);
    assert_near(decay(9, 8, 60.0), ratio, 0.2);
    assert_near(decay(8, 7, 12000.0), 1.0 / ratio, 0.07);
    // もう一方の高さの音は、ほとんど変わらない。
    assert_near(decay(6, 8, 12000.0), 1.0, 0.1);
    assert_near(decay(8, 6, 60.0), 1.0, 0.1);
}

#[test]
fn 境の高さを変えると影響する範囲が変わる() {
    let decay = |low_eq_cutoff, high_eq_cutoff, low, high, frequency| {
        let param = param(|param| {
            param.reverb_gain = 0.0;
            param.decay_time = 1.0;
            (param.low_eq_gain, param.low_eq_cutoff) = (low, low_eq_cutoff);
            (param.high_eq_gain, param.high_eq_cutoff) = (high, high_eq_cutoff);
        });
        measure_decay(param, frequency)
    };
    assert!(decay(9, 6, 6, 8, 200.0) < decay(0, 6, 6, 8, 200.0) * 0.7);
    assert!(decay(4, 0, 8, 6, 3000.0) < decay(4, 14, 8, 6, 3000.0) * 0.7);
}

#[test]
fn 残響の高い音を小さくする() {
    let level = |main, hf, frequency: f64| {
        let param = param(|param| {
            param.reflections_gain = 0.0;
            param.room_filter_main = main;
            param.room_filter_hf = hf;
            param.room_filter_freq = 2000.0;
        });
        let output = respond(&mut reverb(param), &sine(frequency), 13230);
        // すべての反射がそろった後で比べる。
        energy(&output[8820..], 0)
    };
    let compare =
        |main, hf, frequency| decibels(level(main, hf, frequency) / level(0.0, 0.0, frequency));
    assert_near(compare(-10.0, 0.0, 2000.0), -10.0, 0.05);
    assert_near(compare(0.0, -6.0, 2000.0), -6.0, 0.3);
    assert_near(compare(-3.0, -20.0, 2000.0), -23.0, 0.5);
    assert!(compare(0.0, -20.0, 10000.0) < -25.0);
}

#[test]
fn そのまま鳴らす割合を変える() {
    let output = impulse(param(|param| param.wet_dry_mix = 25.0), 441);
    assert_eq!(output[0], [0.75; 2]);
    assert_eq!(output[1..], [[0.0; 2]; 440]);
    let output = impulse(
        param(|param| {
            param.wet_dry_mix = 25.0;
            param.reflections_gain = 0.0;
        }),
        8820,
    );
    assert_near(energy(&output[1..], 1).sqrt(), 0.25, 1e-3);
}

#[test]
fn 位置で左右の強さを変える() {
    let level = |change: fn(&mut SoundReverbParam)| {
        let param = param(|param| {
            param.decay_time = 0.5;
            change(param);
        });
        let output = impulse(param, 44100);
        [0, 1].map(|side| decibels(energy(&output, side)))
    };
    let early = |left, right| {
        let param = param(|param| {
            param.reflections_gain = 0.0;
            (param.position_left, param.position_right) = (left, right);
        });
        let output = impulse(param, 8820);
        [0, 1].map(|side| decibels(energy(&output, side)))
    };
    for (left, right) in [(6, 6), (0, 16), (30, 8)] {
        let [actual_left, actual_right] = early(left, right);
        assert_near(actual_left, (6.0 - f64::from(left)) * 0.5, 0.01);
        assert_near(actual_right, (6.0 - f64::from(right)) * 0.5, 0.01);
    }
    let base = level(|param| param.reverb_gain = 0.0);
    let moved = level(|param| {
        param.reverb_gain = 0.0;
        (param.position_matrix_left, param.position_matrix_right) = (30, 7);
    });
    assert_near(moved[0] - base[0], 1.5, 0.01);
    assert_near(moved[1] - base[1], -10.0, 0.01);
    // 初期反射の位置は、後部残響に影響しない。
    let same = level(|param| {
        param.reverb_gain = 0.0;
        (param.position_left, param.position_right) = (0, 30);
    });
    assert_eq!(same, base);
}

fn count_sounding(output: &[[f32; 2]]) -> usize {
    output.iter().filter(|frame| frame[0].abs() > 1e-4).count()
}

#[test]
fn 拡散と密度と大きさで響きの細かさを変える() {
    let count = |change: fn(&mut SoundReverbParam)| {
        let param = param(|param| {
            param.decay_time = 1.0;
            change(param);
        });
        count_sounding(&impulse(param, 13230))
    };
    let early = |diffusion| {
        impulse(
            param(|param| {
                param.reflections_gain = 0.0;
                param.early_diffusion = diffusion;
            }),
            13230,
        )
    };
    assert_eq!(count_sounding(&early(0)), 6);
    assert!(count_sounding(&early(15)) > count_sounding(&early(3)));
    // 1つの反射が、続けて聞こえる短い響きになる。
    let last = early(15).iter().rposition(|frame| frame[0].abs() > 1e-2);
    assert!(
        (6615 + 200..6615 + 2000).contains(&last.unwrap()),
        "{last:?}"
    );
    // 散らしても、大きさは変わらない。
    assert_near(energy(&early(15), 0), 1.0, 1e-3);

    let base = count(|param| param.reverb_gain = 0.0);
    let diffused = count(|param| (param.reverb_gain, param.late_diffusion) = (0.0, 15));
    let sparse = count(|param| (param.reverb_gain, param.density) = (0.0, 0.0));
    let small = count(|param| (param.reverb_gain, param.room_size) = (0.0, 1.0));
    assert!(diffused > base * 2, "{diffused} {base}");
    assert!(sparse * 2 < base, "{sparse} {base}");
    assert!(small > base * 2, "{small} {base}");
}

#[test]
fn 小さい部屋では初期反射が短い() {
    let last = |room_size| {
        let param = param(|param| {
            param.reflections_gain = 0.0;
            param.room_size = room_size;
        });
        impulse(param, 8820)
            .iter()
            .rposition(|frame| *frame != [0.0; 2])
            .unwrap()
    };
    assert_eq!(last(100.0), 6615);
    assert!((4410 + 500..4410 + 600).contains(&last(1.0)));
}

#[test]
fn 聞こえない設定ではメモリを使わない() {
    let mut reverb = Reverb::default();
    for silent in [
        Default.into(),
        param(|_| {}),
        SoundReverbParam {
            room_filter_main: -100.0,
            ..Cave.into()
        },
    ] {
        assert!(!reverb.needs_buffer(&silent));
        reverb.set_param(silent, None).unwrap();
        assert!(reverb.input(10).is_none());
        reverb.mix(&mut [[0.0; 2]; 10]);
        assert!(!reverb.is_ringing());
    }
    for audible in [
        Cave.into(),
        param(|param| param.wet_dry_mix = 99.0),
        param(|param| param.reflections_gain = -99.0),
        param(|param| param.reverb_gain = -99.0),
    ] {
        assert!(reverb.needs_buffer(&audible));
    }
    // 渡さなければ、設定だけを変える。
    reverb.set_param(Cave.into(), None).unwrap();
    assert_eq!(reverb.param(), Cave.into());
    assert!(reverb.input(10).is_none());
}

#[test]
fn すべて消えると計算をやめ同じ音を繰り返せる() {
    let param = param(|param| {
        param.reflections_gain = 0.0;
        param.reverb_gain = 0.0;
        param.decay_time = 0.1;
        (param.early_diffusion, param.late_diffusion) = (15, 15);
        param.room_filter_hf = -20.0;
    });
    let mut reverb = reverb(param);
    assert!(!reverb.is_ringing());
    let first = respond(&mut reverb, &[1.0], 44100);
    assert!(!reverb.is_ringing());
    assert_eq!(respond(&mut reverb, &[], 441), [[0.0; 2]; 441]);
    assert!(!reverb.is_ringing());
    // 残っていた音が混ざらない。書く位置が違っても、同じ音になる。
    assert_eq!(respond(&mut reverb, &[1.0], 44100), first);

    respond(&mut reverb, &[1.0], 4410);
    assert!(reverb.is_ringing());
    reverb.stop();
    assert!(!reverb.is_ringing());
    assert_eq!(respond(&mut reverb, &[1.0], 44100), first);

    // 音を送った直後に止めても、残らない。
    reverb.input(1).unwrap()[0] = 1.0;
    reverb.mix(&mut [[0.0; 2]; 1]);
    reverb.stop();
    assert_eq!(respond(&mut reverb, &[1.0], 44100), first);
}

#[test]
fn 初期反射までの間も鳴っている扱いにする() {
    let param = param(|param| {
        param.reflections_delay = 300;
        param.reflections_gain = 0.0;
    });
    let mut reverb = reverb(param);
    assert_eq!(respond(&mut reverb, &[1.0], 13230), [[0.0; 2]; 13230]);
    assert!(reverb.is_ringing());
    assert!(respond(&mut reverb, &[], 441)[0] != [0.0; 2]);
}

#[test]
fn 鳴っている間に設定を変える() {
    let long = param(|param| {
        param.reverb_gain = 0.0;
        param.decay_time = 5.0;
    });
    let mut reverb = reverb(long);
    respond(&mut reverb, &[1.0], 22050);
    assert!(!reverb.needs_buffer(&Cave.into()));
    // すでにあるメモリを使い、渡したものは返す。
    let short = SoundReverbParam {
        decay_time: 0.1,
        ..long
    };
    let unused = reverb.set_param(short, Some(ReverbBuffer::new(RATE)));
    assert!(unused.unwrap().is_some());
    let output = respond(&mut reverb, &[], 22050);
    assert!(energy(&output[..2205], 0) > 0.0);
    assert!(energy(&output[11025..], 0) < 1e-9);

    // 聞こえない設定にすると、新しい音は送らず、残っている音も鳴らさない。
    respond(&mut reverb, &[1.0], 8820);
    reverb.set_param(Default.into(), None).unwrap();
    assert!(reverb.input(441).is_none());
    let mut output = [[0.0; 2]; 441];
    reverb.mix(&mut output);
    assert_eq!(output, [[0.0; 2]; 441]);
    // 音が消えるまで計算を続け、前に送った音を繰り返さない。減衰する時間は、新しい設定の1秒になる。
    let silence = |reverb: &mut Reverb| {
        for _ in 0..400 {
            assert!(reverb.input(441).is_none());
            reverb.mix(&mut [[0.0; 2]; 441]);
        }
    };
    silence(&mut reverb);
    assert!(!reverb.is_ringing());
    reverb.set_param(short, None).unwrap();
    reverb.input(441).unwrap().fill(1.0);
    reverb.mix(&mut [[0.0; 2]; 441]);
    reverb.set_param(Default.into(), None).unwrap();
    silence(&mut reverb);
    assert!(!reverb.is_ringing());

    // 聞こえる設定に戻すと、初めと同じように鳴る。
    reverb.set_param(short, None).unwrap();
    let again = respond(&mut reverb, &[1.0], 22050);
    assert!(energy(&again, 0) > 0.0);
    assert_eq!(again, impulse(short, 22050));
}

#[test]
fn 分けて作っても結果が変わらない() {
    let input: Vec<f32> = (0..3000).map(|index| (index % 7) as f32 - 3.0).collect();
    let run = |sizes: &[usize]| {
        let mut reverb = reverb(Cave.into());
        let mut output = Vec::new();
        for &size in sizes.iter().cycle() {
            let mut block = vec![[0.0; 2]; size];
            let sent = reverb.input(size).unwrap();
            for (index, sent) in sent.iter_mut().enumerate() {
                *sent = input.get(output.len() + index).copied().unwrap_or(0.0);
            }
            reverb.mix(&mut block);
            output.extend(block);
            if output.len() >= 6000 {
                output.truncate(6000);
                return output;
            }
        }
        unreachable!()
    };
    assert_eq!(run(&[441]), run(&[1, 700, 13]));
}

#[test]
fn 元の内容に加える() {
    let mut reverb = reverb(param(|param| param.wet_dry_mix = 0.0));
    reverb.input(2).unwrap().copy_from_slice(&[0.5, 0.0]);
    let mut output = [[1.0, 2.0]; 2];
    reverb.mix(&mut output);
    assert_eq!(output, [[1.5, 2.5], [1.0, 2.0]]);
}

#[test]
fn どの設定でも発散しない() {
    let mut params: Vec<SoundReverbParam> = PRESETS.map(|preset| preset.0.into()).into();
    params.extend([0, 12].map(|low_eq_gain| {
        param(|param| {
            param.reflections_gain = 20.0;
            param.reverb_gain = 20.0;
            param.decay_time = f32::MAX;
            param.low_eq_gain = low_eq_gain;
            param.high_eq_gain = 0;
            (param.early_diffusion, param.late_diffusion) = (15, 15);
            (param.density, param.room_size) = (0.0, 1.0);
        })
    }));
    // 雑音の代わりに、周期の長い、値が不規則な列を使う。
    let input: Vec<f32> = (0..4410_u32)
        .map(|index| (index.wrapping_mul(2_654_435_761) >> 16) as f32 / 32768.0 - 1.0)
        .collect();
    for param in params.into_iter().filter(|param| !param.is_silent()) {
        let mut reverb = reverb(param);
        let output = respond(&mut reverb, &input, 44100);
        let loudest = |output: &[[f32; 2]]| {
            let values = output.as_flattened().iter();
            values.fold(0.0_f32, |loudest, value| loudest.max(value.abs()))
        };
        assert!(output.as_flattened().iter().all(|value| value.is_finite()));
        // 音を止めた後は、大きくならない。
        assert!(
            loudest(&output[33075..]) <= loudest(&output[..33075]) * 1.01,
            "{param:?}"
        );
    }
}

#[test]
fn 出せない高さの境はサンプリング周波数の半分とする() {
    let highest = room_rate(8000.0, 4000.0, 0.5);
    assert!((0.0..1.0).contains(&highest));
    assert_eq!(room_rate(8000.0, 20000.0, 0.5), highest);
    assert_ne!(room_rate(8000.0, 3000.0, 0.5), highest);
}

#[test]
fn 低いサンプリング周波数でも計算できる() {
    for rate in [1, 100, 8000] {
        let mut reverb = Reverb::default();
        reverb
            .set_param(Cave.into(), Some(ReverbBuffer::new(rate)))
            .unwrap();
        let output = respond(&mut reverb, &[1.0], 2000);
        assert!(output.as_flattened().iter().all(|value| value.is_finite()));
        assert!(output.iter().any(|frame| *frame != [0.0; 2]));
    }
}
