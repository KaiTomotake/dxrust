use std::f64::consts::{FRAC_PI_2, SQRT_2};

use super::*;

const fn v(x: f64, y: f64, z: f64) -> VectorD {
    VectorD::new(x, y, z)
}

fn at(position: VectorD) -> Emitter {
    Emitter {
        position,
        ..Emitter::default()
    }
}

/// 正面からの角度(度)と距離で、水平面上の位置を表す。
fn polar(degrees: f64, distance: f64) -> VectorD {
    let (sin, cos) = degrees.to_radians().sin_cos();
    v(sin * distance, 0.0, cos * distance)
}

/// 後ろの範囲で聞こえ方を変えないリスナー。
fn even_listener() -> SoundListener {
    let mut listener = SoundListener::default();
    listener.set_cone_volume(1.0, 1.0).unwrap();
    listener
}

#[track_caller]
fn assert_near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-5, "{actual} != {expected}");
}

#[track_caller]
fn assert_gains(listener: &SoundListener, position: VectorD, expected: [f64; 2]) {
    let gains = hear(listener, &at(position)).gains;
    assert_near(gains[0], expected[0]);
    assert_near(gains[1], expected[1]);
}

#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, name: &str) {
    match result {
        Err(Error::InvalidArgument { name: actual, .. }) => assert_eq!(actual, name),
        other => panic!("{other:?}"),
    }
}

#[test]
fn 距離に比例して小さくなる() {
    // 原典の音量の曲線は、距離0の1から、半径での0までの直線。正面では左右に半分ずつ分ける。
    let listener = SoundListener::default();
    for (distance, total) in [
        (0.0, 1.0),
        (3.5, 0.75),
        (7.0, 0.5),
        (14.0, 0.0),
        (99.0, 0.0),
    ] {
        assert_gains(&listener, polar(0.0, distance), [total / 2.0; 2]);
    }
    let near = Emitter {
        radius: 100.0,
        ..at(polar(0.0, 25.0))
    };
    assert_near(hear(&listener, &near).gains[0], 0.375);
}

#[test]
fn 角度に応じて左右に分ける() {
    // X3DAudioでは、左右の差が角度の半分の正接になる。前後は区別しない。
    let listener = even_listener();
    let [small, large] = [-1.0, 1.0].map(|sign| (1.0 + sign * (PI / 8.0).tan()) / 4.0);
    for (degrees, expected) in [
        (0.0, [0.25, 0.25]),
        (30.0, [0.183_013, 0.316_987]),
        (45.0, [small, large]),
        (90.0, [0.0, 0.5]),
        (135.0, [small, large]),
        (180.0, [0.25, 0.25]),
        (-45.0, [large, small]),
        (-90.0, [0.5, 0.0]),
        (-150.0, [0.316_987, 0.183_013]),
    ] {
        assert_gains(&listener, polar(degrees, 7.0), expected);
    }
}

#[test]
fn 近い音と高い音は左右の差を小さくする() {
    // 期待値は、`xaudio2_9redist.dll`(1.2.11)のX3DAudioCalculateで、`InnerRadius`を2、`InnerRadiusAngle`をπ/4として
    // 求めた、右と左の倍率の差。
    let listener = even_listener();
    for (position, expected) in [
        (v(0.0, 0.0, 0.0), 0.0),
        (v(0.1, 0.0, 0.0), 0.0039),
        (v(0.5, 0.0, 0.0), 0.0995),
        (v(0.9, 0.0, 0.0), 0.3320),
        (v(1.0, 0.0, 0.0), 0.4142),
        (v(1.5, 0.0, 0.0), 0.6682),
        (v(2.0, 0.0, 0.0), 1.0),
        (v(2.5, 0.0, 0.0), 1.0),
        (v(0.6, 0.0, 0.8), 0.1381),
        (v(1.2, 0.0, -0.9), 0.3341),
        (v(-3.0, 0.0, 4.0), -0.3333),
        (v(-1.0, 0.0, 5.0), -0.0990),
        // 高い音源では左右の差が小さく、低い音源では大きくなる。
        (v(3.0, 4.0, 0.0), 0.5308),
        (v(3.0, 8.0, 0.0), 0.3178),
        (v(3.0, -4.0, 0.0), 1.0),
        (v(0.5, -8.0, 0.0), 0.5),
        (v(1.0, -1.0, 0.0), 0.6952),
        (v(0.2, 3.0, 0.3), 0.0075),
        (v(6.0, 5.0, 2.0), 0.7208),
        (v(-1.5, -0.5, 0.7), -0.6369),
        (v(0.0, 7.0, 0.0), 0.0),
        (v(0.0, -7.0, 0.0), 0.0),
        (v(-20.0, 30.0, 20.0), -0.4142),
    ] {
        let emitter = Emitter {
            radius: 1e6,
            ..at(position)
        };
        let [left, right] = hear(&listener, &emitter).gains;
        let actual = right - left;
        assert!(
            (actual - expected).abs() < 1e-4,
            "{position:?}: {actual} != {expected}"
        );
        assert!((left + right - 1.0).abs() < 1e-4);
    }
}

