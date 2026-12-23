//! 時刻、乱数、クリップボード、リソース、OSとPCの情報の試験。
#![cfg(windows)]

mod common;

use std::{
    cell::Cell,
    ffi::c_void,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use dxrust::{
    CharCodeError,
    CharCodeFormat,
    CoreError,
    DateData,
    Dx,
    Error,
    FileError,
    FindIterator,
    RandHandle,
    ResourceId,
    Stream,
    StreamFunction,
    SystemError,
    conv_micro_seconds_to_sys_performance_count,
    conv_milli_seconds_to_sys_performance_count,
    conv_nano_seconds_to_sys_performance_count,
    conv_seconds_to_sys_performance_count,
    conv_sys_performance_count_to_micro_seconds,
    conv_sys_performance_count_to_milli_seconds,
    conv_sys_performance_count_to_nano_seconds,
    conv_sys_performance_count_to_seconds,
    now_sys_performance_count,
    sys_performance_frequency,
    testing::set_message_hook,
    windows::{
        Win32::{
            Foundation::{FreeLibrary, HANDLE, HGLOBAL, HMODULE},
            Graphics::{
                Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4},
                Gdi::{GetDC, GetDeviceCaps, LOGPIXELSX, LOGPIXELSY, ReleaseDC},
            },
            System::{
                DataExchange::{
                    CloseClipboard,
                    EmptyClipboard,
                    GetClipboardData,
                    OpenClipboard,
                    SetClipboardData,
                },
                LibraryLoader::{
                    BeginUpdateResourceW,
                    EndUpdateResourceW,
                    FindResourceW,
                    GetModuleHandleW,
                    LOAD_LIBRARY_AS_DATAFILE,
                    LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE,
                    LoadLibraryExW,
                    UpdateResourceW,
                },
                Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
                Ole::{CF_TEXT, CF_UNICODETEXT},
                Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
                Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
                Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
                SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX},
            },
            UI::WindowsAndMessaging::{
                CreateWindowExW,
                DestroyWindow,
                GetSystemMetrics,
                HWND_MESSAGE,
                SM_CMONITORS,
                WINDOW_EX_STYLE,
                WINDOW_STYLE,
                WM_APP,
                WM_CLOSE,
                WM_DESTROYCLIPBOARD,
                WM_RENDERFORMAT,
            },
        },
        core::{HSTRING, PCWSTR, w},
    },
};

fn not_win() -> Dx {
    common::builder().not_win(true).init().unwrap()
}

/// 描画を使わず、ウィンドウだけを作る。
fn window_only() -> Dx {
    common::builder().not_draw(true).init().unwrap()
}

fn os_error_operation(error: &Error) -> &'static str {
    match error {
        Error::System(SystemError::Os(error)) => error.operation(),
        _ => panic!("OSのエラーではない: {error:?}"),
    }
}

// 時刻とカウンター

fn raw_count() -> u64 {
    let mut count = 0;
    // SAFETY: `count`は書き込み可能である。
    unsafe { QueryPerformanceCounter(&mut count) }.unwrap();
    count as u64
}

fn raw_frequency() -> u64 {
    let mut frequency = 0;
    // SAFETY: `frequency`は書き込み可能である。
    unsafe { QueryPerformanceFrequency(&mut frequency) }.unwrap();
    frequency as u64
}

#[test]
fn カウンターの値を返す() {
    let frequency = u128::from(raw_frequency());
    assert_eq!(u128::from(sys_performance_frequency()), frequency);
    for (get, unit) in [
        (now_sys_performance_count as fn() -> u64, frequency),
        (dxrust::now_count, 1_000),
        (dxrust::now_hi_performance_count, 1_000_000),
    ] {
        let convert = |count: u64| u128::from(count) * unit / frequency;
        let before = convert(raw_count());
        let actual = u128::from(get());
        let after = convert(raw_count());
        assert!((before..=after).contains(&actual), "単位{unit}");
    }
}

