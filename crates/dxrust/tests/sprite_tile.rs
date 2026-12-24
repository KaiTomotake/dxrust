//! チップマップ、タイル、円グラフの試験。

#![cfg(windows)]

mod common;

use std::f64::consts::TAU;

use common::{
    graph::{Rgba, alpha_graph, clear, opaque_graph, screen},
    sprite::{BACK, Position, assert_mapped, assert_texels, parallelogram, sheet, texel},
};
use dxrust::{
    BlendGraph,
    BlendGraphType,
    BlendMode,
    ChipMap,
    CircleGaugeStyle,
    CoreError,
    DrawMode,
    Dx,
    Error,
    Graph,
    GraphicsError,
    MatrixD,
    Rect,
    testing::Image,
};

const WIDTH: u32 = 48;
const HEIGHT: u32 = 40;

fn builder() -> dxrust::DxBuilder {
    common::builder().graph_mode(WIDTH, HEIGHT)
}

/// 背景を塗ってから`draw`で描いた画面。
#[track_caller]
fn draw(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

fn is_invalid_argument(result: Result<(), Error>, expected: &str) -> bool {
    matches!(
        result,
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) if name == expected
    )
}

fn assert_nothing(image: &Image) {
    assert_texels(image, |_, _| None);
}

/// チップの大きさ。
const CHIP: (i32, i32) = (5, 3);

/// 大きさが`CHIP`の、4つのチップ。`n`番のチップの左上は、`sheet`の(5 * n, 0)の画素。
fn chips(dx: &Dx) -> Vec<Graph> {
    let sheet = sheet(dx, 20, 3);
    (0..4)
        .map(|n| {
            let left = n * CHIP.0;
            dx.derivation_graph(&sheet, Rect::new(left, 0, left + CHIP.0, CHIP.1))
                .unwrap()
        })
        .collect()
}

const DATA: [Option<u32>; 6] = [Some(0), None, Some(2), Some(3), Some(1), Some(0)];
const MAP: ChipMap<'static> = ChipMap {
    data: &DATA,
    width: 3,
};

/// `area`の左上を(x, y)に置いた`MAP`の、画素(`pixel`)の色の位置。
fn chip_texel((x, y): (i32, i32), area: Rect, pixel: (i32, i32)) -> Option<(i32, i32)> {
    let position = (pixel.0 - x, pixel.1 - y);
    let column = position.0.div_euclid(CHIP.0) + area.left;
    let row = position.1.div_euclid(CHIP.1) + area.top;
    if !area.contains_point((column, row)) || !Rect::new(0, 0, 3, 2).contains_point((column, row)) {
        return None;
    }
    let number = DATA[(row * 3 + column) as usize]? as i32;
    Some((
        number * CHIP.0 + position.0.rem_euclid(CHIP.0),
        position.1.rem_euclid(CHIP.1),
    ))
}

#[test]
fn チップマップを描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let chips = chips(&dx);
    let whole = Rect::new(0, 0, 3, 2);
    for (x, y) in [(4, 6), (-7, -2), (40, 37), (-100, 0)] {
        let image = draw(&dx, || dx.draw_chip_map(x, y, &MAP, &chips, false));
        assert_texels(&image, |px, py| chip_texel((x, y), whole, (px, py)));
    }
    // 一部だけ、マップの端の内側、すべての辺からはみ出す範囲、外側だけ、空。
    for area in [
        whole,
        Rect::new(1, 0, 3, 1),
        Rect::new(2, 1, 3, 2),
        Rect::new(-2, -1, 5, 4),
        Rect::new(3, 0, 5, 2),
        Rect::new(-5, 0, 0, 2),
        Rect::new(1, 1, 1, 2),
        Rect::new(2, 0, 1, 2),
    ] {
        let image = draw(&dx, || {
            dx.draw_chip_map_rect(11, 9, &MAP, area, &chips, false)
        });
        assert_texels(&image, |x, y| chip_texel((11, 9), area, (x, y)));
    }
    // 座標が`i32`の端でも、計算があふれない。
    let limit = Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
    for x in [i32::MIN, i32::MAX] {
        let image = draw(&dx, || {
            dx.draw_chip_map_rect(x, x, &MAP, limit, &chips, false)
        });
        assert_nothing(&image);
    }
}

