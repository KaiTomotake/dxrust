//! ディスプレイの情報と、画面モード、表示方法の試験。

#![cfg(windows)]

mod common;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use common::{assert_pixels, client_size};
use dxrust::{
    BaseImage,
    ColorData,
    ColorU8,
    CoreError,
    DisplayMode,
    Dx,
    DxBuilder,
    Error,
    FullScreenResolutionMode,
    FullScreenScalingMode,
    GraphicsError,
    MenuParent,
    Rect,
    SwapEffect,
    SystemError,
    ToolBarImage,
    UseDisplay,
    WindowError,
    testing::{
        Image,
        compose,
        fail_display_mode_changes,
        fail_display_mode_restores,
        presentation,
        read_back_screen,
        set_message_hook,
    },
    windows::{
        Win32::{
            Foundation::{LPARAM, LUID, POINT, RECT, WPARAM},
            Graphics::{
                Dxgi::{
                    CreateDXGIFactory1,
                    DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
                    DXGI_QUERY_VIDEO_MEMORY_INFO,
                    IDXGIAdapter3,
                    IDXGIFactory1,
                    IDXGIFactory4,
                },
                Gdi::{
                    DEVMODEW,
                    DISPLAY_DEVICE_ATTACHED_TO_DESKTOP,
                    DISPLAY_DEVICE_PRIMARY_DEVICE,
                    DISPLAY_DEVICEW,
                    ENUM_CURRENT_SETTINGS,
                    ENUM_DISPLAY_SETTINGS_MODE,
                    EnumDisplayDevicesW,
                    EnumDisplaySettingsW,
                    GetDC,
                    GetDeviceCaps,
                    ReleaseDC,
                    VREFRESH,
                },
            },
            UI::{
                HiDpi::{
                    GetProcessDpiAwareness,
                    PROCESS_DPI_UNAWARE,
                    PROCESS_PER_MONITOR_DPI_AWARE,
                    PROCESS_SYSTEM_DPI_AWARE,
                    SetProcessDpiAwareness,
                },
                WindowsAndMessaging::{
                    GetCursorPos,
                    GetSystemMetrics,
                    GetWindowRect,
                    IsIconic,
                    PostQuitMessage,
                    SM_CMONITORS,
                    SM_CXSCREEN,
                    SM_CYSCREEN,
                    SW_MAXIMIZE,
                    SW_RESTORE,
                    SWP_NOSIZE,
                    SWP_NOZORDER,
                    SendMessageW,
                    SetCursorPos,
                    SetWindowPos,
                    ShowWindow,
                    WM_ACTIVATE,
                    WM_DISPLAYCHANGE,
                    WM_NCCALCSIZE,
                    WM_WINDOWPOSCHANGED,
                },
            },
        },
        core::PCWSTR,
    },
};

const RED: [u8; 4] = [240, 0, 0, 255];
const GREEN: [u8; 4] = [0, 240, 0, 255];
const BLUE: [u8; 4] = [0, 0, 240, 255];
const WHITE: [u8; 4] = [240, 240, 240, 255];
const BACKGROUND: [u8; 4] = [1, 2, 3, 4];

/// Win32から直接調べた、ディスプレイの情報。
struct Device {
    primary: bool,
    rect: Rect,
    current: DisplayMode,
    /// 対応する画面モード。重複と、16ビット未満のものを含む。
    modes: Vec<DisplayMode>,
}

fn to_mode(mode: &DEVMODEW) -> DisplayMode {
    DisplayMode {
        width: mode.dmPelsWidth,
        height: mode.dmPelsHeight,
        color_bit_depth: mode.dmBitsPerPel,
        refresh_rate: mode.dmDisplayFrequency,
    }
}

fn settings(name: &[u16; 32], index: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: `name`は終端付きで、`mode`は大きさを設定済みの書き込み可能な領域である。
    unsafe { EnumDisplaySettingsW(PCWSTR(name.as_ptr()), index, &mut mode) }
        .as_bool()
        .then_some(mode)
}

/// 実装が使う`EnumDisplayMonitors`によらず、ディスプレイデバイスの一覧から調べる。
fn devices() -> Vec<Device> {
    let mut devices = Vec::new();
    for index in 0.. {
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: `device`は大きさを設定済みで、書き込み可能である。
        if !unsafe { EnumDisplayDevicesW(None, index, &mut device, 0) }.as_bool() {
            break;
        }
        if !device
            .StateFlags
            .contains(DISPLAY_DEVICE_ATTACHED_TO_DESKTOP)
        {
            continue;
        }
        let name = &device.DeviceName;
        let current = settings(name, ENUM_CURRENT_SETTINGS).unwrap();
        // SAFETY: ディスプレイの設定では、共用体のこの項目が有効である。
        let position = unsafe { current.Anonymous1.Anonymous2.dmPosition };
        devices.push(Device {
            primary: device.StateFlags.contains(DISPLAY_DEVICE_PRIMARY_DEVICE),
            rect: Rect::new(
                position.x,
                position.y,
                position.x + current.dmPelsWidth as i32,
                position.y + current.dmPelsHeight as i32,
            ),
            current: to_mode(&current),
            modes: (0..)
                .map_while(|index| settings(name, ENUM_DISPLAY_SETTINGS_MODE(index)))
                .map(|mode| to_mode(&mode))
                .collect(),
        });
    }
    devices
}

fn primary() -> Device {
    devices().into_iter().find(|device| device.primary).unwrap()
}

fn metric(index: dxrust::windows::Win32::UI::WindowsAndMessaging::SYSTEM_METRICS_INDEX) -> i32 {
    // SAFETY: 値を取得するだけで、前提条件はない。
    unsafe { GetSystemMetrics(index) }
}

fn window_rect(dx: &Dx) -> Rect {
    let mut rect = RECT::default();
    // SAFETY: `rect`は書き込み可能である。
    unsafe { GetWindowRect(dx.main_window_handle().unwrap(), &mut rect) }.unwrap();
    Rect::new(rect.left, rect.top, rect.right, rect.bottom)
}

fn is_minimized(dx: &Dx) -> bool {
    // SAFETY: 状態を調べるだけである。
    unsafe { IsIconic(dx.main_window_handle().unwrap()) }.as_bool()
}

fn send(dx: &Dx, message: u32, wparam: usize) {
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe {
        SendMessageW(
            dx.main_window_handle().unwrap(),
            message,
            Some(WPARAM(wparam)),
            Some(LPARAM(0)),
        )
    };
}

#[track_caller]
fn assert_invalid_argument<T: std::fmt::Debug>(result: Result<T, Error>, expected: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, expected),
        result => panic!("{result:?}"),
    }
}

/// 画面を4つに分け、左上を赤、右上を緑、左下を青、右下を白で塗る。
fn paint_quarters(dx: &Dx) {
    let state = dx.screen_state();
    let (width, height) = (state.width as i32, state.height as i32);
    let (x, y) = (width / 2, height / 2);
    for (rect, [r, g, b, a]) in [
        (Rect::new(0, 0, x, y), RED),
        (Rect::new(x, 0, width, y), GREEN),
        (Rect::new(0, y, x, height), BLUE),
        (Rect::new(x, y, width, height), WHITE),
    ] {
        dx.set_background_color(r, g, b, a);
        dx.clear_draw_screen_rect(rect).unwrap();
    }
    let [r, g, b, a] = BACKGROUND;
    dx.set_background_color(r, g, b, a);
}

/// 左上から(x, y)の位置で分けた4色。
fn quarter(x: bool, y: bool) -> [u8; 4] {
    match (x, y) {
        (false, false) => RED,
        (true, false) => GREEN,
        (false, true) => BLUE,
        (true, true) => WHITE,
    }
}

