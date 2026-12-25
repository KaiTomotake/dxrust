//! Media Foundationによる、MP3、WMA、AACなどの復号。

use std::rc::Rc;

use dxrust_core::{FileRead, PacketDecoder, SampleFormat, SoundDataError, SoundFormat};
use windows::{
    Win32::Media::MediaFoundation::{
        IMFMediaType,
        MF_E_END_OF_STREAM,
        MF_E_INVALIDMEDIATYPE,
        MF_E_TOPO_CODEC_NOT_FOUND,
        MF_E_UNSUPPORTED_BYTESTREAM_TYPE,
        MF_MT_AUDIO_BITS_PER_SAMPLE,
        MF_MT_AUDIO_CHANNEL_MASK,
        MF_MT_AUDIO_NUM_CHANNELS,
        MF_MT_AUDIO_SAMPLES_PER_SECOND,
        MF_SOURCE_READER_FIRST_AUDIO_STREAM,
        MFAudioFormat_Float,
        MFAudioFormat_PCM,
        MFMediaType_Audio,
    },
    core::GUID,
};

use super::codec::ThreadBound;
use crate::{
    com::Com,
    error::{OsError, OsResultExt as _},
    media_foundation::{OpenError, Reader, Sample, SharedFile, number, subtype},
};

/// 復号の途中の状態。
struct Session {
    // フィールドは宣言順に破棄される。標本、リーダー、COMの順に解放する。
    /// 開いたときに読んだ、最初の標本。
    first: Option<Sample>,
    reader: Reader,
    format: SoundFormat,
    /// 1つも標本を渡していないか。
    is_fresh: bool,
    _com: Rc<Com>,
}

fn codec_error(error: OsError) -> SoundDataError {
    let (operation, code) = (error.operation(), error.code());
    if code == MF_E_UNSUPPORTED_BYTESTREAM_TYPE.0 {
        SoundDataError::UnknownFileFormat
    } else if code == MF_E_TOPO_CODEC_NOT_FOUND.0 {
        SoundDataError::CodecUnavailable { operation, code }
    } else {
        SoundDataError::Codec { operation, code }
    }
}

fn unavailable(error: OsError) -> SoundDataError {
    SoundDataError::CodecUnavailable {
        operation: error.operation(),
        code: error.code(),
    }
}

impl From<OpenError> for SoundDataError {
    fn from(error: OpenError) -> Self {
        match error {
            OpenError::Unavailable(error) => unavailable(error),
            OpenError::Open {
                read_error: Some(source),
                ..
            } => Self::Read { source },
            // 形式を判定できる長さがない。
            OpenError::Open { error, .. } if error.code() == MF_E_END_OF_STREAM.0 => {
                Self::UnknownFileFormat
            }
            OpenError::Open { error, .. } => codec_error(error),
        }
    }
}

/// `result`の失敗の原因が、ファイルの読み込みの失敗なら、そのエラーを返す。
fn check<T>(reader: &Reader, result: Result<T, OsError>) -> Result<T, SoundDataError> {
    result.map_err(|error| match reader.read_error() {
        Some(source) => SoundDataError::Read { source },
        None => codec_error(error),
    })
}

