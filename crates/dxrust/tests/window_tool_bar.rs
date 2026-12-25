//! ツールバーの試験。

#![cfg(windows)]

mod common;

use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};

use common::{
    TempDir,
    graph::{Rgba, base_image, clear},
    window::{ColorWindow, client_rect, handle, send, style, wait_screen, window_rect},
};
use dxrust::{
    BaseImage,
    ColorData,
    ColorU8,
    CoreError,
    Dx,
    Error,
    MenuParent,
    MouseButton,
    MouseInputLog,
    Palette,
    Rect,
    ResourceId,
    ShapeStyle,
    SwapEffect,
    SystemError,
    ToolBarButtonState,
    ToolBarButtonType,
    ToolBarImage,
    WindowError,
    WindowStyleMode,
    WindowZOrder,
    testing::{fail_placements, presentation},
    windows::{
        Win32::{
            Foundation::{FreeLibrary, HWND, LPARAM, RECT, WPARAM},
            System::Threading::{
                GR_GDIOBJECTS,
                GR_USEROBJECTS,
                GetCurrentProcess,
                GetGuiResources,
            },
            UI::{
                Controls::{
                    BTNS_CHECK,
                    BTNS_GROUP,
                    BTNS_SEP,
                    TB_BUTTONCOUNT,
                    TB_GETBUTTON,
                    TB_GETITEMRECT,
                    TBBUTTON,
                    TBSTATE_CHECKED,
                    TBSTATE_ENABLED,
                    TBSTATE_INDETERMINATE,
                    TBSTATE_PRESSED,
                    TOOLBARCLASSNAMEW,
                },
                WindowsAndMessaging::{
                    DestroyWindow,
                    FindWindowExW,
                    GetCursorPos,
                    GetSystemMetrics,
                    IsWindow,
                    IsWindowVisible,
                    SC_MAXIMIZE,
                    SC_RESTORE,
                    SM_CYMENU,
                    SWP_NOZORDER,
                    SendMessageW,
                    SetWindowPos,
                    WM_COMMAND,
                    WM_ERASEBKGND,
                    WM_LBUTTONDOWN,
                    WM_LBUTTONUP,
                    WM_NCDESTROY,
                    WM_NOTIFY,
                    WM_PARENTNOTIFY,
                    WM_SIZE,
                    WM_SIZING,
                    WM_STYLECHANGED,
                    WM_SYSCOMMAND,
                    WM_WINDOWPOSCHANGED,
                    WMSZ_RIGHT,
                    WS_CLIPCHILDREN,
                    WS_VISIBLE,
                },
            },
        },
        core::PCWSTR,
    },
};

const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];
const YELLOW: Rgba = [255, 255, 0, 255];

const NORMAL: ToolBarButtonType = ToolBarButtonType::Normal;
const CHECK: ToolBarButtonType = ToolBarButtonType::Check;
const GROUP: ToolBarButtonType = ToolBarButtonType::Group;
const ENABLE: ToolBarButtonState = ToolBarButtonState::Enable;
const PRESSED: ToolBarButtonState = ToolBarButtonState::Pressed;
const DISABLE: ToolBarButtonState = ToolBarButtonState::Disable;
const PRESSED_DISABLE: ToolBarButtonState = ToolBarButtonState::PressedDisable;

const NOT_CREATED: Error = Error::Window(WindowError::ToolBarNotCreated);
const NOT_FOUND: Error = Error::Window(WindowError::ToolBarButtonNotFound);

/// 1つの色で塗った、1辺が`size`のボタンの画像を、横に並べる。
fn button_image(size: u32, colors: &[Rgba]) -> BaseImage {
    let width = size * colors.len() as u32;
    let pixels: Vec<_> = (0..width * size)
        .map(|index| colors[(index % width / size) as usize])
        .collect();
    base_image(ColorData::XRGB8, width, &pixels)
}

/// 16×16の3つのボタンの画像で、ツールバーを準備する。
fn setup(dx: &Dx) {
    let image = button_image(16, &[RED, GREEN, YELLOW]);
    dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 3)
        .unwrap();
}

fn with_tool_bar() -> Dx {
    let dx = common::builder().init().unwrap();
    setup(&dx);
    dx
}

fn find_tool_bar(dx: &Dx) -> Option<HWND> {
    // SAFETY: 子のウィンドウを調べるだけである。
    unsafe { FindWindowExW(Some(handle(dx)), None, TOOLBARCLASSNAMEW, None) }.ok()
}

fn tool_bar(dx: &Dx) -> HWND {
    find_tool_bar(dx).unwrap()
}

fn is_shown(hwnd: HWND) -> bool {
    style(hwnd) & WS_VISIBLE.0 != 0
}

fn button_count(dx: &Dx) -> isize {
    send(tool_bar(dx), TB_BUTTONCOUNT, 0, 0)
}

/// `index`番目のボタンの、画像の番号、状態、様式を、OSから読む。
fn button(dx: &Dx, index: usize) -> (i32, u32, u32) {
    let mut button = TBBUTTON::default();
    // SAFETY: `button`は書き込み可能で、呼び出しの間だけ使われる。
    let result = unsafe {
        SendMessageW(
            tool_bar(dx),
            TB_GETBUTTON,
            Some(WPARAM(index)),
            Some(LPARAM((&raw mut button) as isize)),
        )
    };
    assert_ne!(result.0, 0);
    (button.iBitmap, button.fsState.into(), button.fsStyle.into())
}

/// `index`番目のボタンの中心を、ツールバーの座標で返す。
fn button_center(dx: &Dx, index: usize) -> (i32, i32) {
    let mut rect = RECT::default();
    // SAFETY: `rect`は書き込み可能で、呼び出しの間だけ使われる。
    let result = unsafe {
        SendMessageW(
            tool_bar(dx),
            TB_GETITEMRECT,
            Some(WPARAM(index)),
            Some(LPARAM((&raw mut rect) as isize)),
        )
    };
    assert_ne!(result.0, 0);
    (
        i32::midpoint(rect.left, rect.right),
        i32::midpoint(rect.top, rect.bottom),
    )
}

fn press(dx: &Dx, index: usize) {
    let (x, y) = button_center(dx, index);
    send(tool_bar(dx), WM_LBUTTONDOWN, 1, (y << 16 | x) as isize);
}

