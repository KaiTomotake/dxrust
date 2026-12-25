//! フォントハンドルと字形。
//!
//! `gdi.rs`がGDIから、`data_file.rs`がフォントデータファイルから字形を得て、`raster.rs`が濃さを計算し、`cache.rs`が保存する。
//! `image_font.rs`が、文字の代わりの画像と代替フォントを探す。文字の位置の計算は、`FontResource::arrange`にまとめる。描画では、`atlas.rs`が字形をテクスチャに置き、
//! `placement.rs`が拡大や回転をした位置を計算し、`draw.rs`が描く。`measure.rs`は、描かずに位置と大きさを返す。

mod atlas;
mod base_image;
mod cache;
mod data_file;
mod data_font;
mod default_font;
mod draw;
mod enumerate;
mod font_file;
mod gdi;
mod image_font;
mod mask;
mod measure;
mod options;
mod placement;
mod raster;
mod source;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fmt,
    rc::Rc,
};

use dxrust_core::ColorData;

use self::{
    atlas::Atlas,
    cache::{Glyph, GlyphCache},
    gdi::GdiFont,
    image_font::{CharShape, FontImage, FoundFont, Substitution},
    raster::EdgePattern,
    source::{FontMetrics, Source},
};
pub(crate) use self::{
    default_font::{FontConfig, FontState},
    draw::to_text,
};
pub use self::{
    draw::{RotaStringOptions, StringColor},
    enumerate::{check_font_name, enum_font_name, enum_font_name_ex},
    font_file::FontFile,
    measure::{DrawCharInfo, DrawStringSize},
    options::{
        CharSet,
        FontDataFileOptions,
        FontDataOptions,
        FontDrawType,
        FontImageBitDepth,
        FontOptions,
        FontType,
    },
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
/// [`Dx::create_font_to_handle`]か[`Dx::load_font_data_to_handle`]などで作ります。複製すると、字間などの設定も含めて、同じフォントを共有します。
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
    source: Source,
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
    /// 文字の代わりに描く画像。
    images: RefCell<HashMap<char, Rc<FontImage>>>,
    /// 代替フォント。たどっても、自身には戻らない。
    substitutions: RefCell<Vec<Substitution>>,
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
    /// 最後の行の高さ。最後の文字に使ったフォントの、1行分の高さ。
    line_height: i64,
}

/// 文字の並べ方。
#[derive(Debug, Clone, Copy)]
struct ArrangeOptions {
    /// 改行を無視するか。
    ignore_lf: bool,
    /// 文字の代わりの画像を使うか。
    uses_images: bool,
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
    found: Option<FoundChar>,
}

/// 並べた文字に使うもの。
struct FoundChar {
    font: FoundFont,
    shape: CharShape,
}

impl FoundChar {
    /// 字間を含み、文字の組ごとの調整を含まない、次の文字までの間隔。`main`は、文字列に指定したフォント。
    fn width(&self, main: &FontResource) -> i64 {
        i64::from(self.shape.advance()) + i64::from(self.font.resource(main).space.get())
    }
}

/// 描く位置を決めた1文字。
struct PlacedChar<'a> {
    /// 文字列の始まりから見た、左上の位置。
    x: i64,
    y: i64,
    /// 最初の行から見た、行の位置。
    line: i64,
    /// 使うフォント。
    font: &'a FontResource,
    shape: &'a CharShape,
}

impl Resource for FontResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Font);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "名前 {}、大きさ {}",
            self.metrics().name,
            self.options.size
        )
    }

    fn release_device(&self) {
        self.atlas.borrow_mut().release_device();
    }
}

