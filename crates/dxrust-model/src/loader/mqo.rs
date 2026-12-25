//! MQOファイル。Metasequoiaの、テキスト形式のモデル。

mod archive;
mod text;

use std::array;

use dxrust_core::{
    CharCodeFormat,
    ColorF,
    math::{MatrixD, RotationOrder, Vector, VectorD},
};

pub use self::archive::ZIP_MAGIC;
use self::text::Reader;
use super::{
    Result,
    budget::{Budget, MESH_COST},
    textures::{TextureUse, Textures},
};
use crate::{
    LayerBlendType,
    LoadModelOptions,
    Material,
    MaterialLayer,
    ModelData,
    ModelError,
    SourceCorner,
    SourceFace,
    SourceFrame,
    SourceMesh,
    SourceModel,
    SourcePosition,
    mv1::reader::decode_lossy,
};

pub const MAGIC: &[u8] = b"Metasequoia Document";

/// 鏡の面の上にあるとみなす座標の、頂点の座標と平行移動の大きさから求めた合計に対する割合。
///
/// 32ビットの小数で書かれた頂点を、オブジェクトの座標に直すときの誤差を見込む。
const MIRROR_TOLERANCE: f64 = 1e-6;

/// `visible`の、表示することを表す値。
const VISIBLE: i64 = 15;

/// MQOファイルか、それを圧縮したMQOZファイルの内容を読み込みます。`name`はモデルの名前です。
///
/// 曲面と回転体の指定は使わず、元になる面をそのまま読みます。
///
/// ```
/// use dxrust_model::{LoadModelOptions, load_mqo};
///
/// let file = br#"Metasequoia Document
/// Format Text Ver 1.0
/// Object "Body" {
///   vertex 3 {
///     0 0 0
///     0 1 0
///     1 0 0
///   }
///   face 1 {
///     3 V(0 1 2)
///   }
/// }
/// Eof"#;
/// let model = load_mqo(file, "triangle", &LoadModelOptions::default())?;
/// assert_eq!(model.frames()[0].name, "Body");
/// assert_eq!(model.mesh_triangle_num(0), 1);
/// # Ok::<_, dxrust_model::ModelError>(())
/// ```
///
/// # Errors
///
/// - MQOファイルでも、MQOファイルの入ったZIPファイルでもないとき: [`ModelError::UnknownFormat`]
/// - テキスト形式でないときと、頂点がバイナリ形式のとき: [`ModelError::Unsupported`]
/// - データが壊れているとき: [`ModelError::Corrupted`]
/// - 展開した内容が大きすぎるときと、圧縮や鏡面で面などが増えすぎるとき: [`ModelError::TooLarge`]
pub fn load_mqo(file_image: &[u8], name: &str, options: &LoadModelOptions) -> Result<ModelData> {
    let extracted;
    let (text, char_code_format) = if file_image.starts_with(ZIP_MAGIC) {
        extracted = archive::extract_mqo(file_image)?;
        (&*extracted, CharCodeFormat::Utf8)
    } else {
        (file_image, CharCodeFormat::ShiftJis)
    };
    // 圧縮したファイルでも、展開した後ではなく、元のファイルの大きさで数える。
    let mut budget = Budget::new(file_image.len());
    let document = Document::parse(text, char_code_format, &mut budget)?;
    let mut builder = Builder::new(&document, budget)?;
    for &object in &document.objects {
        let object = Object::parse(object, &mut builder.budget)?;
        builder.add_object(object)?;
    }
    builder.finish(name)?.build(options)
}

/// MQOファイルの、使う部分。
struct Document<'a> {
    char_code_format: CharCodeFormat,
    materials: Vec<SourceMaterial<'a>>,
    /// オブジェクトの、名前から後の部分。
    objects: Vec<Reader<'a>>,
}

