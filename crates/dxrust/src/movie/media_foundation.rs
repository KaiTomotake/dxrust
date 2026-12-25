//! Media Foundationによる、動画ファイルの復号。

use dxrust_core::{BaseImage, ColorData, FileRead, MAX_CHANNELS};
use windows::{
    Win32::{
        Foundation::E_OUTOFMEMORY,
        Media::MediaFoundation::{
            IMF2DBuffer2,
            IMFMediaBuffer,
            IMFMediaType,
            IMFSample,
            MF_E_END_OF_STREAM,
            MF_E_INVALIDMEDIATYPE,
            MF_MT_AUDIO_BITS_PER_SAMPLE,
            MF_MT_AUDIO_CHANNEL_MASK,
            MF_MT_AUDIO_NUM_CHANNELS,
            MF_MT_AUDIO_SAMPLES_PER_SECOND,
            MF_MT_DEFAULT_STRIDE,
            MF_MT_FRAME_RATE,
            MF_MT_FRAME_SIZE,
            MF_MT_MINIMUM_DISPLAY_APERTURE,
            MF_SOURCE_READER_FIRST_AUDIO_STREAM,
            MF_SOURCE_READER_FIRST_VIDEO_STREAM,
            MF2DBuffer_LockFlags_Read,
            MFAudioFormat_Float,
            MFMediaType_Audio,
            MFMediaType_Video,
            MFVideoArea,
            MFVideoFormat_ARGB32,
            MFVideoFormat_RGB24,
            MFVideoFormat_RGB32,
        },
    },
    core::{GUID, Interface as _},
};

use super::{
    MovieDecodeError,
    MovieError,
    decoder::{MovieDecoder, MovieInfo},
    sound::MAX_SAMPLES_PER_SEC,
    timeline::FrameRate,
};
use crate::{
    error::{OsError, OsResultExt as _},
    media_foundation::{FreeThreaded, OpenError, Reader, Sample, SharedFile, number, subtype},
};

/// 2つの値をまとめた属性を読む。
fn pair(attributes: &IMFMediaType, key: &GUID) -> windows::core::Result<(u32, u32)> {
    // SAFETY: 渡す参照は有効である。
    let value = unsafe { attributes.GetUINT64(key) }?;
    Ok(((value >> 32) as u32, value as u32))
}

/// 画像の画素の数の上限。画像ファイルの読み込みと同じ。
const MAX_PIXELS: u64 = 1 << 28;

/// 復号した画像の並び方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
    /// 余白を含む大きさ。どちらも0ではなく、画素の数は`MAX_PIXELS`以下。
    coded: (u32, u32),
    /// 表示する範囲の、左上の位置と大きさ。
    offset: (u32, u32),
    size: (u32, u32),
    /// 1画素のバイト数。3なら青、緑、赤の順で、4なら最後にアルファか使わない値が続く。
    pixel_byte: usize,
    /// `Buffer::Linear`のときに、下の行から並ぶか。
    bottom_up: bool,
}

