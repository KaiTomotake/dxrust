//! 画像の作成、作り直し、転送、画素の直接の読み書きの試験。
//!
//! 期待値は、原典の`DxGraphics.cpp`と`DxGraphicsWin.cpp`の処理と、`docs/differences.md`の仕様から決めた。

#![cfg(windows)]

mod common;

use std::{
    cell::Cell,
    ffi::c_void,
    fs::File,
    path::{Path, PathBuf},
};

use common::{
    TempDir,
    graph::{Rgba, base_image, clear, color, rgba, screen},
};
use dxrust::{
    AlphaMasked,
    BaseImage,
    BmpImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorU8,
    CompressedFormat,
    CoreError,
    DibGraph,
    DibGraphOptions,
    Dx,
    Error,
    Graph,
    GraphColorBitDepth,
    GraphData,
    GraphImage,
    GraphOptions,
    GraphSource,
    GraphicsError,
    ImageError,
    ImageFileError,
    Rect,
    ResourceGraph,
    TextureFormat,
    TextureImage,
    TransColor,
    conv_graph_image_to_bitmap,
    testing::{read_back_compressed_graph, read_back_graph, read_back_graph_surface},
    windows::{
        Win32::{
            Foundation::{COLORREF, FreeLibrary, RECT},
            Graphics::Gdi::{
                CreateCompatibleDC,
                CreateSolidBrush,
                DeleteDC,
                DeleteObject,
                FillRect,
                SelectObject,
            },
            System::LibraryLoader::{
                BeginUpdateResourceW,
                EndUpdateResourceW,
                LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE,
                LoadLibraryExW,
                UpdateResourceW,
            },
        },
        core::{HSTRING, PCWSTR, w},
    },
};

const BACK: Rgba = [9, 8, 7, 6];
const BLACK: Rgba = [0, 0, 0, 255];
const KEY: Rgba = [250, 3, 77, 255];
const OTHER: Rgba = [40, 160, 220, 255];

fn image_error<T>(error: ImageError) -> Result<T, Error> {
    Err(Error::Core(CoreError::Image(error)))
}

/// `name`の引数が不正だというエラーか。
fn is_invalid_argument<T>(result: Result<T, Error>, expected: &str) -> bool {
    matches!(
        result,
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) if name == expected
    )
}

fn channels(num: u8, channel_type: ChannelType) -> ColorData {
    ChannelFormat::new(num, channel_type).unwrap().into()
}

fn default_options() -> GraphOptions {
    GraphOptions::default()
}

/// 場所ごとに違う、不透明な色。
fn pattern(x: u32, y: u32) -> Rgba {
    [
        20 + x as u8 * 16,
        30 + y as u8 * 24,
        200 - x as u8 * 3 - y as u8 * 5,
        255,
    ]
}

/// `pattern`を、色が重ならないように変えたもの。
fn pattern2(x: u32, y: u32) -> Rgba {
    let [r, g, b, a] = pattern(x, y);
    [g, b, r, a]
}

fn pixels_of(width: u32, height: u32, pixel: impl Fn(u32, u32) -> Rgba) -> Vec<Rgba> {
    (0..width * height)
        .map(|i| pixel(i % width, i / width))
        .collect()
}

fn image_of(
    color_data: ColorData,
    width: u32,
    height: u32,
    pixel: impl Fn(u32, u32) -> Rgba,
) -> BaseImage {
    base_image(color_data, width, &pixels_of(width, height, pixel))
}

/// テクスチャの全体の画素を、左上から順に返す。
fn pixels(dx: &Dx, graph: &Graph) -> Vec<Rgba> {
    read_back_graph(dx, graph, 0).unwrap().pixels
}

/// どの形式でも、テクスチャの面とミップマップの画素を返す。
fn surface_pixels(dx: &Dx, graph: &Graph, surface: u32, mip_map: u32) -> Vec<Rgba> {
    let image = read_back_graph_surface(dx, graph, surface, mip_map).unwrap();
    pixels_of(image.width(), image.height(), |x, y| {
        rgba(image.get_pixel(x as i32, y as i32).unwrap())
    })
}

fn format_of(dx: &Dx, graph: &Graph) -> ColorData {
    match dx.graph_texture_format(graph).unwrap() {
        TextureFormat::Normal(color_data) => color_data,
        format => panic!("{format:?}"),
    }
}

/// 透明な黒で塗った、アルファを使う画像。
fn alpha_canvas(dx: &Dx, width: u32, height: u32) -> Graph {
    let options = GraphOptions {
        alpha_channel: true,
        ..Default::default()
    };
    dx.make_graph_with_options(width, height, &options).unwrap()
}

fn init(width: u32, height: u32) -> Dx {
    common::builder().graph_mode(width, height).init().unwrap()
}

// 作成元

#[test]
fn 作成元の種類によらず同じ画像を作る() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let expected = pixels_of(3, 2, pattern);
    let image = base_image(ColorData::RGB8, 3, &expected);
    let dir = TempDir::new();
    let path = dir.0.join("image.bmp");
    dx.save_base_image_to_bmp(&path, &image).unwrap();
    let file = std::fs::read(&path).unwrap();
    let (bmp_info, graph_data) = conv_graph_image_to_bitmap(&image, false).unwrap();
    let bmp = BmpImage {
        bmp_info: &bmp_info,
        graph_data: &graph_data,
    };
    let dib = DibGraph::new(&image, &DibGraphOptions::default()).unwrap();
    let texture = TextureImage::new(
        channels(4, ChannelType::U8).into(),
        3,
        2,
        1,
        false,
        expected.concat(),
    )
    .unwrap();
    let options = default_options();
    let name = path.to_str().unwrap();

    let files = [
        dx.create_graph(name, &options),
        dx.create_graph(&name, &options),
        dx.create_graph(&name.to_owned(), &options),
        dx.create_graph(path.as_path(), &options),
        dx.create_graph(&path, &options),
        dx.load_graph(&path),
        dx.load_graph_with_options(&path, &options),
    ];
    let array: [u8; 78] = file.as_slice().try_into().unwrap();
    let others = [
        dx.create_graph(file.as_slice(), &options),
        dx.create_graph(&file, &options),
        dx.create_graph(&array, &options),
        dx.create_graph(&image, &options),
        dx.create_graph(&image.as_image_ref(), &options),
        dx.create_graph(&GraphImage::from(image.clone()), &options),
        dx.create_graph(&texture, &options),
        dx.create_graph(&GraphImage::from(texture.clone()), &options),
        dx.create_graph(&bmp, &options),
        dx.create_graph(&dib, &options),
    ];
    let full_path = dx.convert_full_path(&path, None).unwrap();
    for (graphs, file_path) in [
        (Vec::from(files), Some(full_path)),
        (Vec::from(others), None),
    ] {
        for (i, graph) in graphs.into_iter().enumerate() {
            let graph = graph.unwrap();
            assert_eq!(dx.graph_size(&graph), Ok((3, 2)), "{i}");
            assert_eq!(pixels(&dx, &graph), expected, "{i}");
            assert_eq!(dx.graph_file_path(&graph), Ok(file_path.clone()), "{i}");
        }
    }
}

