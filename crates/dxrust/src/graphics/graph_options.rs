//! 画像の作成の設定。原典の`GSYS.CreateImage`に当たる。

use dxrust_core::{ColorU8, get_color};

use super::{render_target::ScreenOptions, surfaces::CUBE_MAP_SURFACE_NUM};

/// アルファを持たない画像で、透明にする色です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransColor {
    /// どの画素も不透明にします。描くときに透過を有効にしても、画像の全体を描きます。`SetUseTransColor(FALSE)`に当たります。
    ///
    /// アルファを持たない画像は、テクスチャもアルファを持ちません。
    #[doc(alias = "SetUseTransColor")]
    #[doc(alias = "SetUseAlphaTestGraphCreateFlag")]
    #[doc(alias = "GetUseAlphaTestGraphCreateFlag")]
    #[doc(alias = "SetUseAlphaTestFlag")]
    #[doc(alias = "GetUseAlphaTestFlag")]
    None,
    /// 指定した色を透明にします。アルファは比べません。`SetTransColor`に当たります。
    #[doc(alias = "SetTransColor")]
    #[doc(alias = "GetTransColor")]
    Color(ColorU8),
    /// 画像の左上の画素の色を透明にします。`SetLeftUpColorIsTransColorFlag(TRUE)`に当たります。
    ///
    /// キューブマップでは、最初の面の左上の画素の色を、すべての面で使います。
    #[doc(alias = "SetLeftUpColorIsTransColorFlag")]
    LeftUp,
}

impl Default for TransColor {
    /// 黒。
    fn default() -> Self {
        Self::Color(get_color(0, 0, 0))
    }
}

/// テクスチャの1画素のビット数です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[doc(alias = "DX_GRAPHICSIMAGE_FORMAT_3D_RGB16")]
pub enum GraphColorBitDepth {
    /// 16ビット。使うメモリは半分になりますが、色の段階が少なくなります。
    ///
    /// アルファを持つ画像は[`ColorData::ARGB4`](crate::ColorData::ARGB4)、透過色を使う画像は
    /// [`ColorData::A1R5G5B5`](crate::ColorData::A1R5G5B5)、ほかの画像は
    /// [`ColorData::R5G6B5`](crate::ColorData::R5G6B5)のテクスチャになります。
    Bit16,
    /// 32ビット。
    #[default]
    Bit32,
}

