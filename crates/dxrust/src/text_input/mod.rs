//! 文字列の入力と、IME。
//!
//! 入力された文字は、ウィンドウメッセージから`char_buffer`に保管する。`Dx::process_message`が、アクティブな入力欄に
//! 渡して編集する(`editor`)。描画のときに、位置を計算し(`wrap`、`ime_layout`)、描く(`draw`)。

mod char_buffer;
mod color;
mod draw;
mod editor;
mod ime;
mod ime_layout;
mod key_input;
pub(crate) mod letter;
mod obtains;
mod wait;
mod wrap;

use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::LRESULT,
    UI::{
        Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_SHIFT},
        WindowsAndMessaging::{GetMenu, WM_CHAR, WM_KEYDOWN, WM_SYSCHAR},
    },
};

#[cfg(feature = "testing")]
pub(crate) use self::ime::{Candidates, RawComposition};
use self::{
    char_buffer::{
        CharBuffer,
        Modifiers,
        RepeatFilter,
        Stocked,
        SurrogateDecoder,
        from_virtual_key,
        from_wm_char,
    },
    ime::ImeState,
    key_input::KeyInputResource,
};
pub use self::{
    char_buffer::{CtrlCode, InputChar},
    color::KeyInputStringColor,
    editor::{KeyInputCharType, KeyInputEndCharaMode, KeyInputOptions},
    ime::{ImeInputData, ImeInputMode},
    key_input::{KeyInputHandle, KeyInputState},
    obtains::{ObtainsStringOptions, ObtainsStringPosition, StringSelect},
    wait::KeyInputResult,
    wrap::ObtainsStringClip,
};
use crate::{
    Dx,
    DxBuilder,
    Error,
    Font,
    InputError,
    app::Inner,
    handle::WeakHandle,
    window::Message,
};

/// 同じ文字を無視する時間の既定値。
const CANCEL_TIME: Duration = Duration::from_millis(40);

/// カーソルが点滅する間隔の既定値。原典の`CURSORBRINKWAIT`。
const BRINK_TIME: Duration = Duration::from_millis(500);

/// `input_char_wait`で、文字を調べる間隔。
const WAIT_INTERVAL: Duration = Duration::from_millis(1);

/// 初期化前の、文字列入力の設定。
#[derive(Debug, Clone)]
pub(crate) struct TextInputConfig {
    use_tsf: bool,
}

impl Default for TextInputConfig {
    fn default() -> Self {
        Self { use_tsf: true }
    }
}

/// 文字列入力の状態。
pub(crate) struct TextInputState {
    use_tsf: bool,
    chars: RefCell<CharBuffer>,
    /// 最後に入力されたシステム文字。
    system_char: Cell<Option<char>>,
    /// `WM_CHAR`と`WM_SYSCHAR`は、UTF-16の1単位ずつ届く。
    decoder: RefCell<SurrogateDecoder>,
    system_decoder: RefCell<SurrogateDecoder>,
    /// 文字コードか、文字コードのないキー。
    repeat: RefCell<RepeatFilter<Result<usize, usize>>>,
    cancel_time: Cell<Option<Duration>>,
    ime: ImeState,
    active: RefCell<Option<WeakHandle<KeyInputResource>>>,
    color: Cell<KeyInputStringColor>,
    /// `None`なら、既定のフォントを使う。
    font: RefCell<Option<Font>>,
    end_chara_mode: Cell<KeyInputEndCharaMode>,
    /// カーソルを点滅させるか。
    brinks: Cell<bool>,
    brink_time: Cell<Duration>,
    /// 点滅を始めた時刻。
    brink_start: Cell<Instant>,
}

impl TextInputState {
    pub(crate) fn new(config: &TextInputConfig) -> Self {
        Self {
            use_tsf: config.use_tsf,
            chars: RefCell::default(),
            system_char: Cell::default(),
            decoder: RefCell::default(),
            system_decoder: RefCell::default(),
            repeat: RefCell::default(),
            cancel_time: Cell::new(Some(CANCEL_TIME)),
            ime: ImeState::default(),
            active: RefCell::default(),
            color: Cell::default(),
            font: RefCell::default(),
            end_chara_mode: Cell::default(),
            brinks: Cell::new(false),
            brink_time: Cell::new(BRINK_TIME),
            brink_start: Cell::new(Instant::now()),
        }
    }

    /// カーソルを表示した状態から、点滅をやり直す。
    fn reset_brink(&self) {
        self.brink_start.set(Instant::now());
    }

