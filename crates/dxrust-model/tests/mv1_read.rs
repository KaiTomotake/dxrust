//! `DxModelFile.h`の定義から組み立てたMV1を読む試験です。

mod common;

use std::f32::consts::{PI, TAU};

use common::{
    HEADER,
    Image,
    pack,
    sample::{
        self,
        Sample,
        expected_anim_sets,
        expected_frames,
        expected_light,
        expected_materials,
        expected_meshes,
        expected_physics,
        expected_shapes,
        expected_textures,
        expected_triangle_lists,
        matrix,
        set_key,
        vector,
    },
};
use dxrust_core::{
    dxa_encode,
    math::{Quaternion, Vector},
};
use dxrust_model::*;

fn load(image: &Image) -> Result<ModelData, ModelError> {
    load_mv1(&image.finish(), "見本", &LoadModelOptions::default())
}

fn is_corrupted<T>(result: &Result<T, ModelError>) -> bool {
    matches!(result, Err(ModelError::Corrupted { .. }))
}

fn assert_near(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual}と{expected}"
    );
}

#[test]
fn 全ての項目を読む() {
    let model = sample::sample().load().unwrap();
    assert_eq!(model.name(), "見本");
    assert!(model.right_hand());
    assert!(model.material_number_order_draw());
    assert_eq!(model.materials(), expected_materials());
    assert_eq!(model.textures(), expected_textures());
    assert_eq!(model.lights(), [expected_light()]);
    assert_eq!(model.triangle_lists(), expected_triangle_lists());
    assert_eq!(model.shapes(), expected_shapes());
    assert_eq!(model.anim_sets(), expected_anim_sets());
    assert_eq!(model.physics(), Some(&expected_physics()));
    let bones = [(2, 0.0), (1, 100.0)].map(|(frame, start)| SkinBone {
        frame,
        model_local_matrix: matrix(start),
    });
    assert_eq!(model.skin_bones(), bones);

    // 割り算の順序による誤差だけを許す。
    let expected = expected_frames();
    assert_eq!(model.frames().len(), expected.len());
    for (actual, expected) in model.frames().iter().zip(expected) {
        for (actual, expected) in actual.bone_weights.iter().zip(&expected.bone_weights) {
            assert_eq!(actual.bone, expected.bone);
            assert_near(actual.weight, expected.weight, 1e-6);
        }
        let actual = Frame {
            bone_weights: expected.bone_weights.clone(),
            ..actual.clone()
        };
        assert_eq!(actual, expected);
    }
    for (actual, expected) in model.meshes().iter().zip(expected_meshes()) {
        for (actual, expected) in actual
            .uvs
            .iter()
            .flatten()
            .zip(expected.uvs.iter().flatten())
        {
            assert_near(*actual, *expected, 1e-6);
        }
        let actual = Mesh {
            uvs: expected.uvs.clone(),
            ..actual.clone()
        };
        assert_eq!(actual, expected);
    }
}

#[test]
fn 親子とメッシュの関係をたどる() {
    let model = sample::sample().load().unwrap();
    assert_eq!(model.top_frames().collect::<Vec<_>>(), [0, 4]);
    assert_eq!(model.children(0).collect::<Vec<_>>(), [1, 3]);
    assert_eq!(model.children(1).collect::<Vec<_>>(), [2]);
    assert_eq!(model.children(4).count(), 0);
    assert_eq!(model.meshes()[0].vertex_uvs(1).len(), 2);
    assert_near(model.meshes()[0].vertex_uvs(1)[1][1], 0.4, 1e-6);
    let body = &model.frames()[1];
    assert_eq!(body.max_bone_blend_num(), 2);
    assert_eq!(body.weights(&body.positions[1]).len(), 1);
    assert_eq!(body.weights(&body.positions[2]).len(), 0);
}

#[test]
fn 空のモデルを読む() {
    let model = load(&Image::new()).unwrap();
    assert_eq!(
        model,
        ModelData::default().clone_with_name("見本"),
        "名前以外は空になる"
    );
}

trait WithName {
    fn clone_with_name(self, name: &str) -> ModelData;
}

impl WithName for ModelData {
    fn clone_with_name(self, name: &str) -> ModelData {
        assert_eq!(self.name(), "");
        SourceModel {
            name: name.to_owned(),
            ..Default::default()
        }
        .build(&LoadModelOptions::default())
        .unwrap()
    }
}

#[test]
fn 識別子が違えば形式の誤りにする() {
    let options = LoadModelOptions::default();
    for data in [&b""[..], b"MV1", b"MV10\0\0\0\0", b"xof 0303txt 0032"] {
        assert_eq!(load_mv1(data, "", &options), Err(ModelError::UnknownFormat));
    }
    // 識別子だけが正しいもの。
    assert!(is_corrupted(&load_mv1(b"MV11", "", &options)));
    assert!(is_corrupted(&load_mv1(b"MV11abcdefghijkl", "", &options)));
}

#[test]
fn 文字列を文字コードに従って読む() {
    let mut sample = sample::sample();
    // Shift_JISの「足」。
    sample
        .image
        .set_string(sample.frames[0], "Name", &[0x91, 0xab]);
    sample.image.set(HEADER, "IsStringUTF8", 0_u8);
    let model = sample.load().unwrap();
    assert_eq!(model.frames()[0].name, "足");
    assert_eq!(model.frames()[3].name, "static");
    // 文字として読めない部分は、U+FFFDにする。
    let mut sample = sample::sample();
    sample
        .image
        .set_string(sample.frames[0], "Name", b"a\xffb\xe3\x81");
    let model = sample.load().unwrap();
    assert_eq!(model.frames()[0].name, "a\u{fffd}b\u{fffd}\u{fffd}");
    sample
        .image
        .set_string(sample.frames[0], "Name", &[0xff; 5000]);
    assert!(is_corrupted(&sample.load()));
    // 終わりの0がない文字列。
    let mut data = Image::new();
    let frame = data.alloc_list(HEADER, ["FrameNum", "Frame"], "MV1_FRAME_F1", 1)[0];
    let end = data.push(b"abc");
    data.set(frame, "Name", end);
    assert!(is_corrupted(&load_mv1(
        &pack(&data.data),
        "",
        &LoadModelOptions::default()
    )));
}

#[test]
fn 一覧の順に並んでいない構造体を読む() {
    // 2つ目のテクスチャを、ファイルの最後に移す。
    let mut sample = sample::sample();
    let i = &mut sample.image;
    let old = sample.textures[1];
    let new = i.alloc("MV1_TEXTURE_F1", 1)[0];
    let size = common::size_of("MV1_TEXTURE_F1");
    i.data
        .copy_within(old.offset..old.offset + size, new.offset);
    i.data[old.offset..old.offset + size].fill(0xff);
    i.point(sample.textures[0], "DimNext", new);
    i.point(sample.textures[2], "DimPrev", new);
    assert_eq!(sample.load().unwrap().textures(), expected_textures());
}

