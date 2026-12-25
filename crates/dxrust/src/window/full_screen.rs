//! フルスクリーンのための、画面モードの変更。
//!
//! 画面モードは、`ChangeDisplaySettingsExW`の一時的な変更で変え、ディスプレイを覆うウィンドウで表示する。
//! 設定やアクティブ状態が変わった後に`Inner::settle_display_mode`を呼ぶと、今の状態に合わせる。

use std::{
    cell::{Cell, RefCell},
    mem::ManuallyDrop,
};

use dxrust_core::Error as CoreError;
use windows::{
    Win32::{
        Graphics::Gdi::{
            CDS_FULLSCREEN,
            CDS_TYPE,
            ChangeDisplaySettingsExW,
            DEVMODEW,
            DISP_CHANGE_BADPARAM,
            DISP_CHANGE_SUCCESSFUL,
            DM_BITSPERPEL,
            DM_DISPLAYFREQUENCY,
            DM_PELSHEIGHT,
            DM_PELSWIDTH,
            HMONITOR,
            MONITOR_DEFAULTTONEAREST,
            MonitorFromWindow,
        },
        UI::WindowsAndMessaging::SW_MINIMIZE,
    },
    core::PCWSTR,
};

use super::{MAX_ATTEMPTS, WindowState, placement::Position, show_window};
use crate::{
    DisplayMode,
    Error,
    FullScreenResolutionMode,
    OsError,
    UseDisplay,
    WindowError,
    app::Inner,
    graphics::{
        DeviceName,
        current_mode,
        device_modes,
        monitor_info,
        monitors,
        select_display_mode,
    },
};

/// 利用者が設定する、フルスクリーンの方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct FullScreenConfig {
    pub(crate) resolution_mode: FullScreenResolutionMode,
    pub(crate) refresh_rate: Option<u32>,
}

impl FullScreenConfig {
    pub(super) fn validate(&self) -> Result<(), CoreError> {
        if self.refresh_rate == Some(0) {
            return Err(CoreError::invalid_argument(
                "refresh_rate",
                "1以上にしてください",
            ));
        }
        Ok(())
    }
}

/// 画面モードを選ぶ条件。変わったときに選び直す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Conditions {
    config: FullScreenConfig,
    screen_size: (u32, u32),
    device: DeviceName,
}

/// 画面モードを変えるフルスクリーンのために、選んだ結果。
#[derive(Debug, Clone, Copy)]
struct Selection {
    conditions: Conditions,
    used: FullScreenResolutionMode,
    mode: DisplayMode,
}

/// 変えている画面モード。破棄すると元に戻す。
///
/// 変えている間に異常終了しても、一時的な変更なので、OSが元に戻す。
#[derive(Debug)]
struct ModeChange {
    device: DeviceName,
    /// 変える前の画面モード。
    desktop: DisplayMode,
    mode: DisplayMode,
}

impl ModeChange {
    /// 元の画面モードに戻す。
    fn restore(self) -> Result<(), WindowError> {
        let result = reset_mode(&self.device);
        // 戻せなければ、破棄でもう一度試みる。
        if result.is_ok() {
            let _ = ManuallyDrop::new(self);
        }
        result
    }
}

impl Drop for ModeChange {
    fn drop(&mut self) {
        // `Drop`は失敗を返せない。結果が必要な場合は`restore`を使う。
        let _ = reset_mode(&self.device);
    }
}

fn reset_mode(device: &DeviceName) -> Result<(), WindowError> {
    #[cfg(feature = "testing")]
    if crate::testing::take_display_mode_failure(true) {
        return Err(WindowError::ChangeDisplayMode {
            code: windows::Win32::Graphics::Gdi::DISP_CHANGE_FAILED.0,
        });
    }
    // SAFETY: `device`は終端付きの名前である。設定を渡さないと、レジストリにある元の設定に戻る。
    let result =
        unsafe { ChangeDisplaySettingsExW(PCWSTR(device.as_ptr()), None, None, CDS_TYPE(0), None) };
    // ディスプレイが外されていれば、名前が無効になる。戻すものはないので、失敗にしない。
    if result == DISP_CHANGE_SUCCESSFUL || result == DISP_CHANGE_BADPARAM {
        Ok(())
    } else {
        Err(WindowError::ChangeDisplayMode { code: result.0 })
    }
}

