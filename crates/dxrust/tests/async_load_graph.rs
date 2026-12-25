//! 画像、マスク、イメージ、シェーダー、シャドウマップ、フォントの、非同期読み込みの試験。
//!
//! 別のスレッドで行わない関数と、同じ結果になることを確かめる。その関数の正しさは、分野ごとの試験で確かめている。

#![cfg(windows)]

mod common;

use std::{
    cell::{Cell, RefCell},
    fmt::Debug,
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
    thread,
};

use common::{
    TempDir,
    async_load::{CountOpened, Gate, Hold, failed, finish, result},
    font_data::{DataChar, DataFont},
    graph::{Rgba, base_image, clear, color, screen},
    shader::{FULL_SCREEN, compile},
};
use dxrust::{
    AlphaMasked,
    AsyncLoadError,
    BaseImage,
    BmpImage,
    BmpInfo,
    ColorData,
    DibGraphOptions,
    Dx,
    Error,
    FindIterator,
    Font,
    FontDataOptions,
    FontOptions,
    Graph,
    GraphDivision,
    GraphImage,
    GraphOptions,
    GraphicsError,
    HandleType,
    ImageFileError,
    LoadImageOptions,
    Mask,
    PixelShader,
    ResourceGraph,
    ShaderType,
    Stream,
    StreamFunction,
    TextureImage,
    TransColor,
    UserGraphLoadFunction,
    VertexShader,
    get_color,
    testing::{
        fail_device_rebuilds,
        lose_device,
        read_back_graph,
        read_back_graph_surface,
        read_back_shadow_map,
        set_message_hook,
    },
    windows::{
        Win32::{
            Foundation::{FreeLibrary, HWND},
            Graphics::{
                Dxgi::DXGI_ERROR_DEVICE_REMOVED,
                Gdi::{BITMAPINFOHEADER, RGBQUAD},
            },
            UI::WindowsAndMessaging::{SendMessageW, WM_APP},
        },
        core::{PCWSTR, w},
    },
};

const RED: Rgba = [200, 0, 40, 255];
const GREEN: Rgba = [10, 220, 30, 255];
const BLUE: Rgba = [20, 40, 210, 255];

fn init() -> Dx {
    common::builder().init().unwrap()
}

/// 場所ごとに違う色のイメージ。
fn image(width: u32, height: u32, seed: u8) -> BaseImage {
    let pixels: Vec<_> = (0..width * height)
        .map(|i| [seed + i as u8 * 3, 250 - i as u8 * 2, seed, 255 - i as u8])
        .collect();
    base_image(ColorData::ARGB8, width, &pixels)
}

fn png(dx: &Dx, image: &BaseImage) -> Vec<u8> {
    let dir = TempDir::new();
    let path = dir.0.join("image.png");
    dx.save_base_image_to_png(&path, image, 6).unwrap();
    std::fs::read(path).unwrap()
}

fn pixels(dx: &Dx, graph: &Graph) -> Vec<Rgba> {
    read_back_graph(dx, graph, 0).unwrap().pixels
}

/// 画像の大きさ、テクスチャの画素、パス、透過色。
fn state(dx: &Dx, graph: &Graph) -> impl Debug + PartialEq + use<> {
    (
        dx.graph_size(graph).unwrap(),
        read_back_graph(dx, graph, 0).unwrap(),
        dx.graph_file_path(graph).unwrap(),
        dx.graph_texture_format(graph).unwrap(),
    )
}

#[track_caller]
fn assert_same(dx: &Dx, actual: &Graph, expected: &Graph) {
    assert_eq!(state(dx, actual), state(dx, expected));
}

/// 透過色と左右の反転を変えた設定。
fn options() -> GraphOptions {
    GraphOptions {
        trans_color: TransColor::LeftUp,
        reverse: true,
        ..Default::default()
    }
}

#[test]
fn 作成元の種類によらず同じ画像を作る() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let load = dx.async_load();
    let image = image(5, 3, 40);
    let file = png(&dx, &image);
    let path = dir.0.join("image.png");
    std::fs::write(&path, &file).unwrap();

    assert_same(
        &dx,
        &finish(&dx, load.load_graph(&path)).unwrap(),
        &dx.load_graph(&path).unwrap(),
    );
    for options in [GraphOptions::default(), options()] {
        let from_path = dx.load_graph_with_options(&path, &options).unwrap();
        let from_memory = dx.create_graph(&file, &options).unwrap();
        for task in [
            load.load_graph_with_options(&path, &options),
            load.create_graph(path.clone(), &options),
            load.create_graph(path.to_str().unwrap(), &options),
        ] {
            assert_same(&dx, &result(&dx, task).unwrap(), &from_path);
        }
        let graph_image = dx
            .create_graph_image_to_mem(&file, &LoadImageOptions::default())
            .unwrap();
        for task in [
            load.create_graph(file.clone(), &options),
            load.create_graph(&file[..], &options),
            load.create_graph(&image, &options),
            load.create_graph(&graph_image, &options),
        ] {
            assert_same(&dx, &result(&dx, task).unwrap(), &from_memory);
        }
    }
    // 作成元の種類が同じなら、`GraphSource`を受け取る関数と同じ画像になる。
    let options = GraphOptions::default();
    let dib = dx
        .create_dib_graph_to_mem(
            &file,
            &LoadImageOptions::default(),
            &DibGraphOptions::default(),
        )
        .unwrap();
    let expected = dx.create_graph(&dib, &options).unwrap();
    assert_same(
        &dx,
        &finish(&dx, load.create_graph(&dib, &options)).unwrap(),
        &expected,
    );
    assert_same(
        &dx,
        &finish(&dx, load.create_graph(dib, &options)).unwrap(),
        &expected,
    );
}

#[test]
fn アルファマスクを付けて作る() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let color = base_image(ColorData::XRGB8, 2, &[RED, GREEN, BLUE, RED]);
    let alpha = base_image(ColorData::XRGB8, 2, &[[0; 4], [90; 4], [180; 4], [255; 4]]);
    let path = dir.0.join("alpha.png");
    dx.save_base_image_to_png(&path, &alpha, 6).unwrap();
    let options = GraphOptions::default();
    let expected = dx
        .create_graph(
            &AlphaMasked {
                image: &color,
                alpha_mask: &alpha,
            },
            &options,
        )
        .unwrap();
    // 色とアルファで、作成元の種類が違ってもよい。
    let source = AlphaMasked {
        image: &color,
        alpha_mask: path.as_path(),
    };
    let actual = finish(&dx, dx.async_load().create_graph(source, &options)).unwrap();
    assert_eq!(pixels(&dx, &actual), pixels(&dx, &expected));
    let small = AlphaMasked {
        image: &color,
        alpha_mask: &image(1, 1, 0),
    };
    let expected = dx.create_graph(&small, &options).unwrap_err();
    assert_eq!(
        finish(&dx, dx.async_load().create_graph(small, &options)).map(drop),
        Err(expected)
    );
    // 置き換えるときも、マスクの大きさを確かめ、内容は変わらない。
    let division = GraphDivision::new(2, 2, 1, 1, 2);
    let graphs = dx.create_div_graph(&color, &division, &options).unwrap();
    let before = pixels(&dx, &graphs[0]);
    let expected = dx.re_create_graph(&actual, &small, &options).unwrap_err();
    let task = dx.async_load().re_create_graph(&actual, small, &options);
    assert_eq!(finish(&dx, task), Err(expected));
    let expected = dx
        .re_create_div_graph(&graphs, &small, &division, &options)
        .unwrap_err();
    let task = dx
        .async_load()
        .re_create_div_graph(&graphs, small, &division, &options);
    assert_eq!(finish(&dx, task), Err(expected));
    assert_eq!(pixels(&dx, &graphs[0]), before);

    // 名前に`_a`を付けたファイルは探さない。
    let image = dir.0.join("color.png");
    dx.save_base_image_to_png(&image, &color, 6).unwrap();
    dx.save_base_image_to_png(dir.0.join("color_a.png"), &alpha, 6)
        .unwrap();
    let gate = Gate::install(&dx, &[]);
    let source = AlphaMasked {
        image: image.as_path(),
        alpha_mask: path.as_path(),
    };
    finish(&dx, dx.async_load().create_graph(source, &options)).unwrap();
    assert_eq!(gate.opened().len(), 2, "{:?}", gate.opened());
}

