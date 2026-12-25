//! Xファイル。

mod write;

use std::collections::{BTreeSet, HashMap, HashSet, hash_map::Entry};

use dxrust_core::{CharCodeFormat, ColorF};

use self::write::{FILE_MAX_SIZE, Writer};
use crate::{
    Anim,
    AnimKeySet,
    AnimTarget,
    Frame,
    Mesh,
    ModelData,
    ModelError,
    SaveMv1Type,
    Texture,
    animation::{AnimValues, match_frames},
};

type Result<T> = std::result::Result<T, ModelError>;

/// 書ける最大の時刻。32ビットの符号付きの整数にできる、最大の`f32`。
const TIME_MAX: u32 = 0x7fff_ff80;

/// 保存する量の上限。
struct Limits {
    /// ファイルのバイト数。
    file_size: usize,
    /// 頂点ごとのボーンの重みの個数。重みは位置が持つので、頂点が同じ位置を使うと、元の個数より増える。
    weight_num: usize,
    /// アニメーションの行列の個数。
    matrix_num: usize,
    /// アニメーションとフレームの対応を調べる回数。フレームの数と、アニメーションの数の積になる。
    match_num: usize,
    /// 行列を計算するために、`AnimKeySet`を調べる回数。
    key_set_num: usize,
}

const LIMITS: Limits = Limits {
    file_size: FILE_MAX_SIZE,
    weight_num: 1 << 24,
    matrix_num: 1 << 23,
    match_num: 1 << 25,
    key_set_num: 1 << 27,
};

/// Xファイルへの保存の設定です。[`Default`]は、DxLibの既定値と同じです。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[doc(alias = "MV1SaveModelToXFile")]
pub struct SaveXOptions {
    /// 保存する内容です。
    pub save_type: SaveMv1Type,
    /// 別のモデルのアニメーションを保存するとき、フレームを、最上位から順に名前で対応させるかどうかです。
    ///
    /// `false`なら、名前を見ずに、同じ親を持つフレームの並び順で対応させます。
    pub anim_name_check: bool,
}

impl Default for SaveXOptions {
    fn default() -> Self {
        Self {
            save_type: SaveMv1Type::default(),
            anim_name_check: true,
        }
    }
}

/// モデルを、テキスト形式のXファイルの内容にします。
///
/// `anim_model`を指定すると、`model`の代わりに`anim_model`のアニメーションを保存します。
///
/// 保存するのは、フレーム、メッシュ、材質の色と1枚目のディフューズマップの名前、ボーンの重み、フレームのアニメーションです。
/// シェイプ、物理演算、ライト、頂点カラー、アンビエントカラー、2組目以降のテクスチャ座標など、ほかの情報は保存しません。
///
/// アニメーションは、キーのある時刻の行列にして保存します。Xファイルの時刻は整数なので、
/// 整数でない時刻のキーは、その前後の整数の時刻の行列にします。
/// 負の時刻と非数は0に、2の31乗以上の時刻は、それより小さい最大の時刻にします。
/// 時刻の間は行列を線形に補間するので、キーの間で大きく回る動きは、元の動きとずれます。
///
/// 名前は、Shift_JISで保存します。Xファイルの名前に使えない文字は`_`に変えます。
/// 名前のないフレームと材質、名前が重複するフレームと材質には、番号を付けた名前を付けます。
///
/// # Errors
///
/// - `anim_model`のアニメーションが動かすフレームに当たるものが、`model`にないとき: [`ModelError::AnimTargetNotFound`]
/// - 時刻のほかに有限でない値があるか、Shift_JISで表せないテクスチャのパスがあるとき: [`ModelError::Unsupported`]
/// - アニメーションか、頂点ごとのボーンの重みが多すぎるときと、ファイルが1GiBを超えるとき: [`ModelError::TooLarge`]
pub fn save_x(
    model: &ModelData,
    anim_model: Option<&ModelData>,
    options: &SaveXOptions,
) -> Result<Vec<u8>> {
    save_x_with(model, anim_model, options, &LIMITS)
}