impl Layout {
    fn new(media_type: &IMFMediaType) -> Result<Self, OsError> {
        let coded = pair(media_type, &MF_MT_FRAME_SIZE).os("GetUINT64")?;
        Self::check_size(coded)?;
        let mut area = [0; size_of::<MFVideoArea>()];
        // SAFETY: 渡す参照は有効である。
        let result =
            unsafe { media_type.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None) };
        let area = result.ok().map(|()| {
            // SAFETY: `MFVideoArea`は整数だけの構造体で、`area`は同じ大きさである。
            unsafe { area.as_ptr().cast::<MFVideoArea>().read_unaligned() }
        });
        // 記録されていなければ、ビットマップと同じく、下の行から並ぶものとする。
        let stride = number(media_type, &MF_MT_DEFAULT_STRIDE).map_or(-1, |stride| stride as i32);
        let pixel_byte = if subtype(media_type)? == MFVideoFormat_RGB24 {
            3
        } else {
            4
        };
        Ok(Self {
            pixel_byte,
            bottom_up: stride < 0,
            ..Self::with_area(coded, area)
        })
    }

    fn check_size((width, height): (u32, u32)) -> Result<(), OsError> {
        if (1..=MAX_PIXELS).contains(&(u64::from(width) * u64::from(height))) {
            Ok(())
        } else {
            Err(OsError::new("画像の大きさの取得", MF_E_INVALIDMEDIATYPE))
        }
    }

    /// 1行のバイト数と、行の数。積は2の30乗以下になる。
    fn rows(&self) -> (usize, usize) {
        (
            self.coded.0 as usize * self.pixel_byte,
            self.coded.1 as usize,
        )
    }

    /// 表示する範囲がないか、画像の外にはみ出していれば、全体を表示する。
    fn with_area(coded: (u32, u32), area: Option<MFVideoArea>) -> Self {
        let fit = |offset: i16, size: i32, coded: u32| {
            let (offset, size) = (u32::try_from(offset).ok()?, u32::try_from(size).ok()?);
            (size > 0 && offset.checked_add(size)? <= coded).then_some((offset, size))
        };
        let area = area.and_then(|area| {
            let (left, width) = fit(area.OffsetX.value, area.Area.cx, coded.0)?;
            let (top, height) = fit(area.OffsetY.value, area.Area.cy, coded.1)?;
            Some(((left, top), (width, height)))
        });
        let (offset, size) = area.unwrap_or(((0, 0), coded));
        Self {
            coded,
            offset,
            size,
            pixel_byte: 4,
            bottom_up: false,
        }
    }
}

/// 復号した画像のバッファ。
enum Buffer {
    TwoDimensional(IMF2DBuffer2),
    /// ビットマップと同じく、4の倍数のバイト数にそろえた行が並ぶ。
    Linear(IMFMediaBuffer),
}

/// 成功したロック。破棄すると、ロックを解く。
struct Lock<'a>(&'a Buffer);

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        // 失敗しても、できることはない。
        // SAFETY: 成功したロックと1対1で対応する。
        let _ = unsafe {
            match self.0 {
                Buffer::TwoDimensional(buffer) => buffer.Unlock2D(),
                Buffer::Linear(buffer) => buffer.Unlock(),
            }
        };
    }
}

/// ロックした、復号した画像のメモリ。
///
/// `Layout::rows`のすべての行が、読み取り可能なメモリの中にある。
struct Pixels<'a> {
    /// 一番上の行の先頭。
    top: *const u8,
    /// ある行の先頭から、1つ下の行の先頭までのバイト数。下の行から並んでいれば負になる。
    pitch: isize,
    _lock: Lock<'a>,
}

/// 先頭から`top`バイトの位置に一番上の行があるとき、すべての行が`len`バイトの中に入るか。
fn rows_fit(top: i64, pitch: i64, (row, height): (usize, usize), len: u32) -> bool {
    let (row, height) = (row as i64, height as i64);
    let bottom = top + pitch * (height - 1);
    let range = 0..=i64::from(len) - row;
    range.contains(&top) && range.contains(&bottom)
}

impl Buffer {
    fn new(buffer: IMFMediaBuffer) -> Self {
        match buffer.cast() {
            Ok(buffer) => Self::TwoDimensional(buffer),
            Err(_) => Self::Linear(buffer),
        }
    }

