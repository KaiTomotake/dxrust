//! DXアーカイブの設定と、書庫の操作の試験です。
//!
//! 書庫の書式の細かな試験は、`dxrust-core`にあります。
#![cfg(windows)]

#[path = "../../dxrust-core/src/archive/tests/builder.rs"]
#[allow(dead_code, reason = "ここで使わない圧縮の関数もあるため")]
mod builder;
mod common;

use std::{
    fs,
    io::{self, Cursor, ErrorKind},
    path::{Path, PathBuf},
    sync::Arc,
};

use builder::Builder;
use common::{
    TempDir,
    async_load::{Hold, result},
    font::wide_font_file,
    font_data::DataFont,
    sound::{manual, mono},
};
use dxrust::{
    ArchiveError,
    CharCodeFormat,
    CoreError,
    Dx,
    DxArchivePriority,
    DxBuilder,
    Error,
    FileError,
    FindIterator,
    FontDataOptions,
    PlayType,
    Stream,
    StreamFunction,
};

/// ウィンドウも描画も使わない設定。
fn dx_builder() -> DxBuilder {
    common::builder().not_win(true).not_draw(true)
}

fn dx() -> Dx {
    dx_builder().init().unwrap()
}

fn archive(path: &'static str, content: impl Into<Vec<u8>>) -> Vec<u8> {
    Builder::default().file(path, content).build()
}

/// 開けないか、検索できない原因の種類。
fn open_error<T: std::fmt::Debug>(result: Result<T, Error>) -> ErrorKind {
    match result.unwrap_err() {
        Error::Core(CoreError::File(
            FileError::Open { source, .. } | FileError::Find { source, .. },
        )) => source.kind(),
        error => panic!("{error:?}"),
    }
}

fn is_archive_error<T>(result: Result<T, Error>) -> bool {
    matches!(
        result,
        Err(Error::Core(CoreError::Archive(
            ArchiveError::Corrupted { .. }
        )))
    )
}

/// `path`の内容か、開けない原因の種類。
fn read(dx: &Dx, path: impl AsRef<Path>) -> Result<Vec<u8>, ErrorKind> {
    match dx.file_read_fully_load(path) {
        Ok(data) => Ok(data),
        error => Err(open_error(error)),
    }
}

#[test]
fn 書庫の中のファイルを読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    dir.write(
        "データ.dxa",
        Builder::default()
            .file("Sub/A.txt", "line 1\r\nline 2")
            .file("Sub/表示.txt", "x")
            .press(true, true)
            .build(),
    );
    let folder = dir.0.join("データ");
    let dx = dx();
    let mut file = dx.file_read_open(folder.join("sub/a.TXT")).unwrap();
    assert_eq!(file.gets().unwrap().as_deref(), Some("line 1"));
    assert_eq!(dx.file_read_size(folder.join("SUB\\A.txt")), Ok(14));
    assert_eq!(read(&dx, folder.join("Sub/表示.txt")).unwrap(), b"x");
    assert_eq!(read(&dx, folder.join("none")), Err(ErrorKind::NotFound));
    assert_eq!(read(&dx, folder.join("Sub")), Err(ErrorKind::NotFound));

    let names = |pattern: &str| -> Vec<String> {
        let files = dx.file_read_create_info(folder.join(pattern)).unwrap();
        files
            .into_iter()
            .map(|file| file.name.into_string().unwrap())
            .collect()
    };
    assert_eq!(names("*"), ["Sub"]);
    assert_eq!(names("sub/*.TXT"), ["A.txt", "表示.txt"]);
}

#[test]
fn ほかの機能も書庫から読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    // 24ビットで1×1の、BMPファイル。
    let mut bmp =
        b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x01\0\0\0\x01\0\0\0\x01\0\x18\0".to_vec();
    bmp.resize(54, 0);
    bmp.extend([1, 2, 3, 0]);
    let data = Builder::default()
        .file("a.bmp", bmp)
        .press(false, true)
        .file("a.ini", "[section]\r\nkey=12\r\n")
        .file("a.dft", DataFont::default().build())
        .file("a.ttf", wide_font_file("DxrustArchive", (600, 700)));
    dir.write("data.dxa", data.build());
    let dx = dx();
    assert_eq!(dx.image_size_file(dir.0.join("data/a.bmp")), Ok((1, 1)));
    let profile = dx
        .open_private_profile(dir.0.join("data/a.ini"), CharCodeFormat::ShiftJis)
        .unwrap();
    assert_eq!(profile.int("section", "key"), Some(12));
    let font = dx
        .load_font_data_to_handle(dir.0.join("data/a.dft"), &FontDataOptions::default())
        .unwrap();
    assert_eq!(
        dx.font_name_to_handle(&font).unwrap(),
        DataFont::default().name
    );
    let _file = dx.add_font_file(dir.0.join("data/a.ttf")).unwrap();
}

