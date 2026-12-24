//! 文字列の描画の試験。
//!
//! 字形の画像と大きさには、`font.rs`の試験で確かめた関数の結果を使う。文字の位置と、画素の色は、原典の式から求める。

mod common;

use common::{
    font::WideFont,
    graph::{Rgba, alpha_graph, clear, color, rgba, screen},
};
use dxrust::{
    BaseImage,
    BaseImageRef,
    BlendMode,
    CharSet,
    CmpType,
    ColorData,
    ColorF,
    ColorU8,
    CoreError,
    DrawMode,
    DrawScreen,
    Dx,
    Error,
    Font,
    FontDrawType,
    FontOptions,
    FontType,
    GraphColorBitDepth,
    GraphicsError,
    ImageData,
    Matrix,
    Palette,
    Rect,
    RotaStringOptions,
    StringColor,
    Vector,
    WriteZMode,
    check_font_name,
    testing::{self, Image},
};

/// 試験に使うフォント。GitHubの`windows-latest`にあるもの。
const ARIAL: &str = "Arial";
const GOTHIC: &str = "MS Gothic";

const BACKGROUND: Rgba = [40, 90, 200, 255];
const BODY: Rgba = [250, 180, 20, 255];
const EDGE: Rgba = [10, 230, 120, 255];

const SCREEN: (u32, u32) = (320, 240);

fn init() -> Dx {
    common::builder().init().unwrap()
}

/// 使うフォントがあることを確かめる。なければ、別のフォントで試験しないように失敗させる。
fn options(name: &str, size: u32) -> FontOptions {
    assert!(check_font_name(name, None).unwrap(), "{name}がない");
    FontOptions {
        name: Some(name.into()),
        size,
        ..Default::default()
    }
}

/// 縁のない、2段階のフォント。
fn plain_font(dx: &Dx, size: u32) -> Font {
    dx.create_font_to_handle(&options(GOTHIC, size)).unwrap()
}

/// 縁のある、滑らかなフォント。
fn edge_font(dx: &Dx, size: u32) -> Font {
    dx.create_font_to_handle(&FontOptions {
        font_type: FontType::AntiAliasing4x4,
        edge_size: 2,
        ..options(GOTHIC, size)
    })
    .unwrap()
}

fn colors() -> (ColorU8, ColorU8) {
    (color(BODY), color(EDGE))
}

/// 位置の決まった字形。位置は、横書きにしたときの、文字列の左上からの距離。
struct Placed {
    x: i64,
    y: i64,
    body: BaseImage,
    /// 縁のないフォントでは、すべて透明になる。
    edge: BaseImage,
}

impl Placed {
    /// `(x, y)`が、字形の画像の中にあるか。
    fn contains(&self, [x, y]: [f64; 2]) -> bool {
        let (x, y) = (x - self.x as f64, y - self.y as f64);
        (0.0..f64::from(self.body.width())).contains(&x)
            && (0.0..f64::from(self.body.height())).contains(&y)
    }
}

/// 文字を並べる。文字の組ごとの調整がないフォントで使う。
fn place(dx: &Dx, font: &Font, text: &str) -> Vec<Placed> {
    let space = i64::from(dx.font_space_to_handle(font).unwrap());
    let line_space = i64::from(dx.font_line_space_to_handle(font).unwrap());
    let (mut position, mut line) = (0, 0);
    let mut placed = Vec::new();
    for ch in text.chars() {
        if ch == '\n' {
            position = 0;
            line += line_space;
            continue;
        }
        let ch = ch.to_string();
        let info = dx.font_char_info(font, &ch).unwrap();
        if info.size_x > 0 {
            let new_image = || BaseImage::new(info.size_x, info.size_y, ColorData::ARGB8).unwrap();
            let (mut body, mut edge) = (new_image(), new_image());
            dx.font_base_image_blt_to_handle(
                -info.draw_x,
                -info.draw_y,
                &ch,
                &mut body,
                Some(&mut edge),
                font,
                false,
            )
            .unwrap();
            placed.push(Placed {
                x: position + i64::from(info.draw_x),
                y: line + i64::from(info.draw_y),
                body,
                edge,
            });
        }
        position += i64::from(info.next_char_x) + space;
    }
    placed
}

/// 縦書きの、最初の行の右端のX座標。
///
/// 原典の`FontHeight - FontAddHeight / 2 * 2`に当たる。`FontHeight`は必ず偶数で、行間は`FontHeight - FontAddHeight`なので、
/// 行間を偶数に切り上げた値になる。
fn line_right(dx: &Dx, font: &Font) -> f64 {
    let line_space = dx.font_line_space_to_handle(font).unwrap();
    f64::from(line_space + line_space % 2)
}

/// 色を1回重ねるごとの、誤差の上限。
///
/// Direct3Dのブレンドは、描画先と同じ8ビットの精度で計算してよい。描く色と描画先の色に、それぞれ係数を掛けた値の
/// 丸めの誤差は、0.6段階までである。
const BLEND_ERROR: f64 = 1.2;

/// 線形補間した画像では、描く色とアルファにも、0.6段階までの誤差が加わる。
const BILINEAR_ERROR: f64 = 2.4;

/// 描く前の色に、色を順に重ねた結果。
struct Pixel {
    color: [f64; 3],
    /// 重ねた回数。1回ごとに、Direct3Dの丸めの誤差が加わる。
    count: u32,
}

impl Pixel {
    fn new(background: Rgba) -> Self {
        Self {
            color: [0, 1, 2].map(|i| f64::from(background[i])),
            count: 0,
        }
    }

    /// `new`のアルファを掛けた`alpha`(0から1)で混ぜる。0なら何も変わらない。
    fn blend(&mut self, new: Rgba, alpha: f64) {
        let alpha = alpha * f64::from(new[3]) / 255.0;
        if alpha > 0.0 {
            for (old, new) in self.color.iter_mut().zip(new) {
                *old += (f64::from(new) - *old) * alpha;
            }
            self.count += 1;
        }
    }

    #[track_caller]
    fn check(&self, actual: Rgba, error: f64, message: impl std::fmt::Display) {
        let error = error * f64::from(self.count) + 1e-3;
        for (actual, expected) in actual.iter().zip(self.color) {
            assert!(
                (f64::from(*actual) - expected).abs() <= error,
                "{message}: {actual}と{expected}"
            );
        }
    }
}

/// 画素の境目に近いとみなす距離。頂点の位置は1/256画素に丸められるので、0.4倍までの縮小なら、ずれはこれより小さい。
const NEAR: f64 = 0.01;

/// 字形の`(x, y)`の位置の、本体と縁の濃さ。`None`なら、画素の境目に近く、どちらの画素になるか決まらない。
fn nearest(glyph: &Placed, [x, y]: [f64; 2]) -> Option<[u8; 2]> {
    let near = |value: f64| (value - value.round()).abs() < NEAR;
    let (x, y) = (x - glyph.x as f64, y - glyph.y as f64);
    let (width, height) = (
        f64::from(glyph.body.width()),
        f64::from(glyph.body.height()),
    );
    if x < -NEAR || y < -NEAR || x > width + NEAR || y > height + NEAR {
        return Some([0; 2]);
    }
    if near(x) || near(y) {
        return None;
    }
    Some([&glyph.body, &glyph.edge].map(|image| {
        image
            .get_pixel(x.floor() as i32, y.floor() as i32)
            .map_or(0, |color| color.a)
    }))
}

/// 画面を、字形を並べて求めた色と比べる。
///
/// `to_local`は、画面の座標を、横書きにしたときの文字列の座標に戻す関数。
#[track_caller]
fn check_image(
    image: &Image,
    placed: &[Placed],
    to_local: impl Fn(f64, f64) -> [f64; 2],
    (body, edge): (Rgba, Rgba),
) {
    let (mut drawn, mut inside, mut skipped) = (0, 0, 0);
    for y in 0..image.height {
        for x in 0..image.width {
            let local = to_local(f64::from(x) + 0.5, f64::from(y) + 0.5);
            let samples: Option<Vec<_>> = placed.iter().map(|g| nearest(g, local)).collect();
            let Some(samples) = samples else {
                skipped += 1;
                continue;
            };
            inside += u32::from(placed.iter().any(|glyph| glyph.contains(local)));
            let mut pixel = Pixel::new(BACKGROUND);
            for [body_alpha, edge_alpha] in samples {
                pixel.blend(edge, f64::from(edge_alpha) / 255.0);
                pixel.blend(body, f64::from(body_alpha) / 255.0);
            }
            pixel.check(image.pixel(x, y), BLEND_ERROR, format_args!("({x}, {y})"));
            drawn += u32::from(pixel.count > 0);
        }
    }
    assert!(drawn > 50, "描かれた画素が少なすぎる: {drawn}");
    assert!(skipped * 10 < inside, "比べない画素が多すぎる: {skipped}");
}

/// `draw`を呼んだ後の画面を返す。
#[track_caller]
fn draw(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACKGROUND);
    draw().unwrap();
    screen(dx)
}

#[track_caller]
fn assert_same(actual: &Image, expected: &Image, name: &str) {
    assert!(is_drawn(expected), "{name}: 何も描かれていない");
    for y in 0..expected.height {
        for x in 0..expected.width {
            assert_eq!(
                actual.pixel(x, y),
                expected.pixel(x, y),
                "{name}: ({x}, {y})"
            );
        }
    }
}

fn is_drawn(image: &Image) -> bool {
    image.pixels.iter().any(|pixel| *pixel != BACKGROUND)
}

fn is_invalid_argument(result: Result<impl Sized, Error>, expected: &str) -> bool {
    matches!(
        result,
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) if name == expected
    )
}

#[test]
fn 等倍で描く() {
    let _lock = common::lock();
    let dx = init();
    let kinds = [
        (GOTHIC, FontType::Normal, 0, false),
        (GOTHIC, FontType::Normal, 1, false),
        (GOTHIC, FontType::AntiAliasing, 0, true),
        (GOTHIC, FontType::AntiAliasing4x4, 2, false),
        (ARIAL, FontType::AntiAliasing8x8, 0, true),
        (ARIAL, FontType::Normal, 3, true),
    ];
    for (name, font_type, edge_size, adjust_size) in kinds {
        for cache_color_bit_depth in [GraphColorBitDepth::Bit16, GraphColorBitDepth::Bit32] {
            let font = dx
                .create_font_to_handle(&FontOptions {
                    font_type,
                    edge_size,
                    adjust_size,
                    cache_color_bit_depth,
                    ..options(name, 30)
                })
                .unwrap();
            // 空白、改行、行の頭の空白を含める。
            let text = "bg 8M\n#k";
            let placed = place(&dx, &font, text);
            for (x, y) in [(20, 30), (-9, -5), (295, 225)] {
                let image = draw(&dx, || {
                    dx.draw_string_to_handle(x, y, text, colors(), &font)
                });
                let (x, y) = (f64::from(x), f64::from(y));
                check_image(&image, &placed, |px, py| [px - x, py - y], (BODY, EDGE));
            }
        }
    }
}

