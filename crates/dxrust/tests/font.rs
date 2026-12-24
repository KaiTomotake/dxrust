//! フォントハンドルと字形の試験。
//!
//! 字形の期待値は、`GetGlyphOutlineW`を直接呼んで得た画像に、原典の式を画素ごとに適用して求める。

mod common;

use std::collections::BTreeSet;

use dxrust::{
    BaseImage,
    CharSet,
    ColorData,
    ColorU8,
    CoreError,
    Dx,
    Error,
    Font,
    FontCharInfo,
    FontDrawType,
    FontOptions,
    FontType,
    GraphColorBitDepth,
    HandleType,
    check_font_name,
    enum_font_name,
    enum_font_name_ex,
    testing,
    windows::{
        Win32::{
            Foundation::{COLORREF, LPARAM, SIZE},
            Globalization::{
                SCRIPT_ITEM,
                SCRIPT_VISATTR,
                ScriptFreeCache,
                ScriptItemize,
                ScriptShape,
            },
            Graphics::Gdi::*,
        },
        core::PCWSTR,
    },
};

/// 試験に使うフォント。GitHubの`windows-latest`にあるもの。
const ARIAL: &str = "Arial";
const COURIER: &str = "Courier New";
const GOTHIC: &str = "MS Gothic";

const OPAQUE_WHITE: ColorU8 = ColorU8 {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};

/// 転送されなかった画素を見分けるための色。
const MARK: ColorU8 = ColorU8 {
    r: 1,
    g: 2,
    b: 3,
    a: 4,
};

fn init() -> Dx {
    common::builder().init().unwrap()
}

/// 使うフォントがあることを確かめる。なければ、別のフォントで試験しないように失敗させる。
fn options(name: &str, size: u32) -> FontOptions {
    assert!(check_font_name(name, None).unwrap(), "{name}がない");
    FontOptions {
        name: Some(name.into()),
        size,
        ..Default::default()
    }
}

fn is_invalid_argument(result: Result<impl Sized, Error>, expected: &str) -> bool {
    matches!(
        result,
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) if name == expected
    )
}

/// 試験から直接使うGDIのフォント。
struct Gdi {
    dc: HDC,
    font: HFONT,
    metrics: TEXTMETRICW,
}

impl Drop for Gdi {
    fn drop(&mut self) {
        // SAFETY: どちらも所有しており、1回だけ解放する。
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.font.into());
        }
    }
}

/// `GetGlyphOutlineW`の結果。
struct Outline {
    metrics: GLYPHMETRICS,
    data: Vec<u8>,
    pitch: usize,
}

impl Outline {
    /// 1画素が1ビットの画像の、`(x, y)`の点。画像の外は0とする。
    fn dot(&self, x: i32, y: i32) -> u32 {
        let (width, height) = (
            self.metrics.gmBlackBoxX as i32,
            self.metrics.gmBlackBoxY as i32,
        );
        if !(0..width).contains(&x) || !(0..height).contains(&y) {
            return 0;
        }
        let byte = self.data[y as usize * self.pitch + x as usize / 8];
        u32::from(byte >> (7 - x % 8) & 1)
    }
}

impl Gdi {
    /// 原典と同じ引数で、大きさを補正せずにフォントを作る。
    fn new(name: Option<&str>, height: i32, thickness: i32, italic: bool, set: CharSet) -> Self {
        let mut font = LOGFONTW {
            lfHeight: height,
            lfWeight: thickness * 100,
            lfItalic: italic.into(),
            lfCharSet: match set {
                CharSet::ShiftJis => SHIFTJIS_CHARSET,
                CharSet::Default => DEFAULT_CHARSET,
                CharSet::WesternEuropean => ANSI_CHARSET,
                set => panic!("{set:?}は使わない"),
            },
            lfQuality: NONANTIALIASED_QUALITY,
            lfPitchAndFamily: FIXED_PITCH.0,
            ..Default::default()
        };
        for (dest, unit) in font
            .lfFaceName
            .iter_mut()
            .zip(name.unwrap_or_default().encode_utf16())
        {
            *dest = unit;
        }
        let mut metrics = TEXTMETRICW::default();
        // SAFETY: `font`は有効で、`metrics`は書き込み可能である。
        unsafe {
            let dc = CreateCompatibleDC(None);
            let font = CreateFontIndirectW(&font);
            assert!(!dc.is_invalid() && !font.is_invalid());
            SelectObject(dc, font.into());
            assert!(GetTextMetricsW(dc, &mut metrics).as_bool());
            Self { dc, font, metrics }
        }
    }

    /// 原典と同じ計算で、行間の余白の分だけ大きくしたフォントを作る。2つ目の値は、増えた高さ。
    fn adjusted(name: &str, size: i32, thickness: i32, italic: bool, set: CharSet) -> (Self, i32) {
        let first = Self::new(Some(name), size, thickness, italic, set);
        let metrics = &first.metrics;
        let leading = metrics.tmInternalLeading + metrics.tmExternalLeading;
        if leading == 0 {
            return (first, 0);
        }
        let height = size as f32 / (1.0 - leading as f32 / metrics.tmHeight as f32);
        let second = Self::new(Some(name), height as i32, thickness, italic, set);
        let add = second.metrics.tmHeight - metrics.tmHeight;
        (second, add)
    }

    fn face_name(&self) -> String {
        let mut name = [0; 64];
        // SAFETY: 書き込む長さは、`name`の長さまでである。
        unsafe { GetTextFaceW(self.dc, Some(&mut name)) };
        String::from_utf16_lossy(&name)
            .trim_end_matches('\0')
            .into()
    }

    fn outline(&self, code: u32, format: GET_GLYPH_OUTLINE_FORMAT) -> Outline {
        let one = FIXED { fract: 0, value: 1 };
        let identity = MAT2 {
            eM11: one,
            eM22: one,
            ..Default::default()
        };
        let mut metrics = GLYPHMETRICS::default();
        // SAFETY: `metrics`は書き込み可能で、`data`は、1回目の呼び出しが返した大きさを持つ。
        let data = unsafe {
            let size = GetGlyphOutlineW(self.dc, code, format, &mut metrics, 0, None, &identity);
            assert_ne!(size, GDI_ERROR as u32, "{code:#x}");
            let mut data = vec![0_u8; size as usize];
            if size > 0 {
                let pointer = data.as_mut_ptr().cast();
                GetGlyphOutlineW(
                    self.dc,
                    code,
                    format,
                    &mut metrics,
                    size,
                    Some(pointer),
                    &identity,
                );
            }
            data
        };
        let width = metrics.gmBlackBoxX as usize;
        let row = if format.0 & 0x7f == GGO_BITMAP.0 {
            width.div_ceil(8)
        } else {
            width
        };
        Outline {
            metrics,
            data,
            pitch: row.next_multiple_of(4),
        }
    }

    /// Uniscribeで得た、フォントの中の字形の番号。
    fn glyph_index(&self, text: &str) -> u32 {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut items = [SCRIPT_ITEM::default(); 8];
        let mut num = 0;
        let mut cache = std::ptr::null_mut();
        let mut glyphs = [0; 16];
        let mut clusters = [0; 16];
        let mut attributes = [SCRIPT_VISATTR::default(); 16];
        // SAFETY: 配列は、渡した長さを持つ。
        unsafe {
            ScriptItemize(&text, None, None, &mut items, &mut num).unwrap();
            let mut shape = |item: &mut SCRIPT_ITEM| {
                ScriptShape(
                    self.dc,
                    &mut cache,
                    PCWSTR(text.as_ptr()),
                    text.len() as i32,
                    16,
                    &mut item.a,
                    glyphs.as_mut_ptr(),
                    clusters.as_mut_ptr(),
                    attributes.as_mut_ptr(),
                    &mut num,
                )
            };
            if shape(&mut items[0]).is_err() {
                // 文字の種類をフォントが持たない。`SCRIPT_UNDEFINED`にして、区別せずに探す。
                items[0].a._bitfield &= !0x3ff;
                shape(&mut items[0]).unwrap();
            }
            ScriptFreeCache(&mut cache).unwrap();
        }
        glyphs[0].into()
    }

    fn kerning_pairs(&self) -> Vec<KERNINGPAIR> {
        // SAFETY: `pairs`は、1回目の呼び出しが返した長さを持つ。
        unsafe {
            let num = GetKerningPairsW(self.dc, None);
            let mut pairs = vec![KERNINGPAIR::default(); num as usize];
            GetKerningPairsW(self.dc, Some(&mut pairs));
            pairs
        }
    }

    fn kerning(&self, first: char, second: char) -> i32 {
        self.kerning_pairs()
            .iter()
            .find(|pair| (pair.wFirst, pair.wSecond) == (first as u16, second as u16))
            .map_or(0, |pair| pair.iKernAmount)
    }
}

