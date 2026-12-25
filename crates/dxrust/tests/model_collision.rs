//! モデルの当たり判定、参照用メッシュ、三角形のリストの関数の試験。
//!
//! 判定の結果が総当たりと同じことは、`dxrust-model`の試験で確かめる。ここでは、モデルの状態を正しく渡すことを確かめる。

#![cfg(windows)]

mod common;

use std::{f64::consts::FRAC_PI_2, rc::Rc};

use common::{
    device::recover,
    graph::{clear, color, screen},
    model::{anim_set, bone, f, key_set, load, polygon, set_weights},
    scene::{HEIGHT, WIDTH, builder, set_ortho_camera, v},
};
use dxrust::{
    AnimTarget,
    ColorF,
    ColorU8,
    CoreError,
    Dx,
    Error,
    Matrix,
    MatrixD,
    Model,
    ModelPart,
    ModelReferenceMeshOptions,
    ModelVertexType,
    ShapeRateType,
    Vector,
    VectorD,
    geometry::{Capsule, Segment, Sphere, Triangle},
};
use dxrust_model::{
    AnimKeys,
    Material,
    SourceFrame,
    SourceMesh,
    SourceModel,
    SourceShape,
    SourceShapeVertex,
};

const ALL: ModelPart = ModelPart::All;

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx
}

fn is_invalid<T>(result: Result<T, Error>) -> bool {
    matches!(result, Err(Error::Core(CoreError::InvalidArgument { .. })))
}

/// `x`を中心とする、Z軸に垂直な三角形。
fn wall(material: usize, x: f64, z: f64) -> SourceMesh {
    let points = [v(x - 1.0, -1.0, z), v(x - 1.0, 3.0, z), v(x + 3.0, -1.0, z)];
    polygon(material, &points)
}

fn frame(translate: VectorD, parent: Option<usize>, meshes: Vec<SourceMesh>) -> SourceFrame {
    SourceFrame {
        translate: f(translate),
        parent,
        meshes,
        ..Default::default()
    }
}

/// 奥から順に、Z座標が30、20、10の3つの壁がある。
///
/// 最初のフレームは2つ、子のフレームは1つのメッシュを持つ。子のフレームは、X座標が100だけずれている。
fn walls() -> SourceModel {
    SourceModel {
        frames: vec![
            frame(
                v(0.0, 0.0, 0.0),
                None,
                vec![wall(2, 0.0, 30.0), wall(1, 0.0, 20.0)],
            ),
            frame(v(100.0, 0.0, 0.0), Some(0), vec![wall(0, -100.0, 10.0)]),
        ],
        materials: vec![Material::default(); 3],
        ..Default::default()
    }
}

/// `x`を通り、Z軸の正の向きに進む線分。
fn ray(x: f32) -> Segment {
    Segment::new(Vector::new(x, 0.0, 0.0), Vector::new(x, 0.0, 100.0))
}

/// `ray(x)`が当たる壁の、`(三角形の番号, Z座標)`。
fn hits(dx: &Dx, model: &Model, part: ModelPart, x: f32) -> Vec<(usize, f32)> {
    let hits = dx.coll_check_model_line_dim(model, part, ray(x)).unwrap();
    (hits.iter())
        .map(|hit| {
            assert_eq!((hit.position.x, hit.position.y), (x, 0.0));
            (hit.poly.polygon, hit.position.z)
        })
        .collect()
}