/// `index`番目のボタンをクリックする。
fn click(dx: &Dx, index: usize) {
    press(dx, index);
    let (x, y) = button_center(dx, index);
    send(tool_bar(dx), WM_LBUTTONUP, 0, (y << 16 | x) as isize);
    assert!(dx.process_message().unwrap());
}

#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, argument: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, argument),
        other => panic!("{argument}の誤りにならない: {other:?}"),
    }
}

/// 描画画面がツールバーの下にあり、その大きさが変わらないことを確かめ、ツールバーの高さを返す。
#[track_caller]
fn assert_below(dx: &Dx) -> i32 {
    let bar = window_rect(tool_bar(dx));
    let client = client_rect(handle(dx));
    assert_eq!((bar.left, bar.top), (client.left, client.top));
    assert_eq!(bar.right, client.right);
    let screen = Rect::new(client.left, bar.bottom, client.right, client.bottom);
    assert_eq!((screen.width(), screen.height()), (320, 240));
    assert_eq!(dx.window_client_rect(), Ok(screen));
    assert_eq!(dx.window_size(), Ok((320, 240)));
    bar.height() as i32
}

#[test]
fn ツールバーの分だけウィンドウを高くする() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let before = window_rect(handle(&dx));
    let edge = dx.window_edge_width();
    assert!(style(handle(&dx)) & WS_CLIPCHILDREN.0 == 0);
    setup(&dx);
    let height = assert_below(&dx);
    assert!((16..64).contains(&height), "{height}");
    let grown = Rect::new(
        before.left,
        before.top,
        before.right,
        before.bottom + height,
    );
    assert_eq!(window_rect(handle(&dx)), grown);
    assert_eq!(dx.window_edge_width(), edge);
    assert!(is_shown(tool_bar(&dx)));
    assert!(style(handle(&dx)) & WS_CLIPCHILDREN.0 != 0);

    // ボタンを加えても、ほかの設定を変えても、高さは変わらない。
    dx.add_tool_bar_button(NORMAL, ENABLE, 0, 1).unwrap();
    assert_eq!(assert_below(&dx), height);
    dx.set_window_position(before.left, before.top).unwrap();
    assert_eq!(window_rect(handle(&dx)), grown);
    dx.set_window_style_mode(WindowStyleMode::NoTitleBar)
        .unwrap();
    assert_eq!(assert_below(&dx), height);
    assert_eq!(button_count(&dx), 1);
    dx.set_window_style_mode(WindowStyleMode::Default).unwrap();
    dx.set_window_position(before.left, before.top).unwrap();

    dx.delete_tool_bar().unwrap();
    assert_eq!(find_tool_bar(&dx), None);
    assert_eq!(window_rect(handle(&dx)), before);
    assert_eq!(common::client_size(&dx), (320, 240));
    assert!(style(handle(&dx)) & WS_CLIPCHILDREN.0 == 0);
    dx.delete_tool_bar().unwrap();
}

#[test]
fn メニューと一緒に使える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let before = window_rect(handle(&dx)).height() as i32;
    dx.add_menu_item(MenuParent::Top, "a", None).unwrap();
    setup(&dx);
    let height = assert_below(&dx);
    // SAFETY: 値を調べるだけである。
    let menu = unsafe { GetSystemMetrics(SM_CYMENU) };
    let grown = window_rect(handle(&dx)).height() as i32;
    assert_eq!(grown, before + menu + height);
    // どちらの番号も1でも、区別する。
    dx.add_tool_bar_button(NORMAL, ENABLE, 0, 1).unwrap();
    click(&dx, 0);
    assert!(!dx.check_menu_item_select_all());
    assert_eq!(dx.tool_bar_button_state(1), Ok(true));
    send(handle(&dx), WM_COMMAND, 1, 0);
    assert_eq!(dx.tool_bar_button_state(1), Ok(false));
    assert!(dx.check_menu_item_select_all());
}

#[test]
fn 画像を替えるとツールバーを作り直す() {
    let _lock = common::lock();
    let dx = with_tool_bar();
    let (old, small) = (tool_bar(&dx), assert_below(&dx));
    dx.add_tool_bar_button(NORMAL, ENABLE, 2, 1).unwrap();
    let image = button_image(32, &[RED, GREEN]);
    dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 2)
        .unwrap();
    // SAFETY: ハンドルを調べるだけである。
    assert!(!unsafe { IsWindow(Some(old)) }.as_bool());
    assert_eq!(assert_below(&dx), small + 16);
    assert_eq!(button_count(&dx), 0);
    assert_eq!(dx.tool_bar_button_state(1), Err(NOT_FOUND));
    assert_invalid(dx.add_tool_bar_button(NORMAL, ENABLE, 2, 1), "image_index");
    dx.add_tool_bar_button(NORMAL, ENABLE, 1, 1).unwrap();

    // 高さが変わらない画像に替えても、作り直す。
    dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 1)
        .unwrap();
    assert_eq!(assert_below(&dx), small + 16);
    assert_eq!(button_count(&dx), 0);
    assert!(is_shown(tool_bar(&dx)));
}

#[test]
fn ボタンごとに自分の画像を表示する() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_z_order(WindowZOrder::Topmost)
        .init()
        .unwrap();
    for size in [16, 32] {
        let colors = [RED, GREEN, YELLOW];
        let image = button_image(size, &colors);
        dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 3)
            .unwrap();
        for index in 0..3 {
            dx.add_tool_bar_button(NORMAL, ENABLE, index, index as u16)
                .unwrap();
        }
        assert!(dx.process_message().unwrap());
        let bar = window_rect(tool_bar(&dx));
        for (index, color) in colors.into_iter().enumerate() {
            let (x, y) = button_center(&dx, index);
            let (left, top) = (bar.left + x, bar.top + y);
            let rect = Rect::new(left, top, left + 1, top + 1);
            let image = wait_screen(rect, |image| image.pixel(0, 0) == color);
            assert_eq!(image.pixel(0, 0), color, "{size} {index}");
        }
    }
}

