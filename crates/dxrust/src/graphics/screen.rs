//! 描画画面(裏画面)や描画先にする画像などの、描画先になるテクスチャとZバッファ。

mod external;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

use windows::Win32::Graphics::{
    Direct3D::{D3D_SRV_DIMENSION_TEXTURE2D, D3D_SRV_DIMENSION_TEXTURECUBE},
    Direct3D11::{
        D3D11_BIND_DEPTH_STENCIL,
        D3D11_BIND_RENDER_TARGET,
        D3D11_BIND_SHADER_RESOURCE,
        D3D11_BOX,
        D3D11_CLEAR_DEPTH,
        D3D11_CLEAR_STENCIL,
        D3D11_DEPTH_STENCIL_VIEW_DESC,
        D3D11_DSV_DIMENSION_TEXTURE2D,
        D3D11_DSV_DIMENSION_TEXTURE2DMS,
        D3D11_FORMAT_SUPPORT_DEPTH_STENCIL,
        D3D11_FORMAT_SUPPORT_MULTISAMPLE_RENDERTARGET,
        D3D11_FORMAT_SUPPORT_MULTISAMPLE_RESOLVE,
        D3D11_RENDER_TARGET_VIEW_DESC,
        D3D11_RENDER_TARGET_VIEW_DESC_0,
        D3D11_RESOURCE_MISC_GENERATE_MIPS,
        D3D11_RESOURCE_MISC_TEXTURECUBE,
        D3D11_RTV_DIMENSION_TEXTURE2D,
        D3D11_RTV_DIMENSION_TEXTURE2DARRAY,
        D3D11_SHADER_RESOURCE_VIEW_DESC,
        D3D11_SHADER_RESOURCE_VIEW_DESC_0,
        D3D11_TEX2D_ARRAY_RTV,
        D3D11_TEX2D_RTV,
        D3D11_TEX2D_SRV,
        D3D11_TEXCUBE_SRV,
        D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT,
        ID3D11DepthStencilView,
        ID3D11RenderTargetView,
        ID3D11ShaderResourceView,
        ID3D11Texture2D,
    },
    Dxgi::Common::{
        DXGI_FORMAT,
        DXGI_FORMAT_D16_UNORM,
        DXGI_FORMAT_D24_UNORM_S8_UINT,
        DXGI_FORMAT_D32_FLOAT,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_R16_TYPELESS,
        DXGI_FORMAT_R16_UNORM,
        DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
        DXGI_FORMAT_R24G8_TYPELESS,
        DXGI_FORMAT_R32_FLOAT,
        DXGI_FORMAT_R32_TYPELESS,
        DXGI_SAMPLE_DESC,
    },
};

use super::{
    device::{Device, FeatureLevel},
    render_target::{MultiSample, ZBufferBitDepth},
    surfaces::CUBE_MAP_SURFACE_NUM,
};
use crate::{
    GraphicsError,
    Rect,
    error::{OsResultExt as _, required},
};

/// 画面の画素形式。原典のDirect3D 11版と同じ。
pub(super) const SCREEN_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

/// マルチサンプルのサンプル数の上限。原典と同じ。
const MAX_SAMPLES: u32 = 16;

/// 何も描いていないZバッファの値。最も遠い。
pub(super) const CLEAR_DEPTH: f32 = 1.0;

/// マルチサンプルを使わない設定。
const SINGLE_SAMPLE: DXGI_SAMPLE_DESC = DXGI_SAMPLE_DESC {
    Count: 1,
    Quality: 0,
};

/// 描画先の設定。
#[derive(Debug, Clone, Copy)]
pub(super) struct ScreenDesc {
    pub(super) format: DXGI_FORMAT,
    pub(super) mip_map_count: u32,
    pub(super) cube_map: bool,
    pub(super) multi_sample: MultiSample,
    pub(super) z_buffer: Option<ZBufferBitDepth>,
}

impl Default for ScreenDesc {
    /// Zバッファのない画面。
    fn default() -> Self {
        Self {
            format: SCREEN_FORMAT,
            mip_map_count: 1,
            cube_map: false,
            multi_sample: MultiSample::default(),
            z_buffer: None,
        }
    }
}

