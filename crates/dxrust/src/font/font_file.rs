//! インストールしていないフォントのファイルの登録。

use std::{fmt, path::Path};

use windows::Win32::{
    Foundation::HANDLE,
    Graphics::Gdi::{AddFontMemResourceEx, RemoveFontMemResourceEx},
};

use super::gdi::last_error;
use crate::{CoreError, Dx, Error, FontError};

/// 登録したフォントのファイルです。[`Dx::add_font_file`]と[`Dx::add_font_file_from_mem`]が返します。
///
/// 破棄すると、登録を解除します。`RemoveFontFile`に当たります。
/// このファイルのフォントを使う[`Font`](crate::Font)は、先に破棄してください。
/// 後に破棄しても安全ですが、まだ使っていない文字の字形が変わるか、エラーになることがあります。
#[doc(alias = "RemoveFontFile")]
#[must_use = "破棄すると、フォントの登録が解除されます"]
pub struct FontFile(HANDLE);

impl fmt::Debug for FontFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontFile").finish_non_exhaustive()
    }
}

impl Drop for FontFile {
    fn drop(&mut self) {
        // SAFETY: `AddFontMemResourceEx`が返した値を所有しており、ここで1回だけ解除する。
        let _ = unsafe { RemoveFontMemResourceEx(self.0) };
    }
}

/// インストールしていないフォントを使うための関数です。
impl Dx {
    /// フォントのファイルを登録し、インストールせずに使えるようにします。`AddFontFile`に当たります。
    ///
    /// TrueTypeやOpenTypeなど、Windowsが対応する形式のファイルを使えます。
    /// 登録したフォントは、[`FontOptions::name`](crate::FontOptions::name)に、ファイル名ではなくフォントの名前を指定して使います。
    /// 使えるのは、このプロセスの中だけです。[`enum_font_name`](crate::enum_font_name)の結果には含まれません。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::FontOptions;
    ///
    /// let font_file = dx.add_font_file("data/my_font.ttf")?;
    /// let font = dx.create_font_to_handle(&FontOptions {
    ///     name: Some("My Font".into()),
    ///     ..Default::default()
    /// })?;
    /// // 使い終わったら、フォント、ファイルの順に破棄する。
    /// drop(font);
    /// drop(font_file);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - ファイルを読めないとき: [`Dx::file_read_fully_load`]と同じエラー
    /// - ほかは、[`Dx::add_font_file_from_mem`]と同じです。
    #[doc(alias = "AddFontFileWithStrLen")]
    pub fn add_font_file(&self, path: impl AsRef<Path>) -> Result<FontFile, Error> {
        self.add_font_file_from_mem(&self.file_read_fully_load(path)?)
    }

    /// メモリにあるフォントのファイルの内容を登録します。`AddFontFileFromMem`に当たります。
    ///
    /// 内容はWindowsが複製するため、登録した後で`data`を破棄できます。
    ///
    /// # Errors
    ///
    /// - `data`が空か、4ギガバイト以上のとき: [`CoreError::InvalidArgument`]
    /// - Windowsが対応するフォントではないとき: [`FontError::Os`]
    pub fn add_font_file_from_mem(&self, data: &[u8]) -> Result<FontFile, Error> {
        self.enter();
        let size = match u32::try_from(data.len()) {
            Ok(size) if size > 0 => size,
            _ => {
                let reason = "1バイト以上、4ギガバイト未満にしてください";
                return Err(CoreError::invalid_argument("data", reason).into());
            }
        };
        let mut font_num = 0;
        // SAFETY: `data`は、`size`バイトの読み取れるデータである。`font_num`は書き込み可能である。
        let handle =
            unsafe { AddFontMemResourceEx(data.as_ptr().cast(), size, None, &raw mut font_num) };
        if handle.is_invalid() {
            return Err(FontError::from(last_error("AddFontMemResourceEx")).into());
        }
        Ok(FontFile(handle))
    }
}
