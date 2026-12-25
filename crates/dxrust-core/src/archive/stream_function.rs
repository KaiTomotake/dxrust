use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fmt,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use super::{
    ArchiveError,
    container::{Archive, Image, read_range},
    key::KeyString,
};
use crate::{
    CharCodeFormat,
    Error,
    FileError,
    FindIterator,
    Stream,
    StreamFunction,
    convert_full_path,
    file::Worker,
};

/// 同じ名前のDXアーカイブとフォルダーがあるときに、優先するものです。DxLibの`SetDXArchivePriority`の引数に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DxArchivePriority {
    /// DXアーカイブを先に調べます。
    #[default]
    Archive,
    /// フォルダーを先に調べます。
    Folder,
}

#[derive(Clone)]
struct Settings {
    priority: DxArchivePriority,
    extension: String,
    key_string: KeyString,
}

/// 開いたことのある書庫の一覧。
#[derive(Default)]
struct Archives {
    /// 書庫のパスを`cache_key`で変換した値から引く。
    opened: HashMap<OsString, Cached>,
    /// 書庫を置き換えるたびに増える値。探している間に置き換わったことを検出する。
    generation: u64,
}

/// 開いたことのある書庫。
struct Cached {
    archive: Arc<Archive>,
    /// パスをたどって見つけたか。上のフォルダーに見立てる書庫がないことを確かめてある。
    is_resolved: bool,
}

/// DXアーカイブを、同じ名前のフォルダーに見立ててファイルを読む[`StreamFunction`]です。
///
/// `data.dxa`があるとき、`data/a.png`は、その書庫の中の`a.png`を開きます。
/// 書庫と、書庫にないファイルは、`base`で読みます。
pub struct ArchiveStreamFunction {
    base: Arc<dyn StreamFunction>,
    settings: Mutex<Settings>,
    /// 設定を写したものと共有する。
    archives: Arc<Mutex<Archives>>,
}

/// 書庫として調べるファイル。
struct Candidate {
    path: PathBuf,
    /// 書庫の最上位からのパス。
    inner: PathBuf,
}

/// パスに対応する書庫を探した結果。
#[derive(Default)]
struct Resolved {
    /// 見つけた書庫と、その最上位からのパス。
    found: Option<(Arc<Archive>, PathBuf)>,
    /// 書庫かもしれないファイルを開けなかった原因。
    failure: Option<io::Error>,
}

impl ArchiveStreamFunction {
    /// 書庫にないファイルと、書庫自体を`base`で読むものを作ります。
    pub fn new(base: Arc<dyn StreamFunction>) -> Self {
        Self {
            base,
            settings: Mutex::new(Settings {
                priority: DxArchivePriority::default(),
                extension: "dxa".to_owned(),
                key_string: KeyString::default(),
            }),
            archives: Arc::default(),
        }
    }

    /// 今の設定を写したものを作ります。後で元の設定を変えても、写しには影響しません。
    ///
    /// 開いた書庫は、元のものと共有します。
    pub fn copy_settings(&self) -> Self {
        Self {
            base: Arc::clone(&self.base),
            settings: Mutex::new(lock(&self.settings).clone()),
            archives: Arc::clone(&self.archives),
        }
    }

    /// 書庫とフォルダーのどちらを優先するかを設定します。
    pub fn set_priority(&self, priority: DxArchivePriority) {
        lock(&self.settings).priority = priority;
    }

    /// 書庫の拡張子を設定します。`None`で`dxa`に戻します。
    ///
    /// # Errors
    ///
    /// 空の文字列、`.`で始まる文字列、ファイル名に使えない文字を含む文字列には[`Error::InvalidArgument`]を返します。
    pub fn set_extension(&self, extension: Option<&str>) -> Result<(), Error> {
        let extension = extension.unwrap_or("dxa");
        let is_invalid = |c: char| c.is_ascii_control() || r#"\/:*?"<>|"#.contains(c);
        if extension.is_empty() || extension.starts_with('.') || extension.contains(is_invalid) {
            return Err(Error::invalid_argument(
                "extension",
                "`.`を付けずに、ファイル名に使える文字で指定してください",
            ));
        }
        extension.clone_into(&mut lock(&self.settings).extension);
        Ok(())
    }

    /// これから開く書庫の鍵文字列を設定します。`None`で、鍵文字列を指定せずに作った書庫の鍵に戻します。
    ///
    /// Shift_JISに変換した先頭の63バイトを使います。
    ///
    /// # Errors
    ///
    /// Shift_JISで表せない文字か、ヌル文字があるときは[`Error::InvalidArgument`]を返します。
    pub fn set_key_string(&self, key_string: Option<&str>) -> Result<(), Error> {
        let key_string = match key_string {
            Some(text) => match CharCodeFormat::ShiftJis.encode(text) {
                Ok(bytes) if !bytes.contains(&0) => KeyString::new(bytes),
                // 変換のエラーは鍵の一部の文字を含むため、渡さない。
                _ => {
                    return Err(Error::invalid_argument(
                        "key_string",
                        "ヌル文字と、Shift_JISで表せない文字は使えません",
                    ));
                }
            },
            None => KeyString::default(),
        };
        lock(&self.settings).key_string = key_string;
        Ok(())
    }

