//! 保存したMV1を、`DxModelFile.h`の定義に従って項目ごとに確かめる試験です。

mod common;

use std::f32::consts::{PI, TAU};

use common::{
    At,
    HEADER,
    Image,
    sample::{self, set_key, vector},
    size_of,
};
use dxrust_core::math::{Matrix, RotationOrder, Vector};
use dxrust_model::*;

fn save(model: &ModelData, options: &SaveMv1Options) -> Image {
    Image::open(&save_mv1(model, None, options).unwrap())
}

fn load(file: &[u8]) -> ModelData {
    load_mv1(file, "見本", &LoadModelOptions::default()).unwrap()
}

/// 全ての値を、できるだけ細かく記録する設定。
fn precise() -> SaveMv1Options {
    SaveMv1Options {
        normal_8bit: false,
        position_16bit: false,
        anim_16bit: false,
        ..Default::default()
    }
}

struct Lists {
    frames: Vec<At>,
    materials: Vec<At>,
    textures: Vec<At>,
    lights: Vec<At>,
    skin_bones: Vec<At>,
    meshes: Vec<At>,
    triangle_lists: Vec<At>,
    anim_sets: Vec<At>,
}

fn lists(i: &Image) -> Lists {
    Lists {
        frames: i.list(HEADER, ["FrameNum", "Frame"], "MV1_FRAME_F1"),
        materials: i.list(HEADER, ["MaterialNum", "Material"], "MV1_MATERIAL_F1"),
        textures: i.list(HEADER, ["TextureNum", "Texture"], "MV1_TEXTURE_F1"),
        lights: i.list(HEADER, ["LightNum", "Light"], "MV1_LIGHT_F1"),
        skin_bones: i.list(HEADER, ["SkinBoneNum", "SkinBone"], "MV1_SKIN_BONE_F1"),
        meshes: i.list(HEADER, ["MeshNum", "Mesh"], "MV1_MESH_F1"),
        triangle_lists: i.list(
            HEADER,
            ["TriangleListNum", "TriangleList"],
            "MV1_TRIANGLE_LIST_F1",
        ),
        anim_sets: i.list(HEADER, ["AnimSetNum", "AnimSet"], "MV1_ANIMSET_F1"),
    }
}

/// ポインターが、一覧の`index`番目を指すか、`None`なら0かを確かめる。
fn assert_points(i: &Image, at: At, field: &str, list: &[At], index: Option<usize>) {
    let expected = index.map_or(0, |index| list[index].offset as u32);
    assert_eq!(i.u32(at, field), expected, "{at:?}の{field}");
}

#[test]
fn 既定の設定はdxlibの引数の既定値と同じ() {
    let options = SaveMv1Options::default();
    assert_eq!(options.save_type, SaveMv1Type::MeshAndAnim);
    assert!(options.anim_name_check);
    assert!(options.normal_8bit);
    assert!(options.position_16bit);
    assert!(!options.weight_8bit);
    assert!(options.anim_16bit);
    assert_eq!(options.not_save_top_frame_name, None);
}

#[test]
fn ヘッダーの個数と大きさを記録する() {
    let model = sample::sample().load().unwrap();
    let i = &save(&model, &SaveMv1Options::default());
    let lists = lists(i);
    for (field, expected) in [
        ("Version", 0),
        ("RightHandType", 1),
        ("AutoCreateNormal", 0),
        ("FrameNum", 5),
        ("TopFrameNum", 2),
        ("FrameUseSkinBoneNum", 2),
        ("SkinBoneUseFrameNum", 2),
        // 位置の12バイトと、2組のボーンの番号と重みが、4つ。残りの3つは12バイト。
        ("MeshPositionSize", (12 + 8 * 3) * 4 + 12 * 3),
        ("MeshNormalNum", 3),
        // 20バイトと、テクスチャ座標の1組ごとに8バイト。
        ("MeshVertexSize", (20 + 16) * 4 + 28 * 3 + 28 * 3),
        ("MeshFaceNum", 5),
        ("MeshVertexIndexNum", 12),
        ("TriangleListIndexNum", 15),
        ("TriangleNum", 5),
        ("TriangleListVertexNum", 12),
        ("TriangleListNormalPositionNum", 3),
        ("TriangleListSkinPosition4BNum", 3),
        ("TriangleListSkinPosition8BNum", 3),
        // 位置と法線の32バイトと、5組のボーンの40バイトを、16の倍数にする。
        ("TriangleListSkinPositionFREEBSize", 80 * 3),
        ("AnimKeySetNum", 4),
        ("AnimKeySetUnitSize", 20),
        ("AnimNum", 3),
        ("AnimUnitSize", 44),
        // 時刻2つと位置2つ、値1つ、クォータニオン2つ、行列1つ。
        ("OriginalAnimKeyDataSize", (4 + 12) * 2 + 4 + 16 * 2 + 48),
    ] {
        assert_eq!(i.u32(HEADER, field), expected, "{field}");
    }
    assert_eq!(i.u8(HEADER, "MaterialNumberOrderDraw"), 1);
    assert_eq!(i.u8(HEADER, "IsStringUTF8"), 1);
    assert_points(i, HEADER, "FirstTopFrame", &lists.frames, Some(0));
    assert_points(i, HEADER, "LastTopFrame", &lists.frames, Some(4));

    // 文字列、頂点、キーの順に並び、ファイルの終わりまで続く。
    let mut end = i.u32(HEADER, "StringBuffer");
    for (data, size) in [
        ("StringBuffer", "StringSize"),
        ("VertexData", "VertexDataSize"),
        ("AnimKeyData", "AnimKeyDataSize"),
    ] {
        assert_eq!(i.u32(HEADER, data), end);
        end += i.u32(HEADER, size);
    }
    assert_eq!(end as usize, i.data.len());
    assert!(i.u32(HEADER, "StringSize").is_multiple_of(16));

    let empty = &save(&ModelData::default(), &SaveMv1Options::default());
    for field in [
        "FirstTopFrame",
        "LastTopFrame",
        "Shape",
        "Physics",
        "FrameNum",
    ] {
        assert_eq!(empty.u32(HEADER, field), 0, "{field}");
    }
}

#[test]
fn フレームを記録する() {
    let model = sample::sample().load().unwrap();
    let i = &save(&model, &SaveMv1Options::default());
    let lists = lists(i);
    let frames = &lists.frames;
    let parents = [None, Some(0), Some(1), Some(0), None];
    let first_children = [Some(1), Some(2), None, None, None];
    let last_children = [Some(3), Some(2), None, None, None];
    let previous = [None, None, None, Some(1), Some(0)];
    let next = [Some(4), Some(3), None, None, None];
    let first_meshes = [None, Some(0), None, Some(2), None];
    let flags = [0x05, 0x11, 0x0a, 0x01, 0x01];
    for (index, &frame) in frames.iter().enumerate() {
        let seed = index as f32 * 10.0;
        assert_eq!(
            i.text(frame, "Name"),
            ["root", "体", "腕", "static", "second"][index]
        );
        assert_points(i, frame, "Parent", frames, parents[index]);
        assert_points(i, frame, "FirstChild", frames, first_children[index]);
        assert_points(i, frame, "LastChild", frames, last_children[index]);
        assert_points(i, frame, "Prev", frames, previous[index]);
        assert_points(i, frame, "Next", frames, next[index]);
        assert_points(i, frame, "Mesh", &lists.meshes, first_meshes[index]);
        for (field, expected) in [
            ("TotalMeshNum", [3, 2, 0, 1, 0]),
            ("TotalChildNum", [3, 1, 0, 0, 0]),
            ("RotateOrder", [1, 2, 3, 4, 5]),
            ("Flag", flags),
            ("IsSkinMesh", [0, 1, 0, 0, 0]),
            ("TriangleNum", [0, 4, 0, 1, 0]),
            ("VertexNum", [0, 9, 0, 3, 0]),
            ("MeshNum", [0, 2, 0, 1, 0]),
            ("SkinBoneNum", [0, 1, 1, 0, 0]),
            ("UseSkinBoneNum", [0, 2, 0, 0, 0]),
            ("AutoCreateNormal", [0, 0, 0, 1, 0]),
            ("PositionNum", [0, 4, 0, 3, 0]),
            ("NormalNum", [0, 2, 0, 1, 0]),
        ] {
            assert_eq!(i.u32(frame, field), expected[index], "{index}の{field}");
        }
        for (field, offset) in [("Translate", 1.0), ("Scale", 2.0), ("Rotate", 3.0)] {
            assert_eq!(
                i.floats(frame, field),
                [0.0, 0.25, 0.5].map(|n| seed + offset + n)
            );
        }
        assert_eq!(
            i.floats(frame, "Quaternion"),
            [0.0, 0.25, 0.5, 0.75].map(|n| seed + 4.0 + n)
        );
        assert_eq!(i.floats(frame, "SmoothingAngle"), [seed + 7.0]);
    }
    assert_eq!(i.floats(frames[0], "PreRotate"), [5.0, 5.25, 5.5]);
    assert_eq!(i.floats(frames[2], "PostRotate"), [26.0, 26.25, 26.5]);
    assert_points(i, frames[2], "Light", &lists.lights, Some(0));
    assert_points(i, frames[1], "Light", &lists.lights, None);
    // 重みの最大の個数に、終わりの印の分を加える。
    assert_eq!(i.u16(frames[1], "MaxBoneBlendNum"), 3);
}