#[test]
fn ボタンと隙間を加える() {
    let _lock = common::lock();
    let dx = with_tool_bar();
    let (enabled, checked) = (TBSTATE_ENABLED, TBSTATE_CHECKED);
    let (pressed, gray) = (TBSTATE_PRESSED, TBSTATE_INDETERMINATE);
    let group = BTNS_CHECK | BTNS_GROUP;
    let buttons = [
        (NORMAL, ENABLE, (0, enabled, 0)),
        (NORMAL, PRESSED, (1, enabled | pressed, 0)),
        (NORMAL, DISABLE, (2, gray, 0)),
        (NORMAL, PRESSED_DISABLE, (0, gray | pressed, 0)),
        (CHECK, ENABLE, (1, enabled, BTNS_CHECK)),
        (CHECK, PRESSED, (2, enabled | checked, BTNS_CHECK)),
        (CHECK, DISABLE, (0, gray, BTNS_CHECK)),
        (CHECK, PRESSED_DISABLE, (1, gray | checked, BTNS_CHECK)),
        (GROUP, PRESSED, (2, enabled | checked, group)),
    ];
    for (id, (button_type, state, (image, ..))) in (65527..=65535).zip(buttons) {
        dx.add_tool_bar_button(button_type, state, image as u32, id)
            .unwrap();
    }
    dx.add_tool_bar_sep().unwrap();
    assert_eq!(button_count(&dx), 10);
    for (index, (_, _, expected)) in buttons.into_iter().enumerate() {
        assert_eq!(button(&dx, index), expected, "{index}");
    }
    assert_eq!(button(&dx, 9).2, BTNS_SEP);

    // 押した状態で加えたボタンは、押されていることになる。
    let states: Vec<_> = (65527..=65535)
        .map(|id| dx.tool_bar_button_state(id).unwrap())
        .collect();
    assert_eq!(
        states,
        [false, true, false, true, false, true, false, true, true]
    );

    // 64個を超えても加えられる。
    for id in 0..100 {
        dx.add_tool_bar_button(NORMAL, ENABLE, 0, id).unwrap();
    }
    assert_eq!(button_count(&dx), 110);
}

#[test]
fn 誤ったボタンは加えない() {
    let _lock = common::lock();
    let dx = with_tool_bar();
    dx.add_tool_bar_button(NORMAL, ENABLE, 0, 5).unwrap();
    assert_invalid(dx.add_tool_bar_button(NORMAL, ENABLE, 3, 6), "image_index");
    assert_invalid(dx.add_tool_bar_button(CHECK, ENABLE, 0, 5), "id");
    assert_eq!(button_count(&dx), 1);
    assert_eq!(dx.tool_bar_button_state(6), Err(NOT_FOUND));
    assert_eq!(dx.set_tool_bar_button_state(6, PRESSED), Err(NOT_FOUND));
    // 隙間は、番号が0のボタンではない。
    dx.add_tool_bar_sep().unwrap();
    assert_eq!(dx.tool_bar_button_state(0), Err(NOT_FOUND));
}

#[test]
fn 普通のボタンは押された回数によらず1回だけ伝える() {
    let _lock = common::lock();
    let dx = with_tool_bar();
    dx.add_tool_bar_button(NORMAL, ENABLE, 0, 1).unwrap();
    dx.add_tool_bar_sep().unwrap();
    dx.add_tool_bar_button(NORMAL, ENABLE, 1, 2).unwrap();
    assert_eq!(dx.tool_bar_button_state(1), Ok(false));
    click(&dx, 2);
    click(&dx, 2);
    assert_eq!(dx.tool_bar_button_state(1), Ok(false));
    assert_eq!(dx.tool_bar_button_state(2), Ok(true));
    assert_eq!(dx.tool_bar_button_state(2), Ok(false));
    // 押している途中では、まだ伝えない。
    press(&dx, 0);
    assert_eq!(dx.tool_bar_button_state(1), Ok(false));
    click(&dx, 0);

    // 状態を設定すると、押された記録が消える。
    dx.set_tool_bar_button_state(1, ENABLE).unwrap();
    assert_eq!(dx.tool_bar_button_state(1), Ok(false));
    dx.set_tool_bar_button_state(1, DISABLE).unwrap();
    click(&dx, 0);
    assert_eq!(dx.tool_bar_button_state(1), Ok(false));
    for state in [PRESSED, PRESSED_DISABLE] {
        dx.set_tool_bar_button_state(1, state).unwrap();
        assert_eq!(dx.tool_bar_button_state(1), Ok(true));
        assert_eq!(dx.tool_bar_button_state(1), Ok(true));
    }
}

#[test]
fn 切り替わるボタンは今の状態を伝える() {
    let _lock = common::lock();
    let dx = with_tool_bar();
    for (index, (button_type, state)) in [
        (CHECK, ENABLE),
        (GROUP, PRESSED),
        (GROUP, ENABLE),
        (GROUP, ENABLE),
    ]
    .into_iter()
    .enumerate()
    {
        if index == 1 || index == 3 {
            dx.add_tool_bar_sep().unwrap();
        }
        dx.add_tool_bar_button(button_type, state, 0, index as u16)
            .unwrap();
    }
    let states = || [0, 1, 2, 3].map(|id| dx.tool_bar_button_state(id).unwrap());
    assert_eq!(states(), [false, true, false, false]);
    click(&dx, 0);
    // 調べても、状態は変わらない。
    assert_eq!(states(), [true, true, false, false]);
    assert_eq!(states(), [true, true, false, false]);
    click(&dx, 0);
    assert_eq!(states(), [false, true, false, false]);

    // 隙間で分けたグループは、互いに影響しない。
    click(&dx, 5);
    assert_eq!(states(), [false, true, false, true]);
    click(&dx, 3);
    assert_eq!(states(), [false, false, true, true]);

    // 押している途中も、押した状態とする。
    press(&dx, 0);
    assert_eq!(states(), [true, false, true, true]);
    click(&dx, 0);

    dx.set_tool_bar_button_state(0, PRESSED).unwrap();
    dx.set_tool_bar_button_state(3, ENABLE).unwrap();
    assert_eq!(states(), [true, false, true, false]);
    for (state, expected) in [(PRESSED_DISABLE, true), (DISABLE, false)] {
        dx.set_tool_bar_button_state(0, state).unwrap();
        click(&dx, 0);
        assert_eq!(states()[0], expected);
    }
}

