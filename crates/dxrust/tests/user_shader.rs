//! 利用者のシェーダーの読み込みと、シェーダーを使う描画の設定の試験。
//!
//! 期待値は、原典の`DxGraphics.cpp`と`DxGraphicsD3D11.cpp`、Direct3D 11とHLSLの仕様から決めた。
//! シェーダーを使って描く公開の関数はまだないため、`dxrust::testing`の関数で描く。

#![cfg(windows)]

mod common;

use std::fs;

use common::{
    TempDir,
    assert_pixels,
    graph::{Rgba, alpha_graph, clear, color, opaque_graph, screen},
    shader::{
        FULL_SCREEN,
        compile,
        draw,
        pixel_shader,
        set_constant,
        try_draw,
        use_pixel_shader,
        vertex_shader,
    },
};
use dxrust::{
    BlendMode,
    ChannelFormat,
    ChannelType,
    CmpType,
    CoreError,
    DrawMode,
    DrawScreen,
    Dx,
    Error,
    Graph,
    GraphOptions,
    GraphSurface,
    GraphicsError,
    HandleType,
    MultiSample,
    Rect,
    ScreenOptions,
    ShaderModel,
    ShaderType,
    ShapeStyle,
    TextureAddressMode,
    ZBufferBitDepth,
    testing::{
        draw_screen_multi_sample,
        draw_with_user_shader,
        fill_z_buffer,
        read_back_graph,
        read_back_graph_surface,
        z_buffer_settings,
    },
};

const GEOMETRY: &str = "
struct Vertex { float4 pos : SV_Position; };
[maxvertexcount(3)]
void main(triangle Vertex input[3], inout TriangleStream<Vertex> stream)
{
    // 左半分だけに縮める。
    for (uint i = 0; i < 3; i++) {
        Vertex output;
        output.pos = float4(min(input[i].pos.x, 0.0), input[i].pos.yzw);
        if (i == 1) output.pos = float4(0.0, 1.0, 0.5, 1.0);
        if (i == 2) output.pos = float4(-1.0, -1.0, 0.5, 1.0);
        stream.Append(output);
    }
}";

/// `b0`の色で塗るピクセルシェーダー。
const FILL: &str = "
cbuffer Data : register(b0) { float4 Color; }
float4 main() : SV_Target { return Color; }";

const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const BACK: Rgba = [9, 8, 7, 6];

fn unit(color: Rgba) -> [f32; 4] {
    color.map(|value| f32::from(value) / 255.0)
}

/// `color`で塗るシェーダーを設定する。
fn use_fill(dx: &Dx, color: Rgba) {
    use_pixel_shader(dx, FILL);
    set_constant(dx, ShaderType::Pixel, 0, unit(color));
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

fn graphics_error<T>(error: GraphicsError) -> Result<T, Error> {
    Err(Error::Graphics(error))
}

/// 読み込んだ結果を、種類によらず比べられるようにする。
fn load(dx: &Dx, shader_type: ShaderType, code: &[u8]) -> Result<(), Error> {
    match shader_type {
        ShaderType::Vertex => dx.load_vertex_shader_from_mem(code).map(drop),
        ShaderType::Geometry => dx.load_geometry_shader_from_mem(code).map(drop),
        ShaderType::Pixel => dx.load_pixel_shader_from_mem(code).map(drop),
        _ => unreachable!(),
    }
}

#[test]
fn 使えるシェーダーモデルを返す() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    use dxrust::FeatureLevel::*;
    let expected = match dx.direct3d11_feature_level().unwrap() {
        Level11_0 | Level11_1 => ShaderModel::Model5_0,
        Level10_1 => ShaderModel::Model4_1,
        Level10_0 => ShaderModel::Model4_0,
        _ => ShaderModel::Model2_0,
    };
    assert_eq!(dx.valid_shader_version().unwrap(), expected);
    assert!(ShaderModel::Model2_0 < ShaderModel::Model4_0);
    assert!(ShaderModel::Model4_0 < ShaderModel::Model4_1);
    assert!(ShaderModel::Model4_1 < ShaderModel::Model5_0);
}

#[test]
fn ファイルとメモリから読み込んで描く() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let path = |name| dir.0.join(name);
    fs::write(path("vertex.vso"), compile(FULL_SCREEN, "vs_4_0")).unwrap();
    fs::write(path("geometry.gso"), compile(GEOMETRY, "gs_4_0")).unwrap();
    fs::write(path("pixel.pso"), compile(FILL, "ps_4_0")).unwrap();

    let vertex = dx.load_vertex_shader(path("vertex.vso")).unwrap();
    let geometry = dx.load_geometry_shader(path("geometry.gso")).unwrap();
    let pixel = dx.load_pixel_shader(path("pixel.pso")).unwrap();
    assert_eq!(dx.handle_num(HandleType::Shader), 3);
    set_constant(&dx, ShaderType::Pixel, 0, unit(RED));
    dx.set_use_vertex_shader(Some(&vertex)).unwrap();
    dx.set_use_pixel_shader(Some(&pixel)).unwrap();
    clear(&dx, BACK);
    draw(&dx);
    assert_pixels(&screen(&dx), |_, _| RED);

    // ジオメトリシェーダーは、左上、上の中央、左下を頂点とする三角形にする。
    dx.set_use_geometry_shader(Some(&geometry)).unwrap();
    clear(&dx, BACK);
    draw(&dx);
    let image = screen(&dx);
    assert_eq!(image.pixel(10, 10), RED);
    assert_eq!(image.pixel(150, 200), BACK);
    assert_eq!(image.pixel(200, 10), BACK);

    dx.set_use_geometry_shader(None).unwrap();
    clear(&dx, BACK);
    draw(&dx);
    assert_pixels(&screen(&dx), |_, _| RED);
}

#[test]
fn 読めないファイルを拒む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let dir = TempDir::new();
    let missing = dir.0.join("missing.vso");
    let expected = dx.file_read_fully_load(&missing).unwrap_err();
    assert_eq!(dx.load_vertex_shader(&missing).unwrap_err(), expected);
    assert_eq!(dx.load_geometry_shader(&missing).unwrap_err(), expected);
    assert_eq!(dx.load_pixel_shader(&missing).unwrap_err(), expected);
}

#[test]
fn 種類の違うシェーダーを拒む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let codes = [
        (ShaderType::Vertex, compile(FULL_SCREEN, "vs_4_0")),
        (ShaderType::Geometry, compile(GEOMETRY, "gs_4_0")),
        (ShaderType::Pixel, compile(FILL, "ps_4_0")),
    ];
    for (actual, code) in &codes {
        for (expected, _) in &codes {
            let (expected, actual) = (*expected, *actual);
            let result = load(&dx, expected, code);
            if expected == actual {
                result.unwrap();
            } else {
                assert_eq!(
                    result,
                    graphics_error(GraphicsError::ShaderTypeMismatch { expected, actual })
                );
            }
        }
    }
    let compute = compile("[numthreads(1, 1, 1)] void main() {}", "cs_5_0");
    for (shader_type, _) in codes {
        assert!(matches!(
            load(&dx, shader_type, &compute),
            Err(Error::Graphics(GraphicsError::InvalidShader { .. }))
        ));
    }
}

