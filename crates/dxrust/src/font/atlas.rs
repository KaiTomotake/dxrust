//! 描画に使う字形を集めて置く、フォントごとのテクスチャ。

use std::rc::Rc;

use dxrust_core::{BaseImage, ColorData, ColorU8, ImageError};

use super::cache::Glyph;
use crate::{
    CoreError,
    Error,
    graphics::{GlyphTexture, Graphics},
};

/// 最初に作るテクスチャの幅と高さ。
const FIRST_SIZE: u32 = 256;

/// 字形がすべて収まらなくても、これ以上は広げない幅と高さ。1つの字形が収まらないときだけ、さらに広げる。
const NORMAL_SIZE: u32 = 2048;

/// 字形の周りに置く、透明な画素の幅。
///
/// 滑らかに描くときは、字形の外側の1画素までを描き、線形補間が、さらに外側の画素を読む。その範囲に、隣の字形や、
/// 空にする前の字形が入らないようにする。
///
/// マルチサンプルの描画先では、画素の一部だけが覆われる所で、さらに外側を読むことがある。大きく縮小すると、足りなくなる。
const MARGIN: u32 = 2;

/// テクスチャの画素の座標。XとYの順。
type Position = (u32, u32);

/// 字形の画像の、テクスチャでの左上の位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Slot {
    /// 置いたテクスチャの世代。
    generation: u64,
    pub(super) body: Position,
    /// 縁のない字形では、`body`と同じ。
    pub(super) edge: Position,
}

/// 高さの近い矩形を横に並べた、段の1つ。
#[derive(Debug, Clone, Copy)]
struct Shelf {
    y: u32,
    height: u32,
    /// 使った幅。
    used: u32,
}

/// 矩形を重ならないように並べる処理。
#[derive(Debug, Clone)]
struct Packer {
    size: (u32, u32),
    shelves: Vec<Shelf>,
}

impl Packer {
    fn new(size: (u32, u32)) -> Self {
        Self {
            size,
            shelves: Vec::new(),
        }
    }

    /// 矩形を置く左上の位置を返す。置けなければ、何も変えずに`None`を返す。
    fn place(&mut self, (width, height): (u32, u32)) -> Option<Position> {
        // 高すぎる段には、新しい段を作れないときだけ置く。
        let top = self.bottom();
        let can_add = width <= self.size.0 && height <= self.size.1 - top;
        let shelf = self
            .shelves
            .iter_mut()
            .filter(|shelf| shelf.height >= height && self.size.0 - shelf.used >= width)
            .min_by_key(|shelf| shelf.height);
        if let Some(shelf) = shelf
            && (!can_add || shelf.height - height <= height / 4)
        {
            let x = shelf.used;
            shelf.used += width;
            return Some((x, shelf.y));
        }
        can_add.then(|| {
            self.shelves.push(Shelf {
                y: top,
                height,
                used: width,
            });
            (0, top)
        })
    }

    /// 最後の段の下端。
    fn bottom(&self) -> u32 {
        self.shelves
            .last()
            .map_or(0, |shelf| shelf.y + shelf.height)
    }

    /// 本体と、`has_edge`なら縁の矩形を置く。縁がなければ、2つの位置は同じになる。
    ///
    /// どちらかを置けなければ、何も変えずに`None`を返す。
    fn place_glyph(&mut self, size: (u32, u32), has_edge: bool) -> Option<[Position; 2]> {
        let mut packer = self.clone();
        let body = packer.place(size)?;
        let edge = if has_edge { packer.place(size)? } else { body };
        *self = packer;
        Some([body, edge])
    }
}

/// `cell`の大きさの矩形を置くために作り直す、テクスチャの大きさ。
///
/// `current`は、今の大きさ。同じ大きさを返したら、今のテクスチャを空にして使う。
/// `max`は、幅と高さの上限。上限まで広げても置けなければ`None`を返す。
fn renewed_size(
    current: Option<(u32, u32)>,
    cell: (u32, u32),
    has_edge: bool,
    max: u32,
) -> Option<(u32, u32)> {
    let doubled = |(width, height): (u32, u32)| {
        if width < max && (width <= height || height >= max) {
            ((width * 2).min(max), height)
        } else {
            (width, (height * 2).min(max))
        }
    };
    let mut size = match current {
        None => (FIRST_SIZE.min(max), FIRST_SIZE.min(max)),
        Some(size) if size.0 < NORMAL_SIZE || size.1 < NORMAL_SIZE => doubled(size),
        Some(size) => size,
    };
    loop {
        if Packer::new(size).place_glyph(cell, has_edge).is_some() {
            return Some(size);
        }
        if size == (max, max) {
            return None;
        }
        size = doubled(size);
    }
}

/// 字形を置いたテクスチャ。
struct Page {
    texture: Rc<GlyphTexture>,
    packer: Packer,
}

/// 字形のテクスチャ。最初に描くときに作り、足りなくなると広げる。広げられなければ、空にして使い直す。
#[derive(Default)]
pub(super) struct Atlas {
    page: Option<Page>,
    /// 作り直すか、空にするたびに増やす。古い位置を使わないために、[`Slot`]と比べる。
    generation: u64,
}

