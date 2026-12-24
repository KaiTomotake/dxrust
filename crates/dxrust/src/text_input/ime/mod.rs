//! IME。入力中の文字列と変換候補を、OSに表示させずに受け取る。
//!
//! 入力中の文字列はIMM、変換候補はTSFから得る。TSFを使えなければ、候補もIMMから得る。
//! 得た値の変換は`composition`にまとめ、OSの関数を呼ばずに試験できるようにする。

mod composition;
mod imm;
mod tsf;

use std::cell::{Cell, RefCell};

use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT},
    UI::{
        Input::{
            Ime::{
                GCS_RESULTSTR,
                HIMC,
                IMN_CHANGECANDIDATE,
                IMN_CLOSECANDIDATE,
                IMN_OPENCANDIDATE,
                IMN_SETCANDIDATEPOS,
                IMR_RECONVERTSTRING,
                RECONVERTSTRING,
            },
            KeyboardAndMouse::GetKeyboardLayout,
        },
        WindowsAndMessaging::{
            DefWindowProcW,
            WM_IME_COMPOSITION,
            WM_IME_ENDCOMPOSITION,
            WM_IME_NOTIFY,
            WM_IME_REQUEST,
            WM_IME_SETCONTEXT,
            WM_IME_STARTCOMPOSITION,
        },
    },
};

pub(crate) use self::composition::{Candidates, Composition, RawComposition};
pub use self::composition::{ImeInputData, ImeInputMode};
use self::{
    composition::{Reconversion, utf16_range},
    imm::ImmContext,
    tsf::Tsf,
};
use super::letter::{floor, take};
use crate::{Error, app::Inner, window::Message};

/// IMEの状態。
#[derive(Default)]
pub(super) struct ImeState {
    /// 入力欄がなくても、IMEを使うか。
    pub(super) use_flag: Cell<bool>,
    /// ウィンドウで、IMEを使えるようにしているか。
    enabled: Cell<bool>,
    /// 使えない間、ウィンドウから外している入力コンテキスト。
    context: Cell<Option<HIMC>>,
    /// IMEで入力中か。
    composing: Cell<bool>,
    composition: RefCell<Composition>,
    /// IMMから得た変換候補。
    candidates: RefCell<Option<Candidates>>,
    tsf: RefCell<Option<Tsf>>,
    /// IMEに知らせた、1ページの候補の数と、最初の候補の番号。
    page: Cell<Option<(u32, u32)>>,
    /// ウィンドウがアクティブになり、IMEを開き直す必要があるか。
    needs_reopen: Cell<bool>,
    /// 入力中の文字数を、入力欄の残りの文字数までに制限するか。
    pub(super) sync_max_length: Cell<bool>,
    /// 入力中の文字数の上限。
    pub(super) max_length: Cell<Option<usize>>,
}

impl ImeState {
    pub(super) fn is_composing(&self) -> bool {
        self.composing.get()
    }

    /// 入力中の文字列。なければ`None`。
    pub(super) fn composition(&self) -> Option<Composition> {
        let composition = self.composition.borrow();
        (!composition.text.is_empty()).then(|| composition.clone())
    }

    pub(super) fn candidates(&self) -> Option<Candidates> {
        let tsf = self.tsf.borrow();
        let candidates = match &*tsf {
            Some(tsf) => tsf.candidates(),
            None => None,
        };
        candidates
            .or_else(|| self.candidates.borrow().clone())
            .filter(|candidates| !candidates.list.is_empty())
    }

    pub(super) fn data(&self) -> Option<ImeInputData> {
        let composition = self.composition()?;
        let candidates = self.candidates();
        Some(ImeInputData {
            select_clause: composition
                .clauses
                .iter()
                .position(|clause| clause.start == composition.cursor),
            input_string: composition.text,
            cursor_position: composition.cursor,
            clauses: composition.clauses,
            select_candidate: candidates.as_ref().map(|candidates| candidates.selected),
            candidates: candidates.unwrap_or_default().list,
            convert: composition.converted,
        })
    }

    /// 読み取った文字列と候補を捨てる。
    fn clear(&self) {
        self.composing.set(false);
        self.composition.take();
        self.clear_candidates();
    }

    fn clear_candidates(&self) {
        self.candidates.take();
        if let Some(tsf) = &*self.tsf.borrow() {
            tsf.clear();
        }
        self.page.take();
    }

    #[cfg(feature = "testing")]
    pub(super) fn set_composition(&self, raw: &RawComposition, candidates: Option<Candidates>) {
        self.composing.set(!raw.text.is_empty());
        self.composition.replace(Composition::new(raw));
        self.candidates.replace(candidates);
    }