#[test]
fn 大きさの違うチップは最初のチップの間隔で左上をそろえて描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let small = opaque_graph(&dx, 2, &[[50, 60, 70, 255]; 4]);
    let large = sheet(&dx, 4, 4);
    let map = ChipMap {
        data: &[Some(1), Some(0), Some(1)],
        width: 3,
    };
    let image = draw(&dx, || {
        dx.draw_chip_map(3, 5, &map, &[large.clone(), small.clone()], false)
    });
    common::assert_pixels(&image, |x, y| {
        let (x, y) = (x as i32 - 3, y as i32 - 5);
        let in_small = |left: i32| (left..left + 2).contains(&x) && (0..2).contains(&y);
        if in_small(0) || in_small(8) {
            [50, 60, 70, 255]
        } else if (4..8).contains(&x) && (0..4).contains(&y) {
            texel(x as u32 - 4, y as u32)
        } else {
            BACK
        }
    });
}

#[test]
fn チップマップの誤りがエラーになる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let chips = chips(&dx);
    let draw_map = |data: &[Option<u32>], width, chips: &[Graph]| {
        dx.draw_chip_map(0, 0, &ChipMap { data, width }, chips, false)
    };
    clear(&dx, BACK);
    for (data, width) in [
        (&DATA[..], 0),
        (&DATA[..], 4),
        (&DATA[..5], 3),
        (&DATA[..], usize::MAX),
        // 範囲外の番号があれば、ほかのチップも描かない。
        (&[Some(0), Some(4)], 2),
        (&[Some(0), Some(u32::MAX)], 2),
    ] {
        assert!(is_invalid_argument(draw_map(data, width, &chips), "map"));
    }
    assert!(is_invalid_argument(draw_map(&DATA, 3, &[]), "map"));
    assert_nothing(&screen(&dx));
    // 描かない範囲の番号は調べない。
    let map = ChipMap {
        data: &[Some(9), Some(1)],
        width: 2,
    };
    let area = Rect::new(1, 0, 2, 1);
    dx.draw_chip_map_rect(0, 0, &map, area, &chips, false)
        .unwrap();
    clear(&dx, BACK);
    // 描くものがなければ成功する。
    draw_map(&[], 0, &chips).unwrap();
    draw_map(&[], 3, &[]).unwrap();
    draw_map(&[None, None], 2, &[]).unwrap();
    draw_map(&[None, None], 1, &chips).unwrap();
    assert_nothing(&screen(&dx));

    let target = dx.make_screen(4, 4, false).unwrap();
    dx.set_draw_screen(&target).unwrap();
    assert_eq!(
        draw_map(&[Some(0)], 1, &[target]),
        Err(GraphicsError::DrawScreenInUse.into())
    );
}

/// 敷き詰めた画像の、画素の中心の座標。`size`の範囲に収めない。
fn tile_position(
    rect: Rect,
    offset: Position,
    size: Position,
    (rate, angle): (f64, f64),
    (x, y): (u32, u32),
) -> Position {
    // 矩形の中心。奇数の大きさでは、左上の側の画素の境にする。
    let middle = |a: i32, b: i32| f64::from((a + b).div_euclid(2));
    let (dx, dy) = (
        f64::from(x) + 0.5 - middle(rect.left, rect.right),
        f64::from(y) + 0.5 - middle(rect.top, rect.bottom),
    );
    // 右回りの回転と拡大の逆。
    let (sin, cos) = angle.sin_cos();
    (
        (dx * cos + dy * sin) / rate + (size.0 / 2.0).floor() + offset.0,
        (dy * cos - dx * sin) / rate + (size.1 / 2.0).floor() + offset.1,
    )
}

#[track_caller]
fn assert_tiled(
    image: &Image,
    inside: Rect,
    size: (u32, u32),
    position: impl Fn(u32, u32) -> Position,
) {
    for y in 0..image.height {
        for x in 0..image.width {
            let actual = image.pixel(x, y);
            if !inside.contains_point((x as i32, y as i32)) {
                assert_eq!(actual, BACK, "画素({x}, {y})");
                continue;
            }
            let (u, v) = position(x, y);
            assert_eq!(actual[2..], [200, 255], "画素({x}, {y})");
            for (actual, value, size) in [(actual[0], u, size.0), (actual[1], v, size.1)] {
                // 画素の境から0.01画素以内なら、隣の画素になってもよい。
                let expected = [value - 0.01, value + 0.01]
                    .map(|value| value.floor().rem_euclid(f64::from(size)) as u8 + 20);
                assert!(
                    expected.contains(&actual),
                    "画素({x}, {y})は{actual}で、{value}ではない"
                );
            }
        }
    }
}

