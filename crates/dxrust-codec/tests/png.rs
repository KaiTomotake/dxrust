//! PNG形式の試験。期待値は、PNGの仕様(ISO/IEC 15948)から決める。

mod common;

use std::io::Read;

use common::{
    argb_pixels,
    assert_invalid_data,
    assert_invalid_size,
    assert_no_panic,
    assert_truncated,
    base_image,
    zlib_stored,
};
use dxrust_codec::image::{image_size, png::encode};
use dxrust_core::{BaseImage, ColorData, ColorU8};

const GRAY: u8 = 0;
const RGB: u8 = 2;
const INDEXED: u8 = 3;
const GRAY_ALPHA: u8 = 4;
const RGBA: u8 = 6;

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0, |crc: u32, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            if crc & 1 == 1 {
                0xedb8_8320 ^ crc >> 1
            } else {
                crc >> 1
            }
        })
    })
}

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let body = [&kind[..], data].concat();
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    chunk.extend(&body);
    chunk.extend(crc32(&body).to_be_bytes());
    chunk
}

/// 幅、ビット数、2行のデータ、期待値。
type GrayCase<'a> = (u32, u8, [&'a [u8]; 2], &'a [u8]);

struct Png {
    width: u32,
    height: u32,
    depth: u8,
    color_type: u8,
    interlace: u8,
    /// `IHDR`と`IDAT`の間のチャンク。
    chunks: Vec<u8>,
    /// 行ごとの、フィルターの種類を含むデータ。
    data: Vec<u8>,
}

impl Png {
    /// `rows`は、フィルターを掛けない行のデータ。
    fn new(width: u32, depth: u8, color_type: u8, rows: &[&[u8]]) -> Self {
        Self {
            width,
            height: rows.len() as u32,
            depth,
            color_type,
            interlace: 0,
            chunks: Vec::new(),
            data: rows.iter().flat_map(|row| [&[0], *row].concat()).collect(),
        }
    }

    fn with(mut self, kind: &[u8; 4], data: &[u8]) -> Self {
        self.chunks.extend(chunk(kind, data));
        self
    }

    fn header(&self) -> Vec<u8> {
        let mut header = [self.width.to_be_bytes(), self.height.to_be_bytes()].concat();
        header.extend([self.depth, self.color_type, 0, 0, self.interlace]);
        [&b"\x89PNG\r\n\x1a\n"[..], &chunk(b"IHDR", &header)].concat()
    }

    fn build(&self) -> Vec<u8> {
        let mut file = self.header();
        file.extend(&self.chunks);
        // 圧縮したデータは、複数のチャンクに分けられる。
        let data = zlib_stored(&self.data);
        let (first, second) = data.split_at(data.len() / 2);
        file.extend(chunk(b"IDAT", first));
        file.extend(chunk(b"IDAT", second));
        file.extend(chunk(b"IEND", b""));
        file
    }
}

fn gray(values: &[u8]) -> Vec<u32> {
    let opaque = |value: &u8| 0xff00_0000 + u32::from(*value) * 0x01_0101;
    values.iter().map(opaque).collect()
}

#[track_caller]
fn assert_image(png: &Png, color_data: ColorData, expected: &[u32]) {
    let image = base_image(&png.build());
    assert_eq!((image.width(), image.height()), (png.width, png.height));
    assert_eq!(image.color_data(), color_data);
    assert_eq!(argb_pixels(&image), expected);
}

#[test]
fn グレースケールを読む() {
    // 2^n - 1を255に対応させる。16ビットは上位の8ビットを使う。
    let cases: [GrayCase<'_>; 5] = [
        (
            10,
            1,
            [&[0b1010_0110, 0b0100_0000], &[0b0000_0001, 0b1000_0000]],
            &[
                255, 0, 255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 255, 255, 0,
            ],
        ),
        (
            5,
            2,
            [&[0b0001_1011, 0b1000_0000], &[0b1110_0100, 0b0100_0000]],
            &[0, 85, 170, 255, 170, 255, 170, 85, 0, 85],
        ),
        (
            3,
            4,
            [&[0x0f, 0x70], &[0x1e, 0x80]],
            &[0, 255, 119, 17, 238, 136],
        ),
        (3, 8, [&[0, 1, 254], &[255, 7, 8]], &[0, 1, 254, 255, 7, 8]),
        (
            2,
            16,
            [&[0x12, 0xff, 0xff, 0x00], &[0x00, 0x80, 0x80, 0x00]],
            &[0x12, 0xff, 0x00, 0x80],
        ),
    ];
    for (width, depth, rows, expected) in cases {
        let png = Png::new(width, depth, GRAY, &rows);
        assert_image(&png, ColorData::PAL8, &gray(expected));
    }
}

