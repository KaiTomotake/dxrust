//! 利用者のシェーダーでモデルを描く試験。
//!
//! 頂点の並び、定数バッファの並び、画像の番号は、原典の`DxModelD3D11.cpp`、`DxShader_Common_D3D11.h`、
//! `DxShader_VS_D3D11.h`、`DxShader_PS_D3D11.h`から決めた。値は、設定した値から手で求めた。

#![cfg(windows)]

mod common;

use std::f64::consts::PI;

use common::{
    assert_pixels,
    graph::{Rgba, clear, screen},
    model::{bone, f, layer, load, load_with_images, polygon, set_weights, source, texture},
    scene::{HEIGHT, WIDTH, builder, ortho, painted_bounds, set_ortho_camera, v},
    shader::{pixel_shader, vertex_shader},
};
use dxrust::{
    BlendMode,
    ChannelFormat,
    ChannelType,
    CmpType,
    ColorData,
    ColorF,
    CoreError,
    DrawScreen,
    Dx,
    Error,
    FogMode,
    GradTexture,
    Graph,
    GraphOptions,
    GraphicsError,
    LightRangeAtten,
    Matrix,
    MatrixD,
    MeshCategory,
    Model,
    ModelDrawMode,
    ModelMaterialType,
    ScreenOptions,
    ShaderType,
    Vector,
    testing::{Image, read_back_graph_surface, read_back_shadow_map},
};
use dxrust_model::{
    AlphaTest,
    CompareFunction,
    DrawBlendMode,
    Material,
    MaterialToon,
    MaterialType,
    SourceMesh,
};

const BACK: Rgba = [90, 80, 70, 255];

/// 原典の`DxShader_VS_D3D11.h`の定数。`Matrix`は、行ごとの内積で変換する行列。
const VS_CONSTANTS: &str = "
struct Light {
    int Type; int3 Padding1; float3 Position; float RangePow2; float3 Direction; float FallOff;
    float3 Diffuse; float SpotParam0; float3 Specular; float SpotParam1; float4 Ambient;
    float Attenuation0; float Attenuation1; float Attenuation2; float Padding2;
};
struct MaterialData {
    float4 Diffuse; float4 Specular; float4 AmbientEmissive;
    float Power; float TypeParam0; float TypeParam1; float TypeParam2;
};
struct Fog {
    int Mode; int3 Padding1; float LinearAdd; float LinearDiv; float Density; float DensityStart;
    float E; float3 Padding2; float4 Color;
};
cbuffer Common : register(b0) {
    Light Lights[6]; MaterialData Material; Fog DepthFog; Fog VerticalFog;
}
cbuffer Base : register(b1) {
    float4 AntiViewportMatrix[4]; float4 ProjectionMatrix[4]; float4 ViewMatrix[3];
    float4 LocalWorldMatrix[3]; float4 ToonOutLineSize;
    float DiffuseSource; float SpecularSource; float MulSpecularColor; float Padding;
}
cbuffer OtherMatrix : register(b2) {
    float4 ShadowMapLightViewProjectionMatrix[3][4]; float4 TextureMatrix[3][2];
}
cbuffer LocalWorld : register(b3) { float4 Matrices[54 * 3]; }
float3 to_view(float4 world)
{
    return float3(dot(world, ViewMatrix[0]), dot(world, ViewMatrix[1]), dot(world, ViewMatrix[2]));
}
float4 to_clip(float3 view)
{
    float4 p = float4(view, 1.0);
    return float4(dot(p, ProjectionMatrix[0]), dot(p, ProjectionMatrix[1]),
        dot(p, ProjectionMatrix[2]), dot(p, ProjectionMatrix[3]));
}
";

/// 材質の色で塗る。
const PS_MATERIAL: &str = "
cbuffer Common : register(b0) { float4 Lights[42]; float4 Diffuse; }
cbuffer Base : register(b1) { float4 FactorColor; }
float4 main() : SV_Target { return Diffuse * FactorColor; }";

/// 頂点の座標を、そのまま画面の座標にする。
const VS_RAW: &str = "
float4 main(float3 position : POSITION) : SV_Position { return float4(position.xy, 0.5, 1.0); }";

/// 8つの行を、描画先の8つの画素に書き込む。
const PS_ROWS: &str = "
struct Input { float4 pos : SV_Position; nointerpolation float4 rows[8] : TEXCOORD0; };
float4 main(Input input) : SV_Target
{
    float4 result = 0.0;
    [unroll] for (int i = 0; i < 8; i++) { if (i == int(input.pos.x)) result = input.rows[i]; }
    return result;
}";

/// `PS_ROWS`のうち、値のビット列の16ビットずつを書き込むもの。
const PS_BITS: &str = "
struct Input { float4 pos : SV_Position; nointerpolation uint4 rows[8] : TEXCOORD0; };
float4 main(Input input) : SV_Target
{
    uint4 result = 0;
    [unroll] for (int i = 0; i < 8; i++) { if (i == int(input.pos.x)) result = input.rows[i]; }
    return float4(result);
}";

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx.set_use_model_orig_shader(true);
    dx
}

fn use_shaders(dx: &Dx, vertex: &str, pixel: &str) {
    dx.set_use_vertex_shader(Some(&vertex_shader(dx, vertex)))
        .unwrap();
    dx.set_use_pixel_shader(Some(&pixel_shader(dx, pixel)))
        .unwrap();
}

#[track_caller]
fn render(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

fn color_f(rgba: Rgba) -> ColorF {
    let [r, g, b, a] = rgba.map(|value| f32::from(value) / 255.0);
    ColorF::new(r, g, b, a)
}

fn material(diffuse: Rgba) -> Material {
    Material {
        diffuse: color_f(diffuse),
        draw_blend_mode: DrawBlendMode::NoBlend,
        ..Default::default()
    }
}

/// 変換しない座標で、画面の全体を覆う三角形。
fn full() -> SourceMesh {
    let mut mesh = polygon(
        0,
        &[v(-1.0, 1.0, 0.0), v(3.0, 1.0, 0.0), v(-1.0, -3.0, 0.0)],
    );
    mesh.uv_sets = vec![vec![[0.0, 0.0], [2.0, 0.0], [0.0, 2.0]]];
    for (index, corner) in mesh.faces[0].corners.iter_mut().enumerate() {
        corner.uvs = vec![index];
    }
    mesh
}

/// 値を書き込む描画先を作る。
fn float_target(dx: &Dx) -> Graph {
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            alpha_channel: true,
            channel_format: ChannelFormat::new(4, ChannelType::F32).unwrap(),
            ..Default::default()
        }),
        ..Default::default()
    };
    dx.make_graph_with_options(WIDTH, HEIGHT, &options).unwrap()
}

/// `target`の1行目の、初めの`num`個の画素を返す。
fn read_rows(dx: &Dx, target: &Graph, num: usize) -> Vec<[f32; 4]> {
    let image = read_back_graph_surface(dx, target, 0, 0).unwrap();
    (0..num)
        .map(|x| {
            let pixel = image.get_pixel_f(x as i32, 0).unwrap();
            [pixel.r, pixel.g, pixel.b, pixel.a]
        })
        .collect()
}

/// `read_half`で、値のビット列の下位と上位の16ビットを読み、元の値に戻す。
///
/// 整数を同じビット列の小数として扱うと、ごく小さい値になり、GPUが0に変えることがある。
fn read_bits(read_half: impl Fn(u32) -> Vec<[f32; 4]>) -> Vec<[f32; 4]> {
    let (low, high) = (read_half(0), read_half(16));
    low.iter()
        .zip(&high)
        .map(|(low, high)| {
            std::array::from_fn(|i| f32::from_bits(low[i] as u32 | (high[i] as u32) << 16))
        })
        .collect()
}

#[track_caller]
fn assert_rows(actual: &[[f32; 4]], expected: &[[f64; 4]], label: &str) {
    assert_eq!(actual.len(), expected.len(), "{label}");
    for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        for (a, e) in actual.iter().zip(expected) {
            let error = (f64::from(*a) - e).abs();
            // 整数の値は、同じビット列でなければならない。ほかの値では、`f32`の計算の誤差だけを許す。
            let is_int = a.is_subnormal() || (*e as f32).is_subnormal();
            assert!(
                if is_int {
                    error == 0.0
                } else {
                    error <= 1e-6 * e.abs().max(1.0) * 4.0
                },
                "{label} {index}: {actual:?} {expected:?}"
            );
        }
    }
}

