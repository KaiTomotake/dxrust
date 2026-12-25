//! メニューと、キーの割り当ての試験。

#![cfg(windows)]

mod common;

use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::{Rc, Weak},
};

use common::{
    TempDir,
    graph::base_image,
    window::{ColorWindow, client_rect, ex_style, handle, send, window_rect},
};
use dxrust::{
    ColorData,
    CoreError,
    Dx,
    Error,
    KeyAccelModifiers,
    KeyInput,
    MenuItemId,
    MenuItemMark,
    MenuParent,
    Rect,
    SystemError,
    ToolBarImage,
    WindowError,
    WindowStyleMode,
    testing::fail_placements,
    windows::{
        Win32::{
            Foundation::{FreeLibrary, HWND, LPARAM, RECT, WPARAM},
            System::Threading::GetCurrentProcess,
            UI::{
                Input::KeyboardAndMouse::{
                    SetKeyboardState,
                    VIRTUAL_KEY,
                    VK_A,
                    VK_CONTROL,
                    VK_F5,
                    VK_MENU,
                    VK_SHIFT,
                },
                WindowsAndMessaging::{
                    DestroyWindow,
                    FindWindowExW,
                    GetCursor,
                    GetCursorPos,
                    GetMenu,
                    GetMenuItemCount,
                    GetMenuItemInfoW,
                    GetSystemMetrics,
                    GetWindowPlacement,
                    HMENU,
                    HTCLIENT,
                    IsIconic,
                    IsMenu,
                    IsWindowVisible,
                    IsZoomed,
                    MENUITEMINFOW,
                    MFS_CHECKED,
                    MFS_DISABLED,
                    MFT_RADIOCHECK,
                    MFT_SEPARATOR,
                    MIIM_FTYPE,
                    MIIM_ID,
                    MIIM_STATE,
                    MIIM_STRING,
                    MIIM_SUBMENU,
                    PostMessageW,
                    SC_MAXIMIZE,
                    SC_MINIMIZE,
                    SC_RESTORE,
                    SM_CYMENU,
                    SPI_GETWORKAREA,
                    SW_SHOWNOACTIVATE,
                    SWP_NOZORDER,
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
                    SendMessageW,
                    SetCursorPos,
                    SetWindowPlacement,
                    SetWindowPos,
                    SystemParametersInfoW,
                    WINDOWPLACEMENT,
                    WM_ACTIVATE,
                    WM_CHAR,
                    WM_COMMAND,
                    WM_DESTROY,
                    WM_EXITSIZEMOVE,
                    WM_KEYDOWN,
                    WM_NCCALCSIZE,
                    WM_NCDESTROY,
                    WM_SETCURSOR,
                    WM_SIZE,
                    WM_SIZING,
                    WM_STYLECHANGED,
                    WM_SYSCOMMAND,
                    WM_SYSKEYDOWN,
                    WM_WINDOWPOSCHANGED,
                    WM_WINDOWPOSCHANGING,
                    WMSZ_RIGHT,
                },
            },
        },
        core::{PCWSTR, PWSTR},
    },
};

const TOP: MenuParent<'static> = MenuParent::Top;
/// 失敗させる操作。
type Operation = fn(&Dx) -> Result<(), Error>;

const NOT_FOUND: Error = Error::Window(WindowError::MenuItemNotFound);

#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, argument: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, argument),
        other => panic!("{argument}の誤りにならない: {other:?}"),
    }
}

/// 項目を、OSの関数で読む。
fn describe_item(menu: HMENU, position: u32) -> String {
    let mut text = [0; 256];
    let mut info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING,
        dwTypeData: PWSTR(text.as_mut_ptr()),
        cch: text.len() as u32,
        ..Default::default()
    };
    // SAFETY: `info`は大きさを設定済みで、文字列の領域は`cch`個の要素を持つ。
    unsafe { GetMenuItemInfoW(menu, position, true, &mut info) }.unwrap();
    if info.fType.contains(MFT_SEPARATOR) {
        return "-".to_owned();
    }
    let mut result = String::from_utf16(&text[..info.cch as usize]).unwrap();
    if let Ok(id) = u16::try_from(info.wID) {
        result += &format!("#{id}");
    }
    if info.fState.0 & MFS_DISABLED.0 != 0 {
        result += "×";
    }
    if info.fState.contains(MFS_CHECKED) {
        let radio = info.fType.contains(MFT_RADIOCHECK);
        result += if radio { "●" } else { "✓" };
    }
    if !info.hSubMenu.is_invalid() {
        result += &format!("[{}]", describe(info.hSubMenu));
    }
    result
}

/// メニューの項目を、`名前#番号`を`,`で区切って並べた文字列にする。
///
/// `×`は選べない項目、`✓`と`●`は印、`[…]`は子の項目、`-`は区切り線を表す。
fn describe(menu: HMENU) -> String {
    // SAFETY: 数を調べるだけである。
    let count = unsafe { GetMenuItemCount(Some(menu)) };
    let items: Vec<_> = (0..count as u32)
        .map(|position| describe_item(menu, position))
        .collect();
    items.join(",")
}

/// ウィンドウに付いているメニューの内容を返す。付いていなければ`None`。
fn shown(dx: &Dx) -> Option<String> {
    let menu = menu_of(handle(dx));
    (!menu.is_invalid()).then(|| describe(menu))
}

fn menu_of(hwnd: HWND) -> HMENU {
    // SAFETY: メニューを調べるだけである。
    unsafe { GetMenu(hwnd) }
}

fn items(dx: &Dx) -> String {
    shown(dx).unwrap()
}

/// 項目を選んだときに、OSが送るメッセージを送る。
fn select(dx: &Dx, id: u16) {
    send(handle(dx), WM_COMMAND, id.into(), 0);
}

fn menu_bar_height() -> i32 {
    // SAFETY: 値を調べるだけである。
    unsafe { GetSystemMetrics(SM_CYMENU) }
}

fn process(dx: &Dx) {
    assert!(dx.process_message().unwrap());
}

/// ファイル(1)[開く(2)、終了(3)]と、編集(4)のメニューを持つ`Dx`を返す。
fn with_menu() -> Dx {
    let dx = common::builder().init().unwrap();
    assert_eq!(dx.add_menu_item(TOP, "ファイル", None), Ok(1));
    assert_eq!(dx.add_menu_item("ファイル", "開く", None), Ok(2));
    assert_eq!(dx.add_menu_item(1, "終了", None), Ok(3));
    assert_eq!(dx.add_menu_item(TOP, "編集", None), Ok(4));
    dx
}

const MENU: &str = "ファイル#1[開く#2,終了#3],編集#4";

#[test]
fn 項目を加える() {
    let _lock = common::lock();
    let dx = with_menu();
    assert_eq!(items(&dx), MENU);

    // 名前と番号のどちらでも、親を指定できる。
    dx.add_menu_line("ファイル").unwrap();
    dx.add_menu_line(4).unwrap();
    dx.add_menu_line(TOP).unwrap();
    assert_eq!(
        dx.add_menu_item(MenuItemId::Id(3), "子", Some(65535)),
        Ok(65535)
    );
    assert_eq!(
        dx.add_menu_item(MenuItemId::Name("子"), "孫\tCtrl+O", Some(9)),
        Ok(9)
    );
    assert_eq!(
        items(&dx),
        "ファイル#1[開く#2,終了#3[子#65535[孫\tCtrl+O#9]],-],編集#4[-],-"
    );
    // 空いている番号のうち、一番小さいものを使う。
    assert_eq!(dx.add_menu_item(TOP, "", None), Ok(5));
    assert_eq!(dx.menu_item_id(""), Ok(5));

    let long = "長".repeat(200);
    assert_eq!(dx.add_menu_item("編集", &long, None), Ok(6));
    assert_eq!(dx.menu_item_name(6), Ok(long));
}

#[test]
fn 項目を途中に加える() {
    let _lock = common::lock();
    let dx = with_menu();
    assert_eq!(dx.insert_menu_item("終了", "保存", None), Ok(5));
    assert_eq!(dx.insert_menu_item(1, "先頭", Some(100)), Ok(100));
    dx.insert_menu_line("終了").unwrap();
    dx.insert_menu_line(2).unwrap();
    dx.insert_menu_line(4).unwrap();
    assert_eq!(
        items(&dx),
        "先頭#100,ファイル#1[-,開く#2,保存#5,-,終了#3],-,編集#4"
    );
}

#[test]
fn 誤った項目は加えない() {
    let _lock = common::lock();
    let dx = with_menu();
    assert_eq!(dx.add_menu_item("ない", "子", None), Err(NOT_FOUND));
    assert_eq!(dx.add_menu_item(9, "子", None), Err(NOT_FOUND));
    assert_eq!(dx.add_menu_line("ふぁいる"), Err(NOT_FOUND));
    assert_eq!(dx.insert_menu_item("ない", "前", None), Err(NOT_FOUND));
    assert_eq!(dx.insert_menu_line(0), Err(NOT_FOUND));
    // 編集は子を持たない。失敗したときに、子を持つ項目にしない。
    assert_invalid(dx.add_menu_item("編集", "a\0b", None), "name");
    assert_invalid(dx.add_menu_item("編集", "子", Some(0)), "id");
    assert_invalid(dx.add_menu_item("編集", "子", Some(3)), "id");
    assert_invalid(dx.insert_menu_item("編集", "a\0", None), "name");
    assert_invalid(dx.insert_menu_item("編集", "前", Some(4)), "id");
    assert_eq!(items(&dx), MENU);

    // 誤った項目では、メニューを使い始めない。
    dx.set_use_menu_flag(false).unwrap();
    assert_invalid(dx.add_menu_item(TOP, "\0", None), "name");
    assert_eq!(dx.add_menu_item("ファイル", "子", None), Err(NOT_FOUND));
    assert!(!dx.use_menu_flag());
}

#[test]
fn 項目を取り除く() {
    let _lock = common::lock();
    let dx = with_menu();
    dx.add_menu_line("ファイル").unwrap();
    for id in [2, 3, 4] {
        select(&dx, id);
    }
    dx.delete_menu_item("開く").unwrap();
    assert_eq!(items(&dx), "ファイル#1[終了#3,-],編集#4");
    assert_eq!(dx.delete_menu_item(2), Err(NOT_FOUND));
    assert_eq!(dx.menu_item_name(2), Err(NOT_FOUND));
    assert_eq!(dx.check_menu_item_select(2), Err(NOT_FOUND));

    // 番号を使い回しても、前の項目が選ばれた記録は残らない。
    assert_eq!(dx.add_menu_item(1, "新しい項目", None), Ok(2));
    assert_eq!(dx.check_menu_item_select(2), Ok(false));
    dx.delete_menu_item(1).unwrap();
    assert_eq!(items(&dx), "編集#4");
    dx.add_menu_item(TOP, "終了", Some(3)).unwrap();
    assert_eq!(dx.check_menu_item_select(3), Ok(false));
    assert_eq!(dx.check_menu_item_select(4), Ok(true));
}