impl<'a> Document<'a> {
    /// `char_code_format`は、ファイルに指定がないときの文字コード。
    fn parse(
        text: &'a [u8],
        char_code_format: CharCodeFormat,
        budget: &mut Budget,
    ) -> Result<Self> {
        let mut reader = Reader::new(text.strip_prefix(MAGIC).ok_or(ModelError::UnknownFormat)?);
        if reader.keyword() != Some(b"Format") || reader.keyword() != Some(b"Text") {
            return Err(ModelError::Unsupported {
                reason: "テキスト形式でないMQOファイル",
            });
        }
        reader.skip_line();
        let mut document = Self {
            char_code_format,
            materials: Vec::new(),
            objects: Vec::new(),
        };
        let mut has_materials = false;
        while reader.peek().is_some() {
            match reader.chunk_name().as_deref() {
                Some(b"codepage") => {
                    let is_utf8 = reader.chunk_name().as_deref() == Some(b"utf8");
                    document.char_code_format = if is_utf8 {
                        CharCodeFormat::Utf8
                    } else {
                        code_page_format(reader.integer()?)
                    };
                }
                // 材質は1つのファイルに1組だけなので、2組目からは使わない。
                Some(b"material") if !has_materials => {
                    document.materials = parse_materials(&mut reader, budget)?;
                    has_materials = true;
                }
                Some(b"object") => {
                    budget.charge(MESH_COST)?;
                    document.objects.push(reader);
                    reader.string()?;
                    reader.skip_value()?;
                }
                Some(b"eof") => break,
                Some(_) => {}
                // 使わない項目の値。
                None => reader.skip_value()?,
            }
        }
        Ok(document)
    }
}

/// Windowsのコードページの番号に当たる文字コード。対応しない番号では、ASCIIの範囲の文字だけを読む。
const fn code_page_format(code_page: i64) -> CharCodeFormat {
    match code_page {
        932 => CharCodeFormat::ShiftJis,
        936 => CharCodeFormat::Gb2312,
        949 => CharCodeFormat::Uhc,
        950 => CharCodeFormat::Big5,
        1252 => CharCodeFormat::Windows1252,
        65001 => CharCodeFormat::Utf8,
        _ => CharCodeFormat::Ascii,
    }
}

fn check_num(num: i64, actual: usize) -> Result<()> {
    if usize::try_from(num) == Ok(actual) {
        Ok(())
    } else {
        Err(ModelError::corrupted(
            "材質、頂点、面のどれかの個数が、記録された個数と違います",
        ))
    }
}

/// ファイルに書かれた材質。
struct SourceMaterial<'a> {
    name: &'a [u8],
    double_sided: bool,
    color: [f32; 4],
    diffuse: f32,
    ambient: f32,
    emissive: f32,
    specular: f32,
    power: f32,
    texture: Option<&'a [u8]>,
    alpha_texture: Option<&'a [u8]>,
    bump_texture: Option<&'a [u8]>,
}

impl SourceMaterial<'_> {
    /// 名前と画像を除いて、材質を作る。
    fn to_material(&self) -> Material {
        let [r, g, b, a] = self.color;
        let gray = |value| ColorF::new(value, value, value, 0.0);
        let scaled = |scale, alpha| ColorF::new(r * scale, g * scale, b * scale, alpha);
        Material {
            diffuse: scaled(self.diffuse, a),
            ambient: gray(self.ambient),
            emissive: scaled(self.emissive, 0.0),
            specular: gray(self.specular),
            power: self.power * 4.0,
            ..Default::default()
        }
    }
}

fn parse_materials<'a>(
    reader: &mut Reader<'a>,
    budget: &mut Budget,
) -> Result<Vec<SourceMaterial<'a>>> {
    let num = reader.integer()?;
    reader.bracket(b'{')?;
    let mut materials = Vec::new();
    while !reader.skip(b'}') {
        budget.charge(MESH_COST)?;
        materials.push(parse_material(reader)?);
    }
    check_num(num, materials.len())?;
    Ok(materials)
}

