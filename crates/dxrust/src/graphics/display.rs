//! ディスプレイの情報と、フルスクリーンの表示方法。
//!
//! 画面モードを実際に変える処理は、`window/full_screen.rs`にある。

use std::{cmp::Reverse, sync::Once};

use dxrust_core::{BaseImage, ColorData, Error as CoreError, ImageData, PackedFormat, Rect};
use windows::{
    Win32::{
        Foundation::{LPARAM, POINT, RECT},
        Graphics::{
            Direct3D11::ID3D11Device,
            Dxgi::{
                DXGI_ADAPTER_DESC,
                DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
                DXGI_QUERY_VIDEO_MEMORY_INFO,
                IDXGIAdapter3,
                IDXGIDevice,
            },
            Gdi::{
                DEVMODEW,
                ENUM_CURRENT_SETTINGS,
                ENUM_DISPLAY_SETTINGS_MODE,
                EnumDisplayMonitors,
                EnumDisplaySettingsW,
                GetMonitorInfoW,
                HDC,
                HMONITOR,
                MONITOR_DEFAULTTONEAREST,
                MONITORINFO,
                MONITORINFOEXW,
                MonitorFromPoint,
            },
        },
        UI::{
            HiDpi::{PROCESS_SYSTEM_DPI_AWARE, SetProcessDpiAwareness},
            WindowsAndMessaging::{GetCursorPos, MONITORINFOF_PRIMARY},
        },
    },
    core::{BOOL, Interface as _, PCWSTR},
};

use super::{Graphics, screen::Screen};
use crate::{
    Dx,
    DxBuilder,
    Error,
    GraphicsError,
    OsError,
    SystemError,
    app::Inner,
    error::OsResultExt as _,
    window::to_rect,
};

/// 列挙する画面モードの、1画素の最小のビット数。原典と同じ。
const MIN_COLOR_BIT_DEPTH: u32 = 16;

/// フルスクリーンで、ディスプレイをどう使うかです。DxLibの`DX_FSRESOLUTIONMODE_…`に当たります。
///
/// どの方法でも、描画画面は縦横比を保って、ディスプレイに収まる最大の大きさに拡大します。
///
/// [`BorderlessWindow`](Self::BorderlessWindow)以外では、ウィンドウがアクティブな間だけ画面モードを変えます。
/// 非アクティブになると、元の画面モードに戻し、ウィンドウを最小化します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FullScreenResolutionMode {
    /// 画面モードを変えず、ディスプレイ全体を覆うウィンドウで表示します。DxLibと同じ既定値です。
    /// `DX_FSRESOLUTIONMODE_BORDERLESS_WINDOW`に当たります。
    #[default]
    BorderlessWindow,
    /// デスクトップと同じ解像度を使います。`DX_FSRESOLUTIONMODE_DESKTOP`に当たります。
    ///
    /// 描画画面がデスクトップより大きいときは、[`Maximum`](Self::Maximum)に切り替わります。
    Desktop,
    /// 描画画面と同じ大きさか、その整数倍の解像度に変えます。`DX_FSRESOLUTIONMODE_NATIVE`に当たります。
    ///
    /// 当てはまる画面モードがないときは、[`Desktop`](Self::Desktop)に切り替わります。
    Native,
    /// ディスプレイの最大の解像度に変えます。`DX_FSRESOLUTIONMODE_MAXIMUM`に当たります。
    Maximum,
}

/// 描画画面を拡大するときの方法です。DxLibの`DX_FSSCALINGMODE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FullScreenScalingMode {
    /// 滑らかに補間します。DxLibと同じ既定値です。`DX_FSSCALINGMODE_BILINEAR`に当たります。
    #[default]
    Bilinear,
    /// 最も近い画素の色を使い、画素の境界をはっきりさせます。`DX_FSSCALINGMODE_NEAREST`に当たります。
    Nearest,
}

/// ディスプレイの画面モードです。DxLibの`DISPLAYMODEDATA`に当たります。
#[doc(alias = "DISPLAYMODEDATA")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DisplayMode {
    /// 横の解像度。
    pub width: u32,
    /// 縦の解像度。
    pub height: u32,
    /// 1画素のビット数。
    pub color_bit_depth: u32,
    /// リフレッシュレート(Hz)。0と1は、ハードウェアの既定値を表します。
    pub refresh_rate: u32,
}

impl DisplayMode {
    fn from_win32(mode: &DEVMODEW) -> Self {
        Self {
            width: mode.dmPelsWidth,
            height: mode.dmPelsHeight,
            color_bit_depth: mode.dmBitsPerPel,
            refresh_rate: mode.dmDisplayFrequency,
        }
    }

    fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// 解像度が`screen`の何倍かを返す。縦と横が同じ整数倍でなければ`None`を返す。
    fn multiple_of(&self, (width, height): (u32, u32)) -> Option<u32> {
        let multiple = self.width / width;
        (multiple > 0 && self.width == width * multiple && self.height == height * multiple)
            .then_some(multiple)
    }
}

/// ディスプレイの情報です。[`Dx::display_info`]で取得します。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DisplayInfo {
    /// デスクトップの中での位置と大きさ。座標はプライマリディスプレイの左上を原点とし、負の値にもなります。
    pub desktop_rect: Rect,
    /// プライマリディスプレイか。
    pub is_primary: bool,
    /// 今のリフレッシュレート(Hz)。0と1は、ハードウェアの既定値を表します。
    pub refresh_rate: u32,
}

/// ウィンドウを表示するディスプレイの指定です。[`Dx::set_use_display_index`]に渡します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UseDisplay {
    /// [`Dx::display_info`]などと同じ、0から始まる番号。
    Index(usize),
    /// マウスカーソルがあるディスプレイ。DxLibで負の番号を渡すことに当たります。
    Mouse,
}

