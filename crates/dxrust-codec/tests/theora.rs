//! Ogg Theoraの読み取りの試験。
//!
//! 期待値は、公式のライブラリの復号結果(`data/theora/README.md`)と、仕様から決める。

mod common;

use std::{
    cell::Cell,
    error::Error,
    io::{self, Cursor, Read, Seek, SeekFrom},
    rc::Rc,
};

use common::{
    ogg::{FIRST, LAST, Page, Random},
    random_theora::random_stream,
    theora::{Config, Frame, Ranges, Token, Tree, delta, key, small_config, uniform},
};
use dxrust_codec::theora::{TheoraError, TheoraFrame, TheoraPixelFormat, TheoraReader, YuvPlane};
use dxrust_core::{BaseImage, ColorData};

macro_rules! files {
    ($($name:literal),* $(,)?) => {
        [$((
            $name,
            include_bytes!(concat!("data/theora/", $name, ".ogv")).as_slice(),
            include_bytes!(concat!("data/theora/", $name, ".yuv")).as_slice(),
        )),*]
    };
}

const ENCODED: [(&str, &[u8], &[u8]); 4] = files!["yuv420", "yuv422", "yuv444", "cropped"];
const RANDOM: [(&str, &[u8], &[u8]); 11] = files![
    "random_5",
    "random_137",
    "random_376",
    "random_1303",
    "random_27",
    "random_552",
    "random_6",
    "random_85",
    "random_59",
    "random_129",
    "random_167",
];
const TRUNCATED: (&str, &[u8], &[u8]) = files!["truncated"][0];
const YUV420: &[u8] = ENCODED[0].1;

fn open(bytes: &[u8]) -> Result<TheoraReader<Cursor<&[u8]>>, TheoraError> {
    TheoraReader::new(Cursor::new(bytes))
}

fn plane_bytes(plane: YuvPlane) -> Vec<u8> {
    let rows: Vec<&[u8]> = plane.rows().collect();
    assert_eq!(rows.len(), plane.height());
    assert!(rows.iter().all(|row| row.len() == plane.width()));
    rows.concat()
}

/// 3つの面を、上の行から順につなぐ。
fn frame_bytes(frame: &TheoraFrame) -> Vec<u8> {
    [frame.y(), frame.u(), frame.v()].map(plane_bytes).concat()
}

/// 画像の画素を、上の行から、青、緑、赤、残りの1バイトの順に返す。
fn pixels(image: &BaseImage) -> Vec<[u8; 4]> {
    let row = image.width() as usize * 4;
    image
        .data()
        .chunks(image.pitch())
        .flat_map(|line| line[..row].as_chunks().0)
        .copied()
        .collect()
}

/// `actual`が、仕様の4.2節と4.3節の式の値に最も近い整数かを確かめる。
#[track_caller]
fn assert_rgb(actual: [u8; 4], yuv: [u8; 3]) {
    let [y, u, v] = yuv.map(f64::from);
    let (y, pb, pr) = ((y - 16.0) / 219.0, (u - 128.0) / 224.0, (v - 128.0) / 224.0);
    let expected = [
        y + 1.772 * pb,
        y - (1.772 * 0.114 * pb + 1.402 * 0.299 * pr) / 0.587,
        y + 1.402 * pr,
    ];
    for (actual, expected) in actual.into_iter().zip(expected) {
        // 0.5に加えた値は、固定小数点数で計算することによる誤差の上限。
        let error = (f64::from(actual) - (expected * 255.0).clamp(0.0, 255.0)).abs();
        assert!(error <= 0.500_001, "{yuv:?}: {actual} {expected}");
    }
    assert_eq!(actual[3], 255);
}

/// 残りのフレームをすべて読む。
fn read_all<R: Read + Seek>(reader: &mut TheoraReader<R>) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    while let Some(frame) = reader.read().unwrap() {
        frames.push(frame_bytes(&frame));
    }
    assert_eq!(reader.position(), reader.total_frames());
    frames
}

fn decode(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut reader = open(bytes).unwrap();
    let frames = read_all(&mut reader);
    assert_eq!(frames.len() as u64, reader.total_frames());
    frames
}

/// フレームごとの、輝度の値。どの面も一様な画像だけに使う。
fn levels(bytes: &[u8]) -> Vec<u8> {
    decode(bytes)
        .iter()
        .map(|frame| {
            assert!(frame.iter().all(|&value| value == frame[0]), "{frame:?}");
            frame[0]
        })
        .collect()
}

#[track_caller]
fn invalid<T>(result: Result<T, TheoraError>) -> &'static str {
    match result.err() {
        Some(TheoraError::InvalidData { reason }) => reason,
        other => panic!("InvalidDataではありません: {other:?}"),
    }
}

#[track_caller]
fn unsupported<T>(result: Result<T, TheoraError>) -> &'static str {
    match result.err() {
        Some(TheoraError::Unsupported { reason }) => reason,
        other => panic!("Unsupportedではありません: {other:?}"),
    }
}

/// 1つのパケットを1つのページに入れ、最後のパケットの位置を付ける。
fn page(flags: u8, granule: i64, sequence: u32, packet: &[u8]) -> Page {
    Page::new(flags, granule, 1, sequence, &[packet])
}

/// 1ページに1つずつパケットを入れたファイル。位置は`granules`で決める。
fn file_with_granules(config: &Config, packets: &[(i64, Vec<u8>)]) -> Vec<u8> {
    let mut pages = config.pages(1, 1, &[]);
    for (granule, packet) in packets {
        pages.push(page(0, *granule, pages.len() as u32, packet));
    }
    Page::join(&pages)
}

#[test]
fn 公式のデコーダーと全画素が一致する() {
    for (name, bytes, expected) in ENCODED.into_iter().chain(RANDOM).chain([TRUNCATED]) {
        assert!(decode(bytes).concat() == expected, "{name}");
    }
}

#[test]
fn 公式の復号結果をrgbに変換する() {
    for (name, bytes, expected) in ENCODED.into_iter().chain(RANDOM) {
        let mut reader = open(bytes).unwrap();
        let info = reader.info();
        let mut rest = expected;
        while let Some(frame) = reader.read().unwrap() {
            let [luma, u, v] = [frame.y(), frame.u(), frame.v()].map(|plane| {
                let bytes;
                (bytes, rest) = rest.split_at(plane.width() * plane.height());
                (bytes, plane.width())
            });
            let image = frame.to_base_image().unwrap();
            assert_eq!((image.width(), image.height()), (info.width, info.height));
            assert_eq!(image.color_data(), ColorData::XRGB8);
            for (index, pixel) in pixels(&image).into_iter().enumerate() {
                let (x, y) = (index % luma.1, index / luma.1);
                let (chroma_x, chroma_y) = frame.chroma_position(x, y);
                let chroma = |plane: (&[u8], usize)| plane.0[chroma_y * plane.1 + chroma_x];
                assert_rgb(pixel, [luma.0[index], chroma(u), chroma(v)]);
            }
        }
        assert!(rest.is_empty(), "{name}");
    }
}

#[test]
fn 代表的な色をrgbに変換する() {
    let mut config = small_config(1, 1);
    // 直流成分の1が、画素の1に当たる値だけを使う。面の順は、輝度、青の色差、赤の色差。
    let convert = |config: &Config, [y, u, v]: [i32; 3]| {
        let packet = Frame::intra(config, 0).write(config, |block| {
            uniform([y, u, v][block[0] as usize] - 128)(block)
        });
        let bytes = config.file(&[packet]);
        let mut reader = open(&bytes).unwrap();
        let image = reader.read().unwrap().unwrap().to_base_image().unwrap();
        let pixels = pixels(&image);
        assert!(pixels.iter().all(|pixel| *pixel == pixels[0]));
        pixels[0]
    };
    for pixel_format in [0, 2, 3] {
        config.pixel_format = pixel_format;
        // BT.601の、黒、白、灰色。
        assert_eq!(convert(&config, [16, 128, 128]), [0, 0, 0, 255]);
        assert_eq!(convert(&config, [235, 128, 128]), [255, 255, 255, 255]);
        // (126 - 16) / 219 × 255 = 128.08
        assert_eq!(convert(&config, [126, 128, 128]), [128, 128, 128, 255]);
        // 赤(81, 90, 240)、緑(145, 54, 34)、青(41, 240, 110)。整数に丸めた色差による誤差がある。
        assert_eq!(convert(&config, [81, 90, 240]), [0, 0, 254, 255]);
        assert_eq!(convert(&config, [145, 54, 34]), [1, 255, 0, 255]);
        assert_eq!(convert(&config, [41, 240, 110]), [255, 0, 0, 255]);
        // 色の範囲の外。
        assert_eq!(convert(&config, [0, 128, 128]), [0, 0, 0, 255]);
        assert_eq!(convert(&config, [255, 128, 128]), [255, 255, 255, 255]);
        // 緑は -18.63 + 154.20 = 135.57 と 278.29 - 153.00 = 125.29。
        assert_eq!(convert(&config, [0, 0, 0]), [0, 136, 0, 255]);
        assert_eq!(convert(&config, [255, 255, 255]), [255, 125, 255, 255]);
    }
}

