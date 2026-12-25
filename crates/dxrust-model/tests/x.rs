//! Xファイルの読み込みの試験です。
//!
//! 入力は、Xファイルの仕様から`common/x.rs`で組み立てます。期待値は、仕様と、原典の`DxModelLoader0.cpp`の処理から決めます。

#[path = "common/x.rs"]
mod x;

use std::f64::consts::FRAC_1_SQRT_2;

use dxrust_core::{
    ColorF,
    ColorU8,
    math::{Matrix, MatrixD, Quaternion, Vector, VectorD},
};
use dxrust_model::*;
use x::*;

const TRUNCATED: ModelError = corrupted("データの途中で終わっています");
const UNEXPECTED: ModelError = corrupted("数値か文字列があるはずの所に、ありません");
const UNFINISHED: ModelError = corrupted("オブジェクトの途中で終わっています");
const BRACE: ModelError = corrupted("括弧の対応が正しくありません");
const NO_VERTEX: ModelError = corrupted("メッシュの頂点がありません");
const IDENTITY: [f64; 16] = translation(0.0, 0.0, 0.0);
const WHITE: [f64; 4] = [1.0; 4];

const fn corrupted(reason: &'static str) -> ModelError {
    ModelError::Corrupted { reason }
}

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn load_bytes(bytes: &[u8]) -> Result<ModelData, ModelError> {
    load_x(bytes, "モデル", &LoadModelOptions::default())
}

/// 全ての形式で同じ結果になることを確かめて、結果を返す。
#[track_caller]
fn try_load(objects: &[Object]) -> Result<ModelData, ModelError> {
    let result = load_bytes(&text(objects));
    assert_eq!(load_bytes(&binary(objects, 32)), result, "32ビット");
    assert_eq!(load_bytes(&binary(objects, 64)), result, "64ビット");
    result
}

#[track_caller]
fn load(objects: &[Object]) -> ModelData {
    try_load(objects).unwrap()
}

#[track_caller]
fn load_text(body: &str) -> ModelData {
    load_bytes(&text_file(body)).unwrap()
}

fn names(model: &ModelData) -> Vec<(&str, Option<usize>)> {
    (model.frames().iter())
        .map(|frame| (&*frame.name, frame.parent))
        .collect()
}

/// メッシュの、面ごとの頂点の座標。
fn positions(model: &ModelData, mesh: usize) -> Vec<[Vector; 3]> {
    let mesh = &model.meshes()[mesh];
    let positions = &model.frames()[mesh.frame].positions;
    (mesh.faces.iter())
        .map(|face| {
            face.vertices
                .map(|vertex| positions[mesh.vertices[vertex as usize].position as usize].position)
        })
        .collect()
}

/// 頂点ごとの、ボーンのフレームの番号と重み。
fn weights(model: &ModelData, frame: usize) -> Vec<Vec<(usize, f32)>> {
    let frame = &model.frames()[frame];
    (frame.positions.iter())
        .map(|position| {
            (frame.weights(position).iter())
                .map(|weight| {
                    let bone = frame.use_skin_bones[weight.bone];
                    (model.skin_bones()[bone].frame, weight.weight)
                })
                .collect()
        })
        .collect()
}

#[track_caller]
fn assert_near(actual: &MatrixD, expected: [f64; 16]) {
    let expected = expected.as_chunks::<4>().0;
    for (actual, expected) in actual.m.as_flattened().iter().zip(expected.as_flattened()) {
        assert!((actual - expected).abs() < 1e-6, "{actual} {expected}");
    }
}

#[test]
fn 形式を判定する() {
    assert_eq!(
        ModelFormat::detect(b"xof 0303txt 0032"),
        Some(ModelFormat::X)
    );
    assert_eq!(ModelFormat::detect(b"xof"), None);
    assert_eq!(load_bytes(b"xof"), Err(ModelError::UnknownFormat));
    assert_eq!(load_bytes(b""), Err(ModelError::UnknownFormat));
    assert_eq!(load_bytes(b"xof 0303txt 003"), Err(TRUNCATED));
    for format in ["tzip", "bzip", "com "] {
        assert_eq!(
            load_bytes(format!("xof 0303{format}0032").as_bytes()),
            Err(ModelError::Unsupported {
                reason: "テキスト形式とバイナリ形式のどちらでもないXファイル"
            })
        );
    }
    // 中身がなくても、正しいファイルになる。
    let model = load(&[]);
    assert_eq!(model.name(), "モデル");
    assert!(model.frames().is_empty() && model.materials().is_empty());
}

#[test]
fn フレームの階層を読む() {
    let model = load(&[
        frame(
            "体",
            vec![
                transform(translation(1.0, 2.0, 3.0)).into(),
                frame("腕", vec![frame("手", vec![]).into()]).into(),
                frame("脚", vec![transform(translation(0.0, -1.0, 0.5)).into()]).into(),
            ],
        ),
        frame("", vec![]),
    ]);
    assert_eq!(
        names(&model),
        [
            ("体", None),
            ("腕", Some(0)),
            ("手", Some(1)),
            ("脚", Some(0)),
            ("", None)
        ]
    );
    let translates: Vec<_> = model.frames().iter().map(|frame| frame.translate).collect();
    let zero = Vector::default();
    assert_eq!(
        translates,
        [f(1.0, 2.0, 3.0), zero, zero, f(0.0, -1.0, 0.5), zero]
    );
    assert!((model.frames().iter()).all(|frame| frame.scale == f(1.0, 1.0, 1.0)));
}

