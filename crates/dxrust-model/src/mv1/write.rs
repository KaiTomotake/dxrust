mod anim;
mod buffer;
mod mesh;
mod prepare;

use dxrust_core::{dxa_encode, math::RotationOrder};

use self::{
    anim::{AnimOffsets, write_anims, write_key_sets},
    buffer::Writer,
    mesh::{
        recorded_bone_blend_num,
        write_frame_vertices,
        write_mesh_vertices,
        write_triangle_list_data,
    },
    prepare::prepare,
};
use super::layout::*;
use crate::{
    Frame,
    GradTexture,
    MATERIAL_LAYER_MAX_NUM,
    Material,
    MaterialLayer,
    Mesh,
    ModelData,
    ModelError,
    Physics,
    Shape,
    ShapeMesh,
    Texture,
    TriangleList,
    VertexType,
};

type Result<T> = std::result::Result<T, ModelError>;

/// MV1ファイルやXファイルに保存する内容です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SaveMv1Type {
    /// メッシュとアニメーションの両方です。
    #[default]
    #[doc(alias = "MV1_SAVETYPE_NORMAL")]
    MeshAndAnim,
    /// アニメーション以外です。
    #[doc(alias = "MV1_SAVETYPE_MESH")]
    Mesh,
    /// フレームの構造とアニメーションだけです。
    #[doc(alias = "MV1_SAVETYPE_ANIM")]
    Anim,
}

impl SaveMv1Type {
    pub(crate) const fn has_mesh(self) -> bool {
        matches!(self, Self::MeshAndAnim | Self::Mesh)
    }

    pub(crate) const fn has_anim(self) -> bool {
        matches!(self, Self::MeshAndAnim | Self::Anim)
    }
}

/// MV1ファイルへの保存の設定です。[`Default`]は、DxLibの既定値と同じです。
///
/// ビット数を減らすと、ファイルが小さくなる代わりに、値の誤差が大きくなります。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[doc(alias = "MV1SaveModelToMV1File")]
pub struct SaveMv1Options {
    /// 保存する内容です。
    pub save_type: SaveMv1Type,
    /// 別のモデルのアニメーションを保存するとき、フレームを名前で対応させるかどうかです。
    ///
    /// `false`なら、名前を見ずに、同じ親を持つフレームの並び順で対応させます。
    pub anim_name_check: bool,
    /// 法線を8ビットで記録するかどうかです。`false`なら16ビットです。
    pub normal_8bit: bool,
    /// 位置を16ビットで記録するかどうかです。`false`なら32ビットの浮動小数点数です。
    pub position_16bit: bool,
    /// ボーンの重みを8ビットで記録するかどうかです。`false`なら16ビットです。
    pub weight_8bit: bool,
    /// アニメーションのキーを16ビットで記録するかどうかです。`false`なら32ビットの浮動小数点数です。
    pub anim_16bit: bool,
    /// 最上位のフレームの名前がこれと同じとき、そのフレームを保存しません。
    ///
    /// 最上位のフレームが1つだけで、子も1つだけあり、
    /// メッシュ、ボーン、ライト、シェイプ、剛体のどれからも使われていない場合に限ります。
    /// そのフレームを動かすアニメーションも保存しません。
    #[doc(alias = "MV1SetNotSaveTopFrameName")]
    #[doc(alias = "MV1SetNotSaveTopFrameNameWithStrLen")]
    pub not_save_top_frame_name: Option<String>,
}

impl Default for SaveMv1Options {
    fn default() -> Self {
        Self {
            save_type: SaveMv1Type::default(),
            anim_name_check: true,
            normal_8bit: true,
            position_16bit: true,
            weight_8bit: false,
            anim_16bit: true,
            not_save_top_frame_name: None,
        }
    }
}

/// モデルを、MV1ファイルの内容にします。
///
/// `anim_model`を指定すると、`model`の代わりに`anim_model`のアニメーションを保存します。
///
/// # Errors
///
/// - `anim_model`のアニメーションが動かすフレームかシェイプに当たるものが、
///   `model`にないとき: [`ModelError::AnimTargetNotFound`]
/// - MV1ファイルに記録できる大きさを超えるとき: [`ModelError::TooLarge`]
pub fn save_mv1(
    model: &ModelData,
    anim_model: Option<&ModelData>,
    options: &SaveMv1Options,
) -> Result<Vec<u8>> {
    let model = prepare(model, anim_model, options)?;
    let file = write_model(&model, options)?;
    // 識別子の後ろだけを圧縮する。
    let body = file.get(MAGIC.len()..).unwrap_or_default();
    let compressed = dxa_encode(body).map_err(|_| buffer::FILE_TOO_LARGE)?;
    Ok([MAGIC.as_slice(), &compressed].concat())
}

/// ファイルの中での、個数と先頭の位置。
#[derive(Clone, Copy, Default)]
struct Section {
    count: usize,
    first: usize,
}

/// 構造体の一覧の位置を、並べる順に決める。
struct Allocator {
    end: usize,
}

impl Allocator {
    fn section(&mut self, count: usize, size: usize) -> Section {
        let section = Section {
            count,
            first: self.end,
        };
        // どの個数もメモリにある要素の数なので、`u32`を超える前にあふれることは、32ビットの環境でしか起きない。
        self.end = self.end.saturating_add(count.saturating_mul(size));
        section
    }
}

