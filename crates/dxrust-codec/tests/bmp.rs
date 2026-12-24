//! BMP形式の試験。

mod common;

use common::{
    argb_pixels,
    assert_invalid_data,
    assert_invalid_size,
    assert_no_panic,
    assert_truncated,
    assert_unsupported,
    base_image,
    dwords,
    load,
};
use dxrust_codec::image::{
    ImageFileError,
    bmp::{BitmapInfo, BmpHeader, encode, load_dib},
    image_size,
};
use dxrust_core::{BaseImage, ColorData, ColorU8, PackedFormat, Palette, Rect};

const RGB: u32 = 0;
const RLE8: u32 = 1;
const RLE4: u32 = 2;
const BITFIELDS: u32 = 3;

/// BMPファイルの内容。`extra`は、`BITMAPINFOHEADER`の後から画素までのデータ。
struct Bmp<'a> {
    size: (i32, i32),
    bits: u16,
    compression: u32,
    color_count: u32,
    header_size: u32,
    extra: &'a [u8],
    pixels: &'a [u8],
}

impl Default for Bmp<'_> {
    fn default() -> Self {
        Self {
            size: (1, 1),
            bits: 24,
            compression: RGB,
            color_count: 0,
            header_size: 40,
            extra: &[],
            pixels: &[],
        }
    }
}

impl Bmp<'_> {
    fn build(&self) -> Vec<u8> {
        let offset = 54 + self.extra.len() as u32;
        let size = offset + self.pixels.len() as u32;
        let mut data = b"BM".to_vec();
        data.extend(dwords(&[
            size,
            0,
            offset,
            self.header_size,
            self.size.0 as u32,
            self.size.1 as u32,
            1 | u32::from(self.bits) << 16,
            self.compression,
            0,
            0,
            0,
            self.color_count,
            0,
        ]));
        data.extend(self.extra);
        data.extend(self.pixels);
        data
    }
}

/// 青、緑、赤、予約の順のパレット。予約は、不透明度として使わない値にする。
const PALETTE: [u32; 4] = [0x0011_2233, 0x0044_5566, 0x7f77_8899, 0xffaa_bbcc];
const COLORS: [u32; 4] = [0xff11_2233, 0xff44_5566, 0xff77_8899, 0xffaa_bbcc];

#[test]
fn フルカラーを下の行から読む() {
    // 1行は9バイトで、余白を入れて12バイト。
    let pixels = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 0xee, 0xee, 0xee, //
        11, 12, 13, 14, 15, 16, 17, 18, 19, 0xee, 0xee, 0xee,
    ];
    let mut bmp = Bmp {
        size: (3, 2),
        pixels: &pixels,
        ..Default::default()
    };
    let image = base_image(&bmp.build());
    assert_eq!(image.color_data(), ColorData::RGB8);
    let upper = [0xff0d_0c0b, 0xff10_0f0e, 0xff13_1211];
    let lower = [0xff03_0201, 0xff06_0504, 0xff09_0807];
    assert_eq!(argb_pixels(&image), [upper, lower].concat());
    // 最後の行の余白はなくてもよい。
    assert_truncated(&bmp.build(), 2, 54 + 21);
    assert_no_panic(&bmp.build());

    // 高さが負なら、上の行から並ぶ。
    bmp.size = (3, -2);
    let image = base_image(&bmp.build());
    assert_eq!(argb_pixels(&image), [lower, upper].concat());
}

#[test]
fn 画素のデータの位置に従う() {
    let mut data = Bmp {
        pixels: &[9, 9, 9, 9, 1, 2, 3, 0],
        ..Default::default()
    }
    .build();
    data[10] += 4;
    assert_eq!(argb_pixels(&base_image(&data)), [0xff03_0201]);
    // ヘッダーと重なる位置は、不正とする。
    data[10] = 53;
    assert_invalid_data(&data);
    data[10..14].fill(0xff);
    let error = load(&data).unwrap_err();
    assert!(matches!(error, ImageFileError::Truncated { format: "BMP" }));
}

