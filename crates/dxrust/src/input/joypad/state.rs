//! ジョイパッドの状態の型と、装置から得た値の変換。OSの関数を呼ばない。

use std::ops::{BitOr, BitOrAssign};

use dxrust_core::Error as CoreError;
use windows::Win32::{
    Devices::HumanInterfaceDevice::DIJOYSTATE,
    Media::Multimedia::{
        JOYCAPS_HASPOV,
        JOYCAPS_HASR,
        JOYCAPS_HASU,
        JOYCAPS_HASV,
        JOYCAPS_HASZ,
        JOYINFOEX,
    },
    UI::Input::XboxController::XINPUT_GAMEPAD,
};

use super::super::keyboard::{HitKeys, KeyInput, is_down};

/// 軸の最大値。原典の`DIRINPUT_MAX`。
const AXIS_MAX: i32 = 1000;

/// 装置から得る、スティックの軸の最大値。最小値は`-RAW_AXIS_MAX`とする。
pub(super) const RAW_AXIS_MAX: i32 = 32767;

/// ジョイパッドの番号です。DxLibの`DX_INPUT_PAD1`などに当たります。
///
/// XInputで使うものが先で、その後にほかのものが、見つかった順に並びます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Joypad {
    /// 1番目のジョイパッドです。
    Pad1,
    /// 2番目のジョイパッドです。
    Pad2,
    /// 3番目のジョイパッドです。
    Pad3,
    /// 4番目のジョイパッドです。
    Pad4,
    /// 5番目のジョイパッドです。
    Pad5,
    /// 6番目のジョイパッドです。
    Pad6,
    /// 7番目のジョイパッドです。
    Pad7,
    /// 8番目のジョイパッドです。
    Pad8,
    /// 9番目のジョイパッドです。
    Pad9,
    /// 10番目のジョイパッドです。
    Pad10,
    /// 11番目のジョイパッドです。
    Pad11,
    /// 12番目のジョイパッドです。
    Pad12,
    /// 13番目のジョイパッドです。
    Pad13,
    /// 14番目のジョイパッドです。
    Pad14,
    /// 15番目のジョイパッドです。
    Pad15,
    /// 16番目のジョイパッドです。
    Pad16,
}

impl Joypad {
    /// すべての番号です。使える数の上限(`MAX_JOYPAD_NUM`)は16です。
    pub const ALL: [Self; 16] = [
        Self::Pad1,
        Self::Pad2,
        Self::Pad3,
        Self::Pad4,
        Self::Pad5,
        Self::Pad6,
        Self::Pad7,
        Self::Pad8,
        Self::Pad9,
        Self::Pad10,
        Self::Pad11,
        Self::Pad12,
        Self::Pad13,
        Self::Pad14,
        Self::Pad15,
        Self::Pad16,
    ];
}

/// 状態を調べる装置です。[`Dx::joypad_input_state`](crate::Dx::joypad_input_state)などに渡します。
///
/// [`Joypad`]からも変換できます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JoypadInputType {
    /// キーボードだけを調べます。[`Joypad::Pad1`]に対応させたキーを使います。`DX_INPUT_KEY`に当たります。
    Key,
    /// ジョイパッドだけを調べます。`DX_INPUT_PAD1`などに当たります。
    Pad(Joypad),
    /// ジョイパッドと、それに対応させたキーの、両方を調べます。`DX_INPUT_KEY_PAD1`などに当たります。
    KeyPad(Joypad),
}

impl JoypadInputType {
    /// 調べるジョイパッドを返す。
    pub(super) fn pad(self) -> Option<Joypad> {
        match self {
            Self::Key => None,
            Self::Pad(pad) | Self::KeyPad(pad) => Some(pad),
        }
    }

    /// キーを調べるなら、対応するキーを設定したジョイパッドの番号を返す。
    pub(super) fn key_pad(self) -> Option<Joypad> {
        match self {
            Self::Key => Some(Joypad::Pad1),
            Self::Pad(_) => None,
            Self::KeyPad(pad) => Some(pad),
        }
    }
}

impl From<Joypad> for JoypadInputType {
    fn from(pad: Joypad) -> Self {
        Self::Pad(pad)
    }
}

/// 押されている方向とボタンの集まりです。DxLibの`PAD_INPUT_DOWN`などの組み合わせに当たります。
///
/// `|`で組み合わせます。ボタンには、番号と文字の2通りの名前があります。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct JoypadInput(u32);