#[test]
fn 字間と行間を使う() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 20);
    for (space, line_space) in [(7, 45), (-6, 5), (0, -30)] {
        dx.set_font_space_to_handle(&font, space).unwrap();
        dx.set_font_line_space_to_handle(&font, line_space).unwrap();
        let placed = place(&dx, &font, "AB C\n\nDE");
        let image = draw(&dx, || {
            dx.draw_string_to_handle(30, 100, "AB C\n\nDE", colors(), &font)
        });
        check_image(&image, &placed, |x, y| [x - 30.0, y - 100.0], (BODY, EDGE));
    }
}

#[test]
fn 改行を無視する() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 24);
    let expected = draw(&dx, || {
        dx.draw_string_to_handle(5, 5, "ABC", colors(), &font)
    });
    dx.set_font_ignore_lf_flag(true);
    let image = draw(&dx, || {
        dx.draw_string_to_handle(5, 5, "A\nB\nC", colors(), &font)
    });
    assert_same(&image, &expected, "改行を無視");
}

#[test]
fn 縦書きで描く() {
    let _lock = common::lock();
    let dx = init();
    for (font, name) in [
        (plain_font(&dx, 24), "2段階"),
        (edge_font(&dx, 24), "縁"),
        (
            dx.create_font_to_handle(&options(ARIAL, 31)).unwrap(),
            "高さの補正",
        ),
    ] {
        let text = "Fg 2\nPL";
        let placed = place(&dx, &font, text);
        let right = line_right(&dx, &font);
        let to_local = |x: f64, y: f64| [y - 40.0, 100.0 + right - x];
        let image = draw(&dx, || {
            dx.draw_v_string_to_handle(100, 40, text, colors(), &font)
        });
        check_image(&image, &placed, to_local, (BODY, EDGE));
        // 小数でも、行は左へ進む。
        let image_f = draw(&dx, || {
            dx.draw_v_string_f_to_handle(100.0, 40.0, text, colors(), &font)
        });
        assert_same(&image_f, &image, name);
    }
}

#[test]
fn 拡大して描く() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 24);
    let text = "Fg\nL";
    let placed = place(&dx, &font, text);
    let right = line_right(&dx, &font);
    // 画素の中心が、字形の画素の境目に重ならない倍率にする。
    for (rate_x, rate_y) in [(3.0, 2.2), (0.8, 3.0), (-2.2, 1.0), (1.0, -1.6)] {
        let (x, y) = (150.0, 110.0);
        let image = draw(&dx, || {
            dx.draw_extend_string_to_handle(150, 110, (rate_x, rate_y), text, colors(), &font)
        });
        let to_local = |px: f64, py: f64| [(px - x) / rate_x, (py - y) / rate_y];
        check_image(&image, &placed, to_local, (BODY, EDGE));

        let image = draw(&dx, || {
            dx.draw_extend_v_string_to_handle(150, 110, (rate_x, rate_y), text, colors(), &font)
        });
        let to_local = |px: f64, py: f64| [(py - y) / rate_y, right - (px - x) / rate_x];
        check_image(&image, &placed, to_local, (BODY, EDGE));
    }
}

#[test]
fn 回転して描く() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 28);
    let text = "Fg7\nL";
    let placed = place(&dx, &font, text);
    let (cx, cy) = (31.0, 12.5);
    let (rate_x, rate_y) = (2.4, 1.6);
    for angle in [0.0, 0.4, 2.0, -1.3] {
        for vertical in [false, true] {
            let options = RotaStringOptions {
                ex_rate: (rate_x, rate_y),
                rot_center: (cx, cy),
                rot_angle: angle,
                vertical,
            };
            let image = draw(&dx, || {
                dx.draw_rota_string_to_handle(160, 120, &options, text, colors(), &font)
            });
            let to_local = |px: f64, py: f64| {
                let (dx, dy) = (px - 160.0, py - 120.0);
                // 反対に回してから、倍率で割る。
                let (sin, cos) = f64::sin_cos(angle);
                let (x, y) = (
                    (dx * cos + dy * sin) / rate_x,
                    (dy * cos - dx * sin) / rate_y,
                );
                if vertical {
                    [cx + y, cy - x]
                } else {
                    [cx + x, cy + y]
                }
            };
            check_image(&image, &placed, to_local, (BODY, EDGE));
        }
    }
}

#[test]
fn 回転の既定の設定は等倍の描画と同じ() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 24);
    let normal = draw(&dx, || {
        dx.draw_string_to_handle(50, 60, "Rota\ng", colors(), &font)
    });
    let rota = draw(&dx, || {
        let options = RotaStringOptions::default();
        dx.draw_rota_string_to_handle(50, 60, &options, "Rota\ng", colors(), &font)
    });
    assert_same(&rota, &normal, "回転");
}

/// 線形補間で描いた画面を、字形を並べて求めた色と比べる。字形の画像の外は、透明とみなす。
///
/// 補間の重みを正確に表せるように、`to_local`の結果が1/256の倍数になる位置で使う。
#[track_caller]
fn check_bilinear_image(image: &Image, placed: &[Placed], to_local: impl Fn(f64, f64) -> [f64; 2]) {
    let drawn = check_bilinear_pixels(image, placed, to_local);
    assert!(drawn > 50, "描かれた画素が少なすぎる: {drawn}");
}

/// [`check_bilinear_image`]と同じように比べて、文字が描かれるはずの画素の数を返す。0でもよい。
#[track_caller]
fn check_bilinear_pixels(
    image: &Image,
    placed: &[Placed],
    to_local: impl Fn(f64, f64) -> [f64; 2],
) -> u32 {
    let mut drawn = 0;
    for y in 0..image.height {
        for x in 0..image.width {
            let [local_x, local_y] = to_local(f64::from(x) + 0.5, f64::from(y) + 0.5);
            let mut pixel = Pixel::new(BACKGROUND);
            for glyph in placed {
                // 画像の画素の中心から見た位置。`f32`の計算の誤差は、1/256より十分に小さい。
                let round = |value: f64| (value * 256.0).round() / 256.0;
                let (u, v) = (
                    round(local_x - 0.5 - glyph.x as f64),
                    round(local_y - 0.5 - glyph.y as f64),
                );
                let sample = |image: &BaseImage| {
                    let alpha = |dx: f64, dy: f64| {
                        let (x, y) = (u.floor() + dx, v.floor() + dy);
                        let color = image.get_pixel(x as i32, y as i32);
                        color.map_or(0.0, |color| f64::from(color.a) / 255.0)
                    };
                    let (fx, fy) = (u - u.floor(), v - v.floor());
                    let top = alpha(0.0, 0.0) * (1.0 - fx) + alpha(1.0, 0.0) * fx;
                    let bottom = alpha(0.0, 1.0) * (1.0 - fx) + alpha(1.0, 1.0) * fx;
                    top * (1.0 - fy) + bottom * fy
                };
                pixel.blend(EDGE, sample(&glyph.edge));
                pixel.blend(BODY, sample(&glyph.body));
            }
            pixel.check(
                image.pixel(x, y),
                BILINEAR_ERROR,
                format_args!("({x}, {y})"),
            );
            drawn += u32::from(pixel.count > 0);
        }
    }
    drawn
}

/// 小数の座標で、線形補間して描く。
#[test]
fn 滑らかに動かす() {
    let _lock = common::lock();
    let dx = init();
    dx.set_draw_mode(DrawMode::Bilinear);
    for (font_type, edge_size) in [
        (FontType::Normal, 0),
        (FontType::AntiAliasing, 0),
        (FontType::AntiAliasing4x4, 1),
    ] {
        let font = dx
            .create_font_to_handle(&FontOptions {
                font_type,
                edge_size,
                ..options(GOTHIC, 30)
            })
            .unwrap();
        let placed = place(&dx, &font, "H8\ng");
        let right = line_right(&dx, &font);
        let image = draw(&dx, || {
            dx.draw_string_f_to_handle(20.5, 30.25, "H8\ng", colors(), &font)
        });
        check_bilinear_image(&image, &placed, |x, y| [x - 20.5, y - 30.25]);
        let image = draw(&dx, || {
            dx.draw_v_string_f_to_handle(50.5, 30.25, "H8\ng", colors(), &font)
        });
        check_bilinear_image(&image, &placed, |x, y| [y - 30.25, 50.5 + right - x]);
    }
}

/// 小数の座標と、線形補間で、変形して描く。
#[test]
fn 滑らかに変形する() {
    let _lock = common::lock();
    let dx = init();
    dx.set_draw_mode(DrawMode::Bilinear);
    let font = edge_font(&dx, 24);
    let c = colors();
    let text = "H8\ng";
    let placed = place(&dx, &font, text);
    let right = line_right(&dx, &font);
    let (x, y) = (40.25_f32, 30.25_f32);
    let horizontal = |px: f64, py: f64| [(px - 40.25) / 2.0, (py - 30.25) / 4.0];
    let vertical = |px: f64, py: f64| [(py - 30.25) / 4.0, right - (px - 40.25) / 2.0];

    let rate = (2.0, 4.0);
    let image = draw(&dx, || {
        dx.draw_extend_string_f_to_handle(x, y, rate, text, c, &font)
    });
    check_bilinear_image(&image, &placed, horizontal);
    let image = draw(&dx, || {
        dx.draw_extend_v_string_f_to_handle(x, y, rate, text, c, &font)
    });
    check_bilinear_image(&image, &placed, vertical);

    // 等倍でも、小数の座標では補間する。
    let image = draw(&dx, || {
        dx.draw_extend_string_f_to_handle(x, y, (1.0, 1.0), text, c, &font)
    });
    check_bilinear_image(&image, &placed, |px, py| [px - 40.25, py - 30.25]);
    let image = draw(&dx, || {
        dx.draw_extend_v_string_f_to_handle(x, y, (1.0, 1.0), text, c, &font)
    });
    check_bilinear_image(&image, &placed, |px, py| [py - 30.25, right - (px - 40.25)]);

    // 半回転して、右下を起点にする。
    let options = RotaStringOptions {
        ex_rate: rate,
        rot_center: (3.0, 2.0),
        rot_angle: std::f64::consts::PI,
        vertical: false,
    };
    let image = draw(&dx, || {
        dx.draw_rota_string_f_to_handle(200.25, 220.25, &options, text, c, &font)
    });
    check_bilinear_image(&image, &placed, |px, py| {
        [3.0 - (px - 200.25) / 2.0, 2.0 - (py - 220.25) / 4.0]
    });

    let (width, height) = extent(&placed);
    let (right_x, bottom_y) = (x + width as f32 * 2.0, y + height as f32 * 4.0);
    let points = [(x, y), (right_x, y), (right_x, bottom_y), (x, bottom_y)];
    let image = draw(&dx, || {
        dx.draw_modi_string_f_to_handle(points, text, c, &font, false)
    });
    check_bilinear_image(&image, &placed, |px, py| {
        let [local_x, local_y] = horizontal(px, py);
        if (0.0..width).contains(&local_x) && (0.0..height).contains(&local_y) {
            [local_x, local_y]
        } else {
            [-1000.0; 2]
        }
    });
}