#[test]
fn 画像を別のスレッドで読む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let path = dir.0.join("image.png");
    std::fs::write(&path, png(&dx, &image(4, 4, 1))).unwrap();
    let division = GraphDivision::new(2, 2, 1, 2, 4);
    let options = LoadImageOptions::default();
    let gate = Gate::install(&dx, &[]);
    dx.load_graph(&path).unwrap();
    dx.load_div_graph(&path, &division).unwrap();
    dx.load_mask(&path).unwrap();
    dx.load_div_mask(&path, &division).unwrap();
    dx.create_base_image_to_file(&path, &options).unwrap();
    dx.create_graph_image_to_file(&path, &options).unwrap();
    // アルファだけの画像を探すこともあるので、読み込みの数より多い。
    let expected = gate.opened();
    assert!(expected.len() >= 6);

    let gate = Gate::install(&dx, &[]);
    let load = dx.async_load();
    finish(&dx, load.load_graph(&path)).unwrap();
    finish(&dx, load.load_div_graph(&path, &division)).unwrap();
    finish(&dx, load.load_mask(&path)).unwrap();
    finish(&dx, load.load_div_mask(&path, &division)).unwrap();
    finish(&dx, load.create_base_image_to_file(&path, &options)).unwrap();
    finish(&dx, load.create_graph_image_to_file(&path, &options)).unwrap();
    assert_eq!(gate.opened(), expected);
    assert!(!gate.threads().contains(&thread::current().id()));
}

#[test]
fn 渡したデータを後で変えても影響しない() {
    let _lock = common::lock();
    let dx = common::builder().async_load_thread_num(1).init().unwrap();
    let gate = Gate::install(&dx, &["a"]);
    let blocked = dx.async_load().file_read_fully_load("a");
    gate.wait_opened(1);
    let expected = image(3, 2, 9);
    let mut image = expected.clone();
    let graph = dx
        .async_load()
        .create_graph(&image, &GraphOptions::default());
    image.set_pixel(0, 0, color(GREEN)).unwrap();
    // 24ビットの、下から上へ並ぶビットマップ。
    let mut bits = [1, 2, 3, 0, 4, 5, 6, 0];
    let info = BmpInfo {
        header: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 1,
            biHeight: 2,
            biPlanes: 1,
            biBitCount: 24,
            ..Default::default()
        },
        colors: [RGBQUAD::default(); 256],
    };
    let bitmap = dx.async_load().create_graph(
        BmpImage {
            bmp_info: &info,
            graph_data: &bits,
        },
        &GraphOptions::default(),
    );
    bits.fill(200);
    gate.release("a");
    finish(&dx, graph)
        .map(|graph| {
            let expected = dx.create_graph(&expected, &GraphOptions::default());
            assert_same(&dx, &graph, &expected.unwrap());
        })
        .unwrap();
    let bitmap = dx.wait_handle_async_load(bitmap).unwrap();
    assert_eq!(pixels(&dx, &bitmap), [[6, 5, 4, 255], [3, 2, 1, 255]]);
    drop(blocked);
}

#[test]
fn 分割して読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let load = dx.async_load();
    let image = image(6, 4, 3);
    let path = dir.0.join("image.png");
    std::fs::write(&path, png(&dx, &image)).unwrap();
    let division = GraphDivision::new(5, 3, 2, 2, 2);
    let rects = |graphs: &[Graph]| -> Vec<_> {
        let rect = |graph| (dx.graph_size(graph), dx.graph_use_base_graph_area(graph));
        graphs.iter().map(rect).collect()
    };
    let check = |actual: Vec<Graph>, expected: Vec<Graph>| {
        assert_eq!(actual.len(), 5);
        assert_eq!(
            format!("{:?}", rects(&actual)),
            format!("{:?}", rects(&expected))
        );
        for (actual, expected) in actual.iter().zip(&expected) {
            assert_same(&dx, actual, expected);
        }
    };
    check(
        finish(&dx, load.load_div_graph(&path, &division)).unwrap(),
        dx.load_div_graph(&path, &division).unwrap(),
    );
    check(
        finish(&dx, load.create_div_graph(&image, &division, &options())).unwrap(),
        dx.create_div_graph(&image, &division, &options()).unwrap(),
    );
    // はみ出す分割は、読んでから分かる。
    let outside = GraphDivision::new(1, 1, 1, 7, 1);
    let expected = dx.load_div_graph(&path, &outside).unwrap_err();
    assert_eq!(
        finish(&dx, load.load_div_graph(&path, &outside)).map(drop),
        Err(expected)
    );
    // キューブマップは分割できない。
    let cube = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let expected = dx.create_div_graph(&image, &division, &cube).unwrap_err();
    assert_eq!(
        failed(&dx, load.create_div_graph(&image, &division, &cube)),
        expected
    );
}

#[test]
fn 画像を作る() {
    let _lock = common::lock();
    let dx = init();
    let load = dx.async_load();
    let graph = finish(&dx, load.make_graph(3, 5)).unwrap();
    assert_same(&dx, &graph, &dx.make_graph(3, 5).unwrap());
    let screen = finish(&dx, load.make_screen(7, 2, true)).unwrap();
    assert_same(&dx, &screen, &dx.make_screen(7, 2, true).unwrap());
    let opaque = finish(&dx, load.make_screen(7, 2, false)).unwrap();
    assert_same(&dx, &opaque, &dx.make_screen(7, 2, false).unwrap());
    // 描画先にできる。
    dx.set_draw_screen(&screen).unwrap();
    clear(&dx, RED);
    assert_eq!(pixels(&dx, &screen), [RED; 14]);
    // 普通の画像は、描画先にできない。
    assert!(dx.set_draw_screen(&graph).is_err());
    let options = GraphOptions {
        alpha_channel: false,
        ..Default::default()
    };
    assert_same(
        &dx,
        &finish(&dx, load.make_graph_with_options(2, 2, &options)).unwrap(),
        &dx.make_graph_with_options(2, 2, &options).unwrap(),
    );
    for size in [(0, 1), (1, 0), (16385, 1), (1, u32::MAX)] {
        let expected = dx.make_graph(size.0, size.1).map(drop);
        assert!(expected.is_err());
        assert_eq!(
            finish(&dx, load.make_graph(size.0, size.1)).map(drop),
            expected
        );
    }
}

