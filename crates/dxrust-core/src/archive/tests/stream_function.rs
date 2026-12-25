//! 書庫をフォルダーに見立てる処理の試験。ファイルは、すべてメモリに置く。

use std::{
    collections::BTreeMap,
    io::{self, Cursor, ErrorKind, Read as _},
    path::{Path, PathBuf},
    sync::{
        Arc,
        Mutex,
        OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
};

use super::{super::*, Builder, SECRET_KEY, text};
use crate::{Error, FileError, FileInfo, FileIoError, FindIterator, Stream, StreamFunction};

/// 試験で使うフルパス。Windowsではドライブ名を付ける。
fn full(path: &str) -> PathBuf {
    let root = if cfg!(windows) { "C:/" } else { "/" };
    // `convert_full_path`と同じ区切りにする。
    Path::new(root).join(path).components().collect()
}

type Content = Result<Arc<[u8]>, ErrorKind>;

/// メモリにあるファイル。
#[derive(Default)]
struct Files {
    files: Mutex<BTreeMap<PathBuf, Content>>,
    /// 開こうとしたファイル。
    opened: Mutex<Vec<PathBuf>>,
}

impl Files {
    fn write(&self, path: &str, data: impl AsRef<[u8]>) {
        let content = Ok(data.as_ref().into());
        self.files.lock().unwrap().insert(full(path), content);
    }

    fn fail(&self, path: &str, kind: ErrorKind) {
        self.files.lock().unwrap().insert(full(path), Err(kind));
    }

    fn remove(&self, path: &str) {
        let content = self.files.lock().unwrap().remove(&full(path));
        assert!(content.is_some());
    }

    /// 前に呼んだ後に開こうとしたファイル。
    fn take_opened(&self) -> Vec<PathBuf> {
        std::mem::take(&mut *self.opened.lock().unwrap())
    }
}

impl StreamFunction for Files {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        self.opened.lock().unwrap().push(path.to_owned());
        let path = crate::convert_full_path(path, self.current_dir()?)
            .map_err(|error| io::Error::new(ErrorKind::InvalidInput, error))?;
        match self.files.lock().unwrap().get(&path) {
            Some(Ok(data)) => Ok(Box::new(Cursor::new(Arc::clone(data)))),
            Some(Err(kind)) => Err((*kind).into()),
            None => Err(ErrorKind::NotFound.into()),
        }
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        Ok(full("game"))
    }

    fn find(&self, pattern: &Path) -> io::Result<FindIterator> {
        let pattern = crate::convert_full_path(pattern, self.current_dir()?).unwrap();
        let folder = pattern.parent().unwrap();
        let files = self.files.lock().unwrap();
        let mut found = files.keys().filter(|path| path.starts_with(folder));
        if found.next().is_none() {
            return Err(ErrorKind::NotFound.into());
        }
        let info = FileInfo {
            name: "from-folder".into(),
            is_dir: false,
            size: 0,
            creation_time: None,
            last_write_time: None,
        };
        Ok(Box::new([Ok(info)].into_iter()))
    }
}

fn setup() -> (Arc<Files>, Arc<ArchiveStreamFunction>) {
    let files = Arc::new(Files::default());
    let function = ArchiveStreamFunction::new(files.clone());
    (files, Arc::new(function))
}

/// `path`に`content`だけがある書庫。
fn archive(path: &'static str, content: &str) -> Vec<u8> {
    Builder::default().file(path, content).build()
}

fn read(function: &ArchiveStreamFunction, path: impl AsRef<Path>) -> Result<String, ErrorKind> {
    let mut content = String::new();
    function
        .open(path.as_ref())
        .and_then(|mut stream| stream.read_to_string(&mut content))
        .map_err(|error| error.kind())?;
    Ok(content)
}

fn text_of(content: &str) -> Result<String, ErrorKind> {
    Ok(content.to_owned())
}

