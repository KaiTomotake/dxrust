//! マスク画面とマスクの試験。
//!
//! 期待値は、原典の`DxMask.cpp`と`DxMaskD3D11.cpp`から決めた。マスクを使った描画は、マスクを使わずに描いた結果のうち、
//! マスクの値で決まる画素だけが描画先に残ることを確かめる。

#![cfg(windows)]

mod common;

use common::{
    TempDir,
    assert_pixels,
    font::WideFont,
    graph::{Rgba, alpha_graph, base_image, clear, color, opaque_graph, screen},
    model::{load, polygon, source},
    shader::{FULL_SCREEN, pixel_shader, vertex_shader},
};
use dxrust::{
    BaseImage,
    BlendGraph,
    BlendGraphType,
    BlendMode,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    ColorU8,
    CoreError,
    DrawScreen,
    Dx,
    Error,
    FontOptions,
    FontType,
    Graph,
    GraphDivision,
    GraphFilter,
    GraphOptions,
    GraphSurface,
    GraphicsError,
    ImageError,
    Mask,
    MaskChannel,
    MaskTransMode,
    Matrix,
    ModelDrawMode,
    MultiSample,
    Rect,
    RotaGraphStyle,
    ScreenOptions,
    ShapeStyle,
    Vector,
    VectorD,
    Vertex2d,
    Vertex3d,
    WriteZMode,
    get_color,
    testing::{
        Image,
        draw_with_user_shader,
        read_back_graph,
        read_back_graph_surface,
        read_back_z_buffer,
    },
};
use dxrust_model::Material;

const BACK: Rgba = [9, 80, 170, 60];
const RED: Rgba = [200, 0, 40, 255];
const GREEN: Rgba = [10, 220, 30, 255];
/// 描画画面の大きさ。
const SCREEN: (u32, u32) = (320, 240);

fn init() -> Dx {
    common::builder().init().unwrap()
}

fn image_error<T>(error: ImageError) -> Result<T, Error> {
    Err(Error::Core(CoreError::Image(error)))
}

fn graphics_error<T>(error: GraphicsError) -> Result<T, Error> {
    Err(Error::Graphics(error))
}

/// ワールド座標の1が1画素で、画面の中心が原点のカメラにする。
fn set_ortho_camera(dx: &Dx) {
    dx.set_use_lighting(false);
    dx.set_camera_position_and_target_up_vec_y(
        VectorD::new(0.0, 0.0, 0.0),
        VectorD::new(0.0, 0.0, 1.0),
    )
    .unwrap();
    dx.setup_camera_ortho(f64::from(SCREEN.1)).unwrap();
    dx.set_camera_near_far(0.0, 100.0).unwrap();
}

/// `set_ortho_camera`のときの、画面の座標に映るワールド座標。
fn ortho(x: f64, y: f64, z: f64) -> VectorD {
    VectorD::new(
        x - f64::from(SCREEN.0) / 2.0,
        f64::from(SCREEN.1) / 2.0 - y,
        z,
    )
}

#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, name: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) => {
            assert_eq!(actual, name);
        }
        result => panic!("{result:?}"),
    }
}

/// `value(x, y)`を並べたマスク。
fn mask(width: u32, height: u32, value: impl Fn(u32, u32) -> u8) -> Mask {
    let data = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| value(x, y))
        .collect();
    Mask::from_data(width, height, data).unwrap()
}

/// 縦横のどちらの向きにも繰り返しのない、0、1、128、254、255の並び。
fn pattern(x: u32, y: u32) -> u8 {
    let hash = (x * 7 + y * 13 + x * y * 3 + x * x) % 11;
    [0, 255, 0, 1, 255, 0, 128, 254, 255, 0, 255][hash as usize]
}

/// マスク画面を作り、全体を`value(x, y)`にする。
fn set_mask_screen(dx: &Dx, value: impl Fn(u32, u32) -> u8) {
    let (width, height) = dx.draw_screen_size();
    dx.create_mask_screen().unwrap();
    dx.draw_mask(0, 0, &mask(width, height, value), MaskTransMode::None)
        .unwrap();
}

/// マスク画面の、現在の描画先と重なる範囲。
fn mask_screen(dx: &Dx) -> Mask {
    let (width, height) = dx.draw_screen_size();
    dx.mask_screen_data(Rect::new(0, 0, width as i32, height as i32))
        .unwrap()
}

#[track_caller]
fn assert_mask(mask: &Mask, expected: impl Fn(u32, u32) -> u8) {
    let (width, _) = mask.size();
    for (&value, i) in mask.data().iter().zip(0..) {
        let (x, y) = (i % width, i / width);
        assert_eq!(value, expected(x, y), "({x}, {y})");
    }
}

/// `draw`で描いたものが、マスクを使わない結果のうち、`pattern`が`value`の画素だけになることを確かめる。
#[track_caller]
fn assert_masked(dx: &Dx, name: &str, draw: impl Fn()) {
    dx.delete_mask_screen().unwrap();
    clear(dx, BACK);
    draw();
    let plain = screen(dx);
    assert!(
        plain.pixels.iter().any(|&pixel| pixel != BACK),
        "{name}: 何も描いていない"
    );
    set_mask_screen(dx, pattern);
    for (reverse, visible) in [(false, 0), (true, 255)] {
        dx.set_mask_reverse_effect_flag(reverse).unwrap();
        clear(dx, BACK);
        draw();
        let masked = screen(dx);
        for y in 0..plain.height {
            for x in 0..plain.width {
                let expected = if pattern(x, y) == visible {
                    plain.pixel(x, y)
                } else {
                    BACK
                };
                assert_eq!(masked.pixel(x, y), expected, "{name} {reverse} ({x}, {y})");
            }
        }
    }
    dx.set_mask_reverse_effect_flag(false).unwrap();
}

fn fill_screen(dx: &Dx, rgba: Rgba) {
    let (width, height) = dx.draw_screen_size();
    dx.draw_box(
        Rect::new(0, 0, width as i32, height as i32),
        color(rgba),
        ShapeStyle::Fill,
    )
    .unwrap();
}

/// `options`の描画先にできる、64×32の画像。
fn make(dx: &Dx, options: ScreenOptions) -> Graph {
    let options = GraphOptions {
        draw_valid: Some(options),
        ..Default::default()
    };
    dx.make_graph_with_options(64, 32, &options).unwrap()
}

#[test]
fn マスクを作る() {
    let made = Mask::new(3, 2).unwrap();
    assert_eq!(made.size(), (3, 2));
    assert_eq!(made.data(), [0; 6]);

    let mut mask = Mask::from_data(3, 2, vec![1, 2, 3, 4, 5, 255]).unwrap();
    assert_eq!(mask.size(), (3, 2));
    assert_eq!(mask.data(), [1, 2, 3, 4, 5, 255]);
    mask.data_mut()[4] = 9;
    assert_eq!(mask.data(), [1, 2, 3, 4, 9, 255]);
    assert_ne!(mask, made);
    assert_eq!(mask, mask.clone());

    // 別のスレッドで作って使える。
    fn assert_thread_safe<T: Send + Sync>(_: &T) {}
    assert_thread_safe(&mask);

    for (width, height) in [(0, 1), (1, 0), (u32::MAX, 1), (1, 1 << 31)] {
        let error = ImageError::InvalidSize { width, height };
        assert_eq!(Mask::new(width, height), Err(error.clone()));
        assert_eq!(Mask::from_data(width, height, Vec::new()), Err(error));
    }
    for actual in [0, 5, 7] {
        assert_eq!(
            Mask::from_data(3, 2, vec![0; actual]),
            Err(ImageError::InvalidDataSize {
                required: 6,
                actual
            })
        );
    }
}

#[test]
fn マスクをイメージとして読み書きする() {
    let mut mask = mask(3, 2, |x, y| (x * 100 + y * 7) as u8);
    let image = mask.base_image();
    assert_eq!((image.width(), image.height()), (3, 2));
    assert_eq!(image.color_data(), ColorData::Palette8 { alpha: false });
    for (x, y) in [(0, 0), (2, 0), (0, 1), (1, 1), (2, 1)] {
        let value = (x * 100 + y * 7) as u8;
        assert_eq!(image.get_pixel_pal_code(x, y), Ok(value));
        assert_eq!(image.get_pixel(x, y), Ok(get_color(value, value, value)));
    }
    mask.base_image_mut()
        .set_pixel(2, 1, get_color(77, 77, 77))
        .unwrap();
    assert_eq!(mask.data(), [0, 100, 200, 7, 107, 77]);
}

#[test]
fn イメージの青の成分を写す() {
    let blue = |x: u32, y: u32| (x * 40 + y * 9) as u8;
    let pixels: Vec<Rgba> = (0..20)
        .map(|i| (i % 5, i / 5))
        .map(|(x, y)| [255 - blue(x, y), 3, blue(x, y), (x * 50) as u8])
        .collect();
    let rgba8 = ChannelFormat::new(4, ChannelType::U8).unwrap();
    for color_data in [ColorData::ARGB8, ColorData::XRGB8, rgba8.into()] {
        let image = base_image(color_data, 5, &pixels);
        for (x, y) in [(0, 0), (2, 0), (1, 2), (2, 2)] {
            let mut mask = Mask::from_data(3, 2, vec![99; 6]).unwrap();
            mask.blt_base_image(&image, x, y).unwrap();
            assert_mask(&mask, |column, row| blue(column + x as u32, row + y as u32));
        }
        // 左、上、右、下にはみ出す。
        for (x, y) in [
            (-1, 0),
            (0, -1),
            (3, 0),
            (0, 3),
            (i32::MAX, 0),
            (0, i32::MIN),
        ] {
            let mut mask = Mask::from_data(3, 2, vec![99; 6]).unwrap();
            let rect = Rect::new(x, y, x.saturating_add(3), y.saturating_add(2));
            assert_eq!(
                mask.blt_base_image(&image, x, y),
                Err(ImageError::InvalidRect(rect))
            );
            assert_eq!(mask.data(), [99; 6]);
        }
    }
    // 5ビットの青の最大値は、255になる。
    let image = base_image(
        ColorData::R5G6B5,
        2,
        &[[0, 0, 255, 255], [255, 255, 0, 255]],
    );
    let mut mask = Mask::new(2, 1).unwrap();
    mask.blt_base_image(&image, 0, 0).unwrap();
    assert_eq!(mask.data(), [255, 0]);
}

