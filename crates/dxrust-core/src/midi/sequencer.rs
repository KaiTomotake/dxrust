//! 経過した時間に合わせて、音源に送るメッセージを決める処理。

use std::{sync::Arc, time::Duration};

use super::{MidiSong, song::Message};
use crate::MIN_VOLUME;

/// 音源を初めの状態に戻すメッセージ(GMシステムオン)。
const GM_SYSTEM_ON: [u8; 6] = [0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7];

/// 音源を初めの状態に戻した後の、チャンネルの音量。
const DEFAULT_CHANNEL_VOLUME: u8 = 100;

const CONTROL_CHANGE: u8 = 0xB0;
const CHANNEL_VOLUME: u8 = 7;
const CHANNEL_VOLUME_LSB: u8 = 39;
const REVERB_SEND: u8 = 91;

/// 曲を演奏します。
///
/// 時計を持たず、[`Self::advance`]で渡された時間だけ進みます。
#[derive(Debug)]
pub struct MidiSequencer {
    song: Arc<MidiSong>,
    looping: bool,
    reverb: bool,
    /// 100分の1デシベルの音量。
    volume: i32,
    /// 曲が設定した、チャンネルごとの音量。
    channel_volumes: [u8; 16],
    /// 次に送る`song.events`の番号。
    next: usize,
    /// 曲の中の位置(ナノ秒)。
    position: u64,
    started: bool,
    finished: bool,
}

impl MidiSequencer {
    /// 曲の先頭から演奏する値を作ります。
    ///
    /// `volume`は、100分の1デシベルを単位とし、0が元の音量です。`reverb`を`false`にすると、残響を付けません。
    pub fn new(song: Arc<MidiSong>, looping: bool, reverb: bool, volume: i32) -> Self {
        Self {
            song,
            looping,
            reverb,
            volume,
            channel_volumes: [DEFAULT_CHANNEL_VOLUME; 16],
            next: 0,
            position: 0,
            started: false,
            finished: false,
        }
    }

    /// 演奏を`elapsed`だけ進め、その間のメッセージを順に`send`に渡します。
    ///
    /// 最初の呼び出しと、先頭に戻るときには、音源を初めの状態に戻すメッセージも渡します。
    /// 1回に1周を超えて進めると、途中の周回を飛ばします。
    ///
    /// # Errors
    ///
    /// `send`のエラーをそのまま返します。その後は、演奏を続けられません。
    pub fn advance<E>(
        &mut self,
        elapsed: Duration,
        mut send: impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        if self.finished {
            return Ok(());
        }
        if !self.started {
            self.started = true;
            self.restart(&mut send)?;
        }
        let elapsed = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        self.position = self.position.saturating_add(elapsed);
        self.send_due(&mut send)?;
        let length = self.song.length;
        if self.position < length {
            return Ok(());
        }
        if self.looping && length > 0 {
            self.position %= length;
            self.restart(&mut send)?;
            self.send_due(&mut send)
        } else {
            self.position = length;
            self.finished = true;
            Ok(())
        }
    }

    /// 音量を変えます。
    ///
    /// # Errors
    ///
    /// `send`のエラーをそのまま返します。
    pub fn set_volume<E>(
        &mut self,
        volume: i32,
        mut send: impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        if self.volume == volume {
            return Ok(());
        }
        self.volume = volume;
        // 始める前は、始めるときに送る。
        if self.started {
            self.send_volumes(&mut send)?;
        }
        Ok(())
    }

    /// 今の音量を返します。
    pub fn volume(&self) -> i32 {
        self.volume
    }

    /// 曲の中の位置を返します。
    pub fn position(&self) -> Duration {
        Duration::from_nanos(self.position)
    }

    /// 終わりまで演奏したかを返します。
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// 次のメッセージか、曲の終わりまでの時間を返します。
    pub fn next_event_in(&self) -> Duration {
        let next = self.song.events.get(self.next);
        let time = next.map_or(self.song.length, |event| event.time);
        Duration::from_nanos(time.saturating_sub(self.position))
    }

    /// 音源と、送る位置を、曲の始めの状態にする。
    fn restart<E>(&mut self, send: &mut impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        self.next = 0;
        send(&GM_SYSTEM_ON)?;
        self.after_reset(send)
    }

    /// 音源が初めの状態に戻った後に、音量と残響の設定を反映し直す。
    fn after_reset<E>(&mut self, send: &mut impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        self.channel_volumes = [DEFAULT_CHANNEL_VOLUME; 16];
        if self.volume != 0 {
            self.send_volumes(send)?;
        }
        if !self.reverb {
            for channel in 0..16 {
                send(&[CONTROL_CHANGE | channel, REVERB_SEND, 0])?;
            }
        }
        Ok(())
    }

    fn send_volumes<E>(&self, send: &mut impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        for (channel, &value) in (0..).zip(&self.channel_volumes) {
            let value = scale_volume(value, self.volume);
            send(&[CONTROL_CHANGE | channel, CHANNEL_VOLUME, value])?;
        }
        Ok(())
    }

    /// 今の位置までのメッセージを送る。
    fn send_due<E>(&mut self, send: &mut impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        let song = Arc::clone(&self.song);
        while let Some(event) = song.events.get(self.next)
            && event.time <= self.position
        {
            self.next += 1;
            match &event.message {
                Message::Channel([status, CHANNEL_VOLUME, value], _)
                    if status & 0xF0 == CONTROL_CHANGE =>
                {
                    self.channel_volumes[usize::from(status & 0xF)] = *value;
                    send(&[*status, CHANNEL_VOLUME, scale_volume(*value, self.volume)])?;
                }
                // 音量の下位の桁。音量を変えたときに合わなくなるので、上位の桁だけを使う。
                Message::Channel([status, CHANNEL_VOLUME_LSB, _], _)
                    if status & 0xF0 == CONTROL_CHANGE => {}
                Message::Channel([status, REVERB_SEND, _], _)
                    if status & 0xF0 == CONTROL_CHANGE && !self.reverb => {}
                message => {
                    send(message.bytes())?;
                    if is_reset(message.bytes()) {
                        self.after_reset(send)?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// チャンネルの音量に、全体の音量を掛ける。
///
/// GMの推奨では、チャンネルの音量`v`は、`40 * log10(v / 127)`デシベルを表す。
fn scale_volume(value: u8, volume: i32) -> u8 {
    if volume <= MIN_VOLUME {
        return 0;
    }
    let scaled = f64::from(value) * 10_f64.powf(f64::from(volume) / 4000.0);
    scaled.round().min(127.0) as u8
}

/// すべてのチャンネルを初めの状態に戻す、システムエクスクルーシブメッセージか。
fn is_reset(message: &[u8]) -> bool {
    matches!(
        message,
        // GMシステムオン、GM2システムオン
        [0xF0, 0x7E, _, 0x09, 0x01 | 0x03, 0xF7]
            // GSリセット
            | [0xF0, 0x41, _, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41, 0xF7]
            // XGシステムオン
            | [0xF0, 0x43, 0x10..=0x1F, 0x4C, 0x00, 0x00, 0x7E, 0x00, 0xF7]
    )
}

#[cfg(test)]
mod tests;
