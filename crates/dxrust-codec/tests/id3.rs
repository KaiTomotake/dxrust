//! ID3のタグの試験。データは、ID3v1.1、ID3v2.2、2.3、2.4の仕様から組み立てる。

use std::io::{self, Cursor, Read, Seek, SeekFrom, Write as _};

use dxrust_codec::id3::{Mp3TagInfo, read_tag};
use flate2::{Compression, write::ZlibEncoder};

const LATIN1: u8 = 0;
const UTF16: u8 = 1;
const UTF16_BE: u8 = 2;
const UTF8: u8 = 3;

fn read(bytes: &[u8]) -> Option<Mp3TagInfo> {
    read_tag(Cursor::new(bytes)).unwrap()
}

fn some(text: &str) -> Option<String> {
    Some(text.to_owned())
}

/// 右側を0で埋めた、ID3v1の項目。
fn v1(
    title: &[u8],
    artist: &[u8],
    album: &[u8],
    year: &[u8],
    comment: &[u8],
    genre: u8,
) -> Vec<u8> {
    let mut tag = b"TAG".to_vec();
    for (field, len) in [
        (title, 30),
        (artist, 30),
        (album, 30),
        (year, 4),
        (comment, 30),
    ] {
        let end = tag.len() + len;
        tag.extend(field);
        assert!(tag.len() <= end);
        tag.resize(end, 0);
    }
    tag.push(genre);
    assert_eq!(tag.len(), 128);
    tag
}

/// 1バイトに7ビットずつ入れた数。
fn syncsafe(size: usize) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| (size >> shift & 0x7F) as u8)
}

fn tag(version: u8, flags: u8, body: &[u8]) -> Vec<u8> {
    [
        b"ID3",
        &[version, 0, flags][..],
        &syncsafe(body.len()),
        body,
    ]
    .concat()
}

/// ID3v2.3か2.4のフレーム。
fn frame_with(version: u8, id: &[u8; 4], format: u8, body: &[u8]) -> Vec<u8> {
    let size = if version == 4 {
        syncsafe(body.len())
    } else {
        (body.len() as u32).to_be_bytes()
    };
    [id, &size[..], &[0, format], body].concat()
}

fn frame(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    frame_with(3, id, 0, body)
}

fn text(encoding: u8, bytes: &[u8]) -> Vec<u8> {
    [&[encoding], bytes].concat()
}

fn utf16(text: &str, big_endian: bool) -> Vec<u8> {
    text.encode_utf16()
        .flat_map(|unit| {
            if big_endian {
                unit.to_be_bytes()
            } else {
                unit.to_le_bytes()
            }
        })
        .collect()
}

fn title_of(bytes: &[u8]) -> Option<String> {
    read(bytes).unwrap().title
}

#[test]
fn id3v1を読む() {
    // Shift_JISの「曲」「音」
    let tag = v1(
        &[0x8B, 0xC8],
        &[0x89, 0xB9],
        b"Album",
        b"1999",
        b"Comment",
        17,
    );
    let expected = {
        let mut info = Mp3TagInfo::default();
        info.title = some("曲");
        info.artist = some("音");
        info.album = some("Album");
        info.year = some("1999");
        info.comment = some("Comment");
        info.genre = some("Rock");
        info
    };
    assert_eq!(read(&tag), Some(expected.clone()));
    assert_eq!(read(&[&[0xFF; 300][..], &tag].concat()), Some(expected));
    // 識別子が違うか、最後の128バイトにない。
    let mut broken = tag.clone();
    broken[2] = b'g';
    assert_eq!(read(&broken), None);
    assert_eq!(read(&[&tag[..], &[0]].concat()), None);
    assert_eq!(read(&tag[1..]), None);
    assert_eq!(read(b""), None);
}

