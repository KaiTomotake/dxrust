//! モデルを描くときの、行列、色の倍率、メッシュの順序の試験です。

use std::f64::consts::FRAC_PI_2;

use dxrust_core::{
    ColorF,
    ColorU8,
    math::{Matrix, MatrixD, RotationOrder, Vector, VectorD},
};
use dxrust_model::*;

fn v(x: f64, y: f64, z: f64) -> VectorD {
    VectorD::new(x, y, z)
}

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

#[track_caller]
fn assert_point(matrix: &MatrixD, point: VectorD, expected: VectorD) {
    let actual = point.transform(matrix);
    assert!(
        (actual - expected).size() < 1e-6,
        "{point:?}: {actual:?} {expected:?}"
    );
}

/// 初期状態の値だけを使った、メッシュごとの色の倍率など。
fn mesh_draw_materials(model: &ModelData, setting: &DrawMaterial) -> Vec<MeshDrawMaterial> {
    let meshes = vec![MeshDrawMaterial::default(); model.meshes().len()];
    let frame_material = |frame: usize| DrawMaterial::with_visible(model.frames()[frame].visible);
    model.mesh_draw_materials(setting, frame_material, &meshes)
}

/// `scale`のほかは初期状態の、メッシュの設定。
fn scaled(scale: DrawMaterial) -> MeshDrawMaterial {
    MeshDrawMaterial {
        scale,
        ..Default::default()
    }
}

/// `frames`のフレームに、材質の番号の一覧`meshes`のメッシュを1つずつ持たせたモデル。
fn model(frames: Vec<(SourceFrame, &[usize])>, materials: Vec<Material>) -> ModelData {
    let frames = frames
        .into_iter()
        .map(|(frame, meshes)| SourceFrame {
            meshes: vec![triangles(meshes)],
            ..frame
        })
        .collect();
    let source = SourceModel {
        frames,
        materials,
        textures: vec![texture(); 2],
        ..Default::default()
    };
    source.build(&LoadModelOptions::default()).unwrap()
}

fn triangles(materials: &[usize]) -> SourceMesh {
    let positions = [f(0.0, 0.0, 0.0), f(0.0, 1.0, 0.0), f(1.0, 0.0, 0.0)];
    let faces = materials
        .iter()
        .map(|&material| SourceFace {
            material,
            corners: (0..3)
                .map(|position| SourceCorner {
                    position,
                    ..Default::default()
                })
                .collect(),
        })
        .collect();
    SourceMesh {
        positions: positions.map(Into::into).to_vec(),
        // 材質の色と違う、不透明な白。
        vertex_colors: vec![ColorF::new(1.0, 1.0, 1.0, 1.0)],
        faces,
        ..Default::default()
    }
}

fn texture() -> Texture {
    Texture {
        name: String::new(),
        color_file_path: None,
        alpha_file_path: None,
        bump_image_next_pixel_length: None,
        address_mode_u: AddressMode::Wrap,
        address_mode_v: AddressMode::Wrap,
        filter_mode: FilterMode::Anisotropic,
        reverse: false,
        bmp32_all_zero_alpha_to_xrgb8: false,
        scale: [1.0; 2],
    }
}

fn frame(parent: Option<usize>) -> SourceFrame {
    SourceFrame {
        parent,
        ..Default::default()
    }
}

