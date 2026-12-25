//! モデルの読み込み、複製、物理演算の、非同期の処理の試験。
//!
//! 別のスレッドで行わない関数と、同じ結果になることを確かめる。その関数の正しさは、分野ごとの試験で確かめている。

#![cfg(windows)]

mod common;
#[path = "../../dxrust-model/tests/common/mmd.rs"]
mod mmd;

use std::{
    path::Path,
    sync::{Arc, Mutex},
    thread,
};

use common::{
    TempDir,
    async_load::{Gate, Hold, failed, finish, process_until, result},
    graph::{Rgba, base_image},
    model::{f, layer, polygon, source, texture, textured_polygon},
    scene::{builder, v},
};
use dxrust::{
    BaseImage,
    ColorData,
    CoreError,
    Dx,
    Error,
    HandleType,
    LoadModelOptions,
    Model,
    UsePhysicsMode,
    Vector,
    VectorD,
    testing::{model_data, model_textures, read_back_graph_surface},
};
use dxrust_model::{
    Material,
    ModelData,
    Physics,
    RigidBody,
    RigidBodyShape,
    RigidBodyType,
    SourceFrame,
    SourceModel,
    save_mv1,
    save_x,
};
use mmd::{NO_PARENT, Pmd, PmdBody, PmdBone, PmdEnd, Vmd, VmdBone};

const IMAGE: [Rgba; 8] = [
    [1, 20, 30, 255],
    [200, 20, 30, 255],
    [40, 50, 60, 255],
    [70, 80, 90, 255],
    [0, 0, 255, 255],
    [0, 255, 0, 255],
    [255, 0, 0, 255],
    [9, 9, 9, 255],
];

fn file(source: SourceModel) -> Vec<u8> {
    let model = source.build(&LoadModelOptions::default()).unwrap();
    save_mv1(&model, None, &Default::default()).unwrap()
}

/// 画像を1つと、同じ画像を使うテクスチャを2つ持つモデル。
fn textured() -> SourceModel {
    let points = [
        (v(0.0, 0.0, 5.0), [0.0, 0.0]),
        (v(3.0, 0.0, 5.0), [1.0, 0.0]),
        (v(0.0, -3.0, 5.0), [0.0, 1.0]),
    ];
    let mut model = source(
        vec![textured_polygon(0, &points)],
        vec![Material {
            diffuse_layers: vec![layer(0)],
            ..Default::default()
        }],
    );
    model.textures = vec![texture("a.png"), texture("a.png")];
    model
}

fn save_image(dx: &Dx, dir: &TempDir, name: &str) -> Vec<u8> {
    let path = dir.0.join(name);
    let image = base_image(ColorData::XRGB8, 4, &IMAGE);
    dx.save_base_image_to_png(&path, &image, 6).unwrap();
    std::fs::read(path).unwrap()
}

/// モデルのデータと、テクスチャのすべてのミップマップの内容。
fn state(dx: &Dx, model: &Model) -> (ModelData, Vec<Option<Vec<String>>>) {
    let debug = |image: BaseImage| format!("{image:?}");
    let textures = model_textures(dx, model).unwrap();
    let textures = textures.into_iter().map(|graph| {
        graph.map(|graph| {
            let count = dx.graph_mipmap_count(&graph).unwrap();
            (0..count)
                .map(|mip_map| debug(read_back_graph_surface(dx, &graph, 0, mip_map).unwrap()))
                .collect()
        })
    });
    (model_data(dx, model).unwrap(), textures.collect())
}

#[track_caller]
fn assert_same(dx: &Dx, actual: &Model, expected: &Model) {
    assert!(state(dx, actual) == state(dx, expected));
}