impl Atlas {
    /// テクスチャを手放す。字形は、次に描くときに置き直す。
    pub(super) fn release_device(&mut self) {
        self.page = None;
        self.generation += 1;
    }

    /// `glyph`を置いたテクスチャと位置を返す。まだなければ置く。`body`は`glyph.body`。
    pub(super) fn slot(
        &mut self,
        graphics: &Graphics,
        glyph: &Glyph,
        body: &BaseImage,
        premul_alpha: bool,
    ) -> Result<(Rc<GlyphTexture>, Slot), Error> {
        if let Some(slot) = glyph.slot.get()
            && slot.generation == self.generation
            && let Some(page) = &self.page
        {
            return Ok((Rc::clone(&page.texture), slot));
        }
        // 先に画像を作り、失敗したら、テクスチャを変えない。
        let edge = glyph.edge.as_ref();
        let edge = edge
            .map(|edge| with_margin(edge, premul_alpha))
            .transpose()?;
        let body = with_margin(body, premul_alpha)?;

        let cell = (body.width(), body.height());
        let (texture, places) = self.place(graphics, cell, edge.is_some())?;
        texture.write(graphics, places[0], &body)?;
        if let Some(edge) = &edge {
            texture.write(graphics, places[1], edge)?;
        }
        let [body, edge] = places.map(|(x, y)| (x + MARGIN, y + MARGIN));
        let slot = Slot {
            generation: self.generation,
            body,
            edge,
        };
        glyph.slot.set(Some(slot));
        Ok((texture, slot))
    }

    /// 字形を置く場所を決める。空いていなければ、テクスチャを広げるか、空にする。
    fn place(
        &mut self,
        graphics: &Graphics,
        cell: (u32, u32),
        has_edge: bool,
    ) -> Result<(Rc<GlyphTexture>, [Position; 2]), Error> {
        if let Some(page) = &mut self.page
            && let Some(places) = page.packer.place_glyph(cell, has_edge)
        {
            return Ok((Rc::clone(&page.texture), places));
        }
        let (width, height) = cell;
        let too_large = || CoreError::from(ImageError::InvalidSize { width, height });
        let current = self.page.as_ref().map(|page| page.texture.size());
        let size = renewed_size(current, cell, has_edge, graphics.max_texture_size())
            .ok_or_else(too_large)?;
        let mut packer = Packer::new(size);
        let places = packer.place_glyph(cell, has_edge).ok_or_else(too_large)?;
        let texture = match &self.page {
            Some(page) if page.texture.size() == size => {
                // 置いてある字形を使う描画を済ませてから、上書きする。
                graphics.render_vertex()?;
                Rc::clone(&page.texture)
            }
            // まだ描いていない描画は、以前のテクスチャを持ち続けるので、待たなくてよい。
            _ => Rc::new(GlyphTexture::new(graphics, size)?),
        };
        self.generation += 1;
        self.page = Some(Page {
            texture: Rc::clone(&texture),
            packer,
        });
        Ok((texture, places))
    }
}

