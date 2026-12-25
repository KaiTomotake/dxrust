//! PMDの読み込みの試験です。
//!
//! 入力は、PMDの仕様から`common/mmd.rs`で組み立てます。期待値は、仕様と、原典の`DxModelLoader3.cpp`の処理から決めます。

#[path = "common/mmd.rs"]
mod mmd;

use dxrust_core::{ColorF, math::Vector};
use dxrust_model::*;
use mmd::{NO_PARENT, Pmd, PmdBone, PmdEnd, PmdIk, PmdMaterial, PmdSkin, PmdVertex};

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn load_bytes(bytes: &[u8]) -> Result<ModelData, ModelError> {
    load_pmd(bytes, "m", &[], &LoadModelOptions::default())
}

fn load(pmd: &Pmd) -> ModelData {
    load_bytes(&pmd.bytes()).unwrap()
}

fn bone(name: &'static str, parent: u16, position: Vector) -> PmdBone {
    PmdBone {
        name,
        parent,
        position,
    }
}

/// X座標が番号と同じ頂点。
fn vertices(num: usize) -> Vec<PmdVertex> {
    (0..num)
        .map(|index| PmdVertex {
            position: f(index as f32, 0.0, 0.0),
            ..Default::default()
        })
        .collect()
}

/// `materials`の順に、1つずつの三角形を割り当てたモデル。
fn with_materials(materials: Vec<PmdMaterial>) -> Pmd {
    Pmd {
        vertices: vertices(3),
        indices: [0, 1, 2].repeat(materials.len()),
        materials,
        bones: vec![bone("センター", NO_PARENT, Vector::default())],
        ..Default::default()
    }
}

/// すべての種類の要素を持つモデル。
fn full(end: PmdEnd, has_english: bool) -> Pmd {
    let skin = |name, vertices: &[u32]| PmdSkin {
        name,
        vertices: (vertices.iter())
            .map(|&vertex| (vertex, f(0.5, 0.0, 0.0)))
            .collect(),
    };
    Pmd {
        bones: vec![
            bone("センター", NO_PARENT, Vector::default()),
            bone("腕", 0, f(1.0, 0.0, 0.0)),
            bone("腕先", 1, f(2.0, 0.0, 0.0)),
            bone("腕IK", 0, f(2.0, 0.0, 0.0)),
        ],
        iks: vec![PmdIk {
            goal: 3,
            target: 2,
            iterations: 1,
            limit_angle: 1.0,
            chain: vec![1],
        }],
        skins: vec![skin("base", &[1, 2]), skin("笑い", &[1])],
        end,
        has_english,
        toons: [
            "0.bmp", "1.bmp", "2.bmp", "3.bmp", "4.bmp", "5.bmp", "6.bmp", "7.bmp", "8.bmp",
            "9.bmp",
        ],
        ..with_materials(vec![PmdMaterial {
            toon: 9,
            ..Default::default()
        }])
    }
}

/// 名前が`name`のテクスチャの番号。
fn texture_number(model: &ModelData, name: &str) -> Option<usize> {
    (model.textures().iter()).position(|texture| texture.name == name)
}

/// 面の3つの頂点の位置。
fn corners(model: &ModelData, mesh: &Mesh) -> Vec<[Vector; 3]> {
    let positions = &model.frames()[mesh.frame].positions;
    (mesh.faces.iter())
        .map(|face| {
            face.vertices.map(|vertex| {
                let vertex = mesh.vertices[vertex as usize];
                positions[vertex.position as usize].position
            })
        })
        .collect()
}

#[test]
fn 先頭の内容から形式を判定する() {
    for (bytes, expected) in [
        (&b"MV11"[..], Some(ModelFormat::Mv1)),
        (b"Pmd", Some(ModelFormat::Pmd)),
        (b"Pmd\0\0\x80\x3f", Some(ModelFormat::Pmd)),
        (b"PMX \0\0\0\x40", Some(ModelFormat::Pmx)),
        (b"Vocaloid Motion Data 0002\0\0", Some(ModelFormat::Vmd)),
        // 古い版。
        (b"Vocaloid Motion Data file\0", None),
        (b"Pm", None),
        (b"PMD", None),
        (b"PMX", None),
        // 1.0の版。
        (b"Pmx ", None),
        (b"", None),
    ] {
        assert_eq!(ModelFormat::detect(bytes), expected, "{bytes:?}");
    }
}

