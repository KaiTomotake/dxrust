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
            D3D11_FILTER_MIN_MAG_MIP_POINT,
            D3D11_FLOAT32_MAX,
            D3D11_INPUT_ELEMENT_DESC,
            D3D11_INPUT_PER_VERTEX_DATA,
            D3D11_SAMPLER_DESC,
            D3D11_TEXTURE_ADDRESS_CLAMP,
            D3D11_USAGE_DEFAULT,
            D3D11_VIEWPORT,
            ID3D11Buffer,
            ID3D11InputLayout,
            ID3D11PixelShader,
            ID3D11SamplerState,
            ID3D11VertexShader,
        },
        Dxgi::Common::{DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT},
    },
    core::s,
};

use super::{
    FullScreenScalingMode,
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

/// 位置(x, y)、テクスチャ座標(u, v)、テクスチャ座標の範囲(左、上、右、下)。
type Vertex = [f32; 8];

/// `source`の大きさのテクスチャの`area`を、ビューポートの全体に広げる頂点を返す。
///
/// 範囲は、端の画素の中心までとする。補間するときに、`area`の外の画素が混ざらないようにするためである。
fn vertices(source: (u32, u32), area: Rect) -> [Vertex; 4] {
    let (width, height) = (source.0 as f32, source.1 as f32);
    let [left, top, right, bottom] =
        [area.left, area.top, area.right, area.bottom].map(|value| value as f32);
    let bounds = [
        (left + 0.5) / width,
        (top + 0.5) / height,
        (right - 0.5) / width,
        (bottom - 0.5) / height,
    ];
    [
        (-1.0, 1.0, left, top),
        (1.0, 1.0, right, top),
        (-1.0, -1.0, left, bottom),
        (1.0, -1.0, right, bottom),
    ]
    .map(|(x, y, u, v)| {
        let [min_u, min_v, max_u, max_v] = bounds;
        [x, y, u / width, v / height, min_u, min_v, max_u, max_v]
    })
}

pub(super) struct Presenter {
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
    vertices: ID3D11Buffer,
    linear_sampler: ID3D11SamplerState,
    point_sampler: ID3D11SamplerState,
}

impl Presenter {
    pub(super) fn new(device: &Device) -> Result<Self, GraphicsError> {
        let vertex_code = shader::compile(SHADER, Stage::Vertex, device.feature_level)?;
        let pixel_code = shader::compile(SHADER, Stage::Pixel, device.feature_level)?;
        let elements = [
            (s!("POSITION"), 0, DXGI_FORMAT_R32G32_FLOAT, 0),
            (s!("TEXCOORD"), 0, DXGI_FORMAT_R32G32_FLOAT, 8),
            (s!("TEXCOORD"), 1, DXGI_FORMAT_R32G32B32A32_FLOAT, 16),
        ]
        .map(|(name, index, format, offset)| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            SemanticIndex: index,
            Format: format,
            AlignedByteOffset: offset,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            ..Default::default()
        });
        let buffer_desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<[Vertex; 4]>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            ..Default::default()
        };
        let sampler_desc = |filter| D3D11_SAMPLER_DESC {
            Filter: filter,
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
        let mut linear_sampler = None;
        let mut point_sampler = None;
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
                .CreateBuffer(&buffer_desc, None, Some(&mut vertices))
                .os("CreateBuffer")?;
            device
                .CreateSamplerState(
                    &sampler_desc(D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT),
                    Some(&mut linear_sampler),
                )
                .os("CreateSamplerState")?;
            device
                .CreateSamplerState(
                    &sampler_desc(D3D11_FILTER_MIN_MAG_MIP_POINT),
                    Some(&mut point_sampler),
                )
                .os("CreateSamplerState")?;
        }
        Ok(Self {
            vertex_shader: required(vertex_shader, "CreateVertexShader")?,
            pixel_shader: required(pixel_shader, "CreatePixelShader")?,
            input_layout: required(input_layout, "CreateInputLayout")?,
            vertices: required(vertices, "CreateBuffer")?,
            linear_sampler: required(linear_sampler, "CreateSamplerState")?,
            point_sampler: required(point_sampler, "CreateSamplerState")?,
        })
    }

    /// `source`の`area`を、`target`の`dest`へ転送する。外側は`background`で塗る。
    ///
    /// 大きさが同じなら画素をそのまま複製し、異なる場合は`scaling`の方法で拡大または縮小する。
    /// `target`からはみ出す部分は捨てる。
    ///
    /// `area`は空でなく、`source`の内側になければならない。
    /// 大きさが同じなら、`dest`の左上は`target`の内側になければならない。
    ///
    /// 終わると、デバイスコンテキストの状態は既定値に戻る。
    pub(super) fn draw(
        &self,
        device: &Device,
        (source, area): (&Screen, Rect),
        (target, dest): (&Screen, Rect),
        scaling: FullScreenScalingMode,
        background: &[f32; 4],
    ) -> Result<(), GraphicsError> {
        let context = &device.context;
        let (target_width, target_height) = target.size();
        let covers_target =
            dest.contains_rect(Rect::new(0, 0, target_width as i32, target_height as i32));
        let vertices = vertices(source.size(), area);
        let sampler = match scaling {
            FullScreenScalingMode::Bilinear => &self.linear_sampler,
            FullScreenScalingMode::Nearest => &self.point_sampler,
        };
        // SAFETY: 資源はすべて同じデバイスで作った。複製する領域は、両方のテクスチャの内側にある。
        // `vertices`は頂点バッファと同じ大きさで、頂点バッファの配列とともに、呼び出しの間有効である。
        unsafe {
            context.ClearState();
            if !covers_target {
                context.ClearRenderTargetView(&target.target_view, background);
            }
            if (dest.width(), dest.height()) == (area.width(), area.height()) {
                let region = D3D11_BOX {
                    left: area.left as u32,
                    top: area.top as u32,
                    front: 0,
                    right: area.left as u32 + dest.width().min(target_width - dest.left as u32),
                    bottom: area.top as u32 + dest.height().min(target_height - dest.top as u32),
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

            context.UpdateSubresource(&self.vertices, 0, None, vertices.as_ptr().cast(), 0, 0);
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
            context.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: dest.left as f32,
                TopLeftY: dest.top as f32,
                Width: dest.width() as f32,
                Height: dest.height() as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            context.OMSetRenderTargets(Some(&[Some(target.target_view.clone())]), None);
            context.Draw(vertices.len() as u32, 0);
            context.ClearState();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 表示する範囲を全体に広げる() {
        // 8×4のうち、(2, 1)から4×2の範囲。端の画素の中心は、x=2.5と5.5、y=1.5と2.5。
        let bounds = [2.5 / 8.0, 1.5 / 4.0, 5.5 / 8.0, 2.5 / 4.0];
        let expected = [
            [-1.0, 1.0, 0.25, 0.25],
            [1.0, 1.0, 0.75, 0.25],
            [-1.0, -1.0, 0.25, 0.75],
            [1.0, -1.0, 0.75, 0.75],
        ];
        for (vertex, expected) in vertices((8, 4), Rect::new(2, 1, 6, 3)).iter().zip(expected) {
            assert_eq!(vertex[..4], expected);
            assert_eq!(vertex[4..], bounds);
        }
    }
}
