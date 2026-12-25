//! Direct3D 11による描画。
//!
//! 描画の機能を追加する作業単位は、このディレクトリに独立したファイルを作る。
//! デバイスには`Inner::graphics`の`Graphics`から触れる。図形は`Graphics::draw_vertices`でまとめて描く。
//! デバイスコンテキストを直接使うときは、先に`Graphics::render_vertex`を呼び、必要な状態をすべて設定する。

mod batch;
mod billboard;
mod blend;
mod blend_graph;
mod camera;
mod constant_buffer;
mod contents;
mod depth_fog;
mod device;
mod display;
mod filter;
mod frame;
mod glyph;
mod graph;
mod graph_create;
mod graph_div;
mod graph_load;
mod graph_lock;
mod graph_options;
mod graph_source;
mod interop;
mod layout;
mod light;
mod lighting;
mod mask;
mod material;
mod model;
mod output;
mod paint;
mod polygon;
mod presenter;
mod readback;
mod recovery;
mod render_target;
mod screen;
mod shader;
mod shader_code;
mod shader_constants;
mod shader_draw;
mod shader_target;
mod shadow_map;
mod shape2d;
mod shape3d;
mod sprite;
mod state;
mod surfaces;
mod swap_chain;
mod toon;
mod transform;
mod user_shader;
mod vertex_buffer;

use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use dxrust_core::ColorU8;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11DeviceContext1,
    ID3D11RenderTargetView,
    ID3D11ShaderResourceView,
};

use self::{
    batch::{Batch, BlendTexture, BufferDraw, Destination, Vertex},
    device::Device,
    frame::FrameInfo,
    graph::GraphTexture,
    light::LightState,
    lighting::Lighting,
    mask::MaskState,
    output::{FlipTarget, PauseGraph},
    presenter::Presenter,
    recovery::RecoveryState,
    render_target::Target,
    screen::{CLEAR_DEPTH, ScreenDesc},
    shader_constants::ShaderConstantBuffers,
    shader_draw::ShaderDrawBuffers,
    shader_target::ShaderTargets,
    shape2d::ShapeTextures,
    state::DrawState,
    swap_chain::SwapChain,
    transform::Transform,
    user_shader::{DefaultVertexShaders, UserShaderSetting},
};
#[cfg(feature = "testing")]
pub(crate) use self::{
    batch::{Geometry, Topology},
    shader::compile_all_shaders,
    user_shader::ShaderDraw,
};
pub use self::{
    billboard::{BillboardStyle, RotaGraph3dStyle},
    blend::{Blend, BlendDesc, BlendMode, BlendOp, CustomBlend},
    blend_graph::{BlendGraph, BlendGraphPosMode, BlendGraphType},
    camera::CameraClip,
    constant_buffer::{ShaderConstant, ShaderConstantBuffer},
    depth_fog::{Culling, FogMode, TextureAddressMode, WriteZMode},
    device::{AdapterLuid, FeatureLevel},
    display::{
        DisplayInfo,
        DisplayMode,
        FullScreenResolutionMode,
        FullScreenScalingMode,
        ScreenState,
        UseDisplay,
        VideoMemorySize,
    },
    filter::{
        BrightClipType,
        DownScaleDiv,
        GaussPixelWidth,
        GraphBlend,
        GraphBlendScalingFilterMode,
        GraphFilter,
        GraphFilterBltBlendMode,
        HueType,
        RgbaSelect,
    },
    graph::Graph,
    graph_div::GraphDivision,
    graph_load::AsyncGraphSource,
    graph_lock::GraphLock,
    graph_options::{GraphColorBitDepth, GraphOptions, TransColor},
    graph_source::{AlphaMasked, BmpImage, GraphData, GraphSource, ResourceGraph},
    interop::ExternalScreen,
    light::{Light, LightRangeAtten, LightType},
    mask::{Mask, MaskChannel, MaskTransMode},
    material::MaterialParam,
    model::ModelDrawMode,
    polygon::{PolygonVertex, PrimitiveType, Vertex2d, Vertex3d},
    readback::ImageSaveType,
    render_target::{DrawScreen, MultiSample, ScreenOptions, ZBufferBitDepth},
    shader_draw::{
        ShaderVertex2d,
        ShaderVertex3d,
        Vertex2dShader,
        calc_polygon_binormal_and_tangents_to_shader,
        calc_polygon_indexed_binormal_and_tangents_to_shader,
    },
    shader_target::GraphSurface,
    shadow_map::ShadowMap,
    shape2d::{LineData, PointData, RectData, ShapeStyle},
    shape3d::{CubeData, SurfaceColor},
    sprite::{ChipMap, CircleGaugeStyle, RotaGraphStyle},
    state::{CmpType, DrawMode},
    swap_chain::SwapEffect,
    user_shader::{GeometryShader, PixelShader, ShaderModel, ShaderType, VertexShader},
    vertex_buffer::{BufferIndex, BufferVertex, IndexBuffer, Vertex3dShader, VertexBuffer},
};
pub(crate) use self::{
    contents::Restoring,
    depth_fog::{
        IDENTITY_TEXTURE_TRANSFORM,
        TextureTransform,
        matrix_texture_transform,
        texture_transform,
    },
    display::{
        DeviceName,
        current_mode,
        device_modes,
        enable_dpi_awareness,
        monitor_at,
        monitor_info,
        monitors,
        query_video_memory,
        select_display_mode,
    },
    glyph::{Corner, GlyphTexture},
    graph::GraphSupport,
    graph_load::PreparedModelGraph,
    layout::{ImageView, visible_area},
    mask::mask_value,
    material::check_color,
    model::{
        MaterialExtra,
        ModelBuffers,
        ModelDrawSetting,
        ModelGlobalSetting,
        ModelPainter,
        ModelSource,
        ModelTextureSource,
        blend_mode,
        cmp_type,
        culling,
        filter_draw_mode,
        to_address_mode,
        to_compare_function,
        to_draw_blend_mode,
        to_filter_mode,
        to_mesh_culling,
        to_texture_address_mode,
    },
    polygon::{check_finite, check_position},
    recovery::ignore_device_lost,
    screen::Screen,
    state::{DrawSetting, Transparency},
    transform::check_matrix,
};
use crate::{
    CoreError,
    Dx,
    DxBuilder,
    Error,
    GraphicsError,
    Rect,
    app::Inner,
    callback::PanicStore,
    system::now_sys_performance_count,
    window::WindowConfig,
};