#[test]
fn ボーンを親の後に子孫が続く順のフレームにする() {
    let model = load(&Pmd {
        bones: vec![
            // 親が後ろにあるボーン。
            bone("子2", 2, f(1.0, 2.0, 3.0)),
            bone("根2", NO_PARENT, f(7.0, 8.0, 9.0)),
            bone("根", NO_PARENT, f(10.0, 20.0, 30.0)),
            bone("子1", 2, f(11.0, 22.0, 33.0)),
            bone("孫", 3, f(11.5, 22.0, 32.0)),
            bone("子0", 2, f(10.0, 20.0, 31.0)),
            // 親より番号が小さい2つの子を持つボーン。
            bone("孫1", 8, f(0.0, 0.0, 0.0)),
            bone("孫2", 8, f(0.0, 0.0, 0.0)),
            bone("根3", NO_PARENT, f(0.0, 0.0, 0.0)),
        ],
        ..Default::default()
    });
    assert_eq!(model.name(), "m");
    let frames: Vec<_> = (model.frames().iter())
        .map(|frame| (frame.name.as_str(), frame.parent, frame.translate))
        .collect();
    assert_eq!(
        frames,
        [
            ("Mesh", None, Vector::default()),
            ("根2", None, f(7.0, 8.0, 9.0)),
            ("根", None, f(10.0, 20.0, 30.0)),
            // 兄弟は、親より番号が大きいものが先。
            ("子1", Some(2), f(1.0, 2.0, 3.0)),
            ("孫", Some(3), f(0.5, 0.0, -1.0)),
            ("子0", Some(2), f(0.0, 0.0, 1.0)),
            ("子2", Some(2), f(-9.0, -18.0, -27.0)),
            ("根3", None, Vector::default()),
            ("孫1", Some(7), Vector::default()),
            ("孫2", Some(7), Vector::default()),
        ]
    );
}

#[test]
fn 名前を欄の終わりかヌル文字まで読む() {
    let mut bytes = full(PmdEnd::Skins, false).bytes();
    // 頂点3つ、面1つ、材質1つの後の、ボーンの個数の後。
    let name = 283 + 4 + 38 * 3 + 4 + 2 * 3 + 4 + 70 + 2;
    bytes[name..][..20].copy_from_slice(b"abcdefghijklmnopqrst");
    // Shift_JISの1バイト目だけがあるので、文字として読めない。
    bytes[name + 39..][..3].copy_from_slice(b"a\x82\0");
    let model = load_bytes(&bytes).unwrap();
    assert_eq!(model.frames()[1].name, "abcdefghijklmnopqrst");
    assert_eq!(model.frames()[2].name, "a\u{fffd}");
}

#[test]
fn 材質の値を読む() {
    let model = load(&with_materials(vec![
        PmdMaterial {
            diffuse: [0.1, 0.2, 0.3, 0.4],
            power: 6.0,
            specular: [0.5, 0.6, 0.7],
            ambient: [0.8, 0.9, 1.0],
            edge: 1,
            ..Default::default()
        },
        PmdMaterial::default(),
    ]));
    let [first, second] = model.materials() else {
        panic!("{:?}", model.materials());
    };
    assert_eq!(first.name, "Mat_0");
    assert_eq!(first.diffuse, ColorF::new(0.1, 0.2, 0.3, 0.4));
    assert_eq!(first.power, 6.0);
    assert_eq!(first.specular, ColorF::new(0.5, 0.6, 0.7, 0.0));
    assert_eq!(first.ambient, ColorF::new(0.8, 0.9, 1.0, 0.0));
    assert_eq!(first.emissive, ColorF::new(0.0, 0.0, 0.0, 0.0));
    assert_eq!(first.toon.material_type, MaterialType::Toon2);
    assert_eq!(
        (first.toon.outline_width, first.toon.outline_dot_width),
        (0.01, 1.1)
    );
    assert_eq!(second.name, "Mat_1");
    assert_eq!(
        (second.toon.outline_width, second.toon.outline_dot_width),
        (0.0, 0.0)
    );
    assert!(model.material_number_order_draw());
    // 半透明の材質のメッシュだけ、裏の面も描く。
    let culling: Vec<_> = (model.meshes().iter())
        .map(|mesh| (mesh.material, mesh.back_culling))
        .collect();
    assert_eq!(culling, [(0, MeshCulling::None), (1, MeshCulling::Left)]);
}

