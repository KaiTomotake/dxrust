use std::path::PathBuf;

use dxrust_core::{Error, math::Vector};

/// PMDかPMXとともに読み込むVMDのアニメーションの、1秒当たりのコマ数です。
///
/// 曲線で変わる動きと、IKと付与の結果を、この細かさのキーにします。アニメーションの時間は、どちらでも1秒が30です。
/// カメラの動きは、いつも1秒30コマです。
#[doc(alias = "DX_LOADMODEL_PMD_PMX_ANIMATION_FPSMODE_30")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PmdPmxAnimationFpsMode {
    /// 30コマ。
    #[default]
    Fps30,
    /// 60コマ。
    #[doc(alias = "DX_LOADMODEL_PMD_PMX_ANIMATION_FPSMODE_60")]
    Fps60,
}

/// モデルに記録された物理演算の情報の使い方です。[`LoadModelOptions::use_physics_mode`]で設定します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UsePhysicsMode {
    /// PMDとPMXでは、読み込むときに計算して、一緒に読み込むVMDのアニメーションに結果を加えます。
    ///
    /// アニメーションを再生するだけで、髪や服が動きます。VMDがなければ、物理演算の情報を使いません。
    /// 計算にかかる時間は、剛体とジョイントの個数と、動きの長さに比例します。200個ずつのモデルでは、1分の動きに数秒から
    /// 十数秒かかります。量が多すぎるときは、読み込みが[`ModelError::TooLarge`](crate::ModelError::TooLarge)になります。
    /// 上限はVMDのファイルごとで、上限まで使うと数分かかります。長い動きでは、[`UsePhysicsMode::RealTime`]を使ってください。
    /// 繰り返す動き(ファイル名の`L`)は、3回続けて計算するので、時間も量も3倍になります。
    /// [`LoadModelOptions::physics_calc_precision`]で細かく計算すると、上限も時間も、その倍率だけ増えます。
    /// MV1では、[`UsePhysicsMode::RealTime`]と同じです。
    #[default]
    #[doc(alias = "DX_LOADMODEL_PHYSICS_LOADCALC")]
    LoadCalc,
    /// 使いません。
    #[doc(alias = "DX_LOADMODEL_PHYSICS_DISABLE")]
    Disable,
    /// モデルに情報を残し、実行中に計算します。
    ///
    /// `dxrust`の`Dx::model_physics_calculation`を毎フレーム呼んで動かします。
    #[doc(alias = "DX_LOADMODEL_PHYSICS_REALTIME")]
    RealTime,
}

/// 読み込むときの物理演算で、1秒を分ける回数です。[`LoadModelOptions::physics_calc_precision`]で設定します。
///
/// 多いほど、速い動きや固いばねの計算が正確になります。計算にかかる時間は、回数に比例します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PhysicsCalcPrecision {
    /// 60回。
    #[default]
    Fps60,
    /// 120回。
    Fps120,
    /// 240回。
    Fps240,
    /// 480回。
    Fps480,
    /// 960回。
    Fps960,
    /// 1920回。
    Fps1920,
}

impl PhysicsCalcPrecision {
    /// 60分の1秒を分ける回数。
    pub(crate) fn division(self) -> u32 {
        1 << self as u32
    }
}

/// [`LoadModelOptions::disable_physics_name_words`]を使うVMDファイルです。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DisablePhysicsNameWordMode {
    /// 名前に`NP`が付いていないファイル。`NP`が付いたファイルでは、すべての剛体の物理演算を省きます。
    #[default]
    #[doc(alias = "DX_LOADMODEL_PHYSICS_DISABLENAMEWORD_ALWAYS")]
    Always,
    /// 名前に`NP`が付いたファイル。言葉を名前に含まない剛体は、`NP`が付いていても計算します。
    #[doc(alias = "DX_LOADMODEL_PHYSICS_DISABLENAMEWORD_DISABLEPHYSICSFILEONLY")]
    DisablePhysicsFileOnly,
}

