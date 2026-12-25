//! 標本を追加しながら再生するプレイヤー。

use std::{fmt, sync::Arc};

use dxrust_core::{
    SamplePlayer,
    SoftSound,
    SoftSoundPlayerStock,
    SoundDataError,
    SoundFormat,
    SoundId,
};

use super::backend::Shared;
use crate::{
    CoreError,
    Dx,
    Error,
    app::Inner,
    handle::{Handle, HandleType, Resource},
};

/// 標本を追加しながら再生するプレイヤーのハンドルです。DxLibのソフトサウンドプレイヤーハンドルに当たります。
///
/// 計算で作った音を、少しずつ渡して鳴らすときに使います。[`Dx::make_soft_sound_player`]で作ります。
/// 複製(`clone`)した値は、同じプレイヤーを指します。
///
/// 最後の値を破棄すると、再生を止めて解放します。`DeleteSoftSoundPlayer`に当たる関数はありません。
#[doc(alias = "DeleteSoftSoundPlayer")]
#[derive(Clone)]
pub struct SoftSoundPlayer(Handle<PlayerResource>);

struct PlayerResource {
    id: SoundId,
    format: SoundFormat,
    shared: Arc<Shared>,
}

impl Resource for PlayerResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::SoftSoundPlayer);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let SoundFormat {
            samples_per_sec,
            channels,
            ..
        } = self.format;
        write!(f, "周波数 {samples_per_sec}Hz、チャンネル数 {channels}")
    }
}

impl Drop for PlayerResource {
    fn drop(&mut self) {
        // 標本は、ミキサーのロックを手放してから解放する。
        let removed = self.shared.mixer().remove_player(self.id);
        drop(removed);
    }
}

impl fmt::Debug for SoftSoundPlayer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SoftSoundPlayer").finish_non_exhaustive()
    }
}

impl SoftSoundPlayer {
    /// ミキサーに登録したプレイヤーと、出力機器が再生し終えたフレームの数を使って`f`を呼ぶ。
    fn with<R>(
        &self,
        inner: &Inner,
        f: impl FnOnce(&mut SamplePlayer, u64) -> R,
    ) -> Result<R, Error> {
        let resource = self.0.get(inner)?;
        let mut mixer = resource.shared.mixer();
        let played = resource.shared.played(&mixer);
        // ハンドルがある間は、必ず登録されている。
        let player = mixer
            .player_mut(resource.id)
            .ok_or(Error::HandleOwnerMismatch)?;
        Ok(f(player, played))
    }

    /// `bytes`の標本を追加する。長さは、標本の組の大きさの倍数でなければならない。
    fn add(&self, inner: &Inner, bytes: &[u8]) -> Result<(), Error> {
        let format = self.0.get(inner)?.format;
        // 変換は、ミキサーのロックを取る前に済ませる。
        let frames = SamplePlayer::to_stereo(format, bytes)?;
        Ok(self.with(inner, |player, _| player.add(frames))??)
    }
}

/// 標本を追加しながら再生する関数です。
impl Dx {
    /// 標本を追加しながら再生するプレイヤーを作ります。`MakeSoftSoundPlayerCustom`、
    /// `MakeSoftSoundPlayer2Ch16Bit44KHz`などに当たります。
    ///
    /// `MakeSoftSoundPlayer`のように、[`SoftSound`]と同じ形式にするときは、[`SoftSound::format`]の値を渡します。
    ///
    /// ```no_run
    /// use dxrust::{SampleFormat, SoundFormat};
    ///
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// // 440Hzの音を、ウィンドウが閉じられるまで鳴らす。
    /// let format = SoundFormat::new(44100, 1, SampleFormat::I16);
    /// let player = dx.make_soft_sound_player(format)?;
    /// dx.start_soft_sound_player(&player)?;
    /// let mut time = 0;
    /// while dx.process_message()? {
    ///     // 常に0.1秒分を用意しておく。
    ///     while dx.stock_data_length_soft_sound_player(&player)?.samples < 4410 {
    ///         let value = (time as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin();
    ///         dx.add_one_data_soft_sound_player(&player, &[(value * 8000.0) as i32])?;
    ///         time = (time + 1) % 44100;
    ///     }
    ///     dx.screen_flip()?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 形式を扱えないときは[`SoundDataError::UnsupportedFormat`]。
    /// - [`DxBuilder::not_sound`](crate::DxBuilder::not_sound)の設定のときは[`SoundError::Disabled`](crate::SoundError::Disabled)。
    /// - 音を出力するスレッドを作れないときは[`SoundError::CreateThread`](crate::SoundError::CreateThread)。
    #[doc(alias = "MakeSoftSoundPlayer")]
    pub fn make_soft_sound_player(&self, format: SoundFormat) -> Result<SoftSoundPlayer, Error> {
        let inner = self.enter();
        inner.sound.start()?;
        let shared = Arc::clone(&inner.sound.shared);
        let id = shared.mixer().add_player(format)?;
        let resource = PlayerResource { id, format, shared };
        Ok(SoftSoundPlayer(Handle::new(inner, resource)))
    }

