//! フォントデータファイル、文字の代わりの画像、代替フォント、外部のフォントの試験。
//!
//! フォントデータファイルは、`common/font_data.rs`で、原典の構造体の定義から組み立てる。

mod common;

use std::fs;

use common::{
    TempDir,
    font::{WideFont, wide_font_file},
    font_data::{self, DataChar, DataFont, HEADER, Layout, press_header_size},
    graph::{Rgba, alpha_graph, clear, color, opaque_graph, screen},
};
use dxrust::{
    BaseImage,
    BlendGraph,
    BlendGraphType,
    BlendMode,
    CharSet,
    ColorData,
    ColorU8,
    CoreError,
    DrawMode,
    DrawScreen,
    DrawStringSize,
    Dx,
    Error,
    Font,
    FontCharInfo,
    FontDataFileOptions,
    FontDataOptions,
    FontDrawType,
    FontError,
    FontImageBitDepth,
    FontOptions,
    FontType,
    GraphColorBitDepth,
    GraphOptions,
    GraphicsError,
    HandleType,
    Matrix,
    Rect,
    RotaGraphStyle,
    RotaStringOptions,
    Vector,
    check_font_name,
    testing::Image,
};

const BACKGROUND: Rgba = [40, 90, 200, 255];
const WHITE: Rgba = [255; 4];

fn init() -> Dx {
    common::builder().init().unwrap()
}

fn is_invalid_argument(result: Result<impl Sized, Error>, expected: &str) -> bool {
    matches!(
        result,
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) if name == expected
    )
}

fn is_invalid_file(result: Result<impl Sized, Error>) -> bool {
    matches!(result, Err(Error::Font(FontError::InvalidDataFile { .. })))
}

fn is_not_found(result: Result<impl Sized, Error>, expected: char) -> bool {
    matches!(
        result,
        Err(Error::Font(FontError::GlyphNotFound { ch })) if ch == expected
    )
}

fn load(dx: &Dx, font: &DataFont) -> Font {
    dx.load_font_data_from_mem_to_handle(&font.build(), &FontDataOptions::default())
        .unwrap()
}

/// `#`を最も濃い点とする、1ビットの字形。
fn dots(ch: char, position: [i16; 3], rows: &[&str]) -> DataChar {
    DataChar::new(ch, position, rows, |dot| u8::from(dot == b'#'))
}

/// 転送されなかった画素を見分けるための色。
const MARK: ColorU8 = ColorU8 {
    r: 1,
    g: 2,
    b: 3,
    a: 4,
};

/// `ch`の本体と縁の、画素ごとのアルファ。色が白か、`premul`ならアルファと同じであることも確かめる。
fn alphas(dx: &Dx, font: &Font, ch: char, premul: bool) -> [Vec<Option<u8>>; 2] {
    let text = ch.to_string();
    let info = dx.font_char_info(font, &text).unwrap();
    let mut images = [(), ()].map(|()| {
        let mut image = BaseImage::new(info.size_x, info.size_y, ColorData::ARGB8).unwrap();
        image.fill(MARK);
        image
    });
    let [body, edge] = &mut images;
    dx.font_base_image_blt_to_handle(
        -info.draw_x,
        -info.draw_y,
        &text,
        body,
        Some(edge),
        font,
        false,
    )
    .unwrap();
    images.map(|image| {
        let pixel = |i: u32| {
            let color = image
                .get_pixel((i % info.size_x) as i32, (i / info.size_x) as i32)
                .unwrap();
            if color == MARK {
                return None;
            }
            let expected = if premul { color.a } else { 255 };
            assert_eq!([color.r, color.g, color.b], [expected; 3]);
            Some(color.a)
        };
        (0..info.size_x * info.size_y).map(pixel).collect()
    })
}

fn some(alphas: &[u8]) -> Vec<Option<u8>> {
    alphas.iter().copied().map(Some).collect()
}

// ---- フォントデータファイルの読み込み ----

/// 幅9の、左右と上下で違う字形。行のバイトの端をまたぐ。
fn pattern(bit_depth: u8) -> DataChar {
    let levels: [u8; 27] = match bit_depth {
        0 => [
            1, 0, 0, 0, 0, 0, 1, 0, 1, //
            0, 1, 0, 0, 0, 0, 0, 0, 0, //
            0, 0, 1, 1, 0, 0, 0, 1, 0,
        ],
        1 => [
            0, 1, 2, 3, 4, 5, 6, 7, 8, //
            9, 10, 11, 12, 13, 14, 15, 0, 3, //
            15, 0, 0, 1, 7, 0, 8, 14, 5,
        ],
        _ => [
            0, 1, 15, 16, 17, 127, 128, 129, 254, //
            255, 3, 0, 31, 32, 33, 200, 100, 50, //
            7, 0, 0, 64, 240, 239, 241, 8, 9,
        ],
    };
    DataChar {
        code: 'あ'.into(),
        x: -2,
        y: 3,
        advance: 8,
        width: 9,
        height: 3,
        levels: levels.to_vec(),
    }
}

/// 原典の表と式から求めた、濃さに当たるアルファ。
fn alpha(bit_depth: u8, bit16: bool, level: u8) -> u8 {
    let level = u32::from(level);
    // 16段階の濃さは、1つ小さい値が4ビットのアルファになり、8ビットでは17倍になる。
    let from16 = |level: u32| level.saturating_sub(1) * 17;
    (match (bit_depth, bit16) {
        (0, _) => level * 255,
        // `MAX15ToMAX16`。
        (1, true) => from16(if level > 0 { level + 1 } else { 0 }),
        // `MAX15ToMAX64`。64段階の濃さは、4倍して1を引く。
        (1, false) => (level * 64 / 15 * 4).saturating_sub(1),
        // `MAX255ToMAX16`。
        (_, true) => from16(level * 16 / 255),
        (_, false) => level,
    }) as u8
}

#[test]
fn 書式ごとの字形を読む() {
    let _lock = common::lock();
    let dx = init();
    for (bit_depth, font_type) in [
        (0, FontType::Normal),
        (1, FontType::AntiAliasing4x4),
        (2, FontType::AntiAliasing8x8),
    ] {
        let glyph = pattern(bit_depth);
        // 前後にも文字を置き、画像の位置を0以外にする。
        let decoy = |code| DataChar {
            code,
            levels: vec![u8::from(bit_depth == 0); 27],
            ..glyph.clone()
        };
        for version in [0, 1] {
            let font = DataFont {
                version,
                bit_depth,
                chars: vec![decoy(0x3041), glyph.clone(), decoy(0x3043)],
                ..Default::default()
            };
            for (compresses_images, row_padding, gap) in
                [(false, 0, 0), (true, 0, 0), (false, 3, 5), (true, 1, 2)]
            {
                let file = font.build_with(Layout {
                    compresses_images,
                    row_padding,
                    gap,
                });
                for (depth, premul_alpha) in [
                    (GraphColorBitDepth::Bit32, false),
                    (GraphColorBitDepth::Bit16, false),
                    (GraphColorBitDepth::Bit32, true),
                ] {
                    let options = FontDataOptions {
                        cache_color_bit_depth: depth,
                        premul_alpha,
                        ..Default::default()
                    };
                    let handle = dx
                        .load_font_data_from_mem_to_handle(&file, &options)
                        .unwrap();
                    assert_eq!(
                        dx.font_char_info(&handle, "あ").unwrap(),
                        FontCharInfo {
                            draw_x: -2,
                            // 大きさの補正の5の半分だけ上に寄せる。
                            draw_y: 3 - 2,
                            next_char_x: 8,
                            size_x: 9,
                            size_y: 3,
                        }
                    );
                    let bit16 = depth == GraphColorBitDepth::Bit16;
                    let expected: Vec<_> = glyph
                        .levels
                        .iter()
                        .map(|level| alpha(bit_depth, bit16, *level))
                        .collect();
                    let [body, edge] = alphas(&dx, &handle, 'あ', premul_alpha);
                    assert_eq!(body, some(&expected), "{bit_depth} {version} {options:?}");
                    assert!(edge.iter().all(Option::is_none));
                    let state = dx.font_state_to_handle(&handle).unwrap();
                    assert_eq!(state.font_type, font_type);
                }
            }
        }
    }
}

#[test]
fn フォントの情報を読む() {
    let _lock = common::lock();
    let dx = init();
    for (char_set, expected) in [
        (0, CharSet::Default),
        (1, CharSet::ShiftJis),
        (2, CharSet::Hangeul),
        (3, CharSet::Big5),
        (4, CharSet::Gb2312),
        (5, CharSet::WesternEuropean),
        (6, CharSet::WesternEuropean),
        (7, CharSet::Default),
        (100, CharSet::Default),
    ] {
        for version in [0, 1] {
            let font = DataFont {
                version,
                char_set,
                italic: 1,
                ..Default::default()
            };
            let options = FontDataOptions {
                edge_size: 3,
                cache_char_num: Some(5),
                cache_color_bit_depth: GraphColorBitDepth::Bit16,
                premul_alpha: true,
            };
            let font = dx
                .load_font_data_from_mem_to_handle(&font.build(), &options)
                .unwrap();
            assert_eq!(
                dx.font_state_to_handle(&font).unwrap(),
                FontOptions {
                    name: Some("試験用 Font".into()),
                    size: 10,
                    thickness: 7,
                    font_type: FontType::Normal,
                    edge_size: 3,
                    italic: true,
                    char_set: Some(expected),
                    adjust_size: true,
                    cache_char_num: Some(5),
                    cache_color_bit_depth: GraphColorBitDepth::Bit16,
                    premul_alpha: true,
                }
            );
            assert_eq!(dx.font_name_to_handle(&font).unwrap(), "試験用 Font");
            assert_eq!(dx.font_size_to_handle(&font).unwrap(), 10);
            assert_eq!(dx.font_edge_size_to_handle(&font).unwrap(), 3);
            assert_eq!(dx.font_ascent_to_handle(&font).unwrap(), 8);
            assert_eq!(dx.font_max_cache_char_num_to_handle(&font).unwrap(), 5);
            // 13 + 3 × 2を偶数に切り上げると20、11 + 3 × 2を8の倍数に切り上げると24。
            assert_eq!(dx.font_max_width_to_handle(&font).unwrap(), 24);
            assert_eq!(dx.font_line_space_to_handle(&font).unwrap(), 20 - 5);
            assert_eq!(dx.font_space_to_handle(&font).unwrap(), 0);
        }
    }

    // 幅が高さより小さければ、高さと同じにする。
    let font = DataFont {
        height: 41,
        max_width: 1,
        ..Default::default()
    };
    let font = load(&dx, &font);
    assert_eq!(dx.font_max_width_to_handle(&font).unwrap(), 42);

    // 名前が、終わりのヌル文字なしで、128文字の領域を埋める。
    let font = DataFont {
        name: "あ".repeat(128),
        ..Default::default()
    };
    assert_eq!(
        dx.font_name_to_handle(&load(&dx, &font)).unwrap(),
        font.name
    );
}

#[test]
fn 縁を付けて読む() {
    let _lock = common::lock();
    let dx = init();
    let font = DataFont {
        chars: vec![dots('a', [1, 4, 3], &["#.", "##"]), dots(' ', [0; 3], &[])],
        ..Default::default()
    };
    let options = FontDataOptions {
        edge_size: 1,
        ..Default::default()
    };
    let handle = dx
        .load_font_data_from_mem_to_handle(&font.build(), &options)
        .unwrap();
    // 描く位置は変えずに、画像の大きさと、次の文字までの幅に、縁の2倍を加える。
    assert_eq!(
        dx.font_char_info(&handle, "a").unwrap(),
        FontCharInfo {
            draw_x: 1,
            draw_y: 4 - 2,
            next_char_x: 3 + 2,
            size_x: 4,
            size_y: 4,
        }
    );
    assert_eq!(dx.font_char_info(&handle, " ").unwrap().next_char_x, 2);
    let [body, edge] = alphas(&dx, &handle, 'a', false);
    let image = |rows: [&str; 4]| {
        let rows = rows.concat();
        let alphas: Vec<_> = rows
            .bytes()
            .map(|dot| u8::from(dot == b'#') * 255)
            .collect();
        some(&alphas)
    };
    assert_eq!(body, image(["....", ".#..", ".##.", "...."]));
    // 右上の角だけは、どの点からも1画素より遠い。
    assert_eq!(edge, image(["###.", "#.##", "#..#", "####"]));
}

