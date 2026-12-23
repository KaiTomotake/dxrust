//! TGA形式の試験。

mod common;

use common::{
    argb_pixels,
    assert_invalid_data,
    assert_invalid_size,
    assert_no_panic,
    assert_truncated,
    base_image,
    dwords,
    load,
};
use dxrust_codec::image::ImageFileError;
use dxrust_core::ColorData;

/// TGAファイルの内容。
#[derive(Clone, Copy)]
struct Tga<'a> {
    image_type: u8,
    /// パレットの最初の番号と色数、1色のビット数。
    palette: Option<(u16, u16, u8)>,
    size: (u16, u16),
    bits: u8,
    descriptor: u8,
    /// ヘッダーの後のデータ。
    data: &'a [u8],
}

const TOP_DOWN: u8 = 0x20;
const RIGHT_TO_LEFT: u8 = 0x10;

impl Default for Tga<'_> {
    fn default() -> Self {
        Self {
            image_type: 2,
            palette: None,
            size: (1, 1),
            bits: 24,
            descriptor: TOP_DOWN,
            data: &[],
        }
    }
}

impl Tga<'_> {
    fn build(&self) -> Vec<u8> {
        let (first, count, bits) = self.palette.unwrap_or_default();
        let mut data = vec![0, self.palette.is_some().into(), self.image_type];
        for value in [first, count] {
            data.extend(value.to_le_bytes());
        }
        data.push(bits);
        for value in [0, 0, self.size.0, self.size.1] {
            data.extend(value.to_le_bytes());
        }
        data.extend([self.bits, self.descriptor]);
        data.extend(self.data);
        data
    }
}

#[test]
fn 並ぶ向きに従って読む() {
    let data: Vec<u8> = (1..=18).collect();
    let mut tga = Tga {
        size: (3, 2),
        data: &data,
        ..Default::default()
    };
    // ファイルに並ぶ順の画素。
    let [a, b, c, d, e, f] = [
        0xff03_0201,
        0xff06_0504,
        0xff09_0807,
        0xff0c_0b0a,
        0xff0f_0e0d,
        0xff12_1110,
    ];
    for (descriptor, expected) in [
        (TOP_DOWN, [a, b, c, d, e, f]),
        (0, [d, e, f, a, b, c]),
        (TOP_DOWN | RIGHT_TO_LEFT, [c, b, a, f, e, d]),
        (RIGHT_TO_LEFT, [f, e, d, c, b, a]),
        // アルファのビット数は使わない。
        (TOP_DOWN | 8, [a, b, c, d, e, f]),
    ] {
        tga.descriptor = descriptor;
        let image = base_image(&tga.build());
        assert_eq!(image.color_data(), ColorData::RGB8);
        assert_eq!(argb_pixels(&image), expected, "{descriptor:#x}");
    }
    assert_truncated(&tga.build(), 18, 18 + 18);
    assert_no_panic(&tga.build());
}

#[test]
fn 画素のビット数ごとに読む() {
    let tga = Tga {
        size: (2, 1),
        bits: 16,
        data: &[0x1f, 0x7c, 0xe0, 0x83],
        ..Default::default()
    };
    let image = base_image(&tga.build());
    assert_eq!(image.color_data(), ColorData::X1R5G5B5);
    assert_eq!(argb_pixels(&image), [0xffff_00ff, 0xff00_ff00]);

    let tga = Tga {
        bits: 32,
        data: &dwords(&[0x1122_3344, 0x0055_6677]),
        ..tga
    };
    let image = base_image(&tga.build());
    assert_eq!(image.color_data(), ColorData::ARGB8);
    assert_eq!(argb_pixels(&image), [0x1122_3344, 0x0055_6677]);
}

#[test]
fn 説明を読み飛ばす() {
    let mut data = Tga {
        data: b"\xee\xee\x01\x02\x03",
        ..Default::default()
    }
    .build();
    data[0] = 2;
    assert_eq!(argb_pixels(&base_image(&data)), [0xff03_0201]);
    assert_truncated(&data, 18, 18 + 5);
}

