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
    JpegSampling,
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
    color_data: None,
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
        dx.save_base_image_to_png(&expected, &image, 6),
        dx.save_base_image_to_jpeg(&expected, &image, 90, JpegSampling::default()),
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

    // 画素の形式の指定も、アルファマスクには適用しない。
    let options = LoadImageOptions {
        color_data: Some(ColorData::RGBA8),
        ..options
    };
    let (image, mask) = dx.create_graph_image_plus_alpha(&path, &options).unwrap();
    let image = image.into_base_image().unwrap();
    assert_eq!(image.color_data(), ColorData::RGBA8);
    assert_eq!(pixels(&image), expected);
    assert_eq!(mask.unwrap().color_data(), ColorData::ARGB8);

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

/// 4色のパレットを使う、GIF89aのフレームの内容。`transparent`は、透明にする番号。
fn gif_frame(size: (u8, u8), pixels: &[u16], transparent: u8) -> Vec<u8> {
    // 符号は3ビットで、下位のビットから詰める。2画素ごとに4(表の初期化)を挟み、符号の長さを保つ。5は終了。
    let codes = pixels.chunks(2).flat_map(|pair| [&[4], pair].concat());
    let (mut data, mut used) = (Vec::new(), 0);
    for code in codes.chain([5]) {
        for bit in 0..3 {
            if used % 8 == 0 {
                data.push(0);
            }
            *data.last_mut().unwrap() |= ((code >> bit & 1) as u8) << (used % 8);
            used += 1;
        }
    }
    let mut frame = vec![0x21, 0xf9, 4, 1, 10, 0, transparent, 0];
    frame.extend([0x2c, 0, 0, 0, 0, size.0, 0, size.1, 0, 0]);
    frame.extend([2, data.len() as u8]);
    frame.extend(data);
    frame.push(0);
    frame
}

/// 3×2の2つのフレームを持つGIF。
fn gif_file() -> Vec<u8> {
    let palette = [255, 0, 0, 0, 128, 0, 1, 2, 3, 255, 255, 255];
    let mut file = b"GIF89a\x03\0\x02\0\x91\0\0".to_vec();
    file.extend(palette);
    file.extend(gif_frame((3, 2), &[0, 1, 2, 3, 2, 0], 3));
    file.extend(gif_frame((3, 2), &[1; 6], 3));
    file.push(0x3b);
    file
}

#[test]
fn osの画像コーデックでgifを読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let file = gif_file();
    let path = dir.write("絵.gif", &file);
    assert_eq!(dx.image_size_file(&path), Ok((3, 2)));
    assert_eq!(dx.image_size_mem(&file), Ok((3, 2)));
    let image = dx.create_base_image_to_file(&path, &DEFAULT).unwrap();
    assert_eq!((image.width(), image.height()), (3, 2));
    assert_eq!(image.color_data(), ColorData::ARGB8);
    let pixel = |x, y| image.get_pixel(x, y).unwrap().to_argb();
    // 最初のフレームの、上から順の行。
    assert_eq!(
        [pixel(0, 0), pixel(1, 0), pixel(2, 0)],
        [0xffff_0000, 0xff00_8000, 0xff01_0203]
    );
    assert_eq!([pixel(1, 1), pixel(2, 1)], [0xff01_0203, 0xffff_0000]);
    // 透明な画素の色は決まっていない。
    assert_eq!(image.get_pixel(0, 1).unwrap().a, 0);

    // 読み込みの設定を適用する。
    let options = LoadImageOptions {
        reverse: true,
        premul_alpha: true,
        ..DEFAULT
    };
    let image = dx.create_base_image_to_mem(&file, &options).unwrap();
    assert_eq!(pixels(&image), [0xff01_0203, 0xff00_8000, 0xffff_0000]);
    assert_eq!(image.get_pixel(2, 1).unwrap().to_argb(), 0);
}

