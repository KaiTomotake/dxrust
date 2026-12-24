mod builder;
mod stream_function;

use std::{
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

use builder::{Builder, NONE, huffman_header};

use super::{
    container::{Archive, Image},
    key::KeyString,
    *,
};
use crate::{CharCodeFormat, FileInfo};

/// 原典の`DXA_Encode`、`Huffman_Encode`、`DXA_KeyCreate`を実行して作った書庫と、その鍵文字列。
///
/// どれも同じファイルを含み、`original_files`の内容になる。原典の読み込みでも、同じ内容になることを確かめた。
pub const DEFAULT_KEY: &[u8] = include_bytes!("tests/default_key.dxa");
/// 情報テーブルを圧縮していない。
pub const SECRET_KEY: &[u8] = include_bytes!("tests/secret_key.dxa");
/// ファイルの前後だけでなく、全体をハフマン圧縮している。
pub const SHORT_KEY: &[u8] = include_bytes!("tests/short_key.dxa");

/// 原典の書庫を作ったときと同じ、語を並べた文章に、ときどき任意の値を挟んだデータ。
pub fn text(size: usize) -> Vec<u8> {
    const WORDS: [&str; 6] = ["alpha ", "beta ", "gamma ", "delta\n", "0123 ", "dxrust "];
    let mut data = vec![];
    let mut state = size as u32;
    while data.len() < size {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        data.extend(WORDS[(state >> 16) as usize % WORDS.len()].bytes());
        if (state >> 20).is_multiple_of(5) {
            data.push((state >> 24) as u8);
        }
    }
    data.truncate(size);
    data
}

fn original_files() -> [(&'static str, Vec<u8>); 7] {
    [
        ("a.txt", text(100)),
        ("Lz.txt", text(3000)),
        ("huff.bin", text(1500)),
        ("Sub/edge.bin", text(3000)),
        ("Sub/both.bin", text(9000)),
        ("Sub/empty", vec![]),
        ("Sub/表示/ソx.dat", text(5000)),
    ]
}

fn key(text: &[u8]) -> KeyString {
    KeyString::new(text.to_vec())
}

fn open(data: impl Into<Vec<u8>>, key_string: &KeyString) -> io::Result<Arc<Archive>> {
    Archive::open_memory(Image::new(data.into()), key_string).map(Arc::new)
}

fn read(archive: &Archive, path: &str) -> io::Result<Option<Vec<u8>>> {
    let Some(mut stream) = archive.open(Path::new(path))? else {
        return Ok(None);
    };
    let mut data = vec![];
    stream.read_to_end(&mut data)?;
    Ok(Some(data))
}

#[track_caller]
fn assert_file(archive: &Archive, path: &str, expected: &[u8]) {
    let data = read(archive, path).unwrap();
    assert!(data.as_deref() == Some(expected), "{path}");
}

#[track_caller]
fn archive_error<T>(result: io::Result<T>) -> ArchiveError {
    let Err(error) = result else {
        panic!("失敗しませんでした");
    };
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    error.downcast().unwrap()
}

#[track_caller]
fn assert_corrupted<T>(result: io::Result<T>) {
    let error = archive_error(result);
    assert!(matches!(error, ArchiveError::Corrupted { .. }), "{error:?}");
}

fn find(archive: &Arc<Archive>, pattern: &str) -> Option<Vec<FileInfo>> {
    let files = archive.find(Path::new(pattern)).unwrap()?;
    Some(files.map(Result::unwrap).collect())
}

fn find_names(archive: &Arc<Archive>, pattern: &str) -> Vec<String> {
    let files = find(archive, pattern).unwrap().into_iter();
    files.map(|file| file.name.into_string().unwrap()).collect()
}

#[test]
fn crc32の値を計算する() {
    // CRC-32の検査値と、Pythonの`zlib.crc32`の値。
    assert_eq!(hash_crc32("123456789"), 0xcbf4_3926);
    assert_eq!(hash_crc32(""), 0);
    assert_eq!(hash_crc32([0]), 0xd202_ef8d);
    assert_eq!(hash_crc32([0xff; 32]), 0xff6c_ab0b);
}

/// 鍵を重ねた0のデータは、鍵そのものになる。
fn key_bytes(key: key::Key) -> [u8; 7] {
    let mut data = [0; 7];
    key.apply(&mut data, 0);
    data
}

#[test]
fn 文字列から鍵を作る() {
    // Pythonの`zlib.crc32`で計算した値。1文字おきのCRC-32を並べた、先頭の7バイトになる。
    let default = [0x5c, 0xae, 0x2b, 0xb1, 0x23, 0xb3, 0xd9];
    assert_eq!(key_bytes(KeyString::default().archive_key()), default);
    // 4バイトより短い文字列には、既定の鍵文字列を補う。
    assert_eq!(key_bytes(key(b"").archive_key()), default);
    assert_eq!(
        key_bytes(key(b"abc").archive_key()),
        [0xfe, 0x1c, 0x65, 0xd3, 0x70, 0xa2, 0xbf]
    );
    assert_eq!(
        key_bytes(key(b"abcd").archive_key()),
        [0xfb, 0x78, 0x84, 0xe9, 0x9b, 0xbe, 0xcd]
    );
    let names: [&[u8]; 3] = [b"B.TXT", b"SUB", b"TOP"];
    assert_eq!(
        key_bytes(key(b"secret key").file_key(names, 1)),
        [0xf4, 0x80, 0x3c, 0x14, 0x2a, 0xc0, 0x09]
    );
    // UTF-16の名前は、補う前のヌル文字で終わる。`A`だけの鍵になる。
    assert_eq!(
        key_bytes(key(b"").file_key([&b"A\0"[..]], 2)),
        [0x8b, 0x9e, 0xd9, 0xd3, 0, 0, 0]
    );
}

#[test]
fn 鍵の元になる文字列を原典の長さで打ち切る() {
    assert!(key(&[b'a'; 63]) == key(&[b'a'; 64]));
    assert!(key(&[b'a'; 62]) != key(&[b'a'; 63]));

    let file_key = |key_length: usize, name_length: usize, unit| {
        let name = vec![b'x'; name_length];
        key_bytes(key(&vec![b'k'; key_length]).file_key([&name[..]], unit))
    };
    // 終端の文字を含めて2040バイト。
    assert_eq!(file_key(10, 2029, 1), file_key(10, 2100, 1));
    assert_ne!(file_key(10, 2028, 1), file_key(10, 2100, 1));
    // 2バイト単位では、鍵文字列の長さが奇数なら、残り2027バイトから2バイトを除いた2025バイトを超えるまで写す。
    assert_eq!(file_key(13, 2026, 2), file_key(13, 2100, 2));
    assert_ne!(file_key(13, 2025, 2), file_key(13, 2100, 2));
    assert_eq!(file_key(10, 2028, 2), file_key(10, 2100, 2));
    assert_ne!(file_key(10, 2027, 2), file_key(10, 2100, 2));
    // 4バイト単位では、残りから4バイトを除いた大きさを、4の倍数に切り上げる。
    for key_length in 12..=15 {
        let limit = file_key(key_length, 2100, 4);
        assert_eq!(file_key(key_length, 2024, 4), limit);
        assert_ne!(file_key(key_length, 2023, 4), limit);
    }
}

#[test]
fn 鍵を位置に合わせて重ねる() {
    let key = key(b"abcd").archive_key();
    let mut whole: Vec<u8> = (0..50).collect();
    key.apply(&mut whole, 0);
    for start in 0..50 {
        let mut part: Vec<u8> = (start..50).collect();
        key.apply(&mut part, u64::from(start));
        assert_eq!(part, whole[usize::from(start)..], "{start}");
    }
}

#[test]
fn 頻度に応じた長さの符号を展開する() {
    // 'a'の頻度を4、'b'を2、'c'を1、残りを0とする。
    // 残りの253個を合わせた頻度は0で、'c'、'b'、'a'の順に1つずつ合わさる。
    // 頻度の小さいほうが0になるため、'a'は1、'b'は01、'c'は001になる。
    let mut differences = [(2, false, 0); 256];
    differences[usize::from(b'a')] = (4, false, 4);
    differences[usize::from(b'b')] = (2, true, 2);
    differences[usize::from(b'c')] = (2, true, 1);
    differences[usize::from(b'd')] = (2, true, 1);
    let mut data = huffman_header(6, &differences);
    // abcabaを、下位のビットから並べる。1 01 001 1 0 | 1 1
    data.extend([0b0110_0101, 0b11]);
    assert_eq!(huffman::decode(&data).unwrap(), b"abcaba");
    for end in 0..data.len() {
        assert_corrupted(huffman::decode(&data[..end]));
    }
}

#[test]
fn ハフマン圧縮の頻度は16ビットで一周する() {
    // 'a'は0 - 1で65535、次の値は65535 + 2で1になる。
    let mut differences = [(2, false, 0); 256];
    differences[usize::from(b'a')] = (16, true, 1);
    differences[usize::from(b'b')] = (16, false, 2);
    differences[usize::from(b'c')] = (2, true, 1);
    let mut data = huffman_header(3, &differences);
    // 'a'は1、'b'は01。abaは1 01 1。
    data.push(0b1101);
    assert_eq!(huffman::decode(&data).unwrap(), b"aba");
}

#[test]
fn ハフマン圧縮のありえない大きさを確保しない() {
    let weights = std::array::from_fn(|index| (2, false, u16::from(index == 0)));
    for size in [9, 1 << 40, u64::MAX] {
        let mut data = huffman_header(size, &weights);
        data.push(0);
        assert_corrupted(huffman::decode(&data));
    }
    assert_eq!(huffman::decode(&huffman_header(0, &weights)).unwrap(), b"");
}

/// ヘッダーを付けて展開する。キーコードは8。
fn decode_lz(codes: &[u8], size: u32) -> io::Result<Vec<u8>> {
    let mut data = size.to_le_bytes().to_vec();
    data.extend((codes.len() as u32 + 9).to_le_bytes());
    data.push(8);
    data.extend(codes);
    // 後に続くデータは無視する。
    data.push(1);
    lz::decode(&data, size.into())
}

#[test]
fn lz圧縮の符号を展開する() {
    assert_eq!(decode_lz(&[], 0).unwrap(), b"");
    // 2つ続くキーコードは、その値自体。
    assert_eq!(decode_lz(&[1, 8, 8, 2], 3).unwrap(), [1, 8, 2]);
    // 長さ4、距離3。距離より長い部分は繰り返す。
    assert_eq!(decode_lz(b"abc\x08\x00\x02", 7).unwrap(), b"abcabca");
    // 制御の値はキーコードより小さければそのまま、以上なら1を足して記録する。7は長さ4+0、続く長さあり、距離3バイト。
    let expected = [b"ab".as_slice(), &b"ab".repeat(18)].concat();
    // 長さ36 = 4 + (0 | 1 << 5)。0b100は長さが続くこと、距離は1バイト。
    assert_eq!(decode_lz(b"ab\x08\x04\x01\x01", 38).unwrap(), expected);
    // 8は長さ5、距離1バイト。9と記録する。
    assert_eq!(decode_lz(b"ab\x08\x09\x00", 7).unwrap(), b"abbbbbb");
    // 0b11111_000は長さ35。
    assert_eq!(decode_lz(b"a\x08\xf9\x00", 36).unwrap(), [b'a'; 36]);
}

#[test]
fn lz圧縮の遠い参照と最長の一致を展開する() {
    let literals: Vec<u8> = (0..70_000_u64)
        .map(|index| (index * index / 7 % 251) as u8)
        .map(|value| if value == 8 { 255 } else { value })
        .collect();
    let decode = |codes: &[u8], length: usize| {
        let data = [&literals, codes].concat();
        let size = literals.len() + length;
        decode_lz(&data, size as u32).unwrap()[literals.len()..].to_vec()
    };
    // 距離0x1234、長さ4。
    let start = literals.len() - 0x1234;
    assert_eq!(decode(&[8, 1, 0x33, 0x12], 4), literals[start..start + 4]);
    // 距離0x11170(70000)、長さ4。
    assert_eq!(decode(&[8, 2, 0x6f, 0x11, 0x01], 4), literals[..4]);
    // 長さ0x1fff + 4、距離70000。制御は0b11111_110に1を足した値。
    assert_eq!(
        decode(&[8, 0xff, 0xff, 0x6f, 0x11, 0x01], 0x2003),
        literals[..0x2003]
    );
    // 最も縮むデータ。4バイトの符号が0x2003バイトを表す。
    let codes = [b"a".to_vec(), [8, 0xfd, 0xff, 0].repeat(2100)].concat();
    let expected = vec![b'a'; 1 + 2100 * 0x2003];
    assert!(decode_lz(&codes, expected.len() as u32).unwrap() == expected);
}

#[test]
fn 壊れたlz圧縮をエラーにする() {
    for (codes, size) in [
        // 途中で終わる。
        (&b"a\x08"[..], 5),
        (b"a\x08\x00", 5),
        (b"a\x08\x01\x00", 5),
        (b"a\x08\x02\x00\x00", 5),
        (b"a\x08\x04", 5),
        // 先頭より前を参照する。
        (b"a\x08\x00\x01", 5),
        (b"\x08\x00\x00", 4),
        // 距離の大きさが不正。
        (b"a\x08\x03\x00\x00\x00", 5),
        // 展開後の大きさが合わない。
        (b"a\x08\x00\x00", 4),
        (b"a\x08\x00\x00", 6),
        (b"ab", 1),
        (b"ab\x08\x00\x00", 1),
        (b"\x08\x08", 0),
        (b"", 1),
    ] {
        assert_corrupted(decode_lz(codes, size));
    }
    // データの長さからありえない大きさは、展開する前にエラーにする。
    assert_eq!(
        archive_error(decode_lz(b"a\x08\x00", u32::MAX)),
        ArchiveError::Corrupted {
            reason: "LZ圧縮の展開後の大きさが一致しません"
        }
    );
    for data in [
        &[0; 8][..],
        &[0, 0, 0, 0, 8, 0, 0, 0, 0],
        &[0, 0, 0, 0, 10, 0, 0, 0, 0],
    ] {
        assert_corrupted(lz::decode(data, 0));
    }
    // 書庫に記録された大きさと違う。
    assert_corrupted(lz::decode(&builder::lz(b"abc"), 4));
}

#[test]
fn lz圧縮で最も短い符号を選ぶ() {
    // 一致がなければ、そのまま記録する。最も少ない値の0がキーコードになる。
    let encode = |data: &[u8]| {
        let mut encoded = dxa_encode(data).unwrap();
        assert_eq!(encoded[..4], (data.len() as u32).to_le_bytes());
        assert_eq!(encoded[4..8], (encoded.len() as u32).to_le_bytes());
        assert_eq!(dxa_decode(&encoded).unwrap(), data);
        encoded.split_off(8)
    };
    assert_eq!(encode(b""), [0]);
    assert_eq!(encode(b"abc"), b"\0abc");
    // 長さ4、距離4は、3バイトで表せる。
    assert_eq!(encode(b"abcdabcd"), b"\0abcd\0\x01\x03");
    // 長さ3は表せない。
    assert_eq!(encode(b"abcdabc"), b"\0abcdabc");
    // 繰り返しは、自分と重なる一致で表す。長さ35は1バイト、36からは2バイトの長さになる。
    assert_eq!(encode(&[7; 36]), [0, 7, 0, 0xf9, 0]);
    assert_eq!(encode(&[7; 37]), [0, 7, 0, 0x05, 1, 0]);
    // 最長は0x2003。残りの長さ4は、別の一致になる。
    assert_eq!(
        encode(&[7; 1 + 0x2003 + 4]),
        [0, 7, 0, 0xfd, 0xff, 0, 0, 1, 0]
    );

    // すべての値があるときは、キーコードの値を2つ続けて表す。
    let all: Vec<u8> = (0..=255).collect();
    let mut expected = vec![0, 0];
    expected.extend(&all);
    assert_eq!(encode(&all), expected);
    // キーコードが小さい制御の値は変わらず、以上の値は1つ大きくなる。
    let mut data: Vec<u8> = (0..=255).filter(|&byte| byte != 9).collect();
    let length = data.len();
    data.extend_from_within(..4);
    data.push(254);
    data.extend_from_within(8..13);
    let encoded = encode(&data);
    assert_eq!(encoded[0], 9);
    // 長さ4、距離255は制御の0、長さ5、距離252(259 - 8 + 1)は制御の8。
    assert_eq!(encoded[1 + length..], [9, 0, 254, 254, 9, 8, 251]);
    data.remove(length + 4);
    data.push(1);
    assert_eq!(encode(&data)[1 + length..], [9, 0, 254, 9, 8, 250, 1]);
}

#[test]
fn lz圧縮の距離の大きさを選ぶ() {
    // キーコードは0。目印は、間を埋める値とは一致しない。
    let mark = [2, 4, 6, 8, 10, 12];
    for (distance, distance_code) in [
        (0x100, &[0xff][..]),
        (0x101, &[0x00, 0x01]),
        (0x1_0000, &[0xff, 0xff]),
        (0x1_0001, &[0x00, 0x00, 0x01]),
        (0xff_ffff, &[0xfe, 0xff, 0xff]),
    ] {
        let data = [&mark[..], &vec![1; distance - mark.len()], &mark].concat();
        let encoded = dxa_encode(&data).unwrap();
        // 長さ6。制御の値は、キーコードの0以上なので1を足す。
        let control = (2 << 3 | (distance_code.len() as u8 - 1)) + 1;
        let expected = [&[0, control], distance_code].concat();
        assert!(encoded.ends_with(&expected), "{distance:#x}");
        assert!(dxa_decode(&encoded).unwrap() == data);
    }
    // 参照できる距離を超える。
    let data = [&mark[..], &vec![1; 0x100_0000 - mark.len()], &mark].concat();
    let encoded = dxa_encode(&data).unwrap();
    assert!(encoded.ends_with(&mark));
    assert!(dxa_decode(&encoded).unwrap() == data);
}

#[test]
fn 大きさを調べずにlz圧縮を展開する() {
    let mut data = builder::lz(b"abcA");
    data.push(1);
    assert_eq!(dxa_decode(&data).unwrap(), b"abcA");
    assert_corrupted(dxa_decode(&data[..3]));
    assert_corrupted(dxa_decode(&data[..8]));
    assert_corrupted(dxa_decode(&data[..12]));
    // ありえない大きさは確保しない。
    data[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_corrupted(dxa_decode(&data));
}

#[test]
fn 原典で作った書庫を読む() {
    for (data, key_string) in [
        (DEFAULT_KEY, KeyString::default()),
        (SECRET_KEY, key(b"secret key")),
        (SHORT_KEY, key(b"k")),
    ] {
        let archive = open(data, &key_string).unwrap();
        for (path, expected) in original_files() {
            assert_file(&archive, path, &expected);
        }
    }
}

#[test]
fn すべての圧縮方法と鍵の組み合わせを読む() {
    let long: Vec<u8> = (0..5000_u32).map(|index| (index % 253) as u8).collect();
    for key_string in [None, Some(&b"key!"[..]), Some(b"")] {
        for press_table in [false, true] {
            // 0は、圧縮する前後の部分がないことを表す。
            for huffman_kilobytes in [0, 1, 2, 3, 0xff] {
                let mut builder = Builder {
                    key: key_string,
                    press_table,
                    huffman_kilobytes,
                    ..Default::default()
                };
                let mut expected = vec![];
                for (path, lz, huffman) in [
                    ("d/raw", false, false),
                    ("d/lz", true, false),
                    ("d/huffman", false, true),
                    ("d/both", true, true),
                ] {
                    // 2つの1KiBの境目の前後を含む。
                    for (suffix, size) in [("0", 0), ("1", 1), ("2048", 2048), ("2049", 2049)]
                        .into_iter()
                        .chain([("5000", 5000)])
                    {
                        let path: &'static str = format!("{path}/{suffix}").leak();
                        builder = builder.file(path, &long[..size]).press(lz, huffman);
                        expected.push((path, size));
                    }
                }
                let key_string = key(key_string.unwrap_or(b"unused"));
                let archive = open(builder.build(), &key_string).unwrap();
                for (path, size) in expected {
                    assert_file(&archive, path, &long[..size]);
                }
            }
        }
    }
}

#[test]
fn 圧縮していないファイルを途中から読む() {
    let expected = text(100);
    let archive = open(SECRET_KEY, &key(b"secret key")).unwrap();
    let mut stream = archive.open(Path::new("a.txt")).unwrap().unwrap();
    assert_eq!(stream.seek(SeekFrom::End(0)).unwrap(), 100);
    assert_eq!(stream.read(&mut [0; 4]).unwrap(), 0);
    for start in 0..100 {
        assert_eq!(stream.seek(SeekFrom::Start(start)).unwrap(), start);
        let mut data = [0; 5];
        let length = stream.read(&mut data).unwrap();
        assert_eq!(length, 5.min(100 - start as usize));
        assert_eq!(data[..length], expected[start as usize..][..length]);
        assert_eq!(stream.stream_position().unwrap(), start + length as u64);
    }
    assert_eq!(stream.seek(SeekFrom::End(-3)).unwrap(), 97);
    assert_eq!(stream.seek(SeekFrom::Current(-7)).unwrap(), 90);
    for position in [
        SeekFrom::Current(-91),
        SeekFrom::End(-101),
        SeekFrom::Start(u64::MAX),
    ] {
        let error = stream.seek(position).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{position:?}");
    }
    let mut rest = vec![];
    stream.read_to_end(&mut rest).unwrap();
    assert_eq!(rest, expected[90..]);
    // 標準のファイルと同じく、終端より後に移動でき、読むと0バイトになる。
    assert_eq!(stream.seek(SeekFrom::End(5)).unwrap(), 105);
    assert_eq!(stream.read(&mut [0; 4]).unwrap(), 0);
}

#[test]
fn 書庫の中のパスを解釈する() {
    let archive = Builder::default()
        .file("top.txt", "top")
        .file("Data/a.txt", "a")
        .file("Data/Deep/b.txt", "b")
        .file("Data/same", "file")
        .file("same/c.txt", "c")
        .build();
    let archive = open(archive, &KeyString::default()).unwrap();
    for (path, expected) in [
        ("TOP.TXT", "top"),
        ("/top.txt", "top"),
        ("./data/A.txt", "a"),
        ("data/deep/B.TXT", "b"),
        ("data/deep/../a.txt", "a"),
        ("../../top.txt", "top"),
        ("Data/same", "file"),
        ("same/c.txt", "c"),
    ] {
        assert_file(&archive, path, expected.as_bytes());
        assert!(archive.contains(Path::new(path)).unwrap(), "{path}");
    }
    for path in [
        "",
        "/",
        "Data",
        "same",
        "top",
        "top.txt2",
        "a.txt",
        "none/a.txt",
        "top.txt/a.txt",
        "Data/😀",
    ] {
        assert!(read(&archive, path).unwrap().is_none(), "{path}");
        assert!(!archive.contains(Path::new(path)).unwrap(), "{path}");
    }
}

#[test]
fn 名前の文字コードごとに読む() {
    use CharCodeFormat::*;
    for (code_page, format, name) in [
        (932, ShiftJis, "表示A.txt"),
        // 記録のない書庫は、Shift_JISとみなす。
        (0, ShiftJis, "ソa"),
        (936, Gb2312, "汉字a"),
        (949, Uhc, "한글a"),
        (950, Big5, "漢字功a"),
        (1200, Utf16Le, "絵😀a"),
        (1201, Utf16Be, "絵😀a"),
        (1252, Windows1252, "éa€"),
        (32764, Iso8859_15, "éa€"),
        (32766, Utf32Le, "絵😀a"),
        (32767, Utf32Be, "絵😀a"),
        (65001, Utf8, "絵😀a"),
        // 短い鍵文字列では、名前の途中のヌル文字が鍵に影響する。
        (1200, Utf16Le, "a"),
        (1201, Utf16Be, "a"),
        (32766, Utf32Le, "a"),
    ] {
        for key_string in [&b""[..], b"k", b"long key"] {
            let path: &'static str = format!("フォルダ/{name}").leak();
            let path = match format {
                ShiftJis | Utf16Le | Utf16Be | Utf32Le | Utf32Be | Utf8 => path,
                _ => name,
            };
            let archive = Builder {
                key: Some(key_string),
                code_page,
                format,
                ..Default::default()
            }
            .file(path, "content")
            .build();
            let archive = open(archive, &key(key_string)).unwrap();
            assert_file(&archive, path, b"content");
            let pattern = path.replace(name, "*");
            assert_eq!(find_names(&archive, &pattern), [name]);
        }
    }
}

#[test]
fn 長いパスのファイルを読む() {
    // 名前をすべてつなぐと、鍵に使う長さの上限を超える。
    let folder = "x".repeat(250);
    let path: &'static str = format!("{}y", format!("{folder}/").repeat(9)).leak();
    let archive = Builder {
        key: Some(b"key!"),
        ..Default::default()
    }
    .file(path, "deep")
    .build();
    assert_file(&open(archive, &key(b"key!")).unwrap(), path, b"deep");
}

#[test]
fn 書庫の中を検索する() {
    let archive = open(SECRET_KEY, &key(b"secret key")).unwrap();
    assert_eq!(
        find_names(&archive, "*"),
        ["a.txt", "Lz.txt", "huff.bin", "Sub"]
    );
    assert_eq!(find_names(&archive, "*.TXT"), ["a.txt", "Lz.txt"]);
    assert_eq!(
        find_names(&archive, "sub/*"),
        ["edge.bin", "both.bin", "empty", "表示"]
    );
    assert_eq!(find_names(&archive, "sub/表示/?X.dat"), ["ソx.dat"]);
    assert!(find_names(&archive, "none*").is_empty());
    assert!(find(&archive, "none/*").is_none());
    assert!(find(&archive, "a.txt/*").is_none());
    assert!(find(&archive, "").is_none());

    // 原典の書庫を作るときに指定した日時。
    let time = |ticks: u64| {
        let since_1601 = Duration::from_nanos(ticks % 10_000_000 * 100);
        let seconds = ticks / 10_000_000 - 11_644_473_600;
        Some(UNIX_EPOCH + Duration::from_secs(seconds) + since_1601)
    };
    assert_eq!(
        find(&archive, "L*").unwrap(),
        [FileInfo {
            name: "Lz.txt".into(),
            is_dir: false,
            size: 3000,
            creation_time: time(0x01d0_0000_0000_0002),
            last_write_time: None,
        }]
    );
    assert_eq!(
        find(&archive, "S*").unwrap(),
        [FileInfo {
            name: "Sub".into(),
            is_dir: true,
            size: 0,
            creation_time: time(0x01d0_0000_0000_0004),
            last_write_time: time(0x01d1_0000_0000_0004),
        }]
    );
}

#[test]
fn ワイルドカードを照合する() {
    for (pattern, name, expected) in [
        ("*", "", true),
        ("", "", true),
        ("", "a", false),
        ("a", "", false),
        ("?", "あ", true),
        ("?", "", false),
        ("?", "ab", false),
        ("A?c", "abC", true),
        ("a*c", "abcbc", true),
        ("a*c", "abcb", false),
        ("*a.txt", "aXa.txt", true),
        ("*ab", "aab", true),
        ("*a*b*", "xaxxbx", true),
        ("*a*b", "xbxa", false),
        ("**", "a", true),
        ("a**", "a", true),
        ("*.*", "a", true),
        ("*.*", "a.b", true),
        ("a.*", "a", true),
        ("a.*", "b", false),
        ("a.*", "ab", false),
        ("*.txt", "txt", false),
        ("a.*.b", "a.b", false),
        ("é", "É", false),
    ] {
        assert_eq!(
            pattern::matches(pattern, name),
            expected,
            "{pattern} {name}"
        );
    }
}

#[test]
fn 書庫でないデータと対応しない版を区別する() {
    let valid = Builder::default().file("a", "a").build();
    let open = |data: &[u8]| open(data, &KeyString::default());
    for data in [&b""[..], b"D", b"DX", b"DX\x08", b"XD\x08\0", &[0; 100]] {
        assert_eq!(archive_error(open(data)), ArchiveError::InvalidSignature);
    }
    for version in [0, 7, 9, 0x0108] {
        let mut data = valid.clone();
        data[2..4].copy_from_slice(&u16::to_le_bytes(version));
        assert_eq!(
            archive_error(open(&data)),
            ArchiveError::UnsupportedVersion { version }
        );
        // 版が違えば、ヘッダーの残りの形も違うため、先に版を調べる。
        assert_eq!(
            archive_error(open(&data[..4])),
            ArchiveError::UnsupportedVersion { version }
        );
    }
    assert!(open(&valid).is_ok());
}

#[test]
fn 違う鍵文字列をエラーにする() {
    for (data, wrong) in [
        (DEFAULT_KEY, key(b"secret key")),
        (SECRET_KEY, KeyString::default()),
        (SECRET_KEY, key(b"Secret key")),
        (SHORT_KEY, key(b"K")),
    ] {
        assert_corrupted(open(data, &wrong));
    }
}

/// 書庫のすべてのファイルを読み、すべてのフォルダーを検索する。失敗してもよい。
fn visit(data: &[u8], paths: &[&str], key_string: &KeyString) {
    let Ok(archive) = open(data, key_string) else {
        return;
    };
    for path in paths {
        let _ = read(&archive, path);
        let _ = archive.contains(Path::new(path));
        let pattern = Path::new(path).with_file_name("*");
        if let Ok(Some(files)) = archive.find(&pattern) {
            files.for_each(drop);
        }
    }
}

#[test]
fn 壊れた書庫でpanicしない() {
    let paths = ["raw", "d/lz", "d/both", "d/huffman"];
    for press_table in [false, true] {
        let data = Builder {
            press_table,
            ..Default::default()
        }
        .file("raw", "0123456789")
        .file("d/lz", "0123456789")
        .press(true, false)
        .file("d/both", "0123456789")
        .press(true, true)
        .file("d/huffman", "0123456789")
        .press(false, true)
        .build();
        let key_string = KeyString::default();
        for end in 0..data.len() {
            visit(&data[..end], &paths, &key_string);
        }
        for index in 0..data.len() {
            for value in [0, 0xff, data[index] ^ 0x10] {
                let mut broken = data.clone();
                broken[index] = value;
                visit(&broken, &paths, &key_string);
            }
        }
    }
}

/// 8バイトの値`from`を、すべて`to`に書き換える。
fn replace_word(data: &mut [u8], from: u64, to: u64) {
    let mut count = 0;
    for index in 0..data.len() - 7 {
        if data[index..index + 8] == from.to_le_bytes() {
            data[index..index + 8].copy_from_slice(&to.to_le_bytes());
            count += 1;
        }
    }
    assert_eq!(count, 1, "{from}");
}

#[test]
fn 書庫の範囲を超えるファイルをエラーにする() {
    // `a`の大きさは1003、位置は503で、どちらの値もほかに現れない。
    let data = Builder::default()
        .file("c", vec![7; 501])
        .file("b", "bb")
        .file("a", vec![7; 1003])
        .build();
    let end = data.len() as u64;
    for (from, values) in [
        (1003, [end - 64 - 503 + 1, 1 << 40, u64::MAX]),
        (503, [end - 64 - 1003 + 1, u64::MAX - 64, u64::MAX]),
    ] {
        for to in values {
            let mut broken = data.clone();
            replace_word(&mut broken, from, to);
            let archive = open(broken, &KeyString::default()).unwrap();
            assert_corrupted(read(&archive, "a"));
            assert_file(&archive, "b", b"bb");
        }
    }
    // ちょうど書庫の終わりまでなら読める。
    let mut last = data;
    replace_word(&mut last, 1003, end - 64 - 503);
    let archive = open(last, &KeyString::default()).unwrap();
    assert_eq!(
        read(&archive, "a").unwrap().unwrap().len() as u64,
        end - 64 - 503
    );
}

#[test]
fn 圧縮したファイルの大きさの矛盾をエラーにする() {
    // 前後の1KiBずつをハフマン圧縮し、間を残す。
    let data = Builder {
        huffman_kilobytes: 1,
        ..Default::default()
    }
    .file("a", vec![7; 3001])
    .press(true, true)
    .build();
    let huffman_size = builder::huffman(&[7; 2048]).len() as u64;
    let archive = open(data.clone(), &KeyString::default()).unwrap();
    assert_file(&archive, "a", &[7; 3001]);
    // 元の大きさ、LZ圧縮後の大きさ、ハフマン圧縮後の大きさ。
    // 圧縮後の大きさが少しだけ大きいときは、余分なデータと区別できない。
    for (from, larger) in [(3001, 3002), (3010, 4096), (huffman_size, 8192)] {
        for to in [0, 1, from - 1, larger, 1 << 40, u64::MAX - 1] {
            let mut broken = data.clone();
            replace_word(&mut broken, from, to);
            let archive = open(broken, &KeyString::default()).unwrap();
            let result = read(&archive, "a");
            assert!(result.is_err(), "{from}を{to}に変えた");
            assert_corrupted(result);
        }
    }
}

#[test]
fn 循環するフォルダーをたどっても終わる() {
    let data = Builder::default().file("d/a", "a").build();
    // フォルダー`d`の情報の位置を、最上位のフォルダーに変える。
    let entry = data
        .windows(16)
        .position(|bytes| bytes[..8] == 32_u64.to_le_bytes() && bytes[8..] == [0; 8])
        .unwrap();
    let mut data = data;
    data[entry..entry + 8].fill(0);
    let archive = open(data, &KeyString::default()).unwrap();
    assert_eq!(find_names(&archive, "d/d/d/*"), ["d"]);
    assert!(read(&archive, "d/d/a").unwrap().is_none());
}

#[test]
fn 最上位のフォルダーの情報を確かめる() {
    let data = Builder::default().file("a", "a").build();
    // 最上位のフォルダーの情報は、書庫の最後の32バイト。
    let root = data.len() - 32;
    for (offset, value) in [
        // 親がある。
        (8, 0),
        // ファイルの数と位置が、情報テーブルの範囲を超える。
        (16, 1000),
        (16, NONE),
        // 大きさの計算であふれて、0になる。
        (16, 1 << 61),
        (24, 1 << 20),
        (24, NONE),
    ] {
        let mut broken = data.clone();
        broken[root + offset..][..8].copy_from_slice(&u64::to_le_bytes(value));
        assert_corrupted(open(broken, &KeyString::default()));
    }
}

#[test]
fn 名前の終わりを確かめる() {
    // 1つの名前は、長さ、検査値、`ABC`、`abc`と、それぞれの終端の文字。
    let data = Builder::default().file("abc", "x").build();
    let end = |name: &[u8]| data.windows(4).position(|bytes| bytes == name).unwrap() + 3;
    // 大文字の名前は、元の名前の始まりまでに終わらなければ、どの名前とも一致しない。
    let mut broken = data.clone();
    broken[end(b"ABC\0")] = b'D';
    let archive = open(broken, &KeyString::default()).unwrap();
    for path in ["abc", "abcd"] {
        assert!(read(&archive, path).unwrap().is_none(), "{path}");
    }
    // 元の名前まで続けて比べない。
    let mut broken = data.clone();
    broken[end(b"ABC\0")] = b'D';
    let original = end(b"abc\0");
    broken[original - 3..original].copy_from_slice(b"ABC");
    let archive = open(broken, &KeyString::default()).unwrap();
    assert!(read(&archive, "abcdabc").unwrap().is_none());
    let mut broken = data.clone();
    broken[end(b"abc\0")] = b'd';
    let archive = open(broken, &KeyString::default()).unwrap();
    assert_file(&archive, "abc", b"x");
    let mut files = archive.find(Path::new("*")).unwrap().unwrap();
    assert_corrupted(files.next().unwrap());

    // 名前の一部や、余白のヌル文字を含めた名前とは一致しない。
    let data = Builder::default().file("ab", "x").build();
    let archive = open(data, &KeyString::default()).unwrap();
    assert_file(&archive, "ab", b"x");
    assert!(read(&archive, "a").unwrap().is_none());
    assert!(read(&archive, "ab\0").unwrap().is_none());

    // 2バイトや4バイトの単位では、文字の一部のヌルを終わりとみなさない。`一`は、下位のバイトが0になる。
    for (code_page, format, name, part) in [
        (1200, CharCodeFormat::Utf16Le, "第一", "第"),
        (1201, CharCodeFormat::Utf16Be, "ab", "a"),
        (32766, CharCodeFormat::Utf32Le, "第一", "第"),
        (32767, CharCodeFormat::Utf32Be, "ab", "a"),
    ] {
        let builder = Builder {
            code_page,
            format,
            ..Default::default()
        };
        let data = builder.file(name, "x").build();
        let archive = open(data, &KeyString::default()).unwrap();
        assert_file(&archive, name, b"x");
        assert!(read(&archive, part).unwrap().is_none(), "{format:?}");
    }
}

#[test]
fn 長い名前のファイルを読んで検索する() {
    let names: [&'static str; 3] = [
        "a".repeat(3000).leak(),
        "b".repeat(3000).leak(),
        // `.`で始まる名前も使える。
        ".c",
    ];
    let data = names.iter().fold(Builder::default(), |builder, name| {
        builder.file(name, name.as_bytes())
    });
    let archive = open(data.build(), &KeyString::default()).unwrap();
    for name in names {
        assert_file(&archive, name, name.as_bytes());
    }
    assert_eq!(find_names(&archive, "*"), names);
}

#[test]
fn 情報テーブルの外の名前をエラーにする() {
    let mut data = Builder::default().file("a", "x").build();
    // 名前`a`は、最上位のフォルダーの名前の12バイトの後にある。
    replace_word(&mut data, 12, 1 << 40);
    let archive = open(data, &KeyString::default()).unwrap();
    assert_corrupted(read(&archive, "a"));
    assert_corrupted(archive.find(Path::new("*")).map(drop));
}

#[test]
fn フォルダーの外を指す名前をエラーにする() {
    let data = Builder::default().file("ab", "x").build();
    let name = data.windows(3).position(|bytes| bytes == b"ab\0").unwrap();
    for replaced in [b"..", b".\0", b"\0\0", b"/a", b"a\\", b"c:"] {
        let mut broken = data.clone();
        broken[name..name + 2].copy_from_slice(replaced);
        let archive = open(broken, &KeyString::default()).unwrap();
        let mut files = archive.find(Path::new("*")).unwrap().unwrap();
        assert_corrupted(files.next().unwrap());
    }
}

#[test]
fn 重なった名前で検索結果を大きくしない() {
    // 2つのファイルが同じ名前を指しても、情報テーブルに収まる大きさなら読める。
    let build = |length: usize, count: usize| {
        let mut builder = Builder::default().file("x".repeat(length).leak(), "");
        for _ in 1..count {
            builder = builder.file("y", "");
        }
        let mut data = builder.build();
        // 名前`y`の位置を、すべて長い名前の位置に変える。最上位のフォルダーの名前は12バイトを使う。
        let long = 12_u64;
        let first = long + 4 + ((length as u64 + 4) / 4 * 4) * 2;
        for index in 0..count as u64 - 1 {
            replace_word(&mut data, first + index * 12, long);
        }
        open(data, &KeyString::default()).unwrap()
    };
    let archive = build(1000, 2);
    assert_corrupted(archive.find(Path::new("*")).map(drop));
    // 名前を指定して開くだけなら、メモリを使わないため読める。
    assert!(read(&archive, &"x".repeat(1000)).unwrap().is_some());
    let archive = build(40, 2);
    assert_eq!(find_names(&archive, "*").len(), 2);
}

#[test]
fn 途中で切れた情報テーブルをエラーにする() {
    let data = Builder::default().file("a", "a").build();
    let archive = &data[..data.len() - 1];
    assert_corrupted(open(archive, &KeyString::default()));
    // 書庫より大きい情報テーブルのために、メモリを確保しない。
    let mut broken = data;
    broken[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_corrupted(open(broken, &KeyString::default()));
}

#[test]
fn ハフマン圧縮だけのファイルの大きさの矛盾をエラーにする() {
    let build = |size: u64| {
        let mut data = Builder::default()
            .file("a", vec![7; 1003])
            .press(false, true)
            .build();
        // 圧縮したデータの中にも、元の大きさがビット列として記録されている。
        replace_word(&mut data, 1003, size);
        open(data, &KeyString::default()).unwrap()
    };
    assert_file(&build(1003), "a", &[7; 1003]);
    for size in [0, 1002, 1004] {
        assert_corrupted(read(&build(size), "a"));
    }
}

#[test]
fn ほかの属性の付いたフォルダーをたどる() {
    let mut data = Builder::default().file("d/a", "x").build();
    // フォルダー`d`の、属性、3つの日時、情報の位置。最上位のフォルダーとは、位置が異なる。
    let folder: Vec<u8> = [0x10, 0, 0, 0, 32_u64]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    let position = data
        .windows(folder.len())
        .position(|bytes| bytes == folder)
        .unwrap();
    // 読み取り専用。
    data[position] = 0x11;
    let archive = open(data, &KeyString::default()).unwrap();
    assert_file(&archive, "d/a", b"x");
    assert!(find(&archive, "d").unwrap()[0].is_dir);
}

#[test]
fn データの始まりの位置をヘッダーから読む() {
    // 書庫の64バイト目からのデータを、ヘッダーの後に4バイトの余白があるものとして読む。
    let mut data = Builder::default().file("a", "0123456789").build();
    replace_word(&mut data, 64, 68);
    replace_word(&mut data, 10, 6);
    let archive = open(data, &KeyString::default()).unwrap();
    assert_file(&archive, "a", b"456789");
}

#[test]
fn 確保できない大きさをエラーにする() {
    for size in [u64::MAX, i64::MAX as u64] {
        let error = new_vec(size).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::OutOfMemory);
    }
}
