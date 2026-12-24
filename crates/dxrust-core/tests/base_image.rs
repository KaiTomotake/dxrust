//! 基本イメージの作成、画素の読み書き、描画、反転の試験。

mod common;

use std::collections::BTreeSet;

use common::{argb_image, argb_pixels, pixel_bytes, pixel_image, rgba};
use dxrust_core::{
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    ImageError,
    PackedFormat,
    Palette,
    PixelAlpha,
    Rect,
};

fn channels(channel_num: u8, channel_type: ChannelType) -> ColorData {
    ChannelFormat::new(channel_num, channel_type)
        .unwrap()
        .into()
}

const ALL_FORMATS: [ColorData; 16] = [
    ColorData::PAL8,
    ColorData::PAL8_ALPHA,
    ColorData::ARGBF32,
    ColorData::ARGBF16,
    ColorData::XRGB8,
    ColorData::ARGB8,
    ColorData::RGBA8,
    ColorData::ABGR8,
    ColorData::BGRA8,
    ColorData::RGB8,
    ColorData::BGR8,
    ColorData::ARGB4,
    ColorData::A1R5G5B5,
    ColorData::X1R5G5B5,
    ColorData::R5G5B5A1,
    ColorData::R5G6B5,
];

#[test]
fn 空のイメージを作る() {
    for color_data in ALL_FORMATS {
        let image = BaseImage::new(5, 3, color_data).unwrap();
        assert_eq!(image.color_data(), color_data);
        assert_eq!((image.width(), image.height()), (5, 3));
        assert_eq!(image.rect(), Rect::new(0, 0, 5, 3));
        // 1行は4バイトの倍数に切り上げる。
        let pitch = (5 * color_data.pixel_byte()).next_multiple_of(4);
        assert_eq!(image.pitch(), pitch);
        assert_eq!(image.graph_data_size(), pitch * 3);
        assert_eq!(image.data(), vec![0; pitch * 3]);
        let has_palette = matches!(color_data, ColorData::Palette8 { .. });
        assert_eq!(image.palette().is_some(), has_palette);
    }
    let image = BaseImage::new(1, 1, ColorData::PAL8).unwrap();
    assert_eq!(image.palette(), Some(&Palette::default()));
}

#[test]
fn 不正な大きさを拒否する() {
    let max = i32::MAX as u32;
    for (width, height) in [(0, 1), (1, 0), (max + 1, 1), (1, u32::MAX)] {
        let error = ImageError::InvalidSize { width, height };
        let result = BaseImage::new(width, height, ColorData::PAL8);
        assert_eq!(result.unwrap_err(), error);
        let result = BaseImage::from_raw(width, height, ColorData::PAL8, 4, vec![0; 4]);
        assert_eq!(result.unwrap_err(), error);
    }
    // 大きさの範囲には収まるが、確保できない。
    let error = BaseImage::new(max, max, ColorData::PAL8).unwrap_err();
    assert!(
        matches!(
            error,
            ImageError::OutOfMemory { .. } | ImageError::InvalidSize { .. }
        ),
        "{error:?}"
    );
}

#[test]
fn 既存のデータから作る() {
    // 幅2のRGB8で、ピッチは7。最後の行の余白はない。
    let data: Vec<u8> = (0..13).collect();
    let image = BaseImage::from_raw(2, 2, ColorData::RGB8, 7, data.as_slice()).unwrap();
    assert_eq!(image.pitch(), 7);
    assert_eq!(image.graph_data_size(), 14);
    assert_eq!(image.get_pixel(1, 0), Ok(rgba(5, 4, 3, 255)));
    assert_eq!(image.get_pixel(0, 1), Ok(rgba(9, 8, 7, 255)));
    assert_eq!(image.get_pixel(1, 1), Ok(rgba(12, 11, 10, 255)));
    assert_eq!(image.into_data(), data);

    let new = |pitch, len| BaseImage::from_raw(2, 2, ColorData::RGB8, pitch, vec![0; len]);
    assert_eq!(
        new(5, 100).unwrap_err(),
        ImageError::InvalidPitch {
            pitch: 5,
            required: 6
        }
    );
    assert_eq!(
        new(7, 12).unwrap_err(),
        ImageError::InvalidDataSize {
            required: 13,
            actual: 12
        }
    );
    assert!(new(6, 12).is_ok());
    assert_eq!(
        new(usize::MAX, 12).unwrap_err(),
        ImageError::InvalidSize {
            width: 2,
            height: 2
        }
    );
}

/// 期待値は、`SetPixelBaseImage`と`GetColor3`から求めたバイト列。
#[test]
fn 画素を各形式のバイト列で書く() {
    let color = rgba(0x12, 0xb4, 0x5e, 0x80);
    let expected: [(ColorData, &[u8]); 14] = [
        (ColorData::XRGB8, &[0x5e, 0xb4, 0x12, 0xff]),
        (ColorData::ARGB8, &[0x5e, 0xb4, 0x12, 0x80]),
        (ColorData::RGBA8, &[0x80, 0x5e, 0xb4, 0x12]),
        (ColorData::ABGR8, &[0x12, 0xb4, 0x5e, 0x80]),
        (ColorData::BGRA8, &[0x80, 0x12, 0xb4, 0x5e]),
        (ColorData::RGB8, &[0x5e, 0xb4, 0x12]),
        (ColorData::BGR8, &[0x12, 0xb4, 0x5e]),
        (ColorData::ARGB4, &[0xb5, 0x81]),
        // 1_00010_10110_01011 = 0x8acb
        (ColorData::A1R5G5B5, &[0xcb, 0x8a]),
        (ColorData::X1R5G5B5, &[0xcb, 0x8a]),
        // 00010_10110_01011_1 = 0x1597
        (ColorData::R5G5B5A1, &[0x97, 0x15]),
        // 00010_101101_01011 = 0x15ab
        (ColorData::R5G6B5, &[0xab, 0x15]),
        (channels(3, ChannelType::U8), &[0x12, 0xb4, 0x5e]),
        // 値 * 65535 / 255 = 値 * 257
        (
            channels(4, ChannelType::U16),
            &[0x12, 0x12, 0xb4, 0xb4, 0x5e, 0x5e, 0x80, 0x80],
        ),
    ];
    for (color_data, bytes) in expected {
        let mut image = BaseImage::new(1, 1, color_data).unwrap();
        image.set_pixel(0, 0, color).unwrap();
        assert_eq!(pixel_bytes(&image), bytes, "{color_data:?}");
    }
}

