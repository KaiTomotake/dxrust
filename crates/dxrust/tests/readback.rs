//! 描いた内容の読み取りと保存、イメージの描画の試験。
//!
//! 期待値は、描画の計算式と、原典の`DxGraphics.cpp`から決めた。

#![cfg(windows)]

mod common;

use std::fs;

use common::{
    TempDir,
    assert_pixels,
    graph::{Rgba, alpha_graph, base_image, clear, color, draw_raw, opaque_graph, rgba, screen},
};
use dxrust::{
    BaseImage,
    BlendMode,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    ColorU8,
    CompressedFormat,
    CoreError,
    DrawScreen,
    Dx,
    Error,
    Graph,
    GraphColorBitDepth,
    GraphImage,
    GraphOptions,
    GraphSurface,
    GraphicsError,
    ImageError,
    ImageFileError,
    ImageSaveType,
    JpegSampling,
    LoadImageOptions,
    MultiSample,
    Rect,
    ScreenOptions,
    TextureFormat,
    TextureImage,
    testing::{draw_screen_multi_sample, read_back_graph_surface},
};

const BACK: Rgba = [9, 8, 7, 6];
const RED: Rgba = [200, 0, 40, 255];
const BLUE: Rgba = [40, 80, 120, 255];

const MSAA: MultiSample = MultiSample {
    samples: 4,
    quality: 0,
};

const PNG: ImageSaveType = ImageSaveType::Png {
    compression_level: 6,
};

fn image_error<T>(error: ImageError) -> Result<T, Error> {
    Err(Error::Core(CoreError::Image(error)))
}

/// `name`の引数が不正なエラーか。
#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, expected: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, expected),
        result => panic!("引数のエラーにならない: {result:?}"),
    }
}

fn channels(num: u8, channel_type: ChannelType) -> ChannelFormat {
    ChannelFormat::new(num, channel_type).unwrap()
}

fn draw_valid(screen: ScreenOptions) -> GraphOptions {
    GraphOptions {
        draw_valid: Some(screen),
        ..Default::default()
    }
}

/// 画素ごとに違う色。黒を含まない。
fn pattern(x: u32, y: u32) -> Rgba {
    [
        (x * 31 + 10) as u8,
        (y * 37 + 20) as u8,
        (x * 7 + y * 11 + 5) as u8,
        (x * 5 + y * 17 + 60) as u8,
    ]
}

fn opaque([r, g, b, _]: Rgba) -> Rgba {
    [r, g, b, 255]
}

fn rect_pixels(rect: Rect, pixel: impl Fn(u32, u32) -> Rgba) -> Vec<Rgba> {
    (rect.top..rect.bottom)
        .flat_map(|y| (rect.left..rect.right).map(move |x| (x as u32, y as u32)))
        .map(|(x, y)| pixel(x, y))
        .collect()
}

fn size_rect(width: u32, height: u32) -> Rect {
    Rect::new(0, 0, width as i32, height as i32)
}

/// `pattern`を並べた、アルファを持つイメージ。
fn pattern_image(width: u32, height: u32) -> BaseImage {
    let pixels = rect_pixels(size_rect(width, height), pattern);
    base_image(ColorData::ARGB8, width, &pixels)
}

/// 現在の描画先の全体を、アルファも含めて`pattern`にする。
fn draw_pattern(dx: &Dx) {
    let (width, height) = dx.draw_screen_size();
    draw_raw(dx, width, &rect_pixels(size_rect(width, height), pattern));
}

fn image_pixels(image: &BaseImage) -> Vec<Rgba> {
    let size = size_rect(image.width(), image.height());
    rect_pixels(size, |x, y| {
        rgba(image.get_pixel(x as i32, y as i32).unwrap())
    })
}

fn graph_pixels(dx: &Dx, graph: &Graph, surface: u32, mip_map: u32) -> Vec<Rgba> {
    image_pixels(&read_back_graph_surface(dx, graph, surface, mip_map).unwrap())
}

/// すべての面とミップマップを、違う内容で描けるキューブマップ。
fn cube_map(dx: &Dx, size: u32, mip_levels: u32) -> Graph {
    let options = GraphOptions {
        cube_map: true,
        ..draw_valid(ScreenOptions {
            alpha_channel: true,
            mip_levels,
            ..Default::default()
        })
    };
    dx.make_graph_with_options(size, size, &options).unwrap()
}

/// 面とミップマップごとに違う、画素の色。
fn part_pattern(surface: u32, mip_level: u32) -> impl Fn(u32, u32) -> Rgba {
    move |x, y| {
        let [r, g, b, a] = pattern(x, y);
        [r, g, b + (surface * 20) as u8, a + (mip_level * 9) as u8]
    }
}

/// `graph`のすべての面とミップマップに、`part_pattern`を描く。
fn draw_parts(dx: &Dx, graph: &Graph, size: u32, surface_num: u32, mip_levels: u32) {
    for surface in 0..surface_num {
        for mip_level in 0..mip_levels {
            set_part(dx, graph, surface, mip_level);
            let size = size >> mip_level;
            let pixels = rect_pixels(size_rect(size, size), part_pattern(surface, mip_level));
            draw_raw(dx, size, &pixels);
        }
    }
}

fn set_part(dx: &Dx, graph: &Graph, surface: u32, mip_level: u32) {
    dx.set_draw_screen(GraphSurface {
        graph: graph.clone(),
        surface,
        mip_level,
    })
    .unwrap();
}

/// 描画先にできる画像の、すべての形式の設定。
fn screen_options() -> Vec<GraphOptions> {
    let mut options = vec![
        draw_valid(ScreenOptions::default()),
        GraphOptions {
            color_bit_depth: GraphColorBitDepth::Bit16,
            ..draw_valid(ScreenOptions::default())
        },
    ];
    for channel_type in [
        ChannelType::U8,
        ChannelType::U16,
        ChannelType::F16,
        ChannelType::F32,
    ] {
        for num in [1, 2, 4] {
            options.push(draw_valid(ScreenOptions {
                alpha_channel: true,
                channel_format: channels(num, channel_type),
                ..Default::default()
            }));
        }
    }
    options
}

