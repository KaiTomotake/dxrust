//! 画像ハンドルと、変形しない描画。

use std::{
    cell::{Cell, RefCell},
    fmt,
    path::{Path, PathBuf},
    rc::Rc,
};

use dxrust_core::{
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorU8,
    CompressedFormat,
    Error as CoreError,
    ImageError,
    TextureFormat,
    TextureImage,
};
use windows::Win32::Graphics::{
    Direct3D::{D3D_SRV_DIMENSION_TEXTURE2D, D3D_SRV_DIMENSION_TEXTURECUBE},
    Direct3D11::{
        D3D11_BIND_RENDER_TARGET,
        D3D11_BIND_SHADER_RESOURCE,
        D3D11_BOX,
        D3D11_CPU_ACCESS_READ,
        D3D11_FORMAT_SUPPORT_MIP_AUTOGEN,
        D3D11_FORMAT_SUPPORT_RENDER_TARGET,
        D3D11_FORMAT_SUPPORT_SHADER_SAMPLE,
        D3D11_FORMAT_SUPPORT_TEXTURE2D,
        D3D11_FORMAT_SUPPORT_TEXTURECUBE,
        D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE,
        D3D11_RESOURCE_MISC_GENERATE_MIPS,
        D3D11_RESOURCE_MISC_TEXTURECUBE,
        D3D11_SHADER_RESOURCE_VIEW_DESC,
        D3D11_SHADER_RESOURCE_VIEW_DESC_0,
        D3D11_SUBRESOURCE_DATA,
        D3D11_TEX2D_SRV,
        D3D11_TEXCUBE_SRV,
        D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT,
        D3D11_USAGE_STAGING,
        ID3D11Device,
        ID3D11ShaderResourceView,
        ID3D11Texture2D,
    },
    Dxgi::Common::{
        DXGI_FORMAT,
        DXGI_FORMAT_B4G4R4A4_UNORM,
        DXGI_FORMAT_B5G5R5A1_UNORM,
        DXGI_FORMAT_B5G6R5_UNORM,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_B8G8R8X8_UNORM,
        DXGI_FORMAT_BC1_UNORM,
        DXGI_FORMAT_BC2_UNORM,
        DXGI_FORMAT_BC3_UNORM,
        DXGI_FORMAT_BC7_UNORM,
        DXGI_FORMAT_BC7_UNORM_SRGB,
        DXGI_FORMAT_R8_UNORM,
        DXGI_FORMAT_R8G8_UNORM,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_R16_FLOAT,
        DXGI_FORMAT_R16_UNORM,
        DXGI_FORMAT_R16G16_FLOAT,
        DXGI_FORMAT_R16G16_UNORM,
        DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R16G16B16A16_UNORM,
        DXGI_FORMAT_R32_FLOAT,
        DXGI_FORMAT_R32G32_FLOAT,
        DXGI_FORMAT_R32G32B32A32_FLOAT,
        DXGI_SAMPLE_DESC,
    },
};

use super::{
    Graphics,
    contents::{Contents, Restoring},
    device::FeatureLevel,
    graph_options::GraphOptions,
    graph_source::GraphData,
    render_target::{MultiSample, ZBufferBitDepth},
    screen::{Screen, ScreenDesc},
    state::Transparency,
    surfaces::{self, CUBE_MAP_SURFACE_NUM, Surfaces},
};
use crate::{
    Dx,
    Error,
    GraphicsError,
    Rect,
    app::Inner,
    error::{OsError, OsResultExt as _, required},
    handle::{Handle, HandleType, Resource},
};

/// 描画に使う画像です。DxLibのグラフィックハンドルに当たります。
///
/// [`Dx::load_graph`]、[`Dx::create_graph`]、[`Dx::make_graph`]などで作ります。複製すると、同じ画像を共有します。
/// [`Dx::derivation_graph`]と[`Dx::create_div_graph`]は、1つのテクスチャの一部を使う画像を作ります。
///
/// 同じテクスチャを使うすべての画像を破棄すると、テクスチャを解放します。
/// `DeleteGraph`と`DeleteSharingGraph`に当たる関数はありません。
/// [`Dx::set_draw_screen`]、[`Dx::set_draw_z_buffer`]、[`Dx::set_blend_graph`]、[`Dx::set_mask_screen_graph`]で設定した画像は、設定を変えるまで残ります。
/// 描いた直後に破棄しても、描画の結果は変わりません。
#[derive(Clone)]
#[doc(alias = "DeleteGraph")]
#[doc(alias = "DeleteSharingGraph")]
#[doc(alias = "InitGraph")]
pub struct Graph(Handle<GraphResource>);

impl fmt::Debug for Graph {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Graph").finish_non_exhaustive()
    }
}

/// 画像の資源。
pub(super) struct GraphResource {
    /// 利用者が、画像がなくなったかを調べるための値。
    lost_flag: RefCell<Option<Rc<Cell<bool>>>>,
    /// デバイスが失われたときに、作り直さずに捨てるか。
    deletes_on_device_lost: Cell<bool>,
    /// デバイスが失われて、捨てたか。
    deleted: Cell<bool>,
    pub(super) texture: Rc<GraphTexture>,
    /// テクスチャのうち、この画像が使う範囲。
    pub(super) area: GraphArea,
    /// 読み込んだファイルのフルパス。
    pub(super) file_path: RefCell<Option<Rc<Path>>>,
}

/// 1つ以上の画像が使うテクスチャ。
pub(super) struct GraphTexture {
    /// デバイスを作り直している間と、使う画像をすべて捨てた後は`None`。
    gpu: RefCell<Option<Rc<GpuTexture>>>,
    pub(super) format: TextureFormat,
    pub(super) width: u32,
    pub(super) height: u32,
    mip_map_count: u32,
    /// アルファを使わない画像では`None`。
    pub(super) transparency: Option<Transparency>,
    pub(super) cube_map: bool,
    /// 描画先にできる画像では、`gpu`の描画先を作る設定。
    screen_setting: Cell<Option<ScreenSetting>>,
    /// 内容の作成元。デバイスを作り直したときに、内容を戻すために使う。
    pub(super) contents: RefCell<Contents>,
}

/// テクスチャの、デバイスに属する部分。
pub(super) struct GpuTexture {
    pub(super) texture: ID3D11Texture2D,
    pub(super) view: ID3D11ShaderResourceView,
    /// 描画先にできる画像では、描画先としての資源。
    pub(super) screen: Option<Screen>,
}

/// 描画先を作り直すための設定。
#[derive(Debug, Clone, Copy)]
struct ScreenSetting {
    multi_sample: MultiSample,
    z_buffer: Option<ZBufferBitDepth>,
    keeps_mip_maps: bool,
}

/// テクスチャの一部。小数の範囲は、計算の誤差の分だけ、テクスチャの端を超えることがある。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct GraphArea {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) width: f32,
    pub(super) height: f32,
    /// 画素を読み書きする範囲。位置と、端に合わせて縮める前の大きさの、小数を切り捨てたもの。
    /// 空でなく、必ずテクスチャの内側にある。
    pub(super) pixels: Rect,
}

impl Resource for GraphResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Graph);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (width, height) = self.size();
        write!(f, "大きさ {width}x{height}")?;
        match &*self.file_path.borrow() {
            Some(path) => write!(f, "、ファイル {}", path.display()),
            None => f.write_str("、ファイルなし"),
        }
    }

    fn is_deleted(&self) -> bool {
        self.deleted.get()
    }

    fn release_device(&self) {
        if self.deletes_on_device_lost.get() && !self.deleted.replace(true) {
            self.notify_lost();
        }
        self.texture.release_device();
    }

    fn restore_device(&self, graphics: &Graphics) -> Result<(), Error> {
        if self.deleted.get() {
            return Ok(());
        }
        self.texture.restore_device(graphics)
    }

    fn restore_contents(&self, restoring: &Restoring<'_>) -> Result<(), Error> {
        if self.deleted.get() {
            return Ok(());
        }
        restoring.restore(&self.texture)
    }
}

impl Drop for GraphResource {
    fn drop(&mut self) {
        self.notify_lost();
    }
}

