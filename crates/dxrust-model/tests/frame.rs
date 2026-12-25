//! フレームの検索と、フレームが持つメッシュの情報の試験です。

use dxrust_core::math::{Matrix, Vector};
use dxrust_model::*;

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn frame(name: &str, parent: Option<usize>) -> SourceFrame {
    SourceFrame {
        name: name.to_owned(),
        parent,
        ..Default::default()
    }
}

fn build(frames: Vec<SourceFrame>, options: &LoadModelOptions) -> ModelData {
    let source = SourceModel {
        frames,
        materials: vec![Material::default(); 2],
        ..Default::default()
    };
    source.build(options).unwrap()
}

/// `(材質の番号, 位置の番号)`の面を持つメッシュ。
fn mesh(positions: &[Vector], faces: &[(usize, [usize; 3])]) -> SourceMesh {
    SourceMesh {
        positions: positions.iter().map(|&position| position.into()).collect(),
        faces: faces
            .iter()
            .map(|&(material, positions)| SourceFace {
                material,
                corners: positions
                    .iter()
                    .map(|&position| SourceCorner {
                        position,
                        ..Default::default()
                    })
                    .collect(),
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn 名前でフレームを探す() {
    let model = build(
        vec![
            frame("root", None),
            frame("arm", Some(0)),
            frame("hand", Some(1)),
            frame("Hand", Some(0)),
            frame("hand", None),
            frame("arm", Some(4)),
            frame("", Some(5)),
            frame("root", None),
        ],
        &LoadModelOptions::default(),
    );
    for (name, expected) in [
        ("root", Some(0)),
        ("arm", Some(1)),
        ("hand", Some(2)),
        ("Hand", Some(3)),
        ("", Some(6)),
        ("han", None),
        ("hands", None),
    ] {
        assert_eq!(model.search_frame(name), expected, "{name}");
    }
    for (parent, name, expected) in [
        // 直接の子でない子孫も探すが、自分とほかの枝は探さない。
        (Some(0), "hand", Some(2)),
        (Some(0), "Hand", Some(3)),
        (Some(0), "root", None),
        (Some(0), "", None),
        (Some(1), "Hand", None),
        (Some(2), "Hand", None),
        (Some(4), "arm", Some(5)),
        (Some(4), "", Some(6)),
        (Some(4), "root", None),
        (Some(7), "root", None),
        // 親がなければ、最上位のフレームだけを探す。
        (None, "root", Some(0)),
        (None, "hand", Some(4)),
        (None, "arm", None),
    ] {
        assert_eq!(
            model.search_frame_child(parent, name),
            expected,
            "{parent:?} {name}"
        );
    }
}

#[test]
fn フレームのメッシュの頂点と面を数える() {
    let positions = [
        f(1.0, 5.0, -2.0),
        f(3.0, -4.0, -7.0),
        f(2.0, 1.0, -3.0),
        // どの面も使わない。
        f(-100.0, 100.0, 100.0),
        f(8.0, 0.0, -5.0),
    ];
    let mut parent = frame("parent", None);
    // 材質ごとにメッシュが分かれる。
    parent.meshes = vec![mesh(
        &positions,
        &[(0, [0, 1, 2]), (0, [2, 1, 0]), (1, [0, 1, 4])],
    )];
    let mut child = frame("child", Some(0));
    child.meshes = vec![mesh(
        &[f(-9.0, 0.0, 0.0), f(-9.0, 1.0, 0.0), f(-8.0, 0.0, 0.0)],
        &[(0, [0, 1, 2])],
    )];
    let model = build(
        vec![parent, child, frame("empty", None)],
        &LoadModelOptions::default(),
    );
    assert_eq!(model.frames()[0].meshes, 0..2);
    let counts = |frame| {
        (
            model.frame_vertex_num(frame),
            model.frame_triangle_num(frame),
        )
    };
    // 法線は面ごとに作らないので、同じ位置の頂点は、メッシュの中で共有する。
    let vertices: Vec<_> = (model.meshes().iter())
        .map(|mesh| mesh.vertices.len())
        .collect();
    assert_eq!(counts(0), (vertices[0] + vertices[1], 3));
    assert_eq!(counts(1), (3, 1));
    assert_eq!(counts(2), (0, 0));
    assert_eq!(
        model.frame_bounds(0),
        Some((f(1.0, -4.0, -7.0), f(8.0, 5.0, -2.0)))
    );
    assert_eq!(
        model.frame_bounds(1),
        Some((f(-9.0, 0.0, 0.0), f(-8.0, 1.0, 0.0)))
    );
    assert_eq!(model.frame_bounds(2), None);

    let counts = |mesh| (model.mesh_vertex_num(mesh), model.mesh_triangle_num(mesh));
    assert_eq!(counts(0), (vertices[0], 2));
    assert_eq!(counts(1), (vertices[1], 1));
    assert_eq!(counts(2), (3, 1));
    // 0番と1番のメッシュが共有する、使わない方だけの頂点は含まない。
    assert_eq!(
        [0, 1, 2].map(|mesh| model.mesh_bounds(mesh)),
        [
            Some((f(1.0, -4.0, -7.0), f(3.0, 5.0, -2.0))),
            Some((f(1.0, -4.0, -7.0), f(8.0, 5.0, -2.0))),
            Some((f(-9.0, 0.0, 0.0), f(-8.0, 1.0, 0.0))),
        ]
    );
}

#[test]
fn 絶対値の大きい座標の範囲を求める() {
    let far = |sign: f32| {
        let mut frame = frame("", None);
        let positions = [2e8, 3e8, 4e8].map(|x| f(sign * x, sign * (6e8 - x), sign * f32::MAX));
        frame.meshes = vec![mesh(&positions, &[(0, [0, 1, 2])])];
        frame
    };
    let model = build(vec![far(1.0), far(-1.0)], &LoadModelOptions::default());
    assert_eq!(
        model.frame_bounds(0),
        Some((f(2e8, 2e8, f32::MAX), f(4e8, 4e8, f32::MAX)))
    );
    assert_eq!(
        model.frame_bounds(1),
        Some((f(-4e8, -4e8, -f32::MAX), f(-2e8, -2e8, -f32::MAX)))
    );
}

#[test]
fn 三角形のリストが共有する頂点はそれぞれで数える() {
    // 頂点`0`と`1`を、すべての面が使う。残りの頂点は、別々のボーンで動く。
    let bone_num = 40;
    let positions: Vec<_> = (0..bone_num)
        .map(|i| f(i as f32, (i * i) as f32, 0.0))
        .collect();
    let faces: Vec<_> = (2..bone_num).map(|i| (0, [0, 1, i])).collect();
    let mut mesh = mesh(&positions, &faces);
    mesh.normals = vec![f(0.0, 0.0, -1.0)];
    for (i, position) in mesh.positions.iter_mut().enumerate() {
        position.weights = vec![BoneWeight {
            bone: i,
            weight: 1.0,
        }];
    }
    mesh.bones = (0..bone_num)
        .map(|i| SkinBone {
            frame: 0,
            model_local_matrix: Matrix::translation(f(i as f32, 0.0, 0.0)),
        })
        .collect();
    let mut root = frame("root", None);
    root.meshes = vec![mesh];
    let options = LoadModelOptions {
        triangle_list_use_max_bone_num: 21,
        ..Default::default()
    };
    let model = build(vec![root], &options);
    // 1つのリストが使えるボーンは21個なので、頂点0と1のほかに19個ずつに分かれる。
    assert_eq!(model.triangle_lists().len(), 2);
    assert_eq!(model.meshes()[0].vertices.len(), bone_num);
    assert_eq!(model.frame_vertex_num(0), bone_num + 2);
    assert_eq!(model.frame_triangle_num(0), bone_num - 2);
    assert_eq!(model.mesh_vertex_num(0), bone_num + 2);
    assert_eq!(model.mesh_triangle_num(0), bone_num - 2);
    assert_eq!(model.mesh_bounds(0), model.frame_bounds(0));
    let last = (bone_num - 1) as f32;
    assert_eq!(
        model.frame_bounds(0),
        Some((f(0.0, 0.0, 0.0), f(last, last * last, 0.0)))
    );
}

#[test]
fn フレームを初めに表示するかを変える() {
    let mut hidden = frame("hidden", None);
    hidden.visible = false;
    let mut model = build(
        vec![frame("shown", None), hidden],
        &LoadModelOptions::default(),
    );
    let visible = |model: &ModelData| [0, 1].map(|frame| model.frames()[frame].visible);
    assert_eq!(visible(&model), [true, false]);
    model.set_frame_visible(1, true);
    assert_eq!(visible(&model), [true, true]);
    model.set_frame_visible(0, false);
    assert_eq!(visible(&model), [false, true]);
}

#[test]
fn 番号の表すメッシュの設定だけを変える() {
    let triangle = || {
        let positions = [f(0.0, 0.0, 0.0), f(1.0, 0.0, 0.0), f(0.0, 1.0, 0.0)];
        mesh(&positions, &[(0, [0, 1, 2]), (1, [0, 1, 2])])
    };
    let mut root = frame("root", None);
    root.meshes = vec![triangle()];
    let mut model = build(vec![root], &LoadModelOptions::default());
    let values = |model: &ModelData| {
        [0, 1].map(|mesh| {
            let mesh = &model.meshes()[mesh];
            (
                mesh.visible,
                mesh.back_culling,
                mesh.use_vertex_diffuse_color,
                mesh.use_vertex_specular_color,
            )
        })
    };
    let default = (true, MeshCulling::Left, false, false);
    assert_eq!(values(&model), [default; 2]);
    model.set_mesh_visible(1, false);
    assert_eq!(values(&model)[1], (false, MeshCulling::Left, false, false));
    model.set_mesh_back_culling(1, MeshCulling::Right);
    assert_eq!(values(&model)[1], (false, MeshCulling::Right, false, false));
    model.set_mesh_use_vertex_diffuse_color(1, true);
    assert_eq!(values(&model)[1], (false, MeshCulling::Right, true, false));
    model.set_mesh_use_vertex_specular_color(1, true);
    assert_eq!(values(&model)[1], (false, MeshCulling::Right, true, true));
    assert_eq!(values(&model)[0], default);
    model.set_mesh_visible(1, true);
    model.set_mesh_back_culling(1, MeshCulling::Left);
    model.set_mesh_use_vertex_diffuse_color(1, false);
    model.set_mesh_use_vertex_specular_color(1, false);
    assert_eq!(values(&model), [default; 2]);
}
