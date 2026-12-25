//! 利用者が使うDirect3D 11との連携の試験。
//!
//! 期待値は、原典の`CreateGraphFromID3D11Texture2D`、`SetDrawScreen_ID3D11RenderTargetView`などの処理と、
//! Direct3D 11の仕様から決めた。

#![cfg(windows)]

mod common;

use common::{
    assert_pixels,
    graph::{Rgba, alpha_graph, base_image, clear, color, opaque_graph, screen},
    shader,
};
use dxrust::{
    ColorData,
    CompressedFormat,
    CoreError,
    DrawScreen,
    Dx,
    Error,
    ExternalScreen,
    GraphFilter,
    GraphOptions,
    GraphSurface,
    GraphicsError,
    ImageError,
    ImageSaveType,
    MultiSample,
    Rect,
    ScreenOptions,
    ShapeStyle,
    TextureFormat,
    testing::{
        Image,
        draw_screen_multi_sample,
        lose_device,
        read_back_graph,
        read_back_graph_surface,
    },
    windows::{
        Win32::Graphics::{
            Direct3D11::*,
            Dxgi::{Common::*, DXGI_ERROR_DEVICE_REMOVED},
        },
        core::Interface,
    },
};

const BACK: Rgba = [9, 8, 7, 255];
const RED: Rgba = [200, 0, 40, 255];
const GREEN: Rgba = [10, 220, 30, 255];
const BLUE: Rgba = [40, 80, 120, 255];
const HALF: Rgba = [100, 60, 20, 128];

const TARGET_BIND: D3D11_BIND_FLAG =
    D3D11_BIND_FLAG(D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0);

fn init() -> Dx {
    common::builder().init().unwrap()
}

fn image_error(error: ImageError) -> Error {
    Error::Core(CoreError::Image(error))
}

#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, expected: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, expected),
        result => panic!("{result:?}"),
    }
}

/// 1枚の`R8G8B8A8_UNORM`のテクスチャの設定。
fn texture_desc(width: u32, height: u32, bind: D3D11_BIND_FLAG) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    }
}

/// テクスチャを作る。`pixels`は、4バイトの画素の全体。
#[track_caller]
fn texture(
    device: &ID3D11Device,
    desc: &D3D11_TEXTURE2D_DESC,
    pixels: Option<&[Rgba]>,
) -> ID3D11Texture2D {
    let data = pixels.map(|pixels| {
        assert_eq!(pixels.len(), (desc.Width * desc.Height) as usize);
        D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: desc.Width * 4,
            SysMemSlicePitch: 0,
        }
    });
    let mut texture = None;
    // SAFETY: `data`は、呼び出しの間有効で、テクスチャの全体の画素を持つ。
    unsafe {
        device.CreateTexture2D(
            desc,
            data.as_ref().map(std::ptr::from_ref),
            Some(&mut texture),
        )
    }
    .unwrap();
    texture.unwrap()
}

#[track_caller]
fn target_view(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
    desc: Option<&D3D11_RENDER_TARGET_VIEW_DESC>,
) -> ID3D11RenderTargetView {
    let mut view = None;
    // SAFETY: 引数は有効である。設定が誤っていれば、エラーになる。
    unsafe {
        device.CreateRenderTargetView(texture, desc.map(std::ptr::from_ref), Some(&mut view))
    }
    .unwrap();
    view.unwrap()
}

#[track_caller]
fn depth_view(
    device: &ID3D11Device,
    desc: &D3D11_TEXTURE2D_DESC,
    flags: D3D11_DSV_FLAG,
) -> ID3D11DepthStencilView {
    let texture = texture(
        device,
        &D3D11_TEXTURE2D_DESC {
            Format: DXGI_FORMAT_D32_FLOAT,
            BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
            ..*desc
        },
        None,
    );
    let view_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT_D32_FLOAT,
        ViewDimension: if desc.SampleDesc.Count > 1 {
            D3D11_DSV_DIMENSION_TEXTURE2DMS
        } else {
            D3D11_DSV_DIMENSION_TEXTURE2D
        },
        Flags: flags.0 as u32,
        ..Default::default()
    };
    let mut view = None;
    // SAFETY: 引数は有効である。
    unsafe { device.CreateDepthStencilView(&texture, Some(&view_desc), Some(&mut view)) }.unwrap();
    view.unwrap()
}

