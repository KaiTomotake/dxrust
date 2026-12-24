//! 2D描画の形を、Zバッファに書き込む試験。

#![cfg(windows)]

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};

use common::graph::{Rgba, alpha_graph, clear, opaque_graph, screen};
use dxrust::{
    BlendGraph,
    BlendGraphType,
    BlendMode,
    CmpType,
    DrawScreen,
    Dx,
    Error,
    GraphOptions,
    Rect,
    ScreenOptions,
    ShapeStyle,
    WriteZMode,
    get_color,
    testing::{read_back_graph, read_back_z_buffer},
};

const WIDTH: u32 = 16;
const HEIGHT: u32 = 12;
const BACK: Rgba = [10, 20, 30, 40];

fn builder() -> dxrust::DxBuilder {
    common::builder().graph_mode(WIDTH, HEIGHT)
}

fn z_values(dx: &Dx) -> Vec<u32> {
    read_back_z_buffer(dx).unwrap().unwrap()
}

/// 画素ごとに、Zバッファの値が`expected`(手前が0、奥が1)かを確かめる。
#[track_caller]
fn assert_z(dx: &Dx, reversed: bool, expected: impl Fn(u32, u32) -> f64) {
    for (i, z) in (0..).zip(z_values(dx)) {
        let (x, y) = (i % WIDTH, i / WIDTH);
        let expected = expected(x, y);
        let expected = if reversed { 1.0 - expected } else { expected };
        let difference = (f64::from(z) - expected * 65535.0).abs();
        assert!(difference <= 1.0, "画素({x}, {y}): {z}, {expected}");
    }
}

fn within(rect: Rect, x: u32, y: u32) -> bool {
    rect.contains_point((x as i32, y as i32))
}

#[test]
fn 描いた形の値だけを書き込む() {
    let _lock = common::lock();
    for reversed in [false, true] {
        let dx = builder().use_reversed_z(reversed).init().unwrap();
        // Z値をずらす設定は使わない。
        dx.set_z_bias(40);
        // 左の列が不透明、中央が最も薄い半透明、右が透明。
        let graph = alpha_graph(&dx, 3, &[[200, 0, 0, 255], [200, 0, 0, 1], [200, 0, 0, 0]]);
        clear(&dx, BACK);
        for (y, mode) in [(1, WriteZMode::Mask), (2, WriteZMode::Clear)] {
            dx.draw_to_z_buffer(mode, || dx.draw_graph(0, y, &graph, true))
                .unwrap();
            // 透過しなければ、四角形の全体に書き込む。
            dx.draw_to_z_buffer(mode, || dx.draw_graph(4, y, &graph, false))
                .unwrap();
        }
        // すでに書き込んだ値の手前か奥かによらず、上書きする。
        let white = get_color(255, 255, 255);
        let fill = |rect, mode| {
            let result = dx.draw_to_z_buffer(mode, || {
                dx.draw_box(rect, white, ShapeStyle::Fill)?;
                Ok(7)
            });
            assert_eq!(result, Ok(7));
        };
        fill(Rect::new(8, 0, 14, 4), WriteZMode::Mask);
        fill(Rect::new(10, 1, 12, 3), WriteZMode::Clear);
        fill(Rect::new(11, 2, 12, 3), WriteZMode::Mask);
        assert_z(&dx, reversed, |x, y| {
            let drawn = x < 2 || (4..7).contains(&x);
            match (x, y) {
                (11, 2) => 0.0,
                (10..12, 1..3) => 0.9,
                (8..14, 0..4) => 0.0,
                (_, 1) if drawn => 0.0,
                (_, 2) if drawn => 0.9,
                _ => 1.0,
            }
        });
        // 描画先は変わらない。
        common::assert_pixels(&screen(&dx), |_, _| BACK);
        dx.end().unwrap();
    }
}

#[test]
fn 書き込んだ形で描く範囲を制限する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let scene = opaque_graph(
        &dx,
        WIDTH,
        &[[200, 100, 50, 255]; (WIDTH * HEIGHT) as usize],
    );
    let white = get_color(255, 255, 255);
    clear(&dx, BACK);
    let hole = Rect::new(3, 2, 9, 7);
    for (mode, rect) in [
        (
            WriteZMode::Mask,
            Rect::new(0, 0, WIDTH as i32, HEIGHT as i32),
        ),
        (WriteZMode::Clear, hole),
    ] {
        dx.draw_to_z_buffer(mode, || dx.draw_box(rect, white, ShapeStyle::Fill))
            .unwrap();
    }
    dx.set_use_z_buffer_flag(true);
    dx.draw_graph(0, 0, &scene, false).unwrap();
    common::assert_pixels(&screen(&dx), |x, y| {
        if within(hole, x, y) {
            [200, 100, 50, 255]
        } else {
            BACK
        }
    });
}

