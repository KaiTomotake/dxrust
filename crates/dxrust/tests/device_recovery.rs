//! グラフィックスデバイスを作り直す処理の試験。
//!
//! Direct3D 11には、デバイスを失わせる公開された関数がないため、`testing::lose_device`で、描画と表示の関数が
//! DXGIの文書にあるエラーを返したことにする。期待値は、原典の
//! `Graphics_RestoreOrChangeSetupGraphSystem`と`Graphics_Image_DefaultRestoreGraphFunction`の処理から決めた。

#![cfg(windows)]

mod common;

use std::{
    cell::{Cell, RefCell},
    mem::ManuallyDrop,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    rc::Rc,
};

use common::{
    TempDir,
    assert_pixels,
    device::{recover, references_after_recovery},
    graph::{Rgba, base_image, clear, color, screen},
    model,
    movie::Source,
    poster,
    scene::{self, ortho, set_ortho_camera},
    shader,
    window::{ColorWindow, bring_to_top, client_rect, handle, send, wait_screen},
};
use dxrust::{
    AlphaMasked,
    BaseImage,
    BlendGraph,
    BlendGraphType,
    ColorData,
    CompressedFormat,
    CoreError,
    DrawScreen,
    Dx,
    Error,
    FileError,
    FontOptions,
    Graph,
    GraphData,
    GraphDivision,
    GraphOptions,
    GraphSource,
    GraphSurface,
    GraphicsError,
    HandleType,
    KeyInputResult,
    Mask,
    MaskTransMode,
    MultiSample,
    OpenMovieOptions,
    PlayType,
    Rect,
    ScreenOptions,
    ShaderType,
    ShapeStyle,
    TextureFormat,
    TextureImage,
    Vector,
    Vertex3d,
    ZBufferBitDepth,
    testing::{
        Image,
        ManualSoundOutput,
        fail_device_rebuilds,
        flip_target_presentation,
        lose_device,
        presentation,
        read_back_compressed_graph,
        read_back_graph,
        read_back_graph_surface,
        read_back_shadow_map,
        read_back_z_buffer,
        set_message_hook,
        set_movie_clock,
        z_buffer_settings,
    },
    windows::{
        Win32::{
            Foundation::E_FAIL,
            Graphics::Dxgi::{
                DXGI_ERROR_DEVICE_HUNG,
                DXGI_ERROR_DEVICE_REMOVED,
                DXGI_ERROR_DEVICE_RESET,
                DXGI_ERROR_DRIVER_INTERNAL_ERROR,
            },
            UI::WindowsAndMessaging::{IsWindow, WM_ACTIVATE, WM_APP, WM_CLOSE, WM_SIZE},
        },
        core::HRESULT,
    },
};
use dxrust_model::{Material, SourceModel};

const BACK: Rgba = [9, 8, 7, 255];
const RED: Rgba = [200, 0, 40, 255];
const GREEN: Rgba = [10, 220, 30, 255];
const BLUE: Rgba = [40, 80, 120, 255];
const WHITE: Rgba = [255; 4];
const ZERO: Rgba = [0; 4];

fn init() -> Dx {
    common::builder().init().unwrap()
}

#[track_caller]
fn assert_lost<T: std::fmt::Debug>(result: Result<T, Error>, code: HRESULT) {
    match result {
        Err(Error::Graphics(GraphicsError::DeviceLost(error))) => assert_eq!(error.code(), code.0),
        result => panic!("{result:?}"),
    }
}

fn assert_graphics_error<T: std::fmt::Debug>(result: Result<T, Error>, expected: GraphicsError) {
    match result {
        Err(Error::Graphics(error)) => assert_eq!(error, expected),
        result => panic!("{result:?}"),
    }
}

/// 位置によって異なる不透明な色。
fn pattern(seed: u8) -> impl Fn(u32, u32) -> Rgba {
    move |x, y| [seed, (x * 30 + 5) as u8, (y * 40 + 3) as u8, 255]
}

/// `width`×`height`の、`pixel`の画素を並べた`ARGB8`の画像。
fn image(width: u32, height: u32, pixel: impl Fn(u32, u32) -> Rgba) -> BaseImage {
    let pixels: Vec<_> = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| pixel(x, y))
        .collect();
    base_image(ColorData::ARGB8, width, &pixels)
}

fn pattern_graph(dx: &Dx, seed: u8) -> Graph {
    dx.create_graph(&image(8, 6, pattern(seed)), &GraphOptions::default())
        .unwrap()
}

#[track_caller]
fn assert_graph(dx: &Dx, graph: &Graph, expected: impl Fn(u32, u32) -> Rgba) {
    assert_pixels(&read_back_graph(dx, graph, 0).unwrap(), expected);
}

/// 描画先が`expected`かを、大きさで確かめる。
#[track_caller]
fn assert_draws_to(dx: &Dx, expected: &Graph) {
    let DrawScreen::Graph(graph) = dx.draw_screen() else {
        panic!("{:?}", dx.draw_screen());
    };
    assert_eq!(dx.graph_size(&graph), dx.graph_size(expected));
}

#[test]
fn 描画と表示の失敗を区別してデバイスを作り直す() {
    let _lock = common::lock();
    let dx = init();
    for code in [
        DXGI_ERROR_DEVICE_REMOVED,
        DXGI_ERROR_DEVICE_RESET,
        DXGI_ERROR_DEVICE_HUNG,
        DXGI_ERROR_DRIVER_INTERNAL_ERROR,
    ] {
        let graph = pattern_graph(&dx, 1);
        lose_device(&dx, code).unwrap();
        // 頂点を送るときに失敗する。
        dx.draw_graph(0, 0, &graph, false).unwrap();
        assert_lost(dx.render_vertex(), code);
        assert_lost(dx.make_graph(4, 4), code);
        dx.screen_flip().unwrap();
        clear(&dx, BACK);
        dx.draw_graph(3, 2, &graph, false).unwrap();
        let expected = pattern(1);
        assert_pixels(&screen(&dx), |x, y| {
            if (3..11).contains(&x) && (2..8).contains(&y) {
                expected(x - 3, y - 2)
            } else {
                BACK
            }
        });
        dx.screen_flip().unwrap();
    }

    // デバイスが失われたことを示さないエラーでは、作り直さない。
    let calls = Rc::new(Cell::new(0));
    let count = Rc::clone(&calls);
    dx.set_graphics_device_lost_callback_function(move |_| count.set(count.get() + 1));
    lose_device(&dx, E_FAIL).unwrap();
    match dx.screen_flip() {
        Err(Error::Graphics(GraphicsError::Os(error))) => assert_eq!(error.code(), E_FAIL.0),
        result => panic!("{result:?}"),
    }
    assert_eq!(calls.get(), 0);
}

#[test]
fn 表示だけが失敗しても作り直す() {
    let _lock = common::lock();
    let dx = init();
    bring_to_top(handle(&dx));
    let user = image(320, 240, |_, _| RED);
    lose_device(&dx, DXGI_ERROR_DEVICE_RESET).unwrap();
    dx.screen_flip_user_screen_image(&user).unwrap();
    dx.screen_flip_user_screen_image(&user).unwrap();
    let client = client_rect(handle(&dx));
    let shown = wait_screen(client, |shown| shown.pixel(100, 100) == RED);
    assert_pixels(&shown, |_, _| RED);
}

#[test]
fn 画像の内容を作成元から戻す() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.0.join("image.png");
    let dx = init();
    dx.save_base_image_to_png(&path, &image(8, 6, pattern(1)), 6)
        .unwrap();
    let options = GraphOptions::default();
    let file = dx.load_graph(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let memory = dx.create_graph(&bytes, &options).unwrap();
    drop(bytes);
    let pixels = pattern_graph(&dx, 2);
    let masked = dx
        .create_graph(
            &AlphaMasked {
                image: image(8, 6, pattern(3)),
                alpha_mask: image(8, 6, |x, _| [(x * 16) as u8; 4]),
            },
            &options,
        )
        .unwrap();
    let copied = dx.derivation_graph(&file, Rect::new(2, 1, 6, 5)).unwrap();
    let divided = dx
        .create_div_graph(
            &image(8, 6, pattern(4)),
            &GraphDivision::new(4, 2, 2, 4, 3),
            &options,
        )
        .unwrap();
    let empty = dx.make_graph(8, 6).unwrap();
    let written = dx.make_graph(8, 6).unwrap();
    dx.blt_to_graph(&image(3, 2, pattern(5)), 4, 1, &written, &options)
        .unwrap();
    let replaced = pattern_graph(&dx, 6);
    dx.re_create_graph(&replaced, &image(8, 6, pattern(7)), &options)
        .unwrap();
    let before = |graph: &Graph| read_back_graph(&dx, graph, 0).unwrap();
    let graphs = [
        &file, &memory, &pixels, &masked, &empty, &written, &replaced,
    ];
    let images = graphs.map(before);
    assert_eq!(images[3].pixel(2, 0)[3], 32);
    clear(&dx, BACK);
    draw_all(&dx, &copied, &divided);
    let expected = screen(&dx);

    recover(&dx);
    for (graph, image) in graphs.into_iter().zip(&images) {
        assert_eq!(&before(graph), image);
    }
    clear(&dx, BACK);
    draw_all(&dx, &copied, &divided);
    assert_eq!(screen(&dx), expected);
    assert_eq!(dx.graph_num(), 7 + 1 + 4);

    fn draw_all(dx: &Dx, copied: &Graph, divided: &[Graph]) {
        dx.draw_graph(0, 0, copied, false).unwrap();
        for (i, graph) in divided.iter().enumerate() {
            dx.draw_graph(20 * (i as i32 + 1), 0, graph, false).unwrap();
        }
    }
}

