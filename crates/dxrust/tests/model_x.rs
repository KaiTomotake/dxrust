//! Xファイルの読み込みと保存の試験。
//!
//! ファイルの内容は、形式の仕様から組み立てる。内容の読み方と書き方の試験は、`dxrust-model`にある。

#![cfg(windows)]

mod common;
#[path = "../../dxrust-model/tests/common/x.rs"]
mod x;

use std::{fs, io::ErrorKind, path::Path};

use common::{
    TempDir,
    graph::{base_image, clear, rgba, screen},
    scene::{self, ortho, set_ortho_camera},
};
use dxrust::{
    ColorData,
    ColorF,
    Dx,
    Error,
    LoadModelOptions,
    Model,
    ModelError,
    SaveMv1Type,
    SaveXOptions,
    testing::{model_data, model_textures, read_back_graph_surface},
};
use x::{
    Item,
    Object,
    animation,
    animation_key,
    binary,
    frame,
    ints,
    material,
    mesh,
    object,
    text,
    transform,
    translation,
};

const BACK: [u8; 4] = [0, 0, 255, 255];

/// 画面の(8, 8)から(40, 32)までに映る、`material`の材質の長方形を持つ「板」と、その子の「印」。
///
/// 「印」は、10の時刻に、X軸の方向へ5だけ動く。
fn board(name: &'static str, material: Object) -> Vec<Object> {
    let points = [(8.0, 8.0), (40.0, 8.0), (40.0, 32.0), (8.0, 32.0)]
        .map(|(x, y)| ortho(x, y, 0.0))
        .map(|point| [point.x, point.y, point.z]);
    let list = object(
        "MeshMaterialList",
        "",
        vec![ints(&[1, 1, 0]), Item::Reference(material.name)],
    );
    let uvs = object(
        "MeshTextureCoords",
        "",
        vec![
            ints(&[4]),
            x::floats(&[0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]),
        ],
    );
    vec![
        material,
        frame(
            name,
            vec![
                transform(translation(0.0, 0.0, 50.0)).into(),
                mesh("", &points, &[&[0, 1, 2, 3]], vec![list, uvs]).into(),
                frame("印", vec![]).into(),
            ],
        ),
        object(
            "AnimationSet",
            "動き",
            vec![
                animation(
                    "印",
                    vec![animation_key(
                        2,
                        &[(0, &[0.0, 0.0, 0.0]), (10, &[5.0, 0.0, 0.0])],
                    )],
                )
                .into(),
            ],
        ),
    ]
}

fn load(dx: &Dx, objects: &[Object]) -> Model {
    dx.load_model_from_mem(&text(objects), |_| None, &LoadModelOptions::default())
        .unwrap()
}

/// 青い画面に描いて、板の内側と外側の色を返す。
#[track_caller]
fn draw(dx: &Dx, model: &Model) -> [[u8; 4]; 2] {
    clear(dx, BACK);
    dx.draw_model(model).unwrap();
    let image = screen(dx);
    [image.pixel(20, 20), image.pixel(50, 20)]
}

#[test]
fn xファイルを読み込んで描く() {
    let _lock = common::lock();
    let dx = scene::builder().init().unwrap();
    set_ortho_camera(&dx);
    let dir = TempDir::new();
    fs::create_dir(dir.0.join("tex")).unwrap();
    let green = [0, 255, 0, 255];
    dx.save_base_image_to_dds(
        dir.0.join("tex/模様.png"),
        &base_image(ColorData::XRGB8, 1, &[green]),
    )
    .unwrap();
    let red = [1.0, 0.0, 0.0, 1.0];
    let white = [1.0, 1.0, 1.0, 1.0];
    let textured = board("板", material("m", white, Some("tex\\模様.png")));
    // 形式は、拡張子ではなく内容で決める。
    for (name, file, color) in [
        (
            "赤.mv1",
            text(&board("板", material("m", red, None))),
            [255, 0, 0, 255],
        ),
        ("緑.x", binary(&textured, 32), green),
    ] {
        let model = dx.load_model(dir.write(name, file)).unwrap();
        let data = model_data(&dx, &model).unwrap();
        assert_eq!(data.name(), name.split_once('.').unwrap().0);
        assert_eq!(draw(&dx, &model), [color, BACK], "{name}");
    }

    let image = fs::read(dir.0.join("tex/模様.png")).unwrap();
    let model = dx
        .load_model_from_mem(
            &text(&textured),
            |name| (name == Path::new("tex\\模様.png")).then(|| image.clone()),
            &LoadModelOptions::default(),
        )
        .unwrap();
    let textures = model_textures(&dx, &model).unwrap();
    let texture = read_back_graph_surface(&dx, textures[0].as_ref().unwrap(), 0, 0).unwrap();
    assert_eq!(rgba(texture.get_pixel(0, 0).unwrap()), green);

    let anim = dx.attach_model_anim(&model, 0, None, false).unwrap();
    dx.set_model_attached_anim_time(&model, anim, 4.0).unwrap();
    assert_eq!(dx.model_frame_position(&model, 1).unwrap().x, 2.0);
}

