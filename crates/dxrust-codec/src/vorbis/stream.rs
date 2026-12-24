//! 少しずつ復号しながら再生するための読み取り。

use std::io::{Read, Seek};

use dxrust_core::{LoopArea, SampleDecoder, SampleFormat, SoundDataError, SoundFormat};

use super::{invalid, reader::VorbisReader, to_i16};

/// Ogg Vorbisの音を、少しずつ復号します。[`StreamParts::add`](dxrust_core::StreamParts::add)に渡します。
///
/// 標本は、[`read_sound`](super::read_sound)で得られる16ビットの整数と同じ値になります。
pub struct VorbisStream<R>(VorbisReader<R>);

impl<R: Read + Seek> VorbisStream<R> {
    /// ファイルを調べて、読めるようにします。
    ///
    /// # Errors
    ///
    /// [`VorbisReader::new`]と同じです。
    pub fn new(source: R) -> Result<Self, SoundDataError> {
        VorbisReader::new(source).map(Self)
    }

    /// コメントに書かれたループ範囲を返します。
    ///
    /// 範囲の終わりが音の長さを超えるときは、音の終わりまでとします。始まりが範囲の終わりより前に
    /// なければ、`None`を返します。
    pub fn loop_area(&self) -> Option<LoopArea> {
        self.0.loop_area()?.fit(self.0.total_samples())
    }
}

impl<R: Read + Seek + Send> SampleDecoder for VorbisStream<R> {
    fn format(&self) -> SoundFormat {
        SoundFormat {
            sample: SampleFormat::I16,
            ..self.0.format()
        }
    }

    fn total_samples(&self) -> u64 {
        self.0.total_samples()
    }

    fn decode(&mut self, position: u64, samples: &mut [f32]) -> Result<(), SoundDataError> {
        self.0.seek(position)?;
        let count = self.0.read(samples)? * usize::from(self.0.format().channels);
        if count < samples.len() {
            return Err(invalid("音が途中で終わっています"));
        }
        for sample in samples {
            *sample = f32::from(to_i16(*sample)) / 32768.0;
        }
        Ok(())
    }
}
