use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, WIN32_ERROR},
        Graphics::Dxgi::{
            DXGI_ERROR_DEVICE_HUNG,
            DXGI_ERROR_DEVICE_REMOVED,
            DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_DRIVER_INTERNAL_ERROR,
        },
    },
    core::HRESULT,
};

/// dxrustの処理で起きるエラーです。
///
/// DxLibの`GetLastErrorCode`と`GetLastErrorMessage`に当たる情報は、各関数が返すこの値から得られます。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// すでに初期化されています。初期化できるのは、1つのプロセスで同時に1つだけです。
    #[error("dxrustはすでに初期化されています")]
    AlreadyInitialized,
    /// 終了した[`Dx`](crate::Dx)、または別の[`Dx`](crate::Dx)で作ったハンドルを使いました。
    #[error("終了したDx、または別のDxで作ったハンドルです")]
    HandleOwnerMismatch,
    /// コールバックの中で起きたpanicを、終了処理で検出しました。
    #[error("コールバックがpanicしました: {message}")]
    CallbackPanicked {
        /// panicのメッセージ。文字列でない場合は、その旨を表す文です。
        message: String,
    },
    /// COMの初期化に失敗しました。
    #[error("COMを初期化できません")]
    Com(#[source] OsError),
    /// OSに依存しない処理のエラーです。
    #[error(transparent)]
    Core(#[from] dxrust_core::Error),
    /// ウィンドウのエラーです。
    #[error(transparent)]
    Window(#[from] WindowError),
    /// 描画のエラーです。
    #[error(transparent)]
    Graphics(#[from] GraphicsError),
    /// キーボード、マウス、タッチ、ジョイパッドの入力のエラーです。
    #[error(transparent)]
    Input(#[from] InputError),
    /// ログのエラーです。
    #[error(transparent)]
    Log(#[from] LogError),
    /// 画像ファイルの読み込みと保存のエラーです。
    #[error(transparent)]
    ImageFile(#[from] dxrust_codec::image::ImageFileError),
    /// OSの画像コーデック(WIC)が、対応する形式の画像を読めません。
    #[error("OSの画像コーデックで画像を読めません")]
    Wic(#[source] OsError),
    /// GDIのビットマップを作れません。
    #[error("ビットマップを作れません")]
    Dib(#[source] OsError),
    /// 時刻、クリップボード、リソースなど、OSの情報と機能のエラーです。
    #[error(transparent)]
    System(#[from] SystemError),
    /// 音の出力のエラーです。
    #[error(transparent)]
    Sound(#[from] SoundError),
    /// フォントのエラーです。
    #[error(transparent)]
    Font(#[from] FontError),
    /// 3Dモデルのエラーです。
    #[error(transparent)]
    Model(#[from] dxrust_model::ModelError),
    /// 動画のエラーです。
    #[error(transparent)]
    Movie(#[from] crate::MovieError),
    /// MIDIの演奏のエラーです。
    #[error(transparent)]
    Music(#[from] MusicError),
    /// 通信のエラーです。
    #[error(transparent)]
    Network(#[from] NetworkError),
    /// 非同期読み込みのエラーです。
    #[error(transparent)]
    AsyncLoad(#[from] crate::AsyncLoadError),
    /// 日時を変換できません。
    #[error("日時を変換できません")]
    DateTime(#[source] OsError),
}

impl From<dxrust_core::ImageError> for Error {
    fn from(error: dxrust_core::ImageError) -> Self {
        Self::Core(error.into())
    }
}

impl From<dxrust_core::CharCodeError> for Error {
    fn from(error: dxrust_core::CharCodeError) -> Self {
        Self::Core(error.into())
    }
}

impl From<dxrust_core::FileError> for Error {
    fn from(error: dxrust_core::FileError) -> Self {
        Self::Core(error.into())
    }
}

impl From<dxrust_core::SoundDataError> for Error {
    fn from(error: dxrust_core::SoundDataError) -> Self {
        Self::Core(error.into())
    }
}

impl From<dxrust_core::MidiError> for Error {
    fn from(error: dxrust_core::MidiError) -> Self {
        Self::Core(error.into())
    }
}

/// ウィンドウの処理で起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum WindowError {
    /// [`DxBuilder::not_win`](crate::DxBuilder::not_win)により、ウィンドウを使わない設定です。
    #[error("ウィンドウを使わない設定です")]
    Disabled,
    /// ウィンドウはすでに破棄されています。
    #[error("ウィンドウはすでに破棄されています")]
    Destroyed,
    /// 同じアプリがすでに起動しています。
    ///
    /// [`DxBuilder::double_start_valid_flag`](crate::DxBuilder::double_start_valid_flag)で、起動できるように変えられます。
    #[error("同じアプリがすでに起動しています")]
    DoubleStart,
    /// 引数のウィンドウがないか、破棄されています。
    #[error("ウィンドウのハンドルが無効です")]
    InvalidHandle,
    /// 利用者が用意したウィンドウ([`DxBuilder::user_window`](crate::DxBuilder::user_window))では、この操作はできません。
    #[error("利用者が用意したウィンドウでは、この操作はできません")]
    UserWindow,
    /// 透明な部分を持つウィンドウの設定([`Dx::set_use_update_layered_window_flag`](crate::Dx::set_use_update_layered_window_flag))に
    /// していないか、フルスクリーンです。
    #[error("透明な部分を持つウィンドウの設定になっていません")]
    NotLayered,
    /// 指定したメニューの項目がないか、メニューを使っていません。
    #[error("指定したメニューの項目がありません")]
    MenuItemNotFound,
    /// ツールバーを準備していません。
    ///
    /// 先に、[`Dx::setup_tool_bar`](crate::Dx::setup_tool_bar)を呼んでください。
    #[error("ツールバーがありません")]
    ToolBarNotCreated,
    /// 指定した番号のツールバーのボタンがありません。
    #[error("指定したツールバーのボタンがありません")]
    ToolBarButtonNotFound,
    /// ディスプレイの画面モードを変えられません。
    #[error("ディスプレイの画面モードを変えられません(ChangeDisplaySettingsExWの戻り値: {code})")]
    ChangeDisplayMode {
        /// `ChangeDisplaySettingsExW`が返した、`DISP_CHANGE_…`の値。
        code: i32,
    },
    /// OSの機能が失敗しました。
    #[error(transparent)]
    Os(#[from] OsError),
}

/// 描画の処理で起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum GraphicsError {
    /// [`DxBuilder::not_draw`](crate::DxBuilder::not_draw)などにより、描画を使わない設定です。
    #[error("描画を使わない設定です")]
    Disabled,
    /// 指定したグラフィックスアダプターがありません。
    #[error("指定したグラフィックスアダプターがありません")]
    AdapterNotFound,
    /// 垂直同期を待てるディスプレイがありません。
    #[error("垂直同期を待てるディスプレイがありません")]
    OutputNotFound,
    /// 現在の描画先か、シェーダーの描画先の画像を、描く画像や写す元の画像として使いました。
    ///
    /// 先に、[`Dx::set_draw_screen`](crate::Dx::set_draw_screen)で描画先を替えるか、
    /// [`Dx::set_render_target_to_shader`](crate::Dx::set_render_target_to_shader)で描画先から外してください。
    #[error("描画先にしている画像は、描く画像や写す元の画像として使えません")]
    DrawScreenInUse,
    /// シャドウマップに描いている間([`Dx::shadow_map_draw`](crate::Dx::shadow_map_draw))は使えない機能を使いました。
    #[error("シャドウマップに描いている間は、この機能を使えません")]
    ShadowMapDrawing,
    /// マスク画面がないときに、マスク画面を使う機能を使いました。
    ///
    /// 先に、[`Dx::create_mask_screen`](crate::Dx::create_mask_screen)を呼んでください。
    #[error("マスク画面がありません")]
    MaskScreenNotCreated,
    /// 使っているDirect3D 11の機能レベルでは、この機能を使えません。
    #[error("この機能には、Direct3D 11の機能レベル{required:?}以上が必要です")]
    UnsupportedFeatureLevel {
        /// 必要な機能レベル。
        required: crate::FeatureLevel,
    },
    /// ドライバーの更新や取り外しなどで、グラフィックスデバイスが失われました。
    #[error("グラフィックスデバイスが失われました")]
    DeviceLost(#[source] OsError),
    /// 描画の処理の途中に呼ばれたコールバックの中では、グラフィックスデバイスを作り直せません。
    #[error("描画の処理の途中では、グラフィックスデバイスを作り直せません")]
    DeviceInUse,
    /// グラフィックスデバイスを作り直したときに、画像を捨てました。
    ///
    /// [`Dx::set_device_lost_delete_graph_flag`](crate::Dx::set_device_lost_delete_graph_flag)を参照してください。
    #[error("グラフィックスデバイスを作り直したときに捨てた画像です")]
    GraphDeleted,
    /// 別のグラフィックスデバイスで作ったDirect3D 11のオブジェクトを渡しました。
    #[error("別のグラフィックスデバイスで作ったオブジェクトです")]
    DeviceMismatch,
    /// シェーダーをコンパイルできません。
    #[error("シェーダーをコンパイルできません: {message}")]
    ShaderCompile {
        /// コンパイラーのメッセージ。
        message: String,
    },
    /// コンパイルしたシェーダーのデータではないか、データが壊れています。
    #[error("シェーダーのデータを読めません: {reason}")]
    InvalidShader {
        /// 理由。
        reason: &'static str,
    },
    /// 読み込む関数と、シェーダーの種類が違います。
    #[error("シェーダーの種類が違います(必要な種類: {expected:?}、データの種類: {actual:?})")]
    ShaderTypeMismatch {
        /// 読み込もうとした種類。
        expected: crate::ShaderType,
        /// データの種類。
        actual: crate::ShaderType,
    },
    /// 頂点シェーダーが読む値のうち、頂点バッファの頂点にないものがあります。
    ///
    /// 使えるセマンティクスは、[`Vertex3dShader`](crate::Vertex3dShader)にあります。
    #[error("頂点シェーダーが読む値のうち、頂点バッファの頂点にないものがあります")]
    VertexLayoutMismatch,
    /// 同時に使えない描画先の組み合わせで、利用者のシェーダーを使って描きました。
    ///
    /// 条件は、[`Dx::set_render_target_to_shader`](crate::Dx::set_render_target_to_shader)にあります。
    #[error(
        "描画先の、大きさかマルチサンプルの設定が違うか、同じ面とミップマップを重ねて使っています"
    )]
    RenderTargetMismatch,
    /// OSの機能が失敗しました。
    #[error(transparent)]
    Os(OsError),
}

impl From<OsError> for GraphicsError {
    /// デバイスが失われたことを示すコードは`DeviceLost`に、ほかは`Os`にする。
    fn from(error: OsError) -> Self {
        let lost = [
            DXGI_ERROR_DEVICE_REMOVED,
            DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_DEVICE_HUNG,
            DXGI_ERROR_DRIVER_INTERNAL_ERROR,
        ];
        if lost.contains(&HRESULT(error.code)) {
            Self::DeviceLost(error)
        } else {
            Self::Os(error)
        }
    }
}

/// 入力の処理で起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InputError {
    /// [`DxBuilder::not_input`](crate::DxBuilder::not_input)により、入力を使わない設定です。
    #[error("入力を使わない設定です")]
    Disabled,
    /// 入力された文字を保管する場所がいっぱいです。
    #[error("入力された文字を保管する場所がいっぱいです")]
    CharBufferFull,
    /// 指定した番号のジョイパッドが接続されていません。
    #[error("指定した番号のジョイパッドが接続されていません")]
    JoypadNotConnected,
    /// ジョイパッドが、指定した機能に対応していません。
    #[error("ジョイパッドが、指定した機能に対応していません")]
    JoypadUnsupported,
    /// OSの機能が失敗しました。
    #[error(transparent)]
    Os(#[from] OsError),
}

/// OSの情報と機能を扱う処理で起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SystemError {
    /// クリップボードの処理の途中で届いたメッセージの処理から、クリップボードを使いました。
    #[error("クリップボードを使っている途中です")]
    ClipboardInUse,
    /// 指定した番号のモニターがありません。
    #[error("指定した番号のモニターがありません")]
    MonitorNotFound,
    /// OSの機能が失敗しました。
    #[error(transparent)]
    Os(#[from] OsError),
}

/// フォントの処理で起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FontError {
    /// 文字の字形を得られません。
    #[error("文字`{ch}`の字形を得られません")]
    Glyph {
        /// 得られなかった文字。
        ch: char,
        /// 原因。
        source: OsError,
    },
    /// フォントデータファイルに、文字の字形がありません。
    ///
    /// [`Dx::load_font_data_to_handle`](crate::Dx::load_font_data_to_handle)などで作ったフォントで起きます。
    /// [`Dx::add_substitution_font_to_handle`](crate::Dx::add_substitution_font_to_handle)で、代わりのフォントを登録できます。
    #[error("フォントデータファイルに、文字`{ch}`の字形がありません")]
    GlyphNotFound {
        /// なかった文字。
        ch: char,
    },
    /// フォントデータファイルではないか、データが壊れています。
    #[error("フォントデータファイルを読めません: {reason}")]
    InvalidDataFile {
        /// 理由。
        reason: &'static str,
    },
    /// 字形の大きさやデータの量が、フォントデータファイルで表せる範囲を超えています。
    #[error("字形の大きさかデータの量が、フォントデータファイルで表せる範囲を超えています")]
    DataFileTooLarge,
    /// フォントデータファイルを書き込めません。
    #[error("フォントデータファイル`{}`を書き込めません", path.display())]
    Save {
        /// 保存しようとしたファイル。
        path: std::path::PathBuf,
        /// 原因。
        source: OsError,
    },
    /// OSの機能が失敗しました。
    #[error(transparent)]
    Os(#[from] OsError),
}

/// 音の出力で起きるエラーです。
///
/// 音のデータのエラーは[`SoundDataError`](crate::SoundDataError)で、[`Error::Core`]が包みます。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SoundError {
    /// [`DxBuilder::not_sound`](crate::DxBuilder::not_sound)により、音を使わない設定です。
    #[error("音を使わない設定です")]
    Disabled,
    /// [`Dx::set_enable_sound_capture_flag`](crate::Dx::set_enable_sound_capture_flag)の設定の間は、終わるまで待つ再生ができません。
    #[error("音をキャプチャする間は、終わるまで待つ再生ができません")]
    Capturing,
    /// [`Dx::set_enable_sound_capture_flag`](crate::Dx::set_enable_sound_capture_flag)で、音をキャプチャする設定にしていません。
    #[error("音をキャプチャする設定にしていません")]
    NotCapturing,
    /// 音を出力できません。[`DxBuilder::sound_output`](crate::DxBuilder::sound_output)で設定した方式が、すべて使えません。
    ///
    /// 出力機器がないときや、取り外されたときに起きます。初めに試した方式の原因を持ちます。
    /// 機器は約1秒ごとに探し直します。使えるようになった後は、再び再生できます。
    #[error("音を出力できません")]
    OutputUnavailable(#[source] OsError),
    /// 音のためのスレッドを作れません。
    #[error("音のためのスレッドを作れません")]
    CreateThread(#[source] OsError),
    /// ストリーム再生の音は複製できません。
    #[error("ストリーム再生の音は複製できません")]
    StreamDuplication,
    /// 音声ファイルを書き込めません。
    #[error("音声ファイル`{}`を書き込めません", path.display())]
    Save {
        /// 保存しようとしたファイル。
        path: std::path::PathBuf,
        /// 原因。
        source: OsError,
    },
}

/// MIDIの演奏で起きるエラーです。
///
/// MIDIファイルのデータのエラーは[`MidiError`](crate::MidiError)で、[`Error::Core`]が包みます。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MusicError {
    /// MIDIの音源を使えません。音源がないときや、演奏中に取り外されたときに起きます。
    #[error("MIDIの音源を使えません({operation}の戻り値: {code})")]
    OutputUnavailable {
        /// 失敗したOSの関数の名前。
        operation: &'static str,
        /// 関数が返した、`MMSYSERR_…`か`MIDIERR_…`の値。
        code: u32,
    },
    /// 演奏するスレッドを作れません。
    #[error("MIDIを演奏するスレッドを作れません")]
    CreateThread(#[source] OsError),
}

/// 通信で起きるエラーです。
///
/// [`OsError::code`]の下位16ビットは、WinSockのエラーコード(`WSAECONNREFUSED`など)です。
/// `GetWinSockLastError`に当たる情報は、ここから得られます。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
#[doc(alias = "GetWinSockLastError")]
pub enum NetworkError {
    /// ホスト名が見つからないか、DNSサーバーに問い合わせられません。
    #[error("ホストが見つかりません")]
    HostNotFound(#[source] OsError),
    /// ホストに、指定した種類(IPv4かIPv6)のアドレスがありません。
    #[error("ホストに、指定した種類のIPアドレスがありません")]
    AddressNotFound,
    /// 接続できません。
    #[error("接続できません")]
    Connect(#[source] OsError),
    /// 制限時間までに接続できませんでした。
    #[error("制限時間までに接続できませんでした")]
    ConnectTimeOut,
    /// まだ接続が完了していません。
    #[error("まだ接続が完了していません")]
    NotConnected,
    /// 接続が切れています。
    #[error("接続が切れています")]
    Disconnected {
        /// 原因。相手が正常に切断したときは`None`です。
        source: Option<OsError>,
    },
    /// 負の長さが届きました。接続は切れています。
    ///
    /// 相手がDxLib独自の通信形式を使っていないときに起きます。
    /// 詳細は[`NetWorkOptions::use_dx_protocol`](crate::NetWorkOptions::use_dx_protocol)にあります。
    #[error("受信したデータの長さが不正です: {length}")]
    InvalidDataLength {
        /// 届いた値。
        length: i32,
    },
    /// 送受信するデータを置くメモリが足りません。受信中に起きたときは、接続は切れています。
    #[error("送受信するデータを置くメモリが足りません")]
    OutOfMemory,
    /// すでに接続を受け付けています。
    #[error("すでに接続を受け付けています")]
    AlreadyListening,
    /// 接続を受け付けていません。
    #[error("接続を受け付けていません")]
    NotListening,
    /// ソケットとIPアドレスの一方がIPv4で、もう一方がIPv6です。
    #[error("ソケットとIPアドレスの種類(IPv4、IPv6)が違います")]
    AddressFamilyMismatch,
    /// 送信専用のソケットで、送信先のポート番号を省略しました。
    #[error("送信先のポート番号がありません")]
    NoSendPort,
    /// UDPで1回に送れる長さを超えています。
    #[error("UDPで1回に送れる長さを超えています")]
    DataTooLarge,
    /// 届いたデータより、受け取るバッファーが小さいです。
    #[error("届いたデータより、受け取るバッファーが小さいです")]
    BufferTooSmall,
    /// OSの送信の準備ができていません。
    #[error("送信の準備ができていません")]
    NotReady,
    /// OSの機能が失敗しました。
    #[error(transparent)]
    Os(#[from] OsError),
}

/// ログの出力で起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LogError {
    /// ログファイルを作れません。
    #[error("ログファイル`{}`を作れません", path.display())]
    CreateFile {
        /// 作ろうとしたファイルの絶対パス。
        path: std::path::PathBuf,
        /// 原因。
        source: OsError,
    },
    /// 引数の`Display`などが失敗し、文字列を作れません。
    #[error("ログの文字列を作れません")]
    Format,
    /// OSの機能が失敗しました。
    #[error(transparent)]
    Os(#[from] OsError),
}

/// OSの機能が返したエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{operation}が失敗しました(0x{code:08X}): {}", self.message())]
pub struct OsError {
    operation: &'static str,
    code: i32,
}

impl OsError {
    pub(crate) fn new(operation: &'static str, code: HRESULT) -> Self {
        Self {
            operation,
            code: code.0,
        }
    }

    /// 呼び出しスレッドの`GetLastError`の値から作ります。
    pub(crate) fn last(operation: &'static str) -> Self {
        Self::new(operation, windows::core::Error::from_thread().code())
    }

    /// 標準ライブラリの入出力のエラーから作ります。
    pub(crate) fn from_io(operation: &'static str, error: &std::io::Error) -> Self {
        // OSを呼ぶ前に標準ライブラリが拒否した場合は、コードがない。ヌル文字を含むパスなどが当たる。
        let code = error
            .raw_os_error()
            .map_or(E_INVALIDARG, |code| WIN32_ERROR(code as u32).to_hresult());
        Self::new(operation, code)
    }

    /// 失敗した操作の名前を返します。
    pub fn operation(&self) -> &'static str {
        self.operation
    }

    /// `HRESULT`の値を返します。Win32のエラーコードは`HRESULT`に変換されています。
    pub fn code(&self) -> i32 {
        self.code
    }

    /// OSが用意している説明文を返します。説明がないコードでは空です。
    pub fn message(&self) -> String {
        HRESULT(self.code).message()
    }
}

/// `windows`クレートの`Result`に、失敗した操作の名前を付けます。
pub(crate) trait OsResultExt<T> {
    fn os(self, operation: &'static str) -> Result<T, OsError>;
}

impl<T> OsResultExt<T> for windows::core::Result<T> {
    fn os(self, operation: &'static str) -> Result<T, OsError> {
        self.map_err(|error| OsError::new(operation, error.code()))
    }
}

/// 成功を返したのに出力がない場合を、エラーとして扱います。
pub(crate) fn required<T>(value: Option<T>, operation: &'static str) -> Result<T, OsError> {
    value.ok_or_else(|| OsError::new(operation, windows::Win32::Foundation::E_POINTER))
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use windows::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, SetLastError};

    use super::*;

    #[test]
    fn 操作の名前とhresultを保持する() {
        let result: windows::core::Result<()> = Err(E_INVALIDARG.into());
        let error = result.os("CreateTexture2D").unwrap_err();
        assert_eq!(error.operation(), "CreateTexture2D");
        assert_eq!(error.code() as u32, 0x8007_0057);
        assert!(
            error
                .to_string()
                .starts_with("CreateTexture2Dが失敗しました(0x80070057): ")
        );
    }

    #[test]
    fn win32のエラーコードをhresultに変換する() {
        // SAFETY: スレッドごとの値を書き換えるだけで、前提条件はない。
        unsafe { SetLastError(ERROR_CLASS_ALREADY_EXISTS) };
        // HRESULT_FROM_WIN32(1410)
        assert_eq!(OsError::last("RegisterClassExW").code() as u32, 0x8007_0582);
    }

    #[test]
    fn 入出力のエラーを変換する() {
        // HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND)
        let error = OsError::from_io("read", &std::io::Error::from_raw_os_error(2));
        assert_eq!(error.code() as u32, 0x8007_0002);
        assert_eq!(error.operation(), "read");
        let error = OsError::from_io("read", &std::io::ErrorKind::InvalidInput.into());
        assert_eq!(error.code(), E_INVALIDARG.0);
    }

    #[test]
    fn 出力がなければエラーにする() {
        assert_eq!(required(Some(3), "f"), Ok(3));
        assert_eq!(
            required::<i32>(None, "f").unwrap_err().code() as u32,
            0x8000_4003
        );
    }

    #[test]
    fn デバイスが失われたことを区別する() {
        let error = |code: u32| OsError::new("Present", HRESULT(code as i32));
        // DEVICE_REMOVED、DEVICE_HUNG、DEVICE_RESET、DRIVER_INTERNAL_ERROR
        for code in [0x887A_0005, 0x887A_0006, 0x887A_0007, 0x887A_0020] {
            assert_eq!(
                GraphicsError::from(error(code)),
                GraphicsError::DeviceLost(error(code))
            );
        }
        // INVALID_CALL、NOT_FOUND、E_INVALIDARG
        for code in [0x887A_0001, 0x887A_0002, 0x8007_0057] {
            assert_eq!(
                GraphicsError::from(error(code)),
                GraphicsError::Os(error(code))
            );
        }
    }

    #[test]
    fn 原因をたどれる() {
        let os = OsError::new("Present", E_INVALIDARG);
        let error = Error::from(GraphicsError::DeviceLost(os.clone()));
        assert_eq!(error.source().unwrap().to_string(), os.to_string());
    }
}
