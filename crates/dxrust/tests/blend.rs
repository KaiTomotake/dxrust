//! 色を混ぜる方法と、アルファテストの試験。
//!
//! 期待値は、原典の`g_DefaultBlendDescArray`と`Base_PS.hlsl`の式を、実数で計算したもの。
//!
//! 画面は8ビットの整数なので、誤差を許す。上限は、Direct3D 11の仕様から決めた。
//!
//! - 実数から8ビットの整数への変換の誤差は、最下位の桁の0.6倍までである。
//! - 混ぜる計算は、描画先の形式以上の精度で行う。つまり、描画する色と、係数を掛けた2つの値を、
//!   それぞれ8ビットに変換してから足し引きしてもよい。
//!
//! そこで、描画する色と、係数を掛けた値を、それぞれ0.6だけ上下させて計算した範囲の中に、画素があることを確かめる。
//! 整数で表せる値は、上下させない。すべてが整数で表せるときは、完全に一致する必要がある。

#![cfg(windows)]

mod common;

use common::graph::{Rgba, alpha_graph, clear, opaque_graph, screen};
use dxrust::{Blend, BlendDesc, BlendMode, BlendOp, CmpType, CustomBlend, Dx};

/// 0から1の範囲の、赤、緑、青、アルファ。
type Real = [f64; 4];

fn real(color: Rgba) -> Real {
    color.map(|value| f64::from(value) / 255.0)
}

fn zip(a: [f64; 3], b: [f64; 3], f: impl Fn(f64, f64) -> f64) -> [f64; 3] {
    std::array::from_fn(|i| f(a[i], b[i]))
}

/// 混ぜる計算に渡す色。
struct Source {
    rgb: [f64; 3],
    a: f64,
}

/// シェーダーの種類。
#[derive(Clone, Copy, PartialEq)]
enum Shader {
    Normal,
    Inverse,
    X4,
    Mul,
    Pma,
    PmaInverse,
    PmaX4,
}

/// `ps_normal`の計算。結果は、描画先に渡すときに0から1の範囲に収まる。
fn shade(shader: Shader, graph: Real, diffuse: Real) -> Source {
    let mut rgb = [graph[0], graph[1], graph[2]];
    if matches!(shader, Shader::Inverse | Shader::PmaInverse) {
        rgb = rgb.map(|value| 1.0 - value);
    }
    rgb = zip(rgb, [diffuse[0], diffuse[1], diffuse[2]], |a, b| a * b);
    let mut a = graph[3] * diffuse[3];
    if matches!(shader, Shader::X4 | Shader::PmaX4) {
        rgb = rgb.map(|value| value * 4.0);
    }
    if shader == Shader::Mul {
        rgb = rgb.map(|value| 1.0 + (value - 1.0) * a);
        a = 1.0 + (a - 1.0) * a;
    }
    if matches!(shader, Shader::Pma | Shader::PmaInverse | Shader::PmaX4) {
        rgb = rgb.map(|value| value * diffuse[3]);
    }
    Source {
        rgb: rgb.map(|value| value.clamp(0.0, 1.0)),
        a: a.clamp(0.0, 1.0),
    }
}

/// 足し合わせる2つの値。引く値は負にする。
type Terms = [f64; 2];
type RgbBlend = fn(f64, f64, f64, f64) -> Terms;
type AlphaBlend = fn(f64, f64) -> Terms;