    fn shows_cursor(&self) -> bool {
        !self.brinks.get() || is_lit(self.brink_start.get().elapsed(), self.brink_time.get())
    }

    #[cfg(feature = "testing")]
    pub(crate) fn set_ime_composition(&self, raw: &RawComposition, candidates: Option<Candidates>) {
        self.ime.set_composition(raw, candidates);
    }

    #[cfg(feature = "testing")]
    pub(crate) fn set_brink_elapsed(&self, elapsed: Duration) {
        let start = Instant::now().checked_sub(elapsed);
        self.brink_start
            .set(start.expect("OSの起動より前にはできない"));
    }

    #[cfg(feature = "testing")]
    pub(crate) fn set_tsf_candidates(&self, candidates: Candidates) {
        self.ime.set_tsf_candidates(candidates);
    }

    #[cfg(feature = "testing")]
    pub(crate) fn uses_tsf(&self) -> bool {
        self.ime.uses_tsf()
    }
}

/// 始めてから`elapsed`だけ経ったとき、`interval`ごとに点滅するものを表示するか。
fn is_lit(elapsed: Duration, interval: Duration) -> bool {
    elapsed
        .as_nanos()
        .checked_div(interval.as_nanos())
        .is_none_or(|count| count % 2 == 0)
}

fn current_modifiers() -> Modifiers {
    // SAFETY: このスレッドのキーの状態を調べるだけである。
    let is_down = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) } < 0;
    Modifiers {
        shift: is_down(VK_SHIFT),
        ctrl: is_down(VK_CONTROL),
    }
}

impl Inner {
    /// 文字列入力の準備をする。ウィンドウを作った後に呼ぶ。
    pub(crate) fn create_text_input(&self) -> Result<(), Error> {
        self.create_ime(self.text_input.use_tsf)
    }

    /// ウィンドウとフォントより先に手放すものを手放す。
    pub(crate) fn release_text_input(&self) {
        self.release_ime();
        self.text_input.active.take();
        self.text_input.font.take();
    }

    /// 文字を、現在の修飾キーとともに保管する。いっぱいなら`false`を返す。
    fn stock_char(&self, input: InputChar) -> bool {
        self.text_input.chars.borrow_mut().push(Stocked {
            input,
            modifiers: current_modifiers(),
        })
    }

    /// 短い間隔で続けて届いた、同じ入力でないか。
    fn accepts_repeat(&self, value: Result<usize, usize>) -> bool {
        let state = &self.text_input;
        state
            .repeat
            .borrow_mut()
            .accepts(value, Instant::now(), state.cancel_time.get())
    }

    fn handle_char(&self, code: usize) {
        let Some(ch) = self.text_input.decoder.borrow_mut().push(code as u16) else {
            return;
        };
        if self.ime_takes_char(ch) || !self.accepts_repeat(Ok(ch as usize)) {
            return;
        }
        if let Some(input) = from_wm_char(ch) {
            // いっぱいなら、新しい文字を捨てる。
            self.stock_char(input);
        }
    }

    fn handle_key_down(&self, key: usize) {
        let Some(code) = from_virtual_key(VIRTUAL_KEY(key as u16)) else {
            return;
        };
        // 入力中の文字列は、IMEが編集する。
        if !self.text_input.ime.is_composing() && self.accepts_repeat(Err(key)) {
            self.stock_char(code.into());
        }
    }

    /// `delete`なら取り除いて、最も古い文字を返す。
    fn input_char(&self, delete: bool) -> Option<InputChar> {
        let mut chars = self.text_input.chars.borrow_mut();
        let stocked = if delete { chars.pop() } else { chars.first() };
        stocked.map(|stocked| stocked.input)
    }

    /// 保管している文字と、IMEで入力中の文字列を捨てる。
    fn clear_input_chars(&self) {
        self.cancel_ime();
        self.text_input.chars.borrow_mut().clear();
    }
}