/// 4バイトの画素を持つ、マルチサンプルでないテクスチャの`subresource`の内容を読む。
fn read(dx: &Dx, texture: &ID3D11Texture2D, subresource: u32) -> Image {
    let (device, context) = (
        dx.direct3d11_device().unwrap(),
        dx.direct3d11_device_context().unwrap(),
    );
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `desc`は書き込み可能である。
    unsafe { texture.GetDesc(&mut desc) };
    let mip_map = subresource % desc.MipLevels;
    let staging = D3D11_TEXTURE2D_DESC {
        Width: desc.Width >> mip_map,
        Height: desc.Height >> mip_map,
        MipLevels: 1,
        ArraySize: 1,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
        ..desc
    };
    let copy = self::texture(&device, &staging, None);
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let mut pixels = Vec::new();
    // SAFETY: `copy`は、複製する部分と同じ大きさと形式で、読み取れる。読む範囲は、`Map`が返したメモリの内側である。
    unsafe {
        context.CopySubresourceRegion(&copy, 0, 0, 0, 0, texture, subresource, None);
        context
            .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .unwrap();
        for y in 0..staging.Height as usize {
            let row = mapped
                .pData
                .cast::<u8>()
                .add(y * mapped.RowPitch as usize)
                .cast::<Rgba>();
            pixels.extend_from_slice(std::slice::from_raw_parts(row, staging.Width as usize));
        }
        context.Unmap(&copy, 0);
    }
    Image {
        width: staging.Width,
        height: staging.Height,
        pixels,
    }
}

fn clear_view(dx: &Dx, view: &ID3D11RenderTargetView, color: Rgba) {
    let context = dx.direct3d11_device_context().unwrap();
    let color = color.map(|value| f32::from(value) / 255.0);
    // SAFETY: ビューは、コンテキストと同じデバイスのものである。
    unsafe { context.ClearRenderTargetView(view, &color) };
}

#[test]
fn テクスチャから画像を作る() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let pixels = [RED, GREEN, HALF, BLUE, HALF, RED];
    let desc = texture_desc(3, 2, D3D11_BIND_SHADER_RESOURCE);
    let source = texture(&device, &desc, Some(&pixels));
    let graph = dx.create_graph_from_id3d11_texture2d(&source).unwrap();
    assert_eq!(dx.graph_size(&graph), Ok((3, 2)));
    assert!(!dx.check_draw_valid_graph(&graph).unwrap());
    assert_eq!(dx.graph_id3d11_texture2d(&graph).unwrap(), source);

    // 同じ画素のファイルから作った画像と、同じ結果になる。
    let same = alpha_graph(&dx, 3, &pixels);
    let draw = |graph| {
        clear(&dx, BACK);
        dx.draw_graph(1, 2, graph, true).unwrap();
        dx.draw_graph(10, 2, graph, false).unwrap();
        screen(&dx)
    };
    let expected = draw(&same);
    assert_eq!(expected.pixel(10, 2), RED);
    assert_ne!(expected.pixel(3, 2), BACK);
    assert_eq!(draw(&graph), expected);

    // 内容は、どちらで変えても共有する。
    let context = dx.direct3d11_device_context().unwrap();
    let blue = [BLUE; 6];
    // SAFETY: `blue`は、テクスチャの全体の画素を持つ。
    unsafe { context.UpdateSubresource(&source, 0, None, blue.as_ptr().cast(), 12, 0) };
    assert_pixels(&read_back_graph(&dx, &graph, 0).unwrap(), |_, _| BLUE);
    dx.blt_to_graph(
        &base_image(ColorData::ARGB8, 1, &[RED]),
        2,
        1,
        &graph,
        &GraphOptions::default(),
    )
    .unwrap();
    let expected = |x, y| if (x, y) == (2, 1) { RED } else { BLUE };
    assert_pixels(&read(&dx, &source, 0), expected);

    // 画像を破棄しても、テクスチャは残る。
    drop(graph);
    assert_pixels(&read(&dx, &source, 0), expected);
}

#[test]
fn 使える形式のテクスチャから画像を作る() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let create = |format| {
        let desc = D3D11_TEXTURE2D_DESC {
            Format: format,
            ..texture_desc(4, 4, D3D11_BIND_SHADER_RESOURCE)
        };
        dx.create_graph_from_id3d11_texture2d(&texture(&device, &desc, None))
    };
    for (format, expected) in [
        (DXGI_FORMAT_B8G8R8A8_UNORM, ColorData::ARGB8.into()),
        (DXGI_FORMAT_B8G8R8X8_UNORM, ColorData::XRGB8.into()),
        (
            DXGI_FORMAT_BC1_UNORM,
            TextureFormat::Compressed(CompressedFormat::Dxt1),
        ),
        (
            DXGI_FORMAT_BC3_UNORM,
            TextureFormat::Compressed(CompressedFormat::Dxt5),
        ),
    ] {
        let graph = create(format).unwrap();
        assert_eq!(dx.graph_texture_format(&graph), Ok(expected));
    }
    for (format, num, bits) in [
        (DXGI_FORMAT_R8_UNORM, 1, 8),
        (DXGI_FORMAT_R16G16_FLOAT, 2, 16),
        (DXGI_FORMAT_R16G16B16A16_UNORM, 4, 16),
        (DXGI_FORMAT_R32G32B32A32_FLOAT, 4, 32),
    ] {
        let TextureFormat::Normal(ColorData::Channels(format)) =
            dx.graph_texture_format(&create(format).unwrap()).unwrap()
        else {
            panic!("{format:?}");
        };
        assert_eq!(u32::from(format.channel_num()), num);
        assert_eq!(ColorData::from(format).pixel_byte() as u32 * 8, num * bits);
    }
    for format in [
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
        DXGI_FORMAT_R8G8B8A8_TYPELESS,
        DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R8_UINT,
    ] {
        let result = create(format);
        assert_eq!(
            result.unwrap_err(),
            image_error(ImageError::UnsupportedFormat)
        );
    }

    // アルファのない形式は、透過を有効にしても不透明に描く。
    let desc = D3D11_TEXTURE2D_DESC {
        Format: DXGI_FORMAT_B8G8R8X8_UNORM,
        ..texture_desc(1, 1, D3D11_BIND_SHADER_RESOURCE)
    };
    let graph = dx
        .create_graph_from_id3d11_texture2d(&texture(&device, &desc, Some(&[[30, 20, 10, 0]])))
        .unwrap();
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &graph, true).unwrap();
    assert_eq!(screen(&dx).pixel(0, 0)[..3], [10, 20, 30]);
}