#[test]
fn モデルを読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = builder().init().unwrap();
    let load = dx.async_load();
    let image = save_image(&dx, &dir, "a.png");
    let mv1 = file(textured());
    let path = dir.write("m.mv1", &mv1);
    let expected = dx.load_model(&path).unwrap();
    // 比べる内容が空ではない。
    let textures = state(&dx, &expected).1;
    assert_eq!(textures.len(), 2);
    assert_eq!(textures[0].as_ref().unwrap().len(), 3);

    let gate = Gate::install(&dx, &[]);
    let actual = finish(&dx, load.load_model(&path)).unwrap();
    // モデルと画像のファイルは、どちらも別のスレッドで読む。
    assert!(gate.opened().len() >= 2);
    assert!(!gate.threads().contains(&thread::current().id()));
    dx.change_stream_function(None);
    assert_same(&dx, &actual, &expected);

    for options in [
        LoadModelOptions {
            texture_load: false,
            ..Default::default()
        },
        LoadModelOptions {
            use_pack_draw: true,
            ..Default::default()
        },
    ] {
        let expected = dx.load_model_with_options(&path, &options).unwrap();
        let task = load.load_model_with_options(&path, &options);
        assert_same(&dx, &finish(&dx, task).unwrap(), &expected);

        let read = |name: &Path| (name == Path::new("a.png")).then(|| image.clone());
        let expected = dx.load_model_from_mem(&mv1, read, &options).unwrap();
        let threads = Arc::new(Mutex::new(Vec::new()));
        let read = {
            let (threads, image) = (Arc::clone(&threads), image.clone());
            move |name: &Path| {
                threads.lock().unwrap().push(thread::current().id());
                (name == Path::new("a.png")).then(|| image.clone())
            }
        };
        let task = load.load_model_from_mem(&mv1[..], read, &options);
        assert_same(&dx, &finish(&dx, task).unwrap(), &expected);
        let threads = threads.lock().unwrap();
        assert_eq!(threads.is_empty(), !options.texture_load);
        assert!(!threads.contains(&thread::current().id()));
    }

    let x = save_x(
        &model_data(&dx, &expected).unwrap(),
        None,
        &Default::default(),
    )
    .unwrap();
    let mqo = r#"Metasequoia Document
        Format Text Ver 1.0
        Material 1 { "m" tex("a.png") }
        Object "o" { vertex 3 { 0 0 0  0 1 0  1 0 0 } face 1 { 3 V(0 1 2) M(0) } }
        Eof"#;
    for (name, content) in [("m.x", x), ("m.mqo", mqo.into())] {
        let path = dir.write(name, content);
        let expected = dx.load_model(&path).unwrap();
        assert!(state(&dx, &expected).1.iter().any(Option::is_some));
        let actual = finish(&dx, load.load_model(&path)).unwrap();
        assert_same(&dx, &actual, &expected);
    }

    let expected = dx.load_model_texture(dir.0.join("a.png")).unwrap();
    let actual = finish(&dx, load.load_model_texture(dir.0.join("a.png"))).unwrap();
    assert_eq!(dx.graph_mipmap_count(&actual), Ok(3));
    for mip_map in 0..3 {
        let image = |graph| read_back_graph_surface(&dx, graph, 0, mip_map).unwrap();
        assert_eq!(
            format!("{:?}", image(&actual)),
            format!("{:?}", image(&expected))
        );
    }
}

/// 読み込みを始めた後、ファイルを開く前にフォルダーを変えても、始めたときのフォルダーの画像を読む。
#[test]
fn 始めたときのフォルダーの画像を貼る() {
    let _lock = common::lock();
    let (dir, other) = (TempDir::new(), TempDir::new());
    let dx = builder().init().unwrap();
    save_image(&dx, &dir, "a.png");
    dir.write("m.mv1", file(textured()));
    let _restore = common::RestoreDir::change(&dir.0);
    let expected = dx.load_model("m.mv1").unwrap();
    let expected_texture = dx.load_model_texture("a.png").unwrap();
    let hold = Hold::start(&dx);
    let model = dx.async_load().load_model("m.mv1");
    let texture = dx.async_load().load_model_texture("a.png");
    std::env::set_current_dir(&other.0).unwrap();
    hold.release(&dx);
    assert_same(&dx, &result(&dx, model).unwrap(), &expected);
    let texture = result(&dx, texture).unwrap();
    let image = |graph| format!("{:?}", read_back_graph_surface(&dx, graph, 0, 0).unwrap());
    assert_eq!(image(&texture), image(&expected_texture));
    assert_eq!(
        dx.graph_file_path(&texture),
        dx.graph_file_path(&expected_texture)
    );
}

#[test]
fn 読めないモデルはエラーになる() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = builder().init().unwrap();
    let load = dx.async_load();
    let options = LoadModelOptions::default();
    let broken = dir.write("broken.mv1", b"broken");
    for path in [broken, dir.0.join("none.mv1")] {
        let path = dx.convert_full_path(path, None).unwrap();
        let expected = dx.load_model(&path).map(drop);
        assert!(expected.is_err());
        assert_eq!(finish(&dx, load.load_model(&path)).map(drop), expected);
        let expected = dx.load_model_texture(&path).map(drop);
        assert!(expected.is_err());
        let task = load.load_model_texture(&path);
        assert_eq!(finish(&dx, task).map(drop), expected);
    }
    let expected = dx
        .load_model_from_mem(b"broken", |_| None, &options)
        .map(drop);
    let task = load.load_model_from_mem(b"broken", |_| None, &options);
    assert_eq!(finish(&dx, task).map(drop), expected);
    // 設定の間違いは、読む前に分かる。
    let options = LoadModelOptions {
        physics_world_gravity: f32::NAN,
        ..Default::default()
    };
    let expected = dx
        .load_model_from_mem(b"broken", |_| None, &options)
        .map(drop)
        .unwrap_err();
    assert!(matches!(
        expected,
        Error::Core(CoreError::InvalidArgument { .. })
    ));
    let task = load.load_model_from_mem(b"broken", |_| None, &options);
    assert_eq!(failed(&dx, task), expected);
    assert_eq!(dx.handle_num(HandleType::Model), 0);
    assert_eq!(dx.handle_num(HandleType::Graph), 0);
}

