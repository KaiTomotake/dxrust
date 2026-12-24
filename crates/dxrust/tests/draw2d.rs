//! 画像ハンドルと、変形しない描画の試験。

#![cfg(windows)]

mod common;

use std::sync::Arc;

use common::{
    TempDir,
    assert_pixels,
    graph::{Rgba, alpha_graph, base_image, clear, color, load, opaque_graph, screen},
};
use dxrust::{
    BaseImage,
    BlendMode,
    ChannelFormat,
    ChannelType,
    ColorData,
    CompressedFormat,
    CoreError,
    DrawMode,
    Dx,
    Error,
    Graph,
    GraphicsError,
    ImageError,
    Rect,
    SwapEffect,
    TextureFormat,
    TextureImage,
    UserGraphLoadFunction,
    testing::{
        bound_sampler,
        presentation,
        read_back_compressed_graph,
        read_back_graph,
        set_message_hook,
    },
};

const BACK: Rgba = [9, 8, 7, 6];

fn image_error<T>(error: ImageError) -> Result<T, Error> {
    Err(Error::Core(CoreError::Image(error)))
}

/// 画素ごとに違う色。どの成分も0にならない。
fn pattern(x: u32, y: u32) -> Rgba {
    [
        (x * 7 % 250 + 1) as u8,
        (y * 11 % 250 + 1) as u8,
        ((x * 3 + y * 5) % 250 + 1) as u8,
        255,
    ]
}

fn pattern_graph(dx: &Dx, width: u32, height: u32) -> Graph {
    let pixels: Vec<_> = (0..width * height)
        .map(|i| pattern(i % width, i / width))
        .collect();
    opaque_graph(dx, width, &pixels)
}

/// `(left, top)`から描いた`pattern_graph`の、画面の座標での画素。
fn placed(x: u32, y: u32, (left, top): (i32, i32), (width, height): (u32, u32)) -> Option<Rgba> {
    let u = u32::try_from(x as i32 - left).ok().filter(|&u| u < width)?;
    let v = u32::try_from(y as i32 - top).ok().filter(|&v| v < height)?;
    Some(pattern(u, v))
}

#[test]
fn 画像の画素を指定した位置に描く() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let size = (30, 20);
    let graph = pattern_graph(&dx, size.0, size.1);
    assert_eq!(dx.graph_size(&graph), Ok((30, 20)));
    assert_eq!(dx.graph_size_f(&graph), Ok((30.0, 20.0)));
    // 画面の内側、4つの角、完全に外側。
    for position in [
        (0, 0),
        (37, 51),
        (-29, -19),
        (-7, 230),
        (311, -3),
        (319, 239),
        (320, 0),
        (0, -20),
        (i32::MAX, i32::MIN),
    ] {
        clear(&dx, BACK);
        dx.draw_graph(position.0, position.1, &graph, false)
            .unwrap();
        assert_pixels(&screen(&dx), |x, y| {
            placed(x, y, position, size).unwrap_or(BACK)
        });
        // 小数の座標でも、整数の位置なら同じ結果になる。
        clear(&dx, BACK);
        dx.draw_graph_f(position.0 as f32, position.1 as f32, &graph, false)
            .unwrap();
        assert_pixels(&screen(&dx), |x, y| {
            placed(x, y, position, size).unwrap_or(BACK)
        });
    }
}

#[test]
fn 小数の座標では中心が画像に入る画素を描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(12, 10).init().unwrap();
    let graph = pattern_graph(&dx, 5, 4);
    // 画素の中心は.5にある。2.4からは画素2、2.6からは画素3が最初になる。
    // -0.6からでは画素-1が最初で、画面には画像の2行目から入る。
    for ((x, y), first) in [
        ((2.4, 3.4), (2, 3)),
        ((2.6, 3.4), (3, 3)),
        ((2.4, 3.6), (2, 4)),
        ((-1.4, -0.6), (-1, -1)),
    ] {
        clear(&dx, BACK);
        dx.draw_graph_f(x, y, &graph, false).unwrap();
        assert_pixels(&screen(&dx), |x, y| {
            placed(x, y, first, (5, 4)).unwrap_or(BACK)
        });
    }
}

#[test]
fn 線形補間では隣の画素と混ぜる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(6, 1).init().unwrap();
    assert_eq!(dx.draw_mode(), DrawMode::Nearest);
    let texels = [[40, 80, 200, 255], [120, 240, 40, 255], [200, 4, 80, 255]];
    let graph = opaque_graph(&dx, 3, &texels);
    dx.set_draw_mode(DrawMode::Bilinear);
    assert_eq!(dx.draw_mode(), DrawMode::Bilinear);
    clear(&dx, BACK);
    dx.draw_graph_f(1.25, 0.0, &graph, false).unwrap();
    // 画素の中心は、画像の座標で1/4だけ左にずれる。端では、端の画素を使う。
    // 重みの1/4と3/4は、仕様が定める8ビット以上の重みで正確に表せ、結果も整数になるため、完全に一致する。
    assert_pixels(&screen(&dx), |x, _| match x {
        1 => texels[0],
        2 => [100, 200, 80, 255],
        3 => [180, 63, 70, 255],
        _ => BACK,
    });

    // 整数の位置では、元の画素のままになる。
    clear(&dx, BACK);
    dx.draw_graph(1, 0, &graph, false).unwrap();
    assert_pixels(&screen(&dx), |x, _| match x {
        1..=3 => texels[x as usize - 1],
        _ => BACK,
    });
}

#[test]
fn 線形補間では上下の画素とも混ぜる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 4).init().unwrap();
    let texels = [[40, 80, 200, 255], [120, 240, 40, 255]];
    let graph = opaque_graph(&dx, 1, &texels);
    dx.set_draw_mode(DrawMode::Bilinear);
    for (top, first) in [(1.25, true), (0.75, false)] {
        clear(&dx, BACK);
        dx.draw_graph_f(0.0, top, &graph, false).unwrap();
        // 上に1/4だけずれると上の端、下に1/4だけずれると下の端で、反対側の画素が混ざらない。
        assert_pixels(&screen(&dx), |_, y| match (y, first) {
            (1, true) => texels[0],
            // 1/4と3/4の重みで混ぜる。
            (2, true) => [100, 200, 80, 255],
            (1, false) => [60, 120, 160, 255],
            (2, false) => texels[1],
            _ => BACK,
        });
    }
}

