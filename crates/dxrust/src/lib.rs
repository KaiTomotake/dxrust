//! DxLibを参考にした、Windows向けのゲームライブラリです。
//!
//! [`Dx::builder`]で初期化し、[`Dx::process_message`]が`false`を返すまでループします。
//!
//! ```no_run
//! use dxrust::Dx;
//!
//! fn main() -> Result<(), dxrust::Error> {
//!     let dx = Dx::builder()
//!         .window_mode(true)
//!         .graph_mode(640, 480)
//!         .main_window_text("サンプル")
//!         .init()?;
//!     dx.set_background_color(32, 64, 128, 255);
//!
//!     while dx.process_message()? {
//!         dx.clear_draw_screen()?;
//!         dx.screen_flip()?;
//!     }
//!     dx.end()
//! }
//! ```
//!
//! # スレッド
//!
//! [`Dx`]と描画などのハンドルは、初期化したスレッドだけで使えます。
//!
//! ```compile_fail,E0277
//! fn assert_send<T: Send>() {}
//! assert_send::<dxrust::Dx>();
//! ```
//!
//! ```compile_fail,E0277
//! fn assert_sync<T: Sync>() {}
//! assert_sync::<dxrust::Dx>();
//! ```
//!
//! 実装の計画は`docs/roadmap.md`、DxLibとの違いは`docs/differences.md`にあります。
#![cfg(windows)]

mod app;
mod archive;
mod async_load;
mod callback;
mod com;
mod date;
mod dib;
mod dll;
mod error;
mod file;
mod font;
mod gdi;
mod graphics;
mod handle;
mod image;
mod image_wic;
mod input;
mod instance;
mod loader;
mod log;
mod log_draw;
mod media_foundation;
mod model;
mod movie;
mod music;
mod network;
mod soft_image;
mod sound;
mod system;
#[cfg(feature = "testing")]
#[doc(hidden)]
pub mod testing;
mod text_input;
mod window;