#[test]
fn 一部に書き込んだ画素を順に重ねて戻す() {
    let _lock = common::lock();
    let dx = init();
    let options = GraphOptions::default();
    let graph = pattern_graph(&dx, 1);
    let blt = |seed, width, height, x, y| {
        dx.blt_to_graph(&image(width, height, pattern(seed)), x, y, &graph, &options)
            .unwrap();
    };
    blt(2, 3, 2, 1, 1);
    let duplicate = dx.derivation_graph(&graph, Rect::new(0, 0, 8, 6)).unwrap();
    blt(3, 4, 4, 2, 2);
    // 端からはみ出す部分は、書き込まれない。
    blt(4, 4, 4, 6, 4);
    let expected = |x: u32, y: u32| {
        if x >= 6 && y >= 4 {
            pattern(4)(x - 6, y - 4)
        } else if (2..6).contains(&x) && (2..6).contains(&y) {
            pattern(3)(x - 2, y - 2)
        } else if (1..4).contains(&x) && (1..3).contains(&y) {
            pattern(2)(x - 1, y - 1)
        } else {
            pattern(1)(x, y)
        }
    };
    assert_graph(&dx, &graph, expected);
    recover(&dx);
    assert_graph(&dx, &graph, expected);
    assert_graph(&dx, &duplicate, expected);

    // 作り直した後の書き込みも、次に戻す。
    blt(5, 2, 2, 0, 0);
    let expected = |x, y| {
        if x < 2 && y < 2 {
            pattern(5)(x, y)
        } else {
            expected(x, y)
        }
    };
    recover(&dx);
    assert_graph(&dx, &graph, expected);

    // 全体を書き込むと、前の作成元は要らない。
    blt(6, 8, 6, 0, 0);
    recover(&dx);
    assert_graph(&dx, &graph, pattern(6));
}

#[test]
fn ファイルを読み直す() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.0.join("image.png");
    let dx = init();
    let save = |image: &BaseImage, path: &Path| {
        dx.save_base_image_to_png(path, image, 6).unwrap();
    };
    save(&image(8, 6, pattern(1)), &path);
    let graph = dx.load_graph(&path).unwrap();
    let other = pattern_graph(&dx, 9);
    dx.fill_graph(&other, color(RED)).unwrap();
    assert_graph(&dx, &other, |_, _| RED);

    save(&image(8, 6, pattern(2)), &path);
    assert_graph(&dx, &graph, pattern(1));
    dx.reload_file_graph_all().unwrap();
    assert_graph(&dx, &graph, pattern(2));
    assert_graph(&dx, &other, pattern(9));

    // 大きさが違うと、エラーにして、内容を変えない。ほかの画像は戻す。
    save(&image(4, 6, pattern(3)), &path);
    dx.fill_graph(&other, color(RED)).unwrap();
    match dx.reload_file_graph_all() {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, "source"),
        result => panic!("{result:?}"),
    }
    assert_graph(&dx, &graph, pattern(2));
    assert_graph(&dx, &other, pattern(9));

    // ファイルがなければ、空の画像になり、描き続けられる。
    std::fs::remove_file(&path).unwrap();
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    match dx.screen_flip() {
        Err(Error::Core(CoreError::File(FileError::Open { .. }))) => {}
        result => panic!("{result:?}"),
    }
    assert_graph(&dx, &graph, |_, _| ZERO);
    assert_graph(&dx, &other, pattern(9));
    dx.screen_flip().unwrap();
}

/// 使うと失敗する作成元。
struct NoSource;

impl GraphSource for NoSource {
    fn graph_data(&self, _: &Dx, _: &GraphOptions) -> Result<GraphData, Error> {
        Err(CoreError::invalid_argument("source", "試験").into())
    }

    fn restore_source(
        &self,
        dx: &Dx,
        options: &GraphOptions,
    ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
        self.graph_data(dx, options).map(|_| None)
    }
}

/// 作成元を用意する設定、転送する位置、分割の仕方によらず、同じ内容に戻す。
#[test]
fn 作るときの設定と位置で戻す() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let options = GraphOptions {
        reverse: true,
        ..Default::default()
    };
    let created = dx.create_graph(&image(8, 6, pattern(1)), &options).unwrap();
    assert_graph(&dx, &created, |x, y| pattern(1)(7 - x, y));
    let replaced = pattern_graph(&dx, 2);
    dx.re_create_graph(&replaced, &image(8, 6, pattern(3)), &options)
        .unwrap();
    // ブレンド画像では、アルファマスクの作成元を使わない。
    let path = dir.0.join("image.png");
    dx.save_base_image_to_png(&path, &image(8, 6, pattern(4)), 6)
        .unwrap();
    let blend = dx
        .create_graph(
            &AlphaMasked {
                image: path,
                alpha_mask: NoSource,
            },
            &GraphOptions {
                blend_graph: true,
                ..Default::default()
            },
        )
        .unwrap();

    // 負の座標では、画像の途中から転送する。
    let options = GraphOptions::default();
    let moved = |seed, x, y| {
        let graph = pattern_graph(&dx, seed);
        dx.blt_to_graph(&image(8, 6, pattern(seed + 1)), x, y, &graph, &options)
            .unwrap();
        graph
    };
    let (negative, positive) = (moved(10, -2, -1), moved(20, 2, 1));
    assert_graph(&dx, &negative, |x, y| {
        if x < 6 && y < 5 {
            pattern(11)(x + 2, y + 1)
        } else {
            pattern(10)(x, y)
        }
    });

    // 1枚を分けた画像と、別々に作った画像の、どちらも分けた画像で置き換える。
    let division = GraphDivision::new(2, 2, 1, 4, 6);
    let sheet = dx
        .create_div_graph(&image(8, 6, pattern(30)), &division, &options)
        .unwrap();
    let cells = [31, 32].map(|seed| {
        dx.create_graph(&image(4, 6, pattern(seed)), &options)
            .unwrap()
    });
    let reversed = GraphOptions {
        reverse: true,
        ..Default::default()
    };
    // 作ったときと同じ分け方なら、1枚の全体を置き換える。
    for (graphs, seed, options) in [(&sheet[..], 33, &options), (&cells, 34, &reversed)] {
        dx.re_create_div_graph(graphs, &image(8, 6, pattern(seed)), &division, options)
            .unwrap();
    }
    assert_graph(&dx, &sheet[0], pattern(33));

    let graphs = [
        &created, &replaced, &blend, &negative, &positive, &sheet[0], &cells[0], &cells[1],
    ];
    let read = || graphs.map(|graph| read_back_graph(&dx, graph, 0).unwrap());
    let before = read();
    recover(&dx);
    assert_eq!(read(), before);
}

#[test]
fn 転送を重ねて全体を置き換えたら作成元を使わない() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.0.join("image.png");
    let dx = init();
    dx.save_base_image_to_png(&path, &image(8, 6, pattern(1)), 6)
        .unwrap();
    let graph = dx.load_graph(&path).unwrap();
    let options = GraphOptions::default();
    for (seed, x) in [(2, 0), (3, 2), (4, 4)] {
        dx.blt_to_graph(&image(4, 6, pattern(seed)), x, 0, &graph, &options)
            .unwrap();
    }
    std::fs::remove_file(&path).unwrap();
    recover(&dx);
    assert_graph(&dx, &graph, |x, y| match x {
        0..2 => pattern(2)(x, y),
        2..4 => pattern(3)(x - 2, y),
        _ => pattern(4)(x - 4, y),
    });
}

#[test]
fn ミップマップを作り直しキューブマップの一部を戻す() {
    let _lock = common::lock();
    let dx = init();
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            mip_levels: 3,
            ..Default::default()
        }),
        ..Default::default()
    };
    let graph = dx.create_graph(&image(8, 8, pattern(1)), &options).unwrap();
    let levels = || [0, 1, 2].map(|mip_map| read_back_graph(&dx, &graph, mip_map).unwrap());
    let before = levels();
    assert_ne!(before[2].pixel(0, 0), ZERO);

    let format = TextureFormat::Normal(ColorData::ARGB8);
    let cube = |size: u32, seed: usize| {
        let data = (0..(6 * size * size * 4) as usize)
            .map(|i| ((i + seed) % 251) as u8)
            .collect();
        TextureImage::new(format, size, size, 1, true, data).unwrap()
    };
    let options = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let cube_map = dx.create_graph(&cube(4, 0), &options).unwrap();
    dx.blt_to_graph(&cube(2, 100), 1, 1, &cube_map, &GraphOptions::default())
        .unwrap();
    let faces = || -> Vec<Vec<u8>> {
        (0..6)
            .map(|surface| {
                let image = read_back_graph_surface(&dx, &cube_map, surface, 0).unwrap();
                image.data().to_vec()
            })
            .collect()
    };
    let before_faces = faces();
    recover(&dx);
    assert_eq!(levels(), before);
    assert_eq!(faces(), before_faces);
}