#[test]
fn 線形補間した小数の座標では透過色との境目を混ぜる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 1).init().unwrap();
    let graph = opaque_graph(&dx, 3, &[[0, 0, 0, 0], [200, 100, 40, 0], [0, 0, 0, 0]]);
    dx.set_draw_mode(DrawMode::Bilinear);

    clear(&dx, [100, 100, 100, 255]);
    dx.draw_graph_f(0.25, 0.0, &graph, true).unwrap();
    let image = screen(&dx);
    // 画素0は透明。画素1は色とアルファが3/4、画素2は1/4になり、アルファブレンドする。
    assert_eq!(image.pixel(0, 0), [100, 100, 100, 255]);
    for (x, rate) in [(1, 0.75), (2, 0.25)] {
        for (channel, texel) in [200.0, 100.0, 40.0].into_iter().enumerate() {
            let expected = texel * rate * rate + 100.0 * (1.0 - rate);
            let actual = f64::from(image.pixel(x, 0)[channel]);
            // 重みの1/4は正確に表せる。描画する色、アルファ、掛けた2つの値の丸めの誤差は、それぞれ0.6以下である。
            assert!((actual - expected).abs() <= 2.4, "{actual} {expected}");
        }
    }

    // 整数の座標では、混ぜずに、アルファが16より大きい画素だけを描く。
    clear(&dx, [100, 100, 100, 50]);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    assert_pixels(&screen(&dx), |x, _| match x {
        1 => [200, 100, 40, 255],
        _ => [100, 100, 100, 50],
    });
}

#[test]
fn 線形補間する小数の座標のほかでは透過色だけの画像を混ぜない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    // `make_graph`で作った画像のアルファは、描くかを決めるためだけに使う。
    let graph = dx.make_graph(2, 1).unwrap();
    let texel = [200, 100, 50, 102];
    dx.fill_graph(&graph, color(texel)).unwrap();
    for draw_mode in [DrawMode::Nearest, DrawMode::Bilinear, DrawMode::Anisotropic] {
        dx.set_draw_mode(draw_mode);
        clear(&dx, [100, 100, 100, 255]);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        assert_eq!(screen(&dx).pixel(0, 0), texel, "{draw_mode:?}");

        clear(&dx, [100, 100, 100, 255]);
        dx.draw_graph_f(-0.25, 0.0, &graph, true).unwrap();
        let expected = match draw_mode {
            // 色は 200 * 0.4 + 100 * 0.6 など、アルファは 102 * 0.4 + 255 * 0.6 = 40.8 + 153
            DrawMode::Bilinear => [140, 100, 80, 194],
            _ => texel,
        };
        assert_eq!(screen(&dx).pixel(0, 0), expected, "{draw_mode:?}");
    }
}

#[test]
fn アルファを持つ画像では混ぜない設定でも不透明度に使う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    // 混ぜ合わせた結果。色は 200 * 0.2 + 100 * 0.8 など、アルファは 51 * 0.2 + 255 * 0.8 = 10.2 + 204
    let check = |graph: &Graph, expected: Rgba| {
        clear(&dx, [100, 100, 100, 255]);
        dx.draw_graph(0, 0, graph, true).unwrap();
        assert_eq!(screen(&dx).pixel(0, 0), expected);
    };
    let texel = [200, 100, 50, 51];
    let channels = [
        ChannelType::U8,
        ChannelType::U16,
        ChannelType::F16,
        ChannelType::F32,
    ]
    .map(|channel_type| ChannelFormat::new(4, channel_type).unwrap().into());
    for format in channels.into_iter().chain([ColorData::ARGB8]) {
        check(&load(&dx, format, 1, &[texel]), [120, 100, 90, 214]);
    }

    let dir = TempDir::new();
    let path = dir.0.join("image.bmp");
    dx.save_base_image_to_bmp(&path, &base_image(ColorData::RGB8, 1, &[texel]))
        .unwrap();
    let mask = base_image(ColorData::RGB8, 1, &[[51, 0, 0, 255]]);
    dx.save_base_image_to_bmp(dir.0.join("image_a.bmp"), &mask)
        .unwrap();
    check(&dx.load_graph(&path).unwrap(), [120, 100, 90, 214]);

    // 4ビットのアルファでは 3 / 15、8ビットでは 51 / 255。
    let color_block = dxt_color_block(RED565, BLUE565, 0);
    for (format, alpha_block) in [
        (CompressedFormat::Dxt3, [0x33; 8]),
        (CompressedFormat::Dxt5, [51, 0, 0, 0, 0, 0, 0, 0]),
    ] {
        let data = [alpha_block, color_block].concat();
        let format = TextureFormat::Compressed(format);
        let image = TextureImage::new(format, 4, 4, 1, false, data).unwrap();
        check(&load_texture(&dx, &image), [131, 80, 80, 214]);
    }
}

#[test]
fn 有限でない座標はエラーになる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 2, 2);
    for (x, y) in [
        (f32::NAN, 0.0),
        (0.0, f32::NAN),
        (f32::INFINITY, 0.0),
        (0.0, f32::NEG_INFINITY),
    ] {
        assert!(matches!(
            dx.draw_graph_f(x, y, &graph, false),
            Err(Error::Core(CoreError::InvalidArgument { .. }))
        ));
    }
    dx.draw_graph_f(f32::MAX, f32::MIN, &graph, false).unwrap();
    assert_pixels(&screen(&dx), |_, _| [0; 4]);
}

#[test]
fn コールバックのpanicを引数の誤りより先に再開する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 1, 1);
    // WM_APP
    set_message_hook(&dx, |id, _| assert_ne!(id, 0x8000, "フック"));
    let hwnd = dx.main_window_handle().unwrap();
    // SAFETY: ポインターを含まないメッセージを、このスレッドのウィンドウに送る。
    unsafe {
        dxrust::windows::Win32::UI::WindowsAndMessaging::SendMessageW(hwnd, 0x8000, None, None)
    };
    let draw = || dx.draw_graph_f(f32::NAN, 0.0, &graph, false);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(draw)).is_err());
    assert!(matches!(
        draw(),
        Err(Error::Core(CoreError::InvalidArgument { .. }))
    ));
}

#[test]
fn 異方性フィルターで描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 2).init().unwrap();
    let plain = [40, 80, 120, 255];
    let plain_graph = opaque_graph(&dx, 4, &[plain; 8]);
    let edge = [[40, 0, 200, 255], [240, 0, 100, 255]];
    let edge_graph = opaque_graph(&dx, 2, &edge);
    assert_eq!(dx.max_anisotropy(), 1);
    dx.set_draw_mode(DrawMode::Anisotropic);
    assert_eq!(dx.draw_mode(), DrawMode::Anisotropic);
    for (value, expected) in [(0, 1), (1, 1), (2, 2), (16, 16), (17, 16), (255, 16)] {
        dx.set_max_anisotropy(value);
        assert_eq!(dx.max_anisotropy(), expected);
        // 使う画素と重みはドライバーが決めるため、どう選んでも同じ結果になる画像で確かめる。
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &plain_graph, false).unwrap();
        assert_pixels(&screen(&dx), |_, _| plain);

        // 画素の間では、両側の色の中間になる。
        clear(&dx, BACK);
        dx.draw_graph_f(0.4, 0.0, &edge_graph, false).unwrap();
        let [red, _, blue, _] = screen(&dx).pixel(1, 0);
        assert!((41..240).contains(&red) && (101..200).contains(&blue));
    }
}

