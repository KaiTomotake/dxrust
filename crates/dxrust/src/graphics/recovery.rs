//! 失われたグラフィックスデバイスの作り直しと、画像の内容の復元。
//!
//! `screen_flip`などがデバイスの喪失を検出すると、`Graphics`を丸ごと作り直す。利用者の設定は[`SavedGraphics`]に移し、
//! ハンドルの資源は、[`Resource`](crate::handle::Resource)の関数で、同じハンドルのまま作り直す。

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use dxrust_core::BaseImage;
use windows::Win32::{Foundation::HWND, Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED};

use super::{
    BlendGraph,
    Graph,
    GraphSurface,
    Graphics,
    contents::Restoring,
    device::release_unused,
    mask::MaskState,
    render_target::{DrawScreen, Target},
    shader_target::{ShaderTargets, TargetSurfaces},
    shadow_map,
    user_shader::UserShaderSetting,
};
use crate::{Dx, Error, GraphicsError, app::Inner, error::OsError, log::Chain};

type LostCallback = Rc<dyn Fn(&Dx)>;
type RestoreCallback = Rc<dyn Fn(&Dx) -> Result<(), Error>>;

/// デバイスの作り直しの状態と、利用者の関数。
#[derive(Default)]
pub(crate) struct RecoveryState {
    /// 前のデバイスを手放してから、新しいデバイスで作り直すまでの間の、描画の設定。
    saved: RefCell<Option<SavedGraphics>>,
    /// 作り直している途中か。利用者の関数の中から、もう一度始めないようにする。
    restoring: Cell<bool>,
    lost_callback: RefCell<Option<LostCallback>>,
    restore_callback: RefCell<Option<RestoreCallback>>,
    /// 画像の内容を戻す関数。`None`なら、作成元から読み直す。
    restore_graph_callback: RefCell<Option<RestoreCallback>>,
    /// 試験で、作り直しを失敗させる回数と、失敗させる前に作り直すハンドルの数。`None`なら、デバイスを作れない。
    #[cfg(feature = "testing")]
    pub(crate) failures: Cell<(u32, Option<usize>)>,
}

impl RecoveryState {
    /// 描画の資源がない理由。
    pub(super) fn unavailable(&self) -> GraphicsError {
        match &*self.saved.borrow() {
            Some(saved) => GraphicsError::DeviceLost(saved.reason.clone()),
            // 資源を手放している途中で、利用者の作成元の破棄などから呼ばれた。
            None if self.restoring.get() => {
                OsError::new("restore_graph_system", DXGI_ERROR_DEVICE_REMOVED).into()
            }
            None => GraphicsError::Disabled,
        }
    }

    /// デバイスを作り直している途中か。
    pub(super) fn is_restoring(&self) -> bool {
        self.restoring.get()
    }

    /// 作り直すまでの間の、描画先の設定が、裏画面か表画面か。描画を使わない設定でも`true`を返す。
    pub(super) fn draws_main(&self) -> bool {
        (self.saved.borrow().as_ref()).is_none_or(|saved| saved.draw_screen.is_main())
    }

    /// 作り直すまでの間の、描画先の設定が表画面か。
    pub(super) fn draws_front(&self) -> bool {
        (self.saved.borrow().as_ref())
            .is_some_and(|saved| matches!(saved.draw_screen, DrawScreen::Front))
    }

    /// 作り直すまでの間の、描画先の設定。保存した設定がなければ`Back`。
    pub(super) fn draw_screen(&self) -> DrawScreen {
        (self.saved.borrow().as_ref())
            .map(|saved| saved.draw_screen.clone())
            .unwrap_or_default()
    }

    /// 作り直すまでの間の、描画先の大きさ。描画先が裏画面か表画面なら`None`。
    pub(super) fn draw_size(&self) -> Option<(u32, u32)> {
        (self.saved.borrow().as_ref())
            .filter(|saved| !saved.draw_screen.is_main())
            .map(|saved| saved.draw_size)
    }

