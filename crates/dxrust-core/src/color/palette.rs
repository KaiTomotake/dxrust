use std::ops::{Index, IndexMut};

use super::ColorU8;

/// 256色のパレットです。`palette[番号]`で読み書きします。
#[doc(alias = "COLORPALETTEDATA")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette([ColorU8; 256]);

impl Palette {
    /// 256個の色から作ります。
    pub const fn new(colors: [ColorU8; 256]) -> Self {
        Self(colors)
    }

    /// 番号がそのまま明るさになる、灰色のパレットを作ります。
    #[doc(alias = "CreateGrayColorData")]
    pub fn gray() -> Self {
        Self(std::array::from_fn(|index| {
            let level = index as u8;
            ColorU8::new(level, level, level, 255)
        }))
    }

    /// 全ての色を返します。
    pub const fn colors(&self) -> &[ColorU8; 256] {
        &self.0
    }

    /// 赤、緑、青の値が最も近い色の番号を返します。
    ///
    /// 距離が同じ色が複数あれば、最も小さい番号を返します。アルファは比べません。
    #[doc(alias = "GetColor3")]
    pub fn nearest(&self, color: ColorU8) -> u8 {
        let distance = |entry: &ColorU8| {
            let square = |a: u8, b: u8| u32::from(a.abs_diff(b)).pow(2);
            square(entry.r, color.r) + square(entry.g, color.g) + square(entry.b, color.b)
        };
        // `min_by_key`は、同じ値の中から最初のものを返す。
        (0..=u8::MAX)
            .min_by_key(|&index| distance(&self[index]))
            .unwrap_or(0)
    }
}

impl Default for Palette {
    /// 番号の下位から順に、赤に3ビット、緑に3ビット、青に2ビットを割り当てたパレットを作ります。
    ///
    /// DxLibの`CreatePal8ColorData`が作るパレットに当たります。
    fn default() -> Self {
        Self(std::array::from_fn(|index| {
            let level = |shift: usize, max: usize| (((index >> shift) & max) * 255 / max) as u8;
            ColorU8::new(level(0, 7), level(3, 7), level(6, 3), 255)
        }))
    }
}

impl Index<u8> for Palette {
    type Output = ColorU8;

    fn index(&self, index: u8) -> &ColorU8 {
        &self.0[usize::from(index)]
    }
}

impl IndexMut<u8> for Palette {
    fn index_mut(&mut self, index: u8) -> &mut ColorU8 {
        &mut self.0[usize::from(index)]
    }
}