/// `mode`に変えるための設定を作る。
fn mode_settings(mode: &DisplayMode) -> DEVMODEW {
    let mut settings = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL,
        dmPelsWidth: mode.width,
        dmPelsHeight: mode.height,
        dmBitsPerPel: mode.color_bit_depth,
        ..Default::default()
    };
    // 0と1は、ハードウェアの既定値を表す。
    if mode.refresh_rate > 1 {
        settings.dmFields |= DM_DISPLAYFREQUENCY;
        settings.dmDisplayFrequency = mode.refresh_rate;
    }
    settings
}

fn set_mode(device: &DeviceName, mode: &DisplayMode) -> Result<(), WindowError> {
    #[cfg(feature = "testing")]
    if crate::testing::take_display_mode_failure(false) {
        return Err(WindowError::ChangeDisplayMode {
            code: DISP_CHANGE_BADPARAM.0,
        });
    }
    let settings = mode_settings(mode);
    // SAFETY: `device`は終端付きの名前で、`settings`は大きさと、使う項目を設定してある。
    let result = unsafe {
        ChangeDisplaySettingsExW(
            PCWSTR(device.as_ptr()),
            Some(&settings),
            None,
            CDS_FULLSCREEN,
            None,
        )
    };
    if result == DISP_CHANGE_SUCCESSFUL {
        Ok(())
    } else {
        Err(WindowError::ChangeDisplayMode { code: result.0 })
    }
}

/// フルスクリーンの設定と、画面モードの状態。
pub(super) struct FullScreen {
    config: Cell<FullScreenConfig>,
    /// 画面モードを変えるフルスクリーンでなければ`None`。
    selection: Cell<Option<Selection>>,
    /// 選んだ画面モードを使っているか。選んだものが元と同じで、変える必要がなかったときも`true`。
    /// `false`の間は、`change`も`None`である。
    engaged: Cell<bool>,
    change: RefCell<Option<ModeChange>>,
    /// 画面モードを変えている途中か。
    settling: Cell<bool>,
    /// ウィンドウを移す先のディスプレイ。移している間だけ設定する。
    destination: Cell<Option<DeviceName>>,
}

impl FullScreen {
    pub(super) fn new(config: FullScreenConfig) -> Self {
        Self {
            config: Cell::new(config),
            selection: Cell::new(None),
            engaged: Cell::new(false),
            change: RefCell::new(None),
            settling: Cell::new(false),
            destination: Cell::new(None),
        }
    }

    /// 画面モードを、設定に合わせて変えている途中か。
    pub(super) fn is_settling(&self) -> bool {
        self.settling.get()
    }

    /// 借用を残さずに、変えている画面モードを取り出す。
    fn take_change(&self) -> Option<ModeChange> {
        self.change.borrow_mut().take()
    }
}

/// `device`という名前のモニターを返す。
pub(super) fn find_monitor(device: &DeviceName) -> Result<Option<HMONITOR>, OsError> {
    for monitor in monitors()? {
        if monitor_info(monitor)?.szDevice == *device {
            return Ok(Some(monitor));
        }
    }
    Ok(None)
}

impl WindowState {
    pub(crate) fn full_screen_config(&self) -> FullScreenConfig {
        self.full_screen.config.get()
    }

    /// 画面モードを変えるフルスクリーンか。
    pub(crate) fn is_exclusive(&self) -> bool {
        !self.window_mode()
            && self.full_screen_config().resolution_mode
                != FullScreenResolutionMode::BorderlessWindow
    }