#[test]
fn 先に描いたものは読み直す前の画像で描く() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.0.join("image.png");
    let dx = init();
    let save = |rgba| {
        dx.save_base_image_to_png(&path, &image(8, 6, |_, _| rgba), 6)
            .unwrap();
    };
    save(RED);
    let graph = dx.load_graph(&path).unwrap();
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &graph, false).unwrap();
    save(GREEN);
    dx.reload_file_graph_all().unwrap();
    dx.draw_graph(8, 0, &graph, false).unwrap();
    let shown = screen(&dx);
    assert_eq!([shown.pixel(3, 3), shown.pixel(11, 3)], [RED, GREEN]);
}

#[test]
fn 相対パスのファイルを読み直す() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    dx.save_base_image_to_png(dir.0.join("image.png"), &image(8, 6, pattern(1)), 6)
        .unwrap();
    let current = std::env::current_dir().unwrap();
    std::env::set_current_dir(&dir.0).unwrap();
    let graph = dx.load_graph("image.png").unwrap();
    std::env::set_current_dir(current).unwrap();
    recover(&dx);
    assert_graph(&dx, &graph, pattern(1));
}

/// 破棄されるときに、関数を呼ぶ作成元。
struct OnDrop(Rc<dyn Fn()>);

impl GraphSource for OnDrop {
    fn graph_data(&self, _: &Dx, _: &GraphOptions) -> Result<GraphData, Error> {
        Ok(image(8, 6, pattern(1)).into())
    }

    fn restore_source(
        &self,
        _: &Dx,
        _: &GraphOptions,
    ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
        Ok(Some(Rc::new(Self(Rc::clone(&self.0)))))
    }
}

impl Drop for OnDrop {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// 内容の作成元を破棄するときに、`on_drop`を呼ぶ画像。
fn on_drop_graph(dx: &Dx, on_drop: impl Fn() + 'static) -> Graph {
    let source = ManuallyDrop::new(OnDrop(Rc::new(on_drop)));
    dx.create_graph(&*source, &GraphOptions::default()).unwrap()
}

/// 終了処理の途中で利用者の作成元の破棄がpanicしても、後始末を終えてから伝える。
#[test]
fn 終了処理で作成元の破棄がpanicしても後始末を終える() {
    let _lock = common::lock();
    let settings: [fn(&Dx, &Graph); 3] = [
        |dx, graph| dx.set_mask_screen_graph(Some(graph)).unwrap(),
        |dx, graph| {
            // 作り直しを待っている設定。
            dx.set_mask_screen_graph(Some(graph)).unwrap();
            fail_device_rebuilds(dx, 1, None);
            lose_device(dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
            assert!(dx.screen_flip().is_err());
        },
        |dx, graph| {
            let font = dx.default_font_handle().unwrap();
            dx.add_font_image_to_handle(&font, 'A', graph, 0, 0, 8)
                .unwrap();
        },
    ];
    for set in settings {
        for ends in [false, true] {
            let dx = init();
            let window = handle(&dx);
            let graph = on_drop_graph(&dx, || panic!("試験"));
            set(&dx, &graph);
            drop(graph);
            let result = catch_unwind(AssertUnwindSafe(|| if ends { dx.end() } else { Ok(()) }));
            if ends {
                assert!(
                    matches!(result, Ok(Err(Error::CallbackPanicked { .. }))),
                    "{result:?}"
                );
            }
            // SAFETY: ハンドルが有効かを調べるだけである。
            assert!(!unsafe { IsWindow(Some(window)) }.as_bool());
        }
    }
}

#[test]
fn 作成元を破棄するときに関数を呼べる() {
    let _lock = common::lock();
    let dx = Rc::new(init());
    let drops = Rc::new(Cell::new(0));
    let model = model::load(&dx, model::source(vec![], vec![]));
    let make = |options: &GraphOptions| {
        let (weak, drops, model) = (Rc::downgrade(&dx), Rc::clone(&drops), model.clone());
        let source = ManuallyDrop::new(OnDrop(Rc::new(move || {
            let Some(dx) = weak.upgrade() else { return };
            // 作り直しの途中で破棄されたときだけ、失敗する。
            match dx.reload_file_graph_all() {
                Ok(()) | Err(Error::Graphics(GraphicsError::DeviceLost(_))) => {}
                result => panic!("{result:?}"),
            }
            assert!(!dx.use_mask_screen_flag());
            dx.model_texture_num(&model).unwrap();
            drops.set(drops.get() + 1);
        })));
        dx.create_graph(&*source, options).unwrap()
    };
    let options = GraphOptions::default();
    let graph = make(&options);
    let blt = |x| {
        dx.blt_to_graph(&image(4, 6, pattern(2)), x, 0, &graph, &options)
            .unwrap();
    };
    blt(0);
    assert_eq!(drops.get(), 0);
    blt(4);
    assert_eq!(drops.get(), 1);

    let graph = make(&options);
    dx.re_create_graph(&graph, &image(8, 6, pattern(3)), &options)
        .unwrap();
    assert_eq!(drops.get(), 2);

    // 設定だけが持つ画像は、設定を変えると破棄される。
    dx.set_mask_screen_graph(Some(&make(&options))).unwrap();
    dx.set_mask_screen_graph(None).unwrap();
    assert_eq!(drops.get(), 3);
    dx.add_model_texture_graph(&model, "texture", &make(&options), false)
        .unwrap();
    dx.set_model_texture_graph(&model, 0, &make(&options), false)
        .unwrap();
    assert_eq!(drops.get(), 4);
    dx.reset_model_texture_graph(&model, 0).unwrap();
    assert_eq!(drops.get(), 5);

    // 描画先だけが持つ画像は、作り直しの途中で破棄される。
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions::default()),
        ..Default::default()
    };
    let target = make(&options);
    dx.set_device_lost_delete_graph_flag(&target, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    drop(target);
    recover(&dx);
    assert_eq!(drops.get(), 6);
    assert!(matches!(dx.draw_screen(), DrawScreen::Back));
}

#[test]
fn 書き込んだ画素は作成元を読めなくても戻す() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let path = dir.0.join("image.png");
    let dx = init();
    dx.save_base_image_to_png(&path, &image(8, 6, pattern(1)), 6)
        .unwrap();
    let options = GraphOptions::default();
    let part = dx.load_graph(&path).unwrap();
    dx.blt_to_graph(&image(2, 2, pattern(2)), 1, 1, &part, &options)
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    // デバイスが失われていなければ、今の内容を変えない。
    let before = read_back_graph(&dx, &part, 0).unwrap();
    assert_eq!(before.pixel(0, 0), pattern(1)(0, 0));
    assert!(matches!(
        dx.reload_file_graph_all(),
        Err(Error::Core(CoreError::File(_)))
    ));
    assert_eq!(read_back_graph(&dx, &part, 0).unwrap(), before);

    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    assert!(matches!(
        dx.screen_flip(),
        Err(Error::Core(CoreError::File(_)))
    ));
    let expected = |x, y| {
        if (1..3).contains(&x) && (1..3).contains(&y) {
            pattern(2)(x - 1, y - 1)
        } else {
            ZERO
        }
    };
    assert_graph(&dx, &part, expected);
}

/// 値を用意しない、利用者の作成元。`restores`なら、後から読むための値も返す。
struct Counter {
    count: Rc<Cell<u32>>,
    restores: bool,
}

impl GraphSource for Counter {
    fn graph_data(&self, _: &Dx, _: &GraphOptions) -> Result<GraphData, Error> {
        self.count.set(self.count.get() + 1);
        Ok(image(8, 6, pattern(self.count.get() as u8)).into())
    }

    fn restore_source(
        &self,
        _: &Dx,
        _: &GraphOptions,
    ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
        Ok(self.restores.then(|| {
            let source: Rc<dyn GraphSource> = Rc::new(Self {
                count: Rc::clone(&self.count),
                restores: true,
            });
            source
        }))
    }
}

#[test]
fn 利用者の作成元は返した値で戻す() {
    let _lock = common::lock();
    let dx = init();
    for (restores, seed) in [(false, 1), (true, 2)] {
        let count = Rc::new(Cell::new(0));
        let source = Counter {
            count: Rc::clone(&count),
            restores,
        };
        let graph = dx.create_graph(&source, &GraphOptions::default()).unwrap();
        assert_graph(&dx, &graph, pattern(1));
        let whole = dx.derivation_graph(&graph, Rect::new(0, 0, 4, 4)).unwrap();
        recover(&dx);
        // テクスチャを共有する画像があっても、1回だけ読む。
        assert_eq!(count.get(), seed);
        assert_graph(&dx, &graph, pattern(seed as u8));
        drop(whole);
    }
}