/// 2枚のバッファの両方に表示し、表示した内容を返す。`SwapEffect::Sequential`で使う。
fn shown(dx: &Dx, flip: impl Fn()) -> Image {
    flip();
    flip();
    presentation(dx).unwrap().image
}

#[test]
fn ディスプレイの情報をwin32と照合する() {
    let _lock = common::lock();
    let devices = devices();
    assert_eq!(
        Dx::display_num(),
        Ok(metric(SM_CMONITORS).try_into().unwrap())
    );
    assert_eq!(Dx::display_num(), Ok(devices.len()));

    for index in 0..devices.len() {
        let info = Dx::display_info(index).unwrap();
        let device = devices
            .iter()
            .find(|device| device.rect == info.desktop_rect)
            .unwrap_or_else(|| panic!("{info:?}に当たるデバイスがない"));
        assert_eq!(info.is_primary, device.primary);
        assert_eq!(info.refresh_rate, device.current.refresh_rate);

        let mut expected: Vec<DisplayMode> = Vec::new();
        for mode in &device.modes {
            if mode.color_bit_depth >= 16 && !expected.contains(mode) {
                expected.push(*mode);
            }
        }
        assert!(!expected.is_empty());
        assert_eq!(Dx::display_modes(index).unwrap(), expected);

        let area = |width: u32, height: u32| u64::from(width) * u64::from(height);
        let (width, height) = Dx::display_max_resolution(index).unwrap();
        assert!(
            expected
                .iter()
                .any(|mode| (mode.width, mode.height) == (width, height))
        );
        for mode in &expected {
            assert!(area(mode.width, mode.height) <= area(width, height));
        }
    }

    // プライマリディスプレイは、左上が原点で、大きさは`GetSystemMetrics`と等しい。
    let primaries: Vec<_> = (0..devices.len())
        .map(|index| Dx::display_info(index).unwrap())
        .filter(|info| info.is_primary)
        .collect();
    assert_eq!(primaries.len(), 1);
    let expected = Rect::new(0, 0, metric(SM_CXSCREEN), metric(SM_CYSCREEN));
    assert_eq!(primaries[0].desktop_rect, expected);
}

#[test]
fn ディスプレイの位置をdxgiと照合する() {
    let _lock = common::lock();
    let displays: Vec<_> = (0..Dx::display_num().unwrap())
        .map(|index| Dx::display_info(index).unwrap().desktop_rect)
        .collect();
    let mut outputs = Vec::new();
    // SAFETY: 引数は数値だけか、なしである。番号が範囲外なら`Err`が返る。
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
        for adapter in (0..).map_while(|index| factory.EnumAdapters1(index).ok()) {
            for output in (0..).map_while(|index| adapter.EnumOutputs(index).ok()) {
                let desc = output.GetDesc().unwrap();
                if desc.AttachedToDesktop.as_bool() {
                    let rect = desc.DesktopCoordinates;
                    outputs.push(Rect::new(rect.left, rect.top, rect.right, rect.bottom));
                }
            }
        }
    }
    assert!(!outputs.is_empty());
    for output in outputs {
        assert!(displays.contains(&output), "{output:?} {displays:?}");
    }
}

#[test]
fn ないディスプレイを指定するとエラーになる() {
    let _lock = common::lock();
    let not_found = Error::System(SystemError::MonitorNotFound);
    for index in [Dx::display_num().unwrap(), usize::MAX] {
        assert_eq!(Dx::display_info(index), Err(not_found.clone()));
        assert_eq!(Dx::display_modes(index), Err(not_found.clone()));
        assert_eq!(Dx::display_max_resolution(index), Err(not_found.clone()));
        let builder = common::builder().use_display_index(UseDisplay::Index(index));
        assert_eq!(builder.init().unwrap_err(), not_found);
        let dx = common::builder().init().unwrap();
        let before = window_rect(&dx);
        assert_eq!(
            dx.set_use_display_index(UseDisplay::Index(index)),
            Err(not_found.clone())
        );
        assert_eq!(window_rect(&dx), before);
    }
}

#[test]
fn 画面の状態を返す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(300, 200).init().unwrap();
    let state = dx.screen_state();
    assert_eq!(
        (state.width, state.height, state.color_bit_depth),
        (300, 200, 32)
    );
    dx.set_graph_mode(640, 360).unwrap();
    let state = dx.screen_state();
    assert_eq!((state.width, state.height), (640, 360));
    assert_eq!(dx.color_bit_depth(), 32);
    // 画面の形式は`DXGI_FORMAT_R8G8B8A8_UNORM`で、メモリ上の並びは赤、緑、青、アルファである。
    assert_eq!(dx.disp_color_data(), ColorData::ABGR8);
}

#[test]
fn リフレッシュレートを返す() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    // SAFETY: 画面全体のデバイスコンテキストを得て、使った後に解放する。
    let expected = unsafe {
        let hdc = GetDC(None);
        let rate = GetDeviceCaps(Some(hdc), VREFRESH) as u32;
        ReleaseDC(None, hdc);
        rate
    };
    // 0と1は、ハードウェアの既定値を表す。
    assert_eq!(
        dx.refresh_rate(),
        Ok(Some(expected).filter(|rate| *rate > 1))
    );
    drop(dx);

    let dx = common::builder().not_win(true).init().unwrap();
    assert_eq!(dx.refresh_rate(), Err(Error::Window(WindowError::Disabled)));
}

#[test]
fn ビデオメモリの大きさを返す() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let luid = dx.direct3d11_adapter_luid().unwrap();
    let luid = LUID {
        LowPart: luid.low_part,
        HighPart: luid.high_part,
    };
    // SAFETY: 引数は数値だけか、なしである。
    let (adapter, desc) = unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1().unwrap();
        let adapter: IDXGIAdapter3 = factory.EnumAdapterByLuid(luid).unwrap();
        let desc = adapter.GetDesc().unwrap();
        (adapter, desc)
    };
    let usage = || {
        let mut memory = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: `memory`は書き込み可能である。
        unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut memory) }
            .unwrap();
        memory.CurrentUsage
    };
    // 使っている大きさは、OSの都合で変わることがある。前後で変わらなかったときの値を比べる。
    let memory = (0..100)
        .find_map(|_| {
            let before = usage();
            let memory = dx.video_memory_size().unwrap();
            (before == usage()).then(|| {
                assert_eq!(memory.used, before);
                memory
            })
        })
        .expect("使っている大きさが変わり続けた");
    assert_eq!(
        memory.total,
        dx.pc_info().unwrap().video.unwrap().total_memory
    );
    assert_eq!(memory.total, desc.DedicatedVideoMemory as u64);
    assert_eq!(memory.free(), memory.total.saturating_sub(memory.used));
    drop(dx);

    let dx = common::builder().not_draw(true).init().unwrap();
    assert_eq!(
        dx.video_memory_size(),
        Err(Error::Graphics(GraphicsError::Disabled))
    );
}