#[test]
fn いろいろな形式と並びのイメージから作る() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let options = default_options();

    // パレット番号の画像。パレットの色も複製する。
    let mut palette = BaseImage::new(3, 1, ColorData::PAL8).unwrap();
    for (i, pixel) in [KEY, OTHER, BLACK].into_iter().enumerate() {
        palette.set_palette(i as u8 + 5, color(pixel)).unwrap();
        palette
            .set_pixel_pal_code(i as i32, 0, i as u8 + 5)
            .unwrap();
    }
    let graph = dx.create_graph(&palette, &options).unwrap();
    // 黒は、既定の透過色。
    assert_eq!(pixels(&dx, &graph), [KEY, OTHER, [0; 4]]);

    // 小数の形式。
    let values: Vec<f32> = vec![0.25, 0.5, 0.75, 1.0, 2.0, -1.0, 0.0, 0.5];
    let bytes: Vec<u8> = values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let float = channels(4, ChannelType::F32);
    let image = BaseImage::from_raw(1, 2, float, 16, bytes.as_slice()).unwrap();
    let graph = dx.create_graph(&image, &options).unwrap();
    assert_eq!(format_of(&dx, &graph), float);
    let actual = read_back_graph_surface(&dx, &graph, 0, 0).unwrap();
    assert_eq!(actual.data(), bytes);

    // 24ビットで、行の間と最後の行の後ろに余分なデータがある画像。原典の`CreateGraph`の引数に当たる。
    // 24ビットの画素は、青、緑、赤の順に並ぶ。
    let data = [
        1, 2, 3, 4, 5, 6, 99, 99, 99, //
        7, 8, 9, 10, 11, 12, 98, 98, 98, 98,
    ];
    let expected = [
        [3, 2, 1, 255],
        [6, 5, 4, 255],
        [9, 8, 7, 255],
        [12, 11, 10, 255],
    ];
    let image = BaseImage::from_raw(2, 2, ColorData::RGB8, 9, &data[..]).unwrap();
    let graph = dx.create_graph(&image, &options).unwrap();
    assert_eq!(pixels(&dx, &graph), expected);

    // 変換せずに使える形式でも、余分なデータを含めない。
    let source = image_of(ColorData::ARGB8, 5, 4, pattern);
    let part = source.derivation(Rect::new(1, 2, 4, 4)).unwrap();
    let graph = dx.create_graph(&part, &options).unwrap();
    assert_eq!(
        pixels(&dx, &graph),
        pixels_of(3, 2, |x, y| pattern(x + 1, y + 2))
    );
    // 書き込めるイメージも渡せる。
    let mut source = source;
    let part = source.derivation_mut(Rect::new(4, 0, 5, 1)).unwrap();
    let graph = dx.create_graph(&part, &options).unwrap();
    assert_eq!(pixels(&dx, &graph), [pattern(4, 0)]);
}

/// ミップマップごとに色が違う、4×2の画像。
fn mip_mapped(values: [u8; 3]) -> TextureImage {
    let data = [8, 2, 1]
        .into_iter()
        .zip(values)
        .flat_map(|(count, value)| [value, 20, 30, 255].repeat(count))
        .collect();
    TextureImage::new(channels(4, ChannelType::U8).into(), 4, 2, 3, false, data).unwrap()
}

/// DXT1の画像。`seed`によって内容が違う。
fn dxt1(width: u32, height: u32, mip_map_count: u32, seed: u8) -> TextureImage {
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let size = TextureImage::data_size(format, width, height, mip_map_count, false).unwrap();
    let data = (0..size).map(|i| i as u8 ^ seed).collect();
    TextureImage::new(format, width, height, mip_map_count, false, data).unwrap()
}

/// 面ごとに色が違う、2×2のキューブマップ。
fn cube_map(seed: u8, mip_map_count: u32) -> TextureImage {
    let count = if mip_map_count == 2 { 5 } else { 4 };
    let data = (0..6_u8)
        .flat_map(|face| [seed + face, 20, 30, 255].repeat(count))
        .collect();
    let format = channels(4, ChannelType::U8).into();
    TextureImage::new(format, 2, 2, mip_map_count, true, data).unwrap()
}

#[test]
fn ミップマップと圧縮形式とキューブマップを保って作る() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let graph = dx
        .create_graph(&mip_mapped([10, 20, 30]), &default_options())
        .unwrap();
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(3));
    for (mip_map, value) in [10, 20, 30].into_iter().enumerate() {
        let actual = read_back_graph(&dx, &graph, mip_map as u32).unwrap().pixels;
        assert_eq!(actual, vec![[value, 20, 30, 255]; actual.len()]);
    }

    let image = dxt1(8, 4, 2, 0);
    let graph = dx.create_graph(&image, &default_options()).unwrap();
    assert_eq!(dx.graph_texture_format(&graph), Ok(image.format()));
    for mip_map in 0..2 {
        assert_eq!(
            read_back_compressed_graph(&dx, &graph, 0, mip_map).unwrap(),
            image.surface_data(0, mip_map).unwrap()
        );
    }

    let options = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let graph = dx.create_graph(&cube_map(50, 1), &options).unwrap();
    for face in 0..6 {
        let expected = [[50 + face as u8, 20, 30, 255]; 4];
        assert_eq!(surface_pixels(&dx, &graph, face, 0), expected);
    }
    // キューブマップにしなければ、最初の面だけを使う。
    let graph = dx
        .create_graph(&cube_map(50, 1), &default_options())
        .unwrap();
    assert_eq!(pixels(&dx, &graph), [[50, 20, 30, 255]; 4]);
    // 6つの面がなければ、キューブマップにできない。
    let image = image_of(ColorData::ARGB8, 2, 2, pattern);
    assert_eq!(
        dx.create_graph(&image, &options).map(|_| ()),
        image_error(ImageError::SurfaceNotFound {
            surface: 1,
            mip_map: 0
        })
    );
}

#[test]
fn アルファマスクを付ける() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let source = pixels_of(2, 3, |x, y| {
        let [r, g, b, _] = pattern(x, y);
        [r, g, b, 77]
    });
    // マスクは赤の成分だけを使う。
    let mask = pixels_of(2, 3, |x, y| [x as u8 * 100 + y as u8 * 7 + 1, 200, 0, 99]);
    let expected = pixels_of(2, 3, |x, y| {
        let [r, g, b, _] = pattern(x, y);
        [r, g, b, x as u8 * 100 + y as u8 * 7 + 1]
    });
    let options = default_options();
    let masks = [
        base_image(ColorData::RGB8, 2, &mask),
        base_image(channels(4, ChannelType::U8), 2, &mask),
    ];
    for color_data in [
        ColorData::RGB8,
        ColorData::ARGB8,
        channels(4, ChannelType::U8),
    ] {
        let image = base_image(color_data, 2, &source);
        for alpha_mask in &masks {
            let source = AlphaMasked {
                image: &image,
                alpha_mask,
            };
            let graph = dx.create_graph(&source, &options).unwrap();
            assert_eq!(pixels(&dx, &graph), expected, "{color_data:?}");
            assert_eq!(dx.graph_file_path(&graph), Ok(None));
        }
    }

    // ミップマップを持つマスクは、最も大きい画像を使う。
    let image = image_of(ColorData::RGB8, 4, 2, pattern);
    let source = AlphaMasked {
        image: &image,
        alpha_mask: mip_mapped([10, 20, 30]),
    };
    let graph = dx.create_graph(&source, &options).unwrap();
    assert!(pixels(&dx, &graph).iter().all(|pixel| pixel[3] == 10));

    // ファイルとメモリの組み合わせ。名前から探すマスクより、指定したマスクを使う。
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    let image = base_image(ColorData::RGB8, 2, &pixels_of(2, 3, pattern));
    dx.save_base_image_to_dds(&path, &image).unwrap();
    // 名前から探すと、大きさが違うか壊れているため失敗する。
    let wrong = image_of(ColorData::RGB8, 1, 1, pattern);
    let found_path = dir.0.join("image_a.dds");
    dx.save_base_image_to_dds(&found_path, &wrong).unwrap();
    assert!(is_invalid_argument(dx.load_graph(&path), "alpha_mask"));
    std::fs::write(&found_path, b"broken").unwrap();
    assert!(dx.load_graph(&path).is_err());
    let mask_path = dir.0.join("mask.dds");
    dx.save_base_image_to_dds(&mask_path, &masks[0]).unwrap();
    let mask_file = std::fs::read(&mask_path).unwrap();
    let source = AlphaMasked {
        image: path.as_path(),
        alpha_mask: mask_file,
    };
    let graph = dx.create_graph(&source, &options).unwrap();
    assert_eq!(pixels(&dx, &graph), expected);
    let full_path = dx.convert_full_path(&path, None).unwrap();
    assert_eq!(dx.graph_file_path(&graph), Ok(Some(full_path)));

    // 大きさが違うマスク。
    for (width, height) in [(1, 3), (2, 2), (3, 3), (2, 4)] {
        let source = AlphaMasked {
            image: &image,
            alpha_mask: image_of(ColorData::RGB8, width, height, pattern),
        };
        assert!(is_invalid_argument(
            dx.create_graph(&source, &options),
            "alpha_mask"
        ));
    }

    // ブレンド画像では、マスクを読まない。
    let options = GraphOptions {
        blend_graph: true,
        ..Default::default()
    };
    let source = AlphaMasked {
        image: &image,
        alpha_mask: "none.png",
    };
    let graph = dx.create_graph(&source, &options).unwrap();
    let expected = pixels_of(2, 3, |x, y| {
        let [r, g, b, _] = pattern(x, y);
        [r, g, b, r]
    });
    assert_eq!(pixels(&dx, &graph), expected);
    assert!(dx.create_graph(&source, &default_options()).is_err());
}

