//! ジョイパッドの試験。OSの代わりに、偽の装置を使う。
#![cfg(windows)]

mod common;

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use common::{
    TempDir,
    joypad::{EXCLUSIVE, Event, Joypads, SHARED, buttons, neutral, product_guid, start, wide},
};
use dxrust::{
    CheckInput,
    CoreError,
    Dx,
    DxBuilder,
    Error,
    HitInput,
    InputError,
    Joypad,
    JoypadDirectInputState,
    JoypadInput,
    JoypadInputType,
    JoypadMotor,
    JoypadType,
    JoypadXInputState,
    KeyInput,
    WindowError,
    XInputButton,
    windows::{
        Win32::{
            Devices::HumanInterfaceDevice::{DIERR_INPUTLOST, DIJOYSTATE},
            Foundation::{E_FAIL, E_NOTIMPL, ERROR_DEVICE_NOT_CONNECTED, LPARAM, WPARAM},
            Media::Multimedia::{JOYCAPSW, JOYINFOEX},
            UI::{
                Input::{
                    KeyboardAndMouse::{
                        SetKeyboardState,
                        VIRTUAL_KEY,
                        VK_LBUTTON,
                        VK_LEFT,
                        VK_RIGHT,
                        VK_SPACE,
                        VK_UP,
                        VK_X,
                        VK_Z,
                    },
                    XboxController::XINPUT_GAMEPAD,
                },
                WindowsAndMessaging::{
                    DestroyWindow,
                    SendMessageW,
                    WM_ACTIVATE,
                    WM_CLOSE,
                    WM_DEVICECHANGE,
                },
            },
        },
        core::{GUID, HRESULT},
    },
};

/// `WM_DEVICECHANGE`で、装置の構成が変わったことを表す。
const DBT_DEVNODES_CHANGED: usize = 7;

const LEFT: Option<JoypadMotor> = Some(JoypadMotor::Left);
const RIGHT: Option<JoypadMotor> = Some(JoypadMotor::Right);

fn send(dx: &Dx, message: u32, wparam: usize) {
    let window = dx.main_window_handle().unwrap();
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe { SendMessageW(window, message, Some(WPARAM(wparam)), Some(LPARAM(0))) };
}

fn process(dx: &Dx) {
    assert!(dx.process_message().unwrap());
}

fn active(builder: DxBuilder) -> Dx {
    let dx = start(builder);
    send(&dx, WM_ACTIVATE, 1);
    process(&dx);
    dx
}

/// このスレッドのキーの状態。破棄すると、すべて離す。
struct Keyboard;

impl Keyboard {
    fn press(keys: &[VIRTUAL_KEY]) -> Self {
        let mut state = [0; 256];
        for key in keys {
            state[usize::from(key.0)] = 0x80;
        }
        // SAFETY: このスレッドの状態を変えるだけで、前提条件はない。
        unsafe { SetKeyboardState(&state) }.unwrap();
        Self
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        // SAFETY: このスレッドの状態を変えるだけで、前提条件はない。
        let _ = unsafe { SetKeyboardState(&[0; 256]) };
    }
}

/// 値が分かれば、そのエラーのコードを返す。
#[track_caller]
fn os_code<T: std::fmt::Debug>(result: Result<T, Error>) -> i32 {
    match result {
        Err(Error::Input(InputError::Os(error))) => error.code(),
        result => panic!("{result:?}"),
    }
}

#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, name: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) => {
            assert_eq!(actual, name);
        }
        result => panic!("{result:?}"),
    }
}

#[test]
fn 接続されていないときの結果() {
    let _lock = common::lock();
    let _joypads = Joypads::install();
    let dx = start(common::builder());
    assert_eq!(dx.joypad_num(), Ok(0));
    for pad in Joypad::ALL {
        assert_eq!(dx.joypad_input_state(pad), Ok(JoypadInput::default()));
        assert_eq!(dx.joypad_analog_input(pad), Ok((0, 0)));
        assert_eq!(dx.joypad_analog_input_right(pad), Ok((0, 0)));
        for pov in 0..4 {
            assert_eq!(dx.joypad_pov_state(pad, pov), Ok(None));
        }
        assert_eq!(dx.stop_joypad_vibration(pad, None), Ok(()));

        let error = || Error::from(InputError::JoypadNotConnected);
        assert_eq!(dx.joypad_button_num(pad), Err(error()));
        assert_eq!(dx.joypad_direct_input_state(pad), Err(error()));
        assert_eq!(dx.check_joypad_xinput(pad), Err(error()));
        assert_eq!(dx.joypad_type(pad), Err(error()));
        assert_eq!(dx.joypad_xinput_state(pad), Err(error()));
        assert_eq!(dx.joypad_guid(pad), Err(error()));
        assert_eq!(dx.joypad_name(pad), Err(error()));
        let result = dx.start_joypad_vibration(pad, 1, None, None);
        assert_eq!(result, Err(error()));
    }
    assert_invalid(dx.joypad_pov_state(Joypad::Pad1, 4), "pov");
    assert_eq!(dx.check_hit_key_all(CheckInput::PAD), Ok(None));
}

#[test]
fn xinputの装置を使う() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(2);
    // 右スティックと左のトリガーを使う。Yボタン、START、方向キーの左を押す。
    let raw = XINPUT_GAMEPAD {
        bLeftTrigger: 255,
        sThumbLX: 32767,
        sThumbLY: 32767,
        sThumbRX: -32768,
        sThumbRY: 11468,
        ..buttons(0x8014)
    };
    joypads.set_xinput(2, raw);
    let dx = common::builder().init().unwrap();
    let pad = Joypad::Pad1;
    assert_eq!(dx.joypad_num(), Ok(1));
    // 状態は、`process_message`を呼ぶまで変わらない。
    assert_eq!(dx.joypad_input_state(pad), Ok(JoypadInput::default()));
    assert_eq!(
        dx.joypad_xinput_state(pad),
        Ok(JoypadXInputState::default())
    );
    process(&dx);

    let mut pressed = [false; 32];
    pressed[3] = true;
    pressed[7] = true;
    assert_eq!(
        dx.joypad_direct_input_state(pad),
        Ok(JoypadDirectInputState {
            x: 1000,
            y: -1000,
            z: 1000,
            rx: -1000,
            pov: [Some(27000), None, None, None],
            buttons: pressed,
            ..Default::default()
        })
    );
    let expected = JoypadInput::RIGHT
        | JoypadInput::UP
        | JoypadInput::LEFT
        | JoypadInput::BUTTON_4
        | JoypadInput::BUTTON_8;
    assert_eq!(dx.joypad_input_state(pad), Ok(expected));
    assert_eq!(dx.joypad_analog_input(pad), Ok((1000, -1000)));
    assert_eq!(dx.joypad_analog_input_right(pad), Ok((-1000, 0)));
    assert_eq!(dx.joypad_pov_state(pad, 0), Ok(Some(27000)));
    assert_eq!(dx.joypad_pov_state(pad, 1), Ok(None));
    let state = dx.joypad_xinput_state(pad).unwrap();
    assert!(state.buttons.iter().eq([
        XInputButton::DpadLeft,
        XInputButton::Start,
        XInputButton::Y
    ]));
    assert_eq!((state.left_trigger, state.right_trigger), (255, 0));
    assert_eq!((state.thumb_lx, state.thumb_ly), (32767, 32767));
    assert_eq!((state.thumb_rx, state.thumb_ry), (-32768, 11468));

    assert_eq!(dx.joypad_button_num(pad), Ok(16));
    assert_eq!(dx.check_joypad_xinput(pad), Ok(true));
    assert_eq!(dx.joypad_type(pad), Ok(JoypadType::XboxOne));
    let name = dx.joypad_name(pad).unwrap();
    assert_eq!(name.instance, "Controller (XBOX 360 For Windows)");
    assert_eq!(name.product, "Controller (XBOX 360 For Windows)");
    let unsupported = Err(InputError::JoypadUnsupported.into());
    assert_eq!(dx.joypad_guid(pad), unsupported);
    // ほかの番号は、使わない。
    assert_eq!(
        dx.joypad_input_state(Joypad::Pad3),
        Ok(JoypadInput::default())
    );
}

