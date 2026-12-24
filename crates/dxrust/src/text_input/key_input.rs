//! 入力欄のハンドルと、アクティブな入力欄への入力。

use std::{
    cell::{Cell, RefCell},
    fmt,
    time::Duration,
};

use dxrust_core::Rect;

use super::{
    KeyInputEndCharaMode,
    KeyInputOptions,
    KeyInputStringColor,
    editor::{Action, Editor, parse_number},
    letter::is_boundary,
};
use crate::{
    CoreError,
    Dx,
    Error,
    Font,
    HandleType,
    app::Inner,
    handle::{Handle, Resource},
};

/// 入力欄です。[`Dx::make_key_input`]で作ります。
///
/// 複製した値は、同じ入力欄を指します。最後の値を破棄すると、入力欄も破棄されます。アクティブな入力欄を破棄すると、
/// アクティブな入力欄はなくなります。
#[derive(Clone)]
pub struct KeyInputHandle(Handle<KeyInputResource>);

impl KeyInputHandle {
    pub(super) fn handle(&self) -> &Handle<KeyInputResource> {
        &self.0
    }

    pub(super) fn get(&self, inner: &Inner) -> Result<&KeyInputResource, Error> {
        self.0.get(inner)
    }
}

impl fmt::Debug for KeyInputHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyInputHandle").finish_non_exhaustive()
    }
}

/// 入力欄の状態です。[`Dx::check_key_input`]が返します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyInputState {
    /// 入力が終わっていません。
    #[default]
    Inputting,
    /// Enterキーで入力が終わりました。
    Ended,
    /// Escキーで入力が取り消されました。
    Canceled,
}

/// 入力欄の資源。
pub(super) struct KeyInputResource {
    pub(super) editor: RefCell<Editor>,
    state: Cell<KeyInputState>,
    /// 描く範囲。`None`なら、[`Dx::set_draw_area`]の範囲に描く。
    pub(super) draw_area: Cell<Option<Rect>>,
}

impl KeyInputResource {
    pub(super) fn uses_ime(&self) -> bool {
        self.editor.borrow().options().uses_ime()
    }
}

impl Resource for KeyInputResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::KeyInput);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 入力された文字列は、パスワードなどのことがあるため、出さない。
        let max_length = self.editor.borrow().options().max_length;
        write!(f, "最大{max_length}文字 {:?}", self.state.get())
    }
}

impl Inner {
    pub(super) fn active_key_input(&self) -> Option<Handle<KeyInputResource>> {
        self.text_input.active.borrow().as_ref()?.upgrade()
    }

    /// アクティブな入力欄を替える。
    fn set_active(&self, input: Option<&KeyInputHandle>) -> Result<(), Error> {
        let input = input
            .map(|input| Ok::<_, Error>((input.get(self)?, input.handle())))
            .transpose()?;
        let state = &self.text_input;
        state.reset_brink();
        if let Some(active) = self.active_key_input() {
            if input.is_some_and(|(_, handle)| handle.same_resource(&active)) {
                return Ok(());
            }
            active.resource().editor.borrow_mut().set_select(None);
        }
        if let Some((resource, handle)) = input {
            self.clear_input_chars();
            resource.state.set(KeyInputState::Inputting);
            state.active.replace(Some(handle.downgrade()));
        } else {
            state.active.take();
        }
        self.update_ime();
        Ok(())
    }

    /// 入力された文字を、アクティブな入力欄に渡す。
    pub(crate) fn process_key_input(&self) -> Result<(), Error> {
        // アクティブな入力欄が破棄されていれば、IMEを使えなくする。
        self.update_ime();
        self.reopen_ime();
        let Some(input) = self.active_key_input() else {
            return Ok(());
        };
        let KeyInputResource { editor, state, .. } = input.resource();
        let remaining = editor.borrow().remaining();
        self.limit_ime(remaining);

        let mode = self.text_input.end_chara_mode.get();
        loop {
            // 借用は、次の処理の前に手放す。
            let stocked = self.text_input.chars.borrow_mut().pop();
            let Some(stocked) = stocked else {
                break;
            };
            self.text_input.reset_brink();
            let action = editor
                .borrow_mut()
                .input(stocked.input, stocked.modifiers, mode);
            let result = match action {
                Action::None => Ok(()),
                Action::End | Action::Cancel => {
                    state.set(if action == Action::End {
                        KeyInputState::Ended
                    } else {
                        KeyInputState::Canceled
                    });
                    self.text_input.active.take();
                    break;
                }
                Action::Copy(text) => self.set_clipboard_text(&text),
                Action::Cut(text) => self.set_clipboard_text(&text).map(|()| {
                    editor.borrow_mut().delete_selection();
                }),
                Action::Paste => self.clipboard_text().map(|text| {
                    if let Some(text) = text {
                        editor.borrow_mut().paste(&text, mode);
                    }
                }),
            };
            // ほかのアプリがクリップボードを使っていることなどが原因なので、入力は続ける。
            if let Err(error) = result {
                self.log
                    .add_system(format_args!("クリップボードを使えません: {error}"))?;
            }
        }
        self.update_ime();
        Ok(())
    }

