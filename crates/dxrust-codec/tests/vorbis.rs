//! Ogg Vorbisの読み取りの試験。
//!
//! 期待値は、公式のライブラリの復号結果(`data/vorbis/README.md`)と、仕様から決める。

mod common;

use std::{
    cell::Cell,
    io::{self, Cursor, Read, Seek, SeekFrom},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use common::{
    ogg::{
        BitWriter,
        Book,
        CONTINUED,
        Config,
        FIRST,
        Floor,
        LAST,
        LineClass,
        Lookup,
        Page,
        Random,
        crc32,
        packed_float,
        shift,
        small_config,
        small_packets,
    },
    random_vorbis::random_stream,
};
use dxrust_codec::vorbis::{OggComment, VorbisReader, VorbisStream, read_comments, read_sound};
use dxrust_core::{
    LoopArea,
    SampleDecoder,
    SampleFormat,
    SampleSource,
    SoundDataError,
    SoundFormat,
};

macro_rules! files {
    ($($name:literal),* $(,)?) => {
        [$((
            $name,
            include_bytes!(concat!("data/vorbis/", $name, ".ogg")).as_slice(),
            include_bytes!(concat!("data/vorbis/", $name, ".f32")).as_slice(),
        )),*]
    };
}

const ENCODED: [(&str, &[u8], &[u8]); 4] = files!["mono", "stereo", "stereo_low", "surround"];
const RANDOM: [(&str, &[u8], &[u8]); 9] = files![
    "random_604",
    "random_1386",
    "random_1006",
    "random_1156",
    "random_544",
    "random_847",
    "random_1151",
    "random_1731",
    "random_1216",
];
const MONO: &[u8] = ENCODED[0].1;
const STEREO: &[u8] = ENCODED[1].1;

/// WAVの順に並べたときの、Vorbisの仕様でのチャンネルの番号と、スピーカーの位置。
///
/// Vorbisの順は仕様の4.3.9節、WAVの順は`WAVEFORMATEXTENSIBLE`の`dwChannelMask`のビットの順による。
const CHANNELS: [(&[usize], u32); 8] = [
    (&[0], 0),
    (&[0, 1], 0),
    // 左、右、中央
    (&[0, 2, 1], 0b111),
    // 前左、前右、後左、後右
    (&[0, 1, 2, 3], 0b11_0011),
    // 前左、前右、中央、後左、後右
    (&[0, 2, 1, 3, 4], 0b11_0111),
    // 前左、前右、中央、低音、後左、後右
    (&[0, 2, 1, 5, 3, 4], 0b11_1111),
    // 前左、前右、中央、低音、後中央、横左、横右
    (&[0, 2, 1, 6, 5, 3, 4], 0b111_0000_1111),
    // 前左、前右、中央、低音、後左、後右、横左、横右
    (&[0, 2, 1, 7, 5, 6, 3, 4], 0b110_0011_1111),
];

/// 基準の標本を、WAVの順に並べ直して返す。
fn reference(bytes: &[u8], channels: usize) -> Vec<f32> {
    let samples: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect();
    samples
        .chunks_exact(channels)
        .flat_map(|block| {
            CHANNELS[channels - 1]
                .0
                .iter()
                .map(|&channel| block[channel])
        })
        .collect()
}

/// 基準の標本との違いが、16ビットで表す最小の差の4分の1を超えないことを確かめる。
///
/// 仕様は計算の精度を決めていない。`f32`の丸め誤差は、16ビットの最小の差(2の-15乗)より十分に小さくなければ
/// ならない。1より大きな標本では、誤差も値に比例する。
#[track_caller]
fn assert_near(actual: &[f32], expected: &[f32]) {
    assert_eq!(actual.len(), expected.len());
    let peak = expected
        .iter()
        .fold(1.0, |peak: f32, value| peak.max(value.abs()));
    let limit = peak * 2_f32.powi(-17);
    for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        assert!(
            (actual - expected).abs() <= limit,
            "{index}: {actual} {expected}"
        );
    }
}

/// 全体を1度に復号する。
#[track_caller]
fn decode(bytes: &[u8]) -> Vec<f32> {
    let mut reader = open(bytes).unwrap();
    let samples = read_all(&mut reader);
    assert_eq!(reader.position(), reader.total_samples());
    samples
}

fn open(bytes: &[u8]) -> Result<VorbisReader<Cursor<&[u8]>>, SoundDataError> {
    VorbisReader::new(Cursor::new(bytes))
}

/// 今の位置から終わりまで読む。
#[track_caller]
fn read_all<R: Read + Seek>(reader: &mut VorbisReader<R>) -> Vec<f32> {
    let rest = (reader.total_samples() - reader.position()) as usize;
    let channels = usize::from(reader.format().channels);
    // 1組多く用意し、書き込まれないことも確かめる。
    let mut samples = vec![9.0; (rest + 1) * channels];
    assert_eq!(reader.read(&mut samples), Ok(rest));
    assert_eq!(samples[rest * channels..], vec![9.0; channels]);
    samples.truncate(rest * channels);
    samples
}

fn invalid(result: Result<impl Sized, SoundDataError>) -> &'static str {
    match result.err() {
        Some(SoundDataError::InvalidOgg { reason }) => reason,
        other => panic!("InvalidOggではありません: {other:?}"),
    }
}

#[test]
fn 公式の復号結果と一致する() {
    for (name, bytes, expected) in ENCODED.into_iter().chain(RANDOM) {
        println!("{name}");
        let mut reader = open(bytes).unwrap();
        let format = reader.format();
        let channels = usize::from(format.channels);
        assert_eq!(format.channel_mask, CHANNELS[channels - 1].1);
        assert_eq!(format.sample, SampleFormat::F32);
        assert_near(&read_all(&mut reader), &reference(expected, channels));
    }
}

#[test]
fn 形式と長さを調べる() {
    let expected = [
        (44100, 1, 10000),
        (44100, 2, 9000),
        (44100, 2, 5000),
        (48000, 6, 3500),
    ];
    for ((_, bytes, _), (rate, channels, total)) in ENCODED.into_iter().zip(expected) {
        let mut reader = open(bytes).unwrap();
        let format = reader.format();
        assert_eq!((format.samples_per_sec, format.channels), (rate, channels));
        assert_eq!(reader.total_samples(), total);
        assert_eq!(reader.position(), 0);
        // 1組に満たない余りには書き込まない。
        let mut samples = vec![9.0; usize::from(channels) * 3 - 1];
        assert_eq!(
            reader.read(&mut samples[..usize::from(channels) - 1]),
            Ok(0)
        );
        assert_eq!(reader.read(&mut samples), Ok(2));
        assert_eq!(reader.position(), 2);
        assert!(
            samples[2 * usize::from(channels)..]
                .iter()
                .all(|&sample| sample == 9.0)
        );
    }
}

#[test]
fn 乱数で作ったデータは生成の処理と一致する() {
    for (name, bytes, _) in RANDOM {
        let seed = name.strip_prefix("random_").unwrap().parse().unwrap();
        let (config, packets) = random_stream(seed);
        assert!(Page::join(&config.pages(1, &packets)) == bytes, "{name}");
    }
}

#[test]
fn 任意の位置から読む() {
    let pages = Page::parse_all(STEREO);
    let mut second = Page::parse_all(ENCODED[2].1);
    for page in &mut second {
        page.serial = 100;
    }
    let chained = Page::join(&[pages, second].concat());
    for bytes in [STEREO, RANDOM[0].1, RANDOM[4].1, &chained] {
        let expected = decode(bytes);
        let mut reader = open(bytes).unwrap();
        let channels = usize::from(reader.format().channels);
        let total = reader.total_samples() as usize;
        let mut random = Random(5);
        let positions = [0, 1, total - 1, total, 0, total / 2, 8999, 9000, 9001]
            .into_iter()
            .chain((0..60).map(|_| random.below(total as u32) as usize));
        for position in positions.filter(|&position| position <= total) {
            reader.seek(position as u64).unwrap();
            assert_eq!(reader.position(), position as u64);
            let mut samples = vec![9.0; 150 * channels];
            let count = reader.read(&mut samples).unwrap();
            assert_eq!(count, (total - position).min(150));
            // 前のブロックから復号し直すため、続けて読んだときと完全に一致する。
            let start = position * channels;
            assert_eq!(
                samples[..count * channels],
                expected[start..start + count * channels]
            );
        }
        assert_eq!(
            reader.seek(total as u64 + 1),
            Err(SoundDataError::PositionOutOfRange {
                position: total as u64 + 1,
                total: total as u64
            })
        );
    }
}

#[test]
fn 少しずつ読んでも同じになる() {
    let expected = decode(STEREO);
    let mut reader = open(STEREO).unwrap();
    let mut actual = Vec::new();
    for count in (1..).step_by(7) {
        let mut samples = vec![0.0; count * 2];
        // 同じ位置への移動は、続きを読むのを妨げない。
        reader.seek(reader.position()).unwrap();
        let read = reader.read(&mut samples).unwrap();
        actual.extend_from_slice(&samples[..read * 2]);
        if read < count {
            break;
        }
    }
    assert_eq!(actual, expected);
}