macro_rules! joypad_input {
    ($($name:ident = $bit:literal, $doc:literal;)*) => {
        impl JoypadInput {
            $(#[doc = $doc] pub const $name: Self = Self(1 << $bit);)*
        }

        /// 方向と、番号の付いたボタンの名前。ビットの順に並ぶ。
        #[cfg(test)]
        const NAMES: &[(&str, JoypadInput)] = &[$((stringify!($name), JoypadInput::$name)),*];
    };
}

joypad_input! {
    DOWN = 0, "下です。";
    LEFT = 1, "左です。";
    RIGHT = 2, "右です。";
    UP = 3, "上です。";
    BUTTON_1 = 4, "1番目のボタンです。";
    BUTTON_2 = 5, "2番目のボタンです。";
    BUTTON_3 = 6, "3番目のボタンです。";
    BUTTON_4 = 7, "4番目のボタンです。";
    BUTTON_5 = 8, "5番目のボタンです。";
    BUTTON_6 = 9, "6番目のボタンです。";
    BUTTON_7 = 10, "7番目のボタンです。";
    BUTTON_8 = 11, "8番目のボタンです。";
    BUTTON_9 = 12, "9番目のボタンです。";
    BUTTON_10 = 13, "10番目のボタンです。";
    BUTTON_11 = 14, "11番目のボタンです。";
    BUTTON_12 = 15, "12番目のボタンです。";
    BUTTON_13 = 16, "13番目のボタンです。";
    BUTTON_14 = 17, "14番目のボタンです。";
    BUTTON_15 = 18, "15番目のボタンです。";
    BUTTON_16 = 19, "16番目のボタンです。";
    BUTTON_17 = 20, "17番目のボタンです。";
    BUTTON_18 = 21, "18番目のボタンです。";
    BUTTON_19 = 22, "19番目のボタンです。";
    BUTTON_20 = 23, "20番目のボタンです。";
    BUTTON_21 = 24, "21番目のボタンです。";
    BUTTON_22 = 25, "22番目のボタンです。";
    BUTTON_23 = 26, "23番目のボタンです。";
    BUTTON_24 = 27, "24番目のボタンです。";
    BUTTON_25 = 28, "25番目のボタンです。";
    BUTTON_26 = 29, "26番目のボタンです。";
    BUTTON_27 = 30, "27番目のボタンです。";
    BUTTON_28 = 31, "28番目のボタンです。";
}

macro_rules! joypad_input_alias {
    ($($alias:ident = $name:ident;)*) => {
        impl JoypadInput {
            $(
                #[doc = concat!("[`JoypadInput::", stringify!($name), "`]の別名です。")]
                pub const $alias: Self = Self::$name;
            )*
        }

        #[cfg(test)]
        const ALIASES: &[(&str, JoypadInput)] = &[$((stringify!($alias), JoypadInput::$alias)),*];
    };
}

joypad_input_alias! {
    A = BUTTON_1;
    B = BUTTON_2;
    C = BUTTON_3;
    X = BUTTON_4;
    Y = BUTTON_5;
    Z = BUTTON_6;
    L = BUTTON_7;
    R = BUTTON_8;
    START = BUTTON_9;
    M = BUTTON_10;
    D = BUTTON_11;
    F = BUTTON_12;
    G = BUTTON_13;
    H = BUTTON_14;
    I = BUTTON_15;
    J = BUTTON_16;
    K = BUTTON_17;
    LL = BUTTON_18;
    N = BUTTON_19;
    O = BUTTON_20;
    P = BUTTON_21;
    RR = BUTTON_22;
    S = BUTTON_23;
    T = BUTTON_24;
    U = BUTTON_25;
    V = BUTTON_26;
    W = BUTTON_27;
    XX = BUTTON_28;
}

impl JoypadInput {
    /// 最初のボタンのビットの位置。
    const FIRST_BUTTON: usize = 4;

    /// `other`のどれかが押されているかを返します。
    ///
    /// DxLibの`GetJoypadInputState( … ) & PAD_INPUT_…`が0でないことに当たります。
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// `other`がすべて押されているかを返します。
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// 1つも押されていないかを返します。
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// DxLibの`GetJoypadInputState`が返す値と同じ並びのビットを返します。
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// 装置の状態から作る。
    pub(super) fn from_state(state: &JoypadDirectInputState) -> Self {
        let mut input = Self::default();
        let mut add = |condition: bool, value: Self| {
            if condition {
                input |= value;
            }
        };
        add(state.x < 0, Self::LEFT);
        add(state.x > 0, Self::RIGHT);
        add(state.y < 0, Self::UP);
        add(state.y > 0, Self::DOWN);
        let pov = state.pov[0];
        add(matches!(pov, Some(31500 | 0 | 4500)), Self::UP);
        add(matches!(pov, Some(4500 | 9000 | 13500)), Self::RIGHT);
        add(matches!(pov, Some(13500 | 18000 | 22500)), Self::DOWN);
        add(matches!(pov, Some(22500 | 27000 | 31500)), Self::LEFT);
        for (bit, pressed) in (Self::FIRST_BUTTON..32).zip(state.buttons) {
            add(pressed, Self(1 << bit));
        }
        input
    }
}

impl BitOr for JoypadInput {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for JoypadInput {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl std::fmt::Debug for JoypadInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let directions = ["Down", "Left", "Right", "Up"];
        let pressed = (0..32).filter(|bit| self.0 & (1 << bit) != 0);
        f.debug_set()
            .entries(pressed.map(|bit| match directions.get(bit) {
                Some(direction) => format_args!("{direction}").to_string(),
                None => format!("Button{}", bit - Self::FIRST_BUTTON + 1),
            }))
            .finish()
    }
}

/// ジョイパッドの、すべての軸とボタンの状態です。`DINPUT_JOYSTATE`に当たります。
///
/// スティックの軸は-1000から1000で、[`Dx::set_joypad_dead_zone`](crate::Dx::set_joypad_dead_zone)の
/// 範囲の内側は0です。右と下が正です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JoypadDirectInputState {
    /// X軸です。左スティックの横に当たります。
    pub x: i32,
    /// Y軸です。左スティックの縦に当たります。
    pub y: i32,
    /// Z軸です。XInputでは、左のトリガーで正、右のトリガーで負になります。
    pub z: i32,
    /// X軸の回転です。XInputでは、右スティックの横に当たります。
    pub rx: i32,
    /// Y軸の回転です。XInputでは、右スティックの縦に当たります。
    pub ry: i32,
    /// Z軸の回転です。
    pub rz: i32,
    /// 2つのスライダーです。0から65535です。DirectInputで使うときだけ変わります。
    pub slider: [i32; 2],
    /// 4つのハットスイッチ(方向キー)の向きです。値は[`Dx::joypad_pov_state`](crate::Dx::joypad_pov_state)と同じです。
    pub pov: [Option<u32>; 4],
    /// ボタンが押されているかです。
    pub buttons: [bool; 32],
}

