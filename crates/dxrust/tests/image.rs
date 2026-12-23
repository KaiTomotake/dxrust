//! 画像ファイルの読み込みと保存の試験です。形式ごとの細かい試験は`dxrust-codec`にあります。
#![cfg(windows)]

mod common;

use std::{
    fs,
    io::{self, Cursor, ErrorKind},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use common::TempDir;
use dxrust::{
    BaseImage,
    ColorData,
    CompressedFormat,
    CoreError,
    Dx,
    Error,
    FileError,
    FindIterator,
    GraphImage,
    ImageError,
    ImageFileError,
    LoadImageOptions,
    Stream,
    StreamFunction,
    TextureImage,
    UserGraphLoadFunction,
};

const DEFAULT: LoadImageOptions = LoadImageOptions {
    reverse: false,
    premul_alpha: false,
    trans_color: None,
};

fn dx() -> Dx {
    common::builder()
        .not_win(true)
        .not_draw(true)
        .init()
        .unwrap()
}

/// 「BGRA」で始まる、1行の画像のファイルの内容。
fn argb_file(pixels: &[u32]) -> Vec<u8> {
    let mut data = b"BGRA\x08\x08\x08\x08".to_vec();
    for value in [&[pixels.len() as u32, 1], pixels].concat() {
        data.extend(value.to_le_bytes());
    }
    data
}

fn pixels(image: &BaseImage) -> Vec<u32> {
    (0..image.width() as i32)
        .map(|x| image.get_pixel(x, 0).unwrap().to_argb())
        .collect()
}

#[track_caller]
fn image_file_error<T: std::fmt::Debug>(result: Result<T, Error>) -> ImageFileError {
    match result {
        Err(Error::ImageFile(error)) => error,
        result => panic!("画像ファイルのエラーではありません: {result:?}"),
    }
}

#[track_caller]
fn assert_not_found<T: std::fmt::Debug>(result: Result<T, Error>, expected: &Path) {
    match result {
        Err(Error::Core(CoreError::File(FileError::Open { path, source }))) => {
            assert_eq!(
                (path.as_path(), source.kind()),
                (expected, ErrorKind::NotFound)
            );
        }
        result => panic!("ファイルを開くエラーではありません: {result:?}"),
    }
}

#[test]
fn ファイルとメモリから読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let data = argb_file(&[0x80ff_0000, 2]);
    let path = dir.write("絵.dat", &data);
    let image = dx.create_base_image_to_file(&path, &DEFAULT).unwrap();
    assert_eq!(image.color_data(), ColorData::ARGB8);
    assert_eq!(pixels(&image), [0x80ff_0000, 2]);
    assert_eq!(
        pixels(&dx.create_base_image_to_mem(&data, &DEFAULT).unwrap()),
        [0x80ff_0000, 2]
    );
    assert_eq!(dx.image_size_file(&path), Ok((2, 1)));
    assert_eq!(dx.image_size_mem(&data), Ok((2, 1)));

    let options = LoadImageOptions {
        reverse: true,
        premul_alpha: true,
        ..DEFAULT
    };
    let expected = [0, 0x8080_0000];
    let image = dx.create_base_image_to_file(&path, &options).unwrap();
    assert_eq!(pixels(&image), expected);
    let image = dx.create_base_image_to_mem(&data, &options).unwrap();
    assert_eq!(pixels(&image), expected);
    let image = dx.create_graph_image_to_file(&path, &options).unwrap();
    assert_eq!(pixels(&image.into_base_image().unwrap()), expected);
    let image = dx.create_graph_image_to_mem(&data, &options).unwrap();
    assert_eq!(pixels(&image.into_base_image().unwrap()), expected);
}