#[test]
fn 拡大と回転と平行移動の順に変換する() {
    let mut transform = ModelTransform::default();
    assert_eq!(transform.local_world_matrix(), MatrixD::IDENTITY);
    transform.position = v(10.0, 20.0, 30.0);
    transform.scale = v(2.0, 3.0, 4.0);
    // X軸を中心に90度回すとY軸がZ軸に、続けてZ軸を中心に90度回すとX軸がY軸に移る。
    transform.rotation = ModelRotation::Xyz(v(FRAC_PI_2, 0.0, FRAC_PI_2));
    let matrix = transform.local_world_matrix();
    assert_point(&matrix, v(1.0, 0.0, 0.0), v(10.0, 22.0, 30.0));
    assert_point(&matrix, v(0.0, 1.0, 0.0), v(10.0, 20.0, 33.0));
    assert_point(&matrix, v(0.0, 0.0, 1.0), v(14.0, 20.0, 30.0));
    // Y軸の回転は、X軸の回転の後。
    transform.rotation = ModelRotation::Xyz(v(FRAC_PI_2, FRAC_PI_2, 0.0));
    let matrix = transform.local_world_matrix();
    assert_point(&matrix, v(0.0, 1.0, 0.0), v(13.0, 20.0, 30.0));

    // 行列を設定すると、ほかの値を使わない。
    transform.matrix = Some(MatrixD::translation(v(1e9, 0.25, 0.0)));
    assert_point(
        &transform.local_world_matrix(),
        v(1.0, 0.0, 0.0),
        v(1e9 + 1.0, 0.25, 0.0),
    );
}

