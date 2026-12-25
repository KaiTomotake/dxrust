//! 使うときに読み込む、OSのDLLの関数。

use windows::{
    Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    core::{PCSTR, PCWSTR},
};

use crate::error::{OsError, OsResultExt as _};

/// DLLの関数を探す。
///
/// # Safety
///
/// `F`は関数ポインターの型で、`name`の関数の引数と戻り値に合わなければならない。`name`は終端付きの文字列とする。
pub(crate) unsafe fn load<F: Copy>(library: PCWSTR, name: PCSTR) -> Result<F, OsError> {
    const { assert!(size_of::<F>() == size_of::<unsafe extern "system" fn() -> isize>()) };
    // SAFETY: OSに含まれるDLLを、システムのフォルダーだけから探す。DLLの内部のスレッドが
    // 残っていても安全なように、解放しない。
    let library = unsafe { LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .os("LoadLibraryExW")?;
    // SAFETY: `library`は読み込み済みで、`name`は終端付きの文字列である。
    let function =
        unsafe { GetProcAddress(library, name) }.ok_or_else(|| OsError::last("GetProcAddress"))?;
    // SAFETY: 呼び出し側の約束により、`F`はこの関数の型である。大きさが等しいことは、上で確かめている。
    Ok(unsafe { std::mem::transmute_copy(&function) })
}

#[cfg(test)]
mod tests {
    use windows::core::{s, w};

    use super::*;

    type Function = unsafe extern "system" fn();

    #[test]
    fn ないdllと関数をエラーにする() {
        // SAFETY: どちらも見つからないため、型は使われない。
        let library = unsafe { load::<Function>(w!("dxrust_missing.dll"), s!("MFShutdown")) };
        // HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND)
        assert_eq!(library.unwrap_err().code() as u32, 0x8007_007E);
        // SAFETY: 同上。
        let function = unsafe { load::<Function>(w!("kernel32.dll"), s!("MFShutdown")) };
        // HRESULT_FROM_WIN32(ERROR_PROC_NOT_FOUND)
        assert_eq!(function.unwrap_err().code() as u32, 0x8007_007F);
    }
}
