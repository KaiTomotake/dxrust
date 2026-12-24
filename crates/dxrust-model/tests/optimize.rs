//! MV1の読み込みで、頂点の統合と法線の計算をする設定の試験です。
//!
//! 設定の前後で、描かれる内容が変わらないことを、面の角ごとに確かめます。

use std::f32::consts::FRAC_PI_4;

use dxrust_core::{
    ColorF,
    math::{Matrix, Vector},
};
use dxrust_model::*;

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn white() -> Material {
    Material {
        diffuse: ColorF::new(1.0, 1.0, 1.0, 1.0),
        ..Default::default()
    }
}

/// 面ごとに別の頂点を使う格子。隣の面と同じ位置の頂点が、重複する。
///
/// 2つの材質を行ごとに交互に使い、列ごとに違うボーンを使い、2つのシェイプがある。
fn soup(origin: f32) -> SourceMesh {
    const SIZE: usize = 6;
    let mut source = SourceMesh {
        uv_sets: vec![Vec::new()],
        normals: vec![v(0.0, 0.0, -1.0), v(0.0, 0.6, -0.8)],
        bones: (0..SIZE * 2)
            .map(|index| {
                let mut matrix = Matrix::IDENTITY;
                matrix.m[3][0] = index as f32;
                SkinBone {
                    frame: index % 2,
                    model_local_matrix: matrix,
                }
            })
            .collect(),
        ..Default::default()
    };
    for face in 0..SIZE * SIZE * 2 {
        let [x, y] = [face / 2 % SIZE, face / 2 / SIZE];
        let triangle = if face % 2 == 0 {
            [[x, y], [x, y + 1], [x + 1, y + 1]]
        } else {
            [[x, y], [x + 1, y + 1], [x + 1, y]]
        };
        let corners = triangle
            .iter()
            .map(|&[px, py]| {
                let position = source.positions.len();
                source.positions.push(SourcePosition {
                    // xの2乗で曲げて、面の向きを変える。
                    position: v(origin + px as f32, py as f32, (px * px) as f32 * 0.1),
                    toon_outline_scale: 1.0,
                    // 列ごとに2本ずつ使う。最初の列の境目では、同じ位置でも重みが違う。
                    weights: [(x * 2, 0.25), (x * 2 + 1, 0.75)]
                        .map(|(bone, weight)| BoneWeight { bone, weight })
                        .to_vec(),
                });
                source.uv_sets[0].push([px as f32 * 0.5, py as f32 * 0.25]);
                SourceCorner {
                    position,
                    normal: py % 2,
                    vertex_color: 0,
                    uvs: vec![position],
                }
            })
            .collect();
        source.faces.push(SourceFace {
            material: y % 2,
            corners,
        });
    }
    // 1つ目は、面の番号によって違う動きをさせる。同じ位置でも、動きが違えばまとめられない。
    let vertices = |step: usize, by_face: bool| {
        (0..source.positions.len())
            .step_by(step)
            .map(|position_index| SourceShapeVertex {
                position_index,
                position: v(
                    1.0,
                    if by_face {
                        (position_index / 9) as f32
                    } else {
                        2.0
                    },
                    0.5,
                ),
                normal: v(0.25, 0.0, 0.0),
            })
            .collect()
    };
    source.shapes = vec![
        SourceShape {
            name: "a".to_owned(),
            vertices: vertices(5, true),
        },
        SourceShape {
            name: "b".to_owned(),
            vertices: vertices(1, false),
        },
    ];
    source
}

fn file() -> Vec<u8> {
    let frame = |meshes| SourceFrame {
        meshes,
        ..Default::default()
    };
    let options = LoadModelOptions {
        triangle_list_use_max_bone_num: 8,
        ..Default::default()
    };
    let model = SourceModel {
        frames: vec![
            frame(vec![soup(0.0), soup(100.0)]),
            frame(vec![soup(200.0)]),
            // メッシュのないフレーム。
            SourceFrame {
                smoothing_angle: 0.125,
                ..Default::default()
            },
        ],
        materials: vec![white(), white()],
        ..Default::default()
    }
    .build(&options)
    .unwrap();
    // 条件が試験になっていることを確かめる。
    assert_eq!(model.meshes().len(), 6);
    assert!(
        model
            .meshes()
            .iter()
            .all(|mesh| mesh.triangle_lists.len() > 1)
    );
    // 丸めの誤差を避けて比べる。
    let options = SaveMv1Options {
        position_16bit: false,
        ..Default::default()
    };
    save_mv1(&model, None, &options).unwrap()
}