#[test]
fn フルカラーを読む() {
    let png = Png::new(2, 8, RGB, &[&[1, 2, 3, 4, 5, 6], &[7, 8, 9, 10, 11, 12]]);
    let expected = [0xff01_0203, 0xff04_0506, 0xff07_0809, 0xff0a_0b0c];
    assert_image(&png, ColorData::RGB8, &expected);
    let row = [
        0x11, 0xff, 0x22, 0x80, 0x33, 0x7f, 0xff, 0, 0, 0xff, 0x44, 0,
    ];
    let png = Png::new(2, 16, RGB, &[&row]);
    assert_image(&png, ColorData::RGB8, &[0xff11_2233, 0xffff_0044]);

    let png = Png::new(2, 8, RGBA, &[&[1, 2, 3, 4, 5, 6, 7, 0], &[9; 8]]);
    let expected = [0x0401_0203, 0x0005_0607, 0x0909_0909, 0x0909_0909];
    assert_image(&png, ColorData::ARGB8, &expected);
    let png = Png::new(1, 16, RGBA, &[&[1, 0xff, 2, 0xff, 3, 0xff, 4, 0xff]]);
    assert_image(&png, ColorData::ARGB8, &[0x0401_0203]);

    let png = Png::new(2, 8, GRAY_ALPHA, &[&[1, 2, 3, 4], &[5, 6, 7, 8]]);
    let expected = [0x0201_0101, 0x0403_0303, 0x0605_0505, 0x0807_0707];
    assert_image(&png, ColorData::ARGB8, &expected);
    let png = Png::new(1, 16, GRAY_ALPHA, &[&[1, 0xff, 2, 0xff]]);
    assert_image(&png, ColorData::ARGB8, &[0x0201_0101]);
}

#[test]
fn パレットを読む() {
    let colors: Vec<u8> = (1..=48).collect();
    let color = |index: u32| 0xff00_0000 + (index * 3 + 1) * 0x01_0101 + 0x0102;
    let cases: [(u32, u8, &[u8], &[u32]); 4] = [
        (3, 1, &[0b0100_0000], &[0, 1, 0]),
        (3, 2, &[0b0111_1000], &[1, 3, 2]),
        (3, 4, &[0x0f, 0x70], &[0, 15, 7]),
        (3, 8, &[2, 1, 15], &[2, 1, 15]),
    ];
    for (width, depth, row, indices) in cases {
        let count = colors.len().min(3 << depth);
        let png = Png::new(width, depth, INDEXED, &[row]).with(b"PLTE", &colors[..count]);
        let expected: Vec<u32> = indices.iter().map(|index| color(*index)).collect();
        assert_image(&png, ColorData::PAL8, &expected);
    }

    // `tRNS`にない番号は不透明になり、`PLTE`にない番号は不透明な黒になる。
    let png = Png::new(4, 8, INDEXED, &[&[0, 1, 2, 9]])
        .with(b"PLTE", &colors[..9])
        .with(b"tRNS", &[0, 0x80]);
    let expected = [0x0001_0203, 0x8004_0506, 0xff07_0809, 0xff00_0000];
    assert_image(&png, ColorData::PAL8_ALPHA, &expected);
}

#[test]
fn 透明にする色を読む() {
    let png = Png::new(3, 8, GRAY, &[&[7, 8, 9]]).with(b"tRNS", &[0, 8]);
    let expected = [0xff07_0707, 0x0008_0808, 0xff09_0909];
    assert_image(&png, ColorData::ARGB8, &expected);
    // 1と2は85と170になる。広げる前の値で比べる。
    let png = Png::new(3, 2, GRAY, &[&[0b0110_0100]]).with(b"tRNS", &[0, 2]);
    let expected = [0xff55_5555, 0x00aa_aaaa, 0xff55_5555];
    assert_image(&png, ColorData::ARGB8, &expected);
    // 下位の8ビットだけが異なる色は、透明にしない。
    let png = Png::new(2, 16, GRAY, &[&[0x12, 0x34, 0x12, 0x35]]).with(b"tRNS", &[0x12, 0x35]);
    assert_image(&png, ColorData::ARGB8, &[0xff12_1212, 0x0012_1212]);

    let row = [1, 2, 3, 1, 2, 4, 1, 9, 3, 9, 2, 3];
    let png = Png::new(4, 8, RGB, &[&row]).with(b"tRNS", &[0, 1, 0, 2, 0, 3]);
    let expected = [0x0001_0203, 0xff01_0204, 0xff01_0903, 0xff09_0203];
    assert_image(&png, ColorData::ARGB8, &expected);
    let row = [1, 0, 2, 0, 3, 0, 1, 0, 2, 0, 3, 1];
    let png = Png::new(2, 16, RGB, &[&row]).with(b"tRNS", &[1, 0, 2, 0, 3, 1]);
    assert_image(&png, ColorData::ARGB8, &[0xff01_0203, 0x0001_0203]);
}