#[test]
fn 最も大きいミップマップだけを使う() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let desc = D3D11_TEXTURE2D_DESC {
        MipLevels: 3,
        ..texture_desc(16, 16, TARGET_BIND)
    };
    let source = texture(&device, &desc, None);
    for (mip_map, color) in [RED, GREEN, GREEN].into_iter().enumerate() {
        let view = D3D11_RENDER_TARGET_VIEW_DESC {
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_RTV {
                    MipSlice: mip_map as u32,
                },
            },
        };
        clear_view(&dx, &target_view(&device, &source, Some(&view)), color);
    }
    let graph = dx.create_graph_from_id3d11_texture2d(&source).unwrap();
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(1));
    clear(&dx, BACK);
    dx.draw_extend_graph(Rect::new(0, 0, 4, 4), &graph, false)
        .unwrap();
    assert_eq!(screen(&dx).pixel(1, 1), RED);
}

#[test]
fn 使えないテクスチャをエラーにする() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let base = texture_desc(8, 8, D3D11_BIND_SHADER_RESOURCE);
    let descs = [
        D3D11_TEXTURE2D_DESC {
            ArraySize: 2,
            ..base
        },
        D3D11_TEXTURE2D_DESC {
            ArraySize: 6,
            MiscFlags: D3D11_RESOURCE_MISC_TEXTURECUBE.0 as u32,
            ..base
        },
        D3D11_TEXTURE2D_DESC {
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 4,
                Quality: 0,
            },
            BindFlags: TARGET_BIND.0 as u32,
            ..base
        },
        D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_DYNAMIC,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..base
        },
        texture_desc(8, 8, D3D11_BIND_RENDER_TARGET),
    ];
    for desc in descs {
        let source = texture(&device, &desc, None);
        assert_invalid(dx.create_graph_from_id3d11_texture2d(&source), "texture");
    }
    let other = other_device();
    let source = texture(&other, &base, None);
    assert_eq!(
        dx.create_graph_from_id3d11_texture2d(&source).unwrap_err(),
        Error::Graphics(GraphicsError::DeviceMismatch)
    );
    assert_eq!(dx.graph_num(), 0);
}

/// ライブラリのものではないデバイスを作る。
fn other_device() -> ID3D11Device {
    use dxrust::windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    let mut device = None;
    // SAFETY: 引数は有効で、`device`は書き込み可能である。
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            Default::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    }
    .unwrap();
    device.unwrap()
}

#[test]
fn 描いたものを反映した画面を渡す() {
    let _lock = common::lock();
    let dx = init();
    clear(&dx, BACK);
    dx.draw_box(Rect::new(0, 0, 10, 10), color(RED), ShapeStyle::Fill)
        .unwrap();
    let back = dx.direct3d11_back_buffer_texture2d().unwrap();
    let expected = |x, y| if x < 10 && y < 10 { RED } else { BACK };
    assert_pixels(&read(&dx, &back, 0), expected);

    // ビューに描いたものは、裏画面に残る。画像が描画先でも、裏画面を返す。
    let target = dx.make_screen(16, 16, false).unwrap();
    dx.set_draw_screen(&target).unwrap();
    let view = dx.direct3d11_back_buffer_render_target_view().unwrap();
    // SAFETY: 引数はなく、ビューは有効である。
    let resource = unsafe { view.GetResource() }.unwrap();
    assert_eq!(resource, back.cast::<ID3D11Resource>().unwrap());
    clear_view(&dx, &view, GREEN);
    assert_pixels(&screen(&dx), |_, _| GREEN);

    let depth = dx.direct3d11_depth_stencil_texture2d().unwrap();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `desc`は書き込み可能である。
    unsafe { depth.GetDesc(&mut desc) };
    assert_eq!((desc.Width, desc.Height), (320, 240));
    assert_ne!(desc.BindFlags & D3D11_BIND_DEPTH_STENCIL.0 as u32, 0);

    // デバイスコンテキストを得る前に、描いたものを描く。
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.draw_box(Rect::new(0, 0, 320, 240), color(RED), ShapeStyle::Fill)
        .unwrap();
    let context = dx.direct3d11_device_context().unwrap();
    // SAFETY: ビューは、コンテキストと同じデバイスのものである。
    unsafe { context.ClearRenderTargetView(&view, &[0.0, 0.0, 0.0, 1.0]) };
    assert_pixels(&screen(&dx), |_, _| [0, 0, 0, 255]);
    // SAFETY: 引数はなく、コンテキストは有効である。
    let owner = unsafe { context.GetDevice() }.unwrap();
    assert_eq!(owner, dx.direct3d11_device().unwrap());
}

