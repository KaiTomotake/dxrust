//! 転送、形式の変換、αブレンドの試験。

mod common;

use common::{argb_image, argb_pixels, pixel_bytes, pixel_image, rgba};
use dxrust_core::{
    AlphaSource,
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorMatchBltOptions,
    ColorU8,
    ImageError,
    PackedFormat,
    Palette,
    Rect,
    ShavedMode,
};

fn channels(channel_num: u8, channel_type: ChannelType) -> ColorData {
    ChannelFormat::new(channel_num, channel_type)
        .unwrap()
        .into()
}

/// `src`の画素を`color_data`の形式に変換したバイト列。
fn convert(src: &BaseImage, color_data: ColorData) -> Vec<u8> {
    let mut dest = BaseImage::new(1, 1, color_data).unwrap();
    src.blt(&mut dest, 0, 0);
    pixel_bytes(&dest).to_vec()
}

fn f32_bytes(values: [f32; 4]) -> Vec<u8> {
    values.map(f32::to_le_bytes).concat()
}

fn u16_bytes(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// `GraphColorMatchBltVer2`の汎用の経路の式。
///
/// 幅を減らすときは右シフト、増やすときは`(値 << 差) + 値 * (2^差 - 1) / 最大値`。
fn reference_width(value: u32, from: u32, to: u32) -> u32 {
    if from >= to {
        value >> (from - to)
    } else {
        (value << (to - from)) + value * ((1 << (to - from)) - 1) / ((1 << from) - 1)
    }
}

/// 整数に詰めた形式の、成分ごとの位置と幅。赤、緑、青、アルファの順。
type Layout = [(u32, u32); 4];

const PACKED: [(ColorData, usize, Layout); 12] = [
    (ColorData::XRGB8, 4, [(16, 8), (8, 8), (0, 8), (0, 0)]),
    (ColorData::ARGB8, 4, [(16, 8), (8, 8), (0, 8), (24, 8)]),
    (ColorData::RGBA8, 4, [(24, 8), (16, 8), (8, 8), (0, 8)]),
    (ColorData::ABGR8, 4, [(0, 8), (8, 8), (16, 8), (24, 8)]),
    (ColorData::BGRA8, 4, [(8, 8), (16, 8), (24, 8), (0, 8)]),
    (ColorData::RGB8, 3, [(16, 8), (8, 8), (0, 8), (0, 0)]),
    (ColorData::BGR8, 3, [(0, 8), (8, 8), (16, 8), (0, 0)]),
    (ColorData::ARGB4, 2, [(8, 4), (4, 4), (0, 4), (12, 4)]),
    (ColorData::A1R5G5B5, 2, [(10, 5), (5, 5), (0, 5), (15, 1)]),
    (ColorData::X1R5G5B5, 2, [(10, 5), (5, 5), (0, 5), (0, 0)]),
    (ColorData::R5G5B5A1, 2, [(11, 5), (6, 5), (1, 5), (0, 1)]),
    (ColorData::R5G6B5, 2, [(11, 5), (5, 6), (0, 5), (0, 0)]),
];

#[test]
fn 整数に詰めた全形式の相互変換が原典の式と一致する() {
    let codes = [
        0x0000_0000,
        0xffff_ffff,
        0x1234_5678,
        0x9abc_def0,
        0x8001_7ffe,
        0x5aa5_c33c,
        0x0f0f_84a7,
    ];
    for (src_format, src_bytes, src_layout) in PACKED {
        for (dest_format, dest_bytes, dest_layout) in PACKED {
            if src_format == dest_format {
                continue;
            }
            for code in codes {
                let src = pixel_image(src_format, &u32::to_le_bytes(code)[..src_bytes]);
                let mut used = 0;
                let mut expected = 0;
                for ((shift, width), (dest_shift, dest_width)) in
                    src_layout.into_iter().zip(dest_layout)
                {
                    if dest_width == 0 {
                        continue;
                    }
                    let max = (1 << dest_width) - 1;
                    let value = if width == 0 {
                        max
                    } else {
                        let value = (code >> shift) & ((1 << width) - 1);
                        reference_width(value, width, dest_width)
                    };
                    expected |= value << dest_shift;
                    used |= max << dest_shift;
                }
                // 使わないビットは1になる。
                let expected = (expected | !used).to_le_bytes();
                assert_eq!(
                    convert(&src, dest_format),
                    expected[..dest_bytes],
                    "{src_format:?} -> {dest_format:?} {code:#010x}"
                );
            }
        }
    }
}

#[test]
fn 整数に詰めた形式を小数と16ビットの整数に変換する() {
    // アルファ8、赤1、緑11、青5
    let src = pixel_image(ColorData::ARGB4, &[0xb5, 0x81]);
    assert_eq!(
        convert(&src, ColorData::ARGBF32),
        f32_bytes([1.0 / 15.0, 11.0 / 15.0, 5.0 / 15.0, 8.0 / 15.0])
    );
    // 値 * 65535 / 15 = 値 * 4369
    assert_eq!(
        convert(&src, channels(4, ChannelType::U16)),
        u16_bytes(&[4369, 48059, 21845, 34952])
    );
    // アルファがなければ1.0にする。赤31、緑0、青0
    let src = pixel_image(ColorData::R5G6B5, &[0x00, 0xf8]);
    assert_eq!(
        convert(&src, ColorData::ARGBF32),
        f32_bytes([1.0, 0.0, 0.0, 1.0])
    );
    assert_eq!(
        convert(&src, ColorData::ARGBF16),
        u16_bytes(&[0x3c00, 0, 0, 0x3c00])
    );
}

#[test]
fn 小数を整数に変換する() {
    let src = pixel_image(ColorData::ARGBF32, &f32_bytes([2.0, 0.5, -1.0, 0.999]));
    // 0.5 * 255 = 127、0.999 * 255 = 254
    assert_eq!(convert(&src, ColorData::ARGB8), [0, 127, 255, 254]);
    // 8ビットの値を5、6ビットにする。127 >> 2 = 31
    assert_eq!(
        convert(&src, ColorData::R5G6B5),
        ((0b11111_u16 << 11) | (0b011111 << 5)).to_le_bytes()
    );
    // 0.5 * 65535 = 32767、0.999 * 65535 = 65469
    assert_eq!(
        convert(&src, channels(4, ChannelType::U16)),
        u16_bytes(&[65535, 32767, 0, 65469])
    );
}

#[test]
fn 小数どうしは範囲外の値も保つ() {
    let src = pixel_image(ColorData::ARGBF32, &f32_bytes([2.0, 0.5, -1.0, 0.1]));
    assert_eq!(
        convert(&src, ColorData::ARGBF16),
        u16_bytes(&[0x4000, 0x3800, 0xbc00, 0x2e66])
    );
    let src = pixel_image(ColorData::ARGBF16, &u16_bytes(&[0x4000, 0x3800, 0xbc00, 1]));
    assert_eq!(
        convert(&src, ColorData::ARGBF32),
        f32_bytes([2.0, 0.5, -1.0, 2f32.powi(-24)])
    );
}

#[test]
fn 十六ビットの整数を変換する() {
    let src = pixel_image(
        channels(4, ChannelType::U16),
        &u16_bytes(&[0xffff, 0x12ff, 0x8000, 0x00ff]),
    );
    // 上位の8ビットを使う。
    assert_eq!(convert(&src, ColorData::ARGB8), [0x80, 0x12, 0xff, 0]);
    assert_eq!(
        convert(&src, ColorData::ARGBF32),
        f32_bytes([
            1.0,
            f32::from(0x12ff_u16) / 65535.0,
            f32::from(0x8000_u16) / 65535.0,
            f32::from(0x00ff_u16) / 65535.0,
        ])
    );
}

#[test]
fn 成分の数が違う形式では最大値で補う() {
    let src = pixel_image(
        channels(2, ChannelType::F32),
        &f32_bytes([0.25, 0.5, 0.0, 0.0])[..8],
    );
    assert_eq!(
        convert(&src, ColorData::ARGBF32),
        f32_bytes([0.25, 0.5, 1.0, 1.0])
    );
    let src = pixel_image(channels(1, ChannelType::U8), &[7]);
    assert_eq!(convert(&src, ColorData::ARGB8), [255, 255, 7, 255]);
    // 減る成分は捨てる。
    let src = pixel_image(ColorData::ARGB8, &[1, 2, 3, 4]);
    assert_eq!(convert(&src, channels(2, ChannelType::U8)), [3, 2]);
}

#[test]
fn パレットから変換する() {
    let mut src = pixel_image(ColorData::PAL8, &[9]);
    src.set_palette(9, rgba(0x12, 0xb4, 0x5e, 0x80)).unwrap();
    // アルファを使わない形式は、不透明になる。
    assert_eq!(convert(&src, ColorData::ARGB8), [0x5e, 0xb4, 0x12, 255]);
    assert_eq!(
        convert(&src, ColorData::R5G6B5),
        ((0b00010_u16 << 11) | (0b101101 << 5) | 0b01011).to_le_bytes()
    );
    let mut src = pixel_image(ColorData::PAL8_ALPHA, &[9]);
    src.set_palette(9, rgba(0x12, 0xb4, 0x5e, 0x80)).unwrap();
    assert_eq!(convert(&src, ColorData::ARGB8), [0x5e, 0xb4, 0x12, 0x80]);
    assert_eq!(
        convert(&src, ColorData::ARGBF32),
        f32_bytes([18.0 / 255.0, 180.0 / 255.0, 94.0 / 255.0, 128.0 / 255.0])
    );
}

#[test]
fn パレットへの転送では最も近い色を選ぶ() {
    let mut dest = BaseImage::new(1, 1, ColorData::PAL8).unwrap();
    *dest.palette_mut().unwrap() = Palette::gray();
    // 5ビットの16は、8ビットで131になる。
    let src = pixel_image(
        ColorData::A1R5G5B5,
        &0b0_10000_10000_10000_u16.to_le_bytes(),
    );
    src.blt(&mut dest, 0, 0);
    assert_eq!(dest.get_pixel_pal_code(0, 0), Ok(131));
    let src = pixel_image(ColorData::RGB8, &[60, 60, 60]);
    src.blt(&mut dest, 0, 0);
    assert_eq!(dest.get_pixel_pal_code(0, 0), Ok(60));

    // パレットが違えば、番号ではなく色を合わせる。
    let mut src = pixel_image(ColorData::PAL8, &[3]);
    src.set_palette(3, rgba(77, 77, 77, 255)).unwrap();
    src.blt(&mut dest, 0, 0);
    assert_eq!(dest.get_pixel_pal_code(0, 0), Ok(77));
    let options = ColorMatchBltOptions {
        keep_pal_code: true,
        ..Default::default()
    };
    src.color_match_blt(src.rect(), &mut dest, 0, 0, &options)
        .unwrap();
    assert_eq!(dest.get_pixel_pal_code(0, 0), Ok(3));

    // パレットが同じなら、同じ色が複数あっても番号を保つ。
    let mut palette = Palette::gray();
    palette[200] = palette[5];
    *src.palette_mut().unwrap() = palette.clone();
    *dest.palette_mut().unwrap() = palette;
    src.set_pixel_pal_code(0, 0, 200).unwrap();
    src.blt(&mut dest, 0, 0);
    assert_eq!(dest.get_pixel_pal_code(0, 0), Ok(200));
}

#[test]
fn 番号を保つ設定はパレットがない形式に影響しない() {
    let mut src = pixel_image(ColorData::PAL8, &[3]);
    src.set_palette(3, rgba(1, 2, 3, 255)).unwrap();
    let mut dest = BaseImage::new(1, 1, ColorData::ARGB8).unwrap();
    let options = ColorMatchBltOptions {
        keep_pal_code: true,
        ..Default::default()
    };
    src.color_match_blt(src.rect(), &mut dest, 0, 0, &options)
        .unwrap();
    assert_eq!(dest.get_pixel(0, 0), Ok(rgba(1, 2, 3, 255)));
}

/// 左上から順に1、2、3、…の値を持つイメージ。
fn numbered(width: u32, height: u32) -> BaseImage {
    argb_image(width, &(1..=width * height).collect::<Vec<_>>())
}

/// 転送元の座標から、転送先の画素を1つずつ求める。
fn reference_blt(
    src: &BaseImage,
    rect: Rect,
    dest: &BaseImage,
    (x, y): (i32, i32),
    reverse: bool,
) -> Vec<u32> {
    let width = dest.width() as i32;
    let mut pixels = argb_pixels(dest);
    for src_y in rect.top..rect.bottom {
        for src_x in rect.left..rect.right {
            let column = if reverse {
                rect.right - 1 - src_x
            } else {
                src_x - rect.left
            };
            let (dest_x, dest_y) = (x + column, y + src_y - rect.top);
            if let (Ok(color), Ok(_)) =
                (src.get_pixel(src_x, src_y), dest.get_pixel(dest_x, dest_y))
            {
                pixels[(dest_y * width + dest_x) as usize] = color.to_argb();
            }
        }
    }
    pixels
}

#[test]
fn はみ出した部分を切り抜いて転送する() {
    let src = numbered(4, 3);
    let base = argb_image(5, &[0; 20]);
    let rects = [
        Rect::new(0, 0, 4, 3),
        Rect::new(1, 1, 3, 2),
        Rect::new(-2, -1, 3, 2),
        Rect::new(2, 1, 9, 8),
        Rect::new(-3, -3, 9, 9),
        Rect::new(4, 0, 6, 3),
        Rect::new(2, 2, 2, 3),
        Rect::new(3, 2, 1, 1),
    ];
    for rect in rects {
        for x in -6..7 {
            for y in -5..6 {
                for reverse in [false, true] {
                    let expected = reference_blt(&src, rect, &base, (x, y), reverse);
                    let mut dest = base.clone();
                    let options = ColorMatchBltOptions {
                        reverse,
                        ..Default::default()
                    };
                    src.color_match_blt(rect, &mut dest, x, y, &options)
                        .unwrap();
                    assert_eq!(
                        argb_pixels(&dest),
                        expected,
                        "{rect:?} ({x}, {y}) {reverse}"
                    );
                    if !reverse {
                        let mut dest = base.clone();
                        src.blt_rect(rect, &mut dest, x, y);
                        assert_eq!(argb_pixels(&dest), expected, "{rect:?} ({x}, {y})");
                    }
                }
            }
        }
    }
}

#[test]
fn 全体を転送する() {
    let src = numbered(2, 2);
    let mut dest = argb_image(3, &[0; 9]);
    src.blt(&mut dest, 1, 1);
    assert_eq!(argb_pixels(&dest), [0, 0, 0, 0, 1, 2, 0, 3, 4]);
    src.blt(&mut dest, -1, -1);
    assert_eq!(argb_pixels(&dest), [4, 0, 0, 0, 1, 2, 0, 3, 4]);
}

#[test]
fn 極端な座標でもあふれない() {
    let src = numbered(2, 2);
    let (min, max) = (i32::MIN, i32::MAX);
    let whole = Rect::new(min, min, max, max);
    for reverse in [false, true] {
        let options = ColorMatchBltOptions {
            reverse,
            ..Default::default()
        };
        for (rect, x, y) in [
            (whole, max, max),
            (whole, 0, 0),
            (src.rect(), min, min),
            (src.rect(), max, max),
            (Rect::new(max, max, min, min), 0, 0),
        ] {
            let mut dest = argb_image(2, &[0; 4]);
            src.color_match_blt(rect, &mut dest, x, y, &options)
                .unwrap();
            assert_eq!(argb_pixels(&dest), [0; 4], "{rect:?} ({x}, {y}) {reverse}");
        }
    }
    // 転送元の矩形の左上が、転送先の同じ座標に重なる。
    let mut dest = argb_image(2, &[0; 4]);
    src.blt_rect(whole, &mut dest, min, min);
    assert_eq!(argb_pixels(&dest), [1, 2, 3, 4]);
}

#[test]
fn 同じ形式ではバイト列をそのまま転送し余白を変えない() {
    // 使わないビットも保つ。
    let src = pixel_image(ColorData::XRGB8, &[1, 2, 3, 0x5a]);
    let mut dest = BaseImage::new(1, 1, ColorData::XRGB8).unwrap();
    src.blt(&mut dest, 0, 0);
    assert_eq!(dest.data(), [1, 2, 3, 0x5a]);

    let src = BaseImage::from_raw(1, 2, ColorData::RGB8, 5, vec![1, 2, 3, 9, 9, 4, 5, 6]).unwrap();
    let mut dest = BaseImage::new(2, 2, ColorData::RGB8).unwrap();
    src.blt(&mut dest, 1, 0);
    assert_eq!(
        dest.data(),
        [0, 0, 0, 1, 2, 3, 0, 0, 0, 0, 0, 4, 5, 6, 0, 0]
    );
}

#[test]
fn 透過色の画素を転送しない() {
    let src = argb_image(4, &[0xff10_2030, 0xff10_2031, 0x0010_2030, 0xff00_0000]);
    let mut dest = argb_image(4, &[7; 4]);
    src.blt_with_trans_color(src.rect(), &mut dest, 0, 0, rgba(0x10, 0x20, 0x30, 255));
    // アルファも一致する画素だけを飛ばす。
    assert_eq!(
        argb_pixels(&dest),
        [7, 0xff10_2031, 0x0010_2030, 0xff00_0000]
    );
    let mut dest = argb_image(2, &[7; 2]);
    let rect = Rect::new(1, 0, 4, 1);
    src.blt_with_trans_color(rect, &mut dest, -1, 0, rgba(0, 0, 0, 255));
    assert_eq!(argb_pixels(&dest), [0x0010_2030, 7]);
}

#[test]
fn 透過色を転送元の精度で比べる() {
    let skipped = |src: &BaseImage, color: ColorU8| {
        let mut dest = argb_image(1, &[7]);
        src.blt_with_trans_color(src.rect(), &mut dest, 0, 0, color);
        argb_pixels(&dest) == [7]
    };
    // 赤2、緑45、青11。
    let src = pixel_image(
        ColorData::R5G6B5,
        &((0b00010_u16 << 11) | (0b101101 << 5) | 0b01011).to_le_bytes(),
    );
    // 0x10から0x17は、どれも5ビットで2になる。アルファは比べない。
    assert!(skipped(&src, rgba(0x10, 0xb4, 0x58, 0)));
    assert!(skipped(&src, rgba(0x17, 0xb7, 0x5f, 255)));
    assert!(!skipped(&src, rgba(0x18, 0xb4, 0x58, 255)));
    assert!(!skipped(&src, rgba(0x10, 0xb8, 0x58, 255)));
    assert!(!skipped(&src, rgba(0x10, 0xb4, 0x60, 255)));

    // 使わないビットは比べない。
    let src = pixel_image(ColorData::XRGB8, &[3, 2, 1, 0]);
    assert!(skipped(&src, rgba(1, 2, 3, 200)));
    assert!(!skipped(&src, rgba(1, 2, 4, 200)));

    // パレットでは、番号ではなく色で比べる。
    let mut src = pixel_image(ColorData::PAL8, &[5]);
    src.set_palette(5, rgba(1, 2, 3, 4)).unwrap();
    assert!(skipped(&src, rgba(1, 2, 3, 200)));
    assert!(!skipped(&src, rgba(0, 0, 5, 4)));

    let mut src = pixel_image(ColorData::PAL8_ALPHA, &[5]);
    src.set_palette(5, rgba(1, 2, 3, 4)).unwrap();
    assert!(skipped(&src, rgba(1, 2, 3, 4)));
    assert!(!skipped(&src, rgba(1, 2, 3, 5)));

    let src = pixel_image(ColorData::ARGBF32, &f32_bytes([0.5, 1.5, -1.0, 1.0]));
    assert!(skipped(&src, rgba(127, 255, 0, 255)));
    assert!(!skipped(&src, rgba(128, 255, 0, 255)));
}

/// `BltBaseImageWithAlphaBlend`の式。符号なしの32ビットの計算も再現する。
fn reference_blend(src: u32, dest: u32, opacity: u32, has_alpha: bool) -> u32 {
    let byte = |pixel: u32, index: u32| (pixel >> (index * 8)) & 0xff;
    let src_alpha = match (has_alpha, opacity) {
        (true, 255) => byte(src, 3),
        (true, _) => byte(src, 3) * opacity / 256,
        (false, _) => opacity,
    };
    if src_alpha == 0 {
        return dest;
    }
    if src_alpha == 255 {
        return src | 0xff00_0000;
    }
    let result = (256 - byte(dest, 3)) * src_alpha / 256 + byte(dest, 3);
    let rate = src_alpha * 256 / result;
    let color = (0..3).fold(0, |color, index| {
        let difference = byte(src, index).wrapping_sub(byte(dest, index));
        let value = (rate.wrapping_mul(difference) / 256).wrapping_add(byte(dest, index)) & 0xff;
        color | (value << (index * 8))
    });
    color | (result << 24)
}

#[test]
fn アルファブレンドが原典の式と一致する() {
    let levels: [u32; 9] = [0, 1, 2, 63, 127, 128, 200, 254, 255];
    let colors: [u32; 3] = [0x00ff_8001, 0x0000_10fe, 0x007f_00ff];
    for src_format in [ColorData::ARGB8, ColorData::XRGB8] {
        for src_alpha in levels {
            for dest_alpha in levels {
                for (src, dest) in colors.into_iter().zip(colors.into_iter().skip(1)) {
                    let (src, dest) = (src | (src_alpha << 24), dest | (dest_alpha << 24));
                    for (src, dest) in [(src, dest), (dest, src)] {
                        for opacity in levels {
                            let src_image = pixel_image(src_format, &src.to_le_bytes());
                            let mut image = argb_image(1, &[dest]);
                            let rect = Rect::new(0, 0, 1, 1);
                            src_image
                                .blt_with_alpha_blend(rect, &mut image, 0, 0, opacity as u8)
                                .unwrap();
                            let has_alpha = src_format == ColorData::ARGB8;
                            let expected = reference_blend(src, dest, opacity, has_alpha);
                            assert_eq!(
                                argb_pixels(&image),
                                [expected],
                                "{src:#010x} {dest:#010x} {opacity}"
                            );
                        }
                    }
                }
            }
        }
    }
}

/// 期待値は、原典の式を手で計算した。
#[test]
fn アルファブレンドの代表的な値() {
    let blend = |src: &BaseImage, opacity| {
        let mut dest = argb_image(1, &[0xff00_64c8]);
        src.blt_with_alpha_blend(src.rect(), &mut dest, 0, 0, opacity)
            .unwrap();
        argb_pixels(&dest)[0]
    };
    // 結果のアルファは(256 - 255) * 128 / 256 + 255 = 255、比率は128 * 256 / 255 = 128。
    // 赤は128 * 255 / 256 = 127、緑は変わらず100、青は200 - 128 * 200 / 256 = 100。
    let src = argb_image(1, &[0x80ff_6400]);
    assert_eq!(blend(&src, 255), 0xff7f_6464);
    assert_eq!(blend(&src, 0), 0xff00_64c8);
    // 4ビットの形式。アルファ136、赤255、緑0、青0。比率は136 * 256 / 255 = 136。
    // 赤は136 * 255 / 256 = 135、緑は100 - 53.125を切り下げて46、青は200 - 106.25を切り下げて93。
    let src = pixel_image(ColorData::ARGB4, &[0x00, 0x8f]);
    assert_eq!(blend(&src, 255), 0xff87_2e5d);
    // 並びが違う32ビットの形式と、アルファがない16ビットの形式。
    let src = pixel_image(ColorData::ABGR8, &[0xff, 0x64, 0x00, 0x80]);
    assert_eq!(blend(&src, 255), 0xff7f_6464);
    let src = pixel_image(ColorData::R5G6B5, &[0x00, 0xf8]);
    assert_eq!(blend(&src, 255), 0xffff_0000);
}

#[test]
fn アルファブレンドも切り抜く() {
    let src = argb_image(2, &[0xff00_0001, 0xff00_0002, 0xff00_0003, 0xff00_0004]);
    let mut dest = argb_image(2, &[0; 4]);
    src.blt_with_alpha_blend(Rect::new(-1, 0, 2, 2), &mut dest, 0, -1, 255)
        .unwrap();
    assert_eq!(argb_pixels(&dest), [0, 0xff00_0003, 0, 0]);
    let mut dest = argb_image(2, &[0; 4]);
    src.blt_with_alpha_blend(src.rect(), &mut dest, 2, 0, 255)
        .unwrap();
    assert_eq!(argb_pixels(&dest), [0; 4]);
}

#[test]
fn アルファブレンドはargb8以外に転送できない() {
    let src = argb_image(1, &[0xffff_ffff]);
    for color_data in [
        ColorData::XRGB8,
        ColorData::ABGR8,
        ColorData::ARGB4,
        ColorData::PAL8_ALPHA,
        ColorData::ARGBF32,
    ] {
        let mut dest = BaseImage::new(1, 1, color_data).unwrap();
        // 不透明度が0でも、形式を確かめる。
        for opacity in [0, 255] {
            let result = src.blt_with_alpha_blend(src.rect(), &mut dest, 0, 0, opacity);
            assert_eq!(result, Err(ImageError::UnsupportedFormat));
        }
        assert!(dest.data().iter().all(|&byte| byte == 0));
    }
}

/// `src`の全体を、`options`に従って同じ大きさの`color_data`のイメージに転送する。
fn color_match(
    src: &BaseImage,
    color_data: ColorData,
    options: &ColorMatchBltOptions<'_>,
) -> BaseImage {
    let mut dest = BaseImage::new(src.width(), src.height(), color_data).unwrap();
    src.color_match_blt(src.rect(), &mut dest, 0, 0, options)
        .unwrap();
    dest
}

#[test]
fn アルファをマスクから取る() {
    let src = argb_image(3, &[0x0000_0001, 0x0000_0002, 0x0000_0003]);
    // 赤の成分だけを使う。
    let mask = argb_image(4, &[0xff10_ffff, 0x0020_0000, 0x0030_0000, 0]);
    let mask = mask.as_image_ref();
    let mut options = ColorMatchBltOptions {
        alpha: AlphaSource::Mask(&mask),
        ..Default::default()
    };
    let dest = color_match(&src, ColorData::ARGB8, &options);
    assert_eq!(argb_pixels(&dest), [0x1000_0001, 0x2000_0002, 0x3000_0003]);

    // マスクは、転送先ではなく転送元の座標で読む。
    options.reverse = true;
    let dest = color_match(&src, ColorData::ARGB8, &options);
    assert_eq!(argb_pixels(&dest), [0x3000_0003, 0x2000_0002, 0x1000_0001]);
    let mut dest = argb_image(1, &[0]);
    options.reverse = false;
    src.color_match_blt(Rect::new(1, 0, 3, 1), &mut dest, -1, 0, &options)
        .unwrap();
    assert_eq!(argb_pixels(&dest), [0x3000_0003]);

    // パレットのマスク。
    let mut mask = BaseImage::new(3, 1, ColorData::PAL8).unwrap();
    *mask.palette_mut().unwrap() = Palette::gray();
    mask.data_mut()[..3].copy_from_slice(&[0, 0x80, 0xff]);
    let mask = mask.as_image_ref();
    options.alpha = AlphaSource::Mask(&mask);
    let dest = color_match(&src, ColorData::ARGB4, &options);
    let alphas = [0, 1, 2].map(|x| dest.get_pixel(x, 0).unwrap().a);
    assert_eq!(alphas, [0, 0x88, 0xff]);
}

#[test]
fn 小さいマスクを拒否する() {
    let src = numbered(3, 2);
    for (width, height) in [(2, 2), (3, 1)] {
        let mask = BaseImage::new(width, height, ColorData::ARGB8).unwrap();
        let mask = mask.as_image_ref();
        let options = ColorMatchBltOptions {
            alpha: AlphaSource::Mask(&mask),
            ..Default::default()
        };
        let mut dest = argb_image(3, &[7; 6]);
        let result = src.color_match_blt(src.rect(), &mut dest, 0, 0, &options);
        assert_eq!(result, Err(ImageError::AlphaMaskTooSmall));
        assert_eq!(argb_pixels(&dest), [7; 6]);
        // 転送する範囲を覆っていればよい。
        let rect = Rect::new(0, 0, width as i32, height as i32);
        let result = src.color_match_blt(rect, &mut dest, 0, 0, &options);
        assert_eq!(result, Ok(()));
        let result = src.color_match_blt(src.rect(), &mut dest, 3, 0, &options);
        assert_eq!(result, Ok(()));
    }
}

#[test]
fn アルファを赤から取る() {
    let src = argb_image(2, &[0xff12_3456, 0x0080_0000]);
    let options = ColorMatchBltOptions {
        alpha: AlphaSource::Red,
        ..Default::default()
    };
    let dest = color_match(&src, ColorData::ARGB8, &options);
    assert_eq!(argb_pixels(&dest), [0x1212_3456, 0x8080_0000]);
    // ビット幅が違っても、最大値は最大値になる。
    let src = pixel_image(ColorData::R5G6B5, &[0x00, 0xf8]);
    let dest = color_match(&src, ColorData::ARGB8, &options);
    assert_eq!(argb_pixels(&dest), [0xffff_0000]);
}

#[test]
fn 透過色からアルファを作る() {
    let src = argb_image(3, &[0x8010_2030, 0x0010_2031, 0x0010_2030]);
    let options = ColorMatchBltOptions {
        alpha: AlphaSource::TransColor(rgba(0x10, 0x20, 0x30, 77)),
        ..Default::default()
    };
    let dest = color_match(&src, ColorData::ARGB8, &options);
    // 色は残し、アルファだけを0か最大にする。
    assert_eq!(argb_pixels(&dest), [0x0010_2030, 0xff10_2031, 0x0010_2030]);
    let dest = color_match(&src, ColorData::A1R5G5B5, &options);
    let alphas = [0, 1, 2].map(|x| dest.get_pixel(x, 0).unwrap().a);
    assert_eq!(alphas, [0, 255, 0]);
}

#[test]
fn アルファだけを転送する() {
    let src = argb_image(2, &[0x80ff_ffff, 0xffff_ffff]);
    let options = ColorMatchBltOptions {
        alpha_only: true,
        ..Default::default()
    };
    for (color_data, expected) in [
        (ColorData::ARGB8, [0x8000_0000, 0xff00_0000]),
        (ColorData::ARGBF32, [0x8000_0000, 0xff00_0000]),
        (ColorData::ARGB4, [0x8800_0000, 0xff00_0000]),
    ] {
        let dest = color_match(&src, color_data, &options);
        assert_eq!(argb_pixels(&dest), expected, "{color_data:?}");
    }
}

#[test]
fn 反転と透過色を組み合わせる() {
    let src = argb_image(3, &[1, 2, 3]);
    let options = ColorMatchBltOptions {
        trans_color: Some(ColorU8::from_argb(2)),
        reverse: true,
        ..Default::default()
    };
    let mut dest = argb_image(3, &[7; 3]);
    src.color_match_blt(src.rect(), &mut dest, 0, 0, &options)
        .unwrap();
    assert_eq!(argb_pixels(&dest), [3, 7, 1]);
}

/// 赤の5ビットの値を、左上から順に返す。
fn red5(image: &BaseImage) -> Vec<u16> {
    image
        .data()
        .as_chunks()
        .0
        .iter()
        .map(|&pixel| u16::from_le_bytes(pixel) >> 11)
        .collect()
}

#[test]
fn ディザリングで切り上げる画素を選ぶ() {
    // 赤は8 * 16 + 4で、5ビットにすると16になり、4が余る。しきい値は8 * 表の値 / 16。
    // 余りがしきい値を超えるのは、表の値が7以下のとき。
    let src = argb_image(4, &[0xff84_0000; 16]);
    let options = ColorMatchBltOptions {
        shaved_mode: ShavedMode::Dither,
        ..Default::default()
    };
    let dest = color_match(&src, ColorData::R5G6B5, &options);
    // 表は0、8、2、10 / 12、4、14、6 / 3、11、1、9 / 15、7、13、5
    #[rustfmt::skip]
    let expected = [
        17, 16, 17, 16,
        16, 17, 16, 17,
        17, 16, 17, 16,
        16, 17, 16, 17,
    ];
    assert_eq!(red5(&dest), expected);

    // 余りが1なら、しきい値が0になる表の値0と1だけ。余りが0なら、切り上げない。
    let src = argb_image(4, &[0xff81_0000; 16]);
    let dest = color_match(&src, ColorData::R5G6B5, &options);
    let raised: Vec<usize> = (0..16).filter(|&i| red5(&dest)[i] == 17).collect();
    assert_eq!(raised, [0, 10]);
    let src = argb_image(4, &[0xff80_0000; 16]);
    let dest = color_match(&src, ColorData::R5G6B5, &options);
    assert_eq!(red5(&dest), [16; 16]);
    // 最大値は超えない。
    let src = argb_image(4, &[0xffff_ffff; 16]);
    let dest = color_match(&src, ColorData::R5G6B5, &options);
    assert_eq!(dest.data(), [0xff; 32]);
}

#[test]
fn ディザリングの模様は4画素ごとに繰り返す() {
    let src = argb_image(6, &[0xff81_0000; 36]);
    let options = ColorMatchBltOptions {
        shaved_mode: ShavedMode::Dither,
        ..Default::default()
    };
    let dest = color_match(&src, ColorData::R5G6B5, &options);
    let raised: Vec<usize> = (0..36).filter(|&i| red5(&dest)[i] == 17).collect();
    // 行と列を4で割った余りが、(0, 0)か(2, 2)の画素。
    assert_eq!(raised, [0, 4, 14, 24, 28]);
}

#[test]
fn 誤差拡散で余りを次の画素に渡す() {
    // 赤の余りは3ずつたまり、7を超えたところで切り上げて、8を引く。
    let src = argb_image(3, &[0xff83_0000; 9]);
    let options = ColorMatchBltOptions {
        shaved_mode: ShavedMode::Diffuse,
        ..Default::default()
    };
    let dest = color_match(&src, ColorData::R5G6B5, &options);
    // 累計は3、6、9→1、4、7、10→2、5、8→0、3。行が変わっても引き継ぐ。
    let rows: Vec<u16> = (0..3)
        .flat_map(|y| {
            let row = &dest.data()[y * dest.pitch()..];
            (0..3).map(move |x| u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]) >> 11)
        })
        .collect();
    assert_eq!(rows, [16, 16, 17, 16, 16, 17, 16, 17, 16]);
    let src = argb_image(2, &[0xffff_ffff; 4]);
    let dest = color_match(&src, ColorData::R5G6B5, &options);
    assert_eq!(dest.data(), [0xff; 8]);
}

