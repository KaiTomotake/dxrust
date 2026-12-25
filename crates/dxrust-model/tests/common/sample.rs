//! 全ての構造体と、多くの記録の形式を含むモデルです。

use dxrust_core::{
    ColorF,
    ColorU8,
    math::{Matrix, Quaternion, RotationOrder, Vector},
};
use dxrust_model::*;

use super::{At, HEADER, Image};

/// フィールドの取り違えが分かるように、`seed`ごとに違う値を作る。
pub fn vector(seed: f32) -> Vector {
    Vector::new(seed, seed + 0.25, seed + 0.5)
}

pub fn color(seed: f32) -> ColorF {
    ColorF::new(seed, seed + 0.25, seed + 0.5, seed + 0.75)
}

/// 値を順に並べたバイト列を作る。
#[macro_export]
macro_rules! bytes {
    ($($value:expr),* $(,)?) => {{
        let mut data: Vec<u8> = Vec::new();
        $($crate::common::Value::put($value, &mut data);)*
        data
    }};
}

pub struct Sample {
    pub image: Image,
    pub frames: Vec<At>,
    pub materials: Vec<At>,
    pub toon: At,
    pub add_info: At,
    pub textures: Vec<At>,
    pub lights: Vec<At>,
    pub skin_bones: Vec<At>,
    pub meshes: Vec<At>,
    pub lists: Vec<At>,
    pub shape_header: At,
    pub shapes: Vec<At>,
    pub shape_meshes: Vec<At>,
    pub shape_vertices: Vec<At>,
    pub frame_shape: At,
    pub physics: At,
    pub bodies: Vec<At>,
    pub joints: Vec<At>,
    pub anim_sets: Vec<At>,
    pub anims: Vec<At>,
    pub key_sets: Vec<At>,
}

impl Sample {
    pub fn load(&self) -> Result<ModelData, ModelError> {
        load_mv1(&self.image.finish(), "見本", &LoadModelOptions::default())
    }
}

const LAYER: &str = "MV1_MATERIAL_LAYER_F1";

fn set_layers(image: &mut Image, at: At, name: &str, layers: &[(i32, u32)]) {
    image.set(at, &format!("{name}Num"), layers.len() as u32);
    for (index, &(texture, blend_type)) in layers.iter().enumerate() {
        let layer = at.sub(name, index, LAYER);
        image.set(layer, "Texture", texture);
        image.set(layer, "BlendType", blend_type);
    }
}

/// `expected`と同じ内容のファイルを組み立てる。
pub fn sample() -> Sample {
    let mut image = Image::new();
    let i = &mut image;
    i.set(HEADER, "RightHandType", 1_u32);
    i.set(HEADER, "MaterialNumberOrderDraw", 1_u8);
    // 一覧の順は、ファイルの中での順と一致しなくてもよい。
    let lights = i.alloc_list(HEADER, ["LightNum", "Light"], "MV1_LIGHT_F1", 1);
    let frames = i.alloc_list(HEADER, ["FrameNum", "Frame"], "MV1_FRAME_F1", 5);
    let materials = i.alloc_list(HEADER, ["MaterialNum", "Material"], "MV1_MATERIAL_F1", 2);
    let textures = i.alloc_list(HEADER, ["TextureNum", "Texture"], "MV1_TEXTURE_F1", 3);
    let meshes = i.alloc_list(HEADER, ["MeshNum", "Mesh"], "MV1_MESH_F1", 3);
    let lists = i.alloc_list(
        HEADER,
        ["TriangleListNum", "TriangleList"],
        "MV1_TRIANGLE_LIST_F1",
        4,
    );
    let skin_bones = i.alloc_list(HEADER, ["SkinBoneNum", "SkinBone"], "MV1_SKIN_BONE_F1", 2);

    set_frames(i, &frames, &meshes, &skin_bones, &lights);
    let [toon, add_info] = set_materials(i, &materials);
    set_textures(i, &textures);
    let light = lights[0];
    i.set_string(light, "Name", b"light");
    i.set(light, "FrameIndex", 2_u32);
    i.set(light, "Type", 1_u32);
    i.set(light, "Diffuse", color(1.0));
    i.set(light, "Specular", color(2.0));
    i.set(light, "Ambient", color(3.0));
    for (field, value) in [
        ("Range", 1000.0_f32),
        ("Falloff", 0.5),
        ("Attenuation0", 0.125),
        ("Attenuation1", 0.25),
        ("Attenuation2", 0.375),
        ("Theta", 1.25),
        ("Phi", 1.5),
    ] {
        i.set(light, field, value);
    }
    for (index, bone) in skin_bones.iter().enumerate() {
        i.set(*bone, "BoneFrame", [2_u32, 1][index]);
        // 行と列を入れ替えて、4列目を除いて記録する。
        i.set(
            *bone,
            "ModelLocalMatrix",
            std::array::from_fn::<f32, 12, _>(|n| (index * 100 + n) as f32),
        );
    }
    set_meshes(i, &frames, &materials, &meshes, &lists);

    let (shape_header, shapes, shape_meshes, shape_vertices, frame_shape) =
        set_shapes(i, &frames, &meshes);
    let (physics, bodies, joints) = set_physics(i, &frames);
    let (anim_sets, anims, key_sets) = set_anims(i);
    Sample {
        image,
        frames,
        materials,
        toon,
        add_info,
        textures,
        lights,
        skin_bones,
        meshes,
        lists,
        shape_header,
        shapes,
        shape_meshes,
        shape_vertices,
        frame_shape,
        physics,
        bodies,
        joints,
        anim_sets,
        anims,
        key_sets,
    }
}

