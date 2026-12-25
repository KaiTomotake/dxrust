//! MQOファイルとMQOZファイルの読み込みの試験です。
//!
//! 入力は、形式の仕様から`common/mqo.rs`で組み立てます。期待値は、仕様と、原典の`DxModelLoader2.cpp`の処理から決めます。

#[path = "common/mqo.rs"]
mod mqo;

use std::f32::consts::PI;

use dxrust_core::{
    CharCodeFormat,
    ColorF,
    ColorU8,
    math::{Vector, VectorD},
};
use dxrust_model::*;
use mqo::*;

const TRUNCATED: ModelError = corrupted("データの途中で終わっています");
const UNEXPECTED: ModelError = corrupted("数値か文字列があるはずの所に、ありません");
const BRACE: ModelError = corrupted("括弧の対応が正しくありません");
const NUM: ModelError = corrupted("材質、頂点、面のどれかの個数が、記録された個数と違います");
const CORNER_NUM: ModelError = corrupted("面の角の個数が、記録された個数と違います");
const NO_VERTEX: ModelError = corrupted("面の頂点がありません");
const NO_MATERIAL: ModelError = corrupted("面の材質がありません");
const NO_PARENT: ModelError = corrupted("オブジェクトの親がありません");
const BROKEN_ZIP: ModelError = corrupted("ZIPの構造が正しくありません");
const NOT_TEXT: ModelError = unsupported("テキスト形式でないMQOファイル");

/// 3つの頂点と、それを使う面。
const TRIANGLE: &str = "vertex 3 { 1 2 3  1 5 3  6 2 3 } face 1 { 3 V(0 1 2) }";

const fn corrupted(reason: &'static str) -> ModelError {
    ModelError::Corrupted { reason }
}

const fn unsupported(reason: &'static str) -> ModelError {
    ModelError::Unsupported { reason }
}

fn f(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

fn rgba(r: f32, g: f32, b: f32, a: f32) -> ColorF {
    ColorF::new(r, g, b, a)
}

fn load_bytes(bytes: &[u8]) -> Result<ModelData, ModelError> {
    load_mqo(bytes, "モデル", &LoadModelOptions::default())
}

/// ASCII以外の文字を、Shift_JISで書いたファイルを読む。
fn try_load(body: &str) -> Result<ModelData, ModelError> {
    let text = String::from_utf8(file(body)).unwrap();
    load_bytes(&CharCodeFormat::ShiftJis.encode(&text).unwrap())
}

#[track_caller]
fn load(body: &str) -> ModelData {
    try_load(body).unwrap()
}

/// 1つのオブジェクトだけのファイルを読む。
#[track_caller]
fn load_object(body: &str) -> ModelData {
    load(&object("物", body))
}

#[track_caller]
fn object_error(body: &str) -> ModelError {
    try_load(&object("物", body)).unwrap_err()
}

/// 材質を並べたファイルに、`material_num`番までの材質を1つずつ使う三角形を付けて読む。
#[track_caller]
fn load_materials(materials: &[&str]) -> ModelData {
    let faces: Vec<_> = (0..materials.len())
        .map(|index| format!("3 V(0 1 2) M({index})"))
        .collect();
    let faces: Vec<_> = faces.iter().map(|face| &**face).collect();
    let body = format!(
        "{}{}",
        chunk("vertex", &["0 0 0", "0 1 0", "1 0 0"]),
        chunk("face", &faces)
    );
    load(&(chunk("Material", materials) + &object("物", &body)))
}

fn names(model: &ModelData) -> Vec<(&str, Option<usize>)> {
    (model.frames().iter())
        .map(|frame| (&*frame.name, frame.parent))
        .collect()
}

/// メッシュの、面ごとの頂点の座標。フレームの変換はしない。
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

/// メッシュの、面ごとの頂点の法線。
fn normals(model: &ModelData, mesh: usize) -> Vec<[Vector; 3]> {
    let mesh = &model.meshes()[mesh];
    let normals = &model.frames()[mesh.frame].normals;
    (mesh.faces.iter())
        .map(|face| {
            face.vertices
                .map(|vertex| normals[mesh.vertices[vertex as usize].normal as usize].normal)
        })
        .collect()
}

/// メッシュの、面ごとの頂点の画像の座標。
fn uvs(model: &ModelData, mesh: usize) -> Vec<[[f32; 2]; 3]> {
    let mesh = &model.meshes()[mesh];
    (mesh.faces.iter())
        .map(|face| {
            face.vertices
                .map(|vertex| mesh.vertex_uvs(vertex as usize)[0])
        })
        .collect()
}

/// メッシュの、面ごとの頂点の色。
fn colors(model: &ModelData, mesh: usize) -> Vec<[ColorU8; 3]> {
    let mesh = &model.meshes()[mesh];
    (mesh.faces.iter())
        .map(|face| {
            face.vertices
                .map(|vertex| mesh.vertices[vertex as usize].diffuse)
        })
        .collect()
}

fn mesh_materials(model: &ModelData) -> Vec<(&str, usize)> {
    (model.meshes().iter())
        .map(|mesh| (&*model.materials()[mesh.material].name, mesh.faces.len()))
        .collect()
}

#[track_caller]
fn assert_near(actual: Vector, expected: [f32; 3]) {
    let actual = [actual.x, actual.y, actual.z];
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(a, e)| (a - e).abs() < 1e-5),
        "{actual:?} {expected:?}"
    );
}

#[test]
fn 形式を判定する() {
    let mqo = Some(ModelFormat::Mqo);
    assert_eq!(ModelFormat::detect(&file("")), mqo);
    assert_eq!(ModelFormat::detect(b"PK\x03\x04"), mqo);
    assert_eq!(ModelFormat::detect(b"Metasequoia"), None);
    assert_eq!(ModelFormat::detect(b"PK\x05\x06"), None);
    for bytes in [&b""[..], b"Metasequoia Documen", b" Metasequoia Document"] {
        assert_eq!(load_bytes(bytes), Err(ModelError::UnknownFormat));
    }
    for header in [
        "Metasequoia Document",
        "Metasequoia Document\r\nFormat Compress Ver 1.0\r\n",
        "Metasequoia Document\r\nText Ver 1.0\r\n",
        "Metasequoia Document\r\nX Text Ver 1.0\r\n",
    ] {
        assert_eq!(load_bytes(header.as_bytes()), Err(NOT_TEXT), "{header}");
    }
    for header in [
        "Metasequoia Document\r\nFormat Text Ver 1.1\r\n",
        "Metasequoia Document\nFormat Text Ver 1.0\n",
        // `Eof`がなくても読める。
        "Metasequoia Document\nFormat Text Ver 1.2",
    ] {
        let model = load_bytes(header.as_bytes()).unwrap();
        assert_eq!(model.name(), "モデル");
        assert!(
            model.frames().is_empty() && model.materials().is_empty(),
            "{header}"
        );
        let model = load_bytes(format!("{header}\n{}", object("a", TRIANGLE)).as_bytes()).unwrap();
        assert_eq!(model.mesh_triangle_num(0), 1, "{header}");
    }
    // `Eof`の後は読まない。
    assert_eq!(names(&load("Eof Object")), []);
}

#[test]
fn オブジェクトの階層を読む() {
    let model = load(
        &[
            ("胴", "depth 0"),
            ("腕", "depth 1"),
            // 新しい版は、`depth`の前に番号を書く。
            ("手", "uid 7 depth 2 folding 0"),
            ("足", "folding 1\r\ndepth 1"),
            ("別", ""),
            ("子", "depth 1"),
        ]
        .map(|(name, body)| object(name, body))
        .concat(),
    );
    let expected = [
        ("胴", None),
        ("腕", Some(0)),
        ("手", Some(1)),
        ("足", Some(0)),
        ("別", None),
        ("子", Some(4)),
    ];
    assert_eq!(names(&model), expected);
    assert!(model.meshes().is_empty() && model.materials().is_empty());
    for body in [
        object("a", "depth 1"),
        object("a", "depth 0") + &object("b", "depth 2"),
        object("a", "depth 0")
            + &object("b", "depth 1")
            + &object("c", "")
            + &object("d", "depth 2"),
        object("a", "depth -1"),
    ] {
        assert_eq!(try_load(&body), Err(NO_PARENT), "{body}");
    }
}