/// テクスチャの、ミップマップごとのZバッファ。
#[derive(Default)]
struct ZBuffers {
    /// 指定されたビット数。デバイスが扱えなければ、実際のビット数はこれより少ない。
    /// `None`なら、Zバッファを使わず、`levels`は空になる。
    bit_depth: Option<ZBufferBitDepth>,
    /// キーは、ミップマップの番号。0のほかは、描画先にしたときに作る。
    levels: BTreeMap<u32, ZBuffer>,
}

/// 描画先のテクスチャとZバッファ。複製すると同じものを共有する。
///
/// 最初の面の、最も大きいミップマップが描画先になる。ほかの部分には、`surface`で作ったものを使う。
#[derive(Clone)]
pub(crate) struct Screen {
    /// 読み取りに使うテクスチャ。マルチサンプルでは、`resolve`で内容を合わせる。
    pub(crate) texture: ID3D11Texture2D,
    /// 描画先の部分に描くためのビュー。
    pub(super) target_view: ID3D11RenderTargetView,
    /// スワップチェインのバッファでは`None`。
    pub(super) shader_view: Option<ID3D11ShaderResourceView>,
    /// マルチサンプルで描くテクスチャ。使わなければ`None`。
    multi_sample: Option<ID3D11Texture2D>,
    format: DXGI_FORMAT,
    mip_map_count: u32,
    /// 小さいミップマップを、利用者が描くか。`true`なら、自動で作り直さない。
    keeps_mip_maps: Rc<Cell<bool>>,
    cube_map: bool,
    /// 描画先の部分の、面とミップマップの番号。
    part: (u32, u32),
    /// 実際に使う設定。
    sample: DXGI_SAMPLE_DESC,
    /// 同じテクスチャを使うすべての描画先で共有する。
    z_buffers: Rc<RefCell<ZBuffers>>,
    width: u32,
    height: u32,
}