#[test]
fn 高さが1のとき上下を保つ() {
    let bmp = Bmp {
        size: (2, 1),
        bits: 32,
        pixels: &dwords(&[0x1122_3344, 0x5566_7788]),
        ..Default::default()
    };
    let image = base_image(&bmp.build());
    // 32ビットの形式は、上位の8ビットを不透明度とする。
    assert_eq!(image.color_data(), ColorData::ARGB8);
    assert_eq!(argb_pixels(&image), [0x1122_3344, 0x5566_7788]);
}

#[test]
fn ハイカラーを読む() {
    // 奇数の幅では、行の終わりに2バイトの余白がある。
    let pixels = dwords(&[0x03e0_7c00, 0xeeee_001f, 0x8000_7fff, 0xeeee_4210]);
    let bmp = Bmp {
        size: (3, -2),
        bits: 16,
        pixels: &pixels,
        ..Default::default()
    };
    let image = base_image(&bmp.build());
    assert_eq!(image.color_data(), ColorData::X1R5G5B5);
    // 16 * 255 / 31 = 131。
    let expected = [
        0xffff_0000,
        0xff00_ff00,
        0xff00_00ff,
        0xffff_ffff,
        0xff00_0000,
        0xff83_8383,
    ];
    assert_eq!(argb_pixels(&image), expected);
}

#[test]
fn 色のマスクに従う() {
    let load = |bits, header_size, masks: &[u32], pixel| {
        let image = base_image(
            &Bmp {
                bits,
                compression: BITFIELDS,
                header_size,
                extra: &dwords(masks),
                pixels: &dwords(&[pixel]),
                ..Default::default()
            }
            .build(),
        );
        (image.color_data(), argb_pixels(&image)[0])
    };
    // 1は、5ビットで255 / 31 = 8、6ビットで255 / 63 = 4になる。
    let r5g6b5 = [0xf800, 0x7e0, 0x1f];
    assert_eq!(
        load(16, 40, &r5g6b5, 0xf821),
        (ColorData::R5G6B5, 0xffff_0408)
    );
    let xrgb8 = [0xff_0000, 0xff00, 0xff];
    assert_eq!(
        load(32, 40, &xrgb8, 0x0011_2233),
        (ColorData::XRGB8, 0xff11_2233)
    );
    let rgba8 = [0xff00_0000, 0xff_0000, 0xff00];
    let format = PackedFormat::new(32, rgba8[0], rgba8[1], rgba8[2], 0).unwrap();
    assert_eq!(
        load(32, 40, &rgba8, 0x1122_3344),
        (format.into(), 0xff11_2233)
    );
    // アルファのマスクがあるのは、大きさが56バイト以上のヘッダーだけ。108と124は、BITMAPV4HEADERとBITMAPV5HEADER。
    let mut argb8 = vec![0xff_0000, 0xff00, 0xff, 0xff00_0000];
    for header_size in [56, 108, 124] {
        argb8.resize((header_size as usize - 40) / 4, 0);
        assert_eq!(
            load(32, header_size, &argb8, 0x1122_3344),
            (ColorData::ARGB8, 0x1122_3344)
        );
    }
    assert_eq!(
        load(32, 52, &xrgb8, 0x1122_3344),
        (ColorData::XRGB8, 0xff22_3344)
    );

    for masks in [
        [0xff, 0xff, 0xff],
        [0xf0f0, 0x0f00, 0xf],
        [0x1f_0000, 0x7e0, 0x1f],
    ] {
        assert_invalid_data(
            &Bmp {
                bits: 16,
                compression: BITFIELDS,
                extra: &dwords(&masks),
                pixels: &[0; 4],
                ..Default::default()
            }
            .build(),
        );
    }
}