/// フレーム1つと、位置と法線のデータだけのモデル。
fn frame_only(flag: u16, max_blend: u16, nums: [u32; 2], data: &[u8]) -> Image {
    let mut image = Image::new();
    let frame = image.alloc_list(HEADER, ["FrameNum", "Frame"], "MV1_FRAME_F1", 1)[0];
    let bone_num = if flag & 8 == 0 { 300 } else { 0 };
    let bones = image.alloc_list(
        HEADER,
        ["SkinBoneNum", "SkinBone"],
        "MV1_SKIN_BONE_F1",
        bone_num,
    );
    let table: Vec<u8> = bones
        .iter()
        .flat_map(|bone| (bone.offset as u32).to_le_bytes())
        .collect();
    let table = image.push(&table);
    image.set(HEADER, "FrameUseSkinBoneNum", bone_num as u32);
    image.set(HEADER, "FrameUseSkinBone", table);
    image.set(frame, "UseSkinBoneNum", bone_num as u32);
    image.set(frame, "UseSkinBone", table);
    image.set(frame, "VertFlag", flag);
    image.set(frame, "MaxBoneBlendNum", max_blend);
    image.set(frame, "PositionNum", nums[0]);
    image.set(frame, "NormalNum", nums[1]);
    let data = image.push(data);
    image.set(frame, "PositionAndNormalData", data);
    image
}

#[test]
fn 法線の形式ごとに読む() {
    let position = bytes![vector(1.0)];
    let formats: [(u16, Vec<u8>, [f32; 9]); 3] = [
        (
            1,
            bytes![[127_i8, -127, 0, -128, 64, 1, 2, 3, 4]],
            [127, -127, 0, -128, 64, 1, 2, 3, 4].map(|n: i8| f32::from(n) / 127.0),
        ),
        (
            2,
            bytes![[32767_i16, -32767, 0, -32768, 1, 2, 3, 4, 5]],
            [32767, -32767, 0, -32768, 1, 2, 3, 4, 5].map(|n: i16| f32::from(n) / 32767.0),
        ),
        (
            3,
            bytes![[0.5_f32, 1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5, 8.5]],
            [0.5, 1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5, 8.5],
        ),
    ];
    for (normal_type, data, values) in formats {
        // 接線と従法線があれば3つ、なければ法線だけが並ぶ。
        for (flag, normal_num) in [(0x48, 1), (0x08, 3)] {
            let image = frame_only(
                normal_type | flag,
                0,
                [1, normal_num],
                &[&position[..], &data].concat(),
            );
            let model = load(&image).unwrap();
            let frame = &model.frames()[0];
            assert_eq!(frame.has_tangent_binormal, flag == 0x48);
            let actual: Vec<f32> = if flag == 0x48 {
                let Normal {
                    normal,
                    tangent,
                    binormal,
                } = frame.normals[0];
                [normal, tangent, binormal]
                    .iter()
                    .flat_map(|v| [v.x, v.y, v.z])
                    .collect()
            } else {
                frame
                    .normals
                    .iter()
                    .flat_map(|n| [n.normal.x, n.normal.y, n.normal.z])
                    .collect()
            };
            assert_eq!(actual, values);
        }
    }
}

/// `VertFlag`、`MaxBoneBlendNum`、位置の後のデータ、読み取る重み。
type WeightCase<'a> = (u16, u16, Vec<u8>, &'a [(usize, f32)]);

#[test]
fn 重みの形式ごとに読む() {
    let position = bytes![vector(1.0)];
    // 番号は299。重みが1つだけなら、1に満たなくてもそのまま使う。
    let cases: [WeightCase<'_>; 5] = [
        (0x0b, 0, vec![], &[]),
        (0x03, 1, bytes![7_u8, 51_u8], &[(7, 0.2)]),
        (0x23, 1, bytes![7_u8, 13107_u16], &[(7, 0.2)]),
        (
            0x13,
            2,
            bytes![299_u16, 51_u8, 3_u16, 102_u8],
            &[(299, 0.2), (3, 0.8)],
        ),
        (
            0x33,
            3,
            bytes![299_u16, 65535_u16, 65535_u16],
            &[(299, 1.0)],
        ),
    ];
    for (flag, max_blend, data, expected) in cases {
        let image = frame_only(flag, max_blend, [1, 0], &[&position[..], &data].concat());
        let model = load(&image).unwrap();
        let frame = &model.frames()[0];
        let weights = frame.weights(&frame.positions[0]);
        assert_eq!(weights.len(), expected.len(), "{flag:#x}");
        for (weight, &(bone, expected)) in weights.iter().zip(expected) {
            assert_eq!(weight.bone, bone);
            assert_near(weight.weight, expected, 1e-6);
        }
    }
    // 300番のボーンはない。254番は8ビットの番号として使える。
    for (flag, data, is_valid) in [
        (0x13, bytes![300_u16, 255_u8], false),
        (0x03, bytes![254_u8, 255_u8], true),
    ] {
        let image = frame_only(flag, 1, [1, 0], &[&position[..], &data].concat());
        assert_eq!(!is_corrupted(&load(&image)), is_valid);
    }
}

#[test]
fn 接線のないフレームだけで接線を作る() {
    let mut sample = sample::sample();
    let i = &mut sample.image;
    let frame = sample.frames[3];
    // 位置と法線だけを`f32`で記録し、接線は記録しない。
    i.set(frame, "VertFlag", 0x0b_u16);
    i.set(frame, "NormalNum", 1_u32);
    let data = i.push(&bytes![
        [0.0_f32, 0.0, 0.0],
        [0.0_f32, 2.0, 0.0],
        [2.0_f32, 0.0, 0.0],
        [0.0_f32, 0.6, -0.8]
    ]);
    i.set(frame, "PositionAndNormalData", data);
    let mesh = sample.meshes[2];
    // 位置の番号2、1、0と、テクスチャ座標。法線はすべて0番。
    let data = i.push(&bytes![
        [0_u32, 0],
        [2_u32, 1, 0],
        [[1.0_f32, 0.0], [0.0, 1.0], [0.0, 0.0]],
        0_u8,
    ]);
    i.set(mesh, "VertexData", data);
    let mut model = sample.load().unwrap();
    let frames = |model: &ModelData| -> Vec<_> {
        (model.frames().iter())
            .map(|frame| (frame.has_tangent_binormal, frame.normals.clone()))
            .collect()
    };
    let before = frames(&model);
    assert!(!before[3].0);
    assert!(model.make_missing_tangents());
    let after = frames(&model);
    let (has_tangent_binormal, normals) = &after[3];
    assert!(has_tangent_binormal);
    // 法線は変えず、uのX軸とvのY軸に沿う向きにする。
    assert_eq!(normals.len(), 1);
    assert_eq!(normals[0].normal, Vector::new(0.0, 0.6, -0.8));
    assert_eq!(normals[0].tangent, Vector::new(1.0, 0.0, 0.0));
    assert_eq!(normals[0].binormal, Vector::new(0.0, 1.0, 0.0));
    for index in 0..3 {
        let has_mesh = !model.frames()[index].meshes.is_empty();
        assert_eq!(after[index].0, before[index].0 || has_mesh);
        // 元からある接線は変えない。
        if before[index].0 {
            assert_eq!(after[index], before[index]);
        }
    }
    assert!(after.iter().take(3).any(|frame| !frame.0));
    assert!(before.iter().take(3).any(|frame| frame.0));
    // 2回目は、何も変えない。
    assert!(!model.make_missing_tangents());
    assert_eq!(frames(&model), after);
}

