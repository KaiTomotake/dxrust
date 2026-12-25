//! PMDとVMDの内容を、形式の仕様から直接組み立てる道具です。
//!
//! 実装の処理は使いません。`dxrust`の試験でも使います。
#![allow(dead_code)]

use dxrust_core::{CharCodeFormat, math::Vector};

/// `size`バイトの欄に、Shift_JISの名前を書く。残りは、ヌル文字と、MMDが書く`0xfd`で埋める。
pub fn put_name(data: &mut Vec<u8>, name: &str, size: usize) {
    let mut bytes = CharCodeFormat::ShiftJis.encode(name).unwrap();
    if bytes.len() < size {
        bytes.push(0);
    }
    bytes.resize(size, 0xfd);
    data.extend(bytes);
}

fn put_floats(data: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        data.extend(value.to_le_bytes());
    }
}

fn put_vector(data: &mut Vec<u8>, Vector { x, y, z }: Vector) {
    put_floats(data, &[x, y, z]);
}

fn put_count(data: &mut Vec<u8>, count: usize) {
    data.extend(u32::try_from(count).unwrap().to_le_bytes());
}

fn put_short_count(data: &mut Vec<u8>, count: usize) {
    data.extend(u16::try_from(count).unwrap().to_le_bytes());
}

#[derive(Debug, Clone)]
pub struct PmdVertex {
    pub position: Vector,
    pub normal: Vector,
    pub uv: [f32; 2],
    pub bones: [u16; 2],
    pub weight: u8,
    pub edge: u8,
}

