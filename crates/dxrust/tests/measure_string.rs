//! 文字列の計測の試験。
//!
//! 文字の幅と、行間を設定していないときの行間には、`font.rs`の試験で確かめた関数の結果を使う。
//! 文字列の大きさと位置は、原典の`FontCacheStringDrawToHandleST`の式から、試験の中で計算する。

mod common;

use std::{cell::Cell, fmt};

use common::graph::{Rgba, clear, color, screen};
use dxrust::{
    BaseImage,
    CharSet,
    ColorData,
    CoreError,
    DrawCharInfo,
    DrawStringSize,
    Dx,
    Error,
    Font,
    FontOptions,
    FontType,
    check_font_name,
    testing::Image,
    windows::Win32::Graphics::Gdi::{
        ANSI_CHARSET,
        CreateCompatibleDC,
        CreateFontIndirectW,
        DeleteDC,
        DeleteObject,
        FIXED_PITCH,
        GetKerningPairsW,
        GetTextMetricsW,
        KERNINGPAIR,
        LOGFONTW,
        NONANTIALIASED_QUALITY,
        SelectObject,
        TEXTMETRICW,
    },
};

/// 試験に使うフォント。GitHubの`windows-latest`にあるもの。
const ARIAL: &str = "Arial";
const GOTHIC: &str = "MS Gothic";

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

/// 文字の組ごとの調整があるフォント。`gdi_arial`と同じく、大きさを補正しない。
fn arial(dx: &Dx) -> Font {
    dx.create_font_to_handle(&FontOptions {
        char_set: Some(CharSet::WesternEuropean),
        adjust_size: false,
        ..options(ARIAL, 40)
    })
    .unwrap()
}

fn gothic(dx: &Dx) -> Font {
    dx.create_font_to_handle(&options(GOTHIC, 20)).unwrap()
}

/// `text`の最初の文字の、字間を含まない幅。
fn advance(dx: &Dx, font: &Font, text: &str) -> i32 {
    dx.font_char_info(font, text).unwrap().next_char_x
}

fn is_invalid_argument(result: Result<impl Sized, Error>, expected: &str) -> bool {
    matches!(
        result,
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) if name == expected
    )
}

/// GDIから直接得た、`arial`のフォントの、文字の高さと、文字の組ごとの調整。
fn gdi_arial() -> (i32, Vec<(char, char, i32)>) {
    let mut font = LOGFONTW {
        lfHeight: 40,
        lfWeight: 600,
        lfCharSet: ANSI_CHARSET,
        lfQuality: NONANTIALIASED_QUALITY,
        lfPitchAndFamily: FIXED_PITCH.0,
        ..Default::default()
    };
    for (dest, unit) in font.lfFaceName.iter_mut().zip(ARIAL.encode_utf16()) {
        *dest = unit;
    }
    let mut metrics = TEXTMETRICW::default();
    // SAFETY: `font`は有効で、`metrics`と`pairs`は書き込み可能である。作ったものは、1回だけ解放する。
    let pairs = unsafe {
        let dc = CreateCompatibleDC(None);
        let font = CreateFontIndirectW(&font);
        assert!(!dc.is_invalid() && !font.is_invalid());
        SelectObject(dc, font.into());
        assert!(GetTextMetricsW(dc, &mut metrics).as_bool());
        let num = GetKerningPairsW(dc, None);
        let mut pairs = vec![KERNINGPAIR::default(); num as usize];
        assert_eq!(GetKerningPairsW(dc, Some(&mut pairs)), num);
        assert!(DeleteDC(dc).as_bool());
        assert!(DeleteObject(font.into()).as_bool());
        pairs
    };
    let char = |unit: u16| char::from_u32(unit.into());
    let pairs = pairs
        .into_iter()
        .filter_map(|pair| Some((char(pair.wFirst)?, char(pair.wSecond)?, pair.iKernAmount)))
        .collect();
    (metrics.tmHeight, pairs)
}

fn kerning(pairs: &[(char, char, i32)], first: char, second: char) -> i32 {
    pairs
        .iter()
        .find(|pair| (pair.0, pair.1) == (first, second))
        .map_or(0, |pair| pair.2)
}

