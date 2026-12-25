//! シェーダーに値を渡す定数バッファの試験。
//!
//! 期待値は、原典の`DxGraphicsD3D11.cpp`と、HLSLの定数バッファの並びの仕様から決めた。

#![cfg(windows)]

mod common;

use common::{
    assert_pixels,
    graph::{Rgba, clear, screen},
    shader::{draw, set_constant, use_pixel_shader, vertex_shader},
};
use dxrust::{
    ColorF,
    CoreError,
    Dx,
    Error,
    Float2,
    Float4,
    GeometryShader,
    GraphicsError,
    HandleType,
    Matrix,
    Rect,
    ShaderConstantBuffer,
    ShaderType,
    Vector,
    testing::{draw_with_user_shader, read_back_graph},
};

const TYPES: [ShaderType; 3] = [ShaderType::Vertex, ShaderType::Geometry, ShaderType::Pixel];

#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, name: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) => {
            assert_eq!(actual, name);
        }
        result => panic!("{result:?}"),
    }
}

/// `b0`の`word`番目の4バイトを、整数のまま、下位から順に赤、緑、青、アルファに出すピクセルシェーダー。
const SHOW_WORDS: &str = "
cbuffer Data : register(b0) { uint4 Data[16]; }
float4 main(float4 pos : SV_Position) : SV_Target
{
    uint index = (uint)pos.x;
    uint value = Data[index / 4][index % 4];
    return float4(value & 255, (value >> 8) & 255, (value >> 16) & 255, value >> 24) / 255.0;
}";

/// シェーダーから見える、`buffer`の先頭からの内容。
fn words<const N: usize>(dx: &Dx, buffer: &ShaderConstantBuffer) -> [u32; N] {
    let target = dx.make_screen(64, 1, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    use_pixel_shader(dx, SHOW_WORDS);
    dx.set_shader_constant_buffer(Some(buffer), ShaderType::Pixel, 0)
        .unwrap();
    draw(dx);
    let image = read_back_graph(dx, &target, 0).unwrap();
    std::array::from_fn(|i| u32::from_le_bytes(image.pixel(i as u32, 0)))
}

fn bits<const N: usize>(values: [f32; N]) -> [u32; N] {
    values.map(f32::to_bits)
}

#[test]
fn 大きさを確かめる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    for size in [16, 32, 65520, 65536] {
        dx.create_shader_constant_buffer(size).unwrap();
    }
    for size in [
        0,
        1,
        4,
        15,
        17,
        24,
        65535,
        65537,
        65552,
        usize::MAX,
        1 << 32,
    ] {
        assert_invalid(dx.create_shader_constant_buffer(size), "size");
    }
}

#[test]
fn 最初の内容はすべて0() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    // 以前の内容が見えないように、値を書いたバッファを先に破棄しておく。
    for _ in 0..8 {
        let buffer = dx.create_shader_constant_buffer(256).unwrap();
        dx.write_shader_constant_buffer(&buffer, 0, &[u32::MAX; 64])
            .unwrap();
        dx.update_shader_constant_buffer(&buffer).unwrap();
    }
    let buffer = dx.create_shader_constant_buffer(256).unwrap();
    assert_eq!(words(&dx, &buffer), [0; 64]);
}

#[test]
fn 型ごとの並びで書き込む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let buffer = dx.create_shader_constant_buffer(256).unwrap();
    macro_rules! check {
        ($value:expr, $expected:expr) => {
            // 前後に残っている値が変わらないことも確かめる。
            dx.write_shader_constant_buffer(&buffer, 0, &[0xAAAA_AAAA_u32; 64])
                .unwrap();
            dx.write_shader_constant_buffer(&buffer, 4, $value).unwrap();
            dx.update_shader_constant_buffer(&buffer).unwrap();
            let expected = $expected;
            let mut all = [0xAAAA_AAAA_u32; 64];
            all[1..1 + expected.len()].copy_from_slice(&expected);
            assert_eq!(words(&dx, &buffer), all, stringify!($value));
        };
    }
    check!(&1.5_f32, bits([1.5]));
    check!(&-2_i32, [0xFFFF_FFFE]);
    check!(&0x1234_5678_u32, [0x1234_5678]);
    check!(&true, [1]);
    check!(&false, [0]);
    check!(&Float2::new(1.0, 2.0), bits([1.0, 2.0]));
    check!(&Vector::new(1.0, 2.0, 3.0), bits([1.0, 2.0, 3.0]));
    check!(&Float4::new(1.0, 2.0, 3.0, 4.0), bits([1.0, 2.0, 3.0, 4.0]));
    check!(&ColorF::new(0.1, 0.2, 0.3, 0.4), bits([0.1, 0.2, 0.3, 0.4]));
    let matrix = Matrix {
        m: std::array::from_fn(|row| std::array::from_fn(|column| (row * 10 + column) as f32)),
    };
    check!(
        &matrix,
        bits([
            0.0, 1.0, 2.0, 3.0, 10.0, 11.0, 12.0, 13.0, 20.0, 21.0, 22.0, 23.0, 30.0, 31.0, 32.0,
            33.0,
        ])
    );
    check!(
        &[Vector::new(1.0, 2.0, 3.0), Vector::new(4.0, 5.0, 6.0)],
        bits([1.0, 2.0, 3.0, 4.0, 5.0, 6.0])
    );
    check!([5_u32, 6, 7].as_slice(), [5, 6, 7]);
    let empty: [u32; 0] = [];
    check!(&empty, empty);
}