#[test]
fn ブロックの長さの組み合わせ() {
    let config = small_config();
    let modes = [0, 0, 1, 1, 0, 1, 0, 0];
    let bytes = Page::join(&config.pages(1, &small_packets(&modes)));
    // 前後のブロックの大きさの和の4分の1ずつ。
    let expected = 32 + 80 + 128 + 80 + 80 + 80 + 32;
    let samples = decode(&bytes);
    assert_eq!(samples.len(), expected);
    assert!(samples.iter().all(|&sample| sample != 0.0));
}

#[test]
fn つないだファイルを続けて読む() {
    let first = Page::parse_all(STEREO);
    let second = Page::parse_all(ENCODED[2].1);
    let expected = [decode(STEREO), decode(ENCODED[2].1)].concat();
    // 番号が同じでも、始まりのページで区別できる。
    for serial in [first[0].serial, 77] {
        let mut second = second.clone();
        for page in &mut second {
            page.serial = serial;
        }
        let bytes = Page::join(&[first.clone(), second].concat());
        assert_eq!(decode(&bytes), expected);
    }
    // 3つ以上でも、それぞれの範囲に正しく移れる。
    let parts = [1, 2, 3].map(|count| {
        let mut modes = vec![1; count + 1];
        modes[count] = 0;
        small_config().pages(count as u32, &small_packets(&modes))
    });
    let expected = parts
        .each_ref()
        .map(|part| decode(&Page::join(part)))
        .concat();
    let bytes = Page::join(&parts.concat());
    let mut reader = open(&bytes).unwrap();
    for position in 0..=expected.len() {
        reader.seek(position as u64).unwrap();
        assert_eq!(read_all(&mut reader), expected[position..]);
    }
}

#[test]
fn つないだファイルでは最初のコメントを使う() {
    let part = |serial, comments: [&str; 2]| {
        let mut config = small_config();
        config.comments = comments.map(|text| text.as_bytes().to_vec()).to_vec();
        config.pages(serial, &small_packets(&[1, 1]))
    };
    let first = part(1, ["TITLE=a", "LOOPSTART=1"]);
    let second = part(2, ["TITLE=b", "LOOPSTART=2"]);
    let bytes = Page::join(&[first, second].concat());
    let reader = open(&bytes).unwrap();
    assert_eq!(reader.comments()[0].comment, "a");
    let area = LoopArea {
        start: Some(1),
        end: None,
    };
    assert_eq!(reader.loop_area(), Some(area));
    assert_eq!(
        read_comments(Cursor::new(&bytes)).unwrap(),
        reader.comments()
    );
}

#[test]
fn つないだ部分ごとに両端を切る() {
    let first = small_config().pages(1, &small_packets(&[1; 6]));
    let mut second = small_config().pages(2, &small_packets(&[1; 6]));
    let full = decode(&Page::join(&second));
    shift(&mut second, -30);
    second.last_mut().unwrap().granule -= 7;
    let bytes = Page::join(&[first, second].concat());
    let expected = [&full, &full[30..full.len() - 7]].concat();
    assert_eq!(decode(&bytes), expected);
    let mut reader = open(&bytes).unwrap();
    for position in (0..=expected.len()).rev().step_by(13) {
        reader.seek(position as u64).unwrap();
        assert_eq!(read_all(&mut reader), expected[position..]);
    }
}

#[test]
fn つないだ部分が壊れていたらエラーになる() {
    let first = small_config().pages(1, &small_packets(&[1; 4]));
    let second = small_config().pages(2, &small_packets(&[1; 4]));
    for count in [1, 2] {
        // 2つ目のヘッダーが足りない。
        let mut second = second[..count].to_vec();
        if let Some(page) = second.get_mut(1) {
            page.body.truncate(usize::from(page.segments[0]));
            page.segments.truncate(1);
        }
        invalid(open(&Page::join(&[&first[..], &second].concat())));
    }
}

#[test]
fn 長さのない部分をつないでも読める() {
    let empty = small_config().pages(5, &small_packets(&[0]));
    let full = small_config().pages(6, &small_packets(&[0, 1, 0]));
    let expected = decode(&Page::join(&full));
    for order in [[&empty, &full, &empty], [&full, &empty, &empty]] {
        let bytes = Page::join(&order.map(Clone::clone).concat());
        assert_eq!(decode(&bytes), expected);
    }
    // 音声パケットが1つもないとき。
    let headers = small_config().pages(5, &[]);
    assert_eq!(decode(&Page::join(&headers)), []);
    assert_eq!(
        decode(&Page::join(&[&headers[..], &full].concat())),
        expected
    );
}

#[test]
fn 形式の異なるファイルをつなぐとエラーになる() {
    let bytes = [STEREO, MONO].concat();
    assert!(matches!(
        open(&bytes),
        Err(SoundDataError::UnsupportedOgg { .. })
    ));
    let mut config = small_config();
    let first = config.pages(1, &small_packets(&[0, 0]));
    config.rate += 1;
    let second = config.pages(2, &small_packets(&[0, 0]));
    let bytes = Page::join(&[first, second].concat());
    assert!(matches!(
        open(&bytes),
        Err(SoundDataError::UnsupportedOgg { .. })
    ));
}

#[test]
fn 同時に流れる別のストリームを読み飛ばす() {
    let vorbis = Page::parse_all(MONO);
    let other = |flags, sequence| Page::new(flags, 7, 999, sequence, &[b"\x80theora..."]);
    let mut pages = vec![other(FIRST, 0), vorbis[0].clone(), other(FIRST, 0)];
    for (page, sequence) in vorbis[1..].iter().zip(1..) {
        pages.push(other(0, sequence));
        pages.push(page.clone());
    }
    pages.push(other(LAST, 1000));
    // 2つ目のVorbisは使わない。
    let mut second = Page::parse_all(STEREO);
    for page in &mut second {
        page.serial = 1000;
    }
    pages.insert(3, second.remove(0));
    pages.extend(second);
    assert_eq!(decode(&Page::join(&pages)), decode(MONO));
    // つないだ2つ目の部分でも、別のストリームを読み飛ばす。
    let bytes = [MONO, &Page::join(&pages)].concat();
    assert_eq!(decode(&bytes), decode(MONO).repeat(2));
}

#[test]
fn 位置の情報に合わせて両端を切る() {
    let pages = Page::parse_all(MONO);
    assert!(pages[2].granule == 0);
    let expected = decode(MONO);
    // 仕様の付録A: 最初のページの位置が、そこまでの標本の数より小さければ、始まりを捨てる。
    // 大きければ、途中から始まる音なので、何も捨てない。最後のページの位置より後の標本は捨てる。
    for (offset, range) in [(-100, 100..10000), (5000, 0..10000)] {
        let mut pages = pages.clone();
        shift(&mut pages, offset);
        let bytes = Page::join(&pages);
        assert_eq!(decode(&bytes), expected[range.clone()], "{offset}");
        let mut reader = open(&bytes).unwrap();
        reader.seek(3000).unwrap();
        assert_eq!(read_all(&mut reader), expected[range.start + 3000..]);
    }
    for cut in [1, 50] {
        let mut pages = pages.clone();
        pages.last_mut().unwrap().granule -= cut;
        assert_eq!(
            decode(&Page::join(&pages)),
            expected[..10000 - cut as usize]
        );
    }
    // 最後のページの位置が、復号できる長さより後にあっても、音は増えない。
    let full = Page::parse_all(MONO);
    let mut longer = full.clone();
    longer.last_mut().unwrap().granule += 1_000_000;
    let longer = decode(&Page::join(&longer));
    assert!(longer.len() >= 10000 && longer.len() < 10000 + 2048);
    assert_eq!(longer[..10000], expected);
}

#[test]
fn 音声が1ページだけのときは最後のページだけ終わりを切る() {
    let mut pages = small_config().pages(1, &small_packets(&[1, 1]));
    let full = decode(&Page::join(&pages));
    assert_eq!((pages.len(), full.len()), (3, 128));
    pages[2].granule = 118;
    assert_eq!(decode(&Page::join(&pages)), full[..118]);
    pages[2].flags = 0;
    assert_eq!(decode(&Page::join(&pages)), full[10..]);
    // 極端な値でも、音の長さの範囲に収まる。
    for granule in [i64::MIN, -5, 0, i64::MAX] {
        for flags in [0, LAST] {
            pages[2].granule = granule;
            pages[2].flags = flags;
            let expected = if granule > 0 { 128 } else { 0 };
            assert_eq!(decode(&Page::join(&pages)).len(), expected, "{granule}");
        }
    }
}