    /// すべてのプレイヤーを止め、追加した標本を捨てます。`InitSoftSoundPlayer`に当たります。
    ///
    /// プレイヤーは、作った直後の状態に戻り、続けて使えます。[`SoftSoundPlayer`]を破棄したときに解放します。
    pub fn init_soft_sound_player(&self) {
        let removed = self.enter().sound.shared.mixer().reset_players();
        // 標本は、ミキサーのロックを手放してから解放する。
        drop(removed);
    }

    /// [`SoftSound`]の一部を、プレイヤーに追加します。`AddDataSoftSoundPlayer`に当たります。
    ///
    /// `position`から`sample_num`個の標本を複製します。
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作ったプレイヤーを渡したときは[`Error::HandleOwnerMismatch`]。
    /// - 形式が異なるときは[`SoundDataError::FormatMismatch`]。
    /// - 範囲が音の長さを超えるときは[`SoundDataError::PositionOutOfRange`]。
    /// - メモリが足りないときは[`SoundDataError::OutOfMemory`]。
    pub fn add_data_soft_sound_player(
        &self,
        player: &SoftSoundPlayer,
        soft_sound: &SoftSound,
        position: u64,
        sample_num: u64,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let format = player.0.get(inner)?.format;
        if !soft_sound.format().is_compatible(&format) {
            return Err(SoundDataError::FormatMismatch.into());
        }
        let end = position.saturating_add(sample_num);
        let total = soft_sound.sample_num();
        if end > total {
            let position = end;
            return Err(SoundDataError::PositionOutOfRange { position, total }.into());
        }
        // 音の長さを超えないので、`usize`に収まる。
        let block_align = format.block_align();
        let range = position as usize * block_align..end as usize * block_align;
        player.add(inner, &soft_sound.data_image()[range])
    }

    /// プレイヤーの形式で並べた標本のデータを追加します。`AddDirectDataSoftSoundPlayer`に当たります。
    ///
    /// 並べ方は[`SoftSound::data_image`]と同じです。
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作ったプレイヤーを渡したときは[`Error::HandleOwnerMismatch`]。
    /// - `sound_data`が標本の組の途中で終わるときは[`Error::Core`]。
    /// - メモリが足りないときは[`SoundDataError::OutOfMemory`]。
    pub fn add_direct_data_soft_sound_player(
        &self,
        player: &SoftSoundPlayer,
        sound_data: &[u8],
    ) -> Result<(), Error> {
        let inner = self.enter();
        let format = player.0.get(inner)?.format;
        if !sound_data.len().is_multiple_of(format.block_align()) {
            return Err(CoreError::invalid_argument(
                "sound_data",
                "標本の組の途中で終わらない長さにしてください",
            )
            .into());
        }
        player.add(inner, sound_data)
    }