#[test]
fn 画像からマスクを作る() {
    let _lock = common::lock();
    let dx = init();
    let blue = |x: u32, y: u32| (x * 30 + y * 71) as u8;
    let pixels: Vec<Rgba> = (0..21)
        .map(|i| (i % 7, i / 7))
        .map(|(x, y)| [1, 255 - blue(x, y), blue(x, y), 255])
        .collect();
    let image = base_image(ColorData::XRGB8, 7, &pixels);
    let dir = TempDir::new();
    let path = dir.0.join("mask.png");
    dx.save_base_image_to_png(&path, &image, 6).unwrap();
    // アルファマスクは読み込まないので、壊れていても失敗しない。
    std::fs::write(dir.0.join("mask_a.png"), "壊れた画像").unwrap();
    let bmp = dir.0.join("mask.bmp");
    dx.save_base_image_to_bmp(&bmp, &image).unwrap();
    let file = std::fs::read(&path).unwrap();
    let dib = dx
        .create_dib_graph(&bmp, &Default::default(), &Default::default())
        .unwrap();

    let masks = [
        dx.load_mask(&path).unwrap(),
        dx.create_mask(&file).unwrap(),
        dx.create_mask(&image).unwrap(),
        // `BmpBltToMask`に当たる使い方。
        dx.create_mask(&dib).unwrap(),
    ];
    for mask in &masks {
        assert_eq!(mask.size(), (7, 3));
        assert_mask(mask, blue);
    }

    // 横に3個、縦に2個並ぶうちの5個。右端と下端が余る。
    let division = GraphDivision::new(5, 3, 1 + 1, 2, 1);
    for masks in [
        dx.load_div_mask(&path, &division).unwrap(),
        dx.create_div_mask(&file, &division).unwrap(),
    ] {
        assert_eq!(masks.len(), 5);
        for (mask, i) in masks.iter().zip(0..) {
            assert_eq!(mask.size(), (2, 1));
            assert_mask(mask, |x, y| blue(i % 3 * 2 + x, i / 3 + y));
        }
    }

    assert!(dx.load_mask(dir.0.join("ない.png")).is_err());
    assert!(dx.load_div_mask(dir.0.join("ない.png"), &division).is_err());
    assert!(dx.create_mask(b"not an image").is_err());
    assert!(dx.create_div_mask(b"not an image", &division).is_err());
    // 総数が0のときと、右か下にはみ出すとき。
    assert_invalid(
        dx.create_div_mask(&file, &GraphDivision::new(0, 1, 1, 1, 1)),
        "division",
    );
    for (division, rect) in [
        (GraphDivision::new(4, 4, 1, 2, 1), Rect::new(6, 0, 8, 1)),
        (GraphDivision::new(2, 1, 2, 7, 2), Rect::new(0, 2, 7, 4)),
    ] {
        assert_eq!(
            dx.create_div_mask(&file, &division),
            image_error(ImageError::InvalidRect(rect))
        );
    }
}

#[test]
fn マスク画面の作成と設定() {
    let _lock = common::lock();
    let dx = init();
    let small = Mask::new(1, 1).unwrap();
    let missing = || GraphicsError::MaskScreenNotCreated;
    let check_missing = || {
        assert!(!dx.use_mask_screen_flag());
        assert_eq!(dx.set_use_mask_screen_flag(true), graphics_error(missing()));
        assert_eq!(dx.set_use_mask_screen_flag(false), Ok(()));
        assert!(!dx.use_mask_screen_flag());
        assert_eq!(dx.fill_mask_screen(true), graphics_error(missing()));
        assert_eq!(
            dx.draw_mask(0, 0, &small, MaskTransMode::None),
            graphics_error(missing())
        );
        assert_eq!(
            dx.draw_fill_mask(Rect::new(0, 0, 1, 1), &small),
            graphics_error(missing())
        );
        assert_eq!(
            dx.mask_screen_data(Rect::new(0, 0, 1, 1)),
            graphics_error(missing())
        );
        assert_eq!(
            dx.draw_string_mask(0, 0, true, "A"),
            graphics_error(missing())
        );
        clear(&dx, BACK);
        fill_screen(&dx, RED);
        assert_pixels(&screen(&dx), |_, _| RED);
    };
    check_missing();
    dx.delete_mask_screen().unwrap();

    dx.create_mask_screen().unwrap();
    assert!(dx.use_mask_screen_flag());
    assert_mask(&mask_screen(&dx), |_, _| 0);
    // 作った直後は、描く範囲を制限しない。
    clear(&dx, BACK);
    fill_screen(&dx, RED);
    assert_pixels(&screen(&dx), |_, _| RED);

    set_mask_screen(&dx, pattern);
    dx.set_use_mask_screen_flag(false).unwrap();
    assert!(!dx.use_mask_screen_flag());
    fill_screen(&dx, GREEN);
    assert_pixels(&screen(&dx), |_, _| GREEN);
    // 使わない間も、値は残る。
    assert_mask(&mask_screen(&dx), pattern);
    dx.set_use_mask_screen_flag(true).unwrap();
    assert!(dx.use_mask_screen_flag());
    dx.set_use_mask_screen_flag(false).unwrap();
    // すでにあれば、値を変えずに、使う設定にする。
    dx.create_mask_screen().unwrap();
    assert!(dx.use_mask_screen_flag());
    assert_mask(&mask_screen(&dx), pattern);

    dx.delete_mask_screen().unwrap();
    check_missing();
    // 作り直すと、値は0に戻る。
    dx.create_mask_screen().unwrap();
    assert_mask(&mask_screen(&dx), |_, _| 0);
}

#[test]
fn 描画を使わない設定ではエラーを返す() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let small = Mask::new(1, 1).unwrap();
    let rect = Rect::new(0, 0, 1, 1);
    for result in [
        dx.create_mask_screen(),
        dx.delete_mask_screen(),
        dx.set_use_mask_screen_flag(false),
        dx.set_mask_reverse_effect_flag(true),
        dx.set_mask_screen_graph(None),
        dx.set_mask_screen_graph_use_channel(MaskChannel::Red),
        dx.fill_mask_screen(false),
        dx.draw_mask(0, 0, &small, MaskTransMode::None),
        dx.draw_fill_mask(rect, &small),
        dx.mask_screen_data(rect).map(drop),
        dx.draw_string_mask(0, 0, true, "A"),
    ] {
        assert_eq!(result, graphics_error(GraphicsError::Disabled));
    }
    assert!(!dx.use_mask_screen_flag());
    // マスクは、描画を使わなくても作れる。
    let image = base_image(ColorData::XRGB8, 1, &[[1, 2, 3, 255]]);
    assert_eq!(dx.create_mask(&image).unwrap().data(), [3]);
}

#[test]
fn 図形と画像と文字列にマスクが働く() {
    let _lock = common::lock();
    let dx = init();
    let rgb = color(RED);
    let texels: Vec<Rgba> = (0..64_u8)
        .map(|i| [i * 3, 255 - i * 2, 90, i.wrapping_mul(40)])
        .collect();
    let graph = alpha_graph(&dx, 8, &texels);
    let _wide = WideFont::new("DxrustMaskDraw", (600, 700));
    let font = dx
        .create_font_to_handle(&FontOptions {
            name: Some("DxrustMaskDraw".to_owned()),
            size: 40,
            ..Default::default()
        })
        .unwrap();
    assert_masked(&dx, "全体の箱", || fill_screen(&dx, RED));
    assert_masked(&dx, "箱", || {
        dx.draw_box(Rect::new(31, 17, 200, 101), rgb, ShapeStyle::Fill)
            .unwrap();
    });
    assert_masked(&dx, "点", || {
        // `pattern`が0、255、ほかの値の画素を含む。
        for x in 0..40 {
            dx.draw_pixel((x, 5), rgb).unwrap();
        }
    });
    assert_masked(&dx, "線", || {
        dx.draw_line((3, 200), (310, 7), rgb, 1).unwrap();
        dx.draw_line((300, 230), (10, 20), rgb, 5).unwrap();
    });
    let style = RotaGraphStyle {
        rate: (9.5, 7.0),
        angle: 0.7,
        ..Default::default()
    };
    assert_masked(&dx, "画像", || {
        dx.draw_graph(20, 30, &graph, true).unwrap();
        dx.draw_extend_graph(Rect::new(50, 40, 290, 233), &graph, true)
            .unwrap();
        dx.draw_rota_graph(100, 100, &style, &graph, true).unwrap();
    });
    assert_masked(&dx, "文字列", || {
        dx.draw_string_to_handle(15, 25, "AAA", rgb, &font).unwrap();
    });
    for mode in [BlendMode::Alpha, BlendMode::Add, BlendMode::Mul] {
        assert_masked(&dx, "ブレンド", || {
            dx.set_draw_blend_mode(mode, 100);
            fill_screen(&dx, [90, 250, 30, 255]);
            dx.draw_extend_graph(Rect::new(10, 10, 300, 200), &graph, true)
                .unwrap();
            dx.set_draw_blend_mode(BlendMode::NoBlend, 255);
        });
    }
    // 描く範囲と一緒に使う。
    assert_masked(&dx, "描く範囲", || {
        dx.set_draw_area(Rect::new(50, 60, 171, 143));
        fill_screen(&dx, RED);
        dx.set_draw_area_full();
    });
}

#[test]
fn 変換行列を使う描画にマスクが働く() {
    let _lock = common::lock();
    let dx = init();
    let draw = || {
        dx.draw_box(Rect::new(20, 10, 90, 50), color(RED), ShapeStyle::Fill)
            .unwrap();
        dx.draw_box(Rect::new(40, 20, 110, 30), color(GREEN), ShapeStyle::Fill)
            .unwrap();
    };
    let mut perspective = Matrix::IDENTITY;
    // X座標が大きいほど、遠くになる。
    perspective.m[0][3] = 0.01;
    let mut behind = perspective;
    // X座標が60より小さい頂点は、視点の後ろになる。
    behind.m[0][3] = 1.0 / 30.0;
    behind.m[3][3] = -2.0;
    for (name, matrix) in [
        ("移動", Matrix::translation(Vector::new(130.0, 170.0, 0.0))),
        ("拡大", Matrix::scaling(Vector::new(2.5, 4.0, 1.0))),
        ("回転", Matrix::rotation_z(0.4)),
        ("遠近", perspective),
    ] {
        dx.set_transform_to_2d(matrix).unwrap();
        assert_masked(&dx, name, draw);
    }
    dx.set_transform_to_2d(behind).unwrap();
    // 視点の後ろの部分は決まった形にならないため、マスクの有無で変わらないことだけを確かめる。
    dx.delete_mask_screen().unwrap();
    clear(&dx, BACK);
    draw();
    let plain = screen(&dx);
    dx.create_mask_screen().unwrap();
    clear(&dx, BACK);
    draw();
    assert_eq!(screen(&dx), plain);
}

