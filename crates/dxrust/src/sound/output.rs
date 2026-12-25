//! 音の出力方式の設定。

use std::{sync::Arc, time::Duration};

use windows::Win32::Media::Audio::DirectSound::IDirectSound8;

use super::{
    SoundConfig,
    backend::{
        Backend,
        DirectSound,
        DirectSoundSlot,
        Fallback,
        RETRY,
        Silent,
        Wasapi,
        WaveOut,
        XAudio2,
    },
};
use crate::{CoreError, Dx, DxBuilder, Error};

/// 音を混ぜるサンプリング周波数の既定値。原典と同じ。
pub(super) const DEFAULT_SAMPLES_PER_SEC: u32 = 44100;

/// 設定できるサンプリング周波数の最小値。
const MIN_SAMPLES_PER_SEC: u32 = 8000;

/// 設定できるサンプリング周波数の最大値。
const MAX_SAMPLES_PER_SEC: u32 = 192_000;

/// 設定できるWASAPIの周期の最大値。
const MAX_DEVICE_PERIOD: Duration = Duration::from_secs(1);

/// 音の出力方式です。[`DxBuilder::sound_output`]に渡します。
///
/// どの方式も、OSの既定の出力機器を使います。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum SoundOutput {
    /// XAudio2。`SetEnableXAudioFlag`に`TRUE`を渡すことに当たります。
    #[default]
    #[doc(alias = "SetEnableXAudioFlag")]
    XAudio2,
    /// WASAPI(Windows Audio Session API)。`SetEnableWASAPIFlag`に`TRUE`を渡すことに当たります。
    #[doc(alias = "SetEnableWASAPIFlag")]
    Wasapi {
        /// 排他モードを使うか。
        ///
        /// 遅れを小さくできますが、ほかのアプリの音は鳴らなくなります。ほかのアプリが占有しているときや、機器の設定で
        /// 許可されていないときは、使えません。機器が[`DxBuilder::sound_samples_per_sec`]の周波数に対応して
        /// いなければ、ほかの周波数に変換します。
        exclusive: bool,
        /// 排他モードでは機器に音を渡す周期、共有モードではためておく音の長さ。1秒まで設定できます。
        ///
        /// 短いほど遅れが小さくなり、途切れやすくなります。共有モードでは、OSが決めた長さより短くなりません。
        ///
        /// 機器が対応する最短の周期より短ければ、最短の周期を使います。`None`なら、機器の既定の周期を使います。
        device_period: Option<Duration>,
    },
    /// DirectSound。[`Dx::direct_sound_obj`]で、使っているオブジェクトを得られます。
    DirectSound {
        /// ソフトウェアで混ぜるバッファを使うか。`SetUseSoftwareMixingSoundFlag`に当たります。
        ///
        /// Windows Vista以降のDirectSoundは、`false`でもソフトウェアで混ぜるため、通常は違いがありません。
        #[doc(alias = "SetUseSoftwareMixingSoundFlag")]
        software_mixing: bool,
    },
    /// `waveOut…`関数。`SetEnableMMEwaveOutFlag`に`TRUE`を渡すことに当たります。
    #[doc(alias = "SetEnableMMEwaveOutFlag")]
    WaveOut {
        /// 機器に1度に渡すサンプル数。2つを交互に使います。
        ///
        /// 小さいほど遅れが小さくなり、途切れやすくなります。1から、1秒に当たる数まで設定できます。
        /// `None`なら、1/30秒に当たる数を使います。
        buffer_samples: Option<u32>,
    },
    /// 音を出さず、時間に合わせて再生だけを進めます。
    ///
    /// 再生の関数は成功し、再生位置も進みます。
    Silent,
}

impl SoundOutput {
    fn validate(self, samples_per_sec: u32) -> Result<(), CoreError> {
        match self {
            Self::Wasapi {
                device_period: Some(period),
                ..
            } if period > MAX_DEVICE_PERIOD => Err(CoreError::invalid_argument(
                "device_period",
                "1秒以下にしてください",
            )),
            Self::WaveOut {
                buffer_samples: Some(samples),
            } if !(1..=samples_per_sec).contains(&samples) => Err(CoreError::invalid_argument(
                "buffer_samples",
                "1から、1秒に当たる数までにしてください",
            )),
            _ => Ok(()),
        }
    }
}

