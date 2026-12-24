//! 画面へのログ出力の試験。
//!
//! 期待する画面は、`draw_string.rs`で確かめた関数で、決まった位置に文字列を描いて作る。

mod common;

use common::{
    font::WideFont,
    graph::{Rgba, alpha_graph, clear, color, screen},
};
use dxrust::{
    BlendMode,
    CharSet,
    CmpType,
    ColorU8,
    CoreError,
    DrawScreen,
    Dx,
    Error,
    Font,
    FontDrawType,
    FontOptions,
    FontType,
    GraphicsError,
    ImageError,
    Matrix,
    Rect,
    StringColor,
    SwapEffect,
    Vector,
    check_font_name,
    testing::{self, Image},
};

const BACKGROUND: Rgba = [40, 90, 200, 255];

fn init() -> Dx {
    common::builder().init().unwrap()
}

/// 縁を含む半角の文字の幅が12の、大きさが20のフォント。
fn user_font(dx: &Dx) -> Font {
    const NAME: &str = "MS Gothic";
    assert!(check_font_name(NAME, None).unwrap(), "{NAME}がない");
    let font = dx
        .create_font_to_handle(&FontOptions {
            name: Some(NAME.into()),
            size: 20,
            thickness: 4,
            font_type: FontType::Normal,
            edge_size: 1,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(dx.font_char_info(&font, "a").unwrap().next_char_x, 12);
    font
}

fn white() -> StringColor {
    ColorU8::new(255, 255, 255, 255).into()
}

/// 背景だけの画面を表示した後の、裏画面。
fn flip(dx: &Dx) -> Image {
    clear(dx, BACKGROUND);
    dx.screen_flip().unwrap();
    screen(dx)
}

/// `lines`の文字列を、位置と色を指定して描いた画面。
fn expected(dx: &Dx, font: &Font, lines: &[(i32, i32, &str, StringColor)]) -> Image {
    clear(dx, BACKGROUND);
    for (x, y, text, color) in lines {
        dx.draw_string_to_handle(*x, *y, text, *color, font)
            .unwrap();
    }
    let image = screen(dx);
    assert_eq!(
        lines.iter().any(|(_, _, text, _)| !text.trim().is_empty()),
        image.pixels.iter().any(|pixel| *pixel != BACKGROUND)
    );
    image
}

#[track_caller]
fn assert_same(actual: &Image, expected: &Image) {
    common::assert_pixels(actual, |x, y| expected.pixel(x, y));
}

fn is_invalid_argument(result: Result<(), Error>, expected: &str) -> bool {
    matches!(
        result,
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) if name == expected
    )
}

#[test]
fn 書いた文字列を表示のたびに描く() {
    let _lock = common::lock();
    let dx = init();
    let font = user_font(&dx);
    dx.set_log_font_handle(Some(&font)).unwrap();
    let nothing = expected(&dx, &font, &[]);
    assert!(!dx.log_draw_flag());
    assert_same(&flip(&dx), &nothing);

    dx.printf_dx(format_args!("x = {:02}", 5)).unwrap();
    assert!(dx.log_draw_flag());
    // 表示するまでは描かない。
    assert_same(&screen(&dx), &nothing);
    let image = expected(&dx, &font, &[(0, 0, "x = 05", white())]);
    for _ in 0..2 {
        assert_same(&flip(&dx), &image);
    }

    // 続きに書く。`puts_dx`は、最後に次の行に進む。
    dx.puts_dx(", y").unwrap();
    dx.puts_dx(String::from("二行目")).unwrap();
    dx.printf_dx("3\n\n5").unwrap();
    let lines = [
        (0, 0, "x = 05, y", white()),
        (0, 20, "二行目", white()),
        (0, 40, "3", white()),
        (0, 80, "5", white()),
    ];
    let image = expected(&dx, &font, &lines);
    assert_same(&flip(&dx), &image);

    // 描かない設定にしても、文字列は残る。
    dx.set_log_draw_out_flag(false);
    assert!(!dx.log_draw_flag());
    assert_same(&flip(&dx), &nothing);
    dx.set_log_draw_out_flag(true);
    assert_same(&flip(&dx), &image);

    dx.cls_dx();
    assert!(!dx.log_draw_flag());
    assert_same(&flip(&dx), &nothing);
    dx.set_log_draw_out_flag(true);
    assert_same(&flip(&dx), &nothing);
    dx.printf_dx("new").unwrap();
    let image = expected(&dx, &font, &[(0, 0, "new", white())]);
    assert_same(&flip(&dx), &image);
}

#[test]
fn 表示する画像に文字列が含まれる() {
    let _lock = common::lock();
    let dx = common::builder()
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    dx.printf_dx("Log").unwrap();
    // バッファは2枚あるため、2回表示すると、どちらを読んでも同じになる。
    flip(&dx);
    let image = flip(&dx);
    let shown = testing::presentation(&dx).unwrap().image;
    let rgb = |[r, g, b, _]: Rgba| [r, g, b];
    for y in 0..image.height {
        for x in 0..image.width {
            assert_eq!(rgb(shown.pixel(x, y)), rgb(image.pixel(x, y)), "({x}, {y})");
        }
    }
}

#[test]
fn 色は後から書く文字列だけに使う() {
    let _lock = common::lock();
    let dx = init();
    let font = user_font(&dx);
    dx.set_log_font_handle(Some(&font)).unwrap();
    let red: StringColor = (color([255, 0, 0, 255]), color([0, 255, 0, 255])).into();
    let blue: StringColor = color([0, 0, 255, 255]).into();
    dx.printf_dx("ab").unwrap();
    dx.set_print_color_dx(red);
    dx.printf_dx("cd\ne").unwrap();
    dx.set_print_color_dx(blue);
    dx.printf_dx("fg").unwrap();
    let image = expected(
        &dx,
        &font,
        &[
            (0, 0, "ab", white()),
            (24, 0, "cd", red),
            (0, 20, "e", red),
            (12, 20, "fg", blue),
        ],
    );
    assert_same(&flip(&dx), &image);
}

#[test]
fn 範囲で折り返して古い行を消す() {
    let _lock = common::lock();
    let dx = init();
    let font = user_font(&dx);
    dx.set_log_font_handle(Some(&font)).unwrap();
    // 半角5文字と、3行が入る。
    dx.set_log_draw_area(Some(Rect::new(30, 50, 91, 119)))
        .unwrap();
    dx.printf_dx("abcdefg\nhi\njk").unwrap();
    let image = expected(
        &dx,
        &font,
        &[
            (30, 50, "fg", white()),
            (30, 70, "hi", white()),
            (30, 90, "jk", white()),
        ],
    );
    assert_same(&flip(&dx), &image);
    // 後から範囲を狭めると、最後の行から、入る数だけを描く。
    dx.set_log_draw_area(Some(Rect::new(5, 6, 10, 46))).unwrap();
    let image = expected(&dx, &font, &[(5, 6, "hi", white()), (5, 26, "jk", white())]);
    assert_same(&flip(&dx), &image);
    // 1行も入らなくても、最後の行を描く。
    dx.set_log_draw_area(Some(Rect::new(5, 6, 10, 7))).unwrap();
    let image = expected(&dx, &font, &[(5, 6, "jk", white())]);
    assert_same(&flip(&dx), &image);

    // 既定では画面の全体で、320×240の画面に、半角26文字と12行が入る。
    dx.cls_dx();
    dx.set_log_draw_area(None).unwrap();
    let line = "01234567890123456789012345";
    dx.printf_dx(format_args!("消える行\n{line}@")).unwrap();
    for _ in 0..10 {
        dx.printf_dx("\n|").unwrap();
    }
    let mut lines = vec![(0, 0, line, white()), (0, 20, "@", white())];
    lines.extend((2..12).map(|i| (0, i * 20, "|", white())));
    let image = expected(&dx, &font, &lines);
    assert_same(&flip(&dx), &image);

    for area in [
        Rect::new(0, 0, 0, 10),
        Rect::new(0, 0, 10, 0),
        Rect::new(9, 9, 5, 20),
    ] {
        assert!(is_invalid_argument(
            dx.set_log_draw_area(Some(area)),
            "area"
        ));
    }
    assert_same(&flip(&dx), &image);
    // 極端な範囲でも、失敗にしない。
    dx.set_log_draw_area(Some(Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX)))
        .unwrap();
    dx.printf_dx("abc").unwrap();
    dx.screen_flip().unwrap();
}

