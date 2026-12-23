//! ログ出力の試験。期待値は、原典の`DxLog.cpp`と`Windows/DxLogWin.cpp`の処理から決めた。

#![cfg(windows)]

mod common;

use std::{
    cell::Cell,
    fmt,
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Mutex,
    time::{Duration, Instant},
};

use dxrust::{
    CoreError,
    Dx,
    DxBuilder,
    Error,
    LogError,
    WindowError,
    testing::set_message_hook,
    windows::{
        Win32::{
            Foundation::{DBG_PRINTEXCEPTION_WIDE_C, SYSTEMTIME},
            System::{
                Diagnostics::Debug::{
                    AddVectoredExceptionHandler,
                    EXCEPTION_CONTINUE_EXECUTION,
                    EXCEPTION_CONTINUE_SEARCH,
                    EXCEPTION_POINTERS,
                    RemoveVectoredExceptionHandler,
                },
                SystemInformation::GetLocalTime,
            },
            UI::WindowsAndMessaging::{
                CreateWindowExW,
                DestroyWindow,
                UnregisterClassW,
                WINDOW_EX_STYLE,
                WINDOW_STYLE,
                WM_DESTROY,
            },
        },
        core::w,
    },
};

/// 試験ごとの空のフォルダー。破棄すると、中身ごと消す。
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("dxrust-log-{}-{name}", std::process::id()));
        // 強制終了した以前の実行が残したものがあれば消す。
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn log(&self) -> PathBuf {
        self.0.join("Log.txt")
    }

    /// フォルダーにあるファイルの名前を返す。
    fn files(&self) -> Vec<String> {
        std::fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// カレントディレクトリを変え、破棄すると元に戻す。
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

/// `directory`に`Log.txt`を作る設定。時刻は付け、ライブラリ自身のログも出力する。
fn logging(directory: &TempDir) -> DxBuilder {
    common::builder()
        .not_draw(true)
        .out_application_log_valid_flag(true)
        .application_log_save_directory(directory.path())
}

/// 利用者の文字列だけを、時刻なしで出力する設定。
fn plain(directory: &TempDir) -> DxBuilder {
    logging(directory)
        .out_application_system_log_valid_flag(false)
        .use_time_stamp_flag(false)
}

/// BOMを確かめて取り除いた内容を返す。
#[track_caller]
fn read(path: &Path) -> String {
    let bytes = std::fs::read(path).unwrap();
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").expect("BOMがない");
    String::from_utf8(text.to_vec()).unwrap()
}

/// 行の先頭の時刻を読む。
#[track_caller]
fn time_stamp(line: &str) -> u128 {
    line.split_once(':').unwrap().0.parse().unwrap()
}

#[test]
fn 出力した内容をすぐに読める() {
    let _lock = common::lock();
    let directory = TempDir::new("add");
    let dx = plain(&directory).init().unwrap();
    // 初期化した時点で、BOMだけのファイルがある。
    assert_eq!(std::fs::read(directory.log()).unwrap(), b"\xEF\xBB\xBF");
    assert_eq!(dx.log_file_add("日本語😀\n"), Ok(()));
    assert_eq!(read(&directory.log()), "日本語😀\r\n");
    assert_eq!(dx.log_file_fmt_add(format_args!("{}+{:02}", 1, 2)), Ok(()));
    assert_eq!(dx.app_log_add(format_args!("{}", 3)), Ok(()));
    assert_eq!(dx.app_log_add(format_args!("{}\n", 4)), Ok(()));
    assert_eq!(read(&directory.log()), "日本語😀\r\n1+02\r\n34\r\n");
    assert_eq!(dx.end(), Ok(()));
    assert_eq!(read(&directory.log()), "日本語😀\r\n1+02\r\n34\r\n");
}

#[test]
fn 改行を変換する() {
    let _lock = common::lock();
    let directory = TempDir::new("newline");
    let dx = plain(&directory).init().unwrap();
    // `\r\n`はそのままにし、その後の`\n`も変える。改行ではない`\r`も残す。
    dx.log_file_add("\na\r\nb\n\nc\rd\r\n").unwrap();
    assert_eq!(read(&directory.log()), "\r\na\r\nb\r\n\r\nc\rd\r\n");
    // 行の終わりは`\n`だけで判定する。
    dx.log_file_tab_add();
    dx.log_file_add("e\r").unwrap();
    dx.log_file_add("f").unwrap();
    assert!(read(&directory.log()).ends_with("\r\n\te\rf"));
}

#[test]
fn 長い文字列を切り詰めない() {
    let _lock = common::lock();
    let directory = TempDir::new("long");
    let dx = plain(&directory).init().unwrap();
    // 原典の書式付きの関数は、2048文字で切り詰める。
    let text = "あ".repeat(100_000);
    dx.log_file_fmt_add(format_args!("{text}")).unwrap();
    assert_eq!(read(&directory.log()), format!("{text}\r\n"));
}

#[test]
fn 行の先頭だけに字下げする() {
    let _lock = common::lock();
    let directory = TempDir::new("tab");
    let dx = plain(&directory).init().unwrap();
    // 0より小さくならない。
    dx.log_file_tab_sub();
    dx.log_file_add("0\n").unwrap();
    dx.log_file_tab_add();
    dx.log_file_add("1\n").unwrap();
    dx.log_file_tab_add();
    dx.log_file_add("2a").unwrap();
    // 行の途中には付けない。空の文字列は、行の状態を変えない。
    dx.log_file_add("").unwrap();
    dx.log_file_add("2b\n2c\n").unwrap();
    dx.log_file_add("").unwrap();
    dx.log_file_tab_sub();
    dx.log_file_add("1\n").unwrap();
    dx.log_file_tab_sub();
    dx.log_file_add("0").unwrap();
    assert_eq!(
        read(&directory.log()),
        "0\r\n\t1\r\n\t\t2a2b\r\n2c\r\n\t1\r\n0"
    );
}

#[test]
fn 初期化からの時間を付ける() {
    let _lock = common::lock();
    let directory = TempDir::new("time");
    let before = Instant::now();
    let dx = logging(&directory)
        .out_application_system_log_valid_flag(false)
        .init()
        .unwrap();
    std::thread::sleep(Duration::from_millis(60));
    dx.log_file_tab_add();
    dx.log_file_add("a").unwrap();
    dx.log_file_add("b\n").unwrap();
    std::thread::sleep(Duration::from_millis(60));
    dx.log_file_add("c\nd\n").unwrap();
    let elapsed = before.elapsed().as_millis();
    dx.set_use_time_stamp_flag(false);
    dx.log_file_add("e\n").unwrap();
    dx.set_use_time_stamp_flag(true);
    dx.log_file_add("f\n").unwrap();

    let text = read(&directory.log());
    let lines: Vec<&str> = text.split_terminator("\r\n").collect();
    assert_eq!(lines.len(), 5, "{text}");
    // 基準は、`init`を呼んでから戻るまでの間にある。差が60ms以上なら、ミリ秒に切り捨てた後の差も60以上である。
    let (first, second) = (time_stamp(lines[0]), time_stamp(lines[1]));
    assert!(first >= 60, "{first}");
    assert!(second >= first + 60, "{first}, {second}");
    assert!(second <= elapsed, "{second}, {elapsed}");
    assert_eq!(lines[0], format!("{first}:\tab"));
    assert_eq!(lines[1], format!("{second}:\tc"));
    assert_eq!(lines[2], "d");
    assert_eq!(lines[3], "\te");
    assert_eq!(lines[4], format!("{}:\tf", time_stamp(lines[4])));
}

#[test]
fn 既定ではカレントディレクトリに時刻とシステムのログを出力する() {
    let _lock = common::lock();
    let directory = TempDir::new("default");
    let _current = CurrentDir::change(directory.path());
    let dx = Dx::builder().not_draw(true).init().unwrap();
    assert_eq!(directory.files(), ["Log.txt"]);
    dx.log_file_add("利用者\n").unwrap();
    dx.end().unwrap();

    let text = read(&directory.log());
    let messages: Vec<&str> = text
        .split_terminator("\r\n")
        .map(|line| {
            time_stamp(line);
            line.split_once(':').unwrap().1
        })
        .collect();
    assert_eq!(
        messages,
        [
            concat!("dxrust ", env!("CARGO_PKG_VERSION"), "の初期化を始めます"),
            "初期化が終わりました",
            "利用者",
            "終了処理が終わりました",
        ]
    );
}

#[test]
fn 描画の情報を記録する() {
    let _lock = common::lock();
    let directory = TempDir::new("graphics");
    let dx = logging(&directory).not_draw(false).init().unwrap();
    let level = dx.direct3d11_feature_level().unwrap();
    let text = read(&directory.log());
    let expected = format!("Direct3D 11: 機能レベル{level:?}、WARP true\r\n");
    assert!(text.contains(&expected), "{text}");
}

#[test]
fn 作った後にカレントディレクトリを変えても同じファイルに書く() {
    let _lock = common::lock();
    let directory = TempDir::new("current");
    let other = TempDir::new("current-other");
    let _current = CurrentDir::change(directory.path());
    std::fs::create_dir("sub").unwrap();
    let dx = plain(&directory)
        .application_log_save_directory("sub")
        .application_log_file_name("ゲーム.log")
        .init()
        .unwrap();
    let _other = CurrentDir::change(other.path());
    dx.log_file_add("a").unwrap();
    assert_eq!(read(&directory.path().join("sub/ゲーム.log")), "a");
    assert_eq!(directory.files(), ["sub"]);
    assert_eq!(other.files(), [""; 0]);
}

/// 年から秒までを、比較できる値にする。
fn now() -> [u16; 6] {
    // SAFETY: 前提条件はない。
    let now: SYSTEMTIME = unsafe { GetLocalTime() };
    [
        now.wYear,
        now.wMonth,
        now.wDay,
        now.wHour,
        now.wMinute,
        now.wSecond,
    ]
}

#[test]
fn 日時を名前に付ける() {
    let _lock = common::lock();
    let directory = TempDir::new("date");
    let before = now();
    let dx = plain(&directory)
        .use_date_name_log_file(true)
        .init()
        .unwrap();
    let after = now();
    dx.log_file_add("a").unwrap();
    let files = directory.files();
    assert_eq!(files.len(), 1, "{files:?}");
    let date: Vec<u16> = files[0]
        .strip_prefix("Log")
        .unwrap()
        .strip_suffix(".txt")
        .unwrap()
        .split('_')
        .map(|value| value.parse().unwrap())
        .collect();
    let date: [u16; 6] = date.try_into().unwrap();
    assert!(
        before <= date && date <= after,
        "{before:?} {date:?} {after:?}"
    );
    // 桁をそろえない。
    let [year, month, day, hour, minute, second] = date;
    assert_eq!(
        files[0],
        format!("Log{year}_{month}_{day}_{hour}_{minute}_{second}.txt")
    );
    assert_eq!(read(&directory.path().join(&files[0])), "a");
}

/// 文字列にしようとするとpanicする値。
struct Unformattable;

impl fmt::Display for Unformattable {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
        panic!("書式の処理をした");
    }
}

