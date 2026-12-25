//! Xファイルの保存の試験です。
//!
//! 期待値は、Xファイルの仕様と、原典の`MV1SaveModelToXFile`が書く内容から決めます。

use dxrust_core::{
    CharCodeFormat,
    ColorF,
    math::{Matrix, MatrixD, Quaternion, RotationOrder, Vector},
};
use dxrust_model::*;

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn options() -> LoadModelOptions {
    LoadModelOptions::default()
}

fn build(model: SourceModel) -> ModelData {
    model.build(&options()).unwrap()
}

fn try_save(model: &ModelData) -> Result<Vec<u8>, ModelError> {
    save_x(model, None, &SaveXOptions::default())
}

/// 保存した内容。字下げは除く。
#[track_caller]
fn save(model: &ModelData) -> String {
    let file = try_save(model).unwrap();
    let text = CharCodeFormat::ShiftJis.decode(&file).unwrap();
    text.lines()
        .map(|line| line.trim_start().to_owned() + "\n")
        .collect()
}

#[track_caller]
fn reload(model: &ModelData) -> ModelData {
    load_x(&try_save(model).unwrap(), model.name(), &options()).unwrap()
}

fn frame(name: &str, parent: Option<usize>) -> SourceFrame {
    SourceFrame {
        name: name.to_owned(),
        parent,
        ..Default::default()
    }
}

fn material(name: &str) -> Material {
    Material {
        name: name.to_owned(),
        ..Default::default()
    }
}

fn texture(path: Option<&str>) -> Texture {
    Texture {
        name: String::new(),
        color_file_path: path.map(str::to_owned),
        alpha_file_path: None,
        bump_image_next_pixel_length: None,
        address_mode_u: AddressMode::Wrap,
        address_mode_v: AddressMode::Wrap,
        filter_mode: FilterMode::Anisotropic,
        reverse: false,
        bmp32_all_zero_alpha_to_xrgb8: false,
        scale: [1.0, 1.0],
    }
}

fn weight(bone: usize, weight: f32) -> BoneWeight {
    BoneWeight { bone, weight }
}

/// 座標のX成分が`x`から始まる、`material`番の材質の三角形。
fn triangle(x: f32, material: usize) -> SourceMesh {
    SourceMesh {
        positions: [f(x, 0.0, 0.0), f(x, 1.0, 0.0), f(x + 1.0, 0.0, 0.5)]
            .map(Into::into)
            .to_vec(),
        normals: vec![f(0.0, 0.0, -1.0)],
        materials: vec![material],
        faces: vec![SourceFace {
            material,
            corners: (0..3)
                .map(|position| SourceCorner {
                    position,
                    ..Default::default()
                })
                .collect(),
        }],
        ..Default::default()
    }
}

/// 座標のX成分が`x`のテクスチャ座標を付ける。
fn with_uv(mut mesh: SourceMesh, u: f32) -> SourceMesh {
    mesh.uv_sets = vec![vec![[u, 0.0], [u, 1.0], [u, 0.25]]];
    for (index, corner) in mesh.faces[0].corners.iter_mut().enumerate() {
        corner.uvs = vec![index];
    }
    mesh
}

fn key_set(target: AnimTarget, times: &[f32], keys: AnimKeys) -> AnimKeySet {
    AnimKeySet {
        target,
        times: AnimTimes::Keys(times.to_vec()),
        keys,
    }
}

/// `frame`番目のフレームを動かすアニメーション。
fn anim(frame: usize, key_sets: Vec<AnimKeySet>) -> Anim {
    let last = |key_set: &AnimKeySet| key_set.time(key_set.keys.len().saturating_sub(1));
    Anim {
        frame,
        max_time: key_sets.iter().filter_map(last).fold(0.0, f32::max),
        rotate_order: RotationOrder::Xyz,
        key_sets,
    }
}

fn anim_set(name: &str, anims: Vec<Anim>) -> AnimSet {
    AnimSet {
        name: name.to_owned(),
        max_time: anims.iter().map(|anim| anim.max_time).fold(0.0, f32::max),
        anims,
        ..Default::default()
    }
}

