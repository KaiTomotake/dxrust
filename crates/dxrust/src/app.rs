use std::{io::Write as _, rc::Rc};

use crate::{
    Error,
    async_load::{AsyncLoadConfig, AsyncLoadState},
    callback::PanicStore,
    com::Com,
    file::{FileConfig, FileState},
    font::{FontConfig, FontState},
    graphics::{GraphicsConfig, GraphicsState, enable_dpi_awareness},
    handle::HandleList,
    image::ImageState,
    input::{InputConfig, InputState},
    instance::{self, InstanceId, InstanceSlot},
    log::{LogConfig, LogState},
    log_draw::LogDrawState,
    movie::MovieState,
    music::{MusicConfig, MusicState},
    network::NetworkState,
    sound::{SoundConfig, SoundState},
    system::SystemState,
    text_input::{TextInputConfig, TextInputState},
    window::{WindowConfig, WindowState},
};

/// 初期化前の設定です。[`Dx::builder`]で作ります。
///
/// DxLibで`DxLib_Init`の前に呼ぶ設定関数に当たります。
#[derive(Debug, Clone, Default)]
#[must_use = "`init`を呼ぶまで初期化されません"]
pub struct DxBuilder {
    pub(crate) window: WindowConfig,
    pub(crate) graphics: GraphicsConfig,
    pub(crate) log: LogConfig,
    pub(crate) file: FileConfig,
    pub(crate) font: FontConfig,
    pub(crate) input: InputConfig,
    pub(crate) sound: SoundConfig,
    pub(crate) music: MusicConfig,
    pub(crate) text_input: TextInputConfig,
    pub(crate) async_load: AsyncLoadConfig,
}

impl DxBuilder {
    /// ライブラリを初期化します。`DxLib_Init`に当たります。
    ///
    /// # Errors
    ///
    /// - すでに初期化されているときは[`Error::AlreadyInitialized`]。
    /// - 設定の値が不正なときは[`Error::Core`]。
    /// - 指定したディスプレイがないときは[`Error::System`]。
    /// - 同じアプリがすでに起動しているときは[`WindowError::DoubleStart`](crate::WindowError::DoubleStart)。
    ///   [`DxBuilder::double_start_valid_flag`]で、起動できるように変えられます。
    /// - ログファイルを作れないときは[`Error::Log`]。
    /// - ウィンドウ、描画、入力の準備に失敗したときは、その原因。途中まで準備したものは解放します。
    pub fn init(mut self) -> Result<Dx, Error> {
        self.window.resolve_user_window()?;
        self.window.validate()?;
        self.graphics.validate()?;
        self.log.validate()?;
        self.font.validate()?;
        self.input.validate()?;
        self.sound.validate()?;
        self.async_load.validate()?;
        let file = FileState::new(&self.file)?;
        let graphics = GraphicsState::new(&self.graphics, self.window.draw_screen_size())?;

        let slot = InstanceSlot::acquire()?;
        // 先に起動したアプリのログを消さないように、ログファイルを作る前に調べる。
        self.window.check_double_start()?;
        // DPIに関わるWin32の関数を呼ぶ前に設定する。
        enable_dpi_awareness();
        // 動いている`Dx`のログを消さないように、初期化の権利を得た後に作る。
        let log = LogState::open(&self.log)?;
        log.add_system(format_args!(
            "dxrust {}の初期化を始めます",
            env!("CARGO_PKG_VERSION")
        ))?;
        let com = Com::initialize().map_err(|error| log.init_failed(Error::Com(error)))?;
        let dx = Dx {
            inner: Rc::new(Inner {
                panics: PanicStore::default(),
                window: WindowState::new(&self.window),
                graphics,
                log,
                log_draw: LogDrawState::new(),
                file,
                font: FontState::new(&self.font),
                sound: SoundState::new(&self.sound),
                image: ImageState::default(),
                movie: MovieState::default(),
                music: MusicState::new(&self.music),
                input: InputState::new(&self.input),
                network: NetworkState::default(),
                system: SystemState::new(),
                text_input: TextInputState::new(&self.text_input),
                async_load: AsyncLoadState::new(&self.async_load),
                handles: Rc::default(),
                #[cfg(feature = "testing")]
                message_hook: Default::default(),
                com,
                slot,
            }),
        };
        // ここから先で失敗すると、`dx`の破棄が途中までの準備を片付ける。
        self.prepare(&dx.inner)
            .map_err(|error| dx.inner.log.init_failed(error))?;
        dx.inner.slot.mark_ready();
        Ok(dx)
    }

    fn prepare(&self, inner: &Rc<Inner>) -> Result<(), Error> {
        inner.create_window(&self.window)?;
        inner.create_graphics(&self.window, &self.graphics)?;
        inner.create_input()?;
        inner.create_text_input()?;
        inner.finish_window_init(&self.window)?;
        inner.log_initialized()
    }
}