#[test]
fn 法線がなければ面から作る() {
    let mut sample = sample::sample();
    let i = &mut sample.image;
    let frame = sample.frames[3];
    // 位置だけを記録し、法線の種類をなしにする。
    i.set(frame, "VertFlag", 0x08_u16);
    i.set(frame, "NormalNum", 2_u32);
    let data = i.push(&bytes![
        [0.0_f32, 0.0, 0.0],
        [0.0_f32, 2.0, 0.0],
        [2.0_f32, 0.0, 0.0]
    ]);
    i.set(frame, "PositionAndNormalData", data);
    let mesh = sample.meshes[2];
    // 位置の番号2、1、0と、テクスチャ座標。
    let data = i.push(&bytes![
        [0_u32, 0],
        [2_u32, 1, 0],
        [[1.0_f32, 0.0], [0.0, 1.0], [0.0, 0.0]],
        0_u8,
    ]);
    i.set(mesh, "VertexData", data);
    let model = sample.load().unwrap();
    let frame = &model.frames()[3];
    assert!(frame.has_tangent_binormal);
    // 面は、頂点の2、1、0番、つまり位置の0、1、2番の順。外積の向きは(0, 0, -4)。
    let used = frame.normals[0];
    assert_eq!(used.normal, Vector::new(0.0, 0.0, -1.0));
    // uはx軸、vはy軸に沿う。
    assert_near(used.tangent.x, 1.0, 1e-6);
    assert_near(used.binormal.y, 1.0, 1e-6);
    // 値の記録がなく、どの頂点も使わない法線は残さない。
    assert_eq!(frame.normals.len(), 1);
    // 法線が記録されているほかのフレームは変えない。
    assert_eq!(model.frames()[1].normals, expected_frames()[1].normals);
}

/// 最初のキーを置き換えて読む。
fn load_key(key_type: u8, data_type: u8, flag: u16, data: &[u8]) -> Result<AnimKeySet, ModelError> {
    let mut sample = sample::sample();
    set_key(
        &mut sample.image,
        sample.key_sets[0],
        key_type,
        data_type,
        flag,
        data,
    );
    let model = sample.load()?;
    Ok(model.anim_sets()[0].anims[0].key_sets[0].clone())
}

#[test]
fn キーの対象を読む() {
    use AnimTarget::*;
    for (code, target) in [
        (0, Rotate),
        (1, RotateX),
        (2, RotateY),
        (3, RotateZ),
        (5, Scale),
        (6, ScaleX),
        (7, ScaleY),
        (8, ScaleZ),
        (10, Translate),
        (11, TranslateX),
        (12, TranslateY),
        (13, TranslateZ),
        (15, Matrix),
        (20, Other),
    ] {
        let key = load_key(5, code, 1, &bytes![0.5_f32]).unwrap();
        assert_eq!(key.target, target);
        assert_eq!(key.keys, AnimKeys::Linear(vec![0.5]));
    }
    assert!(is_corrupted(&load_key(5, 4, 1, &bytes![0.5_f32])));
    assert!(is_corrupted(&load_key(5, 21, 1, &bytes![0.5_f32])));
    // シェイプは2つなので、2番はない。
    assert!(is_corrupted(&load_key(5, 18, 1, &bytes![2_u16, 0.5_f32])));
    // DxLibが読まない種類。
    for (key_type, data_type) in [(5, 17), (3, 15), (4, 0), (6, 0), (8, 0)] {
        assert!(matches!(
            load_key(key_type, data_type, 1, &[0; 64]),
            Err(ModelError::Unsupported { .. })
        ));
    }
}

#[test]
fn キーの個数と時刻の形式ごとに読む() {
    let unit = |start, unit| AnimTimes::Unit { start, unit };
    let cases: [(u16, Vec<u8>, AnimTimes); 7] = [
        // 個数は8、16、32ビット。時刻は32ビット。
        (
            0x002,
            bytes![2_u8, [1.0_f32, 5.0]],
            AnimTimes::Keys(vec![1.0, 5.0]),
        ),
        (
            0x004,
            bytes![2_u16, [1.0_f32, 5.0]],
            AnimTimes::Keys(vec![1.0, 5.0]),
        ),
        (
            0x000,
            bytes![2_u32, [1.0_f32, 5.0]],
            AnimTimes::Keys(vec![1.0, 5.0]),
        ),
        // 一定の間隔。開始と間隔が、32ビットの小数か、16ビットの整数か、0。
        (0x00a, bytes![2_u8, 0.5_f32, 0.25_f32], unit(0.5, 0.25)),
        (0x05a, bytes![2_u8, 300_u16, 2_u16], unit(300.0, 2.0)),
        (0x02a, bytes![2_u8, 0.25_f32], unit(0.0, 0.25)),
        // 最小値が-10、刻みが0.5の、16ビットの時刻。
        (
            0x082,
            bytes![2_u8, 0x41_u8, 0x95_u8, [4_u16, 40]],
            AnimTimes::Keys(vec![-8.0, 10.0]),
        ),
    ];
    for (flag, data, times) in cases {
        let data = [data, bytes![[7.0_f32, 8.0]]].concat();
        let key = load_key(5, 11, flag, &data).unwrap();
        assert_eq!(key.times, times, "{flag:#x}");
        assert_eq!(key.keys, AnimKeys::Linear(vec![7.0, 8.0]), "{flag:#x}");
    }
    // 1つのキーでは、個数も時刻も記録されない。
    let key = load_key(5, 11, 0x001, &bytes![7.0_f32]).unwrap();
    assert_eq!(key.times, unit(0.0, 1.0));
    assert_eq!(key.time(0), Some(0.0));
    assert_eq!(key.time(1), None);
    let key = load_key(5, 11, 0x05a, &bytes![2_u8, 300_u16, 2_u16, [7.0_f32, 8.0]]).unwrap();
    assert_eq!(
        [key.time(0), key.time(1), key.time(2)],
        [Some(300.0), Some(302.0), None]
    );
}