/// 公開ドキュメントのとおりに、`row_major`の行列と、境目をまたがない変数を読む。
#[test]
fn hlslの宣言に合わせて書き込む() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let target = dx.make_screen(4, 1, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    use_pixel_shader(
        &dx,
        "cbuffer Data : register(b0) {
            row_major float4x4 World;
            float4x4 Transposed;
            float4 Color; float2 Offset; int Count;
        }
        float4 main(float4 pos : SV_Position) : SV_Target
        {
            uint x = (uint)pos.x;
            if (x == 0) return World[1] / 255.0;
            if (x == 1) return Transposed[1] / 255.0;
            if (x == 2) return Color;
            return float4(Offset, Count, 255.0) / 255.0;
        }",
    );
    let matrix = Matrix {
        m: std::array::from_fn(|row| std::array::from_fn(|column| (row * 10 + column) as f32)),
    };
    let buffer = dx.create_shader_constant_buffer(160).unwrap();
    dx.write_shader_constant_buffer(&buffer, 0, &[matrix, matrix])
        .unwrap();
    dx.write_shader_constant_buffer(&buffer, 128, &ColorF::new(1.0, 0.0, 1.0, 0.0))
        .unwrap();
    dx.write_shader_constant_buffer(&buffer, 144, &[3.0_f32, 4.0])
        .unwrap();
    dx.write_shader_constant_buffer(&buffer, 152, &10_i32)
        .unwrap();
    dx.update_shader_constant_buffer(&buffer).unwrap();
    dx.set_shader_constant_buffer(Some(&buffer), ShaderType::Pixel, 0)
        .unwrap();
    draw(&dx);
    let image = read_back_graph(&dx, &target, 0).unwrap();
    assert_eq!(
        image.pixels,
        [
            [10, 11, 12, 13],
            [1, 11, 21, 31],
            [255, 0, 255, 0],
            [3, 4, 10, 255],
        ]
    );
}

#[test]
fn 書き込む範囲を確かめる() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let buffer = dx.create_shader_constant_buffer(32).unwrap();
    let write = |offset, value: &[u32]| dx.write_shader_constant_buffer(&buffer, offset, value);
    write(0, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    write(28, &[80]).unwrap();
    write(32, &[]).unwrap();
    // 4の倍数でない位置と、はみ出す位置。
    for (offset, value) in [
        (1, [9].as_slice()),
        (2, &[9]),
        (30, &[]),
        (32, &[9]),
        (28, &[9, 9]),
        (4, &[9; 8]),
        (0, &[9; 9]),
        (36, &[]),
        (usize::MAX - 3, &[9]),
        (usize::MAX, &[]),
    ] {
        assert_invalid(write(offset, value), "offset");
    }
    dx.update_shader_constant_buffer(&buffer).unwrap();
    assert_eq!(words(&dx, &buffer), [1, 2, 3, 4, 5, 6, 7, 80]);
}

#[test]
fn 書き込んだ値は更新するまで渡らない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let buffer = dx.create_shader_constant_buffer(16).unwrap();
    let clone = buffer.clone();
    dx.write_shader_constant_buffer(&buffer, 0, &7_u32).unwrap();
    assert_eq!(words(&dx, &buffer), [0]);
    // 複製は、同じバッファを共有する。
    dx.update_shader_constant_buffer(&clone).unwrap();
    assert_eq!(words(&dx, &buffer), [7]);
    // 更新した後も、書いた値は残る。
    dx.write_shader_constant_buffer(&buffer, 4, &8_u32).unwrap();
    dx.update_shader_constant_buffer(&buffer).unwrap();
    assert_eq!(words(&dx, &buffer), [7, 8]);
}