#[test]
fn 設定の既定値と取得() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert_eq!(
        dx.full_screen_resolution_mode(),
        FullScreenResolutionMode::BorderlessWindow
    );
    assert_eq!(
        dx.full_screen_scaling_mode(),
        FullScreenScalingMode::Bilinear
    );
    assert_eq!(dx.full_screen_refresh_rate(), None);
    dx.set_full_screen_scaling_mode(FullScreenScalingMode::Nearest);
    assert_eq!(
        dx.full_screen_scaling_mode(),
        FullScreenScalingMode::Nearest
    );

    // ウィンドウモードでは、設定するだけで画面モードは変えない。
    let desktop = primary().current;
    for mode in [
        FullScreenResolutionMode::Native,
        FullScreenResolutionMode::Maximum,
        FullScreenResolutionMode::Desktop,
    ] {
        assert_eq!(dx.set_full_screen_resolution_mode(mode), Ok(()));
        assert_eq!(dx.full_screen_resolution_mode(), mode);
        assert_eq!(dx.use_full_screen_resolution_mode(), mode);
        assert!(!dx.change_display_flag());
        assert_eq!(dx.full_screen_use_display_mode(), None);
        assert_eq!(primary().current, desktop);
    }
    assert_eq!(dx.set_full_screen_refresh_rate(Some(75)), Ok(()));
    assert_eq!(dx.full_screen_refresh_rate(), Some(75));
    assert_invalid_argument(dx.set_full_screen_refresh_rate(Some(0)), "refresh_rate");
    assert_eq!(dx.full_screen_refresh_rate(), Some(75));
    drop(dx);

    assert_invalid_argument(
        common::builder().full_screen_refresh_rate(Some(0)).init(),
        "refresh_rate",
    );
}

/// 元より解像度が低い、32ビットの画面モードを、解像度が異なるものから2つ返す。
fn smaller_modes(device: &Device) -> [DisplayMode; 2] {
    let size = |mode: &DisplayMode| (mode.width, mode.height);
    let desktop = device.current;
    let mut modes: Vec<DisplayMode> = device
        .modes
        .iter()
        .copied()
        .filter(|mode| {
            mode.color_bit_depth == 32
                && mode.width <= desktop.width
                && mode.height <= desktop.height
                && size(mode) != size(&desktop)
        })
        .collect();
    modes.dedup_by_key(|mode| size(mode));
    let modes = modes.first_chunk::<2>();
    *modes.unwrap_or_else(|| panic!("解像度の低い画面モードが足りない: {:?}", device.modes))
}

fn other_mode(device: &Device) -> DisplayMode {
    smaller_modes(device)[0]
}

/// ウィンドウが、画面モード`mode`のプライマリディスプレイの全体を覆っていることを確かめる。
#[track_caller]
fn assert_covers(dx: &Dx, mode: DisplayMode) {
    assert_eq!(primary().current, mode);
    let rect = Rect::new(0, 0, mode.width as i32, mode.height as i32);
    assert_eq!(window_rect(dx), rect);
    assert_eq!(dx.full_screen_use_display_mode(), Some(mode));
    assert!(dx.change_display_flag());
    assert_eq!(dx.refresh_rate(), Ok(rate(mode)));
    assert_eq!(dx.screen_flip(), Ok(()));
}

/// 設定に使うリフレッシュレートを返す。0と1は、ハードウェアの既定値を表すため、指定できない。
fn rate(mode: DisplayMode) -> Option<u32> {
    Some(mode.refresh_rate).filter(|rate| *rate > 1)
}

fn exclusive(mode: DisplayMode) -> DxBuilder {
    common::builder()
        .window_mode(false)
        .graph_mode(mode.width, mode.height)
        .full_screen_resolution_mode(FullScreenResolutionMode::Native)
        .full_screen_refresh_rate(rate(mode))
}

#[test]
fn 画面モードを変えて元に戻す() {
    let _lock = common::lock();
    let device = primary();
    let (desktop, mode) = (device.current, other_mode(&device));

    let dx = exclusive(mode).init().unwrap();
    assert_covers(&dx, mode);
    assert_eq!(
        dx.use_full_screen_resolution_mode(),
        FullScreenResolutionMode::Native
    );

    // ウィンドウモードにすると、元に戻る。
    dx.change_window_mode(true).unwrap();
    assert_eq!(primary().current, desktop);
    assert!(!dx.change_display_flag());
    assert_eq!(dx.full_screen_use_display_mode(), None);
    dx.change_window_mode(false).unwrap();
    assert_covers(&dx, mode);

    // 画面モードを変えない方法にしても、元に戻る。
    dx.set_full_screen_resolution_mode(FullScreenResolutionMode::BorderlessWindow)
        .unwrap();
    assert_eq!(primary().current, desktop);
    assert_eq!(window_rect(&dx), device.rect);
    assert!(!dx.change_display_flag());

    // デスクトップの解像度では、変えない。
    dx.set_full_screen_refresh_rate(None).unwrap();
    dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Desktop)
        .unwrap();
    assert_covers(&dx, desktop);

    dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Maximum)
        .unwrap();
    let used = dx.full_screen_use_display_mode().unwrap();
    let index = (0..Dx::display_num().unwrap())
        .find(|index| Dx::display_info(*index).unwrap().is_primary)
        .unwrap();
    assert_eq!(
        Dx::display_max_resolution(index),
        Ok((used.width, used.height))
    );
    assert_covers(&dx, used);

    // 終了すると元に戻る。
    dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Native)
        .unwrap();
    assert_eq!(dx.end(), Ok(()));
    assert_eq!(primary().current, desktop);
}

#[test]
fn 変えている間も元の画面モードを覚えている() {
    let _lock = common::lock();
    let device = primary();
    let mode = other_mode(&device);
    let dx = exclusive(mode).init().unwrap();
    assert_covers(&dx, mode);
    dx.set_full_screen_refresh_rate(None).unwrap();
    dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Desktop)
        .unwrap();
    assert_covers(&dx, device.current);
}

#[test]
fn 画面モードを変えられなければ元の設定に戻す() {
    let _lock = common::lock();
    let device = primary();
    let desktop = device.current;
    let [mode, other] = smaller_modes(&device);
    // DISP_CHANGE_BADPARAM
    let error = WindowError::ChangeDisplayMode { code: -5 };

    fail_display_mode_changes(1);
    assert_eq!(
        exclusive(mode).init().unwrap_err(),
        Error::Window(error.clone())
    );
    assert_eq!(primary().current, desktop);

    let dx = exclusive(mode).init().unwrap();
    assert_covers(&dx, mode);

    // 描画画面の大きさを変えるとき。
    fail_display_mode_changes(1);
    assert_eq!(
        dx.set_graph_mode(other.width, other.height),
        Err(Error::Window(error.clone()))
    );
    let state = dx.screen_state();
    assert_eq!((state.width, state.height), (mode.width, mode.height));
    assert_covers(&dx, mode);

    // ウィンドウモードから変えるとき。
    dx.change_window_mode(true).unwrap();
    fail_display_mode_changes(1);
    assert_eq!(
        dx.change_window_mode(false),
        Err(Error::Window(error.clone()))
    );
    assert!(dx.window_mode_flag());
    assert_eq!(primary().current, desktop);
    assert_eq!(dx.full_screen_use_display_mode(), None);
    dx.change_window_mode(false).unwrap();
    assert_covers(&dx, mode);

    // 使い方を変えるとき。
    dx.set_full_screen_resolution_mode(FullScreenResolutionMode::BorderlessWindow)
        .unwrap();
    fail_display_mode_changes(1);
    assert_eq!(
        dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Native),
        Err(Error::Window(error.clone()))
    );
    assert_eq!(
        dx.full_screen_resolution_mode(),
        FullScreenResolutionMode::BorderlessWindow
    );
    assert_eq!(primary().current, desktop);
    assert_eq!(window_rect(&dx), device.rect);
    dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Native)
        .unwrap();
    assert_covers(&dx, mode);

    // 元の設定にも戻せなければ、元の画面モードにし、次のメッセージの処理で合わせ直す。
    fail_display_mode_changes(2);
    assert_eq!(
        dx.set_graph_mode(other.width, other.height),
        Err(Error::Window(error))
    );
    assert_eq!(primary().current, desktop);
    assert_eq!(dx.process_message(), Ok(true));
    assert_covers(&dx, mode);
}

