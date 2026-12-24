//! 領域の塗りつぶしの試験。
//!
//! 期待値は、原典の`PaintMemImg`の規則に従い、この試験の中で1画素ずつ塗った結果にする。

#![cfg(windows)]

mod common;

use common::graph::{Rgba, clear, color, draw_raw, screen};
use dxrust::{
    BaseImage,
    BlendMode,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    DrawScreen,
    Dx,
    Graph,
    GraphColorBitDepth,
    GraphOptions,
    GraphSurface,
    Mask,
    MaskTransMode,
    Matrix,
    MultiSample,
    Rect,
    ScreenOptions,
    testing::{draw_screen_multi_sample, read_back_graph_surface},
};

const PAPER: Rgba = [9, 8, 7, 6];
const WALL: Rgba = [255, 255, 255, 255];
const OTHER: Rgba = [40, 80, 120, 255];
const PAINT: Rgba = [200, 0, 40, 77];

/// 壁、ほかの色、背景を並べた、縦横に非対称な図。外側と、壁で囲まれた部分と、斜めだけでつながる部分がある。
const FIGURE: [&str; 9] = [
    "............",
    ".########...",
    ".#..o...#.o.",
    ".#.##.#.#.oo",
    ".#..#.#.##..",
    ".#o.#.#..#..",
    ".#.oo##.#...",
    ".#######.#..",
    "...o....#...",
];

fn size_rect(width: u32, height: u32) -> Rect {
    Rect::new(0, 0, width as i32, height as i32)
}

/// 画素の並び。
#[derive(Debug, Clone, PartialEq)]
struct Picture {
    width: i32,
    pixels: Vec<Rgba>,
}

impl Picture {
    fn figure() -> Self {
        let pixels = FIGURE
            .iter()
            .flat_map(|row| row.bytes())
            .map(|byte| match byte {
                b'#' => WALL,
                b'o' => OTHER,
                _ => PAPER,
            })
            .collect();
        Self { width: 12, pixels }
    }

    fn at(&mut self, x: i32, y: i32) -> &mut Rgba {
        &mut self.pixels[(y * self.width + x) as usize]
    }

    /// 現在の描画先に、アルファも含めてそのまま描く。
    fn draw(&self, dx: &Dx) {
        draw_raw(dx, self.width as u32, &self.pixels);
    }