#[test]
fn 先に描いたものは更新しても変わらない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    use_pixel_shader(
        &dx,
        "cbuffer Data : register(b0) { float4 Color; }
        float4 main() : SV_Target { return Color; }",
    );
    let buffer = set_constant(&dx, ShaderType::Pixel, 0, [1.0, 0.0, 0.0, 1.0]);
    dx.set_draw_area(Rect::new(0, 0, 160, 240));
    draw(&dx);
    dx.write_shader_constant_buffer(&buffer, 0, &[0.0_f32, 1.0, 0.0, 1.0])
        .unwrap();
    dx.update_shader_constant_buffer(&buffer).unwrap();
    dx.set_draw_area(Rect::new(160, 0, 320, 240));
    draw(&dx);
    assert_pixels(&screen(&dx), |x, _| {
        if x < 160 {
            [255, 0, 0, 255]
        } else {
            [0, 255, 0, 255]
        }
    });
}

/// 14個の定数バッファの、`slot`番目の赤の値を読む式を持つ関数。
fn read_slots() -> String {
    let mut source = String::new();
    for slot in 0..14 {
        source += &format!("cbuffer Data{slot} : register(b{slot}) {{ float4 Value{slot}; }}\n");
    }
    source += "float read(uint slot)\n{\n    float value = -1.0;\n";
    for slot in 0..14 {
        source += &format!("    if (slot == {slot}) value = Value{slot}.x;\n");
    }
    source + "    return value;\n}\n"
}

/// 頂点、ジオメトリ、ピクセルシェーダーから見える値を、赤、緑、青に出すように設定する。画素のX座標が、番号になる。
fn use_slots(dx: &Dx) -> GeometryShader {
    let read = read_slots();
    // 1つの三角形が、1つの番号の画素を覆う。
    let vertex = format!(
        "{read}
        struct Output {{ float value : VALUE; uint slot : SLOT; uint corner : CORNER; }};
        Output main(uint id : SV_VertexID)
        {{
            Output output;
            output.slot = id / 3;
            output.corner = id % 3;
            output.value = read(id / 3);
            return output;
        }}"
    );
    let geometry = format!(
        "{read}
        struct Input {{ float value : VALUE; uint slot : SLOT; uint corner : CORNER; }};
        struct Output {{
            float4 pos : SV_Position;
            nointerpolation float2 value : VALUE;
            nointerpolation uint slot : SLOT;
        }};
        [maxvertexcount(3)]
        void main(triangle Input input[3], inout TriangleStream<Output> stream)
        {{
            for (uint i = 0; i < 3; i++) {{
                Output output;
                float left = input[i].slot / 8.0 - 1.0;
                output.pos = float4(
                    input[i].corner == 1 ? left + 0.25 : left,
                    input[i].corner == 2 ? -3.0 : 1.0,
                    0.5,
                    1.0);
                output.value = float2(input[i].value, read(input[i].slot));
                output.slot = input[i].slot;
                stream.Append(output);
            }}
        }}"
    );
    let pixel = format!(
        "{read}
        struct Input {{
            float4 pos : SV_Position;
            nointerpolation float2 value : VALUE;
            nointerpolation uint slot : SLOT;
        }};
        float4 main(Input input) : SV_Target
        {{
            return float4(input.value, read(input.slot), 1.0);
        }}"
    );
    let geometry = dx
        .load_geometry_shader_from_mem(&common::shader::compile(&geometry, "gs_4_0"))
        .unwrap();
    dx.set_use_vertex_shader(Some(&vertex_shader(dx, &vertex)))
        .unwrap();
    dx.set_use_geometry_shader(Some(&geometry)).unwrap();
    use_only_pixel(dx, &pixel);
    geometry
}

fn use_only_pixel(dx: &Dx, source: &str) {
    dx.set_use_pixel_shader(Some(&common::shader::pixel_shader(dx, source)))
        .unwrap();
}