#[test]
fn 書庫の音を再生しながら読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    // 標本を展開しながら読む部分が、開いたときに読んだ部分より後になる長さ。
    let samples: Vec<i16> = (0..200_000).map(|i| (i % 30011) as i16).collect();
    let data = Builder::default()
        .file("a.wav", mono(&samples))
        .press(true, true)
        .build();
    dir.write("data.dxa", data);
    let (dx, output) = manual();
    let sound = dx.load_bgm(dir.0.join("data/a.wav")).unwrap();
    dx.set_current_position_sound_mem(150_000, &sound).unwrap();
    dx.play_sound_mem(&sound, PlayType::Back, false).unwrap();
    for (index, [left, _]) in output.render(1).into_iter().enumerate() {
        assert_eq!(left * 32768.0, f32::from(samples[150_000 + index]));
    }
}

#[test]
fn 優先順位を設定する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let data = Builder::default()
        .file("both", "archive")
        .file("in_archive", "archive")
        .file("sub/x", "");
    dir.write("data.dxa", data.build());
    fs::create_dir(dir.0.join("data")).unwrap();
    dir.write("data/both", "folder");
    dir.write("data/in_folder", "folder");
    let folder = dir.0.join("data");

    let check = |dx: &Dx, both: &str| {
        assert_eq!(read(dx, folder.join("both")).unwrap(), both.as_bytes());
        assert_eq!(read(dx, folder.join("in_archive")).unwrap(), b"archive");
        assert_eq!(read(dx, folder.join("in_folder")).unwrap(), b"folder");
        let count = |pattern| {
            dx.file_read_create_info(folder.join(pattern))
                .unwrap()
                .len()
        };
        assert_eq!(count("*"), if both == "archive" { 3 } else { 2 });
        // フォルダーになければ、書庫から探す。
        assert_eq!(count("sub/*"), 1);
        assert_eq!(
            open_error(dx.file_read_create_info(folder.join("none/*"))),
            ErrorKind::NotFound
        );
    };
    let dx = dx();
    check(&dx, "archive");
    dx.set_dx_archive_priority(DxArchivePriority::Folder);
    check(&dx, "folder");
    dx.end().unwrap();
    let dx = dx_builder()
        .dx_archive_priority(DxArchivePriority::Folder)
        .init()
        .unwrap();
    check(&dx, "folder");
    dx.set_dx_archive_priority(DxArchivePriority::Archive);
    check(&dx, "archive");
}

#[test]
fn 書庫を使うかを設定する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    dir.write("data.dxa", archive("a", "archive"));
    let path = dir.0.join("data/a");
    let dx = dx_builder().use_dx_archive_flag(false).init().unwrap();
    assert_eq!(read(&dx, &path), Err(ErrorKind::NotFound));
    dx.set_use_dx_archive_flag(true);
    assert_eq!(read(&dx, &path).unwrap(), b"archive");
    dx.set_use_dx_archive_flag(false);
    assert_eq!(read(&dx, &path), Err(ErrorKind::NotFound));
}

/// 読み込みを始めた後、書庫を開く前に設定を変えても、始めたときの設定で開く。
#[test]
fn 非同期読み込みは始めたときの設定で書庫を開く() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let secret = |key: &'static [u8]| {
        let builder = Builder {
            key: Some(key),
            ..Default::default()
        };
        builder.file("a", key).build()
    };
    dir.write("first.dxa", secret(b"first"));
    dir.write("second.dxa", secret(b"second"));
    dir.write("third.bin", secret(b"second"));
    for name in ["archive", "folder", "none"] {
        std::fs::create_dir(dir.0.join(name)).unwrap();
        dir.write(&format!("{name}/a"), b"folder");
        dir.write(&format!("{name}.dxa"), secret(b"second"));
    }
    let dx = dx();
    let load = dx.async_load();
    let read = |name: &str| load.file_read_fully_load(dir.0.join(name).join("a"));
    let hold = Hold::start(&dx);
    let mut tasks = Vec::new();
    dx.set_dx_archive_key_string(Some("first")).unwrap();
    tasks.push((read("first"), &b"first"[..]));
    dx.set_dx_archive_key_string(Some("second")).unwrap();
    tasks.push((read("second"), b"second"));
    tasks.push((read("archive"), b"second"));
    dx.set_dx_archive_priority(DxArchivePriority::Folder);
    tasks.push((read("folder"), b"folder"));
    dx.set_dx_archive_priority(DxArchivePriority::Archive);
    dx.set_dx_archive_extension(Some("bin")).unwrap();
    tasks.push((read("third"), b"second"));
    dx.set_dx_archive_extension(None).unwrap();
    dx.set_use_dx_archive_flag(false);
    tasks.push((read("none"), b"folder"));
    dx.set_use_dx_archive_flag(true);
    dx.set_dx_archive_key_string(None).unwrap();
    hold.release(&dx);
    for (task, expected) in tasks {
        assert_eq!(result(&dx, task).unwrap(), expected);
    }
    // 開いた書庫は、`Dx`と共有する。
    for (name, is_opened) in [("first", true), ("none", false)] {
        let path = dir.0.join(name).with_extension("dxa");
        assert_eq!(dx.dx_archive_release(path), Ok(is_opened));
    }
}

