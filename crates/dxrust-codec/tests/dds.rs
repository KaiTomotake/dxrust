//! DDS形式の試験。

mod common;

use common::{
    argb_pixels,
    assert_invalid_size,
    assert_no_panic,
    assert_truncated,
    assert_unsupported,
    base_image,
    dwords,
    load,
    texture_image,
};
use dxrust_codec::image::{
    ImageFileError,
    dds::{encode, encode_texture},
    image_size,
};
use dxrust_core::{
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorU8,
    CompressedFormat,
    ImageError,
    PackedFormat,
    Palette,
    Rect,
    TextureFormat,
    TextureImage,
};

const REQUIRED_FLAGS: u32 = 0x1007;
const PITCH: u32 = 0x8;
const LINEAR_SIZE: u32 = 0x8_0000;
const MIP_MAP_COUNT: u32 = 0x2_0000;

const ALPHA_PIXELS: u32 = 1;
const FOUR_CC: u32 = 4;
const RGB: u32 = 0x40;

const CAPS_ALPHA: u32 = 2;
const CAPS_COMPLEX: u32 = 8;
const CAPS_TEXTURE: u32 = 0x1000;
const CAPS_MIP_MAP: u32 = 0x40_0000;
const CUBE_MAP: u32 = 0xfe00;

/// DDSファイルの内容。
#[derive(Clone, Copy)]
struct Dds<'a> {
    flags: u32,
    size: (u32, u32),
    pitch: u32,
    mip_map_count: u32,
    pixel_flags: u32,
    four_cc: u32,
    bits: u32,
    masks: [u32; 4],
    caps: u32,
    caps2: u32,
    /// `DX10`の拡張ヘッダー。
    dx10: Option<[u32; 5]>,
    data: &'a [u8],
}

impl Default for Dds<'_> {
    fn default() -> Self {
        Self {
            flags: REQUIRED_FLAGS,
            size: (1, 1),
            pitch: 0,
            mip_map_count: 0,
            pixel_flags: 0,
            four_cc: 0,
            bits: 0,
            masks: [0; 4],
            caps: CAPS_TEXTURE,
            caps2: 0,
            dx10: None,
            data: &[],
        }
    }
}

impl<'a> Dds<'a> {
    fn four_cc(four_cc: u32, size: (u32, u32), data: &'a [u8]) -> Self {
        Self {
            pixel_flags: FOUR_CC,
            four_cc,
            size,
            data,
            ..Default::default()
        }
    }

    fn masks(bits: u32, masks: [u32; 4], size: (u32, u32), data: &'a [u8]) -> Self {
        Self {
            pixel_flags: RGB,
            bits,
            masks,
            size,
            data,
            ..Default::default()
        }
    }

    fn build(&self) -> Vec<u8> {
        let mut data = b"DDS ".to_vec();
        let (width, height) = self.size;
        data.extend(dwords(&[
            124,
            self.flags,
            height,
            width,
            self.pitch,
            0,
            self.mip_map_count,
        ]));
        data.extend([0; 44]);
        data.extend(dwords(&[32, self.pixel_flags, self.four_cc, self.bits]));
        data.extend(dwords(&self.masks));
        data.extend(dwords(&[self.caps, self.caps2, 0, 0, 0]));
        if let Some(dx10) = self.dx10 {
            data.extend(dwords(&dx10));
        }
        data.extend(self.data);
        data
    }
}

const fn four_cc(name: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*name)
}

const DXT: [(&[u8; 4], CompressedFormat, usize); 5] = [
    (b"DXT1", CompressedFormat::Dxt1, 8),
    (b"DXT2", CompressedFormat::Dxt2, 16),
    (b"DXT3", CompressedFormat::Dxt3, 16),
    (b"DXT4", CompressedFormat::Dxt4, 16),
    (b"DXT5", CompressedFormat::Dxt5, 16),
];

