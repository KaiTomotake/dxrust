//! GDIによるフォントの作成と、字形の取得。

use std::{cell::RefCell, collections::HashMap, ffi::c_void};

use windows::{
    Win32::{
        Foundation::{COLORREF, E_FAIL, E_POINTER, ERROR_ARITHMETIC_OVERFLOW, SIZE},
        Globalization::{
            SCRIPT_ANALYSIS,
            SCRIPT_ITEM,
            SCRIPT_VISATTR,
            ScriptFreeCache,
            ScriptItemize,
            ScriptShape,
            USP_E_SCRIPT_NOT_IN_FONT,
        },
        Graphics::Gdi::{
            BI_RGB,
            BITMAPINFO,
            BITMAPINFOHEADER,
            CreateCompatibleDC,
            CreateDIBSection,
            CreateFontIndirectW,
            DIB_RGB_COLORS,
            DeleteDC,
            DeleteObject,
            FIXED,
            FIXED_PITCH,
            GDI_ERROR,
            GET_GLYPH_OUTLINE_FORMAT,
            GGI_MARK_NONEXISTING_GLYPHS,
            GGO_BITMAP,
            GGO_GLYPH_INDEX,
            GGO_GRAY4_BITMAP,
            GGO_GRAY8_BITMAP,
            GLYPHMETRICS,
            GdiFlush,
            GetGlyphIndicesW,
            GetGlyphOutlineW,
            GetKerningPairsW,
            GetTextExtentPoint32W,
            GetTextFaceW,
            GetTextMetricsW,
            HBITMAP,
            HDC,
            HFONT,
            HGDIOBJ,
            KERNINGPAIR,
            LOGFONTW,
            MAT2,
            NONANTIALIASED_QUALITY,
            OPAQUE,
            SelectObject,
            SetBkColor,
            SetBkMode,
            SetTextColor,
            TEXTMETRICW,
            TMPF_VECTOR,
            TextOutW,
        },
    },
    core::PCWSTR,
};

use super::{
    CharSet,
    FontOptions,
    FontType,
    enumerate::{check_font_name, from_face_name, to_face_name},
    raster::{self, Bitmap, Coverage, Scale},
    source::{FontMetrics, GlyphShape},
};
use crate::{Error, FontError, OsError};

/// 名前を指定しないときに使うフォント。先にあるものから探す。
///
/// 1つ目は、原典が使う`ＭＳ ゴシック`。ほかは、Windowsに付属する日本語のフォントで、等幅のものを優先する。
const DEFAULT_FONT_NAMES: [&str; 4] = ["MS Gothic", "BIZ UDGothic", "Yu Gothic", "Meiryo"];

/// 直前のGDIの関数の失敗を、`Error`にする。GDIは、原因を設定しないことがある。
pub(super) fn last_error(operation: &'static str) -> OsError {
    let error = OsError::last(operation);
    if error.code() == 0 {
        OsError::new(operation, E_FAIL)
    } else {
        error
    }
}

/// 画面によらないデバイスコンテキスト。
pub(super) struct MemoryDc(HDC);

impl MemoryDc {
    pub(super) fn new() -> Result<Self, Error> {
        // SAFETY: 前提条件はない。
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return Err(FontError::from(last_error("CreateCompatibleDC")).into());
        }
        Ok(Self(dc))
    }

    pub(super) fn handle(&self) -> HDC {
        self.0
    }
}

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: このデバイスコンテキストを所有しており、ここで1回だけ解放する。
        let _ = unsafe { DeleteDC(self.0) };
    }
}

/// 所有するGDIのオブジェクト。
struct GdiObject(HGDIOBJ);

impl Drop for GdiObject {
    fn drop(&mut self) {
        // SAFETY: このオブジェクトを所有しており、ここで1回だけ解放する。
        // デバイスコンテキストに選択していたなら、先にそれを解放するか、選択を戻している。
        let _ = unsafe { DeleteObject(self.0) };
    }
}

/// 作成したフォントと、それを選択したデバイスコンテキスト。
struct SelectedFont {
    // 宣言した順に破棄される。選択したままのフォントは解放できないため、デバイスコンテキストを先に置く。
    dc: MemoryDc,
    _font: GdiObject,
    metrics: TEXTMETRICW,
}

