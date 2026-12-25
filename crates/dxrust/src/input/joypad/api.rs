//! ジョイパッドを扱うOSの機能。試験では、偽の装置に置き換える。

use std::sync::OnceLock;

use windows::{
    Win32::{
        Devices::HumanInterfaceDevice::IDirectInput8W,
        Foundation::{ERROR_DEVICE_NOT_CONNECTED, WIN32_ERROR},
        Media::Multimedia::{JOYCAPSW, JOYINFOEX, joyGetDevCapsW, joyGetPosEx},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        UI::Input::{
            GetRawInputDeviceInfoW,
            GetRawInputDeviceList,
            RAWINPUTDEVICELIST,
            RIDI_DEVICENAME,
            XboxController::{XINPUT_GAMEPAD, XINPUT_STATE, XINPUT_VIBRATION},
        },
    },
    core::{Result, s, w},
};

use super::super::direct_input::create_direct_input;
use crate::{Error, InputError, error::OsError};

/// `joyGetPosEx`で、すべての情報を求めることを表す。`windows`クレートに定義がない。
const JOY_RETURNALL: u32 = 0xFF;

/// ジョイパッドを扱うOSの機能。失敗の値は、OSが返すものと同じにする。
pub trait JoypadApi {
    /// DirectInputを作る。
    fn direct_input(&self) -> std::result::Result<IDirectInput8W, Error>;

    /// `XInputGetState`を呼ぶ。`index`は0から3。
    fn xinput_state(&self, index: u32) -> Result<XINPUT_GAMEPAD>;

    /// `XInputSetState`を呼ぶ。
    fn set_xinput_vibration(&self, index: u32, vibration: XINPUT_VIBRATION) -> Result<()>;

    /// `joyGetDevCapsW`を呼ぶ。`id`は0から15。装置がなければ`None`を返す。
    fn joy_caps(&self, id: u32) -> Option<JOYCAPSW>;

    /// `joyGetPosEx`を呼ぶ。装置が接続されていなければ`None`を返す。
    fn joy_position(&self, id: u32) -> Option<JOYINFOEX>;

    /// 入力装置の、Raw Inputでの名前を返す。
    fn raw_input_names(&self) -> std::result::Result<Vec<String>, Error>;
}

/// 実際のOSの機能。
pub(super) struct System;

impl JoypadApi for System {
    fn direct_input(&self) -> std::result::Result<IDirectInput8W, Error> {
        create_direct_input()
    }

    fn xinput_state(&self, index: u32) -> Result<XINPUT_GAMEPAD> {
        let mut state = XINPUT_STATE::default();
        let functions = XInput::get().ok_or(ERROR_DEVICE_NOT_CONNECTED)?;
        // SAFETY: `state`は書き込み可能である。
        WIN32_ERROR(unsafe { (functions.get_state)(index, &mut state) }).ok()?;
        Ok(state.Gamepad)
    }

    fn set_xinput_vibration(&self, index: u32, vibration: XINPUT_VIBRATION) -> Result<()> {
        let functions = XInput::get().ok_or(ERROR_DEVICE_NOT_CONNECTED)?;
        // SAFETY: `vibration`は、呼び出しの間有効である。
        WIN32_ERROR(unsafe { (functions.set_state)(index, &vibration) }).ok()
    }

    fn joy_caps(&self, id: u32) -> Option<JOYCAPSW> {
        let mut caps = JOYCAPSW::default();
        let size = size_of::<JOYCAPSW>() as u32;
        // SAFETY: `caps`は、`size`バイトの書き込み可能な領域である。
        let result = unsafe { joyGetDevCapsW(id as usize, &mut caps, size) };
        (result == 0).then_some(caps)
    }

    fn joy_position(&self, id: u32) -> Option<JOYINFOEX> {
        let mut info = JOYINFOEX {
            dwSize: size_of::<JOYINFOEX>() as u32,
            dwFlags: JOY_RETURNALL,
            ..Default::default()
        };
        // SAFETY: `info`は書き込み可能で、大きさを設定してある。
        let result = unsafe { joyGetPosEx(id, &mut info) };
        (result == 0).then_some(info)
    }