/// 期待する1文字の情報。位置と大きさは、XとYの順。
fn info(ch: char, byte_index: usize, position: [i32; 2], size: [i32; 2]) -> DrawCharInfo {
    DrawCharInfo {
        ch,
        variation: None,
        byte_index,
        draw_x: position[0] as f32,
        draw_y: position[1] as f32,
        size_x: size[0] as f32,
        size_y: size[1] as f32,
    }
}

fn size(size_x: i32, size_y: i32, line_count: usize) -> DrawStringSize {
    DrawStringSize {
        size_x,
        size_y,
        line_count,
    }
}

#[test]
fn 複数の行を計測する() {
    let _lock = common::lock();
    let dx = init();
    let (gdi_height, pairs) = gdi_arial();
    let font = dx
        .create_font_to_handle(&FontOptions {
            edge_size: 2,
            char_set: Some(CharSet::WesternEuropean),
            adjust_size: false,
            ..options(ARIAL, 40)
        })
        .unwrap();
    // 1画素の余裕と縁を加え、偶数に切り上げる。
    let height = (gdi_height + 1 + 4 + 1) / 2 * 2;
    let width = |ch: char| advance(&dx, &font, ch.encode_utf8(&mut [0; 4]));
    let [a, v, i, space] = ['A', 'V', 'i', ' '].map(width);
    assert!(a != i && i != 0 && space != 0);
    let av = kerning(&pairs, 'A', 'V');
    assert!(av < 0, "調整のある組で試験する");

    let text = "AV\ni i\n";
    for (space_width, line_space) in [(0, None), (3, None), (5, Some(70)), (0, Some(10))] {
        dx.set_font_space_to_handle(&font, space_width).unwrap();
        if let Some(pixel) = line_space {
            dx.set_font_line_space_to_handle(&font, pixel).unwrap();
        }
        let line = line_space.unwrap_or(height);
        let [a, v, i, space] = [a, v, i, space].map(|width| width + space_width);
        let length = (a + av + v).max(i + space + i);

        assert_eq!(dx.draw_string_width_to_handle(text, &font), Ok(length));
        assert_eq!(
            dx.draw_string_size_to_handle(text, &font, false),
            Ok(size(length, line * 2 + height, 3))
        );
        assert_eq!(
            dx.draw_string_size_to_handle(text, &font, true),
            Ok(size(line * 2 + height, length, 3))
        );
        // 文字の並ぶ向きと、行の並ぶ向きの、位置と大きさ。
        let chars = [
            ('A', 0, [0, 0], [a, line]),
            ('V', 1, [a + av, 0], [v, line]),
            ('\n', 2, [a + av + v, 0], [0, line]),
            ('i', 3, [0, line], [i, line]),
            (' ', 4, [i, line], [space, line]),
            ('i', 5, [i + space, line], [i, line]),
            ('\n', 6, [i + space + i, line], [0, line]),
        ];
        let expected = chars.map(|(ch, index, position, size)| info(ch, index, position, size));
        assert_eq!(
            dx.draw_string_char_info_to_handle(text, &font, false)
                .unwrap(),
            expected
        );
        let expected = chars
            .map(|(ch, index, [x, y], [width, height])| info(ch, index, [-y, x], [height, width]));
        assert_eq!(
            dx.draw_string_char_info_to_handle(text, &font, true)
                .unwrap(),
            expected
        );
    }
}

#[test]
fn 空の文字列と改行だけの文字列() {
    let _lock = common::lock();
    let dx = init();
    let font = gothic(&dx);
    let line = dx.font_line_space_to_handle(&font).unwrap();
    for vertical in [false, true] {
        let measure = |text| {
            let size = dx.draw_string_size_to_handle(text, &font, vertical);
            let infos = dx.draw_string_char_info_to_handle(text, &font, vertical);
            (size.unwrap(), infos.unwrap())
        };
        let turn = |[x, y]: [i32; 2]| if vertical { [y, x] } else { [x, y] };
        let expected_size = |lines| {
            let [x, y] = turn([0, line * lines]);
            size(x, y, lines as usize)
        };
        assert_eq!(measure(""), (size(0, 0, 0), vec![]));
        let first = info('\n', 0, [0, 0], turn([0, line]));
        assert_eq!(measure("\n"), (expected_size(2), vec![first]));
        let line_position = if vertical { [-line, 0] } else { [0, line] };
        let second = info('\n', 1, line_position, turn([0, line]));
        assert_eq!(measure("\n\n"), (expected_size(3), vec![first, second]));
    }
    assert_eq!(dx.draw_string_width_to_handle("", &font), Ok(0));
    assert_eq!(dx.draw_string_width_to_handle("\n", &font), Ok(0));
    assert_eq!(dx.draw_extend_string_width_to_handle(3.0, "", &font), Ok(0));
}