impl GraphResource {
    /// 画像がなくなったことを、利用者の値に知らせる。
    fn notify_lost(&self) {
        if let Some(flag) = self.lost_flag.take() {
            flag.set(true);
        }
    }

    /// 画像がなくなったときに`true`にする値を設定する。
    pub(super) fn set_lost_flag(&self, flag: Option<Rc<Cell<bool>>>) {
        if let Some(flag) = &flag {
            flag.set(false);
        }
        self.lost_flag.replace(flag);
    }

    pub(super) fn set_deletes_on_device_lost(&self, deletes: bool) {
        self.deletes_on_device_lost.set(deletes);
    }
}

/// テクスチャに使う形式に当たる、DXGIの形式。
fn dxgi_format(format: TextureFormat) -> Option<DXGI_FORMAT> {
    Some(match format {
        TextureFormat::Normal(ColorData::ARGB8) => DXGI_FORMAT_B8G8R8A8_UNORM,
        TextureFormat::Normal(ColorData::XRGB8) => DXGI_FORMAT_B8G8R8X8_UNORM,
        TextureFormat::Normal(ColorData::ARGB4) => DXGI_FORMAT_B4G4R4A4_UNORM,
        TextureFormat::Normal(ColorData::A1R5G5B5) => DXGI_FORMAT_B5G5R5A1_UNORM,
        TextureFormat::Normal(ColorData::R5G6B5) => DXGI_FORMAT_B5G6R5_UNORM,
        TextureFormat::Normal(ColorData::Channels(format)) => {
            match (format.channel_type(), format.channel_num()) {
                (ChannelType::U8, 1) => DXGI_FORMAT_R8_UNORM,
                (ChannelType::U8, 2) => DXGI_FORMAT_R8G8_UNORM,
                (ChannelType::U8, 4) => DXGI_FORMAT_R8G8B8A8_UNORM,
                (ChannelType::U16, 1) => DXGI_FORMAT_R16_UNORM,
                (ChannelType::U16, 2) => DXGI_FORMAT_R16G16_UNORM,
                (ChannelType::U16, 4) => DXGI_FORMAT_R16G16B16A16_UNORM,
                (ChannelType::F16, 1) => DXGI_FORMAT_R16_FLOAT,
                (ChannelType::F16, 2) => DXGI_FORMAT_R16G16_FLOAT,
                (ChannelType::F16, 4) => DXGI_FORMAT_R16G16B16A16_FLOAT,
                (ChannelType::F32, 1) => DXGI_FORMAT_R32_FLOAT,
                (ChannelType::F32, 2) => DXGI_FORMAT_R32G32_FLOAT,
                (ChannelType::F32, 4) => DXGI_FORMAT_R32G32B32A32_FLOAT,
                _ => return None,
            }
        }
        TextureFormat::Normal(_) => return None,
        TextureFormat::Compressed(format) => match format {
            CompressedFormat::Dxt1 => DXGI_FORMAT_BC1_UNORM,
            CompressedFormat::Dxt2 | CompressedFormat::Dxt3 => DXGI_FORMAT_BC2_UNORM,
            CompressedFormat::Dxt4 | CompressedFormat::Dxt5 => DXGI_FORMAT_BC3_UNORM,
            CompressedFormat::Bc7Unorm => DXGI_FORMAT_BC7_UNORM,
            CompressedFormat::Bc7UnormSrgb => DXGI_FORMAT_BC7_UNORM_SRGB,
        },
    })
}

/// 圧縮していないテクスチャに使う形式。
fn normal_color_data() -> impl Iterator<Item = ColorData> {
    let channels = [1, 2, 4].into_iter().flat_map(|num| {
        [
            ChannelType::U8,
            ChannelType::U16,
            ChannelType::F16,
            ChannelType::F32,
        ]
        .into_iter()
        .filter_map(move |channel_type| ChannelFormat::new(num, channel_type).ok())
        .map(ColorData::from)
    });
    [
        ColorData::ARGB8,
        ColorData::XRGB8,
        ColorData::ARGB4,
        ColorData::A1R5G5B5,
        ColorData::R5G6B5,
    ]
    .into_iter()
    .chain(channels)
}

/// 画像のテクスチャとして使える、`format`に当たる形式。
pub(super) fn texture_format(format: DXGI_FORMAT) -> Option<TextureFormat> {
    let compressed = [
        CompressedFormat::Dxt1,
        CompressedFormat::Dxt3,
        CompressedFormat::Dxt5,
        CompressedFormat::Bc7Unorm,
        CompressedFormat::Bc7UnormSrgb,
    ]
    .map(TextureFormat::Compressed);
    normal_color_data()
        .map(TextureFormat::Normal)
        .chain(compressed)
        .find(|&candidate| dxgi_format(candidate) == Some(format))
}

/// 画像の幅と高さの上限。
pub(super) fn max_texture_size(level: FeatureLevel) -> u32 {
    use FeatureLevel::*;
    match level {
        Level9_1 | Level9_2 => 2048,
        Level9_3 => 4096,
        Level10_0 | Level10_1 => 8192,
        Level11_0 | Level11_1 => 16384,
    }
}

/// キューブマップの1辺の上限。
fn max_cube_map_size(level: FeatureLevel) -> u32 {
    use FeatureLevel::*;
    match level {
        Level9_1 | Level9_2 => 512,
        _ => max_texture_size(level),
    }
}

/// 作れる画像の大きさと形式。
///
/// デバイスを使わずに調べられるので、作業スレッドで画素を変換するときにも使える。
#[derive(Debug, Clone)]
pub(crate) struct GraphSupport {
    level: FeatureLevel,
    /// 形式と、使い方を表す`D3D11_FORMAT_SUPPORT_…`の組み合わせ。
    formats: Vec<(ColorData, u32)>,
}

impl GraphSupport {
    pub(super) fn new(device: &ID3D11Device, level: FeatureLevel) -> Self {
        let formats = normal_color_data()
            .filter_map(|color_data| {
                let format = dxgi_format(color_data.into())?;
                // SAFETY: 値の取得だけで、前提条件はない。扱えない形式では`Error`になる。
                let support = unsafe { device.CheckFormatSupport(format) }.ok()?;
                Some((color_data, support))
            })
            .collect();
        Self { level, formats }
    }

    /// 画像の大きさと、描画先にできる画像のミップマップの数を調べる。
    fn check_size(
        &self,
        width: u32,
        height: u32,
        options: &GraphOptions,
    ) -> Result<(), ImageError> {
        let max = if options.cube_map {
            max_cube_map_size(self.level)
        } else {
            max_texture_size(self.level)
        };
        let valid = 1..=max;
        // キューブマップの面は、正方形でなければならない。
        if !(valid.contains(&width)
            && valid.contains(&height)
            && (!options.cube_map || width == height))
        {
            return Err(ImageError::InvalidSize { width, height });
        }
        if let Some(screen) = &options.draw_valid
            && !(1..=width.max(height).ilog2() + 1).contains(&screen.mip_levels)
        {
            return Err(ImageError::InvalidMipMapCount(screen.mip_levels));
        }
        Ok(())
    }

    /// `color_data`の形式の画像を作れるか。`mip_map`は、ミップマップを持つか。
    ///
    /// 16ビットの形式と、アルファを持たない形式を扱えないデバイスがある。
    fn supports(&self, color_data: ColorData, options: &GraphOptions, mip_map: bool) -> bool {
        let mut required = D3D11_FORMAT_SUPPORT_TEXTURE2D.0 | D3D11_FORMAT_SUPPORT_SHADER_SAMPLE.0;
        if options.cube_map {
            required |= D3D11_FORMAT_SUPPORT_TEXTURECUBE.0;
        }
        if options.draw_valid.is_some() {
            required |= D3D11_FORMAT_SUPPORT_RENDER_TARGET.0;
        }
        if mip_map {
            // 塗りつぶした後に、ミップマップを作り直すために使う。
            required |= D3D11_FORMAT_SUPPORT_RENDER_TARGET.0 | D3D11_FORMAT_SUPPORT_MIP_AUTOGEN.0;
        }
        let required = required as u32;
        (self.formats.iter())
            .any(|&(format, support)| format == color_data && support & required == required)
    }