#[test]
fn マルチサンプルの画面を渡す() {
    let _lock = common::lock();
    let dx = common::builder()
        .full_scene_anti_aliasing_mode(MultiSample {
            samples: 4,
            quality: 0,
        })
        .init()
        .unwrap();
    let back = dx.direct3d11_back_buffer_texture2d().unwrap();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `desc`は書き込み可能である。
    unsafe { back.GetDesc(&mut desc) };
    assert_eq!(desc.SampleDesc.Count, 4);
    let view = dx.direct3d11_back_buffer_render_target_view().unwrap();
    clear_view(&dx, &view, GREEN);
    assert_pixels(&screen(&dx), |_, _| GREEN);
}

#[test]
fn 画像のテクスチャとビューを渡す() {
    let _lock = common::lock();
    let dx = init();
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            multi_sample: MultiSample {
                samples: 4,
                quality: 0,
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    let target = dx.make_graph_with_options(20, 10, &options).unwrap();
    // 描画先にしている間も、描いたものを反映したテクスチャを返す。
    dx.set_draw_screen(&target).unwrap();
    clear(&dx, RED);
    let texture = dx.graph_id3d11_texture2d(&target).unwrap();
    assert_pixels(&read(&dx, &texture, 0), |_, _| {
        [RED[2], RED[1], RED[0], 255]
    });
    let view = dx.graph_id3d11_render_target_view(&target).unwrap();
    clear_view(&dx, &view, GREEN);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_pixels(&read_back_graph(&dx, &target, 0).unwrap(), |_, _| GREEN);

    // Zバッファに、最も手前の値を書き込む。
    let depth = dx.graph_id3d11_depth_stencil_view(&target).unwrap();
    let depth = depth.unwrap();
    let context = dx.direct3d11_device_context().unwrap();
    // SAFETY: ビューは、コンテキストと同じデバイスのものである。
    unsafe { context.ClearDepthStencilView(&depth, D3D11_CLEAR_DEPTH.0, 0.0, 0) };
    dx.set_draw_screen(&target).unwrap();
    dx.set_use_z_buffer_flag(true);
    dx.set_draw_z(0.5).unwrap();
    dx.draw_box(Rect::new(0, 0, 20, 10), color(RED), ShapeStyle::Fill)
        .unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_pixels(&read_back_graph(&dx, &target, 0).unwrap(), |_, _| GREEN);

    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            z_buffer: None,
            ..Default::default()
        }),
        ..Default::default()
    };
    let flat = dx.make_graph_with_options(20, 10, &options).unwrap();
    assert_eq!(dx.graph_id3d11_depth_stencil_view(&flat).unwrap(), None);
    let normal = opaque_graph(&dx, 1, &[RED]);
    assert_invalid(dx.graph_id3d11_render_target_view(&normal), "graph");
    assert_invalid(dx.graph_id3d11_depth_stencil_view(&normal), "graph");
    let part = dx.derivation_graph(&target, Rect::new(1, 1, 3, 3)).unwrap();
    assert_eq!(
        dx.graph_id3d11_texture2d(&part).unwrap(),
        dx.graph_id3d11_texture2d(&target).unwrap()
    );
    drop(dx);
    let dx = init();
    assert_eq!(
        dx.graph_id3d11_texture2d(&normal).unwrap_err(),
        Error::HandleOwnerMismatch
    );
}

