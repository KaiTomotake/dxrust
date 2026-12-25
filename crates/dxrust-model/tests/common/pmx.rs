//! PMXの内容を、形式の仕様から直接組み立てる道具です。
//!
//! 実装の処理は使いません。`dxrust`の試験でも使います。
#![allow(dead_code)]

use dxrust_core::math::Vector;

/// 番号の大きさ。バイト数です。
#[derive(Debug, Clone, Copy)]
pub struct Sizes {
    pub vertex: u8,
    pub texture: u8,
    pub material: u8,
    pub bone: u8,
    pub morph: u8,
    pub rigid_body: u8,
}

impl Sizes {
    pub const fn all(size: u8) -> Self {
        Self {
            vertex: size,
            texture: size,
            material: size,
            bone: size,
            morph: size,
            rigid_body: size,
        }
    }
}

/// 頂点の変形方式。番号はボーンのもの。
#[derive(Debug, Clone)]
pub enum Deform {
    Bdef1(i32),
    Bdef2([i32; 2], f32),
    Bdef4([i32; 4], [f32; 4]),
    Sdef([i32; 2], f32),
}

#[derive(Debug, Clone)]
pub struct PmxVertex {
    pub position: Vector,
    pub normal: Vector,
    pub uv: [f32; 2],
    pub deform: Deform,
    pub edge_scale: f32,
}