#[test]
fn 値を16ビットで記録したキーを読む() {
    // 最小値-0.1、刻み0.02。
    let scaled = |values: &[u16]| {
        let mut data = bytes![0x61_u8, 0xa2_u8];
        values.iter().for_each(|&value| data.extend(bytes![value]));
        data
    };
    let value = |n: u16| f32::from(n) * 0.02 - 0.1;
    let assert_values = |actual: &[f32], expected: &[f32]| {
        assert_eq!(actual.len(), expected.len());
        for (actual, expected) in actual.iter().zip(expected) {
            assert_near(*actual, *expected, 1e-4);
        }
    };

    let AnimKeys::Linear(keys) = load_key(5, 11, 0x101, &scaled(&[50])).unwrap().keys else {
        panic!("種類が違う");
    };
    assert_values(&keys, &[value(50)]);
    let AnimKeys::Vector(keys) = load_key(1, 10, 0x101, &scaled(&[0, 100, 65535]))
        .unwrap()
        .keys
    else {
        panic!("種類が違う");
    };
    assert_values(
        &[keys[0].x, keys[0].y, keys[0].z],
        &[value(0), value(100), value(65535)],
    );
    for key_type in [0, 7] {
        let keys = load_key(key_type, 0, 0x101, &scaled(&[1, 2, 3, 4]))
            .unwrap()
            .keys;
        let (AnimKeys::QuaternionX(quaternions) | AnimKeys::QuaternionVmd(quaternions)) = &keys
        else {
            panic!("種類が違う");
        };
        assert_eq!(matches!(keys, AnimKeys::QuaternionVmd(_)), key_type == 7);
        let Quaternion { x, y, z, w } = quaternions[0];
        assert_values(&[x, y, z, w], &[value(1), value(2), value(3), value(4)]);
    }

    // 角度は、-πからπか、0から2πを等分する。
    for (flag, start) in [(0x301, -PI), (0x501, 0.0)] {
        let AnimKeys::Vector(keys) = load_key(1, 0, flag, &bytes![[0_u16, 13107, 65535]])
            .unwrap()
            .keys
        else {
            panic!("種類が違う");
        };
        assert_values(
            &[keys[0].x, keys[0].y, keys[0].z],
            &[start, start + TAU * 0.2, start + TAU],
        );
        // クォータニオンは角度ではない。
        assert!(is_corrupted(&load_key(0, 0, flag, &[0; 8])));
    }
    // 行列は16ビットにできない。10の16乗は表せない。
    assert!(load_key(2, 15, 0x101, &[0; 64]).is_err());
    assert!(is_corrupted(&load_key(
        5,
        11,
        0x101,
        &bytes![0x10_u8, 0x11_u8, 0_u16]
    )));
}

#[test]
fn 最小値と刻みの全ての指数を読む() {
    for exponent in 0..16_i32 {
        for (sign_bit, sign) in [(0, 1.0), (0x20, -1.0)] {
            for (value_bit, value_sign) in [(0, 1.0), (0x40, -1.0)] {
                let min = exponent as u8 | sign_bit | value_bit;
                let key = load_key(5, 11, 0x101, &bytes![min, 0_u8, 9_u16]).unwrap();
                let expected = value_sign * 10_f64.powf(f64::from(exponent) * sign);
                let AnimKeys::Linear(keys) = key.keys else {
                    panic!("種類が違う");
                };
                assert!((f64::from(keys[0]) / expected - 1.0).abs() < 1e-6);
            }
        }
    }
    for exponent in 0..8_i32 {
        for (sign_bit, sign) in [(0, 1), (0x80, -1)] {
            for mantissa in 0..16_u8 {
                let unit = (exponent as u8) << 4 | sign_bit | mantissa;
                let key = load_key(5, 11, 0x101, &bytes![0x80_u8, unit, 1_u16]).unwrap();
                let AnimKeys::Linear(keys) = key.keys else {
                    panic!("種類が違う");
                };
                let expected = f64::from(mantissa) * 10_f64.powi(exponent * sign);
                assert!((f64::from(keys[0]) - expected).abs() <= expected * 1e-6);
            }
        }
    }
}

#[test]
fn 面が使わない頂点の番号も確かめる() {
    let mut s = sample::sample();
    // 0番のメッシュの頂点を使うリストを空にして、2番の頂点の位置を、範囲の外にする。
    let at = s.image.u32(s.meshes[0], "VertexData") as usize;
    for list in &s.lists[..2] {
        s.image.set(*list, "IndexNum", 0_u16);
        s.image.set(*list, "VertexNum", 0_u16);
    }
    s.image.data[at + 2] = 4;
    // シェイプも同じ頂点を使うので、頂点を読むときのエラーであることを確かめる。
    let Err(ModelError::Corrupted { reason }) = load(&s.image) else {
        panic!("壊れた頂点を読みました");
    };
    assert_eq!(reason, "頂点の位置がありません");
}

