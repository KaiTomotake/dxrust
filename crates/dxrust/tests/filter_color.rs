//! 画素ごとに色を変えるフィルターの試験。
//!
//! 期待値は、原典の`DxGraphicsFilter.cpp`、`DxGraphicsFilterD3D11.cpp`と`Shader/Windows/Direct3D11/Filter`の計算式から、
//! 色を`f64`の色相、彩度、明度などに変換して求める。シェーダーの計算の順序には合わせない。

#![cfg(windows)]

mod common;

use common::graph::{Rgba, base_image, color};
use dxrust::{
    BaseImage,
    BrightClipType,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    Dx,
    Graph,
    GraphFilter,
    GraphOptions,
    HueType,
    Rect,
    ScreenOptions,
    testing::{read_back_graph, read_back_graph_surface},
};

/// 8ビットの1段階を1とした、期待値との差の上限。
///
/// Direct3D 11の仕様では、実数から8ビットへの変換の誤差は0.6まで。残りは、シェーダーの32ビットの計算の誤差。
const TOLERANCE: f64 = 0.61;

/// 0から1の色。赤、緑、青、アルファの順。
type Color = [f64; 4];

fn unit(pixel: Rgba) -> Color {
    pixel.map(|value| f64::from(value) / 255.0)
}

fn init() -> Dx {
    common::builder().init().unwrap()
}

fn graph(dx: &Dx, width: u32, pixels: &[Rgba]) -> Graph {
    let image = base_image(ColorData::ARGB8, width, pixels);
    dx.create_graph(&image, &GraphOptions::default()).unwrap()
}

/// 明るさ、色相、アルファが散らばった画素。アルファは掛かっていない。
fn samples() -> Vec<Rgba> {
    let values = [0, 37, 128, 201, 255];
    let mut pixels = Vec::new();
    for r in values {
        for g in values {
            for b in values {
                for a in [0, 90, 255] {
                    pixels.push([r, g, b, a]);
                }
            }
        }
    }
    // 灰色のすべての段階。
    pixels.extend((0..=255).map(|value| [value, value, value, 255]));
    pixels.resize(640, [10, 200, 30, 1]);
    pixels
}

/// `samples`の色にアルファを掛けたもの。
fn premul_samples() -> Vec<Rgba> {
    let multiply = |value: u8, a: u8| ((u32::from(value) * u32::from(a) + 127) / 255) as u8;
    samples()
        .into_iter()
        .map(|[r, g, b, a]| [multiply(r, a), multiply(g, a), multiply(b, a), a])
        .collect()
}

fn luminance([r, g, b, _]: Color) -> f64 {
    0.299 * r + 0.587 * g + 0.114 * b
}

/// 明るさを比べる。差が計算の誤差の範囲なら、等しいとみなす。
fn compare(bright: f64, threshold: u8) -> std::cmp::Ordering {
    let difference = bright - f64::from(threshold) / 255.0;
    if difference.abs() < 1e-12 {
        return std::cmp::Ordering::Equal;
    }
    // シェーダーの計算の誤差で結果が変わる値は、試験に使えない。
    assert!(difference.abs() > 2e-6, "基準に近すぎる: {difference}");
    difference.total_cmp(&0.0)
}

/// 色相(0から6)、彩度、明度を返す。
fn to_hsl([r, g, b, _]: Color) -> [f64; 3] {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let bright = (max + min) / 2.0;
    if max == min {
        return [0.0, 0.0, bright];
    }
    let range = max - min;
    let saturation = range
        / if bright > 0.5 {
            2.0 - max - min
        } else {
            max + min
        };
    let hue = if r == max {
        (g - b) / range
    } else if g == max {
        2.0 + (b - r) / range
    } else {
        4.0 + (r - g) / range
    };
    [hue.rem_euclid(6.0), saturation, bright]
}

fn from_hsl([hue, saturation, bright]: [f64; 3], a: f64) -> Color {
    let hue = hue.rem_euclid(6.0);
    let rest = hue.fract();
    let [r, g, b] = match hue as u32 {
        0 => [1.0, rest, 0.0],
        1 => [1.0 - rest, 1.0, 0.0],
        2 => [0.0, 1.0, rest],
        3 => [0.0, 1.0 - rest, 1.0],
        4 => [rest, 0.0, 1.0],
        _ => [1.0, 0.0, 1.0 - rest],
    }
    .map(|pure| {
        let value = 0.5 + (pure - 0.5) * saturation;
        if bright <= 0.5 {
            value * bright * 2.0
        } else {
            value + (1.0 - value) * (bright - 0.5) * 2.0
        }
    });
    [r, g, b, a]
}

fn divide_alpha([r, g, b, a]: Color) -> Color {
    if a < 0.001 {
        [0.0, 0.0, 0.0, a]
    } else {
        [r / a, g / a, b / a, a]
    }
}

fn multiply_alpha([r, g, b, a]: Color) -> Color {
    [r * a, g * a, b * a, a]
}