/// 次に画面モードを変えている途中で、1回だけ`action`を呼ぶ。呼んだかを返す。
fn during_display_change(dx: &Rc<Dx>, action: impl Fn(&Dx) + 'static) -> Rc<Cell<bool>> {
    let called = Rc::new(Cell::new(false));
    let (target, flag) = (Rc::downgrade(dx), Rc::clone(&called));
    set_message_hook(dx, move |message, _| {
        if message == WM_DISPLAYCHANGE && !flag.replace(true) {
            action(&target.upgrade().unwrap());
        }
    });
    called
}

/// 描画画面を`mode`の大きさにし、リフレッシュレートを指定せずに始める。
fn native(mode: DisplayMode) -> DxBuilder {
    common::builder()
        .graph_mode(mode.width, mode.height)
        .full_screen_resolution_mode(FullScreenResolutionMode::Native)
}

/// 描画画面を`mode`の大きさにし、フルスクリーンでも画面モードを変えずに始める。
fn borderless(mode: DisplayMode) -> DxBuilder {
    native(mode).full_screen_resolution_mode(FullScreenResolutionMode::BorderlessWindow)
}

#[test]
fn 画面モードを変えている途中で変わった設定に合わせる() {
    let _lock = common::lock();
    let device = primary();
    let [mode, other] = smaller_modes(&device);
    let dx = Rc::new(native(mode).init().unwrap());
    let called = during_display_change(&dx, move |dx| {
        assert_eq!(dx.set_graph_mode(other.width, other.height), Ok(()));
    });
    assert_eq!(dx.change_window_mode(false), Ok(()));
    assert!(called.get());
    let used = dx.full_screen_use_display_mode().unwrap();
    assert_eq!((used.width, used.height), (other.width, other.height));
    assert_covers(&dx, used);
}

#[test]
fn 画面モードを変えている途中で変わった設定に合わせられなければ元に戻す() {
    let _lock = common::lock();
    let device = primary();
    let desktop = device.current;
    let [mode, other] = smaller_modes(&device);
    // DISP_CHANGE_BADPARAM
    let error = Error::Window(WindowError::ChangeDisplayMode { code: -5 });
    let fail = move |dx: &Dx| {
        fail_display_mode_changes(1);
        assert_eq!(dx.set_graph_mode(other.width, other.height), Ok(()));
    };

    let dx = Rc::new(native(mode).init().unwrap());
    let called = during_display_change(&dx, fail);
    assert_eq!(dx.change_window_mode(false), Err(error.clone()));
    assert!(called.get());
    assert!(dx.window_mode_flag());
    assert_eq!(primary().current, desktop);
    assert_eq!(dx.full_screen_use_display_mode(), None);
    drop(dx);

    let dx = native(mode)
        .window_mode(false)
        .full_screen_resolution_mode(FullScreenResolutionMode::BorderlessWindow)
        .init()
        .unwrap();
    let dx = Rc::new(dx);
    let called = during_display_change(&dx, fail);
    assert_eq!(
        dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Native),
        Err(error)
    );
    assert!(called.get());
    assert_eq!(
        dx.full_screen_resolution_mode(),
        FullScreenResolutionMode::BorderlessWindow
    );
    assert_eq!(primary().current, desktop);
    assert_eq!(window_rect(&dx), device.rect);
    assert_eq!(dx.full_screen_use_display_mode(), None);
}

#[test]
fn 画面モードを変える途中でウィンドウに戻してメニューとツールバーを変えても位置を保つ() {
    type Operation = Box<dyn Fn(&Dx)>;

    let _lock = common::lock();
    let device = primary();
    let mode = other_mode(&device);
    let add = |dx: &Dx, count: usize| {
        for _ in 0..count {
            let name = "長い名前".repeat(20);
            dx.add_menu_item(MenuParent::Top, &name, None).unwrap();
        }
    };
    let operations: [Operation; 4] = [
        Box::new(move |dx| add(dx, 1)),
        Box::new(move |dx| add(dx, 3)),
        Box::new(|dx| dx.set_display_menu_flag(false).unwrap()),
        Box::new(|dx| {
            let image = common::graph::base_image(ColorData::XRGB8, 16, &[[255; 4]; 256]);
            dx.setup_tool_bar(ToolBarImage::BaseImage(&image), 1)
                .unwrap();
        }),
    ];
    for operation in operations {
        let operation = Rc::new(operation);
        for position in [None, Some((200, 210))] {
            let dx = Rc::new(borderless(mode).window_size(320, 240).init().unwrap());
            dx.add_menu_item(MenuParent::Top, "a", None).unwrap();
            dx.change_window_mode(false).unwrap();
            if let Some((x, y)) = position {
                dx.set_window_position(x, y).unwrap();
            }
            let operation = Rc::clone(&operation);
            // 元の画面モードに戻すときは、Windowsは`WM_DISPLAYCHANGE`を送らないので、変える途中で
            // ウィンドウに戻す。
            let called = during_display_change(&dx, move |dx| {
                dx.change_window_mode(true).unwrap();
                operation(dx);
            });
            dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Native)
                .unwrap();
            assert!(called.get());
            assert!(dx.window_mode_flag());
            assert_eq!(primary().current, device.current);
            assert_eq!(dx.window_size(), Ok((320, 240)));

            assert_placed(&dx, &device, position);
        }
    }
}

/// 位置を指定していなければ中央に、指定していればその位置にあることを確かめる。
fn assert_placed(dx: &Dx, device: &Device, position: Option<(i32, i32)>) {
    let rect = window_rect(dx);
    if let Some(position) = position {
        assert_eq!((rect.left, rect.top), position);
        return;
    }
    // 作業領域の中央なので、タスクバーの分だけずれる。
    let x = rect.left + rect.right - device.rect.left - device.rect.right;
    let y = rect.top + rect.bottom - device.rect.top - device.rect.bottom;
    assert!(x.abs() <= 100 && y.abs() <= 100, "{rect:?}");
}

#[test]
fn 画面モードを変える途中の操作が入れ子になっても位置を保つ() {
    let _lock = common::lock();
    let device = primary();
    let mode = other_mode(&device);
    let start = || {
        let dx = borderless(mode).window_size(320, 240).init().unwrap();
        dx.add_menu_item(MenuParent::Top, "a", None).unwrap();
        Rc::new(dx)
    };
    let add = |dx: &Dx| {
        let name = "長い名前".repeat(20);
        dx.add_menu_item(MenuParent::Top, &name, None).unwrap();
    };
    for position in [None, Some((200, 210))] {
        // 画面モードを変える途中でウィンドウに戻し、項目を加え、その途中でもう1つ加える。
        let dx = start();
        dx.change_window_mode(false).unwrap();
        if let Some((x, y)) = position {
            dx.set_window_position(x, y).unwrap();
        }
        let (weak, step) = (Rc::downgrade(&dx), Rc::new(Cell::new(0)));
        let count = Rc::clone(&step);
        dx.set_hook_win_proc(move |_, message, _, _| {
            let dx = weak.upgrade()?;
            if (message, count.get()) == (WM_DISPLAYCHANGE, 0) {
                count.set(1);
                dx.change_window_mode(true).unwrap();
                count.set(2);
                add(&dx);
            } else if (message, count.get()) == (WM_NCCALCSIZE, 2) {
                count.set(3);
                add(&dx);
            }
            None
        });
        dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Native)
            .unwrap();
        assert_eq!(step.get(), 3);
        assert!(dx.window_mode_flag());
        assert_placed(&dx, &device, position);
        assert_eq!(dx.window_size(), Ok((320, 240)));
        drop(dx);

        // フルスクリーンにする配置の途中で画面モードを変え、その途中でウィンドウに戻して項目を加える。
        let dx = start();
        dx.set_window_position(50, 60).unwrap();
        let (weak, step) = (Rc::downgrade(&dx), Rc::new(Cell::new(0)));
        let count = Rc::clone(&step);
        dx.set_hook_win_proc(move |_, message, _, _| {
            let dx = weak.upgrade()?;
            // フルスクリーンにするときの配置で、画面モードを変える。
            if message == WM_NCCALCSIZE && count.get() == 0 && !dx.window_mode_flag() {
                count.set(1);
                if let Some((x, y)) = position {
                    dx.set_window_position(x, y).unwrap();
                }
                dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Native)
                    .unwrap();
            } else if message == WM_DISPLAYCHANGE && count.get() == 1 {
                count.set(2);
                dx.change_window_mode(true).unwrap();
                add(&dx);
            }
            None
        });
        dx.change_window_mode(false).unwrap();
        assert_eq!(step.get(), 2);
        assert!(dx.window_mode_flag());
        assert_placed(&dx, &device, position);
        assert_eq!(dx.window_size(), Ok((320, 240)));
    }
}