#[test]
fn 文字の表の特別な項目を読む() {
    let _lock = common::lock();
    let dx = init();
    let with_code = |code, advance| DataChar {
        code,
        ..dots('a', [0, 0, advance], &["#"])
    };
    let font = DataFont {
        chars: vec![
            // 同じ文字は、後のものを使う。
            with_code('b'.into(), 1),
            with_code('b'.into(), 2),
            // 文字にならない番号は、読み飛ばす。DxLibは、サロゲートの範囲の番号を書き出す。
            with_code(0xd800, 3),
            with_code(0xdfff, 4),
            with_code(0x11_0000, 5),
            with_code('𠮷'.into(), 6),
            // 空白は、画像があっても描かない。
            with_code(' '.into(), 7),
            with_code(0x3000, 8),
            // 幅か高さが0なら、画像の場所を使わない。
            DataChar {
                width: 0,
                height: 9,
                levels: Vec::new(),
                ..with_code('w'.into(), 9)
            },
            DataChar {
                height: 0,
                levels: Vec::new(),
                ..with_code('h'.into(), -10)
            },
        ],
        kerning: vec![
            // 同じ組は、先のものを使う。
            ('b'.into(), '𠮷'.into(), -1),
            ('b'.into(), '𠮷'.into(), 50),
            ('b'.into(), 0xd800, 60),
            ('𠮷'.into(), 'b'.into(), 20),
        ],
        ..Default::default()
    };
    let font = load(&dx, &font);
    let info = |text| dx.font_char_info(&font, text).unwrap();
    for (text, size, advance) in [
        ("b", 1, 2),
        ("𠮷", 1, 6),
        (" ", 0, 7),
        ("\u{3000}", 0, 8),
        ("w", 0, 9),
        ("h", 0, -10),
    ] {
        let info = info(text);
        assert_eq!((info.size_x, info.size_y), (size, size), "{text:?}");
        assert_eq!(info.next_char_x, advance, "{text:?}");
    }
    let kerning = |first, second| {
        dx.draw_string_kerning_pair_info_to_handle(first, second, &font)
            .unwrap()
    };
    assert_eq!(kerning('b', '𠮷'), -1);
    assert_eq!(kerning('𠮷', 'b'), 20);
    assert_eq!(kerning('b', 'b'), 0);
    // 2 - 1 + 6 + 20 + 2
    assert_eq!(dx.draw_string_width_to_handle("b𠮷b", &font).unwrap(), 29);

    // 版0には、間隔の調整がない。
    let old = DataFont {
        version: 0,
        chars: vec![with_code('b'.into(), 1)],
        ..Default::default()
    };
    assert_eq!(
        dx.draw_string_kerning_pair_info_to_handle('b', 'b', &load(&dx, &old))
            .unwrap(),
        0
    );
}

#[test]
fn ファイルにない文字と異体字() {
    let _lock = common::lock();
    let dx = init();
    let font = DataFont {
        chars: vec![dots('a', [0, 0, 5], &["#"])],
        ..Default::default()
    };
    let font = load(&dx, &font);
    assert!(is_not_found(dx.font_char_info(&font, "b"), 'b'));
    assert!(is_not_found(
        dx.draw_string_width_to_handle("a𠮷", &font),
        '𠮷'
    ));
    let white = color(WHITE);
    assert!(is_not_found(
        dx.draw_string_to_handle(0, 0, "ab", white, &font),
        'b'
    ));
    assert!(is_not_found(
        dx.draw_string_kerning_pair_info_to_handle('b', 'a', &font),
        'b'
    ));
    // 改行は、文字として探さない。
    assert_eq!(dx.draw_string_width_to_handle("a\na", &font).unwrap(), 5);
    // 異体字の番号は無視し、1文字とみなす。
    let text = "a\u{e0100}";
    assert_eq!(
        dx.font_char_info(&font, text).unwrap(),
        dx.font_char_info(&font, "a").unwrap()
    );
    assert_eq!(dx.draw_string_width_to_handle(text, &font).unwrap(), 5);
}

#[test]
fn ファイルの読み込みと所有者() {
    let _lock = common::lock();
    let dx = init();
    let dir = TempDir::new();
    let path = dir.0.join("フォント.dft");
    let font = DataFont {
        chars: vec![dots('a', [0, 0, 5], &["#"])],
        ..Default::default()
    };
    fs::write(&path, font.build()).unwrap();
    let options = FontDataOptions {
        edge_size: 2,
        ..Default::default()
    };
    let count = || dx.handle_num(HandleType::Font);
    let before = count();
    let handle = dx.load_font_data_to_handle(&path, &options).unwrap();
    assert_eq!(count(), before + 1);
    // 5 + 2 × 2
    assert_eq!(dx.font_char_info(&handle, "a").unwrap().next_char_x, 9);
    drop(handle);
    assert_eq!(count(), before);

    let missing = dx.load_font_data_to_handle(dir.0.join("ない.dft"), &options);
    assert!(matches!(missing, Err(Error::Core(CoreError::File(_)))));
    let zero = FontDataOptions {
        cache_char_num: Some(0),
        ..Default::default()
    };
    assert!(is_invalid_argument(
        dx.load_font_data_from_mem_to_handle(&font.build(), &zero),
        "cache_char_num"
    ));
}

#[test]
fn 描画を使わない設定でもファイルを使える() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let font = DataFont {
        chars: vec![pattern(0)],
        ..Default::default()
    };
    let font = load(&dx, &font);
    assert!(alphas(&dx, &font, 'あ', false)[0].contains(&Some(255)));
}

#[test]
fn 壊れたファイルを拒む() {
    let _lock = common::lock();
    let dx = init();
    let load =
        |file: &[u8]| dx.load_font_data_from_mem_to_handle(file, &FontDataOptions::default());
    let font = DataFont {
        bit_depth: 2,
        chars: vec![pattern(2)],
        kerning: vec![(0x3042, 0x3042, 1)],
        ..Default::default()
    };
    let file = font.build();
    assert!(load(&file).is_ok());
    // どこで切れていても、途中で終わっていると分かる。
    for length in 0..file.len() {
        assert!(is_invalid_file(load(&file[..length])), "{length}");
    }

    let edit = |offset: usize, bytes: &[u8]| {
        let mut file = file.clone();
        file[offset..offset + bytes.len()].copy_from_slice(bytes);
        load(&file)
    };
    for offset in 0..4 {
        assert!(is_invalid_file(edit(offset, &[0])), "{offset}");
    }
    // 版は1まで。
    assert!(is_invalid_file(edit(4, &[2, 0])));
    assert!(is_invalid_file(edit(4, &[0, 1])));
    // 画像の始まりが、ファイルの外にある。
    assert!(is_invalid_file(edit(8, &u32::MAX.to_le_bytes())));
    // 文字の数が、表にある数より多い。
    assert!(is_invalid_file(edit(16, &[3])));
    assert!(is_invalid_file(edit(16, &u32::MAX.to_le_bytes())));
    // 圧縮したデータの大きさが、実際より大きい。
    assert!(is_invalid_file(edit(HEADER, &u32::MAX.to_le_bytes())));

    let (table, images) = font.parts(Layout::default());
    let edit_table = |offset: usize, bytes: &[u8]| {
        let mut table = table.clone();
        table[offset..offset + bytes.len()].copy_from_slice(bytes);
        load(&font.join(&table, &images, 0))
    };
    assert!(edit_table(0, &[]).is_ok());
    // 文字の大きさが0。
    assert!(is_invalid_file(edit_table(256 + 2, &[0, 0])));
    // 大きさの補正は、高さの13より小さい。
    assert!(edit_table(256 + 6, &[12, 0]).is_ok());
    assert!(is_invalid_file(edit_table(256 + 6, &[13, 0])));
    // 文字の高さが0。
    assert!(is_invalid_file(edit_table(256 + 4, &[0, 0])));
    // 間隔の調整の数が、表にある数より多い。
    assert!(is_invalid_file(edit_table(256 + 20, &[2])));
    // 画像のビット数。
    assert!(is_invalid_file(edit_table(256 + 64, &[3])));
    let entry = press_header_size(1);
    // 高さが1行多い。
    assert!(is_invalid_file(edit_table(entry + 14, &[4])));
    // 画像の場所。32ビットの`usize`では、足し算もあふれる。
    assert!(is_invalid_file(edit_table(entry + 16, &[1])));
    assert!(is_invalid_file(edit_table(entry + 16, &[0xff; 4])));
    // 行が、幅より短いか、長すぎる。
    assert!(is_invalid_file(edit_table(entry + 20, &[8])));
    assert!(is_invalid_file(edit_table(entry + 20, &[10])));
    assert!(is_invalid_file(edit_table(entry + 20, &[0xff; 4])));

    // 短い行を、1ビットと4ビットでも調べる。
    for (bit_depth, short) in [(0, 1), (1, 4)] {
        let font = DataFont {
            bit_depth,
            chars: vec![pattern(bit_depth)],
            ..Default::default()
        };
        let (mut table, images) = font.parts(Layout::default());
        assert!(load(&font.join(&table, &images, 0)).is_ok());
        table[entry + 20] = short;
        assert!(is_invalid_file(load(&font.join(&table, &images, 0))));
    }
}

#[test]
fn 壊れた圧縮画像は使うときに拒む() {
    let _lock = common::lock();
    let dx = init();
    let font = DataFont {
        bit_depth: 2,
        chars: vec![dots('b', [0, 0, 1], &["#"]), pattern(2)],
        ..Default::default()
    };
    let layout = Layout {
        compresses_images: true,
        ..Default::default()
    };
    let (table, images) = font.parts(layout);
    let first = font_data::u32_at(&images, 4) as usize;
    let load = |images: &[u8]| {
        dx.load_font_data_from_mem_to_handle(
            &font.join(&table, images, 0),
            &FontDataOptions::default(),
        )
        .unwrap()
    };
    let edit = |offset: usize, bytes: &[u8]| {
        let mut images = images.clone();
        images[first + offset..first + offset + bytes.len()].copy_from_slice(bytes);
        load(&images)
    };
    assert!(dx.font_char_info(&edit(0, &[]), "あ").is_ok());
    for (name, font) in [
        ("途中で終わる", load(&images[..images.len() - 1])),
        ("大きさの途中で終わる", load(&images[..first + 3])),
        ("大きさがない", load(&images[..first])),
        ("展開後が小さい", edit(0, &26_u32.to_le_bytes())),
        ("展開後が大きい", edit(0, &28_u32.to_le_bytes())),
        ("展開後がとても大きい", edit(0, &u32::MAX.to_le_bytes())),
        ("圧縮後が小さい", edit(4, &20_u32.to_le_bytes())),
    ] {
        assert!(is_invalid_file(dx.font_char_info(&font, "あ")), "{name}");
        // 正しい文字は使える。
        assert_eq!(dx.font_char_info(&font, "b").unwrap().size_x, 1, "{name}");
    }
}

// ---- フォントデータファイルの作成 ----

/// `ch`の項目。
fn find(font: &DataFont, ch: char) -> usize {
    font.chars
        .iter()
        .position(|data| data.code == u32::from(ch))
        .unwrap_or_else(|| panic!("{ch}がない"))
}