#[test]
fn 画素の色を1つずつ読む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(7, 5).init().unwrap();
    clear(&dx, BACK);
    for draw_screen in [DrawScreen::Back, DrawScreen::Front] {
        dx.set_draw_screen(draw_screen).unwrap();
        draw_pattern(&dx);
        for (x, y) in [(0, 0), (6, 0), (0, 4), (6, 4), (3, 2)] {
            let expected = pattern(x, y);
            let [r, g, b, a] = expected.map(|value| f32::from(value) / 255.0);
            let (x, y) = (x as i32, y as i32);
            // アルファは255になる。
            assert_eq!(dx.get_pixel(x, y), Ok(color(opaque(expected))));
            assert_eq!(dx.get_pixel_f(x, y), Ok(ColorF::new(r, g, b, a)));
        }
    }

    // まだ描いていないものも読む。読んだ後も、続けて描ける。
    dx.draw_pixel((3, 2), color(RED)).unwrap();
    assert_eq!(dx.get_pixel(3, 2), Ok(color(RED)));
    dx.draw_pixel((4, 2), color(BLUE)).unwrap();
    assert_pixels(&screen(&dx), |x, y| match (x, y) {
        (3, 2) => RED,
        (4, 2) => BLUE,
        _ => pattern(x, y),
    });

    for (x, y) in [
        (-1, 0),
        (0, -1),
        (7, 0),
        (0, 5),
        (i32::MIN, 0),
        (0, i32::MAX),
        (i32::MAX, i32::MAX),
    ] {
        assert_eq!(
            dx.get_pixel(x, y),
            image_error(ImageError::OutOfRange { x, y })
        );
        let result = dx.get_pixel_f(x, y);
        assert_eq!(result, image_error(ImageError::OutOfRange { x, y }));
    }
}

/// 値をそのまま持つ画像を描画先にして、形式ごとの読み方を確かめる。
#[test]
fn どの形式の描画先も読む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(8, 8).init().unwrap();
    // R5G6B5でも正確に表せる値。0、255のほかは、5ビットと6ビットの値を8ビットに広げたもの。
    let pixels = [
        [255, 0, 132, 90],
        [0, 255, 255, 200],
        [132, 130, 0, 0],
        [255, 255, 132, 255],
    ];
    for options in screen_options() {
        let graph = dx.make_graph_with_options(2, 2, &options).unwrap();
        let TextureFormat::Normal(color_data) = dx.graph_texture_format(&graph).unwrap() else {
            unreachable!("描画先にできる画像は圧縮形式にならない");
        };
        dx.set_draw_screen(&graph).unwrap();
        draw_raw(&dx, 2, &pixels);

        let image = dx.get_draw_screen_base_image(size_rect(2, 2)).unwrap();
        assert_eq!(image.color_data(), color_data);
        let (num, tolerance) = match color_data {
            ColorData::Channels(format) => match format.channel_type() {
                // 8ビットの値を255で割った値を、浮動小数点数で表すときの誤差。
                ChannelType::F16 => (format.channel_num(), 1.0 / 2048.0),
                ChannelType::F32 => (format.channel_num(), 1e-6),
                _ => (format.channel_num(), 0.0),
            },
            // 5ビットと6ビットの値を、8ビットに広げたときの誤差。
            ColorData::R5G6B5 => (3, 0.5 / 255.0),
            _ => (3, 0.0),
        };
        for (i, pixel) in (0..).zip(pixels) {
            let (x, y) = (i % 2, i / 2);
            let actual = dx.get_pixel_f(x, y).unwrap();
            let actual = [actual.r, actual.g, actual.b, actual.a];
            for channel in 0..4 {
                let expected = if channel < usize::from(num) {
                    f32::from(pixel[channel]) / 255.0
                } else {
                    1.0
                };
                let difference = (actual[channel] - expected).abs();
                assert!(
                    difference <= tolerance,
                    "{color_data:?} ({x}, {y}) {channel}: {} {expected}",
                    actual[channel]
                );
            }
            let from_image = image.get_pixel(x, y).unwrap();
            let expected = ColorU8 {
                a: 255,
                ..from_image
            };
            assert_eq!(dx.get_pixel(x, y), Ok(expected), "{color_data:?}");
            if tolerance == 0.0 {
                let mut expected = pixel;
                expected[usize::from(num)..].fill(255);
                assert_eq!(rgba(from_image), expected, "{color_data:?}");
            }
        }
    }
}

#[test]
fn 小数の描画先では範囲の外の値も読む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(8, 8).init().unwrap();
    let options = draw_valid(ScreenOptions {
        alpha_channel: true,
        channel_format: channels(4, ChannelType::F32),
        ..Default::default()
    });
    let mut image =
        BaseImage::new(2, 1, options.draw_valid.unwrap().channel_format.into()).unwrap();
    let value = ColorF::new(1.5, -0.25, 0.5, 3.0);
    image.set_pixel_f(1, 0, value).unwrap();
    let graph = dx.create_graph(&image, &options).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    assert_eq!(dx.get_pixel_f(1, 0), Ok(value));
    // 255を掛けて、小数を切り捨てる。
    assert_eq!(dx.get_pixel(1, 0), Ok(ColorU8::new(255, 0, 127, 255)));
}