fn save_x_with(
    model: &ModelData,
    anim_model: Option<&ModelData>,
    options: &SaveXOptions,
    limits: &Limits,
) -> Result<Vec<u8>> {
    let mut writer = Writer::new(limits.file_size);
    let frame_names = unique_names("Frame", model.frames.iter().map(|frame| &*frame.name));
    let mut saver = Saver {
        model,
        writer: &mut writer,
        frame_names,
        material_names: Vec::new(),
        remaining_weight_num: limits.weight_num,
    };
    let has_mesh = options.save_type.has_mesh();
    if has_mesh {
        saver.write_materials()?;
    }
    saver.write_frames(has_mesh)?;
    if options.save_type.has_anim() {
        saver.write_anim_sets(anim_model, options.anim_name_check, limits)?;
    }
    writer.finish()
}

const fn too_large(reason: &'static str) -> ModelError {
    ModelError::TooLarge { reason }
}

/// 名前に使えない文字を`_`に変えて、Shift_JISにする。
fn to_x_name(name: &str) -> Vec<u8> {
    let name: String = name
        .chars()
        .map(|c| {
            let is_reserved = c.is_ascii_control() || " {}\"<>;,:/#".contains(c);
            if is_reserved { '_' } else { c }
        })
        .collect();
    let encode = |text: &str| CharCodeFormat::ShiftJis.encode(text);
    encode(&name).unwrap_or_else(|_| {
        let mut buffer = [0; 4];
        name.chars()
            .flat_map(|c| encode(c.encode_utf8(&mut buffer)).unwrap_or_else(|_| b"_".to_vec()))
            .collect()
    })
}

/// 色の画像のパスを、Shift_JISにする。パスがなければ`None`を返す。
fn to_x_path(texture: &Texture) -> Result<Option<Vec<u8>>> {
    let path = (texture.color_file_path.as_ref()).filter(|path| !path.is_empty());
    path.map(|path| {
        (CharCodeFormat::ShiftJis.encode(path).ok())
            .filter(|_| !path.contains('"'))
            .ok_or(ModelError::Unsupported {
                reason: "Xファイルに記録できないテクスチャのパス",
            })
    })
    .transpose()
}

/// 参照に使えるように、空でなく、重複しない名前を付ける。空の名前は、`prefix`と番号にする。
fn unique_names<'a>(prefix: &str, names: impl Iterator<Item = &'a str>) -> Vec<Vec<u8>> {
    let names: Vec<_> = names
        .enumerate()
        .map(|(index, name)| match name {
            "" => format!("{prefix}_{index:03}").into_bytes(),
            name => to_x_name(name),
        })
        .collect();
    let mut used: HashSet<Vec<u8>> = names.iter().cloned().collect();
    // 名前ごとの、重複した名前に最後に付けた番号。
    let mut numbers: HashMap<&[u8], usize> = HashMap::new();
    names
        .iter()
        .map(|name| {
            let Some(number) = numbers.get_mut(&**name) else {
                numbers.insert(name, 1);
                return name.clone();
            };
            loop {
                *number += 1;
                let candidate = [name, format!("_{number}").as_bytes()].concat();
                if used.insert(candidate.clone()) {
                    return candidate;
                }
            }
        })
        .collect()
}

struct Saver<'a> {
    model: &'a ModelData,
    writer: &'a mut Writer,
    /// フレームの番号から引く、ファイルでの名前。
    frame_names: Vec<Vec<u8>>,
    /// 材質の番号から引く、ファイルでの名前。
    material_names: Vec<Vec<u8>>,
    /// これから書ける、頂点ごとのボーンの重みの個数。
    remaining_weight_num: usize,
}