#[test]
fn 画面モードを変えている途中で変わった位置は失敗しても残す() {
    let _lock = common::lock();
    let device = primary();
    let [mode, other] = smaller_modes(&device);
    let dx = Rc::new(native(mode).init().unwrap());
    dx.set_window_position(12, 34).unwrap();
    let called = during_display_change(&dx, move |dx| {
        fail_display_mode_changes(1);
        dx.set_window_position(56, 78).unwrap();
        dx.set_graph_mode(other.width, other.height).unwrap();
    });
    // DISP_CHANGE_BADPARAM
    assert_eq!(
        dx.change_window_mode(false),
        Err(Error::Window(WindowError::ChangeDisplayMode { code: -5 }))
    );
    assert!(called.get());
    let rect = window_rect(&dx);
    assert_eq!((rect.left, rect.top), (56, 78));
}

#[test]
fn 画面モードを変えている途中で変わった大きさは失敗しても残す() {
    let _lock = common::lock();
    let device = primary();
    let [mode, other] = smaller_modes(&device);
    let dx = Rc::new(exclusive(device.current).init().unwrap());
    let called = during_display_change(&dx, move |dx| {
        fail_display_mode_changes(1);
        dx.set_graph_mode(other.width, other.height).unwrap();
    });
    // DISP_CHANGE_BADPARAM
    assert_eq!(
        dx.set_graph_mode(mode.width, mode.height),
        Err(Error::Window(WindowError::ChangeDisplayMode { code: -5 }))
    );
    assert!(called.get());
    let state = dx.screen_state();
    assert_eq!((state.width, state.height), (other.width, other.height));
    let screen = read_back_screen(&dx).unwrap();
    assert_eq!((screen.width, screen.height), (other.width, other.height));
}

#[test]
fn 画面モードを変えている途中で変わった使い方は失敗しても残す() {
    let _lock = common::lock();
    let device = primary();
    let [mode, other] = smaller_modes(&device);
    let dx = native(mode)
        .window_mode(false)
        .full_screen_resolution_mode(FullScreenResolutionMode::BorderlessWindow)
        .init()
        .unwrap();
    let dx = Rc::new(dx);
    let called = during_display_change(&dx, move |dx| {
        fail_display_mode_changes(1);
        dx.set_full_screen_refresh_rate(Some(1000)).unwrap();
        dx.set_graph_mode(other.width, other.height).unwrap();
    });
    // DISP_CHANGE_BADPARAM
    assert_eq!(
        dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Native),
        Err(Error::Window(WindowError::ChangeDisplayMode { code: -5 }))
    );
    assert!(called.get());
    assert_eq!(
        dx.full_screen_resolution_mode(),
        FullScreenResolutionMode::Native
    );
    assert_eq!(dx.full_screen_refresh_rate(), Some(1000));
}

#[test]
fn 元の画面モードに戻せなくても最小化して失敗を伝える() {
    let _lock = common::lock();
    let device = primary();
    let mode = other_mode(&device);
    let dx = exclusive(mode).init().unwrap();
    assert_covers(&dx, mode);
    // WA_INACTIVE
    send(&dx, WM_ACTIVATE, 0);
    fail_display_mode_restores(1);
    // DISP_CHANGE_FAILED
    assert_eq!(
        dx.process_message(),
        Err(Error::Window(WindowError::ChangeDisplayMode { code: -1 }))
    );
    assert!(is_minimized(&dx));
    // 破棄するときに、もう一度戻している。
    assert_eq!(primary().current, device.current);
    assert_eq!(dx.process_message(), Ok(true));
}

#[test]
fn 画面の大きさに合わせて画面モードを選び直す() {
    let _lock = common::lock();
    let device = primary();
    let (desktop, mode) = (device.current, other_mode(&device));
    let dx = exclusive(desktop).init().unwrap();
    assert_covers(&dx, desktop);

    dx.set_graph_mode(mode.width, mode.height).unwrap();
    dx.set_full_screen_refresh_rate(rate(mode)).unwrap();
    assert_covers(&dx, mode);
    dx.set_graph_mode(desktop.width, desktop.height).unwrap();
    dx.set_full_screen_refresh_rate(rate(desktop)).unwrap();
    assert_covers(&dx, desktop);
    drop(dx);

    // どの画面モードの整数分の1でもない大きさでは、デスクトップの解像度を使う。
    let dx = common::builder()
        .window_mode(false)
        .graph_mode(307, 211)
        .full_screen_resolution_mode(FullScreenResolutionMode::Native)
        .init()
        .unwrap();
    assert_covers(&dx, desktop);
    assert_eq!(
        dx.use_full_screen_resolution_mode(),
        FullScreenResolutionMode::Desktop
    );
    assert_eq!(
        dx.full_screen_resolution_mode(),
        FullScreenResolutionMode::Native
    );
}