#[test]
fn 圧縮形式を読む() {
    // 5×4は、横に2ブロック。
    let data: Vec<u8> = (0..32).collect();
    for (name, format, block) in DXT {
        let data = &data[..block * 2];
        let file = Dds::four_cc(four_cc(name), (5, 4), data).build();
        let image = texture_image(&file);
        assert_eq!(image.format(), format.into());
        assert_eq!((image.width(), image.height()), (5, 4));
        assert_eq!((image.mip_map_count(), image.graph_data_count()), (1, 1));
        assert_eq!(image.data(), data);
        assert_truncated(&file, 4, 128 + data.len());
    }
}

#[test]
fn bc7を読む() {
    let data: Vec<u8> = (0..32).collect();
    for (value, format) in [
        (98, CompressedFormat::Bc7Unorm),
        (99, CompressedFormat::Bc7UnormSrgb),
    ] {
        let dds = Dds {
            dx10: Some([value, 3, 0, 1, 0]),
            ..Dds::four_cc(four_cc(b"DX10"), (4, 8), &data)
        };
        let image = texture_image(&dds.build());
        assert_eq!(image.format(), format.into());
        assert_eq!(image.data(), data);
        assert_truncated(&dds.build(), 4, 148 + 32);
        assert_no_panic(&dds.build());
    }
    // 配列の長さが0のファイルも、1枚として読む。キューブマップ以外の指定は使わない。
    for dx10 in [[98, 3, 0, 0, 0], [98, 3, 1, 1, 0]] {
        let dds = Dds {
            dx10: Some(dx10),
            ..Dds::four_cc(four_cc(b"DX10"), (4, 8), &data)
        };
        assert_eq!(texture_image(&dds.build()).graph_data_count(), 1);
    }
    // ほかの形式と、配列、2次元でないテクスチャには対応しない。
    // 2番目の値は次元で、4が立体テクスチャ。
    for dx10 in [
        [28, 3, 0, 1, 0],
        [0, 3, 0, 1, 0],
        [98, 3, 0, 2, 0],
        [98, 0, 0, 1, 0],
        [98, 2, 0, 1, 0],
        [98, 4, 0, 1, 0],
    ] {
        let dds = Dds {
            dx10: Some(dx10),
            ..Dds::four_cc(four_cc(b"DX10"), (4, 8), &data)
        };
        assert_unsupported(&dds.build());
    }
}

#[test]
fn ミップマップを読む() {
    // 8×4、4×2、2×1、1×1で、ブロックは2、1、1、1個。
    let data: Vec<u8> = (0..40).collect();
    let dds = Dds {
        flags: REQUIRED_FLAGS | MIP_MAP_COUNT,
        caps: CAPS_TEXTURE | CAPS_COMPLEX | CAPS_MIP_MAP,
        mip_map_count: 4,
        ..Dds::four_cc(four_cc(b"DXT1"), (8, 4), &data)
    };
    let image = texture_image(&dds.build());
    assert_eq!(image.mip_map_count(), 4);
    assert_eq!(image.surface_data(0, 0).unwrap(), &data[..16]);
    assert_eq!(image.surface_data(0, 3).unwrap(), &data[32..]);
    assert_truncated(&dds.build(), 4, 128 + 40);
    assert_no_panic(&dds.build());

    // 有効とする指定がそろっていなければ、1枚だけを読む。
    for changed in [
        Dds {
            flags: REQUIRED_FLAGS,
            ..dds
        },
        Dds {
            caps: CAPS_TEXTURE | CAPS_MIP_MAP,
            ..dds
        },
        Dds {
            caps: CAPS_TEXTURE | CAPS_COMPLEX,
            ..dds
        },
        Dds {
            mip_map_count: 0,
            ..dds
        },
    ] {
        let image = texture_image(&changed.build());
        assert_eq!(image.mip_map_count(), 1);
        assert_eq!(image.data(), &data[..16]);
    }

    // 多すぎる数は不正とする。
    for mip_map_count in [5, u32::MAX] {
        let error = load(
            &Dds {
                mip_map_count,
                ..dds
            }
            .build(),
        )
        .unwrap_err();
        let expected = matches!(
            error,
            ImageFileError::Image(ImageError::InvalidMipMapCount(count)) if count == mip_map_count
        );
        assert!(expected, "{error:?}");
    }

    // 4の倍数でない大きさでは、元の幅と高さを半分にする。9×1、4×1、2×1、1×1で、ブロックは3、1、1、1個。
    let data_9: Vec<u8> = (0..48).collect();
    let dds_9 = Dds {
        size: (9, 1),
        data: &data_9,
        ..dds
    };
    assert_eq!(texture_image(&dds_9.build()).data(), data_9);
    assert_truncated(&dds_9.build(), 4, 128 + 48);

    // 圧縮していない形式。1行のバイト数の指定は使わない。
    let data: Vec<u8> = (0..20).collect();
    let dds = Dds {
        flags: REQUIRED_FLAGS | MIP_MAP_COUNT | PITCH,
        pitch: 100,
        size: (2, 2),
        mip_map_count: 2,
        data: &data,
        pixel_flags: RGB,
        bits: 32,
        masks: [0xff_0000, 0xff00, 0xff, 0],
        ..dds
    };
    let image = texture_image(&dds.build());
    assert_eq!(image.format(), ColorData::XRGB8.into());
    assert_eq!(image.mip_map_count(), 2);
    assert_eq!(image.data(), data);
}

