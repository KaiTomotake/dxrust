//! 2つの画像の合成の、色の計算の試験。位置と拡大率は`graph_blend_rect.rs`で試験する。
//!
//! 期待値は、原典の`Shader/Windows/Direct3D11/Filter/BasicBlendFilter_PS.hlsl`と`RgbaSelectMix_PS.hlsl`の
//! 計算式から、`f64`で求める。

#![cfg(windows)]

mod common;

use common::graph::{Rgba, base_image};
use dxrust::{
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    Dx,
    Graph,
    GraphBlend,
    GraphOptions,
    RgbaSelect,
    ScreenOptions,
    testing::{read_back_graph, read_back_graph_surface},
};

/// 8ビットの1段階を1とした、期待値との差の上限。
///
/// Direct3D 11の仕様では、実数から8ビットへの変換の誤差は0.6まで。残りは、シェーダーの32ビットの計算の誤差。
const TOLERANCE: f64 = 0.61;

/// 赤、緑、青、アルファの順。8ビットの画像では、0から1。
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

/// 元の画像とブレンド画像の画素の組。すべての種類の境界の両側と、散らばった値を含む。
fn samples() -> (Vec<Rgba>, Vec<Rgba>) {
    // 0.5の両側は127と128。
    let values = [0, 1, 60, 127, 128, 200, 254, 255];
    let alphas = [(255, 255), (255, 0), (0, 255), (0, 0), (170, 90), (1, 254)];
    let mut pairs = Vec::new();
    for (i, &s) in values.iter().enumerate() {
        for (j, &b) in values.iter().enumerate() {
            for (source_alpha, blend_alpha) in alphas {
                // 成分ごとに違う組にする。
                let (s1, s2) = (values[(i + 3) % 8], values[(i * 3 + 1) % 8]);
                let (b1, b2) = (values[(j + 5) % 8], values[(j * 5 + 2) % 8]);
                pairs.push(([s, s1, s2, source_alpha], [b, b1, b2, blend_alpha]));
            }
        }
    }
    let mut seed = 12345_u32;
    let mut random = || {
        [(); 4].map(|()| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) as u8
        })
    };
    while pairs.len() < 1024 {
        pairs.push((random(), random()));
    }
    pairs.into_iter().unzip()
}

/// 画像の色にアルファを掛ける。
fn premul(pixels: &[Rgba]) -> Vec<Rgba> {
    let multiply = |value: u8, a: u8| ((u32::from(value) * u32::from(a) + 127) / 255) as u8;
    pixels
        .iter()
        .map(|&[r, g, b, a]| [multiply(r, a), multiply(g, a), multiply(b, a), a])
        .collect()
}

/// `channel`と同じ。ブレンド画像のアルファも、0から1の範囲に収める種類で使う。
fn clamped_channel(f: impl Fn(f64, f64) -> f64) -> impl Fn(Color, Color, f64) -> Color {
    let blend = channel(f);
    move |s, [r, g, b, a], ratio| blend(s, [r, g, b, a.clamp(0.0, 1.0)], ratio)
}

/// `f`を成分ごとに計算し、影響度とブレンド画像のアルファに応じて混ぜる。
fn channel(f: impl Fn(f64, f64) -> f64) -> impl Fn(Color, Color, f64) -> Color {
    move |s, b, ratio| {
        let rate = ratio * b[3];
        let mix = |i: usize| s[i] * (1.0 - rate) + f(s[i], b[i]) * rate;
        [mix(0), mix(1), mix(2), s[3]]
    }
}

type Formula = Box<dyn Fn(Color, Color, f64) -> Color>;
type Kind = fn(bool) -> GraphBlend;