#[test]
fn 画像が最初に現れたフレームの番号を返す() {
    let config = small_config(1, 1);
    let mut unchanged = Frame::inter(&config, 0, 0, &[]);
    unchanged.coded.fill(false);
    unchanged.modes.clear();
    let unchanged = unchanged.write(&config, uniform(0));
    // 予約された値が0でない、復号できないキーフレーム。
    let broken = vec![0, 0x70];
    let packets = [
        key(&config, 10),
        Vec::new(),
        unchanged,
        delta(&config, 1),
        broken.clone(),
        key(&config, 20),
        delta(&config, 0),
        delta(&config, 1),
    ];
    // 7番目のフレームは欠ける。
    let mut first = config.pages(1, 1, &packets);
    first.remove(2 + 6);
    let second = config.pages(2, 1, &[broken, key(&config, 30), Vec::new()]);
    let bytes = Page::join(&[first, second].concat());
    let expected = [
        (0, 10),
        (0, 10),
        (0, 10),
        (3, 11),
        (3, 11),
        (5, 20),
        (5, 20),
        (7, 21),
        // つないだ部分の最初は、灰色の画像から始まる。
        (8, 128),
        (9, 30),
        (9, 30),
    ];
    let mut reader = open(&bytes).unwrap();
    assert_eq!(reader.total_frames(), expected.len() as u64);
    for frame in (0..11).chain((0..11).rev()).chain([2, 7, 1, 9, 4, 6, 10]) {
        reader.seek(frame).unwrap();
        let image = reader.read().unwrap().unwrap();
        let actual = (image.first_frame(), frame_bytes(&image)[0]);
        assert_eq!(actual, expected[frame as usize], "{frame}");
    }
}

#[test]
fn 乱数で作ったデータは生成の処理と一致する() {
    for (name, bytes, _) in RANDOM {
        let seed = name.strip_prefix("random_").unwrap().parse().unwrap();
        let (config, packets) = random_stream(seed, 3);
        assert!(config.file(&packets) == bytes, "{name}");
    }
    let (config, mut packets) = random_stream(167, 3);
    for packet in &mut packets {
        packet.truncate(packet.len() * 2 / 3);
    }
    assert!(config.file(&packets) == TRUNCATED.1);
}

#[test]
fn 動画の情報を返す() {
    // `reference.c`で指定した値。
    let expected = [
        (64, 48, TheoraPixelFormat::Yuv420, 10),
        (48, 64, TheoraPixelFormat::Yuv422, 6),
        (48, 32, TheoraPixelFormat::Yuv444, 6),
        (45, 38, TheoraPixelFormat::Yuv420, 8),
    ];
    for ((name, bytes, _), (width, height, format, frames)) in ENCODED.into_iter().zip(expected) {
        let reader = open(bytes).unwrap();
        let info = reader.info();
        assert_eq!((info.width, info.height), (width, height), "{name}");
        assert_eq!(info.pixel_format, format, "{name}");
        assert_eq!(info.frame_rate_numerator, 30000);
        assert_eq!(info.frame_rate_denominator, 1001);
        assert_eq!(info.frame_rate(), 30000.0 / 1001.0);
        assert_eq!(reader.total_frames(), frames, "{name}");
        assert_eq!(reader.position(), 0);
    }

    // 32ビットのすべてを使う値。
    let mut config = small_config(1, 1);
    config.frame_rate = [u32::MAX, 0x8000_0001];
    let info = open(&config.file(&[])).unwrap().info();
    assert_eq!(info.frame_rate_numerator, u32::MAX);
    assert_eq!(info.frame_rate_denominator, 0x8000_0001);
    assert_eq!(
        info.frame_rate(),
        f64::from(u32::MAX) / f64::from(0x8000_0001_u32)
    );
}

#[test]
fn どの順に読んでも結果が同じになる() {
    let mut random = Random(1);
    for (name, bytes, _) in ENCODED.into_iter().chain(RANDOM) {
        let expected = decode(bytes);
        let mut reader = open(bytes).unwrap();
        let total = expected.len() as u32;
        let orders = (0..total)
            .rev()
            .chain((0..total).flat_map(|frame| [frame, frame]))
            .chain((0..60).map(|_| random.below(total)))
            .collect::<Vec<_>>();
        for frame in orders {
            reader.seek(frame.into()).unwrap();
            assert_eq!(reader.position(), frame.into());
            let actual = frame_bytes(&reader.read().unwrap().unwrap());
            assert!(actual == expected[frame as usize], "{name} {frame}");
            assert_eq!(reader.position(), u64::from(frame) + 1);
        }
    }
}

#[test]
fn 動画の終わりと範囲外の位置() {
    let config = small_config(1, 1);
    let bytes = config.file(&[key(&config, 10), delta(&config, 1), delta(&config, 1)]);
    let mut reader = open(&bytes).unwrap();
    assert_eq!(reader.total_frames(), 3);
    reader.seek(3).unwrap();
    assert!(reader.read().unwrap().is_none());
    assert!(reader.read().unwrap().is_none());
    assert_eq!(reader.position(), 3);
    reader.seek(1).unwrap();
    for frame in [4, u64::MAX] {
        let error = reader.seek(frame).unwrap_err();
        assert_eq!(error, TheoraError::FrameOutOfRange { frame, total: 3 });
    }
    // 失敗した移動では、位置が変わらない。
    assert_eq!(reader.position(), 1);
    assert_eq!(
        reader.read().unwrap().unwrap().y().rows().next().unwrap(),
        [11; 16]
    );
}

#[test]
fn フレームのない動画も開ける() {
    let config = small_config(2, 1);
    let bytes = config.file(&[]);
    let mut reader = open(&bytes).unwrap();
    assert_eq!((reader.info().width, reader.info().height), (32, 16));
    assert_eq!(reader.total_frames(), 0);
    assert!(reader.read().unwrap().is_none());
    reader.seek(0).unwrap();
    assert_eq!(
        reader.seek(1),
        Err(TheoraError::FrameOutOfRange { frame: 1, total: 0 })
    );
}

#[test]
fn つながれた動画を続けて読む() {
    let first = small_config(1, 1);
    // 符号化した画像の大きさ、量子化、位置の書き方は、変わってもよい。
    let mut second = small_config(2, 2);
    second.picture = [16, 16, 7, 5];
    second.dc_scale = [200; 64];
    second.granule_shift = 3;
    let empty = small_config(1, 1);
    let first_packets = [key(&first, 10), delta(&first, 5), delta(&first, 5)];
    let second_packets = [key(&second, 128 + 20), delta(&second, 1)];
    let expected = [10, 15, 20, 168, 170, 10, 15, 20];

    for serials in [[1, 2, 3, 4], [1; 4]] {
        let bytes = Page::join(
            &[
                first.pages(serials[0], 2, &first_packets),
                second.pages(serials[1], 2, &second_packets),
                empty.pages(serials[2], 2, &[]),
                first.pages(serials[3], 1, &first_packets),
            ]
            .concat(),
        );
        assert_eq!(levels(&bytes), expected);
        let mut reader = open(&bytes).unwrap();
        for frame in [7, 2, 3, 2, 4, 0, 6, 5, 1] {
            reader.seek(frame).unwrap();
            let image = frame_bytes(&reader.read().unwrap().unwrap());
            assert_eq!(image[0], expected[frame as usize], "{frame}");
        }
    }
}

