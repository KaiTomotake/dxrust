//! 裏画面の表示先。メインウィンドウのほか、別のウィンドウや、透明な部分を持つウィンドウに表示する。

use std::rc::Rc;

use dxrust_core::{BaseImage, ChannelFormat, ChannelType, ColorData, ColorU8, Error as CoreError};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsIconic};

use super::{
    Composition,
    FullScreenScalingMode,
    Graphics,
    MINIMIZED_WAIT,
    device::release_unused,
    display::to_screen_pixels,
    graph::{image_error, read_texture},
    graph_options::{GraphOptions, TransColor},
    graph_source::GraphSource,
    render_target::check_rect,
    screen::Screen,
    swap_chain::SwapChain,
};
use crate::{
    Dx,
    Error,
    GraphicsError,
    Rect,
    WindowError,
    app::Inner,
    gdi::WindowDc,
    window::{check_window, client_size_of},
};

/// Direct3D 11のビューポートに指定できる座標の範囲(`D3D11_VIEWPORT_BOUNDS_MIN`と`D3D11_VIEWPORT_BOUNDS_MAX`)。
const VIEWPORT: Rect = Rect::new(-32768, -32768, 32767, 32767);

/// `screen_flip`で画面を表示する、メインウィンドウ以外のウィンドウ。
pub(super) struct FlipTarget {
    pub(super) swap_chain: SwapChain,
    pub(super) scale: (f64, f64),
}

/// 停止中に、画面の代わりに表示する画像。
#[derive(Clone)]
pub(super) struct PauseGraph {
    /// デバイスを作り直したときに、`screen`を作り直すための画素。
    pub(super) image: Rc<BaseImage>,
    screen: Screen,
}

/// 不透明な`color`。
fn to_target_color(color: ColorU8) -> [f32; 4] {
    [color.r, color.g, color.b, 255].map(|value| f32::from(value) / 255.0)
}

impl Graphics {
    /// `source`の`area`を、大きさが`size`の画像の`dest`に転送した画素を、[`ColorData::ARGB8`]で返す。
    ///
    /// `area`は空でなく、`source`の内側になければならない。`area`と`dest`の大きさが同じなら、`dest`の左上は画像の内側に
    /// なければならない。違えば、どこにはみ出してもよい。
    fn render_image(
        &self,
        source: (&Screen, Rect),
        size: (u32, u32),
        dest: Rect,
        scaling: FullScreenScalingMode,
        background: &[f32; 4],
    ) -> Result<BaseImage, Error> {
        let cached = self.output_work.borrow().clone();
        let work = match cached.filter(|work| work.size() == size) {
            Some(work) => work,
            None => {
                let work = Screen::plain(&self.device, size.0, size.1)?;
                self.output_work.replace(Some(work.clone()));
                work
            }
        };
        self.presenter
            .draw(&self.device, source, (&work, dest), scaling, background)?;
        let format = ChannelFormat::new(4, ChannelType::U8).map_err(image_error)?;
        let rect = Rect::new(0, 0, size.0 as i32, size.1 as i32);
        let mut image = read_texture(self, &work.texture, 0, rect, format.into())?;
        image
            .convert_color_data(ColorData::ARGB8)
            .map_err(image_error)?;
        Ok(image)
    }

    #[cfg(feature = "testing")]
    pub(crate) fn flip_target_swap_chain(
        &self,
    ) -> Option<windows::Win32::Graphics::Dxgi::IDXGISwapChain1> {
        let target = self.flip_target.borrow();
        target
            .as_ref()
            .map(|target| target.swap_chain.raw().clone())
    }

    /// 表示先をメインウィンドウに戻す。前の表示先のウィンドウを、次に設定できるようにする。
    fn release_flip_target(&self) {
        let old = self.flip_target.replace(None);
        if old.is_some() {
            drop(old);
            release_unused(&self.device.context);
        }
    }

    /// 停止中に表示する画像を、描画画面と同じ大きさにして返す。設定していなければ`None`を返す。
    fn pause_screen(&self) -> Result<Option<Screen>, GraphicsError> {
        let Some(PauseGraph { screen: image, .. }) = self.pause_graph.borrow().clone() else {
            return Ok(None);
        };
        let size = self.main.borrow().size();
        if image.size() == size {
            return Ok(Some(image));
        }
        let screen = Screen::plain(&self.device, size.0, size.1)?;
        self.presenter.draw(
            &self.device,
            (&image, whole(image.size())),
            (&screen, whole(size)),
            FullScreenScalingMode::Bilinear,
            &[0.0; 4],
        )?;
        Ok(Some(screen))
    }

