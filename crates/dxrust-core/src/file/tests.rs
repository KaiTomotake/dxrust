use std::{
    io::{Cursor, ErrorKind, Read, Seek, SeekFrom, Write as _},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use super::*;
use crate::CharCodeFormat::{self, *};

fn open(data: impl Into<Vec<u8>>) -> FileRead {
    FileRead::open_mem(data.into())
}

/// `format`で符号化した、BOMのないファイルを開く。
fn open_encoded(format: CharCodeFormat, text: &str) -> FileRead {
    open(format.encode(text).unwrap())
}

/// すべての行を読む。
fn lines(file: &mut FileRead) -> Vec<String> {
    std::iter::from_fn(|| file.gets().unwrap()).collect()
}

/// 動作を差し替えられる読み込み元。
struct TestStream<F> {
    data: Cursor<Vec<u8>>,
    /// `Read::read`の処理。
    hook: F,
}

impl<F: FnMut(&mut Cursor<Vec<u8>>, &mut [u8]) -> io::Result<usize>> Read for TestStream<F> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (self.hook)(&mut self.data, buffer)
    }
}

impl<F> Seek for TestStream<F> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.data.seek(position)
    }
}

fn open_with_hook(
    data: impl Into<Vec<u8>>,
    hook: impl FnMut(&mut Cursor<Vec<u8>>, &mut [u8]) -> io::Result<usize> + Send + 'static,
) -> FileRead {
    FileRead::new(TestStream {
        data: Cursor::new(data.into()),
        hook,
    })
    .unwrap()
}

/// 位置ごとに異なる値を持つデータ。周期の251は、内部のバッファの大きさと互いに素。
fn pattern(size: usize) -> Vec<u8> {
    (0..size).map(|index| (index % 251) as u8).collect()
}

fn io_kind(error: FileError) -> ErrorKind {
    match error {
        FileError::Io { source, .. } => source.kind(),
        error => panic!("{error:?}"),
    }
}

// 読み込みとシーク

#[test]
fn 通常ファイルとメモリと利用者定義の読み込み元を同じように読める() {
    let data = pattern(30_000);
    let path = std::env::temp_dir().join(format!("dxrust-core-{}.bin", std::process::id()));
    std::fs::File::create(&path)
        .unwrap()
        .write_all(&data)
        .unwrap();
    let files = [
        FileRead::new(std::fs::File::open(&path).unwrap()).unwrap(),
        FileRead::open_mem(data.clone()),
        // 1回に最大で7バイトしか返さない。
        open_with_hook(data.clone(), |data, buffer| {
            let length = buffer.len().min(7);
            data.read(&mut buffer[..length])
        }),
    ];
    for mut file in files {
        assert_eq!((file.size(), file.tell(), file.eof()), (30_000, 0, false));
        let mut buffer = vec![0; 100];
        assert_eq!(file.read(&mut buffer), Ok(100));
        assert_eq!(buffer, data[..100]);
        // 残りのバッファと、直接の読み込みにまたがる大きさ。
        let mut buffer = vec![0; 20_000];
        assert_eq!(file.read(&mut buffer), Ok(20_000));
        assert_eq!(buffer, data[100..20_100]);
        assert_eq!(file.tell(), 20_100);
        // 終端を超えた分は読まない。
        assert_eq!(file.read(&mut buffer), Ok(9_900));
        assert_eq!(buffer[..9_900], data[20_100..]);
        assert!(file.eof());
        assert_eq!(file.read(&mut buffer), Ok(0));
        assert_eq!(file.seek(SeekFrom::Start(12_345)), 12_345);
        assert!(!file.eof());
        assert_eq!(file.read(&mut buffer[..3]), Ok(3));
        assert_eq!(buffer[..3], data[12_345..12_348]);
        assert_eq!(file.fully_load().unwrap(), data);
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn 空のファイルは最初から終端にある() {
    let mut file = open("");
    assert_eq!((file.size(), file.eof()), (0, true));
    assert_eq!(file.read(&mut [0; 4]), Ok(0));
    assert_eq!(file.gets(), Ok(None));
    assert_eq!(file.getc(), Ok(None));
    assert_eq!(file.scanf("%d", &mut [&mut 0]), Ok(None));
    assert_eq!(file.fully_load(), Ok(vec![]));
}

#[test]
fn 大きさ0の読み込みは位置を変えない() {
    let mut file = open("abc");
    assert_eq!(file.read(&mut []), Ok(0));
    assert_eq!(file.tell(), 0);
}

#[test]
fn シークの範囲を先頭と終端に直す() {
    let mut file = open("0123456789");
    assert_eq!(file.seek(SeekFrom::End(-3)), 7);
    assert_eq!(file.getc(), Ok(Some('7')));
    assert_eq!(file.seek(SeekFrom::Current(-2)), 6);
    assert_eq!(file.seek(SeekFrom::Current(3)), 9);
    assert_eq!(file.seek(SeekFrom::Current(-10)), 0);
    assert_eq!(file.seek(SeekFrom::Start(10)), 10);
    assert_eq!(file.seek(SeekFrom::Start(11)), 10);
    assert_eq!(file.seek(SeekFrom::End(1)), 10);
    assert!(file.eof());
    assert_eq!(file.seek(SeekFrom::End(-11)), 0);
    assert_eq!(file.seek(SeekFrom::Start(u64::MAX)), 10);
    assert_eq!(file.seek(SeekFrom::Current(i64::MAX)), 10);
    assert_eq!(file.seek(SeekFrom::Current(i64::MIN)), 0);
}

#[test]
fn トレイトのシークは先頭より前をエラーにする() {
    let mut file = open("0123456789");
    file.seek(SeekFrom::Start(4));
    for position in [
        SeekFrom::Current(-5),
        SeekFrom::End(-11),
        SeekFrom::Current(i64::MIN),
    ] {
        let error = Seek::seek(&mut file, position).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput, "{position:?}");
        assert_eq!(file.tell(), 4);
    }
    assert_eq!(Seek::seek(&mut file, SeekFrom::Current(5)).unwrap(), 9);
    assert_eq!(Seek::seek(&mut file, SeekFrom::End(1)).unwrap(), 10);
    // 大きさより大きく進めても、先頭より前とはみなさない。
    assert_eq!(Seek::seek(&mut file, SeekFrom::End(11)).unwrap(), 10);
    assert_eq!(Seek::seek(&mut file, SeekFrom::Current(-10)).unwrap(), 0);
    assert_eq!(Seek::seek(&mut file, SeekFrom::End(-10)).unwrap(), 0);
    assert_eq!(Seek::seek(&mut file, SeekFrom::Start(11)).unwrap(), 10);
}

#[test]
fn 標準のトレイトでも読める() {
    let mut file = open("0123456789");
    assert_eq!(Seek::seek(&mut file, SeekFrom::Start(4)).unwrap(), 4);
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "456789");
    // `FileRead`自体も読み込み元になる。先頭から読み直す。
    let mut nested = FileRead::new(file).unwrap();
    assert_eq!(nested.gets().unwrap().as_deref(), Some("0123456789"));
}

