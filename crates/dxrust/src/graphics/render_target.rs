//! 描画先の設定と、描画先にする画像、Zバッファ。

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use dxrust_core::{
    AlphaSource,
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorMatchBltOptions,
    ColorU8,
    Error as CoreError,
    ImageError,
    TextureFormat,
};

use super::{
    Graphics,
    graph::{Graph, GraphTexture, image_error},
    graph_options::{GraphColorBitDepth, GraphOptions},
    interop::ExternalScreen,
    screen::{CLEAR_DEPTH, Screen, ZBuffer, quality_levels},
    shader_target::GraphSurface,
    surfaces,
};
use crate::{Dx, Error, FeatureLevel, GraphicsError, Rect, app::Inner, error::required};

/// 表画面に描いているときに、表示を更新する間隔。原典と同じ。
const FRONT_COPY_INTERVAL: Duration = Duration::from_millis(32);

/// 描画先です。DxLibの`DX_SCREEN_…`と、描画先にするグラフィックハンドルに当たります。
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub enum DrawScreen {
    /// 裏画面。[`Dx::screen_flip`]を呼ぶと表示されます。
    #[default]
    #[doc(alias = "DX_SCREEN_BACK")]
    Back,
    /// 表画面。描いたものは、[`Dx::screen_flip`]を呼ばなくても表示されます。
    ///
    /// 描く先は裏画面と同じです。[`Dx::process_message`]が、32ミリ秒以上の間隔で表示を更新します。
    /// ウィンドウが非アクティブの間は、更新しません。
    #[doc(alias = "DX_SCREEN_FRONT")]
    Front,
    /// 画像。[`Dx::make_screen`]か、[`GraphOptions::draw_valid`]を設定して作ったものに限ります。
    ///
    /// 最も大きいミップマップに描きます。キューブマップでは、最初の面に描きます。
    Graph(Graph),
    /// 画像の、指定した面の、指定したミップマップ。
    ///
    /// 最初の面の、最も大きいミップマップを指定することは、[`Graph`](Self::Graph)を指定することと同じです。
    /// [`Dx::draw_screen`]は[`Graph`](Self::Graph)を返します。
    GraphSurface(GraphSurface),
    /// 利用者が作ったDirect3D 11のビュー。[`Dx::set_draw_screen_id3d11_render_target_view`]で設定したものです。
    #[doc(alias = "DX_SCREEN_OTHER")]
    External(ExternalScreen),
}

impl DrawScreen {
    /// 画像の最初の面の、最も大きいミップマップを、`Graph`にそろえる。
    pub(super) fn normalized(self) -> Self {
        match self {
            Self::GraphSurface(GraphSurface {
                graph,
                surface: 0,
                mip_level: 0,
            }) => Self::Graph(graph),
            draw_screen => draw_screen,
        }
    }

    /// 描画画面か。
    pub(super) fn is_main(&self) -> bool {
        matches!(self, Self::Back | Self::Front)
    }

    /// 描画先としての資源を作る。描画画面なら`None`を返す。描画先にできなければ`Error`を返す。
    pub(super) fn screen(
        &self,
        inner: &Inner,
        graphics: &Graphics,
    ) -> Result<Option<Screen>, Error> {
        const NAME: &str = "draw_screen";
        Ok(Some(match self {
            Self::Back | Self::Front => return Ok(None),
            Self::Graph(graph) => graph.screen(inner)?.ok_or_else(|| not_screen(NAME))?,
            Self::GraphSurface(surface) => surface.screen(inner, graphics, NAME)?,
            Self::External(external) => Screen::from_view(
                &graphics.device,
                &external.render_target_view,
                external.depth_stencil_view.as_ref(),
            )?,
        }))
    }
}

impl From<Graph> for DrawScreen {
    fn from(graph: Graph) -> Self {
        Self::Graph(graph)
    }
}

impl From<&Graph> for DrawScreen {
    fn from(graph: &Graph) -> Self {
        Self::Graph(graph.clone())
    }
}

impl From<ExternalScreen> for DrawScreen {
    fn from(external: ExternalScreen) -> Self {
        Self::External(external)
    }
}

impl From<GraphSurface> for DrawScreen {
    fn from(surface: GraphSurface) -> Self {
        Self::GraphSurface(surface)
    }
}

/// Zバッファの1画素のビット数です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ZBufferBitDepth {
    /// 16ビット。
    #[default]
    Bit16,
    /// 24ビット。扱えないデバイスでは、16ビットにします。
    Bit24,
    /// 32ビットの浮動小数点数。扱えないデバイスでは、24ビットか16ビットにします。
    Bit32,
}

/// マルチサンプルの設定です。1画素の中の複数の点で判定し、描くものの縁を滑らかにします。
///
/// 指定したサンプル数を使えなければ、使える数まで減らします。品質も、使える範囲に下げます。
/// どのサンプル数も使えないときと、キューブマップ、機能レベル10.0未満のデバイスでは、マルチサンプルを使いません。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MultiSample {
    /// 1画素の中の点の数。多いほど滑らかになり、重くなります。1以下なら使いません。16を超える値は、16とみなします。
    pub samples: u32,
    /// 品質。上限は[`Dx::multi_sample_quality`]で得られます。
    pub quality: u32,
}

impl Default for MultiSample {
    /// マルチサンプルを使わない設定。
    fn default() -> Self {
        Self {
            samples: 1,
            quality: 0,
        }
    }
}