    /// 作成元の画素を、設定に従って、テクスチャに送る画素に変換する。
    pub(super) fn surfaces(
        &self,
        data: GraphData,
        options: &GraphOptions,
    ) -> Result<Surfaces, Error> {
        data.check_alpha_mask()?;
        let GraphData {
            image, alpha_mask, ..
        } = data;
        self.check_size(image.width(), image.height(), options)
            .map_err(image_error)?;
        Surfaces::new(image, alpha_mask, options, |color_data, mip_map| {
            self.supports(color_data, options, mip_map)
        })
        .map_err(image_error)
    }

    /// すべての画素が0の画像の、テクスチャに送る画素を作る。
    pub(super) fn empty_surfaces(
        &self,
        width: u32,
        height: u32,
        options: &GraphOptions,
    ) -> Result<Surfaces, Error> {
        self.check_size(width, height, options)
            .and_then(|()| {
                Surfaces::empty(width, height, options, |color_data, mip_map| {
                    self.supports(color_data, options, mip_map)
                })
            })
            .map_err(image_error)
    }

    /// 圧縮していない画像にミップマップがなければ、最も小さいものまでの場所を加える。
    ///
    /// 加えたら`true`を返す。中身は、テクスチャを作った後に`GraphTexture::finish`で作る。
    pub(super) fn add_mip_maps(
        &self,
        surfaces: &mut Surfaces,
        options: &GraphOptions,
    ) -> Result<bool, Error> {
        // 機能レベル9では、大きさが2の累乗でない画像にミップマップを使えない。
        let supports_size = self.level >= FeatureLevel::Level10_0
            || surfaces.width.is_power_of_two() && surfaces.height.is_power_of_two();
        if let TextureFormat::Normal(color_data) = surfaces.format
            && surfaces.mip_map_count == 1
            && supports_size
            && self.supports(color_data, options, true)
        {
            surfaces
                .add_empty_mip_maps(color_data)
                .map_err(image_error)?;
            return Ok(true);
        }
        Ok(false)
    }
}

pub(super) fn image_error(error: ImageError) -> Error {
    CoreError::from(error).into()
}

impl Graphics {
    /// `options`で作る、描画先にできる画像の形式。
    pub(super) fn screen_format(&self, options: &GraphOptions) -> Result<DXGI_FORMAT, Error> {
        // `draw_valid`があるため、元の画像の形式は結果に影響しない。
        surfaces::tex_color_data(ColorData::ARGB8, options, |color_data, mip_map| {
            self.device
                .graph_support
                .supports(color_data, options, mip_map)
        })
        .ok()
        .and_then(|color_data| dxgi_format(color_data.into()))
        .ok_or(image_error(ImageError::UnsupportedFormat))
    }
}

impl GpuTexture {
    /// `surfaces`の画素を入れたテクスチャを作る。`setting`があれば、描画先にできるものにする。
    fn new(
        graphics: &Graphics,
        surfaces: &Surfaces,
        setting: Option<ScreenSetting>,
    ) -> Result<Self, Error> {
        let format =
            dxgi_format(surfaces.format).ok_or(image_error(ImageError::UnsupportedFormat))?;
        let mip_map_count = surfaces.mip_map_count;
        let mut bind = D3D11_BIND_SHADER_RESOURCE.0;
        let mut misc = 0;
        if mip_map_count > 1 && matches!(surfaces.format, TextureFormat::Normal(_)) {
            // 内容を変えた後に、小さいミップマップを作り直せるようにする。
            bind |= D3D11_BIND_RENDER_TARGET.0;
            misc |= D3D11_RESOURCE_MISC_GENERATE_MIPS.0;
        }
        if surfaces.cube_map {
            misc |= D3D11_RESOURCE_MISC_TEXTURECUBE.0;
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: surfaces.width,
            Height: surfaces.height,
            MipLevels: mip_map_count,
            ArraySize: if surfaces.cube_map {
                CUBE_MAP_SURFACE_NUM
            } else {
                1
            },
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: bind as u32,
            CPUAccessFlags: 0,
            MiscFlags: misc as u32,
        };
        let (texture, view, screen) = if let Some(screen) = setting {
            let desc = ScreenDesc {
                format,
                mip_map_count,
                cube_map: surfaces.cube_map,
                multi_sample: screen.multi_sample,
                z_buffer: screen.z_buffer,
            };
            let keeps_mip_maps = screen.keeps_mip_maps;
            let screen = create_screen(graphics, &desc, surfaces)?;
            if keeps_mip_maps {
                screen.keep_mip_maps();
            }
            let view = required(screen.shader_view.clone(), "CreateShaderResourceView")
                .map_err(GraphicsError::from)?;
            (screen.texture.clone(), view, Some(screen))
        } else {
            let (texture, view) =
                create_texture(graphics, &desc, surfaces).map_err(GraphicsError::from)?;
            (texture, view, None)
        };
        Ok(Self {
            texture,
            view,
            screen,
        })
    }
}

impl GraphTexture {
    pub(super) fn new(
        graphics: &Graphics,
        surfaces: &Surfaces,
        options: &GraphOptions,
    ) -> Result<Self, Error> {
        let setting = options.draw_valid.as_ref().map(|screen| ScreenSetting {
            multi_sample: screen.multi_sample,
            z_buffer: screen.z_buffer,
            keeps_mip_maps: false,
        });
        let gpu = GpuTexture::new(graphics, surfaces, setting)?;
        Ok(Self {
            gpu: RefCell::new(Some(Rc::new(gpu))),
            format: surfaces.format,
            width: surfaces.width,
            height: surfaces.height,
            mip_map_count: surfaces.mip_map_count,
            transparency: surfaces.transparency,
            cube_map: surfaces.cube_map,
            screen_setting: Cell::new(setting),
            contents: RefCell::default(),
        })
    }