#[test]
fn 変更の管理の情報を記録する() {
    // 40のフレームが一列に並び、0番と35番のフレームにメッシュがある。
    let triangle = SourceMesh {
        positions: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]
            .map(|[x, y]| Vector::new(x, y, 0.0).into())
            .to_vec(),
        faces: vec![SourceFace {
            material: 0,
            corners: (0..3)
                .map(|position| SourceCorner {
                    position,
                    ..Default::default()
                })
                .collect(),
        }],
        ..Default::default()
    };
    let model = SourceModel {
        frames: (0..40_usize)
            .map(|index| SourceFrame {
                parent: index.checked_sub(1),
                meshes: if index == 0 || index == 35 {
                    vec![triangle.clone()]
                } else {
                    Vec::new()
                },
                ..Default::default()
            })
            .collect(),
        materials: sample::expected_materials()[1..].to_vec(),
        ..Default::default()
    }
    .build(&LoadModelOptions::default())
    .unwrap();
    let i = &save(&model, &SaveMv1Options::default());
    let lists = lists(i);

    let sub = |at: At, field: &str| at.sub(field, 0, "MV1_CHANGE_F1");
    // 先頭からのビットの番号と、自分と子孫を表すビットの個数。
    let check = |at: At, address: usize, count: usize| {
        assert_eq!(i.u32(at, "Target") as usize, address / 32);
        assert_eq!(i.u32(at, "CheckBit"), 1 << (address % 32));
        assert_eq!(
            i.u32(at, "Size") as usize,
            (address % 32 + count).div_ceil(32)
        );
        if count == 0 {
            assert_eq!(i.u32(at, "Fill"), 0);
            return;
        }
        let fill = i.u32(at, "Fill") as usize;
        for word in 0..i.u32(at, "Size") as usize {
            let bits = i.u32_at(fill + word * 4);
            for bit in 0..32 {
                let position = word * 32 + bit;
                let expected = (address % 32..address % 32 + count).contains(&position);
                assert_eq!(bits >> bit & 1 == 1, expected);
            }
        }
    };
    for (index, &frame) in lists.frames.iter().enumerate() {
        check(sub(frame, "ChangeMatrixInfo"), index + 1, 40 - index);
        // メッシュにも番号を付けるので、後ろの番号がずれる。
        let mesh_num_before = usize::from(index > 0) + usize::from(index > 35);
        check(
            sub(frame, "ChangeDrawMaterialInfo"),
            index + mesh_num_before + 1,
            40 - index + 2 - mesh_num_before,
        );
    }
    check(sub(lists.meshes[0], "ChangeInfo"), 2, 0);
    check(sub(lists.meshes[1], "ChangeInfo"), 38, 0);

    // 表は、ヘッダーの後ろに、重ならずに並ぶ。
    let mut end = 304 + 128;
    for name in ["ChangeDrawMaterialTable", "ChangeMatrixTable"] {
        assert_eq!(i.u32(HEADER, name), end);
        let field = name.replace("Table", "Info");
        let mut fill = end;
        for &frame in &lists.frames {
            let info = sub(frame, &field);
            assert_eq!(i.u32(info, "Fill"), fill);
            fill += i.u32(info, "Size") * 4;
        }
        let size = i.u32(HEADER, &format!("{name}Size"));
        assert_eq!(size, (fill - end).next_multiple_of(16));
        end += size;
    }
    assert_eq!(i.u32(HEADER, "Frame"), end);
}

#[test]
fn 材質とテクスチャとライトを記録する() {
    let model = sample::sample().load().unwrap();
    let i = &save(&model, &SaveMv1Options::default());
    let lists = lists(i);
    let check_layers = |at: At, name: &str, expected: &[(i32, u32)]| {
        assert_eq!(i.u32(at, &format!("{name}Num")) as usize, expected.len());
        for (index, &(texture, blend_type)) in expected.iter().enumerate() {
            let layer = at.sub(name, index, "MV1_MATERIAL_LAYER_F1");
            assert_eq!(i.i32(layer, "Texture"), texture);
            assert_eq!(i.u32(layer, "BlendType"), blend_type);
        }
    };
    let at = lists.materials[0];
    assert_eq!(i.text(at, "Name"), "skin");
    for (field, seed) in [
        ("Diffuse", 0.5),
        ("Ambient", 1.5),
        ("Specular", 2.5),
        ("Emissive", 3.5),
    ] {
        assert_eq!(
            i.floats(at, field),
            [seed, seed + 0.25, seed + 0.5, seed + 0.75]
        );
    }
    assert_eq!(i.floats(at, "Power"), [20.0]);
    check_layers(at, "DiffuseLayer", &[(1, 1), (0, 2)]);
    check_layers(at, "SpecularLayer", &[(2, 0)]);
    check_layers(at, "NormalLayer", &[(-1, 3)]);
    for (field, expected) in [
        ("UseAlphaTest", 1),
        ("AlphaFunc", 5),
        ("AlphaRef", 128),
        ("DrawBlendMode", 2),
        ("DrawBlendParam", 200),
    ] {
        assert_eq!(i.i32(at, field), expected, "{field}");
    }
    let pointed = |at, field, name| At {
        name,
        offset: i.u32(at, field) as usize,
    };
    let toon = pointed(at, "ToonInfo", "MV1_MATERIAL_TOON_F1");
    for (field, expected) in [
        ("Type", 2),
        ("DiffuseGradTexture", 1),
        ("SpecularGradTexture", -2),
        ("DiffuseGradBlendType", 0),
        ("SpecularGradBlendType", 3),
    ] {
        assert_eq!(i.i32(toon, field), expected, "{field}");
    }
    assert_eq!(i.floats(toon, "OutLineWidth"), [0.75]);
    assert_eq!(i.floats(toon, "OutLineColor"), [4.5, 4.75, 5.0, 5.25]);
    assert_eq!(i.floats(toon, "OutLineDotWidth"), [1.75]);
    assert_eq!(i.u8(toon, "EnableSphereMap"), 1);
    assert_eq!(i.u8(toon, "SphereMapBlendType"), 1);
    assert_eq!(i.u16(toon, "SphereMapTexture"), 2);
    let info = pointed(at, "AddInfo", "MV1_MATERIAL_ADD_INFO_F1");
    check_layers(info, "EmissiveLayer", &[(0, 1)]);
    check_layers(info, "ShininessLayer", &[(1, 0), (2, 3)]);
    check_layers(info, "ReflectionFactorLayer", &[(2, 1), (1, 1), (0, 1)]);
    let plain = lists.materials[1];
    assert_eq!(i.u32(plain, "UseAlphaTest"), 0);
    let toon = pointed(plain, "ToonInfo", "MV1_MATERIAL_TOON_F1");
    assert_eq!(i.i32(toon, "DiffuseGradTexture"), -1);
    assert_eq!(i.u8(toon, "EnableSphereMap"), 0);

    let paths = [
        ["dir\\color.bmp", "alpha.png"],
        ["normal.bmp", ""],
        ["", ""],
    ];
    for (index, &at) in lists.textures.iter().enumerate() {
        assert_eq!(i.text(at, "Name"), format!("tex{index}"));
        assert_eq!(i.text(at, "ColorFilePath"), paths[index][0]);
        assert_eq!(i.text(at, "AlphaFilePath"), paths[index][1]);
        assert_eq!(i.u32(at, "BumpImageFlag"), [0, 1, 0][index]);
        assert_eq!(i.u32(at, "AddressModeU"), [1, 2, 3][index]);
        assert_eq!(i.u32(at, "AddressModeV"), [4, 3, 2][index]);
        assert_eq!(i.u32(at, "FilterMode"), index as u32);
        // 拡大率は、いつも有効として記録する。
        assert_eq!(i.u8(at, "Flag"), [4, 5, 6][index]);
        assert_eq!(
            i.floats(at, "ScaleU"),
            [[2.0, 3.0], [1.0, 1.0], [1.0, 1.0]][index]
        );
    }
    assert_eq!(
        i.floats(lists.textures[1], "BumpImageNextPixelLength"),
        [0.25]
    );

    let light = lists.lights[0];
    assert_eq!(i.text(light, "Name"), "light");
    assert_eq!(i.u32(light, "FrameIndex"), 2);
    assert_eq!(i.u32(light, "Type"), 1);
    assert_eq!(i.floats(light, "Diffuse"), [1.0, 1.25, 1.5, 1.75]);
    assert_eq!(i.floats(light, "Specular"), [2.0, 2.25, 2.5, 2.75]);
    assert_eq!(i.floats(light, "Ambient"), [3.0, 3.25, 3.5, 3.75]);
    // Range、Falloff、Attenuation0から2、Theta、Phi。
    assert_eq!(
        i.floats(light, "Range"),
        [1000.0, 0.5, 0.125, 0.25, 0.375, 1.25, 1.5]
    );
}