#[test]
fn id3v1の項目の境界を守る() {
    let full = |byte: u8, len: usize| vec![byte; len];
    let tag = v1(
        &full(b'a', 30),
        &full(b'b', 30),
        &full(b'c', 30),
        b"2001",
        &full(b'd', 30),
        0,
    );
    let info = read(&tag).unwrap();
    assert_eq!(info.title, some(&"a".repeat(30)));
    assert_eq!(info.artist, some(&"b".repeat(30)));
    assert_eq!(info.album, some(&"c".repeat(30)));
    assert_eq!(info.year, some("2001"));
    assert_eq!(info.comment, some(&"d".repeat(30)));
    assert_eq!((info.track, info.genre), (None, some("Blues")));

    // 0の後ろと、最後の空白は使わない。空の項目は、ないものとする。
    let info = read(&v1(b"a\0b", b" a b  ", b"  ", b"", b"", 126)).unwrap();
    assert_eq!((info.title, info.artist), (some("a"), some(" a b")));
    assert_eq!((info.album, info.year, info.comment), (None, None, None));
    assert_eq!(info.genre, None);
    for (number, name) in [(79, "Hard Rock"), (80, "Folk"), (125, "Dance Hall")] {
        let info = read(&v1(b"", b"", b"", b"", b"", number)).unwrap();
        assert_eq!(info.genre, some(name));
    }
}

#[test]
fn id3v1_1のトラック番号を読む() {
    let with_end = |a, b| {
        let comment = [&[b'x'; 28][..], &[a, b]].concat();
        let info = read(&v1(b"", b"", b"", b"", &comment, 255)).unwrap();
        (info.comment, info.track)
    };
    assert_eq!(with_end(0, 7), (some(&"x".repeat(28)), some("7")));
    assert_eq!(with_end(0, 255), (some(&"x".repeat(28)), some("255")));
    assert_eq!(with_end(0, 0), (some(&"x".repeat(28)), None));
    assert_eq!(with_end(b'y', 0), (some(&("x".repeat(28) + "y")), None));
    assert_eq!(with_end(b'y', b'z'), (some(&("x".repeat(28) + "yz")), None));
}

#[test]
fn 文字の途中で切れたid3v1の文字列を読む() {
    // 29バイト目までが文字で、30バイト目は、2バイトの文字の前半になる。
    let mut title = vec![b'a'];
    title.extend([0x8B, 0xC8].repeat(14));
    title.push(0x8B);
    let info = read(&v1(&title, b"", b"", b"", b"", 0)).unwrap();
    assert_eq!(info.title, some(&("a".to_owned() + &"曲".repeat(14))));
    // Shift_JISではない文字列は、ISO-8859-1とみなす。
    let info = read(&v1(b"\xFF\xE9t\xE9", b"\xFF", b"", b"", b"", 0)).unwrap();
    assert_eq!(info.title, some("ÿété"));
}

#[test]
fn 版ごとのフレームを読む() {
    let expected = {
        let mut info = Mp3TagInfo::default();
        info.title = some("Title");
        info.artist = some("Artist");
        info.album = some("Album");
        info.year = some("2004");
        info.comment = some("Comment");
        info.track = some("3/12");
        info.genre = some("Rock");
        info.picture = Some(b"image".to_vec());
        info
    };
    let latin1 = |text: &[u8]| [&[LATIN1], text].concat();

    let v2_2 =
        |id: &[u8; 3], body: &[u8]| [id, &(body.len() as u32).to_be_bytes()[1..], body].concat();
    let body = [
        v2_2(b"TT2", &latin1(b"Title")),
        v2_2(b"TP1", &latin1(b"Artist")),
        v2_2(b"TAL", &latin1(b"Album")),
        v2_2(b"TYE", &latin1(b"2004")),
        v2_2(b"COM", &latin1(b"eng\0Comment")),
        v2_2(b"TRK", &latin1(b"3/12")),
        v2_2(b"TCO", &latin1(b"(17)")),
        v2_2(b"PIC", &latin1(b"JPG\x03Desc\0image")),
        v2_2(b"XXX", b"unknown"),
    ]
    .concat();
    assert_eq!(read(&tag(2, 0, &body)), Some(expected.clone()));

    for (version, year_id, year) in [
        (3, b"TYER", &b"2004"[..]),
        (4, b"TYER", b"2004"),
        (4, b"TDRC", b"2004"),
        (4, b"TDRC", b"2004-05-06T07:08:09"),
    ] {
        let frame = |id, body: &[u8]| frame_with(version, id, 0, &latin1(body));
        let body = [
            frame(b"TIT2", b"Title"),
            frame(b"TPE1", b"Artist"),
            frame(b"TALB", b"Album"),
            frame(year_id, year),
            frame(b"COMM", b"eng\0Comment"),
            frame(b"TRCK", b"3/12"),
            frame(b"TCON", b"17"),
            frame(b"APIC", b"image/png\0\x03Desc\0image"),
            frame(b"XXXX", b"unknown"),
            vec![0; 30],
        ]
        .concat();
        let bytes = tag(version, 0, &body);
        assert_eq!(read(&bytes), Some(expected.clone()), "{version}");
        // 後ろに音のデータが続いても、変わらない。
        assert_eq!(
            read(&[bytes, vec![0xFF; 500]].concat()),
            Some(expected.clone())
        );
    }
}