#[test]
fn ディフューズマップとスフィアマップの名前を分ける() {
    use MaterialBlendType::{Additive, Modulate};
    for (name, diffuse, sphere) in [
        ("", None, None),
        ("a.bmp", Some("a.bmp"), None),
        ("a.sph", None, Some(("a.sph", Modulate))),
        ("a.spa", None, Some(("a.spa", Additive))),
        ("a.SPA", None, Some(("a.SPA", Additive))),
        ("a.bmp*b.sph", Some("a.bmp"), Some(("b.sph", Modulate))),
        ("a.bmp*b.spa", Some("a.bmp"), Some(("b.spa", Additive))),
        // 拡張子は、最後の`.`の後。
        ("a.sph.bmp", Some("a.sph.bmp"), None),
        ("a.b.sph", None, Some(("a.b.sph", Modulate))),
        ("sph", Some("sph"), None),
        ("a.bmp*", Some("a.bmp"), None),
        ("*b.sph", None, Some(("b.sph", Modulate))),
        // 2バイト目が`\`と同じ値の文字。
        ("表.bmp*能.spa", Some("表.bmp"), Some(("能.spa", Additive))),
    ] {
        let model = load(&with_materials(vec![PmdMaterial {
            texture: name,
            ..Default::default()
        }]));
        let material = &model.materials()[0];
        let number = |name| texture_number(&model, name).unwrap();
        let layers: Vec<_> = (material.diffuse_layers.iter())
            .map(|layer| (layer.texture, layer.blend_type))
            .collect();
        let expected: Vec<_> = (diffuse.iter())
            .map(|name| (Some(number(name)), LayerBlendType::Translucent))
            .collect();
        assert_eq!(layers, expected, "{name}");
        assert_eq!(
            material.toon.sphere_map_texture,
            sphere.map(|(name, _)| number(name)),
            "{name}"
        );
        if let Some((_, blend_type)) = sphere {
            assert_eq!(material.toon.sphere_map_blend_type, blend_type, "{name}");
        }
        // トゥーンの画像を合わせた数。
        let num = 1 + usize::from(diffuse.is_some()) + usize::from(sphere.is_some());
        assert_eq!(model.textures().len(), num, "{name}");
    }
}

#[test]
fn 画像の設定を決めて同じ画像を共有する() {
    let texture = |texture, toon| PmdMaterial {
        texture,
        toon,
        ..Default::default()
    };
    let mut toons = [""; 10];
    toons[4] = "a.bmp";
    let model = load(&Pmd {
        end: PmdEnd::Toons,
        toons,
        ..with_materials(vec![
            texture("a.bmp", 4),
            texture("a.bmp*b.sph", 4),
            texture("b.sph", 0xff),
        ])
    });
    let [toon, wrap, sphere, default] = model.textures() else {
        panic!("{:?}", model.textures());
    };
    for (texture, name, address_mode, is_toon) in [
        (toon, "a.bmp", AddressMode::Clamp, true),
        (wrap, "a.bmp", AddressMode::Wrap, false),
        (sphere, "b.sph", AddressMode::Wrap, false),
        (default, "toon0.bmp", AddressMode::Clamp, true),
    ] {
        assert_eq!(texture.name, name);
        assert_eq!(texture.color_file_path.as_deref(), Some(name));
        assert_eq!(texture.alpha_file_path, None);
        assert_eq!(texture.address_mode_u, address_mode, "{name}");
        assert_eq!(texture.address_mode_v, address_mode, "{name}");
        assert_eq!(texture.filter_mode, FilterMode::Anisotropic);
        assert_eq!(texture.reverse, is_toon, "{name}");
        assert!(texture.bmp32_all_zero_alpha_to_xrgb8);
    }
    let numbers: Vec<_> = (model.materials().iter())
        .map(|material| {
            (
                material.toon.diffuse_grad_texture,
                material.diffuse_layers.first().map(|layer| layer.texture),
                material.toon.sphere_map_texture,
            )
        })
        .collect();
    assert_eq!(
        numbers,
        [
            (GradTexture::Texture(0), Some(Some(1)), None),
            (GradTexture::Texture(0), Some(Some(1)), Some(2)),
            (GradTexture::Texture(3), None, Some(2)),
        ]
    );
}

