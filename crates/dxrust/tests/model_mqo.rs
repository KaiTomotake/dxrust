//! MQOファイルとMQOZファイルの読み込みの試験。
//!
//! ファイルの内容は、形式の仕様から組み立てる。内容の読み方の試験は、`dxrust-model`にある。

#![cfg(windows)]

mod common;
#[path = "../../dxrust-model/tests/common/mqo.rs"]
mod mqo;

use std::{fs, path::Path};

use common::{
    TempDir,
    graph::{base_image, clear, rgba, screen},
    scene::{self, ortho, set_ortho_camera},
};
use dxrust::{
    ColorData,
    Dx,
    Error,
    LoadModelOptions,
    Model,
    ModelError,
    testing::{model_data, model_textures, read_back_graph_surface},
};
use mqo::{ZipFile, chunk, file, object, zip};

const BACK: [u8; 4] = [0, 0, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const YELLOW: [u8; 4] = [255, 255, 0, 255];

/// 画面の(8, 8)から(40, 32)までに映る、`material`の材質の長方形。`mirror`は、鏡面の指定。
fn board(material: &str, mirror: &str) -> Vec<u8> {
    let points = [(8.0, 8.0), (40.0, 8.0), (40.0, 32.0), (8.0, 32.0)].map(|(x, y)| {
        let point = ortho(x, y, 0.0);
        // ファイルの座標は、Z軸の向きが逆になる。
        format!("{} {} {}", point.x, point.y, -50.0 - point.z)
    });
    let body = format!(
        "translation 0 0 -50 {mirror} {}{}",
        chunk("vertex", &points.each_ref().map(|point| &**point)),
        chunk("face", &["4 V(0 1 2 3) M(0) UV(0 0 1 0 1 1 0 1)"])
    );
    file(&format!(
        "CodePage utf8\r\n{}{}",
        chunk("Material", &[material]),
        object("板", &body)
    ))
}

/// 青い画面に描いて、板の内側と、板を画面の中心で左右に映したときだけ内側になる所の色を返す。
#[track_caller]
fn draw(dx: &Dx, model: &Model) -> [[u8; 4]; 2] {
    clear(dx, BACK);
    dx.draw_model(model).unwrap();
    let image = screen(dx);
    [image.pixel(20, 20), image.pixel(44, 20)]
}

#[test]
fn mqoファイルを読み込んで描く() {
    let _lock = common::lock();
    let dx = scene::builder().init().unwrap();
    set_ortho_camera(&dx);
    let dir = TempDir::new();
    fs::create_dir(dir.0.join("tex")).unwrap();
    let image_path = dir.0.join("tex/模様.png");
    dx.save_base_image_to_dds(&image_path, &base_image(ColorData::XRGB8, 1, &[YELLOW]))
        .unwrap();
    let textured = board("\"m\" col(0 1 1 1) tex(\"tex\\模様.png\")", "");
    let red = "\"m\" col(1 0 0 1)";
    // 形式は、拡張子ではなく内容で決める。
    for (name, file, expected) in [
        ("赤.mv1", board(red, ""), [RED, BACK]),
        ("鏡.mqo", board(red, "mirror 1 mirror_axis 1"), [RED, RED]),
        // 材質の色と、画像の色を掛けた色になる。
        (
            "緑.mqoz",
            zip(&[ZipFile::new("a.mqo", &textured)], b""),
            [GREEN, BACK],
        ),
    ] {
        let model = dx.load_model(dir.write(name, file)).unwrap();
        let data = model_data(&dx, &model).unwrap();
        assert_eq!(data.name(), name.split_once('.').unwrap().0);
        assert_eq!(data.frames()[0].name, "板");
        assert_eq!(draw(&dx, &model), expected, "{name}");
    }

    let image = fs::read(image_path).unwrap();
    let model = dx
        .load_model_from_mem(
            &textured,
            |name| (name == Path::new("tex\\模様.png")).then(|| image.clone()),
            &LoadModelOptions::default(),
        )
        .unwrap();
    let textures = model_textures(&dx, &model).unwrap();
    let texture = read_back_graph_surface(&dx, textures[0].as_ref().unwrap(), 0, 0).unwrap();
    assert_eq!(rgba(texture.get_pixel(0, 0).unwrap()), YELLOW);
}

#[test]
fn 読み込めないファイルはエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    for (file, expected) in [
        (
            b"Metasequoia Document\r\nFormat Compress Ver 1.0\r\n".to_vec(),
            ModelError::Unsupported {
                reason: "テキスト形式でないMQOファイル",
            },
        ),
        (
            file("Object \"a\" { vertex 1 { 0 0 } }"),
            ModelError::Corrupted {
                reason: "数値か文字列があるはずの所に、ありません",
            },
        ),
        (
            zip(&[ZipFile::new("a.txt", b"text")], b""),
            ModelError::UnknownFormat,
        ),
    ] {
        match dx.load_model(dir.write("a.mqo", file)) {
            Err(Error::Model(error)) => assert_eq!(error, expected),
            result => panic!("{:?}", result.err()),
        }
    }
}