#[test]
fn 非アクティブの間は元の画面モードに戻す() {
    let _lock = common::lock();
    let device = primary();
    let (desktop, mode) = (device.current, other_mode(&device));
    let dx = exclusive(mode).init().unwrap();
    assert_covers(&dx, mode);

    // WA_INACTIVE
    send(&dx, WM_ACTIVATE, 0);
    assert_eq!(dx.process_message(), Ok(true));
    assert_eq!(primary().current, desktop);
    assert!(is_minimized(&dx));
    // 選んだ画面モードは覚えている。
    assert_eq!(dx.full_screen_use_display_mode(), Some(mode));
    assert!(dx.change_display_flag());

    // WA_ACTIVE。ほかのウィンドウが前面に出て、すぐに非アクティブになることがあるため、繰り返す。
    for _ in 0..50 {
        // SAFETY: このスレッドが作ったウィンドウである。
        let _ = unsafe { ShowWindow(dx.main_window_handle().unwrap(), SW_RESTORE) };
        send(&dx, WM_ACTIVATE, 1);
        assert_eq!(dx.process_message(), Ok(true));
        if !is_minimized(&dx) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_covers(&dx, mode);

    // 閉じた後も元に戻す。
    send(
        &dx,
        dxrust::windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
        0,
    );
    assert_eq!(dx.process_message(), Ok(false));
    assert_eq!(primary().current, desktop);
}

#[test]
fn 終了が決まると元の画面モードに戻す() {
    let _lock = common::lock();
    let device = primary();
    let dx = exclusive(other_mode(&device)).init().unwrap();
    assert_ne!(primary().current, device.current);
    // SAFETY: このスレッドのキューに終了を記録するだけで、前提条件はない。
    unsafe { PostQuitMessage(0) };
    assert_eq!(dx.process_message(), Ok(false));
    assert_eq!(primary().current, device.current);
}

#[test]
fn 隠れている間と最小化して始めるときは画面モードを変えない() {
    let _lock = common::lock();
    let device = primary();
    let (desktop, mode) = (device.current, other_mode(&device));

    let dx = exclusive(mode).window_visible_flag(false).init().unwrap();
    assert_eq!(primary().current, desktop);
    assert_eq!(dx.full_screen_use_display_mode(), Some(mode));
    assert_eq!(dx.process_message(), Ok(true));
    assert_eq!(primary().current, desktop);
    drop(dx);

    let dx = exclusive(mode).window_minimize_flag(true).init().unwrap();
    assert_eq!(primary().current, desktop);
    assert_eq!(dx.full_screen_use_display_mode(), Some(mode));
    assert_eq!(dx.process_message(), Ok(true));
    assert_eq!(primary().current, desktop);
    assert_eq!(dx.full_screen_use_display_mode(), Some(mode));
}

#[test]
fn 巻き戻しでも画面モードを元に戻す() {
    let _lock = common::lock();
    let device = primary();
    let mode = other_mode(&device);
    let result = std::panic::catch_unwind(|| {
        let _dx = exclusive(mode).init().unwrap();
        assert_eq!(primary().current, mode);
        panic!("試験");
    });
    assert!(result.is_err());
    assert_eq!(primary().current, device.current);
}

#[test]
fn 初期化に失敗しても画面モードを元に戻す() {
    let _lock = common::lock();
    let device = primary();
    let mode = other_mode(&device);
    let result = exclusive(mode)
        .use_direct3d11_warp_driver(false)
        .use_direct3d11_adapter_index(u32::MAX)
        .init();
    assert_eq!(
        result.unwrap_err(),
        Error::Graphics(GraphicsError::AdapterNotFound)
    );
    assert_eq!(primary().current, device.current);
}

#[test]
fn 指定したディスプレイに表示する() {
    let _lock = common::lock();
    for index in 0..Dx::display_num().unwrap() {
        let area = Dx::display_info(index).unwrap().desktop_rect;
        let display = UseDisplay::Index(index);
        let dx = common::builder()
            .window_mode(false)
            .use_display_index(display)
            .init()
            .unwrap();
        assert_eq!(window_rect(&dx), area);
        dx.change_window_mode(true).unwrap();
        let centered = window_rect(&dx);
        assert!(area.contains_rect(centered), "{centered:?} {area:?}");

        // 動かしたウィンドウを、もう一度中央に置く。
        // SAFETY: このスレッドが作ったウィンドウである。
        unsafe {
            SetWindowPos(
                dx.main_window_handle().unwrap(),
                None,
                area.left + 3,
                area.top + 5,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER,
            )
        }
        .unwrap();
        assert_ne!(window_rect(&dx), centered);
        assert_eq!(dx.set_use_display_index(display), Ok(()));
        assert_eq!(window_rect(&dx), centered);

        // 関数で設定した位置も、中央に変わる。
        dx.set_window_position(area.left + 3, area.top + 5).unwrap();
        assert_ne!(window_rect(&dx), centered);
        assert_eq!(dx.set_use_display_index(display), Ok(()));
        assert_eq!(window_rect(&dx), centered);

        // フルスクリーンのまま、ほかのディスプレイから移す。
        dx.set_use_display_index(UseDisplay::Index(0)).unwrap();
        dx.change_window_mode(false).unwrap();
        assert_eq!(dx.set_use_display_index(display), Ok(()));
        assert_eq!(window_rect(&dx), area);
    }

    // 設定した位置を、ディスプレイの指定より優先する。
    let dx = common::builder()
        .window_init_position(13, 17)
        .use_display_index(UseDisplay::Index(0))
        .init()
        .unwrap();
    let rect = window_rect(&dx);
    assert_eq!((rect.left, rect.top), (13, 17));
    drop(dx);

    let mut cursor = POINT::default();
    // SAFETY: `cursor`は書き込み可能である。
    unsafe { GetCursorPos(&mut cursor) }.unwrap();
    let dx = common::builder()
        .window_mode(false)
        .use_display_index(UseDisplay::Mouse)
        .init()
        .unwrap();
    assert!(window_rect(&dx).contains_point((cursor.x, cursor.y)));
    assert_eq!(dx.set_use_display_index(UseDisplay::Mouse), Ok(()));
    drop(dx);

    let dx = common::builder().not_win(true).init().unwrap();
    let disabled = Error::Window(WindowError::Disabled);
    assert_eq!(
        dx.set_use_display_index(UseDisplay::Mouse),
        Err(disabled.clone())
    );
    assert_eq!(
        dx.set_full_screen_resolution_mode(FullScreenResolutionMode::Native),
        Err(disabled.clone())
    );
    assert_eq!(dx.set_full_screen_refresh_rate(None), Err(disabled));
}

#[test]
fn 最も近い画素の色で拡大する() {
    let _lock = common::lock();
    let dx = common::builder()
        .graph_mode(4, 2)
        .full_screen_scaling_mode(FullScreenScalingMode::Nearest)
        .init()
        .unwrap();
    paint_quarters(&dx);
    // 4×2を30×20に表示すると、7.5倍の30×15になり、余白は上に2、下に3。画素の境界は、横の2/4と縦の1/2だけが
    // 色の境界になる。
    let image = compose(&dx, 30, 20, false).unwrap();
    assert_pixels(&image, |x, y| {
        if (2..17).contains(&y) {
            // 中央の行は、元の画像の境界の真上にあり、どちらの画素を選ぶかは決まっていない。
            if y == 9 {
                image.pixel(x, y)
            } else {
                quarter(x >= 15, y > 9)
            }
        } else {
            BACKGROUND
        }
    });
    // 中央の行も、補間した色にはならない。
    for x in 0..30 {
        assert!([quarter(x >= 15, false), quarter(x >= 15, true)].contains(&image.pixel(x, 9)));
    }

    // 縮小するときも補間しない。2×1の画素の中心は、元の画像の(1, 1)と(3, 1)で、どちらも画素の境界にある。
    let image = compose(&dx, 2, 1, false).unwrap();
    for (x, right) in [(0, false), (1, true)] {
        assert!([quarter(right, false), quarter(right, true)].contains(&image.pixel(x, 0)));
    }

    // 補間する方法に変えると、境界が中間の色になる。
    dx.set_full_screen_scaling_mode(FullScreenScalingMode::Bilinear);
    let image = compose(&dx, 40, 20, false).unwrap();
    let [red, green, ..] = image.pixel(19, 0);
    assert!((1..240).contains(&red) && (1..240).contains(&green));
}

#[test]
fn 画面の一部だけを表示する() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_extend_rate(1.0, 1.0)
        .graph_mode(200, 100)
        .graph_display_area(Rect::new(80, 40, 180, 90))
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    assert_eq!(client_size(&dx), (200, 100));
    paint_quarters(&dx);

    // 範囲は100×50で、色の境界は、左から20/100と、上から10/50にある。大きさが同じなら、そのまま複製する。
    let view = |scale: u32| move |x: u32, y: u32| quarter(x >= 20 * scale, y >= 10 * scale);
    let same = compose(&dx, 100, 50, false).unwrap();
    assert_pixels(&same, view(1));

    // 画面の全体を表示するのと同じ場所に広げる。
    dx.set_full_screen_scaling_mode(FullScreenScalingMode::Nearest);
    let image = shown(&dx, || dx.screen_flip().unwrap());
    assert_eq!((image.width, image.height), (200, 100));
    assert_pixels(&image, view(2));
    let image = compose(&dx, 400, 300, false).unwrap();
    assert_pixels(&image, |x, y| {
        if (50..250).contains(&y) {
            view(4)(x, y - 50)
        } else {
            BACKGROUND
        }
    });
    // 表示しても、描画画面は変わらない。
    assert_eq!(read_back_screen(&dx).unwrap().pixel(0, 0), RED);
}

