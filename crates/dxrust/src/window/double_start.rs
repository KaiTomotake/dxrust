//! 二重起動の検出。

use std::{ffi::OsString, os::windows::ffi::OsStringExt as _};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND},
        System::Threading::{
            GetCurrentProcess,
            GetCurrentProcessId,
            OpenProcess,
            PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
        UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId},
    },
    core::{PCWSTR, PWSTR},
};

use super::{WindowConfig, wide};
use crate::{DxBuilder, Error, OsError, WindowError, error::OsResultExt as _};

/// Windowsのパスの最大の長さ。終端を含む、UTF-16の要素数。
const MAX_PATH_LENGTH: usize = 32768;

/// ほかのプロセス。破棄するとハンドルを閉じる。
struct Process(HANDLE);

impl Process {
    fn open(id: u32) -> Result<Self, OsError> {
        // SAFETY: 番号を渡すだけである。得たハンドルは`Drop`で閉じる。
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) }
            .os("OpenProcess")
            .map(Self)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: 所有しているハンドルを、1回だけ閉じる。
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// プロセスの実行ファイルのパスを返す。
fn executable_path(process: HANDLE) -> Result<OsString, OsError> {
    let mut path = vec![0; MAX_PATH_LENGTH];
    let mut length = path.len() as u32;
    // SAFETY: `path`は、`length`個の要素を書き込める。
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut length,
        )
    }
    .os("QueryFullProcessImageNameW")?;
    Ok(OsString::from_wide(&path[..length as usize]))
}

/// `hwnd`が、このアプリと同じ実行ファイルのウィンドウか。
fn is_same_app(hwnd: HWND, path: &OsString) -> bool {
    let mut id = 0;
    // SAFETY: `id`は書き込み可能で、無効なハンドルでは失敗するだけである。
    if unsafe { GetWindowThreadProcessId(hwnd, Some(&mut id)) } == 0 {
        return false;
    }
    // SAFETY: 番号を得るだけで、前提条件はない。
    if id == unsafe { GetCurrentProcessId() } {
        return true;
    }
    // 調べる間に終了したプロセスなどは、起動しているものに数えない。
    Process::open(id)
        .and_then(|process| executable_path(process.0))
        .is_ok_and(|other| other.eq_ignore_ascii_case(path))
}

/// 同じ実行ファイルが作った、`class_name`という名前のクラスのウィンドウがあるか。
fn is_started(class_name: &[u16]) -> Result<bool, WindowError> {
    // SAFETY: 疑似ハンドルを得るだけで、閉じる必要はない。
    let path = executable_path(unsafe { GetCurrentProcess() })?;
    let mut found = None;
    loop {
        // SAFETY: `class_name`は終端付きで、呼び出しの間有効である。
        // 前に見つけたウィンドウが破棄されていれば、失敗するだけである。
        let next =
            unsafe { FindWindowExW(None, found, PCWSTR(class_name.as_ptr()), PCWSTR::null()) };
        match next {
            Ok(hwnd) if is_same_app(hwnd, &path) => return Ok(true),
            Ok(hwnd) => found = Some(hwnd),
            // 見つからないときも`Err`になる。
            Err(_) => return Ok(false),
        }
    }
}

impl WindowConfig {
    /// 二重起動を許さない設定で、すでに起動していれば`Error`にする。
    pub(crate) fn check_double_start(&self) -> Result<(), Error> {
        if self.not_win || self.double_start_valid || !self.is_double_start()? {
            return Ok(());
        }
        Err(WindowError::DoubleStart.into())
    }

    fn is_double_start(&self) -> Result<bool, Error> {
        Ok(is_started(&wide("class_name", &self.class_name)?)?)
    }
}

/// 二重起動の設定です。
impl DxBuilder {
    /// 同じアプリを、同時に2つ以上起動できるようにするかを設定します。`SetDoubleStartValidFlag`に当たります。
    ///
    /// 既定値は`false`で、すでに起動しているときは、[`DxBuilder::init`]が[`WindowError::DoubleStart`]を返します。
    /// 起動しているかは、[`DxBuilder::check_double_start`]と同じ方法で調べます。ウィンドウを使わない設定では調べません。
    #[doc(alias = "SetDoubleStartValidFlag")]
    pub fn double_start_valid_flag(mut self, valid: bool) -> Self {
        self.window.double_start_valid = valid;
        self
    }

    /// 同じアプリがすでに起動しているかを返します。`CheckDoubleStart`に当たります。
    ///
    /// 同じ実行ファイルが作った、[`DxBuilder::main_window_class_name`]で設定したクラス名のウィンドウがあれば`true`です。
    /// ほぼ同時に起動したときは、互いに検出できないことがあります。
    ///
    /// ```no_run
    /// # fn main() -> Result<(), dxrust::Error> {
    /// let builder = dxrust::Dx::builder().window_mode(true);
    /// if builder.check_double_start()? {
    ///     println!("すでに起動しています");
    ///     return Ok(());
    /// }
    /// let dx = builder.init()?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - クラス名がヌル文字を含むときは[`Error::Core`]。
    /// - 自分の実行ファイルのパスを取得できないときは[`Error::Window`]。
    #[doc(alias = "CheckDoubleStart")]
    pub fn check_double_start(&self) -> Result<bool, Error> {
        self.window.is_double_start()
    }
}
