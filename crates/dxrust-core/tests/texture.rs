//! 圧縮形式、ミップマップ、キューブマップの試験。

mod common;

use common::{argb_pixels, rgba};
use dxrust_core::{ColorData, CompressedFormat, ImageError, TextureFormat, TextureImage};

fn compressed(format: CompressedFormat, width: u32, height: u32, data: &[u8]) -> TextureImage {
    TextureImage::new(format.into(), width, height, 1, false, data.to_vec()).unwrap()
}

/// 1つのブロックを展開した、16画素の`0xAARRGGBB`。
fn decode(format: CompressedFormat, block: &[u8]) -> Vec<u32> {
    let image = compressed(format, 4, 4, block)
        .convert_normal_format(0, 0)
        .unwrap();
    assert_eq!(image.color_data(), ColorData::ARGB8);
    argb_pixels(&image)
}

/// 左上から順に、色の番号が0、1、2、3、3、2、1、0、0、0、0、0、3、3、3、3になる。
const COLOR_INDICES: [u8; 4] = [0b11_10_01_00, 0b00_01_10_11, 0b00_00_00_00, 0b11_11_11_11];
const INDEX_ORDER: [usize; 16] = [0, 1, 2, 3, 3, 2, 1, 0, 0, 0, 0, 0, 3, 3, 3, 3];

/// 2つの色(R5G6B5)と、色の番号からなるブロック。
fn color_block(first: u16, second: u16) -> [u8; 8] {
    let [a, b] = first.to_le_bytes();
    let [c, d] = second.to_le_bytes();
    let [e, f, g, h] = COLOR_INDICES;
    [a, b, c, d, e, f, g, h]
}

fn by_index(table: [u32; 4]) -> Vec<u32> {
    INDEX_ORDER.map(|index| table[index]).to_vec()
}

/// 番号0と1の色は、赤が8 * 255 / 31 = 65と0、緑が0と32 * 255 / 63 = 129、青が31で255と0。
const FIRST: u16 = (8 << 11) | 31;
const SECOND: u16 = 32 << 5;

#[test]
fn dxt1の4色を展開する() {
    // 番号2は(65 * 2 + 0) / 3 = 43、(0 + 129) / 3 = 43、(255 * 2) / 3 = 170。
    // 番号3は65 / 3 = 21、129 * 2 / 3 = 86、255 / 3 = 85。
    let expected = by_index([0xff41_00ff, 0xff00_8100, 0xff2b_2baa, 0xff15_5655]);
    let block = color_block(FIRST, SECOND);
    assert_eq!(decode(CompressedFormat::Dxt1, &block), expected);
}

#[test]
fn dxt1の透明を展開する() {
    // 番号2と3は平均で、(0 + 65) / 2 = 32、129 / 2 = 64、255 / 2 = 127。番号3は透明。
    let expected = by_index([0xff00_8100, 0xff41_00ff, 0xff20_407f, 0x0020_407f]);
    let block = color_block(SECOND, FIRST);
    assert_eq!(decode(CompressedFormat::Dxt1, &block), expected);
    // 2つの色が同じときも、透明を使う形式になる。
    let block = color_block(FIRST, FIRST);
    let expected = by_index([0xff41_00ff, 0xff41_00ff, 0xff41_00ff, 0x0041_00ff]);
    assert_eq!(decode(CompressedFormat::Dxt1, &block), expected);
}

/// 画素ごとのアルファが0、1、…、15になるブロック。
const EXPLICIT_ALPHA: [u8; 8] = [0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc, 0xfe];

#[test]
fn dxt3を展開する() {
    // 2つの色の大小によらず、常に4色になる。
    let block = [EXPLICIT_ALPHA, color_block(SECOND, FIRST)].concat();
    // 番号2は65 / 3 = 21、129 * 2 / 3 = 86、255 / 3 = 85。番号3は43、43、170。
    let colors = by_index([0x0000_8100, 0x0041_00ff, 0x0015_5655, 0x002b_2baa]);
    let expected: Vec<u32> = (0..)
        .zip(colors)
        .map(|(i, c)| c | ((i * 17) << 24))
        .collect();
    assert_eq!(decode(CompressedFormat::Dxt3, &block), expected);
}