#[test]
fn 極端な位置が並んでいても読める() {
    let pages = small_config().pages(1, &small_packets(&[1; 6]));
    assert_eq!(pages.len(), 5);
    let extremes = [i64::MIN, 0, i64::MAX];
    for index in 0..27 {
        let mut pages = pages.clone();
        for (page, step) in pages[2..].iter_mut().zip([1, 3, 9]) {
            page.granule = extremes[index / step % 3];
        }
        assert!(decode(&Page::join(&pages)).len() <= 128 * 5, "{index}");
    }
}

#[test]
fn パケットの終わらない最後のページの位置も使う() {
    let mut pages = small_config().pages(1, &small_packets(&[1, 1, 1, 1]));
    let full = decode(&Page::join(&pages));
    assert_eq!((pages.len(), full.len()), (4, 384));
    pages[3].flags = 0;
    pages.push(Page::new(LAST, 380, 1, 4, &[]));
    assert_eq!(decode(&Page::join(&pages)), full[..380]);
    // 位置のないページは無視する。
    pages[4].granule = -1;
    assert_eq!(decode(&Page::join(&pages)), full);
}

/// 大きなパケットが、どれもページをまたぐストリーム。
#[test]
fn ページをまたぐパケットを読む() {
    let config = small_config();
    let packets: Vec<_> = small_packets(&[1, 0, 1, 1, 0, 1])
        .into_iter()
        .map(|(mode, mut packet)| {
            // 使わないデータで、255バイトの区画2つと少しにする。
            packet.resize(520, 0);
            (mode, packet)
        })
        .collect();
    let normal = config.pages(1, &packets);
    let expected = decode(&Page::join(&normal));
    assert_eq!(expected.len(), 80 + 80 + 128 + 80 + 80);

    let mut pages = normal[..2].to_vec();
    let body: Vec<u8> = packets
        .iter()
        .flat_map(|(_, packet)| packet.clone())
        .collect();
    let segments = [255, 255, 10].repeat(packets.len());
    // 区画の分け方と、パケットの始まりとの関係を変える。
    for size in [1, 2, 3, 4, 5] {
        pages.truncate(2);
        let mut rest = body.as_slice();
        let mut flags = 0;
        for segments in segments.chunks(size) {
            let (now, next) = rest.split_at(segments.iter().map(|&size| usize::from(size)).sum());
            rest = next;
            pages.push(Page {
                flags,
                granule: -1,
                serial: 1,
                sequence: pages.len() as u32,
                segments: segments.to_vec(),
                body: now.to_vec(),
            });
            flags = if segments.last() == Some(&255) {
                CONTINUED
            } else {
                0
            };
        }
        let bytes = Page::join(&pages);
        assert_eq!(decode(&bytes), expected, "{size}");
        let mut reader = open(&bytes).unwrap();
        for position in (0..=expected.len()).rev().step_by(3) {
            reader.seek(position as u64).unwrap();
            let mut samples = [0.0; 1];
            let count = reader.read(&mut samples).unwrap();
            assert_eq!(
                samples[..count],
                expected[position..expected.len().min(position + 1)]
            );
        }
    }
}

#[test]
fn ページをまたぐヘッダーを読む() {
    let packets = small_packets(&[1, 0, 1]);
    let expected = decode(&Page::join(&small_config().pages(1, &packets)));
    // 表紙の画像を入れたファイルでは、コメントが1ページに収まらない。
    for len in [70_000, 200_000] {
        let mut config = small_config();
        let picture = [b"METADATA_BLOCK_PICTURE=".to_vec(), vec![b'A'; len]].concat();
        config.comments = vec![picture, b"LOOPSTART=7".to_vec()];
        let pages = config.pages(1, &packets);
        assert_eq!(pages[1].segments, [255; 255]);
        let bytes = Page::join(&pages);
        let comments = read_comments(Cursor::new(&bytes)).unwrap();
        assert_eq!(comments[0].comment, "A".repeat(len));
        assert_eq!(comments[1].comment, "7");
        assert_eq!(open(&bytes).unwrap().comments(), comments);
        assert_eq!(decode(&bytes), expected);
    }
}

#[test]
fn 欠けたページの分だけ短くなる() {
    // 2つずつページに入る。
    let modes = [1, 1, 1, 1, 1, 1, 1, 1];
    let pages = small_config().pages(1, &small_packets(&modes));
    let full = decode(&Page::join(&pages));
    assert_eq!(full.len(), 128 * 7);

    let mut missing = pages.clone();
    missing.remove(3);
    let actual = decode(&Page::join(&missing));
    assert_eq!(actual.len(), 128 * 5);
    assert_eq!(actual[..128], full[..128]);
    // 抜けた所の直後は、離れたブロックと重なる。その次からは元と一致する。
    assert_eq!(actual[256..], full[512..]);

    // CRCの合わないページは、欠けているのと同じ。
    let mut bytes = Page::join(&pages);
    let at = Page::join(&pages[..3]).len();
    let last = at + pages[3].bytes().len() - 1;
    for damaged in [at, at + 4, at + 22, last] {
        bytes[damaged] ^= 0x10;
        assert_eq!(decode(&bytes), actual, "{damaged}");
        bytes[damaged] ^= 0x10;
    }
    // 区画の数が壊れて、ページがファイルの終わりを超えるように見えるとき。
    let count = std::mem::replace(&mut bytes[at + 26], 255);
    assert_eq!(decode(&bytes), actual);
    bytes[at + 26] = count;
    // 途中で終わるファイル。
    assert_eq!(decode(&bytes[..last]).len(), 128);

    // 終わりの切り落としは、欠けたページの前ではなく、直前のページの位置から求める。
    for flags in [LAST, 0] {
        let mut cut = pages.clone();
        let page = cut.last_mut().unwrap();
        page.granule -= 7;
        // 終わりの印がなくても、位置に従う。
        page.flags = flags;
        assert_eq!(decode(&Page::join(&cut)), full[..128 * 7 - 7]);
        cut.remove(3);
        assert_eq!(decode(&Page::join(&cut)), actual[..128 * 5 - 7]);
    }
}

#[test]
fn ページの番号が最大値の次に0へ戻っても読める() {
    let mut pages = small_config().pages(1, &small_packets(&[1; 6]));
    let expected = decode(&Page::join(&pages));
    // ページをまたぐパケットでも確かめるため、最後のページを2つに分ける。
    let last = pages.pop().unwrap();
    let packets = small_packets(&[1; 6]);
    let mut long = packets[5].1.clone();
    long.resize(300, 0);
    let first_len = usize::from(last.segments[0]);
    let mut split = Page::new(0, -1, 1, 0, &[&last.body[..first_len]]);
    split.segments.push(255);
    split.body.extend(&long[..255]);
    let rest = Page::new(LAST | CONTINUED, last.granule, 1, 0, &[&long[255..]]);
    pages.extend([split, rest]);
    let count = pages.len() as u32;
    // 番号が0になる所を、最後の2つのページの間に置く。
    for (page, index) in pages.iter_mut().zip(1..) {
        page.sequence = u32::wrapping_sub(index, count);
    }
    assert_eq!(pages[pages.len() - 2].sequence, u32::MAX);
    assert_eq!(decode(&Page::join(&pages)), expected);
}

#[test]
fn ページをまたぐパケットの一部が欠けたら捨てる() {
    let config = small_config();
    let packets = small_packets(&[1, 1, 1, 1]);
    let mut pages = config.pages(1, &packets[..2]);
    let mut long = packets[2].1.clone();
    long.resize(255 * 2 + 3, 0);
    let mut sequence = 3;
    let mut add = |pages: &mut Vec<Page>, flags, segments: &[u8], body: &[u8]| {
        pages.push(Page {
            flags,
            granule: -1,
            serial: 1,
            sequence,
            segments: segments.to_vec(),
            body: body.to_vec(),
        });
        sequence += 1;
    };
    add(&mut pages, 0, &[255], &long[..255]);
    add(&mut pages, CONTINUED, &[255], &long[255..510]);
    let last = [&long[510..], &packets[3].1].concat();
    add(&mut pages, CONTINUED, &[3, packets[3].1.len() as u8], &last);
    let full = decode(&Page::join(&pages));
    assert_eq!(full.len(), 128 * 3);
    // 途中に中身のないページがあっても、パケットは続く。
    let mut with_empty = pages.clone();
    for flags in [CONTINUED, 0] {
        with_empty.insert(4, Page::new(flags, -1, 1, 0, &[]));
    }
    for (page, sequence) in with_empty.iter_mut().zip(0..) {
        page.sequence = sequence;
    }
    assert_eq!(decode(&Page::join(&with_empty)), full);
    // 中身のないページの番号が飛んでいれば、続きではない。
    for page in &mut with_empty[4..] {
        page.sequence += 1;
    }
    let without_long = {
        let pages = config.pages(1, &[&packets[..2], &packets[3..]].concat());
        decode(&Page::join(&pages))
    };
    for missing in [3, 4] {
        let mut pages = pages.clone();
        pages.remove(missing);
        assert_eq!(decode(&Page::join(&pages)), without_long, "{missing}");
    }
    assert_eq!(decode(&Page::join(&with_empty)), without_long);
    // 続きのはずのページが、新しいパケットから始まるとき。
    let mut pages = pages.clone();
    pages[5].flags = 0;
    let actual = decode(&Page::join(&pages));
    // 残りの3バイトは0で、短いブロックのパケットとして扱われる。
    assert_eq!(actual.len(), 128 + 80 + 80);
}