#[test]
fn 画像の内容を置き換える() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let load = dx.async_load();
    let (before, after) = (image(4, 2, 5), image(4, 2, 90));
    let path = dir.0.join("after.png");
    std::fs::write(&path, png(&dx, &after)).unwrap();
    let options = GraphOptions::default();
    let graph = dx.create_graph(&before, &options).unwrap();
    let old = pixels(&dx, &graph);
    let expected = dx.create_graph(&after, &options).unwrap();
    let task = load.re_create_graph(&graph, path.as_path(), &options);
    // 終わるまでは、前の内容のまま。
    thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(pixels(&dx, &graph), old);
    assert_eq!(dx.graph_file_path(&graph), Ok(None));
    finish(&dx, task).unwrap();
    assert_eq!(pixels(&dx, &graph), pixels(&dx, &expected));
    let full_path = dx.convert_full_path(&path, None).unwrap();
    assert_eq!(dx.graph_file_path(&graph), Ok(Some(full_path.clone())));
    // ファイルではない作成元で置き換えると、パスはなくなる。
    finish(&dx, load.re_create_graph(&graph, &after, &options)).unwrap();
    assert_eq!(dx.graph_file_path(&graph), Ok(None));

    // 大きさが違うと、読んでから失敗し、内容は変わらない。
    let small = image(3, 2, 0);
    let expected_error = dx.re_create_graph(&graph, &small, &options).unwrap_err();
    let task = load.re_create_graph(&graph, &small, &options);
    assert_eq!(finish(&dx, task), Err(expected_error));
    assert_eq!(pixels(&dx, &graph), pixels(&dx, &expected));

    // 分割した画像。
    let division = GraphDivision::new(2, 2, 1, 2, 2);
    let graphs = dx.create_div_graph(&before, &division, &options).unwrap();
    let task = load.re_create_div_graph(&graphs, &after, &division, &options);
    finish(&dx, task).unwrap();
    assert_eq!(pixels(&dx, &graphs[1]), pixels(&dx, &expected));
    assert_eq!(dx.graph_file_path(&graphs[0]), Ok(None));
    let task = load.re_create_div_graph(&graphs, path.as_path(), &division, &options);
    finish(&dx, task).unwrap();
    for graph in &graphs {
        assert_eq!(dx.graph_file_path(graph), Ok(Some(full_path.clone())));
    }
    let expected_error = dx
        .re_create_div_graph(&graphs[..1], &after, &division, &options)
        .unwrap_err();
    let task = load.re_create_div_graph(&graphs[..1], &after, &division, &options);
    assert_eq!(failed(&dx, task), expected_error);

    // 画像を先に捨てていても、置き換えて終わる。
    let task = load.re_create_graph(&graph, &before, &options);
    drop(graph);
    finish(&dx, task).unwrap();
}

/// 後の読み込みが先に終わっても、始めた順に置き換える。
#[test]
fn 同じ画像は始めた順に置き換える() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = common::builder().async_load_thread_num(4).init().unwrap();
    let options = GraphOptions::default();
    let path = dir.0.join("first.png");
    std::fs::write(&path, png(&dx, &image(4, 2, 5))).unwrap();
    let name = path.to_str().unwrap();
    let last = image(4, 2, 90);
    let division = GraphDivision::new(2, 2, 1, 2, 2);
    let graphs = dx
        .create_div_graph(&image(4, 2, 0), &division, &options)
        .unwrap();
    let other = dx.make_graph(4, 2).unwrap();
    let expected = pixels(&dx, &dx.create_graph(&last, &options).unwrap());
    let old = pixels(&dx, &graphs[0]);
    let load = dx.async_load();

    let gate = Gate::install(&dx, &[name]);
    let first = load.re_create_div_graph(&graphs, path.as_path(), &division, &options);
    let second = load.re_create_div_graph(&graphs, &last, &division, &options);
    let independent = load.re_create_graph(&other, &last, &options);
    gate.wait_opened(1);
    // 別の画像は、待たない。
    finish(&dx, independent).unwrap();
    assert_eq!(pixels(&dx, &other), expected);
    for _ in 0..3 {
        dx.process_message().unwrap();
        assert_eq!(dx.check_handle_async_load(&second), Ok(true));
        assert_eq!(pixels(&dx, &graphs[0]), old);
    }
    gate.release(name);
    finish(&dx, second).unwrap();
    assert_eq!(dx.check_handle_async_load(&first), Ok(false));
    assert_eq!(pixels(&dx, &graphs[0]), expected);

    // 後の読み込みを待つと、先の読み込みも終わる。
    let first = load.re_create_div_graph(&graphs, path.as_path(), &division, &options);
    let second = load.re_create_div_graph(&graphs, &last, &division, &options);
    dx.wait_handle_async_load(second).unwrap();
    assert_eq!(dx.check_handle_async_load(&first), Ok(false));
    assert_eq!(pixels(&dx, &graphs[0]), expected);

    // 先の読み込みを取り消すと、待たずに終わる。
    let gate = Gate::install(&dx, &[name]);
    let first = load.re_create_div_graph(&graphs, path.as_path(), &division, &options);
    let second = load.re_create_div_graph(&graphs, image(4, 2, 0), &division, &options);
    gate.wait_opened(1);
    drop(first);
    finish(&dx, second).unwrap();
    assert_eq!(pixels(&dx, &graphs[0]), old);
    gate.release(name);
}

/// 渡した設定を使い、画像がテクスチャの一部でも、キューブマップでも、同期版と同じ内容にする。
#[test]
fn 設定と画像の種類に合わせて置き換える() {
    let _lock = common::lock();
    let dx = init();
    let load = dx.async_load();
    let default = GraphOptions::default();
    let division = GraphDivision::new(2, 2, 1, 2, 2);
    let after = image(4, 2, 90);
    let [actual, expected] = [(); 2].map(|()| dx.create_graph(&image(4, 2, 5), &default).unwrap());
    let options = options();
    dx.re_create_graph(&expected, &after, &options).unwrap();
    let task = load.re_create_graph(&actual, &after, &options);
    finish(&dx, task).unwrap();
    assert_eq!(pixels(&dx, &actual), pixels(&dx, &expected));
    assert_ne!(
        pixels(&dx, &actual),
        pixels(&dx, &dx.create_graph(&after, &default).unwrap())
    );

    let sheets = [(); 2].map(|()| {
        dx.create_div_graph(&image(4, 2, 5), &division, &default)
            .unwrap()
    });
    let [actual, expected] = &sheets;
    dx.re_create_div_graph(expected, &after, &division, &options)
        .unwrap();
    let task = load.re_create_div_graph(actual, &after, &division, &options);
    finish(&dx, task).unwrap();
    assert_eq!(pixels(&dx, &actual[0]), pixels(&dx, &expected[0]));

    // 分割した画像の1つだけを置き換えても、復旧で元に戻せる。
    let part = image(2, 2, 160);
    dx.re_create_graph(&expected[1], &part, &default).unwrap();
    let task = load.re_create_graph(&actual[1], &part, &default);
    finish(&dx, task).unwrap();
    let cube_options = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let cube = |seed: u8| {
        let data = (0..6 * 4 * 4).map(|index| seed + index).collect::<Vec<_>>();
        TextureImage::new(ColorData::ARGB8.into(), 2, 2, 1, true, data).unwrap()
    };
    let [cube_actual, cube_expected] =
        [(); 2].map(|()| dx.create_graph(&cube(0), &cube_options).unwrap());
    let options = [&default, &cube_options];
    for (options, seed) in options.into_iter().zip([50, 100]) {
        dx.re_create_graph(&cube_expected, &cube(seed), options)
            .unwrap();
        let task = load.re_create_graph(&cube_actual, cube(seed), options);
        finish(&dx, task).unwrap();
        for recovers in [false, true] {
            if recovers {
                common::device::recover(&dx);
            }
            assert_eq!(pixels(&dx, &actual[0]), pixels(&dx, &expected[0]));
            for face in 0..6 {
                let face = |graph| {
                    let image = read_back_graph_surface(&dx, graph, face, 0).unwrap();
                    format!("{image:?}")
                };
                assert_eq!(face(&cube_actual), face(&cube_expected));
            }
        }
    }
}