/// 初期化されたライブラリです。
///
/// 破棄すると終了処理をします。終了処理の結果を確かめるときは[`Dx::end`]を使います。
/// 終了した後は、もう一度初期化できます。
pub struct Dx {
    inner: Rc<Inner>,
}

impl Dx {
    /// 初期化前の設定を始めます。
    pub fn builder() -> DxBuilder {
        DxBuilder::default()
    }

    /// 初期化されているかを返します。`DxLib_IsInit`に当たります。
    ///
    /// 別のスレッドで初期化されている場合も`true`です。
    pub fn is_init() -> bool {
        instance::is_ready()
    }

    /// 終了処理をします。`DxLib_End`に当たります。
    ///
    /// [`Dx::async_load`]で始めた、進んでいる読み込みがあれば、その処理が終わるまで待ちます。[`Dx`]を破棄したときも同じです。
    ///
    /// # Errors
    ///
    /// - コールバックで起きたpanicがまだ再開されていないときは[`Error::CallbackPanicked`]。
    /// - ウィンドウを破棄できないときは[`Error::Window`]。
    /// - ログファイルに書き込めないときは[`Error::Log`]。
    ///
    /// `Error`を返した場合も、終了処理は済んでいます。
    pub fn end(self) -> Result<(), Error> {
        let result = self.inner.shut_down();
        match self.inner.panics.take_message() {
            Some(message) => Err(Error::CallbackPanicked { message }),
            None => result,
        }
    }

    /// 公開する関数の入り口。コールバックで起きたpanicがあれば、ここで再開する。
    pub(crate) fn enter(&self) -> &Inner {
        self.inner.panics.resume();
        &self.inner
    }
}

impl std::fmt::Debug for Dx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dx")
            .field("id", &self.inner.id())
            .finish_non_exhaustive()
    }
}

impl Drop for Dx {
    fn drop(&mut self) {
        if let Err(error) = self.inner.shut_down() {
            // `Drop`は失敗を返せない。結果が必要な場合は`end`を使う。
            let _ = writeln!(std::io::stderr(), "dxrust: 終了処理が失敗しました: {error}");
        }
        self.inner.panics.report();
    }
}

/// `Dx`の中身。ウィンドウプロシージャからも参照するため、`Rc`に置いてアドレスを固定する。
///
/// ウィンドウプロシージャは、Win32やDXGIの関数の中からも呼ばれる。これらの関数や利用者のコールバックを
/// 呼ぶ間は、`RefCell`の借用を残さない。
pub(crate) struct Inner {
    pub(crate) panics: PanicStore,
    pub(crate) window: WindowState,
    pub(crate) graphics: GraphicsState,
    pub(crate) log: LogState,
    pub(crate) log_draw: LogDrawState,
    pub(crate) file: FileState,
    pub(crate) font: FontState,
    pub(crate) sound: SoundState,
    pub(crate) image: ImageState,
    pub(crate) movie: MovieState,
    pub(crate) music: MusicState,
    pub(crate) input: InputState,
    pub(crate) network: NetworkState,
    pub(crate) system: SystemState,
    pub(crate) text_input: TextInputState,
    pub(crate) async_load: Rc<AsyncLoadState>,
    pub(crate) handles: Rc<HandleList>,
    #[cfg(feature = "testing")]
    pub(crate) message_hook: std::cell::RefCell<Option<crate::testing::MessageHook>>,
    // フィールドは宣言順に破棄される。COM、初期化の権利の順に最後まで残す。
    com: Rc<Com>,
    slot: InstanceSlot,
}

impl Inner {
    pub(crate) fn id(&self) -> InstanceId {
        self.slot.id()
    }

    pub(crate) fn com(&self) -> Rc<Com> {
        Rc::clone(&self.com)
    }

    /// 終了処理。2回目以降は何もしない。
    fn shut_down(&self) -> Result<(), Error> {
        // 作業スレッドは、ほかの分野の状態を使うことがあるため、先に終わらせる。
        self.async_load.shut_down(&self.panics);
        self.release_window_hooks();
        self.release_input();
        self.release_text_input();
        self.music.shut_down();
        self.sound.shut_down();
        self.network.shut_down();
        self.log_draw.release(&self.panics);
        self.font.release(&self.panics);
        self.graphics.release(&self.panics);
        let result = self.destroy_window();
        // `Inner`の解放はFFI境界の中で起きることがあるため、利用者のコールバックはここで手放す。
        self.release_stream_function();
        self.release_user_graph_load_functions();
        #[cfg(feature = "testing")]
        {
            let hook = self.message_hook.borrow_mut().take();
            self.panics.catch(|| drop(hook));
        }
        self.close_log(result)
    }
}