/// 期待値は、`GetPixelBaseImage`と`GetColor5`から求めた色。
#[test]
fn 各形式のバイト列から画素を読む() {
    let expected: [(ColorData, &[u8], _); 16] = [
        (
            ColorData::XRGB8,
            &[0x5e, 0xb4, 0x12, 0],
            rgba(0x12, 0xb4, 0x5e, 255),
        ),
        (
            ColorData::ARGB8,
            &[0x5e, 0xb4, 0x12, 0x80],
            rgba(0x12, 0xb4, 0x5e, 0x80),
        ),
        (
            ColorData::RGBA8,
            &[0x80, 0x5e, 0xb4, 0x12],
            rgba(0x12, 0xb4, 0x5e, 0x80),
        ),
        (
            ColorData::ABGR8,
            &[0x12, 0xb4, 0x5e, 0x80],
            rgba(0x12, 0xb4, 0x5e, 0x80),
        ),
        (
            ColorData::BGRA8,
            &[0x80, 0x12, 0xb4, 0x5e],
            rgba(0x12, 0xb4, 0x5e, 0x80),
        ),
        (
            ColorData::RGB8,
            &[0x5e, 0xb4, 0x12],
            rgba(0x12, 0xb4, 0x5e, 255),
        ),
        (
            ColorData::BGR8,
            &[0x12, 0xb4, 0x5e],
            rgba(0x12, 0xb4, 0x5e, 255),
        ),
        (ColorData::ARGB4, &[0xb5, 0x81], rgba(17, 187, 85, 136)),
        (ColorData::A1R5G5B5, &[0xcb, 0x0a], rgba(16, 180, 90, 0)),
        (ColorData::X1R5G5B5, &[0xcb, 0x0a], rgba(16, 180, 90, 255)),
        (ColorData::R5G5B5A1, &[0x97, 0x15], rgba(16, 180, 90, 255)),
        (ColorData::R5G6B5, &[0xab, 0x15], rgba(16, 182, 90, 255)),
        (
            channels(1, ChannelType::U8),
            &[0x12],
            rgba(0x12, 255, 255, 255),
        ),
        (
            channels(4, ChannelType::U8),
            &[1, 2, 3, 4],
            rgba(1, 2, 3, 4),
        ),
        // 16ビットの整数は、上位の8ビットを使う。
        (
            channels(2, ChannelType::U16),
            &[0xff, 0x12, 0x00, 0xb4],
            rgba(0x12, 0xb4, 255, 255),
        ),
        // 1.0、0.5、-1.0、2.0。0.5 * 255は切り捨てて127。
        (
            ColorData::ARGBF16,
            &[0x00, 0x3c, 0x00, 0x38, 0x00, 0xbc, 0x00, 0x40],
            rgba(255, 127, 0, 255),
        ),
    ];
    for (color_data, bytes, color) in expected {
        let image = pixel_image(color_data, bytes);
        assert_eq!(image.get_pixel(0, 0), Ok(color), "{color_data:?}");
    }
}

#[test]
fn 小数の形式に整数の色を書く() {
    let mut image = BaseImage::new(1, 1, ColorData::ARGBF32).unwrap();
    image.set_pixel(0, 0, rgba(255, 51, 0, 128)).unwrap();
    let expected = [1.0_f32, 0.2, 0.0, 128.0 / 255.0].map(f32::to_le_bytes);
    assert_eq!(pixel_bytes(&image), expected.concat());

    let mut image = BaseImage::new(1, 1, ColorData::ARGBF16).unwrap();
    image.set_pixel(0, 0, rgba(255, 51, 0, 255)).unwrap();
    // 0.2の半精度は、0に近いほうへ丸めると0x3266。
    let expected = [0x3c00_u16, 0x3266, 0, 0x3c00].map(u16::to_le_bytes);
    assert_eq!(pixel_bytes(&image), expected.concat());
}

#[test]
fn 小数の色を読み書きする() {
    let color = ColorF::new(-0.5, 0.5, 1.5, 0.25);
    for color_data in [ColorData::ARGBF32, ColorData::ARGBF16] {
        let mut image = BaseImage::new(1, 1, color_data).unwrap();
        image.set_pixel_f(0, 0, color).unwrap();
        // 範囲外の値も保持する。
        assert_eq!(image.get_pixel_f(0, 0), Ok(color));
        assert_eq!(image.get_pixel(0, 0), Ok(rgba(0, 127, 255, 63)));
    }

    let mut image = BaseImage::new(1, 1, ColorData::ARGB8).unwrap();
    image.set_pixel_f(0, 0, color).unwrap();
    assert_eq!(image.get_pixel(0, 0), Ok(rgba(0, 127, 255, 63)));
    let expected = ColorF::new(0.0, 127.0 / 255.0, 1.0, 63.0 / 255.0);
    assert_eq!(image.get_pixel_f(0, 0), Ok(expected));
    image
        .set_pixel_f(0, 0, ColorF::new(f32::NAN, 1.0, 0.0, 1.0))
        .unwrap();
    assert_eq!(image.get_pixel(0, 0), Ok(rgba(0, 255, 0, 255)));

    let image = pixel_image(ColorData::R5G6B5, &[0xab, 0x15]);
    let expected = ColorF::new(2.0 / 31.0, 45.0 / 63.0, 11.0 / 31.0, 1.0);
    assert_eq!(image.get_pixel_f(0, 0), Ok(expected));

    let mut image = BaseImage::new(1, 1, channels(2, ChannelType::U16)).unwrap();
    image.set_pixel_f(0, 0, color).unwrap();
    // 0.5 * 65535は切り捨てて32767。
    assert_eq!(pixel_bytes(&image), [0, 0, 0xff, 0x7f]);
    let expected = ColorF::new(0.0, 32767.0 / 65535.0, 1.0, 1.0);
    assert_eq!(image.get_pixel_f(0, 0), Ok(expected));
}

#[test]
fn 座標から画素の位置を求める() {
    let mut image = BaseImage::new(3, 2, ColorData::RGB8).unwrap();
    image.set_pixel(2, 1, rgba(1, 2, 3, 255)).unwrap();
    let mut expected = [0; 24];
    expected[12 + 6..12 + 9].copy_from_slice(&[3, 2, 1]);
    assert_eq!(image.data(), expected);
}

#[test]
fn イメージの外の画素を拒否する() {
    let color = rgba(1, 2, 3, 4);
    let color_f = ColorF::new(0.1, 0.2, 0.3, 0.4);
    let mut image = BaseImage::new(3, 2, ColorData::PAL8).unwrap();
    let before = image.data().to_vec();
    for (x, y) in [
        (-1, 0),
        (0, -1),
        (3, 0),
        (0, 2),
        (i32::MIN, 0),
        (0, i32::MAX),
    ] {
        let error = ImageError::OutOfRange { x, y };
        assert_eq!(image.get_pixel(x, y), Err(error.clone()));
        assert_eq!(image.get_pixel_f(x, y), Err(error.clone()));
        assert_eq!(image.get_pixel_pal_code(x, y), Err(error.clone()));
        assert_eq!(image.set_pixel(x, y, color), Err(error.clone()));
        assert_eq!(image.set_pixel_f(x, y, color_f), Err(error.clone()));
        assert_eq!(image.set_pixel_pal_code(x, y, 1), Err(error));
    }
    assert_eq!(image.data(), before);
}