#[test]
fn 左右を反転する() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let reverse = GraphOptions {
        reverse: true,
        ..Default::default()
    };
    let flipped = pixels_of(3, 2, |x, y| pattern(2 - x, y));
    for color_data in [
        ColorData::RGB8,
        ColorData::ARGB8,
        channels(4, ChannelType::U8),
    ] {
        let image = image_of(color_data, 3, 2, pattern);
        let graph = dx.create_graph(&image, &reverse).unwrap();
        assert_eq!(pixels(&dx, &graph), flipped, "{color_data:?}");
    }

    // アルファマスクも反転する。
    let source = AlphaMasked {
        image: image_of(ColorData::RGB8, 3, 1, pattern),
        alpha_mask: image_of(ColorData::RGB8, 3, 1, |x, _| [x as u8 + 1; 4]),
    };
    let graph = dx.create_graph(&source, &reverse).unwrap();
    let expected = pixels_of(3, 1, |x, _| {
        let [r, g, b, _] = pattern(2 - x, 0);
        [r, g, b, 3 - x as u8]
    });
    assert_eq!(pixels(&dx, &graph), expected);

    // 透過色を選ぶ左上の画素は、反転した後のもの。
    let options = GraphOptions {
        trans_color: TransColor::LeftUp,
        ..reverse.clone()
    };
    let image = base_image(ColorData::RGB8, 2, &[OTHER, KEY]);
    let graph = dx.create_graph(&image, &options).unwrap();
    let transparent = [KEY[0], KEY[1], KEY[2], 0];
    assert_eq!(pixels(&dx, &graph), [transparent, OTHER]);
    // 色を置き換えるときも同じ。
    let options = GraphOptions {
        trans_color_graph: true,
        ..options
    };
    let graph = dx.create_graph(&image, &options).unwrap();
    assert_eq!(
        pixels(&dx, &graph),
        [[OTHER[0], OTHER[1], OTHER[2], 0], OTHER]
    );

    // ブレンド画像。
    let options = GraphOptions {
        blend_graph: true,
        ..reverse.clone()
    };
    let graph = dx.create_graph(&image, &options).unwrap();
    assert_eq!(
        pixels(&dx, &graph),
        [
            [KEY[0], KEY[1], KEY[2], KEY[0]],
            [OTHER[0], OTHER[1], OTHER[2], OTHER[0]]
        ]
    );

    // ミップマップは、すべて反転する。
    let format = channels(4, ChannelType::U8).into();
    let colors = [
        [1, 0, 0, 255],
        [2, 0, 0, 255],
        [3, 0, 0, 255],
        [4, 0, 0, 255],
    ];
    let small = [[5, 0, 0, 255], [6, 0, 0, 255]];
    let data = [&colors[..], &small[..]].concat().concat();
    let image = TextureImage::new(format, 4, 1, 2, false, data).unwrap();
    let graph = dx.create_graph(&image, &reverse).unwrap();
    let [a, b, c, d] = colors;
    assert_eq!(pixels(&dx, &graph), [d, c, b, a]);
    let actual = read_back_graph(&dx, &graph, 1).unwrap().pixels;
    assert_eq!(actual, [small[1], small[0]]);

    // 圧縮形式は展開する。
    let image = dxt1(4, 4, 1, 0x5A);
    let mut expected = image.convert_normal_format(0, 0).unwrap();
    expected.reverse_h();
    let graph = dx.create_graph(&image, &reverse).unwrap();
    assert_eq!(
        pixels(&dx, &graph),
        pixels_of(4, 4, |x, y| rgba(
            expected.get_pixel(x as i32, y as i32).unwrap()
        ))
    );
    let format = TextureFormat::Compressed(CompressedFormat::Bc7Unorm);
    let image = TextureImage::new(format, 4, 4, 1, false, vec![0; 16]).unwrap();
    assert!(dx.create_graph(&image, &default_options()).is_ok());
    assert_eq!(
        dx.create_graph(&image, &reverse).map(|_| ()),
        image_error(ImageError::UnsupportedFormat)
    );
}

/// 渡された設定を記録する、独自の作成元。
struct Custom {
    options: Cell<Option<GraphOptions>>,
    file_path: Option<PathBuf>,
}

impl GraphSource for Custom {
    fn graph_data(&self, _: &Dx, options: &GraphOptions) -> Result<GraphData, Error> {
        self.options.set(Some(options.clone()));
        let image = base_image(ColorData::RGB8, 1, &[OTHER]);
        Ok(GraphData {
            file_path: self.file_path.clone(),
            ..image.into()
        })
    }
}

/// 必ず失敗する作成元。
struct Failing;

impl GraphSource for Failing {
    fn graph_data(&self, _: &Dx, _: &GraphOptions) -> Result<GraphData, Error> {
        Err(CoreError::invalid_argument("failing", "試験").into())
    }
}

#[test]
fn 独自の作成元を使う() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let options = GraphOptions {
        trans_color: TransColor::None,
        ..Default::default()
    };
    let source = Custom {
        options: Cell::new(None),
        file_path: Some("custom".into()),
    };
    let graph = dx.create_graph(&source, &options).unwrap();
    assert_eq!(source.options.take(), Some(options.clone()));
    assert_eq!(surface_pixels(&dx, &graph, 0, 0), [OTHER]);
    assert_eq!(dx.graph_file_path(&graph), Ok(Some("custom".into())));

    assert!(is_invalid_argument(
        dx.create_graph(&Failing, &options),
        "failing"
    ));
    assert!(is_invalid_argument(
        dx.re_create_graph(&graph, &Failing, &options),
        "failing"
    ));
    assert!(is_invalid_argument(
        dx.blt_to_graph(&Failing, 0, 0, &graph, &options),
        "failing"
    ));
    assert_eq!(dx.graph_file_path(&graph), Ok(Some("custom".into())));
}

#[test]
fn 作れない画像はエラーになる() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let options = default_options();
    let file_error = |result: Result<Graph, Error>| match result {
        Err(Error::Core(CoreError::File(_))) => true,
        Err(error) => panic!("{error:?}"),
        Ok(_) => false,
    };
    assert!(file_error(dx.create_graph("none.png", &options)));
    assert!(matches!(
        dx.create_graph(&[0; 100], &options),
        Err(Error::ImageFile(ImageFileError::UnknownFormat))
    ));
    let (bmp_info, graph_data) =
        conv_graph_image_to_bitmap(&image_of(ColorData::RGB8, 2, 2, pattern), false).unwrap();
    let bmp = BmpImage {
        bmp_info: &bmp_info,
        // 最後の行の余白の2バイトはなくてもよいが、画素が1バイト足りない。
        graph_data: &graph_data[3..],
    };
    assert!(matches!(
        dx.create_graph(&bmp, &options),
        Err(Error::ImageFile(ImageFileError::Truncated { .. }))
    ));
    // 機能レベル11の上限は16384。
    let max = BaseImage::new(16384, 1, ColorData::ARGB8).unwrap();
    assert!(dx.create_graph(&max, &options).is_ok());
    let image = BaseImage::new(1, 16385, ColorData::ARGB8).unwrap();
    assert_eq!(
        dx.create_graph(&image, &options).map(|_| ()),
        image_error(ImageError::InvalidSize {
            width: 1,
            height: 16385
        })
    );
    assert_eq!(dx.graph_num(), 0);
}

#[test]
fn 描画を使わない設定では作成元を読まない() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let result = dx.create_graph(&Failing, &default_options()).map(|_| ());
    assert_eq!(result, Err(Error::Graphics(GraphicsError::Disabled)));
}