impl JoypadDirectInputState {
    /// DirectInputで得た値から作る。軸の範囲は`RAW_AXIS_MAX`に合わせてあるものとする。
    pub(super) fn from_direct_input(raw: &DIJOYSTATE, zone: DeadZone) -> Self {
        Self {
            x: zone.axis(raw.lX),
            y: zone.axis(raw.lY),
            z: zone.axis(raw.lZ),
            rx: zone.axis(raw.lRx),
            ry: zone.axis(raw.lRy),
            rz: zone.axis(raw.lRz),
            slider: raw.rglSlider,
            pov: raw.rgdwPOV.map(pov),
            buttons: raw.rgbButtons.map(is_down),
        }
    }

    /// XInputで得た値から作る。縦の軸の向きは、DirectInputに合わせて反対にする。
    pub(super) fn from_xinput(raw: &XINPUT_GAMEPAD, zone: DeadZone) -> Self {
        let state = JoypadXInputState::new(raw);
        let is_pressed = |button| state.buttons.is_pressed(button);
        let mut buttons = [false; 32];
        for (pressed, button) in buttons.iter_mut().zip(XINPUT_TO_DIRECT_INPUT) {
            *pressed = is_pressed(button);
        }
        let pov = direction(
            is_pressed(XInputButton::DpadUp),
            is_pressed(XInputButton::DpadRight),
            is_pressed(XInputButton::DpadDown),
            is_pressed(XInputButton::DpadLeft),
        );
        Self {
            x: zone.axis(raw.sThumbLX.into()),
            y: -zone.axis(raw.sThumbLY.into()),
            z: zone.trigger(raw.bLeftTrigger) - zone.trigger(raw.bRightTrigger),
            rx: zone.axis(raw.sThumbRX.into()),
            ry: -zone.axis(raw.sThumbRY.into()),
            rz: 0,
            slider: [0; 2],
            pov: [pov, None, None, None],
            buttons,
        }
    }

    /// Windowsの標準の機能(`joyGetPosEx`)で得た値から作る。`caps`は、装置にある軸を表す`JOYCAPS_…`。
    pub(super) fn from_multimedia(raw: &JOYINFOEX, caps: u32, zone: DeadZone) -> Self {
        // 装置の値は0から65535で、中央は32768である。
        let axis = |value: u32| zone.axis(value.min(0xFFFF) as i32 - 0x8000);
        let optional = |flag: u32, value: u32| if caps & flag != 0 { axis(value) } else { 0 };
        let hat = pov(raw.dwPOV).filter(|_| caps & JOYCAPS_HASPOV != 0);
        let pressed = raw.dwButtons;
        Self {
            x: axis(raw.dwXpos),
            y: axis(raw.dwYpos),
            z: optional(JOYCAPS_HASZ, raw.dwZpos),
            rx: optional(JOYCAPS_HASU, raw.dwUpos),
            ry: optional(JOYCAPS_HASV, raw.dwVpos),
            rz: optional(JOYCAPS_HASR, raw.dwRpos),
            slider: [0; 2],
            pov: [hat, None, None, None],
            buttons: std::array::from_fn(|index| pressed & (1 << index) != 0),
        }
    }
}

/// XInputのボタンを、DirectInputのボタンの順に並べたもの。原典の`XInputButtonToDirectInputButtonNo`。
const XINPUT_TO_DIRECT_INPUT: [XInputButton; 10] = [
    XInputButton::A,
    XInputButton::B,
    XInputButton::X,
    XInputButton::Y,
    XInputButton::LeftShoulder,
    XInputButton::RightShoulder,
    XInputButton::Back,
    XInputButton::Start,
    XInputButton::LeftThumb,
    XInputButton::RightThumb,
];

/// 装置から得たハットスイッチの値を変換する。中央では、下位16ビットがすべて1になる。
fn pov(value: u32) -> Option<u32> {
    (value & 0xFFFF != 0xFFFF).then_some(value)
}

/// 方向キーの向きを、時計回りの角度の100倍で返す。反対の向きを同時に押したときの扱いは、原典に合わせる。
fn direction(up: bool, right: bool, down: bool, left: bool) -> Option<u32> {
    match (up, right, down, left) {
        (true, false, _, false) => Some(0),
        (true, true, _, _) => Some(4500),
        (false, true, false, _) => Some(9000),
        (_, true, true, _) => Some(13500),
        (_, false, true, false) => Some(18000),
        (_, _, true, true) => Some(22500),
        (false, _, false, true) => Some(27000),
        (true, _, _, true) => Some(31500),
        (false, false, false, false) => None,
    }
}