#[test]
fn direct_inputの装置を使う() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let device = joypads.plug_direct(0x09CC_054C);
    {
        let mut device = device.lock();
        device.axes = [true, true, true, true, false, true];
        device.state = DIJOYSTATE {
            lX: -32767,
            lY: 21468,
            lZ: 32767,
            lRx: 21468,
            lRy: 32767,
            lRz: -21468,
            rglSlider: [100, 65535],
            rgdwPOV: [u32::MAX, 18000, u32::MAX, u32::MAX],
            ..Default::default()
        };
        device.state.rgbButtons[11] = 0x80;
    }
    let dx = start(common::builder());
    let pad = Joypad::Pad1;
    let mut pressed = [false; 32];
    pressed[11] = true;
    assert_eq!(
        dx.joypad_direct_input_state(pad),
        Ok(JoypadDirectInputState {
            x: -1000,
            y: 469,
            z: 1000,
            rx: 469,
            // 範囲を設定できない軸は使わない。
            ry: 0,
            rz: -469,
            slider: [100, 65535],
            pov: [None, Some(18000), None, None],
            buttons: pressed,
        })
    );
    let expected = JoypadInput::LEFT | JoypadInput::DOWN | JoypadInput::BUTTON_12;
    assert_eq!(dx.joypad_input_state(pad), Ok(expected));
    assert_eq!(dx.joypad_analog_input(pad), Ok((-1000, 469)));
    assert_eq!(dx.joypad_analog_input_right(pad), Ok((1000, -469)));
    assert_eq!(dx.joypad_pov_state(pad, 1), Ok(Some(18000)));
    assert_eq!(dx.joypad_button_num(pad), Ok(12));
    assert_eq!(dx.check_joypad_xinput(pad), Ok(false));
    assert_eq!(dx.joypad_type(pad), Ok(JoypadType::DualShock4));
    let guid = dx.joypad_guid(pad).unwrap();
    assert_eq!(guid.instance, GUID::from_u128(0x1000));
    assert_eq!(guid.product, product_guid(0x09CC_054C));
    let name = dx.joypad_name(pad).unwrap();
    assert_eq!((&*name.instance, &*name.product), ("装置0", "製品0"));
    let unsupported = || Error::from(InputError::JoypadUnsupported);
    assert_eq!(dx.joypad_xinput_state(pad), Err(unsupported()));
    let result = dx.start_joypad_vibration(pad, 1000, None, None);
    assert_eq!(result, Err(unsupported()));

    // 終了すると、アクセス権を手放してから解放する。
    dx.end().unwrap();
    assert_eq!(
        device.lock().take_events(),
        [Event::Level(SHARED), Event::Released]
    );
}

fn multimedia(caps: u32, buttons: u32) -> JOYCAPSW {
    JOYCAPSW {
        wMid: 0x057E,
        wPid: 0x2009,
        wCaps: caps,
        wNumButtons: buttons,
        ..Default::default()
    }
}

fn centered() -> JOYINFOEX {
    JOYINFOEX {
        dwXpos: 0x7FFF,
        dwYpos: 0x7FFF,
        dwPOV: 0xFFFF,
        ..Default::default()
    }
}

#[test]
fn 標準の機能の装置を使う() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let direct = joypads.plug_direct(1);
    {
        let mut world = joypads.lock();
        let used = JOYINFOEX {
            dwXpos: 0,
            dwYpos: 0xFFFF,
            dwZpos: 0xFFFF,
            dwRpos: 0,
            dwButtons: 1 << 27,
            dwPOV: 9000,
            ..centered()
        };
        // 途中の番号が空いていても、接続されていない装置があっても、その後の番号を使う。
        world
            .multimedia
            .insert(3, (multimedia(0x13, 28), Some(used)));
        world.multimedia.insert(5, (multimedia(0, 1), None));
        world
            .multimedia
            .insert(15, (multimedia(0, 2), Some(centered())));
    }
    let dx = start(common::builder().joypad_not_direct_input_flag(true));
    assert_eq!(dx.joypad_num(), Ok(2));
    assert_eq!(joypads.lock().direct_input_count, 0);
    let pad = Joypad::Pad1;
    let mut pressed = [false; 32];
    pressed[27] = true;
    assert_eq!(
        dx.joypad_direct_input_state(pad),
        Ok(JoypadDirectInputState {
            x: -1000,
            y: 1000,
            z: 1000,
            rz: -1000,
            pov: [Some(9000), None, None, None],
            buttons: pressed,
            ..Default::default()
        })
    );
    assert_eq!(dx.joypad_analog_input_right(pad), Ok((1000, -1000)));
    assert_eq!(dx.joypad_button_num(pad), Ok(28));
    assert_eq!(dx.joypad_button_num(Joypad::Pad2), Ok(2));
    assert_eq!(dx.check_joypad_xinput(pad), Ok(false));
    assert_eq!(dx.joypad_type(pad), Ok(JoypadType::SwitchProController));
    let unsupported = || Error::from(InputError::JoypadUnsupported);
    assert_eq!(dx.joypad_guid(pad), Err(unsupported()));
    assert_eq!(dx.joypad_name(pad), Err(unsupported()));
    assert_eq!(dx.joypad_xinput_state(pad), Err(unsupported()));
    assert_eq!(
        dx.start_joypad_vibration(pad, 1, None, LEFT),
        Err(unsupported())
    );

    // 接続が切れると、入力がないものとする。
    joypads.lock().multimedia.get_mut(&3).unwrap().1 = None;
    process(&dx);
    assert_eq!(
        dx.joypad_direct_input_state(pad),
        Ok(JoypadDirectInputState::default())
    );

    dx.set_joypad_not_direct_input_flag(false).unwrap();
    assert_eq!(dx.joypad_num(), Ok(1));
    assert_eq!(dx.joypad_guid(pad).unwrap().product, product_guid(1));
    dx.set_joypad_not_direct_input_flag(true).unwrap();
    assert_eq!(dx.joypad_num(), Ok(1));
    assert!(dx.joypad_guid(pad).is_err());
    assert_eq!(direct.lock().take_events().last(), Some(&Event::Released));
}

#[test]
fn xinputの装置から順に番号を付ける() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    joypads.plug_xinput(3);
    for _ in 0..15 {
        joypads.plug_direct(0x1111_2222);
    }
    let dx = start(common::builder());
    assert_eq!(dx.joypad_num(), Ok(16));
    for (index, pad) in Joypad::ALL.into_iter().enumerate() {
        assert_eq!(dx.check_joypad_xinput(pad), Ok(index < 2), "{index}");
        if index >= 2 {
            let instance = dx.joypad_guid(pad).unwrap().instance;
            assert_eq!(instance.to_u128(), 0x1000 + index as u128 - 2);
        }
    }

    // 標準の機能でも、上限は同じである。
    {
        let mut world = joypads.lock();
        for id in 0..16 {
            let device = (multimedia(0, id), Some(centered()));
            world.multimedia.insert(id, device);
        }
    }
    dx.set_joypad_not_direct_input_flag(true).unwrap();
    assert_eq!(dx.joypad_num(), Ok(16));
    assert_eq!(dx.joypad_button_num(Joypad::Pad16), Ok(13));
    // 番号0のXInputの装置がなくなると、番号が繰り上がる。
    joypads.lock().xinput[0] = None;
    dx.re_setup_joypad().unwrap();
    assert_eq!(dx.check_joypad_xinput(Joypad::Pad1), Ok(true));
    assert_eq!(dx.check_joypad_xinput(Joypad::Pad2), Ok(false));
    assert_eq!(dx.joypad_button_num(Joypad::Pad16), Ok(14));
}

