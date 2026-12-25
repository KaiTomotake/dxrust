//! PMDとVMDのモデルの読み込みと、一緒に使うVMDファイルを探す処理の試験。
//!
//! ファイルの内容は、形式の仕様から組み立てる。内容の読み方の試験は、`dxrust-model`にある。

#![cfg(windows)]

mod common;
#[path = "../../dxrust-model/tests/common/mmd.rs"]
mod mmd;

use std::{
    collections::HashMap,
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::Arc,
};

use common::{
    TempDir,
    graph::{base_image, rgba},
};
use dxrust::{
    ColorData,
    CoreError,
    Dx,
    Error,
    FileError,
    FindIterator,
    LoadModelOptions,
    Model,
    ModelError,
    Stream,
    StreamFunction,
    Vector,
    testing::{model_data, model_textures, read_back_graph_surface},
};
use mmd::{NO_PARENT, Pmd, PmdBone, PmdEnd, PmdMaterial, PmdVertex, Vmd, VmdBone, VmdCamera};

const NOT_VMD: ModelError = ModelError::Corrupted {
    reason: "アニメーションのファイルが、VMDの形式ではありません",
};

fn defaults() -> LoadModelOptions {
    LoadModelOptions::default()
}

fn pmd() -> Vec<u8> {
    Pmd {
        bones: vec![PmdBone {
            name: "腕",
            parent: NO_PARENT,
            position: Vector::new(1.0, 2.0, 3.0),
        }],
        ..Default::default()
    }
    .bytes()
}

/// 長さが`frame`の動き。どのファイルを読んだかを、長さで見分ける。
fn vmd(frame: u32) -> Vec<u8> {
    let key = |frame, x| VmdBone {
        name: "腕",
        frame,
        position: Vector::new(x, 0.0, 0.0),
        ..Default::default()
    };
    Vmd {
        bones: vec![key(0, 0.0), key(frame, 4.0)],
        ..Default::default()
    }
    .bytes()
}

/// アニメーションの長さと、繰り返すか。
fn motions(dx: &Dx, model: &Model) -> Vec<(u32, bool)> {
    (model_data(dx, model).unwrap().anim_sets().iter())
        .map(|set| (set.max_time as u32, set.is_loop))
        .collect()
}

#[track_caller]
fn assert_model_error(result: Result<Model, Error>, expected: &ModelError) {
    match result {
        Err(Error::Model(error)) => assert_eq!(error, *expected),
        result => panic!("{:?}", result.err()),
    }
}

/// ファイルを開けないエラーの、ファイルのパス。
#[track_caller]
fn not_found_path(result: Result<Model, Error>) -> PathBuf {
    match result {
        Err(Error::Core(CoreError::File(FileError::Open { path, .. }))) => path,
        result => panic!("{:?}", result.err()),
    }
}

#[test]
fn 番号の付いたvmdを順に読む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let path = dir.write("人形.pmd", pmd());
    let load = || motions(&dx, &dx.load_model(&path).unwrap());
    assert_eq!(load(), []);
    for (name, frame) in [
        ("人形000.vmd", 10),
        ("人形001L.vmd", 11),
        ("人形002NP.vmd", 12),
        ("人形003NPL.VMD", 13),
        // 004番がないので読まない。
        ("人形005.vmd", 15),
        // 別の名前のファイル。
        ("人形.vmd", 16),
        ("人004.vmd", 17),
        ("大人形004.vmd", 18),
        ("人形04.vmd", 19),
        ("人形004.txt", 20),
    ] {
        dir.write(name, vmd(frame));
    }
    // フォルダーは、名前が合っても使わない。
    fs::create_dir(dir.0.join("人形004.vmd")).unwrap();
    let expected = [(10, false), (11, true), (12, false), (13, true)];
    assert_eq!(load(), expected);
    // 同じ番号のファイルは、名前の順で最初のものを使う。
    dir.write("人形001.vmd", vmd(21));
    assert_eq!(load(), [(10, false), (21, false), (12, false), (13, true)]);
    fs::remove_file(dir.0.join("人形000.vmd")).unwrap();
    assert_eq!(load(), []);
}

#[test]
fn 名前にピリオドを含むモデルと多くのvmdを読む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let path = dir.write("人形.v2.pmd", pmd());
    for number in 0..12 {
        dir.write(&format!("人形.v2{number:03}.vmd"), vmd(number + 1));
    }
    // 最後の拡張子だけを除いた名前で探す。
    dir.write("人形000.vmd", vmd(50));
    let model = dx.load_model(&path).unwrap();
    assert_eq!(model_data(&dx, &model).unwrap().name(), "人形.v2");
    let expected: Vec<_> = (1..=12).map(|frame| (frame, false)).collect();
    assert_eq!(motions(&dx, &model), expected);
}

