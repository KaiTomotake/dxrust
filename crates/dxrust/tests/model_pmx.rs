//! PMXのモデルの読み込みの試験。
//!
//! ファイルの内容は、形式の仕様から組み立てる。内容の読み方の試験は、`dxrust-model`にある。
//! VMDファイルの探し方の試験は、`model_pmd.rs`にある。

#![cfg(windows)]

mod common;
#[path = "../../dxrust-model/tests/common/mmd.rs"]
mod mmd;
#[path = "../../dxrust-model/tests/common/pmx.rs"]
mod pmx;

use std::{fs, path::Path};

use common::{
    TempDir,
    graph::{base_image, rgba},
};
use dxrust::{
    ColorData,
    Error,
    LoadModelOptions,
    ModelError,
    Vector,
    testing::{model_data, model_textures, read_back_graph_surface},
};
use mmd::{Vmd, VmdBone};
use pmx::{Pmx, PmxAppend, PmxBone, PmxMaterial, PmxToon, PmxVertex};

/// 「腕」の移動を、半分だけ「袖」に加えるモデル。
fn pmx() -> Pmx {
    let bone = |name, position| PmxBone {
        names: [name, ""],
        position,
        ..Default::default()
    };
    Pmx {
        bones: vec![
            bone("腕", Vector::new(1.0, 2.0, 3.0)),
            PmxBone {
                append: Some(PmxAppend {
                    source: 0,
                    ratio: 0.5,
                    rotates: false,
                    translates: true,
                }),
                ..bone("袖", Vector::new(4.0, 5.0, 6.0))
            },
        ],
        ..Default::default()
    }
}

/// 「腕」を、8コマで8だけX軸の方向に動かす。
fn vmd() -> Vec<u8> {
    let key = |frame, x| VmdBone {
        name: "腕",
        frame,
        position: Vector::new(x, 0.0, 0.0),
        ..Default::default()
    };
    Vmd {
        bones: vec![key(0, 0.0), key(8, 8.0)],
        ..Default::default()
    }
    .bytes()
}

#[test]
fn 一緒に置いたvmdの動きと付与を再生する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    // 形式は、拡張子ではなく内容で決める。
    let path = dir.write("人形.pmd", pmx().bytes());
    dir.write("人形000.vmd", vmd());
    let from_file = dx.load_model(&path).unwrap();
    assert_eq!(model_data(&dx, &from_file).unwrap().name(), "人形");
    let from_mem = dx
        .load_model_from_mem(
            &pmx().bytes(),
            |name| (name == Path::new("000.vmd")).then(vmd),
            &LoadModelOptions::default(),
        )
        .unwrap();
    for model in [from_file, from_mem] {
        let anim = dx.attach_model_anim(&model, 0, None, false).unwrap();
        dx.set_model_attached_anim_time(&model, anim, 4.0).unwrap();
        let position = |frame| {
            let position = dx.model_frame_position(&model, frame).unwrap();
            [position.x, position.y, position.z]
        };
        assert_eq!(position(1), [5.0, 2.0, 3.0]);
        assert_eq!(position(2), [6.0, 5.0, 6.0]);
    }
}

#[test]
fn 壊れたファイルはエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let mut bytes = pmx().bytes();
    // バージョン2.1。
    bytes[4..8].copy_from_slice(&2.1_f32.to_le_bytes());
    let unsupported = dir.write("a.pmx", &bytes);
    let truncated = dir.write("b.pmx", &pmx().bytes()[..50]);
    for (path, expected) in [
        (
            unsupported,
            ModelError::Unsupported {
                reason: "バージョンが2.0でないPMXファイル",
            },
        ),
        (
            truncated,
            ModelError::Corrupted {
                reason: "データの途中で終わっています",
            },
        ),
    ] {
        match dx.load_model(path) {
            Err(Error::Model(error)) => assert_eq!(error, expected),
            result => panic!("{:?}", result.err()),
        }
    }
}

#[test]
fn フォルダーの中の画像と共通のトゥーンの画像を読み込む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let red = [255, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let image = base_image(ColorData::XRGB8, 1, &[red, green]);
    fs::create_dir(dir.0.join("tex")).unwrap();
    // 画像の形式は、内容で決まる。
    for name in ["tex/模様.png", "toon03.bmp"] {
        dx.save_base_image_to_dds(dir.0.join(name), &image).unwrap();
    }
    let path = dir.write(
        "a.pmx",
        Pmx {
            vertices: vec![PmxVertex::default(); 3],
            indices: vec![0, 1, 2],
            textures: vec!["tex\\模様.png"],
            materials: vec![PmxMaterial {
                texture: 0,
                toon: PmxToon::Shared(2),
                ..Default::default()
            }],
            ..pmx()
        }
        .bytes(),
    );
    let model = dx.load_model(path).unwrap();
    let names: Vec<_> = (model_data(&dx, &model).unwrap().textures().iter())
        .map(|texture| texture.name.clone())
        .collect();
    assert_eq!(names, ["toon03.bmp", "tex\\模様.png"]);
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
