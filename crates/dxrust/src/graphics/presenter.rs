//! 描画画面を、拡大または切り抜いて表示先へ転送する処理。

use windows::{
    Win32::Graphics::{
        Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
        Direct3D11::{
            D3D11_BIND_VERTEX_BUFFER,
            D3D11_BOX,
            D3D11_BUFFER_DESC,
            D3D11_COMPARISON_NEVER,
            D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
            D3D11_FLOAT32_MAX,
            D3D11_INPUT_ELEMENT_DESC,
            D3D11_INPUT_PER_VERTEX_DATA,
            D3D11_SAMPLER_DESC,
            D3D11_SUBRESOURCE_DATA,
            D3D11_TEXTURE_ADDRESS_CLAMP,
            D3D11_USAGE_IMMUTABLE,
            D3D11_VIEWPORT,
            ID3D11Buffer,
            ID3D11InputLayout,
            ID3D11PixelShader,
            ID3D11SamplerState,
            ID3D11VertexShader,
        },
        Dxgi::Common::DXGI_FORMAT_R32G32_FLOAT,
    },
    core::s,
};

use super::{
    device::Device,
    screen::Screen,
    shader::{self, Stage},
};
use crate::{
    GraphicsError,
    Rect,
    error::{OsResultExt as _, required},
};

pub(super) const SHADER: &str = include_str!("../../shaders/present.hlsl");

/// 位置(x, y)とテクスチャ座標(u, v)。
type Vertex = [f32; 4];

const VERTICES: [Vertex; 4] = [
    [-1.0, 1.0, 0.0, 0.0],
    [1.0, 1.0, 1.0, 0.0],
    [-1.0, -1.0, 0.0, 1.0],
    [1.0, -1.0, 1.0, 1.0],
];

pub(super) struct Presenter {
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
    vertices: ID3D11Buffer,
    sampler: ID3D11SamplerState,
}

impl Presenter {
    pub(super) fn new(device: &Device) -> Result<Self, GraphicsError> {
        let vertex_code = shader::compile(SHADER, Stage::Vertex, device.feature_level)?;
        let pixel_code = shader::compile(SHADER, Stage::Pixel, device.feature_level)?;
        let elements = [(s!("POSITION"), 0), (s!("TEXCOORD"), 8)].map(|(name, offset)| {
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: name,
                Format: DXGI_FORMAT_R32G32_FLOAT,
                AlignedByteOffset: offset,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                ..Default::default()
            }
        });
        let buffer_desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of_val(&VERTICES) as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            ..Default::default()
        };
        let buffer_data = D3D11_SUBRESOURCE_DATA {
            pSysMem: VERTICES.as_ptr().cast(),
            ..Default::default()
        };
        let sampler_desc = D3D11_SAMPLER_DESC {
            // 原典の既定値と同じく、線形補間で拡大する。
            Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: D3D11_FLOAT32_MAX,
            ..Default::default()
        };

        let device = &device.device;
        let mut vertex_shader = None;
        let mut pixel_shader = None;
        let mut input_layout = None;
        let mut vertices = None;
        let mut sampler = None;
        // SAFETY: 設定の構造体と、それが指すデータは、呼び出しの間有効である。
        // 入力レイアウトは、コンパイルした頂点シェーダーの入力と一致する。
        unsafe {
            device
                .CreateVertexShader(&vertex_code, None, Some(&mut vertex_shader))
                .os("CreateVertexShader")?;
            device
                .CreatePixelShader(&pixel_code, None, Some(&mut pixel_shader))
                .os("CreatePixelShader")?;
            device
                .CreateInputLayout(&elements, &vertex_code, Some(&mut input_layout))
                .os("CreateInputLayout")?;
            device
                .CreateBuffer(&buffer_desc, Some(&buffer_data), Some(&mut vertices))
                .os("CreateBuffer")?;
            device
                .CreateSamplerState(&sampler_desc, Some(&mut sampler))
                .os("CreateSamplerState")?;
        }
        Ok(Self {
            vertex_shader: required(vertex_shader, "CreateVertexShader")?,
            pixel_shader: required(pixel_shader, "CreatePixelShader")?,
            input_layout: required(input_layout, "CreateInputLayout")?,
            vertices: required(vertices, "CreateBuffer")?,
            sampler: required(sampler, "CreateSamplerState")?,
        })
    }

    /// `source`の全体を、`target`の`dest`へ転送する。外側は`background`で塗る。
    ///
    /// 大きさが同じなら画素をそのまま複製し、`target`からはみ出す部分を捨てる。異なる場合は拡大または
    /// 縮小する。このとき`dest`は`target`の内側になければならない。
    ///
    /// 終わると、デバイスコンテキストの状態は既定値に戻る。
    pub(super) fn draw(
        &self,
        device: &Device,
        source: &Screen,
        target: &Screen,
        dest: Rect,
        background: &[f32; 4],
    ) -> Result<(), GraphicsError> {
        let context = &device.context;
        let (target_width, target_height) = target.size();
        let covers_target =
            dest.contains_rect(Rect::new(0, 0, target_width as i32, target_height as i32));
        // SAFETY: 資源はすべて同じデバイスで作った。複製する領域は、両方のテクスチャの内側にある。
        // 頂点バッファの配列は、呼び出しの間有効である。
        unsafe {
            context.ClearState();
            if !covers_target {
                context.ClearRenderTargetView(&target.target_view, background);
            }
            if (dest.width(), dest.height()) == source.size() {
                let region = D3D11_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: dest.width().min(target_width - dest.left as u32),
                    bottom: dest.height().min(target_height - dest.top as u32),
                    back: 1,
                };
                context.CopySubresourceRegion(
                    &target.texture,
                    0,
                    dest.left as u32,
                    dest.top as u32,
                    0,
                    &source.texture,
                    0,
                    Some(&region),
                );
                return Ok(());
            }

            context.IASetInputLayout(&self.input_layout);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.vertices.clone())),
                Some(&(size_of::<Vertex>() as u32)),
                Some(&0),
            );
            context.VSSetShader(&self.vertex_shader, None);
            context.PSSetShader(&self.pixel_shader, None);
            context.PSSetShaderResources(0, Some(std::slice::from_ref(&source.shader_view)));
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: dest.left as f32,
                TopLeftY: dest.top as f32,
                Width: dest.width() as f32,
                Height: dest.height() as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            context.OMSetRenderTargets(Some(&[Some(target.target_view.clone())]), None);
            context.Draw(VERTICES.len() as u32, 0);
            context.ClearState();
        }
        Ok(())
    }
}
