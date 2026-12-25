//! 標本を操作できる音の読み込みと保存。

use std::{fs::File, path::Path};

use dxrust_core::SoftSound;

use super::{Sound, load::check_buffer_num, prepare::SoundLoadSettings};
use crate::{Dx, Error, SoundError, error::OsError};

/// 標本を操作できる音[`SoftSound`]の関数です。
///
/// 空の音を作るときは[`SoftSound::new`]を使います。標本の読み書きと解析の関数は[`SoftSound`]にあります。
impl Dx {
    /// 音声ファイルを、標本を操作できる音として読み込みます。`LoadSoftSound`に当たります。
    ///
    /// 読める形式は[`Dx::load_sound_mem`]と同じです。ファイルに書かれたループ範囲は使いません。
    ///
    /// ```no_run
    /// use dxrust::PlayType;
    ///
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// // 音を半分の大きさにして再生する。
    /// let mut soft_sound = dx.load_soft_sound("voice.wav")?;
    /// for position in 0..soft_sound.sample_num() {
    ///     for channel in 0..soft_sound.format().channels.into() {
    ///         let value = soft_sound.read_data_f(position, channel)?;
    ///         soft_sound.write_data_f(position, channel, value * 0.5)?;
    ///     }
    /// }
    /// let sound = dx.load_sound_mem_from_soft_sound(&soft_sound, 1)?;
    /// dx.play_sound_mem(&sound, PlayType::Normal, true)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - ファイルを読めないときは[`FileError`](crate::FileError)。
    /// - 音のデータを扱えないときと、メモリが足りないときは[`SoundDataError`](crate::SoundDataError)。
    pub fn load_soft_sound(&self, path: impl AsRef<Path>) -> Result<SoftSound, Error> {
        (self.sound_load_settings()).read_soft_sound(self.file_read_fully_load(path)?)
    }

    /// メモリにある音声ファイルの内容から、標本を操作できる音を作ります。`LoadSoftSoundFromMemImage`に当たります。
    ///
    /// # Errors
    ///
    /// ファイルのエラーを除き、[`Dx::load_soft_sound`]と同じです。
    pub fn load_soft_sound_from_mem_image(&self, file_image: &[u8]) -> Result<SoftSound, Error> {
        self.enter();
        (self.sound_load_settings()).read_soft_sound(file_image.to_vec())
    }

    /// 音をWAVファイルに保存します。`SaveSoftSound`に当たります。
    ///
    /// 標本の形式は変えません。4ギガバイトを超えるときはRF64の形式にします。
    /// 同じ名前のファイルがあれば上書きします。
    ///
    /// # Errors
    ///
    /// ファイルを書き込めないときは[`SoundError::Save`]。途中まで書いたファイルが残ることがあります。
    pub fn save_soft_sound(
        &self,
        soft_sound: &SoftSound,
        path: impl AsRef<Path>,
    ) -> Result<(), Error> {
        self.enter();
        let path = path.as_ref();
        File::create(path)
            .and_then(|mut file| soft_sound.write_wav(&mut file))
            .map_err(|error| SoundError::Save {
                path: path.to_owned(),
                source: OsError::from_io("WAVファイルへの書き込み", &error),
            })?;
        Ok(())
    }

    /// 標本を操作できる音から、再生する音を作ります。`LoadSoundMemFromSoftSound`に当たります。
    ///
    /// 標本は複製するため、後で`soft_sound`を変えても、作った音は変わりません。
    /// `buffer_num`は、同時に重ねて再生できる数です。原典の既定値は3です。
    ///
    /// # Errors
    ///
    /// - メモリが足りないときは[`SoundDataError::OutOfMemory`](crate::SoundDataError::OutOfMemory)。
    /// - ほかは[`Dx::load_sound_mem_by_mem_image_base`]と同じです。
    pub fn load_sound_mem_from_soft_sound(
        &self,
        soft_sound: &SoftSound,
        buffer_num: usize,
    ) -> Result<Sound, Error> {
        self.enter();
        check_buffer_num(buffer_num)?;
        let settings = self.sound_load_settings();
        self.register_sound(settings.prepare(soft_sound.to_pcm()?.into(), buffer_num, None)?)
    }
}

impl SoundLoadSettings {
    /// メモリにある音声ファイルの内容から、標本を操作できる音を作る。
    pub(super) fn read_soft_sound(&self, file_image: Vec<u8>) -> Result<SoftSound, Error> {
        Ok(SoftSound::from_pcm(&self.read_sound(file_image)?)?)
    }
}