    /// 書庫の全体をメモリに読み込みます。すでにメモリにあれば、何もしません。
    ///
    /// # Errors
    ///
    /// - 書庫を読めないときは[`FileError::Open`]。
    /// - 書庫の内容が正しくないときは[`Error::Archive`]。
    /// - `path`をフルパスに変換できないときは[`Error::InvalidArgument`]か[`FileError::Io`]。
    pub fn pre_load(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        self.pre_load_full_path(&self.full_path(path.as_ref())?, &self.key_string())
    }

    /// 書庫の全体を、別のスレッドでメモリに読み込みます。
    ///
    /// 鍵文字列は、この関数を呼んだときのものを使います。
    /// 読み込みの失敗は[`DxArchivePreLoadTask::wait`]が返します。
    ///
    /// # Errors
    ///
    /// - `path`をフルパスに変換できないときは[`Error::InvalidArgument`]か[`FileError::Io`]。
    /// - スレッドを作れないときは[`FileError::Io`]。
    pub fn pre_load_async(
        self: &Arc<Self>,
        path: impl AsRef<Path>,
    ) -> Result<DxArchivePreLoadTask, Error> {
        let path = self.full_path(path.as_ref())?;
        let key_string = self.key_string();
        let this = Arc::clone(self);
        let worker = Worker::spawn("dxrust-archive-pre-load", move || {
            this.pre_load_full_path(&path, &key_string)
        })?;
        Ok(DxArchivePreLoadTask { worker })
    }

    fn pre_load_full_path(&self, path: &Path, key_string: &KeyString) -> Result<(), Error> {
        let key = cache_key(path);
        let is_loaded = lock(&self.archives)
            .opened
            .get(&key)
            .is_some_and(|cached| cached.archive.is_in_memory());
        if is_loaded {
            return Ok(());
        }
        let load = || {
            let mut stream = self.base.open(path)?;
            let size = stream.seek(io::SeekFrom::End(0))?;
            let image = read_range(&mut stream, 0, size)?;
            Archive::open_memory(Image::new(image), key_string)
        };
        let archive = load().map_err(|error| archive_error(path, error))?;
        let archives = lock(&self.archives);
        // 読んでいる間にメモリの書庫が登録されていれば、そちらを使う。
        let is_loaded = archives
            .opened
            .get(&key)
            .is_some_and(|cached| cached.archive.is_in_memory());
        if !is_loaded {
            Self::replace(archives, key, archive);
        }
        Ok(())
    }

    /// メモリにある書庫を、`emulate_path`にあるものとして扱います。同じパスの書庫は置き換えます。
    ///
    /// # Errors
    ///
    /// - 書庫の内容が正しくないときは[`Error::Archive`]。
    /// - `emulate_path`をフルパスに変換できないときは[`Error::InvalidArgument`]か[`FileError::Io`]。
    pub fn set_mem_image(
        &self,
        image: impl AsRef<[u8]> + Send + Sync + 'static,
        emulate_path: impl AsRef<Path>,
    ) -> Result<(), Error> {
        let path = self.full_path(emulate_path.as_ref())?;
        let archive = Archive::open_memory(Image::new(image), &self.key_string())
            .map_err(|error| archive_error(&path, error))?;
        Self::replace(lock(&self.archives), cache_key(&path), archive);
        Ok(())
    }

    /// 開いた書庫を手放し、あったかを返します。
    ///
    /// 書庫の中のファイルを開いている間は、それを閉じたときに解放します。
    /// [`pre_load_async`](Self::pre_load_async)で読んでいる途中の書庫は、手放した後でメモリに置かれます。
    ///
    /// # Errors
    ///
    /// `path`をフルパスに変換できないときは[`Error::InvalidArgument`]か[`FileError::Io`]を返します。
    pub fn release(&self, path: impl AsRef<Path>) -> Result<bool, Error> {
        let key = cache_key(&self.full_path(path.as_ref())?);
        let removed = lock(&self.archives).opened.remove(&key);
        Ok(removed.is_some())
    }

    /// 開いた書庫を、すべて手放します。
    pub fn release_all(&self) {
        let removed = std::mem::take(&mut lock(&self.archives).opened);
        // 利用者から受け取ったデータの`Drop`を、ロックがない状態で呼ぶ。
        drop(removed);
    }

