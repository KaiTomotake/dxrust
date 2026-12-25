//! 参照用メッシュの試験です。期待する座標は、行列を掛けずに手で計算できる値にする。

use std::collections::HashSet;

use dxrust_core::{
    ColorF,
    ColorU8,
    math::{Matrix, MatrixD, Vector, VectorD},
};
use dxrust_model::*;

const ALL_VALUES: bool = false;
const POSITION_ONLY: bool = true;

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn corner(index: usize) -> SourceCorner {
    SourceCorner {
        position: index,
        normal: index,
        vertex_color: index,
        uvs: Vec::new(),
    }
}

/// `(材質の番号, 位置の番号)`の三角形を持つメッシュ。
fn mesh(positions: &[Vector], faces: &[(usize, [usize; 3])]) -> SourceMesh {
    SourceMesh {
        positions: positions.iter().map(|&position| position.into()).collect(),
        faces: (faces.iter())
            .map(|&(material, positions)| SourceFace {
                material,
                corners: positions.map(corner).to_vec(),
            })
            .collect(),
        ..Default::default()
    }
}

/// 2組のテクスチャの座標を付ける。
fn set_uvs(mesh: &mut SourceMesh, uv_sets: [Vec<[f32; 2]>; 2]) {
    mesh.uv_sets = uv_sets.to_vec();
    for corner in mesh.faces.iter_mut().flat_map(|face| &mut face.corners) {
        corner.uvs = vec![corner.position; 2];
    }
}

fn frame(translate: Vector, parent: Option<usize>, meshes: Vec<SourceMesh>) -> SourceFrame {
    SourceFrame {
        translate,
        parent,
        meshes,
        ..Default::default()
    }
}

fn build(frames: Vec<SourceFrame>) -> ModelData {
    let source = SourceModel {
        frames,
        materials: vec![Material::default(); 4],
        ..Default::default()
    };
    source.build(&LoadModelOptions::default()).unwrap()
}

fn frames(model: &ModelData, world: MatrixD) -> Vec<MatrixD> {
    model.frame_matrices(
        |index| FrameMatrix::Local(model.frames()[index].local_matrix()),
        &world,
    )
}

/// 初期状態の姿勢を、`world`で動かした参照用メッシュ。
fn moved(
    model: &ModelData,
    part: ModelPart,
    position_only: bool,
    world: MatrixD,
    rates: &[f64],
) -> ReferenceMesh {
    let pose = ReferencePose {
        frames: &frames(model, world),
        shape_offsets: &model.shape_offsets(rates),
    };
    (model.reference_mesh(part, position_only, Some(pose))).unwrap()
}

fn triangles(mesh: &ReferenceMesh) -> Vec<[Vector; 3]> {
    (mesh.polygons().iter())
        .map(|polygon| mesh.polygon_positions(polygon))
        .collect()
}

fn weights(mesh: &mut SourceMesh, weights: &[&[(usize, f32)]]) {
    assert_eq!(mesh.positions.len(), weights.len());
    for (position, weights) in mesh.positions.iter_mut().zip(weights) {
        position.weights = (weights.iter())
            .map(|&(bone, weight)| BoneWeight { bone, weight })
            .collect();
    }
}

fn bone(frame: usize) -> SkinBone {
    SkinBone {
        frame,
        model_local_matrix: Matrix::IDENTITY,
    }
}

const A: [Vector; 3] = [
    Vector::new(1.0, 2.0, 3.0),
    Vector::new(4.0, 2.0, 3.0),
    Vector::new(1.0, 7.0, 5.0),
];
const B: [Vector; 4] = [
    Vector::new(-1.0, 0.0, 0.0),
    Vector::new(0.0, -8.0, 2.0),
    Vector::new(3.0, 1.0, -6.0),
    Vector::new(0.5, 0.25, 0.125),
];

