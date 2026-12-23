//! OSのファイルの読み込みと検索、読み込み方法の変更の試験です。
#![cfg(windows)]

mod common;

use std::{
    ffi::OsString,
    fs,
    io::{self, Cursor, ErrorKind},
    path::{Path, PathBuf},
    sync::{
        Arc,
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use dxrust::{
    CoreError,
    DateData,
    Dx,
    Error,
    FileError,
    FileInfo,
    FindIterator,
    Stream,
    StreamFunction,
};

/// 破棄すると削除する、試験ごとのフォルダー。
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "dxrust-試験-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let result = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            result.unwrap();
        }
    }
}

/// 破棄すると元に戻す、カレントディレクトリの変更。
struct CurrentDir(PathBuf);

impl CurrentDir {
    fn change(path: &Path) -> Self {
        let previous = std::env::current_dir().unwrap();
        std::env::set_current_dir(path).unwrap();
        Self(previous)
    }
}

impl Drop for CurrentDir {
    fn drop(&mut self) {
        std::env::set_current_dir(&self.0).unwrap();
    }
}

/// ウィンドウも描画も使わない`Dx`。
fn dx() -> Dx {
    common::builder()
        .not_win(true)
        .not_draw(true)
        .init()
        .unwrap()
}

fn file_error<T: std::fmt::Debug>(result: Result<T, Error>) -> FileError {
    match result.unwrap_err() {
        Error::Core(CoreError::File(error)) => error,
        error => panic!("{error:?}"),
    }
}

/// 検索結果を名前の順に並べる。
fn find(dx: &Dx, pattern: impl AsRef<Path>) -> Vec<FileInfo> {
    let mut files = dx.file_read_create_info(pattern).unwrap();
    files.sort_by(|a, b| a.name.cmp(&b.name));
    files
}

fn names(files: &[FileInfo]) -> Vec<&str> {
    files
        .iter()
        .map(|file| file.name.to_str().unwrap())
        .collect()
}

#[test]
fn ファイルを開いて読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.write("表示.txt", b"\x82\xa0\r\n12 3.5");
    let dx = dx();
    let mut file = dx.file_read_open(&path).unwrap();
    assert_eq!((file.size(), file.tell()), (10, 0));
    assert_eq!(file.gets().unwrap().as_deref(), Some("あ"));
    let (mut integer, mut float) = (0_u8, 0.0_f32);
    let count = file.scanf("%d%f", &mut [&mut integer, &mut float]);
    assert_eq!((count, integer, float), (Ok(Some(2)), 12, 3.5));
    assert!(file.eof());

    assert_eq!(dx.file_read_size(&path), Ok(10));
    assert_eq!(
        dx.file_read_fully_load(&path).unwrap(),
        b"\x82\xa0\r\n12 3.5"
    );
    let empty = dir.write("empty", "");
    assert_eq!(dx.file_read_size(&empty), Ok(0));
    assert_eq!(dx.file_read_fully_load(&empty), Ok(vec![]));

    let file = dx.file_read_open(&path).unwrap();
    let (_, data) = file.read_async(4).unwrap().wait().unwrap();
    assert_eq!(data, b"\x82\xa0\r\n");
}

#[test]
fn 開いたファイルはdxの終了後も読める() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.write("a", "abc");
    let dx = dx();
    let mut file = dx.file_read_open(path).unwrap();
    dx.end().unwrap();
    assert_eq!(file.gets().unwrap().as_deref(), Some("abc"));
}

#[test]
fn 相対パスはカレントディレクトリを基準にする() {
    let _lock = common::lock();
    let dir = TempDir::new();
    fs::create_dir(dir.0.join("data")).unwrap();
    dir.write("data/a.txt", "相対");
    let dx = dx();
    let _current = CurrentDir::change(&dir.0);
    assert_eq!(
        dx.file_read_fully_load("data/a.txt").unwrap(),
        "相対".as_bytes()
    );
    assert_eq!(names(&find(&dx, r"data\*")), ["a.txt"]);
}