#[test]
fn 複製せずに共有のデータを読める() {
    let data: Arc<[u8]> = Arc::from(*b"abc");
    let mut first = FileRead::open_mem(Arc::clone(&data));
    assert_eq!(Arc::strong_count(&data), 2);
    assert_eq!(first.getc(), Ok(Some('a')));
    drop(first);
    assert_eq!(Arc::strong_count(&data), 1);
}

#[test]
fn 読み込みの失敗では位置が変わらず再試行できる() {
    let should_fail = Arc::new(AtomicBool::new(false));
    let mut file = open_with_hook(pattern(20_000), {
        let should_fail = Arc::clone(&should_fail);
        // 9000バイト目を含む読み込みは、手前まで成功してから失敗する。
        move |data, buffer| {
            let mut length = buffer.len();
            if should_fail.load(Ordering::Relaxed) {
                length = length.min(9_000_usize.saturating_sub(data.position() as usize));
                if length == 0 {
                    return Err(ErrorKind::PermissionDenied.into());
                }
            }
            data.read(&mut buffer[..length])
        }
    });
    let mut buffer = vec![0; 10_000];
    assert_eq!(file.read(&mut buffer[..10]), Ok(10));
    should_fail.store(true, Ordering::Relaxed);
    assert_eq!(
        io_kind(file.read(&mut buffer).unwrap_err()),
        ErrorKind::PermissionDenied
    );
    assert_eq!(file.tell(), 10);
    should_fail.store(false, Ordering::Relaxed);
    assert_eq!(file.read(&mut buffer), Ok(10_000));
    assert_eq!(buffer, pattern(20_000)[10..10_010]);
}

#[test]
fn 失敗した位置から読み直しても正しいデータを返す() {
    // 読み込み元は、失敗するまでに100バイト進む。
    let failing_file = |data: Vec<u8>| {
        let should_fail = Arc::new(AtomicBool::new(false));
        let mut has_advanced = false;
        let file = open_with_hook(data, {
            let should_fail = Arc::clone(&should_fail);
            move |data, buffer| {
                if !should_fail.load(Ordering::Relaxed) {
                    return data.read(buffer);
                }
                if std::mem::replace(&mut has_advanced, true) {
                    return Err(ErrorKind::PermissionDenied.into());
                }
                data.read(&mut buffer[..100])
            }
        });
        (file, should_fail)
    };
    let data = pattern(40_000);

    // 直前の読み込みが終わった位置で失敗する。
    let (mut file, should_fail) = failing_file(data.clone());
    let mut buffer = vec![0; 8192];
    assert_eq!(file.read(&mut buffer), Ok(8192));
    should_fail.store(true, Ordering::Relaxed);
    assert!(file.read(&mut buffer).is_err());
    should_fail.store(false, Ordering::Relaxed);
    assert_eq!(file.read(&mut buffer), Ok(8192));
    assert_eq!(buffer, data[8192..16384]);

    // 前に読んだデータがバッファに残っているときに、離れた位置で失敗する。
    let (mut file, should_fail) = failing_file(data.clone());
    assert_eq!(file.read(&mut buffer[..10]), Ok(10));
    file.seek(SeekFrom::Start(20_000));
    should_fail.store(true, Ordering::Relaxed);
    assert!(file.read(&mut buffer[..200]).is_err());
    should_fail.store(false, Ordering::Relaxed);
    // 失敗するまでに読めた100バイトより後も正しい。
    assert_eq!(file.read(&mut buffer[..200]), Ok(200));
    assert_eq!(buffer[..200], data[20_000..20_200]);
}

#[test]
fn 文字を読むときの失敗でも位置が変わらず再試行できる() {
    let should_fail = Arc::new(AtomicBool::new(false));
    let open = |data: Vec<u8>| {
        open_with_hook(data, {
            let should_fail = Arc::clone(&should_fail);
            move |data, buffer| {
                if should_fail.load(Ordering::Relaxed) {
                    return Err(ErrorKind::PermissionDenied.into());
                }
                data.read(buffer)
            }
        })
    };
    type Action = fn(&mut FileRead) -> Result<Option<String>, FileError>;
    let actions: [Action; 3] = [
        |file| file.gets(),
        |file| Ok(file.getc()?.map(String::from)),
        |file| {
            let mut text = String::new();
            let count = file.scanf("%s", &mut [&mut text])?;
            Ok(count.map(|_| text))
        },
    ];
    // 途中からでは、BOMを調べずに形式の判定だけを行う。
    for (format, start) in [(Some(Utf8), 0), (Some(Utf8), 1), (None, 0), (None, 1)] {
        for action in actions {
            let mut file = open(b"xyz".to_vec());
            file.set_format(format);
            file.seek(SeekFrom::Start(start));
            should_fail.store(true, Ordering::Relaxed);
            let error = action(&mut file).unwrap_err();
            assert_eq!(io_kind(error), ErrorKind::PermissionDenied);
            assert_eq!(file.tell(), start);
            should_fail.store(false, Ordering::Relaxed);
            let text = action(&mut file).unwrap().unwrap();
            assert!("xyz"[start as usize..].starts_with(&text) && !text.is_empty());
        }
    }

    // 8KiBのバッファの残りが、`\r`では4バイト、次の`\n`では3バイトになる。`\r`は読めるが、
    // `\n`を調べるときの読み足しに失敗する。
    let mut data = vec![b'a'; 8188];
    data.extend(b"\r\nbcde");
    let mut file = open(data);
    file.set_format(Some(Utf8));
    assert_eq!(file.getc(), Ok(Some('a')));
    should_fail.store(true, Ordering::Relaxed);
    let error = file.gets().unwrap_err();
    assert_eq!(io_kind(error), ErrorKind::PermissionDenied);
    assert_eq!(file.tell(), 1);
    should_fail.store(false, Ordering::Relaxed);
    assert_eq!(file.gets().unwrap().map(|line| line.len()), Some(8187));
    assert_eq!(file.gets().unwrap().as_deref(), Some("bcde"));
}

