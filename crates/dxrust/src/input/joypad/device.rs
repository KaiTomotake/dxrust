//! ジョイパッドの装置の検出、状態の取得、振動。

use std::{
    cell::{Cell, RefCell},
    mem::offset_of,
    ptr::{from_mut, null, null_mut},
    rc::Rc,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Devices::HumanInterfaceDevice::{
            DI8DEVCLASS_GAMECTRL,
            DICONSTANTFORCE,
            DIDC_FORCEFEEDBACK,
            DIDEVCAPS,
            DIDEVICEINSTANCEW,
            DIDF_ABSAXIS,
            DIDFT_POV,
            DIDOI_ASPECTPOSITION,
            DIEDFL_ATTACHEDONLY,
            DIEFF_CARTESIAN,
            DIEFF_OBJECTOFFSETS,
            DIEFF_POLAR,
            DIEFFECT,
            DIENUM_CONTINUE,
            DIEP_START,
            DIEP_TYPESPECIFICPARAMS,
            DIJOYSTATE,
            DIOBJECTDATAFORMAT,
            DIPERIODIC,
            DIPH_BYOFFSET,
            DIPROPDWORD,
            DIPROPHEADER,
            DIPROPRANGE,
            GUID_ConstantForce,
            GUID_POV,
            GUID_RxAxis,
            GUID_RyAxis,
            GUID_RzAxis,
            GUID_Sine,
            GUID_Slider,
            GUID_XAxis,
            GUID_YAxis,
            GUID_ZAxis,
            IDirectInput8W,
            IDirectInputEffect,
        },
        Foundation::{ERROR_DEVICE_NOT_CONNECTED, HWND},
        UI::Input::XboxController::XINPUT_VIBRATION,
    },
    core::{BOOL, GUID},
};

use super::{
    JoypadConfig,
    api::JoypadApi,
    state::{DeadZone, JoypadDirectInputState, JoypadXInputState, RAW_AXIS_MAX},
    vibration::{JoypadMotor, MAX_POWER, Vibration},
};
use crate::{
    Error,
    InputError,
    error::{OsError, OsResultExt as _, required},
    input::direct_input::{
        DIDFT_ANYINSTANCE,
        DIDFT_AXIS,
        DIDFT_BUTTON,
        DIDFT_OPTIONAL,
        Device,
        cooperative_level,
    },
};

/// 使えるジョイパッドの数の上限。
const MAX_PADS: usize = super::Joypad::ALL.len();

/// XInputで使える装置の数。
const XINPUT_PADS: u32 = 4;

/// Windowsの標準の機能で使える装置の数。
const MULTIMEDIA_PADS: u32 = 16;

/// XInputの装置のボタンの数。原典の値。
const XINPUT_BUTTONS: usize = 16;

/// 装置に振動を設定し直す間隔。装置が振動を止めてしまっても、これだけ待てば再開する。
const REFRESH_INTERVAL: Duration = Duration::from_secs(1);

/// DirectInputの効果の強さの最大値。
const DI_FFNOMINALMAX: u32 = 10000;

/// DirectInputの時間の単位で表した1秒。
const DI_SECONDS: u32 = 1_000_000;

/// ボタンで効果を始めないことを表す。
const DIEB_NOTRIGGER: u32 = 0xFFFF_FFFF;

/// 終わりのない時間。
const INFINITE: u32 = 0xFFFF_FFFF;

// `SetProperty`の種類は、小さな整数をポインターとして渡す。`windows`クレートの定数は、GUIDの値として
// 定義されていて使えない。
const DIPROP_RANGE: *const GUID = null::<GUID>().wrapping_byte_add(4);
const DIPROP_DEADZONE: *const GUID = null::<GUID>().wrapping_byte_add(5);

/// 6つの軸のGUIDと、`DIJOYSTATE`での位置。
const AXES: [(GUID, usize); 6] = [
    (GUID_XAxis, offset_of!(DIJOYSTATE, lX)),
    (GUID_YAxis, offset_of!(DIJOYSTATE, lY)),
    (GUID_ZAxis, offset_of!(DIJOYSTATE, lZ)),
    (GUID_RxAxis, offset_of!(DIJOYSTATE, lRx)),
    (GUID_RyAxis, offset_of!(DIJOYSTATE, lRy)),
    (GUID_RzAxis, offset_of!(DIJOYSTATE, lRz)),
];

/// 装置を見分ける値。検出し直しても変わらない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PadId {
    XInput(u32),
    DirectInput(GUID),
    Multimedia(u32),
}