#[test]
fn 開けないファイルをエラーにする() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    for (path, kind) in [
        (dir.0.join("none.txt"), ErrorKind::NotFound),
        (dir.0.join("none").join("a.txt"), ErrorKind::NotFound),
        (dir.0.clone(), ErrorKind::PermissionDenied),
        (dir.0.join("a\0b"), ErrorKind::InvalidInput),
    ] {
        for error in [
            file_error(dx.file_read_open(&path)),
            file_error(dx.file_read_size(&path)),
            file_error(dx.file_read_fully_load(&path)),
        ] {
            let FileError::Open {
                path: error_path,
                source,
            } = error
            else {
                panic!("{error:?}");
            };
            assert_eq!((error_path, source.kind()), (path.clone(), kind));
        }
    }
}

#[test]
fn 読んでいる間は書き込みと削除を許さない() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.write("a", "abc");
    let dx = dx();
    let file = dx.file_read_open(&path).unwrap();
    // ERROR_SHARING_VIOLATION
    let is_sharing_violation = |result: io::Result<()>| {
        assert_eq!(result.unwrap_err().raw_os_error(), Some(32));
    };
    is_sharing_violation(fs::write(&path, "x"));
    is_sharing_violation(fs::remove_file(&path));
    // 読み込みは同時にできる。
    assert_eq!(dx.file_read_fully_load(&path).unwrap(), b"abc");
    // 書き込み用に開いているファイルは開けない。
    drop(file);
    let writer = fs::OpenOptions::new().append(true).open(&path).unwrap();
    let FileError::Open { source, .. } = file_error(dx.file_read_open(&path)) else {
        panic!();
    };
    assert_eq!(source.raw_os_error(), Some(32));
    drop(writer);
    // 閉じれば削除できる。
    fs::remove_file(&path).unwrap();
}

#[test]
fn ワイルドカードで検索する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    dir.write("a1.txt", "12345");
    dir.write("a22.txt", "");
    dir.write("絵.png", "x");
    fs::create_dir(dir.0.join("sub")).unwrap();
    dir.write("sub/inner.txt", "");
    let dx = dx();

    let all = find(&dx, dir.0.join("*"));
    assert_eq!(names(&all), ["a1.txt", "a22.txt", "sub", "絵.png"]);
    let is_dir: Vec<_> = all.iter().map(|file| file.is_dir).collect();
    assert_eq!(is_dir, [false, false, true, false]);
    assert_eq!((all[0].size, all[1].size, all[3].size), (5, 0, 1));

    assert_eq!(
        names(&find(&dx, dir.0.join("*.txt"))),
        ["a1.txt", "a22.txt"]
    );
    assert_eq!(names(&find(&dx, dir.0.join("a?.txt"))), ["a1.txt"]);
    assert_eq!(names(&find(&dx, dir.0.join("A1.TXT"))), ["a1.txt"]);
    assert_eq!(names(&find(&dx, dir.0.join("sub"))), ["sub"]);
    assert_eq!(names(&find(&dx, dir.0.join("絵.*"))), ["絵.png"]);

    // 1つずつ取り出し、途中でやめられる。
    let mut files = dx.file_read_find(dir.0.join("*.txt")).unwrap();
    assert!(files.next().unwrap().is_ok());
    drop(files);
    let mut files = dx.file_read_find(dir.0.join("a1.*")).unwrap();
    assert!(files.next().is_some());
    assert!(files.next().is_none());
    assert!(files.next().is_none());
}

#[test]
fn 検索に合うものがない場合とフォルダーがない場合を区別する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    // 空のフォルダーには、自身と親のフォルダーだけがある。
    assert_eq!(find(&dx, dir.0.join("*")), []);
    assert_eq!(find(&dx, dir.0.join("*.txt")), []);
    for (pattern, kind) in [
        (dir.0.join("none").join("*"), ErrorKind::NotFound),
        (dir.0.join("a\0*"), ErrorKind::InvalidInput),
    ] {
        let expected = pattern.clone();
        for error in [
            file_error(dx.file_read_find(&pattern)),
            file_error(dx.file_read_create_info(&pattern)),
        ] {
            let FileError::Find { pattern, source } = error else {
                panic!("{error:?}");
            };
            assert_eq!((&pattern, source.kind()), (&expected, kind));
        }
    }
}