/// XInputのボタンです。DxLibの`XINPUT_BUTTON_A`などに当たります。値は、DxLibと同じ番号です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum XInputButton {
    /// 方向キーの上です。
    DpadUp = 0,
    /// 方向キーの下です。
    DpadDown = 1,
    /// 方向キーの左です。
    DpadLeft = 2,
    /// 方向キーの右です。
    DpadRight = 3,
    /// STARTボタンです。
    Start = 4,
    /// BACKボタンです。
    Back = 5,
    /// 左スティックの押し込みです。
    LeftThumb = 6,
    /// 右スティックの押し込みです。
    RightThumb = 7,
    /// LBボタンです。
    LeftShoulder = 8,
    /// RBボタンです。
    RightShoulder = 9,
    /// Aボタンです。
    A = 12,
    /// Bボタンです。
    B = 13,
    /// Xボタンです。
    X = 14,
    /// Yボタンです。
    Y = 15,
}

impl XInputButton {
    /// すべてのボタンです。番号の順に並びます。
    pub const ALL: [Self; 14] = [
        Self::DpadUp,
        Self::DpadDown,
        Self::DpadLeft,
        Self::DpadRight,
        Self::Start,
        Self::Back,
        Self::LeftThumb,
        Self::RightThumb,
        Self::LeftShoulder,
        Self::RightShoulder,
        Self::A,
        Self::B,
        Self::X,
        Self::Y,
    ];
}

/// 押されている、XInputのボタンの集まりです。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct XInputButtons(u16);

impl XInputButtons {
    /// [`XInputButton`]に対応するビット。
    const DEFINED: u16 = 0xF3FF;

    /// ボタンが押されているかを返します。
    pub fn is_pressed(self, button: XInputButton) -> bool {
        self.0 & (1 << button as u8) != 0
    }

    /// 1つも押されていないかを返します。
    pub fn is_empty(self) -> bool {
        self.iter().next().is_none()
    }

    /// 押されているボタンを、番号の順に返します。
    pub fn iter(self) -> impl Iterator<Item = XInputButton> {
        XInputButton::ALL
            .into_iter()
            .filter(move |button| self.is_pressed(*button))
    }
}

impl std::fmt::Debug for XInputButtons {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

/// XInputで得た、変換していない状態です。`XINPUT_STATE`に当たります。
///
/// 無効な範囲の設定の影響を受けません。スティックは、右と上が正です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JoypadXInputState {
    /// 押されているボタンです。
    pub buttons: XInputButtons,
    /// 左のトリガーです。0から255です。
    pub left_trigger: u8,
    /// 右のトリガーです。0から255です。
    pub right_trigger: u8,
    /// 左スティックの横です。-32768から32767です。
    pub thumb_lx: i16,
    /// 左スティックの縦です。-32768から32767です。
    pub thumb_ly: i16,
    /// 右スティックの横です。-32768から32767です。
    pub thumb_rx: i16,
    /// 右スティックの縦です。-32768から32767です。
    pub thumb_ry: i16,
}

impl JoypadXInputState {
    pub(super) fn new(raw: &XINPUT_GAMEPAD) -> Self {
        Self {
            // 番号の定義がないビットは除く。
            buttons: XInputButtons(raw.wButtons.0 & XInputButtons::DEFINED),
            left_trigger: raw.bLeftTrigger,
            right_trigger: raw.bRightTrigger,
            thumb_lx: raw.sThumbLX,
            thumb_ly: raw.sThumbLY,
            thumb_rx: raw.sThumbRX,
            thumb_ry: raw.sThumbRY,
        }
    }
}

/// スティックとトリガーの、入力がないものとする範囲。0.0から1.0。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DeadZone(f64);

impl DeadZone {
    pub(crate) fn new(zone: f64) -> Result<Self, CoreError> {
        if (0.0..=1.0).contains(&zone) {
            Ok(Self(zone))
        } else {
            Err(CoreError::invalid_argument(
                "zone",
                "0.0以上1.0以下にしてください",
            ))
        }
    }

    pub(super) fn get(self) -> f64 {
        self.0
    }

    /// 0から`max`の値を、無効な範囲の端が0、`max`が1000になるように変換する。
    fn scale(self, value: i32, max: i32) -> i32 {
        // 原典と同じく、65536を1とする固定小数点数で計算する。`max`は32767以下なので、あふれない。
        let dead = max * (self.0 * 65536.0) as i32 / 65536;
        if value >= max {
            AXIS_MAX
        } else if value <= dead {
            0
        } else {
            (value - dead) * AXIS_MAX / (max - dead)
        }
    }

    /// 中央が0の軸の値を、-1000から1000に変換する。
    fn axis(self, value: i32) -> i32 {
        let value = value.clamp(-RAW_AXIS_MAX, RAW_AXIS_MAX);
        value.signum() * self.scale(value.abs(), RAW_AXIS_MAX)
    }

    fn trigger(self, value: u8) -> i32 {
        self.scale(value.into(), u8::MAX.into())
    }
}

impl Default for DeadZone {
    fn default() -> Self {
        Self(0.35)
    }
}

/// ジョイパッドの入力に対応させた、キーボードのキー。
pub(super) struct KeyMap(Vec<[HitKeys; 32]>);

impl KeyMap {
    /// 押したものとする入力を返す。
    pub(super) fn input(&self, pad: Joypad, hit: HitKeys) -> JoypadInput {
        let bits = self.0[pad as usize]
            .iter()
            .enumerate()
            .filter(|(_, keys)| keys.intersects(hit))
            .map(|(bit, _)| 1 << bit);
        JoypadInput(bits.fold(0, |all, bit| all | bit))
    }