#[test]
fn ビューに描く() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let source = texture(&device, &texture_desc(40, 30, TARGET_BIND), None);
    let view = target_view(&device, &source, None);
    let graph = opaque_graph(&dx, 1, &[BLUE]);
    dx.set_draw_area(Rect::new(1, 1, 5, 5));
    dx.set_draw_screen_id3d11_render_target_view(&view, None)
        .unwrap();
    assert_eq!(dx.draw_screen_size(), (40, 30));
    assert_eq!(dx.draw_area(), Rect::new(0, 0, 40, 30));
    clear(&dx, BACK);
    dx.draw_box(Rect::new(30, 20, 40, 30), color(RED), ShapeStyle::Fill)
        .unwrap();
    dx.draw_graph(3, 4, &graph, false).unwrap();
    let expected = |x, y| {
        if x >= 30 && y >= 20 {
            RED
        } else if (x, y) == (3, 4) {
            BLUE
        } else {
            BACK
        }
    };
    assert_pixels(&read(&dx, &source, 0), expected);
    // 描画先の内容を読める。
    assert_eq!(dx.get_pixel(35, 25).unwrap(), color(RED));
    let dir = common::TempDir::new();
    let path = dir.0.join("screen.png");
    dx.save_draw_screen(
        Rect::new(0, 0, 40, 30),
        &path,
        ImageSaveType::Png {
            compression_level: 6,
        },
    )
    .unwrap();
    let saved = dx.load_graph(&path).unwrap();
    assert_pixels(&read_back_graph(&dx, &saved, 0).unwrap(), expected);

    // 画像として使っているテクスチャが描画先なら、描けない。
    let same = dx.create_graph_from_id3d11_texture2d(&source).unwrap();
    assert_eq!(
        dx.draw_graph(0, 0, &same, false).unwrap_err(),
        Error::Graphics(GraphicsError::DrawScreenInUse)
    );

    // `draw_screen`の値で、元に戻せる。
    let external = dx.draw_screen();
    let DrawScreen::External(ExternalScreen {
        render_target_view, ..
    }) = &external
    else {
        panic!("{external:?}");
    };
    assert_eq!(*render_target_view, view);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    clear(&dx, GREEN);
    dx.draw_graph(0, 0, &same, false).unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        if x < 40 && y < 30 {
            expected(x, y)
        } else {
            GREEN
        }
    });
    dx.set_draw_screen(external.clone()).unwrap();
    clear(&dx, RED);
    assert_pixels(&read(&dx, &source, 0), |_, _| RED);
    assert_invalid(
        dx.graph_filter_blt(
            &graph,
            external,
            &GraphFilter::Invert {
                premul_alpha: false,
            },
        ),
        "dest",
    );
    // 画面の大きさを変えても、描画先は変わらない。
    dx.set_graph_mode(200, 100).unwrap();
    assert_eq!(dx.draw_screen_size(), (40, 30));
    dx.screen_flip().unwrap();
}

#[test]
fn ミップマップと配列の要素に描く() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let desc = D3D11_TEXTURE2D_DESC {
        MipLevels: 3,
        ArraySize: 3,
        ..texture_desc(32, 16, TARGET_BIND)
    };
    let source = texture(&device, &desc, None);
    let part = |slice, mip_map, num| D3D11_RENDER_TARGET_VIEW_DESC {
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2DARRAY,
        Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
            Texture2DArray: D3D11_TEX2D_ARRAY_RTV {
                MipSlice: mip_map,
                FirstArraySlice: slice,
                ArraySize: num,
            },
        },
    };
    let view = target_view(&device, &source, Some(&part(1, 1, 1)));
    dx.set_draw_screen_id3d11_render_target_view(&view, None)
        .unwrap();
    assert_eq!(dx.draw_screen_size(), (16, 8));
    clear(&dx, BACK);
    dx.draw_box(Rect::new(8, 4, 16, 8), color(RED), ShapeStyle::Fill)
        .unwrap();
    let expected = |x, y| if x >= 8 && y >= 4 { RED } else { BACK };
    assert_pixels(&read(&dx, &source, 4), expected);
    assert_eq!(dx.get_pixel(8, 4).unwrap(), color(RED));
    assert_eq!(dx.get_pixel(7, 4).unwrap(), color(BACK));
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    // ほかの部分は変わらない。
    for subresource in [0, 1, 3, 5, 7] {
        assert_pixels(&read(&dx, &source, subresource), |_, _| [0; 4]);
    }

    let whole = target_view(&device, &source, Some(&part(0, 0, 3)));
    assert_invalid(
        dx.set_draw_screen_id3d11_render_target_view(&whole, None),
        "render_target_view",
    );
    assert!(matches!(dx.draw_screen(), DrawScreen::Back));
}

#[test]
fn 画像として使えないテクスチャに描く() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let desc = texture_desc(16, 8, D3D11_BIND_RENDER_TARGET);
    let source = texture(&device, &desc, None);
    let view = target_view(&device, &source, None);
    dx.set_draw_screen_id3d11_render_target_view(&view, None)
        .unwrap();
    clear(&dx, RED);
    assert_eq!(dx.get_pixel(3, 3).unwrap(), color(RED));
    assert_pixels(&read(&dx, &source, 0), |_, _| RED);
    let graph = dx.make_screen(16, 8, false).unwrap();
    dx.get_draw_screen_graph(Rect::new(0, 0, 16, 8), &graph)
        .unwrap();
    assert_pixels(&read_back_graph(&dx, &graph, 0).unwrap(), |_, _| RED);
}