#[test]
fn 壊れた番号と個数をエラーにする() {
    type Edit = fn(&mut Sample);
    let edits: &[(&str, Edit)] = &[
        ("フレームの個数", |s| {
            s.image.set(HEADER, "FrameNum", 6_u32)
        }),
        ("大きすぎるフレームの位置", |s| {
            s.image.set(HEADER, "Frame", 0xffff_fffd_u32)
        }),
        ("過大なフレームの個数", |s| {
            s.image.set(HEADER, "FrameNum", u32::MAX)
        }),
        ("フレームの番号", |s| {
            s.image.set(s.frames[1], "Index", 2_u32)
        }),
        ("フレームの親が構造体でない", |s| {
            s.image.set(s.frames[1], "Parent", 1_u32)
        }),
        ("フレームの親が自分", |s| {
            s.image.point(s.frames[1], "Parent", s.frames[1])
        }),
        ("フレームの親が後ろ", |s| {
            s.image.point(s.frames[1], "Parent", s.frames[2])
        }),
        ("親の直後に子孫が続かない", |s| {
            s.image.point(s.frames[4], "Parent", s.frames[1])
        }),
        ("回転の順序", |s| {
            s.image.set(s.frames[0], "RotateOrder", 6_u32)
        }),
        ("フレームのメッシュの個数", |s| {
            s.image.set(s.frames[1], "MeshNum", 3_u32)
        }),
        ("少ないメッシュの個数", |s| {
            s.image.set(s.frames[1], "MeshNum", 1_u32)
        }),
        ("メッシュの最初がない", |s| {
            s.image.set(s.frames[1], "Mesh", 0_u32)
        }),
        ("メッシュの所有者", |s| {
            s.image.point(s.meshes[0], "Container", s.frames[3])
        }),
        ("メッシュの所有者がない", |s| {
            s.image.set(s.meshes[0], "Container", 0_u32)
        }),
        ("メッシュの材質がない", |s| {
            s.image.set(s.meshes[0], "Material", 0_u32)
        }),
        ("メッシュの材質が別の構造体", |s| {
            s.image.point(s.meshes[0], "Material", s.meshes[0])
        }),
        ("カリング", |s| {
            s.image.set(s.meshes[0], "BackCulling", 3_u8)
        }),
        ("位置の番号の記録なし", |s| {
            s.image.set(s.meshes[0], "VertFlag", 0x58_u32)
        }),
        ("過大な頂点の個数", |s| {
            s.image.set(s.meshes[0], "VertexNum", 0x7fff_ffff_u32)
        }),
        ("頂点のデータの位置", |s| {
            s.image.set(s.meshes[0], "VertexData", 0x7fff_ffff_u32)
        }),
        ("位置の個数", |s| {
            s.image.set(s.frames[3], "PositionNum", 2_u32)
        }),
        ("過大な位置の個数", |s| {
            s.image.set(s.frames[3], "PositionNum", 0x4000_0000_u32)
        }),
        ("法線の個数", |s| {
            s.image.set(s.frames[1], "NormalNum", 1_u32)
        }),
        ("過大な法線の個数", |s| {
            s.image.set(s.frames[1], "NormalNum", 0x7000_0000_u32)
        }),
        ("ボーンの番号", |s| {
            s.image.set(s.frames[1], "UseSkinBoneNum", 1_u32)
        }),
        ("過大なボーンの個数", |s| {
            s.image.set(s.frames[1], "UseSkinBoneNum", 3_u32)
        }),
        ("ボーンの表の外", |s| {
            s.image.set(s.frames[1], "UseSkinBone", 4_u32)
        }),
        ("ボーンのフレーム", |s| {
            s.image.set(s.skin_bones[0], "BoneFrame", 5_u32)
        }),
        ("ライトのフレーム", |s| {
            s.image.set(s.lights[0], "FrameIndex", 5_u32)
        }),
        ("ライトの種類", |s| {
            s.image.set(s.lights[0], "Type", 3_u32)
        }),
        ("リストの所有者", |s| {
            s.image.point(s.lists[0], "Container", s.meshes[1])
        }),
        ("リストの種類", |s| {
            s.image.set(s.lists[0], "VertexType", 4_u16)
        }),
        ("リストの番号の種類", |s| {
            s.image.set(s.lists[0], "Flag", 3_u16)
        }),
        ("リストの面の番号の種類", |s| {
            s.image.set(s.lists[3], "Flag", 0xa_u16)
        }),
        ("面の頂点の個数", |s| {
            s.image.set(s.lists[0], "IndexNum", 5_u16)
        }),
        ("面の頂点の番号", |s| {
            s.image.set(s.lists[0], "VertexNum", 2_u16)
        }),
        ("リストの個数", |s| {
            s.image.set(s.meshes[0], "TriangleListNum", 1_u32)
        }),
        ("リストの頂点", |s| {
            let data = s
                .image
                .push(&bytes![[2_u16, 0, 1], [0_u8, 1, 4], [0_u8; 6]]);
            s.image.set(s.lists[0], "MeshVertexIndexAndIndexData", data);
        }),
        ("リストのボーンの番号", |s| {
            let data = s
                .image
                .push(&bytes![[2_u16, 0, 2], [0_u8, 1, 2], [0_u8; 6]]);
            s.image.set(s.lists[0], "MeshVertexIndexAndIndexData", data);
        }),
        ("リストのボーンの不足", |s| {
            let data = s.image.push(&bytes![[1_u16, 0], [0_u8, 1, 2], [0_u8; 6]]);
            s.image.set(s.lists[0], "MeshVertexIndexAndIndexData", data);
        }),
        ("リストのボーンの個数", |s| {
            let data = s
                .image
                .push(&bytes![[55_u16], [0_u16; 55], [0_u8, 1, 2], [0_u8; 6]]);
            s.image.set(s.lists[0], "MeshVertexIndexAndIndexData", data);
        }),
        ("テクスチャ座標の組の個数", |s| {
            // データが足りていても、材質の層の最大数の8を超えられない。
            s.image.push(&[0; 1000]);
            s.image.set(s.meshes[2], "UVSetUnitNum", 9_u8)
        }),
        ("材質の層の個数", |s| {
            s.image.set(s.materials[0], "DiffuseLayerNum", 9_u32)
        }),
        ("材質のテクスチャ", |s| {
            s.image.set(s.materials[0], "DiffuseLayer", 3_i32)
        }),
        ("層の合成方法", |s| {
            let layer = s.materials[0].sub("DiffuseLayer", 1, "MV1_MATERIAL_LAYER_F1");
            s.image.set(layer, "BlendType", 4_u32)
        }),
        ("アルファテスト", |s| {
            s.image.set(s.materials[0], "AlphaFunc", 0_u32)
        }),
        ("Live2D用の合成方法", |s| {
            s.image.set(s.materials[0], "DrawBlendMode", 23_u32)
        }),
        ("トゥーンの種類", |s| {
            s.image.set(s.toon, "Type", 9_u32)
        }),
        ("トゥーンのテクスチャ", |s| {
            s.image.set(s.toon, "DiffuseGradTexture", 3_i32)
        }),
        ("トゥーンの負のテクスチャ", |s| {
            s.image.set(s.toon, "SpecularGradTexture", -3_i32)
        }),
        ("トゥーンの合成方法", |s| {
            s.image.set(s.toon, "DiffuseGradBlendType", 4_u32)
        }),
        ("スフィアマップ", |s| {
            s.image.set(s.toon, "SphereMapTexture", 3_i16)
        }),
        ("スフィアマップの合成方法", |s| {
            s.image.set(s.toon, "SphereMapBlendType", 4_u8)
        }),
        ("追加の層", |s| {
            s.image.set(s.add_info, "ShininessLayer", 3_i32)
        }),
        ("テクスチャの範囲の外", |s| {
            s.image.set(s.textures[0], "AddressModeU", 0_u32)
        }),
        ("テクスチャの範囲の外のv", |s| {
            s.image.set(s.textures[0], "AddressModeV", 5_u32)
        }),
        ("テクスチャの補間", |s| {
            s.image.set(s.textures[0], "FilterMode", 4_u32)
        }),
        ("シェイプの所有者", |s| {
            s.image.point(s.shapes[0], "Container", s.frames[2])
        }),
        ("シェイプの個数", |s| {
            s.image.set(s.frame_shape, "ShapeNum", 1_u32)
        }),
        ("シェイプの過大な個数", |s| {
            s.image.set(s.frame_shape, "ShapeNum", 3_u32)
        }),
        ("シェイプのメッシュの重複", |s| {
            s.image.point(s.shapes[1], "Mesh", s.shape_meshes[0]);
        }),
        ("シェイプのメッシュの余り", |s| {
            s.image.set(s.shapes[1], "MeshNum", 1_u32)
        }),
        ("シェイプの別のフレームのメッシュ", |s| {
            s.image.point(s.shape_meshes[0], "TargetMesh", s.meshes[2]);
        }),
        ("シェイプの頂点", |s| {
            s.image.set(s.shape_vertices[0], "TargetMeshVertex", 4_u32)
        }),
        ("シェイプの頂点の大きさ", |s| {
            s.image.set(s.shape_header, "ShapeVertexUnitSize", 27_u32);
        }),
        ("剛体のフレーム", |s| {
            s.image.point(s.bodies[0], "TargetFrame", s.bodies[0])
        }),
        ("剛体の形", |s| {
            s.image.set(s.bodies[0], "ShapeType", 3_u32)
        }),
        ("剛体の動かし方", |s| {
            s.image.set(s.bodies[0], "RigidBodyType", 3_u32)
        }),
        ("ジョイントの剛体", |s| {
            s.image.point(s.joints[0], "RigidBodyA", s.joints[0])
        }),
        ("アニメーションのフレーム", |s| {
            s.image.set(s.anims[0], "TargetFrameIndex", 5_u32)
        }),
        ("アニメーションの回転の順序", |s| {
            s.image.set(s.anims[0], "RotateOrder", 6_u32)
        }),
        ("アニメーションの所有者", |s| {
            s.image.point(s.anims[0], "Container", s.anim_sets[1])
        }),
        ("アニメーションの個数", |s| {
            s.image.set(s.anim_sets[0], "AnimNum", 1_u32)
        }),
        ("アニメーションの間隔", |s| {
            s.image.set(HEADER, "AnimUnitSize", 43_u32)
        }),
        ("過大なアニメーションの個数", |s| {
            s.image.set(HEADER, "AnimNum", u32::MAX)
        }),
        ("キーの範囲", |s| {
            s.image.set(s.anims[2], "KeySetNum", 2_u32)
        }),
        ("キーのデータの位置", |s| {
            s.image.set(s.key_sets[0], "KeyData", u32::MAX)
        }),
        ("過大なキーの個数", |s| {
            set_key(
                &mut s.image,
                s.key_sets[0],
                1,
                10,
                0,
                &bytes![0x4000_0001_u32],
            );
        }),
        ("過大な行列の個数", |s| {
            set_key(
                &mut s.image,
                s.key_sets[0],
                2,
                15,
                0x28,
                &bytes![u32::MAX, 1.0_f32],
            );
        }),
    ];
    for (name, edit) in edits {
        let mut sample = sample::sample();
        edit(&mut sample);
        let result = sample.load();
        assert!(is_corrupted(&result), "{name}: {result:?}");
    }
    let mut sample = sample::sample();
    sample
        .image
        .set(sample.shape_meshes[0], "IsVertexPress", 1_u16);
    assert!(matches!(sample.load(), Err(ModelError::Unsupported { .. })));
}

