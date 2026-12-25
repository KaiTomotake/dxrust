//! マウスのボタン、ホイール、履歴。

use std::collections::VecDeque;

use windows::Win32::UI::{
    Input::KeyboardAndMouse::{VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2},
    WindowsAndMessaging::{
        WHEEL_DELTA,
        WM_LBUTTONDOWN,
        WM_LBUTTONUP,
        WM_MBUTTONDOWN,
        WM_MBUTTONUP,
        WM_MOUSEHWHEEL,
        WM_MOUSEWHEEL,
        WM_RBUTTONDOWN,
        WM_RBUTTONUP,
    },
};

use super::{InputState, UpdateWith as _, keyboard::is_down};
use crate::{Dx, Error, app::Inner, window::Message};

/// 履歴に残す数の上限。原典の`MOUSEINPUT_LOG_NUM`。
const LOG_LIMIT: usize = 64;

/// マウスのボタンです。`MOUSE_INPUT_LEFT`などに当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    /// 左ボタンです。
    Left,
    /// 右ボタンです。
    Right,
    /// 中央ボタンです。
    Middle,
    /// 4番目のボタンです。多くのマウスでは「戻る」に当たります。
    Button4,
    /// 5番目のボタンです。多くのマウスでは「進む」に当たります。
    Button5,
    /// 6番目のボタンです。DirectInputを使うときだけ取得できます。
    Button6,
    /// 7番目のボタンです。DirectInputを使うときだけ取得できます。
    Button7,
    /// 8番目のボタンです。DirectInputを使うときだけ取得できます。
    Button8,
}

impl MouseButton {
    const ALL: [Self; 8] = [
        Self::Left,
        Self::Right,
        Self::Middle,
        Self::Button4,
        Self::Button5,
        Self::Button6,
        Self::Button7,
        Self::Button8,
    ];
}

/// 押されているマウスのボタンの集まりです。[`Dx::mouse_input`]が返します。
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct MouseButtons(u8);

impl MouseButtons {
    /// ボタンが押されているかを返します。
    pub fn is_pressed(self, button: MouseButton) -> bool {
        self.0 & (1 << button as u8) != 0
    }

    /// 1つも押されていないかを返します。
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// 押されているボタンを順に返します。
    pub fn iter(self) -> impl Iterator<Item = MouseButton> {
        MouseButton::ALL
            .into_iter()
            .filter(move |button| self.is_pressed(*button))
    }

    /// `GetKeyboardState`の結果から作る。
    pub(super) fn from_keyboard_state(state: &[u8; 256]) -> Self {
        let keys = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2];
        Self::collect(keys.map(|key| state[usize::from(key.0)]))
    }

    /// DirectInputのマウスの状態から作る。
    pub(super) fn from_direct_input(state: &[u8; 8]) -> Self {
        Self::collect(*state)
    }

    fn collect<const N: usize>(states: [u8; N]) -> Self {
        let bits = states
            .into_iter()
            .enumerate()
            .map(|(index, state)| u8::from(is_down(state)) << index);
        Self(bits.fold(0, |all, bit| all | bit))
    }
}

impl std::fmt::Debug for MouseButtons {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

/// マウスのボタンを押した記録です。[`Dx::mouse_input_log`]が返します。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseInputLog {
    /// 押したボタンです。
    pub button: MouseButton,
    /// 押したときの、描画画面での位置(x, y)です。
    pub position: (i32, i32),
}

/// マウスのボタンを押したか、離したかを表します。`MOUSE_INPUT_LOG_DOWN`などに当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseLogType {
    /// ボタンを押しました。
    Down,
    /// ボタンを離しました。
    Up,
}

impl MouseLogType {
    fn opposite(self) -> Self {
        match self {
            Self::Down => Self::Up,
            Self::Up => Self::Down,
        }
    }
}

/// マウスのボタンを押したり離したりした記録です。[`Dx::mouse_input_log2`]が返します。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseInputLog2 {
    /// 押したか離したボタンです。
    pub button: MouseButton,
    /// 押したか、離したかです。
    pub log_type: MouseLogType,
    /// 操作したときの、描画画面での位置(x, y)です。
    ///
    /// ウィンドウの外で操作したことだけが分かり、位置が分からないときは`None`です。
    pub position: Option<(i32, i32)>,
}

/// ホイールの、まだ取得されていない回転量。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Wheel(i32);

