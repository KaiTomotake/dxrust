use dxrust_core::{
    CharCodeFormat,
    dxa_decode,
    math::{Quaternion, RotationOrder},
};

use super::{
    key16::{decode_min, decode_unit},
    layout::*,
    reader::{
        Cursor,
        File,
        List,
        to_color,
        to_floats,
        to_key_matrix,
        to_matrix,
        to_u16s,
        to_usize,
        to_vector,
        try_collect,
    },
};
use crate::{
    AddressMode,
    AlphaTest,
    Anim,
    AnimKeySet,
    AnimKeys,
    AnimSet,
    AnimTarget,
    AnimTimes,
    BoneWeight,
    CompareFunction,
    DrawBlendMode,
    FilterMode,
    Frame,
    GradTexture,
    Joint,
    LayerBlendType,
    LoadModelOptions,
    MATERIAL_LAYER_MAX_NUM,
    Material,
    MaterialBlendType,
    MaterialLayer,
    MaterialToon,
    MaterialType,
    Mesh,
    MeshCulling,
    MeshFace,
    MeshVertex,
    ModelData,
    ModelError,
    ModelLight,
    ModelLightType,
    Normal,
    Physics,
    Position,
    RigidBody,
    RigidBodyShape,
    RigidBodyType,
    Shape,
    ShapeMesh,
    ShapeVertex,
    SkinBone,
    Texture,
    TriangleList,
    UsePhysicsMode,
    VertexType,
    model::{build_tree, make_simple_normals, position_optimize, re_make_normals},
    options::USE_BONE_MAX_NUM,
};

type Result<T> = std::result::Result<T, ModelError>;

/// MV1ファイルの内容から、モデルを作ります。`name`はモデルの名前です。
///
/// 構造体の番号、個数、参照を全て確かめ、壊れたデータを使いません。
///
/// # Errors
///
/// - 先頭の識別子が違うとき: [`ModelError::UnknownFormat`]
/// - 内容が壊れているとき: [`ModelError::Corrupted`]
/// - DxLibが読み込みに対応していない種類のキーか、圧縮された頂点があるとき: [`ModelError::Unsupported`]
/// - 展開したデータか、ファイルから読む頂点を置くメモリが足りないとき: [`ModelError::OutOfMemory`]
pub fn load_mv1(data: &[u8], name: &str, options: &LoadModelOptions) -> Result<ModelData> {
    let compressed = data.strip_prefix(MAGIC).ok_or(ModelError::UnknownFormat)?;
    let body = dxa_decode(compressed).map_err(|error| match error.kind() {
        std::io::ErrorKind::OutOfMemory => ModelError::OutOfMemory,
        _ => ModelError::corrupted("圧縮されたデータを展開できません"),
    })?;
    // 位置は、識別子を含む先頭から数える。
    let mut file = MAGIC.to_vec();
    file.extend(body);

    let mut model = read_model(&File::new(&file))?;
    model.name = name.to_owned();

    if options.ignore_scaling {
        for frame in &mut model.frames {
            frame.scale = to_vector([1.0; 3]);
        }
        model.clear_scale_keys();
    }
    if options.use_physics_mode == UsePhysicsMode::Disable {
        model.physics = None;
    }
    if options.position_optimize {
        position_optimize(&mut model);
    }
    if options.re_make_normal {
        re_make_normals(&mut model, options.re_make_normal_smoothing_angle);
    }
    Ok(model)
}

/// 要素の個数と、先頭の位置。
#[derive(Clone, Copy)]
struct Section {
    count: usize,
    first: u32,
}

impl Section {
    fn read(cursor: &mut Cursor) -> Result<Self> {
        Ok(Self {
            count: cursor.count()?,
            first: cursor.u32()?,
        })
    }

    /// 次の要素への位置をたどって並べる。
    fn list(self, file: &File, size: usize) -> Result<List> {
        file.list(self.first, self.count, size)
    }
}

/// 文字列の領域。
struct Strings<'a, 'f> {
    file: &'f File<'a>,
    start: usize,
    format: CharCodeFormat,
}

impl Strings<'_, '_> {
    fn read(&self, offset: u32) -> Result<String> {
        let offset = self.start.saturating_add(to_usize(offset));
        self.file.string(offset, self.format)
    }

    /// 0なら文字列がないとみなして読む。
    fn read_optional(&self, offset: u32) -> Result<Option<String>> {
        Ok(match offset {
            0 => None,
            _ => Some(self.read(offset)?).filter(|text| !text.is_empty()),
        })
    }
}

/// 参照を番号に変えるための、構造体の一覧。
struct Lists {
    frames: List,
    meshes: List,
    triangle_lists: List,
    materials: List,
    textures: List,
    lights: List,
    skin_bones: List,
    shapes: List,
    /// フレームが使うボーンの表。
    use_skin_bones: Section,
}

fn read_model(file: &File) -> Result<ModelData> {
    let header = &mut file.record(0, HEADER_SIZE)?;
    header.skip(8)?;
    let right_hand = header.flag()?;
    header.skip(20)?;
    let frames = Section::read(header)?;
    // 最上位のフレームは、親の有無から決める。
    header.skip(12)?;
    let use_skin_bones = Section::read(header)?;
    let materials = Section::read(header)?;
    let textures = Section::read(header)?;
    let meshes = Section::read(header)?;
    let lights = Section::read(header)?;
    let skin_bones = Section::read(header)?;
    // ボーンを使うフレームは、フレームが使うボーンから求められる。
    header.skip(8)?;
    let triangle_lists = Section::read(header)?;
    // 個数と大きさの合計は、読みながら求める。
    header.skip(60)?;
    let strings_start = to_usize(header.u32()?);
    header.skip(12)?;
    let key_sets = Table::read(header)?;
    let anims = Table::read(header)?;
    let anim_sets = Section::read(header)?;
    header.skip(16)?;
    let shape_header = header.u32()?;
    let physics_header = header.u32()?;
    let material_number_order_draw = header.u8()? != 0;
    let is_utf8 = header.u8()? != 0;

    let strings = Strings {
        file,
        start: strings_start,
        format: if is_utf8 {
            CharCodeFormat::Utf8
        } else {
            CharCodeFormat::ShiftJis
        },
    };
    let shape_sections = match shape_header {
        0 => None,
        offset => Some(ShapeSections::read(file, offset)?),
    };
    let lists = Lists {
        frames: frames.list(file, FRAME_SIZE)?,
        meshes: meshes.list(file, MESH_SIZE)?,
        triangle_lists: triangle_lists.list(file, TRIANGLE_LIST_SIZE)?,
        materials: materials.list(file, MATERIAL_SIZE)?,
        textures: textures.list(file, TEXTURE_SIZE)?,
        lights: lights.list(file, LIGHT_SIZE)?,
        skin_bones: skin_bones.list(file, SKIN_BONE_SIZE)?,
        shapes: match &shape_sections {
            Some(sections) => sections.shapes.list(file, SHAPE_SIZE)?,
            None => file.list(0, 0, SHAPE_SIZE)?,
        },
        use_skin_bones,
    };

    let mut normal_nums = Vec::with_capacity(lists.frames.len());
    let mut frames = lists.frames.read(file, FRAME_SIZE, |index, cursor| {
        let (frame, normal_num) = read_frame(file, &strings, &lists, index, cursor)?;
        normal_nums.push(normal_num);
        Ok(frame)
    })?;
    build_tree(&mut frames).ok_or(ModelError::corrupted(
        "フレームが、親の直後に子孫が続く順に並んでいません",
    ))?;
    let materials = lists.materials.read(file, MATERIAL_SIZE, |_, cursor| {
        read_material(file, &strings, lists.textures.len(), cursor)
    })?;
    let textures = lists.textures.read(file, TEXTURE_SIZE, |_, cursor| {
        read_texture(&strings, cursor)
    })?;
    let lights = lists.lights.read(file, LIGHT_SIZE, |_, cursor| {
        read_light(&strings, frames.len(), cursor)
    })?;
    let skin_bones = lists.skin_bones.read(file, SKIN_BONE_SIZE, |_, cursor| {
        cursor.skip(12)?;
        Ok(SkinBone {
            frame: element(cursor.u32()?, frames.len(), "ボーンのフレームがありません")?,
            model_local_matrix: to_matrix(cursor.floats()?),
        })
    })?;
    let mut meshes = lists.meshes.read(file, MESH_SIZE, |_, cursor| {
        read_mesh(file, &lists, &frames, &normal_nums, cursor)
    })?;
    check_partition(
        frames.iter().map(|frame| &frame.meshes),
        meshes.iter().map(|mesh| mesh.frame),
        "フレームとメッシュの対応が一致しません",
    )?;
    let triangle_lists = lists
        .triangle_lists
        .read(file, TRIANGLE_LIST_SIZE, |_, cursor| {
            read_triangle_list(file, &lists, &frames, &meshes, cursor)
        })?;
    check_partition(
        meshes.iter().map(|mesh| &mesh.triangle_lists),
        triangle_lists.iter().map(|list| list.mesh),
        "メッシュとトライアングルリストの対応が一致しません",
    )?;
    for mesh in &mut meshes {
        mesh.faces = make_faces(&triangle_lists[mesh.triangle_lists.clone()])?;
    }

    let shapes = match shape_sections {
        Some(sections) => read_shapes(file, &strings, &lists, &sections, &meshes)?,
        None => Vec::new(),
    };
    check_partition(
        frames.iter().map(|frame| &frame.shapes),
        shapes.iter().map(|shape| shape.frame),
        "フレームとシェイプの対応が一致しません",
    )?;
    let anim_sets = read_anim_sets(file, &strings, &frames, anim_sets, anims, key_sets)?;
    let physics = match physics_header {
        0 => None,
        offset => Some(read_physics(file, &strings, &lists, offset)?),
    };

    for (frame, normal_num) in frames.iter_mut().zip(normal_nums) {
        if let NormalNum::NotRecorded(_) = normal_num {
            add_empty_normals(frame, &mut meshes)?;
            make_simple_normals(frame, &meshes);
        }
    }

    Ok(ModelData {
        name: String::new(),
        right_hand,
        material_number_order_draw,
        frames,
        meshes,
        triangle_lists,
        materials,
        textures,
        lights,
        skin_bones,
        shapes,
        anim_sets,
        physics,
    })
}

