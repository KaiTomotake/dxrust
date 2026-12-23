//! TIFF形式の試験。期待値は、TIFF 6.0と、BigTIFFの仕様から決める。

mod common;

use common::{
    BitWriter,
    argb_pixels,
    assert_invalid_data,
    assert_invalid_size,
    assert_no_panic,
    assert_truncated,
    assert_unsupported,
    base_image,
    jpeg_scan,
    jpeg_tables,
    load,
    zlib_stored,
};
use dxrust_codec::image::{ImageFileError, image_size};
use dxrust_core::ColorData;

// タグの番号。
const WIDTH: u16 = 256;
const HEIGHT: u16 = 257;
const BITS: u16 = 258;
const COMPRESSION: u16 = 259;
const PHOTOMETRIC: u16 = 262;
const FILL_ORDER: u16 = 266;
const STRIP_OFFSETS: u16 = 273;
const ORIENTATION: u16 = 274;
const SAMPLES: u16 = 277;
const ROWS_PER_STRIP: u16 = 278;
const STRIP_BYTE_COUNTS: u16 = 279;
const PLANAR: u16 = 284;
const T4_OPTIONS: u16 = 292;
const PREDICTOR: u16 = 317;
const COLOR_MAP: u16 = 320;
const TILE_WIDTH: u16 = 322;
const TILE_LENGTH: u16 = 323;
const TILE_OFFSETS: u16 = 324;
const TILE_BYTE_COUNTS: u16 = 325;
const INK_SET: u16 = 332;
const EXTRA_SAMPLES: u16 = 338;
const SAMPLE_FORMAT: u16 = 339;
const JPEG_TABLES: u16 = 347;
const YCBCR_COEFFICIENTS: u16 = 529;
const YCBCR_SUB_SAMPLING: u16 = 530;
const REFERENCE_BLACK_WHITE: u16 = 532;

/// 圧縮しないデータが足りないときの理由。
const SHORT_DATA: &str = "区画のデータが大きさに対して足りません";

// タグの値の型。
const BYTE: u16 = 1;
const SHORT: u16 = 3;
const LONG: u16 = 4;
const RATIONAL: u16 = 5;
const UNDEFINED: u16 = 7;
const LONG8: u16 = 16;

#[derive(Clone, Copy, Debug)]
struct Layout {
    big_endian: bool,
    /// BigTIFFか。
    big: bool,
}

const LITTLE: Layout = Layout {
    big_endian: false,
    big: false,
};

/// 整数の型、整数の値の一覧を、タグの番号に対応させる。`RATIONAL`は、分子と分母を並べる。
#[derive(Clone)]
struct Tiff {
    layout: Layout,
    tags: Vec<(u16, u16, Vec<u64>)>,
    chunks: Vec<Vec<u8>>,
}

impl Tiff {
    /// 圧縮しない1つのストリップの画像。
    fn new(width: u64, height: u64, photometric: u64, bits: &[u64], data: &[u8]) -> Self {
        Self {
            layout: LITTLE,
            tags: vec![
                (WIDTH, SHORT, vec![width]),
                (HEIGHT, SHORT, vec![height]),
                (BITS, SHORT, bits.to_vec()),
                (PHOTOMETRIC, SHORT, vec![photometric]),
                (SAMPLES, SHORT, vec![bits.len() as u64]),
            ],
            chunks: vec![data.to_vec()],
        }
    }

    fn with(self, tag: u16, values: &[u64]) -> Self {
        self.with_type(tag, SHORT, values)
    }

    fn with_type(mut self, tag: u16, kind: u16, values: &[u64]) -> Self {
        self.tags.retain(|(other, ..)| *other != tag);
        self.tags.push((tag, kind, values.to_vec()));
        self
    }

    fn without(mut self, tag: u16) -> Self {
        self.tags.retain(|(other, ..)| *other != tag);
        self
    }

    fn chunks(mut self, chunks: &[&[u8]]) -> Self {
        self.chunks = chunks.iter().map(|chunk| chunk.to_vec()).collect();
        self
    }

    fn layout(mut self, layout: Layout) -> Self {
        self.layout = layout;
        self
    }

    fn put(&self, file: &mut Vec<u8>, value: u64, size: usize) {
        if self.layout.big_endian {
            file.extend(&value.to_be_bytes()[8 - size..]);
        } else {
            file.extend(&value.to_le_bytes()[..size]);
        }
    }

    fn build(&self) -> Vec<u8> {
        let word = if self.layout.big { 8 } else { 4 };
        let mut file = if self.layout.big_endian { b"MM" } else { b"II" }.to_vec();
        if self.layout.big {
            self.put(&mut file, 43, 2);
            self.put(&mut file, 8, 2);
            self.put(&mut file, 0, 2);
        } else {
            self.put(&mut file, 42, 2);
        }
        let pixels: usize = self.chunks.iter().map(Vec::len).sum();
        let directory = file.len() + word + pixels;
        self.put(&mut file, directory as u64, word);
        let (mut offsets, mut counts) = (Vec::new(), Vec::new());
        for chunk in &self.chunks {
            offsets.push(file.len() as u64);
            counts.push(chunk.len() as u64);
            file.extend(chunk);
        }
        let mut tags = self.tags.clone();
        let tiled = tags.iter().any(|(tag, ..)| *tag == TILE_WIDTH);
        let (offset_tag, count_tag) = if tiled {
            (TILE_OFFSETS, TILE_BYTE_COUNTS)
        } else {
            (STRIP_OFFSETS, STRIP_BYTE_COUNTS)
        };
        for (tag, values) in [(offset_tag, offsets), (count_tag, counts)] {
            if tags.iter().all(|(other, ..)| *other != tag) {
                tags.push((tag, if self.layout.big { LONG8 } else { LONG }, values));
            }
        }
        tags.sort_by_key(|(tag, ..)| *tag);
        let count_size = if self.layout.big { 8 } else { 2 };
        self.put(&mut file, tags.len() as u64, count_size);
        let mut values_offset = file.len() + tags.len() * (4 + word * 2) + word;
        let mut rest = Vec::new();
        for (tag, kind, values) in &tags {
            let (size, count) = match *kind {
                BYTE | UNDEFINED => (1, values.len()),
                SHORT => (2, values.len()),
                LONG8 => (8, values.len()),
                RATIONAL => (4, values.len() / 2),
                _ => (4, values.len()),
            };
            self.put(&mut file, (*tag).into(), 2);
            self.put(&mut file, (*kind).into(), 2);
            self.put(&mut file, count as u64, word);
            let mut data = Vec::new();
            for value in values {
                self.put(&mut data, *value, size);
            }
            if data.len() <= word {
                data.resize(word, 0);
                file.extend(data);
            } else {
                self.put(&mut file, values_offset as u64, word);
                values_offset += data.len();
                rest.extend(data);
            }
        }
        // 次の画像はない。
        self.put(&mut file, 0, word);
        file.extend(rest);
        file
    }
}

fn gray(values: &[u8]) -> Vec<u32> {
    let opaque = |value: &u8| 0xff00_0000 + u32::from(*value) * 0x01_0101;
    values.iter().map(opaque).collect()
}

#[track_caller]
fn assert_image(tiff: &Tiff, (width, height): (u32, u32), expected: &[u32]) {
    let image = base_image(&tiff.build());
    assert_eq!((image.width(), image.height()), (width, height));
    assert_eq!(image.color_data(), ColorData::ARGB8);
    assert_eq!(argb_pixels(&image), expected);
}

/// `InvalidData`になり、その理由も一致することを確かめる。
#[track_caller]
fn assert_invalid_reason(tiff: &Tiff, expected: &str) {
    match load(&tiff.build()) {
        Err(ImageFileError::InvalidData { reason, .. }) => assert_eq!(reason, expected),
        result => panic!("{result:?}"),
    }
}