/// 読み直せないものを組み合わせた画像は、作成元を読めなくなっても、作ったときの画素に戻す。
#[test]
fn 読み直せない作成元を組み合わせた画像を復旧する() {
    struct Mine(BaseImage);

    impl UserGraphLoadFunction for Mine {
        fn load(&self, file_image: &[u8]) -> Result<Option<GraphImage>, ImageFileError> {
            Ok((file_image == b"mine").then(|| self.0.clone().into()))
        }
    }

    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let load = dx.async_load();
    let options = GraphOptions::default();
    let color = image(2, 2, 5);
    let mask = base_image(ColorData::XRGB8, 2, &[[0; 4], [90; 4], [180; 4], [255; 4]]);
    let path = dir.write("color.png", png(&dx, &color));
    let function: Arc<dyn UserGraphLoadFunction> = Arc::new(Mine(color.clone()));
    dx.add_user_graph_load_function(Arc::clone(&function))
        .unwrap();
    let source = AlphaMasked {
        image: path.as_path(),
        alpha_mask: &mask,
    };
    let sync = dx.create_graph(&source, &options).unwrap();
    let created = finish(&dx, load.create_graph(source, &options)).unwrap();
    let replaced = dx.make_graph(2, 2).unwrap();
    finish(&dx, load.re_create_graph(&replaced, source, &options)).unwrap();
    let division = GraphDivision::new(2, 2, 1, 1, 2);
    let divided = dx.create_div_graph(&color, &division, &options).unwrap();
    let task = load.re_create_div_graph(&divided, source, &division, &options);
    finish(&dx, task).unwrap();
    let source = AlphaMasked {
        image: b"mine",
        alpha_mask: &mask,
    };
    let memory = finish(&dx, load.create_graph(source, &options)).unwrap();
    // 24ビットの、1×1画素のビットマップのリソース。
    let mut bitmap = vec![0_u8; 40];
    bitmap[..16].copy_from_slice(&[40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 24, 0]);
    bitmap.extend([1, 2, 3, 0]);
    let bitmap_type = PCWSTR(std::ptr::without_provenance(2));
    let module = common::resource_module(&dir.0, bitmap_type, w!("MASK"), &bitmap);
    let small = dir.write("small.png", png(&dx, &image(1, 1, 5)));
    // SAFETY: 設定を戻すまで、モジュールを解放しない。
    unsafe { dx.set_resource_module(Some(module)) };
    let source = AlphaMasked {
        image: small.as_path(),
        alpha_mask: ResourceGraph::Bitmap("MASK".into()),
    };
    let resource = finish(&dx, load.create_graph(source, &options)).unwrap();
    // SAFETY: 設定を戻した後で解放し、以後は使わない。
    unsafe {
        dx.set_resource_module(None);
        FreeLibrary(module).unwrap();
    }
    let expected = pixels(&dx, &sync);
    let expected_resource = pixels(&dx, &resource);
    // 赤の成分が、アルファになる。
    assert_eq!(expected_resource[0][3], 3);

    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(&small).unwrap();
    dx.sub_user_graph_load_function(&function).unwrap();
    common::device::recover(&dx);
    for graph in [&sync, &created, &replaced, &divided[0], &memory] {
        assert_eq!(pixels(&dx, graph), expected);
    }
    assert_eq!(pixels(&dx, &resource), expected_resource);
}

/// 開くと、ウィンドウにメッセージを送る読み込み方法。
struct Notify {
    window: usize,
    file: Vec<u8>,
}

impl StreamFunction for Notify {
    fn open(&self, _: &Path) -> io::Result<Box<dyn Stream>> {
        let window = HWND(self.window as *mut _);
        // SAFETY: ポインターを含まないメッセージだけを送る。
        unsafe { SendMessageW(window, WM_APP, None, None) };
        Ok(Box::new(io::Cursor::new(self.file.clone())))
    }

    fn current_dir(&self) -> io::Result<PathBuf> {
        std::env::current_dir()
    }

    fn find(&self, _: &Path) -> io::Result<FindIterator> {
        unreachable!()
    }
}

impl Notify {
    /// 開くと`file`を返す、`dx`の読み込み方法にする。
    fn install(dx: &Dx, file: Vec<u8>) {
        let window = dx.main_window_handle().unwrap().0 as usize;
        dx.change_stream_function(Some(Arc::new(Self { window, file })));
    }
}

/// 待つ間に利用者のフックがpanicしても、先に始めた読み込みは、後で終わる。
#[test]
fn 待つ間にフックがpanicしても読み込みを失わない() {
    let _lock = common::lock();
    let dx = init();
    let after = image(4, 2, 90);
    let options = GraphOptions {
        alpha_image_load: false,
        ..Default::default()
    };
    let graph = dx.make_graph(4, 2).unwrap();
    let hold = Hold::start(&dx);
    Notify::install(&dx, png(&dx, &after));
    let load = dx.async_load();
    let first = load.re_create_graph(&graph, "a", &options);
    let second = load.re_create_graph(&graph, "b", &options);
    let panicked = Cell::new(false);
    set_message_hook(&dx, move |message, _| {
        if message == WM_APP && !panicked.replace(true) {
            panic!("フック");
        }
    });
    let wait = std::panic::AssertUnwindSafe(|| dx.wait_handle_async_load(second));
    let payload = std::panic::catch_unwind(wait).unwrap_err();
    assert_eq!(*payload.downcast::<&str>().unwrap(), "フック");
    hold.release(&dx);
    result(&dx, first).unwrap();
    assert_eq!(dx.async_load_num(), 0);
    let expected = dx.create_graph(&after, &options).unwrap();
    assert_eq!(pixels(&dx, &graph), pixels(&dx, &expected));
}

