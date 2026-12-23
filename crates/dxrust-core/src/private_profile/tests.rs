//! 期待値は、原典の`GetPrivateProfileStringDxForMem`の解析規則から求めた。

use super::*;

fn parse(text: &str) -> PrivateProfile {
    PrivateProfile::from_bytes(text.as_bytes(), CharCodeFormat::Utf8).unwrap()
}

fn app_names(profile: &PrivateProfile) -> Vec<&str> {
    profile.app_names().collect()
}

fn key_names<'a>(profile: &'a PrivateProfile, app_name: &str) -> Vec<&'a str> {
    profile.key_names(app_name).collect()
}

const SAMPLE: &str = "\
; 先頭のコメント\r
outside=0\r
[video]\r
width=640\r
\r
  height \t= \t480  \r
;depth=16\r
title=a = b ; c\r
empty=\r
[sound] 後ろは無視\r
\tvolume=80\r
[video]\r
width=1\r
";

#[test]
fn 値を取得する() {
    let profile = parse(SAMPLE);
    assert_eq!(profile.string("video", "width"), Some("640"));
    // 末尾の空白、2つ目の`=`、`;`は値に含まれる。
    assert_eq!(profile.string("video", "height"), Some("480  "));
    assert_eq!(profile.string("video", "title"), Some("a = b ; c"));
    assert_eq!(profile.string("video", "empty"), Some(""));
    assert_eq!(profile.string("sound", "volume"), Some("80"));
}

#[test]
fn ない値を区別する() {
    let profile = parse(SAMPLE);
    assert_eq!(profile.string("audio", "volume"), None);
    // 次のセクションのキー、コメント、セクションの前のキーは見つからない。
    assert_eq!(profile.string("video", "volume"), None);
    assert_eq!(profile.string("video", "depth"), None);
    assert_eq!(profile.string("video", ";depth"), None);
    assert_eq!(profile.string("", "outside"), None);
    // 大文字と小文字を区別する。
    assert_eq!(profile.string("Video", "width"), None);
    assert_eq!(profile.string("video", "Width"), None);
    // 名前の一部だけでは一致しない。
    assert_eq!(profile.string("vide", "width"), None);
    assert_eq!(profile.string("video", "widt"), None);
}

#[test]
fn 名前を書かれた順に返す() {
    let profile = parse(SAMPLE);
    assert_eq!(app_names(&profile), ["video", "sound", "video"]);
    assert_eq!(
        key_names(&profile, "video"),
        ["width", "height", "title", "empty"]
    );
    assert_eq!(key_names(&profile, "sound"), ["volume"]);
    assert!(key_names(&profile, "audio").is_empty());
}

#[test]
fn 空のファイルを読む() {
    for text in ["", "\n", " \r\n\t", ";", "; [a]\n", "a=1"] {
        let profile = parse(text);
        assert!(app_names(&profile).is_empty(), "{text:?}");
        assert_eq!(profile.string("a", "a"), None, "{text:?}");
    }
}

#[test]
fn 名前が空の行と字下げしたコメントは一覧に含めない() {
    let profile = parse("[a]\n=1\n  ;c=2\nk=3\n");
    assert_eq!(key_names(&profile, "a"), ["k"]);
    assert_eq!(profile.string("a", ";c"), None);
}

#[test]
fn 同じキーは最初の行を使う() {
    let profile = parse("[a]\nk=1\nk=2\nn\nn=3\n");
    assert_eq!(profile.string("a", "k"), Some("1"));
    // 最初の`n`に`=`がないため、2つ目は使われない。
    assert_eq!(profile.string("a", "n"), None);
    assert_eq!(key_names(&profile, "a"), ["k", "k", "n"]);
}

#[test]
fn 名前の終わりを見分ける() {
    let profile = parse("[ a b]\nk x=1\nm]=2\np\tq\no;p=3\nq=4\n[c\nr=5\n[d]e]\ns=6");
    assert_eq!(app_names(&profile), ["a", "c", "d"]);
    assert_eq!(profile.string("a b", "q"), None);
    // 名前の直後に`=`がない行は、値を持たない。
    assert_eq!(profile.string("a", "k"), None);
    assert_eq!(profile.string("a", "m"), None);
    assert_eq!(profile.string("a", "o;p"), Some("3"));
    assert_eq!(key_names(&profile, "a"), ["o;p", "q"]);
    // `]`がなくても、行の終わりまでが名前になる。
    assert_eq!(profile.string("c", "r"), Some("5"));
    assert_eq!(profile.string("d", "s"), Some("6"));
}

#[test]
fn 名前のないセクションでも前のセクションは終わる() {
    for line in ["[", "[ ", "[]"] {
        let profile = parse(&format!("[a]\nk=1\n{line}\nm=2\n[b]\n"));
        assert_eq!(profile.string("a", "k"), Some("1"), "{line:?}");
        assert_eq!(profile.string("a", "m"), None, "{line:?}");
        assert_eq!(app_names(&profile), ["a", "b"], "{line:?}");
    }
}

#[test]
fn ファイルの終わりで値が切れる() {
    for (text, expected) in [
        ("[a]\nk=12", Some("12")),
        ("[a]\nk=", Some("")),
        ("[a]\nk", None),
        ("[a]\n", None),
        ("[a]", None),
        ("[a", None),
    ] {
        let profile = parse(text);
        assert_eq!(app_names(&profile), ["a"], "{text:?}");
        assert_eq!(profile.string("a", "k"), expected, "{text:?}");
    }
}