#[test]
fn 大きなフレームの長さを読む() {
    // 128以上の長さは、7ビットずつ書く版と、8ビットずつ書く版で、表し方が異なる。
    for len in [127, 128, 300, 20_000] {
        let title = "a".repeat(len);
        for version in [3, 4] {
            let title_frame = frame_with(version, b"TIT2", 0, &text(0, title.as_bytes()));
            let artist = frame_with(version, b"TPE1", 0, &text(0, b"b"));
            let info = read(&tag(version, 0, &[title_frame, artist].concat())).unwrap();
            assert_eq!(info.title, Some(title.clone()), "{version}");
            assert_eq!(info.artist, some("b"), "{version}");
        }
    }
}

#[test]
fn 文字コードごとに読む() {
    let text_of =
        |encoding, bytes: &[u8]| title_of(&tag(3, 0, &frame(b"TIT2", &text(encoding, bytes))));
    let le = [&[0xFF, 0xFE][..], &utf16("曲𠮷", false)].concat();
    let be = [&[0xFE, 0xFF][..], &utf16("曲𠮷", true)].concat();
    for (encoding, bytes, expected) in [
        (LATIN1, &b"\xE9a"[..], some("éa")),
        (LATIN1, b"a\0b", some("a")),
        (UTF16, &le, some("曲𠮷")),
        (UTF16, &be, some("曲𠮷")),
        // BOMがないものは、リトルエンディアンとみなす。
        (UTF16, &le[2..], some("曲𠮷")),
        (UTF16, &[&le[..], &[0, 0, 0x41, 0]].concat(), some("曲𠮷")),
        // 上位か下位だけが0の文字は、終端ではない。
        (UTF16_BE, &utf16("aĀb", true), some("aĀb")),
        (UTF16_BE, &be[2..], some("曲𠮷")),
        (UTF16_BE, &[0, 0x41, 0x30], some("A")),
        (UTF16_BE, &[0xD8, 0, 0, 0x41], some("\u{FFFD}A")),
        (UTF8, "曲".as_bytes(), some("曲")),
        (UTF8, b"a\xFFb\0c", some("a\u{FFFD}b")),
        (4, b"a", None),
        (LATIN1, b"", None),
        (UTF16, &[0xFF, 0xFE], None),
    ] {
        assert_eq!(text_of(encoding, bytes), expected, "{encoding} {bytes:?}");
    }
    // 文字コードの値もない。
    assert_eq!(title_of(&tag(3, 0, &frame(b"TIT2", b""))), None);
}

#[test]
fn ジャンルの番号を名前にする() {
    for (genre, expected) in [
        ("0", "Blues"),
        ("17", "Rock"),
        ("30", "Fusion"),
        ("31", "Trance"),
        ("79", "Hard Rock"),
        ("80", "Folk"),
        ("(125)", "Dance Hall"),
        ("(126)", "(126)"),
        ("(4)Eurodisco", "(4)Eurodisco"),
        ("(17", "(17"),
        ("+1", "+1"),
        ("()", "()"),
        ("99999999999999999999999", "99999999999999999999999"),
        ("Rock", "Rock"),
    ] {
        let bytes = tag(3, 0, &frame(b"TCON", &text(LATIN1, genre.as_bytes())));
        assert_eq!(read(&bytes).unwrap().genre, some(expected));
    }
}