#[test]
fn 圧縮形式とキューブマップとミップマップを戻す() {
    let _lock = common::lock();
    let dx = init();
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let size = TextureImage::data_size(format, 8, 4, 2, false).unwrap();
    let data = (1..=size).map(|i| i as u8).collect();
    let compressed = TextureImage::new(format, 8, 4, 2, false, data).unwrap();
    let compressed = dx
        .create_graph(&compressed, &GraphOptions::default())
        .unwrap();
    let data = (0..6 * 4 * 4 * 4).map(|i| (i % 251) as u8).collect();
    let format = TextureFormat::Normal(ColorData::ARGB8);
    let cube = TextureImage::new(format, 4, 4, 1, true, data).unwrap();
    let options = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let cube = dx.create_graph(&cube, &options).unwrap();
    let blocks =
        || [0, 1].map(|mip_map| read_back_compressed_graph(&dx, &compressed, 0, mip_map).unwrap());
    let before = blocks();
    let faces = || -> Vec<_> {
        (0..6)
            .map(|surface| read_back_graph_surface(&dx, &cube, surface, 0).unwrap())
            .collect()
    };
    let before_faces = faces();
    recover(&dx);
    assert_eq!(blocks(), before);
    assert_eq!(before[0][0], 1);
    assert!(
        faces()
            .iter()
            .zip(&before_faces)
            .all(|(actual, expected)| actual.data() == expected.data())
    );
}

#[test]
fn 描画先の設定を残す() {
    let _lock = common::lock();
    let dx = init();
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            multi_sample: MultiSample {
                samples: 4,
                quality: 0,
            },
            mip_levels: 3,
            z_buffer: Some(ZBufferBitDepth::Bit32),
            ..Default::default()
        }),
        ..Default::default()
    };
    let target = dx.make_graph_with_options(64, 32, &options).unwrap();
    let second = dx.make_graph_with_options(64, 32, &options).unwrap();
    dx.set_draw_screen(&target).unwrap();
    dx.set_render_target_to_shader(1, Some((&second).into()))
        .unwrap();
    dx.set_draw_area(Rect::new(4, 5, 30, 20));
    let settings = z_buffer_settings(&dx).unwrap();
    clear(&dx, RED);

    recover(&dx);
    assert_draws_to(&dx, &target);
    assert_eq!(dx.draw_screen_size(), (64, 32));
    assert_eq!(dx.draw_area(), Rect::new(4, 5, 30, 20));
    assert_eq!(z_buffer_settings(&dx).unwrap(), settings);
    // 描いた内容は戻らない。
    assert_graph(&dx, &target, |_, _| [0, 0, 0, 255]);
    clear(&dx, GREEN);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_graph(&dx, &target, |_, _| GREEN);
    // 小さいミップマップも作り直す。
    assert_pixels(&read_back_graph(&dx, &target, 2).unwrap(), |_, _| GREEN);
    // 2つ目の描画先も塗られる。
    assert_graph(&dx, &second, |_, _| GREEN);

    // 小さいミップマップを描画先にしていても、同じミップマップに描き続ける。
    dx.set_render_target_to_shader(1, None).unwrap();
    dx.set_draw_screen(GraphSurface {
        mip_level: 1,
        ..(&target).into()
    })
    .unwrap();
    recover(&dx);
    assert_eq!(dx.draw_screen_size(), (32, 16));
    clear(&dx, BLUE);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_pixels(&read_back_graph(&dx, &target, 1).unwrap(), |_, _| BLUE);
    assert_graph(&dx, &target, |_, _| [0, 0, 0, 255]);
}

#[test]
fn zバッファの設定を残す() {
    let _lock = common::lock();
    let dx = init();
    let options = |z_buffer| GraphOptions {
        draw_valid: Some(ScreenOptions {
            z_buffer,
            ..Default::default()
        }),
        ..Default::default()
    };
    // 作った後で変えた、専用のZバッファの設定に従う。
    let target = dx
        .make_graph_with_options(64, 32, &options(Some(ZBufferBitDepth::Bit16)))
        .unwrap();
    dx.set_draw_screen(&target).unwrap();
    let bit_depth = || z_buffer_settings(&dx).unwrap().map(|(depth, _)| depth);
    assert_eq!(bit_depth(), Some(ZBufferBitDepth::Bit16));
    for setting in [Some(ZBufferBitDepth::Bit32), None] {
        dx.set_use_graph_z_buffer(&target, setting).unwrap();
        assert_eq!(bit_depth(), setting);
        recover(&dx);
        assert_eq!(bit_depth(), setting);
    }

    // `set_draw_z_buffer`のZバッファを使い続ける。
    let z_graph = dx
        .make_graph_with_options(320, 240, &options(Some(ZBufferBitDepth::Bit32)))
        .unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    let screen_depth = bit_depth();
    assert_ne!(screen_depth, Some(ZBufferBitDepth::Bit32));
    dx.set_draw_z_buffer(Some(&z_graph)).unwrap();
    recover(&dx);
    assert_eq!(bit_depth(), Some(ZBufferBitDepth::Bit32));
    dx.set_draw_z_buffer(None).unwrap();
    assert_eq!(bit_depth(), screen_depth);
    let depths = read_back_z_buffer(&dx).unwrap().unwrap();
    assert!(depths.iter().all(|&depth| depth == depths[0]));
}

/// さまざまな機能で描いた画面が、作り直した後も同じになることを確かめる。
#[test]
fn ハンドルの内容と設定を残す() {
    let _lock = common::lock();
    let dx = init();
    clear(&dx, BACK);
    let references = references_after_recovery(&dx);
    dx.end().unwrap();

    let dx = init();
    set_ortho_camera(&dx);
    dx.setup_camera_ortho(240.0).unwrap();
    let font = dx
        .create_font_to_handle(&FontOptions {
            size: 20,
            ..Default::default()
        })
        .unwrap();
    let shadow_map = dx.make_shadow_map(32, 32).unwrap();
    let vertices: Vec<_> = [
        (100.0, 100.0),
        (140.0, 100.0),
        (100.0, 140.0),
        (140.0, 140.0),
    ]
    .map(|(x, y)| Vertex3d {
        position: Vector::new(x - 160.0, 120.0 - y, 10.0),
        normal: Vector::new(0.0, 0.0, -1.0),
        uv: (0.0, 0.0),
        diffuse: color(GREEN),
        specular: color(ZERO),
    })
    .into();
    let vertex_buffer = dx.create_vertex_buffer(4).unwrap();
    dx.set_vertex_buffer_data(0, &vertices, &vertex_buffer)
        .unwrap();
    let index_buffer = dx.create_index_buffer(6).unwrap();
    dx.set_index_buffer_data(0, &[0_u16, 1, 2, 2, 1, 3], &index_buffer)
        .unwrap();
    let blended = pattern_graph(&dx, 200);
    let graph = pattern_graph(&dx, 100);
    dx.set_blend_graph(Some(&BlendGraph::new(
        &blended,
        BlendGraphType::Normal { ratio: 128 },
    )))
    .unwrap();
    dx.create_mask_screen().unwrap();
    dx.draw_mask(
        210,
        10,
        &Mask::from_data(2, 1, vec![255, 255]).unwrap(),
        MaskTransMode::None,
    )
    .unwrap();
    dx.set_use_lighting(false);

    let draw = || {
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &graph, false).unwrap();
        dx.draw_string_to_handle(10, 30, "Aあ", color(WHITE), &font)
            .unwrap();
        dx.draw_string(60, 30, "B", color(RED)).unwrap();
        dx.draw_box(Rect::new(200, 0, 230, 20), color(BLUE), ShapeStyle::Fill)
            .unwrap();
        dx.draw_circle_aa((260.0, 60.0), 20.0, 30, 0.0, color(RED), ShapeStyle::Fill)
            .unwrap();
        dx.draw_polygon_indexed_3d_use_vertex_buffer(&vertex_buffer, &index_buffer, None, false)
            .unwrap();
        screen(&dx)
    };
    let expected = draw();
    assert_eq!(expected.pixel(110, 110), GREEN);
    assert_eq!(expected.pixel(211, 10), BACK);
    assert_eq!(expected.pixel(212, 10), BLUE);
    let lit = |image: &Image| {
        (10..60)
            .flat_map(|x| (30..55).map(move |y| (x, y)))
            .filter(|&(x, y)| image.pixel(x, y) == WHITE)
            .count()
    };
    assert!(lit(&expected) > 10);

    dx.shadow_map_draw(&shadow_map, || {
        dx.draw_polygon_indexed_3d_use_vertex_buffer(&vertex_buffer, &index_buffer, None, false)
    })
    .unwrap();
    assert!(
        dx.shadow_map_view_projection_matrix(&shadow_map)
            .unwrap()
            .is_some()
    );
    for _ in 0..2 {
        recover(&dx);
        assert_eq!(draw(), expected);
        // シャドウマップは、作ったときの状態に戻る。
        assert_eq!(
            dx.shadow_map_view_projection_matrix(&shadow_map).unwrap(),
            None
        );
        let depths = read_back_shadow_map(&dx, &shadow_map).unwrap();
        assert!(depths.iter().all(|&depth| depth == 0.0));
    }
    // 前のデバイスのものを残さない。
    assert_eq!(references_after_recovery(&dx), references);
}

