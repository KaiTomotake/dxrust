//! 読み込むときの、音程と長さの変更。

use dxrust_core::{LoopArea, change_pitch, pitch_ratio};

use super::{SoundDataType, load::SoundInput};
use crate::{CoreError, Dx, Error};

/// 音程を変える範囲(セント)。10オクターブ。
const MAX_CENTS: f32 = 12000.0;

/// 読み込む音の、音程と長さの設定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PitchSettings {
    cents: f32,
    stretch: f32,
}

impl Default for PitchSettings {
    fn default() -> Self {
        Self {
            cents: 0.0,
            stretch: 1.0,
        }
    }
}

/// 読み込む音の、音程と長さを変える関数です。
///
/// 設定した後に読み込む音に影響します。すでに読み込んだ音には影響しません。どちらも、読み込むときに標本を計算し直すため、
/// 長い音では時間がかかります。
///
/// - [`Dx::load_sound_mem`]、[`Dx::load_sound_mem_by_mem_image`]と、それらに似た、1つの音から作る関数に影響します。
///   [`Dx::load_sound_mem2`]と、[`StreamSound`](crate::StreamSound)で複数の音をつなぐ関数には影響しません。
/// - 音程か長さを変える音は、[`SoundDataType`]の設定にかかわらず、すべてメモリに置きます。標本の形式は
///   32ビットの浮動小数点数になります。
/// - 音声ファイルなどに書かれたループ範囲は、長さに合わせて変えます。[`Dx::set_create_sound_loop_area_time_pos`]などで
///   設定する範囲は、長さを変えた後の音での範囲です。
///
/// 再生しながら速さと音程を一緒に変えるときは、[`Dx::set_frequency_sound_mem`]を使います。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// // 長さを変えずに、1オクターブ高い音にする。
/// dx.set_create_sound_pitch_rate(1200.0)?;
/// let voice = dx.load_sound_mem("voice.wav")?;
/// dx.set_create_sound_pitch_rate(0.0)?;
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// 読み込む音の音程を、セントで変えます。`SetCreateSoundPitchRate`に当たります。
    ///
    /// 100で半音、1200で1オクターブ上がります。負の値では下がります。長さは変わりません。既定値は0です。
    ///
    /// # Errors
    ///
    /// -12000から12000までにないときは[`Error::Core`]。
    pub fn set_create_sound_pitch_rate(&self, cents: f32) -> Result<(), Error> {
        let pitch = &self.enter().sound.create.pitch;
        if !(-MAX_CENTS..=MAX_CENTS).contains(&cents) {
            return Err(
                CoreError::invalid_argument("cents", "-12000から12000までにしてください").into(),
            );
        }
        pitch.update(|pitch| PitchSettings { cents, ..pitch });
        Ok(())
    }

    /// [`Dx::set_create_sound_pitch_rate`]で設定した値を返します。`GetCreateSoundPitchRate`に当たります。
    pub fn create_sound_pitch_rate(&self) -> f32 {
        self.enter().sound.create.pitch.get().cents
    }

    /// 読み込む音の長さを、元の長さに対する倍率で変えます。`SetCreateSoundTimeStretchRate`に当たります。
    ///
    /// 2にすると、長さが2倍になります。音程は変わりません。既定値は1です。
    ///
    /// # Errors
    ///
    /// 0より大きい有限の値でないときは[`Error::Core`]。
    pub fn set_create_sound_time_stretch_rate(&self, rate: f32) -> Result<(), Error> {
        let pitch = &self.enter().sound.create.pitch;
        if !(rate.is_finite() && rate > 0.0) {
            return Err(
                CoreError::invalid_argument("rate", "0より大きい有限の値にしてください").into(),
            );
        }
        pitch.update(|pitch| PitchSettings {
            stretch: rate,
            ..pitch
        });
        Ok(())
    }

    /// [`Dx::set_create_sound_time_stretch_rate`]で設定した値を返します。`GetCreateSoundTimeStretchRate`に当たります。
    pub fn create_sound_time_stretch_rate(&self) -> f32 {
        self.enter().sound.create.pitch.get().stretch
    }

    /// 音程か長さを変えるときは、すべての標本を展開する種類を返す。
    pub(super) fn data_type_for_pitch(&self, data_type: SoundDataType) -> SoundDataType {
        if self.enter().sound.create.pitch.get() == PitchSettings::default() {
            data_type
        } else {
            SoundDataType::MemNoPress
        }
    }

    /// 設定に従って音程と長さを変える。`area`は、元の音での範囲。
    pub(super) fn apply_pitch(
        &self,
        data: SoundInput,
        area: LoopArea,
    ) -> Result<(SoundInput, LoopArea), Error> {
        let pitch = self.enter().sound.create.pitch.get();
        match data {
            SoundInput::Memory(sound) if pitch != PitchSettings::default() => {
                let ratio = pitch_ratio(pitch.cents);
                let (sound, area) = change_pitch(&sound, area, ratio, pitch.stretch.into())?;
                Ok((sound.into(), area))
            }
            data => Ok((data, area)),
        }
    }
}