    /// 作り直すまでの間の、マスクを使って描く設定か。
    pub(super) fn uses_mask(&self) -> bool {
        (self.saved.borrow().as_ref()).is_some_and(|saved| saved.mask.is_enabled())
    }

    /// 保存した設定を捨てる。
    pub(super) fn release(&self) {
        let saved = self.saved.take();
        drop(saved);
    }
}

/// `restoring`を`true`にし、破棄すると戻す。
struct RestoringGuard<'a>(&'a Cell<bool>);

impl<'a> RestoringGuard<'a> {
    fn new(restoring: &'a Cell<bool>) -> Self {
        restoring.set(true);
        Self(restoring)
    }
}

impl Drop for RestoringGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// デバイスを作り直しても残す、描画の設定。
struct SavedGraphics {
    /// デバイスが失われた理由。
    reason: OsError,
    draw_screen: DrawScreen,
    /// 前のデバイスを手放したときの、描画先の大きさ。
    draw_size: (u32, u32),
    shader_targets: TargetSurfaces,
    user_shader: UserShaderSetting,
    z_buffer_graph: Option<Graph>,
    shadow_maps: shadow_map::Slots,
    blend_graph: Option<BlendGraph>,
    mask: MaskState,
    /// `screen_flip`で表示する、メインウィンドウ以外のウィンドウと、表示する倍率。
    flip_target: Option<(HWND, (f64, f64))>,
    pause_graph: Option<Rc<BaseImage>>,
}

impl SavedGraphics {
    /// `graphics`の資源を手放し、設定だけを残す。
    fn new(graphics: Graphics, reason: OsError) -> Self {
        let Graphics {
            target,
            shader_targets,
            user_shader,
            z_buffer_graph,
            shadow_maps,
            blend_graph,
            mask,
            flip_target,
            pause_graph,
            ..
        } = graphics;
        let flip_target = flip_target.into_inner();
        let target = target.into_inner();
        Self {
            reason,
            draw_size: target.screen.size(),
            draw_screen: target.into_draw_screen(),
            shader_targets: shader_targets.into_inner().into_surfaces(),
            user_shader: user_shader.into_inner(),
            z_buffer_graph: z_buffer_graph.into_inner(),
            shadow_maps,
            blend_graph: blend_graph.into_inner(),
            mask: mask.into_inner().without_device(),
            flip_target: flip_target.map(|target| (target.swap_chain.hwnd(), target.scale)),
            pause_graph: pause_graph.into_inner().map(|pause| pause.image),
        }
    }

    /// 捨てた画像を、設定から外して返す。
    fn remove_deleted_graphs(&mut self) -> Vec<Graph> {
        let mut graphs = Vec::new();
        let is_deleted = |draw_screen: &DrawScreen| match draw_screen {
            DrawScreen::Graph(graph) => graph.is_deleted(),
            DrawScreen::GraphSurface(surface) => surface.graph.is_deleted(),
            // 前のデバイスのオブジェクトなので、使えなくなる。
            DrawScreen::External(_) => true,
            DrawScreen::Back | DrawScreen::Front => false,
        };
        if is_deleted(&self.draw_screen) {
            match std::mem::take(&mut self.draw_screen) {
                DrawScreen::Graph(graph) | DrawScreen::GraphSurface(GraphSurface { graph, .. }) => {
                    graphs.push(graph)
                }
                DrawScreen::External(_) | DrawScreen::Back | DrawScreen::Front => {}
            }
        }
        graphs.extend(
            (self.shader_targets.iter_mut())
                .filter_map(|surface| surface.take_if(|surface| surface.graph.is_deleted()))
                .map(|surface| surface.graph),
        );
        graphs.extend(self.user_shader.remove_deleted_graphs());
        graphs.extend(self.z_buffer_graph.take_if(|graph| graph.is_deleted()));
        let blend_graph = (self.blend_graph).take_if(|blend| blend.graph.is_deleted());
        graphs.extend(blend_graph.map(|blend| blend.graph));
        graphs.extend(self.mask.remove_deleted_graph());
        graphs
    }
}

