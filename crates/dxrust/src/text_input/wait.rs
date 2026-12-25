//! 入力が終わるまで待つ関数。

use std::ops::RangeInclusive;

use super::{KeyInputCharType, KeyInputHandle, KeyInputOptions, KeyInputState};
use crate::{CoreError, Dx, Error, graphics::ignore_device_lost};

/// 入力が終わるまで待つ関数の結果です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyInputResult<T> {
    /// 入力された値。
    Ended(T),
    /// Escキーで取り消されました。
    Canceled,
    /// ウィンドウが閉じられるなどして、終了することが決まりました。
    Quit,
}

/// 入力が終わるまで待つ関数です。
///
/// 裏画面の内容を背景にして、入力欄と、描く範囲([`Dx::set_draw_area`])の右下にIMEの入力モードを描き、
/// 入力が終わるまで、[`Dx::process_message`]と[`Dx::screen_flip`]を繰り返します。描く範囲のほかの描画の設定は、結果に影響しません。
/// 描画先が画像でも、裏画面に描きます。
///
/// 終わると、裏画面の内容と、それまでアクティブだった入力欄を元に戻し、入力欄のない画面を表示します。
/// 待つ間に呼ばれたコールバックがpanicしたときは、元に戻しません。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::KeyInputResult;
///
/// dx.draw_string(16, 16, "名前を入力してください", dxrust::get_color(255, 255, 255))?;
/// match dx.key_input_string_wait(16, 40, 20, true)? {
///     KeyInputResult::Ended(name) => println!("{name}"),
///     KeyInputResult::Canceled => println!("取り消されました"),
///     KeyInputResult::Quit => return Ok(()),
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - [`KeyInputOptions::max_length`]が0のとき: [`CoreError::InvalidArgument`]
/// - ウィンドウを使わない設定のとき: [`Error::Window`]
/// - シャドウマップに描いているとき: [`Error::Graphics`]
/// - ほかは、[`Dx::process_message`]、[`Dx::draw_key_input_string`]、[`Dx::screen_flip`]と同じです。
impl Dx {
    /// 文字列が入力されるまで待ちます。`InputStringToCustom`に当たります。
    ///
    /// `draw_candidate_list`が`true`なら、変換候補の一覧も描きます。
    pub fn input_string_to_custom(
        &self,
        x: i32,
        y: i32,
        options: &KeyInputOptions,
        draw_candidate_list: bool,
    ) -> Result<KeyInputResult<String>, Error> {
        // ウィンドウを使わない設定では、入力がないまま待ち続けるため、先に確かめる。
        self.enter().window.check_enabled()?;
        let input = self.make_key_input(options)?;
        self.wait_key_input(x, y, &input, draw_candidate_list, |dx| {
            dx.key_input_string(&input).map(Some)
        })
    }

    /// 文字列が入力されるまで待ちます。`KeyInputString`に当たります。
    ///
    /// `cancel_valid`が`true`なら、Escキーで取り消せます。
    #[doc(alias = "KeyInputString")]
    pub fn key_input_string_wait(
        &self,
        x: i32,
        y: i32,
        max_length: usize,
        cancel_valid: bool,
    ) -> Result<KeyInputResult<String>, Error> {
        let options = KeyInputOptions {
            cancel_valid,
            ..KeyInputOptions::new(max_length)
        };
        self.input_string_to_custom(x, y, &options, true)
    }

    /// 半角の文字列が入力されるまで待ちます。`KeyInputSingleCharString`に当たります。
    ///
    /// `cancel_valid`が`true`なら、Escキーで取り消せます。
    #[doc(alias = "KeyInputSingleCharString")]
    pub fn key_input_single_char_string_wait(
        &self,
        x: i32,
        y: i32,
        max_length: usize,
        cancel_valid: bool,
    ) -> Result<KeyInputResult<String>, Error> {
        let options = KeyInputOptions {
            cancel_valid,
            char_type: KeyInputCharType::SingleByte,
            ..KeyInputOptions::new(max_length)
        };
        self.input_string_to_custom(x, y, &options, true)
    }

