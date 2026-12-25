//! PMXの読み込みの試験です。
//!
//! 入力は、PMXの仕様から`common/pmx.rs`で組み立てます。期待値は、仕様と、原典の`DxModelLoader4.cpp`の処理から決めます。
//! ボーンの動きの試験は、`pmx_motion.rs`にあります。

#[path = "common/pmx.rs"]
mod pmx;

use dxrust_core::{
    ColorF,
    math::{Matrix, Vector},
};
use dxrust_model::*;
use pmx::{
    Deform,
    MorphData,
    Pmx,
    PmxAppend,
    PmxBone,
    PmxIk,
    PmxLink,
    PmxMaterial,
    PmxMorph,
    PmxToon,
    PmxVertex,
    Sizes,
};

const TRUNCATED: ModelError = corrupted("データの途中で終わっています");

const fn corrupted(reason: &'static str) -> ModelError {
    ModelError::Corrupted { reason }
}

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn load_bytes(bytes: &[u8]) -> Result<ModelData, ModelError> {
    load_pmx(bytes, "m", &[], &LoadModelOptions::default())
}

#[track_caller]
fn load(pmx: &Pmx) -> ModelData {
    load_bytes(&pmx.bytes()).unwrap()
}

fn bone(name: &'static str, parent: i32, position: Vector) -> PmxBone {
    PmxBone {
        names: [name, "bone"],
        parent,
        position,
        ..Default::default()
    }
}

/// X座標が番号と同じ頂点。
fn vertices(num: usize) -> Vec<PmxVertex> {
    (0..num)
        .map(|index| PmxVertex {
            position: f(index as f32, 0.0, 0.0),
            ..Default::default()
        })
        .collect()
}

/// `materials`の順に、1つずつの三角形を割り当てたモデル。
fn with_materials(materials: Vec<PmxMaterial>) -> Pmx {
    Pmx {
        vertices: vertices(3),
        indices: [0, 1, 2].repeat(materials.len()),
        materials,
        bones: vec![bone("センター", -1, Vector::default())],
        ..Default::default()
    }
}

fn morph(name: &'static str, vertices: &[(u32, Vector)]) -> PmxMorph {
    PmxMorph {
        names: [name, "morph"],
        data: MorphData::Vertex(vertices.to_vec()),
    }
}

/// すべての種類の要素を持つモデル。
fn full(sizes: Sizes, is_utf8: bool, extra_uv_num: u8) -> Pmx {
    let mut vertices = vertices(4);
    vertices[1].deform = Deform::Bdef2([1, 0], 0.25);
    vertices[2].deform = Deform::Bdef4([0, 1, 2, -1], [0.5, 0.25, 0.25, 0.0]);
    vertices[3].deform = Deform::Sdef([2, 1], 0.75);
    vertices[3].edge_scale = 0.5;
    let skipped = |data| PmxMorph {
        names: ["使わない", ""],
        data,
    };
    Pmx {
        is_utf8,
        extra_uv_num,
        sizes,
        vertices,
        indices: vec![0, 1, 2, 1, 2, 3],
        textures: vec!["模様.png", "tex\\映り込み.spa", "影.bmp"],
        materials: vec![
            PmxMaterial {
                texture: 0,
                sphere: 1,
                sphere_mode: 2,
                toon: PmxToon::Texture(2),
                ..Default::default()
            },
            PmxMaterial {
                names: ["肌", ""],
                texture: 2,
                toon: PmxToon::Shared(3),
                ..Default::default()
            },
        ],
        bones: vec![
            bone("センター", -1, f(0.0, 1.0, 0.0)),
            PmxBone {
                // 接続先が番号のボーン。固定軸と外部親も持つ。
                flags: 0x001f | 0x0400 | 0x2000,
                append: Some(PmxAppend {
                    source: 0,
                    ratio: 0.5,
                    rotates: true,
                    translates: false,
                }),
                ..bone("腕", 0, f(1.0, 1.0, 0.0))
            },
            PmxBone {
                // ローカル軸を持つ。
                flags: 0x0800,
                append: Some(PmxAppend {
                    source: -1,
                    ratio: 0.5,
                    rotates: false,
                    translates: true,
                }),
                ..bone("手", 1, f(2.0, 1.0, 0.0))
            },
            PmxBone {
                ik: Some(PmxIk {
                    target: 2,
                    iterations: 3,
                    limit_angle: 1.0,
                    links: vec![
                        PmxLink {
                            bone: 1,
                            limit: Some([f(-1.0, -1.0, -1.0), f(1.0, 1.0, 1.0)]),
                        },
                        PmxLink {
                            bone: 0,
                            limit: None,
                        },
                    ],
                }),
                ..bone("手IK", -1, f(2.0, 1.0, 0.0))
            },
        ],
        morphs: vec![
            skipped(MorphData::Group(vec![(1, 0.5), (-1, 1.0)])),
            skipped(MorphData::Bone(vec![0, 1])),
            morph("笑い", &[(3, f(0.0, 0.5, 0.0))]),
            skipped(MorphData::Uv(3, vec![0, 1])),
            skipped(MorphData::Uv(4, vec![0])),
            skipped(MorphData::Uv(5, vec![0])),
            skipped(MorphData::Uv(6, vec![0])),
            skipped(MorphData::Uv(7, vec![2])),
            skipped(MorphData::Material(vec![-1, 0])),
            morph("怒り", &[(3, f(0.25, 0.0, 0.0))]),
        ],
        ..Default::default()
    }
}

