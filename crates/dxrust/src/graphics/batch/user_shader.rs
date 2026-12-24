//! 利用者のシェーダーによる描画。

use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer,
    ID3D11GeometryShader,
    ID3D11InputLayout,
    ID3D11PixelShader,
    ID3D11RenderTargetView,
    ID3D11ShaderResourceView,
    ID3D11VertexShader,
};

use super::{
    super::{
        depth_fog::{STAGE_NUM, TextureAddressMode},
        state::{DrawState, SamplerKey},
        user_shader::CONSTANT_BUFFER_SLOT_NUM,
    },
    Batch,
    Device,
    FeatureLevel,
    Geometry,
    GraphicsError,
    ZBuffer,
    cached,
    create_blend_state,
    create_depth_state,
    create_rasterizer,
    create_sampler,
    scissor_rect,
    viewport,
};

/// 1つのシェーダーに渡す定数バッファ。
pub(in crate::graphics) type ConstantBuffers = [Option<ID3D11Buffer>; CONSTANT_BUFFER_SLOT_NUM];

/// 利用者のシェーダーと、シェーダーに渡すもの。
pub(in crate::graphics) struct ShaderSet<'a> {
    pub(in crate::graphics) vertex: &'a ID3D11VertexShader,
    /// 頂点のデータの並び。渡さないなら`None`。
    pub(in crate::graphics) input_layout: Option<ID3D11InputLayout>,
    pub(in crate::graphics) geometry: Option<&'a ID3D11GeometryShader>,
    pub(in crate::graphics) pixel: &'a ID3D11PixelShader,
    /// 頂点、ジオメトリ、ピクセルシェーダーの順。
    pub(in crate::graphics) constant_buffers: [ConstantBuffers; 3],
    /// どのシェーダーからも読める画像。
    pub(in crate::graphics) textures: [Option<ID3D11ShaderResourceView>; STAGE_NUM],
    pub(in crate::graphics) texture_address: [[TextureAddressMode; 2]; STAGE_NUM],
}

/// 利用者のシェーダーで描く先。
pub(in crate::graphics) struct ShaderOutput {
    /// 番号の順に並ぶ描画先。
    pub(in crate::graphics) target_views: Vec<Option<ID3D11RenderTargetView>>,
    /// `None`なら、Zバッファを使わない。
    pub(in crate::graphics) z_buffer: Option<ZBuffer>,
    pub(in crate::graphics) size: (u32, u32),
}

impl Batch {
    /// 利用者のシェーダーで、`geometry`の頂点を描く。
    ///
    /// `state`のうち、図形の種類と、`base.hlsl`の定数に当たる値は使わない。
    /// 追加された図形より先に描くため、先に`render`を呼ぶ。
    pub(in crate::graphics) fn draw_with_shaders(
        &self,
        device: &Device,
        output: &ShaderOutput,
        state: &DrawState,
        shaders: &ShaderSet<'_>,
        geometry: &Geometry,
    ) -> Result<(), GraphicsError> {
        let area = state.area_in(output.size);
        if area.is_empty() {
            return Ok(());
        }
        let blend_state = cached(device, &self.blend_states, state.blend, |key| {
            create_blend_state(device, key)
        })?;
        let rasterizer_key = (state.rasterizer, geometry.topology);
        let rasterizer = cached(device, &self.rasterizers, rasterizer_key, |key| {
            create_rasterizer(device, key)
        })?;
        let (z_view, z_state) = match (&output.z_buffer, state.depth) {
            (Some(z_buffer), Some(key)) => {
                let state = cached(device, &self.depth_states, key, |key| {
                    create_depth_state(device, key)
                })?;
                (Some(&z_buffer.view), Some(state))
            }
            _ => (None, None),
        };
        let mut samplers = [const { None }; STAGE_NUM];
        for (sampler, address) in samplers.iter_mut().zip(shaders.texture_address) {
            let key = SamplerKey {
                address,
                ..state.sampler
            };
            *sampler = Some(cached(device, &self.samplers, key, |key| {
                create_sampler(device, key)
            })?);
        }

        let [vertex_buffers, geometry_buffers, pixel_buffers] = &shaders.constant_buffers;
        // 機能レベル9のデバイスでは、頂点シェーダーは画像を読めず、ジオメトリシェーダーはない。
        let reads_in_vertex = device.feature_level >= FeatureLevel::Level10_0;
        let context = &device.context;
        // SAFETY: 資源はすべて同じデバイスで作った。配列は、呼び出しの間有効で、どれもDirect3D 11の上限の数を超えない。
        // 入力レイアウトは、頂点シェーダーと、頂点バッファの内容に合わせて作った。シェーダーどうしや、シェーダーと資源の
        // 種類が合わないときは、Direct3D 11が描画を行わないか、結果が決まらないだけで、メモリの安全性は変わらない。
        unsafe {
            context.IASetInputLayout(shaders.input_layout.as_ref());
            context.VSSetShader(shaders.vertex, None);
            context.VSSetConstantBuffers(0, Some(vertex_buffers));
            context.HSSetShader(None, None);
            context.DSSetShader(None, None);
            context.GSSetShader(shaders.geometry, None);
            context.GSSetConstantBuffers(0, Some(geometry_buffers));
            context.PSSetShader(shaders.pixel, None);
            context.PSSetConstantBuffers(0, Some(pixel_buffers));
            // 以前の描画先を画像として使えるように、画像より先に描画先を替える。
            context.OMSetRenderTargets(Some(&output.target_views), z_view);
            context.PSSetShaderResources(0, Some(&shaders.textures));
            context.PSSetSamplers(0, Some(&samplers));
            if reads_in_vertex {
                context.VSSetShaderResources(0, Some(&shaders.textures));
                context.VSSetSamplers(0, Some(&samplers));
                context.GSSetShaderResources(0, Some(&shaders.textures));
                context.GSSetSamplers(0, Some(&samplers));
            }
            context.RSSetState(&rasterizer);
            context.RSSetViewports(Some(&[viewport(output.size)]));
            context.RSSetScissorRects(Some(&[scissor_rect(area)]));
            context.OMSetBlendState(&blend_state, None, u32::MAX);
            context.OMSetDepthStencilState(z_state.as_ref(), 0);
            geometry.draw(context);
            // 画像、描画先、定数バッファの結び付きを残さない。ほかの状態は、次の描画が設定し直す。
            let no_textures = [const { None }; STAGE_NUM];
            context.PSSetShaderResources(0, Some(&no_textures));
            if reads_in_vertex {
                context.VSSetShaderResources(0, Some(&no_textures));
                context.GSSetShaderResources(0, Some(&no_textures));
            }
            context.OMSetRenderTargets(None, None);
            let no_buffers = [const { None }; CONSTANT_BUFFER_SLOT_NUM];
            context.VSSetConstantBuffers(0, Some(&no_buffers));
            context.GSSetConstantBuffers(0, Some(&no_buffers));
            context.PSSetConstantBuffers(0, Some(&no_buffers));
        }
        self.draw_call_count
            .set(self.draw_call_count.get().saturating_add(1));
        Ok(())
    }
}