#[test]
fn 壊れたデータを拒む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    for (shader_type, source, profile) in [
        (ShaderType::Vertex, FULL_SCREEN, "vs_4_0"),
        (ShaderType::Geometry, GEOMETRY, "gs_4_0"),
        (ShaderType::Pixel, FILL, "ps_4_0"),
    ] {
        let code = compile(source, profile);
        for bad in [
            &[],
            source.as_bytes(),
            &code[..code.len() - 1],
            &[code.as_slice(), &[0]].concat(),
        ] {
            assert!(matches!(
                load(&dx, shader_type, bad),
                Err(Error::Graphics(GraphicsError::InvalidShader { .. }))
            ));
        }
    }
    assert_eq!(dx.handle_num(HandleType::Shader), 0);
}

/// Direct3D 11が、チェックサムの違いを見つける。
#[test]
fn 内容の壊れたデータを拒む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    for (shader_type, source, profile, operation) in [
        (
            ShaderType::Vertex,
            FULL_SCREEN,
            "vs_4_0",
            "CreateVertexShader",
        ),
        (
            ShaderType::Geometry,
            GEOMETRY,
            "gs_4_0",
            "CreateGeometryShader",
        ),
        (ShaderType::Pixel, FILL, "ps_4_0", "CreatePixelShader"),
    ] {
        let mut code = compile(source, profile);
        code[4] ^= 1;
        match load(&dx, shader_type, &code) {
            Err(Error::Graphics(GraphicsError::Os(error))) => {
                assert_eq!(error.operation(), operation);
            }
            result => panic!("{result:?}"),
        }
    }
}

#[test]
fn シェーダーモデルごとに読み込む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let vertex = "float4 main(float4 pos : POSITION) : SV_Position { return pos; }";
    for (model, profiles) in [
        (
            ShaderModel::Model2_0,
            [Some("vs_4_0_level_9_1"), None, Some("ps_4_0_level_9_1")],
        ),
        (
            ShaderModel::Model4_0,
            [Some("vs_4_0"), Some("gs_4_0"), Some("ps_4_0")],
        ),
        (
            ShaderModel::Model4_1,
            [Some("vs_4_1"), Some("gs_4_1"), Some("ps_4_1")],
        ),
        (
            ShaderModel::Model5_0,
            [Some("vs_5_0"), Some("gs_5_0"), Some("ps_5_0")],
        ),
    ] {
        let sources = [
            (ShaderType::Vertex, vertex),
            (ShaderType::Geometry, GEOMETRY),
            (ShaderType::Pixel, FILL),
        ];
        for ((shader_type, source), profile) in sources.into_iter().zip(profiles) {
            let Some(profile) = profile else { continue };
            let result = load(&dx, shader_type, &compile(source, profile));
            if model <= dx.valid_shader_version().unwrap() {
                assert_eq!(result, Ok(()), "{profile}");
            } else {
                assert!(matches!(
                    result,
                    Err(Error::Graphics(
                        GraphicsError::UnsupportedFeatureLevel { .. }
                    ))
                ));
            }
        }
    }
}

#[test]
fn 設定している間は資源が残る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let shaders = || dx.handle_num(HandleType::Shader);
    use_pixel_shader(
        &dx,
        "Texture2D t0; float4 main() : SV_Target { return t0.Load(0); }",
    );
    let geometry = compile(GEOMETRY, "gs_4_0");
    dx.set_use_geometry_shader(Some(&dx.load_geometry_shader_from_mem(&geometry).unwrap()))
        .unwrap();
    dx.set_use_texture_to_shader(0, Some(&opaque_graph(&dx, 1, &[GREEN])))
        .unwrap();
    assert_eq!((shaders(), dx.handle_num(HandleType::Graph)), (3, 1));
    clear(&dx, BACK);
    draw(&dx);
    assert_eq!(screen(&dx).pixel(10, 10), GREEN);

    dx.set_use_geometry_shader(None).unwrap();
    assert_eq!(shaders(), 2);
    dx.set_use_vertex_shader(None).unwrap();
    assert_eq!(shaders(), 1);
    dx.set_use_pixel_shader(None).unwrap();
    assert_eq!(shaders(), 0);
    dx.set_use_texture_to_shader(0, None).unwrap();
    assert_eq!(dx.handle_num(HandleType::Graph), 0);
}

#[test]
fn 終了後と別のdxのハンドルを拒む() {
    let _lock = common::lock();
    let (vertex, geometry, pixel, graph) = {
        let dx = common::builder().init().unwrap();
        (
            vertex_shader(&dx, FULL_SCREEN),
            dx.load_geometry_shader_from_mem(&compile(GEOMETRY, "gs_4_0"))
                .unwrap(),
            pixel_shader(&dx, FILL),
            dx.make_screen(4, 4, true).unwrap(),
        )
    };
    let dx = common::builder().init().unwrap();
    for result in [
        dx.set_use_vertex_shader(Some(&vertex)),
        dx.set_use_geometry_shader(Some(&geometry)),
        dx.set_use_pixel_shader(Some(&pixel)),
        dx.set_use_texture_to_shader(0, Some(&graph)),
        dx.set_render_target_to_shader(0, Some((&graph).into())),
        dx.set_render_target_to_shader(1, Some((&graph).into())),
    ] {
        assert_eq!(result, Err(Error::HandleOwnerMismatch));
    }
}

#[test]
fn 描画を使わない設定ではエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let disabled = Error::Graphics(GraphicsError::Disabled);
    assert_eq!(dx.valid_shader_version().unwrap_err(), disabled);
    assert_eq!(dx.load_vertex_shader("a").unwrap_err(), disabled);
    assert_eq!(dx.load_geometry_shader("a").unwrap_err(), disabled);
    assert_eq!(dx.load_pixel_shader("a").unwrap_err(), disabled);
    for result in [
        load(&dx, ShaderType::Vertex, &[]),
        load(&dx, ShaderType::Geometry, &[]),
        load(&dx, ShaderType::Pixel, &[]),
        dx.set_use_vertex_shader(None),
        dx.set_use_geometry_shader(None),
        dx.set_use_pixel_shader(None),
        dx.set_use_texture_to_shader(0, None),
        dx.set_render_target_to_shader(1, None),
    ] {
        assert_eq!(result, Err(disabled.clone()));
    }
}

/// X座標と同じ番号の画像の、左上の画素を出す。
const READ_STAGES: &str = "
Texture2D Textures[16] : register(t0);
float4 main(float4 pos : SV_Position) : SV_Target
{
    float4 color = 1.0;
    [unroll]
    for (uint i = 0; i < 16; i++) {
        if ((uint)pos.x == i) color = Textures[i].Load(int3(0, 0, 0));
    }
    return color;
}";