#[test]
fn メッシュとトライアングルリストを記録する() {
    let model = sample::sample().load().unwrap();
    let i = &save(&model, &SaveMv1Options::default());
    let lists = lists(i);
    for (index, &at) in lists.meshes.iter().enumerate() {
        assert_points(i, at, "Container", &lists.frames, Some([1, 1, 3][index]));
        assert_points(i, at, "Material", &lists.materials, Some([1, 0, 0][index]));
        assert_points(
            i,
            at,
            "TriangleList",
            &lists.triangle_lists,
            Some([0, 2, 3][index]),
        );
        for (field, expected) in [
            ("TriangleListNum", [2, 1, 1]),
            ("UseVertexDiffuseColor", [1, 0, 0]),
            ("UseVertexSpecularColor", [0, 1, 0]),
            ("VertexNum", [4, 3, 3]),
            ("FaceNum", [3, 1, 1]),
            // 位置と法線の番号は8ビット。輪郭線の情報はいつもある。
            // 1つ目だけはテクスチャ座標が0から1に収まり、2つ目と3つ目だけは色が全て同じ。
            ("VertFlag", [0x55, 0x65, 0x65]),
        ] {
            assert_eq!(i.u32(at, field), expected[index], "{index}の{field}");
        }
        for (field, expected) in [
            ("NotOneDiffuseAlpha", [1, 0, 0]),
            ("Shape", [1, 1, 0]),
            ("Visible", [1, 0, 1]),
            ("BackCulling", [1, 2, 0]),
            ("UVSetUnitNum", [2, 1, 1]),
            ("UVUnitNum", [2, 2, 2]),
        ] {
            assert_eq!(i.u8(at, field), expected[index], "{index}の{field}");
        }
    }
    let data = |at, field, len: usize| {
        let start = i.u32(at, field) as usize;
        &i.data[start..start + len]
    };
    let [red, blue] = [[1_u8, 2, 3, 4], [5_u8, 6, 7, 8]];
    let first = bytes![
        [0_u8, 1, 3, 1],
        [0_u8, 1, 0, 1],
        [red, blue],
        [blue, red],
        [red, red],
        [blue, blue],
        [0_u16, 65535, 65535, 0],
        [13107_u16, 0, 0, 26214],
        [0_u16, 0, 0, 0],
        [65535_u16, 65535, 65535, 65535],
        0b0110_u8,
    ];
    assert_eq!(data(lists.meshes[0], "VertexData", first.len()), first);
    let second = bytes![
        [blue, red],
        [1_u8, 0, 3],
        [1_u8, 0, 0],
        [-1.5_f32, 2.5, 3.5, 4.5, 5.5, -6.5],
        0b111_u8,
    ];
    assert_eq!(data(lists.meshes[1], "VertexData", second.len()), second);

    let contents = [
        bytes![[2_u16, 0, 1], [0_u8, 1, 2], [0_u8, 1, 2, 2, 1, 0]],
        bytes![5_u16, [3_u8, 1, 0], [2_u8, 0, 1]],
        bytes![[2_u16, 1, 0], [2_u8, 0, 1], [0_u8, 2, 1]],
        bytes![[0_u8, 1, 2], [2_u8, 1, 0]],
    ];
    for (index, (&at, content)) in lists.triangle_lists.iter().zip(contents).enumerate() {
        assert_points(i, at, "Container", &lists.meshes, Some([0, 0, 1, 2][index]));
        assert_eq!(i.u16(at, "VertexType"), [1, 3, 2, 0][index]);
        assert_eq!(i.u16(at, "Flag"), 0);
        assert_eq!(i.u16(at, "VertexNum"), 3);
        assert_eq!(i.u16(at, "IndexNum"), [6, 3, 3, 3][index]);
        let actual = data(at, "MeshVertexIndexAndIndexData", content.len());
        assert_eq!(actual, content, "{index}");
    }
}

#[test]
fn ボーンをフレームの順に記録する() {
    let model = sample::sample().load().unwrap();
    let i = &save(&model, &SaveMv1Options::default());
    let lists = lists(i);
    // 元の0番は2番のフレーム、1番は1番のフレームのもの。
    for (index, &bone) in lists.skin_bones.iter().enumerate() {
        let start = [100.0, 0.0][index];
        assert_eq!(i.u32(bone, "BoneFrame"), [1, 2][index]);
        assert_eq!(
            i.floats::<12>(bone, "ModelLocalMatrix"),
            std::array::from_fn(|n| start + n as f32)
        );
        assert_eq!(i.u32(bone, "ModelLocalMatrixIsTranslateOnly"), 0);
        assert_eq!(i.u32(bone, "UseFrameNum"), 1);
        let use_frame = At {
            name: "MV1_SKIN_BONE_USE_FRAME_F1",
            offset: i.u32(bone, "UseFrame") as usize,
        };
        assert_eq!(
            use_frame.offset,
            i.u32(HEADER, "SkinBoneUseFrame") as usize + index * 8
        );
        assert_eq!(i.u32(use_frame, "Index"), 1);
        // 1番のフレームは、元の1番、0番の順に使う。
        assert_eq!(i.u32(use_frame, "MatrixIndex"), index as u32);
    }
    let frame = lists.frames[1];
    assert_points(i, frame, "SkinBone", &lists.skin_bones, Some(0));
    assert_points(i, lists.frames[2], "SkinBone", &lists.skin_bones, Some(1));
    let table = i.u32(frame, "UseSkinBone");
    assert_eq!(table, i.u32(HEADER, "FrameUseSkinBone"));
    for (index, bone) in lists.skin_bones[..2].iter().enumerate() {
        assert_eq!(i.u32_at(table as usize + index * 4) as usize, bone.offset);
    }

    // 移動だけの行列には、印を付ける。
    let mut sample = sample::sample();
    let translate = [
        1.0_f32, 0.0, 0.0, 5.0, 0.0, 1.0, 0.0, 6.0, 0.0, 0.0, 1.0, 7.0,
    ];
    sample
        .image
        .set(sample.skin_bones[0], "ModelLocalMatrix", translate);
    let i = &save(&sample.load().unwrap(), &SaveMv1Options::default());
    let bones = common_bones(i);
    assert_eq!(i.u32(bones[1], "ModelLocalMatrixIsTranslateOnly"), 1);
    assert_eq!(i.u32(bones[0], "ModelLocalMatrixIsTranslateOnly"), 0);
    // 3行3列のどの値が違っても、印を付けない。
    for index in [0, 1, 2, 4, 5, 6, 8, 9, 10] {
        let mut matrix = translate;
        matrix[index] = 2.0;
        sample
            .image
            .set(sample.skin_bones[0], "ModelLocalMatrix", matrix);
        let i = &save(&sample.load().unwrap(), &SaveMv1Options::default());
        let bone = common_bones(i)[1];
        assert_eq!(i.u32(bone, "ModelLocalMatrixIsTranslateOnly"), 0, "{index}");
    }
}

fn common_bones(i: &Image) -> Vec<At> {
    lists(i).skin_bones
}