    /// `layout`の画像を入れたバッファを、画素を読めるようにロックする。
    fn lock(&self, layout: &Layout) -> Result<Pixels<'_>, OsError> {
        let (row, height) = layout.rows();
        let mut start = std::ptr::null_mut();
        let mut len = 0;
        let (top, pitch, lock) = match self {
            Self::TwoDimensional(buffer) => {
                let mut top = std::ptr::null_mut();
                let mut pitch = 0;
                // SAFETY: 渡すポインターは、どれも書き込み可能である。
                unsafe {
                    buffer.Lock2DSize(
                        MF2DBuffer_LockFlags_Read,
                        &mut top,
                        &mut pitch,
                        &mut start,
                        &mut len,
                    )
                }
                .os("Lock2DSize")?;
                // 比べるだけなので、アドレスの差として求める。
                let offset = (top.addr() as i64).wrapping_sub(start.addr() as i64);
                (offset, i64::from(pitch), Lock(self))
            }
            Self::Linear(buffer) => {
                // SAFETY: 渡すポインターは、どれも書き込み可能である。
                unsafe { buffer.Lock(&mut start, None, Some(&mut len)) }.os("Lock")?;
                let pitch = row.next_multiple_of(4) as i64;
                if layout.bottom_up {
                    (pitch * (height as i64 - 1), -pitch, Lock(self))
                } else {
                    (0, pitch, Lock(self))
                }
            }
        };
        if start.is_null() || !rows_fit(top, pitch, (row, height), len) {
            return Err(OsError::new("画像のメモリの範囲", MF_E_INVALIDMEDIATYPE));
        }
        Ok(Pixels {
            // SAFETY: `start`は`len`バイトの読み取り可能なメモリの先頭で、`top`はその中にあることを確かめた。
            top: unsafe { start.add(top as usize) },
            pitch: pitch as isize,
            _lock: lock,
        })
    }

    /// `layout`の表示する範囲を取り出して、`size`の大きさの画像を作る。
    ///
    /// 途中で大きさが変わった動画では、左上を合わせ、足りない部分を0で埋める。
    fn image(
        &self,
        layout: &Layout,
        (width, height): (u32, u32),
        alpha: bool,
    ) -> Result<BaseImage, OsError> {
        let pixels = self.lock(layout)?;
        let pitch = width as usize * 4;
        let row_len = layout.size.0.min(width) as usize * layout.pixel_byte;
        let mut data = Vec::new();
        data.try_reserve_exact(pitch * height as usize)
            .map_err(|_| OsError::new("画像のメモリの確保", E_OUTOFMEMORY))?;
        for y in 0..layout.size.1.min(height) {
            let line = (layout.offset.1 + y) as isize * pixels.pitch;
            let offset = line + layout.offset.0 as isize * layout.pixel_byte as isize;
            // SAFETY: 表示する範囲は`layout.coded`の内側にあり、その行はすべて読み取れる。
            // ロックは`pixels`が破棄されるまで続く。
            let row = unsafe { std::slice::from_raw_parts(pixels.top.offset(offset), row_len) };
            if layout.pixel_byte == 3 {
                let (row, _) = row.as_chunks::<3>();
                data.extend(
                    row.iter()
                        .flat_map(|&[blue, green, red]| [blue, green, red, 0]),
                );
            } else {
                data.extend_from_slice(row);
            }
            data.resize((y as usize + 1) * pitch, 0);
        }
        data.resize(pitch * height as usize, 0);
        let color_data = if alpha {
            ColorData::ARGB8
        } else {
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel[3] = 0xFF;
            }
            ColorData::XRGB8
        };
        BaseImage::from_raw(width, height, color_data, pitch, data)
            .map_err(|_| OsError::new("画像の作成", MF_E_INVALIDMEDIATYPE))
    }
}

/// `frame`の時点で表示する標本を選ぶ。前に返したものから変わらなければ`None`を返す。
///
/// `next`は、続きの標本とそのフレームの番号を返す。まだ表示しない標本は、`pending`に残す。
/// `fresh`なら、最初の標本を、番号にかかわらず返す。
fn select<T>(
    frame: u64,
    pending: &mut Option<(u64, T)>,
    fresh: &mut bool,
    mut next: impl FnMut() -> Result<Option<(u64, T)>, OsError>,
) -> Result<Option<T>, OsError> {
    let mut shown = None;
    loop {
        if pending.is_none() {
            *pending = next()?;
        }
        let Some((_, sample)) = pending.take_if(|(start, _)| *start <= frame || *fresh) else {
            return Ok(shown);
        };
        *fresh = false;
        shown = Some(sample);
    }
}

/// 復号した映像の標本。
struct Picture {
    sample: FreeThreaded<IMFSample>,
    layout: Layout,
}

/// 動画ファイルの映像の復号。
pub(super) struct VideoDecoder {
    // フィールドは宣言順に破棄される。標本を、`reader`によるMedia Foundationの終了より先に解放する。
    /// 先に読んだ標本と、そのフレームの番号。表示する時刻になるまで残す。
    pending: Option<(u64, Picture)>,
    reader: Reader,
    info: MovieInfo,
    layout: Layout,
    /// 画素の4バイト目をアルファとして使うか。
    alpha: bool,
    /// 開いた後か、位置を変えた後に、まだ画像を返していない。
    fresh: bool,
}