#[test]
fn 頂点は変換を済ませた座標で書かれている() {
    // Y軸で90度回すと、Z軸の正の向きを反転した座標では、X軸の正の向きがZ軸の正の向きに移る。
    // (x, y, z)は、拡大で(2x, 4y, 8z)、回転で(-8z, 4y, 2x)、平行移動で(10 - 8z, 20 + 4y, 2x - 30)になる。
    let parent = "scale 2 4 8 rotation 90 0 0 translation 10 20 30
        vertex 3 { 10 20 30  2 28 24  -6 20 30 } face 1 { 3 V(0 1 2) }";
    let model = load_object(parent);
    let frame = &model.frames()[0];
    assert_eq!(frame.translate, f(10.0, 20.0, -30.0));
    assert_eq!(frame.scale, f(2.0, 4.0, 8.0));
    assert_near(frame.rotate, [0.0, -PI / 2.0, 0.0]);
    let expected = [[0.0, 0.0, 0.0], [3.0, 2.0, 1.0], [0.0, 0.0, 2.0]];
    for (actual, expected) in positions(&model, 0)[0].into_iter().zip(expected) {
        assert_near(actual, expected);
    }

    // 角度は、Y軸、X軸、Z軸の順に書く。Y軸とX軸の向きは逆になる。変換はX軸、Y軸、Z軸の順に掛ける。
    let child = "depth 1 scale 0.5 3 1 rotation 20 -50 70 translation -4 5 6
        vertex 3 { 1 2 3  4 -5 6  -7 8 9 } face 1 { 3 V(0 1 2) }";
    let model = load(&(object("親", parent) + &object("子", child)));
    let frame = &model.frames()[1];
    assert_near(
        frame.rotate,
        [50.0, -20.0, 70.0].map(|angle: f32| angle * PI / 180.0),
    );
    let [parent, child] = [0, 1].map(|frame| model.frames()[frame].local_matrix());
    // 親と自分の変換を掛けると、ファイルの座標になる。
    let world = positions(&model, 1)[0].map(|position| {
        VectorD::from(position)
            .transform(&(child * parent))
            .to_f32()
    });
    for (actual, expected) in
        (world.into_iter()).zip([[1.0, 2.0, -3.0], [4.0, -5.0, -6.0], [-7.0, 8.0, -9.0]])
    {
        assert_near(actual, expected);
    }
    // (0, 1, 0)をX軸で50度回すと(0, cos50, sin50)、続けてY軸で-20度回すと(-sin20 sin50, cos50, cos20 sin50)、
    // 最後にZ軸で70度回す。
    let [sin_x, cos_x] = [50.0_f32.to_radians().sin(), 50.0_f32.to_radians().cos()];
    let [sin_y, cos_y] = [20.0_f32.to_radians().sin(), 20.0_f32.to_radians().cos()];
    let [sin_z, cos_z] = [70.0_f32.to_radians().sin(), 70.0_f32.to_radians().cos()];
    let [x, y] = [-sin_y * sin_x, cos_x];
    let expected = [x * cos_z - y * sin_z, x * sin_z + y * cos_z, cos_y * sin_x].map(|v| v * 3.0);
    let axis = child.m[1].map(|value| value as f32);
    assert_near(f(axis[0], axis[1], axis[2]), expected);
}

#[test]
fn 潰れた拡大率を使わない() {
    let model = load_object(&format!("scale 0 2 -0 {TRIANGLE}"));
    assert_eq!(model.frames()[0].scale, f(1.0, 2.0, 1.0));
    let expected = [f(1.0, 1.0, -3.0), f(1.0, 2.5, -3.0), f(6.0, 1.0, -3.0)];
    assert_eq!(positions(&model, 0), [expected]);
    // 負の値と、0でない小さな値は、そのまま使う。
    let model = load_object(&format!("scale -2 1 1 {TRIANGLE}"));
    assert_eq!(model.frames()[0].scale, f(-2.0, 1.0, 1.0));
    let expected = [f(-0.5, 2.0, -3.0), f(-0.5, 5.0, -3.0), f(-3.0, 2.0, -3.0)];
    assert_eq!(positions(&model, 0), [expected]);
    let model = load_object(&format!("scale 0.001 0.001 0.001 {TRIANGLE}"));
    assert_near(positions(&model, 0)[0][0] * 0.001, [1.0, 2.0, -3.0]);
    // 逆の変換を計算できないほど小さければ、エラーになる。面がなければ、計算しない。
    let depths: String = (0..10)
        .map(|depth| object("a", &format!("depth {depth} scale 1e-38 1e-38 1e-38")))
        .collect();
    assert_eq!(names(&load(&depths)).len(), 10);
    assert_eq!(
        try_load(&(depths + &object("b", &format!("depth 10 {TRIANGLE}")))),
        Err(corrupted(
            "オブジェクトの変換か頂点の座標が、小さすぎるか大きすぎます"
        ))
    );
}

#[test]
fn 表示と滑らかにする角度を読む() {
    for (body, expected) in [
        ("", true),
        ("visible 15", true),
        ("visible 0", false),
        ("visible 1", false),
        ("visible +15.0", true),
    ] {
        assert_eq!(load_object(body).frames()[0].visible, expected, "{body}");
    }
    let default = PI / 2.0 - 0.05;
    for (body, expected) in [
        ("", default),
        ("facet 59.5", 59.5 * PI / 180.0),
        ("facet 0", 0.0),
        ("shading 1", default),
        ("shading 1 facet 30", PI / 6.0),
        ("shading 0", 0.0),
        ("shading 0 facet 30", 0.0),
        ("facet 30 shading 0", 0.0),
        ("facet -10", 0.0),
        ("facet 180", PI),
        ("facet 200", PI),
    ] {
        let angle = load_object(body).frames()[0].smoothing_angle;
        assert!((angle - expected).abs() < 1e-6, "{body} {angle}");
    }
    // 2つの面は、X軸に平行な辺でつながり、30度の角度を成す。
    let roof = "vertex 4 { 0 0 0  4 0 0  0 2 0  0 -1.7320508 -1 }
        face 2 { 3 V(0 2 1)  3 V(0 1 3) }";
    let [front, back] = [[0.0, 0.0, -1.0], [0.0, -0.5, -0.8660254]];
    // 2つの向きの間は、15度ずつ傾いている。
    let middle = [0.0, -0.25881904, -0.9659258];
    for (facet, expected) in [
        (31, [[middle, front, middle], [middle, middle, back]]),
        (29, [[front; 3], [back; 3]]),
    ] {
        let model = load_object(&format!("shading 1 facet {facet} {roof}"));
        for (actual, expected) in normals(&model, 0)
            .iter()
            .flatten()
            .zip(expected.as_flattened())
        {
            assert_near(*actual, *expected);
        }
    }
}

#[test]
fn 材質の値を読む() {
    let model = load_materials(&[
        "\"青い\" shader(3) vcol(1) dbls(1) col(0.25 0.5 1.000 0.75) dif(0.5) amb(0.6) emi(0.25) \
         spc(0.125) power(5.00) reflect(0.1) refract(1.5)",
        // 書かれていない値は既定値にする。値の順は問わない。
        "\"\"",
        "\"順\" emi ( 1 ) dif(0.5) dbls(0) col(1 0.5 0.25 1)",
    ]);
    let expected = Material {
        name: "青い".to_owned(),
        diffuse: rgba(0.125, 0.25, 0.5, 0.75),
        ambient: rgba(0.6, 0.6, 0.6, 0.0),
        emissive: rgba(0.0625, 0.125, 0.25, 0.0),
        specular: rgba(0.125, 0.125, 0.125, 0.0),
        power: 20.0,
        ..Default::default()
    };
    assert_eq!(model.materials()[0], expected);
    assert_eq!(model.materials()[1], Material::default());
    let expected = Material {
        name: "順".to_owned(),
        diffuse: rgba(0.5, 0.25, 0.125, 1.0),
        emissive: rgba(1.0, 0.5, 0.25, 0.0),
        ..Default::default()
    };
    assert_eq!(model.materials()[2], expected);
    assert_eq!(model.materials().len(), 3);
    assert_eq!(mesh_materials(&model), [("青い", 1), ("", 1), ("順", 1)]);
    // 両面を描く材質では、裏の面も描く。
    let cullings: Vec<_> = (model.meshes().iter())
        .map(|mesh| mesh.back_culling)
        .collect();
    assert_eq!(
        cullings,
        [MeshCulling::None, MeshCulling::Left, MeshCulling::Left]
    );
    let cullings = |materials: &[&str]| -> Vec<_> {
        (load_materials(materials).meshes().iter())
            .map(|mesh| mesh.back_culling)
            .collect()
    };
    assert_eq!(
        cullings(&["\"a\"", "\"b\" dbls(1)", "\"c\"", "\"d\" dbls(2)"]),
        [
            MeshCulling::Left,
            MeshCulling::None,
            MeshCulling::Left,
            MeshCulling::None
        ]
    );
    assert_eq!(
        colors(&model, 0),
        [[ColorU8::new(31, 63, 127, 191); 3]],
        "頂点の色がなければ、材質の色"
    );
}