#[test]
fn 拡張子と鍵文字列を設定する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let secret = |key: &'static [u8]| {
        let builder = Builder {
            key: Some(key),
            ..Default::default()
        };
        builder.file("a", key).build()
    };
    dir.write("data.dxa", secret(b"first"));
    dir.write("data.bin", secret(b"second"));
    let path = dir.0.join("data/a");

    let dx = dx_builder()
        .dx_archive_extension("bin")
        .dx_archive_key_string("second")
        .init()
        .unwrap();
    assert_eq!(read(&dx, &path).unwrap(), b"second");
    dx.set_dx_archive_extension(None).unwrap();
    assert_eq!(read(&dx, &path), Err(ErrorKind::InvalidData));
    assert!(is_archive_error(
        dx.dx_archive_check_file(dir.0.join("data.dxa"), "a")
    ));
    dx.set_dx_archive_key_string(Some("first")).unwrap();
    assert_eq!(read(&dx, &path).unwrap(), b"first");
    dx.set_dx_archive_extension(Some("bin")).unwrap();
    assert_eq!(read(&dx, &path).unwrap(), b"second");
    assert_eq!(dx.dx_archive_release(dir.0.join("data.bin")), Ok(true));
    dx.set_dx_archive_key_string(None).unwrap();
    assert_eq!(read(&dx, &path), Err(ErrorKind::InvalidData));

    let is_invalid = |result: Result<(), Error>, expected: &str| {
        matches!(
            result,
            Err(Error::Core(CoreError::InvalidArgument { name, .. })) if name == expected
        )
    };
    assert!(is_invalid(
        dx.set_dx_archive_extension(Some(".dxa")),
        "extension"
    ));
    assert!(is_invalid(
        dx.set_dx_archive_key_string(Some("\0")),
        "key_string"
    ));
    dx.end().unwrap();
    // 初期化に失敗した後も、初期化できる。
    let init = |builder: DxBuilder| builder.init().map(drop);
    assert!(is_invalid(
        init(dx_builder().dx_archive_extension("")),
        "extension"
    ));
    assert!(is_invalid(
        init(dx_builder().dx_archive_key_string("\0")),
        "key_string"
    ));
    init(dx_builder()).unwrap();
}

#[test]
fn 鍵文字列をデバッグ表示に出さない() {
    let builder = dx_builder().dx_archive_key_string("秘密の鍵");
    assert!(!format!("{builder:?}").contains("秘密の鍵"));
}

#[test]
fn 書庫をメモリに読み込んで手放す() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.write("data.dxa", archive("a", "archive"));
    let inner = dir.0.join("data/a");
    let dx = dx();
    assert_eq!(dx.dx_archive_check_file(&path, "A"), Ok(true));
    assert_eq!(dx.dx_archive_check_file(&path, "b"), Ok(false));
    // 開いている書庫は、書き換えも削除もできない。ERROR_SHARING_VIOLATION
    assert_eq!(fs::remove_file(&path).unwrap_err().raw_os_error(), Some(32));
    assert_eq!(dx.dx_archive_release(&path), Ok(true));
    assert_eq!(dx.dx_archive_release(&path), Ok(false));

    dx.dx_archive_pre_load(&path).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(read(&dx, &inner).unwrap(), b"archive");
    assert_eq!(dx.dx_archive_release(&path), Ok(true));
    assert_eq!(read(&dx, &inner), Err(ErrorKind::NotFound));
    assert_eq!(
        open_error(dx.dx_archive_pre_load(&path)),
        ErrorKind::NotFound
    );

    fs::write(&path, archive("a", "again")).unwrap();
    dx.dx_archive_pre_load_async(&path).unwrap().wait().unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(read(&dx, &inner).unwrap(), b"again");
}