    /// `area`の中で、`start`から塗る。
    fn paint(mut self, area: Rect, start: (i32, i32), boundary: Option<Rgba>) -> Self {
        let source = self.clone().pixels;
        let rgb = |[r, g, b, _]: Rgba| [r, g, b];
        let index = |(x, y): (i32, i32)| (y * self.width + x) as usize;
        let mut points = vec![start];
        let mut done = vec![false; source.len()];
        while let Some((x, y)) = points.pop() {
            if !area.contains_point((x, y)) || done[index((x, y))] {
                continue;
            }
            let pixel = rgb(source[index((x, y))]);
            let open = match boundary {
                Some(boundary) => pixel != rgb(boundary),
                None => pixel == rgb(source[index(start)]),
            };
            if open {
                done[index((x, y))] = true;
                points.extend([(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]);
            }
        }
        for (pixel, done) in self.pixels.iter_mut().zip(done) {
            if done {
                *pixel = PAINT;
            }
        }
        self
    }
}

/// 2つの図が等しいことを確かめる。違えば、最初に違う画素だけを示す。
#[track_caller]
fn assert_picture(actual: &Picture, expected: &Picture, name: &str) {
    assert_eq!(actual.width, expected.width, "{name}");
    assert_eq!(actual.pixels.len(), expected.pixels.len(), "{name}");
    for (i, (actual, expected_pixel)) in (0..).zip(actual.pixels.iter().zip(&expected.pixels)) {
        let (x, y) = (i % expected.width, i / expected.width);
        assert_eq!(actual, expected_pixel, "{name} ({x}, {y})");
    }
}

fn picture(width: u32, pixels: Vec<Rgba>) -> Picture {
    Picture {
        width: width as i32,
        pixels,
    }
}

fn screen_picture(dx: &Dx) -> Picture {
    let image = screen(dx);
    picture(image.width, image.pixels)
}

fn graph_picture(dx: &Dx, graph: &Graph, surface: u32, mip_map: u32) -> Picture {
    let image = read_back_graph_surface(dx, graph, surface, mip_map).unwrap();
    let (width, height) = (image.width() as i32, image.height() as i32);
    // 小数の形式では、同じ色でも、描き方によって下位のビットが違うことがある。最も近い8ビットの値にする。
    let to_u8 = |value: f32| (value * 255.0).round() as u8;
    let pixels = (0..width * height)
        .map(|i| {
            let pixel = image.get_pixel_f(i % width, i / width).unwrap();
            [pixel.r, pixel.g, pixel.b, pixel.a].map(to_u8)
        })
        .collect();
    picture(image.width(), pixels)
}

fn paint(dx: &Dx, start: (i32, i32), boundary: Option<Rgba>) {
    dx.paint(start, color(PAINT), boundary.map(color)).unwrap();
}

fn init() -> Dx {
    common::builder().graph_mode(12, 9).init().unwrap()
}

#[test]
fn すべての画素から塗る() {
    let _lock = common::lock();
    let dx = init();
    let figure = Picture::figure();
    let all = size_rect(12, 9);
    for boundary in [Some(WALL), Some(OTHER), None] {
        for start in (0..9).flat_map(|y| (0..12).map(move |x| (x, y))) {
            figure.draw(&dx);
            paint(&dx, start, boundary);
            let expected = figure.clone().paint(all, start, boundary);
            assert_picture(
                &screen_picture(&dx),
                &expected,
                &format!("{start:?} {boundary:?}"),
            );
        }
    }

    // 図のとおりになることを、直接確かめる。
    figure.draw(&dx);
    paint(&dx, (2, 2), Some(WALL));
    let mut expected = figure.clone();
    for (y, columns) in [
        (2, &[2, 3, 4, 5, 6, 7][..]),
        (3, &[2, 5, 7]),
        (4, &[2, 3, 5, 7]),
        (5, &[2, 3, 5, 7, 8]),
        (6, &[2, 3, 4, 7]),
    ] {
        for &x in columns {
            *expected.at(x, y) = PAINT;
        }
    }
    assert_picture(&screen_picture(&dx), &expected, "");
}

#[test]
fn 描く範囲の外は調べず塗らない() {
    let _lock = common::lock();
    let dx = init();
    let figure = Picture::figure();
    let all = size_rect(12, 9);
    for area in [
        Rect::new(3, 1, 10, 7),
        Rect::new(0, 4, 12, 5),
        Rect::new(5, 0, 6, 9),
        Rect::new(-5, -5, 7, 6),
        Rect::new(6, 3, 90, 90),
    ] {
        let clipped = area.intersect(all).unwrap();
        for boundary in [Some(WALL), None] {
            for start in (-1..10).flat_map(|y| (-1..13).map(move |x| (x, y))) {
                dx.set_draw_area(all);
                figure.draw(&dx);
                dx.set_draw_area(area);
                paint(&dx, start, boundary);
                let expected = if clipped.contains_point(start) {
                    figure.clone().paint(clipped, start, boundary)
                } else {
                    figure.clone()
                };
                assert_picture(
                    &screen_picture(&dx),
                    &expected,
                    &format!("{area:?} {start:?}"),
                );
            }
        }
    }
    dx.set_draw_area(all);
    figure.draw(&dx);
    for start in [
        (i32::MIN, 0),
        (0, i32::MAX),
        (i32::MAX, i32::MIN),
        (12, 0),
        (0, 9),
    ] {
        paint(&dx, start, None);
        paint(&dx, start, Some(WALL));
    }
    // 空の範囲。
    dx.set_draw_area(Rect::new(4, 4, 4, 8));
    paint(&dx, (4, 4), None);
    assert_picture(&screen_picture(&dx), &figure, "");
}

#[test]
fn 塗る色や境界の色と同じ色の画素があっても塗る() {
    let _lock = common::lock();
    let dx = init();
    let all = size_rect(12, 9);
    // すでに塗る色の画素は、境界にならない。アルファは比べない。
    let mut figure = Picture::figure();
    *figure.at(3, 2) = PAINT;
    let [r, g, b, _] = PAINT;
    *figure.at(2, 4) = [r, g, b, 200];
    figure.draw(&dx);
    let [r, g, b, _] = WALL;
    let wall = [r, g, b, 0];
    paint(&dx, (2, 2), Some(wall));
    let expected = figure.clone().paint(all, (2, 2), Some(wall));
    assert_eq!(*expected.clone().at(2, 5), PAINT);
    assert_picture(&screen_picture(&dx), &expected, "");
    // 同じ色で塗り直すと、アルファだけが変わる。
    paint(&dx, (2, 2), None);
    assert_picture(&screen_picture(&dx), &expected, "");

    // 塗る色が境界と同じでも、囲まれた範囲を塗る。
    figure.draw(&dx);
    dx.paint((2, 2), color(WALL), Some(color(WALL))).unwrap();
    // 図の`PAINT`の画素は、どれも囲まれた範囲にある。
    let mut expected = figure.paint(all, (2, 2), Some(WALL));
    for pixel in expected.pixels.iter_mut().filter(|pixel| **pixel == PAINT) {
        *pixel = WALL;
    }
    assert_picture(&screen_picture(&dx), &expected, "");
}

#[test]
fn 先に描いたものを調べ後に描くものは塗った上に描く() {
    let _lock = common::lock();
    let dx = init();
    clear(&dx, PAPER);
    let points: Vec<_> = (0..9)
        .map(|y| dxrust::PointData {
            position: (5, y),
            color: color(WALL),
        })
        .collect();
    dx.draw_pixel_set(&points).unwrap();
    paint(&dx, (0, 0), Some(WALL));
    dx.draw_pixel((1, 1), color(OTHER)).unwrap();
    let mut expected = picture(12, vec![PAPER; 12 * 9]);
    for y in 0..9 {
        for x in 0..5 {
            *expected.at(x, y) = PAINT;
        }
        *expected.at(5, y) = WALL;
    }
    *expected.at(1, 1) = OTHER;
    assert_picture(&screen_picture(&dx), &expected, "");
}

#[test]
fn 描画の設定によらず色をそのまま書き込む() {
    let _lock = common::lock();
    let dx = init();
    let figure = Picture::figure();
    figure.draw(&dx);
    dx.set_draw_blend_mode(BlendMode::Add, 30);
    dx.set_draw_bright(1, 2, 3);
    dx.set_transform_to_2d(Matrix::translation(dxrust::Vector::new(3.0, 2.0, 0.0)))
        .unwrap();
    dx.set_use_z_buffer_flag(true);
    dx.set_write_z_buffer_flag(true);
    paint(&dx, (2, 2), Some(WALL));
    let expected = figure.paint(size_rect(12, 9), (2, 2), Some(WALL));
    assert_picture(&screen_picture(&dx), &expected, "");
    // 設定は変わらない。
    assert_eq!(dx.draw_blend_mode(), (BlendMode::Add, 30));
    assert_eq!(dx.draw_bright(), (1, 2, 3));
}

#[test]
fn マスク画面は塗る画素だけに働く() {
    let _lock = common::lock();
    let dx = init();
    let figure = Picture::figure();
    let painted = figure.clone().paint(size_rect(12, 9), (2, 2), Some(WALL));
    // 0の画素だけを塗る。
    let hidden = |i: usize| i.is_multiple_of(3) || i % 7 == 2;
    let data = (0..12 * 9)
        .map(|i| if hidden(i) { 255 } else { 0 })
        .collect();
    let mask = Mask::from_data(12, 9, data).unwrap();
    figure.draw(&dx);
    dx.create_mask_screen().unwrap();
    dx.draw_mask(0, 0, &mask, MaskTransMode::None).unwrap();
    paint(&dx, (2, 2), Some(WALL));
    let mut expected = figure.clone();
    for (i, pixel) in expected.pixels.iter_mut().enumerate() {
        if !hidden(i) {
            *pixel = painted.pixels[i];
        }
    }
    assert_ne!(expected, painted);
    assert_ne!(expected, figure);
    assert_picture(&screen_picture(&dx), &expected, "");
}

fn screen_options(alpha_channel: bool, format: ChannelFormat) -> ScreenOptions {
    ScreenOptions {
        alpha_channel,
        channel_format: format,
        ..Default::default()
    }
}

/// 形式にない成分だけが違う色は、同じ色とみなす。
#[test]
fn どの形式の描画先も塗る() {
    let _lock = common::lock();
    let dx = init();
    let all = size_rect(12, 9);
    let mut formats = vec![
        (
            screen_options(false, format(4, ChannelType::U8)),
            GraphColorBitDepth::Bit16,
        ),
        (
            screen_options(false, format(4, ChannelType::U8)),
            GraphColorBitDepth::Bit32,
        ),
    ];
    for channel_type in [
        ChannelType::U8,
        ChannelType::U16,
        ChannelType::F16,
        ChannelType::F32,
    ] {
        for num in [1, 2, 4] {
            let options = screen_options(true, format(num, channel_type));
            formats.push((options, GraphColorBitDepth::default()));
        }
    }
    // 5ビットや6ビットで正確に表せない色を含む。
    for wall in [
        WALL,
        [100, 77, 201, 255],
        [3, 5, 2, 255],
        [250, 251, 254, 255],
    ] {
        for (options, color_bit_depth) in &formats {
            let options = GraphOptions {
                draw_valid: Some(*options),
                color_bit_depth: *color_bit_depth,
                ..Default::default()
            };
            let graph = dx.make_graph_with_options(12, 9, &options).unwrap();
            let name = format!("{:?} {wall:?}", dx.graph_texture_format(&graph));
            let mut figure = Picture::figure();
            for pixel in &mut figure.pixels {
                *pixel = match *pixel {
                    WALL => wall,
                    // 壁とは、すべての成分が大きく違う色。
                    PAPER => wall.map(|value| value.wrapping_add(128)),
                    _ => wall.map(|value| value.wrapping_add(90)),
                };
            }
            dx.set_draw_screen(&graph).unwrap();
            let run = |figure: &Picture| {
                figure.draw(&dx);
                graph_picture(&dx, &graph, 0, 0)
            };
            for (start, boundary) in [((2, 2), Some(wall)), ((2, 2), None), ((0, 0), Some(wall))] {
                let expected = run(&figure.clone().paint(all, start, boundary));
                let before = run(&figure);
                assert_ne!(before, expected, "{name}");
                paint(&dx, start, boundary);
                assert_picture(
                    &graph_picture(&dx, &graph, 0, 0),
                    &expected,
                    &format!("{name} {start:?}"),
                );
            }
            dx.set_draw_screen(DrawScreen::Back).unwrap();
        }
    }
}

fn format(num: u8, channel_type: ChannelType) -> ChannelFormat {
    ChannelFormat::new(num, channel_type).unwrap()
}

/// R5G6B5の描画先に同じ色で描いた線を、すべての値で境界と見分ける。
#[test]
fn 十六ビットの描画先でもどの値の境界も見分ける() {
    let _lock = common::lock();
    let dx = init();
    let options = GraphOptions {
        color_bit_depth: GraphColorBitDepth::Bit16,
        draw_valid: Some(ScreenOptions::default()),
        ..Default::default()
    };
    let graph = dx.make_graph_with_options(3, 1, &options).unwrap();
    assert_eq!(
        dx.graph_texture_format(&graph),
        Ok(ColorData::R5G6B5.into())
    );
    dx.set_draw_screen(&graph).unwrap();
    for value in 0..=255 {
        let wall = [value, value, 255 - value, 255];
        let paper = wall.map(|value: u8| value.wrapping_add(128));
        clear(&dx, paper);
        dx.draw_pixel((1, 0), color(wall)).unwrap();
        let before = graph_picture(&dx, &graph, 0, 0);
        dx.paint((0, 0), color(WALL), Some(color(wall))).unwrap();
        let after = graph_picture(&dx, &graph, 0, 0);
        assert_eq!(after.pixels[0], WALL, "{value}");
        assert_eq!(after.pixels[1..], before.pixels[1..], "{value}");
    }
}

/// R5G6B5の描画先で、1つの成分が1段階だけ違う画素を、境界とみなさない。
#[test]
fn 十六ビットの描画先でも隣の段階と区別する() {
    let _lock = common::lock();
    let dx = init();
    let options = GraphOptions {
        color_bit_depth: GraphColorBitDepth::Bit16,
        draw_valid: Some(ScreenOptions::default()),
        ..Default::default()
    };
    let graph = dx.make_graph_with_options(3, 1, &options).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    for (channel, max) in [(0, 31), (1, 63), (2, 31)] {
        for level in 0..max {
            // 段階を8ビットに広げた値。描くと、元の段階になる。
            let wide = |level: u32| ((level * 255 + max / 2) / max) as u8;
            let mut near: Rgba = [255, 0, 255, 255];
            let mut wall = near;
            near[channel] = wide(level);
            wall[channel] = wide(level + 1);
            for (paper, wall) in [(near, wall), (wall, near)] {
                clear(&dx, paper);
                dx.draw_pixel((1, 0), color(wall)).unwrap();
                let boundary = dx.get_pixel(1, 0).unwrap();
                assert_ne!(dx.get_pixel(0, 0), Ok(boundary));
                let before = graph_picture(&dx, &graph, 0, 0);
                // 背景とも、隣の段階とも違う色。
                let paint = [0, 255, 0, 255];
                for boundary in [Some(boundary), None] {
                    clear(&dx, paper);
                    dx.draw_pixel((1, 0), color(wall)).unwrap();
                    dx.paint((0, 0), color(paint), boundary).unwrap();
                    let after = graph_picture(&dx, &graph, 0, 0);
                    let name = format!("{channel} {level} {boundary:?}");
                    assert_eq!(after.pixels[0], paint, "{name}");
                    assert_eq!(after.pixels[1..], before.pixels[1..], "{name}");
                }
            }
        }
    }
}

#[test]
fn 小数の描画先では近い値だけを同じ色とみなす() {
    let _lock = common::lock();
    let dx = init();
    let options = GraphOptions {
        draw_valid: Some(screen_options(true, format(4, ChannelType::F32))),
        ..Default::default()
    };
    let step = 1.0 / 255.0;
    let gray = |value: f32| ColorF::new(value, value, value, 1.0);
    let base = 100.0 * step;
    // 左端から塗り、2番目の値が境界か、同じ色とみなされるか。
    for (values, boundary, painted) in [
        ([0.0, base, 0.0], Some(100), 1),
        ([0.0, base + 0.4 * step, 0.0], Some(100), 1),
        ([0.0, base - 0.4 * step, 0.0], Some(100), 1),
        ([0.0, base + 0.6 * step, 0.0], Some(100), 3),
        ([0.0, base - 0.6 * step, 0.0], Some(100), 3),
        // 範囲の外の値は、端の値とみなす。
        ([0.5, 7.0, 0.5], Some(255), 1),
        ([0.5, -7.0, 0.5], Some(0), 1),
        ([0.5, f32::INFINITY, 0.5], Some(255), 1),
        ([0.5, f32::NAN, 0.5], Some(0), 1),
        ([base, base + 0.4 * step, base - 0.6 * step], None, 2),
        ([3.0, 1.0, 0.99], None, 2),
        ([f32::NAN, 0.0, 0.5], None, 2),
    ] {
        let mut image = BaseImage::new(3, 1, format(4, ChannelType::F32).into()).unwrap();
        for (x, value) in (0..).zip(values) {
            image.set_pixel_f(x, 0, gray(value)).unwrap();
        }
        let graph = dx.create_graph(&image, &options).unwrap();
        dx.set_draw_screen(&graph).unwrap();
        let boundary = boundary.map(|value| color([value, value, value, 255]));
        dx.paint((0, 0), color(WALL), boundary).unwrap();
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        let actual = read_back_graph_surface(&dx, &graph, 0, 0).unwrap();
        for (x, value) in (0..).zip(values) {
            let actual = actual.get_pixel_f(x, 0).unwrap().r;
            // 塗らなかった画素の値は、少しも変わらない。
            let expected = if x < painted { 1.0 } else { value };
            assert_eq!(actual.to_bits(), expected.to_bits(), "{values:?} {x}");
        }
    }
}

/// 色の成分が1つだけ違う画素も、境界と区別する。
#[test]
fn 一つの成分だけが違う色も区別する() {
    let _lock = common::lock();
    let dx = init();
    for channel in 0..3 {
        for step in [1, -1] {
            let boundary = [100, 150, 200, 255];
            let mut near: Rgba = boundary;
            near[channel] = near[channel].wrapping_add_signed(step);
            clear(&dx, OTHER);
            dx.draw_pixel((1, 0), color(near)).unwrap();
            dx.set_draw_area(Rect::new(0, 0, 4, 1));
            dx.draw_pixel((2, 0), color(boundary)).unwrap();
            paint(&dx, (0, 0), Some(boundary));
            assert_eq!(
                screen_picture(&dx).pixels[..4],
                [PAINT, PAINT, boundary, OTHER],
                "{channel} {step}"
            );
            dx.draw_pixel((1, 0), color(near)).unwrap();
            paint(&dx, (2, 0), None);
            assert_eq!(
                screen_picture(&dx).pixels[..4],
                [PAINT, near, PAINT, OTHER],
                "{channel} {step}"
            );
            dx.set_draw_area(size_rect(12, 9));
        }
    }
}

#[test]
fn キューブマップの面と小さいミップマップを塗る() {
    let _lock = common::lock();
    let dx = init();
    let graph = dx
        .make_graph_with_options(
            16,
            16,
            &GraphOptions {
                cube_map: true,
                draw_valid: Some(ScreenOptions {
                    mip_levels: 3,
                    ..screen_options(true, format(4, ChannelType::U8))
                }),
                ..Default::default()
            },
        )
        .unwrap();
    let targets = [(0, 0), (0, 1), (3, 0), (5, 2)];
    let figure = |mip_level: u32| {
        let size = 16 >> mip_level;
        let pixels = (0..size * size)
            .map(|i| match (i % size, i / size) {
                (x, y) if x == size / 2 && y != 0 => WALL,
                (x, y) if y == size / 2 && x != 0 => WALL,
                _ => PAPER,
            })
            .collect();
        picture(size, pixels)
    };
    let set_target = |(surface, mip_level): (u32, u32)| {
        dx.set_draw_screen(GraphSurface {
            graph: graph.clone(),
            surface,
            mip_level,
        })
        .unwrap();
    };
    for target in targets {
        set_target(target);
        figure(target.1).draw(&dx);
    }
    for target in targets {
        set_target(target);
        // 上の端と左の端だけでつながる。
        paint(&dx, (1, 1), Some(WALL));
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    for (surface, mip_level) in targets {
        let size = 16 >> mip_level;
        let expected = figure(mip_level).paint(size_rect(size, size), (1, 1), Some(WALL));
        assert!(expected.pixels.contains(&PAPER));
        assert_picture(
            &graph_picture(&dx, &graph, surface, mip_level),
            &expected,
            "",
        );
    }
}

#[test]
fn マルチサンプルの描画先を塗る() {
    let _lock = common::lock();
    let multi_sample = MultiSample {
        samples: 4,
        quality: 0,
    };
    let dx = common::builder()
        .graph_mode(12, 9)
        .full_scene_anti_aliasing_mode(multi_sample)
        .init()
        .unwrap();
    assert_eq!(draw_screen_multi_sample(&dx).unwrap().samples, 4);
    let figure = Picture::figure();
    figure.draw(&dx);
    paint(&dx, (2, 2), Some(WALL));
    // 画素の中のすべての点を塗る。
    let expected = figure.paint(size_rect(12, 9), (2, 2), Some(WALL));
    assert_picture(&screen_picture(&dx), &expected, "");
}

/// 原典の記憶領域(8000個)と、1回に描く数の上限を超える形。
#[test]
fn 細かい形でもすべて塗る() {
    let _lock = common::lock();
    let (width, height) = (320, 240);
    let dx = common::builder().graph_mode(width, height).init().unwrap();
    // 縦の線で区切った櫛の形。それぞれの行に、つながらない範囲が160個できる。
    let comb = |x: u32, y: u32| if x % 2 == 1 && y != 0 { WALL } else { PAPER };
    // 乱雑に置いた点。
    let scattered = |x: u32, y: u32| {
        let hash =
            (x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77)).wrapping_mul(0xc2b2_ae3d);
        if (hash >> 16) % 100 < 35 { WALL } else { PAPER }
    };
    for (name, pixel) in [
        ("櫛", &comb as &dyn Fn(u32, u32) -> Rgba),
        ("点", &scattered),
    ] {
        let pixels = (0..width * height)
            .map(|i| pixel(i % width, i / width))
            .collect();
        let figure = picture(width, pixels);
        let start = (0..)
            .map(|x| (160 + x, 120))
            .find(|&(x, y)| figure.clone().at(x, y) == &PAPER)
            .unwrap();
        let all = size_rect(width, height);
        let expected = figure.clone().paint(all, start, Some(WALL));
        let count = (expected.pixels.chunks(width as usize))
            .map(|row| {
                row.chunk_by(|a, b| a == b)
                    .filter(|run| run[0] == PAINT)
                    .count()
            })
            .sum::<usize>();
        assert!(count > 8000, "{name}: 範囲が{count}個しかない");
        for boundary in [Some(WALL), None] {
            figure.draw(&dx);
            paint(&dx, start, boundary);
            assert_picture(
                &screen_picture(&dx),
                &expected,
                &format!("{name} {boundary:?}"),
            );
        }
    }
}