#[test]
fn 画像を敷き詰める() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let rect = Rect::new(5, 4, 42, 33);
    // 大きさが偶数と奇数の画像。
    for size in [(8, 6), (7, 5), (3, 1), (30, 50)] {
        let graph = sheet(&dx, size.0, size.1);
        let size_f64 = (f64::from(size.0), f64::from(size.1));
        for (offset, rate, angle) in [
            ((0, 0), 1.0, 0.0),
            ((3, -2), 1.0, 0.0),
            ((0, 0), 2.0, 0.0),
            ((1, 2), 3.0, TAU / 4.0),
            ((0, 0), 1.37, 0.51),
            ((2, 1), 0.93, -2.13),
            ((-1, 4), 2.77, 40.03),
        ] {
            let position = |x, y| {
                let offset = (f64::from(offset.0), f64::from(offset.1));
                tile_position(rect, offset, size_f64, (rate, angle), (x, y))
            };
            let image = draw(&dx, || {
                dx.draw_tile(rect, offset, rate, angle, &graph, false)
            });
            assert_tiled(&image, rect, size, position);
        }
    }
}

#[test]
fn タイルの範囲と描く範囲の端で切る() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let size = (7, 5);
    let graph = sheet(&dx, size.0, size.1);
    let position =
        |rect: Rect| move |x, y| tile_position(rect, (0.0, 0.0), (7.0, 5.0), (1.3, 0.37), (x, y));
    // 左右と上下が逆でも同じ。画面からはみ出してもよい。
    let rect = Rect::new(-31, 7, 30, 90);
    for given in [rect, Rect::new(30, 7, -31, 90), Rect::new(-31, 90, 30, 7)] {
        let image = draw(&dx, || {
            dx.draw_tile(given, (0, 0), 1.3, 0.37, &graph, false)
        });
        assert_tiled(&image, rect, size, position(rect));
    }
    // 描く範囲の設定も効いて、終わっても変わらない。
    let area = Rect::new(10, 3, 20, 25);
    dx.set_draw_area(area);
    let image = draw(&dx, || dx.draw_tile(rect, (0, 0), 1.3, 0.37, &graph, false));
    assert_tiled(&image, Rect::new(10, 7, 20, 25), size, position(rect));
    assert_eq!(dx.draw_area(), area);
    dx.set_draw_area_full();
    // 空の範囲と画面の外には、何も描かない。
    for rect in [
        Rect::new(5, 5, 5, 20),
        Rect::new(5, 5, 20, 5),
        Rect::new(48, 0, 60, 40),
        Rect::new(0, -10, 48, 0),
    ] {
        let image = draw(&dx, || dx.draw_tile(rect, (0, 0), 1.0, 0.0, &graph, false));
        assert_nothing(&image);
    }
    // 座標とずらす量が`i32`の端でも、画面の中だけを埋める。
    let limit = Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
    for offset in [(0, 0), (i32::MIN, i32::MAX)] {
        let image = draw(&dx, || dx.draw_tile(limit, offset, 1.0, 0.0, &graph, false));
        for (x, y) in [(0, 0), (47, 0), (0, 39), (47, 39), (20, 20)] {
            assert_eq!(image.pixel(x, y)[2..], [200, 255], "画素({x}, {y})");
        }
    }
    // ずらす量は、画像の大きさを周期に繰り返す。
    let rect = Rect::new(4, 4, 20, 20);
    let offset = (i32::MIN, i32::MAX);
    let image = draw(&dx, || dx.draw_tile(rect, offset, 1.0, 0.0, &graph, false));
    assert_tiled(&image, rect, size, |x, y| {
        let offset = (f64::from(offset.0), f64::from(offset.1));
        tile_position(rect, offset, (7.0, 5.0), (1.0, 0.0), (x, y))
    });
}

#[test]
fn タイルは変換行列で切る範囲も変形する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let size = (7, 5);
    let graph = sheet(&dx, size.0, size.1);
    // 画面の外の範囲を、画面の中に動かす。
    dx.set_transform_to_2d(MatrixD::new([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [-100.0, 50.0, 0.0, 1.0],
    ]))
    .unwrap();
    let rect = Rect::new(105, -40, 130, -20);
    let image = draw(&dx, || dx.draw_tile(rect, (0, 0), 1.0, 0.0, &graph, false));
    let moved = Rect::new(5, 10, 30, 30);
    assert_tiled(&image, moved, size, |x, y| {
        tile_position(moved, (0.0, 0.0), (7.0, 5.0), (1.0, 0.0), (x, y))
    });
}