/// `time`での、フレームごとの行列。
fn pose(model: &ModelData, set: usize, time: f32) -> Vec<MatrixD> {
    let mut playback = AnimPlayback::new(model, model, set, false);
    playback.set_time(time);
    model.anim_local_matrices(&[(&playback, model)])
}

#[track_caller]
fn assert_near(actual: &[MatrixD], expected: &[MatrixD]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        for (actual, expected) in (actual.m.as_flattened().iter()).zip(expected.m.as_flattened()) {
            assert!((actual - expected).abs() < 1e-6, "{actual} {expected}");
        }
    }
}

/// 全ての種類の内容を持つモデル。
fn full() -> ModelData {
    let mut skinned = with_uv(triangle(0.0, 1), 0.5);
    skinned.bones = [(1, 0.25), (0, 2.0)]
        .map(|(frame, x)| {
            let mut matrix = Matrix::IDENTITY;
            matrix.m[3][0] = x;
            SkinBone {
                frame,
                model_local_matrix: matrix,
            }
        })
        .to_vec();
    skinned.positions[0].weights = vec![weight(0, 0.75), weight(1, 0.25)];
    skinned.positions[1].weights = vec![weight(1, 1.0)];
    skinned.positions[2].weights = vec![weight(0, 1.0)];
    let mut red = material("赤 い");
    red.diffuse = ColorF::new(1.0, 0.5, 0.25, 1.0);
    red.draw_blend_param = 51;
    red.power = 8.0;
    red.specular = ColorF::new(0.125, 0.0, 0.5, 0.0);
    red.emissive = ColorF::new(0.0, 0.0625, 0.0, 0.0);
    red.diffuse_layers.push(MaterialLayer {
        texture: Some(0),
        blend_type: LayerBlendType::Translucent,
    });
    build(SourceModel {
        name: "m".to_owned(),
        frames: vec![
            SourceFrame {
                translate: f(1.0, 2.0, 3.0),
                scale: f(2.0, 1.0, 1.0),
                ..frame("体", None)
            },
            SourceFrame {
                meshes: vec![skinned],
                ..frame("腕", Some(0))
            },
            frame("", None),
        ],
        materials: vec![material("使わない"), red],
        textures: vec![texture(Some("絵\\表.png"))],
        anim_sets: vec![anim_set(
            "歩く:1",
            vec![anim(
                1,
                vec![key_set(
                    AnimTarget::Translate,
                    &[0.0, 10.0],
                    AnimKeys::Vector(vec![f(0.0, 0.0, 0.0), f(0.5, 0.0, 0.0)]),
                )],
            )],
        )],
        ..Default::default()
    })
}

#[test]
fn 仕様どおりのファイルになる() {
    let expected = "\
xof 0303txt 0032
Material 使わない {
1.0;1.0;1.0;1.0;;
0.0;
0.0;0.0;0.0;;
0.0;0.0;0.0;;
}
Material 赤_い {
1.0;0.5;0.25;0.2;;
8.0;
0.125;0.0;0.5;;
0.0;0.0625;0.0;;
TextureFilename {
\"絵\\表.png\";
}
}
Frame 体 {
FrameTransformMatrix {
2.0,0.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,0.0,1.0,0.0,1.0,2.0,3.0,1.0;;
}
Frame 腕 {
FrameTransformMatrix {
1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,0.0,1.0;;
}
Mesh {
3;
0.0;0.0;0.0;,
0.0;1.0;0.0;,
1.0;0.0;0.5;;
1;
3;0,1,2;;
MeshNormals {
3;
0.0;0.0;-1.0;,
0.0;0.0;-1.0;,
0.0;0.0;-1.0;;
1;
3;0,1,2;;
}
MeshTextureCoords {
3;
0.5;0.0;,
0.5;1.0;,
0.5;0.25;;
}
MeshMaterialList {
1;
1;
0;
{赤_い}
}
XSkinMeshHeader {
2;
2;
2;
}
SkinWeights {
\"腕\";
2;
0,
2;
0.75,
1.0;
1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.25,0.0,0.0,1.0;;
}
SkinWeights {
\"体\";
2;
0,
1;
0.25,
1.0;
1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,0.0,1.0,0.0,2.0,0.0,0.0,1.0;;
}
}
}
}
Frame Frame_002 {
FrameTransformMatrix {
1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,0.0,1.0;;
}
}
AnimationSet 歩く_1 {
Animation {
{腕}
AnimationKey {
4;
2;
0;16;1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,0.0,1.0;;,
10;16;1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.0,0.0,0.0,1.0,0.0,0.5,0.0,0.0,1.0;;;
}
}
}
";
    let actual = save(&full());
    for (actual, expected) in actual.lines().zip(expected.lines()) {
        assert_eq!(actual, expected);
    }
    assert_eq!(actual, expected);
}