/// 最小化中に垂直同期を待てないとき、代わりに待つ時間。60Hzの1周期に近い値。
const MINIMIZED_WAIT: Duration = Duration::from_millis(16);

/// 初期化前の、描画の設定。
#[derive(Debug, Clone)]
pub(crate) struct GraphicsConfig {
    not_draw: bool,
    wait_vsync: bool,
    device: device::DeviceConfig,
    swap_effect: SwapEffect,
    multi_sample: MultiSample,
    z_buffer_bit_depth: ZBufferBitDepth,
    /// 設定していなければ`None`。
    scaling: Option<FullScreenScalingMode>,
    emulation_320x240: bool,
}

impl Default for GraphicsConfig {
    fn default() -> Self {
        Self {
            not_draw: false,
            wait_vsync: true,
            device: device::DeviceConfig::default(),
            swap_effect: SwapEffect::default(),
            multi_sample: MultiSample::default(),
            z_buffer_bit_depth: ZBufferBitDepth::default(),
            scaling: None,
            emulation_320x240: false,
        }
    }
}

impl GraphicsConfig {
    fn screen_desc(&self) -> ScreenDesc {
        ScreenDesc {
            multi_sample: self.multi_sample,
            z_buffer: Some(self.z_buffer_bit_depth),
            ..Default::default()
        }
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        self.device.validate()
    }

    fn scaling(&self) -> FullScreenScalingMode {
        self.scaling.unwrap_or(if self.emulation_320x240 {
            FullScreenScalingMode::Nearest
        } else {
            FullScreenScalingMode::Bilinear
        })
    }
}

/// 初期化後の、描画の状態。
pub(crate) struct GraphicsState {
    /// 描画を使わない設定と、終了処理の後は`None`。
    graphics: RefCell<Option<Rc<Graphics>>>,
    background: Cell<[u8; 4]>,
    wait_vsync: Cell<bool>,
    scaling: Cell<FullScreenScalingMode>,
    draw_setting: Cell<DrawSetting>,
    transform: RefCell<Transform>,
    lights: LightState,
    model: Cell<ModelGlobalSetting>,
    filter_blend_mode: Cell<GraphFilterBltBlendMode>,
    graph_blend_scaling: Cell<GraphBlendScalingFilterMode>,
    frame: Cell<FrameInfo>,
    config: GraphicsConfig,
    /// デバイスの作り直しの状態。
    pub(crate) recovery: RecoveryState,
    /// 画面を表示している途中か。
    showing: Cell<bool>,
    /// 非アクティブか最小化で、メインループが止まっているか。
    pub(crate) waiting: Cell<bool>,
}

impl GraphicsState {
    pub(crate) fn new(config: &GraphicsConfig, screen_size: (u32, u32)) -> Result<Self, CoreError> {
        Ok(Self {
            graphics: RefCell::new(None),
            background: Cell::new([0; 4]),
            wait_vsync: Cell::new(config.wait_vsync),
            scaling: Cell::new(config.scaling()),
            draw_setting: Cell::default(),
            transform: RefCell::new(Transform::new(screen_size)?),
            lights: LightState::default(),
            model: Cell::default(),
            filter_blend_mode: Cell::default(),
            graph_blend_scaling: Cell::default(),
            frame: Cell::default(),
            config: config.clone(),
            recovery: RecoveryState::default(),
            showing: Cell::default(),
            waiting: Cell::default(),
        })
    }