fn find(function: &ArchiveStreamFunction, pattern: &str) -> Result<Vec<String>, ErrorKind> {
    function
        .find(Path::new(pattern))
        .and_then(|files| {
            files
                .map(|file| Ok(file?.name.into_string().unwrap()))
                .collect()
        })
        .map_err(|error| error.kind())
}

#[test]
fn 書庫をフォルダーに見立てて開く() {
    let (files, function) = setup();
    files.write("game/data.dxa", archive("Sub/A.txt", "archive"));
    files.write("game/plain.txt", "plain");
    for path in ["data/Sub/A.txt", "data/sub/a.TXT", "./x/../data/sub/a.txt"] {
        assert_eq!(read(&function, path), text_of("archive"), "{path}");
    }
    assert_eq!(
        read(&function, full("game/data/sub/a.txt")),
        text_of("archive")
    );
    assert_eq!(read(&function, "plain.txt"), text_of("plain"));
    assert_eq!(read(&function, "none.txt"), Err(ErrorKind::NotFound));
    assert_eq!(read(&function, "data/none.txt"), Err(ErrorKind::NotFound));
    // 書庫自体も、ファイルとして開ける。
    let mut stream = function.open(Path::new("data.dxa")).unwrap();
    let mut data = vec![];
    stream.read_to_end(&mut data).unwrap();
    assert_eq!(data, archive("Sub/A.txt", "archive"));
    assert_eq!(function.current_dir().unwrap(), full("game"));
}

#[test]
fn 途中のフォルダーも書庫に見立て上から順に探す() {
    let (files, function) = setup();
    files.write("game/a/b.dxa", archive("c.txt", "deep"));
    assert_eq!(read(&function, "a/b/c.txt"), text_of("deep"));
    files.take_opened();
    // 書庫を直接調べても、パスから見つけたことを忘れない。
    assert_eq!(function.check_file("a/b.dxa", "c.txt"), Ok(true));
    files.take_opened();
    // 一度見つけた書庫を使い、上のフォルダーを調べ直さない。読むために1回だけ開く。
    assert_eq!(read(&function, "a/b/c.txt"), text_of("deep"));
    assert_eq!(files.take_opened(), [full("game/a/b.dxa")]);

    let (files, function) = setup();
    files.write("game/a/b.dxa", archive("c.txt", "deep"));
    files.write("game/a.dxa", archive("b/c.txt", "shallow"));
    // 先に開いてあっても、上のフォルダーの書庫を優先する。
    assert_eq!(function.check_file("a/b.dxa", "c.txt"), Ok(true));
    assert_eq!(read(&function, "a/b/c.txt"), text_of("shallow"));
}

#[test]
fn 設定した順に探し見つからなければもう一方を使う() {
    let (files, function) = setup();
    let data = Builder::default()
        .file("both.txt", "archive")
        .file("archive.txt", "archive")
        .build();
    files.write("game/data.dxa", data);
    files.write("game/data/both.txt", "folder");
    files.write("game/data/folder.txt", "folder");
    for (priority, both) in [
        (DxArchivePriority::Archive, "archive"),
        (DxArchivePriority::Folder, "folder"),
        (DxArchivePriority::Archive, "archive"),
    ] {
        function.set_priority(priority);
        assert_eq!(read(&function, "data/both.txt"), text_of(both));
        assert_eq!(read(&function, "data/archive.txt"), text_of("archive"));
        assert_eq!(read(&function, "data/folder.txt"), text_of("folder"));
        assert_eq!(read(&function, "data/none.txt"), Err(ErrorKind::NotFound));
    }

    // 同じ名前のフォルダーは、Windowsでは開くとアクセスの拒否になる。
    function.set_priority(DxArchivePriority::Folder);
    for kind in [ErrorKind::PermissionDenied, ErrorKind::NotADirectory] {
        files.fail("game/data/archive.txt", kind);
        assert_eq!(read(&function, "data/archive.txt"), text_of("archive"));
    }
    // フォルダーのファイルが使用中などで開けないことを、書庫のファイルで隠さない。
    files.fail("game/data/both.txt", ErrorKind::ResourceBusy);
    function.set_priority(DxArchivePriority::Folder);
    assert_eq!(
        read(&function, "data/both.txt"),
        Err(ErrorKind::ResourceBusy)
    );
    assert_eq!(DxArchivePriority::default(), DxArchivePriority::Archive);
}