#[test]
fn すべての項目を取り除く() {
    let _lock = common::lock();
    let dx = with_menu();
    let without_menu = window_rect(handle(&dx)).height() as i32 - menu_bar_height();
    select(&dx, 2);
    let old = menu_of(handle(&dx));
    dx.delete_menu_item_all().unwrap();
    // SAFETY: ハンドルを調べるだけである。
    assert!(!unsafe { IsMenu(old) }.as_bool());
    assert_eq!(shown(&dx), None);
    assert!(dx.use_menu_flag());
    assert!(!dx.check_menu_item_select_all());
    assert_eq!(window_rect(handle(&dx)).height() as i32, without_menu);
    assert_eq!(dx.menu_item_id("ファイル"), Err(NOT_FOUND));
    assert_eq!(dx.add_menu_item(TOP, "新", None), Ok(1));
    assert_eq!(items(&dx), "新#1");
}

#[test]
fn 選ばれた項目を記録する() {
    let _lock = common::lock();
    let dx = with_menu();
    assert!(!dx.check_menu_item_select_all());
    select(&dx, 2);
    select(&dx, 4);
    select(&dx, 2);
    assert!(dx.check_menu_item_select_all());
    assert_eq!(dx.check_menu_item_select("終了"), Ok(false));
    // 調べると記録が消える。2回選んでも、記録は1つ。
    assert_eq!(dx.check_menu_item_select("開く"), Ok(true));
    assert_eq!(dx.check_menu_item_select(2), Ok(false));
    assert!(dx.check_menu_item_select_all());
    assert_eq!(dx.check_menu_item_select(4), Ok(true));
    assert!(!dx.check_menu_item_select_all());

    select(&dx, 3);
    dx.clear_menu_item_select();
    assert!(!dx.check_menu_item_select_all());
    assert_eq!(dx.check_menu_item_select(3), Ok(false));
}

#[test]
fn 選べない項目と関係のない通知は記録しない() {
    let _lock = common::lock();
    let dx = with_menu();
    let hwnd = handle(&dx);
    // 子を持つ項目、ない番号、区切り線の番号。
    for id in [1, 9, 0] {
        select(&dx, id);
    }
    // ほかのウィンドウからの通知と、上位が2以上の通知。
    send(hwnd, WM_COMMAND, 2, hwnd.0 as isize);
    send(hwnd, WM_COMMAND, 2 << 16 | 2, 0);
    dx.set_menu_item_enable(2, false).unwrap();
    select(&dx, 2);
    assert!(!dx.check_menu_item_select_all());

    // 親が選べなければ、子も選べない。
    dx.set_menu_item_enable("ファイル", false).unwrap();
    select(&dx, 3);
    assert!(!dx.check_menu_item_select_all());
    dx.set_menu_item_enable("ファイル", true).unwrap();
    select(&dx, 3);
    assert_eq!(dx.check_menu_item_select(3), Ok(true));
    // キーで選んだときは、上位が1になる。
    send(hwnd, WM_COMMAND, 1 << 16 | 3, 0);
    assert_eq!(dx.check_menu_item_select(3), Ok(true));
}

#[test]
fn 有効と無効と印を変える() {
    let _lock = common::lock();
    let dx = with_menu();
    dx.set_menu_item_enable("開く", false).unwrap();
    dx.set_menu_item_mark("開く", MenuItemMark::Check).unwrap();
    dx.set_menu_item_mark(3, MenuItemMark::Radio).unwrap();
    dx.set_menu_item_enable(4, false).unwrap();
    assert_eq!(items(&dx), "ファイル#1[開く#2×✓,終了#3●],編集#4×");

    // 印と有効は、互いに影響しない。
    dx.set_menu_item_enable(2, true).unwrap();
    dx.set_menu_item_mark(3, MenuItemMark::Check).unwrap();
    assert_eq!(items(&dx), "ファイル#1[開く#2✓,終了#3✓],編集#4×");
    dx.set_menu_item_mark(2, MenuItemMark::Radio).unwrap();
    dx.set_menu_item_mark(3, MenuItemMark::None).unwrap();
    assert_eq!(items(&dx), "ファイル#1[開く#2●,終了#3],編集#4×");
    dx.set_menu_item_mark(2, MenuItemMark::None).unwrap();
    dx.set_menu_item_enable(4, true).unwrap();
    assert_eq!(items(&dx), MENU);

    assert_eq!(dx.set_menu_item_enable(9, false), Err(NOT_FOUND));
    let result = dx.set_menu_item_mark("ない", MenuItemMark::Check);
    assert_eq!(result, Err(NOT_FOUND));
}

#[test]
fn 名前と番号を調べる() {
    let _lock = common::lock();
    let dx = with_menu();
    dx.add_menu_item("編集", "開く", Some(50)).unwrap();
    dx.add_menu_line("編集").unwrap();
    // 同じ名前なら、上にある方を指す。
    assert_eq!(dx.menu_item_id("開く"), Ok(2));
    dx.insert_menu_item("ファイル", "開く", Some(60)).unwrap();
    assert_eq!(dx.menu_item_id("開く"), Ok(60));
    assert_eq!(dx.menu_item_name(50), Ok("開く".to_owned()));
    assert_eq!(dx.menu_item_name(1), Ok("ファイル".to_owned()));
    // 区切り線と、大文字と小文字や`&`が違う名前では、見つからない。
    assert_eq!(dx.menu_item_id(""), Err(NOT_FOUND));
    assert_eq!(dx.menu_item_name(0), Err(NOT_FOUND));
    dx.add_menu_item(TOP, "&Help", Some(70)).unwrap();
    assert_eq!(dx.menu_item_id("&Help"), Ok(70));
    assert_eq!(dx.menu_item_id("Help"), Err(NOT_FOUND));
    assert_eq!(dx.menu_item_id("&help"), Err(NOT_FOUND));
}

#[test]
fn 選ばれたときに関数を呼ぶ() {
    let _lock = common::lock();
    let dx = Rc::new(with_menu());
    let calls = Rc::new(RefCell::new(Vec::new()));
    let (weak, log) = (Rc::downgrade(&dx), calls.clone());
    dx.set_menu_item_select_call_back_function(move |name, id| {
        // 呼ぶ前に記録されていて、メニューも変えられる。
        let dx = Weak::upgrade(&weak).unwrap();
        let selected = dx.check_menu_item_select(id).unwrap();
        log.borrow_mut().push((name.to_owned(), id, selected));
        dx.delete_menu_item(id).unwrap();
        dx.clear_menu_item_select_call_back_function().unwrap();
    })
    .unwrap();
    common::post(&dx, WM_COMMAND, 3);
    assert!(calls.borrow().is_empty());
    process(&dx);
    assert_eq!(*calls.borrow(), [("終了".to_owned(), 3, true)]);
    assert_eq!(items(&dx), "ファイル#1[開く#2],編集#4");
    assert!(!dx.check_menu_item_select_all());

    // 解除した後は呼ばない。
    select(&dx, 2);
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(dx.check_menu_item_select(2), Ok(true));
}

#[test]
fn 関数のpanicは呼び出し元に伝わり関数は終了時に解放される() {
    let _lock = common::lock();
    let dx = with_menu();
    let alive = Rc::new(());
    let held = alive.clone();
    let count = Rc::new(Cell::new(0));
    let calls = count.clone();
    dx.set_menu_item_select_call_back_function(move |_, _| {
        let _ = &held;
        calls.set(calls.get() + 1);
        panic!("試験");
    })
    .unwrap();
    common::post(&dx, WM_COMMAND, 2);
    common::post(&dx, WM_COMMAND, 3);
    let result = catch_unwind(AssertUnwindSafe(|| dx.process_message()));
    assert!(result.is_err());
    // 1回目のpanicを伝えるまでは、次を呼ばない。記録は残る。
    assert_eq!(count.get(), 1);
    assert_eq!(dx.check_menu_item_select(3), Ok(true));
    assert_eq!(Rc::strong_count(&alive), 2);
    drop(dx);
    assert_eq!(Rc::strong_count(&alive), 1);
}

#[test]
fn メニューを使うかを切り替える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let before = window_rect(handle(&dx));
    assert!(!dx.use_menu_flag());
    dx.set_use_menu_flag(false).unwrap();
    dx.delete_menu_item_all().unwrap();
    assert!(!dx.use_menu_flag());
    assert_eq!(dx.menu_item_id("a"), Err(NOT_FOUND));
    dx.set_use_menu_flag(true).unwrap();
    assert!(dx.use_menu_flag());
    // 項目がなければ、表示しない。
    assert_eq!(shown(&dx), None);
    assert_eq!(window_rect(handle(&dx)), before);

    dx.add_menu_item(TOP, "a", None).unwrap();
    dx.add_key_accel("a", KeyInput::F5, KeyAccelModifiers::NONE)
        .unwrap();
    select(&dx, 1);
    // すでに使っていれば、何も変えない。
    dx.set_use_menu_flag(true).unwrap();
    assert_eq!(items(&dx), "a#1");
    assert!(dx.check_menu_item_select_all());

    dx.set_use_menu_flag(false).unwrap();
    assert!(!dx.use_menu_flag());
    assert_eq!(shown(&dx), None);
    assert_eq!(window_rect(handle(&dx)), before);
    assert!(!dx.check_menu_item_select_all());
    // 前の割り当ては残らない。
    dx.add_menu_item(TOP, "a", None).unwrap();
    press(&dx, &[], VK_F5);
    assert!(!dx.check_menu_item_select_all());
}

/// クライアント領域の大きさと、ウィンドウの左上を変えずに、高さだけがメニューの分だけ変わったことを確かめる。
#[track_caller]
fn assert_grown(dx: &Dx, before: Rect, height: i32) {
    let rect = window_rect(handle(dx));
    let expected = Rect::new(
        before.left,
        before.top,
        before.right,
        before.bottom + height,
    );
    assert_eq!(rect, expected);
    assert_eq!(common::client_size(dx), (320, 240));
}

#[test]
fn メニューの分だけウィンドウを高くする() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let before = window_rect(handle(&dx));
    let edge = dx.window_edge_width();
    dx.add_menu_item(TOP, "ファイル", None).unwrap();
    assert_grown(&dx, before, menu_bar_height());
    assert_eq!(dx.window_size(), Ok((320, 240)));
    assert_eq!(dx.window_client_rect(), Ok(client_rect(handle(&dx))));
    assert_eq!(dx.window_edge_width(), edge);

    // 設定を変えても、大きさは変わらない。
    dx.set_window_position(before.left, before.top).unwrap();
    assert_grown(&dx, before, menu_bar_height());
    dx.set_display_menu_flag(false).unwrap();
    assert!(!dx.display_menu_flag());
    assert_grown(&dx, before, 0);
    assert_eq!(shown(&dx), None);
    // 表示していなくても、項目は使える。
    dx.add_menu_item(TOP, "編集", None).unwrap();
    select(&dx, 2);
    assert_eq!(dx.check_menu_item_select("編集"), Ok(true));
    assert_eq!(shown(&dx), None);
    dx.set_display_menu_flag(true).unwrap();
    assert!(dx.display_menu_flag());
    assert_grown(&dx, before, menu_bar_height());
    assert_eq!(items(&dx), "ファイル#1,編集#2");

    dx.delete_menu_item(1).unwrap();
    assert_grown(&dx, before, menu_bar_height());
    dx.delete_menu_item(2).unwrap();
    assert_grown(&dx, before, 0);
}

