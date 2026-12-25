//! キーボード、マウス、タッチ、ジョイパッドの入力。
//!
//! 状態は、メインループの1回ごとに`Inner::update_input`がまとめて取得する。履歴とホイールの回転量は、
//! ウィンドウメッセージが届いたときに記録する。

mod cursor;
mod direct_input;
pub(crate) mod joypad;
mod keyboard;
mod mouse;
mod touch;

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ops::BitOr,
    time::Duration,
};

use windows::Win32::{
    Foundation::LRESULT,
    UI::{
        Input::KeyboardAndMouse::GetKeyboardState,
        WindowsAndMessaging::{
            DBT_DEVNODES_CHANGED,
            WM_ACTIVATE,
            WM_ACTIVATEAPP,
            WM_DEVICECHANGE,
            WM_TOUCH,
        },
    },
};

pub(crate) use self::cursor::cursor_position;
use self::{
    cursor::Clip,
    direct_input::{DirectInput, DirectInputConfig},
    joypad::{JoypadConfig, JoypadState},
    mouse::{ButtonHistory, Wheel},
    touch::TouchState,
};
pub use self::{
    direct_input::DirectInputMouseMode,
    joypad::{
        Joypad,
        JoypadDirectInputState,
        JoypadGuid,
        JoypadInput,
        JoypadInputType,
        JoypadMotor,
        JoypadName,
        JoypadType,
        JoypadXInputState,
        XInputButton,
        XInputButtons,
    },
    keyboard::{HitKeyCounts, HitKeys, KeyInput},
    mouse::{MouseButton, MouseButtons, MouseInputLog, MouseInputLog2, MouseLogType},
    touch::{TouchInputData, TouchInputPoint},
};
use crate::{
    Dx,
    DxBuilder,
    Error,
    InputError,
    app::Inner,
    error::OsResultExt as _,
    window::Message,
};

/// `wait_key`で、状態を調べる間隔。
const WAIT_INTERVAL: Duration = Duration::from_millis(1);

/// 初期化前の、入力の設定。
#[derive(Debug, Clone, Default)]
pub(crate) struct InputConfig {
    not_input: bool,
    direct_input: DirectInputConfig,
    mouse_mode: DirectInputMouseMode,
    mouse_visible: Option<bool>,
    confine_mouse: bool,
    joypad: JoypadConfig,
}

impl InputConfig {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        Ok(self.joypad.validate()?)
    }
}

/// 初期化後の、入力の状態。
pub(crate) struct InputState {
    not_input: bool,
    direct_input_config: Cell<DirectInputConfig>,
    direct_input: RefCell<DirectInput>,
    mouse_mode: Cell<DirectInputMouseMode>,
    keys: Cell<HitKeys>,
    buttons: Cell<MouseButtons>,
    wheel: Cell<Wheel>,
    /// アクティブ状態が変わった後、DirectInputのホイールをまだ取得していないか。
    is_activation_changed: Cell<bool>,
    horizontal_wheel: Cell<Wheel>,
    clicks: RefCell<VecDeque<MouseInputLog>>,
    button_history: RefCell<ButtonHistory>,
    touch: RefCell<TouchState>,
    /// ライブラリが、ウィンドウをタッチの情報を受け取るようにしたか。
    registered_touch: Cell<bool>,
    /// 最後に得た、マウスカーソルの位置。描画画面の座標で表す。
    mouse_point: Cell<(i32, i32)>,
    /// マウスカーソルを表示するか。`None`なら、ウィンドウモードのときだけ表示する。
    mouse_visible: Cell<Option<bool>>,
    /// メニューを表示していても、カーソルを隠すか。
    ignores_menu: Cell<bool>,
    /// マウスカーソルを、クライアント領域の外に出さないか。
    confine_mouse: Cell<bool>,
    clip: Cell<Option<Clip>>,
    joypad: JoypadState,
}