fn create(dx: &Dx, options: &FontDataFileOptions, chars: Option<&str>) -> Vec<u8> {
    let dir = TempDir::new();
    let path = dir.0.join("font.dft");
    dx.create_font_data_file(&path, options, chars).unwrap();
    fs::read(&path).unwrap()
}

#[test]
fn 書き出した項目を定義と照合する() {
    let _lock = common::lock();
    let dx = init();
    assert!(check_font_name("Arial", None).unwrap());
    let text = "AVΑ i.あ-";
    for (bit_depth, value, font_type) in [
        (FontImageBitDepth::Bit1, 0, FontType::Normal),
        (FontImageBitDepth::Bit4, 1, FontType::AntiAliasing8x8),
        (FontImageBitDepth::Bit8, 2, FontType::AntiAliasing8x8),
    ] {
        for (thickness, italic, char_set, adjust_size, set, format) in [
            (4, false, Some(CharSet::WesternEuropean), true, 5, 1252),
            (7, true, Some(CharSet::Default), false, 0, 0xffff),
        ] {
            let options = FontDataFileOptions {
                name: Some("Arial".into()),
                size: 40,
                bit_depth,
                thickness,
                italic,
                char_set,
                adjust_size,
            };
            // 重複した文字は1つにする。
            let file = create(&dx, &options, Some(&text.repeat(2)));
            let (actual, places) = DataFont::parse(&file);

            // 項目の値は、同じ設定で作ったGDIのフォントの値になる。これらは、`font.rs`の試験で確かめてある。
            let font = dx
                .create_font_to_handle(&FontOptions {
                    name: options.name.clone(),
                    size: 40,
                    thickness,
                    font_type,
                    italic,
                    char_set,
                    adjust_size,
                    ..Default::default()
                })
                .unwrap();
            let height = actual.height;
            assert_eq!(height % 2, 0);
            let line_space = dx.font_line_space_to_handle(&font).unwrap();
            assert_eq!(i32::from(height - actual.add_height), line_space);
            assert_eq!(actual.add_height > 0, adjust_size);
            let max_width = dx.font_max_width_to_handle(&font).unwrap() as u16;
            let ascent = dx.font_ascent_to_handle(&font).unwrap() as u16;
            let expected = DataFont {
                version: 1,
                name: "Arial".into(),
                thickness: thickness as u16,
                size: 40,
                italic: italic.into(),
                max_width,
                char_set: set,
                char_code_format: format,
                ascent,
                bit_depth: value,
                ..actual.clone()
            };
            assert_eq!(actual, expected);

            // `あ`は、このフォントにない。
            let codes: Vec<_> = actual
                .chars
                .iter()
                .map(|ch| char::from_u32(ch.code).unwrap())
                .collect();
            assert_eq!(codes, ['A', 'V', 'Α', ' ', 'i', '.', '-']);
            for (ch, data) in codes.iter().zip(&actual.chars) {
                let info = dx.font_char_info(&font, &ch.to_string()).unwrap();
                assert_eq!(i32::from(data.x), info.draw_x, "{ch}");
                assert_eq!(
                    i32::from(data.y) - i32::from(actual.add_height / 2),
                    info.draw_y,
                    "{ch}"
                );
                assert_eq!(i32::from(data.advance), info.next_char_x, "{ch}");
                assert_eq!(
                    (data.width.into(), data.height.into()),
                    (info.size_x, info.size_y),
                    "{ch}"
                );
                if info.size_x == 0 {
                    continue;
                }
                let [body, _] = alphas(&dx, &font, *ch, false);
                let levels: Vec<_> = body
                    .into_iter()
                    .map(|alpha| {
                        let alpha = alpha.unwrap();
                        match bit_depth {
                            FontImageBitDepth::Bit1 => u8::from(alpha != 0),
                            FontImageBitDepth::Bit4 => alpha >> 4,
                            FontImageBitDepth::Bit8 => alpha,
                        }
                    })
                    .collect();
                assert_eq!(data.levels, levels, "{ch}");
            }
            // 同じ字形は、画像を共有する。圧縮で小さくなるかどうかは、インストールされたフォントの字形によるので、
            // `小さくなる画像だけを圧縮する`で確かめる。
            let place = |ch| places[find(&actual, ch)];
            assert_eq!(place('A'), place('Α'));
            assert_ne!(place('A'), place('V'));

            // 保存した文字どうしの組だけを、文字の順に並べる。
            let kerning: Vec<_> = actual
                .kerning
                .iter()
                .map(|(first, second, amount)| {
                    let [first, second] =
                        [first, second].map(|code| char::from_u32(*code).unwrap());
                    assert!(codes.contains(&first) && codes.contains(&second));
                    assert_eq!(
                        dx.draw_string_kerning_pair_info_to_handle(first, second, &font)
                            .unwrap(),
                        *amount
                    );
                    (first, second)
                })
                .collect();
            assert!(kerning.is_sorted());
            assert!(kerning.contains(&('A', 'V')) && kerning.contains(&('V', 'A')));
        }
    }
}

#[test]
fn 小さくなる画像だけを圧縮する() {
    let _lock = common::lock();
    let dx = init();
    let name = "Dxrust Small";
    let _font = WideFont::new(name, (400, 500));
    let options = FontDataFileOptions {
        name: Some(name.into()),
        size: 10,
        // 太くすると、字形の幅が変わる。
        thickness: 4,
        bit_depth: FontImageBitDepth::Bit1,
        adjust_size: false,
        ..Default::default()
    };
    let (font, places) = DataFont::parse(&create(&dx, &options, Some("A")));
    // 4×5画素の長方形の画像は5バイトで、圧縮したデータの前置きの9バイトより短い。
    assert_eq!((font.chars[0].width, font.chars[0].height), (4, 5));
    assert_eq!(font.chars[0].levels, [1; 20]);
    assert_eq!(places, [(0, false)]);

    // 大きくすると、同じ値が続く長方形の画像になり、どのビット数でも、圧縮で小さくなる。
    for (bit_depth, max) in [
        (FontImageBitDepth::Bit1, 1),
        (FontImageBitDepth::Bit4, 15),
        (FontImageBitDepth::Bit8, 255),
    ] {
        let options = FontDataFileOptions {
            size: 100,
            bit_depth,
            ..options.clone()
        };
        let (font, places) = DataFont::parse(&create(&dx, &options, Some("A")));
        assert_eq!((font.chars[0].width, font.chars[0].height), (40, 50));
        assert_eq!(font.chars[0].levels, [max; 2000], "{bit_depth:?}");
        assert_eq!(places, [(0, true)], "{bit_depth:?}");
    }
}

#[test]
fn 文字を省略するとフォントのすべての文字を書き出す() {
    let _lock = common::lock();
    let dx = init();
    let name = "Dxrust All";
    // このフォントには、U+10000以上の文字もある。省略したときに書き出すのは、U+FFFFまで。
    let _font = WideFont::new(name, (600, 700));
    let options = FontDataFileOptions {
        name: Some(name.into()),
        ..Default::default()
    };
    let (font, _) = DataFont::parse(&create(&dx, &options, None));
    let codes: Vec<_> = font.chars.iter().map(|ch| ch.code).collect();
    assert_eq!(codes, [0x41, 0xff21]);
    // 既定値は8ビット。
    assert_eq!(font.bit_depth, 2);
    assert!(font.chars[0].levels.contains(&255));

    let (font, places) = DataFont::parse(&create(&dx, &options, Some("")));
    assert_eq!((font.chars.len(), places.len()), (0, 0));

    let arial = FontDataFileOptions {
        name: Some("Arial".into()),
        size: 8,
        bit_depth: FontImageBitDepth::Bit1,
        ..Default::default()
    };
    let (font, _) = DataFont::parse(&create(&dx, &arial, None));
    let codes: Vec<_> = font.chars.iter().map(|ch| ch.code).collect();
    assert!(codes.is_sorted());
    for ch in [' ', 'A', 'é', 'Α', 'Я', '€'] {
        assert!(codes.contains(&ch.into()), "{ch}");
    }
    assert!(!codes.contains(&'あ'.into()));
}

#[test]
fn 基本多言語面の外の文字を書き出す() {
    let _lock = common::lock();
    let dx = init();
    let name = "Dxrust Wide";
    let _font = WideFont::new(name, (600, 700));
    let options = FontDataFileOptions {
        name: Some(name.into()),
        size: 100,
        thickness: 4,
        adjust_size: false,
        ..Default::default()
    };
    // U+20BB8は、このフォントにない。
    let file = create(&dx, &options, Some("𠮷A\u{20bb8}"));
    let (font, places) = DataFont::parse(&file);
    let codes: Vec<_> = font.chars.iter().map(|ch| ch.code).collect();
    assert_eq!(codes, [0x2_0bb7, 0x41]);
    // 見出しの、U+FFFFを超える文字の数。
    assert_eq!(font_data::u32_at(&file, 20), 1);
    assert_eq!(places[0], places[1]);
    for ch in &font.chars {
        assert_eq!((ch.width, ch.height), (60, 70));
        assert_eq!((ch.x, ch.advance), (10, 80));
        assert!(ch.levels.iter().all(|level| *level == 255));
    }

    // 元のフォントにあれば、代替フォントは使わない。
    let main = dx
        .create_font_to_handle(&FontOptions {
            name: Some(name.into()),
            size: 100,
            thickness: 4,
            adjust_size: false,
            ..Default::default()
        })
        .unwrap();
    let mut data = single('𠮷', [0, 0, 101], &["#"], 0);
    data.chars.push(dots('\u{20bb8}', [0, 0, 102], &["#"]));
    dx.add_substitution_font_to_handle(&main, &load(&dx, &data), 0, 0)
        .unwrap();
    let advance = |text| dx.font_char_info(&main, text).unwrap().next_char_x;
    assert_eq!(advance("𠮷"), 80);
    assert_eq!(advance("\u{20bb8}"), 102);
}

#[test]
fn 文字セットごとの番号を書き出す() {
    let _lock = common::lock();
    let dx = init();
    for (char_set, number, format) in [
        (CharSet::Default, 0, 0xffff),
        (CharSet::ShiftJis, 1, 932),
        (CharSet::Hangeul, 2, 949),
        (CharSet::Big5, 3, 950),
        (CharSet::Gb2312, 4, 936),
        (CharSet::WesternEuropean, 5, 1252),
    ] {
        // 名前を指定しなければ、文字セットを持つフォントが使われる。
        let options = FontDataFileOptions {
            char_set: Some(char_set),
            ..Default::default()
        };
        let (font, _) = DataFont::parse(&create(&dx, &options, Some("A")));
        assert_eq!(
            (font.char_set, font.char_code_format),
            (number, format),
            "{char_set:?}"
        );
    }
}

#[test]
fn 画像でできたフォントは1ビットで書き出す() {
    let _lock = common::lock();
    let dx = init();
    let options = FontDataFileOptions {
        name: Some("Fixedsys".into()),
        char_set: Some(CharSet::WesternEuropean),
        bit_depth: FontImageBitDepth::Bit8,
        ..Default::default()
    };
    let (font, _) = DataFont::parse(&create(&dx, &options, Some("R")));
    assert_eq!(font.name, "Fixedsys");
    assert_eq!(font.bit_depth, 0);
    assert!(font.chars[0].levels.contains(&0) && font.chars[0].levels.contains(&1));
}