#[test]
fn 別のdxの画像は使えない() {
    let _lock = common::lock();
    let options = default_options();
    let old = init(320, 240);
    let graph = old.make_graph(1, 1).unwrap();
    let lock = old.graph_lock(&graph, false).unwrap();
    drop(lock);
    drop(old);
    let dx = init(320, 240);
    let mismatch = Err(Error::HandleOwnerMismatch);
    // 作成元を読む前に調べる。
    assert_eq!(dx.re_create_graph(&graph, &Failing, &options), mismatch);
    assert_eq!(dx.blt_to_graph(&Failing, 0, 0, &graph, &options), mismatch);
    assert_eq!(dx.graph_lock(&graph, true).map(|_| ()), mismatch);
}

// リソース

/// 32ビットのビットマップの`BITMAPINFO`と、下の行から順に並ぶ画素。
fn dib_resource() -> Vec<u8> {
    let mut data = vec![];
    // biSize、biWidth、biHeight
    for value in [40_u32, 2, 2] {
        data.extend(value.to_le_bytes());
    }
    // biPlanes、biBitCount
    for value in [1_u16, 32] {
        data.extend(value.to_le_bytes());
    }
    data.extend([0; 24]);
    // 青、緑、赤、使わない値の順。
    for [r, g, b, _] in [pattern(0, 1), pattern(1, 1), pattern(0, 0), pattern(1, 0)] {
        data.extend([b, g, r, 0]);
    }
    data
}

#[test]
fn リソースから作る() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let module_path = dir.0.join("module.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &module_path).unwrap();
    let dx = init(320, 240);
    let image = image_of(ColorData::RGB8, 2, 2, pattern2);
    let path = dir.0.join("image.png");
    dx.save_base_image_to_png(&path, &image, 6).unwrap();
    let png = std::fs::read(&path).unwrap();
    let id = |id: u16| PCWSTR(std::ptr::without_provenance(id.into()));
    let dib = dib_resource();
    // SAFETY: 名前と種類は、番号か終端付きの文字列で、データは呼び出しの間有効である。
    unsafe {
        let update = BeginUpdateResourceW(&HSTRING::from(module_path.as_path()), true).unwrap();
        // `RT_BITMAP`は2。
        for (kind, name, data) in [
            (id(2), id(101), &dib),
            (id(2), w!("TITLE"), &dib),
            (w!("PNG"), w!("PLAYER"), &png),
            (id(10), id(7), &png),
        ] {
            let address = data.as_ptr().cast::<c_void>();
            UpdateResourceW(update, kind, name, 0, Some(address), data.len() as u32).unwrap();
        }
        EndUpdateResourceW(update, false).unwrap();
    }

    let options = default_options();
    // SAFETY: データとして読むだけで、コードは実行しない。`dx`が使わなくなった後に解放する。
    let module = unsafe {
        let name = HSTRING::from(module_path.as_path());
        let module = LoadLibraryExW(&name, None, LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE).unwrap();
        dx.set_resource_module(Some(module));
        module
    };
    for name in [101.into(), "TITLE".into()] {
        let graph = dx
            .create_graph(&ResourceGraph::Bitmap(name), &options)
            .unwrap();
        assert_eq!(pixels(&dx, &graph), pixels_of(2, 2, pattern));
        assert_eq!(dx.graph_file_path(&graph), Ok(None));
    }
    for (name, kind) in [("PLAYER".into(), "PNG".into()), (7.into(), 10.into())] {
        let graph = dx
            .create_graph(&ResourceGraph::File { name, kind }, &options)
            .unwrap();
        assert_eq!(pixels(&dx, &graph), pixels_of(2, 2, pattern2));
    }
    for source in [
        ResourceGraph::Bitmap(102.into()),
        ResourceGraph::Bitmap("PLAYER".into()),
        ResourceGraph::File {
            name: 101.into(),
            kind: "PNG".into(),
        },
    ] {
        assert!(matches!(
            dx.create_graph(&source, &options),
            Err(Error::System(_))
        ));
    }
    // ビットマップのリソースは、画像ファイルの内容ではない。
    let source = ResourceGraph::File {
        name: 101.into(),
        kind: 2.into(),
    };
    assert!(matches!(
        dx.create_graph(&source, &options),
        Err(Error::ImageFile(ImageFileError::UnknownFormat))
    ));
    drop(dx);
    // SAFETY: `module`を使う値は残っていない。
    unsafe { FreeLibrary(module) }.unwrap();
}

#[test]
fn gdiで描いたビットマップを読む() {
    let source = image_of(ColorData::RGB8, 3, 2, pattern);
    let mut palette = BaseImage::new(3, 2, ColorData::PAL8).unwrap();
    palette.set_palette(1, color(KEY)).unwrap();
    palette.set_palette(2, color(OTHER)).unwrap();
    for (x, y, code) in [
        (0, 0, 1),
        (1, 0, 2),
        (2, 0, 1),
        (0, 1, 2),
        (1, 1, 2),
        (2, 1, 1),
    ] {
        palette.set_pixel_pal_code(x, y, code).unwrap();
    }
    for image in [&source, &palette] {
        let dib = DibGraph::new(image, &DibGraphOptions::default()).unwrap();
        // SAFETY: 作った資源だけを使い、元に戻してから解放する。
        unsafe {
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, dib.handle().into());
            // `COLORREF`は、下位から赤、緑、青の順。
            let brush = CreateSolidBrush(COLORREF(u32::from_le_bytes([KEY[0], KEY[1], KEY[2], 0])));
            let rect = RECT {
                left: 1,
                top: 1,
                right: 2,
                bottom: 2,
            };
            assert_ne!(FillRect(dc, &rect, brush), 0);
            SelectObject(dc, old);
            DeleteObject(brush.into()).unwrap();
            DeleteDC(dc).unwrap();
        }
        let actual = dib.base_image().unwrap();
        assert_eq!(actual.color_data(), ColorData::XRGB8);
        for y in 0..2 {
            for x in 0..3 {
                let expected = if (x, y) == (1, 1) {
                    color(KEY)
                } else {
                    image.get_pixel(x, y).unwrap()
                };
                let actual = actual.get_pixel(x, y).unwrap();
                assert_eq!(actual, ColorU8 { a: 255, ..expected }, "({x}, {y})");
            }
        }
    }
}

// 作り直し

#[test]
fn 画像の内容を置き換える() {
    let _lock = common::lock();
    let dx = init(6, 2);
    let options = default_options();
    let graph = dx
        .create_graph(&image_of(ColorData::RGB8, 3, 2, pattern), &options)
        .unwrap();
    let copy = graph.clone();
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &graph, false).unwrap();
    // 先に呼んだ描画は、置き換える前の内容になる。
    let image = image_of(ColorData::RGB8, 3, 2, pattern2);
    dx.re_create_graph(&graph, &image, &options).unwrap();
    dx.draw_graph(3, 0, &copy, false).unwrap();
    let expected = |x, y| {
        if x < 3 {
            pattern(x, y)
        } else {
            pattern2(x - 3, y)
        }
    };
    let actual = screen(&dx);
    for (x, y) in (0..12).map(|i| (i % 6, i / 6)) {
        assert_eq!(actual.pixel(x, y)[..3], expected(x, y)[..3], "({x}, {y})");
    }
    assert_eq!(pixels(&dx, &graph), pixels_of(3, 2, pattern2));
    assert_eq!(dx.graph_num(), 1);

    // 大きさが違えば、何も変えない。
    for (width, height) in [(2, 2), (3, 1), (4, 2), (3, 3), (2, 3)] {
        let image = image_of(ColorData::RGB8, width, height, pattern);
        assert!(is_invalid_argument(
            dx.re_create_graph(&graph, &image, &options),
            "source"
        ));
    }
    let source = AlphaMasked {
        image: image_of(ColorData::RGB8, 3, 2, pattern),
        alpha_mask: image_of(ColorData::RGB8, 3, 1, pattern),
    };
    assert!(is_invalid_argument(
        dx.re_create_graph(&graph, &source, &options),
        "alpha_mask"
    ));
    assert_eq!(pixels(&dx, &graph), pixels_of(3, 2, pattern2));
}

