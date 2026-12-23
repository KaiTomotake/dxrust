//! JPEG形式の試験。期待値は、JPEG(ITU-T T.81)とJFIFの仕様から決める。

mod common;

use std::f64::consts::PI;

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
    jpeg_segment,
    jpeg_tables,
};
use dxrust_codec::image::{
    ImageFileError,
    image_size,
    jpeg::{JpegSampling, encode, exif},
};
use dxrust_core::{BaseImage, ColorData};

/// 1つの色で塗った8×8のブロックを、順に並べたデータ。`blocks`は、成分の番号と値(0から255)。
fn flat_blocks(blocks: &[(usize, i32)]) -> Vec<u8> {
    let mut writer = BitWriter::default();
    // 128を引いた値の差分。
    let mut previous = [128; 4];
    for (component, value) in blocks {
        writer.put_jpeg_dc(value - previous[*component]);
        writer.put_str("0");
        previous[*component] = *value;
    }
    writer.finish_jpeg()
}

/// 色の変換方法を表す、Adobeの`APP14`。
fn adobe(transform: u8) -> Vec<u8> {
    let mut data = b"Adobe\0\x64\0\0\0\0".to_vec();
    data.push(transform);
    jpeg_segment(0xee, &data)
}

fn jpeg(parts: &[Vec<u8>]) -> Vec<u8> {
    [vec![0xff, 0xd8], jpeg_tables(), parts.concat()].concat()
}

fn channels(argb: u32) -> [i32; 3] {
    let [_, r, g, b] = argb.to_be_bytes();
    [r, g, b].map(i32::from)
}

#[track_caller]
fn assert_near(actual: u32, expected: [f64; 3], tolerance: f64) {
    for (actual, expected) in channels(actual).into_iter().zip(expected) {
        let error = (f64::from(actual) - expected).abs();
        assert!(error <= tolerance, "{actual}は{expected}に近くありません");
    }
}

/// JFIFの変換式。
fn ycbcr_to_rgb(y: f64, cb: f64, cr: f64) -> [f64; 3] {
    let (cb, cr) = (cb - 128.0, cr - 128.0);
    [
        y + 1.402 * cr,
        y - 0.344_136 * cb - 0.714_136 * cr,
        y + 1.772 * cb,
    ]
    .map(|value| value.clamp(0.0, 255.0))
}

#[test]
fn グレースケールを読む() {
    // 幅も高さも8の倍数でない、横2×縦2ブロックの画像。
    let data = flat_blocks(&[(0, 200), (0, 0), (0, 255), (0, 77)]);
    let file = jpeg(&[jpeg_scan(11, 10, &[(1, 1)], data)]);
    let image = base_image(&file);
    assert_eq!((image.width(), image.height()), (11, 10));
    assert_eq!(image.color_data(), ColorData::PAL8);
    let expected: Vec<u32> = (0..110)
        .map(|index| match (index % 11 < 8, index / 11 < 8) {
            (true, true) => 0xffc8_c8c8,
            (false, true) => 0xff00_0000,
            (true, false) => 0xffff_ffff,
            (false, false) => 0xff4d_4d4d,
        })
        .collect();
    assert_eq!(argb_pixels(&image), expected);
}

#[test]
fn 交流成分を戻す() {
    // 直流の次は、横、縦の順に周波数が低い成分が並ぶ。
    let coefficients = [(1, 0, 25), (0, 1, -20), (0, 2, 17)];
    let mut writer = BitWriter::default();
    writer.put_jpeg_dc(10);
    for (_, _, value) in coefficients {
        writer.put_str("10");
        writer.put((value - i32::from(value < 0)) as u32, 5);
    }
    writer.put_str("0");
    let file = jpeg(&[jpeg_scan(8, 8, &[(1, 1)], writer.finish_jpeg())]);
    let image = base_image(&file);
    for y in 0..8 {
        for x in 0..8 {
            // T.81のA.3.3の式。`F(0, 0)`以外の成分は、8を掛けて戻す。
            let wave = |position: i32, frequency: i32| {
                let scale = if frequency == 0 { 0.5_f64.sqrt() } else { 1.0 };
                scale * (f64::from((2 * position + 1) * frequency) * PI / 16.0).cos()
            };
            let sum: f64 = coefficients
                .iter()
                .map(|(u, v, value)| f64::from(value * 8) * wave(x, *u) * wave(y, *v) / 4.0)
                .sum();
            let actual = image.get_pixel(x, y).unwrap().to_argb();
            // 規格が認める整数演算の誤差は1まで。
            assert_near(actual, [138.0 + sum; 3], 1.0);
        }
    }
}