/// 面の角の、法線以外の全ての内容。
#[derive(Debug, PartialEq)]
struct Corner {
    position: Vector,
    /// モデルのボーンの番号と重み。
    weights: Vec<(usize, f32)>,
    uvs: Vec<[f32; 2]>,
    /// シェイプの番号と、位置の変化。
    shapes: Vec<(usize, Vector)>,
}

/// メッシュごとの、面の角の内容と法線。番号の整合も確かめる。
fn corners(model: &ModelData) -> Vec<Vec<[(Corner, Vector); 3]>> {
    let mut results = Vec::new();
    for (mesh_index, mesh) in model.meshes().iter().enumerate() {
        let frame = &model.frames()[mesh.frame];
        assert_eq!(mesh.uvs.len(), mesh.vertices.len() * mesh.uv_set_num);
        // リストの内容は、面の一覧と一致する。
        let mut faces = Vec::new();
        for (number, list) in model.triangle_lists()[mesh.triangle_lists.clone()]
            .iter()
            .enumerate()
        {
            assert_eq!(list.mesh, mesh_index);
            let (chunks, _) = list.indices.as_chunks::<3>();
            faces.extend(chunks.iter().map(|face| MeshFace {
                triangle_list: number,
                vertices: face.map(|index| list.mesh_vertices[usize::from(index)]),
            }));
            // リストの頂点のボーンは、全てリストのボーンにある。
            let (VertexType::Skin4Bone { bones } | VertexType::Skin8Bone { bones }) =
                &list.vertex_type
            else {
                panic!("{:?}", list.vertex_type);
            };
            for &vertex in &list.mesh_vertices {
                let position = mesh.vertices[vertex as usize].position as usize;
                let weights = frame.weights(&frame.positions[position]);
                assert!(weights.iter().all(|weight| bones.contains(&weight.bone)));
            }
        }
        assert_eq!(faces, mesh.faces);

        let content = |vertex: u32| {
            let source = &mesh.vertices[vertex as usize];
            let position = &frame.positions[source.position as usize];
            let corner = Corner {
                position: position.position,
                weights: frame
                    .weights(position)
                    .iter()
                    .map(|weight| (frame.use_skin_bones[weight.bone], weight.weight))
                    .collect(),
                uvs: mesh.vertex_uvs(vertex as usize).to_vec(),
                shapes: model
                    .shapes()
                    .iter()
                    .enumerate()
                    .flat_map(|(number, shape)| {
                        shape
                            .meshes
                            .iter()
                            .map(move |shape_mesh| (number, shape_mesh))
                    })
                    .filter(|(_, shape_mesh)| shape_mesh.mesh == mesh_index)
                    .flat_map(|(number, shape_mesh)| {
                        shape_mesh
                            .vertices
                            .iter()
                            .filter(|moved| moved.vertex == vertex)
                            .map(move |moved| (number, moved.position))
                    })
                    .collect(),
            };
            (corner, frame.normals[source.normal as usize].normal)
        };
        results.push(
            mesh.faces
                .iter()
                .map(|face| face.vertices.map(content))
                .collect(),
        );
    }
    results
}

fn load(edit: impl FnOnce(&mut LoadModelOptions)) -> ModelData {
    let mut options = LoadModelOptions::default();
    edit(&mut options);
    load_mv1(&file(), "", &options).unwrap()
}

fn assert_near(actual: Vector, expected: Vector) {
    assert!(
        (actual - expected).size() < 1e-5,
        "{actual:?}と{expected:?}"
    );
}