/// 全ての構造体の位置。
struct Offsets {
    draw_material_table: Section,
    matrix_table: Section,
    frames: Section,
    use_skin_bones: Section,
    materials: Section,
    toons: Section,
    add_infos: Section,
    lights: Section,
    textures: Section,
    meshes: Section,
    skin_bones: Section,
    skin_bone_use_frames: Section,
    triangle_lists: Section,
    shape: Option<ShapeOffsets>,
    physics: Option<PhysicsOffsets>,
    anims: Option<AnimOffsets>,
    strings: usize,
}

struct ShapeOffsets {
    header: usize,
    frames: Section,
    shapes: Section,
    meshes: Section,
    vertices: Section,
}

struct PhysicsOffsets {
    header: usize,
    rigid_bodies: Section,
    joints: Section,
}

impl Offsets {
    fn new(model: &ModelData, save_type: SaveMv1Type, tables: &ChangeTables) -> Self {
        // DxLibと同じく、ヘッダーの後ろを128バイト空ける。
        let mut allocator = Allocator {
            end: HEADER_SIZE + 128,
        };
        let a = &mut allocator;
        let use_skin_bone_num = model
            .frames
            .iter()
            .map(|frame| frame.use_skin_bones.len())
            .sum();
        let has_mesh = save_type.has_mesh();
        Self {
            draw_material_table: a.section(tables.draw_material.len(), 4),
            matrix_table: a.section(tables.matrix.len(), 4),
            frames: a.section(model.frames.len(), FRAME_SIZE),
            use_skin_bones: a.section(use_skin_bone_num, 4),
            materials: a.section(model.materials.len(), MATERIAL_SIZE),
            toons: a.section(model.materials.len(), MATERIAL_TOON_SIZE),
            add_infos: a.section(model.materials.len(), MATERIAL_ADD_INFO_SIZE),
            lights: a.section(model.lights.len(), LIGHT_SIZE),
            textures: a.section(model.textures.len(), TEXTURE_SIZE),
            meshes: a.section(model.meshes.len(), MESH_SIZE),
            skin_bones: a.section(model.skin_bones.len(), SKIN_BONE_SIZE),
            skin_bone_use_frames: a.section(use_skin_bone_num, SKIN_BONE_USE_FRAME_SIZE),
            triangle_lists: a.section(model.triangle_lists.len(), TRIANGLE_LIST_SIZE),
            shape: (!model.shapes.is_empty()).then(|| ShapeOffsets::new(a, model, has_mesh)),
            physics: model
                .physics
                .as_ref()
                .map(|physics| PhysicsOffsets::new(a, physics)),
            anims: save_type
                .has_anim()
                .then(|| AnimOffsets::new(a, &model.anim_sets)),
            strings: a.end,
        }
    }
}

impl ShapeOffsets {
    fn new(allocator: &mut Allocator, model: &ModelData, has_mesh: bool) -> Self {
        let frame_num = model
            .frames
            .iter()
            .filter(|frame| !frame.shapes.is_empty())
            .count();
        let header = allocator.section(1, SHAPE_HEADER_SIZE).first;
        let frames = allocator.section(frame_num, FRAME_SHAPE_SIZE);
        let shapes = allocator.section(model.shapes.len(), SHAPE_SIZE);
        let [mut meshes, mut vertices] = [Section::default(); 2];
        if has_mesh {
            let shape_meshes = || model.shapes.iter().flat_map(|shape| &shape.meshes);
            meshes = allocator.section(shape_meshes().count(), SHAPE_MESH_SIZE);
            vertices = allocator.section(
                shape_meshes().map(|mesh| mesh.vertices.len()).sum(),
                SHAPE_VERTEX_SIZE,
            );
        }
        Self {
            header,
            frames,
            shapes,
            meshes,
            vertices,
        }
    }
}

impl PhysicsOffsets {
    fn new(allocator: &mut Allocator, physics: &Physics) -> Self {
        Self {
            header: allocator.section(1, PHYSICS_HEADER_SIZE).first,
            rigid_bodies: allocator.section(physics.rigid_bodies.len(), RIGID_BODY_SIZE),
            joints: allocator.section(physics.joints.len(), JOINT_SIZE),
        }
    }
}

/// 状態の変更を調べるための、フレームとメッシュごとの1ビットの情報。
#[derive(Clone, Copy, Default)]
struct ChangeInfo {
    /// 自分のビットがある`u32`の番号。
    target: usize,
    /// 自分のビット。
    check_bit: u32,
    /// 自分と子孫のビットがある`u32`の個数。
    size: usize,
}

impl ChangeInfo {
    /// `address`番目のビットから始まる、`count`個のビット。
    fn new(address: usize, count: usize) -> Self {
        let bit = address % 32;
        Self {
            target: address / 32,
            check_bit: 1 << bit,
            size: (bit + count).div_ceil(32),
        }
    }

    /// 自分と子孫のビットを立てた表。
    fn fill(address: usize, count: usize) -> Vec<u32> {
        let mut table = vec![0; Self::new(address, count).size];
        for bit in address % 32..address % 32 + count {
            table[bit / 32] |= 1 << (bit % 32);
        }
        table
    }
}

