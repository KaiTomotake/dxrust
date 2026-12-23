//! 色の値と画素の形式の試験。

mod common;

use common::rgba;
use dxrust_core::{
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    ColorU8,
    ImageError,
    PackedFormat,
    Palette,
    get_color,
};

/// 原典の`Create…ColorData`が設定する、ビット数、赤、緑、青、アルファ、無効ビットのマスク。
const FORMATS: [(PackedFormat, u8, [u32; 5]); 12] = [
    (
        PackedFormat::XRGB8,
        32,
        [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0, 0xff00_0000],
    ),
    (
        PackedFormat::ARGB8,
        32,
        [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000, 0],
    ),
    (
        PackedFormat::RGBA8,
        32,
        [0xff00_0000, 0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0],
    ),
    (
        PackedFormat::ABGR8,
        32,
        [0x0000_00ff, 0x0000_ff00, 0x00ff_0000, 0xff00_0000, 0],
    ),
    (
        PackedFormat::BGRA8,
        32,
        [0x0000_ff00, 0x00ff_0000, 0xff00_0000, 0x0000_00ff, 0],
    ),
    (PackedFormat::RGB8, 24, [0xff_0000, 0xff00, 0xff, 0, 0]),
    (PackedFormat::BGR8, 24, [0xff, 0xff00, 0xff_0000, 0, 0]),
    (PackedFormat::ARGB4, 16, [0x0f00, 0x00f0, 0x000f, 0xf000, 0]),
    (
        PackedFormat::A1R5G5B5,
        16,
        [0x7c00, 0x03e0, 0x001f, 0x8000, 0],
    ),
    (
        PackedFormat::X1R5G5B5,
        16,
        [0x7c00, 0x03e0, 0x001f, 0, 0x8000],
    ),
    (
        PackedFormat::R5G5B5A1,
        16,
        [0xf800, 0x07c0, 0x003e, 0x0001, 0],
    ),
    (PackedFormat::R5G6B5, 16, [0xf800, 0x07e0, 0x001f, 0, 0]),
];

#[test]
fn 用意した形式のマスクが原典と一致する() {
    for (format, depth, [red, green, blue, alpha, none]) in FORMATS {
        assert_eq!(format.color_bit_depth(), depth, "{format:?}");
        assert_eq!(format.pixel_byte(), usize::from(depth / 8), "{format:?}");
        assert_eq!(format.red_mask(), red, "{format:?}");
        assert_eq!(format.green_mask(), green, "{format:?}");
        assert_eq!(format.blue_mask(), blue, "{format:?}");
        assert_eq!(format.alpha_mask(), alpha, "{format:?}");
        assert_eq!(format.none_mask(), none, "{format:?}");
        // マスクから作った形式と等しい。
        assert_eq!(
            PackedFormat::new(depth, red, green, blue, alpha),
            Ok(format)
        );
        let color_data = ColorData::from(format);
        assert_eq!(color_data.pixel_byte(), usize::from(depth / 8));
        assert_eq!(color_data.has_alpha(), alpha != 0);
    }
}

#[test]
fn 名前付きのcolor_dataが対応する形式を持つ() {
    let expected = [
        (ColorData::XRGB8, PackedFormat::XRGB8),
        (ColorData::ARGB8, PackedFormat::ARGB8),
        (ColorData::RGBA8, PackedFormat::RGBA8),
        (ColorData::ABGR8, PackedFormat::ABGR8),
        (ColorData::BGRA8, PackedFormat::BGRA8),
        (ColorData::RGB8, PackedFormat::RGB8),
        (ColorData::BGR8, PackedFormat::BGR8),
        (ColorData::ARGB4, PackedFormat::ARGB4),
        (ColorData::A1R5G5B5, PackedFormat::A1R5G5B5),
        (ColorData::X1R5G5B5, PackedFormat::X1R5G5B5),
        (ColorData::R5G5B5A1, PackedFormat::R5G5B5A1),
        (ColorData::R5G6B5, PackedFormat::R5G6B5),
    ];
    for (color_data, format) in expected {
        assert_eq!(color_data, ColorData::Packed(format));
    }
    for (color_data, channel_type, bytes) in [
        (ColorData::ARGBF16, ChannelType::F16, 8),
        (ColorData::ARGBF32, ChannelType::F32, 16),
    ] {
        let format = ChannelFormat::new(4, channel_type).unwrap();
        assert_eq!(color_data, ColorData::from(format));
        assert_eq!(color_data.pixel_byte(), bytes);
        assert!(color_data.has_alpha());
    }
    assert_eq!(ColorData::PAL8.pixel_byte(), 1);
    assert!(!ColorData::PAL8.has_alpha());
    assert!(ColorData::PAL8_ALPHA.has_alpha());
}