fn parse_material<'a>(reader: &mut Reader<'a>) -> Result<SourceMaterial<'a>> {
    let mut material = SourceMaterial {
        name: reader.string()?,
        double_sided: false,
        color: [1.0; 4],
        diffuse: 1.0,
        ambient: 0.0,
        emissive: 0.0,
        specular: 0.0,
        power: 0.0,
        texture: None,
        alpha_texture: None,
        bump_texture: None,
    };
    while let Some(key) = reader.keyword() {
        let mut values = *reader;
        // 値の後に余分な値があっても、次の項目から読めるようにする。
        if reader.peek() == Some(b'(') {
            reader.skip_value()?;
        }
        let path = |mut values: Reader<'a>| {
            values.bracket(b'(')?;
            Ok::<_, ModelError>(Some(values.string()?).filter(|path| !path.is_empty()))
        };
        match key {
            b"tex" => material.texture = path(values)?,
            b"aplane" => material.alpha_texture = path(values)?,
            b"bump" => material.bump_texture = path(values)?,
            b"dbls" => {
                values.bracket(b'(')?;
                material.double_sided = values.integer()? != 0;
            }
            b"col" => {
                values.bracket(b'(')?;
                material.color = values.floats()?;
            }
            b"dif" | b"amb" | b"emi" | b"spc" | b"power" => {
                values.bracket(b'(')?;
                let value = match key {
                    b"dif" => &mut material.diffuse,
                    b"amb" => &mut material.ambient,
                    b"emi" => &mut material.emissive,
                    b"spc" => &mut material.specular,
                    _ => &mut material.power,
                };
                *value = values.float()?;
            }
            _ => {}
        }
    }
    Ok(material)
}

/// ファイルに書かれたオブジェクト。
struct Object<'a> {
    name: &'a [u8],
    depth: i64,
    is_visible: bool,
    is_flat: bool,
    /// 面の間を滑らかにする角度の上限。単位は度。
    facet: Option<f32>,
    scale: [f32; 3],
    /// Y軸、X軸、Z軸の回転の角度。単位は度。
    rotation: [f32; 3],
    translation: [f32; 3],
    mirror: i64,
    mirror_axis: i64,
    vertices: Vec<[f32; 3]>,
    faces: Faces,
}

impl<'a> Object<'a> {
    /// 名前から後を読む。
    fn parse(mut reader: Reader<'a>, budget: &mut Budget) -> Result<Self> {
        let reader = &mut reader;
        let mut object = Self {
            name: reader.string()?,
            depth: 0,
            is_visible: true,
            is_flat: false,
            facet: None,
            scale: [1.0; 3],
            rotation: [0.0; 3],
            translation: [0.0; 3],
            mirror: 0,
            mirror_axis: 0,
            vertices: Vec::new(),
            faces: Faces::default(),
        };
        reader.bracket(b'{')?;
        while !reader.skip(b'}') {
            match reader.chunk_name().as_deref() {
                Some(b"depth") => object.depth = reader.integer()?,
                Some(b"visible") => object.is_visible = reader.integer()? == VISIBLE,
                Some(b"shading") => object.is_flat = reader.integer()? == 0,
                Some(b"facet") => object.facet = Some(reader.float()?),
                Some(b"scale") => object.scale = reader.floats()?,
                Some(b"rotation") => object.rotation = reader.floats()?,
                Some(b"translation") => object.translation = reader.floats()?,
                Some(b"mirror") => object.mirror = reader.integer()?,
                Some(b"mirror_axis") => object.mirror_axis = reader.integer()?,
                Some(b"vertex") => object.vertices = parse_vertices(reader, budget)?,
                Some(b"face") => object.faces = Faces::parse(reader, budget)?,
                Some(_) => {}
                // 使わない項目の値。
                None => reader.skip_value()?,
            }
        }
        Ok(object)
    }

    /// 親の座標への変換を持つフレームを作る。
    fn to_frame(&self) -> SourceFrame {
        let [x, y, z] = self.translation;
        let [heading, pitch, bank] = self.rotation.map(f32::to_radians);
        // 0では、頂点の座標をフレームの座標に直せない。
        let [scale_x, scale_y, scale_z] = self
            .scale
            .map(|scale| if scale == 0.0 { 1.0 } else { scale });
        SourceFrame {
            // ファイルの座標は、Z軸の正の向きが手前になる。
            translate: Vector::new(x, y, -z),
            rotate: Vector::new(-pitch, -heading, bank),
            scale: Vector::new(scale_x, scale_y, scale_z),
            visible: self.is_visible,
            auto_create_normal: true,
            smoothing_angle: match self.facet {
                _ if self.is_flat => 0.0,
                Some(facet) => facet.clamp(0.0, 180.0).to_radians(),
                None => SourceFrame::default().smoothing_angle,
            },
            ..Default::default()
        }
    }
}