impl Screen {
    /// すべての成分が0の描画先を作る。Zバッファは、最も遠い値にする。
    ///
    /// マルチサンプルの設定は、使える範囲に下げる。
    pub(super) fn new(
        device: &Device,
        width: u32,
        height: u32,
        desc: &ScreenDesc,
    ) -> Result<Self, GraphicsError> {
        let sample = if desc.cube_map {
            SINGLE_SAMPLE
        } else {
            usable_sample(device, desc)
        };
        let mut misc = 0;
        if desc.mip_map_count > 1 {
            misc |= D3D11_RESOURCE_MISC_GENERATE_MIPS.0;
        }
        if desc.cube_map {
            misc |= D3D11_RESOURCE_MISC_TEXTURECUBE.0;
        }
        let surface_num = if desc.cube_map {
            CUBE_MAP_SURFACE_NUM
        } else {
            1
        };
        let texture_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: desc.mip_map_count,
            ArraySize: surface_num,
            Format: desc.format,
            SampleDesc: SINGLE_SAMPLE,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: misc as u32,
        };
        let texture = create_texture(device, &texture_desc)?;
        for surface in 0..surface_num {
            for mip_map in 0..desc.mip_map_count {
                let view = create_target_view(device, &texture, desc, surface, mip_map)?;
                clear(device, &view);
            }
        }
        let multi_sample = if sample.Count > 1 {
            let texture = create_texture(
                device,
                &D3D11_TEXTURE2D_DESC {
                    MipLevels: 1,
                    SampleDesc: sample,
                    BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                    MiscFlags: 0,
                    ..texture_desc
                },
            )?;
            Some(texture)
        } else {
            None
        };
        let target_view = match &multi_sample {
            Some(texture) => create_default_target_view(device, texture)?,
            None => create_target_view(device, &texture, desc, 0, 0)?,
        };
        clear(device, &target_view);
        let shader_view = create_shader_view(device, &texture, desc)?;
        let screen = Self {
            texture,
            target_view,
            shader_view: Some(shader_view),
            multi_sample,
            format: desc.format,
            mip_map_count: desc.mip_map_count,
            keeps_mip_maps: Rc::default(),
            cube_map: desc.cube_map,
            part: (0, 0),
            sample,
            z_buffers: Rc::default(),
            width,
            height,
        };
        screen.set_z_buffer(device, desc.z_buffer)?;
        Ok(screen)
    }

    /// Zバッファとマルチサンプルを使わない画面を作る。
    pub(crate) fn plain(device: &Device, width: u32, height: u32) -> Result<Self, GraphicsError> {
        Self::new(device, width, height, &ScreenDesc::default())
    }

    /// スワップチェインのバッファを描画先にする。
    pub(super) fn from_texture(
        device: &Device,
        texture: ID3D11Texture2D,
        width: u32,
        height: u32,
    ) -> Result<Self, GraphicsError> {
        Ok(Self {
            target_view: create_default_target_view(device, &texture)?,
            texture,
            shader_view: None,
            multi_sample: None,
            format: SCREEN_FORMAT,
            mip_map_count: 1,
            keeps_mip_maps: Rc::default(),
            cube_map: false,
            part: (0, 0),
            sample: SINGLE_SAMPLE,
            z_buffers: Rc::default(),
            width,
            height,
        })
    }

    /// 同じテクスチャの、`surface`番目の面の`mip_level`番目のミップマップに描く描画先を作る。
    ///
    /// `self`は、画像が持つ描画先で、面とミップマップはテクスチャになければならない。
    /// 小さいミップマップは、マルチサンプルを使わない描画先になる。画像がZバッファを持つなら、同じビット数の専用のものを使う。
    pub(super) fn surface(
        &self,
        device: &Device,
        surface: u32,
        mip_level: u32,
    ) -> Result<Self, GraphicsError> {
        assert!(surface < self.surface_num() && mip_level < self.mip_map_count);
        if (surface, mip_level) == (0, 0) {
            return Ok(self.clone());
        }
        let desc = ScreenDesc {
            format: self.format,
            cube_map: self.cube_map,
            ..Default::default()
        };
        // 最初のものでない面は、マルチサンプルを使わないキューブマップだけにある。
        let screen = Self {
            target_view: create_target_view(device, &self.texture, &desc, surface, mip_level)?,
            multi_sample: None,
            part: (surface, mip_level),
            sample: SINGLE_SAMPLE,
            width: (self.width >> mip_level).max(1),
            height: (self.height >> mip_level).max(1),
            ..self.clone()
        };
        let mut z_buffers = self.z_buffers.borrow_mut();
        if let Some(bit_depth) = z_buffers.bit_depth
            && !z_buffers.levels.contains_key(&mip_level)
        {
            let z_buffer = self.create_z_buffer(device, mip_level, bit_depth)?;
            z_buffers.levels.insert(mip_level, z_buffer);
        }
        drop(z_buffers);
        Ok(screen)
    }

    pub(super) fn surface_num(&self) -> u32 {
        if self.cube_map {
            CUBE_MAP_SURFACE_NUM
        } else {
            1
        }
    }

    pub(super) fn mip_map_count(&self) -> u32 {
        self.mip_map_count
    }

    /// 同じテクスチャを使うすべての描画先で、小さいミップマップを、自動で作り直さないようにする。
    pub(super) fn keep_mip_maps(&self) {
        self.keeps_mip_maps.set(true);
    }

    /// `other`と同時に描画先にできるか。
    ///
    /// Direct3D 11は、大きさとマルチサンプルの設定が同じで、テクスチャの別々の部分であることを求める。
    pub(super) fn can_draw_with(&self, other: &Self) -> bool {
        self.size() == other.size()
            && self.sample == other.sample
            && (self.texture != other.texture || self.part != other.part)
    }

    /// 小さいミップマップを、自動で作り直さない設定か。
    pub(super) fn keeps_mip_maps(&self) -> bool {
        self.keeps_mip_maps.get()
    }

    /// Zバッファの、指定されたビット数。
    pub(super) fn z_buffer_bit_depth(&self) -> Option<ZBufferBitDepth> {
        self.z_buffers.borrow().bit_depth
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(super) fn is_multi_sample(&self) -> bool {
        self.multi_sample.is_some()
    }

    /// 描いた内容を、`texture`のすべてのミップマップに反映する。
    ///
    /// 利用者が小さいミップマップを描く画像では、最も大きいものだけに反映する。
    pub(super) fn resolve(&self, device: &Device) {
        let context = &device.context;
        // SAFETY: 2つのテクスチャは同じデバイスで作り、大きさと形式が等しい。形式は、サンプルをまとめられる。
        // ミップマップを持つテクスチャは、`GenerateMips`を使える設定で作った。
        unsafe {
            // 描画先として結び付いたままのテクスチャを、読み書きしないようにする。
            context.OMSetRenderTargets(None, None);
            if let Some(multi_sample) = &self.multi_sample {
                context.ResolveSubresource(&self.texture, 0, multi_sample, 0, self.format);
            }
            if self.mip_map_count > 1
                && !self.keeps_mip_maps.get()
                && let Some(view) = &self.shader_view
            {
                context.GenerateMips(view);
            }
        }
    }

    /// 描画先の部分と大きさと形式が同じで、Zバッファのない描画先を作る。
    ///
    /// `multi_sample`なら、マルチサンプルの設定も同じにする。`false`なら、マルチサンプルを使わない。
    pub(super) fn new_work(
        &self,
        device: &Device,
        multi_sample: bool,
    ) -> Result<Self, GraphicsError> {
        let multi_sample = if multi_sample {
            MultiSample {
                samples: self.sample.Count,
                quality: self.sample.Quality,
            }
        } else {
            MultiSample::default()
        };
        let desc = ScreenDesc {
            format: self.format,
            multi_sample,
            ..Default::default()
        };
        Self::new(device, self.width, self.height, &desc)
    }

    /// 大きさ、形式、マルチサンプルの設定が、`other`と同じか。
    pub(super) fn is_same(&self, other: &Self) -> bool {
        self.size() == other.size() && self.format == other.format && self.sample == other.sample
    }

    /// 描画先の部分の`area`の内容を、`result`と`before`に複製する。
    ///
    /// `result`と`before`は、`new_work`で作った、マルチサンプルの設定が同じものと、使わないものでなければならない。
    /// 作った後に描画先を替えたら、`is_same`で`result`を確かめる。
    /// `area`は、空でなく、描画先の内側になければならない。その外側の、複製先の内容は決まっていない。
    pub(super) fn copy_to(&self, device: &Device, result: &Self, before: &Self, area: Rect) {
        debug_assert!(self.is_same(result) && !before.is_multi_sample());
        if let (Some(source), Some(dest)) = (&self.multi_sample, &result.multi_sample) {
            let context = &device.context;
            // SAFETY: テクスチャは同じデバイスで作り、大きさと形式が等しい。サンプル数も等しいものに、全体を複製する。
            unsafe {
                // 描画先として結び付いたままのテクスチャを、読み書きしないようにする。
                context.OMSetRenderTargets(None, None);
                context.CopyResource(dest, source);
                context.ResolveSubresource(&before.texture, 0, source, 0, self.format);
            }
            return;
        }
        for dest in [result, before] {
            self.copy_part_to(device, dest, area);
        }
    }

    /// 描画先の部分の`area`の内容を、`dest`の同じ位置に複製する。
    ///
    /// `dest`は、`new_work`で作った、マルチサンプルを使わないものでなければならない。`self`がマルチサンプルなら、
    /// 先に`resolve`を呼ぶ。`area`は、空でなく、描画先の内側になければならない。
    pub(super) fn copy_part_to(&self, device: &Device, dest: &Self, area: Rect) {
        assert!(self.size() == dest.size() && self.format == dest.format);
        assert!(!dest.is_multi_sample());
        let context = &device.context;
        let region = D3D11_BOX {
            left: area.left as u32,
            top: area.top as u32,
            front: 0,
            right: area.right as u32,
            bottom: area.bottom as u32,
            back: 1,
        };
        // SAFETY: テクスチャは同じデバイスで作り、複製する部分の大きさと形式が等しい。`region`は、どちらのテクスチャの
        // 部分でも内側にある。
        unsafe {
            // 描画先として結び付いたままのテクスチャを、読み書きしないようにする。
            context.OMSetRenderTargets(None, None);
            context.CopySubresourceRegion(
                &dest.texture,
                0,
                region.left,
                region.top,
                0,
                &self.texture,
                self.subresource(),
                Some(&region),
            );
        }
    }

    /// 描画先の部分が、テクスチャの最も大きいミップマップで、ほかの面がなく、シェーダーから読めるか。
    ///
    /// `true`なら、`shader_view`から、描画先の部分の内容を読める。
    pub(super) fn is_first_part(&self) -> bool {
        !self.cube_map && self.part == (0, 0) && self.shader_view.is_some()
    }

    /// テクスチャの形式。
    pub(super) fn format(&self) -> DXGI_FORMAT {
        self.format
    }

    /// 描かれるテクスチャ。マルチサンプルなら、サンプルをまとめる前のもの。
    pub(super) fn target_texture(&self) -> &ID3D11Texture2D {
        self.multi_sample.as_ref().unwrap_or(&self.texture)
    }

    /// シェーダーから`texture`を読むためのビュー。
    pub(super) fn readable_view(&self) -> Result<&ID3D11ShaderResourceView, GraphicsError> {
        Ok(required(
            self.shader_view.as_ref(),
            "CreateShaderResourceView",
        )?)
    }

    /// `texture`の中の、描画先の部分の番号。
    pub(super) fn subresource(&self) -> u32 {
        let (surface, mip_level) = self.part;
        surface * self.mip_map_count + mip_level
    }

    pub(super) fn z_buffer(&self) -> Option<ZBuffer> {
        let (_, mip_level) = self.part;
        self.z_buffers.borrow().levels.get(&mip_level).cloned()
    }

    /// `mip_level`番目のミップマップと一緒に使うZバッファを作る。`self`は、画像が持つ描画先でなければならない。
    fn create_z_buffer(
        &self,
        device: &Device,
        mip_level: u32,
        bit_depth: ZBufferBitDepth,
    ) -> Result<ZBuffer, GraphicsError> {
        let sample = if mip_level == 0 {
            self.sample
        } else {
            SINGLE_SAMPLE
        };
        ZBuffer::new(
            device,
            (self.width >> mip_level).max(1),
            (self.height >> mip_level).max(1),
            sample,
            bit_depth,
        )
    }

    /// すべてのミップマップのZバッファを、指定したビット数のものにする。同じビット数なら、内容を残す。
    ///
    /// `self`は、画像が持つ描画先でなければならない。
    pub(super) fn set_z_buffer(
        &self,
        device: &Device,
        bit_depth: Option<ZBufferBitDepth>,
    ) -> Result<(), GraphicsError> {
        let mut z_buffers = self.z_buffers.borrow_mut();
        if z_buffers.bit_depth == bit_depth {
            return Ok(());
        }
        let mut levels = BTreeMap::new();
        if let Some(bit_depth) = bit_depth {
            // 小さいミップマップを描画先にしたことがあれば、今の描画先かもしれないため、すべて作る。
            let level_num = if self.keeps_mip_maps.get() {
                self.mip_map_count
            } else {
                1
            };
            for mip_level in 0..level_num {
                let z_buffer = self.create_z_buffer(device, mip_level, bit_depth)?;
                levels.insert(mip_level, z_buffer);
            }
        }
        *z_buffers = ZBuffers { bit_depth, levels };
        Ok(())
    }

    /// `z_buffer`を、この描画先と一緒に使えるか。
    ///
    /// Direct3D 11は、大きさとマルチサンプルの設定が同じであることを求める。
    pub(super) fn accepts(&self, z_buffer: &ZBuffer) -> bool {
        (z_buffer.width, z_buffer.height) == self.size() && z_buffer.sample == self.sample
    }

    #[cfg(feature = "testing")]
    pub(crate) fn sample(&self) -> (u32, u32) {
        (self.sample.Count, self.sample.Quality)
    }
}