#[test]
fn つながれた動画の途中で情報が変わればエラーを返す() {
    let config = small_config(2, 2);
    let changed = |change: fn(&mut Config)| {
        let mut other = config.clone();
        change(&mut other);
        let pages = [config.pages(1, 1, &[]), other.pages(2, 1, &[])].concat();
        open(&Page::join(&pages)).map(|_| ())
    };
    changed(|_| ()).unwrap();
    let changes: [fn(&mut Config); 5] = [
        |config| config.picture[0] = 31,
        |config| config.picture[1] = 31,
        |config| config.pixel_format = 3,
        |config| config.frame_rate[0] = 31,
        |config| config.frame_rate[1] = 2,
    ];
    for change in changes {
        assert_eq!(
            unsupported(changed(change)),
            "途中で、画像の大きさや形式、1秒当たりのフレームの数の分子か分母が変わります"
        );
    }
}

#[test]
fn ほかのストリームが混ざっていても最初の映像だけを読む() {
    let config = small_config(1, 1);
    let mut other = small_config(3, 1);
    other.frame_rate = [10, 1];
    let packets = [key(&config, 10), delta(&config, 5), delta(&config, 5)];
    let pages = config.pages(5, 1, &packets);
    let other_pages = other.pages(6, 1, &[key(&other, 90), key(&other, 91), key(&other, 92)]);
    let sound: Vec<Page> = (0..5)
        .map(|sequence| {
            let flags = if sequence == 0 { FIRST } else { 0 };
            Page::new(flags, 0, 7, sequence, &[b"\x01vorbis"])
        })
        .collect();
    let mut mixed = Vec::new();
    for index in 0..5 {
        mixed.extend([sound[index].clone(), pages[index].clone()]);
        mixed.extend(other_pages.get(index).cloned());
    }
    let bytes = Page::join(&mixed);
    assert_eq!(open(&bytes).unwrap().info().width, 16);
    assert_eq!(levels(&bytes), [10, 15, 20]);
}

#[test]
fn theoraを含まないファイルはエラーを返す() {
    let vorbis = Page::new(FIRST, 0, 1, 0, &[b"\x01vorbis"]).bytes();
    let config = small_config(1, 1);
    // ストリームの最初のページでなければ、識別ヘッダーとみなさない。
    let mut not_first = config.pages(1, 1, &[]);
    not_first[0].flags = 0;
    let not_first = Page::join(&not_first);
    for bytes in [
        &b""[..],
        b"OggS",
        b"RIFF....AVI ",
        &[0; 100],
        &vorbis,
        &not_first,
    ] {
        assert_eq!(open(bytes).err(), Some(TheoraError::UnknownFileFormat));
    }
}

#[test]
fn 欠けたページの時刻では前の画像を返す() {
    let config = small_config(1, 1);
    let packets = [
        key(&config, 10),
        delta(&config, 1),
        delta(&config, 2),
        delta(&config, 4),
        key(&config, 100),
        delta(&config, 8),
    ];
    let pages = config.pages(1, 1, &packets);
    let without = |numbers: &[usize]| {
        let mut rest = pages.clone();
        for &number in numbers.iter().rev() {
            // 識別ヘッダー、ほかのヘッダーの順に、2ページある。
            rest.remove(number + 2);
        }
        Page::join(&rest)
    };
    assert_eq!(levels(&without(&[])), [10, 11, 13, 17, 100, 108]);
    assert_eq!(levels(&without(&[1])), [10, 10, 12, 16, 100, 108]);
    assert_eq!(levels(&without(&[1, 2])), [10, 10, 10, 14, 100, 108]);
    // キーフレームが欠けると、その前の画像を基に続ける。
    assert_eq!(levels(&without(&[4])), [10, 11, 13, 17, 17, 25]);
    // 最初のフレームが欠けると、灰色の画像を基に復号する。番号は、残った最初のフレームから数える。
    assert_eq!(levels(&without(&[0])), [129, 131, 135, 100, 108]);
    // 最後のフレームが欠けると、その分だけ短くなる。
    assert_eq!(levels(&without(&[5])), [10, 11, 13, 17, 100]);

    // 欠けた時刻から読み始めても同じになる。
    let bytes = without(&[1, 2]);
    let mut reader = open(&bytes).unwrap();
    for (frame, level) in [(2, 10), (3, 14), (1, 10), (5, 108), (4, 100), (2, 10)] {
        reader.seek(frame).unwrap();
        let image = frame_bytes(&reader.read().unwrap().unwrap());
        assert_eq!(image[0], level, "{frame}");
    }
}

#[test]
fn 複数のページにまたがるパケットを読む() {
    let config = small_config(1, 1);
    // 終わりの余分なデータは使われない。
    let long = |mut packet: Vec<u8>| {
        packet.resize(70_000, 0xFF);
        packet
    };
    let packets = [
        key(&config, 10),
        long(delta(&config, 1)),
        delta(&config, 2),
        long(key(&config, 50)),
        delta(&config, 4),
    ];
    // 1ページにすべてを入れようとして、パケットが複数のページに分かれる。
    let pages = config.pages(1, 5, &packets);
    assert_eq!(pages.len(), 5);
    let bytes = Page::join(&pages);
    assert_eq!(levels(&bytes), [10, 11, 13, 50, 54]);
    let mut reader = open(&bytes).unwrap();
    for (frame, level) in [(4, 54), (3, 50), (2, 13), (1, 11), (0, 10)] {
        reader.seek(frame).unwrap();
        let image = frame_bytes(&reader.read().unwrap().unwrap());
        assert_eq!(image[0], level, "{frame}");
    }

    // 1つのパケットの途中が欠けると、そのパケットだけを失う。
    let mut pages = config.pages(1, 1, &packets);
    assert_eq!(pages.len(), 2 + 1 + 2 + 1 + 2 + 1);
    pages.remove(4);
    assert_eq!(levels(&Page::join(&pages)), [10, 10, 12, 50, 54]);
}

#[test]
fn ヘッダーが複数のページにまたがっていても読む() {
    let mut config = small_config(1, 1);
    config.matrices = vec![[8; 64]; 384];
    config.trees = (0..80)
        .map(|_| Tree::balanced(&(0..32).collect::<Vec<_>>()))
        .collect();
    let [identification, mut comment, setup] = config.headers();
    comment.resize(80_000, b' ');
    let mut pages = vec![Page::new(FIRST, 0, 1, 0, &[&identification])];
    common::ogg::add_packets(&mut pages, 0, &[&comment, &setup]);
    assert_eq!(pages.len(), 3);
    pages.push(page(LAST, config.granule(0, 0), 3, &key(&config, 77)));
    assert_eq!(levels(&Page::join(&pages)), [77]);

    pages.remove(1);
    assert_eq!(
        invalid(open(&Page::join(&pages))),
        "3つのヘッダーが順に並んでいません"
    );
}

#[test]
fn 最初のフレームを0として番号を付ける() {
    let config = small_config(1, 1);
    let at = |key, frame| config.granule(key, frame);
    // 途中から切り出した動画。3つ目の時刻のデータがない。
    let bytes = file_with_granules(
        &config,
        &[
            (at(100, 100), key(&config, 10)),
            (at(100, 101), delta(&config, 1)),
            (at(100, 103), delta(&config, 2)),
            (at(104, 104), key(&config, 40)),
        ],
    );
    assert_eq!(levels(&bytes), [10, 11, 11, 13, 40]);

    // 1ページに複数あれば、最後のパケットから逆に数える。
    let mut pages = config.pages(1, 1, &[]);
    pages.push(page(0, at(20, 20), 2, &key(&config, 10)));
    let [first, second] = [delta(&config, 1), delta(&config, 2)];
    pages.push(Page::new(0, at(20, 25), 1, 3, &[&first, &second]));
    assert_eq!(levels(&Page::join(&pages)), [10, 10, 10, 10, 11, 13]);
}