#[test]
fn メニューが2行になってもクライアント領域の高さを保つ() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let before = window_rect(handle(&dx));
    let name = "とても長い名前の項目".repeat(2);
    for _ in 0..3 {
        dx.add_menu_item(TOP, &name, None).unwrap();
    }
    let two_lines = window_rect(handle(&dx)).height() - before.height();
    assert!(two_lines as i32 > menu_bar_height(), "{two_lines}");
    assert_grown(&dx, before, two_lines as i32);
    dx.set_window_position(before.left, before.top).unwrap();
    assert_grown(&dx, before, two_lines as i32);

    dx.delete_menu_item(3).unwrap();
    dx.delete_menu_item(2).unwrap();
    assert_grown(&dx, before, menu_bar_height());
}

#[test]
fn 表示しない設定は後から加えたメニューにも働く() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert!(dx.display_menu_flag());
    dx.set_display_menu_flag(false).unwrap();
    dx.add_menu_item(TOP, "a", None).unwrap();
    assert_eq!(shown(&dx), None);
    dx.set_display_menu_flag(true).unwrap();
    assert_eq!(items(&dx), "a#1");
}

#[test]
fn 枠のないウィンドウと透明なウィンドウでは表示しない() {
    let _lock = common::lock();
    let dx = with_menu();
    dx.set_use_borderless_window_flag(true).unwrap();
    assert_eq!(shown(&dx), None);
    assert_eq!(common::client_size(&dx), (320, 240));
    dx.set_use_borderless_window_flag(false).unwrap();
    assert_eq!(items(&dx), MENU);
    assert_eq!(common::client_size(&dx), (320, 240));
    dx.set_use_update_layered_window_flag(true).unwrap();
    assert_eq!(shown(&dx), None);
    dx.set_use_update_layered_window_flag(false).unwrap();
    assert_eq!(items(&dx), MENU);
    // タイトルバーがなくても、メニューは表示する。
    dx.set_window_style_mode(WindowStyleMode::NoTitleBar)
        .unwrap();
    assert_eq!(items(&dx), MENU);
    assert_eq!(common::client_size(&dx), (320, 240));
}

#[test]
fn 最小化と最大化の間もメニューを変えられる() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_style_mode(WindowStyleMode::MaximizeButton)
        .init()
        .unwrap();
    let hwnd = handle(&dx);
    dx.set_window_minimize_flag(true).unwrap();
    dx.add_menu_item(TOP, "a", None).unwrap();
    // SAFETY: 状態を調べるだけである。
    assert!(unsafe { IsIconic(hwnd) }.as_bool());
    dx.set_window_minimize_flag(false).unwrap();
    assert_eq!(items(&dx), "a#1");
    assert_eq!(common::client_size(&dx), (320, 240));

    // 表示が変わらなければ、最大化したままにする。
    let zoomed = || {
        // SAFETY: 状態を調べるだけである。
        unsafe { IsZoomed(hwnd) }.as_bool()
    };
    send(hwnd, WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
    assert!(zoomed());
    dx.add_menu_item(TOP, "b", None).unwrap();
    dx.set_auto_menu_display_flag(false).unwrap();
    dx.set_auto_menu_display_flag(true).unwrap();
    assert!(zoomed());
    assert_eq!(items(&dx), "a#1,b#2");
    dx.set_display_menu_flag(false).unwrap();
    assert!(!zoomed());
    assert_eq!(common::client_size(&dx), (320, 240));
}

/// このスレッドのキーの状態。破棄すると、すべて離す。
struct Keys;

impl Keys {
    fn new(keys: &[VIRTUAL_KEY]) -> Self {
        let mut state = [0; 256];
        for key in keys {
            state[usize::from(key.0)] = 0x80;
        }
        // SAFETY: このスレッドの状態を変えるだけである。
        unsafe { SetKeyboardState(&state) }.unwrap();
        Self
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        // SAFETY: 同上。
        let _ = unsafe { SetKeyboardState(&[0; 256]) };
    }
}

/// `hwnd`で、`held`を押したまま`key`を押したときのメッセージを処理する。
fn press_on(dx: &Dx, hwnd: HWND, held: &[VIRTUAL_KEY], key: VIRTUAL_KEY) {
    let _keys = Keys::new(held);
    let (message, lparam) = if held.contains(&VK_MENU) {
        // Altキーを押していることを表すビット。
        (WM_SYSKEYDOWN, 1 << 29 | 1)
    } else {
        (WM_KEYDOWN, 1)
    };
    // SAFETY: ポインターを含まないメッセージを送る。
    unsafe { PostMessageW(Some(hwnd), message, WPARAM(key.0.into()), LPARAM(lparam)) }.unwrap();
    process(dx);
}

fn press(dx: &Dx, held: &[VIRTUAL_KEY], key: VIRTUAL_KEY) {
    press_on(dx, handle(dx), held, key);
}

/// 選ばれた項目の番号を小さい順に返し、記録を消す。
fn take_selected(dx: &Dx) -> Vec<u16> {
    [2, 3, 4]
        .into_iter()
        .filter(|id| dx.check_menu_item_select(*id) == Ok(true))
        .collect()
}

#[test]
fn キーで項目を選ぶ() {
    let _lock = common::lock();
    let dx = with_menu();
    let (none, ctrl) = (KeyAccelModifiers::NONE, KeyAccelModifiers::CTRL);
    let (alt, shift) = (KeyAccelModifiers::ALT, KeyAccelModifiers::SHIFT);
    dx.add_key_accel("開く", KeyInput::A, ctrl).unwrap();
    dx.add_key_accel(3, KeyInput::A, ctrl | shift).unwrap();
    dx.add_key_accel(4, KeyInput::A, alt).unwrap();
    dx.add_key_accel(4, KeyInput::F5, none).unwrap();
    for (held, key, selected) in [
        (vec![VK_CONTROL], VK_A, vec![2]),
        (vec![VK_CONTROL, VK_SHIFT], VK_A, vec![3]),
        (vec![VK_MENU], VK_A, vec![4]),
        (vec![], VK_F5, vec![4]),
        // 修飾キーが足りないときと、多いとき。
        (vec![], VK_A, vec![]),
        (vec![VK_SHIFT], VK_A, vec![]),
        (vec![VK_CONTROL, VK_SHIFT, VK_MENU], VK_A, vec![]),
        (vec![VK_CONTROL], VK_F5, vec![]),
    ] {
        press(&dx, &held, key);
        assert_eq!(take_selected(&dx), selected, "{held:?} {key:?}");
    }

    // メニューを表示していなくても働き、選べない項目では働かない。
    dx.set_display_menu_flag(false).unwrap();
    press(&dx, &[VK_CONTROL], VK_A);
    assert_eq!(take_selected(&dx), [2]);
    dx.set_menu_item_enable(2, false).unwrap();
    press(&dx, &[VK_CONTROL], VK_A);
    dx.set_display_menu_flag(true).unwrap();
    press(&dx, &[VK_CONTROL], VK_A);
    assert_eq!(take_selected(&dx), []);
}

#[test]
fn 割り当てたキーは文字にならない() {
    let _lock = common::lock();
    let dx = with_menu();
    let chars = Rc::new(Cell::new(0));
    let count = chars.clone();
    dx.set_hook_win_proc(move |_, message, _, _| {
        if matches!(message, WM_KEYDOWN | WM_CHAR) {
            count.set(count.get() + 1);
        }
        None
    });
    press(&dx, &[], VK_A);
    let normal = chars.take();
    assert!(normal >= 1);
    dx.add_key_accel(2, KeyInput::A, KeyAccelModifiers::NONE)
        .unwrap();
    press(&dx, &[], VK_A);
    assert_eq!(chars.get(), 0);
    assert_eq!(take_selected(&dx), [2]);

    // 子のウィンドウへの入力でも働く。
    let image = common::graph::base_image(dxrust::ColorData::XRGB8, 16, &[[0, 0, 0, 255]; 256]);
    dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 1)
        .unwrap();
    // SAFETY: 子のウィンドウを調べるだけである。
    let child = unsafe { FindWindowExW(Some(handle(&dx)), None, None, None) }.unwrap();
    press_on(&dx, child, &[], VK_A);
    assert_eq!(take_selected(&dx), [2]);

    // ほかのウィンドウへの入力は、横取りしない。
    let other = ColorWindow::new(Rect::new(0, 0, 10, 10), [0, 0, 0, 255]);
    press_on(&dx, other.0, &[], VK_A);
    assert_eq!(take_selected(&dx), []);
}

#[test]
fn キーの割り当てを変える() {
    let _lock = common::lock();
    let dx = with_menu();
    let (none, ctrl) = (KeyAccelModifiers::NONE, KeyAccelModifiers::CTRL);
    dx.add_key_accel(2, KeyInput::F5, none).unwrap();
    dx.add_key_accel(3, KeyInput::A, none).unwrap();
    // 同じ組み合わせは、後の方が働く。
    dx.add_key_accel(3, KeyInput::F5, none).unwrap();
    press(&dx, &[], VK_F5);
    assert_eq!(take_selected(&dx), [3]);

    // 項目を取り除くと、その割り当てだけがなくなる。
    dx.add_key_accel(4, KeyInput::A, ctrl).unwrap();
    dx.delete_menu_item(3).unwrap();
    dx.add_menu_item(TOP, "新", Some(3)).unwrap();
    press(&dx, &[], VK_F5);
    press(&dx, &[], VK_A);
    assert_eq!(take_selected(&dx), []);
    press(&dx, &[VK_CONTROL], VK_A);
    assert_eq!(take_selected(&dx), [4]);

    dx.clear_key_accel().unwrap();
    press(&dx, &[VK_CONTROL], VK_A);
    assert_eq!(take_selected(&dx), []);

    dx.add_key_accel(4, KeyInput::A, ctrl).unwrap();
    dx.delete_menu_item_all().unwrap();
    dx.add_menu_item(TOP, "新", Some(4)).unwrap();
    press(&dx, &[VK_CONTROL], VK_A);
    assert_eq!(take_selected(&dx), []);
}

#[test]
fn 割り当てられないキーと項目はエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let none = KeyAccelModifiers::NONE;
    assert_eq!(dx.add_key_accel("a", KeyInput::A, none), Err(NOT_FOUND));
    assert!(!dx.use_menu_flag());
    dx.add_menu_item(TOP, "a", None).unwrap();
    assert_eq!(dx.add_key_accel(9, KeyInput::A, none), Err(NOT_FOUND));
    for key in [
        KeyInput::LShift,
        KeyInput::RShift,
        KeyInput::LControl,
        KeyInput::RControl,
        KeyInput::LAlt,
        KeyInput::RAlt,
    ] {
        assert_invalid(dx.add_key_accel(1, key, none), "key");
    }
}