#[test]
fn 材質の誤りを返す() {
    let error = |materials: &str| try_load(materials).unwrap_err();
    assert_eq!(error("Material 2 { \"a\" }"), NUM);
    assert_eq!(error("Material 0 { \"a\" }"), NUM);
    assert_eq!(error("Material -1 { }"), NUM);
    assert_eq!(error("Material { }"), UNEXPECTED);
    assert_eq!(error("Material 1 \"a\""), BRACE);
    assert_eq!(error("Material 1 { a }"), UNEXPECTED);
    assert_eq!(error("Material 1 { \"a\" 5 }"), UNEXPECTED);
    for key in [
        "dbls", "col", "dif", "amb", "emi", "spc", "power", "tex", "aplane", "bump",
    ] {
        assert_eq!(
            error(&format!("Material 1 {{ \"a\" {key} }}")),
            BRACE,
            "{key}"
        );
        assert_eq!(
            error(&format!("Material 1 {{ \"a\" {key}() }}")),
            UNEXPECTED,
            "{key}"
        );
        assert_eq!(
            error(&format!("Material 1 {{ \"a\" {key}(")),
            TRUNCATED,
            "{key}"
        );
    }
    assert_eq!(error("Material 1 { \"a\" col(1 1 1) }"), UNEXPECTED);
    // 値のない、知らない項目は読み飛ばす。2組目の材質は使わない。
    let model = load("Material 1 { \"a\" flag other(1 (2) \")\") } Material 2 { }");
    assert_eq!(model.materials().len(), 1);
    assert_eq!(load("Material 0 { }").materials().len(), 0);
}

#[test]
fn 材質の画像を読む() {
    let model = load_materials(&[
        "\"色\" tex(\"sub\\表.png\")",
        "\"同じ\" tex(\"sub\\表.png\") bump(\"sub\\表.png\")",
        "\"両方\" tex(\"sub\\表.png\") aplane(\"a.png\")",
        "\"アルファ\" aplane(\"a.png\")",
        "\"凹凸\" bump(\"b (1).png\") tex(\"\") aplane(\"\")",
        "\"なし\"",
        "\"順\" aplane(\"a.png\") tex(\"sub\\表.png\")",
    ]);
    let texture = |name: &str, color: Option<&str>, alpha: Option<&str>, bump| Texture {
        name: name.to_owned(),
        color_file_path: color.map(str::to_owned),
        alpha_file_path: alpha.map(str::to_owned),
        bump_image_next_pixel_length: bump,
        address_mode_u: AddressMode::Wrap,
        address_mode_v: AddressMode::Wrap,
        filter_mode: FilterMode::Anisotropic,
        reverse: false,
        bmp32_all_zero_alpha_to_xrgb8: true,
        scale: [1.0, 1.0],
    };
    let front = "sub\\表.png";
    assert_eq!(
        model.textures(),
        [
            texture(front, Some(front), None, None),
            texture(front, Some(front), None, Some(0.1)),
            texture(front, Some(front), Some("a.png"), None),
            texture("a.png", None, Some("a.png"), None),
            texture("b (1).png", Some("b (1).png"), None, Some(0.1)),
        ]
    );
    let layers: Vec<_> = (model.materials().iter())
        .map(|material| {
            let numbers = |layers: &[MaterialLayer]| {
                (layers.iter())
                    .map(|layer| {
                        assert_eq!(layer.blend_type, LayerBlendType::Translucent);
                        layer.texture.unwrap()
                    })
                    .collect::<Vec<_>>()
            };
            (
                numbers(&material.diffuse_layers),
                numbers(&material.normal_layers),
            )
        })
        .collect();
    assert_eq!(
        layers,
        [
            (vec![0], vec![]),
            (vec![0], vec![1]),
            (vec![2], vec![]),
            (vec![3], vec![]),
            (vec![], vec![4]),
            (vec![], vec![]),
            (vec![2], vec![]),
        ]
    );
}

#[test]
fn 使わない材質の画像は読み込まない() {
    let materials = chunk(
        "Material",
        &[
            "\"a\" tex(\"a.png\") bump(\"a.png\")",
            "\"b\" tex(\"b.png\")",
            "\"c\" tex(\"c.png\") bump(\"c.png\")",
        ],
    );
    let model = load(&(materials + &object("物", &TRIANGLE.replace(") }", ") M(1) }"))));
    assert_eq!(model.materials().len(), 3);
    let names: Vec<_> = model
        .textures()
        .iter()
        .map(|texture| &*texture.name)
        .collect();
    assert_eq!(names, ["b.png"]);
    let layer_nums = (model.materials().iter())
        .map(|material| material.diffuse_layers.len() + material.normal_layers.len());
    assert_eq!(layer_nums.collect::<Vec<_>>(), [0, 1, 0]);
}

/// 平らな五角形と、その上の頂点。
const PENTAGON: &str = "vertex 5 { 0 0 0  0 4 0  2 6 0  4 4 0  4 0 0 }";

#[test]
fn 面の頂点を読む() {
    let faces = [
        "3 V(0 1 3) UV(0 0 0 1 1 1)",
        // 点と線は描かない。
        "1 V(0)",
        "2 V(0 1) UV(9 9 9 9)",
        "0",
        "4 V(0 1 3 4) UV(0.1 0.2 0.3 0.4 0.5 0.6 -0.7 8)",
        // 画像の座標がなければ0になる。
        "3 V(2 3 4)",
        // 値の順は問わない。知らない値は読み飛ばす。
        "5 CRS(1 0 0 0 0) UV(0 1 2 3 4 5 6 7 8 9) N(\")\") V(0 1 2 3 4)",
    ];
    let model = load_object(&format!("{PENTAGON}\r\n{}", chunk("face", &faces)));
    let [a, b, c, d, e] = [
        f(0.0, 0.0, 0.0),
        f(0.0, 4.0, 0.0),
        f(2.0, 6.0, 0.0),
        f(4.0, 4.0, 0.0),
        f(4.0, 0.0, 0.0),
    ];
    assert_eq!(
        positions(&model, 0),
        [
            [a, b, d],
            [a, b, d],
            [a, d, e],
            [c, d, e],
            [a, b, c],
            [a, c, d],
            [a, d, e]
        ]
    );
    assert_eq!(
        uvs(&model, 0),
        [
            [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0]],
            [[0.1, 0.2], [0.3, 0.4], [0.5, 0.6]],
            [[0.1, 0.2], [0.5, 0.6], [-0.7, 8.0]],
            [[0.0; 2]; 3],
            [[0.0, 1.0], [2.0, 3.0], [4.0, 5.0]],
            [[0.0, 1.0], [4.0, 5.0], [6.0, 7.0]],
            [[0.0, 1.0], [6.0, 7.0], [8.0, 9.0]],
        ]
    );
    // 表の面の法線は、手前(Z軸の負の向き)を向く。
    assert!(
        normals(&model, 0)
            .iter()
            .flatten()
            .all(|&n| n == f(0.0, 0.0, -1.0))
    );
    // 面が線だけなら、メッシュはない。
    let model = load_object("vertex 2 { 0 0 0 1 1 1 } face 1 { 2 V(0 1) }");
    assert_eq!((model.frames().len(), model.meshes().len()), (1, 0));
    // 面を頂点より先に書いてもよい。
    let model = load_object(&format!("face 1 {{ 3 V(0 1 2) }} {PENTAGON}"));
    assert_eq!(positions(&model, 0), [[a, b, c]]);
}

#[test]
fn 面の材質を読む() {
    let materials = chunk("Material", &["\"a\"", "\"b\"", "\"c\"", "\"d\""]);
    let faces = [
        "3 V(0 1 2) M(2)",
        "2 V(0 1) M(3)",
        "3 V(1 2 3) M(0)",
        "3 V(0 1 3)",
        "3 V(0 1 4) M(2)",
        "3 V(0 2 3) M(-1)",
    ];
    let body = format!("{PENTAGON}\r\n{}", chunk("face", &faces));
    let second = object("二", &format!("{PENTAGON} face 1 {{ 3 V(0 1 2) M(0) }}"));
    let model = load(&(materials.clone() + &object("一", &body) + &second));
    // メッシュは、材質が最初に現れた順に作る。
    assert_eq!(
        mesh_materials(&model),
        [("c", 2), ("d", 0), ("a", 1), ("NoMaterial", 2), ("a", 1)]
    );
    assert_eq!(model.meshes()[4].frame, 1);
    let names: Vec<_> = (model.materials().iter())
        .map(|material| &*material.name)
        .collect();
    assert_eq!(names, ["a", "b", "c", "d", "NoMaterial"]);
    let expected = Material {
        name: "NoMaterial".to_owned(),
        ..Default::default()
    };
    assert_eq!(model.materials()[4], expected);
    let face = |number| format!("{PENTAGON} face 1 {{ 3 V(0 1 2) M({number}) }}");
    assert_eq!(
        try_load(&(materials + &object("a", &face(4)))),
        Err(NO_MATERIAL)
    );
    // 材質を省いたファイルでは、番号を使わない。
    assert_eq!(mesh_materials(&load_object(&face(4))), [("NoMaterial", 1)]);
    // 材質は、オブジェクトの後にあってもよい。
    let model = load(&(object("a", &face(1)) + &chunk("Material", &["\"a\"", "\"b\""])));
    assert_eq!(mesh_materials(&model), [("b", 1)]);
}