/// フレームとメッシュの変更の情報と、その表。
struct ChangeTables {
    /// メッシュを保存しないときは、DxLibと同じくフレームだけで番号を付ける。
    draw_material: Vec<u32>,
    matrix: Vec<u32>,
    frames: Vec<FrameChange>,
    meshes: Vec<ChangeInfo>,
}

struct FrameChange {
    total_mesh_num: usize,
    draw_material: ChangeInfo,
    /// 表の中での、このフレームの情報の先頭。
    draw_material_fill: usize,
    matrix: ChangeInfo,
    matrix_fill: usize,
}

impl ChangeTables {
    fn new(model: &ModelData) -> Result<Self> {
        let mut tables = Self {
            draw_material: Vec::new(),
            matrix: Vec::new(),
            frames: Vec::with_capacity(model.frames.len()),
            meshes: vec![ChangeInfo::default(); model.meshes.len()],
        };
        // DxLibは、1から番号を付ける。
        let mut address = 1;
        // フレームは子孫が後ろに続く順に並ぶので、累計の差から子孫のメッシュの数が分かる。
        let mesh_num_before: Vec<usize> = std::iter::once(0)
            .chain(model.frames.iter().scan(0, |total, frame| {
                *total += frame.meshes.len();
                Some(*total)
            }))
            .collect();
        // 表の大きさは、フレームの数と深さの積に比例することがあるので、作る前に確かめる。
        let mut table_size = 0_usize;
        for (index, frame) in model.frames.iter().enumerate() {
            let subtree_num = frame.total_child_num + 1;
            let total_mesh_num = mesh_num_before[index + subtree_num] - mesh_num_before[index];
            let draw_material = ChangeInfo::new(address, subtree_num + total_mesh_num);
            let matrix = ChangeInfo::new(index + 1, subtree_num);
            table_size = table_size.saturating_add((draw_material.size + matrix.size) * 4);
            tables.frames.push(FrameChange {
                total_mesh_num,
                draw_material,
                // 位置は、表を作るときに決める。
                draw_material_fill: 0,
                matrix,
                matrix_fill: 0,
            });
            address += 1;
            for mesh in frame.meshes.clone() {
                tables.meshes[mesh] = ChangeInfo::new(address, 0);
                address += 1;
            }
        }
        if table_size > buffer::MAX_FILE_SIZE {
            return Err(buffer::FILE_TOO_LARGE);
        }
        for (index, (frame, change)) in model.frames.iter().zip(&mut tables.frames).enumerate() {
            let subtree_num = frame.total_child_num + 1;
            change.draw_material_fill = tables.draw_material.len();
            tables.draw_material.extend(ChangeInfo::fill(
                index + 1 + mesh_num_before[index],
                subtree_num + change.total_mesh_num,
            ));
            change.matrix_fill = tables.matrix.len();
            tables
                .matrix
                .extend(ChangeInfo::fill(index + 1, subtree_num));
        }
        // 表の大きさは、16バイトの倍数にする。
        for table in [&mut tables.draw_material, &mut tables.matrix] {
            table.resize(table.len().next_multiple_of(4), 0);
        }
        Ok(tables)
    }
}

/// 頂点とキーの、可変長のデータ。
#[derive(Default)]
struct Data {
    vertices: Writer,
    keys: Writer,
}