#[test]
fn キーで選んだ関数の中で割り当てを変えられる() {
    let _lock = common::lock();
    let dx = Rc::new(with_menu());
    let weak = Rc::downgrade(&dx);
    dx.set_menu_item_select_call_back_function(move |_, _| {
        weak.upgrade().unwrap().set_use_menu_flag(false).unwrap();
    })
    .unwrap();
    dx.add_key_accel(2, KeyInput::A, KeyAccelModifiers::CTRL)
        .unwrap();
    press(&dx, &[VK_CONTROL], VK_A);
    assert!(!dx.use_menu_flag());
    assert_eq!(shown(&dx), None);
}

#[test]
fn 修飾キーを組み合わせる() {
    let (ctrl, alt) = (KeyAccelModifiers::CTRL, KeyAccelModifiers::ALT);
    let mut both = ctrl;
    both |= alt;
    assert_eq!(both, ctrl | alt);
    assert!(both.contains(ctrl) && both.contains(alt) && both.contains(both));
    assert!(!both.contains(KeyAccelModifiers::SHIFT));
    assert!(!ctrl.contains(both));
    assert!(KeyAccelModifiers::default().contains(KeyAccelModifiers::NONE));
    assert_eq!(KeyAccelModifiers::default(), KeyAccelModifiers::NONE);
}

/// `RT_MENU`のリソースの1つの項目。`id`が`None`なら、子を持つ項目。
fn menu_template(items: &[(u16, Option<u16>, &str)]) -> Vec<u8> {
    let mut words = vec![0, 0];
    for (flags, id, name) in items {
        words.push(*flags);
        words.extend(*id);
        words.extend(name.encode_utf16().chain([0]));
    }
    words.into_iter().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn リソースからメニューを読み込む() {
    const POPUP: u16 = 0x10;
    const CHECKED: u16 = 0x8;
    const END: u16 = 0x80;
    let _lock = common::lock();
    let dir = TempDir::new();
    let data = menu_template(&[
        (POPUP, None, "ファイル"),
        (CHECKED, Some(100), "開く"),
        (0, Some(0), ""),
        (END, Some(101), "終了"),
        (END, Some(102), "ヘルプ"),
    ]);
    let id = |id: usize| PCWSTR(std::ptr::without_provenance(id));
    // RT_MENUは4。
    let module = common::resource_module(&dir.0, id(4), id(7), &data);
    let dx = with_menu();
    dx.add_key_accel(2, KeyInput::A, KeyAccelModifiers::NONE)
        .unwrap();
    select(&dx, 2);
    // 設定したモジュールから探す。
    assert!(matches!(
        dx.load_menu_resource(7),
        Err(Error::System(SystemError::Os(_)))
    ));
    assert_invalid(dx.load_menu_resource("a\0"), "name");
    assert_eq!(items(&dx), MENU);
    // SAFETY: 読み込んだモジュールは、`dx`を破棄した後で解放する。
    unsafe { dx.set_resource_module(Some(module)) };
    assert!(dx.load_menu_resource(8).is_err());
    assert_eq!(items(&dx), MENU);
    assert!(dx.check_menu_item_select_all());

    // 行数の違うメニューから替えられなくても、高さは変わらない。
    let height = window_rect(handle(&dx)).height();
    dx.add_menu_item(TOP, &long_name(), Some(50)).unwrap();
    let wrapped = window_rect(handle(&dx)).height();
    assert!(wrapped > height);
    fail_placements(1);
    assert!(dx.load_menu_resource(7).is_err());
    assert_eq!(window_rect(handle(&dx)).height(), wrapped);
    assert_eq!(common::client_size(&dx), (320, 240));
    dx.delete_menu_item(50).unwrap();
    assert_eq!(items(&dx), MENU);
    assert_eq!(window_rect(handle(&dx)).height(), height);
    assert!(dx.check_menu_item_select_all());

    dx.load_menu_resource(7).unwrap();
    assert!(!dx.check_menu_item_select_all());
    let shown = items(&dx);
    assert!(shown.starts_with("ファイル"), "{shown}");
    assert!(
        shown.ends_with("[開く#100✓,-,終了#101],ヘルプ#102"),
        "{shown}"
    );
    assert_eq!(common::client_size(&dx), (320, 240));
    assert_eq!(dx.menu_item_id("終了"), Ok(101));
    select(&dx, 101);
    assert_eq!(dx.check_menu_item_select("終了"), Ok(true));
    press(&dx, &[], VK_A);
    assert!(!dx.check_menu_item_select_all());

    // 番号のない親の項目も、名前で指定できる。
    assert_eq!(dx.menu_item_id("ファイル"), Err(NOT_FOUND));
    assert_eq!(dx.check_menu_item_select("ファイル"), Ok(false));
    let none = KeyAccelModifiers::NONE;
    assert_invalid(dx.add_key_accel("ファイル", KeyInput::A, none), "item");
    assert_eq!(dx.add_menu_item("ファイル", "子", None), Ok(1));
    assert_eq!(dx.menu_item_name(1), Ok("子".to_owned()));
    drop(dx);
    // SAFETY: 使っている`Dx`は破棄した。
    unsafe { FreeLibrary(module) }.unwrap();
}

/// クライアント領域の上でカーソルを選び直させ、隠れたかを返す。
fn hides_cursor(dx: &Dx) -> bool {
    let hwnd = handle(dx);
    send(hwnd, WM_SETCURSOR, hwnd.0 as usize, HTCLIENT as isize);
    // SAFETY: このスレッドのカーソルを調べるだけである。
    unsafe { GetCursor() }.is_invalid()
}

#[test]
fn メニューを表示している間はカーソルを表示する() {
    let _lock = common::lock();
    let dx = common::builder().mouse_disp_flag(false).init().unwrap();
    send(handle(&dx), WM_ACTIVATE, 1, 0);
    assert!(hides_cursor(&dx));
    dx.add_menu_item(TOP, "a", None).unwrap();
    assert!(!hides_cursor(&dx));
    // 設定した値は変わらない。
    assert!(!dx.mouse_disp_flag());

    dx.set_mouse_disp_ignore_menu_flag(true).unwrap();
    assert!(hides_cursor(&dx));
    dx.set_mouse_disp_ignore_menu_flag(false).unwrap();
    assert!(!hides_cursor(&dx));
    dx.set_display_menu_flag(false).unwrap();
    assert!(hides_cursor(&dx));
    // 表示する設定なら、メニューの設定によらず表示する。
    dx.set_mouse_disp_ignore_menu_flag(true).unwrap();
    dx.set_mouse_disp_flag(true).unwrap();
    assert!(!hides_cursor(&dx));
}

/// カーソルを動かし、落ち着くまで待つ。
fn move_cursor(x: i32, y: i32) {
    let mut settled = 0;
    for _ in 0..50 {
        let mut point = Default::default();
        // SAFETY: カーソルを動かし、位置を調べるだけである。
        unsafe {
            SetCursorPos(x, y).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1));
            GetCursorPos(&mut point).unwrap();
        }
        settled = if (point.x, point.y) == (x, y) {
            settled + 1
        } else {
            0
        };
        if settled == 2 {
            return;
        }
    }
    panic!("カーソルを動かせない");
}

#[test]
fn フルスクリーンではカーソルの位置に合わせて表示する() {
    let _lock = common::lock();
    let dx = with_menu();
    dx.change_window_mode(false).unwrap();
    let hwnd = handle(&dx);
    send(hwnd, WM_ACTIVATE, 1, 0);
    let screen = window_rect(hwnd);
    let x = screen.left + screen.width() as i32 / 2;
    // 240行の画面を縦に合わせて拡大するので、60行目は高さの4分の1になる。
    let boundary = screen.top + screen.height() as i32 / 4;

    move_cursor(x, boundary);
    process(&dx);
    assert_eq!(shown(&dx), None);
    move_cursor(x, boundary - 1);
    process(&dx);
    assert_eq!(items(&dx), MENU);
    assert_eq!(window_rect(hwnd), screen);
    assert!(client_rect(hwnd).height() < screen.height());
    // メニューの上でも、表示したままにする。
    move_cursor(x, screen.top);
    process(&dx);
    assert_eq!(items(&dx), MENU);
    // フルスクリーンでは隠すカーソルも、メニューを表示している間は表示する。
    assert!(!hides_cursor(&dx));
    move_cursor(x, screen.bottom - 1);
    process(&dx);
    assert_eq!(shown(&dx), None);
    assert!(hides_cursor(&dx));
    assert_eq!(client_rect(hwnd), screen);

    // 非アクティブなら表示しない。
    move_cursor(x, screen.top);
    send(hwnd, WM_ACTIVATE, 0, 0);
    process(&dx);
    assert_eq!(shown(&dx), None);
    send(hwnd, WM_ACTIVATE, 1, 0);
    process(&dx);
    assert_eq!(items(&dx), MENU);
    dx.set_display_menu_flag(false).unwrap();
    process(&dx);
    assert_eq!(shown(&dx), None);
    dx.set_display_menu_flag(true).unwrap();
    assert_eq!(items(&dx), MENU);

    // 切り替えない設定では、常に表示する。
    move_cursor(x, screen.bottom - 1);
    dx.set_auto_menu_display_flag(false).unwrap();
    assert_eq!(items(&dx), MENU);
    process(&dx);
    assert_eq!(items(&dx), MENU);
    dx.set_auto_menu_display_flag(true).unwrap();
    assert_eq!(shown(&dx), None);

    // ウィンドウモードに戻すと、常に表示する。
    dx.change_window_mode(true).unwrap();
    assert_eq!(items(&dx), MENU);
    assert_eq!(common::client_size(&dx), (320, 240));
}