#[test]
fn ページの間の余分なデータを読み飛ばす() {
    let pages = Page::parse_all(MONO);
    let garbage = b"OggOggSOggS\0\0OggS";
    let mut bytes = vec![0x55; 65535];
    for page in &pages {
        bytes.extend(page.bytes());
        bytes.extend(garbage);
    }
    let expected = decode(MONO);
    assert_eq!(decode(&bytes), expected);
    assert_eq!(read_comments(Cursor::new(&bytes)).unwrap().len(), 3);
    // 最初のページは、先頭の64キロバイトの中になければならない。
    bytes.insert(0, 0x55);
    assert_eq!(open(&bytes).err(), Some(SoundDataError::UnknownFileFormat));
    assert_eq!(
        read_comments(Cursor::new(&bytes)),
        Err(SoundDataError::UnknownFileFormat)
    );
}

#[test]
fn vorbisのないファイルを区別する() {
    let other = Page::new(FIRST | LAST, 0, 1, 0, &[b"OpusHead"]).bytes();
    let version = {
        let mut page = Page::parse_all(MONO)[0].bytes();
        // CRCは合っている。
        page[4] = 1;
        let crc = crc32(&[&page[..22], &[0; 4], &page[26..]].concat());
        page[22..26].copy_from_slice(&crc.to_le_bytes());
        page
    };
    for bytes in [
        &b""[..],
        b"OggS",
        b"RIFF\0\0\0\0WAVE",
        &[0; 100_000],
        &other,
        &version,
    ] {
        assert_eq!(open(bytes).err(), Some(SoundDataError::UnknownFileFormat));
        assert_eq!(
            read_sound(bytes).err(),
            Some(SoundDataError::UnknownFileFormat)
        );
        assert_eq!(
            read_comments(Cursor::new(bytes)),
            Err(SoundDataError::UnknownFileFormat)
        );
    }
}

#[test]
fn 音声パケットでないパケットを無視する() {
    let mut packets = small_packets(&[1, 0, 1, 1]);
    let expected = decode(&Page::join(&small_config().pages(1, &packets)));
    // 空のパケット、種類が音声でないもの、長いブロックの情報が途中で終わるもの。
    let pages = |extra: &[u8]| {
        let config = small_config();
        let mut pages = config.pages(1, &packets);
        pages[3] = Page::new(
            LAST,
            pages[3].granule,
            1,
            3,
            &[extra, &packets[2].1, extra, &packets[3].1, extra],
        );
        Page::join(&pages)
    };
    for extra in [&[][..], &[0x01], &[0xFF; 20]] {
        assert_eq!(decode(&pages(extra)), expected, "{extra:?}");
    }
    // 種類の番号が、ある数を超えるもの。
    let mut config = small_config();
    config.modes.push((false, 0));
    packets.clear();
    for (mode, len) in [(1, 0), (0, 80), (1, 80)] {
        packets.push((mode, config.packet(mode, |bits| bits.put(0, 8))));
        let before = decode(&Page::join(&config.pages(1, &packets))).len();
        let extra = [&packets[..], &[(0, vec![0b110])]].concat();
        let mut pages = config.pages(1, &extra);
        shift(&mut pages, i64::MAX / 2);
        assert_eq!(decode(&Page::join(&pages)).len(), before, "{len}");
    }
}

#[test]
fn パケットが途中で終わったら残りを0とする() {
    let config = small_config();
    let full = |mode| {
        config.packet(mode, |bits| {
            bits.flag(true);
            bits.put(200, 8);
            bits.put(200, 8);
            bits.put(0, 32);
        })
    };
    // 包絡線の途中で終わると、そのブロックは無音になる。
    let silent = vec![
        (
            1,
            config.packet(1, |bits| {
                bits.flag(true);
                bits.put(200, 8);
            })
        );
        3
    ];
    assert_eq!(decode(&Page::join(&config.pages(1, &silent))), [0.0; 256]);
    let unused = vec![(1, config.packet(1, |bits| bits.flag(false))); 3];
    assert_eq!(decode(&Page::join(&config.pages(1, &unused))), [0.0; 256]);
    // 2つ目のチャンネルの高さの途中で終わる。残りの4ビットを、スペクトルとして読んではならない。
    let mut stereo = small_config();
    stereo.channels = 2;
    stereo.mappings[0].channels = vec![0; 2];
    let packet = stereo.packet(0, |bits| {
        bits.flag(true);
        bits.put(200, 8);
        bits.put(200, 8);
        bits.flag(true);
    });
    assert_eq!(packet.len(), 3);
    let bytes = Page::join(&stereo.pages(1, &vec![(0, packet); 3]));
    assert_eq!(decode(&bytes), [0.0; 32 * 2 * 2]);
    // スペクトルの途中で終わると、読めた分だけが鳴る。
    let partial = vec![(1, full(1)); 3];
    let samples = decode(&Page::join(&config.pages(1, &partial)));
    assert!(samples.iter().any(|&sample| sample.abs() > 0.001));
}

/// すべての段で同じ値を持つ、`small_config`のブロックを3つ復号する。`write`は包絡線を書く。
fn decode_floor(floor: Floor, write: impl Fn(&mut BitWriter)) -> Vec<f32> {
    let mut config = small_config();
    // 番号そのものを値とする表と、1つの値だけの表。
    config.books.push(Book::scalar(&[8; 256]));
    let mut constant = config.books[1].clone();
    constant.lookup.as_mut().unwrap().delta = packed_float(1, 0);
    config.books.push(constant);
    config.floors = vec![floor];
    let packet = config.packet(1, |bits| {
        write(bits);
        for byte in Random(9).bytes(40) {
            bits.put(byte.into(), 8);
        }
    });
    let samples = decode(&Page::join(&config.pages(1, &vec![(1, packet); 3])));
    assert!(samples.iter().any(|&sample| sample != 0.0));
    samples
}

#[test]
fn 範囲を超える高さを最大の高さとする() {
    // 倍率が3のときの高さは0から85までだが、7ビットで書くため、127まで表せる。
    let ends = |left, right| {
        let floor = Floor::Line {
            partitions: Vec::new(),
            classes: Vec::new(),
            multiplier: 3,
            range_bits: 7,
            positions: Vec::new(),
        };
        decode_floor(floor, |bits| {
            bits.flag(true);
            bits.put(left, 7);
            bits.put(right, 7);
        })
    };
    assert_eq!(ends(127, 60), ends(85, 60));
    assert_eq!(ends(60, 86), ends(60, 85));
    assert_ne!(ends(84, 60), ends(85, 60));

    // 両端の高さが0なら、差がそのまま高さになる。倍率が4のときの高さは63まで。
    let middle = |difference: u32| {
        let floor = Floor::Line {
            partitions: vec![0],
            classes: vec![LineClass {
                dimensions: 1,
                subclass_bits: 0,
                master_book: 0,
                books: vec![Some(2)],
            }],
            multiplier: 4,
            range_bits: 7,
            positions: vec![50],
        };
        decode_floor(floor, |bits| {
            bits.flag(true);
            bits.put(0, 6);
            bits.put(0, 6);
            // 符号は最上位のビットから書く。
            bits.put(difference.reverse_bits() >> 24, 8);
        })
    };
    assert_eq!(middle(64), middle(63));
    assert_eq!(middle(255), middle(63));
    assert_ne!(middle(62), middle(63));
}

#[test]
fn 大きなビット数の振幅を読む() {
    let lsp = |amplitude_bits, amplitude: u64| {
        let floor = Floor::Lsp {
            order: 2,
            rate: 8000,
            bark_map_size: 64,
            amplitude_bits,
            amplitude_offset: 60,
            books: vec![3],
        };
        decode_floor(floor, |bits| {
            bits.put(amplitude as u32, amplitude_bits.min(32));
            bits.put((amplitude >> 32) as u32, amplitude_bits.saturating_sub(32));
            // 係数の表の番号と、符号。
            bits.put(0, 1);
            bits.put(1, 2);
        })
    };
    // 振幅は、最大の値との比で決まる。
    let expected = lsp(8, 255);
    for bits in [31, 32, 33, 40, 63] {
        assert_eq!(lsp(bits, (1 << bits) - 1), expected, "{bits}");
    }
    let third = lsp(8, 85);
    assert_ne!(third, expected);
    assert_eq!(lsp(40, ((1 << 40) - 1) / 3), third);
}