/// 面の3つの頂点の位置のX座標。`vertices`で作った頂点では、頂点の番号になる。
fn corners(model: &ModelData, mesh: &Mesh) -> Vec<[f32; 3]> {
    let positions = &model.frames()[mesh.frame].positions;
    (mesh.faces.iter())
        .map(|face| {
            face.vertices.map(|vertex| {
                let vertex = mesh.vertices[vertex as usize];
                positions[vertex.position as usize].position.x
            })
        })
        .collect()
}

/// メッシュの頂点が使うボーンのフレームの名前と重み。
fn weights(model: &ModelData, mesh: usize, vertex: usize) -> Vec<(&str, f32)> {
    let mesh = &model.meshes()[mesh];
    let frame = &model.frames()[mesh.frame];
    let position = &frame.positions[mesh.vertices[vertex].position as usize];
    (frame.bone_weights[position.weights.clone()].iter())
        .map(|weight| {
            let bone = model.skin_bones()[frame.use_skin_bones[weight.bone]];
            (model.frames()[bone.frame].name.as_str(), weight.weight)
        })
        .collect()
}

#[test]
fn 番号の大きさと文字コードによらず同じモデルになる() {
    let expected = load(&full(Sizes::all(1), false, 0));
    assert_eq!(expected.name(), "m");
    let names: Vec<_> = (expected.frames().iter())
        .map(|frame| (frame.name.as_str(), frame.parent, frame.translate))
        .collect();
    assert_eq!(
        names,
        [
            ("Mesh", None, Vector::default()),
            ("センター", None, f(0.0, 1.0, 0.0)),
            ("腕", Some(1), f(1.0, 0.0, 0.0)),
            ("手", Some(2), f(1.0, 0.0, 0.0)),
            ("手IK", None, f(2.0, 1.0, 0.0)),
        ]
    );
    let names: Vec<_> = (expected.shapes().iter())
        .map(|shape| shape.name.as_str())
        .collect();
    assert_eq!(names, ["笑い", "怒り"]);
    let names: Vec<_> = (expected.textures().iter())
        .map(|texture| texture.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "影.bmp",
            "模様.png",
            "tex\\映り込み.spa",
            "toon04.bmp",
            "影.bmp"
        ]
    );
    let names: Vec<_> = (expected.materials().iter())
        .map(|material| material.name.as_str())
        .collect();
    assert_eq!(names, ["材質", "肌"]);

    let base = Sizes::all(1);
    for size in [2, 4] {
        for sizes in [
            Sizes::all(size),
            // 1つずつ変えて、番号の種類を取り違えていないかを調べる。
            Sizes {
                vertex: size,
                ..base
            },
            Sizes {
                texture: size,
                ..base
            },
            Sizes {
                material: size,
                ..base
            },
            Sizes { bone: size, ..base },
            Sizes {
                morph: size,
                ..base
            },
            Sizes {
                rigid_body: size,
                ..base
            },
        ] {
            assert_eq!(load(&full(sizes, false, 0)), expected, "{sizes:?}");
        }
    }
    assert_eq!(load(&full(base, true, 0)), expected);
    for extra_uv_num in 1..=4 {
        let model = load(&full(base, false, extra_uv_num));
        assert_eq!(model, expected, "{extra_uv_num}");
    }
}