#[test]
fn 配置に失敗すると元のメニューに戻る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let before = window_rect(handle(&dx));
    fail_placements(1);
    assert!(matches!(
        dx.add_menu_item(TOP, "a", None),
        Err(Error::Window(WindowError::Os(_)))
    ));
    assert_eq!(shown(&dx), None);
    assert_eq!(dx.menu_item_id("a"), Err(NOT_FOUND));
    assert_eq!(window_rect(handle(&dx)), before);
    fail_placements(1);
    assert!(dx.add_menu_line(TOP).is_err());
    // 線が残っていれば、メニューを表示して、ウィンドウが高くなる。
    dx.set_display_menu_flag(true).unwrap();
    assert_eq!(window_rect(handle(&dx)), before);
    assert_eq!(dx.add_menu_item(TOP, "a", None), Ok(1));

    dx.add_key_accel(1, KeyInput::A, KeyAccelModifiers::NONE)
        .unwrap();
    select(&dx, 1);
    let with_menu = window_rect(handle(&dx));
    let failures: [Operation; 3] = [
        |dx| dx.set_use_menu_flag(false),
        |dx| dx.delete_menu_item_all(),
        |dx| dx.set_display_menu_flag(false),
    ];
    for fail in failures {
        fail_placements(1);
        assert!(fail(&dx).is_err());
        assert_eq!(items(&dx), "a#1");
        assert_eq!(window_rect(handle(&dx)), with_menu);
        assert!(dx.display_menu_flag());
        assert!(dx.check_menu_item_select_all());
    }
    dx.clear_menu_item_select();
    press(&dx, &[], VK_A);
    assert_eq!(dx.check_menu_item_select(1), Ok(true));

    // 2行になったメニューに高さを合わせられないと、加えた項目を取り除いて1行に戻す。
    fail_placements(1);
    assert!(dx.add_menu_item(TOP, &long_name(), None).is_err());
    assert_eq!(items(&dx), "a#1");
    assert_eq!(window_rect(handle(&dx)), with_menu);
    assert_eq!(common::client_size(&dx), (320, 240));
}

#[test]
fn メニューを変える途中で変わった大きさを残す() {
    let _lock = common::lock();
    let dx = Rc::new(common::builder().init().unwrap());
    dx.add_menu_item(TOP, "a", None).unwrap();
    let weak = Rc::downgrade(&dx);
    let called = Rc::new(Cell::new(false));
    let is_called = called.clone();
    dx.set_hook_win_proc(move |_, message, _, _| {
        if message == WM_WINDOWPOSCHANGED
            && !called.replace(true)
            && let Some(dx) = weak.upgrade()
        {
            dx.set_window_size(640, 480).unwrap();
        }
        None
    });
    dx.add_menu_item(TOP, "b", None).unwrap();
    assert!(is_called.get());
    assert_eq!(common::client_size(&dx), (640, 480));
    assert_eq!(dx.window_size_extend_rate(), Ok((2.0, 2.0)));
}

/// 項目が1つあるウィンドウで、`target`のメッセージの途中に`operate`を呼ぶ。`once`なら1回だけ呼ぶ。
fn with_hook(target: u32, once: bool, operate: impl Fn(&Dx) + 'static) -> Rc<Dx> {
    let dx = Rc::new(
        common::builder()
            .window_style_mode(WindowStyleMode::MaximizeButton)
            .init()
            .unwrap(),
    );
    dx.add_menu_item(TOP, "a", None).unwrap();
    let weak = Rc::downgrade(&dx);
    let running = Cell::new(false);
    dx.set_hook_win_proc(move |_, message, _, _| {
        if message == target
            && !running.replace(true)
            && let Some(dx) = weak.upgrade()
        {
            operate(&dx);
            running.set(once);
        }
        None
    });
    dx
}

/// 1行に収まらない名前。
fn long_name() -> String {
    "長い名前".repeat(20)
}

#[test]
fn メニューを変える途中のどのメッセージで設定を変えても合わせ直す() {
    let _lock = common::lock();
    for name in ["b", &long_name()] {
        for target in [WM_NCCALCSIZE, WM_WINDOWPOSCHANGED] {
            let dx = with_hook(target, true, |dx| dx.set_window_size(640, 480).unwrap());
            dx.add_menu_item(TOP, name, None).unwrap();
            assert_eq!(common::client_size(&dx), (640, 480), "{target}");
            assert_eq!(dx.window_size_extend_rate(), Ok((2.0, 2.0)));
            drop(dx);

            // 大きさを変えない設定。
            let dx = with_hook(target, false, |dx| {
                dx.set_window_min_size(100, 100).unwrap();
            });
            // 設定した位置ではなく、OSの操作で動かした位置を保つ。
            dx.set_window_position(10, 10).unwrap();
            let rect = window_rect(handle(&dx));
            let (width, height) = (rect.width() as i32, rect.height() as i32);
            // SAFETY: このスレッドのウィンドウである。
            unsafe { SetWindowPos(handle(&dx), None, 40, 50, width, height, SWP_NOZORDER) }
                .unwrap();
            dx.add_menu_item(TOP, name, None).unwrap();
            assert_eq!(common::client_size(&dx), (320, 240), "{target}");
            let rect = window_rect(handle(&dx));
            assert_eq!((rect.left, rect.top), (40, 50));
        }
    }
}

#[test]
fn 最大化中に設定が変わっても最大化したままにする() {
    let _lock = common::lock();
    let dx = with_hook(WM_NCCALCSIZE, false, |dx| {
        dx.set_window_min_size(100, 100).unwrap();
    });
    send(handle(&dx), WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
    let maximized = window_rect(handle(&dx));
    for index in 0..5 {
        let name = format!("{index}{}", long_name());
        dx.add_menu_item(TOP, &name, None).unwrap();
    }
    assert_eq!(window_rect(handle(&dx)), maximized);
    // SAFETY: 状態を調べるだけである。
    assert!(unsafe { IsZoomed(handle(&dx)) }.as_bool());
    send(handle(&dx), WM_SYSCOMMAND, SC_RESTORE as usize, 0);
    assert_eq!(common::client_size(&dx), (320, 240));
}

#[test]
fn 元に戻すときにosが決めた大きさを残す() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_change_enable_flag(true, true)
        .init()
        .unwrap();
    let hwnd = handle(&dx);
    dx.add_menu_item(TOP, "a", None).unwrap();
    send(hwnd, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
    dx.add_menu_item(TOP, "b", None).unwrap();
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: `placement`は大きさを設定済みで、呼び出しの間有効である。
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.unwrap();
    let normal = &mut placement.rcNormalPosition;
    normal.right += 100;
    normal.bottom += 90;
    let expected = (normal.right - normal.left, normal.bottom - normal.top);
    placement.showCmd = SW_SHOWNOACTIVATE.0 as u32;
    // SAFETY: 同上。
    unsafe { SetWindowPlacement(hwnd, &placement) }.unwrap();
    let rect = window_rect(hwnd);
    assert_eq!((rect.width() as i32, rect.height() as i32), expected);
}

/// 右の枠を`delta`だけ動かした状態にする。
fn drag_right(hwnd: HWND, delta: i32) {
    let window = window_rect(hwnd);
    let mut rect = RECT {
        left: window.left,
        top: window.top,
        right: window.right + delta,
        bottom: window.bottom,
    };
    let lparam = LPARAM((&raw mut rect) as isize);
    // SAFETY: `rect`は、呼び出しの間有効で、読み書きできる。
    unsafe {
        SendMessageW(
            hwnd,
            WM_SIZING,
            Some(WPARAM(WMSZ_RIGHT as usize)),
            Some(lparam),
        );
        SetWindowPos(
            hwnd,
            None,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOZORDER,
        )
    }
    .unwrap();
}

#[test]
fn 枠を離したときにメニューの行数が変わっていても比率を合わせる() {
    let _lock = common::lock();
    for has_tool_bar in [false, true] {
        let dx = common::builder()
            .window_size_change_enable_flag(true, true)
            .init()
            .unwrap();
        let hwnd = handle(&dx);
        if has_tool_bar {
            let image = base_image(ColorData::XRGB8, 16, &[[255, 0, 0, 255]; 256]);
            dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 1)
                .unwrap();
        }
        dx.set_window_size(640, 480).unwrap();
        for index in 0..3 {
            let name = format!("{index}{}", "長い名前".repeat(3));
            dx.add_menu_item(TOP, &name, None).unwrap();
        }
        // クライアント領域は、ツールバーを含む。
        let tool_bar = client_rect(hwnd).height() - 480;
        assert_eq!(tool_bar != 0, has_tool_bar);

        // 行が増えた分だけ低くなり、減った分だけ高くなる。
        for (delta, size, rate) in [(-320, (320, 240), 1.0), (320, (640, 480), 2.0)] {
            drag_right(hwnd, delta);
            let height = client_rect(hwnd).height() - tool_bar;
            assert_eq!(height < size.1, delta < 0);
            assert_ne!(height, size.1);
            send(hwnd, WM_EXITSIZEMOVE, 0, 0);
            assert_eq!(dx.window_size(), Ok(size));
            assert_eq!(client_rect(hwnd).height(), size.1 + tool_bar);
            // 画面を合わせない設定にしても、合わせた大きさを保つ。
            dx.set_window_size_change_enable_flag(true, false).unwrap();
            assert_eq!(dx.window_size(), Ok(size));
            dx.set_window_size_change_enable_flag(true, true).unwrap();
            assert_eq!(dx.window_size_extend_rate(), Ok((rate, rate)));
            let rect = window_rect(hwnd);
            dx.set_window_position(rect.left, rect.top).unwrap();
            assert_eq!(window_rect(hwnd), rect);
        }

        // 離すときにOSが幅を変えていれば、比率も高さも変えない。
        drag_right(hwnd, -320);
        let rect = window_rect(hwnd);
        let (width, height) = (rect.width() as i32 + 30, rect.height() as i32);
        // SAFETY: このスレッドのウィンドウである。
        unsafe { SetWindowPos(hwnd, None, rect.left, rect.top, width, height, SWP_NOZORDER) }
            .unwrap();
        send(hwnd, WM_EXITSIZEMOVE, 0, 0);
        assert_eq!(window_rect(hwnd).height() as i32, height);
        // 配置し直すと、変わっていない比率の大きさに戻る。
        dx.set_window_position(rect.left, rect.top).unwrap();
        assert_eq!(dx.window_size(), Ok((640, 480)));
    }
}

#[test]
fn 枠を動かしている間に行が増えても比率を合わせる() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_change_enable_flag(true, true)
        .init()
        .unwrap();
    let hwnd = handle(&dx);
    dx.add_menu_item(TOP, "a", None).unwrap();
    drag_right(hwnd, 160);
    dx.add_menu_item(TOP, &long_name(), None).unwrap();
    send(hwnd, WM_EXITSIZEMOVE, 0, 0);
    let rect = window_rect(hwnd);
    dx.set_window_position(rect.left, rect.top).unwrap();
    assert_eq!(common::client_size(&dx), (480, 360));
}

#[test]
fn 枠を離すときにosが高さを変えていれば残す() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_change_enable_flag(true, true)
        .init()
        .unwrap();
    let hwnd = handle(&dx);
    dx.add_menu_item(TOP, "a", None).unwrap();
    drag_right(hwnd, 100);
    let rect = window_rect(hwnd);
    let (width, height) = (rect.width() as i32, rect.height() as i32 + 50);
    // SAFETY: このスレッドのウィンドウである。
    unsafe { SetWindowPos(hwnd, None, rect.left, rect.top, width, height, SWP_NOZORDER) }.unwrap();
    let snapped = window_rect(hwnd);
    assert_eq!(snapped.height(), rect.height() + 50);
    send(hwnd, WM_EXITSIZEMOVE, 0, 0);
    assert_eq!(window_rect(hwnd), snapped);
}

