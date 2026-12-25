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
    acm::{AcmCodec, AcmSound},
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
        let mut last_error = SoundDataError::UnknownFileFormat;
        let mut loop_area = None;
        if !disabled.contains(&ReadSoundFunction::Acm) {
            match WavInfo::read(&mut file) {
                Ok(info) => match AcmCodec::open(&info) {
                    Ok(codec) => {
                        return Ok(Self {
                            loop_area: info.loop_area(),
                            decoder: Box::new(AcmSound::new(file, info, codec)),
                        });
                    }
                    Err(error) => {
                        last_error = error;
                        loop_area = info.loop_area();
                    }
                },
                Err(SoundDataError::UnknownFileFormat) => {}
                Err(error) => return Err(error),
            }
        }
        if !disabled.contains(&ReadSoundFunction::MediaFoundation) {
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