impl SelectedFont {
    fn new(font: &LOGFONTW) -> Result<Self, Error> {
        let dc = MemoryDc::new()?;
        // SAFETY: `font`は有効な構造体で、名前はヌル文字で終わる。
        let handle: HFONT = unsafe { CreateFontIndirectW(font) };
        if handle.is_invalid() {
            return Err(FontError::from(last_error("CreateFontIndirectW")).into());
        }
        let font = GdiObject(handle.into());
        // SAFETY: どちらのハンドルも有効である。
        if unsafe { SelectObject(dc.handle(), font.0) }.is_invalid() {
            return Err(FontError::from(last_error("SelectObject")).into());
        }
        // この後で失敗しても、選択したフォントより先にデバイスコンテキストを解放する。
        let mut selected = Self {
            dc,
            _font: font,
            metrics: TEXTMETRICW::default(),
        };
        // SAFETY: デバイスコンテキストは有効で、`metrics`は書き込み可能である。
        if !unsafe { GetTextMetricsW(selected.dc.handle(), &mut selected.metrics) }.as_bool() {
            return Err(FontError::from(last_error("GetTextMetricsW")).into());
        }
        Ok(selected)
    }

    /// 字形の輪郭を持つか。画像でできたフォントでは`false`。
    fn has_outline(&self) -> bool {
        // 点の並びでできたフォントでは、`TMPF_VECTOR`が立たない。
        // 線だけのフォントでは立つが、字形を得られないので、実際に得て確かめる。
        if self.metrics.tmPitchAndFamily.0 & TMPF_VECTOR.0 == 0 {
            return false;
        }
        let mut metrics = GLYPHMETRICS::default();
        glyph_outline(&self.dc, ' '.into(), GGO_BITMAP, &mut metrics, None).is_ok()
    }

    /// 実際に選ばれたフォントの名前。
    fn face_name(&self) -> String {
        let mut name = [0; 64];
        // SAFETY: デバイスコンテキストは有効で、書き込む長さは、`name`の長さまでである。
        unsafe { GetTextFaceW(self.dc.handle(), Some(&mut name)) };
        from_face_name(&name)
    }

    /// 2つの文字の組と、間隔の調整。
    fn kerning_pairs(&self) -> Vec<KERNINGPAIR> {
        // SAFETY: デバイスコンテキストは有効である。
        let count = unsafe { GetKerningPairsW(self.dc.handle(), None) };
        let mut pairs = vec![KERNINGPAIR::default(); count as usize];
        if count > 0 {
            // SAFETY: 書き込む数は、`pairs`の長さまでである。
            let count = unsafe { GetKerningPairsW(self.dc.handle(), Some(&mut pairs)) };
            pairs.truncate(count as usize);
        }
        pairs
    }
}

/// `GetGlyphOutlineW`を、変形なしで呼ぶ。書き込んだか、必要なバイト数を返す。
fn glyph_outline(
    dc: &MemoryDc,
    code: u32,
    format: GET_GLYPH_OUTLINE_FORMAT,
    metrics: &mut GLYPHMETRICS,
    buffer: Option<&mut [u8]>,
) -> Result<usize, OsError> {
    const ONE: FIXED = FIXED { fract: 0, value: 1 };
    const ZERO: FIXED = FIXED { fract: 0, value: 0 };
    let identity = MAT2 {
        eM11: ONE,
        eM12: ZERO,
        eM21: ZERO,
        eM22: ONE,
    };
    let (data, len): (Option<*mut c_void>, u32) = match buffer {
        // 大きさは、この関数が返した`u32`の値である。
        Some(buffer) => (Some(buffer.as_mut_ptr().cast()), buffer.len() as u32),
        None => (None, 0),
    };
    // SAFETY: デバイスコンテキストは有効で、`metrics`は書き込み可能である。書き込む長さは、`buffer`の長さまでである。
    let size =
        unsafe { GetGlyphOutlineW(dc.handle(), code, format, metrics, len, data, &identity) };
    if size == GDI_ERROR as u32 {
        return Err(last_error("GetGlyphOutlineW"));
    }
    Ok(size as usize)
}

