//! DirectInputによる、キーボードとマウスの状態の取得。

use std::{mem::offset_of, ptr::null, rc::Rc};

use windows::{
    Win32::{
        Devices::HumanInterfaceDevice::{
            CLSID_DirectInput8,
            DIDATAFORMAT,
            DIDF_RELAXIS,
            DIERR_INPUTLOST,
            DIERR_NOTACQUIRED,
            DIERR_OTHERAPPHASPRIO,
            DIERR_UNPLUGGED,
            DIMOUSESTATE2,
            DIOBJECTDATAFORMAT,
            DIRECTINPUT_VERSION,
            DISCL_BACKGROUND,
            DISCL_EXCLUSIVE,
            DISCL_FOREGROUND,
            DISCL_NONEXCLUSIVE,
            GUID_Key,
            GUID_SysKeyboard,
            GUID_SysMouse,
            GUID_XAxis,
            GUID_YAxis,
            GUID_ZAxis,
            IDirectInput8W,
            IDirectInputDevice8W,
        },
        Foundation::HWND,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    },
    core::{GUID, HRESULT},
};

use crate::{
    Dx,
    Error,
    InputError,
    app::Inner,
    error::{OsError, OsResultExt as _, required},
    window::instance,
};

/// ない場合も失敗にしないことを表す、`dwType`の値。`windows`クレートに定義がない。
pub(super) const DIDFT_OPTIONAL: u32 = 0x8000_0000;
pub(super) const DIDFT_AXIS: u32 = 0x3;
pub(super) const DIDFT_BUTTON: u32 = 0xC;
pub(super) const DIDFT_ANYINSTANCE: u32 = 0x00FF_FF00;

/// 装置の状態を、まだ得られないことを表す。`windows`クレートでは、URLの処理の定数としてだけ定義されている。
const E_PENDING: HRESULT = HRESULT(0x8000_000A_u32 as i32);

/// DirectInputのマウスを、非アクティブの間も使うかを表します。[`Dx::set_direct_input_mouse_mode`]に渡します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DirectInputMouseMode {
    /// ウィンドウがアクティブな間だけ使います。DxLibの0に当たります。
    #[default]
    ActiveOnly,
    /// 非アクティブの間も使います。DxLibの1に当たります。
    Always,
}

/// どの装置にDirectInputを使うか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct DirectInputConfig {
    pub(super) enabled: bool,
    pub(super) exclude_keyboard: bool,
    pub(super) exclusive_keyboard: bool,
}

/// DirectInputで使う装置。使わない装置は`None`。
#[derive(Clone, Default)]
pub(super) struct DirectInput {
    keyboard: Option<Rc<Device>>,
    mouse: Option<Rc<Device>>,
}

impl DirectInput {
    fn new(window: HWND, config: DirectInputConfig) -> Result<Self, Error> {
        if !config.enabled {
            return Ok(Self::default());
        }
        let direct_input = create_direct_input()?;
        let keyboard = if config.exclude_keyboard {
            None
        } else {
            let mut format = keyboard_format();
            let device = Device::new::<[u8; 256]>(
                &direct_input,
                &GUID_SysKeyboard,
                &mut format,
                window,
                cooperative_level(config.exclusive_keyboard),
            );
            Some(Rc::new(device.map_err(InputError::from)?))
        };
        let mut format = mouse_format();
        let mouse = Device::new::<DIMOUSESTATE2>(
            &direct_input,
            &GUID_SysMouse,
            &mut format,
            window,
            cooperative_level(false),
        );
        Ok(Self {
            keyboard,
            mouse: Some(Rc::new(mouse.map_err(InputError::from)?)),
        })
    }

    pub(super) fn uses_mouse(&self) -> bool {
        self.mouse.is_some()
    }

    /// キーボードにDirectInputを使うなら、キーの状態を返す。
    pub(super) fn keyboard(&self) -> Result<Option<[u8; 256]>, OsError> {
        let Some(device) = &self.keyboard else {
            return Ok(None);
        };
        let mut state = [0; 256];
        // SAFETY: `[u8; 256]`は、`keyboard_format`で設定した形式と一致し、どのビット列も有効である。
        unsafe { device.read(&mut state) }?;
        Ok(Some(state))
    }

    /// マウスにDirectInputを使うなら、前に取得してからの移動量と、ボタンの状態を返す。
    pub(super) fn mouse(&self) -> Result<Option<DIMOUSESTATE2>, OsError> {
        let Some(device) = &self.mouse else {
            return Ok(None);
        };
        let mut state = DIMOUSESTATE2::default();
        // SAFETY: `DIMOUSESTATE2`は、`mouse_format`で設定した形式と一致し、どのビット列も有効である。
        unsafe { device.read(&mut state) }?;
        Ok(Some(state))
    }
}