const XBOX: u32 = 0x028E_045E;

/// DirectInputの2つの装置のうち、使ったものの製品の番号を返す。
fn used_products(dx: &Dx) -> Vec<u32> {
    let pads = &Joypad::ALL[..dx.joypad_num().unwrap()];
    let guids = pads.iter().filter_map(|pad| dx.joypad_guid(*pad).ok());
    guids.map(|guid| guid.product.data1).collect()
}

#[test]
fn xinputの装置を二重に使わない() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_direct(XBOX);
    joypads.plug_direct(0x09CC_054C);
    let names = [
        r"\\?\HID#VID_045E&PID_028E&IG_00#8",
        r"\\?\HID#VID_054C&PID_09CC&MI_03#8",
    ];
    joypads.lock().names = Some(names.map(str::to_owned).to_vec());
    let dx = start(common::builder());
    // XInputの装置がなければ、除かない。
    assert_eq!(used_products(&dx), [XBOX, 0x09CC_054C]);
    joypads.plug_xinput(0);
    dx.re_setup_joypad().unwrap();
    assert_eq!(dx.joypad_num(), Ok(2));
    assert_eq!(used_products(&dx), [0x09CC_054C]);

    dx.set_use_xinput_flag(false).unwrap();
    assert_eq!(used_products(&dx), [XBOX, 0x09CC_054C]);
    assert_eq!(dx.joypad_num(), Ok(2));
    dx.set_use_xinput_flag(true).unwrap();
    assert_eq!(used_products(&dx), [0x09CC_054C]);

    // 一覧を取得できなくても、2つの名前のどちらかで見分ける。
    joypads.lock().names = None;
    dx.re_setup_joypad().unwrap();
    assert_eq!(used_products(&dx), [XBOX, 0x09CC_054C]);
    let name = wide("Controller (Xbox One For Windows)");
    for (index, expected) in [(0, 0x09CC_054C), (1, XBOX)] {
        let device = joypads.lock().direct[index].clone();
        let info = device.lock().info;
        // 1台は製品の名前、もう1台は登録されている名前で見分ける。
        if index == 0 {
            device.lock().info.tszProductName = name;
        } else {
            device.lock().info.tszInstanceName = name;
        }
        dx.re_setup_joypad().unwrap();
        assert_eq!(used_products(&dx), [expected]);
        device.lock().info = info;
    }
    dx.end().unwrap();

    joypads.lock().names = Some(names.map(str::to_owned).to_vec());
    let dx = start(common::builder().use_xbox_controller_direct_input_flag(true));
    assert_eq!(used_products(&dx), [XBOX, 0x09CC_054C]);
    assert_eq!(dx.joypad_num(), Ok(3));
    dx.end().unwrap();

    let dx = start(common::builder().use_xinput_flag(false));
    assert_eq!(used_products(&dx), [XBOX, 0x09CC_054C]);
    assert_eq!(dx.joypad_num(), Ok(2));
}

#[test]
fn 標準の機能でもxinputの装置を二重に使わない() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    {
        let mut world = joypads.lock();
        world.names = Some(vec![r"\\?\HID#VID_057E&PID_2009&IG_00#8".to_owned()]);
        let device = multimedia(0, 4);
        world.multimedia.insert(0, (device, Some(centered())));
        let other = JOYCAPSW { wPid: 1, ..device };
        world.multimedia.insert(1, (other, Some(centered())));
    }
    let dx = start(common::builder().joypad_not_direct_input_flag(true));
    assert_eq!(dx.joypad_num(), Ok(2));
    assert_eq!(dx.joypad_type(Joypad::Pad2), Ok(JoypadType::Other));
}

#[test]
fn 準備できない装置を除いてログに書く() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    joypads.plug_xinput(2);
    joypads.lock().xinput[2].as_mut().unwrap().error = Some(E_FAIL);
    joypads.lock().names = None;
    joypads.plug_direct(1).lock().create_error = Some(E_FAIL);
    joypads.plug_direct(2);
    let dir = TempDir::new();
    let dx = start(
        common::builder()
            .out_application_log_valid_flag(true)
            .application_log_save_directory(&dir.0),
    );
    assert_eq!(dx.joypad_num(), Ok(2));
    assert_eq!(used_products(&dx), [2]);
    dx.end().unwrap();
    let log = std::fs::read_to_string(dir.0.join("Log.txt")).unwrap();
    assert!(
        log.contains("ジョイパッド`製品0`を準備できませんでした"),
        "{log}"
    );
    assert!(log.contains("0x80004005"), "{log}");
    assert!(!log.contains("製品1"), "{log}");
    assert!(
        log.contains("XInputの2番の装置の状態を取得できませんでした"),
        "{log}"
    );
    // 接続されていないだけなら、書かない。
    assert!(!log.contains("XInputの1番"), "{log}");
    assert!(
        log.contains("XInputの装置の一覧を取得できませんでした"),
        "{log}"
    );
}

#[test]
fn 検出できないときはエラーにして次に検出し直す() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.lock().direct_input_fails = true;
    let failed = || Error::from(InputError::CharBufferFull);
    assert_eq!(common::builder().init().unwrap_err(), failed());
    // XInputで使う装置があっても、同じである。
    joypads.plug_xinput(0);
    assert_eq!(common::builder().init().unwrap_err(), failed());

    joypads.lock().direct_input_fails = false;
    let device = joypads.plug_direct(1);
    let dx = start(common::builder());
    assert_eq!(dx.joypad_num(), Ok(2));
    joypads.lock().enumerate_error = Some(E_FAIL);
    assert_eq!(os_code(dx.re_setup_joypad()), E_FAIL.0);
    assert_eq!(dx.joypad_num(), Ok(0));
    assert_eq!(os_code(dx.process_message()), E_FAIL.0);
    assert_eq!(os_code(dx.re_setup_input_system()), E_FAIL.0);
    assert_eq!(os_code(dx.set_use_xinput_flag(false)), E_FAIL.0);
    assert_eq!(device.lock().take_events().last(), Some(&Event::Released));
    joypads.lock().enumerate_error = None;
    process(&dx);
    // 失敗した設定は、元のままである。
    assert_eq!(dx.joypad_num(), Ok(2));
    assert_eq!(dx.check_joypad_xinput(Joypad::Pad1), Ok(true));
}

#[test]
fn 接続が変わると検出し直す() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let dx = start(common::builder());
    let first = joypads.lock().direct_input_count;
    joypads.plug_direct(1);
    // DBT_DEVICEARRIVALなど、ほかの通知では検出し直さない。
    send(&dx, WM_DEVICECHANGE, 0x8000);
    process(&dx);
    assert_eq!(dx.joypad_num(), Ok(0));
    send(&dx, WM_DEVICECHANGE, DBT_DEVNODES_CHANGED);
    assert_eq!(dx.joypad_num(), Ok(0));
    process(&dx);
    assert_eq!(dx.joypad_num(), Ok(1));
    // 変わらなければ、検出し直さない。
    process(&dx);
    assert_eq!(joypads.lock().direct_input_count, first + 1);
    // 設定が同じときも、検出し直さない。
    dx.set_use_joypad_vibration_flag(true).unwrap();
    dx.set_use_xinput_flag(true).unwrap();
    dx.set_joypad_not_direct_input_flag(false).unwrap();
    assert_eq!(joypads.lock().direct_input_count, first + 1);
}

#[test]
fn 検出の途中に変わるともう一度検出する() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let device = joypads.plug_direct(1);
    let dx = start(common::builder());
    let first = joypads.lock().direct_input_count;
    device.lock().notifies = true;
    dx.re_setup_joypad().unwrap();
    process(&dx);
    assert_eq!(joypads.lock().direct_input_count, first + 2);
    process(&dx);
    assert_eq!(joypads.lock().direct_input_count, first + 2);
}