#[test]
fn 色を変換する() {
    let colors = [
        (150, 90, 170),
        (30, 128, 128),
        (220, 140, 60),
        (60, 200, 20),
    ];
    for (y, cb, cr) in colors {
        let data = flat_blocks(&[(0, y), (1, cb), (2, cr)]);
        let image = base_image(&jpeg(&[jpeg_scan(5, 3, &[(1, 1); 3], data)]));
        assert_eq!(image.color_data(), ColorData::RGB8);
        let expected = ycbcr_to_rgb(y.into(), cb.into(), cr.into());
        for pixel in argb_pixels(&image) {
            assert_near(pixel, expected, 1.0);
        }
    }
    // Adobeのマーカーが変換なしを表す場合は、成分がそのまま赤、緑、青になる。
    let data = flat_blocks(&[(0, 10), (1, 100), (2, 250)]);
    let image = base_image(&jpeg(&[adobe(0), jpeg_scan(5, 3, &[(1, 1); 3], data)]));
    assert_eq!(argb_pixels(&image), [0xff0a_64fa; 15]);
}

#[test]
fn 間引いた色差を読む() {
    // 輝度の並ぶ順を確かめる。左上、右上、左下、右下。
    let gray = |values: &[i32]| {
        let mut blocks: Vec<_> = values.iter().map(|value| (0, *value)).collect();
        blocks.extend([(1, 128), (2, 128)]);
        blocks
    };
    let sampling = [(2, 2), (1, 1), (1, 1)];
    let data = flat_blocks(&gray(&[10, 60, 110, 160]));
    let image = base_image(&jpeg(&[jpeg_scan(16, 16, &sampling, data)]));
    for (index, pixel) in argb_pixels(&image).into_iter().enumerate() {
        let block = index % 16 / 8 + index / 128 * 2;
        let value = [10.0, 60.0, 110.0, 160.0][block];
        assert_near(pixel, [value; 3], 0.0);
    }

    let mut blocks = gray(&[10, 60]);
    blocks.extend(gray(&[110, 160]));
    let sampling = [(2, 1), (1, 1), (1, 1)];
    let image = base_image(&jpeg(&[jpeg_scan(32, 8, &sampling, flat_blocks(&blocks))]));
    for (index, pixel) in argb_pixels(&image).into_iter().enumerate() {
        assert_near(pixel, [[10.0, 60.0, 110.0, 160.0][index % 32 / 8]; 3], 0.0);
    }

    // 色差は、覆う範囲の全体に適用する。
    let blocks = [(0, 100), (0, 100), (0, 100), (0, 100), (1, 90), (2, 160)];
    let sampling = [(2, 2), (1, 1), (1, 1)];
    let image = base_image(&jpeg(&[jpeg_scan(16, 16, &sampling, flat_blocks(&blocks))]));
    for pixel in argb_pixels(&image) {
        assert_near(pixel, ycbcr_to_rgb(100.0, 90.0, 160.0), 1.0);
    }
}

#[test]
fn cmykを読む() {
    // Adobeのソフトウェアは、反転した値を書く。255がインクなしを表す。
    let ink = |value: i32, black: i32| f64::from(value * black) / 255.0;
    for black in [255, 128, 0] {
        let data = flat_blocks(&[(0, 200), (1, 100), (2, 50), (3, black)]);
        let file = jpeg(&[adobe(0), jpeg_scan(3, 2, &[(1, 1); 4], data)]);
        let image = base_image(&file);
        assert_eq!(image.color_data(), ColorData::RGB8);
        for pixel in argb_pixels(&image) {
            assert_near(
                pixel,
                [ink(200, black), ink(100, black), ink(50, black)],
                1.0,
            );
        }
    }
    // YCCKは、CMYを反転したRGBから変換してある。
    let data = flat_blocks(&[(0, 150), (1, 90), (2, 170), (3, 255)]);
    let image = base_image(&jpeg(&[adobe(2), jpeg_scan(3, 2, &[(1, 1); 4], data)]));
    let expected = ycbcr_to_rgb(150.0, 90.0, 170.0).map(|value| 255.0 - value);
    for pixel in argb_pixels(&image) {
        assert_near(pixel, expected, 1.0);
    }
}