#[test]
fn マルチサンプルの描画先から最新の内容を読む() {
    let _lock = common::lock();
    let dx = common::builder()
        .graph_mode(16, 12)
        .full_scene_anti_aliasing_mode(MSAA)
        .init()
        .unwrap();
    let graph = dx
        .make_graph_with_options(
            16,
            12,
            &draw_valid(ScreenOptions {
                alpha_channel: true,
                multi_sample: MSAA,
                mip_levels: 2,
                ..Default::default()
            }),
        )
        .unwrap();
    let rect = size_rect(16, 12);
    for draw_screen in [DrawScreen::Back, (&graph).into()] {
        let is_back = matches!(draw_screen, DrawScreen::Back);
        dx.set_draw_screen(draw_screen).unwrap();
        assert_eq!(draw_screen_multi_sample(&dx).unwrap().samples, 4);
        clear(&dx, BACK);
        assert_eq!(dx.get_pixel(15, 0), Ok(color(opaque(BACK))));
        // 斜めの縁の画素は、中の点の平均になる。
        dx.draw_triangle([(0, 0), (16, 0), (0, 12)], color(RED), true)
            .unwrap();
        // ほかの関数が内容を反映する前に、写す。
        let copy = dx.make_screen(16, 12, true).unwrap();
        dx.get_draw_screen_graph(rect, &copy).unwrap();
        dx.draw_pixel((15, 11), color(BLUE)).unwrap();
        let image = dx.get_draw_screen_base_image(rect).unwrap();
        dx.draw_pixel((15, 11), color(BACK)).unwrap();
        assert_eq!(dx.get_pixel(15, 11), Ok(color(opaque(BACK))));
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        let middle = |&pixel: &Rgba| pixel != RED && pixel != BACK;
        let mut expected = if is_back {
            screen(&dx).pixels
        } else {
            graph_pixels(&dx, &graph, 0, 0)
        };
        let last = 16 * 12 - 1;
        assert!(expected[..last].iter().any(middle), "縁の画素がない");
        assert_eq!(expected[0], RED);
        // 最後に描いた点は、アルファが違うことがある。
        let copied = graph_pixels(&dx, &copy, 0, 0);
        assert_eq!(copied[..last], expected[..last]);
        assert_eq!(copied[last], BACK);
        expected[last] = BLUE;
        assert_eq!(image_pixels(&image), expected);
    }
}

#[test]
fn キューブマップの面と小さいミップマップを読む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(8, 8).init().unwrap();
    let dir = TempDir::new();
    let graph = cube_map(&dx, 8, 3);
    draw_parts(&dx, &graph, 8, 6, 3);
    for surface in 0..6 {
        for mip_level in 0..3 {
            set_part(&dx, &graph, surface, mip_level);
            let name = format!("面{surface} ミップマップ{mip_level}");
            let expected = part_pattern(surface, mip_level);
            let size = 8 >> mip_level;
            assert_eq!(dx.draw_screen_size(), (size, size));
            let image = dx
                .get_draw_screen_base_image(size_rect(size, size))
                .unwrap();
            let all = rect_pixels(size_rect(size, size), &expected);
            assert_eq!(image_pixels(&image), all, "{name}");
            assert_eq!(
                dx.get_pixel(size as i32 - 1, 1),
                Ok(color(opaque(expected(size - 1, 1)))),
                "{name}"
            );
            assert_eq!(
                dx.get_pixel(size as i32, 0),
                image_error(ImageError::OutOfRange {
                    x: size as i32,
                    y: 0
                }),
                "{name}"
            );

            // 左上から始まらない範囲。
            let rect = Rect::new(1, 0, size as i32, size as i32 - 1);
            let part = rect_pixels(rect, &expected);
            for dest in [
                dx.make_screen(rect.width(), rect.height(), true).unwrap(),
                dx.create_graph(
                    &BaseImage::new(rect.width(), rect.height(), ColorData::ARGB8).unwrap(),
                    &GraphOptions::default(),
                )
                .unwrap(),
            ] {
                dx.get_draw_screen_graph(rect, &dest).unwrap();
                assert_eq!(graph_pixels(&dx, &dest, 0, 0), part, "{name}");
            }
            let path = dir.0.join("part.png");
            dx.save_draw_screen(rect, &path, PNG).unwrap();
            let image = dx
                .create_base_image_to_file(&path, &LoadImageOptions::default())
                .unwrap();
            assert_eq!(image_pixels(&image), part, "{name}");
        }
    }
    // 読んでも、元の内容は変わらない。
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    for surface in 0..6 {
        for mip_level in 0..3 {
            let size = 8 >> mip_level;
            let expected = rect_pixels(size_rect(size, size), part_pattern(surface, mip_level));
            assert_eq!(graph_pixels(&dx, &graph, surface, mip_level), expected);
        }
    }
}

/// 描画先の内側にない範囲。
fn outside_rects(width: i32, height: i32) -> Vec<Rect> {
    vec![
        Rect::new(0, 0, width + 1, height),
        Rect::new(0, 0, width, height + 1),
        Rect::new(-1, 0, 2, 2),
        Rect::new(0, -1, 2, 2),
        Rect::new(1, 1, 1, 3),
        Rect::new(1, 1, 3, 1),
        Rect::new(3, 1, 1, 3),
        Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX),
        Rect::new(i32::MAX - 1, 0, i32::MAX, 1),
    ]
}

#[test]
fn 描画先の一部をイメージに取り出す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(9, 7).init().unwrap();
    draw_pattern(&dx);
    let channels = ColorData::Channels(channels(4, ChannelType::U8));
    for rect in [
        size_rect(9, 7),
        Rect::new(2, 1, 7, 5),
        Rect::new(8, 6, 9, 7),
        Rect::new(0, 3, 9, 4),
    ] {
        let image = dx.get_draw_screen_base_image(rect).unwrap();
        assert_eq!(
            (image.width(), image.height()),
            (rect.width(), rect.height())
        );
        assert_eq!(image.color_data(), channels);
        assert_eq!(image_pixels(&image), rect_pixels(rect, pattern), "{rect:?}");
    }
    for rect in outside_rects(9, 7) {
        let result = dx.get_draw_screen_base_image(rect).map(drop);
        assert_eq!(result, image_error(ImageError::InvalidRect(rect)));
    }
}