#[test]
fn 読み直すと同じ内容になる() {
    let model = full();
    let loaded = reload(&model);
    // 法線は、頂点ごとに書く。
    let mut expected = model.meshes().to_vec();
    for (index, vertex) in (0..).zip(&mut expected[0].vertices) {
        vertex.normal = index;
    }
    assert_eq!(loaded.meshes(), expected);
    let normals = &loaded.frames()[1].normals;
    assert_eq!(normals.len(), 3);
    assert!((normals.iter()).all(|normal| normal.normal == f(0.0, 0.0, -1.0)));
    assert_eq!(loaded.skin_bones(), model.skin_bones());
    assert_eq!(loaded.frames()[1].positions, model.frames()[1].positions);
    assert_eq!(
        loaded.frames()[1].bone_weights,
        model.frames()[1].bone_weights
    );
    assert_eq!(loaded.frames()[0].translate, f(1.0, 2.0, 3.0));
    assert_eq!(loaded.frames()[0].scale, f(2.0, 1.0, 1.0));
    let expected = &model.materials()[1];
    let actual = &loaded.materials()[1];
    assert_eq!(actual.draw_blend_param, 51);
    assert_eq!(actual.diffuse_layers, expected.diffuse_layers);
    assert_eq!(
        loaded.textures()[0].color_file_path,
        model.textures()[0].color_file_path
    );
    for time in [0.0, 5.0, 10.0] {
        assert_near(&pose(&loaded, 0, time), &pose(&model, 0, time));
    }
    // もう一度保存しても、変わらない。
    assert_eq!(save(&loaded), save(&model));
}

#[test]
fn 保存する内容を選ぶ() {
    let model = full();
    let save = |save_type| {
        let options = SaveXOptions {
            save_type,
            ..Default::default()
        };
        let file = save_x(&model, None, &options).unwrap();
        let text = CharCodeFormat::ShiftJis.decode(&file).unwrap();
        ["Material 赤", "Frame 腕", "Mesh {", "AnimationSet"].map(|part| text.contains(part))
    };
    assert_eq!(SaveXOptions::default().save_type, SaveMv1Type::MeshAndAnim);
    assert!(SaveXOptions::default().anim_name_check);
    assert_eq!(save(SaveMv1Type::MeshAndAnim), [true; 4]);
    assert_eq!(save(SaveMv1Type::Mesh), [true, true, true, false]);
    assert_eq!(save(SaveMv1Type::Anim), [false, true, false, true]);
}

#[test]
fn 空のモデルを保存する() {
    assert_eq!(save(&build(SourceModel::default())), "xof 0303txt 0032\n");
    // 面のないメッシュは、読み込んだときに除かれる。
    let model = build(SourceModel {
        frames: vec![SourceFrame {
            meshes: vec![SourceMesh::default()],
            ..frame("a", None)
        }],
        anim_sets: vec![anim_set("s", vec![])],
        ..Default::default()
    });
    let loaded = reload(&model);
    assert_eq!(loaded.frames().len(), 1);
    assert_eq!(loaded.anim_sets()[0].name, "s");
}

#[test]
fn 全ての不透明度が元に戻る() {
    let materials = (0..=255)
        .map(|param| Material {
            draw_blend_param: param,
            ..material("m")
        })
        .collect();
    let loaded = reload(&build(SourceModel {
        materials,
        ..Default::default()
    }));
    let params: Vec<_> = (loaded.materials().iter())
        .map(|material| material.draw_blend_param)
        .collect();
    assert_eq!(params, (0..=255).collect::<Vec<_>>());
}