#[test]
fn ログに書けなくても設定は変わる() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let directory = TempDir::new();
    joypads.plug_xinput(0);
    joypads.plug_direct(1).lock().create_error = Some(E_FAIL);
    let dx = start(
        common::builder()
            .out_application_log_valid_flag(true)
            .application_log_save_directory(&directory.0),
    );
    assert_eq!(dx.joypad_num(), Ok(1));
    // ファイルの全体をロックすると、ほかのハンドルからの書き込みが失敗する。
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(directory.0.join("Log.txt"))
        .unwrap();
    file.lock().unwrap();
    let result = dx.set_use_xinput_flag(false);
    assert!(matches!(result, Err(Error::Log(_))), "{result:?}");
    file.unlock().unwrap();
    assert_eq!(dx.joypad_num(), Ok(0));
    process(&dx);
    assert_eq!(dx.joypad_num(), Ok(0));
}

#[test]
fn ウィンドウがなくなると検出し直せない() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    let dx = start(common::builder());
    // SAFETY: このスレッドが作ったウィンドウを破棄する。
    unsafe { DestroyWindow(dx.main_window_handle().unwrap()) }.unwrap();
    assert!(!dx.process_message().unwrap());
    let destroyed = || Err(WindowError::Destroyed.into());
    assert_eq!(dx.re_setup_joypad(), destroyed());
    // 設定も変わらないので、もう一度呼んでも失敗する。
    for _ in 0..2 {
        assert_eq!(dx.set_use_xinput_flag(false), destroyed());
        assert_eq!(dx.set_use_joypad_vibration_flag(false), destroyed());
        assert_eq!(dx.set_joypad_not_direct_input_flag(true), destroyed());
    }
}

#[test]
fn 状態を取得できないとき() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    joypads.set_xinput(0, buttons(0x1000));
    let device = joypads.plug_direct(1);
    device.lock().state.rgbButtons[1] = 0x80;
    let dx = start(common::builder());
    let (first, second) = (Joypad::Pad1, Joypad::Pad2);
    assert_eq!(dx.joypad_input_state(first), Ok(JoypadInput::BUTTON_1));
    assert_eq!(dx.joypad_input_state(second), Ok(JoypadInput::BUTTON_2));

    let set = |xinput: Option<HRESULT>, direct: Option<HRESULT>| {
        joypads.lock().xinput[0].as_mut().unwrap().error = xinput;
        device.lock().read_error = direct;
        process(&dx);
    };
    // 接続が切れたときは、すべて離したものとする。
    set(
        Some(ERROR_DEVICE_NOT_CONNECTED.to_hresult()),
        Some(DIERR_INPUTLOST),
    );
    for pad in [first, second] {
        assert_eq!(
            dx.joypad_direct_input_state(pad),
            Ok(JoypadDirectInputState::default())
        );
    }
    assert_eq!(
        dx.joypad_xinput_state(first),
        Ok(JoypadXInputState::default())
    );
    assert_eq!(dx.joypad_num(), Ok(2));
    set(None, None);
    assert_eq!(dx.joypad_input_state(first), Ok(JoypadInput::BUTTON_1));
    assert_eq!(dx.joypad_input_state(second), Ok(JoypadInput::BUTTON_2));

    // ほかの失敗は、その装置の状態を返す関数だけが返す。
    set(None, Some(E_FAIL));
    assert_eq!(dx.joypad_input_state(first), Ok(JoypadInput::BUTTON_1));
    assert_eq!(os_code(dx.joypad_input_state(second)), E_FAIL.0);
    assert_eq!(os_code(dx.joypad_analog_input(second)), E_FAIL.0);
    assert_eq!(os_code(dx.joypad_analog_input_right(second)), E_FAIL.0);
    assert_eq!(os_code(dx.joypad_direct_input_state(second)), E_FAIL.0);
    assert_eq!(os_code(dx.joypad_pov_state(second, 0)), E_FAIL.0);
    assert_eq!(dx.joypad_button_num(second), Ok(12));
    set(Some(E_FAIL), None);
    assert_eq!(os_code(dx.joypad_input_state(first)), E_FAIL.0);
    assert_eq!(os_code(dx.joypad_xinput_state(first)), E_FAIL.0);
    let hit = HitInput::Pad(second, JoypadInput::BUTTON_2);
    assert_eq!(dx.check_hit_key_all(CheckInput::PAD), Ok(Some(hit)));
    assert_eq!(dx.joypad_input_state(second), Ok(JoypadInput::BUTTON_2));
    // 検出し直しても、次に取得するまでは変わらない。
    set(None, Some(E_FAIL));
    device.lock().read_error = None;
    dx.re_setup_joypad().unwrap();
    assert_eq!(os_code(dx.joypad_input_state(second)), E_FAIL.0);
    // 取得できるようになると、元に戻る。
    set(None, None);
    assert_eq!(dx.joypad_input_state(second), Ok(JoypadInput::BUTTON_2));
    assert_eq!(dx.joypad_input_state(first), Ok(JoypadInput::BUTTON_1));
}

#[test]
fn キーでも操作できる() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    joypads.set_xinput(
        0,
        XINPUT_GAMEPAD {
            sThumbLX: 21468,
            sThumbLY: -21468,
            ..buttons(0x2000)
        },
    );
    let dx = active(common::builder());
    let _keyboard = Keyboard::press(&[VK_LEFT, VK_Z]);
    process(&dx);
    let (first, second) = (Joypad::Pad1, Joypad::Pad2);
    let stick = JoypadInput::RIGHT | JoypadInput::DOWN | JoypadInput::BUTTON_2;
    let keys = JoypadInput::LEFT | JoypadInput::BUTTON_1;
    for (input_type, input, axes) in [
        (first.into(), stick, (469, 469)),
        (JoypadInputType::Key, keys, (-1000, 0)),
        (JoypadInputType::KeyPad(first), stick | keys, (-1000, 469)),
        (second.into(), JoypadInput::default(), (0, 0)),
        // 2番目には、キーが対応しない。スティックの代わりのキーは、番号によらない。
        (
            JoypadInputType::KeyPad(second),
            JoypadInput::default(),
            (-1000, 0),
        ),
    ] {
        assert_eq!(
            dx.joypad_input_state(input_type),
            Ok(input),
            "{input_type:?}"
        );
        assert_eq!(
            dx.joypad_analog_input(input_type),
            Ok(axes),
            "{input_type:?}"
        );
    }

    let input = JoypadInput::BUTTON_3 | JoypadInput::UP;
    dx.set_joypad_input_to_key_input(second, input, &[KeyInput::Z, KeyInput::Space])
        .unwrap();
    dx.set_joypad_input_to_key_input(first, JoypadInput::LEFT, &[])
        .unwrap();
    let state = |input_type| dx.joypad_input_state(input_type).unwrap();
    assert_eq!(state(JoypadInputType::KeyPad(second)), input);
    assert_eq!(state(JoypadInputType::Key), JoypadInput::BUTTON_1);
    // 対応を変えても、スティックの代わりのキーは変わらない。入力の準備をし直しても、対応は残る。
    assert_eq!(dx.joypad_analog_input(JoypadInputType::Key), Ok((-1000, 0)));
    dx.re_setup_input_system().unwrap();
    assert_eq!(
        state(JoypadInputType::KeyPad(second)),
        JoypadInput::default()
    );
    let _keyboard = Keyboard::press(&[VK_SPACE, VK_RIGHT, VK_UP]);
    process(&dx);
    assert_eq!(state(JoypadInputType::KeyPad(second)), input);
    assert_eq!(
        dx.joypad_analog_input(JoypadInputType::Key),
        Ok((1000, -1000))
    );
}

