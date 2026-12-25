//! モデルを描くときの、行列、色の倍率、メッシュの順序の計算。

use dxrust_core::{
    ColorF,
    math::{MatrixD, Vector, VectorD},
};

use super::{
    DrawBlendMode,
    Frame,
    Material,
    ModelData,
    SkinBone,
    Texture,
    make_tangents,
    source::{check_material, to_color_u8},
};
use crate::{FramePose, ModelError};

/// モデルの回転の指定方法です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ModelRotation {
    /// X軸、Y軸、Z軸の順に回転する角度。
    Xyz(VectorD),
    /// 回転の行列。平行移動の成分は使わない。
    Matrix(MatrixD),
}

/// モデルの全体の位置、向き、大きさです。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelTransform {
    /// 位置。
    pub position: VectorD,
    /// 拡大率。
    pub scale: VectorD,
    /// 回転。
    pub rotation: ModelRotation,
    /// `Some`なら、ほかの値の代わりに使う行列。
    pub matrix: Option<MatrixD>,
}

impl Default for ModelTransform {
    fn default() -> Self {
        let zero = VectorD::new(0.0, 0.0, 0.0);
        Self {
            position: zero,
            scale: VectorD::new(1.0, 1.0, 1.0),
            rotation: ModelRotation::Xyz(zero),
            matrix: None,
        }
    }
}

impl ModelRotation {
    /// Z軸の正の向きを`z_axis`、Y軸の正の向きをできるだけ`y_axis`に向け、`twist`だけZ軸を中心にひねる回転を作ります。
    ///
    /// 長さが0か、2つの向きが平行で、向きが決まらなければ`None`を返します。
    pub fn from_zy_axis(z_axis: VectorD, y_axis: VectorD, twist: f64) -> Option<Self> {
        let z = z_axis.normalize()?;
        // 長さによらず平行かを調べられるように、先に長さを1にする。
        let x = y_axis.normalize()?.cross(z).normalize()?;
        let y = z.cross(x);
        let axes = MatrixD::from_axes(x, y, z, VectorD::new(0.0, 0.0, 0.0));
        Some(Self::Matrix(MatrixD::rotation_z(twist) * axes))
    }

    /// 回転の行列を返します。
    pub fn matrix(&self) -> MatrixD {
        match self {
            Self::Xyz(angle) => {
                MatrixD::rotation_x(angle.x)
                    * MatrixD::rotation_y(angle.y)
                    * MatrixD::rotation_z(angle.z)
            }
            Self::Matrix(matrix) => matrix.rotation_element(),
        }
    }
}

impl ModelTransform {
    /// モデルの座標をワールド座標に変える行列を返します。
    pub fn local_world_matrix(&self) -> MatrixD {
        self.matrix.unwrap_or_else(|| {
            MatrixD::scaling(self.scale)
                * self.rotation.matrix()
                * MatrixD::translation(self.position)
        })
    }
}

/// メッシュを描くかと、色と不透明度に掛ける値です。DxLibの`MV1_DRAW_MATERIAL`に当たります。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawMaterial {
    /// 描くか。
    pub visible: bool,
    /// ディフューズカラーに掛ける値。
    pub diffuse_scale: ColorF,
    /// スペキュラカラーに掛ける値。
    pub specular_scale: ColorF,
    /// エミッシブカラーに掛ける値。
    pub emissive_scale: ColorF,
    /// アンビエントカラーに掛ける値。
    pub ambient_scale: ColorF,
    /// 不透明度に掛ける値。
    pub opacity_rate: f32,
}

impl Default for DrawMaterial {
    fn default() -> Self {
        let one = ColorF::new(1.0, 1.0, 1.0, 1.0);
        Self {
            visible: true,
            diffuse_scale: one,
            specular_scale: one,
            emissive_scale: one,
            ambient_scale: one,
            opacity_rate: 1.0,
        }
    }
}

/// 成分ごとに掛けます。
pub fn multiply_color(a: ColorF, b: ColorF) -> ColorF {
    ColorF::new(a.r * b.r, a.g * b.g, a.b * b.b, a.a * b.a)
}

/// 掛け合わせた色の倍率の、成分の絶対値の上限。何段のフレームで掛けても、`f32`の範囲を超えないようにする。
/// `dxrust`が受け付ける色の成分の上限と同じ値。
const SCALE_LIMIT: f32 = 1e6;

/// 色の倍率を成分ごとに掛けて、範囲に収める。
fn multiply_scale(a: ColorF, b: ColorF) -> ColorF {
    let ColorF { r, g, b, a } = multiply_color(a, b);
    let [r, g, b, a] = [r, g, b, a].map(|value| value.clamp(-SCALE_LIMIT, SCALE_LIMIT));
    ColorF::new(r, g, b, a)
}