#[test]
fn 読み込んだ動きを再生する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let path = dir.write("a.pmd", pmd());
    dir.write("a000.vmd", vmd(8));
    let model = dx.load_model(path).unwrap();
    assert_eq!(dx.model_anim_name(&model, 0).unwrap(), "Anim000");
    let anim = dx.attach_model_anim(&model, 0, None, false).unwrap();
    dx.set_model_attached_anim_time(&model, anim, 2.0).unwrap();
    let position = dx.model_frame_position(&model, 1).unwrap();
    assert_eq!((position.x, position.y, position.z), (2.0, 2.0, 3.0));
}

#[test]
fn 指定したvmdをモデルの名前のものより先に読む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let other = TempDir::new();
    let path = dir.write("a.pmd", pmd());
    dir.write("a000.vmd", vmd(10));
    dir.write("a001L.vmd", vmd(11));
    let options = LoadModelOptions {
        anim_file_path: Some(other.0.join("踊り.vmd")),
        ..defaults()
    };
    let load = || dx.load_model_with_options(&path, &options);
    // 番号の付いたファイルも、指定した名前のファイルもない。
    assert_eq!(not_found_path(load()), other.0.join("踊り.vmd"));
    other.write("踊り.vmd", vmd(20));
    let expected = [(20, false), (10, false), (11, true)];
    assert_eq!(motions(&dx, &load().unwrap()), expected);
    // 番号の付いたファイルがあれば、そちらだけを使う。
    other.write("踊り000L.vmd", vmd(21));
    other.write("踊り001.vmd", vmd(22));
    let expected = [(21, true), (22, false), (10, false), (11, true)];
    assert_eq!(motions(&dx, &load().unwrap()), expected);
    // アニメーションの名前の番号は、続けて付ける。
    let model = load().unwrap();
    let names: Vec<_> = (0..4)
        .map(|index| dx.model_anim_name(&model, index).unwrap())
        .collect();
    assert_eq!(names, ["Anim000", "Anim001", "Anim002", "Anim003"]);

    // メモリから読むときも、指定したファイルを先に読む。
    let model = dx.load_model_from_mem(
        &pmd(),
        |name| (name == Path::new("000.vmd")).then(|| vmd(30)),
        &options,
    );
    let expected = [(21, true), (22, false), (30, false)];
    assert_eq!(motions(&dx, &model.unwrap()), expected);
    let options = LoadModelOptions {
        anim_file_path: Some(other.0.join("ない.vmd")),
        ..defaults()
    };
    let result = dx.load_model_from_mem(&pmd(), |_| None, &options);
    assert_eq!(not_found_path(result), other.0.join("ない.vmd"));
}

#[test]
fn 壊れたvmdはエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let path = dir.write("a.pmd", pmd());
    dir.write("a000.vmd", b"abc");
    assert_model_error(dx.load_model(&path), &NOT_VMD);
    dir.write("a000.vmd", &vmd(3)[..60]);
    let truncated = ModelError::Corrupted {
        reason: "データの途中で終わっています",
    };
    assert_model_error(dx.load_model(&path), &truncated);
}

#[test]
fn 形式を内容で判定する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    // PMDでなければ、一緒に使うファイルを探さない。
    dir.write("a000.vmd", b"abc");
    let options = LoadModelOptions {
        anim_file_path: Some(dir.0.join("ない.vmd")),
        ..defaults()
    };
    let camera = Vmd {
        cameras: vec![VmdCamera::default()],
        ..Default::default()
    };
    let path = dir.write("a.pmd", camera.bytes());
    let model = dx.load_model_with_options(&path, &options).unwrap();
    assert_eq!(dx.model_frame_num(&model).unwrap(), 1);
    assert_eq!(dx.model_frame_name(&model, 0).unwrap(), "Camera000");
    assert_eq!(model_data(&dx, &model).unwrap().name(), "a");
    dir.write("a.pmd", b"abc");
    assert_model_error(
        dx.load_model_with_options(&path, &options),
        &ModelError::UnknownFormat,
    );
    // メモリの内容でも同じ。
    let load =
        |file_image: &[u8]| dx.load_model_from_mem(file_image, |_| panic!("呼ばない"), &options);
    assert_eq!(
        dx.model_frame_num(&load(&camera.bytes()).unwrap()).unwrap(),
        1
    );
    assert_model_error(load(b"abc"), &ModelError::UnknownFormat);
}