#[test]
fn 読めない画像をエラーにする() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    // 大きさは、画素のデータがなくても調べられる。
    let header = &argb_file(&[1, 2, 3])[..16];
    let path = dir.write("header", header);
    assert_eq!(dx.image_size_file(&path), Ok((3, 1)));
    assert_eq!(dx.image_size_mem(header), Ok((3, 1)));

    let none = dir.0.join("none");
    assert_not_found(dx.create_base_image_to_file(&none, &DEFAULT), &none);
    let result = dx.create_graph_image_to_file(&none, &DEFAULT);
    assert_not_found(result.map(drop), &none);
    let result = dx.create_graph_image_plus_alpha(&none, &DEFAULT);
    assert_not_found(result.map(drop), &none);
    assert_not_found(dx.image_size_file(&none), &none);

    let path = dir.write("a", "text");
    for error in [
        image_file_error(dx.create_base_image_to_file(&path, &DEFAULT)),
        image_file_error(dx.create_base_image_to_mem(b"text", &DEFAULT)),
        image_file_error(dx.image_size_file(&path)),
        image_file_error(dx.image_size_mem(b"")),
    ] {
        assert_eq!(error, ImageFileError::UnknownFormat);
    }
    let truncated = &argb_file(&[1, 2])[..20];
    assert!(matches!(
        image_file_error(dx.create_base_image_to_mem(truncated, &DEFAULT)),
        ImageFileError::Truncated { .. }
    ));
}

#[test]
fn テクスチャとして保存して読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    // 赤のDXT1と、変換できないBC7。
    let red = vec![0x00, 0xf8, 0x00, 0xf8, 0, 0, 0, 0];
    let dxt1 = TextureImage::new(CompressedFormat::Dxt1.into(), 4, 4, 1, false, red).unwrap();
    let bc7 = CompressedFormat::Bc7Unorm.into();
    let bc7 = TextureImage::new(bc7, 4, 4, 1, false, vec![7; 16]).unwrap();
    for texture in [&dxt1, &bc7] {
        let path = dir.0.join("a.dds");
        dx.save_texture_image_to_dds(&path, texture).unwrap();
        let loaded = dx.create_graph_image_to_file(&path, &DEFAULT).unwrap();
        let GraphImage::TextureImage(loaded) = loaded else {
            panic!("TextureImageではありません");
        };
        assert_eq!(loaded.format(), texture.format());
        assert_eq!(loaded.data(), texture.data());
        let result = dx.create_base_image_to_file(&path, &DEFAULT);
        if texture.format() == dxt1.format() {
            assert_eq!(pixels(&result.unwrap()), [0xffff_0000; 4]);
        } else {
            assert_eq!(
                image_file_error(result),
                ImageFileError::Image(ImageError::UnsupportedFormat)
            );
        }
    }
}

#[test]
fn イメージを保存する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let data = argb_file(&[0x1122_3344, 0xff66_7788]);
    let image = dx.create_base_image_to_mem(&data, &DEFAULT).unwrap();
    // すでにある大きいファイルを上書きする。
    let path = dir.write("絵.bmp", [0; 1000]);
    dx.save_base_image_to_bmp(&path, &image).unwrap();
    // ヘッダーが54バイトで、1行が8バイト。
    let file = fs::read(&path).unwrap();
    assert_eq!(file.len(), 62);
    assert_eq!(file[54..], [0x44, 0x33, 0x22, 0x88, 0x77, 0x66, 0, 0]);
    let loaded = dx.create_base_image_to_file(&path, &DEFAULT).unwrap();
    assert_eq!(pixels(&loaded), [0xff22_3344, 0xff66_7788]);

    let path = dir.0.join("絵.dds");
    dx.save_base_image_to_dds(&path, &image.as_image_ref())
        .unwrap();
    assert_eq!(fs::read(&path).unwrap().len(), 128 + 8);
    let loaded = dx.create_base_image_to_file(&path, &DEFAULT).unwrap();
    assert_eq!(pixels(&loaded), pixels(&image));
}

#[test]
fn 保存できない場所をエラーにする() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let image = BaseImage::new(4, 4, ColorData::ARGB8).unwrap();
    let block = CompressedFormat::Dxt1.into();
    let texture = TextureImage::new(block, 4, 4, 1, false, vec![0; 8]).unwrap();
    let expected = dir.0.join("none").join("a");
    for result in [
        dx.save_base_image_to_bmp(&expected, &image),
        dx.save_base_image_to_dds(&expected, &image),
        dx.save_texture_image_to_dds(&expected, &texture),
    ] {
        let ImageFileError::Save { path, source } = image_file_error(result) else {
            panic!("保存のエラーではありません");
        };
        assert_eq!(
            (path, source.kind()),
            (expected.clone(), ErrorKind::NotFound)
        );
    }
}