#[test]
fn バイト順とbigtiffを読む() {
    for big_endian in [false, true] {
        for big in [false, true] {
            let layout = Layout { big_endian, big };
            let bytes = |values: &[u16]| -> Vec<u8> {
                let order = if big_endian {
                    u16::to_be_bytes
                } else {
                    u16::to_le_bytes
                };
                values.iter().flat_map(|value| order(*value)).collect()
            };
            // 値がタグに収まる場合と、収まらない場合がある。
            let data = bytes(&[0x12ff, 0x3480, 0x5600, 0xff00, 0x00ff, 0x7f12]);
            let tiff = Tiff::new(2, 1, 2, &[16; 3], &data).layout(layout);
            assert_image(&tiff, (2, 1), &[0xff12_3456, 0xffff_007f]);
            let tiff = Tiff::new(3, 2, 1, &[16], &data).layout(layout);
            let expected = gray(&[0x12, 0x34, 0x56, 0xff, 0x00, 0x7f]);
            assert_image(&tiff, (3, 2), &expected);
            // 差分は、バイト順に従って16ビットのまま足す。
            let data = bytes(&[0x12ff, 0x0101, 0xff00, 0x8000, 0x8001, 0x00ff]);
            let tiff = Tiff::new(3, 2, 1, &[16], &zlib_stored(&data))
                .with(COMPRESSION, &[8])
                .with(PREDICTOR, &[2])
                .layout(layout);
            // 0x12ff, 0x1400, 0x1300、0x8000, 0x0001, 0x0100。
            let expected = gray(&[0x12, 0x14, 0x13, 0x80, 0x00, 0x01]);
            assert_image(&tiff, (3, 2), &expected);
        }
    }
}

#[test]
fn タグの整数の型を区別しない() {
    let data: Vec<u8> = (1..=6).collect();
    let tiff = Tiff::new(3, 2, 1, &[8], &data);
    for kind in [BYTE, LONG] {
        let tiff = tiff
            .clone()
            .with_type(WIDTH, kind, &[3])
            .with_type(HEIGHT, kind, &[2])
            .with_type(BITS, kind, &[8]);
        assert_image(&tiff, (3, 2), &gray(&data));
    }
    // 符号付き整数は使えない。
    assert_invalid_data(&tiff.clone().with_type(WIDTH, 8, &[3]).build());
    // 整数でない型。
    assert_invalid_data(&tiff.with_type(WIDTH, RATIONAL, &[3, 1]).build());
}

#[test]
fn グレースケールを読む() {
    // 行は、バイトの境目から始まる。
    let cases: [(u64, u64, &[u8], &[u8]); 4] = [
        (
            10,
            1,
            &[0b1010_0110, 0b0100_0000, 0b0000_0001, 0b1000_0000],
            &[
                255, 0, 255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 255, 255, 0,
            ],
        ),
        (
            5,
            2,
            &[0b0001_1011, 0b1000_0000, 0b1110_0100, 0b0100_0000],
            &[0, 85, 170, 255, 170, 255, 170, 85, 0, 85],
        ),
        (
            3,
            4,
            &[0x0f, 0x70, 0x1e, 0x80],
            &[0, 255, 119, 17, 238, 136],
        ),
        (3, 8, &[0, 1, 254, 255, 7, 8], &[0, 1, 254, 255, 7, 8]),
    ];
    for (width, bits, data, expected) in cases {
        let size = (width as u32, 2);
        let tiff = Tiff::new(width, 2, 1, &[bits], data);
        assert_image(&tiff, size, &gray(expected));
        // 0が白を表す形式。
        let inverted: Vec<u8> = expected.iter().map(|value| 255 - value).collect();
        let tiff = Tiff::new(width, 2, 0, &[bits], data);
        assert_image(&tiff, size, &gray(&inverted));
    }
    // 0が白を表す16ビット。
    let tiff = Tiff::new(2, 1, 0, &[16], &[0xff, 0x12, 0x00, 0xff]);
    assert_image(&tiff, (2, 1), &gray(&[0xed, 0x00]));
    // ビット数と成分の数の既定値は1。
    let tiff = Tiff::new(8, 1, 1, &[1], &[0b0110_0001])
        .without(BITS)
        .without(SAMPLES);
    let expected = gray(&[0, 255, 255, 0, 0, 0, 0, 255]);
    assert_image(&tiff, (8, 1), &expected);
}

#[test]
fn フルカラーを読む() {
    let tiff = Tiff::new(2, 1, 2, &[8; 3], &[1, 2, 3, 4, 5, 6]);
    assert_image(&tiff, (2, 1), &[0xff01_0203, 0xff04_0506]);
    // 4ビットの成分が続けて並ぶ。
    let tiff = Tiff::new(2, 1, 2, &[4; 3], &[0x0f, 0x71, 0x2e]);
    assert_image(&tiff, (2, 1), &[0xff00_ff77, 0xff11_22ee]);
    // 1ビットの成分。
    let tiff = Tiff::new(2, 1, 2, &[1; 3], &[0b1000_1100]);
    assert_image(&tiff, (2, 1), &[0xffff_0000, 0xff00_ffff]);
    // CMYKは、(255 - C) * (255 - K) / 255。
    let data = [0, 55, 255, 0, 0, 55, 155, 127];
    let tiff = Tiff::new(2, 1, 5, &[8; 4], &data);
    assert_image(&tiff, (2, 1), &[0xffff_c800, 0xff80_6432]);
    let data = data.map(|value| [0xaa, value]).concat();
    let tiff = Tiff::new(2, 1, 5, &[16; 4], &data).with(INK_SET, &[1]);
    assert_image(&tiff, (2, 1), &[0xffff_c800, 0xff80_6432]);
}

#[test]
fn アルファを読む() {
    let rgba = [200, 100, 50, 128, 200, 100, 50, 0];
    let tiff = Tiff::new(2, 1, 2, &[8; 4], &rgba);
    let straight = [0x80c8_6432, 0x00c8_6432];
    // 色に掛けていないアルファと、意味を書いていない4つ目の成分。
    assert_image(&tiff, (2, 1), &straight);
    for extra in [0, 2] {
        let tiff = tiff.clone().with(EXTRA_SAMPLES, &[extra]);
        assert_image(&tiff, (2, 1), &straight);
    }
    // 色に掛けてあるアルファは、100 * 255 / 128 = 199のように割って戻す。
    let data = [100, 50, 25, 128, 9, 8, 7, 255];
    let tiff = Tiff::new(2, 1, 2, &[8; 4], &data).with(EXTRA_SAMPLES, &[1]);
    assert_image(&tiff, (2, 1), &[0x80c7_6331, 0xff09_0807]);

    let data = [10, 20, 30, 40];
    let tiff = Tiff::new(2, 1, 1, &[8; 2], &data);
    let straight = [0x140a_0a0a, 0x281e_1e1e];
    assert_image(&tiff.clone().with(EXTRA_SAMPLES, &[2]), (2, 1), &straight);
    // 10 * 255 / 20 = 127、30 * 255 / 40 = 191。
    let expected = [0x147f_7f7f, 0x28bf_bfbf];
    assert_image(&tiff.clone().with(EXTRA_SAMPLES, &[1]), (2, 1), &expected);
    // 白を0とする形式では、アルファは反転しない。
    let inverted = Tiff::new(2, 1, 0, &[8; 2], &data).with(EXTRA_SAMPLES, &[2]);
    assert_image(&inverted, (2, 1), &[0x14f5_f5f5, 0x28e1_e1e1]);
    // グレースケールの、意味の分からない成分は使わない。
    for tiff in [tiff.clone(), tiff.with(EXTRA_SAMPLES, &[0])] {
        assert_image(&tiff, (2, 1), &gray(&[10, 30]));
    }

    // アルファの後の成分は使わない。
    let data = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    let tiff = Tiff::new(2, 1, 2, &[8; 5], &data).with(EXTRA_SAMPLES, &[2, 1]);
    assert_image(&tiff, (2, 1), &[0x0401_0203, 0x0906_0708]);
}

#[test]
fn パレットを読む() {
    // 赤、緑、青ごとに、全ての色を並べる。
    let map: Vec<u64> = (0..12).map(|value| value * 0x1100 + 0xff).collect();
    let tiff = Tiff::new(3, 2, 3, &[2], &[0b0001_1000, 0b1101_0000]).with(COLOR_MAP, &map);
    let colors = [0xff00_4488, 0xff11_5599, 0xff22_66aa, 0xff33_77bb];
    let expected = [0, 1, 2, 3, 1, 0].map(|index: usize| colors[index]);
    assert_image(&tiff, (3, 2), &expected);
    // 8ビットの値を書いたファイル。
    let map: Vec<u64> = (0..12).map(|value| value * 0x11).collect();
    assert_image(&tiff.with(COLOR_MAP, &map), (3, 2), &expected);

    let map: Vec<u64> = (0..768).map(|value| (value * 7 % 256) << 8).collect();
    let tiff = Tiff::new(2, 1, 3, &[8], &[1, 255]).with(COLOR_MAP, &map);
    // (256 + 1) * 7 = 1799 = 0x707、(512 + 1) * 7 = 3591 = 0xe07、
    // 255 * 7 = 0x6f9、511 * 7 = 0xdf9、767 * 7 = 0x14f9。
    assert_image(&tiff, (2, 1), &[0xff07_0707, 0xfff9_f9f9]);

    // 余分な値は使わない。
    let long = [&map[..], &[1, 2, 3]].concat();
    assert_image(
        &tiff.with(COLOR_MAP, &long),
        (2, 1),
        &[0xff07_0707, 0xfff9_f9f9],
    );
    // 8ビットの値かどうかは、余分な値を除いて、256未満かで決める。
    let long = [vec![9; 768], vec![256]].concat();
    let small = Tiff::new(1, 1, 3, &[8], &[0]).with(COLOR_MAP, &long);
    assert_image(&small, (1, 1), &[0xff09_0909]);
    let mut map = [255; 6];
    let tiff = Tiff::new(1, 1, 3, &[1], &[0]);
    assert_image(&tiff.clone().with(COLOR_MAP, &map), (1, 1), &[0xffff_ffff]);
    map[5] = 256;
    assert_image(&tiff.with(COLOR_MAP, &map), (1, 1), &[0xff00_0000]);
    // 長さが足りない。
    let tiff = Tiff::new(2, 1, 3, &[8], &[0, 1]);
    assert_invalid_data(&tiff.build());
    assert_invalid_data(&tiff.with(COLOR_MAP, &[0; 767]).build());
}