#[test]
fn 改行を無視する() {
    let _lock = common::lock();
    let dx = init();
    let font = gothic(&dx);
    let (a, b) = (advance(&dx, &font, "あ"), advance(&dx, &font, "b"));
    assert_ne!(a, b);
    let line = dx.font_line_space_to_handle(&font).unwrap();
    dx.set_font_ignore_lf_flag(true);
    let text = "\nあ\n\nb\n";
    assert_eq!(dx.draw_string_width_to_handle(text, &font), Ok(a + b));
    assert_eq!(
        dx.draw_string_size_to_handle(text, &font, false),
        Ok(size(a + b, line, 1))
    );
    assert_eq!(
        dx.draw_string_char_info_to_handle(text, &font, false)
            .unwrap(),
        [
            info('あ', 1, [0, 0], [a, line]),
            info('b', 6, [a, 0], [b, line])
        ]
    );
    // 改行しかなくても、空の文字列ではない。
    assert_eq!(
        dx.draw_string_size_to_handle("\n", &font, false),
        Ok(size(0, line, 1))
    );
}

#[test]
fn サロゲートペアと異体字は1文字になる() {
    let _lock = common::lock();
    let dx = init();
    let font = gothic(&dx);
    let line = dx.font_line_space_to_handle(&font).unwrap();
    // U+2000Bは、UTF-16では2つの値になる。2つ目の番号の文字は、前の文字に付かない。
    let text = "\u{2000b}葛\u{e0100}\u{e0101}b";
    let [first, second, third, last] =
        ["\u{2000b}", "葛\u{e0100}", "\u{e0101}", "b"].map(|text| advance(&dx, &font, text));
    assert!(first > 0 && second > 0 && first != last);
    let expected = [
        info('\u{2000b}', 0, [0, 0], [first, line]),
        DrawCharInfo {
            variation: Some('\u{e0100}'),
            ..info('葛', 4, [first, 0], [second, line])
        },
        info('\u{e0101}', 11, [first + second, 0], [third, line]),
        info('b', 15, [first + second + third, 0], [last, line]),
    ];
    let infos = dx
        .draw_string_char_info_to_handle(text, &font, false)
        .unwrap();
    assert_eq!(infos, expected);
    for info in infos {
        assert!(text[info.byte_index..].starts_with(info.ch));
    }
    let width = first + second + third + last;
    assert_eq!(dx.draw_string_width_to_handle(text, &font), Ok(width));
    assert_eq!(
        dx.draw_string_size_to_handle(text, &font, false),
        Ok(size(width, line, 1))
    );
}