    /// 利用者が作った`texture`の、最も大きいミップマップを使う。`texture`は、`graphics`のデバイスで作った、`format`の形式の、
    /// 面とサンプルが1つのものでなければならない。
    pub(super) fn from_d3d11(
        graphics: &Graphics,
        texture: &ID3D11Texture2D,
        format: TextureFormat,
        (width, height): (u32, u32),
        transparency: Option<Transparency>,
    ) -> Result<Self, GraphicsError> {
        let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: dxgi_format(format).unwrap_or_default(),
            ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_SRV {
                    MostDetailedMip: 0,
                    MipLevels: 1,
                },
            },
        };
        let mut view = None;
        // SAFETY: `desc`は、必ずある最も大きいミップマップを指し、`view`は書き込み可能である。
        // シェーダーから参照できないテクスチャでは、`Error`になる。
        unsafe {
            (graphics.device.device)
                .CreateShaderResourceView(texture, Some(&desc), Some(&mut view))
                .os("CreateShaderResourceView")?;
        }
        let gpu = GpuTexture {
            texture: texture.clone(),
            view: required(view, "CreateShaderResourceView")?,
            screen: None,
        };
        Ok(Self {
            gpu: RefCell::new(Some(Rc::new(gpu))),
            format,
            width,
            height,
            mip_map_count: 1,
            transparency,
            cube_map: false,
            screen_setting: Cell::new(None),
            contents: RefCell::default(),
        })
    }

    /// デバイスに属する部分を返す。借用を残さないように、共有の値を返す。
    ///
    /// 使う画像を、デバイスが失われたときにすべて捨てていれば、`Error`を返す。デバイスを作り直せていない間も
    /// 同じ`Error`になるので、先に`GraphicsState::get`で確かめる。
    pub(super) fn gpu(&self) -> Result<Rc<GpuTexture>, GraphicsError> {
        let gpu = self.gpu.borrow().clone();
        gpu.ok_or(GraphicsError::GraphDeleted)
    }

    /// 描画先にできるテクスチャか。
    fn is_screen(&self) -> bool {
        self.screen_setting.get().is_some()
    }

    /// 描画先にできるテクスチャなら、描画先としての資源を返す。
    pub(super) fn screen(&self) -> Result<Option<Screen>, GraphicsError> {
        Ok(self.gpu()?.screen.clone())
    }

    /// デバイスに属する部分を手放す。作り直すときのために、描画先の今の設定を覚えておく。
    pub(super) fn release_device(&self) {
        let Some(gpu) = self.gpu.take() else { return };
        if let (Some(setting), Some(screen)) = (self.screen_setting.get(), &gpu.screen) {
            self.screen_setting.set(Some(ScreenSetting {
                z_buffer: screen.z_buffer_bit_depth(),
                keeps_mip_maps: screen.keeps_mip_maps(),
                ..setting
            }));
        }
    }

    /// 手放した部分があれば、`graphics`のデバイスで作り直す。内容は、すべての成分が0になる。
    pub(super) fn restore_device(&self, graphics: &Graphics) -> Result<(), Error> {
        if self.gpu.borrow().is_some() {
            return Ok(());
        }
        let surfaces = Surfaces::zero(
            self.format,
            (self.width, self.height),
            self.mip_map_count,
            self.cube_map,
        )
        .map_err(image_error)?;
        let gpu = GpuTexture::new(graphics, &surfaces, self.screen_setting.get())?;
        self.gpu.replace(Some(Rc::new(gpu)));
        Ok(())
    }

    /// すべての成分が0のテクスチャを作る。
    pub(super) fn empty(
        graphics: &Graphics,
        width: u32,
        height: u32,
        options: &GraphOptions,
    ) -> Result<Self, Error> {
        let surfaces = (graphics.device.graph_support).empty_surfaces(width, height, options)?;
        Self::new(graphics, &surfaces, options)
    }

    /// `data`の画素を入れたテクスチャを作る。
    pub(super) fn from_data(
        graphics: &Graphics,
        data: GraphData,
        options: &GraphOptions,
    ) -> Result<Self, Error> {
        let surfaces = graphics.device.graph_support.surfaces(data, options)?;
        Self::new(graphics, &surfaces, options)
    }

    /// 同じ内容の、別のテクスチャを作る。描画先にできるテクスチャと、利用者のテクスチャでは呼べない。
    pub(super) fn duplicate(&self, graphics: &Graphics) -> Result<Self, GraphicsError> {
        assert!(!self.is_screen() && !self.cube_map);
        let source = &self.gpu()?.texture;
        let device = &graphics.device.device;
        let contents = self.contents.borrow().clone();
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        let mut texture = None;
        let mut view = None;
        // SAFETY: `desc`、`texture`、`view`は書き込み可能である。
        // 作るテクスチャは、`source`と同じデバイスにあり、大きさ、形式、ミップマップの数が等しい。
        // `source`は、シェーダーから参照できる設定で作ったため、同じ設定のテクスチャにビューを作れる。
        unsafe {
            source.GetDesc(&mut desc);
            device
                .CreateTexture2D(&desc, None, Some(&mut texture))
                .os("CreateTexture2D")?;
            let texture = required(texture, "CreateTexture2D")?;
            graphics.context().CopyResource(&texture, source);
            device
                .CreateShaderResourceView(&texture, None, Some(&mut view))
                .os("CreateShaderResourceView")?;
            let gpu = GpuTexture {
                texture,
                view: required(view, "CreateShaderResourceView")?,
                screen: None,
            };
            Ok(Self {
                gpu: RefCell::new(Some(Rc::new(gpu))),
                screen_setting: Cell::new(None),
                contents: RefCell::new(contents),
                ..*self
            })
        }
    }

    pub(super) fn rect(&self) -> Rect {
        Rect::new(0, 0, self.width as i32, self.height as i32)
    }

    pub(super) fn check_not_cube_map(&self) -> Result<(), CoreError> {
        if self.cube_map {
            let reason = "キューブマップは、描画する画像には使えません";
            return Err(CoreError::invalid_argument("graph", reason));
        }
        Ok(())
    }

    /// 三角形に貼って描けない画像なら、`Error`を返す。
    pub(super) fn check_drawable(&self, graphics: &Graphics) -> Result<(), Error> {
        self.check_not_cube_map()?;
        Ok(graphics.check_not_draw_screen(self)?)
    }

    /// テクスチャの全体。
    fn area(&self) -> GraphArea {
        GraphArea {
            x: 0.0,
            y: 0.0,
            width: self.width as f32,
            height: self.height as f32,
            pixels: self.rect(),
        }
    }

    fn surface_num(&self) -> u32 {
        if self.cube_map {
            CUBE_MAP_SURFACE_NUM
        } else {
            1
        }
    }

    /// `surfaces`の`src`からの範囲の画素を、すべての面の`rect`に書き込む。
    /// すべて書き込んだ後に、`finish`を呼ぶ必要があるかを返す。
    ///
    /// `surfaces`は、`Surfaces::for_texture`でこのテクスチャの形式にしたもので、面の数が等しくなければならない。
    /// 先に`Graphics::render_vertex`を呼ぶ。
    pub(super) fn transfer(
        &self,
        graphics: &Graphics,
        surfaces: &Surfaces,
        src: (u32, u32),
        rect: Rect,
    ) -> Result<bool, Error> {
        let src_rect = Rect::new(0, 0, surfaces.width as i32, surfaces.height as i32);
        let whole = src == (0, 0) && rect == self.rect() && rect == src_rect;
        // 描画先にできる画像の小さいミップマップは、渡された画素を使わず、`Screen::resolve`に任せる。
        let has_mip_maps = self.mip_map_count == 1
            || !self.is_screen() && surfaces.mip_map_count >= self.mip_map_count;
        let level = |surface: u32, mip_map: u32| {
            let (data, pitch) =
                &surfaces.levels[(surface * surfaces.mip_map_count + mip_map) as usize];
            (data.as_slice(), *pitch)
        };
        if whole && has_mip_maps {
            for surface in 0..self.surface_num() {
                for mip_map in 0..self.mip_map_count {
                    self.update(graphics, (surface, mip_map), None, level(surface, mip_map))?;
                }
            }
            self.copy_to_screen(graphics, rect)?;
            return Ok(self.is_screen());
        }
        // 圧縮形式では、残りのミップマップを作り直せない。
        let TextureFormat::Normal(color_data) = self.format else {
            return Err(image_error(ImageError::UnsupportedFormat));
        };
        for surface in 0..self.surface_num() {
            let (data, pitch) = level(surface, 0);
            let start = src.1 as usize * pitch + src.0 as usize * color_data.pixel_byte();
            self.update(graphics, (surface, 0), Some(rect), (&data[start..], pitch))?;
        }
        self.copy_to_screen(graphics, rect)?;
        Ok(self.is_screen() || self.mip_map_count > 1)
    }

    /// 読むためのテクスチャの`rect`の内容を、マルチサンプルで描くテクスチャに写す。
    fn copy_to_screen(&self, graphics: &Graphics, rect: Rect) -> Result<(), GraphicsError> {
        let gpu = self.gpu()?;
        let Some(screen) = (gpu.screen.as_ref()).filter(|screen| screen.is_multi_sample()) else {
            return Ok(());
        };
        let size = (self.width, self.height);
        let position = (rect.left, rect.top);
        graphics
            .batch
            .copy(&graphics.device, screen, position, &gpu.view, size, rect)
    }

    /// 最も大きい画像への書き込みを、残りのミップマップに反映する。圧縮形式では、ミップマップを持たないテクスチャで呼ぶ。
    pub(super) fn finish(&self, graphics: &Graphics) -> Result<(), GraphicsError> {
        let gpu = self.gpu()?;
        if let Some(screen) = &gpu.screen {
            screen.resolve(&graphics.device);
        } else if self.mip_map_count > 1 {
            // SAFETY: ミップマップを持つ圧縮していないテクスチャは、`GenerateMips`を使える設定で作った。
            unsafe { graphics.context().GenerateMips(&gpu.view) };
        }
        Ok(())
    }

    /// `rect`の範囲に、テクスチャと同じ形式で同じ大きさの`image`を書き込む。
    ///
    /// 先に呼ばれた描画を待たないため、`rect`は、まだ描いていない描画に使われていない範囲でなければならない。
    /// ミップマップと、描画先としての画面には反映しない。
    pub(super) fn write_unused(
        &self,
        graphics: &Graphics,
        rect: Rect,
        image: &BaseImage,
    ) -> Result<(), GraphicsError> {
        assert_eq!(self.format, TextureFormat::Normal(image.color_data()));
        assert_eq!(
            (rect.width(), rect.height()),
            (image.width(), image.height())
        );
        let data = (image.data(), image.pitch());
        self.update(graphics, (0, 0), Some(rect), data)
    }

    /// 1つの面の1つのミップマップに、`data`を書き込む。`rect`が`None`なら、全体に書き込む。
    /// `data`は、画素のデータと、1行(圧縮形式ではブロックの1行)のバイト数の組。
    fn update(
        &self,
        graphics: &Graphics,
        (surface, mip_map): (u32, u32),
        rect: Option<Rect>,
        (data, pitch): (&[u8], usize),
    ) -> Result<(), GraphicsError> {
        let gpu = self.gpu()?;
        let (width, height) = match rect {
            Some(rect) => (rect.width(), rect.height()),
            None => (
                (self.width >> mip_map).max(1),
                (self.height >> mip_map).max(1),
            ),
        };
        let (row_byte, row_num) = match self.format {
            TextureFormat::Normal(color_data) => {
                (width as usize * color_data.pixel_byte(), height as usize)
            }
            TextureFormat::Compressed(format) => (
                width.div_ceil(4) as usize * format.block_byte(),
                height.div_ceil(4) as usize,
            ),
        };
        assert!(surface < self.surface_num() && mip_map < self.mip_map_count);
        assert!(rect.is_none_or(|rect| mip_map == 0 && self.rect().contains_rect(rect)));
        assert!(row_byte <= pitch && pitch * (row_num - 1) + row_byte <= data.len());
        let region = rect.map(d3d11_box);
        // SAFETY: 面とミップマップはテクスチャにあり、書き込む領域はその内側にある。
        // `data`は、`pitch`バイトごとに、領域のすべての行を持つ。
        // `gpu.texture`は、必ずマルチサンプルでない`USAGE_DEFAULT`のテクスチャである。
        unsafe {
            graphics.context().UpdateSubresource(
                &gpu.texture,
                surface * self.mip_map_count + mip_map,
                region.as_ref().map(std::ptr::from_ref),
                data.as_ptr().cast(),
                pitch as u32,
                0,
            );
        }
        Ok(())
    }

    /// 先に呼ばれた描画を済ませ、最初の面の`rect`の画素を読み込む。
    /// `rect`は空でなく、テクスチャの内側になければならない。
    pub(super) fn read(&self, graphics: &Graphics, rect: Rect) -> Result<BaseImage, Error> {
        let TextureFormat::Normal(color_data) = self.format else {
            return Err(image_error(ImageError::UnsupportedFormat));
        };
        self.prepare_read(graphics)?;
        read_texture(graphics, &self.gpu()?.texture, 0, rect, color_data)
    }

    /// 先に呼ばれた描画を済ませ、すべての面とミップマップの画素を読み込む。
    pub(super) fn read_all(&self, graphics: &Graphics) -> Result<TextureImage, Error> {
        let TextureFormat::Normal(color_data) = self.format else {
            return Err(image_error(ImageError::UnsupportedFormat));
        };
        self.prepare_read(graphics)?;
        let gpu = self.gpu()?;
        let (width, height, mip_map_count) = (self.width, self.height, self.mip_map_count);
        let bytes =
            TextureImage::data_size(self.format, width, height, mip_map_count, self.cube_map)
                .map_err(image_error)?;
        let mut data = Vec::new();
        data.try_reserve_exact(bytes)
            .map_err(|_| image_error(ImageError::OutOfMemory { bytes }))?;
        for subresource in 0..self.surface_num() * mip_map_count {
            let mip_map = subresource % mip_map_count;
            let (width, height) = ((width >> mip_map).max(1), (height >> mip_map).max(1));
            let rect = Rect::new(0, 0, width as i32, height as i32);
            let image = read_texture(graphics, &gpu.texture, subresource, rect, color_data)?;
            for row in image.rows() {
                data.extend_from_slice(row);
            }
        }
        TextureImage::new(
            self.format,
            width,
            height,
            mip_map_count,
            self.cube_map,
            data,
        )
        .map_err(image_error)
    }

    /// 先に呼ばれた描画を済ませ、描いた内容を`texture`に反映する。
    fn prepare_read(&self, graphics: &Graphics) -> Result<(), GraphicsError> {
        graphics.render_vertex()?;
        if let Some(screen) = &self.gpu()?.screen {
            // 現在の描画先なら、まだ反映していない内容がある。
            screen.resolve(&graphics.device);
        }
        Ok(())
    }

    /// すべての面の`rect`を`color`で塗る。`rect`は空でなく、テクスチャの内側になければならない。
    pub(super) fn fill_rect(
        &self,
        graphics: &Graphics,
        rect: Rect,
        color: ColorU8,
    ) -> Result<(), Error> {
        let TextureFormat::Normal(color_data) = self.format else {
            return Err(image_error(ImageError::UnsupportedFormat));
        };
        let mut image =
            BaseImage::new(rect.width(), rect.height(), color_data).map_err(image_error)?;
        image.fill(color);
        self.write(graphics, self.surface_num(), rect, &image)
    }

    /// 先頭から`surface_num`個の面の`rect`に、テクスチャと同じ形式で、`rect`と同じ大きさの`image`を書き込む。
    /// `rect`は、テクスチャの内側になければならない。
    pub(super) fn write(
        &self,
        graphics: &Graphics,
        surface_num: u32,
        rect: Rect,
        image: &BaseImage,
    ) -> Result<(), Error> {
        assert_eq!(self.format, TextureFormat::Normal(image.color_data()));
        // このテクスチャを使う、先に呼ばれた描画を済ませる。
        graphics.render_vertex()?;
        for surface in 0..surface_num {
            let data = (image.data(), image.pitch());
            self.update(graphics, (surface, 0), Some(rect), data)?;
        }
        self.copy_to_screen(graphics, rect)?;
        Ok(self.finish(graphics)?)
    }
}