#[test]
fn 名前を参照できる形に変える() {
    let names = [
        "a",
        "a",
        "a_2",
        "",
        "Frame_003",
        "a b",
        "a_b",
        "x{}\"<>;,:/#\t\u{7f}y",
        "😀é",
        "a",
    ];
    let expected = [
        "a",
        "a_3",
        "a_2",
        "Frame_003",
        "Frame_003_2",
        "a_b",
        "a_b_2",
        "x____________y",
        "__",
        "a_4",
    ];
    let mut frames: Vec<_> = names.iter().map(|name| frame(name, None)).collect();
    // それぞれの材質のメッシュを付ける。
    for (index, frame) in frames.iter_mut().enumerate() {
        frame.meshes = vec![triangle(0.0, index)];
    }
    // 2つ目の「a」を、ボーンとアニメーションが使う。
    frames[3].meshes[0].bones = vec![SkinBone {
        frame: 1,
        model_local_matrix: Matrix::IDENTITY,
    }];
    for position in &mut frames[3].meshes[0].positions {
        position.weights = vec![weight(0, 1.0)];
    }
    let keys = AnimKeys::Vector(vec![f(1.0, 0.0, 0.0)]);
    let keys = vec![key_set(AnimTarget::Translate, &[0.0], keys)];
    let model = build(SourceModel {
        frames,
        materials: names.iter().map(|name| material(name)).collect(),
        anim_sets: vec![anim_set("", vec![anim(1, keys)])],
        ..Default::default()
    });
    let loaded = reload(&model);
    let actual: Vec<_> = loaded.frames().iter().map(|frame| &*frame.name).collect();
    assert_eq!(actual, expected);
    let actual: Vec<_> = (loaded.materials().iter())
        .map(|material| material.name.replace("Material", "Frame"))
        .collect();
    // 空の名前は、種類ごとに違う名前になる。
    assert_eq!(actual[3], "Frame_003");
    assert_eq!(loaded.materials()[3].name, "Material_003");
    assert_eq!(actual[..3], expected[..3]);
    assert_eq!(loaded.materials()[4].name, "Frame_003");
    let used: Vec<_> = loaded.meshes().iter().map(|mesh| mesh.material).collect();
    assert_eq!(used, (0..names.len()).collect::<Vec<_>>());
    assert_eq!(loaded.skin_bones()[0].frame, 1);
    assert_eq!(loaded.anim_sets()[0].anims[0].frame, 1);
}

#[test]
fn フレームの全てのメッシュを一つにまとめる() {
    // 2つ目のメッシュにはテクスチャ座標がなく、3つ目は1つ目と同じ材質。
    let model = build(SourceModel {
        frames: vec![SourceFrame {
            meshes: vec![
                with_uv(triangle(0.0, 2), 0.5),
                triangle(10.0, 0),
                with_uv(triangle(20.0, 2), 0.75),
            ],
            ..frame("a", None)
        }],
        materials: ["a", "b", "c"].map(material).to_vec(),
        ..Default::default()
    });
    assert_eq!(model.meshes().len(), 3);
    let text = save(&model);
    assert_eq!(text.matches("Mesh {").count(), 1);
    assert!(
        text.contains("3;\n3;0,1,2;,\n3;3,4,5;,\n3;6,7,8;;\n"),
        "{text}"
    );
    assert!(
        text.contains("MeshMaterialList {\n2;\n3;\n0,\n1,\n0;\n{c}\n{a}\n}\n"),
        "{text}"
    );
    assert!(
        text.contains("0.5;0.25;,\n0.0;0.0;,\n0.0;0.0;,\n0.0;0.0;,\n0.75;0.0;,\n"),
        "{text}"
    );
    assert!(!text.contains("Skin"));

    // テクスチャ座標と、ディフューズマップは、1つ目だけを使う。
    let mut mesh = with_uv(triangle(0.0, 0), 0.5);
    mesh.uv_sets.push(vec![[0.125, 0.0]; 3]);
    for corner in &mut mesh.faces[0].corners {
        corner.uvs.push(corner.uvs[0]);
    }
    let mut two_layers = material("a");
    two_layers.diffuse_layers = [0, 1]
        .map(|texture| MaterialLayer {
            texture: Some(texture),
            blend_type: LayerBlendType::Translucent,
        })
        .to_vec();
    let model = build(SourceModel {
        frames: vec![SourceFrame {
            meshes: vec![mesh],
            ..frame("a", None)
        }],
        materials: vec![two_layers],
        textures: vec![texture(Some("1.png")), texture(Some("2.png"))],
        ..Default::default()
    });
    assert_eq!(model.meshes()[0].uv_set_num, 2);
    let text = save(&model);
    assert!(text.contains("3;\n0.5;0.0;,\n0.5;1.0;,\n0.5;0.25;;\n"));
    assert!(!text.contains("0.125"));
    assert!(text.contains("1.png") && !text.contains("2.png"));
}