/// 変換行列で拡大するときは、座標が整数でも、拡大の関数と同じように補間する。
#[test]
fn 変換行列で滑らかに拡大する() {
    let _lock = common::lock();
    let dx = init();
    dx.set_draw_mode(DrawMode::Bilinear);
    for font in [plain_font(&dx, 24), edge_font(&dx, 24)] {
        let placed = place(&dx, &font, "Ag");
        let to_local = |x: f64, y: f64| [(x - 20.0) / 4.0, (y - 24.0) / 4.0];
        let image = draw(&dx, || {
            dx.draw_extend_string_to_handle(20, 24, (4.0, 4.0), "Ag", colors(), &font)
        });
        check_bilinear_image(&image, &placed, to_local);
        dx.set_transform_to_2d(Matrix::scaling(Vector::new(4.0, 4.0, 1.0)))
            .unwrap();
        let image = draw(&dx, || {
            dx.draw_string_to_handle(5, 6, "Ag", colors(), &font)
        });
        dx.reset_transform_to_2d();
        check_bilinear_image(&image, &placed, to_local);
    }
}

/// 異方性フィルターでは、縦横の一方だけを縮小すると、隣の字形まで読む。線形補間に替えて、混ざるのを防ぐ。
#[test]
fn 異方性フィルターでも隣の字形が混ざらない() {
    let _lock = common::lock();
    let dx = init();
    dx.set_max_anisotropy(16);
    for font in [plain_font(&dx, 60), edge_font(&dx, 60)] {
        // 字形を、描く文字の周りに並べる。
        dx.draw_string_to_handle(1000, 0, "鬱驚麟M鷹麗響籠龍", colors(), &font)
            .unwrap();
        let [actual, expected] = [DrawMode::Anisotropic, DrawMode::Bilinear].map(|draw_mode| {
            dx.set_draw_mode(draw_mode);
            draw(&dx, || {
                for step in 0..10_u8 {
                    let y = 20.03 + f32::from(step) * 20.1;
                    dx.draw_extend_string_f_to_handle(20.0, y, (1.0, 0.05), "M", colors(), &font)?;
                    dx.draw_extend_string_f_to_handle(120.0, y, (2.0, 0.3), "M", colors(), &font)?;
                }
                Ok(())
            })
        });
        dx.set_draw_mode(DrawMode::Nearest);
        assert_same(&actual, &expected, "異方性フィルター");
    }
}

/// テクスチャを空にして使い直した後も、以前の字形の一部が、文字の周りに現れない。
#[test]
fn 使い直したテクスチャに以前の字形が残らない() {
    let _lock = common::lock();
    let dx = init();
    dx.set_draw_mode(DrawMode::Bilinear);
    let used = plain_font(&dx, 500);
    // テクスチャに入る数より多い、画素の多い文字で埋める。
    for ch in "鬱驚麟鷹麗響籠龍議護露鶴魔鑑鐘驢讃鱗鷲欝".chars() {
        let far = |x| dx.draw_string_f_to_handle(x, 0.4, ch, colors(), &used);
        far(1000.0).unwrap();
    }
    for ch in ["二", "三", "伊", "H", "L", "亜", "I", "宇"] {
        let placed = place(&dx, &used, ch);
        let mut drawn = 0;
        // 画面より大きい字形の、左上と右下の側を見る。
        for position in [-299.25, 0.25] {
            let image = draw(&dx, || {
                dx.draw_string_f_to_handle(position, position, ch, colors(), &used)
            });
            let position = f64::from(position);
            drawn += check_bilinear_pixels(&image, &placed, |x, y| [x - position, y - position]);
        }
        assert!(drawn > 50, "{ch}: 描かれた画素が少なすぎる: {drawn}");
    }
}

/// 文字列の、自由変形で四角形に合わせる幅と高さ。
fn extent(placed: &[Placed]) -> (f64, f64) {
    let right = placed.iter().map(|g| g.x + i64::from(g.body.width()));
    let bottom = placed.iter().map(|g| g.y + i64::from(g.body.height()));
    (right.max().unwrap() as f64, bottom.max().unwrap() as f64)
}

#[test]
fn 平行四辺形に変形する() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 24);
    // 空白は、縦書きの幅に影響しない。
    let text = "Fg \nL7Q";
    let placed = place(&dx, &font, text);
    let (length, depth) = extent(&placed);
    // 左上から、右上、左下への向き。
    let (origin, right, down) = ((60.0, 40.0), (170.0, 30.0), (20.0, 130.0));
    let points = [(60, 40), (230, 70), (250, 200), (80, 170)];
    let to_rate = |x: f64, y: f64| {
        let (x, y) = (x - origin.0, y - origin.1);
        let det = right.0 * down.1 - right.1 * down.0;
        [
            (x * down.1 - y * down.0) / det,
            (y * right.0 - x * right.1) / det,
        ]
    };
    let outside = |[u, v]: [f64; 2]| !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v);
    const FAR: [f64; 2] = [-1000.0, -1000.0];
    let image = draw(&dx, || {
        dx.draw_modi_string_to_handle(points, text, colors(), &font, false)
    });
    let to_local = |x: f64, y: f64| {
        let [u, v] = to_rate(x, y);
        if outside([u, v]) {
            FAR
        } else {
            [u * length, v * depth]
        }
    };
    // 本体と縁を重ねる順は、文字どうしが重ならなければ、結果に影響しない。
    check_image(&image, &placed, to_local, (BODY, EDGE));

    let image = draw(&dx, || {
        dx.draw_modi_string_to_handle(points, text, colors(), &font, true)
    });
    // 縦書きでは、2行目の左端から、1行目の最も右の画素までを合わせる。
    let line_space = f64::from(dx.font_line_space_to_handle(&font).unwrap());
    let top = placed.iter().map(|g| g.y).min().unwrap() as f64;
    let line_right = line_right(&dx, &font);
    let width = line_right - top + line_space;
    let to_local = |x: f64, y: f64| {
        let [u, v] = to_rate(x, y);
        if outside([u, v]) {
            FAR
        } else {
            [v * length, line_right - (u * width - line_space)]
        }
    };
    check_image(&image, &placed, to_local, (BODY, EDGE));

    let image_f = draw(&dx, || {
        let points = points.map(|(x, y)| (x as f32, y as f32));
        dx.draw_modi_string_f_to_handle(points, text, colors(), &font, true)
    });
    assert_same(&image_f, &image, "小数の座標");
}

/// 行間が負なら、縦書きの行は右に進む。最初の行の左端からを、四角形に合わせる。
#[test]
fn 負の行間の縦書きを変形する() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 24);
    let right = line_right(&dx, &font);
    dx.set_font_line_space_to_handle(&font, -40).unwrap();
    let placed = place(&dx, &font, "MM\nMM");
    let top = placed.iter().map(|glyph| glyph.y).min().unwrap() as f64;
    let (width, height) = ((right - top) as i32, extent(&placed).0 as i32);
    let points = [
        (50, 20),
        (50 + width, 20),
        (50 + width, 20 + height),
        (50, 20 + height),
    ];
    let image = draw(&dx, || {
        dx.draw_modi_string_to_handle(points, "MM\nMM", colors(), &font, true)
    });
    let to_local = |x: f64, y: f64| [y - 20.0, right - (x - 50.0)];
    check_image(&image, &placed, to_local, (BODY, EDGE));
}

#[test]
fn 台形に変形する() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 60);
    let placed = place(&dx, &font, "H口");
    let (width, height) = extent(&placed);
    let image = draw(&dx, || {
        let points = [(110, 20), (210, 20), (300, 220), (20, 220)];
        dx.draw_modi_string_to_handle(points, "H口", colors(), &font, false)
    });
    let sample = |x: f64, y: f64| {
        placed.iter().any(|glyph| {
            let (x, y) = (x as i64 - glyph.x, y as i64 - glyph.y);
            let color = glyph.body.get_pixel(x as i32, y as i32);
            color.is_ok_and(|color| color.a > 0)
        })
    };
    let (mut inside, mut outside) = (0, 0);
    for y in 0..SCREEN.1 {
        for x in 0..SCREEN.0 {
            let v = (f64::from(y) + 0.5 - 20.0) / 200.0;
            let (left, right) = (110.0 - 90.0 * v, 210.0 + 90.0 * v);
            let u = (f64::from(x) + 0.5 - left) / (right - left);
            if !(0.01..0.99).contains(&u) || !(0.01..0.99).contains(&v) {
                continue;
            }
            // 三角形に分けて近似するため、周りの1.5画素が同じ値の位置だけを比べる。
            let (local_x, local_y) = (u * width, v * height);
            let around = [-1.5, 0.0, 1.5]
                .map(|dx| [-1.5, 0.0, 1.5].map(|dy| sample(local_x + dx, local_y + dy)));
            let expected = around[1][1];
            if around.iter().flatten().any(|value| *value != expected) {
                continue;
            }
            let color = if expected { BODY } else { BACKGROUND };
            assert_eq!(image.pixel(x, y), color, "({x}, {y})");
            if expected {
                inside += 1;
            } else {
                outside += 1;
            }
        }
    }
    assert!(inside > 2000 && outside > 2000, "{inside}, {outside}");
}

