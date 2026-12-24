//! 画像の作成の設定と、情報を取得する関数の試験。
//!
//! 期待値は、原典の`DxGraphics.cpp`と`DxBaseImage.cpp`の処理から決めた。

#![cfg(windows)]

mod common;

use std::{
    fs::File,
    io::{self, Cursor, ErrorKind},
    path::{Path, PathBuf},
    sync::Arc,
};

use common::{
    TempDir,
    assert_pixels,
    graph::{Rgba, base_image, clear, color, screen},
};
use dxrust::{
    BaseImage,
    BlendMode,
    ChannelFormat,
    ChannelType,
    ColorData,
    CompressedFormat,
    CoreError,
    DrawMode,
    Dx,
    Error,
    FileError,
    FindIterator,
    Graph,
    GraphColorBitDepth,
    GraphOptions,
    GraphicsError,
    HandleType,
    ImageError,
    LogError,
    Rect,
    Stream,
    StreamFunction,
    TextureFormat,
    TextureImage,
    TransColor,
    testing::{
        ManualSoundOutput,
        read_back_compressed_graph,
        read_back_graph,
        read_back_graph_surface,
    },
};

const BACK: Rgba = [9, 8, 7, 6];
const BLACK: Rgba = [0, 0, 0, 255];
const KEY: Rgba = [250, 3, 77, 255];
const OTHER: Rgba = [40, 160, 220, 255];

fn image_error<T>(error: ImageError) -> Result<T, Error> {
    Err(Error::Core(CoreError::Image(error)))
}

fn channels(num: u8, channel_type: ChannelType) -> ColorData {
    ChannelFormat::new(num, channel_type).unwrap().into()
}

/// `image`を、アルファマスクとともにファイルに保存し、`options`で読み込む。
fn load_with(
    dx: &Dx,
    image: &BaseImage,
    mask: Option<&BaseImage>,
    options: &GraphOptions,
) -> Graph {
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    dx.save_base_image_to_dds(&path, image).unwrap();
    if let Some(mask) = mask {
        dx.save_base_image_to_dds(dir.0.join("image_a.dds"), mask)
            .unwrap();
    }
    dx.load_graph_with_options(&path, options).unwrap()
}

fn load(
    dx: &Dx,
    color_data: ColorData,
    width: u32,
    pixels: &[Rgba],
    options: &GraphOptions,
) -> Graph {
    load_with(dx, &base_image(color_data, width, pixels), None, options)
}

fn try_load_texture(dx: &Dx, image: &TextureImage, options: &GraphOptions) -> Result<Graph, Error> {
    let dir = TempDir::new();
    let path = dir.0.join("texture.dds");
    dx.save_texture_image_to_dds(&path, image).unwrap();
    dx.load_graph_with_options(&path, options)
}

/// 画像の画素を、左上から順に返す。
fn pixels(dx: &Dx, graph: &Graph) -> Vec<Rgba> {
    read_back_graph(dx, graph, 0).unwrap().pixels
}

/// `BACK`で塗った画面の左上に描いた結果のうち、画像の部分を返す。
fn draw(dx: &Dx, graph: &Graph, trans: bool) -> Vec<Rgba> {
    clear(dx, BACK);
    dx.draw_graph(0, 0, graph, trans).unwrap();
    let (width, height) = dx.graph_size(graph).unwrap();
    let image = screen(dx);
    (0..width * height)
        .map(|i| image.pixel(i % width, i / width))
        .collect()
}

fn format_of(dx: &Dx, graph: &Graph) -> ColorData {
    match dx.graph_texture_format(graph).unwrap() {
        TextureFormat::Normal(color_data) => color_data,
        format => panic!("圧縮形式になった: {format:?}"),
    }
}

#[test]
fn 設定の既定値() {
    let options = GraphOptions::default();
    // 原典の`Graphics_Image_InitSetting`などの初期値と、`LoadGraph`の説明の値。
    assert_eq!(
        options,
        GraphOptions {
            trans_color: TransColor::Color(color(BLACK)),
            trans_color_graph: false,
            alpha_channel: false,
            blend_graph: false,
            premul_alpha: false,
            color_bit_depth: GraphColorBitDepth::Bit32,
            cube_map: false,
            reverse: false,
            alpha_image_load: true,
            draw_valid: None,
        }
    );
}

#[test]
fn 透過色を指定する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 2).init().unwrap();
    // 1成分だけ違う色は、透過色ではない。
    let near = [KEY[0], KEY[1], KEY[2] + 1, 255];
    let source = [KEY, OTHER, BLACK, near, KEY, OTHER];
    let expected = |trans: &dyn Fn(Rgba) -> bool| -> Vec<Rgba> {
        source
            .iter()
            .map(|&pixel| if trans(pixel) { BACK } else { pixel })
            .collect()
    };
    for color_data in [ColorData::XRGB8, ColorData::RGB8, ColorData::PAL8] {
        let mut image = BaseImage::new(3, 2, color_data).unwrap();
        for (i, &pixel) in source.iter().enumerate() {
            let (x, y) = (i as i32 % 3, i as i32 / 3);
            if color_data == ColorData::PAL8 {
                image.set_palette(i as u8 + 10, color(pixel)).unwrap();
                image.set_pixel_pal_code(x, y, i as u8 + 10).unwrap();
            } else {
                image.set_pixel(x, y, color(pixel)).unwrap();
            }
        }
        let dir = TempDir::new();
        let path = dir.0.join("image.bmp");
        dx.save_base_image_to_bmp(&path, &image).unwrap();
        // 透過色のアルファは比べない。
        let key = TransColor::Color(color([KEY[0], KEY[1], KEY[2], 12]));
        for (trans_color, trans) in [
            (key, &(|pixel| pixel == KEY) as &dyn Fn(Rgba) -> bool),
            (TransColor::default(), &|pixel| pixel == BLACK),
            (TransColor::LeftUp, &|pixel| pixel == KEY),
            (TransColor::None, &|_| false),
        ] {
            let options = GraphOptions {
                trans_color,
                ..Default::default()
            };
            let graph = dx.load_graph_with_options(&path, &options).unwrap();
            assert_eq!(draw(&dx, &graph, true), expected(trans), "{trans_color:?}");
            assert_eq!(draw(&dx, &graph, false), source, "{trans_color:?}");
        }
    }
}

#[test]
fn 左上の画素だけを左上の色として使う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 2).init().unwrap();
    let options = GraphOptions {
        trans_color: TransColor::LeftUp,
        ..Default::default()
    };
    // 右上、左下、右下の色は、どれも左上と違う。
    let source = [OTHER, KEY, BLACK, [1, 2, 3, 255]];
    let graph = load(&dx, ColorData::XRGB8, 2, &source, &options);
    assert_eq!(draw(&dx, &graph, true), [BACK, KEY, BLACK, source[3]]);
}