/// 3Dモデルの読み込みと作成の設定です。
///
/// DxLibの`MV1SetLoadModel…`で変える設定をまとめたものです。既定値は[`LoadModelOptions::default`]です。
///
/// 全ての項目を無条件に使うわけではありません。どの形式で使うかは、項目ごとに記載しています。
#[derive(Debug, Clone, PartialEq)]
pub struct LoadModelOptions {
    /// 法線を計算し直すか。既定は`false`です。
    ///
    /// `false`でも、法線のないモデルと、法線の自動生成が指定されたモデルでは計算します。
    #[doc(alias = "MV1SetLoadModelReMakeNormal")]
    pub re_make_normal: bool,
    /// 法線を計算し直すとき、面の間を滑らかにする角度の上限。単位はラジアンで、既定は89.5度です。
    ///
    /// 隣り合う面の成す角がこの値以下なら、法線を滑らかにつなげます。
    #[doc(alias = "MV1SetLoadModelReMakeNormalSmoothingAngle")]
    pub re_make_normal_smoothing_angle: f32,
    /// フレームの拡大率と、拡大率のアニメーションを無視するか。既定は`false`です。
    #[doc(alias = "MV1SetLoadModelIgnoreScaling")]
    pub ignore_scaling: bool,
    /// 重複した頂点の位置を1つにまとめるか。既定は`false`です。
    #[doc(alias = "MV1SetLoadModelPositionOptimize")]
    pub position_optimize: bool,
    /// 隣り合う面が共有する辺で法線が違うとき、間を面積0の面で埋めるか。既定は`false`です。
    ///
    /// 影や輪郭線の隙間を防ぐ設定です。MV1ファイルの読み込みでは使いません。
    #[doc(alias = "MV1SetLoadModelNotEqNormalSide_AddZeroAreaPolygon")]
    pub not_eq_normal_side_add_zero_area_polygon: bool,
    /// アニメーションの1秒当たりのコマ数。既定は30です。PMDとPMXだけで使います。
    #[doc(alias = "MV1SetLoadModel_PMD_PMX_AnimationFPSMode")]
    pub pmd_pmx_animation_fps_mode: PmdPmxAnimationFpsMode,
    /// 一緒に読み込むVMDファイルのパス。既定は`None`です。PMDとPMXだけで使います。
    ///
    /// ファイルからは、モデルのファイルと同じ名前で探すVMDファイルより先に、アニメーションにします。
    /// `dance.vmd`なら、`dance000.vmd`から番号の順に続くファイルを探し、なければ`dance.vmd`を読みます。
    /// 名前の番号の後の`L`は、番号の順に探したファイルだけで、繰り返しの指定になります。
    #[doc(alias = "MV1SetLoadModelAnimFilePath")]
    #[doc(alias = "MV1SetLoadModelAnimFilePathWithStrLen")]
    pub anim_file_path: Option<PathBuf>,
    /// 1回の命令で複数のモデルを描く準備をするか。既定は`false`です。
    #[doc(alias = "MV1SetLoadModelUsePackDraw")]
    pub use_pack_draw: bool,
    /// 1つのトライアングルリストで使えるボーンの最大数。8から54までで、既定は54です。
    ///
    /// MV1ファイルの読み込みでは使いません。
    #[doc(alias = "MV1SetLoadModelTriangleListUseMaxBoneNum")]
    pub triangle_list_use_max_bone_num: usize,
    /// テクスチャの画像を読み込むか。既定は`true`です。
    #[doc(alias = "MV1SetLoadModelTextureLoad")]
    pub texture_load: bool,
    /// IKの計算を省くか。既定は`false`です。PMDとPMXだけで使います。
    ///
    /// PMXでは、別のボーンの動きを加える「付与」の計算も省きます。
    #[doc(alias = "MV1SetLoadModelIgnoreIK")]
    pub ignore_ik: bool,
    /// モデルに記録された物理演算の情報の使い方。既定は[`UsePhysicsMode::LoadCalc`]です。
    #[doc(alias = "MV1SetLoadModelUsePhysicsMode")]
    pub use_physics_mode: UsePhysicsMode,
    /// 物理演算の重力のY成分。既定は-122.5です。PMDとPMXだけで使います。
    ///
    /// 単位は、モデルの長さの単位毎秒毎秒です。MV1では、ファイルに記録された値を使います。
    #[doc(alias = "MV1SetLoadModelPhysicsWorldGravity")]
    #[doc(alias = "MV1GetLoadModelPhysicsWorldGravity")]
    pub physics_world_gravity: f32,
    /// 読み込むときの物理演算で、VMDファイルの名前の`G`の後の番号で選ぶ重力。既定は空です。
    ///
    /// `踊り000G1.vmd`なら、1番の要素を使います。要素のない番号では、重力がなくなります。
    #[doc(alias = "MV1SetLoadCalcPhysicsWorldGravity")]
    #[doc(alias = "MV1GetLoadCalcPhysicsWorldGravity")]
    pub load_calc_physics_world_gravity: Vec<Vector>,
    /// 読み込むときの物理演算の細かさ。既定は[`PhysicsCalcPrecision::Fps60`]です。
    #[doc(alias = "MV1SetLoadModelPhysicsCalcPrecision")]
    pub physics_calc_precision: PhysicsCalcPrecision,
    /// 読み込むときの物理演算で使わない剛体の名前に含まれる言葉。既定は空です。
    ///
    /// 言葉のどれかを名前に含む剛体と、それをつなぐジョイントを使いません。空の言葉は、すべての名前に含まれます。
    #[doc(alias = "MV1AddLoadModelDisablePhysicsNameWord")]
    #[doc(alias = "MV1AddLoadModelDisablePhysicsNameWordWithStrLen")]
    #[doc(alias = "MV1ResetLoadModelDisablePhysicsNameWord")]
    pub disable_physics_name_words: Vec<String>,
    /// [`disable_physics_name_words`](Self::disable_physics_name_words)を使うVMDファイル。
    /// 既定は[`DisablePhysicsNameWordMode::Always`]です。
    #[doc(alias = "MV1SetLoadModelDisablePhysicsNameWordMode")]
    pub disable_physics_name_word_mode: DisablePhysicsNameWordMode,
}