/// 2つのフレームと、材質の違う3つのメッシュを持つモデル。
fn parts_model() -> ModelData {
    build(vec![
        frame(f(100.0, 0.0, 0.0), None, vec![mesh(&A, &[(3, [0, 1, 2])])]),
        frame(f(0.0, 20.0, 0.0), Some(0), vec![]),
        frame(
            f(0.0, 0.0, 3.0),
            Some(1),
            vec![mesh(&B, &[(2, [0, 1, 2]), (1, [2, 1, 3]), (2, [3, 0, 1])])],
        ),
    ])
}

#[test]
fn 範囲ごとに三角形と番号を取り出す() {
    let model = parts_model();
    let at = |offset: Vector, indices: [usize; 3]| indices.map(|index| B[index] + offset);
    let child = f(100.0, 20.0, 3.0);
    let expected = [
        (0, 0, 3, A.map(|position| position + f(100.0, 0.0, 0.0)), A),
        (
            2,
            1,
            2,
            at(child, [0, 1, 2]),
            at(f(0.0, 0.0, 0.0), [0, 1, 2]),
        ),
        (
            2,
            1,
            2,
            at(child, [3, 0, 1]),
            at(f(0.0, 0.0, 0.0), [3, 0, 1]),
        ),
        (
            2,
            2,
            1,
            at(child, [2, 1, 3]),
            at(f(0.0, 0.0, 0.0), [2, 1, 3]),
        ),
    ];
    for (part, range) in [
        (ModelPart::All, 0..4),
        (ModelPart::Frame(0), 0..1),
        (ModelPart::Frame(1), 0..0),
        (ModelPart::Frame(2), 1..4),
        (ModelPart::Mesh(0), 0..1),
        (ModelPart::Mesh(1), 1..3),
        (ModelPart::Mesh(2), 3..4),
    ] {
        for position_only in [ALL_VALUES, POSITION_ONLY] {
            let expected = &expected[range.clone()];
            let world = moved(&model, part, position_only, MatrixD::IDENTITY, &[]);
            let local = model.reference_mesh(part, position_only, None).unwrap();
            for (mesh, is_world) in [(&world, true), (&local, false)] {
                let actual: Vec<_> = (mesh.polygons().iter().zip(triangles(mesh)))
                    .map(|(p, positions)| (p.frame, p.mesh, p.material, positions))
                    .collect();
                let expected: Vec<_> = (expected.iter())
                    .map(|&(frame, mesh, material, world, local)| {
                        (frame, mesh, material, if is_world { world } else { local })
                    })
                    .collect();
                assert_eq!(actual, expected, "{part:?} {position_only} {is_world}");
                for polygon in mesh.polygons() {
                    for index in polygon.vertices {
                        let vertex = &mesh.vertices()[index];
                        assert_eq!(vertex.max_weight_frame, polygon.frame);
                        assert_eq!(vertex.attribute.is_none(), position_only);
                    }
                }
            }
        }
    }
}

#[test]
fn 三角形と全体の範囲を求める() {
    let model = parts_model();
    let mesh = model
        .reference_mesh(ModelPart::Frame(2), ALL_VALUES, None)
        .unwrap();
    let bounds: Vec<_> = (mesh.polygons().iter())
        .map(|polygon| (polygon.min_position, polygon.max_position))
        .collect();
    assert_eq!(
        bounds,
        [
            (f(-1.0, -8.0, -6.0), f(3.0, 1.0, 2.0)),
            (f(-1.0, -8.0, 0.0), f(0.5, 0.25, 2.0)),
            (f(0.0, -8.0, -6.0), f(3.0, 1.0, 2.0)),
        ]
    );
    assert_eq!(mesh.min_position(), Some(f(-1.0, -8.0, -6.0)));
    assert_eq!(mesh.max_position(), Some(f(3.0, 1.0, 2.0)));

    // 最小値と最大値を持つ三角形が、軸ごとに違う場合。
    let mesh = model
        .reference_mesh(ModelPart::All, POSITION_ONLY, None)
        .unwrap();
    assert_eq!(mesh.min_position(), Some(f(-1.0, -8.0, -6.0)));
    assert_eq!(mesh.max_position(), Some(f(4.0, 7.0, 5.0)));

    let empty = model
        .reference_mesh(ModelPart::Frame(1), ALL_VALUES, None)
        .unwrap();
    assert_eq!((empty.min_position(), empty.max_position()), (None, None));
    assert!(empty.vertices().is_empty());
    let no_frames = build(Vec::new());
    let mesh = no_frames
        .reference_mesh(ModelPart::All, ALL_VALUES, None)
        .unwrap();
    assert!(mesh.polygons().is_empty());
}