#[test]
fn パレットを使う形式を読む() {
    let load = |size, bits, extra: &[u32], pixels: &[u8], last_padding| {
        let data = Bmp {
            size,
            bits,
            color_count: extra.len() as u32,
            extra: &dwords(extra),
            pixels,
            ..Default::default()
        }
        .build();
        assert_truncated(&data, 2, data.len() - last_padding);
        assert_no_panic(&data);
        let image = base_image(&data);
        assert_eq!(image.color_data(), ColorData::PAL8);
        image
    };
    // 1ビット。上位のビットが左になる。10画素で2バイトを使い、2バイトは余白。
    let image = load(
        (10, 1),
        1,
        &PALETTE[..2],
        &[0b1100_0101, 0b0100_0000, 0, 0],
        2,
    );
    let [a, b, c, d] = COLORS;
    assert_eq!(argb_pixels(&image), [b, b, a, a, a, b, a, b, a, b]);
    // 4ビット。上位の4ビットが左になる。
    let image = load(
        (3, -2),
        4,
        &PALETTE,
        &[0x01, 0x20, 0, 0, 0x32, 0x10, 0, 0],
        2,
    );
    assert_eq!(argb_pixels(&image), [a, b, c, d, c, b]);
    // 8ビット。
    let image = load((3, 2), 8, &PALETTE, &[0, 1, 2, 0, 3, 2, 1, 0], 1);
    assert_eq!(argb_pixels(&image), [d, c, b, a, b, c]);
    assert_eq!(image.get_palette(3).unwrap().to_argb(), d);
    // ファイルにない番号の色は黒になる。
    assert_eq!(image.get_palette(4).unwrap().to_argb(), 0xff00_0000);
}

#[test]
fn パレットの色数を求める() {
    // 色数が0なら、ビット数で表せる最大になる。
    let mut colors = [0; 16];
    colors[..4].copy_from_slice(&PALETTE);
    colors[15] = 0x0012_3456;
    let bmp = Bmp {
        size: (2, 1),
        bits: 4,
        extra: &dwords(&colors),
        pixels: &[0x3f, 0, 0, 0],
        ..Default::default()
    };
    assert_eq!(
        argb_pixels(&base_image(&bmp.build())),
        [COLORS[3], 0xff12_3456]
    );
    // 最大より大きい色数は、最大として扱う。
    let bmp = Bmp {
        color_count: u32::MAX,
        ..bmp
    };
    assert_eq!(
        argb_pixels(&base_image(&bmp.build())),
        [COLORS[3], 0xff12_3456]
    );
    // 色数が0でも、画素のデータと重なる部分は読まない。
    let bmp = Bmp {
        color_count: 0,
        extra: &dwords(&PALETTE),
        ..bmp
    };
    assert_eq!(
        argb_pixels(&base_image(&bmp.build())),
        [COLORS[3], 0xff00_0000]
    );
}

#[test]
fn os2のヘッダーを読む() {
    // BITMAPCOREHEADERでは、大きさが16ビットで、パレットが1色3バイトになる。
    let mut data = b"BM".to_vec();
    data.extend(dwords(&[0, 0, 26 + 6, 12]));
    for value in [3_u16, 2, 1, 1] {
        data.extend(value.to_le_bytes());
    }
    data.extend([0x33, 0x22, 0x11, 0x66, 0x55, 0x44]);
    data.extend([0b0100_0000, 0, 0, 0, 0b1010_0000, 0, 0, 0]);
    let [a, b, ..] = COLORS;
    assert_eq!(argb_pixels(&base_image(&data)), [b, a, b, a, b, a]);
    assert_truncated(&data, 2, data.len() - 3);
}

#[test]
fn os2のヘッダーの大きさは符号なしである() {
    let mut data = b"BM".to_vec();
    data.extend(dwords(&[0, 0, 26, 12, 40000 | 1 << 16, 1 | 24 << 16]));
    assert_eq!(image_size(&data, &[]).unwrap(), (40000, 1));
}

#[test]
fn パレットの位置はヘッダーの大きさに従う() {
    // BITMAPV5HEADERの、BITMAPINFOHEADERより後の84バイト。
    let mut extra = vec![0xee; 84];
    extra.extend(dwords(&PALETTE));
    let bmp = Bmp {
        size: (2, 1),
        bits: 8,
        color_count: 4,
        header_size: 124,
        extra: &extra,
        pixels: &[1, 3, 0, 0],
        ..Default::default()
    };
    assert_eq!(
        argb_pixels(&base_image(&bmp.build())),
        [COLORS[1], COLORS[3]]
    );
}

#[test]
fn 途中で終わるパレットの色は使わない() {
    // 2色目は、画素のデータと重なる。
    let bmp = Bmp {
        size: (2, 1),
        bits: 8,
        extra: &[0x33, 0x22, 0x11, 0, 0x66, 0x55],
        pixels: &[0, 1, 0x44, 0],
        ..Default::default()
    };
    assert_eq!(
        argb_pixels(&base_image(&bmp.build())),
        [COLORS[0], 0xff00_0000]
    );
}