fn open_error(error: OsError) -> MovieError {
    MovieError::Open(error.into())
}

impl From<OpenError> for MovieError {
    fn from(error: OpenError) -> Self {
        match error {
            OpenError::Unavailable(error) => Self::Unavailable(error),
            OpenError::Open { error, .. } => open_error(error),
        }
    }
}

/// 映像を`subtype`の形式で受け取るようにする。
fn set_video_type(reader: &mut Reader, subtype: &GUID) -> Result<(), OsError> {
    let media_type = reader.media_type(&MFMediaType_Video, subtype)?;
    reader.set_output(media_type)
}

impl VideoDecoder {
    /// `name`は、形式を判定するときの手掛かりにする、ファイルの名前。
    ///
    /// `keep_alpha`なら、1画素が32ビットの無圧縮の動画の、4バイト目をアルファとして使う。
    pub(super) fn open(
        file: FileRead,
        name: Option<&str>,
        keep_alpha: bool,
    ) -> Result<Self, MovieError> {
        let reader = Reader::open(
            SharedFile::new(file),
            name,
            MF_SOURCE_READER_FIRST_VIDEO_STREAM,
        )?
        .ok_or(MovieError::NoVideoStream)?;
        let mut decoder = Self::with_reader(reader, keep_alpha).map_err(open_error)?;
        // 復号して初めて、表示する範囲が分かる形式がある。
        decoder.pending = decoder.next().map_err(open_error)?;
        let Some((_, picture)) = &decoder.pending else {
            let error = OsError::new("ReadSample", MF_E_END_OF_STREAM);
            return Err(open_error(error));
        };
        decoder.info.size = picture.layout.size;
        Ok(decoder)
    }

    pub(super) fn info(&self) -> MovieInfo {
        self.info
    }

    fn with_reader(mut reader: Reader, keep_alpha: bool) -> Result<Self, OsError> {
        let native = reader.native_type()?;
        let subtype = subtype(&native)?;
        let has_fourth_byte = [MFVideoFormat_RGB32, MFVideoFormat_ARGB32].contains(&subtype);
        // 記録されたままの形式を求めれば、4バイト目が変わらず、奇数の大きさも、OSの変換で引き伸ばされない。
        let output = if has_fourth_byte || subtype == MFVideoFormat_RGB24 {
            subtype
        } else {
            MFVideoFormat_RGB32
        };
        set_video_type(&mut reader, &output)?;
        let layout = Layout::new(&reader.current_type()?)?;
        let (numerator, denominator) = pair(&native, &MF_MT_FRAME_RATE).unwrap_or_default();
        let rate = FrameRate::new(numerator, denominator);
        let duration = reader.duration()?;
        Ok(Self {
            info: MovieInfo {
                size: layout.size,
                rate,
                total_frames: rate.total_frames(duration),
                has_alpha: keep_alpha && has_fourth_byte,
            },
            reader,
            layout,
            alpha: keep_alpha && has_fourth_byte,
            pending: None,
            fresh: true,
        })
    }

    /// 次の標本と、そのフレームの番号を読む。
    fn next(&mut self) -> Result<Option<(u64, Picture)>, OsError> {
        let Some(sample) = self.reader.read()? else {
            return Ok(None);
        };
        if sample.format_changed {
            self.layout = Layout::new(&self.reader.current_type()?)?;
        }
        let frame = self.info.rate.frame_of_timestamp(sample.timestamp);
        let picture = Picture {
            sample: FreeThreaded(sample.sample),
            layout: self.layout,
        };
        Ok(Some((frame, picture)))
    }

    fn image(&self, picture: &Picture) -> Result<BaseImage, OsError> {
        // SAFETY: 前提条件はない。
        let count = unsafe { picture.sample.GetBufferCount() }.os("GetBufferCount")?;
        // SAFETY: 前提条件はない。番号は、バッファの数より小さい。
        let buffer = unsafe {
            if count == 1 {
                picture.sample.GetBufferByIndex(0).os("GetBufferByIndex")
            } else {
                (picture.sample.ConvertToContiguousBuffer()).os("ConvertToContiguousBuffer")
            }
        }?;
        Buffer::new(buffer).image(&picture.layout, self.info.size, self.alpha)
    }
}