/// 整数の値を、同じビット列の`f32`にしたもの。
fn int(value: u32) -> f64 {
    f64::from(f32::from_bits(value))
}

/// 利用者の頂点シェーダーが読む`slot`番の定数を、`num`行返す。
fn vertex_constants(
    dx: &Dx,
    target: &Graph,
    model: &Model,
    slot: u32,
    num: usize,
) -> Vec<[f32; 4]> {
    let vertex = format!(
        "cbuffer Data : register(b{slot}) {{ float4 Rows[{num}]; }}
        cbuffer Offset : register(b4) {{ float4 Offset; }}
        struct Output {{ float4 pos : SV_Position; nointerpolation uint4 rows[8] : TEXCOORD0; }};
        Output main(float3 position : POSITION)
        {{
            Output output;
            output.pos = float4(position.xy, 0.5, 1.0);
            [unroll] for (int i = 0; i < 8; i++) {{
                int row = i + int(Offset.x);
                output.rows[i] = (asuint(Rows[min(row, {num} - 1)]) >> uint(Offset.y)) & 0xffff;
            }}
            return output;
        }}"
    );
    use_shaders(dx, &vertex, PS_BITS);
    read_bits(|shift| {
        let mut rows = Vec::new();
        while rows.len() < num {
            let offset = [rows.len() as f32, shift as f32, 0.0, 0.0];
            common::shader::set_constant(dx, ShaderType::Vertex, 4, offset);
            dx.draw_model(model).unwrap();
            rows.extend(read_rows(dx, target, 8));
        }
        rows.truncate(num);
        rows
    })
}

/// 利用者のピクセルシェーダーが読む`slot`番の定数を、`num`行返す。
fn pixel_constants(dx: &Dx, target: &Graph, model: &Model, slot: u32, num: usize) -> Vec<[f32; 4]> {
    assert!(num <= WIDTH as usize);
    read_bits(|shift| {
        let pixel = format!(
            "cbuffer Data : register(b{slot}) {{ float4 Rows[{num}]; }}
            float4 main(float4 pos : SV_Position) : SV_Target
            {{
                return float4((asuint(Rows[min(int(pos.x), {num} - 1)]) >> {shift}) & 0xffff);
            }}"
        );
        use_shaders(dx, VS_RAW, &pixel);
        dx.draw_model(model).unwrap();
        read_rows(dx, target, num)
    })
}

/// 行列の、`column`番目の列。
fn column(matrix: &MatrixD, column: usize) -> [f64; 4] {
    matrix.m.map(|row| row[column])
}

fn columns(matrix: &MatrixD) -> [[f64; 4]; 3] {
    [0, 1, 2].map(|index| column(matrix, index))
}

/// 傾いたカメラにする。
fn tilt(dx: &Dx) {
    dx.set_camera_position_and_angle(v(3.0, -2.0, 1.0), 0.1, PI / 6.0, 0.2)
        .unwrap();
}

#[test]
fn ライブラリの行列で変換して描く() {
    let _lock = common::lock();
    let dx = init();
    let points = [
        ortho(12.3, 9.4, 40.0),
        ortho(49.2, 6.3, 60.0),
        ortho(52.6, 38.4, 45.0),
        ortho(9.7, 41.8, 55.0),
    ];
    let vertex = |input: &str, matrix: &str| {
        format!(
            "{VS_CONSTANTS}
            float4 main(float3 position : POSITION{input}) : SV_Position
            {{
                float4 p = float4(position, 1.0);
                float4 rows[3] = {{ float4(0,0,0,0), float4(0,0,0,0), float4(0,0,0,0) }};
                {matrix}
                float4 world = float4(dot(p, rows[0]), dot(p, rows[1]), dot(p, rows[2]), 1.0);
                return to_clip(to_view(world));
            }}"
        )
    };
    let rigid = vertex(
        "",
        "for (int r = 0; r < 3; r++) rows[r] = LocalWorldMatrix[r];",
    );
    let skin = |sets: usize| {
        let input = (0..sets)
            .map(|i| format!(", int4 b{i} : BLENDINDICES{i}, float4 w{i} : BLENDWEIGHT{i}"))
            .collect::<String>();
        let blend = (0..sets)
            .map(|i| {
                format!(
                    "for (int i{i} = 0; i{i} < 4; i{i}++) for (int r{i} = 0; r{i} < 3; r{i}++)
                        rows[r{i}] += Matrices[b{i}[i{i}] + r{i}] * w{i}[i{i}];"
                )
            })
            .collect::<String>();
        vertex(&input, &blend)
    };
    // ボーンが8個を超えると、CPUで動かした頂点を、動かさない頂点として渡す。
    for (num, vertex) in [
        (0, rigid.clone()),
        (1, skin(1)),
        (4, skin(1)),
        (5, skin(2)),
        (8, skin(2)),
        (9, rigid),
    ] {
        let mut mesh = polygon(0, &points);
        mesh.bones = (0..num)
            .map(|i| {
                bone(
                    0,
                    Matrix::translation(Vector::new(i as f32, 0.5 * i as f32, 0.0)),
                )
            })
            .collect();
        let weights: Vec<_> = (0..num).map(|bone| (bone, 1.0 / num as f32)).collect();
        set_weights(&mut mesh, &[&weights[..]; 4]);
        let model = load(&dx, source(vec![mesh], vec![material([200, 100, 50, 255])]));
        dx.set_model_rotation_xyz(&model, Vector::new(0.1, -0.2, 0.3))
            .unwrap();
        dx.set_model_scale(&model, Vector::new(0.8, 1.1, 0.9))
            .unwrap();
        dx.set_model_position(&model, v(2.0, 1.0, 3.0)).unwrap();
        set_ortho_camera(&dx);
        for has_perspective in [false, true] {
            if has_perspective {
                dx.setup_camera_perspective(0.8).unwrap();
                dx.set_camera_near_far(1.0, 100.0).unwrap();
            }
            dx.set_camera_position_and_angle(v(3.0, -2.0, 1.0), 0.05, 0.1, 0.2)
                .unwrap();
            use_shaders(&dx, &vertex, PS_MATERIAL);
            let actual = render(&dx, || dx.draw_model(&model));
            dx.set_use_model_orig_shader(false);
            let expected = render(&dx, || dx.draw_model(&model));
            dx.set_use_model_orig_shader(true);
            let bounds = painted_bounds(&expected, BACK).unwrap();
            assert!(bounds.right - bounds.left > 20, "{bounds:?}");
            assert_eq!(actual.pixels, expected.pixels, "{num} {has_perspective}");
        }
    }
    dx.end().unwrap();
}