#[test]
fn 出力を止めるとファイルを作らない() {
    let _lock = common::lock();
    let directory = TempDir::new("disabled");
    // 作らないので、フォルダーがなくても失敗しない。
    let dx = logging(&directory)
        .application_log_save_directory(directory.path().join("missing"))
        .out_application_log_valid_flag(false)
        .init()
        .unwrap();
    assert_eq!(dx.log_file_add("a\n"), Ok(()));
    assert_eq!(dx.log_file_fmt_add(format_args!("b")), Ok(()));
    assert_eq!(dx.app_log_add(format_args!("c")), Ok(()));
    // 書式の処理もしない。
    let text = Unformattable;
    assert_eq!(dx.log_file_fmt_add(format_args!("{text}")), Ok(()));
    assert_eq!(dx.app_log_add(format_args!("{text}")), Ok(()));
    assert_eq!(dx.end(), Ok(()));
    assert_eq!(directory.files(), [""; 0]);
}

#[test]
fn システムのログだけを止められる() {
    let _lock = common::lock();
    let directory = TempDir::new("system");
    let dx = plain(&directory).init().unwrap();
    dx.log_file_add("途中").unwrap();
    dx.log_file_tab_add();
    dx.set_out_application_system_log_valid_flag(true);
    dx.end().unwrap();
    // 利用者の行が途中なら、改行してから出力する。
    assert_eq!(
        read(&directory.log()),
        "途中\r\n\t終了処理が終わりました\r\n"
    );

    let dx = plain(&directory)
        .out_application_system_log_valid_flag(true)
        .init()
        .unwrap();
    dx.set_out_application_system_log_valid_flag(false);
    dx.end().unwrap();
    assert_eq!(
        read(&directory.log()),
        concat!(
            "dxrust ",
            env!("CARGO_PKG_VERSION"),
            "の初期化を始めます\r\n初期化が終わりました\r\n"
        )
    );
}