#[test]
fn 補間の設定をデバイスに渡す() {
    // 拡大も縮小もしない描画では、異方性フィルターと線形補間を画素で区別できないため、設定を調べる。
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 1, 1);
    // `D3D11_FILTER_MIN_MAG_MIP_POINT`、`…_LINEAR`、`D3D11_FILTER_ANISOTROPIC`の値。
    let (point, linear, anisotropic) = (0, 0x15, 0x55);
    for (draw_mode, max_anisotropy, expected) in [
        (DrawMode::Nearest, 8, (point, None)),
        (DrawMode::Bilinear, 8, (linear, None)),
        (DrawMode::Anisotropic, 8, (anisotropic, Some(8))),
        // 直前と、最大の異方性だけが違う。
        (DrawMode::Anisotropic, 16, (anisotropic, Some(16))),
        (DrawMode::Anisotropic, 1, (anisotropic, Some(1))),
    ] {
        dx.set_draw_mode(draw_mode);
        dx.set_max_anisotropy(max_anisotropy);
        dx.draw_graph(0, 0, &graph, false).unwrap();
        let (filter, max_anisotropy) = bound_sampler(&dx).unwrap();
        // ほかのフィルターでは、使わない`MaxAnisotropy`をランタイムが書き換えることがある。
        let max_anisotropy = (draw_mode == DrawMode::Anisotropic).then_some(max_anisotropy);
        assert_eq!((filter, max_anisotropy), expected);
    }
}

#[test]
fn 続けて描いても画素の選び方ごとに分けて描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(7, 1).init().unwrap();
    let graph = opaque_graph(&dx, 2, &[[40, 0, 200, 255], [240, 0, 100, 255]]);
    // 画面を読まずに、設定だけを変えて描く。
    dx.draw_graph_f(0.25, 0.0, &graph, false).unwrap();
    dx.set_draw_mode(DrawMode::Bilinear);
    dx.draw_graph_f(3.25, 0.0, &graph, false).unwrap();
    let image = screen(&dx);
    assert_eq!(image.pixel(1, 0), [240, 0, 100, 255]);
    // 40 * 1/4 + 240 * 3/4、200 * 1/4 + 100 * 3/4
    assert_eq!(image.pixel(4, 0), [190, 0, 125, 255]);
}

#[test]
fn アルファのない画像では黒を透過する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(6, 1).init().unwrap();
    let pixels = [
        [0, 0, 0, 255],
        [1, 0, 0, 255],
        [0, 1, 0, 255],
        [0, 0, 1, 255],
        [255, 0, 255, 255],
        [255, 255, 255, 255],
    ];
    for format in [ColorData::XRGB8, ColorData::RGB8] {
        let graph = load(&dx, format, 6, &pixels);
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        assert_pixels(
            &screen(&dx),
            |x, _| {
                if x == 0 { BACK } else { pixels[x as usize] }
            },
        );
        dx.draw_graph(0, 0, &graph, false).unwrap();
        assert_pixels(&screen(&dx), |x, _| pixels[x as usize]);
    }

    // アルファを持つ画像の黒は、透過しない。
    let graph = alpha_graph(&dx, 6, &pixels);
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    assert_pixels(&screen(&dx), |x, _| pixels[x as usize]);
}

#[test]
fn 色のビット数が少ない画像とパレットの画像を読み込む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 1).init().unwrap();
    // 5ビットか6ビットで正確に表せる色。
    let pixels = [[255, 0, 0, 255], [0, 255, 255, 255], [0, 0, 0, 255]];
    for format in [ColorData::R5G6B5, ColorData::X1R5G5B5] {
        let graph = load(&dx, format, 3, &pixels);
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        assert_pixels(
            &screen(&dx),
            |x, _| if x == 2 { BACK } else { pixels[x as usize] },
        );
    }

    let mut image = BaseImage::new(3, 1, ColorData::PAL8).unwrap();
    for (i, &pixel) in pixels.iter().enumerate() {
        image.set_palette(i as u8 + 5, color(pixel)).unwrap();
        image.set_pixel_pal_code(i as i32, 0, i as u8 + 5).unwrap();
    }
    let dir = TempDir::new();
    let path = dir.0.join("palette.bmp");
    dx.save_base_image_to_bmp(&path, &image).unwrap();
    let graph = dx.load_graph(&path).unwrap();
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    assert_pixels(
        &screen(&dx),
        |x, _| if x == 2 { BACK } else { pixels[x as usize] },
    );
}

#[test]
fn 成分ごとの形式の画像を読み込む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 1).init().unwrap();
    let pixels = [[255, 102, 51, 255], [51, 255, 204, 0], [0, 0, 0, 255]];
    for (channel_type, channel_num) in [
        (ChannelType::U8, 1),
        (ChannelType::U8, 2),
        (ChannelType::U16, 1),
        (ChannelType::U16, 2),
        (ChannelType::U16, 4),
        (ChannelType::F16, 1),
        (ChannelType::F16, 2),
        (ChannelType::F16, 4),
        (ChannelType::F32, 1),
        (ChannelType::F32, 2),
        (ChannelType::F32, 4),
    ] {
        let format = ChannelFormat::new(channel_num, channel_type).unwrap();
        let graph = load(&dx, format.into(), 3, &pixels);
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        // ない色の成分は0、ないアルファは不透明になる。黒も描く。
        assert_pixels(&screen(&dx), |x, _| {
            let mut pixel = pixels[x as usize];
            if channel_num == 4 {
                if pixel[3] == 0 {
                    return BACK;
                }
            } else {
                pixel[3] = 255;
            }
            for channel in pixel.iter_mut().take(3).skip(channel_num.into()) {
                *channel = 0;
            }
            pixel
        });
    }
}

const CHANNEL_TYPES: [ChannelType; 4] = [
    ChannelType::U8,
    ChannelType::U16,
    ChannelType::F16,
    ChannelType::F32,
];

