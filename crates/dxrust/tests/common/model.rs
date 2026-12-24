//! モデルの描画の試験で使う、頂点と行列を手で計算できる大きさのモデル。

#![allow(dead_code, reason = "試験の実行ファイルごとに、使う関数が異なるため")]

use std::{collections::HashMap, path::Path};

use dxrust::{ColorData, Dx, LoadModelOptions, Model, SaveMv1Options, Vector, VectorD};
use dxrust_core::{dxa_decode, dxa_encode, math::RotationOrder};
use dxrust_model::{
    AddressMode,
    Anim,
    AnimKeySet,
    AnimKeys,
    AnimSet,
    AnimTarget,
    AnimTimes,
    BoneWeight,
    FilterMode,
    LayerBlendType,
    Material,
    MaterialLayer,
    SkinBone,
    SourceCorner,
    SourceFace,
    SourceFrame,
    SourceMesh,
    SourceModel,
    SourcePosition,
    Texture,
    save_mv1,
};

use super::{
    TempDir,
    graph::{Rgba, base_image},
    scene::FACING,
};

pub fn f(VectorD { x, y, z }: VectorD) -> Vector {
    Vector::new(x as f32, y as f32, z as f32)
}

/// 精度を下げずに保存する設定。
fn lossless() -> SaveMv1Options {
    SaveMv1Options {
        normal_8bit: false,
        position_16bit: false,
        anim_16bit: false,
        ..Default::default()
    }
}

/// `source`のモデルを、MV1を経由して作る。`images`は、テクスチャのファイルの名前と、画素の形式と、幅と、画素。
#[track_caller]
pub fn load_with_images(
    dx: &Dx,
    source: SourceModel,
    images: &[(&str, ColorData, u32, &[Rgba])],
) -> Model {
    let options = LoadModelOptions::default();
    let file_image = save_mv1(&source.build(&options).unwrap(), None, &lossless()).unwrap();
    load_file_image(dx, &file_image, images)
}

/// `load_with_images`と同じモデルを、接線と従法線を記録していないファイルから作る。
///
/// `source`のモデルは、1つのフレームと、1つの法線だけを持つこと。
#[track_caller]
pub fn load_without_tangents(
    dx: &Dx,
    source: SourceModel,
    images: &[(&str, ColorData, u32, &[Rgba])],
) -> Model {
    let model = source.build(&LoadModelOptions::default()).unwrap();
    assert_eq!(model.frames().len(), 1);
    assert_eq!(model.frames()[0].normals.len(), 1);
    let file_image = save_mv1(&model, None, &lossless()).unwrap();
    // 先頭の4バイトのほかは、圧縮してある。位置は、`DxModelFile.h`の構造体の定義による。
    let mut data = file_image[..4].to_vec();
    data.extend(dxa_decode(&file_image[4..]).unwrap());
    // `MV1MODEL_FILEHEADER_F1::Frame`と、`MV1_FRAME_F1::VertFlag`。
    let frame = u32::from_le_bytes(data[36..40].try_into().unwrap()) as usize;
    let flag = &mut data[frame + 176..][..2];
    // 接線を持つことを表す値を外すと、法線の値だけを読み、後に続く接線と従法線は読まない。
    assert_eq!(flag[0] & 0x40, 0x40);
    flag[0] &= !0x40;
    let mut file_image = data[..4].to_vec();
    file_image.extend(dxa_encode(&data[4..]).unwrap());
    load_file_image(dx, &file_image, images)
}

#[track_caller]
fn load_file_image(
    dx: &Dx,
    file_image: &[u8],
    images: &[(&str, ColorData, u32, &[Rgba])],
) -> Model {
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    let files: HashMap<_, _> = images
        .iter()
        .map(|&(name, color_data, width, pixels)| {
            dx.save_base_image_to_dds(&path, &base_image(color_data, width, pixels))
                .unwrap();
            (name, std::fs::read(&path).unwrap())
        })
        .collect();
    let options = LoadModelOptions::default();
    let read = |name: &Path| files.get(name.to_str().unwrap()).cloned();
    dx.load_model_from_mem(file_image, read, &options).unwrap()
}