impl Inner {
    /// 描画の資源を、ほかの処理が使っている途中か。
    fn uses_graphics(&self) -> bool {
        let graphics = self.graphics.graphics.borrow();
        (graphics.as_ref()).is_some_and(|graphics| Rc::strong_count(graphics) > 1)
    }

    /// デバイスを作り直せる状態かを確かめる。
    fn can_rebuild_graphics(&self) -> bool {
        !self.graphics.recovery.restoring.get() && !self.uses_graphics()
    }

    /// 前のデバイスと、それに属するものをすべて手放す。
    fn release_device(&self, reason: OsError) -> Result<(), GraphicsError> {
        if self.uses_graphics() {
            return Err(GraphicsError::DeviceInUse);
        }
        let graphics = self.graphics.graphics.take();
        let Some(graphics) = graphics.and_then(Rc::into_inner) else {
            return Ok(());
        };
        let context = graphics.device.context.clone();
        let saved = SavedGraphics::new(graphics, reason);
        self.graphics.recovery.saved.replace(Some(saved));
        self.release_handles();
        // 同じウィンドウに、新しいスワップチェインを作れるようにする。
        release_unused(&context);
        Ok(())
    }

    /// すべてのハンドルの、デバイスに属するものを手放し、捨てた画像を、保存した設定から外す。
    fn release_handles(&self) {
        for resource in self.handles.resources() {
            resource.release_device();
        }
        let Some(mut saved) = self.graphics.recovery.saved.take() else {
            return;
        };
        let was_main = saved.draw_screen.is_main();
        let deleted = saved.remove_deleted_graphs();
        if saved.draw_screen.is_main() && !was_main {
            // 描画先が裏画面に替わるので、`set_draw_screen`と同じように、描く範囲とカメラも合わせる。
            let mut setting = self.graphics.draw_setting();
            let reset = setting.reset_on_set_draw_screen;
            if reset {
                setting.reset_area();
                self.graphics.set_draw_setting(setting);
            }
            let size = self.window.screen_size();
            // 画面の大きさは、初期化のときに確かめているので、失敗しない。
            let _ = self.graphics.update_transform(|transform| {
                if reset {
                    transform.reset(size)
                } else {
                    transform.set_screen_size(size);
                    Ok(())
                }
            });
        }
        self.graphics.recovery.saved.replace(Some(saved));
        // 画像の破棄は、利用者の作成元を破棄することがあるため、設定を戻してから行う。
        drop(deleted);
    }

    /// 新しいデバイスを作り、保存した設定と、ハンドルの資源を作り直す。画像の内容は戻さない。
    ///
    /// 失敗したら、設定を保存したままにする。もう一度呼べる。
    fn rebuild_graphics(&self) -> Result<(), Error> {
        let result = self.rebuild_graphics_once();
        if result.is_err() {
            // 途中まで作り直したものは、新しいデバイスとともに手放す。
            self.release_handles();
        }
        result
    }