#[test]
fn 読み込みの区切りがページの始まりと重なっても読める() {
    let pages = small_config().pages(1, &small_packets(&[1; 6]));
    let expected = decode(&Page::join(&pages));
    for garbage in 0..80 {
        let bytes: Vec<u8> = pages
            .iter()
            .flat_map(|page| [vec![b'O'; garbage], page.bytes()].concat())
            .collect();
        // 1回に読める量がヘッダーより少し大きいと、区切りがさまざまな所に来る。
        for chunk in [28, 31] {
            let source = Failing {
                source: Cursor::new(&bytes),
                rest: usize::MAX,
                chunk,
            };
            let mut reader = VorbisReader::new(source).unwrap();
            assert_eq!(read_all(&mut reader), expected, "{garbage} {chunk}");
        }
    }
}

#[test]
fn 最大に近い大きさのページを読む() {
    let packets = small_packets(&[1; 4]);
    let mut pages = small_config().pages(1, &packets);
    let expected = decode(&Page::join(&pages));
    let mut long = packets[2].1.clone();
    long.resize(255 * 253 + 254, 0);
    pages[3] = Page::new(LAST, -1, 1, 3, &[&long, &packets[3].1]);
    assert_eq!(pages[3].segments.len(), 255);
    assert_eq!(decode(&Page::join(&pages)), expected);
}

#[test]
fn コメントを読む() {
    let comment = |name: &str, comment: &str| OggComment {
        name: name.to_owned(),
        comment: comment.to_owned(),
    };
    let expected = [
        comment("TITLE", "試験"),
        comment("LOOPSTART", "1000"),
        comment("LOOPLENGTH", "2000"),
    ];
    assert_eq!(open(MONO).unwrap().comments(), expected);
    assert_eq!(read_comments(Cursor::new(MONO)).unwrap(), expected);

    let mut config = small_config();
    config.comments = [
        &b"ARTIST=a=b"[..],
        b"EMPTY=",
        b"=x",
        b"no separator",
        b"BROKEN=\xFFz",
        b"Title= x ",
        b"",
    ]
    .map(<[u8]>::to_vec)
    .to_vec();
    let bytes = Page::join(&config.pages(1, &[]));
    let expected = [
        comment("ARTIST", "a=b"),
        comment("EMPTY", ""),
        comment("", "x"),
        comment("", "no separator"),
        comment("BROKEN", "\u{FFFD}z"),
        comment("Title", " x "),
        comment("", ""),
    ];
    assert_eq!(read_comments(Cursor::new(&bytes)).unwrap(), expected);
    // 設定ヘッダーがなくても、コメントは読める。
    let [identification, comments, _] = config.headers();
    let bytes = Page::join(&[
        Page::new(FIRST, 0, 1, 0, &[&identification]),
        Page::new(0, 0, 1, 1, &[&comments]),
    ]);
    assert_eq!(read_comments(Cursor::new(&bytes)).unwrap(), expected);
    invalid(open(&bytes));
    // 同じページにある設定ヘッダーが壊れていても、コメントは読める。
    let bytes = Page::join(&[
        Page::new(FIRST, 0, 1, 0, &[&identification]),
        Page::new(0, 0, 1, 1, &[&comments, b"\x05vorbis"]),
    ]);
    assert_eq!(read_comments(Cursor::new(&bytes)).unwrap(), expected);
    invalid(open(&bytes));
    // コメントより前で終わるもの、コメントが壊れているもの、版が新しいもの。
    let first = Page::new(FIRST, 0, 1, 0, &[&identification]);
    invalid(read_comments(Cursor::new(&first.bytes())));
    let without_flag = &comments[..comments.len() - 1];
    // 終わりの印は、最も下位のビット。
    for broken in [without_flag, &[without_flag, &[2]].concat()] {
        let bytes = Page::join(&[first.clone(), Page::new(0, 0, 1, 1, &[broken])]);
        invalid(read_comments(Cursor::new(&bytes)));
    }
    let mut newer = first;
    newer.body[7] = 1;
    assert!(matches!(
        read_comments(Cursor::new(&newer.bytes())),
        Err(SoundDataError::UnsupportedOgg { .. })
    ));
}

#[test]
fn コメントのループ範囲を読む() {
    let area = |start, end| Some(LoopArea { start, end });
    let max = u64::MAX;
    for (comments, expected) in [
        (
            &["LOOPSTART=100", "LOOPLENGTH=50"][..],
            area(Some(100), Some(150)),
        ),
        (
            &["LOOPLENGTH=50", "TITLE=x", "LOOPSTART=100"],
            area(Some(100), Some(150)),
        ),
        (&["loopstart= 7 "], area(Some(7), None)),
        (&["LOOPSTART=0"], area(Some(0), None)),
        (&["LOOPLENGTH=50"], area(Some(0), Some(50))),
        (&["LOOPSTART=1", "LOOPSTART=2"], area(Some(2), None)),
        (&["LOOPSTART=1", "LOOPSTART=x"], area(Some(1), None)),
        (&["LOOPSTART=+5"], area(Some(5), None)),
        (&["LOOPSTART=5", "LOOPLENGTH=0"], area(Some(5), None)),
        (&["LOOPLENGTH=0"], None),
        (&["LOOPSTART=-1"], None),
        (&["LOOPSTART=x", "LOOPEND=9"], None),
        (&["LOOPSTARTS=1", "TITLE=LOOPSTART=1"], None),
        (&[], None),
        (
            &["LOOPSTART=2", "LOOPLENGTH=18446744073709551615"],
            area(Some(2), Some(max)),
        ),
    ] {
        let mut config = small_config();
        config.comments = comments
            .iter()
            .map(|text| text.as_bytes().to_vec())
            .collect();
        let bytes = Page::join(&config.pages(1, &small_packets(&[1, 1])));
        assert_eq!(open(&bytes).unwrap().loop_area(), expected, "{comments:?}");
    }
}

#[test]
fn すべてを16ビットの音にする() {
    for (name, bytes, expected) in ENCODED {
        let mut sound = read_sound(bytes).unwrap();
        let source = open(bytes).unwrap();
        assert_eq!(
            sound.format(),
            SoundFormat {
                sample: SampleFormat::I16,
                ..source.format()
            }
        );
        assert_eq!(sound.total_samples(), source.total_samples());
        assert_eq!(sound.loop_area(), Some((1000..3000).into()), "{name}");
        let expected = reference(expected, sound.format().channels.into());
        let mut samples = vec![0.0; expected.len()];
        sound.read(0, &mut samples);
        for (actual, expected) in samples.iter().zip(expected) {
            // 最も近い整数。境目では、復号の誤差で隣の値になりうる。
            let error = (actual * 32768.0 - expected * 32768.0).abs();
            assert!(error <= 0.5 + 0.25, "{actual} {expected}");
        }
    }
}

#[test]
fn 任意の部分を16ビットの音と同じ値で読む() {
    for (name, bytes, _) in ENCODED {
        let mut sound = read_sound(bytes).unwrap();
        let mut stream = VorbisStream::new(Cursor::new(bytes)).unwrap();
        assert_eq!(stream.format(), sound.format());
        assert_eq!(stream.total_samples(), sound.total_samples());
        assert_eq!(stream.loop_area(), sound.loop_area(), "{name}");
        let channels = usize::from(sound.format().channels);
        let total = sound.total_samples();
        // 続き、離れた位置、終わりの直前、先頭に戻る順に読む。
        for (position, count) in [
            (0, 700),
            (700, 700),
            (total / 2, 1),
            (total - 9, 9),
            (0, 50),
        ] {
            let mut actual = vec![9.0; count * channels];
            stream.decode(position, &mut actual).unwrap();
            let mut expected = vec![0.0; count * channels];
            sound.read(position, &mut expected);
            assert_eq!(actual, expected, "{name} {position}");
        }
        // 終わりを超えて読むことはできない。
        let mut samples = vec![0.0; 10 * channels];
        invalid(stream.decode(total - 9, &mut samples));
        assert_eq!(
            stream.decode(total + 1, &mut samples),
            Err(SoundDataError::PositionOutOfRange {
                position: total + 1,
                total
            })
        );
        stream.decode(total - 10, &mut samples).unwrap();
    }
}

#[test]
fn 少しずつ読む途中で短くなったファイルをエラーにする() {
    let len = Arc::new(AtomicUsize::new(usize::MAX));
    let source = Shrinking {
        source: Cursor::new(MONO),
        len: len.clone(),
    };
    let mut stream = VorbisStream::new(source).unwrap();
    let mut first = [0.0; 100];
    stream.decode(0, &mut first).unwrap();
    len.store(MONO.len() / 2, Ordering::SeqCst);
    invalid(stream.decode(8900, &mut [0.0; 100]));
    // 残っている部分は、続けて読める。
    let mut again = [0.0; 100];
    stream.decode(0, &mut again).unwrap();
    assert_eq!(again, first);
}

