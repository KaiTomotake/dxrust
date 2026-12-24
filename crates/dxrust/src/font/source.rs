//! 字形の元になるもの。GDIのフォントか、フォントデータファイル。

use std::{cell::Cell, collections::HashMap};

use dxrust_core::ColorData;

use super::{
    CharSet,
    FontResource,
    FontType,
    cache::Glyph,
    data_file::DataFile,
    gdi::GdiFont,
    raster::Coverage,
};
use crate::Error;

/// 作ったときに決まる、フォントの情報。縁は含まない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FontMetrics {
    /// 使っている文字セット。
    pub(super) char_set: CharSet,
    /// 実際に使われているフォントの名前。
    pub(super) name: String,
    /// 使っている種類。画像でできたフォントでは、`FontType::Normal`。
    pub(super) font_type: FontType,
    /// 大きさの補正で増えた高さ。
    pub(super) add_height: i32,
    /// 文字の幅の上限。
    pub(super) max_width: i32,
    /// 文字の高さ。
    pub(super) height: i32,
    /// ベースラインから上端までの高さ。
    pub(super) ascent: i32,
    /// 2つの文字の組ごとの、間隔の調整。
    pub(super) kerning: HashMap<(char, char), i32>,
}

/// 縁を付ける前の、1文字の字形。
pub(super) struct GlyphShape {
    /// 文字の位置から見た、画像の左上の位置。
    pub(super) x: i32,
    pub(super) y: i32,
    /// 次の文字までの幅。
    pub(super) advance: i32,
    /// 見えない文字では`None`。
    pub(super) coverage: Option<Coverage>,
}

/// 字形の元になるもの。
pub(super) enum Source {
    Gdi(GdiFont),
    File(DataFile),
}

impl Source {
    pub(super) fn metrics(&self) -> &FontMetrics {
        match self {
            Self::Gdi(font) => &font.metrics,
            Self::File(file) => &file.metrics,
        }
    }

    /// 文字の字形があるか。
    pub(super) fn has_glyph(&self, ch: char) -> Result<bool, Error> {
        match self {
            Self::Gdi(font) => font.has_glyph(ch),
            Self::File(file) => Ok(file.has_glyph(ch)),
        }
    }
}

impl FontResource {
    /// 字形を作る。フォントデータファイルでは、`variation`を無視する。
    pub(super) fn create_glyph(&self, ch: char, variation: Option<char>) -> Result<Glyph, Error> {
        let bit16 = self.color_data != ColorData::ARGB8;
        let shape = match &self.source {
            Source::Gdi(font) => font.shape(ch, variation, bit16)?,
            Source::File(file) => file.glyph(ch, bit16)?,
        };
        let advance = shape.advance + i32::from(self.options.edge_size) * 2;
        let Some(coverage) = shape.coverage else {
            return Ok(Glyph {
                x: 0,
                y: 0,
                advance,
                body: None,
                edge: None,
                slot: Cell::default(),
            });
        };
        let (body, edge) = match &self.edge {
            Some(pattern) => {
                let (body, edge) = coverage.with_edge(pattern)?;
                (body, Some(edge))
            }
            None => (coverage, None),
        };
        let to_image =
            |coverage: &Coverage| coverage.to_image(self.color_data, self.options.premul_alpha);
        Ok(Glyph {
            x: shape.x,
            y: shape.y,
            advance,
            body: Some(to_image(&body)?),
            edge: edge.as_ref().map(to_image).transpose()?,
            slot: Cell::default(),
        })
    }
}
