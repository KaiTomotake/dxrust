//! dxrustのうち、OSに依存しない部分です。
//!
//! 利用者は通常、このクレートを直接使わず、`dxrust`が再公開する型を使います。

mod archive;
mod charcode;
mod color;
mod error;
mod file;
pub mod geometry;
mod image;
pub mod math;
mod midi;
mod private_profile;
mod random;
mod rect;
mod sound;

pub use archive::{
    ArchiveError,
    ArchiveStreamFunction,
    DxArchivePreLoadTask,
    DxArchivePriority,
    dxa_decode,
    dxa_encode,
    hash_crc32,
};
pub use charcode::{CharCodeError, CharCodeFormat, convert_string_char_code_format};
pub use color::{
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    ColorU8,
    PackedFormat,
    Palette,
    get_color,
};
pub use error::Error;
pub use file::{
    FileError,
    FileInfo,
    FileIoError,
    FileRead,
    FileReadTask,
    FindIterator,
    ScanfArg,
    Stream,
    StreamFunction,
    convert_full_path,
    system_time_from_file_time,
};
pub use image::{
    AlphaSource,
    BaseImage,
    BaseImageMut,
    BaseImageRef,
    ColorMatchBltOptions,
    CompressedFormat,
    ImageData,
    ImageDataMut,
    ImageError,
    PixelAlpha,
    ShavedMode,
    TextureFormat,
    TextureImage,
};
pub use midi::{MidiError, MidiSequencer, MidiSong};
pub use private_profile::PrivateProfile;
pub use random::RandHandle;
pub use rect::{Rect, RectF};
pub use sound::{
    LoopArea,
    MAX_CHANNELS,
    MIN_VOLUME,
    Mixer,
    MixerSound,
    OutputClock,
    PacketDecoder,
    PacketSound,
    PcmSound,
    PlanChange,
    PlayPlan,
    PlayType,
    PreparedStream,
    RateConverter,
    ReverbBuffer,
    ReverbPreset,
    SampleDecoder,
    SampleFormat,
    SamplePlayer,
    SampleSource,
    SoftSound,
    SoftSoundPlayerStock,
    SoundCurrentTimeType,
    SoundDataError,
    SoundFormat,
    SoundId,
    SoundListener,
    SoundReverbParam,
    StereoFrames,
    StreamBuffer,
    StreamLoop,
    StreamParts,
    StreamSection,
    StreamSource,
    VolumeCurve,
    WavInfo,
    WavReader,
    change_pitch,
    clamp_pan,
    clamp_volume,
    milli_seconds_to_samples,
    pitch_ratio,
    read_packets,
    samples_to_milli_seconds,
};