    /// 描画の資源を返す。借用を残さないように、共有の値を返す。
    pub(crate) fn get(&self) -> Result<Rc<Graphics>, GraphicsError> {
        self.graphics
            .borrow()
            .clone()
            .ok_or_else(|| self.recovery.unavailable())
    }

    pub(crate) fn draw_setting(&self) -> DrawSetting {
        self.draw_setting.get()
    }

    pub(crate) fn set_draw_setting(&self, setting: DrawSetting) {
        self.draw_setting.set(setting);
    }

    /// すべてのモデルに共通の設定を変える。
    pub(crate) fn update_model_setting(&self, update: impl FnOnce(&mut ModelGlobalSetting)) {
        let mut setting = self.model.get();
        update(&mut setting);
        self.model.set(setting);
    }

    /// 扱えるテクスチャの大きさの上限を返す。描画を使わない設定と、デバイスを作り直せていない間は、`u32::MAX`を返す。
    pub(crate) fn max_texture_size(&self) -> u32 {
        self.get()
            .map_or(u32::MAX, |graphics| graphics.max_texture_size())
    }

    /// 新しい大きさの描画画面を作る。描画を使わない設定では`None`を返す。
    pub(crate) fn prepare_screen(
        &self,
        width: u32,
        height: u32,
    ) -> Result<Option<Screen>, GraphicsError> {
        match self.get() {
            Ok(graphics) => {
                graphics.check_not_shadow_map()?;
                // 画像に描くものが、替える前の画面のZバッファを使うことがある。
                graphics.render_vertex()?;
                Screen::new(&graphics.device, width, height, &graphics.main_desc).map(Some)
            }
            Err(GraphicsError::Disabled) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// 描画画面を、`prepare_screen`が作ったものに替える。
    ///
    /// `prepare_screen`の後でデバイスを作り直していれば、`screen`は使わずに、必要なら今のデバイスで作る。
    /// 描画画面が描画先なら、描く範囲とカメラを既定の状態に戻す。画像が描画先なら、描画先もカメラも変えない。
    pub(crate) fn replace_screen(
        &self,
        screen: Option<Screen>,
        screen_size: (u32, u32),
    ) -> Result<(), Error> {
        let graphics = self.get().ok();
        let draws_main = match &graphics {
            Some(graphics) => graphics.draw_screen().is_main(),
            None => self.recovery.draws_main(),
        };
        if draws_main {
            self.transform.borrow_mut().reset(screen_size)?;
            let mut setting = self.draw_setting.get();
            setting.reset_area();
            self.draw_setting.set(setting);
        }
        let Some(graphics) = graphics else {
            return Ok(());
        };
        let screen = screen.filter(|screen| graphics.device.check_owner(&screen.texture).is_ok());
        let screen = match screen {
            Some(screen) => screen,
            // 新しい大きさになってから、デバイスを作り直した。
            None if graphics.main_size() == screen_size => return Ok(()),
            None => {
                let (width, height) = screen_size;
                Screen::new(&graphics.device, width, height, &graphics.main_desc)?
            }
        };
        graphics.replace_main(screen);
        Ok(())
    }

    /// 描画画面の大きさが`screen_size`か。描画画面がなければ`true`を返す。
    pub(crate) fn main_fits(&self, screen_size: (u32, u32)) -> bool {
        self.get()
            .map_or(true, |graphics| graphics.main_size() == screen_size)
    }

    /// 描画の資源を手放す。
    pub(crate) fn release(&self, panics: &PanicStore) {
        // 設定した画像の破棄は、利用者の作成元を破棄することがある。
        panics.catch(|| self.recovery.release());
        let graphics = self.graphics.borrow_mut().take();
        if let Some(graphics) = graphics {
            let context = graphics.device.context.clone();
            panics.catch(|| drop(graphics));
            // 画像などのハンドルがデバイスを使い続けていても、同じウィンドウをもう一度使えるようにする。
            device::release_unused(&context);
        }
    }

    pub(crate) fn background_color(&self) -> [f32; 4] {
        self.background.get().map(|value| f32::from(value) / 255.0)
    }
}

/// 描画画面の表示方法。
pub(crate) struct Composition {
    /// 描画画面のうち、表示する範囲。`None`なら全体。
    pub(crate) display_area: Option<Rect>,
    /// 表示先の上端の、画面を表示しない高さ。
    pub(crate) top: u32,
    /// `Some`なら、その大きさにして左上に合わせる。`None`なら、縦横比を保って収まる大きさにし、中央に置く。
    pub(crate) image: Option<(u32, u32)>,
    pub(crate) scaling: FullScreenScalingMode,
}

impl Composition {
    /// 大きさが`source`の画面のうち転送する範囲と、大きさが`target`の表示先の中での位置を返す。
    fn rects(&self, source: (u32, u32), target: (u32, u32)) -> (Rect, Rect) {
        // 画面の大きさを変えている途中でも、`source`からはみ出さないように、`source`の大きさから求める。
        let area = layout::visible_area(source, self.display_area).unwrap_or(Rect::new(
            0,
            0,
            source.0 as i32,
            source.1 as i32,
        ));
        let rest = (target.0, target.1.saturating_sub(self.top));
        let image = layout::image_rect(source, rest, self.image);
        let top = self.top as i32;
        let dest = Rect::new(image.left, image.top + top, image.right, image.bottom + top);
        (area, dest)
    }
}

/// 描画の資源。
pub(crate) struct Graphics {
    pub(crate) device: Device,
    /// 描画画面(裏画面)。表示するのは、必ずこの画面になる。
    main: RefCell<Screen>,
    main_desc: ScreenDesc,
    /// 現在の描画先。
    target: RefCell<Target>,
    /// 利用者のシェーダーが同時に描く、2つ目以降の描画先。
    shader_targets: RefCell<ShaderTargets>,
    user_shader: RefCell<UserShaderSetting>,
    /// Zバッファを使う画像。`None`なら、描画先に合わせて選ぶ。
    z_buffer_graph: RefCell<Option<Graph>>,
    /// 影を付けるために使うシャドウマップ。
    shadow_maps: shadow_map::Slots,
    /// 画像に合成する画像。
    blend_graph: RefCell<Option<BlendGraph>>,
    /// マスク画面と、マスクの設定。
    mask: RefCell<MaskState>,
    /// 表画面に描いているときに、最後に表示した時刻。
    front_copied_at: Cell<Instant>,
    /// 描画画面の代わりに表示する、利用者の画像。最初に使うときに、画面と同じ大きさで作る。
    user_image: RefCell<Option<Screen>>,
    /// 用途ごとに、フィルターで最後に使った作業用のテクスチャ。
    filter_works: RefCell<[Option<Rc<GraphTexture>>; filter::WORK_NUM]>,
    batch: Batch,
    /// 利用者のシェーダーに渡す、ライブラリの値を入れるバッファ。
    shader_constants: ShaderConstantBuffers,
    /// 利用者が頂点シェーダーを設定していないときに使う、ライブラリの頂点シェーダー。最初に使うときに作る。
    default_vertex_shaders: DefaultVertexShaders,
    /// 利用者のシェーダーで描く頂点と番号を、GPUに送るバッファ。
    shader_draw_buffers: ShaderDrawBuffers,
    /// トゥーンレンダリングで使う画像。最初に使うときに作る。
    toon_textures: OnceCell<toon::ToonTextures>,
    /// 図形の描画に使う画像。最初に使うときに作る。
    shape_textures: RefCell<Option<ShapeTextures>>,
    presenter: Presenter,
    swap_chain: SwapChain,
    /// `screen_flip`で表示する、メインウィンドウ以外のウィンドウ。
    flip_target: RefCell<Option<Rc<FlipTarget>>>,
    /// 停止中に、画面の代わりに表示する画像。
    pause_graph: RefCell<Option<PauseGraph>>,
    /// 最後に表示したのが利用者の画像なら、そのテクスチャ。
    shown_image: RefCell<Option<Screen>>,
    /// 表示する画素をCPUで読むための、作業用のテクスチャ。
    output_work: RefCell<Option<Screen>>,
}

impl Graphics {
    /// まだ描いていないものを描いた後の、現在の描画先を返す。
    ///
    /// マルチサンプルの描画先では、`texture`に最新の内容がない。内容を読むなら、先に`resolve_target`を呼ぶ。
    /// シャドウマップに描いている間は、`Error`を返す。
    pub(crate) fn screen(&self) -> Result<Screen, GraphicsError> {
        self.check_not_shadow_map()?;
        self.render_vertex()?;
        Ok(self.target.borrow().screen.clone())
    }

    /// まだ描いていないものを描いた後の、描画画面(裏画面)を返す。`texture`に最新の内容がある。
    pub(crate) fn main_screen(&self) -> Result<Screen, GraphicsError> {
        self.render_vertex()?;
        Ok(self.drawn_main_screen())
    }

    /// すでに描いたものだけが入った、描画画面(裏画面)を返す。`texture`に最新の内容がある。
    fn drawn_main_screen(&self) -> Screen {
        let screen = self.main.borrow().clone();
        if screen.is_multi_sample() {
            screen.resolve(&self.device);
        }
        screen
    }

    /// 図形を描画先に描く。同じ状態で続けて呼ぶと、1回にまとめる。
    ///
    /// `vertices`には、`state.topology`の図形ごとに頂点を並べる。
    pub(crate) fn draw_vertices(
        &self,
        state: &DrawState,
        texture: &ID3D11ShaderResourceView,
        vertices: &[Vertex],
    ) -> Result<(), GraphicsError> {
        self.draw_blended_vertices(state, texture, None, vertices)
    }

    /// `blend`の画像を合成して、`draw_vertices`と同じように描く。3D描画では、`blend`は`None`でなければならない。
    fn draw_blended_vertices(
        &self,
        state: &DrawState,
        texture: &ID3D11ShaderResourceView,
        blend: Option<&BlendTexture>,
        vertices: &[Vertex],
    ) -> Result<(), GraphicsError> {
        let state = self.target_state(state)?;
        // 画像をマスクにすると、途中の値で混ぜるため、重なる図形をまとめると、結果が変わる。
        let separately = self.check_mask_graph()?;
        self.with_destination(|destination| {
            (self.batch).push(destination, &state, texture, blend, vertices, separately)
        })
    }

    /// 現在の描画先に`state`で描くときの状態。シャドウマップに描いている間の2D描画では、`Error`を返す。
    fn target_state(&self, state: &DrawState) -> Result<DrawState, GraphicsError> {
        if !self.draws_shadow_map() {
            return Ok(*state);
        }
        // 2D描画には、光源から見た位置がない。
        if state.three_d.is_none() {
            return Err(GraphicsError::ShadowMapDrawing);
        }
        Ok(state.into_shadow_map())
    }

    /// 頂点バッファの図形を、3D描画の`state`で描画先に描く。
    ///
    /// `masked_view`は、`with_mask`の中で呼ぶときの、渡されたビュー。先に`render_vertex`を呼んでおく。
    fn draw_buffer(
        &self,
        state: &DrawState,
        texture: &ID3D11ShaderResourceView,
        draw: &BufferDraw<'_>,
        masked_view: Option<&ID3D11RenderTargetView>,
    ) -> Result<(), GraphicsError> {
        let state = self.target_state(state)?;
        let Some(view) = masked_view else {
            self.check_mask_graph()?;
            return self.with_destination(|destination| {
                (self.batch).draw_buffer(destination, &state, texture, draw)
            });
        };
        self.with_destination(|destination| {
            let destination = Destination {
                with_mask: &|_, draw| draw(view),
                ..*destination
            };
            (self.batch).draw_buffer(&destination, &state, texture, draw)
        })
    }

    /// `Surface::lighting`を使う図形の、ライトの計算の値を設定する。
    fn set_lighting(&self, lighting: &Lighting) -> Result<(), GraphicsError> {
        self.with_destination(|destination| self.batch.set_lighting(destination, lighting))
    }

    /// まだ描いていないものを描く。
    ///
    /// 描画画面や画像を、`draw_vertices`によらずに読み書きする前に呼ぶ。
    pub(crate) fn render_vertex(&self) -> Result<(), GraphicsError> {
        self.with_destination(|destination| self.batch.render(destination))
    }

    fn with_destination<R>(&self, draw: impl FnOnce(&Destination<'_>) -> R) -> R {
        draw(&Destination {
            device: &self.device,
            screen: &self.target.borrow().screen,
            z_buffer: &|| self.z_buffer(),
            with_mask: &|area, draw| self.with_mask(area, draw),
        })
    }

    /// 描画画面と同じ大きさの`source`のうち、`view`の範囲を`target`へ転送する。
    pub(crate) fn compose(
        &self,
        source: &Screen,
        target: &Screen,
        view: &Composition,
        background: &[f32; 4],
    ) -> Result<(), GraphicsError> {
        let (area, dest) = view.rects(source.size(), target.size());
        self.presenter.draw(
            &self.device,
            (source, area),
            (target, dest),
            view.scaling,
            background,
        )
    }

    #[cfg(feature = "testing")]
    pub(crate) fn swap_chain(&self) -> &windows::Win32::Graphics::Dxgi::IDXGISwapChain1 {
        self.swap_chain.raw()
    }

    /// 扱えるテクスチャの大きさの上限。
    pub(crate) fn max_texture_size(&self) -> u32 {
        graph::max_texture_size(self.device.feature_level)
    }

    fn context(&self) -> &ID3D11DeviceContext1 {
        &self.device.context
    }
}

impl Inner {
    pub(crate) fn create_graphics(
        &self,
        window: &WindowConfig,
        config: &GraphicsConfig,
    ) -> Result<(), Error> {
        // 初めからあるライトとして、利用者のライトより先に作る。
        let _ = self.graphics.lights.default_light(self);
        if config.not_draw || window.not_win {
            return Ok(());
        }
        let graphics = self.new_graphics()?;
        self.graphics.graphics.replace(Some(Rc::new(graphics)));
        Ok(())
    }

    /// デバイスと、描画の資源を作る。
    fn new_graphics(&self) -> Result<Graphics, Error> {
        let config = &self.graphics.config;
        let hwnd = self.window.display_hwnd()?;
        let device = Device::new(&config.device, self.window.window_rect()?)?;
        let (width, height) = self.window.screen_size();
        let main_desc = config.screen_desc();
        let main = Screen::new(&device, width, height, &main_desc)?;
        let batch = Batch::new(&device)?;
        let presenter = Presenter::new(&device)?;
        let client = self.window.whole_client_size()?;
        let swap_chain = SwapChain::new(&device, hwnd, client, config.swap_effect)?;
        Ok(Graphics {
            device,
            target: RefCell::new(Target::back(&main)),
            shader_targets: RefCell::default(),
            user_shader: RefCell::default(),
            main: RefCell::new(main),
            main_desc,
            z_buffer_graph: RefCell::default(),
            shadow_maps: RefCell::default(),
            blend_graph: RefCell::default(),
            mask: RefCell::default(),
            front_copied_at: Cell::new(Instant::now()),
            user_image: RefCell::new(None),
            filter_works: RefCell::default(),
            batch,
            shader_constants: ShaderConstantBuffers::default(),
            default_vertex_shaders: DefaultVertexShaders::default(),
            shader_draw_buffers: ShaderDrawBuffers::default(),
            toon_textures: OnceCell::new(),
            shape_textures: RefCell::new(None),
            presenter,
            swap_chain,
            flip_target: RefCell::default(),
            pause_graph: RefCell::default(),
            shown_image: RefCell::default(),
            output_work: RefCell::default(),
        })
    }

    fn screen_flip(&self) -> Result<(), Error> {
        let graphics = self.graphics.get()?;
        graphics.check_not_shadow_map()?;
        // ログを描けなくても、描画済みの画面は表示する。
        let log_result = self.draw_log(&graphics);
        let source = graphics.main_screen()?;
        graphics.shown_image.replace(None);
        self.present_screen(&source)?;
        log_result
    }

    /// 大きさが`target`の表示先に、描画画面を表示する方法を返す。
    pub(crate) fn composition(&self, target: (u32, u32)) -> Composition {
        Composition {
            display_area: self.window.display_area(),
            top: 0,
            image: self.window.fixed_image_size(target),
            scaling: self.graphics.scaling.get(),
        }
    }

    /// 描画画面と同じ大きさの`source`を表示し、1フレームの描画を終える。
    fn present_screen(&self, source: &Screen) -> Result<(), Error> {
        let graphics = self.graphics.get()?;
        self.show_screen(source, self.graphics.wait_vsync.get())?;
        // 表示先のウィンドウがなくなったときなど、表示の関数を呼ばないことがある。
        graphics.device.check_removed()?;
        self.graphics.frame.set(self.graphics.frame.get().next(
            graphics.batch.take_draw_call_count(),
            now_sys_performance_count(),
        ));
        Ok(())
    }
}

/// 描画の設定です。
impl DxBuilder {
    /// 描画を使わないかを設定します。`SetNotDrawFlag`に当たります。
    ///
    /// `true`にすると、描画の関数は[`GraphicsError::Disabled`]を返します。
    pub fn not_draw(mut self, not_draw: bool) -> Self {
        self.graphics.not_draw = not_draw;
        self
    }

    /// [`Dx::screen_flip`]で垂直同期を待つかを設定します。
    /// [`Dx::set_wait_vsync_flag`]を参照してください。
    pub fn wait_vsync_flag(mut self, wait: bool) -> Self {
        self.graphics.wait_vsync = wait;
        self
    }

    /// 使用するDirect3D 11の最低の機能レベルを設定します。
    /// `SetUseDirect3D11MinFeatureLevel`に当たります。
    ///
    /// 既定値は[`FeatureLevel::Level11_0`]、WARPを使う場合は[`FeatureLevel::Level10_0`]です。
    pub fn use_direct3d11_min_feature_level(mut self, level: FeatureLevel) -> Self {
        self.graphics.device.min_feature_level = Some(level);
        self
    }

    /// ソフトウェアで描画するドライバー(WARP)を使うかを設定します。
    /// `SetUseDirect3D11WARPDriver`に当たります。
    ///
    /// `false`(既定値)でも、アダプターを指定しておらず、使えるアダプターがない場合はWARPを使います。
    /// アダプターの指定と同時に`true`にすると、[`DxBuilder::init`]が`Error`を返します。
    pub fn use_direct3d11_warp_driver(mut self, warp: bool) -> Self {
        self.graphics.device.warp = warp;
        self
    }

    /// 使用するグラフィックスアダプターを番号で指定します。
    /// `SetUseDirect3D11AdapterIndex`に当たります。
    ///
    /// 番号は0から始まり、性能の高い順です。ディスプレイにつながっていないアダプターも指定できます。
    /// 該当するアダプターがなければ、[`DxBuilder::init`]が`Error`を返します。
    pub fn use_direct3d11_adapter_index(mut self, index: u32) -> Self {
        self.graphics.device.adapter = Some(device::AdapterSelector::Index(index));
        self
    }

    /// 使用するグラフィックスアダプターをLUIDで指定します。
    /// `SetUseDirect3D11AdapterLUID`に当たります。
    ///
    /// 該当するアダプターがなければ、[`DxBuilder::init`]が`Error`を返します。
    pub fn use_direct3d11_adapter_luid(mut self, luid: AdapterLuid) -> Self {
        self.graphics.device.adapter = Some(device::AdapterSelector::Luid(luid));
        self
    }

    /// Direct2Dなどとの連携に必要な`D3D11_CREATE_DEVICE_BGRA_SUPPORT`を指定するかを設定します。
    /// `SetUseDirect3D11BGRASupport`に当たります。既定値は`false`です。
    pub fn use_direct3d11_bgra_support(mut self, bgra: bool) -> Self {
        self.graphics.device.bgra = bgra;
        self
    }

    /// 裏画面を表示する方式を設定します。`SetUseDirect3D11SwapEffect`に当たります。
    ///
    /// 既定値は[`SwapEffect::Discard`]です。
    pub fn use_direct3d11_swap_effect(mut self, effect: SwapEffect) -> Self {
        self.graphics.swap_effect = effect;
        self
    }

    /// 画面に使うマルチサンプルの設定をします。`SetFullSceneAntiAliasingMode`に当たります。
    ///
    /// 画面に描くものの縁が滑らかになります。既定では使いません。
    /// 使えない設定は、[`MultiSample`]で説明するように、使える範囲に下げます。
    #[doc(alias = "SetFullSceneAntiAliasingMode")]
    pub fn full_scene_anti_aliasing_mode(mut self, multi_sample: MultiSample) -> Self {
        self.graphics.multi_sample = multi_sample;
        self
    }

    /// 画面に使うZバッファのビット数を設定します。`SetZBufferBitDepth`に当たります。
    ///
    /// 既定値は[`ZBufferBitDepth::Bit16`]です。
    #[doc(alias = "SetZBufferBitDepth")]
    pub fn z_buffer_bit_depth(mut self, bit_depth: ZBufferBitDepth) -> Self {
        self.graphics.z_buffer_bit_depth = bit_depth;
        self
    }
}

/// 描画の関数です。
///
/// 描画を使わない設定では、`Result`を返す関数はどれも[`GraphicsError::Disabled`]を返します。
impl Dx {
    /// 裏画面の内容を表示します。`ScreenFlip`と`ScreenCopy`に当たります。
    ///
    /// 裏画面の内容は、呼び出した後も残ります。画像を描画先にしているときも、裏画面を表示します。
    ///
    /// [`Dx::printf_dx`]などで書いた文字列があれば、表示する前に、裏画面の最も手前に描きます。
    /// 文字列を描くのに失敗したときは、画面を表示してから、そのエラーを返します。
    ///
    /// グラフィックスデバイスが失われていれば、作り直します。このとき、裏画面の内容は消え、画面は表示しません。
    /// くわしくは、[`Dx::restore_graph_system`]を参照してください。描画の処理の途中に呼ばれた利用者の関数の中では作り直さず、
    /// [`GraphicsError::DeviceLost`]を返します。
    ///
    /// # Errors
    ///
    /// - グラフィックスデバイスを作り直したときは、[`Dx::restore_graph_system`]と同じエラー。
    /// - ウィンドウが破棄されているときは[`Error::Window`]。
    /// - そのほか、表示か、先に呼んだ描画に失敗したときは[`Error::Graphics`]。
    #[doc(alias = "ScreenCopy")]
    pub fn screen_flip(&self) -> Result<(), Error> {
        let result = self.enter().screen_flip();
        let result = self.recover_device(result);
        self.enter();
        result
    }

    /// 垂直同期を`count`回待ちます。`WaitVSync`に当たります。0では何もしません。
    ///
    /// # Errors
    ///
    /// ディスプレイがないときは[`GraphicsError::OutputNotFound`]、待てないときは[`GraphicsError::Os`]を返します。
    pub fn wait_vsync(&self, count: u32) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        for _ in 0..count {
            graphics.swap_chain.wait_vblank(&graphics.device)?;
        }
        Ok(())
    }

    /// 描画先の全体を背景色で塗りつぶし、Zバッファを最も遠い値(1.0)にします。
    /// `ClearDrawScreen`と`ClsDrawScreen`に当たります。
    ///
    /// [`Dx::set_render_target_to_shader`]で設定した描画先も塗りつぶします。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときと、先に呼んだ描画に失敗したときは[`Error::Graphics`]を返します。
    /// 失敗したときは、塗りつぶしません。
    #[doc(alias = "ClsDrawScreen")]
    pub fn clear_draw_screen(&self) -> Result<(), Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        let screen = graphics.screen()?;
        if let Some(z_buffer) = graphics.z_buffer() {
            z_buffer.clear(&graphics.device);
        }
        let color = inner.graphics.background_color();
        for screen in [vec![screen], graphics.shader_target_screens()].concat() {
            // SAFETY: ビューは、このコンテキストと同じデバイスで作った。
            unsafe {
                graphics
                    .context()
                    .ClearRenderTargetView(&screen.target_view, &color);
            }
        }
        Ok(())
    }

    /// 描画先のうち`rect`の内側を背景色で塗りつぶし、Zバッファの同じ範囲を最も遠い値(1.0)にします。
    /// 引数を付けた`ClearDrawScreen`に当たります。
    ///
    /// 描画先からはみ出した部分は無視します。重なる部分がなければ何もしません。
    /// [`Dx::set_render_target_to_shader`]で設定した描画先も、同じ範囲を塗りつぶします。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときと、描画に失敗したときは[`Error::Graphics`]を返します。
    /// 描画に失敗したときは、一部の描画先だけを塗りつぶしていることがあります。
    pub fn clear_draw_screen_rect(&self, rect: Rect) -> Result<(), Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        let [red, green, blue, alpha] = inner.graphics.background.get();
        let color = ColorU8::new(red, green, blue, alpha);
        Ok(graphics.fill_target(rect, Some(color), CLEAR_DEPTH)?)
    }