#[test]
fn 先頭を調べるときの1回だけの失敗も返す() {
    let utf8_with_bom = b"\xef\xbb\xbfab".to_vec();
    let utf16_with_bom = b"\xff\xfe\x42\x30".to_vec();
    for (data, format, expected) in [
        (utf16_with_bom, None, 'あ'),
        (utf8_with_bom, Some(Utf8), 'a'),
    ] {
        let mut is_first = true;
        let mut file = open_with_hook(data, move |data, buffer| {
            if std::mem::take(&mut is_first) {
                return Err(ErrorKind::PermissionDenied.into());
            }
            data.read(buffer)
        });
        file.set_format(format);
        let error = file.getc().unwrap_err();
        assert_eq!(io_kind(error), ErrorKind::PermissionDenied);
        assert_eq!(file.tell(), 0);
        assert_eq!(file.getc(), Ok(Some(expected)));
    }
}

#[test]
fn 割り込みは再試行する() {
    let mut is_first = true;
    let mut file = open_with_hook("abc", move |data, buffer| {
        if std::mem::take(&mut is_first) {
            return Err(ErrorKind::Interrupted.into());
        }
        data.read(buffer)
    });
    assert_eq!(file.gets().unwrap().as_deref(), Some("abc"));
}

#[test]
fn 誤った読み込み元をエラーにする() {
    let mut buffer = [0; 3];
    // 要求より大きな長さを返す。
    let mut file = open_with_hook("abc", |_, buffer| Ok(buffer.len() + 1));
    assert_eq!(
        io_kind(file.read(&mut buffer).unwrap_err()),
        ErrorKind::Other
    );
    // 終端の前にデータが尽きる。
    let mut file = open_with_hook("abc", |_, _| Ok(0));
    assert_eq!(
        io_kind(file.read(&mut buffer).unwrap_err()),
        ErrorKind::UnexpectedEof
    );
    assert_eq!(file.tell(), 0);

    /// 大きさは返すが、位置を変えられない。
    struct Fixed(u64);
    impl Read for Fixed {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("誤った位置から読んではならない")
        }
    }
    impl Seek for Fixed {
        fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
            Ok(self.0)
        }
    }
    let mut file = FileRead::new(Fixed(10)).unwrap();
    assert_eq!(
        io_kind(file.read(&mut buffer).unwrap_err()),
        ErrorKind::Other
    );
    // 確保できない大きさ。
    let file = FileRead::new(Fixed(u64::MAX)).unwrap();
    assert_eq!(
        io_kind(file.fully_load().unwrap_err()),
        ErrorKind::OutOfMemory
    );
}

#[test]
fn 大きさを調べられなければエラーにする() {
    struct Unseekable;
    impl Read for Unseekable {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Ok(0)
        }
    }
    impl Seek for Unseekable {
        fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
            Err(ErrorKind::NotSeekable.into())
        }
    }
    let error = FileRead::new(Unseekable).unwrap_err();
    assert_eq!(io_kind(error), ErrorKind::NotSeekable);
}

#[test]
fn 文字を1つずつ読んでも読み込み元はまとめて読む() {
    let (sender, receiver) = mpsc::channel();
    let mut file = open_with_hook(vec![b'a'; 10_000], move |data, buffer| {
        sender.send(()).unwrap();
        data.read(buffer)
    });
    file.set_format(Some(Ascii));
    while file.getc().unwrap().is_some() {}
    assert_eq!(file.tell(), 10_000);
    // 8KiBのバッファなら2回。
    assert_eq!(receiver.try_iter().count(), 2);
}

// 文字列

#[test]
fn 改行の種類によらず1行ずつ読む() {
    let mut file = open("a\r\nb\nc\rd\n\ne");
    let mut positions = vec![];
    let mut texts = vec![];
    while let Some(line) = file.gets().unwrap() {
        texts.push(line);
        positions.push(file.tell());
    }
    assert_eq!(texts, ["a", "b", "c", "d", "", "e"]);
    assert_eq!(positions, [3, 5, 7, 9, 10, 11]);
    assert!(file.eof());
    // 最後の改行の後に、空の行はない。
    assert_eq!(lines(&mut open("a\n")), ["a"]);
    assert_eq!(lines(&mut open("a\r")), ["a"]);
    assert_eq!(lines(&mut open("\r\n")), [""]);
    // `\r`で終わった行は、次の行が読めなくても返す。
    let mut file = open(*b"a\r\xff");
    file.set_format(Some(Utf8));
    assert_eq!(file.gets().unwrap().as_deref(), Some("a"));
    assert!(matches!(
        file.gets(),
        Err(FileError::InvalidCharacter { offset: 2, .. })
    ));
    // 改行がバッファの境界にまたがる。
    let text = "x".repeat(8 * 1024 - 1);
    assert_eq!(
        lines(&mut open(format!("{text}\r\ny"))),
        [text.as_str(), "y"]
    );
}

#[test]
fn ヌル文字も文字として読む() {
    let mut file = open("a\0b\nc");
    file.set_format(Some(Utf8));
    assert_eq!(lines(&mut file), ["a\0b", "c"]);
    // UTF-16としてもUTF-32としても読めなければ、UTF-8と判定する。
    assert_eq!(lines(&mut open("a\0b\nc")), ["a\0b", "c"]);
}