#[track_caller]
fn assert_near(actual: &[Rgba], source: &[Rgba], expected: impl Fn(Color) -> Color, label: &str) {
    assert_eq!(actual.len(), source.len());
    for (&actual, &source) in actual.iter().zip(source) {
        let expected = expected(unit(source)).map(|value| value.clamp(0.0, 1.0) * 255.0);
        let near = actual
            .iter()
            .zip(expected)
            .all(|(&actual, expected)| (f64::from(actual) - expected).abs() <= TOLERANCE);
        assert!(
            near,
            "{label}: {source:?} → {actual:?}、期待値 {expected:?}"
        );
    }
}

/// `source`の画像を描画先に写したものと、直接書き換えたものの両方を、`expected`と比べる。
#[track_caller]
fn assert_filter(
    dx: &Dx,
    filter: &GraphFilter,
    source: &[Rgba],
    expected: impl Fn(Color) -> Color,
) {
    let (width, height) = (32, source.len() as u32 / 32);
    let graph = graph(dx, width, source);
    let screen = dx.make_screen(width, height, true).unwrap();
    dx.graph_filter_blt(&graph, &screen, filter).unwrap();
    let label = format!("{filter:?}");
    let actual = read_back_graph(dx, &screen, 0).unwrap().pixels;
    assert_near(&actual, source, &expected, &label);
    // 元の画像は変わらない。
    assert_eq!(read_back_graph(dx, &graph, 0).unwrap().pixels, source);

    dx.graph_filter(&graph, filter).unwrap();
    let in_place = read_back_graph(dx, &graph, 0).unwrap().pixels;
    assert_eq!(in_place, actual, "{label}");
}

/// 通常の画像と、アルファが掛かった画像の両方を試験する。`expected`は、アルファが掛かっていない色の計算。
#[track_caller]
fn assert_both(dx: &Dx, filter: impl Fn(bool) -> GraphFilter, expected: impl Fn(Color) -> Color) {
    assert_filter(dx, &filter(false), &samples(), &expected);
    assert_filter(dx, &filter(true), &premul_samples(), |pixel| {
        multiply_alpha(expected(divide_alpha(pixel)))
    });
}

/// 1画素の結果を返す。
fn apply(dx: &Dx, filter: &GraphFilter, pixel: Rgba) -> Rgba {
    let graph = graph(dx, 1, &[pixel]);
    dx.graph_filter(&graph, filter).unwrap();
    read_back_graph(dx, &graph, 0).unwrap().pixel(0, 0)
}

#[test]
fn モノトーンにして色味を付ける() {
    let _lock = common::lock();
    let dx = init();
    for (cb, cr) in [
        (0, 0),
        (-60, 7),
        (100, 0),
        (0, -100),
        (255, -255),
        (-255, 255),
    ] {
        let expected = |pixel: Color| {
            let y = luminance(pixel);
            let (cb, cr) = (f64::from(cb) / 510.0, f64::from(cr) / 510.0);
            [
                y + 1.402 * cr,
                y + 0.34414 * cb - 0.71414 * cr,
                y + 1.772 * cb,
                pixel[3],
            ]
        };
        assert_filter(&dx, &GraphFilter::Mono { cb, cr }, &samples(), expected);
        // 範囲を超える値は、端の値とみなす。
        if cb.abs() == 255 {
            let filter = GraphFilter::Mono {
                cb: cb * 1000,
                cr: cr * 1000,
            };
            assert_filter(&dx, &filter, &samples(), expected);
        }
    }
    // 手計算の値。輝度は0.299×100+0.587×150+0.114×200=140.75で、色味は、赤が-28.0、緑が-7.6+14.3、青が-39.0。
    let filter = GraphFilter::Mono { cb: -44, cr: -40 };
    assert_eq!(
        apply(&dx, &filter, [100, 150, 200, 77]),
        [113, 147, 102, 77]
    );
}

#[test]
fn 明るさで画素を除く() {
    let _lock = common::lock();
    let dx = init();
    let fill = [200, 100, 50, 120];
    for clip_type in [BrightClipType::Less, BrightClipType::Greater] {
        for threshold in [0, 100, 255] {
            let filter = |premul_alpha| GraphFilter::BrightClip {
                clip_type,
                threshold,
                fill: Some(color(fill)),
                premul_alpha,
            };
            let clipped = match clip_type {
                BrightClipType::Less => std::cmp::Ordering::Less,
                BrightClipType::Greater => std::cmp::Ordering::Greater,
            };
            assert_both(&dx, filter, |pixel| {
                if compare(luminance(pixel), threshold) == clipped {
                    unit(fill)
                } else {
                    pixel
                }
            });
        }
    }
    let gray = |clip_type, value| {
        let filter = GraphFilter::BrightClip {
            clip_type,
            threshold: 100,
            fill: Some(color(fill)),
            premul_alpha: false,
        };
        apply(&dx, &filter, [value, value, value, 255])
    };
    let kept = |value| [value, value, value, 255];
    assert_eq!(gray(BrightClipType::Less, 99), fill);
    assert_eq!(gray(BrightClipType::Less, 100), kept(100));
    assert_eq!(gray(BrightClipType::Greater, 100), kept(100));
    assert_eq!(gray(BrightClipType::Greater, 101), fill);
}