#[test]
fn アルファを持つ画像では透過色を使わない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 1).init().unwrap();
    for trans_color in [
        TransColor::Color(color(KEY)),
        TransColor::LeftUp,
        TransColor::None,
    ] {
        let options = GraphOptions {
            trans_color,
            ..Default::default()
        };
        let source = [KEY, [40, 160, 220, 0]];
        let graph = load(&dx, ColorData::ARGB8, 2, &source, &options);
        assert_eq!(pixels(&dx, &graph), source);
        assert_eq!(draw(&dx, &graph, true), [KEY, BACK]);
    }
}

#[test]
fn 透過色を使わない画像は塗ったアルファも使わない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let none = GraphOptions {
        trans_color: TransColor::None,
        ..Default::default()
    };
    let loaded = load(&dx, ColorData::XRGB8, 1, &[BLACK], &none);
    let made = dx.make_graph_with_options(1, 1, &none).unwrap();
    for graph in [loaded, made] {
        assert_eq!(format_of(&dx, &graph), ColorData::XRGB8);
        dx.fill_graph(&graph, color([1, 2, 3, 0])).unwrap();
        for blend_mode in [BlendMode::NoBlend, BlendMode::Alpha] {
            dx.set_draw_blend_mode(blend_mode, 255);
            assert_eq!(draw(&dx, &graph, true), [[1, 2, 3, 255]]);
        }
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
    }
    // 既定の設定では、アルファが0の画素を描かない。
    let graph = dx.make_graph(1, 1).unwrap();
    dx.fill_graph(&graph, color([1, 2, 3, 0])).unwrap();
    assert_eq!(draw(&dx, &graph, true), [BACK]);
}

/// 原典の、透過色の画素に隣の色を書き込む処理。左上から順に、隣の透過色の画素へ書き込む。
fn spread(source: &[Rgba], width: usize, key: Rgba) -> Vec<Rgba> {
    let is_key = |pixel: Rgba| pixel[..3] == key[..3];
    let mut result: Vec<_> = source
        .iter()
        .map(|&[r, g, b, a]| [r, g, b, if is_key([r, g, b, a]) { 0 } else { a }])
        .collect();
    let height = source.len() / width;
    for y in 0..height {
        for x in 0..width {
            let [r, g, b, a] = source[y * width + x];
            if is_key([r, g, b, a]) {
                continue;
            }
            let mut write = |x: usize, y: usize| {
                if is_key(source[y * width + x]) {
                    result[y * width + x] = [r, g, b, 0];
                }
            };
            if x > 0 {
                write(x - 1, y);
            }
            if y > 0 {
                write(x, y - 1);
            }
            if x + 1 < width {
                write(x + 1, y);
            }
            if y + 1 < height {
                write(x, y + 1);
            }
        }
    }
    result
}

/// 透過色が約半分を占め、ほかの画素の色とアルファがすべて違う画像。
fn scattered(width: u32, height: u32) -> Vec<Rgba> {
    let mut random = 12345_u32;
    (0..width * height)
        .map(|i| {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if random >> 16 & 1 == 0 {
                [KEY[0], KEY[1], KEY[2], 90]
            } else {
                [i as u8, 255 - i as u8, 128, 100 + i as u8]
            }
        })
        .collect()
}

#[test]
fn 透過色の画素を隣の色に置き換える() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(9, 7).init().unwrap();
    // 上、左、右、下の順に、隣の画素の一部だけがある場合の優先順位。
    let [up, left, right, down] = [1, 2, 3, 4].map(|value| [value, 0, 0, 255]);
    let cross = |cells: [Rgba; 4]| {
        let [up, left, right, down] = cells;
        [KEY, up, KEY, left, KEY, right, KEY, down, KEY]
    };
    let options = |trans_color| GraphOptions {
        trans_color,
        trans_color_graph: true,
        ..Default::default()
    };
    let key = options(TransColor::Color(color(KEY)));
    for (cells, expected) in [
        ([up, left, right, down], down),
        ([up, left, right, KEY], right),
        ([up, left, KEY, KEY], left),
        ([up, KEY, KEY, KEY], up),
        ([KEY; 4], KEY),
    ] {
        let graph = load(&dx, ColorData::XRGB8, 3, &cross(cells), &key);
        let [r, g, b, _] = expected;
        assert_eq!(pixels(&dx, &graph)[4], [r, g, b, 0]);
    }

    let mut source = scattered(9, 7);
    source[0] = KEY;
    for trans_color in [TransColor::Color(color(KEY)), TransColor::LeftUp] {
        // 元のアルファは、透過色でない画素に残る。
        let graph = load(&dx, ColorData::ARGB8, 9, &source, &options(trans_color));
        assert_eq!(pixels(&dx, &graph), spread(&source, 9, KEY));
        assert_eq!(format_of(&dx, &graph), ColorData::ARGB8);
        // アルファがなければ、不透明になる。
        let opaque: Vec<_> = source.iter().map(|&[r, g, b, _]| [r, g, b, 255]).collect();
        let graph = load(&dx, ColorData::RGB8, 9, &source, &options(trans_color));
        assert_eq!(pixels(&dx, &graph), spread(&opaque, 9, KEY));
    }

    // 透過色を使わなければ、変えない。
    let graph = load(
        &dx,
        ColorData::ARGB8,
        9,
        &source,
        &options(TransColor::None),
    );
    assert_eq!(pixels(&dx, &graph), source);
}

#[test]
fn 隣の色に置き換えた画像は不透明度を使う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 1).init().unwrap();
    let options = GraphOptions {
        trans_color_graph: true,
        ..Default::default()
    };
    let graph = load(
        &dx,
        ColorData::XRGB8,
        2,
        &[BLACK, [200, 100, 50, 255]],
        &options,
    );
    // アルファを51にすると、背景と混ぜる。透過色だけの画像では、NoBlendで16より大きいアルファは不透明になる。
    dx.fill_graph(&graph, color([255, 255, 255, 51])).unwrap();
    // 9 * 0.8 + 255 * 0.2 = 58.2、8では57.4、7では56.6。アルファは、6 * 0.8 + 51 * 0.2 = 15。
    let [r, g, b, _] = draw(&dx, &graph, true)[0];
    assert_eq!([r, g, b], [58, 57, 57]);
}

