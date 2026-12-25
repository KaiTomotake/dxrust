//! 画像に合成する、ブレンド画像の設定。

use super::{Graph, batch::BlendTexture, graph::GraphResource, state::DrawSetting};
use crate::{Dx, Error, GraphicsError};

/// ブレンド画像を合成する方法です。DxLibの`DX_BLENDGRAPHTYPE_…`に当たります。
///
/// [`Wipe`](Self::Wipe)と[`Alpha`](Self::Alpha)は、ブレンド画像のアルファを使います。明るさを使いたい画像は、
/// [`GraphOptions::blend_graph`](crate::GraphOptions::blend_graph)を`true`にして作ります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlendGraphType {
    /// 描く画像とブレンド画像を、一定の割合で混ぜます。
    #[doc(alias = "DX_BLENDGRAPHTYPE_NORMAL")]
    Normal {
        /// ブレンド画像の割合。0なら描く画像だけ、255ならブレンド画像だけになります。
        ratio: u8,
    },
    /// ブレンド画像のアルファが`border`より大きい部分だけを描きます。
    ///
    /// `border`を0から255まで変えると、アルファの小さい部分から順に消えます。
    #[doc(alias = "DX_BLENDGRAPHTYPE_WIPE")]
    Wipe {
        /// 境界になるアルファ。0なら画像の全体を描き、255なら何も描きません。
        border: u8,
        /// 境界をぼかす幅。0か1なら、ぼかさずに、アルファが`border`以上の部分を描きます。
        ///
        /// DxLibで使えるのは1、64、128、255ですが、間の値も使えます。
        range: u8,
    },
    /// 描く画像の不透明度に、ブレンド画像のアルファを掛けます。
    #[doc(alias = "DX_BLENDGRAPHTYPE_ALPHA")]
    Alpha,
}

/// ブレンド画像を置く位置の基準です。DxLibの`DX_BLENDGRAPH_POSMODE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BlendGraphPosMode {
    /// 描く画像と一緒に、拡大、回転、反転します。
    ///
    /// [`BlendGraph::position`]は、描く画像の左上に合わせる、ブレンド画像の中の位置です。
    #[default]
    #[doc(alias = "DX_BLENDGRAPH_POSMODE_DRAWGRAPH")]
    DrawGraph,
    /// 描く画像の位置と形によらず、画面の同じ位置に、元の大きさで置きます。
    ///
    /// [`BlendGraph::position`]は、ブレンド画像の左上を置く、画面の座標です。
    /// [`Dx::set_transform_to_2d`]の行列は、ブレンド画像を置いた後に掛けます。
    #[doc(alias = "DX_BLENDGRAPH_POSMODE_SCREEN")]
    Screen,
}

/// 描く画像に合成する画像(ブレンド画像)と、合成の方法です。
///
/// [`Dx::set_blend_graph`]か[`Dx::draw_blend_graph`]に渡します。
/// ブレンド画像の外側では、最も近い端の画素を使います。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx, photo: &dxrust::Graph) -> Result<(), dxrust::Error> {
/// use dxrust::{BlendGraph, BlendGraphType, GraphOptions};
///
/// let options = GraphOptions {
///     blend_graph: true,
///     ..Default::default()
/// };
/// let rule = dx.load_graph_with_options("rule.png", &options)?;
/// for border in (0..=255).rev() {
///     let wipe = BlendGraphType::Wipe { border, range: 64 };
///     dx.clear_draw_screen()?;
///     dx.draw_blend_graph(0, 0, photo, true, &BlendGraph::new(&rule, wipe))?;
///     dx.screen_flip()?;
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct BlendGraph {
    /// ブレンド画像。
    pub graph: Graph,
    /// 合成の方法。
    #[doc(alias = "SetBlendGraphParam")]
    pub blend_type: BlendGraphType,
    /// ブレンド画像の位置。意味は[`pos_mode`](Self::pos_mode)で変わります。
    #[doc(alias = "SetBlendGraphPosition")]
    pub position: (i32, i32),
    /// 位置の基準。
    #[doc(alias = "SetBlendGraphPositionMode")]
    pub pos_mode: BlendGraphPosMode,
}

impl BlendGraph {
    /// 位置が(0, 0)で、描く画像の左上に合わせる設定を作ります。
    pub fn new(graph: &Graph, blend_type: BlendGraphType) -> Self {
        Self {
            graph: graph.clone(),
            blend_type,
            position: (0, 0),
            pos_mode: BlendGraphPosMode::default(),
        }
    }

    /// 何も描かれない設定か。
    pub(super) fn hides_all(&self) -> bool {
        matches!(self.blend_type, BlendGraphType::Wipe { border: 255, .. })
    }