impl Wheel {
    /// 回転量を加える。今までと逆に回したときは、数え直す。
    pub(super) fn add(&mut self, delta: i32) {
        self.0 = if self.0.signum() * delta.signum() < 0 {
            delta
        } else {
            self.0.saturating_add(delta)
        };
    }

    /// 1目盛りを1とする、端数を切り捨てた回転量を返す。`reset`なら、返した分だけを減らす。
    fn notches(&mut self, reset: bool) -> i32 {
        let notches = self.0 / WHEEL_DELTA as i32;
        if reset {
            self.0 %= WHEEL_DELTA as i32;
        }
        notches
    }

    /// 1目盛りを1とする回転量を返す。`reset`なら0に戻す。
    fn notches_f(&mut self, reset: bool) -> f32 {
        let notches = self.0 as f32 / WHEEL_DELTA as f32;
        if reset {
            self.0 = 0;
        }
        notches
    }
}

/// [`Dx::mouse_input_log2`]のための履歴。
#[derive(Debug, Default)]
pub(super) struct ButtonHistory {
    entries: VecDeque<Entry>,
    /// 左、右、中央の各ボタンの、最後の記録。履歴から取り出した後も残す。
    last: [Option<Last>; 3],
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    log: MouseInputLog2,
    /// メッセージが届かず、ボタンの状態から補った記録か。
    estimated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Last {
    log_type: MouseLogType,
    estimated: bool,
}

impl ButtonHistory {
    /// メッセージで届いた操作を加える。いっぱいなら何もしない。
    fn push(&mut self, button: MouseButton, log_type: MouseLogType, position: (i32, i32)) {
        match self.last[button as usize] {
            // 補った操作の本来のメッセージが遅れて届いた。同じ操作を2回記録しない。
            Some(last) if last.estimated && last.log_type == log_type => {
                self.confirm(button, position);
            }
            Some(last) if last.log_type == log_type => {
                // 対になる操作がウィンドウの外で行われた。
                self.add(button, log_type.opposite(), None, false);
                self.add(button, log_type, Some(position), false);
            }
            _ => self.add(button, log_type, Some(position), false),
        }
    }

    /// 補った記録を、届いたメッセージの内容に直す。
    fn confirm(&mut self, button: MouseButton, position: (i32, i32)) {
        if let Some(last) = &mut self.last[button as usize] {
            last.estimated = false;
        }
        // すでに取り出されていれば、直すものはない。
        let mut entries = self.entries.iter_mut().rev();
        if let Some(entry) = entries.find(|entry| entry.log.button == button)
            && entry.estimated
        {
            entry.log.position = Some(position);
            entry.estimated = false;
        }
    }

    /// 今のボタンの状態と、最後の記録が食い違うボタンの操作を補う。
    fn complete(&mut self, buttons: MouseButtons, position: (i32, i32)) {
        for button in Self::BUTTONS {
            if let Some(log_type) = self.missing(button, buttons) {
                self.add(button, log_type, Some(position), true);
            }
        }
    }

    /// 補う操作があるか。
    fn is_incomplete(&self, buttons: MouseButtons) -> bool {
        Self::BUTTONS
            .into_iter()
            .any(|button| self.missing(button, buttons).is_some())
    }

    const BUTTONS: [MouseButton; 3] = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];

    fn missing(&self, button: MouseButton, buttons: MouseButtons) -> Option<MouseLogType> {
        let was_down =
            self.last[button as usize].is_some_and(|last| last.log_type == MouseLogType::Down);
        match (was_down, buttons.is_pressed(button)) {
            (true, false) => Some(MouseLogType::Up),
            (false, true) => Some(MouseLogType::Down),
            _ => None,
        }
    }

    fn add(
        &mut self,
        button: MouseButton,
        log_type: MouseLogType,
        position: Option<(i32, i32)>,
        estimated: bool,
    ) {
        if self.entries.len() >= LOG_LIMIT {
            return;
        }
        let log = MouseInputLog2 {
            button,
            log_type,
            position,
        };
        self.entries.push_back(Entry { log, estimated });
        self.last[button as usize] = Some(Last {
            log_type,
            estimated,
        });
    }

    fn first(&mut self, delete: bool) -> Option<MouseInputLog2> {
        let entry = if delete {
            self.entries.pop_front()
        } else {
            self.entries.front().copied()
        };
        entry.map(|entry| entry.log)
    }
}

