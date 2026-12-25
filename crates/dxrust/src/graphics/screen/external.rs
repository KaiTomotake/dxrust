//! 利用者が作ったDirect3D 11のビューに描く描画先。

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use dxrust_core::{Error as CoreError, ImageError};
use windows::{
    Win32::Graphics::{
        Direct3D11::{
            D3D11_BIND_RENDER_TARGET,
            D3D11_BIND_SHADER_RESOURCE,
            D3D11_DSV_DIMENSION_TEXTURE2D,
            D3D11_DSV_DIMENSION_TEXTURE2DARRAY,
            D3D11_DSV_DIMENSION_TEXTURE2DMS,
            D3D11_FORMAT_SUPPORT_BLENDABLE,
            D3D11_FORMAT_SUPPORT_MULTISAMPLE_RESOLVE,
            D3D11_RTV_DIMENSION_TEXTURE2D,
            D3D11_RTV_DIMENSION_TEXTURE2DARRAY,
            D3D11_RTV_DIMENSION_TEXTURE2DMS,
            D3D11_TEXTURE2D_DESC,
            D3D11_USAGE_DEFAULT,
            ID3D11DepthStencilView,
            ID3D11RenderTargetView,
            ID3D11Texture2D,
            ID3D11View,
        },
        Dxgi::Common::DXGI_FORMAT_UNKNOWN,
    },
    core::Interface as _,
};

use super::{
    SINGLE_SAMPLE,
    Screen,
    ScreenDesc,
    ZBuffer,
    ZBuffers,
    create_shader_view,
    create_texture,
};
use crate::{
    Error,
    GraphicsError,
    error::OsResultExt as _,
    graphics::{device::Device, graph::image_error},
};

/// `view`のテクスチャと、その設定を返す。`device`のものでないときと、2次元のテクスチャでないときは、`Error`を返す。
fn view_texture(
    device: &Device,
    view: &ID3D11View,
    name: &'static str,
) -> Result<(ID3D11Texture2D, D3D11_TEXTURE2D_DESC), Error> {
    device.check_owner(view)?;
    // SAFETY: 引数はなく、ビューは有効である。
    let resource = unsafe { view.GetResource() }
        .os("ID3D11View::GetResource")
        .map_err(GraphicsError::from)?;
    let Ok(texture) = resource.cast::<ID3D11Texture2D>() else {
        return Err(CoreError::invalid_argument(name, "2次元のテクスチャではありません").into());
    };
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `desc`は書き込み可能である。
    unsafe { texture.GetDesc(&mut desc) };
    Ok((texture, desc))
}

fn unsupported(name: &'static str) -> Error {
    CoreError::invalid_argument(name, "扱えない種類のビューです").into()
}

