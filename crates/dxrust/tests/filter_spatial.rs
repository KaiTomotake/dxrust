//! 周りの画素を使うフィルターの、計算と範囲の試験。
//!
//! 期待値は、原典の`DxGraphicsFilter.cpp`、`DxGraphicsFilterD3D11.cpp`の係数と、`Shader/Windows/Direct3D11/Filter`の計算式から、
//! 画素ごとの定義どおりの和を`f64`で求める。原典と変えた点は、`docs/differences.md`の説明から求める。

#![cfg(windows)]

mod common;

use common::graph::{Rgba, base_image, clear, color, screen};
use dxrust::{
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    CompressedFormat,
    DownScaleDiv,
    DrawScreen,
    Dx,
    GaussPixelWidth,
    Graph,
    GraphColorBitDepth,
    GraphFilter,
    GraphFilterBltBlendMode,
    GraphOptions,
    Rect,
    ScreenOptions,
    TextureFormat,
    TextureImage,
    testing::{read_back_graph, read_back_graph_surface},
};

/// 実数から8ビットへの変換の、Direct3D 11の仕様の誤差(0.6段階)に、`f32`の計算の誤差を足したもの。
const U8_TOLERANCE: f64 = 0.65;
/// シェーダーの`f32`の計算の誤差。0から1の色を、最大で81画素足し合わせる。
const F32_TOLERANCE: f64 = 3e-5;
/// 線形の補間の位置は、Direct3D 11の仕様では、1画素を256に分けた細かさまでしか保証されない。
const LINEAR_ERROR: f64 = 1.0 / 256.0;

const GAUSS_WIDTHS: [(GaussPixelWidth, i32); 3] = [
    (GaussPixelWidth::Pixel8, 6),
    (GaussPixelWidth::Pixel16, 14),
    (GaussPixelWidth::Pixel32, 30),
];
const DIVS: [(DownScaleDiv, i32); 4] = [
    (DownScaleDiv::Div1, 1),
    (DownScaleDiv::Div2, 2),
    (DownScaleDiv::Div4, 4),
    (DownScaleDiv::Div8, 8),
];

/// 0から1の色。赤、緑、青、アルファの順。
type Color = [f64; 4];

/// 画素の値と、線形の補間で生じる誤差の上限。
#[derive(Clone, Copy, Default)]
struct Value {
    color: Color,
    error: Color,
}

impl Value {
    fn add(&mut self, other: Self, weight: f64) {
        for i in 0..4 {
            self.color[i] += other.color[i] * weight;
            self.error[i] += other.error[i] * weight.abs();
        }
    }

    /// 隣り合う2画素の境界を、線形に補間して読んだ値。
    fn middle(a: Self, b: Self) -> Self {
        let mut value = Self::default();
        value.add(a, 0.5);
        value.add(b, 0.5);
        for i in 0..4 {
            value.error[i] += (a.color[i] - b.color[i]).abs() * LINEAR_ERROR;
        }
        value
    }
}

#[derive(Clone)]
struct Picture {
    width: i32,
    height: i32,
    values: Vec<Value>,
}

impl Picture {
    fn new(width: i32, height: i32, value: impl Fn(i32, i32) -> Value) -> Self {
        let values = (0..width * height)
            .map(|i| value(i % width, i / width))
            .collect();
        Self {
            width,
            height,
            values,
        }
    }

    fn colors(width: i32, height: i32, color: impl Fn(i32, i32) -> Color) -> Self {
        Self::new(width, height, |x, y| Value {
            color: color(x, y),
            error: [0.0; 4],
        })
    }

    /// 外側は、最も近い端の画素とみなす。
    fn get(&self, x: i32, y: i32) -> Value {
        let (x, y) = (x.clamp(0, self.width - 1), y.clamp(0, self.height - 1));
        self.values[(y * self.width + x) as usize]
    }

    fn crop(&self, rect: Rect) -> Self {
        Self::new(rect.width() as i32, rect.height() as i32, |x, y| {
            self.get(rect.left + x, rect.top + y)
        })
    }

    fn of_graph(dx: &Dx, graph: &Graph) -> Self {
        let image = read_back_graph_surface(dx, graph, 0, 0).unwrap();
        let (width, height) = (image.width() as i32, image.height() as i32);
        Self::colors(width, height, |x, y| {
            let ColorF { r, g, b, a } = image.get_pixel_f(x, y).unwrap();
            [r, g, b, a].map(f64::from)
        })
    }

    fn image(&self, color_data: ColorData) -> BaseImage {
        let (width, height) = (self.width as u32, self.height as u32);
        let mut image = BaseImage::new(width, height, color_data).unwrap();
        for y in 0..self.height {
            for x in 0..self.width {
                let [r, g, b, a] = self.get(x, y).color.map(|value| value as f32);
                image.set_pixel_f(x, y, ColorF::new(r, g, b, a)).unwrap();
            }
        }
        image
    }

    fn graph(&self, dx: &Dx, color_data: ColorData) -> Graph {
        dx.create_graph(&self.image(color_data), &GraphOptions::default())
            .unwrap()
    }
}

/// `actual`の全体を、`expected`と比べる。`tolerance`は、線形の補間のほかの誤差の上限。
#[track_caller]
fn assert_close(actual: &Picture, expected: &Picture, tolerance: f64, name: &str) {
    assert_eq!(
        (actual.width, actual.height),
        (expected.width, expected.height)
    );
    for y in 0..expected.height {
        for x in 0..expected.width {
            let Value { color, error } = expected.get(x, y);
            let actual = actual.get(x, y).color;
            for i in 0..4 {
                let difference = (actual[i] - color[i]).abs();
                assert!(
                    difference <= tolerance + error[i],
                    "{name} 画素({x}, {y}) {actual:?} {color:?} 差{difference}"
                );
            }
        }
    }
}

fn channels(num: u8, channel_type: ChannelType) -> ColorData {
    ChannelFormat::new(num, channel_type).unwrap().into()
}

fn f32_format() -> ColorData {
    channels(4, ChannelType::F32)
}

fn init() -> Dx {
    common::builder().graph_mode(40, 30).init().unwrap()
}

/// 隣の画素と関係のない、8ビットの整数で表せる色。
fn noise(x: i32, y: i32) -> Rgba {
    let mut state = (x as u32)
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add((y as u32).wrapping_mul(0x85EB_CA6B))
        .wrapping_add(12345);
    for _ in 0..3 {
        state ^= state >> 15;
        state = state.wrapping_mul(0x2C1B_3C6D);
        state ^= state >> 12;
    }
    state.to_le_bytes()
}