#[test]
fn 頂点のすべての値を渡す() {
    let _lock = common::lock();
    let dx = init();
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    let normal = v(0.48, 0.64, -0.6);
    for num in [0, 4, 8] {
        for has_bump in [false, true] {
            let mut mesh = full();
            mesh.normals = vec![f(normal)];
            mesh.vertex_colors = vec![color_f([10, 20, 30, 40])];
            // 2つ目のテクスチャの座標。
            mesh.uv_sets.push(vec![[0.25, 0.75]]);
            for corner in &mut mesh.faces[0].corners {
                corner.uvs.push(0);
            }
            // 同じボーンは1つにまとまるので、行列を変える。
            mesh.bones = (0..num)
                .map(|i| bone(0, Matrix::translation(Vector::new(i as f32, 0.0, 0.0))))
                .collect();
            let weights: Vec<_> = (0..num).map(|bone| (bone, (bone + 1) as f32)).collect();
            set_weights(&mut mesh, &[&weights[..]; 3]);
            let mut bumpy = material([200, 100, 50, 255]);
            bumpy.specular = color_f([50, 60, 70, 80]);
            // テクスチャの座標は、拡散反射光の画像の数だけある。
            let has_two_layers = num != 4;
            bumpy.diffuse_layers = vec![layer(0); if has_two_layers { 2 } else { 1 }];
            if has_bump {
                bumpy.normal_layers = vec![layer(0)];
            }
            let mut source = source(vec![mesh], vec![bumpy]);
            source.textures = vec![texture("a")];
            let images: &[(&str, ColorData, u32, &[Rgba])] =
                &[("a", ColorData::XRGB8, 1, &[[128, 128, 255, 255]])];
            let model = load_with_images(&dx, source, images);
            let bump = if has_bump {
                "float3 t : TANGENT, float3 b : BINORMAL,"
            } else {
                ""
            };
            let skin = match num {
                0 => "",
                4 => "int4 i0 : BLENDINDICES0, float4 w0 : BLENDWEIGHT0,",
                _ => {
                    "int4 i0 : BLENDINDICES0, float4 w0 : BLENDWEIGHT0,
                    int4 i1 : BLENDINDICES1, float4 w1 : BLENDWEIGHT1,"
                }
            };
            let read = |rows: [&str; 8]| {
                let rows: String = rows
                    .iter()
                    .enumerate()
                    .map(|(i, row)| format!("output.rows[{i}] = {row};"))
                    .collect();
                let vertex = format!(
                    "struct Output {{ float4 pos : SV_Position; nointerpolation float4 rows[8] : TEXCOORD0; }};
                    Output main(float3 position : POSITION, float3 n : NORMAL, {bump} {skin}
                        float4 c0 : COLOR0, float4 c1 : COLOR1, float4 uv0 : TEXCOORD0, float4 uv1 : TEXCOORD1)
                    {{
                        Output output;
                        output.pos = float4(position.xy, 0.5, 1.0);
                        {rows}
                        return output;
                    }}"
                );
                use_shaders(&dx, &vertex, PS_ROWS);
                dx.draw_model(&model).unwrap();
                read_rows(&dx, &target, 8)
            };
            let zero = [0.0; 4];
            let mut rows = ["float4(0,0,0,0)"; 8];
            let mut expected = [zero; 8];
            let mut set = |index: usize, row, value: [f64; 4]| {
                rows[index] = row;
                expected[index] = value;
            };
            let from_bytes = |row: [f64; 4]| row.map(|value| value / 255.0);
            set(0, "float4(n, 0)", [0.48, 0.64, -0.6, 0.0]);
            set(1, "c0", from_bytes([10.0, 20.0, 30.0, 40.0]));
            // 頂点の鏡面反射光の色がないモデルを読み込むと、材質の色になる。
            set(2, "c1", from_bytes([50.0, 60.0, 70.0, 80.0]));
            // 頂点の間で値の違うテクスチャの座標は、頂点の座標から求めた値との差を比べる。
            let uv = "position.xy * float2(0.5, -0.5) + 0.5";
            let first = format!("float4(uv0.xy - ({uv}), uv0.zw)");
            set(3, &first, [0.0, 0.0, 1.0, 1.0]);
            // 2つ目がなければ、1つ目と同じになる。
            let second = format!("float4(uv1.xy - ({uv}), uv1.zw)");
            if has_two_layers {
                set(4, "uv1", [0.25, 0.75, 1.0, 1.0]);
            } else {
                set(4, &second, [0.0, 0.0, 1.0, 1.0]);
            }
            let label = format!("{num} {has_bump}");
            let actual = read(rows);
            // 16ビットで保存した法線の丸め。
            for (row, (actual, expected)) in actual.iter().zip(&expected).enumerate() {
                for (a, e) in actual.iter().zip(expected) {
                    assert!(
                        (f64::from(*a) - e).abs() < 4e-5,
                        "{label} {row} {actual:?} {expected:?}"
                    );
                }
            }
            if has_bump {
                let mut rows = ["float4(0,0,0,0)"; 8];
                rows[0] = "float4(t, 0)";
                rows[1] = "float4(b, 0)";
                let actual = read(rows);
                // 面に沿って、テクスチャの座標の増える向き。Xは右、Yは下に増える。
                let expected = [[1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0]];
                for (a, e) in actual
                    .iter()
                    .zip(expected)
                    .flat_map(|(a, e)| a.iter().zip(e))
                {
                    assert!((f64::from(*a) - e).abs() < 1e-4, "{label} {actual:?}");
                }
            }
            if num > 0 {
                let mut rows = ["float4(0,0,0,0)"; 8];
                rows[0] = "float4(i0)";
                rows[1] = "w0";
                if num == 8 {
                    rows[2] = "float4(i1)";
                    rows[3] = "w1";
                }
                let actual = read(rows);
                // 強さの大きい順に並ぶとは限らないので、ボーンの番号ごとに比べる。番号は3倍になる。
                let sets = num / 4;
                let mut weights: Vec<_> = (0..sets)
                    .flat_map(|set| (0..4).map(move |i| (set, i)))
                    .map(|(set, i)| (actual[set * 2][i], actual[set * 2 + 1][i]))
                    .collect();
                weights.sort_by(|a, b| a.0.total_cmp(&b.0));
                let total = (num * (num + 1) / 2) as f64;
                for (bone, (index, weight)) in weights.into_iter().enumerate() {
                    assert_eq!(index, bone as f32 * 3.0, "{label}");
                    let expected = (bone + 1) as f64 / total;
                    // 強さは16ビットに切り捨てて保存し、読み込むときに、合計を1にする残りを最後のボーンに加える。
                    assert!(
                        (f64::from(weight) - expected).abs() < 8.0 / 65535.0,
                        "{label} {weight} {expected}"
                    );
                }
            }
        }
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.end().unwrap();
}

#[test]
fn cpuで動かした頂点の向きを渡す() {
    let _lock = common::lock();
    let dx = init();
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    tilt(&dx);
    let mut mesh = full();
    mesh.normals = vec![f(v(0.48, 0.64, -0.6))];
    mesh.bones = vec![bone(0, Matrix::IDENTITY); 9];
    let weights: Vec<_> = (0..9).map(|bone| (bone, 1.0)).collect();
    set_weights(&mut mesh, &[&weights[..]; 3]);
    let mut bumpy = material([255; 4]);
    bumpy.diffuse_layers = vec![layer(0)];
    bumpy.normal_layers = vec![layer(0)];
    let mut source = source(vec![mesh], vec![bumpy]);
    source.textures = vec![texture("a")];
    let images: &[(&str, ColorData, u32, &[Rgba])] =
        &[("a", ColorData::XRGB8, 1, &[[128, 128, 255, 255]])];
    let model = load_with_images(&dx, source, images);
    let world = MatrixD::scaling(v(2.0, 1.0, 1.0)) * MatrixD::rotation_z(0.5);
    dx.set_model_matrix(&model, Some(world)).unwrap();
    // 頂点の座標は動いているので、テクスチャの座標から、画面の全体に描く。
    let vertex = "
        struct Output { float4 pos : SV_Position; nointerpolation float4 rows[8] : TEXCOORD0; };
        Output main(float3 n : NORMAL, float3 t : TANGENT, float3 b : BINORMAL, float4 uv : TEXCOORD0)
        {
            Output output;
            output.pos = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.5, 1.0);
            [unroll] for (int i = 0; i < 8; i++) output.rows[i] = 0.0;
            output.rows[0].xyz = n;
            output.rows[1].xyz = t;
            output.rows[2].xyz = b;
            return output;
        }";
    use_shaders(&dx, vertex, PS_ROWS);
    dx.draw_model(&model).unwrap();
    let actual = read_rows(&dx, &target, 3);
    // 法線は、面に垂直なままになるように、拡大率の逆数を掛ける。接線と従法線は、面に沿って動く。
    let turned = MatrixD::rotation_z(0.5);
    let view = dx.transform_to_view_matrix();
    let expected = [v(0.24, 0.64, -0.6), v(1.0, 0.0, 0.0), v(0.0, -1.0, 0.0)]
        .map(|vector| vector.normalize().unwrap())
        .map(|vector| vector.transform_sr(&turned).transform_sr(&view));
    for (actual, expected) in actual.iter().zip(expected) {
        for (a, e) in actual.iter().zip([expected.x, expected.y, expected.z]) {
            // 16ビットで保存した法線の丸め。
            assert!((f64::from(*a) - e).abs() < 1e-4, "{actual:?} {expected:?}");
        }
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.end().unwrap();
}

#[test]
fn 共通の定数を渡す() {
    let _lock = common::lock();
    let dx = init();
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    tilt(&dx);
    let view = dx.transform_to_view_matrix();
    let mut shiny = material([51, 102, 153, 204]);
    shiny.specular = ColorF::new(0.1, 0.2, 0.3, 0.4);
    shiny.ambient = ColorF::new(0.5, 0.6, 0.7, 0.8);
    shiny.emissive = ColorF::new(0.01, 0.02, 0.03, 0.04);
    shiny.power = 7.0;
    let mut flat = shiny.clone();
    flat.power = 0.0;
    let model = load(&dx, source(vec![full()], vec![shiny]));
    dx.set_model_diffuse_color_scale(&model, ColorF::new(0.5, 1.0, 1.0, 1.0))
        .unwrap();
    dx.set_model_opacity_rate(&model, 0.25).unwrap();

    // ライトも霧もない。
    dx.set_light_enable(false);
    dx.set_global_ambient_light(ColorF::new(0.2, 0.4, 0.6, 0.8))
        .unwrap();
    let mut expected = vec![[0.0; 4]; 54];
    expected[42..46].copy_from_slice(&[
        [0.1, 0.4, 0.6, 0.8],
        [0.1, 0.2, 0.3, 0.4],
        [
            0.2 * 0.5 + 0.01,
            0.4 * 0.6 + 0.02,
            0.6 * 0.7 + 0.03,
            0.8 * 0.8 + 0.04,
        ],
        [7.0, 0.0, 0.0, 0.0],
    ]);
    let e = std::f64::consts::E;
    // 初めの範囲は、0から1500と、0から1。
    expected[46..54].copy_from_slice(&[
        [0.0; 4],
        [1.0, -1.0 / 1500.0, 1.0, 0.0],
        [e, 0.0, 0.0, 0.0],
        [1.0; 4],
        [0.0; 4],
        [1.0, -1.0, 1.0, 0.0],
        [e, 0.0, 0.0, 0.0],
        [1.0; 4],
    ]);
    let rows = pixel_constants(&dx, &target, &model, 0, 54);
    assert_rows(&rows, &expected, "光なし");
    // 光沢の強さが0でも、原典と同じように、0にはしない。
    let flat = load(&dx, source(vec![full()], vec![flat]));
    let rows = pixel_constants(&dx, &target, &flat, 0, 54);
    assert_eq!(rows[45], [1e-11, 0.0, 0.0, 0.0]);

    // 平行光、点光源、スポットライトと、2種類の霧。
    dx.set_light_enable(true);
    dx.set_light_direction(v(3.0, 0.0, 4.0)).unwrap();
    dx.set_light_dif_color(ColorF::new(0.11, 0.12, 0.13, 1.0))
        .unwrap();
    dx.set_light_spc_color(ColorF::new(0.21, 0.22, 0.23, 1.0))
        .unwrap();
    dx.set_light_amb_color(ColorF::new(0.31, 0.32, 0.33, 0.5))
        .unwrap();
    let atten = |range| LightRangeAtten {
        range,
        atten0: 0.7,
        atten1: 0.05,
        atten2: 0.002,
    };
    let (place, direction) = (v(5.0, 6.0, 7.0), v(0.0, 0.6, 0.8));
    let point = dx.create_point_light_handle(place, atten(50.0)).unwrap();
    let spot = dx
        .create_spot_light_handle(place, direction, 1.2, 0.8, atten(30.0))
        .unwrap();
    for light in [&point, &spot] {
        let color = ColorF::new(0.5, 0.25, 0.75, 1.0);
        dx.set_light_dif_color_handle(light, color).unwrap();
        dx.set_light_spc_color_handle(light, color).unwrap();
        dx.set_light_amb_color_handle(light, color).unwrap();
    }
    dx.set_fog_enable(true);
    dx.set_fog_mode(FogMode::Linear);
    dx.set_fog_start_end(10.0, 30.0).unwrap();
    dx.set_fog_color(51, 102, 153);
    dx.set_vertical_fog_enable(true);
    dx.set_vertical_fog_mode(FogMode::Exp2);
    dx.set_vertical_fog_density(3.0, 0.125).unwrap();
    let position = place.transform(&view);
    let sun = v(0.6, 0.0, 0.8).transform_sr(&view);
    let spot_direction = direction.transform_sr(&view);
    let (outer, inner) = (0.6_f64.cos(), 0.4_f64.cos());
    let color = [0.5, 0.25, 0.75];
    let ambient = [0.25, 0.15, 0.525, 0.8];
    let check = |rows: &[[f32; 4]], label: &str| {
        // 使わない値は0。種類は、平行光が3、点光源が1、スポットライトが2。
        let directional = [
            [int(3), 0.0, 0.0, 0.0],
            [0.0; 4],
            [sun.x, sun.y, sun.z, 1.0],
            [0.11, 0.12, 0.13, 0.0],
            [0.21, 0.22, 0.23, 0.0],
            [0.31 * 0.5, 0.32 * 0.6, 0.33 * 0.7, 0.5 * 0.8],
            [1.0, 0.0, 0.0, 0.0],
        ];
        let mut actual = rows[..7].to_vec();
        // どこまでも届く。
        assert!(actual[1][3] >= 1e30, "{label}");
        actual[1][3] = 0.0;
        assert_rows(&actual, &directional, label);
        let light = |kind, range: f64, direction: [f64; 3], param0, param1| {
            [
                [int(kind), 0.0, 0.0, 0.0],
                [position.x, position.y, position.z, range * range],
                [direction[0], direction[1], direction[2], 1.0],
                [color[0], color[1], color[2], param0],
                [color[0], color[1], color[2], param1],
                ambient,
                [0.7, 0.05, 0.002, 0.0],
            ]
        };
        // 原典と同じように、平行光、スポットライト、点光源の順に並ぶ。
        let direction = [spot_direction.x, spot_direction.y, spot_direction.z];
        let spot = light(2, 30.0, direction, outer, 1.0 / (inner - outer));
        assert_rows(&rows[7..14], &spot, label);
        assert_rows(&rows[14..21], &light(1, 50.0, [0.0; 3], 0.0, 0.0), label);
        assert_rows(&rows[21..42], &[[0.0; 4]; 21], label);
        assert_rows(
            &rows[46..50],
            &[
                [int(3), 0.0, 0.0, 0.0],
                [1.5, -0.05, 1.0, 0.0],
                [e, 0.0, 0.0, 0.0],
                [0.2, 0.4, 0.6, 1.0],
            ],
            label,
        );
        assert_rows(
            &rows[50..],
            &[
                [int(2), 0.0, 0.0, 0.0],
                [1.0, -1.0, 0.125, 3.0],
                [e, 0.0, 0.0, 0.0],
                [1.0; 4],
            ],
            label,
        );
    };
    check(&pixel_constants(&dx, &target, &model, 0, 54), "ピクセル");
    check(&vertex_constants(&dx, &target, &model, 0, 54), "頂点");
    dx.set_vertical_fog_mode(FogMode::Exp);
    let rows = pixel_constants(&dx, &target, &model, 0, 54);
    assert_eq!(rows[50][0].to_bits(), 1);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.end().unwrap();
}

#[test]
fn 行列と材質の定数を渡す() {
    let _lock = common::lock();
    let dx = init();
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    tilt(&dx);
    let view = dx.transform_to_view_matrix();
    let world = MatrixD::rotation_y(0.3) * MatrixD::translation(v(1.0, 2.0, 3.0));

    let (w, h) = (f64::from(WIDTH), f64::from(HEIGHT));
    let mut expected = vec![
        // 描画先の画素の座標を、クリップ座標にする行列。
        [2.0 / w, 0.0, 0.0, -1.0],
        [0.0, -2.0 / h, 0.0, 1.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
        // 縦が48、奥行きが0から100の平行投影。
        [2.0 / w, 0.0, 0.0, 0.0],
        [0.0, 2.0 / h, 0.0, 0.0],
        [0.0, 0.0, 0.01, 0.0],
        [0.0, 0.0, 0.0, 1.0],
        // `LocalWorldMatrix`で、ビュー座標にする。
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    expected.extend(columns(&(world * view)));
    // 輪郭線の太さと、色の選び方。
    expected.extend([[0.0; 4], [0.0; 4]]);
    let mut plain = material([255; 4]);
    plain.specular = ColorF::new(0.0, 0.0, 0.0, 1.0);
    let mut source_model = source(vec![full()], vec![plain.clone()]);
    source_model.textures = vec![dxrust_model::Texture {
        scale: [2.0, 3.0],
        ..texture("a")
    }];
    source_model.materials[0].diffuse_layers = vec![layer(0)];
    let images: &[(&str, ColorData, u32, &[Rgba])] = &[("a", ColorData::XRGB8, 1, &[[255; 4]])];
    let model = load_with_images(&dx, source_model, images);
    dx.set_model_matrix(&model, Some(world)).unwrap();
    let base = |model: &Model| vertex_constants(&dx, &target, model, 1, 16);
    assert_rows(&base(&model), &expected, "鏡面反射光なし");
    dx.set_model_use_vertex_diffuse_color(&model, true).unwrap();
    assert_rows(&base(&model)[15..], &[[1.0, 0.0, 0.0, 0.0]], "頂点の色");
    dx.set_model_use_vertex_diffuse_color(&model, false)
        .unwrap();
    dx.set_model_use_vertex_specular_color(&model, true)
        .unwrap();
    assert_rows(
        &base(&model)[15..],
        &[[0.0, 1.0, 1.0, 0.0]],
        "頂点の鏡面反射光",
    );
    let mut shiny = plain;
    shiny.specular = ColorF::new(0.0, 0.0, 0.1, 1.0);
    let shiny = load(&dx, source(vec![full()], vec![shiny]));
    assert_rows(&base(&shiny)[15..], &[[0.0, 0.0, 1.0, 0.0]], "鏡面反射光");
    dx.set_model_specular_color_scale(&shiny, ColorF::new(1.0, 1.0, 0.0, 1.0))
        .unwrap();
    assert_rows(&base(&shiny)[15..], &[[0.0; 4]], "鏡面反射光の倍率");

    // シャドウマップを使わなければ、どこも範囲の外になる。テクスチャの座標の倍率は、1番目だけ。
    let other = vertex_constants(&dx, &target, &model, 2, 18);
    let outside = [
        [0.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let (u, v2) = ([1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]);
    let mut expected = outside.repeat(3);
    expected.extend([[2.0, 0.0, 0.0, 0.0], [0.0, 3.0, 0.0, 0.0], u, v2, u, v2]);
    assert_rows(&other, &expected, "ほかの行列");
    // フレームの変換は、テクスチャの倍率を掛けた後に使う。3行目と4行目の平行移動は、まとめて渡す。
    let mut matrix = MatrixD::IDENTITY;
    matrix.m[0][..2].copy_from_slice(&[5.0, 7.0]);
    matrix.m[1][..2].copy_from_slice(&[11.0, 13.0]);
    matrix.m[2][..2].copy_from_slice(&[0.5, 0.25]);
    matrix.m[3][..2].copy_from_slice(&[1.0, 2.0]);
    dx.set_model_frame_texture_address_transform_matrix(&model, 0, matrix)
        .unwrap();
    let transformed = vertex_constants(&dx, &target, &model, 2, 18);
    expected[12] = [2.0 * 5.0, 3.0 * 11.0, 1.5, 0.0];
    expected[13] = [2.0 * 7.0, 3.0 * 13.0, 2.25, 0.0];
    assert_rows(&transformed, &expected, "フレームの画像の座標の変換");
    dx.reset_model_frame_texture_address_transform(&model, 0)
        .unwrap();
    let map = dx.make_shadow_map(16, 16).unwrap();
    dx.set_shadow_map_light_direction(&map, v(1.0, 0.0, 1.0))
        .unwrap();
    dx.set_shadow_map_draw_area(&map, v(-9.0, -8.0, -7.0), v(9.0, 8.0, 7.0))
        .unwrap();
    dx.set_shadow_map_adjust_depth(&map, 0.0625).unwrap();
    dx.set_shadow_map_gradation_param(&map, 0.25).unwrap();
    dx.shadow_map_draw(&map, || Ok(())).unwrap();
    dx.set_use_shadow_map(1, Some(&map)).unwrap();
    dx.set_light_use_shadow_map(1, false).unwrap();
    let to_map = dx.shadow_map_view_projection_matrix(&map).unwrap().unwrap();
    // 影の行列は、ビュー座標から求める。`view`を掛けると、ワールド座標からの行列に戻る。
    let other = vertex_constants(&dx, &target, &model, 2, 18);
    assert_rows(&other[..4], &outside, "0番");
    assert_rows(&other[8..12], &outside, "2番");
    assert_rows(&other[7..8], &[[0.0, 0.0, 0.0, 1.0]], "1番");
    for (index, row) in other[4..7].iter().enumerate() {
        let row = row.map(f64::from);
        let back: Vec<_> = (view.m.iter())
            .map(|view_row| view_row.iter().zip(row).map(|(a, b)| a * b).sum::<f64>())
            .collect();
        for (actual, expected) in back.iter().zip(column(&to_map, index)) {
            assert!((actual - expected).abs() < 1e-5, "{back:?} {expected}");
        }
    }
    let shadow = pixel_constants(&dx, &target, &model, 2, 6);
    let unused = [[1.0, 0.0, 1.0, 1.0], [1.0, 0.0, 0.0, 0.0]];
    assert_rows(&shadow[..2], &unused, "影0番");
    // 影を受けないライトは1。
    assert_rows(
        &shadow[2..4],
        &[[0.0625, 0.25, 1.0, 1.0], [1.0, 0.0, 0.0, 0.0]],
        "影1番",
    );
    assert_rows(&shadow[4..], &unused, "影2番");
    dx.set_light_use_shadow_map(1, true).unwrap();
    let shadow = pixel_constants(&dx, &target, &model, 2, 6);
    assert_rows(
        &shadow[2..4],
        &[[0.0625, 0.25, 0.0, 1.0], [1.0, 0.0, 0.0, 0.0]],
        "影1番",
    );
    dx.set_use_shadow_map(1, None).unwrap();

    // ピクセルシェーダーのb1。
    let zero = [0.0; 4];
    let base = |model: &Model| pixel_constants(&dx, &target, model, 1, 5);
    // 比べる方法は、`DX_CMP_GREATER`(5)。基準は-1なので、必ず描く。
    let normal = [
        [1.0; 4],
        [0.0, -1.0 / 255.0, 0.0, 0.0],
        [int(5), 0.0, 0.0, 0.0],
        zero,
        zero,
    ];
    assert_rows(&base(&model), &normal, "ピクセル");
    let mut tested = material([255; 4]);
    tested.draw_blend_param = 51;
    tested.alpha_test = Some(AlphaTest {
        function: CompareFunction::LessEqual,
        reference: 102,
    });
    let mut blended = tested.clone();
    blended.draw_blend_mode = DrawBlendMode::Alpha;
    let tested = load(&dx, source(vec![full()], vec![tested]));
    dx.set_model_opacity_rate(&tested, 0.5).unwrap();
    dx.set_use_light_angle_attenuation(false);
    dx.set_use_half_lambert_lighting(true);
    // 材質の合成の割合(51/255)と、モデルの不透明度の積。
    let expected = [
        [1.0, 1.0, 1.0, 0.1],
        [0.0, 0.4, 0.0, 0.0],
        [int(4), int(1), int(1), 0.0],
        zero,
        zero,
    ];
    assert_rows(&base(&tested), &expected, "設定あり");
    // アルファを掛けて描く設定。
    let blended = load(&dx, source(vec![full()], vec![blended]));
    let flag = "cbuffer Data : register(b1) { float4 Rows[2]; }
        float4 main() : SV_Target { return float4(Rows[1].xy, 0.0, 1.0); }";
    use_shaders(&dx, VS_RAW, flag);
    for (use_mul_alpha, expected) in [(false, 0.0), (true, 1.0)] {
        dx.set_model_use_draw_mul_alpha_color(&blended, use_mul_alpha)
            .unwrap();
        dx.draw_model(&blended).unwrap();
        let rows = read_rows(&dx, &target, 1);
        assert_rows(&rows, &[[expected, 0.4, 0.0, 1.0]], "アルファを掛ける");
    }
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.end().unwrap();
}

#[test]
fn 材質の種類ごとの値と足す色を渡す() {
    let _lock = common::lock();
    let dx = init();
    let target = float_target(&dx);
    dx.set_draw_screen(&target).unwrap();
    let mut shiny = material([255; 4]);
    shiny.power = 7.0;
    let model = load(&dx, source(vec![full()], vec![shiny]));
    // `MaterialData`の4行目。6個のライトの後にある。
    let colors = || pixel_constants(&dx, &target, &model, 0, 45)[42..].to_vec();
    let normal_colors = colors();
    let check = |expected: [f64; 3], label: &str| {
        let [a, b, c] = expected;
        // 色は、種類によって変わらない。
        assert_eq!(colors(), normal_colors, "{label}");
        let rows = vertex_constants(&dx, &target, &model, 0, 46);
        assert_rows(&rows[45..], &[[7.0, a, b, c]], label);
        let rows = pixel_constants(&dx, &target, &model, 0, 46);
        assert_rows(&rows[45..], &[[7.0, a, b, c]], label);
    };
    check([0.0; 3], "普通の材質");
    use ModelMaterialType::*;
    let (min, max, clip, cmp) = (0.25, 3.5, -1.5, 9.0);
    for (material_type, expected) in [
        (MatSpecLuminanceUnorm { min, max }, [0.25, 3.5, 0.0]),
        (
            MatSpecLuminanceClipUnorm { min, max, clip },
            [0.25, 3.5, -1.5],
        ),
        (MatSpecLuminanceCmpGreaterEqual { cmp }, [9.0, 0.0, 0.0]),
        (MatSpecPowerUnorm { min, max }, [0.25, 3.5, 0.0]),
        (MatSpecPowerClipUnorm { min, max, clip }, [0.25, 3.5, -1.5]),
        (MatSpecPowerCmpGreaterEqual { cmp }, [9.0, 0.0, 0.0]),
        (Toon, [0.0; 3]),
    ] {
        dx.set_model_material_type(&model, 0, material_type)
            .unwrap();
        check(expected, &format!("{material_type:?}"));
    }
    // ピクセルシェーダーのb1の`DrawAddColor`。
    let add_color = || pixel_constants(&dx, &target, &model, 1, 5)[4];
    assert_eq!(add_color(), [0.0; 4]);
    dx.set_model_material_draw_add_color(&model, 0, 51, -255, 1020)
        .unwrap();
    assert_rows(&[add_color()], &[[0.2, -1.0, 4.0, 0.0]], "足す色");
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.end().unwrap();
}

/// `slot`番の画像を、`(u, v)`で読んだ色を返す。
fn read_map(dx: &Dx, model: &Model, slot: u32, u: f64, v: f64) -> Rgba {
    let read = format!(
        "Texture2D Image : register(t{slot}); SamplerState Sampler : register(s{slot});
        float4 main() : SV_Target {{ return Image.SampleLevel(Sampler, float2({u}, {v}), 0); }}"
    );
    use_shaders(dx, VS_RAW, &read);
    render(dx, || dx.draw_model(model)).pixel(1, 1)
}

#[test]
fn 材質の画像を決まった番号に渡す() {
    let _lock = common::lock();
    let dx = init();
    // 番号ごとに色が違う、1画素の画像。
    let colors: [[Rgba; 1]; 7] = std::array::from_fn(|i| [[i as u8 * 30 + 20, 9, 7, 255]]);
    let names = ["0", "1", "2", "3", "4", "5", "6"];
    let images: Vec<_> = (names.iter().zip(&colors))
        .map(|(&name, color)| (name, ColorData::XRGB8, 1, &color[..]))
        .collect();
    let make = |material| {
        let source = dxrust_model::SourceModel {
            textures: names.map(texture).to_vec(),
            ..source(vec![full()], vec![material])
        };
        load_with_images(&dx, source, &images)
    };
    let mut mapped = material([255; 4]);
    mapped.diffuse_layers = vec![layer(0), layer(6)];
    mapped.normal_layers = vec![layer(1)];
    mapped.specular_layers = vec![layer(2)];
    mapped.toon.diffuse_grad_texture = GradTexture::Texture(3);
    mapped.toon.specular_grad_texture = GradTexture::Texture(4);
    mapped.toon.sphere_map_texture = Some(5);
    // 読む番号と、画像。
    let slots = [(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5), (7, 6)];
    // 渡さない番号を読むと0になり、画面の不透明な黒になる。
    let nothing = [0, 0, 0, 0];
    for material_type in [
        MaterialType::Normal,
        MaterialType::Toon,
        MaterialType::Toon2,
    ] {
        let is_toon = material_type != MaterialType::Normal;
        let mut material = mapped.clone();
        material.toon.material_type = material_type;
        let model = make(material);
        for (slot, image) in slots {
            let expected = if is_toon || !(3..=5).contains(&slot) {
                colors[image][0]
            } else {
                nothing
            };
            let actual = read_map(&dx, &model, slot, 0.5, 0.5);
            assert_eq!(actual, expected, "{material_type:?} {slot}");
        }
        // 1枚目のディフューズマップがなくても、2枚目は変わらない。
        dx.set_model_material_diffuse_map_texture(&model, 0, None)
            .unwrap();
        assert_eq!(read_map(&dx, &model, 0, 0.5, 0.5), [255; 4]);
        assert_eq!(read_map(&dx, &model, 7, 0.5, 0.5), colors[6][0]);
        // 色を、同じ色合いの最も明るい色に変える、3次元の画像。
        let read = "
            Texture3D Image : register(t6); SamplerState Sampler : register(s6);
            float4 main() : SV_Target
            { return Image.SampleLevel(Sampler, float3(0.5, 0.25, 0.125), 0); }";
        use_shaders(&dx, VS_RAW, read);
        let vivid = render(&dx, || dx.draw_model(&model)).pixel(1, 1);
        if is_toon {
            // 1辺が128画素なので、赤は63と64、緑は31と32、青は15と16番目の画素の中間を読む。
            // 画素の色は、最も大きい成分を255にする比で、小数を切り捨てたもの。
            // 原典の`RGBtoVMaxRGBI`は、整数の計算を重ねるので、1段階ほど違う画素がある。
            let average = |position: u32| {
                let texels = [(0, 0), (0, 1), (1, 0), (1, 1)]
                    .map(|(red, own)| (position + own) * 255 / (63 + red));
                f64::from(texels.into_iter().sum::<u32>()) / 4.0
            };
            let expected = [255.0, average(31), average(15), 255.0];
            for (actual, expected) in vivid.into_iter().zip(expected) {
                // 誤差は、画面に書き込むときの丸め。
                assert!((f64::from(actual) - expected).abs() <= 1.0, "{vivid:?}");
            }
        } else {
            assert_eq!(vivid, nothing);
        }
        // 利用者が設定した画像を優先する。
        let user = common::graph::opaque_graph(&dx, 1, &[[1, 2, 3, 255]]);
        for slot in 1..=7 {
            dx.set_use_texture_to_shader(slot as usize, Some(&user))
                .unwrap();
            assert_eq!(read_map(&dx, &model, slot, 0.5, 0.5), [1, 2, 3, 255]);
            dx.set_use_texture_to_shader(slot as usize, None).unwrap();
        }
    }

    // 画像を使わない材質。
    let gray = |value: u8| [value, value, value, 255];
    for material_type in [
        MaterialType::Normal,
        MaterialType::Toon,
        MaterialType::Toon2,
    ] {
        let mut material = material([255; 4]);
        material.toon.material_type = material_type;
        let model = make(material);
        for slot in [1, 5, 7] {
            assert_eq!(read_map(&dx, &model, slot, 0.5, 0.5), nothing, "{slot}");
        }
        assert_eq!(read_map(&dx, &model, 2, 0.5, 0.5), [255; 4]);
        // 標準のグラデーションは、4段階。Toon2の拡散光だけは、白い画像。
        for (position, value) in [(0.125, 0), (0.375, 85), (0.625, 170), (0.875, 255)] {
            let (diffuse, specular) = match material_type {
                MaterialType::Normal => (nothing, nothing),
                MaterialType::Toon => (gray(value), gray(value)),
                _ => ([255; 4], gray(value)),
            };
            let read = |slot| read_map(&dx, &model, slot, position, 0.5);
            assert_eq!(read(3), diffuse, "{material_type:?} {position}");
            assert_eq!(read(4), specular, "{material_type:?} {position}");
        }
    }
    dx.end().unwrap();
}

#[test]
fn 画像を決まった番号に渡す() {
    let _lock = common::lock();
    let dx = init();
    let (red, green, blue) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]);
    let mut mapped = material([255; 4]);
    mapped.diffuse_layers = vec![layer(0)];
    let make = |material: Material, address_mode| {
        let mut source = source(vec![full()], vec![material]);
        source.textures = vec![dxrust_model::Texture {
            address_mode_u: address_mode,
            address_mode_v: address_mode,
            ..texture("a")
        }];
        load_with_images(&dx, source, &[("a", ColorData::XRGB8, 2, &[red, green])])
    };
    // 画面の左から、テクスチャの座標の0から2を読む。
    let read = "
        Texture2D Image : register(t0); SamplerState Sampler : register(s0);
        float4 main(float4 pos : SV_Position) : SV_Target
        { return Image.Sample(Sampler, float2(pos.x / 32.0, 0.5)); }";
    use_shaders(&dx, VS_RAW, read);
    let clamp = make(mapped.clone(), dxrust_model::AddressMode::Clamp);
    assert_pixels(&render(&dx, || dx.draw_model(&clamp)), |x, _| {
        if x < 16 { red } else { green }
    });
    let wrap = make(mapped, dxrust_model::AddressMode::Wrap);
    let is_wrapped = |x: u32, _| {
        if (x / 16).is_multiple_of(2) {
            red
        } else {
            green
        }
    };
    assert_pixels(&render(&dx, || dx.draw_model(&wrap)), is_wrapped);
    // 画像のない材質では、白い画像になる。
    let plain = load(&dx, source(vec![full()], vec![material([255; 4])]));
    assert_pixels(&render(&dx, || dx.draw_model(&plain)), |_, _| [255; 4]);
    // 利用者が設定した画像を優先する。外すと戻る。
    let user = common::graph::opaque_graph(&dx, 1, &[blue]);
    dx.set_use_texture_to_shader(0, Some(&user)).unwrap();
    assert_pixels(&render(&dx, || dx.draw_model(&wrap)), |_, _| blue);
    dx.set_use_texture_to_shader(0, None).unwrap();
    assert_pixels(&render(&dx, || dx.draw_model(&wrap)), is_wrapped);
    let read = "
        Texture2D Image : register(t5); SamplerState Sampler : register(s5);
        float4 main() : SV_Target { return Image.Sample(Sampler, float2(0.5, 0.5)); }";
    use_shaders(&dx, VS_RAW, read);
    dx.set_use_texture_to_shader(5, Some(&user)).unwrap();
    assert_pixels(&render(&dx, || dx.draw_model(&wrap)), |_, _| blue);

    // シャドウマップは、8番から10番。使わない番号を読むと、0になる。
    let target = float_target(&dx);
    let depth_model = load(
        &dx,
        source(
            vec![polygon(
                0,
                &[
                    v(-50.0, 50.0, 25.0),
                    v(150.0, 50.0, 25.0),
                    v(-50.0, -150.0, 25.0),
                ],
            )],
            vec![material([255; 4])],
        ),
    );
    for slot in 0..3 {
        let map = dx.make_shadow_map(16, 16).unwrap();
        dx.set_shadow_map_light_direction(&map, v(0.0, 0.0, 1.0))
            .unwrap();
        dx.set_shadow_map_draw_area(&map, v(-9.0, -8.0, 0.0), v(9.0, 8.0, 100.0))
            .unwrap();
        // シャドウマップには、利用者のシェーダーを使わずに描く。
        dx.set_use_model_orig_shader(false);
        dx.shadow_map_draw(&map, || dx.draw_model(&depth_model))
            .unwrap();
        dx.set_use_model_orig_shader(true);
        dx.set_use_shadow_map(slot, Some(&map)).unwrap();
        let read = "
            Texture2D Maps[3] : register(t8); SamplerState Samplers[3] : register(s8);
            float4 main() : SV_Target
            {
                return float4(Maps[0].Sample(Samplers[0], float2(0.5, 0.5)).r,
                    Maps[1].Sample(Samplers[1], float2(0.5, 0.5)).r,
                    Maps[2].Sample(Samplers[2], float2(0.5, 0.5)).r, 1.0);
            }";
        use_shaders(&dx, VS_RAW, read);
        dx.set_draw_screen(&target).unwrap();
        dx.draw_model(&plain).unwrap();
        let [row] = read_rows(&dx, &target, 1)[..] else {
            unreachable!()
        };
        let depth = read_back_shadow_map(&dx, &map).unwrap()[8 * 16 + 8];
        assert!((depth - 0.25).abs() < 0.01, "{depth}");
        for (index, value) in row.into_iter().take(3).enumerate() {
            let expected = if index == slot { depth } else { 0.0 };
            assert_eq!(value, expected, "{slot} {index}");
        }
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        dx.set_use_shadow_map(slot, None).unwrap();
    }
    dx.end().unwrap();
}

#[test]
fn 利用者の定数バッファを優先する() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, source(vec![full()], vec![material([255, 0, 0, 255])]));
    // 頂点シェーダーのb1は、`VS_RAW`では使わない。
    use_shaders(
        &dx,
        VS_RAW,
        "
        cbuffer Base : register(b1) { float4 Color; }
        float4 main() : SV_Target { return Color; }",
    );
    let white = |_, _| [255; 4];
    assert_pixels(&render(&dx, || dx.draw_model(&model)), white);
    let buffer = common::shader::set_constant(&dx, ShaderType::Pixel, 1, [0.0, 0.4, 0.8, 1.0]);
    assert_pixels(&render(&dx, || dx.draw_model(&model)), |_, _| {
        [0, 102, 204, 255]
    });
    // ほかの種類のシェーダーには影響しない。
    dx.set_shader_constant_buffer(None, ShaderType::Pixel, 1)
        .unwrap();
    dx.set_shader_constant_buffer(Some(&buffer), ShaderType::Vertex, 1)
        .unwrap();
    assert_pixels(&render(&dx, || dx.draw_model(&model)), white);
    dx.end().unwrap();
}

#[test]
fn 材質の合成とモデルの設定に従う() {
    let _lock = common::lock();
    let dx = init();
    let front = v(0.0, 0.0, 0.5);
    let mut glass = material([255; 4]);
    glass.draw_blend_mode = DrawBlendMode::Add;
    let mesh = |z: f64| polygon(0, &[v(-1.0, 1.0, z), v(3.0, 1.0, z), v(-1.0, -3.0, z)]);
    let model = load(&dx, source(vec![mesh(front.z)], vec![glass]));
    use_shaders(
        &dx,
        "float4 main(float3 position : POSITION) : SV_Position { return float4(position, 1.0); }",
        "float4 main() : SV_Target { return float4(0.2, 0.4, 0.6, 0.5); }",
    );
    // 描画の設定は使わない。
    dx.set_draw_blend_mode(BlendMode::Sub, 100);
    dx.set_draw_bright(10, 20, 30);
    let added = |_, _| [BACK[0] + 26, BACK[1] + 51, BACK[2] + 77, 255];
    let image = render(&dx, || dx.draw_model(&model));
    let near = image
        .pixel(3, 4)
        .iter()
        .zip(added(0, 0))
        .all(|(a, b)| a.abs_diff(b) <= 1);
    assert!(near, "{:?}", image.pixel(3, 4));
    // 法線と位置を出力する設定でも、材質の設定のとおりに合成する。
    dx.set_model_draw_mode(ModelDrawMode::NormalDepth);
    assert!(render(&dx, || dx.draw_model(&model)).pixels == image.pixels);
    dx.set_model_draw_mode(ModelDrawMode::Normal);
    // Zバッファの値は1なので、遠い面だけを描く設定では描かない。
    dx.set_model_z_buffer_cmp_type(&model, CmpType::Greater)
        .unwrap();
    assert_pixels(&render(&dx, || dx.draw_model(&model)), |_, _| BACK);
    dx.set_model_use_z_buffer(&model, false).unwrap();
    assert_ne!(render(&dx, || dx.draw_model(&model)).pixel(3, 4), BACK);
    dx.set_model_visible(&model, false).unwrap();
    assert_pixels(&render(&dx, || dx.draw_model(&model)), |_, _| BACK);
    dx.end().unwrap();
}

#[test]
fn 輪郭線を利用者のシェーダーで描く() {
    let _lock = common::lock();
    let dx = init();
    let mut toon = material([255, 0, 0, 255]);
    toon.toon = MaterialToon {
        material_type: MaterialType::Toon,
        outline_width: 4.0,
        outline_dot_width: 0.0,
        outline_color: color_f([0, 0, 255, 255]),
        ..Default::default()
    };
    // 表の面は画面の左、輪郭線を描く裏の面は、画面の右に映る。
    let (left, right) = (-20.0, 14.0);
    let square = |x: f64| {
        [
            v(x, 8.0, 50.0),
            v(x + 10.0, 8.0, 50.0),
            v(x + 10.0, -8.0, 50.0),
            v(x, -8.0, 50.0),
        ]
    };
    let mut back = square(right);
    back.reverse();
    for num in [0, 2, 9] {
        let meshes = [square(left), back].map(|points| {
            let mut mesh = polygon(0, &points);
            mesh.normals = vec![f(v(1.0, 0.0, 0.0))];
            mesh.bones = vec![bone(0, Matrix::IDENTITY); num];
            let weights: Vec<_> = (0..num).map(|bone| (bone, 1.0)).collect();
            set_weights(&mut mesh, &[&weights[..]; 4]);
            mesh
        });
        let model = load(&dx, source(meshes.to_vec(), vec![toon.clone()]));
        let skin = if num == 2 {
            ", int4 b0 : BLENDINDICES0, float4 w0 : BLENDWEIGHT0"
        } else {
            ""
        };
        let rows = if num == 2 {
            "Matrices"
        } else {
            "LocalWorldMatrix"
        };
        let vertex = format!(
            "{VS_CONSTANTS}
            float4 main(float3 position : POSITION, float3 normal : NORMAL{skin}) : SV_Position
            {{
                float4 p = float4(position + normal * ToonOutLineSize.xyz, 1.0);
                p.y += 100.0 * any(TextureMatrix[0][0] - float4(1.0, 0.0, 0.0, 0.0));
                return to_clip(float3(dot(p, {rows}[0]), dot(p, {rows}[1]), dot(p, {rows}[2])));
            }}"
        );
        use_shaders(&dx, &vertex, PS_MATERIAL);
        let expected = |surface: bool, outline: bool| {
            move |x: u32, y: u32| {
                let (x, y) = (f64::from(x) + 0.5 - 32.0, f64::from(y) + 0.5 - 24.0);
                let is_in = |start: f64| y.abs() < 8.0 && start < x && x < start + 10.0;
                if surface && is_in(left) {
                    [255, 0, 0, 255]
                } else if outline && is_in(right + 4.0) {
                    [0, 0, 255, 255]
                } else {
                    BACK
                }
            }
        };
        let show = |category, visible| {
            dx.set_model_mesh_category_visible(&model, category, visible)
                .unwrap();
        };
        // 輪郭線は、初めは描かない。ライブラリのシェーダーの輪郭線の設定は使わない。
        assert_pixels(
            &render(&dx, || dx.draw_model(&model)),
            expected(true, false),
        );
        show(MeshCategory::OutlineOrigShader, true);
        show(MeshCategory::Outline, false);
        assert_pixels(&render(&dx, || dx.draw_model(&model)), expected(true, true));
        // `NormalDepth`は、利用者のシェーダーには影響しない。
        dx.set_model_draw_mode(ModelDrawMode::NormalDepth);
        assert_pixels(&render(&dx, || dx.draw_model(&model)), expected(true, true));
        dx.set_model_draw_mode(ModelDrawMode::Normal);
        show(MeshCategory::Normal, false);
        // 画像を貼らないので、フレームの画像の座標の変換は渡さない。
        dx.set_model_frame_texture_address_transform_matrix(
            &model,
            0,
            MatrixD::scaling(v(3.0, 1.0, 1.0)),
        )
        .unwrap();
        assert_pixels(
            &render(&dx, || dx.draw_model(&model)),
            expected(false, true),
        );

        // 太さは、モデルの拡大率に比例する。画面での太さの下限は、拡大率によらない。CPUで動かした頂点でも同じ。
        let mut dotted = toon.clone();
        dotted.toon.outline_width = 0.5;
        dotted.toon.outline_dot_width = 6.0;
        let dotted = load(&dx, source(meshes.to_vec(), vec![dotted]));
        // 拡大率と、2つのモデルの、画面での太さ。面に沿わない軸の拡大率が最も大きければ、GPUで動かす頂点では細くなる。
        let (thin, wide) = (Vector::new(2.0, 1.0, 0.5), Vector::new(2.0, 1.0, 4.0));
        let rate = if num == 9 { 1.0 } else { 0.5 };
        for (model, scale, width) in [
            (&model, thin, 8.0),
            (&dotted, thin, 6.0),
            (&model, wide, 16.0 * rate),
            (&dotted, wide, 6.0 * rate),
        ] {
            for (category, visible) in [
                (MeshCategory::OutlineOrigShader, true),
                (MeshCategory::Normal, false),
            ] {
                dx.set_model_mesh_category_visible(model, category, visible)
                    .unwrap();
            }
            dx.set_model_scale(model, scale).unwrap();
            let z = 50.0 * (1.0 - f64::from(scale.z));
            dx.set_model_position(model, v(-40.0, 0.0, z)).unwrap();
            let start = right * 2.0 - 40.0 + width;
            assert_pixels(&render(&dx, || dx.draw_model(model)), |x, y| {
                let (x, y) = (f64::from(x) + 0.5 - 32.0, f64::from(y) + 0.5 - 24.0);
                if y.abs() < 8.0 && start < x && x < start + 20.0 {
                    [0, 0, 255, 255]
                } else {
                    BACK
                }
            });
        }
    }
    dx.end().unwrap();
}

#[test]
fn 描けないシェーダーを拒む() {
    let _lock = common::lock();
    let dx = init();
    let mut mesh = full();
    mesh.bones = vec![bone(0, Matrix::IDENTITY)];
    set_weights(&mut mesh, &[&[(0, 1.0)][..]; 3]);
    let materials = || vec![material([255, 0, 0, 255])];
    let model = load(&dx, source(vec![full()], materials()));
    let skinned = load(&dx, source(vec![mesh], materials()));
    let assert_error = |result: Result<(), Error>, label: &str| {
        let is_expected = match &result {
            // 設定していないシェーダー。
            Err(Error::Core(CoreError::InvalidArgument { name, .. })) => {
                *name == "shader" && label.starts_with("設定なし")
            }
            Err(Error::Graphics(GraphicsError::ShadowMapDrawing)) => label == "シャドウマップ",
            Err(Error::Graphics(_)) => label == "接線なし" || label == "ボーンなし",
            _ => false,
        };
        assert!(is_expected, "{label} {result:?}");
    };
    let draw_all = |label: &str| {
        clear(&dx, BACK);
        assert_error(dx.draw_model(&model), label);
        assert_error(dx.draw_model_frame(&model, 0), label);
        assert_error(dx.draw_model_mesh(&model, 0), label);
        assert_error(dx.draw_model_triangle_list(&model, 0), label);
        assert_pixels(&screen(&dx), |_, _| BACK);
    };
    draw_all("設定なし: 両方");
    let vertex = vertex_shader(&dx, VS_RAW);
    let pixel = pixel_shader(
        &dx,
        "float4 main() : SV_Target { return float4(0.0, 1.0, 0.0, 1.0); }",
    );
    dx.set_use_vertex_shader(Some(&vertex)).unwrap();
    draw_all("設定なし: ピクセル");
    dx.set_use_vertex_shader(None).unwrap();
    dx.set_use_pixel_shader(Some(&pixel)).unwrap();
    draw_all("設定なし: 頂点");
    // モデルが持たない頂点の値を使うシェーダー。
    let bones = vertex_shader(
        &dx,
        "
        float4 main(float3 position : POSITION, int4 b : BLENDINDICES0) : SV_Position
        { return float4(position.xy, 0.5, 1.0 + b.x); }",
    );
    let tangent = vertex_shader(
        &dx,
        "
        float4 main(float3 position : POSITION, float3 t : TANGENT) : SV_Position
        { return float4(position.xy, 0.5, 1.0 + t.x); }",
    );
    dx.set_use_vertex_shader(Some(&tangent)).unwrap();
    draw_all("接線なし");
    dx.set_use_vertex_shader(Some(&bones)).unwrap();
    draw_all("ボーンなし");
    let green = |_, _| [0, 255, 0, 255];
    assert_pixels(&render(&dx, || dx.draw_model(&skinned)), green);
    // 使わないシェーダーで読めない値は、ライブラリのシェーダーには影響しない。
    dx.set_use_vertex_shader(Some(&vertex)).unwrap();
    assert_pixels(&render(&dx, || dx.draw_model(&model)), green);
    dx.set_use_model_orig_shader(false);
    dx.set_use_vertex_shader(Some(&bones)).unwrap();
    render(&dx, || dx.draw_model(&model));

    // シャドウマップには、利用者のシェーダーで描けない。
    dx.set_use_model_orig_shader(true);
    dx.set_use_vertex_shader(Some(&vertex)).unwrap();
    let map = dx.make_shadow_map(16, 16).unwrap();
    dx.set_shadow_map_draw_area(&map, v(-9.0, -8.0, 0.0), v(9.0, 8.0, 100.0))
        .unwrap();
    assert_error(
        dx.shadow_map_draw(&map, || dx.draw_model(&model)),
        "シャドウマップ",
    );
    dx.end().unwrap();
}