#[test]
fn ファイルから置き換えるとパスも変わる() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let options = default_options();
    let dir = TempDir::new();
    let save = |name: &str, pixel: fn(u32, u32) -> Rgba| {
        let path = dir.0.join(name);
        dx.save_base_image_to_dds(&path, &image_of(ColorData::RGB8, 2, 2, pixel))
            .unwrap();
        path
    };
    let first = save("first.dds", pattern);
    let second = save("second.dds", pattern2);
    save("second_a.dds", |x, y| [x as u8 + y as u8 * 2 + 50; 4]);
    let full_path = |path: &Path| Ok(Some(dx.convert_full_path(path, None).unwrap()));

    let graph = dx.load_graph(&first).unwrap();
    let part = dx.derivation_graph(&graph, Rect::new(0, 0, 1, 1)).unwrap();
    assert_eq!(dx.graph_file_path(&graph), full_path(&first));
    dx.re_create_graph(&graph, &second, &options).unwrap();
    // 名前に`_a`を付けたファイルも、アルファマスクとして読む。
    let masked = pixels_of(2, 2, |x, y| {
        let [r, g, b, _] = pattern2(x, y);
        [r, g, b, x as u8 + y as u8 * 2 + 50]
    });
    assert_eq!(pixels(&dx, &graph), masked);
    assert_eq!(dx.graph_file_path(&graph), full_path(&second));
    // パスは、画像ごとに覚えている。
    assert_eq!(dx.graph_file_path(&part), full_path(&first));

    // 失敗したときは変えない。
    assert!(dx.re_create_graph(&graph, "none.dds", &options).is_err());
    let wrong = dir.0.join("wrong.dds");
    dx.save_base_image_to_dds(&wrong, &image_of(ColorData::RGB8, 1, 2, pattern))
        .unwrap();
    assert!(dx.re_create_graph(&graph, &wrong, &options).is_err());
    assert_eq!(dx.graph_file_path(&graph), full_path(&second));
    assert_eq!(pixels(&dx, &graph), masked);
    // 転送では変わらない。
    dx.blt_to_graph(&first, 0, 0, &graph, &options).unwrap();
    assert_eq!(pixels(&dx, &graph), pixels_of(2, 2, pattern));
    assert_eq!(dx.graph_file_path(&graph), full_path(&second));
    // ファイルでない作成元なら、なくなる。
    let reverse = GraphOptions {
        reverse: true,
        ..Default::default()
    };
    let image = image_of(ColorData::RGB8, 2, 2, pattern);
    dx.re_create_graph(&graph, &image, &reverse).unwrap();
    assert_eq!(
        pixels(&dx, &graph),
        pixels_of(2, 2, |x, y| pattern(1 - x, y))
    );
    assert_eq!(dx.graph_file_path(&graph), Ok(None));
}

#[test]
fn 置き換えるときも作成と同じように設定を適用する() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let key = [KEY[0], KEY[1], KEY[2], 40];
    let source = [key, OTHER, [90, 80, 70, 120], BLACK];
    let mask = [[0; 4], [255; 4], [128; 4], [64; 4]];
    let mask = base_image(ColorData::RGB8, 2, &mask);
    let trans_colors = [
        TransColor::default(),
        TransColor::None,
        TransColor::Color(color(KEY)),
        TransColor::LeftUp,
    ];
    let formats = [
        ColorData::ARGB8,
        ColorData::XRGB8,
        ColorData::RGB8,
        channels(4, ChannelType::U8),
        channels(3, ChannelType::U8),
        channels(1, ChannelType::U8),
        channels(2, ChannelType::U8),
    ];
    for color_data in formats {
        let image = base_image(color_data, 2, &source);
        for (i, trans_color) in (0..64).flat_map(|i| trans_colors.map(|color| (i, color))) {
            let flag = |bit: u32| i >> bit & 1 == 1;
            let options = GraphOptions {
                trans_color,
                trans_color_graph: flag(0),
                blend_graph: flag(1),
                premul_alpha: flag(2),
                reverse: flag(3),
                ..Default::default()
            };
            // 転送では使わない設定。
            let transfer_options = GraphOptions {
                color_bit_depth: GraphColorBitDepth::Bit16,
                alpha_channel: true,
                cube_map: true,
                ..options.clone()
            };
            let graph = alpha_canvas(&dx, 2, 2);
            let expected = if flag(4) {
                if flag(5) {
                    continue;
                }
                let source = AlphaMasked {
                    image: &image,
                    alpha_mask: &mask,
                };
                dx.re_create_graph(&graph, &source, &transfer_options)
                    .unwrap();
                dx.create_graph(&source, &options).unwrap()
            } else if flag(5) {
                dx.blt_to_graph(&image, 0, 0, &graph, &transfer_options)
                    .unwrap();
                dx.create_graph(&image, &options).unwrap()
            } else {
                dx.re_create_graph(&graph, &image, &transfer_options)
                    .unwrap();
                dx.create_graph(&image, &options).unwrap()
            };
            // テクスチャの形式は変わらない。
            assert_eq!(format_of(&dx, &graph), ColorData::ARGB8);
            let mut expected_pixels = surface_pixels(&dx, &expected, 0, 0);
            if let ColorData::Channels(format) = format_of(&dx, &expected) {
                // 1成分か2成分のテクスチャでは、足りない成分は0になる。
                for pixel in &mut expected_pixels {
                    pixel[format.channel_num().min(3).into()..3].fill(0);
                }
            }
            assert_eq!(
                pixels(&dx, &graph),
                expected_pixels,
                "{color_data:?} {options:?} マスク: {}",
                flag(4)
            );
        }
    }
}

#[test]
fn 置き換えてもテクスチャの形式は変わらない() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let bit16 = |trans_color, alpha_channel| GraphOptions {
        trans_color,
        alpha_channel,
        color_bit_depth: GraphColorBitDepth::Bit16,
        ..Default::default()
    };
    // どの形式でも、8ビットの値を切り捨てて得られる。
    let source = [[0x1f, 0x2e, 0x3d, 0xff], [0xab, 0xcd, 0xef, 0x4f]];
    let image = base_image(ColorData::ARGB8, 2, &source);
    let read16 = |graph: &Graph| {
        let image = read_back_graph_surface(&dx, graph, 0, 0).unwrap();
        let (values, _) = image.data().as_chunks::<2>();
        [u16::from_le_bytes(values[0]), u16::from_le_bytes(values[1])]
    };
    for (options, format, expected) in [
        (
            bit16(TransColor::default(), true),
            ColorData::ARGB4,
            [0xf123, 0x4ace],
        ),
        // 赤、緑、青は上位の5ビット。アルファは上位の1ビット。
        (
            bit16(TransColor::default(), false),
            ColorData::A1R5G5B5,
            [0x8ca7, 0x573d],
        ),
        // 緑だけが6ビット。
        (
            bit16(TransColor::None, false),
            ColorData::R5G6B5,
            [0x1967, 0xae7d],
        ),
    ] {
        let graph = dx.make_graph_with_options(2, 1, &options).unwrap();
        dx.re_create_graph(&graph, &image, &default_options())
            .unwrap();
        assert_eq!(format_of(&dx, &graph), format);
        assert_eq!(read16(&graph), expected, "{format:?}");
    }

    // アルファを持たない32ビットの形式。
    let options = GraphOptions {
        trans_color: TransColor::None,
        ..Default::default()
    };
    let graph = dx.make_graph_with_options(2, 1, &options).unwrap();
    dx.re_create_graph(&graph, &image, &default_options())
        .unwrap();
    assert_eq!(format_of(&dx, &graph), ColorData::XRGB8);
    let opaque = source.map(|[r, g, b, _]| [r, g, b, 255]);
    assert_eq!(surface_pixels(&dx, &graph, 0, 0), opaque);

    // 1成分と2成分の形式。足りない成分は捨てる。転送元にない成分は0になる。
    for (num, expected) in [(1, vec![0x1f, 0xab]), (2, vec![0x1f, 0x2e, 0xab, 0xcd])] {
        let base = BaseImage::new(2, 1, channels(num, ChannelType::U8)).unwrap();
        let graph = dx.create_graph(&base, &default_options()).unwrap();
        for source_format in [
            ColorData::ARGB8,
            ColorData::RGB8,
            channels(4, ChannelType::U8),
            channels(num, ChannelType::U8),
        ] {
            let image = base_image(source_format, 2, &source);
            dx.re_create_graph(&graph, &image, &default_options())
                .unwrap();
            let actual = read_back_graph_surface(&dx, &graph, 0, 0).unwrap();
            assert_eq!(actual.color_data(), channels(num, ChannelType::U8));
            assert_eq!(actual.data()[..expected.len()], expected);
        }
    }
    let two = BaseImage::new(2, 1, channels(2, ChannelType::U8)).unwrap();
    let graph = dx.create_graph(&two, &default_options()).unwrap();
    let one = base_image(channels(1, ChannelType::U8), 2, &source);
    dx.re_create_graph(&graph, &one, &default_options())
        .unwrap();
    let actual = read_back_graph_surface(&dx, &graph, 0, 0).unwrap();
    assert_eq!(actual.data()[..4], [0x1f, 0, 0xab, 0]);

    // 1成分と2成分の、16ビットと小数の形式からの変換。ない色は0に、アルファは最大になる。
    for (channel_type, unit) in [
        (ChannelType::U16, 0xFFFF_u16.to_le_bytes().to_vec()),
        (ChannelType::F16, 0x3C00_u16.to_le_bytes().to_vec()),
        (ChannelType::F32, 1.0_f32.to_le_bytes().to_vec()),
    ] {
        let four = BaseImage::new(1, 1, channels(4, channel_type)).unwrap();
        let graph = dx.create_graph(&four, &default_options()).unwrap();
        for num in [1, 2] {
            let mut image = BaseImage::new(1, 1, channels(num, channel_type)).unwrap();
            let row = image.rows_mut().next().unwrap();
            row.copy_from_slice(&unit.repeat(num.into()));
            dx.re_create_graph(&graph, &image, &default_options())
                .unwrap();
            let actual = read_back_graph_surface(&dx, &graph, 0, 0).unwrap();
            let zero = vec![0; unit.len()];
            let expected: Vec<_> = (0..4)
                .flat_map(|i| if i < num || i == 3 { &unit } else { &zero })
                .copied()
                .collect();
            assert_eq!(actual.data(), expected, "{channel_type:?} {num}");
        }
    }

    // 小数の形式への変換。0と255は、正確に0と1になる。
    let float = channels(4, ChannelType::F32);
    let base = BaseImage::new(1, 1, float).unwrap();
    let graph = dx.create_graph(&base, &default_options()).unwrap();
    let image = base_image(ColorData::ARGB8, 1, &[[255, 0, 255, 0]]);
    dx.re_create_graph(&graph, &image, &default_options())
        .unwrap();
    let actual = read_back_graph_surface(&dx, &graph, 0, 0).unwrap();
    let expected = [1.0_f32, 0.0, 1.0, 0.0].map(f32::to_le_bytes);
    assert_eq!(actual.data(), expected.as_flattened());
}