#[test]
fn 描画先の一部を用意したイメージに写す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(9, 7).init().unwrap();
    draw_pattern(&dx);
    let rect = Rect::new(2, 1, 6, 4);
    let fill = [1, 2, 3, 4];
    for (dest_x, dest_y) in [(0, 0), (2, 3), (1, 2)] {
        // 行の間に余白のあるイメージ。
        let mut data = vec![0xee; 40 * 6];
        let mut dest = BaseImage::from_raw(6, 6, ColorData::ARGB8, 40, &mut data[..]).unwrap();
        dest.fill(color(fill));
        dx.get_draw_screen_base_image_dest_pos(rect, &mut dest, dest_x, dest_y)
            .unwrap();
        for y in 0..6 {
            for x in 0..6 {
                let (source_x, source_y) = (x - dest_x, y - dest_y);
                let expected = if (0..4).contains(&source_x) && (0..3).contains(&source_y) {
                    pattern(source_x as u32 + 2, source_y as u32 + 1)
                } else {
                    fill
                };
                assert_eq!(dest.get_pixel(x, y), Ok(color(expected)), "({x}, {y})");
            }
        }
        for line in data.chunks(40) {
            assert_eq!(line[24..], [0xee; 16], "余白に書き込んだ");
        }
    }

    // 形式の変換。
    let mut dest = BaseImage::new(4, 3, ColorData::RGB8).unwrap();
    dx.get_draw_screen_base_image_dest_pos(rect, &mut dest, 0, 0)
        .unwrap();
    let expected = rect_pixels(rect, |x, y| opaque(pattern(x, y)));
    assert_eq!(image_pixels(&dest), expected);

    let filled = [fill; 25];
    let mut dest = base_image(ColorData::ARGB8, 5, &filled);
    for rect in outside_rects(9, 7) {
        assert_eq!(
            dx.get_draw_screen_base_image_dest_pos(rect, &mut dest, 0, 0),
            image_error(ImageError::InvalidRect(rect))
        );
    }
    for (x, y, right, bottom) in [
        (-1, 0, 3, 3),
        (0, -1, 4, 2),
        (2, 0, 6, 3),
        (0, 3, 4, 6),
        (i32::MAX, 0, i32::MAX, 3),
        (0, i32::MIN, 4, i32::MIN + 3),
    ] {
        assert_eq!(
            dx.get_draw_screen_base_image_dest_pos(rect, &mut dest, x, y),
            image_error(ImageError::InvalidRect(Rect::new(x, y, right, bottom)))
        );
    }
    assert_eq!(image_pixels(&dest), filled);
}

#[test]
fn 描画先の一部を画像に写す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(9, 7).init().unwrap();
    draw_pattern(&dx);
    // 描画の設定は使わない。
    dx.set_draw_bright(10, 20, 30);
    dx.set_draw_area(Rect::new(0, 0, 1, 1));
    let rect = Rect::new(2, 1, 6, 5);
    let expected = rect_pixels(rect, pattern);
    let opaque_pixels: Vec<_> = expected.iter().copied().map(opaque).collect();
    let alpha = GraphOptions {
        alpha_channel: true,
        ..Default::default()
    };
    let mip_maps = |multi_sample| {
        draw_valid(ScreenOptions {
            alpha_channel: true,
            mip_levels: 3,
            multi_sample,
            ..Default::default()
        })
    };
    for (options, expected) in [
        (alpha.clone(), &expected),
        (GraphOptions::default(), &expected),
        (mip_maps(MultiSample::default()), &expected),
        (mip_maps(MSAA), &expected),
        (draw_valid(ScreenOptions::default()), &opaque_pixels),
    ] {
        let graph = dx.make_graph_with_options(4, 4, &options).unwrap();
        dx.get_draw_screen_graph(rect, &graph).unwrap();
        assert_eq!(&graph_pixels(&dx, &graph, 0, 0), expected, "{options:?}");
        // 写した後に描いたものは、写した画像に影響しない。
        dx.draw_pixel((2, 1), color(RED)).unwrap();
        assert_eq!(&graph_pixels(&dx, &graph, 0, 0), expected, "{options:?}");
        dx.set_draw_area(size_rect(9, 7));
        dx.set_draw_bright(255, 255, 255);
        draw_pattern(&dx);
        dx.set_draw_bright(10, 20, 30);
        dx.set_draw_area(Rect::new(0, 0, 1, 1));
    }

    // 小さいミップマップも作り直す。
    clear(&dx, BACK);
    dx.set_draw_area(size_rect(9, 7));
    clear(&dx, BACK);
    let graph = dx.make_graph_with_options(4, 4, &mip_maps(MSAA)).unwrap();
    dx.get_draw_screen_graph(rect, &graph).unwrap();
    for (mip_map, count) in [(0, 16), (1, 4), (2, 1)] {
        assert_eq!(graph_pixels(&dx, &graph, 0, mip_map), vec![BACK; count]);
    }
    // マルチサンプルの画像では、写した内容が、続けて描いても残る。
    dx.set_draw_screen(&graph).unwrap();
    dx.set_draw_bright(255, 255, 255);
    dx.draw_pixel((1, 1), color(RED)).unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    let mut expected = [BACK; 16];
    expected[5] = RED;
    assert_eq!(graph_pixels(&dx, &graph, 0, 0), expected);
}

#[test]
fn 画像の一部を使う画像にはその範囲だけに写す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(9, 7).init().unwrap();
    draw_pattern(&dx);
    let rect = Rect::new(4, 2, 7, 4);
    let options = GraphOptions {
        alpha_channel: true,
        ..Default::default()
    };
    for whole in [
        dx.make_screen(6, 5, true).unwrap(),
        dx.make_graph_with_options(6, 5, &options).unwrap(),
    ] {
        dx.fill_graph(&whole, color(BLUE)).unwrap();
        let part = dx.derivation_graph(&whole, Rect::new(2, 1, 5, 3)).unwrap();
        dx.get_draw_screen_graph(rect, &part).unwrap();
        let expected = rect_pixels(size_rect(6, 5), |x, y| {
            if (2..5).contains(&x) && (1..3).contains(&y) {
                pattern(x + 2, y + 1)
            } else {
                BLUE
            }
        });
        assert_eq!(graph_pixels(&dx, &whole, 0, 0), expected);
    }
}

#[test]
fn 描画先にない色の成分は写すと0になる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    let options = GraphOptions {
        alpha_channel: true,
        ..Default::default()
    };
    for (num, expected) in [
        (1, [100, 0, 0, 255]),
        (2, [100, 60, 0, 255]),
        (4, [100, 60, 30, 200]),
    ] {
        let source = dx
            .make_graph_with_options(
                2,
                2,
                &draw_valid(ScreenOptions {
                    alpha_channel: true,
                    channel_format: channels(num, ChannelType::U8),
                    ..Default::default()
                }),
            )
            .unwrap();
        dx.set_draw_screen(&source).unwrap();
        clear(&dx, [100, 60, 30, 200]);
        for dest in [
            dx.make_screen(2, 2, true).unwrap(),
            dx.make_graph_with_options(2, 2, &options).unwrap(),
        ] {
            dx.get_draw_screen_graph(size_rect(2, 2), &dest).unwrap();
            assert_eq!(graph_pixels(&dx, &dest, 0, 0), [expected; 4]);
        }
    }
}

