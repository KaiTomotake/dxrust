//! GPUのバッファから読む頂点と、頂点バッファの図形を描く命令。

use windows::Win32::Graphics::{
    Direct3D::D3D_PRIMITIVE_TOPOLOGY,
    Direct3D11::{
        ID3D11Buffer,
        ID3D11DeviceContext1,
        ID3D11RenderTargetView,
        ID3D11ShaderResourceView,
    },
    Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_UNKNOWN},
};

use super::{Batch, BoneRows, Destination, MaterialMaps, Output, SkinVertex, Source, Topology};
use crate::GraphicsError;

/// 描く頂点の並び。
pub(crate) struct Geometry {
    /// 頂点バッファと、1つの頂点のバイト数。`None`なら、頂点シェーダーに頂点のデータを渡さない。
    pub(in crate::graphics) vertices: Option<(ID3D11Buffer, u32)>,
    /// 頂点に影響するボーンの、`SkinVertex`の頂点バッファ。
    pub(in crate::graphics) skin: Option<ID3D11Buffer>,
    /// 索引バッファと、番号の形式。`None`なら、頂点を順に使う。
    pub(in crate::graphics) indices: Option<(ID3D11Buffer, DXGI_FORMAT)>,
    pub(in crate::graphics) primitive_topology: D3D_PRIMITIVE_TOPOLOGY,
    /// 図形の種類。
    pub(in crate::graphics) topology: Topology,
    /// 描く頂点の数。索引バッファがあれば、使う番号の数。
    pub(in crate::graphics) num: u32,
    /// 使う最初の頂点。索引バッファがあれば、使う最初の番号の位置。
    pub(in crate::graphics) start: u32,
    /// 番号に足す値。索引バッファがなければ使わない。
    pub(in crate::graphics) base_vertex: i32,
}

impl Geometry {
    /// 頂点のデータを渡さずに、`num`個の頂点を描く並び。
    #[cfg(feature = "testing")]
    pub(crate) fn without_vertices(topology: Topology, num: u32) -> Self {
        Self {
            vertices: None,
            skin: None,
            indices: None,
            primitive_topology: topology.to_d3d11(),
            topology,
            num,
            start: 0,
            base_vertex: 0,
        }
    }

    /// 並びを設定して描く。描いた後に、バッファの結び付きを外す。
    ///
    /// # Safety
    ///
    /// - バッファは、`context`と同じデバイスで、それぞれの用途のために作ったものでなければならない。
    /// - 頂点のデータを読むシェーダーと、対応する入力レイアウトなど、ほかの状態を先に設定する。
    pub(super) unsafe fn draw(&self, context: &ID3D11DeviceContext1) {
        // SAFETY: 配列は、呼び出しの間有効である。バッファの条件は、呼び出し側が守る。バッファの範囲の外の読み取りは、
        // Direct3D 11の仕様で0になる。
        unsafe {
            context.IASetPrimitiveTopology(self.primitive_topology);
            if let Some((buffer, stride)) = &self.vertices {
                let buffer = Some(buffer.clone());
                context.IASetVertexBuffers(0, 1, Some(&buffer), Some(stride), Some(&0));
            }
            if let Some(buffer) = &self.skin {
                let (buffer, stride) = (Some(buffer.clone()), size_of::<SkinVertex>() as u32);
                context.IASetVertexBuffers(1, 1, Some(&buffer), Some(&stride), Some(&0));
            }
            if let Some((buffer, format)) = &self.indices {
                context.IASetIndexBuffer(buffer, *format, 0);
                context.DrawIndexed(self.num, self.start, self.base_vertex);
                context.IASetIndexBuffer(None, DXGI_FORMAT_UNKNOWN, 0);
            } else {
                context.Draw(self.num, self.start);
            }
            if self.vertices.is_some() {
                context.IASetVertexBuffers(0, 1, Some(&None), Some(&0), Some(&0));
            }
            if self.skin.is_some() {
                context.IASetVertexBuffers(1, 1, Some(&None), Some(&0), Some(&0));
            }
        }
    }
}

/// `base.hlsl`の`VertexBuffer`と同じ並びの値。
///
/// - 0から3: 頂点の座標のX、Y、Z、1に順に掛けて足し、ビュー座標と、ワールド座標のY座標にする行列
/// - 4から6: 法線のX、Y、Zに順に掛けて足し、ビュー座標での向きにする行列。4の最後は、輪郭線の太さ
/// - 7、8: 頂点の色に掛ける値と、その後に足す値。マテリアルの色を使うかも、この値で選ぶ
/// - 9、10: 頂点の鏡面反射光の色に掛ける値と、その後に足す値
pub(in crate::graphics) type BufferConstants = [[f32; 4]; 11];

/// 頂点バッファの図形の描き方。
pub(in crate::graphics) struct BufferDraw<'a> {
    /// 頂点は、`Vertex::append_to`の並びにする。
    pub(in crate::graphics) geometry: &'a Geometry,
    pub(in crate::graphics) constants: &'a BufferConstants,
    /// `geometry.skin`のボーンの行列。スキニングをしないなら`None`。
    pub(in crate::graphics) bones: Option<&'a [BoneRows]>,
    /// 材質の2枚目以降の画像と、`geometry`と同じ順に並ぶ`MapVertex`の頂点バッファ。
    pub(in crate::graphics) maps: Option<(&'a MaterialMaps, &'a ID3D11Buffer)>,
    /// 2つ目の描画先。1つ目と一緒に使えるものでなければならない。
    pub(in crate::graphics) second_target: Option<&'a ID3D11RenderTargetView>,
}

impl Batch {
    /// 頂点バッファの図形を、すぐに描く。`state`は、3D描画の状態。
    ///
    /// 追加された図形があれば、先に描く。
    pub(in crate::graphics) fn draw_buffer(
        &self,
        destination: &Destination<'_>,
        state: &super::DrawState,
        texture: &ID3D11ShaderResourceView,
        draw: &BufferDraw<'_>,
    ) -> Result<(), GraphicsError> {
        self.render(destination)?;
        if state.area_in(destination.screen.size()).is_empty() {
            return Ok(());
        }
        let z_buffer = state.depth.and_then(|_| (destination.z_buffer)());
        let size = destination.screen.size();
        (destination.with_mask)(&|| state.area_in(size), &|target_view| {
            let output = Output {
                target_view: Some(target_view),
                second_target_view: draw.second_target,
                z_buffer: z_buffer.as_ref(),
                size,
            };
            self.draw(
                destination.device,
                &output,
                state,
                texture.clone(),
                None,
                Source::Buffer(draw),
            )
        })?;
        self.draw_call_count
            .set(self.draw_call_count.get().saturating_add(1));
        Ok(())
    }
}