/// 描画先にできる画像の設定です。[`GraphOptions::draw_valid`]に設定します。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{ChannelFormat, ChannelType, GraphOptions, ScreenOptions};
///
/// // 1.0より明るい色も残せる、小数の画像。
/// let options = GraphOptions {
///     draw_valid: Some(ScreenOptions {
///         channel_format: ChannelFormat::new(4, ChannelType::F16)?,
///         ..Default::default()
///     }),
///     ..Default::default()
/// };
/// let screen = dx.make_graph_with_options(640, 480, &options)?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScreenOptions {
    /// `true`なら、描くときにアルファを不透明度として使える画像にします。既定値は`false`です。
    /// `SetDrawValidAlphaChannelGraphCreateFlag`に当たります。
    ///
    /// `false`なら、透過を有効にして描いても、画像の全体を不透明に描きます。
    #[doc(alias = "SetDrawValidAlphaChannelGraphCreateFlag")]
    #[doc(alias = "GetDrawValidAlphaChannelGraphCreateFlag")]
    pub alpha_channel: bool,
    /// 成分の数と型。既定値は、8ビットの4成分です。
    ///
    /// 3成分は4成分とみなします。8ビットの4成分で`alpha_channel`が`false`なら、アルファを持たない
    /// [`ColorData::XRGB8`]にします。[`GraphOptions::color_bit_depth`]が[`GraphColorBitDepth::Bit16`]なら、
    /// [`ColorData::R5G6B5`]にします。
    ///
    /// 扱えない形式は、成分の数を増やすか、32ビットの小数を16ビットにします。
    /// 実際の形式は、[`Dx::graph_texture_format`]で得られます。
    #[doc(alias = "SetDrawValidFloatTypeGraphCreateFlag")]
    #[doc(alias = "GetDrawValidFloatTypeGraphCreateFlag")]
    #[doc(alias = "SetCreateDrawValidGraphChannelNum")]
    #[doc(alias = "GetCreateDrawValidGraphChannelNum")]
    #[doc(alias = "SetCreateGraphChannelBitDepth")]
    #[doc(alias = "GetCreateGraphChannelBitDepth")]
    pub channel_format: ChannelFormat,
    /// 画像専用のZバッファのビット数。`None`なら作りません。既定値は16ビットです。
    ///
    /// 作らなかった画像では、画面と大きさとマルチサンプルの設定が同じなら、画面のZバッファを使います。
    #[doc(alias = "SetDrawValidGraphCreateZBufferFlag")]
    #[doc(alias = "GetDrawValidGraphCreateZBufferFlag")]
    #[doc(alias = "SetCreateDrawValidGraphZBufferBitDepth")]
    #[doc(alias = "GetCreateDrawValidGraphZBufferBitDepth")]
    pub z_buffer: Option<ZBufferBitDepth>,
    /// ミップマップの数。最も大きい画像も数えます。既定値は1です。
    ///
    /// 小さいミップマップは、描画先を替えたときと、画像を書き換える関数を呼んだときに、最も大きい画像から作り直します。
    /// ただし、[`GraphSurface::mip_level`]で小さいミップマップを一度でも描画先にすると、その後は作り直しません。
    /// 必要なミップマップを、すべて描いてください。
    #[doc(alias = "SetCreateDrawValidGraphMipLevels")]
    #[doc(alias = "GetCreateDrawValidGraphMipLevels")]
    pub mip_levels: u32,
    /// マルチサンプルの設定。既定では使いません。
    #[doc(alias = "SetCreateDrawValidGraphMultiSample")]
    #[doc(alias = "GetCreateDrawValidGraphMultiSample")]
    #[doc(alias = "SetDrawValidMultiSample")]
    pub multi_sample: MultiSample,
}

impl Default for ScreenOptions {
    fn default() -> Self {
        Self {
            alpha_channel: false,
            channel_format: RGBA8,
            z_buffer: Some(ZBufferBitDepth::default()),
            mip_levels: 1,
            multi_sample: MultiSample::default(),
        }
    }
}

const RGBA8: ChannelFormat = channel_format(4, ChannelType::U8);

/// `channel_num`は1から4でなければならない。
const fn channel_format(channel_num: u8, channel_type: ChannelType) -> ChannelFormat {
    match ChannelFormat::new(channel_num, channel_type) {
        Ok(format) => format,
        Err(_) => panic!("成分の数が不正"),
    }
}

impl ScreenOptions {
    /// テクスチャの形式。`supports`は、その形式の描画先を作れるかを返す。
    pub(super) fn color_data(
        &self,
        bit_depth: GraphColorBitDepth,
        supports: impl Fn(ColorData) -> bool,
    ) -> Result<ColorData, ImageError> {
        let (num, channel_type) = (
            self.channel_format.channel_num(),
            self.channel_format.channel_type(),
        );
        let mut candidates = Vec::new();
        if num >= 3 && channel_type == ChannelType::U8 && !self.alpha_channel {
            if bit_depth == GraphColorBitDepth::Bit16 {
                candidates.push(ColorData::R5G6B5);
            }
            candidates.push(ColorData::XRGB8);
        }
        let channel_types: &[_] = match channel_type {
            ChannelType::F32 => &[ChannelType::F32, ChannelType::F16],
            _ => &[channel_type],
        };
        for &channel_type in channel_types {
            candidates.extend(
                [1, 2, 4]
                    .into_iter()
                    .filter(|&candidate| candidate >= num.min(4) || candidate == 4)
                    .map(|num| ColorData::from(channel_format(num, channel_type))),
            );
        }
        candidates
            .into_iter()
            .find(|&color_data| supports(color_data))
            .ok_or(ImageError::UnsupportedFormat)
    }
}

