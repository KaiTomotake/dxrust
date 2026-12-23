//! 圧縮しない独自の形式の試験。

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
    texture_image,
};
use dxrust_codec::image::{ImageFileError, image_size};
use dxrust_core::{BaseImage, ChannelFormat, ChannelType, ColorData, CompressedFormat, ImageError};

fn argb(format: u32, size: (u32, u32), pixels: &[u8]) -> Vec<u8> {
    let mut data = b"BGRA".to_vec();
    data.extend(dwords(&[format, size.0, size.1]));
    data.extend(pixels);
    data
}

#[test]
fn argb画像を読む() {
    let pixels = [0x1122_3344, 0x5566_7788, 0x99aa_bbcc, 0xddee_ff00, 1, 2];
    let data = argb(0x0808_0808, (3, 2), &dwords(&pixels));
    let image = base_image(&data);
    assert_eq!(image.color_data(), ColorData::ARGB8);
    assert_eq!((image.width(), image.height()), (3, 2));
    assert_eq!(argb_pixels(&image), pixels);
    assert_truncated(&data, 4, 16 + 24);
    assert_no_panic(&data);
}

#[test]
fn argb画像の16ビットの成分は上位を使う() {
    // 青、緑、赤、アルファの順。
    let pixels = [
        0xff, 0x44, 0xee, 0x33, 0xdd, 0x22, 0xcc, 0x11, //
        0x80, 0x88, 0x7f, 0x77, 0x01, 0x66, 0x00, 0x55,
    ];
    let data = argb(0x1010_1010, (1, 2), &pixels);
    let image = base_image(&data);
    assert_eq!(image.color_data(), ColorData::ARGB8);
    assert_eq!(argb_pixels(&image), [0x1122_3344, 0x5566_7788]);
    assert_truncated(&data, 4, 16 + 16);
}

#[test]
fn argb画像の不正な内容を拒否する() {
    for format in [0, 0x0808_0800, 0x2020_2020] {
        assert_unsupported(&argb(format, (1, 1), &[0; 32]));
    }
    for size in [
        (0, 1),
        (1, 0),
        (u32::MAX, u32::MAX),
        (1 << 28, 2),
        ((1 << 28) + 1, 1),
    ] {
        assert_invalid_size(&argb(0x0808_0808, size, &[0; 32]));
    }
    let error = load(&argb(0x1010_1010, (1 << 14, 1 << 14), &[])).unwrap_err();
    assert!(matches!(error, ImageFileError::Truncated { .. }));
}

/// 基本イメージのファイルの内容。画素の前に、読み飛ばす4バイトを入れる。
#[derive(Clone, Copy)]
struct Dbim<'a> {
    size: (u32, u32),
    pitch: u32,
    mip_map_count: u32,
    graph_data_count: u32,
    /// 形式、成分の数、成分のビット数、浮動小数点か、1画素のバイト数。
    format: [u8; 5],
    /// `format`の後のデータ。
    extra: &'a [u8],
    data: &'a [u8],
}

impl Default for Dbim<'_> {
    fn default() -> Self {
        Self {
            size: (1, 1),
            pitch: 4,
            mip_map_count: 0,
            graph_data_count: 0,
            format: [0, 0, 0, 0, 4],
            extra: &[],
            data: &[],
        }
    }
}

impl Dbim<'_> {
    fn build(&self) -> Vec<u8> {
        let mut data = b"DBIM".to_vec();
        data.extend(dwords(&[
            self.size.0,
            self.size.1,
            self.pitch,
            self.mip_map_count,
            self.graph_data_count,
            41 + self.extra.len() as u32 + 4,
        ]));
        data.extend((self.data.len() as u64).to_le_bytes());
        data.extend(self.format);
        data.extend(self.extra);
        data.extend([0xee; 4]);
        data.extend(self.data);
        data
    }
}

/// 整数に詰めた形式の情報。`masks`は、赤、緑、青、アルファの順。
fn packed(color_bit_depth: u8, alpha_width: u8, masks: [u32; 4]) -> Vec<u8> {
    let mut data = vec![color_bit_depth, 0, 0, 0, 0, 0, alpha_width, 0, 0, 0, 0];
    data.extend(dwords(&masks));
    data.extend([0; 4]);
    data
}

