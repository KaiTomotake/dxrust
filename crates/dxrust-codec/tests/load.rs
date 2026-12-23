//! 形式の判定、読み込みの設定、利用者が定義する読み込み関数の試験。

mod common;

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

use common::{argb_pixels, dwords, load};
use dxrust_codec::image::{
    GraphImage,
    ImageFileError,
    LoadImageOptions,
    UserGraphLoadFunction,
    create_graph_image,
    create_graph_image_with,
    image_size,
    image_size_with,
};
use dxrust_core::{
    BaseImage,
    ColorData,
    ColorU8,
    CompressedFormat,
    FileIoError,
    ImageError,
    TextureImage,
};

type Function = Arc<dyn UserGraphLoadFunction>;

fn argb_file(width: u32, pixels: &[u32]) -> Vec<u8> {
    let mut data = b"BGRA".to_vec();
    data.extend(dwords(&[0x0808_0808, width, pixels.len() as u32 / width]));
    data.extend(dwords(pixels));
    data
}

/// 24ビットのDDSファイル。
fn rgb_file(pixels: &[[u8; 3]]) -> Vec<u8> {
    let image = BaseImage::from_raw(
        pixels.len() as u32,
        1,
        ColorData::RGB8,
        pixels.len() * 3,
        pixels.concat(),
    );
    dxrust_codec::image::dds::encode(&image.unwrap()).unwrap()
}

/// パレットの色が左から3、2、1と6、5、4になる、8ビットのBMPファイル。
fn palette_file() -> Vec<u8> {
    let mut image = BaseImage::from_raw(2, 1, ColorData::PAL8, 2, vec![7, 9]).unwrap();
    image.set_palette(7, ColorU8::new(3, 2, 1, 255)).unwrap();
    image.set_palette(9, ColorU8::new(6, 5, 4, 255)).unwrap();
    dxrust_codec::image::bmp::encode(&image).unwrap()
}

fn dxt1_file(blocks: &[[u8; 8]]) -> Vec<u8> {
    let format = CompressedFormat::Dxt1.into();
    let width = blocks.len() as u32 * 4;
    let image = TextureImage::new(format, width, 4, 1, false, blocks.concat()).unwrap();
    dxrust_codec::image::dds::encode_texture(&image).unwrap()
}

fn load_with(data: &[u8], options: LoadImageOptions) -> GraphImage {
    create_graph_image(data, &options, &[]).unwrap()
}

#[track_caller]
fn base(image: GraphImage) -> BaseImage {
    match image {
        GraphImage::BaseImage(image) => image,
        GraphImage::TextureImage(_) => panic!("BaseImageではありません"),
    }
}

#[test]
fn 対応しない内容を判定する() {
    for data in [
        &b""[..],
        b"B",
        b"DDS",
        b"DDS1",
        b"BGR",
        b"dbim",
        b"\x89PNG\r\n\x1a",
        b"\xff",
        b"II\x2a",
        b"II\0\x2a",
        b"MM\x2b\0",
        &[0xff; 64],
        &[0; 64],
    ] {
        let error = load(data).unwrap_err();
        assert!(matches!(error, ImageFileError::UnknownFormat), "{error:?}");
        let error = image_size(data, &[]).unwrap_err();
        assert!(matches!(error, ImageFileError::UnknownFormat), "{error:?}");
    }
}

#[test]
fn 大きさは画素がなくても調べられる() {
    let data = argb_file(3, &[0; 6]);
    assert_eq!(image_size(&data[..16], &[]).unwrap(), (3, 2));
    let error = image_size(&data[..15], &[]).unwrap_err();
    assert!(matches!(error, ImageFileError::Truncated { .. }));
}