#[test]
fn 成分ごとの形式のミップマップとキューブマップを読み込む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 3).init().unwrap();
    for channel_type in CHANNEL_TYPES {
        for channel_num in [1, 2, 4] {
            let format = ChannelFormat::new(channel_num, channel_type).unwrap();
            // 1つの画素のデータ。どの成分も同じ値になる。
            let one = |value: u8| {
                let image = base_image(format.into(), 1, &[[value; 4]]);
                image.data()[..image.color_data().pixel_byte()].to_vec()
            };
            let mut expected = [255; 4];
            if channel_num < 4 {
                expected[usize::from(channel_num)..3].fill(0);
            }
            let format = TextureFormat::Normal(format.into());
            // 3×3、1×1のミップマップと、3×3の6つの面。小さい画像の行には、余白ができる。
            let mip_maps = [one(255).repeat(9), one(51)].concat();
            let faces = [one(255).repeat(9), one(51).repeat(45)].concat();
            for (mip_map_count, cube_map, data) in [(2, false, mip_maps), (1, true, faces)] {
                let image = TextureImage::new(format, 3, 3, mip_map_count, cube_map, data).unwrap();
                let graph = load_texture(&dx, &image);
                clear(&dx, BACK);
                dx.draw_graph(0, 0, &graph, true).unwrap();
                assert_pixels(&screen(&dx), |_, _| expected);
            }
        }
    }
}

#[test]
fn 三成分の画像は四成分にして読み込む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 1).init().unwrap();
    let pixels = [[255, 102, 51, 9], [51, 255, 204, 0], [0, 0, 0, 9]];
    for channel_type in CHANNEL_TYPES {
        let format = ChannelFormat::new(3, channel_type).unwrap();
        // 3成分の画像を保存できる形式がないため、読み込み関数で作る。
        let function: Arc<dyn UserGraphLoadFunction> =
            Arc::new(move |_: &[u8]| Ok(Some(base_image(format.into(), 3, &pixels).into())));
        dx.add_user_graph_load_function(function.clone()).unwrap();
        let dir = TempDir::new();
        let graph = dx.load_graph(dir.write("image", b"x")).unwrap();
        dx.sub_user_graph_load_function(&function).unwrap();
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        // アルファはないため、黒も描く。
        assert_pixels(&screen(&dx), |x, _| {
            let [r, g, b, _] = pixels[x as usize];
            [r, g, b, 255]
        });
    }
}

#[test]
fn アルファマスクのファイルがあればアルファにする() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 1).init().unwrap();
    let dir = TempDir::new();
    let pixels = [
        [200, 100, 50, 7],
        [10, 20, 30, 7],
        [0, 0, 0, 7],
        [90, 80, 70, 7],
    ];
    // 緑と青は使わない。
    let mask = [
        [255, 0, 0, 255],
        [0, 255, 255, 255],
        [255, 9, 9, 255],
        [51, 0, 0, 255],
    ];
    let path = dir.0.join("player.bmp");
    dx.save_base_image_to_bmp(
        dir.0.join("player_a.bmp"),
        &base_image(ColorData::RGB8, 4, &mask),
    )
    .unwrap();
    for format in [ColorData::RGB8, ColorData::ARGB8] {
        dx.save_base_image_to_bmp(&path, &base_image(format, 4, &pixels))
            .unwrap();
        let graph = dx.load_graph(&path).unwrap();
        dx.set_draw_blend_mode(BlendMode::SrcColor, 255);
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        assert_pixels(&screen(&dx), |x, _| {
            let [r, g, b, _] = pixels[x as usize];
            [r, g, b, mask[x as usize][0]]
        });
        // 混ぜない設定では、アルファを持つ画像として重ねる。マスクがあれば、黒は透過しない。
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        let image = screen(&dx);
        assert_eq!(image.pixel(0, 0), [200, 100, 50, 255]);
        assert_eq!(image.pixel(1, 0), BACK);
        assert_eq!(image.pixel(2, 0), [0, 0, 0, 255]);
    }

    // 成分ごとの形式の画像にも使える。
    let path = dir.0.join("channels.dds");
    dx.save_base_image_to_dds(
        dir.0.join("channels_a.dds"),
        &base_image(ColorData::RGB8, 4, &mask),
    )
    .unwrap();
    dx.set_draw_blend_mode(BlendMode::SrcColor, 255);
    for channel_type in CHANNEL_TYPES {
        for channel_num in [1, 2, 4] {
            let format = ChannelFormat::new(channel_num, channel_type).unwrap();
            dx.save_base_image_to_dds(&path, &base_image(format.into(), 4, &pixels))
                .unwrap();
            let graph = dx.load_graph(&path).unwrap();
            clear(&dx, BACK);
            dx.draw_graph(0, 0, &graph, true).unwrap();
            assert_pixels(&screen(&dx), |x, _| {
                // ない成分は、マスクがないときと同じく0になる。
                let mut pixel = pixels[x as usize];
                pixel[usize::from(channel_num).min(3)..].fill(0);
                pixel[3] = mask[x as usize][0];
                pixel
            });
        }
    }
}

#[test]
fn アルファマスクがあればミップマップを使わない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 1).init().unwrap();
    // 2×1と1×1のミップマップ。
    let data = [[10, 20, 30, 255], [40, 50, 60, 255], [70, 80, 90, 255]].concat();
    let format = ChannelFormat::new(4, ChannelType::U8).unwrap();
    let format = TextureFormat::Normal(format.into());
    let image = TextureImage::new(format, 2, 1, 2, false, data).unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    dx.save_texture_image_to_dds(&path, &image).unwrap();
    let mask = base_image(ColorData::RGB8, 2, &[[255, 0, 0, 255], [0, 0, 0, 255]]);
    dx.save_base_image_to_dds(dir.0.join("image_a.dds"), &mask)
        .unwrap();
    let graph = dx.load_graph(&path).unwrap();
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    let expected = [[10, 20, 30, 255], BACK];
    assert_pixels(&screen(&dx), |x, _| expected[x as usize]);
}

#[test]
fn 圧縮形式の画像にもアルファマスクを使う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 4).init().unwrap();
    let data = dxt_color_block(RED565, BLUE565, 0).to_vec();
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let image = TextureImage::new(format, 4, 4, 1, false, data).unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    dx.save_texture_image_to_dds(&path, &image).unwrap();
    let mask: [Rgba; 16] = std::array::from_fn(|i| [if i == 0 { 255 } else { 0 }, 9, 9, 255]);
    dx.save_base_image_to_dds(
        dir.0.join("image_a.dds"),
        &base_image(ColorData::RGB8, 4, &mask),
    )
    .unwrap();
    let graph = dx.load_graph(&path).unwrap();
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        if (x, y) == (0, 0) {
            [255, 0, 0, 255]
        } else {
            BACK
        }
    });
}

#[test]
fn アルファマスクの大きさが違えばエラーになる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("image.bmp");
    let mask_path = dir.0.join("image_a.bmp");
    let image = |width, height| BaseImage::new(width, height, ColorData::RGB8).unwrap();
    dx.save_base_image_to_bmp(&path, &image(4, 3)).unwrap();
    for (width, height) in [(3, 3), (4, 2), (5, 3), (4, 4)] {
        dx.save_base_image_to_bmp(&mask_path, &image(width, height))
            .unwrap();
        assert!(matches!(
            dx.load_graph(&path),
            Err(Error::Core(CoreError::InvalidArgument {
                name: "alpha_mask",
                ..
            }))
        ));
    }
    std::fs::write(&mask_path, b"broken").unwrap();
    assert!(matches!(dx.load_graph(&path), Err(Error::ImageFile(_))));
    assert_eq!(dx.graph_num(), 0);
}