fn unit(pixel: Rgba) -> Color {
    pixel.map(|value| f64::from(value) / 255.0)
}

fn noise_picture(width: i32, height: i32) -> Picture {
    Picture::colors(width, height, |x, y| unit(noise(x, y)))
}

/// 空の、アルファを持つ小数の画像。描画先にはできない。
fn plain(dx: &Dx, width: i32, height: i32) -> Graph {
    Picture::colors(width, height, |_, _| BACK).graph(dx, f32_format())
}

/// 書き込まない画素の色。
const BACK: Color = [0.125, 0.25, 0.5, 0.75];

fn gauss(pixel_width: GaussPixelWidth, param: u32) -> GraphFilter {
    GraphFilter::Gauss { pixel_width, param }
}

/// `source`の全体に`filter`を掛け、`width`×`height`の画像の左上に書き込んだ結果。
fn apply(dx: &Dx, source: &Picture, width: i32, height: i32, filter: &GraphFilter) -> Picture {
    let source = source.graph(dx, f32_format());
    let dest = plain(dx, width, height);
    dx.graph_filter_blt(&source, &dest, filter).unwrap();
    Picture::of_graph(dx, &dest)
}

/// 中央からの距離が`i`の組の重み`exp(-i^2 / (2 * param / 100))`を、合計が1になるようにしたもの。
/// 組は、中央の画素と、そこから外側へ2画素ずつ。
fn blur_axis(get: impl Fn(i32) -> Value, reach: i32, param: u32) -> Value {
    let weight = |pair: i32| {
        if pair == 0 {
            1.0
        } else {
            (-f64::from(pair * pair) * 50.0 / f64::from(param)).exp()
        }
    };
    let total: f64 = (-reach / 2..=reach / 2).map(weight).sum();
    let mut value = Value::default();
    value.add(get(0), weight(0) / total);
    for pair in 1..=reach / 2 {
        for sign in [-1, 1] {
            let middle = Value::middle(get(sign * (2 * pair - 1)), get(sign * 2 * pair));
            value.add(middle, weight(pair) / total);
        }
    }
    value
}

fn blurred(source: &Picture, reach: i32, param: u32) -> Picture {
    let Picture { width, height, .. } = *source;
    let horizontal = Picture::new(width, height, |x, y| {
        blur_axis(|i| source.get(x + i, y), reach, param)
    });
    Picture::new(width, height, |x, y| {
        blur_axis(|i| horizontal.get(x, y + i), reach, param)
    })
}

/// `div`×`div`画素の平均。
fn averaged(source: &Picture, div: i32) -> Picture {
    Picture::new(source.width / div, source.height / div, |x, y| {
        let mut value = Value::default();
        for i in 0..div * div {
            let mut pixel = source.get(x * div + i % div, y * div + i / div);
            // 2×2画素ずつ線形に補間する。縦と横のそれぞれの誤差は、色の差(最大で1)に比例する。
            if div > 1 {
                pixel.error = [LINEAR_ERROR * 2.0; 4];
            }
            value.add(pixel, 1.0 / f64::from(div * div));
        }
        value
    })
}

/// 3次の畳み込み(a = -1)の、距離`x`の重み。
fn cubic(x: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        x.powi(3) - 2.0 * x.powi(2) + 1.0
    } else if x < 2.0 {
        -x.powi(3) + 5.0 * x.powi(2) - 8.0 * x + 4.0
    } else {
        0.0
    }
}

fn lanczos3(x: f64) -> f64 {
    let sinc = |x: f64| {
        let x = x * std::f64::consts::PI;
        if x == 0.0 { 1.0 } else { x.sin() / x }
    };
    if x.abs() < 3.0 {
        sinc(x) * sinc(x / 3.0)
    } else {
        0.0
    }
}

/// `source`の`rect`を`width`×`height`にした結果。重みは、合計が1になるようにする。
fn scaled(source: &Picture, rect: Rect, (width, height): (i32, i32), kernel: Kernel) -> Picture {
    let axis = |index: i32, size: i32, start: i32, length: u32| {
        let position =
            f64::from(start) + (f64::from(index) + 0.5) * f64::from(length) / f64::from(size) - 0.5;
        let first = position.floor() as i32 - 2;
        let weights = (first..first + 6).map(move |i| (i, kernel(f64::from(i) - position)));
        let total: f64 = weights.clone().map(|(_, weight)| weight).sum();
        weights
            .map(|(i, weight)| (i, weight / total))
            .collect::<Vec<_>>()
    };
    Picture::new(width, height, |x, y| {
        let mut value = Value::default();
        for (j, vertical) in axis(y, height, rect.top, rect.height()) {
            for &(i, horizontal) in &axis(x, width, rect.left, rect.width()) {
                value.add(source.get(i, j), vertical * horizontal);
            }
        }
        value
    })
}

/// 距離から重みを求める関数。
type Kernel = fn(f64) -> f64;

/// 拡大と縮小のフィルターと、その重み。
fn scale_filters(width: u32, height: u32) -> [(GraphFilter, Kernel); 2] {
    [
        (GraphFilter::BicubicScale { width, height }, cubic),
        (GraphFilter::Lanczos3Scale { width, height }, lanczos3),
    ]
}

/// 距離`d`と色の差`c`の画素に、重み`exp(-d^2 / 2048) * exp(-8 * c^2)`を掛けた、縦横9画素の平均。
fn bilateral(source: &Picture, premul_alpha: bool) -> Picture {
    // 平均する色。ないとみなす画素では`None`。
    let surface = |x, y| {
        let [r, g, b, a] = source.get(x, y).color;
        if !premul_alpha {
            Some([r, g, b])
        } else if a < 0.001 {
            None
        } else {
            Some([r, g, b].map(|value| value / a))
        }
    };
    Picture::colors(source.width, source.height, |x, y| {
        let alpha = source.get(x, y).color[3];
        let Some(center) = surface(x, y) else {
            return [0.0, 0.0, 0.0, alpha];
        };
        let (mut sum, mut total) = ([0.0; 3], 0.0);
        for j in -4..=4 {
            for i in -4..=4 {
                let Some(color) = surface(x + i, y + j) else {
                    continue;
                };
                let square: f64 = (0..3).map(|k| (color[k] - center[k]).powi(2)).sum();
                let weight = (-f64::from(i * i + j * j) / 2048.0 - 8.0 * square).exp();
                total += weight;
                for k in 0..3 {
                    sum[k] += color[k] * weight;
                }
            }
        }
        let scale = if premul_alpha { alpha } else { 1.0 };
        let [r, g, b] = sum.map(|value| value / total * scale);
        [r, g, b, alpha]
    })
}