/// 画面の大きさと色の情報です。[`Dx::screen_state`]で取得します。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ScreenState {
    /// 描画画面の幅。
    pub width: u32,
    /// 描画画面の高さ。
    pub height: u32,
    /// 描画画面の、1画素のビット数。
    pub color_bit_depth: u32,
}

/// ビデオメモリの大きさです。[`Dx::video_memory_size`]で取得します。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct VideoMemorySize {
    /// 専用のビデオメモリの大きさ(バイト)。32ビットのアプリでは、4GB以上の値を正しく表せません。
    pub total: u64,
    /// このアプリが使っている大きさ(バイト)。
    pub used: u64,
}

impl VideoMemorySize {
    /// `total`から`used`を引いた大きさを返します。`used`の方が大きければ0です。
    pub fn free(&self) -> u64 {
        self.total.saturating_sub(self.used)
    }
}

/// 描画に使っているアダプターの情報と、ビデオメモリの使用状況を返す。
pub(crate) fn query_video_memory(
    device: &ID3D11Device,
) -> Result<(DXGI_ADAPTER_DESC, DXGI_QUERY_VIDEO_MEMORY_INFO), OsError> {
    let device: IDXGIDevice = device.cast().os("IDXGIDeviceの取得")?;
    // SAFETY: 引数はなく、有効なデバイスから取得する。
    let adapter: IDXGIAdapter3 = unsafe { device.GetAdapter() }
        .os("IDXGIDevice::GetAdapter")?
        .cast()
        .os("IDXGIAdapter3の取得")?;
    // SAFETY: 引数はなく、有効なアダプターから取得する。
    let desc = unsafe { adapter.GetDesc() }.os("IDXGIAdapter::GetDesc")?;
    let mut memory = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: `memory`は書き込み可能である。番号0のノードは必ずある。
    unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut memory) }
        .os("IDXGIAdapter3::QueryVideoMemoryInfo")?;
    Ok((desc, memory))
}

/// プロセスを、システムのDPIに対応する設定にする。原典と同じく、初期化と、ディスプレイの情報の取得で最初に行う。
///
/// アプリがマニフェストやAPIで設定していれば、失敗して、アプリの設定がそのまま残る。
pub(crate) fn enable_dpi_awareness() {
    static ENABLE: Once = Once::new();
    ENABLE.call_once(|| {
        // SAFETY: 設定を渡すだけで、前提条件はない。
        // 失敗するのは設定済み(`E_ACCESSDENIED`)のときだけなので、結果は使わない。
        let _ = unsafe { SetProcessDpiAwareness(PROCESS_SYSTEM_DPI_AWARE) };
    });
}

/// ディスプレイデバイスの、終端付きの名前(`\\.\DISPLAY1`など)。
pub(crate) type DeviceName = [u16; 32];

/// 接続されているモニターを、OSが列挙する順に返す。
pub(crate) fn monitors() -> Result<Vec<HMONITOR>, OsError> {
    /// `data`は、`EnumDisplayMonitors`の呼び出しの間有効な`Vec<HMONITOR>`を指す。
    unsafe extern "system" fn push(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: 呼び出し側の約束により有効で、列挙の間はほかから参照されない。
        unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) }.push(monitor);
        true.into()
    }

    let mut monitors: Vec<HMONITOR> = Vec::new();
    // SAFETY: コールバックは呼び出しの間だけ使われ、渡したアドレスはその間有効である。
    let enumerated =
        unsafe { EnumDisplayMonitors(None, None, Some(push), LPARAM(&raw mut monitors as isize)) };
    if !enumerated.as_bool() {
        return Err(OsError::last("EnumDisplayMonitors"));
    }
    Ok(monitors)
}

/// `index`番目のモニターを返す。
pub(crate) fn monitor_at(index: usize) -> Result<HMONITOR, SystemError> {
    monitors()?
        .get(index)
        .copied()
        .ok_or(SystemError::MonitorNotFound)
}

