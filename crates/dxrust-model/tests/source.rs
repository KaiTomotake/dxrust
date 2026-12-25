//! 頂点と面から、モデルの構造を作る試験です。

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

use dxrust_core::{
    ColorF,
    ColorU8,
    math::{Matrix, Quaternion, RotationOrder, Vector},
};
use dxrust_model::*;

fn options() -> LoadModelOptions {
    LoadModelOptions::default()
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn material(diffuse: ColorF) -> Material {
    let zero = ColorF::new(0.0, 0.0, 0.0, 0.0);
    Material {
        name: String::new(),
        diffuse,
        ambient: zero,
        specular: ColorF::new(0.0, 1.0, 0.5, 2.0),
        emissive: zero,
        power: 0.0,
        diffuse_layers: Vec::new(),
        specular_layers: Vec::new(),
        normal_layers: Vec::new(),
        emissive_layers: Vec::new(),
        shininess_layers: Vec::new(),
        reflection_factor_layers: Vec::new(),
        alpha_test: None,
        draw_blend_mode: DrawBlendMode::NoBlend,
        draw_blend_param: 0,
        toon: MaterialToon::default(),
    }
}

fn white() -> Material {
    material(ColorF::new(1.0, 1.0, 1.0, 1.0))
}

/// 位置の番号だけの面。
fn face(material: usize, positions: &[usize]) -> SourceFace {
    SourceFace {
        material,
        corners: positions
            .iter()
            .map(|&position| SourceCorner {
                position,
                ..Default::default()
            })
            .collect(),
    }
}

fn mesh(positions: &[Vector], faces: Vec<SourceFace>) -> SourceMesh {
    SourceMesh {
        positions: positions.iter().map(|&position| position.into()).collect(),
        faces,
        ..Default::default()
    }
}

fn single(mesh: SourceMesh, materials: Vec<Material>) -> SourceModel {
    SourceModel {
        frames: vec![SourceFrame {
            meshes: vec![mesh],
            ..Default::default()
        }],
        materials,
        ..Default::default()
    }
}

/// 面の角ごとの、位置と法線。
fn corners(model: &ModelData) -> Vec<[(Vector, Vector); 3]> {
    model
        .meshes()
        .iter()
        .flat_map(|mesh| {
            let frame = &model.frames()[mesh.frame];
            mesh.faces.iter().map(move |face| {
                face.vertices.map(|vertex| {
                    let vertex = mesh.vertices[vertex as usize];
                    (
                        frame.positions[vertex.position as usize].position,
                        frame.normals[vertex.normal as usize].normal,
                    )
                })
            })
        })
        .collect()
}

fn assert_near(actual: Vector, expected: Vector) {
    assert!(
        (actual - expected).size() < 1e-6,
        "{actual:?}と{expected:?}"
    );
}

const QUAD: [Vector; 4] = [
    Vector::new(0.0, 0.0, 0.0),
    Vector::new(0.0, 1.0, 0.0),
    Vector::new(1.0, 1.0, 0.0),
    Vector::new(1.0, 0.0, 0.0),
];

#[test]
fn 多角形を三角形に分ける() {
    let source = single(mesh(&QUAD, vec![face(0, &[0, 1, 2, 3])]), vec![white()]);
    let model = source.clone().build(&options()).unwrap();
    let positions: Vec<_> = corners(&model)
        .iter()
        .map(|face| face.map(|(position, _)| position))
        .collect();
    assert_eq!(
        positions,
        [[QUAD[0], QUAD[1], QUAD[2]], [QUAD[0], QUAD[2], QUAD[3]]]
    );
    // 左手座標系の時計回りの面は、手前の-zを向く。
    assert!(
        corners(&model)
            .iter()
            .flatten()
            .all(|(_, normal)| *normal == v(0.0, 0.0, -1.0))
    );
    let mesh = &model.meshes()[0];
    assert_eq!(mesh.vertices.len(), 4);
    assert_eq!(mesh.back_culling, MeshCulling::Left);
    assert!(mesh.visible);
    assert_eq!(model.triangle_lists()[0].vertex_type, VertexType::Normal);
    assert_eq!(model.triangle_lists()[0].mesh_vertices, [0, 1, 2, 3]);
    assert_eq!(model.triangle_lists()[0].indices, [0, 1, 2, 0, 2, 3]);

    // 右手座標系では、面の向きを逆にする。
    let source = SourceModel {
        right_hand: true,
        ..source
    };
    let model = source.build(&options()).unwrap();
    assert!(model.right_hand());
    let positions: Vec<_> = corners(&model)
        .iter()
        .map(|face| face.map(|(position, _)| position))
        .collect();
    assert_eq!(
        positions,
        [[QUAD[0], QUAD[2], QUAD[1]], [QUAD[0], QUAD[3], QUAD[2]]]
    );
}

#[test]
fn へこんだ四角形を内側で分ける() {
    let areas = |points: [Vector; 4], right_hand| {
        let mut source = single(mesh(&points, vec![face(0, &[0, 1, 2, 3])]), vec![white()]);
        source.right_hand = right_hand;
        let model = source.build(&options()).unwrap();
        let faces = corners(&model);
        assert_eq!(faces.len(), 2);
        faces
            .into_iter()
            .map(|face| {
                let [a, b, c] = face.map(|(position, _)| position);
                (b - a).cross(c - a).z / 2.0
            })
            .collect::<Vec<_>>()
    };
    let [a, b, c] = [v(0.0, 0.0, 0.0), v(0.0, 4.0, 0.0), v(4.0, 0.0, 0.0)];
    let inside = v(1.0, 1.0, 0.0);
    // 角のどれがへこんでいても、2つの三角形は同じ向きになり、重ならない。
    // 三角形の面積の8から、へこみの2を引いた6になる。
    let mut points = [inside, a, b, c];
    // 内側の点が2つ目の角の間に入る辺は、bとcを結ぶ辺ではなく、cとaを結ぶ辺。
    for _ in 0..4 {
        for right_hand in [false, true] {
            let sign = if right_hand { 1.0 } else { -1.0 };
            let areas = areas(points, right_hand);
            assert!(areas.iter().all(|area| area * sign > 0.0), "{areas:?}");
            assert_eq!(areas.iter().sum::<f32>() * sign, 6.0);
        }
        points.rotate_left(1);
    }
}

#[test]
fn 面のない材質にもメッシュを作る() {
    let mut source = mesh(&QUAD, vec![face(1, &[0, 1, 2]), face(3, &[0, 2, 3])]);
    source.materials = vec![2, 3, 2, 0];
    let source = single(source, vec![white(); 4]);
    let model = source.clone().build(&options()).unwrap();
    // 指定した順の後に、指定していない材質が続く。
    let meshes: Vec<_> = model
        .meshes()
        .iter()
        .map(|mesh| (mesh.material, mesh.faces.len(), mesh.triangle_lists.len()))
        .collect();
    assert_eq!(meshes, [(2, 0, 0), (3, 1, 1), (0, 0, 0), (1, 1, 1)]);
    let saved = save_mv1(&model, None, &SaveMv1Options::default()).unwrap();
    let loaded = load_mv1(&saved, "", &options()).unwrap();
    for (loaded, model) in loaded.meshes().iter().zip(model.meshes()) {
        assert_eq!(loaded.material, model.material);
        assert_eq!(loaded.vertices, model.vertices);
        assert_eq!(loaded.faces, model.faces);
        assert_eq!(loaded.triangle_lists.len(), model.triangle_lists.len());
    }

    let mut invalid = source;
    invalid.frames[0].meshes[0].materials = vec![4];
    assert!(matches!(
        invalid.build(&options()),
        Err(ModelError::InvalidSource { .. })
    ));
}

/// x軸を共有し、面の成す角が`angle`の2つの三角形。
fn hinge(angle: f32) -> (Vec<Vector>, Vec<SourceFace>) {
    let (sin, cos) = angle.sin_cos();
    (
        vec![
            v(0.0, 0.0, 0.0),
            v(1.0, 0.0, 0.0),
            v(0.0, 1.0, 0.0),
            v(0.0, -cos, sin),
        ],
        vec![face(0, &[0, 2, 1]), face(0, &[0, 1, 3])],
    )
}

#[test]
fn 滑らかにする角度で法線を分ける() {
    let build = |angle, limit| {
        let (positions, faces) = hinge(angle);
        let options = LoadModelOptions {
            re_make_normal_smoothing_angle: limit,
            ..options()
        };
        let model = single(mesh(&positions, faces), vec![white()])
            .build(&options)
            .unwrap();
        assert_eq!(model.frames()[0].smoothing_angle, limit);
        // 計算し直す設定がなければ、自動生成の印は付けない。
        assert!(!model.frames()[0].auto_create_normal);
        corners(&model)
    };
    let first = v(0.0, 0.0, -1.0);
    // 45度折れた面の法線。
    let second = v(0.0, -FRAC_PI_4.sin(), -FRAC_PI_4.cos());
    let average = (first + second).normalize().unwrap();

    // 上限と同じ角度なら、共有する2つの頂点だけを平均する。
    let faces = build(FRAC_PI_4, FRAC_PI_4);
    let normals = faces.map_normals();
    assert_near(normals[0][0], average);
    assert_near(normals[0][1], first);
    assert_near(normals[0][2], average);
    assert_near(normals[1][0], average);
    assert_near(normals[1][1], average);
    assert_near(normals[1][2], second);
    // 上限を超えれば、面ごとに分ける。
    let normals = build(FRAC_PI_4, FRAC_PI_4 - 0.01).map_normals();
    normals[0]
        .iter()
        .for_each(|&normal| assert_near(normal, first));
    normals[1]
        .iter()
        .for_each(|&normal| assert_near(normal, second));
    // 既定の89.5度は、直角を滑らかにしない。
    let limit = options().re_make_normal_smoothing_angle;
    let normals = build(FRAC_PI_2, limit).map_normals();
    normals[0]
        .iter()
        .for_each(|&normal| assert_near(normal, first));
    let normals = build(1.55, limit).map_normals();
    assert!((normals[0][0] - first).size() > 0.1);
}

trait MapNormals {
    fn map_normals(&self) -> Vec<[Vector; 3]>;
}

impl MapNormals for Vec<[(Vector, Vector); 3]> {
    fn map_normals(&self) -> Vec<[Vector; 3]> {
        self.iter()
            .map(|face| face.map(|(_, normal)| normal))
            .collect()
    }
}

#[test]
fn 表裏の向きが違う面と点だけで接する面はつなげない() {
    // 2つ目の面は、共有する辺を同じ向きにたどるので、裏返しである。
    let (positions, _) = hinge(0.1);
    let faces = vec![face(0, &[0, 2, 1]), face(0, &[1, 0, 3])];
    let model = single(mesh(&positions, faces), vec![white()])
        .build(&options())
        .unwrap();
    let normals = corners(&model).map_normals();
    assert_near(normals[0][0], v(0.0, 0.0, -1.0));

    // 0番の点だけを共有する、少し傾いた2つの面。
    let positions = [
        v(0.0, 0.0, 0.0),
        v(0.0, 1.0, 0.0),
        v(1.0, 0.0, 0.0),
        v(0.0, -1.0, 0.0),
        v(-1.0, 0.0, 0.2),
    ];
    let faces = vec![face(0, &[0, 1, 2]), face(0, &[0, 3, 4])];
    let model = single(mesh(&positions, faces), vec![white()])
        .build(&options())
        .unwrap();
    let normals = corners(&model).map_normals();
    assert_near(normals[0][0], v(0.0, 0.0, -1.0));
    assert!((normals[1][0] - normals[0][0]).size() > 0.1);
}

#[test]
fn 三つの面が共有する辺では最も近い面とつなげる() {
    // x軸の辺を共有する面。1番は57度、2番は11度だけ、0番から折れている。
    let direction = |angle: f32| v(0.0, -angle.cos(), angle.sin());
    let positions = [
        v(0.0, 0.0, 0.0),
        v(1.0, 0.0, 0.0),
        v(0.0, 1.0, 0.0),
        direction(1.0),
        direction(0.2),
    ];
    let normal = |angle: f32| v(0.0, -angle.sin(), -angle.cos());
    let near = (normal(0.0) + normal(0.2)).normalize().unwrap();
    // 比べる順序によらないように、面の順と、全ての面の表裏を変える。
    for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [2, 1, 0], [1, 2, 0]] {
        for flip in [false, true] {
            let faces = [[0, 2, 1], [0, 1, 3], [0, 1, 4]];
            let faces = order.map(|index| {
                let [a, b, c] = faces[index];
                face(0, &if flip { [a, c, b] } else { [a, b, c] })
            });
            let model = single(mesh(&positions, faces.to_vec()), vec![white()])
                .build(&options())
                .unwrap();
            let sign = if flip { -1.0 } else { 1.0 };
            let normals = corners(&model).map_normals();
            let expected = [near, normal(1.0), near];
            for (face, index) in normals.iter().zip(order) {
                assert_near(face[0], expected[index] * sign);
            }
        }
    }
}