    /// `image`の画素を入れたテクスチャを作る。
    pub(super) fn create_pause_graph(&self, image: Rc<BaseImage>) -> Result<PauseGraph, Error> {
        let limit = self.max_texture_size();
        let (width, height) = (image.width(), image.height());
        if width > limit || height > limit {
            let reason = "画像が、扱えるテクスチャの大きさを超えています";
            return Err(CoreError::invalid_argument("source", reason).into());
        }
        let pixels = to_screen_pixels(&image)?;
        let screen = Screen::plain(&self.device, width, height)?;
        self.write_screen(&screen, &pixels);
        Ok(PauseGraph { image, screen })
    }
}

fn whole((width, height): (u32, u32)) -> Rect {
    Rect::new(0, 0, width as i32, height as i32)
}

impl Inner {
    /// 描画画面と同じ大きさの`source`を、今の設定の表示先に表示する。
    pub(super) fn show_screen(&self, source: &Screen, wait_vsync: bool) -> Result<(), Error> {
        let showing = self.graphics.showing.replace(true);
        let result = self.show_screen_once(source, wait_vsync);
        self.graphics.showing.set(showing);
        result
    }

    fn show_screen_once(&self, source: &Screen, wait_vsync: bool) -> Result<(), Error> {
        let graphics = self.graphics.get()?;
        // ウィンドウがなくなっていれば、ここで`Error`になる。
        let client = self.window.whole_client_size()?;
        // 呼び出す間に、メッセージの処理で設定が変わることがあるため、借用を残さない。
        let target = graphics.flip_target.borrow().clone();
        if let Some(target) = target {
            return self.show_on_target(&graphics, source, &target, wait_vsync);
        }
        if self.is_layered() {
            self.wait_vsync_if(&graphics, wait_vsync);
            let trans_color = self.window.trans_color();
            let background = trans_color.map_or(self.graphics.background_color(), to_target_color);
            let image = self.compose_image(&graphics, source, &background)?;
            return match image {
                Some(mut image) => self.show_layered_screen(&mut image, trans_color),
                None => Ok(()),
            };
        }

        let target = graphics.swap_chain.buffer(&graphics.device, client)?;
        let top = self.window.tool_bar_height();
        let (width, height) = target.size();
        let composition = Composition {
            top,
            ..self.composition((width, height.saturating_sub(top)))
        };
        graphics.compose(
            source,
            &target,
            &composition,
            &self.graphics.background_color(),
        )?;
        drop(target);
        graphics.swap_chain.present(&graphics.device, wait_vsync)?;
        self.window.forget_layered_image();
        // 最小化中は、表示が垂直同期を待たない。
        self.wait_vsync_if(&graphics, wait_vsync && self.window.is_minimized());
        Ok(())
    }

    /// メインループが空回りしないように、垂直同期を待つ。
    ///
    /// ディスプレイがないなどの理由で待てなくても失敗にせず、一定の時間だけ待つ。
    fn wait_vsync_if(&self, graphics: &Graphics, wait: bool) {
        if wait && graphics.swap_chain.wait_vblank(&graphics.device).is_err() {
            std::thread::sleep(MINIMIZED_WAIT);
        }
    }

    fn show_on_target(
        &self,
        graphics: &Graphics,
        source: &Screen,
        target: &FlipTarget,
        wait_vsync: bool,
    ) -> Result<(), Error> {
        let hwnd = target.swap_chain.hwnd();
        if check_window(hwnd).is_err() {
            self.wait_vsync_if(graphics, wait_vsync);
            return Ok(());
        }
        let client = client_size_of(hwnd).map_err(WindowError::from)?;
        let image = self.window.scaled_image_size(target.scale)?;
        let buffer = target.swap_chain.buffer(&graphics.device, client)?;
        let composition = Composition {
            image: Some(image),
            ..self.composition(buffer.size())
        };
        graphics.compose(
            source,
            &buffer,
            &composition,
            &self.graphics.background_color(),
        )?;
        drop(buffer);
        target.swap_chain.present(&graphics.device, wait_vsync)?;
        // 最小化中は、表示が垂直同期を待たない。
        // SAFETY: 状態を調べるだけである。
        let minimized = unsafe { IsIconic(hwnd) }.as_bool();
        self.wait_vsync_if(graphics, wait_vsync && minimized);
        Ok(())
    }