#[test]
fn 書庫でないファイルを無視する() {
    let (files, function) = setup();
    files.write("game/data.dxa", "not an archive");
    // 同じ名前のフォルダーは、Windowsでは開けない。
    files.fail("game/data/deep.dxa", ErrorKind::PermissionDenied);
    files.write("game/data/deep/a.txt", "folder");
    assert_eq!(read(&function, "data/deep/a.txt"), text_of("folder"));
    assert_eq!(read(&function, "data/deep/b.txt"), Err(ErrorKind::NotFound));
}

#[test]
fn 読めない書庫をエラーにする() {
    let (files, function) = setup();
    files.write("game/data/a.txt", "folder");
    // 内容が正しくない書庫は、フォルダーにファイルがあってもエラーにする。
    for broken in [SECRET_KEY, b"DX\x07\0"] {
        files.write("game/data.dxa", broken);
        assert_eq!(read(&function, "data/a.txt"), Err(ErrorKind::InvalidData));
    }
    function.set_priority(DxArchivePriority::Folder);
    assert_eq!(read(&function, "data/a.txt"), text_of("folder"));
    assert_eq!(read(&function, "data/b.txt"), Err(ErrorKind::InvalidData));

    // 開けない書庫は、フォルダーにもファイルがないときの原因として返す。
    files.fail("game/data.dxa", ErrorKind::ResourceBusy);
    for priority in [DxArchivePriority::Archive, DxArchivePriority::Folder] {
        function.set_priority(priority);
        assert_eq!(read(&function, "data/a.txt"), text_of("folder"));
        assert_eq!(read(&function, "data/b.txt"), Err(ErrorKind::ResourceBusy));
        assert_eq!(find(&function, "other/*"), Err(ErrorKind::NotFound));
        assert_eq!(find(&function, "data/x/*"), Err(ErrorKind::ResourceBusy));
        // フォルダーにあるファイルを開けないときは、その原因を返す。
        files.fail("game/data/c.txt", ErrorKind::PermissionDenied);
        assert_eq!(
            read(&function, "data/c.txt"),
            Err(ErrorKind::PermissionDenied)
        );
    }
}

#[test]
fn 上の書庫を開けない間は下の書庫を使い続けない() {
    let (files, function) = setup();
    files.fail("game/a.dxa", ErrorKind::ResourceBusy);
    files.write("game/a/b.dxa", archive("c.txt", "deep"));
    for _ in 0..2 {
        assert_eq!(read(&function, "a/b/c.txt"), text_of("deep"));
        assert_eq!(
            read(&function, "a/b/none.txt"),
            Err(ErrorKind::ResourceBusy)
        );
    }
    // 複数の書庫を開けなければ、上の書庫の原因を返す。
    files.fail("game/x.dxa", ErrorKind::ResourceBusy);
    files.fail("game/x/y.dxa", ErrorKind::TimedOut);
    assert_eq!(read(&function, "x/y/z"), Err(ErrorKind::ResourceBusy));
    // 開けるようになれば、上の書庫を優先する。
    files.write("game/a.dxa", archive("b/c.txt", "shallow"));
    assert_eq!(read(&function, "a/b/c.txt"), text_of("shallow"));
}

#[test]
fn 拡張子を変える() {
    let (files, function) = setup();
    files.write("game/data.dxa", archive("a.txt", "dxa"));
    files.write("game/data.bin.x", archive("a.txt", "bin.x"));
    function.set_extension(Some("bin.x")).unwrap();
    assert_eq!(read(&function, "data/a.txt"), text_of("bin.x"));
    function.set_extension(None).unwrap();
    assert_eq!(read(&function, "data/a.txt"), text_of("dxa"));
    for extension in [
        "", ".dxa", "a/b", r"a\b", "a:b", "a*", "a?", "a\0", "a\"", "a<", "a>", "a|",
    ] {
        assert!(
            matches!(
                function.set_extension(Some(extension)),
                Err(Error::InvalidArgument {
                    name: "extension",
                    ..
                })
            ),
            "{extension}"
        );
    }
    assert_eq!(read(&function, "data/a.txt"), text_of("dxa"));
}

