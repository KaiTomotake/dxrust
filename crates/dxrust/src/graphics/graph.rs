//! 画像ハンドルと、変形しない描画。

use std::{
    fmt,
    path::{Path, PathBuf},
};

use dxrust_core::{
    BaseImage,
    ChannelType,
    ColorData,
    ColorU8,
    CompressedFormat,
    Error as CoreError,
    ImageError,
    TextureFormat,
};
use windows::Win32::Graphics::{
    Direct3D::D3D_SRV_DIMENSION_TEXTURECUBE,
    Direct3D11::{
        D3D11_BIND_RENDER_TARGET,
        D3D11_BIND_SHADER_RESOURCE,
        D3D11_BOX,
        D3D11_FORMAT_SUPPORT_MIP_AUTOGEN,
        D3D11_FORMAT_SUPPORT_RENDER_TARGET,
        D3D11_FORMAT_SUPPORT_SHADER_SAMPLE,
        D3D11_FORMAT_SUPPORT_TEXTURE2D,
        D3D11_FORMAT_SUPPORT_TEXTURECUBE,
        D3D11_RESOURCE_MISC_GENERATE_MIPS,
        D3D11_RESOURCE_MISC_TEXTURECUBE,
        D3D11_SHADER_RESOURCE_VIEW_DESC,
        D3D11_SHADER_RESOURCE_VIEW_DESC_0,
        D3D11_SUBRESOURCE_DATA,
        D3D11_TEXCUBE_SRV,
        D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT,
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
    batch::rectangle,
    device::FeatureLevel,
    graph_options::GraphOptions,
    screen::{Screen, ScreenDesc},
    state::Transparency,
    surfaces::{self, CUBE_MAP_SURFACE_NUM, Surfaces},
};
use crate::{
    Dx,
    Error,
    GraphImage,
    GraphicsError,
    LoadImageOptions,
    Rect,
    app::Inner,
    error::{OsError, OsResultExt as _, required},
    handle::{Handle, HandleType, Resource},
};

/// 描画に使う画像です。DxLibのグラフィックハンドルに当たります。
///
/// [`Dx::load_graph`]か[`Dx::make_graph`]で作ります。複製すると、同じ画像を共有します。
/// すべての複製を破棄すると、画像を解放します。`DeleteGraph`に当たる関数はありません。
/// [`Dx::set_draw_screen`]か[`Dx::set_draw_z_buffer`]で設定した画像は、設定を変えるまで残ります。
/// 描いた直後に破棄しても、描画の結果は変わりません。
#[derive(Clone)]
#[doc(alias = "DeleteGraph")]
#[doc(alias = "InitGraph")]
pub struct Graph(Handle<GraphResource>);

impl fmt::Debug for Graph {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Graph").finish_non_exhaustive()
    }
}

/// 画像の資源。
pub(super) struct GraphResource {
    pub(super) texture: ID3D11Texture2D,
    pub(super) view: ID3D11ShaderResourceView,
    format: TextureFormat,
    pub(super) width: u32,
    pub(super) height: u32,
    mip_map_count: u32,
    /// アルファを使わない画像では`None`。
    pub(super) transparency: Option<Transparency>,
    pub(super) cube_map: bool,
    /// 描画先にできる画像では、描画先としての資源。
    pub(super) screen: Option<Screen>,
    /// 読み込んだファイルのフルパス。
    file_path: Option<PathBuf>,
}

impl Resource for GraphResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Graph);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "大きさ {}x{}", self.width, self.height)?;
        match &self.file_path {
            Some(path) => write!(f, "、ファイル {}", path.display()),
            None => f.write_str("、ファイルなし"),
        }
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