/// 方法、シェーダー、アルファが0なら描かないか、色の計算(s, a, d, da)、アルファの計算(a, da)。
const MODES: [(BlendMode, Shader, bool, RgbBlend, AlphaBlend); 28] = {
    use BlendMode as B;
    use Shader as S;
    [
        (
            B::Alpha,
            S::Normal,
            true,
            |s, a, d, _| [s * a, d * (1.0 - a)],
            |a, da| [a * a, da * (1.0 - a)],
        ),
        (
            B::Add,
            S::Normal,
            true,
            |s, a, d, _| [s * a, d],
            |a, da| [a * a, da],
        ),
        (
            B::Sub,
            S::Normal,
            true,
            |s, a, d, _| [d, -s * a],
            |a, da| [da, -a * a],
        ),
        (
            B::Mul,
            S::Normal,
            false,
            |s, _, d, _| [d * s, 0.0],
            |a, da| [da * a, 0.0],
        ),
        (
            B::DestColor,
            S::Normal,
            false,
            |_, _, d, _| [d, 0.0],
            |_, da| [da, 0.0],
        ),
        (
            B::InvDestColor,
            S::Normal,
            false,
            |s, _, d, _| [s * (1.0 - d), 0.0],
            |a, da| [a * (1.0 - da), 0.0],
        ),
        (
            B::InvSrc,
            S::Inverse,
            true,
            |s, a, d, _| [s * a, d * (1.0 - a)],
            |a, da| [a * a, da * (1.0 - a)],
        ),
        (
            B::MulAlpha,
            S::Mul,
            true,
            |s, _, d, _| [d * s, 0.0],
            |a, da| [da * a, 0.0],
        ),
        (
            B::AlphaX4,
            S::X4,
            true,
            |s, a, d, _| [s * a, d * (1.0 - a)],
            |a, da| [a * a, da * (1.0 - a)],
        ),
        (
            B::AddX4,
            S::X4,
            true,
            |s, a, d, _| [s * a, d],
            |a, da| [a * a, da],
        ),
        (
            B::SrcColor,
            S::Normal,
            false,
            |s, _, _, _| [s, 0.0],
            |a, _| [a, 0.0],
        ),
        (
            B::HalfAdd,
            S::Normal,
            false,
            |s, a, d, _| [s, d * (1.0 - a)],
            |a, da| [a, da * (1.0 - a)],
        ),
        (
            B::PmaAlpha,
            S::Pma,
            true,
            |s, a, d, _| [s, d * (1.0 - a)],
            |a, da| [a, da * (1.0 - a)],
        ),
        (
            B::PmaAdd,
            S::Pma,
            true,
            |s, _, d, _| [s, d],
            |a, da| [a, da],
        ),
        (
            B::PmaSub,
            S::Pma,
            true,
            |s, _, d, _| [d, -s],
            |a, da| [da, -a],
        ),
        (
            B::PmaInvSrc,
            S::PmaInverse,
            true,
            |s, a, d, _| [s, d * (1.0 - a)],
            |a, da| [a, da * (1.0 - a)],
        ),
        (
            B::PmaAlphaX4,
            S::PmaX4,
            true,
            |s, a, d, _| [s, d * (1.0 - a)],
            |a, da| [a, da * (1.0 - a)],
        ),
        (
            B::PmaAddX4,
            S::PmaX4,
            true,
            |s, _, d, _| [s, d],
            |a, da| [a, da],
        ),
        (
            B::SpineNormal,
            S::Normal,
            false,
            |s, a, d, _| [s * a, d * (1.0 - a)],
            |a, da| [a, da * (1.0 - a)],
        ),
        (
            B::SpineAdditive,
            S::Normal,
            false,
            |s, a, d, _| [s * a, d],
            |a, da| [a, da],
        ),
        (
            B::SpineMultiply,
            S::Normal,
            false,
            |s, a, d, _| [s * d, d * (1.0 - a)],
            |a, da| [a * (1.0 - a), da * (1.0 - a)],
        ),
        (
            B::SpineScreen,
            S::Normal,
            false,
            |s, _, d, _| [s, d * (1.0 - s)],
            |a, da| [a * (1.0 - a), da * (1.0 - a)],
        ),
        (
            B::DstRgbSrcA,
            S::Normal,
            false,
            |_, _, d, _| [d, 0.0],
            |a, _| [a, 0.0],
        ),
        (
            B::InvDestColorA,
            S::Normal,
            false,
            |_, _, d, _| [d, 0.0],
            |a, da| [a * (1.0 - da), 0.0],
        ),
        (
            B::MulA,
            S::Normal,
            false,
            |_, _, d, _| [d, 0.0],
            |a, da| [da * a, 0.0],
        ),
        (
            B::PmaInvDestColorA,
            S::Normal,
            false,
            |_, a, d, _| [d * a, 0.0],
            |a, da| [a * (1.0 - da), 0.0],
        ),
        (
            B::PmaMulA,
            S::Normal,
            false,
            |_, a, d, _| [d * a, 0.0],
            |a, da| [da * a, 0.0],
        ),
        (
            B::Custom(CustomBlend {
                rgb: BlendDesc {
                    src: Blend::DestAlpha,
                    dest: Blend::SrcAlpha,
                    op: BlendOp::Subtract,
                },
                alpha: BlendDesc {
                    src: Blend::One,
                    dest: Blend::InvSrcAlpha,
                    op: BlendOp::RevSubtract,
                },
            }),
            S::Normal,
            false,
            |s, a, d, da| [s * da, -d * a],
            |a, da| [da * (1.0 - a), -a],
        ),
    ]
};

