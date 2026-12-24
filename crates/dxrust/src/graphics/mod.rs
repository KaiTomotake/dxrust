//! Direct3D 11による描画。
//!
//! 描画の機能を追加する作業単位は、このディレクトリに独立したファイルを作る。
//! デバイスには`Inner::graphics`の`Graphics`から触れる。三角形は`Graphics::draw_triangles`でまとめて描く。
//! デバイスコンテキストを直接使うときは、先に`Graphics::render_vertex`を呼び、必要な状態をすべて設定する。

mod batch;
mod blend;
mod camera;
mod device;
mod display;
mod frame;
mod graph;
mod graph_options;
mod layout;
mod presenter;
mod screen;
mod shader;
mod state;
mod surfaces;
mod swap_chain;
mod transform;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX,
    ID3D11DeviceContext1,
    ID3D11ShaderResourceView,
};

#[cfg(feature = "testing")]
pub(crate) use self::shader::compile_all_shaders;
use self::{
    batch::{Batch, Vertex},
    device::Device,
    frame::FrameInfo,
    presenter::Presenter,
    state::{DrawSetting, DrawState},
    swap_chain::SwapChain,
    transform::Transform,
};
pub use self::{
    blend::{Blend, BlendDesc, BlendMode, BlendOp, CustomBlend},
    camera::CameraClip,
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
    graph::Graph,
    graph_options::{GraphColorBitDepth, GraphOptions, TransColor},
    state::{CmpType, DrawMode},
    swap_chain::SwapEffect,
};
pub(crate) use self::{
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
    layout::{ImageView, visible_area},
    screen::Screen,
};
use crate::{
    CoreError,
    Dx,
    DxBuilder,
    Error,
    GraphicsError,
    Rect,
    app::Inner,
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
            scaling: None,
            emulation_320x240: false,
        }
    }
}