#[test]
fn 裏表に重ねた面はつなげない() {
    // 角度の上限が最も大きくても、同じ3つの位置を逆順に使う面とは平均しない。
    let options = LoadModelOptions {
        re_make_normal_smoothing_angle: std::f32::consts::PI,
        ..options()
    };
    let faces = vec![face(0, &[0, 1, 2]), face(0, &[1, 0, 2])];
    let model = single(mesh(&QUAD, faces), vec![white()])
        .build(&options)
        .unwrap();
    let front = v(0.0, 0.0, -1.0);
    assert_eq!(
        corners(&model).map_normals(),
        [[front; 3], [front * -1.0; 3]]
    );

    // 180度折って重ねた、大きさの違う面も同じ。
    let positions = [
        v(0.0, 0.0, 0.0),
        v(0.0, 1.0, 0.0),
        v(1.0, 0.0, 0.0),
        v(2.0, 0.0, 0.0),
    ];
    let faces = vec![face(0, &[0, 1, 2]), face(0, &[1, 0, 3])];
    let model = single(mesh(&positions, faces), vec![white()])
        .build(&options)
        .unwrap();
    assert_eq!(
        corners(&model).map_normals(),
        [[front; 3], [front * -1.0; 3]]
    );
}

#[test]
fn 斜めに重ねた面もつなげない() {
    // 斜めの面では、計算の誤差で、向きがちょうど逆にならないことがある。
    let options = LoadModelOptions {
        re_make_normal_smoothing_angle: std::f32::consts::PI,
        ..options()
    };
    for index in 0..200 {
        let (sin, cos) = (index as f32 * 0.37).sin_cos();
        let (sin2, cos2) = (index as f32 * 0.73).sin_cos();
        let rotate =
            |x: f32, y: f32| v(x * cos - y * sin * cos2, x * sin + y * cos * cos2, y * sin2);
        let positions = [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0), (2.0, 0.0)].map(|(x, y)| rotate(x, y));
        let faces = vec![face(0, &[0, 1, 2]), face(0, &[1, 0, 3])];
        let model = single(mesh(&positions, faces), vec![white()])
            .build(&options)
            .unwrap();
        // z軸の負の向きを同じように回した、面の向き。
        let front = v(-sin * sin2, cos * sin2, -cos2);
        let normals = corners(&model).map_normals();
        for (normals, expected) in normals.iter().zip([front, front * -1.0]) {
            for &normal in normals {
                assert_near(normal, expected);
            }
        }
    }
}

