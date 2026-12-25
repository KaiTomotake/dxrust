use std::ops::Range;

use dxrust_core::{
    ColorF,
    ColorU8,
    math::{Matrix, Quaternion, RotationOrder, Vector},
};

use super::{
    AddressMode,
    CompareFunction,
    DrawBlendMode,
    FilterMode,
    LayerBlendType,
    MaterialBlendType,
    MaterialType,
    MeshCulling,
    ModelLightType,
    RigidBodyShape,
    RigidBodyType,
};

/// 読み込んだ3Dモデルの内容です。同じファイルから複製したモデルが共有します。DxLibの`MV1_MODEL_BASE`に当たります。
///
/// 要素どうしの参照は、配列の番号で表します。番号の表す要素が必ずあることは、このクレートが保証します。
/// そのため、内容は、このクレートの関数でだけ変えられます。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelData {
    pub(crate) name: String,
    pub(crate) right_hand: bool,
    pub(crate) material_number_order_draw: bool,
    pub(crate) frames: Vec<Frame>,
    pub(crate) meshes: Vec<Mesh>,
    pub(crate) triangle_lists: Vec<TriangleList>,
    pub(crate) materials: Vec<Material>,
    pub(crate) textures: Vec<Texture>,
    pub(crate) lights: Vec<ModelLight>,
    pub(crate) skin_bones: Vec<SkinBone>,
    pub(crate) shapes: Vec<Shape>,
    pub(crate) anim_sets: Vec<AnimSet>,
    pub(crate) physics: Option<Physics>,
}

impl ModelData {
    /// モデルの名前。ファイルから読み込んだときは、拡張子を除いたファイル名です。
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 右手座標系のモデルか。
    pub fn right_hand(&self) -> bool {
        self.right_hand
    }

    /// 材質の番号が小さいメッシュから描くか。
    pub fn material_number_order_draw(&self) -> bool {
        self.material_number_order_draw
    }

    /// フレーム。親の後に子孫が続く順に並びます。
    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }

    /// メッシュ。同じフレームのメッシュは、連続して並びます。
    pub fn meshes(&self) -> &[Mesh] {
        &self.meshes
    }

    /// トライアングルリスト。同じメッシュのものは、連続して並びます。
    pub fn triangle_lists(&self) -> &[TriangleList] {
        &self.triangle_lists
    }

    /// 材質。
    pub fn materials(&self) -> &[Material] {
        &self.materials
    }

    /// テクスチャ。
    pub fn textures(&self) -> &[Texture] {
        &self.textures
    }

    /// ライト。
    pub fn lights(&self) -> &[ModelLight] {
        &self.lights
    }

    /// スキニングに使うボーン。
    pub fn skin_bones(&self) -> &[SkinBone] {
        &self.skin_bones
    }

    /// シェイプ。同じフレームのシェイプは、連続して並びます。
    pub fn shapes(&self) -> &[Shape] {
        &self.shapes
    }

    /// アニメーションのまとまり。
    pub fn anim_sets(&self) -> &[AnimSet] {
        &self.anim_sets
    }

    /// 物理演算の情報。
    pub fn physics(&self) -> Option<&Physics> {
        self.physics.as_ref()
    }

    /// `index`番目のフレームの直接の子の番号を、順に返します。
    ///
    /// # Panics
    ///
    /// `index`のフレームがないとき。
    pub fn children(&self, index: usize) -> impl Iterator<Item = usize> {
        siblings(
            &self.frames,
            index + 1..index + 1 + self.frames[index].total_child_num,
        )
    }

    /// 最上位のフレームの番号を、順に返します。
    pub fn top_frames(&self) -> impl Iterator<Item = usize> {
        siblings(&self.frames, 0..self.frames.len())
    }
}

/// `range`のうち、最も浅い階層のフレームの番号を順に返す。
fn siblings(frames: &[Frame], range: Range<usize>) -> impl Iterator<Item = usize> {
    let mut next = range.start;
    std::iter::from_fn(move || {
        let current = next;
        (current < range.end).then(|| {
            next += 1 + frames[current].total_child_num;
            current
        })
    })
}