#[test]
fn 番号ごとに画像を設定する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let target = dx.make_screen(16, 1, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    use_pixel_shader(&dx, READ_STAGES);
    let pixels = || read_back_graph(&dx, &target, 0).unwrap().pixels;
    draw(&dx);
    // 設定していない番号は0になる。
    assert_eq!(pixels(), [[0; 4]; 16]);

    let mut expected: Vec<Rgba> = (0..16).map(|i| [i * 10 + 1, i, 5, 200 + i]).collect();
    for (stage, &color) in expected.iter().enumerate() {
        dx.set_use_texture_to_shader(stage, Some(&alpha_graph(&dx, 1, &[color])))
            .unwrap();
    }
    draw(&dx);
    assert_eq!(pixels(), expected);

    let graph = alpha_graph(&dx, 1, &[RED]);
    for stage in [16, 17, usize::MAX] {
        assert_invalid(dx.set_use_texture_to_shader(stage, Some(&graph)), "stage");
        assert_invalid(dx.set_use_texture_to_shader(stage, None), "stage");
    }
    dx.set_use_texture_to_shader(3, None).unwrap();
    expected[3] = [0; 4];
    dx.set_use_texture_to_shader(15, Some(&graph)).unwrap();
    expected[15] = RED;
    draw(&dx);
    assert_eq!(pixels(), expected);
}

#[test]
fn 番号ごとのサンプラーが設定に従う() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let target = dx.make_screen(16, 1, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    // 画像の座標は`b0`で決める。
    use_pixel_shader(
        &dx,
        "Texture2D Textures[16] : register(t0);
        SamplerState Samplers[16] : register(s0);
        cbuffer Data : register(b0) { float2 Uv; }
        float4 main(float4 pos : SV_Position) : SV_Target
        {
            float4 color = 1.0;
            [unroll]
            for (uint i = 0; i < 16; i++) {
                float4 sampled = Textures[i].SampleLevel(Samplers[i], Uv, 0);
                if ((uint)pos.x == i) color = sampled;
            }
            return color;
        }",
    );
    // 左上、右上、左下、右下。
    let colors: [Rgba; 4] = [
        [0, 0, 0, 255],
        [100, 0, 0, 255],
        [0, 100, 0, 255],
        [100, 100, 0, 255],
    ];
    let graph = alpha_graph(&dx, 2, &colors);
    for stage in 0..16 {
        dx.set_use_texture_to_shader(stage, Some(&graph)).unwrap();
    }
    let sample = |u: f32, v: f32| {
        set_constant(&dx, ShaderType::Pixel, 0, [u, v, 0.0, 0.0]);
        draw(&dx);
        read_back_graph(&dx, &target, 0).unwrap().pixels
    };
    // 既定では、端の画素を引き伸ばす。
    assert_eq!(sample(1.25, 1.25), [colors[3]; 16]);
    dx.set_texture_address_mode_uv(TextureAddressMode::Wrap, TextureAddressMode::Clamp, Some(5))
        .unwrap();
    dx.set_texture_address_mode_uv(
        TextureAddressMode::Clamp,
        TextureAddressMode::Wrap,
        Some(15),
    )
    .unwrap();
    let mut expected = [colors[3]; 16];
    expected[5] = colors[2];
    expected[15] = colors[1];
    assert_eq!(sample(1.25, 1.25), expected);

    // 画像の拡大の方法は、すべての番号に効く。
    assert_eq!(sample(0.45, 0.25), [colors[0]; 16]);
    dx.set_draw_mode(DrawMode::Bilinear);
    assert_eq!(sample(0.5, 0.25), [[50, 0, 0, 255]; 16]);
}

#[test]
fn 分割した画像は全体を渡す() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = opaque_graph(&dx, 2, &[RED, GREEN]);
    let part = dx.derivation_graph(&graph, Rect::new(1, 0, 2, 1)).unwrap();
    use_pixel_shader(
        &dx,
        "Texture2D t0; float4 main() : SV_Target { return t0.Load(0); }",
    );
    dx.set_use_texture_to_shader(0, Some(&part)).unwrap();
    draw(&dx);
    assert_pixels(&screen(&dx), |_, _| RED);
}

fn cube_map(dx: &Dx, size: u32, mip_levels: u32) -> Graph {
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            alpha_channel: true,
            mip_levels,
            ..Default::default()
        }),
        cube_map: true,
        ..Default::default()
    };
    dx.make_graph_with_options(size, size, &options).unwrap()
}

fn mip_maps(mip_levels: u32) -> ScreenOptions {
    ScreenOptions {
        alpha_channel: true,
        mip_levels,
        ..Default::default()
    }
}

fn screen_with(dx: &Dx, width: u32, height: u32, screen: ScreenOptions) -> Graph {
    let options = GraphOptions {
        draw_valid: Some(screen),
        ..Default::default()
    };
    dx.make_graph_with_options(width, height, &options).unwrap()
}

fn surface(graph: &Graph, surface: u32, mip_level: u32) -> GraphSurface {
    GraphSurface {
        graph: graph.clone(),
        surface,
        mip_level,
    }
}

fn fill_target(dx: &Dx, target: impl Into<DrawScreen>, color: Rgba) {
    dx.set_draw_screen(target).unwrap();
    clear(dx, color);
}

/// 面のすべての画素が、`color`であることを確かめる。
#[track_caller]
fn assert_surface(dx: &Dx, graph: &Graph, (surface, mip): (u32, u32), color: Rgba) {
    let image = read_back_graph_surface(dx, graph, surface, mip).unwrap();
    for y in 0..image.height() as i32 {
        for x in 0..image.width() as i32 {
            assert_eq!(
                common::graph::rgba(image.get_pixel(x, y).unwrap()),
                color,
                "面{surface}、ミップマップ{mip}、画素({x}, {y})"
            );
        }
    }
}

#[test]
fn キューブマップの面に描いてシェーダーで読む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let cube = cube_map(&dx, 4, 1);
    let color = |i: u32| [i as u8 * 30 + 10, 1, 2, 255];
    for i in 0..6 {
        fill_target(&dx, surface(&cube, i, 0), color(i));
        match dx.draw_screen() {
            DrawScreen::Graph(_) => assert_eq!(i, 0),
            DrawScreen::GraphSurface(target) => {
                assert_eq!((target.surface, target.mip_level), (i, 0));
            }
            draw_screen => panic!("{draw_screen:?}"),
        }
        assert_eq!(dx.draw_screen_size(), (4, 4));
    }
    let target = dx.make_screen(6, 1, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    for i in 0..6 {
        assert_surface(&dx, &cube, (i, 0), color(i));
    }
    use_pixel_shader(
        &dx,
        "TextureCube Cube : register(t0);
        SamplerState Sampler : register(s0);
        float4 main(float4 pos : SV_Position) : SV_Target
        {
            static const float3 Directions[6] = {
                float3(1, 0, 0), float3(-1, 0, 0), float3(0, 1, 0),
                float3(0, -1, 0), float3(0, 0, 1), float3(0, 0, -1),
            };
            return Cube.SampleLevel(Sampler, Directions[(uint)pos.x], 0);
        }",
    );
    dx.set_use_texture_to_shader(0, Some(&cube)).unwrap();
    draw(&dx);
    let expected: Vec<_> = (0..6).map(color).collect();
    assert_eq!(read_back_graph(&dx, &target, 0).unwrap().pixels, expected);
}

