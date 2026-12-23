//! 画像ハンドルと、変形しない描画。

use std::{cell::Cell, path::Path, rc::Rc};

use dxrust_core::{
    AlphaSource,
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorMatchBltOptions,
    ColorU8,
    CompressedFormat,
    Error as CoreError,
    ImageError,
    TextureFormat,
    TextureImage,
};
use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_BIND_RENDER_TARGET,
        D3D11_BIND_SHADER_RESOURCE,
        D3D11_BOX,
        D3D11_RESOURCE_MISC_GENERATE_MIPS,
        D3D11_SUBRESOURCE_DATA,
        D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT,
        ID3D11ShaderResourceView,
        ID3D11Texture2D,
    },
    Dxgi::Common::{
        DXGI_FORMAT,
        DXGI_FORMAT_B8G8R8A8_UNORM,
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

use super::{Graphics, batch::Vertex, device::FeatureLevel, state::Transparency};
use crate::{
    Dx,
    Error,
    GraphImage,
    GraphicsError,
    LoadImageOptions,
    Rect,
    app::Inner,
    error::{OsError, OsResultExt as _, required},
    handle::Handle,
};

/// アルファを持たない画像で、透過する色。
const TRANS_COLOR: ColorU8 = ColorU8::new(0, 0, 0, 255);

/// 描画に使う画像です。DxLibのグラフィックハンドルに当たります。
///
/// [`Dx::load_graph`]か[`Dx::make_graph`]で作ります。複製すると、同じ画像を共有します。
/// すべての複製を破棄すると、画像を解放します。`DeleteGraph`に当たる関数はありません。
/// 描いた直後に破棄しても、描画の結果は変わりません。
#[derive(Clone)]
#[doc(alias = "DeleteGraph")]
#[doc(alias = "InitGraph")]
pub struct Graph(Handle<GraphResource>);

impl std::fmt::Debug for Graph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Graph").finish_non_exhaustive()
    }
}

/// 画像の資源。
pub(super) struct GraphResource {
    texture: ID3D11Texture2D,
    pub(super) view: ID3D11ShaderResourceView,
    format: TextureFormat,
    pub(super) width: u32,
    pub(super) height: u32,
    mip_map_count: u32,
    pub(super) transparency: Transparency,
    _count: GraphCount,
}

/// 作られている画像の数。1つの値が、1つの画像に当たる。
struct GraphCount(Rc<Cell<usize>>);

impl GraphCount {
    fn new(count: &Rc<Cell<usize>>) -> Self {
        count.set(count.get() + 1);
        Self(Rc::clone(count))
    }
}

impl Drop for GraphCount {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

/// テクスチャに送る画素。
struct Surfaces {
    format: TextureFormat,
    transparency: Transparency,
    width: u32,
    height: u32,
    /// 大きいミップマップから順に並ぶ、画素のデータと、1行(圧縮形式ではブロックの1行)のバイト数。
    levels: Vec<(Vec<u8>, usize)>,
}

impl Surfaces {
    /// 画素を、テクスチャの形式に変換する。
    fn new(image: GraphImage, alpha_mask: Option<&BaseImage>) -> Result<Self, ImageError> {
        match image {
            GraphImage::BaseImage(image) => Self::from_levels(vec![image], alpha_mask),
            GraphImage::TextureImage(image) => {
                if alpha_mask.is_some() {
                    let image = image.convert_normal_format(0, 0)?;
                    return Self::from_levels(vec![image], alpha_mask);
                }
                if let TextureFormat::Compressed(format) = image.format()
                    && can_use_compressed(format, image.width(), image.height())
                {
                    return Self::from_compressed(&image, format);
                }
                // キューブマップは、最初の面だけを使う。
                let levels = (0..image.mip_map_count())
                    .map(|mip_map| image.convert_normal_format(0, mip_map))
                    .collect::<Result<_, _>>()?;
                Self::from_levels(levels, None)
            }
        }
    }