/// フレームの法線の個数。
#[derive(Clone, Copy)]
enum NormalNum {
    Recorded(usize),
    /// 法線の値が記録されていない。
    NotRecorded(usize),
}

/// 値が記録されていない法線を、頂点が使う数だけ加える。
///
/// 記録された個数だけを大きくしたデータで、大量のメモリを使わないように、使われない法線を除いて番号を詰める。
fn add_empty_normals(frame: &mut Frame, meshes: &mut [Mesh]) -> Result<()> {
    let meshes = &mut meshes[frame.meshes.clone()];
    let vertex_num = meshes.iter().map(|mesh| mesh.vertices.len()).sum();
    let mut numbers = Vec::new();
    numbers
        .try_reserve_exact(vertex_num)
        .map_err(|_| ModelError::OutOfMemory)?;
    numbers.extend(
        meshes
            .iter()
            .flat_map(|mesh| &mesh.vertices)
            .map(|vertex| vertex.normal),
    );
    numbers.sort_unstable();
    numbers.dedup();
    for vertex in meshes.iter_mut().flat_map(|mesh| &mut mesh.vertices) {
        // 全ての番号を集めたので、必ず見つかる。
        vertex.normal = numbers.partition_point(|&number| number < vertex.normal) as u32;
    }
    frame.normals = try_collect(numbers.iter().map(|_| Ok(Normal::default())))?;
    Ok(())
}

/// `num`個のうちの1つを表す番号か確かめる。
fn element(index: u32, num: usize, reason: &'static str) -> Result<usize> {
    Some(to_usize(index))
        .filter(|&index| index < num)
        .ok_or(ModelError::Corrupted { reason })
}

/// 負なら`None`とする番号を確かめる。
fn optional_element(index: i32, num: usize, reason: &'static str) -> Result<Option<usize>> {
    u32::try_from(index)
        .ok()
        .map(|index| element(index, num, reason))
        .transpose()
}

/// `ranges`が、`owners`の全ての要素を重複なく分けていて、所有者も一致するかを確かめる。
fn check_partition<'a>(
    ranges: impl Iterator<Item = &'a std::ops::Range<usize>>,
    owners: impl ExactSizeIterator<Item = usize>,
    reason: &'static str,
) -> Result<()> {
    let owners: Vec<_> = owners.collect();
    // 所有者が一致すれば、違う所有者の範囲は重ならない。個数の合計が一致すれば、漏れもない。
    let mut total = 0;
    for (owner, range) in ranges.enumerate() {
        total += range.len();
        if owners[range.clone()].iter().any(|&other| other != owner) {
            return Err(ModelError::Corrupted { reason });
        }
    }
    if total != owners.len() {
        return Err(ModelError::Corrupted { reason });
    }
    Ok(())
}

fn rotate_order(code: u32) -> Option<RotationOrder> {
    Some(match code {
        0 => RotationOrder::Xyz,
        1 => RotationOrder::Xzy,
        2 => RotationOrder::Yzx,
        3 => RotationOrder::Yxz,
        4 => RotationOrder::Zxy,
        5 => RotationOrder::Zyx,
        _ => return None,
    })
}

const INVALID_ROTATE_ORDER: &str = "回転の順序の番号が不正です";

