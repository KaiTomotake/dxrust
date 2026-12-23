//! OSとPCの情報。

use windows::{
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::{
        Foundation::{HINSTANCE, LPARAM, POINT, RECT},
        Graphics::{
            Dxgi::{
                DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
                DXGI_QUERY_VIDEO_MEMORY_INFO,
                IDXGIAdapter3,
                IDXGIDevice,
            },
            Gdi::{EnumDisplayMonitors, HDC, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint},
        },
        System::{
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
            Registry::{
                HKEY_LOCAL_MACHINE,
                REG_ROUTINE_FLAGS,
                RRF_RT_REG_DWORD,
                RRF_RT_REG_SZ,
                RegGetValueW,
            },
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX, OSVERSIONINFOW},
        },
        UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
    },
    core::{BOOL, Interface as _, PCWSTR, w},
};

use crate::{
    Dx,
    Error,
    GraphicsError,
    OsError,
    SystemError,
    error::OsResultExt as _,
    graphics::Graphics,
    window::instance,
};

/// Windowsのバージョンです。DxLibの`DX_WINDOWSVERSION_…`に当たります。
///
/// 新しいバージョンほど大きい値として比較できます。
///
/// ```
/// use dxrust::WindowsVersion;
///
/// let version = WindowsVersion { major: 10, minor: 0, build: 22631 };
/// assert!(version >= WindowsVersion::WINDOWS_11);
/// assert_eq!(version.to_string(), "Windows 11 (Build 22631)");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowsVersion {
    /// メジャーバージョン。Windows 11でも10です。
    pub major: u32,
    /// マイナーバージョン。
    pub minor: u32,
    /// ビルド番号。
    pub build: u32,
}

impl WindowsVersion {
    /// 最初のWindows 10。
    pub const WINDOWS_10: Self = Self {
        major: 10,
        minor: 0,
        build: 0,
    };
    /// 最初のWindows 11。
    pub const WINDOWS_11: Self = Self {
        major: 10,
        minor: 0,
        build: 22000,
    };
}

impl std::fmt::Display for WindowsVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            major,
            minor,
            build,
        } = self;
        match (major, minor) {
            (10, 0) if *self >= Self::WINDOWS_11 => write!(f, "Windows 11")?,
            (10, 0) => write!(f, "Windows 10")?,
            _ => write!(f, "Windows {major}.{minor}")?,
        }
        write!(f, " (Build {build})")
    }
}

/// 実行しているWindowsのバージョンを返します。`GetWindowOSVersion`に当たります。
///
/// 互換モードやマニフェストの影響を受けません。
pub fn window_os_version() -> WindowsVersion {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info`は大きさを設定済みで、書き込み可能である。
    // 必ず成功すると、文書で定められている。
    let _ = unsafe { RtlGetVersion(&mut info) };
    WindowsVersion {
        major: info.dwMajorVersion,
        minor: info.dwMinorVersion,
        build: info.dwBuildNumber,
    }
}

/// PCの情報です。[`Dx::pc_info`]で取得します。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PcInfo {
    /// Windowsのバージョン。
    pub os_version: WindowsVersion,
    /// CPUの名前。
    pub cpu_name: String,
    /// CPUの標準の動作周波数(MHz)。
    pub cpu_speed: u32,
    /// 空いている物理メモリの大きさ(バイト)。
    pub free_memory: u64,
    /// OSが使える物理メモリの大きさ(バイト)。
    pub total_memory: u64,
    /// グラフィックスアダプターの情報。描画を使わない設定では`None`です。
    pub video: Option<VideoInfo>,
}

/// 描画に使っているグラフィックスアダプターの情報です。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct VideoInfo {
    /// アダプターの名前。
    pub name: String,
    /// このアプリがさらに使えるビデオメモリの大きさ(バイト)。
    ///
    /// OSがアプリに割り当てた上限から、使用中の大きさを引いた値です。CPUとメモリを共有するGPUでは、
    /// 共有するメモリも含むため、`total_memory`より大きいことがあります。
    pub free_memory: u64,
    /// 専用のビデオメモリの大きさ(バイト)。32ビットのアプリでは、4GB以上の値を正しく表せません。
    pub total_memory: u64,
}

impl VideoInfo {
    fn new(graphics: &Graphics) -> Result<Self, GraphicsError> {
        let device: IDXGIDevice = graphics.device.device.cast().os("IDXGIDeviceの取得")?;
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
        Ok(Self {
            name: until_nul(&desc.Description),
            free_memory: free_video_memory(&memory),
            total_memory: desc.DedicatedVideoMemory as u64,
        })
    }
}

/// さらに使える大きさを返す。使用中の大きさは、OSが割り当てた上限を超えることがある。
fn free_video_memory(memory: &DXGI_QUERY_VIDEO_MEMORY_INFO) -> u64 {
    memory.Budget.saturating_sub(memory.CurrentUsage)
}

/// 終端より前の文字列を返す。
fn until_nul(units: &[u16]) -> String {
    let end = units.iter().position(|unit| *unit == 0);
    String::from_utf16_lossy(&units[..end.unwrap_or(units.len())])
}

/// 1つ目のCPUの情報があるレジストリのキー。
const CPU_KEY: PCWSTR = w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");

fn cpu_name() -> Result<String, OsError> {
    // CPUが返す名前は、終端を含めて49文字以下。
    let mut name = [0; 128];
    read_registry(CPU_KEY, w!("ProcessorNameString"), RRF_RT_REG_SZ, &mut name)?;
    Ok(format_cpu_name(&name))
}

/// 終端より前から、桁を揃えるために前後に付いた空白を除く。
fn format_cpu_name(units: &[u16]) -> String {
    until_nul(units).trim().to_owned()
}

fn cpu_speed() -> Result<u32, OsError> {
    let mut speed = [0_u32];
    read_registry(CPU_KEY, w!("~MHz"), RRF_RT_REG_DWORD, &mut speed)?;
    Ok(speed[0])
}

/// `HKEY_LOCAL_MACHINE`の値を`buffer`に読む。
fn read_registry<T: RegistryUnit>(
    key: PCWSTR,
    name: PCWSTR,
    kind: REG_ROUTINE_FLAGS,
    buffer: &mut [T],
) -> Result<(), OsError> {
    let mut size = size_of_val(buffer) as u32;
    // SAFETY: `buffer`は`size`バイトの書き込み可能な領域で、`T`はどのビット列も正しい値になる。
    // キーと名前は、終端付きの文字列である。
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            name,
            kind,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if result.is_err() {
        return Err(OsError::new("RegGetValueW", result.to_hresult()));
    }
    Ok(())
}

/// レジストリから読む値の要素。どのビット列も正しい整数に限る。
trait RegistryUnit {}
impl RegistryUnit for u16 {}
impl RegistryUnit for u32 {}

/// 空いている物理メモリと、全体の物理メモリの大きさを返す。
fn physical_memory() -> Result<(u64, u64), OsError> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status`は大きさを設定済みで、書き込み可能である。
    unsafe { GlobalMemoryStatusEx(&mut status) }.os("GlobalMemoryStatusEx")?;
    Ok(free_and_total(&status))
}