fn write_model(model: &ModelData, options: &SaveMv1Options) -> Result<Vec<u8>> {
    let tables = ChangeTables::new(model)?;
    let offsets = Offsets::new(model, options.save_type, &tables);

    // 頂点とキーは構造体の後ろに置くので、先に別の場所に書いて、位置を決める。
    let mut data = Data::default();
    let frame_vertices: Vec<_> = model
        .frames
        .iter()
        .map(|frame| write_frame_vertices(&mut data.vertices, frame, options))
        .collect();
    let mesh_vertices: Vec<_> = model
        .meshes
        .iter()
        .map(|mesh| write_mesh_vertices(&mut data.vertices, mesh))
        .collect();
    let list_vertices: Vec<_> = model
        .triangle_lists
        .iter()
        .map(|list| write_triangle_list_data(&mut data.vertices, list))
        .collect();
    let key_sets = write_key_sets(&mut data.keys, &model.anim_sets, options.anim_16bit);

    let strings = write_strings(model);
    let vertex_data = offsets.strings + strings.data.len();
    let key_data = vertex_data + data.vertices.len();
    let mut writer = Writer::default();
    let w = &mut writer;
    write_header(
        w,
        model,
        &offsets,
        &HeaderSizes {
            strings: strings.data.len(),
            vertices: Section {
                count: data.vertices.len(),
                first: vertex_data,
            },
            keys: Section {
                count: data.keys.len(),
                first: key_data,
            },
        },
    );
    w.zeros(128);
    for &bits in tables.draw_material.iter().chain(&tables.matrix) {
        w.u32(bits);
    }

    let mut names = strings.names.iter().copied();
    let names = &mut names;
    write_frames(
        w,
        model,
        &offsets,
        &tables,
        &frame_vertices,
        vertex_data,
        names,
    );
    for &bone in model.frames.iter().flat_map(|frame| &frame.use_skin_bones) {
        w.size(offsets.skin_bones.first + bone * SKIN_BONE_SIZE);
    }
    write_materials(w, model, &offsets, names);
    for (index, light) in model.lights.iter().enumerate() {
        w.links(offsets.lights.first, index, model.lights.len(), LIGHT_SIZE);
        w.size(name(names));
        w.size(index);
        w.size(light.frame);
        w.u32(light.light_type.code());
        w.color_f(light.diffuse);
        w.color_f(light.specular);
        w.color_f(light.ambient);
        w.f32(light.range);
        w.f32(light.falloff);
        w.f32s(&light.attenuation);
        w.f32(light.theta);
        w.f32(light.phi);
        w.zeros(8);
    }
    for (index, texture) in model.textures.iter().enumerate() {
        w.links(
            offsets.textures.first,
            index,
            model.textures.len(),
            TEXTURE_SIZE,
        );
        write_texture(w, index, texture, names);
    }
    for (index, mesh) in model.meshes.iter().enumerate() {
        w.links(offsets.meshes.first, index, model.meshes.len(), MESH_SIZE);
        let (vertex_flag, offset) = mesh_vertices[index];
        write_mesh(
            w,
            index,
            mesh,
            &offsets,
            tables.meshes[index],
            vertex_flag,
            vertex_data + offset,
        );
    }
    write_skin_bones(w, model, &offsets);
    for (index, list) in model.triangle_lists.iter().enumerate() {
        w.links(
            offsets.triangle_lists.first,
            index,
            model.triangle_lists.len(),
            TRIANGLE_LIST_SIZE,
        );
        let (flag, offset) = list_vertices[index];
        w.size(index);
        w.size(offsets.meshes.first + list.mesh * MESH_SIZE);
        w.u16(vertex_type_code(&list.vertex_type));
        w.u16(flag);
        w.short(list.mesh_vertices.len());
        w.short(list.indices.len());
        w.size(vertex_data + offset);
        w.zeros(8);
    }
    if let Some(shape) = &offsets.shape {
        write_shapes(w, model, &offsets, shape, names);
    }
    if let (Some(physics), Some(physics_offsets)) = (&model.physics, &offsets.physics) {
        write_physics(w, physics, physics_offsets, offsets.frames.first, names);
    }
    if let Some(anim_offsets) = &offsets.anims {
        write_anims(
            w,
            &model.anim_sets,
            anim_offsets,
            &key_sets,
            key_data,
            names,
        );
    }
    debug_assert_eq!(w.len(), offsets.strings);
    debug_assert!(names.next().is_none());
    writer.append(strings.data);
    writer.append(data.vertices);
    writer.append(data.keys);
    writer.finish()
}

/// 文字列の領域と、書く順に並べた名前の位置。
struct Strings {
    data: Writer,
    names: Vec<usize>,
}

/// 名前を、構造体を書くのと同じ順に集める。
fn write_strings(model: &ModelData) -> Strings {
    let mut data = Writer::default();
    // 位置の0は「文字列がない」ことも表すので、空の文字列を置く。
    data.string("");
    let mut names = Vec::new();
    // DxLibは、名前ごとに、終わりを表す0も含めて別の場所へ写す。
    // 領域の大きさが足りるように、空の名前も1つずつ書く。
    let mut add = |text: Option<&str>| names.push(text.map_or(0, |text| data.string(text)));
    model.frames.iter().for_each(|frame| add(Some(&frame.name)));
    model
        .materials
        .iter()
        .for_each(|material| add(Some(&material.name)));
    model.lights.iter().for_each(|light| add(Some(&light.name)));
    for texture in &model.textures {
        add(Some(&texture.name));
        add(texture.color_file_path.as_deref());
        add(texture.alpha_file_path.as_deref());
    }
    model.shapes.iter().for_each(|shape| add(Some(&shape.name)));
    if let Some(physics) = &model.physics {
        physics
            .rigid_bodies
            .iter()
            .for_each(|body| add(Some(&body.name)));
        physics
            .joints
            .iter()
            .for_each(|joint| add(Some(&joint.name)));
    }
    model.anim_sets.iter().for_each(|set| add(Some(&set.name)));
    data.align(16);
    Strings { data, names }
}

/// 次の名前の位置。[`write_strings`]と同じ順に呼ぶ。
fn name(names: &mut impl Iterator<Item = usize>) -> usize {
    names.next().unwrap_or_default()
}

struct HeaderSizes {
    strings: usize,
    vertices: Section,
    keys: Section,
}

/// 頂点の種類ごとの、頂点の数。
#[derive(Default)]
struct VertexNums {
    normal: usize,
    skin_4bone: usize,
    skin_8bone: usize,
    /// 使うボーンの数が決まっていない種類だけは、数ではなく、展開した後のバイト数。
    skin_free_bone_size: usize,
}

impl VertexNums {
    fn new<'a>(lists: impl Iterator<Item = &'a TriangleList>) -> Self {
        let mut nums = Self::default();
        for list in lists {
            let num = list.mesh_vertices.len();
            match list.vertex_type {
                VertexType::Normal => nums.normal += num,
                VertexType::Skin4Bone { .. } => nums.skin_4bone += num,
                VertexType::Skin8Bone { .. } => nums.skin_8bone += num,
                VertexType::SkinFreeBone { max_bone_num } => {
                    // 位置と法線が32バイト、ボーンの番号と重みが1組8バイト。
                    let size = (32 + 8 * max_bone_num).next_multiple_of(16);
                    nums.skin_free_bone_size = nums
                        .skin_free_bone_size
                        .saturating_add(size.saturating_mul(num));
                }
            }
        }
        nums
    }

    fn write(&self, w: &mut Writer) {
        w.size(self.normal);
        w.size(self.skin_4bone);
        w.size(self.skin_8bone);
        w.size(self.skin_free_bone_size);
    }
}