#[test]
fn 明度の範囲を引き伸ばす() {
    let _lock = common::lock();
    let dx = init();
    for (min, max, actual_min, actual_max) in [
        (0, 255, 0, 255),
        (50, 200, 50, 200),
        (0, 100, 0, 100),
        (200, 40, 200, 40),
        (60, 60, 60, 61),
        (0, 0, 0, 1),
        (255, 255, 254, 255),
        (255, 0, 254, 1),
    ] {
        let filter = |premul_alpha| GraphFilter::BrightScale {
            min,
            max,
            premul_alpha,
        };
        assert_both(&dx, filter, |pixel| {
            let [hue, saturation, bright] = to_hsl(pixel);
            let min = f64::from(actual_min) / 255.0;
            let bright = (bright - min) * 255.0 / f64::from(actual_max - actual_min);
            from_hsl([hue, saturation, bright.clamp(0.0, 1.0)], pixel[3])
        });
    }
    // 手計算の値。明度(150+50)/2=100は、(100-50)/100で0.5になる。彩度(150-50)/(150+50)=0.5は変わらない。
    let filter = GraphFilter::BrightScale {
        min: 50,
        max: 150,
        premul_alpha: false,
    };
    let [r, g, b, a] = apply(&dx, &filter, [150, 100, 50, 9]);
    assert!(
        matches!([r, g, b, a], [191, 127 | 128, 64, 9]),
        "{r} {g} {b} {a}"
    );
}

#[test]
fn 色相と彩度と明るさを変える() {
    let _lock = common::lock();
    let dx = init();
    // 指定する値と、範囲に収めた値。
    let hues = [
        (HueType::Relative(0), 0.0),
        (HueType::Relative(75), 75.0),
        (HueType::Relative(-130), -130.0),
        (HueType::Relative(180), 180.0),
        (HueType::Relative(300), 180.0),
        (HueType::Relative(-181), -180.0),
        (HueType::Absolute(0), 0.0),
        (HueType::Absolute(40), 40.0),
        (HueType::Absolute(100), 100.0),
        (HueType::Absolute(170), 170.0),
        (HueType::Absolute(200), 200.0),
        (HueType::Absolute(290), 290.0),
        (HueType::Absolute(340), 340.0),
        (HueType::Absolute(360), 360.0),
        (HueType::Absolute(-50), 0.0),
        (HueType::Absolute(361), 0.0),
    ];
    // 彩度と明るさの、指定する値と、範囲に収めた値。
    let others = [
        ((0, 0), (0.0, 0.0)),
        ((-80, 60), (-80.0, 60.0)),
        ((50, -90), (50.0, -90.0)),
        ((255, 0), (255.0, 0.0)),
        ((-255, 0), (-255.0, 0.0)),
        ((1000, 0), (255.0, 0.0)),
        ((-1000, 0), (-255.0, 0.0)),
        ((0, 255), (0.0, 255.0)),
        ((0, -255), (0.0, -255.0)),
        ((0, 1000), (0.0, 255.0)),
        ((0, -1000), (0.0, -255.0)),
    ];
    let mut cases: Vec<_> = hues.map(|hue| (hue, others[1])).into();
    cases.extend(others.map(|other| (hues[1], other)));
    cases.extend(others.map(|other| (hues[7], other)));
    cases.push((hues[0], others[0]));
    for ((hue, degree), ((saturation, bright), (s, b))) in cases {
        let filter = |premul_alpha| GraphFilter::Hsb {
            hue,
            saturation,
            bright,
            premul_alpha,
        };
        assert_both(&dx, filter, |[red, green, blue, a]| {
            let (s, b) = (s / 255.0, b / 255.0);
            let [red, green, blue] = [red, green, blue].map(|value: f64| {
                let value: f64 = if b > 0.0 {
                    value + (1.0 - value) * b
                } else {
                    value * (1.0 + b)
                };
                value.clamp(0.0, 1.0)
            });
            let [old_hue, saturation, bright] = to_hsl([red, green, blue, a]);
            let hue = match hue {
                HueType::Relative(_) => old_hue + degree / 60.0,
                HueType::Absolute(_) => degree / 60.0,
            };
            let s = if s > 0.0 { s * 5.0 } else { s };
            from_hsl([hue, (saturation * (1.0 + s)).clamp(0.0, 1.0), bright], a)
        });
    }

    let hue = |hue, pixel| {
        let filter = GraphFilter::Hsb {
            hue,
            saturation: 0,
            bright: 0,
            premul_alpha: false,
        };
        apply(&dx, &filter, pixel)
    };
    assert_eq!(hue(HueType::Relative(120), [255, 0, 0, 5]), [0, 255, 0, 5]);
    assert_eq!(hue(HueType::Relative(-120), [255, 0, 0, 5]), [0, 0, 255, 5]);
    assert_eq!(hue(HueType::Absolute(240), [0, 200, 0, 5]), [0, 0, 200, 5]);
    assert_eq!(
        hue(HueType::Absolute(240), [90, 90, 90, 5]),
        [90, 90, 90, 5]
    );
}

