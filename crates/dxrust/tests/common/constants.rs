//! 利用者のシェーダーに渡す、ライブラリの定数を読む処理。

#![allow(dead_code, reason = "試験の実行ファイルごとに、使う関数が異なるため")]

use dxrust::{
    ChannelFormat,
    ChannelType,
    Dx,
    Graph,
    GraphOptions,
    MatrixD,
    ScreenOptions,
    ShaderType,
    testing::read_back_graph_surface,
};

use super::{
    scene::{HEIGHT, WIDTH},
    shader::{pixel_shader, set_constant, vertex_shader},
};

/// 頂点の座標を、そのまま画面の座標にする。
pub const VS_RAW: &str = "
float4 main(float3 position : POSITION) : SV_Position { return float4(position.xy, 0.5, 1.0); }";

/// `PS_ROWS`のうち、値のビット列の16ビットずつを書き込むもの。
pub const PS_BITS: &str = "
struct Input { float4 pos : SV_Position; nointerpolation uint4 rows[8] : TEXCOORD0; };
float4 main(Input input) : SV_Target
{
    uint4 result = 0;
    [unroll] for (int i = 0; i < 8; i++) { if (i == int(input.pos.x)) result = input.rows[i]; }
    return float4(result);
}";

/// 頂点シェーダーとピクセルシェーダーを設定する。
#[track_caller]
pub fn use_shaders(dx: &Dx, vertex: &str, pixel: &str) {
    dx.set_use_vertex_shader(Some(&vertex_shader(dx, vertex)))
        .unwrap();
    dx.set_use_pixel_shader(Some(&pixel_shader(dx, pixel)))
        .unwrap();
}

/// 値を書き込む描画先を作る。
pub fn float_target(dx: &Dx) -> Graph {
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
pub fn read_rows(dx: &Dx, target: &Graph, num: usize) -> Vec<[f32; 4]> {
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
pub fn read_bits(read_half: impl Fn(u32) -> Vec<[f32; 4]>) -> Vec<[f32; 4]> {
    let (low, high) = (read_half(0), read_half(16));
    low.iter()
        .zip(&high)
        .map(|(low, high)| {
            std::array::from_fn(|i| f32::from_bits(low[i] as u32 | (high[i] as u32) << 16))
        })
        .collect()
}

#[track_caller]
pub fn assert_rows(actual: &[[f32; 4]], expected: &[[f64; 4]], label: &str) {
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
pub fn int(value: u32) -> f64 {
    f64::from(f32::from_bits(value))
}

/// 行列の、`column`番目の列。
pub fn column(matrix: &MatrixD, column: usize) -> [f64; 4] {
    matrix.m.map(|row| row[column])
}

pub fn columns(matrix: &MatrixD) -> [[f64; 4]; 3] {
    [0, 1, 2].map(|index| column(matrix, index))
}

/// `draw`で描くときに、利用者の頂点シェーダーが読む`slot`番の定数を、`num`行返す。
///
/// `draw`は、座標がそのまま画面の座標になり、画面の全体を覆う三角形を描く。
pub fn vertex_constants(
    dx: &Dx,
    target: &Graph,
    slot: u32,
    num: usize,
    draw: &dyn Fn(),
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
            set_constant(dx, ShaderType::Vertex, 4, offset);
            draw();
            rows.extend(read_rows(dx, target, 8));
        }
        rows.truncate(num);
        rows
    })
}

/// `draw`で描くときに、利用者のピクセルシェーダーが読む`slot`番の定数を、`num`行返す。`draw`は、`vertex_constants`と同じ。
pub fn pixel_constants(
    dx: &Dx,
    target: &Graph,
    slot: u32,
    num: usize,
    draw: &dyn Fn(),
) -> Vec<[f32; 4]> {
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
        draw();
        read_rows(dx, target, num)
    })
}