#[test]
fn 読めないファイルはエラーになる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    assert!(matches!(
        dx.load_graph(dir.0.join("なし.bmp")),
        Err(Error::Core(CoreError::File(_)))
    ));
    let path = dir.write("壊れた画像.bmp", b"BM");
    assert!(matches!(dx.load_graph(path), Err(Error::ImageFile(_))));
    assert_eq!(dx.graph_num(), 0);
}

/// 2つの色と、左上の画素から順に2ビットずつ並べた番号から、DXT1のブロックを作る。
fn dxt_color_block(color0: u16, color1: u16, indices: u32) -> [u8; 8] {
    let mut block = [0; 8];
    block[..2].copy_from_slice(&color0.to_le_bytes());
    block[2..4].copy_from_slice(&color1.to_le_bytes());
    block[4..].copy_from_slice(&indices.to_le_bytes());
    block
}

const RED565: u16 = 0xf800;
const BLUE565: u16 = 0x001f;

fn load_texture(dx: &Dx, image: &TextureImage) -> Graph {
    let dir = TempDir::new();
    let path = dir.0.join("texture.dds");
    dx.save_texture_image_to_dds(&path, image).unwrap();
    dx.load_graph(&path).unwrap()
}

#[test]
fn 圧縮形式の画像を読み込む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(8, 4).init().unwrap();
    // 画素0は色0、画素1は色1。残りは色0。
    let color_block = dxt_color_block(RED565, BLUE565, 0b01_00);
    let red_block = dxt_color_block(RED565, BLUE565, 0);
    let alpha4: [u8; 8] = [0xf0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
    // アルファ0は255、アルファ1は0。画素0だけがアルファ1を使う。
    let alpha8: [u8; 8] = [255, 0, 1, 0, 0, 0, 0, 0];
    let opaque4 = [0xff; 8];
    let opaque8 = [255, 0, 0, 0, 0, 0, 0, 0];
    for (format, alpha, opaque) in [
        (CompressedFormat::Dxt1, None, None),
        (CompressedFormat::Dxt2, Some(alpha4), Some(opaque4)),
        (CompressedFormat::Dxt3, Some(alpha4), Some(opaque4)),
        (CompressedFormat::Dxt4, Some(alpha8), Some(opaque8)),
        (CompressedFormat::Dxt5, Some(alpha8), Some(opaque8)),
    ] {
        let data = [
            alpha.as_ref().map_or(&[][..], |block| &block[..]),
            &color_block,
            opaque.as_ref().map_or(&[][..], |block| &block[..]),
            &red_block,
        ]
        .concat();
        let image =
            TextureImage::new(TextureFormat::Compressed(format), 8, 4, 1, false, data).unwrap();
        let graph = load_texture(&dx, &image);
        assert_eq!(dx.graph_size(&graph), Ok((8, 4)));
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &graph, true).unwrap();
        assert_pixels(&screen(&dx), |x, y| match (x, y) {
            (0, 0) if alpha.is_some() => BACK,
            (1, 0) => [0, 0, 255, 255],
            _ => [255, 0, 0, 255],
        });
        // 圧縮した画像は塗れない。展開した画像は塗れる。
        let result = dx.fill_graph(&graph, color([1, 2, 3, 4]));
        match format {
            CompressedFormat::Dxt2 | CompressedFormat::Dxt4 => assert_eq!(result, Ok(())),
            _ => assert_eq!(result, image_error(ImageError::UnsupportedFormat)),
        }
    }
}

#[test]
fn 大きさが4の倍数でない圧縮形式の画像は展開する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(5, 3).init().unwrap();
    // 2つ目のブロックの左端の列だけが、画像に入る。
    let data = [
        dxt_color_block(RED565, BLUE565, 0),
        dxt_color_block(RED565, BLUE565, 0b01 << 8),
    ]
    .concat();
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let image = TextureImage::new(format, 5, 3, 1, false, data).unwrap();
    let graph = load_texture(&dx, &image);
    assert_eq!(dx.graph_size(&graph), Ok((5, 3)));
    dx.draw_graph(0, 0, &graph, true).unwrap();
    assert_pixels(&screen(&dx), |x, y| match (x, y) {
        (4, 1) => [0, 0, 255, 255],
        _ => [255, 0, 0, 255],
    });
}

#[test]
fn 圧縮形式のミップマップを読み込む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    // 16×16、8×8、4×4、2×2、1×1の順。ブロックの数は、16、4、1、1、1になる。
    let blocks: Vec<_> = (0..23)
        .map(|i| dxt_color_block(RED565, BLUE565, i * 0x0101_0101))
        .collect();
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let image = TextureImage::new(format, 16, 16, 5, false, blocks.concat()).unwrap();
    let graph = load_texture(&dx, &image);
    let mut rest = &blocks[..];
    for (mip_map, count) in [16, 4, 1, 1, 1].into_iter().enumerate() {
        let (level, next) = rest.split_at(count);
        rest = next;
        let data = read_back_compressed_graph(&dx, &graph, 0, mip_map as u32).unwrap();
        assert_eq!(data, level.concat(), "{mip_map}");
    }
}

/// 全体が1つの色の、モード6のBC7のブロック。成分は奇数に限る。
///
/// 下位から、モード(7ビット)、R0、R1、G0、G1、B0、B1、A0、A1(7ビットずつ)、P0、P1、番号が並ぶ。
/// 成分の値は、7ビットの値の下にPを付けたもの。番号が0の画素は、最初の色になる。
fn bc7_block(color: Rgba) -> [u8; 16] {
    let mut block = 1_u128 << 6 | 1 << 63;
    for (i, value) in color.into_iter().enumerate() {
        assert_eq!(value % 2, 1);
        block |= u128::from(value >> 1) << (7 + 14 * i);
    }
    block.to_le_bytes()
}

/// sRGBの8ビットの値を、線形の0から255の値にする。
fn srgb_to_linear(value: f64) -> f64 {
    let value = value / 255.0;
    255.0
        * if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
}