#[test]
fn 途中で切れたファイルをエラーにする() {
    let image = sample::sample().image;
    let strings = image.data.len();
    let file = Image::open(&image.finish()).data;
    // 最後の文字列だけは、切れても残りの部分に影響しない。
    for len in (4..strings).step_by(37).chain([strings - 1]) {
        let result = load_mv1(&pack(&file[..len]), "", &LoadModelOptions::default());
        assert!(is_corrupted(&result), "{len}");
    }
}

#[test]
fn 書き換えたファイルでも止まらない() {
    let options = LoadModelOptions {
        re_make_normal: true,
        ignore_scaling: true,
        position_optimize: true,
        ..Default::default()
    };
    let original = Image::open(&sample::sample().image.finish()).data;
    let mut state = 0x1234_5678_9abc_def1_u64;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as usize
    };
    let mut valid_num = 0;
    for _ in 0..1000 {
        let mut data = original.clone();
        for _ in 0..1 + random() % 3 {
            let offset = 4 + random() % (data.len() - 4);
            data[offset] = match random() % 4 {
                0 => 0,
                1 => 0xff,
                2 => data[offset].wrapping_add(1),
                _ => random() as u8,
            };
        }
        if let Ok(model) = load_mv1(&pack(&data), "", &options) {
            valid_num += 1;
            // 読めたモデルは、必ず保存して読み直せる。
            let saved = save_mv1(&model, None, &SaveMv1Options::default()).unwrap();
            load_mv1(&saved, "", &options).unwrap();
        }
    }
    assert!(valid_num > 50, "{valid_num}");
}

#[test]
fn 同じデータを何度も参照させるファイルをエラーにする() {
    // 多くのアニメーションが、同じ大きなキーを使う。
    let mut image = Image::new();
    image.alloc_list(HEADER, ["FrameNum", "Frame"], "MV1_FRAME_F1", 1);
    let set = image.alloc_list(HEADER, ["AnimSetNum", "AnimSet"], "MV1_ANIMSET_F1", 1)[0];
    let count = 1000;
    let anim = image.alloc("MV1_ANIM_F1", 1)[0];
    let key_sets = image.alloc("MV1_ANIM_KEYSET_F1", count);
    image.set(HEADER, "AnimNum", 1_u32);
    image.set(HEADER, "AnimUnitSize", 44_u32);
    image.point(HEADER, "Anim", anim);
    image.set(HEADER, "AnimKeySetNum", count as u32);
    image.set(HEADER, "AnimKeySetUnitSize", 20_u32);
    image.point(HEADER, "AnimKeySet", key_sets[0]);
    image.set(set, "AnimNum", 1_u32);
    image.point(set, "Anim", anim);
    image.point(anim, "Container", set);
    image.set(anim, "KeySetNum", count as u32);
    image.point(anim, "KeySet", key_sets[0]);
    let keys = image.push(&bytes![50000_u32, [0.0_f32, 1.0]]);
    image.push(&vec![0; 200_000]);
    for key_set in key_sets {
        image.set(key_set, "Type", 5_u8);
        image.set(key_set, "DataType", 11_u8);
        image.set(key_set, "Flag", 0x008_u16);
        image.set(key_set, "KeyData", keys);
    }
    assert!(is_corrupted(&load(&image)));
}