#[test]
fn 位置の情報が不正でも1つずつ進める() {
    let config = small_config(1, 1);
    let at = |key, frame| config.granule(key, frame);
    let file = |granules: [i64; 4]| {
        let packets = [
            key(&config, 10),
            delta(&config, 1),
            delta(&config, 2),
            delta(&config, 4),
        ];
        file_with_granules(
            &config,
            &granules.into_iter().zip(packets).collect::<Vec<_>>(),
        )
    };
    for granules in [
        // 戻る、同じ、負、情報がない。
        [at(9, 9), at(0, 5), at(0, 0), at(0, 1)],
        [at(3, 3); 4],
        [i64::MIN, -2, -5, i64::MIN],
        [-1; 4],
        [0; 4],
    ] {
        assert_eq!(levels(&file(granules)), [10, 11, 13, 17], "{granules:?}");
    }
    // 途中だけ情報がないときは、次の情報に合わせる。
    assert_eq!(
        levels(&file([at(0, 0), -1, at(0, 4), at(0, 5)])),
        [10, 11, 11, 11, 13, 17]
    );
    // 最初のフレームの情報がないときは、最初にある情報から逆に数える。
    assert_eq!(
        levels(&file([-1, at(7, 9), at(7, 10), at(7, 12)])),
        [10, 11, 13, 13, 17]
    );
    // ページの中のパケットが、負の番号になる位置。
    let mut pages = config.pages(1, 1, &[]);
    let [first, second] = [key(&config, 10), delta(&config, 1)];
    pages.push(Page::new(0, 0, 1, 2, &[&first, &second]));
    pages.push(page(0, config.granule(0, 2), 3, &delta(&config, 2)));
    assert_eq!(levels(&Page::join(&pages)), [10, 11, 11, 13]);
}

#[test]
fn 極端に大きな位置を扱う() {
    let mut config = small_config(1, 1);
    config.granule_shift = 0;
    let bytes = |count: usize| {
        let link = file_with_granules(
            &config,
            &[(0, key(&config, 10)), (i64::MAX, delta(&config, 5))],
        );
        link.repeat(count)
    };
    const LINK: u64 = 1 << 63;
    let single = bytes(1);
    let mut reader = open(&single).unwrap();
    assert_eq!(reader.total_frames(), LINK);
    for (frame, level) in [(LINK - 1, 15), (LINK - 2, 10), (0, 10), (LINK / 2, 10)] {
        reader.seek(frame).unwrap();
        let image = frame_bytes(&reader.read().unwrap().unwrap());
        assert_eq!(image[0], level, "{frame}");
    }
    reader.seek(LINK).unwrap();
    assert!(reader.read().unwrap().is_none());
    // 合計が2の64乗になり、表せない。
    assert_eq!(invalid(open(&bytes(2))), "フレームの数が多すぎます");

    // 位置の情報の分け方は、識別ヘッダーで決まる。
    config.granule_shift = 31;
    let granule = |key: i64, offset: i64| key << 31 | offset;
    let bytes = file_with_granules(
        &config,
        &[
            (granule(1, 0), key(&config, 10)),
            (granule(1, 0x7FFF_FFFF), delta(&config, 5)),
        ],
    );
    assert_eq!(open(&bytes).unwrap().total_frames(), 1 << 31);
}

#[test]
fn 復号できないパケットでは画像が変わらない() {
    let config = small_config(1, 1);
    let mut reserved = key(&config, 200);
    // キーフレームの、量子化の番号に続く予約された3ビット。
    reserved[1] |= 0b0111_0000;
    for bit in [0b0100_0000, 0b0010_0000, 0b0001_0000] {
        let mut packet = key(&config, 200);
        assert_eq!(packet[1] & 0b0111_0000, 0);
        packet[1] |= bit;
        let packets = [
            key(&config, 10),
            delta(&config, 1),
            packet,
            delta(&config, 2),
        ];
        assert_eq!(levels(&config.file(&packets)), [10, 11, 11, 13]);
    }
    let packets = [
        key(&config, 10),
        Vec::new(),
        delta(&config, 1),
        reserved,
        Vec::new(),
        delta(&config, 2),
        Vec::new(),
    ];
    let bytes = config.file(&packets);
    let expected = [10, 10, 11, 11, 11, 13, 13];
    assert_eq!(levels(&bytes), expected);
    let mut reader = open(&bytes).unwrap();
    for frame in (0..expected.len()).rev() {
        reader.seek(frame as u64).unwrap();
        let image = frame_bytes(&reader.read().unwrap().unwrap());
        assert_eq!(image[0], expected[frame], "{frame}");
    }
}

#[test]
fn 映像ではないパケットは数えない() {
    let config = small_config(1, 1);
    let mut pages = config.pages(1, 1, &[]);
    let packets = [
        b"\x83theora".to_vec(),
        key(&config, 10),
        vec![0xFF],
        delta(&config, 1),
        vec![0x80],
    ];
    let bodies: Vec<&[u8]> = packets.iter().map(Vec::as_slice).collect();
    pages.push(Page::new(0, config.granule(0, 1), 1, 2, &bodies));
    pages.push(page(0, config.granule(0, 2), 3, &delta(&config, 2)));
    let bytes = Page::join(&pages);
    assert_eq!(levels(&bytes), [10, 11, 13]);
    let mut reader = open(&bytes).unwrap();
    reader.seek(2).unwrap();
    assert_eq!(
        reader.read().unwrap().unwrap().y().rows().next().unwrap(),
        [13; 16]
    );
}

#[test]
fn 最初のキーフレームより前は灰色の画像を基に復号する() {
    let config = small_config(1, 1);
    let golden = Frame::inter(&config, 0, 5, &[]).write(&config, uniform(-3));
    let packets = [
        Vec::new(),
        delta(&config, 1),
        delta(&config, 1),
        golden.clone(),
        key(&config, 10),
        delta(&config, 1),
        golden,
    ];
    let bytes = config.file(&packets);
    let expected = [128, 129, 130, 125, 10, 11, 7];
    assert_eq!(levels(&bytes), expected);
    // 戻って読み直すときも、灰色の画像から始める。
    let mut reader = open(&bytes).unwrap();
    for frame in [6, 0, 2, 1, 3, 5, 0] {
        reader.seek(frame as u64).unwrap();
        let image = frame_bytes(&reader.read().unwrap().unwrap());
        assert_eq!(image[0], expected[frame], "{frame}");
    }
}