#[test]
fn 描画先にしている画像は読めない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let [main, sub, other] = [0; 3].map(|_| dx.make_screen(4, 4, true).unwrap());
    fill_target(&dx, &other, GREEN);
    fill_target(&dx, &sub, GREEN);
    dx.set_draw_screen(&main).unwrap();
    dx.set_render_target_to_shader(1, Some((&sub).into()))
        .unwrap();
    use_pixel_shader(
        &dx,
        "Texture2D t15 : register(t15); float4 main() : SV_Target { return t15.Load(0); }",
    );
    for graph in [&main, &sub] {
        // 設定はできるが、描くとエラーになる。
        dx.set_use_texture_to_shader(15, Some(graph)).unwrap();
        assert_eq!(
            try_draw(&dx),
            graphics_error(GraphicsError::DrawScreenInUse)
        );
    }
    assert_eq!(
        dx.draw_graph(0, 0, &sub, true),
        graphics_error(GraphicsError::DrawScreenInUse)
    );
    dx.set_use_texture_to_shader(15, Some(&other)).unwrap();
    draw(&dx);

    dx.set_render_target_to_shader(1, None).unwrap();
    dx.set_use_texture_to_shader(15, Some(&sub)).unwrap();
    draw(&dx);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_surface(&dx, &main, (0, 0), GREEN);
    dx.draw_graph(0, 0, &sub, true).unwrap();
}

/// 8つの描画先に、番号で決まる値を出す。
const EIGHT_TARGETS: &str = "
struct Output {
    float4 c0 : SV_Target0; float4 c1 : SV_Target1; float4 c2 : SV_Target2; float4 c3 : SV_Target3;
    float4 c4 : SV_Target4; float4 c5 : SV_Target5; float4 c6 : SV_Target6; float4 c7 : SV_Target7;
};
Output main()
{
    float4 base = float4(0.0, 100.0, 200.0, 255.0);
    float4 one = float4(1.0, 0.0, 0.0, 0.0);
    Output output;
    output.c0 = base / 255.0; output.c1 = (base + one) / 255.0;
    output.c2 = (base + one * 2) / 255.0; output.c3 = (base + one * 3) / 255.0;
    output.c4 = (base + one * 4) / 255.0; output.c5 = (base + one * 5) / 255.0;
    output.c6 = (base + one * 6) / 255.0; output.c7 = (base + one * 7) / 255.0;
    return output;
}";

fn target_color(index: usize) -> Rgba {
    [index as u8, 100, 200, 255]
}

#[test]
fn 複数の描画先に同時に描く() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert_eq!(dx.multi_draw_screen_num().unwrap(), 8);
    let targets: Vec<_> = (0..8)
        .map(|_| dx.make_screen(8, 4, true).unwrap())
        .collect();
    for target in &targets {
        fill_target(&dx, target, BACK);
    }
    for (index, target) in targets.iter().enumerate() {
        dx.set_render_target_to_shader(index, Some(target.into()))
            .unwrap();
    }
    assert!(matches!(dx.draw_screen(), DrawScreen::Graph(_)));
    assert_eq!(dx.draw_screen_size(), (8, 4));
    use_pixel_shader(&dx, EIGHT_TARGETS);
    draw(&dx);
    for (index, target) in targets.iter().enumerate() {
        assert_surface(&dx, target, (0, 0), target_color(index));
    }

    // 途中の番号を外しても、ほかの番号は変わらない。
    for target in &targets {
        dx.fill_graph(target, color(BACK)).unwrap();
    }
    dx.set_render_target_to_shader(3, None).unwrap();
    dx.set_render_target_to_shader(7, None).unwrap();
    draw(&dx);
    for (index, target) in targets.iter().enumerate() {
        let color = match index {
            3 | 7 => BACK,
            _ => target_color(index),
        };
        assert_surface(&dx, target, (0, 0), color);
    }
}

#[test]
fn 描画先の番号と画像を確かめる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let target = dx.make_screen(8, 4, true).unwrap();
    let set = |index, target: Option<GraphSurface>| dx.set_render_target_to_shader(index, target);
    for index in [8, 9, usize::MAX] {
        assert_invalid(set(index, Some((&target).into())), "index");
        assert_invalid(set(index, None), "index");
    }
    assert_invalid(set(0, None), "target");
    let graph = opaque_graph(&dx, 1, &[RED]);
    assert_invalid(set(1, Some((&graph).into())), "target");
    let part = dx.derivation_graph(&target, Rect::new(0, 0, 4, 4)).unwrap();
    assert_invalid(set(1, Some((&part).into())), "target");
    assert_invalid(set(1, Some(surface(&target, 1, 0))), "target");
    assert_invalid(set(1, Some(surface(&target, 0, 1))), "target");
    let cube = cube_map(&dx, 4, 2);
    set(1, Some(surface(&cube, 5, 1))).unwrap();
    assert_invalid(set(1, Some(surface(&cube, 6, 0))), "target");
    assert_invalid(set(1, Some(surface(&cube, 0, 2))), "target");
    assert_invalid(set(1, Some(surface(&cube, u32::MAX, u32::MAX))), "target");
    assert_invalid(dx.set_draw_screen(surface(&cube, 6, 0)), "draw_screen");
    assert_invalid(dx.set_draw_screen(surface(&cube, 0, 2)), "draw_screen");
    assert!(matches!(dx.draw_screen(), DrawScreen::Back));

    // 失敗しても、前の設定が残る。
    clear(&dx, GREEN);
    set(1, None).unwrap();
    assert_surface(&dx, &cube, (5, 1), GREEN);
}

#[test]
fn 同時に使えない描画先を拒む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    use_pixel_shader(&dx, EIGHT_TARGETS);
    let mismatch = || graphics_error(GraphicsError::RenderTargetMismatch);
    let main = dx.make_screen(8, 4, true).unwrap();
    fill_target(&dx, &main, BACK);
    let set = |index, target: Option<GraphSurface>| {
        dx.set_render_target_to_shader(index, target).unwrap();
    };
    for size in [(9, 4), (8, 5), (4, 8)] {
        set(
            1,
            Some(dx.make_screen(size.0, size.1, true).unwrap().into()),
        );
        assert_eq!(try_draw(&dx), mismatch());
    }
    // 番号の0の描画先と同じ画像。
    set(1, Some((&main).into()));
    assert_eq!(try_draw(&dx), mismatch());
    // 番号の1以降どうしで同じ画像。
    let sub = dx.make_screen(8, 4, true).unwrap();
    set(1, Some((&sub).into()));
    set(5, Some((&sub).into()));
    assert_eq!(try_draw(&dx), mismatch());
    assert_surface(&dx, &main, (0, 0), BACK);

    set(5, None);
    draw(&dx);
    assert_surface(&dx, &main, (0, 0), target_color(0));
    assert_surface(&dx, &sub, (0, 0), target_color(1));
}

#[test]
fn マルチサンプルの設定が違う描画先を拒む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    use_pixel_shader(&dx, EIGHT_TARGETS);
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            alpha_channel: true,
            multi_sample: MultiSample {
                samples: 4,
                quality: 0,
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    let [a, b] = [0; 2].map(|_| dx.make_graph_with_options(8, 4, &options).unwrap());
    let single = dx.make_screen(8, 4, true).unwrap();
    dx.set_draw_screen(&a).unwrap();
    dx.set_render_target_to_shader(1, Some(single.into()))
        .unwrap();
    assert_eq!(
        try_draw(&dx),
        graphics_error(GraphicsError::RenderTargetMismatch)
    );
    dx.set_render_target_to_shader(1, Some((&b).into()))
        .unwrap();
    draw(&dx);
    dx.set_render_target_to_shader(1, None).unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_surface(&dx, &a, (0, 0), target_color(0));
    assert_surface(&dx, &b, (0, 0), target_color(1));
}