/// フレーム(階層を作る節)です。
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// 名前。
    pub name: String,
    /// 親のフレームの番号。最上位なら`None`です。
    pub parent: Option<usize>,
    /// 子孫のフレームの数。子孫は、このフレームの直後に並びます。
    pub total_child_num: usize,
    /// 平行移動。
    pub translate: Vector,
    /// 拡大率。
    pub scale: Vector,
    /// 各軸の回転。単位はラジアンです。
    pub rotate: Vector,
    /// 回転する順序。
    pub rotate_order: RotationOrder,
    /// 記録されていたクォータニオンの回転。
    pub quaternion: Quaternion,
    /// 初期状態で表示するか。
    pub visible: bool,
    /// 親の変換を無視するか。
    pub ignore_parent_transform: bool,
    /// [`Self::rotate`]の前の回転。
    pub pre_rotate: Option<Vector>,
    /// [`Self::rotate`]の後の回転。
    pub post_rotate: Option<Vector>,
    /// 法線を自動で作るとき、面の間を滑らかにする角度の上限。
    pub smoothing_angle: f32,
    /// 法線を自動で作るか。
    pub auto_create_normal: bool,
    /// このフレームのメッシュの番号の範囲。
    pub meshes: Range<usize>,
    /// このフレームのシェイプの番号の範囲。
    pub shapes: Range<usize>,
    /// このフレームのメッシュが使う、[`ModelData::skin_bones`]の番号。
    pub use_skin_bones: Vec<usize>,
    /// このフレームのライトの番号。
    pub light: Option<usize>,
    /// 頂点の位置。
    pub positions: Vec<Position>,
    /// 頂点の位置に付く、全てのボーンの重み。
    pub bone_weights: Vec<BoneWeight>,
    /// 頂点の法線。
    pub normals: Vec<Normal>,
    /// [`Normal::tangent`]と[`Normal::binormal`]が有効か。
    pub has_tangent_binormal: bool,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            name: String::new(),
            parent: None,
            total_child_num: 0,
            translate: Vector::default(),
            scale: Vector::new(1.0, 1.0, 1.0),
            rotate: Vector::default(),
            rotate_order: RotationOrder::Xyz,
            quaternion: Quaternion::new(0.0, 0.0, 0.0, 0.0),
            visible: true,
            ignore_parent_transform: false,
            pre_rotate: None,
            post_rotate: None,
            smoothing_angle: std::f32::consts::FRAC_PI_2 - 0.05,
            auto_create_normal: false,
            meshes: 0..0,
            shapes: 0..0,
            use_skin_bones: Vec::new(),
            light: None,
            positions: Vec::new(),
            bone_weights: Vec::new(),
            normals: Vec::new(),
            has_tangent_binormal: false,
        }
    }
}

impl Frame {
    /// 位置に付くボーンの重みを返します。
    pub fn weights(&self, position: &Position) -> &[BoneWeight] {
        &self.bone_weights[position.weights.clone()]
    }

    /// 位置に影響するボーンの、[`Self::use_skin_bones`]での番号と、合計が1になる影響の強さを返します。
    ///
    /// 最初の`max_num`個の影響のうち、強さが正の有限の値のものだけを使います。1つもなければ、`default`のボーンだけの影響にします。
    pub fn blend_weights(
        &self,
        position: &Position,
        max_num: usize,
        default: usize,
    ) -> impl Iterator<Item = (usize, f64)> + Clone {
        let weights = (self.weights(position).iter())
            .take(max_num)
            .filter(|weight| weight.weight.is_finite() && weight.weight > 0.0)
            .map(|weight| (weight.bone, f64::from(weight.weight)));
        let total: f64 = weights.clone().map(|(_, weight)| weight).sum();
        let default = (total == 0.0).then_some((default, 1.0));
        weights
            .map(move |(bone, weight)| (bone, weight / total))
            .chain(default)
    }

    /// 1つの位置が使うボーンの数の最大値を返します。
    pub fn max_bone_blend_num(&self) -> usize {
        self.positions
            .iter()
            .map(|position| position.weights.len())
            .max()
            .unwrap_or_default()
    }
}

/// 頂点の位置です。
#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    /// 位置。
    pub position: Vector,
    /// [`Frame::bone_weights`]のうち、この位置の重みの範囲。
    pub weights: Range<usize>,
}

/// ボーンと、その影響の強さです。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoneWeight {
    /// [`Frame::use_skin_bones`]の要素の番号。
    pub bone: usize,
    /// 影響の強さ。
    pub weight: f32,
}

/// 頂点の法線です。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Normal {
    /// 法線。
    pub normal: Vector,
    /// 接線。
    pub tangent: Vector,
    /// 従法線。
    pub binormal: Vector,
}