#[test]
fn メッシュごとに違うボーンの重みを保存する() {
    let skinned = |x, bone, weights: [f32; 3]| {
        let mut mesh = triangle(x, 0);
        mesh.bones = vec![SkinBone {
            frame: bone,
            model_local_matrix: Matrix::IDENTITY,
        }];
        for (position, value) in mesh.positions.iter_mut().zip(weights) {
            position.weights = vec![weight(0, value)];
        }
        mesh
    };
    let model = build(SourceModel {
        frames: vec![
            frame("a", None),
            frame("b", None),
            SourceFrame {
                meshes: vec![
                    triangle(0.0, 0),
                    skinned(10.0, 1, [1.0; 3]),
                    // 重みのない頂点は、メッシュのフレームに付く。
                    skinned(20.0, 0, [1.0, 0.0, 1.0]),
                ],
                ..frame("c", None)
            },
        ],
        materials: vec![material("m")],
        ..Default::default()
    });
    let text = save(&model);
    for bone in [
        "\"b\";\n3;\n3,\n4,\n5;\n1.0,\n1.0,\n1.0;\n",
        "\"a\";\n2;\n6,\n8;\n1.0,\n1.0;\n",
        "\"c\";\n1;\n7;\n1.0;\n",
    ] {
        assert!(text.contains(bone), "{bone}{text}");
    }
    assert!(text.contains("XSkinMeshHeader {\n1;\n3;\n3;\n}"), "{text}");
}

#[test]
fn キーの時刻の行列を保存する() {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let mut matrix = Matrix::IDENTITY;
    matrix.m[3] = [7.0, 8.0, 9.0, 1.0];
    let model = build(SourceModel {
        frames: vec![
            SourceFrame {
                translate: f(1.0, 2.0, 3.0),
                ..frame("a", None)
            },
            frame("動かない", None),
            frame("b", None),
        ],
        anim_sets: vec![
            anim_set("空", vec![]),
            anim_set(
                "s",
                vec![
                    anim(
                        0,
                        vec![
                            key_set(
                                AnimTarget::Rotate,
                                &[2.0, 8.0],
                                AnimKeys::QuaternionX(vec![
                                    Quaternion::new(0.0, 0.0, 0.0, 1.0),
                                    Quaternion::new(half, 0.0, 0.0, half),
                                ]),
                            ),
                            key_set(
                                AnimTarget::Scale,
                                &[4.0],
                                AnimKeys::Vector(vec![f(2.0, 1.0, 0.5)]),
                            ),
                        ],
                    ),
                    anim(
                        2,
                        vec![AnimKeySet {
                            target: AnimTarget::Matrix,
                            times: AnimTimes::Unit {
                                start: 1.0,
                                unit: 4.0,
                            },
                            keys: AnimKeys::Matrix4x4(vec![Matrix::IDENTITY, matrix]),
                        }],
                    ),
                ],
            ),
        ],
        ..Default::default()
    });
    let loaded = reload(&model);
    let sets = loaded.anim_sets();
    assert_eq!((&*sets[0].name, sets[0].anims.len()), ("空", 0));
    assert_eq!((sets[1].max_time, sets[1].anims.len()), (8.0, 2));
    // 全てのフレームに、全てのキーの時刻のキーを付ける。
    let times = [1.0, 2.0, 4.0, 5.0, 8.0];
    for (anim, frame) in sets[1].anims.iter().zip([0, 2]) {
        assert_eq!(anim.frame, frame);
        assert_eq!(anim.key_sets.len(), 1);
        assert_eq!(anim.key_sets[0].times, AnimTimes::Keys(times.to_vec()));
    }
    for time in times {
        assert_near(&pose(&loaded, 1, time), &pose(&model, 1, time));
    }
}