#[test]
fn キューブマップの面に同時に描く() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    use_pixel_shader(&dx, EIGHT_TARGETS);
    let cube = cube_map(&dx, 4, 1);
    let flat = dx.make_screen(4, 4, true).unwrap();
    for i in 0..6 {
        dx.set_render_target_to_shader(i, Some(surface(&cube, i as u32, 0)))
            .unwrap();
    }
    dx.set_render_target_to_shader(6, Some((&flat).into()))
        .unwrap();
    // 描画先の画像が持つZバッファと組み合わせる。
    dx.set_use_z_buffer_flag(true);
    draw(&dx);
    for i in 0..6 {
        assert_surface(&dx, &cube, (i as u32, 0), target_color(i));
    }
    assert_surface(&dx, &flat, (0, 0), target_color(6));
}

#[test]
fn 描画先を画面に合わせて塗りつぶす() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    // 大きさが違っていても、塗りつぶしはできる。
    let sub = dx.make_screen(8, 6, true).unwrap();
    fill_target(&dx, &sub, BACK);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.set_render_target_to_shader(2, Some((&sub).into()))
        .unwrap();
    clear(&dx, RED);
    assert_surface(&dx, &sub, (0, 0), RED);
    assert_pixels(&screen(&dx), |_, _| RED);

    dx.set_background_color(0, 255, 0, 255);
    dx.clear_draw_screen_rect(Rect::new(4, 2, 100, 5)).unwrap();
    let expected = |x: u32, y: u32, right: u32| {
        if (4..right).contains(&x) && (2..5).contains(&y) {
            GREEN
        } else {
            RED
        }
    };
    assert_pixels(&read_back_graph(&dx, &sub, 0).unwrap(), |x, y| {
        expected(x, y, 8)
    });
    assert_pixels(&screen(&dx), |x, y| expected(x, y, 100));

    // Zバッファだけを消しても、色は変わらない。
    dx.clear_draw_screen_z_buffer_rect(Rect::new(0, 0, 8, 6))
        .unwrap();
    // 外すと、塗らなくなる。
    dx.set_render_target_to_shader(2, None).unwrap();
    clear(&dx, BACK);
    assert_pixels(&read_back_graph(&dx, &sub, 0).unwrap(), |x, y| {
        expected(x, y, 8)
    });
}

#[test]
fn 描画先はライブラリの描画では変わらず設定も残る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let sub = dx.make_screen(320, 240, true).unwrap();
    fill_target(&dx, &sub, BACK);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.set_render_target_to_shader(1, Some((&sub).into()))
        .unwrap();
    dx.draw_box(Rect::new(0, 0, 320, 240), color(RED), ShapeStyle::Fill)
        .unwrap();
    assert_pixels(&screen(&dx), |_, _| RED);
    assert_surface(&dx, &sub, (0, 0), BACK);

    // 描画先を替えても残る。
    let other = dx.make_screen(320, 240, true).unwrap();
    dx.set_draw_screen(&other).unwrap();
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    use_pixel_shader(&dx, EIGHT_TARGETS);
    // `Graph`を破棄しても、描画先は残る。
    let sub = {
        let clone = sub.clone();
        drop(sub);
        clone
    };
    draw(&dx);
    assert_pixels(&screen(&dx), |_, _| target_color(0));
    assert_surface(&dx, &sub, (0, 0), target_color(1));
    drop(sub);
    // `other`と、設定している画像。
    assert_eq!(dx.handle_num(HandleType::Graph), 2);
    dx.set_render_target_to_shader(1, None).unwrap();
    assert_eq!(dx.handle_num(HandleType::Graph), 1);
}

#[test]
fn 小さいミップマップに描く() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let options = GraphOptions {
        draw_valid: Some(mip_maps(4)),
        ..Default::default()
    };
    let graph = dx.make_graph_with_options(8, 3, &options).unwrap();
    // 最も大きいものを描くと、ほかも作り直される。
    fill_target(&dx, &graph, BACK);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    for mip in 0..4 {
        assert_surface(&dx, &graph, (0, mip), BACK);
    }

    let mip_color = |mip: u32| [mip as u8 * 50, 7, 7, 255];
    for (mip, size) in [(1, (4, 1)), (2, (2, 1)), (3, (1, 1))] {
        dx.set_draw_screen(surface(&graph, 0, mip)).unwrap();
        assert_eq!(dx.draw_screen_size(), size);
        use_fill(&dx, mip_color(mip));
        draw(&dx);
    }
    // 最も大きいものを描き直しても、描いた内容が残る。
    fill_target(&dx, &graph, GREEN);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert_surface(&dx, &graph, (0, 0), GREEN);
    for mip in 1..4 {
        assert_surface(&dx, &graph, (0, mip), mip_color(mip));
    }
    dx.fill_graph(&graph, color([1, 2, 3, 4])).unwrap();
    assert_surface(&dx, &graph, (0, 0), [1, 2, 3, 4]);
    assert_surface(&dx, &graph, (0, 1), mip_color(1));
}

#[test]
fn 別々のミップマップに同時に描けない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let cube = cube_map(&dx, 4, 2);
    use_pixel_shader(&dx, EIGHT_TARGETS);
    dx.set_draw_screen(surface(&cube, 2, 0)).unwrap();
    dx.set_render_target_to_shader(1, Some(surface(&cube, 2, 1)))
        .unwrap();
    assert_eq!(
        try_draw(&dx),
        graphics_error(GraphicsError::RenderTargetMismatch)
    );
    // 大きさが同じなら、面が違えばよい。
    dx.set_draw_screen(surface(&cube, 3, 1)).unwrap();
    draw(&dx);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.set_render_target_to_shader(1, None).unwrap();
    assert_surface(&dx, &cube, (3, 1), target_color(0));
    assert_surface(&dx, &cube, (2, 1), target_color(1));
    assert_surface(&dx, &cube, (2, 0), [0; 4]);
}

#[test]
fn 描画の設定に従う() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    use_fill(&dx, [100, 50, 0, 51]);
    // 描く範囲。
    clear(&dx, BACK);
    dx.set_draw_area(Rect::new(10, 20, 30, 40));
    draw(&dx);
    assert_pixels(&screen(&dx), |x, y| {
        if (10..30).contains(&x) && (20..40).contains(&y) {
            [100, 50, 0, 51]
        } else {
            BACK
        }
    });
    dx.set_draw_area(Rect::new(10, 20, 10, 40));
    clear(&dx, BACK);
    draw(&dx);
    assert_pixels(&screen(&dx), |_, _| BACK);
    dx.set_draw_area_full();

    // 加算は、色にアルファを掛けて足す。
    dx.set_draw_blend_mode(BlendMode::Add, 255);
    clear(&dx, [10, 10, 10, 255]);
    draw(&dx);
    let [r, g, b, _] = screen(&dx).pixel(0, 0);
    assert_eq!([r, g, b], [30, 20, 10]);
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);

    // アルファを書き込まない。
    dx.set_write_alpha_channel_flag(false);
    clear(&dx, BACK);
    draw(&dx);
    assert_pixels(&screen(&dx), |_, _| [100, 50, 0, 6]);
}