#[test]
fn リスナーの向きを基準に左右を決める() {
    let mut listener = even_listener();
    // X軸の正の向きを見ると、右はZ軸の負の向きになる。
    let position = v(10.0, 5.0, -3.0);
    listener
        .set_position(position, position + v(8.0, 0.0, 0.0), v(0.0, 1.0, 0.0))
        .unwrap();
    assert_gains(&listener, position + v(0.0, 0.0, -7.0), [0.0, 0.5]);
    assert_gains(&listener, position + v(0.0, 0.0, 7.0), [0.5, 0.0]);
    assert_gains(&listener, position + v(7.0, 0.0, 0.0), [0.25, 0.25]);

    // 上下を逆にすると、左右も逆になる。上の向きの長さは結果に影響しない。
    listener
        .set_position(position, position + v(8.0, 0.0, 0.0), v(0.0, -9.0, 0.0))
        .unwrap();
    assert_gains(&listener, position + v(0.0, 0.0, -7.0), [0.5, 0.0]);

    // 音源の高さも、リスナーの上の向きを基準にする。真上を見ると、上はZ軸の負の向きになる。
    listener
        .set_position(v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, -1.0))
        .unwrap();
    // 右に3、上に4の位置。左右の差は、水平に向いたときと同じ0.5308になる。
    let [left, right] = hear(&listener, &at(v(3.0, 0.0, -4.0))).gains;
    assert!(((right - left) / (right + left) - 0.5308).abs() < 1e-4);
}

#[test]
fn 上の向きを正面と垂直にする() {
    let mut listener = even_listener();
    listener
        .set_position(v(0.0, 0.0, 0.0), v(0.0, 3.0, 3.0), v(0.0, 1.0, 0.0))
        .unwrap();
    let half = SQRT_2 / 2.0;
    for (axis, expected) in [
        (listener.right, v(1.0, 0.0, 0.0)),
        (listener.up, v(0.0, half, -half)),
        (listener.front, v(0.0, half, half)),
    ] {
        assert!((axis - expected).size() < 1e-12, "{axis:?} != {expected:?}");
    }
}

#[test]
fn 後ろの音を小さくこもらせる() {
    // 既定値の範囲は、正面から左右に75度までが内側、165度からが外側。
    let listener = SoundListener::default();
    let half = |degrees: f64| hear(&listener, &at(polar(degrees, 7.0)));
    let total = |degrees| half(degrees).gains.iter().sum::<f64>();
    // 間は、角度の余弦で補間する。`x3daudio.h`の説明のとおり、音量と残響には倍率を掛け、フィルターの係数からは引く。
    for (degrees, outer) in [
        (0.0, 0.0),
        (75.0, 0.0),
        (90.0, 0.211_325),
        (120.0, 0.619_574),
        (-120.0, 0.619_574),
        (150.0, 0.918_431),
        (165.0, 1.0),
        (180.0, 1.0),
    ] {
        assert_near(total(degrees), 0.5 * (1.0 - 0.25 * outer));
        let hearing = half(degrees);
        // 距離が半径の半分のとき、残響は0.8333...、フィルターの係数は0.875になる。
        assert_near(hearing.reverb, 5.0 / 6.0 * (0.708 + 0.292 * outer));
        assert_near(hearing.low_pass, 0.875 - 0.25 * outer);
        assert_near(hearing.reverb_low_pass, 0.75 - 0.25 * outer);
    }
    // 真上と真下は、正面から90度の向きになる。
    for y in [7.0, -7.0] {
        let hearing = hear(&listener, &at(v(0.0, y, 0.0)));
        assert_near(hearing.gains.iter().sum(), 0.5 * (1.0 - 0.25 * 0.211_325));
        assert_near(hearing.low_pass, 0.875 - 0.25 * 0.211_325);
    }
}