/// ヘッダー。DxLibは、個数と大きさの合計からメモリを確保する。
fn write_header(w: &mut Writer, model: &ModelData, offsets: &Offsets, sizes: &HeaderSizes) {
    let section = |w: &mut Writer, section: Section| {
        w.size(section.count);
        w.size(section.first);
    };
    let frame_pointer =
        |index: Option<usize>| index.map_or(0, |index| offsets.frames.first + index * FRAME_SIZE);
    w.bytes(MAGIC);
    w.u32(0);
    w.flag(model.right_hand);
    w.flag(false);
    w.size(offsets.draw_material_table.count * 4);
    w.size(offsets.matrix_table.count * 4);
    w.size(offsets.draw_material_table.first);
    w.size(offsets.matrix_table.first);
    section(w, offsets.frames);
    w.size(model.top_frames().count());
    w.size(frame_pointer(model.top_frames().next()));
    w.size(frame_pointer(model.top_frames().last()));
    section(w, offsets.use_skin_bones);
    section(w, offsets.materials);
    section(w, offsets.textures);
    section(w, offsets.meshes);
    section(w, offsets.lights);
    section(w, offsets.skin_bones);
    section(w, offsets.skin_bone_use_frames);
    section(w, offsets.triangle_lists);
    w.size(sizes.vertices.first);
    w.size(sizes.vertices.count);
    VertexNums::new(model.triangle_lists.iter()).write(w);

    let position_size: usize = model
        .frames
        .iter()
        .map(|frame| (12 + 8 * recorded_bone_blend_num(frame)) * frame.positions.len())
        .sum();
    let normal_num: usize = model.frames.iter().map(|frame| frame.normals.len()).sum();
    let vertex_size: usize = model
        .meshes
        .iter()
        .map(|mesh| (20 + 8 * mesh.uv_set_num) * mesh.vertices.len())
        .sum();
    let face_num: usize = model.meshes.iter().map(|mesh| mesh.faces.len()).sum();
    let list_vertex_num: usize = model
        .triangle_lists
        .iter()
        .map(|list| list.mesh_vertices.len())
        .sum();
    let index_num: usize = model
        .triangle_lists
        .iter()
        .map(|list| list.indices.len())
        .sum();
    w.size(position_size);
    w.size(normal_num);
    w.size(vertex_size);
    w.size(face_num);
    w.size(list_vertex_num);
    w.size(index_num);
    w.size(index_num / 3);
    w.size(list_vertex_num);

    w.size(sizes.strings);
    w.size(offsets.strings);
    let anims = offsets.anims.as_ref();
    w.size(anims.map_or(0, |anims| anims.expanded_key_size));
    section(w, sizes.keys);
    let table = |w: &mut Writer, table: Section, size: usize| {
        w.size(table.count);
        w.size(size);
        w.size(table.first);
    };
    let key_sets = anims.map(|anims| anims.key_sets).unwrap_or_default();
    table(w, key_sets, ANIM_KEY_SET_SIZE);
    let anim_section = anims.map(|anims| anims.anims).unwrap_or_default();
    table(w, anim_section, ANIM_SIZE);
    section(w, anims.map(|anims| anims.sets).unwrap_or_default());
    w.zeros(16);
    w.size(offsets.shape.as_ref().map_or(0, |shape| shape.header));
    w.size(offsets.physics.as_ref().map_or(0, |physics| physics.header));
    w.u8(model.material_number_order_draw.into());
    // 文字列は、UTF-8で記録する。
    w.u8(1);
    w.zeros(54);
    debug_assert_eq!(w.len(), HEADER_SIZE);
}

const fn rotate_order_code(order: RotationOrder) -> u32 {
    match order {
        RotationOrder::Xyz => 0,
        RotationOrder::Xzy => 1,
        RotationOrder::Yzx => 2,
        RotationOrder::Yxz => 3,
        RotationOrder::Zxy => 4,
        RotationOrder::Zyx => 5,
    }
}

const fn vertex_type_code(vertex_type: &VertexType) -> u16 {
    match vertex_type {
        VertexType::Normal => vertex_type::NORMAL,
        VertexType::Skin4Bone { .. } => vertex_type::SKIN_4BONE,
        VertexType::Skin8Bone { .. } => vertex_type::SKIN_8BONE,
        VertexType::SkinFreeBone { .. } => vertex_type::SKIN_FREEBONE,
    }
}

fn frame_flags(frame: &Frame) -> u32 {
    let flag = |condition: bool, flag| if condition { flag } else { 0 };
    flag(frame.visible, frame_flag::VISIBLE)
        | flag(
            frame.ignore_parent_transform,
            frame_flag::IGNORE_PARENT_TRANSFORM,
        )
        | flag(frame.pre_rotate.is_some(), frame_flag::PRE_ROTATE)
        | flag(frame.post_rotate.is_some(), frame_flag::POST_ROTATE)
        | flag(frame.has_tangent_binormal, frame_flag::TANGENT_BINORMAL)
}