#[test]
fn 三次元の描画にマスクが働きzバッファには書き込む() {
    let _lock = common::lock();
    let dx = init();
    set_ortho_camera(&dx);
    dx.set_use_z_buffer_3d(true);
    dx.set_write_z_buffer_3d(true);
    let draw = || {
        dx.clear_draw_screen_z_buffer().unwrap();
        dx.draw_triangle_3d(
            ortho(10.0, 15.0, 50.0),
            ortho(300.0, 40.0, 50.0),
            ortho(60.0, 220.0, 50.0),
            color(RED),
            true,
        )
        .unwrap();
    };
    assert_masked(&dx, "三角形", draw);
    let with_mask = {
        clear(&dx, BACK);
        draw();
        read_back_z_buffer(&dx).unwrap()
    };
    dx.delete_mask_screen().unwrap();
    clear(&dx, BACK);
    draw();
    let depth = read_back_z_buffer(&dx).unwrap().unwrap();
    assert!(depth.iter().any(|&value| value != depth[0]));
    assert_eq!(with_mask, Some(depth));
}

#[test]
fn 設定を変える前に描いたものは変わらない() {
    let _lock = common::lock();
    let dx = init();
    let half = |x: u32, _| if x < 160 { 0 } else { 255 };
    let rest = |x: u32, y: u32| 255 - half(x, y);
    let check = |change: &dyn Fn()| {
        dx.set_mask_reverse_effect_flag(false).unwrap();
        set_mask_screen(&dx, half);
        clear(&dx, BACK);
        fill_screen(&dx, RED);
        // まだ描いていないものがあるうちに、マスクを変える。
        change();
        assert_pixels(&screen(&dx), |x, _| if x < 160 { RED } else { BACK });
    };
    let whole = Rect::new(0, 0, 320, 240);
    let rest_mask = mask(320, 240, rest);
    let white = opaque_graph(&dx, 1, &[RED]);
    check(&|| {});
    check(&|| dx.fill_mask_screen(true).unwrap());
    check(&|| dx.fill_mask_screen(false).unwrap());
    check(&|| {
        dx.draw_mask(0, 0, &rest_mask, MaskTransMode::None).unwrap();
    });
    check(&|| dx.draw_fill_mask(whole, &rest_mask).unwrap());
    check(&|| dx.set_mask_reverse_effect_flag(true).unwrap());
    check(&|| dx.set_use_mask_screen_flag(false).unwrap());
    check(&|| dx.delete_mask_screen().unwrap());
    check(&|| dx.set_mask_screen_graph(Some(&white)).unwrap());
    dx.set_mask_screen_graph(None).unwrap();

    // マスクを使わずに描いたものは、後から作ったマスクの影響を受けない。
    dx.delete_mask_screen().unwrap();
    clear(&dx, BACK);
    fill_screen(&dx, RED);
    dx.create_mask_screen().unwrap();
    dx.fill_mask_screen(true).unwrap();
    fill_screen(&dx, GREEN);
    assert_pixels(&screen(&dx), |_, _| RED);
}

#[test]
fn マスク画面にマスクを描く() {
    let _lock = common::lock();
    let dx = init();
    let base = |x: u32, y: u32| (x * 5 + y * 3) as u8;
    let source = |x: u32, y: u32| (x * 37 + y * 101 + 0x5a) as u8;
    let stamp = mask(50, 30, source);
    let area = Rect::new(20, 10, 300, 200);
    for (mode, combine) in [
        (
            MaskTransMode::White,
            (|dest, source| dest & source) as fn(u8, u8) -> u8,
        ),
        (MaskTransMode::Black, |dest, source| dest | source),
        (MaskTransMode::None, |_, source| source),
    ] {
        for draw_area in [None, Some(area)] {
            let clip = draw_area.unwrap_or(Rect::new(0, 0, 320, 240));
            for (x, y) in [
                (100, 70),
                (-7, 40),
                (60, -11),
                (290, 100),
                (30, 225),
                (5, 4),
                (320, 0),
                (0, 240),
                (-50, 0),
                (0, -30),
                (i32::MAX, 0),
                (0, i32::MIN),
            ] {
                set_mask_screen(&dx, base);
                if let Some(area) = draw_area {
                    dx.set_draw_area(area);
                }
                dx.draw_mask(x, y, &stamp, mode).unwrap();
                dx.set_draw_area_full();
                assert_mask(&mask_screen(&dx), |px, py| {
                    let (column, row) =
                        (i64::from(px) - i64::from(x), i64::from(py) - i64::from(y));
                    let inside = (0..50).contains(&column)
                        && (0..30).contains(&row)
                        && clip.contains_point((px as i32, py as i32));
                    if inside {
                        combine(base(px, py), source(column as u32, row as u32))
                    } else {
                        base(px, py)
                    }
                });
            }
        }
    }
}

#[test]
fn マスクの設定の既定値() {
    assert_eq!(MaskTransMode::default(), MaskTransMode::None);
    assert_eq!(MaskChannel::default(), MaskChannel::Alpha);
}

#[test]
fn アルファだけが変わる描画にマスクが働く() {
    let _lock = common::lock();
    let dx = init();
    set_mask_screen(&dx, pattern);
    let [r, g, b, _] = RED;
    let back = [r, g, b, 60];
    clear(&dx, back);
    fill_screen(&dx, RED);
    assert_pixels(
        &screen(&dx),
        |x, y| {
            if pattern(x, y) == 0 { RED } else { back }
        },
    );
}

#[test]
fn 大きさやサンプル数が違う描画先を続けて使う() {
    let _lock = common::lock();
    let dx = init();
    let make = |width, height, samples| {
        let options = GraphOptions {
            draw_valid: Some(ScreenOptions {
                alpha_channel: true,
                multi_sample: MultiSample {
                    samples,
                    quality: 0,
                },
                ..Default::default()
            }),
            ..Default::default()
        };
        dx.make_graph_with_options(width, height, &options).unwrap()
    };
    let targets = [
        // サンプル数を減らすと、前の描画先の内容が残っていれば、箱の周りに出る。
        (make(64, 32, 4), [50, 60, 70, 80]),
        (make(64, 32, 1), [10, 20, 30, 40]),
        (make(400, 70, 1), [90, 100, 110, 120]),
        (make(64, 32, 1), [130, 140, 150, 160]),
    ];
    dx.create_mask_screen().unwrap();
    dx.draw_mask(0, 0, &mask(320, 240, pattern), MaskTransMode::None)
        .unwrap();
    for (graph, back) in &targets {
        dx.set_draw_screen(graph).unwrap();
        clear(&dx, *back);
        dx.draw_box(Rect::new(3, 4, 50, 20), color(GREEN), ShapeStyle::Fill)
            .unwrap();
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    for (graph, back) in &targets {
        assert_pixels(&read_back_graph(&dx, graph, 0).unwrap(), |x, y| {
            let inside = (3..50).contains(&x) && (4..20).contains(&y);
            if inside && pattern(x, y) == 0 {
                GREEN
            } else {
                *back
            }
        });
    }
}

#[test]
fn マスク画面に同じマスクを並べて描く() {
    let _lock = common::lock();
    let dx = init();
    let source = |x: u32, y: u32| (x * 37 + y * 101 + 1) as u8;
    let tile = mask(7, 5, source);
    let area = Rect::new(23, 11, 200, 150);
    for draw_area in [None, Some(area)] {
        let clip = draw_area.unwrap_or(Rect::new(0, 0, 320, 240));
        for rect in [
            Rect::new(0, 0, 320, 240),
            Rect::new(10, 20, 14, 23),
            Rect::new(33, 41, 110, 99),
            Rect::new(-20, -9, 50, 60),
            Rect::new(100, 50, 900, 700),
            Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX),
            Rect::new(50, 50, 50, 90),
            Rect::new(90, 60, 50, 90),
            Rect::new(400, 0, 500, 90),
        ] {
            set_mask_screen(&dx, pattern);
            if let Some(area) = draw_area {
                dx.set_draw_area(area);
            }
            dx.draw_fill_mask(rect, &tile).unwrap();
            dx.set_draw_area_full();
            assert_mask(&mask_screen(&dx), |x, y| {
                let point = (x as i32, y as i32);
                if rect.contains_point(point) && clip.contains_point(point) {
                    let column = (i64::from(x) - i64::from(rect.left)) % 7;
                    let row = (i64::from(y) - i64::from(rect.top)) % 5;
                    source(column as u32, row as u32)
                } else {
                    pattern(x, y)
                }
            });
        }
    }
}

#[test]
fn 一部だけを変えたマスク画面で描く() {
    let _lock = common::lock();
    let dx = init();
    dx.create_mask_screen().unwrap();
    let mut expected = vec![0_u8; 320 * 240];
    // 描くたびに、変わった範囲だけを反映する。2か所を続けて変えることもある。
    let steps: [&[(i32, i32, u32, u32)]; 4] = [
        &[(10, 20, 30, 7)],
        &[(100, 5, 11, 90), (310, 230, 40, 40)],
        &[(-5, -5, 20, 20)],
        &[(0, 239, 320, 1), (319, 0, 1, 240)],
    ];
    for (step, reverse) in steps.iter().zip([false, true, false, true]) {
        for &(x, y, width, height) in *step {
            let stamp = mask(width, height, |x, y| if (x + y) % 3 == 0 { 0 } else { 255 });
            dx.draw_mask(x, y, &stamp, MaskTransMode::None).unwrap();
            for row in 0..height as i32 {
                for column in 0..width as i32 {
                    let (px, py) = (x + column, y + row);
                    if (0..320).contains(&px) && (0..240).contains(&py) {
                        expected[(py * 320 + px) as usize] =
                            if (column + row) % 3 == 0 { 0 } else { 255 };
                    }
                }
            }
        }
        dx.set_mask_reverse_effect_flag(reverse).unwrap();
        clear(&dx, BACK);
        fill_screen(&dx, RED);
        assert_pixels(&screen(&dx), |x, y| {
            let hidden = expected[(y * 320 + x) as usize] != 0;
            if hidden == reverse { RED } else { BACK }
        });
    }
}