    pub(crate) fn used_resolution_mode(&self) -> FullScreenResolutionMode {
        match self.full_screen.selection.get() {
            Some(selection) => selection.used,
            None => self.full_screen_config().resolution_mode,
        }
    }

    pub(crate) fn used_display_mode(&self) -> Option<DisplayMode> {
        self.full_screen
            .selection
            .get()
            .map(|selection| selection.mode)
    }

    /// ウィンドウがあるディスプレイの、今のリフレッシュレートを返す。
    pub(crate) fn display_refresh_rate(&self) -> Result<u32, WindowError> {
        let info = monitor_info(window_monitor(self)?)?;
        Ok(current_mode(&info.szDevice)?.refresh_rate)
    }

    /// ウィンドウを移す先を返す。移す先がなければ、画面モードを変えているディスプレイか、今あるディスプレイを返す。
    pub(super) fn target_monitor(&self) -> Result<HMONITOR, WindowError> {
        // 画面モードを変えると、`HMONITOR`が変わることがあるため、名前から調べる。
        let selected = || Some(self.full_screen.selection.get()?.conditions.device);
        if let Some(device) = self.full_screen.destination.get().or_else(selected)
            && let Some(monitor) = find_monitor(&device)?
        {
            return Ok(monitor);
        }
        window_monitor(self)
    }

    /// 移す先を設定して、`action`を行う。
    pub(super) fn with_destination<T>(&self, device: DeviceName, action: impl FnOnce() -> T) -> T {
        let previous = self.full_screen.destination.replace(Some(device));
        let result = action();
        self.full_screen.destination.set(previous);
        result
    }

    /// 画面モードを変えてよいか。ほかのアプリの表示を妨げないように、使われている間だけ変える。
    fn can_engage(&self) -> bool {
        self.is_exclusive()
            && self.visible.get()
            && self.active.get()
            && !self.quit.get()
            && !self.is_minimized()
    }
}

fn window_monitor(window: &WindowState) -> Result<HMONITOR, WindowError> {
    // SAFETY: ウィンドウの位置を調べるだけで、必ずいずれかのモニターが返る。
    Ok(unsafe { MonitorFromWindow(window.hwnd()?, MONITOR_DEFAULTTONEAREST) })
}

