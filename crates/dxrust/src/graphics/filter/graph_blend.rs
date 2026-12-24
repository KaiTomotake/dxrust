//! 2つの画像の合成。計算は`shaders/graph_blend.hlsl`にある。
//!
//! 結果の書き込みは、フィルターと同じ`Graphics::draw_filter`で行う。

use std::rc::Rc;

use dxrust_core::ImageError;

use super::{
    super::{
        batch::EffectConstants,
        device::FeatureLevel,
        graph::{Graph, GraphResource, image_error},
        render_target::DrawScreen,
        shader::{EffectFile, EffectShader},
        state::{DrawMode, DrawState, SamplerKey},
    },
    FilterDest,
    Pass,
    Region,
    SubTexture,
    check_not_cube_map,
    clip,
    edges,
};
use crate::{Dx, Error, Rect};

/// 最も近い画素を選ぶときに、読む位置をずらす画素の数の上限。シェーダーの計算の誤差より大きくする。
///
/// 境界の手前の、これより近い位置でも、右か下の画素を選ぶ。
const NEAREST_BIAS: f64 = 1.0 / 128.0;

/// ブレンド画像がテクスチャの全体のときに、読む位置を収める範囲。画像の大きさの何倍まで外側を許すか。
///
/// 極端な座標を収めるために使う。機能レベル9.1が扱える繰り返しの上限(128)より小さくする。
/// これより外側を縮小して読むと、最も大きいミップマップの端の色になる。
const MAX_REPEAT: f32 = 100.0;