/// 実数を8ビットの整数に変換するときの誤差の上限。
const ROUNDING: f64 = 0.6 / 255.0;

/// 8ビットの整数に変換した後に取りうる範囲の、両端の値。
fn rounded(value: f64) -> [f64; 2] {
    let scaled = value * 255.0;
    if (scaled - scaled.round()).abs() < 1e-6 {
        [value; 2]
    } else {
        [value - ROUNDING, value + ROUNDING].map(|value| value.clamp(0.0, 1.0))
    }
}

/// `actual`が、シェーダーの出力の成分`s`とアルファ`a`から`blend`で計算した値と、誤差の範囲で一致するか。
///
/// アルファの計算は`a`の2次式になることがある。極値と両端の値の差は誤差に比べて無視できるため、
/// 両端の値だけを調べる。
fn matches(actual: u8, s: f64, a: f64, blend: impl Fn(f64, f64) -> Terms) -> bool {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for s in rounded(s) {
        for a in rounded(a) {
            let [first, second] =
                blend(s, a).map(|term| rounded(term.abs()).map(|v| v * term.signum()));
            for value in first
                .into_iter()
                .flat_map(|first| second.map(|second| first + second))
            {
                min = min.min(value.clamp(0.0, 1.0));
                max = max.max(value.clamp(0.0, 1.0));
            }
        }
    }
    (min - 1e-9..=max + 1e-9).contains(&(f64::from(actual) / 255.0))
}

/// 1つの画素が、`source`を`dest`に混ぜた結果であることを確かめる。
#[track_caller]
fn assert_blended(
    actual: Rgba,
    Source { rgb, a }: Source,
    dest: Rgba,
    (rgb_blend, alpha_blend): (RgbBlend, AlphaBlend),
    context: &dyn std::fmt::Debug,
) {
    let d = real(dest);
    let ok = (0..3).all(|i| matches(actual[i], rgb[i], a, |s, a| rgb_blend(s, a, d[i], d[3])))
        && matches(actual[3], a, a, |_, a| alpha_blend(a, d[3]));
    let expected = [0, 1, 2].map(|i| rgb_blend(rgb[i], a, d[i], d[3]).iter().sum::<f64>() * 255.0);
    let alpha = alpha_blend(a, d[3]).iter().sum::<f64>() * 255.0;
    assert!(ok, "{context:?}: {actual:?}は{expected:?}、{alpha}と違う");
}

/// 色とアルファの組み合わせ。成分ごとに違う値にする。
const GRAPH: [Rgba; 8] = [
    [255, 128, 0, 255],
    [40, 90, 200, 255],
    [255, 255, 255, 128],
    [10, 60, 110, 128],
    [200, 100, 50, 1],
    [30, 220, 70, 0],
    [0, 0, 0, 200],
    [77, 33, 180, 90],
];

const DESTS: [Rgba; 4] = [
    [0, 0, 0, 0],
    [255, 255, 255, 255],
    [200, 60, 120, 180],
    [15, 230, 90, 40],
];

const BRIGHTS: [Rgba; 4] = [
    [255, 255, 255, 255],
    [255, 255, 255, 128],
    [200, 100, 50, 77],
    [90, 255, 160, 0],
];

fn set_bright(dx: &Dx, mode: BlendMode, [r, g, b, param]: Rgba) {
    dx.set_draw_bright(r, g, b);
    dx.set_draw_blend_mode(mode, param);
}

