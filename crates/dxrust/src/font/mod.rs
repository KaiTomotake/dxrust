//! フォントハンドルと字形。
//!
//! `gdi.rs`がGDIから字形を得て、`raster.rs`が濃さを計算し、`cache.rs`が保存する。
//! 文字の位置の計算は、`FontResource::arrange`にまとめる。描画では、`atlas.rs`が字形をテクスチャに置き、
//! `placement.rs`が拡大や回転をした位置を計算し、`draw.rs`が描く。`measure.rs`は、描かずに位置と大きさを返す。

mod atlas;
mod base_image;
mod cache;
mod default_font;
mod draw;
mod enumerate;
mod gdi;
mod mask;
mod measure;
mod options;
mod placement;
mod raster;

use std::{
    cell::{Cell, RefCell},
    fmt,
    rc::Rc,
};

use dxrust_core::ColorData;

use self::{
    atlas::Atlas,
    cache::{Glyph, GlyphCache},
    gdi::{GdiFont, OutlineFormat},
    raster::{Bitmap, Coverage, EdgePattern, Scale},
};
pub(crate) use self::{
    default_font::{FontConfig, FontState},
    draw::to_text,
};
pub use self::{
    draw::{RotaStringOptions, StringColor},
    enumerate::{check_font_name, enum_font_name, enum_font_name_ex},
    measure::{DrawCharInfo, DrawStringSize},
    options::{CharSet, FontDrawType, FontOptions, FontType},
};
use crate::{
    CoreError,
    Dx,
    Error,
    GraphColorBitDepth,
    app::Inner,
    handle::{Handle, HandleType, Resource},
};

/// 文字を描くためのフォントです。DxLibのフォントハンドルに当たります。
///
/// [`Dx::create_font_to_handle`]で作ります。複製すると、字間などの設定も含めて、同じフォントを共有します。
/// すべての複製を破棄すると、フォントを解放します。`DeleteFontToHandle`に当たる関数はありません。
#[derive(Clone)]
#[doc(alias = "DeleteFontToHandle")]
#[doc(alias = "InitFontToHandle")]
#[doc(alias = "SetFontLostFlag")]
#[doc(alias = "CheckFontHandleValid")]
pub struct Font(Handle<FontResource>);

impl fmt::Debug for Font {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Font").finish_non_exhaustive()
    }
}

/// フォントの資源。
struct FontResource {
    gdi: GdiFont,
    /// 実際に使っている設定。
    options: FontOptions,
    /// 縁のないフォントでは`None`。
    edge: Option<EdgePattern>,
    /// 字形の画素の形式。
    color_data: ColorData,
    /// 1文字の幅の上限。
    max_width: i32,
    /// 縁を含む文字の高さ。
    height: i32,
    space: Cell<i32>,
    /// 設定していなければ`None`。
    line_space: Cell<Option<i32>>,
    cache: RefCell<GlyphCache>,
    atlas: RefCell<Atlas>,
}

/// 文字を並べ終えた位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LayoutEnd {
    /// 最後の行の、次の文字を並べる位置。字間を含む。
    position: i64,
    /// すべての行の中で、次の文字を並べる位置が、行の始まりから最も離れたところ。負の字間で戻っても、小さくならない。
    length: i64,
    /// 最初の行から見た、最後の行の位置。
    line: i64,
}

/// 並べた1文字。位置は、文字の並ぶ向きと、行の並ぶ向きで表す。
struct ArrangedChar {
    /// `text`の中のバイト位置。
    index: usize,
    ch: char,
    variation: Option<char>,
    /// 行の始まりから見た位置。
    position: i64,
    /// 最初の行から見た、行の位置。
    line: i64,
    /// 改行では`None`。
    glyph: Option<Rc<Glyph>>,
}

impl Resource for FontResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Font);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "名前 {}、大きさ {}", self.gdi.name, self.options.size)
    }
}

/// 異体字の番号を表す文字か。
pub(crate) fn is_variation(ch: char) -> bool {
    matches!(ch, '\u{e0100}'..='\u{e01ef}')
}