/// 1番のフレームは、位置と重みを16ビット、法線と接線を8ビットで記録する。
fn skinned_vertices() -> Vec<u8> {
    let mut data = bytes![
        // 軸ごとの最小値と幅。
        [-1.0_f32, 6.0],
        [2.0_f32, 0.0],
        [0.0_f32, 60000.0],
        [0_u16, 0, 1],
        [30000_u16, 0, 2],
        [60000_u16, 0, 3],
        [10000_u16, 0, 60000],
    ];
    // ボーンの番号は8ビット、重みは16ビット。番号の255は終わりを表す。
    for (bone, weight) in [(0_u8, 13107_u16), (1, 52428)] {
        data.extend(bytes![bone, weight]);
    }
    data.extend(bytes![1_u8, 65535_u16, 255_u8]);
    data.extend(bytes![255_u8]);
    // 合計が1に満たない分は、最後の重みに加わる。
    for (bone, weight) in [(1_u8, 16384_u16), (0, 16384)] {
        data.extend(bytes![bone, weight]);
    }
    data.extend(bytes![
        [127_i8, 0, 0],
        [0_i8, 127, 0],
        [0_i8, 0, 127],
        [0_i8, 0, -127],
        [-127_i8, 0, 0],
        [0_i8, -127, 0],
    ]);
    data
}

fn set_frames(i: &mut Image, frames: &[At], meshes: &[At], bones: &[At], lights: &[At]) {
    let names: [&[u8]; 5] = [
        b"root",
        "体".as_bytes(),
        "腕".as_bytes(),
        b"static",
        b"second",
    ];
    // 表示、親の変換を無視、前の回転、後の回転、接線。
    let flags = [0x05_u32, 0x11, 0x0a, 0x01, 0x01];
    for (index, &frame) in frames.iter().enumerate() {
        let seed = index as f32 * 10.0;
        i.set_string(frame, "Name", names[index]);
        i.set(frame, "Translate", vector(seed + 1.0));
        i.set(frame, "Scale", vector(seed + 2.0));
        i.set(frame, "Rotate", vector(seed + 3.0));
        i.set(frame, "RotateOrder", index as u32 + 1);
        i.set(
            frame,
            "Quaternion",
            [seed + 4.0, seed + 4.25, seed + 4.5, seed + 4.75],
        );
        i.set(frame, "Flag", flags[index]);
        i.set(frame, "PreRotate", vector(seed + 5.0));
        i.set(frame, "PostRotate", vector(seed + 6.0));
        i.set(frame, "SmoothingAngle", seed + 7.0);
    }
    i.set(frames[3], "AutoCreateNormal", 1_u32);
    for (child, parent) in [(1, 0), (2, 1), (3, 0)] {
        i.point(frames[child], "Parent", frames[parent]);
    }
    i.set(frames[1], "MeshNum", 2_u32);
    i.point(frames[1], "Mesh", meshes[0]);
    i.set(frames[3], "MeshNum", 1_u32);
    i.point(frames[3], "Mesh", meshes[2]);
    i.point(frames[2], "Light", lights[0]);

    // フレームが使うボーンの表。1番のフレームでは、1番、0番の順に使う。
    let table = i.push(&bytes![bones[1].offset as u32, bones[0].offset as u32]);
    i.set(HEADER, "FrameUseSkinBoneNum", 2_u32);
    i.set(HEADER, "FrameUseSkinBone", table);
    i.set(frames[1], "UseSkinBoneNum", 2_u32);
    i.set(frames[1], "UseSkinBone", table);

    // 法線は8ビット、位置は16ビット、重みは16ビット、接線がある。
    i.set(frames[1], "VertFlag", 0x65_u16);
    i.set(frames[1], "MaxBoneBlendNum", 2_u16);
    i.set(frames[1], "PositionNum", 4_u32);
    i.set(frames[1], "NormalNum", 2_u32);
    let data = i.push(&skinned_vertices());
    i.set(frames[1], "PositionAndNormalData", data);

    // 法線は32ビット、位置は32ビット、重みと接線はない。
    i.set(frames[3], "VertFlag", 0x0b_u16);
    i.set(frames[3], "PositionNum", 3_u32);
    i.set(frames[3], "NormalNum", 1_u32);
    let data = i.push(&bytes![vector(1.0), vector(2.0), vector(-3.0), vector(0.5)]);
    i.set(frames[3], "PositionAndNormalData", data);
}

