//! 初期化、終了、1プロセスに1つという制限、ハンドルの寿命の試験。

#![cfg(windows)]

mod common;

use std::{cell::Cell, rc::Rc};

use dxrust::{
    Dx,
    Error,
    GraphicsError,
    WindowError,
    testing::Probe,
    windows::Win32::{
        Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK},
        System::Com::{
            COINIT_APARTMENTTHREADED,
            COINIT_MULTITHREADED,
            CoInitializeEx,
            CoUninitialize,
        },
        UI::WindowsAndMessaging::{IsWindow, UnregisterClassW},
    },
};

/// 呼び出したスレッドが、どのアパートメントにも属していないかを調べる。
fn com_is_uninitialized() -> bool {
    // SAFETY: 成功した場合は、同じスレッドですぐに終了する。
    unsafe {
        let result = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if result.is_ok() {
            CoUninitialize();
        }
        assert!(
            result == S_OK || result == S_FALSE,
            "予期しない結果: {result:?}"
        );
        result == S_OK
    }
}

#[test]
fn 初期化してから終了するまでの状態() {
    let _lock = common::lock();
    assert!(!Dx::is_init());
    let dx = common::builder().init().unwrap();
    assert!(Dx::is_init());
    let hwnd = dx.main_window_handle().unwrap();
    // SAFETY: ハンドルの有効性を調べるだけである。
    assert!(unsafe { IsWindow(Some(hwnd)) }.as_bool());

    assert_eq!(dx.end(), Ok(()));
    assert!(!Dx::is_init());
    // SAFETY: 上と同じ。
    assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
}

#[test]
fn 同時に2つ目を初期化できない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert_eq!(
        common::builder().init().unwrap_err(),
        Error::AlreadyInitialized
    );
    // 別のスレッドからも初期化できない。
    let other = std::thread::spawn(|| common::builder().init().map(drop));
    assert_eq!(other.join().unwrap(), Err(Error::AlreadyInitialized));

    // 失敗した初期化は、動いている方に影響しない。
    assert!(Dx::is_init());
    assert_eq!(dx.process_message(), Ok(true));
    assert_eq!(dx.screen_flip(), Ok(()));
}

#[test]
fn 終了後に再初期化できる() {
    let _lock = common::lock();
    for _ in 0..3 {
        let dx = common::builder().init().unwrap();
        assert_eq!(dx.process_message(), Ok(true));
        assert_eq!(dx.screen_flip(), Ok(()));
        drop(dx);
        assert!(!Dx::is_init());
    }
}

#[test]
fn 別のスレッドでも再初期化できる() {
    let _lock = common::lock();
    common::builder().init().unwrap().end().unwrap();
    std::thread::spawn(|| {
        let dx = common::builder().init().unwrap();
        assert_eq!(dx.process_message(), Ok(true));
        assert_eq!(dx.end(), Ok(()));
    })
    .join()
    .unwrap();
}

#[test]
fn 初期化に失敗しても再初期化できる() {
    let _lock = common::lock();
    // ウィンドウを作った後の、描画の準備で失敗させる。
    let error = common::builder()
        .use_direct3d11_warp_driver(false)
        .use_direct3d11_adapter_index(u32::MAX)
        .init()
        .unwrap_err();
    assert_eq!(error, Error::Graphics(GraphicsError::AdapterNotFound));
    assert!(!Dx::is_init());
    assert!(com_is_uninitialized());
    common::builder().init().unwrap().end().unwrap();
}

#[test]
fn 初期化に失敗したときはpostquitmessageを呼ばない() {
    let _lock = common::lock();
    let result = common::builder()
        .end_post_quit_message_flag(true)
        .use_direct3d11_warp_driver(false)
        .use_direct3d11_adapter_index(u32::MAX)
        .init();
    assert!(result.is_err());
    assert!(!common::take_quit_message());
}

#[test]
fn 最も長いクラス名を使える() {
    let _lock = common::lock();
    let builder = common::builder().main_window_class_name("a".repeat(255));
    assert_eq!(builder.init().unwrap().end(), Ok(()));
}

#[test]
fn 不正な設定はエラーになる() {
    let _lock = common::lock();
    let builders = [
        ("width", common::builder().graph_mode(0, 240)),
        ("height", common::builder().graph_mode(320, 0)),
        ("width", common::builder().graph_mode(16385, 240)),
        ("height", common::builder().graph_mode(320, 16385)),
        ("text", common::builder().main_window_text("a\0b")),
        ("class_name", common::builder().main_window_class_name("")),
        (
            "class_name",
            common::builder().main_window_class_name("a\0b"),
        ),
        (
            "class_name",
            common::builder().main_window_class_name("a".repeat(256)),
        ),
        (
            "use_direct3d11_warp_driver",
            common::builder().use_direct3d11_adapter_index(0),
        ),
    ];
    for (expected, builder) in builders {
        match builder.init() {
            Err(Error::Core(dxrust::CoreError::InvalidArgument { name, .. })) => {
                assert_eq!(name, expected);
            }
            other => panic!("{expected}: {other:?}"),
        }
        assert!(!Dx::is_init());
    }
}