#[test]
fn 終わると設定を元に戻す() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 1, &[[200, 100, 50, 255]]);
    dx.set_draw_blend_mode(BlendMode::Add, 51);
    dx.set_draw_alpha_test(Some((CmpType::Less, 200)));
    dx.set_use_z_buffer_flag(true);
    dx.set_write_z_buffer_flag(false);
    dx.set_z_buffer_cmp_type(CmpType::NotEqual);
    dx.set_z_bias(3);
    dx.set_draw_z(0.25).unwrap();
    dx.set_use_z_buffer_3d(true);
    dx.set_draw_bright(255, 128, 255);
    let settings = || {
        (
            dx.draw_blend_mode(),
            dx.draw_alpha_test(),
            (
                dx.use_z_buffer_flag(),
                dx.write_z_buffer_flag(),
                dx.z_buffer_cmp_type(),
                dx.z_bias(),
            ),
            dx.draw_z(),
            dx.use_z_buffer_3d(),
        )
    };
    let before = settings();
    // `draw`の中で変えた設定も戻す。
    let change = || {
        dx.set_draw_blend_mode(BlendMode::Mul, 1);
        dx.set_draw_alpha_test(None);
        dx.set_use_z_buffer_flag(false);
        dx.set_z_bias(9);
        dx.set_draw_z(0.5)
    };
    dx.draw_to_z_buffer(WriteZMode::Mask, change).unwrap();
    assert_eq!(settings(), before);

    let error = dx.draw_to_z_buffer(WriteZMode::Mask, || {
        change()?;
        dx.draw_graph_f(f32::NAN, 0.0, &graph, false)
    });
    assert!(matches!(error, Err(Error::Core(_))));
    assert_eq!(settings(), before);

    let panicked = catch_unwind(AssertUnwindSafe(|| {
        dx.draw_to_z_buffer::<()>(WriteZMode::Mask, || {
            change()?;
            panic!("試験のためのパニック")
        })
    }));
    assert!(panicked.is_err());
    assert_eq!(settings(), before);
    // 関係のない設定は、`draw`の中で変えた値が残る。
    dx.draw_to_z_buffer(WriteZMode::Mask, || {
        dx.set_draw_bright(1, 2, 3);
        Ok(())
    })
    .unwrap();
    assert_eq!(dx.draw_bright(), (1, 2, 3));
}

#[test]
fn 不透明度や描く範囲とブレンド画像の設定も効く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = opaque_graph(&dx, 4, &[[0, 0, 0, 255]; 16]);
    // 左の2列だけのアルファが大きい。
    let row = [[0, 0, 0, 255], [0, 0, 0, 200], [0, 0, 0, 100], [0; 4]];
    let blend = alpha_graph(&dx, 4, &[row; 4].concat());
    // 直前の不透明度が0でも書き込む。
    dx.set_draw_blend_mode(BlendMode::Alpha, 0);
    dx.set_draw_area(Rect::new(0, 3, 16, 12));
    clear(&dx, BACK);
    let border = 150;
    let wipe = BlendGraph::new(&blend, BlendGraphType::Wipe { border, range: 1 });
    dx.draw_to_z_buffer(WriteZMode::Mask, || {
        dx.draw_graph(1, 1, &graph, false)?;
        dx.draw_blend_graph(8, 5, &graph, false, &wipe)
    })
    .unwrap();
    assert_z(&dx, false, |x, y| {
        let drawn = within(Rect::new(1, 3, 5, 5), x, y) || within(Rect::new(8, 5, 10, 9), x, y);
        if drawn { 0.0 } else { 1.0 }
    });
    common::assert_pixels(&screen(&dx), |_, _| BACK);
}

#[test]
fn zバッファのない描画先には何も書き込まない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            z_buffer: None,
            alpha_channel: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    let target = dx.make_graph_with_options(5, 5, &options).unwrap();
    dx.set_draw_screen(&target).unwrap();
    clear(&dx, BACK);
    let white = get_color(255, 255, 255);
    dx.draw_to_z_buffer(WriteZMode::Mask, || {
        dx.draw_box(Rect::new(0, 0, 5, 5), white, ShapeStyle::Fill)
    })
    .unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    let image = read_back_graph(&dx, &target, 0).unwrap();
    assert!(image.pixels.iter().all(|pixel| pixel[..3] == BACK[..3]));
}

#[test]
fn 文字列は専用の関数と同じ形に書き込む() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let written = |draw: &dyn Fn() -> Result<(), Error>| {
        clear(&dx, BACK);
        draw().unwrap();
        assert!(screen(&dx).pixels.iter().all(|color| *color == BACK));
        z_values(&dx)
    };
    let untouched = written(&|| Ok(()));
    let white = get_color(255, 255, 255);
    for mode in [WriteZMode::Mask, WriteZMode::Clear] {
        let expected = written(&|| dx.draw_string_to_z_buffer(1, -2, "A", mode));
        assert_ne!(expected, untouched);
        let actual = written(&|| dx.draw_to_z_buffer(mode, || dx.draw_string(1, -2, "A", white)));
        assert_eq!(actual, expected);
    }
}