/// DirectInputを作る。
pub(super) fn create_direct_input() -> Result<IDirectInput8W, Error> {
    let instance = instance()?;
    // SAFETY: 入力の準備は、`Inner`がCOMを初期化した後に、同じスレッドでだけ行う。`Inner`は、入力の装置を
    // すべて手放してから、COMを終了する。
    let direct_input: IDirectInput8W =
        unsafe { CoCreateInstance(&CLSID_DirectInput8, None, CLSCTX_INPROC_SERVER) }
            .os("DirectInputの作成")
            .map_err(InputError::from)?;
    // SAFETY: `instance`は、この実行ファイルのハンドルである。
    unsafe { direct_input.Initialize(instance, DIRECTINPUT_VERSION) }
        .os("IDirectInput8::Initialize")
        .map_err(InputError::from)?;
    Ok(direct_input)
}

/// 装置を、ほかのアプリと共有する方法を返す。`exclusive`なら、前面にある間だけ占有する。
pub(super) fn cooperative_level(exclusive: bool) -> u32 {
    if exclusive {
        DISCL_EXCLUSIVE | DISCL_FOREGROUND
    } else {
        DISCL_NONEXCLUSIVE | DISCL_BACKGROUND
    }
}

/// 形式を設定した装置。手放すときに、アクセス権も手放す。
pub(super) struct Device(pub(super) IDirectInputDevice8W);

impl Device {
    /// 移動量を取得する装置を作り、アクセス権を得る。`T`は、状態を受け取る型。
    fn new<T>(
        direct_input: &IDirectInput8W,
        id: &GUID,
        objects: &mut [DIOBJECTDATAFORMAT],
        window: HWND,
        level: u32,
    ) -> Result<Self, OsError> {
        let device = Self::create::<T>(direct_input, id, objects, DIDF_RELAXIS)?;
        device.set_cooperative_level(window, level)?;
        // 状態を最初に取得するまでの操作も反映されるように、アクセス権を得ておく。前面にないなどの理由で
        // 得られなければ、状態を取得するときに得る。
        // SAFETY: 形式は設定済みである。
        let _ = unsafe { device.0.Acquire() };
        Ok(device)
    }

    /// 装置を作り、形式を設定する。アクセス権はまだ得ない。`T`は、状態を受け取る型で、`flags`は`DIDF_…`。
    pub(super) fn create<T>(
        direct_input: &IDirectInput8W,
        id: &GUID,
        objects: &mut [DIOBJECTDATAFORMAT],
        flags: u32,
    ) -> Result<Self, OsError> {
        let mut format = DIDATAFORMAT {
            dwSize: size_of::<DIDATAFORMAT>() as u32,
            dwObjSize: size_of::<DIOBJECTDATAFORMAT>() as u32,
            dwFlags: flags,
            dwDataSize: size_of::<T>() as u32,
            dwNumObjs: objects.len() as u32,
            rgodf: objects.as_mut_ptr(),
        };
        let mut device = None;
        // SAFETY: `device`は書き込み可能である。`format`と、それが指す配列は、呼び出しの間有効である。
        let device = unsafe {
            direct_input
                .CreateDevice(id, &mut device, None)
                .os("IDirectInput8::CreateDevice")?;
            let device = required(device, "IDirectInput8::CreateDevice")?;
            device
                .SetDataFormat(&mut format)
                .os("IDirectInputDevice8::SetDataFormat")?;
            device
        };
        Ok(Self(device))
    }

    /// 装置を、ほかのアプリと共有する方法を設定する。アクセス権がない間に呼ぶ。
    pub(super) fn set_cooperative_level(&self, window: HWND, level: u32) -> Result<(), OsError> {
        // SAFETY: 前提条件はない。`window`が正しくなければ、エラーを返す。
        unsafe { self.0.SetCooperativeLevel(window, level) }
            .os("IDirectInputDevice8::SetCooperativeLevel")
    }