pub(crate) fn monitor_info(monitor: HMONITOR) -> Result<MONITORINFOEXW, OsError> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info`は書き込み可能で、拡張した構造体の大きさを設定してある。
    if !unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) }.as_bool() {
        return Err(OsError::last("GetMonitorInfoW"));
    }
    Ok(info)
}

impl UseDisplay {
    pub(crate) fn monitor(self) -> Result<HMONITOR, SystemError> {
        match self {
            Self::Index(index) => monitor_at(index),
            Self::Mouse => {
                let mut position = POINT::default();
                // SAFETY: `position`は書き込み可能である。
                unsafe { GetCursorPos(&mut position) }.os("GetCursorPos")?;
                // SAFETY: 座標を調べるだけで、必ずいずれかのモニターが返る。
                Ok(unsafe { MonitorFromPoint(position, MONITOR_DEFAULTTONEAREST) })
            }
        }
    }
}

/// OSが返した値を、リフレッシュレートにする。0と1は、ハードウェアの既定値を表すため、`None`にする。
fn known_refresh_rate(value: u32) -> Option<u32> {
    (value > 1).then_some(value)
}

fn device_mode(device: &DeviceName, index: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DisplayMode> {
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: `device`は、OSが返した終端付きの名前である。`mode`は大きさを設定済みで、書き込み可能である。
    unsafe { EnumDisplaySettingsW(PCWSTR(device.as_ptr()), index, &mut mode) }
        .as_bool()
        .then(|| DisplayMode::from_win32(&mode))
}

/// ディスプレイの今の画面モードを返す。
pub(crate) fn current_mode(device: &DeviceName) -> Result<DisplayMode, OsError> {
    device_mode(device, ENUM_CURRENT_SETTINGS).ok_or_else(|| OsError::last("EnumDisplaySettingsW"))
}

/// ディスプレイが対応する画面モードを、OSが列挙する順に返す。
pub(crate) fn device_modes(device: &DeviceName) -> Vec<DisplayMode> {
    let modes = (0..).map_while(|index| device_mode(device, ENUM_DISPLAY_SETTINGS_MODE(index)));
    usable_modes(modes)
}

/// 使える画面モードだけを残す。走査方法などだけが異なるものは、1つにまとめる。
fn usable_modes(modes: impl IntoIterator<Item = DisplayMode>) -> Vec<DisplayMode> {
    let mut seen = std::collections::HashSet::new();
    modes
        .into_iter()
        .filter(|mode| mode.color_bit_depth >= MIN_COLOR_BIT_DEPTH && seen.insert(*mode))
        .collect()
}

/// 面積が最大の解像度を返す。同じ面積なら、先にあるものを選ぶ。
fn max_resolution(modes: &[DisplayMode]) -> Option<(u32, u32)> {
    // `max_by_key`は、同じ値なら最後のものを返す。
    modes
        .iter()
        .rev()
        .max_by_key(|mode| mode.area())
        .map(|mode| (mode.width, mode.height))
}

/// フルスクリーンで使う画面モードを選び、実際の方法とともに返す。
///
/// `screen`は描画画面の大きさ、`refresh_rate`は指定されたリフレッシュレート、`desktop`は元の画面モード。
///
/// 解像度が同じ画面モードの中では、32ビットのもの、リフレッシュレートが指定と同じもの(指定がなければ、元と
/// 同じもの)、リフレッシュレートが高いものの順に優先する。
pub(crate) fn select_display_mode(
    resolution_mode: FullScreenResolutionMode,
    screen: (u32, u32),
    refresh_rate: Option<u32>,
    desktop: DisplayMode,
    modes: &[DisplayMode],
) -> (FullScreenResolutionMode, DisplayMode) {
    let is_full_color = |mode: &DisplayMode| mode.color_bit_depth == screen_bit_depth();
    // 解像度を選んだ後の優先順位。
    let rank = |mode: &DisplayMode| {
        (
            is_full_color(mode),
            mode.refresh_rate == refresh_rate.unwrap_or(desktop.refresh_rate),
            mode.refresh_rate,
        )
    };
    let best_of = |width: u32, height: u32| {
        modes
            .iter()
            .filter(|mode| (mode.width, mode.height) == (width, height))
            .max_by_key(|mode| rank(mode))
            .copied()
    };

    if resolution_mode == FullScreenResolutionMode::BorderlessWindow {
        return (resolution_mode, desktop);
    }
    if resolution_mode == FullScreenResolutionMode::Native {
        let is_exact = |mode: &DisplayMode| {
            is_full_color(mode) && refresh_rate.is_none_or(|rate| rate == mode.refresh_rate)
        };
        let best = modes
            .iter()
            .filter_map(|mode| Some((mode.multiple_of(screen)?, mode)))
            .max_by_key(|(multiple, mode)| {
                // 原典と同じく、色とリフレッシュレートが合うことを、倍率が小さいことより優先する。
                (
                    is_exact(mode),
                    is_full_color(mode),
                    Reverse(*multiple),
                    rank(mode),
                )
            });
        if let Some((multiple, mode)) = best {
            let used = if multiple == 1 && is_exact(mode) {
                FullScreenResolutionMode::Native
            } else {
                FullScreenResolutionMode::Maximum
            };
            return (used, *mode);
        }
    }
    let fits_desktop = screen.0 <= desktop.width && screen.1 <= desktop.height;
    if resolution_mode != FullScreenResolutionMode::Maximum && fits_desktop {
        // リフレッシュレートの指定がなければ、元の画面モードをそのまま使う。
        let mode = refresh_rate.and_then(|rate| {
            best_of(desktop.width, desktop.height).filter(|mode| mode.refresh_rate == rate)
        });
        return (FullScreenResolutionMode::Desktop, mode.unwrap_or(desktop));
    }
    let mode = max_resolution(modes).and_then(|(width, height)| best_of(width, height));
    (FullScreenResolutionMode::Maximum, mode.unwrap_or(desktop))
}

/// 描画画面の画素の形式。`SCREEN_FORMAT`に対応する。
const SCREEN_COLOR_DATA: ColorData = ColorData::ABGR8;

const fn screen_bit_depth() -> u32 {
    SCREEN_COLOR_DATA.pixel_byte() as u32 * 8
}

/// `image`の画素を、余白のない赤、緑、青、アルファの順の並びにする。アルファは255にする。
pub(super) fn to_screen_pixels<D: ImageData>(
    image: &BaseImage<D>,
) -> Result<Vec<[u8; 4]>, CoreError> {
    let width = image.width() as usize;
    let rows = image
        .data()
        .chunks(image.pitch())
        .take(image.height() as usize);
    match image.color_data() {
        ColorData::Packed(format) if format.pixel_byte() == 2 => {
            // 毎フレーム呼ばれるため、画素ごとに計算せずに、成分ごとの表を引く。
            let [r, g, b] = [format.red_mask(), format.green_mask(), format.blue_mask()]
                .map(|mask| (mask, scale_table(mask)));
            let scale = |(mask, table): &(u32, Vec<u8>), code: u32| {
                table[(code & mask).unbounded_shr(mask.trailing_zeros()) as usize]
            };
            Ok(rows
                .flat_map(|row| row.as_chunks::<2>().0.iter().take(width))
                .map(|code| {
                    let code = u32::from(u16::from_le_bytes(*code));
                    [scale(&r, code), scale(&g, code), scale(&b, code), 255]
                })
                .collect())
        }
        ColorData::Packed(format) => {
            if let Some([r, g, b]) = byte_positions(format) {
                return Ok(rows
                    .flat_map(|row| row.chunks_exact(format.pixel_byte()).take(width))
                    .map(|pixel| [pixel[r], pixel[g], pixel[b], 255])
                    .collect());
            }
            convert_pixels(image)
        }
        ColorData::Palette8 { .. } | ColorData::Channels(_) => convert_pixels(image),
    }
}

/// `mask`の成分の値を、GPUの`UNORM`と同じく、比率を保って四捨五入した8ビットの値にする表を返す。
///
/// 原典は、16ビットの形式をそのままGPUに渡して、この変換を行わせる。ない成分は、最大値とみなす。
fn scale_table(mask: u32) -> Vec<u8> {
    if mask == 0 {
        return vec![255];
    }
    let max = mask >> mask.trailing_zeros();
    (0..=max)
        .map(|value| ((value * 255 * 2 + max) / (max * 2)) as u8)
        .collect()
}

/// 赤、緑、青がそれぞれ1バイトの形式で、画素の中の位置を返す。
fn byte_positions(format: PackedFormat) -> Option<[usize; 3]> {
    let position = |mask: u32| {
        let shift = mask.trailing_zeros();
        (mask != 0 && shift.is_multiple_of(8) && mask >> shift == 0xFF)
            .then_some(shift as usize / 8)
    };
    Some([
        position(format.red_mask())?,
        position(format.green_mask())?,
        position(format.blue_mask())?,
    ])
}

/// 形式の変換を、基本イメージの処理で行う。
fn convert_pixels<D: ImageData>(image: &BaseImage<D>) -> Result<Vec<[u8; 4]>, CoreError> {
    let mut converted = BaseImage::new(image.width(), image.height(), SCREEN_COLOR_DATA)?;
    image.blt(&mut converted, 0, 0);
    let (pixels, _) = converted.data().as_chunks::<4>();
    Ok(pixels
        .iter()
        .map(|[r, g, b, _]| [*r, *g, *b, 255])
        .collect())
}

impl Graphics {
    /// `image`の画素を入れた、描画画面と同じ大きさのテクスチャを返す。
    pub(super) fn user_screen<D: ImageData>(&self, image: &BaseImage<D>) -> Result<Screen, Error> {
        self.render_vertex()?;
        let (width, height) = self.main.borrow().size();
        if (image.width(), image.height()) != (width, height) {
            return Err(
                CoreError::invalid_argument("image", "描画画面と同じ大きさにしてください").into(),
            );
        }
        let pixels = to_screen_pixels(image)?;
        let cached = self.user_image.borrow().clone();
        let texture = match cached {
            Some(texture) => texture,
            None => {
                let texture = Screen::plain(&self.device, width, height)?;
                self.user_image.replace(Some(texture.clone()));
                texture
            }
        };
        self.write_screen(&texture, &pixels);
        Ok(texture)
    }

    /// `to_screen_pixels`で作った、`screen`と同じ大きさの画素を書き込む。
    pub(super) fn write_screen(&self, screen: &Screen, pixels: &[[u8; 4]]) {
        let (width, height) = screen.size();
        assert_eq!(pixels.len(), width as usize * height as usize);
        // SAFETY: `pixels`は、テクスチャと同じ大きさと形式の画素を、`width * 4`バイトごとの行に並べたものである。
        // 大きさは、上で確かめた。
        unsafe {
            self.context().UpdateSubresource(
                &screen.texture,
                0,
                None,
                pixels.as_ptr().cast(),
                width * 4,
                0,
            );
        }
    }
}

/// フルスクリーンと表示の設定です。
impl DxBuilder {
    /// フルスクリーンでのディスプレイの使い方を設定します。
    /// [`Dx::set_full_screen_resolution_mode`]を参照してください。
    pub fn full_screen_resolution_mode(mut self, mode: FullScreenResolutionMode) -> Self {
        self.window.full_screen.resolution_mode = mode;
        self
    }

    /// フルスクリーンで画面モードを変えるときの、リフレッシュレートを設定します。
    /// [`Dx::set_full_screen_refresh_rate`]を参照してください。
    ///
    /// `Some(0)`にすると、[`DxBuilder::init`]が`Error`を返します。
    pub fn full_screen_refresh_rate(mut self, refresh_rate: Option<u32>) -> Self {
        self.window.full_screen.refresh_rate = refresh_rate;
        self
    }

    /// 描画画面を拡大する方法を設定します。[`Dx::set_full_screen_scaling_mode`]を参照してください。
    pub fn full_screen_scaling_mode(mut self, mode: FullScreenScalingMode) -> Self {
        self.graphics.scaling = Some(mode);
        self
    }

    /// 320×240の画面を、640×480の大きさで表示するかを設定します。`SetEmulation320x240`に当たります。
    ///
    /// `true`にすると、[`DxBuilder::graph_mode`]の設定にかかわらず、描画画面は320×240になります。
    /// ウィンドウの大きさの比率は、640×480に対する値になります。拡大する方法は、設定していなければ
    /// [`FullScreenScalingMode::Nearest`]です。
    pub fn emulation_320x240(mut self, emulation: bool) -> Self {
        self.window.emulation_320x240 = emulation;
        self.graphics.emulation_320x240 = emulation;
        self
    }

    /// 描画画面のうち、[`Dx::screen_flip`]で表示する範囲を設定します。`SetGraphDisplayArea`に当たります。
    ///
    /// 範囲の中だけを、描画画面の全体を表示するときと同じ場所に広げて表示します。画面からはみ出す部分は除きます。
    ///
    /// 範囲が空か、描画画面と重ならないと、[`DxBuilder::init`]が`Error`を返します。
    pub fn graph_display_area(mut self, area: Rect) -> Self {
        self.window.display_area = Some(area);
        self
    }

    /// ウィンドウを表示するディスプレイを設定します。`SetUseDisplayIndex`に当たります。
    ///
    /// 設定しなければ、プライマリディスプレイに表示します。[`DxBuilder::window_init_position`]で位置を設定した
    /// ウィンドウモードのウィンドウは、その位置に表示します。
    ///
    /// ディスプレイがなければ、[`DxBuilder::init`]が[`SystemError::MonitorNotFound`]を返します。
    pub fn use_display_index(mut self, display: UseDisplay) -> Self {
        self.window.display = Some(display);
        self
    }
}

/// ディスプレイの情報の関数です。
///
/// 初期化する前にも呼べます。ディスプレイの番号は、OSが列挙する順に0から始まります。番号に当たる
/// ディスプレイがなければ、[`SystemError::MonitorNotFound`]を返します。
///
/// これらの関数と[`Dx::default_state`]、[`DxBuilder::init`]は、最初に呼ばれたときに、プロセスを
/// システムのDPIに対応する設定にします。マニフェストなどで設定してあれば、変えません。
impl Dx {
    /// 接続されているディスプレイの数を返します。`GetDisplayNum`に当たります。
    ///
    /// # Errors
    ///
    /// 取得できないときは[`Error::System`]を返します。
    pub fn display_num() -> Result<usize, Error> {
        enable_dpi_awareness();
        Ok(monitors().map_err(SystemError::from)?.len())
    }

    /// ディスプレイの位置と大きさなどを返します。`GetDisplayInfo`に当たります。
    ///
    /// # Errors
    ///
    /// ディスプレイがないときと、取得できないときは[`Error::System`]を返します。
    pub fn display_info(display_index: usize) -> Result<DisplayInfo, Error> {
        enable_dpi_awareness();
        Ok(display_info(monitor_at(display_index)?).map_err(SystemError::from)?)
    }

    /// ディスプレイが対応する画面モードの一覧を返します。`GetDisplayModeNum`と`GetDisplayMode`に当たります。
    ///
    /// 1画素が16ビット未満のものは含みません。並びはOSが列挙する順です。
    ///
    /// # Errors
    ///
    /// ディスプレイがないときと、取得できないときは[`Error::System`]を返します。
    pub fn display_modes(display_index: usize) -> Result<Vec<DisplayMode>, Error> {
        enable_dpi_awareness();
        let info = monitor_info(monitor_at(display_index)?).map_err(SystemError::from)?;
        Ok(device_modes(&info.szDevice))
    }

    /// ディスプレイが対応する最大の解像度を、幅、高さの順に返します。`GetDisplayMaxResolution`に当たります。
    ///
    /// 面積が最大の解像度です。画面モードの一覧を取得できないディスプレイでは、今の解像度を返します。
    ///
    /// # Errors
    ///
    /// ディスプレイがないときと、取得できないときは[`Error::System`]を返します。
    pub fn display_max_resolution(display_index: usize) -> Result<(u32, u32), Error> {
        enable_dpi_awareness();
        let info = monitor_info(monitor_at(display_index)?).map_err(SystemError::from)?;
        if let Some(size) = max_resolution(&device_modes(&info.szDevice)) {
            return Ok(size);
        }
        let mode = current_mode(&info.szDevice).map_err(SystemError::from)?;
        Ok((mode.width, mode.height))
    }
}

fn display_info(monitor: HMONITOR) -> Result<DisplayInfo, OsError> {
    let info = monitor_info(monitor)?;
    Ok(DisplayInfo {
        desktop_rect: to_rect(info.monitorInfo.rcMonitor),
        is_primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        refresh_rate: current_mode(&info.szDevice)?.refresh_rate,
    })
}

/// フルスクリーンと表示の関数です。
impl Dx {
    /// フルスクリーンでのディスプレイの使い方を変えます。`SetFullScreenResolutionMode`に当たります。
    ///
    /// フルスクリーンで表示しているときは、すぐに反映します。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、変更に失敗したときは[`Error::Window`]を返します。失敗したときは元の設定のままです。
    pub fn set_full_screen_resolution_mode(
        &self,
        mode: FullScreenResolutionMode,
    ) -> Result<(), Error> {
        let result = self.enter().set_full_screen_resolution_mode(mode);
        self.enter();
        Ok(result?)
    }

    /// 設定した、フルスクリーンでのディスプレイの使い方を返します。
    /// `GetFullScreenResolutionMode`の`ResolutionMode`に当たります。
    pub fn full_screen_resolution_mode(&self) -> FullScreenResolutionMode {
        self.enter().window.full_screen_config().resolution_mode
    }

    /// 実際に使っている、フルスクリーンでのディスプレイの使い方を返します。
    /// `GetUseFullScreenResolutionMode`と、`GetFullScreenResolutionMode`の`UseResolutionMode`に当たります。
    ///
    /// 設定した方法に合う画面モードがないときは、設定と異なる値になります。ウィンドウモードでは、
    /// 設定した値を返します。
    pub fn use_full_screen_resolution_mode(&self) -> FullScreenResolutionMode {
        self.enter().window.used_resolution_mode()
    }

    /// フルスクリーンで画面モードを変えるときの、リフレッシュレートを変えます。`SetGraphMode`の
    /// `RefreshRate`に当たります。
    ///
    /// `None`(既定値)では、変える前と同じリフレッシュレートを優先します。指定した値に対応していなければ、
    /// ほかの値を使います。フルスクリーンで表示しているときは、すぐに反映します。
    /// [`FullScreenResolutionMode::BorderlessWindow`]では使いません。
    ///
    /// # Errors
    ///
    /// - `Some(0)`のときは[`Error::Core`]。
    /// - ウィンドウがないときと、変更に失敗したときは[`Error::Window`]。失敗したときは元の設定のままです。
    pub fn set_full_screen_refresh_rate(&self, refresh_rate: Option<u32>) -> Result<(), Error> {
        let result = self.enter().set_full_screen_refresh_rate(refresh_rate);
        self.enter();
        result
    }

    /// 設定した、フルスクリーンでのリフレッシュレートを返します。
    pub fn full_screen_refresh_rate(&self) -> Option<u32> {
        self.enter().window.full_screen_config().refresh_rate
    }

    /// フルスクリーンのために選んだ画面モードを返します。`GetFullScreenUseDisplayMode`に当たります。
    ///
    /// ウィンドウモードと、[`FullScreenResolutionMode::BorderlessWindow`]では`None`を返します。
    /// 非アクティブになって元の画面モードに戻している間も、選んだ画面モードを返します。
    pub fn full_screen_use_display_mode(&self) -> Option<DisplayMode> {
        self.enter().window.used_display_mode()
    }

    /// 画面モードを変えるフルスクリーンかを返します。`GetChangeDisplayFlag`に当たります。
    ///
    /// ウィンドウモードと、[`FullScreenResolutionMode::BorderlessWindow`]では`false`です。
    pub fn change_display_flag(&self) -> bool {
        self.enter().window.is_exclusive()
    }

    /// 描画画面を拡大する方法を変えます。`SetFullScreenScalingMode`に当たります。
    ///
    /// DxLibと同じく、ウィンドウモードで拡大するときも使います。
    pub fn set_full_screen_scaling_mode(&self, mode: FullScreenScalingMode) {
        self.enter().graphics.scaling.set(mode);
    }

    /// 描画画面を拡大する方法を返します。
    pub fn full_screen_scaling_mode(&self) -> FullScreenScalingMode {
        self.enter().graphics.scaling.get()
    }

    /// ウィンドウを、指定したディスプレイに移します。`SetUseDisplayIndex`と、その旧名の`SetUseDirectDrawDeviceIndex`に当たります。
    ///
    /// フルスクリーンではそのディスプレイの全体に、ウィンドウモードでは中央に表示します。
    /// この後に大きさやモードを変えると、ウィンドウがそのときにあるディスプレイに表示します。
    ///
    /// # Errors
    ///
    /// - ディスプレイがないときは[`SystemError::MonitorNotFound`]。
    /// - ウィンドウがないときと、移せないときは[`Error::Window`]。
    pub fn set_use_display_index(&self, display: UseDisplay) -> Result<(), Error> {
        let result = self.enter().set_use_display(display);
        self.enter();
        result
    }

    /// ウィンドウがあるディスプレイの、今のリフレッシュレート(Hz)を返します。`GetRefreshRate`に当たります。
    ///
    /// OSが値を返さないときは`None`です。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、取得できないときは[`Error::Window`]を返します。
    pub fn refresh_rate(&self) -> Result<Option<u32>, Error> {
        let rate = self.enter().window.display_refresh_rate()?;
        Ok(known_refresh_rate(rate))
    }

    /// 描画画面の大きさと、1画素のビット数を返します。`GetScreenState`に当たります。
    pub fn screen_state(&self) -> ScreenState {
        let (width, height) = self.enter().window.screen_size();
        ScreenState {
            width,
            height,
            color_bit_depth: screen_bit_depth(),
        }
    }

    /// 描画画面の、1画素のビット数を返します。`GetColorBitDepth`と、その旧名の`GetScreenBitDepth`に当たります。
    ///
    /// 画面は常に、赤、緑、青、アルファが8ビットずつの、32ビットです。
    #[doc(alias = "GetScreenBitDepth")]
    pub fn color_bit_depth(&self) -> u32 {
        self.enter();
        screen_bit_depth()
    }

    /// 描画画面の画素の形式を返します。`GetDispColorData`に当たります。
    pub fn disp_color_data(&self) -> ColorData {
        self.enter();
        SCREEN_COLOR_DATA
    }

    /// 描画に使っているアダプターの、ビデオメモリの大きさを返します。
    /// `GetVideoMemorySize`と`GetVideoMemorySizeEx`に当たります。
    ///
    /// CPUとメモリを共有するGPUでは、専用のメモリが小さく、使っている大きさの方が大きいことがあります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときと、取得できないときは[`Error::Graphics`]を返します。
    #[doc(alias = "GetVideoMemorySizeEx")]
    pub fn video_memory_size(&self) -> Result<VideoMemorySize, Error> {
        let graphics = self.enter().graphics.get()?;
        let (desc, memory) =
            query_video_memory(&graphics.device.device).map_err(GraphicsError::from)?;
        Ok(VideoMemorySize {
            total: desc.DedicatedVideoMemory as u64,
            used: memory.CurrentUsage,
        })
    }

    /// 描画画面の代わりに、`image`を表示します。`SetUserScreenImage`を設定した`ScreenFlip`に当たります。
    ///
    /// アプリがCPUで描いた画面を表示するために使います。拡大する方法や、[`DxBuilder::graph_display_area`]の設定は、
    /// [`Dx::screen_flip`]と同じように反映します。`image`のアルファは使いません。描画画面の内容は変わりません。
    ///
    /// ```no_run
    /// # fn main() -> Result<(), dxrust::Error> {
    /// use dxrust::{BaseImage, ColorData, Dx, get_color};
    ///
    /// let dx = Dx::builder().window_mode(true).graph_mode(320, 240).init()?;
    /// let mut image = BaseImage::new(320, 240, ColorData::XRGB8)?;
    /// while dx.process_message()? {
    ///     image.fill(get_color(0, 128, 255));
    ///     dx.screen_flip_user_screen_image(&image)?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `image`が描画画面と同じ大きさでないとき: [`Error::Core`]
    /// - そのほかは、[`Dx::screen_flip`]と同じです。
    #[doc(alias = "SetUserScreenImage")]
    pub fn screen_flip_user_screen_image<D: ImageData>(
        &self,
        image: &BaseImage<D>,
    ) -> Result<(), Error> {
        let result = self.enter().screen_flip_image(image);
        let result = self.recover_device(result);
        self.enter();
        result
    }
}