#[test]
fn 表示しない画素は境界に混ざらない() {
    let _lock = common::lock();
    // 緑の範囲だけを、補間して拡大する。
    let dx = common::builder()
        .graph_mode(200, 100)
        .graph_display_area(Rect::new(100, 0, 200, 50))
        .init()
        .unwrap();
    paint_quarters(&dx);
    let image = compose(&dx, 200, 100, true).unwrap();
    assert_pixels(&image, |_, _| GREEN);
    let image = compose(&dx, 730, 365, false).unwrap();
    assert_pixels(&image, |_, _| GREEN);
}

#[test]
fn 表示する範囲を画面に収める() {
    let _lock = common::lock();
    let dx = common::builder()
        .graph_mode(200, 100)
        .graph_display_area(Rect::new(-10, 50, 100, 1000))
        .init()
        .unwrap();
    paint_quarters(&dx);
    // 画面の中の(0, 50)から(100, 100)だけを広げる。
    let image = compose(&dx, 200, 100, true).unwrap();
    assert_pixels(&image, |_, _| BLUE);

    // 範囲と重ならない大きさには変えられない。
    assert_invalid_argument(dx.set_graph_mode(200, 50), "graph_display_area");
    let state = dx.screen_state();
    assert_eq!((state.width, state.height), (200, 100));
    assert_eq!(dx.set_graph_mode(200, 51), Ok(()));
    assert_eq!(dx.screen_flip(), Ok(()));
    drop(dx);

    for area in [
        Rect::new(10, 10, 10, 20),
        Rect::new(10, 20, 20, 10),
        Rect::new(200, 0, 300, 100),
        Rect::new(0, -20, 200, 0),
    ] {
        let builder = common::builder()
            .graph_mode(200, 100)
            .graph_display_area(area);
        assert_invalid_argument(builder.init(), "graph_display_area");
    }
}

#[test]
fn 表示する範囲に合わせてマウスの座標を変換する() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_extend_rate(1.0, 1.0)
        .graph_mode(200, 100)
        .graph_display_area(Rect::new(80, 40, 180, 90))
        .init()
        .unwrap();
    let mut origin = POINT::default();
    // SAFETY: `origin`は読み書き可能である。
    let converted = unsafe {
        dxrust::windows::Win32::Graphics::Gdi::ClientToScreen(
            dx.main_window_handle().unwrap(),
            &mut origin,
        )
    };
    assert!(converted.as_bool());
    // 範囲の(80, 40)がクライアント領域の左上に当たり、2倍に拡大する。
    for (screen, client) in [((80, 40), (0, 0)), ((100, 50), (40, 20)), ((0, 0), (0, 0))] {
        // Windowsが、動かした直後のカーソルを直前の位置に戻すことがあるため、落ち着くまで繰り返す。
        let expected = (origin.x + client.0, origin.y + client.1);
        let moved = (0..10).any(|_| {
            dx.set_mouse_point(screen.0, screen.1).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1));
            let mut position = POINT::default();
            // SAFETY: `position`は書き込み可能である。
            unsafe { GetCursorPos(&mut position) }.unwrap();
            (position.x, position.y) == expected
        });
        assert!(moved, "{screen:?}");
        assert_eq!(dx.mouse_point(), Ok((screen.0.max(80), screen.1.max(40))));
    }
}

#[test]
fn 画面を320x240にして2倍で表示する() {
    let _lock = common::lock();
    let dx = common::builder()
        .graph_mode(800, 600)
        .emulation_320x240(true)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    let state = dx.screen_state();
    assert_eq!((state.width, state.height), (320, 240));
    let (dpi_x, dpi_y) = dx.monitor_dpi(None).unwrap();
    assert_eq!(
        client_size(&dx),
        ((640 * dpi_x / 96) as i32, (480 * dpi_y / 96) as i32)
    );
    assert_eq!(
        dx.full_screen_scaling_mode(),
        FullScreenScalingMode::Nearest
    );

    // 比率は、640×480に対する値である。
    dx.set_window_size_extend_rate(1.0, 1.0).unwrap();
    assert_eq!(client_size(&dx), (640, 480));
    paint_quarters(&dx);
    let image = shown(&dx, || dx.screen_flip().unwrap());
    assert_eq!((image.width, image.height), (640, 480));
    assert_pixels(&image, |x, y| quarter(x >= 320, y >= 240));
    // クライアント領域の右下の端の画素は、描画画面の右下の端の画素に当たる。
    let mut corner = POINT { x: 639, y: 479 };
    // SAFETY: `corner`は読み書き可能である。
    let converted = unsafe {
        dxrust::windows::Win32::Graphics::Gdi::ClientToScreen(
            dx.main_window_handle().unwrap(),
            &mut corner,
        )
    };
    assert!(converted.as_bool());
    let moved = (0..10).any(|_| {
        // SAFETY: カーソルを動かすだけで、前提条件はない。
        unsafe { SetCursorPos(corner.x, corner.y) }.unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1));
        dx.mouse_point() == Ok((319, 239))
    });
    assert!(moved, "{:?}", dx.mouse_point());

    dx.set_window_size(320, 240).unwrap();
    assert_eq!(dx.window_size_extend_rate(), Ok((0.5, 0.5)));
    assert_eq!(client_size(&dx), (320, 240));

    // 最大化したときの比率も、640×480に対する値である。
    // SAFETY: このスレッドが作ったウィンドウである。
    let _ = unsafe { ShowWindow(dx.main_window_handle().unwrap(), SW_MAXIMIZE) };
    let (width, height) = client_size(&dx);
    let rate = (f64::from(width) / 640.0).min(f64::from(height) / 480.0);
    assert_eq!(dx.window_size_extend_rate(), Ok((rate, rate)));

    assert_eq!(dx.set_graph_mode(320, 240), Ok(()));
    assert_invalid_argument(dx.set_graph_mode(640, 480), "width, height");
    let state = dx.screen_state();
    assert_eq!((state.width, state.height), (320, 240));
}

#[test]
fn 利用者の画像を表示する() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_extend_rate(1.0, 1.0)
        .graph_mode(200, 100)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    paint_quarters(&dx);

    let mut image = BaseImage::new(200, 100, ColorData::XRGB8).unwrap();
    for color in [ColorU8::new(10, 20, 30, 0), ColorU8::new(40, 50, 60, 0)] {
        image.fill(color);
        image.fill_rect(Rect::new(0, 0, 3, 2), ColorU8::new(200, 100, 50, 0));
        let shown = shown(&dx, || dx.screen_flip_user_screen_image(&image).unwrap());
        assert_eq!((shown.width, shown.height), (200, 100));
        for y in 0..100 {
            for x in 0..200 {
                let expected = if x < 3 && y < 2 {
                    [200, 100, 50]
                } else {
                    [color.r, color.g, color.b]
                };
                assert_eq!(shown.pixel(x, y)[..3], expected, "({x}, {y})");
            }
        }
    }
    // 描画画面の内容は変わらず、`screen_flip`では描画画面を表示する。
    assert_pixels(&read_back_screen(&dx).unwrap(), |x, y| {
        quarter(x >= 100, y >= 50)
    });
    let flipped = shown(&dx, || dx.screen_flip().unwrap());
    assert_pixels(&flipped, |x, y| quarter(x >= 100, y >= 50));

    // 大きさを変えると、画像の大きさも合わせる必要がある。
    dx.set_graph_mode(100, 50).unwrap();
    for (width, height) in [(200, 100), (100, 49), (101, 50)] {
        let image = BaseImage::new(width, height, ColorData::XRGB8).unwrap();
        assert_invalid_argument(dx.screen_flip_user_screen_image(&image), "image");
    }
    let mut image = BaseImage::new(100, 50, ColorData::R5G6B5).unwrap();
    image.fill(ColorU8::new(255, 0, 255, 255));
    let shown = shown(&dx, || dx.screen_flip_user_screen_image(&image).unwrap());
    assert_eq!((shown.width, shown.height), (100, 50));
    assert!(shown.pixels.iter().all(|pixel| pixel[..3] == [255, 0, 255]));
    drop(dx);

    let dx = common::builder().not_draw(true).init().unwrap();
    assert_eq!(
        dx.screen_flip_user_screen_image(&image),
        Err(Error::Graphics(GraphicsError::Disabled))
    );
}