/// 画像がないことは、呼んだスレッドで読むときと同じように、ログに1回だけ記録する。
#[test]
fn 画像がないことをログに記録する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = builder()
        .out_application_log_valid_flag(true)
        .application_log_save_directory(&dir.0)
        .init()
        .unwrap();
    let path = dir.write("m.mv1", file(textured()));
    let log = || {
        let text = std::fs::read(dir.0.join("Log.txt")).unwrap();
        let text = String::from_utf8_lossy(&text).into_owned();
        text.matches("画像`a.png`がないため").count()
    };
    dx.load_model(&path).unwrap();
    let count = log();
    assert!(count > 0);
    let load = dx.async_load();
    finish(&dx, load.load_model(&path)).unwrap();
    assert_eq!(log(), count * 2);
}

#[test]
fn デバイスを失ってもテクスチャを戻す() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = builder().init().unwrap();
    let load = dx.async_load();
    save_image(&dx, &dir, "a.png");
    let path = dir.write("m.mv1", file(textured()));
    let model = finish(&dx, load.load_model(&path)).unwrap();
    let texture = finish(&dx, load.load_model_texture(dir.0.join("a.png"))).unwrap();
    let expected = state(&dx, &model);
    let image = || {
        format!(
            "{:?}",
            read_back_graph_surface(&dx, &texture, 0, 1).unwrap()
        )
    };
    let expected_image = image();
    common::device::recover(&dx);
    assert!(state(&dx, &model) == expected);
    assert_eq!(image(), expected_image);
}

#[test]
fn モデルを複製する() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = builder().init().unwrap();
    let load = dx.async_load();
    save_image(&dx, &dir, "a.png");
    let path = dir.write("m.mv1", file(textured()));
    let model = dx.load_model(&path).unwrap();
    let graphs = dx.handle_num(HandleType::Graph);
    let duplicate = finish(&dx, load.duplicate_model(&model)).unwrap();
    assert_eq!(dx.handle_num(HandleType::Graph), graphs);
    let clone = finish(&dx, load.create_clone_model(&model)).unwrap();
    assert!(dx.handle_num(HandleType::Graph) > graphs);
    for copy in [&duplicate, &clone] {
        assert_same(&dx, copy, &model);
    }
    assert_eq!(dx.handle_num(HandleType::Model), 3);
    dx.end().unwrap();
    let dx = builder().init().unwrap();
    let load = dx.async_load();
    let task = load.duplicate_model(&model);
    assert_eq!(finish(&dx, task).map(drop), Err(Error::HandleOwnerMismatch));
    let task = load.create_clone_model(&model);
    assert_eq!(finish(&dx, task).map(drop), Err(Error::HandleOwnerMismatch));
}