/// 現在の描画先。
pub(super) struct Target {
    draw_screen: DrawScreen,
    /// `draw_screen`の資源。シャドウマップに描いている間は、シャドウマップの資源。
    pub(super) screen: Screen,
    /// シャドウマップに描いているか。
    is_shadow_map: bool,
    /// マスクを使って描くか。
    pub(super) uses_mask: bool,
}

impl Target {
    /// `main`を裏画面とする。
    pub(super) fn back(main: &Screen) -> Self {
        Self::new(DrawScreen::Back, main.clone())
    }

    /// 資源が`screen`の`draw_screen`を描画先とする。
    pub(super) fn new(draw_screen: DrawScreen, screen: Screen) -> Self {
        Self {
            draw_screen,
            screen,
            is_shadow_map: false,
            uses_mask: true,
        }
    }

    pub(super) fn into_draw_screen(self) -> DrawScreen {
        self.draw_screen
    }

    /// 資源が`screen`のシャドウマップを描画先とする。`draw_screen`は、描き終えた後の描画先。
    pub(super) fn shadow_map(draw_screen: DrawScreen, screen: &Screen) -> Self {
        Self {
            draw_screen,
            screen: screen.clone(),
            is_shadow_map: true,
            uses_mask: false,
        }
    }
}

impl Graphics {
    pub(super) fn draw_screen(&self) -> DrawScreen {
        self.target.borrow().draw_screen.clone()
    }

    /// シャドウマップに描いているか。
    pub(super) fn draws_shadow_map(&self) -> bool {
        self.target.borrow().is_shadow_map
    }

    /// シャドウマップに描いていれば`Error`を返す。
    pub(super) fn check_not_shadow_map(&self) -> Result<(), GraphicsError> {
        if self.draws_shadow_map() {
            return Err(GraphicsError::ShadowMapDrawing);
        }
        Ok(())
    }

    /// 裏画面の大きさ。
    pub(super) fn main_size(&self) -> (u32, u32) {
        self.main.borrow().size()
    }

    /// 裏画面を`screen`に替える。
    pub(super) fn replace_main(&self, screen: Screen) {
        let mut target = self.target.borrow_mut();
        if target.draw_screen.is_main() {
            // 以前の画面とともに、そこに描くはずだったものを捨てる。
            self.batch.discard();
            target.screen = screen.clone();
        }
        self.main.replace(screen);
        self.user_image.replace(None);
    }

    /// 描画先を一時的に裏画面にして、`draw`を呼ぶ。マスクは使わない。まだ描いていないものは、先に元の描画先に描く。
    pub(crate) fn draw_on_main(
        &self,
        draw: impl FnOnce() -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.render_vertex()?;
        let target = Target {
            uses_mask: false,
            ..Target::back(&self.main.borrow())
        };
        let target = self.target.replace(target);
        // 失敗しても、描画先は必ず戻す。
        let result = draw().and_then(|()| Ok(self.render_vertex()?));
        self.batch.discard();
        self.target.replace(target);
        result
    }

    /// 裏画面の内容を写した画面を作る。
    pub(crate) fn copy_main(&self) -> Result<Screen, GraphicsError> {
        self.check_not_shadow_map()?;
        let main = self.main_screen()?;
        let (width, height) = main.size();
        let copy = Screen::plain(&self.device, width, height)?;
        self.copy_screen(&main, &copy)?;
        Ok(copy)
    }

    /// 裏画面の内容を、`copy_main`で写したものに戻す。裏画面の大きさが変わっていれば、重なる範囲だけを戻す。
    ///
    /// 写した後にデバイスを作り直していれば、写した内容はなくなっているため、`copy`を手放し、作り直した直後の内容にする。
    pub(crate) fn restore_main(&self, copy: &mut Option<Screen>) -> Result<(), GraphicsError> {
        self.render_vertex()?;
        let main = self.main.borrow().clone();
        copy.take_if(|copy| self.device.check_owner(&copy.texture).is_err());
        let Some(copy) = copy else {
            // SAFETY: ビューは、このコンテキストと同じデバイスで作った。
            unsafe { (self.context()).ClearRenderTargetView(&main.target_view, &[0.0; 4]) };
            return Ok(());
        };
        self.copy_screen(copy, &main)
    }

    fn copy_screen(&self, source: &Screen, dest: &Screen) -> Result<(), GraphicsError> {
        let (source_size, dest_size) = (source.size(), dest.size());
        let rect = Rect::new(
            0,
            0,
            source_size.0.min(dest_size.0) as i32,
            source_size.1.min(dest_size.1) as i32,
        );
        let view = required(source.shader_view.clone(), "CreateShaderResourceView")?;
        self.batch
            .copy(&self.device, dest, (0, 0), &view, source_size, rect)
    }

    /// まだ描いていないものを描き、現在の描画先と、シェーダーの描画先の内容を、読み取るテクスチャに反映する。
    pub(crate) fn resolve_target(&self) -> Result<(), GraphicsError> {
        self.render_vertex()?;
        self.target.borrow().screen.resolve(&self.device);
        for screen in self.shader_target_screens() {
            screen.resolve(&self.device);
        }
        Ok(())
    }