#[test]
fn 自由変形では縁の上にすべての本体を重ねる() {
    let _lock = common::lock();
    let dx = init();
    let font = dx
        .create_font_to_handle(&FontOptions {
            edge_size: 4,
            ..options(GOTHIC, 24)
        })
        .unwrap();
    // 次の文字の縁が、前の文字の本体に重なる字間にする。
    dx.set_font_space_to_handle(&font, -12).unwrap();
    let placed = place(&dx, &font, "MM");
    let (width, height) = extent(&placed);
    let points = [(0.0, 0.0), (width, 0.0), (width, height), (0.0, height)];
    let points = points.map(|(x, y)| (x as f32 + 30.0, y as f32 + 30.0));
    let modi = draw(&dx, || {
        dx.draw_modi_string_f_to_handle(points, "MM", colors(), &font, false)
    });
    let normal = draw(&dx, || {
        dx.draw_string_to_handle(30, 30, "MM", colors(), &font)
    });
    let mut covered = 0;
    for y in 0..SCREEN.1 {
        for x in 0..SCREEN.0 {
            let local = [f64::from(x) - 29.5, f64::from(y) - 29.5];
            let samples = [0, 1].map(|i| nearest(&placed[i], local).unwrap());
            let outside = local[0] < 0.0 || local[1] < 0.0 || local[1] > height || local[0] > width;
            let bodies = samples.map(|sample| sample[0] > 0);
            let edges = samples.map(|sample| sample[1] > 0);
            let expected = match (bodies, edges) {
                _ if outside => BACKGROUND,
                ([false, false], [false, false]) => BACKGROUND,
                ([false, false], _) => EDGE,
                _ => BODY,
            };
            assert_eq!(modi.pixel(x, y), expected, "({x}, {y})");
            if bodies == [true, false] && edges[1] {
                // ほかの描き方では、次の文字の縁が上になる。
                assert_eq!(normal.pixel(x, y), EDGE, "({x}, {y})");
                covered += 1;
            }
        }
    }
    assert!(covered > 5, "{covered}");
}

#[test]
fn 見えない文字列では何も描かない() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 24);
    let points = [(10, 10), (100, 10), (100, 100), (10, 100)];
    for text in ["", " ", "\n", " \n　\n"] {
        for vertical in [false, true] {
            let image = draw(&dx, || {
                dx.draw_modi_string_to_handle(points, text, colors(), &font, vertical)
            });
            assert!(!is_drawn(&image), "{text:?}");
        }
        let image = draw(&dx, || {
            dx.draw_string_to_handle(10, 10, text, colors(), &font)?;
            dx.draw_v_string_to_handle(10, 10, text, colors(), &font)
        });
        assert!(!is_drawn(&image), "{text:?}");
    }
    // 大きさのない四角形と、0倍の拡大も、失敗にしない。
    let image = draw(&dx, || {
        dx.draw_modi_string_to_handle([(10, 10); 4], "A", colors(), &font, false)?;
        dx.draw_extend_string_to_handle(10, 10, (0.0, 1.0), "A", colors(), &font)
    });
    assert!(!is_drawn(&image));
}

#[test]
fn 数値を描く() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 24);
    let text = |text: &str| {
        draw(&dx, || {
            dx.draw_string_to_handle(7, 9, text, colors(), &font)
        })
    };
    for (num, radix, expected) in [(-305, 10, "-305"), (-1, 16, "ffffffff"), (5, 2, "101")] {
        let image = draw(&dx, || {
            dx.draw_number_to_i_to_handle(7, 9, num, radix, colors(), &font)
        });
        assert_same(&image, &text(expected), expected);
        let image = draw(&dx, || {
            dx.draw_number_plus_to_i_to_handle(7, 9, "数", num, radix, colors(), &font)
        });
        assert_same(&image, &text(&format!("数={expected}")), expected);
    }
    for (num, length, expected) in [(-4.37561, 3, "-4.376"), (2.0, 0, "2")] {
        let image = draw(&dx, || {
            dx.draw_number_to_f_to_handle(7, 9, num, length, colors(), &font)
        });
        assert_same(&image, &text(expected), expected);
        let image = draw(&dx, || {
            dx.draw_number_plus_to_f_to_handle(7, 9, "数", num, length, colors(), &font)
        });
        assert_same(&image, &text(&format!("数={expected}")), expected);
    }
    for radix in [0, 1, 37] {
        assert!(is_invalid_argument(
            dx.draw_number_to_i(0, 0, 1, radix, colors()),
            "radix"
        ));
        assert!(is_invalid_argument(
            dx.draw_number_plus_to_i(0, 0, "", 1, radix, colors()),
            "radix"
        ));
    }
}

#[test]
fn 書式を付けた値を描く() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 24);
    let expected = draw(&dx, || {
        dx.draw_string_to_handle(3, 4, "x=007", colors(), &font)
    });
    let image = draw(&dx, || {
        dx.draw_string_to_handle(3, 4, format_args!("x={:03}", 7), colors(), &font)
    });
    assert_same(&image, &expected, "format_args");
    let image = draw(&dx, || {
        dx.draw_string_to_handle(3, 4, String::from("x=007"), colors(), &font)
    });
    assert_same(&image, &expected, "String");

    struct Broken;
    impl std::fmt::Display for Broken {
        fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            Err(std::fmt::Error)
        }
    }
    let result = dx.draw_string_to_handle(3, 4, Broken, colors(), &font);
    assert!(is_invalid_argument(result, "text"));
}

/// 文字列への変換の中で、文字列を描く関数を呼んでも、二重の借用にならない。
#[test]
fn 文字列への変換の中で描く() {
    struct Nested<'a>(&'a Dx, &'a Font);
    impl std::fmt::Display for Nested<'_> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            let Self(dx, font) = self;
            dx.draw_string_to_handle(100, 4, "B", colors(), font)
                .unwrap();
            dx.printf_dx("").unwrap();
            f.write_str("A")
        }
    }
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 24);
    let expected = draw(&dx, || {
        dx.draw_string_to_handle(100, 4, "B", colors(), &font)?;
        dx.draw_string_to_handle(3, 4, "A", colors(), &font)
    });
    let image = draw(&dx, || {
        dx.draw_string_to_handle(3, 4, Nested(&dx, &font), colors(), &font)
    });
    assert_same(&image, &expected, "入れ子");
}

#[test]
fn 文字列への変換の中で変えた設定も使う() {
    struct Dark<'a>(&'a Dx);
    impl std::fmt::Display for Dark<'_> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            self.0.set_draw_bright(100, 50, 25);
            f.write_str("A")
        }
    }
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 24);
    let image = draw(&dx, || {
        dx.draw_string_to_handle(3, 4, Dark(&dx), colors(), &font)
    });
    let expected = draw(&dx, || dx.draw_string_to_handle(3, 4, "A", colors(), &font));
    assert_same(&image, &expected, "輝度");
}

type DrawFn<'a> = Box<dyn Fn() -> Result<(), Error> + 'a>;

/// 描画する関数の組。名前、既定のフォントの整数版、小数版、フォントを渡す整数版、小数版の順。
type Variants<'a> = (&'a str, [DrawFn<'a>; 4]);

/// 似た関数が、どれも同じ結果になることを確かめる。フォントを渡す整数版は、ほかの試験で画素まで確かめている。
#[test]
fn 関数の種類によらず同じ位置に描く() {
    let _lock = common::lock();
    let dx = &init();
    let state = FontOptions {
        font_type: FontType::AntiAliasing,
        edge_size: 1,
        ..options(GOTHIC, 26)
    };
    dx.set_default_font_state(&state).unwrap();
    let font = &dx.create_font_to_handle(&state).unwrap();
    let text = "Ag\n3";
    let c = colors();
    let rate = (1.7, 2.2);
    let rota = &RotaStringOptions {
        ex_rate: rate,
        rot_center: (5.0, 8.0),
        rot_angle: 0.7,
        vertical: true,
    };
    let points = [(20, 10), (200, 40), (190, 170), (40, 150)];
    let points_f = points.map(|(x, y)| (x as f32, y as f32));
    let all: Vec<Variants<'_>> = vec![
        (
            "draw_string",
            [
                Box::new(|| dx.draw_string(60, 50, text, c)),
                Box::new(|| dx.draw_string_f(60.0, 50.0, text, c)),
                Box::new(|| dx.draw_string_to_handle(60, 50, text, c, font)),
                Box::new(|| dx.draw_string_f_to_handle(60.0, 50.0, text, c, font)),
            ],
        ),
        (
            "draw_v_string",
            [
                Box::new(|| dx.draw_v_string(60, 50, text, c)),
                Box::new(|| dx.draw_v_string_f(60.0, 50.0, text, c)),
                Box::new(|| dx.draw_v_string_to_handle(60, 50, text, c, font)),
                Box::new(|| dx.draw_v_string_f_to_handle(60.0, 50.0, text, c, font)),
            ],
        ),
        (
            "draw_extend_string",
            [
                Box::new(|| dx.draw_extend_string(60, 50, rate, text, c)),
                Box::new(|| dx.draw_extend_string_f(60.0, 50.0, rate, text, c)),
                Box::new(|| dx.draw_extend_string_to_handle(60, 50, rate, text, c, font)),
                Box::new(|| dx.draw_extend_string_f_to_handle(60.0, 50.0, rate, text, c, font)),
            ],
        ),
        (
            "draw_extend_v_string",
            [
                Box::new(|| dx.draw_extend_v_string(60, 50, rate, text, c)),
                Box::new(|| dx.draw_extend_v_string_f(60.0, 50.0, rate, text, c)),
                Box::new(|| dx.draw_extend_v_string_to_handle(60, 50, rate, text, c, font)),
                Box::new(|| dx.draw_extend_v_string_f_to_handle(60.0, 50.0, rate, text, c, font)),
            ],
        ),
        (
            "draw_rota_string",
            [
                Box::new(|| dx.draw_rota_string(60, 50, rota, text, c)),
                Box::new(|| dx.draw_rota_string_f(60.0, 50.0, rota, text, c)),
                Box::new(|| dx.draw_rota_string_to_handle(60, 50, rota, text, c, font)),
                Box::new(|| dx.draw_rota_string_f_to_handle(60.0, 50.0, rota, text, c, font)),
            ],
        ),
        (
            "draw_modi_string",
            [
                Box::new(|| dx.draw_modi_string(points, text, c, true)),
                Box::new(|| dx.draw_modi_string_f(points_f, text, c, true)),
                Box::new(|| dx.draw_modi_string_to_handle(points, text, c, font, true)),
                Box::new(|| dx.draw_modi_string_f_to_handle(points_f, text, c, font, true)),
            ],
        ),
    ];
    for (name, functions) in &all {
        let images = functions.each_ref().map(|function| draw(dx, function));
        for image in &images[1..] {
            assert_same(image, &images[0], name);
        }
    }

    let numbers: [[DrawFn<'_>; 2]; 4] = [
        [
            Box::new(|| dx.draw_number_to_i(9, 8, 77, 8, c)),
            Box::new(|| dx.draw_number_to_i_to_handle(9, 8, 77, 8, c, font)),
        ],
        [
            Box::new(|| dx.draw_number_to_f(9, 8, 7.75, 1, c)),
            Box::new(|| dx.draw_number_to_f_to_handle(9, 8, 7.75, 1, c, font)),
        ],
        [
            Box::new(|| dx.draw_number_plus_to_i(9, 8, "a", 77, 8, c)),
            Box::new(|| dx.draw_number_plus_to_i_to_handle(9, 8, "a", 77, 8, c, font)),
        ],
        [
            Box::new(|| dx.draw_number_plus_to_f(9, 8, "a", 7.75, 1, c)),
            Box::new(|| dx.draw_number_plus_to_f_to_handle(9, 8, "a", 7.75, 1, c, font)),
        ],
    ];
    for (i, functions) in numbers.iter().enumerate() {
        let images = functions.each_ref().map(|function| draw(dx, function));
        assert_same(&images[0], &images[1], &format!("数値{i}"));
    }
}

#[test]
fn 色を省略すると縁は黒になる() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 24);
    let expected = draw(&dx, || {
        let colors = StringColor {
            body: color(BODY),
            edge: ColorU8::new(0, 0, 0, 255),
        };
        dx.draw_string_to_handle(5, 5, "A", colors, &font)
    });
    let image = draw(&dx, || {
        dx.draw_string_to_handle(5, 5, "A", color(BODY), &font)
    });
    assert_same(&image, &expected, "黒い縁");
}