impl Screen {
    /// `target_view`に描く描画先を作る。内容は変えない。`z_buffer`は、`None`なら画面のZバッファを使えるようにする。
    ///
    /// デバイスとビューの種類を確かめる。
    pub(in crate::graphics) fn from_view(
        device: &Device,
        target_view: &ID3D11RenderTargetView,
        z_buffer: Option<&ID3D11DepthStencilView>,
    ) -> Result<Self, Error> {
        const NAME: &str = "render_target_view";
        let (texture, texture_desc) = view_texture(device, target_view, NAME)?;
        let mut desc = Default::default();
        // SAFETY: `desc`は書き込み可能である。
        unsafe { target_view.GetDesc(&mut desc) };
        // SAFETY: 種類に合うフィールドだけを読む。どれも整数である。
        let part = unsafe {
            match desc.ViewDimension {
                D3D11_RTV_DIMENSION_TEXTURE2D => (0, desc.Anonymous.Texture2D.MipSlice),
                D3D11_RTV_DIMENSION_TEXTURE2DARRAY
                    if desc.Anonymous.Texture2DArray.ArraySize == 1 =>
                {
                    let view = desc.Anonymous.Texture2DArray;
                    (view.FirstArraySlice, view.MipSlice)
                }
                D3D11_RTV_DIMENSION_TEXTURE2DMS => (0, 0),
                _ => return Err(unsupported(NAME)),
            }
        };
        let multi_sample = texture_desc.SampleDesc.Count > 1;
        let mut required = D3D11_FORMAT_SUPPORT_BLENDABLE.0 as u32;
        if multi_sample {
            required |= D3D11_FORMAT_SUPPORT_MULTISAMPLE_RESOLVE.0 as u32;
        }
        // SAFETY: 値の取得だけで、前提条件はない。扱えない形式では`Error`になる。
        let support = unsafe { device.device.CheckFormatSupport(desc.Format) };
        if !support.is_ok_and(|support| support & required == required) {
            return Err(image_error(ImageError::UnsupportedFormat));
        }

        let (width, height) = (
            (texture_desc.Width >> part.1).max(1),
            (texture_desc.Height >> part.1).max(1),
        );
        let screen_desc = ScreenDesc {
            format: desc.Format,
            ..Default::default()
        };
        let readable = texture_desc.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 != 0
            && texture_desc.ArraySize == 1
            && part == (0, 0);
        let (texture, multi_sample) = if multi_sample {
            // サンプルをまとめた内容を入れるテクスチャは、利用者のものにはない。
            let resolved = create_texture(
                device,
                &D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: desc.Format,
                    SampleDesc: SINGLE_SAMPLE,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                },
            )?;
            (resolved, Some(texture))
        } else {
            (texture, None)
        };
        let shader_view = if readable || multi_sample.is_some() {
            Some(create_shader_view(device, &texture, &screen_desc)?)
        } else {
            None
        };
        let screen = Self {
            texture,
            target_view: target_view.clone(),
            shader_view,
            multi_sample,
            format: desc.Format,
            mip_map_count: texture_desc.MipLevels,
            // 小さいミップマップは、利用者のものである。
            keeps_mip_maps: Rc::new(Cell::new(true)),
            cube_map: false,
            part,
            sample: texture_desc.SampleDesc,
            z_buffers: Rc::default(),
            width,
            height,
        };
        let Some(view) = z_buffer else {
            return Ok(screen);
        };
        let z_buffer = ZBuffer::from_view(device, view)?;
        if !screen.accepts(&z_buffer) {
            let reason = "描画先と、大きさかマルチサンプルの設定が違います";
            return Err(CoreError::invalid_argument("depth_stencil_view", reason).into());
        }
        Ok(Self {
            z_buffers: Rc::new(RefCell::new(ZBuffers {
                bit_depth: None,
                levels: [(part.1, z_buffer)].into(),
            })),
            ..screen
        })
    }
}

impl ZBuffer {
    /// 利用者の`view`を使う。Z値は、シェーダーで読めない。
    fn from_view(device: &Device, view: &ID3D11DepthStencilView) -> Result<Self, Error> {
        const NAME: &str = "depth_stencil_view";
        let (texture, texture_desc) = view_texture(device, view, NAME)?;
        let mut desc = Default::default();
        // SAFETY: `desc`は書き込み可能である。
        unsafe { view.GetDesc(&mut desc) };
        // SAFETY: 種類に合うフィールドだけを読む。どれも整数である。
        let mip_level = unsafe {
            match desc.ViewDimension {
                D3D11_DSV_DIMENSION_TEXTURE2D => desc.Anonymous.Texture2D.MipSlice,
                D3D11_DSV_DIMENSION_TEXTURE2DARRAY
                    if desc.Anonymous.Texture2DArray.ArraySize == 1 =>
                {
                    desc.Anonymous.Texture2DArray.MipSlice
                }
                D3D11_DSV_DIMENSION_TEXTURE2DMS => 0,
                _ => return Err(unsupported(NAME)),
            }
        };
        if desc.Flags != 0 {
            return Err(CoreError::invalid_argument(NAME, "読み取り専用のビューです").into());
        }
        Ok(Self {
            texture,
            view: view.clone(),
            shader_view: None,
            #[cfg(feature = "testing")]
            bit_depth: crate::graphics::ZBufferBitDepth::default(),
            // 内容を複製する対象にしない。
            format: DXGI_FORMAT_UNKNOWN,
            sample: texture_desc.SampleDesc,
            width: (texture_desc.Width >> mip_level).max(1),
            height: (texture_desc.Height >> mip_level).max(1),
        })
    }
}