#[test]
fn 少しずつ読む音のループ範囲を長さに合わせる() {
    // 長さは256サンプル。
    for (comments, expected) in [
        (["LOOPSTART=10", "LOOPLENGTH=246"], Some(10..256)),
        (["LOOPSTART=10", "LOOPLENGTH=247"], Some(10..256)),
        (["LOOPSTART=255", "LOOPLENGTH=9"], Some(255..256)),
        (["LOOPSTART=256", "LOOPLENGTH=9"], None),
    ] {
        let mut config = small_config();
        config.comments = comments.map(|text| text.as_bytes().to_vec()).to_vec();
        let bytes = Page::join(&config.pages(1, &small_packets(&[1, 1, 1])));
        let stream = VorbisStream::new(Cursor::new(&bytes)).unwrap();
        assert_eq!(stream.total_samples(), 256);
        assert_eq!(stream.loop_area(), expected.map(LoopArea::from));
    }
}

#[test]
fn 少しずつ読む音を開けない原因を返す() {
    let error = VorbisStream::new(Failing {
        source: Cursor::new(MONO),
        rest: 0,
        chunk: 100,
    });
    assert!(matches!(error.err(), Some(SoundDataError::Read { .. })));
    assert!(matches!(
        VorbisStream::new(Cursor::new(b"none")).err(),
        Some(SoundDataError::UnknownFileFormat)
    ));
}

#[test]
fn 範囲を超える標本を端に収める() {
    let mut config = small_config();
    let book = config.books[1].lookup.as_mut().unwrap();
    book.minimum = packed_float(-3, 0);
    book.delta = packed_float(6, 0);
    let packet = config.packet(1, |bits| {
        bits.flag(true);
        bits.put(255, 8);
        bits.put(255, 8);
        for byte in Random(3).bytes(40) {
            bits.put(byte.into(), 8);
        }
    });
    let bytes = Page::join(&config.pages(1, &vec![(1, packet); 4]));
    let samples = decode(&bytes);
    assert!(samples.iter().any(|&sample| sample > 1.5));
    assert!(samples.iter().any(|&sample| sample < -1.5));
    let mut sound = read_sound(&bytes).unwrap();
    let mut actual = vec![0.0; samples.len()];
    sound.read(0, &mut actual);
    for (actual, sample) in actual.iter().zip(samples) {
        let expected = (sample * 32768.0)
            .round_ties_even()
            .clamp(-32768.0, 32767.0)
            / 32768.0;
        assert_eq!(*actual, expected);
    }
}

#[test]
fn 無限大になる標本は0とする() {
    let mut config = small_config();
    config.books[1].lookup.as_mut().unwrap().delta = packed_float(1, 200);
    let bytes = Page::join(&config.pages(1, &small_packets(&[1, 1, 1])));
    let samples = decode(&bytes);
    // 符号表の値と、変換の途中の計算が無限大になり、すべての標本が非数になる。
    assert_eq!(samples, [0.0; 256]);

    // `f32`の上限に近い値では、一部の標本だけが無限大か非数になる。
    let (mut large, mut zeros) = (0, 0);
    for seed in 1..=6 {
        let mut config = small_config();
        let lookup = config.books[1].lookup.as_mut().unwrap();
        lookup.minimum = packed_float(-1, 125);
        lookup.delta = packed_float(2, 125);
        let packet = config.packet(1, |bits| {
            bits.flag(true);
            bits.put(255, 8);
            bits.put(255, 8);
            for byte in Random(seed).bytes(40) {
                bits.put(byte.into(), 8);
            }
        });
        let samples = decode(&Page::join(&config.pages(1, &vec![(1, packet); 4])));
        assert!(samples.iter().all(|sample| sample.is_finite()));
        large += samples.iter().filter(|sample| sample.abs() > 1e37).count();
        zeros += samples.iter().filter(|&&sample| sample == 0.0).count();
    }
    assert!(large > 0 && zeros > 0, "{large} {zeros}");
}

#[test]
fn ヘッダーの不正な値を拒否する() {
    let build = |change: &dyn Fn(&mut [Vec<u8>; 3])| {
        let mut headers = small_config().headers();
        change(&mut headers);
        let [identification, comments, setup] = headers;
        Page::join(&[
            Page::new(FIRST, 0, 1, 0, &[&identification]),
            Page::new(LAST, 0, 1, 1, &[&comments, &setup]),
        ])
    };
    assert!(open(&build(&|_| {})).is_ok());

    // 識別ヘッダー: 版は7、チャンネルは11、周波数は12、ブロックの大きさは28、終わりの印は29バイト目。
    assert!(matches!(
        open(&build(&|headers| headers[0][7] = 1)),
        Err(SoundDataError::UnsupportedOgg { .. })
    ));
    for (at, value) in [(11, 0), (28, 0x85), (28, 0x68), (28, 0xE8), (29, 0)] {
        invalid(open(&build(&|headers| headers[0][at] = value)));
    }
    invalid(open(&build(&|headers| headers[0][12..16].fill(0))));
    assert_eq!(
        open(&build(&|headers| headers[0][11] = 9)).err(),
        Some(SoundDataError::UnsupportedFormat {
            channels: 9,
            samples_per_sec: 8000
        })
    );
    // 大きさの範囲の端。
    for value in [0x66, 0xDD, 0xD6] {
        assert!(open(&build(&|headers| headers[0][28] = value)).is_ok());
    }

    // コメントヘッダー: 印がない、数が多すぎる、長さが大きすぎる、種類が違う。
    for change in [
        &(|headers: &mut [Vec<u8>; 3]| *headers[1].last_mut().unwrap() = 0)
            as &dyn Fn(&mut [Vec<u8>; 3]),
        &|headers| headers[1][15] = 1,
        &|headers| headers[1][7..11].fill(0xFF),
        &|headers| headers[1][15..19].fill(0xFF),
        &|headers| headers[1][0] = 5,
        &|headers| headers[1][1] = b'V',
        &|headers| headers.swap(1, 2),
    ] {
        invalid(open(&build(change)));
    }

    // どこで途切れてもエラーになる。設定ヘッダーの最後のバイトは、終わりの印を含む。
    let headers = small_config().headers();
    for (index, header) in headers.iter().enumerate() {
        for len in 0..header.len() {
            let bytes = build(&|headers| headers[index].truncate(len));
            if index == 0 && len < 7 {
                assert_eq!(open(&bytes).err(), Some(SoundDataError::UnknownFileFormat));
            } else {
                invalid(open(&bytes));
            }
        }
    }
}

type Change<'a> = &'a dyn Fn(&mut Config);

/// `change`で変えた設定のストリームを開く。
fn open_config(change: impl FnOnce(&mut Config)) -> Result<Vec<f32>, SoundDataError> {
    let mut config = small_config();
    let packets = small_packets(&[1, 1, 1]);
    let pages = |config: &Config| Page::join(&config.pages(1, &packets));
    let original = pages(&config);
    change(&mut config);
    let changed = pages(&config);
    assert!(original != changed);
    open(&changed).map(|mut reader| read_all(&mut reader))
}