    /// 状態を取得する。前面にない、接続が切れたなどの理由で取得できない間は、`state`を変えずに
    /// `false`を返す。
    ///
    /// # Safety
    ///
    /// `T`は、作るときに設定した形式と一致し、どのビット列も有効な型でなければならない。
    pub(super) unsafe fn read<T>(&self, state: &mut T) -> Result<bool, OsError> {
        let size = size_of::<T>() as u32;
        let state = std::ptr::from_mut(state).cast();
        // SAFETY: `state`は、`size`バイトの書き込み可能な領域を指す。
        let mut result = unsafe { self.0.GetDeviceState(size, state) };
        if result.is_err() {
            // SAFETY: 形式は設定済みである。成功した後の`GetDeviceState`の条件は、上と同じである。
            result = unsafe {
                self.0
                    .Acquire()
                    .and_then(|()| self.0.GetDeviceState(size, state))
            };
        }
        match result.os("IDirectInputDevice8::GetDeviceState") {
            Ok(()) => Ok(true),
            Err(error) if is_unavailable(error.code()) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // 失敗するのは、アクセス権がすでにないときだけなので、無視する。
        // SAFETY: アクセス権を手放すだけで、前提条件はない。
        let _ = unsafe { self.0.Unacquire() };
    }
}

/// 前面にない、ほかのアプリが占有している、接続が切れたなど、後で取得できるようになる失敗か。
fn is_unavailable(code: i32) -> bool {
    [
        DIERR_INPUTLOST.0,
        DIERR_NOTACQUIRED.0,
        DIERR_OTHERAPPHASPRIO,
        DIERR_UNPLUGGED,
        E_PENDING.0,
    ]
    .contains(&code)
}

/// 番号が[`KeyInput::code`](super::KeyInput::code)と同じ、256個のキーの形式。
fn keyboard_format() -> Vec<DIOBJECTDATAFORMAT> {
    (0..256)
        .map(|index| DIOBJECTDATAFORMAT {
            pguid: &GUID_Key,
            dwOfs: index,
            dwType: DIDFT_OPTIONAL | DIDFT_BUTTON | index << 8,
            dwFlags: 0,
        })
        .collect()
}

/// `DIMOUSESTATE2`の形式。ホイールと、3番目以降のボタンは、なくてもよい。
fn mouse_format() -> Vec<DIOBJECTDATAFORMAT> {
    let object = |guid: *const GUID, offset: usize, kind: u32| DIOBJECTDATAFORMAT {
        pguid: guid,
        dwOfs: offset as u32,
        dwType: kind | DIDFT_ANYINSTANCE,
        dwFlags: 0,
    };
    let mut objects = vec![
        object(&GUID_XAxis, offset_of!(DIMOUSESTATE2, lX), DIDFT_AXIS),
        object(&GUID_YAxis, offset_of!(DIMOUSESTATE2, lY), DIDFT_AXIS),
        object(
            &GUID_ZAxis,
            offset_of!(DIMOUSESTATE2, lZ),
            DIDFT_AXIS | DIDFT_OPTIONAL,
        ),
    ];
    objects.extend((0..8).map(|index| {
        let optional = if index < 2 { 0 } else { DIDFT_OPTIONAL };
        let offset = offset_of!(DIMOUSESTATE2, rgbButtons) + index;
        object(null(), offset, DIDFT_BUTTON | optional)
    }));
    objects
}

impl Inner {
    /// 設定に合わせて装置を作り直す。失敗したときは、前の装置と設定のままにする。
    pub(super) fn set_up_direct_input(&self, config: DirectInputConfig) -> Result<(), Error> {
        let devices = DirectInput::new(self.window.hwnd()?, config)?;
        self.input.direct_input_config.set(config);
        // 装置を手放す間は、借用を残さない。
        let old = self.input.direct_input.replace(devices);
        // 新しい装置の移動量は、ここから数え始める。
        self.input.is_activation_changed.set(false);
        drop(old);
        Ok(())
    }

    fn change_direct_input(
        &self,
        change: impl FnOnce(&mut DirectInputConfig),
    ) -> Result<(), Error> {
        let old = self.input()?.direct_input_config.get();
        let mut config = old;
        change(&mut config);
        if config == old {
            return Ok(());
        }
        self.set_up_direct_input(config)
    }
}

/// DirectInputの設定の関数です。
impl Dx {
    /// キーボードとマウスにDirectInputを使うかを設定します。`SetUseDirectInputFlag`に当たります。
    ///
    /// 既定値は`false`で、Windowsの標準の機能を使います。DirectInputを使うと、次の点が変わります。
    ///
    /// - キーの状態を、非アクティブの間も取得します。ただし、
    ///   [`DxBuilder::key_exclusive_cooperative_level_flag`](crate::DxBuilder::key_exclusive_cooperative_level_flag)で
    ///   キーボードを占有する設定にしたときは、前面にある間だけです。
    /// - [`KeyInput::Return`](crate::KeyInput::Return)と
    ///   [`KeyInput::NumPadEnter`](crate::KeyInput::NumPadEnter)を区別できます。
    /// - マウスのボタンを8個まで取得できます。
    ///
    /// # Errors
    ///
    /// - 入力を使わない設定のときと、装置を準備できないときは[`Error::Input`]。
    /// - ウィンドウがないときは[`Error::Window`]。
    ///
    /// 失敗したときは、元の設定のままです。
    pub fn set_use_direct_input_flag(&self, use_direct_input: bool) -> Result<(), Error> {
        self.enter()
            .change_direct_input(|config| config.enabled = use_direct_input)
    }