#[test]
fn 拡大した文字列を計測する() {
    let _lock = common::lock();
    let dx = init();
    let (_, pairs) = gdi_arial();
    let av = kerning(&pairs, 'A', 'V');
    let font = arial(&dx);
    dx.set_font_space_to_handle(&font, 2).unwrap();
    let height = dx.font_line_space_to_handle(&font).unwrap();
    dx.set_font_line_space_to_handle(&font, 51).unwrap();
    let [a, v] = ["A", "V"].map(|text| advance(&dx, &font, text) + 2);
    let length = a + av + v;
    let lines = 51 + height;
    let text = "AV\nA";

    for ex_rate in [(1.75, 0.4), (0.3, 2.5), (1.0, 1.0), (0.0, 3.0)] {
        for vertical in [false, true] {
            let (along, across) = if vertical {
                (ex_rate.1, ex_rate.0)
            } else {
                ex_rate
            };
            let along_size = (f64::from(length) * along) as i32;
            let across_size = (f64::from(lines) * across) as i32;
            assert_eq!(
                dx.draw_extend_string_width_to_handle(along, text, &font),
                Ok(along_size)
            );
            let turn = |[x, y]: [f64; 2]| if vertical { [y, x] } else { [x, y] };
            let [x, y] = if vertical {
                [across_size, along_size]
            } else {
                [along_size, across_size]
            };
            assert_eq!(
                dx.draw_extend_string_size_to_handle(ex_rate, text, &font, vertical),
                Ok(size(x, y, 2))
            );
            let infos = dx
                .draw_extend_string_char_info_to_handle(ex_rate, text, &font, vertical)
                .unwrap();
            let expected = [
                ('A', 0, [0, 0], [a, 51]),
                ('V', 1, [a + av, 0], [v, 51]),
                ('\n', 2, [length, 0], [0, 51]),
                ('A', 3, [0, 51], [a, 51]),
            ];
            assert_eq!(infos.len(), expected.len());
            for (info, (ch, index, [position, line], [width, height])) in infos.iter().zip(expected)
            {
                let line = if vertical { -line } else { line };
                let [x, y] = turn([f64::from(position) * along, f64::from(line) * across]);
                let [size_x, size_y] = turn([f64::from(width) * along, f64::from(height) * across]);
                assert_eq!((info.ch, info.byte_index), (ch, index));
                assert_eq!(
                    [info.draw_x, info.draw_y, info.size_x, info.size_y],
                    [x, y, size_x, size_y].map(|value| value as f32),
                    "{ex_rate:?} {vertical} {ch:?}"
                );
            }
        }
    }
}

#[test]
fn 倍率を掛ける誤差をためない() {
    let _lock = common::lock();
    let dx = init();
    let font = gothic(&dx);
    // 1文字の間隔を1にする。0.1を10回足すと1より小さくなるが、10に0.1を掛けると1になる。
    let space = 1 - advance(&dx, &font, "b");
    dx.set_font_space_to_handle(&font, space).unwrap();
    let text = "b".repeat(10);
    assert_eq!(
        dx.draw_extend_string_width_to_handle(0.1, &text, &font),
        Ok(1)
    );
    let measured = dx.draw_extend_string_size_to_handle((0.1, 1.0), &text, &font, false);
    assert_eq!(measured.unwrap().size_x, 1);

    // `f32`では正しく表せない長さ。
    let length = (1 << 24) + 1;
    dx.set_font_space_to_handle(&font, space - 1 + length)
        .unwrap();
    assert_eq!(dx.draw_string_width_to_handle("b", &font), Ok(length));
}

#[test]
fn 異体字の番号と改行をはさんだ組の調整() {
    let _lock = common::lock();
    let dx = init();
    let (_, pairs) = gdi_arial();
    let av = kerning(&pairs, 'A', 'V');
    assert!(av < 0, "調整のある組で試験する");
    let font = arial(&dx);
    let [a, variation, v] = ["A", "A\u{e0100}", "V"].map(|text| advance(&dx, &font, text));
    // 番号は、前の文字の一部なので、次の文字との間隔を調整する。
    assert_eq!(
        dx.draw_string_width_to_handle("A\u{e0100}V", &font),
        Ok(variation + av + v)
    );
    // 順が反対だと、調整が違う組。
    let (first, second, amount) = *pairs
        .iter()
        .find(|(first, second, amount)| {
            first.is_ascii_alphabetic()
                && second.is_ascii_alphabetic()
                && kerning(&pairs, *second, *first) != *amount
        })
        .unwrap();
    let text = format!("{first}{second}");
    let widths = advance(&dx, &font, &text) + advance(&dx, &font, &second.to_string());
    assert_eq!(
        dx.draw_string_width_to_handle(&text, &font),
        Ok(widths + amount),
        "{text}"
    );
    // 無視した改行も、間にある文字なので、前後の文字は調整しない。
    dx.set_font_ignore_lf_flag(true);
    assert_eq!(dx.draw_string_width_to_handle("A\nV", &font), Ok(a + v));
    assert_eq!(dx.draw_string_width_to_handle("AV", &font), Ok(a + av + v));
}