#[test]
fn 一文字ずつ読む() {
    let mut file = open("aあ\r\n😀");
    let text: String = std::iter::from_fn(|| file.getc().unwrap()).collect();
    assert_eq!(text, "aあ\r\n😀");
    assert_eq!(file.getc(), Ok(None));
}

#[test]
fn バッファの境界にまたがる文字を読む() {
    for shift in 0..4 {
        let text = "a".repeat(shift) + &"あ😀".repeat(3_000);
        assert_eq!(lines(&mut open(text.as_str())), [text]);
    }
}

#[test]
fn 設定した形式で読む() {
    let text = "表示\n漢字ｱ";
    for format in [ShiftJis, Utf8, Utf16Le, Utf16Be, Utf32Le, Utf32Be] {
        let mut file = open_encoded(format, text);
        file.set_format(Some(format));
        assert_eq!(lines(&mut file), ["表示", "漢字ｱ"], "{format:?}");
    }
    // Shift_JISの「表」の2バイト目は`\`と同じ0x5C。
    let mut file = open(*b"\x95\x5c\x8e\xa6");
    file.set_format(Some(ShiftJis));
    assert_eq!(file.gets().unwrap().as_deref(), Some("表示"));
}

#[test]
fn bomで形式を判定して読み飛ばす() {
    let cases: [(&[u8], &str); 5] = [
        (b"\xef\xbb\xbf\xe3\x81\x82", "UTF-8"),
        (b"\xff\xfe\x42\x30", "UTF-16LE"),
        (b"\xfe\xff\x30\x42", "UTF-16BE"),
        (b"\xff\xfe\0\0\x42\x30\0\0", "UTF-32LE"),
        (b"\0\0\xfe\xff\0\0\x30\x42", "UTF-32BE"),
    ];
    for (data, name) in cases {
        let mut file = open(data);
        assert_eq!(file.gets().unwrap().as_deref(), Some("あ"), "{name}");
        // 先頭に戻しても、BOMは文字にならない。
        file.rewind().unwrap();
        assert_eq!(file.getc(), Ok(Some('あ')), "{name}");
        file.rewind().unwrap();
        let mut text = String::new();
        assert_eq!(file.scanf("%c", &mut [&mut text]), Ok(Some(1)), "{name}");
        assert_eq!(text, "あ", "{name}");
    }
    // 形式を設定していても読み飛ばす。
    let mut file = open(*b"\xef\xbb\xbfa");
    file.set_format(Some(Utf8));
    assert_eq!(file.getc(), Ok(Some('a')));
    // 先頭以外のU+FEFFは文字。
    let mut file = open("a\u{feff}");
    assert_eq!(file.gets().unwrap().as_deref(), Some("a\u{feff}"));
    let mut file = open("a\u{feff}b");
    let text: String = std::iter::from_fn(|| file.getc().unwrap()).collect();
    assert_eq!(text, "a\u{feff}b");
    // 途中から読むときは、BOMと同じデータでも形式を判定しない。
    let mut file = open(*b"x\xff\xfeab");
    file.seek(SeekFrom::Start(1));
    assert_eq!(file.gets(), Err(FileError::UnknownCharCodeFormat));
    // 設定した形式のBOMだけを読み飛ばす。これはUTF-32LEのBOMでもある。
    let mut file = open(*b"\xff\xfe\0\0a\0");
    file.set_format(Some(Utf16Le));
    assert_eq!(file.getc(), Ok(Some('\0')));
    // BOMの直後で失敗したら、BOMの前に戻る。
    let mut file = open(*b"\xef\xbb\xbf\xff");
    assert!(file.getc().is_err());
    assert_eq!(file.tell(), 0);
    // BOMだけなら、読む文字はない。
    let mut file = open(*b"\xef\xbb\xbf");
    assert_eq!(file.gets(), Ok(None));
    // バイト列としては、BOMも読む。
    assert_eq!(open(*b"\xff\xfea\0").fully_load().unwrap(), b"\xff\xfea\0");
}

#[test]
fn bomがなければ内容で形式を判定する() {
    let japanese = "こんにちは、世界。\nカタカナと漢字 123\n";
    for (format, text) in [
        (Utf8, japanese),
        (ShiftJis, japanese),
        (Utf16Le, japanese),
        (Utf16Be, japanese),
        (Utf32Le, japanese),
        (Utf32Be, japanese),
        // 偶数個のASCII文字は、UTF-16の漢字としても読める。
        (Ascii, "abcd"),
        (Utf16Le, "abcd"),
        (Utf16Be, "abcd"),
        (Utf32Le, "abcd"),
        (Utf32Be, "abcd"),
        (Utf8, "ああ"),
        // UTF-32LEとしてはU+A3042になる。
        (Utf16Le, "あ\n"),
        // それぞれ、先に試す形式では読めない符号を含む。
        (Gb2312, "今天的天气很好"),
        (Gb2312, "今天，天气很好！"),
        (Uhc, "죦가나다"),
        (Utf32Le, "𠮷😀"),
        (Utf32Be, "𠮷😀"),
        (Big5, "位置與光線"),
    ] {
        let expected: Vec<_> = text.lines().collect();
        assert_eq!(
            lines(&mut open_encoded(format, text)),
            expected,
            "{format:?}: {text}"
        );
    }
}

#[test]
fn 判定した形式を使い続け設定で判定し直す() {
    // 1行目だけならUTF-8、全体ではShift_JIS。
    let mut file = open(*b"abc\n\x82\xa0");
    assert_eq!(lines(&mut file), ["abc", "あ"]);

    // 読み込み位置から後だけを調べる。先頭のデータは文字として読めない。
    let mut file = open([b"\xff\xff\xff".as_slice(), "あ".as_bytes()].concat());
    assert_eq!(file.gets(), Err(FileError::UnknownCharCodeFormat));
    assert_eq!(file.tell(), 0);
    file.seek(SeekFrom::Start(3));
    assert_eq!(file.gets().unwrap().as_deref(), Some("あ"));

    // 終端で読んでも、形式は決まらない。
    let mut file = open(*b"\x82\xa0");
    file.seek(SeekFrom::End(0));
    assert_eq!(file.gets(), Ok(None));
    file.rewind().unwrap();
    assert_eq!(file.getc(), Ok(Some('あ')));

    let mut file = open(*b"\x82\xa0\xe3\x81\x82");
    file.set_format(Some(ShiftJis));
    assert_eq!(file.getc(), Ok(Some('あ')));
    file.set_format(None);
    assert_eq!(file.getc(), Ok(Some('あ')));
}