#[test]
fn パレットを読み書きする() {
    let mut image = BaseImage::new(2, 2, ColorData::PAL8).unwrap();
    image.set_palette(200, rgba(10, 20, 30, 40)).unwrap();
    assert_eq!(image.get_palette(200), Ok(rgba(10, 20, 30, 40)));
    image.set_pixel_pal_code(1, 1, 200).unwrap();
    assert_eq!(image.data(), [0, 0, 0, 0, 0, 200, 0, 0]);
    assert_eq!(image.get_pixel_pal_code(1, 1), Ok(200));
    // アルファを使わない形式では、パレットのアルファを無視する。
    assert_eq!(image.get_pixel(1, 1), Ok(rgba(10, 20, 30, 255)));
    // 最も近い色の番号を書く。
    image.set_pixel(0, 0, rgba(11, 21, 29, 0)).unwrap();
    assert_eq!(image.get_pixel_pal_code(0, 0), Ok(200));

    *image.palette_mut().unwrap() = Palette::gray();
    assert_eq!(image.get_pixel(1, 1), Ok(rgba(200, 200, 200, 255)));

    let mut image = BaseImage::new(1, 1, ColorData::PAL8_ALPHA).unwrap();
    image.set_palette(0, rgba(10, 20, 30, 40)).unwrap();
    assert_eq!(image.get_pixel(0, 0), Ok(rgba(10, 20, 30, 40)));
    let expected = ColorF::new(10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0, 40.0 / 255.0);
    assert_eq!(image.get_pixel_f(0, 0), Ok(expected));
}

#[test]
fn 使っているパレット番号の最大値() {
    // 幅3で、1行に1バイトの余白がある。
    let data = vec![1, 7, 3, 250, 2, 5, 0, 251];
    let image = BaseImage::from_raw(3, 2, ColorData::PAL8, 4, data).unwrap();
    assert_eq!(image.use_max_palette_no(), Ok(7));
    let image = BaseImage::new(2, 2, ColorData::PAL8).unwrap();
    assert_eq!(image.use_max_palette_no(), Ok(0));
    let image = pixel_image(ColorData::PAL8, &[255]);
    assert_eq!(image.use_max_palette_no(), Ok(255));
    for (width, height, pitch) in [(1, 3, 1), (3, 1, 3)] {
        let image =
            BaseImage::from_raw(width, height, ColorData::PAL8, pitch, vec![1, 2, 9]).unwrap();
        assert_eq!(image.use_max_palette_no(), Ok(9));
    }
    // 最後の行より後ろのデータは調べない。
    let data = vec![1, 2, 9, 200, 200, 200];
    let image = BaseImage::from_raw(3, 1, ColorData::PAL8, 3, data).unwrap();
    assert_eq!(image.use_max_palette_no(), Ok(9));
}

#[test]
fn パレットがない形式でパレットを使うとエラーになる() {
    let error = ImageError::NotPalette;
    // 1画素が1バイトでも、パレットとはみなさない。
    for color_data in [ColorData::ARGB8, channels(1, ChannelType::U8)] {
        let mut image = BaseImage::new(1, 1, color_data).unwrap();
        assert_eq!(image.palette(), None);
        assert_eq!(image.palette_mut(), None);
        assert_eq!(image.get_palette(0), Err(error.clone()));
        assert_eq!(image.set_palette(0, rgba(0, 0, 0, 0)), Err(error.clone()));
        assert_eq!(image.use_max_palette_no(), Err(error.clone()));
        assert_eq!(image.get_pixel_pal_code(0, 0), Err(error.clone()));
        assert_eq!(image.set_pixel_pal_code(0, 0, 1), Err(error.clone()));
        let result = image.fill_rect_pal_code(Rect::new(0, 0, 1, 1), 1);
        assert_eq!(result, Err(error.clone()));
        assert_eq!(pixel_bytes(&image)[0], 0);
    }
}

/// 左上から順に1、2、3、…の値を持つ、4×3のARGB8のイメージ。
fn numbered() -> BaseImage {
    argb_image(4, &(1..=12).collect::<Vec<_>>())
}

#[test]
fn 一部だけを使うイメージを作る() {
    let mut image = numbered();
    let part = image.derivation(Rect::new(1, 1, 3, 3)).unwrap();
    assert_eq!((part.width(), part.height(), part.pitch()), (2, 2, 16));
    let pixels = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| part.get_pixel(x, y).unwrap());
    assert_eq!(pixels.map(|pixel| pixel.to_argb()), [6, 7, 10, 11]);
    assert!(part.get_pixel(2, 0).is_err());
    // さらに一部を使う。
    let part = part.derivation(Rect::new(1, 1, 2, 2)).unwrap();
    assert_eq!(part.get_pixel(0, 0).unwrap().to_argb(), 11);
    let whole = image.derivation(image.rect()).unwrap();
    assert_eq!(whole.data(), image.data());

    // 書き込みは、元のイメージの矩形の内側だけに反映される。
    let mut part = image.derivation_mut(Rect::new(2, 0, 4, 2)).unwrap();
    part.fill(rgba(0, 0, 0, 0));
    part.set_pixel(1, 1, rgba(0, 0, 99, 0)).unwrap();
    assert_eq!(
        argb_pixels(&image),
        [1, 2, 0, 0, 5, 6, 0, 99, 9, 10, 11, 12]
    );
}

#[test]
fn はみ出す矩形では一部を使うイメージを作れない() {
    let mut image = numbered();
    for rect in [
        Rect::new(-1, 0, 2, 2),
        Rect::new(0, -1, 2, 2),
        Rect::new(0, 0, 5, 2),
        Rect::new(0, 0, 2, 4),
        Rect::new(1, 1, 1, 2),
        Rect::new(1, 1, 2, 1),
        Rect::new(2, 2, 1, 1),
    ] {
        let error = ImageError::InvalidRect(rect);
        assert_eq!(image.derivation(rect).unwrap_err(), error);
        assert_eq!(image.derivation_mut(rect).unwrap_err(), error);
    }
}

#[test]
fn 借用したイメージはパレットも引き継ぐ() {
    let mut image = BaseImage::new(2, 1, ColorData::PAL8_ALPHA).unwrap();
    image.set_palette(0, rgba(1, 2, 3, 4)).unwrap();
    for part in [
        image.as_image_ref(),
        image.derivation(Rect::new(1, 0, 2, 1)).unwrap(),
    ] {
        assert_eq!(part.color_data(), ColorData::PAL8_ALPHA);
        assert_eq!(part.get_pixel(0, 0), Ok(rgba(1, 2, 3, 4)));
    }
    let whole = image.as_image_ref();
    assert_eq!((whole.width(), whole.height()), (2, 1));
    assert_eq!((whole.pitch(), whole.data()), (4, image.data()));
}