#[test]
fn 隣の色に置き換えてもアルファマスクが優先する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 1).init().unwrap();
    let options = GraphOptions {
        trans_color: TransColor::Color(color(KEY)),
        trans_color_graph: true,
        ..Default::default()
    };
    let image = base_image(ColorData::XRGB8, 2, &[KEY, OTHER]);
    let mask = base_image(ColorData::RGB8, 2, &[[70, 0, 0, 0], [90, 0, 0, 0]]);
    let graph = load_with(&dx, &image, Some(&mask), &options);
    let [r, g, b, _] = OTHER;
    assert_eq!(pixels(&dx, &graph), [[r, g, b, 70], [r, g, b, 90]]);
}

#[test]
fn 成分ごとの形式とミップマップでも隣の色に置き換える() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 1).init().unwrap();
    let options = |trans_color| GraphOptions {
        trans_color,
        trans_color_graph: true,
        ..Default::default()
    };
    // 1成分の画像にない色の成分は、0とみなす。
    let source = [[0, 0, 0, 255], [200, 0, 0, 255]];
    for channel_type in [ChannelType::U8, ChannelType::U16, ChannelType::F32] {
        for num in 1..=4 {
            if num == 3 && channel_type != ChannelType::U8 {
                // DDSに保存できない。
                continue;
            }
            let color_data = channels(num, channel_type);
            for trans_color in [TransColor::default(), TransColor::LeftUp] {
                let graph = load(&dx, color_data, 2, &source, &options(trans_color));
                assert_eq!(format_of(&dx, &graph), ColorData::ARGB8);
                assert_eq!(
                    pixels(&dx, &graph),
                    [[200, 0, 0, 0], [200, 0, 0, 255]],
                    "{color_data:?}"
                );
            }
        }
    }

    // 最も大きい画像だけを使う。
    let data = [KEY, OTHER, [1; 4]].concat();
    let format = TextureFormat::Normal(channels(4, ChannelType::U8));
    let image = TextureImage::new(format, 2, 1, 2, false, data).unwrap();
    let key = options(TransColor::Color(color(KEY)));
    let graph = try_load_texture(&dx, &image, &key).unwrap();
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(1));
    let [r, g, b, _] = OTHER;
    assert_eq!(pixels(&dx, &graph), [[r, g, b, 0], OTHER]);
}

#[test]
fn ブレンド画像は赤の成分をアルファにする() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 1).init().unwrap();
    let source = [[0, 0, 0, 200], [100, 7, 8, 201], [255, 9, 10, 202]];
    let expected = [[0, 0, 0, 0], [100, 7, 8, 100], [255, 9, 10, 255]];
    // 16ビットにする設定は使わない。
    let options = GraphOptions {
        blend_graph: true,
        color_bit_depth: GraphColorBitDepth::Bit16,
        ..Default::default()
    };
    let mask = base_image(ColorData::RGB8, 3, &[[50, 0, 0, 0]; 3]);
    for color_data in [
        ColorData::ARGB8,
        ColorData::XRGB8,
        channels(4, ChannelType::U8),
    ] {
        let image = base_image(color_data, 3, &source);
        let graph = load_with(&dx, &image, Some(&mask), &options);
        assert_eq!(pixels(&dx, &graph), expected, "{color_data:?}");
    }
    let graph = load(&dx, channels(1, ChannelType::U8), 3, &source, &options);
    assert_eq!(
        pixels(&dx, &graph),
        [[0, 0, 0, 0], [100, 0, 0, 100], [255, 0, 0, 255]]
    );
    // 赤が51なら、不透明度は0.2。画像の色は51、背景は0にする。
    let graph = load(&dx, ColorData::XRGB8, 1, &[[51, 51, 51, 255]], &options);
    clear(&dx, BLACK);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    // 51 * 0.2 = 10.2
    assert_eq!(screen(&dx).pixel(0, 0)[..3], [10; 3]);

    // 読み込めないアルファマスクがあっても、使わないので成功する。
    let dir = TempDir::new();
    let path = dir.0.join("image.bmp");
    let image = base_image(ColorData::RGB8, 3, &source);
    dx.save_base_image_to_bmp(&path, &image).unwrap();
    std::fs::write(dir.0.join("image_a.bmp"), b"BM").unwrap();
    assert!(dx.load_graph(&path).is_err());
    let graph = dx.load_graph_with_options(&path, &options).unwrap();
    assert_eq!(pixels(&dx, &graph), expected);
}

#[test]
fn アルファを掛けた画像にする() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 1).init().unwrap();
    let options = |trans_color| GraphOptions {
        trans_color,
        premul_alpha: true,
        ..Default::default()
    };
    // 積を255で割り、端数を切り捨てる。200 * 100 / 255 = 78.4、90 * 100 / 255 = 35.2、255 * 100 / 255 = 100。
    let source = [[200, 90, 255, 100], [200, 90, 255, 0], [200, 90, 255, 255]];
    let premul = [[78, 35, 100, 100], [0; 4], [200, 90, 255, 255]];
    let default = options(TransColor::default());
    for color_data in [ColorData::ARGB8, channels(4, ChannelType::U8)] {
        let graph = load(&dx, color_data, 3, &source, &default);
        assert_eq!(pixels(&dx, &graph), premul, "{color_data:?}");
    }

    // アルファマスクのアルファも掛ける。透過色を使うかは影響しない。
    let image = base_image(ColorData::RGB8, 3, &source);
    let mask = source.map(|[_, _, _, a]| [a, 0, 0, 0]);
    let mask = base_image(ColorData::RGB8, 3, &mask);
    for trans_color in [TransColor::default(), TransColor::None] {
        let graph = load_with(&dx, &image, Some(&mask), &options(trans_color));
        assert_eq!(pixels(&dx, &graph), premul, "{trans_color:?}");
    }

    // 透過色の画素は、すべての成分が0になり、アルファを持つ画像になる。
    let source = [KEY, OTHER, BLACK];
    for trans_color in [TransColor::Color(color(KEY)), TransColor::LeftUp] {
        let graph = load(&dx, ColorData::XRGB8, 3, &source, &options(trans_color));
        assert_eq!(pixels(&dx, &graph), [[0; 4], OTHER, BLACK]);
        dx.fill_graph(&graph, color([51, 51, 51, 51])).unwrap();
        clear(&dx, BLACK);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        // 透過色だけの画像なら51になる。
        assert_eq!(screen(&dx).pixel(0, 0)[..3], [10; 3]);
    }
    let graph = load(
        &dx,
        ColorData::XRGB8,
        3,
        &source,
        &options(TransColor::None),
    );
    assert_eq!(draw(&dx, &graph, true), source);
    // 成分ごとの形式では、透過色を使わない。
    let color_data = channels(4, ChannelType::U8);
    let graph = load(&dx, color_data, 3, &source, &default);
    assert_eq!(pixels(&dx, &graph), source);
}