#[test]
fn カウンターの値を時間に変換する() {
    let f = raw_frequency();
    assert_eq!(conv_sys_performance_count_to_seconds(3 * f - 1), 2);
    assert_eq!(conv_sys_performance_count_to_seconds(3 * f), 3);
    for (convert, unit) in [
        (
            conv_sys_performance_count_to_milli_seconds as fn(u64) -> u64,
            1_000,
        ),
        (conv_sys_performance_count_to_micro_seconds, 1_000_000),
        (conv_sys_performance_count_to_nano_seconds, 1_000_000_000),
    ] {
        assert_eq!(convert(0), 0);
        assert_eq!(convert(3 * f), 3 * unit);
        // 1カウント足りなければ、切り捨てられる。
        let expected = (u128::from(3 * f - 1) * u128::from(unit) / u128::from(f)) as u64;
        assert_eq!(convert(3 * f - 1), expected);
        assert!(expected < 3 * unit);
        // 途中の積は64ビットを超えるが、結果は収まる。
        let seconds = 1_u64 << 33;
        assert!(u128::from(seconds * f) * u128::from(unit) > u128::from(u64::MAX));
        assert_eq!(convert(seconds * f), seconds * unit);
    }
}

#[test]
fn 時間をカウンターの値に変換する() {
    let f = raw_frequency();
    assert_eq!(conv_seconds_to_sys_performance_count(3), 3 * f);
    for (convert, unit) in [
        (
            conv_milli_seconds_to_sys_performance_count as fn(u64) -> u64,
            1_000,
        ),
        (conv_micro_seconds_to_sys_performance_count, 1_000_000),
        (conv_nano_seconds_to_sys_performance_count, 1_000_000_000),
    ] {
        assert_eq!(convert(0), 0);
        assert_eq!(convert(3 * unit), 3 * f);
        assert_eq!(
            convert(unit - 1),
            (u128::from(f) * u128::from(unit - 1) / u128::from(unit)) as u64
        );
        let seconds = 1_u64 << 33;
        assert_eq!(convert(seconds * unit), seconds * f);
    }
}

#[test]
fn 変換の結果が収まらなければ最大値を返す() {
    // 周波数は1より大きく、10億より小さい。
    assert_eq!(conv_seconds_to_sys_performance_count(u64::MAX), u64::MAX);
    assert_eq!(
        conv_sys_performance_count_to_nano_seconds(u64::MAX),
        u64::MAX
    );
}

#[test]
fn 現在の日時を返す() {
    let local_time = || {
        // SAFETY: 前提条件はない。
        let time = unsafe { GetLocalTime() };
        DateData {
            year: time.wYear,
            mon: time.wMonth as u8,
            day: time.wDay as u8,
            hour: time.wHour as u8,
            min: time.wMinute as u8,
            sec: time.wSecond as u8,
        }
    };
    let before = local_time();
    let actual = dxrust::date_time();
    let after = local_time();
    assert!((before..=after).contains(&actual), "{actual:?}");
}

#[test]
fn 日時は新しいほど大きい() {
    let date = |year, mon, day, hour, min, sec| DateData {
        year,
        mon,
        day,
        hour,
        min,
        sec,
    };
    let sorted = [
        date(2025, 12, 31, 23, 59, 59),
        date(2026, 1, 31, 23, 59, 59),
        date(2026, 2, 1, 23, 59, 59),
        date(2026, 2, 2, 0, 59, 59),
        date(2026, 2, 2, 1, 0, 59),
        date(2026, 2, 2, 1, 1, 0),
        date(2026, 2, 2, 1, 1, 1),
    ];
    assert!(sorted.is_sorted_by(|a, b| a < b));
}

// 待機

#[test]
fn 指定した時間だけ待つ() {
    let _lock = common::lock();
    let dx = window_only();
    for milli_seconds in [0, 1, 4, 5, 60] {
        let start = Instant::now();
        dx.wait_timer(milli_seconds).unwrap();
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(milli_seconds.into()),
            "{milli_seconds}: {elapsed:?}"
        );
        // 単位の誤りを見つけるための、余裕のある上限。
        assert!(
            elapsed < Duration::from_secs(5),
            "{milli_seconds}: {elapsed:?}"
        );
    }
    // 余分に待たないこと。負荷の影響を避けるため、最も短い回で比べる。
    let shortest = (0..10)
        .map(|_| {
            let start = Instant::now();
            dx.wait_timer(5).unwrap();
            start.elapsed()
        })
        .min()
        .unwrap();
    assert!(shortest < Duration::from_millis(55), "{shortest:?}");
    drop(dx);
    let dx = not_win();
    let start = Instant::now();
    dx.wait_timer(30).unwrap();
    assert!(start.elapsed() >= Duration::from_millis(30));
}