#[test]
fn 再初期化で作り直す() {
    let _lock = common::lock();
    let directory = TempDir::new("again");
    let dx = plain(&directory).init().unwrap();
    dx.log_file_tab_add();
    dx.log_file_add("1回目の途中").unwrap();
    // 二重の初期化は、動いている方のログを消さない。
    assert_eq!(
        plain(&directory).init().unwrap_err(),
        Error::AlreadyInitialized
    );
    assert_eq!(read(&directory.log()), "\t1回目の途中");
    drop(dx);

    // 内容、字下げ、行の状態を引き継がない。
    let dx = plain(&directory).init().unwrap();
    dx.log_file_add("2").unwrap();
    assert_eq!(read(&directory.log()), "2");
}

#[test]
fn ログファイルを作れなければ初期化に失敗する() {
    let _lock = common::lock();
    let directory = TempDir::new("create");
    let missing = directory.path().join("missing");
    let error = logging(&directory)
        .application_log_save_directory(&missing)
        .init()
        .unwrap_err();
    let Error::Log(LogError::CreateFile { path, source }) = &error else {
        panic!("{error:?}");
    };
    assert_eq!(*path, missing.join("Log.txt"));
    // HRESULT_FROM_WIN32(ERROR_PATH_NOT_FOUND)
    assert_eq!(source.code() as u32, 0x8007_0003);
    assert!(!Dx::is_init());

    // 相対パスで指定しても、絶対パスを返す。
    let current = CurrentDir::change(directory.path());
    let relative = logging(&directory)
        .application_log_save_directory("missing")
        .init()
        .unwrap_err();
    drop(current);
    assert_eq!(relative, error);
    assert_eq!(plain(&directory).init().unwrap().end(), Ok(()));
}

