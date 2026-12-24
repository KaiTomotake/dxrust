//! 再生位置、長さ、ループ範囲。

use std::ops::Range;

#[cfg(doc)]
use dxrust_core::SoundDataError;
use dxrust_core::{LoopArea, MixerSound, PlanChange, SoundCurrentTimeType};

use super::Sound;
use crate::{Dx, Error};

/// 音の再生位置と長さの関数です。
///
/// 1サンプルは、同時に鳴る標本の1組です。ステレオの音では、左右の標本を合わせて1サンプルと数えます。
/// 再生位置は、最後に始めた再生のものです。止めた音では止めた位置、終わりまで再生した音では、再生を終えた
/// 位置を返します。時間の1ミリ秒未満は切り捨てます。
///
/// どの関数も、別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// 再生位置をサンプル数で設定します。`SetCurrentPositionSoundMem`に当たります。
    ///
    /// 再生中なら、続けて新しい位置から再生します。止まっていれば、[`Dx::play_sound_mem`]の
    /// `top_position_flag`を`false`にして、この位置から再生できます。ループ範囲の終わり以降の位置では、
    /// 範囲の終わりに達したときと同じように、すぐに戻る位置へ移るか、再生を終えます。
    ///
    /// # Errors
    ///
    /// - 音の長さ以上の位置を指定したときは[`SoundDataError::PositionOutOfRange`]。
    /// - 再生しながら読む音([`SoundDataType`](crate::SoundDataType)を参照)で、新しい位置の標本を読めないときは、
    ///   その原因の[`SoundDataError`]。位置は変えません。
    pub fn set_current_position_sound_mem(
        &self,
        sample_position: u64,
        sound: &Sound,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let _prepared = sound.prepare(inner, PlanChange::Position(sample_position))?;
        let result =
            sound.with_mixer(inner, |mixer, id| mixer.set_position(id, sample_position))?;
        Ok(result?)
    }

    /// 再生位置をサンプル数で返します。`GetCurrentPositionSoundMem`に当たります。
    ///
    /// 位置の数え方は[`Dx::set_sound_current_time_type`]で選びます。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn current_position_sound_mem(&self, sound: &Sound) -> Result<u64, Error> {
        let inner = self.enter();
        let kind = inner.sound.current_time_type.get();
        sound.with_mixer(inner, |mixer, id| {
            mixer.position(id, kind, inner.sound.shared.played(mixer))
        })
    }

    /// 再生位置をバイト数で設定します。`SetSoundCurrentPosition`に当たります。
    ///
    /// 音のデータの先頭からのバイト数です。1サンプルに満たない端数は切り捨てます。
    ///
    /// # Errors
    ///
    /// [`Dx::set_current_position_sound_mem`]と同じです。
    pub fn set_sound_current_position(&self, byte: u64, sound: &Sound) -> Result<(), Error> {
        let block_align = self.block_align(sound)?;
        self.set_current_position_sound_mem(byte / block_align, sound)
    }

    /// 再生位置をバイト数で返します。`GetSoundCurrentPosition`に当たります。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn sound_current_position(&self, sound: &Sound) -> Result<u64, Error> {
        Ok(self.current_position_sound_mem(sound)? * self.block_align(sound)?)
    }

    fn block_align(&self, sound: &Sound) -> Result<u64, Error> {
        Ok(sound.0.get(self.enter())?.format.block_align() as u64)
    }

    /// 再生位置をミリ秒で設定します。`SetSoundCurrentTime`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_current_position_sound_mem`]と同じです。
    pub fn set_sound_current_time(&self, time: u64, sound: &Sound) -> Result<(), Error> {
        let position = sound.with(self.enter(), |sound| sound.time_to_samples(time))?;
        self.set_current_position_sound_mem(position, sound)
    }

    /// 再生位置をミリ秒で返します。`GetSoundCurrentTime`に当たります。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn sound_current_time(&self, sound: &Sound) -> Result<u64, Error> {
        let position = self.current_position_sound_mem(sound)?;
        sound.with(self.enter(), |sound| sound.samples_to_time(position))
    }

    /// 音の長さをサンプル数で返します。`GetSoundTotalSample`に当たります。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn sound_total_sample(&self, sound: &Sound) -> Result<u64, Error> {
        sound.with(self.enter(), |sound| sound.total_samples())
    }

    /// 音の長さをミリ秒で返します。`GetSoundTotalTime`に当たります。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn sound_total_time(&self, sound: &Sound) -> Result<u64, Error> {
        sound.with(self.enter(), |sound| {
            sound.samples_to_time(sound.total_samples())
        })
    }

    /// 取得する再生位置の数え方を設定します。`SetSoundCurrentTimeType`に当たります。
    ///
    /// すべての音に影響します。既定値は[`SoundCurrentTimeType::LowLevel`]です。
    pub fn set_sound_current_time_type(&self, time_type: SoundCurrentTimeType) {
        self.enter().sound.current_time_type.set(time_type);
    }

    /// 取得する再生位置の数え方を返します。`GetSoundCurrentTimeType`に当たります。
    pub fn sound_current_time_type(&self) -> SoundCurrentTimeType {
        self.enter().sound.current_time_type.get()
    }
}