/// dxrustの版です。DxLibの`DXLIB_VERSION_STR`に当たります。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub use app::{Dx, DxBuilder};
pub use async_load::{AsyncLoad, AsyncLoadError, AsyncLoadTask};
pub use date::DateData;
pub use dib::{
    BmpInfo,
    DibGraph,
    DibGraphOptions,
    conv_bitmap_to_graph_image,
    conv_graph_image_to_bitmap,
};
pub use dxrust_codec::{
    id3::Mp3TagInfo,
    image::{
        GraphImage,
        ImageFileError,
        LoadImageOptions,
        UserGraphLoadFunction,
        jpeg::JpegSampling,
    },
    theora::TheoraError,
    vorbis::OggComment,
};
/// [`Error::Core`]が包む、OSに依存しない処理のエラーです。
pub use dxrust_core::Error as CoreError;
pub use dxrust_core::{
    AlphaSource,
    ArchiveError,
    BaseImage,
    BaseImageMut,
    BaseImageRef,
    ChannelFormat,
    ChannelType,
    CharCodeError,
    CharCodeFormat,
    ColorData,
    ColorF,
    ColorMatchBltOptions,
    ColorU8,
    CompressedFormat,
    DxArchivePreLoadTask,
    DxArchivePriority,
    FileError,
    FileInfo,
    FileIoError,
    FileRead,
    FileReadTask,
    FindIterator,
    ImageData,
    ImageDataMut,
    ImageError,
    LoopArea,
    MidiError,
    PackedFormat,
    Palette,
    PixelAlpha,
    PlayType,
    PrivateProfile,
    RandHandle,
    Rect,
    RectF,
    ReverbPreset,
    SampleFormat,
    ScanfArg,
    ShavedMode,
    SoftSound,
    SoftSoundPlayerStock,
    SoundCurrentTimeType,
    SoundDataError,
    SoundFormat,
    SoundReverbParam,
    Stream,
    StreamFunction,
    StreamLoop,
    TextureFormat,
    TextureImage,
    convert_string_char_code_format,
    geometry,
    get_color,
    hash_crc32,
    math::{
        self,
        Double4,
        Float2,
        Float4,
        Matrix,
        MatrixD,
        Quaternion,
        QuaternionD,
        Vector,
        VectorD,
    },
};
pub use dxrust_model::{
    AnimKey,
    AnimKeyTimeType,
    AnimKeyType,
    AnimTarget,
    DisablePhysicsNameWordMode,
    GradTexture,
    LoadModelOptions,
    MaterialBlendType,
    ModelCollHit,
    ModelCollPoly,
    ModelError,
    ModelPart,
    PhysicsCalcPrecision,
    PmdPmxAnimationFpsMode,
    RefPolygon,
    RefVertex,
    RefVertexAttribute,
    ReferenceMesh,
    SaveMv1Options,
    SaveMv1Type,
    SaveXOptions,
    SemiTransDrawMode,
    ShapeRateType,
    UsePhysicsMode,
};
pub use error::{
    Error,
    FontError,
    GraphicsError,
    InputError,
    LogError,
    MusicError,
    NetworkError,
    OsError,
    SoundError,
    SystemError,
    WindowError,
};
pub use file::FindFiles;
pub use font::{
    CharSet,
    DrawCharInfo,
    DrawStringSize,
    Font,
    FontCharInfo,
    FontDataFileOptions,
    FontDataOptions,
    FontDrawType,
    FontFile,
    FontImageBitDepth,
    FontOptions,
    FontType,
    RotaStringOptions,
    StringColor,
    check_font_name,
    enum_font_name,
    enum_font_name_ex,
};
pub use graphics::{
    AdapterLuid,
    AlphaMasked,
    AsyncGraphSource,
    BillboardStyle,
    Blend,
    BlendDesc,
    BlendGraph,
    BlendGraphPosMode,
    BlendGraphType,
    BlendMode,
    BlendOp,
    BmpImage,
    BrightClipType,
    BufferIndex,
    BufferVertex,
    CameraClip,
    ChipMap,
    CircleGaugeStyle,
    CmpType,
    CubeData,
    Culling,
    CustomBlend,
    DisplayInfo,
    DisplayMode,
    DownScaleDiv,
    DrawMode,
    DrawScreen,
    ExternalScreen,
    FeatureLevel,
    FogMode,
    FullScreenResolutionMode,
    FullScreenScalingMode,
    GaussPixelWidth,
    GeometryShader,
    Graph,
    GraphBlend,
    GraphBlendScalingFilterMode,
    GraphColorBitDepth,
    GraphData,
    GraphDivision,
    GraphFilter,
    GraphFilterBltBlendMode,
    GraphLock,
    GraphOptions,
    GraphSource,
    GraphSurface,
    HueType,
    ImageSaveType,
    IndexBuffer,
    Light,
    LightRangeAtten,
    LightType,
    LineData,
    Mask,
    MaskChannel,
    MaskTransMode,
    MaterialParam,
    ModelDrawMode,
    MultiSample,
    PixelShader,
    PointData,
    PolygonVertex,
    PrimitiveType,
    RectData,
    ResourceGraph,
    RgbaSelect,
    RotaGraph3dStyle,
    RotaGraphStyle,
    ScreenOptions,
    ScreenState,
    ShaderConstant,
    ShaderConstantBuffer,
    ShaderModel,
    ShaderType,
    ShaderVertex2d,
    ShaderVertex3d,
    ShadowMap,
    ShapeStyle,
    SurfaceColor,
    SwapEffect,
    TextureAddressMode,
    TransColor,
    UseDisplay,
    Vertex2d,
    Vertex2dShader,
    Vertex3d,
    Vertex3dShader,
    VertexBuffer,
    VertexShader,
    VideoMemorySize,
    WriteZMode,
    ZBufferBitDepth,
    calc_polygon_binormal_and_tangents_to_shader,
    calc_polygon_indexed_binormal_and_tangents_to_shader,
};
pub use handle::HandleType;
pub use input::{
    CheckInput,
    DirectInputMouseMode,
    HitInput,
    HitKeyCounts,
    HitKeys,
    Joypad,
    JoypadDirectInputState,
    JoypadGuid,
    JoypadInput,
    JoypadInputType,
    JoypadMotor,
    JoypadName,
    JoypadType,
    JoypadXInputState,
    KeyInput,
    MouseButton,
    MouseButtons,
    MouseInputLog,
    MouseInputLog2,
    MouseLogType,
    TouchInputData,
    TouchInputPoint,
    XInputButton,
    XInputButtons,
};
pub use model::{
    AttachedAnim,
    MeshCategory,
    Model,
    ModelMaterialType,
    ModelReferenceMeshOptions,
    ModelTextureOptions,
    ModelTriangleListVertex,
    ModelVertex,
    ModelVertexType,
};
pub use movie::{Movie, MovieDecodeError, MovieError, MoviePlayType, OpenMovieOptions};
pub use music::{MidiMode, Music};
pub use network::{
    IpData,
    Ipv6Data,
    NetWork,
    NetWorkOptions,
    NetWorkState,
    UdpReceived,
    UdpSocket,
    host_ip_by_name,
    host_ip_by_name_ipv6,
    my_ip_address,
    my_ip_address_ipv6,
};
pub use soft_image::SoftImage;
pub use sound::{
    ReadSoundFunction,
    SoftSoundPlayer,
    Sound,
    SoundDataType,
    SoundOutput,
    StreamSound,
};
pub use system::{
    PcInfo,
    ResourceId,
    VideoInfo,
    WindowsVersion,
    battery_life_percent,
    conv_micro_seconds_to_sys_performance_count,
    conv_milli_seconds_to_sys_performance_count,
    conv_nano_seconds_to_sys_performance_count,
    conv_seconds_to_sys_performance_count,
    conv_sys_performance_count_to_micro_seconds,
    conv_sys_performance_count_to_milli_seconds,
    conv_sys_performance_count_to_nano_seconds,
    conv_sys_performance_count_to_seconds,
    date_time,
    now_count,
    now_hi_performance_count,
    now_sys_performance_count,
    sys_performance_frequency,
    task_instance,
    use_mmx_flag,
    use_sse_flag,
    use_sse2_flag,
    window_os_version,
};
pub use text_input::{
    CtrlCode,
    ImeInputData,
    ImeInputMode,
    InputChar,
    KeyInputCharType,
    KeyInputEndCharaMode,
    KeyInputHandle,
    KeyInputOptions,
    KeyInputResult,
    KeyInputState,
    KeyInputStringColor,
    ObtainsStringClip,
    ObtainsStringOptions,
    ObtainsStringPosition,
    StringSelect,
};
pub use window::{
    DefaultState,
    KeyAccelModifiers,
    MenuItemId,
    MenuItemMark,
    MenuParent,
    ToolBarButtonState,
    ToolBarButtonType,
    ToolBarImage,
    WindowMaximizeButtonBehavior,
    WindowRgn,
    WindowStyleMode,
    WindowZOrder,
};
/// [`Dx::main_window_handle`]などが返す型の定義元です。
pub use windows;