#[test]
fn 頂点の色を読む() {
    let materials = chunk(
        "Material",
        &["\"a\" col(1 0.5 1 0.5)", "\"b\" col(1 1 1 1) dif(0.5)"],
    );
    // 下位から、赤、緑、青、不透明度の順。
    let colored = 200 | 100 << 8 | 50 << 16 | 250_u32 << 24;
    let faces = [
        format!("3 V(0 1 2) M(0) COL({colored} 4294967295 -1)"),
        "3 V(0 1 2) M(1)".to_owned(),
        format!("3 V(0 1 2) COL({colored} 0 255)"),
    ];
    let body = format!(
        "{PENTAGON} {}",
        chunk("face", &faces.each_ref().map(|face| &**face))
    );
    let model = load(&(materials + &object("a", &body)));
    let c = ColorU8::new;
    assert_eq!(
        colors(&model, 0),
        [[
            c(200, 50, 50, 125),
            c(255, 127, 255, 127),
            c(255, 127, 255, 127)
        ]]
    );
    assert_eq!(colors(&model, 1), [[c(127, 127, 127, 255); 3]]);
    assert_eq!(
        colors(&model, 2),
        [[c(200, 100, 50, 250), c(0, 0, 0, 0), c(255, 0, 0, 0)]]
    );
    // 利用者が設定するまでは、材質の色で描く。
    assert!(
        model
            .meshes()
            .iter()
            .all(|mesh| !mesh.use_vertex_diffuse_color)
    );
}

#[test]
fn 透明な材質だけのメッシュを除く() {
    let materials = chunk(
        "Material",
        &[
            "\"透明\" col(1 1 1 0) tex(\"a.png\")",
            "\"薄い\" col(1 1 1 0.001)",
        ],
    );
    let load = |faces: &[&str]| {
        let body = format!("{PENTAGON} mirror 1 mirror_axis 1 {}", chunk("face", faces));
        load(&(materials.clone() + &object("a", &body)))
    };
    let model = load(&["3 V(0 1 2) M(0)", "3 V(0 1 2) M(0)"]);
    assert_eq!((model.frames().len(), model.meshes().len()), (1, 0));
    assert_eq!(load(&["3 V(0 1 2) M(1)"]).meshes().len(), 1);
    assert_eq!(load(&["3 V(0 1 2) M(0) COL(-1 -1 -1)"]).meshes().len(), 0);
    // ほかの材質の面があれば、透明な面も残す。
    let model = load(&["3 V(0 1 2) M(0)", "3 V(0 1 2) M(1)"]);
    assert_eq!(mesh_materials(&model), [("透明", 2), ("薄い", 2)]);
}

/// 鏡に映したモデルの、面ごとの頂点の座標。
#[track_caller]
fn mirrored(axis: i32, vertices: &[&str], face: &str) -> Vec<[Vector; 3]> {
    let load = |mirror| {
        load_object(&format!(
            "mirror {mirror} mirror_axis {axis} {} face 1 {{ {face} }}",
            chunk("vertex", vertices)
        ))
    };
    // 2は、左右をつないだ鏡面。
    let model = load(1);
    assert_eq!(load(2), model);
    assert_eq!(positions(&load(0), 0), positions(&load(3), 0));
    positions(&model, 0)
}

#[test]
fn 鏡に映した面を加える() {
    let triangle = &["1 2 3", "4 8 5", "7 9 6"];
    let face = |[x, y, z]: [f32; 3], is_reversed: bool| {
        let [a, b, c] = [
            f(x, 2.0 * y, -3.0 * z),
            f(4.0 * x, 8.0 * y, -5.0 * z),
            f(7.0 * x, 9.0 * y, -6.0 * z),
        ];
        if is_reversed { [a, c, b] } else { [a, b, c] }
    };
    let original = face([1.0; 3], false);
    let negative = mirrored(3, &["-1 -2 3", "-4 -8 5", "-7 -9 6"], "3 V(0 1 2)");
    let mirrored = |axis| mirrored(axis, triangle, "3 V(0 1 2)");
    assert_eq!(mirrored(0), [original]);
    assert_eq!(mirrored(1), [original, face([-1.0, 1.0, 1.0], true)]);
    assert_eq!(mirrored(2), [original, face([1.0, -1.0, 1.0], true)]);
    assert_eq!(mirrored(4), [original, face([1.0, 1.0, -1.0], true)]);
    assert_eq!(mirrored(8), [original]);
    assert_eq!(mirrored(9), mirrored(1));
    // 座標が負の側の面も映す。
    assert_eq!(
        negative,
        [
            face([-1.0, -1.0, 1.0], false),
            face([1.0, -1.0, 1.0], true),
            face([-1.0, 1.0, 1.0], true),
            face([1.0, 1.0, 1.0], false),
        ]
    );
    assert_eq!(
        mirrored(5),
        [
            original,
            face([-1.0, 1.0, 1.0], true),
            face([1.0, 1.0, -1.0], true),
            face([-1.0, 1.0, -1.0], false)
        ]
    );
    assert_eq!(
        mirrored(7),
        [
            original,
            face([-1.0, 1.0, 1.0], true),
            face([1.0, -1.0, 1.0], true),
            face([-1.0, -1.0, 1.0], false),
            face([1.0, 1.0, -1.0], true),
            face([-1.0, 1.0, -1.0], false),
            face([1.0, -1.0, -1.0], false),
            face([-1.0, -1.0, -1.0], true),
        ]
    );
}

#[test]
fn 角の多い面を鏡に映す() {
    // 平らでない四角形も、対称な形になるように、同じ対角線で分ける。
    let [a, b, c, d] = [
        f(1.0, 0.0, 0.0),
        f(1.0, 4.0, -1.0),
        f(5.0, 4.0, 0.0),
        f(5.0, 0.0, -1.0),
    ];
    let flip = |v: Vector| f(-v.x, v.y, v.z);
    assert_eq!(
        mirrored(1, &["1 0 0", "1 4 1", "5 4 0", "5 0 1"], "4 V(0 1 2 3)"),
        [
            [a, b, c],
            [a, c, d],
            [flip(a), flip(d), flip(c)],
            [flip(a), flip(c), flip(b)],
        ]
    );
    let e = f(3.0, -2.0, 0.0);
    assert_eq!(
        mirrored(
            1,
            &["1 0 0", "1 4 1", "5 4 0", "5 0 1", "3 -2 0"],
            "5 V(0 1 2 3 4)"
        ),
        [
            [a, b, c],
            [a, c, d],
            [a, d, e],
            [flip(a), flip(e), flip(d)],
            [flip(a), flip(d), flip(c)],
            [flip(a), flip(c), flip(b)],
        ]
    );
}

#[test]
fn 鏡に映した面の値() {
    let materials = chunk("Material", &["\"a\"", "\"b\""]);
    let faces = [
        "3 V(0 1 2) M(1) UV(0 1 2 3 4 5) COL(1 2 3)",
        "3 V(2 1 3) M(0)",
    ];
    let body = format!(
        "mirror 1 mirror_axis 1 vertex 4 {{ 1 0 0  1 1 0  2 1 0  2 2 0 }} {}",
        chunk("face", &faces)
    );
    let model = load(&(materials + &object("a", &body)));
    assert_eq!(mesh_materials(&model), [("b", 2), ("a", 2)]);
    let [p, q, r] = [[0.0, 1.0], [2.0, 3.0], [4.0, 5.0]];
    assert_eq!(uvs(&model, 0), [[p, q, r], [p, r, q]]);
    let c = |red| ColorU8::new(red, 0, 0, 0);
    assert_eq!(colors(&model, 0), [[c(1), c(2), c(3)], [c(1), c(3), c(2)]]);
}

#[test]
fn 鏡の面の上の頂点を共有する() {
    let seam_normals = |axis: i32, vertices: &str, faces: &str| {
        let model = load_object(&format!(
            "facet 80 mirror 1 mirror_axis {axis} vertex 3 {{ {vertices} }} face 1 {{ {faces} }}"
        ));
        let positions = positions(&model, 0);
        let normals = normals(&model, 0);
        (positions.into_iter().flatten())
            .zip(normals.into_iter().flatten())
            .collect::<Vec<_>>()
    };
    // Z軸の正の側へ30度ずつ折れた、左右の面。つなぎ目の法線は手前を向く。
    for (position, normal) in seam_normals(1, "0 0 0  0 4 0  1.7320508 0 -1", "3 V(0 1 2)") {
        let x = position.x.signum() * f32::from(position.x != 0.0);
        assert_near(
            normal,
            [x * 0.5, 0.0, if x == 0.0 { -1.0 } else { -0.8660254 }],
        );
    }
    // X軸とY軸に映した4つの面は、1つの軸だけが0の頂点も共有して、なめらかな山になる。
    let h = 0.5;
    for (position, normal) in seam_normals(3, "0 0 0  0 4 -2  4 0 -2", "3 V(0 1 2)") {
        // 面の法線は、(±h, ±h, -1)の向き。山のふもとでは、隣の2つの面の平均になる。
        let direction = [position.x, position.y].map(|v| h * v.signum() * f32::from(v != 0.0));
        let size = (direction[0].powi(2) + direction[1].powi(2) + 1.0).sqrt();
        assert_near(
            normal,
            [direction[0] / size, direction[1] / size, -1.0 / size],
        );
    }
    // 頂点は、位置ごとに1つだけを使う。
    let model = load_object(
        "mirror 1 mirror_axis 7 vertex 3 { 1 0 0  0 1 0  0 0 1 } face 1 { 3 V(0 1 2) }",
    );
    let mut used: Vec<_> = (model.meshes()[0].vertices.iter())
        .map(|vertex| vertex.position)
        .collect();
    used.sort_unstable();
    used.dedup();
    assert_eq!((used.len(), model.mesh_triangle_num(0)), (6, 8));
}