    fn rebuild_graphics_once(&self) -> Result<(), Error> {
        let recovery = &self.graphics.recovery;
        #[cfg(feature = "testing")]
        let failure = {
            let (count, handle_num) = recovery.failures.get();
            recovery.failures.set((count.saturating_sub(1), handle_num));
            if count > 0 && handle_num.is_none() {
                let error = OsError::new("D3D11CreateDevice", DXGI_ERROR_DEVICE_REMOVED);
                return Err(GraphicsError::from(error).into());
            }
            handle_num.filter(|_| count > 0)
        };
        let graphics = self.new_graphics()?;
        #[cfg(feature = "testing")]
        let mut handles_left = failure;
        for resource in self.handles.resources() {
            #[cfg(feature = "testing")]
            if let Some(left) = &mut handles_left {
                if *left == 0 {
                    graphics.device.lost.set(Some(DXGI_ERROR_DEVICE_REMOVED));
                }
                *left = left.saturating_sub(1);
            }
            resource.restore_device(&graphics)?;
        }
        {
            // 失敗しうるものは、保存した設定を変えずに作る。
            let saved = recovery.saved.borrow();
            let Some(saved) = &*saved else { return Ok(()) };
            let main = graphics.main.borrow().clone();
            let screen = saved
                .draw_screen
                .screen(self, &graphics)?
                .unwrap_or_else(|| main.clone());
            let target = Target::new(saved.draw_screen.clone(), screen);
            graphics.target.replace(target);
            let targets = ShaderTargets::new(self, &graphics, &saved.shader_targets)?;
            graphics.shader_targets.replace(targets);
            if let Some(image) = &saved.pause_graph {
                let pause_graph = graphics.create_pause_graph(Rc::clone(image))?;
                graphics.pause_graph.replace(Some(pause_graph));
            }
        }
        // DXGIの関数がウィンドウプロシージャを呼ぶことがあるので、借用を終えてから作る。
        let flip_target = (recovery.saved.borrow().as_ref()).and_then(|saved| saved.flip_target);
        if let Some((hwnd, scale)) = flip_target {
            self.restore_flip_target(&graphics, hwnd, scale)?;
        }
        // 上で確かめたので、必ずある。
        let Some(saved) = recovery.saved.take() else {
            return Ok(());
        };
        graphics.user_shader.replace(saved.user_shader);
        graphics.z_buffer_graph.replace(saved.z_buffer_graph);
        graphics.shadow_maps.swap(&saved.shadow_maps);
        graphics.blend_graph.replace(saved.blend_graph);
        graphics.mask.replace(saved.mask);
        self.graphics.graphics.replace(Some(Rc::new(graphics)));
        Ok(())
    }

    /// 利用者の関数を手放す。
    pub(crate) fn release_recovery_callbacks(&self) {
        let recovery = &self.graphics.recovery;
        let lost = recovery.lost_callback.take();
        self.panics.catch(|| drop(lost));
        let restore = recovery.restore_callback.take();
        self.panics.catch(|| drop(restore));
        let graph = recovery.restore_graph_callback.take();
        self.panics.catch(|| drop(graph));
    }
}

/// デバイスが失われたことを示す`Error`を無視する。次に`screen_flip`を呼んで作り直す処理で使う。
pub(crate) fn ignore_device_lost(result: Result<(), Error>) -> Result<(), Error> {
    match result {
        Err(Error::Graphics(GraphicsError::DeviceLost(_))) => Ok(()),
        result => result,
    }
}

impl Dx {
    /// 表示の処理の結果を受け取り、デバイスが失われていれば作り直す。
    pub(super) fn recover_device(&self, result: Result<(), Error>) -> Result<(), Error> {
        match result {
            Err(Error::Graphics(GraphicsError::DeviceLost(reason)))
                if self.enter().can_rebuild_graphics() =>
            {
                self.rebuild_device(reason)
            }
            result => result,
        }
    }