#[test]
fn 終了すると書庫を閉じる() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.write("data.dxa", archive("a", "archive"));
    let dx = dx();
    let mut file = dx.file_read_open(dir.0.join("data/a")).unwrap();
    dx.end().unwrap();
    // 開いているファイルは、終了した後も読める。
    assert_eq!(file.gets().unwrap().as_deref(), Some("archive"));
    drop(file);
    fs::remove_file(&path).unwrap();

    // 読み込み方法を利用者が持ち続けていても、書庫は閉じる。
    let path = dir.write("data.dxa", archive("a", "archive"));
    let dx = self::dx();
    let function = dx.stream_function();
    assert_eq!(read(&dx, dir.0.join("data/a")).unwrap(), b"archive");
    dx.end().unwrap();
    fs::remove_file(&path).unwrap();
    drop(function);
}

#[test]
fn 書庫や中のファイルと同じ名前のフォルダーを区別する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    fs::create_dir(dir.0.join("folder.dxa")).unwrap();
    fs::create_dir_all(dir.0.join("data/a")).unwrap();
    let path = dir.write("data.dxa", archive("a", "archive"));
    let dx = dx();
    assert_eq!(read(&dx, dir.0.join("folder/a")), Err(ErrorKind::NotFound));
    for priority in [DxArchivePriority::Archive, DxArchivePriority::Folder] {
        dx.set_dx_archive_priority(priority);
        assert_eq!(read(&dx, dir.0.join("data/a")).unwrap(), b"archive");
    }
    assert_eq!(dx.dx_archive_check_file(&path, r"\a"), Ok(true));
    assert_eq!(dx.dx_archive_check_file(&path, r"C:\a"), Ok(false));
}

#[test]
fn メモリの書庫をファイルとして扱う() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.0.join("data.dxa");
    let dx = dx();
    dx.dx_archive_set_mem_image(archive("a", "memory"), &path)
        .unwrap();
    assert_eq!(read(&dx, dir.0.join("DATA/a")).unwrap(), b"memory");
    assert_eq!(dx.dx_archive_release(&path), Ok(true));
    let image: Arc<[u8]> = archive("a", "shared").into();
    dx.dx_archive_set_mem_image(Arc::clone(&image), &path)
        .unwrap();
    assert_eq!(read(&dx, dir.0.join("data/a")).unwrap(), b"shared");
    dx.end().unwrap();
    assert_eq!(Arc::strong_count(&image), 1);

    let dx = self::dx();
    assert!(matches!(
        dx.dx_archive_set_mem_image(b"DX\x07\0".to_vec(), &path),
        Err(Error::Core(CoreError::Archive(
            ArchiveError::UnsupportedVersion { version: 7 }
        )))
    ));
}

#[test]
fn 読めない書庫は見つからないファイルの原因になる() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.write("data.dxa", archive("a", "archive"));
    let dx = dx();
    // ほかで書き込み用に開いている書庫は、開けない。
    let writer = fs::OpenOptions::new().append(true).open(&path).unwrap();
    let error = dx.file_read_open(dir.0.join("data/a")).unwrap_err();
    let Error::Core(CoreError::File(FileError::Open { source, .. })) = error else {
        panic!("{error:?}");
    };
    // ERROR_SHARING_VIOLATION
    assert_eq!(source.raw_os_error(), Some(32));
    drop(writer);
    assert_eq!(read(&dx, dir.0.join("data/a")).unwrap(), b"archive");
}

#[test]
fn 変更した読み込み方法では書庫を使わない() {
    struct Fixed;
    impl StreamFunction for Fixed {
        fn open(&self, _: &Path) -> io::Result<Box<dyn Stream>> {
            Ok(Box::new(Cursor::new(b"fixed")))
        }
        fn current_dir(&self) -> io::Result<PathBuf> {
            unreachable!()
        }
        fn find(&self, _: &Path) -> io::Result<FindIterator> {
            unreachable!()
        }
    }
    let _lock = common::lock();
    let dir = TempDir::new();
    dir.write("data.dxa", archive("a", "archive"));
    let path = dir.0.join("data/a");
    let dx = dx();
    dx.change_stream_function(Some(Arc::new(Fixed)));
    assert_eq!(read(&dx, &path).unwrap(), b"fixed");
    dx.change_stream_function(None);
    assert_eq!(read(&dx, &path).unwrap(), b"archive");
}