/// 待つ関数が処理を行う間に呼ばれたフックは、その読み込みが終わるのを待てない。
#[test]
fn 待つ間のフックの中では処理中の読み込みを待てない() {
    let _lock = common::lock();
    let dx = Rc::new(init());
    let after = image(4, 2, 90);
    let options = GraphOptions {
        alpha_image_load: false,
        ..Default::default()
    };
    let graph = dx.make_graph(4, 2).unwrap();
    let hold = Hold::start(&dx);
    Notify::install(&dx, png(&dx, &after));
    let load = dx.async_load();
    let first = Cell::new(Some(load.re_create_graph(&graph, "a", &options)));
    let second = load.re_create_graph(&graph, "b", &options);
    let third = Cell::new(Some(load.re_create_graph(&graph, "c", &options)));
    let other = Cell::new(Some(load.create_graph("d", &options)));
    let other_pixels = Rc::new(RefCell::new(None));
    let results = Rc::new(RefCell::new(Vec::new()));
    let (weak, record) = (Rc::downgrade(&dx), Rc::clone(&results));
    let record_pixels = Rc::clone(&other_pixels);
    set_message_hook(&dx, move |message, _| {
        if message == WM_APP
            && let Some(task) = first.take()
        {
            let dx = weak.upgrade().unwrap();
            let all = dx.wait_handle_async_load_all().map(drop);
            let third = dx.wait_handle_async_load(third.take().unwrap());
            let first = dx.wait_handle_async_load(task);
            record.borrow_mut().extend([all, third, first]);
            // 関係のない読み込みは、待てる。
            let other = dx.wait_handle_async_load(other.take().unwrap()).unwrap();
            record_pixels.replace(Some(pixels(&dx, &other)));
        }
    });
    dx.wait_handle_async_load(second).unwrap();
    let busy = Err(AsyncLoadError::Busy.into());
    assert_eq!(*results.borrow(), [busy.clone(), busy.clone(), busy]);
    let expected = dx.create_graph(&after, &options).unwrap();
    let expected = pixels(&dx, &expected);
    assert_eq!(pixels(&dx, &graph), expected);
    assert_eq!(other_pixels.take(), Some(expected));
    hold.release(&dx);
    assert_eq!(dx.wait_handle_async_load_all(), Ok(true));
}

/// 同じ画像を直接には共有しない読み込みも、間の読み込みを通して、始めた順に終える。
#[test]
fn 順番のつながった読み込みをすべて終える() {
    let _lock = common::lock();
    let dx = common::builder().async_load_thread_num(1).init().unwrap();
    let options = GraphOptions::default();
    let division = GraphDivision::new(2, 2, 1, 2, 2);
    let graphs = [(); 2].map(|()| dx.make_graph(2, 2).unwrap());
    let small = image(2, 2, 200);
    let both = base_image(ColorData::ARGB8, 4, &[GREEN; 8]);
    let expected = dx.create_graph(&small, &options).unwrap();
    let expected = [vec![GREEN; 4], pixels(&dx, &expected)];
    let load = dx.async_load();
    let first = load.re_create_graph(&graphs[0], &small, &options);
    let second = load.re_create_div_graph(&graphs, &both, &division, &options);
    let last = load.re_create_graph(&graphs[1], &small, &options);
    dx.wait_handle_async_load(last).unwrap();
    for task in [&first, &second] {
        assert_eq!(dx.check_handle_async_load(task), Ok(false));
    }
    for (actual, expected) in graphs.iter().zip(&expected) {
        assert_eq!(&pixels(&dx, actual), expected);
    }
}

#[test]
fn マスクを読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let load = dx.async_load();
    let gray = base_image(
        ColorData::XRGB8,
        4,
        &[0, 40, 255, 7, 9, 100, 200, 1].map(|v| [v, v, v, 255]),
    );
    let path = dir.0.join("mask.png");
    dx.save_base_image_to_png(&path, &gray, 6).unwrap();
    let state = |mask: &Mask| (mask.size(), mask.data().to_vec());
    let expected = state(&dx.load_mask(&path).unwrap());
    let actual = finish(&dx, load.load_mask(&path)).unwrap();
    assert_eq!(state(&actual), expected);
    let actual = finish(&dx, load.create_mask(&gray)).unwrap();
    assert_eq!(state(&actual), expected);

    let division = GraphDivision::new(3, 2, 2, 2, 1);
    let states = |masks: Vec<Mask>| masks.iter().map(state).collect::<Vec<_>>();
    let expected = states(dx.load_div_mask(&path, &division).unwrap());
    assert_eq!(expected.len(), 3);
    let actual = finish(&dx, load.load_div_mask(&path, &division)).unwrap();
    assert_eq!(states(actual), expected);
    let actual = finish(&dx, load.create_div_mask(&gray, &division)).unwrap();
    assert_eq!(states(actual), expected);
    let outside = GraphDivision::new(1, 1, 1, 5, 1);
    let expected = dx.create_div_mask(&gray, &outside).unwrap_err();
    assert_eq!(
        finish(&dx, load.create_div_mask(&gray, &outside)).map(drop),
        Err(expected)
    );
}

#[test]
fn イメージを読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let load = dx.async_load();
    let file = png(&dx, &image(5, 3, 40));
    let path = dir.0.join("image.png");
    std::fs::write(&path, &file).unwrap();
    // 大きさ、形式、画素のすべてを比べる。
    let debug = |image: &dyn Debug| format!("{image:?}");
    for reverse in [false, true] {
        let options = LoadImageOptions {
            reverse,
            ..Default::default()
        };
        let expected = dx
            .create_base_image_to_file(&path, &options)
            .map(|image| debug(&image));
        let actual = load.create_base_image_to_file(&path, &options);
        assert_eq!(finish(&dx, actual).map(|image| debug(&image)), expected);
        let actual = load.create_base_image_to_mem(&file[..], &options);
        assert_eq!(finish(&dx, actual).map(|image| debug(&image)), expected);
        let expected = dx
            .create_graph_image_to_file(&path, &options)
            .map(|image| debug(&image));
        let actual = load.create_graph_image_to_file(&path, &options);
        assert_eq!(finish(&dx, actual).map(|image| debug(&image)), expected);
        let actual = load.create_graph_image_to_mem(&file[..], &options);
        assert_eq!(finish(&dx, actual).map(|image| debug(&image)), expected);
    }
}

#[test]
fn 読めない画像はエラーになる() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let load = dx.async_load();
    dir.write("text", "画像ではない");
    let options = GraphOptions::default();
    let image_options = LoadImageOptions::default();
    let division = GraphDivision::new(1, 1, 1, 1, 1);
    for name in ["none", "text"] {
        let path: PathBuf = dx.convert_full_path(dir.0.join(name), None).unwrap();
        let expected = dx.load_graph(&path).unwrap_err();
        let check = |result: Result<(), Error>| assert_eq!(result, Err(expected.clone()));
        check(finish(&dx, load.load_graph(&path)).map(drop));
        check(finish(&dx, load.load_graph_with_options(&path, &options)).map(drop));
        check(finish(&dx, load.create_graph(path.as_path(), &options)).map(drop));
        check(finish(&dx, load.load_div_graph(&path, &division)).map(drop));
        check(finish(&dx, load.load_mask(&path)).map(drop));
        check(finish(&dx, load.load_div_mask(&path, &division)).map(drop));
        check(finish(&dx, load.create_base_image_to_file(&path, &image_options)).map(drop));
        check(finish(&dx, load.create_graph_image_to_file(&path, &image_options)).map(drop));
        let graph = dx.make_graph(1, 1).unwrap();
        check(finish(
            &dx,
            load.re_create_graph(&graph, path.as_path(), &options),
        ));
        let graphs = [graph];
        check(finish(
            &dx,
            load.re_create_div_graph(&graphs, path.as_path(), &division, &options),
        ));
    }
    assert_eq!(dx.handle_num(HandleType::Graph), 0);
}