    #[cfg(feature = "testing")]
    pub(super) fn set_tsf_candidates(&self, candidates: Candidates) {
        let tsf = self.tsf.borrow();
        tsf.as_ref()
            .expect("TSFを使っていない")
            .set_candidates(candidates);
    }

    #[cfg(feature = "testing")]
    pub(super) fn uses_tsf(&self) -> bool {
        self.tsf.borrow().is_some()
    }
}

impl Inner {
    fn ime_context(&self) -> Option<ImmContext> {
        ImmContext::get(self.window.hwnd().ok()?)
    }

    /// IMEを使う準備をする。IMEは、必要になるまで使えなくしておく。
    pub(super) fn create_ime(&self, use_tsf: bool) -> Result<(), Error> {
        let Ok(hwnd) = self.window.hwnd() else {
            return Ok(());
        };
        let state = &self.text_input.ime;
        state.context.set(imm::associate(hwnd, None));
        if use_tsf {
            match Tsf::new(self.com()) {
                Ok(tsf) => {
                    state.tsf.replace(Some(tsf));
                }
                // 候補をIMMから得れば、入力はできる。
                Err(error) => self.log.add_system(format_args!(
                    "TSFを使えないため、変換候補をIMMから取得します: {error}"
                ))?,
            }
        }
        Ok(())
    }

    /// IMEの状態を、`create_ime`の前に戻す。
    pub(super) fn release_ime(&self) {
        let state = &self.text_input.ime;
        if let (Ok(hwnd), Some(context)) = (self.window.hwnd(), state.context.take()) {
            // 使用中なら、ウィンドウにはすでに同じものが関連付けられている。
            imm::associate(hwnd, Some(context));
        }
        // 手放す間は、借用を残さない。
        let tsf = state.tsf.take();
        drop(tsf);
        state.clear();
        state.enabled.set(false);
    }

    /// IMEを使えるようにするかを、設定とアクティブな入力欄に合わせる。
    pub(super) fn update_ime(&self) {
        let state = &self.text_input.ime;
        let enable = state.use_flag.get()
            || self
                .active_key_input()
                .is_some_and(|input| input.resource().uses_ime());
        let Ok(hwnd) = self.window.hwnd() else {
            return;
        };
        let Some(context) = state.context.get() else {
            return;
        };
        if state.enabled.replace(enable) == enable {
            return;
        }
        if enable {
            imm::associate(hwnd, Some(context));
        } else {
            self.cancel_ime();
            imm::associate(hwnd, None);
            state.clear();
        }
    }

    /// 入力中の文字列を捨てる。
    pub(super) fn cancel_ime(&self) {
        if let Some(context) = self.ime_context() {
            context.cancel();
        }
    }

    /// 現在の入力モード。IMEを使えないか、直接入力なら`None`。
    pub(super) fn ime_input_mode(&self) -> Option<ImeInputMode> {
        let context = self.ime_context().filter(ImmContext::is_open)?;
        context.conversion_mode().map(ImeInputMode::new)
    }

    /// 入力中の文字列を`text`に替える。入力中でなければ、何もしない。
    pub(super) fn set_ime_input_string(&self, text: &str) {
        if self.text_input.ime.composition().is_none() {
            return;
        }
        if let Some(context) = self.ime_context() {
            // 変わった文字列は、`WM_IME_COMPOSITION`で受け取る。
            context.set_string(&utf16(text));
        }
    }

    /// `WM_CHAR`の文字を、IMEが受け取ったものとして無視するか。
    pub(super) fn ime_takes_char(&self, ch: char) -> bool {
        // SAFETY: このスレッドの設定を調べるだけである。
        let layout = unsafe { GetKeyboardLayout(0) };
        // 下位16ビットが言語で、その下位10ビットが主言語。
        let language = layout.0 as usize as u32 & 0x3FF;
        self.text_input.ime.is_composing()
            || (takes_all_chars(language, ch)
                && self.ime_context().is_some_and(|context| context.is_open()))
    }

    /// アクティブになった後にIMEを開き直す。入力中の文字列は引き継ぐ。
    ///
    /// Windowsが、別のアプリから戻った後に、IMEへの入力を受け付けなくなることがあるため。
    pub(super) fn reopen_ime(&self) {
        if !self.text_input.ime.needs_reopen.take() {
            return;
        }
        let Some(context) = self.ime_context().filter(ImmContext::is_open) else {
            return;
        };
        let text = context.composition().text;
        context.cancel();
        context.set_open(false);
        context.set_open(true);
        if !text.is_empty() {
            context.set_string(&text);
        }
    }

