//! Xファイルの内容を、テキスト形式とバイナリ形式の仕様から直接組み立てる道具です。
//!
//! 実装の読み込みと保存の処理は使いません。
#![allow(dead_code)]

use dxrust_core::CharCodeFormat;

/// オブジェクトの中に並ぶもの。
#[derive(Debug, Clone)]
pub enum Item {
    Integers(Vec<i32>),
    Floats(Vec<f64>),
    String(String),
    Reference(&'static str),
    Object(Object),
}

/// `テンプレート 名前 { ... }`。
#[derive(Debug, Clone)]
pub struct Object {
    pub template: &'static str,
    pub name: &'static str,
    pub items: Vec<Item>,
}

pub fn object(template: &'static str, name: &'static str, items: Vec<Item>) -> Object {
    Object {
        template,
        name,
        items,
    }
}

impl From<Object> for Item {
    fn from(object: Object) -> Self {
        Self::Object(object)
    }
}

pub fn ints(values: &[i32]) -> Item {
    Item::Integers(values.to_vec())
}

pub fn floats(values: &[f64]) -> Item {
    Item::Floats(values.to_vec())
}

pub fn string(text: &str) -> Item {
    Item::String(text.to_owned())
}

/// 個数と、3つずつの値。
pub fn vectors(vectors: &[[f64; 3]]) -> [Item; 2] {
    [
        ints(&[vectors.len() as i32]),
        floats(vectors.as_flattened()),
    ]
}

/// 面の個数と、面ごとの角の個数と番号。
pub fn faces(faces: &[&[i32]]) -> Item {
    let mut values = vec![faces.len() as i32];
    for face in faces {
        values.push(face.len() as i32);
        values.extend_from_slice(face);
    }
    Item::Integers(values)
}

pub fn mesh(
    name: &'static str,
    positions: &[[f64; 3]],
    face: &[&[i32]],
    children: Vec<Object>,
) -> Object {
    let mut items = vectors(positions).to_vec();
    items.push(faces(face));
    items.extend(children.into_iter().map(Item::Object));
    object("Mesh", name, items)
}

/// 三角形が1つのメッシュ。
pub fn triangle(name: &'static str, children: Vec<Object>) -> Object {
    let positions = [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];
    mesh(name, &positions, &[&[0, 1, 2]], children)
}

pub fn frame(name: &'static str, items: Vec<Item>) -> Object {
    object("Frame", name, items)
}

pub fn transform(matrix: [f64; 16]) -> Object {
    object("FrameTransformMatrix", "", vec![floats(&matrix)])
}

/// 平行移動だけの行列。
pub const fn translation(x: f64, y: f64, z: f64) -> [f64; 16] {
    [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, z, 1.0,
    ]
}

pub fn material(name: &'static str, face_color: [f64; 4], texture: Option<&str>) -> Object {
    let mut items = vec![
        floats(&face_color),
        floats(&[8.0, 0.25, 0.5, 0.75, 0.125, 0.375, 0.625]),
    ];
    if let Some(path) = texture {
        items.push(object("TextureFilename", "", vec![string(path)]).into());
    }
    object("Material", name, items)
}

pub fn skin_weights(bone: &str, weights: &[(i32, f64)], offset: [f64; 16]) -> Object {
    let mut indices = vec![weights.len() as i32];
    indices.extend(weights.iter().map(|weight| weight.0));
    let mut values: Vec<_> = weights.iter().map(|weight| weight.1).collect();
    values.extend(offset);
    let items = vec![string(bone), Item::Integers(indices), Item::Floats(values)];
    object("SkinWeights", "", items)
}

pub fn animation_key(key_type: i32, keys: &[(i32, &[f64])]) -> Object {
    let mut items = vec![ints(&[key_type, keys.len() as i32])];
    for (time, values) in keys {
        items.push(ints(&[*time, values.len() as i32]));
        items.push(floats(values));
    }
    object("AnimationKey", "", items)
}

pub fn animation(frame: &'static str, keys: Vec<Object>) -> Object {
    let mut items = vec![Item::Reference(frame)];
    items.extend(keys.into_iter().map(Item::Object));
    object("Animation", "", items)
}

fn encode(text: &str) -> Vec<u8> {
    CharCodeFormat::ShiftJis.encode(text).unwrap()
}

/// テキスト形式のファイル。
pub fn text(objects: &[Object]) -> Vec<u8> {
    let mut text = String::new();
    for object in objects {
        write_text(object, &mut text);
    }
    text_file(&text)
}

/// `body`にヘッダーを付ける。
pub fn text_file(body: &str) -> Vec<u8> {
    encode(&format!("xof 0303txt 0032\n{body}"))
}

fn write_text(object: &Object, text: &mut String) {
    let Object {
        template,
        name,
        items,
    } = object;
    *text += &format!("{template} {name} {{\n");
    for item in items {
        match item {
            Item::Integers(values) => {
                for value in values {
                    *text += &format!("{value};");
                }
            }
            Item::Floats(values) => {
                for value in values {
                    *text += &format!("{value:?},");
                }
            }
            Item::String(string) => *text += &format!("\"{string}\";"),
            Item::Reference(name) => *text += &format!("{{{name}}}"),
            Item::Object(object) => write_text(object, text),
        }
        text.push('\n');
    }
    *text += "}\n";
}

/// バイナリ形式のファイル。`bits`は、小数のビット数。
pub fn binary(objects: &[Object], bits: u32) -> Vec<u8> {
    let mut file = format!("xof 0303bin {bits:04}").into_bytes();
    for object in objects {
        write_binary(object, bits, &mut file);
    }
    file
}

const NAME: u16 = 1;
const STRING: u16 = 2;
const INTEGER_LIST: u16 = 6;
const FLOAT_LIST: u16 = 7;
const OPEN_BRACE: u16 = 10;
const CLOSE_BRACE: u16 = 11;
const SEMICOLON: u16 = 20;

pub fn token(kind: u16) -> Vec<u8> {
    kind.to_le_bytes().to_vec()
}

/// 個数を付けた値の並び。
fn list(kind: u16, num: usize, values: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    let mut bytes = token(kind);
    bytes.extend((num as u32).to_le_bytes());
    bytes.extend(values.into_iter().flatten());
    bytes
}

fn write_binary(object: &Object, bits: u32, file: &mut Vec<u8>) {
    let name = |name: &str| {
        let bytes = encode(name);
        list(NAME, bytes.len(), [bytes])
    };
    file.extend(name(object.template));
    if !object.name.is_empty() {
        file.extend(name(object.name));
    }
    file.extend(token(OPEN_BRACE));
    for item in &object.items {
        file.extend(match item {
            Item::Integers(values) => {
                let bytes = values.iter().map(|value| value.to_le_bytes().to_vec());
                list(INTEGER_LIST, values.len(), bytes)
            }
            Item::Floats(values) if bits == 64 => {
                let bytes = values.iter().map(|value| value.to_le_bytes().to_vec());
                list(FLOAT_LIST, values.len(), bytes)
            }
            Item::Floats(values) => {
                let bytes = values
                    .iter()
                    .map(|&value| (value as f32).to_le_bytes().to_vec());
                list(FLOAT_LIST, values.len(), bytes)
            }
            Item::String(text) => {
                let bytes = encode(text);
                [list(STRING, bytes.len(), [bytes]), token(SEMICOLON)].concat()
            }
            Item::Reference(reference) => {
                [token(OPEN_BRACE), name(reference), token(CLOSE_BRACE)].concat()
            }
            Item::Object(object) => {
                write_binary(object, bits, file);
                continue;
            }
        });
    }
    file.extend(token(CLOSE_BRACE));
}