#[test]
fn トゥーンの画像を番号で選ぶ() {
    let toons = [
        "0.bmp", "1.bmp*x", "", "3.bmp", "4.bmp", "5.bmp", "6.bmp", "7.bmp", "8.bmp", "9.bmp",
    ];
    for (number, expected) in [
        (0, "0.bmp"),
        (1, "1.bmp"),
        // 名前が空のもの、範囲の外、選んでいないもの。
        (2, "toon0.bmp"),
        (9, "9.bmp"),
        (10, "toon0.bmp"),
        (0xff, "toon0.bmp"),
    ] {
        let model = load(&Pmd {
            end: PmdEnd::Toons,
            toons,
            ..with_materials(vec![PmdMaterial {
                toon: number,
                ..Default::default()
            }])
        });
        assert_eq!(model.textures().len(), 1);
        assert_eq!(model.textures()[0].name, expected, "{number}");
    }
}

#[test]
fn 区切りのよい所で終わるファイルを読む() {
    for has_english in [false, true] {
        for (end, expected) in [
            (PmdEnd::Skins, "toon0.bmp"),
            (PmdEnd::SkinDisplay, "toon0.bmp"),
            (PmdEnd::GroupNames, "toon0.bmp"),
            (PmdEnd::Groups, "toon0.bmp"),
            (PmdEnd::English, "toon0.bmp"),
            (PmdEnd::Toons, "9.bmp"),
            (PmdEnd::Physics, "9.bmp"),
        ] {
            let model = load(&full(end, has_english));
            assert_eq!(model.textures()[0].name, expected, "{end:?}");
        }
    }
}

#[test]
fn 途中で終わるファイルはエラーにする() {
    let ends = [
        PmdEnd::Skins,
        PmdEnd::SkinDisplay,
        PmdEnd::GroupNames,
        PmdEnd::Groups,
        PmdEnd::English,
    ];
    let ends = ends.map(|end| full(end, true).bytes().len());
    let bytes = full(PmdEnd::Toons, true).bytes();
    for length in 3..bytes.len() {
        let result = load_bytes(&bytes[..length]);
        if ends.contains(&length) {
            assert!(result.is_ok(), "{length}");
        } else {
            assert_eq!(
                result.unwrap_err(),
                ModelError::Corrupted {
                    reason: "データの途中で終わっています"
                },
                "{length}"
            );
        }
    }
    for length in 0..3 {
        assert_eq!(
            load_bytes(&bytes[..length]).unwrap_err(),
            ModelError::UnknownFormat
        );
    }
}

#[test]
fn 対応しない版はエラーにする() {
    let mut bytes = full(PmdEnd::Skins, false).bytes();
    bytes[3..7].copy_from_slice(&2.0_f32.to_le_bytes());
    assert_eq!(
        load_bytes(&bytes).unwrap_err(),
        ModelError::Unsupported {
            reason: "バージョンが1.0でないPMDファイル"
        }
    );
}

#[test]
fn 番号の表す要素がないファイルはエラーにする() {
    let error = |edit: &dyn Fn(&mut Pmd)| {
        let mut pmd = full(PmdEnd::Skins, false);
        // 頂点は3つ、ボーンは4つ、最初の表情の頂点は2つ。
        edit(&mut pmd);
        match load_bytes(&pmd.bytes()) {
            Ok(_) => None,
            Err(ModelError::Corrupted { reason }) => Some(reason),
            Err(error) => panic!("{error:?}"),
        }
    };
    let vertex = "面の頂点がありません";
    let parent = "親のボーンがありません";
    let ik = "IKのボーンがありません";
    let skin = "表情の頂点がありません";
    let face = "材質が使う面がありません";
    let cycle = "ボーンの親が循環しています";
    type Edit = fn(&mut Pmd);
    let cases: [(Edit, Option<&str>); 18] = [
        (|_| (), None),
        (|pmd| pmd.indices[0] = 2, None),
        (|pmd| pmd.indices[0] = 3, Some(vertex)),
        (|pmd| pmd.bones[1].parent = 4, Some(parent)),
        (|pmd| pmd.bones[1].parent = 3, None),
        (|pmd| pmd.bones[1].parent = 1, Some(cycle)),
        (|pmd| pmd.bones[1].parent = 2, Some(cycle)),
        (|pmd| pmd.bones[0].parent = 3, Some(cycle)),
        (|pmd| pmd.iks[0].goal = 4, Some(ik)),
        (|pmd| pmd.iks[0].target = 4, Some(ik)),
        (|pmd| pmd.iks[0].chain[0] = 4, Some(ik)),
        (|pmd| pmd.skins[0].vertices[1].0 = 0, None),
        (|pmd| pmd.skins[0].vertices[1].0 = 3, Some(skin)),
        (|pmd| pmd.skins[1].vertices[0].0 = 1, None),
        // 最初の表情の中での番号なので、頂点の個数より小さくても、範囲の外になる。
        (|pmd| pmd.skins[1].vertices[0].0 = 2, Some(skin)),
        (|pmd| pmd.materials[0].index_num = 4, Some(face)),
        (|pmd| pmd.materials[0].index_num = u32::MAX, Some(face)),
        (|pmd| pmd.materials[0].index_num = 0, None),
    ];
    for (index, (edit, expected)) in cases.into_iter().enumerate() {
        assert_eq!(error(&edit), expected, "{index}");
    }
}