#[test]
fn キューブマップを読む() {
    let data: Vec<u8> = (0..48).collect();
    let dds = Dds {
        caps: CAPS_TEXTURE | CAPS_COMPLEX,
        caps2: CUBE_MAP,
        ..Dds::four_cc(four_cc(b"DXT1"), (4, 4), &data)
    };
    let image = texture_image(&dds.build());
    assert_eq!((image.mip_map_count(), image.graph_data_count()), (1, 6));
    assert_eq!(image.surface_data(5, 0).unwrap(), &data[40..]);
    assert_truncated(&dds.build(), 4, 128 + 48);

    // 面が1つでも欠けていれば対応しない。
    for bit in 10..16 {
        let caps2 = CUBE_MAP & !(1 << bit);
        assert_unsupported(&Dds { caps2, ..dds }.build());
    }

    // キューブマップの指定がなければ、面の指定は使わない。
    let caps2 = CUBE_MAP & !0x200;
    let image = texture_image(&Dds { caps2, ..dds }.build());
    assert_eq!(image.graph_data_count(), 1);

    // `DX10`の拡張ヘッダーの指定にも従う。
    let data: Vec<u8> = (0..96).collect();
    let dds = Dds {
        dx10: Some([98, 3, 4, 1, 0]),
        ..Dds::four_cc(four_cc(b"DX10"), (4, 4), &data)
    };
    let image = texture_image(&dds.build());
    assert_eq!(image.graph_data_count(), 6);
    assert_eq!(image.data(), data);
}

#[test]
fn 行の余白を取り除く() {
    let data = [1, 2, 3, 4, 0xee, 0xee, 5, 6, 7, 8];
    let r5g6b5 = [0xf800, 0x7e0, 0x1f, 0];
    let dds = Dds {
        flags: REQUIRED_FLAGS | PITCH,
        pitch: 6,
        ..Dds::masks(16, r5g6b5, (2, 2), &data)
    };
    let image = base_image(&dds.build());
    let rows = |image: &BaseImage| {
        let pitch = image.pitch();
        [
            image.data()[..4].to_vec(),
            image.data()[pitch..pitch + 4].to_vec(),
        ]
    };
    assert_eq!(rows(&image), [[1, 2, 3, 4], [5, 6, 7, 8]]);
    assert_truncated(&dds.build(), 4, 128 + 10);
    assert_no_panic(&dds.build());

    // 指定がないか、小さすぎれば、余白がないものとして読む。
    for (flags, pitch) in [
        (REQUIRED_FLAGS, 6),
        (REQUIRED_FLAGS | PITCH, 0),
        (REQUIRED_FLAGS | PITCH, 4),
    ] {
        let image = base_image(
            &Dds {
                flags,
                pitch,
                ..dds
            }
            .build(),
        );
        assert_eq!(rows(&image), [[1, 2, 3, 4], [0xee, 0xee, 5, 6]]);
    }

    // キューブマップでは、全ての面の行に余白がある。
    let data: Vec<u8> = (0..6 * 2 * 3).collect();
    let dds = Dds {
        pitch: 3,
        size: (1, 2),
        caps2: CUBE_MAP,
        data: &data,
        ..dds
    };
    let image = texture_image(&dds.build());
    let expected: Vec<u8> = (0..12).flat_map(|row| [row * 3, row * 3 + 1]).collect();
    assert_eq!(image.data(), expected);
    assert_truncated(&dds.build(), 4, 128 + 35);
}