/// フレームと、その法線の個数を読む。
fn read_frame(
    file: &File,
    strings: &Strings,
    lists: &Lists,
    index: usize,
    cursor: &mut Cursor,
) -> Result<(Frame, NormalNum)> {
    cursor.skip(8)?;
    let name = strings.read(cursor.u32()?)?;
    // 変更の管理の情報と、メッシュと子の総数は、構造から求められる。
    cursor.skip(44)?;
    let parent = file.index_of(
        cursor.u32()?,
        &lists.frames,
        NAMED_INDEX_OFFSET,
        "フレームの親が不正です",
    )?;
    if parent.is_some_and(|parent| parent >= index) {
        return Err(ModelError::corrupted("フレームの親が、子より後にあります"));
    }
    // 子と兄弟は、親と並び順から求められる。
    cursor.skip(16)?;
    let translate = cursor.vector()?;
    let scale = cursor.vector()?;
    let rotate = cursor.vector()?;
    let rotate_order = cursor.code(rotate_order, INVALID_ROTATE_ORDER)?;
    let [x, y, z, w] = cursor.floats()?;
    let flag = cursor.u32()?;
    cursor.skip(12)?;
    let mesh_num = cursor.count()?;
    let meshes = file.range_of(
        cursor.u32()?,
        mesh_num,
        &lists.meshes,
        UNNAMED_INDEX_OFFSET,
        "フレームのメッシュが不正です",
    )?;
    // このフレームを使うボーンは、ボーンの側から求められる。
    cursor.skip(8)?;
    let use_skin_bones = read_use_skin_bones(file, lists, Section::read(cursor)?)?;
    let light = file.index_of(
        cursor.u32()?,
        &lists.lights,
        NAMED_INDEX_OFFSET,
        "フレームのライトが不正です",
    )?;
    let vertex_flag = cursor.u16()?;
    let max_bone_blend_num = usize::from(cursor.u16()?);
    let smoothing_angle = cursor.f32()?;
    let auto_create_normal = cursor.flag()?;
    let position_num = cursor.count()?;
    let normal_num = cursor.count()?;
    let vertex_data = cursor.u32()?;
    cursor.skip(16)?;
    let shapes = match cursor.u32()? {
        0 => 0..0,
        offset => {
            let mut shape = file.record(to_usize(offset), FRAME_SHAPE_SIZE)?;
            let num = shape.count()?;
            file.range_of(
                shape.u32()?,
                num,
                &lists.shapes,
                NAMED_INDEX_OFFSET,
                "フレームのシェイプが不正です",
            )?
        }
    };
    let pre_rotate = cursor.vector()?;
    let post_rotate = cursor.vector()?;

    let mut frame = Frame {
        name,
        parent,
        total_child_num: 0,
        translate,
        scale,
        rotate,
        rotate_order,
        quaternion: Quaternion::new(x, y, z, w),
        visible: flag & frame_flag::VISIBLE != 0,
        ignore_parent_transform: flag & frame_flag::IGNORE_PARENT_TRANSFORM != 0,
        pre_rotate: (flag & frame_flag::PRE_ROTATE != 0).then_some(pre_rotate),
        post_rotate: (flag & frame_flag::POST_ROTATE != 0).then_some(post_rotate),
        smoothing_angle,
        auto_create_normal,
        meshes,
        shapes,
        use_skin_bones,
        light,
        positions: Vec::new(),
        bone_weights: Vec::new(),
        normals: Vec::new(),
        has_tangent_binormal: false,
    };
    if position_num > 0 {
        let mut data = file.cursor(to_usize(vertex_data))?;
        read_positions(&mut data, &mut frame, vertex_flag, position_num)?;
        if vertex_flag & frame_vertex_flag::WEIGHT_NONE == 0 {
            read_bone_weights(&mut data, &mut frame, vertex_flag, max_bone_blend_num)?;
        }
        let normal_type = vertex_flag & frame_vertex_flag::NORMAL_TYPE_MASK;
        if normal_type == frame_vertex_flag::NORMAL_TYPE_NONE {
            return Ok((frame, NormalNum::NotRecorded(normal_num)));
        }
        read_normals(&mut data, &mut frame, vertex_flag, normal_num)?;
    }
    let normal_num = NormalNum::Recorded(frame.normals.len());
    Ok((frame, normal_num))
}

/// フレームが使うボーンの番号を、ファイル全体の表から読む。
fn read_use_skin_bones(file: &File, lists: &Lists, section: Section) -> Result<Vec<usize>> {
    const REASON: &str = "フレームが使うボーンが不正です";
    if section.count == 0 {
        return Ok(Vec::new());
    }
    let table = lists.use_skin_bones;
    let start = section
        .first
        .checked_sub(table.first)
        .filter(|offset| offset % 4 == 0)
        .map(|offset| to_usize(offset / 4));
    let end = start.and_then(|start| start.checked_add(section.count));
    if end.is_none_or(|end| end > table.count) {
        return Err(ModelError::Corrupted { reason: REASON });
    }
    file.cursor(to_usize(section.first))?
        .array(section.count)?
        .map(|pointer| {
            let pointer = u32::from_le_bytes(pointer);
            file.index_of(pointer, &lists.skin_bones, UNNAMED_INDEX_OFFSET, REASON)?
                .ok_or(ModelError::Corrupted { reason: REASON })
        })
        .collect()
}

fn read_positions(
    data: &mut Cursor,
    frame: &mut Frame,
    vertex_flag: u16,
    position_num: usize,
) -> Result<()> {
    let position = |position| Position {
        position: to_vector(position),
        weights: 0..0,
    };
    frame.positions = if vertex_flag & frame_vertex_flag::POSITION_B16 != 0 {
        let bases: [f32; 6] = data.floats()?;
        try_collect(data.array::<6>(position_num)?.map(|bytes| {
            let values = to_u16s::<3>(&bytes);
            Ok(position(std::array::from_fn(|axis| {
                let [min, width] = [bases[axis * 2], bases[axis * 2 + 1]];
                f32::from(values[axis]) * width / 60000.0 + min
            })))
        }))?
    } else {
        try_collect(
            data.array::<12>(position_num)?
                .map(|bytes| Ok(position(to_floats(&bytes)))),
        )?
    };
    Ok(())
}

fn read_bone_weights(
    data: &mut Cursor,
    frame: &mut Frame,
    vertex_flag: u16,
    max_bone_blend_num: usize,
) -> Result<()> {
    let is_wide_index = vertex_flag & frame_vertex_flag::BONE_INDEX_U16 != 0;
    let is_wide_weight = vertex_flag & frame_vertex_flag::WEIGHT_U16 != 0;
    for position in &mut frame.positions {
        let start = frame.bone_weights.len();
        let mut total = 0.0;
        for _ in 0..max_bone_blend_num {
            let (bone, end) = if is_wide_index {
                (u32::from(read_wide(data)?), u32::from(u16::MAX))
            } else {
                (u32::from(read_byte(data)?), u32::from(u8::MAX))
            };
            // 番号の最大値は、重みの終わりを表す。
            if bone == end {
                break;
            }
            let bone = element(
                bone,
                frame.use_skin_bones.len(),
                "頂点が使うボーンがありません",
            )?;
            let weight = if is_wide_weight {
                f32::from(read_wide(data)?) / 65535.0
            } else {
                f32::from(read_byte(data)?) / 255.0
            };
            total += weight;
            frame.bone_weights.push(BoneWeight { bone, weight });
        }
        let end = frame.bone_weights.len();
        // 整数に丸めた誤差を、最後の重みに加えて合計を1にする。
        if total < 1.0 && end - start > 1 {
            frame.bone_weights[end - 1].weight += 1.0 - total;
        }
        position.weights = start..end;
    }
    Ok(())
}

fn read_byte(data: &mut Cursor) -> Result<u8> {
    Ok(data.take(1)?[0])
}

fn read_wide(data: &mut Cursor) -> Result<u16> {
    let [value] = to_u16s(data.take(2)?);
    Ok(value)
}

fn read_normals(
    data: &mut Cursor,
    frame: &mut Frame,
    vertex_flag: u16,
    normal_num: usize,
) -> Result<()> {
    let has_tangent = vertex_flag & frame_vertex_flag::TANGENT_BINORMAL != 0;
    let element_num = if has_tangent { 9 } else { 3 };
    let value_num = normal_num
        .checked_mul(element_num)
        .ok_or(ModelError::corrupted(
            "法線の個数が、データの大きさに合いません",
        ))?;
    let values: Vec<f32> = match vertex_flag & frame_vertex_flag::NORMAL_TYPE_MASK {
        frame_vertex_flag::NORMAL_TYPE_S8 => try_collect(
            data.array(value_num)?
                .map(|byte| Ok(f32::from(i8::from_le_bytes(byte)) / 127.0)),
        )?,
        frame_vertex_flag::NORMAL_TYPE_S16 => try_collect(
            data.array(value_num)?
                .map(|bytes| Ok(f32::from(i16::from_le_bytes(bytes)) / 32767.0)),
        )?,
        _ => try_collect(
            data.array(value_num)?
                .map(|bytes| Ok(f32::from_le_bytes(bytes))),
        )?,
    };
    frame.has_tangent_binormal = has_tangent;
    frame.normals = try_collect(values.chunks_exact(element_num).map(|values| {
        let vector = |index: usize| {
            values
                .get(index * 3..)
                .and_then(|rest| rest.first_chunk())
                .copied()
                .map(to_vector)
                .unwrap_or_default()
        };
        Ok(Normal {
            normal: vector(0),
            tangent: vector(1),
            binormal: vector(2),
        })
    }))?;
    Ok(())
}