#[track_caller]
pub fn load(dx: &Dx, source: SourceModel) -> Model {
    load_with_images(dx, source, &[])
}

/// `materials`を使う、1つのフレームのモデル。
pub fn source(meshes: Vec<SourceMesh>, materials: Vec<Material>) -> SourceModel {
    SourceModel {
        frames: vec![SourceFrame {
            meshes,
            ..Default::default()
        }],
        materials,
        ..Default::default()
    }
}

/// `material`番目の材質の、1つの凸多角形。`points`は、表から見て時計回りに並べる。法線は`FACING`。
pub fn polygon(material: usize, points: &[VectorD]) -> SourceMesh {
    SourceMesh {
        positions: points.iter().map(|&point| f(point).into()).collect(),
        normals: vec![f(FACING)],
        faces: vec![SourceFace {
            material,
            corners: (0..points.len())
                .map(|position| SourceCorner {
                    position,
                    ..Default::default()
                })
                .collect(),
        }],
        ..Default::default()
    }
}

/// `polygon`に、テクスチャの座標を付けたもの。
pub fn textured_polygon(material: usize, points: &[(VectorD, [f32; 2])]) -> SourceMesh {
    let positions: Vec<_> = points.iter().map(|&(position, _)| position).collect();
    let mut mesh = polygon(material, &positions);
    mesh.uv_sets = vec![points.iter().map(|&(_, uv)| uv).collect()];
    for (index, corner) in mesh.faces[0].corners.iter_mut().enumerate() {
        corner.uvs = vec![index];
    }
    mesh
}

/// 頂点に、`(ボーンの番号, 強さ)`を順に設定する。
pub fn set_weights(mesh: &mut SourceMesh, weights: &[&[(usize, f32)]]) {
    assert_eq!(mesh.positions.len(), weights.len());
    for (position, weights) in mesh.positions.iter_mut().zip(weights) {
        position.weights = weights
            .iter()
            .map(|&(bone, weight)| BoneWeight { bone, weight })
            .collect();
    }
}

/// 時刻が0から1ずつ増えるキー。
pub fn key_set(target: AnimTarget, keys: AnimKeys) -> AnimKeySet {
    AnimKeySet {
        target,
        times: AnimTimes::Unit {
            start: 0.0,
            unit: 1.0,
        },
        keys,
    }
}

/// `(フレームの番号, キー)`を持つ、全体の時間が`max_time`のアニメーション。
pub fn anim_set(name: &str, max_time: f32, anims: Vec<(usize, Vec<AnimKeySet>)>) -> AnimSet {
    let anims = anims.into_iter().map(|(frame, key_sets)| Anim {
        frame,
        max_time,
        rotate_order: RotationOrder::Xyz,
        key_sets,
    });
    AnimSet {
        name: name.to_owned(),
        max_time,
        anims: anims.collect(),
        ..Default::default()
    }
}

pub fn bone(frame: usize, model_local_matrix: dxrust::Matrix) -> SkinBone {
    SkinBone {
        frame,
        model_local_matrix,
    }
}

/// `file`を画像とするテクスチャ。補間も繰り返しもしない。
pub fn texture(file: &str) -> Texture {
    Texture {
        name: file.to_owned(),
        color_file_path: Some(file.to_owned()),
        alpha_file_path: None,
        bump_image_next_pixel_length: None,
        address_mode_u: AddressMode::Clamp,
        address_mode_v: AddressMode::Clamp,
        filter_mode: FilterMode::Nearest,
        reverse: false,
        bmp32_all_zero_alpha_to_xrgb8: false,
        scale: [1.0, 1.0],
    }
}

/// `texture`番目のテクスチャの層。
pub fn layer(texture: usize) -> MaterialLayer {
    MaterialLayer {
        texture: Some(texture),
        blend_type: LayerBlendType::Translucent,
    }
}

/// 頂点の位置だけを変える。
pub fn map_positions(mesh: &mut SourceMesh, map: impl Fn(Vector) -> Vector) {
    for SourcePosition { position, .. } in &mut mesh.positions {
        *position = map(*position);
    }
}