#[test]
fn 利用者の画像を大きさの変わった画面に表示する() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_extend_rate(1.0, 1.0)
        .graph_mode(100, 50)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    for (width, height) in [(100, 50), (200, 100)] {
        dx.set_graph_mode(width, height).unwrap();
        let mut image = BaseImage::new(width, height, ColorData::XRGB8).unwrap();
        image.fill(ColorU8::new(200, 100, 50, 0));
        let shown = shown(&dx, || dx.screen_flip_user_screen_image(&image).unwrap());
        assert_eq!((shown.width, shown.height), (width, height));
        assert!(
            shown
                .pixels
                .iter()
                .all(|pixel| pixel[..3] == [200, 100, 50])
        );
    }
}

#[test]
fn 利用者の画像にも表示方法を反映する() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_extend_rate(2.0, 2.0)
        .graph_mode(200, 100)
        .graph_display_area(Rect::new(80, 40, 180, 90))
        .full_screen_scaling_mode(FullScreenScalingMode::Nearest)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    let mut image = BaseImage::new(200, 100, ColorData::XRGB8).unwrap();
    for (x, y) in [(false, false), (true, false), (false, true), (true, true)] {
        let [r, g, b, _] = quarter(x, y);
        let (left, top) = (100 * i32::from(x), 50 * i32::from(y));
        let rect = Rect::new(left, top, left + 100, top + 50);
        image.fill_rect(rect, ColorU8::new(r, g, b, 0));
    }
    // 100×50の範囲を、4倍に拡大する。
    let shown = shown(&dx, || dx.screen_flip_user_screen_image(&image).unwrap());
    assert_eq!((shown.width, shown.height), (400, 200));
    for y in 0..200 {
        for x in 0..400 {
            let expected = quarter(x >= 80, y >= 40);
            assert_eq!(shown.pixel(x, y)[..3], expected[..3], "({x}, {y})");
        }
    }
}

#[test]
fn 画面の大きさを変えている途中でも表示できる() {
    let _lock = common::lock();
    let dx = common::builder()
        .window_size_extend_rate(1.0, 1.0)
        .graph_mode(200, 100)
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    let dx = Rc::new(dx);
    let [r, g, b, a] = RED;
    dx.set_background_color(r, g, b, a);
    dx.clear_draw_screen().unwrap();
    let [r, g, b, a] = BACKGROUND;
    dx.set_background_color(r, g, b, a);

    let images = Rc::new(RefCell::new(Vec::new()));
    let (target, output) = (Rc::downgrade(&dx), Rc::clone(&images));
    set_message_hook(&dx, move |message, _| {
        // 終了処理の途中では、`Dx`はもうない。
        if message == WM_WINDOWPOSCHANGED
            && let Some(dx) = target.upgrade()
        {
            output
                .borrow_mut()
                .push(shown(&dx, || dx.screen_flip().unwrap()));
        }
    });
    dx.set_graph_mode(400, 200).unwrap();
    // ウィンドウだけが新しい大きさのときも、元の画面の全体を広げて表示する。
    let images = images.take();
    assert!(!images.is_empty());
    for image in images {
        assert_eq!((image.width, image.height), (400, 200));
        assert_pixels(&image, |_, _| RED);
    }
}

/// 今のプロセスのDPI対応の設定を返す。
fn dpi_awareness() -> dxrust::windows::Win32::UI::HiDpi::PROCESS_DPI_AWARENESS {
    // SAFETY: 今のプロセスを調べるだけで、前提条件はない。
    unsafe { GetProcessDpiAwareness(None) }.unwrap()
}

// DPI対応の設定はプロセスごとに1回しか変えられないため、設定ごとに子プロセスで確かめる。
#[test]
fn プロセスをシステムのdpiに対応させる() {
    const CHILD: &str = "DXRUST_TEST_DPI";
    if let Some(case) = std::env::var_os(CHILD) {
        // 大きさを指定しないウィンドウは、`monitor_dpi`に合わせた大きさになる。
        let assert_scaled = |dx: &Dx| {
            let (x, y) = dx.monitor_dpi(None).unwrap();
            let expected = ((320 * x / 96) as i32, (240 * y / 96) as i32);
            assert_eq!(client_size(dx), expected);
        };
        // SAFETY: 設定を渡すだけで、前提条件はない。
        let set = |value| unsafe { SetProcessDpiAwareness(value) }.unwrap();
        match case.to_str().unwrap() {
            "init" => {
                assert_eq!(dpi_awareness(), PROCESS_DPI_UNAWARE);
                let dx = common::builder().init().unwrap();
                assert_eq!(dpi_awareness(), PROCESS_SYSTEM_DPI_AWARE);
                assert_scaled(&dx);
            }
            "default_state" => {
                let state = Dx::default_state().unwrap();
                assert_eq!(dpi_awareness(), PROCESS_SYSTEM_DPI_AWARE);
                // 対応しているので、解像度は拡大率の影響を受けない。
                assert_eq!(
                    (state.width, state.height),
                    (state.pixel_width, state.pixel_height)
                );
            }
            "display_num" => {
                Dx::display_num().unwrap();
                assert_eq!(dpi_awareness(), PROCESS_SYSTEM_DPI_AWARE);
            }
            "display_info" => {
                Dx::display_info(0).unwrap();
                assert_eq!(dpi_awareness(), PROCESS_SYSTEM_DPI_AWARE);
            }
            "display_modes" => {
                Dx::display_modes(0).unwrap();
                assert_eq!(dpi_awareness(), PROCESS_SYSTEM_DPI_AWARE);
            }
            "display_max_resolution" => {
                Dx::display_max_resolution(0).unwrap();
                assert_eq!(dpi_awareness(), PROCESS_SYSTEM_DPI_AWARE);
            }
            // アプリの設定は変えない。
            "unaware" => {
                set(PROCESS_DPI_UNAWARE);
                let dx = common::builder().init().unwrap();
                assert_eq!(dpi_awareness(), PROCESS_DPI_UNAWARE);
                assert_eq!(dx.monitor_dpi(None), Ok((96, 96)));
                assert_scaled(&dx);
            }
            "per_monitor" => {
                set(PROCESS_PER_MONITOR_DPI_AWARE);
                let dx = common::builder().init().unwrap();
                assert_eq!(dpi_awareness(), PROCESS_PER_MONITOR_DPI_AWARE);
                assert_scaled(&dx);
            }
            case => panic!("{case}"),
        }
        return;
    }
    let _lock = common::lock();
    for case in [
        "init",
        "default_state",
        "display_num",
        "display_info",
        "display_modes",
        "display_max_resolution",
        "unaware",
        "per_monitor",
    ] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "プロセスをシステムのdpiに対応させる",
                "--nocapture",
            ])
            .env(CHILD, case)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && text.contains("1 passed"),
            "{case}: {text}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