/// 文字の入力とIMEのメッセージを扱う。
pub(crate) fn handle_message(inner: &Inner, message: &Message) -> Option<LRESULT> {
    match message.id {
        WM_CHAR => inner.handle_char(message.wparam.0),
        WM_KEYDOWN => inner.handle_key_down(message.wparam.0),
        WM_SYSCHAR => {
            let state = &inner.text_input;
            let ch = state
                .system_decoder
                .borrow_mut()
                .push(message.wparam.0 as u16);
            if ch.is_some() {
                state.system_char.set(ch);
            }
            // OSに渡すと、メニューを選ぶ文字とみなし、なければ警告音を鳴らす。空白は、ウィンドウのメニューを開く。
            // SAFETY: 処理中のメッセージの宛先なので、有効なウィンドウである。
            let has_menu = !unsafe { GetMenu(message.hwnd) }.is_invalid();
            if !has_menu && ch != Some(' ') {
                return Some(LRESULT(0));
            }
        }
        _ => return inner.handle_ime(message),
    }
    None
}

/// 文字列入力の設定です。
impl DxBuilder {
    /// 変換候補を、TSF(Text Services Framework)から取得するかを設定します。`SetUseTSFFlag`に当たります。
    /// 既定値は`true`です。
    ///
    /// `false`にするか、TSFを使えないときは、IMM(Input Method Manager)から取得します。
    #[doc(alias = "SetUseTSFFlag")]
    pub fn use_tsf_flag(mut self, use_tsf: bool) -> Self {
        self.text_input.use_tsf = use_tsf;
        self
    }
}

/// 入力された文字の関数です。
///
/// キーボードなどから入力された文字は、1024文字まで保管し、古い順に取り出せます。いっぱいの間は、新しい文字を捨てます。
/// アクティブな入力欄([`Dx::set_active_key_input`])があると、[`Dx::process_message`]が、入力欄にすべて渡します。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{CtrlCode, InputChar};
///
/// while dx.process_message()? {
///     while let Some(input) = dx.input_char(true) {
///         match input {
///             InputChar::Char(ch) => println!("{ch}"),
///             InputChar::Ctrl(CtrlCode::Enter) => println!("決定"),
///             InputChar::Ctrl(_) => {}
///         }
///     }
/// }
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// 入力された文字を加えます。`StockInputChar`に当たります。
    ///
    /// Shiftキーなどの状態は、呼び出したときのものを使います。
    ///
    /// # Errors
    ///
    /// 保管できる文字の数を超えるとき、[`InputError::CharBufferFull`]を返します。
    pub fn stock_input_char(&self, input: impl Into<InputChar>) -> Result<(), Error> {
        if self.enter().stock_char(input.into()) {
            Ok(())
        } else {
            Err(InputError::CharBufferFull.into())
        }
    }

    /// 保管している文字と、IMEで入力中の文字列を捨てます。`ClearInputCharBuf`に当たります。
    pub fn clear_input_char_buf(&self) {
        self.enter().clear_input_chars();
        self.enter();
    }

    /// 入力された、最も古い文字を返します。`GetInputChar`と`GetOneChar`に当たります。
    ///
    /// `delete`が`true`なら、保管している文字から取り除きます。文字がなければ`None`を返します。
    #[doc(alias = "GetInputChar")]
    #[doc(alias = "GetOneChar")]
    pub fn input_char(&self, delete: bool) -> Option<InputChar> {
        self.enter().input_char(delete)
    }

    /// 文字が入力されるまで待って、[`Dx::input_char`]と同じように返します。`GetInputCharWait`と`GetOneCharWait`に当たります。
    ///
    /// 待つ間は[`Dx::process_message`]でメッセージを処理します。終了することが決まると、`None`を返します。
    /// アクティブな入力欄があると、文字は入力欄に渡されます。
    ///
    /// # Errors
    ///
    /// - ウィンドウを使わない設定のときは[`Error::Window`]。
    /// - [`Dx::process_message`]が失敗したときは、そのエラー。
    #[doc(alias = "GetInputCharWait")]
    #[doc(alias = "GetOneCharWait")]
    pub fn input_char_wait(&self, delete: bool) -> Result<Option<InputChar>, Error> {
        // ウィンドウを使わない設定では、入力がないまま待ち続けるため、先に確かめる。
        self.enter().window.check_enabled()?;
        while self.process_message()? {
            if let Some(input) = self.input_char(delete) {
                return Ok(Some(input));
            }
            std::thread::sleep(WAIT_INTERVAL);
        }
        Ok(None)
    }

    /// Altキーと同時に入力された、最後の文字を返します。`GetInputSystemChar`に当たります。
    ///
    /// `delete`が`true`なら、返した文字を取り除きます。文字がなければ`None`を返します。
    #[doc(alias = "GetInputSystemChar")]
    pub fn input_system_char(&self, delete: bool) -> Option<char> {
        let state = &self.enter().text_input;
        let ch = state.system_char.get();
        if delete {
            state.system_char.set(None);
        }
        ch
    }

    /// 短い間隔で続けて届いた同じ文字を無視する時間を設定します。`SetWindows10_WM_CHAR_CancelTime`と
    /// `SetUseWindows10_WM_CHAR_CancelTime`に当たります。
    ///
    /// 直前の文字からこの時間が経つまでに届いた、同じ文字を無視します。スクリーンキーボードで、1回の入力が2文字になることを
    /// 防ぐためです。既定値は40ミリ秒です。`None`なら無視しません。
    #[doc(alias = "SetUseWindows10_WM_CHAR_CancelTime")]
    pub fn set_windows10_wm_char_cancel_time(&self, time: Option<Duration>) {
        self.enter().text_input.cancel_time.set(time);
    }
}