#[test]
fn アルファを掛ける前にほかの設定を適用する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 1).init().unwrap();
    let premul = GraphOptions {
        premul_alpha: true,
        ..Default::default()
    };
    // 赤の100をアルファにする。100 * 100 / 255 = 39.2、200 * 100 / 255 = 78.4、50 * 100 / 255 = 19.6
    let blend = GraphOptions {
        blend_graph: true,
        ..premul.clone()
    };
    let graph = load(&dx, ColorData::XRGB8, 1, &[[100, 200, 50, 255]], &blend);
    assert_eq!(pixels(&dx, &graph), [[39, 78, 19, 100]]);
    // 透過色でない画素には、元のアルファを掛ける。90 * 100 / 255 = 35.2
    let spread = GraphOptions {
        trans_color: TransColor::Color(color(KEY)),
        trans_color_graph: true,
        ..premul
    };
    let source = [KEY, [200, 90, 255, 100]];
    let graph = load(&dx, ColorData::ARGB8, 2, &source, &spread);
    assert_eq!(pixels(&dx, &graph), [[0; 4], [78, 35, 100, 100]]);
}

#[test]
fn 読み込む画像のアルファの使い方はファイルで決まる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let options = GraphOptions {
        alpha_channel: true,
        ..Default::default()
    };
    let graph = load(&dx, ColorData::XRGB8, 1, &[OTHER], &options);
    dx.fill_graph(&graph, color([255, 255, 255, 51])).unwrap();
    clear(&dx, BLACK);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    // 不透明度として使うなら、51になる。
    assert_eq!(screen(&dx).pixel(0, 0)[..3], [255; 3]);

    // 透過色を使わない設定でも、アルファマスクを使う。
    let options = GraphOptions {
        trans_color: TransColor::None,
        ..Default::default()
    };
    let image = base_image(ColorData::RGB8, 1, &[OTHER]);
    let mask = base_image(ColorData::RGB8, 1, &[[0; 4]]);
    let graph = load_with(&dx, &image, Some(&mask), &options);
    assert_eq!(draw(&dx, &graph, true), [BACK]);
}

#[test]
fn アルファを掛けるミップマップも変換する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let format = TextureFormat::Normal(channels(4, ChannelType::U8));
    let data = [[255, 0, 0, 51], [255, 0, 0, 51], [0, 255, 0, 102]].concat();
    let image = TextureImage::new(format, 2, 1, 2, false, data).unwrap();
    let options = GraphOptions {
        premul_alpha: true,
        ..Default::default()
    };
    let graph = try_load_texture(&dx, &image, &options).unwrap();
    assert_eq!(pixels(&dx, &graph), [[51, 0, 0, 51]; 2]);
    let small = read_back_graph(&dx, &graph, 1).unwrap();
    assert_eq!(small.pixels, [[0, 102, 0, 102]]);
}

#[test]
fn アルファマスクを読み込まない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let image = base_image(ColorData::RGB8, 1, &[OTHER]);
    let mask = base_image(ColorData::RGB8, 1, &[[0; 4]]);
    let mut options = GraphOptions::default();
    let graph = load_with(&dx, &image, Some(&mask), &options);
    assert_eq!(draw(&dx, &graph, true), [BACK]);
    options.alpha_image_load = false;
    let graph = load_with(&dx, &image, Some(&mask), &options);
    assert_eq!(draw(&dx, &graph, true), [OTHER]);
}

/// 16ビットのテクスチャになる設定。
fn bit16(trans_color: TransColor) -> GraphOptions {
    GraphOptions {
        trans_color,
        color_bit_depth: GraphColorBitDepth::Bit16,
        ..Default::default()
    }
}

/// 16ビットの画素を、左上から順に返す。
fn pixels16(dx: &Dx, graph: &Graph, mip_map: u32) -> Vec<u16> {
    let image = read_back_graph_surface(dx, graph, 0, mip_map).unwrap();
    let (values, rest) = image.data().as_chunks::<2>();
    assert!(rest.is_empty());
    values
        .iter()
        .map(|&value| u16::from_le_bytes(value))
        .collect()
}

#[test]
fn アルファを持つ16ビットの画像にする() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 1).init().unwrap();
    let options = bit16(TransColor::default());
    // 各成分の上位4ビットを残す。
    let source = [[0x1f, 0x2e, 0x3d, 0xff], [0xab, 0xcd, 0xef, 0x0f]];
    for color_data in [ColorData::ARGB8, channels(4, ChannelType::U8)] {
        let graph = load(&dx, color_data, 2, &source, &options);
        assert_eq!(format_of(&dx, &graph), ColorData::ARGB4);
        assert_eq!(pixels16(&dx, &graph, 0), [0xf123, 0x0ace]);
        // 4ビットの値nは、n * 17になる。
        assert_eq!(draw(&dx, &graph, true), [[0x11, 0x22, 0x33, 255], BACK]);
    }
    // アルファマスクがあるとき。
    let image = base_image(ColorData::RGB8, 2, &source);
    let mask = base_image(ColorData::RGB8, 2, &[[0xf0, 0, 0, 0], [0x50, 0, 0, 0]]);
    let graph = load_with(&dx, &image, Some(&mask), &options);
    assert_eq!(pixels16(&dx, &graph, 0), [0xf123, 0x5ace]);
}

#[test]
fn アルファを持たない16ビットの画像にする() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 1).init().unwrap();
    let source = [KEY, [255, 0, 0xff, 255], [0, 255, 7, 255]];
    // 透過色を使えば、アルファが1ビット、ほかが5ビットになる。
    let graph = load(
        &dx,
        ColorData::XRGB8,
        3,
        &source,
        &bit16(TransColor::Color(color(KEY))),
    );
    assert_eq!(format_of(&dx, &graph), ColorData::A1R5G5B5);
    // 250 >> 3 = 31、3 >> 3 = 0、77 >> 3 = 9
    assert_eq!(pixels16(&dx, &graph, 0), [0x7c09, 0xfc1f, 0x83e0]);
    let expected = [BACK, [255, 0, 255, 255], [0, 255, 0, 255]];
    assert_eq!(draw(&dx, &graph, true), expected);

    // 使わなければ、緑が6ビット、ほかが5ビットになる。
    for color_data in [ColorData::XRGB8, ColorData::ARGB8] {
        let options = bit16(TransColor::None);
        let graph = load(&dx, color_data, 3, &source, &options);
        if color_data == ColorData::ARGB8 {
            assert_eq!(format_of(&dx, &graph), ColorData::ARGB4);
            continue;
        }
        assert_eq!(format_of(&dx, &graph), ColorData::R5G6B5);
        assert_eq!(pixels16(&dx, &graph, 0), [0xf809, 0xf81f, 0x07e0]);
        assert_eq!(draw(&dx, &graph, true)[1..], expected[1..]);
    }
}

