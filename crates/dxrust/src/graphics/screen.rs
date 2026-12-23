//! 描画画面(裏画面)などの、描画先になるテクスチャ。

use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_BIND_RENDER_TARGET,
        D3D11_BIND_SHADER_RESOURCE,
        D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT,
        ID3D11RenderTargetView,
        ID3D11ShaderResourceView,
        ID3D11Texture2D,
    },
    Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
};

use super::device::Device;
use crate::{
    GraphicsError,
    error::{OsResultExt as _, required},
};

/// 画面の画素形式。原典のDirect3D 11版と同じ。
pub(super) const SCREEN_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

/// 描画先のテクスチャと、その大きさ。複製すると同じテクスチャを共有する。
#[derive(Clone)]
pub(crate) struct Screen {
    pub(crate) texture: ID3D11Texture2D,
    pub(super) target_view: ID3D11RenderTargetView,
    /// スワップチェインのバッファでは`None`。
    pub(super) shader_view: Option<ID3D11ShaderResourceView>,
    width: u32,
    height: u32,
}

impl Screen {
    /// 透明な黒で初期化した描画先を作る。
    pub(crate) fn new(device: &Device, width: u32, height: u32) -> Result<Self, GraphicsError> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: SCREEN_FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture = None;
        // SAFETY: `desc`は有効で、`texture`は書き込み可能である。
        unsafe {
            device
                .device
                .CreateTexture2D(&desc, None, Some(&mut texture))
        }
        .os("CreateTexture2D")?;
        let texture = required(texture, "CreateTexture2D")?;

        let mut shader_view = None;
        // SAFETY: テクスチャは同じデバイスで作り、シェーダーから参照できる設定である。
        unsafe {
            device
                .device
                .CreateShaderResourceView(&texture, None, Some(&mut shader_view))
        }
        .os("CreateShaderResourceView")?;

        let mut screen = Self::from_texture(device, texture, width, height)?;
        screen.shader_view = Some(required(shader_view, "CreateShaderResourceView")?);
        // SAFETY: ビューは同じデバイスで作った。
        unsafe {
            device
                .context
                .ClearRenderTargetView(&screen.target_view, &[0.0; 4]);
        }
        Ok(screen)
    }

    /// 既存のテクスチャを描画先にする。
    pub(super) fn from_texture(
        device: &Device,
        texture: ID3D11Texture2D,
        width: u32,
        height: u32,
    ) -> Result<Self, GraphicsError> {
        let mut target_view = None;
        // SAFETY: テクスチャは同じデバイスで作り、描画先にできる設定である。
        unsafe {
            device
                .device
                .CreateRenderTargetView(&texture, None, Some(&mut target_view))
        }
        .os("CreateRenderTargetView")?;
        Ok(Self {
            texture,
            target_view: required(target_view, "CreateRenderTargetView")?,
            shader_view: None,
            width,
            height,
        })
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}