#[test]
fn 回転の行列の平行移動は使わない() {
    let rotation = MatrixD::rotation_z(FRAC_PI_2) * MatrixD::translation(v(5.0, 6.0, 7.0));
    let matrix = ModelRotation::Matrix(rotation).matrix();
    assert_point(&matrix, v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
}

#[test]
fn 軸の向きから回転を作る() {
    // Zを+X、Yを斜め上に向ける。YのうちZに垂直な成分だけが残る。
    let rotation = ModelRotation::from_zy_axis(v(5.0, 0.0, 0.0), v(3.0, 2.0, 0.0), 0.0).unwrap();
    let matrix = rotation.matrix();
    assert_point(&matrix, v(0.0, 0.0, 1.0), v(1.0, 0.0, 0.0));
    assert_point(&matrix, v(0.0, 1.0, 0.0), v(0.0, 1.0, 0.0));
    // 左手座標系のX軸は、Y軸とZ軸の外積。
    assert_point(&matrix, v(1.0, 0.0, 0.0), v(0.0, 0.0, -1.0));
    // ひねりは、向きを変える前にZ軸を中心に回す。
    let rotation = ModelRotation::from_zy_axis(v(5.0, 0.0, 0.0), v(3.0, 2.0, 0.0), FRAC_PI_2);
    let matrix = rotation.unwrap().matrix();
    assert_point(&matrix, v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
    assert_point(&matrix, v(0.0, 0.0, 1.0), v(1.0, 0.0, 0.0));

    let zero = v(0.0, 0.0, 0.0);
    let x = v(1.0, 0.0, 0.0);
    for (z_axis, y_axis) in [(zero, x), (x, zero), (x, x * -2.0)] {
        assert_eq!(ModelRotation::from_zy_axis(z_axis, y_axis, 0.0), None);
    }
}

#[test]
fn フレームの行列は拡大と3つの回転と平行移動の順に掛ける() {
    let right = std::f32::consts::FRAC_PI_2;
    let mut frame = Frame {
        translate: f(10.0, 0.0, 0.0),
        scale: f(2.0, 1.0, 1.0),
        rotate: f(right, right, 0.0),
        rotate_order: RotationOrder::Xyz,
        ..Default::default()
    };
    // X軸の回転でYがZに移り、Y軸の回転でZがXに移る。
    assert_point(&frame.local_matrix(), v(0.0, 1.0, 0.0), v(11.0, 0.0, 0.0));
    assert_point(&frame.local_matrix(), v(1.0, 0.0, 0.0), v(10.0, 0.0, -2.0));
    // 逆の順では、Y軸の回転で動かず、X軸の回転でZに移る。
    frame.rotate_order = RotationOrder::Yxz;
    assert_point(&frame.local_matrix(), v(0.0, 1.0, 0.0), v(10.0, 0.0, 1.0));

    frame.rotate = f(0.0, 0.0, 0.0);
    frame.pre_rotate = Some(f(0.0, 0.0, right));
    // 拡大の後に、XがYに移る。
    assert_point(&frame.local_matrix(), v(1.0, 0.0, 0.0), v(10.0, 2.0, 0.0));
    // 後の回転は逆向きで、打ち消し合う。
    frame.post_rotate = frame.pre_rotate;
    assert_point(&frame.local_matrix(), v(1.0, 0.0, 0.0), v(12.0, 0.0, 0.0));
    // 軸の順序も逆になる。
    let angles = f(0.3, -0.7, 1.1);
    frame.pre_rotate = Some(angles);
    frame.post_rotate = Some(angles);
    assert_point(&frame.local_matrix(), v(1.0, 2.0, 3.0), v(12.0, 2.0, 3.0));
    // 前の回転、回転、後の回転の順。Z軸で+90度回し、X軸で+90度回し、Z軸で-90度回す。
    frame.pre_rotate = Some(f(0.0, 0.0, right));
    frame.rotate = f(right, 0.0, 0.0);
    frame.post_rotate = Some(f(0.0, 0.0, right));
    // X→Y→Z→Z。
    assert_point(&frame.local_matrix(), v(0.5, 0.0, 0.0), v(10.0, 0.0, 1.0));
    // Y→-X→-X→Y。
    assert_point(&frame.local_matrix(), v(0.0, 1.0, 0.0), v(10.0, 1.0, 0.0));
}

/// 親の変換を無視するフレーム。
fn ignoring(parent: Option<usize>) -> SourceFrame {
    SourceFrame {
        ignore_parent_transform: true,
        ..frame(parent)
    }
}

#[test]
fn フレームの行列に親とモデルの行列を掛ける() {
    let translate = |parent, x, ignore_parent_transform| {
        let frame = SourceFrame {
            translate: f(x, 0.0, 0.0),
            ignore_parent_transform,
            ..frame(parent)
        };
        (frame, [].as_slice())
    };
    let model = model(
        vec![
            translate(None, 1.0, false),
            translate(Some(0), 2.0, false),
            translate(Some(1), 4.0, false),
            translate(Some(0), 8.0, true),
            translate(Some(3), 16.0, false),
            translate(None, 32.0, false),
        ],
        Vec::new(),
    );
    let locals: Vec<_> = model.frames().iter().map(Frame::local_matrix).collect();
    let scale = MatrixD::scaling(v(2.0, 1.0, 1.0));
    let transform = scale * MatrixD::translation(v(1e9, 0.0, 0.0));
    let local = |index: usize| FrameMatrix::Local(locals[index]);
    let matrices = model.frame_matrices(local, &transform);
    for (index, matrix) in matrices.iter().enumerate() {
        assert_eq!(
            model.frame_local_world_matrix(index, local, &transform),
            *matrix
        );
    }
    let actual: Vec<_> = matrices.iter().map(|matrix| matrix.m[3][0] - 1e9).collect();
    assert_eq!(actual, [2.0, 6.0, 14.0, 16.0, 48.0, 64.0]);

    let bone = SkinBone {
        frame: 1,
        model_local_matrix: Matrix::translation(f(-3.0, 5.0, 0.0)),
    };
    // ボーンの座標にしてから、ボーンのフレームの行列で変換する。
    assert_point(
        &bone.matrix(&matrices),
        v(4.0, 0.0, 0.0),
        v(1e9 + 8.0, 5.0, 0.0),
    );

    // ワールド座標への行列を決めたフレームは、親とモデルの行列を使わず、子はその行列を使う。
    let world = MatrixD::translation(v(100.0, 0.0, 0.0));
    let frame_matrix = |index: usize| match index {
        1 | 3 => FrameMatrix::LocalWorld(world),
        index => local(index),
    };
    let matrices = model.frame_matrices(frame_matrix, &transform);
    let actual: Vec<_> = matrices.iter().map(|matrix| matrix.m[3][0]).collect();
    assert_eq!(actual, [1e9 + 2.0, 100.0, 104.0, 100.0, 116.0, 1e9 + 64.0]);
    for (index, matrix) in matrices.iter().enumerate() {
        assert_eq!(
            model.frame_local_world_matrix(index, frame_matrix, &transform),
            *matrix
        );
    }
}

#[test]
fn 一つのフレームの行列は丸めの誤差も全体と同じになる() {
    let model = model(
        (0..6_usize)
            .map(|index| (frame(index.checked_sub(1)), [].as_slice()))
            .collect(),
        Vec::new(),
    );
    let local = |index: usize| {
        let x = 0.1 * (index + 1) as f64;
        let rotation = MatrixD::rotation_x(x) * MatrixD::rotation_z(0.7 - x);
        FrameMatrix::Local(rotation * MatrixD::translation(v(x, 0.3, -1.1)))
    };
    let transform = MatrixD::rotation_y(0.3) * MatrixD::translation(v(1e3 / 3.0, 0.1, 0.7));
    let matrices = model.frame_matrices(local, &transform);
    for (index, matrix) in matrices.iter().enumerate() {
        let actual = model.frame_local_world_matrix(index, local, &transform);
        assert_eq!(actual, *matrix, "{index}");
    }
}

fn color(value: f32) -> ColorF {
    ColorF::new(value, value * 2.0, value * 4.0, value * 8.0)
}

#[test]
fn 色の倍率と不透明度を親と子で掛ける() {
    let parent = DrawMaterial {
        visible: true,
        diffuse_scale: color(2.0),
        specular_scale: color(3.0),
        emissive_scale: color(5.0),
        ambient_scale: color(7.0),
        opacity_rate: 0.5,
    };
    let child = DrawMaterial {
        visible: false,
        diffuse_scale: color(1.0),
        specular_scale: color(0.5),
        emissive_scale: color(0.25),
        ambient_scale: color(0.125),
        opacity_rate: 0.25,
    };
    let square = |value| ColorF::new(value, value * 4.0, value * 16.0, value * 64.0);
    assert_eq!(
        parent.combine(&child),
        DrawMaterial {
            visible: false,
            diffuse_scale: square(2.0),
            specular_scale: square(1.5),
            emissive_scale: square(1.25),
            ambient_scale: square(0.875),
            opacity_rate: 0.125,
        }
    );
    assert_eq!(parent.combine(&DrawMaterial::default()), parent);
    assert_eq!(DrawMaterial::default().combine(&parent), parent);
}

#[test]
fn 親が非表示なら子のメッシュも非表示になる() {
    let hidden = |parent| SourceFrame {
        visible: false,
        ..frame(parent)
    };
    let model = model(
        vec![
            (frame(None), &[0, 1]),
            (hidden(Some(0)), &[0]),
            // 行列では親を使わなくても、表示は親に従う。
            (ignoring(Some(1)), &[0]),
            (frame(Some(0)), &[0]),
        ],
        vec![Material::default(); 2],
    );
    let mut setting = DrawMaterial {
        diffuse_scale: color(0.5),
        ..Default::default()
    };
    let materials = mesh_draw_materials(&model, &setting);
    let visible: Vec<_> = materials.iter().map(|m| m.scale.visible).collect();
    assert_eq!(visible, [true, true, false, false, true]);
    assert!(
        materials
            .iter()
            .all(|material| material.scale.diffuse_scale == color(0.5))
    );
    assert_eq!(
        model.draw_order(
            None,
            model.materials(),
            &materials,
            SemiTransDrawMode::Always,
            |_| false
        ),
        [0, 1, 4]
    );
    setting.visible = false;
    let materials = mesh_draw_materials(&model, &setting);
    assert!(materials.iter().all(|material| !material.scale.visible));
}

#[test]
fn 色の倍率などをモデルと祖先のフレームのすべてで掛ける() {
    let model = model(
        vec![
            (frame(None), &[0]),
            (frame(Some(0)), &[0]),
            // 行列では親を使わなくても、色は親に従う。
            (ignoring(Some(1)), &[0]),
            (frame(Some(0)), &[0]),
            (frame(None), &[0]),
        ],
        vec![Material::default()],
    );
    let setting = |rate| DrawMaterial {
        diffuse_scale: color(rate),
        opacity_rate: rate,
        ..Default::default()
    };
    // 順に、モデルの0.5と、フレームごとの値。
    let rates = [0.5, 0.25, 0.125, 0.75, 1.0];
    let frame_material = |frame: usize| DrawMaterial {
        visible: frame != 1,
        ..setting(rates[frame])
    };
    let expected = [
        0.5 * 0.5,
        0.5 * 0.5 * 0.25,
        0.5 * 0.5 * 0.25 * 0.125,
        0.5 * 0.5 * 0.75,
        0.5,
    ];
    let check = |meshes: &[MeshDrawMaterial], expected: [f32; 5], expected_visible: [bool; 5]| {
        let materials = model.mesh_draw_materials(&setting(0.5), frame_material, meshes);
        let opacity: Vec<_> = materials.iter().map(|m| m.scale.opacity_rate).collect();
        assert_eq!(opacity, expected);
        let red: Vec<_> = materials.iter().map(|m| m.scale.diffuse_scale.r).collect();
        assert_eq!(red, expected);
        let visible: Vec<_> = materials.iter().map(|m| m.scale.visible).collect();
        assert_eq!(visible, expected_visible);
        materials
    };
    let mut meshes = vec![MeshDrawMaterial::default(); 5];
    check(&meshes, expected, [true, false, false, true, true]);

    // メッシュの値は、そのメッシュだけに掛ける。合成の設定は、そのまま返す。
    meshes[0].scale = setting(0.75);
    meshes[3].scale.visible = false;
    meshes[3].draw_blend_mode = Some(DrawBlendMode::Add);
    meshes[4].draw_blend_param = Some(7);
    let mut scaled = expected;
    scaled[0] *= 0.75;
    let materials = check(&meshes, scaled, [true, false, false, false, true]);
    let blends: Vec<_> = (materials.iter())
        .map(|m| (m.draw_blend_mode, m.draw_blend_param))
        .collect();
    let expected = [
        (None, None),
        (None, None),
        (None, None),
        (Some(DrawBlendMode::Add), None),
        (None, Some(7)),
    ];
    assert_eq!(blends, expected);
}

#[test]
fn 掛け合わせた色の倍率を範囲に収める() {
    let last = 9;
    let model = model(
        (0..=last)
            .map(|index: usize| (frame(index.checked_sub(1)), &[0][..]))
            .collect(),
        vec![Material::default()],
    );
    let limit = 1e6;
    // 上限の値を、`f32`の範囲を超える数だけ重ねてから、0を掛ける。
    let setting = |g| {
        let scale = ColorF::new(-limit, g, limit, -limit);
        DrawMaterial {
            diffuse_scale: scale,
            specular_scale: scale,
            emissive_scale: scale,
            ambient_scale: scale,
            ..Default::default()
        }
    };
    let frame_material = |frame| setting(if frame == last { 0.0 } else { limit });
    let mut meshes = vec![MeshDrawMaterial::default(); last + 1];
    // メッシュの値を掛けた結果も、範囲に収める。
    meshes[7].scale = setting(limit);
    let materials = model.mesh_draw_materials(&DrawMaterial::default(), frame_material, &meshes);
    let check = |index: usize, expected| {
        let m = &materials[index].scale;
        for scale in [
            m.diffuse_scale,
            m.specular_scale,
            m.emissive_scale,
            m.ambient_scale,
        ] {
            assert_eq!(scale, expected, "{index}");
        }
    };
    check(0, ColorF::new(-limit, limit, limit, -limit));
    check(1, ColorF::new(limit, limit, limit, limit));
    check(7, ColorF::new(-limit, limit, limit, -limit));
    check(8, ColorF::new(-limit, limit, limit, -limit));
    check(9, ColorF::new(limit, 0.0, limit, limit));
}

fn textured(texture: Option<usize>) -> Material {
    let layer = |texture| MaterialLayer {
        texture,
        blend_type: LayerBlendType::Translucent,
    };
    Material {
        // 2枚目は判定に使わない。
        diffuse_layers: vec![layer(texture), layer(Some(1))],
        ..Default::default()
    }
}

#[test]
fn 半透明かを材質と色の倍率から決める() {
    let alpha = |a| Material {
        diffuse: ColorF::new(1.0, 1.0, 1.0, a),
        ..Default::default()
    };
    let materials = vec![
        Material::default(),
        alpha(0.5),
        // 1より大きくても、1でなければ半透明とみなす。
        alpha(1.5),
        Material {
            draw_blend_mode: DrawBlendMode::Add,
            ..Default::default()
        },
        Material {
            draw_blend_param: 254,
            ..Default::default()
        },
        textured(Some(0)),
        textured(Some(1)),
        textured(None),
        Material {
            // 不透明度のほかは関係しない。
            diffuse: ColorF::new(0.5, 0.5, 0.5, 1.0),
            specular: ColorF::new(0.5, 0.5, 0.5, 0.5),
            ..Default::default()
        },
    ];
    let mut model = model(vec![(frame(None), &[0, 1, 2, 3, 4, 5, 6, 7, 8])], materials);
    let states = |model: &ModelData, setting: DrawMaterial| -> Vec<_> {
        let setting = scaled(setting);
        (0..model.meshes().len())
            .filter(|&mesh| {
                let materials = model.materials();
                model.mesh_semi_trans_state(mesh, materials, &setting, |texture| texture == 1)
            })
            .collect()
    };
    let default = DrawMaterial::default();
    assert_eq!(states(&model, default), [1, 2, 3, 4, 6]);
    let all: Vec<_> = (0..9).collect();
    let opacity = DrawMaterial {
        opacity_rate: 0.99,
        ..default
    };
    assert_eq!(states(&model, opacity), all);
    let scale = DrawMaterial {
        diffuse_scale: ColorF::new(1.0, 1.0, 1.0, 0.99),
        ..default
    };
    assert_eq!(states(&model, scale), all);
    let color_only = DrawMaterial {
        diffuse_scale: ColorF::new(0.0, 0.0, 0.0, 1.0),
        specular_scale: color(0.0),
        ..default
    };
    assert_eq!(states(&model, color_only), [1, 2, 3, 4, 6]);

    // 頂点の色を使うメッシュでは、材質の色と倍率の代わりに、頂点のアルファで決まる。
    model.set_use_vertex_diffuse_color(true);
    assert!(
        model
            .meshes()
            .iter()
            .all(|mesh| mesh.use_vertex_diffuse_color)
    );
    assert_eq!(states(&model, scale), [3, 4, 6]);
    let materials = model.materials().to_vec();
    model.refresh_vertex_colors_from_material(&materials);
    // 1.5は255になるので、不透明とみなす。
    assert_eq!(states(&model, scale), [1, 3, 4, 6]);
    let vertex = model.meshes()[8].vertices[0];
    assert_eq!(vertex.diffuse, ColorU8::new(127, 127, 127, 255));
    assert_eq!(vertex.specular, ColorU8::new(127, 127, 127, 127));
    model.set_use_vertex_diffuse_color(false);
    assert_eq!(states(&model, scale), all);
    model.set_use_vertex_specular_color(true);
    assert!(
        model
            .meshes()
            .iter()
            .all(|mesh| mesh.use_vertex_specular_color)
    );
}

#[test]
fn 不透明と後から半透明と元から半透明の順に描く() {
    let materials = vec![textured(Some(1)), Material::default(), textured(Some(0))];
    let frames = |materials| {
        model(
            vec![(frame(None), &[0, 1, 2]), (frame(None), &[2, 0, 1])],
            materials,
        )
    };
    use SemiTransDrawMode::{Always, NotSemiTransOnly, SemiTransOnly};
    let order = |model: &ModelData, frame, setting: &DrawMaterial, mode| {
        let materials = mesh_draw_materials(model, setting);
        model.draw_order(frame, model.materials(), &materials, mode, |texture| {
            texture == 1
        })
    };
    let model = frames(materials.clone());
    let default = DrawMaterial::default();
    assert_eq!(order(&model, None, &default, Always), [1, 2, 3, 5, 0, 4]);
    assert_eq!(order(&model, None, &default, SemiTransOnly), [0, 4]);
    assert_eq!(
        order(&model, None, &default, NotSemiTransOnly),
        [1, 2, 3, 5]
    );
    assert_eq!(order(&model, Some(1), &default, Always), [3, 5, 4]);
    assert_eq!(order(&model, Some(1), &default, SemiTransOnly), [4]);
    // 渡した材質で、半透明かを決める。
    let changed = vec![Material::default(), textured(Some(1)), Material::default()];
    let setting = mesh_draw_materials(&model, &default);
    let order_of = model.draw_order(None, &changed, &setting, Always, |texture| texture == 1);
    assert_eq!(order_of, [0, 2, 3, 4, 1, 5]);
    // 全体を半透明にすると、元から不透明なものを先に描く。
    let opacity = DrawMaterial {
        opacity_rate: 0.5,
        ..default
    };
    assert_eq!(order(&model, None, &opacity, Always), [1, 2, 3, 5, 0, 4]);
    assert_eq!(
        order(&model, None, &opacity, SemiTransOnly),
        [1, 2, 3, 5, 0, 4]
    );
    assert!(order(&model, None, &opacity, NotSemiTransOnly).is_empty());

    let source = SourceModel {
        frames: vec![
            SourceFrame {
                meshes: vec![triangles(&[2, 0, 1])],
                ..frame(None)
            },
            SourceFrame {
                meshes: vec![triangles(&[1, 0, 2])],
                ..frame(None)
            },
        ],
        materials,
        textures: vec![texture(); 2],
        material_number_order_draw: true,
        ..Default::default()
    };
    let model = source.build(&LoadModelOptions::default()).unwrap();
    // 材質の番号の順に描く設定では、半透明かによらず、材質の番号の順に並べる。
    assert_eq!(order(&model, None, &default, Always), [1, 4, 2, 3, 0, 5]);
    assert_eq!(
        order(&model, None, &default, NotSemiTransOnly),
        [1, 4, 2, 3, 0, 5]
    );
    assert!(order(&model, None, &default, SemiTransOnly).is_empty());
    // フレームの描画には、この設定を使わない。
    assert_eq!(order(&model, Some(0), &default, Always), [0, 2, 1]);
}

#[test]
fn 材質とテクスチャだけを替える() {
    let materials = vec![textured(Some(1)), Material::default()];
    let model = model(vec![(frame(None), &[0, 1])], materials);
    let new_materials = vec![textured(Some(2)), textured(None)];
    let new_textures = vec![texture(); 3];
    let changed = model
        .with_materials(new_materials.clone(), new_textures.clone())
        .unwrap();
    assert_eq!(changed.materials(), new_materials);
    assert_eq!(changed.textures(), new_textures);
    assert_eq!(changed.meshes(), model.meshes());
    assert_eq!(changed.frames(), model.frames());
    assert_eq!(model.materials()[0], textured(Some(1)));

    let is_invalid = |materials, textures| {
        let result = model.with_materials(materials, textures);
        matches!(result, Err(ModelError::InvalidSource { .. }))
    };
    // 材質の数。
    assert!(is_invalid(vec![Material::default()], vec![texture()]));
    assert!(is_invalid(vec![Material::default(); 3], vec![texture()]));
    // 使うテクスチャの番号。
    assert!(is_invalid(new_materials.clone(), vec![texture(); 2]));
    assert!(is_invalid(vec![textured(Some(3)); 2], new_textures.clone()));
    // マップの枚数。
    let layered = |num| {
        let material = Material {
            normal_layers: vec![
                MaterialLayer {
                    texture: Some(0),
                    blend_type: LayerBlendType::Translucent,
                };
                num
            ],
            ..Default::default()
        };
        vec![Material::default(), material]
    };
    assert!(is_invalid(
        layered(MATERIAL_LAYER_MAX_NUM + 1),
        new_textures.clone()
    ));
    assert!(
        model
            .with_materials(layered(MATERIAL_LAYER_MAX_NUM), new_textures)
            .is_ok()
    );
}

#[test]
fn メッシュの合成の設定を材質の設定の代わりに使う() {
    let add = Material {
        draw_blend_mode: DrawBlendMode::Add,
        ..Default::default()
    };
    let faint = Material {
        draw_blend_param: 100,
        ..Default::default()
    };
    let both = Material {
        draw_blend_mode: DrawBlendMode::Sub,
        draw_blend_param: 200,
        ..Default::default()
    };
    let model = model(
        vec![(frame(None), &[0, 1, 2, 3])],
        vec![Material::default(), add, faint, both],
    );
    let setting = |draw_blend_mode, draw_blend_param| MeshDrawMaterial {
        draw_blend_mode,
        draw_blend_param,
        ..Default::default()
    };
    let states = |setting: MeshDrawMaterial| {
        [0, 1, 2, 3]
            .map(|mesh| model.mesh_semi_trans_state(mesh, model.materials(), &setting, |_| false))
    };
    use DrawBlendMode::{Add, Alpha, NoBlend, Sub};
    // 片方だけを設定すると、もう片方は材質のものを使う。
    for (mode, param, expected) in [
        (None, None, [false, true, true, true]),
        (Some(Alpha), None, [false, false, true, true]),
        (None, Some(255), [false, true, false, true]),
        (Some(Alpha), Some(255), [false; 4]),
        (Some(NoBlend), None, [true; 4]),
        (None, Some(254), [true; 4]),
        (None, Some(0), [true; 4]),
    ] {
        assert_eq!(states(setting(mode, param)), expected, "{mode:?} {param:?}");
    }
    let material = &model.materials()[3];
    for (mode, param, expected) in [
        (None, None, (Sub, 200)),
        (Some(Add), None, (Add, 200)),
        (None, Some(0), (Sub, 0)),
        (Some(Alpha), Some(255), (Alpha, 255)),
    ] {
        let setting = setting(mode, param);
        let actual = (setting.blend_mode(material), setting.blend_param(material));
        assert_eq!(actual, expected);
    }
}

#[test]
fn メッシュの設定で半透明にしたものは元から半透明のものより先に描く() {
    let glass = Material {
        diffuse: ColorF::new(1.0, 1.0, 1.0, 0.5),
        ..Default::default()
    };
    let add = Material {
        draw_blend_mode: DrawBlendMode::Add,
        ..Default::default()
    };
    let model = model(
        vec![(frame(None), &[0, 1, 2]), (frame(None), &[1, 2])],
        vec![glass, Material::default(), add],
    );
    let order = |change: &dyn Fn(&mut [MeshDrawMaterial])| {
        let mut meshes = vec![MeshDrawMaterial::default(); 5];
        change(&mut meshes);
        let default = DrawMaterial::default();
        let settings = model.mesh_draw_materials(&default, |_| default, &meshes);
        let materials = model.materials();
        model.draw_order(
            None,
            materials,
            &settings,
            SemiTransDrawMode::Always,
            |_| false,
        )
    };
    assert_eq!(order(&|_| {}), [1, 3, 0, 2, 4]);
    assert_eq!(
        order(&|meshes| meshes[1].draw_blend_mode = Some(DrawBlendMode::Add)),
        [3, 1, 0, 2, 4]
    );
    assert_eq!(
        order(&|meshes| meshes[1].draw_blend_param = Some(254)),
        [3, 1, 0, 2, 4]
    );
    assert_eq!(
        order(&|meshes| meshes[1].scale.opacity_rate = 0.5),
        [3, 1, 0, 2, 4]
    );
    // 不透明にしたものは、不透明なものとして描く。
    assert_eq!(
        order(&|meshes| meshes[2].draw_blend_mode = Some(DrawBlendMode::Alpha)),
        [1, 2, 3, 0, 4]
    );
    assert_eq!(
        order(&|meshes| meshes[3].scale.visible = false),
        [1, 0, 2, 4]
    );

    // 元から半透明かは、読み込んだときではなく、現在の材質で決める。
    let mut materials = model.materials().to_vec();
    materials[1].draw_blend_param = 128;
    materials[2].draw_blend_mode = DrawBlendMode::Alpha;
    let mut meshes = vec![MeshDrawMaterial::default(); 5];
    meshes[2].draw_blend_param = Some(128);
    let default = DrawMaterial::default();
    let settings = model.mesh_draw_materials(&default, |_| default, &meshes);
    let mode = SemiTransDrawMode::Always;
    let order = model.draw_order(None, &materials, &settings, mode, |_| false);
    assert_eq!(order, [4, 2, 0, 1, 3]);
}