/// 影響度を使う、すべての種類と、アルファが掛かっていない色の計算式。
fn formulas() -> Vec<(Kind, Formula)> {
    fn clamp(value: f64) -> f64 {
        value.clamp(0.0, 1.0)
    }
    fn multiply_or_screen(is_dark: bool, s: f64, b: f64) -> f64 {
        clamp(if is_dark {
            2.0 * s * b
        } else {
            1.0 - 2.0 * (1.0 - s) * (1.0 - b)
        })
    }
    // どちらも透明なら、結果も透明で、色は見えない。dxrustは黒にする。
    fn alpha_channel(s: Color, b: Color, ratio: f64, add: bool) -> Color {
        let alpha = b[3] * ratio;
        let total = s[3] + alpha - s[3] * alpha;
        let source_rate = if add { s[3] } else { s[3] * (1.0 - alpha) };
        let color = |i: usize| {
            if total == 0.0 {
                0.0
            } else {
                (s[i] * source_rate + b[i] * alpha) / total
            }
        };
        [color(0), color(1), color(2), total]
    }
    vec![
        (
            |premul_alpha| GraphBlend::Normal { premul_alpha },
            Box::new(channel(|_, b| b)),
        ),
        (
            |premul_alpha| GraphBlend::Multiple { premul_alpha },
            Box::new(channel(|s, b| s * b)),
        ),
        (
            |premul_alpha| GraphBlend::Difference { premul_alpha },
            Box::new(channel(|s, b| clamp(s - b))),
        ),
        (
            |premul_alpha| GraphBlend::Add { premul_alpha },
            Box::new(channel(|s, b| clamp(s + b))),
        ),
        (
            |premul_alpha| GraphBlend::Screen { premul_alpha },
            Box::new(channel(|s, b| s + b - s * b)),
        ),
        (
            |premul_alpha| GraphBlend::Overlay { premul_alpha },
            Box::new(clamped_channel(|s, b| multiply_or_screen(s < 0.5, s, b))),
        ),
        (
            |premul_alpha| GraphBlend::Dodge { premul_alpha },
            Box::new(clamped_channel(|s, b| {
                clamp(if b > 0.999 { 1.0 } else { s / (1.0 - b) })
            })),
        ),
        (
            |premul_alpha| GraphBlend::Burn { premul_alpha },
            Box::new(clamped_channel(|s, b| {
                // 原典は、境界以下で`b`のままにする。dxrustは0にする。
                clamp(if b > 0.0001 { (s + b - 1.0) / b } else { 0.0 })
            })),
        ),
        (
            |premul_alpha| GraphBlend::Darken { premul_alpha },
            Box::new(channel(f64::min)),
        ),
        (
            |premul_alpha| GraphBlend::Lighten { premul_alpha },
            Box::new(channel(f64::max)),
        ),
        (
            |premul_alpha| GraphBlend::SoftLight { premul_alpha },
            Box::new(channel(|s, b| {
                // 原典では、負の値の累乗は決まらない。dxrustは0とみなす。
                s.max(0.0)
                    .powf(if b < 0.5 { 2.0 - 2.0 * b } else { 0.5 / b })
            })),
        ),
        (
            |premul_alpha| GraphBlend::HardLight { premul_alpha },
            Box::new(clamped_channel(|s, b| multiply_or_screen(b < 0.5, s, b))),
        ),
        (
            |premul_alpha| GraphBlend::Exclusion { premul_alpha },
            Box::new(channel(|s, b| s * (1.0 - b) + b * (1.0 - s))),
        ),
        (
            |premul_alpha| GraphBlend::NormalAlphaCh { premul_alpha },
            Box::new(|s, b, ratio| alpha_channel(s, b, ratio, false)),
        ),
        (
            |premul_alpha| GraphBlend::AddAlphaCh { premul_alpha },
            Box::new(|s, b, ratio| alpha_channel(s, b, ratio, true).map(clamp)),
        ),
        (
            |premul_alpha| GraphBlend::MultipleAOnly { premul_alpha },
            Box::new(|[r, g, b, a], blend, ratio| [r, g, b, a * (1.0 - ratio + ratio * blend[3])]),
        ),
    ]
}