#[test]
fn すべての方法で原典の式のとおりに混ぜる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(8, 2).init().unwrap();
    let graph = alpha_graph(&dx, 8, &GRAPH);
    for (mode, shader, skip_zero_alpha, rgb, alpha) in MODES {
        for (dest, bright) in DESTS
            .iter()
            .flat_map(|&dest| BRIGHTS.map(|bright| (dest, bright)))
        {
            clear(&dx, dest);
            set_bright(&dx, mode, bright);
            dx.draw_graph(0, 0, &graph, true).unwrap();
            let image = screen(&dx);
            for (x, texel) in GRAPH.into_iter().enumerate() {
                let actual = image.pixel(x as u32, 0);
                let context = (mode, texel, bright, dest);
                if skip_zero_alpha && texel[3].min(bright[3]) == 0 {
                    assert_eq!(actual, dest, "{context:?}");
                } else {
                    let source = shade(shader, real(texel), real(bright));
                    assert_blended(actual, source, dest, (rgb, alpha), &context);
                }
                assert_eq!(image.pixel(x as u32, 1), dest, "画像の外");
            }
        }
    }
}

#[test]
fn 混ぜない設定では画像の種類によって上書きするか重ねる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(8, 1).init().unwrap();
    let dest = [200, 60, 120, 180];
    assert_eq!(dx.draw_blend_mode(), (BlendMode::NoBlend, 0));
    // `param`は使わない。
    set_bright(&dx, BlendMode::NoBlend, [255, 255, 255, 40]);

    // 透過を無効にすると、アルファを使わずに上書きする。
    let graph = alpha_graph(&dx, 8, &GRAPH);
    clear(&dx, dest);
    dx.draw_graph(0, 0, &graph, false).unwrap();
    common::assert_pixels(&screen(&dx), |x, _| {
        let [r, g, b, _] = GRAPH[x as usize];
        [r, g, b, 255]
    });

    // アルファを持つ画像は、アルファブレンドする。
    clear(&dx, dest);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    let image = screen(&dx);
    for (x, texel) in GRAPH.into_iter().enumerate() {
        let blend: (RgbBlend, AlphaBlend) = (
            |s, a, d, _| [s * a, d * (1.0 - a)],
            |a, da| [a * a, da * (1.0 - a)],
        );
        let source = shade(Shader::Normal, real(texel), [1.0; 4]);
        assert_blended(image.pixel(x as u32, 0), source, dest, blend, &texel);
    }

    // 透過色だけの画像は、黒でない画素を上書きする。
    let graph = opaque_graph(&dx, 8, &GRAPH);
    clear(&dx, dest);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    common::assert_pixels(&screen(&dx), |x, _| match GRAPH[x as usize] {
        [0, 0, 0, _] => dest,
        [r, g, b, _] => [r, g, b, 255],
    });
}

#[test]
fn 透過を無効にすると画像のアルファの代わりに設定だけを使う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(8, 1).init().unwrap();
    let graph = alpha_graph(&dx, 8, &GRAPH);
    let dest = [200, 60, 120, 180];
    let blend: (RgbBlend, AlphaBlend) = (
        |s, a, d, _| [s * a, d * (1.0 - a)],
        |a, da| [a * a, da * (1.0 - a)],
    );
    clear(&dx, dest);
    dx.set_draw_blend_mode(BlendMode::Alpha, 100);
    dx.draw_graph(0, 0, &graph, false).unwrap();
    let image = screen(&dx);
    for (x, [r, g, b, _]) in GRAPH.into_iter().enumerate() {
        let source = shade(
            Shader::Normal,
            real([r, g, b, 255]),
            real([255, 255, 255, 100]),
        );
        assert_blended(image.pixel(x as u32, 0), source, dest, blend, &(r, g, b));
    }
}

const FACTORS: [Blend; 11] = [
    Blend::Zero,
    Blend::One,
    Blend::SrcColor,
    Blend::InvSrcColor,
    Blend::SrcAlpha,
    Blend::InvSrcAlpha,
    Blend::DestColor,
    Blend::InvDestColor,
    Blend::DestAlpha,
    Blend::InvDestAlpha,
    Blend::SrcAlphaSat,
];

const OPS: [BlendOp; 5] = [
    BlendOp::Add,
    BlendOp::Subtract,
    BlendOp::RevSubtract,
    BlendOp::Min,
    BlendOp::Max,
];