impl FontResource {
    fn new(inner: &Inner, options: &FontOptions) -> Result<Self, Error> {
        options.validate()?;
        let gdi = GdiFont::new(options)?;
        let edge = match options.edge_size {
            0 => None,
            size => Some(EdgePattern::new(size)?),
        };
        let edge_size = i32::from(options.edge_size) * 2;
        let height = (gdi.height + edge_size + 1) / 2 * 2;
        let max_width = ((gdi.max_width + edge_size + 7) / 8 * 8).max(height);

        let color_data = match (gdi.font_type, options.cache_color_bit_depth) {
            (FontType::Normal, _) => ColorData::A1R5G5B5,
            (_, GraphColorBitDepth::Bit16) => ColorData::ARGB4,
            (_, GraphColorBitDepth::Bit32) => ColorData::ARGB8,
        };
        let (width, screen_height) = inner.window.screen_size();
        let capacity = cache::capacity(
            max_width as u32,
            options.cache_char_num,
            u64::from(width) * u64::from(screen_height),
            inner.graphics.max_texture_size(),
            edge.is_some(),
        );
        Ok(Self {
            options: FontOptions {
                name: Some(gdi.name.clone()),
                font_type: gdi.font_type,
                char_set: Some(gdi.char_set),
                ..options.clone()
            },
            gdi,
            edge,
            color_data,
            max_width,
            height,
            space: Cell::new(0),
            line_space: Cell::new(None),
            cache: RefCell::new(GlyphCache::new(capacity)),
            atlas: RefCell::default(),
        })
    }

    fn line_space(&self) -> i32 {
        self.line_space
            .get()
            .unwrap_or(self.height - self.gdi.add_height)
    }

    /// 字形を返す。キャッシュになければ、作って加える。
    fn glyph(&self, ch: char, variation: Option<char>) -> Result<Rc<Glyph>, Error> {
        let key = (ch, variation);
        if let Some(glyph) = self.cache.borrow().get(key) {
            return Ok(glyph);
        }
        let glyph = Rc::new(self.create_glyph(ch, variation)?);
        self.cache.borrow_mut().insert(key, Rc::clone(&glyph));
        Ok(glyph)
    }