#[test]
fn 色を反転する() {
    let _lock = common::lock();
    let dx = init();
    let filter = |premul_alpha| GraphFilter::Invert { premul_alpha };
    assert_both(&dx, filter, |[r, g, b, a]| [1.0 - r, 1.0 - g, 1.0 - b, a]);
    assert_eq!(
        apply(&dx, &filter(false), [10, 200, 0, 60]),
        [245, 55, 255, 60]
    );
    assert_eq!(apply(&dx, &filter(true), [10, 40, 0, 60]), [50, 20, 60, 60]);
}

#[test]
fn 成分ごとにレベルを補正する() {
    let _lock = common::lock();
    let dx = init();
    for (min, max, gamma, after_min, after_max) in [
        (0, 255, 100, 0, 255),
        (40, 200, 100, 0, 255),
        (0, 255, 200, 0, 255),
        (0, 255, 50, 0, 255),
        (30, 220, 150, 20, 230),
        (0, 255, 100, 60, 90),
        // 変換後の下限が上限より大きい。
        (0, 255, 100, 200, 90),
        // 変換前の下限が上限以上。
        (37, 37, 100, 10, 240),
        (201, 128, 100, 10, 240),
        (0, 0, 100, 10, 240),
        (255, 255, 100, 10, 240),
    ] {
        let filter = |premul_alpha| GraphFilter::Level {
            min,
            max,
            gamma,
            after_min,
            after_max,
            premul_alpha,
        };
        assert_both(&dx, filter, |[r, g, b, a]| {
            let [red, green, blue] = [r, g, b].map(|value| {
                let min = min.min(max);
                let ratio = if min == max {
                    f64::from(u8::from(compare(value, max).is_gt()))
                } else {
                    let length = f64::from(max - min) / 255.0;
                    ((value - f64::from(min) / 255.0) / length).clamp(0.0, 1.0)
                };
                let ratio = ratio.powf(100.0 / f64::from(gamma));
                let after_min = f64::from(after_min.min(after_max)) / 255.0;
                after_min + (f64::from(after_max) / 255.0 - after_min) * ratio
            });
            [red, green, blue, a]
        });
    }
    let level = |gamma| GraphFilter::Level {
        min: 0,
        max: 255,
        gamma,
        after_min: 0,
        after_max: 255,
        premul_alpha: false,
    };
    // ガンマ値が大きいほど明るくなる。64/255の平方根は0.501で、2乗は0.063。
    assert_eq!(apply(&dx, &level(200), [64, 0, 255, 3]), [128, 0, 255, 3]);
    assert_eq!(apply(&dx, &level(50), [64, 0, 255, 3]), [16, 0, 255, 3]);
}

#[test]
fn 二階調にする() {
    let _lock = common::lock();
    let dx = init();
    let (low, high) = ([10, 20, 130, 40], [250, 240, 30, 200]);
    for threshold in [0, 90, 255] {
        let filter = |premul_alpha| GraphFilter::TwoColor {
            threshold,
            low: color(low),
            high: color(high),
            premul_alpha,
        };
        assert_both(&dx, filter, |pixel| {
            if compare(luminance(pixel), threshold).is_gt() {
                unit(high)
            } else {
                unit(low)
            }
        });
    }
    let gray = |value| {
        let filter = GraphFilter::TwoColor {
            threshold: 77,
            low: color(low),
            high: color(high),
            premul_alpha: false,
        };
        apply(&dx, &filter, [value, value, value, 255])
    };
    assert_eq!([gray(76), gray(77), gray(78)], [low, low, high]);
}

/// `width`画素の、すべての画素の色が違うグラデーションマップの色。
fn map_color(x: u32) -> Rgba {
    [
        (x * 7 % 256) as u8,
        (255 - x % 256) as u8,
        (x % 256) as u8,
        255 - (x % 5) as u8 * 50,
    ]
}