#[test]
fn 全体を塗りつぶす() {
    for color_data in ALL_FORMATS {
        let mut image = BaseImage::new(3, 2, color_data).unwrap();
        image.fill(rgba(255, 0, 255, 255));
        for (x, y) in [(0, 0), (2, 0), (0, 1), (2, 1)] {
            let color = image.get_pixel(x, y).unwrap();
            assert_eq!(color, rgba(255, 0, 255, 255), "{color_data:?}");
        }
    }
    // 1行の余白は変えない。
    let mut image = BaseImage::new(1, 2, ColorData::RGB8).unwrap();
    image.fill(rgba(1, 2, 3, 255));
    assert_eq!(image.data(), [3, 2, 1, 0, 3, 2, 1, 0]);
}

#[test]
fn 矩形の内側だけを塗る() {
    const X: u32 = 0xffff_ffff;
    let white = rgba(255, 255, 255, 255);
    for (rect, expected) in [
        (
            Rect::new(1, 1, 3, 2),
            [1, 2, 3, 4, 5, X, X, 8, 9, 10, 11, 12],
        ),
        // はみ出した部分は無視する。
        (
            Rect::new(-5, -5, 1, 2),
            [X, 2, 3, 4, X, 6, 7, 8, 9, 10, 11, 12],
        ),
        (
            Rect::new(3, 2, 100, 100),
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, X],
        ),
        (Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX), [X; 12]),
        // イメージに重ならない矩形と、空の矩形。
        (
            Rect::new(4, 0, 9, 3),
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
        ),
        (
            Rect::new(-9, 0, 0, 3),
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
        ),
        (
            Rect::new(2, 2, 1, 1),
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
        ),
    ] {
        let mut image = numbered();
        image.fill_rect(rect, white);
        assert_eq!(argb_pixels(&image), expected, "{rect:?}");

        let mut image = numbered();
        image.clear_rect(rect);
        let cleared = expected.map(|pixel| if pixel == X { 0 } else { pixel });
        assert_eq!(argb_pixels(&image), cleared, "{rect:?}");
    }
}

#[test]
fn 矩形を0にすると使わないビットも0になる() {
    let mut image = BaseImage::new(2, 1, ColorData::XRGB8).unwrap();
    image.fill(rgba(1, 2, 3, 255));
    image.clear_rect(Rect::new(1, 0, 2, 1));
    assert_eq!(image.data(), [3, 2, 1, 255, 0, 0, 0, 0]);
}

#[test]
fn 矩形をパレット番号で塗る() {
    let mut image = BaseImage::new(4, 2, ColorData::PAL8).unwrap();
    image
        .fill_rect_pal_code(Rect::new(1, -3, 3, 1), 77)
        .unwrap();
    assert_eq!(image.data(), [0, 77, 77, 0, 0, 0, 0, 0]);
}

/// 描かれた画素の座標。
fn drawn(image: &BaseImage) -> BTreeSet<(i32, i32)> {
    let rect = image.rect();
    (0..rect.bottom)
        .flat_map(|y| (0..rect.right).map(move |x| (x, y)))
        .filter(|&(x, y)| image.get_pixel(x, y).unwrap().a != 0)
        .collect()
}

/// `DrawLineBaseImage`の手順をそのまま書いた、画素の列挙。
fn reference_line(x1: i32, y1: i32, x2: i32, y2: i32) -> BTreeSet<(i32, i32)> {
    let mut points = BTreeSet::new();
    let (w, h) = ((x2 - x1).abs(), (y2 - y1).abs());
    let (adx, ady) = (if x2 < x1 { -1 } else { 1 }, if y2 < y1 { -1 } else { 1 });
    let (mut x, mut y, mut c) = (x1, y1, 0);
    while x2 != x || y2 != y {
        points.insert((x, y));
        if h > w {
            c += w;
            if c >= h {
                c -= h;
                x += adx;
            }
            y += ady;
        } else {
            c += h;
            if c >= w {
                c -= w;
                y += ady;
            }
            x += adx;
        }
    }
    points
}

fn visible(points: BTreeSet<(i32, i32)>, width: i32, height: i32) -> BTreeSet<(i32, i32)> {
    points
        .into_iter()
        .filter(|(x, y)| (0..width).contains(x) && (0..height).contains(y))
        .collect()
}

#[test]
fn 線の画素が原典の手順と一致する() {
    let white = rgba(255, 255, 255, 255);
    for x1 in [-4, 0, 3, 9, 13] {
        for y1 in [-3, 0, 5, 7, 11] {
            for x2 in -5..15 {
                for y2 in -5..13 {
                    let points = reference_line(x1, y1, x2, y2);
                    for (width, height) in [(10, 8), (6, 9)] {
                        let mut image = BaseImage::new(width, height, ColorData::ARGB8).unwrap();
                        image.draw_line(x1, y1, x2, y2, white);
                        let expected = visible(points.clone(), width as i32, height as i32);
                        assert_eq!(drawn(&image), expected, "({x1}, {y1}) - ({x2}, {y2})");
                    }
                }
            }
        }
    }
}

#[test]
fn 線は終点を含まない() {
    let white = rgba(255, 255, 255, 255);
    let line = |x1, y1, x2, y2| {
        let mut image = BaseImage::new(5, 5, ColorData::ARGB8).unwrap();
        image.draw_line(x1, y1, x2, y2, white);
        drawn(&image)
    };
    assert_eq!(line(1, 2, 4, 2), BTreeSet::from([(1, 2), (2, 2), (3, 2)]));
    assert_eq!(line(4, 2, 1, 2), BTreeSet::from([(4, 2), (3, 2), (2, 2)]));
    assert_eq!(line(3, 3, 3, 1), BTreeSet::from([(3, 3), (3, 2)]));
    // 4画素で1段だけ進む線は、最後の1歩で段が変わる。
    assert_eq!(
        line(0, 0, 4, 1),
        BTreeSet::from([(0, 0), (1, 0), (2, 0), (3, 0)])
    );
    assert_eq!(line(2, 2, 2, 2), BTreeSet::new());
}

#[test]
fn 線の座標が極端でもあふれない() {
    let white = rgba(255, 255, 255, 255);
    let line = |x1, y1, x2, y2| {
        let mut image = BaseImage::new(3, 3, ColorData::ARGB8).unwrap();
        image.draw_line(x1, y1, x2, y2, white);
        drawn(&image)
    };
    let (min, max) = (i32::MIN, i32::MAX);
    let diagonal = BTreeSet::from([(0, 0), (1, 1), (2, 2)]);
    assert_eq!(line(min, min, max, max), diagonal);
    assert_eq!(line(max, max, min, min), diagonal);
    let row = BTreeSet::from([(0, 1), (1, 1), (2, 1)]);
    assert_eq!(line(min, 1, max, 1), row);
    assert_eq!(line(max, 1, min, 1), row);
    assert_eq!(line(min, 3, max, 3), BTreeSet::new());
    assert_eq!(line(3, min, 3, max), BTreeSet::new());
}