#[test]
fn 範囲を選んでどの図形でも判定する() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, walls());
    // 番号は、三角形の番号、フレーム、メッシュ、材質の順。
    let polygons = [(0, 0, 0, 2), (1, 0, 1, 1), (2, 1, 2, 0)];
    let sphere = Sphere::new(Vector::new(0.0, 0.0, 15.0), 5.0);
    let capsule = Capsule {
        segment: Segment::new(Vector::new(0.0, 0.0, 12.0), Vector::new(0.0, 0.0, 27.0)),
        radius: 2.0,
    };
    let triangle = Triangle {
        positions: [
            Vector::new(0.0, 0.0, 5.0),
            Vector::new(0.0, 0.0, 25.0),
            Vector::new(0.5, 0.0, 5.0),
        ],
    };
    for (part, first, line, near, long, thin) in [
        // 範囲の最初の三角形と、線分、球、カプセル、三角形が当たる三角形。
        (ALL, 0, vec![0, 1, 2], vec![1, 2], vec![1, 2], vec![1, 2]),
        (
            ModelPart::Frame(0),
            0,
            vec![0, 1],
            vec![1],
            vec![1],
            vec![1],
        ),
        (ModelPart::Frame(1), 2, vec![2], vec![2], vec![2], vec![2]),
        (ModelPart::Mesh(0), 0, vec![0], vec![], vec![], vec![]),
        (ModelPart::Mesh(1), 1, vec![1], vec![1], vec![1], vec![1]),
        (ModelPart::Mesh(2), 2, vec![2], vec![2], vec![2], vec![2]),
    ] {
        let expected = |indices: &[usize]| -> Vec<_> {
            (indices.iter())
                .map(|&index| {
                    let (polygon, frame, mesh, material) = polygons[index];
                    (polygon - first, frame, mesh, material)
                })
                .collect()
        };
        let line_hits = dx
            .coll_check_model_line_dim(&model, part, ray(0.0))
            .unwrap();
        let sphere_hits = dx.coll_check_model_sphere(&model, part, sphere).unwrap();
        let capsule_hits = dx.coll_check_model_capsule(&model, part, capsule).unwrap();
        for (hits, indices) in [
            (&line_hits, &line),
            (&sphere_hits, &near),
            (&capsule_hits, &long),
        ] {
            let actual: Vec<_> = (hits.iter().map(|hit| hit.poly))
                .map(|poly| (poly.polygon, poly.frame, poly.mesh, poly.material))
                .collect();
            assert_eq!(actual, expected(indices), "{part:?}");
            for hit in hits {
                let z = [30.0, 20.0, 10.0][hit.poly.polygon + first];
                assert_eq!(hit.position, Vector::new(0.0, 0.0, z));
                assert_eq!(hit.weights, [0.5, 0.25, 0.25]);
                assert_eq!(hit.poly.normal, Vector::new(0.0, 0.0, -1.0));
                assert_eq!(hit.poly.max_weight_frames, [hit.poly.frame; 3]);
            }
        }
        let polys = dx
            .coll_check_model_triangle(&model, part, triangle)
            .unwrap();
        let actual: Vec<_> = (polys.iter())
            .map(|poly| (poly.polygon, poly.frame, poly.mesh, poly.material))
            .collect();
        assert_eq!(actual, expected(&thin), "{part:?}");
        // 番号の順ではなく、線分の始点に近いものを選ぶ。
        let nearest = dx.coll_check_model_line(&model, part, ray(0.0)).unwrap();
        assert_eq!(nearest, line_hits.last().copied());
        let nearest = dx.coll_check_model_line(&model, part, ray(50.0)).unwrap();
        assert_eq!(nearest, None);
    }
    // 表示しない設定でも当たる。
    dx.set_model_visible(&model, false).unwrap();
    dx.set_model_mesh_visible(&model, 1, false).unwrap();
    dx.refresh_model_coll_info(&model, ALL).unwrap();
    assert_eq!(hits(&dx, &model, ALL, 0.0).len(), 3);
    dx.end().unwrap();
}

#[test]
fn 更新するまでは前の位置で判定する() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, walls());
    let first = ModelPart::Frame(0);
    let at = |part, x| hits(&dx, &model, part, x);
    // 最初に判定するときに、その時点の位置で作る。
    dx.set_model_position(&model, v(20.0, 0.0, 0.0)).unwrap();
    assert_eq!(at(ALL, 0.0), []);
    assert_eq!(at(ALL, 20.0), [(0, 30.0), (1, 20.0), (2, 10.0)]);
    dx.set_model_position(&model, v(40.0, 0.0, 5.0)).unwrap();
    assert_eq!(at(ALL, 20.0).len(), 3);
    assert_eq!(at(ALL, 40.0), []);
    // 情報は範囲ごとに分かれている。
    assert_eq!(at(first, 40.0), [(0, 35.0), (1, 25.0)]);
    dx.refresh_model_coll_info(&model, ALL).unwrap();
    assert_eq!(at(ALL, 20.0), []);
    assert_eq!(at(ALL, 40.0), [(0, 35.0), (1, 25.0), (2, 15.0)]);
    // 変わっていなければ、結果も変わらない。
    dx.refresh_model_coll_info(&model, ALL).unwrap();
    assert_eq!(at(ALL, 40.0).len(), 3);

    dx.set_model_position(&model, v(60.0, 0.0, 0.0)).unwrap();
    dx.refresh_model_coll_info(&model, first).unwrap();
    assert_eq!(at(first, 60.0).len(), 2);
    assert_eq!(at(ALL, 60.0), []);
    dx.setup_model_coll_info(&model, ALL).unwrap();
    assert_eq!(at(ALL, 60.0).len(), 3);
    // 破棄すると、次に判定するときの位置で作り直す。ほかの範囲は残る。
    dx.set_model_position(&model, v(80.0, 0.0, 0.0)).unwrap();
    dx.terminate_model_coll_info(&model, ALL).unwrap();
    assert_eq!(at(ALL, 80.0).len(), 3);
    assert_eq!(at(first, 80.0), []);
    dx.terminate_model_coll_info(&model, ALL).unwrap();
    dx.terminate_model_coll_info(&model, ALL).unwrap();
    // まだない範囲を更新すると作る。
    dx.refresh_model_coll_info(&model, ModelPart::Mesh(2))
        .unwrap();
    dx.set_model_position(&model, v(0.0, 0.0, 0.0)).unwrap();
    assert_eq!(at(ModelPart::Mesh(2), 80.0), [(0, 10.0)]);

    // 複製したモデルとは、情報を共有しない。
    let other = dx.duplicate_model(&model).unwrap();
    assert_eq!(hits(&dx, &other, ModelPart::Mesh(2), 0.0), [(0, 10.0)]);
    dx.set_model_position(&other, v(20.0, 0.0, 0.0)).unwrap();
    dx.refresh_model_coll_info(&other, ModelPart::Mesh(2))
        .unwrap();
    assert_eq!(hits(&dx, &other, ModelPart::Mesh(2), 20.0).len(), 1);
    assert_eq!(at(ModelPart::Mesh(2), 80.0).len(), 1);
    // デバイスを作り直しても、判定と更新ができる。
    recover(&dx);
    assert_eq!(at(ModelPart::Mesh(2), 80.0).len(), 1);
    dx.refresh_model_coll_info(&model, ModelPart::Mesh(2))
        .unwrap();
    assert_eq!(at(ModelPart::Mesh(2), 0.0).len(), 1);
    dx.end().unwrap();
}