    /// 書庫の中にファイルがあるかを返します。`target_path`は、書庫の最上位からのパスです。
    ///
    /// # Errors
    ///
    /// - 書庫を開けないときは[`FileError::Open`]。
    /// - 書庫の内容が正しくないときは[`Error::Archive`]。
    /// - `path`をフルパスに変換できないときは[`Error::InvalidArgument`]か[`FileError::Io`]。
    pub fn check_file(
        &self,
        path: impl AsRef<Path>,
        target_path: impl AsRef<Path>,
    ) -> Result<bool, Error> {
        let path = self.full_path(path.as_ref())?;
        let archive = self
            .archive(&path)
            .map_err(|error| archive_error(&path, error))?;
        Ok(archive.contains(target_path.as_ref())?)
    }

    fn full_path(&self, path: &Path) -> Result<PathBuf, Error> {
        let current_dir = if path.is_absolute() {
            PathBuf::new()
        } else {
            self.base
                .current_dir()
                .map_err(|error| FileError::io("カレントディレクトリの取得", error))?
        };
        convert_full_path(path, current_dir)
    }

    fn key_string(&self) -> KeyString {
        lock(&self.settings).key_string.clone()
    }

    /// 書庫を登録する。同じパスの書庫は置き換える。
    fn replace(mut archives: MutexGuard<'_, Archives>, key: OsString, archive: Archive) {
        // 上のフォルダーに見立てる書庫が増えたかもしれないため、調べ直す。
        archives.generation = archives.generation.wrapping_add(1);
        for cached in archives.opened.values_mut() {
            cached.is_resolved = false;
        }
        let previous = archives.opened.insert(
            key,
            Cached {
                archive: Arc::new(archive),
                is_resolved: false,
            },
        );
        // 利用者から受け取ったデータの`Drop`を、ロックがない状態で呼ぶ。
        drop(archives);
        drop(previous);
    }

    /// フルパスで指定した書庫を返す。開いていなければ、ファイルから開く。
    fn archive(&self, path: &Path) -> io::Result<Arc<Archive>> {
        let key = cache_key(path);
        if let Some(cached) = lock(&self.archives).opened.get(&key) {
            return Ok(Arc::clone(&cached.archive));
        }
        let opened =
            Archive::open_file(Arc::clone(&self.base), path.to_owned(), &self.key_string())?;
        let opened = Arc::new(opened);
        // 開いている間に別のスレッドが登録していれば、そちらを使う。
        // このとき`opened`は、ロックがない状態で破棄する。
        let archive = {
            let mut archives = lock(&self.archives);
            let cached = archives.opened.entry(key).or_insert_with(|| Cached {
                archive: Arc::clone(&opened),
                is_resolved: false,
            });
            Arc::clone(&cached.archive)
        };
        Ok(archive)
    }

    /// 最上位のフォルダーから順に、それに見立てる書庫を探す。
    fn resolve(&self, path: &Path) -> io::Result<Resolved> {
        // フルパスにできないパスは、書庫の中を指さない。
        let Ok(path) = self.full_path(path) else {
            return Ok(Resolved::default());
        };
        let candidates = candidates(&path, &lock(&self.settings).extension);

        let archives = lock(&self.archives);
        let generation = archives.generation;
        for candidate in &candidates {
            if let Some(cached) = archives.opened.get(&cache_key(&candidate.path))
                && cached.is_resolved
            {
                return Ok(Resolved {
                    found: Some((Arc::clone(&cached.archive), candidate.inner.clone())),
                    failure: None,
                });
            }
        }
        drop(archives);

        let mut failure = None;
        for candidate in candidates {
            match self.archive(&candidate.path) {
                Ok(archive) => {
                    // 上のフォルダーの書庫を開けなかったときは、次も調べ直す。
                    if failure.is_none() {
                        self.set_resolved(&candidate.path, generation);
                    }
                    return Ok(Resolved {
                        found: Some((archive, candidate.inner)),
                        failure,
                    });
                }
                Err(error) => match error.downcast::<ArchiveError>() {
                    // 同じ拡張子の、別の種類のファイル。
                    Ok(ArchiveError::InvalidSignature) => {}
                    Ok(error) => return Err(error.into()),
                    // 同じ名前のフォルダーは、開くとアクセスの拒否になる。
                    Err(error) if is_missing_or_dir(&error) => {}
                    Err(error) => failure = failure.or(Some(error)),
                },
            }
        }
        Ok(Resolved {
            found: None,
            failure,
        })
    }

    /// `generation`のときに探して見つけた書庫に、印を付ける。
    fn set_resolved(&self, path: &Path, generation: u64) {
        let mut archives = lock(&self.archives);
        if archives.generation == generation
            && let Some(cached) = archives.opened.get_mut(&cache_key(path))
        {
            cached.is_resolved = true;
        }
    }