#[test]
fn シェーダーと定数バッファを作り直す() {
    let _lock = common::lock();
    let dx = init();
    const SOURCE: &str = "
        cbuffer Constant : register(b3) { float4 scale; };
        Texture2D image : register(t0);
        SamplerState image_sampler : register(s0);
        float4 main(float4 position : SV_Position) : SV_Target0 {
            return image.Load(int3(0, 0, 0)) * scale;
        }";
    shader::use_pixel_shader(&dx, SOURCE);
    let _buffer = shader::set_constant(&dx, ShaderType::Pixel, 3, [0.5, 1.0, 1.0, 1.0]);
    let graph = dx
        .create_graph(&image(1, 1, |_, _| WHITE), &GraphOptions::default())
        .unwrap();
    dx.set_use_texture_to_shader(0, Some(&graph)).unwrap();
    let draw = || {
        clear(&dx, BACK);
        shader::draw(&dx);
        screen(&dx)
    };
    let expected = draw();
    assert_eq!(expected.pixel(10, 10), [128, 255, 255, 255]);
    recover(&dx);
    assert_eq!(draw(), expected);

    // 捨てた画像は、シェーダーの設定から外れる。
    dx.set_device_lost_delete_graph_flag(&graph, true).unwrap();
    recover(&dx);
    assert_eq!(draw().pixel(10, 10)[0], 0);
}

#[test]
fn 関数を順に呼ぶ() {
    let _lock = common::lock();
    let dx = init();
    let graph = pattern_graph(&dx, 1);
    let events = Rc::new(RefCell::new(Vec::new()));
    let is_restored = |dx: &Dx, graph: &Graph| read_back_graph(dx, graph, 0).unwrap().pixel(0, 0);

    assert!(!dx.valid_restore_graph_callback());
    let log = Rc::clone(&events);
    dx.set_graphics_device_lost_callback_function(move |dx| {
        // まだ作り直していない。
        assert_lost(dx.make_graph(1, 1), DXGI_ERROR_DEVICE_HUNG);
        // 中で作り直すことはできない。
        assert_graphics_error(dx.restore_graph_system(), GraphicsError::DeviceInUse);
        log.borrow_mut().push("lost".to_owned());
    });
    let (log, target) = (Rc::clone(&events), graph.clone());
    dx.set_graphics_device_restore_callback_function(move |dx| {
        assert_eq!(is_restored(dx, &target), pattern(1)(0, 0));
        assert_graphics_error(dx.restore_graph_system(), GraphicsError::DeviceInUse);
        log.borrow_mut().push("restore".to_owned());
        Ok(())
    });
    lose_device(&dx, DXGI_ERROR_DEVICE_HUNG).unwrap();
    dx.screen_flip().unwrap();
    assert_eq!(events.take(), ["lost", "restore"]);

    // 画像の内容を戻す関数を設定すると、既定の処理の代わりになる。
    let (log, target) = (Rc::clone(&events), graph.clone());
    dx.set_restore_graph_callback(move |dx| {
        assert_eq!(is_restored(dx, &target), ZERO);
        log.borrow_mut().push("graph".to_owned());
        dx.reload_file_graph_all()
    });
    assert!(dx.valid_restore_graph_callback());
    lose_device(&dx, DXGI_ERROR_DEVICE_HUNG).unwrap();
    dx.screen_flip().unwrap();
    assert_eq!(events.take(), ["lost", "graph", "restore"]);

    // 関数だけを呼べる。
    dx.fill_graph(&graph, color(ZERO)).unwrap();
    dx.run_restore_graph_callback().unwrap();
    assert_eq!(events.take(), ["graph"]);
    assert_graph(&dx, &graph, pattern(1));

    // 解除すると、既定の処理に戻る。
    dx.clear_restore_graph_callback();
    dx.clear_graphics_device_lost_callback_function();
    dx.clear_graphics_device_restore_callback_function();
    assert!(!dx.valid_restore_graph_callback());
    recover(&dx);
    assert!(events.take().is_empty());
    assert_graph(&dx, &graph, pattern(1));
    dx.fill_graph(&graph, color(ZERO)).unwrap();
    dx.run_restore_graph_callback().unwrap();
    assert_graph(&dx, &graph, pattern(1));
    drop(graph);
    dx.end().unwrap();
}

#[test]
fn 関数のエラーを返しても描き続けられる() {
    let _lock = common::lock();
    let dx = init();
    let graph = pattern_graph(&dx, 1);
    let called = Rc::new(Cell::new(false));
    let flag = Rc::clone(&called);
    dx.set_restore_graph_callback(|_| Err(CoreError::invalid_argument("graph", "試験").into()));
    dx.set_graphics_device_restore_callback_function(move |_| {
        flag.set(true);
        Err(CoreError::invalid_argument("restore", "試験").into())
    });
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    match dx.screen_flip() {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, "graph"),
        result => panic!("{result:?}"),
    }
    assert!(called.get());
    assert_graph(&dx, &graph, |_, _| ZERO);
    dx.clear_restore_graph_callback();
    match dx.restore_graph_system() {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, "restore"),
        result => panic!("{result:?}"),
    }
    assert_graph(&dx, &graph, pattern(1));
    dx.screen_flip().unwrap();
}

#[test]
fn 作り直しに失敗したら次の表示でもう一度作り直す() {
    let _lock = common::lock();
    let dx = init();
    let graph = pattern_graph(&dx, 1);
    let target = dx.make_screen(50, 40, false).unwrap();
    dx.set_draw_screen(&target).unwrap();
    dx.create_mask_screen().unwrap();
    dx.set_use_mask_screen_flag(true).unwrap();
    let calls = Rc::new(Cell::new((0, 0)));
    let count = Rc::clone(&calls);
    dx.set_graphics_device_lost_callback_function(move |_| {
        count.set((count.get().0 + 1, count.get().1));
    });
    let count = Rc::clone(&calls);
    dx.set_graphics_device_restore_callback_function(move |_| {
        count.set((count.get().0, count.get().1 + 1));
        Ok(())
    });
    for handle_num in [None, Some(0), Some(1)] {
        calls.set((0, 0));
        fail_device_rebuilds(&dx, 2, handle_num);
        lose_device(&dx, DXGI_ERROR_DEVICE_RESET).unwrap();
        assert_lost(dx.screen_flip(), DXGI_ERROR_DEVICE_REMOVED);
        assert_eq!(calls.get(), (1, 0));
        // 作り直すまで、描画の関数は、最初の原因を返す。設定の関数は使える。
        assert_lost(dx.draw_graph(0, 0, &graph, false), DXGI_ERROR_DEVICE_RESET);
        assert_lost(dx.make_graph(1, 1), DXGI_ERROR_DEVICE_RESET);
        assert_lost(dx.reload_file_graph_all(), DXGI_ERROR_DEVICE_RESET);
        assert_lost(dx.direct3d11_device(), DXGI_ERROR_DEVICE_RESET);
        assert_lost(dx.refresh_dxlib_direct3d_setting(), DXGI_ERROR_DEVICE_RESET);
        assert!(!dx.not_draw_flag());
        assert_eq!(dx.graph_size(&graph).unwrap(), (8, 6));
        // 捨てた画像と取り違えない。
        assert_lost(
            dx.graph_id3d11_render_target_view(&target),
            DXGI_ERROR_DEVICE_RESET,
        );
        assert_lost(dx.set_draw_z_buffer(Some(&target)), DXGI_ERROR_DEVICE_RESET);
        assert_lost(
            dx.set_use_graph_z_buffer(&target, None),
            DXGI_ERROR_DEVICE_RESET,
        );
        assert_lost(
            dx.copy_graph_z_buffer_image(&target, &target),
            DXGI_ERROR_DEVICE_RESET,
        );
        // 残している設定を返す。
        assert!(dx.check_draw_valid_graph(&target).unwrap());
        assert!(!dx.check_draw_valid_graph(&graph).unwrap());
        assert_draws_to(&dx, &target);
        assert_eq!(dx.draw_screen_size(), (50, 40));
        assert!(dx.use_mask_screen_flag());
        assert!(dx.process_message().unwrap());
        assert_lost(dx.restore_graph_system(), DXGI_ERROR_DEVICE_REMOVED);
        dx.screen_flip().unwrap();
        assert_eq!(calls.get(), (1, 1));
        assert_graph(&dx, &graph, pattern(1));
        assert_draws_to(&dx, &target);
        assert_eq!(dx.draw_screen_size(), (50, 40));
    }
}