/// 色の大小で透明を使うのは、DXT1だけ。
#[test]
fn dxt1以外は色の大小によらず4色になる() {
    let explicit = [0xff; 8];
    // 2つのアルファが255で、番号は全て0。
    let interpolated = [255, 255, 0, 0, 0, 0, 0, 0];
    let expected = by_index([0xff00_8100, 0xff41_00ff, 0xff15_5655, 0xff2b_2baa]);
    for (format, alpha) in [
        (CompressedFormat::Dxt2, explicit),
        (CompressedFormat::Dxt3, explicit),
        (CompressedFormat::Dxt4, interpolated),
        (CompressedFormat::Dxt5, interpolated),
    ] {
        let block = [alpha, color_block(SECOND, FIRST)].concat();
        assert_eq!(decode(format, &block), expected, "{format:?}");
    }
}

#[test]
fn dxt2はアルファを掛ける前の色に戻す() {
    // 全ての画素が番号0の色(赤65、緑0、青255)。
    let color = [FIRST.to_le_bytes(), SECOND.to_le_bytes(), [0; 2], [0; 2]].concat();
    let block = [EXPLICIT_ALPHA.to_vec(), color].concat();
    let pixels = decode(CompressedFormat::Dxt2, &block);
    // アルファが0なら、色も0にする。
    assert_eq!(pixels[0], 0);
    // アルファは17。65 * 255 / 17は255を超えるので、255に収める。
    assert_eq!(pixels[1], 0x11ff_00ff);
    // アルファは8 * 17 = 136。65 * 255 / 136 = 121
    assert_eq!(pixels[8], 0x8879_00ff);
    assert_eq!(pixels[15], 0xff41_00ff);
}

/// 画素ごとのアルファの番号が0、1、…、7、7、6、…、0になる6バイト。
fn alpha_indices() -> [u8; 6] {
    let order = (0..8).chain((0..8).rev());
    let bits = order
        .enumerate()
        .fold(0_u64, |bits, (pixel, index)| bits | (index << (pixel * 3)));
    let [a, b, c, d, e, f, ..] = bits.to_le_bytes();
    [a, b, c, d, e, f]
}

fn alpha_block(first: u8, second: u8) -> Vec<u8> {
    [&[first, second][..], &alpha_indices()].concat()
}

#[test]
fn dxt5の8段階のアルファを展開する() {
    let block = [alpha_block(200, 60), color_block(FIRST, SECOND).to_vec()].concat();
    // (200 * 6 + 60) / 7 = 180、(200 * 5 + 120) / 7 = 160、140、120、100、80
    let table = [200, 60, 180, 160, 140, 120, 100, 80];
    let pixels = decode(CompressedFormat::Dxt5, &block);
    let alphas: Vec<u32> = pixels.iter().map(|pixel| pixel >> 24).collect();
    let expected: Vec<u32> = table.into_iter().chain(table.into_iter().rev()).collect();
    assert_eq!(alphas, expected);
    // 色はDXT1の4色と同じ。
    let colors: Vec<u32> = pixels.iter().map(|pixel| pixel & 0xff_ffff).collect();
    let expected = by_index([0x41_00ff, 0x00_8100, 0x2b_2baa, 0x15_5655]);
    assert_eq!(colors, expected);
}

#[test]
fn dxt5の6段階のアルファを展開する() {
    let table = |first, second| {
        let block = [
            alpha_block(first, second),
            color_block(FIRST, SECOND).to_vec(),
        ]
        .concat();
        let pixels = decode(CompressedFormat::Dxt5, &block);
        [0, 1, 2, 3, 4, 5, 6, 7].map(|pixel| pixels[pixel] >> 24)
    };
    // (60 * 4 + 201) / 5 = 88、(60 * 3 + 201 * 2) / 5 = 116、144、172
    assert_eq!(table(60, 201), [60, 201, 88, 116, 144, 172, 0, 255]);
    // 同じ値でも6段階になる。
    assert_eq!(table(9, 9), [9, 9, 9, 9, 9, 9, 0, 255]);
}

#[test]
fn dxt4はアルファを掛ける前の色に戻す() {
    let color = [FIRST.to_le_bytes(), SECOND.to_le_bytes(), [0; 2], [0; 2]].concat();
    // 番号は0、1、2、…の順なので、アルファは100、130、…、6番が0、7番が255になる。
    let block = [alpha_block(100, 130), color].concat();
    let pixels = decode(CompressedFormat::Dxt4, &block);
    // 65 * 255 / 100 = 165、65 * 255 / 130 = 127
    assert_eq!(pixels[0], 0x64a5_00ff);
    assert_eq!(pixels[1], 0x827f_00ff);
    assert_eq!(pixels[6], 0);
    assert_eq!(pixels[7], 0xff41_00ff);
}