    /// `input`に含まれる方向とボタンのそれぞれを、`keys`に対応させる。
    pub(super) fn set(&mut self, pad: Joypad, input: JoypadInput, keys: &[KeyInput]) {
        let mut set = HitKeys::default();
        for key in keys {
            set.insert(*key);
        }
        for (bit, keys) in self.0[pad as usize].iter_mut().enumerate() {
            if input.0 & (1 << bit) != 0 {
                *keys = set;
            }
        }
    }
}

impl Default for KeyMap {
    /// 原典と同じく、1番目のジョイパッドだけに対応させる。
    fn default() -> Self {
        let mut map = Self(vec![Default::default(); Joypad::ALL.len()]);
        let table: [(JoypadInput, &[KeyInput]); 14] = [
            (JoypadInput::DOWN, &DOWN_KEYS),
            (JoypadInput::LEFT, &LEFT_KEYS),
            (JoypadInput::RIGHT, &RIGHT_KEYS),
            (JoypadInput::UP, &UP_KEYS),
            (JoypadInput::BUTTON_1, &[KeyInput::Z]),
            (JoypadInput::BUTTON_2, &[KeyInput::X]),
            (JoypadInput::BUTTON_3, &[KeyInput::C]),
            (JoypadInput::BUTTON_4, &[KeyInput::A]),
            (JoypadInput::BUTTON_5, &[KeyInput::S]),
            (JoypadInput::BUTTON_6, &[KeyInput::D]),
            (JoypadInput::BUTTON_7, &[KeyInput::Q]),
            (JoypadInput::BUTTON_8, &[KeyInput::W]),
            (JoypadInput::BUTTON_9, &[KeyInput::Escape]),
            (JoypadInput::BUTTON_10, &[KeyInput::Space]),
        ];
        for (input, keys) in table {
            map.set(Joypad::Pad1, input, keys);
        }
        map
    }
}

const DOWN_KEYS: [KeyInput; 2] = [KeyInput::NumPad2, KeyInput::Down];
const LEFT_KEYS: [KeyInput; 2] = [KeyInput::NumPad4, KeyInput::Left];
const RIGHT_KEYS: [KeyInput; 2] = [KeyInput::NumPad6, KeyInput::Right];
const UP_KEYS: [KeyInput; 2] = [KeyInput::NumPad8, KeyInput::Up];

