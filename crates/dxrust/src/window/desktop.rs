//! デスクトップの画面の情報。

use windows::{
    Win32::{
        Foundation::POINT,
        Graphics::Gdi::{
            BITSPIXEL,
            CreateDCW,
            DESKTOPHORZRES,
            DESKTOPVERTRES,
            DeleteDC,
            GET_DEVICE_CAPS_INDEX,
            GetDeviceCaps,
            GetMonitorInfoW,
            HMONITOR,
            HORZRES,
            MONITOR_DEFAULTTOPRIMARY,
            MONITORINFO,
            MONITORINFOEXW,
            MonitorFromPoint,
            PLANES,
            VERTRES,
            VREFRESH,
        },
        UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
    },
    core::PCWSTR,
};

use crate::{
    Dx,
    Error,
    WindowError,
    error::{OsError, OsResultExt as _},
};

/// 拡大率が100%のときのDPI。
const DEFAULT_DPI: u32 = 96;

/// デスクトップの画面の情報です。[`Dx::default_state`]で取得します。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DefaultState {
    /// 横の解像度。
    pub width: u32,
    /// 縦の解像度。
    pub height: u32,
    /// 1画素のビット数。
    pub color_bit_depth: u32,
    /// リフレッシュレート(Hz)。0と1は、ハードウェアの既定値を表します。
    pub refresh_rate: u32,
    /// 左上のX座標。
    pub left: i32,
    /// 左上のY座標。
    pub top: i32,
    /// OSの拡大率の影響を受けない、横の解像度。
    pub pixel_width: u32,
    /// OSの拡大率の影響を受けない、縦の解像度。
    pub pixel_height: u32,
    /// 横方向のDPI。
    pub dpi_x: u32,
    /// 縦方向のDPI。
    pub dpi_y: u32,
}

/// デスクトップの関数です。
impl Dx {
    /// プライマリディスプレイの、デスクトップの画面の情報を返します。`GetDefaultState`に当たります。
    ///
    /// 初期化する前にも呼べるため、画面の大きさを決めるために使えます。
    ///
    /// # Errors
    ///
    /// ディスプレイの情報を取得できないときは[`Error::Window`]を返します。
    pub fn default_state() -> Result<DefaultState, Error> {
        // SAFETY: 座標を調べるだけで、必ずプライマリモニターが返る。
        let monitor = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
        Ok(monitor_state(monitor).map_err(WindowError::from)?)
    }
}

fn monitor_state(monitor: HMONITOR) -> Result<DefaultState, OsError> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info`は書き込み可能で、拡張した構造体の大きさを設定してある。
    if !unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) }.as_bool() {
        return Err(OsError::last("GetMonitorInfoW"));
    }
    let (dpi_x, dpi_y) = monitor_dpi(monitor)?;

    let device = PCWSTR(info.szDevice.as_ptr());
    // SAFETY: `device`は終端付きで、呼び出しの間有効である。
    let dc = unsafe { CreateDCW(device, None, None, None) };
    if dc.is_invalid() {
        return Err(OsError::last("CreateDCW"));
    }
    let caps = |index: GET_DEVICE_CAPS_INDEX| {
        // SAFETY: `dc`は、下で破棄するまで有効である。
        let value = unsafe { GetDeviceCaps(Some(dc), index) };
        u32::try_from(value).unwrap_or(0)
    };
    let (width, height) = (caps(HORZRES), caps(VERTRES));
    let (pixel_width, pixel_height) = match (caps(DESKTOPHORZRES), caps(DESKTOPVERTRES)) {
        (0, _) | (_, 0) => (width, height),
        size => size,
    };
    let state = DefaultState {
        width,
        height,
        color_bit_depth: caps(PLANES) * caps(BITSPIXEL),
        refresh_rate: caps(VREFRESH),
        left: info.monitorInfo.rcMonitor.left,
        top: info.monitorInfo.rcMonitor.top,
        pixel_width,
        pixel_height,
        dpi_x,
        dpi_y,
    };
    // SAFETY: `CreateDCW`で得たもので、この後は使わない。戻り値の失敗は、無効なハンドルのときだけである。
    let _ = unsafe { DeleteDC(dc) };
    Ok(state)
}

/// ディスプレイのDPIを返す。DPIに対応していないプロセスでは、常に96になる。
pub(super) fn monitor_dpi(monitor: HMONITOR) -> Result<(u32, u32), OsError> {
    let (mut x, mut y) = (DEFAULT_DPI, DEFAULT_DPI);
    // SAFETY: `x`と`y`は書き込み可能である。
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) }
        .os("GetDpiForMonitor")?;
    Ok((x, y))
}

/// 拡大率が100%のときに対する倍率を返す。
pub(super) fn dpi_scale(dpi: (u32, u32)) -> (f64, f64) {
    let scale = |dpi: u32| f64::from(dpi) / f64::from(DEFAULT_DPI);
    (scale(dpi.0), scale(dpi.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpiから倍率を求める() {
        assert_eq!(dpi_scale((96, 96)), (1.0, 1.0));
        assert_eq!(dpi_scale((144, 192)), (1.5, 2.0));
    }
}