/// メッシュ(材質が同じ面の集まり)です。
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    /// このメッシュを持つフレームの番号。
    pub frame: usize,
    /// 材質の番号。
    pub material: usize,
    /// 初期状態で表示するか。
    pub visible: bool,
    /// 描かない面の向き。
    pub back_culling: MeshCulling,
    /// 材質の代わりに、頂点のディフューズカラーを使うか。
    pub use_vertex_diffuse_color: bool,
    /// 材質の代わりに、頂点のスペキュラカラーを使うか。
    pub use_vertex_specular_color: bool,
    /// 不透明でないディフューズカラーの頂点があるか。
    pub not_one_diffuse_alpha: bool,
    /// シェイプで変形するか。
    pub shape: bool,
    /// 1つの頂点が持つテクスチャ座標の組の数。
    pub uv_set_num: usize,
    /// 頂点。
    pub vertices: Vec<MeshVertex>,
    /// テクスチャ座標。頂点ごとに[`Self::uv_set_num`]組ずつ並びます。
    pub uvs: Vec<[f32; 2]>,
    /// このメッシュのトライアングルリストの番号の範囲。
    pub triangle_lists: Range<usize>,
    /// 面。トライアングルリストの順に並びます。
    pub faces: Vec<MeshFace>,
}

impl Mesh {
    /// `vertex`番目の頂点の、全てのテクスチャ座標を返します。
    ///
    /// # Panics
    ///
    /// `vertex`の頂点がないとき。
    pub fn vertex_uvs(&self, vertex: usize) -> &[[f32; 2]] {
        &self.uvs[vertex * self.uv_set_num..][..self.uv_set_num]
    }
}

/// メッシュの頂点です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshVertex {
    /// [`Frame::positions`]の番号。
    pub position: u32,
    /// [`Frame::normals`]の番号。
    pub normal: u32,
    /// ディフューズカラー。
    pub diffuse: ColorU8,
    /// スペキュラカラー。
    pub specular: ColorU8,
    /// 輪郭線の太さの倍率。
    pub toon_outline_scale: f32,
}

/// メッシュの三角形です。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeshFace {
    /// この面を描くトライアングルリストの、メッシュの中での番号。
    pub triangle_list: usize,
    /// [`Mesh::vertices`]の番号。
    pub vertices: [u32; 3],
}

/// トライアングルリスト(1回の命令で描く面の集まり)です。
#[derive(Debug, Clone, PartialEq)]
pub struct TriangleList {
    /// このトライアングルリストを持つメッシュの番号。
    pub mesh: usize,
    /// 頂点の種類。
    pub vertex_type: VertexType,
    /// 使う頂点の、[`Mesh::vertices`]の番号。
    pub mesh_vertices: Vec<u32>,
    /// 面を作る頂点の、[`Self::mesh_vertices`]の番号。3つで1つの面です。
    pub indices: Vec<u16>,
}

/// トライアングルリストの頂点の種類です。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VertexType {
    /// スキニングをしない。
    Normal,
    /// 1つの頂点が、最大4つのボーンを使う。
    Skin4Bone {
        /// 使うボーンの、[`Frame::use_skin_bones`]の番号。
        bones: Vec<usize>,
    },
    /// 1つの頂点が、最大8つのボーンを使う。
    Skin8Bone {
        /// 使うボーンの、[`Frame::use_skin_bones`]の番号。
        bones: Vec<usize>,
    },
    /// ボーンの数に上限がない。
    SkinFreeBone {
        /// 1つの頂点が使うボーンの最大数。
        max_bone_num: usize,
    },
}

/// 材質です。
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    /// 名前。
    pub name: String,
    /// ディフューズカラー。
    pub diffuse: ColorF,
    /// アンビエントカラー。
    pub ambient: ColorF,
    /// スペキュラカラー。
    pub specular: ColorF,
    /// エミッシブカラー。
    pub emissive: ColorF,
    /// スペキュラの鋭さ。
    pub power: f32,
    /// ディフューズマップ。
    pub diffuse_layers: Vec<MaterialLayer>,
    /// スペキュラマップ。
    pub specular_layers: Vec<MaterialLayer>,
    /// 法線マップ。
    pub normal_layers: Vec<MaterialLayer>,
    /// エミッシブマップ。
    pub emissive_layers: Vec<MaterialLayer>,
    /// スペキュラの鋭さのマップ。
    pub shininess_layers: Vec<MaterialLayer>,
    /// 反射の強さのマップ。
    pub reflection_factor_layers: Vec<MaterialLayer>,
    /// アルファテスト。使わないなら`None`です。
    pub alpha_test: Option<AlphaTest>,
    /// 描画先との合成方法。
    pub draw_blend_mode: DrawBlendMode,
    /// 合成の強さ。
    pub draw_blend_param: i32,
    /// トゥーンの設定と材質の種類。
    pub toon: MaterialToon,
}