#[test]
fn 隣り合うタイルの間ですき間も重なりもない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    // 半透明の色を1回だけ混ぜると、どの画素も同じ色になる。
    let color = [200, 100, 50, 128];
    let mut pixels = vec![[0, 0, 0, 0]; 12 * 12];
    for y in 3..8 {
        for x in 3..10 {
            pixels[y * 12 + x] = color;
        }
    }
    let atlas = alpha_graph(&dx, 12, &pixels);
    let graph = dx.derivation_graph(&atlas, Rect::new(3, 3, 10, 8)).unwrap();
    let rect = Rect::new(3, 2, 45, 38);
    // 線形補間では、分割した画像の縁に周りの色が混ざるので、分割しない画像を使う。
    let single = alpha_graph(&dx, 7, &[color; 7 * 5]);
    for (mode, graph) in [(DrawMode::Nearest, graph), (DrawMode::Bilinear, single)] {
        dx.set_draw_mode(mode);
        for (rate, angle) in [(1.0, 0.0), (0.7, 0.4), (1.61, 1.1), (0.13, 5.0)] {
            let image = draw(&dx, || {
                dx.draw_tile(rect, (1, 2), rate, angle, &graph, true)
            });
            let inside = image.pixel(20, 20);
            for (actual, (color, back)) in inside.into_iter().zip(color.into_iter().zip(BACK)) {
                let alpha = 128.0 / 255.0;
                let expected = f64::from(color) * alpha + f64::from(back) * (1.0 - alpha);
                assert!((f64::from(actual) - expected).abs() <= 1.5, "{inside:?}");
            }
            common::assert_pixels(&image, |x, y| {
                if rect.contains_point((x as i32, y as i32)) {
                    inside
                } else {
                    BACK
                }
            });
        }
    }
}

#[test]
fn タイルの誤った引数がエラーになる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 7, 5);
    let rect = Rect::new(0, 0, 40, 40);
    let tile = |rect, rate, angle| dx.draw_tile(rect, (0, 0), rate, angle, &graph, false);
    clear(&dx, BACK);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(is_invalid_argument(
            tile(rect, bad, 0.0),
            "rect, rate, angle"
        ));
        assert!(is_invalid_argument(
            tile(rect, 1.0, bad),
            "rect, rate, angle"
        ));
    }
    for rate in [0.0, -0.0, -1.0] {
        assert!(is_invalid_argument(tile(rect, rate, 0.0), "rate"));
    }
    for (rate, angle) in [(1e-4, 0.0), (1e-300, 0.5), (f64::MIN_POSITIVE, 0.0)] {
        assert!(is_invalid_argument(
            tile(rect, rate, angle),
            "rect, rate, angle"
        ));
    }
    // 片方の辺の長さだけが、丸められて0になる。
    for (width, height) in [(200, 1), (1, 200)] {
        let graph = sheet(&dx, width, height);
        let result = dx.draw_tile(rect, (0, 0), 1e-15, 0.0, &graph, false);
        assert!(is_invalid_argument(result, "rect, rate, angle"));
    }
    assert_nothing(&screen(&dx));
    // 画面より大きい範囲は、画面の中の数だけを数える。行列があると、範囲の全体を数える。
    let limit = Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
    tile(limit, 1.0, 0.0).unwrap();
    dx.set_transform_to_2d(MatrixD::new([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]))
    .unwrap();
    assert!(is_invalid_argument(
        tile(limit, 1.0, 0.0),
        "rect, rate, angle"
    ));
}

/// 円グラフの大きさ。
const GAUGE: Position = (30.0, 22.0);