    /// 合成の方法を反映した、描画の設定。`trans`は、描く画像の透過を有効にするか。
    ///
    /// 混ぜない設定でも、不透明度が画素ごとに変わるなら、アルファブレンドで描く。
    pub(super) fn draw_setting(&self, setting: DrawSetting, trans: bool) -> DrawSetting {
        match self.blend_type {
            BlendGraphType::Normal { .. } if !trans => setting,
            _ => setting.with_alpha_blend(),
        }
    }

    /// シェーダーに渡す値。`origin`は、描く範囲の左上の、`target`の中の座標。
    pub(super) fn texture(
        &self,
        source: &GraphResource,
        target: &GraphResource,
        origin: [f64; 2],
    ) -> Result<BlendTexture, GraphicsError> {
        let size = |resource: &GraphResource| {
            let texture = &resource.texture;
            [f64::from(texture.width), f64::from(texture.height)]
        };
        let (source_size, target_size) = (size(source), size(target));
        let area = [source.area.x, source.area.y].map(f64::from);
        let area_size = [source.area.width, source.area.height].map(f64::from);
        let target_area = [target.area.x, target.area.y].map(f64::from);
        let position = [self.position.0, self.position.1].map(f64::from);

        let mut constants = [[0.0; 4]; 3];
        for axis in 0..2 {
            // 描く画像のテクスチャの座標か画面の座標を、ブレンド画像のテクスチャの座標にする係数。
            let (scale, offset) = match self.pos_mode {
                BlendGraphPosMode::DrawGraph => (
                    target_size[axis],
                    position[axis] - target_area[axis] - origin[axis],
                ),
                BlendGraphPosMode::Screen => (1.0, -position[axis]),
            };
            let size = source_size[axis];
            constants[0][axis] = (scale / size) as f32;
            constants[0][axis + 2] = ((area[axis] + offset) / size) as f32;
            // 補間しても範囲の外の画素が混ざらないように、端の画素の中心までにする。
            constants[1][axis] = ((area[axis] + 0.5) / size) as f32;
            constants[1][axis + 2] = ((area[axis] + area_size[axis] - 0.5) / size) as f32;
        }
        let (ratio, [rate_scale, rate_offset]) = match self.blend_type {
            BlendGraphType::Normal { ratio } => (ratio, [0.0, 1.0]),
            BlendGraphType::Wipe { border, range } => (0, wipe(border, range)),
            BlendGraphType::Alpha => (0, [1.0, 0.0]),
        };
        let uses_screen = self.pos_mode == BlendGraphPosMode::Screen;
        constants[2] = [
            f32::from(ratio) / 255.0,
            rate_scale,
            rate_offset,
            f32::from(u8::from(uses_screen)),
        ];
        Ok(BlendTexture {
            view: source.texture.gpu()?.view.clone(),
            constants,
        })
    }
}

/// ブレンド画像のアルファに掛ける値と足す値。結果を0から1に収めると、描く割合になる。
///
/// ぼかす幅が`width`で境界が`border`(どちらもアルファの1を1とする)のとき、アルファが
/// `border * (1 + width)`以上なら1、`width`だけ小さければ0になる。原典の式と同じ。
fn wipe(border: u8, range: u8) -> [f32; 2] {
    let border = f64::from(border) / 255.0;
    if range <= 1 {
        // 8ビットのアルファで1段階小さい値との中間を、境にする。
        const STEEPNESS: f64 = 255.0 * 4.0;
        let middle = border - 0.5 / 255.0;
        return [STEEPNESS as f32, (-middle * STEEPNESS) as f32];
    }
    // 原典と同じく、64なら1/4、128なら1/2、255なら1にする。
    let width = f64::from(u16::from(range) + u16::from(range == 255)) / 256.0;
    let end = border * (1.0 + width);
    [(1.0 / width) as f32, (1.0 - end / width) as f32]
}