#[test]
fn 左右を反転する() {
    let options = LoadImageOptions {
        reverse: true,
        ..Default::default()
    };
    let image = base(load_with(&argb_file(3, &[1, 2, 3, 4, 5, 6]), options));
    assert_eq!(argb_pixels(&image), [3, 2, 1, 6, 5, 4]);

    // 圧縮形式は展開してから反転する。
    let red = [0x00, 0xf8, 0x00, 0xf8, 0, 0, 0, 0];
    let blue = [0x1f, 0x00, 0x1f, 0x00, 0, 0, 0, 0];
    let file = dxt1_file(&[red, blue]);
    let image = base(load_with(&file, options));
    assert_eq!(image.color_data(), ColorData::ARGB8);
    let expected = [[0xff00_00ff; 4], [0xffff_0000; 4]].concat().repeat(4);
    assert_eq!(argb_pixels(&image), expected);
    // 変換が必要なければ、圧縮形式を保つ。
    let image = load_with(&file, LoadImageOptions::default());
    assert!(matches!(&image, GraphImage::TextureImage(_)));
    assert_eq!((image.width(), image.height()), (8, 4));
    let image = image.into_base_image().unwrap();
    assert_eq!(image.get_pixel(0, 0).unwrap().to_argb(), 0xffff_0000);
}

#[test]
fn アルファを掛ける() {
    let options = LoadImageOptions {
        premul_alpha: true,
        // アルファを持つ画像では使わない。
        trans_color: Some(ColorU8::new(200, 100, 50, 255)),
        ..Default::default()
    };
    // 200 * 128 / 255 = 100、100 * 128 / 255 = 50、50 * 128 / 255 = 25。
    let file = argb_file(3, &[0x80c8_6432, 0xffc8_6432, 0x00c8_6432]);
    let image = base(load_with(&file, options));
    assert_eq!(image.color_data(), ColorData::ARGB8);
    assert_eq!(argb_pixels(&image), [0x8064_3219, 0xffc8_6432, 0]);

    // 番号3が透明な青のDXT1。
    let block = [0x1f, 0x00, 0x1f, 0x00, 0xff, 0, 0, 0];
    let image = base(load_with(&dxt1_file(&[block]), options));
    let expected = [vec![0; 4], vec![0xff00_00ff; 12]].concat();
    assert_eq!(argb_pixels(&image), expected);

    // 反転と組み合わせる。
    let options = LoadImageOptions {
        reverse: true,
        ..options
    };
    let image = base(load_with(&file, options));
    assert_eq!(argb_pixels(&image), [0, 0xffc8_6432, 0x8064_3219]);
}

#[test]
fn 透明にする色を指定する() {
    let file = rgb_file(&[[1, 2, 3], [1, 2, 4], [0, 0, 0]]);
    let mut options = LoadImageOptions {
        premul_alpha: true,
        // 比べるのは赤、緑、青だけ。
        trans_color: Some(ColorU8::new(3, 2, 1, 7)),
        ..Default::default()
    };
    let image = base(load_with(&file, options));
    assert_eq!(image.color_data(), ColorData::ARGB8);
    assert_eq!(argb_pixels(&image), [0, 0xff04_0201, 0xff00_0000]);

    // パレットの色も比べる。
    let image = base(load_with(&palette_file(), options));
    assert_eq!(argb_pixels(&image), [0, 0xff06_0504]);

    // どちらかの設定がなければ、アルファのない画像は変えない。
    options.premul_alpha = false;
    let expected = [0xff03_0201, 0xff04_0201, 0xff00_0000];
    let image = base(load_with(&file, options));
    assert_eq!(image.color_data(), ColorData::RGB8);
    assert_eq!(argb_pixels(&image), expected);
    options.premul_alpha = true;
    options.trans_color = None;
    let image = base(load_with(&file, options));
    assert_eq!(image.color_data(), ColorData::RGB8);
    assert_eq!(argb_pixels(&image), expected);
}

