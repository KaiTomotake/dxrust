//! マスクを使った描画。
//!
//! 描画先の内容を作業用のテクスチャに複製し、そこに描いてから、マスクに従って描画先に書き戻す。
//! どのシェーダーで描くものにも、同じように働く。

use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE,
        D3D11_BOX,
        D3D11_SUBRESOURCE_DATA,
        D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT,
        ID3D11RenderTargetView,
        ID3D11ShaderResourceView,
        ID3D11Texture2D,
    },
    Dxgi::Common::{DXGI_FORMAT_R8_UNORM, DXGI_SAMPLE_DESC},
};

use super::{
    super::{
        Graphics,
        batch::{Blit, Effect},
        blend::BlendMode,
        device::{Device, FeatureLevel},
        screen::Screen,
        shader::{EffectFile, EffectShader},
        state::DrawMode,
    },
    Mask,
    MaskChannel,
    MaskState,
};
use crate::{
    GraphicsError,
    Rect,
    error::{OsResultExt as _, required},
};

/// マスク画面を使うシェーダー。
const SCREEN_SHADER: EffectShader = shader("MASK_SCREEN");
/// 画像を使うシェーダー。
const GRAPH_SHADER: EffectShader = shader("MASK_GRAPH");

/// マスクのすべてのシェーダー。
#[cfg_attr(
    not(feature = "testing"),
    expect(dead_code, reason = "試験だけで使うため")
)]
pub(in crate::graphics) const SHADERS: [EffectShader; 2] = [SCREEN_SHADER, GRAPH_SHADER];

const fn shader(define: &'static str) -> EffectShader {
    EffectShader {
        file: EffectFile::Mask,
        define,
        premul_alpha: false,
        min_feature_level: FeatureLevel::Level9_1,
    }
}

/// マスク画面の値を、シェーダーで読むためのテクスチャ。
pub(super) struct MaskTexture {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    /// マスク画面の値が変わった後、まだ反映していない範囲。
    dirty: Option<Rect>,
}

impl MaskTexture {
    fn new(device: &Device, mask: &Mask) -> Result<Self, GraphicsError> {
        let (width, height) = mask.size();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: mask.data().as_ptr().cast(),
            SysMemPitch: width,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        let mut view = None;
        // SAFETY: `data`は、1画素が1バイトで、`desc`の大きさの分のデータを指し、呼び出しの間有効である。
        // ビューは、同じデバイスで作り、シェーダーから参照できる設定にしたテクスチャに作る。
        let texture = unsafe {
            device
                .device
                .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
                .os("CreateTexture2D")?;
            let texture = required(texture, "CreateTexture2D")?;
            device
                .device
                .CreateShaderResourceView(&texture, None, Some(&mut view))
                .os("CreateShaderResourceView")?;
            texture
        };
        Ok(Self {
            texture,
            view: required(view, "CreateShaderResourceView")?,
            dirty: None,
        })
    }

    /// `rect`の値が変わったことを記録する。
    pub(super) fn mark(&mut self, rect: Rect) {
        self.dirty = Some(self.dirty.map_or(rect, |dirty| Rect {
            left: dirty.left.min(rect.left),
            top: dirty.top.min(rect.top),
            right: dirty.right.max(rect.right),
            bottom: dirty.bottom.max(rect.bottom),
        }));
    }

    /// 変わった範囲の値を、`mask`から反映する。`mask`は、テクスチャと同じ大きさでなければならない。
    fn update(&mut self, device: &Device, mask: &Mask) {
        let Some(dirty) = self.dirty.take() else {
            return;
        };
        let region = D3D11_BOX {
            left: dirty.left as u32,
            top: dirty.top as u32,
            front: 0,
            right: dirty.right as u32,
            bottom: dirty.bottom as u32,
            back: 1,
        };
        let (width, _) = mask.size();
        let data = &mask.data()[dirty.top as usize * width as usize + dirty.left as usize..];
        // SAFETY: テクスチャは同じデバイスで作った。`region`は、マスク画面に書き込んだ範囲を合わせたもので、
        // テクスチャの内側にある。`data`は、`region`の左上から`mask`の最後までの値で、`width`バイトごとに次の行の値がある。
        unsafe {
            device.context.UpdateSubresource(
                &self.texture,
                0,
                Some(&region),
                data.as_ptr().cast(),
                width,
                0,
            );
        }
    }
}

/// 描くときの作業用のテクスチャ。
pub(super) struct MaskWorks {
    /// 描画先の内容に、図形を描いたもの。
    result: Screen,
    /// 描く前の描画先の内容。マルチサンプルは使わない。
    before: Screen,
}

impl MaskWorks {
    fn new(device: &Device, screen: &Screen) -> Result<Self, GraphicsError> {
        Ok(Self {
            result: screen.new_work(device, true)?,
            before: screen.new_work(device, false)?,
        })
    }
}

/// マスクとして使う画像。
struct MaskImage<'a> {
    shader: EffectShader,
    view: &'a ID3D11ShaderResourceView,
    /// `view`のテクスチャの大きさ。
    size: (u32, u32),
    /// テクスチャのうち、マスクとして使う範囲。
    area: Rect,
    channel: MaskChannel,
}