/// 装置を検出し直すときに、同じ装置へ引き継ぐ値。
pub(super) struct Snapshot {
    id: PadId,
    state: Result<PadState, OsError>,
    vibration: Vibration,
}

impl Snapshot {
    pub(super) fn is_of(&self, pad: &Pad) -> bool {
        self.id == pad.id()
    }
}

/// 装置から取得した状態。
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct PadState {
    pub(super) input: JoypadDirectInputState,
    /// XInputの装置でなければ`None`。
    pub(super) xinput: Option<JoypadXInputState>,
}

/// 接続されているジョイパッド。手放すときに、振動を止める。
pub(super) struct Pad {
    driver: Driver,
    state: Cell<Result<PadState, OsError>>,
    /// 利用者が求めた振動。
    pub(super) vibration: Cell<Vibration>,
}

enum Driver {
    XInput(XInputPad),
    // ほかより大きいので、別に確保する。
    DirectInput(Box<DirectPad>),
    Multimedia {
        api: Rc<dyn JoypadApi>,
        id: u32,
        caps: u32,
        buttons: usize,
        product: u32,
    },
}

impl Pad {
    fn new(driver: Driver) -> Self {
        let pad = Self {
            driver,
            state: Cell::new(Ok(PadState::default())),
            vibration: Cell::default(),
        };
        pad.clear();
        pad
    }

    /// 検出し直す前の、同じ装置の状態を引き継ぐ。`vibrates`なら、振動も引き継ぐ。
    pub(super) fn take_over(&self, old: &Snapshot, vibrates: bool) {
        self.state.set(old.state.clone());
        if vibrates {
            self.vibration.set(old.vibration);
        }
    }

    /// 装置を手放した後も残す値を返す。
    pub(super) fn snapshot(&self) -> Snapshot {
        Snapshot {
            id: self.id(),
            state: self.state(),
            vibration: self.vibration.get(),
        }
    }

    fn id(&self) -> PadId {
        match &self.driver {
            Driver::XInput(pad) => PadId::XInput(pad.index),
            Driver::DirectInput(pad) => PadId::DirectInput(pad.info.guidInstance),
            Driver::Multimedia { id, .. } => PadId::Multimedia(*id),
        }
    }

    pub(super) fn uses_xinput(&self) -> bool {
        matches!(self.driver, Driver::XInput(_))
    }

    pub(super) fn buttons(&self) -> usize {
        match &self.driver {
            Driver::XInput(_) => XINPUT_BUTTONS,
            Driver::DirectInput(pad) => pad.buttons,
            Driver::Multimedia { buttons, .. } => *buttons,
        }
    }

    /// 製品の番号とベンダーの番号を、上位と下位の16ビットに並べて返す。XInputでは分からない。
    pub(super) fn product(&self) -> Option<u32> {
        match &self.driver {
            Driver::XInput(_) => None,
            Driver::DirectInput(pad) => product_of(&pad.info.guidProduct),
            Driver::Multimedia { product, .. } => Some(*product),
        }
    }

    /// DirectInputで得た、装置の名前とGUIDを返す。
    pub(super) fn info(&self) -> Option<&DIDEVICEINSTANCEW> {
        match &self.driver {
            Driver::DirectInput(pad) => Some(&pad.info),
            _ => None,
        }
    }

    /// 最後に取得した状態を返す。
    pub(super) fn state(&self) -> Result<PadState, OsError> {
        let state = self.state.replace(Ok(PadState::default()));
        self.state.set(state.clone());
        state
    }

    /// 取得した状態を消す。
    pub(super) fn clear(&self) {
        let state = PadState {
            xinput: self.uses_xinput().then(JoypadXInputState::default),
            ..Default::default()
        };
        self.state.set(Ok(state));
    }

    /// 装置から状態を取得する。接続が切れているときは、何も入力されていないものとする。
    pub(super) fn update(&self, zone: DeadZone) {
        let state = match &self.driver {
            Driver::XInput(pad) => pad.read().map(|raw| PadState {
                input: JoypadDirectInputState::from_xinput(&raw, zone),
                xinput: Some(JoypadXInputState::new(&raw)),
            }),
            Driver::DirectInput(pad) => pad.read().map(|raw| PadState {
                input: JoypadDirectInputState::from_direct_input(&raw, zone),
                xinput: None,
            }),
            Driver::Multimedia { api, id, caps, .. } => {
                let raw = api.joy_position(*id);
                Ok(PadState {
                    input: raw.map_or_else(Default::default, |raw| {
                        JoypadDirectInputState::from_multimedia(&raw, *caps, zone)
                    }),
                    xinput: None,
                })
            }
        };
        self.state.set(state);
    }