#[test]
fn マスクで表す形式を読む() {
    let load = |bits, masks, pixel: u32| {
        let file = Dds::masks(bits, masks, (1, 1), &dwords(&[pixel])).build();
        let image = base_image(&file);
        (image.color_data(), argb_pixels(&image)[0])
    };
    let packed = |bits, [r, g, b, a]: [u32; 4]| -> ColorData {
        PackedFormat::new(bits, r, g, b, a).unwrap().into()
    };
    let argb8 = [0xff_0000, 0xff00, 0xff, 0xff00_0000];
    assert_eq!(
        load(32, argb8, 0x1122_3344),
        (ColorData::ARGB8, 0x1122_3344)
    );
    let abgr8 = [0xff, 0xff00, 0xff_0000, 0xff00_0000];
    assert_eq!(
        load(32, abgr8, 0x1144_3322),
        (packed(32, abgr8), 0x1122_3344)
    );
    let rgb8 = [0xff_0000, 0xff00, 0xff, 0];
    assert_eq!(load(24, rgb8, 0x0022_3344), (ColorData::RGB8, 0xff22_3344));
    let argb4 = [0xf00, 0xf0, 0xf, 0xf000];
    assert_eq!(load(16, argb4, 0x1234), (packed(16, argb4), 0x1122_3344));

    // 1バイトの成分が1つか2つの形式。足りない成分は最大になる。
    let channels = |num| ColorData::from(ChannelFormat::new(num, ChannelType::U8).unwrap());
    for masks in [[0xff, 0, 0, 0], [0xff, 0xff, 0xff, 0]] {
        assert_eq!(load(8, masks, 0x11), (channels(1), 0xff11_ffff));
    }
    assert_eq!(
        load(16, [0xff, 0xff00, 0, 0], 0x2211),
        (channels(2), 0xff11_22ff)
    );

    // 青がない形式も読める。
    let gr8 = [0xff00, 0xff, 0, 0];
    assert_eq!(load(16, gr8, 0x1122), (packed(16, gr8), 0xff11_22ff));

    for (bits, masks) in [
        (0, [0; 4]),
        (40, argb8),
        (256 + 32, argb8),
        (16, argb8),
        (32, [0xff, 0xff, 0xff, 0]),
    ] {
        assert_unsupported(&Dds::masks(bits, masks, (1, 1), &[0; 64]).build());
    }
}

#[test]
fn r3g3b2を読む() {
    // 赤5 * 255 / 7 = 182、緑2 * 255 / 7 = 72、青3で255。
    let data = [0b1010_1011, 0xff, 0];
    let expected = [0xffb6_48ff, 0xffff_ffff, 0xff00_0000];
    let masks = [0xe0, 0x1c, 0x03, 0];
    for dds in [
        Dds::masks(8, masks, (3, 1), &data),
        Dds::four_cc(27, (3, 1), &data),
    ] {
        let image = base_image(&dds.build());
        assert_eq!(image.color_data(), ColorData::PAL8);
        assert_eq!(argb_pixels(&image), expected);

        // ミップマップがあれば、最も大きい画像だけを読む。
        let with_mip_map = Dds {
            flags: REQUIRED_FLAGS | MIP_MAP_COUNT,
            caps: CAPS_TEXTURE | CAPS_COMPLEX | CAPS_MIP_MAP,
            mip_map_count: 2,
            data: &[&data[..], &[1]].concat(),
            ..dds
        };
        let image = base_image(&with_mip_map.build());
        assert_eq!(argb_pixels(&image), expected);
    }
}