/// 矢印キーとテンキーが押されていれば、スティックをいっぱいに倒した値に置き換える。
///
/// 反対の向きを同時に押したときは、原典と同じく右と上を優先する。
pub(super) fn override_axes((x, y): (i32, i32), hit: HitKeys) -> (i32, i32) {
    let any = |keys: [KeyInput; 2]| keys.into_iter().any(|key| hit.is_hit(key));
    let choose = |low, high, value| {
        if any(high) {
            AXIS_MAX
        } else if any(low) {
            -AXIS_MAX
        } else {
            value
        }
    };
    (
        choose(LEFT_KEYS, RIGHT_KEYS, x),
        -choose(DOWN_KEYS, UP_KEYS, -y),
    )
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::Input::XboxController::XINPUT_GAMEPAD_BUTTON_FLAGS;

    use super::*;

    const NO_ZONE: DeadZone = DeadZone(0.0);

    // 期待値は、`DxLib.h`の`PAD_INPUT_…`の値。
    #[test]
    fn 入力のビットが原典と一致する() {
        assert_eq!(NAMES.len(), 32);
        for (bit, (name, input)) in NAMES.iter().enumerate() {
            assert_eq!(input.bits(), 1 << bit, "{name}");
        }
        assert_eq!(NAMES[4], ("BUTTON_1", JoypadInput(0x10)));
        assert_eq!(NAMES[31], ("BUTTON_28", JoypadInput(0x8000_0000)));
        let expected = [
            "A", "B", "C", "X", "Y", "Z", "L", "R", "START", "M", "D", "F", "G", "H", "I", "J",
            "K", "LL", "N", "O", "P", "RR", "S", "T", "U", "V", "W", "XX",
        ];
        assert_eq!(ALIASES.len(), expected.len());
        for (index, (alias, expected)) in ALIASES.iter().zip(expected).enumerate() {
            assert_eq!(*alias, (expected, JoypadInput(0x10 << index)));
        }
    }

    #[test]
    fn 入力の集まりを調べる() {
        let input = JoypadInput::UP | JoypadInput::A | JoypadInput::XX;
        assert_eq!(input.bits(), 0x8000_0018);
        assert!(input.intersects(JoypadInput::A | JoypadInput::B));
        assert!(!input.contains(JoypadInput::A | JoypadInput::B));
        assert!(input.contains(JoypadInput::A | JoypadInput::UP));
        assert!(!input.intersects(JoypadInput::B));
        assert!(!input.is_empty());
        assert!(JoypadInput::default().is_empty());
        assert_eq!(format!("{input:?}"), r#"{"Up", "Button1", "Button28"}"#);
    }

    // 期待値は、原典の式を手で計算した値。0.35は、65536を1として22937になる。
    #[test]
    fn 軸の値を無効な範囲を除いて変換する() {
        let zone = DeadZone::default();
        // 32767 * 22937 / 65536 = 11468
        for (value, expected) in [
            (0, 0),
            (11468, 0),
            // (11490 - 11468) * 1000 / 21299 = 1
            (11489, 0),
            (11490, 1),
            // 10000 * 1000 / 21299 = 469
            (21468, 469),
            (32766, 999),
            (32767, 1000),
            // DirectInputの範囲の設定が効かなかった場合など
            (i32::MAX, 1000),
        ] {
            assert_eq!(zone.axis(value), expected, "{value}");
            assert_eq!(zone.axis(value.wrapping_neg()), -expected, "-{value}");
        }
        assert_eq!(zone.axis(-32768), -1000);
        assert_eq!(zone.axis(i32::MIN), -1000);
    }

    #[test]
    fn 無効な範囲が端の値() {
        // 1 * 1000 / 32767 = 0、33 * 1000 / 32767 = 1
        for (value, expected) in [(1, 0), (32, 0), (33, 1), (16384, 500), (32766, 999)] {
            assert_eq!(NO_ZONE.axis(value), expected, "{value}");
        }
        let full = DeadZone(1.0);
        assert_eq!(full.axis(32766), 0);
        assert_eq!(full.axis(32767), 1000);
        assert_eq!(full.axis(-32766), 0);
        assert_eq!(full.axis(-32768), -1000);
        // 原典のトリガーは255でも0になるが、スティックに合わせる。
        assert_eq!(full.trigger(254), 0);
        assert_eq!(full.trigger(255), 1000);
    }

    #[test]
    fn トリガーの値を変換する() {
        // 255 * 22937 / 65536 = 89
        let zone = DeadZone::default();
        // 1 * 1000 / 166 = 6、100 * 1000 / 166 = 602
        for (value, expected) in [
            (0, 0),
            (89, 0),
            (90, 6),
            (189, 602),
            (254, 993),
            (255, 1000),
        ] {
            assert_eq!(zone.trigger(value), expected, "{value}");
        }
    }

    #[test]
    fn 無効な範囲は0から1まで() {
        for zone in [0.0, 0.5, 1.0] {
            assert_eq!(DeadZone::new(zone).unwrap().get(), zone);
        }
        for zone in [-0.001, 1.001, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(DeadZone::new(zone).is_err(), "{zone}");
        }
    }

    #[test]
    fn direct_inputの値を変換する() {
        let mut raw = DIJOYSTATE {
            lX: 32767,
            lY: -32767,
            lZ: 21468,
            lRx: -21468,
            lRy: 11468,
            lRz: 32766,
            rglSlider: [1, 65535],
            rgdwPOV: [0, 0xFFFF_FFFF, 35999, 0x1_FFFF],
            rgbButtons: [0x7F; 32],
        };
        raw.rgbButtons[0] = 0x80;
        raw.rgbButtons[31] = 0xFF;
        let mut buttons = [false; 32];
        buttons[0] = true;
        buttons[31] = true;
        assert_eq!(
            JoypadDirectInputState::from_direct_input(&raw, DeadZone::default()),
            JoypadDirectInputState {
                x: 1000,
                y: -1000,
                z: 469,
                rx: -469,
                ry: 0,
                rz: 999,
                slider: [1, 65535],
                pov: [Some(0), None, Some(35999), None],
                buttons,
            }
        );
    }

    fn gamepad(buttons: u16) -> XINPUT_GAMEPAD {
        XINPUT_GAMEPAD {
            wButtons: XINPUT_GAMEPAD_BUTTON_FLAGS(buttons),
            ..Default::default()
        }
    }

    #[test]
    fn xinputの値を変換する() {
        let raw = XINPUT_GAMEPAD {
            bLeftTrigger: 189,
            bRightTrigger: 90,
            sThumbLX: 21468,
            sThumbLY: 32767,
            sThumbRX: -32768,
            sThumbRY: -21468,
            ..gamepad(0x1000)
        };
        let state = JoypadDirectInputState::from_xinput(&raw, DeadZone::default());
        let mut buttons = [false; 32];
        buttons[0] = true;
        assert_eq!(
            state,
            JoypadDirectInputState {
                x: 469,
                y: -1000,
                z: 602 - 6,
                rx: -1000,
                ry: 469,
                buttons,
                ..Default::default()
            }
        );
        assert_eq!(
            JoypadXInputState::new(&raw),
            JoypadXInputState {
                buttons: XInputButtons(0x1000),
                left_trigger: 189,
                right_trigger: 90,
                thumb_lx: 21468,
                thumb_ly: 32767,
                thumb_rx: -32768,
                thumb_ry: -21468,
            }
        );
    }

    // 期待値は、`DxLib.h`の`XINPUT_BUTTON_…`、`XInput.h`の`XINPUT_GAMEPAD_…`、
    // `DxInputWin.cpp`の`XInputButtonToDirectInputButtonNo`の値。
    #[test]
    fn xinputのボタンの対応が原典と一致する() {
        let table = [
            (XInputButton::DpadUp, 0x0001, None),
            (XInputButton::DpadDown, 0x0002, None),
            (XInputButton::DpadLeft, 0x0004, None),
            (XInputButton::DpadRight, 0x0008, None),
            (XInputButton::Start, 0x0010, Some(7)),
            (XInputButton::Back, 0x0020, Some(6)),
            (XInputButton::LeftThumb, 0x0040, Some(8)),
            (XInputButton::RightThumb, 0x0080, Some(9)),
            (XInputButton::LeftShoulder, 0x0100, Some(4)),
            (XInputButton::RightShoulder, 0x0200, Some(5)),
            (XInputButton::A, 0x1000, Some(0)),
            (XInputButton::B, 0x2000, Some(1)),
            (XInputButton::X, 0x4000, Some(2)),
            (XInputButton::Y, 0x8000, Some(3)),
        ];
        assert_eq!(table.map(|(button, ..)| button), XInputButton::ALL);
        for (button, bit, number) in table {
            let raw = gamepad(bit);
            let buttons = JoypadXInputState::new(&raw).buttons;
            assert!(buttons.iter().eq([button]), "{button:?}");
            assert!(!buttons.is_empty());
            let state = JoypadDirectInputState::from_xinput(&raw, NO_ZONE);
            let pressed: Vec<_> = (0..32).filter(|index| state.buttons[*index]).collect();
            assert_eq!(pressed, Vec::from_iter(number), "{button:?}");
        }
        // 番号の定義がないビットは、ボタンとしない。
        let unknown = JoypadXInputState::new(&gamepad(0x0C00)).buttons;
        assert!(unknown.is_empty());
        assert_eq!(unknown, XInputButtons::default());
        let all = JoypadXInputState::new(&gamepad(0xFFFF)).buttons;
        assert_eq!(all.iter().count(), 14);
        assert_eq!(format!("{:?}", XInputButtons(0x8001)), "{DpadUp, Y}");
    }

    /// 原典の`UpdateJoypadInputState_PF`の、方向キーの条件をそのまま書いたもの。
    fn original_direction(up: bool, right: bool, down: bool, left: bool) -> Option<u32> {
        if !left && up && !right {
            Some(0)
        } else if up && right {
            Some(4500)
        } else if !up && right && !down {
            Some(9000)
        } else if right && down {
            Some(13500)
        } else if !right && down && !left {
            Some(18000)
        } else if down && left {
            Some(22500)
        } else if !down && left && !up {
            Some(27000)
        } else if left && up {
            Some(31500)
        } else {
            None
        }
    }

    #[test]
    fn 方向キーのすべての組み合わせが原典と一致する() {
        for bits in 0..16_u16 {
            // XInputでは、上、下、左、右の順に並ぶ。
            let [up, down, left, right] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
            let state = JoypadDirectInputState::from_xinput(&gamepad(bits), NO_ZONE);
            let expected = original_direction(up, right, down, left);
            assert_eq!(state.pov, [expected, None, None, None], "{bits:#06b}");
        }
    }

    const ALL_CAPS: u32 = 0x1F;

    fn multimedia() -> JOYINFOEX {
        JOYINFOEX {
            dwXpos: 0,
            dwYpos: 0xFFFF,
            dwZpos: 0x8000 + 21468,
            dwRpos: 0x8000 - 21468,
            dwUpos: 0x8000 + 32766,
            dwVpos: 0x7FFF,
            dwButtons: 0x8000_0001,
            dwPOV: 9000,
            ..Default::default()
        }
    }

    #[test]
    fn 標準の機能の値を変換する() {
        let mut buttons = [false; 32];
        buttons[0] = true;
        buttons[31] = true;
        let all = JoypadDirectInputState {
            x: -1000,
            y: 1000,
            z: 469,
            rx: 999,
            ry: 0,
            rz: -469,
            slider: [0; 2],
            pov: [Some(9000), None, None, None],
            buttons,
        };
        let convert = |raw: &JOYINFOEX, caps| {
            JoypadDirectInputState::from_multimedia(raw, caps, DeadZone::default())
        };
        assert_eq!(convert(&multimedia(), ALL_CAPS), all);
        // 装置にない軸は使わない。
        let none = JoypadDirectInputState {
            z: 0,
            rx: 0,
            rz: 0,
            pov: [None; 4],
            ..all
        };
        assert_eq!(convert(&multimedia(), 0), none);
        for (caps, expected) in [
            (0x01, JoypadDirectInputState { z: 469, ..none }),
            (0x02, JoypadDirectInputState { rz: -469, ..none }),
            (0x04, JoypadDirectInputState { rx: 999, ..none }),
            (0x08, none),
            (
                0x10,
                JoypadDirectInputState {
                    pov: all.pov,
                    ..none
                },
            ),
        ] {
            assert_eq!(convert(&multimedia(), caps), expected, "{caps:#X}");
        }
        let mut raw = multimedia();
        raw.dwPOV = 0xFFFF;
        raw.dwVpos = 0;
        raw.dwXpos = u32::MAX;
        let state = convert(&raw, ALL_CAPS);
        assert_eq!((state.pov[0], state.ry, state.x), (None, -1000, 1000));
        assert_eq!(convert(&raw, !0x08).ry, 0);
    }

    #[test]
    fn 状態から押されている入力を求める() {
        let neutral = JoypadDirectInputState::default();
        assert!(JoypadInput::from_state(&neutral).is_empty());
        let with = |x, y| JoypadInput::from_state(&JoypadDirectInputState { x, y, ..neutral });
        assert_eq!(with(-1, 0), JoypadInput::LEFT);
        assert_eq!(with(1, 0), JoypadInput::RIGHT);
        assert_eq!(with(0, -1), JoypadInput::UP);
        assert_eq!(with(0, 1), JoypadInput::DOWN);
        assert_eq!(with(1000, 1000), JoypadInput::RIGHT | JoypadInput::DOWN);

        let hat = |pov| JoypadInput::from_state(&JoypadDirectInputState { pov, ..neutral });
        for (angle, expected) in [
            (0, JoypadInput::UP),
            (4500, JoypadInput::UP | JoypadInput::RIGHT),
            (9000, JoypadInput::RIGHT),
            (13500, JoypadInput::RIGHT | JoypadInput::DOWN),
            (18000, JoypadInput::DOWN),
            (22500, JoypadInput::DOWN | JoypadInput::LEFT),
            (27000, JoypadInput::LEFT),
            (31500, JoypadInput::LEFT | JoypadInput::UP),
            (1, JoypadInput::default()),
        ] {
            assert_eq!(hat([Some(angle), None, None, None]), expected, "{angle}");
        }
        // 2つ目以降のハットスイッチと、軸のうちXとYのほかは使わない。
        assert!(hat([None, Some(0), Some(0), Some(0)]).is_empty());
        let others = JoypadDirectInputState {
            z: 1000,
            rx: 1000,
            ry: 1000,
            rz: 1000,
            slider: [65535; 2],
            ..neutral
        };
        assert!(JoypadInput::from_state(&others).is_empty());

        for index in 0..32 {
            let mut state = neutral;
            state.buttons[index] = true;
            // 29番目以降のボタンには、`PAD_INPUT_…`がない。
            let expected = if index < 28 { 0x10 << index } else { 0 };
            assert_eq!(JoypadInput::from_state(&state).bits(), expected, "{index}");
        }
    }

    fn hit(keys: &[KeyInput]) -> HitKeys {
        let mut hit = HitKeys::default();
        for key in keys {
            hit.insert(*key);
        }
        hit
    }

    // 期待値は、`InitializeInputSystem_PF_Timing0`の対応表。
    #[test]
    fn 既定のキーの対応が原典と一致する() {
        let table = [
            (KeyInput::NumPad2, 0),
            (KeyInput::Down, 0),
            (KeyInput::NumPad4, 1),
            (KeyInput::Left, 1),
            (KeyInput::NumPad6, 2),
            (KeyInput::Right, 2),
            (KeyInput::NumPad8, 3),
            (KeyInput::Up, 3),
            (KeyInput::Z, 4),
            (KeyInput::X, 5),
            (KeyInput::C, 6),
            (KeyInput::A, 7),
            (KeyInput::S, 8),
            (KeyInput::D, 9),
            (KeyInput::Q, 10),
            (KeyInput::W, 11),
            (KeyInput::Escape, 12),
            (KeyInput::Space, 13),
        ];
        let map = KeyMap::default();
        for &key in KeyInput::ALL {
            let bit = table.iter().find(|(name, _)| *name == key);
            let expected = bit.map_or(0, |(_, bit)| 1 << bit);
            let input = map.input(Joypad::Pad1, hit(&[key]));
            assert_eq!(input.bits(), expected, "{key:?}");
            for pad in &Joypad::ALL[1..] {
                assert!(map.input(*pad, hit(&[key])).is_empty(), "{pad:?}");
            }
        }
    }

    #[test]
    fn キーの対応を変える() {
        let mut map = KeyMap::default();
        let input = JoypadInput::A | JoypadInput::XX;
        map.set(Joypad::Pad16, input, &[KeyInput::Apps, KeyInput::Escape]);
        assert_eq!(map.input(Joypad::Pad16, hit(&[KeyInput::Apps])), input);
        assert_eq!(map.input(Joypad::Pad16, hit(&[KeyInput::Escape])), input);
        assert!(map.input(Joypad::Pad15, hit(&[KeyInput::Apps])).is_empty());

        // 設定し直すと、前の対応は消える。
        map.set(Joypad::Pad1, JoypadInput::A, &[KeyInput::F1]);
        let both = hit(&[KeyInput::Z, KeyInput::X]);
        assert_eq!(map.input(Joypad::Pad1, both), JoypadInput::B);
        map.set(Joypad::Pad1, JoypadInput::B, &[]);
        assert!(map.input(Joypad::Pad1, both).is_empty());
    }

    #[test]
    fn キーでスティックの値を置き換える() {
        let value = (12, -34);
        for (keys, expected) in [
            (&[][..], value),
            (&[KeyInput::Left], (-1000, -34)),
            (&[KeyInput::NumPad4], (-1000, -34)),
            (&[KeyInput::Right], (1000, -34)),
            (&[KeyInput::NumPad6], (1000, -34)),
            (&[KeyInput::Up], (12, -1000)),
            (&[KeyInput::NumPad8], (12, -1000)),
            (&[KeyInput::Down], (12, 1000)),
            (&[KeyInput::NumPad2], (12, 1000)),
            (&[KeyInput::Left, KeyInput::Right], (1000, -34)),
            (&[KeyInput::Up, KeyInput::Down], (12, -1000)),
        ] {
            assert_eq!(override_axes(value, hit(keys)), expected, "{keys:?}");
        }
    }

    #[test]
    fn 調べる装置を分ける() {
        let pad = Joypad::Pad3;
        assert_eq!(JoypadInputType::from(pad), JoypadInputType::Pad(pad));
        for (kind, expected) in [
            (JoypadInputType::Key, (None, Some(Joypad::Pad1))),
            (JoypadInputType::Pad(pad), (Some(pad), None)),
            (JoypadInputType::KeyPad(pad), (Some(pad), Some(pad))),
        ] {
            assert_eq!((kind.pad(), kind.key_pad()), expected);
        }
        for (index, pad) in Joypad::ALL.into_iter().enumerate() {
            assert_eq!(pad as usize, index);
        }
    }
}