impl Inner {
    /// 描画画面の代わりに、`image`を表示する。
    fn screen_flip_image<D: ImageData>(&self, image: &BaseImage<D>) -> Result<(), Error> {
        let graphics = self.graphics.get()?;
        graphics.check_not_shadow_map()?;
        let source = graphics.user_screen(image)?;
        graphics.shown_image.replace(Some(source.clone()));
        self.present_screen(&source)
    }
}

#[cfg(test)]
mod tests {
    use FullScreenResolutionMode::{BorderlessWindow, Desktop, Maximum, Native};
    use dxrust_core::{ChannelFormat, ChannelType, ColorU8, Palette};

    use super::*;

    const fn mode(width: u32, height: u32, color_bit_depth: u32, refresh_rate: u32) -> DisplayMode {
        DisplayMode {
            width,
            height,
            color_bit_depth,
            refresh_rate,
        }
    }

    const DESKTOP: DisplayMode = mode(1920, 1080, 32, 60);
    /// OSが列挙する順と同じく、小さい順に並べる。
    const MODES: [DisplayMode; 10] = [
        mode(640, 480, 16, 60),
        mode(640, 480, 32, 60),
        mode(640, 480, 32, 75),
        mode(1280, 720, 32, 60),
        mode(1280, 960, 32, 85),
        mode(1920, 1080, 32, 50),
        mode(1920, 1080, 32, 60),
        mode(1920, 1080, 32, 75),
        mode(2560, 1440, 32, 30),
        mode(2560, 1440, 16, 60),
    ];