#[test]
fn ウィンドウクラスの登録を消す() {
    let _lock = common::lock();
    let name = "dxrust-class-test";
    let dx = common::builder()
        .main_window_class_name(name)
        .init()
        .unwrap();
    dx.end().unwrap();
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    // SAFETY: `name`は終端付きである。
    let result = unsafe { UnregisterClassW(dxrust::windows::core::PCWSTR(name.as_ptr()), None) };
    // 登録が残っていれば成功してしまう。
    assert!(result.is_err());
}

#[test]
fn ハンドルは複製をすべて破棄したときに解放される() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dropped = Rc::new(Cell::new(0));
    let handle = Probe::new(&dx, 64, dropped.clone()).unwrap();
    let copy = handle.clone();
    assert_eq!(handle.size(&dx), Ok(64));
    drop(handle);
    assert_eq!(dropped.get(), 0);
    assert_eq!(copy.size(&dx), Ok(64));
    drop(copy);
    assert_eq!(dropped.get(), 1);
}

#[test]
fn 終了したdxのハンドルは別のdxで使えない() {
    let _lock = common::lock();
    let first = common::builder().init().unwrap();
    let dropped = Rc::new(Cell::new(0));
    let old = Probe::new(&first, 64, dropped.clone()).unwrap();
    first.end().unwrap();
    assert_eq!(dropped.get(), 0);

    let second = common::builder().init().unwrap();
    assert_eq!(old.size(&second), Err(Error::HandleOwnerMismatch));
    assert_eq!(old.clone().size(&second), Err(Error::HandleOwnerMismatch));
    // 新しいハンドルは使え、古いハンドルの破棄は影響しない。
    let new = Probe::new(&second, 128, dropped.clone()).unwrap();
    drop(old);
    assert_eq!(dropped.get(), 1);
    assert_eq!(new.size(&second), Ok(128));
}

#[test]
fn ハンドルが残っている間はcomを終了しない() {
    let _lock = common::lock();
    // `cargo test`の各試験は、新しいスレッドで動く。
    assert!(com_is_uninitialized());
    let dx = common::builder().init().unwrap();
    let handle = Probe::new(&dx, 16, Rc::default()).unwrap();
    drop(dx);
    assert!(!com_is_uninitialized());
    drop(handle);
    assert!(com_is_uninitialized());
}

#[test]
fn comが初期化済みのスレッドでも使える() {
    let _lock = common::lock();
    for (mode, other_mode) in [
        (COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED),
        (COINIT_MULTITHREADED, COINIT_APARTMENTTHREADED),
    ] {
        std::thread::spawn(move || {
            // SAFETY: 成功した初期化と終了が、同じスレッドで1対1に対応する。
            unsafe {
                CoInitializeEx(None, mode).unwrap();
                let dx = common::builder().init().unwrap();
                assert_eq!(dx.screen_flip(), Ok(()));
                dx.end().unwrap();
                // 呼び出し側の初期化が残っていれば、別の種類には変えられない。
                assert_eq!(CoInitializeEx(None, other_mode), RPC_E_CHANGED_MODE);
                CoUninitialize();
            }
            assert!(com_is_uninitialized());
        })
        .join()
        .unwrap();
    }
}

#[test]
fn ウィンドウを使わない設定() {
    let _lock = common::lock();
    let dx = common::builder().not_win(true).init().unwrap();
    assert_eq!(dx.process_message(), Ok(true));
    assert!(dx.not_draw_flag());
    let disabled = Error::Window(WindowError::Disabled);
    assert_eq!(dx.main_window_handle(), Err(disabled.clone()));
    assert_eq!(dx.set_main_window_text("a"), Err(disabled.clone()));
    assert_eq!(dx.change_window_mode(false), Err(disabled.clone()));
    assert_eq!(dx.set_graph_mode(100, 100), Err(disabled));
    let disabled = Error::Graphics(GraphicsError::Disabled);
    assert_eq!(dx.screen_flip(), Err(disabled));
    assert_eq!(dx.end(), Ok(()));
}

#[test]
fn 描画を使わない設定() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    assert!(dx.not_draw_flag());
    assert!(dx.main_window_handle().is_ok());
    assert_eq!(dx.process_message(), Ok(true));
    let disabled = Error::Graphics(GraphicsError::Disabled);
    assert_eq!(dx.screen_flip(), Err(disabled.clone()));
    assert_eq!(dx.clear_draw_screen(), Err(disabled.clone()));
    assert_eq!(
        dx.clear_draw_screen_rect(dxrust::Rect::new(0, 0, 1, 1)),
        Err(disabled.clone())
    );
    assert_eq!(dx.wait_vsync(0), Err(disabled.clone()));
    assert_eq!(dx.direct3d11_feature_level(), Err(disabled.clone()));
    assert_eq!(dx.direct3d11_adapter_luid(), Err(disabled.clone()));
    assert_eq!(dx.direct3d11_warp_driver(), Err(disabled.clone()));
    assert_eq!(dx.direct3d11_bgra_support(), Err(disabled));
    assert_eq!(dx.set_graph_mode(200, 100), Ok(()));
}
