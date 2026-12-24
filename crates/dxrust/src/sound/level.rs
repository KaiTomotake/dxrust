//! 音量、パン、周波数。

use dxrust_core::{MIN_VOLUME, VolumeCurve, clamp_pan, clamp_volume};

use super::Sound;
use crate::{CoreError, Dx, Error};

fn check_frequency(frequency: u32) -> Result<(), Error> {
    if frequency == 0 {
        return Err(CoreError::invalid_argument("frequency", "1以上にしてください").into());
    }
    Ok(())
}

/// 音量の関数です。
///
/// 音量の表し方は2つあります。
///
/// - `set_…`は、100分の1デシベルを単位とし、0を無音、10000を元の音の大きさとします。
/// - `change_…`は、0を無音、255を元の音の大きさとします。
///
/// どちらも、元の音より大きい値で音を増幅できます。上限は、元の音より100デシベル大きい音です。
/// `next_play`が付く関数は、次の再生だけに使う音量を設定します。
///
/// どの関数も、別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]を返します。
/// チャンネルを指定する関数は、音にそのチャンネルがなければ
/// [`SoundDataError::ChannelNotFound`](crate::SoundDataError::ChannelNotFound)を返します。
impl Dx {
    /// 音量を100分の1デシベルで設定します。`SetVolumeSoundMem`に当たります。
    pub fn set_volume_sound_mem(&self, volume: u32, sound: &Sound) -> Result<(), Error> {
        self.set_volume(None, clamp_volume(volume), sound)
    }

    /// 音量を、255を元の音の大きさとして設定します。`ChangeVolumeSoundMem`に当たります。
    pub fn change_volume_sound_mem(&self, volume: u32, sound: &Sound) -> Result<(), Error> {
        self.set_volume(None, self.volume_curve().volume(volume), sound)
    }

    /// 音量を100分の1デシベルで返します。`GetVolumeSoundMem`に当たります。
    ///
    /// 最後に始めた再生の、最初のチャンネルの値です。
    pub fn volume_sound_mem(&self, sound: &Sound) -> Result<u32, Error> {
        self.channel_volume_sound_mem(0, sound)
    }

    /// 音量を、255を元の音の大きさとして返します。`GetVolumeSoundMem2`に当たります。
    ///
    /// 最後に始めた再生の、最初のチャンネルの値です。既定の計算では、1と2は100デシベル以上小さい音なので、無音の0になります。
    pub fn volume_sound_mem2(&self, sound: &Sound) -> Result<u32, Error> {
        self.channel_volume_sound_mem2(0, sound)
    }

    /// 1つのチャンネルの音量を100分の1デシベルで設定します。`SetChannelVolumeSoundMem`に当たります。
    pub fn set_channel_volume_sound_mem(
        &self,
        channel: usize,
        volume: u32,
        sound: &Sound,
    ) -> Result<(), Error> {
        self.set_volume(Some(channel), clamp_volume(volume), sound)
    }

    /// 1つのチャンネルの音量を、255を元の音の大きさとして設定します。`ChangeChannelVolumeSoundMem`に当たります。
    pub fn change_channel_volume_sound_mem(
        &self,
        channel: usize,
        volume: u32,
        sound: &Sound,
    ) -> Result<(), Error> {
        self.set_volume(Some(channel), self.volume_curve().volume(volume), sound)
    }

    /// 1つのチャンネルの音量を100分の1デシベルで返します。`GetChannelVolumeSoundMem`に当たります。
    pub fn channel_volume_sound_mem(&self, channel: usize, sound: &Sound) -> Result<u32, Error> {
        Ok((self.volume(channel, sound)? - MIN_VOLUME).unsigned_abs())
    }

    /// 1つのチャンネルの音量を、255を元の音の大きさとして返します。`GetChannelVolumeSoundMem2`に当たります。
    pub fn channel_volume_sound_mem2(&self, channel: usize, sound: &Sound) -> Result<u32, Error> {
        let volume = self.volume(channel, sound)?;
        Ok(self.volume_curve().volume_to_255(volume))
    }

    /// 次の再生の音量を100分の1デシベルで設定します。`SetNextPlayVolumeSoundMem`に当たります。
    pub fn set_next_play_volume_sound_mem(&self, volume: u32, sound: &Sound) -> Result<(), Error> {
        self.set_next_volume(None, clamp_volume(volume), sound)
    }

    /// 次の再生の音量を、255を元の音の大きさとして設定します。`ChangeNextPlayVolumeSoundMem`に当たります。
    pub fn change_next_play_volume_sound_mem(
        &self,
        volume: u32,
        sound: &Sound,
    ) -> Result<(), Error> {
        self.set_next_volume(None, self.volume_curve().volume(volume), sound)
    }

    /// 次の再生の1つのチャンネルの音量を、100分の1デシベルで設定します。
    /// `SetNextPlayChannelVolumeSoundMem`に当たります。
    pub fn set_next_play_channel_volume_sound_mem(
        &self,
        channel: usize,
        volume: u32,
        sound: &Sound,
    ) -> Result<(), Error> {
        self.set_next_volume(Some(channel), clamp_volume(volume), sound)
    }