#[test]
fn 画像を戻す関数の中で画面を表示する() {
    let _lock = common::lock();
    let dx = init();
    bring_to_top(handle(&dx));
    let graph = pattern_graph(&dx, 1);
    let calls = Rc::new(Cell::new(0));
    let count = Rc::clone(&calls);
    dx.set_restore_graph_callback(move |dx| {
        count.set(count.get() + 1);
        clear(dx, BLUE);
        if count.get() == 2 {
            // 戻している途中で、もう一度失われる。
            lose_device(dx, DXGI_ERROR_DEVICE_RESET).unwrap();
        }
        dx.screen_flip()?;
        dx.reload_file_graph_all()
    });
    recover(&dx);
    assert_eq!(calls.get(), 1);
    assert_graph(&dx, &graph, pattern(1));
    let shown = wait_screen(client_rect(handle(&dx)), |shown| shown.pixel(9, 9) == BLUE);
    assert_eq!(shown.pixel(9, 9), BLUE);

    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    assert_lost(dx.screen_flip(), DXGI_ERROR_DEVICE_RESET);
    assert_eq!(calls.get(), 2);
    dx.screen_flip().unwrap();
    assert_eq!(calls.get(), 3);
    assert_graph(&dx, &graph, pattern(1));
}

/// 画面の大きさを変える途中で呼ばれる利用者の関数が、デバイスを作り直しても、新しいデバイスの画面を使う。
#[test]
fn 画面の大きさを変える途中で作り直す() {
    let _lock = common::lock();
    let dx = Rc::new(init());
    let weak = Rc::downgrade(&dx);
    let calls = Rc::new(Cell::new(0));
    let count = Rc::clone(&calls);
    dx.set_hook_win_proc(move |_, message, _, _| {
        if message == WM_SIZE
            && let Some(dx) = weak.upgrade()
        {
            dx.restore_graph_system().unwrap();
            count.set(count.get() + 1);
        }
        None
    });
    dx.set_draw_area(Rect::new(1, 2, 3, 4));
    dx.set_graph_mode(400, 300).unwrap();
    assert!(calls.get() > 0);
    assert_eq!(dx.draw_area(), Rect::new(0, 0, 400, 300));
    clear(&dx, RED);
    let shown = screen(&dx);
    assert_eq!(shown.pixel(399, 299), RED);
    let back = dx.direct3d11_back_buffer_texture2d().unwrap();
    // SAFETY: 引数はなく、テクスチャは有効である。
    let owner = unsafe { back.GetDevice() }.unwrap();
    assert_eq!(owner, dx.direct3d11_device().unwrap());
    dx.clear_hook_win_proc();
}

#[test]
fn 作り直せないまま終了できる() {
    let _lock = common::lock();
    let dx = init();
    let graph = pattern_graph(&dx, 1);
    fail_device_rebuilds(&dx, 1, None);
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    assert!(dx.screen_flip().is_err());
    dx.end().unwrap();
    drop(graph);
    // 同じように、もう一度初期化できる。
    let dx = init();
    dx.screen_flip().unwrap();
}

#[test]
fn 描画の途中では作り直さない() {
    let _lock = common::lock();
    let dx = init();
    let shadow_map = dx.make_shadow_map(16, 16).unwrap();
    dx.set_shadow_map_draw_area(
        &shadow_map,
        Vector::new(0.0_f32, 0.0, 0.0),
        Vector::new(1.0, 1.0, 1.0),
    )
    .unwrap();
    dx.shadow_map_draw(&shadow_map, || {
        assert_graphics_error(dx.restore_graph_system(), GraphicsError::ShadowMapDrawing);
        Ok(())
    })
    .unwrap();

    // 描画の設定を変える途中で、利用者の作成元が破棄される。
    let dx = Rc::new(dx);
    let calls = Rc::new(Cell::new(0));
    let (weak, count) = (Rc::downgrade(&dx), Rc::clone(&calls));
    let graph = on_drop_graph(&dx, move || {
        let Some(dx) = weak.upgrade() else { return };
        assert_graphics_error(dx.restore_graph_system(), GraphicsError::DeviceInUse);
        // 失われていても、描画の途中では作り直さず、失われたことを返す。
        lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
        assert_lost(dx.screen_flip(), DXGI_ERROR_DEVICE_REMOVED);
        count.set(count.get() + 1);
    });
    dx.set_mask_screen_graph(Some(&graph)).unwrap();
    drop(graph);
    dx.set_mask_screen_graph(None).unwrap();
    assert_eq!(calls.get(), 1);
    dx.screen_flip().unwrap();
    clear(&dx, RED);
    assert_eq!(screen(&dx).pixel(0, 0), RED);

    drop((shadow_map, dx));
    let dx = common::builder().not_draw(true).init().unwrap();
    assert_graphics_error(dx.restore_graph_system(), GraphicsError::Disabled);
    assert_graphics_error(dx.reload_file_graph_all(), GraphicsError::Disabled);
    assert_graphics_error(dx.run_restore_graph_callback(), GraphicsError::Disabled);
    assert!(dx.not_draw_flag());
}

#[test]
fn 失われていなくても作り直す() {
    let _lock = common::lock();
    let dx = init();
    let graph = pattern_graph(&dx, 1);
    clear(&dx, RED);
    dx.restore_graph_system().unwrap();
    assert_graph(&dx, &graph, pattern(1));
    assert_pixels(&screen(&dx), |_, _| ZERO);
    clear(&dx, GREEN);
    dx.screen_flip().unwrap();
}

#[test]
fn 設定した画像を捨てる() {
    let _lock = common::lock();
    let dx = init();
    let kept = pattern_graph(&dx, 1);
    let deleted = pattern_graph(&dx, 2);
    let part = dx
        .derivation_graph(&deleted, Rect::new(0, 0, 4, 4))
        .unwrap();
    let flag = Rc::new(Cell::new(true));
    let part_flag = Rc::new(Cell::new(true));
    dx.set_graph_lost_flag(&deleted, Some(Rc::clone(&flag)))
        .unwrap();
    dx.set_graph_lost_flag(&part, Some(Rc::clone(&part_flag)))
        .unwrap();
    assert!(!flag.get() && !part_flag.get());
    dx.set_device_lost_delete_graph_flag(&kept, true).unwrap();
    dx.set_device_lost_delete_graph_flag(&kept, false).unwrap();
    dx.set_device_lost_delete_graph_flag(&deleted, true)
        .unwrap();
    assert_eq!(dx.handle_num(HandleType::Graph), 3);

    recover(&dx);
    assert!(flag.get() && !part_flag.get());
    assert_eq!(dx.handle_num(HandleType::Graph), 2);
    assert_eq!(dx.graph_num(), 2);
    assert_graph(&dx, &kept, pattern(1));
    let gone = || GraphicsError::GraphDeleted;
    assert_graphics_error(dx.draw_graph(0, 0, &deleted, false), gone());
    assert_graphics_error(dx.graph_size(&deleted), gone());
    assert_graphics_error(
        dx.set_device_lost_delete_graph_flag(&deleted, false),
        gone(),
    );
    assert_graphics_error(dx.set_graph_lost_flag(&deleted, None), gone());
    assert_graphics_error(dx.set_draw_screen(&deleted), gone());
    // テクスチャを共有する画像は残る。
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &part, false).unwrap();
    assert_eq!(screen(&dx).pixel(3, 3), pattern(2)(3, 3));
    dx.screen_flip().unwrap();
}

#[test]
fn 画像を破棄したことを知らせる() {
    let _lock = common::lock();
    let dx = init();
    let graph = pattern_graph(&dx, 1);
    let (first, second) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(true)));
    dx.set_graph_lost_flag(&graph, Some(Rc::clone(&first)))
        .unwrap();
    assert!(!first.get());
    dx.set_graph_lost_flag(&graph, Some(Rc::clone(&second)))
        .unwrap();
    let copy = graph.clone();
    drop(graph);
    assert!(!second.get());
    recover(&dx);
    assert!(!second.get());
    drop(copy);
    assert!(second.get() && !first.get());

    let graph = pattern_graph(&dx, 1);
    dx.set_graph_lost_flag(&graph, Some(Rc::clone(&first)))
        .unwrap();
    dx.set_graph_lost_flag(&graph, None).unwrap();
    drop(graph);
    assert!(!first.get());

    let graph = pattern_graph(&dx, 1);
    dx.end().unwrap();
    let dx = init();
    assert!(matches!(
        dx.set_graph_lost_flag(&graph, None),
        Err(Error::HandleOwnerMismatch)
    ));
    assert!(matches!(
        dx.set_device_lost_delete_graph_flag(&graph, true),
        Err(Error::HandleOwnerMismatch)
    ));
}

