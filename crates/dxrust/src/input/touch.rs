//! タッチパネルの入力。

use std::{collections::VecDeque, time::Duration};

use windows::Win32::{
    Foundation::{ERROR_CALL_NOT_IMPLEMENTED, LRESULT},
    UI::Input::Touch::{
        CloseTouchInputHandle,
        GetTouchInputInfo,
        HTOUCHINPUT,
        IsTouchWindow,
        REGISTER_TOUCH_WINDOW_FLAGS,
        RegisterTouchWindow,
        TOUCHEVENTF_UP,
        TOUCHINPUT,
        UnregisterTouchWindow,
    },
};

use crate::{Dx, Error, InputError, app::Inner, error::OsResultExt as _, window::Message};

/// 履歴に残す数の上限。原典の`INPUTTOUCH_LOG_NUM`。
const LOG_LIMIT: usize = 120;

/// タッチされている1つの点です。`TOUCHINPUTPOINT`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TouchInputPoint {
    /// 点を区別する番号です。触れてから離すまで変わりません。
    pub id: u32,
    /// 描画画面での位置(x, y)です。
    pub position: (i32, i32),
}

/// ある時点でタッチされている、すべての点です。`TOUCHINPUTDATA`に当たります。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TouchInputData {
    /// タッチされた時刻です。OSが決めた時点からの経過時間なので、差だけに意味があります。
    ///
    /// 約49.7日ごとに0に戻ります。
    pub time: Duration,
    /// タッチされている点です。すべて離されたときは空です。
    pub points: Vec<TouchInputPoint>,
}

impl TouchInputData {
    fn contains(&self, id: u32) -> bool {
        self.points.iter().any(|point| point.id == id)
    }
}

/// 上限を超えると、古いものから捨てる履歴。
struct TouchLog<T>(VecDeque<T>);

impl<T> Default for TouchLog<T> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}

impl<T: Clone> TouchLog<T> {
    fn push(&mut self, value: T) {
        if self.0.len() >= LOG_LIMIT {
            self.0.pop_front();
        }
        self.0.push_back(value);
    }

    fn one(&mut self, peek: bool) -> Option<T> {
        if peek {
            self.0.front().cloned()
        } else {
            self.0.pop_front()
        }
    }

    fn take(&mut self, max: usize, peek: bool) -> Vec<T> {
        let count = max.min(self.0.len());
        if peek {
            self.0.range(..count).cloned().collect()
        } else {
            self.0.drain(..count).collect()
        }
    }
}

/// タッチの状態と履歴。
#[derive(Default)]
pub(super) struct TouchState {
    now: TouchInputData,
    log: TouchLog<TouchInputData>,
    down_log: TouchLog<TouchInputPoint>,
    up_log: TouchLog<TouchInputPoint>,
}

impl TouchState {
    /// 新しい状態を加える。前の状態と比べて、触れ始めた点と離れた点も記録する。
    fn push(&mut self, data: TouchInputData) {
        let old = std::mem::replace(&mut self.now, data.clone());
        for point in data.points.iter().filter(|point| !old.contains(point.id)) {
            self.down_log.push(*point);
        }
        for point in old.points.iter().filter(|point| !data.contains(point.id)) {
            self.up_log.push(*point);
        }
        self.log.push(data);
    }
}

impl Inner {
    /// ウィンドウで、タッチの情報を受け取る。
    ///
    /// Wineのようにタッチに対応していない環境では、原典と同じく、タッチだけを使えないものとして続ける。
    pub(super) fn register_touch_window(&self) -> Result<(), Error> {
        let hwnd = self.window.hwnd()?;
        // SAFETY: 調べるだけである。
        if unsafe { IsTouchWindow(hwnd, None) }.as_bool() {
            // 利用者のウィンドウを、利用者が登録している。
            return Ok(());
        }
        // SAFETY: このスレッドが作ったウィンドウである。
        let result = unsafe { RegisterTouchWindow(hwnd, REGISTER_TOUCH_WINDOW_FLAGS(0)) };
        match result.os("RegisterTouchWindow") {
            Err(error) if error.code() != ERROR_CALL_NOT_IMPLEMENTED.to_hresult().0 => {
                Err(InputError::from(error).into())
            }
            result => {
                self.input.registered_touch.set(result.is_ok());
                Ok(())
            }
        }
    }

    /// `register_touch_window`で登録していれば、解除する。利用者のウィンドウを返すときに使う。
    pub(crate) fn unregister_touch_window(&self) {
        if self.input.registered_touch.take()
            && let Ok(hwnd) = self.window.hwnd()
        {
            // SAFETY: このスレッドのウィンドウである。終了処理を続けるため、失敗しても無視する。
            let _ = unsafe { UnregisterTouchWindow(hwnd) };
        }
    }