#[test]
fn 負の倍率では裏返した位置になる() {
    let _lock = common::lock();
    let dx = init();
    let font = gothic(&dx);
    let a = advance(&dx, &font, "あ");
    let line = dx.font_line_space_to_handle(&font).unwrap();
    let text = "あい\nう";
    assert_eq!(
        dx.draw_extend_string_width_to_handle(-2.0, text, &font),
        Ok(a * 4)
    );
    assert_eq!(
        dx.draw_extend_string_size_to_handle((-2.0, -3.0), text, &font, false),
        Ok(size(a * 4, line * 6, 2))
    );
    assert_eq!(
        dx.draw_extend_string_char_info_to_handle((-2.0, -3.0), text, &font, false)
            .unwrap(),
        [
            info('あ', 0, [0, 0], [-a * 2, -line * 3]),
            info('い', 3, [-a * 2, 0], [-a * 2, -line * 3]),
            info('\n', 6, [-a * 4, 0], [0, -line * 3]),
            info('う', 7, [0, -line * 3], [-a * 2, -line * 3]),
        ]
    );
    // 縦書きの2行目は、右に進む。
    assert_eq!(
        dx.draw_extend_string_size_to_handle((-2.0, -3.0), text, &font, true),
        Ok(size(line * 4, a * 6, 2))
    );
    assert_eq!(
        dx.draw_extend_string_char_info_to_handle((-2.0, -3.0), text, &font, true)
            .unwrap(),
        [
            info('あ', 0, [0, 0], [-line * 2, -a * 3]),
            info('い', 3, [0, -a * 3], [-line * 2, -a * 3]),
            info('\n', 6, [0, -a * 6], [-line * 2, 0]),
            info('う', 7, [line * 2, 0], [-line * 2, -a * 3]),
        ]
    );
}

#[test]
fn 負の字間と行間() {
    let _lock = common::lock();
    let dx = init();
    let font = gothic(&dx);
    let (wide, narrow) = (advance(&dx, &font, "あ"), advance(&dx, &font, "b"));
    let height = dx.font_line_space_to_handle(&font).unwrap();
    // 半角の文字では、次の文字の位置が前に戻る。
    let space = -(narrow + 3);
    assert!(wide + space > 0);
    dx.set_font_space_to_handle(&font, space).unwrap();
    dx.set_font_line_space_to_handle(&font, -30).unwrap();

    // 最も進んだ位置は、「あ」の後になる。最後の位置ではない。
    let text = "あbb\nb";
    assert_eq!(
        dx.draw_string_width_to_handle(text, &font),
        Ok(wide + space)
    );
    let mut image = BaseImage::new(1, 1, ColorData::ARGB8).unwrap();
    let drawn = dx.font_cache_string_draw_to_handle(
        0,
        0,
        text,
        color(TEXT),
        &mut image,
        None,
        &font,
        false,
    );
    assert_eq!(drawn.unwrap().0, (wide + space) as u32);
    // 2行目は上に進むので、1行目の下端までの長さになる。
    assert_eq!(
        dx.draw_string_size_to_handle(text, &font, false),
        Ok(size(wide + space, 30 + height, 2))
    );
    assert_eq!(
        dx.draw_string_char_info_to_handle(text, &font, false)
            .unwrap(),
        [
            info('あ', 0, [0, 0], [wide + space, -30]),
            info('b', 3, [wide + space, 0], [-3, -30]),
            info('b', 4, [wide + space - 3, 0], [-3, -30]),
            info('\n', 5, [wide + space - 6, 0], [0, -30]),
            info('b', 6, [0, -30], [-3, -30]),
        ]
    );
    // 縦書きの2行目は、右に進む。
    assert_eq!(
        dx.draw_string_size_to_handle(text, &font, true),
        Ok(size(30 + height, wide + space, 2))
    );
    assert_eq!(
        dx.draw_string_char_info_to_handle("b\nあ", &font, true)
            .unwrap(),
        [
            info('b', 0, [0, 0], [-30, -3]),
            info('\n', 1, [0, -3], [-30, 0]),
            info('あ', 2, [30, 0], [-30, wide + space]),
        ]
    );
    // どの文字でも戻るなら、始まりの位置のままになる。
    assert_eq!(dx.draw_string_width_to_handle("bb", &font), Ok(0));

    // 大きさが`i32`に収まらなければ、上限になる。
    dx.set_font_space_to_handle(&font, i32::MAX).unwrap();
    dx.set_font_line_space_to_handle(&font, i32::MIN).unwrap();
    assert_eq!(
        dx.draw_string_size_to_handle("bb\n\n", &font, false),
        Ok(size(i32::MAX, i32::MAX, 3))
    );
    assert_eq!(
        dx.draw_extend_string_width_to_handle(f64::MAX, "bb", &font),
        Ok(i32::MAX)
    );
}