impl Saver<'_> {
    fn write_materials(&mut self) -> Result<()> {
        let materials = &self.model.materials;
        self.material_names =
            unique_names("Material", materials.iter().map(|material| &*material.name));
        // 長いパスを多くの材質が使っても時間がかからないように、テクスチャごとに1回だけ変換する。
        let mut paths = HashMap::new();
        for (name, material) in self.material_names.iter().zip(materials) {
            // 1枚目のディフューズマップだけを保存する。
            let texture = material
                .diffuse_layers
                .first()
                .and_then(|layer| layer.texture);
            let path = match texture {
                Some(texture) => match paths.entry(texture) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert(to_x_path(&self.model.textures[texture])?),
                },
                None => &mut None,
            };
            let writer = &mut *self.writer;
            writer.open("Material", name);
            // 不透明度は、合成の強さで表す。
            let ColorF { r, g, b, .. } = material.diffuse;
            writer.floats(
                [r, g, b, material.draw_blend_param as f32 / 255.0],
                ";",
                ";;",
            );
            writer.floats([material.power], ";", ";");
            for ColorF { r, g, b, .. } in [material.specular, material.emissive] {
                writer.floats([r, g, b], ";", ";;");
            }
            if let Some(path) = path {
                writer.open("TextureFilename", b"");
                writer.line(&[b"\"", path, b"\";"]);
                writer.close();
            }
            writer.close();
        }
        Ok(())
    }

    fn write_frames(&mut self, has_mesh: bool) -> Result<()> {
        // 開いているフレーム。親の直後に子孫が並ぶ。
        let mut opened = Vec::new();
        for (index, frame) in self.model.frames.iter().enumerate() {
            while !opened.is_empty() && opened.last().copied() != frame.parent {
                self.writer.close();
                opened.pop();
            }
            opened.push(index);
            self.writer.open("Frame", &self.frame_names[index]);
            self.writer.open("FrameTransformMatrix", b"");
            self.writer.matrix(&frame.local_matrix().to_f32());
            self.writer.close();
            if has_mesh && !frame.meshes.is_empty() {
                self.write_mesh(frame)?;
            }
            self.writer.check_size()?;
        }
        for _ in opened {
            self.writer.close();
        }
        Ok(())
    }

    /// フレームの全てのメッシュを、1つのメッシュとして書く。
    fn write_mesh(&mut self, frame: &Frame) -> Result<()> {
        let meshes = &self.model.meshes[frame.meshes.clone()];
        let vertices = || meshes.iter().flat_map(|mesh| &mesh.vertices);
        // メッシュの最初の頂点の番号。
        let starts = meshes.iter().scan(0, |next, mesh| {
            let start = *next;
            *next += mesh.vertices.len();
            Some(start)
        });
        let faces: Vec<_> = starts
            .zip(meshes)
            .flat_map(|(start, mesh)| {
                (mesh.faces.iter())
                    .map(move |face| face.vertices.map(|vertex| start + vertex as usize))
            })
            .collect();
        let write_faces = |writer: &mut Writer| {
            writer.count(faces.len());
            writer.list(&faces, |writer, [a, b, c]| {
                writer.text(&format!("3;{a},{b},{c};"));
            });
        };

        self.writer.open("Mesh", b"");
        let positions: Vec<_> = vertices()
            .map(|vertex| &frame.positions[vertex.position as usize])
            .collect();
        self.writer.count(positions.len());
        self.writer.list(&positions, |writer, position| {
            writer.vector(position.position);
        });
        write_faces(self.writer);

        self.writer.open("MeshNormals", b"");
        let normals: Vec<_> = vertices()
            .map(|vertex| frame.normals[vertex.normal as usize].normal)
            .collect();
        self.writer.count(normals.len());
        self.writer
            .list(&normals, |writer, &normal| writer.vector(normal));
        write_faces(self.writer);
        self.writer.close();

        self.writer.open("MeshTextureCoords", b"");
        let uvs: Vec<_> = meshes
            .iter()
            .flat_map(|mesh| {
                (0..mesh.vertices.len())
                    .map(|vertex| (mesh.vertex_uvs(vertex).first().copied()).unwrap_or_default())
            })
            .collect();
        self.writer.count(uvs.len());
        self.writer.list(&uvs, |writer, uv| {
            for &value in uv {
                writer.float(value);
                writer.text(";");
            }
        });
        self.writer.close();

        self.write_material_list(meshes);
        self.write_skin(
            frame,
            positions.iter().map(|position| frame.weights(position)),
        )?;
        self.writer.close();
        Ok(())
    }

    fn write_material_list(&mut self, meshes: &[Mesh]) {
        let mut materials: Vec<_> = meshes.iter().map(|mesh| mesh.material).collect();
        let mut used = HashMap::new();
        materials.retain(|&material| {
            let number = used.len();
            let is_new = !used.contains_key(&material);
            used.entry(material).or_insert(number);
            is_new
        });
        self.writer.open("MeshMaterialList", b"");
        self.writer.count(materials.len());
        let numbers: Vec<_> = meshes
            .iter()
            .flat_map(|mesh| std::iter::repeat_n(used[&mesh.material], mesh.faces.len()))
            .collect();
        self.writer.count(numbers.len());
        self.writer
            .list(&numbers, |writer, number| writer.text(&number.to_string()));
        for material in materials {
            self.writer
                .line(&[b"{", &*self.material_names[material], b"}"]);
        }
        self.writer.close();
    }

    /// `weights`は、頂点の順に並ぶ、ボーンの重み。
    fn write_skin<'w>(
        &mut self,
        frame: &Frame,
        weights: impl Iterator<Item = &'w [crate::BoneWeight]>,
    ) -> Result<()> {
        // このフレームが使うボーンごとの、頂点の番号と重み。
        let mut bones = vec![Vec::new(); frame.use_skin_bones.len()];
        let mut max_bone_num = 0;
        for (vertex, weights) in weights.enumerate() {
            self.remaining_weight_num = (self.remaining_weight_num)
                .checked_sub(weights.len())
                .ok_or(too_large("保存する頂点の、ボーンの重みの個数"))?;
            let weights = weights.iter().filter(|weight| weight.weight > 0.0);
            max_bone_num = max_bone_num.max(weights.clone().count());
            for weight in weights {
                bones[weight.bone].push((vertex, weight.weight));
            }
        }
        let bones: Vec<_> = (frame.use_skin_bones.iter().zip(bones))
            .filter(|(_, weights)| !weights.is_empty())
            .collect();
        if bones.is_empty() {
            return Ok(());
        }
        self.writer.open("XSkinMeshHeader", b"");
        // 1つの頂点と、1つの面が使うボーンの数の上限、ボーンの数。
        self.writer.count(max_bone_num);
        self.writer.count((max_bone_num * 3).min(bones.len()));
        self.writer.count(bones.len());
        self.writer.close();
        for (&bone, weights) in bones {
            let bone = &self.model.skin_bones[bone];
            self.writer.open("SkinWeights", b"");
            self.writer
                .line(&[b"\"", &*self.frame_names[bone.frame], b"\";"]);
            self.writer.count(weights.len());
            self.writer.list(&weights, |writer, (vertex, _)| {
                writer.text(&vertex.to_string());
            });
            self.writer
                .list(&weights, |writer, &(_, weight)| writer.float(weight));
            self.writer.matrix(&bone.model_local_matrix);
            self.writer.close();
            self.writer.check_size()?;
        }
        Ok(())
    }

    fn write_anim_sets(
        &mut self,
        anim_model: Option<&ModelData>,
        name_check: bool,
        limits: &Limits,
    ) -> Result<()> {
        let source = anim_model.unwrap_or(self.model);
        // 同じモデルでは、並び順で、全てのフレームが自身に対応する。
        let name_check = name_check && anim_model.is_some();
        (source.anim_sets.len())
            .checked_mul(self.model.frames.len() + source.frames.len())
            .filter(|&num| num <= limits.match_num)
            .ok_or(too_large("保存するアニメーションとフレームの個数"))?;
        // フレームに対応する、`source`のフレームの番号。
        let source_frames = match_frames(self.model, source, name_check);
        let matched: HashSet<_> = source_frames.iter().flatten().collect();
        let mut remaining = limits.matrix_num;
        let mut key_set_remaining = limits.key_set_num;
        for set in &source.anim_sets {
            let is_saved = |anim: &Anim| anim.key_sets.iter().any(is_frame_key_set);
            // `source`のフレームごとの動き。同じフレームを動かすものが複数あれば、最後のものを使う。
            let mut anims = vec![None; source.frames.len()];
            for anim in &set.anims {
                anims[anim.frame] = Some(anim).filter(|anim| is_saved(anim));
            }
            // 動かすフレームの番号と、その動き。
            let frames: Vec<_> = (source_frames.iter().enumerate())
                .filter_map(|(index, source_frame)| Some((index, anims[(*source_frame)?]?)))
                .collect();
            for anim in set.anims.iter().filter(|anim| is_saved(anim)) {
                if !matched.contains(&anim.frame) {
                    return Err(ModelError::AnimTargetNotFound {
                        name: source.frames[anim.frame].name.clone(),
                    });
                }
            }

            let times: BTreeSet<_> = (set.anims.iter())
                .flat_map(|anim| &anim.key_sets)
                .filter(|key_set| is_frame_key_set(key_set))
                .flat_map(|key_set| (0..key_set.keys.len()).filter_map(|key| key_set.time(key)))
                // 負の時刻と非数は、0になる。
                .flat_map(|time| [time.floor(), time.ceil()].map(|time| TIME_MAX.min(time as u32)))
                .collect();
            remaining = (times.len().checked_mul(frames.len()))
                .and_then(|num| remaining.checked_sub(num))
                .ok_or(too_large("保存するアニメーションの行列の個数"))?;
            let key_set_num: usize = frames.iter().map(|(_, anim)| anim.key_sets.len()).sum();
            key_set_remaining = (times.len().checked_mul(key_set_num))
                .and_then(|num| key_set_remaining.checked_sub(num))
                .ok_or(too_large("保存するアニメーションの、時刻とキーの組の個数"))?;

            self.writer.open("AnimationSet", &to_x_name(&set.name));
            for (index, anim) in frames {
                let frame = &self.model.frames[index];
                self.writer.open("Animation", b"");
                self.writer.line(&[b"{", &*self.frame_names[index], b"}"]);
                self.writer.open("AnimationKey", b"");
                // 行列のキー。
                self.writer.count(4);
                self.writer.count(times.len());
                self.writer.list(&times, |writer, &time| {
                    let play_time = (time as f32).min(set.max_time).max(0.0);
                    let pose = AnimValues::new(set, anim, play_time).pose(frame);
                    writer.text(&format!("{time};16;"));
                    writer.matrix_values(&pose.local_matrix().to_f32());
                    writer.text(";;");
                });
                self.writer.close();
                self.writer.close();
                self.writer.check_size()?;
            }
            self.writer.close();
        }
        Ok(())
    }
}