fn set_materials(i: &mut Image, materials: &[At]) -> [At; 2] {
    let at = materials[0];
    i.set_string(at, "Name", b"skin");
    i.set(at, "Diffuse", color(0.5));
    i.set(at, "Ambient", color(1.5));
    i.set(at, "Specular", color(2.5));
    i.set(at, "Emissive", color(3.5));
    i.set(at, "Power", 20.0_f32);
    set_layers(i, at, "DiffuseLayer", &[(1, 1), (0, 2)]);
    set_layers(i, at, "SpecularLayer", &[(2, 0)]);
    set_layers(i, at, "NormalLayer", &[(-1, 3)]);
    i.set(at, "UseAlphaTest", 1_u32);
    i.set(at, "AlphaFunc", 5_u32);
    i.set(at, "AlphaRef", 128_i32);
    i.set(at, "DrawBlendMode", 2_u32);
    i.set(at, "DrawBlendParam", 200_i32);

    let toon = i.alloc("MV1_MATERIAL_TOON_F1", 1)[0];
    i.point(at, "ToonInfo", toon);
    i.set(toon, "Type", 2_u32);
    i.set(toon, "DiffuseGradTexture", 1_i32);
    i.set(toon, "SpecularGradTexture", -2_i32);
    i.set(toon, "DiffuseGradBlendType", 0_u32);
    i.set(toon, "SpecularGradBlendType", 3_u32);
    i.set(toon, "OutLineWidth", 0.75_f32);
    i.set(toon, "OutLineColor", color(4.5));
    i.set(toon, "OutLineDotWidth", 1.75_f32);
    i.set(toon, "EnableSphereMap", 1_u8);
    i.set(toon, "SphereMapBlendType", 1_u8);
    i.set(toon, "SphereMapTexture", 2_i16);

    let info = i.alloc("MV1_MATERIAL_ADD_INFO_F1", 1)[0];
    i.point(at, "AddInfo", info);
    set_layers(i, info, "EmissiveLayer", &[(0, 1)]);
    set_layers(i, info, "ShininessLayer", &[(1, 0), (2, 3)]);
    set_layers(i, info, "ReflectionFactorLayer", &[(2, 1), (1, 1), (0, 1)]);

    // 2つ目は、トゥーンと追加の情報がなく、アルファテストの番号は使わない値。
    i.set_string(materials[1], "Name", b"plain");
    i.set(materials[1], "Diffuse", color(5.5));
    i.set(materials[1], "AlphaFunc", 99_u32);
    [toon, info]
}

fn set_textures(i: &mut Image, textures: &[At]) {
    let names: [&[u8]; 3] = [b"tex0", b"tex1", b"tex2"];
    for (index, &at) in textures.iter().enumerate() {
        i.set_string(at, "Name", names[index]);
        i.set(at, "AddressModeU", index as u32 + 1);
        i.set(at, "AddressModeV", 4 - index as u32);
        i.set(at, "FilterMode", index as u32);
    }
    i.set_string(textures[0], "ColorFilePath", b"dir\\color.bmp");
    i.set_string(textures[0], "AlphaFilePath", b"alpha.png");
    i.set(textures[0], "Flag", 0x04_u8);
    i.set(textures[0], "ScaleU", 2.0_f32);
    i.set(textures[0], "ScaleV", 3.0_f32);
    i.set_string(textures[1], "ColorFilePath", b"normal.bmp");
    i.set(textures[1], "BumpImageFlag", 1_u32);
    i.set(textures[1], "BumpImageNextPixelLength", 0.25_f32);
    i.set(textures[1], "Flag", 0x01_u8);
    // 有効のフラグがなければ、拡大率は使わない。
    i.set(textures[1], "ScaleU", 5.0_f32);
    i.set(textures[1], "ScaleV", 6.0_f32);
    i.set(textures[2], "Flag", 0x02_u8);
}

const RED: [u8; 4] = [1, 2, 3, 4];
const BLUE: [u8; 4] = [5, 6, 7, 8];