/// 項目が1つあるウィンドウで、`target`のメッセージの途中に`operate`を1回だけ呼ぶ。
///
/// 返す値を`n`にすると、その後の`n`回目のメッセージで呼び、0に戻る。
fn with_countdown(target: u32, operate: impl Fn(&Dx) + 'static) -> (Rc<Dx>, Rc<Cell<u32>>) {
    let countdown = Rc::new(Cell::new(0_u32));
    let rest = countdown.clone();
    let dx = with_hook(target, false, |_| ());
    let weak = Rc::downgrade(&dx);
    dx.set_hook_win_proc(move |_, message, _, _| {
        if message == target && rest.get() != 0 {
            rest.update(|rest| rest - 1);
            if rest.get() == 0 {
                operate(&*weak.upgrade()?);
            }
        }
        None
    });
    (dx, countdown)
}

fn sys_command(dx: &Dx, command: u32) {
    send(handle(dx), WM_SYSCOMMAND, command as usize, 0);
}

fn is_zoomed(dx: &Dx) -> bool {
    // SAFETY: 状態を調べるだけである。
    unsafe { IsZoomed(handle(dx)) }.as_bool()
}

fn is_minimized(dx: &Dx) -> bool {
    // SAFETY: 状態を調べるだけである。
    unsafe { IsIconic(handle(dx)) }.as_bool()
}

#[test]
fn メニューを変える途中で最小化や最大化が解けても元の大きさに戻る() {
    let _lock = common::lock();
    for name in ["b", &long_name()] {
        for target in [WM_NCCALCSIZE, WM_WINDOWPOSCHANGED] {
            for command in [SC_MINIMIZE, SC_MAXIMIZE] {
                let (dx, countdown) = with_countdown(target, |dx| sys_command(dx, SC_RESTORE));
                sys_command(&dx, command);
                countdown.set(1);
                dx.add_menu_item(TOP, name, None).unwrap();
                let case = format!("{target} {command}");
                assert_eq!(countdown.get(), 0, "{case}");
                assert_eq!(common::client_size(&dx), (320, 240), "{case}");
                assert_eq!(dx.window_size_extend_rate(), Ok((1.0, 1.0)), "{case}");
            }
        }
    }
}

#[test]
fn メニューを隠す途中で最小化が解けても元の大きさに戻る() {
    let _lock = common::lock();
    // 最小化している間は、メニューを外しても`WM_NCCALCSIZE`は届かないが、様式の変更は必ず伝わる。
    let (dx, countdown) = with_countdown(WM_STYLECHANGED, |dx| sys_command(dx, SC_RESTORE));
    sys_command(&dx, SC_MINIMIZE);
    countdown.set(1);
    dx.set_display_menu_flag(false).unwrap();
    assert_eq!(countdown.get(), 0);
    assert!(!is_minimized(&dx));
    assert_eq!(common::client_size(&dx), (320, 240));
}

#[test]
fn 様式を変える直前に変わった表示の状態を残す() {
    let _lock = common::lock();
    // 配置に失敗しても、途中で変わった状態は残る。
    for failures in [0, 1] {
        // 拡張様式を先に変えるので、1回目は、様式を変える前に届く。
        let (dx, countdown) = with_countdown(WM_STYLECHANGED, move |dx| {
            sys_command(dx, SC_RESTORE);
            fail_placements(failures);
        });
        sys_command(&dx, SC_MINIMIZE);
        countdown.set(1);
        // 失敗しても、状態が変わったので、もう一度試して成功する。
        dx.set_window_style_mode(WindowStyleMode::ToolWindow)
            .unwrap();
        assert_eq!(countdown.get(), 0);
        assert!(!is_minimized(&dx), "{failures}");
        assert_eq!(common::client_size(&dx), (320, 240), "{failures}");
        drop(dx);

        let (dx, countdown) = with_countdown(WM_STYLECHANGED, move |dx| {
            dx.set_window_visible_flag(true).unwrap();
            fail_placements(failures);
        });
        dx.set_window_visible_flag(false).unwrap();
        let before = ex_style(handle(&dx));
        countdown.set(1);
        let result = dx.set_window_style_mode(WindowStyleMode::ToolWindow);
        assert_eq!(result.is_err(), failures != 0);
        assert_eq!(ex_style(handle(&dx)) == before, failures != 0);
        assert_eq!(countdown.get(), 0);
        // SAFETY: 状態を調べるだけである。
        let visible = unsafe { IsWindowVisible(handle(&dx)) }.as_bool();
        assert!(visible, "{failures}");
    }
}

#[test]
fn メニューを変える途中で最小化しても元の状態に戻る() {
    let _lock = common::lock();
    for name in ["b", &long_name()] {
        for target in [WM_NCCALCSIZE, WM_WINDOWPOSCHANGED] {
            let (dx, countdown) = with_countdown(target, |dx| sys_command(dx, SC_MINIMIZE));
            sys_command(&dx, SC_MAXIMIZE);
            countdown.set(1);
            dx.add_menu_item(TOP, name, None).unwrap();
            assert_eq!(countdown.get(), 0, "{target}");
            assert!(is_minimized(&dx), "{target}");
            sys_command(&dx, SC_RESTORE);
            assert!(is_zoomed(&dx), "{target}");
            sys_command(&dx, SC_RESTORE);
            assert_eq!(common::client_size(&dx), (320, 240), "{target}");
        }
    }
}

#[test]
fn メニューの高さを合わせる途中で設定や状態が変わっても合わせ直す() {
    let _lock = common::lock();
    // 1回目はメニューを変えるとき、2回目は、増えた行に合わせて高くするときに届く。
    for count in [1, 2] {
        for target in [WM_NCCALCSIZE, WM_WINDOWPOSCHANGING] {
            let case = format!("{target} {count}");
            let (dx, countdown) = with_countdown(target, |dx| {
                dx.set_window_size(640, 480).unwrap();
            });
            countdown.set(count);
            dx.add_menu_item(TOP, &long_name(), None).unwrap();
            assert_eq!(countdown.get(), 0, "{case}");
            assert_eq!(common::client_size(&dx), (640, 480), "{case}");
            drop(dx);

            let (dx, countdown) = with_countdown(target, |dx| sys_command(dx, SC_MINIMIZE));
            countdown.set(count);
            dx.add_menu_item(TOP, &long_name(), None).unwrap();
            assert_eq!(countdown.get(), 0, "{case}");
            sys_command(&dx, SC_RESTORE);
            assert_eq!(common::client_size(&dx), (320, 240), "{case}");
            drop(dx);

            let (dx, countdown) = with_countdown(target, |dx| sys_command(dx, SC_MAXIMIZE));
            countdown.set(count);
            dx.add_menu_item(TOP, &long_name(), None).unwrap();
            assert_eq!(countdown.get(), 0, "{case}");
            assert!(is_zoomed(&dx), "{case}");
            sys_command(&dx, SC_RESTORE);
            assert_eq!(common::client_size(&dx), (320, 240), "{case}");
        }
    }
}

#[test]
fn 元に戻して高さを合わせる途中で変えた大きさを残す() {
    let _lock = common::lock();
    for target in [WM_NCCALCSIZE, WM_WINDOWPOSCHANGING] {
        for command in [SC_MINIMIZE, SC_MAXIMIZE] {
            let (dx, countdown) = with_countdown(target, |dx| {
                dx.set_window_size(640, 480).unwrap();
            });
            sys_command(&dx, command);
            dx.add_menu_item(TOP, &long_name(), None).unwrap();
            // 1回目は元に戻すとき、2回目は高さを合わせるときに届く。
            countdown.set(2);
            sys_command(&dx, SC_RESTORE);
            assert_eq!(countdown.get(), 0, "{target} {command}");
            assert_eq!(common::client_size(&dx), (640, 480), "{target} {command}");
        }
    }
}

fn set_up_tool_bar(dx: &Dx) -> Result<(), Error> {
    let image = base_image(ColorData::XRGB8, 16, &[[255, 0, 0, 255]; 256]);
    dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 1)
}

/// `commands`の状態で、メニューかツールバーを変える途中のさまざまなメッセージで、さまざまな操作をする。
///
/// どの場合も、元の状態に戻すと、描画画面の大きさとウィンドウの位置が変わっていないことを確かめる。
fn check_interruptions(commands: &[u32]) {
    const LONG: u16 = 100;
    const ORIGIN: (i32, i32) = (111, 122);
    let add = |dx: &Dx| dx.add_menu_item(TOP, &long_name(), None).map(drop);
    let changes: [(&str, Operation); 4] = [
        ("add", add),
        ("hide", |dx| dx.set_display_menu_flag(false)),
        ("show", |dx| dx.set_display_menu_flag(true)),
        ("tool bar", set_up_tool_bar),
    ];
    let interruptions: [(&str, Operation); 5] = [
        ("add", add),
        ("delete", |dx| dx.delete_menu_item(LONG)),
        ("minimize", |dx| {
            sys_command(dx, SC_MINIMIZE);
            Ok(())
        }),
        ("maximize", |dx| {
            sys_command(dx, SC_MAXIMIZE);
            Ok(())
        }),
        ("restore", |dx| {
            sys_command(dx, SC_RESTORE);
            Ok(())
        }),
    ];
    let restore = |dx: &Dx| {
        // 最大化してから最小化していると、2回かかる。
        for _ in 0..2 {
            if is_minimized(dx) || is_zoomed(dx) {
                sys_command(dx, SC_RESTORE);
            }
        }
    };

    let operation = Rc::new(Cell::new(interruptions[0].1));
    for target in [WM_NCCALCSIZE, WM_WINDOWPOSCHANGING, WM_STYLECHANGED] {
        let current = operation.clone();
        let (dx, countdown) = with_countdown(target, move |dx| current.get()(dx).unwrap());
        let hwnd = handle(&dx);
        sys_command(&dx, SC_MAXIMIZE);
        let maximized = window_rect(hwnd);
        let mut called = 0;
        for (change, apply) in changes {
            for (interruption, interrupt) in interruptions {
                for count in 1..=3 {
                    let case = format!("{commands:?} {change} {interruption} {target} {count}");
                    // 前の場合の状態を片付ける。
                    restore(&dx);
                    // なければ失敗する。
                    let _ = dx.delete_tool_bar();
                    dx.set_use_menu_flag(false).unwrap();
                    dx.set_display_menu_flag(change != "show").unwrap();
                    dx.add_menu_item(TOP, "a", None).unwrap();
                    dx.add_menu_item(TOP, &long_name(), None).unwrap();
                    dx.add_menu_item(TOP, &long_name(), Some(LONG)).unwrap();
                    dx.set_window_position(ORIGIN.0, ORIGIN.1).unwrap();
                    for command in commands {
                        sys_command(&dx, *command);
                    }

                    operation.set(interrupt);
                    countdown.set(count);
                    apply(&dx).unwrap();
                    // メッセージが届く回数は、操作で異なる。
                    called += u32::from(countdown.replace(0) == 0);
                    if is_zoomed(&dx) {
                        assert_eq!(window_rect(hwnd), maximized, "{case}");
                    }
                    restore(&dx);
                    assert_eq!(dx.window_size(), Ok((320, 240)), "{case}");
                    let rect = window_rect(hwnd);
                    assert_eq!((rect.left, rect.top), ORIGIN, "{case}");
                }
            }
        }
        println!("{commands:?} {target}: {called}");
        // 最小化している間は、配置が変わらないため、様式の変更のほかは届くとは限らない。
        if target == WM_STYLECHANGED || !commands.contains(&SC_MINIMIZE) {
            assert!(called >= 10, "{commands:?} {target}: {called}");
        }
    }
}