#[test]
fn 書き出したファイルを読む() {
    let _lock = common::lock();
    let dx = init();
    let dir = TempDir::new();
    let path = dir.0.join("font.dft");
    let options = FontDataFileOptions {
        name: Some("Arial".into()),
        size: 30,
        bit_depth: FontImageBitDepth::Bit8,
        ..Default::default()
    };
    // すでにあるファイルは、残りも含めて置き換える。
    fs::write(&path, vec![0; 1 << 20]).unwrap();
    dx.create_font_data_file(&path, &options, Some("AV. a"))
        .unwrap();
    assert!(fs::metadata(&path).unwrap().len() < 1 << 20);
    let font = dx
        .load_font_data_to_handle(&path, &FontDataOptions::default())
        .unwrap();
    let original = dx
        .create_font_to_handle(&FontOptions {
            name: Some("Arial".into()),
            size: 30,
            font_type: FontType::AntiAliasing8x8,
            ..Default::default()
        })
        .unwrap();
    let draw = |font: &Font| {
        clear(&dx, BACKGROUND);
        let color = color([250, 180, 20, 255]);
        dx.draw_string_to_handle(5, 5, "AVA .\naV", color, font)
            .unwrap();
        screen(&dx).pixels
    };
    let expected = draw(&original);
    assert!(expected.iter().any(|pixel| *pixel != BACKGROUND));
    assert_eq!(draw(&font), expected);
}

#[test]
fn 書き出せない指定を拒む() {
    let _lock = common::lock();
    let dx = init();
    let dir = TempDir::new();
    let path = dir.0.join("font.dft");
    let create = |options: FontDataFileOptions| dx.create_font_data_file(&path, &options, Some(""));
    let base = FontDataFileOptions::default();
    for (bit_depth, max) in [
        (FontImageBitDepth::Bit1, 4096),
        (FontImageBitDepth::Bit4, 2048),
        (FontImageBitDepth::Bit8, 2048),
    ] {
        let options = |size| FontDataFileOptions {
            bit_depth,
            size,
            ..base.clone()
        };
        assert!(is_invalid_argument(create(options(max + 1)), "size"));
        assert!(is_invalid_argument(create(options(0)), "size"));
        create(options(max)).unwrap();
    }
    let thick = FontDataFileOptions {
        thickness: 11,
        ..base.clone()
    };
    assert!(is_invalid_argument(create(thick), "thickness"));
    let unnamed = FontDataFileOptions {
        name: Some(String::new()),
        ..base.clone()
    };
    assert!(is_invalid_argument(create(unnamed), "name"));

    let missing = dir.0.join("ない").join("font.dft");
    let error = dx.create_font_data_file(&missing, &base, Some("a"));
    assert!(
        matches!(&error, Err(Error::Font(FontError::Save { path, .. })) if *path == missing),
        "{error:?}"
    );
}

// ---- 文字の代わりの画像 ----

/// 期待する画面。
struct Canvas(Vec<Rgba>);

impl Canvas {
    fn new() -> Self {
        Self(vec![BACKGROUND; 320 * 240])
    }

    fn put(&mut self, x: i32, y: i32, color: Rgba) {
        self.0[(y * 320 + x) as usize] = color;
    }

    /// `rows`の`#`の点を`color`にする。
    fn dots(&mut self, (x, y): (i32, i32), rows: &[&str], color: Rgba) {
        for (row, dy) in rows.iter().zip(0..) {
            for (dot, dx) in row.bytes().zip(0..) {
                if dot == b'#' {
                    self.put(x + dx, y + dy, color);
                }
            }
        }
    }

    #[track_caller]
    fn check(&self, actual: &Image, name: &str) {
        assert_eq!((actual.width, actual.height), (320, 240));
        for y in 0..240 {
            for x in 0..320 {
                assert_eq!(
                    actual.pixel(x, y),
                    self.0[(y * 320 + x) as usize],
                    "{name}: ({x}, {y})"
                );
            }
        }
    }
}

/// 違う画素だけを示す。
#[track_caller]
fn check_same(actual: &Image, expected: &Image, name: &str) {
    Canvas(expected.pixels.clone()).check(actual, name);
}

#[track_caller]
fn draw(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACKGROUND);
    draw().unwrap();
    screen(dx)
}

const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BLUE: Rgba = [0, 0, 255, 255];
const CLEAR: Rgba = [255, 255, 255, 0];
/// 3×2画素の、向きの分かる画像。左下は透明。
const PICTURE: [Rgba; 6] = [RED, GREEN, WHITE, CLEAR, BLUE, RED];
/// 本体の色。
const BODY: Rgba = [120, 60, 30, 255];

/// `a`と` `がある、行の補正が2画素で、行間が9画素のフォント。
fn small_font() -> DataFont {
    DataFont {
        chars: vec![
            dots('a', [1, 2, 6], &["##.", "#.."]),
            dots(' ', [0, 0, 4], &[]),
        ],
        ..Default::default()
    }
}
const A_ROWS: [&str; 2] = ["##.", "#.."];

/// `BODY`を掛けた画像の色。
fn tinted([r, g, b, _]: Rgba) -> Rgba {
    [r / 255 * BODY[0], g / 255 * BODY[1], b / 255 * BODY[2], 255]
}

#[test]
fn 文字の代わりに画像を描く() {
    let _lock = common::lock();
    let dx = init();
    let font = load(&dx, &small_font());
    let graph = alpha_graph(&dx, 3, &PICTURE);
    // ファイルにない文字にも使える。
    dx.add_font_image_to_handle(&font, '♪', &graph, -1, 5, 7)
        .unwrap();
    // 空白の代わりにも描く。
    dx.add_font_image_to_handle(&font, ' ', &graph, 0, 0, 3)
        .unwrap();
    dx.set_font_space_to_handle(&font, 10).unwrap();

    let mut expected = Canvas::new();
    let picture = |canvas: &mut Canvas, x: i32, y: i32| {
        for (pixel, i) in PICTURE.iter().zip(0..) {
            if pixel[3] > 0 {
                canvas.put(x + i % 3, y + i / 3, tinted(*pixel));
            }
        }
    };
    // 1行目は、aの後に、6 + 10だけ進んで♪、7 + 10だけ進んで空白。上に2画素ずれる。
    expected.dots((21, 30), &A_ROWS, BODY);
    picture(&mut expected, 20 + 16 - 1, 30 + 5 - 2);
    picture(&mut expected, 20 + 33, 30 - 2);
    // 2行目。
    picture(&mut expected, 20 - 1, 39 + 5 - 2);
    let text = "a♪ \n♪";
    let actual = draw(&dx, || {
        dx.draw_string_to_handle(20, 30, text, color(BODY), &font)
    });
    expected.check(&actual, "横書き");

    // 縁のあるフォントでも、画像の位置、大きさ、次の文字までの幅は変わらない。
    assert_eq!(
        dx.font_char_info(&font, "♪").unwrap(),
        FontCharInfo {
            draw_x: -1,
            draw_y: 5 - 2,
            next_char_x: 7,
            size_x: 3,
            size_y: 2,
        }
    );
    // 続きに異体字の番号があれば、画像を使わない。
    assert!(is_not_found(dx.font_char_info(&font, "♪\u{e0100}"), '♪'));
    // 計測にも使う。17 + 16 + 13
    assert_eq!(
        dx.draw_string_size_to_handle(text, &font, false).unwrap(),
        DrawStringSize {
            size_x: 46,
            size_y: 18,
            line_count: 2,
        }
    );
    let infos = dx
        .draw_string_char_info_to_handle(text, &font, false)
        .unwrap();
    let xs: Vec<_> = infos
        .iter()
        .map(|info| (info.draw_x, info.size_x))
        .collect();
    assert_eq!(
        xs,
        [
            (0.0, 16.0),
            (16.0, 17.0),
            (33.0, 13.0),
            (46.0, 0.0),
            (0.0, 17.0)
        ]
    );
}

#[test]
fn 画像を変形して描く() {
    let _lock = common::lock();
    let dx = init();
    let font = load(&dx, &small_font());
    let graph = alpha_graph(&dx, 3, &PICTURE);
    dx.add_font_image_to_handle(&font, '♪', &graph, 2, 3, 5)
        .unwrap();
    let body = color(BODY);
    // 1行目の、2文字目の画像の左上は、行の座標で(6 + 2, 3 - 2)。2行目では(2, 9 + 3 - 2)。
    let text = "a♪\n♪";
    let picture = [(8, 1), (2, 10)];
    // 行の座標の画素を、`place`で画面の画素の範囲にする。
    let expect = |place: &dyn Fn(i32, i32) -> Vec<(i32, i32)>| {
        let mut canvas = Canvas::new();
        for (row, y) in A_ROWS.iter().zip(0..) {
            for (dot, x) in row.bytes().zip(1..) {
                if dot == b'#' {
                    place(x, y)
                        .iter()
                        .for_each(|&(x, y)| canvas.put(x, y, BODY));
                }
            }
        }
        for (left, top) in picture {
            for (pixel, i) in PICTURE.iter().zip(0..) {
                if pixel[3] > 0 {
                    for (x, y) in place(left + i % 3, top + i / 3) {
                        canvas.put(x, y, tinted(*pixel));
                    }
                }
            }
        }
        canvas
    };

    // 横に4倍、縦に2倍。
    let scaled = |x0: i32, y0: i32| {
        move |x: i32, y: i32| -> Vec<(i32, i32)> {
            (0..8)
                .map(|i| (x0 + x * 4 + i % 4, y0 + y * 2 + i / 4))
                .collect()
        }
    };
    let expected = expect(&scaled(30, 40));
    let rate = (4.0, 2.0);
    let actual = draw(&dx, || {
        dx.draw_extend_string_to_handle(30, 40, rate, text, body, &font)
    });
    expected.check(&actual, "拡大");
    let actual = draw(&dx, || {
        dx.draw_extend_string_f_to_handle(30.0, 40.0, rate, text, body, &font)
    });
    expected.check(&actual, "小数の座標で拡大");

    // 縦書きでは、時計回りに90度回す。最初の行の右端は、14 - 2 × 2 = 10。
    let vertical = |x: i32, y: i32| vec![(30 + 9 - y, 40 + x)];
    let actual = draw(&dx, || {
        dx.draw_v_string_to_handle(30, 40, text, body, &font)
    });
    expect(&vertical).check(&actual, "縦書き");

    // (4, 5)を中心に、反時計回りに90度。
    let options = RotaStringOptions {
        rot_center: (4.0, 5.0),
        rot_angle: -std::f64::consts::FRAC_PI_2,
        ..Default::default()
    };
    let rotated = |x: i32, y: i32| vec![(100 + y - 5, 80 - (x - 4) - 1)];
    let actual = draw(&dx, || {
        dx.draw_rota_string_to_handle(100, 80, &options, text, body, &font)
    });
    expect(&rotated).check(&actual, "回転");

    // 変換行列。
    dx.set_transform_to_2d(Matrix::translation(Vector::new(50.0, 20.0, 0.0)))
        .unwrap();
    let actual = draw(&dx, || dx.draw_string_to_handle(3, 4, text, body, &font));
    dx.reset_transform_to_2d();
    expect(&|x, y| vec![(53 + x, 24 + y)]).check(&actual, "変換行列");

    // 自由変形。文字の並ぶ向きの範囲は0から11、行の向きは0から12まで。
    let (width, height) = (11 * 4, 12 * 2);
    let corners = [
        (30, 40),
        (30 + width, 40),
        (30 + width, 40 + height),
        (30, 40 + height),
    ];
    let actual = draw(&dx, || {
        dx.draw_modi_string_to_handle(corners, text, body, &font, false)
    });
    expected.check(&actual, "自由変形");

    // 縦書きの自由変形。画像だけの行も、範囲に含める。2行目の画像の左端は10 - 9 - 3 = -2だが、
    // 範囲の左端は、行の左端の-9になる。
    let text = "a\n♪";
    let corners = [(100, 40), (119, 40), (119, 45), (100, 45)];
    let actual = draw(&dx, || {
        dx.draw_modi_string_to_handle(corners, text, body, &font, true)
    });
    let upright = draw(&dx, || {
        dx.draw_v_string_to_handle(109, 40, text, body, &font)
    });
    check_same(&actual, &upright, "縦書きの自由変形");
}