/// 縮める前の字形。
struct Outline {
    /// 画像の幅。見えない文字では0。
    width: usize,
    pitch: usize,
    data: Vec<u8>,
    /// 画像の左端の位置。
    x: i32,
    /// 文字の上端から見た、画像の上端の位置。
    y: i32,
    /// 次の文字までの幅。
    advance: i32,
}

/// 字形の画像の形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutlineFormat {
    /// 1画素が1ビット。
    Mono,
    /// 1画素が1バイトで、最も濃い値が16。
    Gray16,
    /// 1画素が1バイトで、最も濃い値が64。
    Gray64,
}

/// GDIのフォント。
pub(super) struct GdiFont {
    font: SelectedFont,
    pub(super) metrics: FontMetrics,
    scale: Scale,
    /// 字形の輪郭を持つか。`false`なら、文字列として描いて字形を得る。
    outline: bool,
    /// 調べた文字が、フォントにあるか。
    has_glyph: RefCell<HashMap<char, bool>>,
}

/// 名前を指定しないときに使うフォントを選ぶ。どれもなければ、GDIに任せるため`None`を返す。
fn default_font_name<'a>(
    names: &[&'a str],
    mut exists: impl FnMut(&str) -> Result<bool, Error>,
) -> Result<Option<&'a str>, Error> {
    for name in names {
        if exists(name)? {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

impl GdiFont {
    /// `options`は、検証済みでなければならない。
    pub(super) fn new(options: &FontOptions) -> Result<Self, Error> {
        let name = match &options.name {
            Some(name) => Some(name.as_str()),
            None => default_font_name(&DEFAULT_FONT_NAMES, |name| check_font_name(name, None))?,
        };
        Self::with_name(options, name)
    }

    fn with_name(options: &FontOptions, name: Option<&str>) -> Result<Self, Error> {
        let char_set = match (options.char_set, name) {
            (Some(char_set), _) => char_set,
            (None, None) => CharSet::ShiftJis,
            (None, Some(name)) => {
                // 縦書き用の名前は、列挙に含まれない。
                let name = name.strip_prefix('@').unwrap_or(name);
                if check_font_name(name, Some(CharSet::ShiftJis))? {
                    CharSet::ShiftJis
                } else {
                    CharSet::Default
                }
            }
        };
        let mut font = LOGFONTW {
            lfWeight: options.thickness as i32 * 100,
            lfItalic: options.italic.into(),
            // 名前がなければ、GDIがこの文字セットを持つフォントを選ぶ。
            lfCharSet: char_set.to_gdi(),
            lfQuality: NONANTIALIASED_QUALITY,
            lfPitchAndFamily: FIXED_PITCH.0,
            ..Default::default()
        };
        if let Some(name) = name {
            font.lfFaceName = to_face_name(name).ok_or(super::options::INVALID_NAME)?;
        }

        let mut select = |font_type: FontType| {
            select_font(
                &mut font,
                options.size,
                font_type.scale(),
                options.adjust_size,
            )
        };
        let mut font_type = options.font_type;
        if font_type.scale().size() > 1
            && let Some(name) = name
        {
            // 画像でできたフォントは、拡大した大きさを指定すると、別のフォントで代用されることがある。
            // 指定した大きさで、名前のとおりのものが見つかれば、それを使う。
            let (normal, _) = select(FontType::Normal)?;
            if !normal.has_outline() && normal.face_name().eq_ignore_ascii_case(name) {
                font_type = FontType::Normal;
            }
        }
        let (mut selected, mut add_height) = select(font_type)?;
        let mut outline = selected.has_outline();
        if !outline && font_type != FontType::Normal {
            // 画像でできたフォントには中間の濃さがないため、拡大せずに作り直す。
            font_type = FontType::Normal;
            (selected, add_height) = select(font_type)?;
            outline = selected.has_outline();
        }

        let scale = font_type.scale();
        let size = scale.size() as i32;
        let metrics = &selected.metrics;
        // 斜体の文字は、右にはみ出すため、1.35倍の幅とする。
        let max_width = if options.italic {
            let width = i64::from(metrics.tmMaxCharWidth) * 135 / i64::from(size) + 4 * 135;
            // 桁があふれる幅のフォントはない。
            i32::try_from(width / 100).unwrap_or(i32::MAX / 2)
        } else {
            metrics.tmMaxCharWidth / size + 4
        };
        let kerning = selected
            .kerning_pairs()
            .into_iter()
            .filter_map(|pair| {
                // サロゲートの片方は、文字にならない。
                let first = char::from_u32(pair.wFirst.into())?;
                let second = char::from_u32(pair.wSecond.into())?;
                let amount = (pair.iKernAmount + size / 4) / size;
                (amount != 0).then_some(((first, second), amount))
            })
            .collect();
        Ok(Self {
            metrics: FontMetrics {
                char_set,
                name: selected.face_name(),
                font_type,
                add_height,
                max_width,
                height: metrics.tmHeight / size + 1,
                ascent: (metrics.tmAscent + size / 2) / size,
                kerning,
            },
            scale,
            outline,
            has_glyph: RefCell::default(),
            font: selected,
        })
    }

    /// フォントに文字があるか。なければ、字形は、代わりの記号になる。
    pub(super) fn has_glyph(&self, ch: char) -> Result<bool, Error> {
        if let Some(has_glyph) = self.has_glyph.borrow().get(&ch) {
            return Ok(*has_glyph);
        }
        let has_glyph = self.find_glyph(ch).map_err(FontError::from)?;
        self.has_glyph.borrow_mut().insert(ch, has_glyph);
        Ok(has_glyph)
    }

    fn find_glyph(&self, ch: char) -> Result<bool, OsError> {
        let dc = &self.font.dc;
        let Ok(unit) = u16::try_from(u32::from(ch)) else {
            // 0番の字形は、フォントにない文字の代わりに使われる。
            return Ok(glyph_index(dc, ch, None)? != 0);
        };
        let mut index = 0;
        // SAFETY: デバイスコンテキストは有効で、文字列と`index`は、どちらも1要素である。
        let count = unsafe {
            GetGlyphIndicesW(
                dc.handle(),
                PCWSTR(&unit),
                1,
                &mut index,
                GGI_MARK_NONEXISTING_GLYPHS,
            )
        };
        if count == GDI_ERROR as u32 {
            return Err(last_error("GetGlyphIndicesW"));
        }
        Ok(index != 0xffff)
    }

    /// 縮めて濃さにした字形を得る。`variation`は異体字の番号を表す文字。`bit16`は、16ビットの形式にするか。
    pub(super) fn shape(
        &self,
        ch: char,
        variation: Option<char>,
        bit16: bool,
    ) -> Result<GlyphShape, Error> {
        let format = match (self.metrics.font_type, bit16) {
            (FontType::AntiAliasing, true) => OutlineFormat::Gray16,
            (FontType::AntiAliasing, false) => OutlineFormat::Gray64,
            _ => OutlineFormat::Mono,
        };
        let outline = self.outline(ch, variation, format)?;
        let scale = self.scale;
        let size = scale.size() as i32;
        // 4分の1画素を加えてから切り捨てる。
        let shrink = |value: i32| (value + size / 4).div_euclid(size);
        let mut shape = GlyphShape {
            x: shrink(outline.x),
            y: outline.y.div_euclid(size),
            advance: shrink(outline.advance),
            coverage: None,
        };
        if outline.width == 0 || outline.data.len() < outline.pitch {
            return Ok(shape);
        }
        let bitmap = Bitmap {
            width: outline.width,
            pitch: outline.pitch,
            data: &outline.data,
        };
        shape.coverage = Some(match (scale, format) {
            _ if !self.outline => Coverage::from_gray(&bitmap, 1)?,
            (Scale::X1, OutlineFormat::Mono) => Coverage::from_mono(&bitmap)?,
            (Scale::X1, OutlineFormat::Gray16) => Coverage::from_gray(&bitmap, 16)?,
            (Scale::X1, OutlineFormat::Gray64) => Coverage::from_gray(&bitmap, 64)?,
            _ => {
                let skip_y = outline.y.rem_euclid(size) as usize;
                Coverage::from_scaled_mono(&bitmap, scale, skip_y, bit16)?
            }
        });
        Ok(shape)
    }

    /// 縮める前の字形を得る。
    fn outline(
        &self,
        ch: char,
        variation: Option<char>,
        format: OutlineFormat,
    ) -> Result<Outline, Error> {
        if self.outline {
            self.glyph(ch, variation, format)
        } else {
            self.draw_text(ch, variation)
        }
        .map_err(|error| match error {
            Error::Font(FontError::Os(source)) => FontError::Glyph { ch, source }.into(),
            error => error,
        })
    }

    fn glyph(
        &self,
        ch: char,
        variation: Option<char>,
        format: OutlineFormat,
    ) -> Result<Outline, Error> {
        let dc = &self.font.dc;
        let mut flags = match format {
            OutlineFormat::Mono => GGO_BITMAP,
            OutlineFormat::Gray16 => GGO_GRAY4_BITMAP,
            OutlineFormat::Gray64 => GGO_GRAY8_BITMAP,
        };
        let code = if ch.len_utf16() > 1 || variation.is_some() {
            flags.0 |= GGO_GLYPH_INDEX.0;
            glyph_index(dc, ch, variation)
                .map_err(FontError::from)?
                .into()
        } else {
            ch.into()
        };
        let mut metrics = GLYPHMETRICS::default();
        let size = glyph_outline(dc, code, flags, &mut metrics, None).map_err(FontError::from)?;
        let advance = check_advance(metrics.gmCellIncX).map_err(FontError::from)?;
        // GDIは、空白でも大きさのある画像を返すことがある。
        if size == 0 || matches!(ch, ' ' | '\u{3000}') {
            return Ok(Outline {
                width: 0,
                pitch: 0,
                data: Vec::new(),
                x: 0,
                y: 0,
                advance,
            });
        }
        let mut data = raster::zeroed(size)?;
        glyph_outline(dc, code, flags, &mut metrics, Some(&mut data)).map_err(FontError::from)?;
        let width = metrics.gmBlackBoxX as usize;
        // どの形式も、行のバイト数は4の倍数である。
        let pitch = match format {
            OutlineFormat::Mono => width.div_ceil(8),
            OutlineFormat::Gray16 | OutlineFormat::Gray64 => width,
        }
        .next_multiple_of(4);
        Ok(Outline {
            width,
            pitch,
            data,
            x: metrics.gmptGlyphOrigin.x,
            y: self.font.metrics.tmAscent - metrics.gmptGlyphOrigin.y,
            advance,
        })
    }

    /// 文字列として描いて、字形を得る。画像でできたフォントに使う。画素は、1バイトが0か1になる。
    fn draw_text(&self, ch: char, variation: Option<char>) -> Result<Outline, Error> {
        let dc = self.font.dc.handle();
        let text = encode(ch, variation);
        let mut size = SIZE::default();
        // SAFETY: デバイスコンテキストは有効で、`size`は書き込み可能である。
        if !unsafe { GetTextExtentPoint32W(dc, &text, &mut size) }.as_bool() {
            return Err(FontError::from(last_error("GetTextExtentPoint32W")).into());
        }
        let (width, height) = (size.cx.max(0) as usize, size.cy.max(0) as usize);
        let mut outline = Outline {
            width,
            pitch: width,
            data: Vec::new(),
            x: 0,
            y: 0,
            advance: size.cx,
        };
        if width == 0 || height == 0 || matches!(ch, ' ' | '\u{3000}') {
            outline.width = 0;
            return Ok(outline);
        }

        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                // 負の高さは、上の行から並ぶことを表す。
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: `info`は、パレットを使わない有効な`BITMAPINFO`で、`bits`は書き込み可能である。
        let bitmap: HBITMAP =
            unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) }
                .map_err(|_| FontError::from(last_error("CreateDIBSection")))?;
        let bitmap = GdiObject(bitmap.into());
        if bits.is_null() {
            return Err(FontError::from(OsError::new("CreateDIBSection", E_POINTER)).into());
        }
        // SAFETY: デバイスコンテキストとビットマップは有効である。ビットマップの選択は、解放する前に戻す。
        let drawn = unsafe {
            let old = SelectObject(dc, bitmap.0);
            if old.is_invalid() {
                return Err(FontError::from(last_error("SelectObject")).into());
            }
            SetTextColor(dc, COLORREF(0xff_ffff));
            SetBkColor(dc, COLORREF(0));
            SetBkMode(dc, OPAQUE);
            let drawn = TextOutW(dc, 0, 0, &text).as_bool();
            let error = last_error("TextOutW");
            // 画素を直接読む前に、描画を済ませる。
            let _ = GdiFlush();
            SelectObject(dc, old);
            if drawn { Ok(()) } else { Err(error) }
        };
        drawn.map_err(FontError::from)?;
        outline.data = raster::zeroed(width * height)?;
        // SAFETY: 32ビットのビットマップの画素は、4バイトの境界から`width * height`個が隙間なく並ぶ。
        // `bitmap`を解放するまで有効で、描画は済んでいる。
        let pixels = unsafe { std::slice::from_raw_parts(bits.cast::<u32>(), width * height) };
        for (dest, pixel) in outline.data.iter_mut().zip(pixels) {
            *dest = u8::from(pixel & 0xff_ffff != 0);
        }
        Ok(outline)
    }
}