#[test]
fn 段階的な方式を読む() {
    // 直流だけの走査の後に、交流の走査が続く。
    let frame = [8, 0, 8, 0, 8, 1, 1, 0x11, 0];
    let mut dc = BitWriter::default();
    dc.put_jpeg_dc(10);
    let mut ac = BitWriter::default();
    ac.put_str("10");
    ac.put(25, 5);
    ac.put_str("0");
    let file = jpeg(&[
        jpeg_segment(0xc2, &frame),
        jpeg_segment(0xda, &[1, 1, 0, 0, 0, 0]),
        dc.finish_jpeg(),
        jpeg_segment(0xda, &[1, 1, 0, 1, 63, 0]),
        ac.finish_jpeg(),
        vec![0xff, 0xd9],
    ]);
    let image = base_image(&file);
    for (index, pixel) in argb_pixels(&image).into_iter().enumerate() {
        let angle = (2 * (index % 8) + 1) as f64 * PI / 16.0;
        let expected = 138.0 + 200.0 * angle.cos() * 0.5_f64.sqrt() / 4.0;
        assert_near(pixel, [expected; 3], 1.0);
    }
}

#[test]
fn 途中で終わるデータを調べる() {
    let data = flat_blocks(&[(0, 200), (0, 0), (0, 255), (0, 77)]);
    let file = jpeg(&[jpeg_scan(16, 16, &[(1, 1)], data)]);
    assert_truncated(&file, 2, file.len());
    let data = flat_blocks(&[(0, 150), (1, 90), (2, 170)]);
    let file = jpeg(&[jpeg_scan(8, 8, &[(1, 1); 3], data)]);
    assert_truncated(&file, 2, file.len());
}

#[test]
fn 読めないデータを調べる() {
    let data = flat_blocks(&[(0, 200)]);
    let valid = jpeg(&[jpeg_scan(8, 8, &[(1, 1)], data)]);
    let frame = valid.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    let edit = |offset: usize, value: u8| {
        let mut file = valid.clone();
        file[frame + offset] = value;
        file
    };
    // 算術符号化の、ベースラインと段階的な方式。
    assert_unsupported(&edit(1, 0xc9));
    assert_unsupported(&edit(1, 0xca));
    // 1成分が12ビットの、拡張方式。
    let mut deep = edit(1, 0xc1);
    deep[frame + 4] = 12;
    assert_unsupported(&deep);
    // ほかの方式。`SOF4`、`SOF8`、`SOF12`の番号は、別のマーカーを表す。
    for marker in [0xc3, 0xc5, 0xc6, 0xc7, 0xcb, 0xcd, 0xce, 0xcf] {
        assert_unsupported(&edit(1, marker));
    }
    // 横の比率が3。仕様では正しいが、`zune-jpeg`が対応していない。
    assert_unsupported(&edit(11, 0x31));
    let sampling = [(3, 1), (1, 1), (1, 1)];
    let blocks = [(0, 1), (0, 2), (0, 3), (1, 128), (2, 128)];
    let mut file = jpeg(&[jpeg_scan(24, 8, &sampling, flat_blocks(&blocks))]);
    assert_unsupported(&file);
    file[frame + 1] = 0xc2;
    assert_unsupported(&file);
    // 縦か横の比率が4の成分に加えて、ほかの成分の比率も1でない。
    for (width, height, sampling, counts) in [
        (8, 32, [(1, 4), (1, 2), (1, 2)], [4, 2, 2]),
        (32, 16, [(4, 1), (1, 2), (1, 2)], [4, 2, 2]),
        (8, 32, [(1, 4), (1, 2), (1, 1)], [4, 2, 1]),
    ] {
        let blocks: Vec<_> = (0..3)
            .flat_map(|component| vec![(component, 128); counts[component]])
            .collect();
        let scan = jpeg_scan(width, height, &sampling, flat_blocks(&blocks));
        assert_unsupported(&jpeg(&[scan]));
    }
    // 対応している間引き方で、ハフマン表がない。
    let scan = jpeg_scan(32, 8, &[(4, 1), (1, 1), (1, 1)], vec![0; 8]);
    assert_invalid_data(&[&[0xff, 0xd8], &scan[..]].concat());
    // 仕様に反する比率。
    assert_invalid_data(&edit(11, 0x51));
    assert_invalid_data(&edit(11, 0x30));
    // 高さが0の画像は、画素の後のマーカーで高さを指定する。
    assert_unsupported(&edit(6, 0));
    // 幅が0。
    assert_invalid_data(&edit(8, 0));
    // 65535×65535は、画素数の上限を超える。
    let mut large = valid.clone();
    large[frame + 5..frame + 9].fill(0xff);
    assert_invalid_size(&large);
    // 成分が2つ。
    let data = flat_blocks(&[(0, 1), (1, 2)]);
    assert_unsupported(&jpeg(&[jpeg_scan(8, 8, &[(1, 1); 2], data)]));
    // ハフマン表がない。
    let data = flat_blocks(&[(0, 200)]);
    let no_tables = [vec![0xff, 0xd8], jpeg_scan(8, 8, &[(1, 1)], data)].concat();
    assert_invalid_data(&no_tables);
}