#[test]
fn ミップマップを置き換えるか作り直す() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let options = default_options();
    let graph = dx.create_graph(&mip_mapped([1, 2, 3]), &options).unwrap();
    let values = |graph: &Graph| {
        [0, 1, 2].map(|mip_map| {
            let pixels = read_back_graph(&dx, graph, mip_map).unwrap().pixels;
            assert_eq!(pixels, vec![pixels[0]; pixels.len()]);
            pixels[0][0]
        })
    };
    // 同じ数だけあれば、それを使う。
    dx.re_create_graph(&graph, &mip_mapped([10, 20, 30]), &options)
        .unwrap();
    assert_eq!(values(&graph), [10, 20, 30]);
    // なければ、最も大きい画像から作り直す。
    let flat = |value| base_image(ColorData::ARGB8, 4, &[[value, 20, 30, 255]; 8]);
    dx.re_create_graph(&graph, &flat(40), &options).unwrap();
    assert_eq!(values(&graph), [40; 3]);
    dx.re_create_graph(&graph, &mip_mapped([10, 20, 30]), &options)
        .unwrap();
    dx.blt_to_graph(&flat(50), 0, 0, &graph, &options).unwrap();
    assert_eq!(values(&graph), [50; 3]);
    // 数が足りないときも作り直す。
    let format = channels(4, ChannelType::U8).into();
    let data = [[60, 20, 30, 255].repeat(8), [99, 20, 30, 255].repeat(2)].concat();
    let image = TextureImage::new(format, 4, 2, 2, false, data).unwrap();
    dx.re_create_graph(&graph, &image, &options).unwrap();
    assert_eq!(values(&graph), [60; 3]);
    // 一部だけを置き換えるときも作り直す。
    let half = base_image(ColorData::ARGB8, 2, &[[100, 20, 30, 255]; 4]);
    dx.blt_to_graph(&half, 2, 0, &graph, &options).unwrap();
    let small = read_back_graph(&dx, &graph, 1).unwrap().pixels;
    assert_eq!(small, [[60, 20, 30, 255], [100, 20, 30, 255]]);
    // ずらした転送では、転送元のミップマップを使わない。
    dx.re_create_graph(&graph, &flat(60), &options).unwrap();
    dx.blt_to_graph(&mip_mapped([100, 1, 2]), 2, 0, &graph, &options)
        .unwrap();
    let small = read_back_graph(&dx, &graph, 1).unwrap().pixels;
    assert_eq!(small, [[60, 20, 30, 255], [100, 20, 30, 255]]);

    // 大きい画像の左上を転送したときも、転送元のミップマップを使わない。
    dx.re_create_graph(&graph, &flat(60), &options).unwrap();
    let data = [[70, 20, 30, 255].repeat(32), [99, 20, 30, 255].repeat(8)];
    let large = [data.concat(), [98, 20, 30, 255].repeat(2)].concat();
    let large = TextureImage::new(format, 8, 4, 3, false, large).unwrap();
    dx.blt_to_graph(&large, 0, 0, &graph, &options).unwrap();
    assert_eq!(values(&graph), [70; 3]);

    // ミップマップを持たない画像には、最も大きい画像だけを使う。
    let graph = dx.create_graph(&flat(1), &options).unwrap();
    dx.re_create_graph(&graph, &mip_mapped([10, 20, 30]), &options)
        .unwrap();
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(1));
    assert_eq!(pixels(&dx, &graph), [[10, 20, 30, 255]; 8]);
}

#[test]
fn キューブマップの面を置き換える() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let cube = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    // キューブマップかどうかは、設定ではなく、置き換える画像で決まる。
    for options in [cube.clone(), default_options()] {
        let graph = dx.create_graph(&cube_map(10, 2), &cube).unwrap();
        dx.re_create_graph(&graph, &cube_map(100, 2), &options)
            .unwrap();
        for face in 0..6 {
            let expected = [100 + face as u8, 20, 30, 255];
            assert_eq!(surface_pixels(&dx, &graph, face, 0), [expected; 4]);
            assert_eq!(surface_pixels(&dx, &graph, face, 1), [expected]);
        }
        let image = image_of(ColorData::ARGB8, 2, 2, pattern);
        assert_eq!(
            dx.re_create_graph(&graph, &image, &options),
            image_error(ImageError::SurfaceNotFound {
                surface: 1,
                mip_map: 0
            })
        );
        assert_eq!(surface_pixels(&dx, &graph, 5, 0), [[105, 20, 30, 255]; 4]);

        // キューブマップでない画像には、最初の面を使う。
        let graph = alpha_canvas(&dx, 2, 2);
        dx.re_create_graph(&graph, &cube_map(100, 1), &options)
            .unwrap();
        assert_eq!(pixels(&dx, &graph), [[100, 20, 30, 255]; 4]);
    }

    // ミップマップの数が違っても、面ごとに対応する画像を使う。
    let graph = dx.create_graph(&cube_map(10, 1), &cube).unwrap();
    dx.re_create_graph(&graph, &cube_map(100, 2), &cube)
        .unwrap();
    for face in 0..6 {
        let expected = [[100 + face as u8, 20, 30, 255]; 4];
        assert_eq!(surface_pixels(&dx, &graph, face, 0), expected);
    }

    // 一部の転送は、面ごとに対応する部分を使う。
    let graph = dx.create_graph(&cube_map(10, 1), &cube).unwrap();
    dx.blt_to_graph(&cube_map(100, 1), 1, 1, &graph, &cube)
        .unwrap();
    for face in 0..6 {
        let old = [10 + face as u8, 20, 30, 255];
        let new = [100 + face as u8, 20, 30, 255];
        assert_eq!(surface_pixels(&dx, &graph, face, 0), [old, old, old, new]);
    }
}