fn set_meshes(i: &mut Image, frames: &[At], materials: &[At], meshes: &[At], lists: &[At]) {
    for (mesh, frame, material, list, list_num) in
        [(0, 1, 1, 0, 2_u32), (1, 1, 0, 2, 1), (2, 3, 0, 3, 1)]
    {
        i.point(meshes[mesh], "Container", frames[frame]);
        i.point(meshes[mesh], "Material", materials[material]);
        i.set(meshes[mesh], "TriangleListNum", list_num);
        i.point(meshes[mesh], "TriangleList", lists[list]);
    }
    for (list, mesh) in [(0, 0), (1, 0), (2, 1), (3, 2)] {
        i.point(lists[list], "Container", meshes[mesh]);
    }

    // 位置は8ビット、法線は16ビット、テクスチャ座標は16ビット、輪郭線の情報あり。
    let at = meshes[0];
    i.set(at, "UseVertexDiffuseColor", 1_u32);
    i.set(at, "NotOneDiffuseAlpha", 1_u8);
    i.set(at, "Shape", 1_u8);
    i.set(at, "Visible", 1_u8);
    i.set(at, "BackCulling", 1_u8);
    i.set(at, "UVSetUnitNum", 2_u8);
    i.set(at, "UVUnitNum", 2_u8);
    i.set(at, "VertFlag", 0x59_u32);
    i.set(at, "VertexNum", 4_u32);
    let data = i.push(&bytes![
        [0_u8, 1, 3, 1],
        [0_u16, 1, 0, 1],
        [RED, BLUE],
        [BLUE, RED],
        [RED, RED],
        [BLUE, BLUE],
        [[0_u16, 65535], [65535, 0]],
        [[13107_u16, 0], [0, 26214]],
        [[0_u16, 0], [0, 0]],
        [[65535_u16, 65535], [65535, 65535]],
        // 1番と2番の頂点には、輪郭線を描かない。
        0b0110_u8,
    ]);
    i.set(at, "VertexData", data);

    // 位置は16ビット、法線は8ビット、全ての頂点の色が同じ、輪郭線の情報なし。
    let at = meshes[1];
    i.set(at, "UseVertexSpecularColor", 1_u32);
    i.set(at, "Shape", 1_u8);
    i.set(at, "BackCulling", 2_u8);
    i.set(at, "UVSetUnitNum", 1_u8);
    i.set(at, "UVUnitNum", 2_u8);
    i.set(at, "VertFlag", 0x26_u32);
    i.set(at, "VertexNum", 3_u32);
    let data = i.push(&bytes![
        [BLUE, RED],
        [1_u16, 0, 3],
        [1_u8, 0, 0],
        [[-1.5_f32, 2.5], [3.5, 4.5], [5.5, -6.5]],
    ]);
    i.set(at, "VertexData", data);

    // 位置は32ビット、法線の番号なし。
    let at = meshes[2];
    i.set(at, "Visible", 1_u8);
    i.set(at, "UVSetUnitNum", 1_u8);
    i.set(at, "UVUnitNum", 2_u8);
    i.set(at, "VertFlag", 0x63_u32);
    i.set(at, "VertexNum", 3_u32);
    let data = i.push(&bytes![
        [RED, BLUE],
        [2_u32, 1, 0],
        [[0.5_f32, 1.5], [2.5, 3.5], [4.5, 5.5]],
        0b101_u8,
    ]);
    i.set(at, "VertexData", data);

    // 頂点の種類、番号の形式、頂点と番号の個数、データ。
    let contents: [(u16, u16, u16, u16, Vec<u8>); 4] = [
        (
            1,
            0x0,
            3,
            6,
            bytes![[2_u16, 0, 1], [0_u8, 1, 2], [0_u8, 1, 2, 2, 1, 0]],
        ),
        (3, 0x1, 3, 3, bytes![[5_u16], [3_u16, 1, 0], [2_u8, 0, 1]]),
        (
            2,
            0x4,
            3,
            3,
            bytes![[2_u16, 1, 0], [2_u8, 0, 1], [0_u16, 2, 1]],
        ),
        (0, 0x6, 3, 3, bytes![[0_u32, 1, 2], [2_u16, 1, 0]]),
    ];
    for (&at, (vertex_type, flag, vertex_num, index_num, data)) in lists.iter().zip(contents) {
        i.set(at, "VertexType", vertex_type);
        i.set(at, "Flag", flag);
        i.set(at, "VertexNum", vertex_num);
        i.set(at, "IndexNum", index_num);
        let data = i.push(&data);
        i.set(at, "MeshVertexIndexAndIndexData", data);
    }
}

fn set_shapes(i: &mut Image, frames: &[At], meshes: &[At]) -> (At, Vec<At>, Vec<At>, Vec<At>, At) {
    let header = i.alloc("MV1_FILEHEAD_SHAPE_F1", 1)[0];
    i.point(HEADER, "Shape", header);
    let shapes = i.alloc_list(header, ["DataNum", "Data"], "MV1_SHAPE_F1", 2);
    let shape_meshes = i.alloc_list(header, ["MeshNum", "Mesh"], "MV1_SHAPE_MESH_F1", 3);
    let vertices = i.alloc("MV1_SHAPE_VERTEX_F1", 4);
    i.set(header, "ShapeVertexUnitSize", 28_u32);
    let frame_shape = i.alloc("MV1_FRAME_SHAPE_F1", 1)[0];
    i.point(frames[1], "FrameShape", frame_shape);
    i.set(frame_shape, "ShapeNum", 2_u32);
    i.point(frame_shape, "Shape", shapes[0]);

    let names: [&[u8]; 2] = [b"smile", b"blink"];
    for (index, first, num) in [(0, 0, 1_u32), (1, 1, 2)] {
        i.set_string(shapes[index], "Name", names[index]);
        i.point(shapes[index], "Container", frames[1]);
        i.set(shapes[index], "MeshNum", num);
        i.point(shapes[index], "Mesh", shape_meshes[first]);
    }
    for (index, mesh, first, num) in [(0, 0, 0, 2_u32), (1, 1, 2, 1), (2, 0, 3, 1)] {
        i.point(shape_meshes[index], "TargetMesh", meshes[mesh]);
        i.set(shape_meshes[index], "VertexNum", num);
        i.point(shape_meshes[index], "Vertex", vertices[first]);
    }
    for (index, target) in [3_u32, 0, 2, 1].into_iter().enumerate() {
        let seed = index as f32;
        i.set(vertices[index], "TargetMeshVertex", target);
        i.set(vertices[index], "Position", vector(seed + 1.0));
        i.set(vertices[index], "Normal", vector(seed + 5.0));
    }
    (header, shapes, shape_meshes, vertices, frame_shape)
}

