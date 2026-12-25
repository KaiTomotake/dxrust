//! 字形を集めて置くテクスチャと、その描画。

use dxrust_core::{BaseImage, ColorData, ColorU8, TextureFormat};

use super::{GraphOptions, Graphics, batch::Vertex, graph::GraphTexture, state::DrawState};
use crate::{Error, GraphicsError, Rect};

/// 字形を集めて置く、[`ColorData::ARGB8`]のテクスチャ。
pub(crate) struct GlyphTexture(GraphTexture);

impl GlyphTexture {
    pub(crate) fn new(graphics: &Graphics, (width, height): (u32, u32)) -> Result<Self, Error> {
        // 既定の設定では、アルファを持つ32ビットの形式になる。
        let texture = GraphTexture::empty(graphics, width, height, &GraphOptions::default())?;
        debug_assert_eq!(texture.format, TextureFormat::Normal(ColorData::ARGB8));
        Ok(Self(texture))
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.0.width, self.0.height)
    }

    /// 左上が`(x, y)`になる範囲に、[`ColorData::ARGB8`]の`image`を書き込む。
    ///
    /// 範囲は、テクスチャの内側にあり、まだ描いていない描画に使われていてはならない。
    pub(crate) fn write(
        &self,
        graphics: &Graphics,
        (x, y): (u32, u32),
        image: &BaseImage,
    ) -> Result<(), GraphicsError> {
        let rect = Rect::new(
            x as i32,
            y as i32,
            (x + image.width()) as i32,
            (y + image.height()) as i32,
        );
        self.0.write_unused(graphics, rect, image)
    }
}

/// 四角形の1つの角。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Corner {
    /// 描画先の座標。
    pub(crate) position: [f32; 2],
    /// テクスチャの左上を(0, 0)、右下を(1, 1)とする座標。
    pub(crate) uv: [f32; 2],
}

impl Graphics {
    /// `texture`の一部を貼った四角形を描く。`corners`は、左上、右上、左下、右下の順。
    ///
    /// 右上と左下を結ぶ線で、2つの三角形に分ける。
    pub(crate) fn draw_glyph(
        &self,
        state: &DrawState,
        texture: &GlyphTexture,
        corners: [Corner; 4],
        color: ColorU8,
    ) -> Result<(), GraphicsError> {
        let [left_top, right_top, left_bottom, right_bottom] =
            corners.map(|Corner { position, uv }| Vertex::new(position, uv, color));
        let vertices = [
            left_top,
            right_top,
            left_bottom,
            right_bottom,
            left_bottom,
            right_top,
        ];
        self.draw_vertices(state, &texture.0.gpu()?.view, &vertices)
    }
}