#[test]
fn フレームの行列を分ける() {
    let s = FRAC_1_SQRT_2;
    let matrices = [
        // 3つの軸の回転と、軸ごとに違う拡大率。
        [
            0.0, 2.0, 0.0, 0.0, -0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 1.0, 2.0, 3.0, 1.0,
        ],
        [
            s, 0.0, -s, 0.0, 0.5, s, 0.5, 0.0, 0.5, -s, 0.5, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        // Y軸で90度回し、X軸とZ軸の回転を区別できない向き。
        [
            0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        // それぞれの軸の鏡像と、全ての軸の反転。
        [
            -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        [
            1.0, 0.0, 0.0, 0.0, 0.0, -2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        [
            s, s, 0.0, 0.0, -s, s, 0.0, 0.0, 0.0, 0.0, -3.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        [
            -1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        // 長さが0の軸。
        [
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        [
            0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        [
            0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        [
            0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        [
            1.0, 2.0, -3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        [
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, -1.0, 0.25, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        [
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 4.0, 5.0, 6.0, 1.0,
        ],
    ];
    for matrix in matrices {
        let model = load(&[frame("a", vec![transform(matrix).into()])]);
        assert_near(&model.frames()[0].local_matrix(), matrix);
    }
}

#[test]
fn せん断を含む行列は近い変形にする() {
    // 2つ目の軸は、1つ目の軸に垂直な成分だけになる。
    let matrix = [
        1.0, 0.0, 0.0, 0.0, 0.5, 2.0, 0.0, 0.0, 0.25, 0.75, 3.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let model = load(&[frame("a", vec![transform(matrix).into()])]);
    assert_near(
        &model.frames()[0].local_matrix(),
        [
            1.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
    );
}

#[test]
fn 行列の4列目を使わない() {
    let mut matrix = translation(1.0, 2.0, 3.0);
    for value in matrix.iter_mut().skip(3).step_by(4) {
        *value = 9.0;
    }
    let model = load(&[frame("a", vec![transform(matrix).into()])]);
    assert_near(
        &model.frames()[0].local_matrix(),
        translation(1.0, 2.0, 3.0),
    );
}

#[test]
fn メッシュの全ての値を読む() {
    let square = [
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [2.0, 1.0, 0.0],
        [2.0, 0.0, 0.5],
    ];
    let children = vec![
        object(
            "MeshNormals",
            "",
            [
                vectors(&[[0.0, 0.0, -1.0], [0.0, 1.0, 0.0]]).to_vec(),
                vec![faces(&[&[0, 1, 0], &[1, 1, 0]])],
            ]
            .concat(),
        ),
        object(
            "MeshTextureCoords",
            "",
            vec![
                ints(&[4]),
                floats(&[0.0, 0.0, 0.25, 0.0, 0.5, 0.75, 1.0, -1.5]),
            ],
        ),
        object(
            "MeshVertexColors",
            "",
            vec![
                ints(&[2]),
                ints(&[3]),
                floats(&[1.0, 0.0, 0.2, 0.4]),
                ints(&[0]),
                floats(&[0.0, 0.6, 1.0, 1.0]),
            ],
        ),
    ];
    let model = load(&[mesh("", &square, &[&[0, 1, 2], &[2, 3, 0]], children)]);
    let expected = [
        [f(0.0, 0.0, 0.0), f(0.0, 1.0, 0.0), f(2.0, 1.0, 0.0)],
        [f(2.0, 1.0, 0.0), f(2.0, 0.0, 0.5), f(0.0, 0.0, 0.0)],
    ];
    assert_eq!(positions(&model, 0), expected);
    let mesh = &model.meshes()[0];
    let corners: Vec<_> = (mesh.faces.iter().flat_map(|face| face.vertices))
        .map(|vertex| {
            let normal = mesh.vertices[vertex as usize].normal as usize;
            (
                model.frames()[0].normals[normal].normal,
                mesh.vertex_uvs(vertex as usize)[0],
                mesh.vertices[vertex as usize].diffuse,
            )
        })
        .collect();
    let (front, up) = (f(0.0, 0.0, -1.0), f(0.0, 1.0, 0.0));
    let color = |r, g, b, a| ColorU8 { r, g, b, a };
    let white = color(255, 255, 255, 255);
    assert_eq!(
        corners,
        [
            (front, [0.0, 0.0], color(0, 153, 255, 255)),
            (up, [0.25, 0.0], white),
            (front, [0.5, 0.75], white),
            (up, [0.5, 0.75], white),
            (up, [1.0, -1.5], color(255, 0, 51, 102)),
            (front, [0.0, 0.0], color(0, 153, 255, 255)),
        ]
    );
    // 左手系で、裏の面は描かない。
    assert!(!model.right_hand());
    assert_eq!(mesh.back_culling, MeshCulling::Left);
}

#[test]
fn 頂点カラーの範囲を見分ける() {
    let colors = |values: [f64; 4]| {
        let children = vec![object(
            "MeshVertexColors",
            "",
            vec![ints(&[1, 0]), floats(&values)],
        )];
        let model = load(&[triangle("", children)]);
        let mesh = &model.meshes()[0];
        mesh.vertices[mesh.faces[0].vertices[0] as usize].diffuse
    };
    let color = |r, g, b, a| ColorU8 { r, g, b, a };
    // 0から255までの値を書くソフトのファイル。
    assert_eq!(colors([255.0, 0.0, 51.0, 128.0]), color(255, 0, 51, 128));
    assert_eq!(colors([254.0, 0.0, 0.0, 2.0]), color(254, 0, 0, 2));
    assert_eq!(colors([2.0, 0.0, 0.0, 0.0]), color(2, 0, 0, 0));
    // 1を少し超える値は、0から1までの値とみなす。
    assert_eq!(colors([1.0, 0.2, 0.0, 1.0]), color(255, 51, 0, 255));
    assert_eq!(colors([1.9, 0.2, 0.0, 1.0]), color(255, 51, 0, 255));
}

#[test]
fn 角の数が違う面を読む() {
    let points: Vec<_> = (0..40)
        .map(|index| {
            let angle = f64::from(index) * -0.15;
            [angle.cos(), angle.sin(), 0.0]
        })
        .collect();
    let all: Vec<_> = (0..40).collect();
    // 角が3つより少ない面は、描かない。
    let model = load(&[mesh(
        "",
        &points,
        &[&[0], &[1, 2], &all, &[], &[3, 4, 5]],
        vec![],
    )]);
    let positions = positions(&model, 0);
    assert_eq!(positions.len(), 38 + 1);
    let point = |index: usize| f(points[index][0] as f32, points[index][1] as f32, 0.0);
    assert_eq!(positions[38], [point(3), point(4), point(5)]);

    // 描かない面の分だけ、材質の番号がずれない。
    let children = vec![object(
        "MeshMaterialList",
        "",
        vec![
            ints(&[2, 3, 0, 0, 1]),
            material("a", WHITE, None).into(),
            material("b", WHITE, None).into(),
        ],
    )];
    let model = load(&[mesh(
        "",
        &points,
        &[&[0, 1], &[0, 1, 2], &[3, 4, 5]],
        children,
    )]);
    let used: Vec<_> = (0..model.meshes().len())
        .map(|mesh| (model.meshes()[mesh].material, model.mesh_triangle_num(mesh)))
        .collect();
    assert_eq!(used, [(0, 1), (1, 1)]);
}

#[test]
fn 法線がなければ計算する() {
    let model = load(&[triangle("", vec![])]);
    let normals: Vec<_> = (model.frames()[0].normals.iter())
        .map(|normal| normal.normal)
        .collect();
    assert!(normals.iter().all(|&normal| normal == f(0.0, 0.0, -1.0)));
    assert!(!normals.is_empty());
}

#[test]
fn 材質を読む() {
    let list = |values: &[i32], materials: Vec<Item>| {
        let items = [vec![ints(values)], materials].concat();
        triangle("", vec![object("MeshMaterialList", "", items)])
    };
    let model = load(&[
        material("赤", [1.0, 0.5, 0.25, 0.5], Some("絵\\表.png")),
        material("青", [0.0, 0.0, 1.0, 1.0], Some("")),
        list(
            &[3, 1, 1],
            vec![
                Item::Reference("青"),
                material("", [0.0, 1.0, 0.0, 0.0], Some("絵\\表.png")).into(),
                Item::Reference("赤"),
            ],
        ),
        list(&[1, 1, 0], vec![Item::Reference("青")]),
        triangle("", vec![]),
    ]);
    let names: Vec<_> = (model.materials().iter())
        .map(|material| (&*material.name, material.draw_blend_param))
        .collect();
    assert_eq!(names, [("赤", 127), ("青", 255), ("", 0), ("Normal", 255)]);
    let used: Vec<_> = model.meshes().iter().map(|mesh| mesh.material).collect();
    // 面が使わない材質も、メッシュの内容の順に並ぶ。
    assert_eq!(
        (0..model.meshes().len())
            .filter(|&mesh| model.mesh_triangle_num(mesh) > 0)
            .map(|mesh| used[mesh])
            .collect::<Vec<_>>(),
        [2, 1, 3]
    );

    let material = &model.materials()[0];
    assert_eq!(material.diffuse, ColorF::new(1.0, 0.5, 0.25, 1.0));
    assert_eq!(material.power, 8.0);
    assert_eq!(material.specular, ColorF::new(0.25, 0.5, 0.75, 0.0));
    assert_eq!(material.emissive, ColorF::new(0.125, 0.375, 0.625, 0.0));
    assert_eq!(material.ambient, Material::default().ambient);

    // 同じ画像は、1つのテクスチャになる。
    let layers = |material: usize| -> Vec<_> {
        (model.materials()[material].diffuse_layers.iter())
            .map(|layer| (layer.texture, layer.blend_type))
            .collect()
    };
    let layer = (Some(0), LayerBlendType::Translucent);
    assert_eq!(
        [layers(0), layers(1), layers(2)],
        [vec![layer], vec![], vec![layer]]
    );
    let paths: Vec<_> = (model.textures().iter())
        .map(|texture| texture.color_file_path.as_deref())
        .collect();
    assert_eq!(paths, [Some("絵\\表.png")]);
    let texture = &model.textures()[0];
    assert_eq!(texture.address_mode_u, AddressMode::Wrap);
    assert_eq!(texture.address_mode_v, AddressMode::Wrap);
    assert_eq!(texture.filter_mode, FilterMode::Anisotropic);
    assert!(!texture.reverse);
}

#[test]
fn 不透明度を合成の強さにする() {
    let param = |alpha| {
        let color = [1.0, 1.0, 1.0, alpha];
        load(&[material("a", color, None)]).materials()[0].draw_blend_param
    };
    assert_eq!(
        [0.0, 0.999, 1.0, 1.5, -0.5].map(param),
        [0, 254, 255, 255, 0]
    );
}

#[test]
fn 全ての面が同じ材質のときの省略() {
    let model = |indices: &[i32]| {
        try_load(&[mesh(
            "",
            &[[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
            &[&[0, 1, 2], &[2, 1, 0]],
            vec![object(
                "MeshMaterialList",
                "",
                vec![
                    ints(indices),
                    material("a", WHITE, None).into(),
                    material("b", WHITE, None).into(),
                ],
            )],
        )])
    };
    let used = |model: ModelData| -> Vec<_> {
        (0..model.meshes().len())
            .map(|mesh| (model.meshes()[mesh].material, model.mesh_triangle_num(mesh)))
            .filter(|&(_, num)| num > 0)
            .collect()
    };
    // 面の数と番号の数が違えば、全ての面が0番の材質になる。
    assert_eq!(used(model(&[2, 1, 1]).unwrap()), [(0, 2)]);
    assert_eq!(used(model(&[2, 2, 0, 1]).unwrap()), [(0, 1), (1, 1)]);
    assert_eq!(model(&[2, 2, 0, 2]), Err(corrupted("面の材質がありません")));
    // 面がなければ、材質もなくてよい。
    let list = object("MeshMaterialList", "", vec![ints(&[0, 1, 0])]);
    load(&[mesh("", &[], &[], vec![list])]);
    for num in [1, 3] {
        assert_eq!(
            model(&[num, 2, 0, 0]),
            Err(corrupted(
                "メッシュの材質の個数が、記録された個数と違います"
            ))
        );
    }
}

#[test]
fn メッシュをフレームに付ける() {
    // 名前のあるメッシュは、その名前の子フレームに付く。
    let model = load(&[
        triangle("上", vec![]),
        triangle("", vec![]),
        triangle("共有", vec![]),
        frame(
            "a",
            vec![
                triangle("名前", vec![]).into(),
                frame("子", vec![]).into(),
                triangle("", vec![]).into(),
                Item::Reference("共有"),
            ],
        ),
        frame("b", vec![Item::Reference("共有")]),
    ]);
    assert_eq!(
        names(&model),
        [
            ("a", None),
            ("名前", Some(0)),
            ("共有", Some(0)),
            ("子", Some(0)),
            ("b", None),
            ("共有", Some(4)),
            ("上", None),
            ("Mesh", None),
        ]
    );
    let nums: Vec<_> = (0..8)
        .map(|frame| model.frame_triangle_num(frame))
        .collect();
    assert_eq!(nums, [1, 1, 1, 0, 0, 1, 1, 1]);
}

#[test]
fn ボーンの重みを読む() {
    let offset = [
        1.0, 2.0, 3.0, 0.0, 4.0, 5.0, 6.0, 0.0, 7.0, 8.0, 9.0, 0.0, 10.0, 11.0, 12.0, 1.0,
    ];
    let model = load(&[
        frame("腰", vec![frame("胸", vec![]).into()]),
        frame(
            "服",
            vec![
                triangle(
                    "",
                    vec![
                        object("XSkinMeshHeader", "", vec![ints(&[2, 4, 2])]),
                        skin_weights("胸", &[(2, 0.75), (0, 1.0)], offset),
                        // 0と負の重みは使わない。合計は1にする。
                        skin_weights("腰", &[(0, 3.0), (2, 0.0), (1, -1.0)], IDENTITY),
                    ],
                )
                .into(),
            ],
        ),
    ]);
    // 重みのない頂点は、メッシュのフレームに付く。
    assert_eq!(
        weights(&model, 2),
        [vec![(1, 0.25), (0, 0.75)], vec![(2, 1.0)], vec![(1, 1.0)]]
    );
    let bone = (model.skin_bones().iter())
        .find(|bone| bone.frame == 1)
        .unwrap();
    let mut expected = Matrix::IDENTITY;
    for (row, values) in expected.m.iter_mut().zip(offset.as_chunks::<4>().0) {
        *row = values.map(|value| value as f32);
    }
    assert_eq!(bone.model_local_matrix, expected);
}

#[test]
fn 一つの頂点に多くの重みを付けられる() {
    // 同じボーンの重みは、1つにまとまる。
    let mut children = vec![skin_weights("a", &[(0, 1.0), (1, 1.0), (2, 1.0)], IDENTITY)];
    children.extend((0..300).map(|_| skin_weights("b", &[(0, 0.01)], IDENTITY)));
    let model = load(&[
        frame("a", vec![]),
        frame("b", vec![]),
        triangle("", children),
    ]);
    let weights = weights(&model, 2);
    assert_eq!(weights[1..], [[(0, 1.0)], [(0, 1.0)]]);
    let total = |frame| -> f32 {
        (weights[0].iter().filter(|weight| weight.0 == frame))
            .map(|weight| weight.1)
            .sum()
    };
    assert!((total(0) - 0.25).abs() < 1e-5 && (total(1) - 0.75).abs() < 1e-5);
}

#[test]
fn アニメーションを読む() {
    let s = FRAC_1_SQRT_2;
    let matrix = translation(4.0, 5.0, 6.0);
    let model = load(&[
        frame("a", vec![frame("b", vec![]).into()]),
        frame("c", vec![]),
        object(
            "AnimationSet",
            "歩く",
            vec![
                animation(
                    "b",
                    vec![
                        // クォータニオンは、W、X、Y、Zの順。
                        animation_key(0, &[(0, &[1.0, 0.0, 0.0, 0.0]), (10, &[s, s, 0.0, 0.0])]),
                        animation_key(1, &[(0, &[1.0, 2.0, 3.0])]),
                        animation_key(2, &[(5, &[1.0, 0.0, 0.0]), (30, &[2.0, 4.0, 6.0])]),
                    ],
                )
                .into(),
                animation("c", vec![animation_key(4, &[(-3, &matrix), (20, &matrix)])]).into(),
                animation("ない", vec![animation_key(2, &[(99, &[0.0; 3])])]).into(),
            ],
        ),
        object(
            "AnimationSet",
            "",
            vec![
                animation(
                    "a",
                    vec![animation_key(3, &[(2, &matrix)]), animation_key(0, &[])],
                )
                .into(),
            ],
        ),
    ]);
    let sets: Vec<_> = (model.anim_sets().iter())
        .map(|set| (&*set.name, set.max_time, set.anims.len()))
        .collect();
    assert_eq!(sets, [("歩く", 30.0, 2), ("", 2.0, 1)]);

    let (s, matrix) = (
        s as f32,
        model.anim_sets()[1].anims[0].key_sets[0].keys.clone(),
    );
    let mut expected = Matrix::IDENTITY;
    expected.m[3] = [4.0, 5.0, 6.0, 1.0];
    assert_eq!(matrix, AnimKeys::Matrix4x4(vec![expected]));
    let key_set = |target, times: &[f32], keys| AnimKeySet {
        target,
        times: AnimTimes::Keys(times.to_vec()),
        keys,
    };
    let anim = &model.anim_sets()[0].anims[0];
    assert_eq!((anim.frame, anim.max_time), (1, 30.0));
    assert_eq!(
        anim.key_sets,
        [
            key_set(
                AnimTarget::Rotate,
                &[0.0, 10.0],
                AnimKeys::QuaternionX(vec![
                    Quaternion::new(0.0, 0.0, 0.0, 1.0),
                    Quaternion::new(s, 0.0, 0.0, s),
                ]),
            ),
            key_set(
                AnimTarget::Scale,
                &[0.0],
                AnimKeys::Vector(vec![f(1.0, 2.0, 3.0)]),
            ),
            key_set(
                AnimTarget::Translate,
                &[5.0, 30.0],
                AnimKeys::Vector(vec![f(1.0, 0.0, 0.0), f(2.0, 4.0, 6.0)]),
            ),
        ]
    );
    let anim = &model.anim_sets()[0].anims[1];
    assert_eq!(anim.frame, 2);
    // DxLibで保存したファイルには、負の時刻がある。
    assert_eq!(anim.key_sets[0].times, AnimTimes::Keys(vec![-3.0, 20.0]));
}

#[test]
fn クォータニオンの回る向き() {
    // 仕様の向きでは、X軸で90度回るクォータニオンが、Y軸をZ軸の負の向きに移す。
    let s = FRAC_1_SQRT_2;
    let model = load(&[
        frame("a", vec![]),
        object(
            "AnimationSet",
            "",
            vec![animation("a", vec![animation_key(0, &[(0, &[s, s, 0.0, 0.0])])]).into()],
        ),
    ]);
    let playback = AnimPlayback::new(&model, &model, 0, false);
    let matrix = model.anim_local_matrices(&[(&playback, &model)])[0];
    let moved = VectorD::new(0.0, 1.0, 0.0).transform(&matrix);
    assert!(
        (moved - VectorD::new(0.0, 0.0, -1.0)).size() < 1e-6,
        "{moved:?}"
    );
}

#[test]
fn 同じ名前では最初のものを使う() {
    let model = load(&[
        material("m", [1.0, 0.0, 0.0, 1.0], None),
        material("m", [0.0, 1.0, 0.0, 1.0], None),
        frame("f", vec![]),
        frame("f", vec![]),
        // 種類が違えば、同じ名前でもよい。
        frame("m", vec![]),
        triangle(
            "",
            vec![
                object(
                    "MeshMaterialList",
                    "",
                    vec![ints(&[1, 1, 0]), Item::Reference("m")],
                ),
                skin_weights("f", &[(0, 1.0), (1, 1.0), (2, 1.0)], IDENTITY),
            ],
        ),
    ]);
    assert_eq!(model.meshes()[0].material, 0);
    assert_eq!(model.skin_bones()[0].frame, 0);
}

#[test]
fn 使わないオブジェクトを読み飛ばす() {
    let extra = |name| {
        object(
            "Extra",
            name,
            vec![
                ints(&[1, 2]),
                floats(&[0.5]),
                string("}a{{//"),
                triangle("", vec![]).into(),
                Item::Reference("a"),
            ],
        )
    };
    // 使うオブジェクトの、余分な値も読み飛ばす。
    let extra_values = object(
        "FrameTransformMatrix",
        "",
        vec![
            floats(&translation(1.0, 0.0, 0.0)),
            floats(&[7.0]),
            ints(&[1]),
            string("}"),
        ],
    );
    let model = load(&[
        extra(""),
        frame(
            "a",
            vec![
                extra("名前").into(),
                extra_values.into(),
                triangle("", vec![]).into(),
            ],
        ),
        extra("b"),
    ]);
    assert_eq!(names(&model), [("a", None)]);
    assert_eq!(model.frame_triangle_num(0), 1);
    assert_eq!(model.frames()[0].translate, f(1.0, 0.0, 0.0));
}

#[test]
fn テキストの書き方の違いを読む() {
    let expected = load(&[
        frame("My Frame #1", vec![triangle("", vec![]).into()]),
        frame("ソ表", vec![]),
    ]);
    // GUID、コメント、大文字と小文字、改行、区切りの個数。2バイト目が`\`や`{`になる文字は、括弧ではない。
    let model = load_text(
        "template Frame {\r\n <3D82AB46-62DA-11cf-AB39-0020AF71E433>\r\n [...]\r\n}\r\n\
         # comment { \"\r\n// comment } \"\r\n\
         frame My Frame #1{<3D82AB46-62DA-11cf-AB39-0020AF71E433>// {\n\
         MESH{3;0;0;0;;;,0,1,0,//}\n1.0f,+0,-0e2;;1;3;0,1,2;;}}\n\
         Frame <3D82AB46-62DA-11cf-AB39-0020AF71E433> ソ表\n{}\0\0",
    );
    assert_eq!(model, expected);
    // 終わりの改行がないコメント。
    assert!(load_text("// a").frames().is_empty());
    assert!(load_text("Frame a{}#").frames().len() == 1);
    // 括弧と同じ値を2バイト目に持つ文字。
    let model = load_text("Frame a{Extra{ボ{ポ}}}Frame ボ{}Extra ポ{}Frame b{}");
    assert_eq!(names(&model), [("a", None), ("ボ", None), ("b", None)]);
}

#[test]
fn 小数の書き方の違いを読む() {
    let x = |value: &str| {
        let body =
            format!("Frame{{FrameTransformMatrix{{1,0,0,0,0,1,0,0,0,0,1,0,{value},0,0,1}}}}");
        load_bytes(&text_file(&body)).map(|model| model.frames()[0].translate.x)
    };
    for (text, value) in [
        ("1.5", 1.5),
        ("-.5", -0.5),
        ("+2.", 2.0),
        ("25e-1", 2.5),
        ("1.5E+2", 150.0),
        ("3e", 3.0),
        ("3e+", 3.0),
        // Visual C++の`printf`が書く、有限でない値。DxLibと同じく、数字の部分だけを読む。
        ("1.#QNAN0", 1.0),
        ("-1.#IND00", -1.0),
    ] {
        assert_eq!(x(text), Ok(value), "{text}");
    }
    for text in ["nan", "inf", "-", ".", "+-1", "\"1\"", "e5"] {
        assert_eq!(x(text), Err(UNEXPECTED), "{text}");
    }
}

#[test]
fn テキストの誤りを返す() {
    let load = |body: &str| load_bytes(&text_file(body)).map(|_| ());
    for (body, error) in [
        ("Frame a {", UNFINISHED),
        ("Frame a { Mesh { 0; 0;", UNFINISHED),
        ("Frame a", TRUNCATED),
        ("Frame a }", BRACE),
        ("Frame a { {b", TRUNCATED),
        ("Frame a { {b { } }", BRACE),
        ("Frame a \"b\" { }", BRACE),
        ("}", BRACE),
        ("Frame a { } }", BRACE),
        ("Extra {", TRUNCATED),
        ("Extra { \"", TRUNCATED),
        ("\"", TRUNCATED),
        ("Mesh { 1; 0; 0;", UNEXPECTED),
        ("Mesh { 4294967295; 0;", UNEXPECTED),
        ("Mesh { -1; }", UNEXPECTED),
        ("Mesh { 4294967296; }", UNEXPECTED),
        ("Mesh { }", UNEXPECTED),
        ("TextureFilename { a; }", UNEXPECTED),
        ("TextureFilename { \"a", TRUNCATED),
        ("AnimationKey { 2; 1; 2147483648; 3; 0;0;0; }", UNEXPECTED),
    ] {
        assert_eq!(load(body), Err(error), "{body}");
    }
}

#[test]
fn バイナリの書き方の違いを読む() {
    let expected = load(&[frame("a", vec![triangle("", vec![]).into()])]);
    let name = |name: &str| [token(1), vec![name.len() as u8, 0, 0, 0], name.into()].concat();
    let int = |value: u8| [token(3), vec![value, 0, 0, 0]].concat();
    let float = |values: &[f32]| {
        let mut bytes = [token(7), vec![values.len() as u8, 0, 0, 0]].concat();
        bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
        bytes
    };
    // テンプレートの宣言、GUID、区切り、1つずつの整数、分けた小数の並び。
    let file = [
        b"xof 0302bin 0032".to_vec(),
        token(31),
        name("Mesh"),
        token(10),
        [token(5), vec![0xaa; 16]].concat(),
        token(41),
        name("nVertices"),
        token(20),
        token(52),
        token(14),
        token(18),
        token(15),
        token(11),
        name("Frame"),
        name("a"),
        token(10),
        name("Mesh"),
        token(10),
        [token(5), vec![0x0b; 16]].concat(),
        int(3),
        float(&[0.0]),
        token(19),
        float(&[]),
        float(&[0.0, 0.0, 0.0, 1.0]),
        float(&[0.0, 1.0, 0.0, 0.0]),
        int(1),
        int(3),
        [token(6), vec![2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]].concat(),
        [token(7), vec![0; 4]].concat(),
        int(2),
        token(11),
        token(11),
    ]
    .concat();
    assert_eq!(load_bytes(&file), Ok(expected));

    // どこで切れても、エラーになる。
    let body = 16 + file[16..].len();
    let template_end = file.windows(2).position(|bytes| bytes == [11, 0]).unwrap();
    for length in template_end + 3..body {
        let error = load_bytes(&file[..length]).unwrap_err();
        assert!(
            [TRUNCATED, UNEXPECTED, UNFINISHED, BRACE].contains(&error),
            "{length} {error}"
        );
    }
}

#[test]
fn バイナリの誤りを返す() {
    let load = |parts: &[&[u8]]| {
        let file = [b"xof 0303bin 0032", &*parts.concat()].concat();
        load_bytes(&file).map(|_| ())
    };
    let frame = b"\x01\0\x05\0\0\0Frame";
    let mesh = b"\x01\0\x04\0\0\0Mesh\x0a\0";
    let unknown = corrupted("知らない種類のトークンがあります");
    for kind in [0, 4, 8, 9, 21, 30, 32, 39, 53, 0xffff_u16] {
        assert_eq!(load(&[&kind.to_le_bytes()]), Err(unknown.clone()), "{kind}");
    }
    assert_eq!(load(&[b"\x01"]), Err(TRUNCATED));
    assert_eq!(load(&[b"\x01\0\xff\xff\xff\xffa"]), Err(TRUNCATED));
    assert_eq!(load(&[b"\x06\0\xff\xff\xff\xffa"]), Err(TRUNCATED));
    assert_eq!(load(&[b"\x05\0a"]), Err(TRUNCATED));
    assert_eq!(load(&[b"\x0b\0"]), Err(BRACE));
    assert_eq!(load(&[frame, b"\x0b\0"]), Err(BRACE));
    assert_eq!(load(&[frame, b"\x0a\0"]), Err(UNFINISHED));
    // 整数の所に小数がある。
    assert_eq!(load(&[mesh, b"\x07\0\x01\0\0\0\0\0\0\0"]), Err(UNEXPECTED));
    // 頂点の座標の所に整数がある。
    assert_eq!(
        load(&[mesh, b"\x03\0\x01\0\0\0\x03\0\0\0\0\0"]),
        Err(UNEXPECTED)
    );
}

#[test]
fn メッシュの誤りを返す() {
    let normal = |face: &[&[i32]]| {
        let items = [vectors(&[[0.0, 0.0, -1.0]]).to_vec(), vec![faces(face)]].concat();
        triangle("", vec![object("MeshNormals", "", items)])
    };
    let color = |vertex| {
        let items = vec![ints(&[1, vertex]), floats(&WHITE)];
        triangle("", vec![object("MeshVertexColors", "", items)])
    };
    let uv = |num: i32| {
        let items = vec![ints(&[num]), floats(&vec![0.0; num as usize * 2])];
        triangle("", vec![object("MeshTextureCoords", "", items)])
    };
    let bone = |name, vertex| {
        let children = vec![skin_weights(name, &[(vertex, 1.0)], IDENTITY)];
        frame("a", vec![triangle("", children).into()])
    };
    let points = [[0.0; 3]; 3];
    for object in [normal(&[&[0, 0, 0]]), color(2), uv(3), bone("a", 2)] {
        load(&[object]);
    }
    for (object, error) in [
        (mesh("", &points, &[&[0, 1, 3]], vec![]), NO_VERTEX),
        (mesh("", &points, &[&[0, 3]], vec![]), NO_VERTEX),
        (color(3), NO_VERTEX),
        (bone("a", 3), NO_VERTEX),
        (bone("b", 0), corrupted("ボーンのフレームがありません")),
        (normal(&[&[0, 0, 1]]), corrupted("面の法線がありません")),
        (normal(&[]), corrupted("面と、面の法線の個数が違います")),
        (
            normal(&[&[0, 0, 0, 0]]),
            corrupted("面の頂点と法線の個数が違います"),
        ),
        (uv(2), corrupted("頂点とテクスチャ座標の個数が違います")),
        (uv(4), corrupted("頂点とテクスチャ座標の個数が違います")),
    ] {
        assert_eq!(try_load(&[object]), Err(error));
    }
}

#[test]
fn アニメーションのキーの誤りを返す() {
    let short = corrupted("アニメーションのキーの値が足りません");
    let unknown = corrupted("知らない種類のアニメーションのキーがあります");
    for (key_type, num, expected) in [
        (0, 4, None),
        (0, 3, Some(&short)),
        (1, 3, None),
        (1, 2, Some(&short)),
        (2, 3, None),
        (2, 2, Some(&short)),
        (3, 16, None),
        (4, 16, None),
        (4, 15, Some(&short)),
        // 多い値は、読み飛ばす。
        (2, 5, None),
        (5, 16, Some(&unknown)),
    ] {
        let key = animation_key(key_type, &[(0, &vec![0.0; num]), (1, &vec![0.0; num])]);
        assert_eq!(
            try_load(&[key]).err().as_ref(),
            expected,
            "{key_type} {num}"
        );
    }
}

#[test]
fn 深い階層を読む() {
    let depth = 20000;
    let model = load_text(&("Frame a{".repeat(depth) + &"}".repeat(depth)));
    assert_eq!(model.frames().len(), depth);
    assert_eq!(model.frames()[depth - 1].parent, Some(depth - 2));
    let extra = format!("{}{}", "Extra{".repeat(depth), "}".repeat(depth));
    assert!(load_text(&extra).frames().is_empty());
}

#[test]
fn 参照で増える量の上限() {
    let too_large = Err(ModelError::TooLarge {
        reason: "メッシュの頂点や、アニメーションのキーなどの個数",
    });
    let load = |body: &str| load_bytes(&text_file(body)).map(|model| model.frames().len());
    // 1つのメッシュは100個分と、頂点3個、角3個、面1個。子フレームが1個と名前1バイト分。
    let body = |num: usize| {
        let mesh = "Mesh X{3;0;0;0;0;1;0;1;0;0;1;3;0,1,2;}";
        format!("{mesh}Frame{{{}}}", "{X}".repeat(num))
    };
    // 参照を1つ増やすと、ファイルも3バイト増える。
    let num = ((1 << 22) + text_file(&body(0)).len()) / (109 - 3) + 1;
    assert_eq!(load(&body(num - 1)), Ok(num));
    assert_eq!(load(&body(num)), too_large);

    // キーの複製。
    let keys = "0;3;0;0;0;".repeat(50000);
    let body = |num: usize| {
        let references = "{K}".repeat(num);
        format!(
            "Frame A{{}}AnimationKey K{{2;50000;{keys}}}AnimationSet{{Animation{{{{A}}{references}}}}}"
        )
    };
    assert_eq!(load(&body(90)), Ok(1));
    assert_eq!(load(&body(100)), too_large);
}

#[test]
fn 参照で増える量を種類ごとに数える() {
    // 1つにつき50000個か、それより多い量のものを、何度も参照する。
    let mesh = |children: &str| {
        let body = format!("Mesh X{{3;0;0;0;0;1;0;1;0;0;1;3;0,1,2;{children}}}");
        (body, "Frame A{", "{X}", "}")
    };
    let anims = |body: String, start| (body, start, "{K}", "}}");
    let num = 50000;
    let links = "{Z}".repeat(num);
    let material = "Material M{1;1;1;1;0;0;0;0;0;0;0;}";
    let list = |links: &str, num| format!("{material}MeshMaterialList L{{{num};1;0;{links}}}");
    let with_list = |list: String| {
        let (body, start, reference, end) = mesh("{L}");
        (list + &body, start, reference, end)
    };
    let identity = "1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1;";
    for (index, (body, start, reference, end)) in [
        mesh(&links),
        mesh(&format!(
            "MeshNormals{{{num};{}1;3;0,0,0;}}",
            "0;0;-1;".repeat(num)
        )),
        mesh(&format!(
            "SkinWeights{{\"A\";{num};{}{}{identity}}}",
            "0,".repeat(num),
            "1,".repeat(num)
        )),
        mesh(&format!(
            "MeshVertexColors{{{num};{}}}",
            "0;1;1;1;1;".repeat(num)
        )),
        with_list(list(&format!("{links}{{M}}"), 1)),
        with_list(list(&"{M}".repeat(num / 16), num / 16)),
        anims(
            format!("Animation K{{{links}}}"),
            "Frame A{}AnimationSet{Animation{{A}}",
        ),
        anims(
            format!("AnimationKey K{{2;{num};{}}}", "0;3;0;0;0;".repeat(num)),
            "Frame A{}AnimationSet{Animation{{A}",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let load = |count: usize| {
            let end = if index == 6 { "}" } else { end };
            let file = format!("{body}{start}{}{end}", reference.repeat(count));
            load_bytes(&text_file(&file)).err()
        };
        assert_eq!(load(5), None, "{index}");
        assert_eq!(
            load(120),
            Some(ModelError::TooLarge {
                reason: "メッシュの頂点や、アニメーションのキーなどの個数",
            }),
            "{index}"
        );
    }
}

#[test]
fn 同じ頂点の重みは後のものを使う() {
    let model = load(&[
        frame("a", vec![]),
        frame("b", vec![]),
        triangle(
            "",
            vec![
                skin_weights("a", &[(0, 3.0), (0, 1.0), (1, 1.0), (2, 1.0)], IDENTITY),
                skin_weights("b", &[(0, 1.0)], IDENTITY),
            ],
        ),
    ]);
    assert_eq!(weights(&model, 2)[0], [(0, 0.5), (1, 0.5)]);
}

#[test]
fn 並びの末尾の余分な値を次に使わない() {
    let mut matrix = translation(1.0, 0.0, 0.0).to_vec();
    matrix.push(7.0);
    let model = load(&[frame(
        "a",
        vec![
            object("FrameTransformMatrix", "", vec![floats(&matrix)]).into(),
            frame("b", vec![transform(translation(2.0, 0.0, 0.0)).into()]).into(),
        ],
    )]);
    assert_eq!(model.frames()[1].translate, f(2.0, 0.0, 0.0));

    let items = vec![ints(&[1, 1, 0, 9]), material("m", WHITE, None).into()];
    let list = object("MeshMaterialList", "", items);
    let model = load(&[triangle("", vec![list]), triangle("", vec![])]);
    assert_eq!(model.meshes().len(), 2);
}

#[test]
fn 読み飛ばす部分の書き方の違いを読む() {
    for body in [
        "Extra { // }\n }Frame a{}Extra{ 瞋 }Frame b{ .5; {} Extra{} }",
        "Frame a{<3D82AB46 }Frame b{}",
    ] {
        assert_eq!(
            names(&load_text(body)),
            [("a", None), ("b", None)],
            "{body}"
        );
    }
    // 1バイト目が0xE0で、2バイト目が`{`と同じ文字。
    let model = load_text("Frame 炮 {}Frame b{}");
    assert_eq!(names(&model), [("炮", None), ("b", None)]);
    // 何も指さない参照は、名前のないものと結び付けない。
    let model = load(&[triangle("", vec![]), frame("a", vec![Item::Reference("")])]);
    assert_eq!(names(&model), [("a", None), ("Mesh", None)]);
}

#[test]
fn 文字列の後の区切りの大きさの違いを読む() {
    let expected = load(&[material("m", WHITE, Some("a.png"))]);
    let file = binary(&[material("m", WHITE, Some("a.png"))], 32);
    // 仕様書では、文字列の後の区切りが4バイトになる。
    let separator = file.windows(2).rposition(|bytes| bytes == [20, 0]).unwrap();
    for bytes in [&[20, 0, 0, 0][..], &[19, 0, 0, 0], &[19, 0], &[]] {
        let mut file = file.clone();
        file.splice(separator..separator + 2, bytes.iter().copied());
        assert_eq!(load_bytes(&file).as_ref(), Ok(&expected), "{bytes:?}");
    }
}

#[test]
fn アニメーションの時間は最大の時刻になる() {
    let keys = vec![
        animation_key(2, &[(30, &[0.0; 3])]),
        animation_key(1, &[(5, &[1.0; 3])]),
        animation_key(0, &[]),
    ];
    let model = load(&[
        frame("a", vec![]),
        object("AnimationSet", "", vec![animation("a", keys).into()]),
    ]);
    let set = &model.anim_sets()[0];
    assert_eq!((set.max_time, set.anims[0].max_time), (30.0, 30.0));
    // キーのない`AnimationKey`は使わない。
    assert_eq!(set.anims[0].key_sets.len(), 2);
}