#[test]
fn 大きさは画素がなくても調べられる() {
    let file = jpeg(&[jpeg_scan(300, 7, &[(1, 1); 3], Vec::new())]);
    assert_eq!(image_size(&file, &[]), Ok((300, 7)));
}

#[test]
fn 壊れたデータでpanicしない() {
    let blocks = [(0, 10), (0, 60), (0, 100), (0, 9), (1, 90), (2, 160)];
    let sampling = [(2, 2), (1, 1), (1, 1)];
    assert_no_panic(&jpeg(&[jpeg_scan(11, 10, &sampling, flat_blocks(&blocks))]));
}

#[test]
fn exif情報を取り出す() {
    let exif_data = b"Exif\0\0II\x2a\0\xff\xda\xff\xd9";
    let app = |data: &[u8]| jpeg_segment(0xe1, data);
    let scan = jpeg_scan(8, 8, &[(1, 1)], flat_blocks(&[(0, 1)]));
    let start = vec![0xff, 0xd8];
    let jfif = jpeg_segment(0xe0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    let file = |parts: &[Vec<u8>]| [start.clone(), parts.concat()].concat();

    let with_exif = file(&[app(exif_data), scan.clone()]);
    assert_eq!(exif(&with_exif), Ok(Some(&exif_data[..])));
    // 前に`JFIF`やXMPがあり、2つ目のExif情報がある場合。
    let xmp = app(b"http://ns.adobe.com/xap/1.0/\0<x/>");
    let data = file(&[
        jfif.clone(),
        xmp.clone(),
        app(exif_data),
        app(b"Exif\0\0second"),
        scan.clone(),
    ]);
    assert_eq!(exif(&data), Ok(Some(&exif_data[..])));
    // 内容がない場合。
    let data = file(&[app(b"Exif\0\0"), scan.clone()]);
    assert_eq!(exif(&data), Ok(Some(&b"Exif\0\0"[..])));
    // マーカーの前の余分な値と、長さのないマーカー。
    let data = file(&[
        vec![
            0x12, 0xff, 0x00, 0xff, 0x01, 0xff, 0xd0, 0xff, 0xd7, 0xff, 0xff,
        ],
        app(exif_data),
    ]);
    assert_eq!(exif(&data), Ok(Some(&exif_data[..])));

    // 画素のデータより後と、`APP1`以外のマーカーは調べない。
    for parts in [
        vec![jfif, xmp, scan.clone()],
        vec![jpeg_segment(0xe2, exif_data), scan.clone()],
        vec![app(b"Exif\0II"), scan.clone()],
        vec![scan, app(exif_data)],
        vec![vec![0xff, 0xd9], app(exif_data)],
    ] {
        assert_eq!(exif(&file(&parts)), Ok(None));
    }
}

#[test]
fn exif情報を読めない場合を調べる() {
    let truncated = ImageFileError::Truncated { format: "JPEG" };
    let app = jpeg_segment(0xe1, b"Exif\0\0data");
    let file = [vec![0xff, 0xd8], app].concat();
    for len in 0..file.len() {
        let expected = if len < 2 {
            ImageFileError::UnknownFormat
        } else {
            truncated.clone()
        };
        assert_eq!(exif(&file[..len]), Err(expected), "{len}バイト");
    }
    assert_eq!(exif(b"BM\0\0"), Err(ImageFileError::UnknownFormat));
    for len in [0, 1] {
        let error = exif(&[0xff, 0xd8, 0xff, 0xe1, 0, len, 0, 0]).unwrap_err();
        assert!(
            matches!(error, ImageFileError::InvalidData { .. }),
            "{error:?}"
        );
    }
    // 長さが2なら、内容がない。
    let empty = [0xff, 0xd8, 0xff, 0xe1, 0, 2, 0xff, 0xd9];
    assert_eq!(exif(&empty), Ok(None));
}

/// マーカーの内容の一覧。`SOS`より前だけを調べる。
fn segments(file: &[u8]) -> Vec<(u8, &[u8])> {
    let mut rest = file.strip_prefix(&[0xff, 0xd8]).unwrap();
    let mut segments = Vec::new();
    while segments.last().is_none_or(|(marker, _)| *marker != 0xda) {
        let [0xff, marker, high, low, ..] = *rest else {
            panic!("マーカーがありません");
        };
        let len = usize::from(u16::from_be_bytes([high, low]));
        segments.push((marker, &rest[4..len + 2]));
        rest = &rest[len + 2..];
    }
    segments
}

fn image(width: u32, height: u32, color: impl Fn(u32, u32) -> [u8; 3]) -> BaseImage {
    let color = &color;
    // `RGB8`は、青、緑、赤の順に並ぶ。
    let data = (0..height)
        .flat_map(|y| (0..width).map(move |x| color(x, y)))
        .flat_map(|[r, g, b]| [b, g, r])
        .collect();
    BaseImage::from_raw(width, height, ColorData::RGB8, width as usize * 3, data).unwrap()
}

#[test]
fn 大きさと間引き方を保存する() {
    let source = image(18, 5, |x, y| [x as u8 * 9, y as u8 * 40, 77]);
    for (sampling, factor) in [
        (JpegSampling::Sample1x1, 0x11),
        (JpegSampling::Sample2x1, 0x21),
        (JpegSampling::Sample2x2, 0x22),
    ] {
        let file = encode(&source, 80, sampling).unwrap();
        let segments = segments(&file);
        let (marker, frame) = segments
            .iter()
            .find(|(m, _)| m & 0xf0 == 0xc0 && *m != 0xc4)
            .unwrap();
        // ベースライン方式で、1成分が8ビット、3成分。
        assert_eq!(*marker, 0xc0);
        assert_eq!(frame[..6], [8, 0, 5, 0, 18, 3]);
        assert_eq!([frame[7], frame[10], frame[13]], [factor, 0x11, 0x11]);
        assert!(file.ends_with(&[0xff, 0xd9]));
        assert_eq!(image_size(&file, &[]), Ok((18, 5)));
    }
    assert_eq!(JpegSampling::default(), JpegSampling::Sample2x2);
}

#[test]
fn 画質を指定する() {
    // T.81の付属書Kの表の、輝度と色差の先頭の6つ。ジグザグの順に並ぶ。
    let (luma, chroma) = ([16, 11, 12, 14, 12, 10], [17, 18, 18, 24, 21, 24]);
    // libjpegが、画質から求める倍率(%)。
    let cases = [
        (0, 5000),
        (1, 5000),
        (2, 2500),
        (25, 200),
        (49, 102),
        (50, 100),
        (75, 50),
        (90, 20),
        (100, 0),
        (255, 0),
    ];
    let source = image(16, 16, |x, y| [x as u8 * 16, y as u8 * 16, (x * y) as u8]);
    let mut previous: Option<usize> = None;
    for (quality, scale) in cases {
        let file = encode(&source, quality, JpegSampling::Sample1x1).unwrap();
        let mut tables = [[0; 6]; 2];
        for (_, data) in segments(&file).iter().filter(|(m, _)| *m == 0xdb) {
            for table in data.chunks(65) {
                tables[usize::from(table[0])].copy_from_slice(&table[1..7]);
            }
        }
        let expected = |base: [i32; 6]| base.map(|v| ((v * scale + 50) / 100).clamp(1, 255) as u8);
        assert_eq!(tables, [expected(luma), expected(chroma)], "画質{quality}");
        // 画質が高いほど大きくなる。
        assert!(previous.is_none_or(|len| len <= file.len()));
        previous = Some(file.len());
    }
}

#[test]
fn 保存した画像の誤差を調べる() {
    // 16×16ごとに1つの色で塗る。どの間引き方でも、ブロックの中の値がそろう。
    let colors = [
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 255],
        [0, 0, 0],
        [200, 120, 40],
    ];
    let source = image(40, 32, |x, y| colors[(y / 16 * 3 + x / 16) as usize]);
    for sampling in [
        JpegSampling::Sample1x1,
        JpegSampling::Sample2x1,
        JpegSampling::Sample2x2,
    ] {
        let loaded = base_image(&encode(&source, 100, sampling).unwrap());
        assert_eq!((loaded.width(), loaded.height()), (40, 32));
        for y in 0..32 {
            for x in 0..40 {
                // 色差を補間して広げるため、色の境目では隣の色が混ざる。
                if [x % 16, y % 16].iter().any(|edge| [0, 15].contains(edge)) {
                    continue;
                }
                let actual = loaded.get_pixel(x, y).unwrap().to_argb();
                let expected = channels(source.get_pixel(x, y).unwrap().to_argb());
                // Y、Cb、Crの丸めが0.5ずつで、青では0.5 + 1.772 * 0.5 + 0.5 = 1.9になる。
                assert_near(actual, expected.map(f64::from), 2.0);
            }
        }
    }
}