#[test]
fn 劣化の緩和は成分ごとに独立している() {
    // 赤の余りは7、緑の余りは0、青の余りは4。緑は2ビットしか減らない。
    let src = argb_image(2, &[0xff07_0404, 0xff07_0404]);
    let options = ColorMatchBltOptions {
        shaved_mode: ShavedMode::Diffuse,
        ..Default::default()
    };
    let dest = color_match(&src, ColorData::R5G6B5, &options);
    // 2画素目で、赤は14→切り上げ、青は8→切り上げ。
    assert_eq!(
        dest.data(),
        u16_bytes(&[
            (0b000001 << 5),
            ((0b00001 << 11) | (0b000001 << 5) | 0b00001)
        ])
    );
    // アルファも減らす。7 + 7で切り上げる。
    let src = argb_image(3, &[0x0700_0000; 3]);
    let dest = color_match(&src, ColorData::ARGB4, &options);
    assert_eq!(&dest.data()[..6], u16_bytes(&[0, 0, 0x1000]));
}

#[test]
fn 幅が減らない形式では劣化の緩和が働かない() {
    let src = pixel_image(
        ColorData::R5G6B5,
        &((0b00010_u16 << 11) | (0b101101 << 5) | 0b01011).to_le_bytes(),
    );
    for shaved_mode in [ShavedMode::Dither, ShavedMode::Diffuse] {
        let options = ColorMatchBltOptions {
            shaved_mode,
            ..Default::default()
        };
        let dest = color_match(&src, ColorData::ARGB8, &options);
        assert_eq!(argb_pixels(&dest), [0xff10_b65a]);
        // 小数は、8ビットに切り捨ててから減らす。0.508 * 255 = 129.54で、余りは1。
        let src = pixel_image(ColorData::ARGBF32, &f32_bytes([0.508, 0.0, 0.0, 1.0]));
        let dest = color_match(&src, ColorData::R5G6B5, &options);
        let expected = if shaved_mode == ShavedMode::Dither {
            17
        } else {
            16
        };
        assert_eq!(red5(&dest)[0], expected);
    }
}