#[test]
fn 改行の形式を扱う() {
    // LFだけが行を区切り、CRは空白として扱われる。値はCRで終わる。
    let profile = parse("[a]\r\nk=1\r\nm=2\nn=3\ro=4\np=\r5\n");
    assert_eq!(profile.string("a", "k"), Some("1"));
    assert_eq!(profile.string("a", "m"), Some("2"));
    assert_eq!(profile.string("a", "n"), Some("3"));
    assert_eq!(profile.string("a", "o"), None);
    assert_eq!(profile.string("a", "p"), Some("5"));
}

#[test]
fn 整数を取得する() {
    for (value, expected) in [
        ("0", Some(0)),
        ("123", Some(123)),
        ("-45", Some(-45)),
        ("+6", Some(6)),
        ("007", Some(7)),
        ("12abc", Some(12)),
        ("8 ; コメント", Some(8)),
        ("1.9", Some(1)),
        ("0x10", Some(0)),
        ("2147483647", Some(i32::MAX)),
        ("2147483648", Some(i32::MAX)),
        ("99999999999999999999", Some(i32::MAX)),
        ("-2147483648", Some(i32::MIN)),
        ("-2147483649", Some(i32::MIN)),
        ("-99999999999999999999", Some(i32::MIN)),
        ("\x0b\x0c5", Some(5)),
        ("", None),
        ("abc", None),
        ("-", None),
        ("+-1", None),
        ("- 1", None),
        ("5", Some(5)),
    ] {
        let profile = parse(&format!("[a]\nk={value}\n"));
        assert_eq!(profile.int("a", "k"), expected, "{value:?}");
    }
    let profile = parse("[a]\nk\n");
    assert_eq!(profile.int("a", "k"), None);
    assert_eq!(profile.int("a", "m"), None);
    assert_eq!(profile.int("b", "k"), None);
}

#[test]
fn 指定した文字コードで読む() {
    // 「ゾ」は0x83 0x5D、「十」は0x8F 0x5Cで、2バイト目が`]`と`\`に等しい。
    let bytes = b"[\x83\x5d]\n\x8f\x5c=\x83\x5d\n";
    let profile = PrivateProfile::from_bytes(bytes, CharCodeFormat::ShiftJis).unwrap();
    assert_eq!(app_names(&profile), ["ゾ"]);
    assert_eq!(profile.string("ゾ", "十"), Some("ゾ"));

    // U+5B0A「嬊」とU+0A3D「਽」は、バイト単位で見ると`[`、LF、`=`を含む。
    let text = "[a]\n嬊=\u{0a3d}\n";
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let profile = PrivateProfile::from_bytes(&bytes, CharCodeFormat::Utf16Le).unwrap();
    assert_eq!(profile.string("a", "嬊"), Some("\u{0a3d}"));
}

#[test]
fn bomを指定より優先する() {
    let encode = |bom: &[u8], format: CharCodeFormat| {
        let mut bytes = bom.to_vec();
        bytes.extend(format.encode("[あ]\nk=1\n").unwrap());
        bytes
    };
    for (bom, format) in [
        (&[0xef, 0xbb, 0xbf][..], CharCodeFormat::Utf8),
        (&[0xff, 0xfe], CharCodeFormat::Utf16Le),
        (&[0xfe, 0xff], CharCodeFormat::Utf16Be),
    ] {
        let bytes = encode(bom, format);
        for specified in [CharCodeFormat::ShiftJis, CharCodeFormat::Utf32Le, format] {
            let profile = PrivateProfile::from_bytes(&bytes, specified).unwrap();
            assert_eq!(app_names(&profile), ["あ"], "{format:?} {specified:?}");
            assert_eq!(profile.string("あ", "k"), Some("1"));
        }
    }
    for (bom, format) in [
        (&[0xff, 0xfe, 0, 0], CharCodeFormat::Utf32Le),
        (&[0, 0, 0xfe, 0xff], CharCodeFormat::Utf32Be),
    ] {
        let profile = PrivateProfile::from_bytes(&encode(bom, format), format).unwrap();
        assert_eq!(app_names(&profile), ["あ"], "{format:?}");
    }
}

#[test]
fn bomだけのファイルを読む() {
    for bytes in [&[0xef, 0xbb, 0xbf][..], &[0xff, 0xfe], &[0xfe, 0xff]] {
        let profile = PrivateProfile::from_bytes(bytes, CharCodeFormat::Ascii).unwrap();
        assert!(app_names(&profile).is_empty(), "{bytes:?}");
    }
}

#[test]
fn 読めない文字の位置を返す() {
    let error = |bytes: &[u8], format| PrivateProfile::from_bytes(bytes, format).unwrap_err();
    assert_eq!(
        error(b"[a]\n\xff", CharCodeFormat::Utf8),
        CharCodeError::InvalidSequence {
            format: CharCodeFormat::Utf8,
            offset: 4,
        }
    );
    // 位置は、BOMを含むファイルの先頭から数える。
    assert_eq!(
        error(b"\xef\xbb\xbf[\xff", CharCodeFormat::ShiftJis),
        CharCodeError::InvalidSequence {
            format: CharCodeFormat::Utf8,
            offset: 4,
        }
    );
}