fn shader_view(screen: &Screen) -> Result<ID3D11ShaderResourceView, GraphicsError> {
    Ok(required(
        screen.shader_view.clone(),
        "CreateShaderResourceView",
    )?)
}

impl MaskState {
    /// マスクを使って描く設定か。
    fn is_valid(&self) -> bool {
        self.enabled && self.screen.is_some()
    }

    /// `size`の描画先に使うマスクを返す。マスク画面の変更は、先に反映する。
    fn image(
        &mut self,
        device: &Device,
        size: (u32, u32),
    ) -> Result<Option<MaskImage<'_>>, GraphicsError> {
        if let Some(graph) = &self.graph {
            let resource = graph.resource();
            let texture = &resource.texture;
            return Ok(Some(MaskImage {
                shader: GRAPH_SHADER,
                view: &texture.view,
                size: (texture.width, texture.height),
                area: resource.area.pixels,
                channel: self.channel,
            }));
        }
        let Some(screen) = &mut self.screen else {
            return Ok(None);
        };
        screen.fit(size)?;
        let (width, height) = screen.mask.size();
        let texture = match &mut screen.texture {
            Some(texture) => {
                texture.update(device, &screen.mask);
                texture
            }
            empty => empty.insert(MaskTexture::new(device, &screen.mask)?),
        };
        Ok(Some(MaskImage {
            shader: SCREEN_SHADER,
            view: &texture.view,
            size: (width, height),
            area: Rect::new(0, 0, width as i32, height as i32),
            channel: MaskChannel::Red,
        }))
    }
}

impl Graphics {
    /// 画像をマスクとして使うかを返す。その画像が描画先なら、`Error`を返す。図形を追加する前に呼ぶ。
    pub(in crate::graphics) fn check_mask_graph(&self) -> Result<bool, GraphicsError> {
        let state = self.mask.borrow();
        match &state.graph {
            Some(graph) if state.is_valid() && self.target.borrow().uses_mask => {
                self.check_not_draw_screen(&graph.resource().texture)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// 現在の描画先の`area`に`draw`で描く。マスクを使う設定なら、マスクに従う。
    ///
    /// `area`は、マスクを使うときだけ呼ぶ。`draw`は、渡されたビューの、`area`が返す範囲の外に描いてはならない。
    /// `draw`の中で、この関数と`check_mask_graph`を呼んではならない。
    pub(in crate::graphics) fn with_mask<E: From<GraphicsError>>(
        &self,
        area: &dyn Fn() -> Rect,
        draw: &dyn Fn(&ID3D11RenderTargetView) -> Result<(), E>,
    ) -> Result<(), E> {
        let target = self.target.borrow();
        let screen = &target.screen;
        let state = &mut *self.mask.borrow_mut();
        if !(target.uses_mask && state.is_valid()) {
            return draw(&screen.target_view);
        }
        let area = area();
        if area.is_empty() {
            return Ok(());
        }
        let device = &self.device;
        let works = match state.works.take() {
            Some(works) if screen.is_same(&works.result) => works,
            _ => MaskWorks::new(device, screen)?,
        };
        let works = state.works.insert(works);
        let (result, before) = (works.result.clone(), works.before.clone());
        let reverse = state.reverse;
        let Some(image) = state.image(device, screen.size())? else {
            return draw(&screen.target_view);
        };

        screen.copy_to(device, &result, &before, area);
        draw(&result.target_view)?;
        result.resolve(device);

        let (width, height) = screen.size();
        let (mask_width, mask_height) = image.size;
        let channel = match image.channel {
            MaskChannel::Red => [1.0, 0.0, 0.0, 0.0],
            MaskChannel::Green => [0.0, 1.0, 0.0, 0.0],
            MaskChannel::Blue => [0.0, 0.0, 1.0, 0.0],
            MaskChannel::Alpha => [0.0, 0.0, 0.0, 1.0],
        };
        let Rect {
            left,
            top,
            right,
            bottom,
        } = image.area;
        let [left, top, right, bottom] = [left, top, right, bottom].map(|value| value as f32);
        let mut constants = [[0.0; 4]; 16];
        constants[..4].copy_from_slice(&[
            channel,
            [left + 0.5, top + 0.5, right - 0.5, bottom - 0.5],
            [
                width as f32,
                height as f32,
                1.0 / mask_width as f32,
                1.0 / mask_height as f32,
            ],
            [left, top, f32::from(u8::from(reverse)), 0.0],
        ]);
        let effect = Effect {
            shader: image.shader,
            constants,
            sub_textures: [Some(image.view), Some(&shader_view(&before)?)],
            draw_mode: DrawMode::Nearest,
            blend: BlendMode::NoBlend.preset().blend,
        };
        let blit = Blit {
            texture: &shader_view(&result)?,
            size: (width, height),
            source: [area.left, area.top, area.right, area.bottom].map(f64::from),
            dest: area,
        };
        // 描画先に描いた内容は、読み取る前に`resolve_target`が反映する。
        self.batch.copy_with(device, screen, &blit, &effect)?;
        Ok(())
    }
}