#[test]
fn 独自の形式に変換する() {
    let a2r10g10b10 =
        PackedFormat::new(32, 0x3ff0_0000, 0x000f_fc00, 0x0000_03ff, 0xc000_0000).unwrap();
    // 0.5 * 65535 = 32767を10ビットに切り捨てて511。
    let src = pixel_image(ColorData::ARGBF32, &f32_bytes([0.5, 1.0, 0.0, 1.0]));
    let expected: u32 = (3 << 30) | (511 << 20) | (1023 << 10);
    assert_eq!(convert(&src, a2r10g10b10.into()), expected.to_le_bytes());
}

/// 原典の`DitherTable`。
const DITHER_TABLE: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

#[test]
fn ディザリングの表が原典と一致する() {
    let options = ColorMatchBltOptions {
        shaved_mode: ShavedMode::Dither,
        ..Default::default()
    };
    // 4ビット減らすので、余りは0から15、しきい値は表の値そのものになる。
    for rest in 0..16 {
        let src = argb_image(4, &[0xff80_0000 | (rest << 16); 16]);
        let dest = color_match(&src, ColorData::ARGB4, &options);
        for (y, row) in (0..).zip(DITHER_TABLE) {
            for (x, threshold) in (0..).zip(row) {
                let expected = if rest > threshold { 9 * 17 } else { 8 * 17 };
                let color = dest.get_pixel(x, y).unwrap();
                assert_eq!(color, rgba(expected, 0, 0, 255), "{rest} ({x}, {y})");
            }
        }
    }
}