#[test]
fn アルファマスクのファイルを読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let options = LoadImageOptions {
        reverse: true,
        premul_alpha: true,
        ..DEFAULT
    };
    let path = dir.write("絵.1.bmp", argb_file(&[0x80ff_0000, 2]));
    let load = || dx.create_graph_image_plus_alpha(&path, &options);
    // アルファマスクのファイルがない場合。
    let (image, mask) = load().unwrap();
    let expected = [0, 0x8080_0000];
    assert_eq!(pixels(&image.into_base_image().unwrap()), expected);
    assert!(mask.is_none());

    // アルファマスクには、反転だけを適用する。
    dir.write("絵.1_a.bmp", argb_file(&[0x80ff_0000, 0x0000_ff00]));
    let (image, mask) = load().unwrap();
    assert_eq!(pixels(&image.into_base_image().unwrap()), expected);
    assert_eq!(pixels(&mask.unwrap()), [0x0000_ff00, 0x80ff_0000]);

    // 壊れたアルファマスクを、ないものとして扱わない。
    dir.write("絵.1_a.bmp", "text");
    let error = image_file_error(load().map(drop));
    assert_eq!(error, ImageFileError::UnknownFormat);
}

/// どのファイルを開いても、同じ内容を返す読み込み方法。
struct Fixed(Vec<u8>);

impl StreamFunction for Fixed {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        if path == Path::new("denied_a") {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(Box::new(Cursor::new(self.0.clone())))
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        Err(ErrorKind::Unsupported.into())
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        Err(ErrorKind::Unsupported.into())
    }
}

#[test]
fn 変更した読み込み方法で読む() {
    let _lock = common::lock();
    let dx = dx();
    dx.change_stream_function(Some(Arc::new(Fixed(argb_file(&[5, 6, 7])))));
    let image = dx.create_base_image_to_file("x", &DEFAULT).unwrap();
    assert_eq!(pixels(&image), [5, 6, 7]);
    assert_eq!(dx.image_size_file("x"), Ok((3, 1)));
    // アルファマスクのファイルを開けない原因が、ファイルがないことでない場合。
    match dx.create_graph_image_plus_alpha("denied", &DEFAULT) {
        Err(Error::Core(CoreError::File(FileError::Open { source, .. }))) => {
            assert_eq!(source.kind(), ErrorKind::PermissionDenied);
        }
        result => panic!("{result:?}"),
    }
}

/// `prefix`で始まるデータを、1画素の`color`の画像として読む関数。
fn function(prefix: &'static [u8], color: u32) -> Arc<dyn UserGraphLoadFunction> {
    Arc::new(move |data: &[u8]| {
        if !data.starts_with(prefix) {
            return Ok(None);
        }
        let color = color.to_le_bytes().to_vec();
        let image = BaseImage::from_raw(1, 1, ColorData::ARGB8, 4, color)?;
        Ok(Some(image.into()))
    })
}

#[test]
fn 読み込み関数を追加して削除する() {
    let _lock = common::lock();
    let dx = dx();
    let first = function(b"x1", 1);
    let second = function(b"x", 2);
    let load = |data: &[u8]| {
        let result = dx.create_base_image_to_mem(data, &DEFAULT);
        assert_eq!(dx.image_size_mem(data).is_ok(), result.is_ok());
        result.map(|image| pixels(&image)[0])
    };
    let unknown = || Err(Error::ImageFile(ImageFileError::UnknownFormat));
    assert_eq!(load(b"x1"), unknown());

    dx.add_user_graph_load_function(first.clone()).unwrap();
    assert_eq!((load(b"x1"), load(b"x2")), (Ok(1), unknown()));
    dx.add_user_graph_load_function(second.clone()).unwrap();
    assert_eq!((load(b"x1"), load(b"x2")), (Ok(1), Ok(2)));

    let is_invalid = |result| {
        matches!(
            result,
            Err(Error::Core(CoreError::InvalidArgument {
                name: "function",
                ..
            }))
        )
    };
    assert!(is_invalid(dx.add_user_graph_load_function(first.clone())));
    dx.sub_user_graph_load_function(&first).unwrap();
    assert!(is_invalid(dx.sub_user_graph_load_function(&first)));
    assert_eq!(Arc::strong_count(&first), 1);
    assert_eq!((load(b"x1"), load(b"x2")), (Ok(2), Ok(2)));

    // 追加し直すと、最後に使われる。
    dx.add_user_graph_load_function(first.clone()).unwrap();
    assert_eq!(load(b"x1"), Ok(2));
    // 終了すると手放す。
    dx.end().unwrap();
    assert_eq!(
        (Arc::strong_count(&first), Arc::strong_count(&second)),
        (1, 1)
    );
}