#[test]
fn ycbcrを読む() {
    // (150, 90, 170)は、赤が150 + 1.402 * 42 = 208.9、緑が150 + 0.344 * 38 - 0.714 * 42 = 133.1、
    // 青が150 - 1.772 * 38 = 82.7。(250, 128, 200)の赤は255を超える。
    let data = [150, 90, 170, 250, 128, 200];
    let expected = [0xffd1_8553, 0xffff_c7fa];
    let tiff = Tiff::new(2, 1, 6, &[8; 3], &data);
    // 間引き方の既定値は、縦横とも2。
    assert_unsupported(&tiff.build());
    assert_unsupported(&tiff.clone().with(YCBCR_SUB_SAMPLING, &[2, 1]).build());
    let tiff = tiff.with(YCBCR_SUB_SAMPLING, &[1, 1]);
    assert_image(&tiff, (2, 1), &expected);

    let coefficients = [299, 1000, 587, 1000, 114, 1000];
    let range = [0, 1, 255, 1, 128, 1, 255, 1, 128, 1, 255, 1];
    let standard = tiff
        .clone()
        .with_type(YCBCR_COEFFICIENTS, RATIONAL, &coefficients)
        .with_type(REFERENCE_BLACK_WHITE, RATIONAL, &range);
    assert_image(&standard, (2, 1), &expected);
    // BT.709の係数、16から235の範囲、分母が0の値。
    let coefficients = [2126, 10000, 7152, 10000, 722, 10000];
    let other = tiff
        .clone()
        .with_type(YCBCR_COEFFICIENTS, RATIONAL, &coefficients);
    assert_unsupported(&other.build());
    let range = [16, 1, 235, 1, 128, 1, 240, 1, 128, 1, 240, 1];
    let other = tiff
        .clone()
        .with_type(REFERENCE_BLACK_WHITE, RATIONAL, &range);
    assert_unsupported(&other.build());
    let coefficients = [301, 1000, 587, 1000, 114, 1000];
    let other = tiff
        .clone()
        .with_type(YCBCR_COEFFICIENTS, RATIONAL, &coefficients);
    assert_unsupported(&other.build());
    let other = tiff.with_type(YCBCR_COEFFICIENTS, RATIONAL, &[0; 6]);
    assert_unsupported(&other.build());
}

#[test]
fn 分割した画像を読む() {
    // 3×5の画像の、2行ごとのストリップ。
    let data: Vec<u8> = (1..=15).collect();
    let tiff = Tiff::new(3, 5, 1, &[8], &[])
        .with(ROWS_PER_STRIP, &[2])
        .chunks(&[&data[..6], &data[6..12], &data[12..]]);
    assert_image(&tiff, (3, 5), &gray(&data));

    // 成分ごとの面を分ける。
    let (red, green, blue) = ([1, 2, 3, 4, 5, 6], [11, 12, 13, 14, 15, 16], [21; 6]);
    let tiff = Tiff::new(2, 3, 2, &[8; 3], &[])
        .with(ROWS_PER_STRIP, &[2])
        .with(PLANAR, &[2])
        .chunks(&[
            &red[..4],
            &red[4..],
            &green[..4],
            &green[4..],
            &blue[..4],
            &blue[4..],
        ]);
    let expected: Vec<u32> = (1..=6)
        .map(|v| 0xff00_0015 + v * 0x1_0100 + 0xa00)
        .collect();
    assert_image(&tiff, (2, 3), &expected);

    // 4×3のタイルを、横2×縦2に並べた5×4の画像。はみ出す部分には、99を入れる。
    let value = |x: usize, y: usize| {
        if x < 5 && y < 4 {
            (y * 5 + x) as u8
        } else {
            99
        }
    };
    let tiles: Vec<Vec<u8>> = [(0, 0), (4, 0), (0, 3), (4, 3)]
        .into_iter()
        .map(|(left, top)| (0..12).map(|i| value(left + i % 4, top + i / 4)).collect())
        .collect();
    let tiles: Vec<&[u8]> = tiles.iter().map(Vec::as_slice).collect();
    let tiff = Tiff::new(5, 4, 1, &[8], &[])
        .with(TILE_WIDTH, &[4])
        .with(TILE_LENGTH, &[3])
        .chunks(&tiles);
    let expected: Vec<u8> = (0..20).collect();
    assert_image(&tiff, (5, 4), &gray(&expected));

    // 足りないタイルと、短いタイル。
    assert_invalid_data(&tiff.clone().chunks(&tiles[..3]).build());
    let mut short = tiles.clone();
    short[3] = &tiles[3][..11];
    assert_invalid_data(&tiff.chunks(&short).build());
}

#[test]
fn 向きを読む() {
    // 1から6を並べた3×2の画像を、それぞれの向きで表示した結果。
    let cases: [(u64, (u32, u32), [u8; 6]); 10] = [
        (1, (3, 2), [1, 2, 3, 4, 5, 6]),
        (2, (3, 2), [3, 2, 1, 6, 5, 4]),
        (3, (3, 2), [6, 5, 4, 3, 2, 1]),
        (4, (3, 2), [4, 5, 6, 1, 2, 3]),
        (5, (2, 3), [1, 4, 2, 5, 3, 6]),
        (6, (2, 3), [4, 1, 5, 2, 6, 3]),
        (7, (2, 3), [6, 3, 5, 2, 4, 1]),
        (8, (2, 3), [3, 6, 2, 5, 1, 4]),
        (0, (3, 2), [1, 2, 3, 4, 5, 6]),
        (9, (3, 2), [1, 2, 3, 4, 5, 6]),
    ];
    for (orientation, size, expected) in cases {
        let tiff = Tiff::new(3, 2, 1, &[8], &[1, 2, 3, 4, 5, 6]).with(ORIENTATION, &[orientation]);
        assert_image(&tiff, size, &gray(&expected));
        // 分割しても変わらない。
        let tiff = tiff
            .with(ROWS_PER_STRIP, &[1])
            .chunks(&[&[1, 2, 3], &[4, 5, 6]]);
        assert_image(&tiff, size, &gray(&expected));
    }
}

/// TIFFのLZW圧縮。仕様の付録の手順に従う。
fn lzw(data: &[u8]) -> Vec<u8> {
    let mut writer = BitWriter::default();
    let mut table: Vec<Vec<u8>> = Vec::new();
    let mut bits = 9;
    let mut current: Vec<u8> = Vec::new();
    let code = |table: &[Vec<u8>], string: &[u8]| match string {
        [byte] => Some(u32::from(*byte)),
        _ => table
            .iter()
            .position(|s| s == string)
            .map(|i| i as u32 + 258),
    };
    writer.put(256, bits);
    for byte in data {
        let mut next = current.clone();
        next.push(*byte);
        if code(&table, &next).is_some() {
            current = next;
            continue;
        }
        writer.put(code(&table, &current).unwrap(), bits);
        table.push(next);
        current = vec![*byte];
        // 符号の長さは、表の511番、1023番、2047番を追加した時点で増やす。
        bits = match table.len() + 257 {
            511.. if table.len() + 257 < 1023 => 10,
            1023.. if table.len() + 257 < 2047 => 11,
            2047.. => 12,
            _ => 9,
        };
        if table.len() + 257 == 4094 {
            writer.put(256, bits);
            table.clear();
            bits = 9;
        }
    }
    writer.put(code(&table, &current).unwrap(), bits);
    // 最後の符号の後にも、表が1つ増えたものとみなす。
    if [510, 1022, 2046].contains(&(table.len() + 257)) {
        bits += 1;
    }
    writer.put(257, bits);
    writer.bytes
}