#[test]
fn 捨てた画像を設定から外す() {
    let _lock = common::lock();
    let dx = init();
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions::default()),
        ..Default::default()
    };
    let make = || {
        let graph = dx.make_graph_with_options(64, 32, &options).unwrap();
        dx.set_device_lost_delete_graph_flag(&graph, true).unwrap();
        graph
    };
    let source = pattern_graph(&dx, 1);
    clear(&dx, BACK);
    dx.draw_graph(70, 50, &source, false).unwrap();
    dx.draw_box(Rect::new(100, 100, 110, 110), color(RED), ShapeStyle::Fill)
        .unwrap();
    let triangle = || {
        // 既定のカメラで画面に映る、3Dの図形。
        let [a, b, c] =
            [(200.0, 60.0), (260.0, 60.0), (200.0, 160.0)].map(|(x, y)| Vector::new(x, y, 0.0_f32));
        dx.draw_triangle_3d(a, b, c, color(GREEN), true).unwrap();
    };
    dx.set_use_lighting(false);
    triangle();
    let expected = screen(&dx);
    assert_eq!(expected.pixel(210, 170), GREEN);

    let (target, second, blend, mask, z_buffer) = (make(), make(), make(), make(), make());
    dx.set_draw_screen(&target).unwrap();
    dx.set_render_target_to_shader(1, Some((&second).into()))
        .unwrap();
    dx.set_blend_graph(Some(&BlendGraph::new(
        &blend,
        BlendGraphType::Normal { ratio: 128 },
    )))
    .unwrap();
    dx.create_mask_screen().unwrap();
    dx.set_mask_screen_graph(Some(&mask)).unwrap();
    dx.set_draw_z_buffer(Some(&z_buffer)).unwrap();
    dx.set_draw_area(Rect::new(0, 0, 5, 5));
    // 1回失敗して、作り直す前に、捨てる画像を増やしても、外れる。
    fail_device_rebuilds(&dx, 1, None);
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    assert!(dx.screen_flip().is_err());
    dx.screen_flip().unwrap();

    assert!(matches!(dx.draw_screen(), DrawScreen::Back));
    assert_eq!(dx.draw_area(), Rect::new(0, 0, 320, 240));
    clear(&dx, BACK);
    dx.draw_graph(70, 50, &source, false).unwrap();
    dx.draw_box(Rect::new(100, 100, 110, 110), color(RED), ShapeStyle::Fill)
        .unwrap();
    triangle();
    assert_eq!(screen(&dx), expected);

    // `set_draw_screen`と同じく、描く範囲を戻さない設定に従う。
    dx.set_use_set_draw_screen_setting_reset(false);
    let target = make();
    dx.set_draw_screen(&target).unwrap();
    dx.set_draw_area(Rect::new(0, 0, 5, 5));
    recover(&dx);
    assert!(matches!(dx.draw_screen(), DrawScreen::Back));
    assert_eq!(dx.draw_area(), Rect::new(0, 0, 5, 5));
}

/// 描く範囲とカメラを戻さない設定では、裏画面を描画先にしたときと同じように、縦横比だけを合わせる。
#[test]
fn 捨てた描画先の縦横比を残さない() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(false);
    let [expected, actual] = [false, true].map(|is_lost| {
        dx.set_use_set_draw_screen_setting_reset(true);
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        dx.set_use_set_draw_screen_setting_reset(false);
        let target = dx.make_screen(64, 16, false).unwrap();
        dx.set_device_lost_delete_graph_flag(&target, true).unwrap();
        dx.set_draw_screen(&target).unwrap();
        if is_lost {
            recover(&dx);
        } else {
            dx.set_draw_screen(DrawScreen::Back).unwrap();
        }
        assert!(matches!(dx.draw_screen(), DrawScreen::Back));
        dx.setup_camera_perspective(1.0).unwrap();
        clear(&dx, BACK);
        let [a, b, c] =
            [(200.0, 60.0), (260.0, 60.0), (200.0, 160.0)].map(|(x, y)| Vector::new(x, y, 0.0_f32));
        dx.draw_triangle_3d(a, b, c, color(GREEN), true).unwrap();
        screen(&dx)
    });
    assert!(expected.pixels.contains(&GREEN));
    assert_eq!(actual, expected);
}

/// 画面の大きさを変える途中でデバイスを失い、作り直せなくても、描画先に合わせて描く範囲を決める。
#[test]
fn 画面の大きさを変える途中で作り直せない() {
    let _lock = common::lock();
    for is_graph in [false, true] {
        let dx = Rc::new(init());
        let target = dx.make_screen(50, 40, false).unwrap();
        if is_graph {
            dx.set_draw_screen(&target).unwrap();
        }
        let area = Rect::new(1, 2, 30, 20);
        dx.set_draw_area(area);
        let weak = Rc::downgrade(&dx);
        let calls = Rc::new(Cell::new(0));
        let count = Rc::clone(&calls);
        dx.set_hook_win_proc(move |_, message, _, _| {
            if message == WM_SIZE
                && count.get() == 0
                && let Some(dx) = weak.upgrade()
            {
                count.set(1);
                fail_device_rebuilds(&dx, 1, None);
                assert_lost(dx.restore_graph_system(), DXGI_ERROR_DEVICE_REMOVED);
            }
            None
        });
        dx.set_graph_mode(400, 300).unwrap();
        assert_eq!(calls.get(), 1);
        dx.screen_flip().unwrap();
        let expected = if is_graph {
            area
        } else {
            Rect::new(0, 0, 400, 300)
        };
        assert_eq!(dx.draw_area(), expected);
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        clear(&dx, RED);
        assert_eq!(screen(&dx).pixel(399, 299), RED);
        dx.clear_hook_win_proc();
    }
}

/// 画像の一部を表す画像に、画像の全体と同じ大きさを転送しても、共有するほかの部分を変えない。
#[test]
fn 一部を表す画像への転送を戻す() {
    let _lock = common::lock();
    let dx = init();
    let graph = pattern_graph(&dx, 1);
    let part = dx.derivation_graph(&graph, Rect::new(4, 0, 8, 6)).unwrap();
    dx.blt_to_graph(
        &image(8, 6, pattern(2)),
        0,
        0,
        &part,
        &GraphOptions::default(),
    )
    .unwrap();
    let (left, right) = (pattern(1), pattern(2));
    let expected = |x, y| if x < 4 { left(x, y) } else { right(x - 4, y) };
    assert_graph(&dx, &graph, expected);
    recover(&dx);
    assert_graph(&dx, &graph, expected);
}

/// 作り直せていない間は画面の大きさを変えられず、描画先の画像の設定も変わらない。
#[test]
fn 作り直せない間も画像の描く範囲を残す() {
    let _lock = common::lock();
    let dx = init();
    let target = dx.make_screen(50, 40, false).unwrap();
    dx.set_draw_screen(&target).unwrap();
    dx.set_draw_area(Rect::new(1, 2, 30, 20));
    fail_device_rebuilds(&dx, 1, None);
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    assert!(dx.screen_flip().is_err());
    // 新しい画面を作れない。
    assert_lost(dx.set_graph_mode(200, 100), DXGI_ERROR_DEVICE_REMOVED);
    dx.screen_flip().unwrap();
    assert_draws_to(&dx, &target);
    assert_eq!(dx.draw_area(), Rect::new(1, 2, 30, 20));
}

#[test]
fn 作り直す前に加えた捨てる設定に従う() {
    let _lock = common::lock();
    let dx = init();
    // 設定した後に、もう一度失敗してもしなくても、同じ結果になる。
    for failures in [1, 2] {
        let target = dx.make_screen(50, 40, false).unwrap();
        dx.set_draw_screen(&target).unwrap();
        fail_device_rebuilds(&dx, failures, None);
        lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
        assert!(dx.screen_flip().is_err());
        dx.set_device_lost_delete_graph_flag(&target, true).unwrap();
        for _ in 1..failures {
            assert!(dx.screen_flip().is_err());
        }
        dx.screen_flip().unwrap();
        assert_graphics_error(dx.graph_size(&target), GraphicsError::GraphDeleted);
        assert_graphics_error(
            dx.check_draw_valid_graph(&target),
            GraphicsError::GraphDeleted,
        );
        assert!(matches!(dx.draw_screen(), DrawScreen::Back));
        assert_eq!(dx.draw_screen_size(), (320, 240));
    }
}

#[test]
fn 表画面に描いているときも作り直す() {
    let _lock = common::lock();
    let dx = init();
    let target = dx.make_screen(50, 40, false).unwrap();
    dx.set_draw_screen(DrawScreen::Front).unwrap();
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    // 描画先を替える前の表示で作り直す。
    dx.set_draw_screen(&target).unwrap();
    assert_draws_to(&dx, &target);
    clear(&dx, RED);
    dx.set_draw_screen(DrawScreen::Front).unwrap();
    assert_graph(&dx, &target, |_, _| RED);

    // `process_message`が画面を表示するときにも作り直す。失敗しても、次の呼び出しで作り直す。
    fail_device_rebuilds(&dx, 1, None);
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(40));
    assert_lost(dx.process_message(), DXGI_ERROR_DEVICE_REMOVED);
    assert!(dx.process_message().unwrap());
    assert!(matches!(dx.draw_screen(), DrawScreen::Front));
    clear(&dx, RED);
}