#[test]
fn 回転したオブジェクトでも鏡の面の上の頂点を共有する() {
    // 映した面も含めて、使う頂点の個数。
    let count = |parents: &str, axis: i32, transform: &str, vertices: &str| {
        let model = load(
            &(parents.to_owned()
                + &object(
                    "物",
                    &format!(
                        "{transform} mirror 1 mirror_axis {axis} vertex 3 {{ {vertices} }} face 1 {{ 3 V(0 1 2) }}"
                    ),
                )),
        );
        let mut used: Vec<_> = (model.meshes()[0].vertices.iter())
            .map(|vertex| vertex.position)
            .collect();
        used.sort_unstable();
        used.dedup();
        used.len()
    };
    let position_num = |axis, transform: &str, vertices: &str| count("", axis, transform, vertices);
    // X軸で45度回した鏡の面では、Y座標とZ座標が等しい。最後の頂点は、面の上にない。
    // 軸ごとに違う拡大率は、距離と誤差を同じ割合で変えるので、結果を変えない。
    let turned = "rotation 0 45 0 scale 4 8 0.5";
    assert_eq!(position_num(4, turned, "0 1.1 1.1  3 0.7 0.7  0 5 0"), 4);
    assert_eq!(position_num(4, turned, "0 1.1 -1.1  3 0.7 -0.7  0 5 0"), 6);
    // 誤差は、頂点の座標と、平行移動の大きさに比例する。ここでは、足した値の合計は2000なので、0.002まで。
    for (axis, sign) in [(1, 1), (2, 1), (4, 1), (1, -1), (2, -1), (4, -1)] {
        let vector = |value: f64, [a, b]: [f64; 2]| {
            let value = value * f64::from(sign);
            match axis {
                1 => format!("{value} {a} {b} "),
                2 => format!("{a} {value} {b} "),
                _ => format!("{a} {b} {value} "),
            }
        };
        let transform = format!("translation {}", vector(1000.0, [0.0, 0.0]));
        for (distance, expected) in [(0.0018, 4), (-0.0018, 4), (0.0022, 6), (-0.0022, 6)] {
            let vertices = vector(1000.0 + distance, [0.0, 0.0])
                + &vector(1000.0 + distance, [3.0, 1.0])
                + &vector(1005.0, [1.0, 2.0]);
            let num = position_num(axis, &transform, &vertices);
            assert_eq!(num, expected, "{axis} {sign} {distance}");
        }
    }
    // 回転したオブジェクトでは、鏡の面に沿った座標の大きさと、行列の大きさ(回転だけなら√3)にも比例する。
    // 距離はY座標とZ座標の差の0.7071倍、許容する距離は2000 × √3の100万分の1なので、差が0.0049まで。
    for (z, expected) in [
        ("1000.0047", 5),
        ("1000.0051", 6),
        ("999.9953", 5),
        ("999.9949", 6),
    ] {
        let vertices = format!("0 1000 {z}  3 5 0  0 7 0");
        assert_eq!(position_num(4, turned, &vertices), expected, "{z}");
    }
    // 平行移動が鏡の面に沿っていて、頂点がモデルの原点にあっても、平行移動の誤差を見込む。
    for (axis, transform, vertices) in [
        (
            4,
            "rotation 0 45 0 translation 0 100 100",
            "0 0 0  3 1 1  0 5 0",
        ),
        (
            4,
            "rotation 0 30 0 translation 0 86.60254 50",
            "0 0 0  3 0 0  0 5 0",
        ),
        (
            4,
            "rotation 0 -45 0 translation 0 100 -100",
            "0 0 0  3 1 -1  0 5 0",
        ),
        (
            4,
            "rotation 0 45 0 translation 0 100 100",
            "0 -100 -100  3 1 1  0 5 0",
        ),
        (
            1,
            "scale 1000 1000 1000 translation 1000 0 0",
            "1000.0018 0 0  1000 3 0  1005 0 1",
        ),
        (
            1,
            "rotation 30 0 0 translation 50 0 86.60254",
            "0 0 0  0 3 0  5 0 0",
        ),
    ] {
        assert_eq!(position_num(axis, transform, vertices), 4, "{transform}");
    }
    // 90度の回転でも、角度の誤差を見込む。鏡の面に沿った座標は、行列のほぼ0の成分を通って、面からの距離になる。
    for (axis, transform, vertices) in [
        (4, "rotation 0 90 0", "0 0 100  3 0 50  0 5 0"),
        (4, "rotation 0 -90 0", "0 0 1  3 0 2  0 5 0"),
        (4, "rotation 0 180 0", "0 100 0  3 50 0  0 0 5"),
        (1, "rotation 90 0 0", "100 0 0  50 3 0  0 0 5"),
        (1, "rotation 180 0 0", "0 0 100  0 3 50  5 0 0"),
        (1, "rotation 0 0 90", "100 0 0  50 0 3  0 5 0"),
        (1, "rotation 0 0 180", "0 100 0  0 50 3  5 0 0"),
    ] {
        assert_eq!(position_num(axis, transform, vertices), 4, "{transform}");
        // 親の回転も同じように扱う。
        let parent = object("a", transform);
        assert_eq!(count(&parent, axis, "depth 1", vertices), 4, "{transform}");
    }
    // 拡大率が負でも、許容する距離は変わらない。
    for (axis, transform, vertices) in [
        (
            1,
            "scale -2 1 1 translation 1000 0 0",
            "1000.0018 0 0  1000 3 0  1005 0 1",
        ),
        (
            4,
            "rotation 0 45 0 scale 4 8 -0.5",
            "0 1.1 1.1  3 0.7 0.7  0 5 0",
        ),
    ] {
        assert_eq!(position_num(axis, transform, vertices), 4, "{transform}");
    }
    // 親の拡大率が軸ごとに違っても、角度の誤差で混ざる座標の大きさを見込む。
    let parent = object("a", "scale 1 0.001 1");
    let vertices = "0 0 1  3 0 2  0 0.005 0";
    assert_eq!(count(&parent, 4, "depth 1 rotation 0 90 0", vertices), 4);
    let vertices = "0 1 0  3 2 0  0 0 5";
    assert_eq!(count(&parent, 4, "depth 1 rotation 0 180 0", vertices), 4);
    // 親子の平行移動が打ち消し合っても、それぞれの誤差を見込む。
    for (parents, axis, transform, vertices) in [
        (
            object("a", "translation 100.1 0 0") + &object("b", "depth 1 translation 200.2 0 0"),
            1,
            "depth 2 translation -300.3 0 0",
            "0 0 0  0 1 0  1 0 0",
        ),
        (
            object("a", "rotation 0 45 0 translation 0 100 0"),
            4,
            "depth 1 translation 0 -70.71068 70.71068",
            "0 0 0  3 1 1  0 5 0",
        ),
        (
            object("a", "rotation 30 0 0 translation 100 0 0"),
            1,
            "depth 1 translation -86.60254 0 -50",
            "0 0 0  0 3 0  5 0 0",
        ),
        (
            object("a", "rotation 0 45 0"),
            4,
            "depth 1 translation 0 100 0",
            "0 0 0  3 1 1  0 5 0",
        ),
        (
            object("a", "rotation 0 -45 0"),
            4,
            "depth 1 translation 0 100 0",
            "0 0 0  3 1 -1  0 5 0",
        ),
        (
            object("a", "rotation 0 90 0"),
            4,
            "depth 1 translation 0 100 0",
            "0 0 -100  3 0 -100  0 5 0",
        ),
        (
            object("a", "rotation 0 30 0") + &object("b", "depth 1 rotation 0 60 0"),
            4,
            "depth 2 rotation 0 -90 0",
            "0 100 0  3 1 0  0 0 5",
        ),
        (
            object("a", "translation 0 100 100"),
            4,
            "depth 1 rotation 0 45 0",
            "0 0 0  3 1 1  0 5 0",
        ),
    ] {
        assert_eq!(count(&parents, axis, transform, vertices), 4, "{transform}");
    }
    // 合計は、100 + 200 × 2 + 400 = 900と、頂点の座標の100。親の拡大率は、子の平行移動の誤差も拡大する。
    let parents = object("a", "scale 2 5 7 translation 100 0 0")
        + &object("b", "depth 1 scale 0.5 1 1 translation -200 0 0");
    for (x, expected) in [("100.0009", 4), ("100.0011", 6)] {
        let vertices = format!("{x} 0 0  {x} 1 0  105 0 1");
        let num = count(&parents, 1, "depth 2 translation 400 0 0", &vertices);
        assert_eq!(num, expected, "{x}");
    }
    // 親の回転と拡大率は、子の平行移動の誤差を、打ち消し合わない向きで足す。
    // 子の平行移動の誤差は、モデルの座標でY = 200 × 3cos30° + 100 × sin30°、Z = 200 × 3sin30° + 100 × cos30°。
    // 頂点の座標の50と86.6を足すと、合計は1092.8。行列の大きさは√(1 + 1/9 + 1)なので、0.00159まで。
    for angle in [30, -30] {
        let parents = object("a", &format!("rotation 0 {angle} 0 scale 1 3 1"));
        for (distance, expected) in [(0.00154, 4), (0.00164, 6)] {
            let (sin, cos) = f64::from(angle).to_radians().sin_cos();
            let point = |x: f64, away: f64| format!("{x} {} {} ", -away * sin, away * cos);
            let away = 100.0 + distance;
            let vertices = point(0.0, away) + &point(3.0, away) + &point(0.0, 105.0);
            let num = count(&parents, 4, "depth 1 translation 0 200 100", &vertices);
            assert_eq!(num, expected, "{angle} {distance}");
        }
    }
    // 回転していなければ、軸ごとに、親の拡大率を掛けた子の平行移動と、頂点の座標の合計に比例する。
    for (axis, index, scale) in [(1, 0, 4.0), (2, 1, 5.0), (4, 2, 10.0)] {
        for (ratio, expected) in [(0.00018, 4), (0.00022, 6)] {
            let point = |value: f64, others: [f64; 2]| {
                let mut point = vec![others[0], others[1]];
                point.insert(index, value);
                format!("{} {} {} ", point[0], point[1], point[2])
            };
            let near = scale * (100.0 + ratio);
            let vertices = point(near, [0.0, 0.0])
                + &point(near, [3.0, 1.0])
                + &point(scale * 105.0, [1.0, 2.0]);
            let transform = format!("depth 1 scale 2 2 2 translation {}", point(100.0, [0.0; 2]));
            let num = count(&object("a", "scale 4 5 10"), axis, &transform, &vertices);
            assert_eq!(num, expected, "{axis} {ratio}");
        }
    }
    // 回転した親との間に、回転していないオブジェクトがあっても、角度の誤差を見込む。
    let parents = object("a", "rotation 0 90 0") + &object("b", "depth 1");
    assert_eq!(count(&parents, 4, "depth 2", "0 0 100  3 0 50  0 5 0"), 4);
    // 映す軸の座標に誤差がなければ、ほかの軸の座標がどれほど大きくても、離れた頂点は共有しない。
    assert_eq!(position_num(1, "", "0 0 0  0 2000000 0  1 0 0"), 4);
    assert_eq!(position_num(1, "", "0 0 0  1 2000000 0  1 0 0"), 5);
    let along = "depth 1 translation 0 2000000 0";
    assert_eq!(count(&object("a", ""), 1, along, "1 0 0  1 1 0  3 0 0"), 6);
    assert_eq!(position_num(2, "scale 1e-7 1 1", "0 0 0  0 1 0  1 0 0"), 4);
    assert_eq!(position_num(1, "", "0 0 0  0 1 0  1e-9 0 0"), 4);
}