/// `RLE`の画像の、パレット番号。書かれなかった画素は0になる。
fn rle_codes(bits: u16, size: (i32, i32), pixels: &[u8]) -> Vec<u8> {
    let image = base_image(&rle_bmp(bits, size, pixels));
    let rect = image.rect();
    (0..rect.bottom)
        .flat_map(|y| (0..rect.right).map(move |x| (x, y)))
        .map(|(x, y)| image.get_pixel_pal_code(x, y).unwrap())
        .collect()
}

fn rle_bmp(bits: u16, size: (i32, i32), pixels: &[u8]) -> Vec<u8> {
    Bmp {
        size,
        bits,
        compression: if bits == 8 { RLE8 } else { RLE4 },
        color_count: 4,
        extra: &dwords(&PALETTE),
        pixels,
        ..Default::default()
    }
    .build()
}

#[test]
fn rle8を読む() {
    let pixels = [
        3, 7, 1, 8, 0, 0, // 7 7 7 8、改行
        0, 3, 1, 2, 3, 0xee, 1, 4, 0, 0, // 1 2 3(余白が1バイト)4、改行
        1, 9, 0, 2, 1, 1, 1, 5, 0, 1, // 9、右に1と上に1移動、5、終わり
    ];
    let expected = [
        [0, 0, 5, 0], //
        [9, 0, 0, 0],
        [1, 2, 3, 4],
        [7, 7, 7, 8],
    ];
    assert_eq!(rle_codes(8, (4, 4), &pixels), expected.concat());
    let data = rle_bmp(8, (4, 4), &pixels);
    assert_truncated(&data, 2, data.len());
    assert_no_panic(&data);
    // 最後の行の後の、終わりの符号はなくてもよい。
    assert_eq!(rle_codes(8, (2, 1), &[2, 3, 0, 0]), [3, 3]);
}

#[test]
fn rle4を読む() {
    let pixels = [
        5, 0x12, 0, 0, // 1 2 1 2 1、改行
        0, 5, 0x34, 0x56, 0x70, 0xee, 0, 0, // 3 4 5 6 7(余白が1バイト)、改行
        0, 3, 0x89, 0xa0, 2, 0xbc, 0, 1, // 8 9 10、11 12、終わり
    ];
    let expected = [
        [8, 9, 10, 11, 12], //
        [3, 4, 5, 6, 7],
        [1, 2, 1, 2, 1],
    ];
    assert_eq!(rle_codes(4, (5, 3), &pixels), expected.concat());
    let data = rle_bmp(4, (5, 3), &pixels);
    assert_truncated(&data, 2, data.len());
    assert_no_panic(&data);
}

#[test]
fn rleの右端からはみ出す画素を捨てる() {
    // 幅を4の倍数に広げて圧縮したファイル。余白の画素は9。
    let pixels = [5, 1, 3, 9, 0, 0, 0, 8, 2, 3, 4, 5, 6, 9, 9, 9, 0, 1];
    let expected = [2, 3, 4, 5, 6, 1, 1, 1, 1, 1];
    assert_eq!(rle_codes(8, (5, 2), &pixels), expected);
    let pixels = [5, 0x12, 3, 0x99, 0, 0, 0, 8, 0x23, 0x45, 0x69, 0x99, 0, 1];
    let expected = [2, 3, 4, 5, 6, 1, 2, 1, 2, 1];
    assert_eq!(rle_codes(4, (5, 2), &pixels), expected);

    // 1つの符号の途中ではみ出しても、次の行には続かない。
    for (pixels, row) in [
        (&[5, 1, 0, 1][..], [1, 1, 1]),
        (&[2, 1, 4, 2, 1, 3, 0, 1], [1, 1, 2]),
        (&[0, 5, 1, 2, 3, 4, 5, 0, 0, 1], [1, 2, 3]),
        // 右端の外へ移動してから書く。
        (&[0, 2, 255, 0, 1, 1, 0, 1], [0, 0, 0]),
    ] {
        let expected = [[0; 3], row].concat();
        assert_eq!(rle_codes(8, (3, 2), pixels), expected, "{pixels:?}");
    }
    // 横の移動の量は符号なしなので、255は左への移動ではない。
    let pixels = [2, 7, 0, 2, 255, 0, 1, 9, 0, 1];
    assert_eq!(rle_codes(8, (3, 1), &pixels), [7, 7, 0]);
}