    /// `levels`には、同じ形式の画像を、大きいミップマップから順に並べる。
    fn from_levels(
        levels: Vec<BaseImage>,
        alpha_mask: Option<&BaseImage>,
    ) -> Result<Self, ImageError> {
        let first = &levels[0];
        let (width, height) = (first.width(), first.height());
        let source = first.color_data();
        let color_data = texture_color_data(source, alpha_mask.is_some())?;
        let has_alpha = source.has_alpha() || alpha_mask.is_some();

        let mask = alpha_mask.map(BaseImage::as_image_ref);
        let alpha = match (&mask, source) {
            (Some(mask), _) => AlphaSource::Mask(mask),
            (None, ColorData::Channels(_)) => AlphaSource::Source,
            (None, _) if has_alpha => AlphaSource::Source,
            (None, _) => AlphaSource::TransColor(TRANS_COLOR),
        };
        let options = ColorMatchBltOptions {
            alpha,
            ..Default::default()
        };
        let levels = levels
            .into_iter()
            .map(|level| {
                // 行の間に余白がある画像は、最後の行の余白がないことがあるため、複製する。
                let packed = level.data().len() == level.height() as usize * row_bytes(&level);
                let level =
                    if packed && color_data == source && matches!(alpha, AlphaSource::Source) {
                        level
                    } else {
                        let mut converted =
                            BaseImage::new(level.width(), level.height(), color_data)?;
                        level.color_match_blt(level.rect(), &mut converted, 0, 0, &options)?;
                        if color_data != source {
                            clear_missing_colors(&mut converted, source);
                        }
                        converted
                    };
                let pitch = level.pitch();
                Ok((level.into_data(), pitch))
            })
            .collect::<Result<_, ImageError>>()?;
        Ok(Self {
            format: color_data.into(),
            transparency: if has_alpha {
                Transparency::AlphaChannel
            } else {
                Transparency::AlphaTest
            },
            width,
            height,
            levels,
        })
    }

    fn from_compressed(image: &TextureImage, format: CompressedFormat) -> Result<Self, ImageError> {
        let levels = (0..image.mip_map_count())
            .map(|mip_map| {
                let data = image.surface_data(0, mip_map)?.to_vec();
                let width = (image.width() >> mip_map).max(1);
                Ok((data, width.div_ceil(4) as usize * format.block_byte()))
            })
            .collect::<Result<_, ImageError>>()?;
        Ok(Self {
            format: format.into(),
            transparency: Transparency::AlphaChannel,
            width: image.width(),
            height: image.height(),
            levels,
        })
    }
}

/// `source`から4成分に変換した画像で、`source`にない色の成分を0にする。変換では最大値になるが、1成分か2成分のテクスチャでは0になるため、それに合わせる。
fn clear_missing_colors(image: &mut BaseImage, source: ColorData) {
    let ColorData::Channels(format) = source else {
        return;
    };
    let (channel_num, component_byte) = (
        usize::from(format.channel_num()),
        image.color_data().pixel_byte() / 4,
    );
    if channel_num < 3 {
        // 4成分の画素は4バイトの倍数なので、`BaseImage::new`で作った画像には行の余白がない。
        for pixel in image.data_mut().chunks_exact_mut(component_byte * 4) {
            pixel[channel_num * component_byte..3 * component_byte].fill(0);
        }
    }
}

/// 余白を除いた、1行のバイト数。
fn row_bytes(image: &BaseImage) -> usize {
    image.width() as usize * image.color_data().pixel_byte()
}

/// 圧縮したまま使えるか。DXT2とDXT4は、色に掛かったアルファを戻すために展開する。
///
/// Direct3D 11は、圧縮形式のテクスチャの幅と高さが4の倍数であることを求める。
fn can_use_compressed(format: CompressedFormat, width: u32, height: u32) -> bool {
    !matches!(format, CompressedFormat::Dxt2 | CompressedFormat::Dxt4)
        && width.is_multiple_of(4)
        && height.is_multiple_of(4)
}

/// `source`の画像を送るテクスチャの形式。`alpha`なら、必ずアルファを持つ形式にする。
fn texture_color_data(source: ColorData, alpha: bool) -> Result<ColorData, ImageError> {
    match source {
        ColorData::Channels(format) if alpha || format.channel_num() == 3 => {
            Ok(ChannelFormat::new(4, format.channel_type())?.into())
        }
        ColorData::Channels(_) => Ok(source),
        _ => Ok(ColorData::ARGB8),
    }
}

/// テクスチャに使う形式に当たる、DXGIの形式。
fn dxgi_format(format: TextureFormat) -> Option<DXGI_FORMAT> {
    Some(match format {
        TextureFormat::Normal(ColorData::ARGB8) => DXGI_FORMAT_B8G8R8A8_UNORM,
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
fn max_texture_size(level: FeatureLevel) -> u32 {
    use FeatureLevel::*;
    match level {
        Level9_1 | Level9_2 => 2048,
        Level9_3 => 4096,
        Level10_0 | Level10_1 => 8192,
        Level11_0 | Level11_1 => 16384,
    }
}

fn check_size(graphics: &Graphics, width: u32, height: u32) -> Result<(), ImageError> {
    let valid = 1..=max_texture_size(graphics.device.feature_level);
    if valid.contains(&width) && valid.contains(&height) {
        Ok(())
    } else {
        Err(ImageError::InvalidSize { width, height })
    }
}

fn image_error(error: ImageError) -> Error {
    CoreError::from(error).into()
}

impl Graph {
    fn new(inner: &Inner, graphics: &Graphics, surfaces: &Surfaces) -> Result<Self, Error> {
        let format =
            dxgi_format(surfaces.format).ok_or(image_error(ImageError::UnsupportedFormat))?;
        let mip_map_count = surfaces.levels.len() as u32;
        let mut bind = D3D11_BIND_SHADER_RESOURCE.0;
        let mut misc = 0;
        if mip_map_count > 1 && matches!(surfaces.format, TextureFormat::Normal(_)) {
            // 塗りつぶした後に、小さいミップマップを作り直せるようにする。
            bind |= D3D11_BIND_RENDER_TARGET.0;
            misc |= D3D11_RESOURCE_MISC_GENERATE_MIPS.0;
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: surfaces.width,
            Height: surfaces.height,
            MipLevels: mip_map_count,
            ArraySize: 1,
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
        let (texture, view) =
            create_texture(graphics, &desc, surfaces).map_err(GraphicsError::from)?;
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
                _count: GraphCount::new(&inner.graphics.graph_num),
            },
        )))
    }

    /// 画像を作る。`alpha_mask`があれば、その赤の成分をアルファにする。
    pub(super) fn from_graph_image(
        inner: &Inner,
        image: GraphImage,
        alpha_mask: Option<&BaseImage>,
    ) -> Result<Self, Error> {
        let graphics = inner.graphics.get()?;
        let (width, height) = (image.width(), image.height());
        check_size(&graphics, width, height).map_err(image_error)?;
        if alpha_mask.is_some_and(|mask| (mask.width(), mask.height()) != (width, height)) {
            return Err(CoreError::invalid_argument(
                "alpha_mask",
                "画像と同じ大きさのアルファマスクが必要です",
            )
            .into());
        }
        let surfaces = Surfaces::new(image, alpha_mask).map_err(image_error)?;
        Self::new(inner, &graphics, &surfaces)
    }

    pub(super) fn get(&self, inner: &Inner) -> Result<&GraphResource, Error> {
        self.0.get(inner)
    }

    #[cfg(feature = "testing")]
    pub(crate) fn texture(&self, inner: &Inner) -> Result<&ID3D11Texture2D, Error> {
        Ok(&self.get(inner)?.texture)
    }
}

/// `surfaces`の画素を入れたテクスチャを作る。`desc`の大きさ、形式、ミップマップの数は、`surfaces`に合わせる。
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
    let device = &graphics.device.device;
    let mut texture = None;
    let mut view = None;
    // SAFETY: `data`は、ミップマップの数だけの要素を持つ。それが指す画素は、`Surfaces`が`desc`の大きさと形式で
    // 用意したもので、呼び出しの間有効である。
    // ビューは、同じデバイスで作り、シェーダーから参照できる設定にしたテクスチャに作る。
    unsafe {
        device
            .CreateTexture2D(desc, Some(data.as_ptr()), Some(&mut texture))
            .os("CreateTexture2D")?;
        let texture = required(texture, "CreateTexture2D")?;
        device
            .CreateShaderResourceView(&texture, None, Some(&mut view))
            .os("CreateShaderResourceView")?;
        Ok((texture, required(view, "CreateShaderResourceView")?))
    }
}