/// 全ての画素が`color`(R5G6B5)になる、DXT1のブロック。
fn solid(color: u16) -> [u8; 8] {
    let [low, high] = color.to_le_bytes();
    [low, high, 0, 0, 0, 0, 0, 0]
}

const RED: u16 = 0xf800;
const GREEN: u16 = 0x07e0;
const BLUE: u16 = 0x001f;
const WHITE: u16 = 0xffff;

#[test]
fn ブロックを左上から順に並べ端を切り捨てる() {
    let data = [RED, GREEN, BLUE, WHITE].map(solid).concat();
    let image = compressed(CompressedFormat::Dxt1, 5, 6, &data)
        .convert_normal_format(0, 0)
        .unwrap();
    assert_eq!((image.width(), image.height()), (5, 6));
    for (x, y, color) in [
        (0, 0, rgba(255, 0, 0, 255)),
        (3, 3, rgba(255, 0, 0, 255)),
        (4, 0, rgba(0, 255, 0, 255)),
        (4, 3, rgba(0, 255, 0, 255)),
        (0, 4, rgba(0, 0, 255, 255)),
        (3, 5, rgba(0, 0, 255, 255)),
        (4, 5, rgba(255, 255, 255, 255)),
    ] {
        assert_eq!(image.get_pixel(x, y), Ok(color), "({x}, {y})");
    }
}

#[test]
fn キューブマップとミップマップの位置を求める() {
    // 8×4、4×2、2×1、1×1で、ブロックは2、1、1、1個。1面で40バイト。
    let data: Vec<u8> = (0..6)
        .flat_map(|surface| (0..5).map(move |block| surface * 16 + block))
        .flat_map(|value| [value; 8])
        .collect();
    let format = TextureFormat::from(CompressedFormat::Dxt1);
    let image = TextureImage::new(format, 8, 4, 4, true, data).unwrap();
    assert_eq!(image.format(), format);
    assert_eq!((image.width(), image.height()), (8, 4));
    assert_eq!((image.mip_map_count(), image.graph_data_count()), (4, 6));
    assert_eq!(image.data().len(), 240);
    let sizes = [0, 1, 2, 3, 4].map(|mip_map| image.mip_map_size(mip_map));
    let expected = [Some((8, 4)), Some((4, 2)), Some((2, 1)), Some((1, 1)), None];
    assert_eq!(sizes, expected);

    assert_eq!(image.clone().into_data(), image.data());
    assert_eq!(image.surface_data(0, 0).unwrap(), [[0; 8], [1; 8]].concat());
    assert_eq!(image.surface_data(0, 3).unwrap(), [4; 8]);
    assert_eq!(image.surface_data(5, 1).unwrap(), [82; 8]);
    assert_eq!(image.surface_data(5, 3).unwrap(), [84; 8]);
    for (surface, mip_map) in [(6, 0), (0, 4), (u32::MAX, u32::MAX)] {
        let error = ImageError::SurfaceNotFound { surface, mip_map };
        assert_eq!(image.surface_data(surface, mip_map), Err(error.clone()));
        let result = image.convert_normal_format(surface, mip_map);
        assert_eq!(result.unwrap_err(), error);
    }
}

#[test]
fn 面とミップマップごとに変換する() {
    let colors = [RED, GREEN, BLUE, WHITE, RED, GREEN];
    let data = colors
        .into_iter()
        .flat_map(|color| [solid(color), solid(!color)])
        .flatten()
        .collect();
    let format = CompressedFormat::Dxt1.into();
    let image = TextureImage::new(format, 4, 4, 2, true, data).unwrap();
    let pixel = |surface, mip_map| {
        let image = image.convert_normal_format(surface, mip_map).unwrap();
        (image.width(), image.get_pixel(1, 1).unwrap())
    };
    assert_eq!(pixel(0, 0), (4, rgba(255, 0, 0, 255)));
    assert_eq!(pixel(0, 1), (2, rgba(0, 255, 255, 255)));
    assert_eq!(pixel(2, 0), (4, rgba(0, 0, 255, 255)));
    assert_eq!(pixel(5, 1), (2, rgba(255, 0, 255, 255)));
}