/// 2つの画像を合成する方法です。[`Dx::graph_blend`]などに渡します。DxLibの`DX_GRAPH_BLEND_…`に当たります。
///
/// 元の画像の色を`S`、ブレンド画像の色を`B`とし、赤、緑、青を別々に計算します。どちらも、0が最も暗く、1が最も明るい値です。
///
/// 特に説明がなければ、元の画像の色を、式の結果に近付けます。近付ける割合は、影響度とブレンド画像のアルファの積です。
/// 結果のアルファは、元の画像と同じです。
///
/// # 乗算済みアルファ
///
/// `premul_alpha`には、両方の画像の色にアルファが掛かっているか
/// ([`GraphOptions::premul_alpha`](crate::GraphOptions::premul_alpha)など)を指定します。
/// `true`なら、色をアルファで割ってから合成し、結果に、結果のアルファを掛けます。
/// アルファが0.001より小さい画素の色は、黒とみなします。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GraphBlend {
    /// 通常の合成。式は`B`です。
    #[doc(alias = "DX_GRAPH_BLEND_NORMAL")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_NORMAL")]
    #[doc(alias = "DX_GRAPH_BLEND_MASK")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_MASK")]
    Normal {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 結果の赤、緑、青、アルファのそれぞれに、どちらかの画像の成分を選んで使います。
    ///
    /// 影響度は使いません。
    #[doc(alias = "DX_GRAPH_BLEND_RGBA_SELECT_MIX")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_RGBA_SELECT_MIX")]
    RgbaSelectMix {
        /// 赤になる成分。
        r: RgbaSelect,
        /// 緑になる成分。
        g: RgbaSelect,
        /// 青になる成分。
        b: RgbaSelect,
        /// アルファになる成分。
        a: RgbaSelect,
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 乗算。式は`S × B`です。
    #[doc(alias = "DX_GRAPH_BLEND_MULTIPLE")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_MULTIPLE")]
    Multiple {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 減算。式は`S - B`で、0より小さければ0にします。
    #[doc(alias = "DX_GRAPH_BLEND_DIFFERENCE")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_DIFFERENCE")]
    Difference {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 加算。式は`S + B`で、1より大きければ1にします。
    #[doc(alias = "DX_GRAPH_BLEND_ADD")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_ADD")]
    Add {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// スクリーン。式は`1 - (1 - S) × (1 - B)`です。
    #[doc(alias = "DX_GRAPH_BLEND_SCREEN")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_SCREEN")]
    Screen {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// オーバーレイ。元の画像の暗い部分をより暗く、明るい部分をより明るくします。
    ///
    /// 式は、`S`が0.5より小さければ`2 × S × B`、それ以外では`1 - 2 × (1 - S) × (1 - B)`です。
    #[doc(alias = "DX_GRAPH_BLEND_OVERLAY")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_OVERLAY")]
    Overlay {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 覆い焼き。式は`S / (1 - B)`で、1より大きければ1にします。`B`が0.999より大きければ1です。
    #[doc(alias = "DX_GRAPH_BLEND_DODGE")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_DODGE")]
    Dodge {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 焼き込み。式は`1 - (1 - S) / B`で、0より小さければ0にします。`B`が0.0001以下なら0です。
    #[doc(alias = "DX_GRAPH_BLEND_BURN")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_BURN")]
    Burn {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 比較(暗)。`S`と`B`の小さいほうです。
    #[doc(alias = "DX_GRAPH_BLEND_DARKEN")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_DARKEN")]
    Darken {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 比較(明)。`S`と`B`の大きいほうです。
    #[doc(alias = "DX_GRAPH_BLEND_LIGHTEN")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_LIGHTEN")]
    Lighten {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// ソフトライト。ブレンド画像の暗い部分で暗く、明るい部分で明るくします。
    ///
    /// `S`を累乗します。指数は、`B`が0.5より小さければ`2 × (1 - B)`、それ以外では`0.5 / B`です。
    #[doc(alias = "DX_GRAPH_BLEND_SOFTLIGHT")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_SOFTLIGHT")]
    SoftLight {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// ハードライト。[`GraphBlend::SoftLight`]より強く変えます。
    ///
    /// 式は、`B`が0.5より小さければ`2 × S × B`、それ以外では`1 - 2 × (1 - S) × (1 - B)`です。
    #[doc(alias = "DX_GRAPH_BLEND_HARDLIGHT")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_HARDLIGHT")]
    HardLight {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 除外。式は`S + B - 2 × S × B`です。
    #[doc(alias = "DX_GRAPH_BLEND_EXCLUSION")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_EXCLUSION")]
    Exclusion {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// アルファを持つ画像の、通常の合成。元の画像の上に、ブレンド画像を重ねた見た目になります。
    ///
    /// 影響度は、ブレンド画像のアルファに掛けます。元の画像の透明な部分にも、ブレンド画像が見えます。
    #[doc(alias = "DX_GRAPH_BLEND_NORMAL_ALPHACH")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_NORMAL_ALPHACH")]
    NormalAlphaCh {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// アルファを持つ画像の、加算。結果のアルファは[`GraphBlend::NormalAlphaCh`]と同じです。
    ///
    /// 影響度は、ブレンド画像のアルファに掛けます。それぞれの色にアルファを掛けて足し、結果のアルファで割ります。
    /// 色が1より大きければ1にします。
    #[doc(alias = "DX_GRAPH_BLEND_ADD_ALPHACH")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_ADD_ALPHACH")]
    AddAlphaCh {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 元の画像のアルファに、ブレンド画像のアルファを掛けます。色は変えません。
    ///
    /// 影響度は、掛けた結果に近付ける割合です。
    #[doc(alias = "DX_GRAPH_BLEND_MULTIPLE_A_ONLY")]
    #[doc(alias = "DX_GRAPH_BLEND_PMA_MULTIPLE_A_ONLY")]
    MultipleAOnly {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
}

/// [`GraphBlend::RgbaSelectMix`]で選ぶ成分です。DxLibの`DX_RGBA_SELECT_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RgbaSelect {
    /// 元の画像の赤。
    #[doc(alias = "DX_RGBA_SELECT_SRC_R")]
    SrcR,
    /// 元の画像の緑。
    #[doc(alias = "DX_RGBA_SELECT_SRC_G")]
    SrcG,
    /// 元の画像の青。
    #[doc(alias = "DX_RGBA_SELECT_SRC_B")]
    SrcB,
    /// 元の画像のアルファ。
    #[doc(alias = "DX_RGBA_SELECT_SRC_A")]
    SrcA,
    /// ブレンド画像の赤。
    #[doc(alias = "DX_RGBA_SELECT_BLEND_R")]
    BlendR,
    /// ブレンド画像の緑。
    #[doc(alias = "DX_RGBA_SELECT_BLEND_G")]
    BlendG,
    /// ブレンド画像の青。
    #[doc(alias = "DX_RGBA_SELECT_BLEND_B")]
    BlendB,
    /// ブレンド画像のアルファ。
    #[doc(alias = "DX_RGBA_SELECT_BLEND_A")]
    BlendA,
    /// 元の画像の赤を反転した値。
    #[doc(alias = "DX_RGBA_SELECT_SRC_INV_R")]
    SrcInvR,
    /// 元の画像の緑を反転した値。
    #[doc(alias = "DX_RGBA_SELECT_SRC_INV_G")]
    SrcInvG,
    /// 元の画像の青を反転した値。
    #[doc(alias = "DX_RGBA_SELECT_SRC_INV_B")]
    SrcInvB,
    /// 元の画像のアルファを反転した値。
    #[doc(alias = "DX_RGBA_SELECT_SRC_INV_A")]
    SrcInvA,
    /// ブレンド画像の赤を反転した値。
    #[doc(alias = "DX_RGBA_SELECT_BLEND_INV_R")]
    BlendInvR,
    /// ブレンド画像の緑を反転した値。
    #[doc(alias = "DX_RGBA_SELECT_BLEND_INV_G")]
    BlendInvG,
    /// ブレンド画像の青を反転した値。
    #[doc(alias = "DX_RGBA_SELECT_BLEND_INV_B")]
    BlendInvB,
    /// ブレンド画像のアルファを反転した値。
    #[doc(alias = "DX_RGBA_SELECT_BLEND_INV_A")]
    BlendInvA,
}

/// [`Dx::graph_blend`]などで、ブレンド画像を拡大か縮小するときの、画素の選び方です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GraphBlendScalingFilterMode {
    /// 最も近い画素を使います。2つの画素の境界か、そのすぐ手前に当たるときは、右か下の画素を使います。
    Nearest,
    /// 周りの画素から線形に補間します。
    #[default]
    Bilinear,
}

impl RgbaSelect {
    /// 元の画像とブレンド画像の成分に掛ける値と、最後に足す値。
    fn weights(self) -> ([f32; 4], [f32; 4], f32) {
        let (is_blend, component, inverted) = match self {
            Self::SrcR => (false, 0, false),
            Self::SrcG => (false, 1, false),
            Self::SrcB => (false, 2, false),
            Self::SrcA => (false, 3, false),
            Self::BlendR => (true, 0, false),
            Self::BlendG => (true, 1, false),
            Self::BlendB => (true, 2, false),
            Self::BlendA => (true, 3, false),
            Self::SrcInvR => (false, 0, true),
            Self::SrcInvG => (false, 1, true),
            Self::SrcInvB => (false, 2, true),
            Self::SrcInvA => (false, 3, true),
            Self::BlendInvR => (true, 0, true),
            Self::BlendInvG => (true, 1, true),
            Self::BlendInvB => (true, 2, true),
            Self::BlendInvA => (true, 3, true),
        };
        let mut weights = [0.0; 4];
        weights[component] = if inverted { -1.0 } else { 1.0 };
        let offset = if inverted { 1.0 } else { 0.0 };
        if is_blend {
            ([0.0; 4], weights, offset)
        } else {
            (weights, [0.0; 4], offset)
        }
    }
}

impl GraphBlend {
    fn shader(self) -> EffectShader {
        let (define, premul_alpha) = match self {
            Self::Normal { premul_alpha } => ("NORMAL", premul_alpha),
            Self::RgbaSelectMix { premul_alpha, .. } => ("RGBA_SELECT_MIX", premul_alpha),
            Self::Multiple { premul_alpha } => ("MULTIPLE", premul_alpha),
            Self::Difference { premul_alpha } => ("DIFFERENCE", premul_alpha),
            Self::Add { premul_alpha } => ("ADD", premul_alpha),
            Self::Screen { premul_alpha } => ("SCREEN", premul_alpha),
            Self::Overlay { premul_alpha } => ("OVERLAY", premul_alpha),
            Self::Dodge { premul_alpha } => ("DODGE", premul_alpha),
            Self::Burn { premul_alpha } => ("BURN", premul_alpha),
            Self::Darken { premul_alpha } => ("DARKEN", premul_alpha),
            Self::Lighten { premul_alpha } => ("LIGHTEN", premul_alpha),
            Self::SoftLight { premul_alpha } => ("SOFT_LIGHT", premul_alpha),
            Self::HardLight { premul_alpha } => ("HARD_LIGHT", premul_alpha),
            Self::Exclusion { premul_alpha } => ("EXCLUSION", premul_alpha),
            Self::NormalAlphaCh { premul_alpha } => ("NORMAL_ALPHA_CH", premul_alpha),
            Self::AddAlphaCh { premul_alpha } => ("ADD_ALPHA_CH", premul_alpha),
            Self::MultipleAOnly { premul_alpha } => ("MULTIPLE_A_ONLY", premul_alpha),
        };
        EffectShader {
            file: EffectFile::GraphBlend,
            define,
            premul_alpha,
            min_feature_level: FeatureLevel::Level9_1,
        }
    }

    /// 合成の種類で決まる定数を書き込む。並びは、`graph_blend.hlsl`の`Constants`と同じにする。
    fn write_constants(self, blend_ratio: u8, constants: &mut EffectConstants) {
        match self {
            Self::RgbaSelectMix { r, g, b, a, .. } => {
                for (i, select) in [r, g, b, a].into_iter().enumerate() {
                    let (graph, blend, offset) = select.weights();
                    constants[3 + i] = graph;
                    constants[7 + i] = blend;
                    constants[11][i] = offset;
                }
            }
            _ => constants[3][0] = f32::from(blend_ratio) / 255.0,
        }
    }
}

/// 合成が使う、すべてのシェーダー。
#[cfg(feature = "testing")]
pub(in super::super) fn shaders() -> impl Iterator<Item = EffectShader> {
    use GraphBlend::*;
    [false, true].into_iter().flat_map(|premul_alpha| {
        [
            Normal { premul_alpha },
            RgbaSelectMix {
                r: RgbaSelect::SrcR,
                g: RgbaSelect::SrcG,
                b: RgbaSelect::SrcB,
                a: RgbaSelect::SrcA,
                premul_alpha,
            },
            Multiple { premul_alpha },
            Difference { premul_alpha },
            Add { premul_alpha },
            Screen { premul_alpha },
            Overlay { premul_alpha },
            Dodge { premul_alpha },
            Burn { premul_alpha },
            Darken { premul_alpha },
            Lighten { premul_alpha },
            SoftLight { premul_alpha },
            HardLight { premul_alpha },
            Exclusion { premul_alpha },
            NormalAlphaCh { premul_alpha },
            AddAlphaCh { premul_alpha },
            MultipleAOnly { premul_alpha },
        ]
        .map(GraphBlend::shader)
    })
}

/// 1つの軸で、`start`から`end`の範囲が重なる、ブレンド画像の範囲。どちらも、画像の中の座標。
#[derive(Debug, Clone, Copy)]
struct Axis {
    start: i32,
    end: i32,
    blend_start: f64,
    blend_end: f64,
}

impl Axis {
    /// 元の画像の1画素に当たる、ブレンド画像の画素の数。反転するなら負になる。
    fn scale(self) -> f64 {
        (self.blend_end - self.blend_start) / (f64::from(self.end) - f64::from(self.start))
    }

    /// 元の画像のテクスチャの座標を、ブレンド画像のテクスチャの座標に直す倍率と、足す値。
    ///
    /// `origin`と`size`は、元の画像のテクスチャの中での画像の始まりと、テクスチャの大きさ。
    /// `blend_origin`と`blend_size`は、ブレンド画像のもの。
    fn transform(
        self,
        (origin, size): (i32, u32),
        (blend_origin, blend_size): (i32, u32),
    ) -> [f32; 2] {
        let scale = self.scale();
        let start = f64::from(origin) + f64::from(self.start);
        let blend_size = f64::from(blend_size);
        let offset = f64::from(blend_origin) + self.blend_start - start * scale;
        [scale * f64::from(size), offset].map(|value| (value / blend_size) as f32)
    }
}

/// `source`の画像の`horizontal`と`vertical`の範囲に、`blend_graph`を重ねる計算を作る。
fn pass(
    source: &GraphResource,
    blend_graph: &GraphResource,
    [horizontal, vertical]: [Axis; 2],
    scaling_filter_mode: GraphBlendScalingFilterMode,
    blend_ratio: u8,
    blend: GraphBlend,
) -> Pass {
    let (texture, blend_texture) = (&source.texture, &blend_graph.texture);
    let (area, blend_area) = (source.area.pixels, blend_graph.area.pixels);
    let [scale_x, offset_x] = horizontal.transform(
        (area.left, texture.width),
        (blend_area.left, blend_texture.width),
    );
    let [scale_y, offset_y] = vertical.transform(
        (area.top, texture.height),
        (blend_area.top, blend_texture.height),
    );
    let whole_texture = blend_area == blend_texture.rect();
    // 等倍なら、いつも画素の中心を読む。補間の誤差で色が変わらないように、補間しない。
    let same_size = [horizontal, vertical]
        .iter()
        .all(|axis| axis.scale().abs() == 1.0);
    let draw_mode = match scaling_filter_mode {
        GraphBlendScalingFilterMode::Bilinear if !same_size => DrawMode::Bilinear,
        _ => DrawMode::Nearest,
    };
    let mut constants = EffectConstants::default();
    constants[0] = [scale_x, scale_y, offset_x, offset_y];
    if draw_mode == DrawMode::Nearest {
        // 2つの画素の境界に当たったとき、計算の誤差によらず右下の画素を選ぶように、わずかにずらす。
        // 拡大するときは、隣の画素を選ぶ範囲が広がらないように、書き込む画素の間隔より十分小さくする。
        let bias = |axis: Axis, size: u32| {
            (NEAREST_BIAS.min(axis.scale().abs() / 8.0) / f64::from(size)) as f32
        };
        let (width, height) = (blend_texture.width, blend_texture.height);
        constants[0][2] += bias(horizontal, width);
        constants[0][3] += bias(vertical, height);
        // 拡大する軸だけ、画素の中心に揃える。
        let texel = |axis: Axis, size: u32| match size as f32 {
            size if axis.scale().abs() < 1.0 => (size, 1.0 / size),
            _ => (0.0, 0.0),
        };
        let (x, y) = (texel(horizontal, width), texel(vertical, height));
        constants[2] = [x.0, y.0, x.1, y.1];
    }
    constants[1] = if whole_texture {
        // 端の外側は、サンプラーが端の画素とみなす。ここで端に収めると、端で隣の画素との差が縮み、
        // そこだけ大きいミップマップを使ってしまう。
        [-MAX_REPEAT, -MAX_REPEAT, MAX_REPEAT, MAX_REPEAT]
    } else {
        // 使う範囲の端の画素の中心。
        [
            (blend_area.left, 0.5, blend_texture.width),
            (blend_area.top, 0.5, blend_texture.height),
            (blend_area.right, -0.5, blend_texture.width),
            (blend_area.bottom, -0.5, blend_texture.height),
        ]
        .map(|(edge, center, size)| ((f64::from(edge) + center) / f64::from(size)) as f32)
    };
    blend.write_constants(blend_ratio, &mut constants);

    Pass {
        shader: blend.shader(),
        constants,
        sub_texture: Some(SubTexture::Graph(Rc::clone(blend_texture))),
        sub_sampler: Some(SamplerKey {
            draw_mode,
            // 小さいミップマップでは、画像の一部を使う画像に、隣の画像の色が混ざる。
            largest_mip_map: !whole_texture,
            ..DrawState::copy().sampler
        }),
        draw_mode: DrawMode::Nearest,
        discards: false,
    }
}

/// 元の画像の範囲に重ねる、ブレンド画像の範囲。
enum BlendArea {
    /// 画像の全体。
    Whole,
    /// `(x, y)`から、元の画像の範囲と同じ大きさ。
    Position(i32, i32),
    /// 左右か上下が逆転していれば、反転する。
    Rect(Rect),
}

/// # 画像の合成
///
/// 描画を使わない設定([`DxBuilder::not_draw`](crate::DxBuilder::not_draw))では、
/// [`GraphicsError::Disabled`](crate::GraphicsError::Disabled)を返します。
impl Dx {
    /// `graph`の画像に、`blend_graph`を合成します。`GraphBlend`に当たります。
    ///
    /// 2つの画像の大きさが違えば、`blend_graph`を`graph`の大きさに拡大か縮小して重ねます。
    /// `blend_graph`は変わりません。
    ///
    /// `blend_ratio`は、合成の影響度です。255なら`blend`の説明のとおりになり、小さいほど元の画像に近くなります。
    ///
    /// 書き込む方法とエラーは、[`Dx::graph_blend_rect_blt2`]と同じです。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::GraphBlend;
    ///
    /// let photo = dx.load_graph("photo.png")?;
    /// let light = dx.load_graph("light.png")?;
    /// // 光の画像を、半分の強さで重ねる。
    /// dx.graph_blend(&photo, &light, 128, GraphBlend::Screen { premul_alpha: false })?;
    /// # Ok(())
    /// # }
    /// ```
    #[doc(alias = "GraphBlend")]
    pub fn graph_blend(
        &self,
        graph: &Graph,
        blend_graph: &Graph,
        blend_ratio: u8,
        blend: GraphBlend,
    ) -> Result<(), Error> {
        self.graph_blend_blt(graph, blend_graph, graph, blend_ratio, blend)
    }

    /// `source`に`blend_graph`を合成した結果を、`dest`の左上に書き込みます。`GraphBlendBlt`に当たります。
    ///
    /// 2つの画像の大きさが違えば、`blend_graph`を`source`の大きさに拡大か縮小して重ねます。
    /// `blend_ratio`は、[`Dx::graph_blend`]と同じです。
    ///
    /// 書き込む方法とエラーは、[`Dx::graph_blend_rect_blt2`]と同じです。
    #[doc(alias = "GraphBlendBlt")]
    pub fn graph_blend_blt(
        &self,
        source: &Graph,
        blend_graph: &Graph,
        dest: impl Into<DrawScreen>,
        blend_ratio: u8,
        blend: GraphBlend,
    ) -> Result<(), Error> {
        let area = BlendArea::Whole;
        let dest = (dest.into(), 0, 0);
        self.blend_graphs(
            (source, None),
            (blend_graph, area),
            dest,
            blend_ratio,
            blend,
        )
    }

    /// `source`の`rect`に、`blend_graph`の`(blend_x, blend_y)`から同じ大きさの範囲を合成し、
    /// `dest`の左上が`(dest_x, dest_y)`の範囲に書き込みます。`GraphBlendRectBlt`に当たります。
    ///
    /// `blend_graph`は、拡大も縮小もしません。`blend_graph`の外側は、最も近い端の画素とみなします。
    /// `blend_ratio`は、[`Dx::graph_blend`]と同じです。
    ///
    /// 書き込む方法とエラーは、[`Dx::graph_blend_rect_blt2`]と同じです。
    #[doc(alias = "GraphBlendRectBlt")]
    #[expect(clippy::too_many_arguments, reason = "DxLibの引数に合わせるため")]
    pub fn graph_blend_rect_blt(
        &self,
        source: &Graph,
        rect: Rect,
        blend_graph: &Graph,
        blend_x: i32,
        blend_y: i32,
        dest: impl Into<DrawScreen>,
        dest_x: i32,
        dest_y: i32,
        blend_ratio: u8,
        blend: GraphBlend,
    ) -> Result<(), Error> {
        let area = BlendArea::Position(blend_x, blend_y);
        let dest = (dest.into(), dest_x, dest_y);
        self.blend_graphs(
            (source, Some(rect)),
            (blend_graph, area),
            dest,
            blend_ratio,
            blend,
        )
    }

    /// `source`の`rect`に、`blend_graph`の`blend_rect`を合成し、`dest`の左上が`(dest_x, dest_y)`の範囲に
    /// 書き込みます。`GraphBlendRectBlt2`に当たります。
    ///
    /// `blend_rect`の大きさが`rect`と違えば、拡大か縮小して重ねます。画素の選び方は、
    /// [`Dx::set_graph_blend_scaling_filter_mode`]で変えます。`blend_rect`の左右か上下を逆にすると、反転します。
    /// `blend_graph`の外側は、最も近い端の画素とみなします。`blend_ratio`は、[`Dx::graph_blend`]と同じです。
    ///
    /// `dest`には、画像か[`DrawScreen::Back`]を渡します。[`DrawScreen::Front`]は、[`DrawScreen::Back`]と同じです。
    /// `rect`が`source`か`dest`からはみ出す部分は、無視します。残る部分では、はみ出さない場合と同じ結果になります。
    /// 残る部分がなければ、何もしません。
    ///
    /// 結果は、色もアルファも置き換えます。書き込み先と混ぜるには、[`Dx::set_graph_filter_blt_blend_mode`]を使います。
    /// 描く範囲や輝度などの、描画の設定は使いません。`dest`にミップマップがあれば、作り直します。
    /// ただし、小さいミップマップを描画先にした画像では変わりません([`ScreenOptions::mip_levels`](crate::ScreenOptions::mip_levels))。
    ///
    /// `source`、`blend_graph`、`dest`には、同じ画像や、現在の描画先も渡せます。どれも、書き込む前の内容から計算します。
    /// 描画先にできない画像でもかまいませんが、`dest`がそうであれば、GPUの処理が終わるのを待つため、時間がかかります。
    /// また、8ビットより粗い形式では、表せない細かさの値を切り捨てます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, photo: &dxrust::Graph, paper: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::{DrawScreen, GraphBlend, Rect};
    ///
    /// // 写真の左上の64×64画素に、紙の画像の左上の32×32画素を拡大して掛け、裏画面の(100, 50)に書き込む。
    /// dx.graph_blend_rect_blt2(
    ///     photo,
    ///     Rect::new(0, 0, 64, 64),
    ///     paper,
    ///     Rect::new(0, 0, 32, 32),
    ///     DrawScreen::Back,
    ///     100,
    ///     50,
    ///     255,
    ///     GraphBlend::Multiple { premul_alpha: false },
    /// )?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 引数の誤りでは、画像は変わりません。書き込む部分がなくても、引数は確かめます。
    ///
    /// - 渡した画像がキューブマップのときと、`dest`がほかの面か小さいミップマップのとき: [`CoreError::InvalidArgument`]
    /// - `rect`が空のときと、`blend_rect`の幅か高さが0のとき: [`ImageError::InvalidRect`]
    /// - `dest`が圧縮形式のときと、`dest`の形式の計算にデバイスが対応していないとき: [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 先に呼んだ描画と、合成の描画に失敗したとき: [`Error::Graphics`]
    ///
    /// [`CoreError::InvalidArgument`]: crate::CoreError::InvalidArgument
    #[doc(alias = "GraphBlendRectBlt2")]
    #[expect(clippy::too_many_arguments, reason = "DxLibの引数に合わせるため")]
    pub fn graph_blend_rect_blt2(
        &self,
        source: &Graph,
        rect: Rect,
        blend_graph: &Graph,
        blend_rect: Rect,
        dest: impl Into<DrawScreen>,
        dest_x: i32,
        dest_y: i32,
        blend_ratio: u8,
        blend: GraphBlend,
    ) -> Result<(), Error> {
        let area = BlendArea::Rect(blend_rect);
        let dest = (dest.into(), dest_x, dest_y);
        self.blend_graphs(
            (source, Some(rect)),
            (blend_graph, area),
            dest,
            blend_ratio,
            blend,
        )
    }

    /// `rect`が`None`なら、`source`の全体に合成する。
    fn blend_graphs(
        &self,
        (source, rect): (&Graph, Option<Rect>),
        (blend_graph, blend_area): (&Graph, BlendArea),
        (dest, dest_x, dest_y): (DrawScreen, i32, i32),
        blend_ratio: u8,
        blend: GraphBlend,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        let source = source.get(inner)?;
        check_not_cube_map("source", source)?;
        let dest = FilterDest::new(inner, &graphics, source, dest)?;
        let blend_graph = blend_graph.get(inner)?;
        check_not_cube_map("blend_graph", blend_graph)?;

        let source_size = source.size();
        let rect = rect.unwrap_or(Rect::new(0, 0, source_size.0 as i32, source_size.1 as i32));
        if rect.is_empty() {
            return Err(image_error(ImageError::InvalidRect(rect)));
        }
        let [left, top, right, bottom] = match blend_area {
            BlendArea::Whole => {
                let (width, height) = blend_graph.size();
                [0.0, 0.0, f64::from(width), f64::from(height)]
            }
            BlendArea::Position(x, y) => {
                let (x, y) = (f64::from(x), f64::from(y));
                let (width, height) = (f64::from(rect.width()), f64::from(rect.height()));
                [x, y, x + width, y + height]
            }
            BlendArea::Rect(blend_rect) => {
                if blend_rect.adjust().is_empty() {
                    return Err(image_error(ImageError::InvalidRect(blend_rect)));
                }
                edges(blend_rect)
            }
        };
        let axes = [
            Axis {
                start: rect.left,
                end: rect.right,
                blend_start: left,
                blend_end: right,
            },
            Axis {
                start: rect.top,
                end: rect.bottom,
                blend_start: top,
                blend_end: bottom,
            },
        ];
        let Some((rect, position)) = clip(rect, source_size, (dest_x, dest_y), dest.size()) else {
            return Ok(());
        };
        let mode = inner.graphics.graph_blend_scaling.get();
        let pass = pass(source, blend_graph, axes, mode, blend_ratio, blend);
        graphics.resolve_target()?;
        let region = Region::same_size(rect, position).offset(source.area.pixels, dest.area);
        graphics.draw_filter(
            &source.texture,
            region,
            &dest.target,
            &pass,
            dest.blend_mode,
        )
    }

    /// 画像の合成で、ブレンド画像を拡大か縮小するときの、画素の選び方を設定します。
    /// `SetGraphBlendScalingFilterMode`に当たります。
    ///
    /// [`Dx::graph_blend`]、[`Dx::graph_blend_blt`]、[`Dx::graph_blend_rect_blt2`]で使います。
    /// 既定値は[`GraphBlendScalingFilterMode::Bilinear`]です。
    ///
    /// ブレンド画像にミップマップがあれば、縮小の割合に合うものを使います。
    /// ただし、分割した画像のように、テクスチャの一部を使う画像では、最も大きいものだけを使います。
    pub fn set_graph_blend_scaling_filter_mode(&self, mode: GraphBlendScalingFilterMode) {
        self.enter().graphics.graph_blend_scaling.set(mode);
    }

    /// [`Dx::set_graph_blend_scaling_filter_mode`]の設定を返します。
    pub fn graph_blend_scaling_filter_mode(&self) -> GraphBlendScalingFilterMode {
        self.enter().graphics.graph_blend_scaling.get()
    }
}