/// ビューを渡す前に、溜めていた描画を済ませる。
#[test]
fn 描画を済ませてから画像のビューを渡す() {
    let _lock = common::lock();
    let dx = init();
    // コンテキストを得るときにも描画を済ませるので、先に得ておく。
    let context = dx.direct3d11_device_context().unwrap();
    let target = dx.make_screen(20, 10, false).unwrap();
    dx.set_draw_screen(&target).unwrap();
    dx.draw_box(Rect::new(0, 0, 20, 10), color(RED), ShapeStyle::Fill)
        .unwrap();
    let view = dx.graph_id3d11_render_target_view(&target).unwrap();
    // SAFETY: ビューは、コンテキストと同じデバイスのものである。
    unsafe { context.ClearRenderTargetView(&view, &[0.0, 1.0, 0.0, 1.0]) };
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_pixels(&read_back_graph(&dx, &target, 0).unwrap(), |_, _| {
        [0, 255, 0, 255]
    });
}

/// 画像として使えないテクスチャの、小さいミップマップと、そのZバッファに描く。
#[test]
fn 小さいミップマップとzバッファに描く() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let desc = D3D11_TEXTURE2D_DESC {
        MipLevels: 3,
        ..texture_desc(32, 16, D3D11_BIND_RENDER_TARGET)
    };
    let source = texture(&device, &desc, None);
    let view = target_view(
        &device,
        &source,
        Some(&D3D11_RENDER_TARGET_VIEW_DESC {
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_RTV { MipSlice: 1 },
            },
        }),
    );
    let depth_texture = texture(
        &device,
        &D3D11_TEXTURE2D_DESC {
            Format: DXGI_FORMAT_D32_FLOAT,
            BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
            ..desc
        },
        None,
    );
    let depths = [0, 1].map(|mip_map| {
        let desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            Format: DXGI_FORMAT_D32_FLOAT,
            ViewDimension: D3D11_DSV_DIMENSION_TEXTURE2D,
            Flags: 0,
            Anonymous: D3D11_DEPTH_STENCIL_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_DSV { MipSlice: mip_map },
            },
        };
        let mut view = None;
        // SAFETY: 引数は有効である。
        unsafe { device.CreateDepthStencilView(&depth_texture, Some(&desc), Some(&mut view)) }
            .unwrap();
        view.unwrap()
    });
    assert_invalid(
        dx.set_draw_screen_id3d11_render_target_view(&view, Some(&depths[0])),
        "depth_stencil_view",
    );
    dx.set_draw_screen_id3d11_render_target_view(&view, Some(&depths[1]))
        .unwrap();
    assert_eq!(dx.draw_screen_size(), (16, 8));
    clear(&dx, BACK);
    dx.set_use_z_buffer_flag(true);
    dx.set_write_z_buffer_flag(true);
    for (z, left, rgba) in [(0.3, 8, RED), (0.6, 4, GREEN)] {
        dx.set_draw_z(z).unwrap();
        dx.draw_box(Rect::new(left, 0, 16, 8), color(rgba), ShapeStyle::Fill)
            .unwrap();
    }
    assert_pixels(&read(&dx, &source, 1), |x, _| match x {
        0..4 => BACK,
        4..8 => GREEN,
        _ => RED,
    });
    assert_pixels(&read(&dx, &source, 0), |_, _| [0; 4]);
}

#[test]
fn マルチサンプルのビューに描く() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let desc = D3D11_TEXTURE2D_DESC {
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 4,
            Quality: 0,
        },
        ..texture_desc(40, 30, D3D11_BIND_RENDER_TARGET)
    };
    let source = texture(&device, &desc, None);
    let view = target_view(&device, &source, None);
    let depth = depth_view(&device, &desc, D3D11_DSV_FLAG(0));
    dx.set_draw_screen_id3d11_render_target_view(&view, Some(&depth))
        .unwrap();
    assert_eq!(draw_screen_multi_sample(&dx).unwrap().samples, 4);
    clear(&dx, BACK);
    dx.draw_box(Rect::new(0, 0, 10, 10), color(RED), ShapeStyle::Fill)
        .unwrap();
    assert_eq!(dx.get_pixel(9, 9).unwrap(), color(RED));
    assert_eq!(dx.get_pixel(10, 9).unwrap(), color(BACK));

    // 利用者のテクスチャに描いている。
    let resolved = texture(&device, &texture_desc(40, 30, TARGET_BIND), None);
    let context = dx.direct3d11_device_context().unwrap();
    // SAFETY: 2つのテクスチャは、大きさと形式が同じである。
    unsafe {
        context.ResolveSubresource(&resolved, 0, &source, 0, DXGI_FORMAT_R8G8B8A8_UNORM);
    }
    assert_pixels(&read(&dx, &resolved, 0), |x, y| {
        if x < 10 && y < 10 { RED } else { BACK }
    });
}