/// `i32`に収まらない位置を、端に寄せる。
fn clamp(value: i64) -> i32 {
    value.clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

/// 異体字の番号を表す文字か。
pub(crate) fn is_variation(ch: char) -> bool {
    matches!(ch, '\u{e0100}'..='\u{e01ef}')
}

impl FontResource {
    fn new(inner: &Inner, options: &FontOptions) -> Result<Self, Error> {
        options.validate()?;
        let source = Source::Gdi(GdiFont::new(options)?);
        Self::with_source(inner, source, options)
    }

    /// `options`のうち、`source`で決まる項目は、その値に置き換える。
    fn with_source(inner: &Inner, source: Source, options: &FontOptions) -> Result<Self, Error> {
        let metrics = source.metrics();
        let edge = match options.edge_size {
            0 => None,
            size => Some(EdgePattern::new(size)?),
        };
        let edge_size = i32::from(options.edge_size) * 2;
        let height = (metrics.height + edge_size + 1) / 2 * 2;
        let max_width = ((metrics.max_width + edge_size + 7) / 8 * 8).max(height);

        let color_data = match (metrics.font_type, options.cache_color_bit_depth) {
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
                name: Some(metrics.name.clone()),
                font_type: metrics.font_type,
                char_set: Some(metrics.char_set),
                ..options.clone()
            },
            source,
            edge,
            color_data,
            max_width,
            height,
            space: Cell::new(0),
            line_space: Cell::new(None),
            cache: RefCell::new(GlyphCache::new(capacity)),
            atlas: RefCell::default(),
            images: RefCell::default(),
            substitutions: RefCell::default(),
        })
    }

    fn metrics(&self) -> &FontMetrics {
        self.source.metrics()
    }

    /// 1行分の高さ。
    fn line_height(&self) -> i32 {
        self.height - self.metrics().add_height
    }

    fn line_space(&self) -> i32 {
        self.line_space.get().unwrap_or(self.line_height())
    }

    /// このフォントの字形を返す。代替フォントは使わない。キャッシュになければ、作って加える。
    fn glyph(&self, ch: char, variation: Option<char>) -> Result<Rc<Glyph>, Error> {
        let key = (ch, variation);
        if let Some(glyph) = self.cache.borrow().get(key) {
            return Ok(glyph);
        }
        let glyph = Rc::new(self.create_glyph(ch, variation)?);
        self.cache.borrow_mut().insert(key, Rc::clone(&glyph));
        Ok(glyph)
    }

    /// `text`の文字を順に並べ、`place`に渡す。改行を無視するなら、`place`にも渡さない。
    fn arrange(
        &self,
        text: &str,
        options: ArrangeOptions,
        mut place: impl FnMut(ArrangedChar) -> Result<(), Error>,
    ) -> Result<LayoutEnd, Error> {
        let line_space = i64::from(self.line_space());
        let line_height = i64::from(self.line_height());
        let mut end = LayoutEnd {
            position: 0,
            length: 0,
            line: 0,
            line_height,
        };
        let mut chars = text.char_indices().peekable();
        while let Some((index, ch)) = chars.next() {
            let arranged = ArrangedChar {
                index,
                ch,
                variation: None,
                position: end.position,
                line: end.line,
                found: None,
            };
            if ch == '\n' {
                if !options.ignore_lf {
                    place(arranged)?;
                    end.position = 0;
                    end.line += line_space;
                    end.line_height = line_height;
                }
                continue;
            }
            let variation = chars
                .next_if(|(_, ch)| is_variation(*ch))
                .map(|(_, variation)| variation);
            let font = self.find(ch, variation, options.uses_images)?;
            let shape = font.shape(self, ch, variation)?;
            let found = FoundChar { font, shape };
            end.position += found.width(self);
            end.line_height = i64::from(found.font.resource(self).line_height());
            if let Some((_, next)) = chars.peek() {
                end.position += i64::from(found.font.kerning(self, ch, *next));
            }
            end.length = end.length.max(end.position);
            place(ArrangedChar {
                variation,
                found: Some(found),
                ..arranged
            })?;
        }
        Ok(end)
    }

    /// このフォントで、2つの文字を続けて並べるときの、間隔の調整。
    fn kerning(&self, first: char, second: char) -> i32 {
        self.metrics()
            .kerning
            .get(&(first, second))
            .copied()
            .unwrap_or_default()
    }

    /// 大きさの補正に合わせて、文字を行の始まりの側に寄せる距離。
    fn line_shift(&self) -> i32 {
        self.metrics().add_height / 2
    }

    /// `text`の文字ごとに、描くものとその位置を、`place`に渡す。
    ///
    /// `vertical`なら、文字を上から下へ、行を右から左へ並べる。文字の向きは変えない。
    /// 見えない文字も渡す。改行は渡さない。
    fn layout(
        &self,
        text: &str,
        vertical: bool,
        options: ArrangeOptions,
        mut place: impl FnMut(PlacedChar<'_>) -> Result<(), Error>,
    ) -> Result<LayoutEnd, Error> {
        self.arrange(text, options, |arranged| {
            let Some(FoundChar { font, shape }) = &arranged.found else {
                return Ok(());
            };
            let (offset_x, offset_y) = font.offset();
            let font = font.resource(self);
            // 大きさの補正で増えた高さの半分だけ、行の始まりの側に寄せる。
            let shift = i64::from(font.line_shift());
            let (position, line) = (arranged.position, arranged.line);
            let (x, y) = if vertical {
                (-line - shift, position)
            } else {
                (position, line - shift)
            };
            let (shape_x, shape_y) = shape.position();
            place(PlacedChar {
                x: x + offset_x + i64::from(shape_x),
                y: y + offset_y + i64::from(shape_y),
                line,
                font,
                shape,
            })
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
        let options = ArrangeOptions {
            ignore_lf: true,
            uses_images: true,
        };
        let end = self.get(inner)?.arrange(text, options, |_| Ok(()))?;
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
        Ok(font.get(self.enter())?.metrics().name.clone())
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
        Ok(font.get(self.enter())?.metrics().ascent)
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
    /// 文字の代わりの画像や、代替フォントの文字を使う場合は、その位置と大きさを返します。
    ///
    /// # Errors
    ///
    /// - `text`が空のとき: [`CoreError::InvalidArgument`]
    /// - 字形を得られないとき: [`FontError::Glyph`](crate::FontError::Glyph)。フォントデータファイルに字形がないときは[`FontError::GlyphNotFound`](crate::FontError::GlyphNotFound)
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    /// - ほかは、[`Dx::font_state_to_handle`]と同じです。
    #[doc(alias = "GetFontCharInfoWithStrLen")]
    pub fn font_char_info(&self, font: &Font, text: &str) -> Result<FontCharInfo, Error> {
        let resource = font.get(self.enter())?;
        let mut chars = text.chars();
        let ch = chars
            .next()
            .ok_or(CoreError::invalid_argument("text", "文字がありません"))?;
        let variation = chars.next().filter(|ch| is_variation(*ch));
        let font = resource.find(ch, variation, true)?;
        let shape = font.shape(resource, ch, variation)?;
        let (x, y) = shape.position();
        let (offset_x, offset_y) = font.offset();
        let (size_x, size_y) = shape.size();
        Ok(FontCharInfo {
            draw_x: clamp(i64::from(x) + offset_x),
            draw_y: clamp(
                i64::from(y) + offset_y - i64::from(font.resource(resource).line_shift()),
            ),
            next_char_x: shape.advance(),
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