#[test]
fn ほとんど逆の向きの面も角度の範囲内ならつなげる() {
    let (positions, faces) = hinge(179.0_f32.to_radians());
    let options = LoadModelOptions {
        re_make_normal_smoothing_angle: std::f32::consts::PI,
        ..options()
    };
    let model = single(mesh(&positions, faces), vec![white()])
        .build(&options)
        .unwrap();
    // 0度と179度の中間の89.5度を向く。
    let middle = 89.5_f32.to_radians();
    let average = v(0.0, -middle.sin(), -middle.cos());
    let normals = corners(&model).map_normals();
    for normal in [normals[0][0], normals[0][2], normals[1][0], normals[1][1]] {
        assert_near(normal, average);
    }
}

#[test]
fn 多数の面が共有する辺でも残りの面をつなげる() {
    // 同じ辺を、同じ向きの面が100枚ずつ共有する。0.01ずつ折れた面を、2枚ずつ組にする。
    let mut positions = vec![v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0)];
    let mut faces = Vec::new();
    for index in 0..100 {
        let number = positions.len();
        let angle = index as f32 * 0.01;
        positions.push(v(0.0, angle.cos(), -angle.sin()));
        positions.push(v(0.0, -angle.cos(), angle.sin()));
        faces.push(face(0, &[0, number, 1]));
        faces.push(face(0, &[0, 1, number + 1]));
    }
    let model = single(mesh(&positions, faces), vec![white()])
        .build(&options())
        .unwrap();
    // 全ての面が、もう1枚の面と、辺の2つの法線を共有する。
    let mesh = &model.meshes()[0];
    let mut numbers = vec![0; model.frames()[0].normals.len()];
    for face in &mesh.faces {
        let shared = face.vertices.map(|vertex| mesh.vertices[vertex as usize]);
        for vertex in shared.iter().filter(|vertex| vertex.position < 2) {
            numbers[vertex.normal as usize] += 1;
        }
    }
    numbers.retain(|&num| num > 0);
    assert_eq!(numbers, [2; 200]);
}

#[test]
fn 面積のない面は隣の法線を使う() {
    let positions = [QUAD[0], QUAD[1], QUAD[2], v(5.0, 5.0, 5.0)];
    let faces = vec![
        face(0, &[1, 1, 2]),
        face(0, &[0, 1, 2]),
        // どの面とも位置を共有しない。
        face(0, &[3, 3, 3]),
    ];
    let model = single(mesh(&positions, faces), vec![white()])
        .build(&options())
        .unwrap();
    let normals = corners(&model).map_normals();
    assert_eq!(normals[0], [v(0.0, 0.0, -1.0); 3]);
    assert_eq!(normals[1], [v(0.0, 0.0, -1.0); 3]);
    assert_eq!(normals[2], [Vector::default(); 3]);
}

#[test]
fn 法線があれば使い設定に応じて計算し直す() {
    let given = v(1.0, 0.0, 0.0);
    let source = SourceMesh {
        normals: vec![v(0.0, 1.0, 0.0), given],
        ..mesh(&QUAD[..3], vec![face(0, &[0, 1, 2])])
    };
    let mut source = single(source, vec![white()]);
    for corner in &mut source.frames[0].meshes[0].faces[0].corners {
        corner.normal = 1;
    }
    let model = source.clone().build(&options()).unwrap();
    assert_eq!(corners(&model).map_normals(), [[given; 3]]);

    let computed = [[v(0.0, 0.0, -1.0); 3]];
    let re_make = LoadModelOptions {
        re_make_normal: true,
        re_make_normal_smoothing_angle: 0.5,
        ..options()
    };
    let model = source.clone().build(&re_make).unwrap();
    assert_eq!(corners(&model).map_normals(), computed);
    assert_eq!(model.frames()[0].smoothing_angle, 0.5);

    assert!(model.frames()[0].auto_create_normal);

    // 自動生成のフレームでは、計算し直す設定がなくても、フレームが持つ角度で法線を作る。
    source.frames[0].auto_create_normal = true;
    source.frames[0].smoothing_angle = 0.25;
    let model = source.clone().build(&options()).unwrap();
    assert_eq!(corners(&model).map_normals(), computed);
    assert_eq!(model.frames()[0].smoothing_angle, 0.25);

    // 45度折れた面を、フレームと設定の角度を変えて計算する。設定があれば、設定の角度を優先する。
    let (positions, faces) = hinge(FRAC_PI_4);
    let first = v(0.0, 0.0, -1.0);
    for (re_make_normal, frame_angle, limit, angle) in [
        (false, 0.25, 1.2, 0.25),
        (false, 1.2, 0.25, 1.2),
        (true, 0.25, 1.2, 1.2),
        (true, 1.2, 0.25, 0.25),
    ] {
        let mut source = single(mesh(&positions, faces.clone()), vec![white()]);
        source.frames[0].auto_create_normal = true;
        source.frames[0].smoothing_angle = frame_angle;
        let options = LoadModelOptions {
            re_make_normal,
            re_make_normal_smoothing_angle: limit,
            ..options()
        };
        let model = source.build(&options).unwrap();
        let frame = &model.frames()[0];
        assert_eq!(frame.smoothing_angle, angle);
        assert!(frame.auto_create_normal);
        let normal = corners(&model).map_normals()[0][0];
        let is_smooth = (normal - first).size() > 0.1;
        assert_eq!(is_smooth, angle > FRAC_PI_4);
    }
}

#[test]
fn テクスチャ座標から接線を作る() {
    let mut source = mesh(&QUAD, vec![face(0, &[0, 1, 2, 3])]);
    // uはyの逆、vはxに沿って増える。
    source.uv_sets = vec![
        QUAD.map(|position| [1.0 - position.y, position.x * 2.0])
            .to_vec(),
    ];
    for (index, corner) in source.faces[0].corners.iter_mut().enumerate() {
        corner.uvs = vec![index];
    }
    let mut with_layers = white();
    let layer = MaterialLayer {
        texture: None,
        blend_type: LayerBlendType::Translucent,
    };
    with_layers.diffuse_layers = vec![layer; 2];
    let model = single(source.clone(), vec![with_layers])
        .build(&options())
        .unwrap();
    let frame = &model.frames()[0];
    assert!(frame.has_tangent_binormal);
    for normal in &frame.normals {
        assert_near(normal.tangent, v(0.0, -1.0, 0.0));
        assert_near(normal.binormal, v(1.0, 0.0, 0.0));
    }
    // 層の数だけテクスチャ座標の組を持ち、足りない組は0にする。
    let mesh_data = &model.meshes()[0];
    assert_eq!(mesh_data.uv_set_num, 2);
    assert_eq!(mesh_data.vertex_uvs(2), [[0.0, 2.0], [0.0, 0.0]]);

    // テクスチャ座標がなければ、接線も作らない。
    let model = single(mesh(&QUAD, vec![face(0, &[0, 1, 2])]), vec![white()])
        .build(&options())
        .unwrap();
    assert!(!model.frames()[0].has_tangent_binormal);

    // 全て同じテクスチャ座標でも、法線に垂直な軸を選ぶ。
    source.uv_sets = vec![vec![[0.5, 0.5]; 4]];
    let model = single(source, vec![white()]).build(&options()).unwrap();
    for normal in &model.frames()[0].normals {
        assert!(normal.normal.dot(normal.tangent).abs() < 1e-6);
        assert!(normal.normal.dot(normal.binormal).abs() < 1e-6);
        assert!(normal.tangent.dot(normal.binormal).abs() < 1e-6);
        assert!((normal.tangent.size() - 1.0).abs() < 1e-6);
        assert!((normal.binormal.size() - 1.0).abs() < 1e-6);
    }
}