#[test]
fn 明るさをグラデーションマップの色にする() {
    let _lock = common::lock();
    let dx = init();
    for width in [256, 255, 100, 1] {
        let pixels: Vec<_> = (0..width)
            .map(map_color)
            // 2行目は使わない。
            .chain((0..width).map(|_| [1, 2, 3, 4]))
            .collect();
        let premul: Vec<_> = pixels
            .iter()
            .map(|&[r, g, b, a]| {
                let multiply = |value| (u32::from(value) * u32::from(a) / 255) as u8;
                [multiply(r), multiply(g), multiply(b), a]
            })
            .collect();
        let maps = [graph(&dx, width, &pixels), graph(&dx, width, &premul)];
        for reverse in [false, true] {
            let position = |bright: f64| {
                let bright = if reverse { 1.0 - bright } else { bright };
                bright * f64::from(width)
            };
            // シェーダーの計算の誤差で結果が変わる、画素の境界に近い値は、試験に使えない。境界と等しければ、右側の画素とみなす。
            let usable = |bright: f64| {
                let position = position(bright);
                let difference = (position - position.round()).abs();
                difference < 1e-9 || difference > 2e-6 * f64::from(width)
            };
            let index = |bright: f64| {
                assert!(usable(bright));
                ((position(bright) + 1e-9) as u32).min(width - 1) as usize
            };
            let (mut source, mut premul_source) = (samples(), premul_samples());
            for pixel in &mut source {
                if !usable(luminance(unit(*pixel))) {
                    *pixel = [0, 0, 0, 255];
                }
            }
            for pixel in &mut premul_source {
                if !usable(luminance(divide_alpha(unit(*pixel)))) {
                    *pixel = [0, 0, 0, 255];
                }
            }
            let filter = |premul_alpha: bool| GraphFilter::GradientMap {
                map: maps[usize::from(premul_alpha)].clone(),
                reverse,
                premul_alpha,
            };
            assert_filter(&dx, &filter(false), &source, |pixel| {
                let [r, g, b, a] = unit(pixels[index(luminance(pixel))]);
                [r, g, b, a * pixel[3]]
            });
            assert_filter(&dx, &filter(true), &premul_source, |pixel| {
                let mapped = unit(premul[index(luminance(divide_alpha(pixel)))]);
                let [r, g, b, a] = divide_alpha(mapped);
                multiply_alpha([r, g, b, a * pixel[3]])
            });
        }
    }
}

#[test]
fn 灰色の段階ごとにグラデーションマップの画素を選ぶ() {
    let _lock = common::lock();
    let dx = init();
    let map: Vec<_> = (0..=255).map(|x| [x, 255 - x, 7, 255]).collect();
    let map = graph(&dx, 256, &map);
    let source: Vec<_> = (0..=255).map(|value| [value, value, value, 255]).collect();
    for reverse in [false, true] {
        let graph = graph(&dx, 256, &source);
        let filter = GraphFilter::GradientMap {
            map: map.clone(),
            reverse,
            premul_alpha: false,
        };
        dx.graph_filter(&graph, &filter).unwrap();
        let expected: Vec<_> = (0..=255)
            .map(|value: u8| if reverse { 255 - value } else { value })
            .map(|x| [x, 255 - x, 7, 255])
            .collect();
        assert_eq!(read_back_graph(&dx, &graph, 0).unwrap().pixels, expected);
    }
}

#[test]
fn 指定した色だけを置き換える() {
    let _lock = common::lock();
    let dx = init();
    let (target, next) = ([128, 37, 201, 90], [30, 60, 90, 120]);
    let filter = |premul_alpha| GraphFilter::Replacement {
        target: color(target),
        next: color(next),
        premul_alpha,
    };
    let same = |pixel: Color| {
        unit(target)
            .iter()
            .zip(pixel)
            .all(|(target, value)| (target - value).abs() < 1e-9)
    };
    assert_filter(&dx, &filter(false), &samples(), |pixel| {
        if same(pixel) { unit(next) } else { pixel }
    });
    // 1つの成分だけが1段階違っても、置き換えない。
    let mut near = vec![target, next];
    for i in 0..4 {
        for difference in [-1, 1] {
            let mut pixel = target;
            pixel[i] = pixel[i].checked_add_signed(difference).unwrap();
            near.push(pixel);
        }
    }
    let graph = graph(&dx, 1, &near);
    dx.graph_filter(&graph, &filter(false)).unwrap();
    near[0] = next;
    assert_eq!(read_back_graph(&dx, &graph, 0).unwrap().pixels, near);

    // アルファを掛けた色では、割った値の差が0.5段階より小さければ等しい。51/255は5分の1なので、割った値は5の倍数になる。
    let filter = GraphFilter::Replacement {
        target: color([100, 50, 255, 51]),
        next: color([255, 100, 0, 102]),
        premul_alpha: true,
    };
    assert_eq!(apply(&dx, &filter, [20, 10, 51, 51]), [102, 40, 0, 102]);
    for other in [
        [21, 10, 51, 51],
        [20, 9, 51, 51],
        [20, 10, 50, 51],
        [20, 10, 51, 52],
    ] {
        assert_eq!(apply(&dx, &filter, other), other);
    }
    // アルファが0なら、黒とみなす。
    let filter = GraphFilter::Replacement {
        target: color([0; 4]),
        next: color([9, 8, 7, 255]),
        premul_alpha: true,
    };
    assert_eq!(apply(&dx, &filter, [77, 0, 0, 0]), [9, 8, 7, 255]);
}