/// フレーム、アニメーション、シェイプ、ボーンで動く壁。
fn moving_walls() -> SourceModel {
    let mut shaped = wall(0, 0.0, 10.0);
    shaped.shapes = vec![SourceShape {
        name: "back".to_owned(),
        vertices: (0..3)
            .map(|position_index| SourceShapeVertex {
                position_index,
                position: Vector::new(0.0, 0.0, 4.0),
                normal: Vector::new(0.0, 0.0, 0.0),
            })
            .collect(),
    }];
    let mut skinned = wall(0, 0.0, 50.0);
    skinned.bones = vec![bone(0, Matrix::IDENTITY), bone(1, Matrix::IDENTITY)];
    // MV1ファイルの重みは65535分の1の単位なので、誤差なく保存できる値にする。
    set_weights(&mut skinned, &[&[(0, 0.2), (1, 0.8)][..]; 3]);
    let keys = AnimKeys::Vector(vec![Vector::new(0.0, 0.0, 0.0), Vector::new(0.0, 0.0, 8.0)]);
    SourceModel {
        frames: vec![
            frame(v(0.0, 0.0, 0.0), None, vec![]),
            frame(v(0.0, 0.0, 0.0), None, vec![wall(0, 0.0, 30.0)]),
            frame(v(0.0, 0.0, 0.0), None, vec![shaped]),
            frame(v(0.0, 0.0, 0.0), None, vec![skinned]),
        ],
        materials: vec![Material::default()],
        anim_sets: vec![anim_set(
            "walk",
            1.0,
            vec![(1, vec![key_set(AnimTarget::Translate, keys)])],
        )],
        ..Default::default()
    }
}

#[test]
fn モデルのどの状態を変えても更新で反映する() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, moving_walls());
    let positions = || -> Vec<f32> {
        hits(&dx, &model, ALL, 0.0)
            .into_iter()
            .map(|(_, z)| z)
            .collect()
    };
    assert_eq!(positions(), [30.0, 10.0, 50.0]);
    let shape = dx.search_model_shape(&model, "back").unwrap().unwrap();
    let anim = dx.attach_model_anim(&model, 0, None, false).unwrap();
    type Step<'a> = (&'a dyn Fn() -> Result<(), Error>, [f32; 3]);
    let steps: [Step<'_>; 6] = [
        // 1番のフレームは、ボーンとしても使う。
        (
            &|| dx.set_model_attached_anim_time(&model, anim, 0.5),
            [34.0, 10.0, 53.2],
        ),
        (
            &|| dx.set_model_shape_rate(&model, shape, 0.5, ShapeRateType::Add),
            [34.0, 12.0, 53.2],
        ),
        (
            &|| {
                let matrix = Matrix::translation(Vector::new(0.0, 0.0, 16.0));
                dx.set_model_frame_user_local_matrix(&model, 0, matrix)
            },
            [34.0, 12.0, 56.4],
        ),
        (
            &|| dx.set_model_use_shape_flag(&model, false),
            [34.0, 10.0, 56.4],
        ),
        (
            &|| dx.set_model_scale(&model, Vector::new(1.0, 1.0, 0.5)),
            [17.0, 5.0, 28.2],
        ),
        (
            &|| dx.set_model_matrix(&model, Some(MatrixD::translation(v(0.0, 0.0, 1.0)))),
            [35.0, 11.0, 57.4],
        ),
    ];
    let mut last = vec![30.0, 10.0, 50.0];
    for (index, (change, expected)) in steps.iter().enumerate() {
        change().unwrap();
        // 描いても、判定の情報は変わらない。
        dx.draw_model(&model).unwrap();
        assert_eq!(positions(), last, "{index}");
        dx.refresh_model_coll_info(&model, ALL).unwrap();
        assert_eq!(positions(), expected, "{index}");
        let mesh = dx
            .model_reference_mesh(&model, ALL, ModelReferenceMeshOptions::default())
            .unwrap();
        dx.terminate_model_reference_mesh(&model, ALL, ModelReferenceMeshOptions::default())
            .unwrap();
        let z: Vec<_> = (mesh.polygons().iter())
            .map(|polygon| mesh.polygon_positions(polygon)[0].z)
            .collect();
        assert_eq!(z, expected, "{index}");
        last = expected.to_vec();
    }
    // 頂点ごとに、最も強く影響するフレームを返す。
    let line = dx.coll_check_model_line_dim(&model, ALL, ray(0.0)).unwrap();
    assert_eq!(line[2].poly.frame, 3);
    assert_eq!(line[2].poly.max_weight_frames, [1; 3]);
    dx.end().unwrap();
}