#[test]
fn 最大数の層とテクスチャ座標の組を保存して読む() {
    let layer = MaterialLayer {
        texture: None,
        blend_type: LayerBlendType::Translucent,
    };
    let mut material = white();
    material.diffuse_layers = vec![layer; 8];
    let mut source = mesh(&QUAD, vec![face(0, &[0, 1, 2])]);
    // 組ごとに違う値にする。
    source.uv_sets = (0..8).map(|set| vec![[set as f32, 0.5]; 4]).collect();
    for corner in &mut source.faces[0].corners {
        corner.uvs = vec![0; 8];
    }
    let model = single(source, vec![material]).build(&options()).unwrap();
    let file = save_mv1(&model, None, &SaveMv1Options::default()).unwrap();
    let loaded = load_mv1(&file, "", &options()).unwrap();
    assert_eq!(loaded.materials()[0].diffuse_layers.len(), 8);
    let mesh = &loaded.meshes()[0];
    assert_eq!(mesh.uv_set_num, 8);
    let uvs: Vec<_> = (0..8).map(|set| [set as f32, 0.5]).collect();
    for vertex in 0..3 {
        assert_eq!(mesh.vertex_uvs(vertex), uvs);
    }
}

#[test]
fn 材質ごとにメッシュを分ける() {
    let faces = vec![
        face(1, &[0, 1, 2]),
        face(0, &[0, 2, 3]),
        face(1, &[0, 3, 2]),
    ];
    let materials = vec![
        material(ColorF::new(0.2, 0.4, 0.6, 1.0)),
        material(ColorF::new(-1.0, 0.0, 2.0, 0.5)),
    ];
    let mut source = mesh(&QUAD, faces);
    source.back_culling = false;
    let mut source = single(source, materials);
    source.frames.push(source.frames[0].clone());
    let model = source.build(&options()).unwrap();
    let summary: Vec<_> = model
        .meshes()
        .iter()
        .map(|mesh| (mesh.frame, mesh.material, mesh.faces.len()))
        .collect();
    // 面で最初に使う順。
    assert_eq!(summary, [(0, 1, 2), (0, 0, 1), (1, 1, 2), (1, 0, 1)]);
    let ranges: Vec<_> = model.frames().iter().map(|f| f.meshes.clone()).collect();
    assert_eq!(ranges, [0..2, 2..4]);
    let ranges: Vec<_> = model
        .meshes()
        .iter()
        .map(|mesh| mesh.triangle_lists.clone())
        .collect();
    assert_eq!(ranges, [0..1, 1..2, 2..3, 3..4]);
    // 頂点カラーは、材質の色になる。切り捨てで、範囲外は端の値。
    let first = &model.meshes()[0];
    assert_eq!(first.vertices[0].diffuse, ColorU8::new(0, 0, 255, 127));
    assert_eq!(first.vertices[0].specular, ColorU8::new(0, 255, 127, 255));
    assert!(first.not_one_diffuse_alpha);
    assert_eq!(first.back_culling, MeshCulling::None);
    let second = &model.meshes()[1];
    assert_eq!(second.vertices[0].diffuse, ColorU8::new(51, 102, 153, 255));
    assert!(!second.not_one_diffuse_alpha);
}

#[test]
fn 頂点カラーと輪郭線を写す() {
    let mut source = mesh(&QUAD, vec![face(0, &[0, 1, 2])]);
    source.vertex_colors = vec![
        ColorF::new(0.0, 0.0, 0.0, 1.0),
        ColorF::new(1.0, 0.0, 0.0, 1.0),
    ];
    source.faces[0].corners[1].vertex_color = 1;
    source.positions[2].toon_outline_scale = 0.5;
    let model = single(source, vec![white()]).build(&options()).unwrap();
    let vertices = &model.meshes()[0].vertices;
    let reds: Vec<_> = vertices.iter().map(|vertex| vertex.diffuse.r).collect();
    assert_eq!(reds, [0, 255, 0]);
    let scales: Vec<_> = vertices.iter().map(|v| v.toon_outline_scale).collect();
    assert_eq!(scales, [1.0, 1.0, 0.5]);
}

fn bone(frame: usize) -> SkinBone {
    let mut matrix = Matrix::IDENTITY;
    matrix.m[3][0] = frame as f32;
    SkinBone {
        frame,
        model_local_matrix: matrix,
    }
}

/// 頂点ごとのボーンの番号を、同じ重みで付けたメッシュ。
fn skinned(weights: &[&[usize]], bone_num: usize, faces: Vec<SourceFace>) -> SourceModel {
    let mut source = mesh(&vec![Vector::default(); weights.len()], faces);
    for (index, (position, bones)) in source.positions.iter_mut().zip(weights).enumerate() {
        position.position = v(index as f32, (index * index) as f32, 0.0);
        position.weights = bones
            .iter()
            .map(|&bone| BoneWeight { bone, weight: 1.0 })
            .collect();
    }
    source.bones = (0..bone_num).map(bone).collect();
    let mut model = single(source, vec![white()]);
    for _ in 1..bone_num {
        model.frames.push(SourceFrame::default());
    }
    model
}

#[test]
fn ボーンの数でトライアングルリストを分ける() {
    let nine: Vec<usize> = (0..9).collect();
    let weights: [&[usize]; 9] = [
        &[],
        &[],
        &[],
        &[0],
        &[1, 2, 3, 4],
        &[5],
        &nine[..5],
        &nine[..8],
        &nine,
    ];
    let faces = vec![
        face(0, &[6, 7, 3]),
        face(0, &[3, 4, 5]),
        face(0, &[8, 3, 4]),
        face(0, &[0, 1, 2]),
        face(0, &[5, 4, 3]),
    ];
    let model = skinned(&weights, 9, faces).build(&options()).unwrap();
    let lists = model.triangle_lists();
    assert_eq!(lists.len(), 4);
    assert_eq!(lists[0].vertex_type, VertexType::Normal);
    let VertexType::Skin4Bone { bones } = &lists[1].vertex_type else {
        panic!("{:?}", lists[1]);
    };
    assert_eq!(bones.len(), 6);
    assert_eq!(lists[1].indices.len(), 6);
    let VertexType::Skin8Bone { bones } = &lists[2].vertex_type else {
        panic!("{:?}", lists[2]);
    };
    assert_eq!(bones.len(), 8);
    assert_eq!(
        lists[3].vertex_type,
        VertexType::SkinFreeBone { max_bone_num: 9 }
    );
    // ちょうど4本と5本を境に、種類が変わる。
    for (num, is_four) in [(4, true), (5, false)] {
        let weights: [&[usize]; 3] = [&nine[..num], &[0], &[0]];
        let model = skinned(&weights, 9, vec![face(0, &[0, 1, 2])])
            .build(&options())
            .unwrap();
        let vertex_type = &model.triangle_lists()[0].vertex_type;
        assert_eq!(matches!(vertex_type, VertexType::Skin4Bone { .. }), is_four);
        assert_eq!(
            matches!(vertex_type, VertexType::Skin8Bone { .. }),
            !is_four
        );
    }
    // 重みの合計は1になる。
    let frame = &model.frames()[0];
    let sum: f32 = frame
        .weights(&frame.positions[8])
        .iter()
        .map(|weight| weight.weight)
        .sum();
    assert!((sum - 1.0).abs() < 1e-6);
    // 面は、トライアングルリストの順に並ぶ。
    let numbers: Vec<_> = model.meshes()[0]
        .faces
        .iter()
        .map(|face| face.triangle_list)
        .collect();
    assert_eq!(numbers, [0, 1, 1, 2, 3]);
}