#[test]
fn カリングに従う() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    use_fill(&dx, RED);
    // `FULL_SCREEN`の三角形は、左上、右上、左下の順で、時計回りになる。
    for (culling, color) in [
        (dxrust::Culling::None, RED),
        (dxrust::Culling::Left, RED),
        (dxrust::Culling::Right, BACK),
    ] {
        dx.set_use_back_culling(culling);
        clear(&dx, BACK);
        draw(&dx);
        assert_pixels(&screen(&dx), |_, _| color);
    }
}

#[test]
fn zバッファの設定に従う() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    use_fill(&dx, RED);
    // 左半分は、シェーダーが出す0.5より手前にする。
    let prepare = || {
        clear(&dx, BACK);
        fill_z_buffer(&dx, Rect::new(0, 0, 160, 240), 0.25).unwrap();
    };
    let draw_and_check = |three_d, left: Rgba, right: Rgba| {
        prepare();
        draw_with_user_shader(&dx, 3, three_d).unwrap();
        assert_pixels(&screen(&dx), |x, _| if x < 160 { left } else { right });
    };
    draw_and_check(false, RED, RED);
    draw_and_check(true, RED, RED);
    dx.set_use_z_buffer_3d(true);
    // 2D描画と3D描画で、別々の設定を使う。
    draw_and_check(false, RED, RED);
    draw_and_check(true, BACK, RED);
    dx.set_use_z_buffer_flag(true);
    draw_and_check(false, BACK, RED);
    dx.set_z_buffer_cmp_type_3d(CmpType::Greater);
    draw_and_check(true, RED, BACK);
    draw_and_check(false, BACK, RED);
}

/// 利用者のシェーダーと、まとめて描く図形の順序を保つ。
#[test]
fn 呼び出した順に描く() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let draw_box = |right| {
        let rect = Rect::new(0, 0, right, 240);
        dx.draw_box(rect, color(GREEN), ShapeStyle::Fill).unwrap();
    };
    use_fill(&dx, RED);
    draw_box(320);
    dx.set_draw_area(Rect::new(0, 0, 100, 240));
    draw(&dx);
    dx.set_draw_area_full();
    draw_box(50);
    assert_pixels(&screen(&dx), |x, _| {
        if (50..100).contains(&x) { RED } else { GREEN }
    });
}

#[test]
fn 画面の大きさを変えても設定が残る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let sub = dx.make_screen(200, 100, true).unwrap();
    dx.set_render_target_to_shader(1, Some((&sub).into()))
        .unwrap();
    use_pixel_shader(&dx, EIGHT_TARGETS);
    dx.set_graph_mode(200, 100).unwrap();
    draw(&dx);
    assert_pixels(&screen(&dx), |_, _| target_color(0));
    assert_surface(&dx, &sub, (0, 0), target_color(1));
}

#[test]
fn 面を描画先にしたまま画面の大きさを変える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let cube = cube_map(&dx, 4, 1);
    dx.set_draw_screen(surface(&cube, 2, 0)).unwrap();
    dx.set_draw_area(Rect::new(1, 0, 3, 4));
    dx.set_graph_mode(200, 100).unwrap();
    assert_eq!(dx.draw_area(), Rect::new(1, 0, 3, 4));
    assert_eq!(dx.draw_screen_size(), (4, 4));
    clear(&dx, RED);
    assert_surface(&dx, &cube, (2, 0), RED);
}

#[test]
fn 複数の描画先にブレンドモードと描く範囲を適用する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let [a, b] = [0; 2].map(|_| dx.make_screen(4, 4, true).unwrap());
    dx.set_draw_screen(&a).unwrap();
    dx.set_render_target_to_shader(1, Some((&b).into()))
        .unwrap();
    clear(&dx, [10, 10, 10, 255]);
    use_pixel_shader(&dx, EIGHT_TARGETS);
    dx.set_draw_blend_mode(BlendMode::Add, 255);
    dx.set_draw_area(Rect::new(0, 0, 2, 4));
    draw(&dx);
    for (i, g) in [&a, &b].into_iter().enumerate() {
        let image = read_back_graph(&dx, g, 0).unwrap();
        assert_eq!(image.pixel(1, 0)[..3], [10 + i as u8, 110, 210]);
        assert_eq!(image.pixel(2, 0)[..3], [10, 10, 10]);
    }
}

#[test]
fn シェーダーが足りなければ描けない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    assert_invalid(try_draw(&dx), "shader");
    use_fill(&dx, RED);
    dx.set_use_vertex_shader(None).unwrap();
    assert_invalid(try_draw(&dx), "shader");
    use_fill(&dx, RED);
    dx.set_use_pixel_shader(None).unwrap();
    assert_invalid(try_draw(&dx), "shader");
}

#[test]
fn キューブマップの面でも画像のzバッファを使う() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let cube = cube_map(&dx, 4, 1);
    use_fill(&dx, RED);
    dx.set_draw_screen(surface(&cube, 3, 0)).unwrap();
    clear(&dx, BACK);
    fill_z_buffer(&dx, Rect::new(0, 0, 2, 4), 0.25).unwrap();
    dx.set_use_z_buffer_flag(true);
    draw(&dx);
    let image = read_back_graph_surface(&dx, &cube, 3, 0).unwrap();
    assert_eq!(common::graph::rgba(image.get_pixel(1, 0).unwrap()), BACK);
    assert_eq!(common::graph::rgba(image.get_pixel(2, 0).unwrap()), RED);
}

#[test]
fn シェーダーの描画先のミップマップを設定したままでも作り直す() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let targets = [0; 8].map(|_| screen_with(&dx, 4, 4, mip_maps(2)));
    dx.set_draw_screen(&targets[0]).unwrap();
    for (index, target) in targets.iter().enumerate().skip(1) {
        dx.set_render_target_to_shader(index, Some(target.into()))
            .unwrap();
    }
    use_pixel_shader(&dx, EIGHT_TARGETS);
    draw(&dx);
    for (index, target) in targets.iter().enumerate() {
        assert_surface(&dx, target, (0, 1), target_color(index));
    }
}

#[test]
fn シェーダーの描画先を外すとミップマップを作り直す() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let main = dx.make_screen(4, 4, true).unwrap();
    let sub = screen_with(&dx, 4, 4, mip_maps(2));
    use_pixel_shader(&dx, EIGHT_TARGETS);
    dx.set_draw_screen(&main).unwrap();
    dx.set_render_target_to_shader(1, Some((&sub).into()))
        .unwrap();
    draw(&dx);
    dx.set_render_target_to_shader(1, None).unwrap();
    assert_surface(&dx, &sub, (0, 1), target_color(1));
}

#[test]
fn シェーダーの描画先にした小さいミップマップを残す() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let main = dx.make_screen(2, 2, true).unwrap();
    let sub = screen_with(&dx, 4, 4, mip_maps(2));
    use_pixel_shader(&dx, EIGHT_TARGETS);
    dx.set_draw_screen(&main).unwrap();
    dx.set_render_target_to_shader(1, Some(surface(&sub, 0, 1)))
        .unwrap();
    draw(&dx);
    dx.set_render_target_to_shader(1, None).unwrap();
    assert_surface(&dx, &sub, (0, 1), target_color(1));
    assert_surface(&dx, &sub, (0, 0), [0; 4]);
}