#[test]
fn 無効な範囲を変える() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    for slot in 0..2 {
        joypads.plug_xinput(slot);
        let state = XINPUT_GAMEPAD {
            sThumbLX: 16384,
            ..Default::default()
        };
        joypads.set_xinput(slot, state);
    }
    let dx = start(common::builder().joypad_default_dead_zone_all(0.0));
    let (first, second) = (Joypad::Pad1, Joypad::Pad2);
    let x = || {
        process(&dx);
        [first, second].map(|pad| dx.joypad_analog_input(pad).unwrap().0)
    };
    assert_eq!(dx.joypad_default_dead_zone_all(), Ok(0.0));
    assert_eq!(x(), [500, 500]);
    dx.set_joypad_dead_zone(first, 0.25).unwrap();
    // 反映されるのは、次に状態を取得したときである。
    assert_eq!(dx.joypad_analog_input(first), Ok((500, 0)));
    // 32767 * 16384 / 65536 = 8191、(16384 - 8191) * 1000 / 24576 = 333
    assert_eq!(x(), [333, 500]);
    assert_eq!(dx.joypad_dead_zone(first), Ok(0.25));
    assert_eq!(dx.joypad_dead_zone(second), Ok(0.0));

    // 個別の設定は、全体の設定と、検出のし直しの後も残る。
    dx.set_joypad_default_dead_zone_all(1.0).unwrap();
    dx.re_setup_joypad().unwrap();
    assert_eq!(x(), [333, 0]);
    assert_eq!(dx.joypad_default_dead_zone_all(), Ok(1.0));
    assert_eq!(dx.joypad_dead_zone(first), Ok(0.25));
    // 接続されていない番号にも設定できる。
    assert_eq!(dx.joypad_dead_zone(Joypad::Pad16), Ok(1.0));
    dx.set_joypad_dead_zone(Joypad::Pad16, 0.5).unwrap();
    assert_eq!(dx.joypad_dead_zone(Joypad::Pad16), Ok(0.5));

    for zone in [-0.1, 1.1, f64::NAN] {
        assert_invalid(dx.set_joypad_dead_zone(first, zone), "zone");
        assert_invalid(dx.set_joypad_default_dead_zone_all(zone), "zone");
    }
    assert_eq!(dx.joypad_dead_zone(first), Ok(0.25));
    assert_eq!(dx.joypad_default_dead_zone_all(), Ok(1.0));
    dx.end().unwrap();

    assert_invalid(
        common::builder().joypad_default_dead_zone_all(1.1).init(),
        "zone",
    );
    let dx = start(common::builder());
    assert_eq!(dx.joypad_default_dead_zone_all(), Ok(0.35));
    assert_eq!(dx.joypad_dead_zone(second), Ok(0.35));
}

#[test]
fn xinputの装置を振動させる() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    let dx = active(common::builder());
    let pad = Joypad::Pad1;
    // 検出した後に、1回だけ止める。
    assert_eq!(joypads.take_speeds(0), [(0, 0)]);
    // 期待値は、原典の`強さ * 10 * 65535 / 10000`による。
    dx.start_joypad_vibration(pad, 750, None, None).unwrap();
    assert_eq!(joypads.take_speeds(0), [(65535, 32767)]);
    dx.start_joypad_vibration(pad, 1, None, LEFT).unwrap();
    assert_eq!(joypads.take_speeds(0), [(65, 32767)]);
    dx.start_joypad_vibration(pad, 1000, None, RIGHT).unwrap();
    assert_eq!(joypads.take_speeds(0), [(65, 65535)]);
    // 同じ強さなら、設定し直さない。
    dx.start_joypad_vibration(pad, 1000, None, RIGHT).unwrap();
    process(&dx);
    assert_eq!(joypads.take_speeds(0), []);
    assert_invalid(dx.start_joypad_vibration(pad, 1001, None, None), "power");

    dx.stop_joypad_vibration(pad, LEFT).unwrap();
    assert_eq!(joypads.take_speeds(0), [(0, 65535)]);
    dx.start_joypad_vibration(pad, 0, None, RIGHT).unwrap();
    assert_eq!(joypads.take_speeds(0), [(0, 0)]);
    dx.start_joypad_vibration(pad, 1000, None, None).unwrap();
    dx.stop_joypad_vibration(pad, None).unwrap();
    assert_eq!(joypads.take_speeds(0), [(65535, 65535), (0, 0)]);
    dx.start_joypad_vibration(pad, 1000, None, None).unwrap();
    dx.stop_joypad_vibration(pad, RIGHT).unwrap();
    assert_eq!(joypads.take_speeds(0), [(65535, 65535), (65535, 0)]);

    // 終了すると止める。
    dx.end().unwrap();
    assert_eq!(joypads.take_speeds(0), [(0, 0)]);
}