#[test]
fn 圧縮形式の画像は同じ形式の全体だけを置き換えられる() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let options = default_options();
    let old = dxt1(8, 8, 2, 0);
    let new = dxt1(8, 8, 2, 0xA5);
    let graph = dx.create_graph(&old, &options).unwrap();
    let data = |graph: &Graph| {
        [0, 1].map(|mip_map| read_back_compressed_graph(&dx, graph, 0, mip_map).unwrap())
    };
    let surfaces = |image: &TextureImage| {
        [0, 1].map(|mip_map| image.surface_data(0, mip_map).unwrap().to_vec())
    };
    dx.re_create_graph(&graph, &new, &options).unwrap();
    assert_eq!(data(&graph), surfaces(&new));
    dx.blt_to_graph(&old, 0, 0, &graph, &options).unwrap();
    assert_eq!(data(&graph), surfaces(&old));
    // 多いミップマップは使わない。
    dx.re_create_graph(&graph, &dxt1(8, 8, 4, 0xA5), &options)
        .unwrap();
    assert_eq!(data(&graph), surfaces(&new));

    let unsupported = || image_error::<()>(ImageError::UnsupportedFormat);
    let dxt5 = TextureFormat::Compressed(CompressedFormat::Dxt5);
    let dxt5 = TextureImage::new(dxt5, 8, 8, 1, false, vec![0; 64]).unwrap();
    let normal = image_of(ColorData::ARGB8, 8, 8, pattern);
    let reverse = GraphOptions {
        reverse: true,
        ..Default::default()
    };
    assert_eq!(dx.re_create_graph(&graph, &normal, &options), unsupported());
    assert_eq!(dx.re_create_graph(&graph, &dxt5, &options), unsupported());
    assert_eq!(dx.re_create_graph(&graph, &old, &reverse), unsupported());
    // ミップマップが足りない。
    let single = dxt1(8, 8, 1, 0);
    assert_eq!(dx.re_create_graph(&graph, &single, &options), unsupported());
    // 一部の転送。
    assert_eq!(dx.blt_to_graph(&old, 4, 0, &graph, &options), unsupported());
    let small = dxt1(4, 4, 1, 0);
    assert_eq!(
        dx.blt_to_graph(&small, 0, 0, &graph, &options),
        unsupported()
    );
    let large = dxt1(16, 8, 2, 0);
    assert_eq!(
        dx.blt_to_graph(&large, 0, 0, &graph, &options),
        unsupported()
    );
    for rect in [Rect::new(4, 4, 8, 8), Rect::new(0, 0, 4, 4)] {
        let part = dx.derivation_graph(&graph, rect).unwrap();
        assert_eq!(dx.re_create_graph(&part, &small, &options), unsupported());
    }
    // 読み込めても転送できなければ、パスも変えない。
    let dir = TempDir::new();
    let path = dir.0.join("normal.dds");
    dx.save_base_image_to_dds(&path, &normal).unwrap();
    assert_eq!(dx.re_create_graph(&graph, &path, &options), unsupported());
    assert_eq!(dx.graph_file_path(&graph), Ok(None));
    assert_eq!(data(&graph), surfaces(&new));

    // 圧縮していない画像には、展開して転送する。
    let graph = alpha_canvas(&dx, 8, 8);
    dx.re_create_graph(&graph, &old, &options).unwrap();
    let expected = old.convert_normal_format(0, 0).unwrap();
    assert_eq!(
        pixels(&dx, &graph),
        pixels_of(8, 8, |x, y| rgba(
            expected.get_pixel(x as i32, y as i32).unwrap()
        ))
    );
}

// 転送

#[test]
fn 位置を指定して転送する() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let options = default_options();
    let source = image_of(ColorData::ARGB8, 3, 2, pattern2);
    for (left, top) in [
        (0, 0),
        (1, 1),
        (2, 3),
        // それぞれの端から、はみ出す。
        (-1, 1),
        (3, 1),
        (1, -1),
        (1, 3),
        (-2, -1),
        (4, 3),
        // 重ならない。
        (-3, 0),
        (5, 0),
        (0, -2),
        (0, 4),
        (i32::MIN, i32::MIN),
        (i32::MAX, i32::MAX),
    ] {
        let graph = dx
            .create_graph(&image_of(ColorData::ARGB8, 5, 4, pattern), &options)
            .unwrap();
        dx.blt_to_graph(&source, left, top, &graph, &options)
            .unwrap();
        let expected = pixels_of(5, 4, |x, y| {
            let src_x = i64::from(x) - i64::from(left);
            let src_y = i64::from(y) - i64::from(top);
            if (0..3).contains(&src_x) && (0..2).contains(&src_y) {
                pattern2(src_x as u32, src_y as u32)
            } else {
                pattern(x, y)
            }
        });
        assert_eq!(pixels(&dx, &graph), expected, "({left}, {top})");
    }

    // 転送元の方が大きい。
    let graph = alpha_canvas(&dx, 2, 1);
    let source = image_of(ColorData::RGB8, 5, 4, pattern);
    dx.blt_to_graph(&source, -2, -3, &graph, &options).unwrap();
    assert_eq!(pixels(&dx, &graph), [pattern(2, 3), pattern(3, 3)]);
    // 転送元の一部。
    let part = source.derivation(Rect::new(4, 1, 5, 2)).unwrap();
    dx.blt_to_graph(&part, 1, 0, &graph, &options).unwrap();
    assert_eq!(pixels(&dx, &graph), [pattern(2, 3), pattern(4, 1)]);

    // 透明な画素とアルファも、混ぜずに置き換える。
    let masked = AlphaMasked {
        image: base_image(ColorData::RGB8, 2, &[BLACK, KEY]),
        alpha_mask: base_image(ColorData::RGB8, 2, &[[30; 4], [0; 4]]),
    };
    dx.blt_to_graph(&masked, 0, 0, &graph, &options).unwrap();
    assert_eq!(
        pixels(&dx, &graph),
        [[0, 0, 0, 30], [KEY[0], KEY[1], KEY[2], 0]]
    );
    // はみ出していても、アルファマスクの大きさは調べる。
    let wrong = AlphaMasked {
        image: base_image(ColorData::RGB8, 2, &[BLACK, KEY]),
        alpha_mask: base_image(ColorData::RGB8, 1, &[KEY]),
    };
    assert!(is_invalid_argument(
        dx.blt_to_graph(&wrong, 9, 9, &graph, &options),
        "alpha_mask"
    ));
}

#[test]
fn 一部を使う画像への転送は範囲の内側だけを変える() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let options = default_options();
    let atlas = dx
        .create_graph(&image_of(ColorData::ARGB8, 6, 5, pattern), &options)
        .unwrap();
    let part = dx.derivation_graph(&atlas, Rect::new(2, 1, 5, 4)).unwrap();
    let replaced = |left: u32, top: u32, right: u32, bottom: u32| {
        pixels_of(6, 5, move |x, y| {
            if (left..right).contains(&x) && (top..bottom).contains(&y) {
                KEY
            } else {
                pattern(x, y)
            }
        })
    };
    let flat = |width: u32, height: u32| image_of(ColorData::RGB8, width, height, |_, _| KEY);
    // 右下に大きくはみ出しても、範囲の外は変えない。
    dx.blt_to_graph(&flat(9, 9), 1, 2, &part, &options).unwrap();
    assert_eq!(pixels(&dx, &atlas), replaced(3, 3, 5, 4));
    dx.blt_to_graph(&flat(2, 2), -1, -1, &part, &options)
        .unwrap();
    let mut expected = replaced(3, 3, 5, 4);
    expected[6 + 2] = KEY;
    assert_eq!(pixels(&dx, &atlas), expected);
    dx.re_create_graph(&part, &flat(3, 3), &options).unwrap();
    assert_eq!(pixels(&dx, &atlas), replaced(2, 1, 5, 4));

    // 左上から始まる一部だけを、同じ大きさの画像で置き換える。
    let atlas = dx
        .create_graph(
            &image_of(ColorData::ARGB8, 4, 3, pattern),
            &default_options(),
        )
        .unwrap();
    let part = dx.derivation_graph(&atlas, Rect::new(0, 0, 2, 2)).unwrap();
    let new = image_of(ColorData::ARGB8, 2, 2, pattern2);
    dx.re_create_graph(&part, &new, &default_options()).unwrap();
    let expected = pixels_of(4, 3, |x, y| {
        if x < 2 && y < 2 {
            pattern2(x, y)
        } else {
            pattern(x, y)
        }
    });
    assert_eq!(pixels(&dx, &atlas), expected);
}