#[test]
fn ガウスのぼかしは係数どおりの平均になる() {
    let _lock = common::lock();
    let dx = init();
    let source = noise_picture(37, 21);
    for (pixel_width, reach) in GAUSS_WIDTHS {
        for param in [1, 100, 777, 6400, u32::MAX] {
            let actual = apply(&dx, &source, 37, 21, &gauss(pixel_width, param));
            let expected = blurred(&source, reach, param);
            let name = format!("{pixel_width:?} {param}");
            assert_close(&actual, &expected, F32_TOLERANCE, &name);
        }
        // 0では、ぼかさない。
        let actual = apply(&dx, &source, 37, 21, &gauss(pixel_width, 0));
        assert_close(&actual, &source, F32_TOLERANCE, "0");
    }
}

#[test]
fn ガウスのぼかしは点を決まった範囲に広げる() {
    let _lock = common::lock();
    let dx = init();
    for (pixel_width, reach) in GAUSS_WIDTHS {
        let source = Picture::colors(71, 71, |x, y| [f64::from((x, y) == (35, 35)); 4]);
        let actual = apply(&dx, &source, 71, 71, &gauss(pixel_width, u32::MAX));
        // とても強いぼかしでは、組の重みがすべて等しくなり、中央の画素だけが2倍になる。
        let weight = |distance: i32| match distance.abs() {
            0 => 1.0,
            distance if distance <= reach => 0.5,
            _ => 0.0,
        };
        let total = f64::from(reach + 1);
        for y in 0..71 {
            for x in 0..71 {
                let expected = weight(x - 35) * weight(y - 35) / (total * total);
                // 1つの軸の線形の補間の誤差は、値の128分の1まで。
                let error = expected * 2.0 / 127.0 + 1e-6;
                for value in actual.get(x, y).color {
                    assert!(
                        (value - expected).abs() <= error,
                        "{pixel_width:?} ({x}, {y}) {value} {expected}"
                    );
                }
            }
        }
    }
}

#[test]
fn 縮小は正方形の範囲の平均になる() {
    let _lock = common::lock();
    let dx = init();
    // 余った右と下の画素は使わない。
    for (width, height) in [(32, 24), (31, 23), (17, 9)] {
        let source = noise_picture(width, height);
        for (div, value) in DIVS {
            let expected = averaged(&source, value);
            let actual = apply(&dx, &source, width, height, &GraphFilter::DownScale { div });
            let name = format!("{div:?} {width}×{height}");
            let rect = Rect::new(0, 0, expected.width, expected.height);
            assert_close(&actual.crop(rect), &expected, F32_TOLERANCE, &name);
            // 結果の外側には書き込まない。
            for y in 0..height {
                for x in 0..width {
                    if !rect.contains_point((x, y)) {
                        assert_eq!(actual.get(x, y).color, BACK, "{name} ({x}, {y})");
                    }
                }
            }
        }
    }
}

#[test]
fn バイラテラルは色の近い画素だけを平均する() {
    let _lock = common::lock();
    let dx = init();
    // 差が小さい画素と大きい画素が混ざる。
    let source = Picture::colors(23, 19, |x, y| {
        let base = if x < 11 { 0.1 } else { 0.8 };
        let [r, g, b, a] = unit(noise(x, y));
        [base + r * 0.15, 0.9 - base + g * 0.3, b, a]
    });
    let filter = GraphFilter::BilateralBlur {
        premul_alpha: false,
    };
    let actual = apply(&dx, &source, 23, 19, &filter);
    assert_close(
        &actual,
        &bilateral(&source, false),
        F32_TOLERANCE,
        "通常の画像",
    );

    // 乗算済みアルファでは、透明な画素の色を使わない。
    let premul = Picture::colors(23, 19, |x, y| {
        let [r, g, b, a] = source.get(x, y).color;
        match (x + y) % 5 {
            0 => [0.0; 4],
            1 => [0.0005, 0.0, 0.0004, 0.0009],
            _ => [r * a, g * a, b * a, a],
        }
    });
    let filter = GraphFilter::BilateralBlur { premul_alpha: true };
    let actual = apply(&dx, &premul, 23, 19, &filter);
    // 色をアルファで割り、最後に掛ける計算の分だけ、誤差が増える。
    let tolerance = F32_TOLERANCE * 2.0;
    assert_close(
        &actual,
        &bilateral(&premul, true),
        tolerance,
        "乗算済みアルファ",
    );
}

#[test]
fn 双3次とランチョスは係数どおりに拡大と縮小をする() {
    let _lock = common::lock();
    let dx = init();
    let source = noise_picture(13, 11);
    let all = Rect::new(0, 0, 13, 11);
    // 拡大、縮小、同じ大きさ、縦と横で違う倍率、最も小さい大きさ。
    for (width, height) in [(39, 25), (26, 22), (7, 5), (13, 11), (40, 3), (1, 1)] {
        for (filter, kernel) in scale_filters(width as u32, height as u32) {
            let actual = apply(&dx, &source, 40, 30, &filter);
            let expected = scaled(&source, all, (width, height), kernel);
            let name = format!("{filter:?}");
            let rect = Rect::new(0, 0, width, height);
            // 画素の中心と重なる位置を1万分の1画素ずらすので、隣の画素が、その分だけ混ざる。
            let tolerance = match filter {
                GraphFilter::Lanczos3Scale { .. } => 5e-4,
                _ => F32_TOLERANCE,
            };
            assert_close(&actual.crop(rect), &expected, tolerance, &name);
            for y in 0..30 {
                for x in 0..40 {
                    if !rect.contains_point((x, y)) {
                        assert_eq!(actual.get(x, y).color, BACK, "{name} ({x}, {y})");
                    }
                }
            }
        }
    }
    // 重みの合計は1なので、平らな画像は変わらない。負の重みがあるので、0から1の範囲を超える値ができる。
    let flat = Picture::colors(9, 9, |_, _| [0.3, 0.6, 0.9, 1.0]);
    let edge = Picture::colors(9, 9, |x, _| [f64::from(u8::from(x > 4)); 4]);
    for (filter, _) in scale_filters(31, 23) {
        let actual = apply(&dx, &flat, 31, 23, &filter);
        let expected = Picture::colors(31, 23, |_, _| [0.3, 0.6, 0.9, 1.0]);
        assert_close(&actual, &expected, F32_TOLERANCE, "平らな画像");
        let actual = apply(&dx, &edge, 31, 23, &filter);
        let values = || actual.values.iter().map(|value| value.color[0]);
        assert!(values().any(|value| value > 1.05), "{filter:?}");
        assert!(values().any(|value| value < -0.05), "{filter:?}");
    }
}