#[test]
fn 音量を変える範囲と倍率を設定する() {
    let mut listener = SoundListener::default();
    listener.set_cone_angle(FRAC_PI_2, PI).unwrap();
    listener.set_cone_volume(0.5, 2.0).unwrap();
    let total = |listener: &SoundListener, degrees| {
        let gains = hear(listener, &at(polar(degrees, 7.0))).gains;
        gains.iter().sum::<f64>()
    };
    assert_near(total(&listener, 45.0), 0.25);
    // 45度と90度の余弦の中間になる、cos 69.295...度 = √2/4。
    let middle = (SQRT_2 / 4.0).acos().to_degrees();
    assert_near(total(&listener, middle), 0.625);
    assert_near(total(&listener, 90.0), 1.0);

    // 幅がない範囲と、全体が内側の範囲。
    listener.set_cone_angle(PI, PI).unwrap();
    assert_near(total(&listener, 89.9), 0.25);
    assert_near(total(&listener, 90.1), 1.0);
    listener
        .set_cone_angle(std::f32::consts::TAU.into(), std::f32::consts::TAU.into())
        .unwrap();
    assert_near(total(&listener, 180.0), 0.25);
    listener.set_cone_angle(0.0, 0.0).unwrap();
    assert_near(total(&listener, 1.0), 1.0);
    assert_near(total(&listener, 0.0), 1.0);
}

#[test]
fn ごく狭い範囲でも計算できる() {
    let mut listener = SoundListener::default();
    listener.set_cone_volume(1.0, 0.5).unwrap();
    let total = |listener: &SoundListener, angle: f64| {
        let position = v(angle.sin() * 7.0, 0.0, angle.cos() * 7.0);
        hear(listener, &at(position)).gains.iter().sum::<f64>()
    };
    // 0に近い角度では、余弦の差は角度の2乗に比例する。
    for width in [1e-3, 1e-8, 1e-20, 1e-40] {
        listener.set_cone_angle(0.0, width).unwrap();
        for (ratio, expected) in [(0.25, 0.484_375), (0.5, 0.4375), (1.0, 0.25), (2.0, 0.25)] {
            assert_near(total(&listener, width / 2.0 * ratio), expected);
        }
    }
    // 幅が、表せる最も小さい差のとき。
    let tau = std::f32::consts::TAU;
    for outer in [1.0, tau] {
        let inner = f64::from(outer.next_down());
        listener.set_cone_angle(inner, outer.into()).unwrap();
        for step in 0..=8 {
            let angle = inner + (f64::from(outer) - inner) * f64::from(step) / 8.0;
            assert!((0.25..=0.5).contains(&total(&listener, angle / 2.0)));
        }
    }
}

#[test]
fn 距離に応じて残響とこもり方を変える() {
    // 原典の残響の曲線は、(0, 0.5)、(0.75, 1)、(1, 0)を結ぶ折れ線。正面では0.708倍になる。
    // フィルターの係数はX3DAudioの既定の曲線で、1から0.75までの直線。
    let listener = SoundListener::default();
    for (distance, reverb, low_pass) in [
        (0.0, 0.5, 1.0),
        (7.0, 5.0 / 6.0, 0.875),
        (10.5, 1.0, 0.8125),
        (12.25, 0.5, 0.78125),
        (14.0, 0.0, 0.75),
        (50.0, 0.0, 0.75),
    ] {
        let hearing = hear(&listener, &at(polar(0.0, distance)));
        assert_near(hearing.reverb, reverb * 0.708);
        assert_near(hearing.low_pass, low_pass);
        assert_near(hearing.reverb_low_pass, 0.75);
    }
}