/// 画像の作成の設定です。DxLibの`SetUse…GraphCreateFlag`などの、大域的な設定に当たります。
///
/// [`Dx::load_graph_with_options`](crate::Dx::load_graph_with_options)、
/// [`Dx::create_graph`](crate::Dx::create_graph)、
/// [`Dx::make_graph_with_options`](crate::Dx::make_graph_with_options)などに渡します。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{GraphOptions, TransColor, get_color};
///
/// let options = GraphOptions {
///     trans_color: TransColor::Color(get_color(255, 0, 255)),
///     ..Default::default()
/// };
/// let player = dx.load_graph_with_options("player.bmp", &options)?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GraphOptions {
    /// アルファを持たない画像で、透明にする色。既定値は黒です。
    ///
    /// アルファを持つ画像、アルファマスクを使う画像、[`blend_graph`](Self::blend_graph)の画像では、
    /// [`trans_color_graph`](Self::trans_color_graph)が`true`のときだけ使います。
    /// 成分ごとの大きさが同じ形式([`ColorData::Channels`](crate::ColorData::Channels))の画像でも同じです。
    pub trans_color: TransColor,
    /// `true`なら、透過色の画素を、透明にしたうえで、隣の画素の色に置き換えます。
    /// 拡大や回転をしたときに、透過色が縁ににじむのを防ぎます。`SetUseTransColorGraphCreateFlag`に当たります。
    ///
    /// 上下左右に透過色でない画素があれば、下、右、左、上の順に選びます。
    /// 画像は、アルファを持つ画像になります。元のアルファがあれば、透過色でない画素ではそれを保ちます。
    /// 1成分は8ビットになり、ミップマップは使いません。
    /// アルファマスクか[`blend_graph`](Self::blend_graph)を使うときは、色だけを置き換えます。アルファはそちらで決まります。
    /// [`trans_color`](Self::trans_color)が[`TransColor::None`]なら、効果はありません。
    #[doc(alias = "SetUseTransColorGraphCreateFlag")]
    pub trans_color_graph: bool,
    /// `true`なら、[`Dx::make_graph_with_options`](crate::Dx::make_graph_with_options)で、アルファを不透明度として
    /// 使う画像を作ります。`SetUseAlphaChannelGraphCreateFlag`に当たります。
    ///
    /// ほかの関数では使いません。画像にアルファがあるかで決まります。
    #[doc(alias = "SetUseAlphaChannelGraphCreateFlag")]
    #[doc(alias = "GetUseAlphaChannelGraphCreateFlag")]
    #[doc(alias = "SetUseGraphAlphaChannel")]
    #[doc(alias = "GetUseGraphAlphaChannel")]
    pub alpha_channel: bool,
    /// `true`なら、ブレンド画像を作ります。`SetUseBlendGraphCreateFlag`に当たります。
    ///
    /// 赤の成分をアルファにします。元のアルファとアルファマスクは使いません。
    /// [`color_bit_depth`](Self::color_bit_depth)は、[`GraphColorBitDepth::Bit32`]とみなします。
    #[doc(alias = "SetUseBlendGraphCreateFlag")]
    #[doc(alias = "GetUseBlendGraphCreateFlag")]
    #[doc(alias = "LoadBlendGraph")]
    #[doc(alias = "LoadBlendGraphWithStrLen")]
    #[doc(alias = "CreateBlendGraphFromSoftImage")]
    pub blend_graph: bool,
    /// `true`なら、赤、緑、青にアルファを掛けた画像にします。`BlendMode::Pma…`で描くための画像です。
    ///
    /// アルファマスクや透過色から作ったアルファも掛けるため、透過色の画素は、赤、緑、青も0になります。
    /// 画像は、アルファを持つ画像になります。1成分は8ビットになります。アルファも透過色もない画像は変えません。
    /// [`draw_valid`](Self::draw_valid)でアルファを持たない画像にするときも、色にアルファを掛けます。
    #[doc(alias = "SetUsePremulAlphaConvertLoad")]
    pub premul_alpha: bool,
    /// テクスチャの1画素のビット数。`SetCreateGraphColorBitDepth`に当たります。
    ///
    /// 圧縮したまま使う画像と、1成分が8ビットでない画像、1成分と2成分の画像では使いません。
    /// 16ビットのテクスチャを扱えないデバイスでは、32ビットにします。
    /// ミップマップを持つ16ビットの画像だけを扱えないデバイスもあります。
    #[doc(alias = "SetCreateGraphColorBitDepth")]
    #[doc(alias = "GetCreateGraphColorBitDepth")]
    #[doc(alias = "SetGraphColorBitDepth")]
    #[doc(alias = "GetGraphColorBitDepth")]
    pub color_bit_depth: GraphColorBitDepth,
    /// `true`なら、6つの面を持つキューブマップを作ります。`SetCubeMapTextureCreateFlag`に当たります。
    ///
    /// 画像は、6つの面を持つ[`TextureImage`](crate::TextureImage)か、キューブマップのDDSでなければなりません。
    /// `false`なら、キューブマップの最初の面だけを使います。
    /// アルファマスクがあれば、6つの面に同じものを使います。
    /// キューブマップは、[`Dx::draw_graph`](crate::Dx::draw_graph)などの2次元の描画では使えません。
    #[doc(alias = "SetCubeMapTextureCreateFlag")]
    #[doc(alias = "GetCubeMapTextureCreateFlag")]
    pub cube_map: bool,
    /// `true`(既定値)なら、名前の拡張子の前に`_a`を付けたファイルを探し、アルファマスクとして読み込みます。
    /// `SetUseAlphaImageLoadFlag`に当たります。
    ///
    /// 画像ファイルの名前を渡したときだけ使います。
    #[doc(alias = "SetUseAlphaImageLoadFlag")]
    pub alpha_image_load: bool,
    /// `true`なら、画像とアルファマスクの左右を反転します。`LoadReverseGraph`に当たります。
    ///
    /// ほかの設定は、反転した画像に適用します。[`TransColor::LeftUp`]は、反転した後の左上の色です。
    /// 圧縮形式の画像は、展開して使います。[`Dx::make_graph_with_options`](crate::Dx::make_graph_with_options)では使いません。
    #[doc(alias = "LoadReverseGraph")]
    #[doc(alias = "LoadReverseGraphWithStrLen")]
    #[doc(alias = "LoadReverseDivGraph")]
    #[doc(alias = "LoadReverseDivGraphWithStrLen")]
    #[doc(alias = "LoadReverseDivGraphF")]
    #[doc(alias = "LoadReverseDivGraphFWithStrLen")]
    #[doc(alias = "ReloadReverseGraph")]
    #[doc(alias = "ReloadReverseGraphWithStrLen")]
    #[doc(alias = "ReloadReverseDivGraph")]
    #[doc(alias = "ReloadReverseDivGraphWithStrLen")]
    #[doc(alias = "ReloadReverseDivGraphF")]
    #[doc(alias = "ReloadReverseDivGraphFWithStrLen")]
    pub reverse: bool,
    /// `Some`なら、[`Dx::set_draw_screen`](crate::Dx::set_draw_screen)で描画先にできる画像を作ります。
    /// `SetDrawValidGraphCreateFlag`に当たります。
    ///
    /// 透過の扱いは[`ScreenOptions::alpha_channel`]で、形式は[`ScreenOptions::channel_format`]で決まります。
    /// [`alpha_channel`](Self::alpha_channel)と、[`GraphColorBitDepth::Bit16`]によるアルファを持つ形式は使いません。
    /// 画像ファイルを読み込むときは、圧縮形式の画像を展開し、ファイルのミップマップは使いません。
    #[doc(alias = "SetDrawValidGraphCreateFlag")]
    #[doc(alias = "GetDrawValidGraphCreateFlag")]
    #[doc(alias = "SetDrawValidFlagOf3DGraph")]
    pub draw_valid: Option<ScreenOptions>,
}

impl Default for GraphOptions {
    fn default() -> Self {
        Self {
            trans_color: TransColor::default(),
            trans_color_graph: false,
            alpha_channel: false,
            blend_graph: false,
            premul_alpha: false,
            color_bit_depth: GraphColorBitDepth::default(),
            cube_map: false,
            alpha_image_load: true,
            reverse: false,
            draw_valid: None,
        }
    }
}

impl GraphOptions {
    /// 透過色の画素を、隣の画素の色に置き換えるか。
    pub(super) fn spreads_trans_color(&self) -> bool {
        self.trans_color_graph && self.trans_color != TransColor::None
    }

    /// 作る面の数。
    pub(super) fn surface_num(&self) -> u32 {
        if self.cube_map {
            CUBE_MAP_SURFACE_NUM
        } else {
            1
        }
    }
}