#[test]
fn 頂点の番号には符号がない() {
    // 1バイトで128以上、2バイトで32768以上の番号。
    for (size, num) in [(1, 200), (2, 40000), (4, 40000)] {
        let last = num - 1;
        let model = load(&Pmx {
            sizes: Sizes::all(size),
            vertices: vertices(num as usize),
            indices: vec![0, 1, last],
            morphs: vec![morph("あ", &[(last, f(0.0, 1.0, 0.0))])],
            ..with_materials(vec![PmxMaterial::default()])
        });
        let mesh = &model.meshes()[1];
        assert_eq!(corners(&model, mesh), [[0.0, 1.0, last as f32]]);
        assert_eq!(model.shapes()[0].meshes[0].vertices.len(), 1);
    }
}

#[test]
fn 大きい番号をすべてのバイトから読む() {
    // 2バイトでは256以上、4バイトでは65536以上の番号。
    for (size, num) in [(2, 300_u32), (4, 70000)] {
        let last = num - 1;
        let mut bones = vec![bone("", -1, Vector::default()); num as usize];
        bones[num as usize - 2].names[0] = "根";
        bones[num as usize - 1] = bone("葉", num as i32 - 2, f(1.0, 0.0, 0.0));
        let model = load(&Pmx {
            sizes: Sizes::all(size),
            vertices: vertices(num as usize),
            indices: vec![0, 1, last],
            bones,
            ..with_materials(vec![PmxMaterial::default()])
        });
        assert_eq!(
            corners(&model, &model.meshes()[0]),
            [[0.0, 1.0, last as f32]]
        );
        let frame = |name| {
            (model.frames().iter())
                .position(|frame| frame.name == name)
                .unwrap()
        };
        assert_eq!(model.frames()[frame("葉")].parent, Some(frame("根")));
    }
}

#[test]
fn 長い名前の画像を多くの材質で使える() {
    // 材質ごとに名前の全体を調べると、数十GBの読み取りになる。
    let name: &'static str = "a".repeat(1 << 20).leak();
    let mut pmx = with_materials(vec![PmxMaterial::default()]);
    pmx.is_utf8 = true;
    pmx.textures = vec![name];
    let material = PmxMaterial {
        names: ["", ""],
        texture: 0,
        sphere: 0,
        sphere_mode: 1,
        toon: PmxToon::Texture(0),
        index_num: 0,
        ..Default::default()
    };
    pmx.materials.resize(20000, material);
    let model = load(&pmx);
    assert_eq!(model.textures().len(), 2);
    let last = model.materials().last().unwrap();
    assert_eq!(last.diffuse_layers[0].texture, Some(1));
    assert_eq!(last.toon.sphere_map_texture, Some(1));
    assert_eq!(last.toon.diffuse_grad_texture, GradTexture::Texture(0));
}

#[test]
fn ヘッダーの後ろに加わった項目を読み飛ばす() {
    let pmx = full(Sizes::all(2), true, 1);
    let mut bytes = pmx.bytes();
    bytes[8] = 11;
    bytes.splice(17..17, [9, 9, 9]);
    assert_eq!(load_bytes(&bytes), Ok(load(&pmx)));
}

#[test]
fn 正しくないヘッダーをエラーにする() {
    let bytes = full(Sizes::all(1), false, 0).bytes();
    let version = ModelError::Unsupported {
        reason: "バージョンが2.0でないPMXファイル",
    };
    let index_size = corrupted("番号の大きさが正しくありません");
    let encoding = corrupted("文字コードの指定が正しくありません");
    let uv = corrupted("追加のテクスチャ座標の数が正しくありません");
    for (offset, value, expected) in [
        (0, b'p', ModelError::UnknownFormat),
        (3, b'\0', ModelError::UnknownFormat),
        // 2.0の次の値。
        (4, 1, version.clone()),
        (8, 7, corrupted("PMXのヘッダーが小さすぎます")),
        (8, 0, corrupted("PMXのヘッダーが小さすぎます")),
        (9, 2, encoding.clone()),
        (9, 255, encoding),
        (10, 5, uv),
        (11, 0, index_size.clone()),
        (11, 3, index_size.clone()),
        (12, 5, index_size.clone()),
        (13, 0, index_size.clone()),
        (14, 3, index_size.clone()),
        (15, 8, index_size),
    ] {
        let mut bytes = bytes.clone();
        bytes[offset] = value;
        assert_eq!(load_bytes(&bytes), Err(expected), "{offset} {value}");
    }
    let mut bytes = bytes;
    bytes[4..8].copy_from_slice(&2.1_f32.to_le_bytes());
    assert_eq!(load_bytes(&bytes), Err(version));
}