impl Default for Material {
    /// 白いディフューズカラーを持ち、アルファブレンドで描く材質を作ります。ほかの色は黒です。
    fn default() -> Self {
        let black = ColorF::new(0.0, 0.0, 0.0, 0.0);
        Self {
            name: String::new(),
            diffuse: ColorF::new(1.0, 1.0, 1.0, 1.0),
            ambient: black,
            specular: black,
            emissive: black,
            power: 0.0,
            diffuse_layers: Vec::new(),
            specular_layers: Vec::new(),
            normal_layers: Vec::new(),
            emissive_layers: Vec::new(),
            shininess_layers: Vec::new(),
            reflection_factor_layers: Vec::new(),
            alpha_test: None,
            draw_blend_mode: DrawBlendMode::Alpha,
            draw_blend_param: 255,
            toon: MaterialToon::default(),
        }
    }
}

/// 1つの種類のマップに重ねられるテクスチャの最大数です。
pub const MATERIAL_LAYER_MAX_NUM: usize = 8;

/// 材質に重ねるテクスチャです。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaterialLayer {
    /// テクスチャの番号。
    pub texture: Option<usize>,
    /// 下の層との合成方法。
    pub blend_type: LayerBlendType,
}

/// アルファテストの設定です。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlphaTest {
    /// 比較方法。
    pub function: CompareFunction,
    /// 比較の基準。
    pub reference: i32,
}

/// トゥーンのグラデーションに使うテクスチャです。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GradTexture {
    /// ライブラリが持つ、標準のテクスチャ。
    #[default]
    Default,
    /// ライブラリが持つ、暗い色から明るい色へ滑らかに変わるテクスチャ。
    Gradation,
    /// モデルのテクスチャの番号。
    Texture(usize),
}

/// 材質の種類と、トゥーンの設定です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialToon {
    /// 材質の種類。
    pub material_type: MaterialType,
    /// ディフューズのグラデーションのテクスチャ。
    pub diffuse_grad_texture: GradTexture,
    /// スペキュラのグラデーションのテクスチャ。
    pub specular_grad_texture: GradTexture,
    /// ディフューズのグラデーションの合成方法。
    pub diffuse_grad_blend_type: MaterialBlendType,
    /// スペキュラのグラデーションの合成方法。
    pub specular_grad_blend_type: MaterialBlendType,
    /// スフィアマップのテクスチャの番号。
    pub sphere_map_texture: Option<usize>,
    /// スフィアマップの合成方法。
    pub sphere_map_blend_type: MaterialBlendType,
    /// 輪郭線の太さ。
    pub outline_width: f32,
    /// 輪郭線の、画面上での太さ。
    pub outline_dot_width: f32,
    /// 輪郭線の色。
    pub outline_color: ColorF,
}

impl Default for MaterialToon {
    fn default() -> Self {
        Self {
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
        }
    }
}

/// モデルが使うテクスチャの情報です。
#[derive(Debug, Clone, PartialEq)]
pub struct Texture {
    /// 名前。
    pub name: String,
    /// 色の画像ファイルのパス。
    pub color_file_path: Option<String>,
    /// アルファの画像ファイルのパス。
    pub alpha_file_path: Option<String>,
    /// 色の画像が高さを表すとき、隣の画素との距離。
    pub bump_image_next_pixel_length: Option<f32>,
    /// U方向の範囲の外の扱い。
    pub address_mode_u: AddressMode,
    /// V方向の範囲の外の扱い。
    pub address_mode_v: AddressMode,
    /// 拡大縮小の方法。
    pub filter_mode: FilterMode,
    /// 画像を180度回転するか。上下と左右の両方を反転する。
    pub reverse: bool,
    /// アルファが全て0の32ビットのBMPを、不透明として扱うか。
    pub bmp32_all_zero_alpha_to_xrgb8: bool,
    /// UとVに掛ける倍率。
    pub scale: [f32; 2],
}

