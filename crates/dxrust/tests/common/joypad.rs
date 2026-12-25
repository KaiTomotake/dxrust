//! ジョイパッドの試験で使う、偽の装置。
//!
//! DirectInputの装置は、本物と同じ順序の決まりを確かめる。アクセス権を得てから状態を取得すること、アクセス権が
//! ない間に設定を変えること、占有してから振動させることが当たる。

use std::{
    collections::BTreeMap,
    ffi::c_void,
    rc::Rc,
    sync::{
        Arc,
        Mutex,
        MutexGuard,
        PoisonError,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

use dxrust::{
    Dx,
    DxBuilder,
    Error,
    InputError,
    testing::{JoypadApi, use_joypad_api},
    windows::{
        Win32::{
            Devices::HumanInterfaceDevice::{
                DIACTIONFORMATW,
                DICONFIGUREDEVICESPARAMSW,
                DICONSTANTFORCE,
                DIDATAFORMAT,
                DIDEVCAPS,
                DIDEVICEIMAGEINFOHEADERW,
                DIDEVICEINSTANCEW,
                DIDEVICEOBJECTDATA,
                DIDEVICEOBJECTINSTANCEW,
                DIEFFECT,
                DIEFFECTINFOW,
                DIEFFESCAPE,
                DIERR_INPUTLOST,
                DIERR_NOTACQUIRED,
                DIERR_NOTEXCLUSIVEACQUIRED,
                DIERR_OBJECTNOTFOUND,
                DIERR_OTHERAPPHASPRIO,
                DIFILEEFFECT,
                DIJOYSTATE,
                DIPERIODIC,
                DIPROPDWORD,
                DIPROPHEADER,
                DIPROPRANGE,
                GUID_ConstantForce,
                GUID_Sine,
                IDirectInput8W,
                IDirectInput8W_Impl,
                IDirectInputDevice8W,
                IDirectInputDevice8W_Impl,
                IDirectInputEffect,
                IDirectInputEffect_Impl,
                LPDICONFIGUREDEVICESCALLBACK,
                LPDIENUMCREATEDEFFECTOBJECTSCALLBACK,
                LPDIENUMDEVICEOBJECTSCALLBACKW,
                LPDIENUMDEVICESBYSEMANTICSCBW,
                LPDIENUMDEVICESCALLBACKW,
                LPDIENUMEFFECTSCALLBACKW,
                LPDIENUMEFFECTSINFILECALLBACK,
            },
            Foundation::{
                E_FAIL,
                E_NOTIMPL,
                ERROR_DEVICE_NOT_CONNECTED,
                HANDLE,
                HINSTANCE,
                HWND,
                WPARAM,
            },
            Media::Multimedia::{JOYCAPSW, JOYINFOEX},
            UI::{
                Input::XboxController::{
                    XINPUT_GAMEPAD,
                    XINPUT_GAMEPAD_BUTTON_FLAGS,
                    XINPUT_VIBRATION,
                },
                WindowsAndMessaging::{IsWindow, SendMessageW, WM_DEVICECHANGE},
            },
        },
        core::{GUID, HRESULT, IUnknown, OutRef, PCWSTR, Ref, Result, implement},
    },
};

/// ほかのアプリと共有し、前面になくても使う設定。
pub const SHARED: u32 = 2 | 8;
/// 前面にある間だけ占有する設定。
pub const EXCLUSIVE: u32 = 1 | 4;

/// アクセス権がある間に、設定を変えようとしたことを表す。
const DIERR_ACQUIRED: HRESULT = HRESULT(0x8007_00AA_u32 as i32);

/// 装置に起きたこと。モーターは、0が左、1が右。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// 指定した強さ(0から10000)で始めた。
    Play(usize, u32),
    Stop(usize),
    Unload(usize),
    /// 協調レベルを変えた。
    Level(u32),
    /// 装置が解放された。
    Released,
}

/// 値を複製しても、同じ中身を指す。
pub struct Shared<T>(Arc<Mutex<T>>);

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Shared<T> {
    fn new(value: T) -> Self {
        Self(Arc::new(Mutex::new(value)))
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// XInputの装置。
#[derive(Default)]
pub struct XInputDevice {
    pub state: XINPUT_GAMEPAD,
    /// 状態を取得したときに返す失敗。
    pub error: Option<HRESULT>,
    /// 状態を取得した回数。
    pub reads: usize,
    /// 設定された、左と右のモーターの速さ。
    pub speeds: Vec<(u16, u16)>,
    /// 振動を設定したときに返す失敗。
    pub vibration_error: Option<HRESULT>,
}

/// DirectInputの装置。
pub struct DirectDevice {
    pub info: DIDEVICEINSTANCEW,
    pub state: DIJOYSTATE,
    pub buttons: u32,
    /// 6つの軸があるか。
    pub axes: [bool; 6],
    /// 左と右のモーターがあるか。
    pub motors: [bool; 2],
    pub force_feedback: bool,
    /// 状態を取得するときに返す失敗。
    pub read_error: Option<HRESULT>,
    /// 装置を作るときに返す失敗。
    pub create_error: Option<HRESULT>,
    /// ほかのアプリが占有しているか。
    pub occupied: bool,
    pub events: Vec<Event>,
    pub playing: [bool; 2],
    pub level: u32,
    /// 協調レベルを変えるときに、装置の構成が変わったことを1回だけ知らせるか。
    pub notifies: bool,
    /// 振動を止めるときと強さを変えるときに返す失敗。
    pub vibration_error: Option<HRESULT>,
    /// 再生の状態を調べた回数。
    pub status_count: usize,
    acquired: bool,
    /// `Poll`で読み取った状態。
    polled: DIJOYSTATE,
    /// 範囲と、無効な範囲を設定したか。
    ranges: [bool; 6],
    dead_zones: [bool; 6],
}

impl DirectDevice {
    /// ほかのアプリが占有して、アクセス権を失う。
    pub fn lose(&mut self) {
        self.occupied = true;
        self.acquired = false;
        self.playing = [false; 2];
    }

    /// 起きたことを取り出す。
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
}

/// 偽のOSの状態。
#[derive(Default)]
pub struct World {
    pub xinput: [Option<XInputDevice>; 4],
    pub direct: Vec<Shared<DirectDevice>>,
    /// `None`は、番号はあるが、接続されていないことを表す。
    pub multimedia: BTreeMap<u32, (JOYCAPSW, Option<JOYINFOEX>)>,
    /// Raw Inputでの名前。`None`なら、一覧の取得に失敗する。
    pub names: Option<Vec<String>>,
    /// DirectInputを作れるか。
    pub direct_input_fails: bool,
    /// 装置の一覧の取得で返す失敗。
    pub enumerate_error: Option<HRESULT>,
    /// DirectInputを作った回数。
    pub direct_input_count: usize,
}

/// 偽の装置の一覧。
pub type Joypads = Shared<World>;

/// `name`の終わりに終端を付けて、固定長の配列に入れる。
pub fn wide<const N: usize>(name: &str) -> [u16; N] {
    let mut buffer = [0; N];
    for (target, unit) in buffer.iter_mut().zip(name.encode_utf16()) {
        *target = unit;
    }
    buffer
}

/// 製品の番号とベンダーの番号から作る、DirectInputの製品のGUID。
pub fn product_guid(product: u32) -> GUID {
    GUID::from_values(product, 0, 0, *b"\0\0PIDVID")
}

/// ボタンだけを押した、XInputの状態。`bits`は`XINPUT_GAMEPAD_…`の組み合わせ。
pub fn buttons(bits: u16) -> XINPUT_GAMEPAD {
    XINPUT_GAMEPAD {
        wButtons: XINPUT_GAMEPAD_BUTTON_FLAGS(bits),
        ..Default::default()
    }
}

/// 中央の状態の、DirectInputの値。
pub fn neutral() -> DIJOYSTATE {
    DIJOYSTATE {
        rgdwPOV: [u32::MAX; 4],
        ..Default::default()
    }
}

impl Joypads {
    /// 装置がない状態を作り、このスレッドで次に初期化するときから使う。
    pub fn install() -> Self {
        let joypads = Self::new(World {
            names: Some(Vec::new()),
            ..Default::default()
        });
        use_joypad_api(Rc::new(joypads.clone()));
        joypads
    }

    /// `slot`番目のXInputの装置をつなぐ。
    pub fn plug_xinput(&self, slot: usize) {
        self.lock().xinput[slot] = Some(XInputDevice::default());
    }

    pub fn set_xinput(&self, slot: usize, state: XINPUT_GAMEPAD) {
        self.lock().xinput[slot].as_mut().unwrap().state = state;
    }

    /// 設定された速さを取り出す。
    pub fn take_speeds(&self, slot: usize) -> Vec<(u16, u16)> {
        let mut world = self.lock();
        std::mem::take(&mut world.xinput[slot].as_mut().unwrap().speeds)
    }

    /// すべての軸があり、振動しないDirectInputの装置をつなぐ。
    pub fn plug_direct(&self, product: u32) -> Shared<DirectDevice> {
        let mut world = self.lock();
        let number = world.direct.len() as u32;
        let device = Shared::new(DirectDevice {
            info: DIDEVICEINSTANCEW {
                dwSize: size_of::<DIDEVICEINSTANCEW>() as u32,
                guidInstance: GUID::from_u128(0x1000 + u128::from(number)),
                guidProduct: product_guid(product),
                tszInstanceName: wide(&format!("装置{number}")),
                tszProductName: wide(&format!("製品{number}")),
                ..Default::default()
            },
            state: neutral(),
            polled: neutral(),
            buttons: 12,
            axes: [true; 6],
            motors: [true; 2],
            force_feedback: false,
            read_error: None,
            create_error: None,
            occupied: false,
            events: Vec::new(),
            playing: [false; 2],
            level: 0,
            acquired: false,
            ranges: [false; 6],
            dead_zones: [false; 6],
            notifies: false,
            vibration_error: None,
            status_count: 0,
        });
        world.direct.push(device.clone());
        device
    }

    /// 振動するDirectInputの装置をつなぐ。
    pub fn plug_force_feedback(&self) -> Shared<DirectDevice> {
        let device = self.plug_direct(0x1234_5678);
        device.lock().force_feedback = true;
        device
    }
}

impl JoypadApi for Joypads {
    fn direct_input(&self) -> std::result::Result<IDirectInput8W, Error> {
        let mut world = self.lock();
        world.direct_input_count += 1;
        if world.direct_input_fails {
            // 種類を見分けるだけで、値に意味はない。
            return Err(InputError::CharBufferFull.into());
        }
        Ok(FakeDirectInput(self.clone()).into())
    }

    fn xinput_state(&self, index: u32) -> Result<XINPUT_GAMEPAD> {
        let mut world = self.lock();
        let device = world.xinput[index as usize].as_mut();
        let device = device.ok_or(ERROR_DEVICE_NOT_CONNECTED)?;
        device.reads += 1;
        match device.error {
            Some(error) => Err(error.into()),
            None => Ok(device.state),
        }
    }

    fn set_xinput_vibration(&self, index: u32, vibration: XINPUT_VIBRATION) -> Result<()> {
        let mut world = self.lock();
        let device = world.xinput[index as usize].as_mut();
        let device = device.ok_or(ERROR_DEVICE_NOT_CONNECTED)?;
        let speeds = (vibration.wLeftMotorSpeed, vibration.wRightMotorSpeed);
        device.speeds.push(speeds);
        device
            .vibration_error
            .map_or(Ok(()), |error| Err(error.into()))
    }

    fn joy_caps(&self, id: u32) -> Option<JOYCAPSW> {
        assert!(id < 16);
        self.lock().multimedia.get(&id).map(|(caps, _)| *caps)
    }

    fn joy_position(&self, id: u32) -> Option<JOYINFOEX> {
        self.lock().multimedia.get(&id)?.1
    }

    fn raw_input_names(&self) -> std::result::Result<Vec<String>, Error> {
        self.lock()
            .names
            .clone()
            .ok_or_else(|| InputError::CharBufferFull.into())
    }
}

#[implement(IDirectInput8W)]
struct FakeDirectInput(Joypads);

impl IDirectInput8W_Impl for FakeDirectInput_Impl {
    fn CreateDevice(
        &self,
        id: *const GUID,
        output: OutRef<IDirectInputDevice8W>,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        // SAFETY: 呼び出し側は、有効なGUIDを渡す。
        let id = unsafe { *id };
        let devices = self.0.lock().direct.clone();
        let device = devices
            .into_iter()
            .find(|device| device.lock().info.guidInstance == id)
            .ok_or(E_FAIL)?;
        if let Some(error) = device.lock().create_error {
            return Err(error.into());
        }
        let window = AtomicUsize::default();
        output.write(Some(FakeDevice { device, window }.into()))
    }

    fn EnumDevices(
        &self,
        class: u32,
        callback: LPDIENUMDEVICESCALLBACKW,
        context: *mut c_void,
        flags: u32,
    ) -> Result<()> {
        // DI8DEVCLASS_GAMECTRLとDIEDFL_ATTACHEDONLY
        assert_eq!((class, flags), (4, 1));
        let world = self.0.lock();
        if let Some(error) = world.enumerate_error {
            return Err(error.into());
        }
        for device in &world.direct {
            let mut info = device.lock().info;
            // SAFETY: `info`は有効で、`context`は受け取ったままの値である。
            if !unsafe { callback.unwrap()(&mut info, context) }.as_bool() {
                break;
            }
        }
        Ok(())
    }

    fn GetDeviceStatus(&self, _: *const GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn RunControlPanel(&self, _: HWND, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Initialize(&self, _: HINSTANCE, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn FindDevice(&self, _: *const GUID, _: &PCWSTR, _: *mut GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn EnumDevicesBySemantics(
        &self,
        _: &PCWSTR,
        _: *mut DIACTIONFORMATW,
        _: LPDIENUMDEVICESBYSEMANTICSCBW,
        _: *mut c_void,
        _: u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn ConfigureDevices(
        &self,
        _: LPDICONFIGUREDEVICESCALLBACK,
        _: *mut DICONFIGUREDEVICESPARAMSW,
        _: u32,
        _: *mut c_void,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IDirectInputDevice8W)]
struct FakeDevice {
    device: Shared<DirectDevice>,
    /// 協調レベルを設定したウィンドウの番号。設定していなければ0。
    window: AtomicUsize,
}

impl Drop for FakeDevice {
    fn drop(&mut self) {
        let mut device = self.device.lock();
        assert!(!device.acquired, "アクセス権を残したまま、装置を手放した");
        let window = HWND(self.window.load(Relaxed) as *mut _);
        // SAFETY: 前提条件はない。
        let is_window = unsafe { IsWindow(Some(window)) }.as_bool();
        assert!(
            window.is_invalid() || is_window,
            "ウィンドウがなくなってから、装置を手放した"
        );
        device.events.push(Event::Released);
    }
}

impl IDirectInputDevice8W_Impl for FakeDevice_Impl {
    fn GetCapabilities(&self, caps: *mut DIDEVCAPS) -> Result<()> {
        // SAFETY: 呼び出し側は、書き込み可能な構造体を渡す。
        let caps = unsafe { &mut *caps };
        assert_eq!(caps.dwSize as usize, size_of::<DIDEVCAPS>());
        let device = self.device.lock();
        caps.dwButtons = device.buttons;
        caps.dwFlags = 1 | if device.force_feedback { 0x100 } else { 0 };
        Ok(())
    }

    fn EnumObjects(&self, _: LPDIENUMDEVICEOBJECTSCALLBACKW, _: *mut c_void, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetProperty(&self, _: *const GUID, _: *mut DIPROPHEADER) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetProperty(&self, kind: *const GUID, header: *mut DIPROPHEADER) -> Result<()> {
        // SAFETY: 呼び出し側は、有効な構造体を渡す。
        let DIPROPHEADER {
            dwSize: size,
            dwHeaderSize: header_size,
            dwObj: offset,
            dwHow: how,
        } = unsafe { *header };
        // DIPH_BYOFFSET
        assert_eq!((header_size, how), (16, 1));
        let mut device = self.device.lock();
        if device.acquired {
            return Err(DIERR_ACQUIRED.into());
        }
        let axis = offset as usize / 4;
        if !device.axes[axis] {
            return Err(DIERR_OBJECTNOTFOUND.into());
        }
        match kind.addr() {
            // DIPROP_RANGE
            4 => {
                assert_eq!(size as usize, size_of::<DIPROPRANGE>());
                // SAFETY: 大きさから、`DIPROPRANGE`の全体を指すと分かる。
                let range = unsafe { *header.cast::<DIPROPRANGE>() };
                assert_eq!((range.lMin, range.lMax), (-32767, 32767));
                device.ranges[axis] = true;
            }
            // DIPROP_DEADZONE
            5 => {
                assert_eq!(size as usize, size_of::<DIPROPDWORD>());
                // SAFETY: 大きさから、`DIPROPDWORD`の全体を指すと分かる。
                assert_eq!(unsafe { *header.cast::<DIPROPDWORD>() }.dwData, 0);
                device.dead_zones[axis] = true;
            }
            kind => panic!("{kind}は、使わない種類"),
        }
        Ok(())
    }

    fn Acquire(&self) -> Result<()> {
        let mut device = self.device.lock();
        if device.occupied && device.level == EXCLUSIVE {
            return Err(HRESULT(DIERR_OTHERAPPHASPRIO).into());
        }
        if device.read_error == Some(DIERR_INPUTLOST) {
            return Err(DIERR_INPUTLOST.into());
        }
        device.acquired = true;
        Ok(())
    }

    fn Unacquire(&self) -> Result<()> {
        let mut device = self.device.lock();
        device.acquired = false;
        device.playing = [false; 2];
        Ok(())
    }

    fn GetDeviceState(&self, size: u32, output: *mut c_void) -> Result<()> {
        assert_eq!(size as usize, size_of::<DIJOYSTATE>());
        let device = self.device.lock();
        if !device.acquired {
            return Err(DIERR_NOTACQUIRED.into());
        }
        if let Some(error) = device.read_error {
            return Err(error.into());
        }
        // SAFETY: 呼び出し側は、`size`バイトの書き込み可能な領域を渡す。
        unsafe { output.cast::<DIJOYSTATE>().write(device.polled) };
        Ok(())
    }

    fn GetDeviceData(&self, _: u32, _: *mut DIDEVICEOBJECTDATA, _: *mut u32, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetDataFormat(&self, format: *mut DIDATAFORMAT) -> Result<()> {
        // SAFETY: 呼び出し側は、有効な構造体を渡す。
        let format = unsafe { &*format };
        assert_eq!(
            (format.dwDataSize, format.dwNumObjs, format.dwFlags),
            (80, 44, 1)
        );
        Ok(())
    }

    fn SetEventNotification(&self, _: HANDLE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetCooperativeLevel(&self, window: HWND, level: u32) -> Result<()> {
        assert!(!window.is_invalid());
        self.window.store(window.0 as usize, Relaxed);
        if std::mem::take(&mut self.device.lock().notifies) {
            // DBT_DEVNODES_CHANGED
            // SAFETY: ポインターを含まないメッセージだけを送る。
            unsafe { SendMessageW(window, WM_DEVICECHANGE, Some(WPARAM(7)), None) };
        }
        let mut device = self.device.lock();
        if device.acquired {
            return Err(DIERR_ACQUIRED.into());
        }
        device.level = level;
        device.events.push(Event::Level(level));
        Ok(())
    }

    fn GetObjectInfo(&self, _: *mut DIDEVICEOBJECTINSTANCEW, _: u32, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetDeviceInfo(&self, _: *mut DIDEVICEINSTANCEW) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn RunControlPanel(&self, _: HWND, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Initialize(&self, _: HINSTANCE, _: u32, _: *const GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn CreateEffect(
        &self,
        id: *const GUID,
        parameters: *mut DIEFFECT,
        output: OutRef<IDirectInputEffect>,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        // SAFETY: 呼び出し側は、有効な値を渡す。
        let (id, parameters) = unsafe { (*id, &*parameters) };
        let motor = usize::from(id != GUID_ConstantForce);
        assert!(motor == 0 || id == GUID_Sine);
        assert_eq!(
            (parameters.dwDuration, parameters.dwGain, parameters.cAxes),
            (u32::MAX, 10000, 2)
        );
        assert_eq!(parameters.dwTriggerButton, u32::MAX);
        // SAFETY: どちらも、2つの値を指す。
        unsafe {
            assert_eq!(*parameters.rgdwAxes.cast::<[u32; 2]>(), [0, 4]);
            assert_eq!(*parameters.rglDirection.cast::<[i32; 2]>(), [0, 0]);
        }
        assert_eq!(magnitude(motor, parameters), 10000);
        assert!(self.device.lock().force_feedback);
        if !self.device.lock().motors[motor] {
            return Err(DIERR_OBJECTNOTFOUND.into());
        }
        let effect = FakeEffect {
            device: self.device.clone(),
            motor,
        };
        output.write(Some(effect.into()))
    }

    fn EnumEffects(&self, _: LPDIENUMEFFECTSCALLBACKW, _: *mut c_void, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetEffectInfo(&self, _: *mut DIEFFECTINFOW, _: *const GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetForceFeedbackState(&self, _: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SendForceFeedbackCommand(&self, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn EnumCreatedEffectObjects(
        &self,
        _: LPDIENUMCREATEDEFFECTOBJECTSCALLBACK,
        _: *mut c_void,
        _: u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Escape(&self, _: *mut DIEFFESCAPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    /// 装置の状態を読み取る。範囲か、無効な範囲を設定していない軸は、既定の範囲の中央の値になる。
    fn Poll(&self) -> Result<()> {
        let mut device = self.device.lock();
        let mut state = device.state;
        let axes = [
            &mut state.lX,
            &mut state.lY,
            &mut state.lZ,
            &mut state.lRx,
            &mut state.lRy,
            &mut state.lRz,
        ];
        for (axis, value) in axes.into_iter().enumerate() {
            if !(device.ranges[axis] && device.dead_zones[axis]) {
                *value = 32767;
            }
        }
        device.polled = state;
        Ok(())
    }

    fn SendDeviceData(
        &self,
        _: u32,
        _: *mut DIDEVICEOBJECTDATA,
        _: *mut u32,
        _: u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn EnumEffectsInFile(
        &self,
        _: &PCWSTR,
        _: LPDIENUMEFFECTSINFILECALLBACK,
        _: *mut c_void,
        _: u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn WriteEffectToFile(&self, _: &PCWSTR, _: u32, _: *mut DIFILEEFFECT, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn BuildActionMap(&self, _: *mut DIACTIONFORMATW, _: &PCWSTR, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetActionMap(&self, _: *mut DIACTIONFORMATW, _: &PCWSTR, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetImageInfo(&self, _: *mut DIDEVICEIMAGEINFOHEADERW) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

/// 効果の種類に合った構造体から、強さを得る。
fn magnitude(motor: usize, parameters: &DIEFFECT) -> u32 {
    // DIEFF_OBJECTOFFSETSと、DIEFF_CARTESIANかDIEFF_POLAR
    assert_eq!(parameters.dwFlags, 0x02 | [0x10, 0x20][motor]);
    let size = parameters.cbTypeSpecificParams as usize;
    if motor == 0 {
        assert_eq!(size, size_of::<DICONSTANTFORCE>());
        // SAFETY: 大きさから、`DICONSTANTFORCE`を指すと分かる。
        let force = unsafe { *parameters.lpvTypeSpecificParams.cast::<DICONSTANTFORCE>() };
        force.lMagnitude as u32
    } else {
        assert_eq!(size, size_of::<DIPERIODIC>());
        // SAFETY: 大きさから、`DIPERIODIC`を指すと分かる。
        let periodic = unsafe { *parameters.lpvTypeSpecificParams.cast::<DIPERIODIC>() };
        assert_eq!(
            (periodic.lOffset, periodic.dwPhase, periodic.dwPeriod),
            (0, 0, 1_500_000)
        );
        periodic.dwMagnitude
    }
}

#[implement(IDirectInputEffect)]
struct FakeEffect {
    device: Shared<DirectDevice>,
    motor: usize,
}

impl IDirectInputEffect_Impl for FakeEffect_Impl {
    fn Initialize(&self, _: HINSTANCE, _: u32, _: *const GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetEffectGuid(&self, _: *mut GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetParameters(&self, _: *mut DIEFFECT, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn SetParameters(&self, parameters: *mut DIEFFECT, flags: u32) -> Result<()> {
        // DIEP_TYPESPECIFICPARAMSとDIEP_START
        assert_eq!(flags, 0x100 | 0x2000_0000);
        // SAFETY: 呼び出し側は、有効な構造体を渡す。
        let parameters = unsafe { &*parameters };
        assert_eq!(parameters.dwSize as usize, size_of::<DIEFFECT>());
        let magnitude = magnitude(self.motor, parameters);
        let mut device = self.device.lock();
        if !device.acquired || device.level != EXCLUSIVE {
            return Err(HRESULT(DIERR_NOTEXCLUSIVEACQUIRED).into());
        }
        if let Some(error) = device.vibration_error {
            return Err(error.into());
        }
        device.playing[self.motor] = true;
        device.events.push(Event::Play(self.motor, magnitude));
        Ok(())
    }

    fn Start(&self, _: u32, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Stop(&self) -> Result<()> {
        let mut device = self.device.lock();
        device.events.push(Event::Stop(self.motor));
        if let Some(error) = device.vibration_error {
            return Err(error.into());
        }
        device.playing[self.motor] = false;
        Ok(())
    }

    fn GetEffectStatus(&self, status: *mut u32) -> Result<()> {
        let mut device = self.device.lock();
        device.status_count += 1;
        let playing = device.playing[self.motor];
        // SAFETY: 呼び出し側は、書き込み可能な領域を渡す。
        unsafe { status.write(playing.into()) };
        Ok(())
    }

    fn Download(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Unload(&self) -> Result<()> {
        self.device.lock().events.push(Event::Unload(self.motor));
        Ok(())
    }

    fn Escape(&self, _: *mut DIEFFESCAPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

/// `builder`で初期化し、状態を1回取得する。
pub fn start(builder: DxBuilder) -> Dx {
    let dx = builder.init().unwrap();
    assert!(dx.process_message().unwrap());
    dx
}