impl GraphResource {
    /// `rect`を`color`で塗る。`rect`は空でなく、画像の内側になければならない。
    fn fill_rect(&self, graphics: &Graphics, rect: Rect, color: ColorU8) -> Result<(), Error> {
        let TextureFormat::Normal(color_data) = self.format else {
            return Err(image_error(ImageError::UnsupportedFormat));
        };
        let mut image =
            BaseImage::new(rect.width(), rect.height(), color_data).map_err(image_error)?;
        image.fill(color);
        // この画像を使う、先に呼ばれた描画を済ませる。
        graphics.render_vertex()?;
        let region = D3D11_BOX {
            left: rect.left as u32,
            top: rect.top as u32,
            front: 0,
            right: rect.right as u32,
            bottom: rect.bottom as u32,
            back: 1,
        };
        // SAFETY: 書き込む領域はテクスチャの内側にある。`image`は、領域と同じ大きさで、テクスチャと同じ形式である。
        // ミップマップを持つ圧縮していないテクスチャは、`GenerateMips`を使える設定で作った。
        unsafe {
            let context = graphics.context();
            context.UpdateSubresource(
                &self.texture,
                0,
                Some(&region),
                image.data().as_ptr().cast(),
                image.pitch() as u32,
                0,
            );
            if self.mip_map_count > 1 {
                context.GenerateMips(&self.view);
            }
        }
        Ok(())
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
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        check_size(&graphics, width, height).map_err(image_error)?;
        let image = BaseImage::new(width, height, ColorData::ARGB8).map_err(image_error)?;
        let surfaces = Surfaces {
            transparency: Transparency::AlphaTest,
            ..Surfaces::new(image.into(), None).map_err(image_error)?
        };
        Graph::new(inner, &graphics, &surfaces)
    }