#[test]
fn id3v1の情報で補う() {
    let comment = [&b"c1"[..], &[0; 27], &[5]].concat();
    let v1_tag = v1(b"t1", b"a1", b"b1", b"2001", &comment, 1);
    let from_v1 = read(&v1_tag).unwrap();
    // 空の文字列では、置き換えない。
    let v2 = tag(
        3,
        0,
        &[
            frame(b"TIT2", &text(LATIN1, b"t2")),
            frame(b"TPE1", &text(LATIN1, b"")),
        ]
        .concat(),
    );
    let mut expected = from_v1.clone();
    expected.title = some("t2");
    assert_eq!(from_v1.track, some("5"));
    assert_eq!(read(&[v2, v1_tag.clone()].concat()), Some(expected));

    let all = [
        frame(b"TIT2", &text(LATIN1, b"t2")),
        frame(b"TPE1", &text(LATIN1, b"a2")),
        frame(b"TALB", &text(LATIN1, b"b2")),
        frame(b"TYER", &text(LATIN1, b"2002")),
        frame(b"COMM", &text(LATIN1, b"eng\0c2")),
        frame(b"TRCK", &text(LATIN1, b"6")),
        frame(b"TCON", &text(LATIN1, b"2")),
        frame(b"APIC", &text(LATIN1, b"\0\0\0i")),
    ]
    .concat();
    let v2 = tag(3, 0, &all);
    assert_eq!(read(&[v2.clone(), v1_tag].concat()), read(&v2));
    // 中身のないタグも、タグがあるものとする。
    assert_eq!(read(&tag(3, 0, &[])), Some(Mp3TagInfo::default()));
}

#[test]
fn コメントを選ぶ() {
    let comment = |frames: &[&[u8]]| {
        let frames: Vec<_> = frames.iter().map(|body| frame(b"COMM", body)).collect();
        read(&tag(3, 0, &frames.concat())).unwrap().comment
    };
    let described = b"\0engiTunNORM\0 0001";
    assert_eq!(comment(&[described]), some(" 0001"));
    let plain = b"\0eng\0plain";
    let japanese = [
        &[UTF16],
        &b"jpn"[..],
        &[0xFF, 0xFE, 0, 0],
        &[0xFF, 0xFE],
        &utf16("日本", false),
    ]
    .concat();
    for frames in [
        [&described[..], plain, &japanese],
        [&japanese, plain, described],
        [plain, &japanese, described],
    ] {
        assert_eq!(comment(&frames), some("日本"));
    }
    assert_eq!(comment(&[described, plain]), some("plain"));
    assert_eq!(
        comment(&[plain, described, b"\0eng\0second"]),
        some("plain")
    );
    // 説明の付いた日本語のコメントより、説明のないものを選ぶ。
    assert_eq!(comment(&[b"\0jpnx\0a", plain]), some("plain"));
    assert_eq!(comment(&[b"\0JPN\0a", plain]), some("a"));
    for broken in [
        &b""[..],
        b"\0en",
        b"\0eng",
        b"\0engx",
        b"\0eng\0",
        b"\x09eng\0a",
    ] {
        assert_eq!(comment(&[broken]), None, "{broken:?}");
        assert_eq!(comment(&[broken, plain]), some("plain"));
    }
}

