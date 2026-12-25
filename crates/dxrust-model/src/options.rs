use std::path::PathBuf;

use dxrust_core::Error;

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
}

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
        Ok(())
    }
}