#[test]
fn bc7の画像を読み込む() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 4).init().unwrap();
    let texel = [101, 51, 201, 255];
    let load = |format, width, height| {
        let count = (width as usize).div_ceil(4) * (height as usize).div_ceil(4);
        let format = TextureFormat::Compressed(format);
        let data = bc7_block(texel).repeat(count);
        TextureImage::new(format, width, height, 1, false, data).unwrap()
    };
    let graph = load_texture(&dx, &load(CompressedFormat::Bc7Unorm, 4, 4));
    dx.draw_graph(0, 0, &graph, true).unwrap();
    assert_pixels(&screen(&dx), |_, _| texel);

    let graph = load_texture(&dx, &load(CompressedFormat::Bc7UnormSrgb, 4, 4));
    dx.draw_graph(0, 0, &graph, true).unwrap();
    let image = screen(&dx);
    for (actual, value) in image.pixel(0, 0).into_iter().zip(texel).take(3) {
        // Direct3D 11の仕様では、線形への変換の誤差はsRGBの0.5段階、画面への変換の誤差は0.6段階までである。
        let (actual, value) = (f64::from(actual), f64::from(value));
        let range = srgb_to_linear(value - 0.5) - 0.6..=srgb_to_linear(value + 0.5) + 0.6;
        assert!(range.contains(&actual), "{actual} {range:?}");
    }

    // 展開できないため、4の倍数でない大きさと、アルファマスクには対応しない。
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    for (width, height) in [(6, 8), (8, 6), (2, 2)] {
        let image = load(CompressedFormat::Bc7Unorm, width, height);
        dx.save_texture_image_to_dds(&path, &image).unwrap();
        assert_eq!(
            dx.load_graph(&path).map(|_| ()),
            image_error(ImageError::UnsupportedFormat)
        );
    }
    let image = load(CompressedFormat::Bc7Unorm, 4, 4);
    dx.save_texture_image_to_dds(&path, &image).unwrap();
    let mask = BaseImage::new(4, 4, ColorData::RGB8).unwrap();
    dx.save_base_image_to_dds(dir.0.join("image_a.dds"), &mask)
        .unwrap();
    assert_eq!(
        dx.load_graph(&path).map(|_| ()),
        image_error(ImageError::UnsupportedFormat)
    );
}

#[test]
fn ミップマップを読み込み塗った後に作り直す() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 2).init().unwrap();
    // 4×2、2×1、1×1のミップマップ。大きさごとに色を変える。
    let levels = [
        ([10, 20, 30, 255], 8),
        ([40, 50, 60, 200], 2),
        ([70, 80, 90, 100], 1),
    ];
    let data = levels
        .iter()
        .flat_map(|&(pixel, count)| std::iter::repeat_n(pixel, count).flatten())
        .collect();
    let format = ChannelFormat::new(4, ChannelType::U8).unwrap();
    let format = TextureFormat::Normal(format.into());
    let image = TextureImage::new(format, 4, 2, 3, false, data).unwrap();
    let graph = load_texture(&dx, &image);
    for (mip_map, (pixel, _)) in levels.into_iter().enumerate() {
        let image = read_back_graph(&dx, &graph, mip_map as u32).unwrap();
        assert_eq!(image.width, [4, 2, 1][mip_map]);
        assert_pixels(&image, |_, _| pixel);
    }
    dx.draw_graph(0, 0, &graph, false).unwrap();
    assert_pixels(&screen(&dx), |_, _| [10, 20, 30, 255]);

    dx.fill_graph(&graph, color([200, 100, 50, 40])).unwrap();
    for mip_map in 0..3 {
        let image = read_back_graph(&dx, &graph, mip_map).unwrap();
        assert_pixels(&image, |_, _| [200, 100, 50, 40]);
    }
}

#[test]
fn キューブマップは最初の面を使う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let data = (1..=6_u8).flat_map(|face| [face * 10, 0, 0, 255]).collect();
    let format = ChannelFormat::new(4, ChannelType::U8).unwrap();
    let image =
        TextureImage::new(TextureFormat::Normal(format.into()), 1, 1, 1, true, data).unwrap();
    let graph = load_texture(&dx, &image);
    dx.draw_graph(0, 0, &graph, false).unwrap();
    assert_pixels(&screen(&dx), |_, _| [10, 0, 0, 255]);
}

#[test]
fn 作った画像は透明な黒になる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(5, 4).init().unwrap();
    let graph = dx.make_graph(3, 2).unwrap();
    assert_eq!(dx.graph_size(&graph), Ok((3, 2)));
    assert_pixels(&read_back_graph(&dx, &graph, 0).unwrap(), |_, _| [0; 4]);
    clear(&dx, BACK);
    dx.draw_graph(1, 1, &graph, true).unwrap();
    assert_pixels(&screen(&dx), |_, _| BACK);
    dx.draw_graph(1, 1, &graph, false).unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        if (1..4).contains(&x) && (1..3).contains(&y) {
            [0, 0, 0, 255]
        } else {
            BACK
        }
    });
}

#[test]
fn 作れない大きさはエラーになる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    // 機能レベル11のWARPの上限。
    assert!(dx.direct3d11_feature_level().unwrap() >= dxrust::FeatureLevel::Level11_0);
    for (width, height) in [(0, 1), (1, 0), (16385, 1), (1, 16385), (u32::MAX, u32::MAX)] {
        assert_eq!(
            dx.make_graph(width, height).map(|_| ()),
            image_error(ImageError::InvalidSize { width, height })
        );
    }
    for (width, height) in [(16384, 1), (1, 16384), (1, 1)] {
        let graph = dx.make_graph(width, height).unwrap();
        assert_eq!(dx.graph_size(&graph), Ok((width, height)));
    }

    // ファイルから読むときも同じ。
    let dir = TempDir::new();
    let path = dir.0.join("wide.bmp");
    let image = BaseImage::new(16385, 1, ColorData::RGB8).unwrap();
    dx.save_base_image_to_bmp(&path, &image).unwrap();
    assert_eq!(
        dx.load_graph(&path).map(|_| ()),
        image_error(ImageError::InvalidSize {
            width: 16385,
            height: 1
        })
    );
    assert_eq!(dx.graph_num(), 0);
}

#[test]
fn 画像の全体と一部を塗る() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(6, 5).init().unwrap();
    let graph = dx.make_graph(6, 5).unwrap();
    let base = [10, 200, 30, 255];
    dx.fill_graph(&graph, color(base)).unwrap();
    assert_pixels(&read_back_graph(&dx, &graph, 0).unwrap(), |_, _| base);
    let part = [250, 1, 128, 77];
    dx.fill_rect_graph(&graph, Rect::new(1, 2, 5, 4), color(part))
        .unwrap();
    let expected = |x, y| {
        if (1..5).contains(&x) && (2..4).contains(&y) {
            part
        } else {
            base
        }
    };
    assert_pixels(&read_back_graph(&dx, &graph, 0).unwrap(), expected);

    for rect in [
        Rect::new(-1, 0, 3, 3),
        Rect::new(0, -1, 3, 3),
        Rect::new(0, 0, 7, 3),
        Rect::new(0, 0, 3, 6),
        Rect::new(2, 2, 2, 3),
        Rect::new(2, 3, 3, 3),
        Rect::new(4, 4, 1, 1),
    ] {
        assert_eq!(
            dx.fill_rect_graph(&graph, rect, color([0; 4])),
            image_error(ImageError::InvalidRect(rect))
        );
    }
    assert_pixels(&read_back_graph(&dx, &graph, 0).unwrap(), expected);
}