    /// モーターを振動させられるか。
    pub(super) fn supports_vibration(&self, motor: JoypadMotor) -> bool {
        match &self.driver {
            Driver::XInput(_) => true,
            Driver::DirectInput(pad) => pad.effects[motor as usize].is_some(),
            Driver::Multimedia { .. } => false,
        }
    }

    /// 求められた振動を装置に設定する。`active`はウィンドウがアクティブか、`always_run`は非アクティブでも
    /// 動く設定か。
    pub(super) fn update_vibration(&self, active: bool, always_run: bool, now: Instant) {
        let mut vibration = self.vibration.get();
        let powers = vibration.update(now);
        self.vibration.set(vibration);
        match &self.driver {
            Driver::XInput(pad) => {
                let runs = active || always_run;
                pad.vibrate(if runs { powers } else { [0; 2] }, now);
            }
            Driver::DirectInput(pad) => pad.vibrate(powers, active, now),
            Driver::Multimedia { .. } => {}
        }
    }
}

struct XInputPad {
    api: Rc<dyn JoypadApi>,
    index: u32,
    sent: Cell<Sent<[u32; 2]>>,
}

/// 最後に装置へ設定した値。
#[derive(Debug, Clone, Copy, Default)]
struct Sent<T> {
    value: T,
    /// 設定したか、その値のままだと確かめた時刻。一度も設定していなければ`None`。
    time: Option<Instant>,
    /// 設定に失敗したか、装置の実際の値が分からないか。
    is_failed: bool,
}

impl<T> Sent<T> {
    fn new(value: T, now: Instant, is_failed: bool) -> Self {
        Self {
            value,
            time: Some(now),
            is_failed,
        }
    }

    fn is_old(&self, now: Instant) -> bool {
        self.time
            .is_none_or(|time| now.duration_since(time) >= REFRESH_INTERVAL)
    }
}

impl XInputPad {
    fn read(&self) -> Result<windows::Win32::UI::Input::XboxController::XINPUT_GAMEPAD, OsError> {
        match self.api.xinput_state(self.index) {
            Err(error) if is_disconnected(&error) => Ok(Default::default()),
            result => result.os("XInputGetState"),
        }
    }

    fn vibrate(&self, powers: [u32; 2], now: Instant) {
        let sent = self.sent.get();
        // 止めた後は、失敗したときのほかは設定し直さない。
        let refreshes = sent.is_failed || powers != [0; 2];
        if powers == sent.value && !(refreshes && sent.is_old(now)) {
            return;
        }
        let speed = |power: u32| (power * u32::from(u16::MAX) / MAX_POWER) as u16;
        let vibration = XINPUT_VIBRATION {
            wLeftMotorSpeed: speed(powers[0]),
            wRightMotorSpeed: speed(powers[1]),
        };
        // 失敗するのは、接続が切れたときなど。`REFRESH_INTERVAL`ごとに設定し直す。
        let result = self.api.set_xinput_vibration(self.index, vibration);
        self.sent.set(Sent::new(powers, now, result.is_err()));
    }
}

/// XInputの装置が接続されていないことを表す失敗か。
fn is_disconnected(error: &windows::core::Error) -> bool {
    error.code() == ERROR_DEVICE_NOT_CONNECTED.to_hresult()
}

impl Drop for XInputPad {
    fn drop(&mut self) {
        // 止めるのに失敗したばかりでも、間隔を空けずにやり直す。
        self.sent.get_mut().time = None;
        self.vibrate([0; 2], Instant::now());
    }
}

struct DirectPad {
    /// 振動の効果。添字は[`JoypadMotor`]の順。対応していなければ`None`。
    ///
    /// 占有しているうちに止めるため、`device`より先に破棄されるように宣言する。
    effects: [Option<Effect>; 2],
    device: Device,
    window: HWND,
    info: DIDEVICEINSTANCEW,
    buttons: usize,
    /// 範囲を設定できた軸。順序は[`AXES`]と同じ。
    axes: [bool; 6],
    /// 装置を占有しているか。
    exclusive: Cell<bool>,
    /// 最後に占有しようとして、できなかった時刻。
    refused: Cell<Option<Instant>>,
}

impl DirectPad {
    /// 何も操作していない状態。
    const NEUTRAL: DIJOYSTATE = DIJOYSTATE {
        lX: 0,
        lY: 0,
        lZ: 0,
        lRx: 0,
        lRy: 0,
        lRz: 0,
        rglSlider: [0; 2],
        rgdwPOV: [u32::MAX; 4],
        rgbButtons: [0; 32],
    };