#[test]
fn アルファを掛けるか割る() {
    let _lock = common::lock();
    let dx = init();
    assert_filter(&dx, &GraphFilter::PremulAlpha, &samples(), multiply_alpha);
    assert_filter(
        &dx,
        &GraphFilter::InterpAlpha,
        &premul_samples(),
        divide_alpha,
    );
    // 手計算の値。51/255は5分の1。
    let premul = [40, 0, 51, 51];
    assert_eq!(
        apply(&dx, &GraphFilter::PremulAlpha, [200, 0, 255, 51]),
        premul
    );
    assert_eq!(
        apply(&dx, &GraphFilter::InterpAlpha, premul),
        [200, 0, 255, 51]
    );
    // アルファが0の色は黒になる。アルファより大きい色は、最大の明るさになる。
    assert_eq!(apply(&dx, &GraphFilter::InterpAlpha, [9, 9, 9, 0]), [0; 4]);
    assert_eq!(
        apply(&dx, &GraphFilter::InterpAlpha, [60, 5, 0, 10]),
        [255, 128, 0, 10]
    );
}

fn yuv_to_rgb([y, u, v]: [f64; 3]) -> [f64; 3] {
    let y = 1.164 * (y - 0.0625);
    let (u, v) = (u - 0.5, v - 0.5);
    [y + 1.596 * v, y - 0.391 * u - 0.813 * v, y + 2.018 * u].map(|value| value.clamp(0.0, 1.0))
}

#[test]
fn yuvをrgbにする() {
    let _lock = common::lock();
    let dx = init();
    let filter = GraphFilter::YuvToRgb {
        uv: None,
        right_alpha: false,
    };
    assert_filter(&dx, &filter, &samples(), |[y, u, v, _]| {
        let [r, g, b] = yuv_to_rgb([y, u, v]);
        [r, g, b, 1.0]
    });
}

/// 位置によって変わるYUVの画像。`seed`は、画像ごとに変える。
fn yuv_pixels(width: u32, height: u32, seed: u32) -> Vec<Rgba> {
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| [23, 41, 67, 11].map(|step| (x * step + y * (step + 6) + seed) as u8))
        .collect()
}

