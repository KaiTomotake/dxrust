//! IMM32の関数。

use windows::Win32::{
    Foundation::HWND,
    UI::Input::Ime::{
        CPS_CANCEL,
        GCS_COMPATTR,
        GCS_COMPCLAUSE,
        GCS_COMPSTR,
        GCS_CURSORPOS,
        HIMC,
        IME_COMPOSITION_STRING,
        IME_CONVERSION_MODE,
        ImmAssociateContext,
        ImmGetCandidateListW,
        ImmGetCompositionStringW,
        ImmGetContext,
        ImmGetConversionStatus,
        ImmGetOpenStatus,
        ImmNotifyIME,
        ImmReleaseContext,
        ImmSetCompositionStringW,
        ImmSetOpenStatus,
        NI_COMPOSITIONSTR,
        NI_SETCANDIDATE_PAGESIZE,
        NI_SETCANDIDATE_PAGESTART,
        NOTIFY_IME_ACTION,
        NOTIFY_IME_INDEX,
        RECONVERTSTRING,
        SCS_QUERYRECONVERTSTRING,
        SCS_SETRECONVERTSTRING,
        SCS_SETSTR,
    },
};

use super::composition::{Candidates, RawComposition};

/// ウィンドウの入力コンテキストを`context`に替え、前のものを返す。`None`なら、IMEを使えなくする。
pub(super) fn associate(hwnd: HWND, context: Option<HIMC>) -> Option<HIMC> {
    // SAFETY: このスレッドのウィンドウと、そのウィンドウから外した入力コンテキストである。
    let old = unsafe { ImmAssociateContext(hwnd, context.unwrap_or_default()) };
    (!old.is_invalid()).then_some(old)
}

/// ウィンドウに関連付けられた入力コンテキスト。破棄すると、OSに返す。
///
/// 関数の多くは、処理中にウィンドウへメッセージを送る。
pub(super) struct ImmContext {
    hwnd: HWND,
    context: HIMC,
}

impl ImmContext {
    /// IMEを使えないときは`None`を返す。
    pub(super) fn get(hwnd: HWND) -> Option<Self> {
        // SAFETY: このスレッドのウィンドウである。成功したら`Drop`で返す。
        let context = unsafe { ImmGetContext(hwnd) };
        (!context.is_invalid()).then_some(Self { hwnd, context })
    }

    /// IMEが有効か。直接入力の間は`false`になる。
    pub(super) fn is_open(&self) -> bool {
        // SAFETY: 取得している入力コンテキストである。
        unsafe { ImmGetOpenStatus(self.context) }.as_bool()
    }

    pub(super) fn set_open(&self, open: bool) {
        // SAFETY: 取得している入力コンテキストである。IMEによっては対応していないため、失敗は無視する。
        let _ = unsafe { ImmSetOpenStatus(self.context, open.into()) };
    }

    pub(super) fn conversion_mode(&self) -> Option<IME_CONVERSION_MODE> {
        let mut mode = IME_CONVERSION_MODE::default();
        // SAFETY: 取得している入力コンテキストで、`mode`は書き込み可能である。変換モードは省略できる。
        unsafe { ImmGetConversionStatus(self.context, Some(&mut mode), None) }
            .as_bool()
            .then_some(mode)
    }

    /// 入力中の文字列の情報を、`T`の列として得る。なければ空の`Vec`を返す。
    fn data<T: Copy + Default>(&self, kind: IME_COMPOSITION_STRING) -> Vec<T> {
        // SAFETY: 取得している入力コンテキストで、長さ0のバッファには書き込まれない。
        let size = unsafe { ImmGetCompositionStringW(self.context, kind, None, 0) };
        // エラーは負の値で返る。
        let num = usize::try_from(size).unwrap_or(0) / size_of::<T>();
        let mut data = vec![T::default(); num];
        // SAFETY: `data`は、渡した大きさだけ書き込み可能で、`T`は、すべてのビットの並びが有効な整数である。
        let size = unsafe {
            ImmGetCompositionStringW(
                self.context,
                kind,
                Some(data.as_mut_ptr().cast()),
                size_of_val(&*data) as u32,
            )
        };
        data.truncate(usize::try_from(size).unwrap_or(0) / size_of::<T>());
        data
    }