#[test]
fn 画像を選ぶ() {
    let picture = |frames: &[&[u8]]| {
        let frames: Vec<_> = frames.iter().map(|body| frame(b"APIC", body)).collect();
        read(&tag(3, 0, &frames.concat())).unwrap().picture
    };
    let icon = b"\0image/png\0\x01\0icon";
    let cover = b"\0image/jpeg\0\x03\0cover\0\xFF\0";
    let other_cover = b"\0image/jpeg\0\x03\0other";
    let expected = Some(b"cover\0\xFF\0".to_vec());
    assert_eq!(picture(&[icon]), Some(b"icon".to_vec()));
    assert_eq!(picture(&[icon, b"\0\0\x02\0x"]), Some(b"icon".to_vec()));
    assert_eq!(picture(&[icon, cover]), expected);
    assert_eq!(picture(&[cover, icon, other_cover]), expected);
    // 説明がUTF-16のもの。終端は2バイトになる。
    let body = [
        &[UTF16],
        &b"image/png\0\x03"[..],
        &[0xFF, 0xFE],
        &utf16("表", false),
        &[0, 0],
        b"\0abc",
    ]
    .concat();
    assert_eq!(picture(&[&body]), Some(b"\0abc".to_vec()));
    for broken in [
        &b""[..],
        b"\0",
        b"\0image/png",
        b"\0image/png\0",
        b"\0image/png\0\x03",
        b"\0image/png\0\x03\0",
        b"\x09image/png\0\x03\0x",
        // 画像ではなく、URL
        b"\0-->\0\x03\0http://localhost/a.png",
    ] {
        assert_eq!(picture(&[broken]), None, "{broken:?}");
    }
    let body = [&b"PIC\0\0\x05\0-->\x03"[..]].concat();
    assert_eq!(read(&tag(2, 0, &body)).unwrap().picture, None);
}

#[test]
fn 非同期化を戻す() {
    // 0xFFの後の0を取り除く。
    let stuffed = b"\0image/png\0\x03\0\xFF\0\xE0\xFF\0\0\xFF\0\xFF\0";
    let original = Some(b"\xFF\xE0\xFF\0\xFF\xFF".to_vec());
    let picture = |bytes: &[u8]| read(bytes).unwrap().picture;

    // ID3v2.3では、タグの全体が対象になる。フレームの大きさは、戻した後のもの。
    let mut body = frame(b"APIC", stuffed);
    body[7] -= 4;
    let bytes = tag(3, 0x80, &[body, frame(b"TIT2", b"\0t")].concat());
    assert_eq!(picture(&bytes), original);
    assert_eq!(title_of(&bytes), some("t"));

    // ID3v2.4では、フレームごとに対象になり、大きさは、戻す前のもの。
    for (header, format, expected) in [
        (0, 0x02, original.clone()),
        (0x80, 0, original.clone()),
        (0x80, 0x02, original),
        (0, 0, Some(stuffed[13..].to_vec())),
    ] {
        let body = [
            frame_with(4, b"APIC", format, stuffed),
            frame_with(4, b"TIT2", 0, b"\0t"),
        ];
        let bytes = tag(4, header, &body.concat());
        assert_eq!(picture(&bytes), expected);
        assert_eq!(title_of(&bytes), some("t"));
    }
}

#[test]
fn 拡張ヘッダーを読み飛ばす() {
    let title = |version| frame_with(version, b"TIT2", 0, b"\0t");
    // ID3v2.3の大きさは、それ自身を含まない。
    for size in [6, 10] {
        let extended = [&(size as u32).to_be_bytes()[..], &vec![1; size]].concat();
        assert_eq!(
            title_of(&tag(3, 0x40, &[extended, title(3)].concat())),
            some("t")
        );
    }
    // ID3v2.4の大きさは、それ自身を含む。
    for size in [6, 200] {
        let extended = [&syncsafe(size)[..], &vec![1; size - 4]].concat();
        assert_eq!(
            title_of(&tag(4, 0x40, &[extended, title(4)].concat())),
            some("t")
        );
    }
    for size in [[0xFF; 4], [0, 0, 1, 0]] {
        for version in [3, 4] {
            let body = [&size[..], &title(version)].concat();
            assert_eq!(title_of(&tag(version, 0x40, &body)), None);
        }
    }
    // ID3v2.2では、圧縮を表す。
    assert_eq!(title_of(&tag(2, 0x40, b"TT2\0\0\x02\0t")), None);
}