#[test]
fn 位置と重みと法線を設定に従って記録する() {
    let model = sample::sample().load().unwrap();
    let vertices = |options: &SaveMv1Options, len: usize| {
        let i = save(&model, options);
        let frame = lists(&i).frames[1];
        let start = i.u32(frame, "PositionAndNormalData") as usize;
        (
            i.u16(frame, "VertFlag"),
            i.data[start..start + len].to_vec(),
        )
    };
    let positions_16 = bytes![
        [-1.0_f32, 6.0, 2.0, 0.0, 1.0, 59999.0],
        [0_u16, 0, 0],
        [30000_u16, 0, 1],
        [60000_u16, 0, 2],
        [10000_u16, 0, 60000],
    ];
    let positions_32 = bytes![
        [-1.0_f32, 2.0, 1.0],
        [2.0_f32, 2.0, 2.0],
        [5.0_f32, 2.0, 3.0],
        [0.0_f32, 2.0, 60000.0]
    ];
    // どの位置も、重みの後に終わりの印の255がある。
    let weights_16 = [
        &bytes![0_u8, 13107_u16, 1_u8, 52428_u16, 255_u8][..],
        &bytes![1_u8, 65535_u16, 255_u8],
        &[255],
        &bytes![1_u8, 16384_u16, 0_u8, 49151_u16, 255_u8],
    ]
    .concat();
    let weights_8 = [0, 51, 1, 204, 255, 1, 255, 255, 255, 1, 63, 0, 191, 255];
    let normals_8 = bytes![
        [127_i8, 0, 0, 0, 127, 0, 0, 0, 127],
        [0_i8, 0, -127, -127, 0, 0, 0, -127, 0]
    ];
    let normals_16 = bytes![
        [32767_i16, 0, 0, 0, 32767, 0, 0, 0, 32767],
        [0_i16, 0, -32767, -32767, 0, 0, 0, -32767, 0]
    ];

    let expected = [&positions_16[..], &weights_16, &normals_8].concat();
    let actual = vertices(&SaveMv1Options::default(), expected.len());
    assert_eq!(actual, (0x65, expected));
    let options = SaveMv1Options {
        normal_8bit: false,
        ..Default::default()
    };
    let expected = [&positions_16[..], &weights_16, &normals_16].concat();
    assert_eq!(vertices(&options, expected.len()), (0x66, expected));
    let options = SaveMv1Options {
        position_16bit: false,
        ..Default::default()
    };
    let expected = [&positions_32[..], &weights_16, &normals_8].concat();
    assert_eq!(vertices(&options, expected.len()), (0x61, expected));
    let options = SaveMv1Options {
        weight_8bit: true,
        ..Default::default()
    };
    let expected = [&positions_16[..], &weights_8, &normals_8].concat();
    assert_eq!(vertices(&options, expected.len()), (0x45, expected));

    // ボーンも接線もないフレーム。
    let i = save(&model, &SaveMv1Options::default());
    assert_eq!(i.u16(lists(&i).frames[3], "VertFlag"), 0x0d);
}

#[test]
fn シェイプと物理演算の情報を記録する() {
    let model = sample::sample().load().unwrap();
    let i = &save(&model, &SaveMv1Options::default());
    let lists = lists(i);
    let pointed = |at, field, name| At {
        name,
        offset: i.u32(at, field) as usize,
    };
    let header = pointed(HEADER, "Shape", "MV1_FILEHEAD_SHAPE_F1");
    for (field, expected) in [
        ("FrameNum", 1),
        ("DataNum", 2),
        ("MeshNum", 3),
        ("VertexNum", 4),
        ("PressVertexDataSize", 0),
        // シェイプで動くメッシュの、頂点とトライアングルリストの頂点の数。
        ("TargetMeshVertexNum", 7),
        ("ShapeVertexUnitSize", 28),
        ("NormalPositionNum", 0),
        ("SkinPosition4BNum", 3),
        ("SkinPosition8BNum", 3),
        ("SkinPositionFREEBSize", 240),
    ] {
        assert_eq!(i.u32(header, field), expected, "{field}");
    }
    let shapes = i.list(header, ["DataNum", "Data"], "MV1_SHAPE_F1");
    let meshes = i.list(header, ["MeshNum", "Mesh"], "MV1_SHAPE_MESH_F1");
    let frame_shape = pointed(lists.frames[1], "FrameShape", "MV1_FRAME_SHAPE_F1");
    assert_eq!(frame_shape.offset as u32, i.u32(header, "Frame"));
    assert_eq!(i.u32(frame_shape, "ShapeNum"), 2);
    assert_points(i, frame_shape, "Shape", &shapes, Some(0));
    assert_eq!(i.u32(lists.frames[3], "FrameShape"), 0);
    for (index, name, first, num) in [(0, "smile", 0, 1), (1, "blink", 1, 2)] {
        assert_eq!(i.text(shapes[index], "Name"), name);
        assert_points(i, shapes[index], "Container", &lists.frames, Some(1));
        assert_eq!(i.u32(shapes[index], "MeshNum"), num);
        assert_points(i, shapes[index], "Mesh", &meshes, Some(first));
    }
    let vertex_start = i.u32(header, "Vertex") as usize;
    for (index, mesh, first, num) in [(0, 0, 0, 2), (1, 1, 2, 1), (2, 0, 3, 1)] {
        assert_points(i, meshes[index], "TargetMesh", &lists.meshes, Some(mesh));
        assert_eq!(i.u16(meshes[index], "IsVertexPress"), 0);
        assert_eq!(i.u32(meshes[index], "VertexNum"), num);
        assert_eq!(
            i.u32(meshes[index], "Vertex") as usize,
            vertex_start + first * 28
        );
    }
    for (index, target) in [3, 0, 2, 1].into_iter().enumerate() {
        let at = At {
            name: "MV1_SHAPE_VERTEX_F1",
            offset: vertex_start + index * 28,
        };
        let seed = index as f32;
        assert_eq!(i.u32(at, "TargetMeshVertex"), target);
        assert_eq!(
            i.floats(at, "Position"),
            [seed + 1.0, seed + 1.25, seed + 1.5]
        );
        assert_eq!(
            i.floats(at, "Normal"),
            [seed + 5.0, seed + 5.25, seed + 5.5]
        );
    }

    let physics = pointed(HEADER, "Physics", "MV1_FILEHEAD_PHYSICS_F1");
    assert_eq!(i.floats(physics, "WorldGravity"), [-9.8]);
    let bodies = i.list(
        physics,
        ["RigidBodyNum", "RigidBody"],
        "MV1_PHYSICS_RIGIDBODY_F1",
    );
    let joints = i.list(physics, ["JointNum", "Joint"], "MV1_PHYSICS_JOINT_F1");
    assert_eq!([bodies.len(), joints.len()], [2, 1]);
    for (index, &at) in bodies.iter().enumerate() {
        let seed = index as f32 * 20.0;
        assert_eq!(i.text(at, "Name"), format!("body{index}"));
        assert_points(i, at, "TargetFrame", &lists.frames, [Some(2), None][index]);
        assert_eq!(i.u32(at, "RigidBodyGroupIndex"), index as u32 + 3);
        assert_eq!(i.u32(at, "RigidBodyGroupTarget"), 0xfff0 + index as u32);
        assert_eq!(i.u32(at, "ShapeType"), index as u32 + 1);
        // ShapeW、H、D、Position、Rotation、Weight、PosDim、RotDim、Recoil、Friction。
        assert_eq!(
            i.floats(at, "ShapeW"),
            [
                1.0, 1.25, 1.5, 2.0, 2.25, 2.5, 3.0, 3.25, 3.5, 4.0, 5.0, 6.0, 7.0, 8.0
            ]
            .map(|n| n + seed)
        );
        assert_eq!(i.u32(at, "RigidBodyType"), index as u32 + 1);
        assert_eq!(i.u32(at, "NoCopyToBone"), index as u32);
    }
    let at = joints[0];
    assert_eq!(i.text(at, "Name"), "joint");
    assert_points(i, at, "RigidBodyA", &bodies, None);
    assert_points(i, at, "RigidBodyB", &bodies, Some(1));
    let vectors: [f32; 24] = i.floats(at, "Position");
    for (index, value) in vectors.into_iter().enumerate() {
        assert_eq!(value, (index / 3 + 1) as f32 + (index % 3) as f32 * 0.25);
    }

    // ジョイントがなくても、剛体を保存する。
    let mut sample = sample::sample();
    sample.image.set(sample.physics, "JointNum", 0_u32);
    let saved = load(&save_mv1(&sample.load().unwrap(), None, &precise()).unwrap());
    let physics = saved.physics().unwrap();
    assert_eq!([physics.rigid_bodies.len(), physics.joints.len()], [2, 0]);
}

