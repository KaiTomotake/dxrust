//! 作った字形を保存しておくキャッシュ。

use std::{cell::Cell, collections::HashMap, rc::Rc};

use dxrust_core::BaseImage;

use super::atlas::Slot;

/// 保存しておく文字の数の上限。原典の`FONT_CACHE_MAXNUM`。
const MAX_CHAR_NUM: u32 = 2024;

/// 字形を並べるテクスチャの大きさの上限。
const MAX_TEXTURE_SIZE: u32 = 8192;

/// 文字と、異体字の番号を表す文字。
pub(super) type GlyphKey = (char, Option<char>);

/// 1文字の字形。
pub(super) struct Glyph {
    /// 文字の位置から見た、画像の左上の位置。
    pub(super) x: i32,
    pub(super) y: i32,
    /// 次の文字までの幅。字間と、文字の組ごとの調整は含まない。
    pub(super) advance: i32,
    /// 本体の画像。見えない文字では`None`。
    pub(super) body: Option<BaseImage>,
    /// 縁の画像。大きさは本体と同じ。縁のないフォントと、見えない文字では`None`。
    pub(super) edge: Option<BaseImage>,
    /// 描画に使うテクスチャでの位置。まだ置いていなければ`None`。
    pub(super) slot: Cell<Option<Slot>>,
}

impl Glyph {
    /// 画像の幅と高さ。
    pub(super) fn size(&self) -> (u32, u32) {
        self.body
            .as_ref()
            .map_or((0, 0), |image| (image.width(), image.height()))
    }
}

/// 字形のキャッシュ。いっぱいになると、最も古いものから置き換える。
pub(super) struct GlyphCache {
    capacity: usize,
    /// 次に置き換える要素の番号。
    next: usize,
    glyphs: Vec<(GlyphKey, Rc<Glyph>)>,
    /// `glyphs`の要素の番号。
    indices: HashMap<GlyphKey, usize>,
}

impl GlyphCache {
    /// `capacity`は、保存する文字の数。1以上でなければならない。
    pub(super) fn new(capacity: u32) -> Self {
        Self {
            capacity: capacity as usize,
            next: 0,
            glyphs: Vec::new(),
            indices: HashMap::new(),
        }
    }

    pub(super) fn capacity(&self) -> u32 {
        self.capacity as u32
    }

    #[cfg(feature = "testing")]
    pub(super) fn len(&self) -> usize {
        self.glyphs.len()
    }

    pub(super) fn get(&self, key: GlyphKey) -> Option<Rc<Glyph>> {
        let index = *self.indices.get(&key)?;
        Some(Rc::clone(&self.glyphs[index].1))
    }

    /// まだない字形を加える。
    pub(super) fn insert(&mut self, key: GlyphKey, glyph: Rc<Glyph>) {
        if let Some(old) = self.glyphs.get_mut(self.next) {
            self.indices.remove(&old.0);
            *old = (key, glyph);
        } else {
            self.glyphs.push((key, glyph));
        }
        self.indices.insert(key, self.next);
        self.next = (self.next + 1) % self.capacity;
    }

    pub(super) fn clear(&mut self) {
        *self = Self::new(self.capacity());
    }
}