#[test]
fn rleの位置の移動と終わりの符号に従う() {
    // 終わりの符号の後のデータは読まない。
    assert_eq!(rle_codes(8, (1, 2), &[1, 7, 0, 1, 1, 9, 0, 1]), [0, 7]);
    // 上に2行移動する。
    let pixels = [0, 2, 0, 2, 1, 9, 0, 1];
    assert_eq!(rle_codes(8, (1, 3), &pixels), [9, 0, 0]);
    // 上端の外へ移動すると、終わりとみなす。量は符号なしなので、255は下への移動ではない。
    assert_eq!(rle_codes(8, (2, 1), &[1, 7, 0, 2, 0, 255]), [7, 0]);
    let pixels = [1, 7, 0, 0, 0, 2, 0, 255, 1, 9, 0, 1];
    assert_eq!(rle_codes(8, (1, 2), &pixels), [0, 7]);
    // 高さが負なら、上の行から並ぶ。
    let pixels = [1, 7, 0, 0, 1, 9, 0, 1];
    assert_eq!(rle_codes(8, (1, -2), &pixels), [7, 9]);
}

#[test]
fn 対応しない形式を拒否する() {
    for (bits, compression) in [
        (0, RGB),
        (2, RGB),
        (15, RGB),
        (64, RGB),
        (24, BITFIELDS),
        (8, BITFIELDS),
        (4, RLE8),
        (8, RLE4),
        (24, RLE8),
        // BI_JPEG、BI_PNG
        (0, 4),
        (0, 5),
        (24, u32::MAX),
    ] {
        assert_unsupported(
            &Bmp {
                bits,
                compression,
                extra: &[0; 1024],
                pixels: &[0; 64],
                ..Default::default()
            }
            .build(),
        );
    }
    for header_size in [0, 11, 13, 39] {
        assert_unsupported(
            &Bmp {
                header_size,
                pixels: &[0; 64],
                ..Default::default()
            }
            .build(),
        );
    }
}

#[test]
fn 不正な大きさを拒否する() {
    for size in [
        (0, 1),
        (1, 0),
        (i32::MAX, i32::MAX),
        (i32::MAX, i32::MIN),
        // 画素数の上限の2の28乗を、1行だけ超える。
        (1 << 14, (1 << 14) + 1),
    ] {
        assert_invalid_size(
            &Bmp {
                size,
                ..Default::default()
            }
            .build(),
        );
    }
    assert_invalid_data(
        &Bmp {
            size: (-1, 1),
            pixels: &[0; 4],
            ..Default::default()
        }
        .build(),
    );
    // 上限ちょうどは大きさとして正しく、データの不足が原因になる。
    let data = Bmp {
        size: (1 << 14, 1 << 14),
        ..Default::default()
    }
    .build();
    let error = load(&data).unwrap_err();
    assert!(matches!(error, ImageFileError::Truncated { .. }));
}

#[test]
fn bitmapinfoから読む() {
    let mut info = BitmapInfo {
        width: 1,
        height: 2,
        bit_count: 32,
        compression: RGB,
        masks: [0; 4],
        colors: &[],
        rgb32: PackedFormat::XRGB8,
    };
    let data = dwords(&[0x0001_0203, 0x0004_0506]);
    let image = BmpHeader::new(&info).unwrap().decode(&data).unwrap();
    assert_eq!(image.color_data(), ColorData::XRGB8);
    assert_eq!(argb_pixels(&image), [0xff04_0506, 0xff01_0203]);
    let error = BmpHeader::new(&info).unwrap().decode(&data[..7]);
    assert!(matches!(error, Err(ImageFileError::Truncated { .. })));

    // パレットの不透明度は使わない。
    info.bit_count = 8;
    let colors = [ColorU8::new(1, 2, 3, 4)];
    info.colors = &colors;
    let image = BmpHeader::new(&info).unwrap().decode(&[1, 0, 0, 0, 0]);
    let image = image.unwrap();
    assert_eq!(argb_pixels(&image), [0xff01_0203, 0xff00_0000]);
}