/// IMEの関数です。
///
/// アクティブな入力欄がIMEを使う間は、[`Dx::set_use_ime_flag`]の設定によらず、IMEを使えます。
/// 入力中の文字列と変換候補は、OSに代わって、[`Dx::draw_key_input_string`]などで描きます。
impl Dx {
    /// 入力欄がなくても、IMEを使えるようにするかを設定します。`SetUseIMEFlag`に当たります。既定値は`false`です。
    ///
    /// 入力した文字は、[`Dx::input_char`]で取り出します。入力中の文字列は、[`Dx::draw_ime_input_string`]で描きます。
    pub fn set_use_ime_flag(&self, use_ime: bool) {
        let inner = self.enter();
        inner.text_input.ime.use_flag.set(use_ime);
        inner.update_ime();
        self.enter();
    }

    /// [`Dx::set_use_ime_flag`]の設定を返します。`GetUseIMEFlag`に当たります。
    pub fn use_ime_flag(&self) -> bool {
        self.enter().text_input.ime.use_flag.get()
    }

    /// IMEで入力中の文字数を、入力欄にあと何文字入力できるかに合わせて制限するかを設定します。
    /// `SetInputStringMaxLengthIMESync`に当たります。既定値は`false`です。
    ///
    /// 超えた文字は、[`Dx::process_message`]で捨てます。
    #[doc(alias = "SetInputStringMaxLengthIMESync")]
    pub fn set_input_string_max_length_ime_sync(&self, sync: bool) {
        self.enter().text_input.ime.sync_max_length.set(sync);
    }

    /// 入力欄で、IMEで入力中にできる文字数の上限を設定します。`SetIMEInputStringMaxLength`に当たります。
    /// `None`(既定値)なら、制限しません。
    ///
    /// 超えた文字は、[`Dx::process_message`]で捨てます。
    #[doc(alias = "SetIMEInputStringMaxLength")]
    pub fn set_ime_input_string_max_length(&self, max_length: Option<usize>) {
        self.enter().text_input.ime.max_length.set(max_length);
    }

    /// IMEの入力モードを返します。`GetIMEInputModeStr`に当たります。
    ///
    /// 表示する名前は、[`ImeInputMode::name`]で得られます。IMEを使えないときと、直接入力のときは`None`を返します。
    #[doc(alias = "GetIMEInputModeStr")]
    pub fn ime_input_mode_str(&self) -> Option<ImeInputMode> {
        self.enter().ime_input_mode()
    }

    /// IMEで入力中の情報を返します。`GetIMEInputData`に当たります。入力中の文字列がなければ`None`を返します。
    #[doc(alias = "GetIMEInputData")]
    pub fn ime_input_data(&self) -> Option<ImeInputData> {
        self.enter().text_input.ime.data()
    }

    /// IMEで入力中の文字列を替えます。`SetIMEInputString`に当たります。
    ///
    /// 入力中の文字列がなければ、何もしません。IMEが対応していなければ、変わらないことがあります。
    #[doc(alias = "SetIMEInputString")]
    #[doc(alias = "SetIMEInputStringWithStrLen")]
    pub fn set_ime_input_string(&self, text: &str) {
        self.enter().set_ime_input_string(text);
        self.enter();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 間隔ごとに点滅する() {
        let ms = Duration::from_millis;
        for (elapsed, lit) in [
            (0, true),
            (499, true),
            (500, false),
            (999, false),
            (1000, true),
        ] {
            assert_eq!(is_lit(ms(elapsed), ms(500)), lit, "{elapsed}");
        }
        // 間隔が0なら、常に表示する。
        assert!(is_lit(ms(3), Duration::ZERO));
    }
}