    fn select(
        resolution_mode: FullScreenResolutionMode,
        screen: (u32, u32),
        refresh_rate: Option<u32>,
    ) -> (FullScreenResolutionMode, DisplayMode) {
        select_display_mode(resolution_mode, screen, refresh_rate, DESKTOP, &MODES)
    }

    #[test]
    fn 仮想の全画面では画面モードを変えない() {
        for screen in [(640, 480), (4000, 3000)] {
            assert_eq!(
                select(BorderlessWindow, screen, Some(75)),
                (BorderlessWindow, DESKTOP)
            );
        }
    }

    // 期待値は、原典の`Graphics_Screen_SetupFullScreenModeInfo`と、`docs/differences.md`の違いから決めた。
    #[test]
    fn 描画画面と同じ解像度を選ぶ() {
        let expected = mode(640, 480, 32, 60);
        assert_eq!(select(Native, (640, 480), None), (Native, expected));
        assert_eq!(select(Native, (640, 480), Some(60)), (Native, expected));
        assert_eq!(
            select(Native, (640, 480), Some(75)),
            (Native, mode(640, 480, 32, 75))
        );
        assert_eq!(select(Native, (1920, 1080), None), (Native, DESKTOP));
    }

    #[test]
    fn リフレッシュレートが合う整数倍の解像度を優先する() {
        // 等倍に85Hzはないので、2倍の85Hzを選ぶ。
        assert_eq!(
            select(Native, (640, 480), Some(85)),
            (Maximum, mode(1280, 960, 32, 85))
        );
        // どの倍率にも144Hzはないので、最も小さい倍率の、最も高いものを選ぶ。
        assert_eq!(
            select(Native, (640, 480), Some(144)),
            (Maximum, mode(640, 480, 32, 75))
        );
    }