#[test]
fn 書き込みの失敗を返す() {
    let _lock = common::lock();
    let directory = TempDir::new("write");
    // HRESULT_FROM_WIN32(ERROR_LOCK_VIOLATION)
    let locked = |result: Result<(), Error>| match result {
        Err(Error::Log(LogError::Os(error))) => {
            assert_eq!(error.operation(), "WriteFile");
            assert_eq!(error.code() as u32, 0x8007_0021);
        }
        other => panic!("{other:?}"),
    };
    let dx = plain(&directory).init().unwrap();
    dx.log_file_tab_add();
    // ファイルの全体をロックすると、ほかのハンドルからの書き込みが失敗する。
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(directory.log())
        .unwrap();
    file.lock().unwrap();
    locked(dx.log_file_add("a"));
    locked(dx.log_file_fmt_add(format_args!("a")));
    locked(dx.app_log_add(format_args!("a")));
    file.unlock().unwrap();
    // 失敗した後も使える。書けていないので、行の先頭のままである。
    assert_eq!(dx.log_file_add("b"), Ok(()));
    assert_eq!(read(&directory.log()), "\tb");

    // システムのログの失敗は、終了関数が返す。終了処理は済んでいる。
    dx.set_out_application_system_log_valid_flag(true);
    file.lock().unwrap();
    locked(dx.end());
    assert!(!Dx::is_init());
    file.unlock().unwrap();
    assert_eq!(read(&directory.log()), "\tb");
}

#[test]
fn 初期化の失敗を記録する() {
    let _lock = common::lock();
    let directory = TempDir::new("init");
    let error = plain(&directory)
        .out_application_system_log_valid_flag(true)
        .not_draw(false)
        .use_direct3d11_warp_driver(false)
        .use_direct3d11_adapter_index(u32::MAX)
        .init()
        .unwrap_err();
    assert_eq!(
        error,
        Error::Graphics(dxrust::GraphicsError::AdapterNotFound)
    );
    assert_eq!(
        read(&directory.log()),
        concat!(
            "dxrust ",
            env!("CARGO_PKG_VERSION"),
            "の初期化を始めます\r\n",
            "初期化に失敗しました: 指定したグラフィックスアダプターがありません\r\n",
            "終了処理が終わりました\r\n"
        )
    );
}

#[test]
fn 名前にフォルダーを含められる() {
    let _lock = common::lock();
    let directory = TempDir::new("nested");
    std::fs::create_dir(directory.path().join("logs")).unwrap();
    let dx = plain(&directory)
        .application_log_file_name("logs/a.txt")
        .init()
        .unwrap();
    dx.log_file_add("a").unwrap();
    assert_eq!(read(&directory.path().join("logs/a.txt")), "a");
}

