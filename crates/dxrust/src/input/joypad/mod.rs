//! ジョイパッドの入力と振動。
//!
//! 状態は、メインループの1回ごとに`Inner::update_joypads`がまとめて取得する。

mod api;
mod device;
mod state;
mod vibration;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use dxrust_core::Error as CoreError;
use windows::core::GUID;

pub use self::{
    api::JoypadApi,
    state::{
        Joypad,
        JoypadDirectInputState,
        JoypadInput,
        JoypadInputType,
        JoypadXInputState,
        XInputButton,
        XInputButtons,
    },
    vibration::JoypadMotor,
};
use self::{
    api::System,
    device::{Pad, detect, text},
    state::{DeadZone, KeyMap, override_axes},
    vibration::{check_power, split},
};
use super::keyboard::KeyInput;
use crate::{Dx, DxBuilder, Error, InputError, app::Inner};

/// ジョイパッドの設定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct JoypadConfig {
    not_direct_input: bool,
    use_xinput: bool,
    use_xbox_controller_direct_input: bool,
    use_vibration: bool,
    /// 個別に設定していない番号の、無効な範囲。
    dead_zone: f64,
}

impl Default for JoypadConfig {
    fn default() -> Self {
        Self {
            not_direct_input: false,
            use_xinput: true,
            use_xbox_controller_direct_input: false,
            use_vibration: true,
            dead_zone: DeadZone::default().get(),
        }
    }
}

impl JoypadConfig {
    pub(super) fn validate(&self) -> Result<(), CoreError> {
        DeadZone::new(self.dead_zone).map(drop)
    }
}

/// 初期化後の、ジョイパッドの状態。
pub(super) struct JoypadState {
    api: Rc<dyn JoypadApi>,
    config: Cell<JoypadConfig>,
    /// 接続されているジョイパッド。番号の順に並ぶ。
    pads: RefCell<Vec<Rc<Pad>>>,
    /// 番号ごとに設定した、無効な範囲。
    dead_zones: Cell<[Option<f64>; Joypad::ALL.len()]>,
    keys: RefCell<KeyMap>,
    /// 装置の構成が変わった後、まだ検出し直していないか。
    pub(super) is_changed: Cell<bool>,
}

impl JoypadState {
    pub(super) fn new(config: JoypadConfig) -> Self {
        #[cfg(feature = "testing")]
        let api = crate::testing::joypad_api().unwrap_or_else(|| Rc::new(System));
        #[cfg(not(feature = "testing"))]
        let api = Rc::new(System);
        Self {
            api,
            config: Cell::new(config),
            pads: RefCell::default(),
            dead_zones: Cell::default(),
            keys: RefCell::default(),
            is_changed: Cell::default(),
        }
    }

    /// 取得した状態を消す。
    pub(super) fn clear(&self) {
        for pad in self.pads.borrow().iter() {
            pad.clear();
        }
    }

    /// 装置を手放す。振動は止まる。
    pub(super) fn release(&self) {
        // 装置を手放す間は、借用を残さない。
        let pads = self.pads.take();
        drop(pads);
    }

    fn dead_zone(&self, pad: Joypad) -> f64 {
        let own = self.dead_zones.get()[pad as usize];
        own.unwrap_or(self.config.get().dead_zone)
    }

    /// 接続されているジョイパッドを返す。
    fn find(&self, pad: Joypad) -> Option<Rc<Pad>> {
        self.pads.borrow().get(pad as usize).cloned()
    }

    fn get(&self, pad: Joypad) -> Result<Rc<Pad>, InputError> {
        self.find(pad).ok_or(InputError::JoypadNotConnected)
    }

    /// 接続されていなければ、何も入力されていない状態を返す。
    fn state(&self, pad: Joypad) -> Result<JoypadDirectInputState, InputError> {
        match self.find(pad) {
            Some(pad) => Ok(pad.state()?.input),
            None => Ok(JoypadDirectInputState::default()),
        }
    }

