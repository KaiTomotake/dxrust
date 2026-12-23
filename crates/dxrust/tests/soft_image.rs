//! ソフトウェア画像の試験です。画素の操作の細かい試験は`dxrust-core`、ファイルの形式の試験は`dxrust-codec`にあります。
#![cfg(windows)]

mod common;

use std::fs;

use common::TempDir;
use dxrust::{
    ColorData,
    ColorU8,
    CoreError,
    Dx,
    Error,
    FileError,
    ImageError,
    ImageFileError,
    JpegSampling,
    LoadImageOptions,
    Rect,
    SoftImage,
    get_color,
};

fn dx() -> Dx {
    common::builder()
        .not_win(true)
        .not_draw(true)
        .init()
        .unwrap()
}

fn options(color_data: ColorData) -> LoadImageOptions {
    LoadImageOptions {
        color_data: Some(color_data),
        ..Default::default()
    }
}

fn argb_pixels(image: &SoftImage) -> Vec<u32> {
    let rect = image.rect();
    (0..rect.bottom)
        .flat_map(|y| (0..rect.right).map(move |x| (x, y)))
        .map(|(x, y)| image.get_pixel(x, y).unwrap().to_argb())
        .collect()
}

/// 試験で描く色。
const COLOR: ColorU8 = ColorU8::new(0x12, 0xb4, 0x5e, 0x80);

struct FormatCase {
    color_data: ColorData,
    /// `COLOR`を書いた画素のバイト列。
    bytes: Vec<u8>,
    /// `bytes`から読んだ色。
    color: u32,
}

/// `Make…SoftImage`で作れる全ての形式。期待値は、原典の`SetPixelBaseImage`と`GetPixelBaseImage`の式から求めた。
fn format_cases() -> Vec<FormatCase> {
    let case = |color_data, bytes: &[u8], color| FormatCase {
        color_data,
        bytes: bytes.to_vec(),
        color,
    };
    let f32_bytes =
        [0x12, 0xb4, 0x5e, 0x80_u8].map(|value| (f32::from(value) / 255.0).to_le_bytes());
    vec![
        // 赤は0か36、緑は182、青は85が最も近い。赤は距離が同じなので、小さい番号を選ぶ。
        // 番号は0 + (5 << 3) + (1 << 6) = 0x68。
        case(ColorData::PAL8, &[0x68], 0xff00_b655),
        case(ColorData::PAL8_ALPHA, &[0x68], 0xff00_b655),
        case(ColorData::ARGBF32, &f32_bytes.concat(), 0x8012_b45e),
        // 仮数を10ビットに切り捨てるため、読んだ値は1小さくなる。
        // 18 / 255 = 1.1294 / 16、0.1294 * 1024 = 132.5
        // 180 / 255 = 1.4118 / 2、0.4118 * 1024 = 421.6
        // 94 / 255 = 1.4745 / 4、0.4745 * 1024 = 485.9
        // 128 / 255 = 1.0039 / 2、0.0039 * 1024 = 4.02
        case(
            ColorData::ARGBF16,
            &[0x84, 0x2c, 0xa5, 0x39, 0xe5, 0x35, 0x04, 0x38],
            0x7f11_b35d,
        ),
        case(ColorData::XRGB8, &[0x5e, 0xb4, 0x12, 0xff], 0xff12_b45e),
        case(ColorData::ARGB8, &[0x5e, 0xb4, 0x12, 0x80], 0x8012_b45e),
        case(ColorData::RGBA8, &[0x80, 0x5e, 0xb4, 0x12], 0x8012_b45e),
        case(ColorData::ABGR8, &[0x12, 0xb4, 0x5e, 0x80], 0x8012_b45e),
        case(ColorData::BGRA8, &[0x80, 0x12, 0xb4, 0x5e], 0x8012_b45e),
        case(ColorData::RGB8, &[0x5e, 0xb4, 0x12], 0xff12_b45e),
        // 4ビットの値を17倍する。
        case(ColorData::ARGB4, &[0xb5, 0x81], 0x8811_bb55),
        // 5ビットの2、22、11は、255 / 31倍して16、180、90になる。
        case(ColorData::A1R5G5B5, &[0xcb, 0x8a], 0xff10_b45a),
        case(ColorData::X1R5G5B5, &[0xcb, 0x8a], 0xff10_b45a),
        case(ColorData::R5G5B5A1, &[0x97, 0x15], 0xff10_b45a),
        // 6ビットの45は、255 / 63倍して182になる。
        case(ColorData::R5G6B5, &[0xab, 0x15], 0xff10_b65a),
    ]
}

/// 上の行の中央に`COLOR`の点があり、ほかが0の、3×2の画像。
fn dotted(color_data: ColorData) -> SoftImage {
    let mut image = SoftImage::new(3, 2, color_data).unwrap();
    image.set_pixel(1, 0, COLOR).unwrap();
    image
}