/// 円グラフの、画素の中心にある画像の座標。`center`は画面の座標。
#[track_caller]
fn gauge_position(
    center: Position,
    percent: f64,
    style: &CircleGaugeStyle,
    x: u32,
    y: u32,
) -> Option<Position> {
    let (half_x, half_y) = (GAUGE.0 / 2.0 * style.scale, GAUGE.1 / 2.0 * style.scale);
    let (left, right) = (center.0 - half_x, center.0 + half_x);
    let (top, bottom) = (center.1 - half_y, center.1 + half_y);
    let corners = [(left, top), (right, top), (right, bottom), (left, bottom)];
    let (u, v) = parallelogram(corners, GAUGE, x, y)?;
    // 反転する前の画像で、中心から見た角度。真上が0で右回り。
    let u = if style.reverse_x { GAUGE.0 - u } else { u };
    let v = if style.reverse_y { GAUGE.1 - v } else { v };
    let (dx, dy) = (u - GAUGE.0 / 2.0, v - GAUGE.1 / 2.0);
    let turn = dx.atan2(-dy) / TAU;
    let (start, end) = (style.start_percent / 100.0, percent / 100.0);
    for ray in [start, end] {
        let difference = turn - ray;
        let distance = (difference - difference.round()).abs() * TAU * dx.hypot(dy);
        let is_whole = end - start >= 1.0;
        assert!(is_whole || distance > 0.003, "画素({x}, {y})が境に近すぎる");
    }
    ((turn - start).rem_euclid(1.0) < end - start).then_some((u, v))
}

#[test]
fn 円グラフを描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let whole = sheet(&dx, 40, 30);
    let rect = Rect::new(6, 5, 36, 27);
    let graph = dx.derivation_graph(&whole, rect).unwrap();
    let in_whole = |position: Option<Position>| position.map(|(u, v)| (u + 6.0, v + 5.0));
    for (start_percent, percent) in [
        (0.0, 7.2),
        (0.0, 31.3),
        (0.0, 50.0),
        (0.0, 69.3),
        (0.0, 99.7),
        (11.9, 14.4),
        (20.6, 86.8),
        (91.1, 113.2),
        (-20.6, 13.2),
        (-312.2, -290.0),
        (430.4, 518.7),
        (0.0, 100.0),
        (33.0, 133.0),
        (-50.0, 900.0),
    ] {
        for (scale, reverse_x, reverse_y) in [
            (1.0, false, false),
            (1.43, false, false),
            (0.61, true, false),
            (1.0, false, true),
            (1.21, true, true),
        ] {
            let style = CircleGaugeStyle {
                start_percent,
                scale,
                reverse_x,
                reverse_y,
            };
            let image = draw(&dx, || {
                dx.draw_circle_gauge(23, 19, percent, &style, &graph)
            });
            assert_mapped(&image, |x, y| {
                in_whole(gauge_position((23.0, 19.0), percent, &style, x, y))
            });
            let image = draw(&dx, || {
                dx.draw_circle_gauge_f(22.8125, 19.34375, percent, &style, &graph)
            });
            assert_mapped(&image, |x, y| {
                let center = (22.8125, 19.34375);
                in_whole(gauge_position(center, percent, &style, x, y))
            });
        }
    }
}

#[test]
fn 円グラフの範囲が空なら何も描かない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 30, 22);
    for (start_percent, percent, scale) in [
        (0.0, 0.0, 1.0),
        (0.0, -10.0, 1.0),
        (50.0, 50.0, 1.0),
        (50.0, 40.0, 1.0),
        (0.0, 40.0, 0.0),
        (0.0, 100.0, 0.0),
    ] {
        let style = CircleGaugeStyle {
            start_percent,
            scale,
            ..Default::default()
        };
        let image = draw(&dx, || {
            dx.draw_circle_gauge(23, 19, percent, &style, &graph)
        });
        assert_nothing(&image);
    }
}

#[test]
fn 大きさが奇数の円グラフは画素の境に合う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 5, 3);
    let style = CircleGaugeStyle::default();
    let image = draw(&dx, || dx.draw_circle_gauge(20, 17, 100.0, &style, &graph));
    assert_texels(&image, |x, y| {
        Rect::new(18, 16, 23, 19)
            .contains_point((x, y))
            .then_some((x - 18, y - 16))
    });
    // 右半分だけ。中央の列の画素の中心は境の上にあるので、調べない。
    let image = draw(&dx, || dx.draw_circle_gauge(20, 17, 50.0, &style, &graph));
    for (x, y) in (0..WIDTH).flat_map(|x| (0..HEIGHT).map(move |y| (x, y))) {
        if x != 20 {
            let inside = (21..23).contains(&x) && (16..19).contains(&y);
            let expected = if inside { texel(x - 18, y - 16) } else { BACK };
            assert_eq!(image.pixel(x, y), expected, "画素({x}, {y})");
        }
    }
}