#[test]
fn 形式の違う描画先に同時に描く() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let float = || ScreenOptions {
        alpha_channel: true,
        mip_levels: 2,
        channel_format: ChannelFormat::new(4, ChannelType::F32).unwrap(),
        ..Default::default()
    };
    let main = dx.make_screen(4, 4, true).unwrap();
    let sub = screen_with(&dx, 4, 4, float());
    let show = |graph: &Graph| {
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        use_pixel_shader(
            &dx,
            "Texture2D t0; float4 main() : SV_Target { return t0.Load(int3(0,0,1)) / 4.0; }",
        );
        dx.set_use_texture_to_shader(0, Some(graph)).unwrap();
        draw(&dx);
        dx.set_use_texture_to_shader(0, None).unwrap();
        screen(&dx).pixel(0, 0)
    };
    let two = "struct O { float4 a : SV_Target0; float4 b : SV_Target1; };
        O main() { O o; o.a = 1.0; o.b = float4(4.0, 0.0, 4.0, 4.0); return o; }";
    dx.set_draw_screen(&main).unwrap();
    dx.set_render_target_to_shader(1, Some((&sub).into()))
        .unwrap();
    use_pixel_shader(&dx, two);
    draw(&dx);
    dx.set_render_target_to_shader(1, None).unwrap();
    assert_surface(&dx, &main, (0, 0), [255; 4]);
    assert_eq!(show(&sub), [255, 0, 255, 255]);
    // 小さいミップマップに直接描く。
    dx.set_draw_screen(surface(&sub, 0, 1)).unwrap();
    use_pixel_shader(
        &dx,
        "float4 main() : SV_Target { return float4(0.0, 4.0, 0.0, 4.0); }",
    );
    draw(&dx);
    assert_eq!(show(&sub), [0, 255, 0, 255]);
}

#[test]
fn すべての描画先を塗りつぶす() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let t: Vec<_> = (0..4)
        .map(|_| dx.make_screen(4, 4, true).unwrap())
        .collect();
    for (i, t) in t.iter().enumerate() {
        dx.set_render_target_to_shader(i, Some(t.into())).unwrap();
    }
    clear(&dx, RED);
    dx.set_background_color(0, 255, 0, 255);
    dx.clear_draw_screen_rect(Rect::new(1, 1, 3, 2)).unwrap();
    for target in &t {
        assert_pixels(&read_back_graph(&dx, target, 0).unwrap(), |x, y| {
            if (1..3).contains(&x) && y == 1 {
                GREEN
            } else {
                RED
            }
        });
    }
}

#[test]
fn 描画の命令の回数に数える() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    use_fill(&dx, RED);
    dx.screen_flip().unwrap();
    draw(&dx);
    draw(&dx);
    dx.screen_flip().unwrap();
    assert_eq!(dx.draw_call_count(), 2);
}

#[test]
fn 複数の描画先にzバッファを適用する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let [a, b] = [0; 2].map(|_| dx.make_screen(4, 4, true).unwrap());
    dx.set_draw_screen(&a).unwrap();
    dx.set_render_target_to_shader(1, Some((&b).into()))
        .unwrap();
    clear(&dx, BACK);
    fill_z_buffer(&dx, Rect::new(0, 0, 2, 4), 0.25).unwrap();
    use_pixel_shader(&dx, EIGHT_TARGETS);
    dx.set_use_z_buffer_flag(true);
    draw(&dx);
    for (i, g) in [&a, &b].into_iter().enumerate() {
        let image = read_back_graph(&dx, g, 0).unwrap();
        assert_eq!(image.pixel(1, 0), BACK);
        assert_eq!(image.pixel(2, 0), target_color(i));
    }
}

/// 頂点、ジオメトリ、ピクセルシェーダーで、`Load`とサンプラーのどちらでも画像を読める。
#[test]
fn どのシェーダーからも画像を読める() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let source = |pass_through: &str| {
        format!(
            "Texture2D T0 : register(t0);
            Texture2D T15 : register(t15);
            SamplerState S15 : register(s15);
            float2 read()
            {{
                return float2(T0.Load(int3(0, 0, 0)).r, T15.SampleLevel(S15, float2(1.25, 0.5), 0).r);
            }}
            struct Input {{ uint id : ID; nointerpolation float2 vertex : A; }};
            struct Output {{
                float4 pos : SV_Position;
                nointerpolation float2 vertex : A;
                nointerpolation float2 geometry : B;
            }};
            {pass_through}"
        )
    };
    let vertex = source(
        "Input main(uint id : SV_VertexID)
        {
            Input output;
            output.id = id;
            output.vertex = read();
            return output;
        }",
    );
    let geometry = source(
        "[maxvertexcount(3)]
        void main(triangle Input input[3], inout TriangleStream<Output> stream)
        {
            for (uint i = 0; i < 3; i++) {
                Output output;
                output.pos = float4(i == 1 ? 3.0 : -1.0, i == 2 ? -3.0 : 1.0, 0.5, 1.0);
                output.vertex = input[i].vertex;
                output.geometry = read();
                stream.Append(output);
            }
        }",
    );
    let pixel = source(
        "float4 main(Output input) : SV_Target { return float4(input.vertex, input.geometry); }",
    );
    dx.set_use_vertex_shader(Some(&vertex_shader(&dx, &vertex)))
        .unwrap();
    let geometry = compile(&geometry, "gs_4_0");
    dx.set_use_geometry_shader(Some(&dx.load_geometry_shader_from_mem(&geometry).unwrap()))
        .unwrap();
    dx.set_use_pixel_shader(Some(&pixel_shader(&dx, &pixel)))
        .unwrap();
    let graph = |colors: &[Rgba]| alpha_graph(&dx, colors.len() as u32, colors);
    dx.set_use_texture_to_shader(0, Some(&graph(&[[10, 0, 0, 255]])))
        .unwrap();
    dx.set_use_texture_to_shader(15, Some(&graph(&[[20, 0, 0, 255], [30, 0, 0, 255]])))
        .unwrap();
    draw(&dx);
    assert_pixels(&screen(&dx), |_, _| [10, 30, 10, 30]);
    // 繰り返すと、左の画素になる。
    dx.set_texture_address_mode(TextureAddressMode::Wrap, Some(15))
        .unwrap();
    draw(&dx);
    assert_pixels(&screen(&dx), |_, _| [10, 20, 10, 20]);
    dx.set_use_texture_to_shader(0, None).unwrap();
    draw(&dx);
    assert_pixels(&screen(&dx), |_, _| [0, 20, 0, 20]);
}