#[test]
fn ディザリングの模様は転送した範囲の左上から始まる() {
    let options = ColorMatchBltOptions {
        shaved_mode: ShavedMode::Dither,
        ..Default::default()
    };
    // 余りが1なので、表の値が0になる、4×4の模様の左上だけを切り上げる。
    let src = argb_image(6, &[0xff81_0000; 36]);
    let raised = |rect, x, y| {
        let mut dest = BaseImage::new(6, 6, ColorData::ARGB4).unwrap();
        src.color_match_blt(rect, &mut dest, x, y, &options)
            .unwrap();
        (0..6)
            .flat_map(|y| (0..6).map(move |x| (x, y)))
            .filter(|&(x, y)| dest.get_pixel(x, y).unwrap().r == 9 * 17)
            .collect::<Vec<_>>()
    };
    assert_eq!(raised(Rect::new(1, 2, 5, 6), 2, 1), [(2, 1)]);
    // 切り抜いた後の左上から始まる。
    assert_eq!(raised(Rect::new(-1, 0, 3, 3), 0, -1), [(1, 0)]);
}

#[test]
fn マスクの大きさを切り抜いた後の範囲で確かめる() {
    let mask = argb_image(2, &[0x0010_0000, 0x0020_0000]);
    let mask = mask.as_image_ref();
    let src = argb_image(3, &[1, 2, 3]);
    let transfer = |rect, x, reverse| {
        let options = ColorMatchBltOptions {
            alpha: AlphaSource::Mask(&mask),
            reverse,
            ..Default::default()
        };
        let mut dest = argb_image(1, &[7]);
        src.color_match_blt(rect, &mut dest, x, 0, &options)
            .map(|()| argb_pixels(&dest)[0])
            .inspect_err(|_| assert_eq!(argb_pixels(&dest), [7]))
    };
    let error = Err(ImageError::AlphaMaskTooSmall);
    // 反転すると、転送先の左端には転送元の右端が来る。
    assert_eq!(transfer(src.rect(), 0, true), error);
    assert_eq!(transfer(src.rect(), -1, true), Ok(0x2000_0002));
    assert_eq!(transfer(src.rect(), -2, true), Ok(0x1000_0001));
    assert_eq!(transfer(src.rect(), 0, false), Ok(0x1000_0001));
    assert_eq!(transfer(src.rect(), -2, false), error);
    // 転送する幅がマスクより小さくても、位置が外にあれば足りない。
    assert_eq!(transfer(Rect::new(2, 0, 3, 1), 0, false), error);
    assert_eq!(transfer(Rect::new(1, 0, 2, 1), 0, false), Ok(0x2000_0002));

    let mask = argb_image(1, &[0x0010_0000, 0x0020_0000]);
    let mask = mask.as_image_ref();
    let options = ColorMatchBltOptions {
        alpha: AlphaSource::Mask(&mask),
        ..Default::default()
    };
    let src = argb_image(1, &[1, 2, 3]);
    let mut dest = argb_image(1, &[7]);
    let result = src.color_match_blt(Rect::new(0, 2, 1, 3), &mut dest, 0, 0, &options);
    assert_eq!(result, Err(ImageError::AlphaMaskTooSmall));
    assert_eq!(argb_pixels(&dest), [7]);
    let result = src.color_match_blt(Rect::new(0, 1, 1, 2), &mut dest, 0, 0, &options);
    assert_eq!(result, Ok(()));
    assert_eq!(argb_pixels(&dest), [0x2000_0002]);
}

