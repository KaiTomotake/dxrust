//! iniファイルの読み込み。

use std::path::Path;

use dxrust_core::{CharCodeFormat, PrivateProfile};

use crate::{Dx, Error};

/// iniファイルの関数です。
impl Dx {
    /// iniファイルを開きます。`GetPrivateProfileStringDx`と`GetPrivateProfileIntDx`に当たります。
    ///
    /// 値は、返された[`PrivateProfile`]から取得します。UTF-8かUTF-16のBOMがあれば、`format`より優先します。
    /// UTF-32のBOMは、`format`に同じ形式を指定したときだけ認識します。
    ///
    /// # Errors
    ///
    /// - ファイルを開けないときは[`FileError::Open`](crate::FileError::Open)。
    /// - 大きさを調べられないとき、メモリを確保できないとき、読み込みに失敗したときは
    ///   [`FileError::Io`](crate::FileError::Io)。
    /// - 文字コードとして読めない部分があるときは
    ///   [`CharCodeError::InvalidSequence`](crate::CharCodeError::InvalidSequence)。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::CharCodeFormat;
    ///
    /// let profile = dx.open_private_profile("config.ini", CharCodeFormat::ShiftJis)?;
    /// let volume = profile.int("sound", "volume").unwrap_or(80);
    /// # Ok(())
    /// # }
    /// ```
    pub fn open_private_profile(
        &self,
        path: impl AsRef<Path>,
        format: CharCodeFormat,
    ) -> Result<PrivateProfile, Error> {
        let bytes = self.file_read_fully_load(path)?;
        Ok(PrivateProfile::from_bytes(&bytes, format)?)
    }
}