#[test]
fn 大きすぎる個数はメモリを確保せずエラーにする() {
    let bytes = full(PmdEnd::Skins, false).bytes();
    // 頂点、面、材質の個数の位置。
    for offset in [283, 283 + 4 + 38 * 3, 283 + 4 + 38 * 3 + 4 + 6] {
        let mut bytes = bytes.clone();
        bytes[offset..][..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            load_bytes(&bytes).unwrap_err(),
            ModelError::Corrupted {
                reason: "データの途中で終わっています"
            }
        );
    }
}

#[test]
fn 面を材質ごとのメッシュに分ける() {
    let material = |index_num| PmdMaterial {
        index_num,
        ..Default::default()
    };
    let model = load(&Pmd {
        vertices: vertices(6),
        indices: vec![0, 1, 2, 3, 4, 5, 1, 2, 3, 2, 3, 4],
        materials: vec![material(0), material(3), material(0), material(6)],
        ..Default::default()
    });
    let meshes: Vec<_> = (model.meshes().iter())
        .map(|mesh| {
            let corners = corners(&model, mesh);
            let numbers = corners.iter().map(|face| face.map(|corner| corner.x));
            (mesh.material, numbers.collect::<Vec<_>>())
        })
        .collect();
    assert_eq!(
        meshes,
        [
            // 割り当てのない最後の面は、最初に使う材質。
            (1, vec![[0.0, 1.0, 2.0], [2.0, 3.0, 4.0]]),
            (3, vec![[3.0, 4.0, 5.0], [1.0, 2.0, 3.0]]),
        ]
    );
}

#[test]
fn 頂点の内容を読む() {
    let mut pmd = with_materials(vec![PmdMaterial::default()]);
    pmd.vertices[0] = PmdVertex {
        position: f(1.0, 2.0, 3.0),
        normal: f(0.0, 0.6, -0.8),
        uv: [0.25, 0.75],
        edge: 1,
        ..Default::default()
    };
    let model = load(&pmd);
    let mesh = &model.meshes()[0];
    let frame = &model.frames()[0];
    let vertex = |corner: usize| {
        let number = mesh.faces[0].vertices[corner] as usize;
        (number, mesh.vertices[number])
    };
    let (number, first) = vertex(0);
    assert_eq!(
        frame.positions[first.position as usize].position,
        f(1.0, 2.0, 3.0)
    );
    assert_eq!(
        frame.normals[first.normal as usize].normal,
        f(0.0, 0.6, -0.8)
    );
    assert_eq!(mesh.vertex_uvs(number), [[0.25, 0.75]]);
    // 輪郭線を描かない頂点。
    assert_eq!(first.toon_outline_scale, 0.0);
    assert_eq!(vertex(1).1.toon_outline_scale, 1.0);
}