#[test]
fn アルファのないテクスチャの透明にする色() {
    // 2×2と1×1の、アルファのない画像。
    let data = dwords(&[1, 2, 1, 3, 9]);
    let image = TextureImage::new(ColorData::XRGB8.into(), 2, 2, 2, false, data).unwrap();
    let file = dxrust_codec::image::dds::encode_texture(&image).unwrap();
    let options = LoadImageOptions {
        premul_alpha: true,
        trans_color: Some(ColorU8::new(0, 0, 1, 0)),
        ..Default::default()
    };
    let image = base(load_with(&file, options));
    assert_eq!(argb_pixels(&image), [0, 0xff00_0002, 0, 0xff00_0003]);
    // 変える必要がなければ、ミップマップを保つ。
    let options = LoadImageOptions {
        premul_alpha: true,
        ..Default::default()
    };
    assert!(matches!(
        load_with(&file, options),
        GraphImage::TextureImage(_)
    ));
}

/// `LoadARGB8ColorSoftImage`と`LoadXRGB8ColorSoftImage`に当たる読み込み。
#[test]
fn 画素の形式を指定する() {
    let options = |color_data| LoadImageOptions {
        color_data: Some(color_data),
        ..Default::default()
    };
    let rgb = rgb_file(&[[1, 2, 3], [4, 5, 6]]);
    let argb = argb_file(2, &[0x8011_2233, 0x0044_5566]);
    let palette = palette_file();
    let opaque = [0xff03_0201, 0xff06_0504];
    for (file, color_data, expected) in [
        (&rgb, ColorData::ARGB8, opaque),
        (&rgb, ColorData::XRGB8, opaque),
        (&rgb, ColorData::RGB8, opaque),
        (&palette, ColorData::ARGB8, opaque),
        (&palette, ColorData::XRGB8, opaque),
        (&palette, ColorData::PAL8, opaque),
        (&argb, ColorData::ARGB8, [0x8011_2233, 0x0044_5566]),
        (&argb, ColorData::XRGB8, [0xff11_2233, 0xff44_5566]),
        // 0x8は0x88、0x1は0x11、0x4は0x44に広がる。
        (&argb, ColorData::ARGB4, [0x8811_2233, 0x0044_5566]),
    ] {
        let image = base(load_with(file, options(color_data)));
        assert_eq!(image.color_data(), color_data);
        assert_eq!(argb_pixels(&image), expected, "{color_data:?}");
    }

    // 番号3が透明なDXT1を展開する。原典と同じく、透明な画素にも、2つの色の中間の青が残る。
    let block = [0x1f, 0x00, 0x1f, 0x00, 0xff, 0, 0, 0];
    let file = dxt1_file(&[block]);
    let image = base(load_with(&file, options(ColorData::ARGB8)));
    let expected = [vec![0x0000_00ff; 4], vec![0xff00_00ff; 12]].concat();
    assert_eq!(argb_pixels(&image), expected);
    let image = base(load_with(&file, options(ColorData::XRGB8)));
    assert_eq!(image.color_data(), ColorData::XRGB8);
    assert_eq!(argb_pixels(&image), [0xff00_00ff; 16]);

    // ミップマップがあれば、同じ形式でも最も大きい画像だけを取り出す。
    let data = dwords(&[1, 2, 3, 4, 9]);
    let image = TextureImage::new(ColorData::XRGB8.into(), 2, 2, 2, false, data).unwrap();
    let file = dxrust_codec::image::dds::encode_texture(&image).unwrap();
    let image = base(load_with(&file, options(ColorData::XRGB8)));
    let expected = [0xff00_0001, 0xff00_0002, 0xff00_0003, 0xff00_0004];
    assert_eq!(argb_pixels(&image), expected);
}