#[test]
fn 座標だけなら同じ位置の頂点を共有する() {
    let mut meshes = vec![
        // 3番の位置は、どの三角形も使わない。
        mesh(&B, &[(0, [0, 1, 2]), (1, [2, 1, 0])]),
        // 座標が同じでも、位置の番号が違えば共有しない。
        mesh(&B, &[(0, [0, 1, 2])]),
    ];
    let uvs: Vec<_> = (0..4).map(|index| [index as f32, 0.0]).collect();
    set_uvs(&mut meshes[0], [uvs.clone(), uvs]);
    let model = build(vec![frame(f(0.0, 0.0, 0.0), None, meshes)]);
    let num = |part, position_only| {
        let mesh = model.reference_mesh(part, position_only, None).unwrap();
        assert!((mesh.vertices().iter()).all(|vertex| vertex.position != B[3]));
        let used: HashSet<_> = (mesh.polygons().iter())
            .flat_map(|polygon| polygon.vertices)
            .collect();
        assert_eq!(used.len(), mesh.vertices().len());
        used.len()
    };
    assert_eq!(num(ModelPart::All, ALL_VALUES), 9);
    // 2つのメッシュの8個の位置のうち、使うのは6個。
    assert_eq!(num(ModelPart::All, POSITION_ONLY), 6);
    assert_eq!(num(ModelPart::Mesh(0), POSITION_ONLY), 3);
}

#[test]
fn 頂点のほかの値を取り出す() {
    let mut source = mesh(&A, &[(0, [0, 1, 2])]);
    source.normals = vec![f(0.0, 0.0, -2.0), f(1.0, 1.0, 0.0), f(0.0, 0.0, 0.0)];
    source.vertex_colors = vec![
        ColorF::new(1.0, 0.0, 0.0, 1.0),
        ColorF::new(0.0, 1.0, 0.0, 0.0),
        ColorF::new(0.0, 0.0, 1.0, 1.0),
    ];
    set_uvs(
        &mut source,
        [
            vec![[0.0, 0.5], [0.25, 0.75], [1.0, 2.0]],
            vec![[3.0, 4.0], [5.0, 6.0], [7.0, 8.0]],
        ],
    );
    let mut material = Material {
        specular: ColorF::new(0.0, 1.0, 1.0, 1.0),
        ..Default::default()
    };
    let layer = MaterialLayer {
        texture: Some(0),
        blend_type: LayerBlendType::Translucent,
    };
    let build = |material: &Material, mesh: &SourceMesh| {
        let texture = Texture {
            name: String::new(),
            color_file_path: None,
            alpha_file_path: None,
            bump_image_next_pixel_length: None,
            address_mode_u: AddressMode::Clamp,
            address_mode_v: AddressMode::Clamp,
            filter_mode: FilterMode::Nearest,
            reverse: false,
            bmp32_all_zero_alpha_to_xrgb8: false,
            scale: [1.0; 2],
        };
        let source = SourceModel {
            frames: vec![frame(f(0.0, 0.0, 0.0), None, vec![mesh.clone()])],
            materials: vec![material.clone()],
            textures: vec![texture],
            ..Default::default()
        };
        source.build(&LoadModelOptions::default()).unwrap()
    };
    let attributes = |mesh: &ReferenceMesh| -> Vec<RefVertexAttribute> {
        let [a, b, c] = mesh.polygons()[0].vertices;
        [a, b, c]
            .map(|index| mesh.vertices()[index].attribute.unwrap())
            .to_vec()
    };
    material.diffuse_layers = vec![layer; 2];
    let model = build(&material, &source);
    let local = attributes(
        &model
            .reference_mesh(ModelPart::All, ALL_VALUES, None)
            .unwrap(),
    );
    let half = 0.5_f32.sqrt();
    let near = |a: Vector, b: Vector| assert!((a - b).size() < 1e-6, "{a:?} {b:?}");
    for (value, normal) in
        local
            .iter()
            .zip([f(0.0, 0.0, -1.0), f(half, half, 0.0), f(0.0, 0.0, 0.0)])
    {
        near(value.normal, normal);
        assert_eq!(value.specular, ColorU8::new(0, 255, 255, 255));
    }
    assert_eq!(
        [0, 1, 2].map(|i| (local[i].uvs, local[i].diffuse)),
        [
            ([[0.0, 0.5], [3.0, 4.0]], ColorU8::new(255, 0, 0, 255)),
            ([[0.25, 0.75], [5.0, 6.0]], ColorU8::new(0, 255, 0, 0)),
            ([[1.0, 2.0], [7.0, 8.0]], ColorU8::new(0, 0, 255, 255)),
        ]
    );
    // 面に垂直な向きは、拡大率の逆数で伸び縮みする。長さは1にする。
    let world = MatrixD::scaling(VectorD::new(2.0, 1.0, 1.0));
    let world = attributes(&moved(&model, ModelPart::All, ALL_VALUES, world, &[]));
    near(world[1].normal, f(1.0, 2.0, 0.0) * 0.2_f32.sqrt());
    assert_eq!(world[1].uvs, local[1].uvs);

    // テクスチャの座標が1組しかなければ、2組目は0にする。
    material.diffuse_layers.pop();
    let model = build(&material, &source);
    let mesh = model
        .reference_mesh(ModelPart::All, ALL_VALUES, None)
        .unwrap();
    assert_eq!(attributes(&mesh)[2].uvs, [[1.0, 2.0], [0.0, 0.0]]);
}