fn vector(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// VMDファイルと、読み込むときの物理演算。
#[test]
fn アニメーションと物理演算の結果も読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = builder().init().unwrap();
    let pmd = Pmd {
        bones: vec![PmdBone {
            name: "髪",
            parent: NO_PARENT,
            position: vector(3.0, 5.0, 40.0),
        }],
        end: PmdEnd::Physics,
        bodies: vec![PmdBody {
            name: "髪の束",
            ..Default::default()
        }],
        ..Default::default()
    };
    let key = |frame| VmdBone {
        name: "髪",
        frame,
        ..Default::default()
    };
    let vmd = Vmd {
        bones: vec![key(0), key(30)],
        ..Default::default()
    };
    let path = dir.write("a.pmd", pmd.bytes());
    dir.write("a000.vmd", vmd.bytes());
    dir.write("b.pmd", pmd.bytes());
    let options = LoadModelOptions {
        physics_world_gravity: -2.0,
        ..Default::default()
    };
    let expected = dx.load_model_with_options(&path, &options).unwrap();
    let task = dx.async_load().load_model_with_options(&path, &options);
    let actual = finish(&dx, task).unwrap();
    assert_same(&dx, &actual, &expected);
    let position = |model: &Model| {
        let anim = dx.attach_model_anim(model, 0, None, false).unwrap();
        dx.set_model_attached_anim_time(model, anim, 30.0).unwrap();
        dx.model_frame_position(model, FALLING).unwrap()
    };
    let (actual, expected) = (position(&actual), position(&expected));
    assert_eq!(actual, expected);
    // 計算した動きで、落ちている。
    assert!(actual.y < 0.0, "{actual:?}");

    // 名前で指定した動き。読み込みを始めた後にフォルダーを変えても、始めたときのフォルダーのファイルを読む。
    let options = LoadModelOptions {
        anim_file_path: Some("a000.vmd".into()),
        ..options
    };
    let other = TempDir::new();
    let _restore = common::RestoreDir::change(&dir.0);
    let expected = dx.load_model_with_options("b.pmd", &options).unwrap();
    let hold = Hold::start(&dx);
    let task = dx.async_load().load_model_with_options("b.pmd", &options);
    std::env::set_current_dir(&other.0).unwrap();
    hold.release(&dx);
    let actual = result(&dx, task).unwrap();
    assert_same(&dx, &actual, &expected);
    assert_eq!(dx.model_anim_num(&actual), Ok(1));
}

const FALLING: usize = 1;
const START: VectorD = VectorD::new(3.0, 5.0, 40.0);

/// `FALLING`のフレームが、何にもつながれずに落ちるモデル。
fn falling() -> SourceModel {
    let mut root = SourceFrame {
        name: "root".to_owned(),
        translate: vector(0.0, 0.0, 40.0),
        ..Default::default()
    };
    root.meshes = vec![polygon(
        0,
        &[v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, -1.0, 0.0)],
    )];
    let body = RigidBody {
        name: "body".to_owned(),
        target_frame: Some(FALLING),
        group_index: 0,
        group_target: 0,
        shape: RigidBodyShape::Sphere,
        size: vector(0.5, 0.0, 0.0),
        position: Vector::default(),
        rotation: Vector::default(),
        weight: 1.0,
        position_damping: 0.0,
        rotation_damping: 0.0,
        recoil: 0.0,
        friction: 0.0,
        body_type: RigidBodyType::Physics,
        no_copy_to_bone: false,
    };
    SourceModel {
        frames: vec![
            root,
            SourceFrame {
                name: "falling".to_owned(),
                parent: Some(0),
                translate: f(v(3.0, 5.0, 0.0)),
                ..Default::default()
            },
        ],
        materials: vec![Material::default()],
        physics: Some(Physics {
            world_gravity: -12.0,
            rigid_bodies: vec![body],
            joints: Vec::new(),
        }),
        ..Default::default()
    }
}

fn load_falling(dx: &Dx) -> Model {
    let options = LoadModelOptions {
        use_physics_mode: UsePhysicsMode::RealTime,
        ..Default::default()
    };
    dx.load_model_from_mem(&file(falling()), |_| None, &options)
        .unwrap()
}

fn position(dx: &Dx, model: &Model) -> VectorD {
    dx.model_frame_position(model, FALLING).unwrap()
}

#[test]
fn 物理演算を別のスレッドで進める() {
    let _lock = common::lock();
    let dx = builder().async_load_thread_num(4).init().unwrap();
    let load = dx.async_load();
    let (model, expected) = (load_falling(&dx), load_falling(&dx));
    for _ in 0..3 {
        let before = position(&dx, &model);
        let task = load.model_physics_calculation(&model, 100.0);
        // 終わるまでは、前の結果のまま。
        thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(position(&dx, &model), before);
        finish(&dx, task).unwrap();
        dx.model_physics_calculation(&expected, 100.0).unwrap();
        assert_eq!(position(&dx, &model), position(&dx, &expected));
        assert_ne!(position(&dx, &model), before);
    }

    // 続けて始めた計算は、始めた順に進む。最後の計算を待てば、すべて反映される。
    let steps = [16.0, 40.0, 7.0, 100.0, 33.0];
    let mut tasks = Vec::from(steps.map(|step| load.model_physics_calculation(&model, step)));
    dx.wait_handle_async_load(tasks.pop().unwrap()).unwrap();
    for step in steps {
        dx.model_physics_calculation(&expected, step).unwrap();
    }
    assert_eq!(position(&dx, &model), position(&dx, &expected));
    // 残りを終えても、進み過ぎない。
    assert_eq!(dx.wait_handle_async_load_all(), Ok(true));
    assert_eq!(position(&dx, &model), position(&dx, &expected));

    // 同期の計算は、終わっていない計算の分も進める。
    let task = load.model_physics_calculation(&model, 50.0);
    dx.model_physics_calculation(&model, 20.0).unwrap();
    for step in [50.0, 20.0] {
        dx.model_physics_calculation(&expected, step).unwrap();
    }
    assert_eq!(position(&dx, &model), position(&dx, &expected));
    dx.wait_handle_async_load(task).unwrap();
    assert_eq!(position(&dx, &model), position(&dx, &expected));
}