#[test]
fn アニメーションの構造を記録する() {
    let model = sample::sample().load().unwrap();
    let i = &save(&model, &precise());
    let lists = lists(i);
    let table = |field: &str, name, count: usize| -> Vec<At> {
        let start = i.u32(HEADER, field) as usize;
        (0..count)
            .map(|index| At {
                name,
                offset: start + index * size_of(name),
            })
            .collect()
    };
    let anims = table("Anim", "MV1_ANIM_F1", 3);
    let key_sets = table("AnimKeySet", "MV1_ANIM_KEYSET_F1", 4);
    for (index, &at) in lists.anim_sets.iter().enumerate() {
        assert_eq!(i.text(at, "Name"), ["walk", "run"][index]);
        assert_eq!(i.floats(at, "MaxTime"), [30.0 + index as f32]);
        assert_eq!(i.u32(at, "AnimNum"), [2, 1][index]);
        assert_points(i, at, "Anim", &anims, Some([0, 2][index]));
        assert_eq!(i.u32(at, "Flag"), [1, 6][index]);
    }
    for (index, &at) in anims.iter().enumerate() {
        assert_eq!(i.u32(at, "Index"), index as u32);
        assert_points(i, at, "Container", &lists.anim_sets, Some([0, 0, 1][index]));
        assert_eq!(i.u32(at, "TargetFrameIndex"), [1, 2, 4][index]);
        assert_eq!(i.floats(at, "MaxTime"), [10.0 + index as f32]);
        assert_eq!(i.u32(at, "RotateOrder"), [5, 4, 3][index]);
        assert_eq!(i.u32(at, "KeySetNum"), [2, 1, 1][index]);
        assert_points(i, at, "KeySet", &key_sets, Some([0, 2, 3][index]));
    }
    let contents = [
        bytes![2_u8, 0.0_f32, 12.5_f32, vector(1.0), vector(2.0)],
        bytes![1_u16, 0.75_f32],
        bytes![
            2_u8,
            1.5_f32,
            0.5_f32,
            [0.0_f32, 0.25, 0.5, 0.75],
            [1.0_f32, 0.0, 0.0, 0.5]
        ],
        bytes![std::array::from_fn::<f32, 12, _>(|n| n as f32)],
    ];
    for (index, (&at, content)) in key_sets.iter().zip(contents).enumerate() {
        assert_eq!(i.u8(at, "Type"), [1, 5, 0, 2][index]);
        assert_eq!(i.u8(at, "DataType"), [10, 18, 0, 15][index]);
        assert_eq!(i.u16(at, "Flag"), [0x2, 0x1, 0xa, 0x1][index]);
        let start = i.u32(at, "KeyData") as usize;
        assert_eq!(&i.data[start..start + content.len()], content);
    }
}

/// 最初のキーを`key_type`などで置き換えて保存し、フラグとデータを返す。
fn save_key(
    key_type: u8,
    data_type: u8,
    flag: u16,
    data: &[u8],
    len: usize,
    anim_16bit: bool,
) -> (u16, Vec<u8>) {
    let mut sample = sample::sample();
    let key_set = sample.key_sets[0];
    set_key(&mut sample.image, key_set, key_type, data_type, flag, data);
    let options = SaveMv1Options {
        anim_16bit,
        ..Default::default()
    };
    let i = save(&sample.load().unwrap(), &options);
    let at = At {
        name: "MV1_ANIM_KEYSET_F1",
        offset: i.u32(HEADER, "AnimKeySet") as usize,
    };
    assert_eq!(
        [i.u8(at, "Type"), i.u8(at, "DataType")],
        [key_type, data_type]
    );
    let start = i.u32(at, "KeyData") as usize;
    (i.u16(at, "Flag"), i.data[start..start + len].to_vec())
}

#[test]
fn キーの時刻を短い形式で記録する() {
    // 個数の後ろの、入力の時刻、記録する時刻、記録するフラグ。
    let cases: [(u16, Vec<u8>, u16, Vec<u8>); 6] = [
        (0x0a, bytes![0.0_f32, 1.0_f32], 0x6a, bytes![1_u16]),
        (
            0x0a,
            bytes![65535.0_f32, 0.5_f32],
            0x1a,
            bytes![65535_u16, 0.5_f32],
        ),
        (
            0x0a,
            bytes![-1.0_f32, 65535.0_f32],
            0x4a,
            bytes![-1.0_f32, 65535_u16],
        ),
        (
            0x0a,
            bytes![65536.0_f32, 65536.0_f32],
            0x0a,
            bytes![65536.0_f32, 65536.0_f32],
        ),
        (
            0x0a,
            bytes![1e-7_f32, 2.0_f32],
            0x4a,
            bytes![1e-7_f32, 2_u16],
        ),
        // 32ビットで記録する時刻は、そのまま。
        (
            0x02,
            bytes![1.5_f32, 4.0_f32],
            0x02,
            bytes![1.5_f32, 4.0_f32],
        ),
    ];
    for (flag, times, saved_flag, saved) in cases {
        let keys = bytes![[7.0_f32, 8.0]];
        let data = [&[2], &times[..], &keys].concat();
        let expected = [&[2], &saved[..], &keys].concat();
        let actual = save_key(5, 11, flag, &data, expected.len(), false);
        assert_eq!(actual, (saved_flag, expected));
    }
    // 0でない時刻の、1つだけのキー。
    let data = bytes![1_u8, 9.5_f32, 7.0_f32];
    assert_eq!(save_key(5, 11, 0x02, &data, 9, false), (0x02, data));
    // 時刻が0なら省く。
    let data = bytes![1_u8, 0.0_f32, 7.0_f32];
    assert_eq!(
        save_key(5, 11, 0x02, &data, 4, false),
        (0x01, bytes![7.0_f32])
    );
}

#[test]
fn キーの個数を短い形式で記録する() {
    for (num, flag, header) in [
        (0, 0x6a, bytes![0_u8]),
        (255, 0x6a, bytes![255_u8]),
        (256, 0x6c, bytes![256_u16]),
        (65535, 0x6c, bytes![65535_u16]),
        (65536, 0x68, bytes![65536_u32]),
    ] {
        let keys = vec![0; num as usize * 4];
        let data = [&bytes![num as u32, 0.0_f32, 1.0_f32][..], &keys].concat();
        let expected = [&header[..], &bytes![1_u16], &keys].concat();
        let actual = save_key(5, 11, 0x08, &data, expected.len(), false);
        assert_eq!(actual.0, flag, "{num}");
        assert!(actual.1 == expected, "{num}");
    }
}

#[test]
fn キーを16ビットで記録する() {
    // 時刻は0から60で、刻みは0.001。値の最小は-3なので、-10から。刻みは15/60000以上の0.0003。
    let data = bytes![2_u8, [0.0_f32, 60.0], [-3.0_f32, 5.0]];
    let expected = bytes![
        2_u8,
        [0x80_u8, 0xb1],
        [0_u16, 60000],
        [0x41_u8, 0xc3],
        [23333_u16, 50000]
    ];
    let actual = save_key(5, 11, 0x02, &data, expected.len(), true);
    assert_eq!(actual, (0x182, expected));

    // 角度。0から2πに収まれば最小を0、そうでなくても-πからπに収まれば最小を-πにする。
    let angles = |values: [f32; 3]| bytes![1_u8, 0.0_f32, values];
    for (values, flag, expected) in [
        ([0.0, PI, TAU], 0x501, [0_u16, 32768, 65535]),
        ([0.0, 1.0, 2.0], 0x501, [0, 10430, 20860]),
        ([-PI, 0.0, PI], 0x301, [0, 32768, 65535]),
    ] {
        let actual = save_key(1, 0, 0x02, &angles(values), 6, true);
        assert_eq!(actual, (flag, bytes![expected]));
    }
    // どちらにも収まらない、1つだけの角度。
    let values = [-1.0, 0.0, 4.0];
    let actual = save_key(1, 0, 0x02, &angles(values), 12, true);
    assert_eq!(actual, (0x001, bytes![values]));
    // 角度でなければ、範囲に収まっても角度として記録しない。
    let actual = save_key(1, 10, 0x02, &angles([0.0, 1.0, 2.0]), 12, true);
    assert_eq!(actual, (0x001, bytes![[0.0_f32, 1.0, 2.0]]));

    // 広すぎる範囲や有限でない値は、32ビットで記録する。
    for value in [1e13, f32::INFINITY, f32::NAN] {
        let data = bytes![2_u8, [0.0_f32, 1.0], [0.0_f32, value]];
        let (flag, _) = save_key(5, 11, 0x02, &data, 4, true);
        assert_eq!(flag, 0x082, "{value}");
    }
}