impl SoundConfig {
    pub(super) fn validate_output(&self) -> Result<(), CoreError> {
        if !(MIN_SAMPLES_PER_SEC..=MAX_SAMPLES_PER_SEC).contains(&self.samples_per_sec) {
            return Err(CoreError::invalid_argument(
                "samples_per_sec",
                "8000から192000までにしてください",
            ));
        }
        if self.outputs.is_empty() {
            return Err(CoreError::invalid_argument(
                "outputs",
                "1つ以上の出力方式を指定してください",
            ));
        }
        self.outputs
            .iter()
            .try_for_each(|output| output.validate(self.samples_per_sec))
    }

    /// 設定した順に試す出力を作る。
    pub(super) fn create_backend(&self, slot: &DirectSoundSlot) -> Arc<dyn Backend> {
        let mut backends: Vec<Arc<dyn Backend>> = Vec::new();
        for output in &self.outputs {
            if *output == SoundOutput::Silent {
                // 先に試した方式があれば、使えるようになったかを調べ直す。
                let retry = (!backends.is_empty()).then_some(RETRY);
                backends.push(Arc::new(Silent::new(retry)));
                // 無音での続行は必ず成功するため、後の方式は使わない。
                break;
            }
            backends.push(match (&self.backend, *output) {
                (Some(backend), _) => Arc::clone(backend),
                (None, SoundOutput::XAudio2 | SoundOutput::Silent) => Arc::new(XAudio2::default()),
                (
                    None,
                    SoundOutput::Wasapi {
                        exclusive,
                        device_period,
                    },
                ) => Arc::new(Wasapi {
                    exclusive,
                    device_period,
                }),
                (None, SoundOutput::DirectSound { software_mixing }) => Arc::new(DirectSound {
                    software_mixing,
                    slot: slot.clone(),
                }),
                (None, SoundOutput::WaveOut { buffer_samples }) => {
                    Arc::new(WaveOut { buffer_samples })
                }
            });
        }
        Arc::new(Fallback(backends))
    }
}

/// 音の出力の設定です。
impl DxBuilder {
    /// 音の出力方式を、試す順に設定します。既定値は、[`SoundOutput::XAudio2`]だけです。
    ///
    /// 前から順に試し、初めに使えたもので音を出します。使っている途中で、機器が取り外されるなどして使えなくなったときも、
    /// 次の方式に移ります。すべて使えないときは、再生の関数が
    /// [`SoundError::OutputUnavailable`](crate::SoundError::OutputUnavailable)を返し、約1秒ごとに、また前から順に試します。
    ///
    /// 出力機器がなくても、エラーにせずに続けるには、最後に[`SoundOutput::Silent`]を加えます。音を出さずに再生を進めながら、約1秒ごとに、
    /// 前の方式が使えるようになったかを調べます。[`SoundOutput::Silent`]より後の方式は使いません。
    ///
    /// ```no_run
    /// use dxrust::{Dx, SoundOutput};
    ///
    /// # fn main() -> Result<(), dxrust::Error> {
    /// // 排他モード、共有モードの順に試し、どちらも使えなければ、無音で続ける。
    /// let dx = Dx::builder()
    ///     .sound_output(&[
    ///         SoundOutput::Wasapi {
    ///             exclusive: true,
    ///             device_period: None,
    ///         },
    ///         SoundOutput::Wasapi {
    ///             exclusive: false,
    ///             device_period: None,
    ///         },
    ///         SoundOutput::Silent,
    ///     ])
    ///     .init()?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// `outputs`が空のときと、出力方式の値が範囲外のときは、[`DxBuilder::init`]が[`Error::Core`]を返します。
    ///
    /// MIDIの演奏には影響しません。
    #[doc(alias = "SetEnableXAudioFlag")]
    #[doc(alias = "SetEnableWASAPIFlag")]
    #[doc(alias = "SetEnableMMEwaveOutFlag")]
    pub fn sound_output(mut self, outputs: &[SoundOutput]) -> Self {
        self.sound.outputs = outputs.to_vec();
        self
    }