#[test]
fn 長いファイルは先頭の1mibで判定する() {
    const MIB: usize = 1024 * 1024;
    // 1MiBの境界が、3バイトの文字の途中になる。
    let mut data = "あ".repeat(MIB / 3 + 1).into_bytes();
    assert!(!MIB.is_multiple_of(3));
    data.extend(b"\n\xff");
    let mut file = open(data.clone());
    assert_eq!(
        file.gets().unwrap().map(|line| line.chars().count()),
        Some(MIB / 3 + 1)
    );
    // 判定に使わなかった部分の誤りは、読むときに見つかる。
    assert_eq!(
        file.gets(),
        Err(FileError::InvalidCharacter {
            format: Utf8,
            offset: data.len() as u64 - 1
        })
    );
    // 1MiBの境界で切れる文字の、残りのバイト数を変える。
    for character in ["あ", "😀"] {
        for shift in 0..character.len() {
            let text = "a".repeat(shift) + &character.repeat(MIB / character.len() + 1);
            // 失敗したときに、長い文章を表示しない。
            assert!(
                open(text.as_str()).gets().unwrap() == Some(text),
                "{character} {shift}"
            );
        }
    }
    // 境界より前の誤りは、途中で切れた文字とみなさない。
    let mut data = vec![b'a'; MIB + 1];
    data[MIB - 4] = 0xff;
    assert_eq!(open(data).gets(), Err(FileError::UnknownCharCodeFormat));
    // 1MiBちょうどなら、最後の文字が切れているのは誤り。
    let mut data = vec![b'a'; MIB];
    data[MIB - 1] = 0xff;
    assert_eq!(open(data).gets(), Err(FileError::UnknownCharCodeFormat));
}

#[test]
fn 読めない文字では位置を変えない() {
    let mut file = open(*b"ab\ncd\xff\nef");
    file.set_format(Some(Utf8));
    assert_eq!(file.gets().unwrap().as_deref(), Some("ab"));
    let error = FileError::InvalidCharacter {
        format: Utf8,
        offset: 5,
    };
    assert_eq!(file.gets(), Err(error.clone()));
    assert_eq!(file.tell(), 3);
    let mut text = String::new();
    assert_eq!(file.scanf("%s", &mut [&mut text]), Err(error.clone()));
    assert_eq!(file.tell(), 3);
    file.seek(SeekFrom::Start(5));
    assert_eq!(file.getc(), Err(error));
    assert_eq!(file.tell(), 5);
    file.seek(SeekFrom::Start(7));
    assert_eq!(file.gets().unwrap().as_deref(), Some("ef"));
    // 途中で切れた文字。
    let mut file = open(*b"\xe3\x81");
    file.set_format(Some(Utf8));
    assert!(matches!(
        file.getc(),
        Err(FileError::InvalidCharacter { offset: 0, .. })
    ));
}

// 書式付きの読み取り

/// `$format`で`$text`を読み、結果と、読み終わった位置を返す。
macro_rules! scan {
    ($text:expr, $format:expr $(, $arg:expr)*) => {{
        let mut file = open($text);
        file.set_format(Some(Utf8));
        let result = file.scanf($format, &mut [$(&mut $arg),*]);
        (result, file.tell())
    }};
}

#[test]
fn 整数を読む() {
    for (text, format, expected, end) in [
        ("123", "%d", 123_i64, 3),
        ("-123 ", "%d", -123, 4),
        ("+5", "%d", 5, 2),
        (" \t\r\n7", "%d", 7, 5),
        ("12a", "%d", 12, 2),
        ("12345", "%3d", 123, 3),
        ("-1234", "%3d", -12, 3),
        ("007", "%d", 7, 3),
        ("42", "%u", 42, 2),
        ("ff", "%x", 255, 2),
        ("0xFfg", "%X", 255, 4),
        ("0xg", "%x", 0, 1),
        ("-0x10", "%x", -16, 5),
        // `0x1`までが3文字。
        ("0x12", "%3x", 1, 3),
        // 幅が足りなければ、`0x`は接頭辞にならない。
        ("0x12", "%2x", 0, 1),
        ("778", "%o", 0o77, 2),
        ("0x1f", "%i", 31, 4),
        ("017", "%i", 0o17, 3),
        ("0", "%i", 0, 1),
        ("08", "%i", 0, 1),
        ("19", "%i", 19, 2),
        ("-010", "%i", -8, 4),
        ("0XfF", "%x", 255, 4),
        ("0XfF", "%I", 255, 4),
        ("12", "%D", 12, 2),
        ("12", "%U", 12, 2),
        ("12", "%O", 10, 2),
        ("5", "%Ld", 5, 1),
        ("5", "%Hd", 5, 1),
        ("9223372036854775807", "%I64d", i64::MAX, 19),
        ("-9223372036854775808", "%ld", i64::MIN, 20),
        ("5", "%hd", 5, 1),
        ("5", "%lld", 5, 1),
    ] {
        let mut value = 0_i64;
        assert_eq!(
            scan!(text, format, value),
            (Ok(Some(1)), end),
            "{text} {format}"
        );
        assert_eq!(value, expected, "{text} {format}");
    }
}