/// 次の文字までの幅を調べる。
///
/// 幅も字形の座標も16ビットなので、とても広い文字ではあふれる。フォントの中の幅は負にならないため、
/// 負の値は、あふれたことを表す。大きさには上限があり、文字の大きさの4倍までの幅なら、必ず負になる。
fn check_advance(advance: i16) -> Result<i32, OsError> {
    if advance < 0 {
        return Err(OsError::new(
            "GetGlyphOutlineW",
            ERROR_ARITHMETIC_OVERFLOW.to_hresult(),
        ));
    }
    Ok(advance.into())
}

/// 大きさの補正をして、フォントを作る。2つ目の値は、補正で増えた高さ。
fn select_font(
    font: &mut LOGFONTW,
    size: u32,
    scale: Scale,
    adjust: bool,
) -> Result<(SelectedFont, i32), Error> {
    let scale = scale.size() as i32;
    // 倍率を掛けた大きさは`MAX_SCALED_SIZE`以下なので、あふれない。
    let size = size as i32 * scale;
    font.lfHeight = size;
    let selected = SelectedFont::new(font)?;
    let metrics = &selected.metrics;
    let leading = metrics.tmInternalLeading + metrics.tmExternalLeading;
    if !adjust || leading <= 0 || leading >= metrics.tmHeight {
        return Ok((selected, 0));
    }
    // 上下の余白を除いた文字の高さが、指定した大きさになるようにする。
    font.lfHeight = (size as f32 / (1.0 - leading as f32 / metrics.tmHeight as f32)) as i32;
    let old_height = metrics.tmHeight;
    let selected = SelectedFont::new(font)?;
    let add_height = (selected.metrics.tmHeight - old_height) / scale;
    Ok((selected, add_height))
}