#[test]
fn 画像は左下から並ぶブロックを上の行から返す() {
    // 交流成分は予測されないため、係数を置いたブロックだけが変わる。
    for (pixel_format, chroma) in [(0, [2, 2]), (2, [2, 4]), (3, [4, 4])] {
        let mut config = small_config(2, 2);
        config.pixel_format = pixel_format;
        for (plane, [columns, rows]) in [(0, [4, 4]), (1, chroma), (2, chroma)] {
            for target in
                (0..columns * rows).map(|number| [plane, number % columns, number / columns])
            {
                let packet = Frame::intra(&config, 0).write(&config, |block| {
                    let mut coefficients = [0; 64];
                    // 横に1つ目の成分。左が明るくなる。
                    coefficients[1] = if block == target { 20 } else { 0 };
                    coefficients
                });
                let bytes = config.file(&[packet]);
                let mut reader = open(&bytes).unwrap();
                let frame = reader.read().unwrap().unwrap();
                let planes = [frame.y(), frame.u(), frame.v()];
                for (number, image) in (0..).zip(planes) {
                    for (y, row) in (0..).zip(image.rows().rev()) {
                        for (x, &value) in (0..).zip(row) {
                            let is_target = [number, x / 8, y / 8] == target;
                            let order = match (is_target, x % 8 < 4) {
                                (false, _) => value == 128,
                                (true, true) => value > 128,
                                (true, false) => value < 128,
                            };
                            assert!(order, "{target:?} {number} {x} {y} {value}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn 途中で終わる映像のパケットでは0のビットが続くとみなす() {
    let mut config = small_config(1, 1);
    // `0`が、値が1の係数を表す木。
    let tree = Tree::Branch(Box::new([Tree::Leaf(9), Tree::Leaf(0)]));
    config.trees = vec![tree; 80];
    let ones = Frame::intra(&config, 0).write(&config, |_| [1; 64]);
    assert!(ones.iter().all(|&byte| byte == 0));
    let expected = decode(&config.file(&[ones]));
    assert_ne!(expected[0], [128; 384]);
    for len in 1..60 {
        assert_eq!(decode(&config.file(&[vec![0; len]])), expected, "{len}");
    }

    // どこで終わっても、続けて読める。
    let (config, packets) = random_stream(5, 3);
    for number in 0..packets.len() {
        for len in 1..packets[number].len() {
            let mut packets = packets.clone();
            packets[number].truncate(len);
            let actual = decode(&config.file(&packets));
            packets[number].resize(20_000, 0);
            assert!(actual == decode(&config.file(&packets)), "{number} {len}");
        }
    }
}

#[test]
fn 直流成分の予測が周りの値から128離れるまでは使う() {
    let config = small_config(1, 1);
    // 左下を-158、右下と左上を0にする。右上の予測は、(29 * 0 + 26 * 158 + 29 * 0) / 32 = 128になる。
    // 下と左の値との差は128で、上限を超えない。左下の値との差は超えるため、左下の値を予測とする。
    // 右上は、-158 + 200 = 42になる。
    let packet = Frame::intra(&config, 0).write(&config, |[plane, column, row]| {
        let mut coefficients = [0; 64];
        if plane == 0 {
            coefficients[0] = [[-158, 158], [158, 200]][row as usize][column as usize];
        }
        coefficients
    });
    let row = |left, right| [[left; 8], [right; 8]].concat();
    let luma = [row(128, 170).repeat(8), row(0, 128).repeat(8)].concat();
    assert_eq!(decode(&config.file(&[packet]))[0][..256], luma);
}

/// 仕様の7.9.1節の動き補償。画像の行は上から並ぶ。`unit`は、1画素に当たる動きベクトルの長さ。
fn moved(image: &[u8], [width, height]: [i32; 2], vector: [i32; 2], unit: [i32; 2]) -> Vec<u8> {
    let sample = |x: i32, y: i32, vector: [i32; 2]| {
        let x = (x + vector[0]).clamp(0, width - 1);
        // 動きベクトルの縦は上向き。
        let y = (y - vector[1]).clamp(0, height - 1);
        u32::from(image[(y * width + x) as usize])
    };
    // 端数を、0に近い方と遠い方に丸める。
    let near = [0, 1].map(|axis| vector[axis] / unit[axis]);
    let far = [0, 1].map(|axis| {
        vector[axis].signum() * vector[axis].unsigned_abs().div_ceil(unit[axis] as u32) as i32
    });
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| ((sample(x, y, near) + sample(x, y, far)) / 2) as u8)
        .collect()
}

#[test]
fn 動きベクトルの指す画素を写す() {
    let mut random = Random(3);
    for (pixel_format, chroma_unit) in [(0, [4, 4]), (2, [4, 2]), (3, [2, 2])] {
        for size in [[1, 1], [2, 1], [1, 2]] {
            let mut config = small_config(size[0], size[1]);
            config.pixel_format = pixel_format;
            let key = Frame::intra(&config, 0).write_tokens(&config, |context| {
                if context.index < 6 {
                    Token {
                        kind: 20,
                        extra: random.below(32),
                    }
                } else {
                    Token { kind: 0, extra: 0 }
                }
            });
            for number in 0..40 {
                let vector = match number {
                    0 => [31, 31],
                    1 => [-31, -31],
                    2 => [2, 0],
                    3 => [0, 2],
                    _ => [0; 2].map(|_: i32| random.below(63) as i32 - 31),
                };
                let mut frame = Frame::inter(&config, 0, 2, &[]);
                frame.vectors = vec![vector; (size[0] * size[1]) as usize];
                frame.has_fixed_vectors = number % 2 == 0;
                let frame = frame.write(&config, |_| [0; 64]);
                let frames = decode(&config.file(&[key.clone(), frame]));
                let mut start = 0;
                for (plane, blocks) in config.planes().into_iter().enumerate() {
                    let size = blocks.map(|count| count as i32 * 8);
                    let end = start + (size[0] * size[1]) as usize;
                    let unit = if plane == 0 { [2, 2] } else { chroma_unit };
                    let expected = moved(&frames[0][start..end], size, vector, unit);
                    assert!(frames[1][start..end] == expected, "{size:?} {vector:?}");
                    start = end;
                }
            }
        }
    }
}

#[test]
fn 係数の位置が64を超えたら捨てる() {
    let config = small_config(1, 1);
    // 60番目の成分の後に、範囲を超える記号を書く。
    let packet = |last: Token| {
        Frame::intra(&config, 0).write_tokens(&config, |context| match context.index {
            // 0が10個以上続いた後の1。
            0 | 11 | 22 | 33 | 44 => Token { kind: 29, extra: 0 },
            55 => Token { kind: 8, extra: 4 },
            60 => last,
            _ => unreachable!(),
        })
    };
    let end = decode(&config.file(&[packet(Token { kind: 0, extra: 0 })]));
    for last in [
        Token { kind: 7, extra: 7 },
        Token { kind: 8, extra: 63 },
        Token { kind: 27, extra: 0 },
        Token {
            kind: 28,
            extra: 0b111,
        },
        Token {
            kind: 29,
            extra: 0b1111,
        },
    ] {
        assert_eq!(decode(&config.file(&[packet(last)])), end, "{last:?}");
    }
    // 63番目の成分は使う。
    let inside = Token { kind: 25, extra: 0 };
    assert_ne!(decode(&config.file(&[packet(inside)])), end);
}

#[test]
fn 最大の長さを超えて続く印を読む() {
    // ブロックは64 * 64 * 1.5 = 6144個。1度に表せる連続は4129個まで。
    let config = small_config(32, 32);
    let coefficients = |_| {
        let mut coefficients = [0; 64];
        coefficients[1] = 1;
        coefficients
    };
    let packet = |quant_indices: &[u32], quants: Vec<u32>| {
        let mut frame = Frame::intra(&config, 0);
        frame.quant_indices = quant_indices.to_vec();
        frame.quants = quants;
        decode(&config.file(&[frame.write(&config, coefficients)])).remove(0)
    };
    let [weak, strong] = [0, 1].map(|index| packet(&[index], vec![0; 6144]));
    assert_ne!(weak, strong);
    assert!(packet(&[0, 1], vec![1; 6144]) == strong);
    assert!(packet(&[0, 1], vec![0; 6144]) == weak);

    let blocks = config.super_blocks().concat();
    for count in [4128, 4129, 4130] {
        let quants = (0..6144).map(|number| u32::from(number < count));
        let mixed = packet(&[0, 1], quants.collect());
        for (number, &[plane, column, row]) in blocks.iter().enumerate() {
            let [start, size] =
                [[0, 512], [512 * 512, 256], [512 * 512 * 5 / 4, 256]][plane as usize];
            let [column, row] = [column, row].map(|at| at as usize * 8);
            let source = if number < count { &strong } else { &weak };
            for y in row..row + 8 {
                let at = start + (size - 1 - y) * size + column;
                assert!(mixed[at..at + 8] == source[at..at + 8], "{count} {number}");
            }
        }
    }
}

#[test]
fn 表示する範囲を切り出す() {
    for (pixel_format, halves) in [(0, [1, 1]), (2, [1, 0]), (3, [0, 0])] {
        let mut random = Random(pixel_format.into());
        let mut config = small_config(2, 2);
        config.pixel_format = pixel_format;
        // 直流成分をでたらめにし、ブロックの境目も分かるように交流成分を加える。
        let packet = Frame::intra(&config, 0).write_tokens(&config, |context| {
            if context.index < 20 {
                Token {
                    kind: 20,
                    extra: random.below(32),
                }
            } else {
                Token { kind: 0, extra: 0 }
            }
        });
        let whole = decode(&config.file(std::slice::from_ref(&packet))).remove(0);
        // 全体の画像の、面と、左下から数えた位置の画素。
        let [chroma_width, chroma_height] = halves.map(|half| 32 >> half);
        let pixel = |plane: usize, x: usize, y: usize| {
            let (start, width, height) = match plane {
                0 => (0, 32, 32),
                _ => (
                    32 * 32 + (plane - 1) * chroma_width * chroma_height,
                    chroma_width,
                    chroma_height,
                ),
            };
            whole[start + (height - 1 - y) * width + x]
        };

        for [width, height, left, bottom] in [
            [32, 32, 0, 0],
            [1, 1, 0, 0],
            [1, 1, 31, 31],
            [1, 1, 30, 17],
            [2, 2, 5, 8],
            [2, 3, 5, 7],
            [3, 2, 4, 9],
            [21, 18, 11, 14],
            [20, 17, 3, 2],
            [31, 31, 1, 1],
            [31, 31, 0, 0],
        ] {
            config.picture = [width, height, left, bottom];
            let [width, height, left, bottom] = config.picture.map(|value| value as usize);
            let bytes = config.file(std::slice::from_ref(&packet));
            let mut reader = open(&bytes).unwrap();
            let frame = reader.read().unwrap().unwrap();
            let image = pixels(&frame.to_base_image().unwrap());
            assert_eq!(image.len(), width * height);
            let [luma, u, v] = [frame.y(), frame.u(), frame.v()];
            assert_eq!([luma.width(), luma.height()], [width, height]);
            let [columns, rows] = [(left, width, halves[0]), (bottom, height, halves[1])]
                .map(|(start, size, half)| ((start + size - 1) >> half) - (start >> half) + 1);
            assert_eq!([u.width(), u.height()], [columns, rows]);
            assert_eq!([v.width(), v.height()], [columns, rows]);
            let [luma, u, v] = [luma, u, v].map(|plane| plane.rows().collect::<Vec<_>>());
            for (y, row) in luma.iter().enumerate() {
                for (x, &value) in row.iter().enumerate() {
                    let [whole_x, whole_y] = [left + x, bottom + height - 1 - y];
                    assert_eq!(value, pixel(0, whole_x, whole_y));
                    let [chroma_x, chroma_y] = [whole_x >> halves[0], whole_y >> halves[1]];
                    let (at_x, at_y) = frame.chroma_position(x, y);
                    // 位置を直接確かめる。隣と同じ値の画素があっても、間違いに気付ける。
                    assert_eq!(at_x, chroma_x - (left >> halves[0]));
                    assert_eq!(at_y, ((bottom + height - 1) >> halves[1]) - chroma_y);
                    assert_eq!(u[at_y][at_x], pixel(1, chroma_x, chroma_y));
                    assert_eq!(v[at_y][at_x], pixel(2, chroma_x, chroma_y));
                    assert_rgb(image[y * width + x], [value, u[at_y][at_x], v[at_y][at_x]]);
                }
            }
        }
    }
}

#[test]
fn 範囲の外の画素の対応も異常終了せずに求める() {
    let mut config = small_config(1, 1);
    config.picture = [15, 15, 1, 0];
    let bytes = config.file(&[key(&config, 1)]);
    let mut reader = open(&bytes).unwrap();
    let frame = reader.read().unwrap().unwrap();
    let half = usize::MAX / 2;
    assert_eq!(
        frame.chroma_position(usize::MAX, usize::MAX),
        (half + 1, half + 1)
    );
}

/// 識別ヘッダーの`change`した結果。
fn open_changed(change: impl FnOnce(&mut Config)) -> Result<(), TheoraError> {
    let mut config = small_config(2, 1);
    change(&mut config);
    open(&config.file(&[])).map(|_| ())
}

#[test]
fn 識別ヘッダーの不正な値を拒否する() {
    // 3つ目の番号は、復号の方法に影響しない。
    for version in [[3, 2, 0], [3, 2, 255]] {
        open_changed(|config| config.version = version).unwrap();
    }
    for version in [[3, 1, 1], [3, 3, 1], [2, 2, 1], [4, 2, 1], [0, 0, 0]] {
        let result = open_changed(|config| config.version = version);
        assert_eq!(unsupported(result), "Theoraの版が3.2ではありません");
    }
    let result = open_changed(|config| config.pixel_format = 1);
    assert_eq!(invalid(result), "画素の形式が不正です");
    for reserved in [1, 2, 4] {
        assert_eq!(
            invalid(open_changed(|config| config.reserved = reserved)),
            "識別ヘッダーの予約された値が0ではありません"
        );
    }
    for picture in [[1, 1, 31, 15], [32, 16, 0, 0], [17, 1, 15, 0]] {
        open_changed(|config| config.picture = picture).unwrap();
    }
    for picture in [
        [0, 16, 0, 0],
        [32, 0, 0, 0],
        [33, 16, 0, 0],
        [32, 17, 0, 0],
        [32, 16, 1, 0],
        [32, 16, 0, 1],
        [1, 1, 32, 0],
        [1, 1, 0, 16],
        [0xFF_FFFF, 0xFF_FFFF, 255, 255],
    ] {
        assert_eq!(
            invalid(open_changed(|config| config.picture = picture)),
            "表示する範囲が、符号化した画像の中にありません"
        );
    }
    for size in [[0, 1], [1, 0]] {
        assert_eq!(
            invalid(open_changed(|config| config.macro_blocks = size)),
            "表示する範囲が、符号化した画像の中にありません"
        );
    }
    for frame_rate in [[0, 1], [1, 0], [0, 0]] {
        assert_eq!(
            invalid(open_changed(|config| config.frame_rate = frame_rate)),
            "1秒当たりのフレームの数が不正です"
        );
    }
}

#[test]
fn 画像の大きさの上限() {
    for size in [[1024, 1], [1, 1024]] {
        let config = small_config(size[0], size[1]);
        assert_eq!(levels(&config.file(&[key(&config, 9)])), [9]);
    }
    for size in [[1025, 1], [1, 1025], [0xFFFF, 0xFFFF]] {
        assert_eq!(
            unsupported(open_changed(|config| {
                config.macro_blocks = size;
                config.picture = [16, 16, 0, 0];
            })),
            "画像の幅か高さが16384を超えます"
        );
    }
}

/// 3つのヘッダーを、1ページに1つずつ入れて開く。
fn open_headers(headers: &[&[u8]]) -> Result<(), TheoraError> {
    let pages: Vec<Page> = (0..)
        .zip(headers)
        .map(|(sequence, header)| page(if sequence == 0 { FIRST } else { 0 }, 0, sequence, header))
        .collect();
    open(&Page::join(&pages)).map(|_| ())
}

#[test]
fn ヘッダーの不足と順序の誤りを拒否する() {
    const ORDER: &str = "3つのヘッダーが順に並んでいません";
    const MISSING: &str = "3つのヘッダーがそろっていません";
    let config = small_config(1, 1);
    let [identification, comment, setup] = config.headers();
    let [identification, comment, setup] = [&identification[..], &comment, &setup];
    let frame = &key(&config, 1)[..];
    open_headers(&[identification, comment, setup]).unwrap();
    for (headers, reason) in [
        (&[identification][..], MISSING),
        (&[identification, comment], MISSING),
        (&[identification, setup, comment], ORDER),
        (&[identification, comment, comment], ORDER),
        (&[identification, comment, frame], ORDER),
        (&[identification, frame], ORDER),
        (&[identification, identification], ORDER),
        (&[identification, b"\x81theorb", setup], ORDER),
        (&[identification, b"", setup], ORDER),
    ] {
        assert_eq!(invalid(open_headers(headers)), reason);
    }

    // 続きのストリームのヘッダーが足りないときも、エラーにする。
    let first = config.pages(1, 1, &[key(&config, 1)]);
    let incomplete = [
        Page::new(FIRST, 0, 2, 0, &[identification]),
        Page::new(0, 0, 2, 1, &[comment]),
    ];
    let last = config.pages(3, 1, &[]);
    for pages in [
        [&first[..], &incomplete, &last].concat(),
        [&first[..], &incomplete].concat(),
        [&first[..], &incomplete[..1]].concat(),
    ] {
        assert_eq!(invalid(open(&Page::join(&pages))), MISSING);
    }

    for len in 7..identification.len() {
        assert_eq!(
            invalid(open_headers(&[&identification[..len], comment, setup])),
            "識別ヘッダーが途中で終わっています"
        );
    }
    for len in 7..setup.len() {
        assert_eq!(
            invalid(open_headers(&[identification, comment, &setup[..len]])),
            "設定ヘッダーが途中で終わっています",
            "{len}"
        );
    }
}

#[test]
fn 設定ヘッダーの不正な値を拒否する() {
    // 行列の数の上限。
    for (count, is_valid) in [(384, true), (385, false), (512, false)] {
        let result = open_changed(|config| config.matrices = vec![[8; 64]; count]);
        if is_valid {
            result.unwrap();
        } else {
            assert_eq!(invalid(result), "量子化の行列が多すぎます");
        }
    }
    // 3つの行列の番号を2ビットで書くため、3は範囲外になる。
    for (first, last, is_valid) in [(2, 2, true), (3, 0, false), (0, 3, false)] {
        let result = open_changed(|config| {
            config.matrices = vec![[8; 64]; 3];
            config.ranges[4] = Ranges::New(first, vec![(60, 0), (3, last)]);
        });
        if is_valid {
            result.unwrap();
        } else {
            assert_eq!(invalid(result), "量子化の行列の番号が不正です");
        }
    }
    // 残りが3のときは2ビットで書くため、4までを表せる。
    for (size, is_valid) in [(3, true), (4, false)] {
        let result = open_changed(|config| {
            config.ranges[5] = Ranges::New(0, vec![(60, 0), (size, 0)]);
        });
        if is_valid {
            result.unwrap();
        } else {
            assert_eq!(invalid(result), "量子化の番号の範囲が63を超えます");
        }
    }
}

/// 1つの葉だけが深くなる木。`depth`は最も長い符号の長さ。
fn deep_tree(depth: usize) -> Tree {
    (0..depth).fold(Tree::Leaf(0), |tree, _| {
        Tree::Branch(Box::new([Tree::Leaf(9), tree]))
    })
}

#[test]
fn ハフマン符号の表の大きさの上限() {
    let result = |tree: Tree| open_changed(|config| config.trees[79] = tree);
    let balanced = |count| Tree::balanced(&vec![1; count]);
    result(balanced(1)).unwrap();
    result(balanced(32)).unwrap();
    // 葉が32個の木で、最も長い符号。
    result(deep_tree(31)).unwrap();
    for tree in [balanced(33), deep_tree(32), deep_tree(500)] {
        assert_eq!(invalid(result(tree)), "ハフマン符号の表が大きすぎます");
    }
}

#[test]
fn 葉が1つだけの木では符号を読まない() {
    let mut config = small_config(1, 1);
    // すべてのブロックが、記号の符号なしで終わる。
    config.trees = vec![Tree::Leaf(0); 80];
    let packet = Frame::intra(&config, 0).write(&config, |_| [0; 64]);
    // 先頭の12ビットと、直流成分と交流成分の表の番号の16ビットだけになる。
    assert_eq!(packet.len(), 4);
    assert_eq!(levels(&config.file(&[packet])), [128]);
}

#[test]
fn 符号を読まずに係数が続く木でも復号する() {
    // すべての係数が、記号の符号なしで1になる。
    let mut config = small_config(1, 1);
    config.trees = vec![Tree::Leaf(9); 80];
    let packet = Frame::intra(&config, 0).write(&config, |_| [1; 64]);
    assert_eq!(packet.len(), 4);
    let actual = decode(&config.file(&[packet]));

    let config = small_config(1, 1);
    let packet = Frame::intra(&config, 0).write(&config, |_| [1; 64]);
    assert_eq!(actual, decode(&config.file(&[packet])));
}

#[test]
fn 追加のビットの最大値まで読む() {
    let config = small_config(3, 3);
    let last = |_| {
        let mut coefficients = [0; 64];
        coefficients[63] = 30;
        coefficients
    };
    let expected = decode(&config.file(&[Frame::intra(&config, 0).write(&config, last)]));
    // 63個の0を、1つの記号で表す。
    let packet = Frame::intra(&config, 0).write_tokens(&config, |context| match context.index {
        0 => Token { kind: 8, extra: 62 },
        _ => Token::value(30),
    });
    assert_eq!(decode(&config.file(&[packet])), expected);

    // ブロックは54個。終わりの印の最大の長さを、1つずつ書いた印と比べる。
    for (kind, extra, count) in [(3, 3, 7), (4, 7, 15), (5, 15, 31), (6, 40, 40), (6, 0, 54)] {
        let packet = |end: Token| {
            Frame::intra(&config, 0).write_tokens(&config, |context| {
                if context.index == 0 && context.number < count {
                    end
                } else if context.index == 0 {
                    Token::value(5)
                } else {
                    Token { kind: 0, extra: 0 }
                }
            })
        };
        assert_eq!(
            decode(&config.file(&[packet(Token { kind, extra })])),
            decode(&config.file(&[packet(Token { kind: 0, extra: 0 })])),
            "{kind}"
        );
    }
}

#[test]
fn 直流成分は16ビットに切り詰める() {
    let config = small_config(32, 1);
    let packet = Frame::intra(&config, 0).write(&config, |[_, _, row]| {
        let mut coefficients = [0; 64];
        coefficients[0] = if row == 0 { 580 } else { 0 };
        coefficients
    });
    let frame = decode(&config.file(&[packet])).remove(0);
    // 一番下の行のブロックでは、左から580ずつ増える。57個目の33060は、-32476になる。
    let expected = [[255; 56 * 8].as_slice(), &[0; 8 * 8]].concat();
    assert_eq!(frame[512 * 15..512 * 16], expected);
}

#[test]
fn 壊れたデータで異常終了しない() {
    let mut random = Random(11);
    let files: Vec<&[u8]> = ENCODED.iter().chain(&RANDOM).map(|file| file.1).collect();
    let mut opened = 0;
    for round in 0..600 {
        let mut pages = Page::parse_all(files[round % files.len()]);
        // CRCは作り直すため、変えた値が復号の処理に届く。
        for _ in 0..random.between(1, 4) {
            let count = pages.len() as u32;
            // ヘッダーを3回に1回選ぶ。
            let end = if random.chance(33) { 3 } else { count };
            let page = &mut pages[random.below(end) as usize];
            match random.below(12) {
                0 => page.granule = i64::from(random.next() as i32) << random.below(33),
                1 => page.sequence = random.below(count + 1).wrapping_sub(1),
                2 => page.flags = random.below(8) as u8,
                3 => page.serial = random.below(3),
                _ => {
                    if !page.body.is_empty() {
                        let at = random.below(page.body.len() as u32) as usize;
                        page.body[at] = random.next() as u8;
                    }
                }
            }
        }
        let bytes = Page::join(&pages);
        let Ok(mut reader) = open(&bytes) else {
            continue;
        };
        // 大きさを書き換えたものは、時間がかかるため除く。
        if reader.info().width > 256 || reader.info().height > 256 {
            continue;
        }
        opened += 1;
        let total = reader.total_frames();
        let count = total.min(50) as usize;
        let frames: Vec<_> = (0..count)
            .map(|_| frame_bytes(&reader.read().unwrap().unwrap()))
            .collect();
        for _ in 0..3 {
            let position = random.below(count as u32 + 1) as usize;
            reader.seek(position as u64).unwrap();
            if let Some(expected) = frames.get(position) {
                let frame = reader.read().unwrap().unwrap();
                assert!(frame_bytes(&frame) == *expected, "{round}");
            }
        }
        if total > 0 {
            reader.seek(total - 1).unwrap();
            assert!(reader.read().unwrap().is_some());
        }
    }
    assert!(opened > 300, "{opened}");
}

/// 読み取りの失敗と内容の変化を起こせる読み込み元。
#[derive(Clone)]
struct Source<'a> {
    data: Rc<Cell<&'a [u8]>>,
    position: u64,
    /// 失敗するまでの読み取りの回数。
    until_failure: Rc<Cell<Option<usize>>>,
    fails_seek: Rc<Cell<bool>>,
    /// 1回に読む量の上限。
    chunk: usize,
    /// 読んだバイト数。
    count: Rc<Cell<usize>>,
}

impl<'a> Source<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data: Rc::new(Cell::new(data)),
            position: 0,
            until_failure: Rc::default(),
            fails_seek: Rc::default(),
            chunk: usize::MAX,
            count: Rc::default(),
        }
    }
}

impl Read for Source<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = self.until_failure.get();
        self.until_failure
            .set(rest.and_then(|rest| rest.checked_sub(1)));
        if rest == Some(0) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let start = self.data.get().len().min(self.position as usize);
        let len = buffer.len().min(self.chunk);
        let len = (&self.data.get()[start..]).read(&mut buffer[..len])?;
        self.position += len as u64;
        self.count.set(self.count.get() + len);
        Ok(len)
    }
}