#[test]
fn 壊れたファイルはエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let unsupported = dir.write("a.x", b"xof 0303tzip0032");
    let truncated = dir.write("b.x", b"xof 0303txt 0032 Frame a {");
    for (path, expected) in [
        (
            unsupported,
            ModelError::Unsupported {
                reason: "テキスト形式とバイナリ形式のどちらでもないXファイル",
            },
        ),
        (
            truncated,
            ModelError::Corrupted {
                reason: "オブジェクトの途中で終わっています",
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
fn xファイルに保存する() {
    let _lock = common::lock();
    let dx = scene::builder().init().unwrap();
    set_ortho_camera(&dx);
    let dir = TempDir::new();
    let options = SaveXOptions::default();
    let image = base_image(ColorData::XRGB8, 1, &[[255, 255, 0, 255]]);
    dx.save_base_image_to_dds(dir.0.join("絵.png"), &image)
        .unwrap();
    let file = text(&board(
        "板",
        material("m", [1.0, 0.0, 0.0, 1.0], Some("a.png")),
    ));
    let model = dx.load_model(dir.write("a.x", file)).unwrap();
    // 変えた材質とテクスチャを保存する。
    let color = ColorF::new(0.0, 1.0, 1.0, 1.0);
    dx.set_model_material_diffuse_color(&model, 0, color)
        .unwrap();
    dx.set_model_texture_color_file_path(&model, 0, Some("絵.png"))
        .unwrap();
    let path = dir.write("保存.x", "上書きする内容");
    dx.save_model_to_x_file(&model, &path, None, &options)
        .unwrap();
    assert!(fs::read(&path).unwrap().starts_with(b"xof 0303txt 0032\n"));
    let saved = dx.load_model(&path).unwrap();
    {
        let data = model_data(&dx, &saved).unwrap();
        assert_eq!(data.materials()[0].diffuse, color);
        assert_eq!(
            data.textures()[0].color_file_path.as_deref(),
            Some("絵.png")
        );
        assert_eq!(data.anim_sets()[0].name, "動き");
    }
    // 材質の色と、画像の色を掛けた色になる。
    assert_eq!(draw(&dx, &saved), [[0, 255, 0, 255], BACK]);

    let mesh_only = SaveXOptions {
        save_type: SaveMv1Type::Mesh,
        ..Default::default()
    };
    dx.save_model_to_x_file(&model, &path, None, &mesh_only)
        .unwrap();
    let saved = dx.load_model(&path).unwrap();
    assert!(model_data(&dx, &saved).unwrap().anim_sets().is_empty());

    // ほかのモデルのアニメーションを付ける。
    let other = load(&dx, &[frame("板", vec![frame("印", vec![]).into()])]);
    dx.save_model_to_x_file(&other, &path, Some(&model), &options)
        .unwrap();
    let saved = dx.load_model(&path).unwrap();
    assert_eq!(
        model_data(&dx, &saved).unwrap().anim_sets()[0].anims[0].frame,
        1
    );

    // 対応するフレームがなければ、ファイルを変えない。
    let before = fs::read(&path).unwrap();
    let other = load(&dx, &[frame("板", vec![frame("b", vec![]).into()])]);
    assert_eq!(
        dx.save_model_to_x_file(&other, &path, Some(&model), &options),
        Err(Error::Model(ModelError::AnimTargetNotFound {
            name: "印".to_owned()
        }))
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    // 名前を見なければ、並び順で対応する。
    let any_name = SaveXOptions {
        anim_name_check: false,
        ..Default::default()
    };
    dx.save_model_to_x_file(&other, &path, Some(&model), &any_name)
        .unwrap();

    let path = dir.0.join("ない").join("a.x");
    let Err(Error::Model(ModelError::Save {
        path: error_path,
        source,
    })) = dx.save_model_to_x_file(&model, &path, None, &options)
    else {
        panic!()
    };
    assert_eq!((error_path, source.kind()), (path, ErrorKind::NotFound));
}

#[test]
fn 別のdxのモデルは保存できない() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let options = SaveXOptions::default();
    let old = common::builder().init().unwrap();
    let old_model = load(&old, &[frame("a", vec![])]);
    drop(old);
    let dx = common::builder().init().unwrap();
    let model = load(&dx, &[frame("a", vec![])]);
    let path = dir.0.join("a.x");
    for (model, anim_model) in [(&old_model, None), (&model, Some(&old_model))] {
        assert_eq!(
            dx.save_model_to_x_file(model, &path, anim_model, &options),
            Err(Error::HandleOwnerMismatch)
        );
    }
    assert!(!path.exists());
}