#[test]
fn 参照用メッシュを設定ごとに作る() {
    let _lock = common::lock();
    let dx = init();
    let mut source = walls();
    source.materials[2].diffuse = ColorF::new(1.0, 0.0, 0.0, 1.0);
    let model = load(&dx, source);
    let options = |transform, position_only| ModelReferenceMeshOptions {
        transform,
        position_only,
    };
    assert_eq!(ModelReferenceMeshOptions::default(), options(true, false));
    let all = [
        options(true, false),
        options(true, true),
        options(false, false),
        options(false, true),
    ];
    let get = |part, options| dx.model_reference_mesh(&model, part, options).unwrap();
    let corner = |mesh: &dxrust::ReferenceMesh, polygon: usize| {
        mesh.polygon_positions(&mesh.polygons()[polygon])[0]
    };
    dx.set_model_position(&model, v(20.0, 0.0, 0.0)).unwrap();
    let before = all.map(|options| get(ALL, options));
    for (mesh, options) in before.iter().zip(all) {
        // 動かさなければ、フレームの座標のまま。
        let x = if options.transform {
            [19.0; 3]
        } else {
            [-1.0, -1.0, -101.0]
        };
        let corners = [0, 1, 2].map(|index| corner(mesh, index));
        let expected = [(x[0], 30.0), (x[1], 20.0), (x[2], 10.0)];
        assert_eq!(corners, expected.map(|(x, z)| Vector::new(x, -1.0, z)));
        let attribute = mesh.vertices()[0].attribute;
        let diffuse = attribute.map(|attribute| attribute.diffuse);
        let red = ColorU8::new(255, 0, 0, 255);
        assert_eq!(diffuse, (!options.position_only).then_some(red));
    }
    let part = get(ModelPart::Frame(1), all[0]);
    assert_eq!((part.polygons().len(), corner(&part, 0).z), (1, 10.0));
    assert_eq!(part.min_position(), Some(Vector::new(19.0, -1.0, 10.0)));
    assert_eq!(part.max_position(), Some(Vector::new(23.0, 3.0, 10.0)));

    // 更新した設定だけが変わり、返した値は変わらない。
    dx.set_model_position(&model, v(40.0, 0.0, 0.0)).unwrap();
    assert!(Rc::ptr_eq(&get(ALL, all[0]), &before[0]));
    for options in [all[0], all[2]] {
        dx.refresh_model_reference_mesh(&model, ALL, options)
            .unwrap();
    }
    assert_eq!(corner(&get(ALL, all[0]), 0).x, 39.0);
    assert_eq!(corner(&before[0], 0).x, 19.0);
    assert_eq!(corner(&get(ALL, all[1]), 0).x, 19.0);
    // 動かさない設定では、動かしても作り直さない。
    assert!(Rc::ptr_eq(&get(ALL, all[2]), &before[2]));
    // 変わっていなければ作り直さない。
    let last = get(ALL, all[0]);
    dx.refresh_model_reference_mesh(&model, ALL, all[0])
        .unwrap();
    assert!(Rc::ptr_eq(&get(ALL, all[0]), &last));
    dx.terminate_model_reference_mesh(&model, ALL, all[1])
        .unwrap();
    assert_eq!(corner(&get(ALL, all[1]), 0).x, 39.0);
    assert!(Rc::ptr_eq(&get(ALL, all[0]), &last));

    // 頂点の色を変えたときも、更新で反映する。
    let diffuse = |options| get(ALL, options).vertices()[0].attribute.unwrap().diffuse;
    dx.set_model_material_diffuse_color(&model, 2, ColorF::new(0.0, 0.0, 1.0, 1.0))
        .unwrap();
    dx.refresh_model_vertex_color_from_material(&model).unwrap();
    for options in [all[0], all[2]] {
        assert_eq!(diffuse(options), ColorU8::new(255, 0, 0, 255));
        dx.refresh_model_reference_mesh(&model, ALL, options)
            .unwrap();
        assert_eq!(diffuse(options), ColorU8::new(0, 0, 255, 255));
    }
    // 複製したモデルには引き継がない。
    let other = dx.duplicate_model(&model).unwrap();
    let mesh = dx.model_reference_mesh(&other, ALL, all[0]).unwrap();
    assert_eq!(corner(&mesh, 0).x, -1.0);
    dx.end().unwrap();
}

/// 頂点を動かす方法が違う、4つのメッシュのモデル。3番のフレームがメッシュを持ち、前の3つのフレームがボーンになる。
fn list_source() -> SourceModel {
    let mut meshes = vec![wall(1, 0.0, 10.0)];
    // 最初のメッシュには三角形が2つある。
    let mut extra = meshes[0].faces[0].clone();
    extra.corners.rotate_left(1);
    meshes[0].faces.push(extra);
    for (num, z) in [(3, 20.0), (7, 30.0), (12, 40.0)] {
        let mut mesh = wall(0, 0.0, z);
        mesh.bones = (0..num)
            .map(|index| {
                let offset = Vector::new(0.0, index as f32 * 0.5, 0.0);
                bone(index % 3, Matrix::translation(offset))
            })
            .collect();
        let weights: Vec<_> = (0..num).map(|bone| (bone, (bone + 1) as f32)).collect();
        // 頂点ごとに、違う影響を使う。
        set_weights(&mut mesh, &[&weights, &weights[1..2], &weights[num - 2..]]);
        meshes.push(mesh);
    }
    let mut frames = vec![
        frame(v(8.0, 0.0, 0.0), None, vec![]),
        frame(v(0.0, 16.0, 0.0), None, vec![]),
        frame(v(0.0, 0.0, 32.0), Some(1), vec![]),
        frame(v(1.0, 2.0, 3.0), None, meshes),
    ];
    frames[0].rotate = Vector::new(0.0, 0.0, FRAC_PI_2 as f32);
    SourceModel {
        frames,
        materials: vec![Material::default(); 2],
        ..Default::default()
    }
}