#[test]
fn 整数の範囲を引数の型で確かめる() {
    macro_rules! check {
        ($($type:ty)*) => {$(
            for (value, is_ok) in [
                (i128::from(<$type>::MAX), true),
                (i128::from(<$type>::MAX) + 1, false),
                (i128::from(<$type>::MIN), true),
                (i128::from(<$type>::MIN) - 1, false),
            ] {
                let mut result: $type = 1;
                let scanned = scan!(format!("  {value}"), "%d", result);
                if is_ok {
                    assert_eq!(scanned.0, Ok(Some(1)));
                    assert_eq!(i128::from(result), value);
                } else {
                    // 位置は、`scanf`を呼ぶ前に戻る。
                    assert_eq!(scanned, (Err(FileError::IntegerOutOfRange { offset: 2 }), 0));
                    assert_eq!(result, 1);
                }
            }
        )*};
    }
    check!(i8 i16 i32 i64 u8 u16 u32 u64);

    let (mut signed, mut unsigned) = (0_isize, 0_usize);
    assert_eq!(scan!("-3 3", "%d%d", signed, unsigned).0, Ok(Some(2)));
    assert_eq!((signed, unsigned), (-3, 3));
    // `i128`にも収まらない。
    for text in ["9".repeat(1000), format!("-{}", "9".repeat(1000))] {
        let mut value = 0_i32;
        assert_eq!(
            scan!(text, "%d", value).0,
            Err(FileError::IntegerOutOfRange { offset: 0 })
        );
    }
    let mut color = 0_u32;
    assert_eq!(scan!("FFFFFFFF", "%x", color).0, Ok(Some(1)));
    assert_eq!(color, u32::MAX);
}

#[test]
fn 小数を読む() {
    for (text, format, expected, end) in [
        ("1.5", "%f", 1.5_f64, 3),
        ("-0.25", "%lf", -0.25, 5),
        ("+2", "%f", 2.0, 2),
        (".5", "%f", 0.5, 2),
        ("5.", "%f", 5.0, 2),
        ("1e3", "%e", 1000.0, 3),
        ("1.25E-2x", "%g", 0.0125, 7),
        ("1e+2", "%F", 100.0, 4),
        ("1e+2", "%E", 100.0, 4),
        ("1e+2", "%G", 100.0, 4),
        // 指数の数字がなければ、`e`の前まで。
        ("1e", "%f", 1.0, 1),
        ("1e+", "%f", 1.0, 1),
        ("1.2.3", "%f", 1.2, 3),
        ("1.2345", "%4f", 1.23, 4),
        ("1e55", "%3f", 1e5, 3),
        ("1e5", "%2f", 1.0, 1),
        ("0.1", "%f", 0.1, 3),
        ("123456789.123456789", "%f", 123_456_789.123_456_79, 19),
        ("1e999", "%f", f64::INFINITY, 5),
    ] {
        let mut value = 0.0_f64;
        assert_eq!(
            scan!(text, format, value),
            (Ok(Some(1)), end),
            "{text} {format}"
        );
        assert_eq!(value, expected, "{text} {format}");
    }
    let mut value = 0.0_f32;
    // `f64`を経由すると、丸めが2回になって1.0になる値。
    let text = "1.00000005960464477540";
    assert_eq!(scan!(text, "%f", value).0, Ok(Some(1)));
    assert_eq!(value.to_bits(), 0x3f80_0001);
}

#[test]
fn 数値がなければ一致しない() {
    for (text, format) in [
        ("abc", "%d"),
        ("-", "%d"),
        ("- 1", "%d"),
        ("-5", "%1d"),
        ("8", "%o"),
        ("g", "%x"),
        ("x", "%i"),
    ] {
        let mut value = 9_i32;
        assert_eq!(
            scan!(text, format, value),
            (Ok(Some(0)), 0),
            "{text} {format}"
        );
        assert_eq!(value, 9);
    }
    for text in ["abc", ".", "-.", "e5", "-e5"] {
        let mut value = 9.0_f32;
        assert_eq!(scan!(text, "%f", value), (Ok(Some(0)), 0), "{text}");
        assert_eq!(value, 9.0);
    }
}

#[test]
fn 文字列を読む() {
    let (mut first, mut second) = (String::new(), String::new());
    assert_eq!(
        scan!("  勇者 tarou\n", "%s%s", first, second),
        (Ok(Some(2)), 14)
    );
    assert_eq!((first.as_str(), second.as_str()), ("勇者", "tarou"));
    for separator in ["\t", "\r", "\n", " "] {
        let text = format!("ab{separator}c");
        assert_eq!(scan!(text, "%s", first), (Ok(Some(1)), 2));
        assert_eq!(first, "ab");
    }
    // 全角の空白は、空白とみなさない。
    assert_eq!(scan!("勇者　太郎 x", "%S", first), (Ok(Some(1)), 15));
    assert_eq!(first, "勇者　太郎");
    assert_eq!(scan!("abcde", "%3s", first), (Ok(Some(1)), 3));
    assert_eq!(first, "abc");
}

#[test]
fn 文字を空白も含めて読む() {
    let mut character = 'x';
    assert_eq!(scan!(" a", "%c", character), (Ok(Some(1)), 1));
    assert_eq!(character, ' ');
    assert_eq!(scan!("あ", "%C", character), (Ok(Some(1)), 3));
    assert_eq!(character, 'あ');
    let mut text = String::new();
    assert_eq!(scan!("a b\nc", "%4c", text), (Ok(Some(1)), 4));
    assert_eq!(text, "a b\n");
    // 足りなければ、ある分だけ。
    assert_eq!(scan!("ab", "%4c", text), (Ok(Some(1)), 2));
    assert_eq!(text, "ab");
}

#[test]
fn 文字の集合を読む() {
    let (mut a, mut b, mut c) = (String::new(), String::new(), String::new());
    // 空の欄も1つと数える。
    assert_eq!(
        scan!("ab,,c d\n", "%[^,],%[^,],%[^\n]", a, b, c),
        (Ok(Some(3)), 7)
    );
    assert_eq!((a.as_str(), b.as_str(), c.as_str()), ("ab", "", "c d"));
    for (text, format, expected, end) in [
        ("abc123", "%[a-z]", "abc", 3),
        ("abc123", "%[z-a]", "abc", 3),
        ("a-c", "%[a-]", "a-", 2),
        ("-a", "%[-a]", "-a", 2),
        ("b9z", "%[a-c0-9]", "b9", 2),
        ("ab]c", "%[]ab]", "ab]", 3),
        ("ab]c", "%[^]]", "ab", 2),
        ("a^b", "%[a^]", "a^", 2),
        ("あいうA", "%[あ-ん]", "あいう", 9),
        ("abcdef", "%2[a-z]", "ab", 2),
        // 原典と同じく、前の空白を読み飛ばす。
        ("  ab", "%[a-z]", "ab", 4),
        ("123", "%[a-z]", "", 0),
    ] {
        let mut value = "x".to_owned();
        assert_eq!(
            scan!(text, format, value),
            (Ok(Some(1)), end),
            "{text} {format}"
        );
        assert_eq!(value, expected, "{text} {format}");
    }
    assert_eq!(scan!("  ", "%[a-z]", a), (Ok(None), 2));
}