#[test]
fn 待つ間にメッセージを処理する() {
    let _lock = common::lock();
    let dx = window_only();
    let received = Rc::new(Cell::new(0));
    let counter = Rc::clone(&received);
    set_message_hook(&dx, move |message, _| {
        if message == WM_APP {
            counter.set(counter.get() + 1);
        }
    });
    // 短い待機では処理しない。
    common::post(&dx, WM_APP, 0);
    dx.wait_timer(4).unwrap();
    assert_eq!(received.get(), 0);
    dx.wait_timer(30).unwrap();
    assert_eq!(received.get(), 1);
    // 待ち始めた後に届いたメッセージも処理する。
    let sender = common::post_later(&dx, Duration::from_millis(30), WM_APP, 0);
    let start = Instant::now();
    while received.get() == 1 && start.elapsed() < Duration::from_secs(10) {
        dx.wait_timer(200).unwrap();
    }
    assert_eq!(received.get(), 2);
    sender.join().unwrap();
}

#[test]
fn 終了するときは待機をやめる() {
    let _lock = common::lock();
    let dx = window_only();
    let start = Instant::now();
    let sender = common::post_later(&dx, Duration::from_millis(30), WM_CLOSE, 0);
    dx.wait_timer(60_000).unwrap();
    assert!(start.elapsed() < Duration::from_secs(30));
    assert_eq!(dx.process_message(), Ok(false));
    sender.join().unwrap();
}

#[test]
#[should_panic(expected = "コールバック")]
fn 待機中に起きたpanicを再開する() {
    let _lock = common::lock();
    let dx = window_only();
    set_message_hook(&dx, |message, _| {
        if message == WM_APP {
            panic!("コールバック");
        }
    });
    common::post(&dx, WM_APP, 0);
    let _ = dx.wait_timer(60_000);
}

// 乱数

#[test]
fn 初期値から決まる乱数を返す() {
    // 値の求め方は、`dxrust-core`の`random/tests.rs`を参照。
    let _lock = common::lock();
    let dx = not_win();
    dx.srand(1);
    assert_eq!(dx.mersenne_twister_rand(), 0xd3f6_b9e5);
    assert_eq!(dx.mersenne_twister_rand(), 0xef28_4157);
    dx.srand(1);
    let values: [u32; 6] = std::array::from_fn(|_| dx.rand(100));
    assert_eq!(values, [83, 94, 5, 13, 78, 34]);
}

#[test]
fn 乱数で決めた初期値の乱数列を作る() {
    let _lock = common::lock();
    let dx = not_win();
    dx.srand(1);
    // 0xd3f6b9e5 * 0x80000000 の上位32ビットが、初期値になる。
    let mut actual = dx.create_rand_handle();
    let mut expected = RandHandle::new(0x69fb_5cf2);
    for _ in 0..3 {
        assert_eq!(
            actual.mersenne_twister_rand(),
            expected.mersenne_twister_rand()
        );
    }
    // 作った乱数列を使っても、`Dx`の乱数列は進まない。
    assert_eq!(dx.mersenne_twister_rand(), 0xef28_4157);
}

#[test]
fn 初期化のたびに異なる乱数列になる() {
    let _lock = common::lock();
    let values = || -> [u32; 4] {
        let dx = not_win();
        std::array::from_fn(|_| dx.mersenne_twister_rand())
    };
    assert_ne!(values(), values());
}

// クリップボード

const TEXT: u32 = CF_UNICODETEXT.0 as u32;

/// 開いているクリップボードに、`bytes`を直接書く。
///
/// `format`の内容として`bytes`が正しいことを、呼び出し側が確かめる。
unsafe fn set_raw_data(format: u32, bytes: &[u8]) {
    // SAFETY: 確保した大きさだけを書き、所有権をクリップボードに渡す。
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
        let address = GlobalLock(memory).cast::<u8>();
        assert!(!address.is_null());
        address.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        let _ = GlobalUnlock(memory);
        SetClipboardData(format, Some(HANDLE(memory.0))).unwrap();
    }
}