// 画素の直接の読み書き

#[test]
fn 画素を取り出して書き込む() {
    let _lock = common::lock();
    let dx = init(3, 2);
    let options = default_options();
    let graph = dx
        .create_graph(&image_of(ColorData::ARGB8, 3, 2, pattern), &options)
        .unwrap();
    let mut lock = dx.graph_lock(&graph, false).unwrap();
    assert_eq!((lock.width(), lock.height()), (3, 2));
    assert_eq!(lock.color_data(), ColorData::ARGB8);
    for (x, y) in (0..6).map(|i| (i % 3, i / 3)) {
        let actual = lock.get_pixel(x as i32, y as i32).unwrap();
        assert_eq!(rgba(actual), pattern(x, y));
    }
    // 透過色は適用しない。
    lock.set_pixel(2, 1, color(BLACK)).unwrap();
    lock.set_pixel(0, 1, color([1, 2, 3, 4])).unwrap();
    // 書き込むまでは変わらない。
    assert_eq!(pixels(&dx, &graph), pixels_of(3, 2, pattern));
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &graph, false).unwrap();
    lock.unlock().unwrap();
    let mut expected = pixels_of(3, 2, pattern);
    expected[5] = BLACK;
    expected[3] = [1, 2, 3, 4];
    assert_eq!(pixels(&dx, &graph), expected);
    // 先に呼んだ描画は、書き込む前の内容になる。
    let actual = screen(&dx);
    for (x, y) in (0..6).map(|i| (i % 3, i / 3)) {
        assert_eq!(actual.pixel(x, y)[..3], pattern(x, y)[..3]);
    }

    // 書き込まずに破棄すると、何も変わらない。
    let mut lock = dx.graph_lock(&graph, false).unwrap();
    lock.fill(color(KEY));
    drop(lock);
    assert_eq!(pixels(&dx, &graph), expected);

    // 書き込むだけなら、0から始まる。
    let mut lock = dx.graph_lock(&graph, true).unwrap();
    assert_eq!((lock.width(), lock.height()), (3, 2));
    assert!(lock.data().iter().all(|&byte| byte == 0));
    lock.set_pixel(1, 0, color(KEY)).unwrap();
    // 同じ画像を先に破棄しても、書き込める。
    let copy = graph.clone();
    drop(graph);
    lock.unlock().unwrap();
    let mut expected = [[0; 4]; 6];
    expected[1] = KEY;
    assert_eq!(pixels(&dx, &copy), expected);
}

#[test]
fn 取り出したイメージを違うものに置き換えると書き込めない() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let graph = dx
        .create_graph(
            &image_of(ColorData::ARGB8, 3, 2, pattern),
            &default_options(),
        )
        .unwrap();
    for image in [
        image_of(ColorData::ARGB8, 2, 3, pattern2),
        image_of(ColorData::ARGB8, 3, 1, pattern2),
        image_of(ColorData::ARGB8, 3, 3, pattern2),
        image_of(ColorData::XRGB8, 3, 2, pattern2),
        image_of(channels(4, ChannelType::U8), 3, 2, pattern2),
    ] {
        let mut lock = dx.graph_lock(&graph, true).unwrap();
        *lock = image;
        assert!(is_invalid_argument(lock.unlock(), "image"));
    }
    assert_eq!(pixels(&dx, &graph), pixels_of(3, 2, pattern));
    // 同じ大きさと形式なら、1行のバイト数が違ってもよい。
    let mut data = vec![0; 16 * 2 + 5];
    for (i, pixel) in pixels_of(3, 2, pattern2).into_iter().enumerate() {
        let [r, g, b, a] = pixel;
        data[i / 3 * 16 + i % 3 * 4..][..4].copy_from_slice(&[b, g, r, a]);
    }
    let mut lock = dx.graph_lock(&graph, true).unwrap();
    *lock = BaseImage::from_raw(3, 2, ColorData::ARGB8, 16, data).unwrap();
    lock.unlock().unwrap();
    assert_eq!(pixels(&dx, &graph), pixels_of(3, 2, pattern2));
}

#[test]
fn 一部を使う画像では範囲の画素だけを読み書きする() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let atlas = dx
        .create_graph(
            &image_of(ColorData::ARGB8, 6, 5, pattern),
            &default_options(),
        )
        .unwrap();
    let part = dx.derivation_graph(&atlas, Rect::new(2, 1, 5, 3)).unwrap();
    let mut lock = dx.graph_lock(&part, false).unwrap();
    assert_eq!((lock.width(), lock.height()), (3, 2));
    for (x, y) in (0..6).map(|i| (i % 3, i / 3)) {
        let actual = lock.get_pixel(x as i32, y as i32).unwrap();
        assert_eq!(rgba(actual), pattern(x + 2, y + 1));
    }
    lock.fill(color(KEY));
    lock.unlock().unwrap();
    let expected = pixels_of(6, 5, |x, y| {
        if (2..5).contains(&x) && (1..3).contains(&y) {
            KEY
        } else {
            pattern(x, y)
        }
    });
    assert_eq!(pixels(&dx, &atlas), expected);
}

#[test]
fn いろいろな形式の画素を読み書きする() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let options = default_options();
    // 行の幅が4の倍数にならない、1成分の画像。
    let source = [5, 6, 7, 8, 9, 10].map(|value| [value; 4]);
    let image = base_image(channels(1, ChannelType::U8), 3, &source);
    let graph = dx.create_graph(&image, &options).unwrap();
    let mut lock = dx.graph_lock(&graph, false).unwrap();
    assert_eq!(lock.rows().collect::<Vec<_>>(), [[5, 6, 7], [8, 9, 10]]);
    lock.rows_mut().nth(1).unwrap()[1] = 60;
    lock.unlock().unwrap();
    let actual = read_back_graph_surface(&dx, &graph, 0, 0).unwrap();
    assert_eq!(actual.rows().collect::<Vec<_>>(), [[5, 6, 7], [8, 60, 10]]);

    // ミップマップは作り直す。
    let graph = dx.create_graph(&mip_mapped([1, 2, 3]), &options).unwrap();
    let mut lock = dx.graph_lock(&graph, false).unwrap();
    assert_eq!((lock.width(), lock.height()), (4, 2));
    lock.fill(color(OTHER));
    lock.unlock().unwrap();
    for mip_map in 0..3 {
        let actual = read_back_graph(&dx, &graph, mip_map).unwrap().pixels;
        assert_eq!(actual, vec![OTHER; actual.len()]);
    }

    // キューブマップでは、最初の面だけ。
    let cube = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let graph = dx.create_graph(&cube_map(10, 1), &cube).unwrap();
    let mut lock = dx.graph_lock(&graph, false).unwrap();
    assert_eq!(rgba(lock.get_pixel(1, 1).unwrap()), [10, 20, 30, 255]);
    lock.fill(color(OTHER));
    lock.unlock().unwrap();
    assert_eq!(surface_pixels(&dx, &graph, 0, 0), [OTHER; 4]);
    for face in 1..6 {
        let expected = [[10 + face as u8, 20, 30, 255]; 4];
        assert_eq!(surface_pixels(&dx, &graph, face, 0), expected);
    }

    let graph = dx.create_graph(&dxt1(4, 4, 1, 0), &options).unwrap();
    for write_only in [false, true] {
        assert_eq!(
            dx.graph_lock(&graph, write_only).map(|_| ()),
            image_error(ImageError::UnsupportedFormat)
        );
    }
}

#[test]
fn 作成元のファイルは読み終わると閉じる() {
    let _lock = common::lock();
    let dx = init(320, 240);
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    dx.save_base_image_to_dds(&path, &image_of(ColorData::RGB8, 2, 2, pattern))
        .unwrap();
    let graph = dx.create_graph(&path, &default_options()).unwrap();
    // 画像が残っていても、ファイルを書き換えられる。
    assert!(File::create(&path).is_ok());
    drop(graph);
}