#[test]
fn 黒で塗っても指定したアルファになる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1, 1).init().unwrap();
    let graph = dx.make_graph(1, 1).unwrap();
    dx.fill_graph(&graph, color([0, 0, 0, 255])).unwrap();
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    assert_pixels(&screen(&dx), |_, _| [0, 0, 0, 255]);
}

#[test]
fn 小数の画像も塗れる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(2, 2).init().unwrap();
    let format = ChannelFormat::new(1, ChannelType::F32).unwrap();
    let graph = load(&dx, format.into(), 2, &[[0; 4]; 4]);
    dx.fill_rect_graph(&graph, Rect::new(1, 1, 2, 2), color([51, 9, 9, 9]))
        .unwrap();
    dx.draw_graph(0, 0, &graph, false).unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        [if (x, y) == (1, 1) { 51 } else { 0 }, 0, 0, 255]
    });
}

#[test]
fn 描いた後に画像を変えても先の描画は変わらない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(3, 1).init().unwrap();
    let graph = dx.make_graph(1, 1).unwrap();
    for (x, value) in [(0, 10), (1, 20)] {
        dx.fill_graph(&graph, color([value, 0, 0, 255])).unwrap();
        dx.draw_graph(x, 0, &graph, false).unwrap();
    }
    // 画面を読む前に画像を破棄しても、描画される。
    let other = pattern_graph(&dx, 1, 1);
    dx.draw_graph(2, 0, &other, false).unwrap();
    drop((graph, other));
    assert_eq!(dx.graph_num(), 0);
    assert_pixels(&screen(&dx), |x, _| match x {
        2 => pattern(0, 0),
        _ => [x as u8 * 10 + 10, 0, 0, 255],
    });
}

#[test]
fn 呼んだ順に重ねて描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 1).init().unwrap();
    let colors: [Rgba; 3] = [[10, 0, 0, 255], [0, 20, 0, 255], [0, 0, 30, 255]];
    let graphs = colors.map(|pixel| opaque_graph(&dx, 2, &[pixel; 2]));
    for (x, i) in [(0, 0), (2, 0), (1, 1), (2, 2), (0, 2), (0, 0)] {
        dx.draw_graph(x, 0, &graphs[i], false).unwrap();
    }
    let expected = [colors[0], colors[0], colors[2], colors[2]];
    assert_pixels(&screen(&dx), |x, _| expected[x as usize]);

    // 消去と描画も、呼んだ順になる。
    dx.draw_graph(0, 0, &graphs[1], false).unwrap();
    clear(&dx, BACK);
    dx.draw_graph(1, 0, &graphs[0], false).unwrap();
    dx.clear_draw_screen_rect(Rect::new(2, 0, 3, 1)).unwrap();
    dx.draw_graph(3, 0, &graphs[2], false).unwrap();
    let expected = [BACK, colors[0], BACK, colors[2]];
    assert_pixels(&screen(&dx), |x, _| expected[x as usize]);
}

#[test]
fn 設定は後から描くものだけに適用する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(4, 1).init().unwrap();
    let graph = opaque_graph(&dx, 1, &[[255, 255, 255, 255]]);
    dx.draw_graph(0, 0, &graph, false).unwrap();
    dx.set_draw_bright(10, 20, 30);
    dx.draw_graph(1, 0, &graph, false).unwrap();
    dx.set_draw_add_color(1, 1, 1);
    dx.draw_graph(2, 0, &graph, false).unwrap();
    dx.set_draw_area(Rect::new(0, 0, 3, 1));
    dx.draw_graph(3, 0, &graph, false).unwrap();
    dx.set_draw_area_full();
    let expected = [[255; 4], [10, 20, 30, 255], [11, 21, 31, 255], [0; 4]];
    assert_pixels(&screen(&dx), |x, _| expected[x as usize]);
}

#[test]
fn 多くの画像を1つのフレームに描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(100, 90).init().unwrap();
    let graph = opaque_graph(&dx, 1, &[[255, 255, 255, 255]]);
    let expected = |x: u32, y: u32| [x as u8, y as u8, (x + y) as u8, 255];
    let draw = |i: u32| {
        let (x, y) = (i % 100, i / 100);
        let [r, g, b, _] = expected(x, y);
        dx.set_draw_bright(r, g, b);
        dx.draw_graph(x as i32, y as i32, &graph, false).unwrap();
    };
    // まとめる上限の2048個を超える数を、何度か描く。
    for _ in 0..2 {
        clear(&dx, BACK);
        (0..9000).for_each(draw);
        assert_pixels(&screen(&dx), expected);
        dx.screen_flip().unwrap();
        assert_eq!(dx.draw_call_count(), 5);
    }
    // バッファの途中から書き込む、小さなまとまり。
    clear(&dx, BACK);
    for i in 0..9000 {
        draw(i);
        if i % 1000 == 0 {
            dx.render_vertex().unwrap();
        }
    }
    assert_pixels(&screen(&dx), expected);
}

#[test]
fn 描く範囲の外には描かない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let full = Rect::new(0, 0, 320, 240);
    assert_eq!(dx.draw_area(), full);
    let graph = pattern_graph(&dx, 320, 240);
    for (rect, expected) in [
        (Rect::new(10, 20, 100, 70), Rect::new(10, 20, 100, 70)),
        // 逆なら入れ替える。
        (Rect::new(100, 70, 10, 20), Rect::new(10, 20, 100, 70)),
        // はみ出す部分を切り捨てる。
        (Rect::new(-5, 200, 7, 999), Rect::new(0, 200, 7, 240)),
        (
            Rect::new(300, i32::MIN, i32::MAX, 3),
            Rect::new(300, 0, 320, 3),
        ),
        (Rect::new(319, 239, 320, 240), Rect::new(319, 239, 320, 240)),
        // 空になる範囲。
        (Rect::new(50, 50, 50, 60), Rect::new(50, 50, 50, 60)),
        (Rect::new(400, 10, 500, 20), Rect::new(320, 10, 320, 20)),
    ] {
        clear(&dx, BACK);
        dx.set_draw_area(rect);
        assert_eq!(dx.draw_area(), expected);
        dx.draw_graph(0, 0, &graph, false).unwrap();
        assert_pixels(&screen(&dx), |x, y| {
            let (px, py) = (x as i32, y as i32);
            if (expected.left..expected.right).contains(&px)
                && (expected.top..expected.bottom).contains(&py)
            {
                pattern(x, y)
            } else {
                BACK
            }
        });
        // 消去には影響しない。
        clear(&dx, [1, 2, 3, 4]);
        assert_pixels(&screen(&dx), |_, _| [1, 2, 3, 4]);
    }
    dx.set_draw_area_full();
    assert_eq!(dx.draw_area(), full);
    dx.draw_graph(0, 0, &graph, false).unwrap();
    assert_pixels(&screen(&dx), pattern);
}