#[test]
fn 本体と縁の色のアルファは不透明度になる() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 24);
    let placed = place(&dx, &font, "A7");
    let with_alpha = |[r, g, b, _]: Rgba, a: u8| [r, g, b, a];
    for (body_alpha, edge_alpha) in [(255, 102), (153, 255), (51, 0)] {
        let (body, edge) = (with_alpha(BODY, body_alpha), with_alpha(EDGE, edge_alpha));
        let image = draw(&dx, || {
            dx.draw_string_to_handle(15, 25, "A7", (color(body), color(edge)), &font)
        });
        check_image(&image, &placed, |x, y| [x - 15.0, y - 25.0], (body, edge));
    }
}

/// 自由変形で四角形に合わせる範囲を、空白と改行がある文字列で確かめる。
#[test]
fn 空白と改行を含む文字列を変形する() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 30);
    let points = [(10, 10), (211, 10), (211, 203), (10, 203)];
    let modi = |text: &str, vertical| {
        draw(&dx, || {
            dx.draw_modi_string_to_handle(points, text, colors(), &font, vertical)
        })
    };
    // 行の並ぶ向きの範囲に、末尾の、見える文字がない行は含めない。
    assert_same(&modi("MM\n ", false), &modi("MM", false), "空白の行");
    assert_same(&modi("MM\n", false), &modi("MM", false), "末尾の改行");
    for text in ["MM\n", "MM\n\n", "MM\n "] {
        assert_same(&modi(text, true), &modi("MM", true), "縦書きの空白の行");
    }
    assert_same(&modi("M\nM\n", true), &modi("M\nM", true), "2行の縦書き");
    // 末尾の空白は、その始まりまでを幅に含める。
    let placed = place(&dx, &font, "M");
    let length = f64::from(dx.font_char_info(&font, "M").unwrap().next_char_x * 2);
    let height = extent(&placed).1;
    let to_local = |x: f64, y: f64| {
        let (u, v) = ((x - 10.0) / 201.0, (y - 10.0) / 193.0);
        [u * length, v * height]
    };
    check_image(&modi("M  ", false), &placed, to_local, (BODY, EDGE));
    // 改行を無視する設定は、範囲の計算にも使う。
    let expected = [false, true].map(|vertical| modi("AB", vertical));
    dx.set_font_ignore_lf_flag(true);
    for (vertical, expected) in [false, true].into_iter().zip(&expected) {
        assert_same(&modi("A\nB", vertical), expected, "改行を無視");
    }
}

#[test]
fn 本体と縁を選ぶ() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 24);
    let placed = |body: bool, edge: bool| {
        let mut placed = place(&dx, &font, "A7");
        for glyph in &mut placed {
            let clear = ColorU8::new(255, 255, 255, 0);
            if !body {
                glyph.body.fill(clear);
            }
            if !edge {
                glyph.edge.fill(clear);
            }
        }
        placed
    };
    for (draw_type, body, edge) in [
        (FontDrawType::Both, true, true),
        (FontDrawType::BodyOnly, true, false),
        (FontDrawType::EdgeOnly, false, true),
    ] {
        dx.set_font_only_draw_type(draw_type);
        let placed = placed(body, edge);
        let image = draw(&dx, || {
            dx.draw_string_to_handle(15, 25, "A7", colors(), &font)
        });
        check_image(&image, &placed, |x, y| [x - 15.0, y - 25.0], (BODY, EDGE));
        // 自由変形では、本体と縁を別々に描く。画素の位置が変わらない四角形にする。
        let (width, height) = extent(&placed);
        let (right, bottom) = (15 + width as i32, 25 + height as i32);
        let image = draw(&dx, || {
            let points = [(15, 25), (right, 25), (right, bottom), (15, bottom)];
            dx.draw_modi_string_to_handle(points, "A7", colors(), &font, false)
        });
        let to_local = |x: f64, y: f64| {
            let (x, y) = (x - 15.0, y - 25.0);
            if x < 0.0 || y < 0.0 {
                [-99.0; 2]
            } else {
                [x, y]
            }
        };
        check_image(&image, &placed, to_local, (BODY, EDGE));
    }
    // 縁のないフォントで縁だけを選ぶと、何も描かない。
    dx.set_font_only_draw_type(FontDrawType::EdgeOnly);
    let font = plain_font(&dx, 24);
    let image = draw(&dx, || dx.draw_string_to_handle(5, 5, "A", colors(), &font));
    assert!(!is_drawn(&image));
}

/// 濃さが0と255だけの文字の、本体の内側の画素の色を返す。
fn body_color(dx: &Dx, font: &Font, text_color: ColorU8) -> Rgba {
    let placed = place(dx, font, "■");
    let image = draw(dx, || {
        dx.draw_string_to_handle(10, 10, "■", text_color, font)
    });
    let (x, y) = (
        placed[0].x + i64::from(placed[0].body.width() / 2) + 10,
        placed[0].y + i64::from(placed[0].body.height() / 2) + 10,
    );
    image.pixel(x as u32, y as u32)
}

#[test]
fn 描画の設定を使う() {
    let _lock = common::lock();
    let dx = init();
    let fonts = [
        plain_font(&dx, 32),
        dx.create_font_to_handle(&FontOptions {
            font_type: FontType::AntiAliasing,
            ..options(GOTHIC, 32)
        })
        .unwrap(),
    ];
    for font in &fonts {
        let check = |text_color: Rgba, expected: [f64; 3], name: &str| {
            let actual = body_color(&dx, font, color(text_color));
            for (actual, expected) in actual.iter().zip(expected) {
                assert!(
                    (f64::from(*actual) - expected).abs() <= 0.7,
                    "{name}: {actual}と{expected}"
                );
            }
        };
        let mix = |new: Rgba, alpha: f64| {
            [0, 1, 2].map(|i| f64::from(new[i]) * alpha + f64::from(BACKGROUND[i]) * (1.0 - alpha))
        };
        check(BODY, mix(BODY, 1.0), "既定");
        // 混ぜない設定でも、色のアルファは不透明度になる。
        let half = |alpha| [BODY[0], BODY[1], BODY[2], alpha];
        check(half(102), mix(BODY, 0.4), "色のアルファ");
        check(half(10), mix(BODY, 10.0 / 255.0), "小さいアルファ");
        check(half(0), mix(BODY, 0.0), "透明");

        dx.set_draw_blend_mode(BlendMode::Alpha, 153);
        check(BODY, mix(BODY, 0.6), "アルファブレンド");
        // 153 * 102 / 255 = 61.2を切り捨てる。
        check(half(102), mix(BODY, 61.0 / 255.0), "不透明度の積");

        // 色を反転してから混ぜる。
        dx.set_draw_blend_mode(BlendMode::InvSrc, 153);
        check(BODY, mix([5, 75, 235, 255], 0.6), "反転");

        dx.set_draw_blend_mode(BlendMode::Add, 51);
        let add =
            [0, 1, 2].map(|i| (f64::from(BACKGROUND[i]) + f64::from(BODY[i]) * 0.2).min(255.0));
        check(BODY, add, "加算");
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);

        // 輝度は、色に掛けて切り捨てる。250 * 100 / 255 = 98.03…。
        dx.set_draw_bright(100, 255, 0);
        check(BODY, [98.0, 180.0, 0.0], "輝度");
        dx.set_draw_bright(255, 255, 255);

        dx.set_draw_add_color(-50, 30, 10);
        check(BODY, [200.0, 210.0, 30.0], "足す色");
        dx.set_draw_add_color(0, 0, 0);
    }
}

#[test]
fn 描く範囲とアルファテストを使う() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 32);
    let whole = draw(&dx, || {
        dx.draw_string_to_handle(10, 10, "■■", colors(), &font)
    });
    dx.set_draw_area(Rect::new(20, 15, 50, 30));
    let clipped = draw(&dx, || {
        dx.draw_string_to_handle(10, 10, "■■", colors(), &font)
    });
    common::assert_pixels(&clipped, |x, y| {
        if (20..50).contains(&x) && (15..30).contains(&y) {
            whole.pixel(x, y)
        } else {
            BACKGROUND
        }
    });
    dx.set_draw_area_full();
    dx.set_draw_alpha_test(Some((CmpType::Less, 255)));
    let image = draw(&dx, || {
        dx.draw_string_to_handle(10, 10, "■■", colors(), &font)
    });
    // 字形の透明な画素だけが、テストに通る。混ぜると何も変わらない。
    dx.set_draw_alpha_test(None);
    assert!(is_drawn(&whole) && !image.pixels.contains(&BODY));
}

#[test]
fn 変換行列は縦書きにも使う() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 24);
    let expected = draw(&dx, || {
        dx.draw_v_string_to_handle(110, 45, "Fg", colors(), &font)
    });
    dx.set_transform_to_2d(Matrix::translation(Vector::new(100.0, 40.0, 0.0)))
        .unwrap();
    let image = draw(&dx, || {
        dx.draw_v_string_to_handle(10, 5, "Fg", colors(), &font)
    });
    assert_same(&image, &expected, "変換行列");
}

#[test]
fn 乗算済みアルファのフォントで描く() {
    let _lock = common::lock();
    let dx = init();
    for edge_size in [0, 2] {
        let state = FontOptions {
            font_type: FontType::AntiAliasing,
            edge_size,
            ..options(GOTHIC, 30)
        };
        let straight = dx.create_font_to_handle(&state).unwrap();
        let premul = dx
            .create_font_to_handle(&FontOptions {
                premul_alpha: true,
                ..state
            })
            .unwrap();
        // 乗算済みでも、正しく混ぜれば、通常のフォントと同じ結果になる。
        let placed = place(&dx, &straight, "g8");
        dx.set_draw_blend_mode(BlendMode::PmaAlpha, 255);
        let image = draw(&dx, || {
            dx.draw_string_to_handle(12, 9, "g8", colors(), &premul)
        });
        let to_local = |x: f64, y: f64| [x - 12.0, y - 9.0];
        check_image(&image, &placed, to_local, (BODY, EDGE));
        // 画像の色を無視すると、乗算していない白とみなすので、濃くなる。
        dx.set_ignore_draw_graph_color(true);
        let ignored = draw(&dx, || {
            dx.draw_string_to_handle(12, 9, "g8", colors(), &premul)
        });
        dx.set_ignore_draw_graph_color(false);
        assert_ne!(ignored, image);
        // 線形補間でも、余白の色は混ざらない。
        dx.set_draw_mode(DrawMode::Bilinear);
        let image = draw(&dx, || {
            dx.draw_extend_string_f_to_handle(12.25, 9.25, (2.0, 4.0), "g8", colors(), &premul)
        });
        check_bilinear_image(&image, &placed, |x, y| {
            [(x - 12.25) / 2.0, (y - 9.25) / 4.0]
        });
        dx.set_draw_mode(DrawMode::Nearest);
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
    }
}