#[test]
fn フィルターを元に戻す() {
    let pixels: Vec<[u8; 6]> = vec![
        [10, 200, 30, 250, 60, 70],
        [90, 10, 110, 5, 130, 140],
        [3, 160, 17, 180, 19, 200],
        [21, 2, 230, 24, 250, 6],
        [71, 82, 93, 14, 25, 136],
        [200, 100, 50, 25, 12, 6],
    ];
    let mut data = Vec::new();
    for (y, row) in pixels.iter().enumerate() {
        // 最初の行と、上に行がある場合の全ての種類を試す。
        let filter = [4, 0, 1, 2, 3, 4][y];
        data.push(filter);
        for (x, value) in row.iter().enumerate() {
            let left = if x < 3 { 0 } else { row[x - 3].into() };
            let up = if y == 0 { 0 } else { pixels[y - 1][x].into() };
            let corner = if x < 3 || y == 0 {
                0
            } else {
                i32::from(pixels[y - 1][x - 3])
            };
            let predicted: i32 = match filter {
                0 => 0,
                1 => left,
                2 => up,
                3 => (left + up) / 2,
                _ => {
                    let distance = |value: &i32| (left + up - corner - value).abs();
                    // 同じ距離なら、左、上、左上の順に選ぶ。
                    [left, up, corner].into_iter().min_by_key(distance).unwrap()
                }
            };
            data.push((i32::from(*value) - predicted) as u8);
        }
    }
    let mut png = Png::new(2, 8, RGB, &[]);
    png.height = 6;
    png.data = data;
    let expected: Vec<u32> = pixels
        .iter()
        .flat_map(|row| row.as_chunks().0)
        .map(|[r, g, b]| u32::from_be_bytes([255, *r, *g, *b]))
        .collect();
    assert_image(&png, ColorData::RGB8, &expected);
}

#[test]
fn インターレースを読む() {
    // Adam7の、段ごとの開始位置と間隔。
    let passes = [
        (0, 0, 8, 8),
        (4, 0, 8, 8),
        (0, 4, 4, 8),
        (2, 0, 4, 4),
        (0, 2, 2, 4),
        (1, 0, 2, 2),
        (0, 1, 1, 2),
    ];
    // 小さい画像には、画素のない段がある。
    for (width, height) in [(9_u32, 10_u32), (3, 2), (1, 1)] {
        for depth in [1, 2, 4, 8, 16] {
            let max = (1 << depth) - 1;
            let value = |x: u32, y: u32| (x * 7919 + y * 104_729) & max;
            let mut data = Vec::new();
            for (left, top, dx, dy) in passes {
                for y in (top..height).step_by(dy) {
                    let mut row = common::BitWriter::default();
                    for x in (left..width).step_by(dx) {
                        row.put(value(x, y), depth);
                    }
                    if !row.bytes.is_empty() {
                        data.push(0);
                        data.extend(row.bytes);
                    }
                }
            }
            let mut png = Png::new(width, depth as u8, GRAY, &[]);
            (png.height, png.interlace, png.data) = (height, 1, data);
            let expected: Vec<u8> = (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .map(|(x, y)| match depth {
                    16 => (value(x, y) >> 8) as u8,
                    _ => (value(x, y) * 255 / max) as u8,
                })
                .collect();
            assert_image(&png, ColorData::PAL8, &gray(&expected));
        }
    }
}

#[test]
fn アニメーションからは基本の画像を読む() {
    let png = Png::new(2, 8, GRAY, &[&[1, 2]]);
    let frame_control = |sequence: u8, width: u8| {
        let mut data = vec![0; 26];
        (data[3], data[7], data[11]) = (sequence, width, 1);
        data
    };
    let mut file = png.build();
    file.truncate(file.len() - 12);
    file.extend(chunk(b"fcTL", &frame_control(1, 2)));
    let frame = [&[0, 0, 0, 2][..], &zlib_stored(&[0, 8, 9])].concat();
    file.extend(chunk(b"fdAT", &frame));
    file.extend(chunk(b"IEND", b""));
    let animation = [
        chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]),
        chunk(b"fcTL", &frame_control(0, 2)),
    ];
    let mut animated = file.clone();
    animated.splice(33..33, animation.concat());
    assert_eq!(argb_pixels(&base_image(&animated)), gray(&[1, 2]));

    // 基本の画像と大きさが異なる最初のフレームは、仕様に反する。
    let animation = [
        chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]),
        chunk(b"fcTL", &frame_control(0, 1)),
    ];
    file.splice(33..33, animation.concat());
    assert_invalid_data(&file);
}