#[test]
fn 整数でない時刻のキーを前後の時刻で保存する() {
    let times = |times: &[f32]| {
        let keys = AnimKeys::Vector(vec![f(1.0, 0.0, 0.0); times.len()]);
        let keys = vec![key_set(AnimTarget::Translate, times, keys)];
        let model = build(SourceModel {
            frames: vec![frame("a", None)],
            anim_sets: vec![anim_set("s", vec![anim(0, keys)])],
            ..Default::default()
        });
        match &reload(&model).anim_sets()[0].anims[0].key_sets[0].times {
            AnimTimes::Keys(times) => times.clone(),
            AnimTimes::Unit { .. } => unreachable!(),
        }
    };
    assert_eq!(times(&[0.5, 2.0, 3.25]), [0.0, 1.0, 2.0, 3.0, 4.0]);
    assert_eq!(times(&[-5.5, 1.0]), [0.0, 1.0]);
    assert_eq!(times(&[f32::NAN]), [0.0]);
    // 32ビットの符号付きの整数で書ける、最大の`f32`。
    let max = 2_147_483_520.0;
    for time in [max, 2_147_483_648.0, f32::INFINITY] {
        assert_eq!(times(&[time]), [max]);
    }
}

#[test]
fn 動かさないアニメーションを除く() {
    let translate = |keys: Vec<Vector>| {
        let times: Vec<_> = (0..keys.len()).map(|time| time as f32).collect();
        vec![key_set(
            AnimTarget::Translate,
            &times,
            AnimKeys::Vector(keys),
        )]
    };
    let model = build(SourceModel {
        frames: vec![frame("a", None), frame("b", None), frame("c", None)],
        anim_sets: vec![anim_set(
            "s",
            vec![
                anim(0, vec![]),
                anim(1, translate(vec![])),
                anim(2, translate(vec![f(1.0, 0.0, 0.0)])),
            ],
        )],
        ..Default::default()
    });
    let loaded = reload(&model);
    let frames: Vec<_> = (loaded.anim_sets()[0].anims.iter())
        .map(|anim| anim.frame)
        .collect();
    assert_eq!(frames, [2]);
}

#[test]
fn 別のモデルのアニメーションを保存する() {
    let model = |names: &[&str], frame_index| {
        let keys = AnimKeys::Vector(vec![f(4.0, 5.0, 6.0)]);
        let keys = vec![key_set(AnimTarget::Translate, &[3.0], keys)];
        build(SourceModel {
            frames: names.iter().map(|name| frame(name, None)).collect(),
            anim_sets: vec![anim_set("s", vec![anim(frame_index, keys)])],
            ..Default::default()
        })
    };
    let target = model(&["a", "b", "c"], 2);
    let source = model(&["x", "b"], 1);
    let save = |source: &ModelData, anim_name_check| {
        let options = SaveXOptions {
            anim_name_check,
            ..Default::default()
        };
        save_x(&target, Some(source), &options).map(|file| {
            let loaded = load_x(&file, "", &self::options()).unwrap();
            let anim = &loaded.anim_sets()[0].anims[0];
            assert_eq!(loaded.anim_sets().len(), 1);
            assert_near(
                &[pose(&loaded, 0, 3.0)[anim.frame]],
                &[pose(source, 0, 3.0)[1]],
            );
            anim.frame
        })
    };
    assert_eq!(save(&source, true), Ok(1));
    let not_found = |name: &str| {
        Err(ModelError::AnimTargetNotFound {
            name: name.to_owned(),
        })
    };
    let source = model(&["b", "x"], 1);
    assert_eq!(save(&source, true), not_found("x"));
    // 名前を見なければ、並び順で対応する。
    assert_eq!(save(&source, false), Ok(1));
    let source = model(&["a", "b", "c", "d"], 3);
    assert_eq!(save(&source, false), not_found("d"));

    // アニメーションを保存しなければ、対応を調べない。
    let options = SaveXOptions {
        save_type: SaveMv1Type::Mesh,
        ..Default::default()
    };
    assert!(save_x(&target, Some(&source), &options).is_ok());
}