    #[test]
    fn 整数倍の解像度の中で最も小さいものを選ぶ() {
        // 640×360の2倍、3倍、4倍がある。
        assert_eq!(
            select(Native, (640, 360), None),
            (Maximum, mode(1280, 720, 32, 60))
        );
        // 1280×720の1.5倍は使わない。
        assert_eq!(
            select(Native, (1280, 720), Some(30)),
            (Maximum, mode(2560, 1440, 32, 30))
        );
    }

    #[test]
    fn 色数の少ない画面モードはほかにないときだけ使う() {
        let modes = [mode(640, 480, 16, 60), mode(1280, 960, 32, 60)];
        let select =
            |modes: &[DisplayMode]| select_display_mode(Native, (640, 480), None, DESKTOP, modes);
        assert_eq!(select(&modes), (Maximum, modes[1]));
        assert_eq!(select(&modes[..1]), (Maximum, modes[0]));
    }

    #[test]
    fn 合う解像度がなければデスクトップの解像度を使う() {
        // 横は2倍、縦は1.5倍や、横だけが割り切れるものは、整数倍ではない。
        for screen in [(960, 720), (640, 1080), (1920, 540), (800, 600)] {
            assert_eq!(select(Native, screen, None), (Desktop, DESKTOP));
        }
        // デスクトップより大きければ、最大の解像度を使う。
        assert_eq!(select(Native, (2000, 1000), None).0, Maximum);
    }