impl DrawMaterial {
    /// 親の値`self`の影響を受けた、子の値を返します。
    ///
    /// 色の倍率の成分は、掛けるたびに、-1,000,000から1,000,000の範囲に収めます。
    pub fn combine(&self, child: &Self) -> Self {
        Self {
            visible: self.visible && child.visible,
            diffuse_scale: multiply_scale(self.diffuse_scale, child.diffuse_scale),
            specular_scale: multiply_scale(self.specular_scale, child.specular_scale),
            emissive_scale: multiply_scale(self.emissive_scale, child.emissive_scale),
            ambient_scale: multiply_scale(self.ambient_scale, child.ambient_scale),
            opacity_rate: self.opacity_rate * child.opacity_rate,
        }
    }

    /// 表示するかだけを決めた、初期状態の値を返します。
    pub fn with_visible(visible: bool) -> Self {
        Self {
            visible,
            ..Self::default()
        }
    }
}

/// メッシュに設定する、表示、色の倍率、描画先との合成の方法です。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MeshDrawMaterial {
    /// 描くかと、色と不透明度に掛ける値。
    pub scale: DrawMaterial,
    /// 描画先との合成方法。`None`なら、材質のものを使う。
    pub draw_blend_mode: Option<DrawBlendMode>,
    /// 合成の強さ。`None`なら、材質のものを使う。
    pub draw_blend_param: Option<u8>,
}

impl MeshDrawMaterial {
    /// `material`を使うメッシュの、描画先との合成方法を返します。
    pub fn blend_mode(&self, material: &Material) -> DrawBlendMode {
        self.draw_blend_mode.unwrap_or(material.draw_blend_mode)
    }

    /// `material`を使うメッシュの、合成の強さを返します。
    pub fn blend_param(&self, material: &Material) -> i32 {
        self.draw_blend_param
            .map_or(material.draw_blend_param, i32::from)
    }
}

/// フレームの行列の決め方です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FrameMatrix {
    /// フレームの座標を、親のフレームの座標に変える行列。
    Local(MatrixD),
    /// フレームの座標を、ワールド座標に変える行列。親とモデルの行列は使いません。
    LocalWorld(MatrixD),
}

/// 半透明のメッシュを、モデルとフレームの描画で描くかの設定です。DxLibの`DX_SEMITRANSDRAWMODE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SemiTransDrawMode {
    /// すべてのメッシュを描く。
    #[default]
    #[doc(alias = "DX_SEMITRANSDRAWMODE_ALWAYS")]
    Always,
    /// 半透明のメッシュだけを描く。
    #[doc(alias = "DX_SEMITRANSDRAWMODE_SEMITRANS_ONLY")]
    SemiTransOnly,
    /// 半透明でないメッシュだけを描く。
    #[doc(alias = "DX_SEMITRANSDRAWMODE_NOT_SEMITRANS_ONLY")]
    NotSemiTransOnly,
}

impl Frame {
    /// このフレームの座標を、親のフレームの座標に変える、初期状態の行列を返します。
    pub fn local_matrix(&self) -> MatrixD {
        FramePose::new(self).local_matrix()
    }

    /// 初期状態の回転の行列。
    pub(crate) fn rotation(&self) -> MatrixD {
        let rotation = |angle: Vector| {
            let [x, y, z] = [angle.x, angle.y, angle.z].map(f64::from);
            MatrixD::rotation_euler(self.rotate_order, x, y, z)
        };
        let mut matrix = rotation(self.rotate);
        if let Some(angle) = self.pre_rotate {
            matrix = rotation(angle) * matrix;
        }
        if let Some(angle) = self.post_rotate {
            // 回転の行列の逆行列は、転置行列と同じ。
            matrix = matrix * rotation(angle).transpose();
        }
        matrix
    }

    /// 行列を掛ける親のフレームの番号。モデルの行列を掛けるなら`None`を返す。
    fn transform_parent(&self) -> Option<usize> {
        self.parent.filter(|_| !self.ignore_parent_transform)
    }
}

impl SkinBone {
    /// ボーンの影響を受ける頂点の座標を、ワールド座標に変える行列を返します。
    ///
    /// `frames`は、[`ModelData::frame_matrices`]の結果です。
    ///
    /// # Panics
    ///
    /// ボーンのフレームが`frames`にないとき。
    pub fn matrix(&self, frames: &[MatrixD]) -> MatrixD {
        MatrixD::from(self.model_local_matrix) * frames[self.frame]
    }
}