/// `texture`の`subresource`番目の部分(面の番号×ミップマップの数+ミップマップの番号)から、`rect`の画素を読み込む。
///
/// `texture`はマルチサンプルでない`color_data`の形式で、`rect`は空でなく、その部分の内側になければならない。
/// 先に描いたものを`texture`に反映しておく。
pub(super) fn read_texture(
    graphics: &Graphics,
    texture: &ID3D11Texture2D,
    subresource: u32,
    rect: Rect,
    color_data: ColorData,
) -> Result<BaseImage, Error> {
    let mut image = BaseImage::new(rect.width(), rect.height(), color_data).map_err(image_error)?;
    copy_texture(graphics, texture, subresource, rect, &mut image).map_err(GraphicsError::from)?;
    Ok(image)
}

/// `read_texture`の処理。`image`は、`rect`と同じ大きさでなければならない。
fn copy_texture(
    graphics: &Graphics,
    texture: &ID3D11Texture2D,
    subresource: u32,
    rect: Rect,
    image: &mut BaseImage,
) -> Result<(), OsError> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `desc`は書き込み可能である。
    unsafe { texture.GetDesc(&mut desc) };
    let mip_map = subresource % desc.MipLevels;
    let (width, height) = (
        (desc.Width >> mip_map).max(1),
        (desc.Height >> mip_map).max(1),
    );
    assert!(subresource < desc.MipLevels * desc.ArraySize && desc.SampleDesc.Count == 1);
    assert!(Rect::new(0, 0, width as i32, height as i32).contains_rect(rect));
    assert_eq!(dxgi_format(image.color_data().into()), Some(desc.Format));
    assert_eq!(
        (image.width(), image.height()),
        (rect.width(), rect.height())
    );
    let desc = D3D11_TEXTURE2D_DESC {
        Width: rect.width(),
        Height: rect.height(),
        MipLevels: 1,
        ArraySize: 1,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
        ..desc
    };
    let context = graphics.context();
    let region = d3d11_box(rect);
    graphics.device.check("Map")?;
    let mut staging = None;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: `desc`は有効で、`staging`と`mapped`は書き込み可能である。
    // コピーする領域は、テクスチャの`subresource`番目の部分の内側にあり、同じデバイスで作った`staging`の全体と
    // 同じ大きさと形式である。
    // `Map`が成功してから`Unmap`まで、`pData`から`RowPitch`ごとに、各行の画素を読める。
    unsafe {
        graphics
            .device
            .device
            .CreateTexture2D(&desc, None, Some(&mut staging))
            .os("CreateTexture2D")?;
        let staging = required(staging, "CreateTexture2D")?;
        let source = Some(std::ptr::from_ref(&region));
        context.CopySubresourceRegion(&staging, 0, 0, 0, 0, texture, subresource, source);
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .os("Map")?;
        for (y, row) in image.rows_mut().enumerate() {
            let src = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
            row.copy_from_slice(std::slice::from_raw_parts(src, row.len()));
        }
        context.Unmap(&staging, 0);
    }
    Ok(())
}