/// 同じ親を持つフレームの、前と次。
fn frame_siblings(model: &ModelData) -> Vec<[Option<usize>; 2]> {
    let mut siblings = vec![[None; 2]; model.frames.len()];
    let mut link = |indices: &mut dyn Iterator<Item = usize>| {
        let mut previous: Option<usize> = None;
        for index in indices {
            siblings[index][0] = previous;
            if let Some(previous) = previous {
                siblings[previous][1] = Some(index);
            }
            previous = Some(index);
        }
    };
    link(&mut model.top_frames());
    for index in 0..model.frames.len() {
        link(&mut model.children(index));
    }
    siblings
}

fn write_frames(
    w: &mut Writer,
    model: &ModelData,
    offsets: &Offsets,
    tables: &ChangeTables,
    vertices: &[(u16, usize)],
    vertex_data: usize,
    names: &mut impl Iterator<Item = usize>,
) {
    let frame_pointer =
        |index: Option<usize>| index.map_or(0, |index| offsets.frames.first + index * FRAME_SIZE);
    let siblings = frame_siblings(model);
    let mut use_skin_bone_num = 0;
    let mut frame_shape_num = 0;
    for (index, frame) in model.frames.iter().enumerate() {
        let start = w.len();
        w.links(offsets.frames.first, index, model.frames.len(), FRAME_SIZE);
        w.size(name(names));
        w.size(index);
        let change = &tables.frames[index];
        w.change_info(
            change.draw_material,
            offsets.draw_material_table.first + change.draw_material_fill * 4,
        );
        w.change_info(
            change.matrix,
            offsets.matrix_table.first + change.matrix_fill * 4,
        );
        w.size(change.total_mesh_num);
        w.size(frame.total_child_num);
        w.size(frame_pointer(frame.parent));
        w.size(frame_pointer(model.children(index).next()));
        w.size(frame_pointer(model.children(index).last()));
        let [previous, next] = siblings[index];
        w.size(frame_pointer(previous));
        w.size(frame_pointer(next));
        w.vector(frame.translate);
        w.vector(frame.scale);
        w.vector(frame.rotate);
        w.u32(rotate_order_code(frame.rotate_order));
        w.quaternion(frame.quaternion);
        w.u32(frame_flags(frame));

        let lists = || {
            model.meshes[frame.meshes.clone()]
                .iter()
                .flat_map(|mesh| &model.triangle_lists[mesh.triangle_lists.clone()])
        };
        w.flag(lists().any(|list| list.vertex_type != VertexType::Normal));
        w.size(lists().map(|list| list.indices.len() / 3).sum());
        w.size(lists().map(|list| list.mesh_vertices.len()).sum());
        w.pointed_range(&frame.meshes, offsets.meshes.first, MESH_SIZE);
        // ボーンは、`prepare`がフレームの順に並べ替えてある。
        let first_bone = model.skin_bones.partition_point(|bone| bone.frame < index);
        let last_bone = model.skin_bones.partition_point(|bone| bone.frame <= index);
        w.pointed_range(
            &(first_bone..last_bone),
            offsets.skin_bones.first,
            SKIN_BONE_SIZE,
        );
        let bone_num = frame.use_skin_bones.len();
        w.pointed_range(
            &(use_skin_bone_num..use_skin_bone_num + bone_num),
            offsets.use_skin_bones.first,
            4,
        );
        use_skin_bone_num += bone_num;
        w.size(
            frame
                .light
                .map_or(0, |light| offsets.lights.first + light * LIGHT_SIZE),
        );
        let (vertex_flag, vertex_offset) = vertices[index];
        w.u16(vertex_flag);
        w.short(recorded_bone_blend_num(frame));
        w.f32(frame.smoothing_angle);
        w.flag(frame.auto_create_normal);
        w.size(frame.positions.len());
        w.size(frame.normals.len());
        w.size(vertex_data + vertex_offset);
        w.zeros(16);
        match &offsets.shape {
            Some(shape) if !frame.shapes.is_empty() => {
                w.size(shape.frames.first + frame_shape_num * FRAME_SHAPE_SIZE);
                frame_shape_num += 1;
            }
            _ => w.u32(0),
        }
        w.vector(frame.pre_rotate.unwrap_or_default());
        w.vector(frame.post_rotate.unwrap_or_default());
        w.zeros(32);
        debug_assert_eq!(w.len() - start, FRAME_SIZE);
    }
}

fn write_layers(w: &mut Writer, layers: &[MaterialLayer]) {
    w.size(layers.len());
    for index in 0..MATERIAL_LAYER_MAX_NUM {
        match layers.get(index) {
            Some(layer) => {
                w.index(layer.texture);
                w.u32(layer.blend_type.code());
                w.zeros(16);
            }
            None => w.zeros(24),
        }
    }
}