    /// 背景色を設定します。`SetBackgroundColor`に当たります。既定値はすべて0です。
    ///
    /// [`Dx::clear_draw_screen`]で塗る色と、ウィンドウやディスプレイのうち画面の外側に出る色になります。
    pub fn set_background_color(&self, red: u8, green: u8, blue: u8, alpha: u8) {
        self.enter()
            .graphics
            .background
            .set([red, green, blue, alpha]);
    }

    /// 背景色を、赤、緑、青、アルファの順で返します。`GetBackgroundColor`に当たります。
    pub fn background_color(&self) -> (u8, u8, u8, u8) {
        self.enter().graphics.background.get().into()
    }

    /// [`Dx::screen_flip`]で垂直同期を待つかを設定します。`SetWaitVSyncFlag`に当たります。
    ///
    /// 既定値は`true`です。
    pub fn set_wait_vsync_flag(&self, wait: bool) {
        self.enter().graphics.wait_vsync.set(wait);
    }

    /// [`Dx::screen_flip`]で垂直同期を待つかを返します。`GetWaitVSyncFlag`に当たります。
    pub fn wait_vsync_flag(&self) -> bool {
        self.enter().graphics.wait_vsync.get()
    }

    /// 描画を使わない設定かを返します。`GetNotDrawFlag`に当たります。
    ///
    /// [`DxBuilder::not_win`]を設定した場合も`true`です。
    pub fn not_draw_flag(&self) -> bool {
        matches!(self.enter().graphics.get(), Err(GraphicsError::Disabled))
    }