/// ほかのアプリが使い終わるのを待って、クリップボードを開く。
fn open_raw_clipboard(dx: &Dx) {
    let hwnd = dx.main_window_handle().unwrap();
    let start = Instant::now();
    // SAFETY: このスレッドのウィンドウで開く。
    while let Err(error) = unsafe { OpenClipboard(Some(hwnd)) } {
        assert!(start.elapsed() < Duration::from_secs(10), "{error}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// クリップボードを空にし、`data`があれば書く。
fn replace_raw_clipboard(dx: &Dx, data: Option<(u32, &[u8])>) {
    open_raw_clipboard(dx);
    // SAFETY: このスレッドが開いている。試験が渡すデータは、文字の形式である。
    unsafe {
        EmptyClipboard().unwrap();
        if let Some((format, bytes)) = data {
            set_raw_data(format, bytes);
        }
        CloseClipboard().unwrap();
    }
}

/// クリップボードのUTF-16の内容を、終端も含めて直接読む。
fn read_raw_clipboard(dx: &Dx) -> Vec<u16> {
    open_raw_clipboard(dx);
    // SAFETY: このスレッドが開いている間に、固定したメモリの大きさだけを読む。
    unsafe {
        let memory = HGLOBAL(GetClipboardData(TEXT).unwrap().0);
        let address = GlobalLock(memory).cast::<u16>();
        assert!(!address.is_null());
        let units = std::slice::from_raw_parts(address, GlobalSize(memory) / 2);
        let end = units.iter().position(|unit| *unit == 0).unwrap();
        let units = units[..=end].to_vec();
        let _ = GlobalUnlock(memory);
        CloseClipboard().unwrap();
        units
    }
}

fn utf16(units: &[u16]) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
}

#[test]
fn クリップボードに文字列を格納する() {
    let _lock = common::lock();
    let dx = window_only();
    replace_raw_clipboard(&dx, None);
    dx.set_clipboard_text("aあ😀\r\n").unwrap();
    assert_eq!(
        read_raw_clipboard(&dx),
        [0x61, 0x3042, 0xD83D, 0xDE00, 0x0D, 0x0A, 0]
    );
    // 前の内容は残らない。
    dx.set_clipboard_text("b").unwrap();
    assert_eq!(read_raw_clipboard(&dx), [0x62, 0]);
    dx.set_clipboard_text("").unwrap();
    assert_eq!(read_raw_clipboard(&dx), [0]);
}

#[test]
fn クリップボードの文字列を取得する() {
    let _lock = common::lock();
    let dx = window_only();
    let get = |format: u32, bytes: &[u8]| {
        replace_raw_clipboard(&dx, Some((format, bytes)));
        dx.clipboard_text()
    };
    let text = |text: &str| Ok(Some(text.to_owned()));
    assert_eq!(
        get(TEXT, &utf16(&[0x61, 0x3042, 0xD83D, 0xDE00, 0])),
        text("aあ😀")
    );
    assert_eq!(get(TEXT, &utf16(&[0])), text(""));
    // 終端より後は読まない。
    assert_eq!(get(TEXT, &utf16(&[0x61, 0, 0x62, 0])), text("a"));
    // ANSIの文字列は、OSがUTF-16に変換する。
    assert_eq!(get(CF_TEXT.0.into(), b"abc\0"), text("abc"));
}

#[test]
fn 文字列がなければnoneを返す() {
    let _lock = common::lock();
    let dx = window_only();
    replace_raw_clipboard(&dx, None);
    assert_eq!(dx.clipboard_text(), Ok(None));
    // 文字列ではない、アプリが定義する形式(CF_PRIVATEFIRST)。
    replace_raw_clipboard(&dx, Some((0x200, b"abcd")));
    assert_eq!(dx.clipboard_text(), Ok(None));
}

#[test]
fn 壊れた文字列はエラーにする() {
    let _lock = common::lock();
    let dx = window_only();
    replace_raw_clipboard(&dx, Some((TEXT, &utf16(&[0x61, 0xD83D, 0x62, 0]))));
    assert_eq!(
        dx.clipboard_text(),
        Err(Error::Core(CoreError::CharCode(
            CharCodeError::InvalidSequence {
                format: CharCodeFormat::Utf16Le,
                offset: 2,
            }
        )))
    );
}

#[test]
fn ヌル文字を含む文字列は格納しない() {
    let _lock = common::lock();
    let dx = window_only();
    dx.set_clipboard_text("元の内容").unwrap();
    assert!(matches!(
        dx.set_clipboard_text("a\0b"),
        Err(Error::Core(CoreError::InvalidArgument { name: "text", .. }))
    ));
    assert_eq!(dx.clipboard_text(), Ok(Some("元の内容".to_owned())));
}

#[test]
fn ウィンドウがなくてもクリップボードを使える() {
    let _lock = common::lock();
    let dx = not_win();
    dx.set_clipboard_text("ウィンドウなし").unwrap();
    assert_eq!(dx.clipboard_text(), Ok(Some("ウィンドウなし".to_owned())));
}

/// 別のスレッドのウィンドウで、クリップボードを開いたままにする。
///
/// 返した送信側を破棄するか、`limit`が過ぎると閉じる。
fn hold_clipboard(limit: Duration) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (release, released) = mpsc::channel::<()>();
    let (opened, wait_opened) = mpsc::channel();
    let holder = std::thread::spawn(move || {
        // SAFETY: OSが用意しているクラスで、メッセージ専用のウィンドウを作り、同じスレッドで破棄する。
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap();
            let start = Instant::now();
            while let Err(error) = OpenClipboard(Some(hwnd)) {
                assert!(start.elapsed() < Duration::from_secs(10), "{error}");
                std::thread::sleep(Duration::from_millis(10));
            }
            opened.send(()).unwrap();
            let _ = released.recv_timeout(limit);
            CloseClipboard().unwrap();
            DestroyWindow(hwnd).unwrap();
        }
    });
    wait_opened.recv().unwrap();
    (release, holder)
}