#[test]
fn 画像に写せない組み合わせを拒否する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(9, 7).init().unwrap();
    let dir = TempDir::new();
    clear(&dx, BACK);
    let rect = size_rect(4, 4);
    let graph = dx.make_screen(4, 4, true).unwrap();
    for rect in outside_rects(9, 7) {
        assert_eq!(
            dx.get_draw_screen_graph(rect, &graph),
            image_error(ImageError::InvalidRect(rect))
        );
    }
    for rect in [
        size_rect(5, 4),
        size_rect(4, 5),
        size_rect(3, 4),
        size_rect(4, 3),
    ] {
        assert_invalid(dx.get_draw_screen_graph(rect, &graph), "graph");
    }
    assert_eq!(graph_pixels(&dx, &graph, 0, 0), [[0; 4]; 16]);

    assert_invalid(
        dx.get_draw_screen_graph(rect, &cube_map(&dx, 4, 1)),
        "graph",
    );

    let path = dir.0.join("dxt1.dds");
    let format = CompressedFormat::Dxt1.into();
    let image = TextureImage::new(format, 4, 4, 1, false, vec![0; 8]).unwrap();
    dx.save_texture_image_to_dds(&path, &image).unwrap();
    let compressed = dx.load_graph(&path).unwrap();
    assert_eq!(dx.graph_texture_format(&compressed), Ok(format));
    assert_eq!(
        dx.get_draw_screen_graph(rect, &compressed),
        image_error(ImageError::UnsupportedFormat)
    );

    // 現在の描画先と同じテクスチャの画像。
    let part = dx.derivation_graph(&graph, size_rect(2, 2)).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    assert_invalid(dx.get_draw_screen_graph(rect, &graph), "graph");
    assert_invalid(dx.get_draw_screen_graph(size_rect(2, 2), &part), "graph");
}

/// 24ビットのBMPを読む。画像の処理とは別に、仕様から書いたもの。
fn read_bmp(data: &[u8]) -> (u32, Vec<Rgba>) {
    let int = |at: usize| i32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    assert_eq!(&data[..2], b"BM");
    assert_eq!(data[28], 24, "1画素のビット数");
    let (start, width, height) = (int(10) as usize, int(18) as usize, int(22) as usize);
    let pitch = (width * 3).next_multiple_of(4);
    let pixels = (0..height)
        .flat_map(|y| (0..width).map(move |x| start + (height - 1 - y) * pitch + x * 3))
        .map(|at| [data[at + 2], data[at + 1], data[at], 255])
        .collect();
    (width as u32, pixels)
}

#[test]
fn 描画先を各形式のファイルに保存する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(9, 7).init().unwrap();
    let dir = TempDir::new();
    let rect = Rect::new(1, 2, 8, 6);
    let graph = dx.make_screen(9, 7, true).unwrap();
    let jpeg = |quality, sampling| ImageSaveType::Jpeg { quality, sampling };
    let png = |compression_level| ImageSaveType::Png { compression_level };
    // 裏画面と表画面は、アルファを保存しない。
    for (draw_screen, color_data) in [
        (DrawScreen::Back, ColorData::XRGB8),
        (DrawScreen::Front, ColorData::XRGB8),
        (
            DrawScreen::from(&graph),
            ColorData::Channels(channels(4, ChannelType::U8)),
        ),
    ] {
        dx.set_draw_screen(draw_screen).unwrap();
        draw_pattern(&dx);
        let expected_pixels = rect_pixels(rect, |x, y| {
            if color_data.has_alpha() {
                pattern(x, y)
            } else {
                opaque(pattern(x, y))
            }
        });
        let expected = base_image(color_data, 7, &expected_pixels);
        let path = dir.0.join("画面");
        let other = dir.0.join("expected");

        dx.save_draw_screen(rect, &path, ImageSaveType::default())
            .unwrap();
        let data = fs::read(&path).unwrap();
        let opaque_pixels: Vec<_> = expected_pixels.iter().copied().map(opaque).collect();
        assert_eq!(read_bmp(&data), (7, opaque_pixels));

        for save_type in [ImageSaveType::Bmp, ImageSaveType::Dds, PNG, png(0), png(9)] {
            dx.save_draw_screen(rect, &path, save_type).unwrap();
            let image = dx
                .create_base_image_to_file(&path, &LoadImageOptions::default())
                .unwrap();
            let keeps_alpha = color_data.has_alpha() && save_type != ImageSaveType::Bmp;
            assert_eq!(image.color_data().has_alpha(), keeps_alpha, "{save_type:?}");
            let expected: Vec<_> = (expected_pixels.iter())
                .map(|&pixel| if keeps_alpha { pixel } else { opaque(pixel) })
                .collect();
            assert_eq!(image_pixels(&image), expected, "{save_type:?}");
        }

        // 設定が、そのまま符号化に渡る。
        for level in [0, 1, 6, 9] {
            dx.save_draw_screen(rect, &path, png(level)).unwrap();
            dx.save_base_image_to_png(&other, &expected, level).unwrap();
            assert_eq!(fs::read(&path).unwrap(), fs::read(&other).unwrap());
        }
        for (quality, sampling) in [
            (100, JpegSampling::Sample1x1),
            (80, JpegSampling::Sample2x2),
            (0, JpegSampling::Sample2x1),
        ] {
            dx.save_draw_screen(rect, &path, jpeg(quality, sampling))
                .unwrap();
            dx.save_base_image_to_jpeg(&other, &expected, quality, sampling)
                .unwrap();
            let data = fs::read(&path).unwrap();
            assert_eq!(data[..2], [0xff, 0xd8]);
            assert_eq!(data, fs::read(&other).unwrap());
        }
    }

    // 1色の画像は、JPEGでもほとんど変わらない。
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    clear(&dx, [200, 100, 50, 0]);
    let path = dir.0.join("solid.jpg");
    dx.save_draw_screen(rect, &path, jpeg(100, JpegSampling::Sample1x1))
        .unwrap();
    let image = dx
        .create_base_image_to_file(&path, &LoadImageOptions::default())
        .unwrap();
    assert_eq!((image.width(), image.height()), (7, 4));
    for pixel in image_pixels(&image) {
        for (value, expected) in pixel.into_iter().zip([200, 100, 50, 255]) {
            assert!(u8::abs_diff(value, expected) <= 2, "{pixel:?}");
        }
    }
}