    /// `texture`が現在の描画先か、シェーダーの描画先なら`Error`を返す。画像を入力に使う前に呼ぶ。
    ///
    /// Direct3D 11は、描画先のテクスチャを同時に入力に使うと、入力を黙って外す。
    pub(super) fn check_not_draw_screen(
        &self,
        texture: &GraphTexture,
    ) -> Result<(), GraphicsError> {
        let texture = &texture.gpu()?.texture;
        if *texture == self.target.borrow().screen.texture
            || self.shader_targets.borrow().contains(texture)
        {
            return Err(GraphicsError::DrawScreenInUse);
        }
        Ok(())
    }

    /// 現在の描画先と一緒に使うZバッファ。原典の`Graphics_Hardware_D3D11_SetupUseZBuffer_PF`に当たる。
    pub(crate) fn z_buffer(&self) -> Option<ZBuffer> {
        let target = self.target.borrow();
        if target.is_shadow_map {
            return target.screen.z_buffer();
        }
        let selected = self
            .z_buffer_graph
            .borrow()
            .as_ref()
            .and_then(|graph| graph.resource().texture.screen().ok()??.z_buffer());
        [
            selected,
            target.screen.z_buffer(),
            self.main.borrow().z_buffer(),
        ]
        .into_iter()
        .flatten()
        .find(|z_buffer| target.screen.accepts(z_buffer))
    }

    /// 描画先の`rect`を`color`で塗り、Zバッファの同じ範囲のZ値を`depth`(手前が0、奥が1)にする。`color`が`None`なら、色は変えない。
    ///
    /// シェーダーの描画先の、同じ範囲も塗る。
    pub(crate) fn fill_target(
        &self,
        rect: Rect,
        color: Option<ColorU8>,
        depth: f32,
    ) -> Result<(), GraphicsError> {
        let screen = self.screen()?;
        let z_buffer = self.z_buffer();
        let fill = |screen: &Screen, z_buffer: Option<&ZBuffer>| {
            let (width, height) = screen.size();
            match rect.intersect(Rect::new(0, 0, width as i32, height as i32)) {
                Some(rect) if color.is_some() || z_buffer.is_some() => self.batch.fill(
                    &self.device,
                    screen,
                    rect,
                    color,
                    z_buffer.map(|z_buffer| (z_buffer, depth)),
                ),
                _ => Ok(()),
            }
        };
        fill(&screen, z_buffer.as_ref())?;
        for screen in self.shader_target_screens() {
            fill(&screen, None)?;
        }
        Ok(())
    }

    /// `source`の`rect`を、`dest`の`(x, y)`に写す。範囲は、どちらのテクスチャにも収まっていなければならない。
    pub(super) fn blt(
        &self,
        source: &GraphTexture,
        rect: Rect,
        dest: &GraphTexture,
        (x, y): (i32, i32),
    ) -> Result<(), Error> {
        // 描画先なら、GPUだけで写せる。
        if let Some(screen) = &dest.screen()? {
            self.render_vertex()?;
            let size = (source.width, source.height);
            self.batch.copy(
                &self.device,
                screen,
                (x, y),
                &source.gpu()?.view,
                size,
                rect,
            )?;
            screen.resolve(&self.device);
            return Ok(());
        }
        if matches!(dest.format, TextureFormat::Compressed(_)) {
            return Err(image_error(ImageError::UnsupportedFormat));
        }
        self.write_converted(source.read(self, rect)?, dest, (x, y))
    }

    /// `image`を`dest`の形式に変換し、最初の面の`(x, y)`に書き込む。ない色の成分は0、アルファは最大値にする。
    ///
    /// 範囲は、`dest`に収まっていなければならない。
    pub(super) fn write_converted(
        &self,
        mut image: BaseImage,
        dest: &GraphTexture,
        (x, y): (i32, i32),
    ) -> Result<(), Error> {
        let TextureFormat::Normal(color_data) = dest.format else {
            return Err(image_error(ImageError::UnsupportedFormat));
        };
        if let ColorData::Channels(format) = image.color_data()
            && format.channel_num() < 3
        {
            // ない成分の値を、GPUで写すときと同じにする。
            let format = ChannelFormat::new(4, format.channel_type()).map_err(image_error)?;
            image = surfaces::convert(&image, format.into(), AlphaSource::Source)
                .map_err(image_error)?;
        }
        let mut converted =
            BaseImage::new(image.width(), image.height(), color_data).map_err(image_error)?;
        let options = ColorMatchBltOptions {
            alpha: AlphaSource::Source,
            ..Default::default()
        };
        image
            .color_match_blt(image.rect(), &mut converted, 0, 0, &options)
            .map_err(image_error)?;
        let rect = Rect::new(x, y, x + image.width() as i32, y + image.height() as i32);
        dest.write(self, 1, rect, &converted)
    }
}

impl Inner {
    /// 表画面に描いていれば、前の表示から一定の時間が過ぎているかを返す。
    fn needs_front_copy(&self) -> bool {
        self.window.is_active()
            && match self.graphics.get() {
                Ok(graphics) => {
                    !graphics.draws_shadow_map()
                        && matches!(graphics.target.borrow().draw_screen, DrawScreen::Front)
                        && graphics.front_copied_at.get().elapsed() >= FRONT_COPY_INTERVAL
                }
                // デバイスを作り直せなかったときは、表示する処理で、もう一度作り直す。
                Err(_) => self.graphics.recovery.draws_front(),
            }
    }
}