    /// デバイスを作り直し、画像の内容を戻す。`can_rebuild_graphics`が`true`のときに呼ぶ。
    fn rebuild_device(&self, reason: OsError) -> Result<(), Error> {
        let inner = self.enter();
        let recovery = &inner.graphics.recovery;
        let _guard = RestoringGuard::new(&recovery.restoring);
        // ログに出力できなくても、復旧を続ける。
        let log = |text: std::fmt::Arguments<'_>| {
            let _ = inner.log.add_system(text);
        };
        if let Ok(graphics) = inner.graphics.get() {
            // SAFETY: 引数はなく、デバイスは有効である。
            let removed = unsafe { graphics.device.device.GetDeviceRemovedReason() };
            drop(graphics);
            match removed {
                Ok(()) => log(format_args!(
                    "グラフィックスデバイスを作り直します: {reason}"
                )),
                Err(removed) => log(format_args!(
                    "グラフィックスデバイスを作り直します: {reason}(原因 {:#010X})",
                    removed.code().0
                )),
            }
            // 呼び出す前に借用を手放す。
            let callback = recovery.lost_callback.borrow().clone();
            if let Some(callback) = callback {
                callback(self);
            }
            self.enter().release_device(reason)?;
        } else {
            // 前に作り直せなかった後で加えた、画像を捨てる設定に従う。
            self.enter().release_handles();
        }
        self.enter().rebuild_graphics().inspect_err(|error| {
            log(format_args!(
                "グラフィックスデバイスを作り直せません: {}",
                Chain(error)
            ));
        })?;
        log(format_args!("グラフィックスデバイスを作り直しました"));

        // 利用者の関数が画像の内容を戻すなら、利用者が戻せないものだけを、先に戻す。
        let callback = recovery.restore_graph_callback.borrow().clone();
        let library = match callback {
            Some(_) => self.restore_contents(false),
            None => Ok(()),
        };
        let graphs = self.run_restore_graph_callback();
        let callback = recovery.restore_callback.borrow().clone();
        let restored = callback.map_or(Ok(()), |callback| callback(self));
        self.enter();
        library.and(graphs).and(restored)
    }

    /// 画像とハンドルの内容を戻す。1つが失敗しても残りを続け、最初のエラーを返す。
    fn restore_contents(&self, includes_user: bool) -> Result<(), Error> {
        let restoring = Restoring::new(self, includes_user);
        let mut result = Ok(());
        for resource in self.enter().handles.resources() {
            if let Err(error) = resource.restore_contents(&restoring) {
                let info = std::fmt::from_fn(|f| resource.dump_info(f));
                // ログに出力できなくても続ける。
                let _ = self
                    .enter()
                    .log
                    .add_system(format_args!("内容を戻せません({info}): {}", Chain(&error)));
                result = result.and(Err(error));
            }
        }
        result
    }
}