#[test]
fn lzw圧縮を展開する() {
    // 仕様の例。7 7 7 8 8 7 7 6 6は、256、7、258、8、8、258、6、6、257になる。
    let mut writer = BitWriter::default();
    for code in [256, 7, 258, 8, 8, 258, 6, 6, 257] {
        writer.put(code, 9);
    }
    let expected = [7, 7, 7, 8, 8, 7, 7, 6, 6];
    assert_eq!(lzw(&expected), writer.bytes);
    let tiff = Tiff::new(9, 1, 1, &[8], &writer.bytes).with(COMPRESSION, &[5]);
    assert_image(&tiff, (9, 1), &gray(&expected));

    // 符号の長さが12ビットまで増え、表を作り直すデータ。
    let mut seed = 7_u32;
    let data: Vec<u8> = (0..120 * 100)
        .map(|_| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16 & 0x1f) as u8
        })
        .collect();
    let tiff = Tiff::new(120, 100, 1, &[8], &lzw(&data)).with(COMPRESSION, &[5]);
    assert_image(&tiff, (120, 100), &gray(&data));
    // 終了の符号がなくても、画素がそろえば読む。
    let mut without_end = lzw(&expected);
    without_end.truncate(without_end.len() - 2);
    let tiff = Tiff::new(9, 1, 1, &[8], &without_end).with(COMPRESSION, &[5]);
    assert_image(&tiff, (9, 1), &gray(&expected));

    // 途中で終わるデータと、下位のビットから詰める古い形式。
    let tiff = Tiff::new(10, 1, 1, &[8], &writer.bytes).with(COMPRESSION, &[5]);
    assert_invalid_data(&tiff.build());
    let tiff = Tiff::new(1, 1, 1, &[8], &[0x00, 0x01]).with(COMPRESSION, &[5]);
    assert_unsupported(&tiff.build());
}

#[test]
fn deflate圧縮を展開する() {
    let data: Vec<u8> = (1..=12).collect();
    for compression in [8, 32946] {
        let tiff =
            Tiff::new(2, 2, 2, &[8; 3], &zlib_stored(&data)).with(COMPRESSION, &[compression]);
        let expected = [0xff01_0203, 0xff04_0506, 0xff07_0809, 0xff0a_0b0c];
        assert_image(&tiff, (2, 2), &expected);
        // 左の画素の、同じ成分との差分。
        let tiff = tiff.with(PREDICTOR, &[2]);
        let expected = [0xff01_0203, 0xff05_0709, 0xff07_0809, 0xff11_1315];
        assert_image(&tiff, (2, 2), &expected);
    }
    let short = Tiff::new(3, 2, 2, &[8; 3], &zlib_stored(&data)).with(COMPRESSION, &[8]);
    assert_invalid_data(&short.build());
    let broken = Tiff::new(2, 2, 2, &[8; 3], &[1; 20]).with(COMPRESSION, &[8]);
    assert_invalid_data(&broken.build());

    // 面を分けた画像では、1つの成分だけの差分になる。
    let planes = [[1, 1], [2, 2], [3, 3]].map(|plane| zlib_stored(&plane));
    let tiff = Tiff::new(2, 1, 2, &[8; 3], &[])
        .with(COMPRESSION, &[8])
        .with(PREDICTOR, &[2])
        .with(PLANAR, &[2])
        .chunks(&planes.each_ref().map(Vec::as_slice));
    assert_image(&tiff, (2, 1), &[0xff01_0203, 0xff02_0406]);
}

/// 16ビットの値を、`big_endian`に従って並べる。
fn words(values: &[u16], big_endian: bool) -> Vec<u8> {
    let order = if big_endian {
        u16::to_be_bytes
    } else {
        u16::to_le_bytes
    };
    values.iter().flat_map(|value| order(*value)).collect()
}

#[test]
fn 複数の成分の差分を戻す() {
    for big_endian in [false, true] {
        let layout = Layout {
            big_endian,
            big: false,
        };
        // 0x10ff + 0x0101 = 0x1200、0x2000 + 0x0200 = 0x2200、0x3000 + 0xff00 = 0x2f00。
        let data = words(
            &[0x10ff, 0x2000, 0x3000, 0x0101, 0x0200, 0xff00],
            big_endian,
        );
        let tiff = Tiff::new(2, 1, 2, &[16; 3], &zlib_stored(&data))
            .with(COMPRESSION, &[8])
            .with(PREDICTOR, &[2])
            .layout(layout);
        assert_image(&tiff, (2, 1), &[0xff10_2030, 0xff12_222f]);
    }
    // アルファと、右端の余白を含むタイル。
    let tiles = [
        lzw(&[1, 2, 3, 4, 10, 20, 30, 40]),
        lzw(&[5, 6, 7, 8, 99, 99, 99, 99]),
    ];
    let tiff = Tiff::new(3, 1, 2, &[8; 4], &[])
        .with(COMPRESSION, &[5])
        .with(PREDICTOR, &[2])
        .with(EXTRA_SAMPLES, &[2])
        .with(TILE_WIDTH, &[2])
        .with(TILE_LENGTH, &[1])
        .chunks(&tiles.each_ref().map(Vec::as_slice));
    assert_image(&tiff, (3, 1), &[0x0401_0203, 0x2c0b_1621, 0x0805_0607]);
    // 使わない成分がある画像。
    let data = zlib_stored(&[1, 2, 3, 0, 4, 10, 20, 30, 0, 40]);
    let tiff = Tiff::new(2, 1, 2, &[8; 5], &data)
        .with(COMPRESSION, &[8])
        .with(PREDICTOR, &[2])
        .with(EXTRA_SAMPLES, &[0, 0]);
    assert_image(&tiff, (2, 1), &[0x0001_0203, 0x000b_1621]);
}

#[test]
fn 面を分けた画像を読む() {
    // 16ビットの赤、緑、青、アルファ。
    let planes = [
        [0x01ff, 0x02ff],
        [0x0300, 0x0400],
        [0x05ff, 0x0600],
        [0x0700, 0x08ff],
    ];
    let planes = planes.map(|plane| words(&plane, false));
    let tiff = Tiff::new(2, 1, 2, &[16; 4], &[])
        .with(PLANAR, &[2])
        .with(EXTRA_SAMPLES, &[2])
        .chunks(&planes.each_ref().map(Vec::as_slice));
    assert_image(&tiff, (2, 1), &[0x0701_0305, 0x0802_0406]);

    // 面ごとに、2×1のタイルを横2×縦2に並べた3×2の画像。はみ出す部分には、99を入れる。
    let tiles: Vec<Vec<u8>> = [0, 10, 20]
        .into_iter()
        .flat_map(|base| [[1, 2], [3, 99], [4, 5], [6, 99]].map(|t| t.map(|v| v + base).to_vec()))
        .collect();
    let tiles: Vec<&[u8]> = tiles.iter().map(Vec::as_slice).collect();
    let tiff = Tiff::new(3, 2, 2, &[8; 3], &[])
        .with(PLANAR, &[2])
        .with(TILE_WIDTH, &[2])
        .with(TILE_LENGTH, &[1])
        .chunks(&tiles);
    let expected: Vec<u32> = (1..=6).map(|v| 0xff00_0a14 + v * 0x01_0101).collect();
    assert_image(&tiff, (3, 2), &expected);

    // 並べ方の値が不正。成分が1つなら、この値は使わない。
    // 面を分けない並び方としても足りる長さのデータを使う。
    let planar = Tiff::new(3, 2, 2, &[8; 3], &[0; 18]).with(PLANAR, &[3]);
    assert_invalid_reason(&planar, "成分の並べ方が不正です");
    let single = Tiff::new(1, 1, 1, &[8], &[1]).with(PLANAR, &[3]);
    assert_image(&single, (1, 1), &gray(&[1]));
}

#[test]
fn 色の後の余分な成分を使わない() {
    let cmyk = Tiff::new(1, 1, 5, &[8; 5], &[0, 55, 255, 0, 9]);
    let map: Vec<u64> = (0..768).map(|value| (value % 256) << 8).collect();
    let palette = Tiff::new(1, 1, 3, &[8; 2], &[7, 9]).with(COLOR_MAP, &map);
    let ycbcr = Tiff::new(1, 1, 6, &[8; 4], &[150, 90, 170, 9]).with(YCBCR_SUB_SAMPLING, &[1, 1]);
    for (tiff, expected) in [
        (cmyk, 0xffff_c800),
        (palette, 0xff07_0707),
        (ycbcr, 0xffd1_8553),
    ] {
        for extra in [1, 2] {
            let tiff = tiff.clone().with(EXTRA_SAMPLES, &[extra]);
            assert_image(&tiff, (1, 1), &[expected]);
        }
    }
}