#[test]
fn 三角形のリストの情報を返す() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, list_source());
    dx.set_model_position(&model, v(0.0, 100.0, 0.0)).unwrap();
    assert_eq!(dx.model_triangle_list_num(&model).unwrap(), 4);
    let mesh = dx
        .model_reference_mesh(&model, ALL, ModelReferenceMeshOptions::default())
        .unwrap();
    use ModelVertexType::{EightFrame, FourFrame, FreeFrame, OneFrame};
    let mut polygon_index = 0;
    for (list, (kind, polygon_num, matrix_num, material, weight_nums)) in [
        (OneFrame, 2, 1, 1, [1, 1, 1]),
        (FourFrame, 1, 3, 0, [3, 1, 2]),
        (EightFrame, 1, 7, 0, [7, 1, 2]),
        (FreeFrame, 1, 12, 0, [12, 1, 2]),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            dx.model_triangle_list_vertex_type(&model, list).unwrap(),
            kind
        );
        assert_eq!(
            dx.model_triangle_list_polygon_num(&model, list).unwrap(),
            polygon_num
        );
        assert_eq!(dx.model_triangle_list_vertex_num(&model, list).unwrap(), 3);
        assert_eq!(
            dx.model_triangle_list_use_material(&model, list).unwrap(),
            material
        );
        let actual_num = dx
            .model_triangle_list_local_world_matrix_num(&model, list)
            .unwrap();
        assert_eq!(actual_num, matrix_num, "{list}");
        let matrix = |index| dx.model_triangle_list_local_world_matrix(&model, list, index);
        matrix(actual_num - 1).unwrap();
        assert!(is_invalid(matrix(actual_num)));
        assert!(is_invalid(matrix(usize::MAX)));
        for polygon in 0..polygon_num {
            let vertices = dx
                .model_triangle_list_polygon_vertex_position(&model, list, polygon)
                .unwrap();
            let z = 10.0 * (list + 1) as f32;
            let mut corners =
                [(-1.0, -1.0), (-1.0, 3.0), (3.0, -1.0)].map(|(x, y)| Vector::new(x, y, z));
            corners.rotate_left(polygon);
            assert_eq!(vertices.each_ref().map(|vertex| vertex.position), corners);
            assert_eq!(
                vertices
                    .each_ref()
                    .map(|vertex| vertex.matrix_weights.len()),
                weight_nums
            );
            // 重みで混ぜた行列で動かすと、参照用メッシュと同じ位置になる。
            let moved = mesh.polygon_positions(&mesh.polygons()[polygon_index]);
            for (vertex, expected) in vertices.iter().zip(moved) {
                let total: f64 = vertex.matrix_weights.iter().map(|(_, weight)| weight).sum();
                assert!((total - 1.0).abs() < 1e-6);
                let mut position = v(0.0, 0.0, 0.0);
                for &(index, weight) in &vertex.matrix_weights {
                    let start = VectorD::from(vertex.position);
                    position += start.transform(&matrix(index).unwrap()) * weight;
                }
                let difference = position - VectorD::from(expected);
                assert!(difference.size() < 1e-4, "{list} {position:?} {expected:?}");
            }
            polygon_index += 1;
        }
        let vertices = |index| dx.model_triangle_list_polygon_vertex_position(&model, list, index);
        assert!(is_invalid(vertices(polygon_num)));
        assert!(is_invalid(vertices(usize::MAX)));
    }
    // フレームの行列で動かすリストの行列。
    let matrix = dx
        .model_triangle_list_local_world_matrix(&model, 0, 0)
        .unwrap();
    assert_eq!(matrix, MatrixD::translation(v(1.0, 102.0, 3.0)));
    // ボーンの行列。ボーンの座標に変えてから、ボーンのフレームで動かす。
    let matrix = dx
        .model_triangle_list_local_world_matrix(&model, 1, 2)
        .unwrap();
    assert_eq!(matrix, MatrixD::translation(v(0.0, 117.0, 32.0)));
    let mut moved = v(1.0, 0.0, 0.0);
    let matrix = dx
        .model_triangle_list_local_world_matrix(&model, 1, 0)
        .unwrap();
    moved = moved.transform(&matrix);
    assert!((moved - v(8.0, 101.0, 0.0)).size() < 1e-6, "{moved:?}");

    // `f64`で表せない行列。
    dx.set_model_matrix(&model, Some(MatrixD::scaling(v(1e308, 1e308, 1e308))))
        .unwrap();
    let scale = Matrix::scaling(Vector::new(1e30, 1.0, 1.0));
    dx.set_model_frame_user_local_matrix(&model, 3, scale)
        .unwrap();
    assert!(matches!(
        dx.model_triangle_list_local_world_matrix(&model, 0, 0),
        Err(Error::Core(CoreError::NotRepresentable { .. }))
    ));
    dx.end().unwrap();
}