#[test]
fn 設定の不正な値を拒否する() {
    fn lookup(config: &mut Config) -> &mut Lookup {
        config.books[1].lookup.as_mut().unwrap()
    }
    fn line(config: &mut Config, new_positions: &[u32]) {
        let Floor::Line {
            partitions,
            classes,
            positions,
            ..
        } = &mut config.floors[0]
        else {
            unreachable!()
        };
        let class = LineClass {
            dimensions: 4,
            subclass_bits: 0,
            master_book: 0,
            books: vec![Some(0)],
        };
        *partitions = vec![0; new_positions.len() / 4];
        *classes = vec![class];
        *positions = new_positions.to_vec();
    }
    fn lsp(change: impl Fn(&mut [u32; 6])) -> Floor {
        let mut values = [4, 8000, 64, 8, 10, 1];
        change(&mut values);
        let [
            order,
            rate,
            bark_map_size,
            amplitude_bits,
            amplitude_offset,
            book,
        ] = values;
        Floor::Lsp {
            order,
            rate,
            bark_map_size,
            amplitude_bits,
            amplitude_offset,
            books: vec![book],
        }
    }

    let invalid_changes: [(&str, Change); _] = [
        ("符号が足りない", &|c| {
            c.books[0].lengths = vec![1, 2]
        }),
        ("符号が多すぎる", &|c| {
            c.books[0].lengths = vec![1, 1, 1]
        }),
        ("1つだけで長さが2", &|c| c.books[0].lengths = vec![2]),
        ("ベクトルの種類", &|c| lookup(c).kind = 3),
        ("ベクトルの次元が0", &|c| c.books[1].dimensions = 0),
        ("floorの符号表がない", &|c| {
            line(c, &[1, 2, 3, 4]);
            let Floor::Line { classes, .. } = &mut c.floors[0] else {
                unreachable!()
            };
            classes[0].books[0] = Some(2);
        }),
        ("floorの分類の符号表がない", &|c| {
            line(c, &[1, 2, 3, 4]);
            let Floor::Line { classes, .. } = &mut c.floors[0] else {
                unreachable!()
            };
            classes[0].subclass_bits = 1;
            classes[0].master_book = 2;
            classes[0].books = vec![None; 2];
        }),
        ("点が重なる", &|c| line(c, &[1, 2, 3, 1])),
        ("点が端と重なる", &|c| line(c, &[1, 2, 3, 0])),
        ("点が多すぎる", &|c| {
            line(c, &(1..=64).collect::<Vec<_>>())
        }),
        ("LSPの次数", &|c| c.floors[0] = lsp(|v| v[0] = 0)),
        ("LSPの周波数", &|c| c.floors[0] = lsp(|v| v[1] = 0)),
        ("LSPの尺度", &|c| c.floors[0] = lsp(|v| v[2] = 0)),
        ("LSPの符号表がない", &|c| {
            c.floors[0] = lsp(|v| v[5] = 2)
        }),
        ("LSPの符号表にベクトルがない", &|c| {
            c.floors[0] = lsp(|v| v[5] = 0)
        }),
        ("residueの種類", &|c| c.residues[0].kind = 3),
        ("residueの分類の符号表がない", &|c| {
            c.residues[0].class_book = 2
        }),
        ("residueの分類の組が多すぎる", &|c| {
            c.residues[0].books.push([None; 8])
        }),
        ("residueの分類の次元が0", &|c| {
            c.books[0].dimensions = 0
        }),
        ("residueの符号表がない", &|c| {
            c.residues[0].books[1][7] = Some(2)
        }),
        ("residueの符号表にベクトルがない", &|c| {
            c.residues[0].books[1][7] = Some(0)
        }),
        ("floorの番号", &|c| c.mappings[0].submaps[0][0] = 1),
        ("residueの番号", &|c| c.mappings[0].submaps[0][1] = 1),
        ("submapの番号", &|c| {
            c.mappings[0].submaps.push([0, 0]);
            c.mappings[0].channels[0] = 2;
        }),
        ("mappingの番号", &|c| c.modes[0].1 = 1),
        ("同じチャンネルの組", &|c| {
            c.channels = 2;
            c.mappings[0].channels.push(0);
            c.mappings[0].couplings = vec![[1, 1]];
        }),
        ("ないチャンネルの組", &|c| {
            c.channels = 3;
            c.mappings[0].channels = vec![0; 3];
            c.mappings[0].couplings = vec![[0, 3]];
        }),
    ];
    for (name, change) in invalid_changes {
        println!("{name}");
        invalid(open_config(change));
    }

    let valid_changes: [(&str, Change); _] = [
        ("使わない符号表が空", &|c| {
            c.books.push(Book::scalar(&[]))
        }),
        ("使う番号がない", &|c| {
            c.books.push(Book::scalar(&[0, 0]))
        }),
        ("点の最大の数", &|c| {
            line(c, &(1..=60).collect::<Vec<_>>());
            let Floor::Line {
                partitions,
                classes,
                positions,
                ..
            } = &mut c.floors[0]
            else {
                unreachable!()
            };
            // 2つの端と合わせて65になる。
            partitions.push(1);
            classes.push(LineClass {
                dimensions: 3,
                ..classes[0].clone()
            });
            positions.extend([61, 62, 63]);
        }),
        ("LSPの包絡線", &|c| c.floors[0] = lsp(|_| {})),
        ("residueの範囲がブロックより広い", &|c| {
            c.residues[0].end = 1 << 23
        }),
        ("residueの始まりが終わりより後", &|c| {
            c.residues[0].begin = 1000
        }),
        ("区分の大きさを割り切れない次元", &|c| {
            c.residues[0].partition_size = 7
        }),
    ];
    for (name, change) in valid_changes {
        println!("{name}");
        assert_eq!(open_config(change).unwrap().len(), 256);
    }
}

#[test]
fn 設定の決められた値を確かめる() {
    let config = small_config();
    let [identification, comments, setup] = config.headers();
    let open_with = |setup: &[u8]| {
        open(&Page::join(&[
            Page::new(FIRST, 0, 1, 0, &[&identification]),
            Page::new(LAST, 0, 1, 1, &[&comments, setup]),
        ]))
        .map(|_| ())
    };
    assert_eq!(open_with(&setup), Ok(()));

    let mut books = BitWriter::default();
    for book in &config.books {
        book.write(&mut books);
    }
    // 種類と文字の7バイトと、符号表の数の1バイトに続く。
    let time = 64 + books.bit_len() + 6;
    let floor = time + 16 + 6;
    // 最後の1のビットが、終わりの印。その前に、41ビットのブロックの種類が2つある。
    let end = setup.len() * 8 - 1 - setup.last().unwrap().leading_zeros() as usize;
    let modes = [end - 82, end - 41];
    // 数を表す6ビットの前に、44ビットのmappingがある。
    let mapping = modes[0] - 6 - 44;
    let fields = [
        ("符号表の始まりの印", 64, 24),
        ("時間領域の変換", time, 16),
        // 下位の1ビットだけを変えると、別の種類になる。
        ("floorの種類", floor + 1, 15),
        ("mappingの種類", mapping, 16),
        ("mappingの予約", mapping + 18, 2),
        ("窓の種類", modes[0] + 1, 16),
        ("変換の種類", modes[0] + 17, 16),
        ("2つ目の窓の種類", modes[1] + 1, 16),
        ("2つ目の変換の種類", modes[1] + 17, 16),
        ("終わりの印", end, 1),
    ];
    for (name, start, count) in fields {
        for bit in start..start + count {
            let mut setup = setup.clone();
            setup[bit / 8] ^= 1 << (bit % 8);
            println!("{name} {}", bit - start);
            invalid(open_with(&setup));
        }
    }
}

#[test]
fn 大きすぎる符号表を拒否する() {
    // 512番まであり、次元が65535の表。ファイルの中では小さいが、展開すると3000万を超える値になる。
    let error = open_config(|config| {
        let mut book = Book::scalar(&[1, 1]);
        book.dimensions = 65535;
        book.lengths = vec![9; 512];
        config.books.push(book);
    })
    .err();
    assert!(
        matches!(error, Some(SoundDataError::UnsupportedOgg { .. })),
        "{error:?}"
    );
}

#[test]
fn つないだファイル全体で表の大きさを制限する() {
    // 1つなら読めるが、設定ヘッダーの大きさに比べて、展開した表が極端に大きい。
    let mut books = small_config();
    books.books.push(Book {
        dimensions: 2000,
        lengths: vec![8; 256],
        ordered: true,
        lookup: None,
    });
    let mut floors = small_config();
    floors.block_bits = [13, 13];
    floors.floors = vec![
        Floor::Lsp {
            order: 2,
            rate: 8000,
            bark_map_size: 64,
            amplitude_bits: 8,
            amplitude_offset: 60,
            books: vec![1],
        };
        64
    ];
    // 短いブロックの表がほとんどない設定。
    let mut long_floors = floors.clone();
    long_floors.block_bits = [6, 13];
    for config in [books, floors, long_floors] {
        let part = Page::join(&config.pages(1, &small_packets(&[1, 1])));
        assert!(open(&part).is_ok());
        assert!(matches!(
            open(&part.repeat(20)),
            Err(SoundDataError::UnsupportedOgg { .. })
        ));
    }
    // 普通の大きさなら、いくつでもつなげられる。
    let part = Page::join(&small_config().pages(1, &small_packets(&[1, 1])));
    assert_eq!(
        open(&part.repeat(2000)).unwrap().total_samples(),
        128 * 2000
    );
    let total = open(&STEREO.repeat(200)).unwrap().total_samples();
    assert_eq!(total, 9000 * 200);
    // 大きな表も、設定ヘッダーがそれに見合う大きさなら読める。
    let mut config = small_config();
    config.books.push(Book {
        dimensions: 60,
        lengths: vec![15; 1 << 15],
        ordered: false,
        lookup: None,
    });
    let bytes = Page::join(&config.pages(1, &small_packets(&[1, 1])));
    assert_eq!(decode(&bytes).len(), 128);
}

#[test]
fn 壊れたデータで異常終了しない() {
    let mut random = Random(11);
    let files = [ENCODED[0], ENCODED[1], RANDOM[1], RANDOM[4], RANDOM[8]];
    for round in 0..300 {
        let (_, bytes, _) = files[round % files.len()];
        let mut pages = Page::parse_all(bytes);
        // CRCは作り直すため、変えた値が復号の処理に届く。
        for _ in 0..random.between(1, 4) {
            let count = pages.len() as u32;
            // ヘッダーを半分の確率で選ぶ。
            let end = if random.chance(50) { 3 } else { count };
            let page = &mut pages[random.below(end) as usize];
            match random.below(10) {
                0 => page.granule = i64::from(random.next() as i32),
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
        let _ = read_comments(Cursor::new(&bytes));
        if let Ok(mut reader) = open(&bytes) {
            let samples = read_all(&mut reader);
            assert!(samples.iter().all(|sample| sample.is_finite()));
            let position = random.below(reader.total_samples() as u32 + 1);
            reader.seek(position.into()).unwrap();
            let start = position as usize * usize::from(reader.format().channels);
            assert!(read_all(&mut reader) == samples[start..], "{round}");
        }
    }
}

/// 決まった回数だけ読むと失敗する読み込み元。1回に読める量も制限する。
struct Failing<'a> {
    source: Cursor<&'a [u8]>,
    rest: usize,
    chunk: usize,
}

impl Read for Failing<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.rest == 0 {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        self.rest -= 1;
        if self.rest.is_multiple_of(3) {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        let len = buffer.len().min(self.chunk);
        self.source.read(&mut buffer[..len])
    }
}

impl Seek for Failing<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.source.seek(position)
    }
}