#[test]
fn packbits圧縮を展開する() {
    // 仕様の例。
    let data = [
        0xfe, 0xaa, 0x02, 0x80, 0x00, 0x2a, 0xfd, 0xaa, 0x03, 0x80, 0x00, 0x2a, 0x22, 0xf7, 0xaa,
    ];
    let expected = [
        0xaa, 0xaa, 0xaa, 0x80, 0x00, 0x2a, 0xaa, 0xaa, 0xaa, 0xaa, 0x80, 0x00, 0x2a, 0x22, 0xaa,
        0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa,
    ];
    let tiff = |width, data: &[u8]| Tiff::new(width, 1, 1, &[8], data).with(COMPRESSION, &[32773]);
    assert_image(&tiff(24, &data), (24, 1), &gray(&expected));
    // 余分な値は捨てる。
    assert_image(&tiff(22, &data), (22, 1), &gray(&expected[..22]));
    assert_image(&tiff(5, &data), (5, 1), &gray(&expected[..5]));
    // 0x80は何もしない。0x81は128回の繰り返し。
    let repeat = [0x80, 0x81, 7, 0x80, 0x00, 9];
    let mut expected = vec![7; 128];
    expected.push(9);
    assert_image(&tiff(129, &repeat), (129, 1), &gray(&expected));
    // 差分のタグは使わない。
    let predictor = tiff(24, &data).with(PREDICTOR, &[3]);
    base_image(&predictor.build());
    // 足りないデータ。
    for data in [&data[..], &data[..14], &[0x80], &[0x01, 1], &[]] {
        assert_invalid_data(&tiff(25, data).build());
    }
}

#[test]
fn ファクスの圧縮を展開する() {
    // 1行目は白2、黒3、白3、2行目は1行目と同じ、3行目はすべて白。
    let mut g4 = BitWriter::default();
    // 白2と黒3を表す水平モードと、上の行と同じ位置で変わることを表す垂直モード。
    g4.put_str("001 0111 10 1");
    g4.put_str("1 1 1");
    // 上の行の黒を飛ばすパスモードと、垂直モード。
    g4.put_str("0001 1");
    let without_end = g4.bytes.clone();
    g4.put_str("000000000001 000000000001");
    let mut g3 = BitWriter::default();
    let end_of_line = "000000000001";
    for line in ["0111 10 1000", "0111 10 1000", "10011"] {
        g3.put_str(end_of_line);
        g3.put_str(line);
    }
    let rows = [[255, 255, 0, 0, 0, 255, 255, 255]; 2].concat();
    let expected = [rows, vec![255; 8]].concat();
    for (compression, data) in [(4, &g4.bytes), (3, &g3.bytes)] {
        // ファクスでは、0が白を表す。
        let tiff = Tiff::new(8, 3, 0, &[1], data).with(COMPRESSION, &[compression]);
        assert_image(&tiff, (8, 3), &gray(&expected));
        let inverted: Vec<u8> = expected.iter().map(|value| 255 - value).collect();
        let tiff = Tiff::new(8, 3, 1, &[1], data).with(COMPRESSION, &[compression]);
        assert_image(&tiff, (8, 3), &gray(&inverted));
        // 1バイトの中のビットが、逆の順に並ぶ場合。
        let reversed: Vec<u8> = data.iter().map(|byte| byte.reverse_bits()).collect();
        let tiff = Tiff::new(8, 3, 0, &[1], &reversed)
            .with(COMPRESSION, &[compression])
            .with(FILL_ORDER, &[2]);
        assert_image(&tiff, (8, 3), &gray(&expected));
        // 余分な行は捨てる。
        let tiff = Tiff::new(8, 1, 0, &[1], data).with(COMPRESSION, &[compression]);
        assert_image(&tiff, (8, 1), &gray(&expected[..8]));
        // 1ビットのグレースケールでない。
        let tiff = Tiff::new(8, 3, 0, &[8], data).with(COMPRESSION, &[compression]);
        assert_invalid_data(&tiff.build());
    }
    // 行が足りない。G4では、終わりの符号の後の行を白とみなす。
    let tiff = |compression, data| Tiff::new(8, 4, 0, &[1], data).with(COMPRESSION, &[compression]);
    assert_invalid_data(&tiff(3, &g3.bytes).build());
    assert_invalid_data(&tiff(4, &without_end).build());
    // その後に別のデータが続いても読まない。
    let mut garbage = g4.bytes.clone();
    garbage.extend([0b0010_1111; 8]);
    for data in [&g4.bytes, &garbage] {
        for rows in 4..12 {
            let tiff = Tiff::new(8, rows, 0, &[1], data).with(COMPRESSION, &[4]);
            let mut padded = expected.clone();
            padded.resize(8 * rows as usize, 255);
            assert_image(&tiff, (8, rows as u32), &gray(&padded));
        }
    }
    // 黒を含む行の後の行を省いた場合も、白とみなす。
    let mut omitted = BitWriter::default();
    omitted.put_str("001 0111 10 1 000000000001 000000000001");
    let mut padded = expected[..8].to_vec();
    padded.resize(32, 255);
    assert_image(&tiff(4, &omitted.bytes), (8, 4), &gray(&padded));
    // 2次元の符号を混ぜたG3。
    let tiff = Tiff::new(8, 3, 0, &[1], &g3.bytes)
        .with(COMPRESSION, &[3])
        .with_type(T4_OPTIONS, LONG, &[1]);
    assert_unsupported(&tiff.build());
    // 16ビットを超える幅。白65536は、白2560を25回と、白1536、白0で表す。
    let mut wide = BitWriter::default();
    wide.put_str("001");
    for _ in 0..25 {
        wide.put_str("000000011111");
    }
    wide.put_str("010011001 00110101");
    // 黒1。
    wide.put_str("010");
    let tiff = Tiff::new(0, 1, 0, &[1], &wide.bytes)
        .with_type(WIDTH, LONG, &[65537])
        .with(COMPRESSION, &[4]);
    let mut expected = vec![255; 65536];
    expected.push(0);
    assert_image(&tiff, (65537, 1), &gray(&expected));
}