#[test]
fn 途中で終わるファイルをエラーにする() {
    for pmx in [full(Sizes::all(1), true, 1), full(Sizes::all(4), false, 0)] {
        let bytes = pmx.bytes_without_tail();
        for size in 4..bytes.len() {
            assert_eq!(load_bytes(&bytes[..size]), Err(TRUNCATED), "{size}");
        }
        for size in 0..4 {
            let error = Err(ModelError::UnknownFormat);
            assert_eq!(load_bytes(&bytes[..size]), error, "{size}");
        }
        // モーフより後の部分がないファイルも読む。
        assert_eq!(load_bytes(&bytes), Ok(load(&pmx)));
    }
}

#[test]
fn 大きすぎる個数はメモリを確保せずにエラーにする() {
    // 頂点、面、テクスチャ、材質、ボーン、モーフの個数の位置。
    let text = |size: usize| 4 + size;
    let start = Pmx::HEADER_SIZE + text(6) + text(10) + text(4) + text(0);
    let mut bytes = Pmx::default().bytes_without_tail();
    for index in 0..6 {
        let count = start + index * 4;
        assert_eq!(bytes[count..][..4], [0; 4]);
        bytes[count..][..4].copy_from_slice(&u32::MAX.to_le_bytes());
        // 面は、頂点がないので、最初の番号で失敗する。
        let error = match index {
            1 => corrupted("面の頂点がありません"),
            _ => TRUNCATED,
        };
        assert_eq!(load_bytes(&bytes), Err(error), "{index}");
        bytes[count..][..4].copy_from_slice(&[0; 4]);
    }
    // モーフの要素の個数。
    for data in [
        MorphData::Group(Vec::new()),
        MorphData::Vertex(Vec::new()),
        MorphData::Bone(Vec::new()),
        MorphData::Uv(3, Vec::new()),
        MorphData::Material(Vec::new()),
    ] {
        let pmx = Pmx {
            morphs: vec![PmxMorph {
                names: ["あ", ""],
                data,
            }],
            ..Default::default()
        };
        let mut bytes = pmx.bytes_without_tail();
        assert!(load_bytes(&bytes).is_ok());
        let count = bytes.len() - 4;
        bytes[count..].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(load_bytes(&bytes), Err(TRUNCATED));
    }
}

#[test]
fn ない番号と種類をエラーにする() {
    let base = || full(Sizes::all(1), false, 0);
    let mut cases = Vec::new();
    let mut case = |reason, change: &dyn Fn(&mut Pmx)| {
        let mut pmx = base();
        change(&mut pmx);
        cases.push((reason, pmx));
    };
    case("面の頂点がありません", &|pmx| pmx.indices[5] = 4);
    let reason = "材質のテクスチャがありません";
    case(reason, &|pmx| pmx.materials[0].texture = 3);
    case(reason, &|pmx| pmx.materials[1].sphere = 3);
    case(reason, &|pmx| pmx.materials[1].toon = PmxToon::Texture(3));
    case("材質が使う面がありません", &|pmx| {
        pmx.materials[1].index_num = 4;
    });
    case("材質が使う面がありません", &|pmx| {
        pmx.materials[1].index_num = u32::MAX;
    });
    case("親のボーンがありません", &|pmx| {
        pmx.bones[3].parent = 4
    });
    case("ボーンの親が循環しています", &|pmx| {
        pmx.bones[0].parent = 2
    });
    case("付与の元のボーンがありません", &|pmx| {
        pmx.bones[1].append.as_mut().unwrap().source = 4;
    });
    let reason = "IKのボーンがありません";
    case(reason, &|pmx| pmx.bones[3].ik.as_mut().unwrap().target = 4);
    for bone in [4, -1] {
        case(reason, &|pmx| {
            pmx.bones[3].ik.as_mut().unwrap().links[1].bone = bone;
        });
    }
    case("モーフの頂点がありません", &|pmx| {
        pmx.morphs[2] = morph("笑い", &[(3, f(0.0, 0.0, 0.0)), (4, f(0.0, 0.0, 0.0))]);
    });
    for morph_type in [9, 10, 255] {
        case("モーフの種類が正しくありません", &|pmx| {
            pmx.morphs[3].data = MorphData::Uv(morph_type, Vec::new());
        });
    }
    for (reason, pmx) in cases {
        assert_eq!(load_bytes(&pmx.bytes()), Err(corrupted(reason)));
    }
    // 変形方式。
    let pmx = Pmx {
        vertices: vertices(1),
        ..Default::default()
    };
    let mut bytes = pmx.bytes_without_tail();
    // 面からモーフまでの5つの個数と、輪郭線の倍率、ボーンの番号が続く。
    let weight_type = bytes.len() - 4 * 5 - 4 - 1 - 1;
    assert_eq!(bytes[weight_type..][..6], [0, 0, 0, 0, 0x80, 0x3f]);
    for value in [4, 255] {
        bytes[weight_type] = value;
        let error = corrupted("頂点の変形方式が正しくありません");
        assert_eq!(load_bytes(&bytes), Err(error));
    }
}