fn write_materials(
    w: &mut Writer,
    model: &ModelData,
    offsets: &Offsets,
    names: &mut impl Iterator<Item = usize>,
) {
    for (index, material) in model.materials.iter().enumerate() {
        w.links(
            offsets.materials.first,
            index,
            model.materials.len(),
            MATERIAL_SIZE,
        );
        w.size(name(names));
        w.size(index);
        w.color_f(material.diffuse);
        w.color_f(material.ambient);
        w.color_f(material.specular);
        w.color_f(material.emissive);
        w.f32(material.power);
        w.f32(0.0);
        write_layers(w, &material.diffuse_layers);
        write_layers(w, &material.specular_layers);
        write_layers(w, &material.normal_layers);
        w.flag(material.alpha_test.is_some());
        match material.alpha_test {
            Some(test) => {
                w.u32(test.function.code());
                w.i32(test.reference);
            }
            None => w.zeros(8),
        }
        w.u32(material.draw_blend_mode.code());
        w.i32(material.draw_blend_param);
        w.zeros(16);
        w.size(offsets.toons.first + index * MATERIAL_TOON_SIZE);
        w.size(offsets.add_infos.first + index * MATERIAL_ADD_INFO_SIZE);
        w.zeros(8);
    }
    for material in &model.materials {
        write_toon(w, material);
    }
    for material in &model.materials {
        write_layers(w, &material.emissive_layers);
        write_layers(w, &material.shininess_layers);
        write_layers(w, &material.reflection_factor_layers);
        w.zeros(16);
    }
}

fn write_toon(w: &mut Writer, material: &Material) {
    let toon = &material.toon;
    let grad_texture = |w: &mut Writer, texture| match texture {
        GradTexture::Default => w.i32(-1),
        GradTexture::Gradation => w.i32(-2),
        GradTexture::Texture(index) => w.size(index),
    };
    w.u32(toon.material_type.code());
    grad_texture(w, toon.diffuse_grad_texture);
    grad_texture(w, toon.specular_grad_texture);
    w.u32(toon.diffuse_grad_blend_type.code());
    w.u32(toon.specular_grad_blend_type.code());
    w.f32(toon.outline_width);
    w.color_f(toon.outline_color);
    w.f32(toon.outline_dot_width);
    match toon.sphere_map_texture {
        Some(texture) => {
            w.u8(1);
            // 番号は3以下なので、`u8`に収まる。
            w.u8(toon.sphere_map_blend_type.code() as u8);
            w.signed_short(texture);
        }
        None => w.zeros(4),
    }
    w.zeros(8);
}

fn write_texture(
    w: &mut Writer,
    index: usize,
    texture: &Texture,
    names: &mut impl Iterator<Item = usize>,
) {
    w.size(name(names));
    w.size(index);
    w.size(name(names));
    w.size(name(names));
    w.flag(texture.bump_image_next_pixel_length.is_some());
    w.f32(texture.bump_image_next_pixel_length.unwrap_or_default());
    w.u32(texture.address_mode_u.code());
    w.u32(texture.address_mode_v.code());
    w.u32(texture.filter_mode.code());
    w.zeros(8);
    let mut flag = texture_flag::VALID_SCALE_UV;
    if texture.reverse {
        flag |= texture_flag::REVERSE;
    }
    if texture.bmp32_all_zero_alpha_to_xrgb8 {
        flag |= texture_flag::BMP32_ALL_ZERO_ALPHA_TO_XRGB8;
    }
    w.u8(flag);
    w.zeros(3);
    w.f32s(&texture.scale);
    w.zeros(4);
}

fn write_mesh(
    w: &mut Writer,
    index: usize,
    mesh: &Mesh,
    offsets: &Offsets,
    change: ChangeInfo,
    vertex_flag: u32,
    vertex_data: usize,
) {
    w.size(index);
    w.size(offsets.frames.first + mesh.frame * FRAME_SIZE);
    w.size(offsets.materials.first + mesh.material * MATERIAL_SIZE);
    w.change_info(change, 0);
    w.flag(mesh.use_vertex_diffuse_color);
    w.flag(mesh.use_vertex_specular_color);
    w.u8(mesh.not_one_diffuse_alpha.into());
    w.u8(mesh.shape.into());
    w.zeros(2);
    w.pointed_range(
        &mesh.triangle_lists,
        offsets.triangle_lists.first,
        TRIANGLE_LIST_SIZE,
    );
    w.u8(mesh.visible.into());
    // 番号は2以下なので、`u8`に収まる。
    w.u8(mesh.back_culling.code() as u8);
    w.byte(mesh.uv_set_num);
    // 1組のテクスチャ座標は、uとvの2つ。
    w.u8(2);
    w.u32(vertex_flag);
    w.size(mesh.vertices.len());
    w.size(mesh.faces.len());
    w.size(vertex_data);
    w.zeros(32);
}

fn write_skin_bones(w: &mut Writer, model: &ModelData, offsets: &Offsets) {
    // ボーンごとに、使うフレームと、そのフレームの中での番号を集める。
    let mut use_frames = vec![Vec::new(); model.skin_bones.len()];
    for (index, frame) in model.frames.iter().enumerate() {
        for (matrix_index, &bone) in frame.use_skin_bones.iter().enumerate() {
            use_frames[bone].push((index, matrix_index));
        }
    }
    let mut start = 0;
    for (index, bone) in model.skin_bones.iter().enumerate() {
        w.links(
            offsets.skin_bones.first,
            index,
            model.skin_bones.len(),
            SKIN_BONE_SIZE,
        );
        w.size(index);
        w.size(bone.frame);
        w.matrix(&bone.model_local_matrix);
        let m = &bone.model_local_matrix.m;
        let is_translate_only = (0..3).all(|row| {
            (0..3).all(|column| m[row][column] == if row == column { 1.0 } else { 0.0 })
        });
        w.flag(is_translate_only);
        let end = start + use_frames[index].len();
        w.pointed_range(
            &(start..end),
            offsets.skin_bone_use_frames.first,
            SKIN_BONE_USE_FRAME_SIZE,
        );
        start = end;
        w.zeros(8);
    }
    for (frame, matrix_index) in use_frames.into_iter().flatten() {
        w.size(frame);
        w.size(matrix_index);
    }
}