#[test]
fn d3dfmtで表す形式を読む() {
    // `D3DFMT`の値、画素、`0xAARRGGBB`。値の意味は`D3DFORMAT`の定義による。
    let packed: [(u32, u32, u32); 13] = [
        (20, 0x0011_2233, 0xff11_2233),
        (21, 0x4411_2233, 0x4411_2233),
        (22, 0x4411_2233, 0xff11_2233),
        // R5G6B5の1は、255 / 31 = 8と255 / 63 = 4になる。
        (23, 0xf821, 0xffff_0408),
        (24, 0xfc01, 0xffff_0008),
        (25, 0x7c01, 0x00ff_0008),
        (25, 0x83e0, 0xff00_ff00),
        (26, 0x1234, 0x1122_3344),
        (29, 0x4400 | 0b1110_0011, 0x44ff_00ff),
        (30, 0x1234, 0xff22_3344),
        // 10ビットの1023は255、2ビットの1は85になる。
        (31, 0x4000_03ff, 0x55ff_0000),
        (33, 0x4433_2211, 0xff11_2233),
        (35, 0x4000_03ff, 0x5500_00ff),
    ];
    for (value, pixel, expected) in packed.into_iter().chain([(32, 0x4433_2211, 0x4411_2233)]) {
        let file = Dds::four_cc(value, (1, 1), &dwords(&[pixel])).build();
        assert_eq!(argb_pixels(&base_image(&file)), [expected], "{value}");
    }

    // 赤、緑、青、アルファのマスク。`D3DFORMAT`の名前は、上位のビットから順に成分を並べる。
    for (value, bits, [r, g, b, a]) in [
        (20, 24, [0xff_0000, 0xff00, 0xff, 0]),
        (21, 32, [0xff_0000, 0xff00, 0xff, 0xff00_0000]),
        (22, 32, [0xff_0000, 0xff00, 0xff, 0]),
        (23, 16, [0b11111 << 11, 0b11_1111 << 5, 0b11111, 0]),
        (24, 16, [0b11111 << 10, 0b11111 << 5, 0b11111, 0]),
        (25, 16, [0b11111 << 10, 0b11111 << 5, 0b11111, 1 << 15]),
        (26, 16, [0xf00, 0xf0, 0xf, 0xf000]),
        (29, 16, [0b111 << 5, 0b111 << 2, 0b11, 0xff00]),
        (30, 16, [0xf00, 0xf0, 0xf, 0]),
        (31, 32, [1023, 1023 << 10, 1023 << 20, 3 << 30]),
        (32, 32, [0xff, 0xff00, 0xff_0000, 0xff00_0000]),
        (33, 32, [0xff, 0xff00, 0xff_0000, 0]),
        (35, 32, [1023 << 20, 1023 << 10, 1023, 3 << 30]),
    ] {
        let image = base_image(&Dds::four_cc(value, (1, 1), &[0; 4]).build());
        let expected = PackedFormat::new(bits, r, g, b, a).unwrap();
        assert_eq!(image.color_data(), expected.into(), "{value}");
    }

    for (value, channel_num, channel_type) in CHANNELS {
        let format = ChannelFormat::new(channel_num, channel_type).unwrap();
        let data: Vec<u8> = (1..=16).collect();
        let file = Dds::four_cc(value, (1, 1), &data).build();
        let image = base_image(&file);
        assert_eq!(image.color_data(), format.into(), "{value}");
        let pixel_byte = image.color_data().pixel_byte();
        assert_eq!(image.data()[..pixel_byte], data[..pixel_byte]);
    }

    // YUY2、D3DFMT_A8、D3DFMT_P8、D3DFMT_Q8W8V8U8
    for value in [0, four_cc(b"YUY2"), 28, 41, 63, four_cc(b"ATI2")] {
        assert_unsupported(&Dds::four_cc(value, (1, 1), &[0; 64]).build());
    }
}