fn read_material(
    file: &File,
    strings: &Strings,
    texture_num: usize,
    cursor: &mut Cursor,
) -> Result<Material> {
    cursor.skip(8)?;
    let name = strings.read(cursor.u32()?)?;
    cursor.skip(4)?;
    let diffuse = cursor.color_f()?;
    let ambient = cursor.color_f()?;
    let specular = cursor.color_f()?;
    let emissive = cursor.color_f()?;
    let power = cursor.f32()?;
    // 不透明度は、DxLibも使わない。
    cursor.skip(4)?;
    let diffuse_layers = read_layers(cursor, texture_num)?;
    let specular_layers = read_layers(cursor, texture_num)?;
    let normal_layers = read_layers(cursor, texture_num)?;
    let use_alpha_test = cursor.flag()?;
    let alpha_function = cursor.u32()?;
    let alpha_reference = cursor.i32()?;
    // 使わないときの比較方法には、範囲外の値が入る。
    let alpha_test = use_alpha_test
        .then(|| {
            Ok(AlphaTest {
                function: CompareFunction::from_code(alpha_function)
                    .ok_or(ModelError::corrupted("アルファテストの番号が不正です"))?,
                reference: alpha_reference,
            })
        })
        .transpose()?;
    let draw_blend_mode = cursor.code(DrawBlendMode::from_code, "合成方法の番号が不正です")?;
    let draw_blend_param = cursor.i32()?;
    cursor.skip(16)?;
    let toon = match cursor.u32()? {
        0 => MaterialToon::default(),
        offset => read_toon(
            &mut file.record(to_usize(offset), MATERIAL_TOON_SIZE)?,
            texture_num,
        )?,
    };
    let [emissive_layers, shininess_layers, reflection_factor_layers] = match cursor.u32()? {
        0 => Default::default(),
        offset => {
            let info = &mut file.record(to_usize(offset), MATERIAL_ADD_INFO_SIZE)?;
            [
                read_layers(info, texture_num)?,
                read_layers(info, texture_num)?,
                read_layers(info, texture_num)?,
            ]
        }
    };
    Ok(Material {
        name,
        diffuse,
        ambient,
        specular,
        emissive,
        power,
        diffuse_layers,
        specular_layers,
        normal_layers,
        emissive_layers,
        shininess_layers,
        reflection_factor_layers,
        alpha_test,
        draw_blend_mode,
        draw_blend_param,
        toon,
    })
}

const INVALID_TEXTURE: &str = "マテリアルのテクスチャがありません";

fn read_layers(cursor: &mut Cursor, texture_num: usize) -> Result<Vec<MaterialLayer>> {
    let num = cursor.count()?;
    if num > MATERIAL_LAYER_MAX_NUM {
        return Err(ModelError::corrupted("マテリアルの層が多すぎます"));
    }
    let mut layers = Vec::with_capacity(num);
    for index in 0..MATERIAL_LAYER_MAX_NUM {
        let texture = cursor.i32()?;
        let blend_type = cursor.u32()?;
        cursor.skip(16)?;
        // 使わない層の値は、確かめない。
        if index >= num {
            continue;
        }
        let blend_type = match LayerBlendType::from_code(blend_type) {
            Some(blend_type) => blend_type,
            // 最初の層の合成方法は、使わない。
            None if index == 0 => LayerBlendType::Translucent,
            None => return Err(ModelError::corrupted("層の合成方法の番号が不正です")),
        };
        layers.push(MaterialLayer {
            texture: optional_element(texture, texture_num, INVALID_TEXTURE)?,
            blend_type,
        });
    }
    Ok(layers)
}

fn read_toon(cursor: &mut Cursor, texture_num: usize) -> Result<MaterialToon> {
    const INVALID_BLEND_TYPE: &str = "トゥーンの合成方法の番号が不正です";
    let grad_texture = |index| match index {
        -1 => Ok(GradTexture::Default),
        -2 => Ok(GradTexture::Gradation),
        _ => Ok(GradTexture::Texture(
            optional_element(index, texture_num, INVALID_TEXTURE)?
                .ok_or(ModelError::corrupted(INVALID_TEXTURE))?,
        )),
    };
    let material_type = cursor.code(MaterialType::from_code, "マテリアルの種類の番号が不正です")?;
    let diffuse_grad_texture = grad_texture(cursor.i32()?)?;
    let specular_grad_texture = grad_texture(cursor.i32()?)?;
    let diffuse_grad_blend_type = cursor.code(MaterialBlendType::from_code, INVALID_BLEND_TYPE)?;
    let specular_grad_blend_type = cursor.code(MaterialBlendType::from_code, INVALID_BLEND_TYPE)?;
    let outline_width = cursor.f32()?;
    let outline_color = cursor.color_f()?;
    let outline_dot_width = cursor.f32()?;
    let enable_sphere_map = cursor.u8()? != 0;
    let sphere_map_blend_type = cursor.u8()?;
    let sphere_map_texture = cursor.i16()?;
    let mut toon = MaterialToon {
        material_type,
        diffuse_grad_texture,
        specular_grad_texture,
        diffuse_grad_blend_type,
        specular_grad_blend_type,
        outline_width,
        outline_dot_width,
        outline_color,
        ..Default::default()
    };
    if enable_sphere_map {
        toon.sphere_map_texture =
            optional_element(sphere_map_texture.into(), texture_num, INVALID_TEXTURE)?;
        toon.sphere_map_blend_type = MaterialBlendType::from_code(sphere_map_blend_type.into())
            .ok_or(ModelError::corrupted(INVALID_BLEND_TYPE))?;
    }
    Ok(toon)
}

fn read_texture(strings: &Strings, cursor: &mut Cursor) -> Result<Texture> {
    const INVALID_ADDRESS_MODE: &str = "テクスチャの範囲の外の扱いの番号が不正です";
    cursor.skip(8)?;
    let name = strings.read(cursor.u32()?)?;
    cursor.skip(4)?;
    let color_file_path = strings.read_optional(cursor.u32()?)?;
    let alpha_file_path = strings.read_optional(cursor.u32()?)?;
    let is_bump = cursor.flag()?;
    let next_pixel_length = cursor.f32()?;
    let address_mode_u = cursor.code(AddressMode::from_code, INVALID_ADDRESS_MODE)?;
    let address_mode_v = cursor.code(AddressMode::from_code, INVALID_ADDRESS_MODE)?;
    let filter_mode = cursor.code(
        FilterMode::from_code,
        "テクスチャの拡大縮小の方法の番号が不正です",
    )?;
    cursor.skip(8)?;
    let flag = cursor.u8()?;
    cursor.skip(3)?;
    let scale = cursor.floats()?;
    Ok(Texture {
        name,
        color_file_path,
        alpha_file_path,
        bump_image_next_pixel_length: is_bump.then_some(next_pixel_length),
        address_mode_u,
        address_mode_v,
        filter_mode,
        reverse: flag & texture_flag::REVERSE != 0,
        bmp32_all_zero_alpha_to_xrgb8: flag & texture_flag::BMP32_ALL_ZERO_ALPHA_TO_XRGB8 != 0,
        scale: if flag & texture_flag::VALID_SCALE_UV != 0 {
            scale
        } else {
            [1.0; 2]
        },
    })
}