#[test]
fn zバッファのビューを使う() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let desc = texture_desc(40, 30, TARGET_BIND);
    let source = texture(&device, &desc, None);
    let view = target_view(&device, &source, None);
    let depth = depth_view(&device, &desc, D3D11_DSV_FLAG(0));
    let fill = |z, rgba: Rgba| {
        dx.set_use_z_buffer_flag(true);
        dx.set_write_z_buffer_flag(true);
        dx.set_draw_z(z).unwrap();
        dx.draw_box(Rect::new(0, 0, 40, 30), color(rgba), ShapeStyle::Fill)
            .unwrap();
        dx.get_pixel(5, 5).unwrap()
    };
    dx.set_draw_screen_id3d11_render_target_view(&view, Some(&depth))
        .unwrap();
    clear(&dx, BACK);
    assert_eq!(fill(0.3, RED), color(RED));
    assert_eq!(fill(0.6, GREEN), color(RED));
    // 画面のZバッファは大きさが違うので、使わない。
    dx.set_draw_screen_id3d11_render_target_view(&view, None)
        .unwrap();
    assert_eq!(fill(0.3, RED), color(RED));
    assert_eq!(fill(0.6, GREEN), color(GREEN));
    // 前のZ値は残っている。
    dx.set_draw_screen_id3d11_render_target_view(&view, Some(&depth))
        .unwrap();
    assert_eq!(fill(0.6, BLUE), color(GREEN));
    assert_eq!(fill(0.2, BLUE), color(BLUE));

    // 大きさが同じなら、画面のZバッファを使う。
    let same = texture(&device, &texture_desc(320, 240, TARGET_BIND), None);
    let same = target_view(&device, &same, None);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    clear(&dx, BACK);
    fill(0.3, RED);
    dx.set_draw_screen_id3d11_render_target_view(&same, None)
        .unwrap();
    assert_eq!(fill(0.6, GREEN), color([0, 0, 0, 255]));

    let small = depth_view(
        &device,
        &texture_desc(39, 30, TARGET_BIND),
        D3D11_DSV_FLAG(0),
    );
    let sampled = depth_view(
        &device,
        &D3D11_TEXTURE2D_DESC {
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 4,
                Quality: 0,
            },
            ..desc
        },
        D3D11_DSV_FLAG(0),
    );
    let read_only = depth_view(&device, &desc, D3D11_DSV_READ_ONLY_DEPTH);
    for depth in [&small, &sampled, &read_only] {
        assert_invalid(
            dx.set_draw_screen_id3d11_render_target_view(&view, Some(depth)),
            "depth_stencil_view",
        );
    }
}

#[test]
fn 使えないビューをエラーにする() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    clear(&dx, BACK);
    let desc = texture_desc(8, 8, TARGET_BIND);
    let other = other_device();
    let foreign = target_view(&other, &texture(&other, &desc, None), None);
    let own = target_view(&device, &texture(&device, &desc, None), None);
    let foreign_depth = depth_view(&other, &desc, D3D11_DSV_FLAG(0));
    let mismatch = Error::Graphics(GraphicsError::DeviceMismatch);
    let set = |view, depth| dx.set_draw_screen_id3d11_render_target_view(view, depth);
    assert_eq!(set(&foreign, None).unwrap_err(), mismatch);
    assert_eq!(set(&own, Some(&foreign_depth)).unwrap_err(), mismatch);
    // 整数の形式は、ブレンドできない。
    let integer = D3D11_TEXTURE2D_DESC {
        Format: DXGI_FORMAT_R32_UINT,
        ..desc
    };
    let integer = target_view(&device, &texture(&device, &integer, None), None);
    assert_eq!(
        set(&integer, None).unwrap_err(),
        image_error(ImageError::UnsupportedFormat)
    );
    // 失敗しても、描画先は変わらない。
    assert!(matches!(dx.draw_screen(), DrawScreen::Back));
    assert_pixels(&screen(&dx), |_, _| BACK);

    // 読み取れない形式でも、描ける。
    let srgb = D3D11_TEXTURE2D_DESC {
        Format: DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
        ..desc
    };
    let source = texture(&device, &srgb, None);
    set(&target_view(&device, &source, None), None).unwrap();
    clear(&dx, [255, 0, 255, 255]);
    assert_eq!(
        dx.get_pixel(0, 0).unwrap_err(),
        image_error(ImageError::UnsupportedFormat)
    );
    assert_pixels(&read(&dx, &source, 0), |_, _| [255, 0, 255, 255]);
}

#[test]
fn 作り直した後のオブジェクトを使う() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let source = texture(&device, &texture_desc(4, 2, TARGET_BIND), Some(&[RED; 8]));
    let view = target_view(&device, &source, None);
    let graph = dx.create_graph_from_id3d11_texture2d(&source).unwrap();
    dx.blt_to_graph(
        &base_image(ColorData::ARGB8, 1, &[GREEN]),
        1,
        1,
        &graph,
        &GraphOptions::default(),
    )
    .unwrap();
    dx.set_draw_screen_id3d11_render_target_view(&view, None)
        .unwrap();
    let external = dx.draw_screen();
    lose_device(&dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    dx.screen_flip().unwrap();

    assert_ne!(dx.direct3d11_device().unwrap(), device);
    assert!(matches!(dx.draw_screen(), DrawScreen::Back));
    assert_eq!(dx.draw_area(), Rect::new(0, 0, 320, 240));
    let mismatch = Error::Graphics(GraphicsError::DeviceMismatch);
    assert_eq!(dx.set_draw_screen(external).unwrap_err(), mismatch);
    // 空の画像になり、ライブラリの関数で書き込んだものだけが戻る。
    assert_ne!(dx.graph_id3d11_texture2d(&graph).unwrap(), source);
    assert_pixels(&read_back_graph(&dx, &graph, 0).unwrap(), |x, y| {
        if (x, y) == (1, 1) { GREEN } else { [0; 4] }
    });
    clear(&dx, BLUE);
    dx.draw_graph(0, 0, &graph, false).unwrap();
    assert_eq!(screen(&dx).pixel(1, 1), GREEN);
}