impl InputState {
    pub(crate) fn new(config: &InputConfig) -> Self {
        Self {
            not_input: config.not_input,
            direct_input_config: Cell::new(config.direct_input),
            direct_input: RefCell::default(),
            mouse_mode: Cell::new(config.mouse_mode),
            keys: Cell::default(),
            buttons: Cell::default(),
            wheel: Cell::default(),
            is_activation_changed: Cell::default(),
            horizontal_wheel: Cell::default(),
            clicks: RefCell::default(),
            button_history: RefCell::default(),
            touch: RefCell::default(),
            registered_touch: Cell::default(),
            mouse_point: Cell::default(),
            mouse_visible: Cell::new(config.mouse_visible),
            ignores_menu: Cell::new(false),
            confine_mouse: Cell::new(config.confine_mouse),
            clip: Cell::default(),
            joypad: JoypadState::new(config.joypad),
        }
    }

    /// 取得した状態と履歴を消す。
    fn clear(&self) {
        self.keys.take();
        self.buttons.take();
        self.wheel.take();
        self.horizontal_wheel.take();
        self.clicks.take();
        self.button_history.take();
        self.touch.take();
        self.joypad.clear();
    }
}

impl Inner {
    /// 入力の状態を返す。入力かウィンドウを使わない設定なら`Error`にする。
    fn input(&self) -> Result<&InputState, Error> {
        self.window.check_enabled()?;
        if self.input.not_input {
            return Err(InputError::Disabled.into());
        }
        Ok(&self.input)
    }

    pub(crate) fn create_input(&self) -> Result<(), Error> {
        if self.input().is_err() {
            return Ok(());
        }
        self.register_touch_window()?;
        self.set_up_direct_input(self.input.direct_input_config.get())?;
        self.set_up_joypads()
    }

    /// 入力の装置と、カーソルの移動の制限を手放す。
    pub(crate) fn release_input(&self) {
        self.input.confine_mouse.set(false);
        self.update_clip();
        let devices = self.input.direct_input.take();
        drop(devices);
        self.input.joypad.release();
    }

    /// キー、マウスのボタン、ジョイパッドの状態を取得する。
    pub(crate) fn update_input(&self) -> Result<(), Error> {
        let Ok(input) = self.input() else {
            return Ok(());
        };
        let active = self.window.is_active();
        let mut state = [0; 256];
        if active {
            // SAFETY: `state`は書き込み可能である。
            unsafe { GetKeyboardState(&mut state) }
                .os("GetKeyboardState")
                .map_err(InputError::from)?;
        }
        let mut keys = HitKeys::from_keyboard_state(&state);
        // OSの状態は、メッセージを受け取ると変わる。DirectInputの状態はそれより先に変わることがあるため、
        // 履歴には使わない。
        let message_buttons = MouseButtons::from_keyboard_state(&state);
        let mut buttons = message_buttons;

        // 装置を操作する間は、借用を残さない。
        let direct_input = input.direct_input.borrow().clone();
        if let Some(direct) = direct_input.keyboard().map_err(InputError::from)? {
            let right_shift = keys.is_hit(KeyInput::RShift);
            keys = HitKeys::from_direct_input(&direct);
            // 右Shiftは、装置によって別の番号で届くため、OSの状態も使う。
            if right_shift {
                keys.insert(KeyInput::RShift);
            }
        }
        if let Some(direct) = direct_input.mouse().map_err(InputError::from)? {
            let always = input.mouse_mode.get() == DirectInputMouseMode::Always;
            if active || always {
                buttons = MouseButtons::from_direct_input(&direct.rgbButtons);
            }
            // 移動量には、非アクティブで待っていた間の分も含まれる。
            let is_changed = input.is_activation_changed.take();
            if always || active && !is_changed {
                input.wheel.update_with(|wheel| wheel.add(direct.lZ));
            }
        }

        input.keys.set(keys);
        input.buttons.set(buttons);
        self.complete_button_history(message_buttons)?;
        self.update_joypads()
    }

    fn check_hit_key_all(&self, check: CheckInput) -> Result<Option<HitInput>, Error> {
        let input = self.input()?;
        if check.contains(CheckInput::KEY) {
            let mut keys = input.keys.get().iter();
            if let Some(key) = keys.find(|key| !key.is_ignored_by_check_all()) {
                return Ok(Some(HitInput::Key(key)));
            }
        }
        let mut result = Ok(None);
        if check.contains(CheckInput::PAD) {
            match input.joypad.find_hit() {
                Ok(Some((pad, hit))) => return Ok(Some(HitInput::Pad(pad, hit))),
                Ok(None) => {}
                // ジョイパッドの失敗で、マウスの入力を見逃さない。
                Err(error) => result = Err(error.into()),
            }
        }
        if check.contains(CheckInput::MOUSE) {
            let buttons = input.buttons.get();
            if !buttons.is_empty() && self.window.is_active() && self.is_mouse_in_client()? {
                return Ok(Some(HitInput::Mouse(buttons)));
            }
        }
        result
    }
}

