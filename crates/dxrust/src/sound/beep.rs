//! ビープ音。

use crate::{Dx, Error};

/// ビープ音の関数です。
///
/// ほかの音に重ねて、同じ高さの音を鳴らし続けます。音量は変えられません。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// dx.set_beep_frequency(1000)?;
/// dx.play_beep()?;
/// dx.wait_timer(200)?;
/// dx.stop_beep();
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// ビープ音の周波数(Hz)を設定します。`SetBeepFrequency`に当たります。
    ///
    /// 既定値は1500です。鳴っている間に変えると、続けて新しい高さで鳴ります。
    ///
    /// # Errors
    ///
    /// 1から22050までにないときは[`Error::Core`]。
    pub fn set_beep_frequency(&self, frequency: u32) -> Result<(), Error> {
        let sound = &self.enter().sound;
        Ok(sound.shared.mixer().set_beep_frequency(frequency)?)
    }

    /// ビープ音を鳴らし始めます。`PlayBeep`に当たります。
    ///
    /// [`Dx::stop_beep`]を呼ぶまで鳴り続けます。すでに鳴っていれば何もしません。
    ///
    /// # Errors
    ///
    /// - [`DxBuilder::not_sound`](crate::DxBuilder::not_sound)の設定のときは[`SoundError::Disabled`](crate::SoundError::Disabled)。
    /// - 音を出力するスレッドを作れないときは[`SoundError::CreateThread`](crate::SoundError::CreateThread)。
    /// - 音を出力できないときは[`SoundError::OutputUnavailable`](crate::SoundError::OutputUnavailable)。
    pub fn play_beep(&self) -> Result<(), Error> {
        let sound = &self.enter().sound;
        sound.check_output()?;
        sound.shared.mixer().set_beep_playing(true);
        Ok(())
    }

    /// ビープ音を止めます。`StopBeep`に当たります。鳴っていなければ何もしません。
    pub fn stop_beep(&self) {
        self.enter().sound.shared.mixer().set_beep_playing(false);
    }
}