#[test]
fn 複数のリストに分かれるメッシュでも頂点とボーンが対応する() {
    let _lock = common::lock();
    let dx = init();
    let mut first = wall(0, 0.0, 10.0);
    first.bones = vec![bone(0, Matrix::IDENTITY)];
    set_weights(&mut first, &[&[(0, 1.0)][..]; 3]);
    // 2つ目のメッシュは、0番のフレームを使わない。影響の数が違う三角形は、別のリストになる。
    let mut second = wall(0, 0.0, 20.0);
    second.positions.extend(wall(0, 0.0, 30.0).positions);
    let mut face = second.faces[0].clone();
    for corner in &mut face.corners {
        corner.position += 3;
    }
    second.faces.push(face);
    second.bones = [2, 1, 2, 1, 2]
        .into_iter()
        .enumerate()
        .map(|(index, frame)| {
            let offset = Vector::new(0.0, index as f32, 0.0);
            bone(frame, Matrix::translation(offset))
        })
        .collect();
    let five: Vec<_> = (0..5).map(|bone| (bone, 0.2)).collect();
    let weights: [&[(usize, f32)]; 6] = [
        &[(0, 1.0)],
        &[(0, 0.2), (1, 0.8)],
        &[(1, 1.0)],
        &five,
        &[(4, 1.0)],
        &[(3, 1.0)],
    ];
    set_weights(&mut second, &weights);
    let mut frames: Vec<_> = [10.0, 20.0, 40.0]
        .map(|x| frame(v(x, 0.0, 0.0), None, vec![]))
        .to_vec();
    frames.push(frame(v(0.0, 0.0, 0.0), None, vec![first, second]));
    let model = load(
        &dx,
        SourceModel {
            frames,
            materials: vec![Material::default()],
            ..Default::default()
        },
    );
    assert_eq!(dx.model_triangle_list_num(&model).unwrap(), 3);
    let options = ModelReferenceMeshOptions::default();
    let mesh = dx.model_reference_mesh(&model, ALL, options).unwrap();
    // 頂点ごとの、動いた距離。
    let moves = [
        [(10.0, 0.0), (10.0, 0.0), (10.0, 0.0)],
        [(40.0, 0.0), (24.0, 0.8), (20.0, 1.0)],
        [(32.0, 2.0), (40.0, 4.0), (20.0, 3.0)],
    ];
    for (list, moves) in moves.into_iter().enumerate() {
        let vertices = dx
            .model_triangle_list_polygon_vertex_position(&model, list, 0)
            .unwrap();
        let reference = mesh.polygon_positions(&mesh.polygons()[list]);
        for ((vertex, reference), (x, y)) in vertices.iter().zip(reference).zip(moves) {
            assert_eq!(vertex.position.z, 10.0 * (list + 1) as f32);
            let start = VectorD::from(vertex.position);
            let mut position = v(0.0, 0.0, 0.0);
            for &(index, weight) in &vertex.matrix_weights {
                let matrix = dx
                    .model_triangle_list_local_world_matrix(&model, list, index)
                    .unwrap();
                position += start.transform(&matrix) * weight;
            }
            let expected = start + v(x, y, 0.0);
            assert!((position - expected).size() < 1e-5, "{list} {position:?}");
            let difference = VectorD::from(reference) - expected;
            assert!(difference.size() < 1e-5, "{list} {reference:?}");
        }
    }
    // 頂点ごとに、最も強く影響するフレームが違う。
    let hits = dx
        .coll_check_model_sphere(&model, ALL, Sphere::new(Vector::new(30.0, 0.0, 20.0), 1.0))
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].poly.max_weight_frames, [2, 1, 1]);
    // メッシュは2つで、三角形のリストより少ない。
    assert_eq!(hits[0].poly.mesh, 1);
    let line = ray(0.0);
    assert!(is_invalid(dx.coll_check_model_line(
        &model,
        ModelPart::Mesh(2),
        line
    )));
    dx.end().unwrap();
}

