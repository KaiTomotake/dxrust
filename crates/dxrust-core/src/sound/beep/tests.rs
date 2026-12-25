use super::*;

const RATE: u32 = 44100;

fn render(beep: &mut Beep, count: usize) -> Vec<f32> {
    let mut output = vec![[0.25, -0.5]; count];
    beep.mix(&mut output, RATE);
    // 左右に同じ音を、元の内容に加える。
    output
        .iter()
        .map(|frame| {
            assert!((frame[0] - 0.25 - (frame[1] + 0.5)).abs() < 1e-6);
            frame[0] - 0.25
        })
        .collect()
}

/// 負から正に変わる回数。
fn cycles(samples: &[f32]) -> usize {
    samples
        .windows(2)
        .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
        .count()
}

#[test]
fn 初めは何も鳴らさない() {
    assert_eq!(render(&mut Beep::default(), 100), [0.0; 100]);
}

#[test]
fn 指定した高さの正弦波を鳴らす() {
    for (frequency, expected) in [(None, 1500), (Some(1000), 1000), (Some(4567), 4567)] {
        let mut beep = Beep::default();
        if let Some(frequency) = frequency {
            beep.set_frequency(frequency).unwrap();
        }
        beep.set_playing(true);
        let output = render(&mut beep, RATE as usize);
        assert!(cycles(&output).abs_diff(expected) <= 1);
        // 音量が決まった後は、振幅が1の正弦波になる。
        for (index, value) in output.iter().enumerate().skip(400) {
            let phase = index as f64 * expected as f64 / f64::from(RATE);
            assert!((f64::from(*value) - (phase * TAU).sin()).abs() < 1e-4);
        }
    }
}

#[test]
fn 始まりと終わりで滑らかに音量を変える() {
    let mut beep = Beep::default();
    beep.set_frequency(100).unwrap();
    beep.set_playing(true);
    let mut output = render(&mut beep, 2000);
    // 山の途中で止める。
    beep.set_playing(false);
    let end = render(&mut beep, 1000);
    assert!(end[..100].iter().any(|value| value.abs() > 0.3));
    assert_eq!(end[230..], [0.0; 770]);
    output.extend(end);
    // 100Hzの正弦波の傾きと、5ミリ秒での音量の変化の和を超えない。
    let limit = (100.0 * std::f32::consts::TAU + 200.0) / RATE as f32 * 1.01;
    for pair in output.windows(2) {
        assert!((pair[1] - pair[0]).abs() < limit);
    }
}

#[test]
fn 鳴っている間に高さを変えても途切れない() {
    let mut beep = Beep::default();
    beep.set_playing(true);
    // 波の山の近くで変える。
    let mut output = render(&mut beep, 1007);
    assert!(output[1006] > 0.9);
    beep.set_frequency(500).unwrap();
    let after = render(&mut beep, RATE as usize);
    assert!(cycles(&after).abs_diff(500) <= 1);
    output.extend(after);
    let limit = 1500.0 * std::f32::consts::TAU / RATE as f32 * 1.1;
    for pair in output.windows(2) {
        assert!((pair[1] - pair[0]).abs() < limit);
    }
}

#[test]
fn 重ねて鳴らしても止めても変わらない() {
    let mut beep = Beep::default();
    beep.set_playing(false);
    assert_eq!(render(&mut beep, 10), [0.0; 10]);
    let mut other = Beep::default();
    beep.set_playing(true);
    other.set_playing(true);
    assert_eq!(render(&mut beep, 777), render(&mut other, 777));
    beep.set_playing(true);
    assert_eq!(render(&mut beep, 777), render(&mut other, 777));
}

#[test]
fn 範囲にない周波数を拒む() {
    let mut beep = Beep::default();
    for frequency in [0, 22051, u32::MAX] {
        assert!(matches!(
            beep.set_frequency(frequency),
            Err(Error::InvalidArgument {
                name: "frequency",
                ..
            })
        ));
    }
    assert_eq!(beep.frequency, 1500);
    beep.set_frequency(1).unwrap();
    beep.set_frequency(22050).unwrap();
}