/// フレームを動かす、空でないキーか。
fn is_frame_key_set(key_set: &AnimKeySet) -> bool {
    !matches!(key_set.target, AnimTarget::Shape(_)) && !key_set.keys.is_empty()
}

#[cfg(test)]
mod tests {
    use dxrust_core::math::{Matrix, RotationOrder, Vector};

    use super::{LIMITS, Limits, SaveXOptions, save_x_with};
    use crate::{
        Anim,
        AnimKeySet,
        AnimKeys,
        AnimSet,
        AnimTarget,
        AnimTimes,
        BoneWeight,
        ModelData,
        ModelError,
        SkinBone,
        SourceCorner,
        SourceFace,
        SourceFrame,
        SourceMesh,
        SourceModel,
        SourcePosition,
    };

    /// 2つのフレームを、`key_num`個のキーの組3つで動かすアニメーションが`set_num`個あるモデル。フレームは3つ。
    fn model(set_num: usize, key_num: usize) -> ModelData {
        let anim = |frame| Anim {
            frame,
            max_time: 0.0,
            rotate_order: RotationOrder::Xyz,
            key_sets: vec![
                AnimKeySet {
                    target: AnimTarget::Translate,
                    times: AnimTimes::Unit {
                        start: 0.0,
                        unit: 1.0,
                    },
                    keys: AnimKeys::Vector(vec![Vector::default(); key_num]),
                };
                3
            ],
        };
        let set = AnimSet {
            anims: vec![anim(0), anim(1)],
            ..Default::default()
        };
        SourceModel {
            frames: ["a", "b", "c"]
                .map(|name| SourceFrame {
                    name: name.to_owned(),
                    ..Default::default()
                })
                .to_vec(),
            anim_sets: vec![set; set_num],
            ..Default::default()
        }
        .build(&Default::default())
        .unwrap()
    }