/// 音のループ範囲の関数です。
///
/// ループ範囲は、戻る位置と、ループが始まる位置(範囲の終わり)の2つで決まります。
///
/// - 戻る位置を設定した音は、[`PlayType`](crate::PlayType)にかかわらず、範囲の終わりに達するたびに、
///   戻る位置から再生します。
/// - 範囲の終わりだけを設定した音は、そこを音の終わりとして再生します。
///
/// 設定は、再生中の音にもすぐに適用します。すでに範囲の終わりを過ぎていれば、すぐに戻る位置へ移るか、再生を
/// 終えます。範囲を設定した音は、重ねて再生できなくなります。すでに重ねて再生しているときは、最後に始めた
/// 再生のほかを止めます。
///
/// どの関数も、別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]を返します。
/// 設定する関数は、位置が音の長さを超えるときに[`SoundDataError::PositionOutOfRange`]、範囲の始まりが終わりより
/// 前にないときに[`SoundDataError::EmptyLoopArea`]を返し、前の設定を変えません。再生しながら読む音
/// ([`SoundDataType`](crate::SoundDataType)を参照)で、続きの標本を読めないときも、同じようにエラーを返します。
impl Dx {
    /// ループして戻る位置をミリ秒で設定します。`SetLoopPosSoundMem`と`SetLoopTimePosSoundMem`に当たります。
    ///
    /// `None`にすると、設定をやめます。
    pub fn set_loop_time_pos_sound_mem(
        &self,
        loop_time: Option<u64>,
        sound: &Sound,
    ) -> Result<(), Error> {
        self.change_loop_area(sound, |sound, area| {
            area.start = loop_time.map(|time| sound.time_to_samples(time));
        })
    }

    /// ループして戻る位置をサンプル数で設定します。`SetLoopSamplePosSoundMem`に当たります。
    ///
    /// `None`にすると、設定をやめます。
    pub fn set_loop_sample_pos_sound_mem(
        &self,
        loop_sample_position: Option<u64>,
        sound: &Sound,
    ) -> Result<(), Error> {
        self.change_loop_area(sound, |_, area| area.start = loop_sample_position)
    }

    /// ループが始まる位置(範囲の終わり)をミリ秒で設定します。`SetLoopStartTimePosSoundMem`に当たります。
    ///
    /// `None`にすると、音の終わりとします。
    pub fn set_loop_start_time_pos_sound_mem(
        &self,
        loop_start_time: Option<u64>,
        sound: &Sound,
    ) -> Result<(), Error> {
        self.change_loop_area(sound, |sound, area| {
            area.end = loop_start_time.map(|time| sound.time_to_samples(time));
        })
    }

    /// ループが始まる位置(範囲の終わり)をサンプル数で設定します。`SetLoopStartSamplePosSoundMem`に当たります。
    ///
    /// `None`にすると、音の終わりとします。
    pub fn set_loop_start_sample_pos_sound_mem(
        &self,
        loop_start_sample_position: Option<u64>,
        sound: &Sound,
    ) -> Result<(), Error> {
        self.change_loop_area(sound, |_, area| area.end = loop_start_sample_position)
    }

    /// ループ範囲をミリ秒で設定します。`SetLoopAreaTimePosSoundMem`に当たります。
    ///
    /// `None`にすると、始まりと終わりの両方の設定をやめます。
    pub fn set_loop_area_time_pos_sound_mem(
        &self,
        area: Option<Range<u64>>,
        sound: &Sound,
    ) -> Result<(), Error> {
        self.change_loop_area(sound, |sound, current| {
            *current = area.map_or_else(LoopArea::default, |area| {
                (sound.time_to_samples(area.start)..sound.time_to_samples(area.end)).into()
            });
        })
    }

    /// ループ範囲をミリ秒で返します。`GetLoopAreaTimePosSoundMem`に当たります。
    pub fn loop_area_time_pos_sound_mem(&self, sound: &Sound) -> Result<LoopArea, Error> {
        sound.with(self.enter(), |sound| {
            let area = sound.loop_area();
            LoopArea {
                start: area.start.map(|position| sound.samples_to_time(position)),
                end: area.end.map(|position| sound.samples_to_time(position)),
            }
        })
    }

    /// ループ範囲をサンプル数で設定します。`SetLoopAreaSamplePosSoundMem`に当たります。
    ///
    /// `None`にすると、始まりと終わりの両方の設定をやめます。
    pub fn set_loop_area_sample_pos_sound_mem(
        &self,
        area: Option<Range<u64>>,
        sound: &Sound,
    ) -> Result<(), Error> {
        self.change_loop_area(sound, |_, current| {
            *current = area.map_or_else(LoopArea::default, LoopArea::from);
        })
    }

    /// ループ範囲をサンプル数で返します。`GetLoopAreaSamplePosSoundMem`に当たります。
    pub fn loop_area_sample_pos_sound_mem(&self, sound: &Sound) -> Result<LoopArea, Error> {
        sound.with(self.enter(), |sound| sound.loop_area())
    }

    /// 今のループ範囲を`change`で変えて、設定する。
    fn change_loop_area(
        &self,
        sound: &Sound,
        change: impl FnOnce(&MixerSound, &mut LoopArea),
    ) -> Result<(), Error> {
        let inner = self.enter();
        let area = sound.with(inner, |sound| {
            let mut area = sound.loop_area();
            change(sound, &mut area);
            area
        })?;
        let _prepared = sound.prepare(inner, PlanChange::LoopArea(area))?;
        Ok(sound.with_mixer(inner, |mixer, id| mixer.set_loop_area(id, area))??)
    }
}