#[test]
fn 画面の大きさを変えると描く範囲が全体に戻る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 400, 300);
    dx.set_draw_area(Rect::new(1, 1, 2, 2));
    dx.set_draw_bright(255, 255, 255);
    dx.set_draw_mode(DrawMode::Bilinear);
    // 描き終わっていないものは、以前の画面とともに捨てる。
    dx.draw_graph(0, 0, &graph, false).unwrap();
    dx.set_graph_mode(400, 300).unwrap();
    assert_eq!(dx.draw_area(), Rect::new(0, 0, 400, 300));
    assert_eq!(dx.draw_mode(), DrawMode::Bilinear);
    assert_pixels(&screen(&dx), |_, _| [0; 4]);
    // 画像はそのまま使える。
    dx.draw_graph(0, 0, &graph, false).unwrap();
    assert_pixels(&screen(&dx), pattern);
}

#[test]
fn 表示する前に残りを描く() {
    let _lock = common::lock();
    let dx = common::builder()
        .use_direct3d11_swap_effect(SwapEffect::Sequential)
        .init()
        .unwrap();
    let graph = pattern_graph(&dx, 320, 240);
    for _ in 0..2 {
        dx.draw_graph(0, 0, &graph, false).unwrap();
        dx.screen_flip().unwrap();
    }
    let image = presentation(&dx).unwrap().image;
    assert_pixels(&image, |x, y| {
        let [r, g, b, _] = pattern(x, y);
        [r, g, b, image.pixel(x, y)[3]]
    });
}

#[test]
fn 描画の回数とフレーム数を数える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert_eq!((dx.draw_call_count(), dx.fps()), (0, None));
    let (first, second) = (pattern_graph(&dx, 2, 2), pattern_graph(&dx, 3, 3));
    for x in 0..5 {
        dx.draw_graph(x, 0, &first, false).unwrap();
    }
    dx.draw_graph(0, 0, &second, false).unwrap();
    // 表示するまでは変わらない。
    dx.render_vertex().unwrap();
    assert_eq!(dx.draw_call_count(), 0);
    dx.screen_flip().unwrap();
    assert_eq!((dx.draw_call_count(), dx.fps()), (2, None));

    // `render_vertex`を呼ぶと、同じ画像でもまとまらない。
    dx.draw_graph(0, 0, &first, false).unwrap();
    dx.render_vertex().unwrap();
    dx.draw_graph(0, 0, &first, false).unwrap();
    dx.screen_flip().unwrap();
    assert_eq!(dx.draw_call_count(), 2);

    // 異方性フィルターで描くときだけ、最大の異方性の違うものを分ける。
    for (draw_mode, count) in [(DrawMode::Nearest, 1), (DrawMode::Anisotropic, 2)] {
        dx.set_draw_mode(draw_mode);
        for max_anisotropy in [2, 16] {
            dx.set_max_anisotropy(max_anisotropy);
            dx.draw_graph(0, 0, &first, false).unwrap();
        }
        dx.screen_flip().unwrap();
        assert_eq!(dx.draw_call_count(), count, "{draw_mode:?}");
    }

    let start = std::time::Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(50));
    dx.screen_flip().unwrap();
    let elapsed = start.elapsed().as_secs_f32();
    assert_eq!(dx.draw_call_count(), 0);
    // 表示の間隔は50ミリ秒以上で、20FPS以下になる。測った時間の始まりは、最初の表示より後である。
    let fps = dx.fps().unwrap();
    assert!(fps > 0.0 && fps <= 20.5, "{fps} {elapsed}");

    // 描く範囲が空なら、命令しない。
    dx.set_draw_area(Rect::new(0, 0, 0, 0));
    dx.draw_graph(0, 0, &first, false).unwrap();
    dx.screen_flip().unwrap();
    assert_eq!(dx.draw_call_count(), 0);
}

#[test]
fn 画像の数を数える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert_eq!(dx.graph_num(), 0);
    let first = dx.make_graph(1, 1).unwrap();
    let second = pattern_graph(&dx, 1, 1);
    let copy = first.clone();
    assert_eq!(dx.graph_num(), 2);
    drop(first);
    assert_eq!(dx.graph_num(), 2);
    assert_eq!(dx.graph_size(&copy), Ok((1, 1)));
    drop(copy);
    assert_eq!(dx.graph_num(), 1);
    drop(second);
    assert_eq!(dx.graph_num(), 0);
}

#[test]
fn 終了した後の画像は使えない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 4, 4);
    dx.end().unwrap();

    let dx = common::builder().init().unwrap();
    assert_eq!(dx.graph_num(), 0);
    assert_eq!(dx.graph_size(&graph), Err(Error::HandleOwnerMismatch));
    assert_eq!(dx.graph_size_f(&graph), Err(Error::HandleOwnerMismatch));
    assert_eq!(
        dx.draw_graph(0, 0, &graph, true),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(
        dx.draw_graph_f(0.0, 0.0, &graph, true),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(
        dx.fill_graph(&graph, color([0; 4])),
        Err(Error::HandleOwnerMismatch)
    );
    assert_eq!(
        dx.fill_rect_graph(&graph, Rect::new(0, 0, 1, 1), color([0; 4])),
        Err(Error::HandleOwnerMismatch)
    );
    drop(graph);
    assert_eq!(dx.graph_num(), 0);
}

#[test]
fn 描画を使わない設定では画像を作れない() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let disabled = Error::Graphics(GraphicsError::Disabled);
    assert_eq!(dx.make_graph(1, 1).map(|_| ()), Err(disabled.clone()));
    // ファイルがなくても、描画を使えないことを先に知らせる。
    assert_eq!(dx.load_graph("なし.bmp").map(|_| ()), Err(disabled.clone()));
    assert_eq!(dx.render_vertex(), Err(disabled));
    assert_eq!(
        (dx.graph_num(), dx.draw_call_count(), dx.fps()),
        (0, 0, None)
    );

    // 設定は変えられる。
    dx.set_draw_area(Rect::new(1, 2, 999, 4));
    assert_eq!(dx.draw_area(), Rect::new(1, 2, 320, 4));
    dx.set_draw_blend_mode(BlendMode::Add, 3);
    assert_eq!(dx.draw_blend_mode(), (BlendMode::Add, 3));
    dx.set_graph_mode(100, 50).unwrap();
    assert_eq!(dx.draw_area(), Rect::new(0, 0, 100, 50));
}