#[test]
fn 画像を台形に変形する() {
    let _lock = common::lock();
    let dx = init();
    let font = load(&dx, &small_font());
    let picture = [RED, GREEN, WHITE, WHITE, BLUE, RED];
    let graph = alpha_graph(&dx, 3, &picture);
    // 範囲は、文字の位置から画像の右下までの3×2になる。
    dx.add_font_image_to_handle(&font, '♪', &graph, 0, 2, 3)
        .unwrap();
    let image = draw(&dx, || {
        let points = [(110, 20), (210, 20), (300, 220), (20, 220)];
        dx.draw_modi_string_to_handle(points, "♪", color(WHITE), &font, false)
    });
    let mut count = [0; 6];
    for y in 20..220 {
        for x in 0..320 {
            let v = (f64::from(y) + 0.5 - 20.0) / 200.0;
            let (left, right) = (110.0 - 90.0 * v, 210.0 + 90.0 * v);
            let u = (f64::from(x) + 0.5 - left) / (right - left);
            let (local_x, local_y) = (u * 3.0, v * 2.0);
            // 三角形に分けて近似するため、画素の境目の近くは比べない。
            let is_near = |value: f64| (value - value.round()).abs() < 0.1;
            if is_near(local_x) || is_near(local_y) {
                continue;
            }
            let expected = if (0.0..3.0).contains(&local_x) {
                let index = local_y as usize * 3 + local_x as usize;
                count[index] += 1;
                picture[index]
            } else {
                BACKGROUND
            };
            assert_eq!(image.pixel(x, y), expected, "({x}, {y})");
        }
    }
    assert!(count.iter().all(|count| *count > 1000), "{count:?}");
}

/// 文字の代わりの画像は、同じ位置と大きさで画像を描く関数と、同じ結果になる。
#[test]
fn 画像の描画の関数と同じように補間する() {
    let _lock = common::lock();
    let dx = init();
    let font = load(&dx, &small_font());
    let white = color(WHITE);
    const BLACK: Rgba = [0, 0, 0, 255];
    // 左半分と右半分で、色が違う。
    let sheet = [[BLUE, WHITE, RED, GREEN], [WHITE, BLUE, GREEN, CLEAR]].concat();
    let sheet = alpha_graph(&dx, 4, &sheet);
    let part = dx.derivation_graph(&sheet, Rect::new(2, 0, 4, 2)).unwrap();
    // 黒は、透過色として扱われる。
    let keyed = opaque_graph(&dx, 2, &[RED, BLACK, GREEN, BLUE]);
    for (name, graph) in [("一部", &part), ("透過色", &keyed)] {
        dx.add_font_image_to_handle(&font, '♪', graph, 0, 2, 2)
            .unwrap();
        let info = dx.font_char_info(&font, "♪").unwrap();
        assert_eq!((info.size_x, info.size_y), (2, 2));
        dx.set_draw_mode(DrawMode::Bilinear);
        let check = |case: &str, text: Image, graph: Image| {
            assert!(graph.pixels.iter().any(|pixel| *pixel != BACKGROUND));
            check_same(&text, &graph, &format!("{name}: {case}"));
        };
        check(
            "等倍",
            draw(&dx, || dx.draw_string_to_handle(20, 30, "♪", white, &font)),
            draw(&dx, || dx.draw_graph(20, 30, graph, true)),
        );
        for mode in [
            BlendMode::Alpha,
            BlendMode::Sub,
            BlendMode::Mul,
            BlendMode::InvSrc,
        ] {
            dx.set_draw_blend_mode(mode, 200);
            check(
                &format!("{mode:?}"),
                draw(&dx, || dx.draw_string_to_handle(20, 30, "♪", white, &font)),
                draw(&dx, || dx.draw_graph(20, 30, graph, true)),
            );
        }
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
        let rate = (8.0, 8.0);
        check(
            "拡大",
            draw(&dx, || {
                dx.draw_extend_string_to_handle(20, 30, rate, "♪", white, &font)
            }),
            draw(&dx, || {
                dx.draw_extend_graph(Rect::new(20, 30, 36, 46), graph, true)
            }),
        );
        check(
            "小数の座標",
            draw(&dx, || {
                dx.draw_string_f_to_handle(20.25, 30.5, "♪", white, &font)
            }),
            draw(&dx, || dx.draw_graph_f(20.25, 30.5, graph, true)),
        );
        check(
            "小数の座標で拡大",
            draw(&dx, || {
                dx.draw_extend_string_f_to_handle(20.25, 30.5, rate, "♪", white, &font)
            }),
            draw(&dx, || {
                dx.draw_extend_graph_f((20.25, 30.5), (36.25, 46.5), graph, true)
            }),
        );
        let options = RotaStringOptions {
            rot_center: (1.0, 0.5),
            ex_rate: rate,
            rot_angle: 0.5,
            ..Default::default()
        };
        let style = RotaGraphStyle {
            center: Some((1.0, 0.5)),
            rate,
            angle: 0.5,
            ..Default::default()
        };
        check(
            "回転",
            draw(&dx, || {
                dx.draw_rota_string_to_handle(100, 80, &options, "♪", white, &font)
            }),
            draw(&dx, || dx.draw_rota_graph(100, 80, &style, graph, true)),
        );
        dx.set_transform_to_2d(Matrix::scaling(Vector::new(8.0, 8.0, 1.0)))
            .unwrap();
        check(
            "変換行列",
            draw(&dx, || dx.draw_string_to_handle(3, 4, "♪", white, &font)),
            draw(&dx, || dx.draw_graph(3, 4, graph, true)),
        );
        dx.reset_transform_to_2d();
        dx.set_draw_mode(DrawMode::Nearest);
    }
}

#[test]
fn 画面へのログ出力でも画像を使う() {
    let _lock = common::lock();
    let dx = init();
    let font = load(&dx, &small_font());
    let graph = alpha_graph(&dx, 3, &PICTURE);
    dx.add_font_image_to_handle(&font, '♪', &graph, 0, 3, 7)
        .unwrap();
    dx.set_log_font_handle(Some(&font)).unwrap();
    // 色が変わる所では、前の文字列の幅だけ右から描く。
    dx.printf_dx("♪a").unwrap();
    dx.set_print_color_dx(color(BODY));
    dx.printf_dx("♪").unwrap();
    clear(&dx, BACKGROUND);
    dx.screen_flip().unwrap();
    let actual = screen(&dx);
    let expected = draw(&dx, || {
        dx.draw_string_to_handle(0, 0, "♪a", color(WHITE), &font)?;
        dx.draw_string_to_handle(7 + 6, 0, "♪", color(BODY), &font)
    });
    check_same(&actual, &expected, "ログ");
    assert!(expected.pixels.contains(&tinted(BLUE)));
}

#[test]
fn 画像にも描画の設定を使う() {
    let _lock = common::lock();
    let dx = init();
    let font = DataFont {
        chars: vec![dots('a', [0, 0, 4], &["##"])],
        ..Default::default()
    };
    let options = FontDataOptions {
        edge_size: 1,
        ..Default::default()
    };
    let font = dx
        .load_font_data_from_mem_to_handle(&font.build(), &options)
        .unwrap();
    let graph = alpha_graph(&dx, 1, &[WHITE]);
    dx.add_font_image_to_handle(&font, 'a', &graph, 0, 5, 4)
        .unwrap();
    // 縁の分のずれも、縁もない。
    let at = |draw_type: FontDrawType, text_color: Rgba| {
        dx.set_font_only_draw_type(draw_type);
        let colors = (color(text_color), color(GREEN));
        let image = draw(&dx, || dx.draw_string_to_handle(10, 10, "a", colors, &font));
        dx.set_font_only_draw_type(FontDrawType::Both);
        image
    };
    let expect = |pixel: Rgba, name: &str, actual: &Image| {
        let mut canvas = Canvas::new();
        canvas.put(10, 13, pixel);
        canvas.check(actual, name);
    };
    expect(BODY, "両方", &at(FontDrawType::Both, BODY));
    expect(BODY, "本体だけ", &at(FontDrawType::BodyOnly, BODY));
    Canvas::new().check(&at(FontDrawType::EdgeOnly, BODY), "縁だけ");

    // 輝度を掛ける。
    dx.set_draw_bright(255, 0, 255);
    expect([120, 0, 30, 255], "輝度", &at(FontDrawType::Both, BODY));
    dx.set_draw_bright(255, 255, 255);

    // ブレンド画像は、文字列には使わない。
    let blue = alpha_graph(&dx, 1, &[BLUE]);
    let blend_graph = BlendGraph::new(&blue, BlendGraphType::Normal { ratio: 255 });
    dx.set_blend_graph(Some(&blend_graph)).unwrap();
    expect(BODY, "ブレンド画像", &at(FontDrawType::Both, BODY));
    dx.set_blend_graph(None).unwrap();

    // 加算。
    dx.set_draw_blend_mode(BlendMode::Add, 255);
    let sum = [40 + 120, 90 + 60, 200 + 30, 255];
    expect(sum, "加算", &at(FontDrawType::Both, BODY));
    // 不透明度0では、何も描かれない。
    dx.set_draw_blend_mode(BlendMode::Alpha, 0);
    Canvas::new().check(&at(FontDrawType::Both, BODY), "透明");
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
    // 色のアルファは、不透明度になる。
    let clear = [120, 60, 30, 0];
    Canvas::new().check(&at(FontDrawType::Both, clear), "透明な色");

    // 自由変形でも、縁だけなら描かない。
    // 範囲は、文字の位置から画像の右下までの1×4なので、4倍になる。
    let corners = [(50, 50), (54, 50), (54, 66), (50, 66)];
    let modi = |draw_type| {
        dx.set_font_only_draw_type(draw_type);
        draw(&dx, || {
            dx.draw_modi_string_to_handle(corners, "a", color(BODY), &font, false)
        })
    };
    Canvas::new().check(&modi(FontDrawType::EdgeOnly), "自由変形の縁だけ");
    let mut expected = Canvas::new();
    expected.dots((50, 62), &["####"; 4], BODY);
    expected.check(&modi(FontDrawType::Both), "自由変形");

    // アルファのない画像。
    let opaque = opaque_graph(&dx, 1, &[RED]);
    dx.add_font_image_to_handle(&font, 'a', &opaque, 0, 5, 4)
        .unwrap();
    expect(
        [120, 0, 0, 255],
        "アルファのない画像",
        &at(FontDrawType::Both, BODY),
    );
}

#[test]
fn 滑らかに拡大した画像の縁() {
    let _lock = common::lock();
    let dx = init();
    let font = load(&dx, &small_font());
    // 画像の端の外側の画素は混ざらず、範囲の外にも描かない。
    let graph = alpha_graph(&dx, 2, &[RED, GREEN, RED, GREEN]);
    dx.add_font_image_to_handle(&font, '♪', &graph, 0, 2, 2)
        .unwrap();
    dx.set_draw_mode(DrawMode::Bilinear);
    let image = draw(&dx, || {
        dx.draw_extend_string_to_handle(20, 30, (8.0, 8.0), "♪", color(WHITE), &font)
    });
    dx.set_draw_mode(DrawMode::Nearest);
    let plain = draw(&dx, || {
        dx.set_draw_mode(DrawMode::Bilinear);
        let result = dx.draw_extend_graph(Rect::new(20, 30, 36, 46), &graph, true);
        dx.set_draw_mode(DrawMode::Nearest);
        result
    });
    assert_eq!(image.pixel(20, 30), RED);
    assert_eq!(image.pixel(35, 45), GREEN);
    check_same(&image, &plain, "拡大");
}