/// ファイルのヘッダーを除いた、ヘッダーとパレットの直後に画素が続くデータを読む。
/// 画素のデータの`last_padding`バイトの余白を除き、どこで切っても失敗することも確かめる。
#[track_caller]
fn dib(bmp: &Bmp<'_>, last_padding: usize) -> BaseImage {
    let file = bmp.build();
    let data = &file[14..];
    let required = data.len() - last_padding;
    for len in 0..required {
        let error = load_dib(&data[..len]).unwrap_err();
        assert_eq!(error, ImageFileError::Truncated { format: "BMP" }, "{len}");
    }
    // 後ろに余分なデータがあってもよい。
    let long = [data, &[0xee; 5]].concat();
    let image = load_dib(&data[..required]).unwrap();
    assert_eq!(argb_pixels(&load_dib(&long).unwrap()), argb_pixels(&image));
    image
}

#[test]
fn ファイルのヘッダーがないデータを読む() {
    let [a, b, c, d] = COLORS;
    // 24ビット。
    let color24 = Bmp {
        size: (1, 2),
        pixels: &[0x66, 0x55, 0x44, 0, 0x33, 0x22, 0x11, 0],
        ..Default::default()
    };
    let image = dib(&color24, 1);
    assert_eq!(image.color_data(), ColorData::RGB8);
    assert_eq!(argb_pixels(&image), [a, b]);
    // 表示用のパレットは読み飛ばす。
    let extra = dwords(&PALETTE[..3]);
    let bmp = Bmp {
        color_count: 3,
        extra: &extra,
        ..color24
    };
    assert_eq!(argb_pixels(&dib(&bmp, 1)), [a, b]);

    // 32ビット。上位の8ビットはアルファではない。
    let bmp = Bmp {
        bits: 32,
        pixels: &dwords(&[0x1122_3344]),
        ..Default::default()
    };
    let image = dib(&bmp, 0);
    assert_eq!(image.color_data(), ColorData::XRGB8);
    assert_eq!(argb_pixels(&image), [0xff22_3344]);

    // パレットの色数。0なら、ビット数で表せる最大になる。
    let mut colors = [0; 16];
    colors[..4].copy_from_slice(&PALETTE);
    let pixels = [0x01, 0x20, 0, 0, 0x32, 0x10, 0, 0];
    for (color_count, len) in [(4, 4), (0, 16), (16, 16), (17, 16), (u32::MAX, 16)] {
        let bmp = Bmp {
            size: (3, -2),
            bits: 4,
            color_count,
            extra: &dwords(&colors[..len]),
            pixels: &pixels,
            ..Default::default()
        };
        assert_eq!(argb_pixels(&dib(&bmp, 2)), [a, b, c, d, c, b]);
    }

    // `BITMAPINFOHEADER`では、マスクがヘッダーの後に続く。
    let r5g6b5 = [0xf800, 0x7e0, 0x1f];
    // さらに新しいヘッダーでは、マスクがヘッダーに含まれる。
    for header_size in [40, 52, 56, 108, 124] {
        let mut extra = r5g6b5.to_vec();
        extra.resize((header_size as usize - 40).max(12) / 4, 0);
        let extra = dwords(&extra);
        let bmp = Bmp {
            bits: 16,
            compression: BITFIELDS,
            header_size,
            extra: &extra,
            pixels: &[0x21, 0xf8, 0, 0],
            ..Default::default()
        };
        let image = dib(&bmp, 2);
        assert_eq!(image.color_data(), ColorData::R5G6B5, "{header_size}");
        assert_eq!(argb_pixels(&image), [0xffff_0408], "{header_size}");
    }

    // `BITMAPCOREHEADER`では、パレットが1色3バイトになる。
    let mut data = dwords(&[12, 3 | 1 << 16, 1 | 1 << 16]);
    data.extend([0x33, 0x22, 0x11, 0x66, 0x55, 0x44]);
    data.extend([0b0100_0000, 0, 0, 0]);
    assert_eq!(argb_pixels(&load_dib(&data).unwrap()), [a, b, a]);

    assert!(matches!(
        load_dib(&dwords(&[13; 20])),
        Err(ImageFileError::Unsupported { .. })
    ));
    // 色数が大きすぎても、あふれずに失敗する。
    let bmp = Bmp {
        color_count: u32::MAX,
        ..color24
    };
    assert_eq!(
        load_dib(&bmp.build()[14..]).unwrap_err(),
        ImageFileError::Truncated { format: "BMP" }
    );
}