impl Default for PmdVertex {
    fn default() -> Self {
        Self {
            position: Vector::default(),
            normal: Vector::new(0.0, 0.0, -1.0),
            uv: [0.0; 2],
            bones: [0; 2],
            weight: 100,
            edge: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PmdMaterial {
    pub diffuse: [f32; 4],
    pub power: f32,
    pub specular: [f32; 3],
    pub ambient: [f32; 3],
    pub toon: u8,
    pub edge: u8,
    /// 面の頂点の個数。面の個数の3倍。
    pub index_num: u32,
    pub texture: &'static str,
}

impl Default for PmdMaterial {
    fn default() -> Self {
        Self {
            diffuse: [1.0; 4],
            power: 5.0,
            specular: [0.0; 3],
            ambient: [0.5; 3],
            toon: 0xff,
            edge: 0,
            index_num: 3,
            texture: "",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PmdBone {
    pub name: &'static str,
    pub parent: u16,
    pub position: Vector,
}

/// 親がないことを表す、親の番号。
pub const NO_PARENT: u16 = 0xffff;

#[derive(Debug, Clone)]
pub struct PmdIk {
    pub goal: u16,
    pub target: u16,
    pub iterations: u16,
    pub limit_angle: f32,
    pub chain: Vec<u16>,
}

#[derive(Debug, Clone)]
pub struct PmdSkin {
    pub name: &'static str,
    pub vertices: Vec<(u32, Vector)>,
}

/// 表情より後の部分を、どこまで書くか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum PmdEnd {
    /// 表情まで。
    #[default]
    Skins,
    /// 画面に並べる表情の番号まで。
    SkinDisplay,
    /// 画面に並べるボーンの枠の名前まで。
    GroupNames,
    /// 枠に入れるボーンまで。
    Groups,
    /// 英語の名前まで。
    English,
    /// トゥーンの画像の名前まで。
    Toons,
    /// 剛体とジョイントまで。
    Physics,
}

#[derive(Debug, Clone)]
pub struct PmdBody {
    pub name: &'static str,
    /// ボーンの番号。`NO_PARENT`なら、ない。
    pub bone: u16,
    pub group_index: u8,
    pub group_target: u16,
    pub shape: u8,
    pub size: Vector,
    /// ボーンからの位置。
    pub position: Vector,
    pub rotation: Vector,
    pub weight: f32,
    /// 移動の減衰、回転の減衰、反発力、摩擦力。
    pub rates: [f32; 4],
    pub body_type: u8,
}

impl Default for PmdBody {
    /// 半径が0.5で、質量が1の、物理演算で動く球。
    fn default() -> Self {
        Self {
            name: "剛体",
            bone: 0,
            group_index: 0,
            group_target: 0,
            shape: 0,
            size: Vector::new(0.5, 0.0, 0.0),
            position: Vector::default(),
            rotation: Vector::default(),
            weight: 1.0,
            rates: [0.0; 4],
            body_type: 1,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PmdJoint {
    pub name: &'static str,
    pub bodies: [u32; 2],
    pub position: Vector,
    pub rotation: Vector,
    /// 移動の下限と上限、回転の下限と上限。
    pub limits: [Vector; 4],
    /// 移動と回転のばねの強さ。
    pub springs: [Vector; 2],
}

#[derive(Debug, Clone, Default)]
pub struct Pmd {
    pub vertices: Vec<PmdVertex>,
    pub indices: Vec<u16>,
    pub materials: Vec<PmdMaterial>,
    pub bones: Vec<PmdBone>,
    pub iks: Vec<PmdIk>,
    pub skins: Vec<PmdSkin>,
    pub end: PmdEnd,
    pub has_english: bool,
    pub toons: [&'static str; 10],
    pub bodies: Vec<PmdBody>,
    pub joints: Vec<PmdJoint>,
}

impl Pmd {
    pub fn bytes(&self) -> Vec<u8> {
        let mut data = b"Pmd".to_vec();
        put_floats(&mut data, &[1.0]);
        put_name(&mut data, "モデル", 20);
        put_name(&mut data, "説明", 256);
        put_count(&mut data, self.vertices.len());
        for vertex in &self.vertices {
            put_vector(&mut data, vertex.position);
            put_vector(&mut data, vertex.normal);
            put_floats(&mut data, &vertex.uv);
            data.extend(vertex.bones.map(u16::to_le_bytes).as_flattened());
            data.extend([vertex.weight, vertex.edge]);
        }
        put_count(&mut data, self.indices.len());
        for index in &self.indices {
            data.extend(index.to_le_bytes());
        }
        put_count(&mut data, self.materials.len());
        for material in &self.materials {
            put_floats(&mut data, &material.diffuse);
            put_floats(&mut data, &[material.power]);
            put_floats(&mut data, &material.specular);
            put_floats(&mut data, &material.ambient);
            data.extend([material.toon, material.edge]);
            data.extend(material.index_num.to_le_bytes());
            put_name(&mut data, material.texture, 20);
        }
        put_short_count(&mut data, self.bones.len());
        for bone in &self.bones {
            put_name(&mut data, bone.name, 20);
            data.extend(bone.parent.to_le_bytes());
            // 先端のボーン、種類、IKのボーン。
            data.extend([0, 0, 1, 0, 0]);
            put_vector(&mut data, bone.position);
        }
        put_short_count(&mut data, self.iks.len());
        for ik in &self.iks {
            data.extend(ik.goal.to_le_bytes());
            data.extend(ik.target.to_le_bytes());
            data.push(ik.chain.len().try_into().unwrap());
            data.extend(ik.iterations.to_le_bytes());
            put_floats(&mut data, &[ik.limit_angle]);
            for bone in &ik.chain {
                data.extend(bone.to_le_bytes());
            }
        }
        put_short_count(&mut data, self.skins.len());
        for (index, skin) in self.skins.iter().enumerate() {
            put_name(&mut data, skin.name, 20);
            put_count(&mut data, skin.vertices.len());
            data.push(u8::from(index > 0));
            for &(index, position) in &skin.vertices {
                data.extend(index.to_le_bytes());
                put_vector(&mut data, position);
            }
        }
        self.put_tail(&mut data);
        data
    }

    fn put_tail(&self, data: &mut Vec<u8>) {
        const GROUP_NUM: usize = 2;
        let skin_num = self.skins.len().saturating_sub(1);
        if self.end >= PmdEnd::SkinDisplay {
            data.push(skin_num as u8);
            data.extend((1..=skin_num as u16).flat_map(u16::to_le_bytes));
        }
        if self.end >= PmdEnd::GroupNames {
            data.push(GROUP_NUM as u8);
            put_name(data, "体", 50);
            put_name(data, "足", 50);
        }
        if self.end >= PmdEnd::Groups {
            put_count(data, 3);
            data.extend([0, 0, 1, 1, 0, 2, 1, 0, 1]);
        }
        if self.end >= PmdEnd::English {
            data.push(self.has_english.into());
            if self.has_english {
                put_name(data, "model", 20);
                put_name(data, "comment", 256);
                for _ in &self.bones {
                    put_name(data, "bone", 20);
                }
                for _ in 0..skin_num {
                    put_name(data, "skin", 20);
                }
                for _ in 0..GROUP_NUM {
                    put_name(data, "group", 50);
                }
            }
        }
        if self.end >= PmdEnd::Toons {
            for toon in self.toons {
                put_name(data, toon, 100);
            }
        }
        if self.end >= PmdEnd::Physics {
            put_count(data, self.bodies.len());
            for body in &self.bodies {
                put_name(data, body.name, 20);
                data.extend(body.bone.to_le_bytes());
                data.push(body.group_index);
                data.extend(body.group_target.to_le_bytes());
                data.push(body.shape);
                for vector in [body.size, body.position, body.rotation] {
                    put_vector(data, vector);
                }
                put_floats(data, &[body.weight]);
                put_floats(data, &body.rates);
                data.push(body.body_type);
            }
            put_count(data, self.joints.len());
            for joint in &self.joints {
                put_name(data, joint.name, 20);
                data.extend(joint.bodies.map(u32::to_le_bytes).as_flattened());
                let vectors = [joint.position, joint.rotation].into_iter();
                for vector in vectors.chain(joint.limits).chain(joint.springs) {
                    put_vector(data, vector);
                }
            }
        }
    }
}

/// 曲線の2つの制御点。`[x1, y1, x2, y2]`で、値は0から127まで。
pub type Curve = [u8; 4];

pub const LINEAR: Curve = [20, 20, 107, 107];

#[derive(Debug, Clone)]
pub struct VmdBone {
    pub name: &'static str,
    pub frame: u32,
    pub position: Vector,
    pub rotation: [f32; 4],
    /// X、Y、Z座標と、回転の曲線。
    pub curves: [Curve; 4],
    /// 物理演算を使わない印を付けるか。
    pub disables_physics: bool,
}

impl Default for VmdBone {
    fn default() -> Self {
        Self {
            name: "",
            frame: 0,
            position: Vector::default(),
            rotation: [0.0, 0.0, 0.0, 1.0],
            curves: [LINEAR; 4],
            disables_physics: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct VmdCamera {
    pub frame: u32,
    pub length: f32,
    pub location: Vector,
    pub rotate: Vector,
    /// X、Y、Z座標、回転、距離、視野角の曲線。
    pub curves: [Curve; 6],
    pub view_angle: u32,
    pub perspective: u8,
}

impl Default for VmdCamera {
    fn default() -> Self {
        Self {
            frame: 0,
            length: 0.0,
            location: Vector::default(),
            rotate: Vector::default(),
            curves: [LINEAR; 6],
            view_angle: 30,
            perspective: 0,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Vmd {
    pub bones: Vec<VmdBone>,
    /// 表情の名前、フレーム番号、強さ。
    pub shapes: Vec<(&'static str, u32, f32)>,
    pub cameras: Vec<VmdCamera>,
}

impl Vmd {
    pub fn bytes(&self) -> Vec<u8> {
        let mut data = self.bytes_without_cameras();
        put_count(&mut data, self.cameras.len());
        for camera in &self.cameras {
            data.extend(camera.frame.to_le_bytes());
            put_floats(&mut data, &[camera.length]);
            put_vector(&mut data, camera.location);
            put_vector(&mut data, camera.rotate);
            for [x1, y1, x2, y2] in camera.curves {
                data.extend([x1, x2, y1, y2]);
            }
            data.extend(camera.view_angle.to_le_bytes());
            data.push(camera.perspective);
        }
        // 照明、影、表示とIKの切り替え。使わない部分。
        data.extend([0; 12]);
        data
    }

    /// 表情のキーまでの内容。
    pub fn bytes_without_cameras(&self) -> Vec<u8> {
        let mut data = self.bytes_without_shapes();
        put_count(&mut data, self.shapes.len());
        for &(name, frame, rate) in &self.shapes {
            put_vmd_name(&mut data, name);
            data.extend(frame.to_le_bytes());
            put_floats(&mut data, &[rate]);
        }
        data
    }

    /// ボーンのキーまでの内容。
    pub fn bytes_without_shapes(&self) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend(b"Vocaloid Motion Data 0002");
        data.extend([0; 5]);
        put_name(&mut data, "モデル", 20);
        put_count(&mut data, self.bones.len());
        for bone in &self.bones {
            put_vmd_name(&mut data, bone.name);
            data.extend(bone.frame.to_le_bytes());
            put_vector(&mut data, bone.position);
            put_floats(&mut data, &bone.rotation);
            let mut curves = interpolation(&bone.curves);
            if bone.disables_physics {
                // 曲線の値を1バイトずらして繰り返す部分に、MMDが上書きする印。
                curves[2..4].copy_from_slice(&[0x63, 0x0f]);
            }
            data.extend(curves);
        }
        data
    }
}

/// 名前を、15バイトまでで切って書く。
fn put_vmd_name(data: &mut Vec<u8>, name: &str) {
    let start = data.len();
    put_name(data, name, 15);
    data.truncate(start + 15);
}

/// 補間の64バイト。`[x1, y1, x2, y2]`の4行に、X、Y、Z、回転を並べた16バイトを、1バイトずつずらして4回書く。
fn interpolation(curves: &[Curve; 4]) -> [u8; 64] {
    let mut data = [0; 64];
    let line: Vec<u8> = (0..4)
        .flat_map(|value| curves.map(|curve| curve[value]))
        .collect();
    for shift in 0..4 {
        for (index, slot) in data[shift * 16..][..16].iter_mut().enumerate() {
            *slot = line.get(index + shift).copied().unwrap_or(1);
        }
    }
    data
}