#[test]
fn 保存できないときはエラーを返しファイルを作らない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(9, 7).init().unwrap();
    let dir = TempDir::new();
    clear(&dx, BACK);
    let graph = dx.make_screen(9, 7, true).unwrap();
    let path = dir.0.join("image");
    type Save<'a> = &'a dyn Fn(Rect, &std::path::Path, ImageSaveType) -> Result<(), Error>;
    let saves: [Save<'_>; 2] = [
        &|rect, path, save_type| dx.save_draw_screen(rect, path, save_type),
        &|rect, path, save_type| dx.save_draw_valid_graph(&graph, rect, path, save_type),
    ];
    for save in saves {
        for rect in outside_rects(9, 7) {
            for save_type in [ImageSaveType::Bmp, ImageSaveType::Dds] {
                let result = save(rect, &path, save_type);
                assert_eq!(result, image_error(ImageError::InvalidRect(rect)));
            }
        }
        let rect = size_rect(9, 7);
        let png = ImageSaveType::Png {
            compression_level: 10,
        };
        assert_invalid(save(rect, &path, png), "compression_level");
        let jpeg = ImageSaveType::Jpeg {
            quality: 101,
            sampling: JpegSampling::default(),
        };
        assert_invalid(save(rect, &path, jpeg), "quality");
        assert!(!path.exists());

        let missing = dir.0.join("ない").join("image");
        for save_type in [ImageSaveType::Bmp, ImageSaveType::Dds, PNG] {
            match save(rect, &missing, save_type) {
                Err(Error::ImageFile(ImageFileError::Save { path, .. })) => {
                    assert_eq!(path, missing);
                }
                result => panic!("{save_type:?}: {result:?}"),
            }
        }
    }
}

#[test]
fn 画像の一部を保存する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(9, 7).init().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("image");
    let load = || {
        let image = dx.create_base_image_to_file(&path, &LoadImageOptions::default());
        image_pixels(&image.unwrap())
    };

    // 描画先にしている画像は、まだ描いていない内容も保存する。
    let screen = dx.make_screen(8, 6, true).unwrap();
    dx.set_draw_screen(&screen).unwrap();
    draw_pattern(&dx);
    let normal = dx
        .create_graph(&pattern_image(8, 6), &GraphOptions::default())
        .unwrap();
    for graph in [&screen, &normal] {
        for save_type in [ImageSaveType::Dds, PNG] {
            for rect in [size_rect(8, 6), Rect::new(3, 1, 7, 6)] {
                dx.save_draw_valid_graph(graph, rect, &path, save_type)
                    .unwrap();
                assert_eq!(load(), rect_pixels(rect, pattern), "{save_type:?} {rect:?}");
            }
            // 画像の一部を使う画像では、その左上から数える。
            let part = dx.derivation_graph(graph, Rect::new(2, 1, 7, 5)).unwrap();
            for (rect, source) in [
                (size_rect(5, 4), Rect::new(2, 1, 7, 5)),
                (Rect::new(1, 2, 5, 3), Rect::new(3, 3, 7, 4)),
            ] {
                dx.save_draw_valid_graph(&part, rect, &path, save_type)
                    .unwrap();
                assert_eq!(
                    load(),
                    rect_pixels(source, pattern),
                    "{save_type:?} {rect:?}"
                );
            }
            let outside = size_rect(6, 4);
            assert_eq!(
                dx.save_draw_valid_graph(&part, outside, &path, save_type),
                image_error(ImageError::InvalidRect(outside))
            );
        }
    }

    // アルファを持たない画像。
    let no_alpha = opaque_graph(&dx, 2, &[RED, BLUE]);
    for save_type in [ImageSaveType::Bmp, ImageSaveType::Dds, PNG] {
        dx.save_draw_valid_graph(&no_alpha, size_rect(2, 1), &path, save_type)
            .unwrap();
        assert_eq!(load(), [RED, BLUE]);
    }
}

#[test]
fn 全体をddsに保存するとすべての面とミップマップを含む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(9, 7).init().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("cube.dds");
    let cube = cube_map(&dx, 8, 3);
    draw_parts(&dx, &cube, 8, 6, 3);
    let flat = dx
        .make_graph_with_options(
            8,
            8,
            &draw_valid(ScreenOptions {
                alpha_channel: true,
                mip_levels: 3,
                ..Default::default()
            }),
        )
        .unwrap();
    draw_parts(&dx, &flat, 8, 1, 3);
    for (graph, surface_num) in [(&cube, 6), (&flat, 1)] {
        dx.save_draw_valid_graph(graph, size_rect(8, 8), &path, ImageSaveType::Dds)
            .unwrap();
        let image = dx
            .create_graph_image_to_file(&path, &LoadImageOptions::default())
            .unwrap();
        let GraphImage::TextureImage(image) = image else {
            panic!("面かミップマップがない");
        };
        assert_eq!((image.width(), image.height()), (8, 8));
        assert_eq!(image.graph_data_count(), surface_num);
        assert_eq!(image.mip_map_count(), 3);
        let expected: Vec<_> = (0..surface_num)
            .flat_map(|surface| (0..3).map(move |mip_level| (surface, mip_level)))
            .flat_map(|(surface, mip_level)| {
                let size = 8 >> mip_level;
                rect_pixels(size_rect(size, size), part_pattern(surface, mip_level))
            })
            .flatten()
            .collect();
        // 赤、緑、青、アルファの順の、8ビットずつの形式。
        assert_eq!(image.format(), ColorData::ABGR8.into());
        assert_eq!(image.data(), expected);

        // 一部だけなら、最初の面の最も大きい画像になる。ほかの形式では、全体でも同じ。
        for (rect, save_type) in [
            (Rect::new(0, 0, 8, 7), ImageSaveType::Dds),
            (size_rect(8, 8), PNG),
        ] {
            dx.save_draw_valid_graph(graph, rect, &path, save_type)
                .unwrap();
            let image = dx
                .create_graph_image_to_file(&path, &LoadImageOptions::default())
                .unwrap();
            if let GraphImage::TextureImage(image) = &image {
                assert_eq!((image.graph_data_count(), image.mip_map_count()), (1, 1));
            }
            let image = image.into_base_image().unwrap();
            assert_eq!(image_pixels(&image), rect_pixels(rect, part_pattern(0, 0)));
        }
    }

    let format = CompressedFormat::Dxt1.into();
    let image = TextureImage::new(format, 4, 4, 1, false, vec![0; 8]).unwrap();
    dx.save_texture_image_to_dds(&path, &image).unwrap();
    let compressed = dx.load_graph(&path).unwrap();
    assert_eq!(dx.graph_texture_format(&compressed), Ok(format));
    for save_type in [ImageSaveType::Dds, PNG] {
        for rect in [size_rect(4, 4), size_rect(2, 2)] {
            assert_eq!(
                dx.save_draw_valid_graph(&compressed, rect, &path, save_type),
                image_error(ImageError::UnsupportedFormat)
            );
        }
    }
}

