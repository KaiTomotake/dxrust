//! DXアーカイブの設定と、書庫の操作。

use std::{cell::Cell, path::Path, sync::Arc};

use dxrust_core::{ArchiveStreamFunction, DxArchivePreLoadTask, DxArchivePriority, StreamFunction};

use crate::{Dx, DxBuilder, Error};

/// 初期化前の設定。
#[derive(Debug, Clone)]
pub(crate) struct ArchiveConfig {
    use_flag: bool,
    priority: DxArchivePriority,
    extension: Option<String>,
    key_string: Option<KeyString>,
}

impl Default for ArchiveConfig {
    fn default() -> Self {
        Self {
            use_flag: true,
            priority: DxArchivePriority::default(),
            extension: None,
            key_string: None,
        }
    }
}

/// ログなどに出さないように、`Debug`で内容を隠す鍵文字列。
#[derive(Clone)]
struct KeyString(String);

impl std::fmt::Debug for KeyString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("(非公開)")
    }
}

pub(crate) struct ArchiveState {
    use_flag: Cell<bool>,
    /// OSのファイルだけを読む方法。
    file_access: Arc<dyn StreamFunction>,
    archive: Arc<ArchiveStreamFunction>,
}

impl ArchiveState {
    pub(crate) fn new(
        config: &ArchiveConfig,
        file_access: Arc<dyn StreamFunction>,
    ) -> Result<Self, Error> {
        let archive = ArchiveStreamFunction::new(Arc::clone(&file_access));
        archive.set_priority(config.priority);
        archive.set_extension(config.extension.as_deref())?;
        archive.set_key_string(config.key_string.as_ref().map(|key| key.0.as_str()))?;
        Ok(Self {
            use_flag: Cell::new(config.use_flag),
            file_access,
            archive: Arc::new(archive),
        })
    }

    /// 既定の読み込み方法。
    pub(crate) fn stream_function(&self) -> Arc<dyn StreamFunction> {
        if self.use_flag.get() {
            self.archive.clone()
        } else {
            Arc::clone(&self.file_access)
        }
    }

    /// 今の設定を写した、既定の読み込み方法。
    pub(crate) fn stream_function_copy(&self) -> Arc<dyn StreamFunction> {
        if self.use_flag.get() {
            Arc::new(self.archive.copy_settings())
        } else {
            Arc::clone(&self.file_access)
        }
    }

    pub(crate) fn release_all(&self) {
        self.archive.release_all();
    }
}

/// DXアーカイブの設定です。初期化した後は、[`Dx`]の`set_…`で変えられます。
impl DxBuilder {
    /// DXアーカイブを使うかを設定します。[`Dx::set_use_dx_archive_flag`]を参照してください。
    pub fn use_dx_archive_flag(mut self, flag: bool) -> Self {
        self.file.archive.use_flag = flag;
        self
    }

    /// 同じ名前のDXアーカイブとフォルダーのどちらを優先するかを設定します。
    /// [`Dx::set_dx_archive_priority`]を参照してください。
    pub fn dx_archive_priority(mut self, priority: DxArchivePriority) -> Self {
        self.file.archive.priority = priority;
        self
    }

    /// DXアーカイブの拡張子を設定します。不正な値は、初期化のときに`Error`になります。
    /// [`Dx::set_dx_archive_extension`]を参照してください。
    pub fn dx_archive_extension(mut self, extension: &str) -> Self {
        self.file.archive.extension = Some(extension.to_owned());
        self
    }

    /// DXアーカイブの鍵文字列を設定します。不正な値は、初期化のときに`Error`になります。
    /// [`Dx::set_dx_archive_key_string`]を参照してください。
    pub fn dx_archive_key_string(mut self, key_string: &str) -> Self {
        self.file.archive.key_string = Some(KeyString(key_string.to_owned()));
        self
    }
}

/// DXアーカイブの設定と操作です。
///
/// ファイルを読むすべての機能は、`data.dxa`があれば、`data/a.png`をその中の`a.png`として読みます。
/// 書庫の中では、英字の大文字と小文字を区別しません。
/// 書庫は、最初に使うときに開き、[`Dx::dx_archive_release`]を呼ぶか終了するまで開いたままにします。
impl Dx {
    /// DXアーカイブを使うかを設定します。`SetUseDXArchiveFlag`に当たります。初期値は`true`です。
    ///
    /// [`Dx::change_stream_function`]で読み込み方法を変えている間は、効果がありません。
    pub fn set_use_dx_archive_flag(&self, flag: bool) {
        self.enter().file.archive.use_flag.set(flag);
    }

    /// 同じ名前のDXアーカイブとフォルダーのどちらを優先するかを設定します。`SetDXArchivePriority`に当たります。
    ///
    /// 優先したほうにファイルがなければ、もう一方から探します。
    /// ファイルがあっても開けないときは、もう一方から探さずに`Error`を返します。
    /// ただし、アクセスを拒否されたときは、同じ名前のフォルダーと区別できないため、もう一方からも探します。
    ///
    /// 書庫自体を、ほかのプログラムが使っているなどの理由で開けないときは、フォルダーから探します。
    /// フォルダーにもなければ、書庫を開けなかった原因を返します。
    pub fn set_dx_archive_priority(&self, priority: DxArchivePriority) {
        self.archive().set_priority(priority);
    }