/// `D3DFMT`の値と、成分の数、成分の型。
const CHANNELS: [(u32, u8, ChannelType); 9] = [
    (34, 2, ChannelType::U16),
    (36, 4, ChannelType::U16),
    (81, 1, ChannelType::U16),
    (111, 1, ChannelType::F16),
    (112, 2, ChannelType::F16),
    (113, 4, ChannelType::F16),
    (114, 1, ChannelType::F32),
    (115, 2, ChannelType::F32),
    (116, 4, ChannelType::F32),
];

#[test]
fn 対応しない内容を拒否する() {
    let valid = Dds::four_cc(21, (1, 1), &[0; 4]);
    load(&valid.build()).unwrap();
    // 奥行きのあるテクスチャと、RGBでもFourCCでもない形式(輝度、YUV)。
    let caps2 = 0x20_0000;
    assert_unsupported(&Dds { caps2, ..valid }.build());
    for pixel_flags in [0, 0x200, 0x2_0000] {
        assert_unsupported(
            &Dds {
                pixel_flags,
                bits: 8,
                masks: [0xff, 0, 0, 0],
                ..valid
            }
            .build(),
        );
    }
    let mut data = valid.build();
    data[4] = 123;
    assert_unsupported(&data);

    for size in [(0, 1), (1, 0), (u32::MAX, u32::MAX), (1 << 28, 2)] {
        assert_invalid_size(&Dds { size, ..valid }.build());
    }
    // 1行だけで4GiBになる。32ビットの環境でも、計算があふれない。
    for flags in [REQUIRED_FLAGS, REQUIRED_FLAGS | PITCH] {
        let size = (1 << 28, 1);
        let file = Dds {
            flags,
            ..Dds::four_cc(116, size, &[])
        }
        .build();
        assert_eq!(image_size(&file, &[]).unwrap(), size);
        let error = load(&file).unwrap_err();
        let expected = if usize::BITS == 32 {
            matches!(error, ImageFileError::Image(ImageError::InvalidSize { .. }))
        } else {
            matches!(error, ImageFileError::Truncated { .. })
        };
        assert!(expected, "{error:?}");
    }
    for four_cc in [21, four_cc(b"DXT1")] {
        let size = (1 << 14, 1 << 14);
        let error = load(&Dds::four_cc(four_cc, size, &[]).build()).unwrap_err();
        assert!(matches!(error, ImageFileError::Truncated { format: "DDS" }));
    }
}

#[test]
fn 画素の形式を保って保存する() {
    // 行の間に余白があるイメージ。
    let mut data = dwords(&[0x1122_3344, 0x5566_7788, 0xeeee_eeee, 1, 2, 0xeeee_eeee]);
    let image = BaseImage::from_raw(2, 2, ColorData::ARGB8, 12, data.clone()).unwrap();
    data.drain(20..);
    data.drain(8..12);
    let expected = Dds {
        flags: REQUIRED_FLAGS | PITCH,
        pitch: 8,
        pixel_flags: RGB | ALPHA_PIXELS,
        caps: CAPS_TEXTURE | CAPS_ALPHA,
        ..Dds::masks(32, [0xff_0000, 0xff00, 0xff, 0xff00_0000], (2, 2), &data)
    };
    let file = encode(&image).unwrap();
    assert_eq!(file, expected.build());
    assert_eq!(argb_pixels(&base_image(&file)), argb_pixels(&image));

    let part = image.derivation(Rect::new(1, 0, 2, 2)).unwrap();
    let data = dwords(&[0x5566_7788, 2]);
    let expected = Dds {
        size: (1, 2),
        pitch: 4,
        data: &data,
        ..expected
    };
    assert_eq!(encode(&part).unwrap(), expected.build());
}