impl MovieDecoder for VideoDecoder {
    fn seek(&mut self, frame: u64) -> Result<(), MovieDecodeError> {
        self.pending = None;
        self.fresh = true;
        self.reader.seek(self.info.rate.time_of(frame))?;
        // 開き直したか、形式が変わった直後に失敗していれば、前と違うことがある。
        self.layout = Layout::new(&self.reader.current_type()?)?;
        Ok(())
    }

    fn read(&mut self, frame: u64) -> Result<Option<BaseImage>, MovieDecodeError> {
        let mut pending = self.pending.take();
        let mut fresh = self.fresh;
        let picture = select(frame, &mut pending, &mut fresh, || self.next());
        self.pending = pending;
        self.fresh = fresh;
        Ok(picture?.map(|picture| self.image(&picture)).transpose()?)
    }
}

/// 受け取る標本のビット数。
const F32_BITS: u32 = 32;
const F64_BITS: u32 = 64;

/// 音声の形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AudioFormat {
    pub(super) samples_per_sec: u32,
    /// 1以上`MAX_CHANNELS`以下。
    pub(super) channels: u16,
    pub(super) channel_mask: u32,
}

impl AudioFormat {
    fn new(samples_per_sec: u32, channels: u32, channel_mask: u32) -> Result<Self, OsError> {
        if (1..=MAX_SAMPLES_PER_SEC).contains(&samples_per_sec)
            && (1..=MAX_CHANNELS as u32).contains(&channels)
        {
            Ok(Self {
                samples_per_sec,
                channels: channels as u16,
                channel_mask,
            })
        } else {
            Err(OsError::new("音声の形式の取得", MF_E_INVALIDMEDIATYPE))
        }
    }

    /// 標本が`bits`ビットの浮動小数点数でなければ失敗する。
    fn of_media_type(media_type: &IMFMediaType, bits: u32) -> Result<Self, OsError> {
        let actual_bits = number(media_type, &MF_MT_AUDIO_BITS_PER_SAMPLE).os("GetUINT32")?;
        if subtype(media_type)? != MFAudioFormat_Float || actual_bits != bits {
            return Err(OsError::new("音声の形式の取得", MF_E_INVALIDMEDIATYPE));
        }
        Self::new(
            number(media_type, &MF_MT_AUDIO_SAMPLES_PER_SECOND).os("GetUINT32")?,
            number(media_type, &MF_MT_AUDIO_NUM_CHANNELS).os("GetUINT32")?,
            number(media_type, &MF_MT_AUDIO_CHANNEL_MASK).unwrap_or(0),
        )
    }
}

/// 音声を浮動小数点数で受け取るようにして、標本のビット数(32か64)を返す。
fn set_audio_type(reader: &mut Reader) -> Result<u32, OsError> {
    let native = reader.native_type()?;
    let native_bits = number(&native, &MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(0);
    // Windowsは、64ビットの浮動小数点数を変換できない。記録されたまま受け取る。
    let bits = if subtype(&native)? == MFAudioFormat_Float && native_bits == F64_BITS {
        F64_BITS
    } else {
        F32_BITS
    };
    let media_type = reader.media_type(&MFMediaType_Audio, &MFAudioFormat_Float)?;
    // SAFETY: 渡す参照は有効である。
    unsafe { media_type.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, bits) }.os("SetUINT32")?;
    reader.set_output(media_type)?;
    Ok(bits)
}

/// 復号した音声。
pub(super) struct AudioChunk {
    /// ファイルに書かれた時刻(100ナノ秒)。
    pub(super) timestamp: i64,
    /// チャンネルの順に並べた標本の組。
    pub(super) samples: Vec<f32>,
}

/// 動画ファイルの音声の復号。
pub(super) struct AudioDecoder {
    // フィールドは宣言順に破棄される。標本を、`reader`によるMedia Foundationの終了より先に解放する。
    /// 開いたときに読んだ、最初の標本。
    first: Option<Sample>,
    reader: Reader,
    pub(super) format: AudioFormat,
    /// 受け取る標本のビット数。`F32_BITS`か`F64_BITS`。
    bits: u32,
}