#[test]
fn 全ての形式で作って画素を操作する() {
    for case in format_cases() {
        let FormatCase {
            color_data,
            bytes,
            color,
        } = case;
        let mut image = dotted(color_data);
        assert_eq!(image.color_data(), color_data);
        assert_eq!((image.width(), image.height()), (3, 2));
        let pixel = bytes.len();
        // 1行は4の倍数のバイト数にする。
        assert_eq!(image.pitch(), (3 * pixel).next_multiple_of(4));
        let mut expected = vec![0; image.pitch() * 2];
        expected[pixel..pixel * 2].copy_from_slice(&bytes);
        assert_eq!(image.data(), expected, "{color_data:?}");
        assert_eq!(image.get_pixel(1, 0).unwrap().to_argb(), color);

        // 同じ形式へ転送する。
        let mut copy = SoftImage::new(2, 2, color_data).unwrap();
        image.blt_rect(Rect::new(1, 0, 3, 1), &mut copy, 0, 1);
        let (first, second) = copy.data().split_at(copy.pitch());
        assert!(first.iter().all(|&byte| byte == 0));
        assert_eq!(second[..pixel], bytes);

        // ARGB8へ変換する。
        let mut converted = SoftImage::new(1, 1, ColorData::ARGB8).unwrap();
        image.blt_rect(Rect::new(1, 0, 2, 1), &mut converted, 0, 0);
        assert_eq!(argb_pixels(&converted), [color], "{color_data:?}");

        // 透明なARGB8に重ねると、色もアルファも転送元と同じになる。
        // 不透明度は(256 - 0) * a / 256 = a、色の割合はa * 256 / a = 256 / 256。
        converted.clear_rect(converted.rect());
        image
            .blt_with_alpha_blend(Rect::new(1, 0, 2, 1), &mut converted, 0, 0, 255)
            .unwrap();
        assert_eq!(argb_pixels(&converted), [color], "{color_data:?}");

        // 描画と反転。
        image.clear_rect(image.rect());
        image.draw_line(0, 0, 1, 0, COLOR);
        image.reverse();
        let mut expected = vec![0; image.pitch() * 2];
        let last = image.pitch() + pixel * 2;
        expected[last..last + pixel].copy_from_slice(&bytes);
        assert_eq!(image.data(), expected, "{color_data:?}");
        image.fill(COLOR);
        for row in image.rows() {
            assert_eq!(row, bytes.repeat(3), "{color_data:?}");
        }
    }
}

#[test]
fn 全ての形式を保存する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let path = dir.0.join("絵");
    let read = || dx.create_base_image_to_file(&path, &LoadImageOptions::default());
    for case in format_cases() {
        let color_data = case.color_data;
        let [blue, green, red, alpha] = case.color.to_le_bytes();
        let has_palette = matches!(color_data, ColorData::Palette8 { .. });
        let image = dotted(color_data);

        // BMPは下の行から並び、アルファを持たない。1行は4の倍数のバイト数になる。
        dx.save_base_image_to_bmp(&path, &image).unwrap();
        let file = fs::read(&path).unwrap();
        let rows: &[u8] = if has_palette {
            &[0, 0, 0, 0, 0, 0x68, 0, 0]
        } else {
            &[
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
                0, 0, 0, blue, green, red, 0, 0, 0, 0, 0, 0,
            ]
        };
        assert!(file.ends_with(rows), "{color_data:?}");
        let header = if has_palette { 54 + 256 * 4 } else { 54 };
        assert_eq!(file.len(), header + rows.len());
        assert_eq!(
            read().unwrap().get_pixel(1, 0),
            Ok(get_color(red, green, blue))
        );

        // DDSは、パレットを除き、画素のバイト列を余白なしで書く。ヘッダーは128バイト。
        dx.save_base_image_to_dds(&path, &image).unwrap();
        let file = fs::read(&path).unwrap();
        if has_palette {
            assert_eq!(file[132..136], [blue, green, red, 0xff]);
        } else {
            let mut expected = vec![0; case.bytes.len() * 6];
            expected[case.bytes.len()..][..case.bytes.len()].copy_from_slice(&case.bytes);
            assert_eq!(file[128..], expected, "{color_data:?}");
        }

        // PNGは、アルファを持つ形式だけ、アルファも書く。
        dx.save_base_image_to_png(&path, &image, 9).unwrap();
        let loaded = read().unwrap();
        assert_eq!(loaded.color_data().has_alpha(), color_data.has_alpha());
        assert_eq!((loaded.width(), loaded.height()), (3, 2));
        let color = ColorU8::new(red, green, blue, alpha);
        assert_eq!(loaded.get_pixel(1, 0), Ok(color), "{color_data:?}");

        // JPEGは、輝度と色差の丸めの誤差が1.9以下になるように、平らな色で調べる。
        let mut flat = SoftImage::new(16, 16, color_data).unwrap();
        flat.fill(COLOR);
        dx.save_base_image_to_jpeg(&path, &flat, 100, JpegSampling::Sample1x1)
            .unwrap();
        let loaded = read().unwrap();
        assert_eq!((loaded.width(), loaded.height()), (16, 16));
        for pixel in argb_pixels(&loaded) {
            for (actual, expected) in pixel.to_le_bytes().into_iter().zip([blue, green, red]) {
                assert!(
                    actual.abs_diff(expected) <= 2,
                    "{color_data:?}: {pixel:08x}"
                );
            }
        }
    }
}