impl Seek for Source<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        if self.fails_seek.take() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let SeekFrom::Start(position) = position else {
            panic!("先頭からの位置だけを使います");
        };
        self.position = position;
        Ok(position)
    }
}

fn is_denied<T>(result: Result<T, TheoraError>) -> bool {
    matches!(
        result.err(),
        Some(TheoraError::Read { source }) if source.kind() == io::ErrorKind::PermissionDenied
    )
}

#[test]
fn 読み取りの失敗を返し続きから読み直せる() {
    let expected = decode(YUV420);
    let mut source = Source::new(YUV420);
    source.chunk = 100;
    // 少しずつしか読めなくても、結果は変わらない。
    let mut reader = TheoraReader::new(source.clone()).unwrap();
    assert!(read_all(&mut reader) == expected);

    for count in [0, 1, 20] {
        source.until_failure.set(Some(count));
        assert!(is_denied(TheoraReader::new(source.clone())));
    }
    source.until_failure.set(None);
    source.fails_seek.set(true);
    assert!(is_denied(TheoraReader::new(source.clone())));

    let mut failures = 0;
    for start in [0, 4] {
        for count in 0..60 {
            let mut reader = TheoraReader::new(source.clone()).unwrap();
            reader.seek(start as u64).unwrap();
            source.until_failure.set(Some(count));
            for frame in start..expected.len() {
                let result = reader.read().map(|image| frame_bytes(&image.unwrap()));
                if is_denied(result.clone()) {
                    failures += 1;
                    // 位置は変わらず、同じフレームを読み直せる。
                    assert_eq!(reader.position(), frame as u64);
                    assert!(read_all(&mut reader) == expected[frame..]);
                    break;
                }
                assert!(result.unwrap() == expected[frame]);
            }
            source.until_failure.set(None);
        }
    }
    assert!(failures > 40, "{failures}");

    let mut reader = TheoraReader::new(source.clone()).unwrap();
    reader.seek(5).unwrap();
    source.fails_seek.set(true);
    assert!(is_denied(reader.read()));
    assert_eq!(reader.position(), 5);
    assert!(read_all(&mut reader) == expected[5..]);
}