#[test]
fn メモリからvmdを読む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let files = HashMap::from([
        ("000.vmd", vmd(1)),
        ("001L.vmd", vmd(2)),
        ("001.vmd", vmd(3)),
        ("003.vmd", vmd(4)),
    ]);
    let mut names = Vec::new();
    let model = dx.load_model_from_mem(
        &pmd(),
        |name| {
            let name = name.to_str().unwrap();
            names.push(name.to_owned());
            files.get(name).cloned()
        },
        &defaults(),
    );
    assert_eq!(motions(&dx, &model.unwrap()), [(1, false), (2, true)]);
    assert_eq!(
        names,
        ["000L.vmd", "000.vmd", "001L.vmd", "002L.vmd", "002.vmd"]
    );
    assert_model_error(
        dx.load_model_from_mem(&pmd(), |_| Some(Vec::new()), &defaults()),
        &NOT_VMD,
    );
}

/// メモリにあるファイルを返す。検索には対応しない。
#[derive(Debug)]
struct Memory(HashMap<PathBuf, Vec<u8>>);

impl StreamFunction for Memory {
    fn open(&self, path: &Path) -> io::Result<Box<dyn Stream>> {
        match self.0.get(path) {
            Some(data) => Ok(Box::new(io::Cursor::new(data.clone()))),
            None => Err(ErrorKind::NotFound.into()),
        }
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        Err(ErrorKind::Unsupported.into())
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        Err(ErrorKind::Unsupported.into())
    }
}

#[test]
fn 検索できない読み込み方法ではログに記録して続ける() {
    let _lock = common::lock();
    let log = TempDir::new();
    let dx = common::builder()
        .out_application_log_valid_flag(true)
        .application_log_save_directory(&log.0)
        .init()
        .unwrap();
    dx.change_stream_function(Some(Arc::new(Memory(HashMap::from([
        ("data/a.pmd".into(), pmd()),
        ("data/a000.vmd".into(), vmd(1)),
        ("data/b.vmd".into(), vmd(2)),
    ])))));
    let model = dx.load_model("data/a.pmd").unwrap();
    assert_eq!(motions(&dx, &model), []);
    let text = fs::read(log.0.join("Log.txt")).unwrap();
    let text = String::from_utf8_lossy(&text);
    assert_eq!(
        text.matches("VMDファイルを検索できません: ").count(),
        1,
        "{text}"
    );
    assert!(text.contains("a000*.vmd"), "{text}");
    // パスを指定すれば読める。
    let options = LoadModelOptions {
        anim_file_path: Some("data/b.vmd".into()),
        ..defaults()
    };
    let model = dx.load_model_with_options("data/a.pmd", &options).unwrap();
    assert_eq!(motions(&dx, &model), [(2, false)]);
}

#[test]
fn テクスチャとトゥーンの画像を読み込む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let red = [255, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let image = base_image(ColorData::XRGB8, 1, &[red, green]);
    for name in ["模様.png", "t.png"] {
        dx.save_base_image_to_dds(dir.0.join(name), &image).unwrap();
    }
    let mut toons = [""; 10];
    toons[3] = "t.png";
    let path = dir.write(
        "a.pmd",
        Pmd {
            vertices: vec![PmdVertex::default(); 3],
            indices: vec![0, 1, 2],
            materials: vec![PmdMaterial {
                toon: 3,
                texture: "模様.png",
                ..Default::default()
            }],
            end: PmdEnd::Toons,
            toons,
            ..Default::default()
        }
        .bytes(),
    );
    let model = dx.load_model(path).unwrap();
    let names: Vec<_> = (model_data(&dx, &model).unwrap().textures().iter())
        .map(|texture| texture.name.clone())
        .collect();
    assert_eq!(names, ["t.png", "模様.png"]);
    let colors: Vec<_> = (model_textures(&dx, &model).unwrap().iter())
        .map(|graph| {
            let image = read_back_graph_surface(&dx, graph.as_ref().unwrap(), 0, 0).unwrap();
            assert_eq!((image.width(), image.height()), (1, 2));
            [0, 1].map(|y| rgba(image.get_pixel(0, y).unwrap()))
        })
        .collect();
    // トゥーンの画像だけを反転する。
    assert_eq!(colors, [[green, red], [red, green]]);
}