fn d3d11_box(rect: Rect) -> D3D11_BOX {
    D3D11_BOX {
        left: rect.left as u32,
        top: rect.top as u32,
        front: 0,
        right: rect.right as u32,
        bottom: rect.bottom as u32,
        back: 1,
    }
}

impl GraphResource {
    /// 画像の大きさ。小数は切り捨てる。
    pub(super) fn size(&self) -> (u32, u32) {
        let rect = self.area.pixels;
        (rect.width(), rect.height())
    }

    pub(super) fn uses_whole_texture(&self) -> bool {
        self.area == self.texture.area()
    }

    /// 描画先にできる画像か。
    pub(super) fn is_draw_valid(&self) -> bool {
        self.uses_whole_texture() && self.texture.is_screen()
    }
}

impl Graph {
    /// 2Dの描画に使う画像の大きさ。キューブマップなら`Error`を返す。
    pub(crate) fn drawable_size(&self, inner: &Inner) -> Result<(u32, u32), Error> {
        let graph = self.get(inner)?;
        graph.texture.check_not_cube_map()?;
        Ok(graph.size())
    }

    /// `texture`の`area`の部分を使う画像を作る。
    pub(super) fn new(
        inner: &Inner,
        texture: Rc<GraphTexture>,
        area: GraphArea,
        file_path: Option<Rc<Path>>,
    ) -> Self {
        Self(Handle::new(
            inner,
            GraphResource {
                texture,
                area,
                file_path: RefCell::new(file_path),
                lost_flag: RefCell::default(),
                deletes_on_device_lost: Cell::default(),
                deleted: Cell::default(),
            },
        ))
    }

    /// `texture`の全体を使う画像を作る。
    pub(super) fn from_texture(
        inner: &Inner,
        texture: GraphTexture,
        file_path: Option<Rc<Path>>,
    ) -> Self {
        let area = texture.area();
        Self::new(inner, Rc::new(texture), area, file_path)
    }

    /// 資源を返す。デバイスが失われたときに捨てた画像なら`Error`を返す。
    pub(super) fn get(&self, inner: &Inner) -> Result<&GraphResource, Error> {
        let resource = self.0.get(inner)?;
        if resource.deleted.get() {
            return Err(GraphicsError::GraphDeleted.into());
        }
        Ok(resource)
    }

    /// デバイスが失われたときに捨てたか。
    pub(crate) fn is_deleted(&self) -> bool {
        self.resource().deleted.get()
    }

    /// アルファを不透明度として使う画像か。
    pub(crate) fn has_alpha_channel(&self) -> bool {
        self.resource().texture.transparency == Some(Transparency::AlphaChannel)
    }

    /// 所有者を確かめた画像の資源を返す。
    pub(super) fn resource(&self) -> &GraphResource {
        self.0.resource()
    }

    /// 描画先にできる画像なら、描画先としての資源を返す。テクスチャの一部だけを使う画像は、描画先にできない。
    pub(super) fn screen(&self, inner: &Inner) -> Result<Option<Screen>, Error> {
        let resource = self.get(inner)?;
        if !resource.is_draw_valid() {
            return Ok(None);
        }
        if resource.texture.gpu.borrow().is_none() {
            // デバイスを作り直せていなければ、そのことを伝える。
            inner.graphics.get()?;
        }
        Ok(resource.texture.screen()?)
    }

    /// 画像の全体を`image`に書き換える。`image`は、画像と同じ大きさでなければならない。
    ///
    /// 圧縮形式の画像と、テクスチャの一部を使う画像では呼べない。
    pub(crate) fn write_whole(&self, inner: &Inner, image: &BaseImage) -> Result<(), Error> {
        let texture = &self.get(inner)?.texture;
        let graphics = inner.graphics.get()?;
        let TextureFormat::Normal(color_data) = texture.format else {
            unreachable!("圧縮形式の画像は書き換えられない");
        };
        if image.color_data() == color_data {
            return texture.write(&graphics, 1, texture.rect(), image);
        }
        let mut converted = BaseImage::new(image.width(), image.height(), color_data)?;
        image.blt(&mut converted, 0, 0);
        texture.write(&graphics, 1, texture.rect(), &converted)
    }

    #[cfg(feature = "testing")]
    pub(crate) fn texture(&self, inner: &Inner) -> Result<(ID3D11Texture2D, TextureFormat), Error> {
        let texture = &self.get(inner)?.texture;
        Ok((texture.gpu()?.texture.clone(), texture.format))
    }
}

/// `surfaces`の画素を入れたテクスチャを作る。
/// `desc`の大きさ、形式、面の数、ミップマップの数は、`surfaces`に合わせる。
fn create_texture(
    graphics: &Graphics,
    desc: &D3D11_TEXTURE2D_DESC,
    surfaces: &Surfaces,
) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView), OsError> {
    let data: Vec<_> = surfaces
        .levels
        .iter()
        .map(|(data, pitch)| D3D11_SUBRESOURCE_DATA {
            pSysMem: data.as_ptr().cast(),
            SysMemPitch: *pitch as u32,
            SysMemSlicePitch: 0,
        })
        .collect();
    let view_desc = surfaces
        .cube_map
        .then_some(D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: desc.Format,
            ViewDimension: D3D_SRV_DIMENSION_TEXTURECUBE,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                TextureCube: D3D11_TEXCUBE_SRV {
                    MostDetailedMip: 0,
                    MipLevels: desc.MipLevels,
                },
            },
        });
    graphics.device.check("CreateTexture2D")?;
    let device = &graphics.device.device;
    let mut texture = None;
    let mut view = None;
    // SAFETY: `data`は、面とミップマップの数の積だけの要素を持つ。それが指す画素は、`Surfaces`が`desc`の大きさと形式で
    // 用意したもので、呼び出しの間有効である。
    // ビューは、同じデバイスで作り、シェーダーから参照できる設定にしたテクスチャに作る。
    // `view_desc`は、キューブマップとして作ったテクスチャの、すべてのミップマップを指す。
    unsafe {
        device
            .CreateTexture2D(desc, Some(data.as_ptr()), Some(&mut texture))
            .os("CreateTexture2D")?;
        let texture = required(texture, "CreateTexture2D")?;
        device
            .CreateShaderResourceView(
                &texture,
                view_desc.as_ref().map(std::ptr::from_ref),
                Some(&mut view),
            )
            .os("CreateShaderResourceView")?;
        Ok((texture, required(view, "CreateShaderResourceView")?))
    }
}

/// `surfaces`の画素を入れた描画先を作る。小さいミップマップは、最も大きいものから作る。
fn create_screen(
    graphics: &Graphics,
    desc: &ScreenDesc,
    surfaces: &Surfaces,
) -> Result<Screen, GraphicsError> {
    let device = &graphics.device;
    let screen = Screen::new(device, surfaces.width, surfaces.height, desc)?;
    // 描画先にできる画像の`levels`には、面ごとに、最も大きいミップマップだけがある。
    for (surface, (data, pitch)) in surfaces.levels.iter().enumerate() {
        // SAFETY: `surface`は、テクスチャの面の数より小さい。`data`は、`Surfaces`がテクスチャの大きさと形式で用意した。
        unsafe {
            device.context.UpdateSubresource(
                &screen.texture,
                surface as u32 * desc.mip_map_count,
                None,
                data.as_ptr().cast(),
                *pitch as u32,
                0,
            );
        }
    }
    graphics.render_vertex()?;
    if screen.is_multi_sample()
        && let Some(view) = &screen.shader_view
    {
        let size = screen.size();
        let all = Rect::new(0, 0, size.0 as i32, size.1 as i32);
        graphics
            .batch
            .copy(device, &screen, (0, 0), view, size, all)?;
    }
    screen.resolve(device);
    Ok(screen)
}