#[test]
fn osの画像コーデックで読めない画像をエラーにする() {
    let _lock = common::lock();
    let dx = dx();
    // 最初のフレームの前で終わるGIF。
    let header = &gif_file()[..13];
    for error in [
        dx.create_base_image_to_mem(header, &DEFAULT).map(drop),
        dx.image_size_mem(header).map(drop),
    ] {
        let Err(Error::Wic(source)) = &error else {
            panic!("WICのエラーではありません: {error:?}");
        };
        assert!(source.code() < 0, "{source:?}");
        assert_eq!(
            error.unwrap_err().to_string(),
            "OSの画像コーデックで画像を読めません"
        );
    }
}

/// 圧縮しない、1つのストリップの2×1のTIFF。`tags`は、番号、型、個数、値。
fn tiff_file(tags: &[[u16; 4]], pixels: &[u8]) -> Vec<u8> {
    let mut file = b"II\x2a\0\x08\0\0\0".to_vec();
    let offset = 8 + 2 + (tags.len() + 2) * 12 + 4;
    let place = [[273, 4, 1, offset as u16], [279, 4, 1, pixels.len() as u16]];
    let mut tags = [tags, &place].concat();
    tags.sort();
    file.extend((tags.len() as u16).to_le_bytes());
    for [tag, kind, count, value] in tags {
        file.extend(tag.to_le_bytes());
        file.extend(kind.to_le_bytes());
        file.extend(u32::from(count).to_le_bytes());
        file.extend(u32::from(value).to_le_bytes());
    }
    file.extend([0; 4]);
    file.extend(pixels);
    file
}

/// 1成分が32ビットの浮動小数点の、2×1のグレースケール。
const FLOAT_TAGS: [[u16; 4]; 6] = [
    [256, 3, 1, 2],
    [257, 3, 1, 1],
    [258, 3, 1, 32],
    [262, 3, 1, 1],
    [277, 3, 1, 1],
    [339, 3, 1, 3],
];

#[test]
fn 組み込みの処理が対応しないtiffをosの画像コーデックで読む() {
    let _lock = common::lock();
    let dx = dx();
    let file = tiff_file(
        &FLOAT_TAGS,
        &[0.0_f32.to_le_bytes(), 1.0_f32.to_le_bytes()].concat(),
    );
    let image = dx.create_base_image_to_mem(&file, &DEFAULT).unwrap();
    assert_eq!(pixels(&image), [0xff00_0000, 0xffff_ffff]);
}

#[test]
fn どちらの処理も対応しないtiffでは組み込みの処理のエラーを返す() {
    let _lock = common::lock();
    let dx = dx();
    let file = tiff_file(&FLOAT_TAGS, &[0; 8]);
    assert_eq!(dx.image_size_mem(&file), Ok((2, 1)));
    let mut unknown = FLOAT_TAGS;
    unknown[3][3] = 12345;
    let file = tiff_file(&unknown, &[0; 8]);
    for error in [
        image_file_error(dx.create_base_image_to_mem(&file, &DEFAULT)),
        image_file_error(dx.image_size_mem(&file)),
    ] {
        assert!(
            matches!(error, ImageFileError::Unsupported { format: "TIFF", .. }),
            "{error:?}"
        );
    }
}

#[test]
fn 壊れたファイルをosの画像コーデックで読まない() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let image = BaseImage::new(40, 30, ColorData::RGB8).unwrap();
    let path = dir.0.join("a.png");
    dx.save_base_image_to_png(&path, &image, 6).unwrap();
    let file = fs::read(&path).unwrap();
    let error = image_file_error(dx.create_base_image_to_mem(&file[..file.len() - 1], &DEFAULT));
    assert_eq!(error, ImageFileError::Truncated { format: "PNG" });
}

/// 2×2の、色とアルファが異なる画像。
fn small_image() -> BaseImage {
    let data = vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 0, 13, 14, 15, 255];
    BaseImage::from_raw(2, 2, ColorData::ARGB8, 8, data).unwrap()
}