    /// `source`を、クライアント領域と同じ大きさにした画素を返す。画面の外側は`background`にする。
    ///
    /// 色が混ざらないように、補間せずに拡大する。最小化などで、クライアント領域がない間は`None`を返す。
    fn compose_image(
        &self,
        graphics: &Graphics,
        source: &Screen,
        background: &[f32; 4],
    ) -> Result<Option<BaseImage>, Error> {
        let client = self.window.client_size()?;
        if self.window.is_minimized() || client.0 == 0 || client.1 == 0 {
            return Ok(None);
        }
        let composition = self.composition(client);
        let (area, dest) = composition.rects(source.size(), client);
        let nearest = FullScreenScalingMode::Nearest;
        graphics
            .render_image((source, area), client, dest, nearest, background)
            .map(Some)
    }

    /// 裏画面を、クライアント領域と同じ大きさにした画素を返す。条件は`compose_image`と同じ。
    pub(crate) fn client_image(&self, background: ColorU8) -> Result<Option<BaseImage>, Error> {
        let graphics = self.graphics.get()?;
        let background = to_target_color(background);
        self.compose_image(&graphics, &graphics.main_screen()?, &background)
    }

    /// 停止中に表示する画像があれば、待ち始めたときに1回だけ表示する。
    pub(crate) fn show_pause_graph(&self) {
        let started = !self.graphics.waiting.replace(true);
        let Ok(graphics) = self.graphics.get() else {
            return;
        };
        if started && self.window.repaints() && graphics.pause_graph.borrow().is_some() {
            self.repaint();
        }
    }

    /// 前に表示した内容か、停止中に表示する画像を、もう一度表示する。内容が正しくなれば`true`を返す。
    ///
    /// メッセージの処理の中で呼ぶ。失敗しても、次の`screen_flip`が原因を返すため、ここでは伝えない。
    pub(crate) fn repaint(&self) -> bool {
        let Ok(graphics) = self.graphics.get() else {
            return false;
        };
        // 表示の途中と、シャドウマップに描いている間は、描画の資源を使えない。
        if self.graphics.showing.get()
            || graphics.check_not_shadow_map().is_err()
            || self.window.is_minimized()
        {
            return false;
        }
        if self.window.shows_layered_image() {
            // 内容は、OSが保っている。
            return true;
        }
        let show = || -> Result<(), Error> {
            if self.graphics.waiting.get()
                && let Some(screen) = graphics.pause_screen()?
            {
                return self.show_screen(&screen, false);
            }
            let shown = graphics.shown_image.borrow().clone();
            // まだ描いていないものを描いて失敗すると、その失敗を利用者に伝えられないため、描いたものだけを表示する。
            let source = shown.unwrap_or_else(|| graphics.drawn_main_screen());
            self.show_screen(&source, false)
        };
        show().is_ok()
    }

    /// 裏画面の`area`を、`hwnd`のクライアント領域の`dest`に転送する。
    fn blt_back_screen(&self, hwnd: HWND, area: Rect, dest: Rect) -> Result<(), Error> {
        check_window(hwnd)?;
        let graphics = self.graphics.get()?;
        graphics.check_not_shadow_map()?;
        let source = graphics.main_screen()?;
        check_rect(source.size(), area)?;
        let client = whole(client_size_of(hwnd).map_err(WindowError::from)?);
        let Some(visible) = dest.intersect(client) else {
            return Ok(());
        };
        // 見える部分だけの画像を作る。
        let mut moved = Rect::new(
            dest.left - visible.left,
            dest.top - visible.top,
            dest.right - visible.left,
            dest.bottom - visible.top,
        );
        let mut area = area;
        let size = (visible.width(), visible.height());
        if (area.width(), area.height()) == (dest.width(), dest.height()) {
            area = Rect::new(
                area.left - moved.left,
                area.top - moved.top,
                area.left - moved.left + size.0 as i32,
                area.top - moved.top + size.1 as i32,
            );
            moved = whole(size);
        }
        let scaling = self.graphics.scaling.get();
        let image = graphics.render_image((&source, area), size, moved, scaling, &[0.0; 4])?;
        WindowDc::new(Some(hwnd))?.write(&image, (visible.left, visible.top))
    }
}