/// `DxLib.h`の`DX_BLEND_…`の説明にある値。`c`と`dc`は、色なら成分、アルファなら`a`と`da`。
fn factor(blend: Blend, (c, a): (f64, f64), (dc, da): (f64, f64), is_alpha: bool) -> f64 {
    match blend {
        Blend::Zero => 0.0,
        Blend::One => 1.0,
        Blend::SrcColor => c,
        Blend::InvSrcColor => 1.0 - c,
        Blend::SrcAlpha => a,
        Blend::InvSrcAlpha => 1.0 - a,
        Blend::DestColor => dc,
        Blend::InvDestColor => 1.0 - dc,
        Blend::DestAlpha => da,
        Blend::InvDestAlpha => 1.0 - da,
        Blend::SrcAlphaSat if is_alpha => 1.0,
        Blend::SrcAlphaSat => a.min(1.0 - da),
    }
}

fn combine(desc: BlendDesc, src: (f64, f64), dest: (f64, f64), is_alpha: bool) -> Terms {
    let s = src.0 * factor(desc.src, src, dest, is_alpha);
    let d = dest.0 * factor(desc.dest, src, dest, is_alpha);
    match desc.op {
        BlendOp::Add => [s, d],
        BlendOp::Subtract => [s, -d],
        BlendOp::RevSubtract => [d, -s],
        BlendOp::Min => [src.0.min(dest.0), 0.0],
        BlendOp::Max => [src.0.max(dest.0), 0.0],
    }
}

/// 色とアルファを別の計算にして描き、結果を確かめる。
fn check_custom(dx: &Dx, graph: &dxrust::Graph, texel: Rgba, rgb: BlendDesc, alpha: BlendDesc) {
    for dest in [[200, 60, 120, 180], [30, 240, 100, 50]] {
        clear(dx, dest);
        dx.set_draw_blend_mode(BlendMode::Custom(CustomBlend { rgb, alpha }), 255);
        dx.draw_graph(0, 0, graph, true).unwrap();
        let actual = screen(dx).pixel(0, 0);
        let (s, d) = (real(texel), real(dest));
        let context = (rgb, alpha, dest, actual);
        for i in 0..3 {
            let ok = matches(actual[i], s[i], s[3], |s, a| {
                combine(rgb, (s, a), (d[i], d[3]), false)
            });
            assert!(ok, "{context:?}の成分{i}");
        }
        let ok = matches(actual[3], s[3], s[3], |_, a| {
            combine(alpha, (a, a), (d[3], d[3]), true)
        });
        assert!(ok, "{context:?}のアルファ");
    }
}

#[test]
fn 指定した係数と計算で混ぜる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let texel = [90, 160, 220, 140];
    let graph = alpha_graph(&dx, 1, &[texel]);
    let count = FACTORS.len();
    for (i, src) in FACTORS.into_iter().enumerate() {
        for (j, dest) in FACTORS.into_iter().enumerate() {
            // 計算の種類も、色とアルファで違うものにする。
            let rgb = BlendDesc {
                src,
                dest,
                op: OPS[(i + j) % 3],
            };
            let alpha = BlendDesc {
                src: FACTORS[(i + 3) % count],
                dest: FACTORS[(j + 5) % count],
                op: OPS[(i + 2 * j + 1) % 3],
            };
            check_custom(&dx, &graph, texel, rgb, alpha);
        }
    }
    for (op, alpha_op) in OPS.into_iter().zip(OPS.into_iter().cycle().skip(1)) {
        let desc = |op| BlendDesc {
            src: Blend::One,
            dest: Blend::One,
            op,
        };
        check_custom(&dx, &graph, texel, desc(op), desc(alpha_op));
    }
}

#[test]
fn アルファを書き換えない設定ではどの方法でも描画先のアルファが残る() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(8, 1).init().unwrap();
    let graph = alpha_graph(&dx, 8, &GRAPH);
    let dest = [200, 60, 120, 180];
    assert!(dx.write_alpha_channel_flag());
    let modes = MODES.map(|(mode, ..)| mode);
    for mode in modes.into_iter().chain([BlendMode::NoBlend]) {
        clear(&dx, dest);
        set_bright(&dx, mode, [255, 200, 100, 150]);
        dx.set_write_alpha_channel_flag(true);
        assert!(dx.write_alpha_channel_flag());
        dx.draw_graph(0, 0, &graph, true).unwrap();
        let written = screen(&dx);

        clear(&dx, dest);
        dx.set_write_alpha_channel_flag(false);
        assert!(!dx.write_alpha_channel_flag());
        dx.draw_graph(0, 0, &graph, true).unwrap();
        // 色は、書き換える設定と同じになる。
        common::assert_pixels(&screen(&dx), |x, y| {
            let [r, g, b, _] = written.pixel(x, y);
            [r, g, b, 180]
        });
    }
}