#[test]
fn 変えた設定を戻す() {
    let _lock = common::lock();
    let dx = init();
    let graph = opaque_graph(&dx, 1, &[RED]);
    let draw = || {
        dx.draw_graph(0, 0, &graph, false).unwrap();
        dx.draw_box(Rect::new(5, 5, 9, 9), color(GREEN), ShapeStyle::Fill)
            .unwrap();
    };
    clear(&dx, BACK);
    draw();
    let expected = screen(&dx);
    clear(&dx, BACK);
    let device = dx.direct3d11_device().unwrap();
    let context = dx.direct3d11_device_context().unwrap();
    // 何も描かれなくなる設定。述語は、ライブラリの描画では設定しない。
    let desc = D3D11_QUERY_DESC {
        Query: D3D11_QUERY_OCCLUSION_PREDICATE,
        MiscFlags: 0,
    };
    let mut predicate = None;
    // SAFETY: 引数は有効である。
    unsafe {
        device.CreatePredicate(&desc, Some(&mut predicate)).unwrap();
        let predicate = predicate.unwrap();
        context.Begin(&predicate);
        context.End(&predicate);
        context.SetPredication(&predicate, false);
        context.RSSetViewports(Some(&[D3D11_VIEWPORT::default()]));
        context.PSSetShader(None, None);
    }
    dx.refresh_dxlib_direct3d_setting().unwrap();
    let mut bound = None;
    // SAFETY: `bound`は書き込み可能である。
    unsafe { context.GetPredication(Some(&mut bound), None) };
    assert_eq!(bound, None);
    draw();
    assert_eq!(screen(&dx), expected);

    // まだ描いていないものは、後で正しく描く。
    clear(&dx, BACK);
    draw();
    dx.refresh_dxlib_direct3d_setting().unwrap();
    assert_eq!(screen(&dx), expected);
}

#[test]
fn 複数の描画先とともに使う() {
    let _lock = common::lock();
    let dx = init();
    let device = dx.direct3d11_device().unwrap();
    let source = texture(&device, &texture_desc(20, 10, TARGET_BIND), None);
    let view = target_view(&device, &source, None);
    let second = dx.make_screen(20, 10, true).unwrap();
    shader::use_pixel_shader(
        &dx,
        "struct Output { float4 first : SV_Target0; float4 second : SV_Target1; };
        Output main() {
            Output output;
            output.first = float4(1, 0, 0, 1);
            output.second = float4(0, 0, 1, 1);
            return output;
        }",
    );
    dx.set_draw_screen_id3d11_render_target_view(&view, None)
        .unwrap();
    dx.set_render_target_to_shader(1, Some(GraphSurface::from(&second)))
        .unwrap();
    shader::draw(&dx);
    dx.set_render_target_to_shader(1, None).unwrap();
    assert_pixels(&read(&dx, &source, 0), |_, _| [255, 0, 0, 255]);
    let second = read_back_graph_surface(&dx, &second, 0, 0).unwrap();
    assert_eq!(second.get_pixel(19, 9).unwrap(), color([0, 0, 255, 255]));
}

#[test]
fn 描画を使わなければエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let disabled = Error::Graphics(GraphicsError::Disabled);
    let device = other_device();
    let source = texture(&device, &texture_desc(4, 4, TARGET_BIND), None);
    let view = target_view(&device, &source, None);
    assert_eq!(dx.direct3d11_device().unwrap_err(), disabled);
    assert_eq!(dx.direct3d11_device_context().unwrap_err(), disabled);
    assert_eq!(dx.direct3d11_back_buffer_texture2d().unwrap_err(), disabled);
    assert_eq!(
        dx.direct3d11_back_buffer_render_target_view().unwrap_err(),
        disabled
    );
    assert_eq!(
        dx.direct3d11_depth_stencil_texture2d().unwrap_err(),
        disabled
    );
    assert_eq!(
        dx.create_graph_from_id3d11_texture2d(&source).unwrap_err(),
        disabled
    );
    assert_eq!(
        dx.set_draw_screen_id3d11_render_target_view(&view, None)
            .unwrap_err(),
        disabled
    );
    assert_eq!(dx.refresh_dxlib_direct3d_setting().unwrap_err(), disabled);
}