#[test]
fn 読んでいる間に内容が変わったらエラーを返す() {
    const CHANGED: &str = "読んでいる間に内容が変わりました";
    let config = small_config(1, 1);
    let packets: Vec<_> = [10, 20, 30].map(|level| key(&config, level)).into();
    let bytes = config.file(&packets);
    let source = Source::new(&bytes);
    let mut reader = TheoraReader::new(source.clone()).unwrap();
    source.data.set(&bytes[..bytes.len() - 1]);
    // 2つ目までは、最後の1つの前のページにある。
    assert_eq!(
        reader.read().unwrap().unwrap().y().rows().next().unwrap(),
        [10; 16]
    );
    reader.seek(2).unwrap();
    assert_eq!(invalid(reader.read()), CHANGED);
    assert_eq!(reader.position(), 2);
    source.data.set(&bytes);
    assert_eq!(
        reader.read().unwrap().unwrap().y().rows().next().unwrap(),
        [30; 16]
    );
    source.data.set(&[]);
    reader.seek(0).unwrap();
    assert_eq!(invalid(reader.read()), CHANGED);

    // 別の動画に変わっても異常終了しない。
    let other = small_config(3, 2);
    let other = other.file(&[
        key(&other, 1),
        delta(&other, 1),
        key(&other, 5),
        key(&other, 6),
    ]);
    let source = Source::new(&bytes);
    let mut reader = TheoraReader::new(source.clone()).unwrap();
    source.data.set(&other);
    for frame in [2, 1, 0] {
        reader.seek(frame).unwrap();
        let _ = reader.read();
    }
}