    fn new(
        direct_input: &IDirectInput8W,
        info: &DIDEVICEINSTANCEW,
        window: HWND,
        use_vibration: bool,
    ) -> Result<Self, OsError> {
        let mut format = joystick_format();
        let device = Device::create::<DIJOYSTATE>(
            direct_input,
            &info.guidInstance,
            &mut format,
            DIDF_ABSAXIS,
        )?;
        device.set_cooperative_level(window, cooperative_level(false))?;
        let axes = AXES.map(|(_, offset)| set_up_axis(&device, offset as u32));
        let mut caps = DIDEVCAPS {
            dwSize: size_of::<DIDEVCAPS>() as u32,
            ..Default::default()
        };
        // SAFETY: `caps`は書き込み可能で、大きさを設定してある。
        unsafe { device.0.GetCapabilities(&mut caps) }
            .os("IDirectInputDevice8::GetCapabilities")?;
        let effects = if use_vibration && caps.dwFlags & DIDC_FORCEFEEDBACK != 0 {
            // 作れない効果には、装置が対応していない。
            JoypadMotor::ALL.map(|motor| Effect::new(&device, motor).ok())
        } else {
            [None, None]
        };
        // 得られなければ、状態を取得するときに得る。
        // SAFETY: 形式は設定済みである。
        let _ = unsafe { device.0.Acquire() };
        Ok(Self {
            device,
            window,
            info: *info,
            buttons: caps.dwButtons as usize,
            axes,
            effects,
            exclusive: Cell::new(false),
            refused: Cell::new(None),
        })
    }

    fn read(&self) -> Result<DIJOYSTATE, OsError> {
        let mut state = Self::NEUTRAL;
        if !self.read_into(&mut state)? && self.exclusive.get() {
            // 占有を失い、得直すこともできないときは、共有に戻して取得する。
            self.refused.set(Some(Instant::now()));
            self.set_exclusive(false);
            self.read_into(&mut state)?;
        }
        let axes = [
            &mut state.lX,
            &mut state.lY,
            &mut state.lZ,
            &mut state.lRx,
            &mut state.lRy,
            &mut state.lRz,
        ];
        for (value, valid) in axes.into_iter().zip(self.axes) {
            if !valid {
                *value = 0;
            }
        }
        Ok(state)
    }

    /// 状態を取得する。取得できない間は、`state`を変えずに`false`を返す。
    fn read_into(&self, state: &mut DIJOYSTATE) -> Result<bool, OsError> {
        // 自分から状態を知らせない装置では、先に読み取らせる必要がある。失敗の扱いは、`read`に任せる。
        // SAFETY: 前提条件はない。
        let _ = unsafe { self.device.0.Poll() };
        // SAFETY: `DIJOYSTATE`は、`joystick_format`で設定した形式と一致し、どのビット列も有効である。
        unsafe { self.device.read(state) }
    }

    fn vibrate(&self, powers: [u32; 2], active: bool, now: Instant) {
        if self.effects.iter().all(Option::is_none) {
            return;
        }
        let powers = if active { powers } else { [0; 2] };
        if active {
            let retry = self.refused.get().is_none_or(|time| {
                powers != [0; 2] && now.duration_since(time) >= REFRESH_INTERVAL
            });
            if !self.exclusive.get() && retry && !self.set_exclusive(true) {
                self.refused.set(Some(now));
                self.set_exclusive(false);
            }
        }
        for (effect, power) in self.effects.iter().zip(powers) {
            if let Some(effect) = effect {
                effect.play(power, now);
            }
        }
        if !active {
            if self.exclusive.get() {
                self.set_exclusive(false);
            }
            self.refused.set(None);
        }
    }

    /// 装置を占有するか、共有に戻し、アクセス権を得られたかを返す。振動させるには、占有する必要がある。
    ///
    /// 共有でアクセス権を得られないときは、状態を取得するときに得直す。
    fn set_exclusive(&self, exclusive: bool) -> bool {
        // SAFETY: アクセス権を手放してから、設定を変えて得直す。形式は設定済みである。
        let acquired = unsafe {
            let _ = self.device.0.Unacquire();
            self.device
                .set_cooperative_level(self.window, cooperative_level(exclusive))
                .is_ok()
                && self.device.0.Acquire().is_ok()
        };
        self.exclusive.set(exclusive && acquired);
        // アクセス権を手放すと、効果は止まる。
        for effect in self.effects.iter().flatten() {
            effect.sent.take();
        }
        acquired
    }
}