#[test]
fn 鍵文字列はこれから開く書庫に使う() {
    let (files, function) = setup();
    files.write("game/secret.dxa", SECRET_KEY);
    files.write("game/default.dxa", super::DEFAULT_KEY);
    assert_eq!(
        function.check_file("secret.dxa", "a.txt").unwrap_err(),
        Error::Archive(ArchiveError::Corrupted {
            reason: "最上位のフォルダーの情報が不正です"
        })
    );
    function.set_key_string(Some("secret key")).unwrap();
    assert_eq!(function.check_file("secret.dxa", "a.txt"), Ok(true));
    assert!(function.check_file("default.dxa", "a.txt").is_err());
    function.set_key_string(None).unwrap();
    assert_eq!(function.check_file("default.dxa", "a.txt"), Ok(true));
    // 開いた書庫は、開いたときの鍵で読む。
    assert_eq!(read_bytes(&function, "secret/Sub/both.bin"), text(9000));

    // 鍵文字列はShift_JISに変換する。
    let key = Builder {
        key: Some(b"\x8c\xae"),
        ..Default::default()
    };
    files.write("game/sjis.dxa", key.file("a.txt", "a").build());
    function.set_key_string(Some("鍵")).unwrap();
    assert_eq!(function.check_file("sjis.dxa", "a.txt"), Ok(true));
    // 空の文字列は、指定しないときと同じ鍵になる。
    function.set_key_string(Some("")).unwrap();
    function.release_all();
    assert_eq!(function.check_file("default.dxa", "a.txt"), Ok(true));
    for key_string in ["😀", "a\0b"] {
        let error = function.set_key_string(Some(key_string)).unwrap_err();
        assert!(matches!(
            error,
            Error::InvalidArgument {
                name: "key_string",
                ..
            }
        ));
        // 鍵の一部を、エラーに出さない。
        assert!(!format!("{error:?} {error}").contains('😀'));
    }
}

#[test]
fn 写した設定は後の変更に影響されない() {
    let (files, function) = setup();
    files.write("game/secret.dxa", SECRET_KEY);
    files.write("game/data.dxa", archive("a", "archive"));
    files.write("game/data/a", "folder");
    files.write("game/b.bin", archive("a", "bin"));
    function.set_key_string(Some("secret key")).unwrap();
    let secret = function.copy_settings();
    function.set_key_string(None).unwrap();
    let original = function.copy_settings();
    function.set_priority(DxArchivePriority::Folder);
    function.set_extension(Some("bin")).unwrap();
    assert_eq!(read_bytes(&original, "data/a"), b"archive");
    assert!(original.open(Path::new("b/a")).is_err());
    assert_eq!(read_bytes(&function, "data/a"), b"folder");
    assert_eq!(read_bytes(&function, "b/a"), b"bin");
    // 写しの設定を変えても、元には影響しない。
    original.set_priority(DxArchivePriority::Folder);
    assert_eq!(read_bytes(&secret, "data/a"), b"archive");

    // 開いた書庫は共有するので、鍵が違っても読める。
    assert!(function.check_file("secret.dxa", "a.txt").is_err());
    assert_eq!(secret.check_file("secret.dxa", "a.txt"), Ok(true));
    assert_eq!(function.check_file("secret.dxa", "a.txt"), Ok(true));
    assert_eq!(function.release("secret.dxa"), Ok(true));
    assert_eq!(secret.release("secret.dxa"), Ok(false));
}