    /// 接続されていて、何か入力されている最初のジョイパッドを返す。なければ、状態を取得できなかった
    /// ジョイパッドの、最初の原因を返す。
    pub(super) fn find_hit(&self) -> Result<Option<(Joypad, JoypadInput)>, InputError> {
        let mut result = Ok(None);
        for pad in Joypad::ALL {
            match self.state(pad).map(|state| JoypadInput::from_state(&state)) {
                Ok(input) if !input.is_empty() => return Ok(Some((pad, input))),
                Ok(_) => {}
                // 1台の失敗で、ほかの装置の入力を見逃さない。
                Err(error) => result = result.and(Err(error)),
            }
        }
        result
    }
}

impl Inner {
    fn joypad(&self) -> Result<&JoypadState, Error> {
        Ok(&self.input()?.joypad)
    }

    /// 装置を検出し直す。同じ装置では、取得した状態を残し、振動を続ける。
    ///
    /// 失敗したときは、ジョイパッドが1つもない状態になる。
    pub(super) fn set_up_joypads(&self) -> Result<(), Error> {
        let window = self.window.hwnd()?;
        let joypad = self.joypad()?;
        let old = joypad.pads.take();
        let snapshots: Vec<_> = old.iter().map(|pad| pad.snapshot()).collect();
        // 同じ装置を占有できるように、先に手放す。
        drop(old);
        let config = joypad.config.get();
        // 検出の途中に変わったときは、次の機会に検出し直す。
        joypad.is_changed.set(false);
        let detected = detect(&joypad.api, &config, window).inspect_err(|_| {
            joypad.is_changed.set(true);
        })?;
        for pad in &detected.pads {
            if let Some(old) = snapshots.iter().find(|old| old.is_of(pad)) {
                pad.take_over(old, config.use_vibration);
            }
        }
        joypad.pads.replace(detected.pads);
        self.update_joypad_vibration();
        for failure in detected.failures {
            self.log.add_system(format_args!("{failure}"))?;
        }
        Ok(())
    }

    /// 振動の時間を進め、アクティブかどうかに合わせて、装置に設定する。
    pub(crate) fn update_joypad_vibration(&self) {
        let Ok(joypad) = self.joypad() else {
            return;
        };
        let pads = joypad.pads.borrow().clone();
        let active = self.window.is_active();
        let always_run = self.window.always_runs();
        let now = Instant::now();
        for pad in pads {
            pad.update_vibration(active, always_run, now);
        }
    }

    /// 状態を取得する。装置の構成が変わっていれば、先に検出し直す。
    pub(super) fn update_joypads(&self) -> Result<(), Error> {
        let joypad = self.joypad()?;
        if joypad.is_changed.get() {
            self.set_up_joypads()?;
        }
        let pads = joypad.pads.borrow().clone();
        for (number, pad) in Joypad::ALL.into_iter().zip(pads) {
            pad.update(DeadZone::new(joypad.dead_zone(number))?);
        }
        Ok(())
    }

    /// 設定を変えて、装置を検出し直す。失敗したときは、設定を元に戻す。
    fn change_joypad_config(&self, change: impl FnOnce(&mut JoypadConfig)) -> Result<(), Error> {
        let joypad = self.joypad()?;
        self.window.hwnd()?;
        let old = joypad.config.get();
        let mut config = old;
        change(&mut config);
        if config == old {
            return Ok(());
        }
        joypad.config.set(config);
        let result = self.set_up_joypads();
        if joypad.is_changed.get() && result.is_err() {
            joypad.config.set(old);
        }
        result
    }

    fn start_joypad_vibration(
        &self,
        pad: Joypad,
        power: u32,
        time: Option<Duration>,
        motor: Option<JoypadMotor>,
    ) -> Result<(), Error> {
        let joypad = self.joypad()?;
        check_power(power)?;
        let pad = joypad.get(pad)?;
        let powers = match motor {
            Some(motor) => vec![(motor, power)],
            None => JoypadMotor::ALL.into_iter().zip(split(power)).collect(),
        };
        let now = Instant::now();
        let mut vibration = pad.vibration.get();
        let mut supported = false;
        for (motor, power) in powers {
            if pad.supports_vibration(motor) {
                vibration.start(motor, power, time, now);
                supported = true;
            }
        }
        if !supported || !joypad.config.get().use_vibration {
            return Err(InputError::JoypadUnsupported.into());
        }
        pad.vibration.set(vibration);
        self.update_joypad_vibration();
        Ok(())
    }