#[test]
fn 大きさの違うuvの画像を使う() {
    let _lock = common::lock();
    let dx = init();
    let at = |pixels: &[Rgba], width: u32, x: u32, y: u32| unit(pixels[(y * width + x) as usize]);
    // YとUVの画像の大きさと、UVの1画素に当たるYの画素の数。
    for ((width, height), (uv_width, uv_height), (div_x, div_y)) in [
        ((16, 8), (16, 8), (1, 1)),
        ((16, 8), (8, 4), (2, 2)),
        ((16, 8), (8, 8), (2, 1)),
        ((16, 8), (16, 4), (1, 2)),
        ((16, 8), (4, 2), (4, 4)),
        ((16, 8), (4, 4), (4, 2)),
        // 割り切れない大きさは、切り捨ても切り上げもできる。足りない画素には、端の画素を使う。
        ((7, 5), (3, 2), (2, 2)),
        ((7, 5), (4, 3), (2, 2)),
    ] {
        let y_pixels = yuv_pixels(width, height, 5);
        let uv_pixels = yuv_pixels(uv_width, uv_height, 90);
        // テクスチャの全体と、大きなテクスチャの一部を使う画像。
        let part = |pixels: &[Rgba], (width, height): (u32, u32), (left, top): (u32, u32)| {
            let (all_width, all_height) = (width + 5, height + 7);
            let mut all = vec![[255, 0, 255, 0]; (all_width * all_height) as usize];
            for y in 0..height {
                for x in 0..width {
                    all[((top + y) * all_width + left + x) as usize] =
                        pixels[(y * width + x) as usize];
                }
            }
            let rect = Rect::new(
                left as i32,
                top as i32,
                (left + width) as i32,
                (top + height) as i32,
            );
            dx.derivation_graph(&graph(&dx, all_width, &all), rect)
                .unwrap()
        };
        let sources = [
            (
                graph(&dx, width, &y_pixels),
                graph(&dx, uv_width, &uv_pixels),
            ),
            (
                part(&y_pixels, (width, height), (3, 1)),
                part(&uv_pixels, (uv_width, uv_height), (1, 4)),
            ),
        ];
        for (y_graph, uv_graph) in sources {
            for right_alpha in [false, true] {
                // 割り切れない大きさでは、右半分に当たるUVの位置が決まらない。
                if right_alpha && width % 2 != 0 {
                    continue;
                }
                let filter = GraphFilter::YuvToRgb {
                    uv: Some(uv_graph.clone()),
                    right_alpha,
                };
                let screen = dx.make_screen(width, height, true).unwrap();
                dx.fill_graph(&screen, color([1, 2, 3, 4])).unwrap();
                dx.graph_filter_blt(&y_graph, &screen, &filter).unwrap();
                let actual = read_back_graph(&dx, &screen, 0).unwrap();
                let convert = |x: u32, y: u32| {
                    let [luma, ..] = at(&y_pixels, width, x, y);
                    let uv_x = (x / div_x).min(uv_width - 1);
                    let uv_y = (y / div_y).min(uv_height - 1);
                    let [u, v, ..] = at(&uv_pixels, uv_width, uv_x, uv_y);
                    yuv_to_rgb([luma, u, v])
                };
                for y in 0..height {
                    for x in 0..width {
                        let expected = if !right_alpha {
                            let [r, g, b] = convert(x, y);
                            [r, g, b, 1.0]
                        } else if x < width / 2 {
                            let [r, g, b] = convert(x, y);
                            [r, g, b, convert(x + width / 2, y)[0]]
                        } else {
                            unit([1, 2, 3, 4])
                        };
                        assert_near(
                            &[actual.pixel(x, y)],
                            &[[0; 4]],
                            |_| expected,
                            &format!("{filter:?} ({x}, {y})"),
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn 右半分をアルファにする() {
    let _lock = common::lock();
    let dx = init();
    let filter = GraphFilter::YuvToRgb {
        uv: None,
        right_alpha: true,
    };
    // 奇数の幅では、真ん中の列を右半分に含める。
    for width in [8, 7] {
        let (half, height) = (width / 2, 3);
        let pixels = yuv_pixels(width, height, 40);
        let source = graph(&dx, width, &pixels);
        dx.graph_filter(&source, &filter).unwrap();
        let actual = read_back_graph(&dx, &source, 0).unwrap();
        for y in 0..height {
            for x in 0..width {
                let pixel = |x: u32| unit(pixels[(y * width + x) as usize]);
                let expected = if x < half {
                    let [luma, u, v, _] = pixel(x);
                    let [r, g, b] = yuv_to_rgb([luma, u, v]);
                    let [luma, u, v, _] = pixel(x + half);
                    [r, g, b, yuv_to_rgb([luma, u, v])[0]]
                } else {
                    // 左半分だけを書き換える。
                    pixel(x)
                };
                assert_near(
                    &[actual.pixel(x, y)],
                    &[[0; 4]],
                    |_| expected,
                    &format!("({x}, {y})"),
                );
            }
        }
    }
    // 幅が1なら、左半分がない。
    assert_eq!(apply(&dx, &filter, [50, 60, 70, 80]), [50, 60, 70, 80]);
}

#[test]
fn 小数の画像に引いて掛けた値を残す() {
    let _lock = common::lock();
    let dx = init();
    let filter = GraphFilter::FloatColorScale {
        scale: ColorF::new(4.0, -2.0, 0.5, 3.0),
        pre_sub: ColorF::new(0.25, 0.5, -1.0, 0.75),
    };
    let expected = |[r, g, b, a]: Color| {
        [
            (r - 0.25) * 4.0,
            (g - 0.5) * -2.0,
            (b + 1.0) * 0.5,
            (a - 0.75) * 3.0,
        ]
    };
    // 8ビットの画像では、0から1の範囲に収まる。
    assert_filter(&dx, &filter, &samples(), expected);

    let source = samples();
    let graph = graph(&dx, 32, &source);
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            channel_format: ChannelFormat::new(4, ChannelType::F32).unwrap(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let screen = dx
        .make_graph_with_options(32, source.len() as u32 / 32, &options)
        .unwrap();
    dx.graph_filter_blt(&graph, &screen, &filter).unwrap();
    let check = |expected: &dyn Fn(Color) -> Color| {
        let image = read_back_graph_surface(&dx, &screen, 0, 0).unwrap();
        for (i, &source) in source.iter().enumerate() {
            let (x, y) = (i as i32 % 32, i as i32 / 32);
            let ColorF { r, g, b, a } = image.get_pixel_f(x, y).unwrap();
            for (actual, expected) in [r, g, b, a].into_iter().zip(expected(unit(source))) {
                // 32ビットの計算の誤差。
                assert!(
                    (f64::from(actual) - expected).abs() < 2e-6,
                    "{actual} {expected}"
                );
            }
        }
    };
    check(&expected);
    // 範囲を超えた値から、元の値に戻せる。
    let inverse = GraphFilter::FloatColorScale {
        scale: ColorF::new(0.25, -0.5, 2.0, 1.0 / 3.0),
        pre_sub: ColorF::new(-1.0, 1.0, 0.5, -2.25),
    };
    dx.graph_filter(&screen, &inverse).unwrap();
    check(&|pixel| pixel);
}

/// 各成分が`f32`の画像に`filter`を掛けた、1画素の結果。
fn apply_float(dx: &Dx, filter: &GraphFilter, width: u32, pixels: &[ColorF]) -> [f32; 4] {
    let format = ChannelFormat::new(4, ChannelType::F32).unwrap();
    let mut image = BaseImage::new(width, 1, format.into()).unwrap();
    for (x, &pixel) in (0..).zip(pixels) {
        image.set_pixel_f(x, 0, pixel).unwrap();
    }
    let graph = dx.create_graph(&image, &GraphOptions::default()).unwrap();
    dx.graph_filter(&graph, filter).unwrap();
    let image = read_back_graph_surface(dx, &graph, 0, 0).unwrap();
    let ColorF { r, g, b, a } = image.get_pixel_f(0, 0).unwrap();
    [r, g, b, a]
}

#[test]
fn アルファより大きい色は最大の明るさとみなす() {
    let _lock = common::lock();
    let dx = init();
    // アルファで割ると、2.0、1.0、0.5になる。2.0は1.0とみなし、色を変えない設定なら、アルファを掛けた値に戻る。
    let hsb = |hue| GraphFilter::Hsb {
        hue,
        saturation: 0,
        bright: 0,
        premul_alpha: true,
    };
    for filter in [
        GraphFilter::BrightScale {
            min: 0,
            max: 255,
            premul_alpha: true,
        },
        hsb(HueType::Relative(0)),
        // (1.0, 1.0, 0.5)の色相は60度。
        hsb(HueType::Absolute(60)),
    ] {
        assert_eq!(
            apply(&dx, &filter, [200, 100, 50, 100]),
            [100, 100, 50, 100],
            "{filter:?}",
        );
    }
    // グラデーションマップでは、反転しても、範囲の端の画素を使う。
    let pixels: Vec<_> = (0..9).map(|x| [x * 20, 0, 0, 255]).collect();
    let map = dx
        .derivation_graph(&graph(&dx, 9, &pixels), Rect::new(3, 0, 7, 1))
        .unwrap();
    for (reverse, red) in [(false, 120.0), (true, 60.0)] {
        let filter = GraphFilter::GradientMap {
            map: map.clone(),
            reverse,
            premul_alpha: true,
        };
        let [r, g, b, a] = apply(&dx, &filter, [200, 200, 200, 100]);
        assert!(
            (f64::from(r) - red * 100.0 / 255.0).abs() <= TOLERANCE,
            "{r}"
        );
        assert_eq!([g, b, a], [0, 0, 100]);
    }
}

#[test]
fn アルファで割った細かい差を区別する() {
    let _lock = common::lock();
    let dx = init();
    // アルファが200なら、78は99.45、79は100.73になる。
    let next = [255, 0, 51, 255];
    for (target, value, replaced) in [
        (99, 78, true),
        (100, 78, false),
        (100, 79, false),
        (101, 79, true),
    ] {
        let filter = GraphFilter::Replacement {
            target: color([target, 0, 0, 200]),
            next: color(next),
            premul_alpha: true,
        };
        let source = [value, 0, 0, 200];
        let expected = if replaced { next } else { source };
        assert_eq!(apply(&dx, &filter, source), expected, "{target} {value}");
    }
    let filter = GraphFilter::Level {
        min: 100,
        max: 100,
        gamma: 100,
        after_min: 0,
        after_max: 255,
        premul_alpha: true,
    };
    assert_eq!(apply(&dx, &filter, [79, 78, 0, 200]), [200, 0, 0, 200]);
}

#[test]
fn 小数の画像で結果の範囲と小さいアルファを扱う() {
    let _lock = common::lock();
    let dx = init();
    // YUVから変換した色は、0から1の範囲に収める。
    let white = ColorF::new(1.0, 1.0, 1.0, 1.0);
    let black = ColorF::new(0.0, 0.0, 0.0, 0.0);
    let yuv = |right_alpha| GraphFilter::YuvToRgb {
        uv: None,
        right_alpha,
    };
    let [r, g, b, a] = apply_float(&dx, &yuv(true), 2, &[white, white]);
    // 緑は、1.164×0.9375-0.391×0.5-0.813×0.5=0.48925。
    assert_eq!([r, b, a], [1.0, 1.0, 1.0]);
    assert!((g - 0.48925).abs() < 1e-5, "{g}");
    let [r, g, b, a] = apply_float(&dx, &yuv(true), 2, &[black, black]);
    // 緑は、1.164×-0.0625+0.391×0.5+0.813×0.5=0.52925。
    assert_eq!([r, b, a], [0.0, 0.0, 0.0]);
    assert!((g - 0.52925).abs() < 1e-5, "{g}");

    // `max`と等しい値は0に、わずかでも大きい値は1にする。
    let level = GraphFilter::Level {
        min: 100,
        max: 100,
        gamma: 100,
        after_min: 0,
        after_max: 255,
        premul_alpha: false,
    };
    let max = 100.0 / 255.0;
    let pixel = ColorF::new(max - 1e-5, max, max + 1e-5, 1.0);
    let result = apply_float(&dx, &level, 1, &[pixel]);
    assert_eq!(result, [0.0, 0.0, 1.0, 1.0]);

    // 0.001より小さいアルファでは、黒にする。
    for (alpha, expected) in [(0.0011, 0.5), (0.0009, 0.0)] {
        let half = alpha / 2.0;
        let pixel = ColorF::new(half, half, half, alpha);
        let [r, g, b, a] = apply_float(&dx, &GraphFilter::InterpAlpha, 1, &[pixel]);
        assert_eq!(a, alpha);
        for value in [r, g, b] {
            assert!((value - expected).abs() < 1e-5, "{alpha} {value}");
        }
    }
}