#[test]
fn アルファのない形式を保存する() {
    // `BaseImage::new`は、1行を4の倍数のバイト数にする。
    let mut image = BaseImage::new(3, 2, ColorData::R5G6B5).unwrap();
    image.fill(ColorU8::new(255, 0, 255, 255));
    let expected = Dds {
        flags: REQUIRED_FLAGS | PITCH,
        pitch: 6,
        ..Dds::masks(
            16,
            [0xf800, 0x7e0, 0x1f, 0],
            (3, 2),
            &[
                0x1f, 0xf8, 0x1f, 0xf8, 0x1f, 0xf8, 0x1f, 0xf8, 0x1f, 0xf8, 0x1f, 0xf8,
            ],
        )
    };
    assert_eq!(encode(&image).unwrap(), expected.build());
}

#[test]
fn 成分を並べた形式を保存する() {
    let data: Vec<u8> = (1..=16).collect();
    for (value, channel_num, channel_type) in CHANNELS {
        let format = ChannelFormat::new(channel_num, channel_type).unwrap();
        let bytes = ColorData::from(format).pixel_byte();
        let image =
            BaseImage::from_raw(1, 1, format.into(), bytes, data[..bytes].to_vec()).unwrap();
        let expected = Dds {
            flags: REQUIRED_FLAGS | PITCH,
            pitch: bytes as u32,
            ..Dds::four_cc(value, (1, 1), &data[..bytes])
        };
        assert_eq!(encode(&image).unwrap(), expected.build());
    }
    // 1成分が8ビットの形式は、先頭のバイトが赤になるマスクで表す。
    let masks = [0xff, 0xff00, 0xff_0000, 0xff00_0000];
    for num in 1..=4_u8 {
        let format = ChannelFormat::new(num, ChannelType::U8).unwrap();
        let data = &data[..num.into()];
        let image = BaseImage::from_raw(1, 1, format.into(), num.into(), data.to_vec()).unwrap();
        let mut expected = Dds {
            flags: REQUIRED_FLAGS | PITCH,
            pitch: num.into(),
            ..Dds::masks(u32::from(num) * 8, [0; 4], (1, 1), data)
        };
        expected.masks[..num.into()].copy_from_slice(&masks[..num.into()]);
        if num == 4 {
            expected.pixel_flags |= ALPHA_PIXELS;
            expected.caps |= CAPS_ALPHA;
        }
        let file = encode(&image).unwrap();
        assert_eq!(file, expected.build());
        assert_eq!(argb_pixels(&base_image(&file)), argb_pixels(&image));
    }
    for channel_type in [ChannelType::U16, ChannelType::F16, ChannelType::F32] {
        let format = ChannelFormat::new(3, channel_type).unwrap();
        let error = encode(&BaseImage::new(1, 1, format.into()).unwrap()).unwrap_err();
        assert!(matches!(
            error,
            ImageFileError::Unsupported { format: "DDS", .. }
        ));
    }
}

#[test]
fn パレットを色に変換して保存する() {
    let pixel_flags = RGB | ALPHA_PIXELS;
    let caps = CAPS_TEXTURE | CAPS_ALPHA;
    for (color_data, alpha_mask, pixel_flags, caps, pixels) in [
        (
            ColorData::PAL8,
            0,
            RGB,
            CAPS_TEXTURE,
            [0xff07_0102, 0xff00_0102],
        ),
        (
            ColorData::PAL8_ALPHA,
            0xff00_0000,
            pixel_flags,
            caps,
            [0x0307_0102, 0x0300_0102],
        ),
    ] {
        let mut image = BaseImage::from_raw(2, 1, color_data, 2, vec![7, 0]).unwrap();
        *image.palette_mut().unwrap() =
            Palette::new(std::array::from_fn(|i| ColorU8::new(i as u8, 1, 2, 3)));
        let data = dwords(&pixels);
        let expected = Dds {
            flags: REQUIRED_FLAGS | PITCH,
            pitch: 8,
            pixel_flags,
            caps,
            ..Dds::masks(32, [0xff_0000, 0xff00, 0xff, alpha_mask], (2, 1), &data)
        };
        assert_eq!(encode(&image).unwrap(), expected.build());
    }
}