/// 周りの画素を使い、カメラを使わないフィルター。大きさを変えるものは除く。
fn same_size_filters() -> Vec<GraphFilter> {
    let mut filters: Vec<_> = GAUSS_WIDTHS
        .into_iter()
        .map(|(pixel_width, _)| gauss(pixel_width, 900))
        .collect();
    filters.push(GraphFilter::BilateralBlur {
        premul_alpha: false,
    });
    filters
}

#[test]
fn 指定した範囲の結果は全体の結果の一部と同じになる() {
    let _lock = common::lock();
    let dx = init();
    let source = noise_picture(37, 21);
    let graph = source.graph(&dx, f32_format());
    for filter in same_size_filters() {
        let whole = apply(&dx, &source, 37, 21, &filter);
        // 元の画像の内側、左上、右下、はみ出す範囲、書き込み先からはみ出す位置。
        for (rect, (x, y)) in [
            (Rect::new(9, 8, 20, 13), (2, 3)),
            (Rect::new(0, 0, 5, 4), (0, 0)),
            (Rect::new(30, 17, 37, 21), (1, 1)),
            (Rect::new(-3, -2, 50, 40), (0, 0)),
            (Rect::new(10, 5, 30, 20), (-4, -6)),
            (Rect::new(0, 0, 30, 20), (12, 9)),
        ] {
            let dest = plain(&dx, 16, 12);
            dx.graph_filter_rect_blt(&graph, rect, &dest, x, y, &filter)
                .unwrap();
            let expected = Picture::colors(16, 12, |dest_x, dest_y| {
                let (from_x, from_y) = (dest_x - x + rect.left, dest_y - y + rect.top);
                let used = rect.contains_point((from_x, from_y))
                    && Rect::new(0, 0, 37, 21).contains_point((from_x, from_y));
                if used {
                    whole.get(from_x, from_y).color
                } else {
                    BACK
                }
            });
            // 補間の位置の誤差も、同じになる。
            let name = format!("{filter:?} {rect:?}");
            assert_close(
                &Picture::of_graph(&dx, &dest),
                &expected,
                F32_TOLERANCE,
                &name,
            );
        }
    }
}

#[test]
fn 縮小は指定した範囲の左上から区切る() {
    let _lock = common::lock();
    let dx = init();
    let source = noise_picture(37, 21);
    let graph = source.graph(&dx, f32_format());
    for (div, value) in DIVS {
        for (rect, position) in [
            (Rect::new(3, 1, 36, 20), (1, 2)),
            (Rect::new(-5, -9, 37, 21), (0, 0)),
            (Rect::new(-16, -8, 21, 13), (0, 0)),
            (Rect::new(1, 2, 60, 50), (-1, -1)),
            (Rect::new(0, 0, 37, 21), (12, 10)),
            // 1つの組にも満たない。
            (Rect::new(4, 4, 11, 11), (3, 3)),
            (Rect::new(36, 20, 60, 60), (3, 3)),
        ] {
            let dest = plain(&dx, 16, 12);
            let (x, y) = position;
            dx.graph_filter_rect_blt(&graph, rect, &dest, x, y, &GraphFilter::DownScale { div })
                .unwrap();
            let expected = Picture::new(16, 12, |dest_x, dest_y| {
                let (left, top) = (
                    rect.left + (dest_x - x) * value,
                    rect.top + (dest_y - y) * value,
                );
                let block = Rect::new(left, top, left + value, top + value);
                if rect.contains_rect(block) && Rect::new(0, 0, 37, 21).contains_rect(block) {
                    averaged(&source.crop(block), value).get(0, 0)
                } else {
                    Value {
                        color: BACK,
                        error: [0.0; 4],
                    }
                }
            });
            let name = format!("{div:?} {rect:?}");
            assert_close(
                &Picture::of_graph(&dx, &dest),
                &expected,
                F32_TOLERANCE,
                &name,
            );
        }
    }
}

#[test]
fn 拡大と縮小は指定した範囲を指定した位置に書き込む() {
    let _lock = common::lock();
    let dx = init();
    let source = noise_picture(17, 13);
    let graph = source.graph(&dx, f32_format());
    for ((width, height), rect, (x, y)) in [
        ((20, 15), Rect::new(4, 3, 11, 9), (2, 1)),
        // 画像の外に当たる画素には書き込まない。
        ((24, 18), Rect::new(-4, -3, 20, 15), (0, 0)),
        ((9, 7), Rect::new(-10, -10, 25, 25), (3, 2)),
        // 書き込み先からはみ出す。
        ((30, 20), Rect::new(2, 2, 12, 12), (-7, -5)),
        ((30, 20), Rect::new(2, 2, 12, 12), (15, 10)),
    ] {
        for (filter, kernel) in scale_filters(width as u32, height as u32) {
            let dest = plain(&dx, 28, 20);
            dx.graph_filter_rect_blt(&graph, rect, &dest, x, y, &filter)
                .unwrap();
            let result = scaled(&source, rect, (width, height), kernel);
            let inside = |index: i32, size: i32, start: i32, length: u32, source_size: i32| {
                let center = f64::from(start)
                    + (f64::from(index) + 0.5) * f64::from(length) / f64::from(size);
                (0..size).contains(&index) && (0.0..f64::from(source_size)).contains(&center)
            };
            let expected = Picture::colors(28, 20, |dest_x, dest_y| {
                let (i, j) = (dest_x - x, dest_y - y);
                if inside(i, width, rect.left, rect.width(), 17)
                    && inside(j, height, rect.top, rect.height(), 13)
                {
                    result.get(i, j).color
                } else {
                    BACK
                }
            });
            let name = format!("{filter:?} {rect:?}");
            let actual = Picture::of_graph(&dx, &dest);
            assert_close(&actual, &expected, 5e-4, &name);
        }
    }
}

