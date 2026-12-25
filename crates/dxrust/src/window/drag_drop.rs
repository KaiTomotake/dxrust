//! ウィンドウへのファイルのドラッグ&ドロップ。

use std::{
    collections::VecDeque,
    ffi::OsString,
    os::windows::ffi::OsStringExt as _,
    path::PathBuf,
};

use windows::Win32::{
    Foundation::LRESULT,
    UI::{
        Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP},
        WindowsAndMessaging::WM_DROPFILES,
    },
};

use super::message::Message;
use crate::{Dx, DxBuilder, Error, WindowError, app::Inner};

/// `DragQueryFileW`で、ファイルの数を調べるときの番号。
const FILE_NUM: u32 = u32::MAX;

/// ドロップされて、まだ取り出していないファイル。
pub(super) type DragFiles = VecDeque<PathBuf>;

impl Inner {
    pub(super) fn set_drag_file_valid(&self, valid: bool) -> Result<(), WindowError> {
        let hwnd = self.window.hwnd()?;
        // SAFETY: このスレッドのウィンドウである。
        unsafe { DragAcceptFiles(hwnd, valid) };
        self.window.drag_valid.set(valid);
        Ok(())
    }
}

/// ドロップされたファイルのパスを保管する。
pub(super) fn handle_drop(inner: &Inner, message: &Message) -> Option<LRESULT> {
    if message.id != WM_DROPFILES || !inner.window.drag_valid.get() {
        return None;
    }
    let drop = HDROP(message.wparam.0 as *mut _);
    // SAFETY: `WM_DROPFILES`の`wparam`は、`DragFinish`を呼ぶまで有効なハンドルである。
    let count = unsafe { DragQueryFileW(drop, FILE_NUM, None) };
    let mut files = Vec::new();
    for index in 0..count {
        // SAFETY: 同上。番号はファイルの数より小さい。
        let length = unsafe { DragQueryFileW(drop, index, None) };
        // 終端を含める。
        let mut path = vec![0; length as usize + 1];
        // SAFETY: 同上。`path`は書き込み可能である。
        let length = unsafe { DragQueryFileW(drop, index, Some(&mut path)) };
        path.truncate(length as usize);
        if !path.is_empty() {
            files.push(PathBuf::from(OsString::from_wide(&path)));
        }
    }
    // SAFETY: 同上。ここで1回だけ解放し、以後は使わない。
    unsafe { DragFinish(drop) };
    inner.window.drag_files.borrow_mut().extend(files);
    Some(LRESULT(0))
}

impl DxBuilder {
    /// ファイルのドラッグ&ドロップを受け付けるかを設定します。[`Dx::set_drag_file_valid_flag`]を参照してください。
    pub fn drag_file_valid_flag(mut self, valid: bool) -> Self {
        self.window.drag_file_valid = valid;
        self
    }
}

/// ドラッグ&ドロップの関数です。
///
/// ```no_run
/// # fn main() -> Result<(), dxrust::Error> {
/// use dxrust::Dx;
///
/// let dx = Dx::builder().window_mode(true).drag_file_valid_flag(true).init()?;
/// while dx.process_message()? {
///     while let Some(path) = dx.drag_file_path() {
///         println!("{}", path.display());
///     }
/// }
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// メインウィンドウへのファイルのドラッグ&ドロップを受け付けるかを設定します。`SetDragFileValidFlag`に当たります。
    ///
    /// 既定値は`false`です。`false`にしても、保管しているファイルは残ります。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときは[`Error::Window`]を返します。
    #[doc(alias = "SetDragFileValidFlag")]
    pub fn set_drag_file_valid_flag(&self, valid: bool) -> Result<(), Error> {
        Ok(self.enter().set_drag_file_valid(valid)?)
    }

    /// ドロップされたファイルやフォルダーのうち、最も古いもののフルパスを取り出します。`GetDragFilePath`に当たります。
    ///
    /// 取り出したものは、保管から除きます。なければ`None`を返します。
    #[doc(alias = "GetDragFilePath")]
    pub fn drag_file_path(&self) -> Option<PathBuf> {
        self.enter().window.drag_files.borrow_mut().pop_front()
    }

    /// 保管している、ドロップされたファイルとフォルダーの数を返します。`GetDragFileNum`に当たります。
    #[doc(alias = "GetDragFileNum")]
    pub fn drag_file_num(&self) -> usize {
        self.enter().window.drag_files.borrow().len()
    }

    /// 保管している、ドロップされたファイルをすべて捨てます。`DragFileInfoClear`に当たります。
    #[doc(alias = "DragFileInfoClear")]
    pub fn drag_file_info_clear(&self) {
        self.enter().window.drag_files.borrow_mut().clear();
    }
}