#[test]
fn 十六ビットの画像のミップマップと塗りつぶし() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 2).init().unwrap();
    let format = TextureFormat::Normal(channels(4, ChannelType::U8));
    let mut data = vec![0x88; 16];
    data.extend([0x44; 4]);
    let image = TextureImage::new(format, 2, 2, 2, false, data).unwrap();
    let graph = try_load_texture(&dx, &image, &bit16(TransColor::default())).unwrap();
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(2));
    // デバイスによっては32ビットになるため、4ビットでも8ビットでも同じ値になる色を使う。
    assert_eq!(surface_pixels(&dx, &graph, 0, 0), [[0x88; 4]; 4]);
    assert_eq!(surface_pixels(&dx, &graph, 0, 1), [[0x44; 4]]);
    let fill = [0xff, 0, 0xff, 0xff];
    dx.fill_graph(&graph, color(fill)).unwrap();
    assert_eq!(surface_pixels(&dx, &graph, 0, 0), [fill; 4]);
    assert_eq!(surface_pixels(&dx, &graph, 0, 1), [fill]);

    for (options, value) in [
        (bit16(TransColor::default()), 0x7c1f),
        (bit16(TransColor::None), 0xf81f),
        (
            GraphOptions {
                alpha_channel: true,
                ..bit16(TransColor::default())
            },
            0x0f0f,
        ),
    ] {
        let graph = dx.make_graph_with_options(2, 2, &options).unwrap();
        assert_eq!(pixels16(&dx, &graph, 0), [0; 4]);
        dx.fill_rect_graph(&graph, Rect::new(1, 0, 2, 1), color([0xff, 0, 0xff, 0]))
            .unwrap();
        assert_eq!(pixels16(&dx, &graph, 0), [0, value, 0, 0]);
    }
}

#[test]
fn 作る画像のアルファの使い方を選ぶ() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let alpha = GraphOptions {
        alpha_channel: true,
        ..Default::default()
    };
    let blend = GraphOptions {
        blend_graph: true,
        ..Default::default()
    };
    let no_trans = GraphOptions {
        trans_color: TransColor::None,
        ..alpha.clone()
    };
    // 白を0.2の不透明度で、黒に重ねると51になる。
    for (options, expected) in [
        (GraphOptions::default(), 255),
        (alpha, 51),
        (blend, 51),
        (no_trans, 51),
    ] {
        let graph = dx.make_graph_with_options(1, 1, &options).unwrap();
        assert_eq!(pixels(&dx, &graph), [[0; 4]]);
        dx.fill_graph(&graph, color([255, 255, 255, 51])).unwrap();
        clear(&dx, BLACK);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        assert_eq!(screen(&dx).pixel(0, 0)[..3], [expected; 3], "{options:?}");
    }
}

/// 面とミップマップごとに色が違う、2×2のキューブマップ。
fn cube_map() -> TextureImage {
    let format = TextureFormat::Normal(channels(4, ChannelType::U8));
    let data = (0..6_u8)
        .flat_map(|face| {
            let large = [face * 10 + 1, 20, 30, 255];
            let small = [face * 10 + 2, 20, 30, 255];
            [large, large, large, large, small].concat()
        })
        .collect();
    TextureImage::new(format, 2, 2, 2, true, data).unwrap()
}

const CUBE_MAP: GraphOptions = GraphOptions {
    trans_color: TransColor::LeftUp,
    trans_color_graph: false,
    alpha_channel: false,
    blend_graph: false,
    premul_alpha: false,
    color_bit_depth: GraphColorBitDepth::Bit32,
    cube_map: true,
    reverse: false,
    alpha_image_load: true,
    draw_valid: None,
};

fn surface_pixels(dx: &Dx, graph: &Graph, surface: u32, mip_map: u32) -> Vec<Rgba> {
    let image = read_back_graph_surface(dx, graph, surface, mip_map).unwrap();
    let (width, height) = (image.width() as i32, image.height() as i32);
    (0..width * height)
        .map(|i| {
            let color = image.get_pixel(i % width, i / width).unwrap();
            [color.r, color.g, color.b, color.a]
        })
        .collect()
}

#[test]
fn キューブマップの6つの面を読み込む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 2).init().unwrap();
    let graph = try_load_texture(&dx, &cube_map(), &CUBE_MAP).unwrap();
    assert_eq!(dx.graph_size(&graph), Ok((2, 2)));
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(2));
    for face in 0..6 {
        let value = face as u8 * 10;
        assert_eq!(
            surface_pixels(&dx, &graph, face, 0),
            [[value + 1, 20, 30, 255]; 4]
        );
        assert_eq!(
            surface_pixels(&dx, &graph, face, 1),
            [[value + 2, 20, 30, 255]]
        );
    }

    dx.fill_rect_graph(&graph, Rect::new(1, 0, 2, 2), color(OTHER))
        .unwrap();
    for face in 0..6 {
        let base = [face as u8 * 10 + 1, 20, 30, 255];
        assert_eq!(
            surface_pixels(&dx, &graph, face, 0),
            [base, OTHER, base, OTHER]
        );
    }
    dx.fill_graph(&graph, color(OTHER)).unwrap();
    for face in 0..6 {
        assert_eq!(surface_pixels(&dx, &graph, face, 0), [OTHER; 4]);
        assert_eq!(surface_pixels(&dx, &graph, face, 1), [OTHER]);
    }
}

#[test]
fn キューブマップにもほかの設定を適用する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    // 透過色は、最初の面の左上の色。
    let faces: Vec<_> = (0..6)
        .map(|face| [if face % 2 == 0 { KEY } else { OTHER }, OTHER, OTHER, OTHER])
        .collect();
    let format = TextureFormat::Normal(channels(4, ChannelType::U8));
    let data = faces.iter().flatten().flatten().copied().collect();
    let image = TextureImage::new(format, 2, 2, 1, true, data).unwrap();
    let options = GraphOptions {
        trans_color_graph: true,
        ..CUBE_MAP
    };
    let graph = try_load_texture(&dx, &image, &options).unwrap();
    for (face, source) in faces.iter().enumerate() {
        assert_eq!(
            surface_pixels(&dx, &graph, face as u32, 0),
            spread(source, 2, KEY)
        );
    }

    // アルファマスクは、どの面にも使う。
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    dx.save_texture_image_to_dds(&path, &image).unwrap();
    let mask = [[10; 4], [20; 4], [30; 4], [40; 4]];
    let mask = base_image(ColorData::RGB8, 2, &mask);
    dx.save_base_image_to_dds(dir.0.join("image_a.dds"), &mask)
        .unwrap();
    let graph = dx.load_graph_with_options(&path, &CUBE_MAP).unwrap();
    for (face, source) in faces.iter().enumerate() {
        let expected = [0, 1, 2, 3].map(|i| {
            let [r, g, b, _] = source[i];
            [r, g, b, (i as u8 + 1) * 10]
        });
        assert_eq!(surface_pixels(&dx, &graph, face as u32, 0), expected);
    }
}