#[test]
fn マスク画面の一部を取り出す() {
    let _lock = common::lock();
    let dx = init();
    set_mask_screen(&dx, |x, y| (x * 5 + y * 3) as u8);
    // 描く範囲によらない。
    dx.set_draw_area(Rect::new(0, 0, 1, 1));
    for rect in [
        Rect::new(0, 0, 1, 1),
        Rect::new(17, 40, 48, 53),
        Rect::new(300, 200, 320, 240),
    ] {
        let data = dx.mask_screen_data(rect).unwrap();
        assert_eq!(data.size(), (rect.width(), rect.height()));
        assert_mask(&data, |x, y| {
            ((x + rect.left as u32) * 5 + (y + rect.top as u32) * 3) as u8
        });
    }
    for rect in [
        Rect::new(-1, 0, 5, 5),
        Rect::new(0, -1, 5, 5),
        Rect::new(300, 0, 321, 5),
        Rect::new(0, 200, 5, 241),
        Rect::new(5, 5, 5, 6),
        Rect::new(6, 5, 5, 6),
    ] {
        assert_eq!(
            dx.mask_screen_data(rect),
            image_error(ImageError::InvalidRect(rect))
        );
    }
}

#[test]
fn 全体を塗る処理は描く範囲によらない() {
    let _lock = common::lock();
    let dx = init();
    dx.create_mask_screen().unwrap();
    dx.set_draw_area(Rect::new(10, 10, 20, 20));
    dx.fill_mask_screen(true).unwrap();
    assert_mask(&mask_screen(&dx), |_, _| 255);
    dx.set_draw_area_full();
    clear(&dx, BACK);
    fill_screen(&dx, RED);
    assert_pixels(&screen(&dx), |_, _| BACK);
    dx.set_mask_reverse_effect_flag(true).unwrap();
    fill_screen(&dx, RED);
    assert_pixels(&screen(&dx), |_, _| RED);
    dx.set_draw_area(Rect::new(10, 10, 20, 20));
    dx.fill_mask_screen(false).unwrap();
    assert_mask(&mask_screen(&dx), |_, _| 0);
}

#[test]
fn 描画先を替えてもマスク画面を使う() {
    let _lock = common::lock();
    let dx = init();
    set_mask_screen(&dx, pattern);
    // 幅だけが裏画面より大きい画像と、小さい画像。
    let wide = dx.make_screen(400, 100, true).unwrap();
    let small = dx.make_screen(50, 30, true).unwrap();
    for fill in [false, true] {
        let outside = if fill { 255 } else { 0 };
        if fill {
            dx.delete_mask_screen().unwrap();
            dx.create_mask_screen().unwrap();
            dx.fill_mask_screen(true).unwrap();
            dx.draw_mask(0, 0, &mask(320, 240, pattern), MaskTransMode::None)
                .unwrap();
        }
        for (graph, width) in [(&small, 50), (&wide, 400)] {
            let value = |x, y| if x < 320 { pattern(x, y) } else { outside };
            dx.set_draw_screen(graph).unwrap();
            dx.set_background_color(BACK[0], BACK[1], BACK[2], BACK[3]);
            dx.clear_draw_screen().unwrap();
            fill_screen(&dx, RED);
            let image = read_back_graph(&dx, graph, 0).unwrap();
            assert_eq!(image.width, width);
            assert_pixels(&image, |x, y| if value(x, y) == 0 { RED } else { BACK });
            assert_mask(&mask_screen(&dx), value);
        }
        // 戻した後も、値は変わらない。
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        assert_mask(&mask_screen(&dx), pattern);
        clear(&dx, BACK);
        fill_screen(&dx, RED);
        assert_pixels(
            &screen(&dx),
            |x, y| {
                if pattern(x, y) == 0 { RED } else { BACK }
            },
        );
    }
}

#[test]
fn 画面の大きさを変えてもマスク画面を使う() {
    let _lock = common::lock();
    let dx = init();
    set_mask_screen(&dx, pattern);
    dx.set_graph_mode(400, 300).unwrap();
    assert!(dx.use_mask_screen_flag());
    let value = |x, y| if x < 320 && y < 240 { pattern(x, y) } else { 0 };
    clear(&dx, BACK);
    fill_screen(&dx, RED);
    let image = screen(&dx);
    assert_eq!((image.width, image.height), (400, 300));
    assert_pixels(&image, |x, y| if value(x, y) == 0 { RED } else { BACK });
}

/// 描画先の形式ごとに、マスクを使った描画を確かめる。
#[test]
fn いろいろな描画先でマスクが働く() {
    let _lock = common::lock();
    let dx = init();
    let float = ChannelFormat::new(4, ChannelType::F16).unwrap();
    let one = ChannelFormat::new(1, ChannelType::U8).unwrap();
    let msaa = MultiSample {
        samples: 4,
        quality: 0,
    };
    let options = [
        ScreenOptions::default(),
        ScreenOptions {
            channel_format: float,
            ..Default::default()
        },
        ScreenOptions {
            channel_format: one,
            ..Default::default()
        },
        ScreenOptions {
            z_buffer: None,
            alpha_channel: true,
            ..Default::default()
        },
        ScreenOptions {
            multi_sample: msaa,
            alpha_channel: true,
            ..Default::default()
        },
        ScreenOptions {
            mip_levels: 3,
            alpha_channel: true,
            ..Default::default()
        },
    ];
    for screen_options in options {
        let graph = dx
            .make_graph_with_options(
                64,
                32,
                &GraphOptions {
                    draw_valid: Some(screen_options),
                    ..Default::default()
                },
            )
            .unwrap();
        dx.set_draw_screen(&graph).unwrap();
        set_mask_screen(&dx, pattern);
        dx.set_background_color(BACK[0], BACK[1], BACK[2], BACK[3]);
        dx.clear_draw_screen().unwrap();
        fill_screen(&dx, RED);
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        dx.delete_mask_screen().unwrap();
        clear(&dx, [0, 0, 0, 255]);
        // 赤の成分だけを比べる。どの形式にもある。
        dx.draw_graph(0, 0, &graph, false).unwrap();
        let image = screen(&dx);
        for y in 0..32 {
            for x in 0..64 {
                let expected = if pattern(x, y) == 0 { RED } else { BACK };
                assert_eq!(
                    image.pixel(x, y)[0],
                    expected[0],
                    "{screen_options:?} ({x}, {y})"
                );
            }
        }
    }
}