/// 原典の式で求めた字形。
struct Expected {
    info: FontCharInfo,
    /// 本体と縁の、画素のアルファ。縁がなければ、縁は空。
    body: Vec<u8>,
    edge: Vec<u8>,
}

/// 縁の太さごとの、縁にする画素か。`(dx, dy)`は、本体の画素から見た位置。原典の表と式による。
fn in_edge(size: i32, dx: i32, dy: i32) -> bool {
    const PATTERN3: [&str; 7] = [
        "0001000", "0111110", "0111110", "1111111", "0111110", "0111110", "0001000",
    ];
    match size {
        1 => (dx, dy) != (0, 0) && dx.abs() <= 1 && dy.abs() <= 1,
        3 => {
            dx.abs() <= 3
                && dy.abs() <= 3
                && PATTERN3[(dy + 3) as usize].as_bytes()[(dx + 3) as usize] == b'1'
        }
        _ => {
            let diameter = size as u32 * 2 + 1;
            let mut circle = BaseImage::new(diameter, diameter, ColorData::ARGB8).unwrap();
            circle.draw_circle(size, size, size as u32, OPAQUE_WHITE, true);
            circle
                .get_pixel(dx + size, dy + size)
                .is_ok_and(|color| color.a != 0)
        }
    }
}

/// 字形の濃さとアルファを、原典の縮小、縁取り、階調変換の式で求める。
fn expected(font: &Gdi, add_height: i32, code: u32, state: &FontOptions) -> Expected {
    let bit16 = state.cache_color_bit_depth == GraphColorBitDepth::Bit16;
    let index = code & 0x8000_0000 != 0;
    let code = code & 0x7fff_ffff;
    let format = |format: GET_GLYPH_OUTLINE_FORMAT| {
        GET_GLYPH_OUTLINE_FORMAT(format.0 | if index { GGO_GLYPH_INDEX.0 } else { 0 })
    };
    let (scale, max) = match (state.font_type, bit16) {
        (FontType::Normal, _) => (1, 1),
        (FontType::AntiAliasing, true) => (1, 16),
        (FontType::AntiAliasing, false) => (1, 64),
        (FontType::AntiAliasing4x4, true) => (4, 16),
        (FontType::AntiAliasing4x4, false) => (4, 64),
        (FontType::AntiAliasing8x8, true) => (8, 16),
        (FontType::AntiAliasing8x8, false) => (8, 64),
        (FontType::AntiAliasing16x16, true) => (16, 16),
        (FontType::AntiAliasing16x16, false) => (16, 255),
    };
    let gray = state.font_type == FontType::AntiAliasing;
    let outline = font.outline(
        code,
        format(match (gray, bit16) {
            (false, _) => GGO_BITMAP,
            (true, true) => GGO_GRAY4_BITMAP,
            (true, false) => GGO_GRAY8_BITMAP,
        }),
    );
    let edge = i32::from(state.edge_size);
    let metrics = &outline.metrics;
    let floor = |value: i32| (f64::from(value + scale / 4) / f64::from(scale)).floor() as i32;
    let next_char_x = floor(metrics.gmCellIncX.into()) + edge * 2;
    if outline.data.is_empty() {
        return Expected {
            info: FontCharInfo {
                draw_x: 0,
                draw_y: -(add_height / scale / 2),
                next_char_x,
                size_x: 0,
                size_y: 0,
            },
            body: Vec::new(),
            edge: Vec::new(),
        };
    }

    // 画像の上端の、文字の上端からの距離。
    let top = font.metrics.tmAscent - metrics.gmptGlyphOrigin.y;
    let draw_y = (f64::from(top) / f64::from(scale)).floor() as i32;
    let skip = top - draw_y * scale;
    let width = (metrics.gmBlackBoxX as i32 + scale - 1) / scale;
    let height = (metrics.gmBlackBoxY as i32 + skip + scale - 1) / scale;
    let level = |x: i32, y: i32| -> i32 {
        if !(0..width).contains(&x) || !(0..height).contains(&y) {
            return 0;
        }
        if gray {
            return outline.data[y as usize * outline.pitch + x as usize].into();
        }
        let count: u32 = (0..scale)
            .flat_map(|dy| (0..scale).map(move |dx| (dx, dy)))
            .map(|(dx, dy)| outline.dot(x * scale + dx, y * scale + dy - skip))
            .sum();
        let count = count as i32;
        match (scale, max) {
            (1, _) => count,
            (4, 64) => count * 4,
            (8, 16) => count / 4,
            (16, 16) => count / 16,
            (16, _) => count.min(255),
            _ => count,
        }
    };
    let alpha = |level: i32| match max {
        1 => level * 255,
        16 => (level - 1).max(0) * 17,
        64 => (level * 4 - 1).max(0),
        _ => level,
    } as u8;

    let mut result = Expected {
        info: FontCharInfo {
            draw_x: floor(metrics.gmptGlyphOrigin.x),
            draw_y: draw_y - add_height / scale / 2,
            next_char_x,
            size_x: (width + edge * 2) as u32,
            size_y: (height + edge * 2) as u32,
        },
        body: Vec::new(),
        edge: Vec::new(),
    };
    let pattern: Vec<(i32, i32)> = (-edge..=edge)
        .flat_map(|dy| (-edge..=edge).map(move |dx| (dx, dy)))
        .filter(|(dx, dy)| edge > 0 && in_edge(edge, *dx, *dy))
        .collect();
    for y in -edge..height + edge {
        for x in -edge..width + edge {
            let body = level(x, y);
            result.body.push(alpha(body));
            if edge == 0 {
                continue;
            }
            // 縁の形は点対称なので、同じ順に並べた位置を足すと、縁にする本体の画素が、左上から順に得られる。
            let mut value = 0;
            for (dx, dy) in &pattern {
                value += (max - value) * level(x + dx, y + dy) / max;
            }
            result.edge.push(alpha(if body == max { 0 } else { value }));
        }
    }
    result
}

/// 1文字を基本イメージに転送し、本体と縁の画素を返す。字形のない画素は`MARK`のままになる。
fn blt(dx: &Dx, font: &Font, text: &str, x: i32, y: i32) -> (BaseImage, BaseImage) {
    let mut body = BaseImage::new(120, 120, ColorData::ARGB8).unwrap();
    body.fill(MARK);
    let mut edge = body.clone();
    dx.font_base_image_blt_to_handle(x, y, text, &mut body, Some(&mut edge), font, false)
        .unwrap();
    (body, edge)
}

/// 字形の位置と画素が、原典の式の結果と一致することを確かめる。
#[track_caller]
fn assert_glyph(dx: &Dx, font: &Font, text: &str, expected: &Expected) {
    let options = dx.font_state_to_handle(font).unwrap();
    let label = format!("{text} {options:?}");
    let info = dx.font_char_info(font, text).unwrap();
    assert_eq!(info, expected.info, "{label}");

    let origin = (20, 20);
    let (body, edge) = blt(dx, font, text, origin.0, origin.1);
    let color = |a| {
        let color = if options.premul_alpha { a } else { 255 };
        ColorU8 {
            r: color,
            g: color,
            b: color,
            a,
        }
    };
    let (width, height) = (info.size_x as i32, info.size_y as i32);
    for y in 0..120 {
        for x in 0..120 {
            let (gx, gy) = (x - origin.0 - info.draw_x, y - origin.1 - info.draw_y);
            let inside = (0..width).contains(&gx) && (0..height).contains(&gy);
            let pixel = |pixels: &[u8]| {
                if inside && !pixels.is_empty() {
                    color(pixels[(gy * width + gx) as usize])
                } else {
                    MARK
                }
            };
            let place = format!("{label} ({gx}, {gy})");
            assert_eq!(
                body.get_pixel(x, y).unwrap(),
                pixel(&expected.body),
                "本体 {place}"
            );
            assert_eq!(
                edge.get_pixel(x, y).unwrap(),
                pixel(&expected.edge),
                "縁 {place}"
            );
        }
    }
}

const ALL_TYPES: [(FontType, i32); 5] = [
    (FontType::Normal, 1),
    (FontType::AntiAliasing, 1),
    (FontType::AntiAliasing4x4, 4),
    (FontType::AntiAliasing8x8, 8),
    (FontType::AntiAliasing16x16, 16),
];