    /// 標本を1組だけ追加します。`AddOneDataSoftSoundPlayer`に当たります。
    ///
    /// `samples`には、チャンネルの数だけ、左、右の順に値を渡します。値の単位は[`SoftSound::write_data`]と
    /// 同じで、表せる範囲に収めます。
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作ったプレイヤーを渡したときは[`Error::HandleOwnerMismatch`]。
    /// - `samples`の数が、チャンネルの数と異なるときは[`Error::Core`]。
    /// - メモリが足りないときは[`SoundDataError::OutOfMemory`]。
    pub fn add_one_data_soft_sound_player(
        &self,
        player: &SoftSoundPlayer,
        samples: &[i32],
    ) -> Result<(), Error> {
        let inner = self.enter();
        let format = player.0.get(inner)?.format;
        if samples.len() != usize::from(format.channels) {
            return Err(CoreError::invalid_argument(
                "samples",
                "チャンネルの数と同じ長さにしてください",
            )
            .into());
        }
        let mut frame = SoftSound::new(format, 1)?;
        for (channel, &value) in samples.iter().enumerate() {
            frame.write_data(0, channel, value)?;
        }
        player.add(inner, frame.data_image())
    }

    /// プレイヤーが扱う標本の形式を返します。`GetSoftSoundPlayerFormat`に当たります。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作ったプレイヤーを渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn soft_sound_player_format(&self, player: &SoftSoundPlayer) -> Result<SoundFormat, Error> {
        Ok(player.0.get(self.enter())?.format)
    }

    /// プレイヤーの再生を始めます。`StartSoftSoundPlayer`に当たります。
    ///
    /// 追加した標本がなくなると無音になり、追加すると続けて再生します。すでに始めているときは何もしません。
    ///
    /// # Errors
    ///
    /// - 別の[`Dx`]で作ったプレイヤーを渡したときは[`Error::HandleOwnerMismatch`]。
    /// - 音を出力できないときは[`SoundError::OutputUnavailable`](crate::SoundError::OutputUnavailable)。
    pub fn start_soft_sound_player(&self, player: &SoftSoundPlayer) -> Result<(), Error> {
        let inner = self.enter();
        player.0.get(inner)?;
        inner.sound.check_output()?;
        player.with(inner, |player, _| player.start())
    }

    /// プレイヤーの再生を始めているかを返します。`CheckStartSoftSoundPlayer`に当たります。
    ///
    /// 標本がなくなって無音の間も`true`です。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作ったプレイヤーを渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn check_start_soft_sound_player(&self, player: &SoftSoundPlayer) -> Result<bool, Error> {
        player.with(self.enter(), |player, _| player.is_playing())
    }

    /// プレイヤーの再生を止めます。`StopSoftSoundPlayer`に当たります。
    ///
    /// まだ再生していない標本は残り、再び始めると続きから再生します。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作ったプレイヤーを渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn stop_soft_sound_player(&self, player: &SoftSoundPlayer) -> Result<(), Error> {
        player.with(self.enter(), |player, _| player.stop())
    }

    /// プレイヤーを、作った直後の状態に戻します。`ResetSoftSoundPlayer`に当たります。
    ///
    /// 再生を止め、追加した標本を捨てます。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作ったプレイヤーを渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn reset_soft_sound_player(&self, player: &SoftSoundPlayer) -> Result<(), Error> {
        let removed = player.with(self.enter(), |player, _| player.reset())?;
        // 標本は、ミキサーのロックを手放してから解放する。
        drop(removed);
        Ok(())
    }

    /// 追加した標本のうち、まだ再生していない数を返します。`GetStockDataLengthSoftSoundPlayer`に当たります。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作ったプレイヤーを渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn stock_data_length_soft_sound_player(
        &self,
        player: &SoftSoundPlayer,
    ) -> Result<SoftSoundPlayerStock, Error> {
        player.with(self.enter(), |player, played| player.stock(played))
    }

    /// 追加した標本を、すべて再生し終えたかを返します。`CheckSoftSoundPlayerNoneData`に当たります。
    ///
    /// 標本を1つも追加していないときも`true`です。
    ///
    /// # Errors
    ///
    /// 別の[`Dx`]で作ったプレイヤーを渡したときは[`Error::HandleOwnerMismatch`]。
    pub fn check_soft_sound_player_none_data(
        &self,
        player: &SoftSoundPlayer,
    ) -> Result<bool, Error> {
        let stock = self.stock_data_length_soft_sound_player(player)?;
        Ok(stock == SoftSoundPlayerStock::default())
    }
}