    pub(crate) fn request_ime_reopen(&self) {
        self.text_input.ime.needs_reopen.set(true);
    }

    /// 入力中の文字列が上限の文字数を超えていれば、超えた部分を捨てる。
    pub(super) fn limit_ime(&self, remaining: usize) {
        let state = &self.text_input.ime;
        let Some(composition) = state.composition() else {
            return;
        };
        let (sync, max_length) = (state.sync_max_length.get(), state.max_length.get());
        let Some(text) = truncate(&composition.text, remaining, sync, max_length) else {
            return;
        };
        if let Some(context) = self.ime_context() {
            context.cancel();
            if !text.is_empty() {
                context.set_string(&utf16(text));
            }
        }
    }

    /// 描いた変換候補の範囲を、IMEに知らせる。
    pub(super) fn set_ime_candidate_page(&self, size: usize, start: usize) {
        let page = (size as u32, start as u32);
        if self.text_input.ime.page.replace(Some(page)) == Some(page) {
            return;
        }
        if let Some(context) = self.ime_context() {
            context.set_candidate_page(page.0, page.1);
        }
    }

    pub(super) fn handle_ime(&self, message: &Message) -> Option<LRESULT> {
        let state = &self.text_input.ime;
        match message.id {
            WM_IME_SETCONTEXT => {
                // `lParam`を0にすると、OSは、IMEのウィンドウを表示しない。
                // SAFETY: OSから受け取った引数を渡す。`lParam`は、表示する部分のフラグである。
                let result =
                    unsafe { DefWindowProcW(message.hwnd, message.id, message.wparam, LPARAM(0)) };
                return Some(result);
            }
            WM_IME_STARTCOMPOSITION => {
                state.composition.take();
                state.composing.set(true);
            }
            WM_IME_ENDCOMPOSITION => {
                state.composition.take();
                state.composing.set(false);
            }
            WM_IME_COMPOSITION => self.read_composition(message),
            WM_IME_NOTIFY => match message.wparam.0 as u32 {
                IMN_CHANGECANDIDATE | IMN_OPENCANDIDATE | IMN_SETCANDIDATEPOS => {
                    if state.tsf.borrow().is_none() {
                        let candidates = ImmContext::get(message.hwnd)
                            .map(|context| context.candidates())
                            .filter(|candidates| !candidates.list.is_empty());
                        if candidates.is_some() {
                            state.candidates.replace(candidates);
                        }
                    }
                }
                IMN_CLOSECANDIDATE => state.clear_candidates(),
                _ => return None,
            },
            WM_IME_REQUEST if message.wparam.0 as u32 == IMR_RECONVERTSTRING => {
                return self.reconvert(message.hwnd, message.lparam);
            }
            _ => return None,
        }
        self.text_input.reset_brink();
        Some(LRESULT(0))
    }

    fn read_composition(&self, message: &Message) {
        let Some(context) = ImmContext::get(message.hwnd) else {
            return;
        };
        let has_result = message.lparam.0 as u32 & GCS_RESULTSTR.0 != 0;
        let result = has_result.then(|| context.string(GCS_RESULTSTR));
        self.receive_composition(result.as_deref(), &context.composition());
    }

    /// 確定した文字列`result`を保管し、入力中の文字列を`raw`に替える。
    ///
    /// 確定した後に、続きの文字列が`raw`に残っていることもある。
    pub(crate) fn receive_composition(&self, result: Option<&[u16]>, raw: &RawComposition) {
        let state = &self.text_input.ime;
        if let Some(result) = result {
            for ch in char::decode_utf16(result.iter().copied()).flatten() {
                self.stock_char(ch.into());
            }
            state.clear_candidates();
        }
        state.composition.replace(Composition::new(raw));
    }