/// DXT1のキューブマップ。面とミップマップごとに、ブロックの内容が違う。
fn dxt1_cube_map() -> TextureImage {
    let data = (0..6 * 3 * 8).collect();
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    TextureImage::new(format, 4, 4, 3, true, data).unwrap()
}

#[test]
fn 圧縮形式のキューブマップを読み込む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    // 16ビットにする設定は、圧縮形式では使わない。
    let options = GraphOptions {
        color_bit_depth: GraphColorBitDepth::Bit16,
        ..CUBE_MAP
    };
    let graph = try_load_texture(&dx, &dxt1_cube_map(), &options).unwrap();
    assert_eq!(
        dx.graph_texture_format(&graph),
        Ok(TextureFormat::Compressed(CompressedFormat::Dxt1))
    );
    for face in 0..6 {
        for mip_map in 0..3 {
            let first = (face * 3 + mip_map) as u8 * 8;
            let data = read_back_compressed_graph(&dx, &graph, face, mip_map).unwrap();
            assert_eq!(data, (first..first + 8).collect::<Vec<_>>());
        }
    }
}

#[test]
fn 圧縮形式も設定に応じて展開する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 4).init().unwrap();
    // 色0はR5G6B5の赤(31, 0, 0)で、すべての画素が色0になる。
    let data = [0x00, 0xf8, 0, 0, 0, 0, 0, 0].to_vec();
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let image = TextureImage::new(format, 4, 4, 1, false, data).unwrap();
    let blend = GraphOptions {
        blend_graph: true,
        ..Default::default()
    };
    let premul = GraphOptions {
        premul_alpha: true,
        ..Default::default()
    };
    let spread = GraphOptions {
        trans_color: TransColor::Color(color([255, 0, 0, 255])),
        trans_color_graph: true,
        ..Default::default()
    };
    for (options, alpha) in [(&blend, 255), (&premul, 255), (&spread, 0)] {
        let graph = try_load_texture(&dx, &image, options).unwrap();
        assert_eq!(pixels(&dx, &graph), [[255, 0, 0, alpha]; 16]);
    }

    // BC7は展開できない。
    let format = TextureFormat::Compressed(CompressedFormat::Bc7Unorm);
    let image = TextureImage::new(format, 4, 4, 1, false, vec![0; 16]).unwrap();
    for options in [blend, premul, spread] {
        assert_eq!(
            try_load_texture(&dx, &image, &options).map(|_| ()),
            image_error(ImageError::UnsupportedFormat)
        );
    }
}

#[test]
fn 空のキューブマップを作る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    for color_bit_depth in [GraphColorBitDepth::Bit16, GraphColorBitDepth::Bit32] {
        let options = GraphOptions {
            color_bit_depth,
            ..CUBE_MAP
        };
        let graph = dx.make_graph_with_options(3, 3, &options).unwrap();
        for face in 0..6 {
            assert_eq!(surface_pixels(&dx, &graph, face, 0), [[0; 4]; 9]);
        }
        dx.fill_graph(&graph, color([255; 4])).unwrap();
        for face in 0..6 {
            assert_eq!(surface_pixels(&dx, &graph, face, 0), [[255; 4]; 9]);
        }
    }
}

#[test]
fn キューブマップを作れないときはエラーになる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    for (width, height) in [(2, 1), (1, 2), (0, 0), (16385, 16385)] {
        assert_eq!(
            dx.make_graph_with_options(width, height, &CUBE_MAP)
                .map(|_| ()),
            image_error(ImageError::InvalidSize { width, height })
        );
    }

    let missing = ImageError::SurfaceNotFound {
        surface: 1,
        mip_map: 0,
    };
    let dir = TempDir::new();
    let path = dir.0.join("image.bmp");
    let image = base_image(ColorData::RGB8, 1, &[OTHER]);
    dx.save_base_image_to_bmp(&path, &image).unwrap();
    assert_eq!(
        dx.load_graph_with_options(&path, &CUBE_MAP).map(|_| ()),
        image_error(missing.clone())
    );
    for format in [
        TextureFormat::Normal(channels(4, ChannelType::U8)),
        TextureFormat::Compressed(CompressedFormat::Dxt1),
    ] {
        let size = TextureImage::data_size(format, 4, 4, 2, false).unwrap();
        let image = TextureImage::new(format, 4, 4, 2, false, vec![0; size]).unwrap();
        assert_eq!(
            try_load_texture(&dx, &image, &CUBE_MAP).map(|_| ()),
            image_error(missing.clone())
        );
    }
    assert_eq!(dx.graph_num(), 0);
}

#[test]
fn キューブマップは2次元の描画で使えない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 2).init().unwrap();
    let graph = dx.make_graph_with_options(2, 2, &CUBE_MAP).unwrap();
    clear(&dx, BACK);
    for result in [
        dx.draw_graph(0, 0, &graph, false),
        dx.draw_graph(0, 0, &graph, true),
        dx.draw_graph_f(0.5, 0.0, &graph, false),
    ] {
        assert!(matches!(
            result,
            Err(Error::Core(CoreError::InvalidArgument {
                name: "graph",
                ..
            }))
        ));
    }
    assert_pixels(&screen(&dx), |_, _| BACK);
}