#[test]
fn 検索した日時がファイルの日時と一致する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.write("a", "");
    // FILETIMEの単位である100ナノ秒まで、上位と下位の32ビットの両方に値がある日時。
    let time = UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_700);
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(time).unwrap();
    drop(file);
    let dx = dx();
    let files = find(&dx, &path);
    assert_eq!(files[0].last_write_time, Some(time));
    let created = fs::metadata(&path).unwrap().created().unwrap();
    assert_eq!(files[0].creation_time, Some(created));
}

#[test]
fn 日時をpcのタイムゾーンで表す() {
    // 時差は最大で14時間のため、日付は1日しかずれない。
    let time = UNIX_EPOCH + Duration::from_secs(1_700_000_000); // 2023-11-14 22:13:20 UTC
    let date = DateData::from_system_time(time).unwrap();
    assert_eq!((date.year, date.mon, date.sec), (2023, 11, 20));
    assert!((14..=15).contains(&date.day), "{date:?}");
    assert!(DateData::from_system_time(SystemTime::now()).unwrap() > date);
}

/// 呼ばれた内容を記録し、固定の内容を返す読み込み方法。
#[derive(Default)]
struct Virtual {
    calls: Mutex<Vec<String>>,
}

impl Virtual {
    fn record(&self, name: &str, path: &Path) {
        let mut calls = self.calls.lock().unwrap();
        calls.push(format!("{name} {}", path.display()));
    }
}

impl StreamFunction for Virtual {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        self.record("open", path);
        if path == Path::new("none") {
            return Err(ErrorKind::NotFound.into());
        }
        Ok(Box::new(Cursor::new(b"virtual")))
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        Ok(PathBuf::from(r"V:\root"))
    }

    fn find(&self, pattern: &Path) -> io::Result<FindIterator> {
        self.record("find", pattern);
        let info = FileInfo {
            name: OsString::from("v"),
            is_dir: false,
            size: 7,
            creation_time: None,
            last_write_time: None,
        };
        Ok(Box::new(
            [Ok(info), Err(ErrorKind::BrokenPipe.into())].into_iter(),
        ))
    }
}

#[test]
fn 読み込み方法を変える() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.write("a", "real");
    let dx = dx();
    assert!(dx.stream_function_default());
    let default = dx.stream_function();
    let opened = dx.file_read_open(&path).unwrap();

    let custom = Arc::new(Virtual::default());
    dx.change_stream_function(Some(custom.clone()));
    assert!(!dx.stream_function_default());
    assert_eq!(dx.file_read_fully_load("x").unwrap(), b"virtual");
    assert_eq!(dx.file_read_size("y"), Ok(7));
    assert!(matches!(
        file_error(dx.file_read_open("none")),
        FileError::Open { .. }
    ));
    // 検索の途中の失敗も、条件とともに返す。
    let mut files = dx.file_read_find("*").unwrap();
    assert_eq!(files.next().unwrap().unwrap().name, "v");
    let FileError::Find { pattern, source } = file_error(files.next().unwrap()) else {
        panic!();
    };
    assert_eq!(
        (pattern.as_path(), source.kind()),
        (Path::new("*"), ErrorKind::BrokenPipe)
    );
    assert!(matches!(
        file_error(dx.file_read_create_info("*")),
        FileError::Find { .. }
    ));
    assert_eq!(
        *custom.calls.lock().unwrap(),
        ["open x", "open y", "open none", "find *", "find *"]
    );
    // すでに開いたファイルと、変更する前の方法は使える。
    assert_eq!(opened.fully_load().unwrap(), b"real");
    assert!(default.open(&path).is_ok());

    dx.change_stream_function(None);
    assert!(dx.stream_function_default());
    assert_eq!(dx.file_read_fully_load(&path).unwrap(), b"real");
    assert_eq!(Arc::strong_count(&custom), 1);
}