#[test]
fn 日本語の名前が空なら英語の名前を使う() {
    let mut pmx = full(Sizes::all(1), false, 0);
    pmx.materials[0].names = ["", "skin"];
    pmx.materials[1].names = ["", ""];
    pmx.bones[0].names = ["", "center"];
    pmx.bones[1].names = ["", ""];
    pmx.morphs[2].names = ["", "smile"];
    let model = load(&pmx);
    assert_eq!(model.materials()[0].name, "skin");
    assert_eq!(model.materials()[1].name, "Mat_1");
    let names: Vec<_> = (model.frames().iter())
        .map(|frame| frame.name.as_str())
        .collect();
    assert_eq!(names, ["Mesh", "center", "", "手", "手IK"]);
    assert_eq!(model.shapes()[0].name, "smile");
}

#[test]
fn 文字として読めない部分とヌル文字の後を除く() {
    for (is_utf8, bytes, expected) in [
        (true, &b"a\xe3\x81b"[..], "a\u{fffd}b"),
        (true, b"ab\0cd", "ab"),
        // 組になっていないサロゲートと、余った1バイト。
        (false, b"a\0\0\xd8b\0", "a\u{fffd}b"),
        (false, b"a\0b", "a"),
        (false, b"a\0\0\0b\0", "a"),
        // 補助文字。
        (false, b"\x3d\xd8\0\xde", "\u{1f600}"),
    ] {
        let pmx = Pmx {
            is_utf8,
            bones: vec![bone("", -1, Vector::default())],
            ..Default::default()
        };
        let mut data = pmx.bytes();
        // ボーンの、日本語の名前の長さの位置。後ろに、英語の名前、位置、親、階層、フラグ、接続先、モーフの個数、
        // 表示枠が続く。
        let english = if is_utf8 { 4 } else { 8 };
        let frames = (4 + if is_utf8 { 4 } else { 8 }) * 2
            + 1
            + 4
            + (4 + if is_utf8 { 6 } else { 4 })
            + 4
            + 1
            + 4;
        let name = data.len() - (8 + 4 + frames + 4 + 12 + 2 + 4 + 1 + 12 + 4 + english + 4);
        assert_eq!(data[name..][..5], [0, 0, 0, 0, english as u8]);
        data[name] = bytes.len() as u8;
        data.splice(name + 4..name + 4, bytes.iter().copied());
        let model = load_bytes(&data).unwrap();
        assert_eq!(model.frames()[1].name, expected);
    }
}