#[test]
fn 使用中のクリップボードが空くのを待つ() {
    let _lock = common::lock();
    let dx = window_only();
    let (_release, holder) = hold_clipboard(Duration::from_millis(15));
    dx.set_clipboard_text("待った").unwrap();
    holder.join().unwrap();
    assert_eq!(dx.clipboard_text(), Ok(Some("待った".to_owned())));
}

#[test]
fn クリップボードが空かなければエラーにする() {
    let _lock = common::lock();
    let dx = window_only();
    dx.set_clipboard_text("元の内容").unwrap();
    let (release, holder) = hold_clipboard(Duration::from_secs(30));
    let start = Instant::now();
    let set = dx.set_clipboard_text("失敗").unwrap_err();
    // 約0.1秒でやめる。上限には、負荷による遅れの余裕を持たせる。
    assert!(start.elapsed() < Duration::from_millis(700));
    let get = dx.clipboard_text().unwrap_err();
    drop(release);
    holder.join().unwrap();
    assert_eq!(os_error_operation(&set), "OpenClipboard");
    assert_eq!(os_error_operation(&get), "OpenClipboard");
    assert_eq!(dx.clipboard_text(), Ok(Some("元の内容".to_owned())));
}

#[test]
#[should_panic(expected = "破棄の通知")]
fn 格納中に起きたpanicを再開する() {
    let _lock = common::lock();
    let dx = window_only();
    dx.set_clipboard_text("1回目").unwrap();
    set_message_hook(&dx, |message, _| {
        if message == WM_DESTROYCLIPBOARD {
            panic!("破棄の通知");
        }
    });
    // 前の内容を格納したこのウィンドウに、破棄が通知される。
    let _ = dx.set_clipboard_text("2回目");
}

#[test]
#[should_panic(expected = "描画の要求")]
fn 取得中に起きたpanicを再開する() {
    let _lock = common::lock();
    let dx = window_only();
    set_message_hook(&dx, |message, _| {
        if message == WM_RENDERFORMAT {
            panic!("描画の要求");
        }
    });
    open_raw_clipboard(&dx);
    // SAFETY: このスレッドが開いている。データを渡さず、必要になったときに用意すると伝える。
    unsafe {
        EmptyClipboard().unwrap();
        // 成功しても無効なハンドルが返るため、`Result`は成否を表さない。
        let _ = SetClipboardData(TEXT, None);
        CloseClipboard().unwrap();
    }
    // 内容を用意するように、このウィンドウに通知される。
    let _ = dx.clipboard_text();
}

// iniファイル

/// 破棄すると消える、一時ファイルのパス。
struct TempFile(PathBuf);