#[test]
fn パレットを使う形式を読む() {
    let palettes: [(u8, ColorData, Vec<u8>, [u32; 2]); 3] = [
        (
            16,
            ColorData::X1R5G5B5,
            vec![0, 0x7c, 0x1f, 0],
            [0xffff_0000, 0xff00_00ff],
        ),
        (
            24,
            ColorData::RGB8,
            vec![1, 2, 3, 4, 5, 6],
            [0xff03_0201, 0xff06_0504],
        ),
        (
            32,
            ColorData::ARGB8,
            dwords(&[0x1122_3344, 0x5566_7788]),
            [0x1122_3344, 0x5566_7788],
        ),
    ];
    for (bits, color_data, palette, [a, b]) in palettes {
        // 最初の番号は10。範囲の外の番号の画素は、全ての成分が0になる。
        let none = if bits == 32 { 0 } else { 0xff00_0000 };
        let data = [palette, vec![10, 11, 9, 12]].concat();
        let tga = Tga {
            image_type: 1,
            palette: Some((10, 2, bits)),
            size: (2, 2),
            bits: 8,
            data: &data,
            ..Default::default()
        };
        let image = base_image(&tga.build());
        assert_eq!(image.color_data(), color_data);
        assert_eq!(argb_pixels(&image), [a, b, none, none]);
        assert_truncated(&tga.build(), 18, 18 + data.len());
        assert_no_panic(&tga.build());
    }
}

#[test]
fn 使わないパレットを読み飛ばす() {
    let tga = Tga {
        palette: Some((0, 2, 16)),
        data: &[0xee, 0xee, 0xee, 0xee, 1, 2, 3],
        ..Default::default()
    };
    assert_eq!(argb_pixels(&base_image(&tga.build())), [0xff03_0201]);
}

#[test]
fn 連長圧縮を展開する() {
    // 同じ画素を3つ、違う画素を2つ、同じ画素を1つ。行をまたぐ符号も読める。
    let data = [0x82, 1, 2, 3, 0x01, 4, 5, 6, 7, 8, 9, 0x80, 10, 11, 12];
    let tga = Tga {
        image_type: 10,
        size: (2, 3),
        data: &data,
        ..Default::default()
    };
    let a = 0xff03_0201;
    let expected = [a, a, a, 0xff06_0504, 0xff09_0807, 0xff0c_0b0a];
    assert_eq!(argb_pixels(&base_image(&tga.build())), expected);
    assert_truncated(&tga.build(), 18, 18 + data.len());
    assert_no_panic(&tga.build());

    let palette = [1, 2, 3, 4, 5, 6];
    let data = [&palette[..], &[0x81, 1, 0x00, 0]].concat();
    let tga = Tga {
        image_type: 9,
        palette: Some((0, 2, 24)),
        size: (3, 1),
        bits: 8,
        data: &data,
        ..Default::default()
    };
    let expected = [0xff06_0504, 0xff06_0504, 0xff03_0201];
    assert_eq!(argb_pixels(&base_image(&tga.build())), expected);
    assert_truncated(&tga.build(), 18, 18 + data.len());
}

#[test]
fn 最も長い連長圧縮を展開する() {
    let raw: Vec<u8> = (0..128).collect();
    let data = [&[1, 2, 3][..], &[0xff, 0, 0x7f], &raw].concat();
    let tga = Tga {
        image_type: 9,
        palette: Some((0, 1, 24)),
        size: (256, 1),
        bits: 8,
        data: &data,
        ..Default::default()
    };
    let pixels = argb_pixels(&base_image(&tga.build()));
    assert!(pixels[..129].iter().all(|&pixel| pixel == 0xff03_0201));
    assert!(pixels[129..].iter().all(|&pixel| pixel == 0xff00_0000));
}