#[test]
fn 物理演算を破棄や初期化で取り消す() {
    let _lock = common::lock();
    let dx = builder().async_load_thread_num(1).init().unwrap();
    let load = dx.async_load();
    let (model, expected) = (load_falling(&dx), load_falling(&dx));
    // 破棄した計算の時間は、次の計算で進む。
    drop(load.model_physics_calculation(&model, 200.0));
    assert_eq!(position(&dx, &model), START);
    finish(&dx, load.model_physics_calculation(&model, 100.0)).unwrap();
    for step in [200.0, 100.0] {
        dx.model_physics_calculation(&expected, step).unwrap();
    }
    assert_eq!(position(&dx, &model), position(&dx, &expected));

    // 終わっていて、まだ受け取っていない結果も、初期化すると捨てる。
    let task = load.model_physics_calculation(&model, 300.0);
    // スレッドは1つなので、次の処理が始まれば、計算は終わっている。
    let gate = Gate::install(&dx, &["a"]);
    let blocked = load.file_read_fully_load("a");
    gate.wait_opened(1);
    dx.model_physics_reset_state(&model).unwrap();
    gate.release("a");
    result(&dx, task).unwrap();
    result(&dx, blocked).unwrap();
    assert_eq!(position(&dx, &model), START);

    // 始まっていない計算の時間は、初期化すると捨てる。
    let gate = Gate::install(&dx, &["a"]);
    let blocked = load.file_read_fully_load("a");
    gate.wait_opened(1);
    let task = load.model_physics_calculation(&model, 300.0);
    dx.model_physics_reset_state(&model).unwrap();
    dx.model_physics_reset_state(&expected).unwrap();
    gate.release("a");
    result(&dx, task).unwrap();
    drop(blocked);
    dx.model_physics_calculation(&model, 50.0).unwrap();
    dx.model_physics_calculation(&expected, 50.0).unwrap();
    assert_eq!(position(&dx, &model), position(&dx, &expected));

    // 終わる前にモデルの値を手放しても、進み終える。
    let task = load.model_physics_calculation(&model, 100.0);
    drop(model);
    finish(&dx, task).unwrap();
}

#[test]
fn 計算の途中でモデルを動かす() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let load = dx.async_load();
    let moved = v(100.0, 0.0, 0.0);
    for prioritizes in [false, true] {
        let (model, expected) = (load_falling(&dx), load_falling(&dx));
        dx.set_model_prioritize_physics_over_anim_flag(&model, prioritizes)
            .unwrap();
        dx.model_physics_calculation(&expected, 100.0).unwrap();
        let fallen = position(&dx, &expected);
        assert_ne!(fallen, START);
        let task = load.model_physics_calculation(&model, 100.0);
        dx.set_model_position(&model, moved).unwrap();
        finish(&dx, task).unwrap();
        // 物理演算を優先しなければ、動かした姿勢になる。
        let expected = if prioritizes { fallen } else { START + moved };
        assert_eq!(position(&dx, &model), expected);
    }
}

#[test]
fn 物理演算の引数を確かめる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let load = dx.async_load();
    let model = load_falling(&dx);
    for time in [-1.0, f32::NAN, f32::INFINITY] {
        let expected = dx.model_physics_calculation(&model, time).unwrap_err();
        assert_eq!(
            failed(&dx, load.model_physics_calculation(&model, time)),
            expected
        );
    }
    assert_eq!(position(&dx, &model), START);
    // 物理演算の情報がないモデルでは、何もしない。
    let plain = dx
        .load_model_from_mem(&file(textured()), |_| None, &LoadModelOptions::default())
        .unwrap();
    finish(&dx, load.model_physics_calculation(&plain, 10.0)).unwrap();
    process_until(&dx, || dx.async_load_num() == 0);
    dx.end().unwrap();
    let dx = builder().init().unwrap();
    let task = dx.async_load().model_physics_calculation(&model, 10.0);
    assert_eq!(failed(&dx, task), Error::HandleOwnerMismatch);
}