#[test]
fn 鏡はオブジェクトの座標で映す() {
    // 平行移動した先の原点が、鏡の面になる。
    let model = load_object(
        "translation 10 0 0 mirror 1 mirror_axis 1 vertex 3 { 10 0 0  10 1 0  12 0 0 } face 1 { 3 V(0 1 2) }",
    );
    let [a, b, c] = [f(0.0, 0.0, 0.0), f(0.0, 1.0, 0.0), f(2.0, 0.0, 0.0)];
    assert_eq!(positions(&model, 0), [[a, b, c], [a, f(-2.0, 0.0, 0.0), b]]);
    assert_eq!(model.frames()[0].translate, f(10.0, 0.0, 0.0));
}

#[test]
fn 曲面と回転体は元の面のまま読む() {
    let faces = "vertex 5 { 0 0 0  0 4 0  2 6 0  4 4 0  4 0 0 }
        face 3 { 4 V(0 1 3 4)  3 V(1 2 3)  2 V(0 4) }";
    let expected = load_object(faces);
    assert_eq!(expected.mesh_triangle_num(0), 3);
    for patch in 1..=4 {
        let surface = format!(
            "patch {patch} patchtri 0 segment 4 patchsmoothtri 0 patchlimitsurface 0 \
             lathe 3 lathe_axis 1 lathe_seg 12 {faces}"
        );
        assert_eq!(load_object(&surface), expected, "{patch}");
    }
}

#[test]
fn 使わない部分を読み飛ばす() {
    let body = format!(
        "IncludeXml \"a.mqx\"\r\n\
         Scene {{ pos 0 0 1500 dirlights 1 {{ light {{ dir 0.4 0.5 0.7 }} }} }}\r\n\
         BackImage {{ pers \"}}{{.bmp\" 0 0 1 1 }}\r\n\
         Thumbnail 128 128 24 rgb raw {{ 00ff00ff 1234 }}\r\n\
         Unknown [1] 2 \"3\" (4)\r\n\
         {}MaterialEx2 1 {{ material 0 {{ name \"\" }} }}\r\n{}",
        chunk("Material", &["\"a\""]),
        object(
            "物",
            &format!(
                "uid 5 locking 1 color 0.8 0.4 0.6 color_type 0 normal_weight 1 \
                 {TRIANGLE} vertexattr {{ uid {{ 1 2 3 }} weit {{ 0 0.5 }} }} \
                 facet 30 \"文字\" [7] mirror_dis 1.5"
            )
        )
    );
    let model = load(&body);
    assert_eq!(names(&model), [("物", None)]);
    assert_eq!(model.materials().len(), 2);
    assert_eq!(model.mesh_triangle_num(0), 1);
    assert!((model.frames()[0].smoothing_angle - PI / 6.0).abs() < 1e-6);
}

#[test]
fn 数値の書き方の違いを読む() {
    let model = load_object("vertex 3{-1.5e+1 .5 2.\t1E-1\r\n+3 -0\n4 5 6}face 1{3 V(0 1 2)}");
    assert_eq!(
        positions(&model, 0),
        [[f(-15.0, 0.5, -2.0), f(0.1, 3.0, 0.0), f(4.0, 5.0, -6.0)]]
    );
}

#[test]
fn 文字コードを選ぶ() {
    let name = |code_page: &str, name: &[u8]| {
        let mut bytes = b"Metasequoia Document\nFormat Text Ver 1.2\n".to_vec();
        bytes.extend(code_page.as_bytes());
        bytes.extend(b"\nObject \"");
        bytes.extend(name);
        bytes.extend(b"\" { }");
        load_bytes(&bytes).unwrap().frames()[0].name.clone()
    };
    // 2バイト目が`{`、`}`、`\`と同じ値の文字。
    let shift_jis = b"\x83\x7b\x83\x7d\x83\x5c";
    assert_eq!(name("", shift_jis), "ボマソ");
    assert_eq!(name("CodePage 932", shift_jis), "ボマソ");
    assert_eq!(name("CodePage utf8", "ボ한é".as_bytes()), "ボ한é");
    assert_eq!(name("CodePage 65001", "ボ한é".as_bytes()), "ボ한é");
    assert_eq!(name("CodePage 936", b"\xc4\xe3"), "你");
    assert_eq!(name("CodePage 949", b"\xc7\xd1"), "한");
    assert_eq!(name("CodePage 950", b"\xa7\x41"), "你");
    assert_eq!(name("CodePage 1252", b"\xe9"), "é");
    assert_eq!(name("CodePage 1250", b"a\xe9b"), "a\u{fffd}b");
    // 読めない文字があっても、ほかの部分は読む。
    assert_eq!(name("CodePage utf8", b"a\xffb"), "a\u{fffd}b");
    // 材質の名前と画像のパスも、同じ文字コードで読む。
    let body = format!(
        "CodePage utf8 {} {}",
        chunk(
            "Material",
            &["\"é\" tex(\"한.png\") aplane(\"한a.png\") bump(\"한b.png\")"]
        ),
        object("a", TRIANGLE).replace(") }", ") M(0) }")
    );
    let model = load_bytes(&file(&body)).unwrap();
    assert_eq!(model.materials()[0].name, "é");
    let [texture, bump] = model.textures() else {
        panic!()
    };
    assert_eq!(texture.color_file_path.as_deref(), Some("한.png"));
    assert_eq!(texture.alpha_file_path.as_deref(), Some("한a.png"));
    assert_eq!(bump.color_file_path.as_deref(), Some("한b.png"));
}