impl AudioDecoder {
    /// 音声がなければ`None`を返す。
    pub(super) fn open(file: FileRead, name: Option<&str>) -> Result<Option<Self>, MovieError> {
        Reader::open(
            SharedFile::new(file),
            name,
            MF_SOURCE_READER_FIRST_AUDIO_STREAM,
        )?
        .map(Self::with_reader)
        .transpose()
        .map_err(open_error)
    }

    fn with_reader(mut reader: Reader) -> Result<Self, OsError> {
        let bits = set_audio_type(&mut reader)?;
        // AACの拡張(SBRとPS)のように、復号して初めて、周波数とチャンネルの数が分かる形式がある。
        let first = reader.read()?;
        let format = AudioFormat::of_media_type(&reader.current_type()?, bits)?;
        Ok(Self {
            first,
            reader,
            format,
            bits,
        })
    }

    /// `time`(100ナノ秒)か、それより前の位置に移る。
    pub(super) fn seek(&mut self, time: u64) -> Result<(), OsError> {
        self.first = None;
        self.reader.seek(time)
    }

    /// 続きの標本を返す。終わりに達していれば`None`を返す。失敗した後は、`seek`に成功するまで呼ばない。
    ///
    /// 開いたときと形式が変わると、失敗する。
    pub(super) fn read(&mut self) -> Result<Option<AudioChunk>, OsError> {
        let sample = match self.first.take() {
            Some(sample) => sample,
            None => {
                let Some(sample) = self.reader.read()? else {
                    return Ok(None);
                };
                if sample.format_changed {
                    // 形式が同じだと分かるまでは、続きを読めない。
                    self.reader.is_broken = true;
                    if AudioFormat::of_media_type(&self.reader.current_type()?, self.bits)?
                        != self.format
                    {
                        return Err(OsError::new("音声の形式の変更", MF_E_INVALIDMEDIATYPE));
                    }
                    self.reader.is_broken = false;
                }
                sample
            }
        };
        let samples = sample.with_bytes(|bytes| {
            let mut samples: Vec<_> = if self.bits == F64_BITS {
                let (samples, _) = bytes.as_chunks::<8>();
                let samples = samples.iter().copied();
                samples
                    .map(|sample| f64::from_le_bytes(sample) as f32)
                    .collect()
            } else {
                let (samples, _) = bytes.as_chunks::<4>();
                samples.iter().copied().map(f32::from_le_bytes).collect()
            };
            samples.truncate(samples.len() - samples.len() % usize::from(self.format.channels));
            samples
        })?;
        Ok(Some(AudioChunk {
            timestamp: sample.timestamp,
            samples,
        }))
    }
}

#[cfg(test)]
mod tests {
    use windows::{
        Win32::{Foundation::SIZE, Media::MediaFoundation::MFOffset},
        core::{HRESULT, s, w},
    };

    use super::*;
    use crate::dll::load;

    fn area(offset: (i16, i16), size: (i32, i32)) -> Option<MFVideoArea> {
        let offset_of = |value| MFOffset { fract: 0, value };
        Some(MFVideoArea {
            OffsetX: offset_of(offset.0),
            OffsetY: offset_of(offset.1),
            Area: SIZE {
                cx: size.0,
                cy: size.1,
            },
        })
    }

    #[test]
    fn 表示する範囲を求める() {
        let coded = (1920, 1088);
        let layout = Layout::with_area(coded, area((0, 0), (1920, 1080)));
        assert_eq!((layout.offset, layout.size), ((0, 0), (1920, 1080)));
        let layout = Layout::with_area(coded, area((16, 8), (1904, 1080)));
        assert_eq!((layout.offset, layout.size), ((16, 8), (1904, 1080)));
        for invalid in [
            None,
            area((0, 0), (0, 1080)),
            area((0, 0), (1920, 0)),
            area((-1, 0), (100, 100)),
            area((0, -1), (100, 100)),
            area((1, 0), (1920, 100)),
            area((0, 9), (100, 1080)),
            area((0, 0), (-1, 100)),
        ] {
            let layout = Layout::with_area(coded, invalid);
            assert_eq!((layout.offset, layout.size), ((0, 0), coded), "{invalid:?}");
        }
    }