#[test]
fn 画像を登録し直す() {
    let _lock = common::lock();
    let dx = init();
    let font = load(&dx, &small_font());
    let graph_num = || dx.handle_num(HandleType::Graph);
    let before = graph_num();
    let first = alpha_graph(&dx, 1, &[RED]);
    let second = alpha_graph(&dx, 2, &[GREEN, GREEN]);
    let info = |text: &str| dx.font_char_info(&font, text).unwrap();
    let original = info("a");
    let copy = font.clone();
    dx.add_font_image_to_handle(&font, 'a', &first, 1, 2, 3)
        .unwrap();
    dx.add_font_image_to_handle(&font, 'b', &first, 4, 5, 6)
        .unwrap();
    assert_eq!((info("a").size_x, info("a").next_char_x), (1, 3));
    // 複製したフォントにも効く。
    assert_eq!(dx.font_char_info(&copy, "a").unwrap(), info("a"));
    dx.add_font_image_to_handle(&font, 'a', &second, 7, 8, 9)
        .unwrap();
    assert_eq!((info("a").size_x, info("a").next_char_x), (2, 9));
    assert_eq!(info("b").next_char_x, 6);

    // 登録した画像は、フォントが持ち続ける。
    drop((first, second));
    assert_eq!(graph_num(), before + 2);
    dx.sub_font_image_to_handle(&font, 'a').unwrap();
    assert_eq!(graph_num(), before + 1);
    assert_eq!(info("a"), original);
    assert_eq!(info("b").next_char_x, 6);
    assert!(is_invalid_argument(
        dx.sub_font_image_to_handle(&font, 'a'),
        "ch"
    ));
    drop((font, copy));
    assert_eq!(graph_num(), before);
}

#[test]
fn インストールされたフォントに画像を登録する() {
    let _lock = common::lock();
    let dx = init();
    let font = dx
        .create_font_to_handle(&FontOptions {
            name: Some("Arial".into()),
            adjust_size: false,
            ..Default::default()
        })
        .unwrap();
    let info = |text: &str| dx.font_char_info(&font, text).unwrap();
    let (letter, other, missing) = (info("A"), info("B"), info("い"));
    let graph = alpha_graph(&dx, 1, &[RED]);
    // 16ビットに収まらない値も、そのまま使う。
    dx.add_font_image_to_handle(&font, 'A', &graph, 40_000, -50_000, 70_000)
        .unwrap();
    assert_eq!(
        info("A"),
        FontCharInfo {
            draw_x: 40_000,
            draw_y: -50_000,
            next_char_x: 70_000,
            size_x: 1,
            size_y: 1,
        }
    );
    assert_eq!(info("B"), other);
    // フォントにも画像にもない文字は、記号のまま。
    assert_eq!(info("い"), missing);
    let width = dx.draw_string_width_to_handle("AA", &font).unwrap();
    assert_eq!(width, 140_000);

    dx.add_font_image_to_handle(&font, 'A', &graph, 2, 3, 4)
        .unwrap();
    let mut expected = Canvas::new();
    for x in [12, 16] {
        expected.put(x, 23, tinted(RED));
    }
    let actual = draw(&dx, || {
        dx.draw_string_to_handle(10, 20, "AA", color(BODY), &font)
    });
    expected.check(&actual, "描画");
    dx.sub_font_image_to_handle(&font, 'A').unwrap();
    assert_eq!(info("A"), letter);
}

#[test]
fn 画像の後では間隔を調整しない() {
    let _lock = common::lock();
    let dx = init();
    let mut font = small_font();
    font.kerning = vec![('a'.into(), 'a'.into(), 3), ('a'.into(), 'b'.into(), 5)];
    let font = load(&dx, &font);
    let graph = alpha_graph(&dx, 1, &[RED]);
    dx.add_font_image_to_handle(&font, 'b', &graph, 0, 0, 100)
        .unwrap();
    let kerning = |first, second| {
        dx.draw_string_kerning_pair_info_to_handle(first, second, &font)
            .unwrap()
    };
    let width = |text| dx.draw_string_width_to_handle(text, &font).unwrap();
    assert_eq!((kerning('a', 'a'), width("aa")), (3, 6 + 3 + 6));
    assert_eq!((kerning('a', 'b'), width("ab")), (5, 6 + 5 + 100));
    dx.add_font_image_to_handle(&font, 'a', &graph, 0, 0, 6)
        .unwrap();
    assert_eq!((kerning('a', 'a'), width("aa")), (0, 12));
}

#[test]
fn 基本イメージとマスク画面では画像を使わない() {
    let _lock = common::lock();
    let dx = init();
    let font = load(&dx, &small_font());
    let expected = |font: &Font| {
        let mut image = BaseImage::new(12, 6, ColorData::ARGB8).unwrap();
        dx.font_base_image_blt_to_handle(0, 0, "aa", &mut image, None, font, false)
            .unwrap();
        let mut drawn = BaseImage::new(12, 6, ColorData::ARGB8).unwrap();
        let size = dx
            .font_cache_string_draw_to_handle(
                0,
                0,
                "aa",
                color(BODY),
                &mut drawn,
                None,
                font,
                false,
            )
            .unwrap();
        // 前の結果が残らないように、作り直す。
        dx.delete_mask_screen().unwrap();
        dx.create_mask_screen().unwrap();
        dx.draw_string_mask_to_handle(0, 0, true, "aa", font)
            .unwrap();
        let mask = dx.mask_screen_data(Rect::new(0, 0, 12, 6)).unwrap();
        assert!(mask.data().contains(&0) && mask.data().contains(&255));
        let pixels = |image: &BaseImage| -> Vec<ColorU8> {
            (0..72)
                .map(|i| image.get_pixel(i % 12, i / 12).unwrap())
                .collect()
        };
        (pixels(&image), pixels(&drawn), size, mask)
    };
    let before = expected(&font);
    let graph = alpha_graph(&dx, 1, &[RED]);
    dx.add_font_image_to_handle(&font, 'a', &graph, 5, 5, 5)
        .unwrap();
    assert_eq!(expected(&font), before);
}

#[test]
fn 描けない画像と別のdxの画像() {
    let _lock = common::lock();
    let dx = init();
    let font = load(&dx, &small_font());
    let screen = dx.make_screen(8, 8, false).unwrap();
    dx.add_font_image_to_handle(&font, 'a', &screen, 0, 0, 8)
        .unwrap();
    dx.set_draw_screen(DrawScreen::Graph(screen)).unwrap();
    // 描画先自身は描けない。
    let result = dx.draw_string_to_handle(0, 0, "a", color(BODY), &font);
    assert!(matches!(
        result,
        Err(Error::Graphics(GraphicsError::DrawScreenInUse))
    ));
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.draw_string_to_handle(0, 0, "a", color(BODY), &font)
        .unwrap();

    // 表せないほど遠い位置では、何も描かない。
    let far = draw(&dx, || {
        let rate = (f64::MAX, 1.0);
        dx.draw_extend_string_to_handle(0, 0, rate, "a", color(BODY), &font)
    });
    Canvas::new().check(&far, "遠い位置");

    let graph = alpha_graph(&dx, 1, &[RED]);
    drop(dx);
    let dx = init();
    let new_font = load(&dx, &small_font());
    let new_graph = alpha_graph(&dx, 1, &[RED]);
    for result in [
        dx.add_font_image_to_handle(&new_font, 'a', &graph, 0, 0, 1),
        dx.add_font_image_to_handle(&font, 'a', &new_graph, 0, 0, 1),
        dx.sub_font_image_to_handle(&font, 'a'),
        dx.add_substitution_font_to_handle(&new_font, &font, 0, 0),
        dx.add_substitution_font_to_handle(&font, &new_font, 0, 0),
        dx.sub_substitution_font_to_handle(&new_font, &font),
        dx.sub_substitution_font_to_handle(&font, &new_font),
    ] {
        assert_eq!(result, Err(Error::HandleOwnerMismatch));
    }
    let options = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let cube = dx.make_graph_with_options(4, 4, &options).unwrap();
    assert!(is_invalid_argument(
        dx.add_font_image_to_handle(&new_font, 'a', &cube, 0, 0, 1),
        "graph"
    ));
    // 失敗したときは、登録しない。
    assert_eq!(dx.font_char_info(&new_font, "a").unwrap().next_char_x, 6);
}

// ---- 代替フォント ----

/// `ch`だけがあるフォント。`add_height`の半分だけ上にずれ、行間は`14 - add_height`になる。
fn single(ch: char, position: [i16; 3], rows: &[&str], add_height: u16) -> DataFont {
    DataFont {
        add_height,
        chars: vec![dots(ch, position, rows)],
        ..Default::default()
    }
}