fn read_bytes(function: &ArchiveStreamFunction, path: &str) -> Vec<u8> {
    let mut data = vec![];
    let mut stream = function.open(Path::new(path)).unwrap();
    stream.read_to_end(&mut data).unwrap();
    data
}

#[test]
fn メモリの書庫にも鍵文字列を使う() {
    let (files, function) = setup();
    files.write("game/file.dxa", SECRET_KEY);
    files.write("game/async.dxa", SECRET_KEY);
    assert!(function.pre_load("file.dxa").is_err());
    assert!(function.set_mem_image(SECRET_KEY, "image.dxa").is_err());
    function.set_key_string(Some("secret key")).unwrap();
    function.pre_load("file.dxa").unwrap();
    function.set_mem_image(SECRET_KEY, "image.dxa").unwrap();
    let task = function.pre_load_async("async.dxa").unwrap();
    task.wait().unwrap();
    for folder in ["file", "image", "async"] {
        let data = read_bytes(&function, &format!("{folder}/Sub/both.bin"));
        assert_eq!(data, text(9000));
    }
}

/// `Files`を開くたびに、処理を挟む読み込み元。
struct Hooked<F> {
    files: Files,
    hook: F,
}

impl<F: Fn(&Path) + Send + Sync> StreamFunction for Hooked<F> {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        let result = self.files.open(path);
        (self.hook)(path);
        result
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        self.files.current_dir()
    }

    fn find(&self, pattern: &Path) -> io::Result<FindIterator> {
        self.files.find(pattern)
    }
}

#[test]
fn 別のスレッドの読み込みは始めたときの鍵文字列を使う() {
    let (resume, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let hooked = Hooked {
        files: Files::default(),
        hook: move |_: &Path| wait.lock().unwrap().recv().unwrap(),
    };
    hooked.files.write("game/data.dxa", SECRET_KEY);
    let function = Arc::new(ArchiveStreamFunction::new(Arc::new(hooked)));
    function.set_key_string(Some("secret key")).unwrap();
    let task = function.pre_load_async("data.dxa").unwrap();
    function.set_key_string(None).unwrap();
    let is_idle = task.idle_chk();
    resume.send(()).unwrap();
    task.wait().unwrap();
    // 先に確かめると、失敗したときにスレッドの終わりを待ち続ける。
    assert!(!is_idle);
}

#[test]
fn 読み込んでいる間に登録したメモリの書庫を残す() {
    let slot = Arc::new(OnceLock::<Arc<ArchiveStreamFunction>>::new());
    let hooked = Hooked {
        files: Files::default(),
        hook: {
            let slot = Arc::clone(&slot);
            move |path: &Path| {
                if path != full("game/data.dxa") {
                    return;
                }
                let image = archive("a.txt", "memory");
                slot.get()
                    .unwrap()
                    .set_mem_image(image, "data.dxa")
                    .unwrap();
            }
        },
    };
    hooked
        .files
        .write("game/data.dxa", archive("a.txt", "file"));
    let function = Arc::new(ArchiveStreamFunction::new(Arc::new(hooked)));
    assert!(slot.set(Arc::clone(&function)).is_ok());
    function.pre_load("data.dxa").unwrap();
    assert_eq!(read(&function, "data/a.txt"), text_of("memory"));
}

#[test]
fn 探している間に上の書庫が加わったら次から使う() {
    let slot = Arc::new(OnceLock::<Arc<ArchiveStreamFunction>>::new());
    let is_added = AtomicBool::new(false);
    let hooked = Hooked {
        files: Files::default(),
        hook: {
            let slot = Arc::clone(&slot);
            move |path: &Path| {
                // 上の書庫がないことを確かめた後、下の書庫を開いている間に加える。
                // 2回目からは、中のファイルを読むために開いている。
                if path == full("game/a/b.dxa") && !is_added.swap(true, Ordering::Relaxed) {
                    let image = archive("b/c.txt", "shallow");
                    slot.get().unwrap().set_mem_image(image, "a.dxa").unwrap();
                }
            }
        },
    };
    hooked.files.write("game/a/b.dxa", archive("c.txt", "deep"));
    let function = Arc::new(ArchiveStreamFunction::new(Arc::new(hooked)));
    assert!(slot.set(Arc::clone(&function)).is_ok());
    assert_eq!(read(&function, "a/b/c.txt"), text_of("deep"));
    assert_eq!(read(&function, "a/b/c.txt"), text_of("shallow"));
}

/// 破棄するときに、書庫を操作するデータ。
struct ReleaseOnDrop {
    data: Cursor<Vec<u8>>,
    function: Arc<OnceLock<Arc<ArchiveStreamFunction>>>,
    dropped: Arc<AtomicUsize>,
}

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        if let Some(function) = self.function.get() {
            // ロックを持ったまま破棄すると、ここで止まる。
            assert_eq!(function.release("none.dxa"), Ok(false));
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl AsRef<[u8]> for ReleaseOnDrop {
    fn as_ref(&self) -> &[u8] {
        self.data.get_ref()
    }
}

impl io::Read for ReleaseOnDrop {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        // 要求より少しずつ返す読み込み元でも、続きを読む。
        let length = buffer.len().min(5);
        self.data.read(&mut buffer[..length])
    }
}

impl io::Seek for ReleaseOnDrop {
    fn seek(&mut self, position: io::SeekFrom) -> io::Result<u64> {
        self.data.seek(position)
    }
}

/// 開くたびに、`ReleaseOnDrop`を返す読み込み元。最初に開いたときに、もう1度同じ書庫を開く。
struct Nested {
    function: Arc<OnceLock<Arc<ArchiveStreamFunction>>>,
    dropped: Arc<AtomicUsize>,
    opened: AtomicUsize,
}

impl StreamFunction for Nested {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        if path != full("game/data.dxa") {
            return Err(ErrorKind::NotFound.into());
        }
        if self.opened.fetch_add(1, Ordering::Relaxed) == 0 {
            let function = self.function.get().unwrap();
            assert_eq!(function.check_file("data.dxa", "a.txt"), Ok(true));
        }
        Ok(Box::new(ReleaseOnDrop {
            data: Cursor::new(archive("a.txt", "0123456789")),
            function: Arc::clone(&self.function),
            dropped: Arc::clone(&self.dropped),
        }))
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        Ok(full("game"))
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        unreachable!()
    }
}