#[test]
fn 字形が原典の式と一致する() {
    let _lock = common::lock();
    let dx = init();
    for (name, set, text) in [
        (ARIAL, CharSet::WesternEuropean, "Ag_"),
        (GOTHIC, CharSet::ShiftJis, "j永。"),
    ] {
        for (font_type, scale) in ALL_TYPES {
            let (gdi, add) = Gdi::adjusted(name, 27 * scale, 6, false, set);
            for (edge_size, cache_color_bit_depth, premul_alpha) in [
                (0, GraphColorBitDepth::Bit32, false),
                (0, GraphColorBitDepth::Bit16, true),
                (1, GraphColorBitDepth::Bit16, false),
                (1, GraphColorBitDepth::Bit32, true),
                (3, GraphColorBitDepth::Bit32, false),
                (6, GraphColorBitDepth::Bit32, false),
            ] {
                let options = FontOptions {
                    char_set: Some(set),
                    font_type,
                    edge_size,
                    cache_color_bit_depth,
                    premul_alpha,
                    ..options(name, 27)
                };
                let font = dx.create_font_to_handle(&options).unwrap();
                for ch in text.chars() {
                    let expected = expected(&gdi, add, ch.into(), &options);
                    // 何も描かれない字形を比べないようにする。
                    assert!(expected.body.iter().any(|a| *a > 64), "{ch}");
                    assert!(edge_size == 0 || expected.edge.iter().any(|a| *a > 0));
                    assert_glyph(&dx, &font, &ch.to_string(), &expected);
                }
            }
        }
    }
}

#[test]
fn 太さと斜体が字形に反映される() {
    let _lock = common::lock();
    let dx = init();
    let set = CharSet::WesternEuropean;
    let mut bodies = BTreeSet::new();
    // 太さ0は標準の太さで、このフォントでは1と同じ字形になる。
    for (thickness, italic) in [(0, false), (1, false), (10, false), (1, true)] {
        let options = FontOptions {
            char_set: Some(set),
            thickness,
            italic,
            font_type: FontType::AntiAliasing4x4,
            ..options(ARIAL, 40)
        };
        let (gdi, add) = Gdi::adjusted(ARIAL, 160, thickness as i32, italic, set);
        let font = dx.create_font_to_handle(&options).unwrap();
        let expected = expected(&gdi, add, 'H'.into(), &options);
        assert_glyph(&dx, &font, "H", &expected);
        assert_eq!(dx.font_state_to_handle(&font).unwrap().italic, italic);
        bodies.insert(expected.body);
    }
    assert_eq!(bodies.len(), 3);
}

#[test]
fn 最大幅() {
    let _lock = common::lock();
    let dx = init();
    let set = CharSet::WesternEuropean;
    let mut taller = 0;
    // 8の倍数に切り上げるので、式の違いが現れるように、多くの大きさで調べる。
    for (name, font_type, scale, sizes) in [
        (ARIAL, FontType::Normal, 1, 16..40),
        (ARIAL, FontType::AntiAliasing4x4, 4, 16..40),
        ("Fixedsys", FontType::Normal, 1, 16..17),
    ] {
        for size in sizes {
            for (italic, edge_size) in [(false, 0), (false, 1), (false, 7), (true, 0), (true, 3)] {
                let options = FontOptions {
                    char_set: Some(set),
                    italic,
                    edge_size,
                    font_type,
                    ..options(name, size)
                };
                let font = dx.create_font_to_handle(&options).unwrap();
                let (gdi, _) = Gdi::adjusted(name, size as i32 * scale, 6, italic, set);
                // 原典の式。斜体では1.35倍にし、8の倍数に切り上げる。高さが上回れば、高さにする。
                let max = gdi.metrics.tmMaxCharWidth;
                let edge = i32::from(edge_size) * 2;
                let width = if italic {
                    (max * 135 / scale + 540) / 100
                } else {
                    max / scale + 4
                };
                let width = (width + edge + 7) / 8 * 8;
                let height = (gdi.metrics.tmHeight / scale + 1 + edge + 1) / 2 * 2;
                taller += i32::from(height > width);
                assert_eq!(
                    dx.font_max_width_to_handle(&font).unwrap(),
                    width.max(height),
                    "{options:?}"
                );
            }
        }
    }
    assert!(taller > 0, "高さが上回る場合も試験する");
}

#[test]
fn 大きい文字の幅があふれない() {
    let _lock = common::lock();
    let dx = init();
    // どちらの文字の幅も、文字の大きさと同じか、大きさの補正のために、それより大きい。
    for (name, char_set, ch) in [
        (GOTHIC, CharSet::ShiftJis, '\u{3000}'),
        (ARIAL, CharSet::WesternEuropean, '—'),
    ] {
        for (font_type, scale, size) in [
            (FontType::Normal, 1, 4096),
            (FontType::AntiAliasing4x4, 4, 4096),
            (FontType::AntiAliasing8x8, 8, 4096),
            (FontType::AntiAliasing16x16, 16, 2048),
        ] {
            let options = FontOptions {
                font_type,
                char_set: Some(char_set),
                // 太字を合成すると幅が変わるので、標準の太さにする。
                thickness: 4,
                ..options(name, size)
            };
            let (gdi, _) = Gdi::adjusted(name, size as i32 * scale, 4, false, char_set);
            let mut width = 0;
            // SAFETY: デバイスコンテキストは有効で、1文字分の幅を書き込む。
            let ok = unsafe { GetCharWidth32W(gdi.dc, ch.into(), ch.into(), &mut width) };
            assert!(ok.as_bool());
            assert!(width >= size as i32 * scale);
            // 8倍と16倍では、16ビットの整数に収まらない。
            assert_eq!(width > i16::MAX.into(), scale >= 8, "{options:?}");
            let font = dx.create_font_to_handle(&options).unwrap();
            let info = dx.font_char_info(&font, &ch.to_string()).unwrap();
            assert_eq!(info.next_char_x, (width + scale / 4) / scale, "{options:?}");
        }
    }
}

#[test]
fn 大きさの補正を選べる() {
    let _lock = common::lock();
    let dx = init();
    let set = CharSet::WesternEuropean;
    for (font_type, scale) in ALL_TYPES {
        for edge_size in [0_u8, 3] {
            let adjusted = FontOptions {
                char_set: Some(set),
                font_type,
                edge_size,
                ..options(ARIAL, 32)
            };
            let plain = FontOptions {
                adjust_size: false,
                ..adjusted.clone()
            };
            let (gdi, add) = Gdi::adjusted(ARIAL, 32 * scale, 6, false, set);
            // 補正が必要なフォントで試験する。
            assert!(add > 0);
            let raw = Gdi::new(Some(ARIAL), 32 * scale, 6, false, set);
            for (options, gdi, add) in [(adjusted, &gdi, add), (plain, &raw, 0)] {
                let font = dx.create_font_to_handle(&options).unwrap();
                assert_glyph(&dx, &font, "A", &expected(gdi, add, 'A'.into(), &options));
                // 高さは2の倍数に切り上げる。行間には、補正で増えた高さを含めない。
                let edge = i32::from(edge_size) * 2;
                let height = (gdi.metrics.tmHeight / scale + 1 + edge + 1) / 2 * 2;
                assert_eq!(
                    dx.font_line_space_to_handle(&font).unwrap(),
                    height - add / scale
                );
                let ascent = (f64::from(gdi.metrics.tmAscent) / f64::from(scale)).round();
                assert_eq!(dx.font_ascent_to_handle(&font).unwrap(), ascent as i32);
                assert_eq!(dx.font_size_to_handle(&font).unwrap(), 32);
                assert_eq!(dx.font_edge_size_to_handle(&font).unwrap(), edge_size);
            }
        }
    }
}

#[test]
fn 空白は幅だけを持つ() {
    let _lock = common::lock();
    let dx = init();
    for (font_type, scale) in [
        (FontType::Normal, 1),
        (FontType::AntiAliasing, 1),
        (FontType::AntiAliasing4x4, 4),
    ] {
        for edge_size in [0, 2] {
            let options = FontOptions {
                font_type,
                edge_size,
                char_set: Some(CharSet::ShiftJis),
                ..options(GOTHIC, 20)
            };
            let font = dx.create_font_to_handle(&options).unwrap();
            let (gdi, add) = Gdi::adjusted(GOTHIC, 20 * scale, 6, false, CharSet::ShiftJis);
            for ch in [' ', '\u{3000}'] {
                let metrics = gdi.outline(ch.into(), GGO_BITMAP).metrics;
                let info = dx.font_char_info(&font, &ch.to_string()).unwrap();
                let advance = (i32::from(metrics.gmCellIncX) + scale / 4) / scale;
                assert!(advance > 0);
                assert_eq!(
                    info,
                    FontCharInfo {
                        draw_x: 0,
                        draw_y: -(add / scale / 2),
                        next_char_x: advance + i32::from(edge_size) * 2,
                        size_x: 0,
                        size_y: 0,
                    }
                );
                let (body, edge) = blt(&dx, &font, &ch.to_string(), 20, 20);
                assert!(body.color_rows().unwrap().flatten().all(|c| *c == MARK));
                assert!(edge.color_rows().unwrap().flatten().all(|c| *c == MARK));
            }
        }
    }
}