fn set_physics(i: &mut Image, frames: &[At]) -> (At, Vec<At>, Vec<At>) {
    let header = i.alloc("MV1_FILEHEAD_PHYSICS_F1", 1)[0];
    i.point(HEADER, "Physics", header);
    i.set(header, "WorldGravity", -9.8_f32);
    let bodies = i.alloc_list(
        header,
        ["RigidBodyNum", "RigidBody"],
        "MV1_PHYSICS_RIGIDBODY_F1",
        2,
    );
    let joints = i.alloc_list(header, ["JointNum", "Joint"], "MV1_PHYSICS_JOINT_F1", 1);
    let names: [&[u8]; 2] = [b"body0", b"body1"];
    for (index, &at) in bodies.iter().enumerate() {
        let seed = index as f32 * 20.0;
        i.set_string(at, "Name", names[index]);
        i.set(at, "RigidBodyGroupIndex", index as u32 + 3);
        i.set(at, "RigidBodyGroupTarget", 0xfff0_u32 + index as u32);
        i.set(at, "ShapeType", index as u32 + 1);
        for (field, value) in [
            ("ShapeW", 1.0),
            ("ShapeH", 1.25),
            ("ShapeD", 1.5),
            ("RigidBodyWeight", 4.0),
            ("RigidBodyPosDim", 5.0),
            ("RigidBodyRotDim", 6.0),
            ("RigidBodyRecoil", 7.0),
            ("RigidBodyFriction", 8.0),
        ] {
            i.set(at, field, value + seed);
        }
        i.set(at, "Position", vector(seed + 2.0));
        i.set(at, "Rotation", vector(seed + 3.0));
        i.set(at, "RigidBodyType", index as u32 + 1);
    }
    i.point(bodies[0], "TargetFrame", frames[2]);
    i.set(bodies[1], "NoCopyToBone", 1_u32);
    let at = joints[0];
    i.set_string(at, "Name", b"joint");
    i.point(at, "RigidBodyB", bodies[1]);
    for (field, seed) in [
        ("Position", 1.0),
        ("Rotation", 2.0),
        ("ConstrainPosition1", 3.0),
        ("ConstrainPosition2", 4.0),
        ("ConstrainRotation1", 5.0),
        ("ConstrainRotation2", 6.0),
        ("SpringPosition", 7.0),
        ("SpringRotation", 8.0),
    ] {
        i.set(at, field, vector(seed));
    }
    (header, bodies, joints)
}

/// キーの種類、対象、フラグ、データを加え、キーの構造体の位置を返す。
pub fn set_key(i: &mut Image, at: At, key_type: u8, data_type: u8, flag: u16, data: &[u8]) {
    i.set(at, "Type", key_type);
    i.set(at, "DataType", data_type);
    i.set(at, "Flag", flag);
    let data = i.push(data);
    i.set(at, "KeyData", data);
}

fn set_anims(i: &mut Image) -> (Vec<At>, Vec<At>, Vec<At>) {
    let sets = i.alloc_list(HEADER, ["AnimSetNum", "AnimSet"], "MV1_ANIMSET_F1", 2);
    let anims = i.alloc("MV1_ANIM_F1", 3);
    let key_sets = i.alloc("MV1_ANIM_KEYSET_F1", 4);
    for (field, num, size, list) in [
        ("Anim", 3_u32, 44_u32, anims[0]),
        ("AnimKeySet", 4, 20, key_sets[0]),
    ] {
        i.set(HEADER, &format!("{field}Num"), num);
        i.set(HEADER, &format!("{field}UnitSize"), size);
        i.point(HEADER, field, list);
    }
    let names: [&[u8]; 2] = [b"walk", b"run"];
    for (index, first, num, flag) in [(0, 0, 2_u32, 0x1_u32), (1, 2, 1, 0x6)] {
        i.set_string(sets[index], "Name", names[index]);
        i.set(sets[index], "MaxTime", 30.0 + index as f32);
        i.set(sets[index], "AnimNum", num);
        i.point(sets[index], "Anim", anims[first]);
        i.set(sets[index], "Flag", flag);
    }
    for (index, set, frame, first, num) in
        [(0, 0, 1_u32, 0, 2_u32), (1, 0, 2, 2, 1), (2, 1, 4, 3, 1)]
    {
        let at = anims[index];
        i.set(at, "Index", index as u32);
        i.point(at, "Container", sets[set]);
        i.set(at, "TargetFrameIndex", frame);
        i.set(at, "MaxTime", 10.0 + index as f32);
        i.set(at, "RotateOrder", 5 - index as u32);
        i.set(at, "KeySetNum", num);
        i.point(at, "KeySet", key_sets[first]);
    }
    // 位置。個数は8ビット、時刻と値は32ビット。
    set_key(
        i,
        key_sets[0],
        1,
        10,
        0x002,
        &bytes![2_u8, [0.0_f32, 12.5], vector(1.0), vector(2.0)],
    );
    // 1番のシェイプ。1つだけのキー。
    set_key(i, key_sets[1], 5, 18, 0x001, &bytes![1_u16, 0.75_f32]);
    // クォータニオン。一定の間隔。
    set_key(
        i,
        key_sets[2],
        0,
        0,
        0x00a,
        &bytes![
            2_u8,
            [1.5_f32, 0.5],
            [0.0_f32, 0.25, 0.5, 0.75],
            [1.0_f32, 0.0, 0.0, 0.5]
        ],
    );
    // 行列。
    set_key(
        i,
        key_sets[3],
        2,
        15,
        0x001,
        &bytes![std::array::from_fn::<f32, 12, _>(|n| n as f32)],
    );
    (sets, anims, key_sets)
}

/// アニメーションのキーの行列。ほかの行列と違い、行と列を入れ替えずに、4列目を除いて並んでいる。
pub fn key_matrix(start: f32) -> Matrix {
    let mut matrix = Matrix::IDENTITY;
    for n in 0..12 {
        matrix.m[n / 3][n % 3] = start + n as f32;
    }
    matrix
}