impl ModelData {
    /// 全てのフレームの、フレームの座標をワールド座標に変える行列を返します。
    ///
    /// `frame_matrix`は、番号の表すフレームの行列の決め方を返す関数です。
    /// `model`は、モデルの座標をワールド座標に変える行列です。
    pub fn frame_matrices(
        &self,
        frame_matrix: impl Fn(usize) -> FrameMatrix,
        model: &MatrixD,
    ) -> Vec<MatrixD> {
        let mut matrices: Vec<MatrixD> = Vec::with_capacity(self.frames.len());
        // 親は子より前に並ぶ。
        for (index, frame) in self.frames.iter().enumerate() {
            let parent = frame
                .transform_parent()
                .map_or(model, |parent| &matrices[parent]);
            matrices.push(match frame_matrix(index) {
                FrameMatrix::Local(local) => local * *parent,
                FrameMatrix::LocalWorld(matrix) => matrix,
            });
        }
        matrices
    }

    /// `frame`番目のフレームだけの、[`Self::frame_matrices`]と同じ行列を返します。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき。
    pub fn frame_local_world_matrix(
        &self,
        frame: usize,
        frame_matrix: impl Fn(usize) -> FrameMatrix,
        model: &MatrixD,
    ) -> MatrixD {
        let mut locals = Vec::new();
        let mut top = *model;
        let mut next = Some(frame);
        while let Some(index) = next {
            match frame_matrix(index) {
                FrameMatrix::Local(local) => locals.push(local),
                FrameMatrix::LocalWorld(matrix) => {
                    top = matrix;
                    break;
                }
            }
            next = self.frames[index].transform_parent();
        }
        // 丸めの誤差も`frame_matrices`と同じになるように、親から順に掛ける。
        (locals.into_iter().rev()).fold(top, |parent, local| local * parent)
    }

    /// 全てのメッシュの、モデルとフレームの影響を受けた設定を返します。
    ///
    /// `frame_material`は、番号の表すフレームに設定した値を返す関数です。`meshes`は、メッシュごとに設定した値です。
    ///
    /// # Panics
    ///
    /// `meshes`が全てのメッシュの数より少ないとき。
    pub fn mesh_draw_materials(
        &self,
        model: &DrawMaterial,
        frame_material: impl Fn(usize) -> DrawMaterial,
        meshes: &[MeshDrawMaterial],
    ) -> Vec<MeshDrawMaterial> {
        let mut frames: Vec<DrawMaterial> = Vec::with_capacity(self.frames.len());
        for (index, frame) in self.frames.iter().enumerate() {
            let parent = frame.parent.map_or(model, |parent| &frames[parent]);
            frames.push(parent.combine(&frame_material(index)));
        }
        self.meshes
            .iter()
            .enumerate()
            .map(|(index, mesh)| MeshDrawMaterial {
                scale: frames[mesh.frame].combine(&meshes[index].scale),
                ..meshes[index]
            })
            .collect()
    }

    /// `mesh`番目のメッシュに、半透明の部分があるかを返します。
    ///
    /// `materials`は、モデルの材質の現在の値です。`texture_semi_trans`は、番号の表すテクスチャが半透明かを返す関数です。
    ///
    /// # Panics
    ///
    /// `mesh`番目のメッシュがないときと、`materials`がモデルの材質の数より少ないとき。
    pub fn mesh_semi_trans_state(
        &self,
        mesh: usize,
        materials: &[Material],
        draw_material: &MeshDrawMaterial,
        texture_semi_trans: impl Fn(usize) -> bool,
    ) -> bool {
        let mesh = &self.meshes[mesh];
        let material = &materials[mesh.material];
        let is_opaque_color = if mesh.use_vertex_diffuse_color {
            !mesh.not_one_diffuse_alpha
        } else {
            material.diffuse.a == 1.0 && draw_material.scale.diffuse_scale.a == 1.0
        };
        let texture = material.diffuse_layers.first();
        draw_material.blend_mode(material) != DrawBlendMode::Alpha
            || draw_material.blend_param(material) != 255
            || !is_opaque_color
            || draw_material.scale.opacity_rate != 1.0
            || (texture.and_then(|layer| layer.texture)).is_some_and(texture_semi_trans)
    }