fn read_light(strings: &Strings, frame_num: usize, cursor: &mut Cursor) -> Result<ModelLight> {
    cursor.skip(8)?;
    let name = strings.read(cursor.u32()?)?;
    cursor.skip(4)?;
    Ok(ModelLight {
        name,
        frame: element(cursor.u32()?, frame_num, "ライトのフレームがありません")?,
        light_type: cursor.code(ModelLightType::from_code, "ライトの種類の番号が不正です")?,
        diffuse: cursor.color_f()?,
        specular: cursor.color_f()?,
        ambient: cursor.color_f()?,
        range: cursor.f32()?,
        falloff: cursor.f32()?,
        attenuation: cursor.floats()?,
        theta: cursor.f32()?,
        phi: cursor.f32()?,
    })
}

fn read_mesh(
    file: &File,
    lists: &Lists,
    frames: &[Frame],
    normal_nums: &[NormalNum],
    cursor: &mut Cursor,
) -> Result<Mesh> {
    cursor.skip(12)?;
    let frame = file
        .index_of(
            cursor.u32()?,
            &lists.frames,
            NAMED_INDEX_OFFSET,
            "メッシュのフレームが不正です",
        )?
        .ok_or(ModelError::corrupted("メッシュのフレームが不正です"))?;
    const INVALID_MATERIAL: &str = "メッシュのマテリアルが不正です";
    let material = file
        .index_of(
            cursor.u32()?,
            &lists.materials,
            NAMED_INDEX_OFFSET,
            INVALID_MATERIAL,
        )?
        .ok_or(ModelError::corrupted(INVALID_MATERIAL))?;
    cursor.skip(16)?;
    let use_vertex_diffuse_color = cursor.flag()?;
    let use_vertex_specular_color = cursor.flag()?;
    let not_one_diffuse_alpha = cursor.u8()? != 0;
    let shape = cursor.u8()? != 0;
    cursor.skip(2)?;
    let list_num = cursor.count()?;
    let triangle_lists = file.range_of(
        cursor.u32()?,
        list_num,
        &lists.triangle_lists,
        UNNAMED_INDEX_OFFSET,
        "メッシュのトライアングルリストが不正です",
    )?;
    let visible = cursor.u8()? != 0;
    let back_culling = MeshCulling::from_code(cursor.u8()?.into())
        .ok_or(ModelError::corrupted("カリングの番号が不正です"))?;
    let uv_set_num = usize::from(cursor.u8()?);
    // 組の数は、ディフューズの層の数か1になる。頂点を作り直すときに、組の数だけメモリが増えるのを防ぐ。
    if uv_set_num > MATERIAL_LAYER_MAX_NUM {
        return Err(ModelError::corrupted("テクスチャ座標の組が多すぎます"));
    }
    // テクスチャ座標は、この値によらず1組に2つずつ記録される。
    cursor.skip(1)?;
    let vertex_flag = cursor.u32()?;
    let vertex_num = cursor.count()?;
    // 面の数は、トライアングルリストから求める。
    cursor.skip(4)?;
    let vertex_data = cursor.u32()?;

    let mut mesh = Mesh {
        frame,
        material,
        visible,
        back_culling,
        use_vertex_diffuse_color,
        use_vertex_specular_color,
        not_one_diffuse_alpha,
        shape,
        uv_set_num,
        vertices: Vec::new(),
        uvs: Vec::new(),
        triangle_lists,
        faces: Vec::new(),
    };
    if vertex_num > 0 {
        let data = &mut file.cursor(to_usize(vertex_data))?;
        let (NormalNum::Recorded(normal_num) | NormalNum::NotRecorded(normal_num)) =
            normal_nums[frame];
        let nums = [frames[frame].positions.len(), normal_num];
        read_mesh_vertices(data, nums, &mut mesh, vertex_flag, vertex_num)?;
    }
    Ok(mesh)
}

/// 種類に応じた大きさの、頂点の番号を読む。
fn read_vertex_indices(
    data: &mut Cursor,
    index_type: u32,
    count: usize,
) -> Result<Option<Vec<u32>>> {
    Ok(match index_type {
        mesh_vertex_flag::INDEX_NONE => None,
        mesh_vertex_flag::INDEX_U8 => Some(try_collect(
            data.array(count)?.map(|[byte]| Ok(byte.into())),
        )?),
        mesh_vertex_flag::INDEX_U16 => Some(try_collect(
            data.array(count)?
                .map(|bytes| Ok(u16::from_le_bytes(bytes).into())),
        )?),
        _ => Some(try_collect(
            data.array(count)?
                .map(|bytes| Ok(u32::from_le_bytes(bytes))),
        )?),
    })
}

/// `position_num`と`normal_num`は、フレームの位置と法線の個数。
fn read_mesh_vertices(
    data: &mut Cursor,
    [position_num, normal_num]: [usize; 2],
    mesh: &mut Mesh,
    vertex_flag: u32,
    vertex_num: usize,
) -> Result<()> {
    let colors = |bytes: [u8; 8]| {
        let [diffuse, specular] = [0, 4].map(|start| {
            to_color([
                bytes[start],
                bytes[start + 1],
                bytes[start + 2],
                bytes[start + 3],
            ])
        });
        (diffuse, specular)
    };
    let is_common_color = vertex_flag & mesh_vertex_flag::COMMON_COLOR != 0;
    let common_color = if is_common_color {
        data.array(1)?.next().map(colors)
    } else {
        None
    };
    let positions =
        read_vertex_indices(data, vertex_flag & mesh_vertex_flag::INDEX_MASK, vertex_num)?.ok_or(
            ModelError::corrupted("メッシュの頂点に位置の番号がありません"),
        )?;
    let normal_type =
        vertex_flag >> mesh_vertex_flag::NORMAL_INDEX_SHIFT & mesh_vertex_flag::INDEX_MASK;
    let normals = read_vertex_indices(data, normal_type, vertex_num)?;
    let vertex_colors = match common_color {
        Some(_) => None,
        None => Some(data.array(vertex_num)?),
    };
    // 全ての頂点に共通の色か、頂点ごとの色。
    let mut vertex_colors = common_color
        .into_iter()
        .cycle()
        .chain(vertex_colors.into_iter().flatten().map(colors));
    let uv_num = vertex_num
        .checked_mul(mesh.uv_set_num)
        .ok_or(ModelError::corrupted(
            "テクスチャ座標の個数が、データの大きさに合いません",
        ))?;
    mesh.uvs = if vertex_flag & mesh_vertex_flag::UV_U16 != 0 {
        try_collect(
            data.array::<4>(uv_num)?
                .map(|bytes| Ok(to_u16s::<2>(&bytes).map(|value| f32::from(value) / 65535.0))),
        )?
    } else {
        try_collect(data.array::<8>(uv_num)?.map(|bytes| Ok(to_floats(&bytes))))?
    };
    // 1ビットずつ、輪郭線を描かない頂点を表す。記録がなければ、どの頂点にも描かない。
    let non_outline = if vertex_flag & mesh_vertex_flag::NON_TOON_OUTLINE != 0 {
        Some(data.take(vertex_num.div_ceil(8))?)
    } else {
        None
    };

    let vertices = positions.into_iter().enumerate().map(|(index, position)| {
        // 番号がなければ、最初の法線を使う。
        let normal = normals.as_ref().map_or(0, |normals| normals[index]);
        element(position, position_num, "頂点の位置がありません")?;
        element(normal, normal_num, "頂点の法線がありません")?;
        // 色は頂点の数だけあるので、必ず得られる。
        let (diffuse, specular) = vertex_colors.next().unwrap_or_default();
        let has_outline = non_outline.is_some_and(|bits| bits[index / 8] >> (index % 8) & 1 == 0);
        Ok(MeshVertex {
            position,
            normal,
            diffuse,
            specular,
            toon_outline_scale: if has_outline { 1.0 } else { 0.0 },
        })
    });
    mesh.vertices = try_collect(vertices)?;
    Ok(())
}