/// ボーンになる4つのフレームと、`mesh`を持つ4番のフレームのモデル。
/// ボーンは、0番から順に、X座標を8、16、32、64だけ動かす。
fn skinned(mut mesh: SourceMesh, bone_num: usize) -> ModelData {
    mesh.bones = (0..bone_num)
        .map(|bone_index| bone(bone_index % 4))
        .collect();
    let mut frames: Vec<_> = [8.0, 16.0, 32.0, 64.0]
        .map(|x| frame(f(x, 0.0, 0.0), None, vec![]))
        .to_vec();
    // スキニングをするメッシュには、属するフレームの行列は影響しない。
    frames.push(frame(f(0.0, 5000.0, 0.0), None, vec![mesh]));
    build(frames)
}

#[test]
fn ボーンの影響の強さで座標を混ぜる() {
    let equal: Vec<_> = (0..12).map(|bone| (bone, 1.0)).collect();
    type Weights<'a> = [&'a [(usize, f32)]; 3];
    let cases: [(usize, Weights<'_>, [f32; 3], [usize; 3]); 4] = [
        // 合計が1でなければ、1になるように直す。強さが同じなら、最初のものを最も強いとする。
        (
            4,
            [&[(1, 1.0)], &[(0, 0.5), (3, 1.5)], &[(2, 0.25), (1, 0.25)]],
            [16.0, 8.0 * 0.25 + 64.0 * 0.75, 24.0],
            [1, 3, 2],
        ),
        (
            8,
            [
                &[(0, 0.125), (1, 0.125), (2, 0.125), (3, 0.125), (7, 0.5)],
                &[(6, 1.0)],
                &[(1, 0.25), (5, 0.75)],
            ],
            [15.0 + 32.0, 32.0, 16.0],
            [3, 2, 1],
        ),
        // 0と、有限でない強さは使わない。
        (
            4,
            [
                &[(1, 0.0), (2, 1.0)],
                &[(3, 1.0), (0, -1.0)],
                &[(0, 1.0), (1, f32::NAN)],
            ],
            [32.0, 64.0, 8.0],
            [2, 3, 0],
        ),
        // 9個以上のボーン。
        (
            12,
            [&equal, &[(3, 1.0)], &[(9, 0.25), (10, 0.75)]],
            [30.0, 64.0, 28.0],
            [0, 3, 2],
        ),
    ];
    for (bone_num, bone_weights, expected, strongest) in cases {
        let mut source = mesh(&A, &[(0, [0, 1, 2])]);
        weights(&mut source, &bone_weights);
        let model = skinned(source, bone_num);
        let kind = &model.triangle_lists()[0].vertex_type;
        match bone_num {
            4 => assert!(matches!(kind, VertexType::Skin4Bone { .. })),
            8 => assert!(matches!(kind, VertexType::Skin8Bone { .. })),
            _ => assert!(matches!(kind, VertexType::SkinFreeBone { .. })),
        }
        for position_only in [ALL_VALUES, POSITION_ONLY] {
            let world = MatrixD::translation(VectorD::new(0.0, 1000.0, 0.0));
            let mesh = moved(&model, ModelPart::All, position_only, world, &[]);
            for (i, position) in triangles(&mesh)[0].into_iter().enumerate() {
                let expected = A[i] + f(expected[i], 1000.0, 0.0);
                assert!(
                    (position - expected).size() < 1e-3,
                    "{bone_num} {i} {position:?}"
                );
            }
            let local = model
                .reference_mesh(ModelPart::All, position_only, None)
                .unwrap();
            assert_eq!(triangles(&local), [A]);
            for mesh in [&mesh, &local] {
                let vertices = mesh.polygons()[0].vertices;
                assert_eq!(
                    vertices.map(|index| mesh.vertices()[index].max_weight_frame),
                    strongest,
                    "{bone_num}"
                );
            }
        }
    }
}