#[test]
fn 基本多言語面の外の文字と異体字を使える() {
    let _lock = common::lock();
    let dx = init();
    let options = FontOptions {
        char_set: Some(CharSet::ShiftJis),
        font_type: FontType::AntiAliasing,
        ..options(GOTHIC, 24)
    };
    let font = dx.create_font_to_handle(&options).unwrap();
    let (gdi, add) = Gdi::adjusted(GOTHIC, 24, 6, false, CharSet::ShiftJis);
    // U+2000B(丈の異体字)と、葛の2つの異体字。
    for text in ["\u{2000b}", "葛\u{e0100}", "葛\u{e0101}"] {
        let index = gdi.glyph_index(text) | 0x8000_0000;
        assert_glyph(&dx, &font, text, &expected(&gdi, add, index, &options));
    }
    let plain = dx.font_char_info(&font, "葛").unwrap();
    assert_eq!(dx.font_char_info(&font, "葛A").unwrap(), plain);
    let pixels = |text| blt(&dx, &font, text, 0, 0).0.into_data();
    let expected = pixels("葛A");
    assert_eq!(pixels("葛\u{e01ef}A"), expected);

    // フォントにない文字も、代わりの字形になる。
    let courier = dx.create_font_to_handle(&FontOptions {
        name: Some(COURIER.into()),
        ..options.clone()
    });
    let info = dx.font_char_info(&courier.unwrap(), "\u{1f600}").unwrap();
    assert!(info.next_char_x > 0);

    // 文字列の中の異体字は、直前の1文字だけに効き、幅を持たない。
    let (body, _) = blt(&dx, &font, "A葛\u{e0100}葛", 0, 0);
    let mut combined = BaseImage::new(120, 120, ColorData::ARGB8).unwrap();
    combined.fill(MARK);
    let mut x = 0;
    for text in ["A", "葛\u{e0100}", "葛"] {
        dx.font_base_image_blt_to_handle(x, 0, text, &mut combined, None, &font, false)
            .unwrap();
        x += dx.font_char_info(&font, text).unwrap().next_char_x;
    }
    assert_eq!(body.data(), combined.data());
}

#[test]
fn 画像でできたフォントを使える() {
    let _lock = common::lock();
    let dx = init();
    let name = "Fixedsys";
    let set = CharSet::WesternEuropean;
    // 拡大する種類を指定しても、拡大せずに2段階で描く。
    for (font_type, _) in ALL_TYPES {
        for edge_size in [0, 1] {
            let options = FontOptions {
                char_set: Some(set),
                font_type,
                edge_size,
                ..options(name, 16)
            };
            let font = dx.create_font_to_handle(&options).unwrap();
            let state = dx.font_state_to_handle(&font).unwrap();
            assert_eq!(state.font_type, FontType::Normal);
            assert_eq!(state.name.as_deref(), Some(name));

            let (gdi, add) = Gdi::adjusted(name, 16, 6, false, set);
            let (width, height, dots) = text_out(&gdi, "R");
            let edge = i32::from(edge_size);
            let dot = |x: i32, y: i32| {
                (0..width).contains(&x)
                    && (0..height).contains(&y)
                    && dots[(y * width + x) as usize]
            };
            assert!(dots.contains(&true) && dots.contains(&false));
            let mut expected = Expected {
                info: FontCharInfo {
                    draw_x: 0,
                    draw_y: -(add / 2),
                    next_char_x: width + edge * 2,
                    size_x: (width + edge * 2) as u32,
                    size_y: (height + edge * 2) as u32,
                },
                body: Vec::new(),
                edge: Vec::new(),
            };
            for y in -edge..height + edge {
                for x in -edge..width + edge {
                    let body = dot(x, y);
                    expected.body.push(u8::from(body) * 255);
                    if edge_size > 0 {
                        let near = (-1..=1).any(|dy| (-1..=1).any(|dx| dot(x + dx, y + dy)));
                        expected.edge.push(u8::from(near && !body) * 255);
                    }
                }
            }
            assert_glyph(&dx, &font, "R", &expected);
            // 空白は幅だけを持つ。
            let space = FontCharInfo {
                next_char_x: text_out(&gdi, " ").0 + edge * 2,
                size_x: 0,
                size_y: 0,
                ..expected.info
            };
            assert_eq!(dx.font_char_info(&font, " ").unwrap(), space);
        }
    }
}

/// `TextOutW`で描いた、文字列の幅と高さと、塗られた点。
fn text_out(gdi: &Gdi, text: &str) -> (i32, i32, Vec<bool>) {
    let text: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    // SAFETY: デバイスコンテキストは有効で、`size`は書き込み可能である。ビットマップは、選択を戻してから解放する。
    unsafe {
        assert!(GetTextExtentPoint32W(gdi.dc, &text, &mut size).as_bool());
        let bitmap = CreateBitmap(size.cx, size.cy, 1, 1, None);
        let old = SelectObject(gdi.dc, bitmap.into());
        SetTextColor(gdi.dc, COLORREF(0xff_ffff));
        SetBkColor(gdi.dc, COLORREF(0));
        assert!(TextOutW(gdi.dc, 0, 0, &text).as_bool());
        let dots = (0..size.cy)
            .flat_map(|y| (0..size.cx).map(move |x| (x, y)))
            .map(|(x, y)| GetPixel(gdi.dc, x, y).0 != 0)
            .collect();
        SelectObject(gdi.dc, old);
        assert!(DeleteObject(bitmap.into()).as_bool());
        (size.cx, size.cy, dots)
    }
}

/// `GetGlyphOutlineW`の情報から求めた、大きさを補正しない1倍のフォントの、文字の幅。
fn advance(gdi: &Gdi, ch: char) -> i32 {
    gdi.outline(ch.into(), GGO_BITMAP).metrics.gmCellIncX.into()
}

/// 指定した位置に1文字ずつ転送したイメージを作る。
fn compose(dx: &Dx, font: &Font, glyphs: &[(char, i32, i32)]) -> (Vec<u8>, Vec<u8>) {
    let mut body = BaseImage::new(120, 120, ColorData::ARGB8).unwrap();
    body.fill(MARK);
    let mut edge = body.clone();
    for (ch, x, y) in glyphs {
        let text = ch.to_string();
        dx.font_base_image_blt_to_handle(*x, *y, &text, &mut body, Some(&mut edge), font, false)
            .unwrap();
    }
    (body.into_data(), edge.into_data())
}

#[test]
fn 文字を並べる位置() {
    let _lock = common::lock();
    let dx = init();
    let set = CharSet::WesternEuropean;
    let (gdi, add) = Gdi::adjusted(ARIAL, 20, 6, false, set);
    assert!(add >= 2);
    for edge_size in [0, 1] {
        let font = dx
            .create_font_to_handle(&FontOptions {
                char_set: Some(set),
                edge_size,
                ..options(ARIAL, 20)
            })
            .unwrap();
        let edge = i32::from(edge_size) * 2;
        let width = |ch| advance(&gdi, ch) + edge;
        let blt = |x, y, text, vertical| {
            let mut body = BaseImage::new(120, 120, ColorData::ARGB8).unwrap();
            body.fill(MARK);
            let mut edge = body.clone();
            dx.font_base_image_blt_to_handle(
                x,
                y,
                text,
                &mut body,
                Some(&mut edge),
                &font,
                vertical,
            )
            .unwrap();
            (body.into_data(), edge.into_data())
        };
        assert_eq!(dx.font_space_to_handle(&font).unwrap(), 0);
        let line = dx.font_line_space_to_handle(&font).unwrap();

        // 横に並べ、改行で次の行の始めに戻る。空白は幅だけを進める。
        let expected = compose(
            &dx,
            &font,
            &[
                ('i', 5, 3),
                ('m', 5 + width('i') + width(' '), 3),
                ('g', 5, 3 + line),
            ],
        );
        assert_eq!(blt(5, 3, "i m\ng", false), expected);

        // 字間と行間。空白にも字間を加える。
        dx.set_font_space_to_handle(&font, 3).unwrap();
        dx.set_font_line_space_to_handle(&font, 40).unwrap();
        assert_eq!(dx.font_space_to_handle(&font).unwrap(), 3);
        assert_eq!(dx.font_line_space_to_handle(&font).unwrap(), 40);
        let expected = compose(
            &dx,
            &font,
            &[
                ('i', 5, 3),
                ('m', 5 + width('i') + width(' ') + 6, 3),
                ('g', 5, 43),
                ('x', 5, 83),
            ],
        );
        assert_eq!(blt(5, 3, "i m\ng\nx", false), expected);

        // 縦に並べると、行は左に進む。補正の分のずれは、縦ではなく横に付く。
        let half = add / 2;
        let expected = compose(
            &dx,
            &font,
            &[
                ('i', 70 - half, 5 + half),
                ('m', 70 - half, 5 + half + width('i') + 3),
                ('g', 30 - half, 5 + half),
            ],
        );
        assert_eq!(blt(70, 5, "im\ng", true), expected);

        // 改行を無視する設定。
        assert!(!dx.font_ignore_lf_flag());
        dx.set_font_ignore_lf_flag(true);
        assert!(dx.font_ignore_lf_flag());
        let expected = compose(&dx, &font, &[('i', 5, 3), ('g', 8 + width('i'), 3)]);
        assert_eq!(blt(5, 3, "i\n\ng\n", false), expected);
        dx.set_font_ignore_lf_flag(false);

        // 負の字間。複製したハンドルは、設定を共有する。
        dx.set_font_space_to_handle(&font.clone(), -2).unwrap();
        let expected = compose(&dx, &font, &[('i', 5, 3), ('g', 3 + width('i'), 3)]);
        assert_eq!(blt(5, 3, "ig", false), expected);

        // 空の文字列では何もしない。
        assert_eq!(blt(5, 3, "", false), compose(&dx, &font, &[]));
    }
}