#[test]
fn 途中の読み込み関数を取り消しても残りの順番を保つ() {
    let _lock = common::lock();
    let dx = dx();
    let functions = [1, 2, 3, 4].map(|color| function(b"x", color));
    for function in &functions {
        dx.add_user_graph_load_function(function.clone()).unwrap();
    }
    let load = || pixels(&dx.create_base_image_to_mem(b"x", &DEFAULT).unwrap())[0];
    assert_eq!(load(), 1);
    dx.sub_user_graph_load_function(&functions[0]).unwrap();
    assert_eq!(load(), 2);
    dx.sub_user_graph_load_function(&functions[2]).unwrap();
    assert_eq!(load(), 2);
    dx.sub_user_graph_load_function(&functions[1]).unwrap();
    assert_eq!(load(), 4);
}

#[test]
fn 読み込み関数に数の制限はない() {
    let _lock = common::lock();
    let dx = dx();
    let functions: Vec<_> = (0..100).map(|color| function(b"none", color)).collect();
    for function in &functions {
        dx.add_user_graph_load_function(function.clone()).unwrap();
    }
    dx.add_user_graph_load_function(function(b"x", 7)).unwrap();
    let image = dx.create_base_image_to_mem(b"x", &DEFAULT).unwrap();
    assert_eq!(pixels(&image), [7]);
}

#[test]
fn 読み込み関数のエラーを返す() {
    let _lock = common::lock();
    let dx = dx();
    let error = ImageFileError::UserGraphLoadFunction {
        message: "壊れています".to_owned(),
    };
    let result = error.clone();
    dx.add_user_graph_load_function(Arc::new(move |_: &[u8]| Err(result.clone())))
        .unwrap();
    let data = argb_file(&[1]);
    let result = dx.create_base_image_to_mem(&data, &DEFAULT);
    assert_eq!(image_file_error(result), error);
}

#[test]
fn 読み込み関数がpanicしても使い続けられる() {
    let _lock = common::lock();
    let dx = dx();
    let panics: Arc<dyn UserGraphLoadFunction> = Arc::new(|_: &[u8]| panic!("読み込み"));
    dx.add_user_graph_load_function(panics.clone()).unwrap();
    let data = argb_file(&[1]);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        dx.create_base_image_to_mem(&data, &DEFAULT)
    }));
    assert!(result.is_err());
    dx.sub_user_graph_load_function(&panics).unwrap();
    assert!(dx.create_base_image_to_mem(&data, &DEFAULT).is_ok());
}

#[test]
fn 読み込み関数の破棄がpanicしても終了処理を終える() {
    struct PanicOnDrop(Arc<Mutex<u32>>);
    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            *self.0.lock().unwrap() += 1;
            panic!("破棄");
        }
    }
    impl UserGraphLoadFunction for PanicOnDrop {
        fn load(&self, _: &[u8]) -> Result<Option<GraphImage>, ImageFileError> {
            Ok(None)
        }
    }

    let _lock = common::lock();
    let dx = dx();
    let count = Arc::new(Mutex::new(0));
    for _ in 0..2 {
        dx.add_user_graph_load_function(Arc::new(PanicOnDrop(count.clone())))
            .unwrap();
    }
    assert_eq!(
        dx.end(),
        Err(Error::CallbackPanicked {
            message: "破棄".to_owned()
        })
    );
    assert_eq!(
        *count
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        2
    );
    assert!(!Dx::is_init());
}