#[test]
fn 画素の形式はほかの設定の後に変える() {
    let options = LoadImageOptions {
        reverse: true,
        premul_alpha: true,
        trans_color: Some(ColorU8::new(3, 2, 1, 255)),
        color_data: Some(ColorData::XRGB8),
    };
    // 200 * 128 / 255 = 100、100 * 128 / 255 = 50、50 * 128 / 255 = 25。
    // 先に形式を変えると、アルファが失われて色が変わらない。
    let file = argb_file(2, &[0x80c8_6432, 0xff01_0203]);
    let image = base(load_with(&file, options));
    assert_eq!(image.color_data(), ColorData::XRGB8);
    assert_eq!(argb_pixels(&image), [0xff01_0203, 0xff64_3219]);

    // 先にARGB8に変えると、アルファを持つ画像とみなされ、透過色が使われない。
    let options = LoadImageOptions {
        color_data: Some(ColorData::ARGB8),
        ..options
    };
    let image = base(load_with(&rgb_file(&[[1, 2, 3], [4, 5, 6]]), options));
    assert_eq!(argb_pixels(&image), [0xff06_0504, 0]);
}

#[test]
fn 変換できない形式はエラーになる() {
    let image = TextureImage::new(
        CompressedFormat::Bc7Unorm.into(),
        4,
        4,
        1,
        false,
        vec![0; 16],
    );
    let file = dxrust_codec::image::dds::encode_texture(&image.unwrap()).unwrap();
    for (reverse, premul_alpha, color_data) in [
        (true, false, None),
        (false, true, None),
        (false, false, Some(ColorData::ARGB8)),
    ] {
        let options = LoadImageOptions {
            reverse,
            premul_alpha,
            color_data,
            ..Default::default()
        };
        let error = create_graph_image(&file, &options, &[]).unwrap_err();
        assert!(matches!(
            error,
            ImageFileError::Image(ImageError::UnsupportedFormat)
        ));
    }
    let error = load(&file).unwrap().into_base_image().unwrap_err();
    assert_eq!(error, ImageError::UnsupportedFormat);
}

fn one_pixel(color: u32) -> GraphImage {
    BaseImage::from_raw(1, 1, ColorData::ARGB8, 4, color.to_le_bytes().to_vec())
        .unwrap()
        .into()
}

#[test]
fn 利用者の関数を登録した順に使う() {
    let calls = Arc::new(AtomicU32::new(0));
    let first: Function = {
        let calls = Arc::clone(&calls);
        Arc::new(move |data: &[u8]| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(data.starts_with(b"1").then(|| one_pixel(1)))
        })
    };
    let second: Function = Arc::new(|data: &[u8]| match data {
        // 組み込みの形式より先に使われる。
        [b'1' | b'2' | b'B', ..] => Ok(Some(one_pixel(0x80ff_0000))),
        _ => Ok(None),
    });
    let functions = [first, second];
    let load = |data: &[u8]| {
        let image = create_graph_image(data, &LoadImageOptions::default(), &functions)?;
        assert_eq!(image_size(data, &functions).unwrap().0, image.width());
        Ok::<_, ImageFileError>(argb_pixels(&base(image)))
    };
    assert_eq!(load(b"1").unwrap(), [1]);
    assert_eq!(load(b"2").unwrap(), [0x80ff_0000]);
    assert_eq!(load(&argb_file(1, &[7])).unwrap(), [0x80ff_0000]);
    assert!(matches!(load(b"3"), Err(ImageFileError::UnknownFormat)));
    assert_eq!(calls.load(Ordering::Relaxed), 7);
    // どの関数も読まなければ、組み込みの形式で読む。
    let image = create_graph_image(
        &argb_file(1, &[7]),
        &LoadImageOptions::default(),
        &functions[..1],
    );
    assert_eq!(argb_pixels(&base(image.unwrap())), [7]);

    // 設定は、利用者の関数の結果にも適用する。
    let options = LoadImageOptions {
        premul_alpha: true,
        ..Default::default()
    };
    let image = create_graph_image(b"2", &options, &functions).unwrap();
    assert_eq!(argb_pixels(&base(image)), [0x8080_0000]);
}