    /// 画像ファイルを読み込みます。`LoadGraph`に当たります。
    ///
    /// 名前の拡張子の前に`_a`を付けたファイルがあれば、アルファマスクとして読み込み、赤の成分をアルファにします。
    /// `player.bmp`なら`player_a.bmp`です。アルファマスクがあれば、ミップマップは使いません。
    ///
    /// アルファもアルファマスクもない画像では、黒(0, 0, 0)の画素を透過色として扱います。
    /// 成分ごとの大きさが同じ形式([`ColorData::Channels`])の画像では、透過色を使いません。
    /// キューブマップは、最初の面だけを使います。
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
        // 描画を使わない設定では、ファイルを読む前に失敗させる。
        self.enter().graphics.get()?;
        let (image, alpha_mask) =
            self.create_graph_image_plus_alpha(path, &LoadImageOptions::default())?;
        Graph::from_graph_image(self.enter(), image, alpha_mask.as_ref())
    }

    /// 作られている画像の数を返します。`GetGraphNum`に当たります。
    ///
    /// 複製した[`Graph`]は、合わせて1つと数えます。
    pub fn graph_num(&self) -> usize {
        self.enter().graphics.graph_num.get()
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

    /// 画像の全体を、`color`で塗ります。`FillGraph`に当たります。アルファも`color`の値にします。
    ///
    /// ミップマップがあれば、作り直します。
    ///
    /// # Errors
    ///
    /// - 圧縮形式の画像のとき: [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 描画を使わない設定のときと、先に呼んだ描画に失敗したとき: [`Error::Graphics`]。画像は塗りません。
    pub fn fill_graph(&self, graph: &Graph, color: ColorU8) -> Result<(), Error> {
        let (width, height) = self.graph_size(graph)?;
        self.fill_rect_graph(graph, Rect::new(0, 0, width as i32, height as i32), color)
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
        let whole = Rect::new(0, 0, resource.width as i32, resource.height as i32);
        if !whole.contains_rect(rect) {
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
        let setting = inner.graphics.draw_setting.get();
        let state = setting.graph_state(trans.then_some(resource.transparency), integer);
        let diffuse = setting.diffuse_color();
        let (right, bottom) = (x + resource.width as f32, y + resource.height as f32);
        let [left_top, right_top, left_bottom, right_bottom] = [
            ([x, y], [0.0, 0.0]),
            ([right, y], [1.0, 0.0]),
            ([x, bottom], [0.0, 1.0]),
            ([right, bottom], [1.0, 1.0]),
        ]
        .map(|(position, uv)| Vertex::new(position, uv, diffuse));
        let vertices = [
            left_top,
            right_top,
            left_bottom,
            right_bottom,
            left_bottom,
            right_top,
        ];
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
    fn 最後の行の余白がない画像は詰め直す() {
        // 2×2画素。1行は8バイトの画素と4バイトの余白で、最後の行には余白がない。
        let data = (0..20).collect();
        let image = BaseImage::from_raw(2, 2, ColorData::ARGB8, 12, data).unwrap();
        let surfaces = Surfaces::new(image.into(), None).unwrap();
        let expected = (0..8).chain(12..20).collect();
        assert_eq!(surfaces.levels, [(expected, 8)]);
    }

    #[test]
    fn 行に余白があっても画素は変わらない() {
        for channel_type in [
            ChannelType::U8,
            ChannelType::U16,
            ChannelType::F16,
            ChannelType::F32,
        ] {
            for channel_num in 1..=4 {
                let format = ChannelFormat::new(channel_num, channel_type).unwrap();
                let byte = ColorData::from(format).pixel_byte();
                // 1×2画素。画素の後に、同じ大きさの余白がある。F16とF32で非数にならない値を使う。
                let data = (0..byte as u8 * 4).map(|value| value + 1).collect();
                let image = BaseImage::from_raw(1, 2, format.into(), byte * 2, data).unwrap();
                let surfaces = Surfaces::new(image.into(), None).unwrap();
                let [(data, pitch)] = &surfaces.levels[..] else {
                    panic!("段の数が違う");
                };
                if channel_num == 3 {
                    // 4成分に変換するため、描画の試験で確かめる。
                    continue;
                }
                let row = |y: usize| {
                    let start = y * byte * 2;
                    (start..start + byte).map(|value| value as u8 + 1)
                };
                assert!(data[..byte].iter().copied().eq(row(0)));
                assert!(data[*pitch..][..byte].iter().copied().eq(row(1)));
            }
        }
    }
}