#[test]
fn 描画を使わない設定と別のdxの画像を拒否する() {
    let _lock = common::lock();
    let dx = init();
    let foreign = dx.make_graph(1, 1).unwrap();
    dx.end().unwrap();
    let dx = init();
    let options = GraphOptions::default();
    let load = dx.async_load();
    let image = image(1, 1, 0);
    let task = load.re_create_graph(&foreign, &image, &options);
    assert_eq!(failed(&dx, task), Error::HandleOwnerMismatch);
    let division = GraphDivision::new(1, 1, 1, 1, 1);
    let task = load.re_create_div_graph(&[foreign], &image, &division, &options);
    assert_eq!(failed(&dx, task), Error::HandleOwnerMismatch);
    dx.end().unwrap();

    let dx = common::builder().not_draw(true).init().unwrap();
    let load = dx.async_load();
    let disabled = dx.make_graph(1, 1).unwrap_err();
    assert!(matches!(disabled, Error::Graphics(_)));
    let gate = Gate::install(&dx, &[]);
    assert_eq!(failed(&dx, load.load_graph("a")), disabled);
    assert_eq!(failed(&dx, load.make_graph(1, 1)), disabled);
    assert_eq!(failed(&dx, load.make_shadow_map(1, 1)), disabled);
    assert!(gate.opened().is_empty());
    // イメージの読み込みは、描画を使わない。
    let file = png(&dx, &image);
    let task = load.create_base_image_to_mem(file, &LoadImageOptions::default());
    assert_eq!(finish(&dx, task).unwrap().width(), 1);
}

#[test]
fn デバイスを失っても読み込んだ画像を戻す() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let load = dx.async_load();
    let options = GraphOptions::default();
    let image = image(4, 2, 5);
    let path = dir.0.join("image.png");
    std::fs::write(&path, png(&dx, &image)).unwrap();
    let expected = pixels(&dx, &dx.create_graph(&image, &options).unwrap());
    let whole = finish(&dx, load.create_graph(&image, &options)).unwrap();
    let file = finish(&dx, load.load_graph(&path)).unwrap();
    let division = GraphDivision::new(2, 2, 1, 2, 2);
    let divided = finish(&dx, load.create_div_graph(&image, &division, &options)).unwrap();
    let replaced = dx.make_graph(4, 2).unwrap();
    finish(&dx, load.re_create_graph(&replaced, &image, &options)).unwrap();
    let blank = common::graph::base_image(ColorData::ARGB8, 4, &[RED; 8]);
    let replaced_div = dx.create_div_graph(&blank, &division, &options).unwrap();
    let task = load.re_create_div_graph(&replaced_div, &image, &division, &options);
    finish(&dx, task).unwrap();
    // 失う前に始めた読み込みも、作り直した後のデバイスで終わる。
    let loading = load.create_graph(&image, &options);
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    dx.screen_flip().unwrap();
    let loading = dx.wait_handle_async_load(loading).unwrap();
    for graph in [
        &whole,
        &file,
        &divided[1],
        &replaced,
        &replaced_div[0],
        &loading,
    ] {
        assert_eq!(pixels(&dx, graph), expected);
    }

    // 作り直せない間に組み立てると、失敗を結果として返す。
    let task = load.create_graph(&image, &options);
    fail_device_rebuilds(&dx, 1, None);
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    dx.screen_flip().unwrap_err();
    assert!(matches!(
        dx.wait_handle_async_load(task),
        Err(Error::Graphics(GraphicsError::DeviceLost { .. }))
    ));
}

/// 利用者の読み込み方法が相対パスを受け取っても、復旧するときは、始めたときのフォルダーのファイルを読む。
#[test]
fn フォルダーを変えた後に復旧しても同じファイルを読む() {
    let _lock = common::lock();
    let (dir, other) = (TempDir::new(), TempDir::new());
    let dx = init();
    let load = dx.async_load();
    let (options, division) = (GraphOptions::default(), GraphDivision::new(2, 2, 1, 2, 2));
    let image = image(4, 2, 5);
    let white = base_image(ColorData::ARGB8, 4, &[[255; 4]; 8]);
    for (dir, image) in [(&dir, &image), (&other, &white)] {
        dir.write("i.png", png(&dx, image));
        dir.write("mask.png", png(&dx, image));
    }
    let _restore = common::RestoreDir::change(&dir.0);
    let full_path = std::env::current_dir().unwrap().join("i.png");
    let _count = CountOpened::install(&dx);
    let expected = dx.create_graph(&image, &options).unwrap();
    let expected = pixels(&dx, &expected);
    let whole = finish(&dx, load.load_graph("i.png")).unwrap();
    assert_eq!(dx.graph_file_path(&whole), Ok(Some(full_path)));
    let divided = finish(&dx, load.load_div_graph("i.png", &division)).unwrap();
    let replaced = dx.make_graph(4, 2).unwrap();
    finish(&dx, load.re_create_graph(&replaced, "i.png", &options)).unwrap();
    let replaced_div = dx.create_div_graph(&white, &division, &options).unwrap();
    let task = load.re_create_div_graph(&replaced_div, "i.png", &division, &options);
    finish(&dx, task).unwrap();
    let source = AlphaMasked {
        image: "i.png",
        alpha_mask: "mask.png",
    };
    let masked = finish(&dx, load.create_graph(source, &options)).unwrap();
    let expected_mask = pixels(&dx, &masked);
    std::env::set_current_dir(&other.0).unwrap();
    common::device::recover(&dx);
    for graph in [&whole, &divided[0], &replaced, &replaced_div[0]] {
        assert_eq!(pixels(&dx, graph), expected);
    }
    assert_eq!(pixels(&dx, &masked), expected_mask);
    assert_ne!(expected_mask, [[255; 4]; 8]);
}