#[test]
fn 圧縮していない形式はそのまま複製する() {
    // 3×2と1×1のRGB8。行の間に余白はない。
    let data: Vec<u8> = (0..21).collect();
    let format = ColorData::RGB8.into();
    let image = TextureImage::new(format, 3, 2, 2, false, data).unwrap();
    assert_eq!(image.graph_data_count(), 1);
    let base = image.convert_normal_format(0, 0).unwrap();
    assert_eq!(base.color_data(), ColorData::RGB8);
    assert_eq!(base.pitch(), 12);
    assert_eq!(base.get_pixel(0, 0), Ok(rgba(2, 1, 0, 255)));
    assert_eq!(base.get_pixel(2, 1), Ok(rgba(17, 16, 15, 255)));
    let mip_map = image.convert_normal_format(0, 1).unwrap();
    assert_eq!((mip_map.width(), mip_map.height()), (1, 1));
    assert_eq!(mip_map.get_pixel(0, 0), Ok(rgba(20, 19, 18, 255)));
}

#[test]
fn bc7は変換できない() {
    for format in [CompressedFormat::Bc7Unorm, CompressedFormat::Bc7UnormSrgb] {
        let image = compressed(format, 4, 4, &[0; 16]);
        assert_eq!(image.data().len(), 16);
        assert_eq!(
            image.convert_normal_format(0, 0).unwrap_err(),
            ImageError::UnsupportedFormat
        );
    }
}

#[test]
fn 必要なバイト数を求める() {
    let dxt1 = CompressedFormat::Dxt1.into();
    // 8×4、4×2、2×1、1×1で、ブロックは2、1、1、1個。
    assert_eq!(TextureImage::data_size(dxt1, 8, 4, 1, false), Ok(16));
    assert_eq!(TextureImage::data_size(dxt1, 8, 4, 4, false), Ok(40));
    assert_eq!(TextureImage::data_size(dxt1, 8, 4, 4, true), Ok(240));
    // 3×2と1×1の画素で、1画素が3バイト。
    let rgb8 = ColorData::RGB8.into();
    assert_eq!(TextureImage::data_size(rgb8, 3, 2, 2, false), Ok(21));

    let pal8 = ColorData::PAL8.into();
    let result = TextureImage::data_size(pal8, 1, 1, 1, false);
    assert_eq!(result, Err(ImageError::UnsupportedFormat));
    let result = TextureImage::data_size(dxt1, 0, 4, 1, false);
    let (width, height) = (0, 4);
    assert_eq!(result, Err(ImageError::InvalidSize { width, height }));
    let result = TextureImage::data_size(dxt1, 8, 4, 5, false);
    assert_eq!(result, Err(ImageError::InvalidMipMapCount(5)));
    // 最も大きい画像のバイト数は64ビットに収まるが、ミップマップを足すとあふれる。
    let max = i32::MAX as u32;
    let result = TextureImage::data_size(ColorData::ARGB8.into(), max, max, 2, false);
    let (width, height) = (max, max);
    assert_eq!(result, Err(ImageError::InvalidSize { width, height }));
}

#[test]
fn 不正な引数を拒否する() {
    let new = |format: TextureFormat, width, height, mip_map_count, len| {
        TextureImage::new(format, width, height, mip_map_count, false, vec![0; len]).map(|_| ())
    };
    let dxt1 = CompressedFormat::Dxt1.into();
    let dxt5 = CompressedFormat::Dxt5.into();
    for color_data in [ColorData::PAL8, ColorData::PAL8_ALPHA] {
        let result = new(color_data.into(), 1, 1, 1, 1);
        assert_eq!(result, Err(ImageError::UnsupportedFormat));
    }
    for (width, height) in [(0, 4), (4, 0), (1 << 31, 1)] {
        let result = new(dxt1, width, height, 1, 8);
        assert_eq!(result, Err(ImageError::InvalidSize { width, height }));
    }
    // 8×2は、8×2、4×1、2×1、1×1の4つまで。
    assert_eq!(new(dxt1, 8, 2, 4, 16 + 8 + 8 + 8), Ok(()));
    for count in [0, 5, u32::MAX] {
        let result = new(dxt1, 8, 2, count, 48);
        assert_eq!(result, Err(ImageError::InvalidMipMapCount(count)));
    }
    for (format, required) in [(dxt1, 4 * 8), (dxt5, 4 * 16)] {
        assert_eq!(new(format, 5, 5, 1, required), Ok(()));
        for actual in [0, required - 1, required + 1] {
            let result = new(format, 5, 5, 1, actual);
            assert_eq!(
                result,
                Err(ImageError::InvalidDataSize { required, actual })
            );
        }
    }
    // バイト数が`usize`に収まらない大きさ。
    let max = i32::MAX as u32;
    let result = new(ColorData::ARGBF32.into(), max, max, 1, 0);
    assert_eq!(
        result,
        Err(ImageError::InvalidSize {
            width: max,
            height: max
        })
    );
}