    #[test]
    fn 画像の大きさを制限する() {
        for size in [(1, 1), (16384, 16384), (1 << 28, 1)] {
            assert_eq!(Layout::check_size(size), Ok(()), "{size:?}");
        }
        for size in [
            (0, 1),
            (1, 0),
            (16384, 16385),
            // 32ビットで計算すると、画像のバイト数が0になる。
            (32768, 32768),
            (u32::MAX, u32::MAX),
        ] {
            let error = Layout::check_size(size).unwrap_err();
            assert_eq!(error.code(), MF_E_INVALIDMEDIATYPE.0, "{size:?}");
        }
    }

    #[test]
    fn 行がメモリの中に入るかを調べる() {
        // 8バイトの行が3つ。
        let rows = (8, 3);
        assert!(rows_fit(0, 8, rows, 24));
        assert!(!rows_fit(0, 8, rows, 23));
        assert!(rows_fit(4, 10, rows, 32));
        assert!(!rows_fit(4, 10, rows, 31));
        assert!(!rows_fit(-1, 8, rows, 100));
        assert!(rows_fit(16, -8, rows, 24));
        assert!(!rows_fit(15, -8, rows, 24));
        assert!(!rows_fit(17, -8, rows, 24));
        assert!(!rows_fit(0, 0, rows, 7));
    }

    #[test]
    fn 表示する標本を選ぶ() {
        // 間隔が一定でない標本。値は、自分の番号とする。
        let mut samples = [2, 3, 7, 8, 9]
            .map(|frame| Ok(Some((frame, frame))))
            .into_iter();
        let (mut pending, mut fresh) = (None, true);
        let mut select = |frame| {
            select(frame, &mut pending, &mut fresh, || {
                samples.next().unwrap_or(Ok(None))
            })
        };
        // 最初の標本は、番号が大きくても返す。
        assert_eq!(select(0), Ok(Some(2)));
        assert_eq!(select(1), Ok(None));
        assert_eq!(select(2), Ok(None));
        // 次の標本の時刻になるまで、前のものを表示する。
        assert_eq!(select(6), Ok(Some(3)));
        assert_eq!(select(6), Ok(None));
        assert_eq!(select(8), Ok(Some(8)));
        assert_eq!(select(20), Ok(Some(9)));
        assert_eq!(select(20), Ok(None));
    }

    #[test]
    fn 標本を読めなければ失敗する() {
        let error = OsError::new("試験", MF_E_END_OF_STREAM);
        let result = select::<u64>(0, &mut None, &mut true, || Err(error.clone()));
        assert_eq!(result, Err(error));
    }

    #[test]
    fn 音声の形式を制限する() {
        for (samples_per_sec, channels) in [(1, 1), (768_000, 8)] {
            let format = AudioFormat::new(samples_per_sec, channels, 3).unwrap();
            assert_eq!(format.samples_per_sec, samples_per_sec);
            assert_eq!(
                (u32::from(format.channels), format.channel_mask),
                (channels, 3)
            );
        }
        for (samples_per_sec, channels) in [
            (0, 1),
            (768_001, 1),
            (u32::MAX, 1),
            (44100, 0),
            (44100, MAX_CHANNELS as u32 + 1),
            (44100, 65537),
        ] {
            assert!(AudioFormat::new(samples_per_sec, channels, 0).is_err());
        }
    }

    /// `data`を入れたバッファを作る。
    fn buffer(data: &[u8]) -> Buffer {
        type CreateMemoryBufferFn =
            unsafe extern "system" fn(u32, *mut Option<IMFMediaBuffer>) -> HRESULT;
        let len = data.len() as u32;
        // SAFETY: 型は`mfapi.h`の宣言に合い、渡すポインターは書き込み可能である。
        // `Lock`が返すメモリは、確保した`len`バイトより短くない。
        unsafe {
            let create: CreateMemoryBufferFn =
                load(w!("mfplat.dll"), s!("MFCreateMemoryBuffer")).unwrap();
            let mut buffer = None;
            create(len, &mut buffer).ok().unwrap();
            let buffer = buffer.unwrap();
            let mut pointer = std::ptr::null_mut();
            buffer.Lock(&mut pointer, None, None).unwrap();
            pointer.copy_from_nonoverlapping(data.as_ptr(), data.len());
            buffer.Unlock().unwrap();
            buffer.SetCurrentLength(len).unwrap();
            Buffer::Linear(buffer)
        }
    }