#[test]
fn 極端な範囲と大きさでも失敗しない() {
    let _lock = common::lock();
    let dx = init();
    let flat = Picture::colors(8, 8, |_, _| [0.25, 0.5, 0.75, 1.0]);
    let graph = flat.graph(&dx, f32_format());
    let (min, max) = (i32::MIN, i32::MAX);
    let mut filters = same_size_filters();
    filters.extend(DIVS.map(|(div, _)| GraphFilter::DownScale { div }));
    for size in [1, 8, u32::MAX] {
        filters.extend(scale_filters(size, size).map(|(filter, _)| filter));
    }
    for filter in filters {
        for rect in [
            Rect::new(min, min, max, max),
            Rect::new(0, 0, max, max),
            Rect::new(min, min, 0, 0),
            Rect::new(max - 1, max - 1, max, max),
            Rect::new(0, 0, 8, 8),
            Rect::new(3, 3, 4, 4),
        ] {
            for (x, y) in [(0, 0), (min, min), (max, max), (-3, 5)] {
                let dest = plain(&dx, 8, 8);
                dx.graph_filter_rect_blt(&graph, rect, &dest, x, y, &filter)
                    .unwrap();
                // 平らな画像なので、書き込んだ画素は元の色になる。
                for value in Picture::of_graph(&dx, &dest).values {
                    let near = |expected: Color| {
                        (0..4).all(|i| (value.color[i] - expected[i]).abs() < 1e-5)
                    };
                    assert!(
                        near(BACK) || near([0.25, 0.5, 0.75, 1.0]),
                        "{filter:?} {rect:?} {:?}",
                        value.color
                    );
                }
            }
        }
    }
    // 1画素への縮小と、大きな拡大の一部。
    let read = |rect: Rect, filter: &GraphFilter| {
        let dest = plain(&dx, 1, 1);
        dx.graph_filter_rect_blt(&graph, rect, &dest, 0, 0, filter)
            .unwrap();
        Picture::of_graph(&dx, &dest).get(0, 0).color
    };
    for (filter, _) in scale_filters(1, 1) {
        assert_ne!(read(Rect::new(0, 0, 8, 8), &filter), BACK);
        // 中心が、画像の外の(8, 8)に当たる。
        assert_eq!(read(Rect::new(0, 0, 16, 16), &filter), BACK);
        // 中心が、画像の左上の角に当たる。
        assert_ne!(read(Rect::new(-5, -5, 5, 5), &filter), BACK);
    }
    for (filter, _) in scale_filters(u32::MAX, u32::MAX) {
        assert_ne!(read(Rect::new(0, 0, 8, 8), &filter), BACK);
    }
}

#[test]
fn 分割した画像では隣の画像の色が混ざらない() {
    let _lock = common::lock();
    let dx = init();
    // 分割した画像の外側には、とても明るい色を置く。
    let area = Rect::new(11, 7, 30, 22);
    let inside = noise_picture(19, 15);
    let texture = Picture::colors(41, 33, |x, y| {
        if area.contains_point((x, y)) {
            inside.get(x - area.left, y - area.top).color
        } else {
            [100.0, -100.0, 50.0, 30.0]
        }
    });
    let source = texture.graph(&dx, f32_format());
    let part = dx
        .derivation_graph(&source, Rect::new(11, 7, 30, 22))
        .unwrap();
    let mut filters = same_size_filters();
    filters.extend(DIVS.map(|(div, _)| GraphFilter::DownScale { div }));
    filters.extend(scale_filters(31, 21).map(|(filter, _)| filter));
    filters.extend(scale_filters(5, 6).map(|(filter, _)| filter));
    for filter in filters {
        let expected = apply(&dx, &inside, 32, 24, &filter);
        let dest = plain(&dx, 32, 24);
        dx.graph_filter_blt(&part, &dest, &filter).unwrap();
        let name = format!("{filter:?}");
        // テクスチャの大きさが違うと、補間の位置の誤差が変わる。
        let tolerance = match filter {
            GraphFilter::Gauss { .. } => LINEAR_ERROR * 4.0,
            GraphFilter::DownScale { .. } => LINEAR_ERROR * 4.0,
            _ => 5e-4,
        };
        assert_close(&Picture::of_graph(&dx, &dest), &expected, tolerance, &name);

        // 書き込み先も分割した画像なら、その内側だけに書き込む。
        let sheet = plain(&dx, 50, 40);
        let dest = dx
            .derivation_graph(&sheet, Rect::new(6, 5, 38, 29))
            .unwrap();
        dx.graph_filter_blt(&part, &dest, &filter).unwrap();
        let actual = Picture::of_graph(&dx, &sheet);
        assert_close(
            &actual.crop(Rect::new(6, 5, 38, 29)),
            &expected,
            tolerance,
            &name,
        );
        for y in 0..40 {
            for x in 0..50 {
                if !Rect::new(6, 5, 38, 29).contains_point((x, y)) {
                    assert_eq!(actual.get(x, y).color, BACK, "{name} ({x}, {y})");
                }
            }
        }
    }
}

#[test]
fn 分割した画像の一部を指定しても全体の結果の一部と同じになる() {
    let _lock = common::lock();
    let dx = init();
    let source = noise_picture(80, 80);
    let area = Rect::new(4, 5, 78, 77);
    let graph = source.graph(&dx, f32_format());
    let part = dx.derivation_graph(&graph, area).unwrap();
    // 同じ内容の、分割していない画像。
    let whole = source.crop(area).graph(&dx, f32_format());
    let mut filters = same_size_filters();
    filters.extend(scale_filters(31, 21).map(|(filter, _)| filter));
    filters.extend(scale_filters(7, 6).map(|(filter, _)| filter));
    for filter in filters {
        // 使う画素がすべて画像の内側にある範囲、端に近い範囲、はみ出す範囲。
        for (rect, (x, y)) in [
            (Rect::new(33, 34, 45, 43), (0, 0)),
            (Rect::new(33, 34, 45, 43), (-3, -2)),
            (Rect::new(33, 34, 45, 43), (7, 9)),
            (Rect::new(2, 1, 9, 8), (0, 0)),
            (Rect::new(-3, -4, 9, 8), (0, 0)),
            (Rect::new(66, 65, 80, 90), (0, 0)),
        ] {
            let run = |graph: &Graph| {
                let dest = plain(&dx, 16, 12);
                dx.graph_filter_rect_blt(graph, rect, &dest, x, y, &filter)
                    .unwrap();
                Picture::of_graph(&dx, &dest)
            };
            let tolerance = match filter {
                GraphFilter::Gauss { .. } => LINEAR_ERROR * 4.0,
                _ => 5e-4,
            };
            let name = format!("{filter:?} {rect:?} ({x}, {y})");
            assert_close(&run(&part), &run(&whole), tolerance, &name);
        }
    }
}