#[test]
fn 利用者のデータをロックの外で破棄する() {
    let slot = Arc::new(OnceLock::<Arc<ArchiveStreamFunction>>::new());
    let dropped = Arc::new(AtomicUsize::new(0));
    let function = Arc::new(ArchiveStreamFunction::new(Arc::new(Nested {
        function: Arc::clone(&slot),
        dropped: Arc::clone(&dropped),
        opened: AtomicUsize::new(0),
    })));
    assert!(slot.set(Arc::clone(&function)).is_ok());
    // 開いている間に同じ書庫が登録されると、後から開いたほうを破棄する。
    assert_eq!(function.check_file("data.dxa", "a.txt"), Ok(true));
    assert_eq!(dropped.load(Ordering::Relaxed), 1);
    assert_eq!(read(&function, "data/a.txt"), text_of("0123456789"));
    assert_eq!(dropped.load(Ordering::Relaxed), 2);

    let image = || ReleaseOnDrop {
        data: Cursor::new(archive("a.txt", "memory")),
        function: Arc::clone(&slot),
        dropped: Arc::clone(&dropped),
    };
    // 置き換え、手放し、すべての手放しのそれぞれで、前の書庫を破棄する。
    function.set_mem_image(image(), "data.dxa").unwrap();
    assert_eq!(dropped.load(Ordering::Relaxed), 3);
    assert_eq!(function.release("data.dxa"), Ok(true));
    assert_eq!(dropped.load(Ordering::Relaxed), 4);
    function.set_mem_image(image(), "data.dxa").unwrap();
    function.release_all();
    assert_eq!(dropped.load(Ordering::Relaxed), 5);
}