/// 値で渡す作成元と、リソース、ミップマップのある画像、ブレンド画像。
#[test]
fn いろいろな作成元から同じ画像を作る() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let load = dx.async_load();
    let options = GraphOptions::default();
    let image = image(2, 2, 40);
    let data: Vec<u8> = (0..20).collect();
    let mip_mapped =
        TextureImage::new(ColorData::ARGB8.into(), 2, 2, 2, false, data[..].into()).unwrap();
    let mip_maps = |graph: &Graph| {
        assert_eq!(dx.graph_mipmap_count(graph), Ok(2));
        [0, 1].map(|mip_map| read_back_graph(&dx, graph, mip_map).unwrap())
    };
    let expected = mip_maps(&dx.create_graph(&mip_mapped, &options).unwrap());
    let actual = finish(&dx, load.create_graph(&mip_mapped, &options)).unwrap();
    assert_eq!(mip_maps(&actual), expected);
    let actual = finish(&dx, load.create_graph(mip_mapped, &options)).unwrap();
    assert_eq!(mip_maps(&actual), expected);
    let expected = dx.create_graph(&image, &options).unwrap();
    let actual = finish(&dx, load.create_graph(image.clone(), &options)).unwrap();
    assert_same(&dx, &actual, &expected);

    // 24ビットの、下から上へ並ぶ、1×2画素のビットマップのリソース。
    let mut bitmap = vec![0_u8; 40];
    bitmap[..16].copy_from_slice(&[40, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 24, 0]);
    bitmap.extend([1, 2, 3, 0, 4, 5, 6, 0]);
    let bitmap_type = PCWSTR(std::ptr::without_provenance(2));
    let bitmap_module = common::resource_module(&dir.0, bitmap_type, w!("TITLE"), &bitmap);
    let other = TempDir::new();
    let file_module = common::resource_module(&other.0, w!("PNG"), w!("PLAYER"), &png(&dx, &image));
    let bitmap = ResourceGraph::Bitmap("TITLE".into());
    let file = ResourceGraph::File {
        name: "PLAYER".into(),
        kind: "PNG".into(),
    };
    for (module, source, missing) in [(bitmap_module, bitmap, file), (file_module, file, bitmap)] {
        // SAFETY: 設定を戻すまで、モジュールを解放しない。
        unsafe { dx.set_resource_module(Some(module)) };
        let expected = dx.create_graph(&source, &options).unwrap();
        let error = dx.create_graph(&missing, &options).map(drop).unwrap_err();
        assert_eq!(failed(&dx, load.create_graph(missing, &options)), error);
        let actual = load.create_graph(source, &options);
        let by_reference: &ResourceGraph<'_> = &source;
        let by_reference = load.create_graph(by_reference, &options);
        // SAFETY: 設定を戻した後で解放し、以後は使わない。
        unsafe {
            dx.set_resource_module(None);
            FreeLibrary(module).unwrap();
        }
        assert_same(&dx, &finish(&dx, actual).unwrap(), &expected);
        assert_same(&dx, &result(&dx, by_reference).unwrap(), &expected);
    }

    // ブレンド画像では、アルファマスクを使わない。誤りがあっても、気にしない。
    let options = GraphOptions {
        blend_graph: true,
        ..Default::default()
    };
    let masked = AlphaMasked {
        image: &image,
        alpha_mask: &b"broken"[..],
    };
    let expected = dx.create_graph(&masked, &options).unwrap();
    let actual = finish(&dx, load.create_graph(masked, &options)).unwrap();
    assert_same(&dx, &actual, &expected);
    let masked = AlphaMasked {
        image: &image,
        alpha_mask: ResourceGraph::Bitmap("NONE".into()),
    };
    let same = dx.create_graph(&masked, &options).unwrap();
    assert_same(&dx, &same, &expected);
    let actual = finish(&dx, load.create_graph(masked, &options)).unwrap();
    common::device::recover(&dx);
    assert_same(&dx, &actual, &expected);
}

/// 読み込みを始めた後、ファイルを開く前にフォルダーを変えても、始めたときのフォルダーのファイルを読む。
#[test]
fn 始めたときのフォルダーのファイルを読む() {
    let _lock = common::lock();
    let (dir, other) = (TempDir::new(), TempDir::new());
    let dx = init();
    let load = dx.async_load();
    let options = LoadImageOptions::default();
    dir.write("i.png", png(&dx, &image(4, 2, 5)));
    dir.write("font.dft", DataFont::default().build());
    let code = "float4 main() : SV_Target { return 1; }";
    dir.write("ps", compile(code, "ps_4_0"));
    let _restore = common::RestoreDir::change(&dir.0);
    let hold = Hold::start(&dx);
    let graph = load.load_graph("i.png");
    let base_image = load.create_base_image_to_file("i.png", &options);
    let graph_image = load.create_graph_image_to_file("i.png", &options);
    let font = load.load_font_data_to_handle("font.dft", &FontDataOptions::default());
    let shader = load.load_pixel_shader("ps");
    std::env::set_current_dir(&other.0).unwrap();
    hold.release(&dx);
    result(&dx, graph).unwrap();
    result(&dx, base_image).unwrap();
    result(&dx, graph_image).unwrap();
    result(&dx, font).unwrap();
    result(&dx, shader).unwrap();
}

#[test]
fn 分割の指定を読む前に確かめる() {
    let _lock = common::lock();
    let dx = init();
    let load = dx.async_load();
    let image = image(4, 4, 0);
    let options = GraphOptions::default();
    for division in [
        GraphDivision::new(0, 1, 1, 1, 1),
        GraphDivision::new(1, 0, 1, 1, 1),
        GraphDivision::new(5, 2, 2, 1, 1),
        GraphDivision::new(1, 1, 1, 0, 1),
    ] {
        let expected = dx
            .create_div_graph(&image, &division, &options)
            .map(drop)
            .unwrap_err();
        let task = load.create_div_graph(&image, &division, &options);
        assert_eq!(failed(&dx, task), expected);
    }
}

/// 利用者の画像の読み込み関数も、始めたときのものを、別のスレッドで使う。
#[test]
fn 利用者の画像の読み込み関数を使う() {
    let _lock = common::lock();
    let dx = init();
    let load = dx.async_load();
    let threads = Arc::new(Mutex::new(Vec::new()));
    let function: Arc<dyn UserGraphLoadFunction> = {
        let threads = Arc::clone(&threads);
        Arc::new(move |data: &[u8]| {
            threads.lock().unwrap().push(thread::current().id());
            assert_ne!(data, b"panic", "読み込み関数");
            Ok((data == b"mine").then(|| image(2, 1, 7).into()))
        })
    };
    dx.add_user_graph_load_function(function.clone()).unwrap();
    let options = GraphOptions::default();
    let graph = load.create_graph(b"mine", &options);
    let base_image = load.create_base_image_to_mem(b"mine", &LoadImageOptions::default());
    let panics = load.create_graph(b"panic", &options);
    dx.sub_user_graph_load_function(&function).unwrap();
    let graph = finish(&dx, graph).unwrap();
    let expected = dx.create_graph(&image(2, 1, 7), &options).unwrap();
    assert_same(&dx, &graph, &expected);
    assert_eq!(result(&dx, base_image).unwrap().width(), 2);
    let Err(Error::AsyncLoad(AsyncLoadError::Panicked { message })) = result(&dx, panics) else {
        panic!("panicが結果にならない");
    };
    assert!(message.contains("読み込み関数"), "{message}");
    let task = load.create_graph(b"mine", &options);
    let expected = dx.create_graph(b"mine", &options).map(drop).unwrap_err();
    assert_eq!(finish(&dx, task).map(drop), Err(expected));
    let threads = threads.lock().unwrap();
    assert_eq!(threads.len(), 3);
    assert!(!threads.contains(&thread::current().id()));
}