#[test]
fn オブジェクトの誤りを返す() {
    for (body, expected) in [
        ("vertex 1 { }", NUM),
        ("vertex 0 { 1 2 3 }", NUM),
        ("vertex 1 { 1 2 }", UNEXPECTED),
        ("vertex { }", UNEXPECTED),
        ("vertex 1 ( )", BRACE),
        ("face 1 { }", NUM),
        ("face 0 { 3 V(0 1 2) }", NUM),
        ("face -1 { }", NUM),
        ("face 1 { V(0 1 2) }", UNEXPECTED),
        ("face 1 { 3 }", CORNER_NUM),
        ("face 1 { 3 V }", BRACE),
        ("face 1 { 2 V(0 1 2) }", CORNER_NUM),
        ("face 1 { 4 V(0 1 2) }", CORNER_NUM),
        ("face 1 { -3 V(0 1 2) }", CORNER_NUM),
        ("face 1 { 3 V(0 a 2) }", UNEXPECTED),
        ("face 1 { 3 V(0 -1 2) }", NO_VERTEX),
        ("face 1 { 3 V(0 1 3) }", NO_VERTEX),
        ("face 1 { 2 V(0 3) }", NO_VERTEX),
        ("face 1 { 3 V(0 1 2) M() }", UNEXPECTED),
        ("face 1 { 3 V(0 1 2) M }", BRACE),
        ("face 1 { 3 V(0 1 2) UV(0 0 0 0 0) }", UNEXPECTED),
        ("face 1 { 3 V(0 1 2) UV(0 0 0 0 0 0 0) }", BRACE),
        ("face 1 { 3 V(0 1 2) COL(0 0) }", UNEXPECTED),
        ("face 1 { 3 V(0 1 2) COL(0 0 0 0) }", BRACE),
        ("scale 1 2", UNEXPECTED),
        ("rotation a", UNEXPECTED),
        ("translation", UNEXPECTED),
        ("depth", UNEXPECTED),
        ("visible -", UNEXPECTED),
        ("shading x", UNEXPECTED),
        ("facet x", UNEXPECTED),
        ("mirror x", UNEXPECTED),
        ("mirror_axis x", UNEXPECTED),
        ("other )", BRACE),
        (
            "BVertex 1 { Vector 1 [12] { } } \" ( } ) }",
            unsupported("バイナリ形式の頂点を含むMQOファイル"),
        ),
    ] {
        // 面が使う、3つの頂点を先に書く。
        let body = format!("vertex 3 {{ 0 0 0 0 1 0 1 0 0 }} {body}");
        let actual = object_error(&body);
        assert_eq!(actual, expected, "{body}");
    }
    for (body, expected) in [
        ("Object { }", UNEXPECTED),
        ("Object \"a\"", TRUNCATED),
        ("}", BRACE),
        (")", BRACE),
        ("Scene { ", TRUNCATED),
        ("Material 1", TRUNCATED),
        ("IncludeXml \"abc", TRUNCATED),
        ("Object \"a", TRUNCATED),
        ("CodePage", UNEXPECTED),
    ] {
        let bytes = format!("Metasequoia Document\nFormat Text Ver 1.0\n{body}");
        let actual = load_bytes(bytes.as_bytes());
        // 数値がないときは、データの終わりでも、数値がないというエラーになる。
        assert_eq!(actual, Err(expected), "{body}");
    }
}

/// 全ての種類の内容を含むファイル。
fn full_file() -> Vec<u8> {
    let materials = chunk(
        "Material",
        &["\"a\" dbls(1) col(1 1 1 1) tex(\"a.png\") bump(\"b\")"],
    );
    let body = format!(
        "depth 0 rotation 1 2 3 mirror 1 mirror_axis 7 {}",
        TRIANGLE.replace(") }", ") M(0) UV(0 0 0 0 0 0) COL(1 2 3) }")
    );
    file(&(format!("Scene {{ a \"b\" }} {materials}") + &object("a", &body)))
}

#[test]
fn 途中で終わるファイルで異常終了しない() {
    let text = full_file();
    assert!(load_bytes(&text).is_ok());
    let end = text.iter().rposition(|&byte| byte == b'}').unwrap();
    let object = text
        .windows(6)
        .position(|bytes| bytes == b"Object")
        .unwrap();
    for length in 0..text.len() {
        let result = load_bytes(&text[..length]);
        // オブジェクトの途中では、必ずエラーになる。
        if (object + 6..=end).contains(&length) {
            assert!(
                matches!(result, Err(ModelError::Corrupted { .. })),
                "{length}"
            );
        }
    }
    // どの1バイトが壊れても、異常終了しない。
    for index in 0..text.len() {
        for byte in *b"\0{}()\"-9a" {
            let mut text = text.clone();
            text[index] = byte;
            let _ = load_bytes(&text);
        }
    }
}