#[test]
fn 書庫の内容の誤りをファイルのエラーから得る() {
    let (files, function) = setup();
    files.write("game/data.dxa", b"DX\x07\0");
    let error = function
        .open(Path::new("data/a.txt"))
        .map(drop)
        .unwrap_err();
    assert_eq!(
        FileIoError::from(error).archive_error(),
        Some(&ArchiveError::UnsupportedVersion { version: 7 })
    );
    let error = FileIoError::from(io::Error::from(ErrorKind::InvalidData));
    assert_eq!(error.archive_error(), None);
}

#[test]
fn 書庫の中を検索し見つからなければフォルダーを検索する() {
    let (files, function) = setup();
    let data = Builder::default().file("a.txt", "").file("sub/b.txt", "");
    files.write("game/data.dxa", data.build());
    files.write("game/data/c.txt", "");
    files.write("game/data/only/d.txt", "");
    assert_eq!(find(&function, "data/*").unwrap(), ["a.txt", "sub"]);
    assert_eq!(find(&function, "data/sub/B*").unwrap(), ["b.txt"]);
    assert!(find(&function, "data/z*").unwrap().is_empty());
    assert_eq!(find(&function, "data/only/*").unwrap(), ["from-folder"]);
    assert_eq!(find(&function, "data/none/*"), Err(ErrorKind::NotFound));
    function.set_priority(DxArchivePriority::Folder);
    assert_eq!(find(&function, "data/*").unwrap(), ["from-folder"]);
    assert_eq!(find(&function, "data/sub/*").unwrap(), ["b.txt"]);
}

#[test]
fn 書庫をメモリに読み込む() {
    let (files, function) = setup();
    files.write("game/data.dxa", archive("a.txt", "loaded"));
    // ファイルから開いた後でも、メモリの書庫に置き換える。
    assert_eq!(read(&function, "data/a.txt"), text_of("loaded"));
    function.pre_load("data.dxa").unwrap();
    files.take_opened();
    function.pre_load("data.dxa").unwrap();
    files.remove("game/data.dxa");
    assert_eq!(read(&function, "data/a.txt"), text_of("loaded"));
    assert_eq!(files.take_opened(), [full("game.dxa")]);

    assert_eq!(function.release("data.dxa"), Ok(true));
    assert_eq!(function.release("data.dxa"), Ok(false));
    assert_eq!(read(&function, "data/a.txt"), Err(ErrorKind::NotFound));

    let error = function.pre_load("data.dxa").unwrap_err();
    let Error::File(FileError::Open { path, source }) = error else {
        panic!("{error:?}");
    };
    assert_eq!(path, full("game/data.dxa"));
    assert_eq!(source.kind(), ErrorKind::NotFound);
    files.write("game/data.dxa", "");
    assert_eq!(
        function.pre_load("data.dxa"),
        Err(Error::Archive(ArchiveError::InvalidSignature))
    );
}

#[test]
fn 別のスレッドで書庫をメモリに読み込む() {
    let (files, function) = setup();
    files.write("game/data.dxa", archive("a.txt", "loaded"));
    let task = function.pre_load_async("data.dxa").unwrap();
    while !task.idle_chk() {
        std::thread::yield_now();
    }
    task.wait().unwrap();
    files.remove("game/data.dxa");
    assert_eq!(read(&function, "data/a.txt"), text_of("loaded"));

    // 破棄すると、終わるまで待つ。
    files.write("game/other.dxa", archive("a.txt", "other"));
    drop(function.pre_load_async("other.dxa").unwrap());
    files.remove("game/other.dxa");
    assert_eq!(read(&function, "other/a.txt"), text_of("other"));

    let error = function.pre_load_async("none.dxa").unwrap().wait();
    assert!(matches!(error, Err(Error::File(FileError::Open { .. }))));
}