/// 軸の範囲を、-`RAW_AXIS_MAX`から`RAW_AXIS_MAX`にする。軸がないなどの理由で設定できなければ、`false`を返す。
fn set_up_axis(device: &Device, offset: u32) -> bool {
    let header = |size: usize| DIPROPHEADER {
        dwSize: size as u32,
        dwHeaderSize: size_of::<DIPROPHEADER>() as u32,
        dwObj: offset,
        dwHow: DIPH_BYOFFSET,
    };
    let mut range = DIPROPRANGE {
        diph: header(size_of::<DIPROPRANGE>()),
        lMin: -RAW_AXIS_MAX,
        lMax: RAW_AXIS_MAX,
    };
    // 無効な範囲は、値を変換するときに除く。
    let mut dead_zone = DIPROPDWORD {
        diph: header(size_of::<DIPROPDWORD>()),
        dwData: 0,
    };
    // SAFETY: どちらも、種類に合った構造体の全体を指すポインターを渡す。
    unsafe {
        let _ = device
            .0
            .SetProperty(DIPROP_DEADZONE, from_mut(&mut dead_zone).cast());
        device
            .0
            .SetProperty(DIPROP_RANGE, from_mut(&mut range).cast())
            .is_ok()
    }
}

/// `DIJOYSTATE`の形式。原典の`C_DFDIJOYSTICK`と同じで、どの項目もなくてよい。
fn joystick_format() -> Vec<DIOBJECTDATAFORMAT> {
    let object = |guid: *const GUID, offset: usize, kind: u32, flags: u32| DIOBJECTDATAFORMAT {
        pguid: guid,
        dwOfs: offset as u32,
        dwType: DIDFT_OPTIONAL | DIDFT_ANYINSTANCE | kind,
        dwFlags: flags,
    };
    let slider = offset_of!(DIJOYSTATE, rglSlider);
    let pov = offset_of!(DIJOYSTATE, rgdwPOV);
    let button = offset_of!(DIJOYSTATE, rgbButtons);
    let axes = const { &AXES }.iter().map(|(guid, offset)| (guid, *offset));
    let sliders = (0..2).map(|index| (&GUID_Slider, slider + index * 4));
    axes.chain(sliders)
        .map(|(guid, offset)| object(guid, offset, DIDFT_AXIS, DIDOI_ASPECTPOSITION))
        .chain((0..4).map(|index| object(&GUID_POV, pov + index * 4, DIDFT_POV, 0)))
        .chain((0..32).map(|index| object(null(), button + index, DIDFT_BUTTON, 0)))
        .collect()
}

/// 1つのモーターを振動させる効果。
struct Effect {
    effect: IDirectInputEffect,
    motor: JoypadMotor,
    sent: Cell<Sent<u32>>,
}

impl Effect {
    fn new(device: &Device, motor: JoypadMotor) -> Result<Self, OsError> {
        let mut axes = [AXES[0].1 as u32, AXES[1].1 as u32];
        let mut direction = [0; 2];
        let id = match motor {
            JoypadMotor::Left => &GUID_ConstantForce,
            JoypadMotor::Right => &GUID_Sine,
        };
        let mut effect = None;
        with_parameters(motor, DI_FFNOMINALMAX, |parameters| {
            parameters.dwDuration = INFINITE;
            parameters.dwGain = DI_FFNOMINALMAX;
            parameters.dwTriggerButton = DIEB_NOTRIGGER;
            parameters.cAxes = 2;
            parameters.rgdwAxes = axes.as_mut_ptr();
            parameters.rglDirection = direction.as_mut_ptr();
            // SAFETY: `parameters`と、それが指す値は、呼び出しの間有効である。`effect`は書き込み可能である。
            unsafe { device.0.CreateEffect(id, parameters, &mut effect, None) }
        })
        .os("IDirectInputDevice8::CreateEffect")?;
        Ok(Self {
            effect: required(effect, "IDirectInputDevice8::CreateEffect")?,
            motor,
            sent: Cell::default(),
        })
    }