const BACKGROUND: Rgba = [40, 90, 200, 255];
const TEXT: Rgba = [250, 180, 20, 255];

fn draw(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACKGROUND);
    draw().unwrap();
    screen(dx)
}

#[test]
fn 文字ごとの位置に描くと文字列と同じになる() {
    let _lock = common::lock();
    let dx = init();
    let text = "AVg\nTo b";
    let color = color(TEXT);
    for adjust_size in [false, true] {
        let font = dx
            .create_font_to_handle(&FontOptions {
                char_set: Some(CharSet::WesternEuropean),
                adjust_size,
                ..options(ARIAL, 30)
            })
            .unwrap();
        dx.set_font_line_space_to_handle(&font, 44).unwrap();
        for ex_rate in [(1.0, 1.0), (2.0, 1.0), (1.0, 2.0)] {
            for vertical in [false, true] {
                let (x, y) = if vertical { (150, 20) } else { (30, 20) };
                let draw_text = |x, y, text: &str| {
                    if vertical {
                        dx.draw_extend_v_string_to_handle(x, y, ex_rate, text, color, &font)
                    } else {
                        dx.draw_extend_string_to_handle(x, y, ex_rate, text, color, &font)
                    }
                };
                let expected = draw(&dx, || draw_text(x, y, text));
                let actual = draw(&dx, || {
                    let infos =
                        dx.draw_extend_string_char_info_to_handle(ex_rate, text, &font, vertical)?;
                    for info in infos.iter().filter(|info| info.ch != '\n') {
                        assert_eq!((info.draw_x.fract(), info.draw_y.fract()), (0.0, 0.0));
                        let position = (x + info.draw_x as i32, y + info.draw_y as i32);
                        draw_text(position.0, position.1, &info.ch.to_string())?;
                    }
                    Ok(())
                });
                let drawn = expected.pixels.iter().filter(|p| **p != BACKGROUND);
                assert!(drawn.count() > 100);
                assert!(
                    actual.pixels == expected.pixels,
                    "{adjust_size} {ex_rate:?} {vertical}"
                );
            }
        }
    }
}

#[test]
fn 大きさを補正するフォントでも1行分の高さは行間と同じ() {
    let _lock = common::lock();
    let dx = init();
    let create = |adjust_size| {
        dx.create_font_to_handle(&FontOptions {
            char_set: Some(CharSet::WesternEuropean),
            adjust_size,
            font_type: FontType::AntiAliasing4x4,
            ..options(ARIAL, 40)
        })
        .unwrap()
    };
    let (plain, adjusted) = (create(false), create(true));
    let line = dx.font_line_space_to_handle(&adjusted).unwrap();
    // 補正すると、字形は大きくなるが、増えた高さは行の外に出す。
    assert!(advance(&dx, &adjusted, "A") > advance(&dx, &plain, "A"));
    let measured = dx.draw_string_size_to_handle("A", &adjusted, false);
    let width = advance(&dx, &adjusted, "A");
    assert_eq!(measured, Ok(size(width, line, 1)));
    let infos = dx
        .draw_string_char_info_to_handle("A", &adjusted, true)
        .unwrap();
    assert_eq!(infos, [info('A', 0, [0, 0], [line, width])]);
}

