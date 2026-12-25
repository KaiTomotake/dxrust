//! OSのコーデックで、音声ファイルを開く処理。

use std::{
    mem::ManuallyDrop,
    thread::{self, ThreadId},
};

use dxrust_core::{
    FileRead,
    LoopArea,
    PacketDecoder,
    PacketSound,
    PcmSound,
    SoundDataError,
    WavInfo,
    read_packets,
};

use super::{
    ReadSoundFunction,
    acm::{AcmCodec, AcmSound, Layout},
    media_foundation::MediaFoundationSound,
};

/// OSのコーデックで開いた音声ファイル。
pub(super) struct CodecFile {
    decoder: Box<dyn PacketDecoder>,
    /// ファイルに書かれたループ範囲。
    loop_area: Option<LoopArea>,
}

impl CodecFile {
    /// ACM、Media Foundationの順に試す。
    ///
    /// `unsupported`は、WAVファイルの標本の形式をdxrustが扱えないときの、そのエラー。
    /// OSも扱えなければ、これを返す。
    pub(super) fn open(
        mut file: FileRead,
        disabled: &[ReadSoundFunction],
        unsupported: Option<SoundDataError>,
    ) -> Result<Self, SoundDataError> {
        let uses_acm = !disabled.contains(&ReadSoundFunction::Acm);
        let uses_media_foundation = !disabled.contains(&ReadSoundFunction::MediaFoundation);
        let mut last_error = SoundDataError::UnknownFileFormat;
        if !uses_acm && !uses_media_foundation {
            return Err(unsupported.unwrap_or(last_error));
        }
        let info = match WavInfo::read(&mut file) {
            Ok(info) => Some(info),
            Err(SoundDataError::UnknownFileFormat) => None,
            Err(error) => return Err(error),
        };
        let loop_area = info.as_ref().and_then(WavInfo::loop_area);
        let mut has_valid_byte_rate = true;
        if let Some(info) = info {
            if let Err(error) = check_wave_format(info.wave_format()) {
                return Err(unsupported.unwrap_or(error));
            }
            has_valid_byte_rate = Layout::new(info.wave_format()).has_valid_byte_rate();
            if uses_acm {
                match AcmCodec::open(&info) {
                    Ok(codec) => {
                        return Ok(Self {
                            decoder: Box::new(AcmSound::new(file, info, codec)),
                            loop_area,
                        });
                    }
                    Err(error) => last_error = error,
                }
            }
        }
        if !has_valid_byte_rate {
            // ACMには直した値を渡せるが、Media Foundationはファイルの値をそのまま使う。
            return Err(unsupported.unwrap_or(SoundDataError::InvalidWav {
                reason: "nAvgBytesPerSecが正しくありません",
            }));
        }
        if uses_media_foundation {
            match MediaFoundationSound::open(file) {
                Ok(decoder) => {
                    return Ok(Self {
                        decoder: Box::new(decoder),
                        loop_area,
                    });
                }
                Err(error @ SoundDataError::Read { .. }) => return Err(error),
                // ACMが返した原因のほうが詳しい。
                Err(SoundDataError::UnknownFileFormat) => {}
                Err(error) => last_error = error,
            }
        }
        Err(unsupported.unwrap_or(last_error))
    }

    /// すべてを復号する。
    pub(super) fn read(self) -> Result<PcmSound, SoundDataError> {
        read_packets(self.decoder, self.loop_area)
    }

    /// 少しずつ復号できるようにする。
    pub(super) fn into_stream(self) -> Result<CodecStream, SoundDataError> {
        PacketSound::new(self.decoder, self.loop_area)
    }
}

/// OSのコーデックに渡しても安全な、形式の情報かを確かめる。`format`は18バイト以上の`WAVEFORMATEX`。
///
/// 書かれた値を信じて、0で割ったり、バッファーの範囲外を読み書きしたりするコーデックがある。
fn check_wave_format(format: &[u8]) -> Result<(), SoundDataError> {
    let layout = Layout::new(format);
    let invalid = |reason| Err(SoundDataError::InvalidWav { reason });
    if layout.channels == 0 || layout.samples_per_sec == 0 {
        return Err(SoundDataError::UnsupportedFormat {
            channels: layout.channels,
            samples_per_sec: layout.samples_per_sec,
        });
    }
    if layout.block_align == 0 {
        return invalid("nBlockAlignが0です");
    }
    if layout.byte_rate == 0 && !layout.is_mpeg() {
        return invalid("nAvgBytesPerSecが0です");
    }
    if layout.has_written_samples() && layout.samples_per_block().is_none() {
        return invalid("wSamplesPerBlockがないか、nBlockAlignに合いません");
    }
    Ok(())
}

/// OSのコーデックで、少しずつ復号する音。
pub(super) type CodecStream = PacketSound<Box<dyn PacketDecoder>>;

/// 作ったスレッドだけで使う値。
///
/// OSのオブジェクトを持つ復号器を、別のスレッドに渡せるようにする。渡す前に[`PacketDecoder::close`]で破棄するので、
/// 中の値が実際にスレッドを越えることはない。越えたときは、中の値に触らない。
pub(super) struct ThreadBound<T> {
    value: ManuallyDrop<T>,
    thread: ThreadId,
}

// SAFETY: `value`には、作ったスレッドでしか触らない。`get_mut`と`drop`で確かめる。
unsafe impl<T> Send for ThreadBound<T> {}

impl<T> ThreadBound<T> {
    pub(super) fn new(value: T) -> Self {
        Self {
            value: ManuallyDrop::new(value),
            thread: thread::current().id(),
        }
    }

    /// 作ったスレッドでなければ`None`を返す。
    pub(super) fn get_mut(&mut self) -> Option<&mut T> {
        (thread::current().id() == self.thread).then_some(&mut *self.value)
    }
}

impl<T> Drop for ThreadBound<T> {
    fn drop(&mut self) {
        // ほかのスレッドで解放すると、メモリを壊す恐れがある。その場合は、解放せずに残す。
        if thread::current().id() == self.thread {
            // SAFETY: 作ったスレッドにいる。この後、`value`には触らない。
            unsafe { ManuallyDrop::drop(&mut self.value) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;

    #[test]
    fn 作ったスレッドだけで値に触る() {
        let value = Rc::new(1);
        let mut bound = ThreadBound::new(Rc::clone(&value));
        assert_eq!(bound.get_mut(), Some(&mut Rc::clone(&value)));
        drop(bound);
        assert_eq!(Rc::strong_count(&value), 1);

        let mut bound = ThreadBound::new(Rc::clone(&value));
        thread::spawn(move || assert!(bound.get_mut().is_none()))
            .join()
            .unwrap();
        // ほかのスレッドでは、解放しない。
        assert_eq!(Rc::strong_count(&value), 2);
    }
}