/// モデルが持つライトです。
#[derive(Debug, Clone, PartialEq)]
pub struct ModelLight {
    /// 名前。
    pub name: String,
    /// ライトを持つフレームの番号。
    pub frame: usize,
    /// 種類。
    pub light_type: ModelLightType,
    /// ディフューズカラー。
    pub diffuse: ColorF,
    /// スペキュラカラー。
    pub specular: ColorF,
    /// アンビエントカラー。
    pub ambient: ColorF,
    /// 届く距離。
    pub range: f32,
    /// スポットライトの、内側から外側への減衰。
    pub falloff: f32,
    /// 距離による減衰の係数。
    pub attenuation: [f32; 3],
    /// スポットライトの内側の円錐の角度。
    pub theta: f32,
    /// スポットライトの外側の円錐の角度。
    pub phi: f32,
}

/// スキニングに使うボーンです。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkinBone {
    /// ボーンになるフレームの番号。
    pub frame: usize,
    /// モデルの座標を、ボーンの座標に変える行列。
    pub model_local_matrix: Matrix,
}

/// シェイプ(頂点の位置の変化の組)です。
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// 名前。
    pub name: String,
    /// このシェイプを持つフレームの番号。
    pub frame: usize,
    /// 変形するメッシュと、その頂点。
    pub meshes: Vec<ShapeMesh>,
}

/// シェイプで変形するメッシュです。
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeMesh {
    /// メッシュの番号。
    pub mesh: usize,
    /// 変形する頂点。
    pub vertices: Vec<ShapeVertex>,
}

/// シェイプで動く頂点です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeVertex {
    /// [`Mesh::vertices`]の番号。
    pub vertex: u32,
    /// 位置に足す値。
    pub position: Vector,
    /// 法線に足す値。
    pub normal: Vector,
}

/// アニメーションのまとまりです。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AnimSet {
    /// 名前。
    pub name: String,
    /// 全体の時間。
    pub max_time: f32,
    /// 元の状態に加算するか。
    pub is_add: bool,
    /// 行列を線形に補間するか。
    pub is_matrix_linear_blend: bool,
    /// 繰り返すか。
    pub is_loop: bool,
    /// フレームごとのアニメーション。
    pub anims: Vec<Anim>,
}

/// 1つのフレームのアニメーションです。
#[derive(Debug, Clone, PartialEq)]
pub struct Anim {
    /// 動かすフレームの番号。
    pub frame: usize,
    /// 全体の時間。
    pub max_time: f32,
    /// 回転する順序。
    pub rotate_order: RotationOrder,
    /// 値の種類ごとのキー。
    pub key_sets: Vec<AnimKeySet>,
}

/// アニメーションの1つの値の、全ての時刻のキーです。
#[derive(Debug, Clone, PartialEq)]
pub struct AnimKeySet {
    /// 動かす値。
    pub target: AnimTarget,
    /// キーの時刻。
    pub times: AnimTimes,
    /// キーの値。
    pub keys: AnimKeys,
}

impl AnimKeySet {
    /// `index`番目のキーの時刻を返します。
    pub fn time(&self, index: usize) -> Option<f32> {
        (index < self.keys.len()).then(|| match &self.times {
            AnimTimes::Unit { start, unit } => start + unit * index as f32,
            AnimTimes::Keys(times) => times[index],
        })
    }
}

/// アニメーションで動かす値です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnimTarget {
    /// 回転。
    Rotate,
    /// X軸の回転。
    RotateX,
    /// Y軸の回転。
    RotateY,
    /// Z軸の回転。
    RotateZ,
    /// 拡大率。
    Scale,
    /// X方向の拡大率。
    ScaleX,
    /// Y方向の拡大率。
    ScaleY,
    /// Z方向の拡大率。
    ScaleZ,
    /// 平行移動。
    Translate,
    /// X方向の平行移動。
    TranslateX,
    /// Y方向の平行移動。
    TranslateY,
    /// Z方向の平行移動。
    TranslateZ,
    /// 変換行列。
    Matrix,
    /// シェイプの強さ。値は、フレームの中でのシェイプの番号です。
    Shape(usize),
    /// その他。
    Other,
}

impl AnimTarget {
    /// 拡大率か。
    pub(crate) const fn is_scale(self) -> bool {
        matches!(
            self,
            Self::Scale | Self::ScaleX | Self::ScaleY | Self::ScaleZ
        )
    }