    #[test]
    fn デスクトップの解像度を使う() {
        assert_eq!(select(Desktop, (640, 480), None), (Desktop, DESKTOP));
        assert_eq!(select(Desktop, (1920, 1080), None), (Desktop, DESKTOP));
        assert_eq!(
            select(Desktop, (640, 480), Some(75)),
            (Desktop, mode(1920, 1080, 32, 75))
        );
        // 対応していないリフレッシュレートでは、変えない。
        assert_eq!(select(Desktop, (640, 480), Some(85)), (Desktop, DESKTOP));
        // 幅か高さの片方だけでもデスクトップを超えると、最大の解像度を使う。
        for screen in [(1921, 1080), (1920, 1081)] {
            assert_eq!(
                select(Desktop, screen, None),
                (Maximum, mode(2560, 1440, 32, 30))
            );
        }
    }

    #[test]
    fn 最大の解像度を使う() {
        // 16ビットの60Hzより、32ビットの30Hzを優先する。
        assert_eq!(
            select(Maximum, (640, 480), None),
            (Maximum, mode(2560, 1440, 32, 30))
        );
        let select = |refresh_rate| {
            select_display_mode(Maximum, (640, 480), refresh_rate, DESKTOP, &MODES[..8])
        };
        assert_eq!(select(None), (Maximum, DESKTOP));
        assert_eq!(select(Some(50)), (Maximum, mode(1920, 1080, 32, 50)));
        assert_eq!(select(Some(144)), (Maximum, mode(1920, 1080, 32, 75)));
    }