/// Zバッファ。複製すると同じテクスチャを共有する。
#[derive(Clone)]
pub(crate) struct ZBuffer {
    pub(crate) texture: ID3D11Texture2D,
    pub(super) view: ID3D11DepthStencilView,
    /// Z値をシェーダーで読むためのビュー。マルチサンプルか、機能レベルが10.0より低ければ`None`。
    pub(super) shader_view: Option<ID3D11ShaderResourceView>,
    /// 指定されたビット数。
    #[cfg(feature = "testing")]
    bit_depth: ZBufferBitDepth,
    format: DXGI_FORMAT,
    sample: DXGI_SAMPLE_DESC,
    width: u32,
    height: u32,
}

impl ZBuffer {
    /// Z値をシェーダーで読める、最低の機能レベル。
    pub(super) const READABLE_LEVEL: FeatureLevel = FeatureLevel::Level10_0;

    fn new(
        device: &Device,
        width: u32,
        height: u32,
        sample: DXGI_SAMPLE_DESC,
        bit_depth: ZBufferBitDepth,
    ) -> Result<Self, GraphicsError> {
        let format = z_buffer_format(device, bit_depth);
        // 描画先にもシェーダーの入力にもするテクスチャは、型を決めない形式で作り、ビューごとに型を決める。
        let readable = (sample.Count == 1 && device.feature_level >= Self::READABLE_LEVEL)
            .then(|| readable_formats(format));
        let mut bind_flags = D3D11_BIND_DEPTH_STENCIL;
        if readable.is_some() {
            bind_flags |= D3D11_BIND_SHADER_RESOURCE;
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: readable.map_or(format, |(texture_format, _)| texture_format),
            SampleDesc: sample,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: bind_flags.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let texture = create_texture(device, &desc)?;
        let view_desc = D3D11_DEPTH_STENCIL_VIEW_DESC {
            Format: format,
            ViewDimension: if sample.Count == 1 {
                D3D11_DSV_DIMENSION_TEXTURE2D
            } else {
                D3D11_DSV_DIMENSION_TEXTURE2DMS
            },
            ..Default::default()
        };
        let mut view = None;
        // SAFETY: テクスチャは同じデバイスで作り、Zバッファにできる設定である。
        // `view_desc`は、テクスチャと互換性のある形式と、最初のミップマップを指す。
        unsafe {
            device
                .device
                .CreateDepthStencilView(&texture, Some(&view_desc), Some(&mut view))
        }
        .os("CreateDepthStencilView")?;
        let shader_view = readable
            .map(|(_, format)| create_depth_shader_view(device, &texture, format))
            .transpose()?;
        let z_buffer = Self {
            texture,
            view: required(view, "CreateDepthStencilView")?,
            shader_view,
            #[cfg(feature = "testing")]
            bit_depth,
            format,
            sample,
            width,
            height,
        };
        z_buffer.clear(device);
        Ok(z_buffer)
    }

    /// 全体を、最も遠い値にする。
    pub(super) fn clear(&self, device: &Device) {
        // SAFETY: ビューは同じデバイスで作った。
        unsafe {
            device.context.ClearDepthStencilView(
                &self.view,
                (D3D11_CLEAR_DEPTH | D3D11_CLEAR_STENCIL).0,
                device.depth(CLEAR_DEPTH),
                0,
            );
        }
    }

    #[cfg(feature = "testing")]
    pub(crate) fn bit_depth(&self) -> ZBufferBitDepth {
        self.bit_depth
    }

    /// 内容を`dest`に複製できるか。
    pub(super) fn can_copy_to(&self, dest: &Self) -> bool {
        self.sample.Count == 1
            && dest.sample.Count == 1
            && self.format == dest.format
            && (self.width, self.height) == (dest.width, dest.height)
    }
}

/// `bit_depth`のZバッファの形式。扱えなければ、ビット数を減らす。
fn z_buffer_format(device: &Device, bit_depth: ZBufferBitDepth) -> DXGI_FORMAT {
    let supports = |format| {
        // SAFETY: 値の取得だけで、前提条件はない。扱えない形式では`Error`になる。
        let support = unsafe { device.device.CheckFormatSupport(format) };
        support.is_ok_and(|support| support & D3D11_FORMAT_SUPPORT_DEPTH_STENCIL.0 as u32 != 0)
    };
    if bit_depth >= ZBufferBitDepth::Bit32 && supports(DXGI_FORMAT_D32_FLOAT) {
        DXGI_FORMAT_D32_FLOAT
    } else if bit_depth >= ZBufferBitDepth::Bit24 && supports(DXGI_FORMAT_D24_UNORM_S8_UINT) {
        DXGI_FORMAT_D24_UNORM_S8_UINT
    } else {
        DXGI_FORMAT_D16_UNORM
    }
}

/// Zバッファの形式`format`のZ値をシェーダーで読むときの、テクスチャの形式と、読むためのビューの形式。
fn readable_formats(format: DXGI_FORMAT) -> (DXGI_FORMAT, DXGI_FORMAT) {
    match format {
        DXGI_FORMAT_D32_FLOAT => (DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32_FLOAT),
        DXGI_FORMAT_D24_UNORM_S8_UINT => (
            DXGI_FORMAT_R24G8_TYPELESS,
            DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
        ),
        _ => (DXGI_FORMAT_R16_TYPELESS, DXGI_FORMAT_R16_UNORM),
    }
}

/// `format`とZバッファの両方で使える、`samples`個のサンプルの品質の段階の数。使えなければ0。
pub(super) fn quality_levels(
    device: &Device,
    format: DXGI_FORMAT,
    z_buffer: Option<ZBufferBitDepth>,
    samples: u32,
) -> u32 {
    if !(2..=MAX_SAMPLES).contains(&samples) || device.feature_level < FeatureLevel::Level10_0 {
        return u32::from(samples == 1);
    }
    let required = (D3D11_FORMAT_SUPPORT_MULTISAMPLE_RENDERTARGET.0
        | D3D11_FORMAT_SUPPORT_MULTISAMPLE_RESOLVE.0) as u32;
    // SAFETY: 値の取得だけで、前提条件はない。扱えない設定では、`Error`になるか0を返す。
    let levels = |format| unsafe {
        device
            .device
            .CheckMultisampleQualityLevels(format, samples)
            .unwrap_or(0)
    };
    // SAFETY: 値の取得だけで、前提条件はない。扱えない形式では`Error`になる。
    let support = unsafe { device.device.CheckFormatSupport(format) };
    if !support.is_ok_and(|support| support & required == required) {
        return 0;
    }
    let z_levels = z_buffer.map_or(u32::MAX, |bit_depth| {
        levels(z_buffer_format(device, bit_depth))
    });
    levels(format).min(z_levels)
}

/// 使える範囲に下げた、マルチサンプルの設定。
fn usable_sample(device: &Device, desc: &ScreenDesc) -> DXGI_SAMPLE_DESC {
    let MultiSample { samples, quality } = desc.multi_sample;
    for samples in (2..=samples.min(MAX_SAMPLES)).rev() {
        let levels = quality_levels(device, desc.format, desc.z_buffer, samples);
        if levels > 0 {
            return DXGI_SAMPLE_DESC {
                Count: samples,
                Quality: quality.min(levels - 1),
            };
        }
    }
    SINGLE_SAMPLE
}

fn create_texture(
    device: &Device,
    desc: &D3D11_TEXTURE2D_DESC,
) -> Result<ID3D11Texture2D, GraphicsError> {
    device.check("CreateTexture2D")?;
    let mut texture = None;
    // SAFETY: `desc`は有効で、`texture`は書き込み可能である。
    unsafe {
        device
            .device
            .CreateTexture2D(desc, None, Some(&mut texture))
    }
    .os("CreateTexture2D")?;
    Ok(required(texture, "CreateTexture2D")?)
}

/// `desc`の設定で作った、マルチサンプルでない`texture`の、1つの面のミップマップに描くためのビューを作る。
fn create_target_view(
    device: &Device,
    texture: &ID3D11Texture2D,
    desc: &ScreenDesc,
    surface: u32,
    mip_map: u32,
) -> Result<ID3D11RenderTargetView, GraphicsError> {
    let (dimension, view) = if desc.cube_map {
        (
            D3D11_RTV_DIMENSION_TEXTURE2DARRAY,
            D3D11_RENDER_TARGET_VIEW_DESC_0 {
                Texture2DArray: D3D11_TEX2D_ARRAY_RTV {
                    MipSlice: mip_map,
                    FirstArraySlice: surface,
                    ArraySize: 1,
                },
            },
        )
    } else {
        (
            D3D11_RTV_DIMENSION_TEXTURE2D,
            D3D11_RENDER_TARGET_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_RTV { MipSlice: mip_map },
            },
        )
    };
    let view_desc = D3D11_RENDER_TARGET_VIEW_DESC {
        Format: desc.format,
        ViewDimension: dimension,
        Anonymous: view,
    };
    let mut view = None;
    // SAFETY: テクスチャは同じデバイスで作り、描画先にできる設定である。`view_desc`は、その中の面を指す。
    unsafe {
        device
            .device
            .CreateRenderTargetView(texture, Some(&view_desc), Some(&mut view))
    }
    .os("CreateRenderTargetView")?;
    Ok(required(view, "CreateRenderTargetView")?)
}