#[test]
fn 間引く範囲の色を平均する() {
    let (red, blue) = ([200, 60, 60], [60, 60, 200]);
    let ycbcr = |[r, g, b]: [u8; 3]| {
        let (r, g, b) = (f64::from(r), f64::from(g), f64::from(b));
        let y = 0.299 * r + 0.587 * g + 0.114 * b;
        (y, 128.0 + (b - y) / 1.772, 128.0 + (r - y) / 1.402)
    };
    let (red_value, blue_value) = (ycbcr(red), ycbcr(blue));
    let average = (
        (red_value.1 + blue_value.1) / 2.0,
        (red_value.2 + blue_value.2) / 2.0,
    );
    // 縦と横のしま模様。
    let by_column = image(16, 16, |x, _| if x % 2 == 0 { red } else { blue });
    let by_row = image(16, 16, |_, y| if y % 2 == 0 { red } else { blue });
    for (source, columns, sampling, averaged) in [
        (&by_column, true, JpegSampling::Sample1x1, false),
        (&by_row, false, JpegSampling::Sample1x1, false),
        (&by_column, true, JpegSampling::Sample2x1, true),
        (&by_row, false, JpegSampling::Sample2x1, false),
        (&by_column, true, JpegSampling::Sample2x2, true),
        (&by_row, false, JpegSampling::Sample2x2, true),
    ] {
        let loaded = base_image(&encode(source, 100, sampling).unwrap());
        for (index, pixel) in argb_pixels(&loaded).into_iter().enumerate() {
            let position = if columns { index % 16 } else { index / 16 };
            let (y, cb, cr) = if position % 2 == 0 {
                red_value
            } else {
                blue_value
            };
            let (cb, cr) = if averaged { average } else { (cb, cr) };
            // 平らな色の誤差に、しま模様を表す4つの交流成分の丸めの誤差が加わる。
            // 成分ごとに最大で0.5 * 4 * 0.18 = 0.35で、青では0.35 * (1 + 1.772) = 1.0になる。
            assert_near(pixel, ycbcr_to_rgb(y, cb, cr), 3.0);
        }
    }
}

#[test]
fn 保存できない画像を調べる() {
    let options = (90, JpegSampling::default());
    for (width, height) in [(65536, 1), (1, 65536)] {
        let image = BaseImage::new(width, height, ColorData::PAL8).unwrap();
        let error = encode(&image, options.0, options.1).unwrap_err();
        assert!(
            matches!(error, ImageFileError::Unsupported { .. }),
            "{error:?}"
        );
    }
    let image = BaseImage::new(65535, 1, ColorData::PAL8).unwrap();
    let file = encode(&image, options.0, options.1).unwrap();
    assert_eq!(image_size(&file, &[]), Ok((65535, 1)));
}