    /// 強さを変える。0なら止める。
    fn play(&self, power: u32, now: Instant) {
        let sent = self.sent.get();
        if power == sent.value {
            // 止めた後は、失敗したときのほかは設定し直さない。
            let refreshes = sent.is_failed || power != 0;
            if !(refreshes && sent.is_old(now)) {
                return;
            }
            if !sent.is_failed && self.is_playing() {
                self.sent.set(Sent::new(power, now, false));
                return;
            }
        }
        // 失敗するのは、占有できていないか、接続が切れたときなど。`REFRESH_INTERVAL`ごとに設定し直す。
        let result = if power == 0 {
            // SAFETY: 前提条件はない。
            unsafe { self.effect.Stop() }
        } else {
            let magnitude = power * (DI_FFNOMINALMAX / MAX_POWER);
            with_parameters(self.motor, magnitude, |parameters| {
                let flags = DIEP_TYPESPECIFICPARAMS | DIEP_START;
                // SAFETY: `parameters`と、それが指す値は、呼び出しの間有効である。
                unsafe { self.effect.SetParameters(parameters, flags) }
            })
        };
        self.sent.set(Sent::new(power, now, result.is_err()));
    }

    fn is_playing(&self) -> bool {
        /// 効果が再生されていることを表す。`windows`クレートの定数と同じ。
        const DIEGES_PLAYING: u32 = 1;
        let mut status = 0;
        // SAFETY: `status`は書き込み可能である。
        unsafe { self.effect.GetEffectStatus(&mut status) }.is_ok() && status & DIEGES_PLAYING != 0
    }
}

impl Drop for Effect {
    fn drop(&mut self) {
        self.play(0, Instant::now());
        // SAFETY: 前提条件はない。装置に効果がなければ失敗するが、問題ない。
        let _ = unsafe { self.effect.Unload() };
    }
}

/// `motor`の効果の強さを設定した引数で、`call`を呼ぶ。
fn with_parameters<T>(
    motor: JoypadMotor,
    magnitude: u32,
    call: impl FnOnce(&mut DIEFFECT) -> T,
) -> T {
    let mut constant = DICONSTANTFORCE {
        lMagnitude: magnitude as i32,
    };
    let mut periodic = DIPERIODIC {
        dwMagnitude: magnitude,
        lOffset: 0,
        dwPhase: 0,
        // 原典と同じく、1.5秒の周期にする。
        dwPeriod: DI_SECONDS / 2 * 3,
    };
    let (coordinates, size, specific) = match motor {
        JoypadMotor::Left => (
            DIEFF_CARTESIAN,
            size_of_val(&constant),
            from_mut(&mut constant).cast(),
        ),
        JoypadMotor::Right => (
            DIEFF_POLAR,
            size_of_val(&periodic),
            from_mut(&mut periodic).cast(),
        ),
    };
    call(&mut DIEFFECT {
        dwSize: size_of::<DIEFFECT>() as u32,
        dwFlags: coordinates | DIEFF_OBJECTOFFSETS,
        dwDuration: 0,
        dwSamplePeriod: 0,
        dwGain: 0,
        dwTriggerButton: 0,
        dwTriggerRepeatInterval: 0,
        cAxes: 0,
        rgdwAxes: null_mut(),
        rglDirection: null_mut(),
        lpEnvelope: null_mut(),
        cbTypeSpecificParams: size as u32,
        lpvTypeSpecificParams: specific,
        dwStartDelay: 0,
    })
}

/// 検出の結果。
#[derive(Default)]
pub(super) struct Detected {
    pub(super) pads: Vec<Rc<Pad>>,
    /// 使えなかった装置と原因。
    pub(super) failures: Vec<String>,
}