/// `DRAWCIRCLEMEMIMG_FILL_ND`と`DRAWCIRCLEMEMIMG_PSET_ND`の手順をそのまま書いた、画素の列挙。
fn reference_circle(x: i32, y: i32, radius: i32, fill: bool) -> BTreeSet<(i32, i32)> {
    let mut points = BTreeSet::new();
    let mut lines = BTreeSet::new();
    let mut span = |half: i32, row: i32| {
        if fill {
            // 一度描いた行は、もう描かない。
            if lines.insert(row) {
                points.extend((x - half..=x + half).map(|x| (x, row)));
            }
        } else {
            points.extend([(x - half, row), (x + half, row)]);
        }
    };
    let (mut dx, mut dy, mut f) = (radius, 0, -2 * radius + 3);
    while dx >= dy {
        span(dx, y + dy);
        span(dx, y - dy);
        if !fill || f >= 0 {
            span(dy, y + dx);
            span(dy, y - dx);
        }
        if f >= 0 {
            dx -= 1;
            f -= 4 * dx;
        }
        dy += 1;
        f += 4 * dy + 2;
    }
    points
}

#[test]
fn 円の画素が原典の手順と一致する() {
    let white = rgba(255, 255, 255, 255);
    for radius in 0..40 {
        for (x, y) in [(20, 16), (0, 0), (-7, 35), (45, 10)] {
            for fill in [false, true] {
                let points = reference_circle(x, y, radius as i32, fill);
                for (width, height) in [(41, 33), (13, 37)] {
                    let mut image = BaseImage::new(width, height, ColorData::ARGB8).unwrap();
                    image.draw_circle(x, y, radius, white, fill);
                    let expected = visible(points.clone(), width as i32, height as i32);
                    assert_eq!(drawn(&image), expected, "({x}, {y}) {radius} {fill}");
                }
            }
        }
    }
}