#[test]
fn シェーダーを読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let load = dx.async_load();
    let vertex = compile(FULL_SCREEN, "vs_4_0");
    let pixel = compile(
        "cbuffer C : register(b0) { float4 value; }
        float4 main() : SV_Target { return value; }",
        "ps_4_0",
    );
    let geometry = compile(
        "struct P { float4 position : SV_Position; };
        [maxvertexcount(3)]
        void main(triangle P input[3], inout TriangleStream<P> stream) {
            for (int i = 0; i < 3; i++) stream.Append(input[i]);
        }",
        "gs_4_0",
    );
    for (name, code) in [("vs", &vertex), ("ps", &pixel), ("gs", &geometry)] {
        std::fs::write(dir.0.join(name), code).unwrap();
    }
    let buffer = finish(&dx, load.create_shader_constant_buffer(16)).unwrap();
    let draw = |vertex: &VertexShader, pixel: &PixelShader| {
        clear(&dx, BLUE);
        dx.set_use_vertex_shader(Some(vertex)).unwrap();
        dx.set_use_pixel_shader(Some(pixel)).unwrap();
        dx.write_shader_constant_buffer(&buffer, 0, &[1.0_f32, 0.0, 1.0, 1.0])
            .unwrap();
        dx.update_shader_constant_buffer(&buffer).unwrap();
        dx.set_shader_constant_buffer(Some(&buffer), ShaderType::Pixel, 0)
            .unwrap();
        common::shader::draw(&dx);
        assert_eq!(screen(&dx).pixel(3, 3), [255, 0, 255, 255]);
    };
    draw(
        &finish(&dx, load.load_vertex_shader(dir.0.join("vs"))).unwrap(),
        &finish(&dx, load.load_pixel_shader(dir.0.join("ps"))).unwrap(),
    );
    draw(
        &finish(&dx, load.load_vertex_shader_from_mem(&vertex[..])).unwrap(),
        &finish(&dx, load.load_pixel_shader_from_mem(&pixel[..])).unwrap(),
    );
    finish(&dx, load.load_geometry_shader(dir.0.join("gs"))).unwrap();
    finish(&dx, load.load_geometry_shader_from_mem(geometry)).unwrap();

    // 種類の違うコードと、壊れたコード。
    for code in [pixel, b"broken".to_vec()] {
        let expected = dx.load_vertex_shader_from_mem(&code).unwrap_err();
        let task = load.load_vertex_shader_from_mem(&code[..]);
        assert_eq!(finish(&dx, task).map(drop), Err(expected));
        let expected = dx.load_geometry_shader_from_mem(&code).unwrap_err();
        let task = load.load_geometry_shader_from_mem(&code[..]);
        assert_eq!(finish(&dx, task).map(drop), Err(expected));
    }
    let expected = dx.load_pixel_shader_from_mem(&vertex).unwrap_err();
    let task = load.load_pixel_shader_from_mem(vertex);
    assert_eq!(finish(&dx, task).map(drop), Err(expected));
    let missing = dx.convert_full_path(dir.0.join("none"), None).unwrap();
    let expected = dx.load_pixel_shader(&missing).unwrap_err();
    let task = load.load_pixel_shader(&missing);
    assert_eq!(finish(&dx, task).map(drop), Err(expected));
    for size in [0, 65537] {
        let expected = dx.create_shader_constant_buffer(size).unwrap_err();
        let task = load.create_shader_constant_buffer(size);
        assert_eq!(finish(&dx, task).map(drop), Err(expected));
    }
}

#[test]
fn シャドウマップを作る() {
    let _lock = common::lock();
    let dx = init();
    let load = dx.async_load();
    let map = finish(&dx, load.make_shadow_map(64, 32)).unwrap();
    assert_eq!(read_back_shadow_map(&dx, &map).unwrap().len(), 64 * 32);
    dx.shadow_map_draw(&map, || Ok(())).unwrap();
    for (width, height) in [(0, 1), (1, 0), (16385, 1)] {
        let expected = dx.make_shadow_map(width, height).map(drop);
        assert!(expected.is_err());
        let task = load.make_shadow_map(width, height);
        assert_eq!(finish(&dx, task).map(drop), expected);
    }
}

#[test]
fn フォントを読み込む() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = init();
    let load = dx.async_load();
    let data = DataFont {
        chars: vec![DataChar::new(
            'A',
            [0, 0, 4],
            &["#.#", ".#.", "###"],
            |byte| if byte == b'#' { 255 } else { 0 },
        )],
        ..Default::default()
    };
    let file = data.build();
    let path = dir.0.join("font.dft");
    std::fs::write(&path, &file).unwrap();
    let options = FontDataOptions {
        edge_size: 1,
        ..Default::default()
    };
    let draw = |font: &Font| {
        clear(&dx, BLUE);
        dx.draw_string_to_handle(1, 1, "AA", get_color(255, 0, 0), font)
            .unwrap();
        (dx.font_size_to_handle(font).unwrap(), screen(&dx).pixels)
    };
    let expected = draw(&dx.load_font_data_to_handle(&path, &options).unwrap());
    let actual = finish(&dx, load.load_font_data_to_handle(&path, &options)).unwrap();
    assert_eq!(draw(&actual), expected);
    let task = load.load_font_data_from_mem_to_handle(&file[..], &options);
    assert_eq!(draw(&finish(&dx, task).unwrap()), expected);
    let font_options = FontOptions {
        size: 20,
        ..Default::default()
    };
    let expected = draw(&dx.create_font_to_handle(&font_options).unwrap());
    let actual = finish(&dx, load.create_font_to_handle(&font_options)).unwrap();
    assert_eq!(draw(&actual), expected);

    let expected = dx
        .load_font_data_from_mem_to_handle(b"broken", &options)
        .unwrap_err();
    let task = load.load_font_data_from_mem_to_handle(b"broken", &options);
    assert_eq!(finish(&dx, task).map(drop), Err(expected));
    let missing = dx.convert_full_path(dir.0.join("none"), None).unwrap();
    let expected = dx.load_font_data_to_handle(&missing, &options).unwrap_err();
    let task = load.load_font_data_to_handle(&missing, &options);
    assert_eq!(finish(&dx, task).map(drop), Err(expected));
    // 設定の誤りは、ファイルを読んでから返す。
    let invalid = FontDataOptions {
        cache_char_num: Some(0),
        ..Default::default()
    };
    let missing = dx.convert_full_path(dir.0.join("none"), None).unwrap();
    for path in [&path, &missing] {
        let expected = dx.load_font_data_to_handle(path, &invalid).unwrap_err();
        let task = load.load_font_data_to_handle(path, &invalid);
        assert_eq!(finish(&dx, task).map(drop), Err(expected));
    }
    let expected = dx
        .load_font_data_from_mem_to_handle(b"broken", &invalid)
        .unwrap_err();
    let task = load.load_font_data_from_mem_to_handle(b"broken", &invalid);
    assert_eq!(finish(&dx, task).map(drop), Err(expected));
    let zero = FontOptions {
        size: 0,
        ..Default::default()
    };
    let expected = dx.create_font_to_handle(&zero).unwrap_err();
    let task = load.create_font_to_handle(&zero);
    assert_eq!(finish(&dx, task).map(drop), Err(expected));
}
