//! 同じ状態で描く三角形をまとめて、GPUに渡す処理。

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    hash::Hash,
};

use dxrust_core::ColorU8;
use windows::{
    Win32::Graphics::{
        Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
        Direct3D11::{
            D3D11_BIND_CONSTANT_BUFFER,
            D3D11_BIND_FLAG,
            D3D11_BIND_VERTEX_BUFFER,
            D3D11_BLEND_DESC,
            D3D11_BUFFER_DESC,
            D3D11_COMPARISON_NEVER,
            D3D11_CPU_ACCESS_WRITE,
            D3D11_CULL_NONE,
            D3D11_FILL_SOLID,
            D3D11_FILTER_ANISOTROPIC,
            D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            D3D11_FILTER_MIN_MAG_MIP_POINT,
            D3D11_FLOAT32_MAX,
            D3D11_INPUT_ELEMENT_DESC,
            D3D11_INPUT_PER_VERTEX_DATA,
            D3D11_MAP_WRITE_DISCARD,
            D3D11_MAP_WRITE_NO_OVERWRITE,
            D3D11_MAPPED_SUBRESOURCE,
            D3D11_RASTERIZER_DESC,
            D3D11_SAMPLER_DESC,
            D3D11_TEXTURE_ADDRESS_CLAMP,
            D3D11_USAGE_DEFAULT,
            D3D11_USAGE_DYNAMIC,
            D3D11_VIEWPORT,
            ID3D11BlendState,
            ID3D11Buffer,
            ID3D11InputLayout,
            ID3D11PixelShader,
            ID3D11RasterizerState,
            ID3D11SamplerState,
            ID3D11ShaderResourceView,
            ID3D11VertexShader,
        },
        Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32G32_FLOAT},
    },
    core::s,
};

use super::{
    device::{Device, FeatureLevel},
    screen::Screen,
    shader::{self, Stage},
    state::{BlendKey, DrawMode, DrawState, SamplerKey},
};
use crate::{
    GraphicsError,
    Rect,
    error::{OsResultExt as _, required},
};

pub(super) const SHADER: &str = include_str!("../../shaders/base.hlsl");

/// 1回にまとめる頂点の数の上限。四角形で2048個に当たる。
const VERTEX_NUM: usize = 2048 * 6;

/// `base.hlsl`の`Vertex`と同じ並びの頂点。
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub(crate) struct Vertex {
    /// 画面の座標。画素の左上の角が整数になる。
    position: [f32; 2],
    /// 画像の左上を(0, 0)、右下を(1, 1)とする座標。
    uv: [f32; 2],
    /// 赤、緑、青、アルファの順。
    diffuse: [u8; 4],
}

impl Vertex {
    pub(crate) fn new(position: [f32; 2], uv: [f32; 2], diffuse: ColorU8) -> Self {
        let ColorU8 { b, g, r, a } = diffuse;
        Self {
            position,
            uv,
            diffuse: [r, g, b, a],
        }
    }
}

/// `base.hlsl`の`Constants`と同じ並びの値。
type Constants = [[f32; 4]; 7];

fn constants(state: &DrawState, (width, height): (u32, u32)) -> Constants {
    let flag = |value: bool| f32::from(u8::from(value));
    let [red, green, blue] = state
        .add_color
        .map(|value| (f64::from(value) / 255.0) as f32);
    let ([less, equal, greater], alpha_ref) = state.alpha_test;
    let shader = state.shader;
    let [transform_x, transform_y, transform_origin] =
        state.transform_2d.map(|[x, y, w]| [x, y, w, 0.0]);
    [
        [
            2.0 / width as f32,
            -2.0 / height as f32,
            flag(shader.premul_alpha),
            0.0,
        ],
        [red, green, blue, if shader.x4 { 4.0 } else { 1.0 }],
        [
            flag(less),
            flag(equal),
            flag(greater),
            f32::from(alpha_ref) / 255.0,
        ],
        [
            flag(state.ignore_graph_color),
            flag(shader.inverse),
            flag(state.ignore_graph_alpha),
            flag(shader.mul),
        ],
        transform_x,
        transform_y,
        transform_origin,
    ]
}