/// 復号した結果の形式を調べる。
fn sound_format(media_type: &IMFMediaType) -> Result<SoundFormat, SoundDataError> {
    const PCM: GUID = MFAudioFormat_PCM;
    const FLOAT: GUID = MFAudioFormat_Float;

    let get = |key| number(media_type, key).os("GetUINT32").map_err(codec_error);
    let subtype = subtype(media_type).map_err(codec_error)?;
    let bits = get(&MF_MT_AUDIO_BITS_PER_SAMPLE)?;
    let sample = match (subtype, bits) {
        (PCM, 8) => SampleFormat::U8,
        (PCM, 16) => SampleFormat::I16,
        (PCM, 24) => SampleFormat::I24,
        (PCM, 32) => SampleFormat::I32,
        (FLOAT, 32) => SampleFormat::F32,
        (FLOAT, 64) => SampleFormat::F64,
        _ => {
            return Err(SoundDataError::Codec {
                operation: "音声の形式の取得",
                code: MF_E_INVALIDMEDIATYPE.0,
            });
        }
    };
    let format = SoundFormat {
        samples_per_sec: get(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?,
        channels: u16::try_from(get(&MF_MT_AUDIO_NUM_CHANNELS)?).unwrap_or(u16::MAX),
        sample,
        channel_mask: number(media_type, &MF_MT_AUDIO_CHANNEL_MASK).unwrap_or(0),
    };
    Ok(format)
}

impl Session {
    fn open(file: &SharedFile) -> Result<Self, SoundDataError> {
        // ストリーム再生のスレッドでは、まだCOMを使えない。
        let com = Com::initialize_multithreaded()
            .or_else(|_| Com::initialize())
            .map_err(unavailable)?;
        let mut reader = Reader::open(file.clone(), None, MF_SOURCE_READER_FIRST_AUDIO_STREAM)?
            .ok_or(SoundDataError::UnknownFileFormat)?;
        // ビット数を指定せず、復号器が選ぶものを使う。原典と同じ。
        let output = reader
            .media_type(&MFMediaType_Audio, &MFAudioFormat_PCM)
            .and_then(|output| reader.set_output(output));
        check(&reader, output)?;
        // AACの拡張(SBRとPS)のように、復号して初めて、周波数とチャンネルの数が分かる形式がある。
        let first = reader.read();
        let first = check(&reader, first)?;
        let media_type = reader.current_type();
        let format = sound_format(&check(&reader, media_type)?)?;
        Ok(Self {
            first,
            reader,
            format,
            is_fresh: true,
            _com: com,
        })
    }

    /// 続きの標本を`bytes`に加える。終わりに達していれば`false`を返す。
    fn read(&mut self, bytes: &mut Vec<u8>) -> Result<bool, SoundDataError> {
        self.is_fresh = false;
        let sample = match self.first.take() {
            Some(sample) => sample,
            None => {
                let sample = self.reader.read();
                let Some(sample) = check(&self.reader, sample)? else {
                    return Ok(false);
                };
                if sample.format_changed {
                    let media_type = self.reader.current_type().map_err(codec_error)?;
                    if sound_format(&media_type)? != self.format {
                        return Err(SoundDataError::Codec {
                            operation: "音声の形式の変更",
                            code: MF_E_INVALIDMEDIATYPE.0,
                        });
                    }
                }
                sample
            }
        };
        let block_align = self.format.block_align();
        let result = sample.with_bytes(|data| {
            let data = &data[..data.len() - data.len() % block_align];
            bytes
                .try_reserve(data.len())
                .map_err(|_| SoundDataError::OutOfMemory)?;
            bytes.extend_from_slice(data);
            Ok(true)
        });
        check(&self.reader, result)?
    }
}

/// Media Foundationで復号する音声ファイル。
pub(super) struct MediaFoundationSound {
    file: SharedFile,
    format: SoundFormat,
    /// `None`なら、続きを読む前に開き直す。
    session: Option<ThreadBound<Session>>,
}

impl MediaFoundationSound {
    pub(super) fn open(file: FileRead) -> Result<Self, SoundDataError> {
        if file.size() == 0 {
            return Err(SoundDataError::UnknownFileFormat);
        }
        let file = SharedFile::new(file);
        let session = Session::open(&file)?;
        Ok(Self {
            file,
            format: session.format,
            session: Some(ThreadBound::new(session)),
        })
    }
}

impl PacketDecoder for MediaFoundationSound {
    fn format(&self) -> SoundFormat {
        self.format
    }

    /// 必ず先頭に戻る。
    ///
    /// 圧縮した音は前の部分にも依存するので、途中から復号すると、先頭から復号したときと値が変わる。
    /// 位置の時刻も正確とは限らない。
    fn seek(&mut self, _: u64) -> Result<u64, SoundDataError> {
        let session = self.session.as_mut().and_then(ThreadBound::get_mut);
        if session.is_some_and(|session| session.is_fresh) {
            return Ok(0);
        }
        // 前の状態を先に解放する。
        self.session = None;
        let session = Session::open(&self.file)?;
        if session.format != self.format {
            return Err(SoundDataError::FormatMismatch);
        }
        self.session = Some(ThreadBound::new(session));
        Ok(0)
    }

    fn read(&mut self, bytes: &mut Vec<u8>) -> Result<bool, SoundDataError> {
        if (self.session.as_mut())
            .and_then(ThreadBound::get_mut)
            .is_none()
        {
            self.seek(0)?;
        }
        match self.session.as_mut().and_then(ThreadBound::get_mut) {
            Some(session) => session.read(bytes),
            None => Ok(false),
        }
    }

    fn close(&mut self) {
        self.session = None;
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::{E_FAIL, E_OUTOFMEMORY};

    use super::*;

    #[test]
    fn osのエラーを原因ごとに分ける() {
        let error = |code| OsError::new("試験", code);
        let operation = "試験";
        assert_eq!(
            codec_error(error(MF_E_UNSUPPORTED_BYTESTREAM_TYPE)),
            SoundDataError::UnknownFileFormat
        );
        assert_eq!(
            codec_error(error(MF_E_TOPO_CODEC_NOT_FOUND)),
            SoundDataError::CodecUnavailable {
                operation,
                code: MF_E_TOPO_CODEC_NOT_FOUND.0
            }
        );
        assert_eq!(
            codec_error(error(E_FAIL)),
            SoundDataError::Codec {
                operation,
                code: E_FAIL.0
            }
        );
        assert_eq!(
            SoundDataError::from(OpenError::Unavailable(error(E_OUTOFMEMORY))),
            SoundDataError::CodecUnavailable {
                operation,
                code: E_OUTOFMEMORY.0
            }
        );
        // ファイルの読み込みの失敗を、優先して返す。
        let source = dxrust_core::FileIoError::from(std::io::Error::from_raw_os_error(5));
        assert_eq!(
            SoundDataError::from(OpenError::Open {
                error: error(E_FAIL),
                read_error: Some(source.clone())
            }),
            SoundDataError::Read { source }
        );
        for code in [MF_E_UNSUPPORTED_BYTESTREAM_TYPE, MF_E_END_OF_STREAM] {
            assert_eq!(
                SoundDataError::from(OpenError::Open {
                    error: error(code),
                    read_error: None
                }),
                SoundDataError::UnknownFileFormat
            );
        }
    }
}