#[test]
fn 頂点の重みを2つのボーンに分ける() {
    let mut pmd = with_materials(vec![PmdMaterial::default(); 3]);
    pmd.vertices = vertices(9);
    pmd.indices = (0..9).collect();
    pmd.bones = vec![
        bone("a", NO_PARENT, f(1.0, 2.0, 3.0)),
        bone("b", 0, f(4.0, 5.0, 6.0)),
        bone("c", 1, f(7.0, 8.0, 9.0)),
    ];
    let cases = [
        ([0, 1], 25, vec![(1, 0.25), (2, 0.75)]),
        ([2, 0], 60, vec![(1, 0.4), (3, 0.6)]),
        ([1, 0], 100, vec![(2, 1.0)]),
        ([1, 0], 0, vec![(1, 1.0)]),
        // 同じボーンでは、強さを使わない。
        ([1, 1], 30, vec![(2, 1.0)]),
        // 100を超える強さは、100とみなす。
        ([1, 0], 200, vec![(2, 1.0)]),
        // ないボーンの分は、残りのボーンに割り当てる。
        ([0xffff, 0], 30, vec![(1, 1.0)]),
        ([0, 3], 30, vec![(1, 1.0)]),
        // どのボーンもなければ、メッシュのフレームに付ける。
        ([3, 0xffff], 30, vec![(0, 1.0)]),
    ];
    for (vertex, (bones, weight, _)) in pmd.vertices.iter_mut().zip(&cases) {
        (vertex.bones, vertex.weight) = (*bones, *weight);
    }
    let model = load(&pmd);
    let frame = &model.frames()[0];
    for (index, (_, _, expected)) in cases.iter().enumerate() {
        let position = (frame.positions.iter())
            .find(|position| position.position.x == index as f32)
            .unwrap();
        let mut weights: Vec<_> = (frame.weights(position).iter())
            .map(|weight| {
                let bone = &model.skin_bones()[frame.use_skin_bones[weight.bone]];
                // 動かす前の、ボーンの座標への変換。
                let Vector { x, y, z } = match bone.frame {
                    0 => Vector::default(),
                    frame => pmd.bones[frame - 1].position,
                };
                assert_eq!(bone.model_local_matrix.m[3], [-x, -y, -z, 1.0]);
                (bone.frame, weight.weight)
            })
            .collect();
        weights.sort_by_key(|&(frame, _)| frame);
        assert_eq!(weights.len(), expected.len(), "{index}");
        for (actual, expected) in weights.iter().zip(expected) {
            assert_eq!(actual.0, expected.0, "{index}");
            assert!((actual.1 - expected.1).abs() < 1e-6, "{index} {actual:?}");
        }
    }
}

#[test]
fn 表情で動く面を分けてシェイプにする() {
    let skin = |name, vertices: &[(u32, Vector)]| PmdSkin {
        name,
        vertices: vertices.to_vec(),
    };
    let material = |index_num| PmdMaterial {
        index_num,
        ..Default::default()
    };
    let model = load(&Pmd {
        vertices: vertices(9),
        // 4番と7番が動く。
        indices: vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 5, 6, 8],
        materials: vec![material(6), material(6)],
        skins: vec![
            // 7番だけ、モデルの頂点と位置が違う。
            skin("base", &[(7, f(7.0, 0.5, 0.0)), (4, f(4.0, 0.0, 0.0))]),
            skin("笑い", &[(1, f(0.0, 1.0, 2.0))]),
            skin("怒り", &[(0, f(1.0, 1.0, 0.0)), (1, f(0.0, 0.0, 3.0))]),
        ],
        ..Default::default()
    });
    let xs = |mesh: &Mesh| -> Vec<_> {
        (corners(&model, mesh).iter())
            .map(|face| face.map(|corner| corner.x))
            .collect()
    };
    let meshes: Vec<_> = (model.meshes().iter())
        .map(|mesh| (mesh.material, mesh.shape, xs(mesh)))
        .collect();
    assert_eq!(
        meshes,
        [
            (0, false, vec![[0.0, 1.0, 2.0]]),
            (1, false, vec![[5.0, 6.0, 8.0]]),
            (0, true, vec![[3.0, 4.0, 5.0]]),
            (1, true, vec![[6.0, 7.0, 8.0]]),
        ]
    );
    let shapes: Vec<_> = (model.shapes().iter())
        .map(|shape| {
            let mut vertices: Vec<_> = (shape.meshes.iter())
                .flat_map(|target| {
                    let mesh = &model.meshes()[target.mesh];
                    target.vertices.iter().map(|vertex| {
                        let position = mesh.vertices[vertex.vertex as usize].position;
                        let position = model.frames()[0].positions[position as usize].position;
                        assert_eq!(vertex.normal, Vector::default());
                        (position.x, vertex.position)
                    })
                })
                .collect();
            vertices.sort_by(|a, b| a.0.total_cmp(&b.0));
            (shape.name.as_str(), shape.frame, vertices)
        })
        .collect();
    assert_eq!(
        shapes,
        [
            ("笑い", 0, vec![(4.0, f(0.0, 1.0, 2.0))]),
            (
                "怒り",
                0,
                vec![(4.0, f(0.0, 0.0, 3.0)), (7.0, f(1.0, 1.5, 0.0))]
            ),
        ]
    );
}