#[test]
fn 代替フォントの文字を並べる() {
    let _lock = common::lock();
    let dx = init();
    let mut data = small_font();
    // 元のフォントの間隔の調整は、元のフォントの文字の後だけに使う。
    data.kerning = vec![('a'.into(), 'b'.into(), 1), ('b'.into(), 'a'.into(), 50)];
    let font = load(&dx, &data);
    let mut data = single('b', [0, 1, 5], &["#", "#", "#"], 8);
    data.kerning = vec![('b'.into(), 'a'.into(), 2), ('a'.into(), 'b'.into(), 60)];
    data.chars.push(dots('a', [0, 0, 90], &["####"]));
    let substitution = load(&dx, &data);
    dx.set_font_space_to_handle(&font, 10).unwrap();
    dx.set_font_space_to_handle(&substitution, 20).unwrap();
    // 行間には、元のフォントのものを使う。
    dx.set_font_line_space_to_handle(&font, 12).unwrap();
    dx.set_font_line_space_to_handle(&substitution, 70).unwrap();
    dx.add_substitution_font_to_handle(&font, &substitution, 3, 6)
        .unwrap();

    // aは17、bは27進む。
    let text = "ab\nba";
    // 行の座標での、aとbの左上。bは、上に4画素寄せてから、右に3、下に6ずらす。
    let a = [(1, 0), (27 + 1, 12)];
    let b = [(17 + 3, 1 - 4 + 6), (3, 12 + 1 - 4 + 6)];
    const B_ROWS: [&str; 3] = ["#", "#", "#"];
    let mut expected = Canvas::new();
    for (x, y) in a {
        expected.dots((30 + x, 40 + y), &A_ROWS, BODY);
    }
    for (x, y) in b {
        expected.dots((30 + x, 40 + y), &B_ROWS, BODY);
    }
    let actual = draw(&dx, || {
        dx.draw_string_to_handle(30, 40, text, color(BODY), &font)
    });
    expected.check(&actual, "横書き");

    // 縦書きでは、横書きの配置をそのまま回す。元のフォントの最初の行の右端は10。
    let mut expected = Canvas::new();
    let mut rotate = |(left, top): (i32, i32), rows: &[&str]| {
        for (row, y) in rows.iter().zip(0..) {
            for (dot, x) in row.bytes().zip(0..) {
                if dot == b'#' {
                    expected.put(30 + 9 - (top + y), 40 + left + x, BODY);
                }
            }
        }
    };
    a.into_iter().for_each(|position| rotate(position, &A_ROWS));
    b.into_iter().for_each(|position| rotate(position, &B_ROWS));
    let actual = draw(&dx, || {
        dx.draw_v_string_to_handle(30, 40, text, color(BODY), &font)
    });
    expected.check(&actual, "縦書き");

    // 自由変形の範囲は、横が30まで、縦が18まで。
    let mut expected = Canvas::new();
    for (x, y) in a {
        expected.dots((30 + x, 40 + y), &A_ROWS, BODY);
    }
    for (x, y) in b {
        expected.dots((30 + x, 40 + y), &B_ROWS, BODY);
    }
    let corners = [(30, 40), (61, 40), (61, 58), (30, 58)];
    let actual = draw(&dx, || {
        dx.draw_modi_string_to_handle(corners, text, color(BODY), &font, false)
    });
    expected.check(&actual, "自由変形");

    // 縦書きの自由変形。左端は最後の行の左、上は0、右は10 - 0、下は31。
    let actual = draw(&dx, || {
        let corners = [(100, 40), (122, 40), (122, 71), (100, 71)];
        dx.draw_modi_string_to_handle(corners, text, color(BODY), &font, true)
    });
    let upright = draw(&dx, || {
        dx.draw_v_string_to_handle(112, 40, text, color(BODY), &font)
    });
    assert!(actual.pixels.contains(&BODY));
    for (i, (actual, upright)) in actual.pixels.iter().zip(&upright.pixels).enumerate() {
        // 2行目のbの下の1画素は、行の左端からはみ出すので、欠ける。
        let (x, y) = (i % 320, i / 320);
        if x >= 100 {
            assert_eq!(actual, upright, "({x}, {y})");
        }
    }

    // 時計回りの90度の回転では、ずらす距離も一緒に回転する。
    let mut expected = Canvas::new();
    let glyphs = a.map(|position| (position, &A_ROWS[..]));
    let glyphs = glyphs
        .into_iter()
        .chain(b.map(|position| (position, &B_ROWS[..])));
    for ((left, top), rows) in glyphs {
        for (row, y) in rows.iter().zip(0..) {
            for (dot, x) in row.bytes().zip(0..) {
                if dot == b'#' {
                    expected.put(100 - (top + y) - 1, 80 + left + x, BODY);
                }
            }
        }
    }
    let options = RotaStringOptions {
        rot_angle: std::f64::consts::FRAC_PI_2,
        ..Default::default()
    };
    let actual = draw(&dx, || {
        dx.draw_rota_string_to_handle(100, 80, &options, text, color(BODY), &font)
    });
    expected.check(&actual, "回転");

    // 基本イメージの縦書きでは、文字を回さない。
    let mut image = BaseImage::new(60, 60, ColorData::ARGB8).unwrap();
    dx.font_base_image_blt_to_handle(30, 0, text, &mut image, None, &font, true)
        .unwrap();
    let drawn: Vec<_> = (0..60 * 60)
        .filter(|i| image.get_pixel(i % 60, i / 60).unwrap().a > 0)
        .map(|i| (i % 60 - 30, i / 60))
        .collect();
    let mut expected = Vec::new();
    for (x, y) in [(1 - 2, 2), (-12 + 1 - 2, 27 + 2)] {
        expected.extend([(x, y), (x + 1, y), (x, y + 1)]);
    }
    for (x, y) in [(3 - 4, 17 + 1 + 6), (-12 + 3 - 4, 1 + 6)] {
        expected.extend([(x, y), (x, y + 1), (x, y + 2)]);
    }
    expected.sort_by_key(|(x, y)| (*y, *x));
    assert_eq!(drawn, expected);

    // 計測。間隔の調整は、1つ目の文字のフォントのものを使う。
    let width = |text| dx.draw_string_width_to_handle(text, &font).unwrap();
    assert_eq!(width("a"), 16);
    assert_eq!(width("b"), 25);
    assert_eq!(width("ab"), 16 + 1 + 25);
    assert_eq!(width("ba"), 25 + 2 + 16);
    let kerning = |first, second| {
        dx.draw_string_kerning_pair_info_to_handle(first, second, &font)
            .unwrap()
    };
    assert_eq!((kerning('a', 'b'), kerning('b', 'a')), (1, 2));
    // 最後の行の高さは、最後の文字のフォントの高さ。行間の設定は使わない。
    let height = |text| {
        let size = dx.draw_string_size_to_handle(text, &font, false);
        size.unwrap().size_y
    };
    assert_eq!(height("ba"), 14 - 5);
    assert_eq!(height("ab"), 14 - 8);
    assert_eq!(height("a\nb"), 12 + 6);
    assert_eq!(height("b\n"), 12 + 9);
    let infos = dx
        .draw_string_char_info_to_handle("ab", &font, false)
        .unwrap();
    // 位置には、代替フォントのずれを含めない。
    let infos: Vec<_> = infos
        .iter()
        .map(|info| [info.draw_x, info.draw_y, info.size_x, info.size_y])
        .collect();
    assert_eq!(infos, [[0.0, 0.0, 16.0, 12.0], [17.0, 0.0, 25.0, 12.0]]);
    // 1文字の情報には含める。
    assert_eq!(
        dx.font_char_info(&font, "b").unwrap(),
        FontCharInfo {
            draw_x: 3,
            draw_y: 1 - 4 + 6,
            next_char_x: 5,
            size_x: 1,
            size_y: 3,
        }
    );

    // 代替フォントに登録した画像でも、字間、位置の補正、最後の行の高さには、代替フォントのものを使う。
    let graph = alpha_graph(&dx, 1, &[WHITE]);
    dx.add_font_image_to_handle(&substitution, '♪', &graph, 2, 3, 4)
        .unwrap();
    let mut expected = Canvas::new();
    for x in [0, 4 + 20] {
        expected.put(30 + x + 2 + 3, 40 + 3 - 4 + 6, BODY);
    }
    let actual = draw(&dx, || {
        dx.draw_string_to_handle(30, 40, "♪♪", color(BODY), &font)
    });
    expected.check(&actual, "代替フォントの画像");
    assert_eq!((width("♪"), width("♪a")), (24, 24 + 16));
    assert_eq!((height("♪"), height("a\n♪")), (14 - 8, 12 + 6));
}

#[test]
fn 代替フォントを探す順() {
    let _lock = common::lock();
    let dx = init();
    let advance = |font: &Font, text: &str| dx.font_char_info(font, text).unwrap().next_char_x;
    let make = |chars: &[(char, i16)]| {
        let chars = chars
            .iter()
            .map(|(ch, advance)| dots(*ch, [0, 2, *advance], &["#"]));
        load(
            &dx,
            &DataFont {
                chars: chars.collect(),
                ..Default::default()
            },
        )
    };
    let main = make(&[('a', 1)]);
    let first = make(&[('b', 2)]);
    let nested = make(&[('a', 3), ('b', 3), ('c', 3), ('d', 3)]);
    let second = make(&[('c', 4), ('d', 4), ('e', 4)]);
    dx.add_substitution_font_to_handle(&first, &nested, 10, 20)
        .unwrap();
    dx.add_substitution_font_to_handle(&main, &first, 100, 200)
        .unwrap();
    dx.add_substitution_font_to_handle(&main, &second, 7, 8)
        .unwrap();
    // 登録した順に、代替フォントの代替フォントも先に探す。
    for (text, expected, x, y) in [
        ("a", 1, 0, 0),
        ("b", 2, 100, 200),
        ("c", 3, 110, 220),
        ("e", 4, 7, 8),
    ] {
        let info = dx.font_char_info(&main, text).unwrap();
        assert_eq!(
            (info.next_char_x, info.draw_x, info.draw_y),
            (expected, x, y),
            "{text}"
        );
    }
    assert!(is_not_found(dx.font_char_info(&main, "f"), 'f'));

    // 画像は、それぞれのフォントの文字より先に使う。
    let graph = alpha_graph(&dx, 1, &[RED]);
    dx.add_font_image_to_handle(&second, 'c', &graph, 0, 0, 50)
        .unwrap();
    assert_eq!(advance(&main, "c"), 3);
    dx.add_font_image_to_handle(&second, 'f', &graph, 1, 2, 51)
        .unwrap();
    let info = dx.font_char_info(&main, "f").unwrap();
    assert_eq!((info.draw_x, info.draw_y, info.next_char_x), (8, 8, 51));

    // `i32`を超える位置は、端の値にする。
    let far = make(&[('a', 1)]);
    dx.add_substitution_font_to_handle(&far, &second, i32::MAX, i32::MIN)
        .unwrap();
    dx.add_font_image_to_handle(&second, 'g', &graph, 5, -5, 1)
        .unwrap();
    let info = dx.font_char_info(&far, "g").unwrap();
    assert_eq!((info.draw_x, info.draw_y), (i32::MAX, i32::MIN));

    // 2回登録したものは、最初のものから取り消す。
    dx.add_substitution_font_to_handle(&main, &first, 1, 1)
        .unwrap();
    dx.sub_substitution_font_to_handle(&main, &first).unwrap();
    assert_eq!(dx.font_char_info(&main, "b").unwrap().draw_x, 1);
    assert_eq!(advance(&main, "d"), 4);
    dx.sub_substitution_font_to_handle(&main, &first).unwrap();
    assert!(is_not_found(dx.font_char_info(&main, "b"), 'b'));
    assert!(is_invalid_argument(
        dx.sub_substitution_font_to_handle(&main, &first),
        "substitution_font"
    ));
}

#[test]
fn 代替フォントの循環を拒む() {
    let _lock = common::lock();
    let dx = init();
    let [a, b, c, d] = ['a', 'b', 'c', 'd'].map(|ch| load(&dx, &single(ch, [0, 0, 1], &["#"], 0)));
    let add = |font: &Font, substitution: &Font| {
        dx.add_substitution_font_to_handle(font, substitution, 0, 0)
    };
    let is_cycle = |result| is_invalid_argument(result, "substitution_font");
    assert!(is_cycle(add(&a, &a)));
    assert!(is_cycle(add(&a, &a.clone())));
    add(&a, &b).unwrap();
    assert!(is_cycle(add(&b, &a)));
    add(&b, &c).unwrap();
    assert!(is_cycle(add(&c, &a)));
    // 同じフォントへの道が2つあるのは構わない。
    add(&a, &c).unwrap();
    add(&c, &d).unwrap();
    assert_eq!(dx.font_char_info(&a, "d").unwrap().next_char_x, 1);
    assert!(is_not_found(dx.font_char_info(&a, "e"), 'e'));
    // 取り消せば、逆の向きに登録できる。
    dx.sub_substitution_font_to_handle(&a, &b).unwrap();
    add(&b, &a).unwrap();

    // 登録したフォントを破棄しても、代替フォントの登録は変わらない。
    let e = load(&dx, &single('e', [0, 0, 1], &["#"], 0));
    add(&e, &b).unwrap();
    drop(e);
    for text in ["a", "c", "d"] {
        assert_eq!(dx.font_char_info(&b, text).unwrap().next_char_x, 1);
    }

    let count = || dx.handle_num(HandleType::Font);
    let before = count();
    drop((a, c, d));
    // `b`が、残りを持っている。
    assert_eq!(count(), before);
    drop(b);
    assert_eq!(count(), before - 4);
}

#[test]
fn 代替フォントを多く登録する() {
    let _lock = common::lock();
    let dx = init();
    let file = single('a', [0, 0, 1], &["#"], 0).build();
    let options = FontDataOptions::default();
    let new = || {
        dx.load_font_data_from_mem_to_handle(&file, &options)
            .unwrap()
    };
    let last = load(&dx, &single('z', [0, 0, 9], &["#"], 0));
    let before = dx.handle_num(HandleType::Font);
    let add = |font: &Font, substitution: &Font, x| {
        dx.add_substitution_font_to_handle(font, substitution, x, 0)
            .unwrap();
    };
    // 長くつないでも、探せる。破棄しても、スタックがあふれない。
    let first = new();
    let mut end = first.clone();
    for _ in 1..20_000 {
        let next = new();
        add(&end, &next, 1);
        end = next;
    }
    add(&end, &last, 1);
    drop(end);
    let info = dx.font_char_info(&first, "z").unwrap();
    assert_eq!((info.next_char_x, info.draw_x), (9, 20_000));
    assert_eq!(dx.handle_num(HandleType::Font), before + 20_000);
    drop(first);
    assert_eq!(dx.handle_num(HandleType::Font), before);

    // どのフォントへの道も2つにすると、道の数は、フォントの数だけ倍になっていく。それでも、すぐに探せる。
    let first = new();
    let mut end = first.clone();
    for _ in 0..100 {
        let next = new();
        add(&end, &next, 1);
        add(&end, &next, 5);
        end = next;
    }
    add(&end, &last, 1);
    drop(end);
    assert_eq!(dx.font_char_info(&first, "z").unwrap().draw_x, 101);
    assert!(is_not_found(dx.font_char_info(&first, "y"), 'y'));
    drop(first);
    assert_eq!(dx.handle_num(HandleType::Font), before);

    // 原典の上限の16個より多く登録する。
    let wide = new();
    for _ in 0..16 {
        dx.add_substitution_font_to_handle(&wide, &new(), 0, 0)
            .unwrap();
    }
    dx.add_substitution_font_to_handle(&wide, &last, 0, 0)
        .unwrap();
    assert_eq!(dx.font_char_info(&wide, "z").unwrap().next_char_x, 9);
}