    fn create_glyph(&self, ch: char, variation: Option<char>) -> Result<Glyph, Error> {
        let bit16 = self.color_data != ColorData::ARGB8;
        let format = match (self.gdi.font_type, bit16) {
            (FontType::AntiAliasing, true) => OutlineFormat::Gray16,
            (FontType::AntiAliasing, false) => OutlineFormat::Gray64,
            _ => OutlineFormat::Mono,
        };
        let outline = self.gdi.outline(ch, variation, format)?;
        let scale = self.gdi.scale;
        let size = scale.size() as i32;
        // 4分の1画素を加えてから切り捨てる。
        let shrink = |value: i32| (value + size / 4).div_euclid(size);
        let edge_size = i32::from(self.options.edge_size) * 2;
        let advance = shrink(outline.advance) + edge_size;
        let bitmap = Bitmap {
            width: outline.width,
            pitch: outline.pitch,
            data: &outline.data,
        };
        if outline.width == 0 || outline.data.len() < outline.pitch {
            return Ok(Glyph {
                x: 0,
                y: 0,
                advance,
                body: None,
                edge: None,
                slot: Cell::default(),
            });
        }
        let coverage = match (scale, format) {
            _ if self.gdi.uses_text_out() => Coverage::from_gray(&bitmap, 1)?,
            (Scale::X1, OutlineFormat::Mono) => Coverage::from_mono(&bitmap)?,
            (Scale::X1, OutlineFormat::Gray16) => Coverage::from_gray(&bitmap, 16)?,
            (Scale::X1, OutlineFormat::Gray64) => Coverage::from_gray(&bitmap, 64)?,
            _ => {
                let skip_y = outline.y.rem_euclid(size) as usize;
                Coverage::from_scaled_mono(&bitmap, scale, skip_y, bit16)?
            }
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
            x: shrink(outline.x),
            y: outline.y.div_euclid(size),
            advance,
            body: Some(to_image(&body)?),
            edge: edge.as_ref().map(to_image).transpose()?,
            slot: Cell::default(),
        })
    }

    /// `text`の文字を順に並べ、`place`に渡す。`ignore_lf`なら、改行を無視し、`place`にも渡さない。
    fn arrange(
        &self,
        text: &str,
        ignore_lf: bool,
        mut place: impl FnMut(ArrangedChar) -> Result<(), Error>,
    ) -> Result<LayoutEnd, Error> {
        let line_space = i64::from(self.line_space());
        let space = i64::from(self.space.get());
        let mut end = LayoutEnd {
            position: 0,
            length: 0,
            line: 0,
        };
        let mut chars = text.char_indices().peekable();
        while let Some((index, ch)) = chars.next() {
            let arranged = ArrangedChar {
                index,
                ch,
                variation: None,
                position: end.position,
                line: end.line,
                glyph: None,
            };
            if ch == '\n' {
                if !ignore_lf {
                    place(arranged)?;
                    end.position = 0;
                    end.line += line_space;
                }
                continue;
            }
            let variation = chars
                .next_if(|(_, ch)| is_variation(*ch))
                .map(|(_, variation)| variation);
            let glyph = self.glyph(ch, variation)?;
            end.position += i64::from(glyph.advance) + space;
            if let Some((_, next)) = chars.peek() {
                end.position += i64::from(self.kerning(ch, *next));
            }
            end.length = end.length.max(end.position);
            place(ArrangedChar {
                variation,
                glyph: Some(glyph),
                ..arranged
            })?;
        }
        Ok(end)
    }

    /// 2つの文字を続けて並べるときの、間隔の調整。
    fn kerning(&self, first: char, second: char) -> i32 {
        self.gdi
            .kerning
            .get(&(first, second))
            .copied()
            .unwrap_or_default()
    }

    /// `text`の文字ごとに、文字列の始まりから見た画像の左上の位置と字形を、`place`に渡す。
    ///
    /// `vertical`なら、文字を上から下へ、行を右から左へ並べる。`ignore_lf`なら、改行を無視する。
    /// 見えない文字も、画像のない字形として渡す。改行は渡さない。
    fn layout(
        &self,
        text: &str,
        vertical: bool,
        ignore_lf: bool,
        mut place: impl FnMut(i64, i64, &Glyph) -> Result<(), Error>,
    ) -> Result<LayoutEnd, Error> {
        // 大きさの補正で増えた高さの半分だけ、行の始まりの側に寄せる。
        let offset = i64::from(self.gdi.add_height / 2);
        self.arrange(text, ignore_lf, |arranged| {
            let Some(glyph) = arranged.glyph else {
                return Ok(());
            };
            let (position, line) = (arranged.position, arranged.line);
            let (x, y) = if vertical {
                (-line - offset, position)
            } else {
                (position, line - offset)
            };
            place(x + i64::from(glyph.x), y + i64::from(glyph.y), &glyph)
        })
    }
}

/// 1つの文字を描くときの情報です。[`Dx::font_char_info`]が返します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontCharInfo {
    /// 文字を描く位置から見た、字形の左端のX座標。
    pub draw_x: i32,
    /// 文字を描く位置から見た、字形の上端のY座標。
    pub draw_y: i32,
    /// 次の文字を描くX座標。字間と、文字の組ごとの調整は含みません。
    pub next_char_x: i32,
    /// 字形の幅。空白などの見えない文字では0です。
    pub size_x: u32,
    /// 字形の高さ。空白などの見えない文字では0です。
    pub size_y: u32,
}

impl Font {
    pub(crate) fn new(inner: &Inner, options: &FontOptions) -> Result<Self, Error> {
        Ok(Self(Handle::new(inner, FontResource::new(inner, options)?)))
    }

    fn get(&self, inner: &Inner) -> Result<&FontResource, Error> {
        self.0.get(inner)
    }

    /// 作るときに指定した、文字の大きさ。
    pub(crate) fn size(&self, inner: &Inner) -> Result<u32, Error> {
        Ok(self.get(inner)?.options.size)
    }