/// 終了関数の結果と、最後のログを返す。
fn end_and_read(dx: Dx, directory: &TempDir) -> (Result<(), Error>, String) {
    let result = dx.end();
    let text = read(&directory.log());
    let last = text.strip_suffix("\r\n").unwrap().rsplit("\r\n").next();
    (result, last.unwrap().to_owned())
}

#[test]
fn 終了処理の失敗を記録する() {
    let _lock = common::lock();
    let directory = TempDir::new("end");
    let dx = plain(&directory)
        .main_window_class_name("dxrust-log-end")
        .out_application_system_log_valid_flag(true)
        .init()
        .unwrap();
    // 同じクラスのウィンドウが残っていると、クラスの登録を解除できない。
    let class = w!("dxrust-log-end");
    // SAFETY: 文字列は終端付きである。ウィンドウプロシージャは、`Dx`に関連付けていない
    // ウィンドウのメッセージを既定の処理に渡す。
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            None,
            WINDOW_STYLE(0),
            0,
            0,
            10,
            10,
            None,
            None,
            None,
            None,
        )
    }
    .unwrap();
    let (result, last) = end_and_read(dx, &directory);
    // SAFETY: 上で作ったウィンドウを、同じスレッドで破棄し、残ったクラスを片付ける。
    unsafe {
        DestroyWindow(window).unwrap();
        UnregisterClassW(class, None).unwrap();
    }
    let Err(Error::Window(WindowError::Os(error))) = &result else {
        panic!("{result:?}");
    };
    // HRESULT_FROM_WIN32(ERROR_CLASS_HAS_WINDOWS)
    assert_eq!(error.code() as u32, 0x8007_0584);
    assert_eq!(last, format!("終了処理に失敗しました: {error}"));
}

#[test]
fn コールバックのpanicを終了処理の失敗として記録する() {
    let _lock = common::lock();
    let directory = TempDir::new("panic");
    let dx = plain(&directory)
        .out_application_system_log_valid_flag(true)
        .init()
        .unwrap();
    set_message_hook(&dx, |message, _| {
        if message == WM_DESTROY {
            panic!("破棄中");
        }
    });
    let (result, last) = end_and_read(dx, &directory);
    let message = "破棄中".to_owned();
    assert_eq!(result, Err(Error::CallbackPanicked { message }));
    assert_eq!(
        last,
        "終了処理に失敗しました: コールバックがpanicしました: 破棄中"
    );
}

#[test]
fn 不正な名前を受け付けない() {
    let _lock = common::lock();
    let directory = TempDir::new("name");
    let absolute = directory.path().join("a.txt");
    let absolute = absolute.to_str().unwrap();
    for name in ["", r"\a.txt", "/a.txt", "C:a.txt", absolute] {
        let result = plain(&directory).application_log_file_name(name).init();
        assert!(
            matches!(
                result,
                Err(Error::Core(CoreError::InvalidArgument {
                    name: "application_log_file_name",
                    ..
                }))
            ),
            "{name}: {result:?}"
        );
    }
    let result = plain(&directory)
        .application_log_file_name("a.txt")
        .use_date_name_log_file(true)
        .init();
    assert!(
        matches!(result, Err(Error::Core(CoreError::InvalidArgument { .. }))),
        "{result:?}"
    );
    // OSに渡せない名前。
    let result = plain(&directory).application_log_file_name("a\0b").init();
    assert!(
        matches!(result, Err(Error::Log(LogError::CreateFile { .. }))),
        "{result:?}"
    );
    assert_eq!(directory.files(), [""; 0]);
}

#[test]
fn 別のプログラムが作り直しても末尾に書く() {
    let _lock = common::lock();
    let directory = TempDir::new("share");
    let dx = plain(&directory).init().unwrap();
    dx.log_file_add("1つ目のプロセス\n").unwrap();
    // 同じフォルダーで起動した別のプロセスと同じように作り直す。
    std::fs::write(directory.log(), "\u{FEFF}2つ目\r\n").unwrap();
    dx.log_file_add("続き\n").unwrap();
    assert_eq!(read(&directory.log()), "2つ目\r\n続き\r\n");
    // 使っている間は削除できない。
    assert!(std::fs::remove_file(directory.log()).is_err());
    drop(dx);
    assert!(std::fs::remove_file(directory.log()).is_ok());
}

/// 書式の処理の中で、ログの関数を呼ぶか、失敗する値。
struct Reentrant<'a>(&'a Dx, bool);