#[test]
fn 材質の値を読む() {
    let model = load(&with_materials(vec![
        PmxMaterial {
            names: ["肌", "skin"],
            diffuse: [0.1, 0.2, 0.3, 0.4],
            specular: [0.5, 0.6, 0.7],
            power: 6.0,
            ambient: [0.8, 0.9, 1.0],
            // 両面と輪郭線。
            flags: 0x11,
            edge_color: [0.15, 0.25, 0.35, 0.45],
            edge_size: 1.5,
            ..Default::default()
        },
        PmxMaterial {
            // 半透明でも、両面の指定がなければ表だけを描く。
            diffuse: [1.0, 1.0, 1.0, 0.5],
            // 両面と輪郭線以外のすべて。
            flags: 0x0e,
            edge_size: 2.0,
            ..Default::default()
        },
    ]));
    let [first, second] = model.materials() else {
        panic!("{:?}", model.materials());
    };
    assert_eq!(first.name, "肌");
    assert_eq!(first.diffuse, ColorF::new(0.1, 0.2, 0.3, 0.4));
    assert_eq!(first.specular, ColorF::new(0.5, 0.6, 0.7, 0.0));
    assert_eq!(first.power, 6.0);
    assert_eq!(first.ambient, ColorF::new(0.8, 0.9, 1.0, 0.0));
    assert_eq!(first.emissive, ColorF::new(0.0, 0.0, 0.0, 0.0));
    assert_eq!(first.toon.material_type, MaterialType::Toon2);
    assert_eq!(
        first.toon.outline_color,
        ColorF::new(0.15, 0.25, 0.35, 0.45)
    );
    // 原典は、モデルの座標での太さを、画面での太さの100分の1にする。
    assert_eq!(first.toon.outline_dot_width, 1.5);
    assert_eq!(first.toon.outline_width, 0.015);
    assert_eq!(second.toon.outline_dot_width, 0.0);
    assert_eq!(second.toon.outline_width, 0.0);
    assert!(model.material_number_order_draw());
    let culling: Vec<_> = (model.meshes().iter())
        .map(|mesh| (mesh.material, mesh.back_culling))
        .collect();
    assert_eq!(culling, [(0, MeshCulling::None), (1, MeshCulling::Left)]);
}

#[test]
fn 画像の番号からテクスチャを決める() {
    use MaterialBlendType::{Additive, Modulate};
    let material = |texture, sphere, sphere_mode, toon| PmxMaterial {
        texture,
        sphere,
        sphere_mode,
        toon,
        ..Default::default()
    };
    let mut pmx = with_materials(vec![
        material(1, 2, 1, PmxToon::Texture(1)),
        material(1, 2, 2, PmxToon::Shared(0)),
        material(3, 2, 0, PmxToon::Shared(9)),
        // 名前が空の画像と、画像がない指定。
        material(0, 0, 1, PmxToon::Texture(0)),
        material(-1, -1, 1, PmxToon::Texture(-1)),
        // 追加のテクスチャ座標で重ねる指定。
        material(-2, 2, 3, PmxToon::Shared(255)),
    ]);
    pmx.textures = vec!["", "a.bmp", "b.sph", "c.png"];
    let model = load(&pmx);
    let textures: Vec<_> = (model.textures().iter())
        .map(|texture| {
            let is_clamped = texture.address_mode_u == AddressMode::Clamp;
            assert_eq!(texture.address_mode_u, texture.address_mode_v);
            assert_eq!(texture.color_file_path.as_ref(), Some(&texture.name));
            assert_eq!(texture.alpha_file_path, None);
            assert_eq!(texture.filter_mode, FilterMode::Anisotropic);
            assert!(texture.bmp32_all_zero_alpha_to_xrgb8);
            (texture.name.as_str(), texture.reverse, is_clamped)
        })
        .collect();
    assert_eq!(
        textures,
        [
            ("a.bmp", true, true),
            ("a.bmp", false, false),
            ("b.sph", false, false),
            ("toon01.bmp", true, true),
            ("toon10.bmp", true, true),
            ("c.png", false, false),
            ("toon256.bmp", true, true),
        ]
    );
    let materials: Vec<_> = (model.materials().iter())
        .map(|material| {
            let layers: Vec<_> = (material.diffuse_layers.iter())
                .map(|layer| {
                    assert_eq!(layer.blend_type, LayerBlendType::Translucent);
                    layer.texture.unwrap()
                })
                .collect();
            let toon = &material.toon;
            assert_eq!(toon.diffuse_grad_blend_type, Modulate);
            assert_eq!(toon.specular_grad_blend_type, Additive);
            assert_eq!(toon.specular_grad_texture, GradTexture::Default);
            (layers, toon.sphere_map_texture, toon.diffuse_grad_texture)
        })
        .collect();
    let grad = GradTexture::Texture;
    assert_eq!(
        materials,
        [
            (vec![1], Some(2), grad(0)),
            (vec![1], Some(2), grad(3)),
            (vec![5], Some(2), grad(4)),
            (vec![], None, GradTexture::Default),
            (vec![], None, GradTexture::Default),
            (vec![], Some(2), grad(6)),
        ]
    );
    let blend_types: Vec<_> = [0, 1, 2, 5]
        .map(|index| model.materials()[index].toon.sphere_map_blend_type)
        .to_vec();
    assert_eq!(
        blend_types,
        [
            Modulate,
            Additive,
            MaterialBlendType::None,
            MaterialBlendType::None
        ]
    );
    // スフィアマップの画像がなければ、指定によらず、既定の合成方法のままにする。
    let mut pmx = with_materials(vec![
        material(-1, -1, 0, PmxToon::Texture(-1)),
        material(-1, -1, 2, PmxToon::Texture(-1)),
        material(-1, 0, 2, PmxToon::Texture(-1)),
    ]);
    pmx.textures = vec![""];
    for material in load(&pmx).materials() {
        assert_eq!(material.toon.sphere_map_texture, None);
        assert_eq!(material.toon.sphere_map_blend_type, Modulate);
    }
}