#[test]
fn 円グラフの三角形の間で重ならない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let color: Rgba = [200, 100, 50, 128];
    let graph = alpha_graph(&dx, 30, &[color; 30 * 22]);
    dx.set_draw_blend_mode(BlendMode::Alpha, 204);
    let style = CircleGaugeStyle {
        start_percent: 20.6,
        ..Default::default()
    };
    let image = draw(&dx, || dx.draw_circle_gauge(23, 19, 105.9, &style, &graph));
    let inside = image.pixel(30, 25);
    // 不透明度の設定の204は、0.8倍に当たる。
    let alpha = 128.0 / 255.0 * 0.8;
    let source = [200.0, 100.0, 50.0, alpha * 255.0];
    for (actual, (source, back)) in inside.into_iter().zip(source.into_iter().zip(BACK)) {
        let expected = source * alpha + f64::from(back) * (1.0 - alpha);
        assert!((f64::from(actual) - expected).abs() <= 1.5, "{inside:?}");
    }
    common::assert_pixels(&image, |x, y| {
        match gauge_position((23.0, 19.0), 105.9, &style, x, y) {
            Some(_) => inside,
            None => BACK,
        }
    });
}

#[test]
fn 円グラフの一部にもブレンド画像を合成する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 30, &[[0, 0, 0, 255]; 30 * 22]);
    // 描く画像の左上を、ブレンド画像の(3, 2)に合わせる。
    let blend = BlendGraph {
        position: (3, 2),
        ..BlendGraph::new(&sheet(&dx, 40, 30), BlendGraphType::Normal { ratio: 255 })
    };
    dx.set_blend_graph(Some(&blend)).unwrap();
    let style = CircleGaugeStyle {
        start_percent: 20.6,
        reverse_x: true,
        ..Default::default()
    };
    let image = draw(&dx, || dx.draw_circle_gauge(23, 19, 86.8, &style, &graph));
    assert_mapped(&image, |x, y| {
        gauge_position((23.0, 19.0), 86.8, &style, x, y).map(|(u, v)| (u + 3.0, v + 2.0))
    });
}

#[test]
fn 円グラフの誤った引数がエラーになる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = sheet(&dx, 30, 22);
    let normal = CircleGaugeStyle::default();
    clear(&dx, BACK);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for (percent, style, name) in [
            (bad, normal, "percent"),
            (
                50.0,
                CircleGaugeStyle {
                    start_percent: bad,
                    ..normal
                },
                "style",
            ),
            (
                50.0,
                CircleGaugeStyle {
                    scale: bad,
                    ..normal
                },
                "x, y, style",
            ),
        ] {
            let result = dx.draw_circle_gauge(5, 5, percent, &style, &graph);
            assert!(is_invalid_argument(result, name));
            let result = dx.draw_circle_gauge_f(5.0, 5.0, percent, &style, &graph);
            assert!(is_invalid_argument(result, name));
        }
        for (x, y) in [(bad as f32, 5.0), (5.0, bad as f32)] {
            let result = dx.draw_circle_gauge_f(x, y, 50.0, &normal, &graph);
            assert!(is_invalid_argument(result, "x, y, style"));
        }
    }
    let huge = CircleGaugeStyle {
        scale: 1e200,
        ..normal
    };
    for percent in [50.0, 100.0] {
        let result = dx.draw_circle_gauge(5, 5, percent, &huge, &graph);
        assert!(is_invalid_argument(result, "x, y, style"));
    }
    // 割合の差が`f64`の範囲を超えても、パニックしない。
    let style = CircleGaugeStyle {
        start_percent: f64::MIN,
        ..normal
    };
    dx.draw_circle_gauge(5, 5, f64::MAX, &style, &graph)
        .unwrap();
}

#[test]
fn 縮小した傾かないタイルでも隣の画素が混ざらない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    // 中央の20×20が緑で、その周りが赤。
    let green = [0, 255, 0, 255];
    let part = Rect::new(10, 10, 30, 30);
    let pixels: Vec<Rgba> = (0..1600)
        .map(|i| {
            if part.contains_point((i % 40, i / 40)) {
                green
            } else {
                [255, 0, 0, 255]
            }
        })
        .collect();
    let graph = opaque_graph(&dx, 40, &pixels);
    let part = dx.derivation_graph(&graph, part).unwrap();
    let whole = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
    // タイルの縁は、最初のタイルでは画素の中心から離れ、隣のタイルでは中心に重なる。
    for angle in [0.0, TAU / 4.0] {
        let image = draw(&dx, || {
            dx.draw_tile(whole, (0, 0), 1.0 / 12.0, angle, &part, false)
        });
        common::assert_pixels(&image, |_, _| green);
    }
}