#[test]
fn 読み込み元のエラーを返す() {
    let source = |rest| Failing {
        source: Cursor::new(MONO),
        rest,
        chunk: 100,
    };
    let expected = decode(MONO);
    // 少しずつしか読めなくても、結果は変わらない。
    let mut reader = VorbisReader::new(source(usize::MAX)).unwrap();
    assert_eq!(read_all(&mut reader), expected);

    let is_denied = |error: Option<SoundDataError>| {
        matches!(
            error,
            Some(SoundDataError::Read { source })
                if source.kind() == io::ErrorKind::PermissionDenied
        )
    };
    for rest in [0, 1, 20] {
        assert!(is_denied(VorbisReader::new(source(rest)).err()));
    }
    assert!(is_denied(read_comments(source(1)).err()));

    // 復号の途中で失敗したら、それまでに読めた分の次の位置に進む。
    let needed = {
        let mut probe = source(1000);
        VorbisReader::new(&mut probe).unwrap();
        1000 - probe.rest
    };
    let mut failing = source(needed + 30);
    {
        let mut reader = VorbisReader::new(&mut failing).unwrap();
        let mut samples = vec![0.0; 10000];
        assert!(is_denied(reader.read(&mut samples).err()));
        let position = reader.position() as usize;
        assert!(position > 0 && position < 10000);
        assert_eq!(samples[..position], expected[..position]);
    }
}

/// 決めた回数の後に、1度だけ失敗する読み込み元。
struct Flaky<'a> {
    source: Cursor<&'a [u8]>,
    /// 失敗するまでの読み取りの回数。
    read: Rc<Cell<Option<usize>>>,
    fails_seek: Rc<Cell<bool>>,
}

impl Read for Flaky<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = self.read.get();
        self.read.set(rest.and_then(|rest| rest.checked_sub(1)));
        if rest == Some(0) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let len = buffer.len().min(100);
        self.source.read(&mut buffer[..len])
    }
}

impl Seek for Flaky<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        if self.fails_seek.take() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.source.seek(position)
    }
}

#[test]
fn 失敗した後に続きから読み直せる() {
    let expected = decode(MONO);
    let read = Rc::new(Cell::new(None));
    let fails_seek = Rc::new(Cell::new(false));
    let source = || Flaky {
        source: Cursor::new(MONO),
        read: read.clone(),
        fails_seek: fails_seek.clone(),
    };
    let is_read_error = |error| matches!(error, Some(SoundDataError::Read { .. }));

    let mut failures = 0;
    for start in [0, 5000] {
        for count in 0..40 {
            let mut reader = VorbisReader::new(source()).unwrap();
            reader.seek(start as u64).unwrap();
            read.set(Some(count));
            let mut samples = vec![0.0; expected.len() - start];
            if let Err(error) = reader.read(&mut samples) {
                assert!(is_read_error(Some(error)));
                failures += 1;
                let position = reader.position() as usize;
                assert_eq!(samples[..position - start], expected[start..position]);
                assert_eq!(read_all(&mut reader), expected[position..]);
            }
            read.set(None);
        }
    }
    assert!(failures > 40, "{failures}");

    fails_seek.set(true);
    assert!(is_read_error(VorbisReader::new(source()).err()));
    fails_seek.set(true);
    assert!(is_read_error(read_comments(source()).err()));
    let mut reader = VorbisReader::new(source()).unwrap();
    reader.seek(10).unwrap();
    fails_seek.set(true);
    assert!(is_read_error(reader.read(&mut [0.0; 4]).err()));
    assert_eq!(reader.position(), 10);
    // 範囲外への移動は、位置を変えない。
    reader.seek(20_000).unwrap_err();
    assert_eq!(reader.position(), 10);
    assert_eq!(read_all(&mut reader), expected[10..]);
}

#[test]
fn 別のスレッドに渡せる() {
    fn assert_send<T: Send>() {}
    assert_send::<VorbisReader<std::fs::File>>();
}

/// 読んだバイト数を数える読み込み元。
struct Counting<'a> {
    source: Cursor<&'a [u8]>,
    count: Rc<Cell<usize>>,
}

impl Read for Counting<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let len = self.source.read(buffer)?;
        self.count.set(self.count.get() + len);
        Ok(len)
    }
}

impl Seek for Counting<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.source.seek(position)
    }
}

#[test]
fn 必要な部分だけを読む() {
    // 1度に読む量より十分に大きなファイル。
    let bytes = Page::join(&small_config().pages(1, &small_packets(&[0; 8000])));
    let margin = 100_000;
    assert!(bytes.len() > margin * 3);
    let source = || Counting {
        source: Cursor::new(&bytes),
        count: Rc::default(),
    };

    let comments = source();
    let count = comments.count.clone();
    read_comments(comments).unwrap();
    assert!(count.get() <= margin, "{}", count.get());

    let source = source();
    let count = source.count.clone();
    let mut reader = VorbisReader::new(source).unwrap();
    // 続けて読むときは、読み直さない。
    count.set(0);
    let mut samples = [0.0; 1000];
    while reader.read(&mut samples).unwrap() > 0 {
        reader.seek(reader.position()).unwrap();
    }
    assert_eq!(reader.position(), reader.total_samples());
    assert!(count.get() <= bytes.len() + margin, "{}", count.get());
    // 位置を変えたときは、その近くだけを読む。
    for position in [reader.total_samples() - 1, reader.total_samples() / 2, 0] {
        count.set(0);
        reader.seek(position).unwrap();
        assert_eq!(reader.read(&mut samples[..1]), Ok(1));
        assert!(count.get() <= margin, "{position}: {}", count.get());
    }
}

/// 開いた後に内容が短くなる読み込み元。
struct Shrinking<'a> {
    source: Cursor<&'a [u8]>,
    len: Arc<AtomicUsize>,
}

impl Read for Shrinking<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let len = self.len.load(Ordering::SeqCst);
        let rest = len.saturating_sub(self.source.position() as usize);
        let len = buffer.len().min(rest);
        self.source.read(&mut buffer[..len])
    }
}

impl Seek for Shrinking<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.source.seek(position)
    }
}

#[test]
fn 読んでいる間に内容が変わったらエラーを返す() {
    let len = Arc::new(AtomicUsize::new(usize::MAX));
    let mut reader = VorbisReader::new(Shrinking {
        source: Cursor::new(MONO),
        len: len.clone(),
    })
    .unwrap();
    len.store(MONO.len() - 100, Ordering::SeqCst);
    let mut samples = vec![0.0; 10000];
    invalid(reader.read(&mut samples));
    len.store(usize::MAX, Ordering::SeqCst);
    // 続けて読むと、失敗した位置から読み直す。
    let position = reader.position() as usize;
    assert!(position > 0);
    assert_eq!(samples[..position], decode(MONO)[..position]);
    assert_eq!(read_all(&mut reader), decode(MONO)[position..]);
    reader.seek(0).unwrap();
    assert_eq!(reader.read(&mut samples), Ok(10000));
    assert_eq!(samples, decode(MONO));
}

/// 途中で別の内容に変わる読み込み元。
struct Swapping<'a> {
    sources: [Cursor<&'a [u8]>; 2],
    current: Rc<Cell<usize>>,
}

impl Read for Swapping<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.sources[self.current.get()].read(buffer)
    }
}

impl Seek for Swapping<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.sources[self.current.get()].seek(position)
    }
}

#[test]
fn 読んでいる間に別の音に変わっても異常終了しない() {
    // ページの位置は同じで、ブロックの長さだけが異なる。
    let [short, long] =
        [0, 1].map(|mode| Page::join(&small_config().pages(1, &small_packets(&[mode; 40]))));
    assert_eq!(short.len(), long.len());
    for files in [[&short, &long], [&long, &short]] {
        let current = Rc::new(Cell::new(0));
        let mut reader = VorbisReader::new(Swapping {
            sources: files.map(|bytes| Cursor::new(bytes.as_slice())),
            current: current.clone(),
        })
        .unwrap();
        current.set(1);
        let mut errors = 0;
        for position in (0..reader.total_samples()).rev().step_by(7) {
            reader.seek(position).unwrap();
            let result = reader.read(&mut [0.0; 100]);
            if result.is_err() {
                invalid(result);
                errors += 1;
            }
        }
        assert!(errors > 0);
    }
}