#[test]
fn g4の全ての符号を読む() {
    // ITU-T T.6の符号と、それが表す行。`#`が黒。
    let lines = [
        // 水平モード(白4、黒4)と、垂直モード(V0)。
        ("001 1011 011 1", "....####........"),
        // 上の行の4と8から、右に1、左に1。
        ("011 010 1", ".....##........."),
        // 5から右に2と、黒の途中からの水平モード(黒2、白7)。
        ("000011 001 11 1111", ".......##......."),
        // 7から右に3と、行の終わりから左に3。
        ("0000011 0000010 1", "..........###..."),
        // 10と13から、左に2。
        ("000010 000010 1", "........###....."),
        // 白0、黒3の後、パスモードで上の行の黒を飛ばす。
        ("001 00110101 10 0001 1", "###............."),
        // 最初の画素の位置で変わる。
        ("1 1 1", "###............."),
        // 黒の途中からの水平モード(黒2、白5)。
        ("1 001 11 1100 1", "##.....#########"),
        // 黒の途中のパスモード。
        ("1 0001 1", "################"),
        // 行の最初のパスモード。
        ("0001", "................"),
        // 白4、黒0、白2、黒2。長さが0の黒は、次の行の基準にならない。
        ("001 1011 0000110111 001 0111 11 1", "......##........"),
        ("1 1 1", "......##........"),
        // 白3、黒3。上の行の6は、今の位置より後ではないため、基準にならない。
        ("001 1000 10 1", "...###.........."),
    ];
    let mut writer = BitWriter::default();
    for (code, _) in lines {
        writer.put_str(code);
    }
    let pixels: String = lines.map(|(_, line)| line).concat();
    let expected: Vec<u8> = pixels
        .bytes()
        .map(|pixel| if pixel == b'#' { 0 } else { 255 })
        .collect();
    // 終わりの符号はなくてもよい。
    let tiff = Tiff::new(16, 13, 0, &[1], &writer.bytes).with(COMPRESSION, &[4]);
    assert_image(&tiff, (16, 13), &gray(&expected));

    // 64以上の長さは、64の倍数と残りの符号に分ける。白64と0、黒64と1。
    let mut writer = BitWriter::default();
    writer.put_str("001 11011 00110101 0000001111 010 1");
    // 右端を超える長さは、右端までとみなす。白128と0、黒64と0。
    writer.put_str("001 10010 00110101 0000001111 0000110111");
    // 右端を超えた位置は、次の行の基準にならない。128だけを黒にする。
    writer.put_str("1 010 1");
    // 1つ目の長さだけで右端を超える。白128と63。
    writer.put_str("001 10010 00110100 0000110111");
    let tiff = Tiff::new(130, 4, 0, &[1], &writer.bytes).with(COMPRESSION, &[4]);
    let mut expected = vec![255; 520];
    expected[64..129].fill(0);
    expected[130 + 128..260].fill(0);
    expected[260 + 128] = 0;
    assert_image(&tiff, (130, 4), &gray(&expected));
    // 63は、1つの符号で表す最も長い長さ。
    let mut writer = BitWriter::default();
    writer.put_str("001 00110100 010 1");
    let tiff = Tiff::new(70, 1, 0, &[1], &writer.bytes).with(COMPRESSION, &[4]);
    let mut expected = vec![255; 70];
    expected[63] = 0;
    assert_image(&tiff, (70, 1), &gray(&expected));

    // 位置が後ろに戻る符号は、展開に長い時間がかかるデータを作れるため、読まない。
    let first = "001 1011 011 1";
    for second in [
        // 白0、黒3の後、上の行の4から左に3。
        "001 00110101 10 0000010 1 1",
        // 行の途中の、終わりの符号と拡張の符号。
        "1 000000000001 000000000001",
        "1 0000001 000",
        // 終わりの符号に似た、7ビット以上の0。
        "000000001",
    ] {
        let mut writer = BitWriter::default();
        writer.put_str(first);
        writer.put_str(second);
        writer.put_str("1 1 1 1 1 1");
        let tiff = Tiff::new(16, 2, 0, &[1], &writer.bytes).with(COMPRESSION, &[4]);
        assert_invalid_data(&tiff.build());
    }
    // 白1、黒1の次の行の、1から左に2。画像の左にはみ出す。
    let mut writer = BitWriter::default();
    writer.put_str("001 000111 010 1 000010 1 1 1");
    let tiff = Tiff::new(16, 2, 0, &[1], &writer.bytes).with(COMPRESSION, &[4]);
    assert_invalid_data(&tiff.build());
}

#[test]
fn ビットの順序を読む() {
    let tiff = Tiff::new(8, 1, 1, &[1], &[0b0000_1101]).with(FILL_ORDER, &[2]);
    let expected = gray(&[255, 0, 255, 255, 0, 0, 0, 0]);
    assert_image(&tiff, (8, 1), &expected);
}

/// 1つの色で塗った8×8のJPEG。
fn flat_jpeg(values: &[i32]) -> Vec<u8> {
    let mut writer = BitWriter::default();
    for value in values {
        writer.put_jpeg_dc(value - 128);
        writer.put_str("0");
    }
    jpeg_scan(8, 8, &vec![(1, 1); values.len()], writer.finish_jpeg())
}

#[test]
fn jpeg圧縮を展開する() {
    let start = vec![0xff, 0xd8];
    let whole = |scan: &[u8]| [&start, &jpeg_tables(), scan].concat();
    let tables: Vec<u64> = [whole(&[]), vec![0xff, 0xd9]]
        .concat()
        .into_iter()
        .map(u64::from)
        .collect();
    // 表を含むJPEGと、表を別のタグに書いたJPEG。最後のストリップは、画像からはみ出してもよい。
    for separate in [false, true] {
        let tiff = |photometric, bits: &[u64], scans: [&[u8]; 2]| {
            let chunks = scans.map(|scan| {
                if separate {
                    [&start, scan].concat()
                } else {
                    whole(scan)
                }
            });
            let tiff = Tiff::new(8, 11, photometric, bits, &[])
                .with(COMPRESSION, &[7])
                .with(ROWS_PER_STRIP, &[8])
                .chunks(&[&chunks[0], &chunks[1]]);
            if separate {
                tiff.with_type(JPEG_TABLES, UNDEFINED, &tables)
            } else {
                tiff
            }
        };
        let size = (8, 11);
        let expected = |first, second| [vec![first; 64], vec![second; 24]].concat();
        let scans = [flat_jpeg(&[200]), flat_jpeg(&[60])];
        let gray = tiff(1, &[8], [&scans[0], &scans[1]]);
        assert_image(&gray, size, &expected(0xffc8_c8c8, 0xff3c_3c3c));

        // 色差がない灰色と、赤が150 + 1.402 * 42 = 208.9、緑が133.1、青が82.7になる色。
        let scans = [flat_jpeg(&[100, 128, 128]), flat_jpeg(&[150, 90, 170])];
        let color = tiff(6, &[8; 3], [&scans[0], &scans[1]]);
        let pixels = argb_pixels(&base_image(&color.build()));
        assert_eq!(pixels[..64], [0xff64_6464; 64]);
        for pixel in &pixels[64..] {
            for (actual, expected) in pixel.to_be_bytes().into_iter().zip([255, 209, 133, 83]) {
                // 規格が認める整数演算の誤差。
                assert!(actual.abs_diff(expected) <= 1, "{pixel:08x}");
            }
        }

        // 色の表し方はTIFFのタグに従い、JPEGの成分を変換しない。
        let scan = flat_jpeg(&[10, 100, 250]);
        let rgb = tiff(2, &[8; 3], [&scan, &scan]);
        assert_image(&rgb, size, &[0xff0a_64fa; 88]);
        let scan = flat_jpeg(&[0, 55, 155, 127]);
        let cmyk = tiff(5, &[8; 4], [&scan, &scan]);
        // (255 - C) * (255 - K) / 255。
        assert_image(&cmyk, size, &[0xff80_6432; 88]);

        // ビットの順序のタグは、JPEGのデータには適用しない。
        assert_image(
            &rgb.clone().with(FILL_ORDER, &[2]),
            size,
            &[0xff0a_64fa; 88],
        );

        // 高さが足りないJPEGと、成分の数が異なるJPEG。
        let scan = flat_jpeg(&[1]);
        let short = tiff(1, &[8], [&scan, &scan]).with(ROWS_PER_STRIP, &[11]);
        assert_invalid_data(&short.build());
        assert_invalid_data(&tiff(2, &[8; 3], [&scan, &scan]).build());
    }

    // 変換しないことを表すAdobeのマーカーがあっても、TIFFのタグに従う。
    let adobe = b"\xff\xee\x00\x0eAdobe\0\x64\0\0\0\0\0";
    let ycbcr = whole(&[&adobe[..], &flat_jpeg(&[150, 90, 170])].concat());
    let ycbcr = Tiff::new(8, 8, 6, &[8; 3], &ycbcr).with(COMPRESSION, &[7]);
    assert_image(&ycbcr, (8, 8), &[0xffd1_8553; 64]);
    // 色差を間引いたJPEG。輝度の4つのブロックの後に、色差が1つずつ続く。
    let mut writer = BitWriter::default();
    for difference in [22, 0, 0, 0, 90 - 128, 170 - 128] {
        writer.put_jpeg_dc(difference);
        writer.put_str("0");
    }
    let sampling = [(2, 2), (1, 1), (1, 1)];
    let scan = whole(&jpeg_scan(16, 16, &sampling, writer.finish_jpeg()));
    let sampled = Tiff::new(16, 16, 6, &[8; 3], &scan).with(COMPRESSION, &[7]);
    assert_image(&sampled, (16, 16), &[0xffd1_8553; 256]);
    // 面を分けたYCbCrと、余分な成分があるYCbCr。
    let planes = [150, 90, 170].map(|value| whole(&flat_jpeg(&[value])));
    let planar = Tiff::new(8, 8, 6, &[8; 3], &[])
        .with(COMPRESSION, &[7])
        .with(PLANAR, &[2])
        .chunks(&planes.each_ref().map(Vec::as_slice));
    assert_unsupported(&planar.build());
    let planar = planar.with(YCBCR_SUB_SAMPLING, &[1, 1]);
    assert_image(&planar, (8, 8), &[0xffd1_8553; 64]);
    let extra = whole(&flat_jpeg(&[150, 90, 170, 9]));
    let extra = Tiff::new(8, 8, 6, &[8; 4], &extra).with(COMPRESSION, &[7]);
    assert_image(&extra, (8, 8), &[0xffd1_8553; 64]);
    // 最後のストリップは、画像からはみ出す部分を含んでもよい。ほかの区画では、指定より高いJPEGを読まない。
    let tall = whole(&flat_jpeg(&[1]));
    let strip = Tiff::new(8, 1, 1, &[8], &tall).with(COMPRESSION, &[7]);
    assert_image(&strip, (8, 1), &gray(&[1; 8]));
    let strips = Tiff::new(8, 2, 1, &[8], &[])
        .with(COMPRESSION, &[7])
        .with(ROWS_PER_STRIP, &[1])
        .chunks(&[&tall, &tall]);
    assert_invalid_data(&strips.build());
    let tile = Tiff::new(8, 1, 1, &[8], &tall)
        .with(COMPRESSION, &[7])
        .with(TILE_WIDTH, &[8]);
    assert_invalid_data(&tile.clone().with(TILE_LENGTH, &[7]).build());
    assert_image(&tile.with(TILE_LENGTH, &[8]), (8, 1), &gray(&[1; 8]));
    // 指定した高さが画像より高いストリップ。
    let strip = |height, rows| {
        Tiff::new(8, height, 1, &[8], &tall)
            .with(COMPRESSION, &[7])
            .with(ROWS_PER_STRIP, &[rows])
    };
    // 8画素の高さのブロックを、縦に並べたJPEG。
    let stacked = |blocks: u16| {
        let mut writer = BitWriter::default();
        for index in 0..blocks {
            writer.put_jpeg_dc(if index == 0 { 1 - 128 } else { 0 });
            writer.put_str("0");
        }
        let scan = jpeg_scan(8, blocks * 8, &[(1, 1)], writer.finish_jpeg());
        whole(&scan)
    };
    let (double, higher) = (stacked(2), stacked(3));
    // 画像の高さが指定した高さと同じでも、16の倍数までははみ出してよい。
    let image = strip(3, 3).chunks(&[&double]);
    assert_image(&image, (8, 3), &gray(&[1; 24]));
    assert_image(&strip(3, 24).chunks(&[&higher]), (8, 3), &gray(&[1; 24]));
    assert_invalid_data(&strip(3, 23).chunks(&[&higher]).build());
    // 複数のストリップの最後が、ほかと同じ高さのJPEGになっている。
    assert_image(
        &strip(25, 24).chunks(&[&higher, &higher]),
        (8, 25),
        &gray(&[1; 200]),
    );
    // 画素数が上限を超えるJPEG。
    let mut large = tall.clone();
    let frame = tall.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    large[frame + 5..frame + 9].fill(0xff);
    let error = load(
        &Tiff::new(8, 1, 1, &[8], &large)
            .with(COMPRESSION, &[7])
            .build(),
    );
    let (width, height) = (65535, 65535);
    let expected = dxrust_core::ImageError::InvalidSize { width, height };
    assert_eq!(error.unwrap_err(), expected.into());

    let tiff = |data: &[u8]| Tiff::new(8, 8, 1, &[8], data).with(COMPRESSION, &[7]);
    let file = whole(&flat_jpeg(&[1]));
    base_image(&tiff(&file).build());
    // 途中で終わるJPEG。ファイル自体は続いている。
    assert_invalid_data(&tiff(&file[..file.len() - 4]).build());
    // 算術符号化。
    let mut arithmetic = file.clone();
    let frame = file.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    arithmetic[frame + 1] = 0xc9;
    let tiff_error = load(&tiff(&arithmetic).build()).unwrap_err();
    assert!(
        matches!(
            tiff_error,
            ImageFileError::Unsupported { format: "TIFF", .. }
        ),
        "{tiff_error:?}"
    );
    // 終わりのマーカーがない表と、8ビットでない画像。
    let no_end = tiff(&file).with_type(JPEG_TABLES, UNDEFINED, &tables[..tables.len() - 2]);
    assert_invalid_data(&no_end.build());
    assert_unsupported(&tiff(&file).with(BITS, &[16]).build());
}

