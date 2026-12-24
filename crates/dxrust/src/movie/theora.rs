//! Ogg Theoraの動画の、映像と音声の復号。

use dxrust_codec::theora::{TheoraError, TheoraReader, TheoraSound, TheoraTiming};
use dxrust_core::{BaseImage, FileRead, SoundDataError};

use super::{
    MovieDecodeError,
    decoder::{MovieDecoder, MovieInfo},
    sound::{Decode, MAX_SAMPLES_PER_SEC, Samples},
    timeline::FrameRate,
};

/// 映像の復号。
pub(super) struct TheoraDecoder {
    reader: TheoraReader<FileRead>,
    /// 最後に返した画像が、最初に現れるフレームの番号。
    shown: Option<u64>,
}

impl TheoraDecoder {
    /// Ogg Theoraの動画でなければ`None`を返す。
    pub(super) fn open(file: FileRead) -> Result<Option<Self>, MovieDecodeError> {
        match TheoraReader::new(file) {
            Ok(reader) => Ok(Some(Self {
                reader,
                shown: None,
            })),
            Err(TheoraError::UnknownFileFormat) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// 映像の情報。フレームが1つもなければ`None`を返す。
    pub(super) fn info(&self) -> Option<MovieInfo> {
        let info = self.reader.info();
        (self.reader.total_frames() > 0).then(|| MovieInfo {
            size: (info.width, info.height),
            rate: FrameRate::new(info.frame_rate_numerator, info.frame_rate_denominator),
            total_frames: self.reader.total_frames(),
            has_alpha: false,
        })
    }

    pub(super) fn timing(&self) -> TheoraTiming {
        self.reader.timing()
    }
}

impl MovieDecoder for TheoraDecoder {
    fn seek(&mut self, _: u64) -> Result<(), MovieDecodeError> {
        // 位置は`read`で合わせる。
        self.shown = None;
        Ok(())
    }

    fn read(&mut self, frame: u64) -> Result<Option<BaseImage>, MovieDecodeError> {
        self.reader.seek(frame)?;
        let Some(picture) = self.reader.read()? else {
            return Ok(None);
        };
        let first_frame = Some(picture.first_frame());
        if self.shown == first_frame {
            return Ok(None);
        }
        let image = picture.to_base_image()?;
        self.shown = first_frame;
        Ok(Some(image))
    }
}

/// 1回に復号する標本の組の数。
const CHUNK: usize = 1024;

/// 音声がなければ`None`を返す。
pub(super) fn open_sound(
    file: FileRead,
    timing: &TheoraTiming,
) -> Result<Option<TheoraSound<FileRead>>, MovieDecodeError> {
    let sound = match TheoraSound::new(file, timing) {
        Ok(sound) => sound,
        Err(SoundDataError::UnknownFileFormat) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let format = sound.format();
    if format.samples_per_sec > MAX_SAMPLES_PER_SEC {
        return Err(SoundDataError::UnsupportedFormat {
            channels: format.channels,
            samples_per_sec: format.samples_per_sec,
        }
        .into());
    }
    Ok(Some(sound))
}

impl Decode for TheoraSound<FileRead> {
    fn seek(&mut self, position: u64) -> Result<(), MovieDecodeError> {
        Self::seek(self, position);
        Ok(())
    }

    fn read(&mut self) -> Result<Option<Samples>, MovieDecodeError> {
        let Some(position) = self.position() else {
            return Ok(None);
        };
        let channels = usize::from(self.format().channels);
        let mut data = vec![0.0; CHUNK * channels];
        let count = Self::read(self, &mut data)?;
        data.truncate(count * channels);
        Ok(Some(Samples { position, data }))
    }
}