    /// 優先する順に、書庫とフォルダーから探す。
    fn search<T>(
        &self,
        path: &Path,
        in_folder: impl Fn() -> io::Result<T>,
        in_archive: impl Fn(&Arc<Archive>, &Path) -> io::Result<Option<T>>,
    ) -> io::Result<T> {
        let priority = lock(&self.settings).priority;
        let folder_error = match priority {
            DxArchivePriority::Archive => None,
            DxArchivePriority::Folder => match in_folder() {
                Err(error) if is_missing_or_dir(&error) => Some(error),
                result => return result,
            },
        };
        let Resolved { found, failure } = self.resolve(path)?;
        if let Some((archive, inner)) = found
            && let Some(value) = in_archive(&archive, &inner)?
        {
            return Ok(value);
        }
        let error = match folder_error {
            Some(error) => error,
            None => match in_folder() {
                Err(error) => error,
                result => return result,
            },
        };
        // 書庫を開けなかったことが、ファイルが見つからない原因かもしれない。
        Err(match failure {
            Some(failure) if is_missing(&error) => failure,
            _ => error,
        })
    }
}

impl StreamFunction for ArchiveStreamFunction {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        self.search(
            path,
            || self.base.open(path),
            |archive, inner| archive.open(inner),
        )
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        self.base.current_dir()
    }

    fn find(&self, pattern: &Path) -> io::Result<FindIterator> {
        self.search(
            pattern,
            || self.base.find(pattern),
            |archive, inner| Ok(archive.find(inner)?.map(|files| Box::new(files) as _)),
        )
    }
}

/// [`ArchiveStreamFunction::pre_load_async`]で始めた、別のスレッドで進む読み込みです。
///
/// 終わるまでは、書庫の中のファイルを、書庫のファイルから直接読みます。
/// 破棄すると、読み込みが終わるのを待ちます。このとき、エラーは失われます。
#[must_use = "`wait`を呼ぶまで、読み込みの失敗が分かりません"]
pub struct DxArchivePreLoadTask {
    worker: Worker<Result<(), Error>>,
}

impl DxArchivePreLoadTask {
    /// 読み込みが終わったかを返します。DxLibの`DXArchiveCheckIdle`に当たります。
    ///
    /// 失敗して終わった場合も`true`です。
    pub fn idle_chk(&self) -> bool {
        self.worker.is_finished()
    }

    /// 読み込みが終わるのを待ちます。
    ///
    /// # Errors
    ///
    /// - 書庫を読めないときは[`FileError::Open`]。
    /// - 書庫の内容が正しくないときは[`Error::Archive`]。
    /// - 読み込みの処理がpanicしたときは[`FileError::Panicked`]。
    pub fn wait(self) -> Result<(), Error> {
        self.worker.join()?
    }
}

impl fmt::Debug for DxArchivePreLoadTask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DxArchivePreLoadTask")
            .field("idle", &self.idle_chk())
            .finish_non_exhaustive()
    }
}

/// `path`の各フォルダーに見立てる書庫を、上のフォルダーから順に返す。
fn candidates(path: &Path, extension: &str) -> Vec<Candidate> {
    let mut candidates: Vec<_> = path
        .ancestors()
        .skip(1)
        .filter(|folder| folder.file_name().is_some())
        .filter_map(|folder| {
            let mut archive = folder.as_os_str().to_owned();
            archive.push(".");
            archive.push(extension);
            Some(Candidate {
                path: archive.into(),
                inner: path.strip_prefix(folder).ok()?.to_owned(),
            })
        })
        .collect();
    candidates.reverse();
    candidates
}

/// 同じファイルを指すパスを、同じ値にする。Windowsでは英字の大文字と小文字を区別しない。
fn cache_key(path: &Path) -> OsString {
    let path: &OsStr = path.as_os_str();
    if cfg!(windows) {
        path.to_ascii_uppercase()
    } else {
        path.to_owned()
    }
}

fn is_missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// ファイルがないか、ファイルではなくフォルダーである可能性があるかを返す。
fn is_missing_or_dir(error: &io::Error) -> bool {
    is_missing(error) || error.kind() == io::ErrorKind::PermissionDenied
}

/// 書庫を開くときのエラーを、書庫の内容の誤りと、ファイルを読めないことに分ける。
fn archive_error(path: &Path, error: io::Error) -> Error {
    match error.downcast::<ArchiveError>() {
        Ok(error) => error.into(),
        Err(error) => FileError::open(path, error).into(),
    }
}

/// ロックを持ったまま利用者のコードを呼ばないため、ほかのスレッドがpanicしても内容は正しい。
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