    fn set_key_input_text(&self, input: &KeyInputHandle, text: &str) -> Result<(), Error> {
        input.get(self)?.editor.borrow_mut().set_text(text);
        self.text_input.reset_brink();
        Ok(())
    }
}

/// `index`が、`text`の文字の境目でなければ`Error`を返す。
fn check_position(name: &'static str, text: &str, index: usize) -> Result<usize, CoreError> {
    if is_boundary(text, index) {
        Ok(index)
    } else {
        let reason = "文字列の中の、文字の境目にしてください";
        Err(CoreError::invalid_argument(name, reason))
    }
}

/// 入力欄の関数です。
///
/// 1. [`Dx::make_key_input`]で入力欄を作ります。
/// 2. [`Dx::set_active_key_input`]でアクティブにすると、[`Dx::process_message`]が、入力された文字で文字列を編集します。
/// 3. [`Dx::draw_key_input_string`]で、毎フレーム描きます。
/// 4. [`Dx::check_key_input`]で、入力が終わったかを調べます。
///
/// 矢印、Home、End、BackSpace、Deleteのキーで編集し、Shiftキーを押しながらカーソルを動かすと、範囲を選択します。
/// Ctrl+Aですべてを選択し、Ctrl+C、Ctrl+X、Ctrl+Vでクリップボードを使います。
///
/// 位置は、文字列の中のバイト位置で表します。異体字の番号を表す文字の前など、1文字の途中は指定できません。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{KeyInputOptions, KeyInputState};
///
/// let input = dx.make_key_input(&KeyInputOptions::new(20))?;
/// dx.set_active_key_input(Some(&input))?;
/// while dx.process_message()? && dx.check_key_input(&input)? == KeyInputState::Inputting {
///     dx.clear_draw_screen()?;
///     dx.draw_key_input_string(16, 16, &input, true)?;
///     dx.screen_flip()?;
/// }
/// let name = dx.key_input_string(&input)?;
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// 入力欄を作ります。`MakeKeyInput`に当たります。
    ///
    /// # Errors
    ///
    /// [`KeyInputOptions::max_length`]が0のとき、[`CoreError::InvalidArgument`]を返します。
    pub fn make_key_input(&self, options: &KeyInputOptions) -> Result<KeyInputHandle, Error> {
        let inner = self.enter();
        if options.max_length == 0 {
            return Err(CoreError::invalid_argument("max_length", "1以上にしてください").into());
        }
        let resource = KeyInputResource {
            editor: RefCell::new(Editor::new(*options)),
            state: Cell::default(),
            draw_area: Cell::default(),
        };
        Ok(KeyInputHandle(Handle::new(inner, resource)))
    }

    /// 入力を受け取る入力欄を替えます。`SetActiveKeyInput`に当たります。`None`なら、どの入力欄も受け取りません。
    ///
    /// これまでの入力欄の選択範囲をなくします。別の入力欄を渡すと、保管している文字と、IMEで入力中の文字列も捨てます。
    /// 入力が終わった入力欄は、文字列を残したまま、[`KeyInputState::Inputting`]に戻します。
    /// すでにアクティブな入力欄を渡すと、カーソルの点滅だけをやり直します。
    ///
    /// `None`を渡しても、保管している文字は残ります。IMEで入力中の文字列は、[`Dx::set_use_ime_flag`]でIMEを使う設定にして
    /// いれば残り、していなければ捨てます。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で作った入力欄のとき、[`Error::HandleOwnerMismatch`]を返します。
    pub fn set_active_key_input(&self, input: Option<&KeyInputHandle>) -> Result<(), Error> {
        let result = self.enter().set_active(input);
        self.enter();
        result
    }

    /// アクティブな入力欄を返します。`GetActiveKeyInput`に当たります。
    ///
    /// 入力が終わると、アクティブな入力欄はなくなります。
    pub fn active_key_input(&self) -> Option<KeyInputHandle> {
        self.enter().active_key_input().map(KeyInputHandle)
    }

    /// 入力欄の状態を返します。`CheckKeyInput`に当たります。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で作った入力欄のとき、[`Error::HandleOwnerMismatch`]を返します。
    pub fn check_key_input(&self, input: &KeyInputHandle) -> Result<KeyInputState, Error> {
        Ok(input.get(self.enter())?.state.get())
    }

    /// 入力欄の状態を、[`KeyInputState::Inputting`]に戻します。`ReStartKeyInput`に当たります。
    ///
    /// アクティブにはしません。入力を続けるには、[`Dx::set_active_key_input`]を呼んでください。
    ///
    /// # Errors
    ///
    /// [`Dx::check_key_input`]と同じです。
    pub fn re_start_key_input(&self, input: &KeyInputHandle) -> Result<(), Error> {
        let input = input.get(self.enter())?;
        input.state.set(KeyInputState::Inputting);
        Ok(())
    }

    /// 入力された文字を、アクティブな入力欄に渡します。`ProcessActKeyInput`に当たります。
    ///
    /// [`Dx::process_message`]が呼ぶため、通常は呼ぶ必要はありません。[`Dx::stock_input_char`]で加えた文字を、すぐに渡すときなどに使います。
    ///
    /// # Errors
    ///
    /// クリップボードを使えなかったことをログに書けないとき、[`Error::Log`]を返します。
    pub fn process_act_key_input(&self) -> Result<(), Error> {
        let result = self.enter().process_key_input();
        self.enter();
        result
    }

    /// 入力欄の選択範囲を設定します。`SetKeyInputSelectArea`に当たります。
    ///
    /// 選択を始めた位置と、カーソル側の位置を渡します。`None`か、2つが同じなら、選択範囲をなくします。カーソルは動かしません。
    ///
    /// # Errors
    ///
    /// - 位置が文字の境目にないとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]で作った入力欄のとき: [`Error::HandleOwnerMismatch`]
    pub fn set_key_input_select_area(
        &self,
        select: Option<(usize, usize)>,
        input: &KeyInputHandle,
    ) -> Result<(), Error> {
        let mut editor = input.get(self.enter())?.editor.borrow_mut();
        if let Some((start, end)) = select {
            check_position("select", editor.text(), start)?;
            check_position("select", editor.text(), end)?;
        }
        editor.set_select(select);
        Ok(())
    }

    /// 入力欄の選択範囲の、選択を始めた位置と、カーソル側の位置を返します。`GetKeyInputSelectArea`に当たります。
    ///
    /// 選択範囲がなければ`None`を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::check_key_input`]と同じです。
    pub fn key_input_select_area(
        &self,
        input: &KeyInputHandle,
    ) -> Result<Option<(usize, usize)>, Error> {
        Ok(input.get(self.enter())?.editor.borrow().select())
    }

    /// 入力欄の文字列を描き始める位置を設定します。`SetKeyInputDrawStartPos`に当たります。
    ///
    /// [`Dx::draw_key_input_string`]は、カーソルが描く範囲に入るように、この位置を変えます。
    ///
    /// # Errors
    ///
    /// [`Dx::set_key_input_select_area`]と同じです。
    pub fn set_key_input_draw_start_pos(
        &self,
        position: usize,
        input: &KeyInputHandle,
    ) -> Result<(), Error> {
        let mut editor = input.get(self.enter())?.editor.borrow_mut();
        let position = check_position("position", editor.text(), position)?;
        editor.set_draw_start(position);
        Ok(())
    }

    /// 入力欄の文字列を描き始める位置を返します。`GetKeyInputDrawStartPos`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::check_key_input`]と同じです。
    pub fn key_input_draw_start_pos(&self, input: &KeyInputHandle) -> Result<usize, Error> {
        Ok(input.get(self.enter())?.editor.borrow().draw_start())
    }

    /// 入力欄のカーソルの位置を設定します。`SetKeyInputCursorPosition`に当たります。選択範囲は変えません。
    ///
    /// # Errors
    ///
    /// [`Dx::set_key_input_select_area`]と同じです。
    pub fn set_key_input_cursor_position(
        &self,
        position: usize,
        input: &KeyInputHandle,
    ) -> Result<(), Error> {
        let mut editor = input.get(self.enter())?.editor.borrow_mut();
        let position = check_position("position", editor.text(), position)?;
        editor.set_cursor(position);
        Ok(())
    }

    /// 入力欄のカーソルの位置を返します。`GetKeyInputCursorPosition`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::check_key_input`]と同じです。
    pub fn key_input_cursor_position(&self, input: &KeyInputHandle) -> Result<usize, Error> {
        Ok(input.get(self.enter())?.editor.borrow().cursor())
    }

    /// 入力欄を描く範囲を設定します。`SetKeyInputDrawArea`に当たります。
    ///
    /// `None`(既定値)なら、[`Dx::set_draw_area`]の範囲に描きます。IMEで入力中の文字列と変換候補は、この範囲に制限しません。
    ///
    /// # Errors
    ///
    /// [`Dx::check_key_input`]と同じです。
    pub fn set_key_input_draw_area(
        &self,
        area: Option<Rect>,
        input: &KeyInputHandle,
    ) -> Result<(), Error> {
        input.get(self.enter())?.draw_area.set(area);
        Ok(())
    }

    /// 入力欄の文字列を替えます。`SetKeyInputString`に当たります。
    ///
    /// カーソルを末尾に置き、選択範囲をなくします。最大の文字数を超える部分は捨てます。文字の種類は確かめません。
    ///
    /// # Errors
    ///
    /// [`Dx::check_key_input`]と同じです。
    #[doc(alias = "SetKeyInputStringWithStrLen")]
    pub fn set_key_input_string(&self, text: &str, input: &KeyInputHandle) -> Result<(), Error> {
        self.enter().set_key_input_text(input, text)
    }

    /// 入力欄の文字列を、整数にします。`SetKeyInputNumber`に当たります。
    ///
    /// ほかは、[`Dx::set_key_input_string`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::check_key_input`]と同じです。
    pub fn set_key_input_number(&self, number: i32, input: &KeyInputHandle) -> Result<(), Error> {
        self.enter().set_key_input_text(input, &number.to_string())
    }

    /// 入力欄の文字列を、小数点の後に6桁を書いた小数にします。`SetKeyInputNumberToFloat`に当たります。
    ///
    /// ほかは、[`Dx::set_key_input_string`]と同じです。
    ///
    /// # Errors
    ///
    /// - `number`が有限でないとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]で作った入力欄のとき: [`Error::HandleOwnerMismatch`]
    pub fn set_key_input_number_to_float(
        &self,
        number: f32,
        input: &KeyInputHandle,
    ) -> Result<(), Error> {
        let inner = self.enter();
        if !number.is_finite() {
            return Err(CoreError::invalid_argument("number", "有限の値にしてください").into());
        }
        inner.set_key_input_text(input, &format!("{number:.6}"))
    }

    /// 入力欄の文字列を返します。`GetKeyInputString`に当たります。IMEで入力中の文字列は含みません。
    ///
    /// # Errors
    ///
    /// [`Dx::check_key_input`]と同じです。
    pub fn key_input_string(&self, input: &KeyInputHandle) -> Result<String, Error> {
        let editor = input.get(self.enter())?.editor.borrow();
        Ok(editor.text().to_owned())
    }

    /// 入力欄の文字列を、小数点より後を切り捨てた整数にして返します。`GetKeyInputNumber`に当たります。
    ///
    /// 空のときや、`-`だけのときなど、数値でなければ`None`を返します。`i32`に収まらないときも`None`を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::check_key_input`]と同じです。
    pub fn key_input_number(&self, input: &KeyInputHandle) -> Result<Option<i32>, Error> {
        let editor = input.get(self.enter())?.editor.borrow();
        Ok(parse_number(editor.text()).and_then(to_i32))
    }

    /// 入力欄の文字列を、小数にして返します。`GetKeyInputNumberToFloat`に当たります。
    ///
    /// 数値でなければ`None`を返します。`f32`に収まらないときも`None`を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::check_key_input`]と同じです。
    pub fn key_input_number_to_float(&self, input: &KeyInputHandle) -> Result<Option<f32>, Error> {
        let editor = input.get(self.enter())?.editor.borrow();
        Ok(parse_number(editor.text())
            .map(|number| number as f32)
            .filter(|number| number.is_finite()))
    }

    /// カーソルが点滅する間隔を設定します。`SetKeyInputCursorBrinkTime`に当たります。既定値は500ミリ秒です。
    ///
    /// この時間ごとに、表示するかを切り替えます。0なら、常に表示します。
    /// カーソルを表示した状態からやり直します。
    pub fn set_key_input_cursor_brink_time(&self, time: Duration) {
        let state = &self.enter().text_input;
        state.brink_time.set(time);
        state.reset_brink();
    }

    /// カーソルを点滅させるかを設定します。`SetKeyInputCursorBrinkFlag`に当たります。既定値は`false`です。
    ///
    /// カーソルを表示した状態から始めます。
    pub fn set_key_input_cursor_brink_flag(&self, brinks: bool) {
        let state = &self.enter().text_input;
        state.brinks.set(brinks);
        state.reset_brink();
    }

    /// 入力欄とIMEを描くフォントを設定します。`SetKeyInputStringFont`に当たります。
    ///
    /// `None`(既定値)なら、既定のフォントで描きます。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で作ったフォントのとき、[`Error::HandleOwnerMismatch`]を返します。
    pub fn set_key_input_string_font(&self, font: Option<&Font>) -> Result<(), Error> {
        let inner = self.enter();
        if let Some(font) = font {
            font.size(inner)?;
        }
        inner.text_input.font.replace(font.cloned());
        Ok(())
    }

    /// 文字数が上限の入力欄の末尾に、文字を入力したときの動作を設定します。`SetKeyInputStringEndCharaMode`に当たります。
    ///
    /// 既定値は[`KeyInputEndCharaMode::Overwrite`]です。
    pub fn set_key_input_string_end_chara_mode(&self, mode: KeyInputEndCharaMode) {
        self.enter().text_input.end_chara_mode.set(mode);
    }

    /// 入力欄とIMEを描く色を設定します。`SetKeyInputStringColor`と`SetKeyInputStringColor2`に当たります。
    ///
    /// `&KeyInputStringColor::default()`を渡すと、既定の色に戻ります。
    #[doc(alias = "SetKeyInputStringColor2")]
    #[doc(alias = "ResetKeyInputStringColor2")]
    pub fn set_key_input_string_color(&self, color: &KeyInputStringColor) {
        self.enter().text_input.color.set(*color);
    }

    /// 入力欄とIMEを描く色を返します。
    pub fn key_input_string_color(&self) -> KeyInputStringColor {
        self.enter().text_input.color.get()
    }
}

/// 小数点より後を切り捨てる。`i32`に収まらなければ`None`。
pub(super) fn to_i32(number: f64) -> Option<i32> {
    let number = number.trunc();
    (f64::from(i32::MIN)..=f64::from(i32::MAX))
        .contains(&number)
        .then_some(number as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 整数に変換する() {
        assert_eq!(to_i32(12.9), Some(12));
        assert_eq!(to_i32(-12.9), Some(-12));
        assert_eq!(to_i32(2_147_483_647.5), Some(i32::MAX));
        assert_eq!(to_i32(2_147_483_648.0), None);
        assert_eq!(to_i32(-2_147_483_648.9), Some(i32::MIN));
        assert_eq!(to_i32(-2_147_483_649.0), None);
        assert_eq!(to_i32(f64::INFINITY), None);
    }

    #[test]
    fn 位置を確かめる() {
        let text = "aあ葛\u{E0100}";
        for (index, valid) in [
            (0, true),
            (1, true),
            (2, false),
            (4, true),
            (7, false),
            (text.len(), true),
            (text.len() + 1, false),
            (usize::MAX, false),
        ] {
            assert_eq!(
                check_position("index", text, index).is_ok(),
                valid,
                "{index}"
            );
        }
    }
}