impl Default for PmxVertex {
    fn default() -> Self {
        Self {
            position: Vector::default(),
            normal: Vector::new(0.0, 0.0, -1.0),
            uv: [0.0; 2],
            deform: Deform::Bdef1(0),
            edge_scale: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum PmxToon {
    /// 画像の一覧の番号。
    Texture(i32),
    Shared(u8),
}

#[derive(Debug, Clone)]
pub struct PmxMaterial {
    /// 日本語と英語の名前。
    pub names: [&'static str; 2],
    pub diffuse: [f32; 4],
    pub specular: [f32; 3],
    pub power: f32,
    pub ambient: [f32; 3],
    pub flags: u8,
    pub edge_color: [f32; 4],
    pub edge_size: f32,
    pub texture: i32,
    pub sphere: i32,
    pub sphere_mode: u8,
    pub toon: PmxToon,
    /// 面の頂点の個数。面の個数の3倍。
    pub index_num: u32,
}

impl Default for PmxMaterial {
    fn default() -> Self {
        Self {
            names: ["材質", "material"],
            diffuse: [1.0; 4],
            specular: [0.0; 3],
            power: 5.0,
            ambient: [0.5; 3],
            flags: 0,
            edge_color: [0.0, 0.0, 0.0, 1.0],
            edge_size: 1.0,
            texture: -1,
            sphere: -1,
            sphere_mode: 0,
            toon: PmxToon::Texture(-1),
            index_num: 3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PmxLink {
    pub bone: i32,
    /// 各軸の角度の下限と上限。
    pub limit: Option<[Vector; 2]>,
}

#[derive(Debug, Clone)]
pub struct PmxIk {
    pub target: i32,
    pub iterations: i32,
    pub limit_angle: f32,
    pub links: Vec<PmxLink>,
}

/// 付与。元のボーンの番号と、付与率。
#[derive(Debug, Clone, Copy)]
pub struct PmxAppend {
    pub source: i32,
    pub ratio: f32,
    pub rotates: bool,
    pub translates: bool,
}

#[derive(Debug, Clone)]
pub struct PmxBone {
    pub names: [&'static str; 2],
    pub position: Vector,
    pub parent: i32,
    pub layer: i32,
    /// 付与とIK以外のフラグ。
    pub flags: u16,
    pub append: Option<PmxAppend>,
    pub ik: Option<PmxIk>,
}

impl Default for PmxBone {
    fn default() -> Self {
        Self {
            names: ["ボーン", "bone"],
            position: Vector::default(),
            parent: -1,
            layer: 0,
            // 回転、移動、表示、操作ができる。
            flags: 0x001e,
            append: None,
            ik: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum MorphData {
    Group(Vec<(i32, f32)>),
    Vertex(Vec<(u32, Vector)>),
    Bone(Vec<i32>),
    /// 種類は3から7まで。
    Uv(u8, Vec<u32>),
    Material(Vec<i32>),
}

#[derive(Debug, Clone)]
pub struct PmxMorph {
    pub names: [&'static str; 2],
    pub data: MorphData,
}

#[derive(Debug, Clone)]
pub struct PmxBody {
    pub names: [&'static str; 2],
    /// ボーンの番号。負なら、ない。
    pub bone: i32,
    pub group_index: u8,
    pub group_target: u16,
    pub shape: u8,
    pub size: Vector,
    /// モデルの座標での位置。
    pub position: Vector,
    pub rotation: Vector,
    pub weight: f32,
    /// 移動の減衰、回転の減衰、反発力、摩擦力。
    pub rates: [f32; 4],
    pub body_type: u8,
}

impl Default for PmxBody {
    /// 半径が0.5で、質量が1の、物理演算で動く球。
    fn default() -> Self {
        Self {
            names: ["剛体", "body"],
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
pub struct PmxJoint {
    pub names: [&'static str; 2],
    pub joint_type: u8,
    pub bodies: [i32; 2],
    pub position: Vector,
    pub rotation: Vector,
    /// 移動の下限と上限、回転の下限と上限。
    pub limits: [Vector; 4],
    /// 移動と回転のばねの強さ。
    pub springs: [Vector; 2],
}

/// 表示枠の要素。
#[derive(Debug, Clone, Copy)]
pub enum PmxDisplay {
    Bone(i32),
    Morph(i32),
    /// 仕様にない種類。
    Other(u8),
}

#[derive(Debug, Clone)]
pub struct Pmx {
    pub is_utf8: bool,
    pub extra_uv_num: u8,
    pub sizes: Sizes,
    pub vertices: Vec<PmxVertex>,
    pub indices: Vec<u32>,
    pub textures: Vec<&'static str>,
    pub materials: Vec<PmxMaterial>,
    pub bones: Vec<PmxBone>,
    pub morphs: Vec<PmxMorph>,
    /// 表示枠の「Root」に入れる要素。
    pub displays: Vec<PmxDisplay>,
    pub bodies: Vec<PmxBody>,
    pub joints: Vec<PmxJoint>,
}

impl Default for Pmx {
    fn default() -> Self {
        Self {
            is_utf8: false,
            extra_uv_num: 0,
            sizes: Sizes::all(1),
            vertices: Vec::new(),
            indices: Vec::new(),
            textures: Vec::new(),
            materials: Vec::new(),
            bones: Vec::new(),
            morphs: Vec::new(),
            displays: Vec::new(),
            bodies: Vec::new(),
            joints: Vec::new(),
        }
    }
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

/// 符号のある番号を書く。
fn put_index(data: &mut Vec<u8>, index: i32, size: u8) {
    match size {
        1 => data.extend(i8::try_from(index).unwrap().to_le_bytes()),
        2 => data.extend(i16::try_from(index).unwrap().to_le_bytes()),
        _ => data.extend(index.to_le_bytes()),
    }
}

/// 頂点の番号を書く。2バイト以下では、符号がない。
fn put_vertex_index(data: &mut Vec<u8>, index: u32, size: u8) {
    match size {
        1 => data.push(index.try_into().unwrap()),
        2 => data.extend(u16::try_from(index).unwrap().to_le_bytes()),
        _ => data.extend(index.to_le_bytes()),
    }
}

impl Pmx {
    /// 識別子から、番号の大きさまでの大きさ。
    pub const HEADER_SIZE: usize = 17;

    fn put_text(&self, data: &mut Vec<u8>, text: &str) {
        let bytes: Vec<u8> = if self.is_utf8 {
            text.as_bytes().to_vec()
        } else {
            text.encode_utf16().flat_map(u16::to_le_bytes).collect()
        };
        put_count(data, bytes.len());
        data.extend(bytes);
    }

    fn put_texts(&self, data: &mut Vec<u8>, texts: [&str; 2]) {
        for text in texts {
            self.put_text(data, text);
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut data = self.bytes_without_tail();
        // 表示枠。
        put_count(&mut data, 2);
        self.put_texts(&mut data, ["Root", "Root"]);
        data.push(1);
        put_count(&mut data, self.displays.len());
        for display in &self.displays {
            match *display {
                PmxDisplay::Bone(index) => {
                    data.push(0);
                    put_index(&mut data, index, self.sizes.bone);
                }
                PmxDisplay::Morph(index) => {
                    data.push(1);
                    put_index(&mut data, index, self.sizes.morph);
                }
                PmxDisplay::Other(display_type) => data.extend([display_type, 0, 0, 0, 0]),
            }
        }
        self.put_texts(&mut data, ["表情", ""]);
        data.push(0);
        put_count(&mut data, 0);
        put_count(&mut data, self.bodies.len());
        for body in &self.bodies {
            self.put_body(&mut data, body);
        }
        put_count(&mut data, self.joints.len());
        for joint in &self.joints {
            self.put_joint(&mut data, joint);
        }
        data
    }

    fn put_body(&self, data: &mut Vec<u8>, body: &PmxBody) {
        self.put_texts(data, body.names);
        put_index(data, body.bone, self.sizes.bone);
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

    fn put_joint(&self, data: &mut Vec<u8>, joint: &PmxJoint) {
        self.put_texts(data, joint.names);
        data.push(joint.joint_type);
        for body in joint.bodies {
            put_index(data, body, self.sizes.rigid_body);
        }
        let vectors = [joint.position, joint.rotation].into_iter();
        for vector in vectors.chain(joint.limits).chain(joint.springs) {
            put_vector(data, vector);
        }
    }

    /// モーフまでの内容。
    pub fn bytes_without_tail(&self) -> Vec<u8> {
        let mut data = b"PMX ".to_vec();
        put_floats(&mut data, &[2.0]);
        let sizes = self.sizes;
        data.extend([
            8,
            u8::from(self.is_utf8),
            self.extra_uv_num,
            sizes.vertex,
            sizes.texture,
            sizes.material,
            sizes.bone,
            sizes.morph,
            sizes.rigid_body,
        ]);
        assert_eq!(data.len(), Self::HEADER_SIZE);
        self.put_texts(&mut data, ["モデル", "model"]);
        self.put_texts(&mut data, ["説明", ""]);

        put_count(&mut data, self.vertices.len());
        for vertex in &self.vertices {
            self.put_vertex(&mut data, vertex);
        }
        put_count(&mut data, self.indices.len());
        for &index in &self.indices {
            put_vertex_index(&mut data, index, sizes.vertex);
        }
        put_count(&mut data, self.textures.len());
        for texture in &self.textures {
            self.put_text(&mut data, texture);
        }
        put_count(&mut data, self.materials.len());
        for material in &self.materials {
            self.put_material(&mut data, material);
        }
        put_count(&mut data, self.bones.len());
        for bone in &self.bones {
            self.put_bone(&mut data, bone);
        }
        put_count(&mut data, self.morphs.len());
        for morph in &self.morphs {
            self.put_morph(&mut data, morph);
        }
        data
    }

    fn put_vertex(&self, data: &mut Vec<u8>, vertex: &PmxVertex) {
        put_vector(data, vertex.position);
        put_vector(data, vertex.normal);
        put_floats(data, &vertex.uv);
        for _ in 0..self.extra_uv_num {
            put_floats(data, &[7.0, 8.0, 9.0, 10.0]);
        }
        let mut put = |weight_type: u8, bones: &[i32], weights: &[f32]| {
            data.push(weight_type);
            for &bone in bones {
                put_index(data, bone, self.sizes.bone);
            }
            put_floats(data, weights);
        };
        match &vertex.deform {
            Deform::Bdef1(bone) => put(0, &[*bone], &[]),
            Deform::Bdef2(bones, weight) => put(1, bones, &[*weight]),
            Deform::Bdef4(bones, weights) => put(2, bones, weights),
            Deform::Sdef(bones, weight) => put(
                3,
                bones,
                &[
                    *weight, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0, 19.0,
                ],
            ),
        }
        put_floats(data, &[vertex.edge_scale]);
    }

    fn put_material(&self, data: &mut Vec<u8>, material: &PmxMaterial) {
        self.put_texts(data, material.names);
        put_floats(data, &material.diffuse);
        put_floats(data, &material.specular);
        put_floats(data, &[material.power]);
        put_floats(data, &material.ambient);
        data.push(material.flags);
        put_floats(data, &material.edge_color);
        put_floats(data, &[material.edge_size]);
        put_index(data, material.texture, self.sizes.texture);
        put_index(data, material.sphere, self.sizes.texture);
        data.push(material.sphere_mode);
        match material.toon {
            PmxToon::Texture(index) => {
                data.push(0);
                put_index(data, index, self.sizes.texture);
            }
            PmxToon::Shared(number) => data.extend([1, number]),
        }
        self.put_text(data, "メモ");
        data.extend(material.index_num.to_le_bytes());
    }

    fn put_bone(&self, data: &mut Vec<u8>, bone: &PmxBone) {
        let size = self.sizes.bone;
        self.put_texts(data, bone.names);
        put_vector(data, bone.position);
        put_index(data, bone.parent, size);
        data.extend(bone.layer.to_le_bytes());
        let mut flags = bone.flags;
        if let Some(append) = bone.append {
            flags |= u16::from(append.rotates) << 8 | u16::from(append.translates) << 9;
        }
        if bone.ik.is_some() {
            flags |= 0x0020;
        }
        data.extend(flags.to_le_bytes());
        // 接続先。番号か、位置の差。
        if flags & 0x0001 != 0 {
            put_index(data, 0, size);
        } else {
            put_floats(data, &[1.0; 3]);
        }
        if let Some(append) = bone.append {
            put_index(data, append.source, size);
            put_floats(data, &[append.ratio]);
        }
        // 固定する軸、ローカル軸のX軸とZ軸、外部親のキー。
        if flags & 0x0400 != 0 {
            put_floats(data, &[1.0, 0.0, 0.0]);
        }
        if flags & 0x0800 != 0 {
            put_floats(data, &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
        }
        if flags & 0x2000 != 0 {
            put_count(data, 5);
        }
        if let Some(ik) = &bone.ik {
            put_index(data, ik.target, size);
            data.extend(ik.iterations.to_le_bytes());
            put_floats(data, &[ik.limit_angle]);
            put_count(data, ik.links.len());
            for link in &ik.links {
                put_index(data, link.bone, size);
                data.push(link.limit.is_some().into());
                for limit in link.limit.iter().flatten() {
                    put_vector(data, *limit);
                }
            }
        }
    }

    fn put_morph(&self, data: &mut Vec<u8>, morph: &PmxMorph) {
        let sizes = self.sizes;
        self.put_texts(data, morph.names);
        let (morph_type, num) = match &morph.data {
            MorphData::Group(items) => (0, items.len()),
            MorphData::Vertex(items) => (1, items.len()),
            MorphData::Bone(items) => (2, items.len()),
            MorphData::Uv(morph_type, items) => (*morph_type, items.len()),
            MorphData::Material(items) => (8, items.len()),
        };
        // 口の分類。
        data.extend([3, morph_type]);
        put_count(data, num);
        match &morph.data {
            MorphData::Group(items) => {
                for &(index, rate) in items {
                    put_index(data, index, sizes.morph);
                    put_floats(data, &[rate]);
                }
            }
            MorphData::Vertex(items) => {
                for &(index, offset) in items {
                    put_vertex_index(data, index, sizes.vertex);
                    put_vector(data, offset);
                }
            }
            MorphData::Bone(items) => {
                for &index in items {
                    put_index(data, index, sizes.bone);
                    put_floats(data, &[1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0]);
                }
            }
            MorphData::Uv(_, items) => {
                for &index in items {
                    put_vertex_index(data, index, sizes.vertex);
                    put_floats(data, &[0.5; 4]);
                }
            }
            MorphData::Material(items) => {
                for &index in items {
                    put_index(data, index, sizes.material);
                    data.push(1);
                    // 色、エッジ、画像、スフィアマップ、トゥーンの係数。
                    put_floats(data, &[0.25; 28]);
                }
            }
        }
    }
}