/// `source`と`blend_source`を合成した画素を、描画先への書き込みと、直接の書き換えの両方で`expected`と比べる。
#[track_caller]
fn assert_blend(
    dx: &Dx,
    (source, blend_source): (&[Rgba], &[Rgba]),
    ratio: u8,
    blend: GraphBlend,
    expected: impl Fn(Color, Color) -> Color,
) {
    let (width, height) = (32, source.len() as u32 / 32);
    let graph_source = graph(dx, width, source);
    let blend_graph = graph(dx, width, blend_source);
    let screen = dx.make_screen(width, height, true).unwrap();
    dx.graph_blend_blt(&graph_source, &blend_graph, &screen, ratio, blend)
        .unwrap();
    let actual = read_back_graph(dx, &screen, 0).unwrap().pixels;
    assert_eq!(actual.len(), source.len());
    for ((&actual, &source), &blend_source) in actual.iter().zip(source).zip(blend_source) {
        let expected =
            expected(unit(source), unit(blend_source)).map(|value| value.clamp(0.0, 1.0) * 255.0);
        let near = (actual.iter().zip(expected))
            .all(|(&actual, expected)| (f64::from(actual) - expected).abs() <= TOLERANCE);
        assert!(
            near,
            "{blend:?} {ratio}: {source:?}と{blend_source:?} → {actual:?}、期待値 {expected:?}"
        );
    }
    // 合成する2つの画像は変わらない。
    assert_eq!(
        read_back_graph(dx, &graph_source, 0).unwrap().pixels,
        source
    );
    assert_eq!(
        read_back_graph(dx, &blend_graph, 0).unwrap().pixels,
        blend_source,
    );

    dx.graph_blend(&graph_source, &blend_graph, ratio, blend)
        .unwrap();
    let in_place = read_back_graph(dx, &graph_source, 0).unwrap().pixels;
    assert_eq!(in_place, actual, "{blend:?} {ratio}");
}

/// 通常の画像と、アルファが掛かった画像の両方を試験する。`expected`は、アルファが掛かっていない色の計算。
#[track_caller]
fn assert_both(
    dx: &Dx,
    ratio: u8,
    kind: impl Fn(bool) -> GraphBlend,
    expected: impl Fn(Color, Color) -> Color,
) {
    let (source, blend) = samples();
    assert_blend(dx, (&source, &blend), ratio, kind(false), &expected);
    let premul_expected = |s, b| multiply_alpha(expected(divide_alpha(s), divide_alpha(b)));
    let (premul_source, premul_blend) = (premul(&source), premul(&blend));
    let pixels = (&*premul_source, &*premul_blend);
    assert_blend(dx, pixels, ratio, kind(true), premul_expected);
    // 色がアルファより大きい画素も、割った後の1より大きい色のまま計算する。
    assert_blend(dx, (&source, &blend), ratio, kind(true), premul_expected);
}

#[test]
fn すべての種類を合成式のとおりに計算する() {
    let _lock = common::lock();
    let dx = init();
    for (kind, formula) in formulas() {
        for ratio in [255, 100, 0] {
            let unit_ratio = f64::from(ratio) / 255.0;
            assert_both(&dx, ratio, kind, |s, b| formula(s, b, unit_ratio));
        }
    }
}

const SELECTS: [RgbaSelect; 16] = [
    RgbaSelect::SrcR,
    RgbaSelect::SrcG,
    RgbaSelect::SrcB,
    RgbaSelect::SrcA,
    RgbaSelect::BlendR,
    RgbaSelect::BlendG,
    RgbaSelect::BlendB,
    RgbaSelect::BlendA,
    RgbaSelect::SrcInvR,
    RgbaSelect::SrcInvG,
    RgbaSelect::SrcInvB,
    RgbaSelect::SrcInvA,
    RgbaSelect::BlendInvR,
    RgbaSelect::BlendInvG,
    RgbaSelect::BlendInvB,
    RgbaSelect::BlendInvA,
];

/// 原典の`DX_RGBA_SELECT_…`の値が`index`の成分。
fn selected(index: usize, s: Color, b: Color) -> f64 {
    let color = if index % 8 < 4 { s } else { b };
    let value = color[index % 4];
    if index < 8 { value } else { 1.0 - value }
}