#[test]
fn アルファテストの比べ方と基準の値に従う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 1).init().unwrap();
    assert_eq!(dx.draw_alpha_test(), None);
    let dest = [9, 8, 7, 6];
    for reference in [1, 16, 100, 128, 254] {
        let pixels = [reference - 1, reference, reference + 1].map(|a| [200, 100, 50, a]);
        let graph = alpha_graph(&dx, 3, &pixels);
        for (cmp_type, drawn) in [
            (CmpType::Never, [false, false, false]),
            (CmpType::Less, [true, false, false]),
            (CmpType::Equal, [false, true, false]),
            (CmpType::LessEqual, [true, true, false]),
            (CmpType::Greater, [false, false, true]),
            (CmpType::NotEqual, [true, false, true]),
            (CmpType::GreaterEqual, [false, true, true]),
            (CmpType::Always, [true, true, true]),
        ] {
            clear(&dx, dest);
            dx.set_draw_blend_mode(BlendMode::SrcColor, 255);
            dx.set_draw_alpha_test(Some((cmp_type, reference)));
            assert_eq!(dx.draw_alpha_test(), Some((cmp_type, reference)));
            dx.draw_graph(0, 0, &graph, true).unwrap();
            common::assert_pixels(&screen(&dx), |x, _| {
                if drawn[x as usize] {
                    pixels[x as usize]
                } else {
                    dest
                }
            });
        }
    }
}

#[test]
fn アルファテストには不透明度を掛けた値を使う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 1).init().unwrap();
    // 200 * 128 / 255 = 100.4、198 * 128 / 255 = 99.4
    let graph = alpha_graph(&dx, 2, &[[10, 20, 30, 200], [10, 20, 30, 198]]);
    dx.set_draw_blend_mode(BlendMode::DstRgbSrcA, 128);
    dx.set_draw_alpha_test(Some((CmpType::Greater, 100)));
    clear(&dx, [1, 2, 3, 4]);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    common::assert_pixels(&screen(&dx), |x, _| [1, 2, 3, if x == 0 { 100 } else { 4 }]);

    // 元に戻すと、方法ごとの既定の動作になる。
    dx.set_draw_alpha_test(None);
    clear(&dx, [1, 2, 3, 4]);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    common::assert_pixels(&screen(&dx), |x, _| {
        [1, 2, 3, if x == 0 { 100 } else { 99 }]
    });
}

#[test]
fn 透過色だけの画像は16より大きいアルファの画素を描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let dest = [9, 8, 7, 6];
    for (alpha, drawn) in [(0, false), (16, false), (17, true), (255, true)] {
        let graph = dx.make_graph(1, 1).unwrap();
        let color = [100, 150, 200, alpha];
        dx.fill_graph(&graph, common::graph::color(color)).unwrap();
        clear(&dx, dest);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        // 重ねずに、アルファも上書きする。
        let expected = if drawn { color } else { dest };
        common::assert_pixels(&screen(&dx), |_, _| expected);
    }
}

#[test]
fn 輝度を掛けた後に加算する色を足す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    assert_eq!(dx.draw_bright(), (255, 255, 255));
    assert_eq!(dx.draw_add_color(), (0, 0, 0));
    let graph = opaque_graph(&dx, 1, &[[255, 51, 102, 255]]);

    // 255 * 51 / 255 = 51、51 * 255 / 255 = 51、102 * 0 = 0
    dx.set_draw_bright(51, 255, 0);
    assert_eq!(dx.draw_bright(), (51, 255, 0));
    dx.draw_graph(0, 0, &graph, true).unwrap();
    assert_eq!(screen(&dx).pixel(0, 0), [51, 51, 0, 255]);

    dx.set_draw_add_color(100, -20, 7);
    assert_eq!(dx.draw_add_color(), (100, -20, 7));
    dx.draw_graph(0, 0, &graph, true).unwrap();
    assert_eq!(screen(&dx).pixel(0, 0), [151, 31, 7, 255]);

    // 範囲を超える値は、0から255に収まる。
    dx.set_draw_add_color(i32::MAX, i32::MIN, 256);
    assert_eq!(dx.draw_add_color(), (i32::MAX, i32::MIN, 256));
    dx.draw_graph(0, 0, &graph, true).unwrap();
    assert_eq!(screen(&dx).pixel(0, 0), [255, 0, 255, 255]);
}