fn encode(ch: char, variation: Option<char>) -> Vec<u16> {
    [Some(ch), variation]
        .into_iter()
        .flatten()
        .collect::<String>()
        .encode_utf16()
        .collect()
}

/// 基本多言語面の外の文字と、異体字の、フォントの中の字形の番号を得る。
fn glyph_index(dc: &MemoryDc, ch: char, variation: Option<char>) -> Result<u16, OsError> {
    const MAX_GLYPHS: usize = 32;
    let text = encode(ch, variation);
    let mut items = [SCRIPT_ITEM::default(); 8];
    let mut item_num = 0;
    // SAFETY: `item_num`は書き込み可能である。`text`は4要素以下なので、終わりを示す要素を加えても、`items`に収まる。
    unsafe { ScriptItemize(&text, None, None, &mut items, &mut item_num) }
        .map_err(|error| OsError::new("ScriptItemize", error.code()))?;

    let mut cache = std::ptr::null_mut();
    let mut shape = |analysis: &mut SCRIPT_ANALYSIS| {
        let mut glyphs = [0; MAX_GLYPHS];
        let mut clusters = [0; MAX_GLYPHS];
        let mut attributes = [SCRIPT_VISATTR::default(); MAX_GLYPHS];
        let mut glyph_num = 0;
        // SAFETY: デバイスコンテキストは有効で、`cache`は、空か、同じフォントで作られたものである。
        // `clusters`は`text`の長さ以上、`glyphs`と`attributes`は`MAX_GLYPHS`の長さを持つ。
        unsafe {
            ScriptShape(
                dc.handle(),
                &mut cache,
                PCWSTR(text.as_ptr()),
                text.len() as i32,
                MAX_GLYPHS as i32,
                analysis,
                glyphs.as_mut_ptr(),
                clusters.as_mut_ptr(),
                attributes.as_mut_ptr(),
                &mut glyph_num,
            )
        }
        .map(|()| glyphs[0])
    };
    let mut analysis = items[0].a;
    let result = match shape(&mut analysis) {
        Err(error) if error.code() == USP_E_SCRIPT_NOT_IN_FONT => {
            // 文字の種類を区別しない。フォントにない文字では、その代わりの字形になる。
            // `eScript`は、下位の10ビットにある。
            analysis._bitfield &= !0x3ff;
            shape(&mut analysis)
        }
        result => result,
    };
    // SAFETY: `cache`は、`ScriptShape`が作ったものか、空である。
    let _ = unsafe { ScriptFreeCache(&mut cache) };
    result.map_err(|error| OsError::new("ScriptShape", error.code()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn あふれた幅をエラーにする() {
        for advance in [0, 1, i16::MAX] {
            assert_eq!(check_advance(advance), Ok(advance.into()));
        }
        // 32768と65535を16ビットにした値。
        for advance in [i16::MIN, -1] {
            // 上位は`FACILITY_WIN32`のエラー、下位は`ERROR_ARITHMETIC_OVERFLOW`の534。
            assert_eq!(
                check_advance(advance).unwrap_err().code() as u32,
                0x8007_0216
            );
        }
    }

    #[test]
    fn 既定のフォントは先にあるものから選ぶ() {
        // 1つ目は原典の既定のフォント。
        assert_eq!(DEFAULT_FONT_NAMES[0], "MS Gothic");
        for (installed, expected) in [
            (
                &["Meiryo", "Yu Gothic", "BIZ UDGothic", "MS Gothic"][..],
                Some("MS Gothic"),
            ),
            (
                &["Meiryo", "Yu Gothic", "BIZ UDGothic"],
                Some("BIZ UDGothic"),
            ),
            (&["Meiryo", "Yu Gothic"], Some("Yu Gothic")),
            (&["Arial", "Meiryo"], Some("Meiryo")),
            (&["Arial"], None),
        ] {
            let name = default_font_name(&DEFAULT_FONT_NAMES, |name| Ok(installed.contains(&name)));
            assert_eq!(name.unwrap(), expected);
        }
        let error = Error::from(FontError::from(OsError::new("f", E_FAIL)));
        assert_eq!(
            default_font_name(&["a"], |_| Err(error.clone())),
            Err(error.clone())
        );
    }

    #[test]
    fn 既定のフォントがどれもなければosに任せる() {
        let options = FontOptions::default();
        let font = GdiFont::with_name(&options, None).unwrap();
        assert!(!font.metrics.name.is_empty());
        // 日本語の文字セットを指定して選ばせる。
        assert_eq!(font.metrics.char_set, CharSet::ShiftJis);
        let expected = SelectedFont::new(&LOGFONTW {
            lfHeight: font.font.metrics.tmHeight,
            lfWeight: 600,
            lfCharSet: CharSet::ShiftJis.to_gdi(),
            lfPitchAndFamily: FIXED_PITCH.0,
            lfQuality: NONANTIALIASED_QUALITY,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(font.metrics.name, expected.face_name());
    }
}