/// 期待値は、原典の手順を手でたどって求めた。
#[test]
fn 小さい円を描く() {
    let circle = |radius, fill| {
        let mut image = BaseImage::new(7, 7, ColorData::ARGB8).unwrap();
        image.draw_circle(3, 3, radius, rgba(255, 255, 255, 255), fill);
        (0..7)
            .map(|y| {
                (0..7)
                    .map(|x| {
                        if image.get_pixel(x, y).unwrap().a == 0 {
                            '.'
                        } else {
                            '#'
                        }
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        circle(0, false),
        ["", "", "", "...#...", "", "", ""].map(|row: &str| if row.is_empty() {
            "......."
        } else {
            row
        })
    );
    assert_eq!(circle(0, true), circle(0, false));
    assert_eq!(
        circle(3, false),
        [
            "..###..", ".#...#.", "#.....#", "#.....#", "#.....#", ".#...#.", "..###..",
        ]
    );
    assert_eq!(
        circle(3, true),
        [
            "..###..", ".#####.", "#######", "#######", "#######", ".#####.", "..###..",
        ]
    );
}

#[test]
fn 遠くにある円と大きな円でもあふれない() {
    let white = rgba(255, 255, 255, 255);
    for fill in [false, true] {
        let mut image = BaseImage::new(4, 4, ColorData::ARGB8).unwrap();
        image.draw_circle(i32::MIN, i32::MAX, 5, white, fill);
        image.draw_circle(i32::MAX, 0, 100, white, fill);
        image.draw_circle(-6, 0, 5, white, fill);
        image.draw_circle(0, 9, 5, white, fill);
        assert_eq!(drawn(&image), BTreeSet::new());
        // 左端の列だけに触れる。
        image.draw_circle(-100_000, 2, 100_000, white, fill);
        assert_eq!(drawn(&image).first(), Some(&(0, 0)));
        assert!(drawn(&image).iter().all(|&(x, _)| x == 0));
    }
}

#[test]
fn 塗りつぶした円は全ての成分を書き換える() {
    for color_data in [ColorData::RGB8, ColorData::BGR8] {
        let mut image = BaseImage::new(3, 3, color_data).unwrap();
        image.fill(rgba(80, 81, 82, 255));
        image.draw_circle(1, 1, 1, rgba(1, 2, 3, 255), true);
        assert_eq!(image.get_pixel(1, 1), Ok(rgba(1, 2, 3, 255)));
        assert_eq!(image.get_pixel(0, 1), Ok(rgba(1, 2, 3, 255)));
    }
}

/// 円周を1画素ずつたどると、数十秒以上かかる半径。
#[test]
fn 極端に大きな円を描く() {
    let white = rgba(255, 255, 255, 255);
    let all = (0..4).flat_map(|y| (0..4).map(move |x| (x, y))).collect();
    let circle = |x, y, radius, fill| {
        let mut image = BaseImage::new(4, 4, ColorData::ARGB8).unwrap();
        image.draw_circle(x, y, radius, white, fill);
        drawn(&image)
    };
    for radius in [i32::MAX as u32, u32::MAX] {
        assert_eq!(circle(0, 0, radius, true), all);
        assert_eq!(circle(0, 0, radius, false), BTreeSet::new());
    }
    // 右端の点が(0, 2)にある円。半径に比べて狭い範囲なので、円周は縦の直線になる。
    let column = BTreeSet::from([(0, 0), (0, 1), (0, 2), (0, 3)]);
    // 上端の点が(2, 0)にある円。円周は横の直線になる。
    let row = BTreeSet::from([(0, 0), (1, 0), (2, 0), (3, 0)]);
    assert_eq!(circle(-i32::MAX, 2, i32::MAX as u32, false), column);
    assert_eq!(circle(-i32::MAX, 2, i32::MAX as u32, true), column);
    assert_eq!(circle(2, i32::MAX, i32::MAX as u32, false), row);
    assert_eq!(circle(2, i32::MAX, i32::MAX as u32, true), all);
}

#[test]
fn 線と円を各形式で描く() {
    for color_data in ALL_FORMATS {
        let mut image = BaseImage::new(5, 5, color_data).unwrap();
        image.fill(rgba(0, 0, 0, 255));
        image.draw_line(0, 0, 5, 0, rgba(255, 0, 0, 255));
        image.draw_circle(2, 3, 1, rgba(0, 0, 255, 255), true);
        for (x, y, color) in [
            (0, 0, rgba(255, 0, 0, 255)),
            (4, 0, rgba(255, 0, 0, 255)),
            (0, 1, rgba(0, 0, 0, 255)),
            (1, 3, rgba(0, 0, 255, 255)),
            (3, 3, rgba(0, 0, 255, 255)),
            (4, 3, rgba(0, 0, 0, 255)),
        ] {
            assert_eq!(image.get_pixel(x, y), Ok(color), "{color_data:?}");
        }
    }
}

#[test]
fn 反転する() {
    let reversed = |reverse: fn(&mut BaseImage)| {
        let mut image = numbered();
        reverse(&mut image);
        argb_pixels(&image)
    };
    assert_eq!(
        reversed(BaseImage::reverse_h),
        [4, 3, 2, 1, 8, 7, 6, 5, 12, 11, 10, 9]
    );
    assert_eq!(
        reversed(BaseImage::reverse_v),
        [9, 10, 11, 12, 5, 6, 7, 8, 1, 2, 3, 4]
    );
    // 高さが奇数でも、中央の行を左右に反転する。
    assert_eq!(
        reversed(BaseImage::reverse),
        [12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1]
    );
}

#[test]
fn 各形式で画素の中の並びを保って反転する() {
    for color_data in ALL_FORMATS {
        let bytes = color_data.pixel_byte();
        // 幅3、高さ2で、1行の余白は1バイト。余白は255にする。
        let pitch = bytes * 3 + 1;
        let pixel = |number: usize| (0..bytes).map(move |byte| (number * bytes + byte) as u8);
        let rows = |numbers: [[usize; 3]; 2]| {
            numbers
                .into_iter()
                .flat_map(|row| row.into_iter().flat_map(pixel).chain([255]))
                .collect::<Vec<u8>>()
        };
        let data = rows([[0, 1, 2], [3, 4, 5]]);
        let image = BaseImage::from_raw(3, 2, color_data, pitch, data).unwrap();
        let mut h = image.clone();
        h.reverse_h();
        assert_eq!(h.data(), rows([[2, 1, 0], [5, 4, 3]]), "{color_data:?}");
        let mut v = image.clone();
        v.reverse_v();
        assert_eq!(v.data(), rows([[3, 4, 5], [0, 1, 2]]), "{color_data:?}");
        let mut both = image;
        both.reverse();
        assert_eq!(both.data(), rows([[5, 4, 3], [2, 1, 0]]), "{color_data:?}");
    }
}

#[test]
fn 一部だけを反転する() {
    let mut image = numbered();
    let mut part = image.derivation_mut(Rect::new(1, 1, 4, 3)).unwrap();
    part.reverse();
    assert_eq!(argb_pixels(&image), [1, 2, 3, 4, 5, 12, 11, 10, 9, 8, 7, 6]);
}

#[test]
fn アルファの使われ方を調べる() {
    let check = |pixels: &[u32]| argb_image(pixels.len() as u32, pixels).check_pixel_alpha();
    assert_eq!(check(&[0xff00_0000, 0xff12_3456]), PixelAlpha::Opaque);
    assert_eq!(check(&[0xff00_0000, 0x0012_3456]), PixelAlpha::Binary);
    assert_eq!(check(&[0, 0]), PixelAlpha::Binary);
    assert_eq!(
        check(&[0, 0xff00_0000, 0x0100_0000]),
        PixelAlpha::Translucent
    );
    assert_eq!(check(&[0xfe00_0000, 0xff00_0000]), PixelAlpha::Translucent);
    // 最後の行と最後の列の画素も調べる。
    for width in [1, 3] {
        let image = argb_image(width, &[0xff00_0000, 0xff00_0000, 0x8000_0000]);
        assert_eq!(image.check_pixel_alpha(), PixelAlpha::Translucent);
    }

    for color_data in [
        ColorData::XRGB8,
        ColorData::RGB8,
        ColorData::R5G6B5,
        ColorData::PAL8,
        channels(3, ChannelType::F32),
    ] {
        let image = BaseImage::new(1, 1, color_data).unwrap();
        assert_eq!(image.check_pixel_alpha(), PixelAlpha::None);
    }

    let mut a4 = pixel_image(ColorData::ARGB4, &[0, 0xf0]);
    assert_eq!(a4.check_pixel_alpha(), PixelAlpha::Opaque);
    a4.data_mut()[1] = 0xe0;
    assert_eq!(a4.check_pixel_alpha(), PixelAlpha::Translucent);
    // 1ビットのアルファは、半透明にならない。
    for (byte, expected) in [(0x7f, PixelAlpha::Binary), (0x80, PixelAlpha::Opaque)] {
        let image = pixel_image(ColorData::A1R5G5B5, &[0xff, byte]);
        assert_eq!(image.check_pixel_alpha(), expected);
    }
    // パレットでは、使っている番号の色だけを調べる。
    let mut palette = BaseImage::new(1, 1, ColorData::PAL8_ALPHA).unwrap();
    palette.set_palette(1, rgba(0, 0, 0, 128)).unwrap();
    assert_eq!(palette.check_pixel_alpha(), PixelAlpha::Opaque);
    palette.set_pixel_pal_code(0, 0, 1).unwrap();
    assert_eq!(palette.check_pixel_alpha(), PixelAlpha::Translucent);

    let mut float = BaseImage::new(1, 1, ColorData::ARGBF32).unwrap();
    for (alpha, expected) in [
        (1.0, PixelAlpha::Opaque),
        (0.999, PixelAlpha::Translucent),
        (0.001, PixelAlpha::Translucent),
        (0.0, PixelAlpha::Binary),
        (-0.5, PixelAlpha::Binary),
        (f32::NAN, PixelAlpha::Binary),
        (1.5, PixelAlpha::Opaque),
    ] {
        float
            .set_pixel_f(0, 0, ColorF::new(0.0, 0.0, 0.0, alpha))
            .unwrap();
        assert_eq!(float.check_pixel_alpha(), expected, "{alpha}");
    }
}

/// 期待値は、原典の`RgbToPmaTable`の`値 * アルファ / 255`と、
/// `PmaToRgbTable`の`min(値 * 255 / アルファ, 255)`を手で計算した。
#[test]
fn アルファを掛けた色と通常の色を変換する() {
    let mut image = argb_image(2, &[0x80ff_6401, 0x00ff_ffff, 0xff12_3456, 0x0110_ff80]);
    image.convert_premul_alpha().unwrap();
    // 255 * 128 / 255 = 128、100 * 128 / 255 = 50、1 * 128 / 255 = 0
    assert_eq!(
        argb_pixels(&image),
        [0x8080_3200, 0, 0xff12_3456, 0x0100_0100]
    );

    let mut image = argb_image(2, &[0x8080_3201, 0x00ff_ffff, 0xff12_3456, 0x0a0b_0a05]);
    image.convert_interp_alpha().unwrap();
    // 128 * 255 / 128 = 255、50 * 255 / 128 = 99、1 * 255 / 128 = 1
    // 11 * 255 / 10は255に収める。5 * 255 / 10 = 127
    assert_eq!(
        argb_pixels(&image),
        [0x80ff_6301, 0, 0xff12_3456, 0x0aff_ff7f]
    );
}

#[test]
fn アルファの変換でargb8になる() {
    // 0x8f84: アルファ136、赤255、緑136、青68
    let mut image = pixel_image(ColorData::ARGB4, &[0x84, 0x8f]);
    image.convert_premul_alpha().unwrap();
    assert_eq!(image.color_data(), ColorData::ARGB8);
    // 255 * 136 / 255 = 136、136 * 136 / 255 = 72、68 * 136 / 255 = 36
    assert_eq!(argb_pixels(&image), [0x8888_4824]);

    let mut image = pixel_image(ColorData::ABGR8, &[50, 100, 200, 100]);
    image.convert_interp_alpha().unwrap();
    assert_eq!(image.color_data(), ColorData::ARGB8);
    assert_eq!(argb_pixels(&image), [0x647f_ffff]);

    // 200 * 128 / 255 = 100、100 * 128 / 255 = 50、50 * 128 / 255 = 25
    let mut image = pixel_image(ColorData::PAL8_ALPHA, &[9]);
    image.set_palette(9, rgba(200, 100, 50, 128)).unwrap();
    image.convert_premul_alpha().unwrap();
    assert_eq!(image.color_data(), ColorData::ARGB8);
    assert_eq!(argb_pixels(&image), [0x8064_3219]);

    // 縦長と横長のイメージ。アルファ51で、50 * 51 / 255 = 10、10 * 255 / 51 = 50。
    let data = [0x33, 50, 0, 0, 0xff, 1, 2, 3, 0, 9, 9, 9];
    for (width, height) in [(1, 3), (3, 1)] {
        let pitch = width as usize * 4;
        let mut image =
            BaseImage::from_raw(width, height, ColorData::RGBA8, pitch, data.to_vec()).unwrap();
        image.convert_premul_alpha().unwrap();
        assert_eq!((image.width(), image.height()), (width, height));
        assert_eq!(argb_pixels(&image), [0x3300_000a, 0xff03_0201, 0]);
        image.convert_interp_alpha().unwrap();
        assert_eq!(argb_pixels(&image), [0x3300_0032, 0xff03_0201, 0]);
    }

    // アルファがなければ、形式も変えない。
    for color_data in [ColorData::XRGB8, ColorData::R5G6B5, ColorData::PAL8] {
        let mut image = pixel_image(color_data, &[0x12]);
        let before = image.data().to_vec();
        image.convert_premul_alpha().unwrap();
        image.convert_interp_alpha().unwrap();
        assert_eq!(image.color_data(), color_data);
        assert_eq!(image.data(), before);
    }
}

/// 1行に`pitch`バイトを使い、最後の行の余白がないイメージ。余白は`0xee`で、画素は1から始まる連番。
fn padded(width: u32, height: u32, color_data: ColorData, pitch: usize) -> BaseImage {
    let row = width as usize * color_data.pixel_byte();
    let mut data = vec![0xee; pitch * (height as usize - 1) + row];
    let pixels = data.chunks_mut(pitch).flat_map(|line| &mut line[..row]);
    for (value, byte) in (1..).zip(pixels) {
        *byte = value;
    }
    BaseImage::from_raw(width, height, color_data, pitch, data).unwrap()
}

#[test]
fn 各行のバイト列を余白を除いて得る() {
    let mut image = padded(2, 3, ColorData::RGB8, 7);
    let expected: [&[u8]; 3] = [
        &[1, 2, 3, 4, 5, 6],
        &[7, 8, 9, 10, 11, 12],
        &[13, 14, 15, 16, 17, 18],
    ];
    assert_eq!(image.rows().len(), 3);
    assert_eq!(image.rows().collect::<Vec<_>>(), expected);
    assert_eq!(image.rows().next_back(), Some(expected[2]));

    let part = image.derivation(Rect::new(1, 1, 2, 3)).unwrap();
    assert_eq!(
        part.rows().collect::<Vec<_>>(),
        [[10, 11, 12], [16, 17, 18]]
    );

    assert_eq!(image.rows_mut().len(), 3);
    for (row, value) in image.rows_mut().rev().zip([0xa0, 0xb0, 0xc0]) {
        assert_eq!(row.len(), 6);
        row.fill(value);
    }
    // 余白は変わらない。
    let expected = [
        [0xc0, 0xc0, 0xc0, 0xc0, 0xc0, 0xc0, 0xee].as_slice(),
        &[0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xee],
        &[0xa0, 0xa0, 0xa0, 0xa0, 0xa0, 0xa0],
    ];
    assert_eq!(image.data(), expected.concat());
}

#[test]
fn 最後の行より後ろのデータを行に含めない() {
    let data: Vec<u8> = (1..=10).collect();
    let mut image = BaseImage::from_raw(1, 2, ColorData::RGB8, 3, data).unwrap();
    assert_eq!(image.rows().collect::<Vec<_>>(), [[1, 2, 3], [4, 5, 6]]);
    assert_eq!(image.rows_mut().len(), 2);
    image.reverse_v();
    assert_eq!(image.data(), [4, 5, 6, 1, 2, 3, 7, 8, 9, 10]);

    let data: Vec<u8> = (1..=10).collect();
    let mut image = BaseImage::from_raw(1, 1, ColorData::ARGB8, 4, data).unwrap();
    assert_eq!(image.color_rows().unwrap().len(), 1);
    for row in image.color_rows_mut().unwrap() {
        row.fill(rgba(0, 0, 0, 0));
    }
    assert_eq!(image.data(), [0, 0, 0, 0, 5, 6, 7, 8, 9, 10]);
}

/// 期待値は、`GetPixelSoftImage_Unsafe_ARGB8`のビット位置から求めた色。
#[test]
fn 各行を色のスライスで読む() {
    // 4の倍数でないピッチでも読める。
    for (color_data, pitch) in [
        (ColorData::ARGB8, 8),
        (ColorData::ARGB8, 9),
        (ColorData::XRGB8, 12),
    ] {
        let image = padded(2, 3, color_data, pitch);
        let expected = [
            [rgba(3, 2, 1, 4), rgba(7, 6, 5, 8)],
            [rgba(11, 10, 9, 12), rgba(15, 14, 13, 16)],
            [rgba(19, 18, 17, 20), rgba(23, 22, 21, 24)],
        ];
        let rows = image.color_rows().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows.collect::<Vec<_>>(), expected);
        let last = image.color_rows().unwrap().next_back();
        assert_eq!(last, Some(expected[2].as_slice()));

        let part = image.derivation(Rect::new(1, 1, 2, 3)).unwrap();
        let rows: Vec<_> = part.color_rows().unwrap().collect();
        assert_eq!(rows, [[expected[1][1]], [expected[2][1]]]);
    }
}

/// 期待値は、`DrawPixelSoftImage_Unsafe_ARGB8`のビット位置から求めたバイト列。
#[test]
fn 各行を色のスライスで書く() {
    for color_data in [ColorData::ARGB8, ColorData::XRGB8] {
        let mut image = padded(2, 2, color_data, 9);
        let mut rows: Vec<_> = image.color_rows_mut().unwrap().collect();
        assert_eq!(rows.len(), 2);
        rows[0][1] = rgba(0x12, 0xb4, 0x5e, 0x80);
        rows[1][0] = rgba(0xff, 0, 0x7f, 0);
        let expected = [
            [1, 2, 3, 4, 0x5e, 0xb4, 0x12, 0x80, 0xee].as_slice(),
            &[0x7f, 0, 0xff, 0, 13, 14, 15, 16],
        ];
        assert_eq!(image.data(), expected.concat());
        // XRGB8では、使わないビットの値によらず不透明になる。
        let has_alpha = color_data.has_alpha();
        let alphas = if has_alpha { [0x80, 0] } else { [255; 2] };
        assert_eq!(image.get_pixel(1, 0).unwrap().a, alphas[0]);
        assert_eq!(image.get_pixel(0, 1).unwrap().a, alphas[1]);

        let mut part = image.derivation_mut(Rect::new(1, 0, 2, 2)).unwrap();
        for row in part.color_rows_mut().unwrap() {
            row.fill(rgba(9, 8, 7, 6));
        }
        let expected = [
            [1, 2, 3, 4, 7, 8, 9, 6, 0xee].as_slice(),
            &[0x7f, 0, 0xff, 0, 7, 8, 9, 6],
        ];
        assert_eq!(image.data(), expected.concat());
    }
}

#[test]
fn 並びの違う形式を色のスライスにできない() {
    let others = ALL_FORMATS
        .into_iter()
        .filter(|&format| format != ColorData::ARGB8 && format != ColorData::XRGB8);
    for color_data in others.chain([channels(4, ChannelType::U8), channels(1, ChannelType::F32)]) {
        let mut image = BaseImage::new(2, 2, color_data).unwrap();
        let error = image.color_rows().err();
        assert_eq!(error, Some(ImageError::UnsupportedFormat), "{color_data:?}");
        let error = image.color_rows_mut().err();
        assert_eq!(error, Some(ImageError::UnsupportedFormat), "{color_data:?}");
    }
}

#[test]
fn 画素の形式を変える() {
    // 2×3の、余白がある24ビットのイメージ。
    let mut image = padded(2, 3, ColorData::RGB8, 7);
    image.convert_color_data(ColorData::ARGB8).unwrap();
    assert_eq!(image.color_data(), ColorData::ARGB8);
    assert_eq!((image.width(), image.height()), (2, 3));
    let expected = [
        0xff03_0201,
        0xff06_0504,
        0xff09_0807,
        0xff0c_0b0a,
        0xff0f_0e0d,
        0xff12_1110,
    ];
    assert_eq!(argb_pixels(&image), expected);

    // 使わないビットは1になる。
    let mut image = argb_image(1, &[0x1234_5678]);
    image.convert_color_data(ColorData::XRGB8).unwrap();
    assert_eq!(image.color_data(), ColorData::XRGB8);
    assert_eq!(pixel_bytes(&image), [0x78, 0x56, 0x34, 0xff]);

    // パレットと小数の形式から変える。
    for (color_data, expected) in [
        (ColorData::PAL8, 0xff04_0506),
        (ColorData::PAL8_ALPHA, 0x4604_0506),
    ] {
        let mut image = pixel_image(color_data, &[9]);
        image.set_palette(9, rgba(4, 5, 6, 70)).unwrap();
        image.convert_color_data(ColorData::ARGB8).unwrap();
        assert_eq!(image.color_data(), ColorData::ARGB8);
        assert_eq!(argb_pixels(&image), [expected]);
    }
    let mut image = BaseImage::new(1, 1, ColorData::ARGBF32).unwrap();
    image.set_pixel(0, 0, rgba(4, 5, 6, 70)).unwrap();
    image.convert_color_data(ColorData::ARGB8).unwrap();
    assert_eq!(argb_pixels(&image), [0x4604_0506]);

    // 赤だけの色に最も近いのは、赤が最大の番号7。
    let mut image = argb_image(1, &[0xffff_0000]);
    image.convert_color_data(ColorData::PAL8).unwrap();
    assert_eq!(image.palette(), Some(&Palette::default()));
    assert_eq!(image.get_pixel_pal_code(0, 0), Ok(7));

    // 同じ形式なら、余白も残る。
    let mut image = padded(2, 3, ColorData::RGB8, 7);
    let before = image.data().to_vec();
    image.convert_color_data(ColorData::RGB8).unwrap();
    assert_eq!((image.pitch(), image.data()), (7, before.as_slice()));
}

#[test]
fn パレットを変えずにアルファの使用を切り替える() {
    let mut image = BaseImage::from_raw(3, 1, ColorData::PAL8, 3, vec![5, 9, 5]).unwrap();
    image.set_palette(5, rgba(1, 2, 3, 0)).unwrap();
    // 4と同じ色でも、番号は変わらない。
    image.set_palette(4, rgba(1, 2, 3, 0)).unwrap();
    image.set_palette(9, rgba(4, 5, 6, 70)).unwrap();
    let opaque = [0xff01_0203, 0xff04_0506, 0xff01_0203];
    assert_eq!(argb_pixels(&image), opaque);

    image.convert_color_data(ColorData::PAL8_ALPHA).unwrap();
    assert_eq!(image.color_data(), ColorData::PAL8_ALPHA);
    assert_eq!((image.pitch(), image.data()), (3, [5, 9, 5].as_slice()));
    assert_eq!(argb_pixels(&image), opaque);

    image.set_palette(9, rgba(4, 5, 6, 70)).unwrap();
    // すでにアルファを使っていれば、パレットのアルファも変わらない。
    image.convert_color_data(ColorData::PAL8_ALPHA).unwrap();
    assert_eq!(image.get_palette(9), Ok(rgba(4, 5, 6, 70)));
    image.convert_color_data(ColorData::PAL8).unwrap();
    assert_eq!(image.color_data(), ColorData::PAL8);
    assert_eq!(image.data(), [5, 9, 5]);
    assert_eq!(argb_pixels(&image), opaque);
    assert_eq!(image.get_palette(9), Ok(rgba(4, 5, 6, 70)));
}

#[test]
fn 別のスレッドで使える() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<BaseImage>();
    assert_send_sync::<PackedFormat>();
    assert_send_sync::<ImageError>();
}