#[test]
fn 文字の組ごとに間隔を調整する() {
    let _lock = common::lock();
    let dx = init();
    let set = CharSet::WesternEuropean;
    for (font_type, scale) in ALL_TYPES {
        let (gdi, _) = Gdi::adjusted(ARIAL, 30 * scale, 6, false, set);
        // 原典と同じく、0の側に切り捨てる。
        let kerning = |first, second| (gdi.kerning(first, second) + scale / 4) / scale;
        assert!(kerning('A', 'V') < 0, "調整のある組で試験する");
        assert_eq!(gdi.kerning('H', 'H'), 0);
        let font = dx
            .create_font_to_handle(&FontOptions {
                char_set: Some(set),
                font_type,
                ..options(ARIAL, 30)
            })
            .unwrap();
        let width = |text| dx.font_char_info(&font, text).unwrap().next_char_x;
        for vertical in [false, true] {
            let mut body = BaseImage::new(120, 120, ColorData::ARGB8).unwrap();
            body.fill(MARK);
            let mut expected = body.clone();
            dx.font_base_image_blt_to_handle(5, 5, "AVHH", &mut body, None, &font, vertical)
                .unwrap();
            let second = 5 + width("A") + kerning('A', 'V');
            let third = second + width("V") + kerning('V', 'H');
            let fourth = third + width("H");
            for (text, position) in [("A", 5), ("V", second), ("H", third), ("H", fourth)] {
                let (x, y) = if vertical {
                    (5, position)
                } else {
                    (position, 5)
                };
                dx.font_base_image_blt_to_handle(x, y, text, &mut expected, None, &font, vertical)
                    .unwrap();
            }
            assert_eq!(body.data(), expected.data(), "{font_type:?} {vertical}");
        }

        // 端数の処理で結果が変わる組でも確かめる。
        if scale == 1 {
            continue;
        }
        let rounded = |size: i32| {
            let (gdi, _) = Gdi::adjusted(ARIAL, size * scale, 6, false, set);
            let char = |unit| char::from_u32(u32::from(unit)).filter(char::is_ascii_alphabetic);
            gdi.kerning_pairs()
                .into_iter()
                .filter_map(|pair| {
                    Some((char(pair.wFirst)?, char(pair.wSecond)?, pair.iKernAmount))
                })
                .find(|(_, _, amount)| (amount + scale / 4) / scale != amount / scale)
                .map(|pair| (size, pair))
        };
        let pair = (20..50).find_map(rounded);
        let (size, (first, second, amount)) = pair.expect("端数で結果が変わる組がない");
        let font = dx
            .create_font_to_handle(&FontOptions {
                char_set: Some(set),
                font_type,
                ..options(ARIAL, size as u32)
            })
            .unwrap();
        let width = |text| dx.font_char_info(&font, text).unwrap().next_char_x;
        let amount = (amount + scale / 4) / scale;
        let mut body = BaseImage::new(120, 120, ColorData::ARGB8).unwrap();
        body.fill(MARK);
        let mut expected = body.clone();
        let text = format!("{first}{second}");
        dx.font_base_image_blt_to_handle(5, 5, &text, &mut body, None, &font, false)
            .unwrap();
        let first = first.to_string();
        let x = 5 + width(&first) + amount;
        for (text, x) in [(first, 5), (second.to_string(), x)] {
            dx.font_base_image_blt_to_handle(x, 5, &text, &mut expected, None, &font, false)
                .unwrap();
        }
        assert_eq!(body.data(), expected.data(), "{font_type:?} {text}");
    }
}

#[test]
fn 基本イメージの形式と範囲() {
    let _lock = common::lock();
    let dx = init();
    let font = dx
        .create_font_to_handle(&FontOptions {
            font_type: FontType::AntiAliasing,
            ..options(ARIAL, 30)
        })
        .unwrap();
    let (full, _) = blt(&dx, &font, "Wg", 20, 20);
    // はみ出した部分は無視する。
    for (x, y) in [(-10, -8), (12, 9)] {
        let mut small = BaseImage::new(25, 24, ColorData::ARGB8).unwrap();
        small.fill(MARK);
        dx.font_base_image_blt_to_handle(x, y, "Wg", &mut small, None, &font, false)
            .unwrap();
        for small_y in 0..24 {
            for small_x in 0..25 {
                assert_eq!(
                    small.get_pixel(small_x, small_y).unwrap(),
                    full.get_pixel(small_x - x + 20, small_y - y + 20).unwrap(),
                    "({small_x}, {small_y})"
                );
            }
        }
    }
    // 座標があふれても、何も描かずに終わる。
    for (x, y) in [
        (i32::MAX, i32::MAX),
        (i32::MIN, i32::MIN),
        (i32::MAX, i32::MIN),
    ] {
        for vertical in [false, true] {
            let mut image = BaseImage::new(8, 8, ColorData::ARGB8).unwrap();
            dx.set_font_line_space_to_handle(&font, i32::MAX).unwrap();
            dx.set_font_space_to_handle(&font, i32::MIN).unwrap();
            dx.font_base_image_blt_to_handle(
                x,
                y,
                "WWW\nWWW\nW",
                &mut image,
                None,
                &font,
                vertical,
            )
            .unwrap();
            assert!(image.data().iter().all(|byte| *byte == 0));
        }
    }
    dx.set_font_space_to_handle(&font, 0).unwrap();
    // 下に大きくはみ出した行が、画面の中に回り込まない。
    let mut image = BaseImage::new(40, 40, ColorData::ARGB8).unwrap();
    dx.font_base_image_blt_to_handle(0, i32::MAX, "\nW", &mut image, None, &font, false)
        .unwrap();
    assert!(image.data().iter().all(|byte| *byte == 0));

    // ほかの形式には、色を変換して書き込む。アルファのない形式では、字形の四角全体が白になる。
    let mut image = BaseImage::new(120, 120, ColorData::RGB8).unwrap();
    dx.font_base_image_blt_to_handle(20, 20, "W", &mut image, None, &font, false)
        .unwrap();
    let info = dx.font_char_info(&font, "W").unwrap();
    for y in 0..120 {
        for x in 0..120 {
            let inside = (0..info.size_x as i32).contains(&(x - 20 - info.draw_x))
                && (0..info.size_y as i32).contains(&(y - 20 - info.draw_y));
            let color = image.get_pixel(x, y).unwrap();
            assert_eq!(color.r == 255, inside, "({x}, {y})");
        }
    }

    // 縁のイメージの大きさが違えば、何も描かない。
    for (width, height) in [(119, 120), (120, 121)] {
        let mut body = BaseImage::new(120, 120, ColorData::ARGB8).unwrap();
        let mut edge = BaseImage::new(width, height, ColorData::ARGB8).unwrap();
        let result =
            dx.font_base_image_blt_to_handle(0, 0, "W", &mut body, Some(&mut edge), &font, false);
        assert!(is_invalid_argument(result, "dest_edge"));
        assert!(body.data().iter().all(|byte| *byte == 0));
    }
}