#[test]
fn 指定した時間だけ振動させる() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    let dx = active(common::builder());
    joypads.take_speeds(0);
    let time = Duration::from_millis(3500);
    let begin = Instant::now();
    dx.start_joypad_vibration(Joypad::Pad1, 100, Some(time), LEFT)
        .unwrap();
    let mut speeds = Vec::new();
    while begin.elapsed() < Duration::from_secs(20) {
        process(&dx);
        for speed in joypads.take_speeds(0) {
            speeds.push((speed, begin.elapsed()));
        }
        if speeds.last().is_some_and(|(speed, _)| *speed == (0, 0)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // 装置が止めてしまっても続くように、1秒ごとに設定し直す。
    let Some(((last, stopped), repeated)) = speeds.split_last() else {
        panic!("振動していない");
    };
    assert_eq!(*last, (0, 0));
    assert!(*stopped >= time, "{stopped:?}");
    // 処理が遅れると、回数は減る。
    assert!((2..=4).contains(&repeated.len()), "{repeated:?}");
    for (count, (speed, elapsed)) in repeated.iter().enumerate() {
        assert_eq!(*speed, (6553, 0));
        assert!(*elapsed >= Duration::from_secs(count as u64));
    }
}

#[test]
fn 非アクティブの間は振動を止める() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    let dx = active(common::builder());
    joypads.take_speeds(0);
    dx.start_joypad_vibration(Joypad::Pad1, 1000, None, None)
        .unwrap();
    // 非アクティブでも動く設定では、止めない。
    send(&dx, WM_ACTIVATE, 0);
    process(&dx);
    assert_eq!(joypads.take_speeds(0), [(65535, 65535)]);
    send(&dx, WM_ACTIVATE, 1);
    dx.set_always_run_flag(false);
    send(&dx, WM_ACTIVATE, 0);
    // 止まってから、アクティブに戻す。止まらなければ、待つのをやめる。
    let activate = common::poster(&dx, WM_ACTIVATE, 1);
    let fake = joypads.clone();
    let thread = std::thread::spawn(move || {
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_secs(20) {
            if fake.lock().xinput[0].as_ref().unwrap().speeds == [(0, 0)] {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        activate();
    });
    process(&dx);
    thread.join().unwrap();
    assert_eq!(joypads.take_speeds(0), [(0, 0), (65535, 65535)]);
}

#[test]
fn direct_inputの装置を振動させる() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let device = joypads.plug_force_feedback();
    let dx = start(common::builder());
    let events = || device.lock().take_events();
    // 占有するのは、アクティブな間だけである。最初の状態は環境によるので、使わない。
    send(&dx, WM_ACTIVATE, 0);
    process(&dx);
    events();
    send(&dx, WM_ACTIVATE, 1);
    process(&dx);
    assert_eq!(events(), [Event::Level(EXCLUSIVE)]);
    let pad = Joypad::Pad1;
    dx.start_joypad_vibration(pad, 750, None, None).unwrap();
    assert_eq!(events(), [Event::Play(0, 10000), Event::Play(1, 5000)]);
    dx.start_joypad_vibration(pad, 1, None, RIGHT).unwrap();
    assert_eq!(events(), [Event::Play(1, 10)]);
    process(&dx);
    assert_eq!(events(), []);

    // 非アクティブになると、止めてから共有に戻し、状態は取得し続ける。
    send(&dx, WM_ACTIVATE, 0);
    device.lock().state.rgbButtons[0] = 0x80;
    process(&dx);
    assert_eq!(
        events(),
        [Event::Stop(0), Event::Stop(1), Event::Level(SHARED)]
    );
    assert_eq!(dx.joypad_input_state(pad), Ok(JoypadInput::BUTTON_1));
    send(&dx, WM_ACTIVATE, 1);
    process(&dx);
    assert_eq!(
        events(),
        [
            Event::Level(EXCLUSIVE),
            Event::Play(0, 10000),
            Event::Play(1, 10)
        ]
    );

    dx.stop_joypad_vibration(pad, LEFT).unwrap();
    assert_eq!(events(), [Event::Stop(0)]);
    dx.end().unwrap();
    assert_eq!(
        events(),
        [
            Event::Unload(0),
            Event::Stop(1),
            Event::Unload(1),
            Event::Released
        ]
    );
}

#[test]
fn 振動が途切れると始め直す() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let device = joypads.plug_force_feedback();
    let dx = active(common::builder());
    dx.start_joypad_vibration(Joypad::Pad1, 1000, None, None)
        .unwrap();
    device.lock().take_events();
    // 右のモーターだけが止まったことにする。
    device.lock().playing[1] = false;
    let begin = Instant::now();
    let events = loop {
        process(&dx);
        let events = device.lock().take_events();
        if !events.is_empty() {
            break events;
        }
        assert!(begin.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(events, [Event::Play(1, 10000)]);
}

#[test]
fn ほかのアプリが占有していても入力は使える() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let device = joypads.plug_force_feedback();
    device.lock().occupied = true;
    device.lock().state.rgbButtons[2] = 0x80;
    let dx = active(common::builder());
    let pad = Joypad::Pad1;
    assert_eq!(dx.joypad_input_state(pad), Ok(JoypadInput::BUTTON_3));
    assert_eq!(device.lock().level, SHARED);
    device.lock().take_events();
    // 振動させていない間は、占有しようとしない。
    std::thread::sleep(Duration::from_millis(1100));
    process(&dx);
    assert_eq!(device.lock().take_events(), []);

    dx.start_joypad_vibration(pad, 1000, None, None).unwrap();
    process(&dx);
    // 前の試みから1秒を過ぎているので、1回だけ試みる。
    let refused = [Event::Level(EXCLUSIVE), Event::Level(SHARED)];
    assert_eq!(device.lock().take_events(), refused);
    device.lock().occupied = false;
    let begin = Instant::now();
    while device.lock().playing != [true; 2] {
        assert!(begin.elapsed() < Duration::from_secs(20));
        process(&dx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        device.lock().take_events(),
        [
            Event::Level(EXCLUSIVE),
            Event::Play(0, 10000),
            Event::Play(1, 10000)
        ]
    );
    assert_eq!(dx.joypad_input_state(pad), Ok(JoypadInput::BUTTON_3));
}

#[test]
fn 占有を失っても入力は使える() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let device = joypads.plug_force_feedback();
    device.lock().state.rgbButtons[2] = 0x80;
    let dx = active(common::builder());
    let pad = Joypad::Pad1;
    dx.start_joypad_vibration(pad, 1000, None, None).unwrap();
    assert_eq!(device.lock().level, EXCLUSIVE);
    device.lock().lose();
    process(&dx);
    assert_eq!(dx.joypad_input_state(pad), Ok(JoypadInput::BUTTON_3));
    assert_eq!(device.lock().level, SHARED);
    // 占有できるようになると、振動も再開する。
    device.lock().occupied = false;
    let begin = Instant::now();
    while device.lock().playing != [true; 2] {
        assert!(begin.elapsed() < Duration::from_secs(20));
        process(&dx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(device.lock().level, EXCLUSIVE);
}

#[test]
fn 片方のモーターだけに対応する装置() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let device = joypads.plug_force_feedback();
    device.lock().motors = [false, true];
    let dx = active(common::builder());
    device.lock().take_events();
    let pad = Joypad::Pad1;
    let unsupported = Err(InputError::JoypadUnsupported.into());
    assert_eq!(
        dx.start_joypad_vibration(pad, 1000, None, LEFT),
        unsupported
    );
    assert_eq!(device.lock().take_events(), []);
    dx.start_joypad_vibration(pad, 1000, None, None).unwrap();
    assert_eq!(device.lock().take_events(), [Event::Play(1, 10000)]);
    dx.stop_joypad_vibration(pad, LEFT).unwrap();
    assert_eq!(device.lock().take_events(), []);
}

#[test]
fn 検出し直しても振動を続ける() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(1);
    let device = joypads.plug_force_feedback();
    let dx = active(common::builder());
    dx.start_joypad_vibration(Joypad::Pad1, 1000, None, LEFT)
        .unwrap();
    dx.start_joypad_vibration(Joypad::Pad2, 500, None, None)
        .unwrap();
    joypads.take_speeds(1);
    device.lock().take_events();
    // 前に別の装置が増えて、番号がずれても、同じ装置が振動する。
    joypads.plug_xinput(0);
    dx.re_setup_joypad().unwrap();
    assert_eq!(dx.joypad_num(), Ok(3));
    assert_eq!(joypads.take_speeds(0), [(0, 0)]);
    assert_eq!(joypads.take_speeds(1), [(0, 0), (65535, 0)]);
    let events = device.lock().take_events();
    assert_eq!(events.last(), Some(&Event::Play(0, 10000)), "{events:?}");
    dx.stop_joypad_vibration(Joypad::Pad3, None).unwrap();
    assert_eq!(device.lock().playing, [false; 2]);
}

#[test]
fn 同じ製品の装置を見分けて振動を続ける() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let devices = [joypads.plug_force_feedback(), joypads.plug_force_feedback()];
    let dx = active(common::builder());
    dx.start_joypad_vibration(Joypad::Pad2, 1000, None, None)
        .unwrap();
    dx.re_setup_joypad().unwrap();
    assert_eq!(devices[0].lock().playing, [false; 2]);
    assert_eq!(devices[1].lock().playing, [true; 2]);
}

#[test]
fn 検出し直しても状態は変わらない() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(1);
    joypads.set_xinput(1, buttons(0x1000));
    let device = joypads.plug_direct(1);
    device.lock().state.rgbButtons[1] = 0x80;
    let dx = start(common::builder());
    let state = |pad| dx.joypad_input_state(pad);
    // 状態を取得するのは、`process_message`だけである。
    joypads.set_xinput(1, buttons(0));
    device.lock().state.rgbButtons[1] = 0;
    joypads.plug_xinput(0);
    joypads.set_xinput(0, buttons(0x2000));
    dx.re_setup_joypad().unwrap();
    assert_eq!(state(Joypad::Pad1), Ok(JoypadInput::default()));
    assert_eq!(state(Joypad::Pad2), Ok(JoypadInput::BUTTON_1));
    let raw = dx.joypad_xinput_state(Joypad::Pad2).unwrap();
    assert!(raw.buttons.is_pressed(XInputButton::A));
    assert_eq!(state(Joypad::Pad3), Ok(JoypadInput::BUTTON_2));
    dx.set_use_joypad_vibration_flag(false).unwrap();
    assert_eq!(state(Joypad::Pad2), Ok(JoypadInput::BUTTON_1));
    process(&dx);
    assert_eq!(state(Joypad::Pad1), Ok(JoypadInput::BUTTON_2));
    assert_eq!(state(Joypad::Pad2), Ok(JoypadInput::default()));
    assert_eq!(state(Joypad::Pad3), Ok(JoypadInput::default()));
}