#[test]
fn 途中で終わるデータを調べる() {
    let png = Png::new(3, 8, INDEXED, &[&[0, 1, 2], &[2, 1, 0]])
        .with(b"PLTE", &[1; 9])
        .with(b"tRNS", &[1, 2]);
    let file = png.build();
    assert_truncated(&file, 8, file.len());
    // 大きさは、`IHDR`だけで分かる。
    assert_eq!(image_size(&file[..33], &[]), Ok((3, 2)));
}

#[test]
fn 不正なデータを調べる() {
    let valid = Png::new(2, 8, RGB, &[&[1; 6]]);
    let file = valid.build();
    // `IHDR`、`IDAT`の順に、CRCを壊す。
    for index in [32, 33 + 4 + 4 + 8] {
        let mut file = file.clone();
        file[index] ^= 1;
        assert_invalid_data(&file);
    }
    // 透明にする色と、使わないチャンクのCRC。
    for kind in [b"tRNS", b"tEXt"] {
        let mut broken = Png::new(2, 8, RGB, &[&[1; 6]]).with(kind, &[0, 1, 0, 1, 0, 1]);
        base_image(&broken.build());
        *broken.chunks.last_mut().unwrap() ^= 1;
        assert_invalid_data(&broken.build());
    }
    // 展開した画素の検査値(Adler-32)。
    let mut data = zlib_stored(&valid.data);
    *data.last_mut().unwrap() ^= 1;
    let parts = [valid.header(), chunk(b"IDAT", &data), chunk(b"IEND", b"")];
    assert_invalid_data(&parts.concat());
    // 圧縮したデータのヘッダーが不正。
    let mut broken = valid.header();
    broken.extend(chunk(b"IDAT", &[0; 16]));
    broken.extend(chunk(b"IEND", b""));
    assert_invalid_data(&broken);
    // 画素のデータが足りない。
    let mut short = Png::new(2, 8, RGB, &[&[1; 6]]);
    short.height = 2;
    assert_invalid_data(&short.build());
    // `PLTE`がない。
    assert_invalid_data(&Png::new(1, 8, INDEXED, &[&[0]]).build());
    // 色の形式とビット数の組み合わせが不正。
    assert_invalid_data(&Png::new(1, 4, RGB, &[&[0; 3]]).build());
    // フィルターの種類が不正。
    let mut filter = Png::new(1, 8, GRAY, &[&[0]]);
    filter.data[0] = 5;
    assert_invalid_data(&filter.build());
}

#[test]
fn 不正な大きさを調べる() {
    for (width, height) in [(16385, 16384), (0x7fff_ffff, 0x7fff_ffff)] {
        let mut png = Png::new(1, 8, GRAY, &[]);
        (png.width, png.height) = (width, height);
        assert_invalid_size(&png.build());
    }
    for (width, height) in [(0, 1), (1, 0)] {
        let mut png = Png::new(1, 8, GRAY, &[]);
        (png.width, png.height) = (width, height);
        assert_invalid_data(&png.build());
    }
}

#[test]
fn 壊れたデータでpanicしない() {
    let png = Png::new(3, 4, INDEXED, &[&[0x01, 0x20], &[0x21, 0x00]])
        .with(b"PLTE", &[1; 9])
        .with(b"tRNS", &[1, 2]);
    assert_no_panic(&png.build());
    let mut png = Png::new(1, 16, RGB, &[&[1; 6]]).with(b"tRNS", &[1; 6]);
    png.interlace = 1;
    assert_no_panic(&png.build());
}