#[test]
fn 頂点の値を読む() {
    let vertex = |index: usize| {
        let base = index as f32;
        PmxVertex {
            position: f(base + 0.1, base + 0.2, base + 0.3),
            normal: [f(1.0, 0.0, 0.0), f(0.0, 1.0, 0.0), f(0.0, 0.0, 1.0)][index],
            uv: [base + 0.4, base + 0.5],
            edge_scale: base + 0.25,
            ..Default::default()
        }
    };
    let model = load(&Pmx {
        extra_uv_num: 2,
        vertices: (0..3).map(vertex).collect(),
        ..with_materials(vec![PmxMaterial::default()])
    });
    let [mesh] = model.meshes() else {
        panic!("{:?}", model.meshes());
    };
    let frame = &model.frames()[0];
    assert_eq!(mesh.uv_set_num, 1);
    assert_eq!(mesh.vertices.len(), 3);
    for (index, actual) in mesh.vertices.iter().enumerate() {
        let expected = vertex(index);
        let position = &frame.positions[actual.position as usize];
        assert_eq!(position.position, expected.position);
        assert_eq!(
            frame.normals[actual.normal as usize].normal,
            expected.normal
        );
        assert_eq!(mesh.uvs[index], expected.uv);
        assert_eq!(actual.toon_outline_scale, expected.edge_scale);
    }
}

#[test]
fn 変形方式ごとの重みを読む() {
    let deforms = [
        (Deform::Bdef1(1), vec![("1", 1.0)]),
        (Deform::Bdef1(-1), vec![]),
        (Deform::Bdef2([0, 2], 0.25), vec![("0", 0.25), ("2", 0.75)]),
        // 同じボーンの重みは合計する。
        (Deform::Bdef2([2, 2], 0.25), vec![("2", 1.0)]),
        // 0以下の重みは使わない。
        (Deform::Bdef2([0, 2], 1.0), vec![("0", 1.0)]),
        (Deform::Bdef2([0, 2], 0.0), vec![("2", 1.0)]),
        (Deform::Bdef2([0, 2], 1.5), vec![("0", 1.0)]),
        (
            Deform::Bdef4([3, 2, 1, 0], [0.5, 0.25, 0.125, 0.125]),
            vec![("3", 0.5), ("2", 0.25), ("1", 0.125), ("0", 0.125)],
        ),
        // 合計が1でなければ、1にする。
        (
            Deform::Bdef4([3, -1, 1, 4], [1.0, 1.0, 3.0, 1.0]),
            vec![("3", 0.25), ("1", 0.75)],
        ),
        (
            Deform::Sdef([3, 1], 0.375),
            vec![("3", 0.375), ("1", 0.625)],
        ),
    ];
    for (deform, expected) in deforms {
        let mut pmx = with_materials(vec![PmxMaterial::default()]);
        for vertex in &mut pmx.vertices {
            vertex.deform = deform.clone();
        }
        pmx.bones = ["0", "1", "2", "3"]
            .map(|name| bone(name, -1, f(1.0, 2.0, 3.0)))
            .to_vec();
        let model = load(&pmx);
        assert_eq!(weights(&model, 0, 2), expected, "{deform:?}");
        for bone in model.skin_bones() {
            let matrix = Matrix::translation(f(-1.0, -2.0, -3.0));
            assert_eq!(bone.model_local_matrix, matrix);
        }
    }
}