#[test]
fn ボタンをすべて取り除く() {
    let _lock = common::lock();
    let dx = with_tool_bar();
    let height = assert_below(&dx);
    dx.add_tool_bar_button(NORMAL, ENABLE, 0, 1).unwrap();
    dx.add_tool_bar_sep().unwrap();
    dx.add_tool_bar_button(CHECK, PRESSED, 1, 2).unwrap();
    dx.delete_all_tool_bar_button().unwrap();
    assert_eq!(button_count(&dx), 0);
    assert_eq!(dx.tool_bar_button_state(2), Err(NOT_FOUND));
    assert_eq!(assert_below(&dx), height);
    dx.delete_all_tool_bar_button().unwrap();
    // 画像は残り、同じ番号をもう一度使える。
    dx.add_tool_bar_button(NORMAL, ENABLE, 2, 2).unwrap();
    assert_eq!(button(&dx, 0).0, 2);
}

/// 24ビットのBMPファイルの内容を作る。`pixels`は上の行から並べる。
fn bitmap_file(width: u32, pixels: &[Rgba]) -> Vec<u8> {
    let rows: Vec<_> = pixels.chunks(width as usize).collect();
    let mut data = Vec::new();
    for row in rows.iter().rev() {
        data.extend(row.iter().flat_map(|[r, g, b, _]| [*b, *g, *r]));
        data.resize(data.len().next_multiple_of(4), 0);
    }
    let mut file = b"BM".to_vec();
    let size = 54 + data.len() as u32;
    for value in [size, 0, 54, 40, width, rows.len() as u32] {
        file.extend(value.to_le_bytes());
    }
    file.extend([1, 0, 24, 0]);
    file.extend([0; 24]);
    file.extend(data);
    file
}

/// 0番の画像のボタンを表示し、その中心の色が`color`になることを確かめる。
#[track_caller]
fn assert_button_color(dx: &Dx, color: Rgba) {
    dx.add_tool_bar_button(NORMAL, ENABLE, 0, 1).unwrap();
    assert!(dx.process_message().unwrap());
    let bar = window_rect(tool_bar(dx));
    let (x, y) = button_center(dx, 0);
    let rect = Rect::new(bar.left + x, bar.top + y, bar.left + x + 1, bar.top + y + 1);
    let image = wait_screen(rect, |image| image.pixel(0, 0) == color);
    assert_eq!(image.pixel(0, 0), color);
}

#[test]
fn ファイルとリソースの画像を使える() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let pixels = [GREEN; 16 * 16];
    let path = dir.write("ボタン.bmp", bitmap_file(16, &pixels));
    let dx = common::builder()
        .window_z_order(WindowZOrder::Topmost)
        .init()
        .unwrap();
    dx.setup_tool_bar(ToolBarImage::File(&path), 1).unwrap();
    assert_button_color(&dx, GREEN);

    // RT_BITMAPは2。リソースには、ファイルの先頭の14バイトがない。
    let file = bitmap_file(16, &[YELLOW; 16 * 16]);
    let id = |id: usize| PCWSTR(std::ptr::without_provenance(id));
    let module = common::resource_module(&dir.0, id(2), id(9), &file[14..]);
    // SAFETY: 読み込んだモジュールは、`dx`を破棄した後で解放する。
    unsafe { dx.set_resource_module(Some(module)) };
    dx.setup_tool_bar(ToolBarImage::Resource(ResourceId::Id(9)), 1)
        .unwrap();
    assert_button_color(&dx, YELLOW);

    // 使わないビットや、アルファの値は、色に影響しない。
    let mut modules = Vec::new();
    for alpha in [0, 64, 255] {
        let data = [0, 0, 255, alpha].repeat(256);
        let image = BaseImage::from_raw(16, 16, ColorData::XRGB8, 64, data.clone()).unwrap();
        dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 1)
            .unwrap();
        assert_button_color(&dx, RED);

        // 画素のほかは、24ビットのファイルの見出しを使う。
        let mut resource = bitmap_file(16, &[])[14..].to_vec();
        resource[8] = 16;
        resource[14] = 32;
        resource.extend(data);
        let dir = TempDir::new();
        let module = common::resource_module(&dir.0, id(2), id(9), &resource);
        // SAFETY: 読み込んだモジュールは、`dx`を破棄した後で解放する。
        unsafe { dx.set_resource_module(Some(module)) };
        dx.setup_tool_bar(ToolBarImage::Resource(ResourceId::Id(9)), 1)
            .unwrap();
        assert_button_color(&dx, RED);
        modules.push((module, dir));
    }

    // パレットを使う画像。
    let mut image = BaseImage::from_raw(16, 16, ColorData::PAL8, 16, vec![1; 256]).unwrap();
    *image.palette_mut().unwrap() = Palette::new([ColorU8::new(255, 0, 0, 255); 256]);
    dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 1)
        .unwrap();
    assert_button_color(&dx, RED);

    let old = tool_bar(&dx);
    let missing = dir.0.join("ない.bmp");
    assert!(dx.setup_tool_bar(ToolBarImage::File(&missing), 1).is_err());
    assert!(matches!(
        dx.setup_tool_bar(ToolBarImage::Resource(ResourceId::Id(10)), 1),
        Err(Error::System(SystemError::Os(_)))
    ));
    assert_invalid(
        dx.setup_tool_bar(ToolBarImage::Resource(ResourceId::Name("\0")), 1),
        "name",
    );
    assert_eq!(tool_bar(&dx), old);
    assert_eq!(button_count(&dx), 1);
    drop(dx);
    // SAFETY: 使っている`Dx`は破棄した。
    unsafe { FreeLibrary(module) }.unwrap();
    for (module, _dir) in modules {
        // SAFETY: 読み込んだモジュールで、もう使わない。
        unsafe { FreeLibrary(module) }.unwrap();
    }
}

