//! 再生と停止。

use std::{path::Path, time::Duration};

use dxrust_core::{PlanChange, PlayType};

use super::Sound;
use crate::{Dx, Error};

/// 音の再生の関数です。
impl Dx {
    /// 音を再生します。`PlaySoundMem`に当たります。
    ///
    /// すでに再生中の音は、読み込むときに指定した数まで重ねて再生します。使い切ると、最も古い再生を止めて
    /// 使います。ループ範囲を設定した音は、重ねずに、前の再生を止めます。
    ///
    /// `top_position_flag`を`false`にすると、直前の再生の位置の続きから始めます。終わりまで再生していれば、
    /// 先頭から始めます。次に使う分がまだ再生中なら、何もしません。
    ///
    /// ループ範囲の戻る位置を設定した音は、`play_type`にかかわらず、止めるまで繰り返します。
    ///
    /// [`PlayType::Normal`]では、[`Dx::process_message`]を呼びながら、終わるまで待ちます。
    /// 待つ間に`process_message`が`false`を返したときは、再生を続けたまま戻ります。
    ///
    /// # Errors
    ///
    /// - [`Dx::set_enable_sound_capture_flag`]の設定の間に[`PlayType::Normal`]を渡したときは
    ///   [`SoundError::Capturing`](crate::SoundError::Capturing)。
    /// - 音を出力できないときは[`SoundError::OutputUnavailable`](crate::SoundError::OutputUnavailable)。
    ///   [`PlayType::Normal`]では、待つ間に出力できなくなったときも返します。
    /// - 再生しながら読む音([`SoundDataType`](crate::SoundDataType)を参照)で、始めの標本を読めないときは、その原因の
    ///   [`SoundDataError`](crate::SoundDataError)。再生は始めません。[`PlayType::Normal`]では、待つ間に読めなくなったときも返します。
    /// - 待つ間に`process_message`が失敗したときは、その原因。
    pub fn play_sound_mem(
        &self,
        sound: &Sound,
        play_type: PlayType,
        top_position_flag: bool,
    ) -> Result<(), Error> {
        let inner = self.enter();
        sound.0.get(inner)?;
        if play_type == PlayType::Normal {
            inner.sound.check_waitable()?;
        }
        inner.sound.check_output()?;
        let looping = play_type == PlayType::Loop;
        let prepared = sound.prepare(
            inner,
            PlanChange::Play {
                looping,
                top_position: top_position_flag,
            },
        )?;
        sound.with_mixer(inner, |mixer, id| {
            mixer.play(id, looping, top_position_flag);
            // 混ぜる処理が割り込まないように、ミキサーのロックを持ったまま、前の再生のものだけを捨てる。
            if let Some(prepared) = &prepared {
                prepared.discard_error();
            }
        })?;
        drop(prepared);
        if play_type == PlayType::Normal {
            while self.check_sound_mem(sound)? {
                self.enter().sound.shared.check_output()?;
                if !self.process_message()? {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(())
    }

    /// 音の再生を止めます。`StopSoundMem`に当たります。
    ///
    /// `is_next_loop_end`を`true`にすると、すぐには止めず、今の周回をループの終わりまで再生してから止めます。
    /// [`StreamSound`](crate::StreamSound)で後に音を加えていれば、残りの繰り返しを飛ばし、後の音を1回ずつ再生してから止めます。
    ///
    /// 3D音響の音の残響は、自然に消えるまで続きます。残響もすぐに消すときは、[`Dx::init_sound_mem`]を使います。
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    /// - `is_next_loop_end`が`true`で、続きの標本を読めないときは、その原因の
    ///   [`SoundDataError`](crate::SoundDataError)。繰り返しを続けます。
    pub fn stop_sound_mem(&self, sound: &Sound, is_next_loop_end: bool) -> Result<(), Error> {
        let inner = self.enter();
        let _prepared = if is_next_loop_end {
            sound.prepare(inner, PlanChange::StopAtLoopEnd)?
        } else {
            None
        };
        sound.with_mixer(inner, |mixer, id| mixer.stop(id, is_next_loop_end))
    }

    /// 音が再生中かを返します。`CheckSoundMem`に当たります。
    ///
    /// ウィンドウが非アクティブで一時的に止まっている音も、再生中とします。
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    /// - 再生しながら読む音([`SoundDataType`](crate::SoundDataType)を参照)で、標本を読めなかったときは、その原因の
    ///   [`SoundDataError`](crate::SoundDataError)。読めなかった部分は無音になり、再生は続きます。原因は、その部分が
    ///   無音になった後に1回だけ返します。読めない部分が長く続くときは、繰り返し返すことがあります。返す前に
    ///   [`Dx::play_sound_mem`]で再生を始め直すと、捨てます。
    pub fn check_sound_mem(&self, sound: &Sound) -> Result<bool, Error> {
        let inner = self.enter();
        sound.check_stream(inner)?;
        sound.with_mixer(inner, |mixer, id| {
            mixer.is_audible(id, inner.sound.shared.played(mixer))
        })
    }

    /// 再生が終わるまで、音を破棄しないようにします。`SetPlayFinishDeleteSoundMem`に当たります。
    ///
    /// 通常は、最後の[`Sound`]を破棄すると再生を止めます。`true`にすると、再生中に破棄しても、
    /// 終わるまで再生を続けてから解放します。繰り返す音は、[`Dx::init_sound_mem`]を呼ぶか、
    /// [`Dx`]を終了するまで鳴り続けます。
    ///
    /// ```no_run
    /// use dxrust::PlayType;
    ///
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let voice = dx.load_sound_mem("voice.wav")?;
    /// dx.set_play_finish_delete_sound_mem(true, &voice)?;
    /// dx.play_sound_mem(&voice, PlayType::Back, true)?;
    /// // ここで`voice`を破棄しても、最後まで鳴る。
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作った音を渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn set_play_finish_delete_sound_mem(
        &self,
        delete_flag: bool,
        sound: &Sound,
    ) -> Result<(), Error> {
        sound.with(self.enter(), |sound| {
            sound.set_delete_on_finish(delete_flag)
        })
    }

    /// すべての音の再生と残響を止めます。`InitSoundMem`に当たります。
    ///
    /// [`Dx::play_sound_file`]で再生した音は解放します。ほかの音は、[`Sound`]を破棄したときに解放します。
    pub fn init_sound_mem(&self) {
        self.enter().sound.stop_all();
    }
}

/// 1つだけの音を、ハンドルなしで再生する関数です。
impl Dx {
    /// 音声ファイルを読み込んで再生します。`PlaySoundFile`、`PlaySound`、`PlaySoundDX`に当たります。
    ///
    /// 前にこの関数で再生した音は、止めて解放します。ほかの音には影響しません。
    ///
    /// # Errors
    ///
    /// [`Dx::load_sound_mem`]と[`Dx::play_sound_mem`]のエラー。
    pub fn play_sound_file(
        &self,
        path: impl AsRef<Path>,
        play_type: PlayType,
    ) -> Result<(), Error> {
        self.enter().sound.file_sound.take();
        let sound = self.load_sound_mem_base(path, 1)?;
        self.enter().sound.file_sound.replace(Some(sound.clone()));
        self.play_sound_mem(&sound, play_type, true)
    }

    /// [`Dx::play_sound_file`]の音が再生中かを返します。`CheckSoundFile`と`CheckSound`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::check_sound_mem`]と同じです。
    pub fn check_sound_file(&self) -> Result<bool, Error> {
        match self.file_sound() {
            Some(sound) => self.check_sound_mem(&sound),
            None => Ok(false),
        }
    }

    /// [`Dx::play_sound_file`]の音を止めます。`StopSoundFile`と`StopSound`に当たります。
    ///
    /// 再生した音がなければ、何もしません。
    ///
    /// # Errors
    ///
    /// [`Dx::stop_sound_mem`]と同じです。
    pub fn stop_sound_file(&self) -> Result<(), Error> {
        match self.file_sound() {
            Some(sound) => self.stop_sound_mem(&sound, false),
            None => Ok(()),
        }
    }

    /// [`Dx::play_sound_file`]の音の音量を設定します。`SetVolumeSoundFile`と`SetVolumeSound`に当たります。
    ///
    /// 値の意味は[`Dx::set_volume_sound_mem`]と同じです。再生した音がなければ、何もしません。
    ///
    /// # Errors
    ///
    /// [`Dx::set_volume_sound_mem`]と同じです。
    pub fn set_volume_sound_file(&self, volume: u32) -> Result<(), Error> {
        match self.file_sound() {
            Some(sound) => self.set_volume_sound_mem(volume, &sound),
            None => Ok(()),
        }
    }

    fn file_sound(&self) -> Option<Sound> {
        self.enter().sound.file_sound.borrow().clone()
    }
}