#[test]
fn 保存して読み直すと同じモデルになる() {
    let model = sample::sample().load().unwrap();
    // ボーンの並び替えは1回で済むので、2回目の保存からは全てが一致する。
    let file = save_mv1(&model, None, &precise()).unwrap();
    let first = load(&file);
    assert_eq!(first.name(), "見本");
    assert_eq!(first.materials(), model.materials());
    assert_eq!(first.textures(), model.textures());
    assert_eq!(first.lights(), model.lights());
    assert_eq!(first.meshes(), model.meshes());
    assert_eq!(first.triangle_lists(), model.triangle_lists());
    assert_eq!(first.shapes(), model.shapes());
    assert_eq!(first.anim_sets(), model.anim_sets());
    assert_eq!(first.physics(), model.physics());
    assert_eq!(first.right_hand(), model.right_hand());
    assert_eq!(
        first.material_number_order_draw(),
        model.material_number_order_draw()
    );
    for (first, original) in first.frames().iter().zip(model.frames()) {
        let bones = |model: &ModelData, frame: &Frame| -> Vec<_> {
            let bones = frame.use_skin_bones.iter();
            bones.map(|&bone| model.skin_bones()[bone]).collect()
        };
        assert_eq!(bones(&load(&file), first), bones(&model, original));
        // 1を超える法線だけは、端の値になる。
        let normals = original.normals.iter().map(|normal| {
            let clamp = |v: Vector| Vector::new(v.x.min(1.0), v.y.min(1.0), v.z.min(1.0));
            Normal {
                normal: clamp(normal.normal),
                ..*normal
            }
        });
        for (actual, expected) in first.normals.iter().zip(normals) {
            assert!((actual.normal - expected.normal).size() < 1e-4);
        }
        let expected = Frame {
            use_skin_bones: first.use_skin_bones.clone(),
            normals: first.normals.clone(),
            ..original.clone()
        };
        assert_eq!(*first, expected);
    }
    assert_eq!(save_mv1(&first, None, &precise()).unwrap(), file);

    // 少ないビット数で記録しても、2回目からは変わらない。
    let options = SaveMv1Options {
        weight_8bit: true,
        ..Default::default()
    };
    let first = load(&save_mv1(&model, None, &options).unwrap());
    let second = load(&save_mv1(&first, None, &options).unwrap());
    assert_eq!(first, second);
}