    /// 入力欄の文字列の再変換を始める。
    ///
    /// 始められたら、対象の文字列を選択範囲にする。確定した文字列が、選択範囲を置き換える。
    fn reconvert(&self, hwnd: HWND, lparam: LPARAM) -> Option<LRESULT> {
        let input = self.active_key_input()?;
        let editor = &input.resource().editor;
        let (request, has_select) = {
            let editor = editor.borrow();
            let select = editor.select_range();
            let has_select = select.is_some();
            let request = Reconversion::new(editor.text(), select, editor.cursor());
            (request, has_select)
        };
        // 終端を含める。
        let size = size_of::<RECONVERTSTRING>() + (request.text.len() + 1) * size_of::<u16>();
        let result = Some(LRESULT(size as isize));
        let string = lparam.0 as *mut RECONVERTSTRING;
        if string.is_null() {
            return result;
        }
        // SAFETY: `lParam`が0でなければ、OSが、`dwSize`に大きさを設定したメモリを渡す。
        let capacity = unsafe { (*string).dwSize } as usize;
        if capacity < size {
            return Some(LRESULT(0));
        }
        // SAFETY: 書き込む大きさは、上で確かめた`capacity`を超えない。メモリの境界は、構造体に揃っていて、
        // 直後の`u16`にも足りる。
        unsafe {
            string.write(RECONVERTSTRING {
                dwSize: capacity as u32,
                dwVersion: 0,
                dwStrLen: request.text.len() as u32,
                dwStrOffset: size_of::<RECONVERTSTRING>() as u32,
                dwCompStrLen: request.target.len() as u32,
                dwCompStrOffset: (request.target.start * size_of::<u16>()) as u32,
                dwTargetStrLen: 0,
                dwTargetStrOffset: 0,
            });
            let text = string.add(1).cast::<u16>();
            text.copy_from_nonoverlapping(request.text.as_ptr(), request.text.len());
            text.add(request.text.len()).write(0);
        }
        let context = ImmContext::get(hwnd)?;
        // SAFETY: 上で、`capacity`に収まる文字列と構造体を書き込んだ。
        if unsafe { context.reconvert(string, capacity as u32) } {
            // SAFETY: 構造体は、`SendMessage`で受け取った間は有効である。
            let string = unsafe { string.read() };
            let mut editor = editor.borrow_mut();
            if !has_select {
                let start = string.dwCompStrOffset as usize / size_of::<u16>();
                let range = start..start.saturating_add(string.dwCompStrLen as usize);
                let text = editor.text();
                let range = utf16_range(text, range);
                let range = floor(text, range.start)..floor(text, range.end);
                editor.set_select(Some((range.end, range.start)));
            }
            // 変換中の文字列を、元の文字列に重ねて描く。
            if let Some(range) = editor.select_range() {
                editor.set_select(Some((range.end, range.start)));
                editor.set_cursor(range.start);
            }
        }
        result
    }
}

/// 入力中の文字列が、上限`max_length`と、`sync`なら入力欄の残りの文字数`remaining`も超えないように、収まる部分を返す。
///
/// 収まっていれば`None`を返す。
fn truncate(text: &str, remaining: usize, sync: bool, max_length: Option<usize>) -> Option<&str> {
    let remaining = sync.then_some(remaining);
    let max_length = [remaining, max_length].into_iter().flatten().min()?;
    let truncated = take(text, max_length);
    (truncated.len() < text.len()).then_some(truncated)
}

fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// IMEが有効な間、組み立て中でなくても、文字の入力をすべてIMEから受け取るか。
///
/// 日本語のIMEでは、`WM_CHAR`でも同じ文字が届くことがあるため、`WM_CHAR`の方を無視する。
/// ほかの言語のIMEは、有効なままでも英数字を`WM_CHAR`で送る。
fn takes_all_chars(primary_language: u32, ch: char) -> bool {
    /// `LANG_JAPANESE`。
    const JAPANESE: u32 = 0x11;
    // 空白と制御文字は、入力中でなければ`WM_CHAR`だけで届く。
    primary_language == JAPANESE && ch > ' '
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 入力中の文字列を上限に収める() {
        for (remaining, max_length, expected) in [
            (None, None, None),
            (Some(3), None, None),
            (Some(2), None, Some("あ葛\u{E0100}")),
            (Some(0), None, Some("")),
            (None, Some(3), None),
            (None, Some(1), Some("あ")),
            (Some(1), Some(2), Some("あ")),
            (Some(2), Some(1), Some("あ")),
            (Some(3), Some(4), None),
        ] {
            // 異体字の番号は、前の文字に含める。
            let text = "あ葛\u{E0100}😀";
            // 同期しなければ、残りの文字数によらない。
            let (remaining, sync) = (remaining.unwrap_or(0), remaining.is_some());
            assert_eq!(
                truncate(text, remaining, sync, max_length),
                expected,
                "{remaining} {sync} {max_length:?}"
            );
        }
        assert_eq!(truncate("", 0, true, None), None);
    }

    #[test]
    fn 日本語のimeだけが文字をすべて受け取る() {
        // LANG_JAPANESE、LANG_ENGLISH、LANG_KOREAN、LANG_CHINESE
        for ch in ['!', 'a', 'あ', '\u{7F}'] {
            assert!(takes_all_chars(0x11, ch));
            for language in [0x09, 0x12, 0x04] {
                assert!(!takes_all_chars(language, ch));
            }
        }
        for ch in [' ', '\r', '\u{8}'] {
            assert!(!takes_all_chars(0x11, ch));
        }
    }
}