#[test]
fn ボタンの数と画像の大きさを検査する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let before = window_rect(handle(&dx));
    let image = button_image(16, &[RED]);
    let setup = |image, div_num| dx.setup_tool_bar(ToolBarImage::BaseImage(image), div_num);
    assert_invalid(setup(&image, 0), "div_num");
    assert_invalid(setup(&image, 17), "div_num");
    let wide = base_image(ColorData::XRGB8, 32768, &vec![RED; 32768]);
    assert_invalid(setup(&wide, 1), "image");
    let tall = base_image(ColorData::XRGB8, 1, &vec![RED; 32768]);
    assert_invalid(setup(&tall, 1), "image");
    // ファイルを読む前に検査する。
    let missing = ToolBarImage::File(Path::new("ない.bmp"));
    assert_invalid(dx.setup_tool_bar(missing, 0), "div_num");
    assert_eq!(find_tool_bar(&dx), None);
    assert_eq!(window_rect(handle(&dx)), before);

    setup(&image, 16).unwrap();
    setup(&wide, 2).unwrap();
    // 割り切れなければ、右端を使わない。
    setup(&image, 3).unwrap();
    dx.add_tool_bar_button(NORMAL, ENABLE, 2, 1).unwrap();
}

#[test]
fn 描画画面をツールバーの下に表示する() {
    let _lock = common::lock();
    let dx = common::builder()
        .graph_mode(100, 50)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    setup(&dx);
    let height = window_rect(tool_bar(&dx)).height();
    clear(&dx, BLUE);
    dx.draw_box(
        Rect::new(0, 0, 1, 1),
        dxrust::get_color(255, 0, 0),
        ShapeStyle::Fill,
    )
    .unwrap();
    for _ in 0..2 {
        dx.screen_flip().unwrap();
    }
    let image = presentation(&dx).unwrap().image;
    let width = client_rect(handle(&dx)).width();
    assert_eq!((image.width, image.height), (width, height + 50));
    assert_eq!(image.pixel(0, height), RED);
    assert_eq!(image.pixel(1, height), BLUE);
    assert_eq!(image.pixel(0, height + 1), BLUE);
    assert_eq!(image.pixel(99, height + 49), BLUE);

    dx.delete_tool_bar().unwrap();
    for _ in 0..2 {
        dx.screen_flip().unwrap();
    }
    let image = presentation(&dx).unwrap().image;
    assert_eq!((image.width, image.height), (width, 50));
    assert_eq!(image.pixel(0, 0), RED);
}

#[test]
fn 画面を表示してもツールバーは消えない() {
    let _lock = common::lock();
    for effect in [
        SwapEffect::Discard,
        SwapEffect::Sequential,
        SwapEffect::FlipSequential,
        SwapEffect::FlipDiscard,
    ] {
        let dx = common::builder()
            .use_direct3d11_swap_effect(effect)
            .window_z_order(WindowZOrder::Topmost)
            .init()
            .unwrap();
        setup(&dx);
        dx.add_tool_bar_button(NORMAL, ENABLE, 0, 1).unwrap();
        clear(&dx, BLUE);
        for _ in 0..4 {
            assert!(dx.process_message().unwrap());
            dx.screen_flip().unwrap();
        }
        let screen = client_rect(handle(&dx));
        let (x, y) = button_center(&dx, 0);
        let height = window_rect(tool_bar(&dx)).height();
        let (x, y) = (x as u32, y as u32);
        let colors = |image: &dxrust::testing::Image| {
            [
                image.pixel(x, y),
                image.pixel(x, height),
                image.pixel(319, height + 239),
            ]
        };
        let expected = [RED, BLUE, BLUE];
        let image = wait_screen(screen, |image| colors(image) == expected);
        assert_eq!(colors(&image), expected, "{effect:?}");
    }
}

#[test]
fn マウスの位置はツールバーを含まない() {
    let _lock = common::lock();
    let dx = with_tool_bar();
    let height = assert_below(&dx);
    let click = |x: i32, y: i32| {
        send(handle(&dx), WM_LBUTTONDOWN, 1, (y << 16 | x) as isize);
        dx.mouse_input_log(true).unwrap()
    };
    let log = |position| {
        Some(MouseInputLog {
            button: MouseButton::Left,
            position,
        })
    };
    assert_eq!(click(5, height), log((5, 0)));
    assert_eq!(click(319, height + 239), log((319, 239)));

    let client = dx.window_client_rect().unwrap();
    let mut settled = 0;
    for _ in 0..50 {
        dx.set_mouse_point(5, 7).unwrap();
        // 動かした直後に、Windowsが元の位置に戻すことがある。
        std::thread::sleep(std::time::Duration::from_millis(1));
        let mut point = Default::default();
        // SAFETY: `point`は書き込み可能である。
        unsafe { GetCursorPos(&mut point) }.unwrap();
        settled = if (point.x, point.y) == (client.left + 5, client.top + 7) {
            settled + 1
        } else {
            0
        };
        if settled == 2 {
            break;
        }
    }
    assert_eq!(settled, 2);
    assert_eq!(dx.mouse_point(), Ok((5, 7)));

    dx.delete_tool_bar().unwrap();
    assert_eq!(click(5, 7), log((5, 7)));
}

/// OSの操作のように、ウィンドウの矩形を変える。
fn place(dx: &Dx, rect: Rect) {
    // SAFETY: このスレッドのウィンドウである。
    unsafe {
        SetWindowPos(
            handle(dx),
            None,
            rect.left,
            rect.top,
            rect.width() as i32,
            rect.height() as i32,
            SWP_NOZORDER,
        )
    }
    .unwrap();
}

#[test]
fn 枠をつかんで変える大きさにツールバーを含める() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_change_enable_flag(true, true)
        .window_init_position(10, 10)
        .init()
        .unwrap();
    setup(&dx);
    let window = window_rect(handle(&dx));
    let mut rect = RECT {
        left: window.left,
        top: window.top,
        right: window.right + 80,
        bottom: window.bottom,
    };
    let lparam = LPARAM((&raw mut rect) as isize);
    // SAFETY: `rect`は、呼び出しの間有効で、読み書きできる。
    unsafe {
        SendMessageW(
            handle(&dx),
            WM_SIZING,
            Some(WPARAM(WMSZ_RIGHT as usize)),
            Some(lparam),
        )
    };
    // 320×240の比率を保つので、幅を80増やすと、高さは60増える。
    assert_eq!(
        (rect.right, rect.bottom),
        (window.right + 80, window.bottom + 60)
    );
}