fn parse_vertices(reader: &mut Reader<'_>, budget: &mut Budget) -> Result<Vec<[f32; 3]>> {
    let num = reader.integer()?;
    reader.bracket(b'{')?;
    let mut vertices = Vec::new();
    while !reader.skip(b'}') {
        budget.charge(1)?;
        vertices.push(reader.floats()?);
    }
    check_num(num, vertices.len())?;
    Ok(vertices)
}

/// ファイルに書かれた面。
#[derive(Default)]
struct Faces {
    faces: Vec<Face>,
    /// 全ての面の角を、順に並べたもの。
    corners: Vec<Corner>,
}

struct Face {
    corner_num: usize,
    /// 材質の番号。なければ`None`。
    material: Option<usize>,
    /// 角に色があるか。
    has_colors: bool,
}

#[derive(Clone, Copy)]
struct Corner {
    vertex: usize,
    uv: [f32; 2],
    /// 赤、緑、青、不透明度。
    color: [u8; 4],
}

/// 面を三角形に分けたときの、角の個数。
const fn triangle_corner_num(corner_num: usize) -> usize {
    3 * corner_num.saturating_sub(2)
}

impl Faces {
    fn parse(reader: &mut Reader<'_>, budget: &mut Budget) -> Result<Self> {
        let num = reader.integer()?;
        reader.bracket(b'{')?;
        let mut faces = Self::default();
        while !reader.skip(b'}') {
            budget.charge(1)?;
            faces.push(reader, budget)?;
        }
        check_num(num, faces.faces.len())?;
        Ok(faces)
    }

    /// 次の面を読む。
    fn push(&mut self, reader: &mut Reader<'_>, budget: &mut Budget) -> Result<()> {
        let corner_num = reader.integer()?;
        let start = self.corners.len();
        let mut face = Face {
            corner_num: 0,
            material: None,
            has_colors: false,
        };
        // 頂点の番号より先に、ほかの値が書かれていることもある。
        let mut uvs = None;
        let mut colors = None;
        while let Some(key) = reader.keyword() {
            let mut values = *reader;
            if reader.peek() == Some(b'(') {
                reader.skip_value()?;
            }
            match key {
                b"V" => {
                    values.bracket(b'(')?;
                    while !values.skip(b')') {
                        budget.charge(1)?;
                        let vertex = usize::try_from(values.integer()?).map_err(|_| NO_VERTEX)?;
                        self.corners.push(Corner {
                            vertex,
                            uv: [0.0; 2],
                            color: [0; 4],
                        });
                    }
                }
                b"M" => {
                    values.bracket(b'(')?;
                    // -1は、材質がないことを表す。
                    face.material = usize::try_from(values.integer()?).ok();
                }
                b"UV" => uvs = Some(values),
                b"COL" => colors = Some(values),
                _ => {}
            }
        }
        let corners = &mut self.corners[start..];
        face.corner_num = corners.len();
        if usize::try_from(corner_num) != Ok(corners.len()) {
            return Err(ModelError::corrupted(
                "面の角の個数が、記録された個数と違います",
            ));
        }
        budget.charge(triangle_corner_num(face.corner_num))?;
        if let Some(mut uvs) = uvs {
            uvs.bracket(b'(')?;
            for corner in &mut *corners {
                corner.uv = uvs.floats()?;
            }
            uvs.bracket(b')')?;
        }
        if let Some(mut colors) = colors {
            colors.bracket(b'(')?;
            for corner in &mut *corners {
                // 符号付きの32ビットの整数で書かれていることもある。
                corner.color = (colors.integer()? as u32).to_le_bytes();
            }
            colors.bracket(b')')?;
            face.has_colors = true;
        }
        self.faces.push(face);
        Ok(())
    }
}

const BAD_POSITION: ModelError =
    ModelError::corrupted("オブジェクトの変換か頂点の座標が、小さすぎるか大きすぎます");
const NO_VERTEX: ModelError = ModelError::corrupted("面の頂点がありません");

struct Parent {
    /// フレームの番号。
    frame: usize,
    /// モデルの座標への変換。
    matrix: MatrixD,
    /// 軸ごとの、最上位からの平行移動の大きさの合計。モデルの座標の単位で表す。
    ///
    /// 平行移動が打ち消し合っても、元の値にあった誤差は残るので、`matrix`からは分からない。
    translate_size: [f64; 3],
    /// 自分か親が、回転しているか。
    is_rotated: bool,
}