/// 行と列を入れ替え、4列目を(0, 0, 0, 1)にした行列。
pub fn matrix(start: f32) -> Matrix {
    let mut matrix = Matrix::IDENTITY;
    for n in 0..12 {
        matrix.m[n % 4][n / 4] = start + n as f32;
    }
    matrix
}

fn normal(normal: [f32; 3], tangent: [f32; 3], binormal: [f32; 3]) -> Normal {
    let vector = |[x, y, z]: [f32; 3]| Vector::new(x, y, z);
    Normal {
        normal: vector(normal),
        tangent: vector(tangent),
        binormal: vector(binormal),
    }
}

/// `sample`が表すフレーム。
pub fn expected_frames() -> Vec<Frame> {
    let names = ["root", "体", "腕", "static", "second"];
    let orders = [
        RotationOrder::Xzy,
        RotationOrder::Yzx,
        RotationOrder::Yxz,
        RotationOrder::Zxy,
        RotationOrder::Zyx,
    ];
    let mut frames: Vec<_> = (0..5)
        .map(|index| {
            let seed = index as f32 * 10.0;
            Frame {
                name: names[index].to_owned(),
                parent: [None, Some(0), Some(1), Some(0), None][index],
                total_child_num: [3, 1, 0, 0, 0][index],
                translate: vector(seed + 1.0),
                scale: vector(seed + 2.0),
                rotate: vector(seed + 3.0),
                rotate_order: orders[index],
                quaternion: Quaternion::new(seed + 4.0, seed + 4.25, seed + 4.5, seed + 4.75),
                visible: index != 2,
                ignore_parent_transform: index == 2,
                pre_rotate: (index == 0).then(|| vector(seed + 5.0)),
                post_rotate: (index == 2).then(|| vector(seed + 6.0)),
                smoothing_angle: seed + 7.0,
                auto_create_normal: index == 3,
                meshes: 0..0,
                shapes: 0..0,
                use_skin_bones: Vec::new(),
                light: (index == 2).then_some(0),
                positions: Vec::new(),
                bone_weights: Vec::new(),
                normals: Vec::new(),
                has_tangent_binormal: false,
            }
        })
        .collect();
    let position = |x, y, z, weights| Position {
        position: Vector::new(x, y, z),
        weights,
    };
    let weight = |bone, weight| BoneWeight { bone, weight };
    let body = &mut frames[1];
    body.meshes = 0..2;
    body.shapes = 0..2;
    body.use_skin_bones = vec![1, 0];
    body.positions = vec![
        position(-1.0, 2.0, 1.0, 0..2),
        position(2.0, 2.0, 2.0, 2..3),
        position(5.0, 2.0, 3.0, 3..3),
        position(0.0, 2.0, 60000.0, 3..5),
    ];
    body.bone_weights = vec![
        weight(0, 0.2),
        weight(1, 0.8),
        weight(1, 1.0),
        weight(1, 16384.0 / 65535.0),
        weight(0, 1.0 - 16384.0 / 65535.0),
    ];
    body.normals = vec![
        normal([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        normal([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
    ];
    body.has_tangent_binormal = true;
    let fixed = &mut frames[3];
    fixed.meshes = 2..3;
    fixed.positions = [1.0, 2.0, -3.0]
        .map(|seed| Position {
            position: vector(seed),
            weights: 0..0,
        })
        .to_vec();
    fixed.normals = vec![Normal {
        normal: vector(0.5),
        ..Default::default()
    }];
    frames
}

pub fn expected_materials() -> Vec<Material> {
    use LayerBlendType::*;
    let layer = |texture, blend_type| MaterialLayer {
        texture,
        blend_type,
    };
    let zero = ColorF::new(0.0, 0.0, 0.0, 0.0);
    vec![
        Material {
            name: "skin".to_owned(),
            diffuse: color(0.5),
            ambient: color(1.5),
            specular: color(2.5),
            emissive: color(3.5),
            power: 20.0,
            diffuse_layers: vec![layer(Some(1), Additive), layer(Some(0), Modulate)],
            specular_layers: vec![layer(Some(2), Translucent)],
            normal_layers: vec![layer(None, Modulate2)],
            emissive_layers: vec![layer(Some(0), Additive)],
            shininess_layers: vec![layer(Some(1), Translucent), layer(Some(2), Modulate2)],
            reflection_factor_layers: [2, 1, 0].map(|n| layer(Some(n), Additive)).to_vec(),
            alpha_test: Some(AlphaTest {
                function: CompareFunction::Greater,
                reference: 128,
            }),
            draw_blend_mode: DrawBlendMode::Add,
            draw_blend_param: 200,
            toon: MaterialToon {
                material_type: MaterialType::Toon2,
                diffuse_grad_texture: GradTexture::Texture(1),
                specular_grad_texture: GradTexture::Gradation,
                diffuse_grad_blend_type: MaterialBlendType::Translucent,
                specular_grad_blend_type: MaterialBlendType::None,
                sphere_map_texture: Some(2),
                sphere_map_blend_type: MaterialBlendType::Additive,
                outline_width: 0.75,
                outline_dot_width: 1.75,
                outline_color: color(4.5),
            },
        },
        Material {
            name: "plain".to_owned(),
            diffuse: color(5.5),
            ambient: zero,
            specular: zero,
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
            // トゥーンの情報がないときの値は、DxLibがMV1を読むときの値と同じ。
            toon: MaterialToon {
                material_type: MaterialType::Normal,
                diffuse_grad_texture: GradTexture::Default,
                specular_grad_texture: GradTexture::Default,
                diffuse_grad_blend_type: MaterialBlendType::Modulate,
                specular_grad_blend_type: MaterialBlendType::Additive,
                sphere_map_texture: None,
                sphere_map_blend_type: MaterialBlendType::Modulate,
                outline_width: 0.0,
                outline_dot_width: 0.0,
                outline_color: ColorF::new(0.0, 0.0, 0.0, 1.0),
            },
        },
    ]
}

pub fn expected_textures() -> Vec<Texture> {
    vec![
        Texture {
            name: "tex0".to_owned(),
            color_file_path: Some("dir\\color.bmp".to_owned()),
            alpha_file_path: Some("alpha.png".to_owned()),
            bump_image_next_pixel_length: None,
            address_mode_u: AddressMode::Wrap,
            address_mode_v: AddressMode::Border,
            filter_mode: FilterMode::Nearest,
            reverse: false,
            bmp32_all_zero_alpha_to_xrgb8: false,
            scale: [2.0, 3.0],
        },
        Texture {
            name: "tex1".to_owned(),
            color_file_path: Some("normal.bmp".to_owned()),
            alpha_file_path: None,
            bump_image_next_pixel_length: Some(0.25),
            address_mode_u: AddressMode::Mirror,
            address_mode_v: AddressMode::Clamp,
            filter_mode: FilterMode::Bilinear,
            reverse: true,
            bmp32_all_zero_alpha_to_xrgb8: false,
            scale: [1.0, 1.0],
        },
        Texture {
            name: "tex2".to_owned(),
            color_file_path: None,
            alpha_file_path: None,
            bump_image_next_pixel_length: None,
            address_mode_u: AddressMode::Clamp,
            address_mode_v: AddressMode::Mirror,
            filter_mode: FilterMode::Anisotropic,
            reverse: false,
            bmp32_all_zero_alpha_to_xrgb8: true,
            scale: [1.0, 1.0],
        },
    ]
}

pub fn expected_light() -> ModelLight {
    ModelLight {
        name: "light".to_owned(),
        frame: 2,
        light_type: ModelLightType::Spot,
        diffuse: color(1.0),
        specular: color(2.0),
        ambient: color(3.0),
        range: 1000.0,
        falloff: 0.5,
        attenuation: [0.125, 0.25, 0.375],
        theta: 1.25,
        phi: 1.5,
    }
}

pub fn expected_meshes() -> Vec<Mesh> {
    // ファイルには、青、緑、赤、不透明度の順に記録する。
    let red = ColorU8::new(3, 2, 1, 4);
    let blue = ColorU8::new(7, 6, 5, 8);
    let vertex = |position, normal, diffuse, specular, toon_outline_scale| MeshVertex {
        position,
        normal,
        diffuse,
        specular,
        toon_outline_scale,
    };
    let face = |triangle_list, vertices| MeshFace {
        triangle_list,
        vertices,
    };
    vec![
        Mesh {
            frame: 1,
            material: 1,
            visible: true,
            back_culling: MeshCulling::Left,
            use_vertex_diffuse_color: true,
            use_vertex_specular_color: false,
            not_one_diffuse_alpha: true,
            shape: true,
            uv_set_num: 2,
            vertices: vec![
                vertex(0, 0, red, blue, 1.0),
                vertex(1, 1, blue, red, 0.0),
                vertex(3, 0, red, red, 0.0),
                vertex(1, 1, blue, blue, 1.0),
            ],
            uvs: vec![
                [0.0, 1.0],
                [1.0, 0.0],
                [0.2, 0.0],
                [0.0, 0.4],
                [0.0, 0.0],
                [0.0, 0.0],
                [1.0, 1.0],
                [1.0, 1.0],
            ],
            triangle_lists: 0..2,
            faces: vec![face(0, [0, 1, 2]), face(0, [2, 1, 0]), face(1, [0, 3, 1])],
        },
        Mesh {
            frame: 1,
            material: 0,
            visible: false,
            back_culling: MeshCulling::Right,
            use_vertex_diffuse_color: false,
            use_vertex_specular_color: true,
            not_one_diffuse_alpha: false,
            shape: true,
            uv_set_num: 1,
            // 輪郭線の記録がないメッシュには、輪郭線を描かない。
            vertices: vec![
                vertex(1, 1, blue, red, 0.0),
                vertex(0, 0, blue, red, 0.0),
                vertex(3, 0, blue, red, 0.0),
            ],
            uvs: vec![[-1.5, 2.5], [3.5, 4.5], [5.5, -6.5]],
            triangle_lists: 2..3,
            faces: vec![face(0, [2, 1, 0])],
        },
        Mesh {
            frame: 3,
            material: 0,
            visible: true,
            back_culling: MeshCulling::None,
            use_vertex_diffuse_color: false,
            use_vertex_specular_color: false,
            not_one_diffuse_alpha: false,
            shape: false,
            uv_set_num: 1,
            vertices: vec![
                vertex(2, 0, red, blue, 0.0),
                vertex(1, 0, red, blue, 1.0),
                vertex(0, 0, red, blue, 0.0),
            ],
            uvs: vec![[0.5, 1.5], [2.5, 3.5], [4.5, 5.5]],
            triangle_lists: 3..4,
            faces: vec![face(0, [2, 1, 0])],
        },
    ]
}

pub fn expected_triangle_lists() -> Vec<TriangleList> {
    vec![
        TriangleList {
            mesh: 0,
            vertex_type: VertexType::Skin4Bone { bones: vec![0, 1] },
            mesh_vertices: vec![0, 1, 2],
            indices: vec![0, 1, 2, 2, 1, 0],
        },
        TriangleList {
            mesh: 0,
            vertex_type: VertexType::SkinFreeBone { max_bone_num: 5 },
            mesh_vertices: vec![3, 1, 0],
            indices: vec![2, 0, 1],
        },
        TriangleList {
            mesh: 1,
            vertex_type: VertexType::Skin8Bone { bones: vec![1, 0] },
            mesh_vertices: vec![2, 0, 1],
            indices: vec![0, 2, 1],
        },
        TriangleList {
            mesh: 2,
            vertex_type: VertexType::Normal,
            mesh_vertices: vec![0, 1, 2],
            indices: vec![2, 1, 0],
        },
    ]
}

pub fn expected_shapes() -> Vec<Shape> {
    let vertex = |vertex, seed: f32| ShapeVertex {
        vertex,
        position: vector(seed + 1.0),
        normal: vector(seed + 5.0),
    };
    let mesh = |mesh, vertices| ShapeMesh { mesh, vertices };
    vec![
        Shape {
            name: "smile".to_owned(),
            frame: 1,
            meshes: vec![mesh(0, vec![vertex(3, 0.0), vertex(0, 1.0)])],
        },
        Shape {
            name: "blink".to_owned(),
            frame: 1,
            meshes: vec![mesh(1, vec![vertex(2, 2.0)]), mesh(0, vec![vertex(1, 3.0)])],
        },
    ]
}

pub fn expected_physics() -> Physics {
    let body = |index: usize| {
        let seed = index as f32 * 20.0;
        RigidBody {
            name: ["body0", "body1"][index].to_owned(),
            target_frame: [Some(2), None][index],
            group_index: index as i32 + 3,
            group_target: 0xfff0 + index as u32,
            shape: [RigidBodyShape::Box, RigidBodyShape::Capsule][index],
            size: vector(seed + 1.0),
            position: vector(seed + 2.0),
            rotation: vector(seed + 3.0),
            weight: seed + 4.0,
            position_damping: seed + 5.0,
            rotation_damping: seed + 6.0,
            recoil: seed + 7.0,
            friction: seed + 8.0,
            body_type: [RigidBodyType::Physics, RigidBodyType::PhysicsBone][index],
            no_copy_to_bone: index == 1,
        }
    };
    Physics {
        world_gravity: -9.8,
        rigid_bodies: vec![body(0), body(1)],
        joints: vec![Joint {
            name: "joint".to_owned(),
            rigid_body_a: None,
            rigid_body_b: Some(1),
            position: vector(1.0),
            rotation: vector(2.0),
            constrain_position: [vector(3.0), vector(4.0)],
            constrain_rotation: [vector(5.0), vector(6.0)],
            spring_position: vector(7.0),
            spring_rotation: vector(8.0),
        }],
    }
}

pub fn expected_anim_sets() -> Vec<AnimSet> {
    let key_set = |target, times, keys| AnimKeySet {
        target,
        times,
        keys,
    };
    // 1つだけのキーには時刻がない。DxLibは、開始を0、間隔を1とする。
    let one = AnimTimes::Unit {
        start: 0.0,
        unit: 1.0,
    };
    vec![
        AnimSet {
            name: "walk".to_owned(),
            max_time: 30.0,
            is_add: true,
            is_matrix_linear_blend: false,
            is_loop: false,
            anims: vec![
                Anim {
                    frame: 1,
                    max_time: 10.0,
                    rotate_order: RotationOrder::Zyx,
                    key_sets: vec![
                        key_set(
                            AnimTarget::Translate,
                            AnimTimes::Keys(vec![0.0, 12.5]),
                            AnimKeys::Vector(vec![vector(1.0), vector(2.0)]),
                        ),
                        key_set(
                            AnimTarget::Shape(1),
                            one.clone(),
                            AnimKeys::Linear(vec![0.75]),
                        ),
                    ],
                },
                Anim {
                    frame: 2,
                    max_time: 11.0,
                    rotate_order: RotationOrder::Zxy,
                    key_sets: vec![key_set(
                        AnimTarget::Rotate,
                        AnimTimes::Unit {
                            start: 1.5,
                            unit: 0.5,
                        },
                        AnimKeys::QuaternionX(vec![
                            Quaternion::new(0.0, 0.25, 0.5, 0.75),
                            Quaternion::new(1.0, 0.0, 0.0, 0.5),
                        ]),
                    )],
                },
            ],
        },
        AnimSet {
            name: "run".to_owned(),
            max_time: 31.0,
            is_add: false,
            is_matrix_linear_blend: true,
            is_loop: true,
            anims: vec![Anim {
                frame: 4,
                max_time: 12.0,
                rotate_order: RotationOrder::Yxz,
                key_sets: vec![key_set(
                    AnimTarget::Matrix,
                    one,
                    AnimKeys::Matrix4x4(vec![key_matrix(0.0)]),
                )],
            }],
        },
    ]
}