    /// 改行のない`text`の次に、文字を並べる位置。
    pub(crate) fn line_width(&self, inner: &Inner, text: &str) -> Result<i64, Error> {
        let end = self
            .get(inner)?
            .layout(text, false, true, |_, _, _| Ok(()))?;
        Ok(end.position)
    }

    #[cfg(feature = "testing")]
    pub(crate) fn cached(&self, inner: &Inner, text: &str) -> Result<(usize, Vec<bool>), Error> {
        let cache = self.get(inner)?.cache.borrow();
        let cached = text.chars().map(|ch| cache.get((ch, None)).is_some());
        Ok((cache.len(), cached.collect()))
    }
}

/// フォントハンドルの関数です。
///
/// 終了した[`Dx`]や別の[`Dx`]で作った[`Font`]を渡すと、[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// フォントを作ります。`CreateFontToHandle`に当たります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{FontOptions, FontType};
    ///
    /// let font = dx.create_font_to_handle(&FontOptions {
    ///     size: 24,
    ///     font_type: FontType::AntiAliasing,
    ///     ..Default::default()
    /// })?;
    /// println!("{}", dx.font_name_to_handle(&font)?);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `options`の値が、[`FontOptions`]の説明にある範囲にないとき: [`CoreError::InvalidArgument`]
    /// - フォントを作れないとき: [`Error::Font`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    #[doc(alias = "CreateFontToHandleWithStrLen")]
    pub fn create_font_to_handle(&self, options: &FontOptions) -> Result<Font, Error> {
        Font::new(self.enter(), options)
    }

    /// フォントの設定を返します。`GetFontStateToHandle`に当たります。
    ///
    /// 作るときに指定した値のうち、次のものは、実際に使っている値に置き換えて返します。
    ///
    /// - `name`: 使われたフォントの名前。必ず`Some`です。
    /// - `char_set`: 使っている文字セット。必ず`Some`です。
    /// - `font_type`: 画像でできたフォントでは、必ず[`FontType::Normal`]です。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で作ったフォントのとき、[`Error::HandleOwnerMismatch`]を返します。
    pub fn font_state_to_handle(&self, font: &Font) -> Result<FontOptions, Error> {
        Ok(font.get(self.enter())?.options.clone())
    }

    /// 使われたフォントの名前を返します。`GetFontNameToHandle`に当たります。
    ///
    /// 指定した名前のフォントがなければ、代わりに使われたフォントの名前になります。
    /// 日本語のフォントの名前は、Windowsの言語によって、日本語か英語になります。
    ///
    /// # Errors
    ///
    /// [`Dx::font_state_to_handle`]と同じです。
    pub fn font_name_to_handle(&self, font: &Font) -> Result<String, Error> {
        Ok(font.get(self.enter())?.gdi.name.clone())
    }

    /// 文字の大きさを返します。`GetFontSizeToHandle`に当たります。作るときに指定した値です。
    ///
    /// # Errors
    ///
    /// [`Dx::font_state_to_handle`]と同じです。
    pub fn font_size_to_handle(&self, font: &Font) -> Result<u32, Error> {
        font.size(self.enter())
    }

    /// 縁の太さを返します。`GetFontEdgeSizeToHandle`に当たります。縁がなければ0です。
    ///
    /// # Errors
    ///
    /// [`Dx::font_state_to_handle`]と同じです。
    pub fn font_edge_size_to_handle(&self, font: &Font) -> Result<u8, Error> {
        Ok(font.get(self.enter())?.options.edge_size)
    }

    /// 字形を保存しておく文字の数を返します。`GetFontMaxCacheCharNumToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::font_state_to_handle`]と同じです。
    pub fn font_max_cache_char_num_to_handle(&self, font: &Font) -> Result<u32, Error> {
        Ok(font.get(self.enter())?.cache.borrow().capacity())
    }

    /// 文字の幅の目安を返します。`GetFontMaxWidthToHandle`に当たります。
    ///
    /// フォントの情報から決まる最大の幅に、縁と余裕を加えた値です。8の倍数に切り上げ、
    /// 文字の高さより小さければ、高さと同じにします。フォントによっては、これより幅の広い文字もあります。
    ///
    /// # Errors
    ///
    /// [`Dx::font_state_to_handle`]と同じです。
    pub fn font_max_width_to_handle(&self, font: &Font) -> Result<i32, Error> {
        Ok(font.get(self.enter())?.max_width)
    }

    /// ベースラインから文字の上端までの高さを返します。`GetFontAscentToHandle`に当たります。縁は含みません。
    ///
    /// # Errors
    ///
    /// [`Dx::font_state_to_handle`]と同じです。
    pub fn font_ascent_to_handle(&self, font: &Font) -> Result<i32, Error> {
        Ok(font.get(self.enter())?.gdi.ascent)
    }

    /// 字間を設定します。`SetFontSpaceToHandle`に当たります。既定値は0です。負の値で狭くなります。
    ///
    /// # Errors
    ///
    /// [`Dx::font_state_to_handle`]と同じです。
    pub fn set_font_space_to_handle(&self, font: &Font, pixel: i32) -> Result<(), Error> {
        font.get(self.enter())?.space.set(pixel);
        Ok(())
    }

    /// 字間を返します。`GetFontSpaceToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::font_state_to_handle`]と同じです。
    pub fn font_space_to_handle(&self, font: &Font) -> Result<i32, Error> {
        Ok(font.get(self.enter())?.space.get())
    }

    /// 改行したときに進む高さを設定します。`SetFontLineSpaceToHandle`に当たります。
    ///
    /// 既定値は、文字の大きさと縁の太さから決まる値です。
    ///
    /// # Errors
    ///
    /// [`Dx::font_state_to_handle`]と同じです。
    pub fn set_font_line_space_to_handle(&self, font: &Font, pixel: i32) -> Result<(), Error> {
        font.get(self.enter())?.line_space.set(Some(pixel));
        Ok(())
    }

    /// 改行したときに進む高さを返します。`GetFontLineSpaceToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::font_state_to_handle`]と同じです。
    pub fn font_line_space_to_handle(&self, font: &Font) -> Result<i32, Error> {
        Ok(font.get(self.enter())?.line_space())
    }

    /// 1つの文字を描くときの情報を返します。`GetFontCharInfo`に当たります。
    ///
    /// `text`の最初の文字を調べます。続きに異体字の番号を表す文字(U+E0100からU+E01EF)があれば、その異体字を調べます。
    ///
    /// # Errors
    ///
    /// - `text`が空のとき: [`CoreError::InvalidArgument`]
    /// - 字形を得られないとき: [`FontError::Glyph`](crate::FontError::Glyph)
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    /// - ほかは、[`Dx::font_state_to_handle`]と同じです。
    #[doc(alias = "GetFontCharInfoWithStrLen")]
    pub fn font_char_info(&self, font: &Font, text: &str) -> Result<FontCharInfo, Error> {
        let resource = font.get(self.enter())?;
        let mut chars = text.chars();
        let ch = chars
            .next()
            .ok_or(CoreError::invalid_argument("text", "文字がありません"))?;
        let glyph = resource.glyph(ch, chars.next().filter(|ch| is_variation(*ch)))?;
        let (size_x, size_y) = glyph.size();
        Ok(FontCharInfo {
            draw_x: glyph.x,
            draw_y: glyph.y - resource.gdi.add_height / 2,
            next_char_x: glyph.advance,
            size_x,
            size_y,
        })
    }

    /// 保存している字形をすべて捨てます。`ClearFontCacheToHandle`に当たります。字形は、次に使うときに作り直します。
    ///
    /// # Errors
    ///
    /// [`Dx::font_state_to_handle`]と同じです。
    pub fn clear_font_cache_to_handle(&self, font: &Font) -> Result<(), Error> {
        font.get(self.enter())?.cache.borrow_mut().clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 異体字の番号の範囲を調べる() {
        // Unicodeの「Variation Selectors Supplement」の範囲。
        for (ch, expected) in [
            ('\u{e00ff}', false),
            ('\u{e0100}', true),
            ('\u{e01ef}', true),
            ('\u{e01f0}', false),
        ] {
            assert_eq!(is_variation(ch), expected, "{ch:?}");
        }
    }
}