#[test]
fn pngに保存する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let image = small_image();
    let path = dir.write("絵.png", [0; 1000]);
    for level in [0, 9] {
        dx.save_base_image_to_png(&path, &image, level).unwrap();
        let file = fs::read(&path).unwrap();
        assert!(file.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(file.ends_with(b"IEND\xae\x42\x60\x82"));
        let loaded = dx.create_base_image_to_file(&path, &DEFAULT).unwrap();
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            assert_eq!(loaded.get_pixel(x, y), image.get_pixel(x, y));
        }
    }
    let large = BaseImage::new(100, 100, ColorData::RGB8).unwrap();
    let size = |level| {
        dx.save_base_image_to_png(&path, &large, level).unwrap();
        fs::metadata(&path).unwrap().len()
    };
    assert!(size(0) > 30000);
    assert!(size(1) < 1000);

    let before = fs::read(&path).unwrap();
    let result = dx.save_base_image_to_png(&path, &image, 10);
    assert_invalid_argument(result, "compression_level");
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[track_caller]
fn assert_invalid_argument(result: Result<(), Error>, expected: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, expected),
        result => panic!("引数のエラーではありません: {result:?}"),
    }
}

#[test]
fn jpegに保存する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let color = [40, 120, 200, 0].repeat(17 * 9);
    let image = BaseImage::from_raw(17, 9, ColorData::ARGB8, 68, color).unwrap();
    let path = dir.write("絵.jpg", [0; 5000]);
    for (sampling, factor) in [
        (JpegSampling::Sample1x1, 0x11),
        (JpegSampling::Sample2x1, 0x21),
        (JpegSampling::Sample2x2, 0x22),
    ] {
        dx.save_base_image_to_jpeg(&path, &image, 100, sampling)
            .unwrap();
        let file = fs::read(&path).unwrap();
        assert!(file.starts_with(&[0xff, 0xd8]) && file.ends_with(&[0xff, 0xd9]));
        let frame = file.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        assert_eq!(file[frame + 11], factor);
        let loaded = dx.create_base_image_to_file(&path, &DEFAULT).unwrap();
        assert_eq!((loaded.width(), loaded.height()), (17, 9));
        for pixel in pixels(&loaded) {
            for (actual, expected) in pixel.to_be_bytes().into_iter().zip([255, 200, 120, 40]) {
                // Y、Cb、Crの丸めの誤差。
                assert!(actual.abs_diff(expected) <= 2, "{pixel:08x}");
            }
        }
    }
    // 画質1の、輝度の量子化表の先頭の値は、16 * 50 = 800を255に収めたものになる。0は1と同じ。
    let save = |quality| {
        dx.save_base_image_to_jpeg(&path, &image, quality, JpegSampling::default())
            .unwrap();
        fs::read(&path).unwrap()
    };
    let lowest = save(1);
    let table = lowest.windows(2).position(|w| w == [0xff, 0xdb]).unwrap();
    assert_eq!(lowest[table + 5], 255);
    assert_eq!(save(0), lowest);

    let result = dx.save_base_image_to_jpeg(&path, &image, 101, JpegSampling::default());
    assert_invalid_argument(result, "quality");
    assert_eq!(fs::read(&path).unwrap(), lowest);
}

#[test]
fn exif情報を読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = dx();
    let path = dir.0.join("絵.jpg");
    dx.save_base_image_to_jpeg(&path, &small_image(), 90, JpegSampling::default())
        .unwrap();
    assert_eq!(dx.read_jpeg_exif(&path), Ok(None));
    let mut file = fs::read(&path).unwrap();
    // 長さは、自身の2バイトを含む。
    let exif = b"Exif\0\0MM\0\x2a";
    let segment = [&[0xff, 0xe1, 0, 12][..], exif].concat();
    file.splice(2..2, segment);
    let path = dir.write("exif.jpg", &file);
    assert_eq!(dx.read_jpeg_exif(&path), Ok(Some(exif.to_vec())));

    let none = dir.0.join("none");
    assert_not_found(dx.read_jpeg_exif(&none), &none);
    let path = dir.write("a", "text");
    let error = image_file_error(dx.read_jpeg_exif(&path));
    assert_eq!(error, ImageFileError::UnknownFormat);
    let path = dir.write("b", &file[..10]);
    let error = image_file_error(dx.read_jpeg_exif(&path));
    assert_eq!(error, ImageFileError::Truncated { format: "JPEG" });
}