#[test]
fn 出力の成分ごとに選んだ成分を使う() {
    let _lock = common::lock();
    let dx = init();
    let check = |indices: [usize; 4], ratio| {
        let [r, g, b, a] = indices.map(|index| SELECTS[index]);
        let kind = |premul_alpha| GraphBlend::RgbaSelectMix {
            r,
            g,
            b,
            a,
            premul_alpha,
        };
        // 影響度は使わない。
        assert_both(&dx, ratio, kind, |source, blend| {
            indices.map(|index| selected(index, source, blend))
        });
    };
    // どの出力でも、すべての成分を選ぶ。
    for i in 0..16 {
        check(
            [i, (i * 3 + 5) % 16, (i * 5 + 2) % 16, (i * 7 + 11) % 16],
            0,
        );
    }
    // 原典が専用のシェーダーを使う、よくある組。
    for indices in [
        [0, 1, 2, 3],
        [4, 5, 6, 7],
        [0, 1, 2, 4],
        [4, 5, 6, 3],
        [0, 0, 0, 7],
    ] {
        check(indices, 255);
    }
}

/// 各成分が`f32`の画像。
fn float_graph(dx: &Dx, pixels: &[Color]) -> Graph {
    let format = ChannelFormat::new(4, ChannelType::F32).unwrap();
    let mut image = BaseImage::new(pixels.len() as u32, 1, format.into()).unwrap();
    for (x, pixel) in (0..).zip(pixels) {
        let [r, g, b, a] = pixel.map(|value| value as f32);
        image.set_pixel_f(x, 0, ColorF::new(r, g, b, a)).unwrap();
    }
    dx.create_graph(&image, &GraphOptions::default()).unwrap()
}

fn float_pixels(dx: &Dx, graph: &Graph) -> Vec<Color> {
    let image = read_back_graph_surface(dx, graph, 0, 0).unwrap();
    (0..image.width() as i32)
        .map(|x| {
            let ColorF { r, g, b, a } = image.get_pixel_f(x, 0).unwrap();
            [r, g, b, a].map(f64::from)
        })
        .collect()
}