/// [`LoadModelOptions::physics_world_gravity`]の既定値。
const PHYSICS_WORLD_GRAVITY: f32 = -9.8 * 12.5;

/// [`LoadModelOptions::triangle_list_use_max_bone_num`]の最大値と既定値。
pub(crate) const USE_BONE_MAX_NUM: usize = 54;
/// [`LoadModelOptions::triangle_list_use_max_bone_num`]の最小値。
pub(crate) const USE_BONE_MIN_NUM: usize = 8;

impl Default for LoadModelOptions {
    fn default() -> Self {
        Self {
            re_make_normal: false,
            re_make_normal_smoothing_angle: 89.5_f32.to_radians(),
            ignore_scaling: false,
            position_optimize: false,
            not_eq_normal_side_add_zero_area_polygon: false,
            pmd_pmx_animation_fps_mode: PmdPmxAnimationFpsMode::default(),
            anim_file_path: None,
            use_pack_draw: false,
            triangle_list_use_max_bone_num: USE_BONE_MAX_NUM,
            texture_load: true,
            ignore_ik: false,
            use_physics_mode: UsePhysicsMode::default(),
            physics_world_gravity: PHYSICS_WORLD_GRAVITY,
            load_calc_physics_world_gravity: Vec::new(),
            physics_calc_precision: PhysicsCalcPrecision::default(),
            disable_physics_name_words: Vec::new(),
            disable_physics_name_word_mode: DisablePhysicsNameWordMode::default(),
        }
    }
}

impl LoadModelOptions {
    /// 値が受け付ける範囲にあるかを調べます。
    ///
    /// # Errors
    ///
    /// 次のときに[`Error::InvalidArgument`]を返します。
    ///
    /// - `re_make_normal_smoothing_angle`が0からπの範囲にない
    /// - `triangle_list_use_max_bone_num`が8から54の範囲にない
    /// - `physics_world_gravity`か`load_calc_physics_world_gravity`に、無限大か非数がある
    pub fn check(&self) -> Result<(), Error> {
        if !(0.0..=std::f32::consts::PI).contains(&self.re_make_normal_smoothing_angle) {
            return Err(Error::invalid_argument(
                "re_make_normal_smoothing_angle",
                "0からπまでにしてください",
            ));
        }
        if !(USE_BONE_MIN_NUM..=USE_BONE_MAX_NUM).contains(&self.triangle_list_use_max_bone_num) {
            return Err(Error::invalid_argument(
                "triangle_list_use_max_bone_num",
                "8から54までにしてください",
            ));
        }
        const FINITE: &str = "有限の値にしてください";
        if !self.physics_world_gravity.is_finite() {
            return Err(Error::invalid_argument("physics_world_gravity", FINITE));
        }
        let is_finite = |vector: &Vector| {
            [vector.x, vector.y, vector.z]
                .iter()
                .all(|value| value.is_finite())
        };
        if !self.load_calc_physics_world_gravity.iter().all(is_finite) {
            return Err(Error::invalid_argument(
                "load_calc_physics_world_gravity",
                FINITE,
            ));
        }
        Ok(())
    }
}