#[test]
fn 画素の形式を指定して読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    // 「BGRA」で始まる、1行の画像。
    let mut file = b"BGRA\x08\x08\x08\x08".to_vec();
    file.extend(
        [2_u32, 1, 0x8011_2233, 0xff44_5566]
            .map(u32::to_le_bytes)
            .concat(),
    );
    let path = dir.write("絵.dat", &file);
    for (color_data, expected) in [
        (ColorData::ARGB8, [0x8011_2233, 0xff44_5566]),
        (ColorData::XRGB8, [0xff11_2233, 0xff44_5566]),
        (ColorData::RGB8, [0xff11_2233, 0xff44_5566]),
    ] {
        let options = options(color_data);
        for image in [
            dx.create_base_image_to_file(&path, &options).unwrap(),
            dx.create_base_image_to_mem(&file, &options).unwrap(),
            dx.create_graph_image_to_file(&path, &options)
                .and_then(|image| Ok(image.into_base_image()?))
                .unwrap(),
            dx.create_graph_image_to_mem(&file, &options)
                .and_then(|image| Ok(image.into_base_image()?))
                .unwrap(),
        ] {
            assert_eq!(image.color_data(), color_data);
            assert_eq!(argb_pixels(&image), expected);
        }
    }

    let options = options(ColorData::ARGB8);
    let result = dx.create_base_image_to_file(dir.0.join("none"), &options);
    assert!(matches!(
        result,
        Err(Error::Core(CoreError::File(FileError::Open { .. })))
    ));
    let result = dx.create_base_image_to_mem(&file[..20], &options);
    assert!(matches!(
        result,
        Err(Error::ImageFile(ImageFileError::Truncated { .. }))
    ));
}

#[test]
fn 画像を重ねて保存する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let mut canvas = SoftImage::new(4, 2, ColorData::ARGB8).unwrap();
    for (y, row) in canvas.color_rows_mut().unwrap().enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            *pixel = get_color(x as u8 * 16, y as u8, 0);
        }
    }
    let mut player = SoftImage::new(2, 1, ColorData::ARGB8).unwrap();
    player.fill(get_color(0, 0, 255));
    player.set_pixel(0, 0, ColorU8::default()).unwrap();
    // 右の画素は、画面の外に出る。
    player
        .blt_with_alpha_blend(player.rect(), &mut canvas, 1, 1, 255)
        .unwrap();
    player
        .blt_with_alpha_blend(player.rect(), &mut canvas, 3, 0, 255)
        .unwrap();
    let path = dir.0.join("結果.png");
    dx.save_base_image_to_png(&path, &canvas, 6).unwrap();
    let image = dx
        .create_base_image_to_file(&path, &LoadImageOptions::default())
        .unwrap();
    let expected = [
        0xff00_0000,
        0xff10_0000,
        0xff20_0000,
        0xff30_0000,
        0xff00_0100,
        0xff10_0100,
        0xff00_00ff,
        0xff30_0100,
    ];
    assert_eq!(argb_pixels(&image), expected);
}

#[test]
fn 使えない大きさと座標をエラーにする() {
    for (width, height) in [(0, 1), (1, 0), (u32::MAX, 1)] {
        assert_eq!(
            SoftImage::new(width, height, ColorData::ARGB8).unwrap_err(),
            ImageError::InvalidSize { width, height }
        );
    }
    let mut image = SoftImage::new(3, 2, ColorData::ARGB8).unwrap();
    for (x, y) in [(-1, 0), (0, -1), (3, 0), (0, 2)] {
        let error = Err(ImageError::OutOfRange { x, y });
        assert_eq!(image.set_pixel(x, y, COLOR), error);
    }
    assert_eq!(
        image.set_pixel_pal_code(0, 0, 1),
        Err(ImageError::NotPalette)
    );
    assert!(image.data().iter().all(|&byte| byte == 0));
}

/// 画素を別のスレッドで作り、値を受け渡せる。
#[test]
fn 別のスレッドで作る() {
    let image = std::thread::spawn(|| dotted(ColorData::ARGB8))
        .join()
        .unwrap();
    assert_eq!(argb_pixels(&image), [0, COLOR.to_argb(), 0, 0, 0, 0]);
}