/// ブレンド画像を使う描画の関数です。
impl Dx {
    /// 画像に合成するブレンド画像を設定します。`SetBlendGraph`と`SetBlendGraphParam`に当たります。
    ///
    /// `None`(既定値)なら、合成しません。設定した画像は、設定を変えるまで残ります。
    ///
    /// [`Dx::draw_graph`]と、[`Dx::draw_rota_graph`]などの、画像を変形して描く2D描画の関数に影響します。
    /// 図形、ポリゴン、文字列、3D描画には影響しません。
    ///
    /// # Errors
    ///
    /// - キューブマップのとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のとき: [`Error::Graphics`]
    ///
    /// ブレンド画像が現在の描画先かどうかは、描くときに調べます。
    #[doc(alias = "SetBlendGraph")]
    #[doc(alias = "SetBlendGraphParam")]
    #[doc(alias = "SetBlendGraphPosition")]
    #[doc(alias = "SetBlendGraphPositionMode")]
    pub fn set_blend_graph(&self, blend_graph: Option<&BlendGraph>) -> Result<(), Error> {
        let inner = self.enter();
        if let Some(blend_graph) = blend_graph {
            blend_graph.graph.get(inner)?.texture.check_not_cube_map()?;
        }
        let graphics = inner.graphics.get()?;
        let old = graphics.blend_graph.replace(blend_graph.cloned());
        drop(old);
        Ok(())
    }

    /// ブレンド画像を合成して、画像を描きます。`DrawBlendGraph`と`DrawBlendGraphPos`に当たります。
    ///
    /// [`Dx::set_blend_graph`]の設定の代わりに`blend_graph`を使い、設定は変えません。
    ///
    /// # Errors
    ///
    /// [`Dx::set_blend_graph`]と[`Dx::draw_graph`]と同じです。ブレンド画像が現在の描画先のときも、
    /// [`GraphicsError::DrawScreenInUse`](crate::GraphicsError::DrawScreenInUse)を返します。
    #[doc(alias = "DrawBlendGraphPos")]
    pub fn draw_blend_graph(
        &self,
        x: i32,
        y: i32,
        graph: &Graph,
        trans: bool,
        blend_graph: &BlendGraph,
    ) -> Result<(), Error> {
        self.draw_graph_at((x.into(), y.into()), graph, trans, true, Some(blend_graph))
    }

    /// ブレンド画像を合成して、画像を小数の座標に描きます。`DrawBlendGraphF`に当たります。
    ///
    /// # Errors
    ///
    /// 座標が無限大か非数のときは、[`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)を返します。
    /// ほかは、[`Dx::draw_blend_graph`]と同じです。
    pub fn draw_blend_graph_f(
        &self,
        x: f32,
        y: f32,
        graph: &Graph,
        trans: bool,
        blend_graph: &BlendGraph,
    ) -> Result<(), Error> {
        self.draw_graph_at((x.into(), y.into()), graph, trans, false, Some(blend_graph))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(alpha: u8, border: u8, range: u8) -> f32 {
        let [scale, offset] = wipe(border, range);
        (f32::from(alpha) / 255.0 * scale + offset).clamp(0.0, 1.0)
    }

    /// 原典の`Graphics_D3D11_DeviceState_NormalDrawSetup`の、`DX_BLENDGRAPHTYPE_WIPE`の計算。
    fn original_rate(alpha: u8, border: u8, range: u8) -> f32 {
        let border = i32::from(border);
        let (size, scale, extra) = match range {
            64 => (1024, 4.0, 64),
            128 => (512, 2.0, 128),
            _ => (256, 1.0, 255),
        };
        let p = size + 256 - border * (size + 256) / 255;
        let offset = if p < size {
            -(255 - p * 255 / size) as f32 / 255.0
        } else {
            (extra * (p - size) / 256) as f32 / 255.0
        };
        ((f32::from(alpha) / 255.0 + offset) * scale).clamp(0.0, 1.0)
    }

    #[test]
    fn ぼかす境界は原典の計算と一致する() {
        for (range, scale) in [(64, 4.0), (128, 2.0), (255, 1.0)] {
            for border in 0..=254 {
                for alpha in 0..=255 {
                    let actual = rate(alpha, border, range);
                    let expected = original_rate(alpha, border, range);
                    // 原典は、途中の値を整数に切り捨てる。切り捨ては2回で、それぞれ1段階より小さい。
                    let error = 2.0 * scale / 255.0;
                    assert!(
                        (actual - expected).abs() <= error,
                        "{alpha}, {border}, {range}: {actual}, {expected}"
                    );
                }
            }
        }
    }

    #[test]
    fn ぼかさない境界はちょうどの値から描く() {
        for range in [0, 1] {
            for border in 0..=255 {
                for alpha in 0..=255 {
                    let expected = f32::from(u8::from(alpha >= border));
                    assert_eq!(rate(alpha, border, range), expected, "{alpha}, {border}");
                }
            }
        }
    }

    #[test]
    fn 境界が端ならぼかしても全体を描くか何も描かない() {
        for range in 2..=255 {
            for alpha in 0..=255 {
                assert!(rate(alpha, 0, range) > 0.9999, "{alpha}, {range}");
                assert!(rate(alpha, 255, range) < 0.0001, "{alpha}, {range}");
            }
        }
    }
}