#[test]
fn テクスチャの形式を調べる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    use ChannelType::*;
    let options = |bit_depth, trans_color| GraphOptions {
        trans_color,
        color_bit_depth: bit_depth,
        ..Default::default()
    };
    let (b16, b32) = (GraphColorBitDepth::Bit16, GraphColorBitDepth::Bit32);
    let (key, none) = (TransColor::Color(color(KEY)), TransColor::None);
    let premul = |options| GraphOptions {
        premul_alpha: true,
        ..options
    };
    let spread = |options| GraphOptions {
        trans_color_graph: true,
        ..options
    };
    let blend = |options| GraphOptions {
        blend_graph: true,
        ..options
    };
    // 原典の`GetTexFormatIndex`の分岐による。
    for (source, options, expected) in [
        (ColorData::ARGB8, options(b32, key), ColorData::ARGB8),
        (ColorData::ARGB8, options(b32, none), ColorData::ARGB8),
        (ColorData::XRGB8, options(b32, key), ColorData::ARGB8),
        (ColorData::XRGB8, options(b32, none), ColorData::XRGB8),
        (ColorData::ARGB4, options(b32, key), ColorData::ARGB8),
        (ColorData::PAL8, options(b32, none), ColorData::XRGB8),
        (ColorData::ARGB8, options(b16, key), ColorData::ARGB4),
        (ColorData::ARGB8, options(b16, none), ColorData::ARGB4),
        (ColorData::XRGB8, options(b16, key), ColorData::A1R5G5B5),
        (ColorData::RGB8, options(b16, none), ColorData::R5G6B5),
        (channels(4, U8), options(b32, none), channels(4, U8)),
        (channels(4, U8), options(b16, none), ColorData::ARGB4),
        (channels(3, U8), options(b16, none), ColorData::R5G6B5),
        (channels(3, U8), options(b16, key), ColorData::A1R5G5B5),
        (channels(3, U8), options(b32, key), channels(4, U8)),
        (channels(2, U8), options(b16, key), channels(2, U8)),
        (channels(1, U8), options(b16, key), channels(1, U8)),
        (channels(4, U16), options(b16, key), channels(4, U16)),
        (channels(3, F16), options(b16, key), channels(4, F16)),
        (channels(1, F32), options(b16, key), channels(1, F32)),
        // 変換してから、テクスチャの形式を決める。
        (
            channels(4, F32),
            premul(options(b32, key)),
            ColorData::ARGB8,
        ),
        (
            channels(3, F32),
            premul(options(b32, key)),
            channels(4, F32),
        ),
        (
            ColorData::XRGB8,
            premul(options(b16, key)),
            ColorData::ARGB4,
        ),
        (
            ColorData::XRGB8,
            premul(options(b16, none)),
            ColorData::R5G6B5,
        ),
        (
            channels(1, F32),
            spread(options(b32, key)),
            ColorData::ARGB8,
        ),
        (
            ColorData::XRGB8,
            spread(options(b16, key)),
            ColorData::ARGB4,
        ),
        (
            ColorData::XRGB8,
            spread(options(b16, none)),
            ColorData::R5G6B5,
        ),
        (
            ColorData::XRGB8,
            blend(options(b16, none)),
            ColorData::ARGB8,
        ),
        (
            channels(1, U16),
            blend(options(b16, none)),
            channels(4, U16),
        ),
    ] {
        assert_eq!(
            dx.tex_color_data(source, &options),
            Ok(expected),
            "{source:?} {options:?}"
        );
        // DDSに保存できる形式では、読み込んだ画像でも同じになる。
        if !matches!(source, ColorData::PAL8)
            && source != channels(3, F16)
            && source != channels(3, F32)
        {
            let graph = load(&dx, source, 1, &[OTHER], &options);
            let graph_format = format_of(&dx, &graph);
            // ファイルから読むと、成分ごとの形式と詰めた形式の区別が変わることがある。
            if matches!(source, ColorData::Channels(_)) {
                assert_eq!(graph_format.pixel_byte(), expected.pixel_byte());
                assert_eq!(graph_format.has_alpha(), expected.has_alpha());
            } else {
                assert_eq!(graph_format, expected, "{source:?} {options:?}");
            }
        }
    }
}

#[test]
fn 画像の情報を調べる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = dx.make_graph(5, 3).unwrap();
    assert_eq!(dx.graph_texture_size(&graph), Ok((5, 3)));
    assert_eq!(
        dx.graph_use_base_graph_area(&graph),
        Ok(Rect::new(0, 0, 5, 3))
    );
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(1));
    assert_eq!(dx.graph_file_path(&graph), Ok(None));
    assert_eq!(
        dx.graph_texture_format(&graph),
        Ok(TextureFormat::Normal(ColorData::ARGB8))
    );
    // 機能レベル11の上限。
    assert_eq!(dx.max_graph_texture_size(), Ok((16384, 16384)));

    let other = common::builder().init();
    assert_eq!(other.map(|_| ()), Err(Error::AlreadyInitialized));
    dx.end().unwrap();
    let dx = common::builder().init().unwrap();
    assert_eq!(
        dx.graph_texture_size(&graph),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(
        dx.graph_use_base_graph_area(&graph),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(
        dx.graph_mipmap_count(&graph),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(dx.graph_file_path(&graph), Err(Error::HandleOwnerMismatch));
    assert_eq!(
        dx.graph_texture_format(&graph),
        Err(Error::HandleOwnerMismatch)
    );
}

#[test]
fn 描画を使わない設定ではエラーになる() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let options = GraphOptions::default();
    let disabled = Error::Graphics(GraphicsError::Disabled);
    assert_eq!(dx.max_graph_texture_size(), Err(disabled.clone()));
    assert_eq!(
        dx.tex_color_data(ColorData::ARGB8, &options),
        Err(disabled.clone())
    );
    assert_eq!(
        dx.make_graph_with_options(1, 1, &options).map(|_| ()),
        Err(disabled.clone())
    );
    assert_eq!(
        dx.load_graph_with_options("ない.bmp", &options).map(|_| ()),
        Err(disabled)
    );
    dx.set_use_no_blend_mode_param(true);
    assert!(dx.use_no_blend_mode_param());
}

#[test]
fn 読み込んだファイルのフルパスを覚える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("image.bmp");
    let image = base_image(ColorData::RGB8, 1, &[OTHER]);
    dx.save_base_image_to_bmp(&path, &image).unwrap();
    let graph = dx.load_graph(dir.0.join(r".\x\..\image.bmp")).unwrap();
    assert_eq!(dx.graph_file_path(&graph), Ok(Some(path)));

    // 相対パスは、カレントディレクトリからのパスとする。
    let previous = std::env::current_dir().unwrap();
    std::env::set_current_dir(&dir.0).unwrap();
    let graph = dx.load_graph("image.bmp");
    let current = std::env::current_dir().unwrap();
    std::env::set_current_dir(previous).unwrap();
    assert_eq!(
        dx.graph_file_path(&graph.unwrap()),
        Ok(Some(current.join("image.bmp")))
    );

    let result = dx.load_graph_with_options(dir.0.join("none.bmp"), &GraphOptions::default());
    assert!(matches!(
        result,
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));
}

/// カレントディレクトリがなく、`image.bmp`だけを開ける。
struct NoCurrentDir(Vec<u8>);

impl StreamFunction for NoCurrentDir {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        if path == Path::new("image.bmp") {
            Ok(Box::new(Cursor::new(self.0.clone())))
        } else {
            Err(ErrorKind::NotFound.into())
        }
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        Err(ErrorKind::Unsupported.into())
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        Err(ErrorKind::Unsupported.into())
    }
}