#[test]
fn 画面を合わせない設定でもツールバーを除いた大きさを保つ() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_change_enable_flag(true, false)
        .init()
        .unwrap();
    setup(&dx);
    let window = window_rect(handle(&dx));
    let (right, bottom) = (window.right - 20, window.bottom - 50);
    place(&dx, Rect::new(window.left, window.top, right, bottom));
    assert_eq!(dx.window_size(), Ok((300, 190)));
    dx.set_window_style_mode(WindowStyleMode::NoMinimizeButton)
        .unwrap();
    assert_eq!(dx.window_size(), Ok((300, 190)));
}

#[test]
fn 縦長のウィンドウでもツールバーを除いた中央に表示する() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_change_enable_flag(true, true)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    setup(&dx);
    let height = window_rect(tool_bar(&dx)).height();
    let window = window_rect(handle(&dx));
    let bottom = window.bottom + 100;
    place(
        &dx,
        Rect::new(window.left, window.top, window.right, bottom),
    );
    assert_eq!(dx.window_size(), Ok((320, 340)));
    clear(&dx, BLUE);
    dx.set_background_color(255, 0, 0, 255);
    for _ in 0..2 {
        dx.screen_flip().unwrap();
    }
    // 340行のうち、上下の50行ずつが余白になる。
    let image = presentation(&dx).unwrap().image;
    let colors = [49, 50, 289, 290].map(|y| image.pixel(9, height + y));
    assert_eq!(colors, [RED, BLUE, BLUE, RED]);
    let y = height as i32 + 50;
    send(handle(&dx), WM_LBUTTONDOWN, 1, (y << 16 | 5) as isize);
    let log = dx.mouse_input_log(true).unwrap().unwrap();
    assert_eq!(log.position, (5, 0));
}

#[test]
fn 大きさを変えても描画画面の高さを保つ() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_style_mode(WindowStyleMode::MaximizeButton)
        .window_size_change_enable_flag(true, true)
        .init()
        .unwrap();
    setup(&dx);
    let height = assert_below(&dx);
    dx.set_window_size(480, 360).unwrap();
    assert_eq!(dx.window_size(), Ok((480, 360)));
    assert_eq!(common::client_size(&dx), (480, 360 + height));
    assert_eq!(dx.window_size_extend_rate(), Ok((1.5, 1.5)));
    // ツールバーの幅も、ウィンドウに合わせる。
    assert_eq!(window_rect(tool_bar(&dx)).width(), 480);

    send(handle(&dx), WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
    let client = client_rect(handle(&dx));
    let bar = window_rect(tool_bar(&dx));
    assert!(client.width() > 480);
    assert_eq!(bar.width(), client.width());
    assert_eq!(
        dx.window_size(),
        Ok((client.width(), client.height() - bar.height()))
    );
    send(handle(&dx), WM_SYSCOMMAND, SC_RESTORE as usize, 0);
    assert_eq!(dx.window_size(), Ok((480, 360)));
    assert_eq!(window_rect(tool_bar(&dx)).width(), 480);

    // 最小化している間に準備しても、元に戻すと表示される。
    dx.delete_tool_bar().unwrap();
    dx.set_window_minimize_flag(true).unwrap();
    setup(&dx);
    dx.set_window_minimize_flag(false).unwrap();
    assert_eq!(dx.window_size(), Ok((480, 360)));
    assert_eq!(common::client_size(&dx), (480, 360 + height));
    assert_eq!(window_rect(tool_bar(&dx)).width(), 480);
}

#[test]
fn フルスクリーンと透明なウィンドウでは隠す() {
    let _lock = common::lock();
    let dx = with_tool_bar();
    let height = assert_below(&dx);
    dx.add_tool_bar_button(CHECK, PRESSED, 0, 1).unwrap();
    dx.change_window_mode(false).unwrap();
    assert!(!is_shown(tool_bar(&dx)));
    let client = client_rect(handle(&dx));
    assert_eq!(dx.window_client_rect(), Ok(client));
    // 隠していても、ボタンは使える。
    dx.add_tool_bar_button(NORMAL, ENABLE, 0, 2).unwrap();
    assert_eq!(dx.tool_bar_button_state(1), Ok(true));
    dx.change_window_mode(true).unwrap();
    assert!(is_shown(tool_bar(&dx)));
    assert_eq!(assert_below(&dx), height);
    assert_eq!(button_count(&dx), 2);

    dx.set_use_update_layered_window_flag(true).unwrap();
    assert!(!is_shown(tool_bar(&dx)));
    assert_eq!(common::client_size(&dx), (320, 240));
    dx.set_use_update_layered_window_flag(false).unwrap();
    assert!(is_shown(tool_bar(&dx)));
    assert_eq!(assert_below(&dx), height);

    // フルスクリーンの間に準備しても、ウィンドウモードに戻すと表示される。
    dx.delete_tool_bar().unwrap();
    dx.change_window_mode(false).unwrap();
    setup(&dx);
    assert!(!is_shown(tool_bar(&dx)));
    assert_eq!(client_rect(handle(&dx)), client);
    dx.change_window_mode(true).unwrap();
    assert!(is_shown(tool_bar(&dx)));
    assert_eq!(assert_below(&dx), height);
    assert!(style(handle(&dx)) & WS_CLIPCHILDREN.0 != 0);
}

#[test]
fn 配置に失敗すると元のツールバーに戻る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let before = window_rect(handle(&dx));
    let old_style = style(handle(&dx));
    let image = button_image(32, &[RED]);
    let large = || dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 1);
    fail_placements(1);
    assert!(matches!(large(), Err(Error::Window(WindowError::Os(_)))));
    assert_eq!(find_tool_bar(&dx), None);
    assert_eq!(dx.add_tool_bar_sep(), Err(NOT_CREATED));
    assert_eq!(window_rect(handle(&dx)), before);
    assert_eq!(style(handle(&dx)), old_style);
    assert_eq!(dx.window_size(), Ok((320, 240)));

    setup(&dx);
    dx.add_tool_bar_button(CHECK, PRESSED, 0, 1).unwrap();
    let (bar, height) = (tool_bar(&dx), assert_below(&dx));
    for fail in [&large as &dyn Fn() -> _, &|| dx.delete_tool_bar()] {
        fail_placements(1);
        assert!(fail().is_err());
        assert_eq!(tool_bar(&dx), bar);
        assert!(is_shown(bar));
        assert_eq!(assert_below(&dx), height);
        assert_eq!(dx.tool_bar_button_state(1), Ok(true));
    }
}