#[test]
fn 利用者の関数のエラーで止まる() {
    let functions: [Function; 2] = [
        Arc::new(|_: &[u8]| {
            Err(ImageFileError::UserGraphLoadFunction {
                message: "壊れています".into(),
            })
        }),
        Arc::new(|_: &[u8]| Ok(Some(one_pixel(0)))),
    ];
    let data = argb_file(1, &[7]);
    for error in [
        create_graph_image(&data, &LoadImageOptions::default(), &functions).unwrap_err(),
        image_size(&data, &functions).unwrap_err(),
    ] {
        assert!(matches!(
            &error,
            ImageFileError::UserGraphLoadFunction { message } if message == "壊れています"
        ));
        assert!(error.to_string().contains("壊れています"));
    }
}

#[test]
fn 保存のエラーを作る() {
    let source = io::Error::from(io::ErrorKind::PermissionDenied);
    let error = ImageFileError::save("絵.bmp", source);
    assert!(error.to_string().contains("絵.bmp"));
    let ImageFileError::Save { source, .. } = error else {
        panic!("Saveではありません");
    };
    let _: &FileIoError = &source;
    assert_eq!(source.kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn キューブマップからは最初の面を取り出す() {
    let block = |low: u8, high: u8| [low, high, low, high, 0, 0, 0, 0];
    let mut faces = [block(0x1f, 0); 6];
    faces[0] = block(0, 0xf8);
    let format = CompressedFormat::Dxt1.into();
    let texture = TextureImage::new(format, 4, 4, 1, true, faces.concat()).unwrap();
    let image = GraphImage::from(texture).into_base_image().unwrap();
    assert_eq!(argb_pixels(&image), [0xffff_0000; 16]);
}

#[test]
fn 圧縮していないミップマップにもアルファを掛ける() {
    // 2×1と1×1。
    let data = dwords(&[0x80c8_6432, 0xff01_0203, 0]);
    let texture = TextureImage::new(ColorData::ARGB8.into(), 2, 1, 2, false, data).unwrap();
    let file = dxrust_codec::image::dds::encode_texture(&texture).unwrap();
    let options = LoadImageOptions {
        premul_alpha: true,
        ..Default::default()
    };
    // 200、100、50に、128 / 255を掛ける。
    let expected = [0x8064_3219, 0xff01_0203];
    assert_eq!(argb_pixels(&base(load_with(&file, options))), expected);
}

#[test]
fn 登録した関数で大きさを調べる() {
    let function: Function =
        Arc::new(|_: &[u8]| Ok(Some(BaseImage::new(3, 2, ColorData::ARGB8)?.into())));
    assert_eq!(image_size(b"", &[function]).unwrap(), (3, 2));
}

#[test]
fn エラーに形式と原因を入れる() {
    // どれも、先頭の内容だけで形式が決まる。
    let tga = [0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 24, 0];
    for (data, format) in [
        (&b"BM"[..], "BMP"),
        (b"DDS ", "DDS"),
        (b"\xff\xd8", "JPEG"),
        (b"\x89PNG\r\n\x1a\n", "PNG"),
        (b"II\x2a\0", "TIFF"),
        (b"MM\0\x2a", "TIFF"),
        (b"II\x2b\0", "TIFF"),
        (b"MM\0\x2b", "TIFF"),
        (b"BGRA", "ARGB画像"),
        (b"DBIM", "基本イメージ"),
        (&tga, "TGA"),
    ] {
        let error = load(data).unwrap_err();
        assert_eq!(error, ImageFileError::Truncated { format });
        assert_eq!(
            error.to_string(),
            format!("{format}のデータが途中で終わっています")
        );
    }
    let (width, height) = (3, 0);
    let mut argb = argb_file(1, &[0]);
    argb[8..16].copy_from_slice(&dwords(&[width, height]));
    let error = ImageFileError::Image(ImageError::InvalidSize { width, height });
    assert_eq!(load(&argb).unwrap_err(), error);
    let error = ImageFileError::InvalidData {
        format: "BMP",
        reason: "マスク",
    };
    assert_eq!(error.to_string(), "BMPのデータが不正です: マスク");
    let error = ImageFileError::Unsupported {
        format: "DDS",
        reason: "配列",
    };
    assert_eq!(error.to_string(), "対応していないDDSです: 配列");
}

/// 組み込みの形式だと分かるが、読めない内容と、その原因。
fn broken_files() -> [(Vec<u8>, ImageFileError); 3] {
    let mut large = argb_file(1, &[0]);
    large[8..16].fill(0xff);
    let (width, height) = (u32::MAX, u32::MAX);
    // マーカーの長さが2未満のJPEG。
    let invalid = vec![0xff, 0xd8, 0xff, 0xe0, 0, 0, 0, 0];
    let invalid_error = load(&invalid).unwrap_err();
    assert!(matches!(invalid_error, ImageFileError::InvalidData { .. }));
    [
        (
            b"DDS ".to_vec(),
            ImageFileError::Truncated { format: "DDS" },
        ),
        (large, ImageError::InvalidSize { width, height }.into()),
        (invalid, invalid_error),
    ]
}

/// 予備の読み込み方法が返すエラー。
#[derive(Debug, PartialEq)]
enum FallbackError {
    Codec(ImageFileError),
    Fallback(ImageFileError),
}

impl From<ImageFileError> for FallbackError {
    fn from(error: ImageFileError) -> Self {
        Self::Codec(error)
    }
}

#[test]
fn 対応しない内容だけを予備の方法で読む() {
    let options = LoadImageOptions {
        premul_alpha: true,
        ..Default::default()
    };
    let load = |data: &[u8]| {
        let fallback = |rest: &[u8], error| {
            assert_eq!(rest, data);
            assert_eq!(error, ImageFileError::UnknownFormat);
            Ok::<_, FallbackError>(one_pixel(0x80ff_0000))
        };
        let image = create_graph_image_with(data, &options, &[], fallback)?;
        Ok::<_, FallbackError>(argb_pixels(&base(image)))
    };
    // 予備の方法の結果にも、設定を適用する。
    assert_eq!(load(b"GIF89a"), Ok(vec![0x8080_0000]));
    assert_eq!(load(&argb_file(1, &[0xff00_0007])), Ok(vec![0xff00_0007]));
    // 壊れた内容には、予備の方法を使わない。
    for (file, error) in broken_files() {
        assert_eq!(load(&file), Err(FallbackError::Codec(error)));
    }

    // 連長圧縮でもビットの並びでもない、`biCompression`が4(JPEG)のBMP。
    let mut bmp = dwords(&[0, 0, 0, 54, 40, 1, 1, 0x0018_0001, 4, 0, 0, 0, 0, 0, 0]);
    bmp.splice(..4, *b"BM");
    let error = create_graph_image(&bmp, &options, &[]).unwrap_err();
    assert!(
        matches!(error, ImageFileError::Unsupported { .. }),
        "{error:?}"
    );
    let result = create_graph_image_with(&bmp, &options, &[], |_, error| {
        Err(FallbackError::Fallback(error))
    });
    assert_eq!(result.unwrap_err(), FallbackError::Fallback(error));
}

#[test]
fn 対応しない内容だけを予備の方法で調べる() {
    let size = |data: &[u8]| {
        image_size_with(data, &[], |rest, error| {
            assert_eq!(rest, data);
            assert_eq!(error, ImageFileError::UnknownFormat);
            Ok::<_, FallbackError>((5, 6))
        })
    };
    assert_eq!(size(b"GIF89a"), Ok((5, 6)));
    assert_eq!(size(&argb_file(3, &[0; 6])), Ok((3, 2)));
    // 壊れた内容には、予備の方法を使わない。
    for (file, error) in broken_files() {
        assert_eq!(size(&file), Err(FallbackError::Codec(error)));
    }
}