/// 保存しておく文字の数を決める。
///
/// 原典の`SetupFontCache`が、1文字に`cell_size`四方を使うテクスチャの大きさを選ぶ計算と同じ。
/// `char_num`は指定された数、`screen_area`は描画画面の画素の数、
/// `max_texture_size`はデバイスが扱えるテクスチャの大きさの上限。`edge`は縁があるか。
pub(super) fn capacity(
    cell_size: u32,
    char_num: Option<u32>,
    screen_area: u64,
    max_texture_size: u32,
    edge: bool,
) -> u32 {
    let max_height = max_texture_size.min(MAX_TEXTURE_SIZE);
    // 縁は、本体の右に、同じ大きさの領域を使う。
    let max_width = if edge {
        (max_texture_size / 2).min(MAX_TEXTURE_SIZE)
    } else {
        max_height
    };
    let (mut width, mut height) = (8_u32, 8_u32);
    loop {
        let num = (width / cell_size) * (height / cell_size);
        let enough = match char_num {
            Some(char_num) => num >= char_num,
            None => num >= 10 && u64::from(width * height) >= screen_area * 85 / 100,
        };
        if enough || num >= MAX_CHAR_NUM || (width >= max_width && height >= max_height) {
            let limit = char_num.unwrap_or(MAX_CHAR_NUM).min(MAX_CHAR_NUM);
            return num.clamp(1, limit);
        }
        if width >= max_width || (height < max_height && width > height) {
            height *= 2;
        } else {
            width *= 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VGA: u64 = 640 * 480;

    fn glyph(advance: i32) -> Rc<Glyph> {
        Rc::new(Glyph {
            x: 0,
            y: 0,
            advance,
            body: None,
            edge: None,
            slot: Cell::default(),
        })
    }

    /// キャッシュにある文字を、置き場所の順に返す。
    fn keys(cache: &GlyphCache) -> Vec<GlyphKey> {
        cache.glyphs.iter().map(|(key, _)| *key).collect()
    }

    #[test]
    fn いっぱいになると古いものから置き換える() {
        let mut cache = GlyphCache::new(3);
        assert_eq!(cache.capacity(), 3);
        let chars = ['a', 'b', 'c', 'd', 'e', 'f', 'g'];
        for (advance, ch) in chars.into_iter().enumerate() {
            let key = (ch, None);
            assert!(cache.get(key).is_none());
            cache.insert(key, glyph(advance as i32));
            // 直前の3つだけが残る。
            for (old_advance, old) in chars.into_iter().enumerate() {
                let expected = (old_advance <= advance && old_advance + 3 > advance)
                    .then_some(old_advance as i32);
                let found = cache.get((old, None)).map(|glyph| glyph.advance);
                assert_eq!(found, expected, "{ch}の後の{old}");
            }
        }
        assert_eq!(keys(&cache), [('g', None), ('e', None), ('f', None)]);
    }

    #[test]
    fn 異体字を区別する() {
        let mut cache = GlyphCache::new(2);
        cache.insert(('葛', None), glyph(1));
        cache.insert(('葛', Some('\u{e0100}')), glyph(2));
        assert_eq!(cache.get(('葛', None)).unwrap().advance, 1);
        assert_eq!(cache.get(('葛', Some('\u{e0100}'))).unwrap().advance, 2);
        assert!(cache.get(('葛', Some('\u{e0101}'))).is_none());
    }

    #[test]
    fn 消した後は始めから入れ直す() {
        let mut cache = GlyphCache::new(2);
        for ch in ['a', 'b', 'c'] {
            cache.insert((ch, None), glyph(0));
        }
        cache.clear();
        assert_eq!(cache.capacity(), 2);
        assert!(cache.get(('c', None)).is_none());
        for ch in ['d', 'e'] {
            cache.insert((ch, None), glyph(0));
        }
        assert_eq!(keys(&cache), [('d', None), ('e', None)]);
    }

    #[test]
    fn 保存する文字の数を大きさから決める() {
        // テクスチャは8×8から始めて、横、縦の順に2倍にする。面積が画面の85%(261120)以上で、10文字以上なら終える。
        // 24: 512×512で21×21文字。512×256では131072画素しかない。
        assert_eq!(capacity(24, None, VGA, 16384, false), 21 * 21);
        // 縁があっても、テクスチャの上限に達しなければ変わらない。
        assert_eq!(capacity(24, None, VGA, 16384, true), 21 * 21);
        // 8: 512×256で2048文字になり、上限の2024を超える。
        assert_eq!(capacity(8, None, VGA, 16384, false), 2024);
        // 256: 512×512では4文字なので、1024×1024の16文字まで広げる。1024×512は8文字。
        assert_eq!(capacity(256, None, VGA, 16384, false), 16);
        // 200: 512×1024や1024×512では10文字で、ちょうど足りる。
        assert_eq!(capacity(200, None, VGA, 16384, false), 10);
        // ちょうど85%で終える。512×256の131072画素。
        assert_eq!(capacity(32, None, 154_202, 16384, false), 16 * 8);
        assert_eq!(capacity(32, None, 154_205, 16384, false), 16 * 16);
    }

    #[test]
    fn 指定された数までに抑える() {
        // 画面の大きさは使わない。
        for area in [0, u64::from(u32::MAX)] {
            assert_eq!(capacity(24, Some(1), area, 16384, false), 1);
            assert_eq!(capacity(24, Some(100), area, 16384, false), 100);
            assert_eq!(capacity(24, Some(2023), area, 16384, false), 2023);
            assert_eq!(capacity(24, Some(2025), area, 16384, false), 2024);
            assert_eq!(capacity(24, Some(u32::MAX), area, 16384, false), 2024);
        }
    }

    #[test]
    fn テクスチャの上限で文字の数が減る() {
        // 8192×8192に並ぶ数。縁があると、機能レベル11でも幅の上限は8192のままである。
        assert_eq!(capacity(1000, Some(100), 0, 16384, false), 8 * 8);
        assert_eq!(capacity(1000, Some(100), 0, 16384, true), 8 * 8);
        // 上限が8192なら、縁の分だけ本体の幅が半分になる。
        assert_eq!(capacity(1000, Some(100), 0, 8192, false), 8 * 8);
        assert_eq!(capacity(1000, Some(100), 0, 8192, true), 4 * 8);
        assert_eq!(capacity(1000, None, u64::MAX / 85, 2048, false), 2 * 2);
        // 1文字も並ばなくても、1文字は保存する。
        assert_eq!(capacity(9000, None, VGA, 16384, false), 1);
        assert_eq!(capacity(9000, Some(5), 0, 16384, false), 1);
    }
}