/// 頂点が多いモデルを、`SourceModel`から作る。
fn grid(size: usize) -> ModelData {
    let corner = |x: usize, y: usize| SourceCorner {
        position: y * size + x,
        ..Default::default()
    };
    SourceModel {
        frames: vec![SourceFrame {
            meshes: vec![SourceMesh {
                positions: (0..size * size)
                    .map(|n| Vector::new((n % size) as f32, (n / size) as f32, 0.0).into())
                    .collect(),
                faces: (0..(size - 1) * (size - 1))
                    .map(|n| {
                        let [x, y] = [n % (size - 1), n / (size - 1)];
                        SourceFace {
                            material: 0,
                            corners: vec![
                                corner(x, y),
                                corner(x, y + 1),
                                corner(x + 1, y + 1),
                                corner(x + 1, y),
                            ],
                        }
                    })
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        }],
        materials: sample::expected_materials()[1..].to_vec(),
        ..Default::default()
    }
    .build(&LoadModelOptions::default())
    .unwrap()
}

#[test]
fn 番号の大きさを個数に合わせる() {
    // 256、65536を境に、番号の大きさが変わる。
    for (size, position_type, list_flags) in [
        (16, 1, [0].as_slice()),
        (17, 2, &[0x5]),
        // 最後のリストは、残りの少ない頂点だけを使う。
        (257, 3, &[0x2, 0x5, 0x6]),
    ] {
        let model = grid(size);
        let i = save(&model, &SaveMv1Options::default());
        let lists = lists(&i);
        assert_eq!(
            i.u32(lists.meshes[0], "VertFlag") & 3,
            position_type,
            "{size}"
        );
        let mut flags: Vec<_> = lists
            .triangle_lists
            .iter()
            .map(|&list| i.u16(list, "Flag"))
            .collect();
        flags.sort_unstable();
        flags.dedup();
        assert_eq!(flags, list_flags, "{size}");
        let file = save_mv1(&model, None, &precise()).unwrap();
        let loaded = load(&file);
        assert_eq!(loaded.meshes(), model.meshes());
        assert_eq!(loaded.triangle_lists(), model.triangle_lists());
        assert_eq!(loaded.frames()[0].positions, model.frames()[0].positions);
    }
}

/// 1枚の三角形で、頂点の位置ごとに`edit`で内容を変えたモデル。
fn triangle(
    edit: impl Fn(usize, &mut SourcePosition),
    uvs: [[f32; 2]; 3],
    bones: usize,
) -> ModelData {
    let mut positions: Vec<SourcePosition> = (0..3)
        .map(|n| Vector::new(n as f32, (n * n) as f32, 0.0).into())
        .collect();
    for (index, position) in positions.iter_mut().enumerate() {
        edit(index, position);
    }
    let corners = (0..3)
        .map(|index| SourceCorner {
            position: index,
            uvs: vec![index],
            ..Default::default()
        })
        .collect();
    SourceModel {
        frames: vec![SourceFrame {
            meshes: vec![SourceMesh {
                positions,
                uv_sets: vec![uvs.to_vec()],
                faces: vec![SourceFace {
                    material: 0,
                    corners,
                }],
                bones: (0..bones)
                    .map(|frame| SkinBone {
                        frame,
                        model_local_matrix: Matrix::IDENTITY,
                    })
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        }]
        .into_iter()
        .chain((1..bones).map(|_| SourceFrame::default()))
        .collect(),
        materials: sample::expected_materials()[1..].to_vec(),
        ..Default::default()
    }
    .build(&LoadModelOptions::default())
    .unwrap()
}

#[test]
fn テクスチャ座標を値の範囲に合う形式で記録する() {
    for (value, is_16bit) in [
        (0.0, true),
        (1.0, true),
        (-0.5, false),
        (-0.0001, false),
        (1.0001, false),
    ] {
        let uvs = [[value, 0.0], [0.0, 1.0], [1.0, 0.5]];
        let model = triangle(|_, _| (), uvs, 0);
        let file = save_mv1(&model, None, &SaveMv1Options::default()).unwrap();
        let i = Image::open(&file);
        let flag = i.u32(lists(&i).meshes[0], "VertFlag");
        assert_eq!(flag & 0x10 != 0, is_16bit, "{value}");
        let loaded = load(&file).meshes()[0].uvs.clone();
        for (actual, expected) in loaded.iter().flatten().zip(uvs.iter().flatten()) {
            // 16ビットの刻みの半分までずれる。
            let tolerance = if is_16bit { 0.5 / 65535.0 } else { 0.0 };
            assert!((actual - expected).abs() <= tolerance * 1.01);
        }
    }
}

#[test]
fn 頂点のないメッシュを記録する() {
    let model = SourceModel {
        frames: vec![SourceFrame {
            meshes: vec![SourceMesh {
                materials: vec![0],
                ..Default::default()
            }],
            ..Default::default()
        }],
        materials: sample::expected_materials()[1..].to_vec(),
        ..Default::default()
    }
    .build(&LoadModelOptions::default())
    .unwrap();
    let i = save(&model, &SaveMv1Options::default());
    let mesh = lists(&i).meshes[0];
    assert_eq!(i.u32(mesh, "VertexNum"), 0);
    assert_eq!(i.u32(mesh, "TriangleListNum"), 0);
    // 全ての頂点に共通の色の印があると、DxLibは、頂点がなくても色を読む。
    assert_eq!(i.u32(mesh, "VertFlag") & 0x20, 0);
}

#[test]
fn 輪郭線の倍率が0より大きければ描く() {
    let scales = [0.5, 0.0, 1.0];
    let model = triangle(
        |index, position| position.toon_outline_scale = scales[index],
        [[0.0; 2]; 3],
        0,
    );
    let file = save_mv1(&model, None, &SaveMv1Options::default()).unwrap();
    let loaded = load(&file);
    let vertices = &loaded.meshes()[0].vertices;
    let actual: Vec<_> = vertices.iter().map(|v| v.toon_outline_scale).collect();
    // 記録できるのは、描くかどうかだけ。
    assert_eq!(actual, [1.0, 0.0, 1.0]);
}

#[test]
fn ボーンの番号の大きさを個数に合わせる() {
    // 255番は8ビットの番号の終わりを表すので、256本からは16ビットにする。
    for (num, flag) in [(255, 0), (256, 0x10)] {
        let model = triangle(
            |index, position| {
                position.weights = (0..num)
                    .filter(|bone| bone % 3 == index)
                    .map(|bone| BoneWeight { bone, weight: 1.0 })
                    .collect();
            },
            [[0.0; 2]; 3],
            num,
        );
        let file = save_mv1(&model, None, &SaveMv1Options::default()).unwrap();
        let i = Image::open(&file);
        assert_eq!(i.u16(lists(&i).frames[0], "VertFlag") & 0x10, flag);
        let bones = |model: &ModelData| -> Vec<Vec<usize>> {
            let frame = &model.frames()[0];
            frame
                .positions
                .iter()
                .map(|position| frame.weights(position).iter().map(|w| w.bone).collect())
                .collect()
        };
        assert_eq!(bones(&model).concat().len(), num);
        assert_eq!(bones(&load(&file)), bones(&model));
    }
}

#[test]
fn 空の名前も1つずつ記録する() {
    // DxLibは、名前ごとに終わりの0も含めて写し、写す先を文字列の領域の大きさから確保する。
    let num = 100;
    let model = SourceModel {
        frames: vec![SourceFrame::default(); num],
        textures: vec![Texture {
            name: String::new(),
            color_file_path: None,
            alpha_file_path: Some("a".to_owned()),
            ..sample::expected_textures()[2].clone()
        }],
        ..Default::default()
    }
    .build(&LoadModelOptions::default())
    .unwrap();
    let i = &save(&model, &SaveMv1Options::default());
    let lists = lists(i);
    let mut offsets: Vec<_> = lists.frames.iter().map(|&at| i.u32(at, "Name")).collect();
    offsets.push(i.u32(lists.textures[0], "Name"));
    offsets.push(i.u32(lists.textures[0], "AlphaFilePath"));
    offsets.dedup();
    assert_eq!(offsets.len(), num + 2);
    assert!(offsets.is_sorted());
    assert!(i.u32(HEADER, "StringSize") as usize >= num + 3);
    // ないファイル名は、0で表す。
    assert_eq!(i.u32(lists.textures[0], "ColorFilePath"), 0);
}

#[test]
fn 深いフレームで記録できる大きさを超えればエラーにする() {
    // 変更の管理の表は、フレームの数の2乗に比例して大きくなる。
    let model = SourceModel {
        frames: (0..200_000_usize)
            .map(|index| SourceFrame {
                parent: index.checked_sub(1),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
    .build(&LoadModelOptions::default())
    .unwrap();
    assert!(matches!(
        save_mv1(&model, None, &SaveMv1Options::default()),
        Err(ModelError::TooLarge { .. })
    ));
}

#[test]
fn 位置を16ビットで表せなければ32ビットで記録する() {
    for value in [f32::INFINITY, f32::NAN, f32::MAX] {
        let mut sample = sample::sample();
        let data = sample.image.push(&bytes![
            vector(1.0),
            [-value, 0.0, 0.0],
            [value, 0.0, 0.0],
            vector(0.5)
        ]);
        sample
            .image
            .set(sample.frames[3], "PositionAndNormalData", data);
        let model = sample.load().unwrap();
        let i = save(&model, &SaveMv1Options::default());
        let frames = lists(&i).frames;
        assert_eq!(i.u16(frames[3], "VertFlag"), 0x09, "{value}");
        assert_eq!(i.u16(frames[1], "VertFlag"), 0x65);
    }
}

#[test]
fn メッシュかアニメーションだけを保存する() {
    let model = sample::sample().load().unwrap();
    let options = SaveMv1Options {
        save_type: SaveMv1Type::Mesh,
        ..precise()
    };
    let i = save(&model, &options);
    for field in ["AnimSetNum", "AnimNum", "AnimKeySetNum", "AnimKeyDataSize"] {
        assert_eq!(i.u32(HEADER, field), 0, "{field}");
    }
    let mesh = load(&save_mv1(&model, None, &options).unwrap());
    assert!(mesh.anim_sets().is_empty());
    assert_eq!(mesh.meshes(), model.meshes());
    assert_eq!(mesh.shapes(), model.shapes());

    let options = SaveMv1Options {
        save_type: SaveMv1Type::Anim,
        ..precise()
    };
    let i = save(&model, &options);
    for field in [
        "MeshNum",
        "MaterialNum",
        "TextureNum",
        "LightNum",
        "SkinBoneNum",
        "TriangleListNum",
        "VertexDataSize",
        "Physics",
    ] {
        assert_eq!(i.u32(HEADER, field), 0, "{field}");
    }
    let shape = At {
        name: "MV1_FILEHEAD_SHAPE_F1",
        offset: i.u32(HEADER, "Shape") as usize,
    };
    assert_eq!(i.u32(shape, "MeshNum"), 0);
    assert_eq!(i.u32(shape, "ShapeVertexUnitSize"), 0);
    let anim = load(&save_mv1(&model, None, &options).unwrap());
    assert_eq!(anim.anim_sets(), model.anim_sets());
    let names = |model: &ModelData| -> Vec<_> {
        model
            .shapes()
            .iter()
            .map(|shape| shape.name.clone())
            .collect()
    };
    assert_eq!(names(&anim), names(&model));
    for (index, (actual, original)) in anim.frames().iter().zip(model.frames()).enumerate() {
        let expected = Frame {
            meshes: 0..0,
            use_skin_bones: Vec::new(),
            light: None,
            positions: Vec::new(),
            bone_weights: Vec::new(),
            normals: Vec::new(),
            has_tangent_binormal: false,
            ..original.clone()
        };
        assert_eq!(*actual, expected, "{index}");
    }
}

/// フレームの名前と親、1つのキーで動かすフレームの番号だけのモデル。
fn skeleton(frames: &[(&str, Option<usize>)], targets: &[usize]) -> ModelData {
    SourceModel {
        frames: frames
            .iter()
            .map(|&(name, parent)| SourceFrame {
                name: name.to_owned(),
                parent,
                ..Default::default()
            })
            .collect(),
        anim_sets: vec![AnimSet {
            anims: targets
                .iter()
                .map(|&frame| Anim {
                    frame,
                    max_time: frame as f32,
                    rotate_order: RotationOrder::Xyz,
                    key_sets: Vec::new(),
                })
                .collect(),
            ..Default::default()
        }],
        ..Default::default()
    }
    .build(&LoadModelOptions::default())
    .unwrap()
}

fn anim_frames(model: &ModelData) -> Vec<usize> {
    let anims = model.anim_sets().iter().flat_map(|set| &set.anims);
    anims.map(|anim| anim.frame).collect()
}

#[test]
fn 別のモデルのアニメーションを保存する() {
    let model = skeleton(
        &[
            ("other", None),
            ("root", None),
            ("left", Some(1)),
            ("hand", Some(2)),
            ("right", Some(1)),
            ("hand", Some(4)),
        ],
        &[0],
    );
    let source = skeleton(
        &[
            ("root", None),
            ("right", Some(0)),
            ("hand", Some(1)),
            ("left", Some(0)),
        ],
        &[0, 2, 3],
    );
    let save = |source: &ModelData, anim_name_check| {
        let options = SaveMv1Options {
            anim_name_check,
            ..Default::default()
        };
        save_mv1(&model, Some(source), &options)
    };
    // 名前で対応させると、同じ名前のフレームも、親で区別する。
    let saved = load(&save(&source, true).unwrap());
    assert_eq!(anim_frames(&saved), [1, 5, 2]);
    assert_eq!(saved.anim_sets()[0].anims[1].max_time, 2.0);
    assert_eq!(saved.frames().len(), 6);

    // 順番で対応させると、最上位の最初のフレームどうしが対応し、その子がない。
    assert_eq!(
        save(&source, false),
        Err(ModelError::AnimTargetNotFound {
            name: "hand".to_owned()
        })
    );
    let ordered = skeleton(
        &[
            ("a", None),
            ("b", None),
            ("c", Some(1)),
            ("d", Some(1)),
            ("e", Some(3)),
        ],
        &[0, 1, 4],
    );
    let saved = load(&save(&ordered, false).unwrap());
    assert_eq!(anim_frames(&saved), [0, 1, 5]);
    assert_eq!(
        save(&ordered, true),
        Err(ModelError::AnimTargetNotFound {
            name: "a".to_owned()
        })
    );
    // 同じ親を持つ同じ名前のフレームは、最初の1つだけが、最初の1つと対応する。
    let frames = [("root", None), ("hand", Some(0)), ("hand", Some(0))];
    let twins = |target| {
        save_mv1(
            &skeleton(&frames, &[]),
            Some(&skeleton(&frames, &[target])),
            &SaveMv1Options::default(),
        )
    };
    assert_eq!(anim_frames(&load(&twins(1).unwrap())), [1]);
    assert_eq!(
        twins(2),
        Err(ModelError::AnimTargetNotFound {
            name: "hand".to_owned()
        })
    );
    // 対象のないフレームでも、アニメーションがなければ問題にしない。
    let partial = skeleton(&[("root", None), ("missing", Some(0))], &[0]);
    assert_eq!(anim_frames(&load(&save(&partial, true).unwrap())), [1]);

    // メッシュだけの保存では、アニメーションを調べない。
    let options = SaveMv1Options {
        save_type: SaveMv1Type::Mesh,
        ..Default::default()
    };
    assert!(save_mv1(&model, Some(&ordered), &options).is_ok());
}

#[test]
fn 別のモデルのシェイプのアニメーションを保存する() {
    let model = |names: &[&str], target: usize| {
        let mesh = SourceMesh {
            shapes: names
                .iter()
                .map(|name| SourceShape {
                    name: (*name).to_owned(),
                    vertices: Vec::new(),
                })
                .collect(),
            ..Default::default()
        };
        SourceModel {
            frames: vec![SourceFrame {
                name: "face".to_owned(),
                meshes: vec![mesh],
                ..Default::default()
            }],
            anim_sets: vec![AnimSet {
                anims: vec![Anim {
                    frame: 0,
                    max_time: 0.0,
                    rotate_order: RotationOrder::Xyz,
                    key_sets: vec![AnimKeySet {
                        target: AnimTarget::Shape(target),
                        times: AnimTimes::Keys(vec![0.0]),
                        keys: AnimKeys::Linear(vec![1.0]),
                    }],
                }],
                ..Default::default()
            }],
            ..Default::default()
        }
        .build(&LoadModelOptions::default())
        .unwrap()
    };
    let target = model(&["a", "b", "c"], 0);
    let source = model(&["c", "b", "a", "d"], 0);
    let save = |source: &ModelData, anim_name_check| {
        let options = SaveMv1Options {
            anim_name_check,
            ..Default::default()
        };
        save_mv1(&target, Some(source), &options)
            .map(|file| load(&file).anim_sets()[0].anims[0].key_sets[0].target)
    };
    assert_eq!(save(&source, true), Ok(AnimTarget::Shape(2)));
    assert_eq!(save(&source, false), Ok(AnimTarget::Shape(0)));
    let source = model(&["c", "b", "a", "d"], 3);
    for name_check in [true, false] {
        assert_eq!(
            save(&source, name_check),
            Err(ModelError::AnimTargetNotFound {
                name: "d".to_owned()
            })
        );
    }
}

#[test]
fn 最上位のフレームを除いて保存する() {
    // 2番目の最上位のフレームを除き、1番のフレームだけを子にする。
    let mut sample = sample::sample();
    let i = &mut sample.image;
    let frames = sample.frames.clone();
    for index in [3, 4] {
        i.point(frames[index], "Parent", frames[1]);
    }
    let model = sample.load().unwrap();
    let with_name = |name: &str| SaveMv1Options {
        not_save_top_frame_name: Some(name.to_owned()),
        ..precise()
    };
    let saved = load(&save_mv1(&model, None, &with_name("root")).unwrap());
    assert_eq!(
        saved
            .frames()
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["体", "腕", "static", "second"]
    );
    let parents: Vec<_> = saved.frames().iter().map(|frame| frame.parent).collect();
    assert_eq!(parents, [None, Some(0), Some(0), Some(0)]);
    let frames_of_meshes: Vec<_> = saved.meshes().iter().map(|mesh| mesh.frame).collect();
    assert_eq!(frames_of_meshes, [0, 0, 2]);
    assert_eq!(saved.lights()[0].frame, 1);
    let bones: Vec<_> = saved.skin_bones().iter().map(|bone| bone.frame).collect();
    assert_eq!(bones, [0, 1]);
    assert!(saved.shapes().iter().all(|shape| shape.frame == 0));
    assert_eq!(anim_frames(&saved), [0, 1, 3]);
    let bodies = &saved.physics().unwrap().rigid_bodies;
    assert_eq!(bodies[0].target_frame, Some(1));
    assert_eq!(bodies[1].target_frame, None);

    // 名前が違えば除かない。既定では、名前が空のフレームも除かない。
    let saved = load(&save_mv1(&model, None, &with_name("Root")).unwrap());
    assert_eq!(saved.frames().len(), 5);
    let unnamed = skeleton(&[("", None), ("child", Some(0))], &[0, 1]);
    let saved = load(&save_mv1(&unnamed, None, &precise()).unwrap());
    assert_eq!(saved.frames().len(), 2);
    // 除いたフレームを動かすアニメーションは保存しない。
    let saved = load(&save_mv1(&unnamed, None, &with_name("")).unwrap());
    assert_eq!(saved.frames().len(), 1);
    assert_eq!(anim_frames(&saved), [0]);

    // 最上位が2つか、子が1つでなければ除かない。
    for frames in [
        &[("a", None), ("b", Some(0)), ("c", None)][..],
        &[("a", None), ("b", Some(0)), ("c", Some(0))],
        &[("a", None)],
    ] {
        let model = skeleton(frames, &[]);
        let saved = load(&save_mv1(&model, None, &with_name("a")).unwrap());
        assert_eq!(saved.frames().len(), frames.len());
    }
    let empty = save_mv1(&ModelData::default(), None, &with_name("")).unwrap();
    assert!(load(&empty).frames().is_empty());

    // ほかの要素が使うフレームは除かない。
    type Edit = fn(&mut sample::Sample);
    let edits: [Edit; 3] = [
        |s| s.image.set(s.skin_bones[0], "BoneFrame", 0_u32),
        |s| s.image.point(s.bodies[0], "TargetFrame", s.frames[0]),
        |s| s.image.set(s.lights[0], "FrameIndex", 0_u32),
    ];
    for edit in edits {
        let mut sample = sample::sample();
        for index in [3, 4] {
            sample
                .image
                .point(sample.frames[index], "Parent", sample.frames[1]);
        }
        edit(&mut sample);
        let model = sample.load().unwrap();
        let saved = load(&save_mv1(&model, None, &with_name("root")).unwrap());
        assert_eq!(saved.frames().len(), 5);
    }
}

#[test]
fn 記録できない番号をエラーにする() {
    // スフィアマップのテクスチャの番号は、符号付きの16ビット。
    for (index, is_valid) in [(32767, true), (32768, false)] {
        let mut material = sample::expected_materials()[1].clone();
        material.toon.sphere_map_texture = Some(index);
        let model = SourceModel {
            materials: vec![material],
            textures: vec![sample::expected_textures()[2].clone(); 32769],
            ..Default::default()
        }
        .build(&LoadModelOptions::default())
        .unwrap();
        let saved = save_mv1(&model, None, &SaveMv1Options::default());
        assert_eq!(saved.is_ok(), is_valid, "{index}");
        if !is_valid {
            assert!(matches!(saved, Err(ModelError::TooLarge { .. })));
        }
    }
}

#[test]
fn 回転の順序を全て区別して記録する() {
    let mut sample = sample::sample();
    for order in 0..6_u32 {
        sample.image.set(sample.frames[0], "RotateOrder", order);
        let model = sample.load().unwrap();
        let i = save(&model, &precise());
        assert_eq!(i.u32(lists(&i).frames[0], "RotateOrder"), order);
    }
}

#[test]
fn 値の変わらないキーを線形補間するキーとして保存する() {
    let model = |target, keys| {
        let set = AnimSet {
            max_time: 2.0,
            anims: vec![Anim {
                frame: 0,
                max_time: 2.0,
                rotate_order: RotationOrder::Xyz,
                key_sets: vec![AnimKeySet {
                    target,
                    times: AnimTimes::Keys(vec![0.0, 0.5, 2.0]),
                    keys,
                }],
            }],
            ..Default::default()
        };
        let source = SourceModel {
            frames: vec![SourceFrame::default()],
            anim_sets: vec![set],
            ..Default::default()
        };
        source.build(&LoadModelOptions::default()).unwrap()
    };
    let values = vec![1.0, 0.0, 1.5];
    // 16ビットの回転は、角度として記録する。
    for target in [AnimTarget::Other, AnimTarget::RotateX] {
        for options in [precise(), SaveMv1Options::default()] {
            let [flat, linear] = [AnimKeys::Flat, AnimKeys::Linear]
                .map(|keys| save_mv1(&model(target, keys(values.clone())), None, &options));
            assert_eq!(flat.unwrap(), linear.unwrap());
        }
    }
    let file = save_mv1(
        &model(AnimTarget::Other, AnimKeys::Flat(values.clone())),
        None,
        &precise(),
    )
    .unwrap();
    let loaded = load(&file);
    let keys = &loaded.anim_sets()[0].anims[0].key_sets[0].keys;
    assert_eq!(*keys, AnimKeys::Linear(values));
}