    fn raw_input_names(&self) -> std::result::Result<Vec<String>, Error> {
        const SIZE: u32 = size_of::<RAWINPUTDEVICELIST>() as u32;
        let failed = || Err(InputError::from(OsError::last("GetRawInputDeviceList")).into());
        let mut count = 0;
        // SAFETY: 数だけを求める。`count`は書き込み可能である。
        if unsafe { GetRawInputDeviceList(None, &mut count, SIZE) } == u32::MAX {
            return failed();
        }
        // 数を調べた後に、装置が増えることがある。
        count += 16;
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
        // SAFETY: `list`は、`count`個の書き込み可能な領域を指す。
        let written = unsafe { GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut count, SIZE) };
        if written == u32::MAX {
            return failed();
        }
        list.truncate(written as usize);
        // 調べている間に取り外された装置は、名前を得られないので除く。
        Ok(list.iter().filter_map(raw_input_name).collect())
    }
}

fn raw_input_name(device: &RAWINPUTDEVICELIST) -> Option<String> {
    let handle = Some(device.hDevice);
    let mut length = 0;
    // SAFETY: 長さだけを求める。`length`は書き込み可能である。
    unsafe { GetRawInputDeviceInfoW(handle, RIDI_DEVICENAME, None, &mut length) };
    let mut name = vec![0_u16; length as usize];
    // SAFETY: `name`は、`length`文字の書き込み可能な領域を指す。
    let written = unsafe {
        GetRawInputDeviceInfoW(
            handle,
            RIDI_DEVICENAME,
            Some(name.as_mut_ptr().cast()),
            &mut length,
        )
    };
    let name = name.get(..written as usize)?;
    let end = name.iter().position(|unit| *unit == 0);
    Some(String::from_utf16_lossy(&name[..end.unwrap_or(name.len())]))
}

type GetState = unsafe extern "system" fn(u32, *mut XINPUT_STATE) -> u32;
type SetState = unsafe extern "system" fn(u32, *const XINPUT_VIBRATION) -> u32;

/// XInputの関数。
struct XInput {
    get_state: GetState,
    set_state: SetState,
}

impl XInput {
    /// 使えるDLLがなければ、`None`を返す。
    fn get() -> Option<&'static Self> {
        static FUNCTIONS: OnceLock<Option<XInput>> = OnceLock::new();
        FUNCTIONS.get_or_init(Self::load).as_ref()
    }

    fn load() -> Option<Self> {
        // 新しいものから探す。1.3は、OSには含まれない。
        let names = [
            w!("xinput1_4.dll"),
            w!("xinput1_3.dll"),
            w!("xinput9_1_0.dll"),
        ];
        names.into_iter().find_map(|name| {
            // SAFETY: システムのフォルダーだけから探す。関数を`static`に置くため、解放しない。
            let library =
                unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()?;
            // SAFETY: `library`は読み込み済みで、名前は終端付きである。
            // 2つの型は、`xinput.h`の宣言に合わせてある。
            unsafe {
                let get_state = GetProcAddress(library, s!("XInputGetState"))?;
                let set_state = GetProcAddress(library, s!("XInputSetState"))?;
                Some(Self {
                    get_state: std::mem::transmute::<unsafe extern "system" fn() -> isize, GetState>(
                        get_state,
                    ),
                    set_state: std::mem::transmute::<unsafe extern "system" fn() -> isize, SetState>(
                        set_state,
                    ),
                })
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 実際の入力装置の名前を取得する() {
        // 装置の数は環境によるが、名前はどれも`\\?\`か`\??\`から始まる。
        let names = System.raw_input_names().unwrap();
        for name in &names {
            assert!(
                name.starts_with(r"\\?\") || name.starts_with(r"\??\"),
                "{name}"
            );
            assert!(!name.contains('\0'), "{name}");
        }
    }
}