/// 画像の大きさと、描画先にできる画像のミップマップの数を調べる。
fn check_size(
    graphics: &Graphics,
    width: u32,
    height: u32,
    options: &GraphOptions,
) -> Result<(), ImageError> {
    let level = graphics.device.feature_level;
    let max = if options.cube_map {
        max_cube_map_size(level)
    } else {
        max_texture_size(level)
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
fn supports_format(
    graphics: &Graphics,
    color_data: ColorData,
    options: &GraphOptions,
    mip_map: bool,
) -> bool {
    let Some(format) = dxgi_format(color_data.into()) else {
        return false;
    };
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
    // SAFETY: 値の取得だけで、前提条件はない。扱えない形式では`Error`になる。
    let support = unsafe { graphics.device.device.CheckFormatSupport(format) };
    support.is_ok_and(|support| support & required == required)
}

pub(super) fn image_error(error: ImageError) -> Error {
    CoreError::from(error).into()
}

impl Graphics {
    /// `options`で作る、描画先にできる画像の形式。
    pub(super) fn screen_format(&self, options: &GraphOptions) -> Result<DXGI_FORMAT, Error> {
        // `draw_valid`があるため、元の画像の形式は結果に影響しない。
        surfaces::tex_color_data(ColorData::ARGB8, options, |color_data, mip_map| {
            supports_format(self, color_data, options, mip_map)
        })
        .ok()
        .and_then(|color_data| dxgi_format(color_data.into()))
        .ok_or(image_error(ImageError::UnsupportedFormat))
    }
}

impl Graph {
    fn new(
        inner: &Inner,
        graphics: &Graphics,
        surfaces: &Surfaces,
        options: &GraphOptions,
        file_path: Option<PathBuf>,
    ) -> Result<Self, Error> {
        let format =
            dxgi_format(surfaces.format).ok_or(image_error(ImageError::UnsupportedFormat))?;
        let mip_map_count = surfaces.mip_map_count;
        let mut bind = D3D11_BIND_SHADER_RESOURCE.0;
        let mut misc = 0;
        if mip_map_count > 1 && matches!(surfaces.format, TextureFormat::Normal(_)) {
            // 塗りつぶした後に、小さいミップマップを作り直せるようにする。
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
        let (texture, view, screen) = if let Some(screen) = &options.draw_valid {
            let desc = ScreenDesc {
                format,
                mip_map_count,
                cube_map: surfaces.cube_map,
                multi_sample: screen.multi_sample,
                z_buffer: screen.z_buffer,
            };
            let screen = create_screen(graphics, &desc, surfaces)?;
            let view = required(screen.shader_view.clone(), "CreateShaderResourceView")
                .map_err(GraphicsError::from)?;
            (screen.texture.clone(), view, Some(screen))
        } else {
            let (texture, view) =
                create_texture(graphics, &desc, surfaces).map_err(GraphicsError::from)?;
            (texture, view, None)
        };
        Ok(Self(Handle::new(
            inner,
            GraphResource {
                texture,
                view,
                format: surfaces.format,
                width: surfaces.width,
                height: surfaces.height,
                mip_map_count,
                transparency: surfaces.transparency,
                cube_map: surfaces.cube_map,
                screen,
                file_path,
            },
        )))
    }

    /// 画像を作る。`alpha_mask`があれば、その赤の成分をアルファにする。
    /// `file_path`は、画像を読み込んだファイルのフルパス。
    pub(super) fn from_graph_image(
        inner: &Inner,
        image: GraphImage,
        alpha_mask: Option<&BaseImage>,
        options: &GraphOptions,
        file_path: Option<PathBuf>,
    ) -> Result<Self, Error> {
        let graphics = inner.graphics.get()?;
        let (width, height) = (image.width(), image.height());
        check_size(&graphics, width, height, options).map_err(image_error)?;
        if alpha_mask.is_some_and(|mask| (mask.width(), mask.height()) != (width, height)) {
            return Err(CoreError::invalid_argument(
                "alpha_mask",
                "画像と同じ大きさのアルファマスクが必要です",
            )
            .into());
        }
        let surfaces = Surfaces::new(image, alpha_mask, options, |color_data, mip_map| {
            supports_format(&graphics, color_data, options, mip_map)
        })
        .map_err(image_error)?;
        Self::new(inner, &graphics, &surfaces, options, file_path)
    }

    pub(super) fn get(&self, inner: &Inner) -> Result<&GraphResource, Error> {
        self.0.get(inner)
    }

    /// 所有者を確かめた画像の資源を返す。
    pub(super) fn resource(&self) -> &GraphResource {
        self.0.resource()
    }

    /// 描画先にできる画像なら、描画先としての資源を返す。
    pub(super) fn screen(&self, inner: &Inner) -> Result<Option<&Screen>, Error> {
        Ok(self.get(inner)?.screen.as_ref())
    }

    #[cfg(feature = "testing")]
    pub(crate) fn texture(
        &self,
        inner: &Inner,
    ) -> Result<(&ID3D11Texture2D, TextureFormat), Error> {
        let resource = self.get(inner)?;
        Ok((&resource.texture, resource.format))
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

impl GraphResource {
    pub(super) fn rect(&self) -> Rect {
        Rect::new(0, 0, self.width as i32, self.height as i32)
    }

    /// 三角形に貼って描けない画像なら、`Error`を返す。
    pub(super) fn check_drawable(&self, graphics: &Graphics) -> Result<(), Error> {
        if self.cube_map {
            let reason = "キューブマップは、描画する画像には使えません";
            return Err(CoreError::invalid_argument("graph", reason).into());
        }
        Ok(graphics.check_not_draw_screen(self)?)
    }

    /// すべての面の`rect`を`color`で塗る。`rect`は空でなく、画像の内側になければならない。
    fn fill_rect(&self, graphics: &Graphics, rect: Rect, color: ColorU8) -> Result<(), Error> {
        // この画像を使う、先に呼ばれた描画を済ませる。
        if let Some(screen) = self
            .screen
            .as_ref()
            .filter(|screen| screen.is_multi_sample())
        {
            graphics.render_vertex()?;
            graphics
                .batch
                .fill(&graphics.device, screen, rect, Some(color), None)?;
            screen.resolve(&graphics.device);
            return Ok(());
        }
        let mut image =
            BaseImage::new(rect.width(), rect.height(), self.color_data()?).map_err(image_error)?;
        image.fill(color);
        graphics.render_vertex()?;
        self.write(graphics, (rect.left, rect.top), &image);
        Ok(())
    }

    /// 圧縮していない画像の、画素の形式。
    pub(super) fn color_data(&self) -> Result<ColorData, Error> {
        match self.format {
            TextureFormat::Normal(color_data) => Ok(color_data),
            TextureFormat::Compressed(_) => Err(image_error(ImageError::UnsupportedFormat)),
        }
    }

    /// すべての面の、左上が`(left, top)`の範囲に`image`を書き込み、ミップマップを作り直す。
    ///
    /// `image`は、この画像からはみ出さず、同じ形式でなければならない。この画像は、マルチサンプルであってはならない。
    /// 先に呼ばれた描画がこの画像を使うため、先に`Graphics::render_vertex`を呼ぶ。
    pub(super) fn write(&self, graphics: &Graphics, (left, top): (i32, i32), image: &BaseImage) {
        assert_eq!(self.format, TextureFormat::Normal(image.color_data()));
        let rect = Rect::new(
            left,
            top,
            left + image.width() as i32,
            top + image.height() as i32,
        );
        assert!(self.rect().contains_rect(rect));
        let region = D3D11_BOX {
            left: rect.left as u32,
            top: rect.top as u32,
            front: 0,
            right: rect.right as u32,
            bottom: rect.bottom as u32,
            back: 1,
        };
        let surface_num = if self.cube_map {
            CUBE_MAP_SURFACE_NUM
        } else {
            1
        };
        // SAFETY: 書き込む領域は、`surface_num`個のどの面でも内側にある。`image`は、領域と同じ大きさで、テクスチャと同じ形式である。
        // ミップマップを持つ圧縮していないテクスチャは、`GenerateMips`を使える設定で作った。
        unsafe {
            let context = graphics.context();
            for surface in 0..surface_num {
                context.UpdateSubresource(
                    &self.texture,
                    surface * self.mip_map_count,
                    Some(&region),
                    image.data().as_ptr().cast(),
                    image.pitch() as u32,
                    0,
                );
            }
            if self.mip_map_count > 1 {
                context.GenerateMips(&self.view);
            }
        }
    }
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
    /// `trans_color`の色と、`trans_color_graph`、`premul_alpha`、`alpha_image_load`は使いません。
    ///
    /// # Errors
    ///
    /// - キューブマップで、幅と高さが違うとき: [`ImageError::InvalidSize`]
    /// - 描画先にできる画像で、ミップマップの数が0か、大きさに対して多すぎるとき: [`ImageError::InvalidMipMapCount`]
    /// - 描画先にできる画像で、使える形式がないとき: [`ImageError::UnsupportedFormat`]
    /// - ほかは、[`Dx::make_graph`]と同じです。
    pub fn make_graph_with_options(
        &self,
        width: u32,
        height: u32,
        options: &GraphOptions,
    ) -> Result<Graph, Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        check_size(&graphics, width, height, options).map_err(image_error)?;
        let surfaces = Surfaces::empty(width, height, options, |color_data, mip_map| {
            supports_format(&graphics, color_data, options, mip_map)
        })
        .map_err(image_error)?;
        Graph::new(inner, &graphics, &surfaces, options, None)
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
    pub fn load_graph(&self, path: impl AsRef<Path>) -> Result<Graph, Error> {
        self.load_graph_with_options(path, &GraphOptions::default())
    }

    /// 設定を指定して、画像ファイルを読み込みます。`LoadGraph`に当たります。
    ///
    /// 設定の効果は[`GraphOptions`]を、ほかの点は[`Dx::load_graph`]を参照してください。
    ///
    /// # Errors
    ///
    /// - キューブマップを作る設定で、画像がキューブマップでないとき: [`ImageError::SurfaceNotFound`]
    /// - キューブマップを作る設定で、面が正方形でないとき: [`ImageError::InvalidSize`]
    /// - BC7の画像で、`blend_graph`、`premul_alpha`、`trans_color_graph`、`draw_valid`のために展開が必要なとき:
    ///   [`ImageError::UnsupportedFormat`]
    /// - `draw_valid`の設定で画像を作れないとき: [`Dx::make_graph_with_options`]と同じエラー
    /// - ほかは、[`Dx::load_graph`]と同じです。
    pub fn load_graph_with_options(
        &self,
        path: impl AsRef<Path>,
        options: &GraphOptions,
    ) -> Result<Graph, Error> {
        let path = path.as_ref();
        // 描画を使わない設定では、ファイルを読む前に失敗させる。
        self.enter().graphics.get()?;
        let load_options = LoadImageOptions::default();
        let image = self.create_graph_image_to_file(path, &load_options)?;
        // ブレンド画像では、マスクより赤の成分を優先するため、読む必要がない。
        let alpha_mask = if options.alpha_image_load && !options.blend_graph {
            self.create_alpha_mask(path, &load_options)?
        } else {
            None
        };
        // 独自の読み込み関数だけが扱える、フルパスにできない名前は、そのまま覚える。
        let full_path = self
            .convert_full_path(path, None)
            .unwrap_or_else(|_| path.to_owned());
        Graph::from_graph_image(
            self.enter(),
            image,
            alpha_mask.as_ref(),
            options,
            Some(full_path),
        )
    }

    /// 作られている画像の数を返します。`GetGraphNum`に当たります。
    ///
    /// 複製した[`Graph`]は、合わせて1つと数えます。
    pub fn graph_num(&self) -> usize {
        self.handle_num(HandleType::Graph)
    }

    /// 画像の幅と高さを返します。`GetGraphSize`に当たります。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で作った画像のとき、[`Error::HandleOwnerMismatch`]を返します。
    pub fn graph_size(&self, graph: &Graph) -> Result<(u32, u32), Error> {
        let resource = graph.get(self.enter())?;
        Ok((resource.width, resource.height))
    }

    /// 画像の幅と高さを、小数で返します。`GetGraphSizeF`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    pub fn graph_size_f(&self, graph: &Graph) -> Result<(f32, f32), Error> {
        let (width, height) = self.graph_size(graph)?;
        Ok((width as f32, height as f32))
    }

    /// 画像に使っているテクスチャの幅と高さを返します。`GetGraphTextureSize`に当たります。
    ///
    /// 1つの画像に、同じ大きさの1つのテクスチャを使うため、[`Dx::graph_size`]と同じ値です。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    pub fn graph_texture_size(&self, graph: &Graph) -> Result<(u32, u32), Error> {
        self.graph_size(graph)
    }

    /// 画像が、テクスチャのどの部分を使っているかを返します。`GetGraphUseBaseGraphArea`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    pub fn graph_use_base_graph_area(&self, graph: &Graph) -> Result<Rect, Error> {
        Ok(graph.get(self.enter())?.rect())
    }

    /// ミップマップの数を返します。`GetGraphMipmapCount`に当たります。最も大きい画像も数えるため、1以上です。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    pub fn graph_mipmap_count(&self, graph: &Graph) -> Result<u32, Error> {
        Ok(graph.get(self.enter())?.mip_map_count)
    }

    /// 画像を読み込んだファイルのフルパスを返します。`GetGraphFilePath`に当たります。
    ///
    /// ファイルから読み込んだ画像でなければ、`None`を返します。
    /// フルパスに変換できない名前で読み込んだ画像では、その名前を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    pub fn graph_file_path(&self, graph: &Graph) -> Result<Option<PathBuf>, Error> {
        Ok(graph.get(self.enter())?.file_path.clone())
    }

    /// 画像に使っているテクスチャの、画素の形式を返します。
    ///
    /// # Errors
    ///
    /// [`Dx::graph_size`]と同じです。
    #[doc(alias = "GetTexColorData3")]
    pub fn graph_texture_format(&self, graph: &Graph) -> Result<TextureFormat, Error> {
        Ok(graph.get(self.enter())?.format)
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
            supports_format(&graphics, color_data, options, mip_map)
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
    /// ミップマップがあれば、作り直します。キューブマップでは、6つの面をすべて塗ります。
    ///
    /// # Errors
    ///
    /// - 圧縮形式の画像のとき: [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 描画を使わない設定のときと、先に呼んだ描画に失敗したとき: [`Error::Graphics`]。画像は塗りません。
    pub fn fill_graph(&self, graph: &Graph, color: ColorU8) -> Result<(), Error> {
        let rect = graph.get(self.enter())?.rect();
        self.fill_rect_graph(graph, rect, color)
    }

    /// 画像のうち`rect`の内側を、`color`で塗ります。`FillRectGraph`に当たります。
    ///
    /// # Errors
    ///
    /// - `rect`が空か、画像からはみ出すとき: [`ImageError::InvalidRect`]
    /// - ほかは、[`Dx::fill_graph`]と同じです。
    pub fn fill_rect_graph(&self, graph: &Graph, rect: Rect, color: ColorU8) -> Result<(), Error> {
        let inner = self.enter();
        let resource = graph.get(inner)?;
        let graphics = inner.graphics.get()?;
        if !resource.rect().contains_rect(rect) {
            return Err(image_error(ImageError::InvalidRect(rect)));
        }
        resource.fill_rect(&graphics, rect, color)
    }

    /// 画像を、左上が`(x, y)`になるように描きます。`DrawGraph`に当たります。
    ///
    /// `trans`は、画像の透過を有効にするかです。`false`なら、画像のアルファを使わず、不透明な画像として描きます。
    /// `true`なら、アルファを持つ画像では、アルファを不透明度として使います。
    /// アルファを持たない画像では、透過色の画素を描きません。
    ///
    /// 色は、[`Dx::set_draw_blend_mode`]と[`Dx::set_draw_bright`]などの設定で変わります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のとき、別の[`Dx`]の画像のとき、描画の資源を作れないときに、`Error`を返します。
    /// `graph`が現在の描画先のときは、[`GraphicsError::DrawScreenInUse`]を返します。
    /// `graph`がキューブマップのときは、[`CoreError::InvalidArgument`]を返します。
    /// 描画はまとめて行うため、先に呼んだ描画の失敗を返すことがあります。このときは、`graph`も描きません。
    pub fn draw_graph(&self, x: i32, y: i32, graph: &Graph, trans: bool) -> Result<(), Error> {
        self.draw_graph_at(x as f32, y as f32, graph, trans, true)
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
        self.enter();
        if !(x.is_finite() && y.is_finite()) {
            return Err(CoreError::invalid_argument("x, y", "座標は有限の値にしてください").into());
        }
        self.draw_graph_at(x, y, graph, trans, false)
    }

    fn draw_graph_at(
        &self,
        x: f32,
        y: f32,
        graph: &Graph,
        trans: bool,
        integer: bool,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resource = graph.get(inner)?;
        let graphics = inner.graphics.get()?;
        resource.check_drawable(&graphics)?;
        let setting = inner.graphics.draw_setting.get();
        let transparency = resource.transparency.filter(|_| trans);
        let state = setting.graph_state(transparency, integer);
        let diffuse = setting.diffuse_color();
        let (right, bottom) = (x + resource.width as f32, y + resource.height as f32);
        let vertices = rectangle([x, y, right, bottom], [0.0, 0.0, 1.0, 1.0], diffuse);
        Ok(graphics.draw_triangles(&state, &resource.view, &vertices)?)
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
