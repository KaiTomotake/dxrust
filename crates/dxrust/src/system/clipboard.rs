//! クリップボードの文字列。

use std::{cell::Cell, time::Duration};

use dxrust_core::CharCodeFormat;
use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
    System::{
        DataExchange::{
            CloseClipboard,
            EmptyClipboard,
            GetClipboardData,
            IsClipboardFormatAvailable,
            OpenClipboard,
            SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        Ole::CF_UNICODETEXT,
    },
};

use crate::{Dx, Error, OsError, SystemError, app::Inner, error::OsResultExt as _, window::wide};

const TEXT_FORMAT: u32 = CF_UNICODETEXT.0 as u32;

/// ほかのアプリがクリップボードを使っているときに、開き直す回数と間隔。
const OPEN_ATTEMPTS: u32 = 10;
const OPEN_INTERVAL: Duration = Duration::from_millis(10);

thread_local! {
    /// このスレッドがクリップボードを開いているか。
    static IS_OPEN: Cell<bool> = const { Cell::new(false) };
}

/// 開いているクリップボード。破棄すると閉じる。
struct Clipboard;

impl Clipboard {
    fn open(owner: Option<HWND>) -> Result<Self, SystemError> {
        // OSは、開いているウィンドウがもう一度開くのを許す。閉じると、外側の処理の途中で閉じてしまう。
        if IS_OPEN.get() {
            return Err(SystemError::ClipboardInUse);
        }
        let mut attempt = 1;
        loop {
            // SAFETY: `owner`は、このスレッドのウィンドウか、なしである。成功したら`Drop`で閉じる。
            match unsafe { OpenClipboard(owner) }.os("OpenClipboard") {
                Ok(()) => {
                    IS_OPEN.set(true);
                    return Ok(Self);
                }
                Err(error) if attempt == OPEN_ATTEMPTS => return Err(error.into()),
                Err(_) => {
                    attempt += 1;
                    std::thread::sleep(OPEN_INTERVAL);
                }
            }
        }
    }

    /// 文字列を、終端の前までのUTF-16LEのバイト列として返す。
    fn text(&self) -> Result<Option<Vec<u8>>, OsError> {
        // SAFETY: 形式の番号を渡すだけである。
        if unsafe { IsClipboardFormatAvailable(TEXT_FORMAT) }.is_err() {
            return Ok(None);
        }
        // SAFETY: このスレッドがクリップボードを開いている。
        let data = unsafe { GetClipboardData(TEXT_FORMAT) }.os("GetClipboardData")?;
        let memory = LockedMemory::new(HGLOBAL(data.0))?;
        // SAFETY: メモリはクリップボードが所有し、閉じるまで解放されない。`memory`が固定している間は
        // 動かず、所有権を渡したアプリは内容を書き換えられない。大きさはOSから得た値である。
        let bytes = unsafe { std::slice::from_raw_parts(memory.address, memory.size()) };
        Ok(Some(until_terminator(bytes).to_vec()))
    }

    /// 内容を消し、終端付きのUTF-16の文字列を格納する。
    fn set_text(&self, text: &[u16]) -> Result<(), OsError> {
        // 確保に失敗したときに元の内容を失わないように、消す前に用意する。
        let memory = GlobalMemory::new(text)?;
        // SAFETY: このスレッドがクリップボードを開いている。
        unsafe { EmptyClipboard() }.os("EmptyClipboard")?;
        // SAFETY: `memory`は`GMEM_MOVEABLE`で確保した、終端付きのUTF-16の文字列である。
        unsafe { SetClipboardData(TEXT_FORMAT, Some(HANDLE(memory.0.0))) }
            .os("SetClipboardData")?;
        // 成功したら、所有権はOSに移る。
        std::mem::forget(memory);
        Ok(())
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: このスレッドが開いたクリップボードを、1回だけ閉じる。
        // 開いている限り失敗しない。
        let _ = unsafe { CloseClipboard() };
        IS_OPEN.set(false);
    }
}

/// UTF-16の終端より前を返す。終端がなければ、全体を返す。余った1バイトは無視する。
fn until_terminator(bytes: &[u8]) -> &[u8] {
    let units = bytes.as_chunks::<2>().0;
    let end = units.iter().position(|unit| *unit == [0, 0]);
    units[..end.unwrap_or(units.len())].as_flattened()
}

/// 所有しているグローバルメモリ。
struct GlobalMemory(HGLOBAL);

impl GlobalMemory {
    fn new(units: &[u16]) -> Result<Self, OsError> {
        // SAFETY: 大きさを渡すだけである。成功したら`Drop`で解放する。
        let memory =
            Self(unsafe { GlobalAlloc(GMEM_MOVEABLE, size_of_val(units)) }.os("GlobalAlloc")?);
        let locked = LockedMemory::new(memory.0)?;
        // SAFETY: 書き込み先は、`units`と同じ大きさで確保し、固定した別のメモリである。
        // `GlobalAlloc`のメモリは、`u16`に必要な境界に揃っている。
        unsafe {
            units
                .as_ptr()
                .copy_to_nonoverlapping(locked.address.cast(), units.len());
        }
        drop(locked);
        Ok(memory)
    }
}