#[test]
fn キャッシュは古い文字から捨てる() {
    let _lock = common::lock();
    let dx = init();
    let font = dx
        .create_font_to_handle(&FontOptions {
            cache_char_num: Some(3),
            ..options(ARIAL, 16)
        })
        .unwrap();
    let cached = |num, text: &str, expected: &[bool]| {
        let cache = testing::font_cache(&dx, &font, text).unwrap();
        assert_eq!(cache, (num, expected.to_vec()), "{text}");
    };
    assert_eq!(dx.font_max_cache_char_num_to_handle(&font).unwrap(), 3);
    cached(0, "a", &[false]);
    dx.font_char_info(&font, "a").unwrap();
    dx.font_char_info(&font, "b").unwrap();
    // 使い直しても、新しくはならない。
    dx.font_char_info(&font, "a").unwrap();
    cached(2, "abc", &[true, true, false]);
    let (before, _) = blt(&dx, &font, "abcde", 5, 5);
    cached(3, "abcde", &[false, false, true, true, true]);
    // 1回に使う文字が、保存できる数より多くても、結果は変わらない。
    let large = dx.create_font_to_handle(&options(ARIAL, 16)).unwrap();
    assert_eq!(before.data(), blt(&dx, &large, "abcde", 5, 5).0.data());
    assert_eq!(
        testing::font_cache(&dx, &large, "abcdef").unwrap(),
        (5, vec![true, true, true, true, true, false])
    );

    dx.clear_font_cache_to_handle(&font).unwrap();
    cached(0, "cde", &[false; 3]);
    assert_eq!(before.data(), blt(&dx, &font, "abcde", 5, 5).0.data());
}

#[test]
fn 保存する文字の数が画面の大きさで変わる() {
    let _lock = common::lock();
    // 原典の式で、テクスチャの大きさを求める。
    let expected = |cell: i32, area: i32| {
        let (mut width, mut height) = (8, 8);
        loop {
            let num = (width / cell) * (height / cell);
            if num >= 2024 {
                return 2024;
            }
            if width * height >= area * 85 / 100 && num >= 10 {
                return num as u32;
            }
            if width > height {
                height *= 2;
            } else {
                width *= 2;
            }
        }
    };
    let mut nums = BTreeSet::new();
    for (width, height) in [(320, 240), (1280, 720)] {
        let dx = common::builder().graph_mode(width, height).init().unwrap();
        for edge_size in [0, 4] {
            let font = dx
                .create_font_to_handle(&FontOptions {
                    edge_size,
                    ..options(ARIAL, 40)
                })
                .unwrap();
            let cell = dx.font_max_width_to_handle(&font).unwrap();
            let num = dx.font_max_cache_char_num_to_handle(&font).unwrap();
            assert_eq!(num, expected(cell, (width * height) as i32));
            nums.insert(num);
        }
    }
    assert!(nums.len() >= 2, "{nums:?}");
}

unsafe extern "system" fn add_name(
    font: *const LOGFONTW,
    _: *const TEXTMETRICW,
    font_type: u32,
    names: LPARAM,
) -> i32 {
    // SAFETY: `all_fonts`が渡した値で、呼び出しの間は有効である。
    let (font, names) = unsafe {
        (
            &*font.cast::<ENUMLOGFONTEXW>(),
            &mut *(names.0 as *mut Vec<(String, bool)>),
        )
    };
    let name = String::from_utf16_lossy(&font.elfFullName);
    let name = name.split('\0').next().unwrap().to_owned();
    names.push((name, font_type & TRUETYPE_FONTTYPE != 0));
    1
}

/// `EnumFontFamiliesExW`が返す、すべての名前と、TrueTypeか。
fn all_fonts(name: &str, char_set: FONT_CHARSET) -> Vec<(String, bool)> {
    let mut font = LOGFONTW {
        lfCharSet: char_set,
        ..Default::default()
    };
    for (dest, unit) in font.lfFaceName.iter_mut().zip(name.encode_utf16()) {
        *dest = unit;
    }
    let mut names = Vec::new();
    // SAFETY: `font`は有効で、`names`は呼び出しの間だけ使う。
    unsafe {
        let dc = GetDC(None);
        EnumFontFamiliesExW(
            dc,
            &font,
            Some(add_name),
            LPARAM(std::ptr::from_mut(&mut names) as isize),
            0,
        );
        ReleaseDC(None, dc);
    }
    names
}