#[test]
fn 整数に詰めた形式の基本イメージを読む() {
    let argb8 = packed(32, 8, [0xff_0000, 0xff00, 0xff, 0xff00_0000]);
    let pixels = dwords(&[0x1122_3344, 0x5566_7788]);
    for (mip_map_count, graph_data_count) in [(0, 0), (1, 1)] {
        let dbim = Dbim {
            size: (2, 1),
            pitch: 8,
            mip_map_count,
            graph_data_count,
            extra: &argb8,
            data: &pixels,
            ..Default::default()
        };
        let image = base_image(&dbim.build());
        assert_eq!(image.color_data(), ColorData::ARGB8);
        assert_eq!(argb_pixels(&image), [0x1122_3344, 0x5566_7788]);
        assert_truncated(&dbim.build(), 4, dbim.build().len());
        assert_no_panic(&dbim.build());
    }

    // 行の間に余白がある画像。最後の行の余白はなくてもよい。
    let r5g6b5 = packed(16, 0, [0xf800, 0x7e0, 0x1f, 0]);
    let dbim = Dbim {
        size: (1, 2),
        format: [0, 0, 0, 0, 2],
        extra: &r5g6b5,
        data: &[0, 0xf8, 0xee, 0xee, 0x1f, 0],
        ..Default::default()
    };
    let image = base_image(&dbim.build());
    assert_eq!(image.color_data(), ColorData::R5G6B5);
    assert_eq!(argb_pixels(&image), [0xffff_0000, 0xff00_00ff]);
}

#[test]
fn パレットを使う基本イメージを読む() {
    for (alpha_width, color_data, expected) in [
        (0, ColorData::PAL8, [0xff44_5566, 0xff00_1122]),
        (8, ColorData::PAL8_ALPHA, [0x3344_5566, 0x0000_1122]),
    ] {
        let mut extra = packed(8, alpha_width, [0; 4]);
        extra.extend([0; 4]);
        let mut palette = [0; 256];
        palette[0] = 0x0000_1122;
        palette[200] = 0x3344_5566;
        extra.extend(dwords(&palette));
        let dbim = Dbim {
            size: (2, 1),
            format: [0, 0, 0, 0, 1],
            extra: &extra,
            data: &[200, 0, 0xee, 0xee],
            ..Default::default()
        };
        let image = base_image(&dbim.build());
        assert_eq!(image.color_data(), color_data);
        assert_eq!(argb_pixels(&image), expected);
        assert_no_panic(&dbim.build());
    }
    // アルファのビット数が8でなくても、パレットのアルファを使う。
    let mut extra = packed(1, 4, [0; 4]);
    extra.extend(dwords(&[0, 0x1122_3344, 0]));
    let dbim = Dbim {
        format: [0, 0, 0, 0, 1],
        extra: &extra,
        data: &[0; 4],
        ..Default::default()
    };
    let image = base_image(&dbim.build());
    assert_eq!(image.color_data(), ColorData::PAL8_ALPHA);
    assert_eq!(argb_pixels(&image), [0x1122_3344]);
    // 1ビットの形式では、パレットは2色だけになる。
    let mut extra = packed(1, 0, [0; 4]);
    extra.extend(dwords(&[0, 0x0001_0203, 0x0004_0506]));
    let dbim = Dbim {
        size: (3, 1),
        format: [0, 0, 0, 0, 1],
        extra: &extra,
        data: &[0, 1, 2, 0],
        ..Default::default()
    };
    let image = base_image(&dbim.build());
    assert_eq!(argb_pixels(&image), [0xff01_0203, 0xff04_0506, 0xff00_0000]);
    // アルファを使わない形式では、パレットの色も不透明になる。
    assert_eq!(image.get_palette(0).unwrap().to_argb(), 0xff01_0203);
}

#[test]
fn 成分を並べた基本イメージを読む() {
    let data: Vec<u8> = (1..=16).collect();
    for (bits, float, channel_type) in [
        (8, 0, ChannelType::U8),
        (16, 0, ChannelType::U16),
        (16, 1, ChannelType::F16),
        (32, 1, ChannelType::F32),
    ] {
        for num in 1..=4 {
            let pixel_byte = num * bits / 8;
            let data = &data[..pixel_byte.into()];
            let dbim = Dbim {
                pitch: pixel_byte.into(),
                format: [0, num, bits, float, pixel_byte],
                data,
                ..Default::default()
            };
            let image = base_image(&dbim.build());
            let format = ChannelFormat::new(num, channel_type).unwrap();
            assert_eq!(image.color_data(), format.into());
            assert_eq!(image.data(), data);
        }
    }
    for format in [
        [0, 4, 32, 0, 16],
        [0, 4, 8, 1, 4],
        [0, 5, 8, 0, 5],
        [0, 1, 7, 0, 1],
    ] {
        assert_invalid_data(
            &Dbim {
                format,
                pitch: 16,
                data: &data,
                ..Default::default()
            }
            .build(),
        );
    }
}