impl TempFile {
    fn new(name: &str) -> Self {
        Self(std::env::temp_dir().join(format!("dxrust-{}-{name}", std::process::id())))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn iniファイルを読む() {
    let _lock = common::lock();
    let dx = not_win();
    let file = TempFile::new("設定.ini");
    // 「[音]」と「曲=ゾ」をShift_JISで書いたもの。
    std::fs::write(&file.0, b"[\x89\xb9]\r\n\x8b\xc8=\x83\x5d\r\nvolume=80\r\n").unwrap();
    let profile = dx
        .open_private_profile(&file.0, CharCodeFormat::ShiftJis)
        .unwrap();
    assert_eq!(profile.string("音", "曲"), Some("ゾ"));
    assert_eq!(profile.int("音", "volume"), Some(80));

    assert!(matches!(
        dx.open_private_profile(&file.0, CharCodeFormat::Utf8),
        Err(Error::Core(CoreError::CharCode(
            CharCodeError::InvalidSequence { offset: 1, .. }
        )))
    ));
}

#[test]
fn iniファイルがなければエラーにする() {
    let _lock = common::lock();
    let dx = not_win();
    let file = TempFile::new("none.ini");
    match dx.open_private_profile(&file.0, CharCodeFormat::Utf8) {
        Err(Error::Core(CoreError::File(FileError::Open { path, source }))) => {
            assert_eq!(path, file.0);
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        }
        other => panic!("{other:?}"),
    }
}

/// どのファイルも、同じ内容として開く。
struct FixedFile(&'static [u8]);

impl StreamFunction for FixedFile {
    fn open(&self, _path: &Path) -> std::io::Result<Box<dyn Stream>> {
        Ok(Box::new(std::io::Cursor::new(self.0)))
    }

    fn current_dir(&self) -> std::io::Result<PathBuf> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    fn find(&self, _pattern: &Path) -> std::io::Result<FindIterator> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

#[test]
fn iniファイルにも読み込み方法の変更を適用する() {
    let _lock = common::lock();
    let dx = not_win();
    dx.change_stream_function(Some(Arc::new(FixedFile(b"[a]\nk=5\n"))));
    let profile = dx
        .open_private_profile("none.ini", CharCodeFormat::Utf8)
        .unwrap();
    assert_eq!(profile.int("a", "k"), Some(5));
}

// リソース

const STAGE: &[u8] = b"stage\0data";
const TITLE: &[u8] = &[0, 1, 2, 0xFF];
/// 子プロセスとして動いていることを示す環境変数。
const CHILD: &str = "DXRUST_RESOURCE_CHILD";

/// 番号を、`MAKEINTRESOURCEW`と同じ形にする。
fn id(id: u16) -> PCWSTR {
    PCWSTR(std::ptr::without_provenance(id.into()))
}

/// この実行ファイルを複製し、試験用のリソースを埋め込む。
fn executable_with_resources(name: &str) -> TempFile {
    let file = TempFile::new(name);
    std::fs::copy(std::env::current_exe().unwrap(), &file.0).unwrap();
    // SAFETY: 名前と種類は、番号か終端付きの文字列で、データは呼び出しの間有効である。
    unsafe {
        let update = BeginUpdateResourceW(&HSTRING::from(file.0.as_path()), true).unwrap();
        for (kind, name, data) in [
            (w!("MAP"), w!("STAGE1"), STAGE),
            (id(10), id(101), TITLE),
            (id(10), w!("MAP"), b"swapped"),
            (id(10), id(0x1234), b"large id"),
            (id(10), w!("EMPTY"), b"-"),
        ] {
            let address = data.as_ptr().cast::<c_void>();
            UpdateResourceW(update, kind, name, 0, Some(address), data.len() as u32).unwrap();
        }
        EndUpdateResourceW(update, false).unwrap();
    }
    file
}

fn assert_resources(dx: &Dx) {
    assert_eq!(dx.resource_info("STAGE1", "MAP"), Ok(STAGE));
    // 大文字と小文字を区別しない。
    assert_eq!(dx.resource_info("stage1", "map"), Ok(STAGE));
    assert_eq!(dx.resource_info(101, 10), Ok(TITLE));
    assert_eq!(dx.resource_info(0x1234, 10), Ok(&b"large id"[..]));
    assert_eq!(
        dx.resource_info(ResourceId::Name("MAP"), ResourceId::Id(10)),
        Ok(&b"swapped"[..])
    );
    // 種類と名前の両方が一致しなければならない。
    for (name, kind) in [
        (ResourceId::Id(101), ResourceId::Name("MAP")),
        (ResourceId::Id(102), ResourceId::Id(10)),
        (ResourceId::Name("STAGE1"), ResourceId::Id(10)),
        (ResourceId::Name(""), ResourceId::Name("")),
        (ResourceId::Id(0), ResourceId::Id(0)),
    ] {
        let error = dx.resource_info(name, kind).unwrap_err();
        assert_eq!(os_error_operation(&error), "FindResourceW");
    }
}

#[test]
fn 指定したモジュールのリソースを読む() {
    let _lock = common::lock();
    let file = executable_with_resources("module.exe");
    // SAFETY: データとして読むだけで、コードは実行しない。`dx`を破棄した後に解放する。
    unsafe {
        let module: HMODULE = LoadLibraryExW(
            &HSTRING::from(file.0.as_path()),
            None,
            LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE,
        )
        .unwrap();
        let dx = not_win();
        dx.set_resource_module(Some(module));
        assert_resources(&dx);
        // 既定値の実行ファイルに戻す。このファイルには、試験用のリソースがない。
        dx.set_resource_module(None);
        let error = dx.resource_info("STAGE1", "MAP").unwrap_err();
        assert_eq!(os_error_operation(&error), "FindResourceW");
        drop(dx);
        FreeLibrary(module).unwrap();
    }
}

#[test]
fn 既定では実行ファイルのリソースを読む() {
    let _lock = common::lock();
    if std::env::var_os(CHILD).is_some() {
        assert_resources(&not_win());
        println!("{CHILD}");
        return;
    }
    // リソースを埋め込んだ複製で、この試験だけを実行する。
    let file = executable_with_resources("child.exe");
    let output = Command::new(&file.0)
        .args([
            "既定では実行ファイルのリソースを読む",
            "--exact",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains(CHILD), "{stdout}");
}

#[test]
fn 空のリソースは空のスライスになる() {
    let _lock = common::lock();
    let file = executable_with_resources("empty.exe");
    let path = HSTRING::from(file.0.as_path());
    // 大きさが0のリソースは`UpdateResourceW`で作れないことがあるため、ファイルを直接書き換える。
    // SAFETY: データとして読むだけで、返された位置の計算が終わってから解放する。
    let offset = unsafe {
        let module = LoadLibraryExW(&path, None, LOAD_LIBRARY_AS_DATAFILE).unwrap();
        let resource = FindResourceW(Some(module), w!("EMPTY"), id(10));
        assert!(!resource.is_invalid());
        // データとして読み込むと、ファイルがそのまま配置され、ハンドルの下位2ビットに印が付く。
        let offset = resource.0 as usize - (module.0 as usize & !3);
        FreeLibrary(module).unwrap();
        offset
    };
    // `IMAGE_RESOURCE_DATA_ENTRY`の2つ目の値が、内容の大きさ。
    let mut bytes = std::fs::read(&file.0).unwrap();
    let size = &mut bytes[offset + 4..offset + 8];
    assert_eq!(size, 1_u32.to_le_bytes());
    size.fill(0);
    std::fs::write(&file.0, bytes).unwrap();

    // SAFETY: 同上。`dx`を破棄した後に解放する。
    unsafe {
        let module = LoadLibraryExW(&path, None, LOAD_LIBRARY_AS_DATAFILE).unwrap();
        let dx = not_win();
        dx.set_resource_module(Some(module));
        // 前の失敗でスレッドに残ったエラーコードを、空のリソースの失敗と取り違えないこと。
        assert!(dx.resource_info("NONE", 10).is_err());
        assert_eq!(dx.resource_info("EMPTY", 10), Ok(&[][..]));
        drop(dx);
        FreeLibrary(module).unwrap();
    }
}

#[test]
fn リソースの名前にヌル文字は使えない() {
    let _lock = common::lock();
    let dx = not_win();
    for (name, kind, argument) in [("a\0", "b", "name"), ("a", "b\0", "kind")] {
        match dx.resource_info(name, kind) {
            Err(Error::Core(CoreError::InvalidArgument { name, .. })) => {
                assert_eq!(name, argument);
            }
            other => panic!("{other:?}"),
        }
    }
}

// OSとPCの情報

#[test]
fn windowsのバージョンを返す() {
    let version = dxrust::window_os_version();
    let mut build = [0_u16; 16];
    let mut size = size_of_val(&build) as u32;
    // SAFETY: `build`は`size`バイトの書き込み可能な領域である。
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(build.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .unwrap();
    let build = String::from_utf16_lossy(&build[..size as usize / 2 - 1]);
    assert_eq!(version.build.to_string(), build);
    // Rustの標準ライブラリは、Windows 10以降を対象とする。
    assert_eq!((version.major, version.minor), (10, 0));
}

fn memory_status() -> MEMORYSTATUSEX {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status`は大きさを設定済みで、書き込み可能である。
    unsafe { GlobalMemoryStatusEx(&mut status) }.unwrap();
    status
}

#[test]
fn pcの情報を返す() {
    let _lock = common::lock();
    let dx = not_win();
    let info = dx.pc_info().unwrap();
    assert_eq!(info.os_version, dxrust::window_os_version());
    assert_eq!(info.total_memory, memory_status().ullTotalPhys);
    assert!(info.free_memory > 0 && info.free_memory < info.total_memory);
    assert_eq!(info.video, None);
}

#[test]
fn グラフィックスアダプターの情報を返す() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let video = dx.pc_info().unwrap().video.unwrap();
    let luid = dx.direct3d11_adapter_luid().unwrap();
    let luid = dxrust::windows::Win32::Foundation::LUID {
        LowPart: luid.low_part,
        HighPart: luid.high_part,
    };
    // SAFETY: 引数は数値だけである。
    let desc = unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1().unwrap();
        let adapter: IDXGIAdapter = factory.EnumAdapterByLuid(luid).unwrap();
        adapter.GetDesc().unwrap()
    };
    let name = String::from_utf16_lossy(&desc.Description);
    assert_eq!(Some(video.name.as_str()), name.split('\0').next());
    assert!(!video.name.is_empty());
    assert_eq!(video.total_memory, desc.DedicatedVideoMemory as u64);
}

#[cfg(target_arch = "x86_64")]
#[test]
fn cpuの情報を返す() {
    use std::arch::x86_64::{__cpuid, _rdtsc};

    let _lock = common::lock();
    let info = not_win().pc_info().unwrap();

    let name: Vec<u8> = (0x8000_0002..=0x8000_0004)
        .flat_map(|leaf| {
            let part = __cpuid(leaf);
            [part.eax, part.ebx, part.ecx, part.edx]
        })
        .flat_map(u32::to_le_bytes)
        .take_while(|byte| *byte != 0)
        .collect();
    assert_eq!(info.cpu_name, String::from_utf8(name).unwrap().trim());

    let edx = __cpuid(1).edx;
    assert_eq!(dxrust::use_mmx_flag(), edx & (1 << 23) != 0);
    assert_eq!(dxrust::use_sse_flag(), edx & (1 << 25) != 0);
    assert_eq!(dxrust::use_sse2_flag(), edx & (1 << 26) != 0);

    // 原典と同じく、タイムスタンプカウンターが0.1秒に進む数から周波数を求める。
    // SAFETY: x86-64のCPUには、必ずこの命令がある。
    let count = || unsafe { _rdtsc() };
    let (start, start_count) = (Instant::now(), count());
    std::thread::sleep(Duration::from_millis(100));
    let (elapsed, elapsed_count) = (start.elapsed(), count() - start_count);
    let measured = elapsed_count as f64 / elapsed.as_secs_f64() / 1e6;
    let ratio = f64::from(info.cpu_speed) / measured;
    // OSの値は起動時の測定値なので、測り方の違いとして5%まで認める。
    assert!(
        (0.95..=1.05).contains(&ratio),
        "{} {measured}",
        info.cpu_speed
    );
}

#[test]
fn 電池の残量を返す() {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status`は書き込み可能である。
    unsafe { GetSystemPowerStatus(&mut status) }.unwrap();
    let percent = dxrust::battery_life_percent().unwrap();
    match (status.ACLineStatus, status.BatteryLifePercent) {
        (1, _) => assert_eq!(percent, Some(100)),
        (_, 255) => assert_eq!(percent, None),
        (_, expected) => assert_eq!(percent, Some(expected)),
    }
}

#[test]
fn インスタンスハンドルを返す() {
    // SAFETY: 名前を渡さず、実行ファイル自身のハンドルを得る。
    let expected = unsafe { GetModuleHandleW(None) }.unwrap();
    assert_eq!(dxrust::task_instance().unwrap().0, expected.0);
}

#[test]
fn モニターのdpiを返す() {
    let _lock = common::lock();
    let dx = not_win();
    // SAFETY: 画面全体のデバイスコンテキストを得て、使った後に解放する。
    let (expected, count) = unsafe {
        let hdc = GetDC(None);
        let x = GetDeviceCaps(Some(hdc), LOGPIXELSX) as u32;
        let y = GetDeviceCaps(Some(hdc), LOGPIXELSY) as u32;
        ReleaseDC(None, hdc);
        ((x, y), GetSystemMetrics(SM_CMONITORS) as usize)
    };
    assert_eq!(dx.monitor_dpi(None), Ok(expected));
    for index in 0..count {
        let (x, y) = dx.monitor_dpi(Some(index)).unwrap();
        assert!(x >= 96 && y >= 96, "{index}: {x} {y}");
    }
    for index in [count, usize::MAX] {
        assert_eq!(
            dx.monitor_dpi(Some(index)),
            Err(Error::System(SystemError::MonitorNotFound))
        );
    }
}