#[test]
fn 長すぎる連長圧縮を拒否する() {
    for data in [&[0x82, 1, 2, 3][..], &[0x02, 1, 2, 3, 4, 5, 6, 7, 8, 9]] {
        assert_invalid_data(
            &Tga {
                image_type: 10,
                size: (2, 1),
                data,
                ..Default::default()
            }
            .build(),
        );
    }
}

#[test]
fn 大きすぎる画像を拒否する() {
    for image_type in [2, 10] {
        let mut tga = Tga {
            image_type,
            size: (1 << 14, (1 << 14) + 1),
            ..Default::default()
        };
        assert_invalid_size(&tga.build());
        // 上限ちょうどは、データの不足が原因になる。
        tga.size.1 = 1 << 14;
        let error = load(&tga.build()).unwrap_err();
        assert!(matches!(error, ImageFileError::Truncated { format: "TGA" }));
    }
}

#[test]
fn tgaでないデータを判定する() {
    let valid = Tga {
        data: &[0; 64],
        ..Default::default()
    };
    load(&valid.build()).unwrap();
    // グレースケールと画像なしには、原典と同じく対応しない。
    for image_type in [0, 3, 4, 8, 11, 32, 255] {
        assert_unknown(
            &Tga {
                image_type,
                ..valid
            }
            .build(),
        );
    }
    for bits in [0, 8, 15, 64] {
        assert_unknown(&Tga { bits, ..valid }.build());
    }
    let indexed = Tga {
        image_type: 1,
        palette: Some((0, 1, 24)),
        bits: 8,
        ..valid
    };
    load(&indexed.build()).unwrap();
    for bits in [0, 16, 24] {
        assert_unknown(&Tga { bits, ..indexed }.build());
    }
    let palette = Some((0, 1, 15));
    assert_unknown(&Tga { palette, ..indexed }.build());
    for size in [(0, 1), (1, 0)] {
        assert_unknown(&Tga { size, ..valid }.build());
    }
    // 位置の指定と、パレットの有無を表す2以上の値。
    for (index, value) in [(1, 2), (8, 1), (11, 1)] {
        let mut data = valid.build();
        data[index] = value;
        assert_unknown(&data);
    }
}

#[track_caller]
fn assert_unknown(data: &[u8]) {
    let error = load(data).unwrap_err();
    assert!(matches!(error, ImageFileError::UnknownFormat), "{error:?}");
}

#[test]
fn 画像の説明が途中で終わるデータを拒否する() {
    let mut data = Tga {
        data: &[1, 2, 3],
        ..Default::default()
    }
    .build();
    // 説明の長さ。
    data[0] = 200;
    let error = load(&data).unwrap_err();
    assert!(matches!(error, ImageFileError::Truncated { format: "TGA" }));
}

#[test]
fn 最も短く圧縮した画像を読む() {
    // 1つの符号で表せる、最大の128画素を2つ。
    let tga = Tga {
        image_type: 10,
        size: (256, 1),
        data: &[255, 1, 2, 3, 255, 4, 5, 6],
        ..Default::default()
    };
    let expected = [[0xff03_0201; 128], [0xff06_0504; 128]].concat();
    assert_eq!(argb_pixels(&base_image(&tga.build())), expected);
}

#[test]
fn パレットの有無と画像の種類が合わない画像を読む() {
    // 使わない、15ビットのパレットを読み飛ばす。
    let tga = Tga {
        palette: Some((0, 1, 15)),
        data: &[9, 9, 1, 2, 3],
        ..Default::default()
    };
    assert_eq!(argb_pixels(&base_image(&tga.build())), [0xff03_0201]);
    // パレットがないという指定でも、番号で表す画像ではパレットを読む。
    let mut data = Tga {
        image_type: 1,
        palette: Some((0, 1, 24)),
        bits: 8,
        data: &[1, 2, 3, 0],
        ..Default::default()
    }
    .build();
    data[1] = 0;
    assert_eq!(argb_pixels(&base_image(&data)), [0xff03_0201]);
}