#[test]
fn 圧縮形式の基本イメージを読む() {
    let data: Vec<u8> = (0..96).collect();
    for (value, format, block) in [
        (1, CompressedFormat::Dxt1, 8),
        (2, CompressedFormat::Dxt2, 16),
        (3, CompressedFormat::Dxt3, 16),
        (4, CompressedFormat::Dxt4, 16),
        (5, CompressedFormat::Dxt5, 16),
        (6, CompressedFormat::Bc7Unorm, 16),
        (7, CompressedFormat::Bc7UnormSrgb, 16),
    ] {
        for graph_data_count in [1, 6] {
            let data = &data[..block * graph_data_count as usize];
            let dbim = Dbim {
                size: (4, 4),
                graph_data_count,
                // 圧縮形式では、1行のバイト数を使わない。
                pitch: 1,
                format: [value, 0, 0, 0, 0],
                data,
                ..Default::default()
            };
            let image = texture_image(&dbim.build());
            assert_eq!(image.format(), format.into());
            assert_eq!(image.graph_data_count(), graph_data_count);
            assert_eq!(image.data(), data);
            assert_truncated(&dbim.build(), 4, dbim.build().len());
        }
    }
    // BC6H以降と、範囲の外の値。
    for value in [8, 255] {
        let format = [value, 0, 0, 0, 0];
        assert_unsupported(
            &Dbim {
                format,
                data: &data,
                ..Default::default()
            }
            .build(),
        );
    }
}

#[test]
fn ミップマップのある基本イメージを読む() {
    let rgb8 = packed(24, 0, [0xff_0000, 0xff00, 0xff, 0]);
    let data: Vec<u8> = (0..15).collect();
    let dbim = Dbim {
        size: (2, 2),
        pitch: 6,
        mip_map_count: 2,
        graph_data_count: 1,
        format: [0, 0, 0, 0, 3],
        extra: &rgb8,
        data: &data,
    };
    let image = texture_image(&dbim.build());
    assert_eq!(image.format(), ColorData::RGB8.into());
    assert_eq!(image.mip_map_count(), 2);
    assert_eq!(image.data(), data);
    // 行の間に余白があると、小さい画像の余白の大きさが決まらない。
    assert_invalid_data(&Dbim { pitch: 8, ..dbim }.build());
    let mip_map_count = 3;
    let error = load(
        &Dbim {
            mip_map_count,
            ..dbim
        }
        .build(),
    );
    assert!(matches!(
        error,
        Err(ImageFileError::Image(ImageError::InvalidMipMapCount(3)))
    ));
    // 余白のあるキューブマップ。
    let data: Vec<u8> = (0..24).collect();
    let dbim = Dbim {
        size: (1, 1),
        pitch: 4,
        mip_map_count: 1,
        graph_data_count: 6,
        data: &data,
        ..dbim
    };
    let image = texture_image(&dbim.build());
    let expected: Vec<u8> = (0..24).filter(|index| index % 4 != 3).collect();
    assert_eq!(image.data(), expected);
}

#[test]
fn 基本イメージの不正な内容を拒否する() {
    let argb8 = packed(32, 8, [0xff_0000, 0xff00, 0xff, 0xff00_0000]);
    let valid = Dbim {
        extra: &argb8,
        data: &[0; 4],
        ..Default::default()
    };
    load(&valid.build()).unwrap();
    for changed in [
        Dbim { pitch: 3, ..valid },
        Dbim {
            format: [0, 0, 0, 0, 3],
            ..valid
        },
        // 1画素のバイト数が、実際より大きい。
        Dbim {
            format: [0, 0, 0, 0, 5],
            pitch: 8,
            data: &[0; 8],
            ..valid
        },
        Dbim {
            graph_data_count: 2,
            ..valid
        },
        Dbim {
            extra: &packed(32, 8, [0xff, 0xff, 0xff, 0xff]),
            ..valid
        },
        Dbim {
            extra: &packed(20, 0, [0xff, 0xff00, 0, 0]),
            ..valid
        },
    ] {
        assert_invalid_data(&changed.build());
    }
    for size in [(0, 1), (1, 0), (u32::MAX, u32::MAX)] {
        assert_invalid_size(&Dbim { size, ..valid }.build());
    }
    // 1行だけで4GiBになり、1行のバイト数では表せない。32ビットの環境でも、計算があふれない。
    for (mip_map_count, graph_data_count) in [(1, 1), (2, 1), (1, 6)] {
        let dbim = Dbim {
            size: (1 << 28, 1),
            pitch: 0,
            mip_map_count,
            graph_data_count,
            format: [0, 4, 32, 1, 16],
            ..Default::default()
        };
        assert_invalid_data(&dbim.build());
        assert!(image_size(&dbim.build(), &[]).is_err());
    }
    // 画素のデータのバイト数が、大きさに足りない。
    for data in [&[][..], &[0; 3]] {
        let mut file = Dbim { data, ..valid }.build();
        file.extend([0; 16]);
        let error = load(&file).unwrap_err();
        assert!(matches!(error, ImageFileError::Truncated { .. }));
    }
}

#[test]
fn 読んだイメージをddsに保存できる() {
    let argb8 = packed(32, 8, [0xff_0000, 0xff00, 0xff, 0xff00_0000]);
    let dbim = Dbim {
        extra: &argb8,
        data: &[1, 2, 3, 4],
        ..Default::default()
    };
    let image: BaseImage = base_image(&dbim.build());
    let file = dxrust_codec::image::dds::encode(&image).unwrap();
    assert_eq!(argb_pixels(&base_image(&file)), [0x0403_0201]);
}