#[test]
fn 代替フォントの種類と縁を使う() {
    let _lock = common::lock();
    let dx = init();
    let data = |bit_depth: u8, level: u8| DataFont {
        bit_depth,
        add_height: 0,
        chars: vec![DataChar {
            levels: vec![level],
            ..dots('b', [4, 4, 9], &["#"])
        }],
        ..Default::default()
    };
    let main = load(&dx, &small_font());
    let plain = load(&dx, &data(2, 255));
    let options = FontDataOptions {
        edge_size: 1,
        ..Default::default()
    };
    let edged = dx
        .load_font_data_from_mem_to_handle(&data(0, 1).build(), &options)
        .unwrap();
    let colors = (color(BODY), color(GREEN));
    let text = "b";
    for (substitution, has_edge) in [(&plain, false), (&edged, true)] {
        dx.add_substitution_font_to_handle(&main, substitution, 0, 0)
            .unwrap();
        let mut expected = Canvas::new();
        let shift = i32::from(has_edge);
        if has_edge {
            expected.dots((24, 24), &["###", "###", "###"], GREEN);
        }
        expected.put(24 + shift, 24 + shift, BODY);
        let actual = draw(&dx, || {
            dx.draw_string_to_handle(20, 20, text, colors, &main)
        });
        expected.check(&actual, "そのまま");
        // 自由変形では縁と本体を分けて描く。縁のないフォントの代替フォントでも、縁を描く。
        let size = 5 + shift * 2;
        let corners = [
            (20, 20),
            (20 + size, 20),
            (20 + size, 20 + size),
            (20, 20 + size),
        ];
        let actual = draw(&dx, || {
            dx.draw_modi_string_to_handle(corners, text, colors, &main, false)
        });
        expected.check(&actual, "自由変形");
        dx.sub_substitution_font_to_handle(&main, substitution)
            .unwrap();
    }
}

#[test]
fn 代替フォントの濃さとアルファの種類を使う() {
    let _lock = common::lock();
    let dx = init();
    let data = |ch, bit_depth: u8, level: u8| DataFont {
        bit_depth,
        add_height: 0,
        chars: vec![DataChar {
            levels: vec![level],
            ..dots(ch, [4, 4, 9], &["#"])
        }],
        ..Default::default()
    };
    // 元のフォントとは、種類も、乗算済みアルファの使用も違うものにする。
    for premul_alpha in [false, true] {
        let load = |font: DataFont, premul_alpha| {
            let options = FontDataOptions {
                premul_alpha,
                ..Default::default()
            };
            dx.load_font_data_from_mem_to_handle(&font.build(), &options)
                .unwrap()
        };
        let main = load(data('a', 0, 1), !premul_alpha);
        // 濃さ51は、アルファが0.2になる。
        let substitution = load(data('b', 2, 51), premul_alpha);
        dx.add_substitution_font_to_handle(&main, &substitution, 0, 0)
            .unwrap();
        // 乗算済みでない滑らかな文字は、ブレンドの方法を設定しなくても混ぜて描かれる。
        if premul_alpha {
            dx.set_draw_blend_mode(BlendMode::PmaAlpha, 255);
        }
        let actual = draw(&dx, || {
            dx.draw_string_to_handle(20, 20, "b", color([140, 40, 100, 255]), &main)
        });
        let mut expected = Canvas::new();
        // 背景の(40, 90, 200)との差の0.2倍だけ、文字の色に近づく。描画先のアルファは、乗算済みでなければ、
        // 色と同じ式で混ぜる(51 × 0.2 + 255 × 0.8)。
        let alpha = if premul_alpha { 255 } else { 214 };
        expected.put(24, 24, [40 + 20, 90 - 10, 200 - 20, alpha]);
        expected.check(
            &actual,
            if premul_alpha {
                "乗算済み"
            } else {
                "通常"
            },
        );
    }
}

#[test]
fn gdiのフォントに代替フォントを使う() {
    let _lock = common::lock();
    let dx = init();
    assert!(check_font_name("Arial", None).unwrap());
    let arial = dx
        .create_font_to_handle(&FontOptions {
            name: Some("Arial".into()),
            size: 20,
            char_set: Some(CharSet::WesternEuropean),
            ..Default::default()
        })
        .unwrap();
    let info = |font: &Font, text: &str| dx.font_char_info(font, text).unwrap();
    // Arialにない文字は、記号になる。先に使っても、結果は変わらない。
    let (hiragana, kanji, letter) = (info(&arial, "あ"), info(&arial, "𠮷"), info(&arial, "A"));
    assert!(hiragana.size_x > 0);
    let mut data = single('あ', [0, 0, 101], &["#"], 0);
    for (ch, advance) in [('A', 102), ('𠮷', 103), ('\u{3000}', 104), (' ', 105)] {
        data.chars.push(dots(ch, [0, 0, advance], &["#"]));
    }
    let substitution = load(&dx, &data);
    dx.add_substitution_font_to_handle(&arial, &substitution, 0, 0)
        .unwrap();
    assert_eq!(info(&arial, "あ").next_char_x, 101);
    assert_eq!(info(&arial, "𠮷").next_char_x, 103);
    assert_eq!(info(&arial, "あ\u{e0100}").next_char_x, 101);
    // 全角の空白も、Arialにはない。
    assert_eq!(info(&arial, "\u{3000}").next_char_x, 104);
    // 1回目は調べ、2回目は覚えた結果を使う。
    for _ in 0..2 {
        assert_eq!(info(&arial, "A"), letter);
    }
    assert_ne!(info(&arial, " ").next_char_x, 105);
    // どちらにもなければ、元の記号になる。
    assert_eq!(info(&arial, "い"), hiragana);
    dx.sub_substitution_font_to_handle(&arial, &substitution)
        .unwrap();
    assert_eq!(info(&arial, "あ"), hiragana);
    assert_eq!(info(&arial, "𠮷"), kanji);

    // ファイルのフォントの代わりに、GDIのフォントを使う。
    let font = load(&dx, &single('a', [0, 0, 1], &["#"], 0));
    dx.add_substitution_font_to_handle(&font, &arial, 3, 5)
        .unwrap();
    assert_eq!(info(&font, "A").next_char_x, letter.next_char_x);
    assert_eq!(info(&font, "A").draw_x, letter.draw_x + 3);
    // 記号にも、ずらす距離を使う。
    assert_eq!(info(&font, "い").draw_x, hiragana.draw_x + 3);
    assert_eq!(info(&font, "い").draw_y, hiragana.draw_y + 5);
    // 記号は、最初のGDIのフォントのものになる。
    let large = dx
        .create_font_to_handle(&FontOptions {
            name: Some("Arial".into()),
            size: 60,
            ..Default::default()
        })
        .unwrap();
    assert_ne!(info(&large, "い").size_y, hiragana.size_y);
    dx.add_substitution_font_to_handle(&font, &large, 0, 0)
        .unwrap();
    assert_eq!(info(&font, "い").size_y, hiragana.size_y);
    assert_eq!(info(&font, "い").next_char_x, hiragana.next_char_x);
    // 後の代替フォントにあれば、記号より優先する。
    dx.add_substitution_font_to_handle(&font, &substitution, 0, 0)
        .unwrap();
    assert_eq!(info(&font, "あ").next_char_x, 101);
    assert_eq!(info(&font, "a").next_char_x, 1);
}

#[test]
fn 画像でできたフォントに代替フォントを使う() {
    let _lock = common::lock();
    let dx = init();
    let font = dx
        .create_font_to_handle(&FontOptions {
            name: Some("Fixedsys".into()),
            char_set: Some(CharSet::WesternEuropean),
            ..Default::default()
        })
        .unwrap();
    let letter = dx.font_char_info(&font, "A").unwrap();
    let mut data = single('あ', [0, 0, 101], &["#"], 0);
    data.chars.push(dots('A', [0, 0, 102], &["#"]));
    dx.add_substitution_font_to_handle(&font, &load(&dx, &data), 0, 0)
        .unwrap();
    assert_eq!(dx.font_char_info(&font, "あ").unwrap().next_char_x, 101);
    assert_eq!(dx.font_char_info(&font, "A").unwrap(), letter);
}

// ---- 外部のフォント ----

/// `name`のフォントの`A`の字形が、大きさ1000で幅が`width`の長方形か。
fn uses_wide_font(dx: &Dx, name: &str, width: u32) -> bool {
    let font = dx
        .create_font_to_handle(&FontOptions {
            name: Some(name.into()),
            size: 100,
            // 太くすると、字形の幅が変わる。
            thickness: 4,
            adjust_size: false,
            ..Default::default()
        })
        .unwrap();
    // 名前のフォントがなければ、別のフォントで代用される。
    dx.font_name_to_handle(&font).unwrap() == name
        && dx.font_char_info(&font, "A").unwrap().size_x == width / 10
}

#[test]
fn フォントのファイルを登録して解除する() {
    let _lock = common::lock();
    let dx = init();
    let dir = TempDir::new();
    let path = dir.0.join("外部のフォント.ttf");
    let (first, second) = ("Dxrust File", "Dxrust Memory");
    fs::write(&path, wide_font_file(first, (600, 700))).unwrap();
    assert!(!uses_wide_font(&dx, first, 600));

    let file = dx.add_font_file(&path).unwrap();
    assert!(uses_wide_font(&dx, first, 600));
    // 登録した後は、元のファイルを使わない。
    fs::remove_file(&path).unwrap();
    let memory = {
        let mut data = wide_font_file(second, (500, 700));
        let memory = dx.add_font_file_from_mem(&data).unwrap();
        data.fill(0);
        memory
    };
    assert!(uses_wide_font(&dx, first, 600));
    assert!(uses_wide_font(&dx, second, 500));

    // それぞれの値を破棄すると、そのフォントだけが使えなくなる。
    drop(file);
    assert!(!uses_wide_font(&dx, first, 600));
    assert!(uses_wide_font(&dx, second, 500));
    drop(memory);
    assert!(!uses_wide_font(&dx, second, 500));
}

#[test]
fn 登録できないフォントのファイル() {
    let _lock = common::lock();
    let dx = init();
    let dir = TempDir::new();
    let missing = dx.add_font_file(dir.0.join("ない.ttf"));
    assert!(matches!(missing, Err(Error::Core(CoreError::File(_)))));
    assert!(is_invalid_argument(dx.add_font_file_from_mem(&[]), "data"));
    let path = dir.0.join("空.ttf");
    fs::write(&path, []).unwrap();
    assert!(is_invalid_argument(dx.add_font_file(&path), "data"));
    for data in [&b"font"[..], &[0; 1000]] {
        let result = dx.add_font_file_from_mem(data);
        assert!(
            matches!(result, Err(Error::Font(FontError::Os(_)))),
            "{result:?}"
        );
    }
}