#[test]
fn キューブマップの面と小さいミップマップでマスクが働く() {
    let _lock = common::lock();
    let dx = init();
    let options = |mip_levels, cube_map| GraphOptions {
        cube_map,
        draw_valid: Some(ScreenOptions {
            alpha_channel: true,
            mip_levels,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mip = dx
        .make_graph_with_options(64, 32, &options(3, false))
        .unwrap();
    let cube = dx
        .make_graph_with_options(32, 32, &options(2, true))
        .unwrap();
    for (graph, surface, mip_level, size) in [
        (&mip, 0, 1, (32, 16)),
        (&mip, 0, 2, (16, 8)),
        (&cube, 0, 0, (32, 32)),
        (&cube, 3, 0, (32, 32)),
        (&cube, 5, 1, (16, 16)),
    ] {
        dx.set_draw_screen(GraphSurface {
            graph: graph.clone(),
            surface,
            mip_level,
        })
        .unwrap();
        assert_eq!(dx.draw_screen_size(), size);
        set_mask_screen(&dx, pattern);
        dx.set_background_color(BACK[0], BACK[1], BACK[2], BACK[3]);
        dx.clear_draw_screen().unwrap();
        fill_screen(&dx, RED);
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        let image = read_back_graph_surface(&dx, graph, surface, mip_level).unwrap();
        for y in 0..size.1 as i32 {
            for x in 0..size.0 as i32 {
                let expected = if pattern(x as u32, y as u32) == 0 {
                    RED
                } else {
                    BACK
                };
                assert_eq!(
                    image.get_pixel(x, y).unwrap(),
                    color(expected),
                    "{surface} {mip_level} ({x}, {y})"
                );
            }
        }
    }
}

#[test]
fn マルチサンプルの描画先では描かなかった画素を変えない() {
    let _lock = common::lock();
    let dx = init();
    let graph = dx
        .make_graph_with_options(
            64,
            64,
            &GraphOptions {
                draw_valid: Some(ScreenOptions {
                    alpha_channel: true,
                    multi_sample: MultiSample {
                        samples: 4,
                        quality: 0,
                    },
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
    dx.set_draw_screen(&graph).unwrap();
    let triangle = |rgba| {
        dx.draw_triangle([(3, 5), (60, 20), (17, 58)], color(rgba), true)
            .unwrap();
    };
    let draw = |masked: bool| -> Image {
        dx.delete_mask_screen().unwrap();
        dx.set_background_color(BACK[0], BACK[1], BACK[2], BACK[3]);
        dx.clear_draw_screen().unwrap();
        triangle(RED);
        if masked {
            set_mask_screen(&dx, |x, _| if x < 32 { 0 } else { 255 });
        }
        // 縁のサンプルが残っていれば、同じ三角形を重ねると、元の色が残らない。
        triangle(GREEN);
        read_back_graph(&dx, &graph, 0).unwrap()
    };
    let plain = draw(false);
    let masked = draw(true);
    dx.delete_mask_screen().unwrap();
    dx.clear_draw_screen().unwrap();
    triangle(RED);
    let before = read_back_graph(&dx, &graph, 0).unwrap();
    assert_pixels(&masked, |x, y| {
        if x < 32 {
            plain.pixel(x, y)
        } else {
            before.pixel(x, y)
        }
    });
}

/// マスクの値の割合で混ぜた結果と比べる。値を最も近い整数にするときの0.5と、計算の誤差0.02まで許す。
#[track_caller]
fn assert_mixed(image: &Image, expected: impl Fn(u32, u32) -> [f64; 4]) {
    for y in 0..image.height {
        for x in 0..image.width {
            let expected = expected(x, y);
            for (actual, expected) in image.pixel(x, y).into_iter().zip(expected) {
                assert!(
                    (f64::from(actual) - expected).abs() <= 0.52,
                    "({x}, {y}): {:?} {expected:?}",
                    image.pixel(x, y)
                );
            }
        }
    }
}

fn mix(before: [f64; 4], after: Rgba, ratio: f64) -> [f64; 4] {
    std::array::from_fn(|i| before[i] + (f64::from(after[i]) - before[i]) * ratio)
}

#[test]
fn 画像をマスクとして使う() {
    let _lock = common::lock();
    let dx = init();
    let texel = |x: u32, y: u32| -> Rgba {
        let value = |scale: u32| [0, 255, 51, 128, 200][((x * scale + y * 3) % 5) as usize];
        // 黒は、アルファを持たない画像では透過色になるため、使わない。
        [value(1).max(1), value(2), value(3), value(4)]
    };
    let texels: Vec<Rgba> = (0..40 * 30).map(|i| texel(i % 40, i / 40)).collect();
    let alpha = alpha_graph(&dx, 40, &texels);
    let opaque = opaque_graph(&dx, 40, &texels);
    let part = dx
        .derivation_graph(&alpha, Rect::new(7, 4, 30, 21))
        .unwrap();
    let before = BACK.map(f64::from);
    // マスク画面の値は使わない。
    dx.create_mask_screen().unwrap();
    dx.fill_mask_screen(true).unwrap();
    for (graph, (left, top), (width, height), has_alpha) in [
        (&alpha, (0, 0), (40, 30), true),
        (&opaque, (0, 0), (40, 30), false),
        (&part, (7, 4), (23, 17), true),
    ] {
        dx.set_mask_screen_graph(Some(graph)).unwrap();
        for (channel, index) in [
            (MaskChannel::Red, 0),
            (MaskChannel::Green, 1),
            (MaskChannel::Blue, 2),
            (MaskChannel::Alpha, 3),
        ] {
            dx.set_mask_screen_graph_use_channel(channel).unwrap();
            for reverse in [false, true] {
                dx.set_mask_reverse_effect_flag(reverse).unwrap();
                clear(&dx, BACK);
                fill_screen(&dx, RED);
                assert_mixed(&screen(&dx), |x, y| {
                    // 画像の外側は、端の画素とみなす。
                    let (x, y) = (x.min(width - 1) + left, y.min(height - 1) + top);
                    let value = if index == 3 && !has_alpha {
                        255
                    } else {
                        texel(x, y)[index]
                    };
                    let value = f64::from(value) / 255.0;
                    mix(before, RED, if reverse { value } else { 1.0 - value })
                });
            }
        }
    }
    dx.set_mask_reverse_effect_flag(false).unwrap();

    // 使わない設定では、働かない。
    dx.set_use_mask_screen_flag(false).unwrap();
    fill_screen(&dx, RED);
    assert_pixels(&screen(&dx), |_, _| RED);
    dx.set_use_mask_screen_flag(true).unwrap();
    // 解除すると、マスク画面の値を使う。
    dx.set_mask_screen_graph(None).unwrap();
    fill_screen(&dx, GREEN);
    assert_pixels(&screen(&dx), |_, _| RED);
}

#[test]
fn 画像のマスクは既定でアルファを使い一つ描くごとに混ぜる() {
    let _lock = common::lock();
    let dx = init();
    let graph = alpha_graph(&dx, 1, &[[0, 0, 0, 102]]);
    dx.create_mask_screen().unwrap();
    dx.set_mask_screen_graph(Some(&graph)).unwrap();
    clear(&dx, BACK);
    // 同じ状態で続けて描いても、まとめて1回で混ぜない。
    fill_screen(&dx, RED);
    dx.draw_box(Rect::new(50, 40, 200, 100), color(GREEN), ShapeStyle::Fill)
        .unwrap();
    let inside = Rect::new(50, 40, 200, 100);
    let first = mix(BACK.map(f64::from), RED, 0.6).map(f64::round);
    assert_mixed(&screen(&dx), |x, y| {
        if inside.contains_point((x as i32, y as i32)) {
            mix(first, GREEN, 0.6)
        } else {
            first
        }
    });
    // 画像を手放しても、設定を変えるまで残る。
    drop(graph);
    clear(&dx, BACK);
    fill_screen(&dx, RED);
    assert_mixed(&screen(&dx), |_, _| first);
}

#[test]
fn 描画先にした画像をマスクとして使う() {
    let _lock = common::lock();
    let dx = init();
    let graph = dx.make_screen(320, 240, true).unwrap();
    dx.create_mask_screen().unwrap();
    dx.set_mask_screen_graph(Some(&graph)).unwrap();
    dx.set_mask_screen_graph_use_channel(MaskChannel::Red)
        .unwrap();
    dx.set_use_mask_screen_flag(false).unwrap();
    let draw_circle = |x| {
        dx.set_draw_screen(&graph).unwrap();
        dx.set_background_color(255, 255, 255, 255);
        dx.clear_draw_screen().unwrap();
        dx.draw_box(
            Rect::new(x, 50, x + 60, 90),
            color([0, 0, 0, 255]),
            ShapeStyle::Fill,
        )
        .unwrap();
    };
    for x in [30, 200] {
        dx.set_use_mask_screen_flag(false).unwrap();
        draw_circle(x);
        dx.set_use_mask_screen_flag(true).unwrap();
        // 描画先にしている間は、マスクとして使えない。
        assert_eq!(
            dx.draw_box(Rect::new(0, 0, 9, 9), color(RED), ShapeStyle::Fill),
            graphics_error(GraphicsError::DrawScreenInUse)
        );
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        clear(&dx, BACK);
        fill_screen(&dx, RED);
        let hole = Rect::new(x, 50, x + 60, 90);
        assert_pixels(&screen(&dx), |x, y| {
            if hole.contains_point((x as i32, y as i32)) {
                RED
            } else {
                BACK
            }
        });
    }
}

#[test]
fn マスクにできない画像ではエラーを返す() {
    let _lock = common::lock();
    let old = {
        let dx = init();
        alpha_graph(&dx, 1, &[RED])
    };
    let dx = init();
    let cube = dx
        .make_graph_with_options(
            16,
            16,
            &GraphOptions {
                cube_map: true,
                ..Default::default()
            },
        )
        .unwrap();
    let hide = alpha_graph(&dx, 1, &[[0, 0, 0, 255]]);
    dx.create_mask_screen().unwrap();
    dx.set_mask_screen_graph(Some(&hide)).unwrap();
    assert_invalid(dx.set_mask_screen_graph(Some(&cube)), "graph");
    assert_eq!(
        dx.set_mask_screen_graph(Some(&old)),
        Err(Error::HandleOwnerMismatch)
    );
    // 失敗しても、前の画像を使う。
    clear(&dx, BACK);
    fill_screen(&dx, RED);
    assert_pixels(&screen(&dx), |_, _| BACK);
}

#[test]
fn 画面の消去とフィルターと転送にはマスクが働かない() {
    let _lock = common::lock();
    let dx = init();
    let source = opaque_graph(&dx, 320, &vec![[10, 20, 30, 255]; 320 * 240]);
    dx.create_mask_screen().unwrap();
    dx.fill_mask_screen(true).unwrap();
    clear(&dx, BACK);
    assert_pixels(&screen(&dx), |_, _| BACK);
    dx.set_background_color(1, 2, 3, 4);
    dx.clear_draw_screen_rect(Rect::new(10, 20, 50, 90))
        .unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        if (10..50).contains(&x) && (20..90).contains(&y) {
            [1, 2, 3, 4]
        } else {
            BACK
        }
    });
    let invert = GraphFilter::Invert {
        premul_alpha: false,
    };
    dx.graph_filter_blt(&source, DrawScreen::Back, &invert)
        .unwrap();
    assert_pixels(&screen(&dx), |_, _| [245, 235, 225, 255]);
    let target = dx.make_screen(320, 240, true).unwrap();
    dx.blt_draw_valid_graph(&source, Rect::new(0, 0, 320, 240), 0, 0, &target)
        .unwrap();
    assert_pixels(&read_back_graph(&dx, &target, 0).unwrap(), |_, _| {
        [10, 20, 30, 255]
    });
}

#[test]
fn シャドウマップにはマスクが働かない() {
    let _lock = common::lock();
    let dx = init();
    set_ortho_camera(&dx);
    let shadow_map = dx.make_shadow_map(64, 64).unwrap();
    dx.set_shadow_map_light_direction(&shadow_map, Vector::new(0.0, 0.0, 1.0))
        .unwrap();
    let small = Mask::new(1, 1).unwrap();
    let record = || {
        dx.shadow_map_draw(&shadow_map, || {
            dx.draw_triangle_3d(
                ortho(10.0, 15.0, 50.0),
                ortho(300.0, 40.0, 50.0),
                ortho(60.0, 220.0, 50.0),
                color(RED),
                true,
            )
        })
        .unwrap();
        dxrust::testing::read_back_shadow_map(&dx, &shadow_map).unwrap()
    };
    let plain = record();
    assert!(plain.iter().any(|&depth| depth != plain[0]));
    dx.create_mask_screen().unwrap();
    dx.fill_mask_screen(true).unwrap();
    assert_eq!(record(), plain);
    // マスクにした画像が描画先でも、シャドウマップには描ける。
    let target = dx.make_screen(320, 240, true).unwrap();
    dx.set_mask_screen_graph(Some(&target)).unwrap();
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    assert_eq!(record(), plain);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    set_ortho_camera(&dx);
    dx.set_render_target_to_shader(1, Some(GraphSurface::from(&target)))
        .unwrap();
    assert_eq!(record(), plain);
    dx.set_render_target_to_shader(1, None).unwrap();
    dx.set_mask_screen_graph(None).unwrap();
    let result = dx.shadow_map_draw(&shadow_map, || {
        let error = || graphics_error(GraphicsError::ShadowMapDrawing);
        assert_eq!(dx.draw_mask(0, 0, &small, MaskTransMode::None), error());
        assert_eq!(dx.draw_fill_mask(Rect::new(0, 0, 9, 9), &small), error());
        assert_eq!(dx.fill_mask_screen(false), error());
        assert_eq!(dx.draw_string_mask(0, 0, false, "A"), error());
        assert_eq!(
            dx.mask_screen_data(Rect::new(0, 0, 1, 1)).map(drop),
            error()
        );
        Ok(())
    });
    assert_eq!(result, Ok(()));
    // 描き終えると、元の設定に戻る。
    clear(&dx, BACK);
    fill_screen(&dx, RED);
    assert_pixels(&screen(&dx), |_, _| BACK);
}

#[test]
fn 利用者のシェーダーでは最初の描画先だけにマスクが働く() {
    let _lock = common::lock();
    let dx = init();
    let second = dx.make_screen(320, 240, true).unwrap();
    let vertex = vertex_shader(&dx, FULL_SCREEN);
    let pixel = pixel_shader(
        &dx,
        "
struct Output { float4 first : SV_Target0; float4 second : SV_Target1; };
Output main()
{
    Output output;
    output.first = float4(1.0, 0.0, 0.0, 1.0);
    output.second = float4(0.0, 1.0, 0.0, 1.0);
    return output;
}",
    );
    dx.set_use_vertex_shader(Some(&vertex)).unwrap();
    dx.set_use_pixel_shader(Some(&pixel)).unwrap();
    dx.set_render_target_to_shader(1, Some(GraphSurface::from(&second)))
        .unwrap();
    set_mask_screen(&dx, pattern);
    clear(&dx, BACK);
    draw_with_user_shader(&dx, 3, false).unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        if pattern(x, y) == 0 {
            [255, 0, 0, 255]
        } else {
            BACK
        }
    });
    assert_pixels(&read_back_graph(&dx, &second, 0).unwrap(), |_, _| {
        [0, 255, 0, 255]
    });

    // 描く範囲の外は変わらない。
    clear(&dx, BACK);
    dx.set_draw_area(Rect::new(30, 40, 200, 100));
    draw_with_user_shader(&dx, 3, false).unwrap();
    dx.set_draw_area_full();
    assert_pixels(&screen(&dx), |x, y| {
        let inside = (30..200).contains(&x) && (40..100).contains(&y);
        if inside && pattern(x, y) == 0 {
            [255, 0, 0, 255]
        } else {
            BACK
        }
    });

    // シェーダーの描画先は、マスクとして使えない。
    dx.set_mask_screen_graph(Some(&second)).unwrap();
    assert_eq!(
        draw_with_user_shader(&dx, 3, false),
        graphics_error(GraphicsError::DrawScreenInUse)
    );
}

/// `text`を、縁も含めて濃さが半分以上の画素で表した形。
fn text_shape(dx: &Dx, font: &dxrust::Font, text: &str, (x, y): (i32, i32)) -> Vec<bool> {
    let blank = || BaseImage::new(SCREEN.0, SCREEN.1, ColorData::ARGB8).unwrap();
    let (mut body, mut edge) = (blank(), blank());
    dx.font_base_image_blt_to_handle(x, y, text, &mut body, Some(&mut edge), font, false)
        .unwrap();
    let alpha = |image: &BaseImage, i: u32| {
        let (x, y) = ((i % SCREEN.0) as i32, (i / SCREEN.0) as i32);
        f64::from(image.get_pixel(x, y).unwrap().a) / 255.0
    };
    (0..SCREEN.0 * SCREEN.1)
        .map(|i| 1.0 - (1.0 - alpha(&body, i)) * (1.0 - alpha(&edge, i)) >= 0.5)
        .collect()
}

#[test]
fn マスク画面に文字列を描く() {
    let _lock = common::lock();
    let dx = init();
    // 濃さが半分より少し小さい画素もできる幅にする。
    let _wide = WideFont::new("DxrustMaskText", (505, 700));
    for (font_type, edge_size) in [
        (FontType::Normal, 0),
        (FontType::Normal, 2),
        (FontType::AntiAliasing8x8, 0),
        (FontType::AntiAliasing8x8, 3),
    ] {
        let font = dx
            .create_font_to_handle(&FontOptions {
                name: Some("DxrustMaskText".to_owned()),
                size: 37,
                font_type,
                edge_size,
                ..Default::default()
            })
            .unwrap();
        let text = "AA\nA";
        for position in [(30, 20), (-9, -12), (290, 215)] {
            let shape = text_shape(&dx, &font, text, position);
            assert!(shape.iter().any(|&covered| covered));
            for flag in [true, false] {
                for area in [None, Some(Rect::new(40, 30, 60, 70))] {
                    let clip = area.unwrap_or(Rect::new(0, 0, 320, 240));
                    // 字形の外の値も、変わらない。
                    set_mask_screen(&dx, |_, _| 100);
                    if let Some(area) = area {
                        dx.set_draw_area(area);
                    }
                    let (x, y) = position;
                    dx.draw_string_mask_to_handle(x, y, flag, text, &font)
                        .unwrap();
                    dx.set_draw_area_full();
                    assert_mask(&mask_screen(&dx), |x, y| {
                        let covered = shape[(y * 320 + x) as usize]
                            && clip.contains_point((x as i32, y as i32));
                        match (covered, flag) {
                            (false, _) => 100,
                            (true, true) => 255,
                            (true, false) => 0,
                        }
                    });
                }
            }
        }

        // 文字の形に切り抜いて描く。
        let shape = text_shape(&dx, &font, text, (30, 20));
        dx.fill_mask_screen(true).unwrap();
        dx.draw_string_mask_to_handle(30, 20, false, text, &font)
            .unwrap();
        clear(&dx, BACK);
        fill_screen(&dx, RED);
        assert_pixels(&screen(&dx), |x, y| {
            if shape[(y * 320 + x) as usize] {
                RED
            } else {
                BACK
            }
        });
        // はみ出す位置では、何も変わらない。
        for (x, y) in [(i32::MAX, 0), (0, i32::MAX), (i32::MIN, i32::MIN)] {
            dx.fill_mask_screen(true).unwrap();
            dx.draw_string_mask_to_handle(x, y, false, text, &font)
                .unwrap();
            assert_mask(&mask_screen(&dx), |_, _| 255);
        }
    }
}

#[test]
fn 既定のフォントでマスク画面に文字列を描く() {
    let _lock = common::lock();
    let dx = init();
    let _wide = WideFont::new("DxrustMaskDefault", (600, 700));
    dx.change_font(Some("DxrustMaskDefault"), None).unwrap();
    let font = dx.default_font_handle().unwrap();
    dx.create_mask_screen().unwrap();
    dx.draw_string_mask(12, 34, true, format_args!("A{}", "A"))
        .unwrap();
    let default = mask_screen(&dx);
    assert!(default.data().contains(&255));
    dx.fill_mask_screen(false).unwrap();
    dx.draw_string_mask_to_handle(12, 34, true, "AA", &font)
        .unwrap();
    assert_eq!(mask_screen(&dx), default);
}

#[test]
fn 別のdxのフォントではエラーを返す() {
    let _lock = common::lock();
    let old = {
        let dx = init();
        dx.create_font_to_handle(&FontOptions::default()).unwrap()
    };
    let dx = init();
    dx.create_mask_screen().unwrap();
    assert_eq!(
        dx.draw_string_mask_to_handle(0, 0, true, "A", &old),
        Err(Error::HandleOwnerMismatch)
    );
}

#[test]
fn ログの表示にはマスクが働かない() {
    let _lock = common::lock();
    let show = |masked: bool| -> Image {
        let dx = init();
        let _wide = WideFont::new("DxrustMaskLog", (600, 700));
        dx.change_font(Some("DxrustMaskLog"), None).unwrap();
        dx.set_log_draw_out_flag(true);
        if masked {
            dx.create_mask_screen().unwrap();
            dx.fill_mask_screen(true).unwrap();
        }
        clear(&dx, BACK);
        dx.printf_dx("AAAA").unwrap();
        dx.screen_flip().unwrap();
        screen(&dx)
    };
    let plain = show(false);
    assert!(plain.pixels.iter().any(|&pixel| pixel != BACK));
    assert_eq!(show(true), plain);
}

#[test]
fn 図形のマスクを組み合わせる() {
    let _lock = common::lock();
    let dx = init();
    // 説明文の例と同じ使い方。円の外側は描かない。
    let mut circle = Mask::new(100, 60).unwrap();
    circle.data_mut().fill(255);
    circle
        .base_image_mut()
        .draw_circle(50, 30, 25, ColorU8::new(0, 0, 0, 255), true);
    let inside = circle.clone();
    dx.create_mask_screen().unwrap();
    dx.fill_mask_screen(true).unwrap();
    // 重ならない位置に2つ描く。透過しないと、2つ目が1つ目を消す。
    dx.draw_mask(40, 50, &circle, MaskTransMode::White).unwrap();
    dx.draw_mask(100, 50, &circle, MaskTransMode::White)
        .unwrap();
    clear(&dx, BACK);
    fill_screen(&dx, RED);
    let covers = |x: u32, y: u32, left: u32| {
        let (Some(x), Some(y)) = (x.checked_sub(left), y.checked_sub(50)) else {
            return false;
        };
        x < 100 && y < 60 && inside.data()[(y * 100 + x) as usize] == 0
    };
    assert_pixels(&screen(&dx), |x, y| {
        if covers(x, y, 40) || covers(x, y, 100) {
            RED
        } else {
            BACK
        }
    });
}

#[test]
fn 画像の破棄は描いた結果を変えない() {
    let _lock = common::lock();
    let dx = init();
    let graph: Graph = opaque_graph(&dx, 1, &[GREEN]);
    set_mask_screen(&dx, pattern);
    clear(&dx, BACK);
    dx.draw_extend_graph(Rect::new(0, 0, 320, 240), &graph, false)
        .unwrap();
    drop(graph);
    assert_pixels(
        &screen(&dx),
        |x, y| {
            if pattern(x, y) == 0 { GREEN } else { BACK }
        },
    );
}

#[test]
fn 画像のマスクは一度に描く頂点が多くても一回だけ混ぜる() {
    let _lock = common::lock();
    let dx = init();
    let graph = alpha_graph(&dx, 1, &[[0, 0, 0, 102]]);
    dx.create_mask_screen().unwrap();
    dx.set_mask_screen_graph(Some(&graph)).unwrap();
    let triangle = |size| {
        [(0.0, 0.0), (size, 0.0), (0.0, size)].map(|(x, y)| Vertex2d {
            position: Vector::new(x, y, 0.0),
            rhw: 1.0,
            uv: (0.0, 0.0),
            diffuse: color(RED),
        })
    };
    // 1回の命令で描く頂点の上限は、三角形4096個。
    for num in [2, 4096, 4097, 9000] {
        // 最後の三角形だけが、画面の全体を覆う。
        let mut vertices = triangle(50.0).repeat(num - 1);
        vertices.extend(triangle(700.0));
        clear(&dx, BACK);
        dx.draw_polygon_2d(&vertices, None, false).unwrap();
        assert_mixed(&screen(&dx), |_, _| mix(BACK.map(f64::from), RED, 0.6));
    }
}

#[test]
fn 頂点バッファの描画にマスクが働く() {
    let _lock = common::lock();
    let dx = init();
    set_ortho_camera(&dx);
    let position = |(x, y)| {
        let VectorD { x, y, z } = ortho(x, y, 50.0);
        Vector::new(x as f32, y as f32, z as f32)
    };
    let vertices = [(10.0, 15.0), (300.0, 40.0), (60.0, 220.0)].map(|point| Vertex3d {
        position: position(point),
        normal: Vector::new(0.0, 0.0, -1.0),
        uv: (0.0, 0.0),
        diffuse: color(RED),
        specular: color([0; 4]),
    });
    let buffer = dx.create_vertex_buffer(3).unwrap();
    dx.set_vertex_buffer_data(0, &vertices, &buffer).unwrap();
    let indices = dx.create_index_buffer(3).unwrap();
    dx.set_index_buffer_data(0, &[0_u16, 1, 2], &indices)
        .unwrap();
    assert_masked(&dx, "頂点バッファ", || {
        dx.draw_polygon_3d_use_vertex_buffer(&buffer, None, false)
            .unwrap();
    });
    assert_masked(&dx, "索引バッファ", || {
        dx.draw_polygon_indexed_3d_use_vertex_buffer(&buffer, &indices, None, false)
            .unwrap();
    });

    // マスクにしている画像が描画先なら、エラーになる。
    let target = dx.make_screen(320, 240, true).unwrap();
    dx.set_mask_screen_graph(Some(&target)).unwrap();
    dx.set_draw_screen(&target).unwrap();
    assert_eq!(
        dx.draw_polygon_3d_use_vertex_buffer(&buffer, None, false),
        graphics_error(GraphicsError::DrawScreenInUse)
    );
}

#[test]
fn モデルの描画にマスクが働く() {
    let _lock = common::lock();
    let dx = init();
    set_ortho_camera(&dx);
    let points = [(10.0, 15.0), (300.0, 40.0), (60.0, 220.0)].map(|(x, y)| ortho(x, y, 50.0));
    let model = load(
        &dx,
        source(vec![polygon(0, &points)], vec![Material::default()]),
    );
    let draw = || dx.draw_model(&model).unwrap();
    assert_masked(&dx, "ライブラリのシェーダー", draw);

    // 2つ目の描画先には、マスクが働かない。
    let second = dx.make_screen(SCREEN.0, SCREEN.1, true).unwrap();
    dx.set_render_target_to_shader(1, Some(GraphSurface::from(&second)))
        .unwrap();
    dx.set_model_draw_mode(ModelDrawMode::NormalDepth);
    assert_masked(&dx, "法線と位置", draw);
    let second = read_back_graph(&dx, &second, 0).unwrap();
    // 深度は50なので、青は1になる。
    let is_drawn = |x, y| second.pixel(x, y)[2] == 255;
    assert!((40..100).all(|x| is_drawn(x, 60)) && !is_drawn(5, 60));
    dx.set_model_draw_mode(ModelDrawMode::Normal);
    dx.set_render_target_to_shader(1, None).unwrap();

    let vertex = vertex_shader(&dx, FULL_SCREEN);
    let pixel = pixel_shader(
        &dx,
        "
struct Output { float4 first : SV_Target0; float4 second : SV_Target1; };
Output main()
{
    Output output;
    output.first = 0.5;
    output.second = float4(0.0, 1.0, 0.0, 1.0);
    return output;
}",
    );
    dx.set_use_vertex_shader(Some(&vertex)).unwrap();
    dx.set_use_pixel_shader(Some(&pixel)).unwrap();
    let second = dx.make_screen(SCREEN.0, SCREEN.1, true).unwrap();
    dx.set_use_model_orig_shader(true);
    dx.set_render_target_to_shader(1, Some(GraphSurface::from(&second)))
        .unwrap();
    set_mask_screen(&dx, pattern);
    clear(&dx, BACK);
    draw();
    assert_pixels(&read_back_graph(&dx, &second, 0).unwrap(), |_, _| {
        [0, 255, 0, 255]
    });
    dx.set_render_target_to_shader(1, None).unwrap();
    for use_orig_shader in [true, false] {
        dx.set_use_model_orig_shader(use_orig_shader);
        assert_masked(&dx, "利用者のシェーダー", draw);
        // マスクにしている画像が描画先なら、エラーになる。
        let target = dx.make_screen(SCREEN.0, SCREEN.1, true).unwrap();
        dx.set_mask_screen_graph(Some(&target)).unwrap();
        dx.set_draw_screen(&target).unwrap();
        assert_eq!(
            dx.draw_model(&model),
            graphics_error(GraphicsError::DrawScreenInUse)
        );
        dx.set_mask_screen_graph(None).unwrap();
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        set_ortho_camera(&dx);
    }
}

#[test]
fn 前に描いた図形はモデルの描く範囲の外でも残る() {
    let _lock = common::lock();
    let dx = init();
    set_ortho_camera(&dx);
    let points = [(-9.0, -9.0), (400.0, -9.0), (400.0, 300.0), (-9.0, 300.0)]
        .map(|(x, y)| ortho(x, y, 50.0));
    let green = Material {
        diffuse: ColorF::new(0.0, 1.0, 0.0, 1.0),
        ..Default::default()
    };
    let model = load(&dx, source(vec![polygon(0, &points)], vec![green]));
    set_mask_screen(&dx, pattern);
    clear(&dx, BACK);
    // この図形は、モデルを描くときまで描かれない。
    fill_screen(&dx, RED);
    let area = Rect::new(0, 0, 100, 90);
    dx.set_draw_area(area);
    dx.draw_model(&model).unwrap();
    dx.set_draw_area_full();
    assert_pixels(&screen(&dx), |x, y| {
        if pattern(x, y) != 0 {
            BACK
        } else if area.contains_point((x as i32, y as i32)) {
            [0, 255, 0, 255]
        } else {
            RED
        }
    });
}

#[test]
fn 画像のマスクはモデルの全体に一回だけ混ぜる() {
    let _lock = common::lock();
    let dx = init();
    set_ortho_camera(&dx);
    let quad = |z: f64| {
        [(-9.0, -9.0), (400.0, -9.0), (400.0, 300.0), (-9.0, 300.0)].map(|(x, y)| ortho(x, y, z))
    };
    let material = |r: f32, g: f32| Material {
        diffuse: ColorF::new(r, g, 0.0, 1.0),
        ..Default::default()
    };
    // 奥の赤い面を、手前の緑の面が隠す。
    let meshes = vec![polygon(0, &quad(60.0)), polygon(1, &quad(40.0))];
    let materials = vec![material(1.0, 0.0), material(0.0, 1.0)];
    let model = load(&dx, source(meshes, materials));
    let mask = opaque_graph(&dx, 1, &[[128, 0, 0, 255]]);
    dx.create_mask_screen().unwrap();
    dx.set_mask_screen_graph(Some(&mask)).unwrap();
    dx.set_mask_screen_graph_use_channel(MaskChannel::Red)
        .unwrap();
    let vertex = vertex_shader(
        &dx,
        "
cbuffer Base : register(b1)
{
    float4 AntiViewportMatrix[4]; float4 Projection[4]; float4 View[3]; float4 World[3];
};
float4 main(float3 position : POSITION) : SV_Position
{
    float4 p = float4(position, 1.0);
    p = float4(dot(p, World[0]), dot(p, World[1]), dot(p, World[2]), 1.0);
    return float4(
        dot(p, Projection[0]), dot(p, Projection[1]), dot(p, Projection[2]), dot(p, Projection[3]));
}",
    );
    let pixel = pixel_shader(
        &dx,
        "
cbuffer Common : register(b0) { float4 Lights[42]; float4 Diffuse; };
float4 main() : SV_Target { return Diffuse; }",
    );
    dx.set_use_vertex_shader(Some(&vertex)).unwrap();
    dx.set_use_pixel_shader(Some(&pixel)).unwrap();
    for use_orig_shader in [false, true] {
        dx.set_use_model_orig_shader(use_orig_shader);
        clear(&dx, [0, 0, 200, 255]);
        dx.draw_box(
            Rect::new(0, 0, 100, 240),
            color([200, 0, 200, 255]),
            ShapeStyle::Fill,
        )
        .unwrap();
        dx.draw_model(&model).unwrap();
        let image = screen(&dx);
        // 描いた色と元の色を、マスクの値127/255と128/255の割合で混ぜる。
        let rate = 127.0 / 255.0;
        let mix = |drawn: [f64; 3], back: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|i| drawn[i] * rate + back[i] * (1.0 - rate))
        };
        let back = [0.0, 0.0, 200.0];
        let boxed = mix([200.0, 0.0, 200.0], back);
        for (x, back) in [(50, boxed), (200, back)] {
            let actual = image.pixel(x, 120);
            for (actual, expected) in actual.into_iter().zip(mix([0.0, 255.0, 0.0], back)) {
                // 8ビットへの丸めを、2回まで重ねる。
                let error = (f64::from(actual) - expected).abs();
                assert!(error <= 1.0, "{use_orig_shader} {x} {actual} {expected}");
            }
        }
    }
}

#[test]
fn マスク画面を消しても設定は残る() {
    let _lock = common::lock();
    let dx = init();
    let graph = alpha_graph(&dx, 1, &[[255, 0, 0, 0]]);
    dx.set_mask_reverse_effect_flag(true).unwrap();
    dx.create_mask_screen().unwrap();
    dx.delete_mask_screen().unwrap();
    dx.create_mask_screen().unwrap();
    clear(&dx, BACK);
    fill_screen(&dx, RED);
    assert_pixels(&screen(&dx), |_, _| BACK);
    dx.set_mask_screen_graph(Some(&graph)).unwrap();
    dx.set_mask_screen_graph_use_channel(MaskChannel::Red)
        .unwrap();
    dx.delete_mask_screen().unwrap();
    dx.create_mask_screen().unwrap();
    fill_screen(&dx, RED);
    assert_pixels(&screen(&dx), |_, _| RED);
}

#[test]
fn 広がったマスク画面でも描画先の範囲だけを取り出す() {
    let _lock = common::lock();
    let dx = init();
    dx.create_mask_screen().unwrap();
    let wide = dx.make_screen(400, 300, true).unwrap();
    dx.set_draw_screen(&wide).unwrap();
    dx.fill_mask_screen(true).unwrap();
    assert!(dx.mask_screen_data(Rect::new(0, 0, 400, 300)).is_ok());
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    for rect in [Rect::new(300, 0, 321, 5), Rect::new(0, 200, 5, 241)] {
        assert_eq!(
            dx.mask_screen_data(rect),
            image_error(ImageError::InvalidRect(rect))
        );
    }
}

#[test]
fn 改行を無視する設定で文字列を描く() {
    let _lock = common::lock();
    let dx = init();
    let _wide = WideFont::new("DxrustMaskLf", (600, 700));
    dx.change_font(Some("DxrustMaskLf"), None).unwrap();
    dx.create_mask_screen().unwrap();
    dx.draw_string_mask(10, 10, true, "AA").unwrap();
    let line = mask_screen(&dx);
    dx.fill_mask_screen(false).unwrap();
    dx.draw_string_mask(10, 10, true, "A\nA").unwrap();
    assert_ne!(mask_screen(&dx), line);
    dx.fill_mask_screen(false).unwrap();
    dx.set_font_ignore_lf_flag(true);
    dx.draw_string_mask(10, 10, true, "A\nA").unwrap();
    assert_eq!(mask_screen(&dx), line);
}

#[test]
fn 小数の大きさで分割する() {
    let _lock = common::lock();
    let dx = init();
    let blue = |x: u32, y: u32| (x * 20 + y) as u8;
    let pixels: Vec<Rgba> = (0..70).map(|i| [0, 0, blue(i % 10, i / 10), 255]).collect();
    let image = base_image(ColorData::XRGB8, 10, &pixels);
    let masks = dx
        .create_div_mask(&image, &GraphDivision::new_f(8, 4, 2, 2.5, 3.5))
        .unwrap();
    for (mask, i) in masks.iter().zip(0..8_u32) {
        assert_eq!(mask.size(), (2, 3));
        let (l, t) = ([0, 2, 5, 7][(i % 4) as usize], i / 4 * 3);
        assert_mask(mask, |x, y| blue(l + x, t + y));
    }
}

#[test]
fn ブレンド画像を使う描画にマスクが働く() {
    let _lock = common::lock();
    let dx = init();
    let texels: Vec<Rgba> = (0..64_u8)
        .map(|i| [i * 3, 255 - i * 2, 90, i * 4])
        .collect();
    let graph = alpha_graph(&dx, 8, &texels);
    let blend = alpha_graph(&dx, 8, &texels);
    let wipe = BlendGraph::new(
        &blend,
        BlendGraphType::Wipe {
            border: 100,
            range: 64,
        },
    );
    assert_masked(&dx, "合成", || {
        dx.draw_blend_graph(8, 5, &graph, true, &wipe).unwrap();
        dx.draw_box(Rect::new(2, 2, 50, 9), color(GREEN), ShapeStyle::Fill)
            .unwrap();
        dx.draw_blend_graph(13, 7, &graph, false, &wipe).unwrap();
    });
}

#[test]
fn zバッファへの描画にはマスクが働かない() {
    let _lock = common::lock();
    let dx = init();
    let draw = || {
        dx.clear_draw_screen_z_buffer().unwrap();
        dx.draw_to_z_buffer(WriteZMode::Mask, || {
            dx.draw_box(Rect::new(20, 10, 90, 50), color(RED), ShapeStyle::Fill)
        })
        .unwrap();
        read_back_z_buffer(&dx).unwrap().unwrap()
    };
    clear(&dx, BACK);
    let plain = draw();
    dx.create_mask_screen().unwrap();
    dx.fill_mask_screen(true).unwrap();
    assert_eq!(draw(), plain);
    assert_pixels(&screen(&dx), |_, _| BACK);
}

#[test]
fn 利用者のシェーダーに画像のマスクが働く() {
    let _lock = common::lock();
    let dx = init();
    let vertex = vertex_shader(&dx, FULL_SCREEN);
    let pixel = pixel_shader(
        &dx,
        "float4 main() : SV_Target { return float4(1.0, 0.0, 0.0, 1.0); }",
    );
    dx.set_use_vertex_shader(Some(&vertex)).unwrap();
    dx.set_use_pixel_shader(Some(&pixel)).unwrap();
    let graph = alpha_graph(&dx, 1, &[[0, 0, 0, 102]]);
    dx.create_mask_screen().unwrap();
    dx.set_mask_screen_graph(Some(&graph)).unwrap();
    for three_d in [false, true] {
        clear(&dx, BACK);
        draw_with_user_shader(&dx, 3, three_d).unwrap();
        assert_mixed(&screen(&dx), |_, _| {
            mix(BACK.map(f64::from), [255, 0, 0, 255], 0.6)
        });
    }
}

#[test]
fn 表画面でマスクが働く() {
    let _lock = common::lock();
    let dx = init();
    dx.set_draw_screen(DrawScreen::Front).unwrap();
    set_mask_screen(&dx, pattern);
    clear(&dx, BACK);
    fill_screen(&dx, RED);
    assert_pixels(
        &screen(&dx),
        |x, y| if pattern(x, y) == 0 { RED } else { BACK },
    );
}

#[test]
fn 画像のマスクは描画先の大きさと描く範囲によらず同じ位置で働く() {
    let _lock = common::lock();
    let dx = init();
    let texels: Vec<Rgba> = (0..40 * 30_u32)
        .map(|i| [0, 0, 0, pattern(i % 40, i / 40)])
        .collect();
    let graph = alpha_graph(&dx, 40, &texels);
    dx.create_mask_screen().unwrap();
    dx.set_mask_screen_graph(Some(&graph)).unwrap();
    let target = dx.make_screen(400, 70, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    dx.set_background_color(BACK[0], BACK[1], BACK[2], BACK[3]);
    dx.clear_draw_screen().unwrap();
    dx.set_draw_area(Rect::new(5, 6, 300, 60));
    fill_screen(&dx, RED);
    dx.set_draw_area_full();
    assert_mixed(&read_back_graph(&dx, &target, 0).unwrap(), |x, y| {
        let before = BACK.map(f64::from);
        if !((5..300).contains(&x) && (6..60).contains(&y)) {
            return before;
        }
        mix(
            before,
            RED,
            1.0 - f64::from(pattern(x.min(39), y.min(29))) / 255.0,
        )
    });
}

#[test]
fn 形式だけが違う描画先を続けて使う() {
    let _lock = common::lock();
    let dx = init();
    let one = make(
        &dx,
        ScreenOptions {
            channel_format: ChannelFormat::new(1, ChannelType::U8).unwrap(),
            ..Default::default()
        },
    );
    let four = make(
        &dx,
        ScreenOptions {
            alpha_channel: true,
            ..Default::default()
        },
    );
    dx.create_mask_screen().unwrap();
    dx.fill_mask_screen(false).unwrap();
    dx.draw_mask(0, 0, &mask(64, 32, pattern), MaskTransMode::None)
        .unwrap();
    for (graph, back, box_color) in [(&one, BACK, RED), (&four, [40, 90, 7, 200], GREEN)] {
        dx.set_draw_screen(graph).unwrap();
        dx.set_background_color(back[0], back[1], back[2], back[3]);
        dx.clear_draw_screen().unwrap();
        dx.draw_box(Rect::new(3, 4, 50, 20), color(box_color), ShapeStyle::Fill)
            .unwrap();
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_pixels(&read_back_graph(&dx, &four, 0).unwrap(), |x, y| {
        let inside = (3..50).contains(&x) && (4..20).contains(&y);
        if inside && pattern(x, y) == 0 {
            GREEN
        } else {
            [40, 90, 7, 200]
        }
    });
}

#[test]
fn 小さい描画先でマスク画面に書き込む() {
    let _lock = common::lock();
    let dx = init();
    dx.create_mask_screen().unwrap();
    let small = dx.make_screen(50, 30, true).unwrap();
    dx.set_draw_screen(&small).unwrap();
    dx.draw_mask(0, 0, &mask(320, 240, |_, _| 255), MaskTransMode::None)
        .unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_mask(
        &mask_screen(&dx),
        |x, y| if x < 50 && y < 30 { 255 } else { 0 },
    );
    dx.set_draw_screen(&small).unwrap();
    dx.fill_mask_screen(true).unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_mask(&mask_screen(&dx), |_, _| 255);
}

#[test]
fn マルチサンプルの描画先では描かなかった画素のサンプルを保つ() {
    let _lock = common::lock();
    let dx = init();
    let graph = make(
        &dx,
        ScreenOptions {
            alpha_channel: true,
            multi_sample: MultiSample {
                samples: 4,
                quality: 0,
            },
            ..Default::default()
        },
    );
    dx.set_draw_screen(&graph).unwrap();
    let triangle = |rgba| {
        dx.draw_triangle([(3, 2), (60, 9), (17, 29)], color(rgba), true)
            .unwrap()
    };
    let line = || dx.draw_line((0, 31), (63, 0), color(RED), 1).unwrap();
    let draw = |masked: bool| {
        dx.set_background_color(BACK[0], BACK[1], BACK[2], BACK[3]);
        dx.clear_draw_screen().unwrap();
        triangle(RED);
        if masked {
            dx.create_mask_screen().unwrap();
        }
        // 線を囲む範囲は全体だが、変えるのは線の画素だけ。
        line();
        dx.delete_mask_screen().unwrap();
        triangle(GREEN);
        read_back_graph(&dx, &graph, 0).unwrap()
    };
    let (plain, masked) = (draw(false), draw(true));
    dx.clear_draw_screen().unwrap();
    line();
    let lines = read_back_graph(&dx, &graph, 0).unwrap();
    for y in 0..32 {
        for x in 0..64 {
            if lines.pixel(x, y) == BACK {
                assert_eq!(masked.pixel(x, y), plain.pixel(x, y), "({x}, {y})");
            }
        }
    }
}