    /// 次の再生の1つのチャンネルの音量を、255を元の音の大きさとして設定します。
    /// `ChangeNextPlayChannelVolumeSoundMem`に当たります。
    pub fn change_next_play_channel_volume_sound_mem(
        &self,
        channel: usize,
        volume: u32,
        sound: &Sound,
    ) -> Result<(), Error> {
        self.set_next_volume(Some(channel), self.volume_curve().volume(volume), sound)
    }

    fn set_volume(&self, channel: Option<usize>, volume: i32, sound: &Sound) -> Result<(), Error> {
        Ok(sound.with(self.enter(), |sound| sound.set_volume(channel, volume))??)
    }

    fn set_next_volume(
        &self,
        channel: Option<usize>,
        volume: i32,
        sound: &Sound,
    ) -> Result<(), Error> {
        Ok(sound.with(self.enter(), |sound| sound.set_next_volume(channel, volume))??)
    }

    fn volume(&self, channel: usize, sound: &Sound) -> Result<i32, Error> {
        Ok(sound.with(self.enter(), |sound| sound.volume(channel))??)
    }

    pub(crate) fn volume_curve(&self) -> VolumeCurve {
        self.enter().sound.volume_curve.get()
    }

    /// 0から255までの音量とパンの計算に、古い式を使うかを設定します。`SetUseOldVolumeCalcFlag`に当たります。
    ///
    /// 古い式では、値を下げたときの音の下がり方が小さくなります。既定値は`false`です。
    /// すでに設定した音量とパンは変わりません。
    pub fn set_use_old_volume_calc_flag(&self, old: bool) {
        self.enter().sound.volume_curve.set(if old {
            VolumeCurve::Old
        } else {
            VolumeCurve::Standard
        });
    }
}

/// パンの関数です。
///
/// 負の値は左、正の値は右に寄せます。範囲の外の値は、近いほうの端の値とします。
///
/// - `set_…`は、-10000から10000までで、反対側の音を下げる量を100分の1デシベルで表します。
/// - `change_…`は、-255から255までで表します。
///
/// どちらも、端の値では反対側の音が消えます。`next_play`が付く関数は、次の再生だけに使うパンを設定します。
///
/// どの関数も、別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// パンを100分の1デシベルで設定します。`SetPanSoundMem`に当たります。
    pub fn set_pan_sound_mem(&self, pan: i32, sound: &Sound) -> Result<(), Error> {
        sound.with(self.enter(), |sound| sound.set_pan(clamp_pan(pan)))
    }

    /// パンを-255から255までで設定します。`ChangePanSoundMem`に当たります。
    pub fn change_pan_sound_mem(&self, pan: i32, sound: &Sound) -> Result<(), Error> {
        self.set_pan_sound_mem(self.volume_curve().pan(pan), sound)
    }

    /// 最後に始めた再生のパンを、100分の1デシベルで返します。`GetPanSoundMem`に当たります。
    pub fn pan_sound_mem(&self, sound: &Sound) -> Result<i32, Error> {
        sound.with(self.enter(), |sound| sound.pan())
    }

    /// 次の再生のパンを100分の1デシベルで設定します。`SetNextPlayPanSoundMem`に当たります。
    pub fn set_next_play_pan_sound_mem(&self, pan: i32, sound: &Sound) -> Result<(), Error> {
        sound.with(self.enter(), |sound| sound.set_next_pan(clamp_pan(pan)))
    }

    /// 次の再生のパンを-255から255までで設定します。`ChangeNextPlayPanSoundMem`に当たります。
    pub fn change_next_play_pan_sound_mem(&self, pan: i32, sound: &Sound) -> Result<(), Error> {
        self.set_next_play_pan_sound_mem(self.volume_curve().pan(pan), sound)
    }
}

/// 再生する周波数の関数です。
///
/// 周波数は、1秒間に再生するサンプル数です。元の値より大きくすると、速く、高い音になります。
///
/// どの関数も、別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// 再生する周波数を設定します。`SetFrequencySoundMem`に当たります。
    ///
    /// 元の周波数に戻すときは[`Dx::reset_frequency_sound_mem`]を使います。
    ///
    /// # Errors
    ///
    /// `frequency`が0のときは[`Error::Core`]。
    pub fn set_frequency_sound_mem(&self, frequency: u32, sound: &Sound) -> Result<(), Error> {
        let inner = self.enter();
        check_frequency(frequency)?;
        sound.with(inner, |sound| sound.set_frequency(frequency))
    }

    /// 最後に始めた再生の周波数を返します。`GetFrequencySoundMem`に当たります。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn frequency_sound_mem(&self, sound: &Sound) -> Result<u32, Error> {
        sound.with(self.enter(), |sound| sound.frequency())
    }

    /// 再生する周波数を、元の周波数に戻します。`ResetFrequencySoundMem`に当たります。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn reset_frequency_sound_mem(&self, sound: &Sound) -> Result<(), Error> {
        sound.with(self.enter(), |sound| {
            sound.set_frequency(sound.samples_per_sec());
        })
    }

    /// 次の再生だけに使う周波数を設定します。`SetNextPlayFrequencySoundMem`に当たります。
    ///
    /// # Errors
    ///
    /// `frequency`が0のときは[`Error::Core`]。
    pub fn set_next_play_frequency_sound_mem(
        &self,
        frequency: u32,
        sound: &Sound,
    ) -> Result<(), Error> {
        let inner = self.enter();
        check_frequency(frequency)?;
        sound.with(inner, |sound| sound.set_next_frequency(frequency))
    }
}