    /// DXアーカイブの拡張子を設定します。`SetDXArchiveExtension`に当たります。`None`で`dxa`に戻します。
    ///
    /// 同じ拡張子の、DXアーカイブではないファイルは無視します。
    ///
    /// # Errors
    ///
    /// 空の文字列、`.`で始まる文字列、ファイル名に使えない文字を含む文字列には[`Error::Core`]を返します。
    pub fn set_dx_archive_extension(&self, extension: Option<&str>) -> Result<(), Error> {
        Ok(self.archive().set_extension(extension)?)
    }

    /// DXアーカイブの鍵文字列を設定します。`SetDXArchiveKeyString`に当たります。
    ///
    /// `None`で、鍵文字列を指定せずに作った書庫の鍵に戻します。すでに開いた書庫には影響しません。
    /// Shift_JISに変換した先頭の63バイトを使います。
    ///
    /// # Errors
    ///
    /// Shift_JISで表せない文字か、ヌル文字があるときは[`Error::Core`]を返します。
    pub fn set_dx_archive_key_string(&self, key_string: Option<&str>) -> Result<(), Error> {
        Ok(self.archive().set_key_string(key_string)?)
    }

    /// DXアーカイブの全体をメモリに読み込みます。`DXArchivePreLoad`に当たります。
    ///
    /// すでにメモリにあれば、何もしません。別のスレッドで読むときは[`Dx::dx_archive_pre_load_async`]を使います。
    ///
    /// # Errors
    ///
    /// - 書庫を読めないときは[`FileError::Open`](crate::FileError::Open)。
    /// - 鍵文字列が違うときや、内容が正しくないときは[`CoreError::Archive`](crate::CoreError::Archive)。
    /// - `file_path`をフルパスに変換できないときは[`Error::Core`]。
    pub fn dx_archive_pre_load(&self, file_path: impl AsRef<Path>) -> Result<(), Error> {
        Ok(self.archive().pre_load(file_path)?)
    }

    /// DXアーカイブの全体を、別のスレッドでメモリに読み込みます。
    ///
    /// `ASync`を`TRUE`にした`DXArchivePreLoad`に当たります。鍵文字列は、この関数を呼んだときのものを使います。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let task = dx.dx_archive_pre_load_async("data.dxa")?;
    /// while !task.idle_chk() && dx.process_message()? {
    ///     dx.screen_flip()?;
    /// }
    /// task.wait()?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// `file_path`をフルパスに変換できないときと、スレッドを作れないときは[`Error::Core`]を返します。
    /// 読み込みの失敗は[`DxArchivePreLoadTask::wait`]が返します。
    pub fn dx_archive_pre_load_async(
        &self,
        file_path: impl AsRef<Path>,
    ) -> Result<DxArchivePreLoadTask, Error> {
        Ok(self.archive().pre_load_async(file_path)?)
    }

    /// 開いたDXアーカイブを手放し、開いていたかを返します。
    ///
    /// `DXArchiveRelease`と`DXArchiveReleaseMemImage`に当たります。
    /// 書庫の中のファイルを開いている間は、それを閉じたときに解放します。次に使うときは、開き直します。
    /// [`Dx::dx_archive_pre_load_async`]で読んでいる途中の書庫は、手放した後でメモリに置かれます。
    ///
    /// # Errors
    ///
    /// `file_path`をフルパスに変換できないときは[`Error::Core`]を返します。
    pub fn dx_archive_release(&self, file_path: impl AsRef<Path>) -> Result<bool, Error> {
        Ok(self.archive().release(file_path)?)
    }

    /// DXアーカイブの中にファイルがあるかを返します。`DXArchiveCheckFile`に当たります。
    ///
    /// `target_file_path`は、書庫の最上位からのパスです。フォルダーを指定すると`false`を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::dx_archive_pre_load`]と同じです。
    pub fn dx_archive_check_file(
        &self,
        file_path: impl AsRef<Path>,
        target_file_path: impl AsRef<Path>,
    ) -> Result<bool, Error> {
        Ok(self.archive().check_file(file_path, target_file_path)?)
    }

    /// メモリにあるDXアーカイブを、`emulate_file_path`にあるものとして扱います。`DXArchiveSetMemImage`に当たります。
    ///
    /// `Vec<u8>`、`&'static [u8]`、`Arc<[u8]>`などを、複製せずに使います。内容は書き換えません。
    /// 同じパスの書庫をすでに開いていれば、置き換えます。[`Dx::dx_archive_release`]で手放します。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, image: Vec<u8>) -> Result<(), dxrust::Error> {
    /// dx.dx_archive_set_mem_image(image, "data.dxa")?;
    /// let text = dx.file_read_fully_load("data/scenario.txt")?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 鍵文字列が違うときや、内容が正しくないときは[`CoreError::Archive`](crate::CoreError::Archive)。
    /// - `emulate_file_path`をフルパスに変換できないときは[`Error::Core`]。
    pub fn dx_archive_set_mem_image(
        &self,
        archive_image: impl AsRef<[u8]> + Send + Sync + 'static,
        emulate_file_path: impl AsRef<Path>,
    ) -> Result<(), Error> {
        Ok(self
            .archive()
            .set_mem_image(archive_image, emulate_file_path)?)
    }

    fn archive(&self) -> &Arc<ArchiveStreamFunction> {
        &self.enter().file.archive.archive
    }
}