    /// DirectInputを使う設定でも、キーボードには使わないかを設定します。
    /// `SetKeyboardNotDirectInputFlag`に当たります。
    ///
    /// 既定値は`false`です。[`Dx::set_use_direct_input_flag`]で`true`を設定していなければ、効果がありません。
    ///
    /// # Errors
    ///
    /// [`Dx::set_use_direct_input_flag`]と同じです。
    pub fn set_keyboard_not_direct_input_flag(&self, not_use: bool) -> Result<(), Error> {
        self.enter()
            .change_direct_input(|config| config.exclude_keyboard = not_use)
    }

    /// DirectInputのマウスを、非アクティブの間も使うかを設定します。
    /// `SetDirectInputMouseMode`に当たります。
    ///
    /// [`Dx::set_use_direct_input_flag`]で`true`を設定していなければ、効果がありません。
    ///
    /// [`Dx::process_message`]が非アクティブの間に止まっているときに回したホイールは、`Always`なら
    /// 再開した後に加わり、`ActiveOnly`なら加わりません。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn set_direct_input_mouse_mode(&self, mode: DirectInputMouseMode) -> Result<(), Error> {
        self.enter().input()?.mouse_mode.set(mode);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::E_INVALIDARG;

    use super::*;

    // 期待値は、原典の`C_ODFDIKEYBOARD`と`C_ODFDIMOUSE2`の値。
    #[test]
    fn 原典と同じデータ形式を使う() {
        let keyboard = keyboard_format();
        assert_eq!(keyboard.len(), 256);
        for (index, kind) in [
            (0, 0x8000_000C),
            (1, 0x8000_010C),
            (0x9C, 0x8000_9C0C),
            (255, 0x8000_FF0C),
        ] {
            let object = &keyboard[index];
            assert_eq!(
                (object.dwOfs, object.dwType, object.dwFlags),
                (index as u32, kind, 0)
            );
            // SAFETY: `GUID_Key`の定数を指す。
            assert_eq!(unsafe { *object.pguid }, GUID_Key);
        }

        let mouse = mouse_format();
        let values: Vec<_> = mouse
            .iter()
            .map(|object| (object.dwOfs, object.dwType))
            .collect();
        assert_eq!(
            values,
            [
                (0x00, 0x00FF_FF03),
                (0x04, 0x00FF_FF03),
                (0x08, 0x80FF_FF03),
                (0x0C, 0x00FF_FF0C),
                (0x0D, 0x00FF_FF0C),
                (0x0E, 0x80FF_FF0C),
                (0x0F, 0x80FF_FF0C),
                (0x10, 0x80FF_FF0C),
                (0x11, 0x80FF_FF0C),
                (0x12, 0x80FF_FF0C),
                (0x13, 0x80FF_FF0C),
            ]
        );
        assert_eq!(size_of::<DIMOUSESTATE2>(), 20);
        // SAFETY: それぞれ、軸のGUIDの定数を指す。
        let axes = unsafe { [*mouse[0].pguid, *mouse[1].pguid, *mouse[2].pguid] };
        assert_eq!(axes, [GUID_XAxis, GUID_YAxis, GUID_ZAxis]);
        assert!(mouse[3..].iter().all(|object| object.pguid.is_null()));
    }

    // 値は、DirectInputの仕様による。1は占有、2は共有、4は前面だけ、8は背面でも使うことを表す。
    #[test]
    fn 占有するのは前面にある間だけ() {
        assert_eq!(cooperative_level(true), 1 | 4);
        assert_eq!(cooperative_level(false), 2 | 8);
    }

    #[test]
    fn 後で取得できるようになる失敗を見分ける() {
        // DIERR_INPUTLOST、DIERR_NOTACQUIRED、DIERR_OTHERAPPHASPRIO、DIERR_UNPLUGGED、E_PENDING
        for code in [
            0x8007_001E_u32,
            0x8007_000C,
            0x8007_0005,
            0x8004_0209,
            0x8000_000A,
        ] {
            assert!(is_unavailable(code as i32), "{code:#X}");
        }
        assert!(!is_unavailable(E_INVALIDARG.0));
    }
}