/// 周りに透明な画素を加えた、[`ColorData::ARGB8`]の画像を作る。
fn with_margin(image: &BaseImage, premul_alpha: bool) -> Result<BaseImage, Error> {
    let mut padded = BaseImage::new(
        image.width() + MARGIN * 2,
        image.height() + MARGIN * 2,
        ColorData::ARGB8,
    )
    .map_err(CoreError::from)?;
    if !premul_alpha {
        padded.fill(ColorU8::new(255, 255, 255, 0));
    }
    image.blt(&mut padded, MARGIN as i32, MARGIN as i32);
    Ok(padded)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 左上の位置と、大きさ。
    type Area = ((u32, u32), (u32, u32));

    /// 置いた矩形が、テクスチャの内側にあり、互いに重ならないことを確かめる。
    fn check(size: (u32, u32), placed: &[Area]) {
        for (i, &((x, y), (width, height))) in placed.iter().enumerate() {
            assert!(
                x + width <= size.0 && y + height <= size.1,
                "{i}: ({x}, {y})"
            );
            for (j, &((other_x, other_y), (other_width, other_height))) in
                placed.iter().enumerate().skip(i + 1)
            {
                assert!(
                    x + width <= other_x
                        || other_x + other_width <= x
                        || y + height <= other_y
                        || other_y + other_height <= y,
                    "{i}と{j}が重なる"
                );
            }
        }
    }

    #[test]
    fn 同じ大きさなら隙間なく並べる() {
        // 40×30に、10×10は12個、置ける。
        let mut packer = Packer::new((40, 30));
        let placed: Vec<_> = std::iter::from_fn(|| packer.place((10, 10)))
            .map(|place| (place, (10, 10)))
            .collect();
        assert_eq!(placed.len(), 12);
        check((40, 30), &placed);
    }

    #[test]
    fn 違う大きさでも重ならない() {
        let mut packer = Packer::new((64, 64));
        let sizes = [
            (20, 9),
            (5, 30),
            (64, 3),
            (7, 10),
            (30, 8),
            (1, 1),
            (12, 29),
        ];
        let mut placed = Vec::new();
        for size in sizes.into_iter().cycle().take(50) {
            if let Some(place) = packer.place(size) {
                placed.push((place, size));
            }
        }
        // 最初の7個は、必ず置ける。
        assert!(placed.len() >= 7);
        check((64, 64), &placed);
    }

    #[test]
    fn 新しい段を作れなければ高い段の残りを使う() {
        let mut packer = Packer::new((20, 20));
        assert_eq!(packer.place((10, 20)), Some((0, 0)));
        assert_eq!(packer.place((10, 5)), Some((10, 0)));
        assert_eq!(packer.place((1, 1)), None);
    }

    #[test]
    fn ちょうどの大きさは置けて1画素でも超えると置けない() {
        assert_eq!(Packer::new((16, 8)).place((16, 8)), Some((0, 0)));
        assert_eq!(Packer::new((16, 8)).place((17, 8)), None);
        assert_eq!(Packer::new((16, 8)).place((16, 9)), None);
    }

    #[test]
    fn 縁を置けなければ本体も置かない() {
        let mut packer = Packer::new((25, 10));
        assert_eq!(packer.place_glyph((10, 10), true), Some([(0, 0), (10, 0)]));
        assert_eq!(packer.place_glyph((5, 10), true), None);
        // 残りの5画素は、使われていない。
        assert_eq!(packer.place_glyph((5, 10), false), Some([(20, 0); 2]));
    }

    #[test]
    fn テクスチャの大きさを決める() {
        let size = |current, cell, has_edge| renewed_size(current, cell, has_edge, 16384);
        assert_eq!(size(None, (10, 10), false), Some((256, 256)));
        assert_eq!(size(None, (256, 256), false), Some((256, 256)));
        // 縁があると、2つ並ぶ大きさにする。
        assert_eq!(size(None, (256, 256), true), Some((512, 256)));
        assert_eq!(size(None, (10, 300), false), Some((512, 512)));
        // 2048×2048までは、2倍ずつ広げる。
        assert_eq!(size(Some((256, 256)), (10, 10), false), Some((512, 256)));
        assert_eq!(size(Some((512, 256)), (10, 10), false), Some((512, 512)));
        assert_eq!(
            size(Some((2048, 1024)), (10, 10), false),
            Some((2048, 2048))
        );
        assert_eq!(
            size(Some((2048, 2048)), (10, 10), false),
            Some((2048, 2048))
        );
        // それでも置けない大きさの字形では、さらに広げる。
        assert_eq!(
            size(Some((2048, 2048)), (2049, 10), false),
            Some((4096, 2048))
        );
        assert_eq!(
            size(Some((4096, 2048)), (10, 10), false),
            Some((4096, 2048))
        );
        assert_eq!(size(None, (16384, 16384), false), Some((16384, 16384)));
        assert_eq!(size(None, (16384, 16384), true), None);
        assert_eq!(size(None, (16385, 1), false), None);
        assert_eq!(size(None, (1, 16385), false), None);
    }

    #[test]
    fn デバイスの上限を超えない() {
        // 2の累乗でない上限でも、上限までは使う。
        assert_eq!(renewed_size(None, (100, 700), false, 700), Some((700, 700)));
        assert_eq!(renewed_size(None, (100, 701), false, 700), None);
        assert_eq!(renewed_size(None, (100, 100), false, 100), Some((100, 100)));
    }

    #[test]
    fn 透明な余白を加える() {
        let color = ColorU8::new(255, 255, 255, 128);
        let mut image = BaseImage::new(3, 2, ColorData::ARGB8).unwrap();
        image.fill(color);
        for (premul_alpha, margin) in [(false, 255), (true, 0)] {
            let padded = with_margin(&image, premul_alpha).unwrap();
            assert_eq!((padded.width(), padded.height()), (7, 6));
            for y in 0..6 {
                for x in 0..7 {
                    let inside = (2..5).contains(&x) && (2..4).contains(&y);
                    let expected = if inside {
                        color
                    } else {
                        ColorU8::new(margin, margin, margin, 0)
                    };
                    assert_eq!(padded.get_pixel(x, y).unwrap(), expected, "({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn 十六ビットの形式の濃さを8ビットに広げる() {
        // 4ビットの値は17倍、1ビットの値は255倍になる。
        for (color_data, alpha, expected) in [
            (ColorData::ARGB4, 0x88, 0x88),
            (ColorData::ARGB4, 0xff, 0xff),
            (ColorData::A1R5G5B5, 0xff, 0xff),
            (ColorData::A1R5G5B5, 0, 0),
        ] {
            let mut image = BaseImage::new(1, 1, color_data).unwrap();
            image.fill(ColorU8::new(255, 255, 255, alpha));
            let padded = with_margin(&image, false).unwrap();
            assert_eq!(
                padded.get_pixel(2, 2).unwrap(),
                ColorU8::new(255, 255, 255, expected)
            );
        }
    }
}