/// メッシュを保存しないときは、`ModelData`のシェイプのメッシュが空なので、名前だけを書く。
fn write_shapes(
    w: &mut Writer,
    model: &ModelData,
    offsets: &Offsets,
    shape_offsets: &ShapeOffsets,
    names: &mut impl Iterator<Item = usize>,
) {
    let section = |w: &mut Writer, section: Section| {
        w.size(section.count);
        w.size(section.first);
    };
    section(w, shape_offsets.frames);
    section(w, shape_offsets.shapes);
    section(w, shape_offsets.meshes);
    // DxLibは、この個数の頂点のメモリを確保する。
    section(w, shape_offsets.vertices);
    w.zeros(8);
    let has_mesh = shape_offsets.meshes.count > 0;
    let shape_meshes = || model.meshes.iter().filter(|mesh| mesh.shape);
    w.size(shape_meshes().map(|mesh| mesh.vertices.len()).sum());
    w.size(if has_mesh { SHAPE_VERTEX_SIZE } else { 0 });
    VertexNums::new(
        shape_meshes().flat_map(|mesh| &model.triangle_lists[mesh.triangle_lists.clone()]),
    )
    .write(w);
    w.zeros(32);

    for frame in &model.frames {
        if !frame.shapes.is_empty() {
            w.pointed_range(&frame.shapes, shape_offsets.shapes.first, SHAPE_SIZE);
        }
    }
    let mut mesh_num = 0;
    for (index, shape) in model.shapes.iter().enumerate() {
        w.links(
            shape_offsets.shapes.first,
            index,
            model.shapes.len(),
            SHAPE_SIZE,
        );
        w.size(name(names));
        w.size(index);
        w.size(offsets.frames.first + shape.frame * FRAME_SIZE);
        let end = mesh_num + shape.meshes.len();
        w.pointed_range(
            &(mesh_num..end),
            shape_offsets.meshes.first,
            SHAPE_MESH_SIZE,
        );
        mesh_num = end;
        w.zeros(32);
    }
    let meshes = || model.shapes.iter().flat_map(|shape: &Shape| &shape.meshes);
    let mut vertex_num = 0;
    for (index, mesh) in meshes().enumerate() {
        w.links(
            shape_offsets.meshes.first,
            index,
            shape_offsets.meshes.count,
            SHAPE_MESH_SIZE,
        );
        w.size(index);
        w.size(offsets.meshes.first + mesh.mesh * MESH_SIZE);
        w.zeros(4);
        let end = vertex_num + mesh.vertices.len();
        w.pointed_range(
            &(vertex_num..end),
            shape_offsets.vertices.first,
            SHAPE_VERTEX_SIZE,
        );
        vertex_num = end;
        w.zeros(32);
    }
    for vertex in meshes().flat_map(|mesh: &ShapeMesh| &mesh.vertices) {
        w.u32(vertex.vertex);
        w.vector(vertex.position);
        w.vector(vertex.normal);
    }
}

fn write_physics(
    w: &mut Writer,
    physics: &Physics,
    offsets: &PhysicsOffsets,
    frames: usize,
    names: &mut impl Iterator<Item = usize>,
) {
    w.f32(physics.world_gravity);
    for section in [offsets.rigid_bodies, offsets.joints] {
        w.size(section.count);
        w.size(section.first);
    }
    w.zeros(32);
    let bodies = &physics.rigid_bodies;
    for (index, body) in bodies.iter().enumerate() {
        w.links(
            offsets.rigid_bodies.first,
            index,
            bodies.len(),
            RIGID_BODY_SIZE,
        );
        w.size(name(names));
        w.size(index);
        w.size(
            body.target_frame
                .map_or(0, |frame| frames + frame * FRAME_SIZE),
        );
        w.i32(body.group_index);
        w.u32(body.group_target);
        w.u32(body.shape.code());
        w.vector(body.size);
        w.vector(body.position);
        w.vector(body.rotation);
        w.f32(body.weight);
        w.f32(body.position_damping);
        w.f32(body.rotation_damping);
        w.f32(body.recoil);
        w.f32(body.friction);
        w.u32(body.body_type.code());
        w.flag(body.no_copy_to_bone);
        w.zeros(32);
    }
    let body_pointer = |index: Option<usize>| {
        index.map_or(0, |index| {
            offsets.rigid_bodies.first + index * RIGID_BODY_SIZE
        })
    };
    for (index, joint) in physics.joints.iter().enumerate() {
        w.links(
            offsets.joints.first,
            index,
            physics.joints.len(),
            JOINT_SIZE,
        );
        w.size(name(names));
        w.size(index);
        w.size(body_pointer(joint.rigid_body_a));
        w.size(body_pointer(joint.rigid_body_b));
        w.vector(joint.position);
        w.vector(joint.rotation);
        joint
            .constrain_position
            .into_iter()
            .chain(joint.constrain_rotation)
            .for_each(|vector| w.vector(vector));
        w.vector(joint.spring_position);
        w.vector(joint.spring_rotation);
        w.zeros(32);
    }
}