    #[test]
    fn 量の上限() {
        // アニメーションは4つ。それぞれ、キーの組を3つずつ持つ2つのフレームを、5つの時刻で動かす。
        let save = |limits: Limits| {
            let options = SaveXOptions::default();
            save_x_with(&model(4, 5), Some(&model(4, 5)), &options, &limits)
        };
        let limits = |file_size| Limits {
            file_size,
            weight_num: 0,
            matrix_num: 4 * 2 * 5,
            // 両方のモデルのフレームは、合わせて6つ。
            match_num: 4 * 6,
            key_set_num: 4 * 2 * 5 * 3,
        };
        let file = save(limits(1 << 20)).unwrap();
        assert_eq!(save(limits(file.len())).as_ref(), Ok(&file));
        let too_large = |reason| Err(ModelError::TooLarge { reason });
        for size in [0, 17, file.len() / 2, file.len() - 1] {
            assert_eq!(
                save(limits(size)),
                too_large("保存するXファイルの大きさ"),
                "{size}"
            );
        }
        let mut few = limits(1 << 20);
        few.matrix_num -= 1;
        assert_eq!(save(few), too_large("保存するアニメーションの行列の個数"));
        let mut few = limits(1 << 20);
        few.match_num -= 1;
        assert_eq!(
            save(few),
            too_large("保存するアニメーションとフレームの個数")
        );
        let mut few = limits(1 << 20);
        few.key_set_num -= 1;
        assert_eq!(
            save(few),
            too_large("保存するアニメーションの、時刻とキーの組の個数")
        );
        // `docs/differences.md`に書いた値。
        assert_eq!(LIMITS.file_size, 1 << 30);
        assert_eq!(LIMITS.weight_num, 1 << 24);
        assert_eq!(LIMITS.matrix_num, 1 << 23);
        assert_eq!(LIMITS.match_num, 1 << 25);
        assert_eq!(LIMITS.key_set_num, 1 << 27);
    }

