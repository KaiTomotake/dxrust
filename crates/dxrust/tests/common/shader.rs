//! 利用者のシェーダーの試験で使う、HLSLのコンパイルと描画。

#![allow(dead_code, reason = "試験の実行ファイルごとに、使う関数が異なるため")]

use dxrust::{
    Dx,
    Error,
    PixelShader,
    ShaderConstantBuffer,
    ShaderType,
    VertexShader,
    testing::draw_with_user_shader,
    windows::{
        Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_ENABLE_STRICTNESS, D3DCompile},
        core::PCSTR,
    },
};

/// 3つの頂点で画面の全体を覆う三角形を描く、頂点シェーダー。Z値は0.5になる。
pub const FULL_SCREEN: &str = "
float4 main(uint id : SV_VertexID) : SV_Position
{
    return float4(id == 1 ? 3.0 : -1.0, id == 2 ? -3.0 : 1.0, 0.5, 1.0);
}";

/// `main`を`profile`向けにコンパイルする。
#[track_caller]
pub fn compile(source: &str, profile: &str) -> Vec<u8> {
    let profile = format!("{profile}\0");
    let (mut code, mut messages) = (None, None);
    // SAFETY: ソースは長さとともに渡し、名前は終端付きである。出力先は書き込み可能である。
    // ブロブの内容は、ブロブが生きている間に複製する。
    unsafe {
        let result = D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(c"main".as_ptr().cast()),
            PCSTR(profile.as_ptr()),
            D3DCOMPILE_ENABLE_STRICTNESS,
            0,
            &mut code,
            Some(&mut messages),
        );
        let bytes = |blob: dxrust::windows::Win32::Graphics::Direct3D::ID3DBlob| {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
                .to_vec()
        };
        if let Err(error) = result {
            let messages = messages.map(bytes).unwrap_or_default();
            panic!("{error}: {}", String::from_utf8_lossy(&messages));
        }
        bytes(code.unwrap())
    }
}

#[track_caller]
pub fn vertex_shader(dx: &Dx, source: &str) -> VertexShader {
    dx.load_vertex_shader_from_mem(&compile(source, "vs_4_0"))
        .unwrap()
}

#[track_caller]
pub fn pixel_shader(dx: &Dx, source: &str) -> PixelShader {
    dx.load_pixel_shader_from_mem(&compile(source, "ps_4_0"))
        .unwrap()
}

/// 画面の全体を覆う頂点シェーダーと、`source`のピクセルシェーダーを使うように設定する。
#[track_caller]
pub fn use_pixel_shader(dx: &Dx, source: &str) {
    dx.set_use_vertex_shader(Some(&vertex_shader(dx, FULL_SCREEN)))
        .unwrap();
    dx.set_use_pixel_shader(Some(&pixel_shader(dx, source)))
        .unwrap();
}

/// 三角形を1つ描く。
pub fn try_draw(dx: &Dx) -> Result<(), Error> {
    draw_with_user_shader(dx, 3, false)
}

#[track_caller]
pub fn draw(dx: &Dx) {
    try_draw(dx).unwrap();
}

/// 4つの値が入った定数バッファを作り、設定する。
#[track_caller]
pub fn set_constant(
    dx: &Dx,
    shader_type: ShaderType,
    slot: usize,
    value: [f32; 4],
) -> ShaderConstantBuffer {
    let buffer = dx.create_shader_constant_buffer(16).unwrap();
    dx.write_shader_constant_buffer(&buffer, 0, &value).unwrap();
    dx.update_shader_constant_buffer(&buffer).unwrap();
    dx.set_shader_constant_buffer(Some(&buffer), shader_type, slot)
        .unwrap();
    buffer
}