/// まだGPUに渡していない三角形。
#[derive(Default)]
struct Pending {
    /// 描画の状態と画像。`vertices`が空なら`None`。
    state: Option<(DrawState, ID3D11ShaderResourceView)>,
    /// 三角形ごとに3つずつ並ぶ。長さは`VERTEX_NUM`以下。
    vertices: Vec<Vertex>,
}

/// 三角形をまとめて描くための資源。
pub(super) struct Batch {
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
    rasterizer: ID3D11RasterizerState,
    constants: ID3D11Buffer,
    /// `VERTEX_NUM`個の頂点が入る。
    vertices: ID3D11Buffer,
    /// `vertices`のうち、最後に捨ててから書き込んだ頂点の数。
    used_vertices: Cell<usize>,
    blend_states: RefCell<HashMap<BlendKey, ID3D11BlendState>>,
    samplers: RefCell<HashMap<SamplerKey, ID3D11SamplerState>>,
    pending: RefCell<Pending>,
    draw_call_count: Cell<u32>,
}

impl Batch {
    pub(super) fn new(device: &Device) -> Result<Self, GraphicsError> {
        let vertex_code = shader::compile(SHADER, Stage::Vertex, device.feature_level)?;
        let pixel_code = shader::compile(SHADER, Stage::Pixel, device.feature_level)?;
        let elements = [
            (
                s!("POSITION"),
                DXGI_FORMAT_R32G32_FLOAT,
                std::mem::offset_of!(Vertex, position),
            ),
            (
                s!("TEXCOORD"),
                DXGI_FORMAT_R32G32_FLOAT,
                std::mem::offset_of!(Vertex, uv),
            ),
            (
                s!("COLOR"),
                DXGI_FORMAT_R8G8B8A8_UNORM,
                std::mem::offset_of!(Vertex, diffuse),
            ),
        ]
        .map(|(name, format, offset)| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            Format: format,
            AlignedByteOffset: offset as u32,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            ..Default::default()
        });
        let rasterizer_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ScissorEnable: true.into(),
            ..Default::default()
        };

        let mut vertex_shader = None;
        let mut pixel_shader = None;
        let mut input_layout = None;
        let mut rasterizer = None;
        // SAFETY: 設定の構造体と、それが指すデータは、呼び出しの間有効である。
        // 入力レイアウトは、コンパイルした頂点シェーダーの入力と一致する。
        unsafe {
            let device = &device.device;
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
                .CreateRasterizerState(&rasterizer_desc, Some(&mut rasterizer))
                .os("CreateRasterizerState")?;
        }
        Ok(Self {
            vertex_shader: required(vertex_shader, "CreateVertexShader")?,
            pixel_shader: required(pixel_shader, "CreatePixelShader")?,
            input_layout: required(input_layout, "CreateInputLayout")?,
            rasterizer: required(rasterizer, "CreateRasterizerState")?,
            constants: create_buffer(
                device,
                size_of::<Constants>(),
                D3D11_BIND_CONSTANT_BUFFER,
                false,
            )?,
            vertices: create_buffer(
                device,
                size_of::<Vertex>() * VERTEX_NUM,
                D3D11_BIND_VERTEX_BUFFER,
                true,
            )?,
            // 最初の書き込みで、以前の内容を捨てさせる。
            used_vertices: Cell::new(VERTEX_NUM),
            blend_states: RefCell::default(),
            samplers: RefCell::default(),
            pending: RefCell::default(),
            draw_call_count: Cell::new(0),
        })
    }

    /// 三角形を追加する。状態か画像が直前と違うか、上限に達したら、先にある分を`screen`に描く。
    ///
    /// `vertices`には、三角形ごとに3つずつ並べる。
    pub(super) fn push(
        &self,
        device: &Device,
        screen: &Screen,
        state: &DrawState,
        texture: &ID3D11ShaderResourceView,
        vertices: &[Vertex],
    ) -> Result<(), GraphicsError> {
        debug_assert!(vertices.len().is_multiple_of(3));
        if state.area.is_some_and(Rect::is_empty) {
            return Ok(());
        }
        for vertices in vertices.chunks(VERTEX_NUM) {
            let mut pending = self.pending.borrow_mut();
            let same_state = pending
                .state
                .as_ref()
                .is_some_and(|(last, last_texture)| last == state && last_texture == texture);
            if !same_state || pending.vertices.len() + vertices.len() > VERTEX_NUM {
                self.flush(&mut pending, device, screen)?;
                pending.state = Some((*state, texture.clone()));
            }
            pending.vertices.extend_from_slice(vertices);
        }
        Ok(())
    }

    /// 追加された三角形を、`screen`に描く。失敗しても、追加された三角形は残らない。
    pub(super) fn render(&self, device: &Device, screen: &Screen) -> Result<(), GraphicsError> {
        self.flush(&mut self.pending.borrow_mut(), device, screen)
    }

    /// 追加された三角形を、描かずに捨てる。
    pub(super) fn discard(&self) {
        self.pending.take();
    }

    /// GPUに描画を命令した回数を返し、0に戻す。
    pub(super) fn take_draw_call_count(&self) -> u32 {
        self.draw_call_count.take()
    }

    fn flush(
        &self,
        pending: &mut Pending,
        device: &Device,
        screen: &Screen,
    ) -> Result<(), GraphicsError> {
        let Some((state, texture)) = pending.state.take() else {
            return Ok(());
        };
        let result = self.draw(device, screen, &state, texture, &pending.vertices);
        pending.vertices.clear();
        result
    }

    fn draw(
        &self,
        device: &Device,
        screen: &Screen,
        state: &DrawState,
        texture: ID3D11ShaderResourceView,
        vertices: &[Vertex],
    ) -> Result<(), GraphicsError> {
        let blend_state = cached(&self.blend_states, state.blend, |key| {
            create_blend_state(device, key)
        })?;
        let sampler = cached(&self.samplers, state.sampler, |key| {
            create_sampler(device, key)
        })?;
        let start = self.write_vertices(device, vertices)?;

        let (width, height) = screen.size();
        let constants = constants(state, (width, height));
        let area = state
            .area
            .unwrap_or(Rect::new(0, 0, width as i32, height as i32));
        let scissor = windows::Win32::Foundation::RECT {
            left: area.left,
            top: area.top,
            right: area.right,
            bottom: area.bottom,
        };
        let context = &device.context;
        // SAFETY: 資源はすべて同じデバイスで作った。配列と`constants`は、呼び出しの間有効である。
        // `constants`は、定数バッファと同じ大きさである。描く頂点は、`write_vertices`が書き込んだ。
        unsafe {
            context.UpdateSubresource(&self.constants, 0, None, constants.as_ptr().cast(), 0, 0);
            context.IASetInputLayout(&self.input_layout);
            context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.IASetVertexBuffers(
                0,
                1,
                Some(&Some(self.vertices.clone())),
                Some(&(size_of::<Vertex>() as u32)),
                Some(&0),
            );
            context.VSSetShader(&self.vertex_shader, None);
            context.VSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            context.PSSetShader(&self.pixel_shader, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            // 使わない段のシェーダーを、残っていれば外す。
            context.HSSetShader(None, None);
            context.DSSetShader(None, None);
            context.GSSetShader(None, None);
            // 以前の描画先を画像として使えるように、画像より先に描画先を替える。
            context.OMSetRenderTargets(Some(&[Some(screen.target_view.clone())]), None);
            context.PSSetShaderResources(0, Some(&[Some(texture)]));
            context.PSSetSamplers(0, Some(&[Some(sampler)]));
            context.RSSetState(&self.rasterizer);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            context.RSSetScissorRects(Some(&[scissor]));
            context.OMSetBlendState(&blend_state, None, u32::MAX);
            context.OMSetDepthStencilState(None, 0);
            context.Draw(vertices.len() as u32, start as u32);
            // 画像を描画先にする処理のために、画像の結び付きを残さない。
            context.PSSetShaderResources(0, Some(&[None]));
        }
        self.draw_call_count
            .set(self.draw_call_count.get().saturating_add(1));
        Ok(())
    }

    /// 頂点をバッファに書き込み、最初の位置を返す。
    fn write_vertices(&self, device: &Device, vertices: &[Vertex]) -> Result<usize, GraphicsError> {
        assert!(vertices.len() <= VERTEX_NUM);
        // GPUが使っているかもしれない部分を避けて書き込む。空きがなければ、新しい領域を使う。
        let used = self.used_vertices.get();
        let (start, map_type) = if used + vertices.len() <= VERTEX_NUM {
            (used, D3D11_MAP_WRITE_NO_OVERWRITE)
        } else {
            (0, D3D11_MAP_WRITE_DISCARD)
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: バッファは書き込める設定で、`VERTEX_NUM`個の頂点が入り、書き込む範囲はその中に収まる。
        // `NO_OVERWRITE`では、以前に書き込んだ範囲に触れない。
        unsafe {
            device
                .context
                .Map(&self.vertices, 0, map_type, 0, Some(&mut mapped))
                .os("Map")?;
            std::ptr::copy_nonoverlapping(
                vertices.as_ptr(),
                mapped.pData.cast::<Vertex>().add(start),
                vertices.len(),
            );
            device.context.Unmap(&self.vertices, 0);
        }
        self.used_vertices.set(start + vertices.len());
        Ok(start)
    }
}

/// `cache`から値を返す。なければ`create`で作り、`cache`に残す。
fn cached<K: Copy + Eq + Hash, V: Clone>(
    cache: &RefCell<HashMap<K, V>>,
    key: K,
    create: impl FnOnce(K) -> Result<V, GraphicsError>,
) -> Result<V, GraphicsError> {
    let mut cache = cache.borrow_mut();
    if let Some(value) = cache.get(&key) {
        return Ok(value.clone());
    }
    let value = create(key)?;
    cache.insert(key, value.clone());
    Ok(value)
}

/// バッファを作る。`dynamic`なら、CPUから`Map`で書き込めるようにする。
fn create_buffer(
    device: &Device,
    bytes: usize,
    bind: D3D11_BIND_FLAG,
    dynamic: bool,
) -> Result<ID3D11Buffer, GraphicsError> {
    let (usage, access) = if dynamic {
        (D3D11_USAGE_DYNAMIC, D3D11_CPU_ACCESS_WRITE.0 as u32)
    } else {
        (D3D11_USAGE_DEFAULT, 0)
    };
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes as u32,
        Usage: usage,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: access,
        ..Default::default()
    };
    let mut buffer = None;
    // SAFETY: `desc`は有効で、`buffer`は書き込み可能である。
    unsafe { device.device.CreateBuffer(&desc, None, Some(&mut buffer)) }.os("CreateBuffer")?;
    Ok(required(buffer, "CreateBuffer")?)
}