#[test]
fn 誤った引数はエラーにして状態を変えない() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, walls());
    let mesh_options = ModelReferenceMeshOptions::default();
    let line = ray(0.0);
    let sphere = Sphere::new(line.start, 1.0);
    let capsule = Capsule {
        segment: line,
        radius: 1.0,
    };
    let triangle = Triangle {
        positions: [line.start, line.end, Vector::new(1.0, 0.0, 0.0)],
    };
    for part in [
        ModelPart::Frame(2),
        ModelPart::Frame(usize::MAX),
        ModelPart::Mesh(3),
        ModelPart::Mesh(usize::MAX),
    ] {
        assert!(is_invalid(dx.setup_model_coll_info(&model, part)));
        assert!(is_invalid(dx.refresh_model_coll_info(&model, part)));
        assert!(is_invalid(dx.terminate_model_coll_info(&model, part)));
        assert!(is_invalid(dx.coll_check_model_line(&model, part, line)));
        assert!(is_invalid(dx.coll_check_model_line_dim(&model, part, line)));
        assert!(is_invalid(dx.coll_check_model_sphere(&model, part, sphere)));
        assert!(is_invalid(
            dx.coll_check_model_capsule(&model, part, capsule)
        ));
        assert!(is_invalid(
            dx.coll_check_model_triangle(&model, part, triangle)
        ));
        assert!(is_invalid(dx.refresh_model_reference_mesh(
            &model,
            part,
            mesh_options
        )));
        assert!(is_invalid(dx.terminate_model_reference_mesh(
            &model,
            part,
            mesh_options
        )));
        assert!(is_invalid(dx.model_reference_mesh(
            &model,
            part,
            mesh_options
        )));
    }
    for list in [3, usize::MAX] {
        assert!(is_invalid(dx.model_triangle_list_vertex_type(&model, list)));
        assert!(is_invalid(dx.model_triangle_list_polygon_num(&model, list)));
        assert!(is_invalid(dx.model_triangle_list_vertex_num(&model, list)));
        assert!(is_invalid(
            dx.model_triangle_list_use_material(&model, list)
        ));
        assert!(is_invalid(
            dx.model_triangle_list_local_world_matrix_num(&model, list)
        ));
        assert!(is_invalid(
            dx.model_triangle_list_local_world_matrix(&model, list, 0)
        ));
        assert!(is_invalid(
            dx.model_triangle_list_polygon_vertex_position(&model, list, 0)
        ));
    }
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for axis in 0..3 {
            let mut point = [0.0; 3];
            point[axis] = bad;
            let bad = Vector::new(point[0], point[1], point[2]);
            for line in [Segment::new(bad, line.end), Segment::new(line.start, bad)] {
                assert!(is_invalid(dx.coll_check_model_line(&model, ALL, line)));
                assert!(is_invalid(dx.coll_check_model_line_dim(&model, ALL, line)));
                let capsule = Capsule {
                    segment: line,
                    radius: 1.0,
                };
                assert!(is_invalid(
                    dx.coll_check_model_capsule(&model, ALL, capsule)
                ));
            }
            let sphere = Sphere::new(bad, 1.0);
            assert!(is_invalid(dx.coll_check_model_sphere(&model, ALL, sphere)));
            for corner in 0..3 {
                let mut triangle = triangle;
                triangle.positions[corner] = bad;
                assert!(is_invalid(
                    dx.coll_check_model_triangle(&model, ALL, triangle)
                ));
            }
        }
    }
    for radius in [f32::NAN, f32::INFINITY, -f32::MIN_POSITIVE] {
        let sphere = Sphere::new(line.start, radius);
        assert!(is_invalid(dx.coll_check_model_sphere(&model, ALL, sphere)));
        let capsule = Capsule {
            segment: line,
            radius,
        };
        assert!(is_invalid(
            dx.coll_check_model_capsule(&model, ALL, capsule)
        ));
    }
    // 半径0の球は、面の上の点なら当たる。
    let on_wall = Sphere::new(Vector::new(0.0, 0.0, 20.0), 0.0);
    assert_eq!(
        dx.coll_check_model_sphere(&model, ALL, on_wall)
            .unwrap()
            .len(),
        1
    );

    // 動かした位置が`f32`で表せないと、当たらない。戻せば当たる。
    let far = MatrixD::translation(v(1e300, 0.0, 0.0));
    dx.set_model_matrix(&model, Some(far)).unwrap();
    dx.refresh_model_coll_info(&model, ALL).unwrap();
    assert_eq!(dx.coll_check_model_line(&model, ALL, line).unwrap(), None);
    // 行列に非数があっても、変わらなければ作り直さない。
    dx.set_model_matrix(&model, Some(MatrixD::scaling(v(1e308, 1e308, 1e308))))
        .unwrap();
    let scale = Matrix::scaling(Vector::new(1e30, -1e30, 1.0));
    dx.set_model_frame_user_local_matrix(&model, 0, scale)
        .unwrap();
    let mesh = dx.model_reference_mesh(&model, ALL, mesh_options).unwrap();
    dx.refresh_model_reference_mesh(&model, ALL, mesh_options)
        .unwrap();
    let same = dx.model_reference_mesh(&model, ALL, mesh_options).unwrap();
    assert!(Rc::ptr_eq(&mesh, &same));
    dx.set_model_frame_user_local_matrix(&model, 0, Matrix::IDENTITY)
        .unwrap();
    dx.set_model_matrix(&model, None).unwrap();
    dx.refresh_model_coll_info(&model, ALL).unwrap();
    assert_eq!(hits(&dx, &model, ALL, 0.0).len(), 3);

    // メッシュのないモデル。
    let mut source = walls();
    source
        .frames
        .iter_mut()
        .for_each(|frame| frame.meshes.clear());
    let empty = load(&dx, source);
    assert_eq!(dx.model_triangle_list_num(&empty).unwrap(), 0);
    assert_eq!(dx.coll_check_model_line(&empty, ALL, line).unwrap(), None);
    let mesh = dx.model_reference_mesh(&empty, ALL, mesh_options).unwrap();
    assert_eq!((mesh.polygons().len(), mesh.min_position()), (0, None));

    dx.end().unwrap();
    let dx = init();
    let part = ALL;
    let mismatch = Some(Error::HandleOwnerMismatch);
    for error in [
        dx.setup_model_coll_info(&model, part).err(),
        dx.refresh_model_coll_info(&model, part).err(),
        dx.terminate_model_coll_info(&model, part).err(),
        dx.coll_check_model_line(&model, part, line).err(),
        dx.coll_check_model_line_dim(&model, part, line).err(),
        dx.coll_check_model_sphere(&model, part, sphere).err(),
        dx.coll_check_model_capsule(&model, part, capsule).err(),
        dx.coll_check_model_triangle(&model, part, triangle).err(),
        dx.refresh_model_reference_mesh(&model, part, mesh_options)
            .err(),
        dx.terminate_model_reference_mesh(&model, part, mesh_options)
            .err(),
        dx.model_reference_mesh(&model, part, mesh_options).err(),
        dx.model_triangle_list_num(&model).err(),
        dx.model_triangle_list_vertex_type(&model, 0).err(),
        dx.model_triangle_list_polygon_num(&model, 0).err(),
        dx.model_triangle_list_vertex_num(&model, 0).err(),
        dx.model_triangle_list_use_material(&model, 0).err(),
        dx.model_triangle_list_local_world_matrix_num(&model, 0)
            .err(),
        dx.model_triangle_list_local_world_matrix(&model, 0, 0)
            .err(),
        dx.model_triangle_list_polygon_vertex_position(&model, 0, 0)
            .err(),
    ] {
        assert_eq!(error, mismatch);
    }
    dx.end().unwrap();
}