/// `Cell`の値を、取り出して変えてから戻す。
trait UpdateWith<T> {
    fn update_with(&self, change: impl FnOnce(&mut T));
}

impl<T: Default> UpdateWith<T> for Cell<T> {
    fn update_with(&self, change: impl FnOnce(&mut T)) {
        let mut value = self.take();
        change(&mut value);
        self.set(value);
    }
}

/// マウスとタッチのメッセージと、装置の構成が変わったことを知らせるメッセージを扱う。
pub(crate) fn handle_message(inner: &Inner, message: &Message) -> Option<LRESULT> {
    if let Some(result) = inner.handle_cursor(message) {
        return Some(result);
    }
    let input = inner.input().ok()?;
    match message.id {
        WM_TOUCH => return inner.handle_touch(message),
        WM_DEVICECHANGE if message.wparam.0 == DBT_DEVNODES_CHANGED as usize => {
            input.joypad.is_changed.set(true);
        }
        WM_ACTIVATE | WM_ACTIVATEAPP => input.is_activation_changed.set(true),
        _ => inner.handle_mouse(input, message),
    }
    None
}

/// [`Dx::check_hit_key_all`]で調べる入力の種類です。`DX_CHECKINPUT_KEY`などに当たります。
///
/// `|`で組み合わせます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CheckInput(u8);

impl CheckInput {
    /// キーボードを調べます。
    pub const KEY: Self = Self(1);
    /// ジョイパッドを調べます。
    pub const PAD: Self = Self(2);
    /// マウスのボタンを調べます。
    pub const MOUSE: Self = Self(4);
    /// すべての入力を調べます。対応する入力の種類が増えると、それも含みます。
    pub const ALL: Self = Self(Self::KEY.0 | Self::PAD.0 | Self::MOUSE.0);