fn read_triangle_list(
    file: &File,
    lists: &Lists,
    frames: &[Frame],
    meshes: &[Mesh],
    cursor: &mut Cursor,
) -> Result<TriangleList> {
    const INVALID_MESH: &str = "トライアングルリストのメッシュが不正です";
    cursor.skip(12)?;
    let mesh_index = file
        .index_of(
            cursor.u32()?,
            &lists.meshes,
            UNNAMED_INDEX_OFFSET,
            INVALID_MESH,
        )?
        .ok_or(ModelError::corrupted(INVALID_MESH))?;
    let mesh = &meshes[mesh_index];
    let frame = &frames[mesh.frame];
    let type_code = cursor.u16()?;
    let flag = cursor.u16()?;
    let vertex_num = usize::from(cursor.u16()?);
    let index_num = usize::from(cursor.u16()?);
    if !index_num.is_multiple_of(3) {
        return Err(ModelError::corrupted(
            "面の頂点の個数が3の倍数ではありません",
        ));
    }
    let data = &mut file.cursor(to_usize(cursor.u32()?))?;

    let vertex_type = match type_code {
        vertex_type::NORMAL => VertexType::Normal,
        vertex_type::SKIN_4BONE => VertexType::Skin4Bone {
            bones: read_list_bones(data, frame)?,
        },
        vertex_type::SKIN_8BONE => VertexType::Skin8Bone {
            bones: read_list_bones(data, frame)?,
        },
        vertex_type::SKIN_FREEBONE => VertexType::SkinFreeBone {
            max_bone_num: read_wide(data)?.into(),
        },
        _ => return Err(ModelError::corrupted("頂点の種類の番号が不正です")),
    };
    let mesh_vertices: Vec<u32> = match flag & triangle_list_flag::INDEX_MASK {
        triangle_list_flag::INDEX_U8 => data.array(vertex_num)?.map(|[byte]| byte.into()).collect(),
        triangle_list_flag::INDEX_U16 => data
            .array(vertex_num)?
            .map(|bytes| u16::from_le_bytes(bytes).into())
            .collect(),
        triangle_list_flag::INDEX_U32 => data.array(vertex_num)?.map(u32::from_le_bytes).collect(),
        _ => return Err(ModelError::corrupted("頂点の番号の種類が不正です")),
    };
    let indices: Vec<u16> = match flag >> triangle_list_flag::VERTEX_INDEX_SHIFT
        & triangle_list_flag::INDEX_MASK
    {
        triangle_list_flag::INDEX_U8 => data.array(index_num)?.map(|[byte]| byte.into()).collect(),
        triangle_list_flag::INDEX_U16 => data.array(index_num)?.map(u16::from_le_bytes).collect(),
        _ => return Err(ModelError::corrupted("頂点の番号の種類が不正です")),
    };
    for &vertex in &mesh_vertices {
        element(
            vertex,
            mesh.vertices.len(),
            "トライアングルリストの頂点がありません",
        )?;
    }
    if indices
        .iter()
        .any(|&index| usize::from(index) >= mesh_vertices.len())
    {
        return Err(ModelError::corrupted("面の頂点がありません"));
    }
    let list = TriangleList {
        mesh: mesh_index,
        vertex_type,
        mesh_vertices,
        indices,
    };
    check_list_bones(&list, mesh, frame)?;
    Ok(list)
}

fn read_list_bones(data: &mut Cursor, frame: &Frame) -> Result<Vec<usize>> {
    let num = usize::from(read_wide(data)?);
    if num > USE_BONE_MAX_NUM {
        return Err(ModelError::corrupted(
            "トライアングルリストのボーンが多すぎます",
        ));
    }
    data.array(num)?
        .map(|bytes| {
            element(
                u16::from_le_bytes(bytes).into(),
                frame.use_skin_bones.len(),
                "トライアングルリストのボーンがありません",
            )
        })
        .collect()
}

/// 頂点が使うボーンが、トライアングルリストのボーンに含まれるかを確かめる。
fn check_list_bones(list: &TriangleList, mesh: &Mesh, frame: &Frame) -> Result<()> {
    let (bones, max_num) = match &list.vertex_type {
        VertexType::Skin4Bone { bones } => (bones, 4),
        VertexType::Skin8Bone { bones } => (bones, 8),
        VertexType::Normal | VertexType::SkinFreeBone { .. } => return Ok(()),
    };
    let has_all = list.mesh_vertices.iter().all(|&vertex| {
        let vertex = &mesh.vertices[to_usize(vertex)];
        frame
            .weights(&frame.positions[to_usize(vertex.position)])
            .iter()
            .take(max_num)
            .all(|weight| bones.contains(&weight.bone))
    });
    has_all.then_some(()).ok_or(ModelError::corrupted(
        "頂点が使うボーンが、トライアングルリストにありません",
    ))
}

/// トライアングルリストの順に、メッシュの面を作る。
fn make_faces(lists: &[TriangleList]) -> Result<Vec<MeshFace>> {
    let mut faces = Vec::new();
    let face_num = lists.iter().map(|list| list.indices.len() / 3).sum();
    faces
        .try_reserve_exact(face_num)
        .map_err(|_| ModelError::OutOfMemory)?;
    for (index, list) in lists.iter().enumerate() {
        let (chunks, _) = list.indices.as_chunks::<3>();
        faces.extend(chunks.iter().map(|face| MeshFace {
            triangle_list: index,
            vertices: face.map(|vertex| list.mesh_vertices[usize::from(vertex)]),
        }));
    }
    Ok(faces)
}

/// シェイプの情報の位置。
struct ShapeSections {
    shapes: Section,
    meshes: Section,
    vertex_unit_size: usize,
}

impl ShapeSections {
    fn read(file: &File, offset: u32) -> Result<Self> {
        let cursor = &mut file.record(to_usize(offset), SHAPE_HEADER_SIZE)?;
        cursor.skip(8)?;
        let shapes = Section::read(cursor)?;
        let meshes = Section::read(cursor)?;
        cursor.skip(20)?;
        Ok(Self {
            shapes,
            meshes,
            vertex_unit_size: cursor.count()?,
        })
    }
}