/// 面とミップマップを1つだけ持つ`texture`に描くためのビューを作る。
fn create_default_target_view(
    device: &Device,
    texture: &ID3D11Texture2D,
) -> Result<ID3D11RenderTargetView, GraphicsError> {
    let mut view = None;
    // SAFETY: テクスチャは同じデバイスで作り、描画先にできる設定である。
    unsafe {
        device
            .device
            .CreateRenderTargetView(texture, None, Some(&mut view))
    }
    .os("CreateRenderTargetView")?;
    Ok(required(view, "CreateRenderTargetView")?)
}

/// `desc`の設定で作った`texture`の、すべてのミップマップを読むためのビューを作る。
fn create_shader_view(
    device: &Device,
    texture: &ID3D11Texture2D,
    desc: &ScreenDesc,
) -> Result<ID3D11ShaderResourceView, GraphicsError> {
    let cube_map = desc.cube_map.then_some(D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: desc.format,
        ViewDimension: D3D_SRV_DIMENSION_TEXTURECUBE,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            TextureCube: D3D11_TEXCUBE_SRV {
                MostDetailedMip: 0,
                MipLevels: desc.mip_map_count,
            },
        },
    });
    let mut view = None;
    // SAFETY: テクスチャは同じデバイスで作り、シェーダーから参照できる設定である。
    // `cube_map`は、キューブマップとして作ったテクスチャの、すべてのミップマップを指す。
    unsafe {
        device.device.CreateShaderResourceView(
            texture,
            cube_map.as_ref().map(std::ptr::from_ref),
            Some(&mut view),
        )
    }
    .os("CreateShaderResourceView")?;
    Ok(required(view, "CreateShaderResourceView")?)
}

/// Zバッファの`texture`のZ値を、`format`で読むためのビューを作る。
fn create_depth_shader_view(
    device: &Device,
    texture: &ID3D11Texture2D,
    format: DXGI_FORMAT,
) -> Result<ID3D11ShaderResourceView, GraphicsError> {
    let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
            },
        },
    };
    let mut view = None;
    // SAFETY: テクスチャは同じデバイスで作り、シェーダーから参照できる設定で、`format`と互換性がある。
    // `desc`は、1つだけあるミップマップを指す。
    unsafe {
        device
            .device
            .CreateShaderResourceView(texture, Some(&desc), Some(&mut view))
    }
    .os("CreateShaderResourceView")?;
    Ok(required(view, "CreateShaderResourceView")?)
}

fn clear(device: &Device, view: &ID3D11RenderTargetView) {
    // SAFETY: ビューは同じデバイスで作った。
    unsafe { device.context.ClearRenderTargetView(view, &[0.0; 4]) };
}