#[test]
fn 縮小の八ビットの結果は書き込み先によらず四捨五入する() {
    let _lock = common::lock();
    let dx = init();
    // 16画素の合計が172で、平均は10.75になる。
    // 2×2画素の組の中は同じ色にして、線形の補間の誤差の影響をなくす。
    let pixel = |x: i32, y: i32| [if x % 4 < 2 && y % 4 < 2 { 10 } else { 11 }; 4];
    let source = Picture::colors(8, 8, |x, y| unit(pixel(x, y)));
    let filter = GraphFilter::DownScale {
        div: DownScaleDiv::Div4,
    };
    let other = source.graph(&dx, ColorData::ARGB8);
    let same = source.graph(&dx, ColorData::ARGB8);
    let dest = source.graph(&dx, ColorData::ARGB8);
    dx.graph_filter_blt(&other, &dest, &filter).unwrap();
    dx.graph_filter(&same, &filter).unwrap();
    for graph in [&dest, &same] {
        let image = read_back_graph(&dx, graph, 0).unwrap();
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            assert_eq!(image.pixel(x, y), [11; 4]);
        }
    }
}

#[test]
fn とても広い範囲も中心の画素に縮小できる() {
    let _lock = common::lock();
    let dx = init();
    // 分割した画像では、作業用のテクスチャを使う。
    let source = noise_picture(24, 24);
    let graph = source.graph(&dx, f32_format());
    let area = Rect::new(4, 4, 12, 12);
    let part = dx.derivation_graph(&graph, area).unwrap();
    let inside = source.crop(area);
    let max = i32::MAX;
    for (rect, center) in [
        // 中心が(3.5, 4.5)になる。
        (Rect::new(-max + 7, -max + 9, max, max), (3, 4)),
        (Rect::new(-1_000_000, -3, 1_000_007, 12), (3, 4)),
        (Rect::new(i32::MIN + 1, 0, max, 9), (0, 4)),
    ] {
        for (filter, kernel) in scale_filters(1, 1) {
            for (graph, source) in [(&graph, &source), (&part, &inside)] {
                let dest = plain(&dx, 1, 1);
                dx.graph_filter_rect_blt(graph, rect, &dest, 0, 0, &filter)
                    .unwrap();
                // 中心の位置だけで決まるので、1画素の範囲と同じになる。`i32::MIN + 1`からの範囲の中心は、画像の左端になる。
                let x = if rect.left == i32::MIN + 1 { -0.5 } else { 0.0 };
                let (center_x, center_y) = (f64::from(center.0) + x, f64::from(center.1));
                let mut expected = Value::default();
                let (mut total, first) = (0.0, (center_x.floor() as i32, center.1));
                for j in -3..=3 {
                    for i in -3..=4 {
                        let (i, j) = (first.0 + i, first.1 + j);
                        let weight =
                            kernel(f64::from(i) - center_x) * kernel(f64::from(j) - center_y);
                        expected.add(source.get(i, j), weight);
                        total += weight;
                    }
                }
                expected.color = expected.color.map(|value| value / total);
                let expected = Picture::new(1, 1, |_, _| expected);
                let name = format!("{filter:?} {rect:?}");
                assert_close(&Picture::of_graph(&dx, &dest), &expected, 5e-4, &name);
            }
        }
    }
}

#[test]
fn 同じ画像に書き込める() {
    let _lock = common::lock();
    let dx = init();
    let source = noise_picture(24, 16);
    // 描画先にできない画像と、できる画像。
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            alpha_channel: true,
            channel_format: ChannelFormat::new(4, ChannelType::F32).unwrap(),
            ..Default::default()
        }),
        ..Default::default()
    };
    for options in [GraphOptions::default(), options] {
        let create = || {
            dx.create_graph(&source.image(f32_format()), &options)
                .unwrap()
        };
        let mut filters = same_size_filters();
        filters.extend(scale_filters(24, 16).map(|(filter, _)| filter));
        filters.extend(scale_filters(10, 9).map(|(filter, _)| filter));
        for filter in filters {
            let graph = create();
            // 混ぜる設定は、同じ画像では使わない。
            dx.set_graph_filter_blt_blend_mode(GraphFilterBltBlendMode::Alpha);
            dx.graph_filter(&graph, &filter).unwrap();
            dx.set_graph_filter_blt_blend_mode(GraphFilterBltBlendMode::NoBlend);
            let result = apply(&dx, &source, 24, 16, &filter);
            // 大きさを変えるフィルターでは、結果の外側に元の画素が残る。
            let expected = Picture::colors(24, 16, |x, y| match result.get(x, y).color {
                BACK => source.get(x, y).color,
                color => color,
            });
            let name = format!("{filter:?}");
            assert_close(
                &Picture::of_graph(&dx, &graph),
                &expected,
                F32_TOLERANCE,
                &name,
            );
        }
        // 縮小では、元の範囲を透明な黒にしてから書き込む。
        for (div, value) in DIVS {
            let filter = GraphFilter::DownScale { div };
            let graph = create();
            dx.graph_filter(&graph, &filter).unwrap();
            let small = averaged(&source, value);
            let expected = Picture::new(24, 16, |x, y| {
                if x < small.width && y < small.height {
                    small.get(x, y)
                } else {
                    Value::default()
                }
            });
            assert_close(
                &Picture::of_graph(&dx, &graph),
                &expected,
                F32_TOLERANCE,
                "縮小",
            );

            // 範囲を指定すると、その内側だけを消す。割り切れずに余る画素と、はみ出す範囲も含む。
            let graph = create();
            let rect = Rect::new(7, 3, 24 + 5, 16);
            dx.graph_filter_rect_blt(&graph, rect, &graph, 1, 2, &filter)
                .unwrap();
            let cleared = Rect::new(7, 3, 24, 16);
            let small = averaged(&source.crop(cleared), value);
            let expected = Picture::new(24, 16, |x, y| {
                if Rect::new(1, 2, 1 + small.width, 2 + small.height).contains_point((x, y)) {
                    small.get(x - 1, y - 2)
                } else if cleared.contains_point((x, y)) {
                    Value::default()
                } else {
                    source.get(x, y)
                }
            });
            assert_close(
                &Picture::of_graph(&dx, &graph),
                &expected,
                F32_TOLERANCE,
                &format!("縮小 範囲 {div:?}"),
            );
        }
        // 書き込む画素が1つもなければ、消さない。
        let filter = GraphFilter::DownScale {
            div: DownScaleDiv::Div4,
        };
        let graph = create();
        let before = Picture::of_graph(&dx, &graph);
        for (rect, x, y) in [
            (Rect::new(0, 0, 24, 16), 24, 0),
            (Rect::new(0, 0, 24, 16), 0, -4),
            (Rect::new(5, 5, 8, 16), 0, 0),
            (Rect::new(21, 0, 30, 16), 0, 0),
        ] {
            dx.graph_filter_rect_blt(&graph, rect, &graph, x, y, &filter)
                .unwrap();
        }
        assert_close(&Picture::of_graph(&dx, &graph), &before, 0.0, "外側");

        // 分割した画像では、その範囲だけを消す。
        let area = Rect::new(7, 3, 20, 14);
        let part = dx.derivation_graph(&graph, area).unwrap();
        dx.graph_filter(&part, &filter).unwrap();
        let small = averaged(&source.crop(area), 4);
        let expected = Picture::new(24, 16, |x, y| {
            if !area.contains_point((x, y)) {
                source.get(x, y)
            } else if x - 7 < small.width && y - 3 < small.height {
                small.get(x - 7, y - 3)
            } else {
                Value::default()
            }
        });
        assert_close(
            &Picture::of_graph(&dx, &graph),
            &expected,
            F32_TOLERANCE,
            "分割した画像",
        );

        // 同じテクスチャの別の範囲なら、元の範囲を消さない。
        let graph = create();
        let left = dx
            .derivation_graph(&graph, Rect::new(0, 0, 12, 16))
            .unwrap();
        let right = dx
            .derivation_graph(&graph, Rect::new(12, 0, 24, 16))
            .unwrap();
        let filter = GraphFilter::DownScale {
            div: DownScaleDiv::Div2,
        };
        dx.graph_filter_blt(&left, &right, &filter).unwrap();
        let small = averaged(&source.crop(Rect::new(0, 0, 12, 16)), 2);
        let expected = Picture::new(24, 16, |x, y| {
            if (12..18).contains(&x) && y < 8 {
                small.get(x - 12, y)
            } else {
                source.get(x, y)
            }
        });
        assert_close(
            &Picture::of_graph(&dx, &graph),
            &expected,
            F32_TOLERANCE,
            "別の範囲",
        );
    }
}