    fn contains(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

impl BitOr for CheckInput {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// [`Dx::check_hit_key_all`]と[`Dx::wait_key`]が見つけた入力です。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HitInput {
    /// キーが押されています。複数あるときは、[`KeyInput::code`]が最も小さいキーです。
    Key(KeyInput),
    /// ジョイパッドの方向かボタンが押されています。複数あるときは、番号が最も小さいジョイパッドです。
    Pad(Joypad, JoypadInput),
    /// マウスのボタンが押されています。
    Mouse(MouseButtons),
}

/// 入力の設定です。
impl DxBuilder {
    /// 入力の状態を取得する機能を使わないかを設定します。`SetNotInputFlag`に当たります。
    ///
    /// `true`にすると、キー、マウス、タッチ、ジョイパッドの状態と履歴を取得する関数は[`InputError::Disabled`]を返します。
    /// マウスカーソルの表示と移動の関数は使えます。
    pub fn not_input(mut self, not_input: bool) -> Self {
        self.input.not_input = not_input;
        self
    }

    /// キーボードとマウスにDirectInputを使うかを設定します。
    /// [`Dx::set_use_direct_input_flag`]を参照してください。
    pub fn use_direct_input_flag(mut self, use_direct_input: bool) -> Self {
        self.input.direct_input.enabled = use_direct_input;
        self
    }

    /// キーボードだけDirectInputを使わないかを設定します。
    /// [`Dx::set_keyboard_not_direct_input_flag`]を参照してください。
    pub fn keyboard_not_direct_input_flag(mut self, not_use: bool) -> Self {
        self.input.direct_input.exclude_keyboard = not_use;
        self
    }

    /// DirectInputのキーボードを、ほかのアプリが使えないようにするかを設定します。
    /// `SetKeyExclusiveCooperativeLevelFlag`に当たります。既定値は`false`です。
    ///
    /// `true`にすると、ウィンドウが前面にある間だけキーの状態を取得します。その間、WindowsキーなどのOSの操作は
    /// 効きません。キーボードにDirectInputを使わない設定では、効果がありません。
    pub fn key_exclusive_cooperative_level_flag(mut self, exclusive: bool) -> Self {
        self.input.direct_input.exclusive_keyboard = exclusive;
        self
    }

    /// DirectInputのマウスの動作を設定します。[`Dx::set_direct_input_mouse_mode`]を参照してください。
    pub fn direct_input_mouse_mode(mut self, mode: DirectInputMouseMode) -> Self {
        self.input.mouse_mode = mode;
        self
    }

    /// マウスカーソルを表示するかを設定します。[`Dx::set_mouse_disp_flag`]を参照してください。
    pub fn mouse_disp_flag(mut self, visible: bool) -> Self {
        self.input.mouse_visible = Some(visible);
        self
    }

    /// マウスカーソルが、クライアント領域の外へ出られるかを設定します。
    /// [`Dx::set_valid_mouse_pointer_window_out_client_area_move_flag`]を参照してください。
    pub fn valid_mouse_pointer_window_out_client_area_move_flag(mut self, valid: bool) -> Self {
        self.input.confine_mouse = !valid;
        self
    }
}

/// 入力全体の関数です。
impl Dx {
    /// 何か入力されているかを調べ、最初に見つけた入力を返します。`CheckHitKeyAll`に当たります。
    ///
    /// キーボード、ジョイパッド、マウスの順に調べます。半角/全角、CapsLock、カナの各キーは調べません。
    /// ジョイパッドは、番号の順に[`Dx::joypad_input_state`]と同じ入力を調べます。マウスは、ウィンドウがアクティブで、
    /// カーソルがクライアント領域の中にあるときだけ調べます。
    ///
    /// # Errors
    ///
    /// - 入力を使わない設定のときと、カーソルの位置を取得できないときは[`Error::Input`]。
    /// - 状態を取得できないジョイパッドがあり、ほかに何も入力されていないときも[`Error::Input`]。
    /// - ウィンドウを使わない設定のときと、マウスを調べるときにウィンドウがなければ[`Error::Window`]。
    pub fn check_hit_key_all(&self, check: CheckInput) -> Result<Option<HitInput>, Error> {
        self.enter().check_hit_key_all(check)
    }

    /// 何か入力されるまで待ち、その入力を返します。`WaitKey`に当たります。
    ///
    /// すでに入力されているときは、いったんすべて離されてから、次の入力を待ちます。待つ間は
    /// [`Dx::process_message`]でメッセージを処理します。終了することが決まると、`None`を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::check_hit_key_all`]か[`Dx::process_message`]が失敗したときは、待つのをやめて、そのエラーを返します。
    /// 状態を取得できないジョイパッドがあるときも、ほかに何も入力されていなければ失敗します。
    pub fn wait_key(&self) -> Result<Option<HitInput>, Error> {
        // ウィンドウを使わない設定では、入力がないまま待ち続けるため、先に確かめる。
        self.enter().input()?;
        let mut released = false;
        while self.process_message()? {
            match self.check_hit_key_all(CheckInput::ALL)? {
                Some(hit) if released => return Ok(Some(hit)),
                Some(_) => {}
                None => released = true,
            }
            std::thread::sleep(WAIT_INTERVAL);
        }
        Ok(None)
    }

    /// 入力の装置を準備し直し、それまでの状態と履歴を消します。`ReSetupInputSystem`に当たります。
    ///
    /// ジョイパッドは[`Dx::re_setup_joypad`]と同じように検出し直します。
    ///
    /// 押されたままのキーとボタンは、次に[`Dx::process_message`]を呼ぶと、また押された状態になります。
    ///
    /// # Errors
    ///
    /// - 入力を使わない設定のときと、装置を準備できないときは[`Error::Input`]。準備できないときは、
    ///   キーボード、マウス、タッチの状態と履歴も消しません。
    /// - ウィンドウがないときは[`Error::Window`]。
    /// - 準備できないジョイパッドがあることを、ログに書けないときは[`Error::Log`]。
    pub fn re_setup_input_system(&self) -> Result<(), Error> {
        let inner = self.enter();
        let input = inner.input()?;
        inner.set_up_direct_input(input.direct_input_config.get())?;
        inner.set_up_joypads()?;
        input.clear();
        Ok(())
    }
}