#[test]
fn 表示先のウィンドウを残す() {
    let _lock = common::lock();
    let dx = init();
    let window = ColorWindow::new(Rect::new(400, 300, 600, 400), BLUE);
    bring_to_top(window.0);
    dx.set_screen_flip_target_window(window.0, 1.0, 1.0)
        .unwrap();
    recover(&dx);
    clear(&dx, RED);
    dx.screen_flip().unwrap();
    let shown = wait_screen(client_rect(window.0), |shown| shown.pixel(50, 50) == RED);
    assert_eq!(shown.pixel(50, 50), RED);
    let present_counts = || {
        let target = flip_target_presentation(&dx).unwrap();
        (
            presentation(&dx).unwrap().present_count,
            target.map(|target| target.present_count),
        )
    };
    assert_eq!(present_counts(), (0, Some(1)));

    // 倍率も残る。
    dx.set_screen_flip_target_window(window.0, 0.25, 0.5)
        .unwrap();
    let shown = || {
        // 2枚のバッファの両方に表示する。
        for _ in 0..2 {
            clear(&dx, GREEN);
            dx.set_background_color(BACK[0], BACK[1], BACK[2], BACK[3]);
            dx.screen_flip().unwrap();
        }
        flip_target_presentation(&dx).unwrap().unwrap().image
    };
    let before = shown();
    assert_eq!(before.pixel(79, 50), GREEN);
    assert_eq!(before.pixel(199, 50), BACK);
    recover(&dx);
    assert_eq!(shown(), before);

    // ウィンドウがなくなっていれば、メインウィンドウに表示する。
    drop(window);
    recover(&dx);
    dx.screen_flip().unwrap();
    assert_eq!(present_counts(), (1, None));
}

#[test]
fn モデルの頂点とテクスチャを作り直す() {
    let _lock = common::lock();
    let dx = scene::builder().init().unwrap();
    set_ortho_camera(&dx);
    let corner = |x, y| (ortho(x * 40.0, y * 30.0, 10.0), [x as f32, y as f32]);
    let mesh = model::textured_polygon(
        0,
        &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| corner(x, y)),
    );
    let material = Material {
        diffuse_layers: vec![model::layer(0)],
        ..Default::default()
    };
    let source = SourceModel {
        textures: vec![model::texture("image")],
        ..model::source(vec![mesh], vec![material])
    };
    let images: [(_, _, _, &[Rgba]); 1] = [("image", ColorData::ARGB8, 2, &[RED, GREEN])];
    let model = model::load_with_images(&dx, source, &images);
    let duplicate = dx.duplicate_model(&model).unwrap();
    let draw = |model| {
        clear(&dx, BACK);
        dx.draw_model(model).unwrap();
        screen(&dx)
    };
    let expected = draw(&model);
    assert_eq!(expected.pixel(45, 35), BACK);
    assert_ne!(expected.pixel(5, 5), expected.pixel(35, 5));
    recover(&dx);
    assert_eq!(draw(&model), expected);
    // 利用者の関数があっても、モデルのテクスチャは、ライブラリが戻す。
    dx.set_restore_graph_callback(|_| Ok(()));
    recover(&dx);
    assert_eq!(draw(&model), expected);
    assert_eq!(draw(&duplicate), expected);

    // 複製したモデルの画像に加えた変更も、それぞれ戻す。
    let write = |model, x, rgba| {
        let graph = dx.model_texture_graph(model, 0).unwrap().unwrap();
        dx.blt_to_graph(&image(1, 1, |_, _| rgba), x, 0, &graph, &Default::default())
            .unwrap();
    };
    write(&model, 0, BLUE);
    let clone = dx.create_clone_model(&model).unwrap();
    write(&clone, 1, WHITE);
    let before = [draw(&model), draw(&clone)];
    assert_ne!(before[0], expected);
    assert_ne!(before[0], before[1]);
    recover(&dx);
    assert_eq!([draw(&model), draw(&clone)], before);
}

#[test]
fn 停止中に表示する画像を残す() {
    let _lock = common::lock();
    let dx = init();
    bring_to_top(handle(&dx));
    dx.load_pause_graph(&image(320, 240, |_, _| BLUE)).unwrap();
    recover(&dx);
    clear(&dx, RED);
    dx.screen_flip().unwrap();
    dx.set_always_run_flag(false);
    // 非アクティブになると、`process_message`は、アクティブに戻るまで停止中の画像を表示して待つ。
    send(handle(&dx), WM_ACTIVATE, 0, 0);
    let post = poster(&dx, WM_ACTIVATE, 1);
    let client = client_rect(handle(&dx));
    let watcher = std::thread::spawn(move || {
        let shown = wait_screen(client, |shown| shown.pixel(100, 100) == BLUE);
        post();
        shown.pixel(100, 100)
    });
    dx.process_message().unwrap();
    assert_eq!(watcher.join().unwrap(), BLUE);
}

#[test]
fn 動画の今のフレームを戻す() {
    let _lock = common::lock();
    let source = Source {
        size: (32, 18),
        rate: (10, 1),
        frame_num: 10,
        pixel: |frame, x, y| [(frame * 20) as u8, (x * 7) as u8, (y * 13) as u8, 255],
        sound: None,
    };
    let output = ManualSoundOutput::default();
    let dx = output.apply(common::builder()).init().unwrap();
    set_movie_clock(&dx, Some(0));
    let movie = dx
        .open_movie_to_graph_from_mem(source.avi(32), &OpenMovieOptions::default())
        .unwrap();
    dx.seek_movie_to_graph(&movie, 300).unwrap();
    let before = read_back_graph(&dx, movie.graph(), 0).unwrap();
    assert_eq!(before.pixel(0, 0)[0], 60);
    recover(&dx);
    assert_eq!(read_back_graph(&dx, movie.graph(), 0).unwrap(), before);
    // 利用者の関数があっても、動画はライブラリが戻す。
    dx.set_restore_graph_callback(|_| Ok(()));
    recover(&dx);
    assert_eq!(read_back_graph(&dx, movie.graph(), 0).unwrap(), before);

    dx.play_movie_to_graph(&movie, PlayType::Loop).unwrap();
    // 作り直せない間も再生を続け、作り直した後に、その時刻のフレームを表示する。
    fail_device_rebuilds(&dx, 1, None);
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    assert!(dx.screen_flip().is_err());
    set_movie_clock(&dx, Some(200_000));
    assert!(dx.process_message().unwrap());
    assert!(dx.movie_state_to_graph(&movie).unwrap());
    dx.screen_flip().unwrap();
    let now = read_back_graph(&dx, movie.graph(), 0).unwrap();
    assert_eq!(now.pixel(0, 0)[0], 100);
    set_movie_clock(&dx, Some(300_000));
    assert!(dx.process_message().unwrap());
    let now = read_back_graph(&dx, movie.graph(), 0).unwrap();
    assert_eq!(now.pixel(0, 0)[0], 120);

    dx.set_device_lost_delete_graph_flag(movie.graph(), true)
        .unwrap();
    // 作り直せない間も、捨てた画像の動画は、エラーにせずに止まる。
    fail_device_rebuilds(&dx, 1, None);
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    assert!(dx.screen_flip().is_err());
    set_movie_clock(&dx, Some(400_000));
    assert!(dx.process_message().unwrap());
    assert!(!dx.movie_state_to_graph(&movie).unwrap());
    dx.screen_flip().unwrap();
    assert!(!dx.movie_state_to_graph(&movie).unwrap());
    assert_graphics_error(
        dx.play_movie_to_graph(&movie, PlayType::Loop),
        GraphicsError::GraphDeleted,
    );
    assert!(!dx.movie_state_to_graph(&movie).unwrap());
}

#[test]
fn 文字列の入力を待つ間に作り直す() {
    let _lock = common::lock();
    let dx = Rc::new(init());
    let weak = Rc::downgrade(&dx);
    set_message_hook(&dx, move |message, _| {
        if message == WM_APP
            && let Some(dx) = weak.upgrade()
        {
            lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
        }
    });
    let restored = Rc::new(Cell::new(0));
    let count = Rc::clone(&restored);
    dx.set_graphics_device_restore_callback_function(move |dx| {
        count.set(count.get() + 1);
        common::post(dx, WM_CLOSE, 0);
        Ok(())
    });
    clear(&dx, RED);
    common::post(&dx, WM_APP, 0);
    let result = dx.key_input_string_wait(0, 0, 10, true).unwrap();
    assert_eq!(result, KeyInputResult::Quit);
    assert_eq!(restored.get(), 1);
    // 待つ前の画面の写しは、前のデバイスとともになくなる。
    assert_pixels(&screen(&dx), |_, _| ZERO);
}