#[test]
fn 標準の機能の装置を検出し直しても状態は変わらない() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let set = |buttons| {
        let state = JOYINFOEX {
            dwButtons: buttons,
            ..centered()
        };
        let device = (multimedia(0, 4), Some(state));
        joypads.lock().multimedia.insert(2, device);
        // 番号で装置を見分けることも確かめる。
        let other = (multimedia(0, 4), Some(centered()));
        joypads.lock().multimedia.insert(3, other);
    };
    set(1);
    let dx = start(common::builder().joypad_not_direct_input_flag(true));
    set(2);
    let first = (multimedia(0, 4), Some(centered()));
    joypads.lock().multimedia.insert(0, first);
    dx.re_setup_joypad().unwrap();
    let pad = Joypad::Pad2;
    assert_eq!(dx.joypad_input_state(pad), Ok(JoypadInput::BUTTON_1));
    for other in [Joypad::Pad1, Joypad::Pad3] {
        assert_eq!(dx.joypad_input_state(other), Ok(JoypadInput::default()));
    }
    process(&dx);
    assert_eq!(dx.joypad_input_state(pad), Ok(JoypadInput::BUTTON_2));
}

#[test]
fn 振動を止められないと止め直す() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    let device = joypads.plug_force_feedback();
    let dx = active(common::builder());
    let pads = [Joypad::Pad1, Joypad::Pad2];
    for pad in pads {
        dx.start_joypad_vibration(pad, 1000, None, LEFT).unwrap();
    }
    let set_error = |error| {
        joypads.lock().xinput[0].as_mut().unwrap().vibration_error = error;
        device.lock().vibration_error = error;
    };
    joypads.take_speeds(0);
    device.lock().take_events();
    set_error(Some(E_FAIL));
    let begin = Instant::now();
    for pad in pads {
        dx.stop_joypad_vibration(pad, None).unwrap();
    }
    process(&dx);
    // 間隔を空けて、止め直す。
    assert_eq!(joypads.take_speeds(0), [(0, 0)]);
    assert_eq!(device.lock().take_events(), [Event::Stop(0)]);
    set_error(None);
    let (mut speeds, mut events) = (Vec::new(), Vec::new());
    while speeds.is_empty() || events.is_empty() {
        assert!(begin.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(5));
        process(&dx);
        speeds.extend(joypads.take_speeds(0));
        events.extend(device.lock().take_events());
    }
    assert!(begin.elapsed() >= Duration::from_secs(1));
    assert_eq!((speeds, events), (vec![(0, 0)], vec![Event::Stop(0)]));
    assert_eq!(device.lock().playing, [false; 2]);
    // 止めた後は、設定し直さない。
    std::thread::sleep(Duration::from_millis(1100));
    process(&dx);
    assert_eq!(joypads.take_speeds(0), []);
    assert_eq!(device.lock().take_events(), []);
}

#[test]
fn 振動を止められないまま手放しても止め直す() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    let set_error = |error| joypads.lock().xinput[0].as_mut().unwrap().vibration_error = error;
    let dx = active(common::builder());
    let start = || dx.start_joypad_vibration(Joypad::Pad1, 1000, None, None);
    let stop = || dx.stop_joypad_vibration(Joypad::Pad1, None);
    // 手放すときも失敗すると、検出した後に止める。
    start().unwrap();
    set_error(Some(E_FAIL));
    stop().unwrap();
    joypads.take_speeds(0);
    dx.re_setup_joypad().unwrap();
    assert_eq!(joypads.take_speeds(0), [(0, 0); 2]);
    // 終了するときも、間隔を空けずに止め直す。
    start().unwrap();
    stop().unwrap();
    joypads.take_speeds(0);
    dx.end().unwrap();
    assert_eq!(joypads.take_speeds(0), [(0, 0)]);
}

#[test]
fn 振動の状態は1秒ごとに調べる() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let device = joypads.plug_force_feedback();
    let dx = active(common::builder());
    dx.start_joypad_vibration(Joypad::Pad1, 1000, None, LEFT)
        .unwrap();
    device.lock().take_events();
    let begin = Instant::now();
    while device.lock().status_count == 0 {
        assert!(begin.elapsed() < Duration::from_secs(20));
        process(&dx);
        std::thread::sleep(Duration::from_millis(5));
    }
    let checked = Instant::now();
    for _ in 0..10 {
        process(&dx);
    }
    // 処理が遅れると、その間に1回ずつ増える。
    let limit = 1 + checked.elapsed().as_secs() as usize + 1;
    let count = device.lock().status_count;
    assert!((1..=limit).contains(&count), "{count}");
    assert_eq!(device.lock().take_events(), []);
}

#[test]
fn 振動を使わない設定() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    let device = joypads.plug_force_feedback();
    let dx = active(common::builder());
    let start = |pad| dx.start_joypad_vibration(pad, 1000, None, None);
    start(Joypad::Pad1).unwrap();
    start(Joypad::Pad2).unwrap();
    joypads.take_speeds(0);
    dx.set_use_joypad_vibration_flag(false).unwrap();
    // 手放すときと、検出した後に止める。
    assert_eq!(joypads.take_speeds(0), [(0, 0); 2]);
    process(&dx);
    // 装置を占有しない。
    assert_eq!(device.lock().level, SHARED);
    for pad in [Joypad::Pad1, Joypad::Pad2] {
        assert_eq!(start(pad), Err(InputError::JoypadUnsupported.into()));
    }
    // 使う設定に戻しても、前の振動は続けない。
    dx.set_use_joypad_vibration_flag(true).unwrap();
    process(&dx);
    assert_eq!(joypads.take_speeds(0), [(0, 0)]);
    assert_eq!(device.lock().level, EXCLUSIVE);
    assert_eq!(device.lock().playing, [false; 2]);
    start(Joypad::Pad1).unwrap();
    dx.end().unwrap();

    device.lock().take_events();
    let dx = active(common::builder().use_joypad_vibration_flag(false));
    let expected = [Event::Level(SHARED)];
    assert_eq!(device.lock().take_events(), expected);
    let result = dx.start_joypad_vibration(Joypad::Pad1, 1, None, LEFT);
    assert_eq!(result, Err(InputError::JoypadUnsupported.into()));
}

#[test]
fn 何か入力されているかを調べる() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    joypads.plug_xinput(1);
    joypads.set_xinput(1, buttons(0x0001));
    let dx = active(common::builder());
    let hit = Some(HitInput::Pad(Joypad::Pad2, JoypadInput::UP));
    for check in [
        CheckInput::PAD,
        CheckInput::ALL,
        CheckInput::PAD | CheckInput::MOUSE,
    ] {
        assert_eq!(dx.check_hit_key_all(check), Ok(hit));
    }
    for check in [CheckInput::KEY, CheckInput::MOUSE] {
        assert_eq!(dx.check_hit_key_all(check), Ok(None));
    }
    // キーを先に調べる。
    let keyboard = Keyboard::press(&[VK_X]);
    process(&dx);
    assert_eq!(
        dx.check_hit_key_all(CheckInput::ALL),
        Ok(Some(HitInput::Key(KeyInput::X)))
    );
    drop(keyboard);
    // 非アクティブの間も調べる。
    send(&dx, WM_ACTIVATE, 0);
    process(&dx);
    assert_eq!(dx.check_hit_key_all(CheckInput::ALL), Ok(hit));
    // 番号が小さいジョイパッドを先に調べる。
    joypads.set_xinput(0, buttons(0x1000));
    process(&dx);
    let hit = Some(HitInput::Pad(Joypad::Pad1, JoypadInput::BUTTON_1));
    assert_eq!(dx.check_hit_key_all(CheckInput::ALL), Ok(hit));
}