fn read_shapes(
    file: &File,
    strings: &Strings,
    lists: &Lists,
    sections: &ShapeSections,
    meshes: &[Mesh],
) -> Result<Vec<Shape>> {
    const INVALID_MESH: &str = "シェイプのメッシュが不正です";
    let shape_mesh_list = sections.meshes.list(file, SHAPE_MESH_SIZE)?;
    let mut shape_meshes = shape_mesh_list.read(file, SHAPE_MESH_SIZE, |_, cursor| {
        cursor.skip(12)?;
        let mesh = file
            .index_of(
                cursor.u32()?,
                &lists.meshes,
                UNNAMED_INDEX_OFFSET,
                INVALID_MESH,
            )?
            .ok_or(ModelError::corrupted(INVALID_MESH))?;
        if cursor.u16()? != 0 {
            return Err(ModelError::Unsupported {
                reason: "圧縮されたシェイプの頂点",
            });
        }
        cursor.skip(2)?;
        let num = cursor.count()?;
        let vertices = file
            .array(
                cursor.u32()?,
                num,
                SHAPE_VERTEX_SIZE,
                sections.vertex_unit_size,
            )?
            .read(file, SHAPE_VERTEX_SIZE, |_, cursor| {
                let vertex = cursor.u32()?;
                element(
                    vertex,
                    meshes[mesh].vertices.len(),
                    "シェイプで動かす頂点がありません",
                )?;
                Ok(ShapeVertex {
                    vertex,
                    position: cursor.vector()?,
                    normal: cursor.vector()?,
                })
            })?;
        Ok(Some(ShapeMesh { mesh, vertices }))
    })?;

    let shapes = lists.shapes.read(file, SHAPE_SIZE, |_, cursor| {
        cursor.skip(8)?;
        let name = strings.read(cursor.u32()?)?;
        cursor.skip(4)?;
        const INVALID_FRAME: &str = "シェイプのフレームが不正です";
        let frame = file
            .index_of(
                cursor.u32()?,
                &lists.frames,
                NAMED_INDEX_OFFSET,
                INVALID_FRAME,
            )?
            .ok_or(ModelError::corrupted(INVALID_FRAME))?;
        let num = cursor.count()?;
        let range = file.range_of(
            cursor.u32()?,
            num,
            &shape_mesh_list,
            UNNAMED_INDEX_OFFSET,
            INVALID_MESH,
        )?;
        let meshes = shape_meshes[range]
            .iter_mut()
            // 2つのシェイプが同じメッシュの情報を指すと、2回目は取り出せない。
            .map(Option::take)
            .collect::<Option<Vec<_>>>()
            .filter(|shape_meshes| {
                shape_meshes
                    .iter()
                    .all(|shape_mesh| meshes[shape_mesh.mesh].frame == frame)
            })
            .ok_or(ModelError::corrupted(INVALID_MESH))?;
        Ok(Shape {
            name,
            frame,
            meshes,
        })
    })?;
    if shape_meshes.iter().any(Option::is_some) {
        return Err(ModelError::corrupted(
            "どのシェイプにも属さないメッシュの情報があります",
        ));
    }
    Ok(shapes)
}

/// 要素の個数、間隔、先頭の位置。
#[derive(Clone, Copy)]
struct Table {
    count: usize,
    stride: usize,
    first: u32,
}

impl Table {
    fn read(cursor: &mut Cursor) -> Result<Self> {
        Ok(Self {
            count: cursor.count()?,
            stride: cursor.count()?,
            first: cursor.u32()?,
        })
    }

    fn list(self, file: &File, size: usize) -> Result<List> {
        file.array(self.first, self.count, size, self.stride)
    }
}

fn read_anim_sets(
    file: &File,
    strings: &Strings,
    frames: &[Frame],
    sets: Section,
    anims: Table,
    key_sets: Table,
) -> Result<Vec<AnimSet>> {
    const REASON: &str = "アニメーションの対応が一致しません";
    let set_list = sets.list(file, ANIM_SET_SIZE)?;
    let anim_list = anims.list(file, ANIM_SIZE)?;
    let key_set_list = key_sets.list(file, ANIM_KEY_SET_SIZE)?;

    let mut owners = Vec::with_capacity(anim_list.len());
    let anims = anim_list.read(file, ANIM_SIZE, |_, cursor| {
        cursor.skip(4)?;
        let set = file
            .index_of(cursor.u32()?, &set_list, NAMED_INDEX_OFFSET, REASON)?
            .ok_or(ModelError::corrupted(REASON))?;
        owners.push(set);
        let frame = element(
            cursor.u32()?,
            frames.len(),
            "アニメーションのフレームがありません",
        )?;
        let max_time = cursor.f32()?;
        let rotate_order = cursor.code(rotate_order, INVALID_ROTATE_ORDER)?;
        let num = cursor.count()?;
        let range = key_set_list.range(
            key_set_list.position(cursor.u32()?),
            num,
            "アニメーションのキーが不正です",
        )?;
        let key_sets = range
            .map(|index| {
                let offset = key_set_list.offset(index);
                read_key_set(file, &frames[frame], offset)
            })
            .collect::<Result<_>>()?;
        Ok(Anim {
            frame,
            max_time,
            rotate_order,
            key_sets,
        })
    })?;

    let mut ranges = Vec::with_capacity(set_list.len());
    let mut sets = set_list.read(file, ANIM_SET_SIZE, |_, cursor| {
        cursor.skip(8)?;
        let name = strings.read(cursor.u32()?)?;
        cursor.skip(4)?;
        let max_time = cursor.f32()?;
        let num = cursor.count()?;
        // アニメーションの番号は、構造体の先頭にある。
        ranges.push(file.range_of(cursor.u32()?, num, &anim_list, 0, REASON)?);
        cursor.skip(16)?;
        let flag = cursor.u32()?;
        Ok(AnimSet {
            name,
            max_time,
            is_add: flag & anim_set_flag::ADD != 0,
            is_matrix_linear_blend: flag & anim_set_flag::MATRIX_LINEAR_BLEND != 0,
            is_loop: flag & anim_set_flag::LOOP != 0,
            anims: Vec::new(),
        })
    })?;
    check_partition(ranges.iter(), owners.iter().copied(), REASON)?;
    // 範囲が全体を過不足なく分けることは、上で確かめた。
    for (anim, owner) in anims.into_iter().zip(owners) {
        sets[owner].anims.push(anim);
    }
    Ok(sets)
}

fn read_key_set(file: &File, frame: &Frame, offset: usize) -> Result<AnimKeySet> {
    let cursor = &mut file.record(offset, ANIM_KEY_SET_SIZE)?;
    let key_type = cursor.u8()?;
    let data_type = cursor.u8()?;
    let flag = cursor.u16()?;
    let data = &mut file.cursor(to_usize(cursor.u32()?))?;
    let has = |bit| flag & bit != 0;

    let target = match data_type {
        0 => AnimTarget::Rotate,
        1 => AnimTarget::RotateX,
        2 => AnimTarget::RotateY,
        3 => AnimTarget::RotateZ,
        5 => AnimTarget::Scale,
        6 => AnimTarget::ScaleX,
        7 => AnimTarget::ScaleY,
        8 => AnimTarget::ScaleZ,
        10 => AnimTarget::Translate,
        11 => AnimTarget::TranslateX,
        12 => AnimTarget::TranslateY,
        13 => AnimTarget::TranslateZ,
        15 => AnimTarget::Matrix,
        18 => AnimTarget::Shape(element(
            read_wide(data)?.into(),
            frame.shapes.len(),
            "アニメーションのシェイプがありません",
        )?),
        20 => AnimTarget::Other,
        17 => {
            return Err(ModelError::Unsupported {
                reason: "3行3列の行列のアニメーション",
            });
        }
        _ => {
            return Err(ModelError::corrupted(
                "アニメーションの対象の番号が不正です",
            ));
        }
    };

    let mut num = 1;
    let mut times = AnimTimes::Unit {
        start: 0.0,
        unit: 1.0,
    };
    if !has(key_set_flag::KEY_ONE) {
        num = if has(key_set_flag::KEY_NUM_U8) {
            read_byte(data)?.into()
        } else if has(key_set_flag::KEY_NUM_U16) {
            read_wide(data)?.into()
        } else {
            to_usize(u32::from_le_bytes(read_array(data)?))
        };
        times = read_times(data, flag, num)?;
    }

    const UNSUPPORTED: ModelError = ModelError::Unsupported {
        reason: "この種類のアニメーションのキー",
    };
    let keys = if has(key_set_flag::KEY_BIT16) {
        // 読む数を決めるため、値を読む前に種類を確かめる。
        let element_num = match key_type {
            key_type::LINEAR => 1,
            key_type::VECTOR => 3,
            key_type::QUATERNION_X | key_type::QUATERNION_VMD => 4,
            _ => return Err(UNSUPPORTED),
        };
        let scale = KeyScale::read(data, flag)?;
        if element_num == 4 && !matches!(scale, KeyScale::Unit { .. }) {
            return Err(ModelError::corrupted(
                "クォータニオンのキーが、角度として記録されています",
            ));
        }
        let value_num = num.checked_mul(element_num).ok_or(TOO_MANY_KEYS)?;
        let values = data
            .array(value_num)?
            .map(|bytes| scale.decode(u16::from_le_bytes(bytes)));
        make_keys(key_type, &values.collect::<Vec<_>>())
    } else {
        let element_num = match key_type {
            key_type::LINEAR => 1,
            key_type::VECTOR => 3,
            key_type::QUATERNION_X | key_type::QUATERNION_VMD => 4,
            key_type::MATRIX4X4C => 12,
            _ => return Err(UNSUPPORTED),
        };
        let value_num = num.checked_mul(element_num).ok_or(TOO_MANY_KEYS)?;
        let values = data.array(value_num)?.map(f32::from_le_bytes);
        make_keys(key_type, &values.collect::<Vec<_>>())
    };
    Ok(AnimKeySet {
        target,
        times,
        keys,
    })
}