#[test]
fn キャッシュより多い文字を描く() {
    let _lock = common::lock();
    let dx = init();
    let font = dx
        .create_font_to_handle(&FontOptions {
            edge_size: 1,
            cache_char_num: Some(2),
            ..options(GOTHIC, 20)
        })
        .unwrap();
    assert_eq!(dx.font_max_cache_char_num_to_handle(&font), Ok(2));
    let text = "ABCDEFGHIJ\nABKLMNABOP";
    let placed = place(&dx, &font, text);
    let image = draw(&dx, || {
        dx.draw_string_to_handle(8, 8, text, colors(), &font)
    });
    check_image(&image, &placed, |x, y| [x - 8.0, y - 8.0], (BODY, EDGE));
}

/// 字形のテクスチャに入らない数の、大きい文字を描く。
#[test]
fn テクスチャに入らない量の字形を描く() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 500);
    // 2048×2048には、500画素の文字は16個しか入らない。同じ文字が、テクスチャを空にする前と後に現れる。
    let text = "亜伊宇江尾\n化木区毛古\n左之寸世曽\n太千川手止\n亜化奈仁奴";
    let placed = place(&dx, &font, text);
    assert_eq!(placed.len(), 25);
    // 画素の中心が、字形の画素の境目から1/18画素以上離れる位置にする。
    let (x, y, rate) = (12.285, 3.195, 0.09);
    let to_local = |px: f64, py: f64| [(px - x) / rate, (py - y) / rate];
    for _ in 0..2 {
        let image = draw(&dx, || {
            dx.draw_extend_string_f_to_handle(
                x as f32,
                y as f32,
                (rate, rate),
                text,
                colors(),
                &font,
            )
        });
        check_image(&image, &placed, to_local, (BODY, EDGE));
    }
    // 字形を捨てた後も、作り直して描く。
    dx.clear_font_cache_to_handle(&font).unwrap();
    let image = draw(&dx, || {
        dx.draw_string_to_handle(-100, -100, "尾", colors(), &font)
    });
    let placed = place(&dx, &font, "尾");
    check_image(&image, &placed, |x, y| [x + 100.0, y + 100.0], (BODY, EDGE));
}

/// `font_max_width_to_handle`は、原典が字形を保存する正方形の1辺に当たる。それより大きい字形も、欠けずに描く。
#[test]
fn 最大幅より大きい字形を描く() {
    const NAME: &str = "Dxrust Wide Test";
    let _lock = common::lock();
    let _font = WideFont::new(NAME, (3000, 600));
    let dx = init();
    for edge_size in [0, 2] {
        let font = dx
            .create_font_to_handle(&FontOptions {
                name: Some(NAME.into()),
                char_set: Some(CharSet::WesternEuropean),
                size: 40,
                thickness: 4,
                edge_size,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(dx.font_name_to_handle(&font).unwrap(), NAME);
        let info = dx.font_char_info(&font, "A").unwrap();
        let size = dx.font_size_to_handle(&font).unwrap();
        assert!(
            info.size_x > size && info.size_x as i32 > info.next_char_x,
            "{info:?}"
        );
        let placed = place(&dx, &font, "AA");
        // 字形は、幅120、高さ24の長方形になる。
        let dots = (0..placed[0].body.height() as i32)
            .flat_map(|y| (0..placed[0].body.width() as i32).map(move |x| (x, y)))
            .filter(|(x, y)| placed[0].body.get_pixel(*x, *y).unwrap().a > 0)
            .count();
        assert_eq!(dots, 120 * 24);
        let image = draw(&dx, || {
            dx.draw_string_to_handle(20, 10, "AA", colors(), &font)
        });
        check_image(&image, &placed, |x, y| [x - 20.0, y - 10.0], (BODY, EDGE));
        let mut target = padded_image(ColorData::ARGB8, (180, 60), color(BACKGROUND));
        dx.font_cache_string_draw_to_handle(
            20,
            10,
            "AA",
            colors(),
            &mut target,
            None,
            &font,
            false,
        )
        .unwrap();
        let to_local = |x: i32, y: i32| [f64::from(x) - 19.5, f64::from(y) - 9.5];
        let clip = target.rect();
        check_base_image(&target, &placed, to_local, clip, 0.51);
    }
}

/// 後から足した字形や、別のフォントや画像の描画をはさんでも、先に描いたものが変わらない。
#[test]
fn 続けて描いても混ざらない() {
    let _lock = common::lock();
    let dx = init();
    let fonts = [edge_font(&dx, 24), plain_font(&dx, 40)];
    let graph = alpha_graph(&dx, 1, &[[1, 2, 3, 255]]);
    let texts = ["AB", "CD", "EF", "GH", "IJ", "KL"];
    let image = draw(&dx, || {
        for (i, text) in texts.iter().enumerate() {
            let y = i as i32 * 38;
            dx.draw_string_to_handle(10, y, text, colors(), &fonts[i % 2])?;
            dx.draw_graph(0, y, &graph, true)?;
        }
        Ok(())
    });
    for (i, text) in texts.iter().enumerate() {
        let y = i as u32 * 38;
        let alone = draw(&dx, || {
            dx.draw_string_to_handle(10, y as i32, text, colors(), &fonts[i % 2])
        });
        assert_eq!(image.pixel(0, y), [1, 2, 3, 255]);
        for y in y..(y + 38).min(SCREEN.1) {
            for x in 1..SCREEN.0 {
                assert_eq!(image.pixel(x, y), alone.pixel(x, y), "{text}: ({x}, {y})");
            }
        }
    }
}

#[test]
fn 画像に描く() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 24);
    let expected = draw(&dx, || {
        dx.draw_string_to_handle(3, 4, "画A", colors(), &font)
    });
    let target = dx.make_screen(SCREEN.0, SCREEN.1, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    dx.clear_draw_screen().unwrap();
    dx.draw_string_to_handle(3, 4, "画A", colors(), &font)
        .unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    let image = testing::read_back_graph(&dx, &target, 0).unwrap();
    assert_same(&image, &expected, "画像");
}

/// Zバッファに書き込んだ部分だけに、あるいは書き込まなかった部分だけに、画像が描かれることを確かめる。
#[test]
fn zバッファに文字列の形を書き込む() {
    let _lock = common::lock();
    let dx = &init();
    let state = FontOptions {
        font_type: FontType::AntiAliasing4x4,
        edge_size: 1,
        ..options(GOTHIC, 26)
    };
    dx.set_default_font_state(&state).unwrap();
    let font = &dx.create_font_to_handle(&state).unwrap();
    let whole = Rect::new(0, 0, SCREEN.0 as i32, SCREEN.1 as i32);
    let text = "Ag\n3";
    let c = colors();
    let rate = (1.7, 2.2);
    let rota = &RotaStringOptions {
        ex_rate: rate,
        rot_center: (5.0, 8.0),
        rot_angle: 0.7,
        vertical: false,
    };
    let points = [(20, 10), (200, 40), (190, 170), (40, 150)];
    type WriteFn<'a> = Box<dyn Fn(WriteZMode) -> Result<(), Error> + 'a>;
    // 色を描く関数、既定のフォントとフォントを渡す、Zバッファに書き込む関数の順。
    let all: Vec<(DrawFn<'_>, [WriteFn<'_>; 2])> = vec![
        (
            Box::new(|| dx.draw_string(60, 50, text, c)),
            [
                Box::new(|z| dx.draw_string_to_z_buffer(60, 50, text, z)),
                Box::new(|z| dx.draw_string_to_handle_to_z_buffer(60, 50, text, z, font)),
            ],
        ),
        (
            Box::new(|| dx.draw_v_string(60, 50, text, c)),
            [
                Box::new(|z| dx.draw_v_string_to_z_buffer(60, 50, text, z)),
                Box::new(|z| dx.draw_v_string_to_handle_to_z_buffer(60, 50, text, z, font)),
            ],
        ),
        (
            Box::new(|| dx.draw_extend_string(60, 50, rate, text, c)),
            [
                Box::new(|z| dx.draw_extend_string_to_z_buffer(60, 50, rate, text, z)),
                Box::new(|z| {
                    dx.draw_extend_string_to_handle_to_z_buffer(60, 50, rate, text, z, font)
                }),
            ],
        ),
        (
            Box::new(|| dx.draw_extend_v_string(60, 50, rate, text, c)),
            [
                Box::new(|z| dx.draw_extend_v_string_to_z_buffer(60, 50, rate, text, z)),
                Box::new(|z| {
                    dx.draw_extend_v_string_to_handle_to_z_buffer(60, 50, rate, text, z, font)
                }),
            ],
        ),
        (
            Box::new(|| dx.draw_rota_string(60, 50, rota, text, c)),
            [
                Box::new(|z| dx.draw_rota_string_to_z_buffer(60, 50, rota, text, z)),
                Box::new(|z| {
                    dx.draw_rota_string_to_handle_to_z_buffer(60, 50, rota, text, z, font)
                }),
            ],
        ),
        (
            Box::new(|| dx.draw_modi_string(points, text, c, true)),
            [
                Box::new(|z| dx.draw_modi_string_to_z_buffer(points, text, z, true)),
                Box::new(|z| {
                    dx.draw_modi_string_to_handle_to_z_buffer(points, text, z, font, true)
                }),
            ],
        ),
    ];
    let graph = alpha_graph(dx, 1, &[[9, 8, 7, 255]]);
    let fill = || {
        dx.set_transform_to_2d(Matrix::scaling(Vector::new(320.0, 240.0, 1.0)))?;
        dx.set_use_z_buffer_flag(true);
        dx.draw_graph(0, 0, &graph, true)?;
        dx.set_use_z_buffer_flag(false);
        dx.reset_transform_to_2d();
        Ok::<_, Error>(())
    };
    for (i, (draw_color, write)) in all.iter().enumerate() {
        let shape = draw(dx, draw_color);
        assert!(is_drawn(&shape));
        for write in write {
            for mode in [WriteZMode::Mask, WriteZMode::Clear] {
                // 文字の形の外は、`Mask`なら描かれ、`Clear`なら描かれない値にしておく。
                let depth = if mode == WriteZMode::Mask { 1.0 } else { 0.0 };
                testing::fill_z_buffer(dx, whole, depth).unwrap();
                clear_color(dx);
                write(mode).unwrap();
                assert!(!is_drawn(&screen(dx)), "{i}: 色が変わった");
                fill().unwrap();
                let image = screen(dx);
                let mut inside = 0;
                for y in 0..SCREEN.1 {
                    for x in 0..SCREEN.0 {
                        let covered = shape.pixel(x, y) != BACKGROUND;
                        let filled = image.pixel(x, y) != BACKGROUND;
                        inside += u32::from(covered);
                        // 薄すぎて、描いても色が変わらない画素がある。
                        if covered || shape_far(&shape, x, y) {
                            let expected = covered == (mode == WriteZMode::Clear);
                            assert_eq!(filled, expected, "{i}: {mode:?} ({x}, {y})");
                        }
                    }
                }
                assert!(inside > 100);
            }
        }
    }
}