#[test]
fn 番号を保つ設定ではアルファの設定を無視する() {
    let mut src = BaseImage::new(2, 1, ColorData::PAL8).unwrap();
    src.set_palette(3, rgba(77, 77, 77, 255)).unwrap();
    src.set_pixel_pal_code(0, 0, 3).unwrap();
    src.set_pixel_pal_code(1, 0, 200).unwrap();
    // 小さいマスクも、使わないので問題にならない。
    let mask = argb_image(1, &[0]);
    let mask = mask.as_image_ref();
    for alpha in [
        AlphaSource::Red,
        AlphaSource::Mask(&mask),
        AlphaSource::TransColor(rgba(77, 77, 77, 255)),
    ] {
        let options = ColorMatchBltOptions {
            alpha,
            alpha_only: true,
            keep_pal_code: true,
            ..Default::default()
        };
        let dest = color_match(&src, ColorData::PAL8_ALPHA, &options);
        assert_eq!(dest.data(), [3, 200, 0, 0], "{alpha:?}");
    }
}

#[test]
fn 十六ビットの整数は上位の8ビットで透過色と比べる() {
    let src = pixel_image(
        channels(4, ChannelType::U16),
        &u16_bytes(&[0x12ff, 0xb400, 0x5e01, 0x8009]),
    );
    for (color, skipped) in [
        (rgba(0x12, 0xb4, 0x5e, 0x80), true),
        (rgba(0x13, 0xb4, 0x5e, 0x80), false),
        (rgba(0x12, 0xb4, 0x5e, 0x81), false),
    ] {
        let mut dest = argb_image(1, &[7]);
        src.blt_with_trans_color(src.rect(), &mut dest, 0, 0, color);
        let expected = if skipped { 7 } else { 0x8012_b45e };
        assert_eq!(argb_pixels(&dest), [expected], "{color:?}");
    }
}

#[test]
fn 十六ビットの整数は8ビットに切り捨ててから劣化を緩和する() {
    let options = ColorMatchBltOptions {
        shaved_mode: ShavedMode::Dither,
        ..Default::default()
    };
    // 0x10ffは8ビットで0x10になり、5ビットへの余りは0。0x11ffは余りが1になる。
    for (red, expected) in [(0x10ff, 2), (0x11ff, 3)] {
        let src = pixel_image(
            channels(4, ChannelType::U16),
            &u16_bytes(&[red, 0, 0, 0xffff]),
        );
        let dest = color_match(&src, ColorData::R5G6B5, &options);
        assert_eq!(red5(&dest)[0], expected, "{red:#x}");
    }
}