#[test]
fn トライアングルリストのボーンの最大数に従う() {
    // 面ごとに、違う3つのボーンを使う。
    let bones: Vec<[usize; 1]> = (0..12).map(|n| [n]).collect();
    let weights: Vec<&[usize]> = bones.iter().map(|bone| &bone[..]).collect();
    let faces: Vec<_> = (0..4)
        .map(|n| face(0, &[n * 3, n * 3 + 1, n * 3 + 2]))
        .collect();
    let build = |max| {
        let options = LoadModelOptions {
            triangle_list_use_max_bone_num: max,
            ..options()
        };
        let model = skinned(&weights, 12, faces.clone()).build(&options);
        let nums: Vec<_> = model
            .unwrap()
            .triangle_lists()
            .iter()
            .map(|list| match &list.vertex_type {
                VertexType::Skin4Bone { bones } => bones.len(),
                other => panic!("{other:?}"),
            })
            .collect();
        nums
    };
    assert_eq!(build(54), [12]);
    assert_eq!(build(12), [12]);
    assert_eq!(build(11), [9, 3]);
    assert_eq!(build(8), [6, 6]);

    // 共通するボーンは、重ねて数えない。7本に、2本が共通する3本の面を加えると8本。
    let weights: [&[usize]; 6] = [&[0, 1, 2], &[3, 4], &[5, 6], &[5], &[6], &[7]];
    let options = LoadModelOptions {
        triangle_list_use_max_bone_num: 8,
        ..options()
    };
    let faces = vec![face(0, &[0, 1, 2]), face(0, &[3, 4, 5])];
    let model = skinned(&weights, 8, faces).build(&options).unwrap();
    assert_eq!(model.triangle_lists().len(), 1);
    // 共通するボーンがあっても、上限を超えるなら別のリストにする。
    let weights: [&[usize]; 6] = [&[0, 1, 2], &[3, 4], &[5, 6, 7], &[7], &[8], &[9]];
    let faces = vec![face(0, &[0, 1, 2]), face(0, &[3, 4, 5])];
    let model = skinned(&weights, 10, faces).build(&options).unwrap();
    assert_eq!(model.triangle_lists().len(), 2);

    // 1つの面だけで上限を超えるなら、ボーンの数を限らない種類にする。
    let weights: [&[usize]; 3] = [&[0, 1, 2], &[3, 4, 5], &[6, 7, 8]];
    let model = skinned(&weights, 9, vec![face(0, &[0, 1, 2])])
        .build(&options)
        .unwrap();
    assert_eq!(
        model.triangle_lists()[0].vertex_type,
        VertexType::SkinFreeBone { max_bone_num: 3 }
    );
}

#[test]
fn 大きなメッシュをトライアングルリストに分ける() {
    // 21833枚の面の65499個の角が、1つのリストに入る最大の数。
    let faces = vec![face(0, &[0, 1, 2]); 21834];
    let model = single(mesh(&QUAD, faces), vec![white()])
        .build(&options())
        .unwrap();
    let nums: Vec<_> = model
        .triangle_lists()
        .iter()
        .map(|list| list.indices.len())
        .collect();
    assert_eq!(nums, [65499, 3]);
}