#[test]
fn フレームの形式の指定に従う() {
    let compress = |bytes: &[u8]| {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    };
    let plain = b"\0title";
    let packed = compress(plain);
    let title = |version, format, body: &[u8]| {
        // 読めないフレームがあっても、続きを読む。
        let frames = [
            frame_with(version, b"TIT2", format, body),
            frame_with(version, b"TPE1", 0, b"\0artist"),
        ];
        let info = read(&tag(version, 0, &frames.concat())).unwrap();
        assert_eq!(info.artist, some("artist"));
        info.title
    };
    let title_text = some("title");
    // ID3v2.3: 0x80は圧縮、0x40は暗号化、0x20はグループ
    assert_eq!(title(3, 0x20, &[b"G", &plain[..]].concat()), title_text);
    assert_eq!(
        title(3, 0x80, &[&[0, 0, 0, 6], &packed[..]].concat()),
        title_text
    );
    let grouped = [&[0, 0, 0, 6], &b"G"[..], &packed].concat();
    assert_eq!(title(3, 0xA0, &grouped), title_text);
    assert_eq!(title(3, 0x40, &[b"E", &plain[..]].concat()), None);
    assert_eq!(title(3, 0x80, &packed[..3]), None);
    assert_eq!(title(3, 0x20, b""), None);
    // ID3v2.4: 0x40はグループ、0x08は圧縮、0x04は暗号化、0x02は非同期化、0x01は長さ
    assert_eq!(title(4, 0x40, &[b"G", &plain[..]].concat()), title_text);
    assert_eq!(
        title(4, 0x01, &[&syncsafe(6), &plain[..]].concat()),
        title_text
    );
    assert_eq!(
        title(4, 0x09, &[&syncsafe(6), &packed[..]].concat()),
        title_text
    );
    assert_eq!(title(4, 0x08, &packed), title_text);
    let all = [b"G", &syncsafe(6)[..], &packed].concat();
    assert_eq!(title(4, 0x49, &all), title_text);
    assert_eq!(title(4, 0x04, &[b"E", &plain[..]].concat()), None);
    // 展開できないデータ
    assert_eq!(title(4, 0x08, b"broken"), None);
    assert_eq!(title(4, 0x01, &[0; 3]), None);
    // 展開した後の大きさは、書かれた値を超えない。
    let long = compress(&[b"\0", &[b'a'; 1000][..]].concat());
    let body = [&[0, 0, 0, 11], &long[..]].concat();
    assert_eq!(title(3, 0x80, &body), some(&"a".repeat(10)));
}

#[test]
fn 壊れたタグでpanicしない() {
    let frames = [
        frame(b"TIT2", b"\0title"),
        frame(b"COMM", b"\x01eng\xFF\xFEa\0\0\0\xFF\xFEb\0"),
        frame(b"APIC", b"\x01image/png\0\x03\xFF\xFEa\0\0\0image"),
    ]
    .concat();
    let whole = tag(3, 0, &frames);
    let info = read(&whole).unwrap();
    assert_eq!((info.title, info.comment), (some("title"), some("b")));
    assert_eq!(info.picture, Some(b"image".to_vec()));
    // 途中で終わるファイル。最後まで入っているフレームだけを読む。
    for len in 0..whole.len() {
        let info = read(&whole[..len]);
        assert_eq!(info.is_some(), len >= 10, "{len}");
        let has_title = info.is_some_and(|info| info.title.is_some());
        assert_eq!(has_title, len >= 10 + 10 + 6, "{len}");
    }
    // どのバイトを変えても、panicしない。
    for version in [2, 3, 4] {
        for at in 5..whole.len() {
            for value in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut bytes = whole.clone();
                bytes[3] = version;
                bytes[at] = value;
                read(&bytes);
            }
        }
    }
    // 対応しない版
    for version in [0, 1, 5, 255] {
        assert_eq!(read(&tag(version, 0, &frames)), None);
    }
    // 大きさより後ろのフレームは、タグではない。
    let mut short = whole.clone();
    short[9] = 16;
    let info = read(&short).unwrap();
    assert_eq!((info.title, info.comment), (some("title"), None));
}

#[test]
fn 読み取りの失敗を返す() {
    struct Failing {
        seek: bool,
    }
    impl Read for Failing {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }
    impl Seek for Failing {
        fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
            if self.seek {
                Ok(1000)
            } else {
                Err(io::ErrorKind::NotSeekable.into())
            }
        }
    }
    let kind = |seek| read_tag(Failing { seek }).unwrap_err().kind();
    assert_eq!(kind(true), io::ErrorKind::PermissionDenied);
    assert_eq!(kind(false), io::ErrorKind::NotSeekable);
}