#[test]
fn フルパスにできない名前はそのまま覚える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("image.bmp");
    let image = base_image(ColorData::RGB8, 1, &[OTHER]);
    dx.save_base_image_to_bmp(&path, &image).unwrap();
    let data = std::fs::read(&path).unwrap();
    dx.change_stream_function(Some(Arc::new(NoCurrentDir(data))));
    let graph = dx.load_graph("image.bmp").unwrap();
    assert_eq!(dx.graph_file_path(&graph), Ok(Some("image.bmp".into())));
}

#[test]
fn ハンドルの情報を出力できないとエラーになる() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = common::builder()
        .out_application_log_valid_flag(true)
        .application_log_save_directory(&dir.0)
        .init()
        .unwrap();
    let _graph = dx.make_graph(1, 1).unwrap();
    // ファイルの全体をロックすると、ほかのハンドルからの書き込みが失敗する。
    let file = File::options()
        .read(true)
        .write(true)
        .open(dir.0.join("Log.txt"))
        .unwrap();
    file.lock().unwrap();
    // ハンドルがない種類でも、数を出力できない。
    for handle_type in [HandleType::Graph, HandleType::Sound] {
        assert!(matches!(
            dx.dump_handle_info(handle_type),
            Err(Error::Log(LogError::Os(_)))
        ));
    }
    file.unlock().unwrap();
    dx.dump_handle_info(HandleType::Graph).unwrap();
}

fn wav() -> Vec<u8> {
    let mut data = b"RIFF\x2c\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
    data.extend(44100_u32.to_le_bytes());
    data.extend((44100_u32 * 4).to_le_bytes());
    data.extend(b"\x04\0\x10\0data\x08\0\0\0");
    data.extend([0; 8]);
    data
}

#[test]
fn ハンドルを数えてログに出力する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let output = ManualSoundOutput::default();
    let builder = common::builder()
        .out_application_log_valid_flag(true)
        .application_log_save_directory(&dir.0);
    let dx = output.apply(builder).init().unwrap();
    let log_path = dir.0.join("Log.txt");
    // 直前の呼び出しから増えた、ログの行。
    let mut length = read_log(&log_path).len();
    let mut new_lines = || {
        let log = read_log(&log_path);
        let lines: Vec<_> = log[length..].lines().map(str::to_owned).collect();
        length = log.len();
        lines
    };

    let path = dir.0.join("image.bmp");
    let image = base_image(ColorData::RGB8, 2, &[OTHER; 6]);
    dx.save_base_image_to_bmp(&path, &image).unwrap();
    let made = dx.make_graph(30, 20).unwrap();
    let removed = dx.make_graph(1, 1).unwrap();
    let loaded = dx.load_graph(&path).unwrap();
    let copy = made.clone();
    let sound = dx.load_sound_mem_by_mem_image(&wav()).unwrap();
    assert_eq!(dx.handle_num(HandleType::Graph), 3);
    assert_eq!(dx.graph_num(), 3);
    assert_eq!(dx.handle_num(HandleType::Sound), 1);
    drop((made, removed));
    assert_eq!(dx.handle_num(HandleType::Graph), 2);

    new_lines();
    dx.dump_handle_info(HandleType::Graph).unwrap();
    let lines = new_lines();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(
        lines[0].ends_with("Graph 0: 大きさ 30x20、ファイルなし"),
        "{lines:?}"
    );
    let expected = format!("Graph 2: 大きさ 2x3、ファイル {}", path.display());
    assert!(lines[1].ends_with(&expected), "{lines:?}");
    assert!(lines[2].ends_with("Graphの合計: 2"), "{lines:?}");

    dx.dump_handle_info(HandleType::Sound).unwrap();
    let lines = new_lines();
    assert_eq!(lines.len(), 2, "{lines:?}");
    let expected = "Sound 3: 周波数 44100Hz、チャンネル数 2、長さ 2サンプル";
    assert!(lines[0].ends_with(expected), "{lines:?}");
    assert!(lines[1].ends_with("Soundの合計: 1"), "{lines:?}");

    dx.set_out_application_system_log_valid_flag(false);
    dx.dump_handle_info(HandleType::Graph).unwrap();
    assert!(new_lines().is_empty());

    drop((copy, loaded, sound));
    assert_eq!(dx.handle_num(HandleType::Graph), 0);
    assert_eq!(dx.handle_num(HandleType::Sound), 0);

    // 終了した後に破棄しても、次の`Dx`の数に影響しない。
    let graph = dx.make_graph(1, 1).unwrap();
    dx.end().unwrap();
    let dx = common::builder().init().unwrap();
    assert_eq!(dx.handle_num(HandleType::Graph), 0);
    drop(graph);
    assert_eq!(dx.handle_num(HandleType::Graph), 0);
}

fn read_log(path: &Path) -> String {
    let bytes = std::fs::read(PathBuf::from(path)).unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn ブレンドしない設定でも不透明度を使う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let alpha = load(
        &dx,
        ColorData::ARGB8,
        1,
        &[[255; 4]],
        &GraphOptions::default(),
    );
    let opaque = load(
        &dx,
        ColorData::XRGB8,
        1,
        &[[255; 4]],
        &GraphOptions::default(),
    );
    let draw = |graph: &Graph, trans: bool| {
        clear(&dx, BLACK);
        dx.draw_graph(0, 0, graph, trans).unwrap();
        screen(&dx).pixel(0, 0)[..3].to_vec()
    };
    assert!(!dx.use_no_blend_mode_param());
    dx.set_draw_blend_mode(BlendMode::NoBlend, 51);
    assert_eq!(draw(&alpha, true), [255; 3]);

    dx.set_use_no_blend_mode_param(true);
    assert!(dx.use_no_blend_mode_param());
    // アルファを持つ画像は、アルファで混ぜるため、不透明度0.2になる。
    assert_eq!(draw(&alpha, true), [51; 3]);
    // 透過色だけの画像は、混ぜずに、アルファが16より大きい画素を描く。
    assert_eq!(draw(&opaque, true), [255; 3]);
    dx.set_draw_blend_mode(BlendMode::NoBlend, 16);
    assert_eq!(draw(&opaque, true), [0; 3]);
    dx.set_draw_blend_mode(BlendMode::NoBlend, 17);
    assert_eq!(draw(&opaque, true), [255; 3]);
    // 透過を使わなければ、上書きする。
    assert_eq!(draw(&alpha, false), [255; 3]);

    dx.set_use_no_blend_mode_param(false);
    assert_eq!(draw(&alpha, true), [255; 3]);
    dx.set_draw_mode(DrawMode::Bilinear);
    assert_eq!(draw(&alpha, true), [255; 3]);
}