/// ボタンの操作を表すメッセージなら、その内容を返す。
fn button_operation(message: u32) -> Option<(MouseButton, MouseLogType)> {
    Some(match message {
        WM_LBUTTONDOWN => (MouseButton::Left, MouseLogType::Down),
        WM_RBUTTONDOWN => (MouseButton::Right, MouseLogType::Down),
        WM_MBUTTONDOWN => (MouseButton::Middle, MouseLogType::Down),
        WM_LBUTTONUP => (MouseButton::Left, MouseLogType::Up),
        WM_RBUTTONUP => (MouseButton::Right, MouseLogType::Up),
        WM_MBUTTONUP => (MouseButton::Middle, MouseLogType::Up),
        _ => return None,
    })
}

/// 2つの符号付き16ビットの値を取り出す。下位、上位の順に返す。
fn signed_words(value: usize) -> (i32, i32) {
    let low = value as u16 as i16;
    let high = (value >> 16) as u16 as i16;
    (low.into(), high.into())
}

impl Inner {
    pub(super) fn handle_mouse(&self, input: &InputState, message: &Message) {
        let rotation = signed_words(message.wparam.0).1;
        match message.id {
            // DirectInputを使うときは、その値を数える。
            WM_MOUSEWHEEL if !input.direct_input.borrow().uses_mouse() => {
                input.wheel.update_with(|wheel| wheel.add(rotation));
            }
            WM_MOUSEHWHEEL => {
                input
                    .horizontal_wheel
                    .update_with(|wheel| wheel.add(rotation));
            }
            id => {
                if let Some((button, log_type)) = button_operation(id) {
                    let (x, y) = signed_words(message.lparam.0 as usize);
                    let client = (x, y - self.window.tool_bar_height() as i32);
                    let position = match self.window.image_view() {
                        Ok(Some(view)) => view.client_to_screen(client),
                        // 最小化などで表示していない間は、クリックできない。
                        _ => return,
                    };
                    self.record_button(input, button, log_type, position);
                }
            }
        }
    }

    fn record_button(
        &self,
        input: &InputState,
        button: MouseButton,
        log_type: MouseLogType,
        position: (i32, i32),
    ) {
        let mut clicks = input.clicks.borrow_mut();
        if log_type == MouseLogType::Down && clicks.len() < LOG_LIMIT {
            clicks.push_back(MouseInputLog { button, position });
        }
        input
            .button_history
            .borrow_mut()
            .push(button, log_type, position);
    }

    /// ウィンドウの外で行われたために届かなかったボタンの操作を、今の状態から補う。
    pub(super) fn complete_button_history(&self, buttons: MouseButtons) -> Result<(), Error> {
        if self.input.button_history.borrow().is_incomplete(buttons) {
            let position = self.mouse_point()?;
            self.input
                .button_history
                .borrow_mut()
                .complete(buttons, position);
        }
        Ok(())
    }
}