#[test]
fn 別のスレッドのpanicをエラーにする() {
    struct Panic;
    impl StreamFunction for Panic {
        fn open(&self, _: &Path) -> io::Result<Box<dyn Stream>> {
            panic!("開く処理");
        }
        fn current_dir(&self) -> io::Result<PathBuf> {
            Err(ErrorKind::PermissionDenied.into())
        }
        fn find(&self, _: &Path) -> io::Result<FindIterator> {
            unreachable!()
        }
    }
    let function = Arc::new(ArchiveStreamFunction::new(Arc::new(Panic)));
    let task = function.pre_load_async(full("data.dxa")).unwrap();
    assert_eq!(
        task.wait(),
        Err(Error::File(FileError::Panicked {
            message: "開く処理".to_owned()
        }))
    );
    // 相対パスの基準になるフォルダーが分からない。
    for result in [
        function.pre_load("data.dxa"),
        function.pre_load_async("data.dxa").map(drop),
        function.set_mem_image([], "data.dxa"),
        function.release("data.dxa").map(drop),
        function.check_file("data.dxa", "a").map(drop),
    ] {
        assert!(matches!(result, Err(Error::File(FileError::Io { .. }))));
    }
}

#[test]
fn メモリの書庫をファイルに見立てる() {
    let (files, function) = setup();
    files.write("game/a/b.dxa", archive("c.txt", "file"));
    assert_eq!(read(&function, "a/b/c.txt"), text_of("file"));
    // すでに開いた書庫より上のフォルダーに加えると、そちらを使う。
    function
        .set_mem_image(archive("b/c.txt", "memory"), "a.dxa")
        .unwrap();
    assert_eq!(read(&function, "a/b/c.txt"), text_of("memory"));
    // 同じパスの書庫は置き換える。
    let image: Arc<[u8]> = archive("b/c.txt", "replaced").into();
    function
        .set_mem_image(Arc::clone(&image), full("game/a.dxa"))
        .unwrap();
    assert_eq!(read(&function, "a/b/c.txt"), text_of("replaced"));

    // 書庫の中のファイルを開いている間は、手放しても読める。
    let mut stream = function.open(Path::new("a/b/c.txt")).unwrap();
    assert_eq!(function.release("a.dxa"), Ok(true));
    let mut content = String::new();
    stream.read_to_string(&mut content).unwrap();
    assert_eq!(content, "replaced");
    drop(stream);
    assert_eq!(Arc::strong_count(&image), 1);
    assert_eq!(read(&function, "a/b/c.txt"), text_of("file"));

    function.set_mem_image(Arc::clone(&image), "a.dxa").unwrap();
    function.release_all();
    assert_eq!(Arc::strong_count(&image), 1);
    assert_eq!(
        function.set_mem_image([0; 64], "a.dxa"),
        Err(Error::Archive(ArchiveError::InvalidSignature))
    );
}

#[test]
fn 書庫の中にファイルがあるかを調べる() {
    let (files, function) = setup();
    files.write("game/data.dxa", archive("sub/a.txt", ""));
    for (path, expected) in [
        ("sub/a.txt", true),
        ("SUB/A.TXT", true),
        ("sub", false),
        ("b.txt", false),
    ] {
        assert_eq!(
            function.check_file("data.dxa", path),
            Ok(expected),
            "{path}"
        );
    }
    assert!(matches!(
        function.check_file("none.dxa", "a.txt"),
        Err(Error::File(FileError::Open { .. }))
    ));
}

#[cfg(windows)]
#[test]
fn 書庫のパスの大文字と小文字を区別しない() {
    let (_, function) = setup();
    function
        .set_mem_image(archive("a.txt", "memory"), r"Data\Image.dxa")
        .unwrap();
    assert_eq!(read(&function, r"DATA\image\A.txt"), text_of("memory"));
    assert_eq!(function.release("data/IMAGE.DXA"), Ok(true));
}

#[cfg(windows)]
#[test]
fn フルパスにできないパスはそのまま開く() {
    let (files, function) = setup();
    let path = r"\\server";
    assert_eq!(read(&function, path), Err(ErrorKind::InvalidInput));
    assert_eq!(files.take_opened(), [Path::new(path)]);
}
