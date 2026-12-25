//! 3D音響の残響の設定。

use dxrust_core::{MixerSound, ReverbBuffer, SoundReverbParam};

use super::Sound;
use crate::{Dx, Error};

/// 3D音響の残響の関数です。
///
/// 残響の設定は、3D音響で鳴らす音ごとに持ちます。読み込んだ直後は残響がありません。
/// 種類を選ぶときは[`ReverbPreset`](crate::ReverbPreset)、細かく決めるときは[`SoundReverbParam`]を渡します。
///
/// 残響に送る音の大きさは、[`Dx::set_3d_radius_sound_mem`]で決めた距離の4分の3までは離れるほど大きくなり、その先で小さくなります。
/// 鳴り終わった音や止めた音の残響は、自然に消えるまで続きます。
///
/// ```no_run
/// use dxrust::ReverbPreset;
///
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// dx.set_create_3d_sound_flag(true);
/// let step = dx.load_sound_mem("step.wav")?;
/// dx.set_3d_reverb_param_sound_mem(ReverbPreset::Cave, &step)?;
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// 音の残響を設定します。`Set3DReverbParamSoundMem`と`Set3DPresetReverbParamSoundMem`に当たります。
    ///
    /// 鳴っている残響にも、すぐに適用します。
    ///
    /// # Errors
    ///
    /// - `param`の値が、[`SoundReverbParam`]の説明にある範囲にないときは[`Error::Core`]。
    /// - 3D音響で鳴らさない音では[`SoundDataError::Not3dSound`](crate::SoundDataError::Not3dSound)。
    /// - 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn set_3d_reverb_param_sound_mem(
        &self,
        param: impl Into<SoundReverbParam>,
        sound: &Sound,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let param = param.into();
        param.validate()?;
        // 大きなメモリは、ミキサーのロックを持たずに確保し、解放する。
        let samples_per_sec = inner.sound.shared.samples_per_sec();
        let buffer = sound
            .with(inner, |sound| sound.needs_reverb_buffer(&param))?
            .then(|| ReverbBuffer::new(samples_per_sec));
        let unused = sound.with(inner, |sound| sound.set_reverb(param, buffer))??;
        drop(unused);
        Ok(())
    }

    /// 読み込んでいる、3D音響で鳴らすすべての音の残響を設定します。
    /// `Set3DReverbParamSoundMemAll`と`Set3DPresetReverbParamSoundMemAll`に当たります。
    ///
    /// `play_sound_only`を`true`にすると、再生中の音だけに設定します。ほかの音と、この後に読み込む音には影響しません。
    ///
    /// # Errors
    ///
    /// `param`の値が、[`SoundReverbParam`]の説明にある範囲にないときは[`Error::Core`]。どの音の設定も変えません。
    pub fn set_3d_reverb_param_sound_mem_all(
        &self,
        param: impl Into<SoundReverbParam>,
        play_sound_only: bool,
    ) -> Result<(), Error> {
        let shared = &self.enter().sound.shared;
        let param = param.into();
        param.validate()?;
        let is_target =
            |sound: &&mut MixerSound| sound.is_3d() && (!play_sound_only || sound.is_playing());
        let needed = (shared.mixer().sounds_mut())
            .filter(is_target)
            .filter(|sound| sound.needs_reverb_buffer(&param))
            .count();
        // この間に対象の音が増えることはないが、鳴り終わって減ることはある。
        let mut buffers: Vec<_> = (0..needed)
            .map(|_| ReverbBuffer::new(shared.samples_per_sec()))
            .collect();
        for sound in shared.mixer().sounds_mut().filter(is_target) {
            let buffer = if sound.needs_reverb_buffer(&param) {
                buffers.pop()
            } else {
                None
            };
            sound.set_reverb(param, buffer)?;
        }
        Ok(())
    }

    /// 音の残響の設定を返します。`Get3DReverbParamSoundMem`に当たります。
    ///
    /// 種類から設定したときも、その種類の値を返します。`Get3DPresetReverbParamSoundMem`のように種類ごとの値だけを調べるときは、
    /// `SoundReverbParam::from(ReverbPreset::Cave)`のように変換します。
    ///
    /// # Errors
    ///
    /// - 3D音響で鳴らさない音では[`SoundDataError::Not3dSound`](crate::SoundDataError::Not3dSound)。
    /// - 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn get_3d_reverb_param_sound_mem(&self, sound: &Sound) -> Result<SoundReverbParam, Error> {
        Ok(sound.with(self.enter(), |sound| sound.reverb_param())??)
    }
}