#[test]
fn 重みを整理する() {
    let mut source = skinned(&[&[0], &[0], &[]], 2, vec![face(0, &[0, 1, 2])]);
    let weight = |bone, weight| BoneWeight { bone, weight };
    source.frames[0].meshes[0].positions[0].weights = vec![
        weight(1, 1.0),
        weight(0, 0.0),
        weight(1, 2.0),
        weight(0, 1.0),
        weight(0, -5.0),
    ];
    let model = source.build(&options()).unwrap();
    let frame = &model.frames()[0];
    let global = |weight: &BoneWeight| {
        (
            model.skin_bones()[frame.use_skin_bones[weight.bone]],
            weight.weight,
        )
    };
    let weights: Vec<_> = frame
        .positions
        .iter()
        .map(|position| {
            frame
                .weights(position)
                .iter()
                .map(global)
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(weights[0], [(bone(1), 0.75), (bone(0), 0.25)]);
    assert_eq!(weights[1], [(bone(0), 1.0)]);
    // ボーンのない頂点は、このフレーム自身に付く。
    let own = SkinBone {
        frame: 0,
        model_local_matrix: Matrix::IDENTITY,
    };
    assert_eq!(weights[2], [(own, 1.0)]);

    // 0番ではないフレームでも、そのフレーム自身に付く。
    let mut source = skinned(&[&[0], &[0], &[]], 2, vec![face(0, &[0, 1, 2])]);
    let mesh = source.frames[0].meshes.remove(0);
    source.frames[1].meshes.push(mesh);
    let model = source.build(&options()).unwrap();
    let frame = &model.frames()[1];
    let weight = frame.weights(&frame.positions[2])[0];
    assert_eq!(
        model.skin_bones()[frame.use_skin_bones[weight.bone]].frame,
        1
    );
}

#[test]
fn 違うメッシュの同じボーンをまとめる() {
    let mut source = skinned(&[&[1], &[1], &[1]], 2, vec![face(0, &[0, 1, 2])]);
    let mesh = source.frames[0].meshes[0].clone();
    source.frames[0].meshes.push(mesh.clone());
    source.frames[1].meshes.push(mesh);
    let model = source.build(&options()).unwrap();
    assert_eq!(model.skin_bones(), [bone(1)]);
    assert_eq!(model.frames()[0].use_skin_bones, [0]);
    assert_eq!(model.frames()[1].use_skin_bones, [0]);
    // 2つ目のメッシュは、位置と法線の続きを使う。
    assert_eq!(model.frames()[0].positions.len(), 6);
    assert_eq!(model.meshes()[1].vertices[0].position, 3);
    assert_eq!(model.meshes()[1].vertices[0].normal, 3);
}

#[test]
fn フレームごとに使うボーンの番号を付ける() {
    // 0番のフレームは0番、1番のフレームは2番と0番のボーンを使う。
    let mut source = skinned(&[&[0], &[0], &[0]], 3, vec![face(0, &[0, 1, 2])]);
    let mut second = source.frames[0].meshes[0].clone();
    second.positions[0].weights[0].bone = 2;
    source.frames[1].meshes.push(second);
    let model = source.build(&options()).unwrap();
    let file = save_mv1(&model, None, &SaveMv1Options::default()).unwrap();
    let loaded = load_mv1(&file, "", &options()).unwrap();
    for model in [model, loaded] {
        let bone_frames = |index: usize| -> Vec<usize> {
            let frame = &model.frames()[index];
            frame
                .positions
                .iter()
                .flat_map(|position| frame.weights(position))
                .map(|weight| model.skin_bones()[frame.use_skin_bones[weight.bone]].frame)
                .collect()
        };
        assert_eq!(bone_frames(0), [0, 0, 0]);
        assert_eq!(bone_frames(1), [2, 0, 0]);
    }
}

/// 1番と3番の位置が同じで、面が別々に使う四角形。
fn split_quad() -> SourceMesh {
    let positions = [QUAD[0], QUAD[1], QUAD[2], QUAD[0], QUAD[2], QUAD[3]];
    mesh(&positions, vec![face(0, &[0, 1, 2]), face(0, &[3, 4, 5])])
}

fn optimized() -> LoadModelOptions {
    LoadModelOptions {
        position_optimize: true,
        ..options()
    }
}

#[test]
fn 同じ位置をまとめる() {
    let source = single(split_quad(), vec![white()]);
    let model = source.clone().build(&options()).unwrap();
    assert_eq!(model.frames()[0].positions.len(), 6);
    let expected = corners(&model);
    let model = source.build(&optimized()).unwrap();
    assert_eq!(model.frames()[0].positions.len(), 4);
    assert_eq!(model.meshes()[0].vertices.len(), 4);
    assert_eq!(corners(&model), expected);

    // -0は0と同じとみなす。輪郭線の倍率や、シェイプでの動きが違えばまとめない。
    let mut mesh = split_quad();
    mesh.positions[3].position = v(-0.0, 0.0, 0.0);
    let count = |mesh: SourceMesh| {
        let model = single(mesh, vec![white()]).build(&optimized()).unwrap();
        model.frames()[0].positions.len()
    };
    assert_eq!(count(mesh.clone()), 4);
    mesh.positions[3].toon_outline_scale = 0.0;
    assert_eq!(count(mesh), 5);
    let mut mesh = split_quad();
    mesh.shapes = vec![shape(&[3])];
    assert_eq!(count(mesh.clone()), 5);
    mesh.shapes = vec![shape(&[0, 3])];
    assert_eq!(count(mesh), 4);

    // 重みが違えばまとめない。
    let mut mesh = split_quad();
    mesh.bones = vec![bone(0)];
    let weight = |weight| vec![BoneWeight { bone: 0, weight }];
    mesh.positions[0].weights = weight(1.0);
    mesh.positions[3].weights = weight(1.0);
    assert_eq!(count(mesh.clone()), 4);
    mesh.positions[3].weights = weight(0.5);
    assert_eq!(count(mesh), 5);

    // まとめた後も、シェイプは同じ頂点を動かす。
    let mut mesh = split_quad();
    mesh.shapes = vec![shape(&[5])];
    let model = single(mesh, vec![white()]).build(&optimized()).unwrap();
    let vertex = model.shapes()[0].meshes[0].vertices[0].vertex as usize;
    let position = model.meshes()[0].vertices[vertex].position as usize;
    assert_eq!(model.frames()[0].positions[position].position, QUAD[3]);
}

fn shape(positions: &[usize]) -> SourceShape {
    SourceShape {
        name: "shape".to_owned(),
        vertices: positions
            .iter()
            .map(|&position_index| SourceShapeVertex {
                position_index,
                position: v(position_index as f32 * 0.0 + 1.0, 2.0, 3.0),
                normal: v(4.0, 5.0, 6.0),
            })
            .collect(),
    }
}

#[test]
fn シェイプを頂点に対応させる() {
    let faces = vec![face(0, &[0, 1, 2]), face(1, &[0, 2, 3])];
    let mut source = mesh(&QUAD, faces);
    source.normals = vec![v(0.0, 0.0, -1.0)];
    source.shapes = vec![shape(&[1]), shape(&[2, 0])];
    source.shapes[1].name = "second".to_owned();
    let mut model = single(source, vec![white(), white()]);
    // 前のフレームのメッシュは動かさない。
    let plain = SourceFrame {
        meshes: vec![mesh(&QUAD, vec![face(0, &[0, 1, 2])])],
        ..Default::default()
    };
    model.frames.insert(0, plain);
    let built = model.clone().build(&options()).unwrap();
    assert_eq!(built.frames()[1].shapes, 0..2);
    let moved: Vec<_> = built.meshes().iter().map(|mesh| mesh.shape).collect();
    assert_eq!(moved, [false, true, true]);
    let shapes = built.shapes();
    assert_eq!([&shapes[0].name, &shapes[1].name], ["shape", "second"]);
    assert_eq!(shapes[1].frame, 1);
    let targets = |shape: &Shape| -> Vec<(usize, Vec<u32>)> {
        shape
            .meshes
            .iter()
            .map(|mesh| (mesh.mesh, mesh.vertices.iter().map(|v| v.vertex).collect()))
            .collect()
    };
    assert_eq!(targets(&shapes[0]), [(1, vec![1])]);
    assert_eq!(targets(&shapes[1]), [(1, vec![0, 2]), (2, vec![0, 1])]);
    let vertex = shapes[0].meshes[0].vertices[0];
    assert_eq!(vertex.position, v(1.0, 2.0, 3.0));
    assert_eq!(vertex.normal, v(4.0, 5.0, 6.0));

    // 同じフレームの2つ目のメッシュのシェイプも、そのメッシュの頂点を動かす。
    let mut two_meshes = model.clone();
    let mesh = two_meshes.frames[1].meshes[0].clone();
    two_meshes.frames[1].meshes.push(mesh);
    let built = two_meshes.build(&options()).unwrap();
    assert_eq!(targets(&built.shapes()[2]), [(3, vec![1])]);
    assert_eq!(
        targets(&built.shapes()[3]),
        [(3, vec![0, 2]), (4, vec![0, 1])]
    );

    // 法線を計算し直すと、法線の変化は使えない。
    let re_make = LoadModelOptions {
        re_make_normal: true,
        ..options()
    };
    let built = model.build(&re_make).unwrap();
    let vertex = built.shapes()[0].meshes[0].vertices[0];
    assert_eq!(vertex.position, v(1.0, 2.0, 3.0));
    assert_eq!(vertex.normal, Vector::default());
}

#[test]
fn 法線の違う辺を面積のない面で埋める() {
    let (positions, faces) = hinge(FRAC_PI_4);
    let options = |add, limit| LoadModelOptions {
        not_eq_normal_side_add_zero_area_polygon: add,
        re_make_normal_smoothing_angle: limit,
        ..options()
    };
    let build = |add, limit| {
        let source = single(mesh(&positions, faces.clone()), vec![white()]);
        corners(&source.build(&options(add, limit)).unwrap())
    };
    let original = build(false, 0.1);
    let filled = build(true, 0.1);
    assert_eq!(filled.len(), 4);
    assert_eq!(filled[..2], original);
    // 加えた2つの面は、辺の両側の頂点を、それぞれの法線で結ぶ。
    let ends = [positions[0], positions[1]];
    let mut used = Vec::new();
    for face in &filled[2..] {
        assert!(face.iter().all(|(position, _)| ends.contains(position)));
        used.extend(face.iter().copied());
    }
    for normal in [original[0][0].1, original[1][0].1] {
        for end in ends {
            assert!(used.contains(&(end, normal)));
        }
    }
    // 法線が同じ辺には加えない。
    assert_eq!(build(true, 1.0).len(), 2);

    // 加えた面の材質は、先に現れた面と同じ。
    let faces = vec![
        SourceFace {
            material: 1,
            ..faces[0].clone()
        },
        faces[1].clone(),
    ];
    let source = single(mesh(&positions, faces), vec![white(); 2]);
    let model = source.build(&options(true, 0.1)).unwrap();
    let nums: Vec<_> = model
        .meshes()
        .iter()
        .map(|mesh| (mesh.material, mesh.faces.len()))
        .collect();
    assert_eq!(nums, [(1, 3), (0, 1)]);
}

#[test]
fn フレームと拡大率の設定を写す() {
    let frame = SourceFrame {
        name: "frame".to_owned(),
        translate: v(1.0, 2.0, 3.0),
        scale: v(4.0, 5.0, 6.0),
        rotate: v(7.0, 8.0, 9.0),
        rotate_order: RotationOrder::Zxy,
        quaternion: Quaternion::new(0.5, 0.25, 0.125, 0.75),
        visible: false,
        ignore_parent_transform: true,
        pre_rotate: Some(v(1.5, 0.0, 0.0)),
        post_rotate: Some(v(2.5, 0.0, 0.0)),
        ..Default::default()
    };
    let key_set = |target| AnimKeySet {
        target,
        times: AnimTimes::Keys(vec![1.0]),
        keys: AnimKeys::Linear(vec![2.0]),
    };
    let source = SourceModel {
        name: "model".to_owned(),
        material_number_order_draw: true,
        frames: vec![
            frame.clone(),
            SourceFrame {
                parent: Some(0),
                ..Default::default()
            },
        ],
        lights: vec![light(1)],
        anim_sets: vec![AnimSet {
            anims: vec![Anim {
                frame: 1,
                max_time: 1.0,
                rotate_order: RotationOrder::Xyz,
                key_sets: vec![
                    key_set(AnimTarget::TranslateY),
                    key_set(AnimTarget::Scale),
                    key_set(AnimTarget::ScaleX),
                    key_set(AnimTarget::ScaleY),
                    key_set(AnimTarget::ScaleZ),
                    AnimKeySet {
                        keys: AnimKeys::Flat(vec![1.0]),
                        ..key_set(AnimTarget::ScaleX)
                    },
                ],
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let model = source.clone().build(&options()).unwrap();
    assert_eq!(model.name(), "model");
    assert!(model.material_number_order_draw());
    let actual = &model.frames()[0];
    assert_eq!(actual.name, frame.name);
    assert_eq!(actual.total_child_num, 1);
    assert_eq!(actual.translate, frame.translate);
    assert_eq!(actual.scale, frame.scale);
    assert_eq!(actual.rotate, frame.rotate);
    assert_eq!(actual.rotate_order, frame.rotate_order);
    assert_eq!(actual.quaternion, frame.quaternion);
    assert_eq!(actual.pre_rotate, frame.pre_rotate);
    assert_eq!(actual.post_rotate, frame.post_rotate);
    assert!(!actual.visible && actual.ignore_parent_transform);
    assert_eq!(model.frames()[1].parent, Some(0));
    assert_eq!(model.frames()[1].light, Some(0));
    assert_eq!(model.anim_sets(), source.anim_sets);

    let ignore = LoadModelOptions {
        ignore_scaling: true,
        ..options()
    };
    let model = source.build(&ignore).unwrap();
    assert_eq!(model.frames()[0].scale, v(1.0, 1.0, 1.0));
    let key_sets = &model.anim_sets()[0].anims[0].key_sets;
    let nums: Vec<_> = key_sets.iter().map(|key_set| key_set.keys.len()).collect();
    assert_eq!(nums, [1, 0, 0, 0, 0, 0]);
}

fn light(frame: usize) -> ModelLight {
    let zero = ColorF::new(0.0, 0.0, 0.0, 0.0);
    ModelLight {
        name: String::new(),
        frame,
        light_type: ModelLightType::Point,
        diffuse: zero,
        specular: zero,
        ambient: zero,
        range: 0.0,
        falloff: 0.0,
        attenuation: [0.0; 3],
        theta: 0.0,
        phi: 0.0,
    }
}

#[test]
fn 誤った番号をエラーにする() {
    let valid = || {
        let mut source = mesh(&QUAD, vec![face(0, &[0, 1, 2])]);
        source.normals = vec![v(0.0, 0.0, 1.0)];
        source.vertex_colors = vec![ColorF::new(1.0, 1.0, 1.0, 1.0)];
        source.uv_sets = vec![vec![[0.0; 2]]];
        for corner in &mut source.faces[0].corners {
            corner.uvs = vec![0];
        }
        source.bones = vec![bone(0)];
        source.shapes = vec![shape(&[0])];
        let mut model = single(source, vec![white()]);
        model.lights = vec![light(0)];
        model.anim_sets = vec![AnimSet {
            anims: vec![Anim {
                frame: 0,
                max_time: 0.0,
                rotate_order: RotationOrder::Xyz,
                key_sets: vec![AnimKeySet {
                    target: AnimTarget::Shape(0),
                    times: AnimTimes::Keys(vec![0.0]),
                    keys: AnimKeys::Linear(vec![0.0]),
                }],
            }],
            ..Default::default()
        }];
        model
    };
    assert!(valid().build(&options()).is_ok());
    fn mesh_of(source: &mut SourceModel) -> &mut SourceMesh {
        &mut source.frames[0].meshes[0]
    }
    fn anim_of(source: &mut SourceModel) -> &mut Anim {
        &mut source.anim_sets[0].anims[0]
    }
    let layer = MaterialLayer {
        texture: Some(0),
        blend_type: LayerBlendType::Translucent,
    };
    type Edit = Box<dyn Fn(&mut SourceModel)>;
    let edits: Vec<(&str, Edit)> = vec![
        ("材質", Box::new(|s| mesh_of(s).faces[0].material = 1)),
        (
            "角の個数",
            Box::new(|s| mesh_of(s).faces[0].corners.truncate(2)),
        ),
        (
            "位置",
            Box::new(|s| mesh_of(s).faces[0].corners[2].position = 4),
        ),
        (
            "法線",
            Box::new(|s| mesh_of(s).faces[0].corners[2].normal = 1),
        ),
        (
            "頂点カラー",
            Box::new(|s| mesh_of(s).faces[0].corners[2].vertex_color = 1),
        ),
        (
            "テクスチャ座標",
            Box::new(|s| mesh_of(s).faces[0].corners[2].uvs[0] = 1),
        ),
        (
            "テクスチャ座標の組",
            Box::new(|s| mesh_of(s).faces[0].corners[2].uvs.clear()),
        ),
        (
            "重みのボーン",
            Box::new(|s| {
                mesh_of(s).positions[3].weights = vec![BoneWeight {
                    bone: 1,
                    weight: 1.0,
                }];
            }),
        ),
        (
            "ボーンのフレーム",
            Box::new(|s| {
                mesh_of(s).bones[0].frame = 1;
                mesh_of(s).positions[0].weights = vec![BoneWeight {
                    bone: 0,
                    weight: 1.0,
                }];
            }),
        ),
        (
            "シェイプの位置",
            Box::new(|s| mesh_of(s).shapes[0].vertices[0].position_index = 4),
        ),
        ("親が自分", Box::new(|s| s.frames[0].parent = Some(0))),
        ("ライトのフレーム", Box::new(|s| s.lights[0].frame = 1)),
        (
            "材質のテクスチャ",
            Box::new(move |s| s.materials[0].specular_layers = vec![layer]),
        ),
        (
            "トゥーンのテクスチャ",
            Box::new(|s| {
                s.materials[0].toon.specular_grad_texture = GradTexture::Texture(0);
            }),
        ),
        (
            "スフィアマップ",
            Box::new(|s| s.materials[0].toon.sphere_map_texture = Some(0)),
        ),
        (
            "層の個数",
            Box::new(move |s| {
                s.materials[0].normal_layers = vec![
                    MaterialLayer {
                        texture: None,
                        ..layer
                    };
                    9
                ];
            }),
        ),
        (
            "アニメーションのフレーム",
            Box::new(|s| anim_of(s).frame = 1),
        ),
        (
            "アニメーションのシェイプ",
            Box::new(|s| anim_of(s).key_sets[0].target = AnimTarget::Shape(1)),
        ),
        (
            "キーの時刻",
            Box::new(|s| anim_of(s).key_sets[0].times = AnimTimes::Keys(Vec::new())),
        ),
        (
            "剛体のフレーム",
            Box::new(|s| {
                s.physics = Some(Physics {
                    world_gravity: 0.0,
                    rigid_bodies: vec![rigid_body(Some(1))],
                    joints: Vec::new(),
                });
            }),
        ),
        (
            "ジョイントの剛体",
            Box::new(|s| {
                let zero = Vector::default();
                s.physics = Some(Physics {
                    world_gravity: 0.0,
                    rigid_bodies: vec![rigid_body(Some(0))],
                    joints: vec![Joint {
                        name: String::new(),
                        rigid_body_a: Some(0),
                        rigid_body_b: Some(1),
                        position: zero,
                        rotation: zero,
                        constrain_position: [zero; 2],
                        constrain_rotation: [zero; 2],
                        spring_position: zero,
                        spring_rotation: zero,
                    }],
                });
            }),
        ),
    ];
    for (name, edit) in edits {
        let mut source = valid();
        edit(&mut source);
        let result = source.build(&options());
        assert!(
            matches!(result, Err(ModelError::InvalidSource { .. })),
            "{name}: {result:?}"
        );
    }
    let source = SourceModel {
        double_sided_materials: [valid().materials.len()].into(),
        ..valid()
    };
    assert_eq!(
        source.build(&options()).unwrap_err(),
        ModelError::InvalidSource {
            reason: "裏の面も描く材質がありません"
        }
    );
    // 親の直後に子孫が続かない順。
    let mut source = SourceModel {
        frames: vec![SourceFrame::default(); 3],
        ..Default::default()
    };
    source.frames[2].parent = Some(0);
    assert!(matches!(
        source.build(&options()),
        Err(ModelError::InvalidSource { .. })
    ));
}

fn rigid_body(target_frame: Option<usize>) -> RigidBody {
    let zero = Vector::default();
    RigidBody {
        name: String::new(),
        target_frame,
        group_index: 0,
        group_target: 0,
        shape: RigidBodyShape::Sphere,
        size: zero,
        position: zero,
        rotation: zero,
        weight: 0.0,
        position_damping: 0.0,
        rotation_damping: 0.0,
        recoil: 0.0,
        friction: 0.0,
        body_type: RigidBodyType::Bone,
        no_copy_to_bone: false,
    }
}

#[test]
fn 読み込んだモデルにも設定を使う() {
    // 位置が重複し、法線の向きが違うモデルを保存して、設定を付けて読む。
    let mut source = split_quad();
    source.normals = vec![v(1.0, 0.0, 0.0)];
    source.shapes = vec![shape(&[0, 3])];
    source.uv_sets = vec![vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]];
    for (index, corner) in source
        .faces
        .iter_mut()
        .flat_map(|face| &mut face.corners)
        .enumerate()
    {
        corner.uvs = vec![index % 3];
    }
    let model = single(source, vec![white()]).build(&options()).unwrap();
    let file = save_mv1(&model, None, &SaveMv1Options::default()).unwrap();
    let load = |options: &LoadModelOptions| load_mv1(&file, "", options).unwrap();

    let plain = load(&options());
    assert_eq!(plain.frames()[0].positions.len(), 6);
    assert_eq!(corners(&plain), corners(&model));

    let merged = load(&optimized());
    assert_eq!(merged.frames()[0].positions.len(), 4);
    assert_eq!(corners(&merged), corners(&model));
    // 0番と3番の頂点はテクスチャ座標も同じなので1つになり、シェイプも1つになる。
    assert_eq!(merged.meshes()[0].vertices.len(), 5);
    assert_eq!(merged.shapes()[0].meshes[0].vertices.len(), 1);
    assert_eq!(
        merged.shapes()[0].meshes[0].vertices[0],
        model.shapes()[0].meshes[0].vertices[0]
    );

    let re_make = LoadModelOptions {
        re_make_normal: true,
        re_make_normal_smoothing_angle: 0.5,
        ..options()
    };
    let remade = load(&re_make);
    assert_eq!(corners(&remade).map_normals(), [[v(0.0, 0.0, -1.0); 3]; 2]);
    assert_eq!(remade.frames()[0].smoothing_angle, 0.5);
    assert!(remade.frames()[0].has_tangent_binormal);
    let shape_vertices = &remade.shapes()[0].meshes[0].vertices;
    assert_eq!(shape_vertices.len(), 2);
    assert_eq!(shape_vertices[0].normal, Vector::default());
    assert_eq!(shape_vertices[0].position, v(1.0, 2.0, 3.0));
    let list = &remade.triangle_lists()[0];
    assert_eq!(list.indices, [0, 1, 2, 3, 4, 5]);
}

#[test]
fn 設定の範囲を確かめる() {
    assert!(options().check().is_ok());
    for (angle, is_valid) in [
        (0.0, true),
        (std::f32::consts::PI, true),
        (-0.001, false),
        (3.15, false),
        (f32::NAN, false),
    ] {
        let options = LoadModelOptions {
            re_make_normal_smoothing_angle: angle,
            ..options()
        };
        assert_eq!(options.check().is_ok(), is_valid, "{angle}");
    }
    for (max, is_valid) in [(7, false), (8, true), (54, true), (55, false)] {
        let options = LoadModelOptions {
            triangle_list_use_max_bone_num: max,
            ..options()
        };
        assert_eq!(options.check().is_ok(), is_valid, "{max}");
    }
}

#[test]
fn 指定した材質のメッシュは裏の面も描く() {
    let culling = |double_sided: &[usize], back_culling| {
        let material = || material(ColorF::new(1.0, 1.0, 1.0, 1.0));
        let mut mesh = mesh(
            &[v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(1.0, 0.0, 0.0)],
            (0..3).map(|material| face(material, &[0, 1, 2])).collect(),
        );
        mesh.back_culling = back_culling;
        let model = SourceModel {
            double_sided_materials: double_sided.iter().copied().collect(),
            ..single(mesh, vec![material(), material(), material()])
        };
        let model = model.build(&options()).unwrap();
        let culling: Vec<_> = (model.meshes().iter())
            .map(|mesh| mesh.back_culling)
            .collect();
        culling
    };
    use MeshCulling::{Left, None};
    assert_eq!(culling(&[], true), [Left; 3]);
    assert_eq!(culling(&[1], true), [Left, None, Left]);
    assert_eq!(culling(&[0, 2], true), [None, Left, None]);
    assert_eq!(culling(&[0], false), [None; 3]);
}

#[test]
fn シェイプで動かす頂点の個数を制限する() {
    // 1つの位置を、画像の座標が違う1024個の頂点で使い、8192個のシェイプで動かす。
    const VERTEX_NUM: usize = 1 << 10;
    const SHAPE_NUM: usize = 1 << 13;
    let build = |extra: bool| {
        let mut faces = vec![face(0, &[0, 1, 2]); VERTEX_NUM];
        for (index, face) in faces.iter_mut().enumerate() {
            for corner in &mut face.corners {
                corner.uvs = vec![VERTEX_NUM];
            }
            face.corners[0].uvs = vec![index];
        }
        let shape = |position_index| SourceShape {
            name: String::new(),
            vertices: vec![SourceShapeVertex {
                position_index,
                position: v(1.0, 0.0, 0.0),
                normal: v(0.0, 0.0, 0.0),
            }],
        };
        let mut shapes = vec![shape(0); SHAPE_NUM];
        if extra {
            // 1番の位置を使う頂点は1つだけ。
            shapes.push(shape(1));
        }
        let mesh = SourceMesh {
            uv_sets: vec![(0..=VERTEX_NUM).map(|index| [index as f32, 0.0]).collect()],
            shapes,
            ..mesh(
                &[v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(1.0, 0.0, 0.0)],
                faces,
            )
        };
        single(mesh, vec![white()]).build(&options())
    };
    let model = build(false).unwrap();
    let num: usize = (model.shapes().iter())
        .flat_map(|shape| &shape.meshes)
        .map(|mesh| mesh.vertices.len())
        .sum();
    assert_eq!(num, 1 << 23);
    assert_eq!(
        build(true).unwrap_err(),
        ModelError::TooLarge {
            reason: "シェイプで動かす頂点の個数"
        }
    );
}