    /// `WM_TOUCH`を扱う。情報を取得できなければ、既定の処理に任せる。
    pub(super) fn handle_touch(&self, message: &Message) -> Option<LRESULT> {
        let handle = HTOUCHINPUT(message.lparam.0 as *mut _);
        let mut inputs = vec![TOUCHINPUT::default(); message.wparam.0 & 0xFFFF];
        // SAFETY: `inputs`は書き込み可能で、大きさは要素の型と一致する。`handle`はOSが確かめる。
        // 取得に成功したハンドルは、ここで1回だけ閉じる。閉じられなくても、取得した情報は有効である。
        unsafe {
            GetTouchInputInfo(handle, &mut inputs, size_of::<TOUCHINPUT>() as i32).ok()?;
            let _ = CloseTouchInputHandle(handle);
        }
        self.record_touch(&inputs);
        Some(LRESULT(0))
    }

    pub(crate) fn record_touch(&self, inputs: &[TOUCHINPUT]) {
        let Some(first) = inputs.first() else {
            return;
        };
        // 最小化などで表示していない間は、すべて離されたものとする。
        let view = self.window.image_view().ok().flatten();
        let points = inputs
            .iter()
            .filter(|input| !input.dwFlags.contains(TOUCHEVENTF_UP))
            .filter_map(|input| {
                // 位置は、1画素の100分の1を単位とする画面座標である。
                let desktop = (input.x.div_euclid(100), input.y.div_euclid(100));
                Some(TouchInputPoint {
                    id: input.dwID,
                    position: view?.desktop_to_screen(desktop),
                })
            })
            .collect();
        self.input.touch.borrow_mut().push(TouchInputData {
            time: Duration::from_millis(first.dwTime.into()),
            points,
        });
    }
}