/// Zバッファを変えずに、画面を塗る。
fn clear_color(dx: &Dx) {
    let [r, g, b, a] = BACKGROUND;
    let before = testing::read_back_z_buffer(dx).unwrap().unwrap();
    let graph = alpha_graph(dx, 1, &[[r, g, b, a]]);
    dx.set_transform_to_2d(Matrix::scaling(Vector::new(320.0, 240.0, 1.0)))
        .unwrap();
    dx.draw_graph(0, 0, &graph, false).unwrap();
    dx.reset_transform_to_2d();
    assert_eq!(testing::read_back_z_buffer(dx).unwrap().unwrap(), before);
}

/// 周りの8画素も、背景の色のままか。
fn shape_far(shape: &Image, x: u32, y: u32) -> bool {
    let range = |value: u32, size: u32| value.saturating_sub(1)..=(value + 1).min(size - 1);
    range(y, shape.height).all(|y| range(x, shape.width).all(|x| shape.pixel(x, y) == BACKGROUND))
}

#[test]
fn zバッファへの書き込みは設定を変えない() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 32);
    dx.set_draw_blend_mode(BlendMode::Add, 77);
    dx.set_draw_alpha_test(Some((CmpType::Never, 5)));
    dx.set_draw_z(0.6).unwrap();
    dx.set_use_z_buffer_flag(true);
    dx.set_z_buffer_cmp_type(CmpType::Never);
    dx.set_z_bias(100);
    let whole = Rect::new(0, 0, SCREEN.0 as i32, SCREEN.1 as i32);
    let expected = |z: f32| {
        testing::fill_z_buffer(&dx, whole, z).unwrap();
        testing::read_back_z_buffer(&dx).unwrap().unwrap()[0]
    };
    for (mode, z) in [(WriteZMode::Mask, 0.0), (WriteZMode::Clear, 0.9)] {
        let written = expected(z);
        let old = expected(0.5);
        assert_ne!(written, old);
        dx.draw_string_to_handle_to_z_buffer(10, 10, "■", mode, &font)
            .unwrap();
        let values = testing::read_back_z_buffer(&dx).unwrap().unwrap();
        let near = |value: u32| value.abs_diff(written) <= 1;
        assert!(values.iter().any(|value| near(*value)));
        assert!(values.iter().all(|value| *value == old || near(*value)));
    }
    assert_eq!(dx.draw_blend_mode(), (BlendMode::Add, 77));
    assert_eq!(dx.draw_alpha_test(), Some((CmpType::Never, 5)));
    assert_eq!(dx.draw_z(), 0.6);
    assert!(dx.use_z_buffer_flag() && !dx.write_z_buffer_flag());
    assert_eq!(dx.z_buffer_cmp_type(), CmpType::Never);
    assert_eq!(dx.z_bias(), 100);
}

#[test]
fn 不正な値を渡す() {
    let _lock = common::lock();
    let dx = init();
    let c = colors();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let wide = f64::from(bad);
        assert!(is_invalid_argument(
            dx.draw_string_f(bad, 0.0, "A", c),
            "x, y"
        ));
        assert!(is_invalid_argument(
            dx.draw_string_f(0.0, bad, "A", c),
            "x, y"
        ));
        assert!(is_invalid_argument(
            dx.draw_extend_string(0, 0, (wide, 1.0), "A", c),
            "ex_rate"
        ));
        assert!(is_invalid_argument(
            dx.draw_extend_v_string_f(0.0, 0.0, (1.0, wide), "A", c),
            "ex_rate"
        ));
        let rota = |options: RotaStringOptions| dx.draw_rota_string(0, 0, &options, "A", c);
        let default = RotaStringOptions::default();
        assert!(is_invalid_argument(
            rota(RotaStringOptions {
                ex_rate: (1.0, wide),
                ..default
            }),
            "ex_rate"
        ));
        assert!(is_invalid_argument(
            rota(RotaStringOptions {
                rot_center: (wide, 1.0),
                ..default
            }),
            "rot_center"
        ));
        assert!(is_invalid_argument(
            rota(RotaStringOptions {
                rot_angle: wide,
                ..default
            }),
            "rot_angle"
        ));
        assert!(is_invalid_argument(
            dx.draw_rota_string_f(bad, 0.0, &default, "A", c),
            "x, y"
        ));
        let points = [(0.0, 0.0), (9.0, 0.0), (9.0, bad), (0.0, 9.0)];
        assert!(is_invalid_argument(
            dx.draw_modi_string_f(points, "A", c, false),
            "points"
        ));
    }
    // 有限なら、極端な値でも失敗にしない。
    clear(&dx, BACKGROUND);
    for x in [i32::MIN, i32::MAX] {
        dx.draw_string(x, x, "A", c).unwrap();
        dx.draw_v_string(x, x, "A", c).unwrap();
    }
    dx.draw_string_f(f32::MAX, f32::MIN, "A", c).unwrap();
    dx.draw_extend_string(400, 0, (f64::MAX, f64::MAX), "A", c)
        .unwrap();
    dx.draw_extend_string(400, 0, (f64::MIN_POSITIVE, 1.0), "A", c)
        .unwrap();
    let extreme = [
        (f32::MIN, f32::MIN),
        (f32::MAX, f32::MIN),
        (400.0, 400.0),
        (500.0, 500.0),
    ];
    dx.draw_modi_string_f(extreme, "A", c, false).unwrap();
}

#[test]
fn 使えないフォントと設定() {
    let _lock = common::lock();
    let first = init();
    let font = first.default_font_handle().unwrap();
    first.end().unwrap();

    let dx = init();
    let error = Err(Error::HandleOwnerMismatch);
    let c = colors();
    assert_eq!(dx.draw_string_to_handle(0, 0, "A", c, &font), error);
    assert_eq!(dx.draw_string_to_handle(0, 0, "", c, &font), error);
    let result = dx.draw_string_to_handle_to_z_buffer(0, 0, "A", WriteZMode::Mask, &font);
    assert_eq!(result, error);
    let mut image = BaseImage::new(8, 8, ColorData::ARGB8).unwrap();
    assert_eq!(
        dx.font_cache_string_draw_to_handle(0, 0, "A", c, &mut image, None, &font, false),
        Err(Error::HandleOwnerMismatch)
    );
    dx.end().unwrap();

    let dx = common::builder().not_draw(true).init().unwrap();
    let error = Err(Error::Graphics(GraphicsError::Disabled));
    assert_eq!(dx.draw_string(0, 0, "A", c), error);
    assert_eq!(dx.draw_number_to_i(0, 0, 1, 10, c), error);
}

/// `color_data`の形式で、すべての画素が`fill`のイメージを作る。行の後ろと、最後の行の後ろに、余分なデータを付ける。
fn padded_image(color_data: ColorData, (width, height): (u32, u32), fill: ColorU8) -> BaseImage {
    let mut image = BaseImage::new(width, height, color_data).unwrap();
    image.fill(fill);
    let pitch = image.pitch() + 8;
    let mut data = Vec::new();
    for row in image.rows() {
        data.extend_from_slice(row);
        data.resize(data.len().next_multiple_of(pitch), 0xaa);
    }
    data.extend([0xaa; 5]);
    let mut padded = BaseImage::from_raw(width, height, color_data, pitch, data).unwrap();
    if let (Some(from), Some(to)) = (image.palette(), padded.palette_mut()) {
        *to = from.clone();
    }
    padded
}

/// 基本イメージを、字形を並べて求めた色と比べる。`tolerance`は、1回重ねるごとの、形式による誤差。
#[track_caller]
fn check_base_image<D: ImageData>(
    image: &BaseImage<D>,
    placed: &[Placed],
    to_local: impl Fn(i32, i32) -> [f64; 2],
    clip: Rect,
    tolerance: f64,
) {
    // 背景も、形式の精度に丸めてある。
    let mut background = BaseImage::new(1, 1, image.color_data()).unwrap();
    background.fill(color(BACKGROUND));
    let read = |color: ColorF| [color.r, color.g, color.b].map(|value| f64::from(value) * 255.0);
    let background = read(background.get_pixel_f(0, 0).unwrap());
    let mut drawn = 0;
    for y in 0..image.height() as i32 {
        for x in 0..image.width() as i32 {
            let mut pixel = Pixel {
                color: background,
                count: 0,
            };
            if clip.contains_point((x, y)) {
                for glyph in placed {
                    let [body, edge] = nearest(glyph, to_local(x, y)).unwrap();
                    pixel.blend(EDGE, f64::from(edge) / 255.0);
                    pixel.blend(BODY, f64::from(body) / 255.0);
                }
            }
            drawn += u32::from(pixel.count > 0);
            let actual = read(image.get_pixel_f(x, y).unwrap());
            for (actual, expected) in actual.into_iter().zip(pixel.color) {
                let tolerance = tolerance * f64::from(pixel.count.max(1));
                assert!(
                    (actual - expected).abs() <= tolerance,
                    "({x}, {y}): {actual}と{expected}"
                );
            }
        }
    }
    assert!(drawn > 50);
}