    /// 音を混ぜるサンプリング周波数(Hz)を設定します。`SetEnableWASAPIFlag`と`SetEnableMMEwaveOutFlag`の`SamplePerSec`に当たります。
    ///
    /// すべての出力方式に使います。機器の周波数が異なるときは、変換してから鳴らします。8000から192000までにないときは、
    /// [`DxBuilder::init`]が[`Error::Core`]を返します。既定値は44100です。
    pub fn sound_samples_per_sec(mut self, samples_per_sec: u32) -> Self {
        self.sound.samples_per_sec = samples_per_sec;
        self
    }

    /// 音の機能を使わないかを設定します。`SetNotSoundFlag`に当たります。
    ///
    /// `true`にすると、音と曲を作る関数、[`Dx::play_beep`]、[`Dx::set_enable_sound_capture_flag`]は
    /// [`SoundError::Disabled`](crate::SoundError::Disabled)を返します。音声が入った動画は、音声なしで開きます。
    /// [`SoftSound`](crate::SoftSound)のように、音を鳴らさずに扱う関数は使えます。
    pub fn not_sound(mut self, not_sound: bool) -> Self {
        self.sound.not_sound = not_sound;
        self
    }
}

/// DirectSoundのオブジェクトを得る関数です。
impl Dx {
    /// 音の出力に使っているDirectSoundのオブジェクトを返します。`GetDSoundObj`に当たります。
    ///
    /// [`SoundOutput::DirectSound`]で出力しているときだけ、返します。ほかの方式で出力しているときと、
    /// [`Dx::set_enable_sound_capture_flag`]の設定の間は`None`です。
    ///
    /// 型は、[`windows`](crate::windows)クレートのものです。機器を開き直すと、別のオブジェクトになります。得たオブジェクトの協調レベルを
    /// 変えると、ライブラリの音にも影響します。機器を開き直している間は、`None`になることがあります。
    ///
    /// # Errors
    ///
    /// - [`DxBuilder::not_sound`]の設定のときは[`SoundError::Disabled`](crate::SoundError::Disabled)。
    /// - 音を出力するスレッドを作れないときは[`SoundError::CreateThread`](crate::SoundError::CreateThread)。
    /// - 音を出力できないときは[`SoundError::OutputUnavailable`](crate::SoundError::OutputUnavailable)。
    #[doc(alias = "GetDSoundObj")]
    pub fn direct_sound_obj(&self) -> Result<Option<IDirectSound8>, Error> {
        let sound = &self.enter().sound;
        sound.check_output()?;
        Ok(sound.direct_sound.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 設定を出力方式に伝える() {
        let backend = |outputs: &[SoundOutput], slot| {
            let config = SoundConfig {
                outputs: outputs.to_vec(),
                ..SoundConfig::default()
            };
            format!("{:?}", config.create_backend(slot))
        };
        let period = Some(Duration::from_millis(7));
        let slot = DirectSoundSlot::default();
        let outputs = [
            SoundOutput::Wasapi {
                exclusive: true,
                device_period: period,
            },
            SoundOutput::Wasapi {
                exclusive: false,
                device_period: None,
            },
            SoundOutput::DirectSound {
                software_mixing: true,
            },
            SoundOutput::DirectSound {
                software_mixing: false,
            },
            SoundOutput::WaveOut {
                buffer_samples: Some(123),
            },
            SoundOutput::WaveOut {
                buffer_samples: None,
            },
            SoundOutput::XAudio2,
        ];
        let expected = [
            "Wasapi { exclusive: true, device_period: Some(7ms) }".to_owned(),
            "Wasapi { exclusive: false, device_period: None }".to_owned(),
            format!("DirectSound {{ software_mixing: true, slot: {slot:?} }}"),
            format!("DirectSound {{ software_mixing: false, slot: {slot:?} }}"),
            "WaveOut { buffer_samples: Some(123) }".to_owned(),
            "WaveOut { buffer_samples: None }".to_owned(),
            "XAudio2 { device_id: None }".to_owned(),
        ];
        assert_eq!(
            backend(&outputs, &slot),
            format!("Fallback([{}])", expected.join(", "))
        );
        assert_eq!(
            backend(&[SoundOutput::default()], &slot),
            "Fallback([XAudio2 { device_id: None }])"
        );
    }
}