impl Drop for GlobalMemory {
    fn drop(&mut self) {
        // SAFETY: 所有しているメモリを、1回だけ解放する。成功すると無効な値が返るため、
        // `windows`クレートの`Result`は成否を表さない。
        let _ = unsafe { GlobalFree(Some(self.0)) };
    }
}

/// 固定したグローバルメモリ。破棄すると固定を解く。
struct LockedMemory {
    memory: HGLOBAL,
    address: *mut u8,
}

impl LockedMemory {
    fn new(memory: HGLOBAL) -> Result<Self, OsError> {
        // SAFETY: `memory`は、確保したメモリか、開いているクリップボードが所有するメモリである。
        let address = unsafe { GlobalLock(memory) };
        if address.is_null() {
            return Err(OsError::last("GlobalLock"));
        }
        Ok(Self {
            memory,
            address: address.cast(),
        })
    }

    fn size(&self) -> usize {
        // SAFETY: 固定しているメモリのハンドルである。
        unsafe { GlobalSize(self.memory) }
    }
}

impl Drop for LockedMemory {
    fn drop(&mut self) {
        // SAFETY: `GlobalLock`の成功と、1対1で対応する。固定の数が0になったときも
        // `FALSE`が返るため、`windows`クレートの`Result`は成否を表さない。
        let _ = unsafe { GlobalUnlock(self.memory) };
    }
}

impl Inner {
    fn open_clipboard(&self) -> Result<Clipboard, SystemError> {
        // ウィンドウがなければ、どのウィンドウにも関連付けずに開く。文書では、この場合に
        // `SetClipboardData`が失敗するとされているが、実際には成功し、試験でも確かめている。
        Clipboard::open(self.window.hwnd().ok())
    }

    pub(crate) fn clipboard_text(&self) -> Result<Option<String>, Error> {
        let bytes = self.open_clipboard()?.text().map_err(SystemError::from)?;
        Ok(bytes
            .map(|bytes| CharCodeFormat::Utf16Le.decode(&bytes))
            .transpose()?)
    }

    pub(crate) fn set_clipboard_text(&self, text: &str) -> Result<(), Error> {
        let text = wide("text", text)?;
        Ok(self
            .open_clipboard()?
            .set_text(&text)
            .map_err(SystemError::from)?)
    }
}

/// クリップボードの関数です。
///
/// ほかのアプリがクリップボードを使っているときは、約0.1秒の間だけ空くのを待ちます。
impl Dx {
    /// クリップボードの文字列を返します。`GetClipboardText`に当たります。
    ///
    /// 文字列が入っていないときは`None`を返します。
    ///
    /// # Errors
    ///
    /// - ほかのアプリが使い続けているなどの理由で読めないときと、クリップボードの処理の途中で届いたメッセージの処理
    ///   ([`Dx::set_hook_win_proc`]の関数など)から呼んだときは[`Error::System`]。
    /// - 対になっていないサロゲートを含むときは[`Error::Core`]。
    pub fn clipboard_text(&self) -> Result<Option<String>, Error> {
        let result = self.enter().clipboard_text();
        // 内容を遅れて用意する相手がこのウィンドウだと、処理中にメッセージが届く。
        self.enter();
        result
    }

    /// クリップボードに文字列を格納します。`SetClipboardText`に当たります。
    ///
    /// # Errors
    ///
    /// - ヌル文字を含むときは[`Error::Core`]。クリップボードは変わりません。
    /// - ほかのアプリが使い続けているなどの理由で格納できないときは[`Error::System`]。
    ///   前の内容が消えていることもあります。
    pub fn set_clipboard_text(&self, text: &str) -> Result<(), Error> {
        let result = self.enter().set_clipboard_text(text);
        // 前の内容を格納したのがこのウィンドウだと、処理中にメッセージが届く。
        self.enter();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 終端の前までを返す() {
        assert_eq!(until_terminator(b"a\0b\0\0\0c\0"), b"a\0b\0");
        assert_eq!(until_terminator(b"\0\0a\0"), b"");
        // 2文字にまたがる連続した0は、終端ではない(U+0061、U+4E00)。
        assert_eq!(until_terminator(b"a\0\0\x4e\0\0"), b"a\0\0\x4e");
    }

    #[test]
    fn 終端がなければ全体を返す() {
        assert_eq!(until_terminator(b"a\0b\0"), b"a\0b\0");
        assert_eq!(until_terminator(b"a\0b"), b"a\0");
        assert_eq!(until_terminator(b""), b"");
    }
}