/// 値を記録しない法線を使う、三角形のメッシュ。角は、位置の番号、法線の番号、テクスチャ座標。
struct BareMesh<'a> {
    positions: &'a [[f32; 3]],
    normal_num: u32,
    corners: &'a [(u32, u32, [f32; 2])],
}

/// メッシュを1つずつ持つ、最上位のフレームを並べる。
fn bare_meshes(contents: &[BareMesh]) -> Image {
    let mut image = Image::new();
    let i = &mut image;
    let num = contents.len();
    let frames = i.alloc_list(HEADER, ["FrameNum", "Frame"], "MV1_FRAME_F1", num);
    let meshes = i.alloc_list(HEADER, ["MeshNum", "Mesh"], "MV1_MESH_F1", num);
    let material = i.alloc_list(HEADER, ["MaterialNum", "Material"], "MV1_MATERIAL_F1", 1)[0];
    let lists = i.alloc_list(
        HEADER,
        ["TriangleListNum", "TriangleList"],
        "MV1_TRIANGLE_LIST_F1",
        num,
    );
    for (index, content) in contents.iter().enumerate() {
        let [frame, mesh, list] = [frames[index], meshes[index], lists[index]];
        i.set(frame, "MeshNum", 1_u32);
        i.point(frame, "Mesh", mesh);
        i.set(frame, "VertFlag", 0x08_u16);
        i.set(frame, "PositionNum", content.positions.len() as u32);
        i.set(frame, "NormalNum", content.normal_num);
        let data: Vec<u8> = content.positions.iter().flat_map(|p| bytes![*p]).collect();
        let data = i.push(&data);
        i.set(frame, "PositionAndNormalData", data);

        i.point(mesh, "Container", frame);
        i.point(mesh, "Material", material);
        i.set(mesh, "TriangleListNum", 1_u32);
        i.point(mesh, "TriangleList", list);
        i.set(mesh, "UVSetUnitNum", 1_u8);
        i.set(mesh, "UVUnitNum", 2_u8);
        // 位置と法線の番号は32ビットで、全ての頂点の色が同じ。
        i.set(mesh, "VertFlag", 0x2f_u32);
        i.set(mesh, "VertexNum", content.corners.len() as u32);
        let mut data = vec![0; 8];
        for (position, _, _) in content.corners {
            data.extend(bytes![*position]);
        }
        for (_, normal, _) in content.corners {
            data.extend(bytes![*normal]);
        }
        for (_, _, uv) in content.corners {
            data.extend(bytes![*uv]);
        }
        let data = i.push(&data);
        i.set(mesh, "VertexData", data);

        i.point(list, "Container", mesh);
        i.set(list, "VertexNum", content.corners.len() as u16);
        i.set(list, "IndexNum", content.corners.len() as u16);
        let numbers: Vec<u8> = (0..content.corners.len() as u8).collect();
        let data = i.push(&[&numbers[..], &numbers].concat());
        i.set(list, "MeshVertexIndexAndIndexData", data);
    }
    image
}

fn assert_near_vector(actual: Vector, expected: Vector) {
    assert!(
        (actual - expected).size() < 1e-6,
        "{actual:?}と{expected:?}"
    );
}

#[test]
fn 法線の番号を共有する面の法線と接線を平均する() {
    // 1つ目の面は-z、2つ目の面は+xを向く。大きさの違う面も、同じ重みで平均する。
    let positions = [
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 5.0, 0.0],
        [0.0, 0.0, 5.0],
    ];
    let folded = BareMesh {
        positions: &positions,
        normal_num: 2,
        corners: &[
            // uはx軸、vはy軸に沿う。
            (0, 0, [0.0, 0.0]),
            (1, 0, [0.0, 1.0]),
            (2, 0, [1.0, 0.0]),
            // uはz軸に沿い、vは(0, 1, 1)に沿う。
            (0, 0, [0.0, 0.0]),
            (3, 0, [-5.0, 5.0]),
            (4, 0, [5.0, 0.0]),
            // テクスチャ座標の面積が0の面は、接線に影響しない。
            (0, 0, [0.0, 0.0]),
            (1, 0, [1.0, 0.0]),
            (2, 0, [2.0, 0.0]),
            // x軸を向く面だけが使い、接線の向きが決まらない法線。
            (0, 1, [0.0, 0.0]),
            (3, 1, [0.0, 0.0]),
            (4, 1, [0.0, 0.0]),
        ],
    };
    let flat = BareMesh {
        positions: &positions,
        normal_num: 1,
        corners: &[(0, 0, [0.0, 0.0]), (2, 0, [0.0, 0.0]), (1, 0, [0.0, 0.0])],
    };
    let model = load(&bare_meshes(&[folded, flat])).unwrap();
    let normals = &model.frames()[0].normals;
    assert_eq!(normals.len(), 2);
    // -zの面が2枚、+xの面が1枚。
    let x = Vector::new(1.0, 0.0, 0.0);
    let y = Vector::new(0.0, 1.0, 0.0);
    let z = Vector::new(0.0, 0.0, 1.0);
    let expected = (x - z * 2.0).normalize().unwrap();
    assert_near_vector(normals[0].normal, expected);
    // 接線は、uが1増えるときに動く向きの平均。
    assert_near_vector(normals[0].tangent, (x + z).normalize().unwrap());
    // 従法線は、vが1増えるときに動く向きの合計(0, 2, 1)から、接線に垂直な成分だけを残したもの。
    let expected = (y * 4.0 + z - x).normalize().unwrap();
    assert_near_vector(normals[0].binormal, expected);

    assert_near_vector(normals[1].normal, x);
    for tangent in [normals[1].tangent, normals[1].binormal] {
        assert_near(tangent.size(), 1.0, 1e-6);
        assert_near(tangent.dot(x), 0.0, 1e-6);
    }
    assert_near(normals[1].tangent.dot(normals[1].binormal), 0.0, 1e-6);
    // 2つ目のフレームの法線も作る。
    assert_near_vector(model.frames()[1].normals[0].normal, z);
}