#[test]
fn シェイプで変形した頂点を動かす() {
    let mut shaped = mesh(&A, &[(0, [0, 1, 2]), (0, [2, 1, 0])]);
    shaped.normals = vec![f(0.0, 0.0, -1.0); 3];
    shaped.shapes = vec![SourceShape {
        name: "shape".to_owned(),
        vertices: vec![SourceShapeVertex {
            position_index: 1,
            position: f(2.0, 4.0, 8.0),
            normal: f(0.0, 2.0, 1.0),
        }],
    }];
    let plain = mesh(&B, &[(0, [0, 1, 2])]);
    let model = build(vec![frame(f(0.0, 0.0, 0.0), None, vec![plain, shaped])]);
    let world = MatrixD::translation(VectorD::new(10.0, 0.0, 0.0));
    let x = f(10.0, 0.0, 0.0);
    let plain = [B[0] + x, B[1] + x, B[2] + x];
    for (rates, moved_corner) in [(vec![], A[1] + x), (vec![0.5], A[1] + x + f(1.0, 2.0, 4.0))] {
        for position_only in [ALL_VALUES, POSITION_ONLY] {
            let mesh = moved(&model, ModelPart::All, position_only, world, &rates);
            let shaped = [A[0] + x, moved_corner, A[2] + x];
            let [a, b, c] = shaped;
            assert_eq!(triangles(&mesh), [plain, shaped, [c, b, a]]);
            if let Some(attribute) = mesh.vertices()[mesh.polygons()[1].vertices[1]].attribute {
                let expected = if rates.is_empty() {
                    f(0.0, 0.0, -1.0)
                } else {
                    f(0.0, 1.0, -0.5) * 0.8_f32.sqrt()
                };
                assert!((attribute.normal - expected).size() < 1e-6);
            }
        }
    }
    // 動かさないときは、変形もしない。
    let local = model
        .reference_mesh(ModelPart::Mesh(1), POSITION_ONLY, None)
        .unwrap();
    assert_eq!(triangles(&local)[0], A);
}