#[test]
fn 大きさが変わる途中でツールバーをなくせる() {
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
            dx.delete_tool_bar().unwrap();
        }
        None
    });
    setup(&dx);
    assert_eq!(find_tool_bar(&dx), None);
    assert_eq!(window_rect(handle(&dx)), before);
    assert_eq!(dx.window_size(), Ok((320, 240)));
    assert_eq!(common::client_size(&dx), (320, 240));
}

/// 番号が1から3のボタンのあるツールバーで、最初の`target`のメッセージの途中に、1回だけ`operate`を呼ぶ。
fn with_hook(
    button_type: ToolBarButtonType,
    target: u32,
    operate: impl Fn(&Dx) + 'static,
) -> Rc<Dx> {
    let dx = Rc::new(with_tool_bar());
    for id in 1..=3 {
        dx.add_tool_bar_button(button_type, ENABLE, 0, id).unwrap();
    }
    let weak = Rc::downgrade(&dx);
    let called = Cell::new(false);
    dx.set_hook_win_proc(move |_, message, _, _| {
        if message == target
            && !called.replace(true)
            && let Some(dx) = weak.upgrade()
        {
            operate(&dx);
        }
        None
    });
    dx
}

#[test]
fn ボタンを押した通知の途中でツールバーを変えられる() {
    let _lock = common::lock();
    // ツールバーは、押したときに`WM_NOTIFY`、離したときに`WM_COMMAND`を送る。
    for target in [WM_NOTIFY, WM_COMMAND] {
        for button_type in [NORMAL, CHECK, GROUP] {
            let dx = with_hook(button_type, target, |dx| {
                dx.delete_all_tool_bar_button().unwrap();
                dx.add_tool_bar_button(NORMAL, ENABLE, 1, 9).unwrap();
            });
            click(&dx, 2);
            assert_eq!(button_count(&dx), 1);
            assert_eq!(dx.tool_bar_button_state(3), Err(NOT_FOUND));
            click(&dx, 0);
            assert_eq!(dx.tool_bar_button_state(9), Ok(true));
            assert_below(&dx);
            drop(dx);

            let dx = with_hook(button_type, target, |dx| dx.delete_tool_bar().unwrap());
            click(&dx, 2);
            assert_eq!(find_tool_bar(&dx), None);
            drop(dx);

            let dx = with_hook(button_type, target, setup);
            click(&dx, 2);
            assert_eq!(button_count(&dx), 0);
            assert_below(&dx);
        }
    }
}

#[test]
fn 押した通知の途中でボタンを加えても押した記録と状態が残る() {
    let _lock = common::lock();
    let add = |dx: &Dx| {
        dx.add_tool_bar_sep().unwrap();
        dx.add_tool_bar_button(CHECK, PRESSED, 1, 9).unwrap();
    };
    for button_type in [NORMAL, CHECK, GROUP] {
        let dx = with_hook(button_type, WM_COMMAND, add);
        let old = tool_bar(&dx);
        click(&dx, 2);
        // 元のツールバーは、押した処理が終わってから破棄する。
        // SAFETY: ハンドルを調べるだけである。
        assert!(!unsafe { IsWindow(Some(old)) }.as_bool());
        assert_eq!(button_count(&dx), 5);
        assert_eq!(button(&dx, 3).2, BTNS_SEP);
        let states = [1, 2, 3, 9].map(|id| dx.tool_bar_button_state(id).unwrap());
        assert_eq!(states, [false, false, true, true], "{button_type:?}");
        assert_below(&dx);
    }
}

#[test]
fn 押している途中でボタンを加えても押したままにしない() {
    let _lock = common::lock();
    for button_type in [CHECK, GROUP] {
        let dx = with_hook(button_type, WM_NOTIFY, |dx| dx.add_tool_bar_sep().unwrap());
        press(&dx, 2);
        assert!(dx.process_message().unwrap());
        assert_eq!(button_count(&dx), 4);
        assert_eq!(dx.tool_bar_button_state(3), Ok(false), "{button_type:?}");
    }
}

#[test]
fn 作り直す途中で加えたボタンも残る() {
    let _lock = common::lock();
    let depth = Cell::new(0);
    let dx = Rc::new(with_tool_bar());
    dx.add_tool_bar_button(NORMAL, ENABLE, 0, 1).unwrap();
    let weak = Rc::downgrade(&dx);
    dx.set_hook_win_proc(move |_, message, _, _| {
        let id = match (message, depth.get()) {
            (WM_COMMAND, 0) => 8,
            (WM_PARENTNOTIFY, 1) => 9,
            _ => return None,
        };
        depth.set(depth.get() + 1);
        let dx = weak.upgrade()?;
        dx.add_tool_bar_button(NORMAL, ENABLE, 0, id).unwrap();
        None
    });
    click(&dx, 0);
    assert_eq!(button_count(&dx), 3);
    let states = [1, 8, 9].map(|id| dx.tool_bar_button_state(id));
    assert_eq!(states, [Ok(true), Ok(false), Ok(false)]);
    assert_below(&dx);
}

#[test]
fn 途中で変わった設定は配置に失敗しても反映する() {
    let _lock = common::lock();
    // 途中で大きさを変えると、1回目の配置に失敗しても、新しい設定でやり直す。
    let dx = with_hook(NORMAL, WM_STYLECHANGED, |dx| {
        dx.set_window_size(640, 480).unwrap();
        fail_placements(1);
    });
    dx.delete_tool_bar().unwrap();
    assert_eq!(find_tool_bar(&dx), None);
    assert_eq!(dx.window_size(), Ok((640, 480)));
    assert_eq!(common::client_size(&dx), (640, 480));
    drop(dx);

    // 途中で準備したツールバーは、外側の失敗では消えない。
    let image = button_image(32, &[RED]);
    let dx = with_hook(NORMAL, WM_STYLECHANGED, |dx| {
        setup(dx);
        fail_placements(100);
    });
    let result = dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 1);
    fail_placements(0);
    assert!(result.is_err());
    // 準備したツールバーの画像は3つなので、2番の画像を使える。
    dx.add_tool_bar_button(NORMAL, ENABLE, 2, 1).unwrap();
}