#[test]
fn 対応しない内容を調べる() {
    let gray = Tiff::new(2, 1, 1, &[8], &[1, 2]);
    let rgb = Tiff::new(1, 1, 2, &[8; 3], &[1, 2, 3]);
    for tiff in [
        // CIE L*a*b*と、色の表し方の指定がない画像。
        gray.clone().with(PHOTOMETRIC, &[8]),
        gray.clone().without(PHOTOMETRIC),
        // 浮動小数点。
        gray.clone().with(SAMPLE_FORMAT, &[3]),
        rgb.clone().with(SAMPLE_FORMAT, &[1, 1, 3]),
        // ビット数。
        gray.clone().with(BITS, &[32]),
        gray.clone().with(BITS, &[3]),
        gray.clone().with(BITS, &[12]),
        rgb.clone().with(BITS, &[8, 8, 4]),
        // 成分の数。
        rgb.clone().with(SAMPLES, &[2]),
        Tiff::new(1, 1, 3, &[16], &[0; 2]),
        gray.clone().with(SAMPLES, &[0]),
        gray.clone().with(SAMPLES, &[9]),
        // CMYK以外のインク。
        Tiff::new(1, 1, 5, &[8; 4], &[0; 4]).with(INK_SET, &[2]),
        // 圧縮と差分の方法。
        gray.clone().with(COMPRESSION, &[6]),
        gray.clone().with(COMPRESSION, &[8]).with(PREDICTOR, &[3]),
        Tiff::new(2, 1, 1, &[4], &[1])
            .with(COMPRESSION, &[8])
            .with(PREDICTOR, &[2]),
    ] {
        let file = tiff.build();
        assert_unsupported(&file);
        // 大きさを調べるときも、同じ結果になる。
        let error = image_size(&file, &[]).unwrap_err();
        assert!(
            matches!(error, ImageFileError::Unsupported { .. }),
            "{error:?}"
        );
    }
    // 未定義の型は、符号なし整数とみなす。
    let tiff = gray.with(SAMPLE_FORMAT, &[4]);
    base_image(&tiff.build());
}

#[test]
fn 途中で終わるデータを調べる() {
    let map: Vec<u64> = (0..12).collect();
    let tiff = Tiff::new(3, 2, 3, &[2], &[0b0001_1000, 0b1101_0000]).with(COLOR_MAP, &map);
    for big_endian in [false, true] {
        for big in [false, true] {
            let file = tiff.clone().layout(Layout { big_endian, big }).build();
            assert_truncated(&file, 4, file.len());
        }
    }
    // 画素がファイルの最後にある場合。
    let mut file = Tiff::new(2, 2, 1, &[8], &[]).build();
    let offset = file.len() as u32;
    // 位置と長さのタグは、9つのうち6番目と8番目にある。
    let entries = 10;
    let count = usize::from(file[8]);
    for index in 0..count {
        let entry = entries + index * 12;
        match u16::from_le_bytes([file[entry], file[entry + 1]]) {
            STRIP_OFFSETS => file[entry + 8..entry + 12].copy_from_slice(&offset.to_le_bytes()),
            STRIP_BYTE_COUNTS => file[entry + 8] = 4,
            _ => {}
        }
    }
    file.extend([1, 2, 3, 4]);
    assert_truncated(&file, 4, file.len());
    assert_eq!(argb_pixels(&base_image(&file)), gray(&[1, 2, 3, 4]));
    assert_eq!(image_size(&file[..offset as usize], &[]), Ok((2, 2)));
}

#[test]
fn 不正な内容を調べる() {
    let tiff = Tiff::new(2, 2, 1, &[8], &[1, 2, 3, 4]);
    base_image(&tiff.build());
    // 足りないデータ。
    assert_invalid_reason(&tiff.clone().chunks(&[&[1, 2, 3]]), SHORT_DATA);
    // 位置か長さがない。
    let none: &[u64] = &[];
    assert_invalid_data(&tiff.clone().with_type(STRIP_OFFSETS, LONG, none).build());
    let two = tiff
        .clone()
        .with(ROWS_PER_STRIP, &[1])
        .chunks(&[&[1, 2], &[3, 4]]);
    assert_invalid_data(&two.with_type(STRIP_BYTE_COUNTS, LONG, none).build());
    // 区画が1つなら、長さがなくてもファイルの終わりまでを使う。
    let no_count = tiff.clone().with_type(STRIP_BYTE_COUNTS, LONG, none);
    assert_image(&no_count, (2, 2), &gray(&[1, 2, 3, 4]));
    // 画素がファイルの最後にある場合。
    let end = no_count.build().len() as u64;
    let mut file = no_count.with_type(STRIP_OFFSETS, LONG, &[end]).build();
    file.extend([5, 6, 7]);
    assert_invalid_data(&file);
    file.push(8);
    assert_eq!(argb_pixels(&base_image(&file)), gray(&[5, 6, 7, 8]));
    // ファイルの外を指す位置と、あふれる位置。
    let big = Layout {
        big_endian: false,
        big: true,
    };
    for offset in [1000, u64::MAX] {
        let tiff = tiff
            .clone()
            .layout(big)
            .with_type(STRIP_OFFSETS, LONG8, &[offset]);
        let error = load(&tiff.build()).unwrap_err();
        assert_eq!(error, ImageFileError::Truncated { format: "TIFF" });
    }
    // BigTIFFの、位置のバイト数と予約された値。
    for index in [4, 6] {
        let mut file = tiff.clone().layout(big).build();
        file[index] += 1;
        assert_invalid_data(&file);
    }
    // 32ビットを超える幅。
    let wide = tiff.layout(big).with_type(WIDTH, LONG8, &[1 << 32]);
    assert_invalid_data(&wide.build());
}