#[test]
fn テクスチャを保存する() {
    let data: Vec<u8> = (0..240).collect();
    // 5×4のブロックは、横に2個。
    for (name, format, block) in DXT {
        let data = data[..block * 2].to_vec();
        let image = TextureImage::new(format.into(), 5, 4, 1, false, data.clone()).unwrap();
        let expected = Dds {
            flags: REQUIRED_FLAGS | LINEAR_SIZE,
            pitch: block as u32 * 2,
            ..Dds::four_cc(four_cc(name), (5, 4), &data)
        };
        assert_eq!(encode_texture(&image).unwrap(), expected.build());
    }

    // キューブマップとミップマップ。1行のバイト数は、最も大きい画像のもの。
    let format = TextureFormat::from(CompressedFormat::Dxt1);
    let image = TextureImage::new(format, 8, 4, 4, true, data.clone()).unwrap();
    let expected = Dds {
        flags: REQUIRED_FLAGS | LINEAR_SIZE | MIP_MAP_COUNT,
        pitch: 16,
        mip_map_count: 4,
        caps: CAPS_TEXTURE | CAPS_COMPLEX | CAPS_MIP_MAP,
        caps2: CUBE_MAP,
        ..Dds::four_cc(four_cc(b"DXT1"), (8, 4), &data)
    };
    let file = encode_texture(&image).unwrap();
    assert_eq!(file, expected.build());
    let loaded = texture_image(&file);
    assert_eq!((loaded.mip_map_count(), loaded.graph_data_count()), (4, 6));
    assert_eq!(loaded.data(), data);

    for (value, format) in [
        (98, CompressedFormat::Bc7Unorm),
        (99, CompressedFormat::Bc7UnormSrgb),
    ] {
        for (cube_map, len) in [(false, 16), (true, 96)] {
            let data = data[..len].to_vec();
            let image = TextureImage::new(format.into(), 4, 4, 1, cube_map, data.clone()).unwrap();
            let mut expected = Dds {
                flags: REQUIRED_FLAGS | LINEAR_SIZE,
                pitch: 16,
                dx10: Some([value, 3, 0, 1, 0]),
                ..Dds::four_cc(four_cc(b"DX10"), (4, 4), &data)
            };
            if cube_map {
                expected.caps |= CAPS_COMPLEX;
                expected.caps2 = CUBE_MAP;
                expected.dx10 = Some([value, 3, 4, 1, 0]);
            }
            assert_eq!(encode_texture(&image).unwrap(), expected.build());
        }
    }

    // 圧縮していない形式。2×2と1×1。
    let image =
        TextureImage::new(ColorData::XRGB8.into(), 2, 2, 2, false, data[..20].to_vec()).unwrap();
    let expected = Dds {
        flags: REQUIRED_FLAGS | PITCH | MIP_MAP_COUNT,
        pitch: 8,
        mip_map_count: 2,
        caps: CAPS_TEXTURE | CAPS_COMPLEX | CAPS_MIP_MAP,
        ..Dds::masks(32, [0xff_0000, 0xff00, 0xff, 0], (2, 2), &data[..20])
    };
    assert_eq!(encode_texture(&image).unwrap(), expected.build());
}

#[test]
fn 高さより後の行は保存しない() {
    let image = BaseImage::from_raw(1, 1, ColorData::ARGB8, 4, vec![1; 12]).unwrap();
    assert_eq!(encode(&image).unwrap().len(), 128 + 4);
}

#[test]
fn 圧縮形式の全体のバイト数を書く() {
    // 4×8は縦に2ブロックなので、8バイトのブロックが2個。
    let format = CompressedFormat::Dxt1.into();
    let image = TextureImage::new(format, 4, 8, 1, false, vec![7; 16]).unwrap();
    let expected = Dds {
        flags: REQUIRED_FLAGS | LINEAR_SIZE,
        pitch: 16,
        ..Dds::four_cc(four_cc(b"DXT1"), (4, 8), &[7; 16])
    };
    assert_eq!(encode_texture(&image).unwrap(), expected.build());
}