impl fmt::Display for Reentrant<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        assert_eq!(self.0.log_file_add("内側\n"), Ok(()));
        if self.1 {
            return Err(fmt::Error);
        }
        f.write_str("外側")
    }
}

#[test]
fn 書式の処理から呼び出せて失敗を返せる() {
    let _lock = common::lock();
    let directory = TempDir::new("format");
    let dx = plain(&directory).init().unwrap();
    assert_eq!(
        dx.log_file_fmt_add(format_args!("{}", Reentrant(&dx, false))),
        Ok(())
    );
    for result in [
        dx.log_file_fmt_add(format_args!("a{}", Reentrant(&dx, true))),
        dx.app_log_add(format_args!("a{}", Reentrant(&dx, true))),
    ] {
        assert_eq!(result, Err(Error::Log(LogError::Format)));
    }
    assert_eq!(read(&directory.log()), "内側\r\n外側\r\n内側\r\n内側\r\n");
}

/// デバッガーに出力された文字列。
static DEBUG_OUTPUT: Mutex<Vec<String>> = Mutex::new(Vec::new());

thread_local! {
    static CAPTURE: Cell<bool> = const { Cell::new(false) };
    static REENTER: Cell<Option<Rc<Dx>>> = const { Cell::new(None) };
    static REENTER_RESULT: Cell<Option<Result<(), Error>>> = const { Cell::new(None) };
}

/// `OutputDebugStringW`が起こす例外から、文字列を取り出す。
unsafe extern "system" fn capture(info: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: OSが、有効な例外の情報を渡す。
    let record = unsafe { &*(*info).ExceptionRecord };
    if record.ExceptionCode != DBG_PRINTEXCEPTION_WIDE_C || !CAPTURE.get() {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    // SAFETY: この例外の引数は、終端を含む要素数と、UTF-16の文字列のアドレスである。
    let text = unsafe {
        std::slice::from_raw_parts(
            record.ExceptionInformation[1] as *const u16,
            record.ExceptionInformation[0],
        )
    };
    let text = String::from_utf16_lossy(text);
    // デバッガーへの出力の最中に、同じスレッドからログの関数を呼ぶ。
    if let Some(dx) = REENTER.take() {
        REENTER_RESULT.set(Some(dx.log_file_add("例外ハンドラー\n")));
    }
    DEBUG_OUTPUT
        .lock()
        .unwrap()
        .push(text.trim_end_matches('\0').to_owned());
    EXCEPTION_CONTINUE_EXECUTION
}

#[test]
fn デバッガーにも同じ内容を出力する() {
    let _lock = common::lock();
    let directory = TempDir::new("debug");
    let dx = Rc::new(plain(&directory).init().unwrap());
    dx.log_file_tab_add();
    // SAFETY: `capture`は、例外ハンドラーとして正しい型の関数である。
    let handler = unsafe { AddVectoredExceptionHandler(1, Some(capture)) };
    CAPTURE.set(true);
    let results = [dx.log_file_add("日本\n語"), dx.log_file_add("a\0b\n")];
    REENTER.set(Some(Rc::clone(&dx)));
    let outer = dx.log_file_add("外側\n");
    CAPTURE.set(false);
    // SAFETY: 上で登録したハンドラーを、1回だけ取り除く。
    unsafe { RemoveVectoredExceptionHandler(handler) };
    assert_eq!(results, [Ok(()), Ok(())]);
    assert_eq!(
        *DEBUG_OUTPUT.lock().unwrap(),
        [
            "\t日本\r\n語",
            "ab\r\n",
            "\t例外ハンドラー\r\n",
            "\t外側\r\n"
        ]
    );
    assert_eq!((outer, REENTER_RESULT.take()), (Ok(()), Some(Ok(()))));
    // ファイルにはヌル文字も書く。
    assert_eq!(
        read(&directory.log()),
        "\t日本\r\n語a\0b\r\n\t例外ハンドラー\r\n\t外側\r\n"
    );
}

#[test]
fn 既存のファイルを作り直す() {
    let _lock = common::lock();
    let directory = TempDir::new("existing");
    let mut file = File::create(directory.log()).unwrap();
    std::io::Write::write_all(&mut file, &[b'x'; 100]).unwrap();
    drop(file);
    let dx = plain(&directory).init().unwrap();
    dx.log_file_add("a").unwrap();
    assert_eq!(read(&directory.log()), "a");
}