    /// 6×5画素の画像で、`(2, 1)`から3×2画素を表示する。画素の値は、行と列から決まる。
    fn cropped(bottom_up: bool) -> (Layout, Vec<u8>) {
        let layout = Layout {
            bottom_up,
            ..Layout::with_area((6, 5), area((2, 1), (3, 2)))
        };
        let mut rows: Vec<Vec<_>> = (0..5_u8)
            .map(|y| (0..6_u8).flat_map(|x| pixel(x, y)).collect())
            .collect();
        if bottom_up {
            rows.reverse();
        }
        (layout, rows.concat())
    }

    fn pixel(x: u8, y: u8) -> [u8; 4] {
        [x, y, 10 * y + x, 100 + x]
    }

    #[test]
    fn 表示する範囲の画素を取り出す() {
        for bottom_up in [false, true] {
            let (layout, data) = cropped(bottom_up);
            let buffer = buffer(&data);
            let expected = [(2, 1), (3, 1), (4, 1), (2, 2), (3, 2), (4, 2)];
            let expected = expected.map(|(x, y)| pixel(x, y));
            let image = buffer.image(&layout, (3, 2), true).unwrap();
            assert_eq!(image.color_data(), ColorData::ARGB8);
            assert_eq!(image.data(), expected.as_flattened(), "{bottom_up}");
            // アルファを使わなければ、4バイト目は255になる。
            let image = buffer.image(&layout, (3, 2), false).unwrap();
            assert_eq!(image.color_data(), ColorData::XRGB8);
            let opaque = expected.map(|[b, g, r, _]| [b, g, r, 255]);
            assert_eq!(image.data(), opaque.as_flattened(), "{bottom_up}");
        }
    }

    #[test]
    fn 一画素が3バイトの画像を取り出す() {
        // 5画素の行は15バイトで、1バイトの余白が付く。
        for bottom_up in [false, true] {
            let layout = Layout {
                bottom_up,
                pixel_byte: 3,
                ..Layout::with_area((5, 3), area((1, 1), (3, 2)))
            };
            let mut rows: Vec<Vec<_>> = (0..3)
                .map(|y| {
                    let row = (0..5).flat_map(|x| pixel(x, y)[..3].to_vec());
                    row.chain([0xEE]).collect()
                })
                .collect();
            if bottom_up {
                rows.reverse();
            }
            let data = rows.concat();
            let expected = [(1, 1), (2, 1), (3, 1), (1, 2), (2, 2), (3, 2)];
            let expected = expected.map(|(x, y)| {
                let [blue, green, red, _] = pixel(x, y);
                [blue, green, red, 255]
            });
            let image = buffer(&data).image(&layout, (3, 2), false).unwrap();
            assert_eq!(image.data(), expected.as_flattened(), "{bottom_up}");
            let short = buffer(&data[..data.len() - 2]);
            assert!(short.image(&layout, (3, 2), false).is_err());
        }
    }

    #[test]
    fn 途中で大きさが変わっても同じ大きさの画像にする() {
        let (layout, data) = cropped(false);
        let buffer = buffer(&data);
        let image = buffer.image(&layout, (4, 3), true).unwrap();
        let none = [0; 4];
        let expected = [
            [pixel(2, 1), pixel(3, 1), pixel(4, 1), none],
            [pixel(2, 2), pixel(3, 2), pixel(4, 2), none],
            [none; 4],
        ];
        assert_eq!(image.data(), expected.as_flattened().as_flattened());
        let image = buffer.image(&layout, (2, 1), true).unwrap();
        assert_eq!(image.data(), [pixel(2, 1), pixel(3, 1)].as_flattened());
    }

    #[test]
    fn 短いバッファをエラーにする() {
        for bottom_up in [false, true] {
            let (layout, data) = cropped(bottom_up);
            let short = buffer(&data[..data.len() - 1]);
            let error = short.image(&layout, (3, 2), true).unwrap_err();
            assert_eq!(error.code(), MF_E_INVALIDMEDIATYPE.0);
        }
    }
}