#[test]
fn 最後の結果だけを書き込み先と混ぜる() {
    let _lock = common::lock();
    let dx = init();
    dx.set_graph_filter_blt_blend_mode(GraphFilterBltBlendMode::Alpha);
    let source = noise_picture(24, 16);
    let mut filters = same_size_filters();
    filters.extend(DIVS.map(|(div, _)| GraphFilter::DownScale { div }));
    filters.extend(scale_filters(20, 14).map(|(filter, _)| filter));
    for filter in filters {
        dx.set_graph_filter_blt_blend_mode(GraphFilterBltBlendMode::NoBlend);
        let result = apply(&dx, &source, 24, 16, &filter);
        dx.set_graph_filter_blt_blend_mode(GraphFilterBltBlendMode::Alpha);
        let actual = apply(&dx, &source, 24, 16, &filter);
        for y in 0..16 {
            for x in 0..24 {
                let (top, actual) = (result.get(x, y).color, actual.get(x, y).color);
                for i in 0..3 {
                    let expected = if top == BACK {
                        BACK[i]
                    } else {
                        top[i] * top[3] + BACK[i] * (1.0 - top[3])
                    };
                    let difference = (actual[i] - expected).abs();
                    assert!(
                        difference < 1e-5,
                        "{filter:?} ({x}, {y}) {actual:?} {expected}"
                    );
                }
            }
        }
    }
}

#[test]
fn 八ビットの画像と裏画面でも誤差が積み重ならない() {
    let _lock = common::lock();
    let dx = init();
    let source = noise_picture(40, 30);
    // 16ビットの途中の値への変換の誤差は、8ビットの0.01段階に満たない。
    let compare = |actual: &Picture, expected: &Picture, name: &str| {
        let expected = Picture::new(40, 30, |x, y| {
            let mut value = expected.get(x, y);
            value.color = value.color.map(|value| value.clamp(0.0, 1.0));
            value
        });
        assert_close(actual, &expected, U8_TOLERANCE / 255.0, name);
    };
    let mut cases = vec![(
        GraphFilter::BilateralBlur {
            premul_alpha: false,
        },
        bilateral(&source, false),
    )];
    for (pixel_width, reach) in GAUSS_WIDTHS {
        cases.push((gauss(pixel_width, 2000), blurred(&source, reach, 2000)));
    }
    for (filter, kernel) in scale_filters(40, 30) {
        cases.push((
            filter,
            scaled(&source, Rect::new(0, 0, 40, 30), (40, 30), kernel),
        ));
    }
    let graph = source.graph(&dx, ColorData::ARGB8);
    for (filter, expected) in &cases {
        let name = format!("{filter:?}");
        let dest = source.graph(&dx, ColorData::ARGB8);
        dx.graph_filter_blt(&graph, &dest, filter).unwrap();
        compare(&Picture::of_graph(&dx, &dest), expected, &name);
        clear(&dx, [1, 2, 3, 4]);
        dx.graph_filter_blt(&graph, DrawScreen::Back, filter)
            .unwrap();
        let image = screen(&dx);
        let actual = Picture::colors(40, 30, |x, y| unit(image.pixel(x as u32, y as u32)));
        // 裏画面のアルファは、ほかの試験で確かめている形式に従うので、色だけを比べる。
        let expected = Picture::new(40, 30, |x, y| {
            let mut value = expected.get(x, y);
            value.color[3] = actual.get(x, y).color[3];
            value
        });
        compare(&actual, &expected, &name);
    }
}