#[test]
fn 初期化前に読み込み方法を設定する() {
    let _lock = common::lock();
    let custom = Arc::new(Virtual::default());
    let dx = common::builder()
        .not_win(true)
        .not_draw(true)
        .stream_function(custom.clone())
        .init()
        .unwrap();
    assert!(!dx.stream_function_default());
    assert_eq!(dx.file_read_fully_load("x").unwrap(), b"virtual");
    // 終了すると手放す。
    dx.end().unwrap();
    assert_eq!(Arc::strong_count(&custom), 1);
}

#[test]
fn 読み込み方法の破棄がpanicしても終了処理を終える() {
    struct PanicOnDrop;
    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("破棄");
        }
    }
    impl StreamFunction for PanicOnDrop {
        fn open(&self, _: &Path) -> io::Result<Box<dyn Stream>> {
            Err(ErrorKind::Unsupported.into())
        }
        fn current_dir(&self) -> io::Result<PathBuf> {
            Err(ErrorKind::Unsupported.into())
        }
        fn find(&self, _: &Path) -> io::Result<FindIterator> {
            Err(ErrorKind::Unsupported.into())
        }
    }

    let _lock = common::lock();
    let dx = dx();
    dx.change_stream_function(Some(Arc::new(PanicOnDrop)));
    assert!(matches!(
        file_error(dx.convert_full_path("a", None)),
        FileError::Io { .. }
    ));
    // フルパスなら、カレントディレクトリは要らない。
    assert_eq!(
        dx.convert_full_path(r"C:\a", None),
        Ok(PathBuf::from(r"C:\a"))
    );
    assert_eq!(
        dx.convert_full_path("D:a", None),
        Ok(PathBuf::from(r"D:\a"))
    );
    assert_eq!(
        dx.end(),
        Err(Error::CallbackPanicked {
            message: "破棄".to_owned()
        })
    );
    assert!(!Dx::is_init());
}

#[test]
fn フルパスに変換する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let base = Some(Path::new(r"C:\game\data"));
    assert_eq!(
        dx.convert_full_path("../a.txt", base),
        Ok(PathBuf::from(r"C:\game\a.txt"))
    );
    assert!(matches!(
        dx.convert_full_path("a", Some(Path::new("game"))),
        Err(Error::Core(CoreError::InvalidArgument {
            name: "current_dir",
            ..
        }))
    ));
    // 省略すると、読み込み方法が返すフォルダーを使う。
    {
        let _current = CurrentDir::change(&dir.0);
        let expected = std::env::current_dir().unwrap().join("a");
        assert_eq!(dx.convert_full_path("./a", None), Ok(expected));
    }
    dx.change_stream_function(Some(Arc::new(Virtual::default())));
    assert_eq!(
        dx.convert_full_path("a", None),
        Ok(PathBuf::from(r"V:\root\a"))
    );
    assert_eq!(
        dx.convert_full_path(r"\a", None),
        Ok(PathBuf::from(r"V:\a"))
    );
}

#[test]
fn コールバックのpanicをフルパスの変換でも再開する() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    dxrust::testing::set_message_hook(&dx, |id, _| {
        // WM_APP
        assert_ne!(id, 0x8000, "フック");
    });
    let hwnd = dx.main_window_handle().unwrap();
    // SAFETY: ポインターを含まないメッセージを、このスレッドのウィンドウに送る。
    unsafe {
        dxrust::windows::Win32::UI::WindowsAndMessaging::SendMessageW(hwnd, 0x8000, None, None)
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        dx.convert_full_path("a", Some(Path::new(r"C:\")))
    }));
    assert!(result.is_err());
    assert!(dx.convert_full_path("a", Some(Path::new(r"C:\"))).is_ok());
}