/// `rect`が空か、`size`からはみ出していれば`Error`を返す。
pub(super) fn check_rect((width, height): (u32, u32), rect: Rect) -> Result<(), Error> {
    if Rect::new(0, 0, width as i32, height as i32).contains_rect(rect) {
        Ok(())
    } else {
        Err(image_error(ImageError::InvalidRect(rect)))
    }
}

/// `rect`と同じ大きさで、左上が`(x, y)`の範囲。右下は、`i32`の上限に収める。
///
/// `rect`は、画像の内側になければならない。大きさは上限以下なので、収めるのは位置が極端なときだけである。
pub(super) fn moved_rect(rect: Rect, (x, y): (i32, i32)) -> Rect {
    Rect::new(
        x,
        y,
        x.saturating_add(rect.width() as i32),
        y.saturating_add(rect.height() as i32),
    )
}

pub(super) fn not_screen(name: &'static str) -> Error {
    CoreError::invalid_argument(name, "描画先にできる画像ではありません").into()
}

fn no_z_buffer(name: &'static str) -> Error {
    CoreError::invalid_argument(name, "Zバッファを持つ画像ではありません").into()
}

/// 描画先にできる画像を作る設定。
pub(super) fn screen_options(use_alpha: bool) -> GraphOptions {
    GraphOptions {
        draw_valid: Some(ScreenOptions {
            alpha_channel: use_alpha,
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// 描画先の関数です。
impl Dx {
    /// 描画先にできる画像を作ります。`MakeScreen`に当たります。
    ///
    /// `use_alpha`は、画像を描くときに、アルファを不透明度として使えるようにするかです。
    /// 最初は、すべての成分が0です。`true`なら透明、`false`なら黒になります。
    /// 専用の16ビットのZバッファを持ちます。
    ///
    /// ほかの設定は、[`GraphOptions::draw_valid`]を[`Dx::make_graph_with_options`]に渡して指定します。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, player: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::DrawScreen;
    ///
    /// let screen = dx.make_screen(320, 240, true)?;
    /// dx.set_draw_screen(&screen)?;
    /// dx.clear_draw_screen()?;
    /// dx.draw_graph(10, 20, player, true)?;
    ///
    /// dx.set_draw_screen(DrawScreen::Back)?;
    /// dx.draw_graph(0, 0, &screen, true)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Dx::make_graph_with_options`]と同じです。
    pub fn make_screen(&self, width: u32, height: u32, use_alpha: bool) -> Result<Graph, Error> {
        self.make_graph_with_options(width, height, &screen_options(use_alpha))
    }

    /// 描画先を設定します。`SetDrawScreen`に当たります。既定値は[`DrawScreen::Back`]です。
    ///
    /// 描く範囲([`Dx::set_draw_area`])を、新しい描画先の全体に戻します。カメラとワールド行列も、新しい描画先に
    /// 合わせた既定の状態に戻します([`Dx::set_def_transform_matrix`])。
    /// 戻さないようにするには、[`Dx::set_use_set_draw_screen_setting_reset`]を使います。
    ///
    /// 描画先の内容は変わりません。
    ///
    /// 描画先にしている画像は、[`Dx::draw_graph`]などで描けません。先に描画先を替えてください。
    /// [`Dx::derivation_graph`]などで作った、テクスチャの一部だけを使う画像は、描画先にできません。
    ///
    /// キューブマップの面と、小さいミップマップに描くときは、[`GraphSurface`]を渡します。小さいミップマップでは、
    /// マルチサンプルを使いません。画像が専用のZバッファを持つなら、小さいミップマップも、それぞれ専用のZバッファを持ちます。
    ///
    /// 描画先にしている画像の[`Graph`]をすべて破棄しても、描画先を替えるまで画像は残ります。
    ///
    /// 表画面から替えるときは、先に画面を表示します。
    ///
    /// # Errors
    ///
    /// - [`DrawScreen::External`]の条件を満たさないとき: [`Dx::set_draw_screen_id3d11_render_target_view`]のエラー
    /// - 描画先にできない画像か、画像にない面かミップマップのとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のとき、先に呼んだ描画に失敗したとき、描画先のビューを作れないとき: [`Error::Graphics`]
    /// - 表画面から替えるときに、画面を表示できないとき: [`Dx::screen_flip`]と同じエラー
    ///
    /// 失敗したときは、描画先を変えません。
    pub fn set_draw_screen(&self, draw_screen: impl Into<DrawScreen>) -> Result<(), Error> {
        let draw_screen = draw_screen.into().normalized();
        let graphics = self.enter().graphics.get()?;
        graphics.check_not_shadow_map()?;
        let mut screen = draw_screen.screen(self.enter(), &graphics)?;
        let mut graphics = graphics;
        if matches!(graphics.draw_screen(), DrawScreen::Front) {
            // 表示する間に、デバイスを作り直すことがある。
            drop((screen, graphics));
            self.screen_flip()?;
            graphics = self.enter().graphics.get()?;
            screen = draw_screen.screen(self.enter(), &graphics)?;
        }
        graphics.resolve_target()?;
        // 表示する間に、画面の大きさが変わっていることがある。
        let screen = screen.unwrap_or_else(|| graphics.main.borrow().clone());
        let reset = self.use_set_draw_screen_setting_reset();
        self.enter().graphics.update_transform(|transform| {
            if reset {
                transform.reset(screen.size())
            } else {
                transform.set_screen_size(screen.size());
                Ok(())
            }
        })?;
        graphics.front_copied_at.set(Instant::now());
        if let DrawScreen::GraphSurface(surface) = &draw_screen {
            surface.keep_mip_maps(&screen);
        }
        let old = graphics.target.replace(Target::new(draw_screen, screen));
        self.update_draw_setting(|setting| {
            if reset {
                setting.reset_area();
            }
        });
        // 画像の破棄は、利用者の作成元を破棄することがあるため、設定を終えてから行う。
        drop(old);
        Ok(())
    }

    /// 現在の描画先を返します。`GetDrawScreen`と`GetActiveGraph`に当たります。
    ///
    /// 描画を使わない設定では、[`DrawScreen::Back`]を返します。[`Dx::shadow_map_draw`]でシャドウマップに描いている間は、
    /// 描き終えた後の描画先を返します。
    #[doc(alias = "GetActiveGraph")]
    pub fn draw_screen(&self) -> DrawScreen {
        let state = &self.enter().graphics;
        state.get().map_or_else(
            |_| state.recovery.draw_screen(),
            |graphics| graphics.draw_screen(),
        )
    }

    /// 現在の描画先の幅と高さを返します。`GetDrawScreenSize`に当たります。
    ///
    /// [`Dx::shadow_map_draw`]でシャドウマップに描いている間は、シャドウマップの大きさを返します。
    pub fn draw_screen_size(&self) -> (u32, u32) {
        let inner = self.enter();
        match inner.graphics.get() {
            Ok(graphics) => graphics.target.borrow().screen.size(),
            Err(_) => {
                (inner.graphics.recovery.draw_size()).unwrap_or_else(|| inner.window.screen_size())
            }
        }
    }

    /// [`Dx::set_draw_screen`]が、描く範囲とカメラ、ワールド行列を既定の状態に戻すかを設定します。
    /// `SetUseSetDrawScreenSettingReset`に当たります。
    ///
    /// 既定値は`true`です。`false`にすると、[`Dx::set_draw_area`]で設定した範囲のうち、新しい描画先の
    /// 内側にある部分に描きます。元の描画先からはみ出していた部分も、新しい描画先の内側なら含みます。
    /// カメラの行列は変わりません。その後に射影、画面の中心、3D描画の拡大率を設定すると、設定した行列を新しい描画先の
    /// 大きさに合わせます。
    pub fn set_use_set_draw_screen_setting_reset(&self, reset: bool) {
        self.update_draw_setting(|setting| setting.reset_on_set_draw_screen = reset);
    }

    /// [`Dx::set_draw_screen`]が、描く範囲とカメラ、ワールド行列を既定の状態に戻すかを返します。
    /// `GetUseSetDrawScreenSettingReset`に当たります。
    pub fn use_set_draw_screen_setting_reset(&self) -> bool {
        self.draw_setting().reset_on_set_draw_screen
    }

    /// 描画先にできる画像かを返します。`CheckDrawValidGraph`に当たります。
    ///
    /// # Errors
    ///
    /// - 終了した[`Dx`]か別の[`Dx`]で作った画像のとき、[`Error::HandleOwnerMismatch`]を返します。
    /// - デバイスが失われたときに捨てた画像のとき、[`GraphicsError::GraphDeleted`]を返します。
    pub fn check_draw_valid_graph(&self, graph: &Graph) -> Result<bool, Error> {
        Ok(graph.get(self.enter())?.is_draw_valid())
    }

    /// `source`の`rect`の画素を、`dest`の左上が`(dest_x, dest_y)`の範囲に写します。`BltDrawValidGraph`に当たります。
    ///
    /// アルファも写します。描画の設定は使いません。`dest`にミップマップがあれば、作り直します。
    /// ただし、小さいミップマップを描画先にした画像では変わりません([`ScreenOptions::mip_levels`])。
    /// `source`は、描画先にできない画像でもかまいません。
    ///
    /// 形式が違えば変換します。`source`にない色の成分は0、アルファは最大値になります。
    /// `dest`が描画先にできない画像のときは、表せない細かさの値を切り捨てます。また、GPUの処理が終わるのを
    /// 待つため、時間がかかります。
    ///
    /// # Errors
    ///
    /// - `source`が現在の描画先か、[`Dx::set_render_target_to_shader`]の描画先のとき: [`GraphicsError::DrawScreenInUse`]
    /// - `source`と`dest`が同じテクスチャを使うときと、どちらかがキューブマップのとき: [`CoreError::InvalidArgument`]
    /// - `rect`が空か、`source`からはみ出すとき: 値が`rect`の[`ImageError::InvalidRect`]
    /// - 写す先が`dest`からはみ出すとき: 値が写す先の範囲の[`ImageError::InvalidRect`]
    /// - `dest`が圧縮形式のときと、`dest`が描画先にできない画像で`source`が圧縮形式のとき:
    ///   [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のときと、描画に失敗したとき: [`Error::Graphics`]
    pub fn blt_draw_valid_graph(
        &self,
        source: &Graph,
        rect: Rect,
        dest_x: i32,
        dest_y: i32,
        dest: &Graph,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let (source, dest) = (source.get(inner)?, dest.get(inner)?);
        let graphics = inner.graphics.get()?;
        for (name, graph) in [("source", source), ("dest", dest)] {
            if graph.texture.cube_map {
                let reason = "キューブマップは使えません";
                return Err(CoreError::invalid_argument(name, reason).into());
            }
        }
        if Rc::ptr_eq(&source.texture, &dest.texture) {
            let reason = "同じテクスチャの画像には写せません";
            return Err(CoreError::invalid_argument("dest", reason).into());
        }
        graphics.check_not_draw_screen(&source.texture)?;
        check_rect(source.size(), rect)?;
        check_rect(dest.size(), moved_rect(rect, (dest_x, dest_y)))?;
        // それぞれのテクスチャの座標に直す。
        let (source_area, dest_area) = (source.area.pixels, dest.area.pixels);
        let rect = Rect::new(
            source_area.left + rect.left,
            source_area.top + rect.top,
            source_area.left + rect.right,
            source_area.top + rect.bottom,
        );
        let position = (dest_area.left + dest_x, dest_area.top + dest_y);
        graphics.blt(&source.texture, rect, &dest.texture, position)
    }

    /// 現在の描画先のZバッファを、最も遠い値(1.0)にします。`ClearDrawScreenZBuffer`に当たります。
    ///
    /// Zバッファがなければ、何もしません。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のとき、シャドウマップに描いている間([`Dx::shadow_map_draw`])に呼んだとき、
    /// 先に呼んだ描画に失敗したときは、[`Error::Graphics`]を返します。
    pub fn clear_draw_screen_z_buffer(&self) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        graphics.check_not_shadow_map()?;
        graphics.render_vertex()?;
        if let Some(z_buffer) = graphics.z_buffer() {
            z_buffer.clear(&graphics.device);
        }
        Ok(())
    }

    /// 現在の描画先のZバッファのうち、`rect`の内側を最も遠い値(1.0)にします。
    /// 引数を付けた`ClearDrawScreenZBuffer`に当たります。
    ///
    /// 描画先からはみ出した部分は無視します。Zバッファか、重なる部分がなければ、何もしません。
    ///
    /// # Errors
    ///
    /// [`Dx::clear_draw_screen_z_buffer`]と同じです。
    pub fn clear_draw_screen_z_buffer_rect(&self, rect: Rect) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        Ok(graphics.fill_target(rect, None, CLEAR_DEPTH)?)
    }

    /// 描画に使うZバッファを、`graph`の最も大きいミップマップのものにします。`SetDrawZBuffer`に当たります。
    ///
    /// `None`(既定値)なら、描画先に合わせて選びます。画像では専用のZバッファを、なければ画面のものを使います。
    /// `graph`のZバッファと、大きさかマルチサンプルの設定が違う描画先では、`None`と同じように選びます。
    /// 画面のZバッファも、大きさとマルチサンプルの設定が同じ描画先だけで使います。
    ///
    /// この設定は、[`Dx::set_draw_screen`]を呼んでも残ります。
    ///
    /// # Errors
    ///
    /// - 描画先にできない画像か、Zバッファを持たない画像のとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のときと、先に呼んだ描画に失敗したとき: [`Error::Graphics`]
    pub fn set_draw_z_buffer(&self, graph: Option<&Graph>) -> Result<(), Error> {
        let inner = self.enter();
        if let Some(graph) = graph {
            let screen = graph.screen(inner)?.ok_or_else(|| not_screen("graph"))?;
            screen.z_buffer().ok_or_else(|| no_z_buffer("graph"))?;
        }
        let graphics = inner.graphics.get()?;
        graphics.render_vertex()?;
        let old = graphics.z_buffer_graph.replace(graph.cloned());
        drop(old);
        Ok(())
    }

    /// 描画先にできる画像の、専用のZバッファを設定します。`SetUseGraphZBuffer`に当たります。
    /// すべてのミップマップに適用します。
    ///
    /// `None`なら、Zバッファを解放します。`Some`なら、指定したビット数のZバッファを作り、最も遠い値(1.0)にします。
    /// すでに同じビット数のZバッファがあれば、何もしません。画像の色は変わりません。
    ///
    /// # Errors
    ///
    /// - 描画先にできない画像のとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のとき、先に呼んだ描画に失敗したとき、Zバッファを作れないとき: [`Error::Graphics`]
    pub fn set_use_graph_z_buffer(
        &self,
        graph: &Graph,
        bit_depth: Option<ZBufferBitDepth>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let screen = graph.screen(inner)?.ok_or_else(|| not_screen("graph"))?;
        let graphics = inner.graphics.get()?;
        graphics.render_vertex()?;
        Ok(screen.set_z_buffer(&graphics.device, bit_depth)?)
    }

    /// `source`のZバッファの内容を、`dest`のZバッファに複製します。`CopyGraphZBufferImage`に当たります。
    ///
    /// 最も大きいミップマップのZバッファだけを複製します。
    ///
    /// # Errors
    ///
    /// - どちらかが、描画先にできない画像か、Zバッファを持たない画像のとき: [`CoreError::InvalidArgument`]
    /// - 大きさかZバッファのビット数が違うときと、マルチサンプルの画像のとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 機能レベルが10.1より低いとき: [`GraphicsError::UnsupportedFeatureLevel`]
    /// - 描画を使わない設定のときと、先に呼んだ描画に失敗したとき: [`Error::Graphics`]
    pub fn copy_graph_z_buffer_image(&self, dest: &Graph, source: &Graph) -> Result<(), Error> {
        let inner = self.enter();
        let z_buffer = |name, graph: &Graph| {
            let screen = graph.screen(inner)?.ok_or_else(|| not_screen(name))?;
            screen.z_buffer().ok_or_else(|| no_z_buffer(name))
        };
        let (dest, source) = (z_buffer("dest", dest)?, z_buffer("source", source)?);
        let graphics = inner.graphics.get()?;
        if !source.can_copy_to(&dest) {
            let reason = "大きさとビット数が同じで、マルチサンプルでないZバッファが必要です";
            return Err(CoreError::invalid_argument("source", reason).into());
        }
        graphics.render_vertex()?;
        if source.texture != dest.texture {
            if !graphics.device.feature_level.can_copy_z_buffer() {
                return Err(GraphicsError::UnsupportedFeatureLevel {
                    required: FeatureLevel::Z_BUFFER_COPY,
                }
                .into());
            }
            // SAFETY: 2つのテクスチャは、同じデバイスで作った、同じ大きさと形式の別のもので、マルチサンプルではない。
            // Zバッファを複製先に使える機能レベルであることを確かめた。
            unsafe {
                graphics
                    .context()
                    .CopyResource(&dest.texture, &source.texture);
            }
        }
        Ok(())
    }

    /// `samples`個のサンプルで使える、マルチサンプルの品質の最大値を返します。`GetMultiSampleQuality`に当たります。
    ///
    /// `options`の形式とZバッファで調べます。[`ScreenOptions::multi_sample`]は使いません。
    /// そのサンプル数を使えなければ`None`を返します。1個ではマルチサンプルにならず、`Some(0)`を返します。
    ///
    /// # Errors
    ///
    /// - 描画を使わない設定のとき: [`GraphicsError::Disabled`]
    /// - 描画先に使える形式がないとき: [`ImageError::UnsupportedFormat`]
    pub fn multi_sample_quality(
        &self,
        samples: u32,
        options: &ScreenOptions,
    ) -> Result<Option<u32>, Error> {
        let graphics = self.enter().graphics.get()?;
        let graph_options = GraphOptions {
            draw_valid: Some(*options),
            ..Default::default()
        };
        let format = graphics.screen_format(&graph_options)?;
        let levels = quality_levels(&graphics.device, format, options.z_buffer, samples);
        Ok(levels.checked_sub(1))
    }

    /// 同時に描画先にできる画像の数を返します。`GetMultiDrawScreenNum`に当たります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のとき、[`GraphicsError::Disabled`]を返します。
    pub fn multi_draw_screen_num(&self) -> Result<u32, Error> {
        Ok(self
            .enter()
            .graphics
            .get()?
            .device
            .feature_level
            .multi_draw_screen_num())
    }

    /// 表画面に描いていれば、一定の間隔で画面を表示する。
    pub(crate) fn copy_front_screen(&self) -> Result<(), Error> {
        if self.enter().needs_front_copy() {
            let result = self.screen_flip();
            if let Ok(graphics) = self.enter().graphics.get() {
                graphics.front_copied_at.set(Instant::now());
            }
            result?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color_data(
        channel_num: u8,
        channel_type: ChannelType,
        alpha_channel: bool,
        bit_depth: GraphColorBitDepth,
        supports: impl Fn(ColorData) -> bool,
    ) -> Result<ColorData, ImageError> {
        let options = ScreenOptions {
            alpha_channel,
            channel_format: channel_format(channel_num, channel_type),
            ..Default::default()
        };
        options.color_data(bit_depth, supports)
    }

    #[test]
    fn 成分の数と型からテクスチャの形式を選ぶ() {
        use ChannelType::*;
        use GraphColorBitDepth::*;

        let channels = |num, channel_type| ColorData::from(channel_format(num, channel_type));
        for bit_depth in [Bit16, Bit32] {
            for channel_type in [U8, U16, F16, F32] {
                for alpha in [false, true] {
                    for (num, texture_num) in [(1, 1), (2, 2), (3, 4), (4, 4)] {
                        let expected = match (channel_type, texture_num, alpha, bit_depth) {
                            // アルファのない8ビットの4成分だけは、アルファを持たない形式にする。
                            (U8, 4, false, Bit16) => ColorData::R5G6B5,
                            (U8, 4, false, Bit32) => ColorData::XRGB8,
                            _ => channels(texture_num, channel_type),
                        };
                        assert_eq!(
                            color_data(num, channel_type, alpha, bit_depth, |_| true),
                            Ok(expected),
                            "{num} {channel_type:?} {alpha} {bit_depth:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn 扱えない形式は広い形式に替える() {
        use ChannelType::*;
        use GraphColorBitDepth::*;

        let channels = |num, channel_type| ColorData::from(channel_format(num, channel_type));
        // 要求した形式と、扱えない形式を順に増やしたときに選ぶ形式。
        for (num, channel_type, alpha, bit_depth, order) in [
            (
                4,
                U8,
                false,
                Bit16,
                vec![ColorData::R5G6B5, ColorData::XRGB8, channels(4, U8)],
            ),
            (4, U8, true, Bit16, vec![channels(4, U8)]),
            (
                1,
                U16,
                false,
                Bit32,
                vec![channels(1, U16), channels(2, U16), channels(4, U16)],
            ),
            (
                2,
                F32,
                true,
                Bit32,
                vec![
                    channels(2, F32),
                    channels(4, F32),
                    channels(2, F16),
                    channels(4, F16),
                ],
            ),
        ] {
            for unsupported in 0..=order.len() {
                let result = color_data(num, channel_type, alpha, bit_depth, |color_data| {
                    !order[..unsupported].contains(&color_data)
                });
                let expected = order
                    .get(unsupported)
                    .copied()
                    .ok_or(ImageError::UnsupportedFormat);
                assert_eq!(result, expected, "{num} {channel_type:?} {unsupported}");
            }
        }
    }
}