#[test]
fn 表せない値はエラーになる() {
    let unsupported = |reason| ModelError::Unsupported { reason };
    let with_power = |power| {
        let materials = vec![Material {
            power,
            ..material("m")
        }];
        let model = build(SourceModel {
            materials,
            ..Default::default()
        });
        try_save(&model).map(|_| ())
    };
    assert_eq!(with_power(f32::MAX), Ok(()));
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(with_power(value), Err(unsupported("有限でない値")));
    }

    let path = |path: Option<&str>| {
        let mut material = material("m");
        material.diffuse_layers = vec![MaterialLayer {
            texture: path.map(|_| 0),
            blend_type: LayerBlendType::Translucent,
        }];
        let model = build(SourceModel {
            materials: vec![material],
            textures: vec![texture(path)],
            ..Default::default()
        });
        try_save(&model).map(|file| file.windows(7).any(|bytes| bytes == b"Texture"))
    };
    assert_eq!(path(Some("a b{#}.png")), Ok(true));
    assert_eq!([path(Some("")), path(None)], [Ok(false), Ok(false)]);
    let reason = "Xファイルに記録できないテクスチャのパス";
    assert_eq!(path(Some("😀.png")), Err(unsupported(reason)));
    assert_eq!(path(Some("a\".png")), Err(unsupported(reason)));
}

#[test]
fn 小数を同じ値に戻る形で書く() {
    let values = [
        0.1,
        -1.5,
        1e-10,
        f32::MIN_POSITIVE,
        1e20,
        16_777_216.0,
        1.0 / 3.0,
        -0.0,
    ];
    for value in values {
        let model = build(SourceModel {
            materials: vec![Material {
                power: value,
                ..material("m")
            }],
            ..Default::default()
        });
        let text = save(&model);
        let line = text.lines().nth(3).unwrap();
        // 仕様の小数の形。指数は使わない。
        let (integer, fraction) = line.strip_suffix(';').unwrap().split_once('.').unwrap();
        let digits = [integer.strip_prefix('-').unwrap_or(integer), fraction];
        assert!((digits.iter()).all(|digits| {
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
        }));
        let power = reload(&model).materials()[0].power;
        assert_eq!(power.to_bits(), value.to_bits(), "{value}");
    }
}

#[test]
fn 深い階層を保存する() {
    let depth = 5000;
    let mut frames: Vec<_> = (0..depth)
        .map(|index: usize| frame("a", index.checked_sub(1)))
        .collect();
    frames.push(frame("b", Some(0)));
    frames.push(frame("c", None));
    let model = build(SourceModel {
        frames,
        ..Default::default()
    });
    let file = try_save(&model).unwrap();
    // 字下げで、階層の2乗の大きさにならない。
    assert!(file.len() < depth * 300, "{}", file.len());
    let loaded = load_x(&file, "", &options()).unwrap();
    let parents =
        |model: &ModelData| -> Vec<_> { model.frames().iter().map(|frame| frame.parent).collect() };
    assert_eq!(parents(&loaded), parents(&model));
}

#[test]
fn シェイプのアニメーションは保存しない() {
    let mut mesh = triangle(0.0, 0);
    mesh.shapes = vec![SourceShape {
        name: "s".to_owned(),
        vertices: vec![SourceShapeVertex {
            position_index: 0,
            position: f(1.0, 0.0, 0.0),
            normal: Vector::default(),
        }],
    }];
    let shape = key_set(AnimTarget::Shape(0), &[7.0], AnimKeys::Linear(vec![1.0]));
    let keys = AnimKeys::Vector(vec![f(1.0, 0.0, 0.0)]);
    let translate = key_set(AnimTarget::Translate, &[3.0], keys);
    let model = build(SourceModel {
        frames: vec![
            SourceFrame {
                meshes: vec![mesh.clone()],
                ..frame("a", None)
            },
            SourceFrame {
                meshes: vec![mesh],
                ..frame("b", None)
            },
        ],
        materials: vec![material("m")],
        anim_sets: vec![anim_set(
            "s",
            vec![
                anim(0, vec![shape.clone()]),
                anim(1, vec![shape, translate]),
            ],
        )],
        ..Default::default()
    });
    let loaded = reload(&model);
    let anims = &loaded.anim_sets()[0].anims;
    assert_eq!((anims.len(), anims[0].frame), (1, 1));
    assert_eq!(anims[0].key_sets[0].times, AnimTimes::Keys(vec![3.0]));
}