/// グラフィックスデバイスの復旧の関数です。
///
/// ドライバーの更新、GPUの取り外し、GPUの処理の時間切れなどで、グラフィックスデバイスが失われることがあります。
/// 失われると、描画の関数が[`GraphicsError::DeviceLost`]を返すことがあります。次に[`Dx::screen_flip`]を呼ぶと、
/// ライブラリがデバイスを作り直します。[`Graph`](crate::Graph)などのハンドルと、描画の設定は、そのまま使えます。
///
/// ファイルなどから作った画像の内容は、作成元から読み直して戻します。描画先にした画像など、描いて作った内容は戻りません。
/// [`Dx::set_graphics_device_restore_callback_function`]の関数で描き直してください。
///
/// `?`でエラーを返すとプログラムが終わる場合は、次のように、1フレームの描画を分けて、失われたときだけ続けます。
///
/// ```no_run
/// # fn draw_frame(dx: &dxrust::Dx) -> Result<(), dxrust::Error> { Ok(()) }
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{Error, GraphicsError};
///
/// while dx.process_message()? {
///     match draw_frame(dx) {
///         // 次の`screen_flip`が、デバイスを作り直す。
///         Ok(()) | Err(Error::Graphics(GraphicsError::DeviceLost(_))) => {}
///         Err(error) => return Err(error),
///     }
///     dx.screen_flip()?;
/// }
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// グラフィックスデバイスを作り直します。`RestoreGraphSystem`に当たります。
    ///
    /// デバイスが失われたときは[`Dx::screen_flip`]が自動で行うため、ふつうは呼ぶ必要がありません。
    /// 失われていなくても作り直します。裏画面の内容は消え、まだ画面に反映していない描画は捨てます。
    ///
    /// 次の順に処理します。
    ///
    /// 1. [`Dx::set_graphics_device_lost_callback_function`]の関数を呼びます。
    /// 2. デバイスを作り直し、すべてのハンドルの資源と、描画の設定を戻します。初期化のときと違うGPUを使うことがあります。
    /// 3. 画像の内容を戻します([`Dx::run_restore_graph_callback`])。モデルの画像と動画の今のフレームは、
    ///    [`Dx::set_restore_graph_callback`]の関数があっても、ライブラリが戻します。
    /// 4. [`Dx::set_graphics_device_restore_callback_function`]の関数を呼びます。
    ///
    /// 頂点バッファ、索引バッファ、定数バッファ、シェーダー、フォント、モデル、マスク画面の内容は残ります。
    /// シャドウマップと、[`Dx::make_graph`]や[`Dx::make_screen`]で作った画像の内容は消えます。
    /// [`DrawScreen::External`]を描画先にしていれば、[`Dx::set_draw_screen`]で裏画面を設定したときと同じ状態になります。
    ///
    /// # Errors
    ///
    /// - 描画を使わない設定のとき: [`GraphicsError::Disabled`]
    /// - シャドウマップに描いている間([`Dx::shadow_map_draw`])に呼んだとき: [`GraphicsError::ShadowMapDrawing`]
    /// - 作り直している途中か、描画の処理の途中に呼ばれた利用者の関数の中で呼んだとき: [`GraphicsError::DeviceInUse`]
    /// - デバイスか資源を作り直せないとき: その原因のエラー。描画の関数は、作り直せるまで[`GraphicsError::DeviceLost`]を返します。
    ///   この関数か[`Dx::screen_flip`]を呼ぶたびに、もう一度作り直します。
    /// - 画像の内容を戻せないときと、利用者の関数が`Error`を返したとき: 最初のエラー。デバイスは作り直してあり、描画できます。
    ///   ほかの画像の内容は戻っています。戻せない画像は、作ったときと同じ大きさの、すべての成分が0の画像になります。
    #[doc(alias = "RestoreGraphSystem")]
    pub fn restore_graph_system(&self) -> Result<(), Error> {
        let inner = self.enter();
        let reason = match inner.graphics.get() {
            Ok(graphics) => {
                graphics.check_not_shadow_map()?;
                OsError::new("restore_graph_system", DXGI_ERROR_DEVICE_REMOVED)
            }
            Err(GraphicsError::DeviceLost(reason)) => reason,
            Err(error) => return Err(error.into()),
        };
        if !inner.can_rebuild_graphics() {
            return Err(GraphicsError::DeviceInUse.into());
        }
        self.rebuild_device(reason)
    }

    /// すべての画像の内容を、作成元から読み直します。`ReloadFileGraphAll`に当たります。
    ///
    /// [`Dx::load_graph`]や[`Dx::create_graph`]などで作った画像を、同じ作成元と設定で作ったときの内容に戻します。
    /// ファイルから作った画像は、ファイルを読み直します。メモリのデータから作った画像は、作ったときに複製したデータを使います。
    /// [`Dx::re_create_graph`]で置き換えた画像は、置き換えた内容に戻します。画像の一部だけに転送した画素
    /// ([`Dx::blt_to_graph`]など)も戻します。
    ///
    /// 描画先にして描いた内容と、[`Dx::graph_lock`]、[`Dx::fill_graph`]、[`Dx::graph_filter`]などで変えた内容は、
    /// なくなります。作成元のない画像([`Dx::make_graph`]など)は変わりません。
    ///
    /// # Errors
    ///
    /// 読み直せない画像があっても、残りの画像を続けて読み直し、最初のエラーを返します。読み直せない画像の内容は変わりません。
    ///
    /// - 作成元を読めないとき: [`Dx::create_graph`]と同じエラー
    /// - 作成元の画像の大きさが変わっているとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
    /// - 描画を使わない設定のときと、デバイスが失われているとき: [`Error::Graphics`]
    #[doc(alias = "ReloadFileGraphAll")]
    pub fn reload_file_graph_all(&self) -> Result<(), Error> {
        self.enter().graphics.get()?;
        self.restore_contents(true)
    }

    /// デバイスを作り直した後に、画像の内容を戻す関数を設定します。
    /// `SetRestoreGraphCallback`と`SetRestoreShredPoint`に当たります。
    ///
    /// 設定すると、[`Dx::reload_file_graph_all`]の代わりに呼びます。使っている画像だけを戻すときや、
    /// 描いて作る画像も合わせて作り直すときに使います。設定していなければ、[`Dx::reload_file_graph_all`]と同じ処理をします。
    ///
    /// 関数の中で`Dx`を使うときは、引数を使ってください。`Rc<Dx>`を持たせると、互いに参照し合うため、`Dx`が解放されません。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// // 画像が多いときに、読み直している間の画面を表示する。
    /// dx.set_restore_graph_callback(|dx| {
    ///     dx.draw_string(0, 0, "読み込んでいます", dxrust::get_color(255, 255, 255))?;
    ///     dx.screen_flip()?;
    ///     dx.reload_file_graph_all()
    /// });
    /// # Ok(())
    /// # }
    /// ```
    #[doc(alias = "SetRestoreGraphCallback")]
    #[doc(alias = "SetRestoreShredPoint")]
    pub fn set_restore_graph_callback(
        &self,
        callback: impl Fn(&Self) -> Result<(), Error> + 'static,
    ) {
        let recovery = &self.enter().graphics.recovery;
        let old = recovery
            .restore_graph_callback
            .replace(Some(Rc::new(callback)));
        drop(old);
    }

    /// [`Dx::set_restore_graph_callback`]の設定を解除します。`SetRestoreGraphCallback`に`NULL`を渡すことに当たります。
    pub fn clear_restore_graph_callback(&self) {
        let old = self.enter().graphics.recovery.restore_graph_callback.take();
        drop(old);
    }

    /// [`Dx::set_restore_graph_callback`]の関数を設定しているかを返します。`GetValidRestoreShredPoint`に当たります。
    #[doc(alias = "GetValidRestoreShredPoint")]
    pub fn valid_restore_graph_callback(&self) -> bool {
        let recovery = &self.enter().graphics.recovery;
        recovery.restore_graph_callback.borrow().is_some()
    }

    /// 画像の内容を戻す処理を行います。`RunRestoreShred`に当たります。
    ///
    /// [`Dx::set_restore_graph_callback`]の関数があれば、それを呼びます。なければ、[`Dx::reload_file_graph_all`]と同じです。
    ///
    /// # Errors
    ///
    /// 関数が返したエラーか、[`Dx::reload_file_graph_all`]と同じエラーを返します。
    #[doc(alias = "RunRestoreShred")]
    pub fn run_restore_graph_callback(&self) -> Result<(), Error> {
        let inner = self.enter();
        inner.graphics.get()?;
        // 呼び出す前に借用を手放す。
        let callback = inner
            .graphics
            .recovery
            .restore_graph_callback
            .borrow()
            .clone();
        match callback {
            Some(callback) => callback(self),
            None => self.reload_file_graph_all(),
        }
    }

    /// デバイスを作り直す前に呼ぶ関数を設定します。`SetGraphicsDeviceLostCallbackFunction`に当たります。
    ///
    /// [`Dx::graph_id3d11_texture2d`]などで得たDirect3D 11のオブジェクトを手放すときなどに使います。
    /// 作り直した後は、前のデバイスのオブジェクトを使えません。
    ///
    /// 関数の中では、描画の関数は[`GraphicsError::DeviceLost`]を返すことがあります。
    /// 作り直しに失敗して、もう一度作り直すときは、呼びません。
    #[doc(alias = "SetGraphicsDeviceLostCallbackFunction")]
    pub fn set_graphics_device_lost_callback_function(&self, callback: impl Fn(&Self) + 'static) {
        let recovery = &self.enter().graphics.recovery;
        let old = recovery.lost_callback.replace(Some(Rc::new(callback)));
        drop(old);
    }

    /// [`Dx::set_graphics_device_lost_callback_function`]の設定を解除します。`SetGraphicsDeviceLostCallbackFunction`に`NULL`を渡すことに当たります。
    pub fn clear_graphics_device_lost_callback_function(&self) {
        let old = self.enter().graphics.recovery.lost_callback.take();
        drop(old);
    }

    /// デバイスを作り直し、画像の内容を戻した後に呼ぶ関数を設定します。
    /// `SetGraphicsDeviceRestoreCallbackFunction`に当たります。
    ///
    /// 描いて作った画像の内容を作り直すときなどに使います。関数が返した`Error`は、
    /// [`Dx::screen_flip`]か[`Dx::restore_graph_system`]が返します。
    #[doc(alias = "SetGraphicsDeviceRestoreCallbackFunction")]
    pub fn set_graphics_device_restore_callback_function(
        &self,
        callback: impl Fn(&Self) -> Result<(), Error> + 'static,
    ) {
        let recovery = &self.enter().graphics.recovery;
        let old = recovery.restore_callback.replace(Some(Rc::new(callback)));
        drop(old);
    }

    /// [`Dx::set_graphics_device_restore_callback_function`]の設定を解除します。`SetGraphicsDeviceRestoreCallbackFunction`に`NULL`を渡すことに当たります。
    pub fn clear_graphics_device_restore_callback_function(&self) {
        let old = self.enter().graphics.recovery.restore_callback.take();
        drop(old);
    }

    /// デバイスを作り直すときに、画像を捨てるかを設定します。`SetDeviceLostDeleteGraphFlag`に当たります。
    ///
    /// 既定値は`false`です。`true`にすると、内容を戻さずに捨てます。すぐに作り直す画像の、読み直しを省くときに使います。
    ///
    /// 捨てた画像を使うと、[`GraphicsError::GraphDeleted`]になります。描画先などに設定していれば、設定から外れます。
    /// [`Movie::graph`](crate::Movie::graph)の画像を捨てると、動画の再生が止まります。
    /// 同じテクスチャの別の部分を使う画像は、それぞれの設定に従います。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]の画像のときは[`Error::HandleOwnerMismatch`]、すでに捨てた画像のときは
    /// [`GraphicsError::GraphDeleted`]を返します。
    #[doc(alias = "SetDeviceLostDeleteGraphFlag")]
    pub fn set_device_lost_delete_graph_flag(
        &self,
        graph: &Graph,
        delete: bool,
    ) -> Result<(), Error> {
        graph.get(self.enter())?.set_deletes_on_device_lost(delete);
        Ok(())
    }

    /// 画像がなくなったかを知らせる値を設定します。`SetGraphLostFlag`に当たります。
    ///
    /// 設定すると`false`になります。画像のすべての複製を破棄したときと、
    /// [`Dx::set_device_lost_delete_graph_flag`]の設定で捨てたときに、`true`になります。
    /// 1つの画像に設定できるのは1つだけです。別の値か`None`(既定値)を設定すると、前の値は変わらなくなります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_device_lost_delete_graph_flag`]と同じです。
    #[doc(alias = "SetGraphLostFlag")]
    pub fn set_graph_lost_flag(
        &self,
        graph: &Graph,
        lost_flag: Option<Rc<Cell<bool>>>,
    ) -> Result<(), Error> {
        graph.get(self.enter())?.set_lost_flag(lost_flag);
        Ok(())
    }
}