#[test]
fn フルカラーで保存する() {
    // 行の間に余白があり、不透明度を持つイメージ。
    let pixels = [
        0x1122_3344,
        0x5566_7788,
        0xeeee_eeee,
        0x99aa_bbcc,
        0xddee_ff00,
        0xeeee_eeee,
    ];
    let image = BaseImage::from_raw(2, 2, ColorData::ARGB8, 12, dwords(&pixels)).unwrap();
    let expected = Bmp {
        size: (2, 2),
        pixels: &[
            0xcc, 0xbb, 0xaa, 0x00, 0xff, 0xee, 0, 0, //
            0x44, 0x33, 0x22, 0x88, 0x77, 0x66, 0, 0,
        ],
        ..Default::default()
    };
    assert_eq!(encode(&image).unwrap(), expected.build());
    // 切り出したイメージも保存できる。
    let part = image.derivation(Rect::new(1, 0, 2, 2)).unwrap();
    let expected = Bmp {
        size: (1, 2),
        pixels: &[0x00, 0xff, 0xee, 0, 0x88, 0x77, 0x66, 0],
        ..Default::default()
    };
    assert_eq!(encode(&part).unwrap(), expected.build());
}

#[test]
fn ハイカラーを24ビットで保存する() {
    // 最大の値が255になるように広げる。16 * 255 / 31 = 131。
    let data = [0xff, 0x7f, 0x10, 0x42];
    let image = BaseImage::from_raw(2, 1, ColorData::X1R5G5B5, 4, data.to_vec()).unwrap();
    let expected = Bmp {
        size: (2, 1),
        pixels: &[255, 255, 255, 131, 131, 131, 0, 0],
        ..Default::default()
    };
    assert_eq!(encode(&image).unwrap(), expected.build());
}

#[test]
fn パレットを保って保存する() {
    for color_data in [ColorData::PAL8, ColorData::PAL8_ALPHA] {
        let data = vec![0, 1, 2, 0xee, 255, 1, 0];
        let mut image = BaseImage::from_raw(3, 2, color_data, 4, data).unwrap();
        *image.palette_mut().unwrap() =
            Palette::new(std::array::from_fn(|i| ColorU8::new(i as u8, 1, 2, 3)));
        let palette: Vec<u32> = (0..256).map(|i| i << 16 | 0x0102).collect();
        let expected = Bmp {
            size: (3, 2),
            bits: 8,
            extra: &dwords(&palette),
            pixels: &[255, 1, 0, 0, 0, 1, 2, 0],
            ..Default::default()
        };
        let file = encode(&image).unwrap();
        assert_eq!(file, expected.build());
        let loaded = base_image(&file);
        assert_eq!(loaded.color_data(), ColorData::PAL8);
        assert_eq!(loaded.get_pixel(0, 1).unwrap().to_argb(), 0xffff_0102);
    }
}

#[test]
fn 指定したパレットのアルファは使わない() {
    let header = BmpHeader::new(&BitmapInfo {
        width: 1,
        height: 1,
        bit_count: 8,
        compression: RGB,
        masks: [0; 4],
        colors: &[ColorU8::new(1, 2, 3, 4)],
        rgb32: PackedFormat::XRGB8,
    })
    .unwrap();
    let image = header.decode(&[0; 4]).unwrap();
    assert_eq!(image.get_palette(0).unwrap().to_argb(), 0xff01_0203);
}

#[test]
fn 高さより後の行は保存しない() {
    let image = BaseImage::from_raw(1, 1, ColorData::PAL8, 4, vec![1; 12]).unwrap();
    // ヘッダー、パレット、1行。
    assert_eq!(encode(&image).unwrap().len(), 54 + 1024 + 4);
    let image = BaseImage::from_raw(1, 1, ColorData::RGB8, 4, vec![1; 12]).unwrap();
    assert_eq!(encode(&image).unwrap().len(), 54 + 4);
}