/// オブジェクトから、モデルを組み立てる。
struct Builder<'a> {
    document: &'a Document<'a>,
    model: SourceModel,
    budget: Budget,
    /// 親になれるフレーム。最上位から順に並べる。
    parents: Vec<Parent>,
    /// 材質ごとの、最後に使ったフレームの番号。最後の要素は、材質のない面のもの。
    material_users: Vec<Option<usize>>,
}

impl<'a> Builder<'a> {
    fn new(document: &'a Document<'a>, mut budget: Budget) -> Result<Self> {
        let mut materials = Vec::with_capacity(document.materials.len());
        for material in &document.materials {
            materials.push(Material {
                name: decode(material.name, document.char_code_format, &mut budget)?,
                ..material.to_material()
            });
        }
        Ok(Self {
            document,
            material_users: vec![None; materials.len() + 1],
            model: SourceModel {
                double_sided_materials: (document.materials.iter().enumerate())
                    .filter(|(_, material)| material.double_sided)
                    .map(|(index, _)| index)
                    .collect(),
                materials,
                ..Default::default()
            },
            budget,
            parents: Vec::new(),
        })
    }

    fn add_object(&mut self, object: Object<'_>) -> Result<()> {
        let depth = usize::try_from(object.depth)
            .ok()
            .filter(|&depth| depth <= self.parents.len())
            .ok_or(ModelError::corrupted("オブジェクトの親がありません"))?;
        self.parents.truncate(depth);
        let mut frame = object.to_frame();
        frame.name = decode(
            object.name,
            self.document.char_code_format,
            &mut self.budget,
        )?;
        let mut matrix = local_matrix(&frame);
        let mut translate_size = [matrix.m[3][0], matrix.m[3][1], matrix.m[3][2]].map(f64::abs);
        let mut is_rotated = object.rotation != [0.0; 3];
        if let Some(parent) = self.parents.last() {
            is_rotated |= parent.is_rotated;
            frame.parent = Some(parent.frame);
            let size = translate_size;
            translate_size = array::from_fn(|axis| {
                let turned = size
                    .iter()
                    .zip(&parent.matrix.m)
                    .map(|(size, row)| size * row[axis].abs());
                parent.translate_size[axis] + turned.sum::<f64>()
            });
            matrix = matrix * parent.matrix;
        }
        if !matrix
            .m
            .as_flattened()
            .iter()
            .all(|value| value.is_finite())
        {
            return Err(BAD_POSITION);
        }
        self.parents.push(Parent {
            frame: self.model.frames.len(),
            matrix,
            translate_size,
            is_rotated,
        });

        if let Some(mut mesh) = self.mesh(&object)? {
            // ファイルの頂点は、親や、このオブジェクトの変換を済ませた、モデルの座標で書かれている。
            let inverse = matrix.inverse().ok_or(BAD_POSITION)?;
            let error_ratios = error_ratios(&inverse, frame.scale, is_rotated);
            // 頂点ごとの、鏡の面から離れている軸。ほかの軸の向きに映しても、同じ位置とみなす。
            let mut movable = Vec::with_capacity(mesh.positions.len());
            for SourcePosition { position, .. } in &mut mesh.positions {
                let source = VectorD::from(*position);
                let local = source.transform(&inverse);
                *position = local.to_f32();
                if ![position.x, position.y, position.z]
                    .iter()
                    .all(|v| v.is_finite())
                {
                    return Err(BAD_POSITION);
                }
                let is_apart = |axis: usize, value: f64| {
                    // `value`は、平行移動を引いて、残りの逆の変換を掛けた値。
                    let terms = [source.x, source.y, source.z]
                        .into_iter()
                        .zip(translate_size)
                        .zip(&error_ratios)
                        .map(|((value, translate), row)| (value.abs() + translate) * row[axis]);
                    let tolerance = terms.sum::<f64>() * MIRROR_TOLERANCE;
                    u32::from(value.abs() > tolerance) << axis
                };
                movable.push(is_apart(0, local.x) | is_apart(1, local.y) | is_apart(2, local.z));
            }
            // 2は、左右をつないだ鏡面。つなぐ面は作らない。
            if matches!(object.mirror, 1 | 2) {
                self.mirror(&mut mesh, &movable, object.mirror_axis)?;
            }
            frame.meshes.push(mesh);
        }
        self.model.frames.push(frame);
        Ok(())
    }