#[test]
fn 準備の失敗とともに変わった大きさにツールバーの高さを残さない() {
    let _lock = common::lock();
    let dx = Rc::new(common::builder().init().unwrap());
    let weak = Rc::downgrade(&dx);
    let called = Cell::new(false);
    dx.set_hook_win_proc(move |_, message, _, _| {
        if message == WM_WINDOWPOSCHANGED && !called.replace(true) {
            weak.upgrade()?.set_window_size(640, 480).unwrap();
            fail_placements(100);
        }
        None
    });
    let image = button_image(32, &[RED]);
    let result = dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 1);
    fail_placements(0);
    assert!(result.is_err());
    dx.set_window_size(400, 300).unwrap();
    assert_eq!(common::client_size(&dx), (400, 300));
}

#[test]
fn ウィンドウモードに戻せなければツールバーを隠したままにする() {
    let _lock = common::lock();
    let dx = Rc::new(with_tool_bar());
    for index in 0..2 {
        let name = format!("{index}{}", "長い名前".repeat(20));
        dx.add_menu_item(MenuParent::Top, &name, None).unwrap();
    }
    dx.change_window_mode(false).unwrap();
    let tool_bar = find_tool_bar(&dx).unwrap();
    // SAFETY: 状態を調べるだけである。
    let is_shown = || unsafe { IsWindowVisible(tool_bar) }.as_bool();
    assert!(!is_shown());
    let full = window_rect(handle(&dx));
    let called = Cell::new(false);
    dx.set_hook_win_proc(move |hwnd, message, _, _| {
        // ウィンドウの大きさにした後、メニューの行数に合わせて高くするときに失敗させる。
        if message == WM_WINDOWPOSCHANGED && window_rect(hwnd) != full && !called.replace(true) {
            fail_placements(1);
        }
        None
    });
    assert!(dx.change_window_mode(true).is_err());
    assert!(!is_shown());
}

#[test]
fn 取り除く途中と加える途中にも変えられる() {
    let _lock = common::lock();
    let clear = |dx: &Dx| dx.delete_all_tool_bar_button().unwrap();
    // ツールバーを作るとき、破棄するとき、描き直すときに届くメッセージ。
    for target in [WM_PARENTNOTIFY, WM_NOTIFY, WM_ERASEBKGND] {
        let dx = with_hook(NORMAL, target, clear);
        clear(&dx);
        assert_eq!(button_count(&dx), 0);
        dx.add_tool_bar_button(NORMAL, ENABLE, 0, 1).unwrap();
        dx.add_tool_bar_sep().unwrap();
        assert_eq!(dx.tool_bar_button_state(1), Ok(false));
    }
}

#[test]
fn 破棄しているウィンドウではツールバーを準備できない() {
    let _lock = common::lock();
    let result = Rc::new(RefCell::new(None));
    let stored = result.clone();
    let dx = with_hook(NORMAL, WM_NCDESTROY, move |dx| {
        let image = button_image(16, &[RED]);
        stored.replace(Some(dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 1)));
    });
    // SAFETY: このスレッドのウィンドウである。
    unsafe { DestroyWindow(handle(&dx)) }.unwrap();
    assert!(matches!(result.take(), Some(Err(_))));
    let error = Error::Window(WindowError::Destroyed);
    assert_eq!(dx.add_tool_bar_sep(), Err(error));
}

#[test]
fn 終了すると画像とウィンドウを解放する() {
    let _lock = common::lock();
    let count = |kind| {
        // SAFETY: 数を調べるだけである。
        unsafe { GetGuiResources(GetCurrentProcess(), kind) }
    };
    let use_all = || {
        let dx = with_tool_bar();
        setup(&dx);
        dx.delete_tool_bar().unwrap();
        setup(&dx);
        assert_invalid(
            dx.setup_tool_bar(ToolBarImage::BaseImage(&button_image(16, &[RED])), 17),
            "div_num",
        );
        tool_bar(&dx)
    };
    use_all();
    let before = [GR_GDIOBJECTS, GR_USEROBJECTS].map(count);
    for _ in 0..10 {
        let bar = use_all();
        // SAFETY: ハンドルを調べるだけである。
        assert!(!unsafe { IsWindow(Some(bar)) }.as_bool());
    }
    let after = [GR_GDIOBJECTS, GR_USEROBJECTS].map(count);
    for (before, after) in before.into_iter().zip(after) {
        assert!(after < before + 10, "{before}から{after}に増えた");
    }
}

#[track_caller]
fn assert_every_function_fails(dx: &Dx, error: &Error) {
    let results = [
        dx.add_tool_bar_button(NORMAL, ENABLE, 0, 1),
        dx.add_tool_bar_sep(),
        dx.tool_bar_button_state(1).map(drop),
        dx.set_tool_bar_button_state(1, ENABLE),
        dx.delete_all_tool_bar_button(),
    ];
    for (index, result) in results.into_iter().enumerate() {
        assert_eq!(result.as_ref(), Err(error), "{index}");
    }
}

#[test]
fn ツールバーかウィンドウがなければエラーになる() {
    let _lock = common::lock();
    let image = button_image(16, &[RED]);
    let image = ToolBarImage::BaseImage(&image);
    let check = |dx: &Dx, error: WindowError| {
        let error = Error::from(error);
        assert_every_function_fails(dx, &error);
        assert_eq!(dx.setup_tool_bar(image, 1).as_ref(), Err(&error));
        assert_eq!(dx.delete_tool_bar().as_ref(), Err(&error));
    };
    let dx = common::builder().init().unwrap();
    assert_every_function_fails(&dx, &NOT_CREATED);
    setup(&dx);
    // SAFETY: このスレッドが作ったウィンドウである。
    unsafe { DestroyWindow(handle(&dx)) }.unwrap();
    check(&dx, WindowError::Destroyed);
    dx.end().unwrap();

    let dx = common::builder().not_win(true).init().unwrap();
    check(&dx, WindowError::Disabled);
    drop(dx);
    let window = ColorWindow::new(Rect::new(0, 0, 64, 48), RED);
    let dx = common::builder().user_window(window.0).init().unwrap();
    check(&dx, WindowError::UserWindow);
}