#[test]
fn 面を材質に順に割り当てる() {
    let material = |index_num| PmxMaterial {
        index_num,
        ..Default::default()
    };
    let model = load(&Pmx {
        vertices: vertices(6),
        // 最後の2つは、三角形にならない。
        indices: vec![0, 1, 2, 1, 2, 3, 2, 3, 4, 3, 4, 5, 0, 1],
        // 面のない材質と、端数のある材質。最後の面は、どの材質にも含まれない。
        materials: vec![material(0), material(6), material(1)],
        ..Default::default()
    });
    let meshes: Vec<_> = (model.meshes().iter())
        .map(|mesh| (mesh.material, corners(&model, mesh)))
        .collect();
    assert_eq!(
        meshes,
        [
            (1, vec![[0.0, 1.0, 2.0], [1.0, 2.0, 3.0], [3.0, 4.0, 5.0]]),
            (2, vec![[2.0, 3.0, 4.0]]),
        ]
    );
    let model = load(&Pmx {
        vertices: vertices(3),
        indices: vec![0, 1, 2],
        ..Default::default()
    });
    assert_eq!(model.materials()[0].name, "NoMaterial");
    assert_eq!(model.meshes().len(), 1);
}

#[test]
fn 頂点を動かすモーフをシェイプにする() {
    let model = load(&Pmx {
        vertices: vertices(6),
        indices: vec![0, 1, 2, 1, 2, 3, 3, 4, 5],
        morphs: vec![
            morph("あ", &[(4, f(0.0, 1.0, 0.0)), (3, f(0.0, 2.0, 0.0))]),
            morph("い", &[(5, f(0.0, 0.0, 3.0)), (4, f(4.0, 0.0, 0.0))]),
            morph("空", &[]),
        ],
        ..with_materials(vec![
            PmxMaterial {
                index_num: 6,
                ..Default::default()
            },
            PmxMaterial::default(),
        ])
    });
    // 動く面を、別のメッシュに分ける。元のメッシュは、材質を使う面がなくなっても残る。
    let meshes: Vec<_> = (model.meshes().iter())
        .map(|mesh| (mesh.material, mesh.shape, corners(&model, mesh)))
        .collect();
    assert_eq!(
        meshes,
        [
            (0, false, vec![[0.0, 1.0, 2.0]]),
            (1, false, vec![]),
            (0, true, vec![[1.0, 2.0, 3.0]]),
            (1, true, vec![[3.0, 4.0, 5.0]]),
        ]
    );
    // シェイプごとの、動く頂点の元の番号と、動く量。
    let positions = &model.frames()[0].positions;
    let shapes: Vec<_> = (model.shapes().iter())
        .map(|shape| {
            let mut vertices: Vec<_> = (shape.meshes.iter())
                .flat_map(|target| {
                    let mesh = &model.meshes()[target.mesh];
                    target.vertices.iter().map(move |vertex| {
                        let source = mesh.vertices[vertex.vertex as usize].position;
                        assert_eq!(vertex.normal, Vector::default());
                        let Vector { x, y, z } = vertex.position;
                        let number = positions[source as usize].position.x;
                        (target.mesh, number, [x, y, z])
                    })
                })
                .collect();
            vertices.sort_by(|left, right| left.partial_cmp(right).unwrap());
            (shape.name.as_str(), vertices)
        })
        .collect();
    assert_eq!(
        shapes,
        [
            (
                "あ",
                vec![
                    (2, 3.0, [0.0, 2.0, 0.0]),
                    (3, 3.0, [0.0, 2.0, 0.0]),
                    (3, 4.0, [0.0, 1.0, 0.0]),
                ]
            ),
            (
                "い",
                vec![(3, 4.0, [4.0, 0.0, 0.0]), (3, 5.0, [0.0, 0.0, 3.0])]
            ),
            ("空", vec![]),
        ]
    );
}