#[test]
fn いろいろな形式の画像から読める() {
    let _lock = common::lock();
    let dx = init();
    let flat = [51, 102, 204, 255];
    let image = |color_data| base_image(color_data, 16, &[flat; 256]);
    let mut sources = Vec::new();
    for channel_type in [
        ChannelType::U8,
        ChannelType::U16,
        ChannelType::F16,
        ChannelType::F32,
    ] {
        let graph = dx
            .create_graph(&image(channels(4, channel_type)), &GraphOptions::default())
            .unwrap();
        sources.push((format!("{channel_type:?}"), graph, 0.01));
    }
    let options = GraphOptions {
        color_bit_depth: GraphColorBitDepth::Bit16,
        ..Default::default()
    };
    let graph = dx.create_graph(&image(ColorData::XRGB8), &options).unwrap();
    // 5ビットの1段階。
    sources.push(("16ビット".into(), graph, 1.0 / 31.0));
    let mut filters = same_size_filters();
    filters.extend(DIVS.map(|(div, _)| GraphFilter::DownScale { div }));
    filters.extend(scale_filters(16, 16).map(|(filter, _)| filter));
    for (name, graph, tolerance) in &sources {
        // 分割した画像では、作業用のテクスチャに写す。
        let part = dx.derivation_graph(graph, Rect::new(3, 3, 11, 11)).unwrap();
        for filter in &filters {
            for graph in [graph, &part] {
                let dest = plain(&dx, 16, 16);
                dx.graph_filter_blt(graph, &dest, filter).unwrap();
                let actual = Picture::of_graph(&dx, &dest).get(0, 0).color;
                for (actual, expected) in actual.into_iter().zip(unit(flat)) {
                    let difference = (actual - expected).abs();
                    assert!(
                        difference <= *tolerance,
                        "{name} {filter:?} {actual} {expected}"
                    );
                }
            }
        }
    }
    // 小数の画像では、途中の値も0から1の範囲に収めない。
    let bright = Picture::colors(12, 12, |_, _| [-3.0, 7.5, 2.0, 1.5]);
    for channel_type in [ChannelType::F16, ChannelType::F32] {
        let graph = bright.graph(&dx, channels(4, channel_type));
        let part = dx
            .derivation_graph(&graph, Rect::new(2, 2, 10, 10))
            .unwrap();
        for filter in &filters {
            let dest = plain(&dx, 16, 16);
            dx.graph_filter_blt(&part, &dest, filter).unwrap();
            let actual = Picture::of_graph(&dx, &dest).crop(Rect::new(0, 0, 1, 1));
            let name = format!("{channel_type:?} {filter:?}");
            assert_close(&actual, &bright.crop(Rect::new(0, 0, 1, 1)), 0.01, &name);
        }
        // 元の画像に書き込むときも同じ。
        for (div, value) in DIVS {
            let graph = bright.graph(&dx, channels(4, channel_type));
            dx.graph_filter(&graph, &GraphFilter::DownScale { div })
                .unwrap();
            let expected = Picture::colors(12, 12, |x, y| {
                if x < 12 / value && y < 12 / value {
                    [-3.0, 7.5, 2.0, 1.5]
                } else {
                    [0.0; 4]
                }
            });
            let name = format!("{channel_type:?} {div:?}");
            assert_close(&Picture::of_graph(&dx, &graph), &expected, 0.01, &name);
        }
    }
}

#[test]
fn 最も大きいミップマップだけを読み結果のミップマップを作り直す() {
    let _lock = common::lock();
    let dx = init();
    // 小さいミップマップは、最も大きい画像の平均とは違う色にする。
    let source = noise_picture(32, 32);
    let mut data: Vec<_> = (0..32 * 32).flat_map(|i| noise(i % 32, i / 32)).collect();
    for size in [16, 8, 4, 2, 1] {
        data.extend([255, 0, 255, 0].repeat(size * size));
    }
    let format = channels(4, ChannelType::U8).into();
    let image = TextureImage::new(format, 32, 32, 6, false, data).unwrap();
    let graph = dx.create_graph(&image, &GraphOptions::default()).unwrap();
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(6));
    let filters = [
        GraphFilter::DownScale {
            div: DownScaleDiv::Div8,
        },
        GraphFilter::BicubicScale {
            width: 4,
            height: 4,
        },
        GraphFilter::Lanczos3Scale {
            width: 4,
            height: 4,
        },
    ];
    for filter in filters {
        let expected = apply(&dx, &source, 4, 4, &filter);
        let dest = plain(&dx, 4, 4);
        dx.graph_filter_blt(&graph, &dest, &filter).unwrap();
        let name = format!("{filter:?}");
        let tolerance = match filter {
            // 2つの結果の、線形の補間の誤差。
            GraphFilter::DownScale { .. } => LINEAR_ERROR * 4.0,
            _ => 1e-4,
        };
        assert_close(&Picture::of_graph(&dx, &dest), &expected, tolerance, &name);
    }
    let white = Picture::colors(32, 32, |_, _| [1.0; 4]).graph(&dx, ColorData::ARGB8);
    dx.graph_filter_blt(&white, &graph, &gauss(GaussPixelWidth::Pixel8, 100))
        .unwrap();
    let small = read_back_graph(&dx, &graph, 3).unwrap();
    common::assert_pixels(&small, |_, _| [255; 4]);
}

#[test]
fn 圧縮形式と描画の設定に影響されない() {
    let _lock = common::lock();
    let dx = init();
    // 2つの色が等しいDXT1のブロックは、全体がその色になる。赤の最大値は31、緑は63、青は31。
    let mut data = Vec::new();
    for _ in 0..4 {
        data.extend([0xE0, 0x07, 0xE0, 0x07, 0, 0, 0, 0]);
    }
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let image = TextureImage::new(format, 8, 8, 1, false, data).unwrap();
    let graph = dx.create_graph(&image, &GraphOptions::default()).unwrap();
    let part = dx.derivation_graph(&graph, Rect::new(2, 2, 7, 7)).unwrap();
    // 描画の設定は、フィルターに影響しない。
    dx.set_draw_area(Rect::new(0, 0, 1, 1));
    dx.set_draw_bright(10, 20, 30);
    for filter in [
        gauss(GaussPixelWidth::Pixel16, 500),
        GraphFilter::BilateralBlur {
            premul_alpha: false,
        },
        GraphFilter::BicubicScale {
            width: 9,
            height: 9,
        },
    ] {
        for source in [&graph, &part] {
            let dest = dx.make_screen(4, 4, true).unwrap();
            dx.fill_graph(&dest, color([1, 2, 3, 4])).unwrap();
            dx.graph_filter_blt(source, &dest, &filter).unwrap();
            let actual = read_back_graph(&dx, &dest, 0).unwrap();
            common::assert_pixels(&actual, |_, _| [0, 255, 0, 255]);
        }
    }
}