    /// 使用しているDirect3D 11の機能レベルを返します。`GetUseDirect3D11FeatureLevel`に当たります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときは[`Error::Graphics`]を返します。
    pub fn direct3d11_feature_level(&self) -> Result<FeatureLevel, Error> {
        Ok(self.enter().graphics.get()?.device.feature_level)
    }

    /// 使用しているグラフィックスアダプターのLUIDを返します。
    /// `GetUseDirect3D11AdapterLUID`に当たります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときは[`Error::Graphics`]を返します。
    pub fn direct3d11_adapter_luid(&self) -> Result<AdapterLuid, Error> {
        Ok(self.enter().graphics.get()?.device.luid)
    }

    /// WARPで描画しているかを返します。
    ///
    /// [`DxBuilder::use_direct3d11_warp_driver`]で指定した場合と、GPUがないなどの理由で自動で
    /// 選ばれた場合に`true`です。WARPで動くアダプターを番号やLUIDで指定した場合も`true`です。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときは[`Error::Graphics`]を返します。
    pub fn direct3d11_warp_driver(&self) -> Result<bool, Error> {
        Ok(self.enter().graphics.get()?.device.warp)
    }

    /// `D3D11_CREATE_DEVICE_BGRA_SUPPORT`を指定してデバイスを作ったかを返します。
    /// `GetUseDirect3D11BGRASupport`に当たります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときは[`Error::Graphics`]を返します。
    pub fn direct3d11_bgra_support(&self) -> Result<bool, Error> {
        Ok(self.enter().graphics.get()?.device.bgra)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 設定をデバイスの作成に渡す() {
        let config = DxBuilder::default().graphics;
        assert_eq!(config.device.min_feature_level, None);
        assert_eq!(config.swap_effect, SwapEffect::Discard);

        let config = DxBuilder::default()
            .use_direct3d11_min_feature_level(FeatureLevel::Level10_1)
            .graphics;
        assert_eq!(
            config.device.min_feature_level,
            Some(FeatureLevel::Level10_1)
        );
    }

    #[test]
    fn 拡大する方法の既定値() {
        use FullScreenScalingMode::{Bilinear, Nearest};
        let builder = DxBuilder::default();
        assert_eq!(builder.graphics.scaling(), Bilinear);
        let emulation = builder.emulation_320x240(true);
        assert_eq!(emulation.graphics.scaling(), Nearest);
        // 設定した順によらず、設定した方法を優先する。
        let bilinear = emulation.full_screen_scaling_mode(Bilinear);
        assert_eq!(bilinear.graphics.scaling(), Bilinear);
    }
}