#[test]
fn 値のない法線の個数だけでメモリを使わない() {
    let positions = [[0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];
    let load = |normal_num, normals: [u32; 3]| {
        load(&bare_meshes(&[BareMesh {
            positions: &positions,
            normal_num,
            corners: &[
                (0, normals[0], [0.0; 2]),
                (1, normals[1], [0.0; 2]),
                (2, normals[2], [0.0; 2]),
            ],
        }]))
    };
    let max = 0x7fff_ffff_u32;
    let model = load(max, [max - 1, 5, max - 1]).unwrap();
    // 使う法線だけを、番号の順に詰める。
    assert_eq!(model.frames()[0].normals.len(), 2);
    let numbers: Vec<_> = model.meshes()[0]
        .vertices
        .iter()
        .map(|v| v.normal)
        .collect();
    assert_eq!(numbers, [1, 0, 1]);
    // 記録された個数の範囲は、確かめる。
    assert!(is_corrupted(&load(max, [max, 5, 5])));
    assert!(is_corrupted(&load(0, [0, 0, 0])));
}

#[test]
fn 空の範囲の位置を確かめない() {
    // DxLibは、個数が0でも、一覧の次の要素の位置を記録する。
    // 最後の要素が空なら、一覧を1つ過ぎた位置になる。
    let mut image = Image::new();
    let i = &mut image;
    let frame = i.alloc_list(HEADER, ["FrameNum", "Frame"], "MV1_FRAME_F1", 1)[0];
    let mesh = i.alloc_list(HEADER, ["MeshNum", "Mesh"], "MV1_MESH_F1", 1)[0];
    let material = i.alloc_list(HEADER, ["MaterialNum", "Material"], "MV1_MATERIAL_F1", 1)[0];
    let set = i.alloc_list(HEADER, ["AnimSetNum", "AnimSet"], "MV1_ANIMSET_F1", 1)[0];
    i.set(frame, "MeshNum", 1_u32);
    i.point(frame, "Mesh", mesh);
    i.point(mesh, "Container", frame);
    i.point(mesh, "Material", material);
    // 0ではない値が続く場所を指しても、読まない。
    let end = i.push(&[0xff; 64]);
    i.set(mesh, "TriangleList", end);
    i.set(set, "Anim", end);
    let header = i.alloc("MV1_FILEHEAD_SHAPE_F1", 1)[0];
    i.point(HEADER, "Shape", header);
    let shape = i.alloc_list(header, ["DataNum", "Data"], "MV1_SHAPE_F1", 1)[0];
    i.point(shape, "Container", frame);
    i.set(shape, "Mesh", end);
    let frame_shape = i.alloc("MV1_FRAME_SHAPE_F1", 1)[0];
    i.point(frame, "FrameShape", frame_shape);
    i.set(frame_shape, "ShapeNum", 1_u32);
    i.point(frame_shape, "Shape", shape);
    let model = load(i).unwrap();
    assert!(model.meshes()[0].triangle_lists.is_empty());
    assert!(model.anim_sets()[0].anims.is_empty());
    assert!(model.shapes()[0].meshes.is_empty());
    // 保存しても読める。
    let saved = save_mv1(&model, None, &SaveMv1Options::default()).unwrap();
    let options = LoadModelOptions::default();
    assert_eq!(load_mv1(&saved, "見本", &options), Ok(model));

    // メッシュとシェイプのないフレーム。
    let mut image = Image::new();
    let frame = image.alloc_list(HEADER, ["FrameNum", "Frame"], "MV1_FRAME_F1", 1)[0];
    let end = image.push(&[0xff; 64]);
    image.set(frame, "Mesh", end);
    let frame_shape = image.alloc("MV1_FRAME_SHAPE_F1", 1)[0];
    image.set(frame_shape, "Shape", end);
    image.point(frame, "FrameShape", frame_shape);
    assert!(load(&image).unwrap().frames()[0].meshes.is_empty());
}

#[test]
fn 面のないトライアングルリストに古い番号を残さない() {
    for (re_make_normal, position_optimize) in [(true, false), (false, true), (true, true)] {
        let options = LoadModelOptions {
            re_make_normal,
            position_optimize,
            ..Default::default()
        };
        for index in 0..4 {
            let mut sample = sample::sample();
            // 頂点の番号は残し、面だけをなくす。
            sample.image.set(sample.lists[index], "IndexNum", 0_u16);
            let model = load_mv1(&sample.image.finish(), "", &options).unwrap();
            for list in model.triangle_lists() {
                let vertex_num = model.meshes()[list.mesh].vertices.len();
                assert!(
                    list.mesh_vertices
                        .iter()
                        .all(|&vertex| (vertex as usize) < vertex_num)
                );
            }
            let saved = save_mv1(&model, None, &SaveMv1Options::default()).unwrap();
            assert!(load_mv1(&saved, "", &LoadModelOptions::default()).is_ok());
        }
    }
}

#[test]
fn 最初の層の合成方法は使わない() {
    let mut sample = sample::sample();
    sample
        .image
        .set(sample.materials[0], "DiffuseLayer", [0_i32, 99]);
    let model = sample.load().unwrap();
    let layer = model.materials()[0].diffuse_layers[0];
    assert_eq!(layer.texture, Some(0));
    assert_eq!(layer.blend_type, LayerBlendType::Translucent);
}

#[test]
fn 圧縮した大きさを偽ったファイルをエラーにする() {
    let mut data = b"MV11".to_vec();
    data.extend(dxa_encode(&[0; 300]).unwrap());
    data[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(load_mv1(&data, "", &LoadModelOptions::default()).is_err());
}

#[test]
fn 拡大率を無視する() {
    let options = LoadModelOptions {
        ignore_scaling: true,
        ..Default::default()
    };
    // 拡大率のキーを、軸ごとと全体に設定する。値の個数は、対象の種類で決まる。
    let axis = bytes![2_u8, [0.0_f32, 1.0], [5.0_f32, 6.0]];
    let all = bytes![
        2_u8,
        [0.0_f32, 1.0],
        [5.0_f32, 6.0, 7.0],
        [8.0_f32, 9.0, 10.0]
    ];
    for (key_type, data_type, data, target) in [
        (1, 5, &all, AnimTarget::Scale),
        (5, 6, &axis, AnimTarget::ScaleX),
        (5, 7, &axis, AnimTarget::ScaleY),
        (5, 8, &axis, AnimTarget::ScaleZ),
    ] {
        let mut sample = sample::sample();
        set_key(
            &mut sample.image,
            sample.key_sets[0],
            key_type,
            data_type,
            2,
            data,
        );
        let plain = sample.load().unwrap();
        let key_set = &plain.anim_sets()[0].anims[0].key_sets[0];
        assert_eq!(key_set.target, target);
        assert_eq!(key_set.keys.len(), 2);

        let model = load_mv1(&sample.image.finish(), "", &options).unwrap();
        for (frame, expected) in model.frames().iter().zip(expected_frames()) {
            assert_eq!(frame.scale, Vector::new(1.0, 1.0, 1.0));
            assert_eq!(frame.translate, expected.translate);
        }
        let key_sets = &model.anim_sets()[0].anims[0].key_sets;
        assert_eq!(key_sets[0].target, target);
        assert!(key_sets[0].keys.is_empty());
        assert_eq!(key_sets[0].times, AnimTimes::Keys(Vec::new()));
        assert_eq!(key_sets[1], expected_anim_sets()[0].anims[0].key_sets[1]);
    }
}