#[test]
fn 使える影響がなければ指定したボーンだけで動かす() {
    let mut source = mesh(&A, &[(0, [0, 1, 2])]);
    let bones = [(0, 0.5), (1, 1.0), (2, 2.0), (3, 0.5)];
    weights(&mut source, &[&bones, &[(3, 1.0)], &[(2, 1.0)]]);
    let mut frame = skinned(source, 4).frames()[4].clone();
    let blend = |frame: &Frame, max_num| -> Vec<(usize, f64)> {
        frame
            .blend_weights(&frame.positions[0], max_num, 7)
            .collect()
    };
    let bones: Vec<_> = (frame.weights(&frame.positions[0]).iter())
        .map(|weight| (weight.bone, f64::from(weight.weight)))
        .collect();
    assert_eq!(bones.len(), 4);
    // 最初の`max_num`個だけを使う。
    for max_num in [1, 3, 4, usize::MAX] {
        let used = &bones[..max_num.min(4)];
        let total: f64 = used.iter().map(|(_, weight)| weight).sum();
        let expected: Vec<_> = (used.iter())
            .map(|&(bone, weight)| (bone, weight / total))
            .collect();
        assert_eq!(blend(&frame, max_num), expected);
    }
    assert_eq!(blend(&frame, 0), [(7, 1.0)]);
    // 使えない影響も、`max_num`個に数える。
    frame.bone_weights[0].weight = 0.0;
    assert_eq!(blend(&frame, 1), [(7, 1.0)]);
    for unusable in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        for weight in &mut frame.bone_weights {
            weight.weight = unusable;
        }
        assert_eq!(blend(&frame, 4), [(7, 1.0)], "{unusable}");
    }
}