    /// オブジェクトのメッシュを、頂点をモデルの座標にして作る。描く面がなければ`None`を返す。
    fn mesh(&mut self, object: &Object<'_>) -> Result<Option<SourceMesh>> {
        let Faces { faces, corners } = &object.faces;
        if corners
            .iter()
            .any(|corner| corner.vertex >= object.vertices.len())
        {
            return Err(NO_VERTEX);
        }
        let mut mesh = SourceMesh {
            positions: (object.vertices.iter())
                .map(|&[x, y, z]| Vector::new(x, y, -z).into())
                .collect(),
            uv_sets: vec![corners.iter().map(|corner| corner.uv).collect()],
            ..Default::default()
        };
        let has_colors = faces.iter().any(|face| face.has_colors);
        let no_material = self.document.materials.len();
        let frame = self.model.frames.len();
        let materials = &self.model.materials;
        let diffuse = |material: usize| {
            (materials.get(material))
                .map_or(ColorF::new(1.0, 1.0, 1.0, 1.0), |material| material.diffuse)
        };
        let mut start = 0;
        for face in faces {
            let material = match face.material {
                Some(material) if material < no_material => material,
                // 材質を省いたファイルでは、面に番号があっても使わない。
                Some(_) if no_material > 0 => {
                    return Err(ModelError::corrupted("面の材質がありません"));
                }
                _ => no_material,
            };
            if self.material_users[material].replace(frame) != Some(frame) {
                self.budget.charge(MESH_COST)?;
                mesh.materials.push(material);
            }
            let range = start..start + face.corner_num;
            start = range.end;
            if has_colors {
                let diffuse = diffuse(material);
                mesh.vertex_colors
                    .extend(corners[range.clone()].iter().map(|corner| {
                        if face.has_colors {
                            multiply(diffuse, corner.color)
                        } else {
                            diffuse
                        }
                    }));
            }
            // 点と線は描かない。
            if face.corner_num >= 3 {
                mesh.faces.push(SourceFace {
                    material,
                    corners: range
                        .map(|index| SourceCorner {
                            position: corners[index].vertex,
                            normal: 0,
                            vertex_color: index,
                            uvs: vec![index],
                        })
                        .collect(),
                });
            }
        }
        let is_transparent = matches!(*mesh.materials, [material] if diffuse(material).a == 0.0);
        Ok((!mesh.faces.is_empty() && !is_transparent).then_some(mesh))
    }

    /// `axis`の軸の向きに、鏡に映した面を加える。
    ///
    /// `axis`は、1がX軸、2がY軸、4がZ軸で、2つ以上の軸は、それらの和で表す。
    /// `movable`は、頂点ごとの、鏡の面から離れている軸。
    fn mirror(&mut self, mesh: &mut SourceMesh, movable: &[u32], axis: i64) -> Result<()> {
        let flips: Vec<_> = (1..8)
            .filter(|flip| i64::from(*flip) & axis == i64::from(*flip))
            .collect();
        let face_cost =
            |face: &SourceFace| 1 + face.corners.len() + triangle_corner_num(face.corners.len());
        let num = mesh.positions.len() + mesh.faces.iter().map(face_cost).sum::<usize>();
        self.budget.charge(num.saturating_mul(flips.len()))?;

        let vertex_num = mesh.positions.len();
        let face_num = mesh.faces.len();
        // 映した頂点の、最初の番号。0は、元の頂点。
        let mut starts = [0; 8];
        for flip in flips {
            starts[flip as usize] = mesh.positions.len();
            for vertex in 0..vertex_num {
                let mut position = mesh.positions[vertex].clone();
                let Vector { x, y, z } = &mut position.position;
                for (axis, value) in [x, y, z].into_iter().enumerate() {
                    if flip & 1 << axis != 0 {
                        *value = -*value;
                    }
                }
                mesh.positions.push(position);
            }
            for face in 0..face_num {
                let mut face = mesh.faces[face].clone();
                for corner in &mut face.corners {
                    // 鏡の面の上の頂点を共有して、面の間を滑らかにする。
                    let flip = flip & movable[corner.position];
                    corner.position += starts[flip as usize];
                }
                // 奇数回映すと、面の表裏が入れ替わる。
                if flip.count_ones() % 2 == 1 {
                    face.corners[1..].reverse();
                }
                mesh.faces.push(face);
            }
        }
        Ok(())
    }