#[test]
fn 近づくと高く離れると低くなる() {
    let factor = |listener_speed: f64, emitter_speed: f64| {
        let mut listener = SoundListener::default();
        listener.set_velocity(v(5.0, 5.0, listener_speed)).unwrap();
        // 横に進む速さは影響しない。
        let emitter = Emitter {
            velocity: v(7.0, -7.0, emitter_speed),
            ..at(v(0.0, 0.0, 7.0))
        };
        doppler(&listener, &emitter)
    };
    // 音の速さを343.5メートル毎秒とする公式。
    assert_near(factor(0.0, 0.0), 1.0);
    assert_near(factor(0.0, -10.0), 343.5 / 333.5);
    assert_near(factor(0.0, 100.0), 343.5 / 443.5);
    assert_near(factor(10.0, 0.0), 353.5 / 343.5);
    assert_near(factor(-100.0, 0.0), 243.5 / 343.5);
    assert_near(factor(50.0, 30.0), 393.5 / 373.5);
    // どちらの速さも、音の速さまでとする。同じ速度なら、速くても高さは変わらない。
    for (listener, emitter, expected) in [
        (0.0, -300.0, 343.5 / 43.5),
        (-300.0, 0.0, 43.5 / 343.5),
        (1000.0, 0.0, 2.0),
        (0.0, 1000.0, 0.5),
        (400.0, 400.0, 1.0),
        (-400.0, -400.0, 1.0),
        (-343.5, -343.5, 1.0),
        // 倍率の範囲。
        (0.0, -343.5, 1024.0),
        (0.0, -1000.0, 1024.0),
        (1000.0, -1000.0, 1024.0),
        (-343.5, 0.0, 1.0 / 1024.0),
        (-1000.0, 1000.0, 1.0 / 1024.0),
    ] {
        assert_near(factor(listener, emitter), expected);
    }
}

#[test]
fn ドップラー効果の向きをリスナーの位置から求める() {
    let mut listener = SoundListener::default();
    let position = v(30.0, -10.0, 5.0);
    (listener.set_position(position, position + v(0.0, 0.0, 1.0), v(0.0, 1.0, 0.0))).unwrap();
    // 音源は、リスナーの左から右へ動くので近づいてくる。原点から見ると離れていく。
    let emitter = Emitter {
        velocity: v(34.35, 0.0, 0.0),
        ..at(v(20.0, -10.0, 5.0))
    };
    assert_near(doppler(&listener, &emitter), 1.0 / 0.9);
}

#[test]
fn 同じ位置ではドップラー効果がない() {
    let mut listener = SoundListener::default();
    listener.set_velocity(v(100.0, 0.0, 0.0)).unwrap();
    assert_eq!(doppler(&listener, &Emitter::default()), 1.0);
}

#[test]
fn 大きな値でも計算できる() {
    let huge = f64::from(f32::MAX) * 1e200;
    let mut listener = SoundListener::default();
    listener
        .set_position(v(-huge, huge, 0.0), v(huge, huge, 0.0), v(0.0, huge, 0.0))
        .unwrap();
    listener.set_velocity(v(huge, 0.0, 0.0)).unwrap();
    for radius in [1e-300, 1.0, huge] {
        let emitter = Emitter {
            position: v(huge, -huge, huge),
            radius,
            velocity: v(huge, 0.0, 0.0),
        };
        let hearing = hear(&listener, &emitter);
        let values = [
            hearing.gains[0],
            hearing.gains[1],
            hearing.reverb,
            hearing.low_pass,
            hearing.reverb_low_pass,
        ];
        assert!(values.iter().all(|value| (0.0..=1.0).contains(value)));
        assert!((0.0..=1024.0).contains(&doppler(&listener, &emitter)));
    }
}

#[test]
fn 差を表せないほど遠い音は届かない() {
    let far = f64::MAX;
    let mut listener = SoundListener::default();
    for position in [v(-far, 0.0, 0.0), v(-far, far, far), v(0.0, 0.0, -far)] {
        listener
            .set_position(position, v(0.0, 0.0, 0.0), v(1.0, 2.0, 3.0))
            .unwrap();
        listener.set_velocity(v(far, far, far)).unwrap();
        for position in [v(far, far, far), v(far, 0.0, 0.0), v(far, -far, 0.0)] {
            let emitter = Emitter {
                radius: far,
                velocity: v(-far, far, -far),
                ..at(position)
            };
            let hearing = hear(&listener, &emitter);
            assert!(hearing.gains.iter().all(|gain| (0.0..=1.0).contains(gain)));
            assert!((0.0..=1.0).contains(&hearing.reverb));
            assert!((0.5..=1.0).contains(&hearing.low_pass));
            assert!((0.5..=0.75).contains(&hearing.reverb_low_pass));
            assert!((0.0..=1024.0).contains(&doppler(&listener, &emitter)));
        }
    }
    listener
        .set_position(v(-far, 0.0, 0.0), v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0))
        .unwrap();
    let hearing = hear(&listener, &at(v(far, 0.0, 0.0)));
    assert_eq!((hearing.gains, hearing.reverb), ([0.0; 2], 0.0));
}