    /// `frame`のメッシュ(`None`なら全てのメッシュ)のうち、描くものの番号を、描く順に返します。
    ///
    /// `materials`は、モデルの材質の現在の値です。
    ///
    /// 不透明なもの、色の倍率や合成の方法などの設定のために半透明になったもの、元から半透明のものの順に並べます。
    /// ただし、モデルの全体を、材質の番号の順に描く設定で描くときは、材質の番号の順に並べ、全て不透明とみなします。
    ///
    /// # Panics
    ///
    /// `frame`番目のフレームがないとき、`materials`がモデルの材質の数より少ないとき、`draw_materials`が全てのメッシュの数より
    /// 少ないとき。
    pub fn draw_order(
        &self,
        frame: Option<usize>,
        materials: &[Material],
        draw_materials: &[MeshDrawMaterial],
        mode: SemiTransDrawMode,
        texture_semi_trans: impl Fn(usize) -> bool,
    ) -> Vec<usize> {
        let range = frame.map_or(0..self.meshes.len(), |frame| {
            self.frames[frame].meshes.clone()
        });
        let visible = range.filter(|&mesh| draw_materials[mesh].scale.visible);
        if frame.is_none() && self.material_number_order_draw {
            if mode == SemiTransDrawMode::SemiTransOnly {
                return Vec::new();
            }
            let mut meshes: Vec<_> = visible.collect();
            // 同じ材質では、元の順序を保つ。
            meshes.sort_by_key(|&mesh| self.meshes[mesh].material);
            return meshes;
        }
        let state = |mesh, draw_material: &MeshDrawMaterial| {
            self.mesh_semi_trans_state(mesh, materials, draw_material, &texture_semi_trans)
        };
        let mut meshes: Vec<_> = visible
            .map(|mesh| {
                let is_semi_trans = state(mesh, &draw_materials[mesh]);
                let is_base_opaque = !state(mesh, &MeshDrawMaterial::default());
                (mesh, is_semi_trans, is_base_opaque)
            })
            .filter(|&(_, is_semi_trans, _)| match mode {
                SemiTransDrawMode::Always => true,
                SemiTransDrawMode::SemiTransOnly => is_semi_trans,
                SemiTransDrawMode::NotSemiTransOnly => !is_semi_trans,
            })
            .collect();
        meshes.sort_by_key(|&(_, is_semi_trans, is_base_opaque)| {
            (is_semi_trans, is_semi_trans && !is_base_opaque)
        });
        meshes.into_iter().map(|(mesh, ..)| mesh).collect()
    }

    /// 全てのメッシュで、材質の代わりに頂点のディフューズカラーを使うかを設定します。
    pub fn set_use_vertex_diffuse_color(&mut self, use_vertex_color: bool) {
        for mesh in &mut self.meshes {
            mesh.use_vertex_diffuse_color = use_vertex_color;
        }
    }

    /// 全てのメッシュで、材質の代わりに頂点のスペキュラカラーを使うかを設定します。
    pub fn set_use_vertex_specular_color(&mut self, use_vertex_color: bool) {
        for mesh in &mut self.meshes {
            mesh.use_vertex_specular_color = use_vertex_color;
        }
    }

    /// 全ての頂点の色を、`materials`の色にします。0から1の範囲の外の値は、範囲に収めます。
    ///
    /// # Panics
    ///
    /// `materials`がモデルの材質の数より少ないとき。
    pub fn refresh_vertex_colors_from_material(&mut self, materials: &[Material]) {
        for mesh in &mut self.meshes {
            let material = &materials[mesh.material];
            let [diffuse, specular] = [material.diffuse, material.specular].map(to_color_u8);
            for vertex in &mut mesh.vertices {
                vertex.diffuse = diffuse;
                vertex.specular = specular;
            }
            mesh.not_one_diffuse_alpha = !mesh.vertices.is_empty() && diffuse.a != u8::MAX;
        }
    }

    /// 接線と従法線を持たないフレームで、テクスチャの座標から計算します。変えたフレームがあれば`true`を返します。
    pub fn make_missing_tangents(&mut self) -> bool {
        let mut is_changed = false;
        for frame in self.frames.iter_mut() {
            if !frame.has_tangent_binormal && !frame.meshes.is_empty() {
                let meshes = &self.meshes[frame.meshes.clone()];
                make_tangents(frame, meshes);
                is_changed = true;
            }
        }
        is_changed
    }

    /// 材質とテクスチャだけを替えた、別のデータを返します。
    ///
    /// # Errors
    ///
    /// 材質の数が変わるとき、材質が使うテクスチャがないとき、1つの種類のマップが[`MATERIAL_LAYER_MAX_NUM`](super::MATERIAL_LAYER_MAX_NUM)枚を超えるとき:
    /// [`ModelError::InvalidSource`]
    pub fn with_materials(
        &self,
        materials: Vec<Material>,
        textures: Vec<Texture>,
    ) -> Result<Self, ModelError> {
        if materials.len() != self.materials.len() {
            let reason = "材質の数が違います";
            return Err(ModelError::InvalidSource { reason });
        }
        for material in &materials {
            check_material(material, textures.len())?;
        }
        Ok(Self {
            materials,
            textures,
            ..self.clone()
        })
    }
}