impl GraphicsConfig {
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
    frame: Cell<FrameInfo>,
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
            frame: Cell::default(),
        })
    }

    /// 描画の資源を返す。借用を残さないように、共有の値を返す。
    pub(crate) fn get(&self) -> Result<Rc<Graphics>, GraphicsError> {
        self.graphics
            .borrow()
            .clone()
            .ok_or(GraphicsError::Disabled)
    }

    /// 扱えるテクスチャの大きさの上限を返す。描画を使わない設定では、`u32::MAX`を返す。
    pub(crate) fn max_texture_size(&self) -> u32 {
        self.get().map_or(u32::MAX, |graphics| {
            graph::max_texture_size(graphics.device.feature_level)
        })
    }

    /// 新しい大きさの描画画面を作る。描画を使わない設定では`None`を返す。
    pub(crate) fn prepare_screen(
        &self,
        width: u32,
        height: u32,
    ) -> Result<Option<Screen>, GraphicsError> {
        match self.get() {
            Ok(graphics) => Screen::new(&graphics.device, width, height).map(Some),
            Err(GraphicsError::Disabled) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// 描画画面を、`prepare_screen`が作ったものに替える。描く範囲は、画面の全体に戻す。
    /// 画面の大きさによって決まるため、カメラも既定の状態に戻す。
    pub(crate) fn replace_screen(
        &self,
        screen: Option<Screen>,
        screen_size: (u32, u32),
    ) -> Result<(), CoreError> {
        self.transform.borrow_mut().reset(screen_size)?;
        let mut setting = self.draw_setting.get();
        setting.reset_area();
        self.draw_setting.set(setting);
        if let (Ok(graphics), Some(screen)) = (self.get(), screen) {
            // 以前の画面とともに、そこに描くはずだったものを捨てる。
            graphics.batch.discard();
            graphics.screen.replace(screen);
            graphics.fill.replace(None);
            graphics.user_image.replace(None);
        }
        Ok(())
    }

    /// 描画の資源を手放す。
    pub(crate) fn release(&self) {
        let graphics = self.graphics.borrow_mut().take();
        drop(graphics);
    }

    pub(crate) fn background_color(&self) -> [f32; 4] {
        self.background.get().map(|value| f32::from(value) / 255.0)
    }
}

/// 描画画面の表示方法。
pub(crate) struct Composition {
    /// 描画画面のうち、表示する範囲。`None`なら全体。
    pub(crate) display_area: Option<Rect>,
    /// `Some`なら、その大きさにして左上に合わせる。`None`なら、縦横比を保って収まる大きさにし、中央に置く。
    pub(crate) image: Option<(u32, u32)>,
    pub(crate) scaling: FullScreenScalingMode,
}

/// 描画の資源。
pub(crate) struct Graphics {
    pub(crate) device: Device,
    screen: RefCell<Screen>,
    /// 矩形を塗るときの複製元。最初に使うときに、画面と同じ大きさで作る。
    fill: RefCell<Option<Screen>>,
    /// 描画画面の代わりに表示する、利用者の画像。最初に使うときに、画面と同じ大きさで作る。
    user_image: RefCell<Option<Screen>>,
    batch: Batch,
    presenter: Presenter,
    swap_chain: SwapChain,
}

impl Graphics {
    /// まだ描いていないものを描いた後の、現在の描画画面を返す。
    pub(crate) fn screen(&self) -> Result<Screen, GraphicsError> {
        self.render_vertex()?;
        Ok(self.screen.borrow().clone())
    }

    /// 三角形を描画画面に描く。同じ状態で続けて呼ぶと、1回にまとめる。
    ///
    /// `vertices`には、三角形ごとに3つずつ並べる。
    pub(crate) fn draw_triangles(
        &self,
        state: &DrawState,
        texture: &ID3D11ShaderResourceView,
        vertices: &[Vertex],
    ) -> Result<(), GraphicsError> {
        self.batch.push(
            &self.device,
            &self.screen.borrow(),
            state,
            texture,
            vertices,
        )
    }

    /// まだ描いていないものを描く。
    ///
    /// 描画画面や画像を、`draw_triangles`によらずに読み書きする前に呼ぶ。
    pub(crate) fn render_vertex(&self) -> Result<(), GraphicsError> {
        self.batch.render(&self.device, &self.screen.borrow())
    }

    /// 描画画面と同じ大きさの`source`のうち、`view`の範囲を`target`へ転送する。
    pub(crate) fn compose(
        &self,
        source: &Screen,
        target: &Screen,
        view: &Composition,
        background: &[f32; 4],
    ) -> Result<(), GraphicsError> {
        let (width, height) = source.size();
        // 画面の大きさを変えている途中でも、`source`からはみ出さないように、`source`の大きさから求める。
        let area = layout::visible_area((width, height), view.display_area).unwrap_or(Rect::new(
            0,
            0,
            width as i32,
            height as i32,
        ));
        let dest = layout::image_rect((width, height), target.size(), view.image);
        self.presenter.draw(
            &self.device,
            (source, area),
            (target, dest),
            view.scaling,
            background,
        )
    }

    /// 描画画面の`rect`を`color`で塗る。`rect`は画面の内側になければならない。
    ///
    /// `ClearView`は、対応していないドライバーでは失敗を知らせずに何もしないため、使わない。
    fn fill_rect(&self, rect: Rect, color: &[f32; 4]) -> Result<(), GraphicsError> {
        let screen = self.screen()?;
        let cached = self.fill.borrow().clone();
        let fill = match cached {
            Some(fill) => fill,
            None => {
                let (width, height) = screen.size();
                let fill = Screen::new(&self.device, width, height)?;
                self.fill.replace(Some(fill.clone()));
                fill
            }
        };
        let region = D3D11_BOX {
            left: rect.left as u32,
            top: rect.top as u32,
            front: 0,
            right: rect.right as u32,
            bottom: rect.bottom as u32,
            back: 1,
        };
        // SAFETY: 2つのテクスチャは、同じデバイスで作った、同じ大きさと形式の別のものである。
        // 複製する領域は、両方の内側にある。
        unsafe {
            let context = self.context();
            context.ClearRenderTargetView(&fill.target_view, color);
            context.CopySubresourceRegion(
                &screen.texture,
                0,
                region.left,
                region.top,
                0,
                &fill.texture,
                0,
                Some(&region),
            );
        }
        Ok(())
    }

    #[cfg(feature = "testing")]
    pub(crate) fn swap_chain(&self) -> &windows::Win32::Graphics::Dxgi::IDXGISwapChain1 {
        self.swap_chain.raw()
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
        if config.not_draw || window.not_win {
            return Ok(());
        }
        let hwnd = self.window.hwnd()?;
        let device = Device::new(&config.device, self.window.window_rect()?)?;
        let (width, height) = self.window.screen_size();
        let screen = Screen::new(&device, width, height)?;
        let batch = Batch::new(&device)?;
        let presenter = Presenter::new(&device)?;
        let client = self.window.client_size()?;
        let swap_chain = SwapChain::new(&device, hwnd, client, config.swap_effect)?;
        *self.graphics.graphics.borrow_mut() = Some(Rc::new(Graphics {
            device,
            screen: RefCell::new(screen),
            fill: RefCell::new(None),
            user_image: RefCell::new(None),
            batch,
            presenter,
            swap_chain,
        }));
        Ok(())
    }

    fn screen_flip(&self) -> Result<(), Error> {
        let screen = self.graphics.get()?.screen()?;
        self.present_screen(&screen)
    }

    /// 大きさが`target`の表示先に、描画画面を表示する方法を返す。
    pub(crate) fn composition(&self, target: (u32, u32)) -> Composition {
        Composition {
            display_area: self.window.display_area(),
            image: self.window.fixed_image_size(target),
            scaling: self.graphics.scaling.get(),
        }
    }

    /// 描画画面と同じ大きさの`source`を表示する。
    fn present_screen(&self, source: &Screen) -> Result<(), Error> {
        let graphics = self.graphics.get()?;
        // ウィンドウがなくなっていれば、ここで`Error`になる。
        let client = self.window.client_size()?;
        let wait_vsync = self.graphics.wait_vsync.get();

        let target = graphics.swap_chain.buffer(&graphics.device, client)?;
        graphics.compose(
            source,
            &target,
            &self.composition(target.size()),
            &self.graphics.background_color(),
        )?;
        drop(target);
        graphics.swap_chain.present(wait_vsync)?;
        self.graphics.frame.set(self.graphics.frame.get().next(
            graphics.batch.take_draw_call_count(),
            now_sys_performance_count(),
        ));

        // 最小化中は表示が垂直同期を待たないため、メインループが空回りしないように待つ。
        // 表示はできているので、ディスプレイがないなどの理由で待てなくても失敗にしない。
        if wait_vsync
            && self.window.is_minimized()
            && graphics.swap_chain.wait_vblank(&graphics.device).is_err()
        {
            std::thread::sleep(MINIMIZED_WAIT);
        }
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
}

/// 描画の関数です。
///
/// 描画を使わない設定では、`Result`を返す関数はどれも[`GraphicsError::Disabled`]を返します。
impl Dx {
    /// 裏画面の内容を表示します。`ScreenFlip`に当たります。
    ///
    /// 裏画面の内容は、呼び出した後も残ります。
    ///
    /// # Errors
    ///
    /// - グラフィックスデバイスが失われたときは[`GraphicsError::DeviceLost`]。
    /// - ウィンドウが破棄されているときは[`Error::Window`]。
    /// - そのほか、表示か、先に呼んだ描画に失敗したときは[`Error::Graphics`]。
    pub fn screen_flip(&self) -> Result<(), Error> {
        let result = self.enter().screen_flip();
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

    /// 裏画面の全体を背景色で塗りつぶします。`ClearDrawScreen`と`ClsDrawScreen`に当たります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときと、先に呼んだ描画に失敗したときは[`Error::Graphics`]を返します。
    /// 失敗したときは、塗りつぶしません。
    pub fn clear_draw_screen(&self) -> Result<(), Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        let screen = graphics.screen()?;
        // SAFETY: ビューは、このコンテキストと同じデバイスで作った。
        unsafe {
            graphics
                .context()
                .ClearRenderTargetView(&screen.target_view, &inner.graphics.background_color());
        }
        Ok(())
    }

    /// 裏画面のうち`rect`の内側を背景色で塗りつぶします。
    /// 引数を付けた`ClearDrawScreen`に当たります。
    ///
    /// 画面からはみ出した部分は無視します。重なる部分がなければ何もしません。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のとき、先に呼んだ描画に失敗したとき、塗るための領域を作れないときは
    /// [`Error::Graphics`]を返します。失敗したときは、塗りつぶしません。
    pub fn clear_draw_screen_rect(&self, rect: Rect) -> Result<(), Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        let (width, height) = graphics.screen()?.size();
        if let Some(rect) = rect.intersect(Rect::new(0, 0, width as i32, height as i32)) {
            graphics.fill_rect(rect, &inner.graphics.background_color())?;
        }
        Ok(())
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
        self.enter().graphics.get().is_err()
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