#[test]
fn 小数の画像では細かい値と1より大きい値を保つ() {
    let _lock = common::lock();
    let dx = init();
    let source = [
        [0.300_1, 0.700_2, 0.001_5, 0.8],
        [0.500_01, 0.499_99, 1.0, 0.25],
        [1.5, 3.0, 0.25, 1.0],
        // `Burn`の境界の両側。
        [1.0, 1.0, 0.75, 1.0],
        // ブレンド画像のアルファが、0から1の範囲にない。
        [0.3, 0.6, 0.9, 0.5],
        [0.3, 0.6, 0.9, 0.5],
        // 元の画像のアルファが1より大きい。
        [0.3, 0.6, 0.9, 1.5],
        // 負の色。
        [-0.5, 0.4, -0.25, 1.0],
        // 結果のアルファが負になる種類がある。
        [0.3, 0.6, 0.9, 0.1],
    ];
    let blend = [
        [0.600_3, 0.200_4, 0.450_1, 0.9],
        [0.499_99, 0.500_01, 0.998, 0.5],
        [0.4, 2.0, 1.25, 1.0],
        [0.001, 0.000_05, 0.000_2, 1.0],
        [0.8, 0.4, 0.2, 2.0],
        [0.8, 0.4, 0.2, -0.5],
        [0.8, 0.4, 0.2, 0.75],
        [0.3, -0.5, -0.75, 1.0],
        [0.8, 0.4, 0.2, -0.5],
    ];
    let screen_options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            alpha_channel: true,
            channel_format: ChannelFormat::new(4, ChannelType::F32).unwrap(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let ratio = 200;
    for (kind, formula) in formulas() {
        for premul_alpha in [false, true] {
            let kind = kind(premul_alpha);
            let blend_graph = float_graph(&dx, &blend);
            let graph = float_graph(&dx, &source);
            let screen = dx
                .make_graph_with_options(source.len() as u32, 1, &screen_options)
                .unwrap();
            dx.graph_blend_blt(&graph, &blend_graph, &screen, ratio, kind)
                .unwrap();
            dx.graph_blend(&graph, &blend_graph, ratio, kind).unwrap();
            for actual in [float_pixels(&dx, &screen), float_pixels(&dx, &graph)] {
                for ((actual, &source), &blend) in actual.into_iter().zip(&source).zip(&blend) {
                    let ratio = f64::from(ratio) / 255.0;
                    let expected = if premul_alpha {
                        multiply_alpha(formula(divide_alpha(source), divide_alpha(blend), ratio))
                    } else {
                        formula(source, blend, ratio)
                    };
                    for (actual, expected) in actual.into_iter().zip(expected) {
                        // 32ビットの計算の誤差。累乗は、指数と対数の近似の誤差を含む。
                        assert!(
                            (actual - expected).abs() < 1e-5 * expected.abs().max(1.0),
                            "{kind:?}: {source:?}と{blend:?} → {actual}、期待値 {expected}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn 透明な画素と負の値でも結果は数になる() {
    let _lock = common::lock();
    let dx = init();
    let apply = |blend, source: Color, blend_source: Color| {
        let graph = float_graph(&dx, &[source]);
        dx.graph_blend(&graph, &float_graph(&dx, &[blend_source]), 255, blend)
            .unwrap();
        float_pixels(&dx, &graph)[0]
    };
    // 0で割る計算になる。原典の`NORMAL_ALPHACH`では、数でない値になる。
    for premul_alpha in [false, true] {
        for blend in [
            GraphBlend::NormalAlphaCh { premul_alpha },
            GraphBlend::AddAlphaCh { premul_alpha },
        ] {
            let color = [0.5, 0.25, 1.0, 0.0];
            assert_eq!(apply(blend, color, color), [0.0; 4], "{blend:?}");
        }
    }
    // 原典では、負の値を累乗して、数でない値になる。
    let blend = GraphBlend::SoftLight {
        premul_alpha: false,
    };
    let result = apply(blend, [-0.5, -2.0, 0.0, 1.0], [0.25, 0.75, 0.0, 1.0]);
    assert_eq!(result, [0.0, 0.0, 0.0, 1.0]);
}

/// `premul_alpha`では、アルファが0.001より小さい画素の色を使わない。
#[test]
fn ごく小さいアルファの色を黒とみなす() {
    let _lock = common::lock();
    let dx = init();
    let premul_alpha = true;
    for (alpha, color) in [(0.000_9, 0.0), (0.001_1, 0.5)] {
        let source = float_graph(&dx, &[[0.25, 0.25, 0.25, 1.0]]);
        let pixel = [0.5 * alpha, 0.5 * alpha, 0.5 * alpha, alpha];
        let small = float_graph(&dx, &[pixel]);
        // ブレンド画像の色。アルファは元の画像のものにして、色が見えるようにする。
        let blend = GraphBlend::RgbaSelectMix {
            r: RgbaSelect::BlendR,
            g: RgbaSelect::BlendG,
            b: RgbaSelect::BlendB,
            a: RgbaSelect::SrcA,
            premul_alpha,
        };
        dx.graph_blend(&source, &small, 255, blend).unwrap();
        // 元の画像の色。
        let blend = GraphBlend::RgbaSelectMix {
            r: RgbaSelect::SrcR,
            g: RgbaSelect::SrcG,
            b: RgbaSelect::SrcB,
            a: RgbaSelect::BlendA,
            premul_alpha,
        };
        let opaque = float_graph(&dx, &[[1.0; 4]]);
        dx.graph_blend(&small, &opaque, 255, blend).unwrap();
        for graph in [&source, &small] {
            for (actual, expected) in float_pixels(&dx, graph)[0]
                .into_iter()
                .zip([color, color, color, 1.0])
            {
                assert!((actual - expected).abs() < 1e-5, "{alpha}: {actual}");
            }
        }
    }
}