    #[test]
    fn 頂点ごとの重みの上限() {
        let bone = SkinBone {
            frame: 0,
            model_local_matrix: Matrix::IDENTITY,
        };
        let positions = [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0]].map(|[x, y]| SourcePosition {
            weights: [0, 1].map(|bone| BoneWeight { bone, weight: 0.5 }).to_vec(),
            ..Vector::new(x, y, 0.0).into()
        });
        // 2つの面が、同じ位置を違う法線で使うので、頂点は6つになる。
        let face = |normal| SourceFace {
            material: 0,
            corners: (0..3)
                .map(|position| SourceCorner {
                    position,
                    normal,
                    ..Default::default()
                })
                .collect(),
        };
        let mesh = SourceMesh {
            positions: positions.to_vec(),
            normals: vec![Vector::new(0.0, 0.0, 1.0), Vector::new(0.0, 0.0, -1.0)],
            materials: vec![0],
            faces: vec![face(0), face(1)],
            bones: vec![bone; 2],
            ..Default::default()
        };
        let frame = SourceFrame {
            meshes: vec![mesh],
            ..Default::default()
        };
        let model = SourceModel {
            frames: vec![frame; 2],
            materials: vec![Default::default()],
            ..Default::default()
        }
        .build(&Default::default())
        .unwrap();
        let save = |weight_num| {
            let limits = Limits {
                weight_num,
                ..LIMITS
            };
            save_x_with(&model, None, &SaveXOptions::default(), &limits).map(|_| ())
        };
        // 2つのフレームの、6つの頂点が、2つずつ重みを持つ。
        assert_eq!(save(2 * 6 * 2), Ok(()));
        let reason = "保存する頂点の、ボーンの重みの個数";
        assert_eq!(save(2 * 6 * 2 - 1), Err(ModelError::TooLarge { reason }));
    }
}