/// 画像ハンドルの関数です。
///
/// 描画を使わない設定では、[`GraphicsError::Disabled`]を返します。
/// 終了した[`Dx`]や別の[`Dx`]で作った[`Graph`]を渡すと、[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// 透明な黒で塗った画像を作ります。`MakeGraph`に当たります。
    ///
    /// アルファは、[`Dx::draw_graph`]で説明する「アルファを持たない画像」と同じように使います。
    ///
    /// # Errors
    ///
    /// - 幅か高さが0のときと、デバイスの上限(機能レベル11では16384)を超えるとき: [`ImageError::InvalidSize`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 画像を作れないとき: [`Error::Graphics`]
    pub fn make_graph(&self, width: u32, height: u32) -> Result<Graph, Error> {
        self.make_graph_with_options(width, height, &GraphOptions::default())
    }

    /// 設定を指定して、すべての成分が0の画像を作ります。`MakeGraph`に当たります。
    ///
    /// アルファを不透明度として使う画像にするには、[`GraphOptions::alpha_channel`]を`true`にします。
    /// `false`なら、[`Dx::make_graph`]と同じように使います。このとき、[`GraphOptions::trans_color`]が
    /// [`TransColor::None`](crate::TransColor::None)なら、アルファを使わない不透明な画像になります。
    /// ほかに使う設定は、`blend_graph`、`color_bit_depth`、`cube_map`、`draw_valid`です。
    /// `trans_color`の色と、`trans_color_graph`、`premul_alpha`、`alpha_image_load`、`reverse`は使いません。
    ///
    /// # Errors
    ///
    /// - キューブマップで、幅と高さが違うとき: [`ImageError::InvalidSize`]
    /// - 描画先にできる画像で、ミップマップの数が0か、大きさに対して多すぎるとき: [`ImageError::InvalidMipMapCount`]
    /// - 描画先にできる画像で、使える形式がないとき: [`ImageError::UnsupportedFormat`]
    /// - ほかは、[`Dx::make_graph`]と同じです。
    #[doc(alias = "CreateDXGraph")]
    pub fn make_graph_with_options(
        &self,
        width: u32,
        height: u32,
        options: &GraphOptions,
    ) -> Result<Graph, Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        let texture = GraphTexture::empty(&graphics, width, height, options)?;
        Ok(Graph::from_texture(inner, texture, None))
    }

    /// 画像ファイルを読み込みます。`LoadGraph`に当たります。
    ///
    /// 名前の拡張子の前に`_a`を付けたファイルがあれば、アルファマスクとして読み込み、赤の成分をアルファにします。
    /// `player.bmp`なら`player_a.bmp`です。アルファマスクがあれば、ミップマップは使いません。
    ///
    /// アルファもアルファマスクもない画像では、黒(0, 0, 0)の画素を透過色として扱います。
    /// 成分ごとの大きさが同じ形式([`ColorData::Channels`])の画像では、透過色を使いません。
    /// キューブマップは、最初の面だけを使います。
    /// これらの扱いを変えるには、[`Dx::load_graph_with_options`]を使います。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let player = dx.load_graph("player.bmp")?;
    /// while dx.process_message()? {
    ///     dx.clear_draw_screen()?;
    ///     dx.draw_graph(100, 50, &player, true)?;
    ///     dx.screen_flip()?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 画像ファイルかアルファマスクを読めないとき: [`Dx::create_graph_image_plus_alpha`]と同じエラー
    /// - 画像がデバイスの上限(機能レベル11では16384)より大きいとき: [`ImageError::InvalidSize`]
    /// - アルファマスクと画像の大きさが違うとき: [`CoreError::InvalidArgument`]
    /// - BC7の画像で、幅か高さが4の倍数でないときと、アルファマスクがあるとき: [`ImageError::UnsupportedFormat`]
    /// - 画像を作れないとき: [`Error::Graphics`]
    #[doc(alias = "LoadGraphWithStrLen")]
    #[doc(alias = "LoadBmpToGraph")]
    #[doc(alias = "LoadBmpToGraphWithStrLen")]
    pub fn load_graph(&self, path: impl AsRef<Path>) -> Result<Graph, Error> {
        self.load_graph_with_options(path, &GraphOptions::default())
    }

    /// 設定を指定して、画像ファイルを読み込みます。`LoadGraph`に当たります。
    ///
    /// 左右を反転するには[`GraphOptions::reverse`]を、ブレンド画像にするには[`GraphOptions::blend_graph`]を使います。
    /// 設定の効果は[`GraphOptions`]を、ほかの点は[`Dx::load_graph`]を参照してください。
    ///
    /// # Errors
    ///
    /// - キューブマップを作る設定で、画像がキューブマップでないとき: [`ImageError::SurfaceNotFound`]
    /// - キューブマップを作る設定で、面が正方形でないとき: [`ImageError::InvalidSize`]
    /// - BC7の画像で、`blend_graph`、`premul_alpha`、`trans_color_graph`、`reverse`、`draw_valid`のために展開が必要なとき:
    ///   [`ImageError::UnsupportedFormat`]
    /// - `draw_valid`の設定で画像を作れないとき: [`Dx::make_graph_with_options`]と同じエラー
    /// - ほかは、[`Dx::load_graph`]と同じです。
    pub fn load_graph_with_options(
        &self,
        path: impl AsRef<Path>,
        options: &GraphOptions,
    ) -> Result<Graph, Error> {
        self.create_graph(path.as_ref(), options)
    }

    /// 作られている画像の数を返します。`GetGraphNum`に当たります。
    ///
    /// 複製した[`Graph`]は、合わせて1つと数えます。1つのテクスチャを分けて使う画像は、それぞれ数えます。
    pub fn graph_num(&self) -> usize {
        self.handle_num(HandleType::Graph)
    }

    /// 画像の幅と高さを返します。`GetGraphSize`に当たります。
    ///
    /// 小数の大きさで分割した画像では、小数を切り捨てます。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で作った画像のとき、[`Error::HandleOwnerMismatch`]を返します。
    pub fn graph_size(&self, graph: &Graph) -> Result<(u32, u32), Error> {
        Ok(graph.get(self.enter())?.size())
    }

    /// 画像の幅と高さを、小数で返します。`GetGraphSizeF`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    pub fn graph_size_f(&self, graph: &Graph) -> Result<(f32, f32), Error> {
        let area = graph.get(self.enter())?.area;
        Ok((area.width, area.height))
    }

    /// 画像に使っているテクスチャの幅と高さを返します。`GetGraphTextureSize`に当たります。
    ///
    /// 別の画像の一部を使う画像では、元の画像の大きさです。ほかの画像では、[`Dx::graph_size`]と同じ値です。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    pub fn graph_texture_size(&self, graph: &Graph) -> Result<(u32, u32), Error> {
        let texture = &graph.get(self.enter())?.texture;
        Ok((texture.width, texture.height))
    }

    /// 画像が、テクスチャのどの部分を使っているかを返します。`GetGraphUseBaseGraphArea`に当たります。
    ///
    /// 小数の位置や大きさで分割した画像では、位置と大きさの小数を切り捨てます。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    pub fn graph_use_base_graph_area(&self, graph: &Graph) -> Result<Rect, Error> {
        Ok(graph.get(self.enter())?.area.pixels)
    }

    /// ミップマップの数を返します。`GetGraphMipmapCount`に当たります。最も大きい画像も数えるため、1以上です。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    pub fn graph_mipmap_count(&self, graph: &Graph) -> Result<u32, Error> {
        Ok(graph.get(self.enter())?.texture.mip_map_count)
    }

    /// 画像を読み込んだファイルのフルパスを返します。`GetGraphFilePath`に当たります。
    ///
    /// ファイルから読み込んだ画像でなければ、`None`を返します。別の画像の一部を使う画像では、作ったときの、元の画像のファイルです。
    /// [`Dx::re_create_graph`]などで作り直した画像では、そのとき読み込んだファイルです。
    /// フルパスに変換できない名前で読み込んだ画像では、その名前を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    pub fn graph_file_path(&self, graph: &Graph) -> Result<Option<PathBuf>, Error> {
        let path = graph.get(self.enter())?.file_path.borrow();
        Ok(path.as_deref().map(Path::to_owned))
    }

    /// 画像に使っているテクスチャの、画素の形式を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    #[doc(alias = "GetTexColorData3")]
    pub fn graph_texture_format(&self, graph: &Graph) -> Result<TextureFormat, Error> {
        Ok(graph.get(self.enter())?.texture.format)
    }

    /// `source`の形式の画像を`options`の設定で読み込むときの、テクスチャの画素の形式を返します。
    /// `GetTexColorData`に当たります。
    ///
    /// アルファマスクとミップマップは、ないものとします。圧縮形式の画像を展開するときは、`source`を
    /// [`ColorData::ARGB8`]にします。
    /// 作った画像の形式は、[`Dx::graph_texture_format`]で得られます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{ColorData, GraphColorBitDepth, GraphOptions};
    ///
    /// let options = GraphOptions {
    ///     color_bit_depth: GraphColorBitDepth::Bit16,
    ///     ..Default::default()
    /// };
    /// // 16ビットのテクスチャを扱えるデバイスでは、`ColorData::ARGB4`になる。
    /// let color_data = dx.tex_color_data(ColorData::ARGB8, &options)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のとき、[`GraphicsError::Disabled`]を返します。
    #[doc(alias = "GetTexColorData")]
    #[doc(alias = "GetTexColorData2")]
    #[doc(alias = "GetTexFormatIndex")]
    pub fn tex_color_data(
        &self,
        source: ColorData,
        options: &GraphOptions,
    ) -> Result<ColorData, Error> {
        let graphics = self.enter().graphics.get()?;
        surfaces::tex_color_data(source, options, |color_data, mip_map| {
            (graphics.device.graph_support).supports(color_data, options, mip_map)
        })
        .map_err(image_error)
    }

    /// 作れる画像の、幅と高さの上限を返します。`GetMaxGraphTextureSize`に当たります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のとき、[`GraphicsError::Disabled`]を返します。
    pub fn max_graph_texture_size(&self) -> Result<(u32, u32), Error> {
        let graphics = self.enter().graphics.get()?;
        let size = max_texture_size(graphics.device.feature_level);
        Ok((size, size))
    }

    /// 画像の全体を、`color`で塗ります。`FillGraph`に当たります。アルファも`color`の値にします。
    ///
    /// ミップマップがあれば、作り直します。ただし、小さいミップマップを描画先にした画像では変わりません
    /// ([`ScreenOptions::mip_levels`](crate::ScreenOptions::mip_levels))。キューブマップでは、6つの面をすべて塗ります。
    /// 同じテクスチャを使うほかの画像では、重なる部分だけが変わります。
    ///
    /// # Errors
    ///
    /// - 圧縮形式の画像のとき: [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 描画を使わない設定のときと、先に呼んだ描画に失敗したとき: [`Error::Graphics`]。画像は塗りません。
    pub fn fill_graph(&self, graph: &Graph, color: ColorU8) -> Result<(), Error> {
        let (width, height) = self.graph_size(graph)?;
        let rect = Rect::new(0, 0, width as i32, height as i32);
        self.fill_rect_graph(graph, rect, color)
    }

    /// 画像のうち`rect`の内側を、`color`で塗ります。`FillRectGraph`に当たります。座標は、画像の左上が(0, 0)です。
    ///
    /// # Errors
    ///
    /// - `rect`が空か、画像からはみ出すとき: [`ImageError::InvalidRect`]
    /// - ほかは、[`Dx::fill_graph`]と同じです。
    pub fn fill_rect_graph(&self, graph: &Graph, rect: Rect, color: ColorU8) -> Result<(), Error> {
        let inner = self.enter();
        let resource = graph.get(inner)?;
        let graphics = inner.graphics.get()?;
        let area = resource.area.pixels;
        if !Rect::new(0, 0, area.width() as i32, area.height() as i32).contains_rect(rect) {
            return Err(image_error(ImageError::InvalidRect(rect)));
        }
        let rect = Rect::new(
            area.left + rect.left,
            area.top + rect.top,
            area.left + rect.right,
            area.top + rect.bottom,
        );
        resource.texture.fill_rect(&graphics, rect, color)
    }

    /// 画像を、左上が`(x, y)`になるように描きます。`DrawGraph`に当たります。
    ///
    /// `trans`は、画像の透過を有効にするかです。`false`なら、画像のアルファを使わず、不透明な画像として描きます。
    /// `true`なら、アルファを持つ画像では、アルファを不透明度として使います。
    /// アルファを持たない画像では、透過色の画素を描きません。
    ///
    /// 色は、[`Dx::set_draw_blend_mode`]と[`Dx::set_draw_bright`]などの設定で変わります。
    /// [`Dx::set_blend_graph`]で、別の画像を合成できます。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のとき、別の[`Dx`]の画像のとき、描画の資源を作れないときに、`Error`を返します。
    /// `graph`が、同じテクスチャを使う画像も含めて、現在の描画先か、[`Dx::set_render_target_to_shader`]の描画先のときは、
    /// [`GraphicsError::DrawScreenInUse`]を返します。
    /// `graph`がキューブマップのときは、[`CoreError::InvalidArgument`]を返します。
    /// 描画はまとめて行うため、先に呼んだ描画の失敗を返すことがあります。このときは、`graph`も描きません。
    pub fn draw_graph(&self, x: i32, y: i32, graph: &Graph, trans: bool) -> Result<(), Error> {
        self.draw_graph_at((x.into(), y.into()), graph, trans, true, None)
    }

    /// 画像を、左上が小数の座標`(x, y)`になるように描きます。`DrawGraphF`に当たります。
    ///
    /// [`Dx::set_draw_mode`]で[`DrawMode::Bilinear`](crate::DrawMode::Bilinear)を設定すると、
    /// 1画素より細かく動かせます。このとき、アルファを持たない画像も、`trans`が`true`なら透過色との境目を
    /// 滑らかに混ぜます。
    ///
    /// # Errors
    ///
    /// 座標が無限大か非数のときは、[`CoreError::InvalidArgument`]を返します。ほかは、[`Dx::draw_graph`]と同じです。
    pub fn draw_graph_f(&self, x: f32, y: f32, graph: &Graph, trans: bool) -> Result<(), Error> {
        self.draw_graph_at((x.into(), y.into()), graph, trans, false, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 機能レベルごとの大きさの上限() {
        // Microsoftの「Direct3D feature levels」の表の値。
        for (level, size) in [
            (FeatureLevel::Level9_1, 2048),
            (FeatureLevel::Level9_2, 2048),
            (FeatureLevel::Level9_3, 4096),
            (FeatureLevel::Level10_0, 8192),
            (FeatureLevel::Level10_1, 8192),
            (FeatureLevel::Level11_0, 16384),
            (FeatureLevel::Level11_1, 16384),
        ] {
            assert_eq!(max_texture_size(level), size);
        }
    }

    #[test]
    fn 機能レベルごとのキューブマップの大きさの上限() {
        // Microsoftの「Direct3D feature levels」の表の値。
        for (level, size) in [
            (FeatureLevel::Level9_1, 512),
            (FeatureLevel::Level9_2, 512),
            (FeatureLevel::Level9_3, 4096),
            (FeatureLevel::Level10_0, 8192),
            (FeatureLevel::Level10_1, 8192),
            (FeatureLevel::Level11_0, 16384),
            (FeatureLevel::Level11_1, 16384),
        ] {
            assert_eq!(max_cube_map_size(level), size);
        }
    }
}
