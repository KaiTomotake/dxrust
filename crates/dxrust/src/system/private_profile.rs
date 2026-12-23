//! iniファイルの読み込み。

use std::path::Path;

use dxrust_core::{CharCodeFormat, PrivateProfile};

use crate::{Error, OsError, SystemError};

/// iniファイルを開きます。`GetPrivateProfileStringDx`と`GetPrivateProfileIntDx`に当たります。
///
/// 値は、返された[`PrivateProfile`]から取得します。UTF-8かUTF-16のBOMがあれば、`format`より優先します。
/// UTF-32のBOMは、`format`に同じ形式を指定したときだけ認識します。
///
/// # Errors
///
/// - ファイルを読めないときは[`Error::System`]。
/// - 文字コードとして読めない部分があるときは[`Error::Core`]。
///
/// ```no_run
/// use dxrust::{CharCodeFormat, open_private_profile};
///
/// let profile = open_private_profile("config.ini", CharCodeFormat::ShiftJis)?;
/// let volume = profile.int("sound", "volume").unwrap_or(80);
/// # Ok::<(), dxrust::Error>(())
/// ```
pub fn open_private_profile(
    path: impl AsRef<Path>,
    format: CharCodeFormat,
) -> Result<PrivateProfile, Error> {
    let bytes = std::fs::read(path)
        .map_err(|error| SystemError::from(OsError::from_io("iniファイルの読み込み", &error)))?;
    Ok(PrivateProfile::from_bytes(&bytes, format)?)
}