    /// 回転か。
    pub(crate) const fn is_rotate(self) -> bool {
        matches!(
            self,
            Self::Rotate | Self::RotateX | Self::RotateY | Self::RotateZ
        )
    }
}

/// キーの時刻です。
#[derive(Debug, Clone, PartialEq)]
pub enum AnimTimes {
    /// 一定の間隔。
    Unit {
        /// 最初のキーの時刻。
        start: f32,
        /// キーの間隔。
        unit: f32,
    },
    /// キーごとの時刻。
    Keys(Vec<f32>),
}

/// キーの値です。
#[derive(Debug, Clone, PartialEq)]
pub enum AnimKeys {
    /// 1つの値。
    Linear(Vec<f32>),
    /// 次のキーの時刻まで変わらない、1つの値。
    ///
    /// DxLibが値を記録しない形式なので、MV1ファイルには[`Self::Linear`]として保存します。
    Flat(Vec<f32>),
    /// ベクトル。
    Vector(Vec<Vector>),
    /// Xファイルの向きのクォータニオン。[`Quaternion`]とは逆の向きに回転します。
    QuaternionX(Vec<Quaternion>),
    /// VMDファイルの向きのクォータニオン。[`Quaternion`]と同じ向きに回転します。
    QuaternionVmd(Vec<Quaternion>),
    /// 行列。
    Matrix4x4(Vec<Matrix>),
}

impl AnimKeys {
    /// キーの数。
    pub fn len(&self) -> usize {
        match self {
            Self::Linear(keys) | Self::Flat(keys) => keys.len(),
            Self::Vector(keys) => keys.len(),
            Self::QuaternionX(keys) | Self::QuaternionVmd(keys) => keys.len(),
            Self::Matrix4x4(keys) => keys.len(),
        }
    }

    /// キーがないか。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn clear(&mut self) {
        match self {
            Self::Linear(keys) | Self::Flat(keys) => keys.clear(),
            Self::Vector(keys) => keys.clear(),
            Self::QuaternionX(keys) | Self::QuaternionVmd(keys) => keys.clear(),
            Self::Matrix4x4(keys) => keys.clear(),
        }
    }
}

/// 物理演算の情報です。
#[derive(Debug, Clone, PartialEq)]
pub struct Physics {
    /// 重力。
    pub world_gravity: f32,
    /// 剛体。
    pub rigid_bodies: Vec<RigidBody>,
    /// 剛体をつなぐジョイント。
    pub joints: Vec<Joint>,
}

/// 剛体です。
#[derive(Debug, Clone, PartialEq)]
pub struct RigidBody {
    /// 名前。
    pub name: String,
    /// 対応するフレームの番号。
    pub target_frame: Option<usize>,
    /// 衝突のグループの番号。
    pub group_index: i32,
    /// 衝突するグループのビット。
    pub group_target: u32,
    /// 形。
    pub shape: RigidBodyShape,
    /// 幅、高さ、奥行き。
    pub size: Vector,
    /// 位置。
    pub position: Vector,
    /// 回転。単位はラジアンです。
    pub rotation: Vector,
    /// 質量。
    pub weight: f32,
    /// 移動の減衰。
    pub position_damping: f32,
    /// 回転の減衰。
    pub rotation_damping: f32,
    /// 反発力。
    pub recoil: f32,
    /// 摩擦力。
    pub friction: f32,
    /// 動かし方。
    pub body_type: RigidBodyType,
    /// 結果をボーンに反映しないか。
    pub no_copy_to_bone: bool,
}

/// 2つの剛体をつなぐジョイントです。
#[derive(Debug, Clone, PartialEq)]
pub struct Joint {
    /// 名前。
    pub name: String,
    /// つなぐ剛体の番号。
    pub rigid_body_a: Option<usize>,
    /// つなぐ、もう1つの剛体の番号。
    pub rigid_body_b: Option<usize>,
    /// 位置。
    pub position: Vector,
    /// 回転。単位はラジアンです。
    pub rotation: Vector,
    /// 移動の制限の、下限と上限。
    pub constrain_position: [Vector; 2],
    /// 回転の制限の、下限と上限。
    pub constrain_rotation: [Vector; 2],
    /// 移動のばねの強さ。
    pub spring_position: Vector,
    /// 回転のばねの強さ。
    pub spring_rotation: Vector,
}