/// 接続されているジョイパッドを、番号の順に並べる。
pub(super) fn detect(
    api: &Rc<dyn JoypadApi>,
    config: &JoypadConfig,
    window: HWND,
) -> Result<Detected, Error> {
    let mut detected = Detected::default();
    if config.use_xinput {
        for index in 0..XINPUT_PADS {
            match api.xinput_state(index) {
                Ok(_) => detected
                    .pads
                    .push(Rc::new(Pad::new(Driver::XInput(XInputPad {
                        api: Rc::clone(api),
                        index,
                        // 前の振動を止められていないことがあるので、初めに必ず1回設定する。
                        sent: Cell::new(Sent {
                            is_failed: true,
                            ..Default::default()
                        }),
                    })))),
                Err(error) if is_disconnected(&error) => {}
                Err(error) => {
                    let message =
                        format!("XInputの{index}番の装置の状態を取得できませんでした: {error}");
                    detected.failures.push(message);
                }
            }
        }
    }
    // 同じ装置を、XInputと二重に使わない。
    let excluded = if detected.pads.is_empty() || config.use_xbox_controller_direct_input {
        None
    } else {
        let names = api.raw_input_names().unwrap_or_else(|error| {
            let message = format!("XInputの装置の一覧を取得できませんでした: {error}");
            detected.failures.push(message);
            Vec::new()
        });
        Some(
            names
                .iter()
                .filter_map(|name| xinput_product(name))
                .collect(),
        )
    };
    let is_excluded = |product: Option<u32>, names: &[String]| {
        excluded.as_ref().is_some_and(|excluded: &Vec<u32>| {
            product.is_some_and(|product| excluded.contains(&product))
                || names.iter().any(|name| is_xbox_name(name))
        })
    };

    if config.not_direct_input {
        for id in 0..MULTIMEDIA_PADS {
            if detected.pads.len() == MAX_PADS {
                break;
            }
            let Some(caps) = api.joy_caps(id) else {
                continue;
            };
            let product = make_product(caps.wMid, caps.wPid);
            let is_connected = api.joy_position(id).is_some();
            if is_connected && !is_excluded(Some(product), &[]) {
                detected.pads.push(Rc::new(Pad::new(Driver::Multimedia {
                    api: Rc::clone(api),
                    id,
                    caps: caps.wCaps,
                    buttons: caps.wNumButtons as usize,
                    product,
                })));
            }
        }
        return Ok(detected);
    }

    let direct_input = api.direct_input()?;
    for info in enumerate(&direct_input).map_err(InputError::from)? {
        if detected.pads.len() == MAX_PADS {
            break;
        }
        let names = [text(&info.tszInstanceName), text(&info.tszProductName)];
        if is_excluded(product_of(&info.guidProduct), &names) {
            continue;
        }
        match DirectPad::new(&direct_input, &info, window, config.use_vibration) {
            Ok(pad) => {
                let pad = Pad::new(Driver::DirectInput(Box::new(pad)));
                detected.pads.push(Rc::new(pad));
            }
            // 1台の失敗で、ほかの装置まで使えなくしない。
            Err(error) => {
                let message = format!("ジョイパッド`{}`を準備できませんでした: {error}", names[1]);
                detected.failures.push(message);
            }
        }
    }
    Ok(detected)
}

/// 接続されている、DirectInputのゲーム用の装置を返す。
fn enumerate(direct_input: &IDirectInput8W) -> Result<Vec<DIDEVICEINSTANCEW>, OsError> {
    unsafe extern "system" fn add(
        info: *mut DIDEVICEINSTANCEW,
        list: *mut std::ffi::c_void,
    ) -> BOOL {
        // SAFETY: `info`は、OSが渡す有効な値である。`list`は、`enumerate`の`list`を指し、呼び出しの間は
        // ほかから使わない。
        unsafe {
            let list = &*list.cast::<RefCell<Vec<DIDEVICEINSTANCEW>>>();
            list.borrow_mut().push(*info);
        }
        BOOL(DIENUM_CONTINUE as i32)
    }

    let list = RefCell::new(Vec::new());
    let context = (&raw const list).cast_mut().cast();
    // SAFETY: `add`は、`EnumDevices`が戻るまでの間だけ呼ばれ、`context`はその間有効である。
    unsafe {
        direct_input.EnumDevices(
            DI8DEVCLASS_GAMECTRL,
            Some(add),
            context,
            DIEDFL_ATTACHEDONLY,
        )
    }
    .os("IDirectInput8::EnumDevices")?;
    Ok(list.into_inner())
}

/// 終端までの文字列を返す。
pub(super) fn text(units: &[u16]) -> String {
    let end = units.iter().position(|unit| *unit == 0);
    String::from_utf16_lossy(&units[..end.unwrap_or(units.len())])
}

fn make_product(vendor: u16, product: u16) -> u32 {
    u32::from(vendor) | u32::from(product) << 16
}

/// DirectInputの製品のGUIDから、番号を得る。番号から作ったGUIDは、最初の部分のほかが決まっている。
fn product_of(guid: &GUID) -> Option<u32> {
    let pidvid = GUID::from_values(guid.data1, 0, 0, *b"\0\0PIDVID");
    (*guid == pidvid).then_some(guid.data1)
}

/// XInputに対応する装置の名前か。原典と同じ条件。
fn is_xbox_name(name: &str) -> bool {
    let name = name.to_uppercase();
    name.contains("XBOX 360 FOR WINDOWS") || name.contains("XBOX ONE FOR WINDOWS")
}