#[test]
fn イメージを描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(6, 5).init().unwrap();
    let count = dx.graph_num();
    let pixels = [[200, 100, 50, 255], [80, 160, 240, 0], RED, BLUE];
    let draw = |x, y, color_data| {
        clear(&dx, BACK);
        dx.draw_base_image(x, y, &base_image(color_data, 2, &pixels))
            .unwrap();
        screen(&dx)
    };
    let at = |x: u32, y: u32, left: i32, top: i32| {
        let (x, y) = (
            i64::from(x) - i64::from(left),
            i64::from(y) - i64::from(top),
        );
        ((0..2).contains(&x) && (0..2).contains(&y)).then(|| pixels[(y * 2 + x) as usize])
    };
    // 描画先からはみ出した部分は描かない。
    for (left, top) in [(2, 1), (-1, -1), (5, 4), (6, 0), (i32::MIN, i32::MAX)] {
        // アルファを持つ形式では、透明な画素を描かない。
        for color_data in [
            ColorData::ARGB8,
            ColorData::Channels(channels(4, ChannelType::U8)),
        ] {
            assert_pixels(&draw(left, top, color_data), |x, y| {
                match at(x, y, left, top) {
                    Some(pixel) if pixel[3] == 255 => pixel,
                    _ => BACK,
                }
            });
        }
        for color_data in [ColorData::XRGB8, ColorData::RGB8] {
            assert_pixels(&draw(left, top, color_data), |x, y| {
                at(x, y, left, top).map_or(BACK, opaque)
            });
        }
    }
    // 描いた後に、画像は残らない。
    assert_eq!(dx.graph_num(), count);
    // 黒も透過しない。
    clear(&dx, BACK);
    dx.draw_base_image(0, 0, &BaseImage::new(6, 5, ColorData::XRGB8).unwrap())
        .unwrap();
    assert_pixels(&screen(&dx), |_, _| [0, 0, 0, 255]);
}

#[test]
fn 余白とパレットと小数のイメージを描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 2).init().unwrap();

    // 行の間に余白がある、画素が後ろにも続くデータ。
    let mut data = [0x7f; 20 * 2 + 5];
    let mut image = BaseImage::from_raw(3, 2, ColorData::ARGB8, 20, &mut data[..]).unwrap();
    for y in 0..2 {
        for x in 0..3 {
            let pixel = color(opaque(pattern(x, y)));
            image.set_pixel(x as i32, y as i32, pixel).unwrap();
        }
    }
    clear(&dx, BACK);
    dx.draw_base_image(0, 0, &image).unwrap();
    assert_pixels(&screen(&dx), |x, y| opaque(pattern(x, y)));

    for alpha in [false, true] {
        let mut image = BaseImage::new(3, 2, ColorData::Palette8 { alpha }).unwrap();
        for (number, pixel) in [(1, RED), (2, [10, 20, 30, 0]), (3, BLUE)] {
            image.set_palette(number, color(pixel)).unwrap();
        }
        for (i, number) in (0..).zip([1, 2, 3, 3, 1, 2]) {
            image.set_pixel_pal_code(i % 3, i / 3, number).unwrap();
        }
        clear(&dx, BACK);
        dx.draw_base_image(0, 0, &image).unwrap();
        assert_pixels(&screen(&dx), |x, y| match (x + y * 3) % 3 + y * 10 {
            0 | 11 => RED,
            2 | 10 => BLUE,
            _ if alpha => BACK,
            _ => [10, 20, 30, 255],
        });
    }

    // 範囲の外の値は、端の値になる。
    let format = channels(4, ChannelType::F32);
    let mut image = BaseImage::new(3, 2, format.into()).unwrap();
    image
        .set_pixel_f(1, 1, ColorF::new(2.0, -1.0, 1.0, 1.0))
        .unwrap();
    clear(&dx, BACK);
    dx.draw_base_image(0, 0, &image).unwrap();
    assert_pixels(&screen(&dx), |x, y| match (x, y) {
        (1, 1) => [255, 0, 255, 255],
        _ => BACK,
    });
}

#[test]
fn イメージの描画は描画の設定を使う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 3).init().unwrap();
    let image = pattern_image(4, 3);
    let graph = alpha_graph(&dx, 4, &rect_pixels(size_rect(4, 3), pattern));
    dx.set_draw_bright(255, 128, 0);
    dx.set_draw_blend_mode(BlendMode::Add, 200);
    dx.set_draw_area(Rect::new(1, 0, 4, 2));
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    let expected = screen(&dx);
    assert_ne!(expected.pixel(1, 1), BACK);
    clear(&dx, BACK);
    dx.draw_base_image(0, 0, &image).unwrap();
    assert_pixels(&screen(&dx), |x, y| expected.pixel(x, y));
}