/// 表示先を変える関数です。
///
/// 描画を使わない設定では、[`GraphicsError::Disabled`]を返します。引数のウィンドウがないときは、[`WindowError::InvalidHandle`]を返します。
impl Dx {
    /// [`Dx::screen_flip`]で画面を表示するウィンドウを、`hwnd`に変えます。`SetScreenFlipTargetWindow`に当たります。
    ///
    /// クライアント領域の左上に、メインウィンドウで表示する大きさ([`Dx::window_size_extend_rate`])に
    /// `scale_x`、`scale_y`を掛けた大きさで表示します。外側は、[`Dx::set_background_color`]の色になります。
    /// 元に戻すには、[`Dx::clear_screen_flip_target_window`]を呼びます。
    ///
    /// 設定している間、メインウィンドウの表示は変わりません。`hwnd`のウィンドウが破棄された後は、
    /// [`Dx::screen_flip`]は何も表示せずに成功します。
    ///
    /// # Errors
    ///
    /// - `scale_x`か`scale_y`が、0より大きい有限の値でないときと、`hwnd`がメインウィンドウのとき: [`Error::Core`]
    /// - ほかのプロセスのウィンドウなどに、表示できないとき: [`Error::Graphics`]
    #[doc(alias = "SetScreenFlipTargetWindow")]
    pub fn set_screen_flip_target_window(
        &self,
        hwnd: HWND,
        scale_x: f64,
        scale_y: f64,
    ) -> Result<(), Error> {
        let result = self
            .enter()
            .set_flip_target(Some((hwnd, (scale_x, scale_y))));
        self.enter();
        result
    }

    /// [`Dx::screen_flip`]で画面を表示するウィンドウを、メインウィンドウに戻します。
    /// `SetScreenFlipTargetWindow`に`NULL`を渡すことに当たります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときは[`Error::Graphics`]を返します。
    pub fn clear_screen_flip_target_window(&self) -> Result<(), Error> {
        let result = self.enter().set_flip_target(None);
        self.enter();
        result
    }

    /// 裏画面の全体を、`hwnd`のウィンドウの、クライアント領域の`(x, y)`に転送します。`BltBackScreenToWindow`に当たります。
    ///
    /// 大きさは変えません。クライアント領域からはみ出す部分は捨てます。[`Dx::printf_dx`]などで書いた文字列は描きません。
    /// `hwnd`のウィンドウが内容を描き直すと、消えます。
    ///
    /// # Errors
    ///
    /// - 先に呼んだ描画に失敗したときと、画素を読めないとき: [`Error::Graphics`]
    /// - 転送できないとき: [`Error::Window`]か[`Error::Dib`]
    #[doc(alias = "BltBackScreenToWindow")]
    pub fn blt_back_screen_to_window(&self, hwnd: HWND, x: i32, y: i32) -> Result<(), Error> {
        let inner = self.enter();
        let (width, height) = inner.graphics.get()?.main.borrow().size();
        let dest = Rect::new(
            x,
            y,
            x.saturating_add(width as i32),
            y.saturating_add(height as i32),
        );
        // 端の座標が`i32`の上限に収まらないときは、必ずクライアント領域の外にある。
        let area = Rect::new(0, 0, dest.width() as i32, dest.height() as i32);
        if area.is_empty() {
            return Ok(check_window(hwnd)?);
        }
        inner.blt_back_screen(hwnd, area, dest)
    }

    /// 裏画面の`area`を、`hwnd`のウィンドウの、クライアント領域の`dest`に転送します。
    /// `BltRectBackScreenToWindow`に当たります。
    ///
    /// 大きさが違えば、[`Dx::set_full_screen_scaling_mode`]の方法で拡大か縮小をします。
    /// ほかは[`Dx::blt_back_screen_to_window`]と同じです。
    ///
    /// # Errors
    ///
    /// - `area`が空か、裏画面からはみ出すとき: [`ImageError::InvalidRect`](crate::ImageError::InvalidRect)
    /// - `dest`が空のときと、座標が-32768から32767の範囲にないとき: [`Error::Core`]
    /// - ほかは、[`Dx::blt_back_screen_to_window`]と同じです。
    #[doc(alias = "BltRectBackScreenToWindow")]
    pub fn blt_rect_back_screen_to_window(
        &self,
        hwnd: HWND,
        area: Rect,
        dest: Rect,
    ) -> Result<(), Error> {
        let inner = self.enter();
        if !VIEWPORT.contains_rect(dest) {
            let reason = "座標が-32768から32767の、空でない範囲にしてください";
            return Err(CoreError::invalid_argument("dest", reason).into());
        }
        inner.blt_back_screen(hwnd, area, dest)
    }