#[test]
fn 小さいミップマップごとにzバッファを持つ() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = screen_with(&dx, 8, 8, mip_maps(3));
    use_fill(&dx, RED);
    dx.set_use_z_buffer_flag(true);
    dx.set_write_z_buffer_flag(false);
    // 左の`near`画素までを、シェーダーが出す0.5より手前にする。
    let prepare = |mip, near| {
        dx.set_draw_screen(surface(&graph, 0, mip)).unwrap();
        clear(&dx, BACK);
        fill_z_buffer(&dx, Rect::new(0, 0, near, 8), 0.25).unwrap();
    };
    let draw_and_check = |mip, near: u32| {
        dx.set_draw_screen(surface(&graph, 0, mip)).unwrap();
        draw(&dx);
        assert_pixels(&read_back_graph(&dx, &graph, mip).unwrap(), |x, _| {
            if x < near { BACK } else { RED }
        });
    };
    // 描画先を替えても、それぞれの内容が残る。
    prepare(0, 5);
    prepare(1, 3);
    prepare(2, 1);
    draw_and_check(0, 5);
    draw_and_check(1, 3);
    draw_and_check(2, 1);

    // 描画先にしたまま外すと使わなくなり、付け直すと、消した状態になる。
    dx.set_use_graph_z_buffer(&graph, None).unwrap();
    assert_eq!(z_buffer_settings(&dx).unwrap(), None);
    dx.set_use_graph_z_buffer(&graph, Some(ZBufferBitDepth::Bit32))
        .unwrap();
    let (bit_depth, _) = z_buffer_settings(&dx).unwrap().unwrap();
    assert_eq!(bit_depth, ZBufferBitDepth::Bit32);
    clear(&dx, BACK);
    draw_and_check(2, 0);
    dx.set_z_buffer_cmp_type(CmpType::Greater);
    clear(&dx, BACK);
    draw(&dx);
    assert_surface(&dx, &graph, (0, 2), BACK);
}

/// 小さいミップマップを設定する前に描いた内容は、すべてのミップマップに反映する。
#[test]
fn 小さいミップマップを設定する前に描いた内容を反映する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    for shader_target in [false, true] {
        let graph = screen_with(&dx, 8, 8, mip_maps(3));
        fill_target(&dx, &graph, RED);
        let small = surface(&graph, 0, 1);
        if shader_target {
            dx.set_render_target_to_shader(1, Some(small))
        } else {
            dx.set_draw_screen(small)
        }
        .unwrap();
        for mip in 0..3 {
            assert_surface(&dx, &graph, (0, mip), RED);
        }
    }
}

#[test]
fn キューブマップの面に描くとすべてのミップマップに反映する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let cube = cube_map(&dx, 4, 3);
    let face_color = |face: u32| [face as u8 * 40, 255 - face as u8 * 40, 7, 255];
    for face in 0..6 {
        fill_target(&dx, surface(&cube, face, 0), face_color(face));
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    for face in 0..6 {
        for mip in 0..3 {
            assert_surface(&dx, &cube, (face, mip), face_color(face));
        }
    }
}

#[test]
fn マルチサンプルの画像の小さいミップマップに描く() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = screen_with(
        &dx,
        8,
        8,
        ScreenOptions {
            alpha_channel: true,
            mip_levels: 2,
            multi_sample: MultiSample {
                samples: 4,
                quality: 0,
            },
            ..Default::default()
        },
    );
    dx.set_draw_screen(&graph).unwrap();
    assert_eq!(draw_screen_multi_sample(&dx).unwrap().samples, 4);
    clear(&dx, GREEN);
    use_fill(&dx, RED);
    dx.set_use_z_buffer_flag(true);

    // 小さいミップマップと、そのZバッファは、マルチサンプルを使わない。
    dx.set_draw_screen(surface(&graph, 0, 1)).unwrap();
    assert_eq!(
        draw_screen_multi_sample(&dx).unwrap(),
        MultiSample::default()
    );
    let (_, z_buffer_sample) = z_buffer_settings(&dx).unwrap().unwrap();
    assert_eq!(z_buffer_sample, MultiSample::default());
    clear(&dx, BACK);
    fill_z_buffer(&dx, Rect::new(0, 0, 1, 4), 0.25).unwrap();
    draw(&dx);
    assert_surface(&dx, &graph, (0, 0), GREEN);
    assert_pixels(&read_back_graph(&dx, &graph, 1).unwrap(), |x, _| {
        if x < 1 { BACK } else { RED }
    });

    dx.set_draw_screen(&graph).unwrap();
    assert_eq!(draw_screen_multi_sample(&dx).unwrap().samples, 4);
    let (_, z_buffer_sample) = z_buffer_settings(&dx).unwrap().unwrap();
    assert_eq!(z_buffer_sample.samples, 4);
}

#[test]
fn すべての番号の描画先を画像として使えない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let targets = [0; 8].map(|_| dx.make_screen(4, 4, true).unwrap());
    dx.set_draw_screen(&targets[0]).unwrap();
    for (index, target) in targets.iter().enumerate().skip(1) {
        dx.set_render_target_to_shader(index, Some(target.into()))
            .unwrap();
    }
    use_pixel_shader(&dx, EIGHT_TARGETS);
    for target in &targets {
        assert_eq!(
            dx.draw_graph(0, 0, target, true),
            graphics_error(GraphicsError::DrawScreenInUse)
        );
        dx.set_use_texture_to_shader(0, Some(target)).unwrap();
        assert_eq!(
            try_draw(&dx),
            graphics_error(GraphicsError::DrawScreenInUse)
        );
    }
}

#[test]
fn 選んだ画像のzバッファを使う() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let [target, other] = [0; 2].map(|_| dx.make_screen(8, 8, true).unwrap());
    dx.set_draw_screen(&target).unwrap();
    dx.set_draw_z_buffer(Some(&other)).unwrap();
    clear(&dx, BACK);
    fill_z_buffer(&dx, Rect::new(0, 0, 3, 8), 0.25).unwrap();
    use_fill(&dx, RED);
    dx.set_use_z_buffer_flag(true);
    draw(&dx);
    assert_pixels(&read_back_graph(&dx, &target, 0).unwrap(), |x, _| {
        if x < 3 { BACK } else { RED }
    });
}

/// 原典は、描画先と同じ番号のミップマップのZバッファを使う。
#[test]
fn 選んだ画像の最も大きいzバッファを小さいミップマップに使う() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let target = screen_with(&dx, 8, 8, mip_maps(2));
    let other = screen_with(&dx, 4, 4, mip_maps(2));
    dx.set_draw_screen(&other).unwrap();
    fill_z_buffer(&dx, Rect::new(0, 0, 3, 4), 0.25).unwrap();
    // 選んだZバッファまで消さないように、選ぶ前に塗る。
    dx.set_draw_screen(surface(&target, 0, 1)).unwrap();
    clear(&dx, BACK);
    dx.set_draw_z_buffer(Some(&other)).unwrap();
    use_fill(&dx, RED);
    dx.set_use_z_buffer_flag(true);
    draw(&dx);
    assert_pixels(&read_back_graph(&dx, &target, 1).unwrap(), |x, _| {
        if x < 3 { BACK } else { RED }
    });
}

#[test]
fn 小さいミップマップのzバッファは画像の設定に従う() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    for z_buffer in [
        None,
        Some(ZBufferBitDepth::Bit16),
        Some(ZBufferBitDepth::Bit32),
    ] {
        let options = ScreenOptions {
            z_buffer,
            ..mip_maps(2)
        };
        // 幅は、1より小さくならない。
        let graph = screen_with(&dx, 1, 4, options);
        dx.set_draw_screen(surface(&graph, 0, 1)).unwrap();
        assert_eq!(dx.draw_screen_size(), (1, 2));
        let settings = z_buffer_settings(&dx).unwrap();
        assert_eq!(settings.map(|(bit_depth, _)| bit_depth), z_buffer);
    }
}