    #[test]
    fn リフレッシュレートの指定がなければ元と同じものを選ぶ() {
        let desktop = mode(1920, 1080, 32, 50);
        assert_eq!(
            select_display_mode(Maximum, (640, 480), None, desktop, &MODES[..8]),
            (Maximum, desktop)
        );
        assert_eq!(
            select_display_mode(Native, (1920, 1080), None, desktop, &MODES),
            (Native, desktop)
        );
        // 元と同じものがなければ、最も高いものを選ぶ。
        assert_eq!(
            select_display_mode(Native, (640, 480), None, desktop, &MODES),
            (Native, mode(640, 480, 32, 75))
        );
    }

    #[test]
    fn 既定値を表すリフレッシュレートを除く() {
        for (value, expected) in [(0, None), (1, None), (2, Some(2)), (60, Some(60))] {
            assert_eq!(known_refresh_rate(value), expected);
        }
    }

    #[test]
    fn 画面モードを列挙できなければ元のままにする() {
        for (resolution_mode, used) in [(Native, Desktop), (Desktop, Desktop), (Maximum, Maximum)] {
            assert_eq!(
                select_display_mode(resolution_mode, (640, 480), Some(75), DESKTOP, &[]),
                (used, DESKTOP)
            );
        }
    }

    #[test]
    fn 使えない画面モードと重複を除く() {
        let modes = [
            mode(640, 480, 8, 60),
            mode(640, 480, 15, 60),
            mode(640, 480, 16, 60),
            mode(640, 480, 32, 60),
            mode(640, 480, 16, 60),
            mode(640, 480, 32, 75),
            mode(800, 480, 32, 75),
            mode(800, 600, 32, 75),
            mode(640, 480, 32, 60),
        ];
        let expected = [modes[2], modes[3], modes[5], modes[6], modes[7]];
        assert_eq!(usable_modes(modes), expected);
    }

    #[test]
    fn 面積が最大の解像度を返す() {
        assert_eq!(max_resolution(&MODES), Some((2560, 1440)));
        assert_eq!(max_resolution(&[]), None);
        // 同じ面積なら、先にあるものを返す。幅と高さの片方だけでは比べない。
        let modes = [
            mode(1000, 100, 32, 60),
            mode(400, 600, 32, 60),
            mode(600, 400, 32, 60),
        ];
        assert_eq!(max_resolution(&modes), Some((400, 600)));
    }

    #[test]
    fn 空きは使用中の大きさを引いた値() {
        assert_eq!(VideoMemorySize { total: 10, used: 3 }.free(), 7);
        assert_eq!(VideoMemorySize { total: 3, used: 10 }.free(), 0);
    }

    #[test]
    fn 利用者の画像を画面の画素にする() {
        // どの形式でも誤差のない色を使う。
        let colors = [
            ColorU8::new(255, 0, 0, 0),
            ColorU8::new(0, 255, 0, 255),
            ColorU8::new(0, 0, 255, 128),
            ColorU8::new(255, 255, 0, 1),
            ColorU8::new(0, 255, 255, 2),
            ColorU8::new(255, 255, 255, 3),
        ];
        let mut palette = [ColorU8::default(); 256];
        palette[..colors.len()].copy_from_slice(&colors);
        for color_data in [
            // 原典の5つの形式。
            ColorData::R5G6B5,
            ColorData::XRGB8,
            ColorData::ABGR8,
            ColorData::R5G5B5A1,
            ColorData::X1R5G5B5,
            // そのほかの形式。
            ColorData::ARGB4,
            ColorData::RGB8,
            ColorData::BGR8,
            ColorData::BGRA8,
            ColorData::RGBA8,
            ColorData::PAL8,
            ColorData::ARGBF16,
            ColorData::Channels(ChannelFormat::new(4, ChannelType::F32).unwrap()),
        ] {
            // 行の終わりに余白を付ける。
            let mut whole = BaseImage::new(5, 2, color_data).unwrap();
            if let Some(whole) = whole.palette_mut() {
                *whole = Palette::new(palette);
            }
            whole.fill(ColorU8::new(255, 0, 255, 255));
            for (index, color) in colors.into_iter().enumerate() {
                whole
                    .set_pixel(index as i32 % 3 + 1, index as i32 / 3, color)
                    .unwrap();
            }
            let image = whole.derivation(Rect::new(1, 0, 4, 2)).unwrap();
            let expected = colors.map(|color| [color.r, color.g, color.b, 255]);
            assert_eq!(
                to_screen_pixels(&image).unwrap(),
                expected,
                "{color_data:?}"
            );
        }
    }

    #[test]
    fn 階調を8ビットに広げる() {
        // D3D11の`UNORM`の変換。R=1/31、G=1/63、B=30/31なので、255/31=8.2、255/63=4.05、30*255/31=246.8。
        let code: u16 = 1 << 11 | 1 << 5 | 30;
        let data = code.to_le_bytes();
        let image = BaseImage::from_raw(1, 1, ColorData::R5G6B5, 2, &data[..]).unwrap();
        assert_eq!(to_screen_pixels(&image).unwrap(), [[8, 4, 247, 255]]);

        // ない成分は、`PackedFormat::decode`と同じく最大値とみなす。
        let format = PackedFormat::new(16, 0xFF, 0xFF00, 0, 0).unwrap();
        let image = BaseImage::from_raw(1, 1, ColorData::Packed(format), 2, &data[..]).unwrap();
        let [green, red] = code.to_be_bytes();
        assert_eq!(to_screen_pixels(&image).unwrap(), [[red, green, 255, 255]]);
    }
}