#[test]
fn 覚えておく行は80行まで() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(320, 480).init().unwrap();
    // 画面には120行が入る。
    dx.set_log_font_size(4).unwrap();
    dx.printf_dx("■").unwrap();
    for _ in 0..79 {
        dx.printf_dx("\n").unwrap();
    }
    let is_drawn = |image: Image| image.pixels.iter().any(|pixel| *pixel != BACKGROUND);
    assert!(is_drawn(flip(&dx)));
    dx.printf_dx("\n").unwrap();
    assert!(!is_drawn(flip(&dx)));
}

#[test]
fn 文字列を描けなくても画面を表示する() {
    const NAME: &str = "Dxrust Log Test";
    let _lock = common::lock();
    let _font = WideFont::new(NAME, (6000, 20));
    let dx = common::builder()
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    // 字形の幅が24576画素で、テクスチャの大きさの上限を超える。
    let font = dx
        .create_font_to_handle(&FontOptions {
            name: Some(NAME.into()),
            char_set: Some(CharSet::WesternEuropean),
            size: 4096,
            thickness: 4,
            ..Default::default()
        })
        .unwrap();
    let is_invalid_size = |result| {
        matches!(
            result,
            Err(Error::Core(CoreError::Image(
                ImageError::InvalidSize { .. }
            )))
        )
    };
    assert!(is_invalid_size(dx.draw_string_to_handle(
        0,
        0,
        "A",
        white(),
        &font
    )));
    dx.set_log_font_handle(Some(&font)).unwrap();
    dx.printf_dx("A").unwrap();
    clear(&dx, BACKGROUND);
    let target = dx.make_screen(8, 8, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    for _ in 0..2 {
        assert!(is_invalid_size(dx.screen_flip()));
    }
    let shown = testing::presentation(&dx).unwrap().image;
    assert_eq!(shown.pixel(5, 5)[..3], BACKGROUND[..3]);
    // 描画先は、画像のままになる。
    let graph = alpha_graph(&dx, 1, &[[1, 2, 3, 255]]);
    dx.draw_graph(5, 5, &graph, false).unwrap();
    let image = testing::read_back_graph(&dx, &target, 0).unwrap();
    assert_eq!(image.pixel(5, 5), [1, 2, 3, 255]);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_eq!(screen(&dx).pixel(5, 5), BACKGROUND);
}

#[test]
fn 専用のフォントの大きさを変える() {
    let _lock = common::lock();
    let dx = init();
    let own_font = |size: u32| {
        dx.create_font_to_handle(&FontOptions {
            size,
            thickness: 4,
            edge_size: 1,
            ..Default::default()
        })
        .unwrap()
    };
    dx.printf_dx("Ag\nあ").unwrap();
    for size in [16, 30, 16] {
        if size != 16 {
            assert!(is_invalid_argument(dx.set_log_font_size(0), "size"));
        }
        dx.set_log_font_size(size).unwrap();
        let line = size as i32;
        let lines = [(0, 0, "Ag", white()), (0, line, "あ", white())];
        let image = expected(&dx, &own_font(size), &lines);
        assert_same(&flip(&dx), &image);
    }

    // 設定したフォントを優先し、外すと専用のフォントに戻る。
    let font = user_font(&dx);
    dx.set_log_font_handle(Some(&font)).unwrap();
    dx.set_log_font_size(24).unwrap();
    let image = expected(&dx, &font, &[(0, 0, "Ag", white()), (0, 20, "あ", white())]);
    // 設定した後は、元のハンドルを手放してもよい。
    drop(font);
    assert_same(&flip(&dx), &image);
    dx.set_log_font_handle(None).unwrap();
    let lines = [(0, 0, "Ag", white()), (0, 24, "あ", white())];
    let image = expected(&dx, &own_font(24), &lines);
    assert_same(&flip(&dx), &image);
}

#[test]
fn 描画の設定によらず裏画面に描く() {
    let _lock = common::lock();
    let dx = init();
    let font = user_font(&dx);
    dx.set_log_font_handle(Some(&font)).unwrap();
    let image = expected(&dx, &font, &[(0, 0, "Log", white())]);
    dx.printf_dx("Log").unwrap();

    clear(&dx, BACKGROUND);
    let target = dx.make_screen(64, 64, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    dx.clear_draw_screen().unwrap();
    // まだ描いていない描画は、画像に入る。
    let graph = alpha_graph(&dx, 1, &[[1, 2, 3, 255]]);
    dx.draw_graph(60, 61, &graph, false).unwrap();
    dx.set_draw_blend_mode(BlendMode::Add, 30);
    dx.set_draw_bright(10, 20, 30);
    dx.set_draw_add_color(9, 9, 9);
    dx.set_draw_area(Rect::new(0, 0, 3, 3));
    dx.set_draw_alpha_test(Some((CmpType::Never, 0)));
    dx.set_transform_to_2d(Matrix::translation(Vector::new(50.0, 50.0, 0.0)))
        .unwrap();
    dx.set_font_only_draw_type(FontDrawType::EdgeOnly);
    dx.set_use_z_buffer_flag(true);
    dx.set_z_buffer_cmp_type(CmpType::Never);
    dx.screen_flip().unwrap();
    // 描画先と設定は、元のままになる。
    assert_eq!(dx.draw_blend_mode(), (BlendMode::Add, 30));
    let pixels = testing::read_back_graph(&dx, &target, 0).unwrap();
    common::assert_pixels(&pixels, |x, y| match (x, y) {
        (60, 61) => [1, 2, 3, 255],
        _ => BACKGROUND,
    });
    dx.clear_draw_screen().unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_same(&screen(&dx), &image);
}

#[test]
fn 描けないときはエラーを返す() {
    let _lock = common::lock();
    let first = init();
    let other = first.default_font_handle().unwrap();
    first.end().unwrap();

    let dx = init();
    assert_eq!(
        dx.set_log_font_handle(Some(&other)),
        Err(Error::HandleOwnerMismatch)
    );
    struct Broken;
    impl std::fmt::Display for Broken {
        fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            Err(std::fmt::Error)
        }
    }
    assert!(is_invalid_argument(dx.printf_dx(Broken), "text"));
    assert!(is_invalid_argument(dx.puts_dx(Broken), "text"));
    // フォントを設定したまま終了できる。
    let font = user_font(&dx);
    dx.set_log_font_handle(Some(&font)).unwrap();
    dx.printf_dx("a").unwrap();
    dx.end().unwrap();
    drop(font);

    // 描画を使わない設定でも、文字列は書ける。表示は失敗する。
    let dx = common::builder().not_draw(true).init().unwrap();
    dx.printf_dx("a").unwrap();
    assert_eq!(
        dx.screen_flip(),
        Err(Error::Graphics(GraphicsError::Disabled))
    );
}