#[test]
fn 不正な設定を拒み前の設定を残す() {
    let mut listener = SoundListener::default();
    let zero = v(0.0, 0.0, 0.0);
    let front = v(0.0, 0.0, 1.0);
    let up = v(0.0, 1.0, 0.0);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for bad in [v(bad, 0.0, 0.0), v(0.0, bad, 0.0), v(0.0, 0.0, bad)] {
            assert_invalid(listener.set_position(bad, front, up), "position");
            assert_invalid(listener.set_position(zero, bad, up), "front_position");
            assert_invalid(listener.set_position(zero, front, bad), "up");
            assert_invalid(listener.set_velocity(bad), "velocity");
            assert_invalid(check_vector("position", bad), "position");
        }
        assert_invalid(listener.set_cone_angle(0.0, bad), "outer_angle");
        assert_invalid(listener.set_cone_angle(bad, 1.0), "inner_angle");
        assert_invalid(listener.set_cone_volume(bad, 1.0), "inner_volume");
        assert_invalid(listener.set_cone_volume(0.5, bad), "outer_volume");
        assert_invalid(check_radius(bad), "radius");
    }
    assert_invalid(listener.set_position(front, front, up), "front_position");
    assert_invalid(listener.set_position(zero, front, zero), "up");
    assert_invalid(listener.set_position(zero, up, up), "up");
    assert_invalid(listener.set_position(zero, up, v(0.0, -2.0, 0.0)), "up");
    assert_invalid(listener.set_position(zero, front, v(1e-8, 0.0, 1.0)), "up");
    assert_invalid(listener.set_cone_angle(-0.01, 1.0), "inner_angle");
    assert_invalid(listener.set_cone_angle(1.01, 1.0), "inner_angle");
    assert_invalid(listener.set_cone_angle(0.0, 6.29), "outer_angle");
    assert_invalid(listener.set_cone_angle(-1.0, -0.5), "outer_angle");
    assert_invalid(listener.set_cone_volume(-0.01, 1.0), "inner_volume");
    assert_invalid(listener.set_cone_volume(0.5, 2.01), "outer_volume");
    assert_invalid(check_radius(0.0), "radius");
    assert_invalid(check_radius(-1.0), "radius");
    assert_eq!(listener, SoundListener::default());
    listener.set_cone_volume(0.0, 2.0).unwrap();
    check_radius(f64::MIN_POSITIVE).unwrap();
}

/// 振幅が1の正弦波を通した後の、振幅を求める。
fn response(coefficient: f64, frequency: f64) -> f64 {
    let mut filter = LowPass::default();
    let output: Vec<f64> = (0..8820)
        .map(|index| (f64::from(index) * frequency / 44100.0 * TAU).sin() as f32)
        .map(|input| {
            filter
                .process(input, LowPass::frequency(coefficient))
                .into()
        })
        .collect();
    let steady = &output[4410..];
    (steady.iter().map(|v| v * v).sum::<f64>() * 2.0 / steady.len() as f64).sqrt()
}

#[test]
fn 係数が1のフィルターはそのまま通す() {
    assert!((LowPass::frequency(1.0) - 1.0).abs() < 1e-6);
    let mut filter = LowPass::default();
    for input in [0.5, -1.0, 0.25, 1.0, 0.0, 0.0] {
        assert!((filter.process(input, 1.0) - input).abs() < 1e-6);
    }
}

#[test]
fn 高い音だけを弱くする() {
    // XAudio2の状態変数フィルターの伝達関数`F^2 / (z^2 - (2 - F - F^2) z + (1 - F))`の大きさ。
    let expected = |coefficient: f64, frequency: f64| {
        let f = 2.0 * (PI / 6.0 * coefficient).sin();
        let (sin, cos) = (frequency / 44100.0 * TAU).sin_cos();
        let linear = 2.0 - f - f * f;
        let real = 2.0 * cos * cos - 1.0 - linear * cos + 1.0 - f;
        let imaginary = 2.0 * sin * cos - linear * sin;
        f * f / real.hypot(imaginary)
    };
    for coefficient in [0.25, 0.5, 0.75, 0.9] {
        for frequency in [100.0, 1000.0, 5000.0, 15000.0] {
            let actual = response(coefficient, frequency);
            let expected = expected(coefficient, frequency);
            assert!((actual - expected).abs() < 2e-3, "{actual} != {expected}");
        }
    }
    assert!(response(0.5, 100.0) > 0.99);
    assert!(response(0.5, 15000.0) < 0.15);
}

#[test]
fn フィルターの係数を範囲に収める() {
    assert_eq!(LowPass::frequency(-1.0), 0.0);
    assert_eq!(LowPass::frequency(2.0), LowPass::frequency(1.0));
}