#[test]
fn 通常の大きさでメニューを変える途中の操作で大きさと位置が変わらない() {
    let _lock = common::lock();
    check_interruptions(&[]);
}

#[test]
fn 最大化中にメニューを変える途中の操作で大きさと位置が変わらない() {
    let _lock = common::lock();
    check_interruptions(&[SC_MAXIMIZE]);
}

#[test]
fn 最小化中にメニューを変える途中の操作で大きさと位置が変わらない() {
    let _lock = common::lock();
    check_interruptions(&[SC_MINIMIZE]);
}

#[test]
fn 最大化から最小化してメニューを変える途中の操作で大きさと位置が変わらない() {
    let _lock = common::lock();
    check_interruptions(&[SC_MAXIMIZE, SC_MINIMIZE]);
}

#[test]
fn 枠を離したときに高さを合わせる途中で変えた大きさを残す() {
    let _lock = common::lock();
    let (dx, countdown) = with_countdown(WM_WINDOWPOSCHANGING, |dx| {
        dx.set_window_size(480, 360).unwrap();
    });
    dx.set_window_size_change_enable_flag(true, true).unwrap();
    dx.set_window_size(640, 480).unwrap();
    for index in 0..3 {
        let name = format!("{index}{}", "長い名前".repeat(3));
        dx.add_menu_item(TOP, &name, None).unwrap();
    }
    drag_right(handle(&dx), -320);
    countdown.set(1);
    send(handle(&dx), WM_EXITSIZEMOVE, 0, 0);
    assert_eq!(countdown.get(), 0);
    assert_eq!(common::client_size(&dx), (480, 360));
}

#[test]
fn メニューを変える途中でフルスクリーンにしても画面全体に表示する() {
    let _lock = common::lock();
    for name in ["b", &long_name()] {
        for target in [WM_NCCALCSIZE, WM_WINDOWPOSCHANGED] {
            for command in [SC_RESTORE, SC_MAXIMIZE] {
                let (dx, countdown) = with_countdown(target, |dx| {
                    dx.change_window_mode(false).unwrap();
                });
                dx.change_window_mode(false).unwrap();
                let full = window_rect(handle(&dx));
                dx.change_window_mode(true).unwrap();
                sys_command(&dx, command);
                assert_ne!(window_rect(handle(&dx)), full);
                countdown.set(1);
                dx.add_menu_item(TOP, name, None).unwrap();
                assert_eq!(countdown.get(), 0, "{target}");
                assert!(!dx.window_mode_flag(), "{target}");
                assert_eq!(window_rect(handle(&dx)), full, "{target}");
            }
        }
    }

    // フルスクリーンのまま、最小化が解けるか、最大化される。
    for target in [WM_NCCALCSIZE, WM_WINDOWPOSCHANGED] {
        for (before, during) in [(Some(SC_MINIMIZE), SC_RESTORE), (None, SC_MAXIMIZE)] {
            let (dx, countdown) = with_countdown(target, move |dx| sys_command(dx, during));
            dx.change_window_mode(false).unwrap();
            dx.set_auto_menu_display_flag(false).unwrap();
            let full = window_rect(handle(&dx));
            if let Some(command) = before {
                sys_command(&dx, command);
            }
            countdown.set(1);
            dx.add_menu_item(TOP, "b", None).unwrap();
            assert_eq!(countdown.get(), 0, "{target}");
            assert!(!is_minimized(&dx), "{target}");
            assert_eq!(window_rect(handle(&dx)), full, "{target}");
        }
    }
}

/// ウィンドウの位置を決める操作の途中で、メニューかツールバーの表示を変えても、決めた位置に置く。
#[test]
fn 位置を変える途中でメニューの表示を変えても指定した位置に置く() {
    let _lock = common::lock();
    let hide: Operation = |dx| dx.set_display_menu_flag(false);
    let borderless: Operation = |dx| dx.set_use_borderless_window_flag(true);
    let move_and_add: Operation = |dx| {
        dx.set_window_position(500, 300)?;
        dx.add_menu_item(TOP, &long_name(), None).map(drop)
    };
    let add: Operation = |dx| dx.add_menu_item(TOP, "b", None).map(drop);
    let operation = Rc::new(Cell::new(hide));
    for target in [WM_NCCALCSIZE, WM_WINDOWPOSCHANGING] {
        let current = operation.clone();
        let (dx, countdown) = with_countdown(target, move |dx| current.get()(dx).unwrap());
        // `during`の途中で`interrupt`を呼ぶ。
        let run = |interrupt: Operation, during: Operation| {
            // なければ失敗する。
            let _ = dx.delete_tool_bar();
            dx.set_use_borderless_window_flag(false).unwrap();
            dx.set_use_menu_flag(false).unwrap();
            dx.set_display_menu_flag(true).unwrap();
            dx.add_menu_item(TOP, "a", None).unwrap();
            dx.set_window_size(320, 240).unwrap();
            dx.set_window_position(111, 122).unwrap();
            operation.set(interrupt);
            countdown.set(1);
            during(&dx).unwrap();
            assert_eq!(countdown.get(), 0, "{target}");
            let rect = window_rect(handle(&dx));
            (rect.left, rect.top)
        };
        for interrupt in [hide, set_up_tool_bar, borderless] {
            let position = run(interrupt, |dx| dx.set_window_position(500, 300));
            assert_eq!(position, (500, 300), "{target}");
            assert_eq!(dx.window_size(), Ok((320, 240)), "{target}");

            // 大きさを変えるときと、ウィンドウモードに戻すときは、ディスプレイの中央に移る。
            run(interrupt, |dx| dx.set_window_size(400, 300));
            assert_centered(&dx);
            assert_eq!(dx.window_size(), Ok((400, 300)), "{target}");
        }
        // 途中で位置を変えてから、位置を保つ操作をする。
        for during in [set_up_tool_bar, add] {
            assert_eq!(run(move_and_add, during), (500, 300), "{target}");
            assert_eq!(dx.window_size(), Ok((320, 240)), "{target}");
        }
        for interrupt in [hide, set_up_tool_bar, borderless] {
            run(add, |dx| dx.set_window_position(111, 122));
            let _ = dx.delete_tool_bar();
            dx.set_use_borderless_window_flag(false).unwrap();
            dx.set_display_menu_flag(true).unwrap();
            dx.change_window_mode(false).unwrap();
            operation.set(interrupt);
            countdown.set(1);
            dx.change_window_mode(true).unwrap();
            assert_eq!(countdown.get(), 0, "{target}");
            assert_centered(&dx);
            assert_eq!(dx.window_size(), Ok((320, 240)), "{target}");
        }
    }
}

#[test]
fn 利用者が動かしたウィンドウを途中で最大化しても元の位置に戻る() {
    let _lock = common::lock();
    let (dx, countdown) = with_countdown(WM_NCCALCSIZE, |dx| {
        dx.set_window_min_size(100, 100).unwrap();
        sys_command(dx, SC_MAXIMIZE);
    });
    let rect = window_rect(handle(&dx));
    let (width, height) = (rect.width() as i32, rect.height() as i32);
    // SAFETY: このスレッドのウィンドウである。
    unsafe { SetWindowPos(handle(&dx), None, 333, 222, width, height, SWP_NOZORDER) }.unwrap();
    countdown.set(1);
    dx.add_menu_item(TOP, "b", None).unwrap();
    assert_eq!(countdown.get(), 0);
    if is_zoomed(&dx) {
        sys_command(&dx, SC_RESTORE);
    }
    let rect = window_rect(handle(&dx));
    assert_eq!((rect.left, rect.top), (333, 222));
}

#[test]
fn 最大化中にメニューを隠せなければ最大化したままにする() {
    let _lock = common::lock();
    let (dx, _) = with_countdown(WM_NCCALCSIZE, |_| ());
    sys_command(&dx, SC_MAXIMIZE);
    fail_placements(1);
    assert!(dx.set_display_menu_flag(false).is_err());
    assert!(is_zoomed(&dx));
    assert_eq!(items(&dx), "a#1");
}

#[test]
fn 途中で最大化した後に大きさを変えれば最大化しない() {
    let _lock = common::lock();
    let dx = with_hook(WM_NCCALCSIZE, false, |_| ());
    let weak = Rc::downgrade(&dx);
    let step = Cell::new(0);
    dx.set_hook_win_proc(move |_, message, _, _| {
        if message == WM_NCCALCSIZE {
            let dx = weak.upgrade()?;
            if step.get() == 0 {
                step.set(1);
                sys_command(&dx, SC_MAXIMIZE);
                step.set(2);
            } else if step.get() == 2 && !is_zoomed(&dx) {
                step.set(3);
                dx.set_window_size(400, 300).unwrap();
            }
        }
        None
    });
    dx.add_menu_item(TOP, &long_name(), None).unwrap();
    assert!(!is_zoomed(&dx));
    assert_eq!(common::client_size(&dx), (400, 300));
}

/// 作業領域のおよそ中央にあることを確かめる。途中で枠やメニューが変わると、その分だけずれる。
fn assert_centered(dx: &Dx) {
    let rect = window_rect(handle(dx));
    let mut work = RECT::default();
    // SAFETY: `work`は書き込み可能な`RECT`で、呼び出しの間有効である。
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut work).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .unwrap();
    let x = (rect.left + rect.right - work.left - work.right) / 2;
    let y = (rect.top + rect.bottom - work.top - work.bottom) / 2;
    assert!(x.abs() <= 20 && y.abs() <= 60, "{rect:?} {work:?}");
}

