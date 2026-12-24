//! 音のデータの読み取りと、機器に依存しないミキサーです。
//!
//! 音を鳴らす処理は、すべて[`Mixer`]が行います。`dxrust`は、混ぜた標本を出力機器に渡すだけです。
//! 新しい種類の音は、[`SampleSource`]を実装して追加します。

mod clock;
mod error;
mod fft;
mod format;
mod frames;
mod level;
mod loop_area;
mod mixer;
mod pcm;
mod player;
mod resample;
mod route;
mod soft_sound;
mod source;
mod stream;
mod stretch;
mod voice;
mod wav;

pub use clock::OutputClock;
pub use error::SoundDataError;
pub use format::{SampleFormat, SoundFormat};
pub use frames::StereoFrames;
pub use level::{
    MIN_VOLUME,
    VolumeCurve,
    clamp_pan,
    clamp_volume,
    milli_seconds_to_samples,
    samples_to_milli_seconds,
};
pub use loop_area::LoopArea;
pub use mixer::{Mixer, MixerSound, PlanChange, SoundId};
pub use pcm::PcmSound;
pub use player::{SamplePlayer, SoftSoundPlayerStock};
pub use route::{PlayPlan, StreamSection};
pub use soft_sound::SoftSound;
pub use source::{MAX_CHANNELS, SampleSource};
pub use stream::{
    PreparedStream,
    SampleDecoder,
    StreamBuffer,
    StreamLoop,
    StreamParts,
    StreamSource,
};
pub use voice::{PlayType, SoundCurrentTimeType};
pub use wav::WavReader;