impl Inner {
    /// ディスプレイの画面モードを、今の設定とウィンドウの状態に合わせる。変えたときは`true`を返す。
    ///
    /// `true`のときは、ディスプレイの大きさが変わっているため、続けて`apply_placement`を呼ぶ。
    ///
    /// 画面モードを変えると、ウィンドウプロシージャを通じて利用者のコールバックが呼ばれる。そこで設定が変わることが
    /// あるため、変わらなくなるまで繰り返す。コールバックの中から呼ばれたときは、呼び出し元が続きを行う。
    pub(super) fn settle_display_mode(&self) -> Result<bool, WindowError> {
        let state = &self.window.full_screen;
        if state.settling.replace(true) {
            return Ok(false);
        }
        let mut changed = false;
        let mut result = Ok(());
        for _ in 0..MAX_ATTEMPTS {
            match self.step_display_mode() {
                Ok(true) => changed = true,
                Ok(false) => break,
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
        }
        state.settling.set(false);
        result.map(|()| changed)
    }

    /// 画面モードを1回変える。変える必要がなければ`false`を返す。
    fn step_display_mode(&self) -> Result<bool, WindowError> {
        let window = &self.window;
        let state = &window.full_screen;
        if !window.is_exclusive() {
            let engaged = state.engaged.replace(false);
            let selected = state.selection.replace(None).is_some();
            if let Some(change) = state.take_change() {
                change.restore()?;
            }
            return Ok(engaged || selected);
        }

        let engage = window.can_engage();
        let conditions = |device| Conditions {
            config: window.full_screen_config(),
            screen_size: window.screen_size(),
            device,
        };
        // 毎フレーム呼ばれるため、変わっていなければ、ディスプレイの情報を調べない。
        if state.destination.get().is_none()
            && let Some(selection) = state.selection.get()
            && selection.conditions == conditions(selection.conditions.device)
            && state.engaged.get() == engage
        {
            return Ok(false);
        }
        if !engage && state.engaged.replace(false) {
            if let Some(change) = state.take_change() {
                change.restore()?;
            }
            return Ok(true);
        }

        let device = monitor_info(window.target_monitor()?)?.szDevice;
        let conditions = conditions(device);
        if state.engaged.get() == engage
            && state
                .selection
                .get()
                .is_some_and(|selection| selection.conditions == conditions)
        {
            return Ok(false);
        }
        // 途中で失敗すると元の画面モードに戻るため、次に呼ばれたときに選び直すようにする。
        state.engaged.set(false);
        // 別のディスプレイに移すときは、先に元に戻す。
        let change = match state.take_change() {
            Some(change) if change.device != device => {
                change.restore()?;
                None
            }
            change => change,
        };
        let desktop = match &change {
            Some(change) => change.desktop,
            None => current_mode(&device)?,
        };
        let (used, mode) = select_display_mode(
            conditions.config.resolution_mode,
            conditions.screen_size,
            conditions.config.refresh_rate,
            desktop,
            &device_modes(&device),
        );
        if engage {
            self.change_display_mode(change, device, desktop, mode)?;
        }
        state.selection.set(Some(Selection {
            conditions,
            used,
            mode,
        }));
        state.engaged.set(engage);
        Ok(engage)
    }

    /// `current`の画面モードから`mode`に変える。失敗したときは、元の画面モードに戻っている。
    fn change_display_mode(
        &self,
        current: Option<ModeChange>,
        device: DeviceName,
        desktop: DisplayMode,
        mode: DisplayMode,
    ) -> Result<(), WindowError> {
        if current.as_ref().map_or(desktop, |change| change.mode) == mode {
            self.window.full_screen.change.replace(current);
            return Ok(());
        }
        if mode == desktop {
            return current.map_or(Ok(()), ModeChange::restore);
        }
        // 失敗しても元に戻るように、変える前に用意する。
        let mut change = current.unwrap_or(ModeChange {
            device,
            desktop,
            mode: desktop,
        });
        set_mode(&device, &mode)?;
        change.mode = mode;
        self.window.full_screen.change.replace(Some(change));
        Ok(())
    }

    /// メッセージの処理で変わったアクティブ状態などに、画面モードを合わせる。
    pub(super) fn update_display_mode(&self) -> Result<(), WindowError> {
        let settled = self.settle_display_mode();
        if settled == Ok(false) {
            return Ok(());
        }
        let window = &self.window;
        if window.can_engage() {
            settled?;
            return self.apply_placement();
        }
        // 非アクティブになったときは、原典と同じく最小化する。覆っているほかのアプリを見えるようにするためである。
        if window.is_exclusive() && window.is_visible() && !window.quit.get() {
            let hwnd = window.hwnd()?;
            if !window.defer_show(|state| state.minimized = true)? {
                show_window(hwnd, SW_MINIMIZE);
            }
        }
        // 元の画面モードに戻せなくても、最小化してから失敗を伝える。
        settled.map(|_| ())
    }

    /// 終了処理で、元の画面モードに戻す。
    pub(super) fn release_display_mode(&self) -> Result<(), WindowError> {
        self.window.full_screen.engaged.set(false);
        self.window.full_screen.selection.set(None);
        match self.window.full_screen.take_change() {
            Some(change) => change.restore(),
            None => Ok(()),
        }
    }

    fn change_full_screen_config(
        &self,
        change: impl FnOnce(&mut FullScreenConfig),
    ) -> Result<(), WindowError> {
        self.window.hwnd()?;
        let state = &self.window.full_screen;
        let old = state.config.get();
        let mut new = old;
        change(&mut new);
        state.config.set(new);
        let result = self.settle_display_mode().and_then(|changed| {
            if changed {
                self.apply_placement()
            } else {
                Ok(())
            }
        });
        // 途中で呼ばれたコールバックが設定を変えていれば、その設定を残す。
        if result.is_err() && state.config.get() == new {
            state.config.set(old);
            self.recover_display_mode();
        }
        result
    }

    /// 設定を元に戻した後で、画面モードとウィンドウを合わせる。伝えるのは最初の失敗なので、ここでの失敗は伝えない。
    pub(super) fn recover_display_mode(&self) {
        if self.settle_display_mode() == Ok(true) {
            let _ = self.apply_placement();
        }
    }

    pub(crate) fn set_full_screen_resolution_mode(
        &self,
        mode: FullScreenResolutionMode,
    ) -> Result<(), WindowError> {
        self.change_full_screen_config(|config| config.resolution_mode = mode)
    }

    pub(crate) fn set_full_screen_refresh_rate(
        &self,
        refresh_rate: Option<u32>,
    ) -> Result<(), Error> {
        FullScreenConfig {
            refresh_rate,
            ..self.window.full_screen_config()
        }
        .validate()?;
        Ok(self.change_full_screen_config(|config| config.refresh_rate = refresh_rate)?)
    }

    pub(crate) fn set_use_display(&self, display: UseDisplay) -> Result<(), Error> {
        self.window.library_hwnd()?;
        let device = monitor_info(display.monitor()?)
            .map_err(WindowError::from)?
            .szDevice;
        let state = &self.window.full_screen;
        let (selection, position) = (state.selection.get(), self.window.position.get());
        let revision = self.window.revision.get().wrapping_add(1);
        let result = self.window.with_destination(device, || {
            self.window.revision.set(revision);
            self.window.position.set(Position::Center);
            self.settle_display_mode()?;
            self.apply_placement()
        });
        if result.is_err() {
            // 元のディスプレイで選び直す。
            state.engaged.set(false);
            drop(state.take_change());
            state.selection.set(selection);
            // 途中で呼ばれたコールバックが変えた位置は、そのまま残す。
            if self.window.revision.get() == revision {
                self.window.position.set(position);
            }
            self.recover_display_mode();
        }
        Ok(result?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 画面モードの設定を作る() {
        let settings = |refresh_rate| {
            mode_settings(&DisplayMode {
                width: 640,
                height: 480,
                color_bit_depth: 32,
                refresh_rate,
            })
        };
        let size = DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL;
        for (refresh_rate, fields) in [
            (0, size),
            (1, size),
            (2, size | DM_DISPLAYFREQUENCY),
            (75, size | DM_DISPLAYFREQUENCY),
        ] {
            let settings = settings(refresh_rate);
            assert_eq!(settings.dmFields, fields, "{refresh_rate}");
            assert_eq!(
                (
                    settings.dmPelsWidth,
                    settings.dmPelsHeight,
                    settings.dmBitsPerPel
                ),
                (640, 480, 32)
            );
            if fields.contains(DM_DISPLAYFREQUENCY) {
                assert_eq!(settings.dmDisplayFrequency, refresh_rate);
            }
        }
    }

    #[test]
    fn 対応していない画面モードには変えられない() {
        let info = monitor_info(monitors().unwrap()[0]).unwrap();
        let before = current_mode(&info.szDevice).unwrap();
        let mode = DisplayMode {
            width: 1,
            height: 1,
            ..before
        };
        let result = set_mode(&info.szDevice, &mode);
        assert!(
            matches!(result, Err(WindowError::ChangeDisplayMode { code }) if code < 0),
            "{result:?}"
        );
        assert_eq!(current_mode(&info.szDevice), Ok(before));
    }
}