#[test]
fn 画素の並びが違う形式は等しくない() {
    for (index, (a, ..)) in FORMATS.iter().enumerate() {
        for (b, ..) in &FORMATS[index + 1..] {
            assert_ne!(a, b);
        }
    }
    assert_ne!(ColorData::PAL8, ColorData::PAL8_ALPHA);
    assert_ne!(ColorData::ARGBF16, ColorData::ARGBF32);
}

#[test]
fn 不正なマスクを拒否する() {
    let invalid = [
        // ビット数。
        (0, [1, 2, 4, 0]),
        (8, [0xe0, 0x1c, 0x03, 0]),
        (15, [0x7c00, 0x03e0, 0x001f, 0]),
        (33, [0xff_0000, 0xff00, 0xff, 0]),
        // 全てのマスクが0。
        (32, [0, 0, 0, 0]),
        // ビットが連続していない。
        (16, [0xf800, 0x0760, 0x001f, 0]),
        (32, [0x8000_0001, 0xff00, 0xfe, 0]),
        // 重なっている。
        (16, [0xf800, 0x0fe0, 0x001f, 0]),
        (32, [0xff_0000, 0xff00, 0xff, 0x0080_0000]),
        // ビット数に収まらない。
        (16, [0x1_f000, 0x07e0, 0x001f, 0]),
        (24, [0xff_0000, 0xff00, 0xff, 0xff00_0000]),
    ];
    for (depth, [r, g, b, a]) in invalid {
        assert_eq!(
            PackedFormat::new(depth, r, g, b, a),
            Err(ImageError::InvalidMask),
            "{depth} {r:#x} {g:#x} {b:#x} {a:#x}"
        );
    }
    // 境界の値。
    assert!(PackedFormat::new(32, u32::MAX, 0, 0, 0).is_ok());
    assert!(PackedFormat::new(16, 0, 0, 0, 1).is_ok());
}

#[test]
fn 成分の数は1から4() {
    for channel_num in [0, 5, 255] {
        assert_eq!(
            ChannelFormat::new(channel_num, ChannelType::U8),
            Err(ImageError::InvalidChannelNum(channel_num))
        );
    }
    for (channel_num, channel_type, bytes) in [
        (1, ChannelType::U8, 1),
        (3, ChannelType::U8, 3),
        (2, ChannelType::U16, 4),
        (3, ChannelType::F16, 6),
        (4, ChannelType::F32, 16),
    ] {
        let format = ChannelFormat::new(channel_num, channel_type).unwrap();
        assert_eq!(format.channel_num(), channel_num);
        assert_eq!(format.channel_type(), channel_type);
        assert_eq!(format.pixel_byte(), bytes);
        assert_eq!(ColorData::from(format).has_alpha(), channel_num == 4);
    }
}

/// 期待値は、`GetColor3`の式を手で計算した。
#[test]
fn 色を各形式の値にする() {
    // 0x12 = 0001_0010、0xb4 = 1011_0100、0x5e = 0101_1110、0x80 = 1000_0000
    let color = rgba(0x12, 0xb4, 0x5e, 0x80);
    for (format, code) in [
        (PackedFormat::XRGB8, 0xff12_b45e),
        (PackedFormat::ARGB8, 0x8012_b45e),
        (PackedFormat::RGBA8, 0x12b4_5e80),
        (PackedFormat::ABGR8, 0x805e_b412),
        (PackedFormat::BGRA8, 0x5eb4_1280),
        (PackedFormat::RGB8, 0x0012_b45e),
        (PackedFormat::BGR8, 0x005e_b412),
        (PackedFormat::ARGB4, 0x81b5),
        (PackedFormat::A1R5G5B5, 0b1_00010_10110_01011),
        (PackedFormat::X1R5G5B5, 0b1_00010_10110_01011),
        (
            PackedFormat::R5G5B5A1,
            (0b00010 << 11) | (0b10110 << 6) | (0b01011 << 1) | 0b1,
        ),
        (
            PackedFormat::R5G6B5,
            (0b00010 << 11) | (0b101101 << 5) | 0b01011,
        ),
    ] {
        assert_eq!(format.encode(color), code, "{format:?}");
    }
    // アルファが0x7fなら、1ビットでは0になる。
    let color = rgba(0x12, 0xb4, 0x5e, 0x7f);
    assert_eq!(PackedFormat::A1R5G5B5.encode(color) >> 15, 0);
}