#[test]
fn 当たり判定の直方体の辺を描く() {
    let _lock = common::lock();
    let dx = init();
    // 三角形が1つなら、直方体はその三角形を囲む。
    let points = [
        v(-10.03, -8.03, 20.0),
        v(9.97, 6.97, 40.0),
        v(3.0, 1.0, 30.0),
    ];
    let mut source = walls();
    source.frames[0].meshes = vec![polygon(0, &points)];
    source.frames[1].meshes = vec![polygon(0, &points.map(|point| point * 0.25))];
    let model = load(&dx, source);
    let render = |draw: &dyn Fn() -> Result<(), Error>| {
        clear(&dx, [90, 80, 70, 255]);
        draw().unwrap();
        screen(&dx)
    };
    let red = color([255, 0, 0, 255]);
    let boxes = || dx.draw_model_debug(&model, red, None, false, true);
    let nothing = render(&|| Ok(()));
    // まだ情報がなければ、作らずに、何も描かない。
    assert_eq!(render(&boxes).pixels, nothing.pixels);

    let draw_box = |center: VectorD, scale: f64| -> Result<(), Error> {
        let low = v(-10.03, -8.03, 20.0) * scale + center;
        let high = v(9.97, 6.97, 40.0) * scale + center;
        for (x, y) in [
            (low.x, low.y),
            (low.x, high.y),
            (high.x, low.y),
            (high.x, high.y),
        ] {
            dx.draw_line_3d(v(x, y, low.z), v(x, y, high.z), red)?;
        }
        for (x, z) in [
            (low.x, low.z),
            (low.x, high.z),
            (high.x, low.z),
            (high.x, high.z),
        ] {
            dx.draw_line_3d(v(x, low.y, z), v(x, high.y, z), red)?;
        }
        for (y, z) in [
            (low.y, low.z),
            (low.y, high.z),
            (high.y, low.z),
            (high.y, high.z),
        ] {
            dx.draw_line_3d(v(low.x, y, z), v(high.x, y, z), red)?;
        }
        Ok(())
    };
    // 辺が重ならないように、斜めから見る。
    dx.set_camera_position_and_target_up_vec_y(v(-30.0, 25.0, -20.0), v(0.0, 0.0, 30.0))
        .unwrap();
    dx.set_model_position(&model, v(2.0, 0.0, 0.0)).unwrap();
    dx.setup_model_coll_info(&model, ModelPart::Frame(0))
        .unwrap();
    let first = v(2.0, 0.0, 0.0);
    let expected = render(&|| draw_box(first, 1.0));
    let painted = (expected.pixels.iter().zip(&nothing.pixels))
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        (40..(WIDTH * HEIGHT) as usize / 2).contains(&painted),
        "{painted}"
    );
    assert_eq!(render(&boxes).pixels, expected.pixels);
    let no_boxes = || dx.draw_model_debug(&model, red, None, false, false);
    assert_eq!(render(&no_boxes).pixels, nothing.pixels);
    // 更新するまで、前の位置に描く。作ったすべての範囲を描く。
    dx.set_model_position(&model, v(-5.0, 3.0, 0.0)).unwrap();
    dx.setup_model_coll_info(&model, ModelPart::Mesh(1))
        .unwrap();
    let expected = render(&|| {
        draw_box(first, 1.0)?;
        draw_box(v(95.0, 3.0, 0.0), 0.25)
    });
    assert_eq!(render(&boxes).pixels, expected.pixels);
    dx.refresh_model_coll_info(&model, ModelPart::Frame(0))
        .unwrap();
    dx.terminate_model_coll_info(&model, ModelPart::Mesh(1))
        .unwrap();
    let expected = render(&|| draw_box(v(-5.0, 3.0, 0.0), 1.0));
    assert_eq!(render(&boxes).pixels, expected.pixels);
    dx.end().unwrap();
}