/// 塗りつぶしを含む、このファイルの対象の関数を、すべて呼ぶ。
fn call_all(dx: &Dx, graph: &Graph, path: &std::path::Path) -> Vec<(&'static str, Error)> {
    let rect = size_rect(4, 4);
    let mut dest = BaseImage::new(4, 4, ColorData::ARGB8).unwrap();
    let image = pattern_image(2, 2);
    let results = [
        ("get_pixel", dx.get_pixel(0, 0).map(drop)),
        ("get_pixel_f", dx.get_pixel_f(0, 0).map(drop)),
        (
            "get_draw_screen_base_image",
            dx.get_draw_screen_base_image(rect).map(drop),
        ),
        (
            "get_draw_screen_base_image_dest_pos",
            dx.get_draw_screen_base_image_dest_pos(rect, &mut dest, 0, 0),
        ),
        (
            "get_draw_screen_graph",
            dx.get_draw_screen_graph(rect, graph),
        ),
        (
            "save_draw_screen",
            dx.save_draw_screen(rect, path, ImageSaveType::Bmp),
        ),
        ("draw_base_image", dx.draw_base_image(0, 0, &image)),
        ("paint", dx.paint((0, 0), color(RED), None)),
    ];
    assert_eq!(image_pixels(&dest), [[0; 4]; 16]);
    results
        .into_iter()
        .map(|(name, result)| (name, result.expect_err(name)))
        .collect()
}

#[test]
fn 使えない状態ではエラーになる() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.0.join("image");
    let old = {
        let dx = common::builder().graph_mode(4, 4).init().unwrap();
        clear(&dx, BACK);
        let graph = dx.make_screen(4, 4, true).unwrap();
        let map = dx.make_shadow_map(4, 4).unwrap();
        dx.shadow_map_draw(&map, || {
            for (name, error) in call_all(&dx, &graph, &path) {
                let expected = Error::Graphics(GraphicsError::ShadowMapDrawing);
                assert_eq!(error, expected, "{name}");
            }
            Ok(())
        })
        .unwrap();
        // 失敗した関数は、何も変えない。
        assert_pixels(&screen(&dx), |_, _| BACK);
        assert_eq!(graph_pixels(&dx, &graph, 0, 0), [[0; 4]; 16]);
        assert!(!path.exists());
        graph
    };

    // 別の`Dx`の画像。
    let dx = common::builder().graph_mode(4, 4).init().unwrap();
    let rect = size_rect(4, 4);
    assert_eq!(
        dx.get_draw_screen_graph(rect, &old),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(
        dx.save_draw_valid_graph(&old, rect, &path, ImageSaveType::Bmp),
        Err(Error::HandleOwnerMismatch)
    );
    drop(dx);

    let dx = common::builder().not_draw(true).init().unwrap();
    for (name, error) in call_all(&dx, &old, &path) {
        if name != "get_draw_screen_graph" {
            assert_eq!(error, Error::Graphics(GraphicsError::Disabled), "{name}");
        }
    }
    assert!(!path.exists());
}

/// 小数の形式の画像を描画先にし、値を変えずに取り出せるかを確かめる。
#[test]
fn 小数の値を変えずに取り出す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(8, 8).init().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    let format = channels(4, ChannelType::F32);
    let options = draw_valid(ScreenOptions {
        alpha_channel: true,
        channel_format: format,
        ..Default::default()
    });
    let value = |x: i32, y: i32| {
        let step = (y * 3 + x) as f32;
        ColorF::new(1.5 + step, -0.25 - step, 0.3 + step * 1e-5, 3.0 * step)
    };
    let mut source = BaseImage::new(3, 2, format.into()).unwrap();
    for (x, y) in (0..2).flat_map(|y| (0..3).map(move |x| (x, y))) {
        source.set_pixel_f(x, y, value(x, y)).unwrap();
    }
    let graph = dx.create_graph(&source, &options).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    let rect = Rect::new(1, 0, 3, 2);
    let check = |image: &BaseImage, name: &str| {
        assert_eq!(image.color_data(), format.into(), "{name}");
        assert_eq!((image.width(), image.height()), (2, 2), "{name}");
        for (x, y) in (0..2).flat_map(|y| (0..2).map(move |x| (x, y))) {
            assert_eq!(image.get_pixel_f(x, y), Ok(value(x + 1, y)), "{name}");
        }
    };
    let load = || {
        dx.create_base_image_to_file(&path, &LoadImageOptions::default())
            .unwrap()
    };
    check(&dx.get_draw_screen_base_image(rect).unwrap(), "取り出し");
    let mut dest = BaseImage::new(2, 2, format.into()).unwrap();
    dx.get_draw_screen_base_image_dest_pos(rect, &mut dest, 0, 0)
        .unwrap();
    check(&dest, "用意したイメージ");
    dx.save_draw_screen(rect, &path, ImageSaveType::Dds)
        .unwrap();
    check(&load(), "画面の保存");
    dx.save_draw_valid_graph(&graph, rect, &path, ImageSaveType::Dds)
        .unwrap();
    check(&load(), "画像の保存");
    // 描画先にできる画像と、できない画像。
    for options in [options, GraphOptions::default()] {
        let image = BaseImage::new(2, 2, format.into()).unwrap();
        let copy = dx.create_graph(&image, &options).unwrap();
        assert_eq!(
            dx.graph_texture_format(&copy),
            Ok(ColorData::from(format).into())
        );
        dx.get_draw_screen_graph(rect, &copy).unwrap();
        let image = read_back_graph_surface(&dx, &copy, 0, 0).unwrap();
        check(&image, "写した画像");
    }
}

#[test]
fn 描画先の画像を保存すると小さいミップマップも最新になる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(8, 8).init().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    let options = draw_valid(ScreenOptions {
        alpha_channel: true,
        mip_levels: 3,
        ..Default::default()
    });
    let graph = dx.make_graph_with_options(4, 4, &options).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    clear(&dx, BACK);
    dx.save_draw_valid_graph(&graph, size_rect(4, 4), &path, ImageSaveType::Dds)
        .unwrap();
    let image = dx
        .create_graph_image_to_file(&path, &LoadImageOptions::default())
        .unwrap();
    let GraphImage::TextureImage(image) = image else {
        panic!("ミップマップがない");
    };
    assert_eq!(image.mip_map_count(), 3);
    assert_eq!(image.data(), [BACK; 16 + 4 + 1].concat());
}