#[test]
fn 同じフレームの動きは最後のものを保存する() {
    let translate = |x| {
        let keys = AnimKeys::Vector(vec![f(x, 0.0, 0.0)]);
        vec![key_set(AnimTarget::Translate, &[0.0], keys)]
    };
    let save_anims = |last| {
        let model = build(SourceModel {
            frames: vec![frame("a", None)],
            anim_sets: vec![anim_set("s", vec![anim(0, translate(1.0)), anim(0, last)])],
            ..Default::default()
        });
        reload(&model).anim_sets()[0].anims.clone()
    };
    let anims = save_anims(translate(2.0));
    assert_eq!(anims.len(), 1);
    let AnimKeys::Matrix4x4(keys) = &anims[0].key_sets[0].keys else {
        panic!("{:?}", anims[0].key_sets[0].keys);
    };
    assert_eq!(keys[0].m[3], [2.0, 0.0, 0.0, 1.0]);
    // 最後のものにキーがなければ、動かない。
    assert_eq!(save_anims(vec![]), []);
}

#[test]
fn 材質ごとに違うテクスチャを保存する() {
    let materials = [0, 1, 0].map(|texture| {
        let mut material = material("m");
        material.diffuse_layers.push(MaterialLayer {
            texture: Some(texture),
            blend_type: LayerBlendType::Translucent,
        });
        material
    });
    let model = build(SourceModel {
        materials: materials.to_vec(),
        textures: vec![texture(Some("p.png")), texture(Some("q.png"))],
        ..Default::default()
    });
    let loaded = reload(&model);
    let paths: Vec<_> = (loaded.materials().iter())
        .map(|material| {
            let texture = material.diffuse_layers[0].texture.unwrap();
            loaded.textures()[texture].color_file_path.as_deref()
        })
        .collect();
    assert_eq!(paths, [Some("p.png"), Some("q.png"), Some("p.png")]);
}

#[test]
fn アニメーションの時間の後のキーは最後の時刻の姿勢になる() {
    let keys = AnimKeys::Vector(vec![f(0.0, 0.0, 0.0), f(8.0, 0.0, 0.0)]);
    let translate = key_set(AnimTarget::Translate, &[0.0, 8.0], keys);
    let model = build(SourceModel {
        frames: vec![frame("a", None)],
        anim_sets: vec![AnimSet {
            max_time: 4.0,
            ..anim_set("s", vec![anim(0, vec![translate])])
        }],
        ..Default::default()
    });
    let loaded = reload(&model);
    let AnimKeys::Matrix4x4(keys) = &loaded.anim_sets()[0].anims[0].key_sets[0].keys else {
        panic!("{:?}", loaded.anim_sets()[0]);
    };
    // 時刻0と8の、X座標。
    assert_eq!(
        keys.iter().map(|key| key.m[3][0]).collect::<Vec<_>>(),
        [0.0, 4.0]
    );
}

#[test]
fn 動かさない値は保存するモデルの初期状態になる() {
    let target = build(SourceModel {
        frames: vec![SourceFrame {
            translate: f(1.0, 2.0, 3.0),
            ..frame("a", None)
        }],
        ..Default::default()
    });
    let keys = AnimKeys::Vector(vec![f(2.0, 1.0, 1.0)]);
    let scale = key_set(AnimTarget::Scale, &[0.0], keys);
    let source = build(SourceModel {
        frames: vec![frame("a", None), frame("z", None)],
        // 対応するフレームがなくても、キーがなければエラーにしない。
        anim_sets: vec![anim_set("s", vec![anim(0, vec![scale]), anim(1, vec![])])],
        ..Default::default()
    });
    let file = save_x(&target, Some(&source), &SaveXOptions::default()).unwrap();
    let loaded = load_x(&file, "", &options()).unwrap();
    let AnimKeys::Matrix4x4(keys) = &loaded.anim_sets()[0].anims[0].key_sets[0].keys else {
        panic!("{:?}", loaded.anim_sets()[0]);
    };
    assert_eq!(
        keys[0].m,
        [
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 2.0, 3.0, 1.0],
        ]
    );
}