#[test]
fn 頂点の統合は面の内容を変えない() {
    let plain = load(|_| ());
    let merged = load(|options| options.position_optimize = true);
    assert_eq!(corners(&merged), corners(&plain));
    for (merged, plain) in merged.frames()[..2].iter().zip(plain.frames()) {
        // 1つの列は、2x7の位置を、上下の面が共有する。
        let mesh_num = plain.positions.len() / (72 * 3);
        assert_eq!(merged.positions.len(), 6 * 14 * mesh_num);
    }
    let vertex_num = |model: &ModelData| -> usize {
        model.meshes().iter().map(|mesh| mesh.vertices.len()).sum()
    };
    assert!(vertex_num(&merged) < vertex_num(&plain));
}

/// 面の向きから求めた法線。
fn face_normal(face: &[(Corner, Vector); 3]) -> Vector {
    let [a, b, c] = face.each_ref().map(|(corner, _)| corner.position);
    (b - a).cross(c - a).normalize().unwrap()
}

#[test]
fn 法線の計算は法線だけを変える() {
    let without_normals = |model: &ModelData| -> Vec<Vec<[Corner; 3]>> {
        corners(model)
            .into_iter()
            .map(|faces| {
                faces
                    .into_iter()
                    .map(|face| face.map(|(corner, _)| corner))
                    .collect()
            })
            .collect()
    };
    let plain = load(|_| ());
    // 面ごとに別の頂点を使うので、そのままでは、どの面ともつながらない。
    let remade = load(|options| {
        options.re_make_normal = true;
        options.re_make_normal_smoothing_angle = FRAC_PI_4;
    });
    assert_eq!(without_normals(&remade), without_normals(&plain));
    for face in corners(&remade).iter().flatten() {
        for (_, normal) in face {
            assert_near(*normal, face_normal(face));
        }
    }
    assert_eq!(remade.frames()[2], plain.frames()[2]);
    for frame in &remade.frames()[..2] {
        assert!(frame.auto_create_normal);
        assert_eq!(frame.smoothing_angle, FRAC_PI_4);
        assert!(frame.has_tangent_binormal);
    }
    // 法線の変化は使えない。
    let moved = remade.shapes().iter().flat_map(|shape| &shape.meshes);
    assert!(
        moved
            .flat_map(|mesh| &mesh.vertices)
            .all(|vertex| vertex.normal == Vector::default())
    );
}

#[test]
fn 統合してから法線を計算する() {
    // 45度折れた2つの面。共有する辺の位置が重複している。
    let (sin, cos) = FRAC_PI_4.sin_cos();
    let positions = [
        v(0.0, 0.0, 0.0),
        v(0.0, 1.0, 0.0),
        v(1.0, 0.0, 0.0),
        v(0.0, 0.0, 0.0),
        v(1.0, 0.0, 0.0),
        v(0.0, -cos, sin),
    ];
    let face = |start| SourceFace {
        material: 0,
        corners: (start..start + 3)
            .map(|position| SourceCorner {
                position,
                ..Default::default()
            })
            .collect(),
    };
    let source = SourceMesh {
        positions: positions.into_iter().map(Into::into).collect(),
        faces: vec![face(0), face(3)],
        ..Default::default()
    };
    let model = SourceModel {
        frames: vec![SourceFrame {
            meshes: vec![source],
            ..Default::default()
        }],
        materials: vec![white()],
        ..Default::default()
    }
    .build(&LoadModelOptions::default())
    .unwrap();
    let options = SaveMv1Options {
        position_16bit: false,
        ..Default::default()
    };
    let file = save_mv1(&model, None, &options).unwrap();
    let options = LoadModelOptions {
        position_optimize: true,
        re_make_normal: true,
        re_make_normal_smoothing_angle: 1.0,
        ..Default::default()
    };
    let model = load_mv1(&file, "", &options).unwrap();
    assert_eq!(model.frames()[0].positions.len(), 4);
    let mesh = &model.meshes()[0];
    let normal = |face: usize, corner: usize| {
        let vertex = mesh.faces[face].vertices[corner] as usize;
        model.frames()[0].normals[mesh.vertices[vertex].normal as usize].normal
    };
    let [first, second] = [v(0.0, 0.0, -1.0), v(0.0, -sin, -cos)];
    let average = (first + second).normalize().unwrap();
    for (face, corner, expected) in [
        (0, 0, average),
        (0, 1, first),
        (0, 2, average),
        (1, 0, average),
        (1, 1, average),
        (1, 2, second),
    ] {
        assert_near(normal(face, corner), expected);
    }
}