#[test]
fn 書式の空白と文字を照合する() {
    let (mut a, mut b) = (0, 0);
    assert_eq!(scan!("(1 , 2)", "(%d ,%d)", a, b), (Ok(Some(2)), 7));
    assert_eq!((a, b), (1, 2));
    // 書式の空白は、空白がなくても一致する。
    assert_eq!(scan!("1,\r\n\t 2", "%d , %d", a, b), (Ok(Some(2)), 7));
    // 一致しない文字は読み進めない。原典は1文字を読み飛ばし、次の変換を続ける。
    assert_eq!(scan!("1;2", "%d,%d", a, b), (Ok(Some(1)), 1));
    // 文字数の指定は、その変換だけに働く。
    for (text, format) in [("12:34", "%2d:%2d"), ("12 34", "%2d%2d")] {
        assert_eq!(scan!(text, format, a, b), (Ok(Some(2)), 5));
        assert_eq!((a, b), (12, 34));
    }
    assert_eq!(scan!("50%", "%d%%", a), (Ok(Some(1)), 3));
    assert_eq!(scan!("50 %7", "%d%%%d", a, b), (Ok(Some(2)), 5));
    assert_eq!(b, 7);
    assert_eq!(scan!("50", "%d%%", a), (Ok(Some(1)), 2));
    assert_eq!(scan!("abc", "abd"), (Ok(Some(0)), 2));
    assert_eq!(scan!("名前=3", "名前=%d", a), (Ok(Some(1)), 8));
    assert_eq!(scan!("1", ""), (Ok(Some(0)), 0));
}

#[test]
fn 読み捨てる変換は数えない() {
    let mut value = 0;
    assert_eq!(scan!("1 2 3", "%*d%d%*s", value), (Ok(Some(1)), 5));
    assert_eq!(value, 2);
    assert_eq!(
        scan!("99999999999999999999 1", "%*d%d", value).0,
        Ok(Some(1))
    );
    assert_eq!(scan!("a,5", "%*[^,],%d", value).0, Ok(Some(1)));
    assert_eq!(value, 5);
}

#[test]
fn 終端に達したら読めた数かnoneを返す() {
    let (mut a, mut b) = (0, 0);
    assert_eq!(scan!("1 ", "%d%d", a, b).0, Ok(Some(1)));
    assert_eq!(scan!("  \n", "%d", a).0, Ok(None));
    assert_eq!(scan!("ab", "abc%d", a).0, Ok(None));
    let mut file = open("1 2\n3 4\n");
    let mut rows = vec![];
    while let Some(count) = file.scanf("%d%d", &mut [&mut a, &mut b]).unwrap() {
        rows.push((count, a, b));
    }
    assert_eq!(rows, [(2, 1, 2), (2, 3, 4)]);
}

#[test]
fn 書式と引数の誤りは読む前に見つける() {
    let mut file = open("5 6");
    let mut number = 1;
    let mut text = String::new();
    let mut character = 'x';
    let mut float = 0.0_f32;
    let mut check = |format: &str, args: &mut [&mut dyn ScanfArg]| {
        let result = file.scanf(format, args);
        assert!(
            matches!(result, Err(FileError::InvalidScanfFormat { .. })),
            "{format}: {result:?}"
        );
        assert_eq!(file.tell(), 0);
    };
    for format in [
        "%",
        "%*",
        "%5",
        "%l",
        "%I64",
        "%n",
        "%p",
        "%q",
        "%[a",
        "%[^",
        "%[]",
        "%0d",
        "%99999999999999999999999d",
        "% d",
    ] {
        check(format, &mut [&mut number]);
    }
    check("%d%d", &mut [&mut number]);
    check("%d", &mut []);
    check("%*d", &mut [&mut number]);
    check("%d%s", &mut [&mut number, &mut float]);
    check("%d", &mut [&mut text]);
    check("%d", &mut [&mut float]);
    check("%f", &mut [&mut number]);
    check("%s", &mut [&mut character]);
    check("%2c", &mut [&mut character]);
    check("%c", &mut [&mut number]);
    check("%[a]", &mut [&mut character]);
    assert_eq!(number, 1);
    // 空のファイルでも、書式の誤りを見つける。
    assert!(open("").scanf("%n", &mut []).is_err());
}

// 非同期読み込み

#[test]
fn 別のスレッドで読む() {
    let mut file = open("0123456789");
    file.seek(SeekFrom::Start(2));
    let (mut file, data) = file.read_async(3).unwrap().wait().unwrap();
    assert_eq!(data, b"234");
    assert_eq!(file.getc(), Ok(Some('5')));
    // 終端までしか読まない。確保する大きさも、残りの大きさに限る。
    let (file, data) = file.read_async(usize::MAX).unwrap().wait().unwrap();
    assert_eq!(data, b"6789");
    assert!(file.eof());
    let (_, data) = file.read_async(1).unwrap().wait().unwrap();
    assert!(data.is_empty());
}

/// 許可が出るまで読み込みを止めるファイルと、許可を出す送信側を返す。
fn blocked_file(on_drop: Arc<AtomicBool>) -> (FileRead, mpsc::Sender<()>) {
    struct SetOnDrop(Arc<AtomicBool>);
    impl Drop for SetOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let (sender, receiver) = mpsc::channel();
    let guard = SetOnDrop(on_drop);
    let file = open_with_hook("abc", move |data, buffer| {
        let _ = &guard;
        receiver.recv().unwrap();
        data.read(buffer)
    });
    (file, sender)
}