/// Raw Inputでの名前が、XInputに対応する装置のものなら、番号を返す。
///
/// 名前は`\\?\HID#VID_045E&PID_028E&IG_00#…`の形で、Bluetoothの装置では`…_VID&0002045e_PID&02e0…&ig_00…`になる。
fn xinput_product(name: &str) -> Option<u32> {
    let name = name.to_uppercase();
    if !name.contains("IG_") {
        return None;
    }
    let number = |key: &str| {
        let value = name.split_once(key)?.1.get(1..)?;
        let end = value.find(|ch: char| !ch.is_ascii_hexdigit());
        let digits = &value[..end.unwrap_or(value.len())];
        // Bluetoothでは、番号の種類を表す桁が前に付く。
        let digits = &digits[digits.len().checked_sub(4)?..];
        u16::from_str_radix(digits, 16).ok()
    };
    Some(make_product(number("VID")?, number("PID")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    // 期待値は、原典の`C_ODFDIJOYSTICK`と`C_DFDIJOYSTICK`の値。
    #[test]
    fn 原典と同じデータ形式を使う() {
        let format = joystick_format();
        assert_eq!(format.len(), 44);
        assert_eq!(size_of::<DIJOYSTATE>(), 80);
        assert_eq!(DIDF_ABSAXIS, 1);
        for (index, object) in format.iter().enumerate() {
            let expected = match index {
                0..8 => (index * 4, 0x80FF_FF03, 0x100),
                8..12 => (index * 4, 0x80FF_FF10, 0),
                _ => (48 + index - 12, 0x80FF_FF0C, 0),
            };
            let actual = (object.dwOfs as usize, object.dwType, object.dwFlags);
            assert_eq!(actual, expected, "{index}");
        }
        let guids = [
            GUID_XAxis,
            GUID_YAxis,
            GUID_ZAxis,
            GUID_RxAxis,
            GUID_RyAxis,
            GUID_RzAxis,
            GUID_Slider,
            GUID_Slider,
            GUID_POV,
            GUID_POV,
            GUID_POV,
            GUID_POV,
        ];
        for (object, guid) in format.iter().zip(guids) {
            // SAFETY: それぞれ、GUIDの定数を指す。
            assert_eq!(unsafe { *object.pguid }, guid);
        }
        assert!(format[12..].iter().all(|object| object.pguid.is_null()));
    }

    #[test]
    fn xinputの装置を名前で見分ける() {
        for (name, expected) in [
            (
                r"\\?\HID#VID_045E&PID_028E&IG_00#8&1&0&0000#{4d1e55b2}",
                Some(0x028E_045E),
            ),
            (r"\\?\hid#vid_0f0d&pid_00c1&ig_00#7&2", Some(0x00C1_0F0D)),
            (
                r"\\?\HID#{00001812-0000-1000-8000-00805f9b34fb}&Dev&VID_045e&PID_0b13&REV_0509&IG_00#9",
                Some(0x0B13_045E),
            ),
            (
                r"\\?\HID#{00001124-0000-1000-8000-00805f9b34fb}_VID&0002045e_PID&02e0&IG_00#9&1",
                Some(0x02E0_045E),
            ),
            (r"\\?\HID#VID_054C&PID_09CC&MI_03#8&1", None),
            (r"\\?\HID#VID_045E&IG_00#8&1", None),
            (r"\\?\HID#VID_04&PID_028E&IG_00", None),
            (r"IG_VID", None),
            (r"IG_VID_045E&PIDあ028E", None),
            ("", None),
        ] {
            assert_eq!(xinput_product(name), expected, "{name}");
        }
    }

    #[test]
    fn xinputの装置を製品の名前で見分ける() {
        assert!(is_xbox_name("Controller (XBOX 360 For Windows)"));
        assert!(is_xbox_name("controller (Xbox One For Windows)"));
        assert!(!is_xbox_name("Controller (Xbox 360)"));
        assert!(!is_xbox_name("Wireless Controller"));
        assert!(!is_xbox_name(""));
    }

    #[test]
    fn 製品の番号から作ったguidだけを使う() {
        let guid = GUID::from_values(
            0x028E_045E,
            0,
            0,
            [0, 0, 0x50, 0x49, 0x44, 0x56, 0x49, 0x44],
        );
        assert_eq!(product_of(&guid), Some(0x028E_045E));
        let other = GUID { data2: 1, ..guid };
        assert_eq!(product_of(&other), None);
    }

    #[test]
    fn 終端までの文字列にする() {
        assert_eq!(text(&[0x3042, 0x41, 0, 0x42]), "あA");
        assert_eq!(text(&[0x41, 0x42]), "AB");
        assert_eq!(text(&[]), "");
    }
}