/// `use_slots`で描いた、番号ごとの画素。
fn draw_slots(dx: &Dx) -> Vec<Rgba> {
    let target = dx.make_screen(16, 1, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    draw_with_user_shader(dx, 14 * 3, false).unwrap();
    let mut pixels = read_back_graph(dx, &target, 0).unwrap().pixels;
    pixels.truncate(14);
    pixels
}

#[test]
fn 種類と番号ごとに設定する() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    use_slots(&dx);
    // 設定していない番号は、0から3ではライブラリの定数、ほかでは0になる。
    let mut unset = [[0, 0, 0, 255]; 14];
    // 頂点シェーダーのb1の最初は、画素の座標をクリップ座標にする倍率(2/16)。
    unset[1][0] = 32;
    // ピクセルシェーダーのb1の最初は、色に掛ける値(1.0)。b2の最初は、使わない影のずれ(1.0)。
    unset[1][2] = 255;
    unset[2][2] = 255;
    assert_eq!(draw_slots(&dx), unset);

    for (i, shader_type) in TYPES.into_iter().enumerate() {
        for slot in 0..14 {
            // 種類と番号の両方で決まる値。
            let value = (i * 20 + slot + 1) as f32 / 255.0;
            set_constant(&dx, shader_type, slot, [value, 0.0, 0.0, 0.0]);
        }
    }
    let mut expected: Vec<Rgba> = (1..=14).map(|n| [n, n + 20, n + 40, 255]).collect();
    assert_eq!(draw_slots(&dx), expected);

    // 1つだけを外す。
    dx.set_shader_constant_buffer(None, ShaderType::Geometry, 13)
        .unwrap();
    expected[13][1] = 0;
    dx.set_shader_constant_buffer(None, ShaderType::Vertex, 0)
        .unwrap();
    expected[0][0] = 0;
    dx.set_shader_constant_buffer(None, ShaderType::Pixel, 5)
        .unwrap();
    expected[5][2] = 0;
    assert_eq!(draw_slots(&dx), expected);

    // 範囲の外の番号では、何も変わらない。
    let buffer = dx.create_shader_constant_buffer(16).unwrap();
    for shader_type in TYPES {
        for slot in [14, 15, usize::MAX] {
            for buffer in [None, Some(&buffer)] {
                assert_invalid(
                    dx.set_shader_constant_buffer(buffer, shader_type, slot),
                    "slot",
                );
            }
        }
    }
    assert_eq!(draw_slots(&dx), expected);
}

/// 原典では、0から3の番号を使うと、ライブラリ自身の描画に影響する。
#[test]
fn ライブラリの描画に影響しない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let draw_scene = |x| {
        let graph = common::graph::opaque_graph(&dx, 2, &[[10, 20, 30, 255], [40, 50, 60, 255]]);
        dx.draw_graph(x, 7, &graph, false).unwrap();
        dx.draw_triangle_3d(
            Vector::new(100.0, 40.0, 0.0),
            Vector::new(200.0, 200.0, 0.0),
            Vector::new(220.0, 60.0, 0.0),
            dxrust::get_color(200, 100, 50),
            true,
        )
        .unwrap();
        // ライトの計算も使う。
        let center = Vector::new(265.0, 120.0, 0.0);
        dx.draw_sphere_3d(center, 40.0, 16, dxrust::get_color(200, 100, 50), true)
            .unwrap();
    };
    clear(&dx, [1, 2, 3, 4]);
    draw_scene(5);
    let expected = screen(&dx);
    // 球は見えていて、明るさが一定でない。
    let shades = [240, 290].map(|x| expected.pixel(x, 120));
    assert_ne!(shades[0], [1, 2, 3, 4]);
    assert_ne!(shades[0], shades[1]);

    use_slots(&dx);
    for shader_type in TYPES {
        for slot in 0..14 {
            set_constant(&dx, shader_type, slot, [0.3; 4]);
        }
    }
    draw_slots(&dx);
    dx.set_draw_screen(dxrust::DrawScreen::Back).unwrap();
    clear(&dx, [1, 2, 3, 4]);
    draw_scene(5);
    assert_eq!(screen(&dx), expected);
}

#[test]
fn 設定している間はバッファが残る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let num = || dx.handle_num(HandleType::ShaderConstantBuffer);
    use_pixel_shader(
        &dx,
        "cbuffer Data : register(b13) { float4 Color; }
        float4 main() : SV_Target { return Color; }",
    );
    drop(set_constant(
        &dx,
        ShaderType::Pixel,
        13,
        [0.0, 0.0, 1.0, 1.0],
    ));
    assert_eq!(num(), 1);
    draw(&dx);
    assert_pixels(&screen(&dx), |_, _| [0, 0, 255, 255]);
    dx.set_shader_constant_buffer(None, ShaderType::Pixel, 13)
        .unwrap();
    assert_eq!(num(), 0);
}

#[test]
fn 終了後と別のdxのバッファを拒む() {
    let _lock = common::lock();
    let old = {
        let dx = common::builder().init().unwrap();
        dx.create_shader_constant_buffer(16).unwrap()
    };
    let dx = common::builder().init().unwrap();
    for result in [
        dx.write_shader_constant_buffer(&old, 0, &1_u32),
        dx.update_shader_constant_buffer(&old),
        dx.set_shader_constant_buffer(Some(&old), ShaderType::Pixel, 0),
    ] {
        assert_eq!(result, Err(Error::HandleOwnerMismatch));
    }
}

#[test]
fn 描画を使わない設定ではエラーにする() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    let disabled = Error::Graphics(GraphicsError::Disabled);
    assert_eq!(
        dx.create_shader_constant_buffer(16).unwrap_err(),
        disabled.clone()
    );
    assert_eq!(
        dx.set_shader_constant_buffer(None, ShaderType::Vertex, 0),
        Err(disabled)
    );
}