#[test]
fn 文字の組ごとの調整を取得する() {
    let _lock = common::lock();
    let dx = init();
    let (_, pairs) = gdi_arial();
    let font = arial(&dx);
    let get = |first, second| dx.draw_string_kerning_pair_info_to_handle(first, second, &font);
    assert!(pairs.iter().any(|pair| pair.2 != 0));
    for (first, second, amount) in &pairs {
        assert_eq!(get(*first, *second), Ok(*amount), "{first:?} {second:?}");
    }
    // 順が反対の組は、別の組である。
    let reversed = pairs
        .iter()
        .find(|pair| kerning(&pairs, pair.1, pair.0) != pair.2)
        .unwrap();
    assert_eq!(
        get(reversed.1, reversed.0),
        Ok(kerning(&pairs, reversed.1, reversed.0))
    );
    assert_eq!(get('H', 'H'), Ok(0));
    assert_eq!(get('\u{1f600}', '\u{1f600}'), Ok(0));
    // 調整を持たないフォント。
    let gothic = gothic(&dx);
    assert_eq!(
        dx.draw_string_kerning_pair_info_to_handle('A', 'V', &gothic),
        Ok(0)
    );
}

#[test]
fn 既定のフォントで計測する() {
    let _lock = common::lock();
    let dx = init();
    // 幅も高さも違うフォントにして、どちらを使ったかを見分ける。
    let font = arial(&dx);
    dx.set_font_size(12).unwrap();
    for user_font in [None, Some(&font)] {
        dx.change_font_from_handle(user_font).unwrap();
        let used = dx.default_font_handle().unwrap();
        let text = "AV\nb";
        let ex_rate = (1.5, 2.5);
        assert_eq!(
            dx.draw_string_width(text),
            dx.draw_string_width_to_handle(text, &used)
        );
        assert_eq!(
            dx.draw_extend_string_width(1.5, text),
            dx.draw_extend_string_width_to_handle(1.5, text, &used)
        );
        for vertical in [false, true] {
            assert_eq!(
                dx.draw_string_size(text, vertical),
                dx.draw_string_size_to_handle(text, &used, vertical)
            );
            assert_eq!(
                dx.draw_extend_string_size(ex_rate, text, vertical),
                dx.draw_extend_string_size_to_handle(ex_rate, text, &used, vertical)
            );
            assert_eq!(
                dx.draw_string_char_info(text, vertical),
                dx.draw_string_char_info_to_handle(text, &used, vertical)
            );
            assert_eq!(
                dx.draw_extend_string_char_info(ex_rate, text, vertical),
                dx.draw_extend_string_char_info_to_handle(ex_rate, text, &used, vertical)
            );
        }
        assert_eq!(
            dx.draw_string_kerning_pair_info('A', 'V'),
            dx.draw_string_kerning_pair_info_to_handle('A', 'V', &used)
        );
        let a = advance(&dx, &used, "b");
        assert_eq!(dx.draw_string_width("b"), Ok(a));
    }
    assert_ne!(dx.draw_string_kerning_pair_info('A', 'V'), Ok(0));
}

/// 文字列にすると、`action`を呼んでから、`text`を書く。
struct WithAction<F> {
    action: F,
    text: &'static str,
}

impl<F: Fn()> fmt::Display for WithAction<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (self.action)();
        f.write_str(self.text)
    }
}