    /// 材質に画像を付け、材質のない面があれば、その材質を加える。
    fn finish(mut self, name: &str) -> Result<SourceModel> {
        let mut textures = Textures::default();
        let format = self.document.char_code_format;
        let mut decode = |path: Option<&[u8]>| {
            path.map(|path| decode(path, format, &mut self.budget))
                .transpose()
        };
        let layer = |texture| MaterialLayer {
            texture: Some(texture),
            blend_type: LayerBlendType::Translucent,
        };
        // どの面も使わない材質の画像は、読み込まない。
        for ((source, material), user) in (self.document.materials.iter())
            .zip(&mut self.model.materials)
            .zip(&self.material_users)
        {
            if user.is_none() {
                continue;
            }
            let color = decode(source.texture)?;
            let alpha = decode(source.alpha_texture)?;
            if color.is_some() || alpha.is_some() {
                let texture = textures.add_files(color, alpha, TextureUse::Color);
                material.diffuse_layers.push(layer(texture));
            }
            if let Some(path) = decode(source.bump_texture)? {
                let texture = textures.add_files(Some(path), None, TextureUse::Bump);
                material.normal_layers.push(layer(texture));
            }
        }
        if self.material_users.last().is_some_and(Option::is_some) {
            self.model.materials.push(Material {
                name: "NoMaterial".to_owned(),
                ..Default::default()
            });
        }
        Ok(SourceModel {
            name: name.to_owned(),
            textures: textures.textures,
            ..self.model
        })
    }
}

/// モデルの座標の誤差が、オブジェクトの座標で何倍になるか。行がモデルの軸、列がオブジェクトの軸を表す。
///
/// `inverse`はモデルの座標からの変換、`scale`は、その最後に割るオブジェクトの拡大率。
fn error_ratios(inverse: &MatrixD, scale: Vector, is_rotated: bool) -> [[f64; 3]; 3] {
    let scale = [scale.x, scale.y, scale.z].map(|scale| f64::from(scale).abs());
    // 回転の角度にも誤差があるので、90度の回転などで成分がほぼ0でも、ほかの軸の座標が混ざる。
    // 回転していれば、どの成分も、拡大率で割る前の行列全体の大きさとみなす。
    let size = (inverse.m.iter().take(3))
        .flat_map(|row| row.iter().zip(scale))
        .map(|(value, scale)| (value * scale).powi(2))
        .sum::<f64>()
        .sqrt();
    array::from_fn(|row| {
        array::from_fn(|axis| {
            if is_rotated {
                size / scale[axis]
            } else {
                inverse.m[row][axis].abs()
            }
        })
    })
}

/// 名前かパスを`String`にする。
fn decode(text: &[u8], format: CharCodeFormat, budget: &mut Budget) -> Result<String> {
    // 圧縮した長い文字列で、大量のメモリを使わないようにする。
    budget.charge(text.len())?;
    decode_lossy(text, format)
}

/// フレームの座標から、親の座標への変換。
fn local_matrix(frame: &SourceFrame) -> MatrixD {
    let [scale, rotate, translate] =
        [frame.scale, frame.rotate, frame.translate].map(VectorD::from);
    MatrixD::scaling(scale)
        * MatrixD::rotation_euler(RotationOrder::Xyz, rotate.x, rotate.y, rotate.z)
        * MatrixD::translation(translate)
}

/// 材質の色に、頂点カラーを掛ける。
fn multiply(material: ColorF, [r, g, b, a]: [u8; 4]) -> ColorF {
    let multiply = |material: f32, color: u8| material * f32::from(color) / 255.0;
    ColorF::new(
        multiply(material.r, r),
        multiply(material.g, g),
        multiply(material.b, b),
        multiply(material.a, a),
    )
}