#[test]
fn 基本イメージに色を付けて描く() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 24);
    let text = "Ag 5\nB";
    let placed = place(&dx, &font, text);
    // 5ビットの成分では、1段階が約8.2になる。
    for (color_data, tolerance) in [
        (ColorData::ARGB8, 0.51),
        (ColorData::XRGB8, 0.51),
        (ColorData::RGB8, 0.51),
        (ColorData::ARGBF16, 0.6),
        (ColorData::R5G6B5, 8.3),
    ] {
        for clip in [
            None,
            Some(Rect::new(12, 9, 40, 300)),
            Some(Rect::new(-5, -5, 30, 40)),
        ] {
            let mut image = padded_image(color_data, (90, 70), color(BACKGROUND));
            let size = dx
                .font_cache_string_draw_to_handle(
                    7,
                    5,
                    text,
                    colors(),
                    &mut image,
                    clip,
                    &font,
                    false,
                )
                .unwrap();
            let to_local = |x: i32, y: i32| [f64::from(x) - 6.5, f64::from(y) - 4.5];
            let clip = clip.unwrap_or(image.rect());
            check_base_image(&image, &placed, to_local, clip, tolerance);

            // 1行目が最も長い。高さは、2行目の画素の下端まで。
            let width: i32 = "Ag 5"
                .chars()
                .map(|ch| {
                    dx.font_char_info(&font, &ch.to_string())
                        .unwrap()
                        .next_char_x
                })
                .sum();
            let bottom = extent(&placed).1;
            assert_eq!(size, (width as u32, bottom as u32));
        }
    }
}

#[test]
fn 基本イメージに縦書きで描く() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 24);
    let line_space = dx.font_line_space_to_handle(&font).unwrap();
    // 文字を回さずに、上から下へ、右から左へ並べる。
    let mut placed = Vec::new();
    for (x, text) in [(0, "Ag5"), (-line_space, "B")] {
        let mut position = 0;
        for ch in text.chars() {
            let ch = ch.to_string();
            // `font.rs`の試験で確かめた、1文字の縦書きの転送から、字形と位置を得る。
            let new_image = || BaseImage::new(60, 60, ColorData::ARGB8).unwrap();
            let (mut body, mut edge) = (new_image(), new_image());
            dx.font_base_image_blt_to_handle(20, 20, &ch, &mut body, Some(&mut edge), &font, true)
                .unwrap();
            placed.push(Placed {
                x: i64::from(x) - 20,
                y: position - 20,
                body,
                edge,
            });
            position += i64::from(dx.font_char_info(&font, &ch).unwrap().next_char_x);
        }
    }
    let mut image = padded_image(ColorData::ARGB8, (90, 90), color(BACKGROUND));
    let clip = image.rect();
    let size = dx
        .font_cache_string_draw_to_handle(50, 5, "Ag5\nB", colors(), &mut image, None, &font, true)
        .unwrap();
    let to_local = |x: i32, y: i32| [f64::from(x) - 49.5, f64::from(y) - 4.5];
    check_base_image(&image, &placed, to_local, clip, 0.51);
    // 最も右の画素の位置。
    let right = placed
        .iter()
        .flat_map(|glyph| {
            let columns = 0..glyph.edge.width() as i32;
            let last = columns.rev().find(|x| {
                (0..glyph.edge.height() as i32).any(|y| glyph.edge.get_pixel(*x, y).unwrap().a > 0)
            });
            last.map(|x| glyph.x + i64::from(x) + 1)
        })
        .max()
        .unwrap();
    let height: i32 = "Ag5"
        .chars()
        .map(|ch| {
            dx.font_char_info(&font, &ch.to_string())
                .unwrap()
                .next_char_x
        })
        .sum();
    assert_eq!(size, (line_space as u32 + right as u32, height as u32));
}

#[test]
fn 基本イメージにはいつも本体と縁の両方を描く() {
    let _lock = common::lock();
    let dx = init();
    let font = edge_font(&dx, 24);
    let placed = place(&dx, &font, "A7");
    for draw_type in [FontDrawType::BodyOnly, FontDrawType::EdgeOnly] {
        dx.set_font_only_draw_type(draw_type);
        let mut image = padded_image(ColorData::ARGB8, (60, 40), color(BACKGROUND));
        let clip = image.rect();
        dx.font_cache_string_draw_to_handle(3, 3, "A7", colors(), &mut image, None, &font, false)
            .unwrap();
        let to_local = |x: i32, y: i32| [f64::from(x) - 2.5, f64::from(y) - 2.5];
        check_base_image(&image, &placed, to_local, clip, 0.51);
    }
}

/// 行間が負なら、縦書きの行は右に進む。返す幅は、描き始める位置からになる。
#[test]
fn 負の行間で縦書きにする() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 24);
    dx.set_font_line_space_to_handle(&font, -10).unwrap();
    let mut image = BaseImage::new(90, 90, ColorData::ARGB8).unwrap();
    let mut size = |text| {
        dx.font_cache_string_draw_to_handle(3, 3, text, colors(), &mut image, None, &font, true)
            .unwrap()
    };
    let (width, height) = size("A");
    assert_eq!(size("A\nA"), (width + 10, height));
}

#[test]
fn 透明な基本イメージに描く() {
    let _lock = common::lock();
    let dx = init();
    let font = dx
        .create_font_to_handle(&FontOptions {
            font_type: FontType::AntiAliasing,
            ..options(GOTHIC, 24)
        })
        .unwrap();
    let placed = place(&dx, &font, "8");
    for (start, opacity) in [(0, 255), (102, 255), (102, 51)] {
        let background = ColorU8::new(200, 0, 100, start);
        let mut image = BaseImage::new(40, 40, ColorData::ARGB8).unwrap();
        image.fill(background);
        let mut body = color(BODY);
        body.a = opacity;
        dx.font_cache_string_draw_to_handle(0, 0, "8", body, &mut image, None, &font, false)
            .unwrap();
        let mut changed = 0;
        for y in 0..40 {
            for x in 0..40 {
                let local = [f64::from(x) + 0.5, f64::from(y) + 0.5];
                let [coverage, _] = nearest(&placed[0], local).unwrap();
                let actual = image.get_pixel(x, y).unwrap();
                if coverage == 0 {
                    assert_eq!(actual, background);
                    continue;
                }
                changed += 1;
                // アルファを持つ色どうしを重ねる式。
                let alpha = f64::from(coverage) / 255.0 * f64::from(opacity) / 255.0;
                let rest = f64::from(start) / 255.0 * (1.0 - alpha);
                let total = alpha + rest;
                let mix =
                    |new: u8, old: u8| (f64::from(new) * alpha + f64::from(old) * rest) / total;
                for (actual, expected) in [
                    (actual.r, mix(BODY[0], 200)),
                    (actual.g, mix(BODY[1], 0)),
                    (actual.b, mix(BODY[2], 100)),
                    (actual.a, total * 255.0),
                ] {
                    assert!(
                        (f64::from(actual) - expected).abs() <= 0.51,
                        "({x}, {y}): {actual}と{expected}"
                    );
                }
            }
        }
        assert!(changed > 50);
    }
}

#[test]
fn パレットを持つ基本イメージに描く() {
    let _lock = common::lock();
    let dx = init();
    let font = dx
        .create_font_to_handle(&FontOptions {
            edge_size: 1,
            ..options(GOTHIC, 24)
        })
        .unwrap();
    let mut image = BaseImage::new(40, 40, ColorData::PAL8).unwrap();
    let palette = image.palette_mut().unwrap();
    *palette = Palette::default();
    for (no, value) in [(3, BACKGROUND), (4, BODY), (5, EDGE)] {
        image.set_palette(no, color(value)).unwrap();
    }
    image.fill_rect_pal_code(image.rect(), 3).unwrap();
    dx.font_cache_string_draw_to_handle(2, 3, "5", colors(), &mut image, None, &font, false)
        .unwrap();
    let placed = place(&dx, &font, "5");
    let mut counts = [0; 3];
    for y in 0..40 {
        for x in 0..40 {
            let local = [f64::from(x) - 1.5, f64::from(y) - 2.5];
            let expected = match nearest(&placed[0], local).unwrap() {
                [0, 0] => 3,
                [0, _] => 5,
                _ => 4,
            };
            assert_eq!(image.get_pixel_pal_code(x, y), Ok(expected), "({x}, {y})");
            counts[usize::from(expected) - 3] += 1;
        }
    }
    assert!(counts.iter().all(|count| *count > 20));
}

/// 一部を切り出したイメージにも描け、空の範囲や、イメージの外では何もしない。
#[test]
fn 基本イメージの範囲の外には描かない() {
    let _lock = common::lock();
    let dx = init();
    let font = plain_font(&dx, 24);
    let mut image = BaseImage::new(40, 40, ColorData::XRGB8).unwrap();
    image.fill(color(BACKGROUND));
    let untouched = image.data().to_vec();
    let mut draw = |x: i32, y: i32, clip: Option<Rect>| {
        dx.font_cache_string_draw_to_handle(x, y, "■", colors(), &mut image, clip, &font, false)
            .unwrap()
    };
    let size = draw(100, 0, None);
    assert_eq!(draw(0, -100, None), size);
    assert_eq!(draw(i32::MAX, i32::MIN, None), size);
    assert_eq!(draw(5, 5, Some(Rect::new(20, 20, 10, 10))), size);
    assert_eq!(draw(5, 5, Some(Rect::new(50, 0, 90, 40))), size);
    assert_eq!(image.data(), untouched);

    let mut part = image.derivation_mut(Rect::new(10, 10, 30, 30)).unwrap();
    dx.font_cache_string_draw_to_handle(-5, -5, "■", colors(), &mut part, None, &font, false)
        .unwrap();
    let image: BaseImageRef<'_> = image.as_image_ref();
    let mut drawn = 0;
    for y in 0..40 {
        for x in 0..40 {
            if rgba(image.get_pixel(x, y).unwrap()) != BACKGROUND {
                assert!(Rect::new(10, 10, 30, 30).contains_point((x, y)));
                drawn += 1;
            }
        }
    }
    assert!(drawn > 50);
}

#[test]
fn 一時的な調査() {
    let _lock = common::lock();
    let shapes = [
        (500, 1500),
        (500, 3000),
        (300, 1000),
        (900, 800),
        (900, 1500),
    ];
    for (i, shape) in shapes.into_iter().enumerate() {
        let name = format!("Dxrust Probe {i}");
        let _font = WideFont::new(&name, shape);
        let dx = init();
        for (size, italic) in [(40, false), (40, true), (500, false), (500, true)] {
            let font = dx.create_font_to_handle(&FontOptions {
                name: Some(name.clone()),
                char_set: Some(CharSet::WesternEuropean),
                size,
                italic,
                thickness: 4,
                ..Default::default()
            });
            let font = font.unwrap();
            let placed = place(&dx, &font, "A");
            let dots = (0..placed[0].body.height() as i32)
                .flat_map(|y| (0..placed[0].body.width() as i32).map(move |x| (x, y)))
                .filter(|(x, y)| placed[0].body.get_pixel(*x, *y).unwrap().a > 0)
                .count();
            println!(
                "PROBE {shape:?} {size} {italic} {:?} {:?} {dots}",
                dx.font_max_width_to_handle(&font),
                dx.font_char_info(&font, "A")
            );
        }
    }
}