    fn stop_joypad_vibration(&self, pad: Joypad, motor: Option<JoypadMotor>) -> Result<(), Error> {
        let Some(pad) = self.joypad()?.find(pad) else {
            return Ok(());
        };
        let mut vibration = pad.vibration.get();
        for target in JoypadMotor::ALL {
            if motor.is_none_or(|motor| motor == target) {
                vibration.stop(target);
            }
        }
        pad.vibration.set(vibration);
        self.update_joypad_vibration();
        Ok(())
    }
}

/// ジョイパッドの種類です。`DX_PADTYPE_XBOX_360`などに当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum JoypadType {
    /// ほかの種類です。
    Other,
    /// Xbox 360のコントローラーです。
    Xbox360,
    /// Xbox Oneのコントローラーです。XInputで使うジョイパッドは、すべてこの種類とします。
    XboxOne,
    /// DUALSHOCK 3です。
    DualShock3,
    /// DUALSHOCK 4です。
    DualShock4,
    /// DualSenseです。
    DualSense,
    /// Nintendo SwitchのJoy-Con(L)です。
    SwitchJoyConL,
    /// Nintendo SwitchのJoy-Con(R)です。
    SwitchJoyConR,
    /// Nintendo SwitchのProコントローラーです。
    SwitchProController,
    /// Nintendo Switchの、HORIのホリパッドです。
    SwitchHoriPad,
}

impl JoypadType {
    /// 製品の番号とベンダーの番号を、上位と下位の16ビットに並べた値から作る。
    fn from_product(product: u32) -> Self {
        match product {
            0x028E_045E => Self::Xbox360,
            0x02FF_045E => Self::XboxOne,
            0x0268_054C => Self::DualShock3,
            0x05C4_054C | 0x09CC_054C => Self::DualShock4,
            0x0CE6_054C => Self::DualSense,
            0x2006_057E => Self::SwitchJoyConL,
            0x2007_057E => Self::SwitchJoyConR,
            0x2009_057E => Self::SwitchProController,
            0x00C1_0F0D | 0x00DC_0F0D => Self::SwitchHoriPad,
            _ => Self::Other,
        }
    }
}

/// ジョイパッドの名前です。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct JoypadName {
    /// 登録されている名前です。
    pub instance: String,
    /// 製品の名前です。
    pub product: String,
}

/// DirectInputでの、ジョイパッドのGUIDです。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct JoypadGuid {
    /// 装置ごとに異なるGUIDです。
    pub instance: GUID,
    /// 製品ごとに異なるGUIDです。
    pub product: GUID,
}

/// XInputの装置の名前。原典の値。
const XINPUT_NAME: &str = "Controller (XBOX 360 For Windows)";

/// ジョイパッドの設定です。
impl DxBuilder {
    /// ジョイパッドにDirectInputを使わないかを設定します。
    /// [`Dx::set_joypad_not_direct_input_flag`]を参照してください。
    ///
    /// 既定値の`false`では、DirectInputを使えないと[`DxBuilder::init`]が[`Error::Input`]を返します。
    pub fn joypad_not_direct_input_flag(mut self, not_use: bool) -> Self {
        self.input.joypad.not_direct_input = not_use;
        self
    }

    /// ジョイパッドにXInputを使うかを設定します。[`Dx::set_use_xinput_flag`]を参照してください。
    pub fn use_xinput_flag(mut self, use_xinput: bool) -> Self {
        self.input.joypad.use_xinput = use_xinput;
        self
    }

    /// XInputで使うジョイパッドを、DirectInputでも使うかを設定します。
    /// `SetUseXboxControllerDirectInputFlag`に当たります。
    ///
    /// 既定値は`false`です。`true`にすると、1つの装置に2つの番号が付きます。
    pub fn use_xbox_controller_direct_input_flag(mut self, use_both: bool) -> Self {
        self.input.joypad.use_xbox_controller_direct_input = use_both;
        self
    }

    /// ジョイパッドの振動を使うかを設定します。
    /// [`Dx::set_use_joypad_vibration_flag`]を参照してください。
    pub fn use_joypad_vibration_flag(mut self, use_vibration: bool) -> Self {
        self.input.joypad.use_vibration = use_vibration;
        self
    }