const TOO_MANY_KEYS: ModelError = ModelError::corrupted("キーの個数が、データの大きさに合いません");

fn read_array<const N: usize>(data: &mut Cursor) -> Result<[u8; N]> {
    let bytes = data.take(N)?;
    Ok(std::array::from_fn(|index| bytes[index]))
}

/// 値を並べたものを、種類に応じたキーにする。
fn make_keys(key_type: u8, values: &[f32]) -> AnimKeys {
    let quaternions = || {
        let (keys, _) = values.as_chunks();
        keys.iter()
            .map(|&[x, y, z, w]| Quaternion::new(x, y, z, w))
            .collect()
    };
    match key_type {
        key_type::VECTOR => {
            let (keys, _) = values.as_chunks();
            AnimKeys::Vector(keys.iter().copied().map(to_vector).collect())
        }
        key_type::QUATERNION_X => AnimKeys::QuaternionX(quaternions()),
        key_type::QUATERNION_VMD => AnimKeys::QuaternionVmd(quaternions()),
        key_type::MATRIX4X4C => {
            let (keys, _) = values.as_chunks();
            AnimKeys::Matrix4x4(keys.iter().copied().map(to_key_matrix).collect())
        }
        _ => AnimKeys::Linear(values.to_vec()),
    }
}

fn read_times(data: &mut Cursor, flag: u16, num: usize) -> Result<AnimTimes> {
    let has = |bit| flag & bit != 0;
    let float = |data: &mut Cursor| Ok(f32::from_le_bytes(read_array(data)?));
    if has(key_set_flag::TIME_UNIT) {
        let start = if has(key_set_flag::TIME_START_U16) {
            read_wide(data)?.into()
        } else if has(key_set_flag::TIME_START_ZERO) {
            0.0
        } else {
            float(data)?
        };
        let unit = if has(key_set_flag::TIME_UNIT_U16) {
            read_wide(data)?.into()
        } else {
            float(data)?
        };
        return Ok(AnimTimes::Unit { start, unit });
    }
    let times = if has(key_set_flag::TIME_BIT16) {
        let scale = KeyScale::read_unit(data)?;
        data.array(num)?
            .map(|bytes| scale.decode(u16::from_le_bytes(bytes)))
            .collect()
    } else {
        data.array(num)?.map(f32::from_le_bytes).collect()
    };
    Ok(AnimTimes::Keys(times))
}

/// 16ビットの整数を、元の値に戻す方法。
#[derive(Clone, Copy)]
enum KeyScale {
    /// 最小値と刻みの幅。
    Unit { min: f32, unit: f32 },
    /// -πからπまで。
    MinusPiToPi,
    /// 0から2πまで。
    ZeroToTwoPi,
}

impl KeyScale {
    fn read(data: &mut Cursor, flag: u16) -> Result<Self> {
        if flag & key_set_flag::KEY_MINUS_PI_TO_PI != 0 {
            Ok(Self::MinusPiToPi)
        } else if flag & key_set_flag::KEY_ZERO_TO_TWO_PI != 0 {
            Ok(Self::ZeroToTwoPi)
        } else {
            Self::read_unit(data)
        }
    }

    fn read_unit(data: &mut Cursor) -> Result<Self> {
        let [min, unit] = read_array(data)?;
        Ok(Self::Unit {
            min: decode_min(min).ok_or(ModelError::corrupted("キーの最小値が不正です"))?,
            unit: decode_unit(unit),
        })
    }

    fn decode(self, value: u16) -> f32 {
        let value = f32::from(value);
        match self {
            Self::Unit { min, unit } => value * unit + min,
            Self::MinusPiToPi => value * std::f32::consts::TAU / 65535.0 - std::f32::consts::PI,
            Self::ZeroToTwoPi => value * std::f32::consts::TAU / 65535.0,
        }
    }
}

fn read_physics(file: &File, strings: &Strings, lists: &Lists, offset: u32) -> Result<Physics> {
    let cursor = &mut file.record(to_usize(offset), PHYSICS_HEADER_SIZE)?;
    let world_gravity = cursor.f32()?;
    let body_list = Section::read(cursor)?.list(file, RIGID_BODY_SIZE)?;
    let joint_list = Section::read(cursor)?.list(file, JOINT_SIZE)?;
    let rigid_bodies = body_list.read(file, RIGID_BODY_SIZE, |_, cursor| {
        cursor.skip(8)?;
        let name = strings.read(cursor.u32()?)?;
        cursor.skip(4)?;
        Ok(RigidBody {
            name,
            target_frame: file.index_of(
                cursor.u32()?,
                &lists.frames,
                NAMED_INDEX_OFFSET,
                "剛体のフレームが不正です",
            )?,
            group_index: cursor.i32()?,
            group_target: cursor.u32()?,
            shape: cursor.code(RigidBodyShape::from_code, "剛体の形の番号が不正です")?,
            size: cursor.vector()?,
            position: cursor.vector()?,
            rotation: cursor.vector()?,
            weight: cursor.f32()?,
            position_damping: cursor.f32()?,
            rotation_damping: cursor.f32()?,
            recoil: cursor.f32()?,
            friction: cursor.f32()?,
            body_type: cursor.code(RigidBodyType::from_code, "剛体の動かし方の番号が不正です")?,
            no_copy_to_bone: cursor.flag()?,
        })
    })?;
    let joints = joint_list.read(file, JOINT_SIZE, |_, cursor| {
        cursor.skip(8)?;
        let name = strings.read(cursor.u32()?)?;
        cursor.skip(4)?;
        let body = |cursor: &mut Cursor| {
            file.index_of(
                cursor.u32()?,
                &body_list,
                NAMED_INDEX_OFFSET,
                "ジョイントの剛体が不正です",
            )
        };
        Ok(Joint {
            name,
            rigid_body_a: body(cursor)?,
            rigid_body_b: body(cursor)?,
            position: cursor.vector()?,
            rotation: cursor.vector()?,
            constrain_position: [cursor.vector()?, cursor.vector()?],
            constrain_rotation: [cursor.vector()?, cursor.vector()?],
            spring_position: cursor.vector()?,
            spring_rotation: cursor.vector()?,
        })
    })?;
    Ok(Physics {
        world_gravity,
        rigid_bodies,
        joints,
    })
}