/// 期待値は、`GetColor5`の`値 * 255 / 最大値`を手で計算した。
#[test]
fn 各形式の値を色にする() {
    for (format, code, color) in [
        (
            PackedFormat::XRGB8,
            0x0012_b45e,
            rgba(0x12, 0xb4, 0x5e, 255),
        ),
        (
            PackedFormat::ARGB8,
            0x8012_b45e,
            rgba(0x12, 0xb4, 0x5e, 0x80),
        ),
        (
            PackedFormat::RGBA8,
            0x12b4_5e80,
            rgba(0x12, 0xb4, 0x5e, 0x80),
        ),
        (
            PackedFormat::ABGR8,
            0x805e_b412,
            rgba(0x12, 0xb4, 0x5e, 0x80),
        ),
        (
            PackedFormat::BGRA8,
            0x5eb4_1280,
            rgba(0x12, 0xb4, 0x5e, 0x80),
        ),
        (PackedFormat::RGB8, 0x0012_b45e, rgba(0x12, 0xb4, 0x5e, 255)),
        (PackedFormat::BGR8, 0x005e_b412, rgba(0x12, 0xb4, 0x5e, 255)),
        // 8 * 17、1 * 17、11 * 17、5 * 17
        (PackedFormat::ARGB4, 0x81b5, rgba(17, 187, 85, 136)),
        // 2 * 255 / 31 = 16、22 * 255 / 31 = 180、11 * 255 / 31 = 90
        (
            PackedFormat::A1R5G5B5,
            0b0_00010_10110_01011,
            rgba(16, 180, 90, 0),
        ),
        (
            PackedFormat::X1R5G5B5,
            0b0_00010_10110_01011,
            rgba(16, 180, 90, 255),
        ),
        (
            PackedFormat::R5G5B5A1,
            (0b00010 << 11) | (0b10110 << 6) | (0b01011 << 1) | 0b1,
            rgba(16, 180, 90, 255),
        ),
        // 45 * 255 / 63 = 182
        (
            PackedFormat::R5G6B5,
            (0b00010 << 11) | (0b101101 << 5) | 0b01011,
            rgba(16, 182, 90, 255),
        ),
    ] {
        assert_eq!(format.decode(code), color, "{format:?}");
    }
}

#[test]
fn 値を別の形式の値に変換する() {
    // 5ビットの22は6ビットで22 * 63 / 31 = 44になる。
    assert_eq!(
        PackedFormat::A1R5G5B5.convert(0b1_00010_10110_01011, PackedFormat::R5G6B5),
        (0b00010 << 11) | (0b101100 << 5) | 0b01011
    );
    // アルファがない形式からは、不透明にする。
    assert_eq!(
        PackedFormat::R5G6B5.convert(
            (0b00010 << 11) | (0b101101 << 5) | 0b01011,
            PackedFormat::ARGB4
        ),
        0b1111_0001_1011_0101
    );
    assert_eq!(
        PackedFormat::ARGB8.convert(0x8012_b45e, PackedFormat::ABGR8),
        0x805e_b412
    );
    // 使わないビットは1にする。
    assert_eq!(
        PackedFormat::ARGB8.convert(0x0012_b45e, PackedFormat::XRGB8),
        0xff12_b45e
    );
}

#[test]
fn 八ビットより広い成分とない成分を変換する() {
    let a2r10g10b10 =
        PackedFormat::new(32, 0x3ff0_0000, 0x000f_fc00, 0x0000_03ff, 0xc000_0000).unwrap();
    // 0xffは1023、0x80は128 * 1023 / 255 = 513。
    assert_eq!(
        a2r10g10b10.encode(rgba(0xff, 0x80, 0, 0x80)),
        (2 << 30) | (1023 << 20) | (513 << 10)
    );
    assert_eq!(
        a2r10g10b10.decode((2 << 30) | (1023 << 20) | (513 << 10) | 3),
        // 2 * 255 / 3 = 170、513 >> 2 = 128、3 >> 2 = 0
        rgba(255, 128, 0, 170)
    );
    // 緑と青がない形式。
    let red_only = PackedFormat::new(16, 0x00ff, 0, 0, 0).unwrap();
    assert_eq!(red_only.decode(0x0040), rgba(0x40, 255, 255, 255));
    assert_eq!(red_only.encode(rgba(0x40, 1, 2, 3)), 0xff40);
    assert_eq!(red_only.convert(0x0040, PackedFormat::ARGB8), 0xff40_ffff);
    let whole = PackedFormat::new(32, u32::MAX, 0, 0, 0).unwrap();
    assert_eq!(whole.encode(rgba(255, 0, 0, 0)), u32::MAX);
    assert_eq!(whole.decode(0x80ff_ffff).r, 0x80);
}