/// マウスのボタン、ホイール、履歴の関数です。
///
/// ボタンの状態は、最後に[`Dx::process_message`]が`true`を返したときのものです。ウィンドウが非アクティブの間は、
/// どのボタンも押されていないものとして扱います。ただし、DirectInputを使い、[`Dx::set_direct_input_mouse_mode`]で
/// `Always`を設定すると、非アクティブの間もボタンの状態を取得します。
///
/// どの関数も、入力を使わない設定のときは[`Error::Input`]、ウィンドウを使わない設定のときは
/// [`Error::Window`]を返します。
impl Dx {
    /// 押されているマウスのボタンを返します。`GetMouseInput`に当たります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn mouse_input(&self) -> Result<MouseButtons, Error> {
        Ok(self.enter().input()?.buttons.get())
    }

    /// 垂直ホイールの回転量を返します。`GetMouseWheelRotVol`に当たります。
    ///
    /// 奥へ回すと正、手前へ回すと負です。1目盛りを1とし、端数は切り捨てます。`counter_reset`が`true`なら、
    /// 返した分を減らします。端数は残り、次の回転に加わります。
    ///
    /// 今までと逆に回すと、それまでの回転量を捨てて数え直します。非アクティブの間も、カーソルがウィンドウの
    /// 上にあれば、OSの設定によって回転が届き、数えることがあります。DirectInputを使うときは、
    /// [`Dx::set_direct_input_mouse_mode`]に従います。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn mouse_wheel_rot_vol(&self, counter_reset: bool) -> Result<i32, Error> {
        let mut result = 0;
        let wheel = &self.enter().input()?.wheel;
        wheel.update_with(|wheel| result = wheel.notches(counter_reset));
        Ok(result)
    }

    /// 水平ホイールの回転量を返します。`GetMouseHWheelRotVol`に当たります。
    ///
    /// 右へ回すと正、左へ回すと負です。ほかは[`Dx::mouse_wheel_rot_vol`]と同じです。
    /// ただし、DirectInputを使う設定でも、ウィンドウに届いた回転を数え、
    /// [`Dx::set_direct_input_mouse_mode`]の影響を受けません。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn mouse_h_wheel_rot_vol(&self, counter_reset: bool) -> Result<i32, Error> {
        let mut result = 0;
        let wheel = &self.enter().input()?.horizontal_wheel;
        wheel.update_with(|wheel| result = wheel.notches(counter_reset));
        Ok(result)
    }

    /// 垂直ホイールの回転量を、端数も含めて返します。`GetMouseWheelRotVolF`に当たります。
    ///
    /// `counter_reset`が`true`なら、回転量を0に戻します。ほかは[`Dx::mouse_wheel_rot_vol`]と同じです。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn mouse_wheel_rot_vol_f(&self, counter_reset: bool) -> Result<f32, Error> {
        let mut result = 0.0;
        let wheel = &self.enter().input()?.wheel;
        wheel.update_with(|wheel| result = wheel.notches_f(counter_reset));
        Ok(result)
    }

    /// 水平ホイールの回転量を、端数も含めて返します。`GetMouseHWheelRotVolF`に当たります。
    ///
    /// 右へ回すと正、左へ回すと負です。ほかは[`Dx::mouse_wheel_rot_vol_f`]と同じです。
    /// ただし、DirectInputを使う設定でも、ウィンドウに届いた回転を数え、
    /// [`Dx::set_direct_input_mouse_mode`]の影響を受けません。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn mouse_h_wheel_rot_vol_f(&self, counter_reset: bool) -> Result<f32, Error> {
        let mut result = 0.0;
        let wheel = &self.enter().input()?.horizontal_wheel;
        wheel.update_with(|wheel| result = wheel.notches_f(counter_reset));
        Ok(result)
    }

    /// マウスのボタンを押した記録のうち、最も古いものを返します。`GetMouseInputLog`に当たります。
    ///
    /// 記録がなければ`None`です。`log_delete`が`true`なら、返した記録を消します。左、右、中央のボタンを
    /// クライアント領域で押したときに記録し、64件を超えた分は捨てます。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn mouse_input_log(&self, log_delete: bool) -> Result<Option<MouseInputLog>, Error> {
        let mut clicks = self.enter().input()?.clicks.borrow_mut();
        Ok(if log_delete {
            clicks.pop_front()
        } else {
            clicks.front().copied()
        })
    }

    /// マウスのボタンを押したり離したりした記録のうち、最も古いものを返します。
    /// `GetMouseInputLog2`に当たります。
    ///
    /// 記録がなければ`None`です。`log_delete`が`true`なら、返した記録を消します。左、右、中央のボタンを
    /// 記録し、64件を超えた分は捨てます。[`Dx::mouse_input_log`]の記録とは別に管理します。
    ///
    /// ボタンごとに、押した記録と離した記録が必ず交互に並びます。ウィンドウの外で離すなどして通知が
    /// 届かなかったときは、ボタンの状態が変わったことに気付いた時点で補います。非アクティブの間は、
    /// [`Dx::mouse_input`]でボタンを取得できる設定でも、押したことを補いません。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn mouse_input_log2(&self, log_delete: bool) -> Result<Option<MouseInputLog2>, Error> {
        let mut history = self.enter().input()?.button_history.borrow_mut();
        Ok(history.first(log_delete))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: MouseButton = MouseButton::Left;
    const RIGHT: MouseButton = MouseButton::Right;
    const MIDDLE: MouseButton = MouseButton::Middle;

    fn buttons(buttons: &[MouseButton]) -> MouseButtons {
        let bits = buttons.iter().map(|button| 1 << *button as u8);
        MouseButtons(bits.fold(0, |all, bit: u8| all | bit))
    }

    fn down(button: MouseButton, x: i32) -> MouseInputLog2 {
        log(button, MouseLogType::Down, Some((x, 0)))
    }

    fn up(button: MouseButton, x: i32) -> MouseInputLog2 {
        log(button, MouseLogType::Up, Some((x, 0)))
    }

    fn log(
        button: MouseButton,
        log_type: MouseLogType,
        position: Option<(i32, i32)>,
    ) -> MouseInputLog2 {
        MouseInputLog2 {
            button,
            log_type,
            position,
        }
    }

    fn drain(history: &mut ButtonHistory) -> Vec<MouseInputLog2> {
        std::iter::from_fn(|| history.first(true)).collect()
    }

    // 仮想キーコードの値は、Win32の仕様による。
    #[test]
    fn ボタンの状態を作る() {
        let mut state = [0x7F; 256];
        assert!(MouseButtons::from_keyboard_state(&state).is_empty());
        for (key, button) in [
            (1, LEFT),
            (2, RIGHT),
            (4, MIDDLE),
            (5, MouseButton::Button4),
            (6, MouseButton::Button5),
        ] {
            state[key] = 0x80;
            let pressed = MouseButtons::from_keyboard_state(&state);
            assert!(pressed.iter().eq([button]), "{pressed:?}");
            state[key] = 0;
        }
        // VK_CANCELはボタンではない。
        state[3] = 0x80;
        assert!(MouseButtons::from_keyboard_state(&state).is_empty());

        for (index, button) in MouseButton::ALL.into_iter().enumerate() {
            let mut state = [0x7F; 8];
            state[index] = 0x80;
            let pressed = MouseButtons::from_direct_input(&state);
            assert!(pressed.iter().eq([button]), "{pressed:?}");
            assert!(pressed.is_pressed(button) && !pressed.is_empty());
        }
        let all = MouseButtons::from_direct_input(&[0xFF; 8]);
        assert!(all.iter().eq(MouseButton::ALL));
        assert_eq!(format!("{:?}", buttons(&[MIDDLE, LEFT])), "{Left, Middle}");
    }

    // 期待値は、原典の`GetMouseWheelRotVol_PF`と`WM_MOUSEWHEEL`の処理の式を、手で計算した値。
    #[test]
    fn ホイールの端数を残す() {
        let mut wheel = Wheel::default();
        wheel.add(100);
        assert_eq!(wheel.notches(true), 0);
        wheel.add(150);
        assert_eq!(wheel.notches(false), 2);
        assert_eq!(wheel.notches(true), 2);
        assert_eq!(wheel, Wheel(10));
        assert_eq!(wheel.notches_f(false), 10.0 / 120.0);
        assert_eq!(wheel.notches_f(true), 10.0 / 120.0);
        assert_eq!(wheel, Wheel(0));
        wheel.add(-130);
        assert_eq!(wheel.notches(true), -1);
        assert_eq!(wheel, Wheel(-10));
    }

    #[test]
    fn 逆に回すと数え直す() {
        let mut wheel = Wheel(500);
        wheel.add(0);
        assert_eq!(wheel, Wheel(500));
        wheel.add(-120);
        assert_eq!(wheel, Wheel(-120));
        wheel.add(-120);
        assert_eq!(wheel, Wheel(-240));
        wheel.add(30);
        assert_eq!(wheel, Wheel(30));
    }

    #[test]
    fn ホイールの回転量はあふれない() {
        let mut wheel = Wheel(i32::MAX - 1);
        wheel.add(120);
        assert_eq!(wheel, Wheel(i32::MAX));
        let mut wheel = Wheel(i32::MIN + 1);
        wheel.add(-120);
        assert_eq!(wheel, Wheel(i32::MIN));
        // i32::MIN / 120
        assert_eq!(wheel.notches(true), -17_895_697);
        wheel.0 = i32::MIN;
        wheel.add(i32::MAX);
        assert_eq!(wheel, Wheel(i32::MAX));
    }

    #[test]
    fn 符号付きの値を取り出す() {
        assert_eq!(signed_words(0x0002_0001), (1, 2));
        assert_eq!(signed_words(0xFF88_FFFF), (-1, -120));
        assert_eq!(signed_words(0x8000_7FFF), (32767, -32768));
    }

    #[test]
    fn 操作を順に記録する() {
        let mut history = ButtonHistory::default();
        history.push(LEFT, MouseLogType::Down, (1, 0));
        history.push(RIGHT, MouseLogType::Down, (2, 0));
        history.push(LEFT, MouseLogType::Up, (3, 0));
        assert_eq!(history.first(false), Some(down(LEFT, 1)));
        assert_eq!(
            drain(&mut history),
            [down(LEFT, 1), down(RIGHT, 2), up(LEFT, 3)]
        );
        assert_eq!(history.first(true), None);
        // 状態と記録が一致していれば、何も補わない。
        assert!(!history.is_incomplete(buttons(&[RIGHT])));
        history.complete(buttons(&[RIGHT]), (9, 0));
        assert_eq!(history.first(true), None);
    }

    #[test]
    fn 同じ操作が続くと間に対になる操作を入れる() {
        let mut history = ButtonHistory::default();
        history.push(MIDDLE, MouseLogType::Down, (1, 0));
        history.push(MIDDLE, MouseLogType::Down, (2, 0));
        history.push(MIDDLE, MouseLogType::Up, (3, 0));
        history.push(MIDDLE, MouseLogType::Up, (4, 0));
        assert_eq!(
            drain(&mut history),
            [
                down(MIDDLE, 1),
                log(MIDDLE, MouseLogType::Up, None),
                down(MIDDLE, 2),
                up(MIDDLE, 3),
                log(MIDDLE, MouseLogType::Down, None),
                up(MIDDLE, 4),
            ]
        );
    }

    #[test]
    fn 届かなかった操作を状態から補う() {
        let mut history = ButtonHistory::default();
        history.push(LEFT, MouseLogType::Down, (1, 0));
        // 左は離され、中央は押されていた。ほかのボタンは記録の対象ではない。
        let state = buttons(&[MIDDLE, MouseButton::Button4]);
        assert!(history.is_incomplete(state));
        history.complete(state, (7, 0));
        assert!(!history.is_incomplete(state));
        history.complete(state, (8, 0));
        assert_eq!(
            drain(&mut history),
            [down(LEFT, 1), up(LEFT, 7), down(MIDDLE, 7)]
        );
    }

    #[test]
    fn 補った操作の通知が遅れて届いても重複しない() {
        let mut history = ButtonHistory::default();
        history.push(LEFT, MouseLogType::Down, (1, 0));
        history.complete(buttons(&[RIGHT]), (7, 0));
        history.push(LEFT, MouseLogType::Up, (3, 0));
        assert_eq!(
            drain(&mut history),
            [down(LEFT, 1), up(LEFT, 3), down(RIGHT, 7)]
        );
        // 取り出した後に届いても、重複しない。
        history.push(RIGHT, MouseLogType::Down, (4, 0));
        assert_eq!(history.first(true), None);
        // 1回だけ無視し、その次からは対になる操作を入れる。
        history.push(RIGHT, MouseLogType::Down, (5, 0));
        assert_eq!(
            drain(&mut history),
            [log(RIGHT, MouseLogType::Up, None), down(RIGHT, 5)]
        );
    }

    #[test]
    fn 遅れて届いた通知で前の記録を書き換えない() {
        let mut history = ButtonHistory::default();
        history.complete(buttons(&[LEFT]), (1, 0));
        history.push(LEFT, MouseLogType::Up, (2, 0));
        history.complete(buttons(&[LEFT]), (3, 0));
        assert_eq!(history.first(true), Some(down(LEFT, 1)));
        history.push(LEFT, MouseLogType::Down, (4, 0));
        assert_eq!(drain(&mut history), [up(LEFT, 2), down(LEFT, 4)]);
    }

    #[test]
    fn いっぱいになると新しい操作を捨てる() {
        let mut history = ButtonHistory::default();
        for x in 0..32 {
            history.push(LEFT, MouseLogType::Down, (x, 0));
            history.push(LEFT, MouseLogType::Up, (x, 0));
        }
        history.push(RIGHT, MouseLogType::Down, (100, 0));
        let entries = drain(&mut history);
        assert_eq!(entries.len(), 64);
        assert_eq!(entries[63], up(LEFT, 31));
        // 捨てた操作は、空きができた後に状態から補う。
        history.complete(buttons(&[RIGHT]), (101, 0));
        assert_eq!(drain(&mut history), [down(RIGHT, 101)]);
    }

    #[test]
    fn 対になる操作だけが入る空きでも交互に並ぶ() {
        let mut history = ButtonHistory::default();
        for x in 0..31 {
            history.push(LEFT, MouseLogType::Down, (x, 0));
            history.push(LEFT, MouseLogType::Up, (x, 0));
        }
        history.push(LEFT, MouseLogType::Down, (31, 0));
        history.push(LEFT, MouseLogType::Down, (32, 0));
        let mut entries = drain(&mut history);
        assert_eq!(entries.len(), 64);
        history.complete(buttons(&[LEFT]), (33, 0));
        entries.extend(drain(&mut history));
        assert_eq!(entries[63], log(LEFT, MouseLogType::Up, None));
        assert_eq!(entries[64..], [down(LEFT, 33)]);
    }
}