/// 左ボタンを押した状態にして、マウスの入力が見つかるようにする。
fn press_mouse(dx: &Dx) -> (Keyboard, Option<HitInput>) {
    let keyboard = Keyboard::press(&[VK_LBUTTON]);
    process(dx);
    let begin = Instant::now();
    // 動かした直後に、Windowsがカーソルを前の位置へ戻すことがある。
    loop {
        dx.set_mouse_point(5, 5).unwrap();
        std::thread::sleep(Duration::from_millis(1));
        let hit = dx.check_hit_key_all(CheckInput::MOUSE).unwrap();
        if dx.mouse_point() == Ok((5, 5)) && matches!(hit, Some(HitInput::Mouse(_))) {
            return (keyboard, hit);
        }
        assert!(begin.elapsed() < Duration::from_secs(20), "{hit:?}");
    }
}

#[test]
fn ジョイパッドをマウスより先に調べる() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    let dx = active(common::builder());
    let (_keyboard, mouse) = press_mouse(&dx);
    assert_eq!(dx.check_hit_key_all(CheckInput::ALL), Ok(mouse));
    joypads.set_xinput(0, buttons(0x1000));
    process(&dx);
    let hit = Some(HitInput::Pad(Joypad::Pad1, JoypadInput::BUTTON_1));
    assert_eq!(dx.check_hit_key_all(CheckInput::ALL), Ok(hit));
}

#[test]
fn 状態を取得できない装置があってもほかの入力を調べる() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    let device = joypads.plug_direct(1);
    let other = joypads.plug_direct(2);
    let last = joypads.plug_direct(3);
    let dx = active(common::builder());
    device.lock().read_error = Some(E_FAIL);
    last.lock().read_error = Some(E_NOTIMPL);
    process(&dx);
    let check = |check| dx.check_hit_key_all(check);
    // 何も入力されていなければ、最初の失敗を返す。
    assert_eq!(os_code(check(CheckInput::PAD)), E_FAIL.0);
    assert_eq!(check(CheckInput::KEY), Ok(None));
    let (keyboard, mouse) = press_mouse(&dx);
    assert_eq!(check(CheckInput::ALL), Ok(mouse));
    drop(keyboard);
    process(&dx);
    assert_eq!(os_code(check(CheckInput::ALL)), E_FAIL.0);
    // 待つ関数は、待つのをやめる。やめなければ、ウィンドウを閉じて終わらせる。
    let close = common::poster(&dx, WM_CLOSE, 0);
    let (done, finished) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        if finished.recv_timeout(Duration::from_secs(20)).is_err() {
            close();
        }
    });
    let result = dx.wait_key();
    done.send(()).unwrap();
    thread.join().unwrap();
    assert_eq!(os_code(result), E_FAIL.0);
    other.lock().state.rgbButtons[0] = 0x80;
    process(&dx);
    let hit = Some(HitInput::Pad(Joypad::Pad2, JoypadInput::BUTTON_1));
    assert_eq!(check(CheckInput::ALL), Ok(hit));
}

#[test]
fn ジョイパッドの入力を待つ() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    joypads.set_xinput(0, buttons(0x1000));
    let dx = active(common::builder());
    // 呼んだときに押されていたボタンは、離して押し直すまで待つ。
    let fake = joypads.clone();
    // 見つけられなければ、ウィンドウを閉じて待つのをやめる。
    let close = common::poster(&dx, WM_CLOSE, 0);
    let (done, finished) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let reads = || fake.lock().xinput[0].as_ref().unwrap().reads;
        let begin = Instant::now();
        // それぞれの状態を、2回は取得させてから、次に進む。
        for state in [buttons(0x1000), buttons(0)] {
            fake.set_xinput(0, state);
            let first = reads();
            while reads() < first + 2 && begin.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        fake.set_xinput(0, buttons(0x2000));
        if finished.recv_timeout(Duration::from_secs(20)).is_err() {
            close();
        }
    });
    let hit = HitInput::Pad(Joypad::Pad1, JoypadInput::BUTTON_2);
    let result = dx.wait_key();
    done.send(()).unwrap();
    assert_eq!(result, Ok(Some(hit)));
    thread.join().unwrap();
}

#[test]
fn 入力の準備をし直すと状態を消す() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    joypads.set_xinput(0, buttons(0x1000));
    let dx = start(common::builder());
    let pad = Joypad::Pad1;
    joypads.plug_direct(1);
    dx.re_setup_input_system().unwrap();
    assert_eq!(dx.joypad_num(), Ok(2));
    assert_eq!(dx.joypad_input_state(pad), Ok(JoypadInput::default()));
    process(&dx);
    assert_eq!(dx.joypad_input_state(pad), Ok(JoypadInput::BUTTON_1));
}

/// ジョイパッドの、すべての関数の結果を調べる。
fn for_each(dx: &Dx, check: impl Fn(Result<(), Error>)) {
    let pad = Joypad::Pad1;
    check(dx.joypad_num().map(drop));
    check(dx.joypad_button_num(pad).map(drop));
    check(dx.joypad_input_state(pad).map(drop));
    check(dx.joypad_analog_input(pad).map(drop));
    check(dx.joypad_analog_input_right(pad).map(drop));
    check(dx.joypad_direct_input_state(pad).map(drop));
    check(dx.check_joypad_xinput(pad).map(drop));
    check(dx.joypad_type(pad).map(drop));
    check(dx.joypad_xinput_state(pad).map(drop));
    check(dx.set_joypad_input_to_key_input(pad, JoypadInput::A, &[]));
    check(dx.set_joypad_dead_zone(pad, 0.5));
    check(dx.joypad_dead_zone(pad).map(drop));
    check(dx.set_joypad_default_dead_zone_all(0.5));
    check(dx.joypad_default_dead_zone_all().map(drop));
    check(dx.start_joypad_vibration(pad, 1, None, None));
    check(dx.stop_joypad_vibration(pad, None));
    check(dx.joypad_pov_state(pad, 0).map(drop));
    check(dx.re_setup_joypad());
    check(dx.set_use_joypad_vibration_flag(false));
    check(dx.set_use_xinput_flag(false));
    check(dx.set_joypad_not_direct_input_flag(true));
    check(dx.joypad_guid(pad).map(drop));
    check(dx.joypad_name(pad).map(drop));
}

#[test]
fn 入力かウィンドウを使わない設定ではエラーになる() {
    let _lock = common::lock();
    let joypads = Joypads::install();
    joypads.plug_xinput(0);
    let dx = start(common::builder().not_input(true));
    for_each(&dx, |result| {
        assert_eq!(result, Err(InputError::Disabled.into()));
    });
    dx.end().unwrap();
    let dx = start(common::builder().not_win(true));
    for_each(&dx, |result| {
        assert_eq!(result, Err(WindowError::Disabled.into()));
    });
    assert_eq!(joypads.lock().direct_input_count, 0);
}

/// 偽の装置を使わずに、OSの機能を呼べることだけを確かめる。
#[test]
fn 実際の装置を検出する() {
    let _lock = common::lock();
    for not_direct_input in [false, true] {
        let dx = start(common::builder().joypad_not_direct_input_flag(not_direct_input));
        assert!(dx.joypad_num().unwrap() <= 16);
        for pad in &Joypad::ALL[..dx.joypad_num().unwrap()] {
            dx.joypad_direct_input_state(*pad).unwrap();
        }
    }
}

#[test]
fn 状態の既定値は中央である() {
    // 偽の装置が、何も操作していない状態から始まることを確かめる。
    let _lock = common::lock();
    let joypads = Joypads::install();
    let device = joypads.plug_direct(1);
    assert_eq!(device.lock().state, neutral());
    let dx = start(common::builder());
    assert_eq!(
        dx.joypad_direct_input_state(Joypad::Pad1),
        Ok(JoypadDirectInputState::default())
    );
}