#[test]
fn 書式を付けた値を計測する() {
    let _lock = common::lock();
    let dx = init();
    let font = gothic(&dx);
    let width = advance(&dx, &font, "0");
    assert_eq!(
        dx.draw_string_width_to_handle(format_args!("{:05}", 42), &font),
        Ok(width * 5)
    );
    assert_eq!(dx.draw_string_width_to_handle(-123, &font), Ok(width * 4));

    // 文字列への変換の中で、別の文字列を計測し、設定を変える。
    let inner = Cell::new(None);
    let space = Cell::new(0);
    let text = WithAction {
        action: || {
            inner.set(Some(dx.draw_string_width_to_handle("00", &font).unwrap()));
            space.set(space.get() + 1);
            dx.set_font_space_to_handle(&font, space.get()).unwrap();
        },
        text: "000",
    };
    assert_eq!(
        dx.draw_string_width_to_handle(&text, &font),
        Ok(width * 3 + 3)
    );
    assert_eq!(inner.get(), Some(width * 2));
    let measured = dx.draw_string_size_to_handle(&text, &font, false).unwrap();
    assert_eq!(measured.size_x, width * 3 + 6);
    let infos = dx
        .draw_string_char_info_to_handle(&text, &font, false)
        .unwrap();
    assert_eq!(infos[2].draw_x, (width * 2 + 6) as f32);

    // 変換の中で、改行を無視する設定にする。
    dx.set_font_space_to_handle(&font, 0).unwrap();
    let text = WithAction {
        action: || dx.set_font_ignore_lf_flag(true),
        text: "0\n0",
    };
    assert_eq!(dx.draw_string_width_to_handle(&text, &font), Ok(width * 2));
    dx.set_font_ignore_lf_flag(false);
    let measured = dx.draw_string_size_to_handle(&text, &font, false).unwrap();
    assert_eq!((measured.size_x, measured.line_count), (width * 2, 1));
    dx.set_font_ignore_lf_flag(false);
    let infos = dx
        .draw_string_char_info_to_handle(&text, &font, false)
        .unwrap();
    assert_eq!(infos.len(), 2);
}

#[test]
fn 不正な値を渡す() {
    struct Failing;
    impl fmt::Display for Failing {
        fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
            Err(fmt::Error)
        }
    }

    let _lock = common::lock();
    let dx = init();
    let font = gothic(&dx);
    assert!(is_invalid_argument(
        dx.draw_string_width_to_handle(Failing, &font),
        "text"
    ));
    assert!(is_invalid_argument(
        dx.draw_string_size_to_handle(Failing, &font, false),
        "text"
    ));
    assert!(is_invalid_argument(
        dx.draw_string_char_info_to_handle(Failing, &font, false),
        "text"
    ));
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(is_invalid_argument(
            dx.draw_extend_string_width_to_handle(value, "a", &font),
            "ex_rate"
        ));
        // 空の文字列でも調べる。
        for text in ["", "a"] {
            for ex_rate in [(value, 1.0), (1.0, value)] {
                assert!(is_invalid_argument(
                    dx.draw_extend_string_size_to_handle(ex_rate, text, &font, false),
                    "ex_rate"
                ));
                assert!(is_invalid_argument(
                    dx.draw_extend_string_char_info_to_handle(ex_rate, text, &font, false),
                    "ex_rate"
                ));
            }
        }
    }
}

#[test]
fn 別のdxのフォントは使えない() {
    let _lock = common::lock();
    let dx = init();
    let font = gothic(&dx);
    dx.end().unwrap();
    let dx = init();
    let error = Error::HandleOwnerMismatch;
    for text in ["", "a"] {
        assert_eq!(
            dx.draw_string_width_to_handle(text, &font),
            Err(error.clone())
        );
        assert_eq!(
            dx.draw_extend_string_width_to_handle(2.0, text, &font),
            Err(error.clone())
        );
        assert_eq!(
            dx.draw_string_size_to_handle(text, &font, false),
            Err(error.clone())
        );
        assert_eq!(
            dx.draw_extend_string_size_to_handle((1.0, 1.0), text, &font, false),
            Err(error.clone())
        );
        assert_eq!(
            dx.draw_string_char_info_to_handle(text, &font, false),
            Err(error.clone())
        );
        assert_eq!(
            dx.draw_extend_string_char_info_to_handle((1.0, 1.0), text, &font, false),
            Err(error.clone())
        );
    }
    assert_eq!(
        dx.draw_string_kerning_pair_info_to_handle('A', 'V', &font),
        Err(error)
    );
}

#[test]
fn 描画とウィンドウを使わない設定でも計測できる() {
    let _lock = common::lock();
    let dx = common::builder()
        .not_draw(true)
        .not_win(true)
        .init()
        .unwrap();
    let font = gothic(&dx);
    let width = advance(&dx, &font, "あ");
    assert_eq!(dx.draw_string_width_to_handle("ああ", &font), Ok(width * 2));
}