fn create_blend_state(device: &Device, key: BlendKey) -> Result<ID3D11BlendState, GraphicsError> {
    let mut desc = D3D11_BLEND_DESC::default();
    // `IndependentBlendEnable`が偽なら、最初の要素だけが使われる。
    desc.RenderTarget[0] = key.blend.to_d3d11(key.write_alpha);
    let mut state = None;
    // SAFETY: `desc`は有効で、`state`は書き込み可能である。
    unsafe { device.device.CreateBlendState(&desc, Some(&mut state)) }.os("CreateBlendState")?;
    Ok(required(state, "CreateBlendState")?)
}

fn create_sampler(device: &Device, key: SamplerKey) -> Result<ID3D11SamplerState, GraphicsError> {
    let max_anisotropy = u32::from(key.max_anisotropy);
    let desc = D3D11_SAMPLER_DESC {
        Filter: match key.draw_mode {
            DrawMode::Nearest => D3D11_FILTER_MIN_MAG_MIP_POINT,
            DrawMode::Bilinear => D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            DrawMode::Anisotropic => D3D11_FILTER_ANISOTROPIC,
        },
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        // 機能レベル9.1の上限は2である。
        MaxAnisotropy: match device.feature_level {
            FeatureLevel::Level9_1 => max_anisotropy.min(2),
            _ => max_anisotropy,
        },
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        MaxLOD: D3D11_FLOAT32_MAX,
        ..Default::default()
    };
    let mut sampler = None;
    // SAFETY: `desc`は有効で、`sampler`は書き込み可能である。
    unsafe { device.device.CreateSamplerState(&desc, Some(&mut sampler)) }
        .os("CreateSamplerState")?;
    Ok(required(sampler, "CreateSamplerState")?)
}