#[test]
fn 必要な部分だけを読む() {
    let config = small_config(1, 1);
    let long = |level| {
        let mut packet = key(&config, level);
        packet.resize(20_000, 0);
        packet
    };
    let packets: Vec<_> = (0..40).map(|frame| long(frame + 1)).collect();
    let bytes = config.file(&packets);
    // 1度に読む量に、1ページの分を加えたもの。
    let margin = 200_000;
    assert!(bytes.len() > margin * 3);
    let source = Source::new(&bytes);
    let mut reader = TheoraReader::new(source.clone()).unwrap();
    source.count.set(0);
    // 続けて読むときは、位置を設定し直しても読み直さない。
    for frame in 0..40 {
        reader.seek(frame).unwrap();
        reader.read().unwrap();
    }
    assert!(source.count.get() <= bytes.len(), "{}", source.count.get());
    // 離れた位置へは、間を読まずに移る。
    for frame in [39, 20, 0, 30] {
        source.count.set(0);
        reader.seek(frame).unwrap();
        let level = frame as u8 + 1;
        assert_eq!(
            reader.read().unwrap().unwrap().y().rows().next().unwrap(),
            [level; 16]
        );
        assert!(source.count.get() <= margin, "{}", source.count.get());
    }
    // キーフレームの間では、少し先へ進むときも読み直さない。
    let packets: Vec<_> = std::iter::once(long(1))
        .chain((0..39).map(|_| {
            let mut packet = delta(&config, 1);
            packet.resize(20_000, 0);
            packet
        }))
        .collect();
    let bytes = config.file(&packets);
    let source = Source::new(&bytes);
    let mut reader = TheoraReader::new(source.clone()).unwrap();
    source.count.set(0);
    for frame in (0..40).step_by(3) {
        reader.seek(frame).unwrap();
        let level = frame as u8 + 1;
        assert_eq!(
            reader.read().unwrap().unwrap().y().rows().next().unwrap(),
            [level; 16]
        );
    }
    assert!(source.count.get() <= bytes.len(), "{}", source.count.get());
    // 今の画像を読み直すときは、何も読まない。
    source.count.set(0);
    for _ in 0..3 {
        reader.seek(39).unwrap();
        assert_eq!(
            reader.read().unwrap().unwrap().y().rows().next().unwrap(),
            [40; 16]
        );
    }
    assert_eq!(source.count.get(), 0);
}

#[test]
fn エラーの内容を表示する() {
    let error = open(b"").err().unwrap();
    assert_eq!(error.to_string(), "Ogg Theoraのファイルではありません");
    assert!(error.source().is_none());
    let error = open_changed(|config| config.pixel_format = 1).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Ogg Theoraのファイルが壊れています: 画素の形式が不正です"
    );
    let source = Source::new(YUV420);
    source.until_failure.set(Some(0));
    let error = TheoraReader::new(source).err().unwrap();
    assert_eq!(
        error.to_string(),
        "Ogg Theoraのファイルの読み取りに失敗しました"
    );
    assert!(error.source().is_some());
    let mut reader = open(YUV420).unwrap();
    assert_eq!(
        reader.seek(11).unwrap_err().to_string(),
        "フレームの番号11が、フレームの数10を超えています"
    );
    // 画素は表示しない。
    let plane = reader.read().unwrap().unwrap().u();
    assert_eq!(
        format!("{plane:?}"),
        "YuvPlane { width: 32, height: 24, .. }"
    );
}

#[test]
fn 別のスレッドに渡せる() {
    fn assert_send<T: Send>() {}
    assert_send::<TheoraReader<std::fs::File>>();
    assert_send::<TheoraFrame<'static>>();
}