#[test]
fn 失敗しても途中で変わった設定と項目を残す() {
    let _lock = common::lock();
    // 途中で変えた大きさ。
    let dx = with_hook(WM_WINDOWPOSCHANGED, true, |dx| {
        dx.set_window_size(640, 480).unwrap();
        fail_placements(1);
    });
    assert!(dx.add_menu_item(TOP, &long_name(), None).is_err());
    assert_eq!(items(&dx), "a#1");
    assert_eq!(common::client_size(&dx), (640, 480));
    drop(dx);

    // 途中で作り直したメニュー。
    let dx = with_hook(WM_STYLECHANGED, true, |dx| {
        dx.set_use_menu_flag(true).unwrap();
        dx.add_menu_item(TOP, "new", Some(9)).unwrap();
        fail_placements(100);
    });
    assert!(dx.set_use_menu_flag(false).is_err());
    fail_placements(0);
    dx.add_menu_item(TOP, "b", Some(10)).unwrap();
    assert_eq!(items(&dx), "new#9,b#10");
    drop(dx);

    // 途中で、同じメニューの中で入れ替えた項目。
    let dx = with_hook(WM_NCCALCSIZE, true, |dx| {
        dx.delete_menu_item("a").unwrap();
        dx.delete_menu_item(5).unwrap();
        dx.add_menu_item(TOP, "x", Some(7)).unwrap();
        dx.add_menu_item(TOP, "y", Some(8)).unwrap();
        fail_placements(100);
    });
    assert!(dx.add_menu_item(TOP, &long_name(), Some(5)).is_err());
    fail_placements(0);
    assert_eq!(items(&dx), "x#7,y#8");
    drop(dx);

    // 線は番号で消せないので、加えた線は残る。
    let dx = with_hook(WM_NCCALCSIZE, true, |dx| {
        dx.delete_menu_item("a").unwrap();
        dx.add_menu_item(TOP, "x", Some(7)).unwrap();
        dx.add_menu_item(TOP, "y", Some(8)).unwrap();
        dx.set_window_min_size(100, 100).unwrap();
        fail_placements(100);
    });
    assert!(dx.add_menu_line(TOP).is_err());
    fail_placements(0);
    assert_eq!(items(&dx), "-,x#7,y#8");
}

#[test]
fn フルスクリーンでメニューを変えてもウィンドウモードに戻すときの位置を保つ() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    dx.add_menu_item(TOP, "a", None).unwrap();
    dx.change_window_mode(false).unwrap();
    dx.set_auto_menu_display_flag(false).unwrap();
    dx.set_window_position(40, 50).unwrap();
    dx.add_menu_item(TOP, "b", None).unwrap();
    dx.change_window_mode(true).unwrap();
    let rect = window_rect(handle(&dx));
    assert_eq!((rect.left, rect.top), (40, 50));
}

#[test]
fn 高さを合わせられなければ矩形も戻す() {
    let _lock = common::lock();
    let dx = Rc::new(common::builder().init().unwrap());
    let hwnd = handle(&dx);
    dx.set_display_menu_flag(false).unwrap();
    dx.add_menu_item(TOP, &long_name(), None).unwrap();
    dx.add_menu_item(TOP, &long_name(), None).unwrap();
    let before = window_rect(hwnd);
    let failed = Cell::new(false);
    dx.set_hook_win_proc(move |hwnd, message, _, _| {
        // 1行分だけ高くした後で、残りの高さを合わせるときに失敗させる。
        if message == WM_WINDOWPOSCHANGED && window_rect(hwnd) != before && !failed.replace(true) {
            fail_placements(1);
        }
        None
    });
    assert!(dx.set_display_menu_flag(true).is_err());
    assert_eq!(shown(&dx), None);
    assert_eq!(window_rect(hwnd), before);
    assert_eq!(common::client_size(&dx), (320, 240));
}

#[test]
fn 最小化と最大化の間に行が増えても元の大きさに戻る() {
    let _lock = common::lock();
    for (command, fit) in [
        (SC_MINIMIZE, true),
        (SC_MAXIMIZE, true),
        (SC_MINIMIZE, false),
    ] {
        let dx = common::builder()
            .window_style_mode(WindowStyleMode::MaximizeButton)
            .window_size_change_enable_flag(true, fit)
            .init()
            .unwrap();
        let hwnd = handle(&dx);
        dx.add_menu_item(TOP, "a", None).unwrap();
        let before = window_rect(hwnd);
        send(hwnd, WM_SYSCOMMAND, command as usize, 0);
        let maximized = window_rect(hwnd);
        for index in 0..4 {
            dx.add_menu_item(TOP, &format!("{index}{}", "長い名前".repeat(5)), None)
                .unwrap();
        }
        // 最大化している間は、ウィンドウの大きさを変えない。
        assert_eq!(window_rect(hwnd), maximized);
        send(hwnd, WM_SYSCOMMAND, SC_RESTORE as usize, 0);
        assert_eq!(common::client_size(&dx), (320, 240), "{command} {fit}");
        assert_eq!(dx.window_size_extend_rate(), Ok((1.0, 1.0)));
        let after = window_rect(hwnd);
        assert!(after.height() > before.height());

        // 行が減ったときも、同じように戻る。
        send(hwnd, WM_SYSCOMMAND, command as usize, 0);
        for id in 2..=5 {
            dx.delete_menu_item(id).unwrap();
        }
        send(hwnd, WM_SYSCOMMAND, SC_RESTORE as usize, 0);
        assert_eq!(common::client_size(&dx), (320, 240), "{command} {fit}");
        assert_eq!(window_rect(hwnd), before);
    }
}

#[test]
fn ウィンドウの破棄中に加えたメニューは残らない() {
    let _lock = common::lock();
    for target in [WM_DESTROY, WM_NCCALCSIZE, WM_NCDESTROY] {
        let dx = Rc::new(with_menu());
        let weak = Rc::downgrade(&dx);
        let (destroying, called) = (Cell::new(false), Cell::new(false));
        dx.set_hook_win_proc(move |_, message, _, _| {
            if message == WM_DESTROY {
                destroying.set(true);
            }
            if message == target
                && destroying.get()
                && !called.replace(true)
                && let Some(dx) = weak.upgrade()
            {
                let _ = dx.add_menu_item(TOP, "新", None);
            }
            None
        });
        // SAFETY: このスレッドのウィンドウである。
        unsafe { DestroyWindow(handle(&dx)) }.unwrap();
        assert!(!dx.use_menu_flag(), "{target}");
    }
}

#[test]
fn 関数を手放すときのpanicは終了の失敗になる() {
    struct PanicOnDrop;
    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("破棄");
        }
    }
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let guard = PanicOnDrop;
    dx.set_menu_item_select_call_back_function(move |_, _| {
        let _ = &guard;
    })
    .unwrap();
    let message = "破棄".to_owned();
    assert_eq!(dx.end(), Err(Error::CallbackPanicked { message }));
}

#[test]
fn 大きさが変わる途中でメニューを変えられる() {
    let _lock = common::lock();
    let dx = Rc::new(common::builder().init().unwrap());
    let before = window_rect(handle(&dx));
    let weak = Rc::downgrade(&dx);
    let called = Cell::new(false);
    dx.set_hook_win_proc(move |_, message, _, _| {
        if message == WM_SIZE
            && !called.replace(true)
            && let Some(dx) = weak.upgrade()
        {
            dx.set_use_menu_flag(false).unwrap();
        }
        None
    });
    let _ = dx.add_menu_item(TOP, "a", None);
    assert!(!dx.use_menu_flag());
    assert_eq!(shown(&dx), None);
    assert_eq!(window_rect(handle(&dx)), before);
    assert_eq!(common::client_size(&dx), (320, 240));
}

/// このプロセスが使っている、ウィンドウやメニューなどのUSERのハンドルの数を返す。
fn user_object_count() -> u32 {
    use dxrust::windows::Win32::System::Threading::{GR_USEROBJECTS, GetGuiResources};
    // SAFETY: 数を調べるだけである。
    unsafe { GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS) }
}

#[test]
fn 終了するとメニューとキーの割り当てを解放する() {
    let _lock = common::lock();
    let use_all = || {
        let dx = with_menu();
        dx.add_key_accel(2, KeyInput::A, KeyAccelModifiers::NONE)
            .unwrap();
        dx.delete_menu_item_all().unwrap();
        dx.add_menu_item(TOP, "a", None).unwrap();
        dx.add_menu_item("a", "b", None).unwrap();
        dx.add_key_accel("b", KeyInput::A, KeyAccelModifiers::NONE)
            .unwrap();
        menu_of(handle(&dx))
    };
    use_all();
    let before = user_object_count();
    for _ in 0..5 {
        let menu = use_all();
        // SAFETY: ハンドルを調べるだけである。
        assert!(!unsafe { IsMenu(menu) }.as_bool());
    }
    let after = user_object_count();
    assert!(after < before + 5, "{before}から{after}に増えた");
}

#[test]
fn ウィンドウが破棄された後はエラーになる() {
    let _lock = common::lock();
    let dx = with_menu();
    dx.add_key_accel(2, KeyInput::A, KeyAccelModifiers::NONE)
        .unwrap();
    // SAFETY: このスレッドが作ったウィンドウである。
    unsafe { DestroyWindow(handle(&dx)) }.unwrap();
    assert_every_function_fails(&dx, WindowError::Destroyed);
    assert_eq!(
        dx.set_mouse_disp_ignore_menu_flag(true),
        Err(WindowError::Destroyed.into())
    );
    assert_eq!(dx.process_message(), Ok(false));
    dx.end().unwrap();
}

#[track_caller]
fn assert_every_function_fails(dx: &Dx, error: WindowError) {
    let error = Error::from(error);
    let none = KeyAccelModifiers::NONE;
    let results = [
        dx.set_use_menu_flag(true),
        dx.set_use_menu_flag(false),
        dx.add_menu_item(TOP, "a", None).map(drop),
        dx.add_menu_line(TOP),
        dx.insert_menu_item("a", "b", None).map(drop),
        dx.insert_menu_line("a"),
        dx.delete_menu_item("a"),
        dx.delete_menu_item_all(),
        dx.check_menu_item_select("a").map(drop),
        dx.set_menu_item_enable("a", true),
        dx.set_menu_item_mark("a", MenuItemMark::Check),
        dx.menu_item_id("a").map(drop),
        dx.menu_item_name(1).map(drop),
        dx.load_menu_resource(1),
        dx.set_menu_item_select_call_back_function(|_, _| {}),
        dx.clear_menu_item_select_call_back_function(),
        dx.set_display_menu_flag(false),
        dx.set_auto_menu_display_flag(false),
        dx.add_key_accel("a", KeyInput::A, none),
        dx.clear_key_accel(),
    ];
    for (index, result) in results.into_iter().enumerate() {
        assert_eq!(result, Err(error.clone()), "{index}");
    }
    // 失敗したときは、設定を変えない。
    assert!(!dx.use_menu_flag());
    assert!(dx.display_menu_flag());
    assert!(!dx.check_menu_item_select_all());
}

#[test]
fn ウィンドウがない設定と利用者のウィンドウでは使えない() {
    let _lock = common::lock();
    let dx = common::builder().not_win(true).init().unwrap();
    assert_every_function_fails(&dx, WindowError::Disabled);
    assert_eq!(
        dx.set_mouse_disp_ignore_menu_flag(true),
        Err(WindowError::Disabled.into())
    );
    drop(dx);
    let window = ColorWindow::new(Rect::new(0, 0, 64, 48), [0, 0, 0, 255]);
    let dx = common::builder().user_window(window.0).init().unwrap();
    assert_every_function_fails(&dx, WindowError::UserWindow);
    send(window.0, WM_COMMAND, 1, 0);
    assert!(!dx.check_menu_item_select_all());
}