/// タッチパネルの関数です。
///
/// 最新の状態のほかに、3種類の履歴があります。状態の履歴、触れ始めた点の履歴、離れた点の履歴です。
/// それぞれ新しい順に120件まで残し、超えると古いものから捨てます。取得する関数の`peek_flag`が
/// `true`なら、返した分を履歴に残します。
///
/// どの関数も、入力を使わない設定のときは[`Error::Input`]、ウィンドウを使わない設定のときは
/// [`Error::Window`]を返します。
impl Dx {
    /// タッチされている点の数を返します。`GetTouchInputNum`に当たります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn touch_input_num(&self) -> Result<usize, Error> {
        Ok(self.enter().input()?.touch.borrow().now.points.len())
    }

    /// タッチされている点のうち、`input_no`番目のものを返します。`GetTouchInput`に当たります。
    ///
    /// 番号は0から始まります。その番号の点がなければ`None`です。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn touch_input(&self, input_no: usize) -> Result<Option<TouchInputPoint>, Error> {
        let touch = self.enter().input()?.touch.borrow();
        Ok(touch.now.points.get(input_no).copied())
    }

    /// 状態の履歴の数を返します。`GetTouchInputLogNum`に当たります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn touch_input_log_num(&self) -> Result<usize, Error> {
        Ok(self.enter().input()?.touch.borrow().log.0.len())
    }

    /// 状態の履歴を消します。`ClearTouchInputLog`に当たります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn clear_touch_input_log(&self) -> Result<(), Error> {
        self.enter().input()?.touch.borrow_mut().log.0.clear();
        Ok(())
    }

    /// 最も古い状態を返します。`GetTouchInputLogOne`に当たります。履歴がなければ`None`です。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn touch_input_log_one(&self, peek_flag: bool) -> Result<Option<TouchInputData>, Error> {
        let mut touch = self.enter().input()?.touch.borrow_mut();
        Ok(touch.log.one(peek_flag))
    }

    /// 状態を古い順に、`get_num`件まで返します。`GetTouchInputLog`に当たります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn touch_input_log(
        &self,
        get_num: usize,
        peek_flag: bool,
    ) -> Result<Vec<TouchInputData>, Error> {
        let mut touch = self.enter().input()?.touch.borrow_mut();
        Ok(touch.log.take(get_num, peek_flag))
    }

    /// 触れ始めた点の履歴の数を返します。`GetTouchInputDownLogNum`に当たります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn touch_input_down_log_num(&self) -> Result<usize, Error> {
        Ok(self.enter().input()?.touch.borrow().down_log.0.len())
    }

    /// 触れ始めた点の履歴を消します。`ClearTouchInputDownLog`に当たります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn clear_touch_input_down_log(&self) -> Result<(), Error> {
        self.enter().input()?.touch.borrow_mut().down_log.0.clear();
        Ok(())
    }

    /// 最も古い、触れ始めた点を返します。`GetTouchInputDownLogOne`に当たります。履歴がなければ`None`です。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn touch_input_down_log_one(
        &self,
        peek_flag: bool,
    ) -> Result<Option<TouchInputPoint>, Error> {
        let mut touch = self.enter().input()?.touch.borrow_mut();
        Ok(touch.down_log.one(peek_flag))
    }

    /// 触れ始めた点を古い順に、`get_num`件まで返します。`GetTouchInputDownLog`に当たります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn touch_input_down_log(
        &self,
        get_num: usize,
        peek_flag: bool,
    ) -> Result<Vec<TouchInputPoint>, Error> {
        let mut touch = self.enter().input()?.touch.borrow_mut();
        Ok(touch.down_log.take(get_num, peek_flag))
    }

    /// 離れた点の履歴の数を返します。`GetTouchInputUpLogNum`に当たります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn touch_input_up_log_num(&self) -> Result<usize, Error> {
        Ok(self.enter().input()?.touch.borrow().up_log.0.len())
    }

    /// 離れた点の履歴を消します。`ClearTouchInputUpLog`に当たります。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn clear_touch_input_up_log(&self) -> Result<(), Error> {
        self.enter().input()?.touch.borrow_mut().up_log.0.clear();
        Ok(())
    }

    /// 最も古い、離れた点を返します。`GetTouchInputUpLogOne`に当たります。履歴がなければ`None`です。
    ///
    /// 位置は、離れる直前のものです。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn touch_input_up_log_one(
        &self,
        peek_flag: bool,
    ) -> Result<Option<TouchInputPoint>, Error> {
        let mut touch = self.enter().input()?.touch.borrow_mut();
        Ok(touch.up_log.one(peek_flag))
    }

    /// 離れた点を古い順に、`get_num`件まで返します。`GetTouchInputUpLog`に当たります。
    ///
    /// 位置は、離れる直前のものです。
    ///
    /// # Errors
    ///
    /// 入力かウィンドウを使わない設定のときに`Error`を返します。
    pub fn touch_input_up_log(
        &self,
        get_num: usize,
        peek_flag: bool,
    ) -> Result<Vec<TouchInputPoint>, Error> {
        let mut touch = self.enter().input()?.touch.borrow_mut();
        Ok(touch.up_log.take(get_num, peek_flag))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(id: u32, x: i32) -> TouchInputPoint {
        TouchInputPoint {
            id,
            position: (x, -x),
        }
    }

    fn data(time: u64, points: &[TouchInputPoint]) -> TouchInputData {
        TouchInputData {
            time: Duration::from_millis(time),
            points: points.to_vec(),
        }
    }

    #[test]
    fn 前の状態と比べて触れた点と離れた点を記録する() {
        let mut state = TouchState::default();
        let states = [
            data(1, &[point(5, 10), point(6, 20)]),
            data(2, &[point(6, 21), point(5, 11), point(7, 30)]),
            data(3, &[point(7, 31)]),
            data(4, &[]),
        ];
        for state_data in &states {
            state.push(state_data.clone());
            assert_eq!(&state.now, state_data);
        }
        assert_eq!(state.log.take(usize::MAX, false), states);
        assert_eq!(
            state.down_log.take(usize::MAX, false),
            [point(5, 10), point(6, 20), point(7, 30)]
        );
        // 位置は、離れる直前のもの。
        assert_eq!(
            state.up_log.take(usize::MAX, false),
            [point(6, 21), point(5, 11), point(7, 31)]
        );
    }

    #[test]
    fn 履歴を取り出しても次の比較に影響しない() {
        let mut state = TouchState::default();
        state.push(data(1, &[point(1, 1)]));
        assert_eq!(state.log.take(9, false).len(), 1);
        assert_eq!(state.down_log.take(9, false).len(), 1);
        state.push(data(2, &[point(1, 2)]));
        assert_eq!(state.down_log.one(true), None);
        state.push(data(3, &[]));
        assert_eq!(state.up_log.one(true), Some(point(1, 2)));
    }

    #[test]
    fn 履歴は120件を超えると古いものから捨てる() {
        let mut log = TouchLog::default();
        for value in 0..120 {
            log.push(value);
        }
        assert_eq!((log.0.len(), log.one(true)), (120, Some(0)));
        log.push(120);
        assert_eq!((log.0.len(), log.one(true)), (120, Some(1)));
        assert_eq!(log.take(2, true), [1, 2]);
        assert_eq!(log.take(0, false), []);
        assert_eq!(log.take(2, false), [1, 2]);
        assert_eq!(log.one(false), Some(3));
        assert!(log.take(usize::MAX, true).into_iter().eq(4..=120));
        assert!(log.take(117, false).into_iter().eq(4..=120));
        assert_eq!(log.one(false), None);
        assert_eq!(log.take(1, false), []);
    }
}