#[test]
fn 色の値を作る() {
    let color = get_color(0x12, 0x34, 0x56);
    assert_eq!(
        (color.r, color.g, color.b, color.a),
        (0x12, 0x34, 0x56, 255)
    );
    assert_eq!(color.to_argb(), 0xff12_3456);
    assert_eq!(
        ColorU8::from_argb(0x7812_3456),
        rgba(0x12, 0x34, 0x56, 0x78)
    );
    let color = ColorF::new(0.1, 0.2, 0.3, 0.4);
    assert_eq!((color.r, color.g, color.b, color.a), (0.1, 0.2, 0.3, 0.4));
}

#[test]
fn 灰色のパレット() {
    let palette = Palette::gray();
    for level in 0..=255 {
        assert_eq!(palette[level], rgba(level, level, level, 255));
    }
}

#[test]
fn 既定のパレット() {
    let palette = Palette::default();
    assert_eq!(palette[0], rgba(0, 0, 0, 255));
    assert_eq!(palette[255], rgba(255, 255, 255, 255));
    // 0b10_011_001: 赤は1 * 255 / 7 = 36、緑は3 * 255 / 7 = 109、青は2 * 255 / 3 = 170
    assert_eq!(palette[0b10_011_001], rgba(36, 109, 170, 255));
    // 全ての番号が違う色になる。
    let mut colors = palette.colors().map(ColorU8::to_argb).to_vec();
    colors.sort_unstable();
    colors.dedup();
    assert_eq!(colors.len(), 256);
}

#[test]
fn 最も近いパレットの色を選ぶ() {
    let mut palette = Palette::new([rgba(0, 0, 0, 255); 256]);
    palette[10] = rgba(255, 0, 0, 0);
    palette[20] = rgba(0, 255, 0, 255);
    palette[30] = rgba(0, 0, 255, 255);
    palette[40] = rgba(100, 100, 100, 255);
    palette[255] = rgba(255, 255, 255, 255);
    assert_eq!(palette.nearest(rgba(250, 10, 10, 255)), 10);
    assert_eq!(palette.nearest(rgba(10, 250, 10, 255)), 20);
    assert_eq!(palette.nearest(rgba(10, 10, 250, 255)), 30);
    assert_eq!(palette.nearest(rgba(255, 255, 254, 0)), 255);
    // 距離の2乗は、0番までが49 * 49 * 3、40番までが51 * 51 * 3。
    assert_eq!(palette.nearest(rgba(49, 49, 49, 255)), 0);
    assert_eq!(palette.nearest(rgba(51, 51, 51, 255)), 40);
    // 距離が同じなら、小さい番号を選ぶ。
    assert_eq!(palette.nearest(rgba(50, 50, 50, 255)), 0);
}

#[test]
fn 距離は成分の差の2乗の和になる() {
    let gray = rgba(100, 100, 100, 255);
    let mut palette = Palette::new([rgba(0, 0, 0, 255); 256]);
    // 6 * 6 = 36と、4 * 4 * 2 = 32。差の和は6と8で、大小が逆になる。
    palette[1] = rgba(106, 100, 100, 255);
    palette[2] = rgba(104, 104, 100, 255);
    assert_eq!(palette.nearest(gray), 2);
    // 成分によって重みは変わらない。
    let near = [
        rgba(106, 100, 100, 255),
        rgba(100, 106, 100, 255),
        rgba(100, 100, 106, 255),
    ];
    let far = [
        rgba(107, 100, 100, 255),
        rgba(100, 107, 100, 255),
        rgba(100, 100, 107, 255),
    ];
    for near in near {
        let mut palette = Palette::new([rgba(0, 0, 0, 255); 256]);
        for (index, far) in (1..).zip(far) {
            palette[index] = far;
        }
        palette[9] = near;
        assert_eq!(palette.nearest(gray), 9, "{near:?}");
    }
}