#[test]
fn シェイプで変形する頂点は同じ位置でも別に動かす() {
    let mut source = mesh(&A, &[(0, [0, 1, 2]), (0, [0, 1, 2])]);
    source.normals = vec![f(0.0, 0.0, -1.0), f(0.0, 1.0, 0.0)];
    for (normal, face) in source.faces.iter_mut().enumerate() {
        for corner in &mut face.corners {
            corner.normal = normal;
        }
    }
    source.shapes = vec![SourceShape {
        name: String::new(),
        vertices: vec![SourceShapeVertex {
            position_index: 0,
            position: f(1.0, 0.0, 0.0),
            normal: f(0.0, 0.0, 0.0),
        }],
    }];
    let model = build(vec![frame(f(0.0, 0.0, 0.0), None, vec![source])]);
    let vertices = &model.meshes()[0].vertices;
    assert_eq!(vertices.len(), 6);
    // 頂点ごとに違う距離だけ動かす。
    let offsets: Vec<_> = (0..6)
        .map(|index| ShapeOffset {
            position: VectorD::new(0.0, 0.0, f64::from(index)),
            normal: VectorD::new(0.0, 0.0, 0.0),
        })
        .collect();
    let pose = ReferencePose {
        frames: &[MatrixD::IDENTITY],
        shape_offsets: &[(0, offsets)].into(),
    };
    let triangles = [ALL_VALUES, POSITION_ONLY].map(|position_only| {
        let mesh = model.reference_mesh(ModelPart::All, position_only, Some(pose));
        triangles(&mesh.unwrap())
    });
    assert_eq!(triangles[0], triangles[1]);
    let mut moved: Vec<_> = (triangles[0].as_flattened().iter())
        .map(|position| {
            let start = A.iter().find(|a| (a.x, a.y) == (position.x, position.y));
            position.z - start.unwrap().z
        })
        .collect();
    moved.sort_by(f32::total_cmp);
    assert_eq!(moved, [0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
}

#[test]
fn 三角形のリストに分かれたメッシュを動かす() {
    // 影響の数が1個、5個、9個の三角形は、別々のリストになる。
    let positions = [A, A, A];
    let mut source = mesh(
        positions.as_flattened(),
        &[(0, [0, 1, 2]), (0, [4, 5, 3]), (0, [8, 6, 7])],
    );
    let five = [(0, 1.0), (1, 1.0), (2, 1.0), (3, 1.0), (7, 1.0)];
    let nine: Vec<_> = (0..9)
        .map(|bone| (bone, if bone == 8 { 8.0 } else { 1.0 }))
        .collect();
    let list_weights: [&[(usize, f32)]; 9] = [
        &[(2, 1.0)],
        &[(1, 1.0)],
        &[(2, 1.0)],
        &five,
        &[(0, 1.0)],
        &[(3, 1.0)],
        &nine,
        &[(1, 1.0)],
        &[(2, 1.0)],
    ];
    weights(&mut source, &list_weights);
    let model = skinned(source, 9);
    assert_eq!(model.meshes().len(), 1);
    assert_eq!(model.triangle_lists().len(), 3);
    // 5個の平均は(8 + 16 + 32 + 64 + 64) / 5、9個は(8 * 2 + 16 * 2 + 32 * 2 + 64 * 2 + 8 * 8) / 16。
    let expected = [
        [(0, 32.0, 2), (1, 16.0, 1), (2, 32.0, 2)],
        [(1, 8.0, 0), (2, 64.0, 3), (0, 36.8, 0)],
        [(2, 32.0, 2), (0, 19.0, 0), (1, 16.0, 1)],
    ];
    for position_only in [ALL_VALUES, POSITION_ONLY] {
        let mesh = moved(
            &model,
            ModelPart::All,
            position_only,
            MatrixD::IDENTITY,
            &[],
        );
        assert_eq!(mesh.polygons().len(), 3);
        for (list, expected) in expected.iter().enumerate() {
            let polygon = &mesh.polygons()[list];
            let positions = mesh.polygon_positions(polygon);
            for ((index, position), &(corner, x, frame)) in
                polygon.vertices.iter().zip(positions).zip(expected)
            {
                let difference = (position - (A[corner] + f(x, 0.0, 0.0))).size();
                assert!(difference < 1e-4, "{list} {position:?}");
                assert_eq!(mesh.vertices()[*index].max_weight_frame, frame);
            }
        }
    }
}

#[test]
fn 動かす方法が違うリストとは頂点を共有しない() {
    let mut source = mesh(&B, &[(0, [0, 1, 2]), (0, [2, 1, 3])]);
    let five: Vec<_> = (0..5).map(|bone| (bone, 0.2)).collect();
    let one: &[(usize, f32)] = &[(1, 1.0)];
    weights(&mut source, &[one, one, one, &five]);
    let model = skinned(source, 5);
    assert_eq!(model.triangle_lists().len(), 2);
    let mesh = model
        .reference_mesh(ModelPart::All, POSITION_ONLY, None)
        .unwrap();
    assert_eq!(mesh.vertices().len(), 6);
}

#[test]
fn リストの種類から影響の数と既定のボーンを決める() {
    let mut source = mesh(&A, &[(0, [0, 1, 2])]);
    weights(&mut source, &[&[(1, 1.0)][..]; 3]);
    let mut frame = skinned(source, 2).frames()[4].clone();
    let list = |vertex_type| TriangleList {
        mesh: 0,
        vertex_type,
        mesh_vertices: Vec::new(),
        indices: Vec::new(),
    };
    let bones = vec![5, 3];
    let cases = [
        (VertexType::Normal, None),
        (
            VertexType::Skin4Bone {
                bones: bones.clone(),
            },
            Some((4, 5)),
        ),
        (VertexType::Skin4Bone { bones: Vec::new() }, None),
        (VertexType::Skin8Bone { bones }, Some((8, 5))),
        (
            VertexType::SkinFreeBone { max_bone_num: 9 },
            Some((usize::MAX, 0)),
        ),
    ];
    for (kind, expected) in cases.clone() {
        assert_eq!(list(kind).skinning(&frame), expected);
    }
    // フレームがボーンを使わなければ、どの種類でもスキニングをしない。
    frame.use_skin_bones.clear();
    for (kind, _) in cases {
        assert_eq!(list(kind).skinning(&frame), None);
    }
}