/// 保存したファイルを、`png`クレートを使わずに読む。色の形式と、フィルターを元に戻した行を返す。
fn decode(file: &[u8], width: usize, height: usize) -> (u8, Vec<u8>) {
    let mut rest = file.strip_prefix(b"\x89PNG\r\n\x1a\n").unwrap();
    let (mut kinds, mut header, mut data) = (Vec::new(), Vec::new(), Vec::new());
    while !rest.is_empty() {
        let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        let body = &rest[4..8 + len];
        assert_eq!(rest[8 + len..12 + len], crc32(body).to_be_bytes());
        kinds.push(body[..4].to_vec());
        match &body[..4] {
            b"IHDR" => header.extend(&body[4..]),
            b"IDAT" => data.extend(&body[4..]),
            _ => {}
        }
        rest = &rest[12 + len..];
    }
    kinds.dedup();
    assert_eq!(kinds, [b"IHDR", b"IDAT", b"IEND"]);
    assert_eq!(header[..4], (width as u32).to_be_bytes());
    assert_eq!(header[4..8], (height as u32).to_be_bytes());
    // 8ビットで、インターレースなし。
    assert_eq!((header[8], &header[10..]), (8, &[0, 0, 0][..]));
    let color_type = header[9];
    let channels = if color_type == RGBA { 4 } else { 3 };

    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(&data[..])
        .read_to_end(&mut raw)
        .unwrap();
    let pitch = width * channels;
    assert_eq!(raw.len(), (pitch + 1) * height);
    let mut pixels: Vec<u8> = Vec::new();
    for (y, line) in raw.chunks(pitch + 1).enumerate() {
        for x in 0..pitch {
            let at = |dx: usize, dy: usize| {
                if x < dx || y < dy {
                    0
                } else {
                    i32::from(pixels[pixels.len() - dx - dy * pitch])
                }
            };
            let (left, up) = (at(channels, 0), at(0, 1));
            let predicted = match line[0] {
                0 => 0,
                1 => left,
                2 => up,
                3 => (left + up) / 2,
                4 => {
                    let corner = at(channels, 1);
                    let distance = |value: &i32| (left + up - corner - value).abs();
                    [left, up, corner].into_iter().min_by_key(distance).unwrap()
                }
                filter => panic!("フィルターの種類が不正です: {filter}"),
            };
            pixels.push(line[1 + x].wrapping_add(predicted as u8));
        }
    }
    (color_type, pixels)
}

#[test]
fn アルファの有無に合わせて保存する() {
    // 青、緑、赤、アルファの順に並ぶ、2×2の画像。行の間に余白がある。
    let data = vec![1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 9, 10, 11, 0, 13, 14, 15, 255];
    let argb = BaseImage::from_raw(2, 2, ColorData::ARGB8, 10, data.clone()).unwrap();
    let rgba = [3, 2, 1, 4, 7, 6, 5, 8, 11, 10, 9, 0, 15, 14, 13, 255];
    assert_eq!(
        decode(&encode(&argb, 6).unwrap(), 2, 2),
        (RGBA, rgba.to_vec())
    );
    let xrgb = BaseImage::from_raw(2, 2, ColorData::XRGB8, 10, data).unwrap();
    let rgb = vec![3, 2, 1, 7, 6, 5, 11, 10, 9, 15, 14, 13];
    assert_eq!(decode(&encode(&xrgb, 6).unwrap(), 2, 2), (RGB, rgb));

    for (color_data, expected) in [
        (ColorData::PAL8, (RGB, vec![9, 8, 7, 0, 0, 0])),
        (
            ColorData::PAL8_ALPHA,
            (RGBA, vec![9, 8, 7, 6, 0, 0, 0, 255]),
        ),
    ] {
        let mut image = BaseImage::from_raw(2, 1, color_data, 2, vec![200, 0]).unwrap();
        let palette = image.palette_mut().unwrap();
        palette[200] = ColorU8::new(9, 8, 7, 6);
        palette[0] = ColorU8::new(0, 0, 0, 255);
        assert_eq!(decode(&encode(&image, 6).unwrap(), 2, 1), expected);
    }
}

#[test]
fn 圧縮率を指定する() {
    // 周期の長い模様と、不規則な値を混ぜる。
    let (width, height) = (97, 61);
    let mut seed = 1_u32;
    let data: Vec<u8> = (0..width * height * 3)
        .map(|index| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let noise = seed >> 16 & 3;
            ((index / 7 * (index / 291 % 5)) as u32 + noise) as u8
        })
        .collect();
    let pitch = width * 3;
    let size = (width as u32, height as u32);
    let image = BaseImage::from_raw(size.0, size.1, ColorData::RGB8, pitch, data.clone()).unwrap();
    let expected: Vec<u8> = data
        .as_chunks()
        .0
        .iter()
        .flat_map(|[b, g, r]| [*r, *g, *b])
        .collect();
    let files: Vec<Vec<u8>> = (0..=10)
        .map(|level| encode(&image, level).unwrap())
        .collect();
    for file in &files {
        assert_eq!(decode(file, width, height), (RGB, expected.clone()));
    }
    // 圧縮しなければ、元のデータより大きくなる。
    assert!(files[0].len() > data.len());
    assert!(files[1].len() < data.len());
    assert!(files[9].len() < files[1].len());
    assert_eq!(files[10], files[9]);
    assert_ne!(files[6], files[9]);
}