#[test]
fn 乗算済みの方法では加算する色にもアルファを掛ける() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 1).init().unwrap();
    let graph = alpha_graph(&dx, 2, &[[51, 0, 101, 51], [51, 0, 101, 255]]);
    dx.set_draw_add_color(50, 100, 150);
    // (51 + 50 * 51 / 255) * 204 / 255 = 48.8、(100 * 0.2) * 0.8 = 16、(101 + 150 * 0.2) * 0.8 = 104.8
    dx.set_draw_blend_mode(BlendMode::PmaAdd, 204);
    clear(&dx, [0, 0, 0, 0]);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    let image = screen(&dx);
    assert_eq!(image.pixel(0, 0), [49, 16, 105, 41]);
    // (51 + 50) * 0.8 = 80.8、100 * 0.8 = 80、(101 + 150) * 0.8 = 200.8
    assert_eq!(image.pixel(1, 0), [81, 80, 201, 204]);
}

#[test]
fn 乗算済みの方法では透過を無効にしても加算する色に画像のアルファを掛ける() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let graph = alpha_graph(&dx, 1, &[[50, 20, 0, 102]]);
    dx.set_draw_add_color(100, 50, 25);
    dx.set_draw_blend_mode(BlendMode::PmaAlpha, 255);
    clear(&dx, [200, 200, 200, 200]);
    dx.draw_graph(0, 0, &graph, false).unwrap();
    // 50 + 100 * 0.4 = 90、20 + 50 * 0.4 = 40、25 * 0.4 = 10。不透明度は1なので、描画先の色は残らない。
    assert_eq!(screen(&dx).pixel(0, 0), [90, 40, 10, 255]);
}

#[test]
fn 色の倍率と乗算の計算の後に加算する色を足す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let graph = opaque_graph(&dx, 1, &[[10, 20, 30, 255]]);
    dx.set_draw_add_color(50, 0, 5);
    dx.set_draw_blend_mode(BlendMode::AddX4, 51);
    clear(&dx, [10, 10, 10, 0]);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    // 10 + (10 * 4 + 50) * 0.2 = 28、10 + 20 * 4 * 0.2 = 26、10 + (30 * 4 + 5) * 0.2 = 35
    assert_eq!(screen(&dx).pixel(0, 0)[..3], [28, 26, 35]);

    let graph = alpha_graph(&dx, 1, &[[0, 50, 100, 102]]);
    dx.set_draw_add_color(51, -3, 10);
    dx.set_draw_blend_mode(BlendMode::MulAlpha, 255);
    clear(&dx, [255, 255, 255, 255]);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    // 描画する色は、255 * (1 - 0.4) + 色 * 0.4 に、加算する色を足したもの。
    // 153 + 51 = 204、153 + 20 - 3 = 170、153 + 40 + 10 = 203
    assert_eq!(screen(&dx).pixel(0, 0)[..3], [204, 170, 203]);
}

#[test]
fn 乗算の方法では計算した後のアルファをアルファテストに使う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let graph = alpha_graph(&dx, 1, &[[0, 0, 0, 128]]);
    dx.set_draw_blend_mode(BlendMode::MulAlpha, 255);
    // アルファは、1 - a + a * a = 0.75(191.25 / 255)になる。
    for (cmp_type, drawn) in [(CmpType::Greater, true), (CmpType::Less, false)] {
        dx.set_draw_alpha_test(Some((cmp_type, 150)));
        clear(&dx, [255, 255, 255, 255]);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        // 黒を描くと、描画先の色に1 - 128 / 255を掛けた値になる。
        let expected = if drawn { [127; 3] } else { [255; 3] };
        assert_eq!(screen(&dx).pixel(0, 0)[..3], expected);
    }
}