#[test]
fn 表情が足りなければメッシュを分けない() {
    let base = PmdSkin {
        name: "base",
        vertices: vec![(0, Vector::default())],
    };
    let empty = PmdSkin {
        name: "base",
        vertices: Vec::new(),
    };
    for skins in [vec![], vec![base], vec![empty.clone()], vec![empty; 2]] {
        let model = load(&Pmd {
            // 表情より後も、続けて読めることを確かめる。
            end: PmdEnd::Toons,
            toons: ["t.bmp"; 10],
            skins,
            ..with_materials(vec![PmdMaterial {
                toon: 0,
                ..Default::default()
            }])
        });
        assert_eq!(model.meshes().len(), 1);
        assert_eq!(model.shapes().len(), 0);
        assert_eq!(model.textures()[0].name, "t.bmp");
    }
}

#[test]
fn 内容の少ないモデルを読む() {
    let model = load(&Pmd::default());
    assert_eq!(model.frames().len(), 1);
    assert_eq!(model.meshes().len(), 0);
    assert_eq!(model.materials().len(), 0);

    // 材質がなくても、面があれば描けるようにする。
    let model = load(&Pmd {
        vertices: vertices(3),
        indices: vec![0, 1, 2],
        ..Default::default()
    });
    assert_eq!(model.meshes().len(), 1);
    assert_eq!(model.materials()[0].name, "NoMaterial");
}

#[test]
fn 動きのファイルの問題はエラーにする() {
    let pmd = full(PmdEnd::Skins, false).bytes();
    let load = |file_image: &[u8]| {
        let motion = VmdMotion {
            file_image: file_image.to_vec(),
            is_loop: false,
            ..Default::default()
        };
        load_pmd(&pmd, "", &[motion], &LoadModelOptions::default()).unwrap_err()
    };
    assert_eq!(
        load(b"Pmd"),
        ModelError::Corrupted {
            reason: "アニメーションのファイルが、VMDの形式ではありません"
        }
    );
    assert_eq!(
        load(b"Vocaloid Motion Data 0002\0"),
        ModelError::Corrupted {
            reason: "データの途中で終わっています"
        }
    );
}

#[test]
fn 材質が使う面の合計が足りなければエラーにする() {
    // 1つ目の材質の面はあるが、2つ目の材質の面がない。
    let mut pmd = with_materials(vec![PmdMaterial::default(); 2]);
    pmd.indices.truncate(3);
    assert_eq!(
        load_bytes(&pmd.bytes()).unwrap_err(),
        ModelError::Corrupted {
            reason: "材質が使う面がありません"
        }
    );
}

#[test]
fn スフィアマップだけの名前を大文字と小文字によらず見分ける() {
    use MaterialBlendType::{Additive, Modulate};

    for (texture, name, blend_type) in [
        ("a.SPH", "a.SPH", Modulate),
        ("a.Spa", "a.Spa", Additive),
        // 両方がスフィアマップなら、最初のものを使う。
        ("a.sph*b.spa", "a.sph", Modulate),
    ] {
        let model = load(&with_materials(vec![PmdMaterial {
            texture,
            ..Default::default()
        }]));
        let material = &model.materials()[0];
        assert!(material.diffuse_layers.is_empty(), "{texture}");
        let sphere = material.toon.sphere_map_texture.unwrap();
        assert_eq!(model.textures()[sphere].name, name);
        assert_eq!(material.toon.sphere_map_blend_type, blend_type);
    }
}

#[test]
fn 面がすべて表情で動く材質にも動かないメッシュを作る() {
    let skin = |name, vertex| PmdSkin {
        name,
        vertices: vec![(vertex, f(1.0, 0.0, 0.0))],
    };
    let model = load(&Pmd {
        vertices: vertices(6),
        indices: (0..6).collect(),
        skins: vec![skin("base", 3), skin("笑い", 0)],
        ..with_materials(vec![PmdMaterial::default(); 2])
    });
    let meshes: Vec<_> = (model.meshes().iter())
        .map(|mesh| (mesh.material, mesh.faces.len()))
        .collect();
    assert_eq!(meshes, [(0, 1), (1, 0), (1, 1)]);
}