    /// ウィンドウが非アクティブで処理が止まっている間に、画面の代わりに表示する画像を設定します。
    /// `LoadPauseGraph`と`LoadPauseGraphFromMem`に当たります。
    ///
    /// `source`には、画像ファイルの名前や内容、イメージなどを渡します。[`GraphSource`]に一覧があります。
    /// 画面と大きさが違えば、画面の全体に広げて表示します。アルファと透過色は使いません。
    ///
    /// [`Dx::process_message`]が、[`Dx::always_run_flag`]が`false`のために待つ間だけ表示します。
    /// アクティブに戻ると、次の[`Dx::screen_flip`]で画面を表示します。
    /// [`Dx::set_use_dx_lib_wm_paint_process`]が`false`のときと、[`Dx::update_layered_window_for_base_image`]などで
    /// ウィンドウの内容を決めている間は、表示しません。
    ///
    /// 解除するには、[`Dx::clear_pause_graph`]を呼びます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// dx.load_pause_graph("pause.png")?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Dx::create_graph`]と同じです。圧縮形式の画像は、展開できなければ[`Error::ImageFile`]になります。
    /// 失敗したときは、前の設定が残ります。
    #[doc(alias = "LoadPauseGraph")]
    #[doc(alias = "LoadPauseGraphWithStrLen")]
    #[doc(alias = "LoadPauseGraphFromMem")]
    pub fn load_pause_graph(&self, source: &(impl GraphSource + ?Sized)) -> Result<(), Error> {
        self.enter().graphics.get()?;
        let options = GraphOptions {
            trans_color: TransColor::None,
            alpha_image_load: false,
            ..Default::default()
        };
        let data = source.graph_data(self, &options)?;
        let image = data
            .image
            .into_base_image()
            .map_err(crate::ImageFileError::from)?;
        let graphics = self.enter().graphics.get()?;
        let pause_graph = graphics.create_pause_graph(Rc::new(image))?;
        graphics.pause_graph.replace(Some(pause_graph));
        Ok(())
    }

    /// [`Dx::load_pause_graph`]の設定を解除します。`LoadPauseGraph`に`NULL`を渡すことに当たります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときは[`Error::Graphics`]を返します。
    pub fn clear_pause_graph(&self) -> Result<(), Error> {
        self.enter().graphics.get()?.pause_graph.replace(None);
        Ok(())
    }
}

impl Inner {
    /// メインウィンドウ以外の`hwnd`に表示するスワップチェインを作る。
    fn create_flip_swap_chain(&self, graphics: &Graphics, hwnd: HWND) -> Result<SwapChain, Error> {
        let client = client_size_of(hwnd).map_err(WindowError::from)?;
        let effect = self.graphics.config.swap_effect;
        let swap_chain = SwapChain::new(&graphics.device, hwnd, client, effect)?;
        // 関連付けが1つのウィンドウに限られても、メインウィンドウでAlt+Enterを止めたままにする。
        graphics.swap_chain.associate(&graphics.device)?;
        Ok(swap_chain)
    }

    /// 作り直した`graphics`の表示先を`hwnd`にする。ウィンドウがなくなっていれば、メインウィンドウのままにする。
    pub(super) fn restore_flip_target(
        &self,
        graphics: &Graphics,
        hwnd: HWND,
        scale: (f64, f64),
    ) -> Result<(), Error> {
        if check_window(hwnd).is_ok() {
            let swap_chain = self.create_flip_swap_chain(graphics, hwnd)?;
            let target = Rc::new(FlipTarget { swap_chain, scale });
            graphics.flip_target.replace(Some(target));
        }
        Ok(())
    }

    fn set_flip_target(&self, target: Option<(HWND, (f64, f64))>) -> Result<(), Error> {
        let graphics = self.graphics.get()?;
        let Some((hwnd, scale)) = target else {
            graphics.release_flip_target();
            return Ok(());
        };
        check_window(hwnd)?;
        for (name, value) in [("scale_x", scale.0), ("scale_y", scale.1)] {
            if !(value.is_finite() && value > 0.0) {
                let reason = "0より大きい有限の値にしてください";
                return Err(CoreError::invalid_argument(name, reason).into());
            }
        }
        if self.window.display_hwnd() == Ok(hwnd) {
            let reason = "メインウィンドウは指定できません";
            return Err(CoreError::invalid_argument("hwnd", reason).into());
        }
        // 同じウィンドウなら、スワップチェインを使い回す。1つのウィンドウに2つは作れないことがあるためである。
        // ほかのウィンドウに替えるときに前のものをすぐに解放できるように、使い回さないなら参照を残さない。
        let reused = graphics
            .flip_target
            .borrow()
            .as_ref()
            .filter(|old| old.swap_chain.hwnd() == hwnd)
            .map(|old| old.swap_chain.clone());
        let swap_chain = match reused {
            Some(swap_chain) => swap_chain,
            None => {
                let swap_chain = self.create_flip_swap_chain(&graphics, hwnd)?;
                graphics.release_flip_target();
                swap_chain
            }
        };
        let target = Rc::new(FlipTarget { swap_chain, scale });
        graphics.flip_target.replace(Some(target));
        Ok(())
    }
}