#[test]
fn mqozファイルを読む() {
    let text = file(&object("名前", TRIANGLE));
    let expected = load_bytes(
        &CharCodeFormat::ShiftJis
            .encode(str::from_utf8(&text).unwrap())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(expected.mesh_triangle_num(0), 1);
    let other = ZipFile::new("thumbnail.bmp", b"BM");
    let mqo = |name, method, flags| ZipFile {
        method,
        flags,
        ..ZipFile::new(name, &text)
    };
    // 文字コードの指定がなければ、UTF-8で読む。
    for (files, comment) in [
        (vec![mqo("a.mqo", 8, 0)], &b""[..]),
        (vec![mqo("a.mqo", 0, 0)], b""),
        // 内容の後に大きさを書く形式。
        (vec![other, mqo("日本/語.MQO", 8, 8 | 1 << 11)], b"comment"),
        (
            vec![mqo("a.mqo", 8, 0), ZipFile::new("b.mqo", b"")],
            &[b'x'; 65535],
        ),
    ] {
        let zip = zip(&files, comment);
        assert_eq!(ModelFormat::detect(&zip), Some(ModelFormat::Mqo));
        assert_eq!(load_bytes(&zip).unwrap(), expected);
    }
    // 圧縮せずに入れた別のZIPの、終わりの部分を使わない。
    let inner = zip(&[ZipFile::new("b.mqo", b"")], b"");
    let nested = ZipFile {
        method: 0,
        ..ZipFile::new("t.zip", &inner)
    };
    let nested = zip(&[nested, mqo("a.mqo", 8, 0)], b"");
    assert_eq!(load_bytes(&nested).unwrap(), expected);
    let text = file(&format!(
        "CodePage 932 {}",
        object("a", TRIANGLE).replace('a', "?")
    ));
    let mut shift_jis = text.clone();
    let index = shift_jis.iter().position(|&byte| byte == b'?').unwrap();
    shift_jis.splice(index..=index, *b"\x83\x7b");
    let model = load_bytes(&zip(&[ZipFile::new("a.mqo", &shift_jis)], b"")).unwrap();
    assert_eq!(names(&model), [("ボ", None)]);
}

#[test]
fn mqozファイルの誤りを返す() {
    let text = full_file();
    let good = ZipFile::new("a.mqo", &text);
    let one = |file| load_bytes(&zip(&[file], b""));
    assert_eq!(load_bytes(&zip(&[], b"")), Err(ModelError::UnknownFormat));
    for name in ["a.mqx", "mqo", "a.mqo.txt"] {
        assert_eq!(
            one(ZipFile::new(name, &text)),
            Err(ModelError::UnknownFormat),
            "{name}"
        );
    }
    assert_eq!(
        one(ZipFile::new("a.mqo", b"text")),
        Err(ModelError::UnknownFormat)
    );
    assert_eq!(
        one(ZipFile { flags: 1, ..good }),
        Err(unsupported("暗号化したMQOZファイル"))
    );
    let good = ZipFile::new("a.mqo", &text);
    assert_eq!(
        one(ZipFile { method: 9, ..good }),
        Err(unsupported("Deflate以外で圧縮したMQOZファイル"))
    );

    let bytes = zip(&[ZipFile::new("a.mqo", &text)], b"");
    let directory = bytes
        .windows(4)
        .rposition(|bytes| bytes == b"PK\x01\x02")
        .unwrap();
    let end = bytes
        .windows(4)
        .rposition(|bytes| bytes == b"PK\x05\x06")
        .unwrap();
    let change = |offset: usize, value: &[u8]| {
        let mut bytes = bytes.clone();
        bytes[offset..offset + value.len()].copy_from_slice(value);
        load_bytes(&bytes)
    };
    let size = text.len() as u32;
    let mismatch = corrupted("展開した内容が、ZIPに記録された大きさか検査の値と違います");
    for wrong_size in [size - 1, size + 1, 1 << 28] {
        let result = change(directory + 24, &wrong_size.to_le_bytes());
        assert_eq!(result, Err(mismatch.clone()), "{wrong_size}");
    }
    assert_eq!(
        change(directory + 16, &[bytes[directory + 16] ^ 1]),
        Err(mismatch.clone())
    );
    assert_eq!(
        change(directory + 24, &((1_u32 << 28) + 1).to_le_bytes()),
        Err(ModelError::TooLarge {
            reason: "展開したMQOファイルの大きさ"
        })
    );
    // 名前の5バイトと追加の情報の5バイトの後の、最初の圧縮の種類を、存在しないものにする。
    assert_eq!(
        change(40, &[0xff]),
        Err(corrupted("圧縮したデータを展開できません"))
    );
    for (offset, value) in [
        (end, &b"XX"[..]),
        (directory, b"XX"),
        // 一覧の位置、見出しの位置、圧縮した大きさ、名前の長さ。
        (end + 16, &[0xff; 4]),
        (directory + 42, &[0xff; 4]),
        (directory + 42, &[1]),
        (directory + 20, &[0xff; 4]),
        (directory + 28, &[0xff; 2]),
    ] {
        assert_eq!(change(offset, value), Err(BROKEN_ZIP), "{offset}");
    }
    // 2つ目のファイルの見出しが、正しく始まらない。
    let files = [ZipFile::new("a.bmp", b""), ZipFile::new("a.mqo", &text)];
    let mut second = zip(&files, b"");
    assert!(load_bytes(&second).is_ok());
    let header = (second.windows(4).skip(1))
        .position(|bytes| bytes == b"PK\x03\x04")
        .unwrap();
    second[header + 1] = b'X';
    assert_eq!(load_bytes(&second), Err(BROKEN_ZIP));
    // 記録された大きさより長ければ、検査の値がその大きさまでの内容と合っていても、エラーになる。
    let mut long = zip(&[ZipFile::new("a.mqo", &[&*text, b"    "].concat())], b"");
    let long_directory = (long.windows(4))
        .rposition(|bytes| bytes == b"PK\x01\x02")
        .unwrap();
    for range in [16..20, 24..28] {
        let from = directory + range.start..directory + range.end;
        long[long_directory + range.start..long_directory + range.end]
            .copy_from_slice(&bytes[from]);
    }
    assert_eq!(load_bytes(&long), Err(mismatch.clone()));
    // 記録された大きさを超えたら、残りは展開しない。後半がなくても、展開の失敗にはならない。
    let mut state = 1_u32;
    let noise: Vec<_> = (0..300_000)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect();
    let mut cut = zip(&[ZipFile::new("a.mqo", &noise)], b"");
    let directory = (cut.windows(4))
        .rposition(|bytes| bytes == b"PK\x01\x02")
        .unwrap();
    cut[directory + 20..directory + 24].copy_from_slice(&200_000_u32.to_le_bytes());
    assert_eq!(
        load_bytes(&cut),
        Err(corrupted("圧縮したデータを展開できません"))
    );
    cut[directory + 24..directory + 28].copy_from_slice(&10_u32.to_le_bytes());
    assert_eq!(load_bytes(&cut), Err(mismatch.clone()));
    // 途中で終わっても、どの1バイトが壊れても、異常終了しない。
    for length in 4..bytes.len() {
        assert!(load_bytes(&bytes[..length]).is_err(), "{length}");
    }
    for (index, &byte) in bytes.iter().enumerate() {
        for bit in [1, 0x80] {
            let _ = change(index, &[byte ^ bit]);
        }
    }
}

#[test]
fn 個数の上限を超えるとエラーになる() {
    let too_large = Err(ModelError::TooLarge {
        reason: "メッシュの頂点や、アニメーションのキーなどの個数",
    });
    // 材質は1つを100個と数えるので、短い材質を並べて、上限の近くまで使う。
    let material_num = 44_000;
    let materials = chunk("Material", &vec!["\"\""; material_num]);
    let pentagon =
        "vertex 6 { 0 0 0 0 4 0 2 6 0 4 4 0 4 0 0 9 9 9 } face 2 { 5 V(0 1 2 3 4) 2 V(0 1) }";
    // 面、面の角、三角形に分けたときの角。
    let faces = 2 + 7 + 9;
    let pentagon_cost = 101 + 6 + faces + 100;
    let mirror_cost = 6 + 1 + 5 + 9;
    let long = "x".repeat(1000);
    for (body, cost) in [
        (String::new(), 0),
        // 名前は、バイト数を数える。
        (object("ab", "") + &object("c", ""), 203),
        (object("a", "vertex 2 { 0 0 0 0 0 0 }"), 103),
        // 使う材質ごとに、メッシュを1つ作る。
        (object("a", pentagon), pentagon_cost),
        (
            object("a", &pentagon.replace("4) 2", "4) M(1) 2")),
            pentagon_cost + 100,
        ),
        // 同じ材質でも、オブジェクトごとにメッシュを作る。
        (
            object("a", pentagon) + &object("b", pentagon),
            pentagon_cost * 2,
        ),
        // 線は、鏡に映さない。
        (
            object("a", &format!("mirror 1 mirror_axis 1 {pentagon}")),
            pentagon_cost + mirror_cost,
        ),
        (
            object("a", &format!("mirror 1 mirror_axis 7 {pentagon}")),
            pentagon_cost + mirror_cost * 7,
        ),
    ] {
        // 上限は、ファイルの大きさより4194304だけ多い個数。空白で、ファイルの大きさを合わせる。
        let size = material_num * 100 + cost - 4_194_304;
        let mut text = file(&(materials.clone() + &body));
        assert!(text.len() < size, "{body}");
        text.resize(size, b' ');
        assert!(load_bytes(&text).is_ok(), "{body}");
        assert_eq!(load_bytes(&text[..size - 1]), too_large, "{body}");
        // 圧縮したファイルでは、展開した後の大きさを使わない。
        let zip = zip(&[ZipFile::new("a.mqo", &text)], b"");
        assert_eq!(load_bytes(&zip), too_large, "{body}");
    }
    // 材質の名前と、画像のパス。
    let material = format!("\"{long}\" tex(\"{long}\") aplane(\"{long}\") bump(\"{long}\")");
    let mut materials = vec!["\"\""; material_num];
    materials[0] = &material;
    let body = object("a", &TRIANGLE.replace(") }", ") M(0) }"));
    let size = material_num * 100 + 4000 + (101 + 3 + 1 + 3 + 3 + 100) - 4_194_304;
    let mut text = file(&(chunk("Material", &materials) + &body));
    assert!(text.len() < size);
    text.resize(size, b' ');
    assert!(load_bytes(&text).is_ok());
    assert_eq!(load_bytes(&text[..size - 1]), too_large);
}

#[test]
fn 項目の名前の大文字と小文字を区別しない() {
    let body = |face: &str| {
        chunk("Material", &["\"é\" col(1 0 0 1)"])
            + &object(
                "é",
                &format!(
                    "depth 0 visible 0 mirror 1 mirror_axis 1 vertex 3 {{ 1 2 3 1 5 3 6 2 3 }} {face}"
                ),
            )
    };
    let face = "face 1 { 3 V(0 1 2) M(0) }";
    let expected = load_bytes(&file(&format!("CodePage utf8 {}", body(face)))).unwrap();
    let mixed = body(face)
        .replace("Material", "MATERIAL")
        .replace("Object", "object")
        .replace("depth", "Depth")
        .replace("visible", "VISIBLE")
        .replace("mirror", "Mirror")
        .replace("vertex", "Vertex")
        .replace("face", "Face");
    let mixed = file(&format!("codepage UTF8 {mixed} EOF }}"));
    assert_eq!(load_bytes(&mixed), Ok(expected));
    assert_eq!(
        object_error("bvertex 1 { } } \" ( } ) }"),
        unsupported("バイナリ形式の頂点を含むMQOファイル")
    );
}

#[test]
fn 大きすぎる座標はエラーになる() {
    for body in [
        "translation 0 1e39 0",
        "rotation 1e999 0 0",
        "scale 1 1 1e999",
    ] {
        assert_eq!(
            object_error(body),
            corrupted("オブジェクトの変換か頂点の座標が、小さすぎるか大きすぎます"),
            "{body}"
        );
    }
    for body in [
        "vertex 1 { 1e999 0 0 }".to_owned(),
        "vertex 1 { 0 1e999 0 }".to_owned(),
        // 無限大どうしを足すと、数でない値になる。
        "vertex 1 { 1e999 1e999 0 }".to_owned(),
        "scale 1 1e-38 1 vertex 3 { 0 10 0 0 1 0 1 0 0 }".to_owned(),
        "scale 1 1 1e-38 vertex 3 { 0 0 10 0 1 0 1 0 0 }".to_owned(),
        "translation 1e39 0 0".to_owned(),
        "rotation 0 1e999 0".to_owned(),
        // 逆の変換で、32ビットの小数に収まらなくなる。
        "scale 1e-38 1 1 vertex 3 { 10 0 0 0 1 0 1 0 0 }".to_owned(),
    ] {
        let vertices = if body.contains("vertex") {
            ""
        } else {
            "vertex 1 { 0 0 0 }"
        };
        assert_eq!(
            object_error(&format!("{body} {vertices} face 1 {{ 3 V(0 0 0) }}")),
            corrupted("オブジェクトの変換か頂点の座標が、小さすぎるか大きすぎます"),
            "{body}"
        );
    }
}