#[test]
fn 不正な大きさを調べる() {
    let tiff = Tiff::new(1, 1, 1, &[8], &[1]);
    for (width, height) in [(0, 1), (1, 0), (16385, 16384), (0xffff_ffff, 0xffff_ffff)] {
        let tiff = tiff
            .clone()
            .with_type(WIDTH, LONG, &[width])
            .with_type(HEIGHT, LONG, &[height]);
        assert_invalid_size(&tiff.build());
    }
    assert_invalid_size(&tiff.clone().without(WIDTH).build());
    // 分割した部分の大きさ。
    assert_invalid_data(&tiff.clone().with(ROWS_PER_STRIP, &[0]).build());
    let tile = |width, height| {
        tiff.clone()
            .with_type(TILE_WIDTH, LONG, &[width])
            .with_type(TILE_LENGTH, LONG, &[height])
    };
    for (width, height) in [(0, 1), (1, 0)] {
        assert_invalid_reason(&tile(width, height), "区画の幅か高さが0です");
    }
    // はみ出す部分を含めて、画素数の上限の2倍まで。
    let too_large = "区画が画像に対して大きすぎます";
    assert_invalid_reason(&tile(32768, 16384), SHORT_DATA);
    assert_invalid_reason(&tile(32769, 16384), too_large);
    assert_invalid_reason(&tile(0xffff_ffff, 0xffff_ffff), too_large);
    // 横と縦に2つずつ並べる。
    let four = |width| {
        tile(width, 8192)
            .with_type(WIDTH, LONG, &[16385])
            .with_type(HEIGHT, LONG, &[8193])
            .chunks(&[&[1][..]; 4])
    };
    assert_invalid_reason(&four(16384), SHORT_DATA);
    assert_invalid_reason(&four(16385).with_type(WIDTH, LONG, &[16386]), too_large);
}

#[test]
fn 小さなファイルで大量の処理をさせない() {
    // 圧縮したデータの長さではありえない大きさのタイル。
    for compression in [5, 8, 32773] {
        let tiff = Tiff::new(1, 1, 1, &[16; 4], &[0x80; 4])
            .with(COMPRESSION, &[compression])
            .with(TILE_WIDTH, &[16384])
            .with(TILE_LENGTH, &[16384]);
        assert_invalid_reason(&tiff, "圧縮したデータが区画の大きさに対して短すぎます");
    }
    // 最もよく縮むデータは読める。同じ値が続くデータを、Deflateは約1/1000にする。
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::Write::write_all(&mut encoder, &[7; 1 << 20]).unwrap();
    let data = encoder.finish().unwrap();
    assert!(data.len() < 1100);
    let tiff = Tiff::new(1024, 1024, 1, &[8], &data).with(COMPRESSION, &[8]);
    assert_image(&tiff, (1024, 1024), &gray(&vec![7; 1 << 20]));
    let data = lzw(&vec![7; 1 << 16]);
    let tiff = Tiff::new(256, 256, 1, &[8], &data).with(COMPRESSION, &[5]);
    assert_image(&tiff, (256, 256), &gray(&vec![7; 1 << 16]));

    // LZWは、同じ値が続くデータを1/1024より小さくできる。符号258は2バイト、259は3バイト、と増える。
    let mut writer = BitWriter::default();
    writer.put(256, 9);
    writer.put(7, 9);
    for code in 258..258 + 3806 {
        // 符号の長さは、511、1023、2047から増える。
        writer.put(code, (code + 1).ilog2() + 1);
    }
    let len = 3807 * 3808 / 2;
    assert!(len / 1024 > writer.bytes.len());
    let width = len as u64 / 16;
    let tiff = Tiff::new(0, 1, 1, &[16; 8], &writer.bytes)
        .with_type(WIDTH, LONG, &[width])
        .with(COMPRESSION, &[5]);
    assert_image(&tiff, (width as u32, 1), &gray(&vec![7; width as usize]));

    // 全ての区画が、同じデータを指す。
    let overlapped = |compression, (width, rows): (u64, u64), count: u64, data: &[u8]| {
        Tiff::new(width, rows * count, 1, &[8], data)
            .with(COMPRESSION, &[compression])
            .with(ROWS_PER_STRIP, &[rows])
            // 区画の数だけ、同じ位置と長さを並べる。最初の区画は8バイト目から始まる。
            .with_type(STRIP_OFFSETS, LONG, &vec![8; count as usize])
            .with_type(
                STRIP_BYTE_COUNTS,
                LONG,
                &vec![data.len() as u64; count as usize],
            )
    };
    let overlapping = "区画のデータが重なりすぎています";
    // 8バイトの画素の後に、使わないデータが続く。合計がファイルの長さの64倍を超えると読まない。
    let mut data = zlib_stored(&[9; 8]);
    data.resize(20000, 0);
    let tiff = overlapped(8, (8, 1), 60, &data);
    assert_image(&tiff, (8, 60), &gray(&[9; 480]));
    assert_invalid_reason(&overlapped(8, (8, 1), 80, &data), overlapping);
    // 圧縮しない画像では、必要な長さだけを使う。
    let tiff = overlapped(1, (8, 1), 300, &[9; 20000]);
    assert_image(&tiff, (8, 300), &gray(&[9; 2400]));
    // 展開に必要なデータは、いくつの区画が共有してもよい。
    let tiff = overlapped(8, (500, 8), 120, &zlib_stored(&[9; 4000]));
    assert_image(&tiff, (500, 960), &gray(&vec![9; 480_000]));
    // 共通の表も、区画の数だけ使う。`COM`マーカーで長くする。
    let comment = [&[0xff, 0xfe, 0x4e, 0x20][..], &[0; 19998]].concat();
    let tables = [&[0xff, 0xd8], &jpeg_tables()[..], &comment, &[0xff, 0xd9]].concat();
    let tables: Vec<u64> = tables.into_iter().map(u64::from).collect();
    let scan = [&[0xff, 0xd8], &flat_jpeg(&[9])[..]].concat();
    let jpeg =
        |count| overlapped(7, (8, 8), count, &scan).with_type(JPEG_TABLES, UNDEFINED, &tables);
    assert_image(&jpeg(60), (8, 480), &gray(&[9; 3840]));
    assert_invalid_reason(&jpeg(80), overlapping);
}

#[test]
fn 壊れた個数の値を複製しない() {
    // 幅のタグが、ファイル全体を指す多数の値を持つ。最初の値だけを使う。
    let width: Vec<u64> = [vec![2], vec![0; 100_000]].concat();
    let tiff = Tiff::new(2, 1, 1, &[8], &[1, 2]).with_type(WIDTH, BYTE, &width);
    assert_image(&tiff, (2, 1), &gray(&[1, 2]));
}

#[test]
fn 壊れたデータでpanicしない() {
    let map: Vec<u64> = (0..12).collect();
    let palette = Tiff::new(3, 2, 3, &[2], &[0b0001_1000, 0b1101_0000]).with(COLOR_MAP, &map);
    assert_no_panic(&palette.build());
    let tiles = [[1; 16]; 2].map(|tile| lzw(&tile));
    let tiled = Tiff::new(3, 2, 2, &[8; 4], &[])
        .with(COMPRESSION, &[5])
        .with(PREDICTOR, &[2])
        .with(ORIENTATION, &[6])
        .with(EXTRA_SAMPLES, &[1])
        .with(TILE_WIDTH, &[2])
        .with(TILE_LENGTH, &[2])
        .chunks(&tiles.each_ref().map(Vec::as_slice))
        .layout(Layout {
            big_endian: true,
            big: true,
        });
    base_image(&tiled.build());
    assert_no_panic(&tiled.build());
}