#[test]
fn わずかな差のアルファも基準の値と区別する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    // 209 * 122 = 25498と117 * 218 = 25506は、100 * 255 = 25500に近い。100 * 255は等しい。
    for (alpha, param, passes) in [
        (209, 122, CmpType::Less),
        (100, 255, CmpType::Equal),
        (117, 218, CmpType::Greater),
    ] {
        let graph = alpha_graph(&dx, 1, &[[255, 255, 255, alpha]]);
        dx.set_draw_blend_mode(BlendMode::SrcColor, param);
        for cmp_type in [CmpType::Less, CmpType::Equal, CmpType::Greater] {
            dx.set_draw_alpha_test(Some((cmp_type, 100)));
            clear(&dx, [0; 4]);
            dx.draw_graph(0, 0, &graph, true).unwrap();
            let drawn = screen(&dx).pixel(0, 0)[0] == 255;
            assert_eq!(drawn, cmp_type == passes, "{alpha} {param} {cmp_type:?}");
        }
    }
}

#[test]
fn 続けて描いても設定ごとに分けて描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(13, 1).init().unwrap();
    let graph = alpha_graph(&dx, 1, &[[200, 100, 50, 102]]);
    clear(&dx, [100, 100, 100, 255]);
    // 画面を読まずに、設定を1つずつ変えて描く。不透明度は0.4か1。
    let draw = |x, trans| dx.draw_graph(x, 0, &graph, trans).unwrap();
    draw(0, false);
    draw(1, true);
    dx.set_draw_blend_mode(BlendMode::Alpha, 255);
    draw(2, false);
    draw(3, true);
    dx.set_draw_blend_mode(BlendMode::InvSrc, 255);
    draw(4, true);
    dx.set_ignore_draw_graph_color(true);
    draw(5, true);
    dx.set_draw_alpha_test(Some((CmpType::Never, 103)));
    draw(6, true);
    dx.set_draw_alpha_test(Some((CmpType::Less, 103)));
    draw(7, true);
    dx.set_draw_alpha_test(Some((CmpType::Less, 102)));
    draw(8, true);
    dx.set_draw_alpha_test(Some((CmpType::Always, 102)));
    draw(12, true);
    dx.set_write_alpha_channel_flag(false);
    draw(9, true);
    dx.set_ignore_draw_graph_color(false);
    dx.set_draw_blend_mode(BlendMode::Add, 255);
    draw(10, true);
    dx.set_draw_blend_mode(BlendMode::Alpha, 255);
    draw(11, true);

    // アルファは、102 * 0.4 + 255 * 0.6 = 40.8 + 153で194。
    let expected = [
        [200, 100, 50, 255],
        [140, 100, 80, 194],
        [200, 100, 50, 255],
        [140, 100, 80, 194],
        // (255 - 200) * 0.4 + 60 など
        [82, 122, 142, 194],
        // 白を反転した黒。
        [60, 60, 60, 194],
        [100, 100, 100, 255],
        [60, 60, 60, 194],
        [100, 100, 100, 255],
        [60, 60, 60, 255],
        [180, 140, 120, 255],
        [140, 100, 80, 255],
        // 9と同じ色で、アルファを書き換える。
        [60, 60, 60, 194],
    ];
    common::assert_pixels(&screen(&dx), |x, _| expected[x as usize]);
}

#[test]
fn 画像の色を白とみなす() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 1).init().unwrap();
    assert!(!dx.ignore_draw_graph_color());
    let graph = opaque_graph(&dx, 2, &[[10, 20, 30, 255], [0, 0, 0, 255]]);
    dx.set_ignore_draw_graph_color(true);
    assert!(dx.ignore_draw_graph_color());
    dx.set_draw_bright(200, 100, 50);
    clear(&dx, [1, 2, 3, 4]);
    // 透過色の画素は、描かない。
    dx.draw_graph(0, 0, &graph, true).unwrap();
    common::assert_pixels(&screen(&dx), |x, _| {
        if x == 0 {
            [200, 100, 50, 255]
        } else {
            [1, 2, 3, 4]
        }
    });

    // 白とみなしてから反転するため、黒になる。
    dx.set_draw_blend_mode(BlendMode::InvSrc, 255);
    dx.draw_graph(0, 0, &graph, false).unwrap();
    common::assert_pixels(&screen(&dx), |_, _| [0, 0, 0, 255]);
}