#[test]
fn 読み終わるまでidle_chkはfalseを返す() {
    let is_closed = Arc::new(AtomicBool::new(false));
    let (file, sender) = blocked_file(Arc::clone(&is_closed));
    let task = file.read_async(3).unwrap();
    assert!(!task.idle_chk());
    sender.send(()).unwrap();
    while !task.idle_chk() {
        std::thread::yield_now();
    }
    let (file, data) = task.wait().unwrap();
    assert_eq!(data, b"abc");
    assert!(!is_closed.load(Ordering::Acquire));
    drop(file);
    assert!(is_closed.load(Ordering::Acquire));
}

#[test]
fn 途中で破棄すると読み込みを待って閉じる() {
    let is_closed = Arc::new(AtomicBool::new(false));
    let (file, sender) = blocked_file(Arc::clone(&is_closed));
    let task = file.read_async(3).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        sender.send(()).unwrap();
    });
    drop(task);
    assert!(is_closed.load(Ordering::Acquire));
    release.join().unwrap();
}

#[test]
fn 別のスレッドでの失敗とpanicをエラーにする() {
    let file = open_with_hook("abc", |_, _| Err(ErrorKind::PermissionDenied.into()));
    let error = file.read_async(3).unwrap().wait().unwrap_err();
    assert_eq!(io_kind(error), ErrorKind::PermissionDenied);

    let panicked = |message: &str| FileError::Panicked {
        message: message.to_owned(),
    };
    let file = open_with_hook("abc", |_, _| panic!("固定"));
    assert_eq!(
        file.read_async(3).unwrap().wait().unwrap_err(),
        panicked("固定")
    );
    let file = open_with_hook("abc", |data, _| panic!("位置{}", data.position()));
    assert_eq!(
        file.read_async(3).unwrap().wait().unwrap_err(),
        panicked("位置0")
    );
    // 破棄するともう一度panicする値。
    struct PanicOnDrop;
    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("破棄");
        }
    }
    let file = open_with_hook("abc", |_, _| std::panic::panic_any(PanicOnDrop));
    assert_eq!(
        file.read_async(3).unwrap().wait().unwrap_err(),
        panicked("文字列でないpanic")
    );
    // 破棄したときは、panicを伝えない。
    let file = open_with_hook("abc", |_, _| std::panic::panic_any(1));
    drop(file.read_async(3).unwrap());
}

// エラー

#[test]
fn エラーに原因とパスを含める() {
    use std::error::Error as _;

    let error = FileError::open("a/b.txt", io::Error::from_raw_os_error(2));
    assert_eq!(error.to_string(), "ファイル`a/b.txt`を開けません");
    let FileError::Open { source, .. } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(source.kind(), ErrorKind::NotFound);
    assert_eq!(source.raw_os_error(), Some(2));
    assert_eq!(
        error.source().unwrap().to_string(),
        io::Error::from_raw_os_error(2).to_string()
    );
    let other = FileIoError::from(io::Error::other("理由"));
    assert_eq!(
        (other.raw_os_error(), other.to_string()),
        (None, "理由".to_owned())
    );
}

// パス

#[cfg(windows)]
#[test]
fn windowsのパスをフルパスに変換する() {
    for (src, current_dir, expected) in [
        ("a.txt", r"C:\game", r"C:\game\a.txt"),
        ("a.txt", r"C:\game\", r"C:\game\a.txt"),
        ("a/b.txt", "C:/game/data", r"C:\game\data\a\b.txt"),
        (r".\a\.\b", r"C:\game", r"C:\game\a\b"),
        (r"..\a", r"C:\game\data", r"C:\game\a"),
        (r"a\..", r"C:\game", r"C:\game"),
        (r"..", r"C:\game", r"C:\"),
        (r"..\..\..\a", r"C:\game", r"C:\a"),
        (r"a\\b", r"C:\game", r"C:\game\a\b"),
        ("", r"C:\game", r"C:\game"),
        (r"D:\a\..\b", r"C:\game", r"D:\b"),
        ("D:a", r"C:\game", r"D:\a"),
        (r"D:\", r"C:\game", r"D:\"),
        (r"\a", r"C:\game", r"C:\a"),
        ("/a", r"C:\game", r"C:\a"),
        (r"\", r"C:\game", r"C:\"),
        (r"\\server\share\a\..\..\b", r"C:\game", r"\\server\share\b"),
        ("//server/share/a", r"C:\game", r"\\server\share\a"),
        (r"\a", r"\\server\share\b", r"\\server\share\a"),
        ("表\\ソ.txt", r"C:\予定", r"C:\予定\表\ソ.txt"),
        // 途中の名前は、ドライブ名とみなさない。
        (r"a\D:b", r"C:\game", r"C:\game\a\D:b"),
        (r".\D:b", r"C:\game", r"C:\game\D:b"),
        (r"C:\x\D:b", r"E:\", r"C:\x\D:b"),
        (r"a\b:stream", r"C:\game", r"C:\game\a\b:stream"),
        // フルパスなら、基準のフォルダーは使わない。
        (r"D:\a", "", r"D:\a"),
    ] {
        assert_eq!(
            convert_full_path(src, current_dir).unwrap().as_os_str(),
            expected,
            "{src} {current_dir}"
        );
    }
    for (src, current_dir) in [
        ("a", ""),
        ("a", "game"),
        (r"\a", "game"),
        ("a", r"\game"),
        ("a", "C:game"),
    ] {
        assert!(
            matches!(
                convert_full_path(src, current_dir),
                Err(crate::Error::InvalidArgument {
                    name: "current_dir",
                    ..
                })
            ),
            "{src} {current_dir}"
        );
    }
    for src in [
        r"\\server",
        "//server",
        r"\\",
        "//",
        r"\\server\\share",
        r"\\\server\share",
    ] {
        assert!(
            matches!(
                convert_full_path(src, r"C:\game"),
                Err(crate::Error::InvalidArgument { name: "src", .. })
            ),
            "{src}"
        );
    }
}

#[cfg(unix)]
#[test]
fn unixのパスをフルパスに変換する() {
    for (src, current_dir, expected) in [
        ("a/../b/./c", "/game", "/game/b/c"),
        ("../../..", "/game", "/"),
        ("/a", "", "/a"),
    ] {
        assert_eq!(
            convert_full_path(src, current_dir).unwrap().as_os_str(),
            expected
        );
    }
    assert!(convert_full_path("a", "game").is_err());
}