fn free_and_total(status: &MEMORYSTATUSEX) -> (u64, u64) {
    (status.ullAvailPhys, status.ullTotalPhys)
}

/// 電池の残量を百分率で返します。`GetBatteryLifePercent`に当たります。
///
/// DxLibと同じく、電源につながっている間は、残量にかかわらず100を返します。
/// 電源につながっておらず、残量も分からないときは`None`を返します。
///
/// # Errors
///
/// 電源の状態を取得できないときは[`Error::System`]を返します。
pub fn battery_life_percent() -> Result<Option<u8>, Error> {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status`は書き込み可能である。
    unsafe { GetSystemPowerStatus(&mut status) }
        .os("GetSystemPowerStatus")
        .map_err(SystemError::from)?;
    Ok(life_percent(status.ACLineStatus, status.BatteryLifePercent))
}

fn life_percent(ac_line_status: u8, battery_life_percent: u8) -> Option<u8> {
    match (ac_line_status, battery_life_percent) {
        // AC_LINE_ONLINE
        (1, _) => Some(100),
        // BATTERY_PERCENTAGE_UNKNOWN
        (_, 255) => None,
        (_, percent) => Some(percent),
    }
}

/// CPUがMMX命令を使えるかを返します。`GetUseMMXFlag`に当たります。
///
/// x86とx86-64以外のCPUでは`false`です。
pub fn use_mmx_flag() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    return std::is_x86_feature_detected!("mmx");
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    false
}

/// CPUがSSE命令を使えるかを返します。`GetUseSSEFlag`に当たります。
///
/// x86とx86-64以外のCPUでは`false`です。
pub fn use_sse_flag() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    return std::is_x86_feature_detected!("sse");
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    false
}

/// CPUがSSE2命令を使えるかを返します。`GetUseSSE2Flag`に当たります。
///
/// x86とx86-64以外のCPUでは`false`です。
pub fn use_sse2_flag() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    return std::is_x86_feature_detected!("sse2");
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    false
}

/// 実行ファイルのインスタンスハンドルを返します。`GetTaskInstance`に当たります。
///
/// # Errors
///
/// 取得できないときは[`Error::Window`]を返します。
pub fn task_instance() -> Result<HINSTANCE, Error> {
    Ok(instance()?)
}

/// 接続されているモニターを、OSが列挙する順に返す。
fn monitors() -> Result<Vec<HMONITOR>, OsError> {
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

/// PCの情報の関数です。
impl Dx {
    /// PCの情報を返します。`GetPcInfo`に当たります。
    ///
    /// メモリの空きは、呼び出した時点の値です。
    ///
    /// # Errors
    ///
    /// OSから情報を取得できないときは[`Error::System`]か[`Error::Graphics`]を返します。
    pub fn pc_info(&self) -> Result<PcInfo, Error> {
        let inner = self.enter();
        let (free_memory, total_memory) = physical_memory().map_err(SystemError::from)?;
        let video = match inner.graphics.get() {
            Ok(graphics) => Some(VideoInfo::new(&graphics)?),
            Err(GraphicsError::Disabled) => None,
            Err(error) => return Err(error.into()),
        };
        Ok(PcInfo {
            os_version: window_os_version(),
            cpu_name: cpu_name().map_err(SystemError::from)?,
            cpu_speed: cpu_speed().map_err(SystemError::from)?,
            free_memory,
            total_memory,
            video,
        })
    }

    /// モニターのDPIを、横方向、縦方向の順で返します。`GetMonitorDpi`に当たります。
    ///
    /// `monitor_index`は、OSが列挙する順に0から始まる番号です。`None`ではプライマリモニターを調べます。
    /// 拡大率が100%のときのDPIは96です。
    ///
    /// 値は、プロセスのDPI対応の設定で変わります。対応していないプロセスでは、拡大率にかかわらず96です。
    /// dxrustはこの設定を変えないため、拡大率に応じた値が必要なら、マニフェストなどで対応を宣言してください。
    ///
    /// # Errors
    ///
    /// - 番号に当たるモニターがないときは[`SystemError::MonitorNotFound`]。
    /// - 取得できないときは[`SystemError::Os`]。
    pub fn monitor_dpi(&self, monitor_index: Option<usize>) -> Result<(u32, u32), Error> {
        self.enter();
        let monitor = match monitor_index {
            // SAFETY: 座標を調べるだけで、必ずプライマリモニターが返る。
            None => unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) },
            Some(index) => *monitors()
                .map_err(SystemError::from)?
                .get(index)
                .ok_or(SystemError::MonitorNotFound)?,
        };
        let (mut x, mut y) = (0, 0);
        // SAFETY: `x`と`y`は書き込み可能である。
        unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) }
            .os("GetDpiForMonitor")
            .map_err(SystemError::from)?;
        Ok((x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 電源につながっていれば100を返す() {
        assert_eq!(life_percent(1, 40), Some(100));
        assert_eq!(life_percent(1, 255), Some(100));
    }

    #[test]
    fn 電源につながっていなければ残量を返す() {
        // 0は切断、255は状態が不明。
        for ac_line_status in [0, 255] {
            assert_eq!(life_percent(ac_line_status, 0), Some(0));
            assert_eq!(life_percent(ac_line_status, 99), Some(99));
            assert_eq!(life_percent(ac_line_status, 100), Some(100));
            assert_eq!(life_percent(ac_line_status, 255), None);
        }
    }

    #[test]
    fn メモリの大きさを取り出す() {
        let status = MEMORYSTATUSEX {
            dwMemoryLoad: 70,
            ullTotalPhys: 10 << 30,
            ullAvailPhys: 3 << 30,
            ..Default::default()
        };
        assert_eq!(free_and_total(&status), (3 << 30, 10 << 30));
    }

    #[test]
    fn ビデオメモリの空きを求める() {
        let free = |budget, usage| {
            free_video_memory(&DXGI_QUERY_VIDEO_MEMORY_INFO {
                Budget: budget,
                CurrentUsage: usage,
                AvailableForReservation: 5,
                CurrentReservation: 1,
            })
        };
        assert_eq!(free(10, 3), 7);
        assert_eq!(free(10, 10), 0);
        assert_eq!(free(10, 11), 0);
    }

    #[test]
    fn cpuの名前から余分な空白を除く() {
        let name: Vec<u16> = "  Test CPU @ 2.00GHz  \0x".encode_utf16().collect();
        assert_eq!(format_cpu_name(&name), "Test CPU @ 2.00GHz");
    }

    #[test]
    fn 終端の前までを文字列にする() {
        assert_eq!(until_nul(&[0x61, 0x3042, 0, 0x62]), "aあ");
        assert_eq!(until_nul(&[0x61, 0x62]), "ab");
        assert_eq!(until_nul(&[0]), "");
    }

    #[test]
    fn バージョンの名前を表示する() {
        let name = |major, minor, build| {
            WindowsVersion {
                major,
                minor,
                build,
            }
            .to_string()
        };
        assert_eq!(name(10, 0, 19045), "Windows 10 (Build 19045)");
        assert_eq!(name(10, 0, 21999), "Windows 10 (Build 21999)");
        assert_eq!(name(10, 0, 22000), "Windows 11 (Build 22000)");
        assert_eq!(name(6, 3, 9600), "Windows 6.3 (Build 9600)");
    }

    #[test]
    fn バージョンを比べる() {
        let windows_8_1 = WindowsVersion {
            major: 6,
            minor: 3,
            build: 9600,
        };
        assert!(windows_8_1 < WindowsVersion::WINDOWS_10);
        assert!(WindowsVersion::WINDOWS_10 < WindowsVersion::WINDOWS_11);
    }
}