/// 縦書き用のものを除き、重複を除いた名前。
fn unique(fonts: Vec<(String, bool)>, true_type_only: bool) -> Vec<String> {
    let mut names = Vec::new();
    for (name, true_type) in fonts {
        if !name.starts_with('@') && (true_type || !true_type_only) && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

#[test]
fn フォントを列挙する() {
    let _lock = common::lock();
    let gothic = |names: &[String]| {
        names
            .iter()
            .any(|name| name == GOTHIC || name == "ＭＳ ゴシック")
    };
    let has = |names: &[String], name: &str| names.iter().any(|found| found == name);
    // Wineでは「Fixedsys Regular」になる。
    let is_fixedsys = |name: &String| name.starts_with("Fixedsys");

    let all = enum_font_name(false).unwrap();
    assert!(has(&all, ARIAL) && has(&all, COURIER) && gothic(&all));
    assert_eq!(all, unique(all_fonts("", DEFAULT_CHARSET), false));
    // 画像でできたフォントも含む。
    assert!(all.iter().any(is_fixedsys));

    let japanese = enum_font_name(true).unwrap();
    assert!(gothic(&japanese));
    assert!(!has(&japanese, ARIAL) && !japanese.iter().any(is_fixedsys));
    assert_eq!(japanese, unique(all_fonts("", SHIFTJIS_CHARSET), true));

    // 文字セットごと。
    assert_eq!(enum_font_name_ex(None, None).unwrap(), all);
    for (char_set, gdi) in [
        (CharSet::Default, DEFAULT_CHARSET),
        (CharSet::ShiftJis, SHIFTJIS_CHARSET),
        (CharSet::Hangeul, HANGEUL_CHARSET),
        (CharSet::Big5, CHINESEBIG5_CHARSET),
        (CharSet::Gb2312, GB2312_CHARSET),
        (CharSet::WesternEuropean, ANSI_CHARSET),
    ] {
        assert_eq!(
            enum_font_name_ex(None, Some(char_set)).unwrap(),
            unique(all_fonts("", gdi), false),
            "{char_set:?}"
        );
    }

    // 名前ごと。
    let arial = enum_font_name_ex(Some(ARIAL), None).unwrap();
    assert!(has(&arial, "Arial") && has(&arial, "Arial Bold"));
    assert_eq!(arial, unique(all_fonts(ARIAL, DEFAULT_CHARSET), false));
    assert!(
        enum_font_name_ex(Some(ARIAL), Some(CharSet::ShiftJis))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn フォントの有無を調べる() {
    let _lock = common::lock();
    let check = |name: &str, char_set| check_font_name(name, char_set).unwrap();
    assert!(check(ARIAL, None));
    assert!(check(ARIAL, Some(CharSet::WesternEuropean)));
    assert!(!check(ARIAL, Some(CharSet::ShiftJis)));
    assert!(check(GOTHIC, Some(CharSet::ShiftJis)));
    assert!(check("ＭＳ ゴシック", Some(CharSet::ShiftJis)));
    assert!(!check("dxrust No Such Font", None));
    // 空の名前、GDIに渡せない名前。
    for name in ["", "Arial\0", &"a".repeat(31), &"a".repeat(32)] {
        assert!(!check(name, None), "{name:?}");
        assert_eq!(
            enum_font_name_ex(Some(name), None).unwrap(),
            [] as [&str; 0]
        );
    }
    // 名前の先頭の31文字だけが一致するものを、見つけない。
    let long = format!("{ARIAL}{}", " ".repeat(31));
    assert!(!check(&long, None));
}

#[test]
fn 使うフォントと文字セットを選ぶ() {
    let _lock = common::lock();
    let dx = init();
    let state = |options: &FontOptions| {
        let font = dx.create_font_to_handle(options).unwrap();
        let state = dx.font_state_to_handle(&font).unwrap();
        assert_eq!(state.name, Some(dx.font_name_to_handle(&font).unwrap()));
        state
    };
    let face_name = |name: Option<&str>, char_set| {
        let (gdi, _) = Gdi::adjusted(name.unwrap_or_default(), 16, 6, false, char_set);
        gdi.face_name()
    };

    // 文字セットを指定しなければ、日本語に対応するかで選ぶ。
    let arial = state(&options(ARIAL, 16));
    assert_eq!(
        arial,
        FontOptions {
            char_set: Some(CharSet::Default),
            ..options(ARIAL, 16)
        }
    );
    let gothic = state(&options(GOTHIC, 16));
    assert_eq!(gothic.char_set, Some(CharSet::ShiftJis));
    let gothic_name = face_name(Some(GOTHIC), CharSet::ShiftJis);
    assert_eq!(gothic.name.as_ref(), Some(&gothic_name));
    // 指定すれば、そのまま使う。
    let options_with_set = FontOptions {
        char_set: Some(CharSet::WesternEuropean),
        ..options(COURIER, 16)
    };
    assert_eq!(state(&options_with_set), options_with_set);
    // 縦書き用のフォント。
    let vertical = state(&FontOptions {
        name: Some(format!("@{GOTHIC}")),
        ..Default::default()
    });
    assert_eq!(vertical.char_set, Some(CharSet::ShiftJis));
    assert_eq!(
        vertical.name,
        Some(face_name(Some("@MS Gothic"), CharSet::ShiftJis))
    );

    // 名前を指定しなければ、先にあるものから使う。
    let default = ["MS Gothic", "BIZ UDGothic", "Yu Gothic", "Meiryo"]
        .into_iter()
        .find(|name| !all_fonts(name, DEFAULT_CHARSET).is_empty());
    assert_eq!(
        state(&FontOptions::default()),
        FontOptions {
            name: Some(face_name(default, CharSet::ShiftJis)),
            char_set: Some(CharSet::ShiftJis),
            ..Default::default()
        }
    );

    // ない名前では、GDIが選んだフォントを使い、その名前を返す。
    let missing = "dxrust No Such Font";
    let substitute = state(&FontOptions {
        name: Some(missing.into()),
        ..Default::default()
    });
    assert_eq!(substitute.char_set, Some(CharSet::Default));
    assert_eq!(
        substitute.name,
        Some(face_name(Some(missing), CharSet::Default))
    );
    assert_ne!(substitute.name.as_deref(), Some(missing));
}

#[test]
fn 作成の設定の範囲を調べる() {
    let _lock = common::lock();
    let dx = init();
    let create = |change: &dyn Fn(&mut FontOptions)| {
        let mut options = options(ARIAL, 16);
        change(&mut options);
        dx.create_font_to_handle(&options)
            .map(|font| dx.font_char_info(&font, "A").unwrap())
    };
    for size in [0, 4097, u32::MAX] {
        assert!(is_invalid_argument(create(&|o| o.size = size), "size"));
    }
    assert!(create(&|o| o.size = 1).is_ok());
    // 最も大きい文字も作れる。
    let large = create(&|o| {
        o.size = 4096;
        o.edge_size = 1;
    })
    .unwrap();
    assert!((2000..8192).contains(&large.size_y), "{large:?}");
    for thickness in [11, u32::MAX] {
        assert!(is_invalid_argument(
            create(&|o| o.thickness = thickness),
            "thickness"
        ));
    }
    assert!(create(&|o| o.thickness = 0).is_ok());
    assert!(create(&|o| o.thickness = 10).is_ok());
    assert!(is_invalid_argument(
        create(&|o| o.cache_char_num = Some(0)),
        "cache_char_num"
    ));
    assert!(create(&|o| o.cache_char_num = Some(1)).is_ok());
    // 名前は、UTF-16で31文字まで。
    for name in ["", "a\0", &"a".repeat(32), &"𠀋".repeat(16)] {
        assert!(
            is_invalid_argument(create(&|o| o.name = Some(name.into())), "name"),
            "{name:?}"
        );
    }
    for name in ["a".repeat(31), "𠀋".repeat(15)] {
        assert!(create(&|o| o.name = Some(name.clone())).is_ok());
    }
    let normal = create(&|_| ()).unwrap();
    let edge = create(&|o| o.edge_size = 255).unwrap();
    assert_eq!(edge.size_x, normal.size_x + 510);
    assert_eq!(edge.size_y, normal.size_y + 510);
    assert_eq!(edge.next_char_x, normal.next_char_x + 510);

    let font = dx.create_font_to_handle(&options(ARIAL, 16)).unwrap();
    assert!(is_invalid_argument(dx.font_char_info(&font, ""), "text"));
}

#[test]
fn 既定のフォントの設定を変える() {
    let _lock = common::lock();
    let dx = init();
    let state = || {
        let font = dx.default_font_handle().unwrap();
        dx.font_state_to_handle(&font).unwrap()
    };
    // 使うまで作らない。
    assert_eq!(dx.handle_num(HandleType::Font), 0);
    assert_eq!(dx.font_size().unwrap(), 16);
    assert_eq!(dx.handle_num(HandleType::Font), 1);
    let initial = state();
    assert_eq!(
        initial,
        FontOptions {
            name: Some(dx.font_name().unwrap()),
            char_set: Some(CharSet::ShiftJis),
            ..Default::default()
        }
    );
    assert_eq!(dx.font_edge_size().unwrap(), 0);
    assert_eq!(dx.font_space().unwrap(), 0);
    let line_space = dx.font_line_space().unwrap();

    // 字間と行間は、作った後にも、作り直した後にも効く。
    dx.set_font_space(2);
    dx.set_font_line_space(50);
    assert_eq!(dx.font_space().unwrap(), 2);
    assert_eq!(dx.font_line_space().unwrap(), 50);
    assert_ne!(line_space, 50);

    // 1つずつ変える。ほかの設定は残る。
    let kept = dx.default_font_handle().unwrap();
    dx.change_font(Some(ARIAL), None).unwrap();
    dx.set_font_size(30).unwrap();
    dx.set_font_thickness(3).unwrap();
    dx.change_font_type(FontType::AntiAliasing4x4, 2).unwrap();
    let expected = FontOptions {
        name: Some(ARIAL.into()),
        char_set: Some(CharSet::Default),
        size: 30,
        thickness: 3,
        font_type: FontType::AntiAliasing4x4,
        edge_size: 2,
        ..Default::default()
    };
    assert_eq!(state(), expected);
    assert_eq!(dx.font_size().unwrap(), 30);
    assert_eq!(dx.font_edge_size().unwrap(), 2);
    assert_eq!(dx.font_name().unwrap(), ARIAL);
    assert_eq!(dx.font_space().unwrap(), 2);
    assert_eq!(dx.font_line_space().unwrap(), 50);
    // 前に返したフォントは変わらない。続けて変えても、作るのは1回である。
    assert_eq!(dx.font_state_to_handle(&kept).unwrap(), initial);
    drop(kept);
    assert_eq!(dx.handle_num(HandleType::Font), 1);

    // 同じ設定にしても、作り直さない。
    let font = dx.default_font_handle().unwrap();
    dx.font_char_info(&font, "A").unwrap();
    dx.set_font_size(30).unwrap();
    let same = dx.default_font_handle().unwrap();
    assert_eq!(testing::font_cache(&dx, &same, "A").unwrap().0, 1);
    drop((font, same));

    // 誤った値では変わらない。
    assert!(is_invalid_argument(dx.set_font_size(0), "size"));
    dx.set_font_size(2049).unwrap();
    let result = dx.change_font_type(FontType::AntiAliasing16x16, 0);
    assert!(is_invalid_argument(result, "size"));
    dx.set_font_size(30).unwrap();
    assert!(is_invalid_argument(dx.set_font_thickness(11), "thickness"));
    assert!(is_invalid_argument(dx.change_font(Some(""), None), "name"));
    let invalid = FontOptions {
        size: 0,
        ..Default::default()
    };
    assert!(is_invalid_argument(
        dx.set_default_font_state(&invalid),
        "size"
    ));
    assert_eq!(state(), expected);

    // まとめて変える。字間と行間は残る。
    let new = FontOptions {
        char_set: Some(CharSet::WesternEuropean),
        italic: true,
        ..options(COURIER, 12)
    };
    dx.set_default_font_state(&new).unwrap();
    assert_eq!(state(), new);
    assert_eq!(dx.font_space().unwrap(), 2);
    dx.change_font(None, None).unwrap();
    assert_eq!(state().name, initial.name);
    dx.change_font(Some(COURIER), Some(CharSet::WesternEuropean))
        .unwrap();
    assert_eq!(state(), new);

    // 値を取得する関数は、返されたフォントの値と一致する。
    let font = dx.default_font_handle().unwrap();
    assert_eq!(dx.font_max_width(), dx.font_max_width_to_handle(&font));
    assert_eq!(dx.font_ascent(), dx.font_ascent_to_handle(&font));
    assert_eq!(
        dx.font_max_cache_char_num(),
        dx.font_max_cache_char_num_to_handle(&font)
    );
    // 既定のフォントでの転送。
    let mut default = BaseImage::new(120, 120, ColorData::ARGB8).unwrap();
    default.fill(MARK);
    dx.font_base_image_blt(3, 4, "ab", &mut default, None, false)
        .unwrap();
    assert_eq!(default.data(), blt(&dx, &font, "ab", 3, 4).0.data());
}

#[test]
fn 作ったフォントを既定のフォントにする() {
    let _lock = common::lock();
    let dx = init();
    let user = dx
        .create_font_to_handle(&FontOptions {
            edge_size: 1,
            ..options(ARIAL, 40)
        })
        .unwrap();
    dx.set_font_space(1);
    dx.change_font_from_handle(Some(&user)).unwrap();
    assert_eq!(dx.font_size().unwrap(), 40);
    assert_eq!(dx.font_name().unwrap(), ARIAL);
    assert_eq!(dx.font_edge_size().unwrap(), 1);
    // 設定を変える関数は、設定したフォントを変えない。
    dx.set_font_size(20).unwrap();
    dx.set_font_space(7);
    dx.set_font_line_space(8);
    assert_eq!(dx.font_size().unwrap(), 40);
    assert_eq!(dx.font_space().unwrap(), 0);
    assert_ne!(dx.font_line_space().unwrap(), 8);
    // 手元のハンドルを破棄しても使える。
    drop(user);
    assert_eq!(dx.font_size().unwrap(), 40);
    assert_eq!(dx.handle_num(HandleType::Font), 1);
    let mut image = BaseImage::new(60, 60, ColorData::ARGB8).unwrap();
    let mut edge = image.clone();
    dx.font_base_image_blt(0, 0, "A", &mut image, Some(&mut edge), false)
        .unwrap();
    assert!(edge.data().iter().any(|byte| *byte != 0));

    dx.change_font_from_handle(None).unwrap();
    assert_eq!(dx.handle_num(HandleType::Font), 0);
    assert_eq!(dx.font_size().unwrap(), 20);
    assert_eq!(dx.font_space().unwrap(), 7);
    assert_eq!(dx.font_line_space().unwrap(), 8);
}

#[test]
fn 初期化前に既定のフォントを決める() {
    let _lock = common::lock();
    let new = FontOptions {
        char_set: Some(CharSet::WesternEuropean),
        ..options(ARIAL, 33)
    };
    let dx = common::builder()
        .default_font_state(new.clone())
        .init()
        .unwrap();
    let font = dx.default_font_handle().unwrap();
    assert_eq!(dx.font_state_to_handle(&font).unwrap(), new);
    dx.end().unwrap();
    let invalid = FontOptions { size: 0, ..new };
    let result = common::builder().default_font_state(invalid).init();
    assert!(is_invalid_argument(result, "size"));
}

#[test]
fn 描画だけに使う設定を保持する() {
    let _lock = common::lock();
    let dx = init();
    assert_eq!(dx.font_only_draw_type(), FontDrawType::Both);
    for draw_type in [
        FontDrawType::BodyOnly,
        FontDrawType::EdgeOnly,
        FontDrawType::Both,
    ] {
        dx.set_font_only_draw_type(draw_type);
        assert_eq!(dx.font_only_draw_type(), draw_type);
    }
}

#[test]
fn 描画とウィンドウを使わない設定でも字形を得られる() {
    let _lock = common::lock();
    let dx = Dx::builder()
        .not_draw(true)
        .not_win(true)
        .out_application_log_valid_flag(false)
        .init()
        .unwrap();
    let options = FontOptions {
        char_set: Some(CharSet::WesternEuropean),
        ..options(ARIAL, 24)
    };
    let font = dx.create_font_to_handle(&options).unwrap();
    let (gdi, add) = Gdi::adjusted(ARIAL, 24, 6, false, CharSet::WesternEuropean);
    let expected = expected(&gdi, add, 'R'.into(), &options);
    assert_glyph(&dx, &font, "R", &expected);
}

#[test]
fn ハンドルの寿命と所有者() {
    let _lock = common::lock();
    let dx = init();
    let font = dx.create_font_to_handle(&options(ARIAL, 16)).unwrap();
    let copy = font.clone();
    assert_eq!(format!("{font:?}"), "Font { .. }");
    assert_eq!(dx.handle_num(HandleType::Font), 1);
    drop(font);
    assert_eq!(dx.handle_num(HandleType::Font), 1);
    // 既定のフォントにしたまま終了してもよい。
    dx.change_font_from_handle(Some(&copy)).unwrap();
    dx.end().unwrap();

    let dx = init();
    let error = Error::HandleOwnerMismatch;
    let mut image = BaseImage::new(8, 8, ColorData::ARGB8).unwrap();
    assert_eq!(dx.font_state_to_handle(&copy), Err(error.clone()));
    assert_eq!(dx.font_name_to_handle(&copy), Err(error.clone()));
    assert_eq!(dx.font_size_to_handle(&copy), Err(error.clone()));
    assert_eq!(dx.font_edge_size_to_handle(&copy), Err(error.clone()));
    assert_eq!(
        dx.font_max_cache_char_num_to_handle(&copy),
        Err(error.clone())
    );
    assert_eq!(dx.font_max_width_to_handle(&copy), Err(error.clone()));
    assert_eq!(dx.font_ascent_to_handle(&copy), Err(error.clone()));
    assert_eq!(dx.set_font_space_to_handle(&copy, 1), Err(error.clone()));
    assert_eq!(dx.font_space_to_handle(&copy), Err(error.clone()));
    assert_eq!(
        dx.set_font_line_space_to_handle(&copy, 1),
        Err(error.clone())
    );
    assert_eq!(dx.font_line_space_to_handle(&copy), Err(error.clone()));
    assert_eq!(dx.font_char_info(&copy, "a"), Err(error.clone()));
    assert_eq!(dx.clear_font_cache_to_handle(&copy), Err(error.clone()));
    assert_eq!(dx.change_font_from_handle(Some(&copy)), Err(error.clone()));
    assert_eq!(
        dx.font_base_image_blt_to_handle(0, 0, "a", &mut image, None, &copy, false),
        Err(error)
    );
    // `Dx`より後に破棄してもよい。
    dx.end().unwrap();
    drop(copy);
}

#[test]
fn gdiの資源を解放する() {
    let _lock = common::lock();
    let dx = init();
    // 解放しないと、Windowsでは作れなくなる。上限の異なるWineでは、この試験で解放漏れを見つけられない。
    // 1つのプロセスが同時に持てるGDIのオブジェクトは、既定で1万個である。フォントは、大きさの補正でも作り直す。
    let options = FontOptions {
        char_set: Some(CharSet::WesternEuropean),
        ..options(ARIAL, 16)
    };
    for _ in 0..10_001 {
        dx.create_font_to_handle(&options).unwrap();
    }
    // 画像でできたフォントは、字形を得るときにもビットマップを作る。
    let options = FontOptions {
        name: Some("Fixedsys".into()),
        ..options
    };
    let font = dx.create_font_to_handle(&options).unwrap();
    for _ in 0..10_001 {
        dx.font_char_info(&font, "A").unwrap();
        dx.clear_font_cache_to_handle(&font).unwrap();
    }
}

#[test]
fn 一時的な診断() {
    let _lock = common::lock();
    for (name, set) in [
        (ARIAL, CharSet::WesternEuropean),
        (GOTHIC, CharSet::ShiftJis),
        (COURIER, CharSet::WesternEuropean),
        ("Yu Gothic", CharSet::ShiftJis),
    ] {
        for height in [
            8192, 16384, 20000, 24000, 28000, 30000, 32000, 32767, 32768, 33000, 36000, 40000,
            50000, 65535, 65536, 70000,
        ] {
            let mut font = LOGFONTW {
                lfHeight: height,
                lfWeight: 600,
                lfCharSet: if set == CharSet::ShiftJis {
                    SHIFTJIS_CHARSET
                } else {
                    ANSI_CHARSET
                },
                lfQuality: NONANTIALIASED_QUALITY,
                lfPitchAndFamily: FIXED_PITCH.0,
                ..Default::default()
            };
            for (dest, unit) in font.lfFaceName.iter_mut().zip(name.encode_utf16()) {
                *dest = unit;
            }
            unsafe {
                let dc = CreateCompatibleDC(None);
                let handle = CreateFontIndirectW(&font);
                let old = SelectObject(dc, handle.into());
                let mut metrics = TEXTMETRICW::default();
                let ok = GetTextMetricsW(dc, &mut metrics).as_bool();
                let mat = MAT2 {
                    eM11: FIXED { fract: 0, value: 1 },
                    eM22: FIXED { fract: 0, value: 1 },
                    ..Default::default()
                };
                let mut gm = GLYPHMETRICS::default();
                let size = GetGlyphOutlineW(dc, 0x2014, GGO_BITMAP, &mut gm, 0, None, &mat);
                let w = GetGlyphOutlineW(dc, 0x57, GGO_BITMAP, &mut gm, 0, None, &mat);
                let mut width = 0;
                let wide = GetCharWidth32W(dc, 0x57, 0x57, &mut width).as_bool();
                println!(
                    "診断 {name} {height}: select={} metrics={ok} tmHeight={} lead={} dash={size:x} W={w:x} box={}x{} inc={} width={wide}:{width}",
                    !old.is_invalid(), metrics.tmHeight, metrics.tmInternalLeading,
                    gm.gmBlackBoxX, gm.gmBlackBoxY, gm.gmCellIncX
                );
                let _ = DeleteDC(dc);
                let _ = DeleteObject(handle.into());
            }
        }
    }
    println!("診断 {:?}", enum_font_name(false).unwrap());
}