    /// `GCS_COMPSTR`か`GCS_RESULTSTR`の文字列。
    pub(super) fn string(&self, kind: IME_COMPOSITION_STRING) -> Vec<u16> {
        self.data(kind)
    }

    pub(super) fn composition(&self) -> RawComposition {
        // SAFETY: 取得している入力コンテキストで、この種類の値は、バッファではなく戻り値で返る。
        let cursor = unsafe { ImmGetCompositionStringW(self.context, GCS_CURSORPOS, None, 0) };
        RawComposition {
            text: self.string(GCS_COMPSTR),
            // 位置は下位16ビットに入る。
            cursor: usize::try_from(cursor).unwrap_or(0) & 0xFFFF,
            clauses: self.data(GCS_COMPCLAUSE),
            attributes: self.data(GCS_COMPATTR),
        }
    }

    /// 入力中の文字列を`text`に替える。替えられなければ`false`を返す。
    pub(super) fn set_string(&self, text: &[u16]) -> bool {
        // SAFETY: `text`は、渡した大きさだけ読み取れる。読みは指定しない。
        unsafe {
            ImmSetCompositionStringW(
                self.context,
                SCS_SETSTR,
                Some(text.as_ptr().cast()),
                size_of_val(text) as u32,
                None,
                0,
            )
        }
        .as_bool()
    }

    /// 入力中の文字列を捨てる。
    pub(super) fn cancel(&self) {
        self.notify(NI_COMPOSITIONSTR, CPS_CANCEL, 0);
    }

    /// 1ページの候補の数と、表示する最初の候補の番号を、IMEに知らせる。
    pub(super) fn set_candidate_page(&self, size: u32, start: u32) {
        // 索引は、候補の一覧の番号である。
        self.notify(NI_SETCANDIDATE_PAGESIZE, NOTIFY_IME_INDEX(0), size);
        self.notify(NI_SETCANDIDATE_PAGESTART, NOTIFY_IME_INDEX(0), start);
    }

    fn notify(&self, action: NOTIFY_IME_ACTION, index: NOTIFY_IME_INDEX, value: u32) {
        // SAFETY: 取得している入力コンテキストに、整数だけを渡す。IMEによっては対応していないため、
        // 失敗は無視する。
        let _ = unsafe { ImmNotifyIME(self.context, action, index, value) };
    }

    pub(super) fn candidates(&self) -> Candidates {
        // SAFETY: 取得している入力コンテキストで、長さ0のバッファには書き込まれない。
        let size = unsafe { ImmGetCandidateListW(self.context, 0, None, 0) };
        // `CANDIDATELIST`に必要な4バイトの境界に揃える。
        let mut data = vec![0u32; (size as usize).div_ceil(size_of::<u32>())];
        // SAFETY: `data`は、渡した大きさだけ書き込み可能である。
        let size = unsafe {
            ImmGetCandidateListW(
                self.context,
                0,
                Some(data.as_mut_ptr().cast()),
                size_of_val(&*data) as u32,
            )
        };
        let bytes: Vec<u8> = data.iter().flat_map(|value| value.to_ne_bytes()).collect();
        Candidates::parse(bytes.get(..size as usize).unwrap_or_default())
    }

    /// 再変換を始める。始められなければ`false`を返す。
    ///
    /// # Safety
    ///
    /// `string`は、その`dwSize`バイトの、読み書きできるメモリの先頭にある構造体を指し、`dwStrOffset`などは、
    /// そのメモリの中の文字列を表していなければならない。
    pub(super) unsafe fn reconvert(&self, string: *mut RECONVERTSTRING) -> bool {
        let set = |kind| {
            // SAFETY: 呼び出し元が保証する。IMEは、変換できる範囲に合わせて、構造体を書き換えることがある。
            unsafe {
                let size = (*string).dwSize;
                let string = Some(string.cast_const().cast());
                ImmSetCompositionStringW(self.context, kind, string, size, None, 0)
            }
            .as_bool()
        };
        // 変換できる範囲に直させてから始める。
        set(SCS_QUERYRECONVERTSTRING);
        set(SCS_SETRECONVERTSTRING)
    }
}

impl Drop for ImmContext {
    fn drop(&mut self) {
        // SAFETY: `ImmGetContext`の成功と1対1で対応する。失敗しても、できることはない。
        let _ = unsafe { ImmReleaseContext(self.hwnd, self.context) };
    }
}