    /// すべてのジョイパッドの、スティックとトリガーの無効な範囲を設定します。
    /// [`Dx::set_joypad_default_dead_zone_all`]を参照してください。
    ///
    /// 0.0から1.0の値でなければ、[`DxBuilder::init`]が`Error`を返します。
    pub fn joypad_default_dead_zone_all(mut self, zone: f64) -> Self {
        self.input.joypad.dead_zone = zone;
        self
    }
}

/// ジョイパッドの関数です。
///
/// 状態は[`Dx::process_message`]が取得し、次に呼ぶまで変わりません。ウィンドウが非アクティブの間も取得します。
/// 接続と切断は[`Dx::process_message`]が調べ、番号を付け直します。
///
/// [`Dx::re_setup_joypad`]と、設定を変える関数でジョイパッドを検出し直しても、同じ装置を同じ方法で使うなら、
/// 状態は変わりません。ほかのジョイパッドは、次に[`Dx::process_message`]を呼ぶまで、何も入力されていない
/// ものとします。
///
/// # Errors
///
/// どの関数も、入力を使わない設定のときは[`Error::Input`]を、ウィンドウを使わない設定のときは
/// [`Error::Window`]を返します。装置から状態を取得できなかったときは、そのジョイパッドの状態を返す関数が
/// [`Error::Input`]を返します。接続が切れたときは失敗とせず、何も入力されていないものとします。
/// Windowsの標準の機能を使うときは、原因を区別できないため、どの失敗も接続が切れたものとします。
impl Dx {
    /// 接続されているジョイパッドの数を返します。`GetJoypadNum`に当たります。
    ///
    /// 番号は[`Joypad::Pad1`]から順に付きます。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn joypad_num(&self) -> Result<usize, Error> {
        Ok(self.enter().joypad()?.pads.borrow().len())
    }

    /// ジョイパッドのボタンの数を返します。`GetJoypadButtonNum`に当たります。
    ///
    /// XInputで使うジョイパッドでは、いつも16です。
    ///
    /// # Errors
    ///
    /// 接続されていないときは[`InputError::JoypadNotConnected`]。ほかは[`Dx::joypad_num`]と同じです。
    pub fn joypad_button_num(&self, pad: Joypad) -> Result<usize, Error> {
        Ok(self.enter().joypad()?.get(pad)?.buttons())
    }

    /// 押されている方向とボタンを返します。`GetJoypadInputState`に当たります。
    ///
    /// 方向は、X軸とY軸か、1つ目のハットスイッチ(方向キー)で決まります。`input_type`に
    /// [`JoypadInputType::Key`]か[`JoypadInputType::KeyPad`]を渡すと、対応するキーも調べます。
    /// 既定では、[`Joypad::Pad1`]だけに次のキーが対応します。[`Dx::set_joypad_input_to_key_input`]で変えられます。
    ///
    /// | 入力 | キー |
    /// |---|---|
    /// | 上、下、左、右 | 矢印キーと、テンキーの8、2、4、6 |
    /// | ボタン1から10 | Z、X、C、A、S、D、Q、W、Esc、スペース |
    ///
    /// 接続されていないジョイパッドは、何も押されていないものとします。
    ///
    /// # Errors
    ///
    /// 状態を取得できなかったときは[`Error::Input`]。ほかは[`Dx::joypad_num`]と同じです。
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use dxrust::{Dx, Joypad, JoypadInput, JoypadInputType};
    ///
    /// # fn example(dx: &Dx) -> Result<(), dxrust::Error> {
    /// // 1番目のジョイパッドと、キーボードのどちらでも操作できるようにする。
    /// let input = dx.joypad_input_state(JoypadInputType::KeyPad(Joypad::Pad1))?;
    /// if input.contains(JoypadInput::BUTTON_1) {
    ///     dx.start_joypad_vibration(Joypad::Pad1, 1000, None, None).ok();
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn joypad_input_state(
        &self,
        input_type: impl Into<JoypadInputType>,
    ) -> Result<JoypadInput, Error> {
        let input_type = input_type.into();
        let input = self.enter().input()?;
        let mut state = match input_type.pad() {
            Some(pad) => JoypadInput::from_state(&input.joypad.state(pad)?),
            None => JoypadInput::default(),
        };
        if let Some(pad) = input_type.key_pad() {
            state |= input.joypad.keys.borrow().input(pad, input.keys.get());
        }
        Ok(state)
    }

    /// 左スティックの、横と縦の傾きを返します。`GetJoypadAnalogInput`に当たります。
    ///
    /// どちらも-1000から1000で、右と下が正です。[`JoypadInputType::Key`]か[`JoypadInputType::KeyPad`]を渡すと、
    /// 矢印キーかテンキーの8、2、4、6を押したときに、いっぱいに倒した値になります。キーの対応を変えても、
    /// これらのキーは変わりません。接続されていなければ`(0, 0)`を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::joypad_input_state`]と同じです。
    pub fn joypad_analog_input(
        &self,
        input_type: impl Into<JoypadInputType>,
    ) -> Result<(i32, i32), Error> {
        let input_type = input_type.into();
        let input = self.enter().input()?;
        let mut axes = (0, 0);
        if let Some(pad) = input_type.pad() {
            let state = input.joypad.state(pad)?;
            axes = (state.x, state.y);
        }
        if input_type.key_pad().is_some() {
            axes = override_axes(axes, input.keys.get());
        }
        Ok(axes)
    }

    /// 右スティックの、横と縦の傾きを返します。`GetJoypadAnalogInputRight`に当たります。
    ///
    /// どちらも-1000から1000で、右と下が正です。XInputで使うジョイパッドではX軸の回転とY軸の回転を、
    /// ほかではZ軸とZ軸の回転を返します。接続されていなければ`(0, 0)`を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::joypad_input_state`]と同じです。
    pub fn joypad_analog_input_right(&self, pad: Joypad) -> Result<(i32, i32), Error> {
        let Some(pad) = self.enter().joypad()?.find(pad) else {
            return Ok((0, 0));
        };
        let state = pad.state().map_err(InputError::from)?.input;
        Ok(if pad.uses_xinput() {
            (state.rx, state.ry)
        } else {
            (state.z, state.rz)
        })
    }

    /// すべての軸とボタンの状態を返します。`GetJoypadDirectInputState`に当たります。
    ///
    /// DirectInputで使わないジョイパッドの状態も、同じ形にして返します。
    ///
    /// # Errors
    ///
    /// 接続されていないときは[`InputError::JoypadNotConnected`]。ほかは[`Dx::joypad_input_state`]と同じです。
    pub fn joypad_direct_input_state(&self, pad: Joypad) -> Result<JoypadDirectInputState, Error> {
        let pad = self.enter().joypad()?.get(pad)?;
        Ok(pad.state().map_err(InputError::from)?.input)
    }

    /// XInputで使うジョイパッドかを返します。`CheckJoypadXInput`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::joypad_button_num`]と同じです。
    pub fn check_joypad_xinput(&self, pad: Joypad) -> Result<bool, Error> {
        Ok(self.enter().joypad()?.get(pad)?.uses_xinput())
    }

    /// ジョイパッドの種類を返します。`GetJoypadType`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::joypad_button_num`]と同じです。
    pub fn joypad_type(&self, pad: Joypad) -> Result<JoypadType, Error> {
        let pad = self.enter().joypad()?.get(pad)?;
        if pad.uses_xinput() {
            return Ok(JoypadType::XboxOne);
        }
        let product = pad.product();
        Ok(product.map_or(JoypadType::Other, JoypadType::from_product))
    }

    /// XInputで得た、変換していない状態を返します。`GetJoypadXInputState`に当たります。
    ///
    /// # Errors
    ///
    /// - 接続されていないときは[`InputError::JoypadNotConnected`]。
    /// - XInputで使うジョイパッドでなければ[`InputError::JoypadUnsupported`]。
    ///
    /// ほかは[`Dx::joypad_input_state`]と同じです。
    pub fn joypad_xinput_state(&self, pad: Joypad) -> Result<JoypadXInputState, Error> {
        let pad = self.enter().joypad()?.get(pad)?;
        if !pad.uses_xinput() {
            return Err(InputError::JoypadUnsupported.into());
        }
        let state = pad.state().map_err(InputError::from)?;
        Ok(state.xinput.unwrap_or_default())
    }

    /// ハットスイッチ(方向キー)の向きを返します。`GetJoypadPOVState`に当たります。
    ///
    /// 向きは、上を0とした時計回りの角度の100倍です。右は9000、下は18000、左は27000です。
    /// 押されていないときと、接続されていないときは`None`を返します。`pov`は0から3です。
    ///
    /// # Errors
    ///
    /// `pov`が4以上のときは[`Error::Core`]。ほかは[`Dx::joypad_input_state`]と同じです。
    pub fn joypad_pov_state(&self, pad: Joypad, pov: usize) -> Result<Option<u32>, Error> {
        let state = self.enter().joypad()?.state(pad)?;
        let Some(value) = state.pov.get(pov) else {
            return Err(CoreError::invalid_argument("pov", "3以下にしてください").into());
        };
        Ok(*value)
    }

    /// 方向やボタンに対応するキーを設定します。`SetJoypadInputToKeyInput`に当たります。
    ///
    /// `input`に含まれる方向とボタンのそれぞれを、`keys`のすべてに対応させます。前の対応は消えます。
    /// `keys`が空なら、対応するキーがなくなります。対応は、[`JoypadInputType::Key`]か
    /// [`JoypadInputType::KeyPad`]を渡した[`Dx::joypad_input_state`]で使います。
    /// [`JoypadInputType::Key`]は、[`Joypad::Pad1`]の対応を使います。
    ///
    /// # Errors
    ///
    /// [`Dx::joypad_num`]と同じです。
    pub fn set_joypad_input_to_key_input(
        &self,
        pad: Joypad,
        input: JoypadInput,
        keys: &[KeyInput],
    ) -> Result<(), Error> {
        let joypad = self.enter().joypad()?;
        joypad.keys.borrow_mut().set(pad, input, keys);
        Ok(())
    }

    /// 1つのジョイパッドの、スティックとトリガーの無効な範囲を設定します。`SetJoypadDeadZone`に当たります。
    ///
    /// 傾きの割合が`zone`以下なら、傾きがないものとします。ただし、いっぱいに倒したときは、`zone`が1.0でも
    /// 傾きがあるものとします。`zone`は0.0から1.0で、既定値は0.35です。次に
    /// [`Dx::process_message`]を呼ぶと反映されます。設定は番号ごとに保存し、接続されていなくても設定できます。
    ///
    /// # Errors
    ///
    /// `zone`が0.0から1.0でないときは[`Error::Core`]。ほかは[`Dx::joypad_num`]と同じです。
    pub fn set_joypad_dead_zone(&self, pad: Joypad, zone: f64) -> Result<(), Error> {
        let joypad = self.enter().joypad()?;
        let zone = DeadZone::new(zone)?;
        let mut zones = joypad.dead_zones.get();
        zones[pad as usize] = Some(zone.get());
        joypad.dead_zones.set(zones);
        Ok(())
    }

    /// 1つのジョイパッドの、無効な範囲を返します。`GetJoypadDeadZone`に当たります。
    ///
    /// [`Dx::set_joypad_dead_zone`]で設定していなければ、[`Dx::joypad_default_dead_zone_all`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::joypad_num`]と同じです。
    pub fn joypad_dead_zone(&self, pad: Joypad) -> Result<f64, Error> {
        Ok(self.enter().joypad()?.dead_zone(pad))
    }

    /// [`Dx::set_joypad_dead_zone`]で設定していない、すべてのジョイパッドの無効な範囲を設定します。
    /// `SetJoypadDefaultDeadZoneAll`に当たります。
    ///
    /// 後から接続したジョイパッドにも使います。値の範囲と、反映されるときは[`Dx::set_joypad_dead_zone`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::set_joypad_dead_zone`]と同じです。
    pub fn set_joypad_default_dead_zone_all(&self, zone: f64) -> Result<(), Error> {
        let joypad = self.enter().joypad()?;
        joypad.config.set(JoypadConfig {
            dead_zone: DeadZone::new(zone)?.get(),
            ..joypad.config.get()
        });
        Ok(())
    }

    /// 個別に設定していないジョイパッドの、無効な範囲を返します。
    /// `GetJoypadDefaultDeadZoneAll`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::joypad_num`]と同じです。
    pub fn joypad_default_dead_zone_all(&self) -> Result<f64, Error> {
        Ok(self.enter().joypad()?.config.get().dead_zone)
    }

    /// ジョイパッドを振動させます。`StartJoypadVibration`に当たります。
    ///
    /// - `power`: 強さです。0から1000で、0なら止めます。
    /// - `time`: 振動させる時間です。`None`なら、[`Dx::stop_joypad_vibration`]を呼ぶまで続けます。
    /// - `motor`: 振動させるモーターです。`None`なら、500以下では左のモーターを`power`の2倍の強さで使い、
    ///   500を超えると、右のモーターも超えた分の2倍の強さで使います。対応するモーターが片方だけなら、
    ///   もう片方の分は無視します。
    ///
    /// 振動の途中で呼ぶと、強さと時間を置き換えます。時間が過ぎた振動は、[`Dx::process_message`]の中で止まります。
    /// ウィンドウが非アクティブの間は止まり、時間だけが進みます。ただし、XInputで使うジョイパッドは、
    /// [`Dx::set_always_run_flag`]で`true`を設定していれば止まりません。
    ///
    /// DirectInputのジョイパッドを振動させるには、装置を占有する必要があります。ほかのアプリが占有していると、
    /// 成功を返しても振動しません。使えるようになると、振動し始めます。
    ///
    /// # Errors
    ///
    /// - `power`が1000を超えるときは[`Error::Core`]。
    /// - 接続されていないときは[`InputError::JoypadNotConnected`]。
    /// - 振動に対応していないときと、振動を使わない設定のときは[`InputError::JoypadUnsupported`]。
    ///
    /// ほかは[`Dx::joypad_num`]と同じです。
    pub fn start_joypad_vibration(
        &self,
        pad: Joypad,
        power: u32,
        time: Option<Duration>,
        motor: Option<JoypadMotor>,
    ) -> Result<(), Error> {
        self.enter().start_joypad_vibration(pad, power, time, motor)
    }

    /// ジョイパッドの振動を止めます。`StopJoypadVibration`に当たります。
    ///
    /// `motor`が`None`なら、両方のモーターを止めます。接続されていないときや、振動していないときは何もしません。
    ///
    /// # Errors
    ///
    /// [`Dx::joypad_num`]と同じです。
    pub fn stop_joypad_vibration(
        &self,
        pad: Joypad,
        motor: Option<JoypadMotor>,
    ) -> Result<(), Error> {
        self.enter().stop_joypad_vibration(pad, motor)
    }

    /// ジョイパッドを検出し直します。`ReSetupJoypad`に当たります。
    ///
    /// 接続や切断があると[`Dx::process_message`]が検出し直すため、普通は呼ぶ必要がありません。
    /// 無効な範囲とキーの対応は変わりません。同じ装置の振動は続きます。
    ///
    /// 準備できない装置があれば、それを除いて成功を返し、原因をログに書きます。
    ///
    /// # Errors
    ///
    /// - DirectInputが使えないときは[`Error::Input`]。ジョイパッドは1つもない状態になり、次に
    ///   [`Dx::process_message`]を呼ぶと、また検出します。
    /// - ウィンドウがないときは[`Error::Window`]。
    /// - ログに書けないときは[`Error::Log`]。
    pub fn re_setup_joypad(&self) -> Result<(), Error> {
        self.enter().set_up_joypads()
    }

    /// ジョイパッドの振動を使うかを設定します。`SetUseJoypadVibrationFlag`に当たります。
    ///
    /// 既定値は`true`です。`false`にすると、振動を止め、DirectInputの装置を占有しません。
    /// 設定を変えると、ジョイパッドを検出し直します。
    ///
    /// # Errors
    ///
    /// [`Dx::re_setup_joypad`]と同じです。検出できなかったときは、元の設定のままです。
    pub fn set_use_joypad_vibration_flag(&self, use_vibration: bool) -> Result<(), Error> {
        self.enter()
            .change_joypad_config(|config| config.use_vibration = use_vibration)
    }

    /// ジョイパッドにXInputを使うかを設定します。`SetUseXInputFlag`に当たります。
    ///
    /// 既定値は`true`です。`false`にすると、XInputに対応するジョイパッドもDirectInputで使います。
    /// 設定を変えると、ジョイパッドを検出し直します。
    ///
    /// # Errors
    ///
    /// [`Dx::set_use_joypad_vibration_flag`]と同じです。
    pub fn set_use_xinput_flag(&self, use_xinput: bool) -> Result<(), Error> {
        self.enter()
            .change_joypad_config(|config| config.use_xinput = use_xinput)
    }

    /// ジョイパッドにDirectInputを使わないかを設定します。DxLibで`SetUseDirectInputFlag( FALSE )`を呼んだときの、
    /// ジョイパッドの動作に当たります。
    ///
    /// 既定値は`false`です。`true`にすると、XInputで使わないジョイパッドには、Windowsの標準の機能を使います。
    /// その場合、振動、名前、GUIDは使えません。設定を変えると、ジョイパッドを検出し直します。
    ///
    /// # Errors
    ///
    /// [`Dx::set_use_joypad_vibration_flag`]と同じです。
    pub fn set_joypad_not_direct_input_flag(&self, not_use: bool) -> Result<(), Error> {
        self.enter()
            .change_joypad_config(|config| config.not_direct_input = not_use)
    }

    /// DirectInputでの、ジョイパッドのGUIDを返します。`GetJoypadGUID`に当たります。
    ///
    /// # Errors
    ///
    /// - 接続されていないときは[`InputError::JoypadNotConnected`]。
    /// - DirectInputで使うジョイパッドでなければ[`InputError::JoypadUnsupported`]。
    ///
    /// ほかは[`Dx::joypad_num`]と同じです。
    pub fn joypad_guid(&self, pad: Joypad) -> Result<JoypadGuid, Error> {
        let pad = self.enter().joypad()?.get(pad)?;
        let info = pad.info().ok_or(InputError::JoypadUnsupported)?;
        Ok(JoypadGuid {
            instance: info.guidInstance,
            product: info.guidProduct,
        })
    }

    /// ジョイパッドの名前を返します。`GetJoypadName`に当たります。
    ///
    /// XInputで使うジョイパッドでは、装置にかかわらず、どちらも`Controller (XBOX 360 For Windows)`です。
    ///
    /// # Errors
    ///
    /// - 接続されていないときは[`InputError::JoypadNotConnected`]。
    /// - XInputでもDirectInputでも使わないジョイパッドでは[`InputError::JoypadUnsupported`]。
    ///
    /// ほかは[`Dx::joypad_num`]と同じです。
    pub fn joypad_name(&self, pad: Joypad) -> Result<JoypadName, Error> {
        let pad = self.enter().joypad()?.get(pad)?;
        if pad.uses_xinput() {
            return Ok(JoypadName {
                instance: XINPUT_NAME.to_owned(),
                product: XINPUT_NAME.to_owned(),
            });
        }
        let info = pad.info().ok_or(InputError::JoypadUnsupported)?;
        Ok(JoypadName {
            instance: text(&info.tszInstanceName),
            product: text(&info.tszProductName),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 期待値は、`DxInputWin.cpp`の`GUID_…`の値。
    #[test]
    fn 製品の番号から種類を決める() {
        for (product, expected) in [
            (0x028E_045E, JoypadType::Xbox360),
            (0x02FF_045E, JoypadType::XboxOne),
            (0x0268_054C, JoypadType::DualShock3),
            (0x05C4_054C, JoypadType::DualShock4),
            (0x09CC_054C, JoypadType::DualShock4),
            (0x0CE6_054C, JoypadType::DualSense),
            (0x2006_057E, JoypadType::SwitchJoyConL),
            (0x2007_057E, JoypadType::SwitchJoyConR),
            (0x2009_057E, JoypadType::SwitchProController),
            (0x00C1_0F0D, JoypadType::SwitchHoriPad),
            (0x00DC_0F0D, JoypadType::SwitchHoriPad),
            (0x045E_028E, JoypadType::Other),
            (0, JoypadType::Other),
        ] {
            assert_eq!(JoypadType::from_product(product), expected, "{product:#X}");
        }
    }
}