    /// `range`の整数が入力されるまで待ちます。`KeyInputNumber`に当たります。
    ///
    /// 小数点より後の数字は切り捨てます。数値でない文字列か、範囲の外の数値が入力されると、空の入力欄に戻って待ち続けます。
    /// `range`が空のときは、[`CoreError::InvalidArgument`]を返します。
    ///
    /// `cancel_valid`が`true`なら、Escキーで取り消せます。
    #[doc(alias = "KeyInputNumber")]
    pub fn key_input_number_wait(
        &self,
        x: i32,
        y: i32,
        range: RangeInclusive<i32>,
        cancel_valid: bool,
    ) -> Result<KeyInputResult<i32>, Error> {
        self.enter().window.check_enabled()?;
        if range.is_empty() {
            return Err(CoreError::invalid_argument("range", "空でない範囲にしてください").into());
        }
        // 入力できる桁数は、両端の長い方に合わせる。
        let max_length = [range.start(), range.end()].map(|number| number.to_string().len());
        let input = self.make_key_input(&KeyInputOptions {
            cancel_valid,
            char_type: KeyInputCharType::Number,
            ..KeyInputOptions::new(max_length[0].max(max_length[1]))
        })?;
        self.wait_key_input(x, y, &input, true, |dx| {
            let number = dx.key_input_number(&input)?;
            Ok(number.filter(|number| range.contains(number)))
        })
    }

    /// `input`をアクティブにして、入力が終わるまで待つ。`value`が`None`を返せば、空にしてやり直す。
    fn wait_key_input<T>(
        &self,
        x: i32,
        y: i32,
        input: &KeyInputHandle,
        draw_candidate_list: bool,
        value: impl Fn(&Self) -> Result<Option<T>, Error>,
    ) -> Result<KeyInputResult<T>, Error> {
        let graphics = &self.enter().graphics;
        let mut background = Some(graphics.get()?.copy_main()?);
        let previous = self.active_key_input();
        let mut wait = || {
            self.set_active_key_input(Some(input))?;
            while self.process_message()? {
                match self.check_key_input(input)? {
                    KeyInputState::Inputting => {}
                    KeyInputState::Canceled => return Ok(KeyInputResult::Canceled),
                    KeyInputState::Ended => match value(self)? {
                        Some(value) => return Ok(KeyInputResult::Ended(value)),
                        None => {
                            self.set_key_input_string("", input)?;
                            self.set_active_key_input(Some(input))?;
                        }
                    },
                }
                // メッセージの処理中に、利用者のコールバックが設定を変えることがあるため、毎回保存する。
                // 描く処理では裏画面の範囲に制限されるため、ここでは設定された範囲を引き継ぐ。
                let setting = graphics.draw_setting();
                graphics.set_draw_setting(setting.only_area());
                let result = graphics.get().map_err(Error::from).and_then(|current| {
                    current.restore_main(&mut background)?;
                    current.draw_on_main(|| {
                        let area = self.draw_area();
                        self.draw_key_input_mode_string(area.right, area.bottom)?;
                        self.draw_key_input_string(x, y, input, draw_candidate_list)
                    })
                });
                graphics.set_draw_setting(setting);
                ignore_device_lost(result)?;
                self.screen_flip()?;
            }
            Ok(KeyInputResult::Quit)
        };
        let result: Result<_, Error> = wait();

        // 失敗しても、元の状態に戻す。待つ間のエラーを優先して返す。
        let restored = self
            .set_active_key_input(previous.as_ref())
            .and_then(|()| Ok(self.enter().graphics.get()?.restore_main(&mut background)?));
        let result = result?;
        restored?;
        if !matches!(result, KeyInputResult::Quit) {
            self.screen_flip()?;
        }
        Ok(result)
    }
}
